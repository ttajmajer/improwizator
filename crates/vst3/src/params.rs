//! Host-visible parameters of the plugin, generated from the `impro-plugin` parameter table.
//!
//! [`ImproParams`] implements nice-plug's [`Params`] by hand because the set of parameters is a
//! table, not a struct with fields. Each table entry becomes one nice-plug parameter whose id is
//! the table key (for example `pad.voices`), so ids stay stable across releases as long as the
//! table keeps its keys.
//!
//! The full plugin state is saved in the host project as one persisted field holding the
//! `impro-state v1` blob. On load the blob is parsed and its values are pushed into the
//! host-visible parameters; the seed, which is not a parameter, is kept next to them.

use impro_model::i18n::{self, Lang};
use impro_plugin::learn::{CcMemory, Effect, LearnConfig, LearnMap, MidiMsg};
use impro_plugin::learn_rt::{process_message, LearnShared, LearnTable};
use impro_plugin::{ParamKind, ParamSource, ParamSpec, PluginState, PARAMS};
use nice_plug::params::persist::{deserialize_field, serialize_field};
use nice_plug::params::InternalParamMut;
use nice_plug::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Key of the persisted field that holds the `impro-state` blob.
pub const STATE_FIELD: &str = "impro-state";

/// Key of the persisted field with the editor language (`"en"` or `"pl"`).
pub const LANG_FIELD: &str = "editor-lang";

/// Key of the persisted field with the editor size in logical points (`[width, height]`).
pub const SIZE_FIELD: &str = "editor-size";

/// Key of the persisted field with the MIDI learn settings (`LearnConfig` text, see
/// [`LearnHub::config`]).
pub const LEARN_FIELD: &str = "midi-learn";

/// Gate parameters move in steps of 5% of a step (50 per mille); the table only clamps them.
pub const GATE_STEP_PERMILLE: f64 = 50.0;

/// `value` of parameter `spec` as the plugin uses it: gates snapped to [`GATE_STEP_PERMILLE`].
pub fn snapped(spec: &ParamSpec, value: f64) -> f64 {
    if spec.key.ends_with(".gate") && value.is_finite() {
        (value / GATE_STEP_PERMILLE).round() * GATE_STEP_PERMILLE
    } else {
        value
    }
}

/// One host parameter, in the nice-plug type that fits its kind.
enum Slot {
    Bool(BoolParam),
    Int(IntParam),
    Float(FloatParam),
}

impl Slot {
    fn new(spec: &'static ParamSpec) -> Self {
        let show = move |v: f64| spec.display(v);
        match spec.kind {
            ParamKind::Bool | ParamKind::Trigger => Slot::Bool(
                BoolParam::new(spec.name, spec.default >= 0.5)
                    .with_value_to_string(Arc::new(move |v| show(f64::from(u8::from(v)))))
                    .with_string_to_value(Arc::new(parse_bool)),
            ),
            ParamKind::Int { min, max } => Slot::Int(
                IntParam::new(
                    spec.name,
                    spec.default as i32,
                    IntRange::Linear { min, max },
                )
                .with_value_to_string(Arc::new(move |v| show(f64::from(v)))),
            ),
            ParamKind::Enum { labels } => Slot::Int(
                IntParam::new(
                    spec.name,
                    spec.default as i32,
                    IntRange::Linear {
                        min: 0,
                        max: labels.len() as i32 - 1,
                    },
                )
                .with_value_to_string(Arc::new(move |v| show(f64::from(v))))
                .with_string_to_value(Arc::new(move |s| parse_label(labels, s))),
            ),
            ParamKind::Float { min, max, unit } => Slot::Float(
                FloatParam::new(
                    spec.name,
                    spec.default as f32,
                    FloatRange::Linear {
                        min: min as f32,
                        max: max as f32,
                    },
                )
                .with_unit(spaced_unit(unit))
                .with_value_to_string(Arc::new(|v| format!("{v:.1}"))),
            ),
        }
    }

    fn ptr(&self) -> ParamPtr {
        match self {
            Slot::Bool(p) => p.as_ptr(),
            Slot::Int(p) => p.as_ptr(),
            Slot::Float(p) => p.as_ptr(),
        }
    }

    /// The value as the parameter table sees it (without host modulation).
    fn plain(&self) -> f64 {
        match self {
            Slot::Bool(p) => f64::from(u8::from(p.unmodulated_plain_value())),
            Slot::Int(p) => f64::from(p.unmodulated_plain_value()),
            Slot::Float(p) => f64::from(p.unmodulated_plain_value()),
        }
    }

    fn set_plain(&self, value: f64) {
        // SAFETY: the setters only store into atomics and reset the (unused) smoother.
        unsafe {
            match self {
                Slot::Bool(p) => {
                    p._internal_set_plain_value(value >= 0.5);
                }
                Slot::Int(p) => {
                    p._internal_set_plain_value(value.round() as i32);
                }
                Slot::Float(p) => {
                    p._internal_set_plain_value(value as f32);
                }
            }
        }
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "on" | "true" | "1" => Some(true),
        "off" | "false" | "0" => Some(false),
        _ => None,
    }
}

fn parse_label(labels: &[&str], s: &str) -> Option<i32> {
    labels
        .iter()
        .position(|l| l.eq_ignore_ascii_case(s))
        .map(|i| i as i32)
}

/// `" BPM"`-style unit with the separating space nice-plug does not add; leaked once per distinct
/// unit so it can be `'static`.
fn spaced_unit(unit: &'static str) -> &'static str {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache
        .entry(unit)
        .or_insert_with(|| Box::leak(format!(" {unit}").into_boxed_str()))
}

fn group_of(spec: &ParamSpec) -> &'static str {
    match spec.id / 100 {
        1 => "Harmony",
        2 => "Pad",
        3 => "Bass",
        4 => "Arp",
        _ => "Triggers",
    }
}

/// MIDI learn state shared between the audio thread and the editor/state code. Everything here is
/// atomic, so the audio thread reads it without locks or allocation.
#[derive(Default)]
pub struct LearnHub {
    /// CC and Note On mappings to parameters, read by the audio thread.
    pub table: LearnTable,
    /// Arming and the captured source.
    pub shared: LearnShared,
    omni: AtomicBool,
    /// The mappings as loaded into `table`, for the editor and the saved state. Never touched by
    /// the audio thread (it may block).
    map: Mutex<LearnMap>,
}

impl LearnHub {
    /// Whether the channel of a mapping is ignored.
    pub fn omni(&self) -> bool {
        self.omni.load(Ordering::Relaxed)
    }

    pub fn set_omni(&self, omni: bool) {
        self.omni.store(omni, Ordering::Relaxed);
    }

    /// The settings that are saved with the project: omni and the mappings. The input port is an
    /// application setting and not part of the plugin state, so `input` is `None`.
    pub fn config(&self) -> LearnConfig {
        LearnConfig {
            omni: self.omni(),
            input: None,
            map: self.map.lock().map(|m| m.clone()).unwrap_or_default(),
        }
    }

    /// Replaces the settings: the audio thread uses the new table from its next message on.
    /// Call from the editor or state code, never from the audio thread.
    pub fn set_config(&self, config: &LearnConfig) {
        if let Ok(mut map) = self.map.lock() {
            map.clone_from(&config.map);
        }
        self.table.load(&config.map);
        self.set_omni(config.omni);
    }
}

/// All parameters of the plugin plus the seed, which only lives in the saved state, and the
/// editor settings saved with the project.
pub struct ImproParams {
    slots: Vec<Slot>,
    /// Rising edges of every trigger, one counter per [`PARAMS`] entry (unused for other kinds).
    fired: Box<[AtomicU64]>,
    /// Whether the host-visible value of each trigger was on when last polled.
    held: Box<[AtomicBool]>,
    seed: AtomicU64,
    /// A seed set in the editor that the builder has not taken yet.
    seed_requested: AtomicBool,
    /// Bumped before and after every [`ImproParams::apply_state`]: odd while a state is being
    /// pushed, so a reader can tell a whole new state from single parameter edits.
    generation: AtomicU64,
    /// Editor language, see [`lang_code`].
    lang: AtomicU8,
    /// Editor size in logical points as `f32` bits (width, height); 0 = the default size.
    editor_size: [AtomicU32; 2],
    learn: LearnHub,
}

impl Default for ImproParams {
    fn default() -> Self {
        let state = PluginState::default();
        Self {
            slots: PARAMS.iter().map(Slot::new).collect(),
            fired: PARAMS.iter().map(|_| AtomicU64::new(0)).collect(),
            held: PARAMS.iter().map(|_| AtomicBool::new(false)).collect(),
            seed: AtomicU64::new(state.setup.params.seed),
            seed_requested: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            lang: AtomicU8::new(lang_code(i18n::detect_from_env())),
            editor_size: [AtomicU32::new(0), AtomicU32::new(0)],
            learn: LearnHub::default(),
        }
    }
}

fn lang_code(lang: Lang) -> u8 {
    match lang {
        Lang::En => 0,
        Lang::Pl => 1,
    }
}

fn lang_of(code: u8) -> Lang {
    if code == 1 {
        Lang::Pl
    } else {
        Lang::En
    }
}

fn lang_name(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Pl => "pl",
    }
}

impl ImproParams {
    /// The current parameter values and seed as a [`PluginState`].
    pub fn snapshot(&self) -> PluginState {
        let mut state = PluginState::default();
        for (spec, slot) in PARAMS.iter().zip(&self.slots) {
            spec.set(&mut state, snapped(spec, slot.plain()));
        }
        state.setup.params.seed = self.seed();
        state
    }

    /// Pushes `state` into the host-visible parameters and the seed. Triggers are released.
    pub fn apply_state(&self, state: &PluginState) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        for (spec, slot) in PARAMS.iter().zip(&self.slots) {
            slot.set_plain(spec.get(state));
        }
        self.set_seed(state.setup.params.seed);
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Counter of loaded states; odd while [`ImproParams::apply_state`] runs.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Value of the parameter at `index` in [`PARAMS`], snapped like [`ImproParams::snapshot`].
    pub fn value(&self, index: usize) -> f64 {
        snapped(&PARAMS[index], self.slots[index].plain())
    }

    /// Counts a rising edge of the trigger at `index`, so the builder sees exactly one however
    /// short the pulse (real-time safe: one atomic add).
    pub fn fire(&self, index: usize) {
        self.fired[index].fetch_add(1, Ordering::Release);
    }

    /// Rising edges of the trigger at `index`: those counted by [`ImproParams::fire`] plus the
    /// off-to-on changes of the host-visible value seen since the last call. `None` for
    /// parameters that are not triggers.
    pub fn trigger_edges(&self, index: usize) -> Option<u64> {
        PARAMS[index].trigger_action()?;
        let on = self.slots[index].plain() >= 0.5;
        if on && !self.held[index].swap(true, Ordering::AcqRel) {
            self.fire(index);
        } else if !on {
            self.held[index].store(false, Ordering::Release);
        }
        Some(self.fired[index].load(Ordering::Acquire))
    }

    /// The MIDI learn state.
    pub fn learn(&self) -> &LearnHub {
        &self.learn
    }

    /// Audio-thread entry for a MIDI message: captures it while learn is armed, otherwise applies
    /// the mapped parameter change. The slot is written like a host change, without telling the
    /// host (the builder polls the slots and sees the new value). Does not allocate or block.
    pub fn apply_midi(&self, memory: &mut CcMemory, msg: &MidiMsg) {
        let hub = &self.learn;
        match process_message(&hub.table, &hub.shared, hub.omni(), memory, msg) {
            Some(Effect::SetParam { index, value }) => self.slots[index].set_plain(value),
            Some(Effect::Toggle { index }) => {
                let slot = &self.slots[index];
                slot.set_plain(if slot.plain() >= 0.5 { 0.0 } else { 1.0 });
            }
            Some(Effect::Fire { index }) => self.fire(index),
            Some(Effect::Act(_) | Effect::SetApp { .. }) | None => {}
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed.load(Ordering::Relaxed)
    }

    pub fn set_seed(&self, seed: u64) {
        self.seed.store(seed, Ordering::Relaxed);
    }

    /// A seed set in the editor: shown and saved at once, and passed on to the builder, which
    /// applies it like a parameter edit.
    pub fn request_seed(&self, seed: u64) {
        self.seed.store(seed, Ordering::Relaxed);
        self.seed_requested.store(true, Ordering::Release);
    }

    pub fn lang(&self) -> Lang {
        lang_of(self.lang.load(Ordering::Relaxed))
    }

    pub fn set_lang(&self, lang: Lang) {
        self.lang.store(lang_code(lang), Ordering::Relaxed);
    }

    /// Editor size in logical points saved with the project; `None` before the editor was resized.
    pub fn editor_size(&self) -> Option<(f32, f32)> {
        let [w, h] = self
            .editor_size
            .each_ref()
            .map(|a| f32::from_bits(a.load(Ordering::Relaxed)));
        (w.is_finite() && h.is_finite() && w >= 1.0 && h >= 1.0).then_some((w, h))
    }

    pub fn set_editor_size(&self, width: f32, height: f32) {
        self.editor_size[0].store(width.to_bits(), Ordering::Relaxed);
        self.editor_size[1].store(height.to_bits(), Ordering::Relaxed);
    }

    /// The parameter at `index` in [`PARAMS`].
    pub fn ptr(&self, index: usize) -> ParamPtr {
        self.slots[index].ptr()
    }

    /// The parameter with this table key.
    pub fn by_key(&self, key: &str) -> Option<ParamPtr> {
        PARAMS
            .iter()
            .position(|s| s.key == key)
            .map(|i| self.slots[i].ptr())
    }
}

/// What the builder thread polls ([`impro_plugin::sync`]); triggers are read as edge counts.
impl ParamSource for ImproParams {
    fn generation(&self) -> u64 {
        ImproParams::generation(self)
    }

    fn value(&self, index: usize) -> f64 {
        ImproParams::value(self, index)
    }

    fn seed(&self) -> u64 {
        ImproParams::seed(self)
    }

    fn set_seed(&self, seed: u64) {
        ImproParams::set_seed(self, seed)
    }

    fn snapshot(&self) -> PluginState {
        ImproParams::snapshot(self)
    }

    fn trigger_count(&self, index: usize) -> Option<u64> {
        self.trigger_edges(index)
    }

    fn take_seed_request(&self) -> Option<u64> {
        self.seed_requested
            .swap(false, Ordering::Acquire)
            .then(|| self.seed())
    }
}

// SAFETY: the slots are never moved or resized after construction, so the pointers handed to the
// wrapper stay valid as long as this object (kept in an `Arc` by the plugin) lives.
unsafe impl Params for ImproParams {
    fn param_map(&self) -> Vec<(String, ParamPtr, String)> {
        PARAMS
            .iter()
            .zip(&self.slots)
            .map(|(spec, slot)| (spec.key.to_string(), slot.ptr(), group_of(spec).to_string()))
            .collect()
    }

    fn serialize_fields(&self) -> BTreeMap<String, String> {
        let mut fields = BTreeMap::new();
        let blob = String::from_utf8_lossy(&self.snapshot().to_bytes()).into_owned();
        if let Ok(json) = serialize_field(&blob) {
            fields.insert(STATE_FIELD.to_string(), json);
        }
        if let Ok(json) = serialize_field(&lang_name(self.lang())) {
            fields.insert(LANG_FIELD.to_string(), json);
        }
        if let Some(size) = self.editor_size() {
            if let Ok(json) = serialize_field(&[size.0, size.1]) {
                fields.insert(SIZE_FIELD.to_string(), json);
            }
        }
        if let Ok(json) = serialize_field(&self.learn.config().to_text()) {
            fields.insert(LEARN_FIELD.to_string(), json);
        }
        fields
    }

    fn deserialize_fields(&self, serialized: &BTreeMap<String, String>) {
        let field = |key: &str| serialized.get(key).map(String::as_str);
        match field(LANG_FIELD)
            .and_then(|j| deserialize_field::<String>(j).ok())
            .as_deref()
        {
            Some("en") => self.set_lang(Lang::En),
            Some("pl") => self.set_lang(Lang::Pl),
            _ => {}
        }
        if let Some([w, h]) = field(SIZE_FIELD).and_then(|j| deserialize_field::<[f32; 2]>(j).ok())
        {
            self.set_editor_size(w, h);
        }
        // a state without the field (saved before MIDI learn existed) has no mappings
        let learn = field(LEARN_FIELD)
            .and_then(|j| deserialize_field::<String>(j).ok())
            .map(|text| LearnConfig::from_text(&text))
            .unwrap_or_default();
        self.learn.set_config(&learn);
        let Some(json) = serialized.get(STATE_FIELD) else {
            return;
        };
        let Ok(blob) = deserialize_field::<String>(json) else {
            return;
        };
        if let Ok(state) = PluginState::from_bytes(blob.as_bytes()) {
            self.apply_state(&state);
        }
    }
}
