//! SLASH: the third, fifth or seventh in the bass, a step of 1-2 semitones from the next bass
//! (HZ-11): I/3 before IV, V/3 before I, A7/C# before Dm.
//!
//! Only the bass changes, so slash chords do not count against the cap. Locked slots (slot 0,
//! secondary-dominant targets, pedals) are skipped; a secondary dominant itself is not locked and
//! may take its third in the bass.

use super::{Role, State};
use crate::{ChordBody, ChordKind, ChordSpec, ChordType, PitchClass};

/// Semitones above the root of a third, fifth or seventh (not sus fourths, sixths or ninths).
const INVERSION_TONES: [u8; 7] = [3, 4, 6, 7, 8, 10, 11];

fn is_sus(spec: &ChordSpec) -> bool {
    match spec.body {
        ChordBody::Scale { ty, .. } => matches!(ty, ChordType::Sus2 | ChordType::Sus4),
        ChordBody::Fixed { kind, .. } => {
            matches!(
                kind,
                ChordKind::Sus2 | ChordKind::Sus4 | ChordKind::Dom7sus4
            )
        }
    }
}

/// Distance between two pitch classes around the circle, 0..=6.
fn dist(a: PitchClass, b: PitchClass) -> u8 {
    let d = (a.value() + 12 - b.value()) % 12;
    d.min(12 - d)
}

/// Slash candidates for slot `i` as (bass pitch class, weight).
fn candidates(st: &State, i: usize) -> Vec<(PitchClass, u32)> {
    let n = st.specs.len();
    let spec = &st.specs[i];
    let root = spec.root_pitch_class(st.key);
    let prev = st.specs[i - 1].bass_pitch_class(st.key);
    let next = st.specs[(i + 1) % n].bass_pitch_class(st.key);
    spec.pitch_classes(st.key)
        .into_iter()
        .filter(|&pc| INVERSION_TONES.contains(&((pc.value() + 12 - root.value()) % 12)))
        .filter(|&pc| pc != prev && (dist(prev, pc) <= 2 || dist(prev, pc) <= dist(prev, root)))
        .filter_map(|pc| match dist(pc, next) {
            1 => Some((pc, 2)),
            2 => Some((pc, 1)),
            _ => None,
        })
        .collect()
}

pub(super) fn apply(st: &mut State) {
    let n = st.specs.len();
    let pct = st.chance(45, st.ctx.mul.slash);
    // Right to left, so the next bass is final when a slot is decided.
    for i in (1..n).rev() {
        let spec = st.specs[i];
        if st.locked[i]
            || spec.bass.is_some()
            || is_sus(&spec)
            || st.ctx.protected.get(i).copied().unwrap_or(false)
        {
            continue;
        }
        let cands = candidates(st, i);
        if cands.is_empty() || !st.roll(pct) {
            continue;
        }
        let weights: Vec<u32> = cands.iter().map(|c| c.1).collect();
        let pc = cands[st.rng.weighted(&weights)].0;
        let bass = (pc.value() + 12 - st.key.root.value()) % 12;
        st.try_replace(i, spec.with_bass(bass), Role::Slash);
    }
}
