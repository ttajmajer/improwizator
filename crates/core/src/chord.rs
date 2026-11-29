use crate::{Key, Note, PitchClass};

/// Diatonic chord type: scale-degree offsets stacked above the chord root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChordType {
    Triad,
    Seventh,
    Sus2,
    Sus4,
    Sixth,
    Ninth,
}

impl ChordType {
    pub const ALL: [ChordType; 6] = [
        ChordType::Triad,
        ChordType::Seventh,
        ChordType::Sus2,
        ChordType::Sus4,
        ChordType::Sixth,
        ChordType::Ninth,
    ];

    /// Offsets in scale degrees from the chord root. Always in the scale, as they count degrees.
    /// Sus2, Sus4, Sixth and Ninth are our own definitions.
    pub const fn offsets(self) -> &'static [usize] {
        match self {
            ChordType::Triad => &[0, 2, 4],
            ChordType::Seventh => &[0, 2, 4, 6],
            ChordType::Sus2 => &[0, 1, 4],
            ChordType::Sus4 => &[0, 3, 4],
            ChordType::Sixth => &[0, 2, 4, 5],
            ChordType::Ninth => &[0, 2, 4, 6, 8],
        }
    }
}

/// Builds the chord on `degree` (0-based) with the key root in `octave`, ascending.
/// `None` if any note leaves the MIDI range.
pub fn build_chord(key: Key, degree: usize, octave: i32, ty: ChordType) -> Option<Vec<Note>> {
    ty.offsets()
        .iter()
        .map(|&off| key.degree_note(degree + off, octave))
        .collect()
}

/// Inversion `n` (0 = root position): the lowest `n` notes move up an octave each.
/// `notes` must be ascending. `None` if `n >= notes.len()` or a note leaves MIDI range.
pub fn invert(notes: &[Note], n: usize) -> Option<Vec<Note>> {
    if n >= notes.len() {
        return None;
    }
    let mut out: Vec<Note> = notes[n..].to_vec();
    for note in &notes[..n] {
        out.push(note.transpose(12)?);
    }
    Some(out)
}

/// Pitch classes of the chord on `degree` (0-based), in chord order.
pub fn chord_pitch_classes(key: Key, degree: usize, ty: ChordType) -> Vec<PitchClass> {
    let ivs = key.scale.intervals();
    ty.offsets()
        .iter()
        .map(|&off| {
            let d = degree + off;
            key.root.transpose(i32::from(ivs[d % ivs.len()]))
        })
        .collect()
}

/// Pool: chord pitch classes in every octave (MIDI 0-127), ascending.
pub fn chord_pool(key: Key, degree: usize, ty: ChordType) -> Vec<Note> {
    let pcs = chord_pitch_classes(key, degree, ty);
    (0..=127u8)
        .filter(|&m| pcs.contains(&PitchClass::new(m)))
        .filter_map(Note::new)
        .collect()
}

/// Pad window: `range` consecutive pool notes starting at the first note >= `position`.
pub fn pad_window(pool: &[Note], position: u8, range: usize) -> Vec<Note> {
    pool.iter()
        .copied()
        .skip_while(|n| n.midi() < position)
        .take(range)
        .collect()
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

    fn pcs(notes: &[Note]) -> Vec<u8> {
        notes.iter().map(|n| n.pitch_class().value()).collect()
    }

    #[test]
    fn tonic_triad_in_c_major() {
        let c = build_chord(c_major(), 0, 4, ChordType::Triad).unwrap();
        assert_eq!(midi(&c), [60, 64, 67]);
    }

    #[test]
    fn leading_tone_triad_is_b_d_f() {
        let c = build_chord(c_major(), 6, 4, ChordType::Triad).unwrap();
        assert_eq!(pcs(&c), [11, 2, 5]);
        assert_eq!(midi(&c), [71, 74, 77]);
    }

    #[test]
    fn diatonic_sevenths() {
        let imaj7 = build_chord(c_major(), 0, 4, ChordType::Seventh).unwrap();
        assert_eq!(midi(&imaj7), [60, 64, 67, 71]);
        let v7 = build_chord(c_major(), 4, 4, ChordType::Seventh).unwrap();
        assert_eq!(midi(&v7), [67, 71, 74, 77]);
    }

    #[test]
    fn out_of_range_is_none() {
        assert_eq!(build_chord(c_major(), 0, 10, ChordType::Triad), None);
    }

    #[test]
    fn inversions_keep_pitch_classes() {
        let c = build_chord(c_major(), 0, 4, ChordType::Seventh).unwrap();
        let mut base = pcs(&c);
        base.sort_unstable();
        for n in 0..c.len() {
            let inv = invert(&c, n).unwrap();
            assert!(inv.windows(2).all(|w| w[0] < w[1]));
            let mut got = pcs(&inv);
            got.sort_unstable();
            assert_eq!(got, base, "inversion {n}");
        }
        assert_eq!(midi(&invert(&c, 1).unwrap()), [64, 67, 71, 72]);
        assert_eq!(invert(&c, c.len()), None);
    }

    #[test]
    fn all_chords_stay_in_scale() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for ty in ChordType::ALL {
                        let chord = build_chord(key, degree, 3, ty).unwrap();
                        assert!(chord.iter().all(|n| key.contains(n.pitch_class())));
                        assert!(chord_pool(key, degree, ty)
                            .iter()
                            .all(|n| key.contains(n.pitch_class())));
                    }
                }
            }
        }
    }

    #[test]
    fn new_chord_types_have_expected_size_and_stay_in_scale() {
        let sizes = [
            (ChordType::Sus2, 3),
            (ChordType::Sus4, 3),
            (ChordType::Sixth, 4),
            (ChordType::Ninth, 5),
        ];
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for (ty, len) in sizes {
                        let chord = build_chord(key, degree, 3, ty).unwrap();
                        assert_eq!(chord.len(), len, "{ty:?}");
                        assert!(chord.windows(2).all(|w| w[0] < w[1]));
                        assert!(chord.iter().all(|n| key.contains(n.pitch_class())));
                        let pcs = chord_pitch_classes(key, degree, ty);
                        assert_eq!(pcs.len(), len);
                        assert!(pcs.iter().all(|&p| key.contains(p)));
                        let pool = chord_pool(key, degree, ty);
                        assert!(pool.iter().all(|n| key.contains(n.pitch_class())));
                        assert!(pool.iter().all(|n| pcs.contains(&n.pitch_class())));
                    }
                }
            }
        }
    }

    #[test]
    fn new_chord_types_in_c_major() {
        let m = |ty| midi(&build_chord(c_major(), 0, 4, ty).unwrap());
        assert_eq!(m(ChordType::Sus2), [60, 62, 67]);
        assert_eq!(m(ChordType::Sus4), [60, 65, 67]);
        assert_eq!(m(ChordType::Sixth), [60, 64, 67, 69]);
        assert_eq!(m(ChordType::Ninth), [60, 64, 67, 71, 74]);
    }

    #[test]
    fn all_lists_every_type_once() {
        let unique: std::collections::HashSet<_> = ChordType::ALL.into_iter().collect();
        assert_eq!(unique.len(), 6);
        assert_eq!(ChordType::ALL[0], ChordType::Triad);
    }

    #[test]
    fn pad_windows_f_major_examples() {
        let f = Key::new(PitchClass::new(5), Scale::Major);
        let pool = chord_pool(f, 0, ChordType::Triad);
        assert_eq!(midi(&pad_window(&pool, 41, 5)), [41, 45, 48, 53, 57]);
        assert_eq!(midi(&pad_window(&pool, 48, 3)), [48, 53, 57]);
        assert!(pad_window(&pool, 127, 3).is_empty());
    }
}
