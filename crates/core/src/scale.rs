/// Scale as a set of ascending semitone offsets from the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scale {
    Major,
    NaturalMinor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Locrian,
}

impl Scale {
    pub const ALL: [Scale; 7] = [
        Scale::Major,
        Scale::NaturalMinor,
        Scale::Dorian,
        Scale::Phrygian,
        Scale::Lydian,
        Scale::Mixolydian,
        Scale::Locrian,
    ];

    /// Semitone offsets of each degree from the root, within one octave.
    pub const fn intervals(self) -> &'static [u8] {
        match self {
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::NaturalMinor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Scale::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::Locrian => &[0, 1, 3, 5, 6, 8, 10],
        }
    }

    /// Number of degrees.
    pub const fn len(self) -> usize {
        self.intervals().len()
    }

    pub const fn is_empty(self) -> bool {
        self.intervals().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scale_has_seven_degrees_and_intervals_sum_to_octave() {
        for scale in Scale::ALL {
            let iv = scale.intervals();
            assert_eq!(scale.len(), 7, "{scale:?}");
            assert_eq!(iv[0], 0);
            assert!(iv.windows(2).all(|w| w[0] < w[1]), "{scale:?}");
            let steps: u8 = iv.windows(2).map(|w| w[1] - w[0]).sum::<u8>() + (12 - iv[6]);
            assert_eq!(steps, 12, "{scale:?}");
        }
    }
}
