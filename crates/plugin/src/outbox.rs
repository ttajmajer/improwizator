//! Delivery of the core's MIDI events to a host buffer without losing NOTE OFFs.
//!
//! Events go to the host in the order the core produced them. When the host's output buffer is
//! full, that event and every later one of the block wait in a fixed-size queue and are sent at
//! offset 0 of the next block, ahead of the new events. Events produced outside of `process`
//! (reset, deactivate) are queued the same way. Nothing here allocates.
//!
//! When even the queue is full the event is dropped and counted; a panic (CC 123 on all sixteen
//! channels) is then sent as soon as the queue has drained, so a lost NOTE OFF cannot leave a
//! note hanging.

use crate::host::MidiEvent;
use std::sync::atomic::{AtomicU64, Ordering};

/// Events that fit the queue for the next block.
pub const CAPACITY: usize = 512;
const CHANNELS: u8 = 16;

/// What became of an event handed to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Delivered,
    /// The host buffer is full: try again in the next block.
    Full,
    /// The host has no place for it at all (no output buffer); not worth keeping.
    Refused,
}

/// Fixed queue between the core and a host output buffer; see the module documentation.
pub struct Outbox {
    queue: [MidiEvent; CAPACITY],
    len: usize,
    /// The host refused an event in this block: queue the rest of it.
    blocked: bool,
    panic: bool,
    dropped: AtomicU64,
}

impl Default for Outbox {
    fn default() -> Self {
        Self {
            queue: [MidiEvent {
                offset: 0,
                bytes: [0; 3],
            }; CAPACITY],
            len: 0,
            blocked: false,
            panic: false,
            dropped: AtomicU64::new(0),
        }
    }
}

impl Outbox {
    /// Events lost so far because the queue was full or the host had no output buffer.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Events waiting for the next block.
    pub fn pending(&self) -> usize {
        self.len
    }

    /// Keeps `e` for the start of the next block.
    pub fn queue(&mut self, e: MidiEvent) {
        if self.len < CAPACITY {
            self.queue[self.len] = MidiEvent { offset: 0, ..e };
            self.len += 1;
        } else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            self.panic = true;
        }
    }

    /// Start of a block: sends what waited from the previous one (and a pending panic).
    pub fn begin_block(&mut self, send: &mut impl FnMut(MidiEvent) -> Sent) {
        self.blocked = false;
        let mut done = 0;
        while done < self.len {
            match send(self.queue[done]) {
                Sent::Delivered => done += 1,
                Sent::Refused => {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                    done += 1;
                }
                Sent::Full => {
                    self.blocked = true;
                    break;
                }
            }
        }
        self.queue.copy_within(done..self.len, 0);
        self.len -= done;
        if self.panic && !self.blocked && self.len == 0 {
            self.panic = false;
            for channel in 0..CHANNELS {
                self.deliver(
                    MidiEvent {
                        offset: 0,
                        bytes: [0xB0 | channel, 123, 0],
                    },
                    send,
                );
            }
        }
    }

    /// Sends `e` now, or queues it when the host buffer is full or earlier events still wait.
    pub fn deliver(&mut self, e: MidiEvent, send: &mut impl FnMut(MidiEvent) -> Sent) {
        if self.blocked || self.len > 0 {
            self.queue(e);
            return;
        }
        match send(e) {
            Sent::Delivered => {}
            Sent::Refused => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Sent::Full => {
                self.blocked = true;
                self.queue(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(offset: u32, note: u8) -> MidiEvent {
        MidiEvent {
            offset,
            bytes: [0x80, note, 0],
        }
    }

    #[test]
    fn full_host_buffer_defers_events_in_order() {
        let mut out = Outbox::default();
        let mut sent = Vec::new();
        let mut room = 2;
        let mut send = |e: MidiEvent| {
            if room == 0 {
                return Sent::Full;
            }
            room -= 1;
            sent.push(e);
            Sent::Delivered
        };
        out.begin_block(&mut send);
        for n in 0..5 {
            out.deliver(ev(10 + u32::from(n), n), &mut send);
        }
        assert_eq!(out.pending(), 3);
        let mut next = Vec::new();
        out.begin_block(&mut |e| {
            next.push(e);
            Sent::Delivered
        });
        assert_eq!(sent, [ev(10, 0), ev(11, 1)]);
        assert_eq!(next, [ev(0, 2), ev(0, 3), ev(0, 4)]);
        assert_eq!(out.pending(), 0);
        assert_eq!(out.dropped(), 0);
    }

    #[test]
    fn overflow_is_counted_and_followed_by_a_panic() {
        let mut out = Outbox::default();
        for n in 0..CAPACITY + 3 {
            out.queue(ev(0, (n % 128) as u8));
        }
        assert_eq!(out.dropped(), 3);
        let mut sent = Vec::new();
        out.begin_block(&mut |e| {
            sent.push(e);
            Sent::Delivered
        });
        assert_eq!(sent.len(), CAPACITY + 16);
        assert!(sent[CAPACITY..]
            .iter()
            .all(|e| e.bytes[0] & 0xF0 == 0xB0 && e.bytes[1] == 123));
    }
}
