//! Output addressing: port indices and (port, channel) routes.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

/// Index of an output inside [`Outputs`] (order of [`Outputs::push`]).
pub type PortId = usize;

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
