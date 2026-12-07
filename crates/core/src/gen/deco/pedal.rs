//! PEDAL: 2-4 slots over a common bass, tonic at the start, dominant before a cadence (HZ-12).
//!
//! Only the bass changes, so pedals do not count against the cap. Pedal slots get [`Role::Pedal`]
//! and are locked, which keeps SLASH away from them.

use super::{Role, State};
use crate::ChordSpec;

const TONIC: u8 = 0;
const DOMINANT: u8 = 7;
const MAX_RUN: usize = 4;

/// Semitones of `spec`'s root above the key root.
fn root_rel(st: &State, spec: &ChordSpec) -> u8 {
    (spec.root_pitch_class(st.key).value() + 12 - st.key.root.value()) % 12
}

fn bass_rel(st: &State, spec: &ChordSpec) -> u8 {
    (spec.bass_pitch_class(st.key).value() + 12 - st.key.root.value()) % 12
}

/// No chord tone a semitone above the pedal (no b9 against the bass).
fn consonant(st: &State, spec: &ChordSpec, pedal: u8) -> bool {
    let b9 = st.key.root.transpose(i32::from(pedal) + 1);
    !spec.pitch_classes(st.key).contains(&b9)
}

/// The first chord of a run holds the pedal or lies a fourth/fifth from it.
fn anchors(st: &State, spec: &ChordSpec, pedal: u8) -> bool {
    let pc = st.key.root.transpose(i32::from(pedal));
    let d = (root_rel(st, spec) + 12 - pedal) % 12;
    d == 5 || d == 7 || spec.pitch_classes(st.key).contains(&pc)
}

/// Slot `i` may sit inside a run on `pedal` (slot 0 only as the untouched tonic start).
fn fits(st: &State, i: usize, pedal: u8) -> bool {
    let s = &st.specs[i];
    s.bass.is_none()
        && consonant(st, s, pedal)
        && if i == 0 {
            root_rel(st, s) == pedal
        } else {
            !st.locked[i] && !st.ctx.protected.get(i).copied().unwrap_or(false)
        }
}

/// Puts the run `start..start + len` over `pedal`; all slots were checked by [`fits`].
fn place(st: &mut State, start: usize, len: usize, pedal: u8) {
    for i in start..start + len {
        let s = st.specs[i];
        if root_rel(st, &s) != pedal {
            let applied = st.try_replace(i, s.with_bass(pedal), Role::Pedal);
            debug_assert!(applied);
        }
        st.roles[i] = Role::Pedal;
        st.lock(i);
    }
}

/// Slots next to `start..end` already sounding over `pedal` (e.g. the V of a cadence), which
/// lengthen the common bass: `(before, after)`.
fn extension(st: &State, start: usize, end: usize, pedal: u8) -> (usize, usize) {
    let on = |i: usize| bass_rel(st, &st.specs[i]) == pedal;
    let before = (0..start).rev().take_while(|&i| on(i)).count();
    let after = (end..st.specs.len()).take_while(|&i| on(i)).count();
    (before, after)
}

/// Whether the run `start..start + len` is valid: every slot fits, at least one bass changes,
/// the common bass (with the neighbours already on the pedal) spans 2-4 slots and its first
/// chord anchors the pedal.
fn valid(st: &State, start: usize, len: usize, pedal: u8) -> bool {
    let end = start + len;
    if len == 0 || end > st.specs.len() {
        return false;
    }
    let (before, after) = extension(st, start, end, pedal);
    (2..=MAX_RUN).contains(&(before + len + after))
        && (start..end).all(|i| fits(st, i, pedal))
        && (start..end).any(|i| root_rel(st, &st.specs[i]) != pedal)
        && anchors(st, &st.specs[start - before], pedal)
}

/// Picks a run length (random preference for a 2-4 slot common bass, shorter if needed) for a
/// run starting at `anchor`, or ending right before it when `ends_at_anchor`.
fn pick_len(st: &mut State, pedal: u8, anchor: usize, ends_at_anchor: bool) -> Option<usize> {
    let want = 2 + st.rng.below(MAX_RUN - 1);
    (1..=want).rev().find(|&len| {
        if ends_at_anchor {
            anchor >= len && valid(st, anchor - len, len, pedal)
        } else {
            valid(st, anchor, len, pedal)
        }
    })
}

pub(super) fn apply(st: &mut State) {
    let n = st.specs.len();
    if n < 3 {
        return;
    }
    let pct = st.chance(40, st.ctx.mul.pedal);
    let protected = |i: usize| st.ctx.protected.get(i).copied().unwrap_or(false);

    // Tonic pedal from slot 0.
    if root_rel(st, &st.specs[0]) == TONIC && st.roll(pct) {
        if let Some(len) = pick_len(st, TONIC, 0, false) {
            place(st, 0, len, TONIC);
        }
    }

    // Dominant pedal right before the cadence block that closes on the tonic.
    for t in 2..n {
        if !protected(t) || root_rel(st, &st.specs[t]) != TONIC || !st.roll(pct) {
            continue;
        }
        let mut c = t;
        while c > 1 && protected(c - 1) {
            c -= 1;
        }
        if let Some(len) = pick_len(st, DOMINANT, c, true) {
            place(st, c - len, len, DOMINANT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{generate_chords, generate_inner, Deco, GenParams, Style};
    use super::*;
    use crate::{Key, PitchClass, Scale};

    const PEDAL_ONLY: Deco = Deco {
        secdom: false,
        borrow: false,
        tritone: false,
        slash: false,
        pedal: true,
        amount: 10,
    };

    fn each(mut f: impl FnMut(Key, GenParams)) {
        for scale in Scale::ALL {
            for root in 0..12 {
                let key = Key::new(PitchClass::new(root), scale);
                for seed in 0..40 {
                    let p = GenParams {
                        style: [Style::Pop, Style::Modal][(seed % 2) as usize],
                        bars: [4, 8, 12, 16][(seed / 2 % 4) as usize],
                        seed,
                        deco: PEDAL_ONLY,
                        ..GenParams::default()
                    };
                    f(key, p);
                }
            }
        }
    }

    #[test]
    fn pedal_runs_keep_harmony_and_avoid_b9() {
        let (mut slots, mut pedalled, mut runs) = (0usize, 0usize, 0usize);
        each(|key, p| {
            let base = generate_inner(key, &p).0;
            let out = generate_chords(key, &p);
            assert_eq!(out.len(), base.len());
            assert_eq!(out[0], base[0], "{p:?}");
            for (o, b) in out.iter().zip(&base) {
                assert_eq!(o.body, b.body, "{p:?}");
                assert_eq!(b.bass, None);
                if let Some(bass) = o.bass {
                    assert!(bass == 0 || bass == 7, "{p:?}");
                    let b9 = key.root.transpose(i32::from(bass) + 1);
                    assert!(!o.pitch_classes(key).contains(&b9), "b9 {p:?} {o:?}");
                    assert_ne!(o.bass_pitch_class(key), o.root_pitch_class(key));
                }
            }
            // Maximal runs of a common bass pitch class holding a pedal are 2-4 slots long.
            let bass: Vec<_> = out.iter().map(|s| s.bass_pitch_class(key)).collect();
            let mut i = 0;
            while i < out.len() {
                let mut j = i + 1;
                while j < out.len() && bass[j] == bass[i] {
                    j += 1;
                }
                if out[i..j].iter().any(|s| s.bass.is_some()) {
                    assert!((2..=4).contains(&(j - i)), "run {i}..{j} {p:?} {out:?}");
                    runs += 1;
                }
                i = j;
            }
            assert_eq!(generate_chords(key, &p), out, "determinism");
            slots += out.len();
            pedalled += out.iter().filter(|s| s.bass.is_some()).count();
        });
        let share = pedalled as f64 / slots as f64;
        eprintln!("pedal: {runs} runs, {pedalled}/{slots} slots with a pedal bass ({share:.3})");
        assert!(runs > 500, "{runs}");
        assert!((0.03..0.4).contains(&share), "{share}");
    }

    #[test]
    fn tonic_pedal_example_in_c_major() {
        use super::super::super::profile::profile;
        use super::super::super::style::deco_mul;
        use super::super::{DecoCtx, State};
        use crate::ChordType;
        let key = Key::new(PitchClass::C, Scale::Major);
        let base: Vec<ChordSpec> = [0, 3, 4, 5, 3, 4, 0]
            .iter()
            .map(|&d| ChordSpec::scale(d, ChordType::Triad))
            .collect();
        let protected = [true, false, false, false, false, true, true];
        let tension = [0; 7];
        let ctx = DecoCtx {
            protected: &protected,
            closed: true,
            tension: &tension,
            complexity: 3,
            prof: profile(Scale::Major),
            mul: deco_mul(Style::Pop),
        };
        let mut hits = 0;
        for seed in 0..200 {
            let mut st = State::new(key, base.clone(), &ctx, 10, seed);
            apply(&mut st);
            if st.specs[1].bass == Some(0) {
                hits += 1;
                assert_eq!(st.roles[1], Role::Pedal);
                assert!(st.locked[1]);
            }
            // No pedal on the cadence slots, F/G before the final C is a dominant pedal at most.
            assert_eq!(st.specs[5..], base[5..]);
            for s in &st.specs {
                assert!(matches!(s.bass, None | Some(0) | Some(7)));
            }
        }
        assert!(hits > 40, "{hits}");
    }
}
