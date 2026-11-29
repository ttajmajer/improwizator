//! Property test of the NOTE OFF guarantee: random command sequences
//! (parts Pad, Bass and Arp, replacements of every kind, mute, route, velocity, gate, panic, stop)
//! drive the engine and a three-port mock through the same `dispatch` the realtime thread uses,
//! on the virtual clock. After
//! every Stop and Panic the active-note set of each port is empty, no NOTE ON ever lands on a
//! (port, channel, note) that already sounds, nothing is addressed to a port that does not exist,
//! and after the end (Stop or a plain drop of the outputs) every NOTE ON has its NOTE OFF.
//! Random `SetSync` commands (targets: the sync port, note ports, a missing port) also run; the
//! sync port, which sees only real-time bytes, must follow Start, Clock..., Stop without a
//! Clock outside a Start/Stop pair, never get a note or CC 123, and end stopped (by Stop or by
//! the drop of the outputs).

use std::time::Duration;

use impro_core::{
    ArpConfig, ArpPattern, ArpRestart, BassConfig, BassNotes, BassTrigger, ChordStep, ChordType,
    Key, Note, PadConfig, PitchClass, Scale,
};

use crate::clock::VirtualClock;
use crate::engine::{Action, ApplyAt, Cmd, Config, Engine};
use crate::grid::{Accent, Rate, Rhythm};
use crate::outputs::{Outputs, Route, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};
use crate::parts::{ChordBars, PartId, PartNotes, PartSpec, Progression};
use crate::scheduler::admit;
use crate::sync::{PortSet, SyncConfig, MIDI_CLOCK, MIDI_START, MIDI_STOP};
use crate::MockMidi;

const SEEDS: u64 = 1000;
const COMMANDS: usize = 24;
const PORTS: usize = 3;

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

/// Mostly the default route of the part, sometimes another one, a clash, a missing port or a
/// channel out of range.
fn route(rng: &mut Rng, default: Route) -> Route {
    if rng.chance(3) {
        Route::new(rng.below(PORTS as u64 + 1) as usize, rng.below(17) as u8)
    } else {
        default
    }
}

fn part(rng: &mut Rng, id: PartId) -> PartSpec {
    let (notes, default) = match id {
        PartId::Pad => (
            PartNotes::Pad(PadConfig {
                voices: rng.below(6) as usize,
                position: 36 + rng.below(40) as u8,
                ..PadConfig::default()
            }),
            PAD_ROUTE,
        ),
        PartId::Bass => (
            PartNotes::Bass(BassConfig {
                trigger: rng.pick(&[BassTrigger::Root, BassTrigger::Chord]),
                octave: rng.below(7) as i32,
                notes: rng.pick(&[
                    BassNotes::Root,
                    BassNotes::RootOct,
                    BassNotes::RootFifth,
                    BassNotes::RootFifthOct,
                ]),
            }),
            BASS_ROUTE,
        ),
        PartId::Arp => (
            PartNotes::Arp(ArpConfig {
                pattern: match rng.below(7) {
                    0 => ArpPattern::Up,
                    1 => ArpPattern::Down,
                    2 => ArpPattern::UpDown,
                    3 => ArpPattern::UpDownInclusive,
                    4 => ArpPattern::Random,
                    5 => ArpPattern::AsChord,
                    _ => ArpPattern::custom(&[1, 3, 2, 0, 9, 4]),
                },
                position: rng.below(128) as u8,
                octaves: rng.below(6) as u8,
                chord_type: rng.chance(2).then(|| rng.pick(&ChordType::ALL)),
                restart: rng.pick(&[ArpRestart::PerChord, ArpRestart::Free]),
                ratchet: rng.below(6) as u8,
            }),
            ARP_ROUTE,
        ),
    };
    PartSpec {
        id,
        notes,
        rhythm: rhythm(rng),
        route: route(rng, default),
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
    if rng.chance(25) && !parts.is_empty() {
        parts.push(parts[0]);
    }
    parts
}

fn progression(rng: &mut Rng) -> Progression {
    let len = rng.below(5);
    Progression {
        key: Key::new(PitchClass::new(rng.below(12) as u8), rng.pick(&Scale::ALL)),
        steps: (0..len)
            .map(|_| ChordStep {
                degree: rng.below(7) as usize,
                chord_type: rng.pick(&ChordType::ALL),
            })
            .collect(),
    }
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
        0..=17 => Cmd::StartParts {
            parts: parts(rng),
            progression: progression(rng),
            chord_bars: chord_bars(rng),
        },
        18..=39 => Cmd::ReplaceParts {
            parts: parts(rng),
            progression: progression(rng),
            chord_bars: chord_bars(rng),
            when: apply_at(rng),
        },
        40..=51 => Cmd::SetMute {
            part: id,
            muted: rng.chance(2),
        },
        52..=63 => Cmd::SetRoute {
            part: id,
            route: route(
                rng,
                match id {
                    PartId::Pad => PAD_ROUTE,
                    PartId::Bass => BASS_ROUTE,
                    PartId::Arp => ARP_ROUTE,
                },
            ),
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
        80..=85 => Cmd::Stop,
        86..=90 => Cmd::SetBpm(20.0 + rng.below(400) as f64),
        91..=94 => Cmd::Start {
            chords: legacy_chords(rng),
        },
        _ => Cmd::Replace {
            chords: legacy_chords(rng),
            when: apply_at(rng),
        },
    }
}

fn sync_command(rng: &mut Rng) -> Cmd {
    let mut targets = PortSet::new();
    for port in rng.pick(&[&[3usize][..], &[3, 0], &[0], &[3, 9], &[9], &[]]) {
        targets.insert(*port);
    }
    Cmd::SetSync(SyncConfig {
        enabled: !rng.chance(3),
        targets,
    })
}

struct Rig {
    engine: Engine,
    outputs: Outputs,
    clock: VirtualClock,
    ports: [MockMidi; PORTS],
    sync: MockMidi,
}

/// The sync port saw only Start, Clock and Stop in a legal order. Returns the Clocks seen.
fn check_sync_stream(msgs: &[Vec<u8>], context: &str) -> usize {
    let (mut running, mut clocks) = (false, 0);
    for m in msgs {
        assert_eq!(m.len(), 1, "{context}: {m:?} on the sync port");
        match m[0] {
            MIDI_START => running = true,
            MIDI_CLOCK => {
                assert!(running, "{context}: Clock outside Start..Stop");
                clocks += 1;
            }
            MIDI_STOP => running = false,
            other => panic!("{context}: byte {other:#x} on the sync port"),
        }
    }
    assert!(!running, "{context}: the clock was left running");
    clocks
}

fn mocks() -> [MockMidi; PORTS] {
    [MockMidi::new(), MockMidi::new(), MockMidi::new()]
}

impl Rig {
    fn new() -> Self {
        let ports = mocks();
        let sync = MockMidi::new();
        Self {
            engine: Engine::new(Config::default()),
            outputs: Outputs::pad_bass_arp_sync(
                ports[0].clone(),
                ports[1].clone(),
                ports[2].clone(),
                sync.clone(),
            ),
            clock: VirtualClock::new(),
            ports,
            sync,
        }
    }

    /// The scheduler's `apply`, with the invariants checked before each message goes out.
    fn apply(&mut self, action: Action, context: &str) {
        match action {
            Action::NoteOn { route, note, .. } => {
                assert!(
                    route.port < PORTS && route.channel < 16,
                    "{context}: {route:?}"
                );
                let active = self.outputs.active_notes(route.port);
                assert!(
                    !active.contains(&(route.channel, note)),
                    "{context}: NOTE ON {note} doubled on {route:?}"
                );
            }
            Action::NoteOff { route, .. } | Action::ChannelNotesOff { route } => {
                assert!(route.port < PORTS, "{context}: {route:?}");
            }
            Action::AllNotesOff { port } => assert!(port.is_none_or(|p| p < PORTS)),
            Action::Realtime { ports, .. } => {
                assert!(ports.iter().all(|p| p <= PORTS), "{context}: {ports:?}");
            }
        }
        crate::scheduler::apply(&mut self.outputs, action);
    }

    fn run_until(&mut self, until: Duration, context: &str) {
        while let Some(deadline) = self.engine.next_deadline() {
            if deadline > until {
                break;
            }
            self.clock.set(deadline);
            for ev in self.engine.poll(deadline) {
                self.apply(ev.action, context);
            }
        }
        self.clock.set(until);
    }

    fn send(&mut self, now: Duration, cmd: Cmd, context: &str) {
        let Some(cmd) = admit(&mut self.engine, &mut self.outputs, cmd) else {
            return;
        };
        for ev in self.engine.handle(now, cmd) {
            self.apply(ev.action, context);
        }
    }

    fn assert_silent(&self, context: &str) {
        for port in 0..PORTS {
            assert!(
                self.outputs.active_notes(port).is_empty(),
                "{context}: port {port} still sounds {:?}",
                self.outputs.active_notes(port)
            );
        }
    }

    fn assert_balanced(&self, context: &str) {
        for (i, mock) in self.ports.iter().enumerate() {
            let msgs = mock.messages();
            let count = |status: u8| msgs.iter().filter(|m| m[0] & 0xF0 == status).count();
            assert_eq!(count(0x90), count(0x80), "{context}: port {i}");
        }
    }
}

#[test]
fn random_commands_never_leave_a_note_hanging_on_any_of_the_three_ports() {
    let mut notes_played = [0usize; PORTS];
    let mut clocks_sent = 0;
    for seed in 0..SEEDS {
        let mut rng = Rng(seed);
        let mut rig = Rig::new();
        let mut now = Duration::ZERO;
        let mut history = Vec::new();
        for step in 0..COMMANDS {
            let ms = rng.pick(&[0, 0, 1, 7, 90, 480, 1_500, 2_000, 2_600, 5_000]);
            now += Duration::from_millis(ms);
            let context = format!("seed {seed} step {step} history {history:?}");
            rig.run_until(now, &context);
            let cmd = if rng.chance(8) {
                sync_command(&mut rng)
            } else {
                command(&mut rng)
            };
            history.push(
                format!("{ms}ms {cmd:?}")
                    .chars()
                    .take(60)
                    .collect::<String>(),
            );
            let silence = matches!(cmd, Cmd::Stop | Cmd::Panic);
            rig.send(now, cmd, &context);
            if silence {
                rig.assert_silent(&context);
            }
        }
        let context = format!("seed {seed} end");
        if seed % 2 == 0 {
            rig.send(now, Cmd::Stop, &context);
            rig.assert_silent(&context);
            rig.assert_balanced(&context);
            // the explicit Stop already stopped the clock, before any drop
            check_sync_stream(&rig.sync.messages(), &context);
        } else {
            // the outputs vanish while playing: their Drop has to release everything
            let Rig {
                engine,
                outputs,
                ports,
                sync,
                ..
            } = rig;
            drop(outputs);
            drop(engine);
            rig = Rig {
                engine: Engine::new(Config::default()),
                outputs: Outputs::new(),
                clock: VirtualClock::new(),
                ports,
                sync,
            };
            rig.assert_balanced(&context);
            check_sync_stream(&rig.sync.messages(), &context);
        }
        clocks_sent += check_sync_stream(&rig.sync.messages(), &context);
        for (played, mock) in notes_played.iter_mut().zip(&rig.ports) {
            *played += mock
                .messages()
                .iter()
                .filter(|m| m[0] & 0xF0 == 0x90)
                .count();
        }
    }
    assert!(
        notes_played.iter().sum::<usize>() > 10_000,
        "the random sequences played too little"
    );
    assert!(
        clocks_sent > 5_000,
        "the clock ran too little: {clocks_sent}"
    );
    // the Arp port (2) has to be exercised too, on its own default channel
    assert!(
        notes_played[2] > 2_000,
        "the Arp part played too little: {notes_played:?}"
    );
}
