//! SEC.DOM: secondary dominants V7/x and ii-V/x before a major or minor target (HZ-08).
//!
//! A target x is a slot `i >= 2` holding a chord with a major or minor third and a perfect fifth
//! (not dim, half-diminished, aug or sus) whose root is not the tonic. V7/x replaces slot `i - 1`;
//! with `complexity >= 3` and slot `i - 2` free too, ii-V/x may replace both. The cyclic target
//! (last slot -> slot 0) is never used. Every touched slot and the target are locked afterwards.

use super::{place_weight, Role, State};
use crate::{ChordKind, ChordSpec};

/// Base percent chance of a secondary dominant per candidate target.
const SECDOM_PCT: u32 = 60;
/// Percent chance of ii-V/x instead of V7/x when it fits.
const II_V_PCT: u32 = 35;
/// Percent chance of Dom9 instead of Dom7 per point of complexity.
const DOM9_PCT_PER_COMPLEXITY: u32 = 6;

/// Quality of a chord's third, for chords that can be tonicized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Quality {
    Major,
    Minor,
}

/// Root (semitones above the tonic) and quality of the chord in `slot`, if it can be a target.
pub(super) fn target(st: &State, slot: usize) -> Option<(u8, Quality)> {
    let spec = st.specs.get(slot)?;
    let pcs = spec.pitch_classes(st.key);
    let root = *pcs.first()?;
    let has = |iv: u8| pcs.iter().any(|&p| p == root.transpose(i32::from(iv)));
    if !has(7) {
        return None;
    }
    let quality = match (has(4), has(3)) {
        (true, false) => Quality::Major,
        (false, true) => Quality::Minor,
        _ => return None,
    };
    let rel = (root.value() + 12 - st.key.root.value()) % 12;
    (rel != 0).then_some((rel, quality))
}

/// The slot can still be replaced by SEC.DOM.
fn free(st: &State, slot: usize) -> bool {
    slot > 0 && !st.locked[slot] && !st.ctx.protected.get(slot).copied().unwrap_or(false)
}

fn dominant(st: &mut State, root: u8) -> ChordSpec {
    let pct = u32::from(st.ctx.complexity) * DOM9_PCT_PER_COMPLEXITY;
    let kind = if st.roll(pct) {
        ChordKind::Dom9
    } else {
        ChordKind::Dom7
    };
    ChordSpec::fixed((root + 7) % 12, kind)
}

/// Tries ii-V/x into slots `i - 2`, `i - 1`; restores the state if either replacement fails.
fn try_ii_v(st: &mut State, i: usize, root: u8, quality: Quality, v: ChordSpec) -> bool {
    let kind = match quality {
        Quality::Major => ChordKind::Min7,
        Quality::Minor => ChordKind::HalfDim7,
    };
    let ii = ChordSpec::fixed((root + 2) % 12, kind);
    let saved = (st.specs.clone(), st.roles.clone(), st.budget);
    if st.try_replace(i - 1, v, Role::SecDom { target: i })
        && st.try_replace(i - 2, ii, Role::PreII { target: i })
    {
        return true;
    }
    (st.specs, st.roles, st.budget) = saved;
    false
}

pub(super) fn apply(st: &mut State) {
    let n = st.specs.len();
    let mut candidates: Vec<usize> = (2..n).collect();
    let pct = st.chance(SECDOM_PCT, st.ctx.mul.secdom);
    while !candidates.is_empty() && st.budget > 0 {
        let weights: Vec<u32> = candidates
            .iter()
            .map(|&i| {
                let t = st.ctx.tension.get(i - 1).copied().unwrap_or(0);
                place_weight(t, ChordKind::Dom7)
            })
            .collect();
        let i = candidates.swap_remove(st.rng.weighted(&weights));
        if !st.roll(pct) || !free(st, i - 1) {
            continue;
        }
        let Some((root, quality)) = target(st, i) else {
            continue;
        };
        let v = dominant(st, root);
        let ii_v_fits = st.ctx.complexity >= 3 && i >= 3 && free(st, i - 2) && st.budget >= 2;
        if ii_v_fits && st.roll(II_V_PCT) && try_ii_v(st, i, root, quality, v) {
            st.lock(i - 2);
        } else if !st.try_replace(i - 1, v, Role::SecDom { target: i }) {
            continue;
        }
        st.lock(i - 1);
        st.lock(i);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::profile::profile;
    use super::super::super::style::deco_mul;
    use super::super::super::{form, generate_base, generate_chords, GenParams, Style};
    use super::super::{DecoCtx, Role, State};
    use super::*;
    use crate::{Deco, Key, PitchClass, Scale};

    const ONLY: Deco = Deco {
        secdom: true,
        borrow: false,
        tritone: false,
        slash: false,
        pedal: false,
        amount: 10,
    };

    struct Out {
        base: Vec<ChordSpec>,
        protected: Vec<bool>,
        specs: Vec<ChordSpec>,
        roles: Vec<Role>,
    }

    /// Runs SEC.DOM alone as `decorate` would.
    fn run(key: Key, p: &GenParams) -> Out {
        let b = generate_base(key, p);
        let tension = form::tension_curve(p.bars, p.phrase_bars, p.tension.min(10));
        let ctx = DecoCtx {
            protected: &b.protected,
            closed: b.closed,
            tension: &tension,
            complexity: p.complexity.min(10),
            prof: profile(key.scale),
            mul: deco_mul(p.style),
        };
        let mut st = State::new(key, b.specs.clone(), &ctx, p.deco.amount, p.seed);
        apply(&mut st);
        Out {
            base: b.specs.clone(),
            protected: b.protected.clone(),
            specs: st.specs,
            roles: st.roles,
        }
    }

    fn each_case(mut f: impl FnMut(Key, GenParams)) {
        for style in Style::ALL {
            for scale in Scale::ALL {
                for root in [0, 2, 7, 9] {
                    let key = Key::new(PitchClass::new(root), scale);
                    for seed in 0..60 {
                        let p = GenParams {
                            style,
                            bars: [4, 8, 12, 16][(seed % 4) as usize],
                            complexity: [1, 3, 6, 10][(seed / 4 % 4) as usize],
                            seed,
                            deco: ONLY,
                            ..GenParams::default()
                        };
                        f(key, p);
                    }
                }
            }
        }
    }

    fn rel(key: Key, spec: &ChordSpec) -> u8 {
        (spec.root_pitch_class(key).value() + 12 - key.root.value()) % 12
    }

    fn kind(spec: &ChordSpec) -> Option<ChordKind> {
        match spec.body {
            crate::ChordBody::Fixed { kind, .. } => Some(kind),
            crate::ChordBody::Scale { .. } => None,
        }
    }

    fn symbol(key: Key, spec: &ChordSpec) -> String {
        const NAMES: [&str; 12] = [
            "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        let pcs = spec.pitch_classes(key);
        let r = pcs[0];
        let ivs: Vec<u8> = pcs
            .iter()
            .map(|p| (p.value() + 12 - r.value()) % 12)
            .collect();
        let k = ChordKind::from_intervals(&ivs).map_or("?", ChordKind::symbol);
        format!("{}{k}", NAMES[usize::from(r.value())])
    }

    #[test]
    fn invariants_hold() {
        each_case(|key, p| {
            let o = run(key, &p);
            assert_eq!(o.specs.len(), o.base.len(), "{p:?}");
            assert_eq!(o.specs.first(), o.base.first(), "{p:?}");
            assert_eq!(o.roles.first(), Some(&Role::Base), "{p:?}");
            for i in 0..o.specs.len() {
                if o.protected[i] {
                    assert_eq!(o.specs[i], o.base[i], "protected {i} {p:?}");
                }
                match o.roles[i] {
                    Role::Base => assert_eq!(o.specs[i], o.base[i], "{p:?}"),
                    Role::SecDom { target } => {
                        assert_eq!(target, i + 1, "{p:?}");
                        let t = &o.specs[target];
                        let x = rel(key, t);
                        assert_ne!(x, 0, "V/I {p:?}");
                        let pcs = t.pitch_classes(key);
                        let has = |iv| pcs.contains(&pcs[0].transpose(iv));
                        assert!(has(7) && has(3) != has(4), "target quality {p:?}");
                        assert_eq!(rel(key, &o.specs[i]), (x + 7) % 12, "{p:?}");
                        assert!(
                            matches!(kind(&o.specs[i]), Some(ChordKind::Dom7 | ChordKind::Dom9)),
                            "{p:?}"
                        );
                    }
                    Role::PreII { target } => {
                        assert_eq!(target, i + 2, "{p:?}");
                        assert_eq!(o.roles[i + 1], Role::SecDom { target }, "{p:?}");
                        let t = &o.specs[target];
                        let x = rel(key, t);
                        assert_eq!(rel(key, &o.specs[i]), (x + 2) % 12, "{p:?}");
                        let pcs = t.pitch_classes(key);
                        let major = pcs.contains(&pcs[0].transpose(4));
                        let want = if major {
                            ChordKind::Min7
                        } else {
                            ChordKind::HalfDim7
                        };
                        assert_eq!(kind(&o.specs[i]), Some(want), "{p:?}");
                        assert!(p.complexity >= 3, "{p:?}");
                    }
                    r => panic!("unexpected role {r:?} {p:?}"),
                }
            }
        });
    }

    #[test]
    fn matches_decorate_and_is_deterministic() {
        each_case(|key, p| {
            let o = run(key, &p);
            assert_eq!(generate_chords(key, &p), o.specs, "{p:?}");
            assert_eq!(generate_chords(key, &p), o.specs, "{p:?}");
        });
    }

    #[test]
    fn off_or_zero_is_base() {
        each_case(|key, p| {
            let base = generate_base(key, &p).specs;
            let off = GenParams {
                deco: Deco {
                    secdom: false,
                    ..ONLY
                },
                ..p
            };
            assert_eq!(generate_chords(key, &off), base, "{p:?}");
            let zero = GenParams {
                deco: Deco { amount: 0, ..ONLY },
                ..p
            };
            assert_eq!(generate_chords(key, &zero), base, "{p:?}");
        });
    }

    /// Share of progressions (>= 8 bars, Classic/Pop) with a secondary dominant at amount 10.
    #[test]
    fn frequent_at_full_amount() {
        let (mut total, mut with, mut ii_v) = (0, 0, 0);
        each_case(|key, p| {
            if p.bars < 8 || p.style == Style::Modal {
                return;
            }
            let o = run(key, &p);
            total += 1;
            if o.roles.iter().any(|r| matches!(r, Role::SecDom { .. })) {
                with += 1;
            }
            if o.roles.iter().any(|r| matches!(r, Role::PreII { .. })) {
                ii_v += 1;
            }
        });
        println!("secdom {with}/{total}, ii-V {ii_v}/{total}");
        assert!(with * 100 >= total * 85, "secdom {with}/{total}");
        assert!(ii_v > 0);
    }

    #[test]
    fn c_major_example() {
        let key = Key::new(PitchClass::C, Scale::Major);
        let base: Vec<ChordSpec> = [0, 5, 1, 4]
            .iter()
            .map(|&d| ChordSpec::scale(d, crate::ChordType::Triad))
            .collect();
        let protected = [true, false, false, true];
        let tension = [0, 1, 2, 3];
        let ctx = DecoCtx {
            protected: &protected,
            closed: false,
            tension: &tension,
            complexity: 0,
            prof: profile(Scale::Major),
            mul: deco_mul(Style::Pop),
        };
        // Only Dm (slot 2) is a target with a free slot before it: C-A7-Dm-G.
        let seed = (0..100)
            .find(|&s| {
                let mut st = State::new(key, base.clone(), &ctx, 10, s);
                apply(&mut st);
                st.roles[1] == Role::SecDom { target: 2 }
            })
            .expect("some seed decorates");
        let mut st = State::new(key, base.clone(), &ctx, 10, seed);
        apply(&mut st);
        let s: Vec<String> = st.specs.iter().map(|c| symbol(key, c)).collect();
        assert_eq!(s, ["C", "A7", "Dm", "G"]);
        assert!(st.locked[1] && st.locked[2]);
    }

    #[test]
    #[ignore = "prints examples"]
    fn print_examples() {
        for (key, seeds) in [
            (Key::new(PitchClass::C, Scale::Major), 0..12),
            (Key::new(PitchClass::new(9), Scale::NaturalMinor), 0..12),
        ] {
            for seed in seeds {
                let p = GenParams {
                    bars: 8,
                    seed,
                    deco: ONLY,
                    ..GenParams::default()
                };
                let o = run(key, &p);
                let b: Vec<String> = o.base.iter().map(|c| symbol(key, c)).collect();
                let s: Vec<String> = o.specs.iter().map(|c| symbol(key, c)).collect();
                println!("{key:?} {seed}: {} => {}", b.join("-"), s.join("-"));
            }
        }
    }
}
