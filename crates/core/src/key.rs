use crate::{Note, PitchClass, Scale};

/// Key: root pitch class plus scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub root: PitchClass,
    pub scale: Scale,
}

impl Key {
    pub const fn new(root: PitchClass, scale: Scale) -> Self {
        Key { root, scale }
    }

    /// Shifts the root by `semitones`, keeping the scale.
    pub const fn transpose(self, semitones: i32) -> Self {
        Key {
            root: self.root.transpose(semitones),
            scale: self.scale,
        }
    }

    /// The same scale in all 12 keys, ordered by root 0-11.
    pub fn all_roots(scale: Scale) -> [Key; 12] {
        std::array::from_fn(|i| Key::new(PitchClass::new(i as u8), scale))
    }

    /// Pitch classes of the scale, starting at the root.
    pub fn pitch_classes(self) -> Vec<PitchClass> {
        self.scale
            .intervals()
            .iter()
            .map(|&i| self.root.transpose(i32::from(i)))
            .collect()
    }

    pub fn contains(self, pc: PitchClass) -> bool {
        let offset = (i32::from(pc.value()) - i32::from(self.root.value())).rem_euclid(12);
        self.scale
            .intervals()
            .iter()
            .any(|&i| i32::from(i) == offset)
    }

    /// Scale notes in ascending order whose MIDI number lies in `lo..=hi`.
    pub fn notes_in_range(self, lo: u8, hi: u8) -> Vec<Note> {
        (lo..=hi.min(127))
            .filter(|&m| self.contains(PitchClass::new(m)))
            .filter_map(Note::new)
            .collect()
    }

    /// One octave of the scale, from the root in `octave` (C4 = 60) upwards.
    /// Notes beyond MIDI range are omitted.
    pub fn octave_notes(self, octave: i32) -> Vec<Note> {
        (0..self.scale.len())
            .filter_map(|d| self.degree_note(d, octave))
            .collect()
    }

    /// Note of scale `degree` (0-based, 0 = root) with the root in `octave`.
    /// Degrees past the last one continue into higher octaves.
    /// `None` outside MIDI range.
    pub fn degree_note(self, degree: usize, octave: i32) -> Option<Note> {
        let ivs = self.scale.intervals();
        let extra = i32::try_from(degree / ivs.len()).ok()?;
        let root = Note::from_pitch_class(self.root, octave + extra)?;
        root.transpose(i32::from(ivs[degree % ivs.len()]))
    }

    /// Note with pitch class `pc` within the octave that starts at the root in `octave`
    /// (same octave convention as `degree_note`; offsets above the root are 0..=11).
    /// `None` outside MIDI range.
    pub fn pc_note(self, pc: PitchClass, octave: i32) -> Option<Note> {
        let offset = (i32::from(pc.value()) - i32::from(self.root.value())).rem_euclid(12);
        Note::from_pitch_class(self.root, octave)?.transpose(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcs(key: Key) -> Vec<u8> {
        key.pitch_classes().iter().map(|p| p.value()).collect()
    }

    fn midi(notes: Vec<Note>) -> Vec<u8> {
        notes.iter().map(|n| n.midi()).collect()
    }

    #[test]
    fn pc_note_matches_degree_note_for_scale_tones() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for octave in 2..=5 {
                    for (d, pc) in key.pitch_classes().into_iter().enumerate() {
                        assert_eq!(key.pc_note(pc, octave), key.degree_note(d, octave));
                    }
                }
            }
        }
        let c = Key::new(PitchClass::C, Scale::Major);
        assert_eq!(c.pc_note(PitchClass::new(1), 4).map(|n| n.midi()), Some(61));
        let a = Key::new(PitchClass::new(9), Scale::NaturalMinor);
        assert_eq!(a.pc_note(PitchClass::new(0), 4).map(|n| n.midi()), Some(72));
    }

    #[test]
    fn c_major_is_white_keys() {
        let key = Key::new(PitchClass::C, Scale::Major);
        assert_eq!(pcs(key), [0, 2, 4, 5, 7, 9, 11]);
        assert_eq!(midi(key.octave_notes(4)), [60, 62, 64, 65, 67, 69, 71]);
    }

    #[test]
    fn a_natural_minor_is_white_keys() {
        let key = Key::new(PitchClass::new(9), Scale::NaturalMinor);
        assert_eq!(pcs(key), [9, 11, 0, 2, 4, 5, 7]);
        assert_eq!(midi(key.octave_notes(4)), [69, 71, 72, 74, 76, 77, 79]);
    }

    #[test]
    fn modes_share_pitch_classes_with_parent_major() {
        let modes = [
            (0, Scale::Major),
            (2, Scale::Dorian),
            (4, Scale::Phrygian),
            (5, Scale::Lydian),
            (7, Scale::Mixolydian),
            (9, Scale::NaturalMinor),
            (11, Scale::Locrian),
        ];
        for (root, mode) in modes {
            let mut got = pcs(Key::new(PitchClass::new(root), mode));
            got.sort_unstable();
            assert_eq!(got, [0, 2, 4, 5, 7, 9, 11], "{mode:?}");
        }
    }

    #[test]
    fn degree_to_midi_wraps_octaves() {
        let key = Key::new(PitchClass::C, Scale::Major);
        assert_eq!(key.degree_note(0, 4).unwrap().midi(), 60);
        assert_eq!(key.degree_note(4, 4).unwrap().midi(), 67);
        assert_eq!(key.degree_note(7, 4).unwrap().midi(), 72);
        assert_eq!(key.degree_note(9, 4).unwrap().midi(), 76);
        assert_eq!(key.degree_note(0, 10), None);
    }

    #[test]
    fn range_listing_in_f_major() {
        let key = Key::new(PitchClass::new(5), Scale::Major);
        assert_eq!(
            midi(key.notes_in_range(60, 72)),
            [60, 62, 64, 65, 67, 69, 70, 72]
        );
        assert!(key.notes_in_range(120, 255).iter().all(|n| n.midi() <= 127));
    }

    #[test]
    fn transposes_to_all_twelve_keys() {
        let c = Key::new(PitchClass::C, Scale::Major);
        let base = pcs(c);
        for semis in 0..12u8 {
            let k = c.transpose(i32::from(semis));
            assert_eq!(k.root.value(), semis);
            let expected: Vec<u8> = base.iter().map(|p| (p + semis) % 12).collect();
            assert_eq!(pcs(k), expected);
        }
        for scale in Scale::ALL {
            let keys = Key::all_roots(scale);
            let roots: Vec<u8> = keys.iter().map(|k| k.root.value()).collect();
            assert_eq!(roots, (0..12).collect::<Vec<u8>>());
            assert!(keys.iter().all(|k| k.pitch_classes().len() == 7));
        }
        assert_eq!(c.transpose(-3).root.value(), 9);
    }
}
