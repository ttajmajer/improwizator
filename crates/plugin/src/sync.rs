//! Keeping a [`Builder`] in step with host parameters from a background thread.
//!
//! Plugin formats deliver parameter changes on the audio thread (LV2 control ports) or store them
//! in atomics without a callback outside of processing (nice-plug). The audio thread must not
//! build plans, so a small thread polls a [`ParamSource`] every [`TICK`], forwards each changed
//! value to [`Builder::set_param`], pushes a newly loaded state through [`Builder::set_state`],
//! publishes a seed drawn by the Randomize seed trigger back into the source (so the host project
//! saves it), passes on a seed set in a UI ([`ParamSource::take_seed_request`]) and calls
//! [`Builder::maintain`].
//!
//! A source tells a whole new state from single edits by its generation counter, which is odd
//! while a state is being written and moves on by two for each state. Triggers either show up as
//! parameter values (the builder then sees the rising edge itself, and a pulse shorter than one
//! tick is missed) or as counters of rising edges detected by the source ([`AtomicParams`]).

use crate::builder::Builder;
use crate::params::{TriggerAction, PARAMS};
use crate::state::PluginState;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the builder thread looks at the parameters.
pub const TICK: Duration = Duration::from_millis(10);

/// Host-side parameter values as a plugin format keeps them, readable from any thread.
pub trait ParamSource {
    /// Counter of loaded states; odd while a state is being written.
    fn generation(&self) -> u64;
    /// Plain value of the parameter at `index` in [`PARAMS`].
    fn value(&self, index: usize) -> f64;
    fn seed(&self) -> u64;
    fn set_seed(&self, seed: u64);

    /// Rising edges of the trigger at `index` counted by the source; `None` when the trigger is
    /// read as a plain value instead.
    fn trigger_count(&self, _index: usize) -> Option<u64> {
        None
    }

    /// A seed set by a UI since the last call (the seed is not a host parameter); `None` when
    /// there is none.
    fn take_seed_request(&self) -> Option<u64> {
        None
    }

    /// The current values and seed as a [`PluginState`].
    fn snapshot(&self) -> PluginState {
        let mut state = PluginState::default();
        for (i, spec) in PARAMS.iter().enumerate() {
            spec.set(&mut state, self.value(i));
        }
        state.setup.params.seed = self.seed();
        state
    }
}

/// A [`ParamSource`] made of plain atomics: the audio thread stores values and counts trigger
/// edges without allocating or blocking.
pub struct AtomicParams {
    values: Box<[AtomicU64]>,
    fired: Box<[AtomicU64]>,
    seed: AtomicU64,
    generation: AtomicU64,
}

impl AtomicParams {
    pub fn new(state: &PluginState) -> Self {
        Self {
            values: PARAMS
                .iter()
                .map(|spec| AtomicU64::new(spec.get(state).to_bits()))
                .collect(),
            fired: PARAMS.iter().map(|_| AtomicU64::new(0)).collect(),
            seed: AtomicU64::new(state.setup.params.seed),
            generation: AtomicU64::new(0),
        }
    }

    /// Stores the value of the parameter at `index` (real-time safe).
    pub fn set_value(&self, index: usize, value: f64) {
        self.values[index].store(value.to_bits(), Ordering::Relaxed);
    }

    /// Counts a rising edge of the trigger at `index` (real-time safe).
    pub fn fire(&self, index: usize) {
        self.fired[index].fetch_add(1, Ordering::Release);
    }

    /// Writes a whole state (a restored project); the builder applies it at once.
    pub fn apply_state(&self, state: &PluginState) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        for (i, spec) in PARAMS.iter().enumerate() {
            self.set_value(i, spec.get(state));
        }
        self.set_seed(state.setup.params.seed);
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

impl ParamSource for AtomicParams {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn value(&self, index: usize) -> f64 {
        f64::from_bits(self.values[index].load(Ordering::Relaxed))
    }

    fn seed(&self) -> u64 {
        self.seed.load(Ordering::Relaxed)
    }

    fn set_seed(&self, seed: u64) {
        self.seed.store(seed, Ordering::Relaxed);
    }

    fn trigger_count(&self, index: usize) -> Option<u64> {
        PARAMS[index]
            .trigger_action()
            .map(|_| self.fired[index].load(Ordering::Acquire))
    }
}

/// Mirrors a [`ParamSource`] into a [`Builder`].
pub struct ParamSync {
    /// Last value forwarded for each entry of [`PARAMS`].
    last: Vec<f64>,
    /// Last trigger count seen for each entry of [`PARAMS`].
    fired: Vec<u64>,
    last_seed: u64,
    generation: u64,
}

impl ParamSync {
    /// Brings `builder` up to date with `source` (applying the whole state at once when it
    /// differs) and starts tracking changes from there.
    pub fn new(builder: &mut Builder, source: &impl ParamSource) -> Self {
        let mut sync = Self {
            last: Vec::with_capacity(PARAMS.len()),
            fired: Vec::with_capacity(PARAMS.len()),
            last_seed: 0,
            generation: source.generation(),
        };
        sync.adopt(builder, source);
        sync
    }

    /// One poll: forwards what changed since the last one, then runs the builder's housekeeping.
    pub fn tick(&mut self, builder: &mut Builder, source: &impl ParamSource) {
        let generation = source.generation();
        if generation.is_multiple_of(2) {
            if generation != self.generation {
                self.generation = generation;
                self.adopt(builder, source);
            } else {
                self.forward(builder, source);
            }
        }
        builder.maintain();
    }

    fn forward(&mut self, builder: &mut Builder, source: &impl ParamSource) {
        for (i, spec) in PARAMS.iter().enumerate() {
            if source.trigger_count(i).is_some() {
                continue;
            }
            let value = source.value(i);
            if value != self.last[i] {
                self.last[i] = value;
                builder.set_param(spec.id, value);
            }
        }
        if let Some(seed) = source.take_seed_request() {
            builder.set_seed(seed);
        }
        // after the values, so that Apply sends the edits made before it
        for (i, spec) in PARAMS.iter().enumerate() {
            let (Some(count), Some(action)) = (source.trigger_count(i), spec.trigger_action())
            else {
                continue;
            };
            if count != self.fired[i] {
                self.fired[i] = count;
                match action {
                    TriggerAction::RandomizeSeed => builder.randomize_seed(entropy()),
                    TriggerAction::Apply => builder.apply(),
                    TriggerAction::NextChord => builder.request_jump(None),
                    TriggerAction::Chord(n) => builder.request_jump(Some(n)),
                }
            }
        }
        let seed = builder.state().setup.params.seed;
        if seed != self.last_seed {
            self.last_seed = seed;
            source.set_seed(seed);
        }
    }

    fn adopt(&mut self, builder: &mut Builder, source: &impl ParamSource) {
        // the snapshot already holds a requested seed; a loaded state replaces it
        let _ = source.take_seed_request();
        let state = source.snapshot();
        if *builder.state() != state {
            builder.set_state(state);
        }
        self.last.clear();
        self.last.extend((0..PARAMS.len()).map(|i| source.value(i)));
        self.fired.clear();
        self.fired
            .extend((0..PARAMS.len()).map(|i| source.trigger_count(i).unwrap_or(0)));
        self.last_seed = builder.state().setup.params.seed;
    }
}

/// The running builder thread; dropping it stops the thread.
pub struct BuilderThread {
    stop: Option<Sender<()>>,
    handle: Option<JoinHandle<Builder>>,
}

impl BuilderThread {
    /// Moves `builder` to a new thread that follows `source`; `None` (and the builder is gone)
    /// when no thread starts.
    pub fn start<S>(mut builder: Builder, source: Arc<S>) -> Option<Self>
    where
        S: ParamSource + Send + Sync + 'static,
    {
        // before the thread starts, so that no trigger fired in the meantime is taken as seen
        let mut sync = ParamSync::new(&mut builder, &*source);
        let (stop, stopped) = mpsc::channel::<()>();
        let handle = thread::Builder::new()
            .name("improwizator-builder".into())
            .spawn(move || {
                builder.maintain();
                while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(TICK) {
                    sync.tick(&mut builder, &*source);
                }
                builder
            })
            .ok()?;
        Some(Self {
            stop: Some(stop),
            handle: Some(handle),
        })
    }

    /// Stops the thread and hands the builder back; `None` if the thread panicked.
    pub fn stop(mut self) -> Option<Builder> {
        self.join()
    }

    fn join(&mut self) -> Option<Builder> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.handle.take().and_then(|h| h.join().ok())
    }
}

impl Drop for BuilderThread {
    fn drop(&mut self) {
        drop(self.join());
    }
}

fn entropy() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::PluginCore;
    use crate::params::param_by_key;

    fn index(key: &str) -> usize {
        PARAMS.iter().position(|p| p.key == key).unwrap()
    }

    #[test]
    fn values_reach_the_builder_and_counted_triggers_fire_once() {
        let source = AtomicParams::new(&PluginState::default());
        let (mut builder, _processor) = PluginCore::new(source.snapshot());
        let mut sync = ParamSync::new(&mut builder, &source);
        source.set_value(index("key"), 5.0);
        sync.tick(&mut builder, &source);
        assert_eq!(builder.param(param_by_key("key").unwrap().id), Some(5.0));

        let seed = source.seed();
        source.fire(index("trigger.randomize_seed"));
        sync.tick(&mut builder, &source);
        let drawn = builder.state().setup.params.seed;
        assert_ne!(drawn, seed);
        assert_eq!(source.seed(), drawn, "the new seed is published back");
        sync.tick(&mut builder, &source);
        assert_eq!(builder.state().setup.params.seed, drawn, "fires once");
    }

    #[test]
    fn counted_chord_triggers_request_jumps() {
        let source = AtomicParams::new(&PluginState::default());
        let (mut builder, _processor) = PluginCore::new(source.snapshot());
        let mut sync = ParamSync::new(&mut builder, &source);
        source.fire(index("trigger.chord_3"));
        sync.tick(&mut builder, &source);
        assert_eq!(builder.jump_request(), (1, Some(2)));
        source.fire(index("trigger.next_chord"));
        sync.tick(&mut builder, &source);
        assert_eq!(builder.jump_request(), (2, None));
        sync.tick(&mut builder, &source);
        assert_eq!(builder.jump_request().0, 2, "fires once");
    }

    /// Atomic parameters plus a UI seed request.
    struct WithSeedRequest {
        params: AtomicParams,
        request: std::cell::Cell<Option<u64>>,
    }

    impl ParamSource for WithSeedRequest {
        fn generation(&self) -> u64 {
            self.params.generation()
        }
        fn value(&self, index: usize) -> f64 {
            self.params.value(index)
        }
        fn seed(&self) -> u64 {
            self.params.seed()
        }
        fn set_seed(&self, seed: u64) {
            self.params.set_seed(seed)
        }
        fn take_seed_request(&self) -> Option<u64> {
            self.request.take()
        }
    }

    #[test]
    fn a_requested_seed_reaches_the_builder_once() {
        let source = WithSeedRequest {
            params: AtomicParams::new(&PluginState::default()),
            request: Default::default(),
        };
        let (mut builder, _processor) = PluginCore::new(source.snapshot());
        let mut sync = ParamSync::new(&mut builder, &source);
        source.request.set(Some(1234));
        sync.tick(&mut builder, &source);
        assert_eq!(builder.state().setup.params.seed, 1234);
        assert_eq!(source.seed(), 1234);
        sync.tick(&mut builder, &source);
        assert_eq!(source.request.get(), None);
    }

    #[test]
    fn a_loaded_state_replaces_the_builder_state() {
        let source = AtomicParams::new(&PluginState::default());
        let (mut builder, _processor) = PluginCore::new(source.snapshot());
        let mut sync = ParamSync::new(&mut builder, &source);
        let mut state = PluginState::default();
        param_by_key("scale").unwrap().set(&mut state, 1.0);
        state.setup.params.seed = 42;
        source.apply_state(&state);
        assert_eq!(source.snapshot(), state);
        sync.tick(&mut builder, &source);
        assert_eq!(*builder.state(), state);
    }
}
