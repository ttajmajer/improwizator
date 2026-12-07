//! Plugin-side view of the Improwizator settings, independent of any plugin format.
//!
//! * [`params`]: the table of host-automatable parameters ([`ParamSpec`]) with stable ids and keys.
//! * [`state`]: [`PluginState`], everything a plugin instance saves in the host project, as a small
//!   versioned text blob (`impro-state v1`).
//!
//! * [`PluginCore`]: the format-independent plugin engine, split into a real-time [`Processor`]
//!   (host blocks and transport in, MIDI events with sample offsets out, no allocation) and a
//!   non-real-time [`Builder`] (owns the state, builds plans, hands them over lock-free).
//!
//! A format wrapper (VST3, LV2, ...) maps host parameter values to [`Builder::set_param`], keeps the
//! blob from [`PluginState::to_bytes`] in the project, and calls [`Processor::process_block`] from
//! its audio callback. Shared shell parts:
//!
//! * [`sync`]: a background thread that keeps the [`Builder`] in step with the host parameters.
//! * [`outbox`]: a fixed queue for MIDI events that do not fit the host's output buffer.

pub mod builder;
mod handoff;
pub mod host;
pub mod learn;
pub mod learn_rt;
pub mod outbox;
pub mod params;
pub mod processor;
pub mod state;
pub mod sync;

pub use builder::{
    build_engine_plan, BridgeState, Bridges, BuildError, Builder, Feedback, Monitor, PluginCore,
    Status,
};
pub use host::{Block, MidiEvent, Transport};
pub use outbox::{Outbox, Sent};
pub use processor::{Processor, DRIFT_THRESHOLD_BEATS, JUMP_THRESHOLD_BEATS};

pub use params::{
    is_rising_edge, param_by_id, param_by_key, ParamKind, ParamSpec, TriggerAction, PARAMS,
    TRIGGER_APPLY, TRIGGER_CHORD_1, TRIGGER_CHORD_8, TRIGGER_NEXT_CHORD, TRIGGER_RANDOMIZE_SEED,
};
pub use state::{PluginState, StateError, STATE_HEADER, STATE_VERSION};
pub use sync::{AtomicParams, BuilderThread, ParamSource, ParamSync};
