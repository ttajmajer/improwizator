//! BORROW: chords from the parallel mode with the same function, Picardy third, bVI-bVII-I (HZ-09).
//!
//! A borrowed chord is the diatonic stack of the source scale (same root, opposite quality), so
//! its pitch classes always belong to that scale. Every rule keeps the T/S/D function of the
//! replaced chord: base degree `d` becomes source degree `s` with `Func::of_degree(s)` equal to
//! `Func::of_degree(d)`.

use super::{place_weight, Role, State};
use crate::{ChordBody, ChordKind, ChordSpec, ChordType, Func, Key, Scale};

/// The tonic triad of `scale` is major.
pub(super) fn major_tonic(scale: Scale) -> bool {
    matches!(scale, Scale::Major | Scale::Lydian | Scale::Mixolydian)
}

/// Parallel scale of the opposite quality. Minor tonics borrow from Major, whose V/V7 equals the
/// V/V7 of the harmonic minor.
pub(super) fn source(scale: Scale) -> Scale {
    if major_tonic(scale) {
        Scale::NaturalMinor
    } else {
        Scale::Major
    }
}

/// One replacement rule: base degree -> source degree.
struct Rule {
    base: usize,
    src: usize,
    /// Use the seventh chord whatever the base type (iiø7, harmonic-minor V7).
    seventh: bool,
    /// Only before a tonic-function slot (backdoor bVII).
    before_tonic: bool,
}

const fn rule(base: usize, src: usize, seventh: bool, before_tonic: bool) -> Rule {
    Rule {
        base,
        src,
        seventh,
        before_tonic,
    }
}

/// Major tonic, source Aeolian: iv for IV and ii, iiø7 for ii, bVII for V (backdoor),
/// bVI for vi, bIII for iii.
const MAJOR_RULES: [Rule; 6] = [
    rule(3, 3, false, false),
    rule(1, 3, false, false),
    rule(1, 1, true, false),
    rule(4, 6, false, true),
    rule(5, 5, false, false),
    rule(2, 2, false, false),
];

/// Minor tonic, source Major: V7 for v, IV for iv. The Picardy third is handled separately.
const MINOR_RULES: [Rule; 2] = [rule(4, 4, true, false), rule(3, 3, false, false)];

/// Chord type used for the borrowed stack: sus chords would hide the borrowed third.
fn borrowed_type(base: ChordType, seventh: bool) -> ChordType {
    match base {
        ChordType::Ninth => ChordType::Ninth,
        _ if seventh => ChordType::Seventh,
        ChordType::Sus2 | ChordType::Sus4 => ChordType::Triad,
        t => t,
    }
}

/// Diatonic chord on `degree` of the parallel `src` scale as a fixed chord in `key`, or `None`
/// when the stack has no [`ChordKind`].
pub(super) fn borrowed(key: Key, src: Scale, degree: usize, ty: ChordType) -> Option<ChordSpec> {
    let pcs = ChordSpec::scale(degree, ty).pitch_classes(Key::new(key.root, src));
    let root = *pcs.first()?;
    let ivs: Vec<u8> = pcs
        .iter()
        .map(|pc| (pc.value() + 12 - root.value()) % 12)
        .collect();
    let kind = ChordKind::from_intervals(&ivs)?;
    let offset = (root.value() + 12 - key.root.value()) % 12;
    Some(ChordSpec::fixed(offset, kind))
}

fn same_sound(key: Key, a: &ChordSpec, b: &ChordSpec) -> bool {
    let set = |s: &ChordSpec| {
        s.pitch_classes(key)
            .iter()
            .fold(0u16, |m, pc| m | 1 << pc.value())
    };
    set(a) == set(b)
}

/// One candidate change: one slot, or two for bVI-bVII-I.
struct Cand {
    slots: Vec<(usize, ChordSpec)>,
    before_tonic: bool,
    weight: u32,
}

fn base_degree(st: &State, slot: usize) -> Option<(usize, ChordType)> {
    if st.roles[slot] != Role::Base {
        return None;
    }
    match st.specs[slot].body {
        ChordBody::Scale { degree, ty } => Some((degree % 7, ty)),
        ChordBody::Fixed { .. } => None,
    }
}

fn is_tonic_func(st: &State, slot: usize) -> bool {
    match st.specs[slot].body {
        ChordBody::Scale { degree, .. } => Func::of_degree(degree) == Func::Tonic,
        ChordBody::Fixed { .. } => st.roles[slot] == Role::Picardy,
    }
}

fn borrowed_at(st: &State, slot: usize) -> bool {
    st.roles.get(slot) == Some(&Role::Borrowed)
}

fn kind_of(spec: &ChordSpec) -> ChordKind {
    match spec.body {
        ChordBody::Fixed { kind, .. } => kind,
        ChordBody::Scale { .. } => ChordKind::Maj,
    }
}

fn weight(st: &State, slot: usize, spec: &ChordSpec) -> u32 {
    let target = st.ctx.tension.get(slot).copied().unwrap_or(0);
    place_weight(target, kind_of(spec))
}

fn candidates(st: &State) -> Vec<Cand> {
    let n = st.specs.len();
    let src = source(st.key.scale);
    let rules: &[Rule] = if major_tonic(st.key.scale) {
        &MAJOR_RULES
    } else {
        &MINOR_RULES
    };
    let make = |slot: usize, r: &Rule| -> Option<ChordSpec> {
        let (d, ty) = base_degree(st, slot)?;
        if d != r.base {
            return None;
        }
        let spec = borrowed(st.key, src, r.src, borrowed_type(ty, r.seventh))?;
        (!same_sound(st.key, &spec, &st.specs[slot])).then_some(spec)
    };
    let mut out = Vec::new();
    for slot in 1..n {
        for r in rules {
            if let Some(spec) = make(slot, r) {
                out.push(Cand {
                    weight: weight(st, slot, &spec),
                    slots: vec![(slot, spec)],
                    before_tonic: r.before_tonic,
                });
            }
        }
    }
    if major_tonic(st.key.scale) {
        // bVI-bVII-I: a tonic-function chord and a dominant one right before I.
        for target in 3..n {
            if base_degree(st, target).map(|(d, _)| d) != Some(0) {
                continue;
            }
            let six = [rule(5, 5, false, false), rule(2, 5, false, false)];
            let seven = [rule(4, 6, false, false), rule(6, 6, false, false)];
            let a = six.iter().find_map(|r| make(target - 2, r));
            let b = seven.iter().find_map(|r| make(target - 1, r));
            if let (Some(a), Some(b)) = (a, b) {
                let w = (weight(st, target - 2, &a) + weight(st, target - 1, &b)) / 4;
                out.push(Cand {
                    slots: vec![(target - 2, a), (target - 1, b)],
                    before_tonic: false,
                    weight: w.max(1),
                });
            }
        }
    }
    out
}

/// Whether `cand` may still be applied: no borrowed neighbour outside the candidate itself.
fn still_valid(st: &State, cand: &Cand) -> bool {
    let n = st.specs.len();
    let first = cand.slots[0].0;
    let last = cand.slots[cand.slots.len() - 1].0;
    if cand
        .slots
        .iter()
        .any(|&(s, _)| base_degree(st, s).is_none())
    {
        return false;
    }
    if borrowed_at(st, first - 1) || borrowed_at(st, last + 1) {
        return false;
    }
    !cand.before_tonic || is_tonic_func(st, (last + 1) % n)
}

fn apply_cand(st: &mut State, cand: &Cand) -> bool {
    if cand.slots.len() > st.budget {
        return false;
    }
    let (specs, roles, budget) = (st.specs.clone(), st.roles.clone(), st.budget);
    for &(slot, spec) in &cand.slots {
        if !st.try_replace(slot, spec, Role::Borrowed) {
            st.specs = specs;
            st.roles = roles;
            st.budget = budget;
            return false;
        }
    }
    true
}

/// Tercja pikardyjska: the closing minor tonic becomes major.
fn picardy(st: &mut State, pct: u32) {
    let n = st.specs.len();
    if !st.ctx.closed || major_tonic(st.key.scale) || n < 2 {
        return;
    }
    let last = n - 1;
    let Some((0, ty)) = base_degree(st, last) else {
        return;
    };
    let Some(spec) = borrowed(st.key, Scale::Major, 0, borrowed_type(ty, false)) else {
        return;
    };
    if st.roll(pct) {
        st.try_replace(last, spec, Role::Picardy);
    }
}

pub(super) fn apply(st: &mut State) {
    let pct = st.chance(40, st.ctx.mul.borrow);
    if pct == 0 {
        return;
    }
    picardy(st, pct);
    let cands = candidates(st);
    let mut weights: Vec<u32> = cands.iter().map(|c| c.weight).collect();
    for _ in 0..cands.len() {
        let i = st.rng.weighted(&weights);
        weights[i] = 0;
        let cand = &cands[i];
        if still_valid(st, cand) && st.roll(pct) {
            apply_cand(st, cand);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PitchClass;

    #[test]
    fn every_source_stack_has_a_kind_or_is_skipped() {
        for scale in Scale::ALL {
            let src = source(scale);
            for root in 0..12 {
                let key = Key::new(PitchClass::new(root), scale);
                let scale_pcs = Key::new(key.root, src).pitch_classes();
                for degree in 0..7 {
                    for ty in ChordType::ALL {
                        if let Some(spec) = borrowed(key, src, degree, ty) {
                            assert!(spec
                                .pitch_classes(key)
                                .iter()
                                .all(|p| scale_pcs.contains(p)));
                        }
                    }
                }
                let rules: &[Rule] = if major_tonic(scale) {
                    &MAJOR_RULES
                } else {
                    &MINOR_RULES
                };
                for r in rules {
                    assert_eq!(Func::of_degree(r.base), Func::of_degree(r.src), "{scale:?}");
                    for ty in ChordType::ALL {
                        let t = borrowed_type(ty, r.seventh);
                        let got = borrowed(key, src, r.src, t);
                        if matches!(t, ChordType::Triad | ChordType::Seventh) {
                            assert!(got.is_some(), "{scale:?} {} {t:?}", r.src);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sources_and_examples() {
        assert_eq!(source(Scale::Mixolydian), Scale::NaturalMinor);
        assert_eq!(source(Scale::Dorian), Scale::Major);
        let c = Key::new(PitchClass::C, Scale::Major);
        let aeo = Scale::NaturalMinor;
        let tri = ChordType::Triad;
        assert_eq!(
            borrowed(c, aeo, 3, tri),
            Some(ChordSpec::fixed(5, ChordKind::Min))
        );
        assert_eq!(
            borrowed(c, aeo, 1, ChordType::Seventh),
            Some(ChordSpec::fixed(2, ChordKind::HalfDim7))
        );
        assert_eq!(
            borrowed(c, aeo, 6, ChordType::Seventh),
            Some(ChordSpec::fixed(10, ChordKind::Dom7))
        );
        assert_eq!(
            borrowed(c, aeo, 5, tri),
            Some(ChordSpec::fixed(8, ChordKind::Maj))
        );
        let a = Key::new(PitchClass::new(9), Scale::NaturalMinor);
        let maj = Scale::Major;
        assert_eq!(
            borrowed(a, maj, 4, ChordType::Seventh),
            Some(ChordSpec::fixed(7, ChordKind::Dom7))
        );
        assert_eq!(
            borrowed(a, maj, 3, tri),
            Some(ChordSpec::fixed(5, ChordKind::Maj))
        );
        assert_eq!(
            borrowed(a, maj, 0, tri),
            Some(ChordSpec::fixed(0, ChordKind::Maj))
        );
    }
}
