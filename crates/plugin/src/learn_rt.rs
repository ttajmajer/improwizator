//! Real-time side of MIDI learn for plugins: a lock-free mapping table and learn state shared
//! between the audio thread and the GUI/state thread. No locks, no allocation in the audio path.
//!
//! The table holds one source per CC number and one per Note number (the channel is part of the
//! entry), and only parameter targets: `Action` and `App` targets do not exist in a plugin and are
//! skipped by [`LearnTable::load`]. When a [`LearnMap`] holds the same number on several channels,
//! the first mapping in iteration order wins; this matches [`LearnMap::resolve`] with `omni` on,
//! while with `omni` off the losing channels are not served.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::learn::{param_effect, rising_cross, CcMemory, Effect, LearnMap};
use crate::learn::{MidiMsg, Source, SourceKind, Target};
use crate::params::PARAMS;

const VALID: u32 = 1 << 31;
const NOTE: u32 = 1 << 16;
const SLOTS: usize = 128;

/// Mapping table for the audio thread: entry = `valid | channel << 16 | index into PARAMS`.
pub struct LearnTable {
    cc: [AtomicU32; SLOTS],
    note: [AtomicU32; SLOTS],
}

impl Default for LearnTable {
    fn default() -> Self {
        Self::new()
    }
}

impl LearnTable {
    pub fn new() -> Self {
        Self {
            cc: [const { AtomicU32::new(0) }; SLOTS],
            note: [const { AtomicU32::new(0) }; SLOTS],
        }
    }

    /// Replaces the table with the parameter mappings of `map`. Call from the GUI/state thread;
    /// concurrent audio reads see each entry either old or new, never torn.
    pub fn load(&self, map: &LearnMap) {
        let mut cc = [0u32; SLOTS];
        let mut note = [0u32; SLOTS];
        for mapping in map.iter() {
            let Target::Param(key) = mapping.target else {
                continue;
            };
            let Some(index) = PARAMS.iter().position(|p| p.key == key) else {
                continue;
            };
            let Source {
                kind,
                number,
                channel,
            } = mapping.source;
            let slot = match kind {
                SourceKind::Cc => &mut cc[usize::from(number & 0x7F)],
                SourceKind::Note => &mut note[usize::from(number & 0x7F)],
            };
            if *slot == 0 {
                *slot = VALID | u32::from(channel & 0x0F) << 16 | index as u32;
            }
        }
        for (atom, value) in self.cc.iter().zip(cc) {
            atom.store(value, Ordering::Release);
        }
        for (atom, value) in self.note.iter().zip(note) {
            atom.store(value, Ordering::Release);
        }
    }

    /// Index into `PARAMS` of the parameter mapped to `msg`, honouring `omni`.
    fn find(&self, msg: &MidiMsg, omni: bool) -> Option<usize> {
        let slots = match msg.kind {
            SourceKind::Cc => &self.cc,
            SourceKind::Note => &self.note,
        };
        let entry = slots[usize::from(msg.number & 0x7F)].load(Ordering::Acquire);
        let channel = ((entry >> 16) & 0x0F) as u8;
        (entry & VALID != 0 && (omni || channel == msg.channel))
            .then_some((entry & 0xFFFF) as usize)
    }
}

/// Learn state shared between the audio thread (writes `captured` and `dirty`) and the GUI
/// (arms, reads). `dirty` has one bit per `PARAMS` index; `PARAMS` must have at most 64 entries.
pub struct LearnShared {
    armed: AtomicBool,
    captured: AtomicU32,
    dirty: AtomicU64,
}

impl Default for LearnShared {
    fn default() -> Self {
        Self::new()
    }
}

impl LearnShared {
    pub const fn new() -> Self {
        Self {
            armed: AtomicBool::new(false),
            captured: AtomicU32::new(0),
            dirty: AtomicU64::new(0),
        }
    }

    /// The next CC or Note On is captured instead of being applied.
    pub fn arm(&self) {
        self.captured.store(0, Ordering::Release);
        self.armed.store(true, Ordering::Release);
    }

    pub fn cancel(&self) {
        self.armed.store(false, Ordering::Release);
        self.captured.store(0, Ordering::Release);
    }

    pub fn is_armed(&self) -> bool {
        self.armed.load(Ordering::Acquire)
    }

    /// The captured source, once; `None` when nothing arrived since the last call.
    pub fn take_captured(&self) -> Option<Source> {
        let packed = self.captured.swap(0, Ordering::Acquire);
        (packed & VALID != 0).then_some(Source {
            kind: if packed & NOTE != 0 {
                SourceKind::Note
            } else {
                SourceKind::Cc
            },
            channel: ((packed >> 8) & 0x0F) as u8,
            number: (packed & 0x7F) as u8,
        })
    }

    /// Bit mask of `PARAMS` indices set by learned controllers since the last call.
    pub fn take_dirty(&self) -> u64 {
        self.dirty.swap(0, Ordering::Acquire)
    }

    fn capture(&self, msg: &MidiMsg) {
        let kind = match msg.kind {
            SourceKind::Cc => 0,
            SourceKind::Note => NOTE,
        };
        let packed =
            VALID | kind | u32::from(msg.channel & 0x0F) << 8 | u32::from(msg.number & 0x7F);
        self.captured.store(packed, Ordering::Release);
        self.armed.store(false, Ordering::Release);
    }

    fn mark_dirty(&self, index: usize) {
        if index < 64 {
            self.dirty.fetch_or(1 << index, Ordering::Release);
        }
    }
}

/// Audio-thread entry: captures the message while armed (and returns `None`), otherwise resolves
/// it through `table` with the same rules as [`LearnMap::resolve`] for parameter targets.
/// `SetParam` and `Toggle` also set the parameter's bit in `shared`'s dirty mask.
pub fn process_message(
    table: &LearnTable,
    shared: &LearnShared,
    omni: bool,
    mem: &mut CcMemory,
    msg: &MidiMsg,
) -> Option<Effect> {
    if shared.armed.load(Ordering::Acquire) {
        shared.capture(msg);
        return None;
    }
    let index = table.find(msg, omni)?;
    let crossed = rising_cross(msg, mem);
    let effect = param_effect(index, msg, crossed)?;
    if let Effect::SetParam { index, .. } | Effect::Toggle { index } = effect {
        shared.mark_dirty(index);
    }
    Some(effect)
}
