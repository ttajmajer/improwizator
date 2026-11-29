//! Per-scale harmonic data (G1: diatonic chords only). Degrees are 0-based (0 = I/i).
//!
//! Tables are plain data so the sound can be tuned without touching the algorithm.
//! Functions follow the scale's own logic, not major-key habits: the "bVII family" (Aeolian VII,
//! Dorian VII, Mixolydian bVII, Phrygian vii) counts as subdominant, and Phrygian/Locrian bII
//! counts as subdominant too, so modal progressions stay almost free of dominants.

use crate::{ChordType, Func, Scale};
use Func::{Dominant as D, Subdominant as S, Tonic as T};

/// Weight per scale degree (0 = never chosen).
pub(crate) type Weights = [u32; 7];

pub(crate) struct ModeProfile {
    pub scale: Scale,
    pub funcs: [Func; 7],
    /// How common a degree is within its function.
    pub weight: Weights,
    /// Perceived tension of the plain triad, 0..=4.
    pub tension: [u8; 7],
    /// First chord of a phrase that starts the progression (tonic-function degrees only).
    pub start: Weights,
    /// Open chords that end a phrase before the final one.
    pub half: Weights,
    /// Penultimate chord of an authentic closing (the last chord is the tonic).
    pub authentic: Weights,
    /// Penultimate chord of a plagal closing.
    pub plagal: Weights,
    /// Degrees that define the mode's sound.
    pub characteristic: [bool; 7],
    /// Short loops that start on the tonic and end on a non-tonic chord (modal style).
    pub vamps: &'static [&'static [usize]],
}

pub(crate) fn profile(scale: Scale) -> &'static ModeProfile {
    match scale {
        Scale::Major => &MAJOR,
        Scale::NaturalMinor => &AEOLIAN,
        Scale::Dorian => &DORIAN,
        Scale::Phrygian => &PHRYGIAN,
        Scale::Lydian => &LYDIAN,
        Scale::Mixolydian => &MIXOLYDIAN,
        Scale::Locrian => &LOCRIAN,
    }
}

const fn flags(on: &[usize]) -> [bool; 7] {
    let mut out = [false; 7];
    let mut i = 0;
    while i < on.len() {
        out[on[i]] = true;
        i += 1;
    }
    out
}

// I ii iii IV V vi vii°
static MAJOR: ModeProfile = ModeProfile {
    scale: Scale::Major,
    funcs: [T, S, T, S, D, T, D],
    weight: [10, 6, 3, 8, 13, 7, 2],
    tension: [0, 1, 1, 1, 2, 1, 3],
    start: [12, 0, 1, 0, 0, 3, 0],
    half: [0, 0, 0, 6, 10, 0, 0],
    authentic: [0, 0, 0, 0, 10, 0, 1],
    plagal: [0, 1, 0, 10, 0, 0, 0],
    characteristic: flags(&[]),
    vamps: &[&[0, 3], &[0, 5, 3], &[0, 3, 1, 3]],
};

// i ii° III iv v VI VII
static AEOLIAN: ModeProfile = ModeProfile {
    scale: Scale::NaturalMinor,
    funcs: [T, S, T, S, D, T, S],
    weight: [10, 2, 6, 8, 4, 7, 10],
    tension: [0, 3, 1, 1, 2, 1, 1],
    start: [12, 0, 1, 0, 0, 2, 0],
    half: [0, 0, 0, 2, 10, 0, 3],
    authentic: [0, 0, 0, 0, 7, 0, 8],
    plagal: [0, 1, 0, 10, 0, 0, 0],
    characteristic: flags(&[5, 6]),
    vamps: &[&[0, 6], &[0, 5, 6], &[0, 6, 5, 6], &[0, 3]],
};

// i ii III IV v vi° VII
static DORIAN: ModeProfile = ModeProfile {
    scale: Scale::Dorian,
    funcs: [T, S, T, S, D, D, S],
    weight: [10, 5, 5, 9, 4, 1, 8],
    tension: [0, 1, 1, 1, 2, 3, 1],
    start: [12, 0, 2, 0, 0, 0, 0],
    half: [0, 0, 0, 6, 6, 0, 4],
    authentic: [0, 0, 0, 0, 6, 0, 8],
    plagal: [0, 2, 0, 10, 0, 0, 0],
    characteristic: flags(&[3]),
    vamps: &[&[0, 3], &[0, 6, 3, 6], &[0, 1, 0, 3]],
};

// i II III iv v° VI vii
static PHRYGIAN: ModeProfile = ModeProfile {
    scale: Scale::Phrygian,
    funcs: [T, S, T, S, D, T, S],
    weight: [10, 9, 4, 6, 1, 6, 5],
    tension: [0, 2, 1, 1, 3, 1, 1],
    start: [12, 0, 2, 0, 0, 1, 0],
    half: [0, 8, 0, 5, 2, 0, 0],
    authentic: [0, 10, 0, 0, 2, 0, 4],
    plagal: [0, 0, 0, 10, 0, 3, 0],
    characteristic: flags(&[1]),
    vamps: &[&[0, 1], &[0, 1, 0, 6], &[0, 5, 6, 1]],
};

// I II iii #iv° V vi vii
static LYDIAN: ModeProfile = ModeProfile {
    scale: Scale::Lydian,
    funcs: [T, S, T, D, D, T, D],
    weight: [10, 8, 3, 1, 7, 6, 2],
    tension: [0, 1, 1, 3, 2, 1, 2],
    start: [12, 0, 1, 0, 0, 2, 0],
    half: [0, 8, 0, 0, 5, 0, 0],
    authentic: [0, 0, 0, 0, 8, 0, 2],
    plagal: [0, 10, 0, 0, 0, 0, 0],
    characteristic: flags(&[1]),
    vamps: &[&[0, 1], &[0, 1, 5, 1], &[0, 1, 2, 1]],
};

// I ii iii° IV v vi VII
static MIXOLYDIAN: ModeProfile = ModeProfile {
    scale: Scale::Mixolydian,
    funcs: [T, S, D, S, D, T, S],
    weight: [10, 5, 1, 8, 4, 6, 9],
    tension: [0, 1, 3, 1, 2, 1, 1],
    start: [12, 0, 0, 0, 0, 2, 0],
    half: [0, 0, 0, 4, 5, 0, 5],
    authentic: [0, 0, 0, 0, 6, 0, 9],
    plagal: [0, 0, 0, 10, 0, 0, 3],
    characteristic: flags(&[6]),
    vamps: &[&[0, 6], &[0, 6, 3, 6], &[0, 3, 6]],
};

// i° II iii iv V VI vii
static LOCRIAN: ModeProfile = ModeProfile {
    scale: Scale::Locrian,
    funcs: [T, S, T, S, D, T, S],
    weight: [14, 8, 5, 5, 3, 5, 5],
    tension: [1, 2, 1, 1, 3, 1, 1],
    start: [14, 0, 2, 0, 0, 1, 0],
    half: [0, 6, 0, 0, 4, 0, 5],
    authentic: [0, 10, 0, 0, 3, 0, 5],
    plagal: [0, 0, 0, 10, 0, 2, 0],
    characteristic: flags(&[1, 2]),
    vamps: &[&[0, 1], &[0, 1, 0, 6], &[0, 5, 2, 1]],
};

/// Semitones from the root of the chord on `degree` to its `k`-th stacked scale degree.
fn offset(scale: Scale, degree: usize, k: usize) -> u8 {
    let iv = scale.intervals();
    let d = degree + k;
    iv[d % 7] + 12 * (d / 7) as u8 - iv[degree % 7]
}

/// Whether `ty` built on `degree` sounds as intended (no b9 ninths, b6 sixths, sus on diminished...).
pub(crate) fn eligible(scale: Scale, degree: usize, ty: ChordType) -> bool {
    let o = |k| offset(scale, degree, k);
    let stable = o(4) == 7 && matches!(o(2), 3 | 4);
    match ty {
        ChordType::Triad | ChordType::Seventh => true,
        ChordType::Ninth => stable && matches!(o(6), 10 | 11) && o(8) == 14,
        ChordType::Sixth => stable && o(5) == 9,
        ChordType::Sus2 => stable && o(1) == 2,
        ChordType::Sus4 => stable && o(3) == 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_consistent() {
        for scale in Scale::ALL {
            let p = profile(scale);
            assert_eq!(p.scale, scale);
            for f in [T, S, D] {
                assert!(
                    (0..7).any(|d| p.funcs[d] == f && p.weight[d] > 0),
                    "{scale:?} {f:?}"
                );
            }
            for set in [p.start, p.half, p.authentic, p.plagal] {
                assert!(set.iter().any(|&w| w > 0));
                for (d, &w) in set.iter().enumerate() {
                    assert!(w == 0 || p.weight[d] > 0, "{scale:?} degree {d}");
                }
            }
            for d in 0..7 {
                assert!(p.start[d] == 0 || p.funcs[d] == T);
                assert!(p.tension[d] <= 4);
            }
            assert_eq!(p.authentic[0], 0);
            assert_eq!(p.plagal[0], 0);
            assert!(p
                .half
                .iter()
                .enumerate()
                .any(|(d, &w)| w > 0 && p.funcs[d] == D));
            for vamp in p.vamps {
                assert!(vamp.len() >= 2 && vamp.len() <= 4);
                assert_eq!(vamp[0], 0);
                assert_ne!(p.funcs[vamp[vamp.len() - 1]], T, "{scale:?} {vamp:?}");
                assert!(vamp.iter().all(|&d| p.weight[d] > 0));
                assert!(vamp.windows(2).all(|w| w[0] != w[1]));
            }
        }
    }

    #[test]
    fn eligibility_matches_known_chords() {
        use ChordType::*;
        // C major: Cmaj9, Fsus2, G7sus4 style stacks are fine, B° takes only a seventh.
        assert!(eligible(Scale::Major, 0, Ninth));
        assert!(eligible(Scale::Major, 3, Sixth));
        assert!(!eligible(Scale::Major, 6, Sus4));
        assert!(!eligible(Scale::Major, 6, Ninth));
        // Lydian I has a raised fourth: no sus4. Phrygian i has a b9: no ninth.
        assert!(!eligible(Scale::Lydian, 0, Sus4));
        assert!(!eligible(Scale::Phrygian, 0, Ninth));
        // Aeolian i has a b6, Dorian i a natural 6.
        assert!(!eligible(Scale::NaturalMinor, 0, Sixth));
        assert!(eligible(Scale::Dorian, 0, Sixth));
        for scale in Scale::ALL {
            for d in 0..7 {
                assert!(eligible(scale, d, Triad) && eligible(scale, d, Seventh));
            }
        }
    }
}
