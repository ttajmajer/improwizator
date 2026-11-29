//! Pure scheduling engine: takes the current time, returns timestamped actions. No I/O, no threads.
//!
//! The engine plays a [`Plan`]: one or more parts (Pad, Bass, Arp; see [`crate::parts`]) that share a
//! chord progression and a 4/4 bar grid of integer ticks (`grid.rs`). At every bar start each
//! part renders its events for the bar (`bar_events`); they go, with their exact times
//! (`bar_start + bar_len * tick / 1920`, whole nanoseconds, no drift), into one queue sorted by
//! (time, NOTE OFF before NOTE ON, part). A [`Rhythm::Hold`] part has no per-bar events: at each
//! bar start it releases only the notes that disappear and starts only the new ones.
//! An Arp part renders a cycle per chord and plays `arp_bar_events` with the step phase
//! `first_step` taken from the bar number alone (no state): `(bar - chord start) * steps_per_bar`
//! for [`ArpRestart::PerChord`], `(bar - sequence_start) * steps_per_bar` for
//! [`ArpRestart::Free`].
//! A BPM change applies from the next bar start (the length of a bar is fixed when it starts).
//!
//! The MIDI clock is off until [`Cmd::SetSync`] enables it. At the start of
//! every bar with a clock running, 96 pulses go into the same queue as the notes, at
//! `pulse_time(bar_start, bar_len, k)`; the queue key (time, Clock before NOTE OFF before NOTE ON,
//! part) puts a pulse before the notes of its tick. Start (0xFA) is emitted at the bar start
//! ahead of everything else of that bar, for the ports that have not got it yet (bar 0 of
//! [`Cmd::StartParts`]/[`Cmd::Start`], or the first bar boundary after the clock was enabled);
//! a replacement of the plan never sends it. Stop (0xFC) goes out at once on [`Cmd::Stop`],
//! [`Cmd::Shutdown`] and when [`Cmd::SetSync`] disables the clock or drops a port. [`Cmd::Panic`]
//! leaves the clock alone. Which ports get a pulse is decided when it is emitted, so disabling
//! the clock in the middle of a bar silences the rest of the bar.
//!
//! The chord of bar `n` is `steps[((n - sequence_start) / chord_bars) % len]`. [`Cmd::Start`] and
//! [`Cmd::Replace`] (a lone Pad part on the engine's [`Route`], one chord per bar) stay as the
//! backward-compatible entry points; [`Cmd::StartParts`] and [`Cmd::ReplaceParts`] carry a
//! `Vec<PartSpec>` that is compiled and applied atomically, in the same bar, for all parts.
//!
//! [`Cmd::Replace`]/[`Cmd::ReplaceParts`] swap the plan while playing without touching the bar
//! grid. The bar counter keeps running (it begins at `first_bar` for [`Cmd::StartPartsAt`]);
//! `sequence_start` is 0 from every start and moves only when an
//! [`ApplyAt::NextSequence`] replacement is taken in (the new progression then starts from its
//! chord 0). Mute, route, velocity and gate ([`Cmd::SetMute`], [`Cmd::SetRoute`],
//! [`Cmd::SetVelocity`], [`Cmd::SetGate`]) are always immediate and never move the grid.
//!
//! Real-time use (an audio callback): [`Engine::poll_into`] and [`Engine::handle_into`] write
//! into a caller's sink and never allocate or free. Plans are rendered beforehand with
//! [`Plan::build`] and sent as [`Cmd::StartPlan`] / [`Cmd::ReplacePlan`]; every plan the engine
//! lets go of is kept until [`Engine::take_retired`] hands it back, to be dropped on another
//! thread. [`Engine::poll`] and [`Engine::handle`] wrap them for non-real-time callers and emit
//! the same events.
use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use impro_core::{ArpRestart, Note};

use crate::arp_grid::{arp_bar_events_into, arp_event_count, part_ticks};
use crate::grid::{bar_event_count, bar_events_into, tick_time, GridEvent, GridKind, Rhythm};
use crate::parts::{ChordBars, PartId, PartNotes, PartSpec, PartStatus, PartsState, Progression};
use crate::routes::{validate_routes, PortId, Route};
use crate::sync::{
    pulse_time, PortSet, SyncConfig, SyncState, MIDI_CLOCK, MIDI_START, MIDI_STOP, PULSES_PER_BAR,
};

pub const CHANNEL: u8 = 0;
pub const BEATS_PER_BAR: u32 = 4;
pub const MIN_BPM: f64 = 20.0;
pub const MAX_BPM: f64 = 400.0;
/// Largest `first_bar` of [`Cmd::StartPartsAt`] (larger values are clamped); keeps the bar
/// counter far from overflow.
const MAX_FIRST_BAR: u64 = 1 << 62;
/// Queue entries reserved up front: a bar of clock pulses plus the busiest bar of every part
/// within the limits of `core` (a Pad of 8 voices, a Bass of 3 notes, an Arp with ratchet 4, all
/// in sixteenth triplets) fits. A plan that needs more grows the queue when it is installed.
const QUEUE_CAPACITY: usize = 1024;
/// Retired plans the engine can hold until [`Engine::take_retired`] collects them.
const RETIRED_SLOTS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Start (or restart from the first bar) playing the chords, one per bar, looped, as a lone
    /// Pad part on the engine's route with the [`Config`] velocity and gate.
    /// Ignored when `chords` is empty.
    Start { chords: Vec<Vec<Note>> },
    /// Swap the progression of a running timeline (as a lone Pad part, like `Start`); the bar
    /// grid is never shifted. Ignored when stopped (a stopped engine keeps no progression;
    /// `Start` carries its own) or when `chords` is empty. See [`ApplyAt`] for the timing.
    Replace {
        chords: Vec<Vec<Note>>,
        when: ApplyAt,
    },
    /// Start (or restart from the first bar) the given parts on a shared progression, a chord
    /// every `chord_bars` bars, looped. Refused (counted in [`PartsState::rejected`]) when
    /// `parts` is empty or lists a part twice, two parts share a (port, channel), a channel is
    /// above 15, a spec does not render (see [`PartSpec::render`]), or the progression is empty.
    StartParts {
        parts: Vec<PartSpec>,
        progression: Progression,
        chord_bars: ChordBars,
    },
    /// Like [`Cmd::StartParts`], but the first bar played is bar number `first_bar` of the host
    /// timeline instead of bar 0: the progression is in phase with that bar number, so the
    /// first bar plays chord `(first_bar / chord_bars) % len` (and an Arp with
    /// [`ArpRestart::PerChord`] is `first_bar % chord_bars` bars into its cycle). Sequence
    /// boundaries ([`ApplyAt::NextSequence`]) fall on multiples of `len * chord_bars` counted
    /// from bar 0, so they stay aligned with the host bars. [`State::bar`] reports host bar
    /// numbers. With `first_bar == 0` it is exactly [`Cmd::StartParts`].
    StartPartsAt {
        parts: Vec<PartSpec>,
        progression: Progression,
        chord_bars: ChordBars,
        first_bar: u64,
    },
    /// Replace the whole set of parts, the progression and `chord_bars` at once. Everything
    /// takes effect in the same instant for all parts, so Pad and Bass never play a mixture of
    /// old and new. Ignored when stopped; refused like [`Cmd::StartParts`]. See [`ApplyAt`].
    ReplaceParts {
        parts: Vec<PartSpec>,
        progression: Progression,
        chord_bars: ChordBars,
        when: ApplyAt,
    },
    /// Real-time form of [`Cmd::StartPartsAt`] (and of [`Cmd::StartParts`] with `first_bar` 0):
    /// the plan is already built by [`Plan::build`], so the engine only swaps it in, without
    /// touching the heap. The plan it replaces is handed back by [`Engine::take_retired`].
    StartPlan { plan: Box<Plan>, first_bar: u64 },
    /// Real-time form of [`Cmd::ReplaceParts`]; ignored (and the plan handed back by
    /// [`Engine::take_retired`]) when stopped.
    ReplacePlan { plan: Box<Plan>, when: ApplyAt },
    /// Mute (NOTE OFF of the part's sounding notes now) or unmute (a Hold part sounds again at
    /// once, a stepped part from its next step). Also applied to a queued replacement.
    SetMute { part: PartId, muted: bool },
    /// Move a part to another (port, channel) now: its sounding notes get NOTE OFF and CC 123 on
    /// the old route first (a Hold part then sounds on the new one at once). Refused when the
    /// route is out of range or taken by another part. Also applied to a queued replacement.
    SetRoute { part: PartId, route: Route },
    /// Velocity (clamped to 1..=127) of the part's next notes; sounding notes are not retriggered.
    /// Also applied to a queued replacement.
    SetVelocity { part: PartId, velocity: u8 },
    /// Gate (permille of the step; the grid keeps it within `[1, step - 1]` ticks) of a stepped
    /// part, from now on. NOTE ON times and the grid never change. The NOTE OFF of every note
    /// that has not been played yet in the current bar moves to the new gate; notes whose NOTE
    /// OFF is already out stay as they were; the note that sounds now gets the new end, but not
    /// before now (then its NOTE OFF goes out at once). Ignored for a [`Rhythm::Hold`] part.
    /// Also applied to a queued replacement.
    SetGate { part: PartId, gate_permille: u16 },
    /// Silence all active notes and halt.
    Stop,
    /// Silence all active notes now (incl. CC 123); the timeline keeps running.
    Panic,
    /// Applies from the next bar. Clamped to `MIN_BPM..=MAX_BPM`; non-finite values are ignored.
    /// The clock follows it from the same bar, so notes and pulses never drift apart.
    SetBpm(f64),
    /// MIDI clock on or off and its target ports; immediate, outside the acceptance modes, and
    /// valid while stopped (the setting is kept for the next Start). Disabling, or dropping a
    /// target, sends Stop to the ports concerned at once. Enabling, or adding a target, while
    /// playing sends Start to them at the next bar start and pulses from there. Off by default.
    SetSync(SyncConfig),
    /// Silence and end the realtime thread.
    Shutdown,
}

/// When a [`Cmd::Replace`] / [`Cmd::ReplaceParts`] takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyAt {
    /// Now: every part that was sounding gets NOTE OFF and the new notes of its current step get
    /// NOTE ON in the same instant (the NOTE OFF stays at the step's original gate); a Hold part
    /// changes only the differing notes. When a part is not sounding (after the gate, or after a
    /// `Panic`) nothing is retriggered and it plays from its next step. Clears a queued
    /// replacement.
    Immediate,
    /// At the next bar start; the current chord plays to its end. A later `NextBar` or
    /// `NextSequence` replaces the queued one (queue of one: the last wins). The bar phase is
    /// kept, so the new chord is `steps[((bar - sequence_start) / chord_bars) % len]`.
    NextBar,
    /// At the start of the next sequence: when the running progression has played its last chord
    /// and would loop to its first one. The new progression starts from its chord 0 and its
    /// length (maybe different from the old one) counts from that bar. A command that arrives
    /// exactly on such a boundary takes effect on it. Shares the one-element queue with `NextBar`
    /// (the last wins).
    NextSequence,
}

/// Feedback for the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub playing: bool,
    /// Index of the bar that is currently sounding (0-based, counted from Start); 0 when stopped.
    pub bar: u64,
    /// Index of the current chord in the progression; 0 when stopped.
    pub chord_index: usize,
    /// Requested tempo (may apply only from the next bar).
    pub bpm: f64,
    /// A `Replace { when: NextBar | NextSequence }` is queued and waits for its bar start.
    pub pending_replace: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    NoteOn {
        route: Route,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        route: Route,
        note: u8,
    },
    /// Panic of the active-note tracker: NOTE OFF of every active note plus CC 123, on one port
    /// (`Some`) or on every port (`None`).
    AllNotesOff {
        port: Option<PortId>,
    },
    /// NOTE OFF of the tracked notes of one (port, channel) plus CC 123 on it: a part has left
    /// this route.
    ChannelNotesOff {
        route: Route,
    },
    /// One real-time byte (Clock 0xF8, Start 0xFA, Stop 0xFC) to every port in `ports`. Never
    /// tracked as a note and never part of a panic.
    Realtime {
        ports: PortSet,
        byte: u8,
    },
}

/// An action together with the planned (not the actual) time it is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timed {
    pub at: Duration,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub bpm: f64,
    /// NOTE OFF position within the bar in thousandths (900 = 90%). Clamped to 1..=999.
    /// Used by [`Cmd::Start`] / [`Cmd::Replace`] only; parts carry their own gate in the rhythm.
    pub gate_permille: u16,
    /// Velocity of [`Cmd::Start`] / [`Cmd::Replace`] chords.
    pub velocity: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            gate_permille: 900,
            velocity: 100,
        }
    }
}

/// Length of one 4/4 bar, rounded to whole nanoseconds (120 BPM = exactly 2 s).
pub fn bar_duration(bpm: f64) -> Duration {
    let bpm = clamp_bpm(bpm).unwrap_or(120.0);
    let nanos = f64::from(BEATS_PER_BAR) * 60e9 / bpm;
    Duration::from_nanos(nanos.round() as u64)
}

fn to_midi(chords: &[Vec<Note>]) -> Vec<Vec<u8>> {
    chords
        .iter()
        .map(|c| c.iter().map(|n| n.midi()).collect())
        .collect()
}

fn clamp_bpm(bpm: f64) -> Option<f64> {
    bpm.is_finite().then(|| bpm.clamp(MIN_BPM, MAX_BPM))
}

fn ns(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

fn dur(ns: u64) -> Duration {
    Duration::from_nanos(ns)
}

/// What an Arp part needs besides its cycles.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ArpTiming {
    restart: ArpRestart,
    ratchet: u8,
}

/// Capacity of a [`NoteList`]: every MIDI note once.
const NOTE_LIST_CAP: usize = 128;

/// A short ordered list of MIDI notes stored inline, never on the heap. A push beyond
/// [`NOTE_LIST_CAP`] is dropped; the sounding notes of a part are distinct, so they always fit.
#[derive(Clone, Copy, PartialEq, Eq)]
struct NoteList {
    notes: [u8; NOTE_LIST_CAP],
    len: usize,
}

impl Default for NoteList {
    fn default() -> Self {
        Self {
            notes: [0; NOTE_LIST_CAP],
            len: 0,
        }
    }
}

impl fmt::Debug for NoteList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

impl NoteList {
    fn as_slice(&self) -> &[u8] {
        &self.notes[..self.len]
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn contains(&self, note: u8) -> bool {
        self.as_slice().contains(&note)
    }

    fn push(&mut self, note: u8) {
        if self.len < NOTE_LIST_CAP {
            self.notes[self.len] = note;
            self.len += 1;
        }
    }

    /// Removes the first `note`, keeping the order of the rest; false when it is not there.
    fn remove(&mut self, note: u8) -> bool {
        let Some(i) = self.as_slice().iter().position(|&n| n == note) else {
            return false;
        };
        self.notes.copy_within(i + 1..self.len, i);
        self.len -= 1;
        true
    }

    fn clear(&mut self) {
        self.len = 0;
    }
}

/// A part as the engine runs it: rendered chords (MIDI numbers) plus its live state.
#[derive(Debug, Clone, PartialEq)]
struct RtPart {
    id: PartId,
    route: Route,
    muted: bool,
    velocity: u8,
    rhythm: Rhythm,
    /// One entry per chord: the notes of a Pad or Bass chord, the cycle of an Arp.
    chords: Vec<Vec<u8>>,
    /// `Some` for an Arp part.
    arp: Option<ArpTiming>,
    /// Notes whose NOTE ON went out and whose NOTE OFF has not, always on `route`. Every route
    /// change, mute or removal of the part releases them first.
    sounding: NoteList,
}

impl RtPart {
    /// Events of one bar for chord `index` into `events`; `first_step` matters for Arp only.
    fn bar_events_into(&self, index: usize, first_step: u64, events: &mut Vec<GridEvent>) {
        match self.arp {
            Some(arp) => arp_bar_events_into(
                self.rhythm,
                &self.chords[index],
                first_step,
                arp.ratchet,
                self.velocity,
                events,
            ),
            None => bar_events_into(self.rhythm, &self.chords[index], self.velocity, events),
        }
    }

    /// Most events one bar of this part can give (any chord, any gate).
    fn max_bar_events(&self) -> usize {
        self.chords
            .iter()
            .map(|c| match self.arp {
                Some(arp) => arp_event_count(self.rhythm, c.len(), arp.ratchet),
                None => bar_event_count(self.rhythm, c.len()),
            })
            .max()
            .unwrap_or(0)
    }

    /// Most queue entries this part can hold at once: its busiest bar, or the NOTE ONs of the
    /// largest chord of a Hold part.
    fn max_queued(&self) -> usize {
        match self.rhythm {
            Rhythm::Hold => self.chords.iter().map(Vec::len).max().unwrap_or(0),
            Rhythm::Steps { .. } => self.max_bar_events(),
        }
    }

    /// Stores a new gate; false (and no change) for a `Hold` part or the same gate.
    fn set_gate(&mut self, gate: u16) -> bool {
        match &mut self.rhythm {
            Rhythm::Steps { gate_permille, .. } if *gate_permille != gate => {
                *gate_permille = gate;
                true
            }
            _ => false,
        }
    }

    /// Ticks of one NOTE ON window: a step, or a ratchet part of it. Zero for `Hold`.
    fn unit_ticks(&self) -> u32 {
        match (self.rhythm, self.arp) {
            (Rhythm::Steps { rate, .. }, Some(arp)) => part_ticks(rate, arp.ratchet),
            (Rhythm::Steps { rate, .. }, None) => rate.ticks(),
            (Rhythm::Hold, _) => 0,
        }
    }

    /// Step phase of the Arp at `bar` (0 for other parts): the steps played since its cycle
    /// restarted, which is a function of the bar number only.
    fn first_step(&self, bar: u64, sequence_start: u64, chord_bars: ChordBars) -> u64 {
        let (Some(arp), Rhythm::Steps { rate, .. }) = (self.arp, self.rhythm) else {
            return 0;
        };
        let since_sequence = bar.saturating_sub(sequence_start);
        let bars = match arp.restart {
            ArpRestart::PerChord => since_sequence % chord_bars.bars(),
            ArpRestart::Free => since_sequence,
        };
        bars * u64::from(rate.steps_per_bar())
    }

    fn note_on(&mut self, out: &mut impl FnMut(Timed), at: u64, note: u8, velocity: u8) {
        self.note_off(out, at, note);
        self.sounding.push(note);
        out(Timed {
            at: dur(at),
            action: Action::NoteOn {
                route: self.route,
                note,
                velocity,
            },
        });
    }

    /// Does nothing for a note that is not sounding (a stale queued NOTE OFF).
    fn note_off(&mut self, out: &mut impl FnMut(Timed), at: u64, note: u8) {
        if self.sounding.remove(note) {
            out(Timed {
                at: dur(at),
                action: Action::NoteOff {
                    route: self.route,
                    note,
                },
            });
        }
    }

    fn release_all(&mut self, out: &mut impl FnMut(Timed), at: u64) {
        let route = self.route;
        let sounding = std::mem::take(&mut self.sounding);
        for &note in sounding.as_slice() {
            out(Timed {
                at: dur(at),
                action: Action::NoteOff { route, note },
            });
        }
    }

    /// NOTE OFF now of the sounding notes that are not in `chords[index]`; returns the notes
    /// still sounding afterwards (all of them in the chord).
    fn hold_release(&mut self, index: usize, out: &mut impl FnMut(Timed), at: u64) -> NoteList {
        let before = self.sounding;
        for &note in before.as_slice() {
            if !self.chords[index].contains(&note) {
                self.note_off(out, at, note);
            }
        }
        self.sounding
    }

    /// A Hold part playing `chords[index]` now: releases the notes that leave the chord and
    /// starts the ones that join it.
    fn hold_sync_now(&mut self, index: usize, out: &mut impl FnMut(Timed), at: u64) {
        let kept = self.hold_release(index, out, at);
        for i in 0..self.chords[index].len() {
            let note = self.chords[index][i];
            if !kept.contains(note) {
                self.note_on(out, at, note, self.velocity);
            }
        }
    }
}

/// What is played: the parts and how many bars each chord lasts, rendered and ready for the
/// engine. A plan is built off the real-time path ([`Plan::build`]) and then installed by
/// [`Cmd::StartPlan`] / [`Cmd::ReplacePlan`] without any allocation: it carries the scratch
/// space its bars need.
#[derive(Debug, Default)]
pub struct Plan {
    parts: Vec<RtPart>,
    chord_bars: ChordBars,
    /// Events of one bar of one part, reused for every bar (capacity of the busiest bar).
    scratch: Vec<GridEvent>,
    /// Queue entries this plan can need at once (clock pulses included).
    queue_need: usize,
}

impl Clone for Plan {
    fn clone(&self) -> Self {
        Self {
            parts: self.parts.clone(),
            chord_bars: self.chord_bars,
            scratch: Vec::with_capacity(self.scratch.capacity()),
            queue_need: self.queue_need,
        }
    }
}

impl PartialEq for Plan {
    fn eq(&self, other: &Self) -> bool {
        self.parts == other.parts && self.chord_bars == other.chord_bars
    }
}

impl Plan {
    fn new(parts: Vec<RtPart>, chord_bars: ChordBars) -> Self {
        let scratch = parts.iter().map(RtPart::max_bar_events).max().unwrap_or(0);
        let queue_need =
            PULSES_PER_BAR as usize + parts.iter().map(RtPart::max_queued).sum::<usize>();
        Self {
            parts,
            chord_bars,
            scratch: Vec::with_capacity(scratch),
            queue_need,
        }
    }

    /// Renders `parts` against `progression` (this allocates; do it off the real-time path).
    /// `None` for anything the engine refuses (see [`Cmd::StartParts`]).
    pub fn build(
        parts: &[PartSpec],
        progression: &Progression,
        chord_bars: ChordBars,
    ) -> Option<Self> {
        compile(parts, progression, chord_bars)
    }

    /// The routes of the parts, in part order.
    pub fn routes(&self) -> Vec<Route> {
        self.parts.iter().map(|p| p.route).collect()
    }

    /// Whether dropping the plan frees memory.
    fn owns_heap(&self) -> bool {
        self.parts.capacity() > 0 || self.scratch.capacity() > 0
    }

    /// Number of chords in the progression (equal for all parts); 0 for an empty plan.
    fn len(&self) -> u64 {
        self.parts.first().map_or(0, |p| p.chords.len() as u64)
    }

    fn sequence_bars(&self) -> u64 {
        self.len() * self.chord_bars.bars()
    }

    fn chord_index(&self, bar: u64, sequence_start: u64) -> usize {
        match self.len() {
            0 => 0,
            len => ((bar.saturating_sub(sequence_start) / self.chord_bars.bars()) % len) as usize,
        }
    }

    fn part_mut(&mut self, id: PartId) -> Option<&mut RtPart> {
        self.parts.iter_mut().find(|p| p.id == id)
    }
}

/// A plan the engine no longer plays, handed back by [`Engine::take_retired`]. Dropping it
/// frees its memory, so drop it (or send it to be dropped) off the real-time thread.
#[derive(Debug)]
pub struct RetiredPlan(#[allow(dead_code)] Retired);

/// Held only to be dropped later.
#[derive(Debug)]
#[allow(dead_code)]
enum Retired {
    Boxed(Box<Plan>),
    Bare(Plan),
}

/// Renders `parts` against `progression`; `None` for anything the engine refuses (see
/// [`Cmd::StartParts`]).
fn compile(parts: &[PartSpec], progression: &Progression, chord_bars: ChordBars) -> Option<Plan> {
    let routes: Vec<Route> = parts.iter().map(|p| p.route).collect();
    validate_routes(&routes, usize::MAX).ok()?;
    let mut rt: Vec<RtPart> = Vec::with_capacity(parts.len());
    for spec in parts {
        if rt.iter().any(|p| p.id == spec.id) {
            return None;
        }
        rt.push(RtPart {
            id: spec.id,
            route: spec.route,
            muted: spec.muted,
            velocity: spec.velocity.clamp(1, 127),
            rhythm: spec.rhythm,
            chords: spec.render(progression)?,
            arp: match spec.notes {
                PartNotes::Arp(config) => Some(ArpTiming {
                    restart: config.restart,
                    ratchet: config.ratchet,
                }),
                _ => None,
            },
            sounding: NoteList::default(),
        });
    }
    rt.sort_by_key(|p| p.id);
    Some(Plan::new(rt, chord_bars))
}

/// The plan of [`Cmd::Start`] / [`Cmd::Replace`]: a lone Pad, one chord per bar.
fn legacy_plan(chords: &[Vec<Note>], route: Route, config: &Config) -> Plan {
    Plan::new(
        vec![RtPart {
            id: PartId::Pad,
            route,
            muted: false,
            velocity: config.velocity,
            rhythm: Rhythm::Steps {
                rate: crate::grid::Rate::Bar,
                gate_permille: config.gate_permille,
                accent: crate::grid::Accent::Flat,
            },
            chords: to_midi(chords),
            arp: None,
            sounding: NoteList::default(),
        }],
        ChordBars::One,
    )
}

/// What a queued entry does. The order is the order at the same instant: the clock first, a
/// release never after a retrigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum QueuedKind {
    Clock,
    Off,
    On,
}

impl From<GridKind> for QueuedKind {
    fn from(kind: GridKind) -> Self {
        match kind {
            GridKind::Off => QueuedKind::Off,
            GridKind::On => QueuedKind::On,
        }
    }
}

/// A planned NOTE ON/OFF of one part, or one clock pulse (`part` is `None`; the ports are looked
/// up when it is sent). The route is looked up when it is sent, so a route change needs no
/// rewriting of the queue.
#[derive(Debug, Clone, Copy)]
struct Queued {
    at: u64,
    kind: QueuedKind,
    part: Option<PartId>,
    note: u8,
    velocity: u8,
    /// Order of insertion: the tie-breaker that lets an in-place sort keep entries with the
    /// same (time, kind, part) in the order they were queued. Set by [`enqueue`].
    seq: u64,
}

/// Appends `e` to `queue` with the next sequence number.
fn enqueue(queue: &mut VecDeque<Queued>, seq: &mut u64, e: Queued) {
    queue.push_back(Queued { seq: *seq, ..e });
    *seq += 1;
}

#[derive(Debug)]
pub struct Engine {
    config: Config,
    /// Route of the lone Pad of [`Cmd::Start`] / [`Cmd::Replace`].
    route: Route,
    plan: Plan,
    pending: Option<(Box<Plan>, ApplyAt)>,
    playing: bool,
    bars_started: u64,
    /// Bar index at which the current progression's chord 0 sounds (or would sound).
    sequence_start: u64,
    /// Start and length of the bar that started last, in nanoseconds.
    bar_start: u64,
    bar_len: u64,
    next_bar: u64,
    /// Planned events of the current bar, sorted by (time, clock pulse first, NOTE OFF before
    /// NOTE ON, part).
    queue: VecDeque<Queued>,
    /// Next [`Queued::seq`].
    seq: u64,
    rejected: u64,
    sync: SyncConfig,
    /// Ports that have been sent Start (and not Stop): they get the pulses.
    sync_active: PortSet,
    /// Plans let go of on the real-time path, waiting for [`Engine::take_retired`].
    retired: [Option<RetiredPlan>; RETIRED_SLOTS],
}

impl Engine {
    pub fn new(config: Config) -> Self {
        Self::with_route(config, Route::default())
    }

    /// Plays the lone Pad of [`Cmd::Start`] through `route` instead of the default (port 0,
    /// channel 0). Parts of [`Cmd::StartParts`] carry their own routes.
    pub fn with_route(config: Config, route: Route) -> Self {
        let config = Config {
            bpm: clamp_bpm(config.bpm).unwrap_or(Config::default().bpm),
            gate_permille: config.gate_permille.clamp(1, 999),
            velocity: config.velocity.min(127),
        };
        Self {
            config,
            route,
            plan: Plan::default(),
            pending: None,
            playing: false,
            bars_started: 0,
            sequence_start: 0,
            bar_start: 0,
            bar_len: 0,
            next_bar: 0,
            queue: VecDeque::with_capacity(QUEUE_CAPACITY),
            seq: 0,
            rejected: 0,
            sync: SyncConfig::default(),
            sync_active: PortSet::new(),
            retired: [const { None }; RETIRED_SLOTS],
        }
    }

    /// A plan the engine has let go of (replaced, cleared by `Stop`, or carried by an ignored
    /// command), oldest first; `None` when there is none left.
    ///
    /// The real-time API ([`Self::poll_into`], [`Self::handle_into`]) never frees memory: every
    /// plan it drops is kept here instead. Call this after each block and drop what it returns
    /// on a thread that may free memory (for example, send it through a channel). The engine
    /// keeps up to 8 retired plans (one call retires at most 3); if they are never collected,
    /// further plans are dropped in place, which frees memory on the calling thread.
    /// [`Self::poll`] and [`Self::handle`] drop retired plans themselves.
    pub fn take_retired(&mut self) -> Option<RetiredPlan> {
        self.retired.iter_mut().find_map(Option::take)
    }

    fn retire(&mut self, plan: Retired) {
        if let Retired::Bare(p) = &plan {
            if !p.owns_heap() {
                return;
            }
        }
        if let Some(slot) = self.retired.iter_mut().find(|s| s.is_none()) {
            *slot = Some(RetiredPlan(plan));
        }
    }

    fn drop_retired(&mut self) {
        self.retired = [const { None }; RETIRED_SLOTS];
    }

    pub fn state(&self) -> State {
        let bar = self.bars_started.saturating_sub(1);
        let chord_index = if self.playing {
            self.plan.chord_index(bar, self.sequence_start)
        } else {
            0
        };
        State {
            playing: self.playing,
            bar: if self.playing { bar } else { 0 },
            chord_index,
            bpm: self.config.bpm,
            pending_replace: self.pending.is_some(),
        }
    }

    /// The parts that are playing (empty when stopped) and the count of refused commands.
    pub fn parts_state(&self) -> PartsState {
        let index = self
            .plan
            .chord_index(self.bars_started.saturating_sub(1), self.sequence_start);
        let parts = if self.playing {
            self.plan
                .parts
                .iter()
                .map(|p| PartStatus {
                    id: p.id,
                    route: p.route,
                    muted: p.muted,
                    velocity: p.velocity,
                    rhythm: p.rhythm,
                    notes: p.chords[index].clone(),
                })
                .collect()
        } else {
            Vec::new()
        };
        PartsState {
            parts,
            chord_bars: self.plan.chord_bars,
            rejected: self.rejected,
        }
    }

    /// The clock setting and the ports that are running it (for the UI).
    pub fn sync_state(&self) -> SyncState {
        SyncState {
            config: self.sync,
            running: self.sync_active,
        }
    }

    /// Counts a command refused outside the engine (the scheduler found its routes invalid).
    pub fn note_rejected(&mut self) {
        self.rejected += 1;
    }

    /// The complete list of routes that `cmd` would put in use, for the owner of the outputs to
    /// validate (ports exist) and register before the engine sees the command. `None` when the
    /// command changes no routes.
    pub fn routes_after(&self, cmd: &Cmd) -> Option<Vec<Route>> {
        match cmd {
            Cmd::StartParts { parts, .. }
            | Cmd::StartPartsAt { parts, .. }
            | Cmd::ReplaceParts { parts, .. } => Some(parts.iter().map(|p| p.route).collect()),
            Cmd::StartPlan { plan, .. } | Cmd::ReplacePlan { plan, .. } => Some(plan.routes()),
            Cmd::SetRoute { part, route } => {
                let mut routes = self.plan.routes();
                let own = self.plan.parts.iter().position(|p| p.id == *part)?;
                routes[own] = *route;
                Some(routes)
            }
            _ => None,
        }
    }

    /// Time of the next due event, `None` when stopped.
    pub fn next_deadline(&self) -> Option<Duration> {
        if !self.playing {
            return None;
        }
        let queued = self.queue.front().map_or(self.next_bar, |e| e.at);
        Some(dur(queued.min(self.next_bar)))
    }

    /// Applies `cmd` at `now`; returns the actions due now. Allocates; see
    /// [`Self::handle_into`] for the real-time form.
    pub fn handle(&mut self, now: Duration, cmd: Cmd) -> Vec<Timed> {
        let mut out = Vec::new();
        self.handle_into(now, cmd, |t| out.push(t));
        self.drop_retired();
        out
    }

    /// Like [`Self::handle`], but every action goes to `out`, in order. Without heap
    /// allocation or deallocation for [`Cmd::StartPlan`], [`Cmd::ReplacePlan`] and every
    /// command that carries no `Vec` (mute, route, velocity, gate, Stop, Panic, tempo, sync,
    /// Shutdown); the plans it lets go of wait for [`Self::take_retired`]. The other commands
    /// (`Start`, `Replace`, `StartParts`, `StartPartsAt`, `ReplaceParts`) render their plan here
    /// and so allocate.
    pub fn handle_into(&mut self, now: Duration, cmd: Cmd, mut out: impl FnMut(Timed)) {
        let out = &mut out;
        match cmd {
            Cmd::Start { chords } => {
                if chords.is_empty() {
                    return;
                }
                let plan = Box::new(legacy_plan(&chords, self.route, &self.config));
                self.start(now, plan, 0, out);
            }
            Cmd::Replace { chords, when } => {
                if !self.playing || chords.is_empty() {
                    return;
                }
                let plan = Box::new(legacy_plan(&chords, self.route, &self.config));
                self.replace(now, plan, when, out);
            }
            Cmd::StartParts {
                parts,
                progression,
                chord_bars,
            } => match compile(&parts, &progression, chord_bars) {
                Some(plan) => self.start(now, Box::new(plan), 0, out),
                None => self.rejected += 1,
            },
            Cmd::StartPartsAt {
                parts,
                progression,
                chord_bars,
                first_bar,
            } => match compile(&parts, &progression, chord_bars) {
                Some(plan) => self.start(now, Box::new(plan), first_bar, out),
                None => self.rejected += 1,
            },
            Cmd::ReplaceParts {
                parts,
                progression,
                chord_bars,
                when,
            } => {
                if !self.playing {
                    return;
                }
                match compile(&parts, &progression, chord_bars) {
                    Some(plan) => self.replace(now, Box::new(plan), when, out),
                    None => self.rejected += 1,
                }
            }
            Cmd::StartPlan { plan, first_bar } => self.start(now, plan, first_bar, out),
            Cmd::ReplacePlan { plan, when } => {
                if self.playing {
                    self.replace(now, plan, when, out);
                } else {
                    self.retire(Retired::Boxed(plan));
                }
            }
            Cmd::SetMute { part, muted } => self.set_mute(now, part, muted, out),
            Cmd::SetRoute { part, route } => self.set_route(now, part, route, out),
            Cmd::SetVelocity { part, velocity } => self.set_velocity(now, part, velocity, out),
            Cmd::SetGate {
                part,
                gate_permille,
            } => self.set_gate(now, part, gate_permille, out),
            Cmd::Stop | Cmd::Shutdown => {
                self.playing = false;
                self.clear_pending();
                self.bars_started = 0;
                self.sequence_start = 0;
                self.queue.clear();
                let old = std::mem::take(&mut self.plan);
                self.retire(Retired::Bare(old));
                out(Timed {
                    at: now,
                    action: Action::AllNotesOff { port: None },
                });
                self.stop_clock(self.sync_active, now, out);
            }
            Cmd::Panic => {
                for part in &mut self.plan.parts {
                    part.sounding.clear();
                }
                out(Timed {
                    at: now,
                    action: Action::AllNotesOff { port: None },
                });
            }
            Cmd::SetBpm(bpm) => {
                if let Some(bpm) = clamp_bpm(bpm) {
                    self.config.bpm = bpm;
                }
            }
            Cmd::SetSync(config) => self.set_sync(now, config, out),
        }
    }

    fn clear_pending(&mut self) {
        if let Some((plan, _)) = self.pending.take() {
            self.retire(Retired::Boxed(plan));
        }
    }

    /// Queues `plan` for its bar start; a plan queued before it is let go of.
    fn set_pending(&mut self, plan: Box<Plan>, when: ApplyAt) {
        if let Some((old, _)) = self.pending.replace((plan, when)) {
            self.retire(Retired::Boxed(old));
        }
    }

    /// Makes `new` the current plan and retires the old one in its box.
    fn swap_in(&mut self, mut new: Box<Plan>) {
        std::mem::swap(&mut self.plan, &mut *new);
        let need = self.plan.queue_need;
        if self.queue.capacity() < need {
            // only a plan beyond the limits of `core` gets here
            self.queue.reserve(need - self.queue.len());
        }
        self.retire(Retired::Boxed(new));
    }

    /// Stop (0xFC) to those of `ports` that are running now; they leave the running set and,
    /// when none is left, the rest of the queued pulses is dropped.
    fn stop_clock(&mut self, ports: PortSet, now: Duration, out: &mut impl FnMut(Timed)) {
        let ports = ports.intersection(self.sync_active);
        if ports.is_empty() {
            return;
        }
        out(Timed {
            at: now,
            action: Action::Realtime {
                ports,
                byte: MIDI_STOP,
            },
        });
        self.sync_active = self.sync_active.difference(ports);
        if self.sync_active.is_empty() {
            self.queue.retain(|e| e.kind != QueuedKind::Clock);
        }
    }

    fn set_sync(&mut self, now: Duration, config: SyncConfig, out: &mut impl FnMut(Timed)) {
        self.poll_inner(now, out);
        self.sync = config;
        let wanted = self.wanted_sync_ports();
        self.stop_clock(self.sync_active.difference(wanted), now, out);
    }

    fn wanted_sync_ports(&self) -> PortSet {
        if self.sync.enabled {
            self.sync.targets
        } else {
            PortSet::new()
        }
    }

    fn start(
        &mut self,
        now: Duration,
        plan: Box<Plan>,
        first_bar: u64,
        out: &mut impl FnMut(Timed),
    ) {
        if self.playing {
            out(Timed {
                at: now,
                action: Action::AllNotesOff { port: None },
            });
        }
        self.swap_in(plan);
        self.clear_pending();
        self.playing = true;
        // a restart sends Start again, without a Stop in between
        self.sync_active = PortSet::new();
        self.bars_started = first_bar.min(MAX_FIRST_BAR);
        self.sequence_start = 0;
        self.next_bar = ns(now);
        self.queue.clear();
        self.poll_inner(now, out);
    }

    fn replace(
        &mut self,
        now: Duration,
        plan: Box<Plan>,
        when: ApplyAt,
        out: &mut impl FnMut(Timed),
    ) {
        match when {
            ApplyAt::NextBar => {
                // boundaries that are already due belong to the old progression
                self.poll_inner(now, out);
                self.set_pending(plan, when);
            }
            ApplyAt::NextSequence => {
                // boundaries strictly before `now` belong to the old progression; one
                // exactly at `now` may already take the new one in
                if let Some(before) = now.checked_sub(Duration::from_nanos(1)) {
                    self.poll_inner(before, out);
                }
                self.set_pending(plan, when);
                self.poll_inner(now, out);
            }
            ApplyAt::Immediate => {
                self.poll_inner(now, out);
                self.clear_pending();
                self.apply_now(ns(now), plan, out);
            }
        }
    }

    /// Swaps the plan in the middle of a bar (see [`ApplyAt::Immediate`]).
    fn apply_now(&mut self, now: u64, plan: Box<Plan>, out: &mut impl FnMut(Timed)) {
        let was_sounding = self.install(plan, now, out);
        let index = self.current_index();
        for idx in 0..self.plan.parts.len() {
            let part = &mut self.plan.parts[idx];
            if part.muted {
                continue;
            }
            match part.rhythm {
                Rhythm::Hold => part.hold_sync_now(index, out, now),
                Rhythm::Steps { .. } => {
                    if was_sounding[part.id as usize] {
                        self.retrigger(idx, index, now, out);
                    }
                    self.rebuild_part(idx, now);
                }
            }
        }
    }

    /// Makes `new` the plan at time `at`: the notes of parts that cannot carry on (removed, other
    /// route or rhythm, or muted) get NOTE OFF; a Hold part that stays Hold on the same route
    /// keeps its notes. Returns which parts (by [`PartId`] index) were sounding. Drops the queue.
    fn install(
        &mut self,
        mut new: Box<Plan>,
        at: u64,
        out: &mut impl FnMut(Timed),
    ) -> [bool; PartId::ALL.len()] {
        let mut was_sounding = [false; PartId::ALL.len()];
        for old in &mut self.plan.parts {
            if !old.sounding.is_empty() {
                was_sounding[old.id as usize] = true;
            }
            let keeper = new.part_mut(old.id).filter(|n| {
                old.rhythm == Rhythm::Hold
                    && n.rhythm == Rhythm::Hold
                    && n.route == old.route
                    && !n.muted
            });
            match keeper {
                Some(n) => n.sounding = std::mem::take(&mut old.sounding),
                None => old.release_all(out, at),
            }
        }
        self.swap_in(new);
        // the clock pulses of the bar go on; the notes are rebuilt by the caller
        self.queue.retain(|e| e.kind == QueuedKind::Clock);
        was_sounding
    }

    fn current_bar(&self) -> u64 {
        self.bars_started.saturating_sub(1)
    }

    fn current_index(&self) -> usize {
        self.plan
            .chord_index(self.current_bar(), self.sequence_start)
    }

    /// NOTE ON, at `now`, of the step of part `idx` that is running (only when its NOTE OFF is
    /// still ahead).
    fn retrigger(&mut self, idx: usize, index: usize, now: u64, out: &mut impl FnMut(Timed)) {
        let (start, len) = (self.bar_start, self.bar_len);
        let first_step = self.plan.parts[idx].first_step(
            self.current_bar(),
            self.sequence_start,
            self.plan.chord_bars,
        );
        let Plan { parts, scratch, .. } = &mut self.plan;
        let part = &mut parts[idx];
        if part.rhythm == Rhythm::Hold {
            return;
        }
        part.bar_events_into(index, first_step, scratch);
        let events = &*scratch;
        let time = |tick| tick_time(start, len, tick);
        let Some(current) = events
            .iter()
            .filter(|e| e.kind == GridKind::On && time(e.tick) <= now)
            .map(|e| e.tick)
            .max()
        else {
            return;
        };
        for e in events
            .iter()
            .filter(|e| e.kind == GridKind::On && e.tick == current)
        {
            // only a step (or ratchet part) whose NOTE OFF is still ahead is retriggered
            let released = events
                .iter()
                .find(|o| o.kind == GridKind::Off && o.note == e.note && o.tick > current)
                .is_some_and(|o| time(o.tick) <= now);
            if !released {
                part.note_on(out, now, e.note, e.velocity);
            }
        }
    }

    /// [`Self::rebuild_part_releasing`] for the changes that never end a sounding note early.
    fn rebuild_part(&mut self, idx: usize, now: u64) {
        let _ = self.rebuild_part_releasing(idx, now);
    }

    /// Re-renders the rest of the current bar for part `idx` after a change: drops its queued
    /// events and queues the NOTE ONs still ahead, plus the NOTE OFFs of notes that sound or of
    /// steps that have not started. Returns the notes that sound but whose step, as rendered now,
    /// ends at or before `now` (a shorter gate): they have no NOTE OFF left in the queue and
    /// the caller has to release them.
    fn rebuild_part_releasing(&mut self, idx: usize, now: u64) -> NoteList {
        let (start, len) = (self.bar_start, self.bar_len);
        let index = self.current_index();
        let bar = self.current_bar();
        let sequence_start = self.sequence_start;
        let Plan {
            parts,
            scratch,
            chord_bars,
            ..
        } = &mut self.plan;
        let part = &parts[idx];
        let id = part.id;
        self.queue.retain(|e| e.part != Some(id));
        if part.rhythm == Rhythm::Hold || part.muted {
            return NoteList::default();
        }
        let step = part.unit_ticks();
        let time = |tick| tick_time(start, len, tick);
        let first_step = part.first_step(bar, sequence_start, *chord_bars);
        part.bar_events_into(index, first_step, scratch);
        let mut ends_ahead = NoteList::default();
        for &e in scratch.iter() {
            let started = time(e.tick / step * step) <= now;
            let keep = match e.kind {
                GridKind::On => time(e.tick) > now,
                GridKind::Off => time(e.tick) > now && (part.sounding.contains(e.note) || !started),
            };
            if keep {
                if e.kind == GridKind::Off && started {
                    ends_ahead.push(e.note);
                }
                enqueue(
                    &mut self.queue,
                    &mut self.seq,
                    Queued {
                        at: time(e.tick),
                        kind: e.kind.into(),
                        part: Some(id),
                        note: e.note,
                        velocity: e.velocity,
                        seq: 0,
                    },
                );
            }
        }
        let mut stale = NoteList::default();
        for &note in part.sounding.as_slice() {
            if !ends_ahead.contains(note) {
                stale.push(note);
            }
        }
        self.sort_queue();
        stale
    }

    /// Sorts in place (no allocation); `seq` keeps entries with equal keys in queue order, as a
    /// stable sort would.
    fn sort_queue(&mut self) {
        self.queue
            .make_contiguous()
            .sort_unstable_by_key(|e| (e.at, e.kind, e.part, e.seq));
    }

    fn set_mute(&mut self, now: Duration, id: PartId, muted: bool, out: &mut impl FnMut(Timed)) {
        if !self.playing {
            return;
        }
        self.poll_inner(now, out);
        if let Some(part) = self
            .pending
            .as_mut()
            .and_then(|(plan, _)| plan.part_mut(id))
        {
            part.muted = muted;
        }
        let now = ns(now);
        let index = self.current_index();
        let Some(part) = self.plan.part_mut(id) else {
            return;
        };
        if part.muted == muted {
            return;
        }
        part.muted = muted;
        if muted {
            part.release_all(out, now);
            self.queue.retain(|e| e.part != Some(id));
        } else if part.rhythm == Rhythm::Hold {
            part.hold_sync_now(index, out, now);
        } else if let Some(idx) = self.plan.parts.iter().position(|p| p.id == id) {
            self.rebuild_part(idx, now);
        }
    }

    fn set_velocity(
        &mut self,
        now: Duration,
        id: PartId,
        velocity: u8,
        out: &mut impl FnMut(Timed),
    ) {
        if !self.playing {
            return;
        }
        self.poll_inner(now, out);
        let velocity = velocity.clamp(1, 127);
        if let Some(part) = self
            .pending
            .as_mut()
            .and_then(|(plan, _)| plan.part_mut(id))
        {
            part.velocity = velocity;
        }
        let Some(idx) = self.plan.parts.iter().position(|p| p.id == id) else {
            return;
        };
        self.plan.parts[idx].velocity = velocity;
        self.rebuild_part(idx, ns(now));
    }

    fn set_gate(&mut self, now: Duration, id: PartId, gate: u16, out: &mut impl FnMut(Timed)) {
        if !self.playing {
            return;
        }
        self.poll_inner(now, out);
        if let Some(part) = self
            .pending
            .as_mut()
            .and_then(|(plan, _)| plan.part_mut(id))
        {
            part.set_gate(gate);
        }
        let Some(idx) = self.plan.parts.iter().position(|p| p.id == id) else {
            return;
        };
        if !self.plan.parts[idx].set_gate(gate) {
            return;
        }
        let now = ns(now);
        let stale = self.rebuild_part_releasing(idx, now);
        let part = &mut self.plan.parts[idx];
        for &note in stale.as_slice() {
            part.note_off(out, now, note);
        }
    }

    fn set_route(&mut self, now: Duration, id: PartId, route: Route, out: &mut impl FnMut(Timed)) {
        if !self.playing {
            return;
        }
        self.poll_inner(now, out);
        let taken = |plan: &Plan| plan.parts.iter().any(|p| p.id != id && p.route == route);
        let known = self.plan.parts.iter().any(|p| p.id == id);
        if !known {
            return;
        }
        if route.channel > 15
            || taken(&self.plan)
            || self.pending.as_ref().is_some_and(|(p, _)| taken(p))
        {
            self.rejected += 1;
            return;
        }
        if let Some(part) = self
            .pending
            .as_mut()
            .and_then(|(plan, _)| plan.part_mut(id))
        {
            part.route = route;
        }
        let now = ns(now);
        let index = self.current_index();
        let Some(part) = self.plan.part_mut(id) else {
            return;
        };
        if part.route == route {
            return;
        }
        part.release_all(out, now);
        out(Timed {
            at: dur(now),
            action: Action::ChannelNotesOff { route: part.route },
        });
        part.route = route;
        if !part.muted && part.rhythm == Rhythm::Hold {
            part.hold_sync_now(index, out, now);
        }
    }

    /// All events due at or before `now`, in planned order (a late call yields a catch-up burst).
    /// Allocates; see [`Self::poll_into`] for the real-time form.
    pub fn poll(&mut self, now: Duration) -> Vec<Timed> {
        let mut out = Vec::new();
        self.poll_into(now, |t| out.push(t));
        self.drop_retired();
        out
    }

    /// Like [`Self::poll`], but every event goes to `out`, in order, and nothing is allocated or
    /// freed. A queued plan taken in at a bar start retires the old one (see
    /// [`Self::take_retired`]).
    pub fn poll_into(&mut self, now: Duration, mut out: impl FnMut(Timed)) {
        self.poll_inner(now, &mut out);
    }

    fn poll_inner(&mut self, now: Duration, out: &mut impl FnMut(Timed)) {
        let now = ns(now);
        while self.playing {
            match self.queue.front() {
                Some(e) if e.at <= now && e.at < self.next_bar => {
                    if let Some(e) = self.queue.pop_front() {
                        self.emit_queued(e, out);
                    }
                }
                _ if self.next_bar <= now => self.start_bar(out),
                _ => break,
            }
        }
    }

    fn emit_queued(&mut self, e: Queued, out: &mut impl FnMut(Timed)) {
        let Some(id) = e.part else {
            if !self.sync_active.is_empty() {
                out(Timed {
                    at: dur(e.at),
                    action: Action::Realtime {
                        ports: self.sync_active,
                        byte: MIDI_CLOCK,
                    },
                });
            }
            return;
        };
        let Some(part) = self.plan.part_mut(id) else {
            return;
        };
        match e.kind {
            QueuedKind::Off => part.note_off(out, e.at, e.note),
            QueuedKind::On if !part.muted => part.note_on(out, e.at, e.note, e.velocity),
            QueuedKind::On | QueuedKind::Clock => {}
        }
    }

    /// Start, at the bar start `at`, for the ports that should run the clock and have not got
    /// it. It goes out ahead of everything else of the bar (also of the NOTE OFFs of a
    /// replacement taken in at the same instant).
    fn start_clock(&mut self, at: u64, out: &mut impl FnMut(Timed)) {
        let starting = self.wanted_sync_ports().difference(self.sync_active);
        if !starting.is_empty() {
            out(Timed {
                at: dur(at),
                action: Action::Realtime {
                    ports: starting,
                    byte: MIDI_START,
                },
            });
            self.sync_active = self.sync_active.union(starting);
        }
    }

    /// The pulses of the bar that started at `self.bar_start`, when the clock runs.
    fn queue_pulses(&mut self) {
        if self.sync_active.is_empty() {
            return;
        }
        let (start, len) = (self.bar_start, self.bar_len);
        for k in 0..PULSES_PER_BAR {
            enqueue(
                &mut self.queue,
                &mut self.seq,
                Queued {
                    at: pulse_time(start, len, k),
                    kind: QueuedKind::Clock,
                    part: None,
                    note: 0,
                    velocity: 0,
                    seq: 0,
                },
            );
        }
    }

    fn is_sequence_start(&self, bar: u64) -> bool {
        let len = self.plan.sequence_bars();
        len > 0 && bar.saturating_sub(self.sequence_start).is_multiple_of(len)
    }

    fn start_bar(&mut self, out: &mut impl FnMut(Timed)) {
        let bar = self.bars_started;
        let at = self.next_bar;
        self.start_clock(at, out);
        let take = match &self.pending {
            Some((_, ApplyAt::NextSequence)) => self.is_sequence_start(bar),
            Some(_) => true,
            None => false,
        };
        if take {
            if let Some((plan, when)) = self.pending.take() {
                if when == ApplyAt::NextSequence {
                    self.sequence_start = bar;
                }
                self.install(plan, at, out);
            }
        }
        self.bar_start = at;
        self.bar_len = ns(bar_duration(self.config.bpm));
        self.queue_pulses();
        let index = self.plan.chord_index(bar, self.sequence_start);
        let sequence_start = self.sequence_start;
        let (start, len) = (self.bar_start, self.bar_len);
        let Plan {
            parts,
            scratch,
            chord_bars,
            ..
        } = &mut self.plan;
        for part in parts.iter_mut() {
            if part.muted {
                continue;
            }
            match part.rhythm {
                Rhythm::Hold => {
                    let kept = part.hold_release(index, out, at);
                    for &note in &part.chords[index] {
                        if !kept.contains(note) {
                            enqueue(
                                &mut self.queue,
                                &mut self.seq,
                                Queued {
                                    at,
                                    kind: QueuedKind::On,
                                    part: Some(part.id),
                                    note,
                                    velocity: part.velocity,
                                    seq: 0,
                                },
                            );
                        }
                    }
                }
                Rhythm::Steps { .. } => {
                    let first_step = part.first_step(bar, sequence_start, *chord_bars);
                    part.bar_events_into(index, first_step, scratch);
                    for e in scratch.iter() {
                        enqueue(
                            &mut self.queue,
                            &mut self.seq,
                            Queued {
                                at: tick_time(start, len, e.tick),
                                kind: e.kind.into(),
                                part: Some(part.id),
                                note: e.note,
                                velocity: e.velocity,
                                seq: 0,
                            },
                        );
                    }
                }
            }
        }
        self.sort_queue();
        self.next_bar = at + self.bar_len;
        self.bars_started += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{Clock, VirtualClock};

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn millis(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn chord(notes: &[u8]) -> Vec<Note> {
        notes.iter().map(|&n| Note::new(n).unwrap()).collect()
    }

    fn c_f_g() -> Cmd {
        Cmd::Start {
            chords: vec![
                chord(&[60, 64, 67]),
                chord(&[65, 69, 72]),
                chord(&[67, 71, 74]),
            ],
        }
    }

    /// Drives the engine on the virtual clock, jumping from deadline to deadline up to `until`.
    fn run_until(engine: &mut Engine, clock: &VirtualClock, until: Duration) -> Vec<Timed> {
        let mut out = Vec::new();
        while let Some(d) = engine.next_deadline() {
            if d > until {
                break;
            }
            clock.set(d);
            out.extend(engine.poll(clock.now()));
        }
        out
    }

    fn note_ons(events: &[Timed]) -> Vec<(Duration, u8)> {
        events
            .iter()
            .filter_map(|e| match e.action {
                Action::NoteOn { note, .. } => Some((e.at, note)),
                _ => None,
            })
            .collect()
    }

    fn note_offs(events: &[Timed]) -> Vec<(Duration, u8)> {
        events
            .iter()
            .filter_map(|e| match e.action {
                Action::NoteOff { note, .. } => Some((e.at, note)),
                _ => None,
            })
            .collect()
    }

    fn starts_of(events: &[Timed], root: u8) -> Vec<Duration> {
        note_ons(events)
            .into_iter()
            .filter(|&(_, n)| n == root)
            .map(|(t, _)| t)
            .collect()
    }

    #[test]
    fn bar_at_120_bpm_is_exactly_2_seconds() {
        assert_eq!(bar_duration(120.0), secs(2));
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), c_f_g());
        ev.extend(run_until(&mut e, &clock, secs(2)));
        assert_eq!(
            note_ons(&ev),
            [
                (secs(0), 60),
                (secs(0), 64),
                (secs(0), 67),
                (secs(2), 65),
                (secs(2), 69),
                (secs(2), 72)
            ]
        );
    }

    #[test]
    fn note_off_comes_at_gate_before_bar_end() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), c_f_g());
        ev.extend(run_until(&mut e, &clock, millis(1799)));
        assert!(note_offs(&ev).is_empty());
        ev.extend(run_until(&mut e, &clock, millis(1800)));
        assert_eq!(
            note_offs(&ev),
            [(millis(1800), 60), (millis(1800), 64), (millis(1800), 67)]
        );
    }

    #[test]
    fn gate_is_configurable() {
        let mut e = Engine::new(Config {
            gate_permille: 500,
            ..Config::default()
        });
        e.handle(secs(0), c_f_g());
        assert_eq!(e.next_deadline(), Some(secs(1)));
    }

    #[test]
    fn progression_advances_per_bar_and_loops() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), c_f_g());
        ev.extend(run_until(&mut e, &clock, secs(8)));
        assert_eq!(starts_of(&ev, 60), [secs(0), secs(6)]);
        assert_eq!(starts_of(&ev, 65), [secs(2), secs(8)]);
        assert_eq!(starts_of(&ev, 67), [secs(0), secs(4), secs(6)]);
        assert_eq!(starts_of(&ev, 71), [secs(4)]);
    }

    #[test]
    fn notes_never_overlap_and_events_are_ordered() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), c_f_g());
        ev.extend(run_until(&mut e, &clock, secs(20)));
        // chords C(60,64,67) and G(67,71,74) share note 67 but it is released before it retriggers
        let mut active = std::collections::BTreeSet::new();
        for t in &ev {
            match t.action {
                Action::NoteOn { note, .. } => assert!(active.insert(note), "{note} doubled"),
                Action::NoteOff { note, .. } => assert!(active.remove(&note)),
                Action::AllNotesOff { .. }
                | Action::ChannelNotesOff { .. }
                | Action::Realtime { .. } => {
                    unreachable!()
                }
            }
        }
        assert!(ev.windows(2).all(|w| w[0].at <= w[1].at));
    }

    #[test]
    fn bpm_change_applies_from_next_bar() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let start = Cmd::Start {
            chords: vec![chord(&[60]), chord(&[62]), chord(&[64])],
        };
        let mut ev = e.handle(clock.now(), start);
        ev.extend(run_until(&mut e, &clock, millis(500)));
        clock.set(millis(500));
        assert!(e.handle(clock.now(), Cmd::SetBpm(60.0)).is_empty());
        ev.extend(run_until(&mut e, &clock, secs(10)));
        // bar 0 keeps 2 s (planned before the change), later bars last 4 s each
        assert_eq!(
            note_ons(&ev),
            [(secs(0), 60), (secs(2), 62), (secs(6), 64), (secs(10), 60)]
        );
        assert_eq!(
            note_offs(&ev),
            [
                (millis(1800), 60),
                (secs(2) + millis(3600), 62),
                (secs(6) + millis(3600), 64)
            ]
        );
    }

    #[test]
    fn bpm_is_clamped_and_non_finite_ignored() {
        let mut e = Engine::new(Config::default());
        e.handle(secs(0), Cmd::SetBpm(f64::NAN));
        assert_eq!(e.state().bpm, 120.0);
        e.handle(secs(0), Cmd::SetBpm(1.0));
        assert_eq!(e.state().bpm, MIN_BPM);
        e.handle(secs(0), Cmd::SetBpm(1e6));
        assert_eq!(e.state().bpm, MAX_BPM);
    }

    #[test]
    fn stop_silences_and_halts() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        let ev = e.handle(millis(500), Cmd::Stop);
        assert_eq!(
            ev,
            [Timed {
                at: millis(500),
                action: Action::AllNotesOff { port: None }
            }]
        );
        assert_eq!(e.next_deadline(), None);
        assert!(e.poll(secs(100)).is_empty());
        assert!(!e.state().playing);
    }

    #[test]
    fn panic_silences_but_timeline_continues() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        let ev = e.handle(millis(500), Cmd::Panic);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].action, Action::AllNotesOff { port: None });
        let ev = run_until(&mut e, &clock, secs(2));
        assert_eq!(note_ons(&ev)[0], (secs(2), 65));
        assert!(note_offs(&ev).is_empty());
    }

    #[test]
    fn start_ignores_empty_progression() {
        let mut e = Engine::new(Config::default());
        assert!(e.handle(secs(0), Cmd::Start { chords: vec![] }).is_empty());
        assert!(!e.state().playing);
    }

    #[test]
    fn restart_while_playing_silences_first_and_begins_at_bar_zero() {
        let mut e = Engine::new(Config::default());
        e.handle(secs(0), c_f_g());
        e.poll(secs(2));
        let ev = e.handle(secs(3), c_f_g());
        assert_eq!(ev[0].action, Action::AllNotesOff { port: None });
        assert_eq!(note_ons(&ev)[0], (secs(3), 60));
        assert_eq!(e.state().bar, 0);
    }

    #[test]
    fn start_at_nonzero_time_is_anchored_there() {
        let mut e = Engine::new(Config::default());
        let ev = e.handle(secs(5), c_f_g());
        assert_eq!(note_ons(&ev)[0].0, secs(5));
        assert_eq!(e.next_deadline(), Some(secs(5) + millis(1800)));
    }

    #[test]
    fn state_tracks_bar_and_chord() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        assert_eq!(
            e.state(),
            State {
                playing: false,
                bar: 0,
                chord_index: 0,
                bpm: 120.0,
                pending_replace: false
            }
        );
        e.handle(clock.now(), c_f_g());
        assert_eq!((e.state().bar, e.state().chord_index), (0, 0));
        run_until(&mut e, &clock, secs(2));
        assert_eq!((e.state().bar, e.state().chord_index), (1, 1));
        run_until(&mut e, &clock, secs(6));
        assert_eq!((e.state().bar, e.state().chord_index), (3, 0));
        assert!(e.state().playing);
    }

    fn replace(notes: &[&[u8]], when: ApplyAt) -> Cmd {
        Cmd::Replace {
            chords: notes.iter().map(|c| chord(c)).collect(),
            when,
        }
    }

    /// Two chords (D, G) that share no note with C, F (G has 67 like the first progression's G).
    fn d_g(when: ApplyAt) -> Cmd {
        replace(&[&[62, 66, 69], &[67, 71, 74]], when)
    }

    fn at_time(e: &mut Engine, clock: &VirtualClock, t: Duration, cmd: Cmd) -> Vec<Timed> {
        clock.set(t);
        e.handle(t, cmd)
    }

    fn on(at: Duration, note: u8) -> Timed {
        Timed {
            at,
            action: Action::NoteOn {
                route: Route::default(),
                note,
                velocity: 100,
            },
        }
    }

    fn off(at: Duration, note: u8) -> Timed {
        Timed {
            at,
            action: Action::NoteOff {
                route: Route::default(),
                note,
            },
        }
    }

    #[test]
    fn events_carry_the_engine_route() {
        let route = Route::new(1, 5);
        let mut e = Engine::with_route(Config::default(), route);
        let mut ev = e.handle(Duration::ZERO, c_f_g());
        ev.extend(e.poll(millis(1900)));
        e.handle(
            millis(1900),
            Cmd::Replace {
                chords: vec![chord(&[50, 54, 57])],
                when: ApplyAt::Immediate,
            },
        );
        assert!(!ev.is_empty());
        for t in ev {
            match t.action {
                Action::NoteOn { route: r, .. } | Action::NoteOff { route: r, .. } => {
                    assert_eq!(r, route)
                }
                Action::AllNotesOff { .. }
                | Action::ChannelNotesOff { .. }
                | Action::Realtime { .. } => {
                    unreachable!()
                }
            }
        }
    }

    #[test]
    fn default_engine_plays_port_0_channel_0() {
        let mut e = Engine::new(Config::default());
        let ev = e.handle(Duration::ZERO, c_f_g());
        assert_eq!(
            ev,
            [
                on(Duration::ZERO, 60),
                on(Duration::ZERO, 64),
                on(Duration::ZERO, 67)
            ]
        );
        assert_eq!(Route::default(), Route::new(0, CHANNEL));
    }

    #[test]
    fn immediate_swaps_chord_in_the_same_instant_and_keeps_the_grid() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), c_f_g());
        ev.extend(run_until(&mut e, &clock, millis(500)));
        let swap = at_time(&mut e, &clock, millis(500), d_g(ApplyAt::Immediate));
        let t = millis(500);
        assert_eq!(
            swap,
            [
                off(t, 60),
                off(t, 64),
                off(t, 67),
                on(t, 62),
                on(t, 66),
                on(t, 69)
            ]
        );
        ev.extend(swap);
        ev.extend(run_until(&mut e, &clock, secs(4)));
        // the new notes are released at the original gate, bars start where they always did
        assert_eq!(
            note_offs(&ev),
            [
                (millis(500), 60),
                (millis(500), 64),
                (millis(500), 67),
                (millis(1800), 62),
                (millis(1800), 66),
                (millis(1800), 69),
                (millis(3800), 67),
                (millis(3800), 71),
                (millis(3800), 74)
            ]
        );
        assert_eq!(starts_of(&ev, 67), [secs(0), secs(2)]);
        assert_eq!(starts_of(&ev, 62), [millis(500), secs(4)]);
        assert!(!e.state().pending_replace);
    }

    #[test]
    fn immediate_uses_the_same_bar_index_modulo_new_length() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        run_until(&mut e, &clock, secs(4)); // bar 2 sounds (third chord, index 2)
        assert_eq!((e.state().bar, e.state().chord_index), (2, 2));
        let swap = at_time(&mut e, &clock, millis(4100), d_g(ApplyAt::Immediate));
        // 2 % 2 == 0 -> first chord of the new progression
        let t = millis(4100);
        assert_eq!(note_ons(&swap), [(t, 62), (t, 66), (t, 69)]);
        assert_eq!((e.state().bar, e.state().chord_index), (2, 0));
        let ev = run_until(&mut e, &clock, secs(6));
        assert_eq!(starts_of(&ev, 67), [secs(6)]); // bar 3 -> index 1 (G)
        assert_eq!(e.state().chord_index, 1);
    }

    #[test]
    fn immediate_after_the_gate_does_not_retrigger_and_starts_with_next_bar() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        run_until(&mut e, &clock, millis(1800));
        let swap = at_time(&mut e, &clock, millis(1900), d_g(ApplyAt::Immediate));
        assert!(swap.is_empty());
        let ev = run_until(&mut e, &clock, secs(2));
        // bar 1 -> index 1 of the new progression (G)
        assert_eq!(note_ons(&ev), [(secs(2), 67), (secs(2), 71), (secs(2), 74)]);
    }

    #[test]
    fn immediate_right_on_the_gate_counts_as_after_it() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        let swap = at_time(&mut e, &clock, millis(1800), d_g(ApplyAt::Immediate));
        let t = millis(1800);
        assert_eq!(note_offs(&swap), [(t, 60), (t, 64), (t, 67)]);
        assert!(note_ons(&swap).is_empty());
    }

    #[test]
    fn immediate_right_on_a_bar_boundary_plays_the_new_chord_once() {
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(secs(0), c_f_g());
        ev.extend(e.handle(secs(2), d_g(ApplyAt::Immediate)));
        // the due bar 1 starts first (old progression), then it is swapped in place
        assert_eq!(note_ons(&ev).len(), 9);
        assert_eq!(starts_of(&ev, 65), [secs(2)]);
        assert_eq!(starts_of(&ev, 67), [secs(0), secs(2)]);
        assert_eq!((e.state().bar, e.state().chord_index), (1, 1));
        let mut active = std::collections::BTreeSet::new();
        for t in &ev {
            match t.action {
                Action::NoteOn { note, .. } => assert!(active.insert(note)),
                Action::NoteOff { note, .. } => assert!(active.remove(&note)),
                Action::AllNotesOff { .. }
                | Action::ChannelNotesOff { .. }
                | Action::Realtime { .. } => {
                    unreachable!()
                }
            }
        }
        assert_eq!(active, [67, 71, 74].into());
    }

    #[test]
    fn immediate_after_panic_stays_silent_until_the_next_bar() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        at_time(&mut e, &clock, millis(500), Cmd::Panic);
        let swap = at_time(&mut e, &clock, millis(600), d_g(ApplyAt::Immediate));
        assert!(swap.is_empty());
        let ev = run_until(&mut e, &clock, secs(2));
        assert_eq!(note_ons(&ev), [(secs(2), 67), (secs(2), 71), (secs(2), 74)]);
    }

    #[test]
    fn next_bar_waits_for_the_boundary_and_plays_the_old_chord_to_its_end() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), c_f_g());
        ev.extend(run_until(&mut e, &clock, millis(500)));
        let queued = at_time(&mut e, &clock, millis(500), d_g(ApplyAt::NextBar));
        assert!(queued.is_empty());
        assert!(e.state().pending_replace);
        assert_eq!(e.next_deadline(), Some(millis(1800)));
        ev.extend(run_until(&mut e, &clock, millis(1999)));
        let t = millis(1800);
        assert_eq!(note_offs(&ev), [(t, 60), (t, 64), (t, 67)]);
        assert!(e.state().pending_replace);
        let ev = run_until(&mut e, &clock, secs(6));
        assert!(!e.state().pending_replace);
        // bar 1 -> index 1 of the new progression (G), bar 2 -> index 0 (D), 2000 ms apart
        assert_eq!(
            note_ons(&ev),
            [
                (secs(2), 67),
                (secs(2), 71),
                (secs(2), 74),
                (secs(4), 62),
                (secs(4), 66),
                (secs(4), 69),
                (secs(6), 67),
                (secs(6), 71),
                (secs(6), 74)
            ]
        );
    }

    #[test]
    fn last_next_bar_before_the_boundary_wins() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        at_time(&mut e, &clock, millis(100), d_g(ApplyAt::NextBar));
        let cmd = replace(&[&[50], &[52]], ApplyAt::NextBar);
        at_time(&mut e, &clock, millis(900), cmd);
        let ev = run_until(&mut e, &clock, secs(4));
        let later: Vec<u8> = note_ons(&ev)
            .into_iter()
            .filter(|x| x.0 > Duration::ZERO)
            .map(|x| x.1)
            .collect();
        assert_eq!(later, [52, 50]);
    }

    #[test]
    fn replace_at_the_boundary_instant_applies_from_the_following_bar() {
        let mut e = Engine::new(Config::default());
        e.handle(secs(0), c_f_g());
        let ev = e.handle(secs(2), d_g(ApplyAt::NextBar));
        assert_eq!(starts_of(&ev, 65), [secs(2)]);
        assert!(e.state().pending_replace);
        let ev = e.poll(secs(4));
        assert_eq!(starts_of(&ev, 62), [secs(4)]);
    }

    #[test]
    fn immediate_cancels_a_queued_next_bar() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), c_f_g());
        let queued = replace(&[&[50]], ApplyAt::NextBar);
        at_time(&mut e, &clock, millis(100), queued);
        assert!(e.state().pending_replace);
        at_time(&mut e, &clock, millis(200), d_g(ApplyAt::Immediate));
        assert!(!e.state().pending_replace);
        let ev = run_until(&mut e, &clock, secs(2));
        assert_eq!(note_ons(&ev), [(secs(2), 67), (secs(2), 71), (secs(2), 74)]);
    }

    #[test]
    fn replace_while_stopped_or_empty_is_ignored() {
        let mut e = Engine::new(Config::default());
        for when in [ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence] {
            assert!(e.handle(secs(1), d_g(when)).is_empty());
            assert!(!e.state().pending_replace);
            assert_eq!(e.next_deadline(), None);
        }
        // nothing was remembered: Start brings its own progression
        let ev = e.handle(secs(2), c_f_g());
        assert_eq!(note_ons(&ev)[0], (secs(2), 60));
        let before = e.state();
        for when in [ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence] {
            let cmd = Cmd::Replace {
                chords: vec![],
                when,
            };
            assert!(e.handle(secs(3), cmd).is_empty());
        }
        assert_eq!(e.state(), before);
    }

    #[test]
    fn stop_start_and_panic_vs_a_queued_replacement() {
        let mut e = Engine::new(Config::default());
        e.handle(secs(0), c_f_g());
        e.handle(millis(100), d_g(ApplyAt::NextBar));
        e.handle(millis(200), Cmd::Panic);
        assert!(e.state().pending_replace, "panic keeps the timeline");
        e.handle(millis(300), Cmd::Stop);
        assert!(!e.state().pending_replace);
        e.handle(secs(1), d_g(ApplyAt::NextBar));
        assert!(!e.state().pending_replace);
        e.handle(secs(2), c_f_g());
        e.handle(millis(2100), d_g(ApplyAt::NextBar));
        e.handle(millis(2200), c_f_g());
        assert!(!e.state().pending_replace);
        let ev = e.poll(millis(4200));
        assert_eq!(starts_of(&ev, 65), [millis(4200)]);
    }

    #[test]
    fn replace_at_any_moment_never_doubles_or_loses_a_note_nor_moves_the_grid() {
        for when in [ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence] {
            for t_ms in (0..6000).step_by(70) {
                let clock = VirtualClock::new();
                let mut e = Engine::new(Config::default());
                let mut ev = e.handle(clock.now(), c_f_g());
                ev.extend(run_until(&mut e, &clock, millis(t_ms)));
                ev.extend(at_time(&mut e, &clock, millis(t_ms), d_g(when)));
                ev.extend(run_until(&mut e, &clock, secs(12)));
                ev.extend(e.handle(secs(12), Cmd::Stop));
                let mut active = std::collections::BTreeSet::new();
                for t in &ev {
                    match t.action {
                        Action::NoteOn { note, .. } => {
                            assert!(active.insert(note), "{when:?}@{t_ms}: {note} doubled");
                        }
                        Action::NoteOff { note, .. } => {
                            assert!(active.remove(&note), "{when:?}@{t_ms}: stray off {note}");
                        }
                        Action::AllNotesOff { .. } | Action::ChannelNotesOff { .. } => {
                            active.clear()
                        }
                        Action::Realtime { .. } => unreachable!(),
                    }
                }
                assert!(active.is_empty());
                assert!(ev.windows(2).all(|w| w[0].at <= w[1].at), "{when:?}@{t_ms}");
                // the bar grid stays at 2 s: every bar start has NOTE ONs on the grid
                for bar in 0..6u64 {
                    let on_grid = ev.iter().any(|t| {
                        t.at == secs(2 * bar) && matches!(t.action, Action::NoteOn { .. })
                    });
                    assert!(on_grid, "{when:?}@{t_ms}: bar {bar} missing");
                }
            }
        }
    }

    fn four() -> Cmd {
        Cmd::Start {
            chords: [60, 62, 64, 65].iter().map(|&n| chord(&[n])).collect(),
        }
    }

    fn seq(roots: &[u8]) -> Cmd {
        Cmd::Replace {
            chords: roots.iter().map(|&n| chord(&[n])).collect(),
            when: ApplyAt::NextSequence,
        }
    }

    /// NOTE ONs as (whole seconds, note); the single-note chords make them readable.
    fn roots(events: &[Timed]) -> Vec<(u64, u8)> {
        note_ons(events)
            .into_iter()
            .map(|(t, n)| (t.as_secs(), n))
            .collect()
    }

    #[test]
    fn next_sequence_mid_sequence_waits_for_the_loop_and_starts_from_chord_0() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), four());
        ev.extend(run_until(&mut e, &clock, millis(3000)));
        let queued = at_time(&mut e, &clock, millis(3000), seq(&[70, 71, 72, 73]));
        assert!(queued.is_empty());
        assert!(e.state().pending_replace);
        ev.extend(run_until(&mut e, &clock, millis(7999)));
        assert!(e.state().pending_replace);
        ev.extend(run_until(&mut e, &clock, secs(14)));
        assert!(!e.state().pending_replace);
        assert_eq!(
            roots(&ev),
            [
                (0, 60),
                (2, 62),
                (4, 64),
                (6, 65),
                (8, 70),
                (10, 71),
                (12, 72),
                (14, 73)
            ]
        );
    }

    #[test]
    fn next_sequence_with_another_length_counts_the_phase_from_zero() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), four());
        ev.extend(run_until(&mut e, &clock, secs(1)));
        at_time(&mut e, &clock, secs(1), seq(&[80, 81, 82]));
        ev.extend(run_until(&mut e, &clock, secs(8)));
        assert_eq!((e.state().bar, e.state().chord_index), (4, 0));
        ev.extend(run_until(&mut e, &clock, secs(14)));
        assert_eq!((e.state().bar, e.state().chord_index), (7, 0));
        assert_eq!(
            roots(&ev),
            [
                (0, 60),
                (2, 62),
                (4, 64),
                (6, 65),
                (8, 80),
                (10, 81),
                (12, 82),
                (14, 80)
            ]
        );
        // a second swap is aligned to the 3-bar sequence that started at bar 4, not to a 4-bar grid
        at_time(&mut e, &clock, millis(14500), seq(&[90, 91, 92, 93, 94]));
        let ev = run_until(&mut e, &clock, secs(24));
        assert_eq!(
            roots(&ev),
            [(16, 81), (18, 82), (20, 90), (22, 91), (24, 92)]
        );
    }

    #[test]
    fn next_sequence_sent_on_the_sequence_boundary_applies_at_once() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), four());
        ev.extend(run_until(&mut e, &clock, millis(7999)));
        let swap = at_time(&mut e, &clock, secs(8), seq(&[80, 81, 82]));
        assert!(!e.state().pending_replace);
        assert_eq!(roots(&swap), [(8, 80)]);
        ev.extend(swap);
        ev.extend(run_until(&mut e, &clock, secs(12)));
        assert_eq!(
            roots(&ev),
            [
                (0, 60),
                (2, 62),
                (4, 64),
                (6, 65),
                (8, 80),
                (10, 81),
                (12, 82)
            ]
        );
    }

    #[test]
    fn next_sequence_after_the_boundary_already_started_waits_a_full_sequence() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), four());
        // chord 0 of the second pass of the old progression has started at 8 s
        ev.extend(run_until(&mut e, &clock, secs(8)));
        ev.extend(at_time(&mut e, &clock, secs(8), seq(&[80, 81])));
        assert!(e.state().pending_replace);
        ev.extend(run_until(&mut e, &clock, secs(16)));
        let late: Vec<_> = roots(&ev).into_iter().filter(|x| x.0 >= 8).collect();
        assert_eq!(late, [(8, 60), (10, 62), (12, 64), (14, 65), (16, 80)]);
    }

    #[test]
    fn next_sequence_sent_in_the_tail_of_the_last_bar_enters_at_the_loop() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), four());
        ev.extend(run_until(&mut e, &clock, millis(7900)));
        ev.extend(at_time(&mut e, &clock, millis(7950), seq(&[80, 81])));
        ev.extend(run_until(&mut e, &clock, secs(10)));
        assert_eq!(roots(&ev).split_off(4), [(8, 80), (10, 81)]);
    }

    #[test]
    fn last_replace_wins_in_the_shared_queue() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        e.handle(clock.now(), four());
        at_time(&mut e, &clock, millis(100), seq(&[70]));
        at_time(&mut e, &clock, millis(200), seq(&[80, 81]));
        let ev = run_until(&mut e, &clock, secs(10));
        assert_eq!(roots(&ev).split_off(3), [(8, 80), (10, 81)]);

        // a NextBar queued after a NextSequence takes over and enters at the next bar
        let mut e = Engine::new(Config::default());
        e.handle(Duration::ZERO, four());
        e.handle(millis(100), seq(&[70]));
        e.handle(millis(200), replace(&[&[50], &[52]], ApplyAt::NextBar));
        let ev = e.poll(secs(4));
        assert_eq!(roots(&ev), [(2, 52), (4, 50)]);

        // and a NextSequence queued after a NextBar wins the other way round
        let mut e = Engine::new(Config::default());
        e.handle(Duration::ZERO, four());
        e.handle(millis(100), replace(&[&[50], &[52]], ApplyAt::NextBar));
        e.handle(millis(200), seq(&[80, 81]));
        let ev = e.poll(secs(8));
        assert_eq!(roots(&ev), [(2, 62), (4, 64), (6, 65), (8, 80)]);
    }

    #[test]
    fn next_bar_after_a_sequence_swap_keeps_the_phase_of_that_sequence() {
        let mut e = Engine::new(Config::default());
        e.handle(Duration::ZERO, four());
        e.handle(secs(1), seq(&[80, 81, 82]));
        e.poll(secs(8));
        assert_eq!((e.state().bar, e.state().chord_index), (4, 0));
        e.handle(millis(8100), replace(&[&[50], &[52]], ApplyAt::NextBar));
        let ev = e.poll(secs(12));
        // bars 5 and 6 of the sequence that started at bar 4 -> indexes 1, 0
        assert_eq!(roots(&ev), [(10, 52), (12, 50)]);
    }

    #[test]
    fn stop_start_and_immediate_vs_a_queued_next_sequence() {
        let mut e = Engine::new(Config::default());
        e.handle(Duration::ZERO, four());
        e.handle(millis(100), seq(&[80]));
        e.handle(millis(150), Cmd::Panic);
        assert!(e.state().pending_replace, "panic keeps the timeline");
        e.handle(millis(200), d_g(ApplyAt::Immediate));
        assert!(!e.state().pending_replace);
        e.handle(millis(300), seq(&[80]));
        e.handle(millis(400), Cmd::Stop);
        assert!(!e.state().pending_replace);
        // Start resets the phase left by an earlier sequence swap
        e.handle(secs(1), four());
        e.handle(secs(1), seq(&[80, 81, 82]));
        e.poll(secs(9));
        e.handle(secs(10), four());
        let ev = e.poll(secs(12));
        assert_eq!(roots(&ev), [(12, 62)]);
        assert_eq!((e.state().bar, e.state().chord_index), (1, 1));
    }

    #[test]
    fn odd_bpm_does_not_drift() {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config {
            bpm: 130.0,
            ..Config::default()
        });
        let start = Cmd::Start {
            chords: vec![chord(&[60])],
        };
        let mut ev = e.handle(clock.now(), start);
        ev.extend(run_until(&mut e, &clock, secs(20)));
        let bar = bar_duration(130.0);
        let starts = starts_of(&ev, 60);
        assert!(starts.len() > 10);
        for (i, t) in starts.iter().enumerate() {
            assert_eq!(*t, bar * i as u32);
        }
    }
}
