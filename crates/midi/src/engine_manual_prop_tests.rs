//! Property test of the manual chord mode: random scenarios of `SetManual`,
//! `QueueChord` (also past the progression), `NextChord`, plan replacements (`ReplacePlan` at every
//! `ApplyAt`, progressions of different lengths), `chord_bars` 1/2/4, Hold and arp parts (random
//! `rnd_dir`) and Stop/Start, driven on the virtual clock through the engine's real-time entry
//! points. Properties: every NOTE ON gets its NOTE OFF (nothing sounds after the final Stop and
//! no NOTE ON lands on a sounding note), event times never go back, in manual mode with no jump
//! queued the chord (and the Pad notes) stay the same across bars, and a chord changes only
//! at a bar start. Without `Immediate` replacements every NOTE OFF of a batch precedes its
//! NOTE ONs.

use std::collections::BTreeSet;
use std::time::Duration;

use impro_core::{
    ArpConfig, ArpPattern, ArpRestart, BassConfig, BassNotes, BassTrigger, ChordStep, ChordType,
    Key, PadConfig, PitchClass, Scale,
};

use crate::Accent;
use impro_engine::Plan;

use crate::{bar_duration, Action, ApplyAt, Cmd, Config, Engine, Timed};
use crate::{ChordBars, PartId, PartNotes, PartSpec, Progression};
use crate::{Rate, Rhythm, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    pub(crate) fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    pub(crate) fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
}

fn rhythm(rng: &mut Rng) -> Rhythm {
    if rng.chance(3) {
        return Rhythm::Hold;
    }
    Rhythm::Steps {
        rate: rng.pick(&Rate::ALL),
        gate_permille: 50 + rng.below(1000) as u16,
        accent: rng.pick(&[Accent::Flat, Accent::OnBeat]),
    }
}

/// A Hold Pad (so the chord is audible as the set of sounding Pad notes) plus random Bass and Arp.
pub(crate) fn parts(rng: &mut Rng) -> Vec<PartSpec> {
    let mut parts = vec![PartSpec {
        id: PartId::Pad,
        notes: PartNotes::Pad(PadConfig {
            voices: 1 + rng.below(5) as usize,
            position: 36 + rng.below(40) as u8,
            ..PadConfig::default()
        }),
        rhythm: Rhythm::Hold,
        route: PAD_ROUTE,
        muted: false,
        velocity: 90,
    }];
    if !rng.chance(4) {
        parts.push(PartSpec {
            id: PartId::Bass,
            notes: PartNotes::Bass(BassConfig {
                trigger: rng.pick(&[BassTrigger::Root, BassTrigger::Chord]),
                octave: rng.below(7) as i32,
                notes: rng.pick(&[BassNotes::Root, BassNotes::RootFifthOct]),
            }),
            rhythm: rhythm(rng),
            route: BASS_ROUTE,
            muted: false,
            velocity: 90,
        });
    }
    if !rng.chance(4) {
        parts.push(PartSpec {
            id: PartId::Arp,
            notes: PartNotes::Arp(ArpConfig {
                pattern: match rng.below(5) {
                    0 => ArpPattern::Up,
                    1 => ArpPattern::UpDown,
                    2 => ArpPattern::Random,
                    3 => ArpPattern::AsChord,
                    _ => ArpPattern::custom(&[1, 3, 2, 0, 9, 4]),
                },
                position: rng.below(128) as u8,
                octaves: rng.below(4) as u8,
                chord_type: rng.chance(2).then(|| rng.pick(&ChordType::ALL)),
                restart: rng.pick(&[ArpRestart::PerChord, ArpRestart::Free]),
                ratchet: rng.below(3) as u8,
                rnd_dir: rng.chance(2),
            }),
            rhythm: Rhythm::Steps {
                rate: rng.pick(&Rate::ALL),
                gate_permille: 50 + rng.below(1000) as u16,
                accent: Accent::Flat,
            },
            route: ARP_ROUTE,
            muted: false,
            velocity: 90,
        });
    }
    parts
}

fn plan(rng: &mut Rng) -> Box<Plan> {
    let progression = Progression::diatonic(
        Key::new(PitchClass::new(rng.below(12) as u8), rng.pick(&Scale::ALL)),
        (0..1 + rng.below(5))
            .map(|_| ChordStep {
                degree: rng.below(7) as usize,
                chord_type: rng.pick(&ChordType::ALL),
            })
            .collect(),
    );
    let chord_bars = rng.pick(&[ChordBars::One, ChordBars::Two, ChordBars::Four]);
    Box::new(Plan::build(&parts(rng), &progression, chord_bars).expect("plan builds"))
}

/// The notes sounding now: (port, channel, note) for every NOTE ON not yet answered.
#[derive(Default)]
pub(crate) struct Sounding(pub(crate) BTreeSet<(usize, u8, u8)>);

impl Sounding {
    pub(crate) fn apply(&mut self, action: Action, context: &str) {
        match action {
            Action::NoteOn { route, note, .. } => {
                assert!(
                    self.0.insert((route.port, route.channel, note)),
                    "{context}: NOTE ON {note} doubled on {route:?}"
                );
            }
            Action::NoteOff { route, note } => {
                self.0.remove(&(route.port, route.channel, note));
            }
            Action::ChannelNotesOff { route } => {
                self.0
                    .retain(|(p, c, _)| (*p, *c) != (route.port, route.channel));
            }
            Action::AllNotesOff { port } => {
                self.0.retain(|(p, _, _)| port.is_some_and(|q| q != *p));
            }
            Action::Realtime { .. } => {}
        }
    }

    pub(crate) fn pad(&self) -> Vec<u8> {
        self.0
            .iter()
            .filter(|(p, c, _)| (*p, *c) == (PAD_ROUTE.port, PAD_ROUTE.channel))
            .map(|(_, _, n)| *n)
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Order {
    Free,
    OffBeforeOn,
}

#[derive(Default)]
struct Stats {
    notes: usize,
    jumps: usize,
    held_checks: usize,
}

/// What the engine reported after the last event or command.
struct Sample {
    bar: u64,
    chord: usize,
    playing: bool,
    held: bool,
    pad: Vec<u8>,
}

struct Run {
    engine: Engine,
    sounding: Sounding,
    last_at: Duration,
    start: Duration,
    prev: Sample,
    order: Order,
    stats: Stats,
}

impl Run {
    fn new(order: Order) -> Self {
        Self {
            engine: Engine::new(Config::default()),
            sounding: Sounding::default(),
            last_at: Duration::ZERO,
            start: Duration::ZERO,
            prev: Sample {
                bar: 0,
                chord: 0,
                playing: false,
                held: false,
                pad: Vec::new(),
            },
            order,
            stats: Stats::default(),
        }
    }

    fn sample(&self) -> Sample {
        let st = self.engine.state();
        Sample {
            bar: st.bar,
            chord: st.chord_index,
            playing: st.playing,
            held: st.manual && st.queued_chord.is_none() && !st.pending_replace,
            pad: self.sounding.pad(),
        }
    }

    fn absorb(&mut self, events: Vec<Timed>, context: &str) {
        let mut on_seen_at: Option<Duration> = None;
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
                    self.stats.notes += 1;
                    on_seen_at = Some(ev.at);
                }
                Action::NoteOff { route, note } if self.order == Order::OffBeforeOn => {
                    assert!(
                        on_seen_at != Some(ev.at),
                        "{context}: NOTE OFF {note} {route:?} after a NOTE ON at {:?}",
                        ev.at
                    );
                }
                _ => {}
            }
            self.sounding.apply(ev.action, context);
        }
    }

    fn command(&mut self, now: Duration, cmd: Cmd, context: &str) {
        if matches!(cmd, Cmd::StartPlan { .. }) {
            self.start = now;
        }
        let events = self.engine.handle(now, cmd);
        self.absorb(events, context);
        self.prev = self.sample();
    }

    fn run_until(&mut self, until: Duration, context: &str) {
        let bar_len = bar_duration(Config::default().bpm);
        while let Some(deadline) = self.engine.next_deadline() {
            if deadline > until {
                break;
            }
            let events = self.engine.poll(deadline);
            self.absorb(events, context);
            let cur = self.sample();
            if self.prev.playing && cur.playing {
                if cur.bar == self.prev.bar {
                    assert_eq!(
                        cur.chord, self.prev.chord,
                        "{context}: chord moved inside bar {} at {deadline:?}",
                        cur.bar
                    );
                } else {
                    assert_eq!(
                        deadline,
                        self.start + bar_len * cur.bar as u32,
                        "{context}: bar {} began off the grid",
                        cur.bar
                    );
                    if self.prev.held {
                        self.stats.held_checks += 1;
                        assert_eq!(
                            cur.chord, self.prev.chord,
                            "{context}: held chord moved at bar {}",
                            cur.bar
                        );
                        assert_eq!(
                            cur.pad, self.prev.pad,
                            "{context}: held Pad notes changed at bar {}",
                            cur.bar
                        );
                    } else if cur.chord != self.prev.chord {
                        self.stats.jumps += 1;
                    }
                }
            }
            self.prev = cur;
        }
    }
}

fn scenario(seed: u64, commands: usize, immediate: bool, strict: bool) -> Stats {
    let mut rng = Rng(seed);
    let order = if strict {
        Order::OffBeforeOn
    } else {
        Order::Free
    };
    let mut run = Run::new(order);
    let mut now = Duration::ZERO;
    let mut history: Vec<String> = Vec::new();
    run.command(
        now,
        Cmd::StartPlan {
            plan: plan(&mut rng),
            first_bar: 0,
        },
        "start",
    );
    for step in 0..commands {
        now += Duration::from_millis(rng.pick(&[0, 1, 90, 700, 1_999, 2_000, 2_001, 4_000, 6_500]));
        let context = format!("seed {seed} step {step} history {history:?}");
        run.run_until(now, &context);
        let playing = run.engine.state().playing;
        let cmd = match rng.below(100) {
            0..=19 => Cmd::SetManual(rng.chance(2)),
            20..=44 => Cmd::QueueChord(rng.below(8) as u8),
            45..=62 => Cmd::NextChord,
            63..=84 => Cmd::ReplacePlan {
                plan: plan(&mut rng),
                when: if immediate {
                    rng.pick(&[ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence])
                } else {
                    rng.pick(&[ApplyAt::NextBar, ApplyAt::NextSequence])
                },
            },
            85..=91 => Cmd::Stop,
            _ if !playing => Cmd::StartPlan {
                plan: plan(&mut rng),
                first_bar: 0,
            },
            _ => Cmd::NextChord,
        };
        if matches!(cmd, Cmd::StartPlan { .. }) && playing {
            continue;
        }
        history.push(format!("{now:?} {cmd:?}").chars().take(40).collect());
        run.command(now, cmd, &context);
    }
    let context = format!("seed {seed} end history {history:?}");
    now += Duration::from_millis(2_500);
    run.run_until(now, &context);
    run.command(now, Cmd::Stop, &context);
    assert!(
        run.sounding.0.is_empty(),
        "{context}: still sounding {:?}",
        run.sounding.0
    );
    run.stats
}

fn sweep(seeds: u64, commands: usize, immediate: bool) {
    sweep_ordered(seeds, commands, immediate, !immediate);
}

fn sweep_ordered(seeds: u64, commands: usize, immediate: bool, strict: bool) {
    let mut total = Stats::default();
    for seed in 0..seeds {
        let s = scenario(seed, commands, immediate, strict);
        total.notes += s.notes;
        total.jumps += s.jumps;
        total.held_checks += s.held_checks;
    }
    assert!(total.notes > 1_000, "played too little: {}", total.notes);
    assert!(total.jumps > 20, "too few jumps: {}", total.jumps);
    assert!(
        total.held_checks > 100,
        "too few held-chord checks: {}",
        total.held_checks
    );
}

#[test]
fn manual_mode_keeps_notes_balanced_and_jumps_only_at_bar_starts() {
    sweep(2_000, 30, true);
}

#[test]
fn manual_mode_without_immediate_replacements_turns_notes_off_before_on() {
    sweep(2_000, 30, false);
}

#[test]
#[ignore = "larger sweep; run with --ignored"]
fn manual_mode_properties_large_sweep() {
    sweep(5_000, 60, true);
    sweep(5_000, 60, false);
    sweep_ordered(5_000, 60, true, true);
}

#[test]
fn manual_mode_with_immediate_replacements_turns_notes_off_before_on() {
    sweep_ordered(2_000, 30, true, true);
}
