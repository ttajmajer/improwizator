//! Lock-free exchange between the [`Builder`](crate::Builder) (any non-real-time thread) and the
//! [`Processor`](crate::Processor) (the audio thread). Only std atomics; nothing here blocks.
//!
//! * `latest`: single-slot mailbox of the newest *applied* plan. The builder swaps a new plan in
//!   (and drops the plan it displaces itself); the processor swaps it out while playing and
//!   sends it to the engine as a replacement.
//! * `spares`: copies of the applied plan kept ready for a (re)start. The processor takes one
//!   whenever the engine has to start from scratch; the builder refills empty slots.
//! * `garbage`: single-producer single-consumer ring of the plans the engine has let go of. The
//!   processor pushes, the builder pops and drops them.
//! * `live`: the parameters that reach the engine as cheap commands (mute, velocity, gate,
//!   channel, fallback tempo, accept mode), stored as `f32` bits.
//! * `jump`: the newest chord jump requested by a trigger (manual mode), see [`Shared::request_jump`].
//! * `playing`, `flags`, `queued_chord`, `bridge`: feedback from the processor.
//! * `latest_gen`, `active_gen`, `queued_gen`: generation numbers of the plans. The builder
//!   numbers every plan it publishes (`latest_gen`); the processor reports the generation of the
//!   plan the engine plays and of the replacement queued in it, so that the builder can tell
//!   which key plays (the key a bridge starts from) and which bridge labels belong to the bridge
//!   that sounds.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use impro_engine::{Plan, RetiredPlan};

/// Ready copies of the applied plan, enough for two restarts between builder calls.
pub(crate) const SPARES: usize = 2;
/// Retired plans that can wait for the builder.
const GARBAGE_SLOTS: usize = 32;

/// Slots of [`Shared::live`]: the ids of the parameters that never need a new plan.
pub(crate) mod slot {
    pub const PAD_MUTE: usize = 0;
    pub const PAD_VELOCITY: usize = 1;
    pub const PAD_CHANNEL: usize = 2;
    pub const BASS_MUTE: usize = 3;
    pub const BASS_VELOCITY: usize = 4;
    pub const BASS_GATE: usize = 5;
    pub const BASS_CHANNEL: usize = 6;
    pub const ARP_MUTE: usize = 7;
    pub const ARP_VELOCITY: usize = 8;
    pub const ARP_GATE: usize = 9;
    pub const ARP_CHANNEL: usize = 10;
    pub const TEMPO_FALLBACK: usize = 11;
    pub const ACCEPT: usize = 12;
    pub const MANUAL: usize = 13;
    pub const COUNT: usize = 14;

    /// Mute, velocity, channel and gate slot of each part, in `PartId::ALL` order.
    pub const MUTE: [usize; 3] = [PAD_MUTE, BASS_MUTE, ARP_MUTE];
    pub const VELOCITY: [usize; 3] = [PAD_VELOCITY, BASS_VELOCITY, ARP_VELOCITY];
    pub const CHANNEL: [usize; 3] = [PAD_CHANNEL, BASS_CHANNEL, ARP_CHANNEL];
    pub const GATE: [Option<usize>; 3] = [None, Some(BASS_GATE), Some(ARP_GATE)];
}

/// Parameter id of each live slot.
pub(crate) const LIVE_IDS: [u32; slot::COUNT] = [
    200, 201, 202, 300, 301, 302, 303, 400, 401, 402, 403, 104, 110, 117,
];

/// Bits of [`Shared::flags`].
pub(crate) const FLAG_TIME_SIG_WARNING: u32 = 1;
pub(crate) const FLAG_WAITING_FOR_PLAN: u32 = 2;
/// A replacement waits in the engine for its bar or sequence start.
pub(crate) const FLAG_REPLACEMENT_QUEUED: u32 = 4;
/// The engine changes chords manually.
pub(crate) const FLAG_MANUAL: u32 = 8;
/// A key modulation bridge plays (see [`Shared::bridge`]).
pub(crate) const FLAG_BRIDGE: u32 = 16;
/// The landing chord I plays after a bridge.
pub(crate) const FLAG_LANDING: u32 = 32;

/// Target of [`Shared::request_jump`] that means "the next chord".
const JUMP_NEXT: u64 = 0xFF;
/// `queued_chord` value for "no jump queued".
const NO_QUEUED_CHORD: usize = usize::MAX;

pub(crate) struct Shared {
    latest: AtomicPtr<Plan>,
    spares: [AtomicPtr<Plan>; SPARES],
    garbage: Ring<RetiredPlan>,
    live: [AtomicU32; slot::COUNT],
    playing: AtomicBool,
    flags: AtomicU32,
    /// Engine bar and chord index, for a UI.
    bar: AtomicU64,
    chord_index: AtomicUsize,
    /// Chord the engine jumps to at its next bar start; `NO_QUEUED_CHORD` when none.
    queued_chord: AtomicUsize,
    /// Newest jump request: `seq << 8 | target`, target `JUMP_NEXT` for the next chord.
    jump: AtomicU64,
    /// Host tempo of the last block as `f64` bits; NaN when the host gave none.
    host_tempo: AtomicU64,
    /// The builder holds changes that wait for the Apply trigger.
    changes_waiting: AtomicBool,
    /// Bridge position `index << 8 | len`, valid while [`FLAG_BRIDGE`] is set.
    bridge: AtomicU32,
    /// Generation of the newest published plan (0: none yet).
    latest_gen: AtomicU64,
    /// Generation of the plan the engine plays (0: none).
    active_gen: AtomicU64,
    /// Generation of the replacement queued in the engine (0: none).
    queued_gen: AtomicU64,
}

impl Shared {
    pub(crate) fn new() -> Self {
        Self {
            latest: AtomicPtr::new(ptr::null_mut()),
            spares: [const { AtomicPtr::new(ptr::null_mut()) }; SPARES],
            garbage: Ring::new(GARBAGE_SLOTS),
            live: [const { AtomicU32::new(0) }; slot::COUNT],
            playing: AtomicBool::new(false),
            flags: AtomicU32::new(0),
            bar: AtomicU64::new(0),
            chord_index: AtomicUsize::new(0),
            queued_chord: AtomicUsize::new(NO_QUEUED_CHORD),
            jump: AtomicU64::new(0),
            host_tempo: AtomicU64::new(f64::NAN.to_bits()),
            changes_waiting: AtomicBool::new(false),
            bridge: AtomicU32::new(0),
            latest_gen: AtomicU64::new(0),
            active_gen: AtomicU64::new(0),
            queued_gen: AtomicU64::new(0),
        }
    }

    // Builder side.

    /// Puts `plan` in the mailbox; returns the plan it displaces (never taken by the processor).
    pub(crate) fn publish_latest(&self, plan: Box<Plan>) -> Option<Box<Plan>> {
        take_raw(self.latest.swap(Box::into_raw(plan), Ordering::AcqRel))
    }

    /// Numbers the plan published next; call it before [`Self::publish_latest`].
    pub(crate) fn set_latest_gen(&self, gen: u64) {
        self.latest_gen.store(gen, Ordering::Release);
    }

    /// Replaces spare `i`; returns the plan it displaces.
    pub(crate) fn replace_spare(&self, i: usize, plan: Box<Plan>) -> Option<Box<Plan>> {
        take_raw(self.spares[i].swap(Box::into_raw(plan), Ordering::AcqRel))
    }

    pub(crate) fn spare_is_empty(&self, i: usize) -> bool {
        self.spares[i].load(Ordering::Acquire).is_null()
    }

    /// Next plan to drop, retired by the engine. Only the builder calls it (single consumer).
    pub(crate) fn pop_garbage(&self) -> Option<RetiredPlan> {
        self.garbage.pop()
    }

    pub(crate) fn store_live(&self, slot: usize, value: f32) {
        self.live[slot].store(value.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn set_changes_waiting(&self, waiting: bool) {
        self.changes_waiting.store(waiting, Ordering::Relaxed);
    }

    /// Requests a jump to chord `target` (`None`: the next chord). The newest request wins; only
    /// the builder calls it (single writer).
    pub(crate) fn request_jump(&self, target: Option<u8>) {
        let seq = (self.jump.load(Ordering::Relaxed) >> 8).wrapping_add(1);
        let target = target.map_or(JUMP_NEXT, |t| u64::from(t.min(0xFE)));
        self.jump.store(seq << 8 | target, Ordering::Release);
    }

    // Processor side.

    pub(crate) fn take_latest(&self) -> Option<Box<Plan>> {
        take_raw(self.latest.swap(ptr::null_mut(), Ordering::AcqRel))
    }

    /// A plan to start from: the mailbox first, then any spare.
    pub(crate) fn take_start_plan(&self) -> Option<Box<Plan>> {
        self.take_latest().or_else(|| {
            self.spares
                .iter()
                .find_map(|s| take_raw(s.swap(ptr::null_mut(), Ordering::AcqRel)))
        })
    }

    pub(crate) fn garbage_full(&self) -> bool {
        self.garbage.is_full()
    }

    /// Only the processor calls it (single producer); `Err` when the ring is full.
    pub(crate) fn push_garbage(&self, plan: RetiredPlan) -> Result<(), RetiredPlan> {
        self.garbage.push(plan)
    }

    pub(crate) fn live(&self, slot: usize) -> f32 {
        f32::from_bits(self.live[slot].load(Ordering::Relaxed))
    }

    pub(crate) fn set_playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::Release);
    }

    pub(crate) fn set_flags(&self, flags: u32) {
        self.flags.store(flags, Ordering::Relaxed);
    }

    pub(crate) fn set_position(&self, bar: u64, chord_index: usize) {
        self.bar.store(bar, Ordering::Relaxed);
        self.chord_index.store(chord_index, Ordering::Relaxed);
    }

    /// The newest jump request: its sequence number and target (`None`: the next chord).
    pub(crate) fn jump(&self) -> (u64, Option<u8>) {
        let v = self.jump.load(Ordering::Acquire);
        let target = v & 0xFF;
        (v >> 8, (target != JUMP_NEXT).then_some(target as u8))
    }

    pub(crate) fn set_queued_chord(&self, chord: Option<usize>) {
        let v = chord.unwrap_or(NO_QUEUED_CHORD);
        self.queued_chord.store(v, Ordering::Relaxed);
    }

    /// Generation of the plan the engine plays and of the queued replacement (0: none).
    pub(crate) fn set_gens(&self, active: u64, queued: u64) {
        self.active_gen.store(active, Ordering::Release);
        self.queued_gen.store(queued, Ordering::Release);
    }

    /// Position in the bridge that plays: `(index, len)`.
    pub(crate) fn set_bridge(&self, index: u8, len: u8) {
        self.bridge
            .store(u32::from(index) << 8 | u32::from(len), Ordering::Relaxed);
    }

    pub(crate) fn set_host_tempo(&self, bpm: Option<f64>) {
        let bits = bpm.filter(|b| b.is_finite()).unwrap_or(f64::NAN).to_bits();
        self.host_tempo.store(bits, Ordering::Relaxed);
    }

    // Either side.

    pub(crate) fn playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
    }

    pub(crate) fn flags(&self) -> u32 {
        self.flags.load(Ordering::Relaxed)
    }

    pub(crate) fn changes_waiting(&self) -> bool {
        self.changes_waiting.load(Ordering::Relaxed)
    }

    pub(crate) fn position(&self) -> (u64, usize) {
        (
            self.bar.load(Ordering::Relaxed),
            self.chord_index.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn queued_chord(&self) -> Option<usize> {
        Some(self.queued_chord.load(Ordering::Relaxed)).filter(|&c| c != NO_QUEUED_CHORD)
    }

    pub(crate) fn latest_gen(&self) -> u64 {
        self.latest_gen.load(Ordering::Acquire)
    }

    /// Generations of the plan the engine plays and of the queued replacement (0: none).
    pub(crate) fn gens(&self) -> (u64, u64) {
        (
            self.active_gen.load(Ordering::Acquire),
            self.queued_gen.load(Ordering::Acquire),
        )
    }

    /// `(index, len)` of the bridge; meaningful only while [`FLAG_BRIDGE`] is set.
    pub(crate) fn bridge(&self) -> (u8, u8) {
        let v = self.bridge.load(Ordering::Relaxed);
        ((v >> 8) as u8, v as u8)
    }

    pub(crate) fn host_tempo(&self) -> Option<f64> {
        Some(f64::from_bits(self.host_tempo.load(Ordering::Relaxed))).filter(|b| !b.is_nan())
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        drop(self.take_latest());
        for s in &self.spares {
            drop(take_raw(s.swap(ptr::null_mut(), Ordering::AcqRel)));
        }
    }
}

/// Owns the plan behind a pointer that came from `Box::into_raw` (null is `None`).
fn take_raw(p: *mut Plan) -> Option<Box<Plan>> {
    // SAFETY: every non-null pointer stored in a slot comes from `Box::into_raw` and is swapped
    // out exactly once, so ownership passes to the one caller that sees it.
    (!p.is_null()).then(|| unsafe { Box::from_raw(p) })
}

/// Bounded single-producer single-consumer queue over a buffer allocated once.
struct Ring<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    /// Next slot to read; written by the consumer only.
    head: AtomicUsize,
    /// Next slot to write; written by the producer only.
    tail: AtomicUsize,
}

// SAFETY: a slot is written only by the producer while it is outside `head..tail` and read only
// by the consumer while it is inside; the Release/Acquire pairs on `head`/`tail` order these
// accesses. `T` itself moves between threads, hence `T: Send`.
unsafe impl<T: Send> Sync for Ring<T> {}
unsafe impl<T: Send> Send for Ring<T> {}

impl<T> Ring<T> {
    fn new(capacity: usize) -> Self {
        Self {
            slots: std::iter::repeat_with(|| UnsafeCell::new(MaybeUninit::uninit()))
                .take(capacity)
                .collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    fn is_full(&self) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        tail.wrapping_sub(head) >= self.slots.len()
    }

    fn push(&self, value: T) -> Result<(), T> {
        if self.is_full() {
            return Err(value);
        }
        let tail = self.tail.load(Ordering::Relaxed);
        let cell = &self.slots[tail % self.slots.len()];
        // SAFETY: the slot is outside `head..tail`, so the consumer does not touch it, and only
        // this (single) producer writes.
        unsafe { (*cell.get()).write(value) };
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    fn pop(&self) -> Option<T> {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        let cell = &self.slots[head % self.slots.len()];
        // SAFETY: the slot is inside `head..tail`, so the producer wrote it and will not touch it
        // until `head` moves past it; it is read exactly once.
        let value = unsafe { (*cell.get()).assume_init_read() };
        self.head.store(head.wrapping_add(1), Ordering::Release);
        Some(value)
    }
}

impl<T> Drop for Ring<T> {
    fn drop(&mut self) {
        while self.pop().is_some() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_is_fifo_and_bounded() {
        let ring = Ring::new(3);
        assert!(ring.push(1).is_ok() && ring.push(2).is_ok() && ring.push(3).is_ok());
        assert!(ring.is_full());
        assert_eq!(ring.push(4), Err(4));
        assert_eq!(ring.pop(), Some(1));
        assert!(ring.push(4).is_ok());
        assert_eq!(
            (ring.pop(), ring.pop(), ring.pop()),
            (Some(2), Some(3), Some(4))
        );
        assert_eq!(ring.pop(), None);
    }

    #[test]
    fn ring_drops_what_is_left() {
        let item = std::rc::Rc::new(());
        {
            let ring = Ring::new(4);
            let _ = ring.push(item.clone());
            let _ = ring.push(item.clone());
            assert_eq!(std::rc::Rc::strong_count(&item), 3);
        }
        assert_eq!(std::rc::Rc::strong_count(&item), 1);
    }

    #[test]
    fn jump_requests_carry_a_sequence_and_a_target() {
        let shared = Shared::new();
        assert_eq!(shared.jump().0, 0);
        shared.request_jump(Some(3));
        assert_eq!(shared.jump(), (1, Some(3)));
        shared.request_jump(None);
        assert_eq!(shared.jump(), (2, None));
        assert_eq!(shared.queued_chord(), None);
        shared.set_queued_chord(Some(5));
        assert_eq!(shared.queued_chord(), Some(5));
    }

    #[test]
    fn mailbox_hands_each_plan_out_once() {
        let shared = Shared::new();
        assert!(shared.take_start_plan().is_none());
        assert!(shared.publish_latest(Box::default()).is_none());
        assert!(shared.publish_latest(Box::default()).is_some());
        assert!(shared.replace_spare(1, Box::default()).is_none());
        assert!(shared.take_start_plan().is_some());
        assert!(shared.take_latest().is_none());
        assert!(!shared.spare_is_empty(1));
        assert!(shared.take_start_plan().is_some());
        assert!(shared.spare_is_empty(1));
        assert!(shared.take_start_plan().is_none());
    }
}
