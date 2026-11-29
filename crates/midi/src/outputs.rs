//! Several MIDI outputs ("ports") owned together, and the routes (port, channel) that address them.
//!
//! Every port has its own [`TrackedMidi`], so a panic of one port never touches the notes of
//! another and an error on one port never keeps the rest from being silenced. The whole set is
//! moved onto the realtime thread, which stays the only owner of all ports.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

use crate::sync::SYNC_PORT;
use crate::{AlsaMidiOut, MidiError, MidiOut, PortSet, TrackedMidi};

/// Index of an output inside [`Outputs`] (order of [`Outputs::push`]).
pub type PortId = usize;

pub const PAD_CLIENT: &str = "improwizator-pad";
pub const PAD_PORT_NAME: &str = "pad";
pub const BASS_CLIENT: &str = "improwizator-bass";
pub const BASS_PORT_NAME: &str = "bass";
pub const ARP_CLIENT: &str = "improwizator-arp";
pub const ARP_PORT_NAME: &str = "arp";
pub const SYNC_CLIENT: &str = "improwizator-sync";
pub const SYNC_PORT_NAME: &str = "sync";

/// Default route of the Pad part: first port, channel 1 (0 on the wire).
pub const PAD_ROUTE: Route = Route {
    port: 0,
    channel: 0,
};
/// Default route of the Bass part: second port, channel 2 (1 on the wire).
pub const BASS_ROUTE: Route = Route {
    port: 1,
    channel: 1,
};

/// Default route of the Arp part: third port, channel 3 (2 on the wire).
pub const ARP_ROUTE: Route = Route {
    port: 2,
    channel: 2,
};

/// Where a part sends its notes: output `port`, MIDI `channel` 0-15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Route {
    pub port: PortId,
    pub channel: u8,
}

impl Route {
    pub const fn new(port: PortId, channel: u8) -> Self {
        Self { port, channel }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteError {
    /// No route given where at least one is needed.
    Empty,
    /// Channel outside 0-15.
    ChannelOutOfRange(Route),
    /// Port index not present in the outputs.
    UnknownPort(Route),
    /// Two parts use the same (port, channel).
    Duplicate(Route),
    /// The port carries the clock only (see [`Outputs::push_realtime_only`]): no notes there.
    ClockPort(Route),
}

impl fmt::Display for RouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "route error: no routes"),
            Self::ChannelOutOfRange(r) => {
                write!(f, "route error: channel {} out of range 0-15", r.channel)
            }
            Self::UnknownPort(r) => write!(f, "route error: no output port {}", r.port),
            Self::Duplicate(r) => write!(
                f,
                "route error: port {} channel {} used twice",
                r.port, r.channel
            ),
            Self::ClockPort(r) => {
                write!(f, "route error: port {} carries the clock only", r.port)
            }
        }
    }
}

impl Error for RouteError {}

/// Checks one route per part: non-empty, channels 0-15, ports below `port_count`, all pairs distinct.
pub fn validate_routes(routes: &[Route], port_count: usize) -> Result<(), RouteError> {
    if routes.is_empty() {
        return Err(RouteError::Empty);
    }
    let mut seen = BTreeSet::new();
    for &route in routes {
        if route.channel > 15 {
            return Err(RouteError::ChannelOutOfRange(route));
        }
        if route.port >= port_count {
            return Err(RouteError::UnknownPort(route));
        }
        if !seen.insert(route) {
            return Err(RouteError::Duplicate(route));
        }
    }
    Ok(())
}

impl<T: MidiOut + ?Sized> MidiOut for Box<T> {
    fn send(&mut self, msg: &[u8]) -> Result<(), MidiError> {
        (**self).send(msg)
    }
}

type BoxedOut = Box<dyn MidiOut + Send>;

/// A set of MIDI outputs. Dropping it silences every port (each `TrackedMidi` panics on drop).
#[derive(Default)]
pub struct Outputs {
    ports: Vec<TrackedMidi<BoxedOut>>,
}

impl Outputs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an output and returns its [`PortId`].
    pub fn push<O: MidiOut + Send + 'static>(&mut self, out: O) -> PortId {
        self.ports.push(TrackedMidi::new(Box::new(out)));
        self.ports.len() - 1
    }

    /// Adds an output for real-time bytes only (the clock) and returns its [`PortId`]. A panic
    /// never sends anything to it (no CC 123) and no part can be routed to it; it still gets
    /// the Stop on drop when a Start went out ([`TrackedMidi::realtime_only`]).
    pub fn push_realtime_only<O: MidiOut + Send + 'static>(&mut self, out: O) -> PortId {
        self.ports.push(TrackedMidi::realtime_only(Box::new(out)));
        self.ports.len() - 1
    }

    pub fn len(&self) -> usize {
        self.ports.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ports.is_empty()
    }

    /// Pad and Bass on two outputs with the default routes [`PAD_ROUTE`] and [`BASS_ROUTE`].
    pub fn pad_bass<P, B>(pad: P, bass: B) -> Self
    where
        P: MidiOut + Send + 'static,
        B: MidiOut + Send + 'static,
    {
        let mut outputs = Self::new();
        outputs.push(pad);
        outputs.push(bass);
        outputs
            .set_routes(&[PAD_ROUTE, BASS_ROUTE])
            .expect("default routes are valid");
        outputs
    }

    /// Two virtual ALSA-seq clients: `improwizator-pad:pad` and `improwizator-bass:bass`
    /// (separate clients: the same client name makes `aconnect` addressing ambiguous).
    pub fn alsa_pad_bass() -> Result<Self, MidiError> {
        let pad = AlsaMidiOut::new_virtual(PAD_CLIENT, PAD_PORT_NAME)?;
        let bass = AlsaMidiOut::new_virtual(BASS_CLIENT, BASS_PORT_NAME)?;
        Ok(Self::pad_bass(pad, bass))
    }

    /// Pad, Bass and Arp on three outputs (ports 0, 1, 2) with the default routes
    /// [`PAD_ROUTE`], [`BASS_ROUTE`] and [`ARP_ROUTE`].
    pub fn pad_bass_arp<P, B, A>(pad: P, bass: B, arp: A) -> Self
    where
        P: MidiOut + Send + 'static,
        B: MidiOut + Send + 'static,
        A: MidiOut + Send + 'static,
    {
        let mut outputs = Self::pad_bass(pad, bass);
        outputs.push(arp);
        outputs
            .set_routes(&[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE])
            .expect("default routes are valid");
        outputs
    }

    /// [`Outputs::alsa_pad_bass`] plus the third client `improwizator-arp:arp` (port 2).
    pub fn alsa_pad_bass_arp() -> Result<Self, MidiError> {
        let pad = AlsaMidiOut::new_virtual(PAD_CLIENT, PAD_PORT_NAME)?;
        let bass = AlsaMidiOut::new_virtual(BASS_CLIENT, BASS_PORT_NAME)?;
        let arp = AlsaMidiOut::new_virtual(ARP_CLIENT, ARP_PORT_NAME)?;
        Ok(Self::pad_bass_arp(pad, bass, arp))
    }

    /// Pad, Bass and Arp as in [`Outputs::pad_bass_arp`] plus the clock output as port 3
    /// ([`SYNC_PORT`], real-time bytes only).
    pub fn pad_bass_arp_sync<P, B, A, S>(pad: P, bass: B, arp: A, sync: S) -> Self
    where
        P: MidiOut + Send + 'static,
        B: MidiOut + Send + 'static,
        A: MidiOut + Send + 'static,
        S: MidiOut + Send + 'static,
    {
        let mut outputs = Self::pad_bass_arp(pad, bass, arp);
        let port = outputs.push_realtime_only(sync);
        debug_assert_eq!(port, SYNC_PORT);
        outputs
    }

    /// [`Outputs::alsa_pad_bass_arp`] plus the fourth client `improwizator-sync:sync` (port 3):
    /// the clock goes there, so it can be connected to the one device that should follow it.
    pub fn alsa_pad_bass_arp_sync() -> Result<Self, MidiError> {
        let pad = AlsaMidiOut::new_virtual(PAD_CLIENT, PAD_PORT_NAME)?;
        let bass = AlsaMidiOut::new_virtual(BASS_CLIENT, BASS_PORT_NAME)?;
        let arp = AlsaMidiOut::new_virtual(ARP_CLIENT, ARP_PORT_NAME)?;
        let sync = AlsaMidiOut::new_virtual(SYNC_CLIENT, SYNC_PORT_NAME)?;
        Ok(Self::pad_bass_arp_sync(pad, bass, arp, sync))
    }

    pub fn validate_routes(&self, routes: &[Route]) -> Result<(), RouteError> {
        validate_routes(routes, self.ports.len())?;
        match routes
            .iter()
            .find(|r| self.ports.get(r.port).is_some_and(|p| p.is_realtime_only()))
        {
            Some(&route) => Err(RouteError::ClockPort(route)),
            None => Ok(()),
        }
    }

    /// Sends one real-time byte (Clock, Start, Stop) to every port in `ports` that exists.
    /// Keeps going on errors; returns the first one (an unknown port is an error too).
    pub fn realtime(&mut self, ports: PortSet, byte: u8) -> Result<(), MidiError> {
        let mut first_err = None;
        for port in ports.iter() {
            if let Err(e) = self.port(port).and_then(|p| p.realtime(byte)) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Whether `port` exists.
    pub fn has_port(&self, port: PortId) -> bool {
        port < self.ports.len()
    }

    /// Validates `routes` and remembers their channels per port, so that every panic (also the
    /// one on drop) and the start-up silencing send CC 123 on exactly the channels in use.
    /// Nothing is registered when validation fails.
    pub fn set_routes(&mut self, routes: &[Route]) -> Result<(), RouteError> {
        self.validate_routes(routes)?;
        for route in routes {
            self.ports[route.port].add_panic_channel(route.channel);
        }
        Ok(())
    }

    pub fn note_on(&mut self, route: Route, note: u8, velocity: u8) -> Result<(), MidiError> {
        self.port(route.port)?
            .note_on(route.channel, note, velocity)
    }

    pub fn note_off(&mut self, route: Route, note: u8) -> Result<(), MidiError> {
        self.port(route.port)?.note_off(route.channel, note)
    }

    pub fn cc(&mut self, route: Route, controller: u8, value: u8) -> Result<(), MidiError> {
        self.port(route.port)?.cc(route.channel, controller, value)
    }

    /// Sounding `(channel, note)` pairs of one port (empty for an unknown port).
    pub fn active_notes(&self, port: PortId) -> Vec<(u8, u8)> {
        self.ports
            .get(port)
            .map_or_else(Vec::new, TrackedMidi::active_notes)
    }

    /// Silences one port only (NOTE OFF of its active notes, CC 123 on its channels).
    pub fn panic_port(&mut self, port: PortId) -> Result<(), MidiError> {
        self.port(port)?.panic()
    }

    /// Silences one route only: NOTE OFF of the tracked notes of its channel and CC 123 on it
    /// (a part has just left this route); the other channels of the port keep sounding.
    pub fn panic_route(&mut self, route: Route) -> Result<(), MidiError> {
        self.port(route.port)?.panic_channel(route.channel)
    }

    /// Silences every port; an error on one port does not stop the others. Returns the first error.
    pub fn panic_all(&mut self) -> Result<(), MidiError> {
        let mut first_err = None;
        for port in &mut self.ports {
            if let Err(e) = port.panic() {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// CC 123 on every registered channel of every port, without touching the tracked notes
    /// (start-up cleanup after a killed process).
    pub fn all_notes_off_cc(&mut self) {
        for port in &mut self.ports {
            for channel in port.panic_channels() {
                let _ = port.cc(channel, crate::CC_ALL_NOTES_OFF, 0);
            }
        }
    }

    fn port(&mut self, port: PortId) -> Result<&mut TrackedMidi<BoxedOut>, MidiError> {
        self.ports
            .get_mut(port)
            .ok_or_else(|| MidiError(format!("no output port {port}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MockMidi;

    fn two() -> (Outputs, MockMidi, MockMidi) {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        (Outputs::pad_bass(a.clone(), b.clone()), a, b)
    }

    fn count(msgs: &[Vec<u8>], status: u8) -> usize {
        msgs.iter().filter(|m| m[0] & 0xF0 == status).count()
    }

    struct FailingMidi;

    impl MidiOut for FailingMidi {
        fn send(&mut self, _: &[u8]) -> Result<(), MidiError> {
            Err(MidiError("port gone".into()))
        }
    }

    #[test]
    fn panic_port_touches_only_that_port() {
        let (mut o, a, b) = two();
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        o.note_on(PAD_ROUTE, 64, 100).unwrap();
        o.note_on(BASS_ROUTE, 36, 100).unwrap();
        let (before_a, before_b) = (a.messages().len(), b.messages().len());

        o.panic_port(0).unwrap();
        let msgs = a.messages();
        assert_eq!(count(&msgs[before_a..], 0x80), 2);
        assert!(msgs.contains(&vec![0x80, 60, 0]));
        assert!(msgs.contains(&vec![0x80, 64, 0]));
        assert!(msgs.contains(&vec![0xB0, 123, 0]));
        assert_eq!(b.messages().len(), before_b, "port 1 must not be touched");
        assert!(o.active_notes(0).is_empty());
        assert_eq!(o.active_notes(1), vec![(1, 36)]);
    }

    #[test]
    fn panic_route_touches_only_its_channel_and_port() {
        let (mut o, a, b) = two();
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        o.note_on(Route::new(0, 5), 62, 100).unwrap();
        o.note_on(BASS_ROUTE, 36, 100).unwrap();
        let before_b = b.messages().len();
        o.panic_route(Route::new(0, 5)).unwrap();
        assert!(a.messages().contains(&vec![0x85, 62, 0]));
        assert!(a.messages().contains(&vec![0xB5, 123, 0]));
        assert_eq!(b.messages().len(), before_b);
        assert_eq!(o.active_notes(0), vec![(0, 60)]);
        assert_eq!(o.active_notes(1), vec![(1, 36)]);
        assert!(o.panic_route(Route::new(9, 0)).is_err());
    }

    #[test]
    fn panic_all_sends_off_and_cc123_on_every_port_and_route_channel() {
        let (mut o, a, b) = two();
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        o.note_on(BASS_ROUTE, 36, 100).unwrap();
        o.panic_all().unwrap();
        assert!(a.messages().contains(&vec![0x80, 60, 0]));
        assert!(a.messages().contains(&vec![0xB0, 123, 0]));
        assert!(b.messages().contains(&vec![0x81, 36, 0]));
        assert!(b.messages().contains(&vec![0xB1, 123, 0]));
        assert!(o.active_notes(0).is_empty() && o.active_notes(1).is_empty());
    }

    #[test]
    fn idle_panic_uses_the_registered_channel_not_channel_zero() {
        let (mut o, _a, b) = two();
        o.panic_port(1).unwrap();
        assert_eq!(b.messages(), vec![vec![0xB1, 123, 0]]);
    }

    #[test]
    fn failing_port_does_not_stop_the_others() {
        let b = MockMidi::new();
        let mut o = Outputs::new();
        o.push(FailingMidi);
        o.push(b.clone());
        o.set_routes(&[Route::new(0, 0), Route::new(1, 1)]).unwrap();
        let _ = o.note_on(Route::new(0, 0), 60, 100);
        o.note_on(Route::new(1, 1), 36, 100).unwrap();
        assert!(o.panic_all().is_err());
        assert!(b.messages().contains(&vec![0x81, 36, 0]));
        assert!(b.messages().contains(&vec![0xB1, 123, 0]));
    }

    #[test]
    fn drop_silences_every_port() {
        let (mut o, a, b) = two();
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        o.note_on(Route::new(0, 5), 62, 100).unwrap();
        o.note_on(BASS_ROUTE, 36, 100).unwrap();
        drop(o);
        let (ma, mb) = (a.messages(), b.messages());
        assert_eq!(count(&ma, 0x90), count(&ma, 0x80));
        assert_eq!(count(&mb, 0x90), count(&mb, 0x80));
        assert!(ma.contains(&vec![0x85, 62, 0]));
        assert!(mb.contains(&vec![0xB1, 123, 0]));
    }

    #[test]
    fn all_notes_off_cc_covers_route_channels_and_keeps_notes() {
        let (mut o, a, b) = two();
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        o.all_notes_off_cc();
        assert!(a.messages().contains(&vec![0xB0, 123, 0]));
        assert_eq!(b.messages(), vec![vec![0xB1, 123, 0]]);
        assert_eq!(o.active_notes(0), vec![(0, 60)]);
    }

    #[test]
    fn unknown_port_is_an_error_not_a_panic() {
        let (mut o, _, _) = two();
        assert!(o.note_on(Route::new(7, 0), 60, 100).is_err());
        assert!(o.panic_port(7).is_err());
        assert!(o.active_notes(7).is_empty());
    }

    #[test]
    fn same_port_and_channel_is_rejected() {
        let (mut o, _, _) = two();
        let dup = [Route::new(0, 0), Route::new(1, 1), Route::new(0, 0)];
        assert_eq!(
            o.set_routes(&dup),
            Err(RouteError::Duplicate(Route::new(0, 0)))
        );
        assert_eq!(
            validate_routes(&[PAD_ROUTE, PAD_ROUTE], 2),
            Err(RouteError::Duplicate(PAD_ROUTE))
        );
    }

    #[test]
    fn same_channel_on_different_ports_and_other_channel_on_one_port_are_fine() {
        assert_eq!(
            validate_routes(&[Route::new(0, 0), Route::new(1, 0)], 2),
            Ok(())
        );
        assert_eq!(
            validate_routes(&[Route::new(0, 0), Route::new(0, 1)], 2),
            Ok(())
        );
    }

    #[test]
    fn invalid_routes_are_reported() {
        assert_eq!(validate_routes(&[], 2), Err(RouteError::Empty));
        assert_eq!(
            validate_routes(&[Route::new(0, 16)], 2),
            Err(RouteError::ChannelOutOfRange(Route::new(0, 16)))
        );
        assert_eq!(
            validate_routes(&[Route::new(2, 0)], 2),
            Err(RouteError::UnknownPort(Route::new(2, 0)))
        );
    }

    #[test]
    fn failed_set_routes_registers_nothing() {
        let (mut o, a, _) = two();
        let before = a.messages().len();
        assert!(o.set_routes(&[Route::new(0, 9), Route::new(0, 9)]).is_err());
        o.all_notes_off_cc();
        // only the channels of the default routes from `pad_bass`, none for channel 9
        assert!(!a.messages()[before..].contains(&vec![0xB9, 123, 0]));
    }

    #[test]
    fn default_pad_bass_routes_are_distinct_and_valid() {
        assert_eq!(validate_routes(&[PAD_ROUTE, BASS_ROUTE], 2), Ok(()));
    }

    #[test]
    fn default_pad_bass_arp_routes_are_distinct_valid_and_on_three_ports() {
        assert_eq!(ARP_ROUTE, Route::new(2, 2));
        assert_eq!(
            validate_routes(&[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE], 3),
            Ok(())
        );
        assert_eq!(
            validate_routes(&[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE], 2),
            Err(RouteError::UnknownPort(ARP_ROUTE))
        );
    }

    #[test]
    fn pad_bass_arp_registers_the_channel_of_each_port() {
        let (a, b, c) = (MockMidi::new(), MockMidi::new(), MockMidi::new());
        let mut o = Outputs::pad_bass_arp(a.clone(), b.clone(), c.clone());
        assert_eq!(o.len(), 3);
        o.note_on(ARP_ROUTE, 72, 90).unwrap();
        assert_eq!(o.active_notes(2), vec![(2, 72)]);
        assert!(o.active_notes(0).is_empty() && o.active_notes(1).is_empty());
        o.panic_all().unwrap();
        assert!(c.messages().contains(&vec![0x82, 72, 0]));
        assert!(c.messages().contains(&vec![0xB2, 123, 0]));
        assert!(a.messages().contains(&vec![0xB0, 123, 0]));
        assert!(b.messages().contains(&vec![0xB1, 123, 0]));
    }

    fn four() -> (Outputs, [MockMidi; 4]) {
        let m = [
            MockMidi::new(),
            MockMidi::new(),
            MockMidi::new(),
            MockMidi::new(),
        ];
        let o = Outputs::pad_bass_arp_sync(m[0].clone(), m[1].clone(), m[2].clone(), m[3].clone());
        (o, m)
    }

    #[test]
    fn the_sync_port_is_port_3_and_never_gets_cc123_or_notes() {
        let (mut o, m) = four();
        assert_eq!(o.len(), 4);
        assert_eq!(SYNC_PORT, 3);
        o.all_notes_off_cc();
        o.note_on(PAD_ROUTE, 60, 100).unwrap();
        o.panic_all().unwrap();
        o.panic_port(3).unwrap();
        o.panic_route(Route::new(3, 0)).unwrap();
        assert!(m[3].messages().is_empty(), "{:?}", m[3].messages());
        assert!(m[0].messages().contains(&vec![0xB0, 123, 0]));
        assert!(m[2].messages().contains(&vec![0xB2, 123, 0]));
    }

    #[test]
    fn routes_to_the_sync_port_are_refused() {
        let (mut o, _) = four();
        let r = Route::new(3, 4);
        assert_eq!(o.validate_routes(&[r]), Err(RouteError::ClockPort(r)));
        assert_eq!(o.set_routes(&[r]), Err(RouteError::ClockPort(r)));
        assert_eq!(
            o.validate_routes(&[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE]),
            Ok(())
        );
        assert!(RouteError::ClockPort(r).to_string().contains("clock"));
    }

    #[test]
    fn realtime_goes_to_every_port_of_the_set_and_reports_a_missing_one() {
        let (mut o, m) = four();
        let mut set = PortSet::single(3);
        set.insert(0);
        o.realtime(set, 0xF8).unwrap();
        assert_eq!(m[3].messages(), vec![vec![0xF8]]);
        assert_eq!(m[0].messages(), vec![vec![0xF8]]);
        assert!(m[1].messages().is_empty());
        set.insert(9);
        assert!(o.realtime(set, 0xF8).is_err());
        assert_eq!(m[3].messages().len(), 2, "the others still got the byte");
        assert!(o.has_port(3) && !o.has_port(4));
    }

    #[test]
    fn drop_stops_the_clock_of_a_running_port() {
        let (mut o, m) = four();
        o.realtime(PortSet::single(3), 0xFA).unwrap();
        drop(o);
        assert_eq!(m[3].messages(), vec![vec![0xFA], vec![0xFC]]);
    }

    #[test]
    fn older_constructors_have_no_sync_port() {
        let o = Outputs::pad_bass_arp(MockMidi::new(), MockMidi::new(), MockMidi::new());
        assert_eq!(o.len(), 3);
        assert!(!o.has_port(SYNC_PORT));
        assert_eq!(Outputs::pad_bass(MockMidi::new(), MockMidi::new()).len(), 2);
    }

    #[test]
    #[ignore = "needs ALSA sequencer; check `aconnect -l` while it runs"]
    fn alsa_pad_bass_arp_sync_opens_four_ports() {
        let mut o = Outputs::alsa_pad_bass_arp_sync().expect("ALSA sequencer available");
        assert_eq!(o.len(), 4);
        o.realtime(PortSet::single(SYNC_PORT), 0xF8).unwrap();
        o.panic_all().unwrap();
    }

    #[test]
    #[ignore = "needs ALSA sequencer; check `aconnect -l` while it runs"]
    fn alsa_pad_bass_arp_opens_three_ports() {
        let mut o = Outputs::alsa_pad_bass_arp().expect("ALSA sequencer available");
        assert_eq!(o.len(), 3);
        o.note_on(ARP_ROUTE, 60, 1).unwrap();
        o.panic_all().unwrap();
    }

    #[test]
    #[ignore = "needs ALSA sequencer; check `aconnect -l` while it runs"]
    fn alsa_pad_bass_opens_two_ports() {
        let mut o = Outputs::alsa_pad_bass().expect("ALSA sequencer available");
        assert_eq!(o.len(), 2);
        o.note_on(PAD_ROUTE, 60, 1).unwrap();
        o.panic_all().unwrap();
    }
}
