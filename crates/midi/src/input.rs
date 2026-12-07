//! MIDI input for MIDI learn: raw channel CC / Note messages are forwarded over a channel.
//!
//! The midir callback does no interpretation: it keeps only 3-byte channel CC (`0xBn`) and
//! Note On/Off (`0x8n`/`0x9n`) messages, sends them without blocking and lets the receiver
//! (the UI thread) decide what they mean.

use std::any::Any;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use midir::os::unix::VirtualInput;
use midir::{Ignore, MidiInput};

use crate::{is_own_port, MidiError};

/// Client name of the app's virtual input; its port is [`INPUT_PORT_NAME`].
pub const INPUT_CLIENT: &str = "improwizator-in";
pub const INPUT_PORT_NAME: &str = "in";

/// One received 3-byte channel message (CC, Note On or Note Off), uninterpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawMidi {
    pub bytes: [u8; 3],
}

/// Called after a message was sent, e.g. to request a repaint of the UI.
pub type AfterSend = Box<dyn Fn() + Send>;

/// An open input; dropping it disconnects.
pub type InputConnection = Box<dyn Any>;

/// Keeps only 3-byte channel CC and Note On/Off messages.
pub fn filter_message(bytes: &[u8]) -> Option<RawMidi> {
    match *bytes {
        [status, d1, d2] if matches!(status & 0xF0, 0x80 | 0x90 | 0xB0) => Some(RawMidi {
            bytes: [status, d1, d2],
        }),
        _ => None,
    }
}

fn forward(bytes: &[u8], tx: &Sender<RawMidi>, after: &Option<AfterSend>) {
    if let Some(msg) = filter_message(bytes) {
        if tx.send(msg).is_ok() {
            if let Some(hook) = after {
                hook();
            }
        }
    }
}

/// Whether `name` (as listed by the system) is one of the app's own ports.
pub fn is_own_input(name: &str) -> bool {
    name.strip_prefix(INPUT_CLIENT)
        .is_some_and(|rest| rest.starts_with(':'))
        || is_own_port(name)
}

/// Opens inputs; the real one uses midir, tests use [`MockMidiIn`].
pub trait MidiInBackend {
    /// Names of the system input ports (the app's own excluded).
    fn list_inputs(&mut self) -> Result<Vec<String>, MidiError>;
    /// Creates the virtual input port `<name>:in` (the app uses [`INPUT_CLIENT`]).
    fn open_virtual(
        &mut self,
        name: &str,
        tx: Sender<RawMidi>,
        after: Option<AfterSend>,
    ) -> Result<InputConnection, MidiError>;
    /// Connects to the port listed as `port_name`.
    fn connect(
        &mut self,
        port_name: &str,
        tx: Sender<RawMidi>,
        after: Option<AfterSend>,
    ) -> Result<InputConnection, MidiError>;
}

/// The system MIDI input backend (ALSA sequencer on Linux) through midir.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemInputs;

fn new_input(client: &str) -> Result<MidiInput, MidiError> {
    let mut input = MidiInput::new(client).map_err(|e| MidiError(e.to_string()))?;
    input.ignore(Ignore::None);
    Ok(input)
}

impl MidiInBackend for SystemInputs {
    fn list_inputs(&mut self) -> Result<Vec<String>, MidiError> {
        let input = new_input("improwizator-in-scan")?;
        Ok(input
            .ports()
            .iter()
            .filter_map(|p| input.port_name(p).ok())
            .filter(|name| !is_own_input(name))
            .collect())
    }

    fn open_virtual(
        &mut self,
        name: &str,
        tx: Sender<RawMidi>,
        after: Option<AfterSend>,
    ) -> Result<InputConnection, MidiError> {
        let conn = new_input(name)?
            .create_virtual(
                INPUT_PORT_NAME,
                move |_, bytes, _| forward(bytes, &tx, &after),
                (),
            )
            .map_err(|e| MidiError(e.to_string()))?;
        Ok(Box::new(conn))
    }

    fn connect(
        &mut self,
        port_name: &str,
        tx: Sender<RawMidi>,
        after: Option<AfterSend>,
    ) -> Result<InputConnection, MidiError> {
        let input = new_input(INPUT_CLIENT)?;
        let port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| n == port_name))
            .ok_or_else(|| MidiError(format!("no MIDI input port {port_name}")))?;
        let conn = input
            .connect(
                &port,
                "improwizator-in-conn",
                move |_, bytes, _| forward(bytes, &tx, &after),
                (),
            )
            .map_err(|e| MidiError(e.to_string()))?;
        Ok(Box::new(conn))
    }
}

type Slots = Arc<Mutex<Vec<(u64, Sender<RawMidi>, Option<AfterSend>)>>>;

/// Test double: lists configured ports and lets a test inject raw bytes into every open input.
/// Clones share state.
#[derive(Clone, Default)]
pub struct MockMidiIn {
    ports: Arc<Mutex<Vec<String>>>,
    slots: Slots,
    next_id: Arc<Mutex<u64>>,
}

struct MockConnection {
    id: u64,
    slots: Slots,
}

impl Drop for MockConnection {
    fn drop(&mut self) {
        self.slots.lock().unwrap().retain(|(id, ..)| *id != self.id);
    }
}

impl MockMidiIn {
    pub fn new(ports: &[&str]) -> Self {
        let m = Self::default();
        m.set_ports(ports);
        m
    }

    /// Replaces the listed ports.
    pub fn set_ports(&self, ports: &[&str]) {
        *self.ports.lock().unwrap() = ports.iter().map(|s| s.to_string()).collect();
    }

    /// Delivers `bytes` to every open input, filtered as the real callback does.
    pub fn inject(&self, bytes: &[u8]) {
        for (_, tx, after) in self.slots.lock().unwrap().iter() {
            forward(bytes, tx, after);
        }
    }

    /// Number of inputs currently open.
    pub fn open_count(&self) -> usize {
        self.slots.lock().unwrap().len()
    }

    fn open(&self, tx: Sender<RawMidi>, after: Option<AfterSend>) -> InputConnection {
        let mut next = self.next_id.lock().unwrap();
        *next += 1;
        let id = *next;
        self.slots.lock().unwrap().push((id, tx, after));
        Box::new(MockConnection {
            id,
            slots: self.slots.clone(),
        })
    }
}

impl MidiInBackend for MockMidiIn {
    fn list_inputs(&mut self) -> Result<Vec<String>, MidiError> {
        Ok(self
            .ports
            .lock()
            .unwrap()
            .iter()
            .filter(|n| !is_own_input(n))
            .cloned()
            .collect())
    }

    fn open_virtual(
        &mut self,
        _name: &str,
        tx: Sender<RawMidi>,
        after: Option<AfterSend>,
    ) -> Result<InputConnection, MidiError> {
        Ok(self.open(tx, after))
    }

    fn connect(
        &mut self,
        port_name: &str,
        tx: Sender<RawMidi>,
        after: Option<AfterSend>,
    ) -> Result<InputConnection, MidiError> {
        if !self.ports.lock().unwrap().iter().any(|p| p == port_name) {
            return Err(MidiError(format!("no MIDI input port {port_name}")));
        }
        Ok(self.open(tx, after))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn cc_note_on_and_note_off_pass_the_filter() {
        for msg in [[0xB0, 7, 100], [0x93, 60, 100], [0x8F, 60, 0], [0xBF, 1, 2]] {
            assert_eq!(filter_message(&msg), Some(RawMidi { bytes: msg }));
        }
    }

    #[test]
    fn other_messages_are_rejected() {
        let rejected: [&[u8]; 9] = [
            &[0xF0, 1, 2, 0xF7],
            &[0xF8],
            &[0xE0, 0, 64],
            &[0xC0, 5],
            &[0xA0, 60, 10],
            &[0xB0, 7],
            &[0x90],
            &[],
            &[0xB0, 7, 1, 2],
        ];
        for msg in rejected {
            assert_eq!(filter_message(msg), None, "{msg:?}");
        }
    }

    #[test]
    fn the_mock_lists_configured_ports_without_the_apps_own() {
        let mut m = MockMidiIn::new(&["Keys:out 20:0", "improwizator-in:in 128:0"]);
        assert_eq!(m.list_inputs().unwrap(), vec!["Keys:out 20:0".to_string()]);
        m.set_ports(&["A:1", "improwizator-pad:pad 1:0"]);
        assert_eq!(m.list_inputs().unwrap(), vec!["A:1".to_string()]);
    }

    #[test]
    fn injected_bytes_arrive_filtered_and_call_the_hook() {
        let mut m = MockMidiIn::new(&["Keys:out 20:0"]);
        let (tx, rx) = channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let _conn = m
            .connect(
                "Keys:out 20:0",
                tx,
                Some(Box::new(move || {
                    c.fetch_add(1, Ordering::SeqCst);
                })),
            )
            .unwrap();
        m.inject(&[0xB0, 74, 12]);
        m.inject(&[0xF8]);
        m.inject(&[0x90, 60, 100]);
        m.inject(&[0xE0, 0, 0]);
        let got: Vec<_> = rx.try_iter().collect();
        assert_eq!(
            got,
            vec![
                RawMidi {
                    bytes: [0xB0, 74, 12]
                },
                RawMidi {
                    bytes: [0x90, 60, 100]
                }
            ]
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn dropping_the_connection_stops_delivery_and_a_missing_port_is_an_error() {
        let mut m = MockMidiIn::new(&["Keys:out 20:0"]);
        let (tx, rx) = channel();
        assert!(m.connect("Gone:out 1:0", tx.clone(), None).is_err());
        let conn = m.open_virtual(INPUT_CLIENT, tx.clone(), None).unwrap();
        assert_eq!(m.open_count(), 1);
        drop(conn);
        assert_eq!(m.open_count(), 0);
        m.inject(&[0xB0, 1, 1]);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_closed_receiver_is_ignored() {
        let mut m = MockMidiIn::new(&[]);
        let (tx, rx) = channel();
        let _conn = m.open_virtual(INPUT_CLIENT, tx, None).unwrap();
        drop(rx);
        m.inject(&[0xB0, 1, 1]);
    }

    #[test]
    #[ignore = "needs the ALSA sequencer; also check `aconnect -l` while the app runs"]
    fn the_virtual_input_port_opens_and_is_visible_in_aconnect() {
        let mut s = SystemInputs;
        let (tx, _rx) = channel();
        let conn = s.open_virtual(INPUT_CLIENT, tx, None).unwrap();
        let out = std::process::Command::new("aconnect")
            .arg("-l")
            .output()
            .expect("aconnect");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains(INPUT_CLIENT), "{text}");
        assert!(s.list_inputs().unwrap().iter().all(|p| !is_own_input(p)));
        drop(conn);
    }
}
