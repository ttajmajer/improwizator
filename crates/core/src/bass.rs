use crate::{ChordType, Key, Note};

/// Which note anchors the bass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BassTrigger {
    /// Root of the key.
    Root,
    /// Root of the current chord.
    Chord,
}

/// Set of notes the bass plays above its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BassNotes {
    Root,
    /// Root and the octave above.
    RootOct,
    /// Root and the fifth (scale degree + 4, so possibly diminished).
    RootFifth,
    /// Root, fifth and the octave above the root.
    RootFifthOct,
}

/// Note selection for the bass part (timing and rhythm live in `midi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BassConfig {
    pub trigger: BassTrigger,
    /// Octave of the anchor note (C4 = 60).
    pub octave: i32,
    pub notes: BassNotes,
}

impl Default for BassConfig {
    fn default() -> Self {
        BassConfig {
            trigger: BassTrigger::Root,
            octave: 2,
            notes: BassNotes::Root,
        }
    }
}

/// Bass notes for the chord on `degree` (0-based), ascending without duplicates.
/// The chord type does not change the bass (it plays the root and fifth of the
/// scale). Notes outside MIDI range are omitted.
pub fn render_bass(
    key: Key,
    degree: usize,
    _chord_type: ChordType,
    config: &BassConfig,
) -> Vec<Note> {
    let base = match config.trigger {
        BassTrigger::Root => 0,
        BassTrigger::Chord => degree,
    };
    let root = key.degree_note(base, config.octave);
    let fifth = key.degree_note(base + 4, config.octave);
    let octave = root.and_then(|n| n.transpose(12));
    let picked: [Option<Note>; 3] = match config.notes {
        BassNotes::Root => [root, None, None],
        BassNotes::RootOct => [root, octave, None],
        BassNotes::RootFifth => [root, fifth, None],
        BassNotes::RootFifthOct => [root, fifth, octave],
    };
    let mut out: Vec<Note> = picked.into_iter().flatten().collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PitchClass, Scale};

    fn c_major() -> Key {
        Key::new(PitchClass::C, Scale::Major)
    }

    fn midi(notes: &[Note]) -> Vec<u8> {
        notes.iter().map(|n| n.midi()).collect()
    }

    fn cfg(trigger: BassTrigger, notes: BassNotes) -> BassConfig {
        BassConfig {
            trigger,
            octave: 2,
            notes,
        }
    }

    #[test]
    fn root_in_octave_two_is_c2() {
        let got = render_bass(c_major(), 0, ChordType::Triad, &BassConfig::default());
        assert_eq!(midi(&got), [36]);
    }

    #[test]
    fn root_trigger_ignores_degree() {
        let c = cfg(BassTrigger::Root, BassNotes::Root);
        let got = render_bass(c_major(), 4, ChordType::Triad, &c);
        assert_eq!(midi(&got), [36]);
    }

    #[test]
    fn chord_trigger_on_fifth_degree_is_g2() {
        let c = cfg(BassTrigger::Chord, BassNotes::Root);
        let got = render_bass(c_major(), 4, ChordType::Triad, &c);
        assert_eq!(midi(&got), [43]);
    }

    #[test]
    fn root_oct_adds_octave() {
        let c = cfg(BassTrigger::Root, BassNotes::RootOct);
        let got = render_bass(c_major(), 0, ChordType::Triad, &c);
        assert_eq!(midi(&got), [36, 48]);
    }

    #[test]
    fn root_fifth_and_fifth_oct() {
        let c = cfg(BassTrigger::Root, BassNotes::RootFifth);
        assert_eq!(
            midi(&render_bass(c_major(), 0, ChordType::Triad, &c)),
            [36, 43]
        );
        let c = cfg(BassTrigger::Root, BassNotes::RootFifthOct);
        assert_eq!(
            midi(&render_bass(c_major(), 0, ChordType::Triad, &c)),
            [36, 43, 48]
        );
    }

    #[test]
    fn locrian_fifth_is_diminished() {
        let key = Key::new(PitchClass::C, Scale::Locrian);
        let c = cfg(BassTrigger::Root, BassNotes::RootFifth);
        let got = render_bass(key, 0, ChordType::Triad, &c);
        assert_eq!(got[1].midi() - got[0].midi(), 6);
    }

    #[test]
    fn all_notes_in_scale_and_midi_range_and_deterministic() {
        let kinds = [
            BassNotes::Root,
            BassNotes::RootOct,
            BassNotes::RootFifth,
            BassNotes::RootFifthOct,
        ];
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for notes in kinds {
                        let c = cfg(BassTrigger::Chord, notes);
                        let a = render_bass(key, degree, ChordType::Triad, &c);
                        assert_eq!(a, render_bass(key, degree, ChordType::Seventh, &c));
                        assert!(!a.is_empty());
                        assert!(a.windows(2).all(|w| w[0] < w[1]));
                        assert!(a
                            .iter()
                            .all(|n| n.midi() <= 127 && key.contains(n.pitch_class())));
                    }
                }
            }
        }
    }

    #[test]
    fn out_of_range_notes_are_omitted() {
        let c = BassConfig {
            trigger: BassTrigger::Root,
            octave: 9,
            notes: BassNotes::RootFifthOct,
        };
        let got = render_bass(c_major(), 0, ChordType::Triad, &c);
        assert_eq!(midi(&got), [120, 127]);
        let c = BassConfig { octave: 20, ..c };
        assert!(render_bass(c_major(), 0, ChordType::Triad, &c).is_empty());
    }
}
