//! Seeded chord progression generator (pure, deterministic, no I/O).
//!
//! Rules (degrees are 0-based; I = 0, ii = 1, ... vii = 6):
//! - The progression starts on a degree drawn from a start table that strongly favours I
//!   (IV and vi are possible).
//! - Each next degree is drawn from a weighted transition table following harmonic function:
//!   tonic (I, iii, vi) -> subdominant (ii, IV) -> dominant (V, vii) -> tonic.
//!   Preferred moves: V -> I, vii -> I, ii -> V, IV -> V, vi -> ii/IV, iii -> vi.
//! - The same degree never occurs twice in a row (every table has a zero diagonal),
//!   except trivially for N = 1 where there is a single chord.
//! - Every step uses the requested [`ChordType`]. Degrees are diatonic, so all chords stay
//!   within the key's scale for any of the 7-note scales.
//! - Randomness comes from a small built-in SplitMix64 PRNG: the same input gives the same output.

use crate::rng::SplitMix64;
use crate::{build_chord, ChordType, Key, Note};

/// One bar of a progression: scale degree (0-based) and chord type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChordStep {
    pub degree: usize,
    pub chord_type: ChordType,
}

const DEGREES: usize = 7;

/// Weights for the first chord.
const START: [u32; DEGREES] = [12, 0, 0, 2, 0, 2, 0];

/// `TRANSITIONS[from][to]` weights; zero diagonal forbids immediate repeats.
const TRANSITIONS: [[u32; DEGREES]; DEGREES] = [
    [0, 3, 1, 4, 4, 2, 0], // I   -> ii IV V favoured
    [1, 0, 0, 1, 6, 1, 1], // ii  -> V
    [1, 2, 0, 3, 0, 4, 0], // iii -> vi, IV
    [3, 3, 0, 0, 5, 1, 1], // IV  -> V, I, ii
    [7, 0, 1, 1, 0, 3, 0], // V   -> I, vi
    [1, 3, 1, 4, 3, 0, 0], // vi  -> IV, ii, V
    [6, 0, 2, 0, 0, 1, 0], // vii -> I
];

/// Generates `bars` chords in `key` (one per bar) from `seed`.
/// The key only fixes the context; degrees are diatonic and thus always in the scale.
pub fn generate_progression(
    _key: Key,
    bars: usize,
    chord_type: ChordType,
    seed: u64,
) -> Vec<ChordStep> {
    let mut rng = SplitMix64::new(seed);
    let mut out = Vec::with_capacity(bars);
    let mut degree = 0;
    for i in 0..bars {
        degree = if i == 0 {
            rng.weighted(&START)
        } else {
            rng.weighted(&TRANSITIONS[degree])
        };
        out.push(ChordStep { degree, chord_type });
    }
    out
}

/// Turns a progression into chords (root position, ascending, root of the key in `octave`).
/// No voice leading. `None` if any chord leaves the MIDI range.
pub fn progression_chords(key: Key, steps: &[ChordStep], octave: i32) -> Option<Vec<Vec<Note>>> {
    steps
        .iter()
        .map(|s| build_chord(key, s.degree, octave, s.chord_type))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PitchClass, Scale};

    fn c_major() -> Key {
        Key::new(PitchClass::C, Scale::Major)
    }

    #[test]
    fn same_seed_same_progression() {
        for seed in 0..10 {
            assert_eq!(
                generate_progression(c_major(), 16, ChordType::Triad, seed),
                generate_progression(c_major(), 16, ChordType::Triad, seed)
            );
        }
    }

    #[test]
    fn different_seeds_differ() {
        let base = generate_progression(c_major(), 8, ChordType::Triad, 0);
        assert!((1..10).any(|s| generate_progression(c_major(), 8, ChordType::Triad, s) != base));
    }

    #[test]
    fn length_and_edge_cases() {
        assert!(generate_progression(c_major(), 0, ChordType::Triad, 1).is_empty());
        assert_eq!(
            generate_progression(c_major(), 1, ChordType::Seventh, 1).len(),
            1
        );
        for n in [2, 4, 8, 33] {
            assert_eq!(
                generate_progression(c_major(), n, ChordType::Triad, 7).len(),
                n
            );
        }
        assert_eq!(progression_chords(c_major(), &[], 3), Some(vec![]));
    }

    #[test]
    fn no_immediate_repeats_and_valid_degrees() {
        for seed in 0..200 {
            let p = generate_progression(c_major(), 32, ChordType::Triad, seed);
            assert!(
                p.windows(2).all(|w| w[0].degree != w[1].degree),
                "seed {seed}"
            );
            assert!(p.iter().all(|s| s.degree < DEGREES));
        }
    }

    #[test]
    fn mostly_starts_on_tonic() {
        let tonic = (0..200)
            .filter(|&s| generate_progression(c_major(), 1, ChordType::Triad, s)[0].degree == 0)
            .count();
        assert!(tonic > 120, "{tonic}");
    }

    #[test]
    fn all_chords_belong_to_scale() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for ty in [ChordType::Triad, ChordType::Seventh] {
                    for seed in 0..5 {
                        let p = generate_progression(key, 8, ty, seed);
                        let chords = progression_chords(key, &p, 3).unwrap();
                        assert_eq!(chords.len(), 8);
                        for (chord, step) in chords.iter().zip(&p) {
                            assert_eq!(chord.len(), ty.offsets().len());
                            assert!(chord.iter().all(|n| key.contains(n.pitch_class())));
                            assert_eq!(chord[0].pitch_class(), key.pitch_classes()[step.degree]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn out_of_range_is_none() {
        let p = generate_progression(c_major(), 2, ChordType::Triad, 1);
        assert_eq!(progression_chords(c_major(), &p, 10), None);
    }

    #[test]
    fn golden_sequences_are_stable() {
        let golden: [(u64, [usize; 12]); 5] = [
            (0, [5, 0, 4, 0, 4, 0, 1, 0, 1, 0, 3, 1]),
            (1, [0, 3, 0, 3, 1, 5, 4, 5, 0, 3, 4, 5]),
            (2, [5, 1, 3, 0, 2, 5, 1, 4, 0, 4, 0, 1]),
            (42, [0, 3, 4, 0, 3, 4, 0, 3, 1, 4, 5, 4]),
            (u64::MAX, [0, 1, 3, 4, 0, 3, 0, 3, 4, 0, 4, 2]),
        ];
        for (seed, degrees) in golden {
            let p = generate_progression(c_major(), 12, ChordType::Triad, seed);
            let got: Vec<usize> = p.iter().map(|s| s.degree).collect();
            assert_eq!(got, degrees, "seed {seed}");
        }
    }
}
