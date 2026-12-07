//! TRITONE: a dominant resolving down a fifth becomes Dom7/Dom9 a tritone away (HZ-10).
//!
//! A candidate is a slot `i >= 1` holding a dominant: a SEC.DOM chord, a borrowed Dom7/Dom9, or
//! the diatonic V as a major triad (promoted to Dom7), Dom7 or Dom9. The next chord (cyclically,
//! slot 0 follows the last slot) must have its root a fifth below and must not be diminished.
//! The substitute keeps a Dom9 as Dom9, otherwise becomes Dom9 with `complexity * 6` percent.
//! Cadence slots and SEC.DOM slots may change (see [`State::try_replace`]); targets of SEC.DOM,
//! ii-V and of an earlier substitute never do.

use super::{place_weight, Role, State};
use crate::{ChordBody, ChordKind, ChordSpec};

/// Base percent chance of a substitution per candidate.
const TRITONE_PCT: u32 = 50;
/// Percent chance of Dom9 instead of Dom7 per point of complexity.
const DOM9_PCT_PER_COMPLEXITY: u32 = 6;

/// Kind of the chord in `slot` from its pitch classes.
fn kind_at(st: &State, slot: usize) -> Option<ChordKind> {
    let pcs = st.specs[slot].pitch_classes(st.key);
    let root = *pcs.first()?;
    let ivs: Vec<u8> = pcs
        .iter()
        .map(|p| (p.value() + 12 - root.value()) % 12)
        .collect();
    ChordKind::from_intervals(&ivs)
}

/// Whether `slot` holds a dominant; `Some(true)` if it is a ninth chord.
fn dominant(st: &State, slot: usize) -> Option<bool> {
    let kind = kind_at(st, slot)?;
    let ok = match st.roles[slot] {
        Role::SecDom { .. } | Role::Borrowed => matches!(kind, ChordKind::Dom7 | ChordKind::Dom9),
        Role::Base => {
            matches!(st.specs[slot].body, ChordBody::Scale { degree, .. } if degree % 7 == 4)
                && matches!(kind, ChordKind::Maj | ChordKind::Dom7 | ChordKind::Dom9)
        }
        _ => false,
    };
    ok.then_some(kind == ChordKind::Dom9)
}

/// The chord after `slot` (cyclically) has its root a fifth below and is not diminished.
fn resolves_down_a_fifth(st: &State, slot: usize) -> bool {
    let next = (slot + 1) % st.specs.len();
    let root = st.specs[slot].root_pitch_class(st.key).value();
    let pcs = st.specs[next].pitch_classes(st.key);
    let Some(&target) = pcs.first() else {
        return false;
    };
    let diminished = pcs.contains(&target.transpose(3)) && pcs.contains(&target.transpose(6));
    target.value() == (root + 5) % 12 && !diminished
}

pub(super) fn apply(st: &mut State) {
    let n = st.specs.len();
    let pct = st.chance(TRITONE_PCT, st.ctx.mul.tritone);
    if pct == 0 {
        return;
    }
    // Fixed before any change: a SubV over a secondary dominant drops its `SecDom` role.
    let targets: Vec<bool> = (0..n).map(|i| st.is_target(i)).collect();
    let mut candidates: Vec<usize> = (1..n).filter(|&i| !targets[i]).collect();
    while !candidates.is_empty() {
        let weights: Vec<u32> = candidates
            .iter()
            .map(|&i| {
                let t = st.ctx.tension.get(i).copied().unwrap_or(0);
                place_weight(t, ChordKind::Dom7)
            })
            .collect();
        let i = candidates.swap_remove(st.rng.weighted(&weights));
        let Some(ninth) = dominant(st, i) else {
            continue;
        };
        // A substitute already resolving into this slot keeps its target.
        if st.roles[i - 1] == Role::SubV || !resolves_down_a_fifth(st, i) || !st.roll(pct) {
            continue;
        }
        let ninth = ninth || st.roll(u32::from(st.ctx.complexity) * DOM9_PCT_PER_COMPLEXITY);
        let kind = if ninth {
            ChordKind::Dom9
        } else {
            ChordKind::Dom7
        };
        let root = st.specs[i].root_pitch_class(st.key).value();
        let rel = (root + 12 - st.key.root.value() + 6) % 12;
        st.try_replace(i, ChordSpec::fixed(rel, kind), Role::SubV);
    }
}
