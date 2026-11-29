//! Music theory and generator (pure functions, no I/O).

mod arp;
mod bass;
mod chord;
mod chord_spec;
mod gen;
mod key;
mod pad;
mod pitch;
mod progression;
mod rng;
mod scale;
mod voicing;

pub use arp::{
    render_arp, ArpConfig, ArpPattern, ArpRestart, ArpStep, CUSTOM_MAX, OCTAVES, RANDOM_LEN,
    RATCHETS,
};
pub use bass::{render_bass, BassConfig, BassNotes, BassTrigger};
pub use chord::{build_chord, chord_pitch_classes, chord_pool, invert, pad_window, ChordType};
pub use chord_spec::{ChordBody, ChordKind, ChordSpec, Func};
pub use gen::{generate_chords, to_steps, Ending, GenParams, Style};
pub use key::Key;
pub use pad::{render_pad, render_pad_progression, Lead, PadConfig, Voicing, MAX_VOICES};
pub use pitch::{Note, PitchClass};
pub use progression::{generate_progression, progression_chords, ChordStep};
pub use scale::Scale;
pub use voicing::{total_motion, voice_lead, voice_motion, voiced_progression, MAX_NOTE, MIN_NOTE};
