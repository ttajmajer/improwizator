//! Allocation-free set of the notes that sound right now, for hosts that must silence exactly
//! what is sounding (transport stop, reset, deactivate) without touching the heap.
//!
//! The set is a bitset of 16 channels x 128 keys per port (`[[u128; 16]; MAX_PORTS]`), plus a
//! 16-bit mask per port of the channels that got a NOTE ON since the last flush ("used"
//! channels). Feed it every [`Action`] the engine emits with [`ActiveNotes::track`] (or
//! [`ActiveNotes::apply`] to also get the silencing events of `AllNotesOff` / `ChannelNotesOff`);
//! [`ActiveNotes::flush`] then yields NOTE OFF for every sounding note and CC 123 on every used
//! channel. Nothing here allocates.

use crate::engine::Action;
use crate::routes::{PortId, Route};

/// Ports the set can address; routes beyond it are ignored (the calls return `false`).
pub const MAX_PORTS: usize = 8;
/// MIDI channels per port.
pub const CHANNELS: usize = 16;
/// MIDI keys per channel.
pub const KEYS: usize = 128;

/// One MIDI message that silences a note or a channel; produced by the `flush` family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlushEvent {
    /// NOTE OFF of `note` on `route`.
    NoteOff { route: Route, note: u8 },
    /// CC 123 (All Notes Off, value 0) on `route`.
    AllNotesOff { route: Route },
}

/// The sounding notes, `(port, channel, key)`, and the channels used since the last flush.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveNotes {
    keys: [[u128; CHANNELS]; MAX_PORTS],
    used: [u16; MAX_PORTS],
}

impl Default for ActiveNotes {
    fn default() -> Self {
        Self::new()
    }
}

/// Ascending indices of the set bits of a `u128`.
#[derive(Debug, Clone, Copy)]
struct Bits(u128);

impl Iterator for Bits {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        if self.0 == 0 {
            return None;
        }
        let key = self.0.trailing_zeros() as u8;
        self.0 &= self.0 - 1;
        Some(key)
    }
}

fn slot(route: Route, note: u8) -> Option<(usize, usize, u128)> {
    let (channel, note_ok) = (usize::from(route.channel), usize::from(note) < KEYS);
    (route.port < MAX_PORTS && channel < CHANNELS && note_ok).then(|| {
        let bit = 1u128 << note;
        (route.port, channel, bit)
    })
}

impl ActiveNotes {
    pub const fn new() -> Self {
        Self {
            keys: [[0; CHANNELS]; MAX_PORTS],
            used: [0; MAX_PORTS],
        }
    }

    /// Marks `note` as sounding on `route` and the channel as used. `false` (and no change)
    /// when the port, channel or note is out of range.
    pub fn note_on(&mut self, route: Route, note: u8) -> bool {
        let Some((port, channel, bit)) = slot(route, note) else {
            return false;
        };
        self.keys[port][channel] |= bit;
        self.used[port] |= 1 << channel;
        true
    }

    /// Marks `note` as silent on `route`. `false` when out of range; releasing a note that is
    /// not sounding is harmless. The channel stays "used" until the next flush.
    pub fn note_off(&mut self, route: Route, note: u8) -> bool {
        let Some((port, channel, bit)) = slot(route, note) else {
            return false;
        };
        self.keys[port][channel] &= !bit;
        true
    }

    pub fn is_on(&self, route: Route, note: u8) -> bool {
        slot(route, note).is_some_and(|(port, channel, bit)| self.keys[port][channel] & bit != 0)
    }

    /// No note is sounding. Used channels do not count: see [`ActiveNotes::flush`].
    pub fn is_empty(&self) -> bool {
        self.keys.iter().flatten().all(|&mask| mask == 0)
    }

    /// Number of sounding notes.
    pub fn len(&self) -> usize {
        self.keys
            .iter()
            .flatten()
            .map(|mask| mask.count_ones() as usize)
            .sum()
    }

    /// The sounding notes in (port, channel, key) order.
    pub fn iter(&self) -> impl Iterator<Item = (Route, u8)> + '_ {
        (0..MAX_PORTS).flat_map(move |port| {
            (0..CHANNELS).flat_map(move |channel| {
                let route = Route::new(port, channel as u8);
                Bits(self.keys[port][channel]).map(move |key| (route, key))
            })
        })
    }

    /// Forgets every note and every used channel without producing events.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Updates the set from an engine action: NOTE ON / NOTE OFF set and clear a key;
    /// `AllNotesOff` and `ChannelNotesOff` empty their scope (the caller is expected to have
    /// silenced the receivers, see [`ActiveNotes::apply`]); real-time bytes are ignored.
    pub fn track(&mut self, action: &Action) {
        self.apply(action, |_| {});
    }

    /// Like [`ActiveNotes::track`], but `AllNotesOff { port }` and `ChannelNotesOff { route }`
    /// are flushed through `emit` (NOTE OFF of the sounding notes of that scope, then CC 123 on
    /// its used channels), exactly as [`ActiveNotes::flush_port`] / [`ActiveNotes::flush_route`]
    /// do. NOTE ON / NOTE OFF actions only update the set: the caller sends them itself.
    pub fn apply(&mut self, action: &Action, emit: impl FnMut(FlushEvent)) {
        match *action {
            Action::NoteOn { route, note, .. } => {
                self.note_on(route, note);
            }
            Action::NoteOff { route, note } => {
                self.note_off(route, note);
            }
            Action::ChannelNotesOff { route } => self.flush_route(route, emit),
            Action::AllNotesOff { port: Some(port) } => self.flush_port(port, emit),
            Action::AllNotesOff { port: None } => self.flush(emit),
            Action::Realtime { .. } => {}
        }
    }

    /// Silences everything: for each port, channel by channel, NOTE OFF of every sounding note
    /// and then CC 123 on every channel that got a NOTE ON since the last flush (a used channel
    /// gets the CC even when all its notes already ended, so a receiver that missed a NOTE OFF
    /// is still reset; a channel never used gets nothing). The set and the used channels are
    /// empty afterwards.
    pub fn flush(&mut self, mut emit: impl FnMut(FlushEvent)) {
        for port in 0..MAX_PORTS {
            self.flush_port(port, &mut emit);
        }
    }

    /// [`ActiveNotes::flush`] restricted to one port.
    pub fn flush_port(&mut self, port: PortId, mut emit: impl FnMut(FlushEvent)) {
        if port >= MAX_PORTS {
            return;
        }
        for channel in 0..CHANNELS {
            self.flush_route(Route::new(port, channel as u8), &mut emit);
        }
    }

    /// [`ActiveNotes::flush`] restricted to one (port, channel).
    pub fn flush_route(&mut self, route: Route, mut emit: impl FnMut(FlushEvent)) {
        let channel = usize::from(route.channel);
        if route.port >= MAX_PORTS || channel >= CHANNELS {
            return;
        }
        let sounding = std::mem::take(&mut self.keys[route.port][channel]);
        for note in Bits(sounding) {
            emit(FlushEvent::NoteOff { route, note });
        }
        let channel_bit = 1u16 << channel;
        if self.used[route.port] & channel_bit != 0 {
            self.used[route.port] &= !channel_bit;
            emit(FlushEvent::AllNotesOff { route });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R0: Route = Route::new(0, 0);
    const R1: Route = Route::new(1, 3);

    fn flushed(set: &mut ActiveNotes) -> Vec<FlushEvent> {
        let mut out = Vec::new();
        set.flush(|e| out.push(e));
        out
    }

    #[test]
    fn active_set_tracks_notes_per_route() {
        let mut set = ActiveNotes::new();
        assert!(set.is_empty());
        assert!(set.note_on(R0, 60) && set.note_on(R1, 60) && set.note_on(R0, 127));
        assert!(set.is_on(R0, 60) && set.is_on(R1, 60) && !set.is_on(Route::new(0, 1), 60));
        assert_eq!(set.len(), 3);
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            [(R0, 60), (R0, 127), (R1, 60)]
        );
        assert!(set.note_off(R0, 60));
        assert!(!set.is_on(R0, 60) && set.len() == 2);
        // a repeated NOTE ON is one sounding note
        set.note_on(R1, 60);
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn active_set_ignores_out_of_range() {
        let mut set = ActiveNotes::new();
        assert!(!set.note_on(Route::new(MAX_PORTS, 0), 60));
        assert!(!set.note_on(Route::new(0, 16), 60));
        assert!(!set.note_on(R0, 128));
        assert!(!set.note_off(R0, 200));
        assert!(!set.is_on(Route::new(0, 16), 0));
        assert!(set.is_empty());
        assert!(flushed(&mut set).is_empty());
    }

    #[test]
    fn active_flush_emits_note_offs_then_cc_per_used_channel() {
        let mut set = ActiveNotes::new();
        set.note_on(R1, 64);
        set.note_on(R0, 67);
        set.note_on(R0, 60);
        let ended = Route::new(2, 5);
        set.note_on(ended, 50);
        set.note_off(ended, 50);
        assert_eq!(
            flushed(&mut set),
            [
                FlushEvent::NoteOff {
                    route: R0,
                    note: 60
                },
                FlushEvent::NoteOff {
                    route: R0,
                    note: 67
                },
                FlushEvent::AllNotesOff { route: R0 },
                FlushEvent::NoteOff {
                    route: R1,
                    note: 64
                },
                FlushEvent::AllNotesOff { route: R1 },
                FlushEvent::AllNotesOff { route: ended },
            ]
        );
        assert!(set.is_empty());
        assert!(
            flushed(&mut set).is_empty(),
            "the used channels are reset too"
        );
    }

    #[test]
    fn active_apply_flushes_the_scope_of_silencing_actions() {
        let mut set = ActiveNotes::new();
        for route in [R0, R1] {
            set.note_on(route, 60);
        }
        let mut out = Vec::new();
        set.apply(&Action::ChannelNotesOff { route: R0 }, |e| out.push(e));
        assert_eq!(
            out,
            [
                FlushEvent::NoteOff {
                    route: R0,
                    note: 60
                },
                FlushEvent::AllNotesOff { route: R0 }
            ]
        );
        assert!(set.is_on(R1, 60));
        out.clear();
        set.apply(&Action::AllNotesOff { port: Some(1) }, |e| out.push(e));
        assert_eq!(out.len(), 2);
        assert!(set.is_empty());
        set.note_on(R0, 61);
        set.track(&Action::AllNotesOff { port: None });
        assert!(set.is_empty());
    }
}
