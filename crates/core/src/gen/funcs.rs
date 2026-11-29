//! Harmonic functions T/S/D: the chain over functions and the tension curve of a phrase.

use super::style::StyleTable;
use crate::rng::SplitMix64;
use crate::Func;

pub(crate) const FUNCS: [Func; 3] = [Func::Tonic, Func::Subdominant, Func::Dominant];

pub(crate) fn idx(f: Func) -> usize {
    match f {
        Func::Tonic => 0,
        Func::Subdominant => 1,
        Func::Dominant => 2,
    }
}

/// Weight of the move `from -> to`; the tension slider scales moves into the dominant (x0.44..x1.55).
fn trans_weight(st: &StyleTable, from: Func, to: Func, tension: u8) -> u64 {
    let w = u64::from(st.trans[idx(from)][idx(to)]);
    if to == Func::Dominant {
        w * (4 + u64::from(tension))
    } else {
        w * 9
    }
}

/// Draws the function of the next slot. `ahead` is the function of an already fixed slot right
/// after it: candidates that cannot lead there are discouraged (one step of lookahead).
pub(crate) fn next_func(
    rng: &mut SplitMix64,
    st: &StyleTable,
    prev: Func,
    ahead: Option<Func>,
    tension: u8,
) -> Func {
    let weights: Vec<u32> = FUNCS
        .iter()
        .map(|&g| {
            let step = trans_weight(st, prev, g, tension);
            let w = match ahead {
                Some(a) => step * trans_weight(st, g, a, tension),
                None => step,
            };
            u32::try_from(w).unwrap_or(u32::MAX)
        })
        .collect();
    if weights.iter().all(|&w| w == 0) {
        return Func::Tonic;
    }
    FUNCS[rng.weighted(&weights)]
}

/// Target tension 0..=4 of slot `i` in a phrase of `len` chords: rises towards the cadence.
/// `tension` is the 0..=10 slider, `bias` raises the whole curve (contrasting phrases).
pub(crate) fn tension_target(i: usize, len: usize, tension: u8, bias: u8) -> u8 {
    let shape = if len <= 2 {
        2 * i
    } else {
        (4 * i / (len - 2)).min(4)
    };
    let scaled = (shape * (3 + usize::from(tension)) + 6) / 13;
    (scaled as u8 + bias).min(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_rises_and_follows_slider() {
        let c = |t| -> Vec<u8> { (0..4).map(|i| tension_target(i, 4, t, 0)).collect() };
        for t in [0, 5, 10] {
            let v = c(t);
            assert_eq!(v[0], 0);
            assert!(v.windows(2).all(|w| w[0] <= w[1]), "{v:?}");
        }
        assert!(c(10)[2] > c(0)[2]);
        assert_eq!(tension_target(3, 4, 10, 3), 4);
    }
}
