//! Arpeggio note order (pure, deterministic, no I/O).
//!
//! `render_arp` answers *which notes in which order*: it returns one cycle. The `midi` crate decides
//! *when*: step `i` of a bar plays `cycle[(first_step + i) % len]`. The input is a list of chord
//! pitch classes, so the arpeggio does not depend on how the chord was described.

use crate::rng::SplitMix64;
use crate::{ChordType, Note, PitchClass};

/// Longest `Custom` pattern.
pub const CUSTOM_MAX: usize = 16;
/// Length of a `Random` cycle.
pub const RANDOM_LEN: usize = 32;
/// Octave range supported by [`ArpConfig::octaves`].
pub const OCTAVES: std::ops::RangeInclusive<u8> = 1..=4;
/// Ratchet range supported by [`ArpConfig::ratchet`].
pub const RATCHETS: std::ops::RangeInclusive<u8> = 1..=4;

/// Indices (1-based, into the note pool) of the fixed pattern "1-3-2-4".
pub const PATTERN_1324: [u8; 4] = [1, 3, 2, 4];

const DIR_SALT: u64 = 0xA5A5_1324_D1D1_0042;
const DIR_MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// Patterns drawn by random direction (`rnd_dir`): UP, DOWN, UP-DN, 1-3-2-4.
pub const RND_DIRECTIONS: [ArpPattern; 4] = [
    ArpPattern::Up,
    ArpPattern::Down,
    ArpPattern::UpDown,
    ArpPattern::Custom {
        steps: [1, 3, 2, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        len: 4,
    },
];

/// Index into [`RND_DIRECTIONS`] for chord number `ordinal`, uniform over the directions except
/// `prev` (an index; `None` or out of range = no exclusion). Pure and deterministic.
pub fn next_direction(seed: u64, ordinal: u64, prev: Option<u8>) -> u8 {
    let mut rng = SplitMix64::new(seed ^ DIR_SALT ^ ordinal.wrapping_mul(DIR_MIX));
    let n = RND_DIRECTIONS.len();
    match prev {
        Some(p) if (p as usize) < n => {
            let k = rng.below(n - 1) as u8;
            if k >= p {
                k + 1
            } else {
                k
            }
        }
        _ => rng.below(n) as u8,
    }
}

/// Order in which the pool notes are played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArpPattern {
    Up,
    Down,
    /// Up then down without repeating the extreme notes (`60 64 67 64`).
    UpDown,
    /// Up then down repeating the extremes (`60 64 67 67 64 60`).
    UpDownInclusive,
    /// 32 steps from a seeded PRNG, never the same note twice in a row (a single note repeats).
    Random,
    /// Chord tones in the order of the input (one pass per octave), not sorted by pitch.
    AsChord,
    /// 1-based indices into the pool window from `position` upwards;
    /// 0 is skipped, an index past the window wraps around. Use [`ArpPattern::custom`].
    Custom {
        steps: [u8; CUSTOM_MAX],
        len: u8,
    },
}

impl ArpPattern {
    /// `Custom` from a slice (longer than [`CUSTOM_MAX`] is truncated).
    pub fn custom(indices: &[u8]) -> Self {
        let len = indices.len().min(CUSTOM_MAX);
        let mut steps = [0; CUSTOM_MAX];
        steps[..len].copy_from_slice(&indices[..len]);
        ArpPattern::Custom {
            steps,
            len: len as u8,
        }
    }
}

/// When the cycle restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArpRestart {
    /// From the first step at every chord change.
    PerChord,
    /// Phase counted from the start of the sequence (cycle runs across chords).
    Free,
}

/// Note selection for the arp part (timing and rhythm live in `midi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArpConfig {
    pub pattern: ArpPattern,
    /// Lowest MIDI note of the window.
    pub position: u8,
    /// Window width in octaves, 1-4 (clamped).
    pub octaves: u8,
    /// `None` = chord from the progression; `Some` = forced type (applied by the caller).
    pub chord_type: Option<ChordType>,
    pub restart: ArpRestart,
    /// Repeats within one step, 1-4 (applied by `midi`, only when the step divides evenly).
    pub ratchet: u8,
    /// Random direction per chord (consumed by the engine; `render_arp` ignores it).
    pub rnd_dir: bool,
}

impl Default for ArpConfig {
    fn default() -> Self {
        ArpConfig {
            pattern: ArpPattern::Up,
            position: 60,
            octaves: 1,
            chord_type: None,
            restart: ArpRestart::PerChord,
            ratchet: 1,
            rnd_dir: false,
        }
    }
}

/// One step of the cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArpStep {
    pub note: Note,
    /// True on the first step of the cycle.
    pub accent: bool,
}

/// One arpeggio cycle for the chord with pitch classes `chord_pcs`.
///
/// The pool is every chord note in `[position, position + 12 * octaves)` within 0..=127, ascending.
/// An empty pool (no pitch classes or window above MIDI range) gives an empty cycle.
/// `seed` only matters for [`ArpPattern::Random`]: same seed, same cycle.
pub fn render_arp(chord_pcs: &[PitchClass], cfg: &ArpConfig, seed: u64) -> Vec<ArpStep> {
    let octaves = (*OCTAVES.start()).max(cfg.octaves).min(*OCTAVES.end());
    let lo = usize::from(cfg.position);
    let hi = (lo + 12 * usize::from(octaves)).min(128);
    let pool: Vec<u8> = (lo..hi)
        .filter(|&m| chord_pcs.contains(&PitchClass::new(m as u8)))
        .map(|m| m as u8)
        .collect();
    if pool.is_empty() {
        return Vec::new();
    }
    let last = pool.len() - 1;
    let notes: Vec<u8> = match cfg.pattern {
        ArpPattern::Up => pool,
        ArpPattern::Down => pool.into_iter().rev().collect(),
        ArpPattern::UpDown => {
            let down = (1..last).rev().map(|i| pool[i]).collect::<Vec<_>>();
            pool.iter().copied().chain(down).collect()
        }
        ArpPattern::UpDownInclusive => pool
            .iter()
            .copied()
            .chain(pool.iter().rev().copied())
            .collect(),
        ArpPattern::Random => {
            let mut rng = SplitMix64::new(seed);
            if pool.len() == 1 {
                pool
            } else {
                let mut idx = rng.below(pool.len());
                let mut out = vec![pool[idx]];
                for _ in 1..RANDOM_LEN {
                    // draw among the other notes: skip the previous index
                    let r = rng.below(last);
                    idx = if r >= idx { r + 1 } else { r };
                    out.push(pool[idx]);
                }
                out
            }
        }
        ArpPattern::AsChord => {
            let mut seen: Vec<PitchClass> = Vec::new();
            let mut out = Vec::new();
            for &pc in chord_pcs {
                if seen.contains(&pc) {
                    continue;
                }
                seen.push(pc);
            }
            for o in 0..usize::from(octaves) {
                for pc in &seen {
                    let up = (usize::from(pc.value()) + 12 - lo % 12) % 12;
                    let m = lo + up + 12 * o;
                    if m < hi {
                        out.push(m as u8);
                    }
                }
            }
            out
        }
        ArpPattern::Custom { steps, len } => steps[..usize::from(len).min(CUSTOM_MAX)]
            .iter()
            .filter(|&&n| n > 0)
            .map(|&n| pool[(usize::from(n) - 1) % pool.len()])
            .collect(),
    };
    notes
        .into_iter()
        .enumerate()
        .filter_map(|(i, m)| {
            Some(ArpStep {
                note: Note::new(m)?,
                accent: i == 0,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chord_pitch_classes, Key, Scale};

    fn c_triad() -> Vec<PitchClass> {
        [0, 4, 7].map(PitchClass::new).to_vec()
    }

    fn cfg(pattern: ArpPattern, octaves: u8) -> ArpConfig {
        ArpConfig {
            pattern,
            octaves,
            ..ArpConfig::default()
        }
    }

    fn midi(steps: &[ArpStep]) -> Vec<u8> {
        steps.iter().map(|s| s.note.midi()).collect()
    }

    fn render(pattern: ArpPattern, octaves: u8) -> Vec<u8> {
        midi(&render_arp(&c_triad(), &cfg(pattern, octaves), 1))
    }

    #[test]
    fn up_one_and_two_octaves() {
        assert_eq!(render(ArpPattern::Up, 1), [60, 64, 67]);
        assert_eq!(render(ArpPattern::Up, 2), [60, 64, 67, 72, 76, 79]);
    }

    #[test]
    fn down_is_reverse_of_up() {
        for oct in 1..=4 {
            let mut up = render(ArpPattern::Up, oct);
            up.reverse();
            assert_eq!(render(ArpPattern::Down, oct), up);
        }
    }

    #[test]
    fn up_down_does_not_double_extremes() {
        assert_eq!(render(ArpPattern::UpDown, 1), [60, 64, 67, 64]);
        assert_eq!(
            render(ArpPattern::UpDown, 2),
            [60, 64, 67, 72, 76, 79, 76, 72, 67, 64]
        );
        assert_eq!(
            render(ArpPattern::UpDownInclusive, 1),
            [60, 64, 67, 67, 64, 60]
        );
    }

    #[test]
    fn up_down_with_tiny_pools() {
        let one = [PitchClass::C];
        let c = cfg(ArpPattern::UpDown, 1);
        assert_eq!(midi(&render_arp(&one, &c, 0)), [60]);
        let two = [PitchClass::C, PitchClass::new(7)];
        assert_eq!(midi(&render_arp(&two, &c, 0)), [60, 67]);
    }

    #[test]
    fn random_is_deterministic_in_pool_and_never_repeats() {
        let c = cfg(ArpPattern::Random, 3);
        let a = render_arp(&c_triad(), &c, 42);
        assert_eq!(a, render_arp(&c_triad(), &c, 42));
        assert_ne!(midi(&a), midi(&render_arp(&c_triad(), &c, 43)));
        assert_eq!(a.len(), RANDOM_LEN);
        assert!(a.len() <= 32);
        let pool = render(ArpPattern::Up, 3);
        for w in a.windows(2) {
            assert_ne!(w[0].note, w[1].note);
        }
        assert!(a.iter().all(|s| pool.contains(&s.note.midi())));
        for seed in 0..200 {
            let r = render_arp(&c_triad(), &c, seed);
            assert!(r.windows(2).all(|w| w[0].note != w[1].note));
        }
    }

    #[test]
    fn random_single_note_pool() {
        let one = [PitchClass::C];
        let r = render_arp(&one, &cfg(ArpPattern::Random, 1), 5);
        assert_eq!(midi(&r), [60]);
    }

    #[test]
    fn as_chord_keeps_input_order() {
        // chord order G C E from position 60: G4 C5 E5 is not sorted, unlike Up
        let pcs = [7, 0, 4].map(PitchClass::new);
        let c = cfg(ArpPattern::AsChord, 1);
        assert_eq!(midi(&render_arp(&pcs, &c, 0)), [67, 60, 64]);
        let c2 = cfg(ArpPattern::AsChord, 2);
        assert_eq!(midi(&render_arp(&pcs, &c2, 0)), [67, 60, 64, 79, 72, 76]);
        // position 62: C and E start above it
        let high = ArpConfig { position: 62, ..c };
        let pcs2 = [0, 4, 7].map(PitchClass::new);
        assert_eq!(midi(&render_arp(&pcs2, &high, 0)), [72, 64, 67]);
    }

    #[test]
    fn custom_indexes_pool_window() {
        let c = cfg(ArpPattern::custom(&[1, 3, 2, 0, 4, 7]), 2);
        // pool 60 64 67 72 76 79; 0 skipped; 7 wraps to 1
        assert_eq!(midi(&render_arp(&c_triad(), &c, 0)), [60, 67, 64, 72, 60]);
        let long = ArpPattern::custom(&[1; 40]);
        match long {
            ArpPattern::Custom { len, .. } => assert_eq!(usize::from(len), CUSTOM_MAX),
            _ => unreachable!(),
        }
    }

    #[test]
    fn empty_pool_gives_empty_cycle() {
        for p in [
            ArpPattern::Up,
            ArpPattern::Down,
            ArpPattern::UpDown,
            ArpPattern::UpDownInclusive,
            ArpPattern::Random,
            ArpPattern::AsChord,
            ArpPattern::custom(&[1, 2]),
        ] {
            assert!(render_arp(&[], &cfg(p, 2), 1).is_empty());
            let high = ArpConfig {
                position: 200,
                ..cfg(p, 2)
            };
            assert!(render_arp(&c_triad(), &high, 1).is_empty());
        }
    }

    #[test]
    fn first_step_is_accented() {
        let r = render_arp(&c_triad(), &cfg(ArpPattern::Up, 2), 0);
        assert!(r[0].accent);
        assert!(r[1..].iter().all(|s| !s.accent));
    }

    #[test]
    fn octaves_are_clamped() {
        assert_eq!(render(ArpPattern::Up, 0), render(ArpPattern::Up, 1));
        assert_eq!(render(ArpPattern::Up, 9), render(ArpPattern::Up, 4));
        assert_eq!(render(ArpPattern::Up, 4).len(), 12);
    }

    #[test]
    fn config_is_copy_and_default_is_sane() {
        fn is_copy<T: Copy>() {}
        is_copy::<ArpConfig>();
        is_copy::<ArpPattern>();
        let d = ArpConfig::default();
        assert!(OCTAVES.contains(&d.octaves) && RATCHETS.contains(&d.ratchet));
    }

    #[test]
    fn notes_stay_in_window_and_midi_range_for_all_keys() {
        let patterns = [
            ArpPattern::Up,
            ArpPattern::Down,
            ArpPattern::UpDown,
            ArpPattern::UpDownInclusive,
            ArpPattern::Random,
            ArpPattern::AsChord,
            ArpPattern::custom(&[1, 2, 3, 5, 9]),
        ];
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for ty in [ChordType::Triad, ChordType::Seventh, ChordType::Ninth] {
                        let pcs = chord_pitch_classes(key, degree, ty);
                        for pattern in patterns {
                            for octaves in 1..=4u8 {
                                for position in [0u8, 36, 60, 100, 127] {
                                    let c = ArpConfig {
                                        pattern,
                                        octaves,
                                        position,
                                        ..ArpConfig::default()
                                    };
                                    let lo = i32::from(position);
                                    let hi = lo + 12 * i32::from(octaves);
                                    let cycle = render_arp(&pcs, &c, u64::from(position));
                                    assert!(cycle.len() <= 1000);
                                    for s in cycle {
                                        let m = i32::from(s.note.midi());
                                        assert!((lo..hi).contains(&m) && m <= 127);
                                        assert!(pcs.contains(&s.note.pitch_class()));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn random_golden_cycle_is_stable() {
        let r = render_arp(&c_triad(), &cfg(ArpPattern::Random, 3), 42);
        assert_eq!(
            midi(&r),
            [
                64, 76, 67, 79, 67, 88, 79, 76, 84, 88, 91, 84, 88, 91, 76, 67, 84, 79, 91, 60, 64,
                67, 84, 64, 60, 67, 84, 91, 88, 72, 84, 88
            ]
        );
    }

    #[test]
    fn rnd_directions_match_pattern_1324() {
        assert_eq!(RND_DIRECTIONS[3], ArpPattern::custom(&PATTERN_1324));
    }

    #[test]
    fn next_direction_is_deterministic_and_in_range() {
        for o in 0..50 {
            let a = next_direction(7, o, Some(1));
            assert_eq!(a, next_direction(7, o, Some(1)));
            assert!((a as usize) < RND_DIRECTIONS.len());
        }
    }

    #[test]
    fn next_direction_never_repeats_previous() {
        for seed in 0..20u64 {
            for o in 0..200 {
                for p in 0..4u8 {
                    assert_ne!(next_direction(seed, o, Some(p)), p);
                }
            }
        }
    }

    #[test]
    fn next_direction_is_roughly_uniform_over_the_others() {
        for p in 0..4u8 {
            let mut counts = [0u32; 4];
            for o in 0..30_000 {
                counts[next_direction(42, o, Some(p)) as usize] += 1;
            }
            assert_eq!(counts[p as usize], 0);
            for (d, &c) in counts.iter().enumerate() {
                if d != p as usize {
                    assert!((9_000..11_000).contains(&c), "p={p} d={d} c={c}");
                }
            }
        }
        let mut counts = [0u32; 4];
        for o in 0..40_000 {
            counts[next_direction(1, o, None) as usize] += 1;
        }
        assert!(
            counts.iter().all(|&c| (9_000..11_000).contains(&c)),
            "{counts:?}"
        );
    }
}
