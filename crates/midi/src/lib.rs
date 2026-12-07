//! MIDI output, mock, active-note tracking, injectable clock, pure scheduling engine and the
//! realtime thread that plays a progression.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex};

use midir::os::unix::VirtualOutput;
use midir::{MidiOutput, MidiOutputConnection};

#[cfg(test)]
mod engine_bridge_prop_tests;
#[cfg(test)]
mod engine_manual_prop_tests;
#[cfg(test)]
mod engine_outputs_tests;
#[cfg(test)]
mod engine_prop_tests;
mod input;
mod outputs;
mod ports;
mod scheduler;

pub use impro_engine::{
    arp_bar_events, bar_duration, bar_events, gate_ticks, pulse_time, tick_time, validate_routes,
    Accent, Action, ApplyAt, ChordBars, Clock, Cmd, Config, Engine, GridEvent, GridKind,
    MonotonicClock, PartId, PartNotes, PartSpec, PartStatus, PartsState, PortId, PortSet,
    Progression, Rate, Rhythm, Route, RouteError, State, SyncConfig, SyncState, Timed,
    VirtualClock, ACCENT_BOOST, ARP_ROUTE, BASS_ROUTE, BEATS_PER_BAR, CHANNEL, MAX_BPM,
    MAX_RATCHET, MIDI_CLOCK, MIDI_START, MIDI_STOP, MIN_BPM, PAD_ROUTE, PPQN, PULSES_PER_BAR,
    SYNC_PORT, TICKS_PER_BAR, TICKS_PER_BEAT, TICKS_PER_PULSE,
};
pub use input::{
    filter_message, is_own_input, AfterSend, InputConnection, MidiInBackend, MockMidiIn, RawMidi,
    SystemInputs, INPUT_CLIENT, INPUT_PORT_NAME,
};
pub use outputs::{
    BoxedOut, Outputs, ARP_CLIENT, ARP_PORT_NAME, BASS_CLIENT, BASS_PORT_NAME, PAD_CLIENT,
    PAD_PORT_NAME, SYNC_CLIENT, SYNC_PORT_NAME,
};
pub use ports::{
    find_port, is_own_port, system_output_ports, Opened, OutputKind, PortBackend, PortTarget,
    SystemPorts,
};
pub use scheduler::{RtStatus, Scheduler, SpawnOptions};

pub const CC_ALL_NOTES_OFF: u8 = 123;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiError(pub String);

impl fmt::Display for MidiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "midi error: {}", self.0)
    }
}

impl Error for MidiError {}

/// Raw MIDI sink. Channels are 0-15.
pub trait MidiOut {
    fn send(&mut self, msg: &[u8]) -> Result<(), MidiError>;

    fn note_on(&mut self, channel: u8, note: u8, velocity: u8) -> Result<(), MidiError> {
        self.send(&[0x90 | (channel & 0x0F), note & 0x7F, velocity & 0x7F])
    }

    fn note_off(&mut self, channel: u8, note: u8) -> Result<(), MidiError> {
        self.send(&[0x80 | (channel & 0x0F), note & 0x7F, 0])
    }

    fn cc(&mut self, channel: u8, controller: u8, value: u8) -> Result<(), MidiError> {
        self.send(&[0xB0 | (channel & 0x0F), controller & 0x7F, value & 0x7F])
    }
}

/// Virtual ALSA-seq output port via midir.
pub struct AlsaMidiOut {
    conn: MidiOutputConnection,
}

impl AlsaMidiOut {
    pub fn new_virtual(client_name: &str, port_name: &str) -> Result<Self, MidiError> {
        let out = MidiOutput::new(client_name).map_err(|e| MidiError(e.to_string()))?;
        let conn = out
            .create_virtual(port_name)
            .map_err(|e| MidiError(e.to_string()))?;
        Ok(Self { conn })
    }

    /// An output of client `client_name` connected to the existing port listed (by midir) as
    /// `target`, e.g. `Synth:Synth MIDI 1 24:0`.
    pub fn connect(client_name: &str, port_name: &str, target: &str) -> Result<Self, MidiError> {
        let out = MidiOutput::new(client_name).map_err(|e| MidiError(e.to_string()))?;
        let port = out
            .ports()
            .into_iter()
            .find(|p| out.port_name(p).is_ok_and(|n| n == target))
            .ok_or_else(|| MidiError(format!("no MIDI port {target}")))?;
        let conn = out
            .connect(&port, port_name)
            .map_err(|e| MidiError(e.to_string()))?;
        Ok(Self { conn })
    }
}

impl MidiOut for AlsaMidiOut {
    fn send(&mut self, msg: &[u8]) -> Result<(), MidiError> {
        self.conn.send(msg).map_err(|e| MidiError(e.to_string()))
    }
}

/// Test double collecting sent messages. Clones share one buffer.
#[derive(Clone, Default)]
pub struct MockMidi {
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl MockMidi {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn messages(&self) -> Vec<Vec<u8>> {
        self.sent.lock().unwrap().clone()
    }
}

impl MidiOut for MockMidi {
    fn send(&mut self, msg: &[u8]) -> Result<(), MidiError> {
        self.sent.lock().unwrap().push(msg.to_vec());
        Ok(())
    }
}

/// Tracks sounding notes so that `panic()` (also run on drop) can silence them.
///
/// Real-time bytes (Clock, Start, Stop; [`TrackedMidi::realtime`]) are not notes and are never
/// part of a panic, but the tracker remembers that a Start went out without its Stop and sends
/// the Stop on drop, so a receiver is never left running by an ending or unwinding thread.
pub struct TrackedMidi<O: MidiOut> {
    out: O,
    active: BTreeSet<(u8, u8)>,
    panic_channels: BTreeSet<u8>,
    /// A port that carries real-time bytes only (the sync port): `panic()` does nothing, so no
    /// CC 123 ever reaches a receiver that is not a sound source.
    realtime_only: bool,
    /// Start (or Continue) sent and no Stop since.
    clock_running: bool,
}

impl<O: MidiOut> TrackedMidi<O> {
    pub fn new(out: O) -> Self {
        Self {
            out,
            active: BTreeSet::new(),
            panic_channels: BTreeSet::new(),
            realtime_only: false,
            clock_running: false,
        }
    }

    /// A tracker for a port that only ever gets real-time bytes: `panic()` and `panic_channel()`
    /// send nothing (no CC 123), the Stop on drop still does.
    pub fn realtime_only(out: O) -> Self {
        let mut tracked = Self::new(out);
        tracked.realtime_only = true;
        tracked
    }

    pub fn is_realtime_only(&self) -> bool {
        self.realtime_only
    }

    pub fn clock_running(&self) -> bool {
        self.clock_running
    }

    /// Sends one real-time byte (0xF8-0xFF, single-byte message). Not tracked as a note; only
    /// Start/Continue (0xFA/0xFB) and Stop (0xFC) update [`TrackedMidi::clock_running`].
    pub fn realtime(&mut self, byte: u8) -> Result<(), MidiError> {
        if byte < 0xF8 {
            return Err(MidiError(format!("{byte:#04x} is not a real-time byte")));
        }
        match byte {
            MIDI_START | 0xFB => self.clock_running = true,
            MIDI_STOP => self.clock_running = false,
            _ => {}
        }
        self.out.send(&[byte])
    }

    /// Makes every `panic()` send CC 123 on `channel` too, even when it holds no note.
    pub fn add_panic_channel(&mut self, channel: u8) {
        self.panic_channels.insert(channel & 0x0F);
    }

    pub fn panic_channels(&self) -> Vec<u8> {
        self.panic_channels.iter().copied().collect()
    }

    pub fn note_on(&mut self, channel: u8, note: u8, velocity: u8) -> Result<(), MidiError> {
        // tracked before the send: if the output fails or panics midway, `panic()` still releases it
        self.active.insert((channel & 0x0F, note & 0x7F));
        self.out.note_on(channel, note, velocity)
    }

    pub fn note_off(&mut self, channel: u8, note: u8) -> Result<(), MidiError> {
        self.active.remove(&(channel & 0x0F, note & 0x7F));
        self.out.note_off(channel, note)
    }

    pub fn cc(&mut self, channel: u8, controller: u8, value: u8) -> Result<(), MidiError> {
        self.out.cc(channel, controller, value)
    }

    pub fn active_notes(&self) -> Vec<(u8, u8)> {
        self.active.iter().copied().collect()
    }

    /// NOTE OFF for the active notes of one `channel` and CC 123 on it; other channels are not
    /// touched. Keeps going on errors; returns the first one.
    pub fn panic_channel(&mut self, channel: u8) -> Result<(), MidiError> {
        if self.realtime_only {
            return Ok(());
        }
        let channel = channel & 0x0F;
        let mut first_err = None;
        let held: Vec<(u8, u8)> = self
            .active
            .iter()
            .copied()
            .filter(|&(ch, _)| ch == channel)
            .collect();
        for (ch, note) in held {
            self.active.remove(&(ch, note));
            if let Err(e) = self.out.note_off(ch, note) {
                first_err.get_or_insert(e);
            }
        }
        if let Err(e) = self.out.cc(channel, CC_ALL_NOTES_OFF, 0) {
            first_err.get_or_insert(e);
        }
        first_err.map_or(Ok(()), Err)
    }

    /// NOTE OFF for every active note, then CC 123 on each affected channel and each
    /// channel added with `add_panic_channel` (channel 0 if there are none). Keeps going on errors; returns the first one.
    pub fn panic(&mut self) -> Result<(), MidiError> {
        if self.realtime_only {
            return Ok(());
        }
        let active = std::mem::take(&mut self.active);
        let mut first_err = None;
        let mut channels = self.panic_channels.clone();
        for (ch, note) in active {
            channels.insert(ch);
            if let Err(e) = self.out.note_off(ch, note) {
                first_err.get_or_insert(e);
            }
        }
        if channels.is_empty() {
            channels.insert(0);
        }
        for ch in channels {
            if let Err(e) = self.out.cc(ch, CC_ALL_NOTES_OFF, 0) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }
}

impl<O: MidiOut> Drop for TrackedMidi<O> {
    fn drop(&mut self) {
        let _ = self.panic();
        if self.clock_running {
            let _ = self.realtime(MIDI_STOP);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked() -> (TrackedMidi<MockMidi>, MockMidi) {
        let mock = MockMidi::new();
        (TrackedMidi::new(mock.clone()), mock)
    }

    fn count(msgs: &[Vec<u8>], status: u8) -> usize {
        msgs.iter().filter(|m| m[0] == status).count()
    }

    #[test]
    fn panic_silences_all_notes_and_sends_cc123() {
        let (mut t, mock) = tracked();
        for n in [60, 64, 67] {
            t.note_on(0, n, 100).unwrap();
        }
        t.panic().unwrap();
        let msgs = mock.messages();
        assert_eq!(count(&msgs, 0x80), 3);
        assert!(msgs.contains(&vec![0xB0, 123, 0]));
        for n in [60, 64, 67] {
            assert!(msgs.contains(&vec![0x80, n, 0]));
        }
    }

    #[test]
    fn second_panic_does_not_duplicate_notes() {
        let (mut t, mock) = tracked();
        t.note_on(0, 60, 100).unwrap();
        t.panic().unwrap();
        t.panic().unwrap();
        assert_eq!(count(&mock.messages(), 0x80), 1);
    }

    #[test]
    fn drop_sends_note_off() {
        let (mut t, mock) = tracked();
        t.note_on(2, 60, 100).unwrap();
        drop(t);
        let msgs = mock.messages();
        assert!(msgs.contains(&vec![0x82, 60, 0]));
        assert!(msgs.contains(&vec![0xB2, 123, 0]));
    }

    #[test]
    fn panic_channel_silences_only_that_channel() {
        let (mut t, mock) = tracked();
        t.note_on(0, 60, 100).unwrap();
        t.note_on(3, 62, 100).unwrap();
        t.note_on(3, 65, 100).unwrap();
        t.panic_channel(3).unwrap();
        let msgs = mock.messages();
        assert!(msgs.contains(&vec![0x83, 62, 0]) && msgs.contains(&vec![0x83, 65, 0]));
        assert!(msgs.contains(&vec![0xB3, 123, 0]));
        assert!(!msgs
            .iter()
            .any(|m| m[0] == 0x80 || m == &vec![0xB0, 123, 0]));
        assert_eq!(t.active_notes(), vec![(0, 60)]);
    }

    #[test]
    fn realtime_bytes_are_sent_raw_and_not_tracked_as_notes() {
        let (mut t, mock) = tracked();
        for byte in [MIDI_START, MIDI_CLOCK, MIDI_CLOCK] {
            t.realtime(byte).unwrap();
        }
        assert!(t.realtime(0x90).is_err());
        assert!(t.active_notes().is_empty());
        assert!(t.clock_running());
        t.realtime(MIDI_STOP).unwrap();
        assert!(!t.clock_running());
        assert_eq!(
            mock.messages(),
            vec![vec![0xFA], vec![0xF8], vec![0xF8], vec![0xFC]]
        );
    }

    #[test]
    fn panic_does_not_touch_the_clock_and_a_realtime_only_port_ignores_it() {
        let (mut t, mock) = tracked();
        t.realtime(MIDI_START).unwrap();
        t.panic().unwrap();
        assert!(t.clock_running());
        assert_eq!(mock.messages().last(), Some(&vec![0xB0, 123, 0]));

        let mock = MockMidi::new();
        let mut r = TrackedMidi::realtime_only(mock.clone());
        r.realtime(MIDI_START).unwrap();
        r.panic().unwrap();
        r.panic_channel(0).unwrap();
        assert_eq!(
            mock.messages(),
            vec![vec![0xFA]],
            "no CC 123 on the clock port"
        );
        assert!(r.is_realtime_only());
    }

    #[test]
    fn drop_stops_a_running_clock_but_not_a_stopped_one() {
        let mock = MockMidi::new();
        let mut r = TrackedMidi::realtime_only(mock.clone());
        r.realtime(MIDI_START).unwrap();
        r.realtime(MIDI_CLOCK).unwrap();
        drop(r);
        assert_eq!(mock.messages().last(), Some(&vec![0xFC]));
        assert!(mock.messages().iter().all(|m| m[0] >= 0xF8));

        let mock = MockMidi::new();
        let mut r = TrackedMidi::realtime_only(mock.clone());
        r.realtime(MIDI_START).unwrap();
        r.realtime(MIDI_STOP).unwrap();
        drop(r);
        assert_eq!(mock.messages(), vec![vec![0xFA], vec![0xFC]]);
    }

    #[test]
    fn note_off_removes_note_from_tracking() {
        let (mut t, mock) = tracked();
        t.note_on(0, 60, 100).unwrap();
        t.note_off(0, 60).unwrap();
        assert!(t.active_notes().is_empty());
        t.panic().unwrap();
        assert_eq!(count(&mock.messages(), 0x80), 1);
    }
}
