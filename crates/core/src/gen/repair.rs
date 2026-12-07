//! Hard rules and their repair, plus the safe template used when repair gives up.

use super::phrase::{degree_of, Gen};
use super::profile::eligible;
use crate::{ChordSpec, ChordType, Func};

/// Number of rule violations in a sequence of chord identities (scale degrees, or root pitch
/// classes once chords leave the scale):
/// - equal neighbours (also across the loop join unless `closed`);
/// - an A-B-A-B-... swing longer than six chords.
pub(super) fn problems<T: PartialEq>(seq: &[T], closed: bool) -> usize {
    let n = seq.len();
    let mut count = seq.windows(2).filter(|w| w[0] == w[1]).count();
    if n >= 2 && !closed && seq[n - 1] == seq[0] {
        count += 1;
    }
    let mut run = 0;
    for i in 2..n {
        if seq[i] == seq[i - 2] && seq[i] != seq[i - 1] {
            run += 1;
            if run > 4 {
                count += 1;
            }
        } else {
            run = 0;
        }
    }
    count
}

/// Changes unprotected chords until no rule is violated; prefers a chord of the same function.
/// Returns `false` if it got stuck.
pub(super) fn repair(
    g: &mut Gen,
    specs: &mut [ChordSpec],
    protected: &[bool],
    closed: bool,
) -> bool {
    for _ in 0..64 {
        let mut seq: Vec<usize> = specs.iter().map(degree_of).collect();
        let current = problems(&seq, closed);
        if current == 0 {
            return true;
        }
        let mut best_key = (current, 1u8);
        let mut best: Vec<(usize, usize)> = Vec::new();
        for j in (0..seq.len()).filter(|&j| !protected[j]) {
            let old = seq[j];
            for d in (0..7).filter(|&d| d != old && g.prof.weight[d] > 0) {
                seq[j] = d;
                let key = (problems(&seq, closed), u8::from(g.func(d) != g.func(old)));
                if key < best_key {
                    best_key = key;
                    best.clear();
                }
                if key == best_key {
                    best.push((j, d));
                }
            }
            seq[j] = old;
        }
        if best_key.0 >= current || best.is_empty() {
            return false;
        }
        let weights: Vec<u32> = best.iter().map(|&(_, d)| g.prof.weight[d]).collect();
        let (j, d) = best[g.rng.weighted(&weights)];
        let ty = match specs[j].body {
            crate::ChordBody::Scale { ty, .. } if eligible(g.prof.scale, d, ty) => ty,
            _ => ChordType::Triad,
        };
        specs[j] = ChordSpec::scale(d, ty);
    }
    false
}

/// A plain loop of triads, T-S-T-D, used only if repair fails.
pub(super) fn fallback(g: &Gen, bars: usize) -> Vec<ChordSpec> {
    let best = |f: Func, skip: usize| {
        (0..7)
            .filter(|&d| g.func(d) == f && d != skip)
            .max_by_key(|&d| g.prof.weight[d])
    };
    let t2 = best(Func::Tonic, 0).unwrap_or(0);
    let s = best(Func::Subdominant, 0).unwrap_or(0);
    let d = best(Func::Dominant, 0).unwrap_or(0);
    let cycle = [0, s, t2, d];
    let mut seq: Vec<usize> = (0..bars).map(|i| cycle[i % 4]).collect();
    if bars >= 2 && seq[bars - 1] == seq[0] {
        seq[bars - 1] = d;
        if bars >= 3 && seq[bars - 2] == d {
            seq[bars - 2] = s;
        }
    }
    seq.into_iter()
        .map(|d| ChordSpec::scale(d, ChordType::Triad))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_rule() {
        assert_eq!(problems(&[0, 4, 5, 3], false), 0);
        assert_eq!(problems(&[0, 0, 5, 3], false), 1);
        assert_eq!(problems(&[0, 4, 5, 0], false), 1);
        assert_eq!(problems(&[0, 4, 5, 0], true), 0);
        assert_eq!(problems(&[0, 4, 0, 5, 0, 3], false), 0);
        // 0 4 0 4 0 4 0 4: swing of 8 chords
        assert!(problems(&[0, 4, 0, 4, 0, 4, 0, 4], true) > 0);
        assert_eq!(problems(&[0, 4, 0, 4, 0, 4], true), 0);
    }
}
