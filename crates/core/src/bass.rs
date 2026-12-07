use crate::{ChordBody, ChordKind, ChordSpec, ChordType, Key, Note, PitchClass};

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

/// Bass notes for the diatonic chord on `degree` (0-based), see [`render_bass_chord`].
/// The chord type does not change the bass (it plays the root and fifth of the scale).
pub fn render_bass(
    key: Key,
    degree: usize,
    chord_type: ChordType,
    config: &BassConfig,
) -> Vec<Note> {
    render_bass_chord(key, &ChordSpec::scale(degree, chord_type), config)
}

/// Bass notes for `spec`, ascending without duplicates; notes outside MIDI range are omitted.
///
/// The anchor and the fifth depend on the trigger and the chord:
/// - [`BassTrigger::Root`]: the key root and scale degree 4 (the chord and its slash bass are ignored);
/// - `Chord`, `ChordBody::Scale` without slash bass: the degree note and degree + 4 in the scale
///   (so possibly a diminished fifth);
/// - `Chord`, `ChordBody::Fixed` without slash bass: the chord root (in the octave of `config`)
///   and the fifth of its kind: 6 semitones for Dim, HalfDim7 and Dim7, 8 for Aug, otherwise 7;
/// - `Chord` with a slash bass: the slash bass note (in the octave of `config`) and the chord's
///   fifth (pitch class as above) as the nearest note above it; the fifth is left out when it has
///   the bass's pitch class.
///
/// `BassNotes` then picks anchor / anchor + octave / anchor + fifth / anchor + fifth + octave,
/// where the octave is always the anchor raised by 12.
pub fn render_bass_chord(key: Key, spec: &ChordSpec, config: &BassConfig) -> Vec<Note> {
    let octave_of = config.octave;
    let (anchor, fifth) = match (config.trigger, spec.body, spec.bass) {
        (BassTrigger::Root, _, _) => (key.degree_note(0, octave_of), key.degree_note(4, octave_of)),
        (BassTrigger::Chord, ChordBody::Scale { degree, .. }, None) => (
            key.degree_note(degree, octave_of),
            key.degree_note(degree + 4, octave_of),
        ),
        (BassTrigger::Chord, ChordBody::Fixed { kind, .. }, None) => {
            let root = key.pc_note(spec.root_pitch_class(key), octave_of);
            (root, root.and_then(|n| n.transpose(fifth_interval(kind))))
        }
        (BassTrigger::Chord, _, Some(_)) => {
            let bass_pc = spec.bass_pitch_class(key);
            let bass = key.pc_note(bass_pc, octave_of);
            let fifth_pc = chord_fifth(key, spec);
            let up = (i32::from(fifth_pc.value()) - i32::from(bass_pc.value())).rem_euclid(12);
            let fifth = if up == 0 {
                None
            } else {
                bass.and_then(|n| n.transpose(up))
            };
            (bass, fifth)
        }
    };
    let octave = anchor.and_then(|n| n.transpose(12));
    let picked: [Option<Note>; 3] = match config.notes {
        BassNotes::Root => [anchor, None, None],
        BassNotes::RootOct => [anchor, octave, None],
        BassNotes::RootFifth => [anchor, fifth, None],
        BassNotes::RootFifthOct => [anchor, fifth, octave],
    };
    let mut out: Vec<Note> = picked.into_iter().flatten().collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Semitones from the root to the fifth of `kind`.
const fn fifth_interval(kind: ChordKind) -> i32 {
    match kind {
        ChordKind::Dim | ChordKind::HalfDim7 | ChordKind::Dim7 => 6,
        ChordKind::Aug => 8,
        _ => 7,
    }
}

/// Pitch class of the chord's fifth: scale degree + 4 for `Scale`, [`fifth_interval`] for `Fixed`.
fn chord_fifth(key: Key, spec: &ChordSpec) -> PitchClass {
    match spec.body {
        ChordBody::Scale { degree, .. } => {
            let ivs = key.scale.intervals();
            key.root.transpose(i32::from(ivs[(degree + 4) % ivs.len()]))
        }
        ChordBody::Fixed { kind, .. } => spec.root_pitch_class(key).transpose(fifth_interval(kind)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scale;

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

    /// The renderer before chord specs existed, kept as the reference for diatonic chords.
    fn reference(key: Key, degree: usize, config: &BassConfig) -> Vec<Note> {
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

    const ALL_NOTES: [BassNotes; 4] = [
        BassNotes::Root,
        BassNotes::RootOct,
        BassNotes::RootFifth,
        BassNotes::RootFifthOct,
    ];

    #[test]
    fn scale_specs_match_the_reference_bit_for_bit() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..9 {
                    for ty in ChordType::ALL {
                        for trigger in [BassTrigger::Root, BassTrigger::Chord] {
                            for notes in ALL_NOTES {
                                for octave in [-1, 0, 2, 4, 9, 10] {
                                    let c = BassConfig {
                                        trigger,
                                        octave,
                                        notes,
                                    };
                                    let spec = ChordSpec::scale(degree, ty);
                                    assert_eq!(
                                        render_bass_chord(key, &spec, &c),
                                        reference(key, degree, &c)
                                    );
                                    assert_eq!(
                                        render_bass(key, degree, ty, &c),
                                        reference(key, degree, &c)
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fixed_chord_plays_its_root_and_fifth() {
        let c = cfg(BassTrigger::Chord, BassNotes::RootFifthOct);
        let a7 = ChordSpec::fixed(9, ChordKind::Dom7);
        // A2 E3 A3
        assert_eq!(midi(&render_bass_chord(c_major(), &a7, &c)), [45, 52, 57]);
        let dim = ChordSpec::fixed(1, ChordKind::Dim);
        let got = render_bass_chord(c_major(), &dim, &c);
        assert_eq!(got[0].midi(), 37);
        assert_eq!(got[1].midi() - got[0].midi(), 6);
        for kind in [ChordKind::HalfDim7, ChordKind::Dim7] {
            let got = render_bass_chord(c_major(), &ChordSpec::fixed(1, kind), &c);
            assert_eq!(got[1].midi() - got[0].midi(), 6);
        }
        let aug = ChordSpec::fixed(8, ChordKind::Aug);
        let got = render_bass_chord(c_major(), &aug, &c);
        assert_eq!(got[0].midi(), 44);
        assert_eq!(got[1].midi() - got[0].midi(), 8);
    }

    #[test]
    fn fixed_on_a_scale_tone_equals_the_diatonic_bass() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                let ivs = key.scale.intervals();
                for (degree, &iv) in ivs.iter().enumerate() {
                    let kind = ChordSpec::scale(degree, ChordType::Triad);
                    let fifth = chord_fifth(key, &kind);
                    let up =
                        (i32::from(fifth.value()) - i32::from(key.root.value()) - i32::from(iv))
                            .rem_euclid(12);
                    let k = match up {
                        6 => ChordKind::Dim,
                        8 => ChordKind::Aug,
                        _ => ChordKind::Maj,
                    };
                    for notes in ALL_NOTES {
                        let c = cfg(BassTrigger::Chord, notes);
                        assert_eq!(
                            render_bass_chord(key, &ChordSpec::fixed(iv, k), &c),
                            render_bass(key, degree, ChordType::Triad, &c)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn slash_bass_starts_on_the_bass_note() {
        // C/E in C major: E2, then G2 (the fifth above the bass), octave E3
        let c_over_e = ChordSpec::scale(0, ChordType::Triad).with_bass(4);
        let c = cfg(BassTrigger::Chord, BassNotes::RootFifthOct);
        assert_eq!(
            midi(&render_bass_chord(c_major(), &c_over_e, &c)),
            [40, 43, 52]
        );
        let c1 = cfg(BassTrigger::Chord, BassNotes::Root);
        assert_eq!(midi(&render_bass_chord(c_major(), &c_over_e, &c1)), [40]);
        // pedal G/C: C2, D2 (fifth of G), C3
        let g_over_c = ChordSpec::fixed(7, ChordKind::Maj).with_bass(0);
        assert_eq!(midi(&render_bass_chord(c_major(), &g_over_c, &c1)), [36]);
        assert_eq!(
            midi(&render_bass_chord(c_major(), &g_over_c, &c)),
            [36, 38, 48]
        );
        // fifth in the bass (C/G): the fifth coincides with the bass and is left out
        let c_over_g = ChordSpec::fixed(0, ChordKind::Maj).with_bass(7);
        assert_eq!(midi(&render_bass_chord(c_major(), &c_over_g, &c)), [43, 55]);
        // bass equal to the root behaves like no slash bass
        let c_over_c = ChordSpec::fixed(9, ChordKind::Min7).with_bass(9);
        for notes in ALL_NOTES {
            let c = cfg(BassTrigger::Chord, notes);
            assert_eq!(
                render_bass_chord(c_major(), &c_over_c, &c),
                render_bass_chord(c_major(), &ChordSpec::fixed(9, ChordKind::Min7), &c)
            );
        }
    }

    #[test]
    fn root_trigger_ignores_fixed_chords_and_slash_bass() {
        for notes in ALL_NOTES {
            let c = cfg(BassTrigger::Root, notes);
            let want = render_bass(c_major(), 0, ChordType::Triad, &c);
            for spec in [
                ChordSpec::fixed(9, ChordKind::Dom7),
                ChordSpec::scale(0, ChordType::Triad).with_bass(4),
                ChordSpec::fixed(7, ChordKind::Maj).with_bass(0),
            ] {
                assert_eq!(render_bass_chord(c_major(), &spec, &c), want);
            }
        }
    }
}
