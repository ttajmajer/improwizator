//! The table of host-automatable parameters.
//!
//! Every entry maps one user-facing setting to the plugin state ([`PluginState`]): a stable
//! numeric id, a stable string key (also the key of its line in the state blob), an English
//! display name, a kind with its range, the default and accessors.
//!
//! # Values
//!
//! A parameter value is a plain `f64`, never normalised:
//! * `Bool`: `0.0` or `1.0`;
//! * `Int`: the integer itself (a channel is 1-16, a gate is in thousandths of a step);
//! * `Enum`: the index into `labels`;
//! * `Float`: the value in its unit;
//! * `Trigger`: always reads `0.0`, writing has no effect on the state (see [`TriggerAction`]).
//!
//! [`ParamSpec::set`] rounds, clamps into the range and ignores non-finite input, so a host can
//! feed it anything. [`ParamSpec::normalize`] and [`ParamSpec::denormalize`] convert to and from
//! the 0..1 range hosts use.
//!
//! # Stability rules
//!
//! Ids and keys end up in host projects and saved blobs, so they are part of the file format:
//! * an id is never changed and never reused, even after its parameter is removed (a removed
//!   parameter leaves a gap; its key stays reserved too);
//! * a key is never renamed;
//! * the order of the `labels` of an `Enum` parameter is part of the format: new options are only
//!   appended;
//! * a range may be widened, never narrowed;
//! * ids are grouped by hundreds (harmony 1xx, pad 2xx, bass 3xx, arp 4xx, triggers 9xx); a new
//!   parameter takes the next free number of its group.
//!
//! # What is not a parameter
//!
//! The seed (64 bits do not fit a host parameter) and the output port of each part are saved in
//! the state blob only. A plugin has a single MIDI output, so there is no port selection; the
//! channel of each part stays.

use impro_core::{ChordType, Lead, Scale, Voicing, MAX_VOICES};
use impro_engine::{ChordBars, MAX_BPM, MIN_BPM};
use impro_model::accept::AcceptMode;
use impro_model::logic::{
    KeyChange, ENDINGS, MAX_BARS, MIN_BARS, PHRASE_MAX, PHRASE_MIN, SLIDER_MAX, STYLES,
};
use impro_model::logic_parts::{
    arp_patterns, ARP_POSITION_MAX, ARP_POSITION_MIN, ARP_RATES, BASS_NOTE_SETS, BASS_OCTAVE_MAX,
    BASS_OCTAVE_MIN, BASS_RHYTHMS, GATE_MAX, GATE_MIN, INVERSIONS, PAD_RHYTHMS, POSITION_MAX,
    POSITION_MIN,
};

use impro_core::{ArpRestart, BassTrigger};

use crate::state::PluginState;

/// What a parameter is and which values it takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamKind {
    /// Off (`0.0`) or on (`1.0`).
    Bool,
    /// Whole numbers `min..=max`.
    Int { min: i32, max: i32 },
    /// One of `labels`, the value is the index.
    Enum { labels: &'static [&'static str] },
    /// Continuous `min..=max` in `unit`.
    Float {
        min: f64,
        max: f64,
        unit: &'static str,
    },
    /// Momentary switch: fires on its rising edge, see [`TriggerAction`].
    Trigger,
}

/// What a trigger parameter does when it fires.
///
/// A trigger fires on its **rising edge**: the value goes from below `0.5` to `0.5` or above
/// (see [`is_rising_edge`]). Staying high does not repeat it, and the falling edge does nothing,
/// so a host lane that holds `1.0` fires once. The state never records a trigger: it reads `0.0`
/// and the blob does not contain it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerAction {
    /// Draw a new seed ([`PluginState::reseed`]) and regenerate the progression.
    RandomizeSeed,
    /// Send the waiting changes to the engine (what APPLY does in the `SequenceOnApply` mode).
    Apply,
    /// Jump to the next chord at the next bar (manual mode only).
    NextChord,
    /// Jump to chord `n` (0-based) at the next bar (manual mode only).
    Chord(u8),
}

impl TriggerAction {
    /// Number of trigger parameters.
    pub const COUNT: usize = 11;

    /// Position of this action among the triggers, `0..COUNT`.
    pub fn index(self) -> usize {
        match self {
            TriggerAction::RandomizeSeed => 0,
            TriggerAction::Apply => 1,
            TriggerAction::NextChord => 2,
            TriggerAction::Chord(n) => 3 + usize::from(n),
        }
    }
}

/// True when a trigger parameter goes from `previous` to `now` through its firing edge.
pub fn is_rising_edge(previous: f64, now: f64) -> bool {
    previous < 0.5 && now >= 0.5
}

/// One host-automatable parameter. Entries of [`PARAMS`] are the only instances.
#[derive(Clone, Copy)]
pub struct ParamSpec {
    /// Stable id, never reused (see the module documentation).
    pub id: u32,
    /// Stable key, e.g. `"pad.voices"`; the key of the parameter's line in the state blob.
    pub key: &'static str,
    /// English display name.
    pub name: &'static str,
    pub kind: ParamKind,
    /// Default value; equals what the application starts with.
    pub default: f64,
    get: fn(&PluginState) -> f64,
    set: fn(&mut PluginState, f64),
}

impl std::fmt::Debug for ParamSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParamSpec")
            .field("id", &self.id)
            .field("key", &self.key)
            .field("kind", &self.kind)
            .field("default", &self.default)
            .finish()
    }
}

impl ParamSpec {
    /// Current value in `state`.
    pub fn get(&self, state: &PluginState) -> f64 {
        (self.get)(state)
    }

    /// Writes `value` into `state`: rounded for discrete kinds, clamped into the range, ignored
    /// when not finite. Triggers do nothing here.
    pub fn set(&self, state: &mut PluginState, value: f64) {
        if value.is_finite() {
            (self.set)(state, value);
        }
    }

    /// `(lowest, highest)` value; `(0, 1)` for a trigger.
    pub fn range(&self) -> (f64, f64) {
        match self.kind {
            ParamKind::Bool | ParamKind::Trigger => (0.0, 1.0),
            ParamKind::Int { min, max } => (f64::from(min), f64::from(max)),
            ParamKind::Enum { labels } => (0.0, labels.len().saturating_sub(1) as f64),
            ParamKind::Float { min, max, .. } => (min, max),
        }
    }

    /// Number of distinct values; `0` for a continuous parameter.
    pub fn steps(&self) -> u32 {
        match self.kind {
            ParamKind::Float { .. } => 0,
            _ => {
                let (lo, hi) = self.range();
                (hi - lo) as u32 + 1
            }
        }
    }

    /// The value as a position in `0.0..=1.0`.
    pub fn normalize(&self, value: f64) -> f64 {
        let (lo, hi) = self.range();
        if hi > lo {
            ((value - lo) / (hi - lo)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The value at a position in `0.0..=1.0`, rounded for discrete kinds.
    pub fn denormalize(&self, position: f64) -> f64 {
        let (lo, hi) = self.range();
        let value = lo + position.clamp(0.0, 1.0) * (hi - lo);
        match self.kind {
            ParamKind::Float { .. } => value,
            _ => value.round(),
        }
    }

    /// Text for a host's parameter display.
    pub fn display(&self, value: f64) -> String {
        match self.kind {
            ParamKind::Bool => if value >= 0.5 { "On" } else { "Off" }.to_string(),
            ParamKind::Int { .. } => format!("{}", value.round() as i64),
            ParamKind::Enum { labels } => {
                let i = value.round().max(0.0) as usize;
                labels
                    .get(i)
                    .or(labels.last())
                    .copied()
                    .unwrap_or("")
                    .to_string()
            }
            ParamKind::Float { unit, .. } => format!("{value:.1} {unit}"),
            ParamKind::Trigger => String::new(),
        }
    }

    /// What this parameter does on its rising edge, `None` for everything but triggers.
    pub fn trigger_action(&self) -> Option<TriggerAction> {
        match self.id {
            TRIGGER_RANDOMIZE_SEED => Some(TriggerAction::RandomizeSeed),
            TRIGGER_APPLY => Some(TriggerAction::Apply),
            TRIGGER_NEXT_CHORD => Some(TriggerAction::NextChord),
            id @ TRIGGER_CHORD_1..=TRIGGER_CHORD_8 => {
                Some(TriggerAction::Chord((id - TRIGGER_CHORD_1) as u8))
            }
            _ => None,
        }
    }
}

/// Id of the trigger that draws a new seed.
pub const TRIGGER_RANDOMIZE_SEED: u32 = 900;
/// Id of the trigger that applies waiting changes.
pub const TRIGGER_APPLY: u32 = 901;
/// Id of the trigger that jumps to the next chord (manual mode).
pub const TRIGGER_NEXT_CHORD: u32 = 902;
/// Id of the trigger that jumps to the first chord; the next seven ids are chords 2-8.
pub const TRIGGER_CHORD_1: u32 = 903;
/// Id of the trigger that jumps to the eighth chord.
pub const TRIGGER_CHORD_8: u32 = 910;

/// The parameter with this id.
pub fn param_by_id(id: u32) -> Option<&'static ParamSpec> {
    PARAMS.iter().find(|p| p.id == id)
}

/// The parameter with this key.
pub fn param_by_key(key: &str) -> Option<&'static ParamSpec> {
    PARAMS.iter().find(|p| p.key == key)
}

/// Rounds `value` into `min..=max`.
fn to_int(value: f64, min: i32, max: i32) -> i32 {
    (value.round().clamp(f64::from(min), f64::from(max))) as i32
}

macro_rules! bool_param {
    ($id:expr, $key:expr, $name:expr, $default:expr, $s:ident => $place:expr) => {
        ParamSpec {
            id: $id,
            key: $key,
            name: $name,
            kind: ParamKind::Bool,
            default: $default as u8 as f64,
            get: |st: &PluginState| {
                let $s = st;
                f64::from(u8::from($place))
            },
            set: |st: &mut PluginState, v: f64| {
                let $s = st;
                $place = v >= 0.5;
            },
        }
    };
}

/// A bool that is not a plain field: `$get` reads it, `$set` (a statement using `$on`) writes it.
macro_rules! bool_map_param {
    ($id:expr, $key:expr, $name:expr, $default:expr, $s:ident => $get:expr, $on:ident => $set:expr) => {
        ParamSpec {
            id: $id,
            key: $key,
            name: $name,
            kind: ParamKind::Bool,
            default: $default as u8 as f64,
            get: |st: &PluginState| {
                let $s = st;
                f64::from(u8::from($get))
            },
            set: |st: &mut PluginState, v: f64| {
                let $s = st;
                let $on = v >= 0.5;
                $set;
            },
        }
    };
}

/// Integer stored in a field of type `$ty`; the parameter value is `field + $offset`.
macro_rules! int_param {
    ($id:expr, $key:expr, $name:expr, $min:expr, $max:expr, $default:expr, $ty:ty, $offset:expr,
     $s:ident => $place:expr) => {
        ParamSpec {
            id: $id,
            key: $key,
            name: $name,
            kind: ParamKind::Int {
                min: $min as i32,
                max: $max as i32,
            },
            default: $default as f64,
            get: |st: &PluginState| {
                let $s = st;
                ($place as i32 + $offset) as f64
            },
            set: |st: &mut PluginState, v: f64| {
                let $s = st;
                $place = (to_int(v, $min as i32, $max as i32) - $offset) as $ty;
            },
        }
    };
}

/// One of the `$values`, the parameter value is its index (`$default` when the field holds
/// something not on the list).
macro_rules! enum_param {
    ($id:expr, $key:expr, $name:expr, $labels:expr, $default:expr, $values:expr,
     $s:ident => $place:expr) => {
        ParamSpec {
            id: $id,
            key: $key,
            name: $name,
            kind: ParamKind::Enum { labels: $labels },
            default: $default as f64,
            get: |st: &PluginState| {
                let $s = st;
                let values = $values;
                values.iter().position(|x| *x == $place).unwrap_or($default) as f64
            },
            set: |st: &mut PluginState, v: f64| {
                let $s = st;
                let values = $values;
                let i = to_int(v, 0, ($labels).len() as i32 - 1) as usize;
                if let Some(x) = values.get(i) {
                    $place = *x;
                }
            },
        }
    };
}

const KEY_LABELS: &[&str] = &[
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const SCALE_LABELS: &[&str] = &[
    "Major",
    "Minor",
    "Dorian",
    "Phrygian",
    "Lydian",
    "Mixolydian",
    "Locrian",
];
const CHORD_BARS_LABELS: &[&str] = &["1 bar", "2 bars", "4 bars"];
const STYLE_LABELS: &[&str] = &["Classic", "Pop", "Modal"];
const ENDING_LABELS: &[&str] = &["Loop", "Authentic", "Plagal", "Half"];
const ACCEPT_LABELS: &[&str] = &["From bar", "From sequence", "From sequence + Apply"];
const KEY_CHANGE_LABELS: &[&str] = &["Jump", "Bridge"];
const CHORD_TYPE_LABELS: &[&str] = &["Triad", "Seventh", "Sus2", "Sus4", "Sixth", "Ninth"];
const SPREAD_LABELS: &[&str] = &["Close", "Open", "Wide"];
const INVERSION_LABELS: &[&str] = &["Auto", "Root", "1st", "2nd", "3rd"];
const PAD_RHYTHM_LABELS: &[&str] = &["Hold", "1 bar", "1/2", "1/4", "1/8"];
const BASS_RHYTHM_LABELS: &[&str] = &[
    "Hold", "1 bar", "1/2", "1/4", "1/8", "1/16", "1/8T", "1/16T",
];
const BASS_ROOT_LABELS: &[&str] = &["Key", "Chord"];
const BASS_NOTES_LABELS: &[&str] = &["1", "1+8", "1+5", "1+5+8"];
const ARP_RATE_LABELS: &[&str] = &["1/8", "1/16", "1/8T", "1/16T"];
const ARP_PATTERN_LABELS: &[&str] = &["Up", "Down", "Up-Down", "Random", "As chord", "1-3-2-4"];

macro_rules! chord_trigger {
    ($id:expr, $key:expr, $name:expr) => {
        ParamSpec {
            id: $id,
            key: $key,
            name: $name,
            kind: ParamKind::Trigger,
            default: 0.0,
            get: |_| 0.0,
            set: |_, _| {},
        }
    };
}

/// Every automatable parameter, in the order a host lists them.
pub static PARAMS: &[ParamSpec] = &[
    // Harmony.
    enum_param!(100, "key", "Key", KEY_LABELS, 0, &[0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        s => s.setup.params.root),
    enum_param!(101, "scale", "Scale", SCALE_LABELS, 0, &Scale::ALL, s => s.setup.params.scale),
    int_param!(102, "bars", "Chords in Progression", MIN_BARS, MAX_BARS, 8, usize, 0,
        s => s.setup.params.bars),
    enum_param!(103, "chord_bars", "Bars per Chord", CHORD_BARS_LABELS, 0,
        &[ChordBars::One, ChordBars::Two, ChordBars::Four], s => s.setup.params.chord_bars),
    ParamSpec {
        id: 104,
        key: "tempo_fallback",
        name: "Tempo (when host has none)",
        kind: ParamKind::Float {
            min: MIN_BPM,
            max: MAX_BPM,
            unit: "BPM",
        },
        default: 120.0,
        get: |st| st.setup.params.bpm,
        set: |st, v| st.setup.params.bpm = v.clamp(MIN_BPM, MAX_BPM),
    },
    enum_param!(105, "style", "Progression Style", STYLE_LABELS, 1, &STYLES,
        s => s.setup.params.style),
    int_param!(106, "complexity", "Complexity", 0, SLIDER_MAX, 3, u8, 0,
        s => s.setup.params.complexity),
    int_param!(107, "tension", "Tension", 0, SLIDER_MAX, 5, u8, 0, s => s.setup.params.tension),
    int_param!(108, "phrase", "Phrase Length (bars)", PHRASE_MIN, PHRASE_MAX, 4, u8, 0,
        s => s.setup.params.phrase_bars),
    enum_param!(109, "ending", "Phrase Ending", ENDING_LABELS, 0, &ENDINGS,
        s => s.setup.params.ending),
    enum_param!(110, "accept", "Apply Changes", ACCEPT_LABELS, 2, &AcceptMode::ALL,
        s => s.accept),
    bool_param!(111, "deco.secdom", "Secondary Dominants", false,
        s => s.setup.params.deco.secdom),
    bool_param!(112, "deco.borrow", "Borrowed Chords", false, s => s.setup.params.deco.borrow),
    bool_param!(113, "deco.tritone", "Tritone Substitution", false,
        s => s.setup.params.deco.tritone),
    bool_param!(114, "deco.slash", "Slash Bass", false, s => s.setup.params.deco.slash),
    bool_param!(115, "deco.pedal", "Pedal Bass", false, s => s.setup.params.deco.pedal),
    int_param!(116, "deco.amount", "Decoration Density", 0, 10, 5, u8, 0,
        s => s.setup.params.deco.amount),
    bool_param!(117, "manual", "Manual Chords", false, s => s.setup.params.manual),
    enum_param!(118, "key_change", "Key Change", KEY_CHANGE_LABELS, 0, &KeyChange::ALL,
        s => s.setup.params.key_change),
    // Pad.
    bool_param!(200, "pad.mute", "Pad Mute", false, s => s.setup.pad.muted),
    int_param!(201, "pad.velocity", "Pad Velocity", 1, 127, 85, u8, 0,
        s => s.setup.pad.velocity),
    int_param!(202, "pad.channel", "Pad Channel", 1, 16, 1, u8, 1, s => s.setup.pad.route.channel),
    enum_param!(203, "pad.rhythm", "Pad Rhythm", PAD_RHYTHM_LABELS, 1, &PAD_RHYTHMS,
        s => s.setup.pad.rhythm),
    int_param!(204, "pad.voices", "Pad Voices", 1, MAX_VOICES, 4, usize, 0,
        s => s.setup.pad.voices),
    int_param!(205, "pad.position", "Pad Position", POSITION_MIN, POSITION_MAX, 55, u8, 0,
        s => s.setup.pad.position),
    enum_param!(206, "pad.spread", "Pad Spread", SPREAD_LABELS, 0, &Voicing::ALL,
        s => s.setup.pad.voicing),
    bool_map_param!(207, "pad.smooth", "Pad Smooth", true,
        s => s.setup.pad.lead == Lead::Smooth,
        on => s.setup.pad.lead = if on { Lead::Smooth } else { Lead::Off }),
    enum_param!(208, "pad.inversion", "Pad Inversion", INVERSION_LABELS, 0, &INVERSIONS,
        s => s.setup.pad.inversion),
    enum_param!(209, "pad.chord_type", "Pad Chord Type", CHORD_TYPE_LABELS, 1, &ChordType::ALL,
        s => s.setup.pad.chord_type),
    bool_param!(210, "pad.follow", "Pad Follow Generator", true, s => s.setup.pad.follow),
    // Bass.
    bool_param!(300, "bass.mute", "Bass Mute", false, s => s.setup.bass.muted),
    int_param!(301, "bass.velocity", "Bass Velocity", 1, 127, 100, u8, 0,
        s => s.setup.bass.velocity),
    int_param!(302, "bass.gate", "Bass Gate (per mille of a step)", GATE_MIN, GATE_MAX, 600, u16,
        0, s => s.setup.bass.gate_permille),
    int_param!(303, "bass.channel", "Bass Channel", 1, 16, 2, u8, 1,
        s => s.setup.bass.route.channel),
    int_param!(304, "bass.octave", "Bass Octave", BASS_OCTAVE_MIN, BASS_OCTAVE_MAX, 2, i32, 0,
        s => s.setup.bass.octave),
    enum_param!(305, "bass.rhythm", "Bass Rhythm", BASS_RHYTHM_LABELS, 4, &BASS_RHYTHMS,
        s => s.setup.bass.rhythm),
    bool_param!(306, "bass.accent", "Bass Accent", true, s => s.setup.bass.accent),
    enum_param!(307, "bass.root", "Bass Root", BASS_ROOT_LABELS, 0,
        &[BassTrigger::Root, BassTrigger::Chord], s => s.setup.bass.trigger),
    enum_param!(308, "bass.notes", "Bass Notes", BASS_NOTES_LABELS, 0, &BASS_NOTE_SETS,
        s => s.setup.bass.notes),
    // Arp.
    bool_param!(400, "arp.mute", "Arp Mute", false, s => s.setup.arp.muted),
    int_param!(401, "arp.velocity", "Arp Velocity", 1, 127, 90, u8, 0, s => s.setup.arp.velocity),
    int_param!(402, "arp.gate", "Arp Gate (per mille of a step)", GATE_MIN, GATE_MAX, 500, u16, 0,
        s => s.setup.arp.gate_permille),
    int_param!(403, "arp.channel", "Arp Channel", 1, 16, 3, u8, 1, s => s.setup.arp.route.channel),
    int_param!(404, "arp.octaves", "Arp Octaves", 1, 4, 2, u8, 0, s => s.setup.arp.octaves),
    enum_param!(405, "arp.rate", "Arp Rate", ARP_RATE_LABELS, 1, &ARP_RATES,
        s => s.setup.arp.rate),
    enum_param!(406, "arp.pattern", "Arp Pattern", ARP_PATTERN_LABELS, 0, &arp_patterns(),
        s => s.setup.arp.pattern),
    int_param!(407, "arp.position", "Arp Position", ARP_POSITION_MIN, ARP_POSITION_MAX, 60, u8, 0,
        s => s.setup.arp.position),
    bool_param!(408, "arp.accent", "Arp Accent", true, s => s.setup.arp.accent),
    bool_map_param!(409, "arp.continuous", "Arp Continuous", false,
        s => s.setup.arp.restart == ArpRestart::Free,
        on => s.setup.arp.restart = if on { ArpRestart::Free } else { ArpRestart::PerChord }),
    int_param!(410, "arp.ratchet", "Arp Ratchet", 1, 4, 1, u8, 0, s => s.setup.arp.ratchet),
    bool_param!(411, "arp.rnd_dir", "Arp Random Direction", false, s => s.setup.arp.rnd_dir),
    // Triggers.
    ParamSpec {
        id: TRIGGER_RANDOMIZE_SEED,
        key: "trigger.randomize_seed",
        name: "Randomize Seed",
        kind: ParamKind::Trigger,
        default: 0.0,
        get: |_| 0.0,
        set: |_, _| {},
    },
    ParamSpec {
        id: TRIGGER_APPLY,
        key: "trigger.apply",
        name: "Apply",
        kind: ParamKind::Trigger,
        default: 0.0,
        get: |_| 0.0,
        set: |_, _| {},
    },
    ParamSpec {
        id: TRIGGER_NEXT_CHORD,
        key: "trigger.next_chord",
        name: "Next Chord",
        kind: ParamKind::Trigger,
        default: 0.0,
        get: |_| 0.0,
        set: |_, _| {},
    },
    chord_trigger!(903, "trigger.chord_1", "Jump to Chord 1"),
    chord_trigger!(904, "trigger.chord_2", "Jump to Chord 2"),
    chord_trigger!(905, "trigger.chord_3", "Jump to Chord 3"),
    chord_trigger!(906, "trigger.chord_4", "Jump to Chord 4"),
    chord_trigger!(907, "trigger.chord_5", "Jump to Chord 5"),
    chord_trigger!(908, "trigger.chord_6", "Jump to Chord 6"),
    chord_trigger!(909, "trigger.chord_7", "Jump to Chord 7"),
    chord_trigger!(910, "trigger.chord_8", "Jump to Chord 8"),
];
