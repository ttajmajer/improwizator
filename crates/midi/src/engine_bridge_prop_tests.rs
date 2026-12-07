//! Property test of modulation bridges: random plan replacements with a bridge
//! (`Plan::with_intro`: 2 chords, one per bar, and a landing plan whose slot 0 is another chord)
//! and without, at every `ApplyAt`, in automatic and manual mode, `chord_bars` 1/2/4, Hold, Steps
//! and arp parts (random `rnd_dir`), Stop/StartPlan and chains (a replacement during a bridge),
//! on the virtual clock through the engine's real-time entry points.
//!
//! Chaos scenarios: every NOTE ON gets its NOTE OFF (nothing sounds after the final Stop, no NOTE
//! ON lands on a sounding note), event times never go back, a NOTE OFF never follows a NOTE ON
//! of the same instant, the chord changes only at bar starts on the bar grid and `State::bridge`
//! has `index < len`. Landing scenarios (a bridge that plays to its end): the first bar of the
//! target plays the landing chord (the Pad notes of an independent engine running the landing
//! plan), it keeps sounding for the whole block of slot 0, and the second pass of slot 0 plays
//! the original slot 0 (in manual mode: the first jump away and back ends the landing).

use std::time::Duration;

use impro_core::{ChordStep, ChordType, Key, PitchClass, Scale};

use crate::engine_manual_prop_tests::{parts, Rng, Sounding};
use crate::Progression;
use crate::{bar_duration, Action, ApplyAt, ChordBars, Cmd, Config, Engine, PartSpec, Timed};
use impro_engine::Plan;

#[derive(Clone)]
struct Recipe {
    parts: Vec<PartSpec>,
    key: Key,
    steps: Vec<ChordStep>,
    chord_bars: ChordBars,
}

impl Recipe {
    fn random(rng: &mut Rng, parts: &[PartSpec]) -> Self {
        Self {
            parts: parts.to_vec(),
            key: Key::new(PitchClass::new(rng.below(12) as u8), rng.pick(&Scale::ALL)),
            steps: (0..1 + rng.below(5)).map(|_| step(rng)).collect(),
            chord_bars: rng.pick(&[ChordBars::One, ChordBars::Two, ChordBars::Four]),
        }
    }

    fn build(&self) -> Plan {
        let progression = Progression::diatonic(self.key, self.steps.clone());
        Plan::build(&self.parts, &progression, self.chord_bars).expect("plan builds")
    }

    /// The same progression with slot 0 swapped for another chord.
    fn landing(&self, rng: &mut Rng) -> Self {
        let mut other = self.clone();
        other.steps[0] = step(rng);
        other
    }

    /// This plan behind a 2-chord bridge, with a landing.
    fn bridged(&self, rng: &mut Rng) -> Box<Plan> {
        let bridge = Self {
            steps: vec![step(rng), step(rng)],
            chord_bars: ChordBars::One,
            ..self.clone()
        };
        let landing = self.landing(rng).build();
        Box::new(self.build().with_intro(bridge.build(), Some(landing)))
    }
}

fn step(rng: &mut Rng) -> ChordStep {
    ChordStep {
        degree: rng.below(7) as usize,
        chord_type: rng.pick(&ChordType::ALL),
    }
}

const BAR_MS: u64 = 2_000;

fn bar() -> Duration {
    bar_duration(Config::default().bpm)
}

/// Feeds events into a [`Sounding`] and checks time order and NOTE OFF before NOTE ON.
struct Tape {
    sounding: Sounding,
    last_at: Duration,
    on_at: Option<Duration>,
    notes: usize,
}

impl Tape {
    fn new() -> Self {
        Self {
            sounding: Sounding::default(),
            last_at: Duration::ZERO,
            on_at: None,
            notes: 0,
        }
    }

    fn absorb(&mut self, events: Vec<Timed>, context: &str) {
        self.on_at = None;
        for ev in events {
            assert!(
                ev.at >= self.last_at,
                "{context}: event at {:?} after {:?}",
                ev.at,
                self.last_at
            );
            self.last_at = ev.at;
            match ev.action {
                Action::NoteOn { .. } => {
                    self.notes += 1;
                    self.on_at = Some(ev.at);
                }
                Action::NoteOff { route, note } => assert!(
                    self.on_at != Some(ev.at),
                    "{context}: NOTE OFF {note} {route:?} after a NOTE ON at {:?}",
                    ev.at
                ),
                _ => {}
            }
            self.sounding.apply(ev.action, context);
        }
    }
}

/// The Pad notes at the start of each of the first `bars` bars of `recipe` played alone.
fn pad_by_bar(recipe: &Recipe, bars: u64) -> Vec<Vec<u8>> {
    let mut engine = Engine::new(Config::default());
    let mut tape = Tape::new();
    let events = engine.handle(
        Duration::ZERO,
        Cmd::StartPlan {
            plan: Box::new(recipe.build()),
            first_bar: 0,
        },
    );
    tape.absorb(events, "reference");
    let mut out = Vec::new();
    for b in 0..bars {
        if b > 0 {
            let events = engine.poll(bar() * b as u32);
            tape.absorb(events, "reference");
        }
        out.push(tape.sounding.pad());
    }
    out
}

#[derive(Default)]
struct Stats {
    notes: usize,
    bridges: usize,
    chains: usize,
    landings: usize,
    second_passes: usize,
    distinct_landings: usize,
}

struct Chaos {
    engine: Engine,
    tape: Tape,
    base: Duration,
    base_bar: u64,
    prev_bar: u64,
    prev_chord: usize,
    prev_playing: bool,
    bridges: usize,
    chains: usize,
    was_bridge: bool,
}

impl Chaos {
    fn check_state(&self, context: &str) {
        if let Some(b) = self.engine.state().bridge {
            assert!(b.index < b.len, "{context}: bridge {b:?}");
        }
    }

    fn command(&mut self, now: Duration, cmd: Cmd, context: &str) {
        if let Cmd::StartPlan { first_bar, .. } = &cmd {
            self.base = now;
            self.base_bar = *first_bar;
        }
        let events = self.engine.handle(now, cmd);
        self.tape.absorb(events, context);
        self.check_state(context);
        self.resample();
    }

    fn resample(&mut self) {
        let st = self.engine.state();
        self.prev_bar = st.bar;
        self.prev_chord = st.chord_index;
        self.prev_playing = st.playing;
        self.was_bridge = st.bridge.is_some();
    }

    fn run_until(&mut self, until: Duration, context: &str) {
        while let Some(deadline) = self.engine.next_deadline() {
            if deadline > until {
                break;
            }
            let events = self.engine.poll(deadline);
            self.tape.absorb(events, context);
            self.check_state(context);
            let st = self.engine.state();
            if self.prev_playing && st.playing {
                if st.bar == self.prev_bar {
                    assert_eq!(
                        st.chord_index, self.prev_chord,
                        "{context}: chord moved inside bar {} at {deadline:?}",
                        st.bar
                    );
                } else {
                    assert_eq!(
                        deadline,
                        self.base + bar() * (st.bar - self.base_bar) as u32,
                        "{context}: bar {} began off the grid",
                        st.bar
                    );
                }
            }
            if st.bridge.is_some() && !self.was_bridge {
                self.bridges += 1;
            }
            self.resample();
        }
    }
}

fn chaos(seed: u64, commands: usize) -> Stats {
    let mut rng = Rng(seed);
    let p = parts(&mut rng);
    let mut recipe = Recipe::random(&mut rng, &p);
    let mut chaos = Chaos {
        engine: Engine::new(Config::default()),
        tape: Tape::new(),
        base: Duration::ZERO,
        base_bar: 0,
        prev_bar: 0,
        prev_chord: 0,
        prev_playing: false,
        bridges: 0,
        chains: 0,
        was_bridge: false,
    };
    let mut now = Duration::ZERO;
    let mut history: Vec<String> = Vec::new();
    chaos.command(
        now,
        Cmd::StartPlan {
            plan: Box::new(recipe.build()),
            first_bar: 0,
        },
        "start",
    );
    for step in 0..commands {
        now += Duration::from_millis(rng.pick(&[0, 1, 90, 700, 1_999, 2_000, 2_001, 4_000, 6_500]));
        let context = format!("seed {seed} step {step} history {history:?}");
        chaos.run_until(now, &context);
        let st = chaos.engine.state();
        let playing = st.playing;
        let in_bridge = st.bridge.is_some();
        if rng.chance(4) {
            let p = if rng.chance(3) {
                parts(&mut rng)
            } else {
                p.clone()
            };
            recipe = Recipe::random(&mut rng, &p);
        }
        let cmd = match rng.below(100) {
            0..=9 => Cmd::SetManual(rng.chance(2)),
            10..=19 => Cmd::QueueChord(rng.below(8) as u8),
            20..=29 => Cmd::NextChord,
            30..=69 => {
                let when = rng.pick(&[ApplyAt::NextBar, ApplyAt::NextSequence, ApplyAt::Immediate]);
                let bridged = when != ApplyAt::Immediate && !rng.chance(4);
                let plan = if bridged {
                    recipe.bridged(&mut rng)
                } else {
                    Box::new(recipe.build())
                };
                if playing && in_bridge && bridged {
                    chaos.chains += 1;
                }
                Cmd::ReplacePlan { plan, when }
            }
            70..=77 => Cmd::Stop,
            _ if !playing => Cmd::StartPlan {
                plan: if rng.chance(2) {
                    recipe.bridged(&mut rng)
                } else {
                    Box::new(recipe.build())
                },
                first_bar: rng.pick(&[0, 0, 1, 3, 8]),
            },
            _ => Cmd::NextChord,
        };
        if matches!(cmd, Cmd::StartPlan { .. }) && playing {
            continue;
        }
        history.push(format!("{now:?} {cmd:?}").chars().take(40).collect());
        chaos.command(now, cmd, &context);
    }
    let context = format!("seed {seed} end history {history:?}");
    now += Duration::from_millis(2_500);
    chaos.run_until(now, &context);
    chaos.command(now, Cmd::Stop, &context);
    assert!(
        chaos.tape.sounding.0.is_empty(),
        "{context}: still sounding {:?}",
        chaos.tape.sounding.0
    );
    Stats {
        notes: chaos.tape.notes,
        bridges: chaos.bridges,
        chains: chaos.chains,
        ..Stats::default()
    }
}

/// A bridge that plays to its end, then the landing and the second pass of slot 0.
fn landing(seed: u64) -> Stats {
    let mut rng = Rng(seed);
    let p = parts(&mut rng);
    let old = Recipe::random(&mut rng, &p);
    let target = Recipe::random(&mut rng, &p);
    let landing_recipe = target.landing(&mut rng);
    let len = target.steps.len() as u64;
    let block = match target.chord_bars {
        ChordBars::One => 1,
        ChordBars::Two => 2,
        ChordBars::Four => 4,
    };
    let manual = rng.chance(2);
    let when = rng.pick(&[ApplyAt::NextBar, ApplyAt::NextSequence]);
    let ctx = format!("seed {seed} manual {manual} {when:?} target {len}x{block}");

    let expected_target = pad_by_bar(&target, len * block + 1);
    let expected_landing = pad_by_bar(&landing_recipe, 1).remove(0);
    let slot = |k: u64| expected_target[(k * block) as usize].clone();

    let bridge = Recipe {
        steps: vec![step(&mut rng), step(&mut rng)],
        chord_bars: ChordBars::One,
        ..target.clone()
    };
    let plan = Box::new(
        target
            .build()
            .with_intro(bridge.build(), Some(landing_recipe.build())),
    );

    let mut engine = Engine::new(Config::default());
    let mut tape = Tape::new();
    let events = engine.handle(
        Duration::ZERO,
        Cmd::StartPlan {
            plan: Box::new(old.build()),
            first_bar: 0,
        },
    );
    tape.absorb(events, &ctx);
    let events = engine.handle(Duration::ZERO, Cmd::SetManual(manual));
    tape.absorb(events, &ctx);
    let mut now = Duration::from_millis(rng.below(6 * BAR_MS));
    let events = engine.poll(now);
    tape.absorb(events, &ctx);
    let events = engine.handle(now, Cmd::ReplacePlan { plan, when });
    tape.absorb(events, &ctx);

    let mut stats = Stats::default();
    let mut was_bridge = false;
    let mut landing_bar = None;
    let horizon = now + bar() * 80;
    let mut queued_away = false;
    let mut queued_back = false;
    let mut second = None;
    while let Some(deadline) = engine.next_deadline() {
        if deadline > horizon || second.is_some() {
            break;
        }
        now = deadline;
        let events = engine.poll(deadline);
        tape.absorb(events, &ctx);
        let st = engine.state();
        if let Some(b) = st.bridge {
            assert!(b.index < b.len, "{ctx}: {b:?}");
            was_bridge = true;
            stats.bridges = 1;
        } else if was_bridge && landing_bar.is_none() {
            landing_bar = Some(st.bar);
            assert_eq!(
                tape.sounding.pad(),
                expected_landing,
                "{ctx}: first bar after the bridge is not the landing"
            );
            stats.landings = 1;
            stats.distinct_landings = usize::from(expected_landing != slot(0));
        }
        let Some(e) = landing_bar else { continue };
        if manual {
            if st.bar == e {
                let events = engine.handle(deadline, Cmd::QueueChord(if len > 1 { 1 } else { 0 }));
                tape.absorb(events, &ctx);
                queued_away = len > 1;
            } else if st.bar == e + 1 && queued_away && !queued_back {
                assert_eq!(tape.sounding.pad(), slot(1), "{ctx}: jump to slot 1");
                let events = engine.handle(deadline, Cmd::QueueChord(0));
                tape.absorb(events, &ctx);
                queued_back = true;
            } else if st.bar == e + 2 && queued_back {
                assert_eq!(tape.sounding.pad(), slot(0), "{ctx}: second pass of slot 0");
                second = Some(st.bar);
            }
            if !queued_away && st.bar == e + 2 {
                second = Some(st.bar);
            }
        } else if st.bar < e + block {
            assert_eq!(
                tape.sounding.pad(),
                expected_landing,
                "{ctx}: landing block"
            );
        } else if st.bar == e + len * block {
            assert_eq!(tape.sounding.pad(), slot(0), "{ctx}: second pass of slot 0");
            second = Some(st.bar);
        }
    }
    assert!(landing_bar.is_some(), "{ctx}: the bridge never ended");
    assert!(second.is_some(), "{ctx}: second pass not reached");
    let events = engine.handle(now, Cmd::Stop);
    tape.absorb(events, &ctx);
    assert!(tape.sounding.0.is_empty(), "{ctx}: still sounding");
    stats.second_passes = 1;
    stats.notes = tape.notes;
    stats
}

fn sweep(seeds: u64, commands: usize) {
    let mut total = Stats::default();
    for seed in 0..seeds {
        let s = chaos(seed, commands);
        total.notes += s.notes;
        total.bridges += s.bridges;
        total.chains += s.chains;
    }
    assert!(total.notes > 1_000, "played too little: {}", total.notes);
    assert!(total.bridges > 100, "too few bridges: {}", total.bridges);
    assert!(total.chains > 20, "too few chains: {}", total.chains);
}

fn landings(seeds: u64) {
    let mut total = Stats::default();
    for seed in 0..seeds {
        let s = landing(seed);
        total.bridges += s.bridges;
        total.landings += s.landings;
        total.second_passes += s.second_passes;
        total.distinct_landings += s.distinct_landings;
    }
    assert_eq!(total.landings as u64, seeds);
    assert_eq!(total.second_passes as u64, seeds);
    assert!(
        total.distinct_landings as u64 > seeds / 2,
        "landing equals slot 0 too often: {}",
        total.distinct_landings
    );
}

#[test]
fn bridges_keep_notes_balanced_ordered_and_on_the_bar_grid() {
    sweep(1_500, 30);
}

#[test]
fn a_finished_bridge_lands_on_the_new_tonic_and_slot_0_returns_in_the_second_pass() {
    landings(1_000);
}

#[test]
#[ignore = "larger sweep; run with --ignored"]
fn bridge_properties_large_sweep() {
    sweep(6_000, 60);
    landings(5_000);
}
