//! The plugin core against a scripted host: sample-exact timing, transport start/stop/loop/seek,
//! tempo changes, missing transport, odd time signatures, plan handoff and live parameters.

use std::time::Duration;

use impro_engine::{bar_duration, Action, Cmd, Config, Engine};
use impro_plugin::{
    build_engine_plan, Block, Builder, MidiEvent, PluginCore, PluginState, Processor, Transport,
};

const SR: f64 = 48_000.0;
/// Samples per quarter note at 120 BPM and 48 kHz.
const BEAT_120: u64 = 24_000;
const BAR_120: u64 = 4 * BEAT_120;

const KEY: u32 = 100;
const ACCEPT: u32 = 110;
const PAD_MUTE: u32 = 200;
const APPLY: u32 = 901;

/// A scripted host transport.
struct Host {
    sample: u64,
    playing: bool,
    pos: f64,
    tempo: f64,
    sig: Option<(u8, u8)>,
    transport: bool,
    give_pos: bool,
}

impl Host {
    fn new(pos: f64) -> Self {
        Self {
            sample: 0,
            playing: true,
            pos,
            tempo: 120.0,
            sig: Some((4, 4)),
            transport: true,
            give_pos: true,
        }
    }

    fn block(&self, frames: u32) -> Block {
        Block {
            frames,
            sample_rate: SR,
            transport: self.transport.then_some(Transport {
                playing: self.playing,
                tempo_bpm: Some(self.tempo),
                pos_beats: self.give_pos.then_some(self.pos),
                time_sig: self.sig,
                bar_start_beats: None,
            }),
        }
    }

    fn advance(&mut self, frames: u32) {
        if self.playing {
            self.pos += f64::from(frames) / SR * self.tempo / 60.0;
        }
        self.sample += u64::from(frames);
    }
}

/// An event at its absolute sample.
type Ev = (u64, [u8; 3]);

struct Rig {
    builder: Builder,
    proc: Processor,
    host: Host,
    events: Vec<Ev>,
}

impl Rig {
    fn new(state: PluginState, pos: f64) -> Self {
        let (builder, proc) = PluginCore::new(state);
        Self {
            builder,
            proc,
            host: Host::new(pos),
            events: Vec::new(),
        }
    }

    /// One block; returns its events (also kept in `events`).
    fn step(&mut self, frames: u32) -> Vec<Ev> {
        let block = self.host.block(frames);
        let start = self.host.sample;
        let mut out: Vec<Ev> = Vec::new();
        let mut last = 0;
        self.proc.process_block(&block, &mut |e: MidiEvent| {
            assert!(
                e.offset < frames,
                "offset {} in a block of {frames}",
                e.offset
            );
            assert!(e.offset >= last, "events out of order");
            last = e.offset;
            out.push((start + u64::from(e.offset), e.bytes));
        });
        self.host.advance(frames);
        self.builder.maintain();
        self.events.extend_from_slice(&out);
        out
    }

    fn run_until_sample(&mut self, sample: u64, frames: u32) {
        while self.host.sample < sample {
            let n = (sample - self.host.sample).min(u64::from(frames)) as u32;
            self.step(n);
        }
    }

    fn run_blocks(&mut self, blocks: usize, frames: u32) -> Vec<Ev> {
        (0..blocks).flat_map(|_| self.step(frames)).collect()
    }
}

fn is_on(e: &Ev) -> bool {
    e.1[0] & 0xF0 == 0x90 && e.1[2] > 0
}

fn is_off(e: &Ev) -> bool {
    e.1[0] & 0xF0 == 0x80
}

fn is_cc123(e: &Ev) -> bool {
    e.1[0] & 0xF0 == 0xB0 && e.1[1] == 123
}

fn notes_only(events: &[Ev]) -> Vec<Ev> {
    events
        .iter()
        .copied()
        .filter(|e| is_on(e) || is_off(e))
        .collect()
}

fn ons_in(events: &[Ev], from: u64, to: u64) -> Vec<Ev> {
    events
        .iter()
        .copied()
        .filter(|e| is_on(e) && e.0 >= from && e.0 < to)
        .collect()
}

/// Every NOTE ON has its NOTE OFF, per (channel, note).
fn assert_balanced(events: &[Ev]) {
    let mut count = [[0i64; 128]; 16];
    for e in events {
        let (ch, note) = (usize::from(e.1[0] & 0x0F), usize::from(e.1[1]));
        if is_on(e) {
            count[ch][note] += 1;
        } else if is_off(e) {
            count[ch][note] -= 1;
        }
    }
    for (ch, notes) in count.iter().enumerate() {
        for (note, &c) in notes.iter().enumerate() {
            assert_eq!(c, 0, "channel {ch} note {note}: ON - OFF = {c}");
        }
    }
}

/// What a bare engine plays for `state` from engine time 0, as (sample, bytes) at 48 kHz.
fn reference(state: &PluginState, first_bar: u64, bpm: f64, until: Duration) -> Vec<Ev> {
    let plan = build_engine_plan(state).expect("plan");
    let mut engine = Engine::new(Config::default());
    let mut timed = engine.handle(Duration::ZERO, Cmd::SetBpm(bpm));
    timed.extend(engine.handle(
        Duration::ZERO,
        Cmd::StartPlan {
            plan: Box::new(plan),
            first_bar,
        },
    ));
    timed.extend(engine.poll(until));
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
                Action::NoteOff { route, note } => Some((sample, [0x80 | route.channel, note, 0])),
                _ => None,
            }
        })
        .collect()
}

fn shifted(events: &[Ev], by: u64) -> Vec<Ev> {
    events.iter().map(|&(s, b)| (s + by, b)).collect()
}

fn stop_and_settle(rig: &mut Rig) -> Vec<Ev> {
    rig.host.playing = false;
    let out = rig.run_blocks(3, 512);
    assert!(rig.proc.active_notes().is_empty());
    out
}

#[test]
fn a_offsets_follow_engine_times_for_every_block_size() {
    let total = 5 * BAR_120 + 12_345;
    let expected: Vec<Ev> = reference(&PluginState::default(), 0, 120.0, Duration::from_secs(20))
        .into_iter()
        .filter(|e| e.0 < total)
        .collect();
    assert!(expected.len() > 50);
    let mut streams = Vec::new();
    for frames in [64, 480, 1000, 4096] {
        let mut rig = Rig::new(PluginState::default(), 0.0);
        rig.run_until_sample(total, frames);
        let got = notes_only(&rig.events);
        assert_eq!(got, expected, "block size {frames}");
        streams.push(rig.events.clone());
    }
    assert!(streams.windows(2).all(|w| w[0] == w[1]));
}

#[test]
fn b_start_mid_bar_waits_for_the_next_host_bar() {
    let state = PluginState::default();
    // bar 3 (counting from 1) spans beats 8..12; the host starts at beat 10
    let mut rig = Rig::new(state.clone(), 10.0);
    rig.run_until_sample(BAR_120, 480);
    let first = rig.events.iter().find(|e| is_on(e)).expect("a note");
    assert_eq!(first.0, 2 * BEAT_120, "first NOTE ON exactly on beat 12");
    let engine = rig.proc.engine_state();
    assert_eq!(engine.bar, 3);
    let params = &state.setup.params;
    let chords = params.clamped_bars() as u64;
    assert_eq!(
        engine.chord_index as u64,
        (3 / params.chord_bars.bars()) % chords
    );
    let want = ons_in(&reference(&state, 3, 120.0, Duration::ZERO), 0, 1);
    assert_eq!(
        ons_in(&rig.events, first.0, first.0 + 1),
        shifted(&want, first.0)
    );
}

#[test]
fn c_stop_silences_everything_at_offset_zero() {
    let mut rig = Rig::new(PluginState::default(), 0.0);
    // between grid steps, so no note starts on the stop sample
    rig.run_until_sample(3 * BAR_120 + 30_100, 500);
    let sounding: Vec<(u8, u8)> = rig
        .proc
        .active_notes()
        .iter()
        .map(|(route, note)| (route.channel, note))
        .collect();
    assert!(!sounding.is_empty());
    rig.host.playing = false;
    let start = rig.host.sample;
    let out = rig.step(500);
    assert!(out.iter().all(|e| e.0 == start), "everything at offset 0");
    let mut offs: Vec<(u8, u8)> = out
        .iter()
        .filter(|e| is_off(e))
        .map(|e| (e.1[0] & 0x0F, e.1[1]))
        .collect();
    offs.sort_unstable();
    let mut sounding_sorted = sounding.clone();
    sounding_sorted.sort_unstable();
    assert_eq!(offs, sounding_sorted);
    let cc: Vec<u8> = out
        .iter()
        .filter(|e| is_cc123(e))
        .map(|e| e.1[0] & 0x0F)
        .collect();
    assert_eq!(cc, [0, 1, 2], "CC 123 on every used channel");
    assert!(rig.proc.active_notes().is_empty());
    assert!(rig.run_blocks(200, 500).is_empty(), "silence after stop");
    assert_balanced(&rig.events);
}

#[test]
fn d_loop_and_seek_restart_on_bar_boundaries() {
    let state = PluginState::default();
    let mut rig = Rig::new(state.clone(), 0.0);
    rig.run_until_sample(3 * BAR_120 + BAR_120 / 2 + 77, 512);
    // loop back to the start of bar 1 (beat 4)
    rig.host.pos = 4.0;
    let start = rig.host.sample;
    let out = rig.step(512);
    assert!(out.iter().any(is_cc123), "flush on the loop");
    let first_on = out.iter().position(is_on).expect("restart at once");
    assert!(out[..first_on].iter().all(|e| e.0 == start && !is_on(e)));
    assert_eq!(out[first_on].0, start, "restart on the boundary sample");
    assert_eq!(rig.proc.engine_state().bar, 1);
    let want = ons_in(&reference(&state, 1, 120.0, Duration::ZERO), 0, 1);
    assert_eq!(ons_in(&out, start, start + 1), shifted(&want, start));
    rig.run_blocks(100, 512);
    // seek into the middle of bar 2 (beat 9): silence until beat 12
    rig.host.pos = 9.0;
    let start = rig.host.sample;
    let out = rig.step(512);
    assert!(out.iter().any(is_cc123));
    assert!(!out.iter().any(is_on));
    rig.run_until_sample(start + 4 * BEAT_120, 512);
    let next = rig
        .events
        .iter()
        .find(|e| e.0 >= start && is_on(e))
        .expect("restart");
    assert_eq!(next.0, start + 3 * BEAT_120);
    assert_eq!(rig.proc.engine_state().bar, 3);
    stop_and_settle(&mut rig);
    assert_balanced(&rig.events);
}

/// Samples of engine time `ns` at 48 kHz.
fn sample_of(ns: u128) -> u64 {
    ((ns as f64) * SR / 1e9).round() as u64
}

#[test]
fn e_tempo_change_takes_effect_from_the_next_bar() {
    let mut rig = Rig::new(PluginState::default(), 0.0);
    // beat 6 = the middle of bar 1
    rig.run_until_sample(6 * BEAT_120, 480);
    rig.host.tempo = 121.0;
    rig.run_until_sample(12 * BEAT_120, 480);
    assert!(
        !rig.events.iter().any(is_cc123),
        "no resync for a small change"
    );
    // bar 2 starts after a full 120 BPM bar, bar 3 after a 121 BPM one
    let bar2 = 2 * BAR_120;
    let bar3 = sample_of(4_000_000_000 + bar_duration(121.0).as_nanos());
    let pad_ons: Vec<u64> = rig
        .events
        .iter()
        .filter(|e| is_on(e) && e.1[0] & 0x0F == 0)
        .map(|e| e.0)
        .collect();
    assert!(pad_ons.contains(&bar2), "{pad_ons:?}");
    assert!(pad_ons.contains(&bar3), "{pad_ons:?}");
    assert!(!pad_ons.iter().any(|&s| s > bar2 && s < bar3));
    assert_eq!(rig.proc.engine_state().bpm, 121.0);
    stop_and_settle(&mut rig);
    assert_balanced(&rig.events);
}

#[test]
fn e_large_tempo_drift_resyncs_on_the_next_host_bar() {
    let mut rig = Rig::new(PluginState::default(), 0.0);
    let change = 6 * BEAT_120;
    rig.run_until_sample(change, 480);
    rig.host.tempo = 60.0;
    // at 60 BPM beat 8 comes two seconds later
    let beat8 = change + 2 * 48_000;
    rig.run_until_sample(beat8 + 480, 480);
    let flush = rig
        .events
        .iter()
        .find(|e| is_cc123(e))
        .expect("resync flush")
        .0;
    assert!(
        flush > change && flush < change + 4_800,
        "resync soon after the change"
    );
    let next = rig
        .events
        .iter()
        .find(|e| e.0 > flush && is_on(e))
        .expect("restart");
    assert_eq!(next.0, beat8);
    assert_eq!(rig.proc.engine_state().bar, 2);
    stop_and_settle(&mut rig);
    assert_balanced(&rig.events);
}

#[test]
fn f_without_transport_the_plugin_stays_silent() {
    let mut rig = Rig::new(PluginState::default(), 0.0);
    rig.host.transport = false;
    assert!(rig.run_blocks(300, 512).is_empty());
    assert!(!rig.proc.is_playing());
    rig.host.transport = true;
    rig.host.playing = false;
    assert!(rig.run_blocks(300, 512).is_empty());
    // playing without a position: start at once and run free
    rig.host.playing = true;
    rig.host.give_pos = false;
    let start = rig.host.sample;
    let out = rig.step(512);
    assert_eq!(out.iter().find(|e| is_on(e)).expect("note").0, start);
    assert_eq!(rig.proc.engine_state().bar, 0);
    rig.run_blocks(400, 512);
    assert!(
        !rig.events.iter().any(is_cc123),
        "no jump detection without a position"
    );
    // transport disappears while playing: treated as a stop
    rig.host.transport = false;
    let out = rig.step(512);
    assert!(out.iter().any(is_cc123));
    assert!(rig.proc.active_notes().is_empty());
    assert!(rig.run_blocks(100, 512).is_empty());
    assert_balanced(&rig.events);
}

#[test]
fn g_three_four_warns_and_keeps_four_quarter_bars() {
    let mut rig = Rig::new(PluginState::default(), 2.0);
    rig.host.sig = Some((3, 4));
    rig.run_until_sample(BAR_120, 480);
    assert!(rig.proc.time_signature_warning());
    assert!(rig.builder.status().time_signature_warning);
    let first = rig.events.iter().find(|e| is_on(e)).expect("a note");
    assert_eq!(first.0, 2 * BEAT_120, "bar 1 starts at beat 4, not 3");
    assert_eq!(rig.proc.engine_state().bar, 1);
    rig.host.sig = Some((4, 4));
    rig.step(480);
    assert!(!rig.proc.time_signature_warning());
}

fn with_accept(mode: f64) -> PluginState {
    let mut state = PluginState::default();
    impro_plugin::param_by_id(ACCEPT)
        .unwrap()
        .set(&mut state, mode);
    state
}

fn with_key(mut state: PluginState, key: f64) -> PluginState {
    impro_plugin::param_by_id(KEY).unwrap().set(&mut state, key);
    state
}

#[test]
fn h_key_change_enters_at_the_next_bar() {
    let old = with_accept(0.0);
    let new = with_key(old.clone(), 5.0);
    let mut rig = Rig::new(old.clone(), 0.0);
    rig.run_until_sample(5 * BEAT_120, 480);
    assert!(rig.builder.set_param(KEY, 5.0));
    rig.run_until_sample(4 * BAR_120, 480);
    let until = Duration::from_secs(10);
    let (ref_old, ref_new) = (
        reference(&old, 0, 120.0, until),
        reference(&new, 0, 120.0, until),
    );
    assert_ne!(ref_old, ref_new);
    let bar = |events: &[Ev], n: u64| ons_in(events, n * BAR_120, (n + 1) * BAR_120);
    assert_eq!(bar(&rig.events, 1), bar(&ref_old, 1));
    assert_eq!(bar(&rig.events, 2), bar(&ref_new, 2));
    assert_eq!(bar(&rig.events, 3), bar(&ref_new, 3));
    stop_and_settle(&mut rig);
    assert_balanced(&rig.events);
}

/// The change (applied at bar 1 or, with `apply_at_bar`, by the Apply trigger then) enters with
/// the next sequence: 8 chords of one bar, so at bar 8.
fn enters_at_next_sequence(mode: f64, apply_at_bar: Option<u64>) {
    let old = with_accept(mode);
    let new = with_key(old.clone(), 7.0);
    assert_eq!(old.setup.params.clamped_bars(), 8);
    let mut rig = Rig::new(old.clone(), 0.0);
    rig.run_until_sample(5 * BEAT_120, 480);
    rig.builder.set_param(KEY, 7.0);
    if let Some(bar) = apply_at_bar {
        assert!(rig.builder.status().changes_waiting);
        rig.run_until_sample(bar * BAR_120 + 1_000, 480);
        rig.builder.set_param(APPLY, 1.0);
        rig.builder.set_param(APPLY, 0.0);
        assert!(!rig.builder.status().changes_waiting);
    }
    rig.run_until_sample(10 * BAR_120, 480);
    let until = Duration::from_secs(20);
    let (ref_old, ref_new) = (
        reference(&old, 0, 120.0, until),
        reference(&new, 0, 120.0, until),
    );
    let bar = |events: &[Ev], n: u64| ons_in(events, n * BAR_120, (n + 1) * BAR_120);
    for n in 1..8 {
        assert_eq!(
            bar(&rig.events, n),
            bar(&ref_old, n),
            "bar {n} keeps the old plan"
        );
    }
    for n in 8..10 {
        assert_eq!(
            bar(&rig.events, n),
            shifted(&bar(&ref_new, n - 8), 8 * BAR_120),
            "bar {n} plays the new progression from its chord 0"
        );
    }
    stop_and_settle(&mut rig);
    assert_balanced(&rig.events);
}

#[test]
fn h_key_change_enters_at_the_next_sequence() {
    enters_at_next_sequence(1.0, None);
}

#[test]
fn h_key_change_waits_for_apply_then_the_next_sequence() {
    enters_at_next_sequence(2.0, Some(3));
}

#[test]
fn h_without_apply_the_change_never_enters_while_playing() {
    let old = with_accept(2.0);
    let mut rig = Rig::new(old.clone(), 0.0);
    rig.run_until_sample(5 * BEAT_120, 480);
    rig.builder.set_param(KEY, 7.0);
    rig.run_until_sample(10 * BAR_120, 480);
    let ref_old = reference(&old, 0, 120.0, Duration::from_secs(20));
    assert_eq!(
        ons_in(&rig.events, 0, 10 * BAR_120),
        ons_in(&ref_old, 0, 10 * BAR_120)
    );
    // after a stop the waiting change is applied, so the next start plays it
    stop_and_settle(&mut rig);
    assert!(!rig.builder.status().changes_waiting);
}

#[test]
fn h_mute_takes_effect_in_the_next_block() {
    let mut rig = Rig::new(with_accept(0.0), 0.0);
    rig.run_until_sample(5 * BEAT_120, 480);
    let pad_sounding: Vec<u8> = rig
        .proc
        .active_notes()
        .iter()
        .filter(|(r, _)| r.channel == 0)
        .map(|(_, n)| n)
        .collect();
    assert!(!pad_sounding.is_empty());
    rig.builder.set_param(PAD_MUTE, 1.0);
    let start = rig.host.sample;
    let out = rig.step(480);
    let offs: Vec<u8> = out
        .iter()
        .filter(|e| is_off(e) && e.0 == start && e.1[0] & 0x0F == 0)
        .map(|e| e.1[1])
        .collect();
    assert_eq!(offs, pad_sounding);
    rig.run_until_sample(4 * BAR_120, 480);
    assert!(!rig
        .events
        .iter()
        .any(|e| e.0 >= start && is_on(e) && e.1[0] & 0x0F == 0));
    // unmuted, a stepped part plays again from its next step (here the next bar)
    rig.run_until_sample(4 * BAR_120 + BEAT_120, 480);
    rig.builder.set_param(PAD_MUTE, 0.0);
    rig.run_until_sample(5 * BAR_120 + 10, 480);
    assert!(rig
        .events
        .iter()
        .any(|e| e.0 == 5 * BAR_120 && is_on(e) && e.1[0] & 0x0F == 0));
    stop_and_settle(&mut rig);
    assert_balanced(&rig.events);
}

#[test]
fn reset_flushes_and_restarts_on_the_next_bar() {
    let mut rig = Rig::new(PluginState::default(), 0.0);
    rig.run_until_sample(BAR_120 + 1_000, 256);
    assert!(!rig.proc.active_notes().is_empty());
    let mut flushed = Vec::new();
    rig.proc.reset(&mut |e| flushed.push(e));
    assert!(flushed.iter().all(|e| e.offset == 0));
    assert!(flushed.iter().any(|e| e.is_all_notes_off()));
    assert!(rig.proc.active_notes().is_empty());
    let start = rig.host.sample;
    rig.run_until_sample(3 * BAR_120, 256);
    let next = rig
        .events
        .iter()
        .find(|e| e.0 >= start && is_on(e))
        .unwrap();
    assert_eq!(next.0, 2 * BAR_120);
}

#[test]
fn the_monitor_follows_position_queue_waiting_changes_and_host_tempo() {
    let mut rig = Rig::new(with_accept(1.0), 0.0);
    let monitor = rig.builder.monitor();
    assert_eq!(monitor.feedback().host_tempo, None, "no block yet");
    rig.run_until_sample(3 * BAR_120 + BEAT_120, 480);
    let fb = monitor.feedback();
    assert!(fb.status.playing);
    assert_eq!(fb.bar, 3);
    assert_eq!(fb.chord_index, rig.proc.engine_state().chord_index);
    assert_eq!(fb.host_tempo, Some(120.0));
    assert!(!fb.replacement_queued);

    // "From sequence": the new key is queued in the engine until bar 8
    rig.builder.set_param(KEY, 7.0);
    rig.step(480);
    assert!(monitor.feedback().replacement_queued);
    rig.run_until_sample(8 * BAR_120 + BEAT_120, 480);
    let fb = monitor.feedback();
    assert!(!fb.replacement_queued);
    assert_eq!(fb.bar, 8);

    // "From sequence + Apply": the change waits for the trigger
    rig.builder.set_param(ACCEPT, 2.0);
    rig.builder.set_param(KEY, 2.0);
    assert!(monitor.feedback().status.changes_waiting);
    rig.builder.set_param(APPLY, 1.0);
    assert!(!monitor.feedback().status.changes_waiting);

    rig.host.transport = false;
    rig.step(480);
    let fb = monitor.feedback();
    assert_eq!(fb.host_tempo, None);
    assert!(!fb.status.playing);
}

#[test]
fn a_seed_set_in_a_ui_follows_the_accept_mode() {
    let mut rig = Rig::new(with_accept(2.0), 0.0);
    rig.run_until_sample(BAR_120 + BEAT_120, 480);
    let seed = rig.builder.state().setup.params.seed;
    rig.builder.set_seed(seed ^ 0xFF);
    assert_eq!(rig.builder.state().setup.params.seed, seed ^ 0xFF);
    assert!(rig.builder.status().changes_waiting, "waits for Apply");
}

const MANUAL: u32 = 117;
const NEXT_CHORD: u32 = 902;
const CHORD_1: u32 = 903;

/// Fires trigger `id` once (a rising edge, then back to 0).
fn pulse(builder: &mut Builder, id: u32) {
    builder.set_param(id, 1.0);
    builder.set_param(id, 0.0);
}

fn chords(state: &PluginState) -> usize {
    state.setup.params.clamped_bars()
}

#[test]
fn the_manual_parameter_switches_the_engine_also_while_stopped() {
    let mut rig = Rig::new(PluginState::default(), 0.0);
    rig.host.playing = false;
    let monitor = rig.builder.monitor();
    rig.step(480);
    assert!(!rig.proc.engine_state().manual && !monitor.feedback().manual);
    rig.builder.set_param(MANUAL, 1.0);
    rig.step(480);
    assert!(rig.proc.engine_state().manual);
    assert!(monitor.feedback().manual);
    rig.builder.set_param(MANUAL, 0.0);
    rig.step(480);
    assert!(!rig.proc.engine_state().manual && !monitor.feedback().manual);
}

#[test]
fn a_chord_trigger_in_manual_mode_jumps_at_the_next_host_bar() {
    let mut state = PluginState::default();
    impro_plugin::param_by_id(MANUAL)
        .unwrap()
        .set(&mut state, 1.0);
    assert!(chords(&state) >= 3);
    let mut rig = Rig::new(state, 0.0);
    let monitor = rig.builder.monitor();
    rig.run_until_sample(2 * BAR_120 + BEAT_120, 480);
    assert_eq!(
        rig.proc.engine_state().chord_index,
        0,
        "manual holds chord 0"
    );
    assert!(monitor.feedback().manual);

    pulse(&mut rig.builder, CHORD_1 + 2);
    rig.step(480);
    assert_eq!(monitor.feedback().queued_chord, Some(2));
    assert_eq!(monitor.feedback().chord_index, 0, "not before the bar");
    // the jump lands exactly on the host bar boundary
    rig.run_until_sample(3 * BAR_120 - 1, 480);
    assert_eq!(rig.proc.engine_state().chord_index, 0);
    rig.run_until_sample(3 * BAR_120 + 480, 480);
    let fb = monitor.feedback();
    assert_eq!((fb.bar, fb.chord_index, fb.queued_chord), (3, 2, None));
    rig.run_until_sample(6 * BAR_120 + 480, 480);
    assert_eq!(rig.proc.engine_state().chord_index, 2, "held");

    pulse(&mut rig.builder, NEXT_CHORD);
    rig.step(480);
    assert_eq!(
        monitor.feedback().queued_chord,
        Some(3 % chords(rig.builder.state()))
    );
    rig.run_until_sample(7 * BAR_120 + 480, 480);
    assert_eq!(
        rig.proc.engine_state().chord_index,
        3 % chords(rig.builder.state())
    );

    // a host relocation restarts from chord 0
    rig.host.pos = 32.0;
    rig.run_until_sample(9 * BAR_120 + 480, 480);
    assert!(rig.proc.is_playing());
    assert_eq!(rig.proc.engine_state().chord_index, 0);
    assert!(rig.proc.engine_state().manual);
}

#[test]
fn chord_triggers_are_ignored_in_auto_mode_and_while_stopped() {
    let state = PluginState::default();
    let mut rig = Rig::new(state.clone(), 0.0);
    let monitor = rig.builder.monitor();
    rig.run_until_sample(BAR_120 + BEAT_120, 480);
    pulse(&mut rig.builder, CHORD_1 + 3);
    pulse(&mut rig.builder, NEXT_CHORD);
    rig.step(480);
    assert_eq!(monitor.feedback().queued_chord, None);
    rig.run_until_sample(2 * BAR_120 + 480, 480);
    let params = &state.setup.params;
    let auto = (2 / params.chord_bars.bars()) as usize % chords(&state);
    assert_eq!(rig.proc.engine_state().chord_index, auto);

    // a jump requested while stopped is dropped, not kept for the start
    rig.builder.set_param(MANUAL, 1.0);
    rig.host.playing = false;
    rig.step(480);
    pulse(&mut rig.builder, CHORD_1 + 2);
    rig.step(480);
    rig.host.playing = true;
    rig.host.pos = 0.0;
    rig.run_until_sample(rig.host.sample + 2 * BAR_120, 480);
    assert!(rig.proc.is_playing());
    assert_eq!(rig.proc.engine_state().chord_index, 0);
    assert_eq!(monitor.feedback().queued_chord, None);
}
