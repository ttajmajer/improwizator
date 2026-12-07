//! The non-real-time half of the plugin core: owns the [`PluginState`], turns it into engine
//! plans and hands them to the [`Processor`] without locks.
//!
//! # Threading contract
//!
//! [`PluginCore::new`] returns a [`Builder`] and a [`Processor`]; both are `Send` and neither is
//! `Clone`. The processor lives on the audio thread and only calls [`Processor::process_block`]
//! and friends, which never allocate, free or block. The builder lives on any other thread (UI,
//! host parameter thread, a timer) and does all the allocating work:
//!
//! * every parameter change goes through [`Builder::set_param`] (or [`Builder::set_state`]);
//! * a change that needs a new progression or new parts builds a plan, which is published to a
//!   single-slot mailbox (the processor sends it as a replacement while playing) and copied into
//!   the spare slots used for (re)starts. In the "From bar" and "From sequence" accept modes this
//!   happens on every change; in "From sequence + Apply" only on the Apply trigger while the host
//!   plays (while stopped, changes are applied at once so that playback starts with them);
//! * mute, velocity, gate, channel, fallback tempo and the accept mode are stored in atomics and
//!   reach the engine within one block, without a new plan; so does the manual chord mode;
//! * with `key_change = Bridge` a change of key or scale while the host plays builds the
//!   replacement with a key modulation bridge ([`build_replace`] from the setup the engine
//!   plays, [`impro_model::logic::Plan::replace_command`]): the mailbox gets the plan with its
//!   bridge as intro, the spares get it without (a restart never plays a bridge). The labels of
//!   the bridges stay here, off the audio thread, for [`Monitor::bridges`];
//! * the chord triggers (Next chord, Chord 1-8) go through [`Builder::request_jump`] to the
//!   processor, which queues the jump in the engine (manual mode and playing only);
//! * [`Builder::maintain`] must run regularly (for example from a UI timer, every 10-50 ms): it
//!   drops the plans the engine has let go of and refills the spare plans. Without it the
//!   processor can still play, but each restart (loop, seek, resync) uses up a spare and the
//!   engine keeps at most a few retired plans before it would free memory itself.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

pub use impro_engine::BridgeState;
use impro_engine::{ApplyAt, Cmd, Plan};
use impro_model::accept::AcceptMode;
use impro_model::logic::BridgeInfo;
use impro_model::logic_parts::{build_plan, build_replace, needs_restart, PlanError, Setup};

use crate::handoff::{
    Shared, FLAG_BRIDGE, FLAG_LANDING, FLAG_MANUAL, FLAG_REPLACEMENT_QUEUED, FLAG_TIME_SIG_WARNING,
    FLAG_WAITING_FOR_PLAN, LIVE_IDS, SPARES,
};
use crate::params::{is_rising_edge, param_by_id, TriggerAction};
use crate::processor::Processor;
use crate::state::PluginState;

/// Why the settings did not give a plan; the previous plan keeps playing.
#[derive(Debug, Clone, PartialEq)]
pub enum BuildError {
    /// The model refused the settings (a part out of the MIDI range, colliding routes, ...).
    Model(PlanError),
    /// The engine refused the parts the model produced.
    Engine,
}

/// Renders `state` into a plan for the engine (allocates; never call it on the audio thread).
pub fn build_engine_plan(state: &PluginState) -> Result<Plan, BuildError> {
    let plan = build_plan(&state.setup).map_err(BuildError::Model)?;
    engine_plan(&plan.commands)
}

fn engine_plan(commands: &[Cmd]) -> Result<Plan, BuildError> {
    commands
        .iter()
        .find_map(|cmd| match cmd {
            Cmd::StartParts {
                parts,
                progression,
                chord_bars,
            } => Some(Plan::build(parts, progression, *chord_bars)),
            _ => None,
        })
        .flatten()
        .ok_or(BuildError::Engine)
}

/// The plans of `state` replacing the playing `active` setup: the one to start from (no bridge)
/// and the replacement (with the bridge as intro in mode BRIDGE when the key changes), plus the
/// bridge's labels. Allocates; never call it on the audio thread.
fn build_replacement(
    active: &Setup,
    state: &PluginState,
) -> Result<(Plan, Plan, Option<BridgeInfo>), BuildError> {
    let model = build_replace(active, &state.setup).map_err(BuildError::Model)?;
    let start = engine_plan(&model.commands)?;
    let bridged = model.bridge.as_ref().and_then(|_| {
        // the intro does not depend on the bar or sequence start the processor picks
        match model.replace_command(ApplyAt::NextSequence) {
            Some(Cmd::ReplacePlan { plan, .. }) => Some(*plan),
            _ => None,
        }
    });
    Ok(match bridged {
        Some(replace) => (start, replace, model.bridge),
        None => (start.clone(), start, None),
    })
}

/// Recent published plans by generation: their setup (the key a bridge starts from) and bridge.
#[derive(Default)]
struct Book {
    entries: VecDeque<(u64, Setup, Option<BridgeInfo>)>,
}

/// Generations kept: the playing plan, the queued one and the newest few.
const BOOK_LEN: usize = 8;

impl Book {
    /// Adds a generation, dropping the oldest one that is not in `keep` when full.
    fn add(&mut self, gen: u64, setup: Setup, bridge: Option<BridgeInfo>, keep: [u64; 2]) {
        if self.entries.len() >= BOOK_LEN {
            if let Some(i) = self.entries.iter().position(|e| !keep.contains(&e.0)) {
                self.entries.remove(i);
            }
        }
        self.entries.push_back((gen, setup, bridge));
    }

    fn get(&self, gen: u64) -> Option<&(u64, Setup, Option<BridgeInfo>)> {
        self.entries.iter().find(|e| e.0 == gen)
    }

    fn bridge(&self, gen: u64) -> Option<BridgeInfo> {
        self.get(gen).and_then(|e| e.2.clone())
    }
}

fn lock(book: &Mutex<Book>) -> std::sync::MutexGuard<'_, Book> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Constructor of the two halves.
pub struct PluginCore;

impl PluginCore {
    /// Builds the first plan from `state` and splits the core into its two halves.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(state: PluginState) -> (Builder, Processor) {
        let shared = Arc::new(Shared::new());
        let ports = state.setup.routes().map(|r| r.port);
        let mut builder = Builder {
            shared: Arc::clone(&shared),
            book: Arc::new(Mutex::new(Book::default())),
            gen: 0,
            state,
            applied: None,
            dirty: false,
            error: None,
            triggers: [0.0; TriggerAction::COUNT],
        };
        builder.store_live();
        match build_engine_plan(&builder.state) {
            Ok(plan) => {
                builder.record(None);
                builder.applied = Some(plan);
                builder.maintain();
            }
            Err(e) => builder.error = Some(e),
        }
        (builder, Processor::new(shared, ports))
    }
}

/// What the processor reports, for a UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    /// The host plays and the engine runs or waits for its first bar boundary.
    pub playing: bool,
    /// The host time signature is not four quarter notes long.
    pub time_signature_warning: bool,
    /// A start had no plan ready and moved to a later bar.
    pub waiting_for_plan: bool,
    /// Changes wait for the Apply trigger ("From sequence + Apply" mode).
    pub changes_waiting: bool,
}

/// What a UI shows about the running core, read from any thread without locks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Feedback {
    pub status: Status,
    /// Bar the engine plays, counted from its start; 0 when stopped.
    pub bar: u64,
    /// Index of the chord the engine plays in its progression; 0 when stopped.
    pub chord_index: usize,
    /// A replacement waits in the engine for its bar or sequence start.
    pub replacement_queued: bool,
    /// Tempo the host gave with the last block, if any.
    pub host_tempo: Option<f64>,
    /// The engine changes chords manually (parameter `manual`).
    pub manual: bool,
    /// Chord the manual mode jumps to at the next bar start.
    pub queued_chord: Option<usize>,
    /// A key modulation bridge plays: the index of its chord that sounds and its length (as
    /// `State::bridge` of the engine). Its labels: [`Monitor::bridges`].
    pub bridge: Option<BridgeState>,
    /// The landing chord I plays after a bridge (`State::landing` of the engine).
    pub landing: bool,
}

/// The bridges a UI shows ([`Monitor::bridges`]), like `impro_model::pending::Playing::bridge`
/// and `queued_bridge`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bridges {
    /// Bridge of the plan the engine plays; it sounds while [`Feedback::bridge`] is set (then
    /// `labels[index]` is the chord that sounds) and its `landing_label` names chord I of the
    /// new key during the landing.
    pub playing: Option<BridgeInfo>,
    /// Bridge of the replacement that waits in the engine ([`Feedback::replacement_queued`]).
    pub queued: Option<BridgeInfo>,
}

/// A read-only view of a core's feedback for a UI thread ([`Builder::monitor`]).
#[derive(Clone)]
pub struct Monitor {
    shared: Arc<Shared>,
    book: Arc<Mutex<Book>>,
}

impl Monitor {
    /// The bridge that plays and the one queued, with their labels. Clones them under a lock
    /// shared only with the builder (never with the audio thread); call it from a UI thread.
    pub fn bridges(&self) -> Bridges {
        let (active, queued) = self.shared.gens();
        let book = lock(&self.book);
        Bridges {
            playing: (active != 0).then(|| book.bridge(active)).flatten(),
            queued: (queued != 0).then(|| book.bridge(queued)).flatten(),
        }
    }

    pub fn feedback(&self) -> Feedback {
        let flags = self.shared.flags();
        let (bar, chord_index) = self.shared.position();
        Feedback {
            status: Status {
                playing: self.shared.playing(),
                time_signature_warning: flags & FLAG_TIME_SIG_WARNING != 0,
                waiting_for_plan: flags & FLAG_WAITING_FOR_PLAN != 0,
                changes_waiting: self.shared.changes_waiting(),
            },
            bar,
            chord_index,
            replacement_queued: flags & FLAG_REPLACEMENT_QUEUED != 0,
            host_tempo: self.shared.host_tempo(),
            manual: flags & FLAG_MANUAL != 0,
            queued_chord: self.shared.queued_chord(),
            bridge: (flags & FLAG_BRIDGE != 0).then(|| {
                let (index, len) = self.shared.bridge();
                BridgeState { index, len }
            }),
            landing: flags & FLAG_LANDING != 0,
        }
    }
}

/// Non-real-time half of the plugin core; see the module documentation.
pub struct Builder {
    shared: Arc<Shared>,
    /// Setups and bridges of the recent plans, by generation (shared with the monitors).
    book: Arc<Mutex<Book>>,
    /// Generation of the newest published plan.
    gen: u64,
    state: PluginState,
    /// The plan of the applied settings, never sent itself: only its copies are.
    applied: Option<Plan>,
    /// Settings changed since the last applied plan.
    dirty: bool,
    error: Option<BuildError>,
    /// Last value of each trigger parameter (Randomize seed, Apply).
    triggers: [f64; TriggerAction::COUNT],
}

impl Builder {
    pub fn state(&self) -> &PluginState {
        &self.state
    }

    /// A handle a UI thread uses to follow this core.
    pub fn monitor(&self) -> Monitor {
        Monitor {
            shared: Arc::clone(&self.shared),
            book: Arc::clone(&self.book),
        }
    }

    /// Sets the seed (a seed typed in a UI); like a parameter edit, it follows the accept mode.
    pub fn set_seed(&mut self, seed: u64) {
        if seed == self.state.setup.params.seed {
            return;
        }
        let before = self.state.clone();
        self.state.setup.params.seed = seed;
        self.changed(&before);
    }

    /// Current value of parameter `id`; `None` for an unknown id.
    pub fn param(&self, id: u32) -> Option<f64> {
        param_by_id(id).map(|spec| spec.get(&self.state))
    }

    /// Sets parameter `id` (plain value, see [`crate::params`]); a trigger fires on its rising
    /// edge. Returns `false` for an unknown id.
    pub fn set_param(&mut self, id: u32, value: f64) -> bool {
        let Some(spec) = param_by_id(id) else {
            return false;
        };
        if let Some(action) = spec.trigger_action() {
            let i = action.index();
            let previous = std::mem::replace(&mut self.triggers[i], value);
            if is_rising_edge(previous, value) {
                match action {
                    TriggerAction::RandomizeSeed => self.randomize_seed(entropy()),
                    TriggerAction::Apply => self.apply(),
                    TriggerAction::NextChord => self.request_jump(None),
                    TriggerAction::Chord(n) => self.request_jump(Some(n)),
                }
            }
            return true;
        }
        let before = self.state.clone();
        spec.set(&mut self.state, value);
        self.changed(&before);
        true
    }

    /// Replaces the whole state (a loaded project or preset) and applies it at once, whatever
    /// the accept mode; while playing it enters like any replacement.
    pub fn set_state(&mut self, state: PluginState) {
        let before = std::mem::replace(&mut self.state, state);
        self.store_live();
        if needs_restart(&before.setup, &self.state.setup) || self.dirty {
            self.publish_current();
        }
    }

    /// Draws a new seed from `entropy` and regenerates the progression (the Randomize seed
    /// trigger with explicit entropy).
    pub fn randomize_seed(&mut self, entropy: u128) {
        let before = self.state.clone();
        self.state.reseed(entropy);
        self.changed(&before);
    }

    /// Sends the waiting changes (the Apply trigger); nothing when none wait.
    pub fn apply(&mut self) {
        if self.dirty {
            self.publish_current();
        }
    }

    /// Asks the processor to jump to chord `target` of the progression (`None`: the next chord)
    /// at the next bar start. Takes effect only in manual mode while the host plays; the newest
    /// request before the processor's next block wins.
    pub fn request_jump(&self, target: Option<u8>) {
        self.shared.request_jump(target);
    }

    #[cfg(test)]
    pub(crate) fn jump_request(&self) -> (u64, Option<u8>) {
        self.shared.jump()
    }

    /// Housekeeping, to be called regularly off the audio thread: drops retired plans, applies
    /// changes made while the host stopped, refills the spare plans.
    pub fn maintain(&mut self) {
        while let Some(plan) = self.shared.pop_garbage() {
            drop(plan);
        }
        if self.dirty && !self.shared.playing() {
            self.publish_current();
        }
        if let Some(plan) = &self.applied {
            for i in 0..SPARES {
                if self.shared.spare_is_empty(i) {
                    drop(self.shared.replace_spare(i, Box::new(plan.clone())));
                }
            }
        }
    }

    pub fn status(&self) -> Status {
        let flags = self.shared.flags();
        Status {
            playing: self.shared.playing(),
            time_signature_warning: flags & FLAG_TIME_SIG_WARNING != 0,
            waiting_for_plan: flags & FLAG_WAITING_FOR_PLAN != 0,
            changes_waiting: self.dirty,
        }
    }

    /// Why the latest settings did not build; `None` after a successful build.
    pub fn last_error(&self) -> Option<&BuildError> {
        self.error.as_ref()
    }

    fn changed(&mut self, before: &PluginState) {
        self.store_live();
        if needs_restart(&before.setup, &self.state.setup) {
            self.dirty = true;
        }
        let waits = self.state.accept == AcceptMode::SequenceOnApply && self.shared.playing();
        if self.dirty && !waits {
            self.publish_current();
        }
        self.shared.set_changes_waiting(self.dirty);
    }

    /// Builds the current settings and hands the plan to the processor.
    fn publish_current(&mut self) {
        self.dirty = false;
        self.shared.set_changes_waiting(false);
        let active = self.playing_setup();
        let (plan, replace, bridge) =
            match build_replacement(active.as_ref().unwrap_or(&self.state.setup), &self.state) {
                Ok(plans) => plans,
                Err(e) => {
                    self.error = Some(e);
                    return;
                }
            };
        self.error = None;
        self.record(bridge);
        // spares first: a processor that sees the new mailbox plan finds equal spares
        for i in 0..SPARES {
            drop(self.shared.replace_spare(i, Box::new(plan.clone())));
        }
        drop(self.shared.publish_latest(Box::new(replace)));
        self.applied = Some(plan);
    }

    /// The setup the engine plays while the host plays (a bridge starts from its key).
    fn playing_setup(&self) -> Option<Setup> {
        if !self.shared.playing() {
            return None;
        }
        let (active, _) = self.shared.gens();
        lock(&self.book).get(active).map(|e| e.1.clone())
    }

    /// Numbers the plan of the current setup that is published next.
    fn record(&mut self, bridge: Option<BridgeInfo>) {
        self.gen += 1;
        let (active, queued) = self.shared.gens();
        lock(&self.book).add(self.gen, self.state.setup.clone(), bridge, [active, queued]);
        self.shared.set_latest_gen(self.gen);
    }

    fn store_live(&self) {
        for (slot, id) in LIVE_IDS.into_iter().enumerate() {
            if let Some(spec) = param_by_id(id) {
                self.shared.store_live(slot, spec.get(&self.state) as f32);
            }
        }
    }
}

fn entropy() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}
