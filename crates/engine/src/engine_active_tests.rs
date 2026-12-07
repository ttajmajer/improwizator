//! Property test of [`ActiveNotes`] against the engine: random command sequences (Pad, Bass and
//! Arp on three routes, every kind of replacement, mute, route, velocity, gate, panic, stop) run
//! on the virtual clock, and every emitted action goes through the set the way a plugin host
//! would use it. A model of "what the receivers hear" is kept on the side: the set must equal it
//! after every action, no NOTE ON lands on a note that already sounds, Stop / Panic / Shutdown
//! leave both empty at once, and `flush` silences exactly what is left, so every NOTE ON ends up
//! with a NOTE OFF.

use std::collections::BTreeSet;
use std::time::Duration;

use impro_core::{
    ArpConfig, ArpPattern, ArpRestart, BassConfig, BassNotes, BassTrigger, ChordStep, ChordType,
    Key, Note, PadConfig, PitchClass, Scale,
};

use crate::active::{ActiveNotes, FlushEvent};
use crate::clock::{Clock, VirtualClock};
use crate::engine::{Action, ApplyAt, Cmd, Config, Engine};
use crate::grid::{Accent, Rate, Rhythm};
use crate::parts::{ChordBars, PartId, PartNotes, PartSpec, Progression};
use crate::routes::{Route, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

const SEEDS: u64 = 1000;
const COMMANDS: usize = 24;
const PORTS: u64 = 3;

/// SplitMix64: deterministic and dependency-free.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
}

fn rhythm(rng: &mut Rng) -> Rhythm {
    if rng.chance(4) {
        return Rhythm::Hold;
    }
    Rhythm::Steps {
        rate: rng.pick(&Rate::ALL),
        gate_permille: rng.below(1100) as u16,
        accent: rng.pick(&[Accent::Flat, Accent::OnBeat]),
    }
}

/// Mostly the default route of the part, sometimes another valid or invalid one (a clash, a
/// channel out of range): the engine refuses those commands.
fn route(rng: &mut Rng, default: Route) -> Route {
    if rng.chance(3) {
        Route::new(rng.below(PORTS) as usize, rng.below(17) as u8)
    } else {
        default
    }
}

fn default_route(id: PartId) -> Route {
    match id {
        PartId::Pad => PAD_ROUTE,
        PartId::Bass => BASS_ROUTE,
        PartId::Arp => ARP_ROUTE,
    }
}

fn part(rng: &mut Rng, id: PartId) -> PartSpec {
    let notes = match id {
        PartId::Pad => PartNotes::Pad(PadConfig {
            voices: rng.below(6) as usize,
            position: 36 + rng.below(40) as u8,
            ..PadConfig::default()
        }),
        PartId::Bass => PartNotes::Bass(BassConfig {
            trigger: rng.pick(&[BassTrigger::Root, BassTrigger::Chord]),
            octave: rng.below(7) as i32,
            notes: rng.pick(&[
                BassNotes::Root,
                BassNotes::RootOct,
                BassNotes::RootFifth,
                BassNotes::RootFifthOct,
            ]),
        }),
        PartId::Arp => PartNotes::Arp(ArpConfig {
            pattern: rng.pick(&[
                ArpPattern::Up,
                ArpPattern::Down,
                ArpPattern::UpDown,
                ArpPattern::Random,
                ArpPattern::AsChord,
            ]),
            position: rng.below(128) as u8,
            octaves: rng.below(6) as u8,
            chord_type: rng.chance(2).then(|| rng.pick(&ChordType::ALL)),
            restart: rng.pick(&[ArpRestart::PerChord, ArpRestart::Free]),
            ratchet: rng.below(6) as u8,
            rnd_dir: false,
        }),
    };
    PartSpec {
        id,
        notes,
        rhythm: rhythm(rng),
        route: route(rng, default_route(id)),
        muted: rng.chance(6),
        velocity: rng.below(130) as u8,
    }
}

fn parts(rng: &mut Rng) -> Vec<PartSpec> {
    let mut parts = Vec::new();
    for id in PartId::ALL {
        if !rng.chance(5) {
            parts.push(part(rng, id));
        }
    }
    parts
}

fn progression(rng: &mut Rng) -> Progression {
    Progression::diatonic(
        Key::new(PitchClass::new(rng.below(12) as u8), rng.pick(&Scale::ALL)),
        (0..rng.below(5))
            .map(|_| ChordStep {
                degree: rng.below(7) as usize,
                chord_type: rng.pick(&ChordType::ALL),
            })
            .collect(),
    )
}

fn apply_at(rng: &mut Rng) -> ApplyAt {
    rng.pick(&[ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence])
}

fn chord_bars(rng: &mut Rng) -> ChordBars {
    rng.pick(&[ChordBars::One, ChordBars::Two, ChordBars::Four])
}

fn legacy_chords(rng: &mut Rng) -> Vec<Vec<Note>> {
    (0..rng.below(4))
        .map(|_| {
            (0..1 + rng.below(4))
                .map(|_| Note::new(36 + rng.below(60) as u8).unwrap())
                .collect()
        })
        .collect()
}

fn command(rng: &mut Rng) -> Cmd {
    let id = rng.pick(&PartId::ALL);
    match rng.below(100) {
        0..=11 => Cmd::StartParts {
            parts: parts(rng),
            progression: progression(rng),
            chord_bars: chord_bars(rng),
        },
        12..=21 => Cmd::StartPartsAt {
            parts: parts(rng),
            progression: progression(rng),
            chord_bars: chord_bars(rng),
            first_bar: rng.below(40),
        },
        22..=41 => Cmd::ReplaceParts {
            parts: parts(rng),
            progression: progression(rng),
            chord_bars: chord_bars(rng),
            when: apply_at(rng),
        },
        42..=53 => Cmd::SetMute {
            part: id,
            muted: rng.chance(2),
        },
        54..=63 => Cmd::SetRoute {
            part: id,
            route: route(rng, default_route(id)),
        },
        64..=67 => Cmd::SetVelocity {
            part: id,
            velocity: rng.below(130) as u8,
        },
        68..=71 => Cmd::SetGate {
            part: id,
            gate_permille: rng.below(1100) as u16,
        },
        72..=79 => Cmd::Panic,
        80..=84 => Cmd::Stop,
        85..=88 => Cmd::Shutdown,
        89..=92 => Cmd::SetBpm(20.0 + rng.below(400) as f64),
        93..=96 => Cmd::Start {
            chords: legacy_chords(rng),
        },
        _ => Cmd::Replace {
            chords: legacy_chords(rng),
            when: apply_at(rng),
        },
    }
}

/// Engine, set and the model of what the receivers hear.
struct Rig {
    engine: Engine,
    clock: VirtualClock,
    active: ActiveNotes,
    heard: BTreeSet<(Route, u8)>,
    note_ons: u64,
    note_offs: u64,
}

impl Rig {
    fn new() -> Self {
        Self {
            engine: Engine::new(Config::default()),
            clock: VirtualClock::new(),
            active: ActiveNotes::new(),
            heard: BTreeSet::new(),
            note_ons: 0,
            note_offs: 0,
        }
    }

    fn silence(&mut self, event: FlushEvent) {
        match event {
            FlushEvent::NoteOff { route, note } => {
                assert!(
                    self.heard.remove(&(route, note)),
                    "{event:?} of a silent note"
                );
                self.note_offs += 1;
            }
            FlushEvent::AllNotesOff { route } => {
                assert!(
                    self.heard.iter().all(|&(r, _)| r != route),
                    "CC 123 on {route:?} before the NOTE OFFs"
                );
            }
        }
    }

    fn take(&mut self, action: Action, context: &str) {
        match action {
            Action::NoteOn { route, note, .. } => {
                assert!(
                    self.heard.insert((route, note)),
                    "{context}: NOTE ON {note} doubled on {route:?}"
                );
                self.note_ons += 1;
            }
            Action::NoteOff { route, note } if self.heard.remove(&(route, note)) => {
                self.note_offs += 1;
            }
            _ => {}
        }
        let mut events = Vec::new();
        self.active.apply(&action, |e| events.push(e));
        for event in events {
            self.silence(event);
        }
        self.check(context);
    }

    fn check(&self, context: &str) {
        let set: BTreeSet<(Route, u8)> = self.active.iter().collect();
        assert_eq!(set, self.heard, "{context}: set and receivers differ");
        assert_eq!(self.active.len(), self.heard.len(), "{context}");
        assert_eq!(self.active.is_empty(), self.heard.is_empty(), "{context}");
    }

    fn run_until(&mut self, until: Duration, context: &str) {
        while let Some(deadline) = self.engine.next_deadline() {
            if deadline > until {
                break;
            }
            self.clock.set(deadline);
            for ev in self.engine.poll(deadline) {
                self.take(ev.action, context);
            }
        }
        self.clock.set(until);
    }

    fn send(&mut self, cmd: Cmd, context: &str) {
        let silencing = matches!(cmd, Cmd::Stop | Cmd::Panic | Cmd::Shutdown);
        for ev in self.engine.handle(self.clock.now(), cmd) {
            self.take(ev.action, context);
        }
        if silencing {
            assert!(
                self.active.is_empty(),
                "{context}: not silent after the command"
            );
            assert!(self.heard.is_empty(), "{context}");
        }
    }

    /// Silences the leftovers and checks that exactly those get a NOTE OFF.
    fn flush(&mut self, context: &str) {
        let before = self.heard.clone();
        let mut events = Vec::new();
        self.active.flush(|e| events.push(e));
        let offs: BTreeSet<(Route, u8)> = events
            .iter()
            .filter_map(|e| match e {
                FlushEvent::NoteOff { route, note } => Some((*route, *note)),
                FlushEvent::AllNotesOff { .. } => None,
            })
            .collect();
        assert_eq!(
            offs, before,
            "{context}: flush is not exactly the sounding notes"
        );
        for event in events {
            self.silence(event);
        }
        assert!(self.active.is_empty() && self.heard.is_empty(), "{context}");
        self.check(context);
    }
}

#[test]
fn active_set_follows_the_engine_and_flush_leaves_every_note_off() {
    let mut sounded = 0;
    for seed in 0..SEEDS {
        let mut rng = Rng(seed);
        let mut rig = Rig::new();
        let mut now = Duration::ZERO;
        for step in 0..COMMANDS {
            let context = format!("seed {seed} step {step}");
            now += Duration::from_millis(rng.below(3500));
            rig.run_until(now, &context);
            let cmd = command(&mut rng);
            rig.send(cmd, &context);
        }
        let context = format!("seed {seed} end");
        rig.run_until(now + Duration::from_secs(3), &context);
        sounded += rig.heard.len();
        if seed % 2 == 0 {
            rig.send(Cmd::Stop, &context);
        } else {
            rig.flush(&context);
        }
        rig.flush(&context);
        assert_eq!(
            rig.note_ons, rig.note_offs,
            "{context}: a NOTE ON without NOTE OFF"
        );
    }
    assert!(
        sounded > 0,
        "the sequences never left a note sounding at the end"
    );
}
