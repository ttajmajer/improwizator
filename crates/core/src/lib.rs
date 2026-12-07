//! Music theory and generator (pure functions, no I/O).

mod arp;
mod bass;
mod chord;
mod chord_spec;
mod gen;
mod key;
pub mod label;
mod modulation;
mod pad;
mod pitch;
mod progression;
mod rng;
mod scale;
mod voicing;

pub use arp::{
    next_direction, render_arp, ArpConfig, ArpPattern, ArpRestart, ArpStep, CUSTOM_MAX, OCTAVES,
    PATTERN_1324, RANDOM_LEN, RATCHETS, RND_DIRECTIONS,
};
pub use bass::{render_bass, render_bass_chord, BassConfig, BassNotes, BassTrigger};
pub use chord::{build_chord, chord_pitch_classes, chord_pool, invert, pad_window, ChordType};
pub use chord_spec::{ChordBody, ChordKind, ChordSpec, Func};
pub use gen::{generate_chords, to_steps, Deco, Ending, GenParams, Style};
pub use key::Key;
pub use label::{progression_labels, ChordLabel};
pub use modulation::{
    bridge, bridge_labels, bridge_with_rule, cadence, key_hint, mode_offset, pivot, pre, relation,
    BridgeRule, Hint, Relation, MODE_OFFSET,
};
pub use pad::{
    render_pad, render_pad_chords, render_pad_progression, Lead, PadConfig, Voicing, MAX_VOICES,
};
pub use pitch::{Note, PitchClass};
pub use progression::{generate_progression, progression_chords, ChordStep};
pub use scale::Scale;
pub use voicing::{total_motion, voice_lead, voice_motion, voiced_progression, MAX_NOTE, MIN_NOTE};
