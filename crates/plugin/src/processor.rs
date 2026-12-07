//! The real-time half of the plugin core: host blocks and transport in, timestamped MIDI out.
//!
//! # Time
//!
//! The processor counts samples since it was created and derives the engine time from them:
//! sample `n` is engine time `round(n * 1e9 / sr)` ns, and an engine event due at `at` lands on
//! sample `round(at * sr / 1e9)`, i.e. at offset `round(at * sr / 1e9) - block_start` of its
//! block (integer arithmetic, `sr` rounded to whole hertz). Each block polls the engine up to
//! the last nanosecond that still maps into the block, so the event stream does not depend on
//! how the host cuts the timeline into blocks. A change of the sample rate stops playback and
//! re-anchors the mapping at the current sample.
//!
//! # Transport
//!
//! A bar is always four quarter notes. A time signature that is not four quarter notes long
//! (3/4, 6/8, ...) still uses four-quarter bars and raises [`Processor::time_signature_warning`].
//! Host bars count from beat 0 (shifted by `bar_start_beats` modulo 4 when the host gives it for
//! a four-quarter signature); positions before beat 0 wait for beat 0.
//!
//! * **Start** (host starts playing): the engine starts on the next host bar boundary (or on the
//!   current sample when the position is on a boundary) with `first_bar` = that host bar number,
//!   so the progression is in phase with the host bars. The first notes fall exactly on the
//!   boundary sample.
//! * **Stop** (host stops, or reports no transport): engine `Stop` at offset 0 of the block, which
//!   sends NOTE OFF for every active note and CC 123 on every used channel; then silence.
//! * **Jump** (loop, seek): when the position at a block start differs from the one expected
//!   from the previous block by more than [`JUMP_THRESHOLD_BEATS`], everything is silenced at
//!   offset 0 and the engine restarts on the next bar boundary of the new position.
//! * **Tempo**: a new host tempo goes to the engine at once and takes effect from its next bar
//!   (bar lengths are fixed when a bar starts). When the engine position then differs from the
//!   host position by more than [`DRIFT_THRESHOLD_BEATS`], it is resynchronised like a jump.
//! * **No position** (`playing` but `pos_beats` is `None`): the engine starts at once, from
//!   bar 0, and runs free at the host tempo (or the fallback tempo parameter); no jump or drift
//!   detection.
//! * **No transport** (`Block::transport` is `None`): treated as stopped. The plugin plays only
//!   while a host says it is playing.
//!
//! The host tempo is used when present, else the `tempo_fallback` parameter.
//!
//! # Plans and parameters
//!
//! At each block start the processor takes the newest applied plan from the mailbox while
//! playing and sends it as a replacement (next bar in the "From bar" accept mode, next sequence
//! otherwise). A (re)start takes the mailbox plan or a spare copy; when none is there yet, the
//! start moves to a later bar boundary ([`Processor::waiting_for_plan`]). Mute, velocity, gate
//! and channel are read from atomics and sent as engine commands at once; so is the manual
//! chord mode, also while stopped (every start begins with chord 0). A chord jump requested by
//! the builder is sent as `QueueChord`/`NextChord` while playing in manual mode and taken by the
//! engine at its next bar start; otherwise it is dropped. Plans the engine lets
//! go of are passed back to the builder to be dropped.
//!
//! Nothing here allocates, frees or blocks.

use std::sync::Arc;
use std::time::Duration;

use impro_engine::{
    bar_duration, Action, ActiveNotes, ApplyAt, Cmd, Config, Engine, FlushEvent, PartId, PortId,
    RetiredPlan, Route, State, Timed, BEATS_PER_BAR, MAX_BPM, MIN_BPM,
};

use impro_model::logic::{jump_command, next_chord_command};

use crate::handoff::{
    slot, Shared, FLAG_BRIDGE, FLAG_LANDING, FLAG_MANUAL, FLAG_REPLACEMENT_QUEUED,
    FLAG_TIME_SIG_WARNING, FLAG_WAITING_FOR_PLAN,
};
use crate::host::{Block, MidiEvent, Transport};

/// Largest difference, in quarter notes, between the host position at a block start and the
/// position expected from the previous block, that still counts as continuous playback.
pub const JUMP_THRESHOLD_BEATS: f64 = 1.0 / 64.0;
/// Largest difference, in quarter notes, between the engine position and the host position
/// before the engine is restarted on the next bar.
pub const DRIFT_THRESHOLD_BEATS: f64 = 1.0 / 32.0;
/// A position this close below a bar boundary counts as on it.
const BOUNDARY_EPS_BEATS: f64 = 1e-6;
const BAR_BEATS: f64 = BEATS_PER_BAR as f64;
const NANOS_PER_SEC: u128 = 1_000_000_000;

/// `round(a / b)` for non-negative integers, halves rounded up.
fn div_round(a: u128, b: u128) -> u128 {
    (2 * a + b) / (2 * b)
}

fn to_u64(v: u128) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

fn dur(ns: u64) -> Duration {
    Duration::from_nanos(ns)
}

fn ns(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// Samples <-> engine nanoseconds, anchored at (`epoch_sample`, `epoch_ns`).
#[derive(Debug, Clone, Copy)]
struct SampleClock {
    /// Hertz; 0 before the first block.
    rate: u64,
    epoch_sample: u64,
    epoch_ns: u64,
}

impl SampleClock {
    fn ns(&self, sample: u64) -> u64 {
        let rel = u128::from(sample.saturating_sub(self.epoch_sample));
        self.epoch_ns.saturating_add(to_u64(div_round(
            rel * NANOS_PER_SEC,
            u128::from(self.rate),
        )))
    }

    fn sample(&self, ns: u64) -> u64 {
        let rel = u128::from(ns.saturating_sub(self.epoch_ns));
        self.epoch_sample.saturating_add(to_u64(div_round(
            rel * u128::from(self.rate),
            NANOS_PER_SEC,
        )))
    }

    /// The last engine time whose sample is before `end`; `None` when there is none.
    fn cutoff(&self, end: u64) -> Option<u64> {
        let d = u128::from(end.checked_sub(self.epoch_sample)?);
        if d == 0 {
            return None;
        }
        // sample(t) < end  <=>  (t - epoch_ns) < (2d - 1) * 1e9 / (2 * rate)
        let num = (2 * d - 1) * NANOS_PER_SEC;
        let den = 2 * u128::from(self.rate);
        Some(self.epoch_ns.saturating_add(to_u64(num.div_ceil(den) - 1)))
    }
}

/// The active-note set and the window of the current block: turns engine actions into MIDI.
struct Output {
    active: ActiveNotes,
    clock: SampleClock,
    block_start: u64,
    frames: u32,
}

impl Output {
    fn offset(&self, at: Duration) -> u32 {
        let rel = self.clock.sample(ns(at)).saturating_sub(self.block_start);
        let last = u64::from(self.frames.saturating_sub(1));
        rel.min(last) as u32
    }

    fn send(&mut self, t: Timed, emit: &mut impl FnMut(MidiEvent)) {
        let offset = self.offset(t.at);
        match t.action {
            Action::NoteOn {
                route,
                note,
                velocity,
            } => {
                self.active.note_on(route, note);
                emit(MidiEvent {
                    offset,
                    bytes: [
                        0x90 | (route.channel & 0x0F),
                        note & 0x7F,
                        velocity.min(127),
                    ],
                });
            }
            Action::NoteOff { route, note } => {
                self.active.note_off(route, note);
                emit(note_off(offset, route, note));
            }
            Action::Realtime { .. } => {}
            other => self.active.apply(&other, |f| emit(flush_event(offset, f))),
        }
    }

    fn flush(&mut self, emit: &mut impl FnMut(MidiEvent)) {
        self.active.flush(|f| emit(flush_event(0, f)));
    }
}

fn note_off(offset: u32, route: Route, note: u8) -> MidiEvent {
    MidiEvent {
        offset,
        bytes: [0x80 | (route.channel & 0x0F), note & 0x7F, 0],
    }
}

fn flush_event(offset: u32, event: FlushEvent) -> MidiEvent {
    match event {
        FlushEvent::NoteOff { route, note } => note_off(offset, route, note),
        FlushEvent::AllNotesOff { route } => MidiEvent {
            offset,
            bytes: [0xB0 | (route.channel & 0x0F), 123, 0],
        },
    }
}

/// The engine's bar grid, followed alongside the engine with the same rule: a bar takes the
/// tempo requested when it starts.
#[derive(Debug, Clone, Copy, Default)]
struct BarMirror {
    started: bool,
    index: u64,
    start: u64,
    len: u64,
    next: u64,
    next_index: u64,
    bpm: f64,
}

impl BarMirror {
    fn begin(at: u64, first_bar: u64, bpm: f64) -> Self {
        let mut m = Self {
            next: at,
            next_index: first_bar,
            bpm,
            ..Self::default()
        };
        m.advance(at);
        m
    }

    fn advance(&mut self, now: u64) {
        if self.bpm == 0.0 {
            return;
        }
        while self.next <= now {
            self.start = self.next;
            self.len = ns(bar_duration(self.bpm)).max(1);
            self.index = self.next_index;
            self.next_index += 1;
            self.next = self.start + self.len;
            self.started = true;
        }
    }

    /// Engine position in quarter notes at `now` (after `advance(now)`).
    fn beats(&self, now: u64) -> Option<f64> {
        self.started.then(|| {
            let frac = now.saturating_sub(self.start) as f64 / self.len as f64;
            BAR_BEATS * (self.index as f64 + frac)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Run {
    Idle,
    /// Start at sample `at` from host bar `first_bar`.
    Waiting {
        at: u64,
        first_bar: u64,
        tempo: f64,
    },
    Running,
}

/// What was last sent to the engine for each part, in `PartId::ALL` order.
#[derive(Debug, Clone, Copy, Default)]
struct LiveSent {
    mute: [bool; 3],
    velocity: [u8; 3],
    channel: [u8; 3],
    gate: [u16; 3],
    manual: bool,
}

/// Real-time half of the plugin core; see the module documentation. Created by
/// [`PluginCore::new`](crate::PluginCore::new).
pub struct Processor {
    shared: Arc<Shared>,
    engine: Engine,
    out: Output,
    /// Output port of each part (`PartId::ALL` order); the plugin never changes it.
    ports: [PortId; 3],
    run: Run,
    mirror: BarMirror,
    /// Tempo last sent to the engine.
    bpm: f64,
    /// Host position expected at the next block start.
    expected: Option<f64>,
    sent: LiveSent,
    warning: bool,
    waiting_for_plan: bool,
    /// A retired plan that did not fit the garbage ring yet.
    stash: Option<RetiredPlan>,
    /// Sequence number of the last jump request handled.
    jump_seen: u64,
    /// Generation of the plan the engine plays (see [`Shared::gens`]); 0: none.
    active_gen: u64,
    /// Generation of the replacement sent to the engine and not taken in yet; 0: none.
    queued_gen: u64,
}

impl Processor {
    pub(crate) fn new(shared: Arc<Shared>, ports: [PortId; 3]) -> Self {
        Self {
            shared,
            engine: Engine::new(Config::default()),
            out: Output {
                active: ActiveNotes::new(),
                clock: SampleClock {
                    rate: 0,
                    epoch_sample: 0,
                    epoch_ns: 0,
                },
                block_start: 0,
                frames: 0,
            },
            ports,
            run: Run::Idle,
            mirror: BarMirror::default(),
            bpm: Config::default().bpm,
            expected: None,
            sent: LiveSent::default(),
            warning: false,
            waiting_for_plan: false,
            stash: None,
            jump_seen: 0,
            active_gen: 0,
            queued_gen: 0,
        }
    }

    /// Processes one block: every MIDI event of the block goes to `emit`, in time order, with
    /// offsets in `0..frames`. A block with a non-positive or non-finite sample rate is ignored.
    pub fn process_block(&mut self, block: &Block, emit: &mut impl FnMut(MidiEvent)) {
        if !(block.sample_rate.is_finite() && block.sample_rate >= 1.0) {
            return;
        }
        let rate = block.sample_rate.round() as u64;
        if rate != self.out.clock.rate {
            self.rebase(rate, emit);
        }
        let start = self.out.block_start;
        let frames = u64::from(block.frames);
        let end = start + frames;
        self.out.frames = block.frames;
        if frames > 0 {
            let now = self.out.clock.ns(start);
            self.poll(now, emit);
            self.mirror.advance(now);
            self.follow_transport(block.transport, now, frames, emit);
            self.send_manual(now, emit);
            if self.run == Run::Running {
                self.take_replacement(now, emit);
                self.send_live(now, false, emit);
            }
            self.take_jump(now, emit);
            self.start_if_due(end, emit);
            if self.run == Run::Running {
                if let Some(cutoff) = self.out.clock.cutoff(end) {
                    self.poll(cutoff, emit);
                    self.mirror.advance(cutoff);
                }
            }
        }
        self.out.block_start = end;
        self.finish_block();
    }

    /// Stops playback and silences every active note (NOTE OFF and CC 123 through `emit`, at
    /// offset 0). Playback starts again on the next host bar boundary after the host reports
    /// playing. A wrapper that cannot send MIDI outside of processing sends these events at the
    /// start of its next block.
    pub fn reset(&mut self, emit: &mut impl FnMut(MidiEvent)) {
        self.out.frames = 0;
        if self.run != Run::Idle {
            let now = self.out.clock.ns(self.out.block_start);
            self.stop(now, emit);
        }
        self.out.flush(emit);
        self.expected = None;
        self.finish_block();
    }

    /// [`Self::reset`] for a plugin being deactivated.
    pub fn deactivate(&mut self, emit: &mut impl FnMut(MidiEvent)) {
        self.reset(emit);
    }

    /// The notes sounding now, as sent.
    pub fn active_notes(&self) -> &ActiveNotes {
        &self.out.active
    }

    /// Engine feedback (bar, chord index, tempo, queued replacement).
    pub fn engine_state(&self) -> State {
        self.engine.state()
    }

    /// The engine is playing (not merely waiting for a bar boundary).
    pub fn is_playing(&self) -> bool {
        self.run == Run::Running
    }

    /// The host time signature is not four quarter notes; bars are four quarter notes anyway.
    pub fn time_signature_warning(&self) -> bool {
        self.warning
    }

    /// The host plays but no plan was ready at the last bar boundary (the builder has not run
    /// yet, or the settings do not build); the start moves to a later boundary.
    pub fn waiting_for_plan(&self) -> bool {
        self.waiting_for_plan
    }

    fn cmd(&mut self, now: u64, cmd: Cmd, emit: &mut impl FnMut(MidiEvent)) {
        let out = &mut self.out;
        self.engine
            .handle_into(dur(now), cmd, |t| out.send(t, emit));
    }

    fn poll(&mut self, until: u64, emit: &mut impl FnMut(MidiEvent)) {
        let out = &mut self.out;
        self.engine.poll_into(dur(until), |t| out.send(t, emit));
    }

    /// A new sample rate: stop at the current sample and anchor the mapping there.
    fn rebase(&mut self, rate: u64, emit: &mut impl FnMut(MidiEvent)) {
        let at = self.out.block_start;
        if self.out.clock.rate == 0 {
            self.out.clock.rate = rate;
            self.out.clock.epoch_sample = at;
            return;
        }
        if self.run != Run::Idle {
            self.out.frames = 0;
            let now = self.out.clock.ns(at);
            self.stop(now, emit);
        }
        let epoch_ns = self.out.clock.ns(at);
        self.out.clock = SampleClock {
            rate,
            epoch_sample: at,
            epoch_ns,
        };
        self.expected = None;
    }

    fn follow_transport(
        &mut self,
        transport: Option<Transport>,
        now: u64,
        frames: u64,
        emit: &mut impl FnMut(MidiEvent),
    ) {
        self.warning = transport.is_some_and(|t| odd_signature(t.time_sig));
        self.shared
            .set_host_tempo(transport.and_then(|t| t.tempo_bpm));
        let Some(t) = transport.filter(|t| t.playing) else {
            if self.run != Run::Idle {
                self.stop(now, emit);
            }
            self.expected = None;
            return;
        };
        let tempo = t
            .tempo_bpm
            .filter(|b| b.is_finite() && *b > 0.0)
            .unwrap_or(f64::from(self.shared.live(slot::TEMPO_FALLBACK)))
            .clamp(MIN_BPM, MAX_BPM);
        let start = self.out.block_start;
        let Some(pos) = t.pos_beats.filter(|p| p.is_finite()) else {
            self.expected = None;
            match self.run {
                Run::Idle => {
                    self.run = Run::Waiting {
                        at: start,
                        first_bar: 0,
                        tempo,
                    }
                }
                Run::Waiting { at, first_bar, .. } => {
                    self.run = Run::Waiting {
                        at,
                        first_bar,
                        tempo,
                    }
                }
                Run::Running => {
                    if tempo != self.bpm {
                        self.set_bpm(now, tempo, emit);
                    }
                }
            }
            return;
        };
        let origin = if self.warning {
            0.0
        } else {
            bar_origin(t.bar_start_beats)
        };
        let rel = pos - origin;
        let jumped = self
            .expected
            .is_some_and(|e| (pos - e).abs() > JUMP_THRESHOLD_BEATS);
        self.expected = Some(pos + frames as f64 / self.out.clock.rate as f64 * tempo / 60.0);
        match self.run {
            Run::Running => {
                let drift = self.mirror.beats(now).map_or(0.0, |b| (b - rel).abs());
                if jumped || drift > DRIFT_THRESHOLD_BEATS {
                    self.stop(now, emit);
                    self.schedule(rel, tempo);
                } else if tempo != self.bpm {
                    self.set_bpm(now, tempo, emit);
                }
            }
            Run::Waiting { tempo: w, .. } => {
                if jumped || w != tempo {
                    self.schedule(rel, tempo);
                }
            }
            Run::Idle => self.schedule(rel, tempo),
        }
    }

    /// Waits for the next bar boundary at or after `rel` (quarter notes from the bar origin).
    fn schedule(&mut self, rel: f64, tempo: f64) {
        let bar = ((rel - BOUNDARY_EPS_BEATS) / BAR_BEATS).ceil().max(0.0);
        let ahead = (bar * BAR_BEATS - rel).max(0.0);
        let samples = (ahead * 60.0 / tempo * self.out.clock.rate as f64).round() as u64;
        self.run = Run::Waiting {
            at: self.out.block_start + samples,
            first_bar: bar as u64,
            tempo,
        };
    }

    fn start_if_due(&mut self, end: u64, emit: &mut impl FnMut(MidiEvent)) {
        let Run::Waiting {
            at,
            first_bar,
            tempo,
        } = self.run
        else {
            return;
        };
        if at >= end {
            return;
        }
        let Some(plan) = self.shared.take_start_plan() else {
            self.waiting_for_plan = true;
            self.run = Run::Idle;
            return;
        };
        self.waiting_for_plan = false;
        // spares are copies of the newest plan, so a start plays its generation
        self.active_gen = self.shared.latest_gen();
        self.queued_gen = 0;
        let now = self.out.clock.ns(at.max(self.out.block_start));
        self.cmd(now, Cmd::SetBpm(tempo), emit);
        self.bpm = tempo;
        self.cmd(now, Cmd::StartPlan { plan, first_bar }, emit);
        self.mirror = BarMirror::begin(now, first_bar, tempo);
        self.run = Run::Running;
        self.send_live(now, true, emit);
    }

    fn stop(&mut self, now: u64, emit: &mut impl FnMut(MidiEvent)) {
        self.cmd(now, Cmd::Stop, emit);
        self.run = Run::Idle;
        self.queued_gen = 0;
        self.mirror = BarMirror::default();
    }

    fn set_bpm(&mut self, now: u64, bpm: f64, emit: &mut impl FnMut(MidiEvent)) {
        self.cmd(now, Cmd::SetBpm(bpm), emit);
        self.bpm = bpm;
        self.mirror.bpm = bpm;
    }

    fn take_replacement(&mut self, now: u64, emit: &mut impl FnMut(MidiEvent)) {
        let Some(plan) = self.shared.take_latest() else {
            return;
        };
        let when = if self.shared.live(slot::ACCEPT).round() as i32 == 0 {
            ApplyAt::NextBar
        } else {
            ApplyAt::NextSequence
        };
        self.queued_gen = self.shared.latest_gen();
        self.cmd(now, Cmd::ReplacePlan { plan, when }, emit);
        // the new plan carries the settings of its build; the atomics may be newer
        self.send_live(now, true, emit);
    }

    /// The manual chord mode, kept in the engine also while stopped.
    fn send_manual(&mut self, now: u64, emit: &mut impl FnMut(MidiEvent)) {
        let manual = self.shared.live(slot::MANUAL) >= 0.5;
        if manual != self.sent.manual {
            self.cmd(now, Cmd::SetManual(manual), emit);
            self.sent.manual = manual;
        }
    }

    /// Sends a new jump request to the engine; dropped unless playing in manual mode.
    fn take_jump(&mut self, now: u64, emit: &mut impl FnMut(MidiEvent)) {
        let (seq, target) = self.shared.jump();
        if seq == self.jump_seen {
            return;
        }
        self.jump_seen = seq;
        let playing = self.run == Run::Running;
        let cmd = match target {
            // the engine checks the index against its progression
            Some(i) => jump_command(self.sent.manual, playing, usize::from(i), usize::MAX),
            None => next_chord_command(self.sent.manual, playing),
        };
        if let Some(cmd) = cmd {
            self.cmd(now, cmd, emit);
        }
    }

    /// Sends the live parameters that changed (all of them with `force`).
    fn send_live(&mut self, now: u64, force: bool, emit: &mut impl FnMut(MidiEvent)) {
        for (i, part) in PartId::ALL.into_iter().enumerate() {
            let channel =
                (self.shared.live(slot::CHANNEL[i]).round() as i32 - 1).clamp(0, 15) as u8;
            if force || channel != self.sent.channel[i] {
                let route = Route::new(self.ports[i], channel);
                self.cmd(now, Cmd::SetRoute { part, route }, emit);
                self.sent.channel[i] = channel;
            }
            let muted = self.shared.live(slot::MUTE[i]) >= 0.5;
            if force || muted != self.sent.mute[i] {
                self.cmd(now, Cmd::SetMute { part, muted }, emit);
                self.sent.mute[i] = muted;
            }
            let velocity = self
                .shared
                .live(slot::VELOCITY[i])
                .round()
                .clamp(1.0, 127.0) as u8;
            if force || velocity != self.sent.velocity[i] {
                self.cmd(now, Cmd::SetVelocity { part, velocity }, emit);
                self.sent.velocity[i] = velocity;
            }
            if let Some(gate_slot) = slot::GATE[i] {
                let gate = self.shared.live(gate_slot).round().clamp(1.0, 999.0) as u16;
                if force || gate != self.sent.gate[i] {
                    let cmd = Cmd::SetGate {
                        part,
                        gate_permille: gate,
                    };
                    self.cmd(now, cmd, emit);
                    self.sent.gate[i] = gate;
                }
            }
        }
    }

    /// Hands retired plans to the builder and publishes the feedback.
    fn finish_block(&mut self) {
        if let Some(plan) = self.stash.take() {
            if let Err(plan) = self.shared.push_garbage(plan) {
                self.stash = Some(plan);
            }
        }
        while self.stash.is_none() && !self.shared.garbage_full() {
            let Some(plan) = self.engine.take_retired() else {
                break;
            };
            if let Err(plan) = self.shared.push_garbage(plan) {
                self.stash = Some(plan);
            }
        }
        self.shared.set_playing(self.run != Run::Idle);
        let mut flags = 0;
        if self.warning {
            flags |= FLAG_TIME_SIG_WARNING;
        }
        if self.waiting_for_plan {
            flags |= FLAG_WAITING_FOR_PLAN;
        }
        let state = self.engine.state();
        if state.pending_replace {
            flags |= FLAG_REPLACEMENT_QUEUED;
        }
        if state.manual {
            flags |= FLAG_MANUAL;
        }
        if let Some(b) = state.bridge {
            flags |= FLAG_BRIDGE;
            self.shared.set_bridge(b.index, b.len);
        }
        if state.landing {
            flags |= FLAG_LANDING;
        }
        // a replacement sent earlier is no longer queued: taken in (or dropped by a stop)
        if self.queued_gen != 0 && !state.pending_replace {
            if self.run == Run::Running {
                self.active_gen = self.queued_gen;
            }
            self.queued_gen = 0;
        }
        self.shared.set_gens(self.active_gen, self.queued_gen);
        self.shared.set_flags(flags);
        self.shared.set_queued_chord(state.queued_chord);
        self.shared.set_position(state.bar, state.chord_index);
    }
}

/// A time signature whose bar is not four quarter notes.
fn odd_signature(sig: Option<(u8, u8)>) -> bool {
    match sig {
        None => false,
        Some((_, 0)) => true,
        Some((num, den)) => u32::from(num) * 4 != u32::from(den) * BEATS_PER_BAR,
    }
}

/// Phase of the host bars: `bar_start_beats` modulo a bar, 0 when unknown.
fn bar_origin(bar_start: Option<f64>) -> f64 {
    let Some(b) = bar_start.filter(|b| b.is_finite()) else {
        return 0.0;
    };
    let o = b.rem_euclid(BAR_BEATS);
    if o < BOUNDARY_EPS_BEATS || BAR_BEATS - o < BOUNDARY_EPS_BEATS {
        0.0
    } else {
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(rate: u64) -> SampleClock {
        SampleClock {
            rate,
            epoch_sample: 0,
            epoch_ns: 0,
        }
    }

    fn playing_block(frames: u32, pos: f64) -> Block {
        Block {
            frames,
            sample_rate: 48_000.0,
            transport: Some(Transport {
                playing: true,
                tempo_bpm: Some(120.0),
                pos_beats: Some(pos),
                time_sig: None,
                bar_start_beats: None,
            }),
        }
    }

    #[test]
    fn a_start_without_a_plan_moves_to_a_later_bar() {
        let shared = Arc::new(Shared::new());
        let mut p = Processor::new(Arc::clone(&shared), [0, 1, 2]);
        let mut events = 0;
        // 48000 samples per block = 2 beats at 120 BPM
        p.process_block(&playing_block(48_000, 0.0), &mut |_| events += 1);
        assert_eq!(events, 0);
        assert!(p.waiting_for_plan() && !p.is_playing());
        assert_eq!(
            shared.flags() & FLAG_WAITING_FOR_PLAN,
            FLAG_WAITING_FOR_PLAN
        );
        let state = crate::PluginState::default();
        let plan = crate::build_engine_plan(&state).unwrap();
        assert!(shared.replace_spare(0, plan.into()).is_none());
        let mut first = None;
        let mut pos = 2.0;
        for block in 1..4u64 {
            p.process_block(&playing_block(48_000, pos), &mut |e| {
                if e.is_note_on() && first.is_none() {
                    first = Some(block * 48_000 + u64::from(e.offset));
                }
            });
            pos += 2.0;
        }
        assert_eq!(first, Some(96_000), "starts on beat 4");
        assert!(!p.waiting_for_plan() && p.is_playing());
        assert_eq!(p.engine_state().bar, 1);
    }

    #[test]
    fn cutoff_is_the_last_nanosecond_of_the_block() {
        for rate in [44_100, 48_000, 96_000, 22_050] {
            let c = clock(rate);
            assert_eq!(c.cutoff(0), None);
            for end in [1, 2, 63, 64, 1000, 48_000, 1 << 40] {
                let t = c.cutoff(end).unwrap();
                assert!(c.sample(t) < end, "rate {rate} end {end}");
                assert_eq!(c.sample(t + 1), end, "rate {rate} end {end}");
            }
        }
    }

    #[test]
    fn sample_and_ns_round_trip() {
        let c = clock(44_100);
        for n in [0, 1, 7, 44_099, 44_100, 123_456_789] {
            assert_eq!(c.sample(c.ns(n)), n);
        }
        assert_eq!(clock(48_000).sample(2_000_000_000), 96_000);
    }

    #[test]
    fn signatures_of_four_quarters_are_fine() {
        assert!(!odd_signature(None));
        assert!(!odd_signature(Some((4, 4))));
        assert!(!odd_signature(Some((2, 2))));
        assert!(!odd_signature(Some((8, 8))));
        assert!(odd_signature(Some((3, 4))));
        assert!(odd_signature(Some((6, 8))));
        assert!(odd_signature(Some((4, 0))));
    }

    #[test]
    fn bar_origin_ignores_rounding_noise() {
        assert_eq!(bar_origin(None), 0.0);
        assert_eq!(bar_origin(Some(8.0)), 0.0);
        assert_eq!(bar_origin(Some(15.999_999_9)), 0.0);
        assert_eq!(bar_origin(Some(9.0)), 1.0);
    }
}
