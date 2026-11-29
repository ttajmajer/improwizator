/// Pitch class 0-11 (0 = C), always normalised modulo 12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PitchClass(u8);

impl PitchClass {
    pub const C: PitchClass = PitchClass(0);

    /// Wraps any value into 0-11.
    pub const fn new(value: u8) -> Self {
        PitchClass(value % 12)
    }

    pub const fn value(self) -> u8 {
        self.0
    }

    /// Shifts by a signed number of semitones, wrapping around the octave.
    pub const fn transpose(self, semitones: i32) -> Self {
        PitchClass((self.0 as i32 + semitones).rem_euclid(12) as u8)
    }
}

/// MIDI note number 0-127 (60 = C4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Note(u8);

impl Note {
    /// Returns `None` for values above 127.
    pub const fn new(midi: u8) -> Option<Self> {
        if midi <= 127 {
            Some(Note(midi))
        } else {
            None
        }
    }

    /// Note of the given pitch class in `octave` (C4 = 60, so C-1 = 0).
    /// `None` when outside the MIDI range.
    pub fn from_pitch_class(pc: PitchClass, octave: i32) -> Option<Self> {
        let midi = 12 * (octave + 1) + i32::from(pc.value());
        u8::try_from(midi).ok().and_then(Note::new)
    }

    pub const fn midi(self) -> u8 {
        self.0
    }

    pub const fn pitch_class(self) -> PitchClass {
        PitchClass(self.0 % 12)
    }

    /// Octave number (C4 = 60 is octave 4).
    pub const fn octave(self) -> i32 {
        (self.0 / 12) as i32 - 1
    }

    /// `None` when the result leaves 0-127.
    pub fn transpose(self, semitones: i32) -> Option<Self> {
        u8::try_from(i32::from(self.0) + semitones)
            .ok()
            .and_then(Note::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_class_wraps() {
        assert_eq!(PitchClass::new(14).value(), 2);
        assert_eq!(PitchClass::new(0).transpose(-1).value(), 11);
        assert_eq!(PitchClass::new(11).transpose(1), PitchClass::C);
    }

    #[test]
    fn note_conversions() {
        let c4 = Note::from_pitch_class(PitchClass::C, 4).unwrap();
        assert_eq!(c4.midi(), 60);
        assert_eq!(c4.octave(), 4);
        assert_eq!(Note::new(61).unwrap().pitch_class().value(), 1);
        assert_eq!(Note::new(128), None);
        assert_eq!(Note::from_pitch_class(PitchClass::C, -2), None);
        assert_eq!(Note::new(127).unwrap().transpose(1), None);
        assert_eq!(Note::new(0).unwrap().transpose(-1), None);
        assert_eq!(c4.transpose(7).unwrap().midi(), 67);
    }
}
