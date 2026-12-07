//! Key modulation bridges in the plugin core on a scripted host: with `key_change = Bridge` a key
//! change while playing plays the 2 bridge chords (as `impro_core::bridge(from, to)`), then the
//! target plan; with `Jump` no bridge; the feedback follows the bridge; a relocation during the
//! bridge restarts without it; `process_block` never touches the heap; NOTE ON/OFF balance.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::time::Duration;

use impro_core::{bridge, bridge_labels, Key};
use impro_engine::{Action, Cmd, Config, Engine};
use impro_plugin::{
    build_engine_plan, Block, BridgeState, Builder, Feedback, MidiEvent, Monitor, PluginCore,
    PluginState, Processor, Transport,
};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static HEAP_CALLS: Cell<u64> = const { Cell::new(0) };
}

struct CountingAlloc;

fn count_call() {
    if COUNTING.try_with(Cell::get).unwrap_or(false) {
        let _ = HEAP_CALLS.try_with(|n| n.set(n.get() + 1));
    }
}

// SAFETY: every call is forwarded unchanged to `System`; counting only touches const-initialised
// thread-local cells, which never allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_call();
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_call();
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_call();
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_call();
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

const SR: f64 = 48_000.0;
/// Samples per bar at 120 BPM and 48 kHz.
const BAR: u64 = 96_000;
const FRAMES: u32 = 480;

const KEY: u32 = 100;
const ACCEPT: u32 = 110;
const KEY_CHANGE: u32 = 118;
/// Accept modes: "From bar", "From sequence".
const FROM_BAR: f64 = 0.0;
const FROM_SEQUENCE: f64 = 1.0;
const JUMP: f64 = 0.0;
const BRIDGE: f64 = 1.0;
const G: f64 = 7.0;
/// MIDI channels of Pad and Bass (parameters 1 and 2).
const PAD: u8 = 0;
const BASS: u8 = 1;
/// Chords in the default progression (one bar each).
const SEQUENCE: u64 = 8;

type Ev = (u64, [u8; 3]);

struct Rig {
    builder: Builder,
    monitor: Monitor,
    proc: Processor,
    sample: u64,
    pos: f64,
    playing: bool,
    events: Vec<Ev>,
    /// Feedback read after each block, with the sample of the block end.
    feedback: Vec<(u64, Feedback)>,
    heap_calls: u64,
}

impl Rig {
    fn new(accept: f64, key_change: f64) -> Self {
        let (mut builder, proc) = PluginCore::new(PluginState::default());
        builder.set_param(ACCEPT, accept);
        builder.set_param(KEY_CHANGE, key_change);
        let monitor = builder.monitor();
        Self {
            builder,
            monitor,
            proc,
            sample: 0,
            pos: 0.0,
            playing: true,
            events: Vec::new(),
            feedback: Vec::new(),
            heap_calls: 0,
        }
    }

    fn step(&mut self) {
        let block = Block {
            frames: FRAMES,
            sample_rate: SR,
            transport: Some(Transport {
                playing: self.playing,
                tempo_bpm: Some(120.0),
                pos_beats: Some(self.pos),
                time_sig: Some((4, 4)),
                bar_start_beats: None,
            }),
        };
        let start = self.sample;
        let mut out = [(0u64, [0u8; 3]); 256];
        let mut n = 0;
        HEAP_CALLS.with(|c| c.set(0));
        COUNTING.with(|c| c.set(true));
        self.proc.process_block(&block, &mut |e: MidiEvent| {
            out[n] = (start + u64::from(e.offset), e.bytes);
            n += 1;
        });
        COUNTING.with(|c| c.set(false));
        self.heap_calls += HEAP_CALLS.with(Cell::get);
        self.events.extend_from_slice(&out[..n]);
        if self.playing {
            self.pos += f64::from(FRAMES) / SR * 2.0;
        }
        self.sample += u64::from(FRAMES);
        self.builder.maintain();
        self.feedback.push((self.sample, self.monitor.feedback()));
    }

    fn run_until(&mut self, sample: u64) {
        while self.sample < sample {
            self.step();
        }
    }

    /// The feedback read in the middle of `bar`.
    fn feedback_in(&self, bar: u64) -> Feedback {
        let mid = bar * BAR + BAR / 2;
        self.feedback
            .iter()
            .find(|(s, _)| *s >= mid)
            .expect("feedback in the bar")
            .1
    }

    fn stop_and_settle(&mut self) {
        self.playing = false;
        for _ in 0..3 {
            self.step();
        }
        assert!(self.proc.active_notes().is_empty());
    }
}

fn is_on(b: &[u8; 3]) -> bool {
    b[0] & 0xF0 == 0x90 && b[2] > 0
}

fn is_off(b: &[u8; 3]) -> bool {
    b[0] & 0xF0 == 0x80 || (b[0] & 0xF0 == 0x90 && b[2] == 0)
}

/// Pitch classes of the NOTE ONs on `channel` in `bar` (bar 0 starts at sample 0).
fn pcs(events: &[Ev], channel: u8, bar: u64) -> BTreeSet<u8> {
    events
        .iter()
        .filter(|(s, b)| is_on(b) && b[0] & 0x0F == channel && *s / BAR == bar)
        .map(|(_, b)| b[1] % 12)
        .collect()
}

/// The first NOTE ON on `channel` in `bar`.
fn first_note(events: &[Ev], channel: u8, bar: u64) -> Option<u8> {
    events
        .iter()
        .find(|(s, b)| is_on(b) && b[0] & 0x0F == channel && *s / BAR == bar)
        .map(|(_, b)| b[1])
}

fn assert_balanced(events: &[Ev]) {
    let mut count = [[0i64; 128]; 16];
    for (_, b) in events {
        let (ch, note) = (usize::from(b[0] & 0x0F), usize::from(b[1]));
        if is_on(b) {
            count[ch][note] += 1;
        } else if is_off(b) {
            count[ch][note] -= 1;
        }
    }
    for (ch, notes) in count.iter().enumerate() {
        for (note, &c) in notes.iter().enumerate() {
            assert_eq!(c, 0, "channel {ch} note {note}: ON - OFF = {c}");
        }
    }
}

/// What a bare engine plays for `state` from bar 0, as (sample, bytes).
fn reference(state: &PluginState, bars: u64) -> Vec<Ev> {
    let plan = build_engine_plan(state).expect("plan");
    let mut engine = Engine::new(Config::default());
    let mut timed = engine.handle(Duration::ZERO, Cmd::SetBpm(120.0));
    timed.extend(engine.handle(
        Duration::ZERO,
        Cmd::StartPlan {
            plan: Box::new(plan),
            first_bar: 0,
        },
    ));
    timed.extend(engine.poll(Duration::from_secs(2 * bars)));
    timed
        .iter()
        .filter_map(|t| {
            let sample = (t.at.as_nanos() as f64 * SR / 1e9).round() as u64;
            match t.action {
                Action::NoteOn {
                    route,
                    note,
                    velocity,
                } => Some((sample, [0x90 | route.channel, note, velocity])),
                _ => None,
            }
        })
        .collect()
}

fn keys(rig: &Rig, to_root: f64) -> (Key, Key, PluginState) {
    let from = PluginState::default().setup.params.key();
    let mut target = rig.builder.state().clone();
    target.setup.params.root = to_root as u8;
    let to = target.setup.params.key();
    assert_ne!(from, to);
    (from, to, target)
}

/// The bridge chords sound in `bars` (Pad: chord tones only; Bass: the chord root).
fn assert_bridge_in(rig: &Rig, from: Key, to: Key, bars: [u64; 2]) {
    let chords = bridge(from, to).expect("a bridge C -> G");
    for (i, (bar, chord)) in bars.into_iter().zip(chords).enumerate() {
        let want: BTreeSet<u8> = chord.pitch_classes(to).iter().map(|p| p.value()).collect();
        let got = pcs(&rig.events, PAD, bar);
        assert!(!got.is_empty(), "pad silent in bridge bar {bar}");
        assert!(
            got.is_subset(&want),
            "bridge chord {i} in bar {bar}: {got:?} not in {want:?}"
        );
        let bass = first_note(&rig.events, BASS, bar).expect("bass in the bridge");
        assert_eq!(bass % 12, chord.root_pitch_class(to).value(), "bar {bar}");
        assert_eq!(
            rig.feedback_in(bar).bridge,
            Some(BridgeState {
                index: i as u8,
                len: 2
            }),
            "feedback in bar {bar}"
        );
    }
}

/// From `first`, the target plan sounds as it would from its own start (chord `bar - first`).
fn assert_target_from(rig: &Rig, target: &PluginState, first: u64, bars: u64) {
    let want = reference(target, bars + 1);
    for k in 1..bars {
        let got = pcs(&rig.events, PAD, first + k);
        assert_eq!(
            got,
            pcs(&want, PAD, k),
            "target chord {k} in bar {}",
            first + k
        );
        assert_eq!(rig.feedback_in(first + k).bridge, None);
    }
}

#[test]
fn bridge_from_bar_plays_two_bridge_bars_then_the_target() {
    let mut rig = Rig::new(FROM_BAR, BRIDGE);
    rig.run_until(2 * BAR + BAR / 2);
    let (from, to, target) = keys(&rig, G);
    assert!(rig.builder.set_param(KEY, G));
    rig.run_until(3 * BAR + BAR / 2);
    let bridges = rig.monitor.bridges();
    let info = bridges.playing.expect("the playing bridge");
    assert_eq!((info.from, info.to), (from, to));
    let chords = bridge(from, to).unwrap();
    assert_eq!(info.labels, bridge_labels(to, &chords));
    assert_eq!(bridges.queued, None);
    rig.run_until(9 * BAR);
    assert_bridge_in(&rig, from, to, [3, 4]);
    assert_target_from(&rig, &target, 5, 4);
    assert!(!rig.feedback_in(6).landing);
    rig.stop_and_settle();
    assert_balanced(&rig.events);
    assert_eq!(rig.heap_calls, 0, "process_block touched the heap");
}

/// A seed whose target progression does not start on I, so the bridge ends in a landing.
fn seed_with_landing(rig: &Rig) -> u64 {
    let from = rig.builder.state().setup.clone();
    (1..200)
        .find(|&seed| {
            let mut now = from.clone();
            now.params.root = G as u8;
            now.params.key_change = impro_model::logic::KeyChange::Bridge;
            now.params.seed = seed;
            impro_model::logic_parts::build_replace(&from, &now)
                .ok()
                .and_then(|p| p.bridge)
                .is_some_and(|b| b.landing.is_some())
        })
        .expect("a seed that starts the target off I")
}

#[test]
fn landing_is_reported_while_chord_i_lands_after_the_bridge() {
    let mut rig = Rig::new(FROM_BAR, BRIDGE);
    rig.builder.set_seed(seed_with_landing(&rig));
    rig.run_until(2 * BAR + BAR / 2);
    assert!(rig.builder.set_param(KEY, G));
    rig.run_until(9 * BAR);
    let landing_bars: Vec<u64> = (2..9).filter(|&b| rig.feedback_in(b).landing).collect();
    assert_eq!(landing_bars, [5], "landing on the first target bar only");
    assert_eq!(rig.feedback_in(5).bridge, None);
    let info = rig
        .monitor
        .bridges()
        .playing
        .expect("the bridge of the plan");
    let view = impro_model::logic::bridge_view_of(None, true, Some(&info), None).unwrap();
    assert!(view.landing && view.playing);
    assert_eq!(view.landing_label, info.landing_label);
    rig.stop_and_settle();
    assert_balanced(&rig.events);
}

#[test]
fn bridge_from_sequence_takes_the_last_two_bars_of_the_sequence() {
    let mut rig = Rig::new(FROM_SEQUENCE, BRIDGE);
    rig.run_until(BAR + BAR / 2);
    let (from, to, target) = keys(&rig, G);
    rig.builder.set_param(KEY, G);
    rig.run_until(2 * BAR + BAR / 2);
    let waiting = rig.feedback_in(2);
    assert!(waiting.replacement_queued);
    assert_eq!(waiting.bridge, None);
    let queued = rig.monitor.bridges().queued.expect("the queued bridge");
    assert_eq!((queued.from, queued.to), (from, to));
    rig.run_until((SEQUENCE + 5) * BAR);
    assert_eq!(rig.feedback_in(5).bridge, None);
    assert_bridge_in(&rig, from, to, [SEQUENCE - 2, SEQUENCE - 1]);
    assert_target_from(&rig, &target, SEQUENCE, 4);
    rig.stop_and_settle();
    assert_balanced(&rig.events);
    assert_eq!(rig.heap_calls, 0, "process_block touched the heap");
}

#[test]
fn jump_replaces_without_a_bridge() {
    let mut rig = Rig::new(FROM_BAR, JUMP);
    rig.run_until(2 * BAR + BAR / 2);
    let (_, _, target) = keys(&rig, G);
    rig.builder.set_param(KEY, G);
    rig.run_until(8 * BAR);
    assert!(rig.feedback.iter().all(|(_, f)| f.bridge.is_none()));
    assert_eq!(rig.monitor.bridges().playing, None);
    // "From bar" keeps the bar phase: bar n plays chord n of the new progression
    let want = reference(&target, 8);
    for bar in 3..8 {
        assert_eq!(
            pcs(&rig.events, PAD, bar),
            pcs(&want, PAD, bar),
            "bar {bar}"
        );
    }
    rig.stop_and_settle();
    assert_balanced(&rig.events);
    assert_eq!(rig.heap_calls, 0, "process_block touched the heap");
}

#[test]
fn relocation_during_the_bridge_restarts_without_it() {
    let mut rig = Rig::new(FROM_BAR, BRIDGE);
    rig.run_until(2 * BAR + BAR / 2);
    let (_, _, target) = keys(&rig, G);
    rig.builder.set_param(KEY, G);
    rig.run_until(3 * BAR + BAR / 2);
    assert!(rig.feedback_in(3).bridge.is_some());
    // the host jumps to bar 16 (beat 64) in the middle of the bridge
    rig.pos = 64.0;
    let seek = rig.sample;
    rig.run_until(seek + 6 * BAR);
    let after: Vec<_> = rig.feedback.iter().filter(|(s, _)| *s > seek).collect();
    assert!(after.iter().all(|(_, f)| f.bridge.is_none()));
    // host bar b starts at sample seek + (b - 16) * BAR; the target plays at its host bar
    let want = reference(&target, 20);
    for b in 18..21 {
        let start = seek + (b - 16) * BAR;
        let got: BTreeSet<u8> = rig
            .events
            .iter()
            .filter(|(s, e)| is_on(e) && e[0] & 0x0F == PAD && (start..start + BAR).contains(s))
            .map(|(_, e)| e[1] % 12)
            .collect();
        assert_eq!(got, pcs(&want, PAD, b), "host bar {b}");
    }
    rig.stop_and_settle();
    assert_balanced(&rig.events);
    assert_eq!(rig.heap_calls, 0, "process_block touched the heap");
}

#[test]
fn a_bridge_starts_from_the_key_that_plays_not_from_a_queued_one() {
    let mut rig = Rig::new(FROM_SEQUENCE, BRIDGE);
    rig.run_until(BAR + BAR / 2);
    let from = PluginState::default().setup.params.key();
    rig.builder.set_param(KEY, G);
    rig.run_until(2 * BAR + BAR / 2);
    // D while the bridge to G waits: the queued bridge leads C -> D
    rig.builder.set_param(KEY, 2.0);
    rig.run_until(3 * BAR + BAR / 2);
    let queued = rig.monitor.bridges().queued.expect("the queued bridge");
    assert_eq!(queued.from, from);
    assert_eq!(queued.to, rig.builder.state().setup.params.key());
    rig.run_until((SEQUENCE + 1) * BAR);
    let playing = rig.feedback_in(SEQUENCE - 1);
    assert_eq!(playing.bridge.map(|b| b.index), Some(1));
    rig.stop_and_settle();
    assert_balanced(&rig.events);
    assert_eq!(rig.heap_calls, 0, "process_block touched the heap");
}
