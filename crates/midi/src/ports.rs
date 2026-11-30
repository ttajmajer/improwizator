//! Where each output sends its MIDI: the app's own virtual port or an existing system port.
//!
//! Choosing a port happens off the realtime thread: the outputs are opened (or replaced) while
//! the scheduler is not running and then moved onto it as before, so nothing here touches the
//! hot path. A system port that cannot be found or connected falls back to the virtual port.

use midir::MidiOutput;

use crate::{
    AlsaMidiOut, BoxedOut, MidiError, Outputs, PortId, ARP_CLIENT, ARP_PORT_NAME, ARP_ROUTE,
    BASS_CLIENT, BASS_PORT_NAME, BASS_ROUTE, PAD_CLIENT, PAD_PORT_NAME, PAD_ROUTE, SYNC_CLIENT,
    SYNC_PORT, SYNC_PORT_NAME,
};

/// The destination of one output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PortTarget {
    /// The app's own virtual port (`improwizator-pad:pad` and so on), to be connected by hand.
    #[default]
    Virtual,
    /// An existing MIDI port, by the name the system lists it with (ALSA: `client:port 20:0`).
    System(String),
}

/// One of the app's outputs; its index is its [`PortId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputKind {
    Pad,
    Bass,
    Arp,
    /// Real-time bytes only (MIDI clock).
    Sync,
}

impl OutputKind {
    pub const ALL: [OutputKind; 4] = [Self::Pad, Self::Bass, Self::Arp, Self::Sync];

    pub fn port(self) -> PortId {
        match self {
            Self::Pad => PAD_ROUTE.port,
            Self::Bass => BASS_ROUTE.port,
            Self::Arp => ARP_ROUTE.port,
            Self::Sync => SYNC_PORT,
        }
    }

    pub fn client_name(self) -> &'static str {
        match self {
            Self::Pad => PAD_CLIENT,
            Self::Bass => BASS_CLIENT,
            Self::Arp => ARP_CLIENT,
            Self::Sync => SYNC_CLIENT,
        }
    }

    pub fn port_name(self) -> &'static str {
        match self {
            Self::Pad => PAD_PORT_NAME,
            Self::Bass => BASS_PORT_NAME,
            Self::Arp => ARP_PORT_NAME,
            Self::Sync => SYNC_PORT_NAME,
        }
    }

    /// `client:port` of the virtual port, e.g. `improwizator-pad:pad`.
    pub fn virtual_name(self) -> String {
        format!("{}:{}", self.client_name(), self.port_name())
    }
}

/// Whether `name` (as listed by the system) is one of the app's own ports.
pub fn is_own_port(name: &str) -> bool {
    OutputKind::ALL.iter().any(|k| {
        name.strip_prefix(k.client_name())
            .is_some_and(|rest| rest.starts_with(':'))
    })
}

/// `name` without a trailing ALSA address (`Synth:in 24:0` -> `Synth:in`): the numbers can
/// change when a device is plugged in again, the name does not.
fn without_address(name: &str) -> &str {
    match name.rsplit_once(' ') {
        Some((base, addr))
            if addr.split_once(':').is_some_and(|(c, p)| {
                !c.is_empty()
                    && !p.is_empty()
                    && c.bytes().all(|b| b.is_ascii_digit())
                    && p.bytes().all(|b| b.is_ascii_digit())
            }) =>
        {
            base
        }
        _ => name,
    }
}

/// The entry of `available` that `wanted` refers to: the same name, or failing that the same
/// name with a different ALSA address.
pub fn find_port<'a>(wanted: &str, available: &'a [String]) -> Option<&'a str> {
    available
        .iter()
        .find(|p| p.as_str() == wanted)
        .or_else(|| {
            let base = without_address(wanted);
            available.iter().find(|p| without_address(p) == base)
        })
        .map(String::as_str)
}

/// Opens outputs; the real one uses midir, tests use a mock.
pub trait PortBackend {
    /// Names of the system ports an output can be connected to (the app's own excluded).
    fn list(&mut self) -> Result<Vec<String>, MidiError>;
    fn open_virtual(&mut self, kind: OutputKind) -> Result<BoxedOut, MidiError>;
    /// Connects to the port listed as `name`.
    fn connect(&mut self, kind: OutputKind, name: &str) -> Result<BoxedOut, MidiError>;
}

/// The system MIDI backend (ALSA sequencer on Linux) through midir.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemPorts;

/// Client name used only to list ports.
const SCAN_CLIENT: &str = "improwizator-scan";

/// Names of the system MIDI ports an output can be connected to, the app's own excluded.
pub fn system_output_ports() -> Result<Vec<String>, MidiError> {
    SystemPorts.list()
}

impl PortBackend for SystemPorts {
    fn list(&mut self) -> Result<Vec<String>, MidiError> {
        let out = MidiOutput::new(SCAN_CLIENT).map_err(|e| MidiError(e.to_string()))?;
        Ok(out
            .ports()
            .iter()
            .filter_map(|p| out.port_name(p).ok())
            .filter(|name| !is_own_port(name))
            .collect())
    }

    fn open_virtual(&mut self, kind: OutputKind) -> Result<BoxedOut, MidiError> {
        Ok(Box::new(AlsaMidiOut::new_virtual(
            kind.client_name(),
            kind.port_name(),
        )?))
    }

    fn connect(&mut self, kind: OutputKind, name: &str) -> Result<BoxedOut, MidiError> {
        Ok(Box::new(AlsaMidiOut::connect(
            kind.client_name(),
            kind.port_name(),
            name,
        )?))
    }
}

/// What [`Outputs::open_targets`] and [`Outputs::retarget`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Opened {
    /// The target each output uses now (index = [`OutputKind::port`]); a system port is named
    /// as currently listed.
    pub targets: Vec<PortTarget>,
    /// Outputs whose system port was missing or refused the connection and that use their
    /// virtual port instead.
    pub fallbacks: Vec<OutputKind>,
}

/// Opens the output of `kind` for `target`, falling back to the virtual port when the system
/// port is not in `available` or cannot be connected. Returns the target actually used.
fn open_one<B: PortBackend>(
    backend: &mut B,
    kind: OutputKind,
    target: &PortTarget,
    available: &[String],
    fallbacks: &mut Vec<OutputKind>,
) -> Result<(BoxedOut, PortTarget), MidiError> {
    if let PortTarget::System(wanted) = target {
        if let Some(name) = find_port(wanted, available) {
            if let Ok(out) = backend.connect(kind, name) {
                return Ok((out, PortTarget::System(name.to_string())));
            }
        }
        fallbacks.push(kind);
    }
    Ok((backend.open_virtual(kind)?, PortTarget::Virtual))
}

/// The system port list, needed only when some target names a system port.
fn available_for<B: PortBackend>(
    backend: &mut B,
    targets: &[PortTarget],
) -> Result<Vec<String>, MidiError> {
    if targets.iter().any(|t| matches!(t, PortTarget::System(_))) {
        backend.list()
    } else {
        Ok(Vec::new())
    }
}

impl Outputs {
    /// One output per entry of `targets`, in [`OutputKind::ALL`] order: Pad, Bass, Arp and,
    /// with a fourth entry, the clock port (real-time bytes only). The default routes are
    /// registered as in [`Outputs::pad_bass_arp`]. A system port that is missing or refuses
    /// the connection falls back to the virtual port (reported in [`Opened::fallbacks`]).
    pub fn open_targets<B: PortBackend>(
        backend: &mut B,
        targets: &[PortTarget],
    ) -> Result<(Self, Opened), MidiError> {
        if targets.is_empty() || targets.len() > OutputKind::ALL.len() {
            return Err(MidiError(format!("cannot open {} outputs", targets.len())));
        }
        let available = available_for(backend, targets)?;
        let mut outputs = Self::new();
        let mut opened = Opened::default();
        for (kind, target) in OutputKind::ALL.into_iter().zip(targets) {
            let (out, used) = open_one(backend, kind, target, &available, &mut opened.fallbacks)?;
            let port = outputs.push_boxed(out, kind == OutputKind::Sync);
            debug_assert_eq!(port, kind.port());
            opened.targets.push(used);
        }
        let routes = [PAD_ROUTE, BASS_ROUTE, ARP_ROUTE];
        let parts = targets.len().min(routes.len());
        outputs
            .set_routes(&routes[..parts])
            .expect("default routes are valid");
        Ok((outputs, opened))
    }

    /// Reopens only the outputs whose target in `wanted` differs from `current` (what they use
    /// now); the others, and every connection made to their ports, stay untouched. Call it
    /// while the outputs are not playing (a replaced output is silenced as it is dropped).
    pub fn retarget<B: PortBackend>(
        &mut self,
        backend: &mut B,
        current: &[PortTarget],
        wanted: &[PortTarget],
    ) -> Result<Opened, MidiError> {
        if current.len() != self.len() || wanted.len() != self.len() {
            return Err(MidiError("one target per output expected".into()));
        }
        let changed: Vec<bool> = current.iter().zip(wanted).map(|(c, w)| c != w).collect();
        let to_open: Vec<PortTarget> = wanted
            .iter()
            .zip(&changed)
            .filter(|(_, &c)| c)
            .map(|(w, _)| w.clone())
            .collect();
        let available = available_for(backend, &to_open)?;
        let mut opened = Opened {
            targets: current.to_vec(),
            fallbacks: Vec::new(),
        };
        for (kind, target) in OutputKind::ALL.into_iter().zip(wanted) {
            let port = kind.port();
            if !changed[port] {
                continue;
            }
            let missing = match target {
                PortTarget::System(w) => find_port(w, &available).is_none(),
                PortTarget::Virtual => false,
            };
            if missing && current[port] == PortTarget::Virtual {
                // the virtual port it would fall back to is already open: keep it (and its links)
                opened.fallbacks.push(kind);
                continue;
            }
            let (out, used) = open_one(backend, kind, target, &available, &mut opened.fallbacks)?;
            self.replace(port, out)?;
            opened.targets[port] = used;
        }
        Ok(opened)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{MockMidi, CC_ALL_NOTES_OFF, MIDI_CLOCK};

    /// Records which output went where; every opened port is a shared [`MockMidi`].
    #[derive(Default)]
    struct MockBackend {
        listed: Vec<String>,
        /// Ports that are listed but refuse the connection.
        refusing: BTreeSet<String>,
        opened: Vec<(OutputKind, PortTarget, MockMidi)>,
        lists: usize,
    }

    impl MockBackend {
        fn with(listed: &[&str]) -> Self {
            Self {
                listed: listed.iter().map(|s| s.to_string()).collect(),
                ..Self::default()
            }
        }

        fn mock(&mut self, kind: OutputKind, target: PortTarget) -> BoxedOut {
            let m = MockMidi::new();
            self.opened.push((kind, target, m.clone()));
            Box::new(m)
        }

        fn last_mock(&self, kind: OutputKind) -> MockMidi {
            self.opened
                .iter()
                .rev()
                .find(|(k, _, _)| *k == kind)
                .map(|(_, _, m)| m.clone())
                .unwrap()
        }
    }

    impl PortBackend for MockBackend {
        fn list(&mut self) -> Result<Vec<String>, MidiError> {
            self.lists += 1;
            Ok(self.listed.clone())
        }

        fn open_virtual(&mut self, kind: OutputKind) -> Result<BoxedOut, MidiError> {
            Ok(self.mock(kind, PortTarget::Virtual))
        }

        fn connect(&mut self, kind: OutputKind, name: &str) -> Result<BoxedOut, MidiError> {
            if self.refusing.contains(name) || !self.listed.iter().any(|p| p == name) {
                return Err(MidiError(format!("cannot connect {name}")));
            }
            Ok(self.mock(kind, PortTarget::System(name.into())))
        }
    }

    fn sys(name: &str) -> PortTarget {
        PortTarget::System(name.into())
    }

    const V: PortTarget = PortTarget::Virtual;

    #[test]
    fn own_ports_are_recognised_by_client_name() {
        assert!(is_own_port("improwizator-pad:pad 128:0"));
        assert!(is_own_port("improwizator-sync:sync"));
        assert!(!is_own_port("improwizator-padding:x 20:0"));
        assert!(!is_own_port("Midi Through:Midi Through Port-0 14:0"));
    }

    #[test]
    fn a_port_is_found_by_name_even_when_its_address_changed() {
        let available = vec!["Synth:in 24:0".to_string(), "Other:in 25:0".to_string()];
        assert_eq!(
            find_port("Synth:in 24:0", &available),
            Some("Synth:in 24:0")
        );
        assert_eq!(
            find_port("Synth:in 30:0", &available),
            Some("Synth:in 24:0")
        );
        assert_eq!(find_port("Synth:in", &available), Some("Synth:in 24:0"));
        assert_eq!(find_port("Gone:in 24:0", &available), None);
        assert_eq!(without_address("Name with space"), "Name with space");
        assert_eq!(without_address("A:b 1:"), "A:b 1:");
    }

    #[test]
    fn all_virtual_opens_three_virtual_ports_without_listing() {
        let mut b = MockBackend::default();
        let (o, opened) = Outputs::open_targets(&mut b, &[V, V, V]).unwrap();
        assert_eq!(o.len(), 3);
        assert_eq!(opened.targets, vec![V, V, V]);
        assert!(opened.fallbacks.is_empty());
        assert_eq!(
            b.lists, 0,
            "no port scan when nothing asks for a system port"
        );
        let kinds: Vec<_> = b.opened.iter().map(|(k, t, _)| (*k, t.clone())).collect();
        assert_eq!(
            kinds,
            vec![
                (OutputKind::Pad, V),
                (OutputKind::Bass, V),
                (OutputKind::Arp, V)
            ]
        );
    }

    #[test]
    fn a_system_port_is_connected_and_a_missing_one_falls_back_to_virtual() {
        let mut b = MockBackend::with(&["Synth:in 24:0"]);
        let (o, opened) =
            Outputs::open_targets(&mut b, &[sys("Synth:in 24:0"), sys("Gone:in 30:0"), V]).unwrap();
        assert_eq!(o.len(), 3);
        assert_eq!(opened.targets, vec![sys("Synth:in 24:0"), V, V]);
        assert_eq!(opened.fallbacks, vec![OutputKind::Bass]);
    }

    #[test]
    fn a_refused_connection_falls_back_to_virtual() {
        let mut b = MockBackend::with(&["Busy:in 20:0"]);
        b.refusing.insert("Busy:in 20:0".into());
        let (_, opened) = Outputs::open_targets(&mut b, &[V, V, sys("Busy:in 20:0")]).unwrap();
        assert_eq!(opened.targets, vec![V, V, V]);
        assert_eq!(opened.fallbacks, vec![OutputKind::Arp]);
    }

    #[test]
    fn a_renumbered_port_is_connected_under_its_current_name() {
        let mut b = MockBackend::with(&["Synth:in 28:0"]);
        let (_, opened) = Outputs::open_targets(&mut b, &[sys("Synth:in 24:0"), V, V]).unwrap();
        assert_eq!(opened.targets[0], sys("Synth:in 28:0"));
        assert!(opened.fallbacks.is_empty());
    }

    #[test]
    fn a_fourth_target_is_the_realtime_only_clock_port() {
        let mut b = MockBackend::with(&["Drum:in 20:0"]);
        let (mut o, opened) =
            Outputs::open_targets(&mut b, &[V, V, V, sys("Drum:in 20:0")]).unwrap();
        assert_eq!(o.len(), 4);
        assert_eq!(opened.targets[3], sys("Drum:in 20:0"));
        let clock = b.last_mock(OutputKind::Sync);
        o.realtime(crate::PortSet::single(SYNC_PORT), MIDI_CLOCK)
            .unwrap();
        o.panic_all().unwrap();
        drop(o);
        assert_eq!(clock.messages(), vec![vec![MIDI_CLOCK]], "no CC 123 there");
    }

    #[test]
    fn opened_outputs_have_the_default_routes_and_silence_them_on_drop() {
        let mut b = MockBackend::with(&["Synth:in 24:0"]);
        let (mut o, _) = Outputs::open_targets(&mut b, &[V, sys("Synth:in 24:0"), V]).unwrap();
        o.note_on(BASS_ROUTE, 40, 100).unwrap();
        let bass = b.last_mock(OutputKind::Bass);
        drop(o);
        let msgs = bass.messages();
        assert!(msgs.contains(&vec![0x80 | BASS_ROUTE.channel, 40, 0]));
        assert!(msgs.contains(&vec![0xB0 | BASS_ROUTE.channel, CC_ALL_NOTES_OFF, 0]));
    }

    #[test]
    fn retarget_replaces_only_the_changed_outputs() {
        let mut b = MockBackend::with(&["Synth:in 24:0"]);
        let (mut o, opened) = Outputs::open_targets(&mut b, &[V, V, V]).unwrap();
        let pad = b.last_mock(OutputKind::Pad);
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        let before = b.opened.len();

        let wanted = [V, sys("Synth:in 24:0"), V];
        let again = o.retarget(&mut b, &opened.targets, &wanted).unwrap();
        assert_eq!(again.targets, wanted.to_vec());
        assert!(again.fallbacks.is_empty());
        assert_eq!(b.opened.len(), before + 1, "only Bass was reopened");
        assert_eq!(b.opened.last().unwrap().0, OutputKind::Bass);

        o.note_on(BASS_ROUTE, 40, 100).unwrap();
        assert!(b.last_mock(OutputKind::Bass).messages().contains(&vec![
            0x90 | BASS_ROUTE.channel,
            40,
            100
        ]));
        assert_eq!(
            o.active_notes(PAD_ROUTE.port),
            vec![(PAD_ROUTE.channel, 60)]
        );
        assert_eq!(pad.messages().len(), 1, "Pad kept its port and its note");
    }

    #[test]
    fn retarget_back_to_a_missing_port_falls_back_and_keeps_the_routes() {
        let mut b = MockBackend::with(&["Synth:in 24:0"]);
        let (mut o, opened) = Outputs::open_targets(&mut b, &[V, V, sys("Synth:in 24:0")]).unwrap();
        b.listed.clear();
        let again = o
            .retarget(&mut b, &opened.targets, &[V, V, sys("Other:in 9:0")])
            .unwrap();
        assert_eq!(again.targets, vec![V, V, V]);
        assert_eq!(again.fallbacks, vec![OutputKind::Arp]);
        o.panic_all().unwrap();
        assert!(b.last_mock(OutputKind::Arp).messages().contains(&vec![
            0xB0 | ARP_ROUTE.channel,
            CC_ALL_NOTES_OFF,
            0
        ]));
    }

    #[test]
    fn retarget_to_a_missing_port_keeps_an_open_virtual_port() {
        let mut b = MockBackend::default();
        let (mut o, opened) = Outputs::open_targets(&mut b, &[V, V, V]).unwrap();
        let opens = b.opened.len();
        let again = o
            .retarget(&mut b, &opened.targets, &[sys("Gone:in 1:0"), V, V])
            .unwrap();
        assert_eq!(again.targets, vec![V, V, V]);
        assert_eq!(again.fallbacks, vec![OutputKind::Pad]);
        assert_eq!(
            b.opened.len(),
            opens,
            "the virtual Pad port was not recreated"
        );
    }

    #[test]
    fn retarget_with_nothing_changed_opens_and_lists_nothing() {
        let mut b = MockBackend::with(&["Synth:in 24:0"]);
        let targets = [sys("Synth:in 24:0"), V, V];
        let (mut o, opened) = Outputs::open_targets(&mut b, &targets).unwrap();
        let (opens, lists) = (b.opened.len(), b.lists);
        let again = o.retarget(&mut b, &opened.targets, &targets).unwrap();
        assert_eq!(again.targets, opened.targets);
        assert_eq!((b.opened.len(), b.lists), (opens, lists));
    }

    #[test]
    fn wrong_target_counts_are_errors() {
        let mut b = MockBackend::default();
        assert!(Outputs::open_targets(&mut b, &[]).is_err());
        assert!(Outputs::open_targets(&mut b, &[V, V, V, V, V]).is_err());
        let (mut o, opened) = Outputs::open_targets(&mut b, &[V, V, V]).unwrap();
        assert!(o.retarget(&mut b, &opened.targets, &[V, V]).is_err());
    }

    #[test]
    #[ignore = "needs ALSA sequencer and a system port (e.g. Midi Through)"]
    fn system_ports_connect_to_a_listed_port_and_fall_back_for_a_missing_one() {
        let listed = system_output_ports().expect("ALSA sequencer available");
        assert!(listed.iter().all(|p| !is_own_port(p)));
        let first = listed.first().expect("at least one system port").clone();
        let (mut o, opened) = Outputs::open_targets(
            &mut SystemPorts,
            &[sys(&first), sys("No such port:none 250:0"), V],
        )
        .unwrap();
        assert_eq!(opened.targets, vec![sys(&first), V, V]);
        assert_eq!(opened.fallbacks, vec![OutputKind::Bass]);
        o.note_on(PAD_ROUTE, 60, 1).unwrap();
        o.note_off(PAD_ROUTE, 60).unwrap();
        let after = system_output_ports().unwrap();
        assert!(after.iter().all(|p| !is_own_port(p)));
    }

    #[test]
    fn virtual_names_match_the_documented_ports() {
        let names: Vec<_> = OutputKind::ALL.iter().map(|k| k.virtual_name()).collect();
        assert_eq!(
            names,
            [
                "improwizator-pad:pad",
                "improwizator-bass:bass",
                "improwizator-arp:arp",
                "improwizator-sync:sync"
            ]
        );
        for (i, k) in OutputKind::ALL.iter().enumerate() {
            assert_eq!(k.port(), i);
        }
    }
}
