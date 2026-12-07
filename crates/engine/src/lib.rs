//! Pure part of the Improwizator engine: grid, parts, sync and the event-producing `Engine`.
//! No I/O, no threads: the caller feeds it time and commands and applies the returned actions.

mod active;
mod arp_grid;
mod clock;
mod engine;
#[cfg(test)]
mod engine_active_tests;
#[cfg(test)]
mod engine_arp_tests;
#[cfg(test)]
mod engine_bridge_tests;
#[cfg(test)]
mod engine_first_bar_tests;
#[cfg(test)]
mod engine_gate_tests;
#[cfg(test)]
mod engine_manual_tests;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod engine_parts_tests;
#[cfg(test)]
mod engine_sync_tests;
mod grid;
mod parts;
mod routes;
mod sync;

pub use active::{ActiveNotes, FlushEvent, CHANNELS, KEYS, MAX_PORTS};
pub use arp_grid::{arp_bar_events, MAX_RATCHET};
pub use clock::{Clock, MonotonicClock, VirtualClock};
pub use engine::{
    bar_duration, Action, ApplyAt, BridgeState, Cmd, Config, Engine, Plan, RetiredPlan, State,
    Timed, BEATS_PER_BAR, CHANNEL, MAX_BPM, MIN_BPM,
};
pub use grid::{
    bar_events, gate_ticks, tick_time, Accent, GridEvent, GridKind, Rate, Rhythm, ACCENT_BOOST,
    TICKS_PER_BAR, TICKS_PER_BEAT,
};
pub use parts::{ChordBars, PartId, PartNotes, PartSpec, PartStatus, PartsState, Progression};
pub use routes::{validate_routes, PortId, Route, RouteError, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};
pub use sync::{
    pulse_time, PortSet, SyncConfig, SyncState, MIDI_CLOCK, MIDI_START, MIDI_STOP, PPQN,
    PULSES_PER_BAR, SYNC_PORT, TICKS_PER_PULSE,
};
