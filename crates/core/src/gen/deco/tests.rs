use super::super::profile::profile;
use super::super::style::deco_mul;
use super::super::{generate_chords, generate_inner, Ending, GenParams, Style};
use super::*;
use crate::{ChordBody, ChordType, Func, PitchClass, Scale};

const ALL_ON: Deco = Deco {
    secdom: true,
    borrow: true,
    tritone: true,
    slash: true,
    pedal: true,
    amount: 10,
};

fn ctx<'a>(protected: &'a [bool], tension: &'a [u8], closed: bool) -> DecoCtx<'a> {
    DecoCtx {
        protected,
        closed,
        tension,
        complexity: 3,
        prof: profile(Scale::Major),
        mul: deco_mul(Style::Pop),
    }
}

fn each_case(mut f: impl FnMut(Key, GenParams)) {
    for style in Style::ALL {
        for scale in Scale::ALL {
            for root in 0..12 {
                let key = Key::new(PitchClass::new(root), scale);
                for seed in 0..50 {
                    let p = GenParams {
                        style,
                        bars: [1, 4, 8, 12][(seed % 4) as usize],
                        seed,
                        ..GenParams::default()
                    };
                    f(key, p);
                }
            }
        }
    }
}

#[test]
fn off_or_zero_amount_is_identity() {
    each_case(|key, p| {
        let base = generate_inner(key, &p).0;
        assert_eq!(generate_chords(key, &p), base, "{p:?}");
        let zero = GenParams {
            deco: Deco {
                amount: 0,
                ..ALL_ON
            },
            ..p
        };
        assert_eq!(generate_chords(key, &zero), base, "{zero:?}");
    });
}

#[test]
fn keeps_length_and_first_slot() {
    each_case(|key, p| {
        let base = generate_inner(key, &p).0;
        let on = GenParams { deco: ALL_ON, ..p };
        let out = generate_chords(key, &on);
        assert_eq!(out.len(), base.len(), "{on:?}");
        assert_eq!(out.first(), base.first(), "{on:?}");
    });
}

#[test]
fn try_replace_keeps_rules_and_slots() {
    let key = Key::new(PitchClass::C, Scale::Major);
    let base: Vec<ChordSpec> = [0, 3, 4, 5]
        .iter()
        .map(|&d| ChordSpec::scale(d, ChordType::Triad))
        .collect();
    let protected = [true, false, false, true];
    let tension = [0; 4];
    let c = ctx(&protected, &tension, false);
    let mut st = State::new(key, base.clone(), &c, 10, 1);
    assert_eq!(st.budget, 2);

    // F (IV) right after F: equal neighbours by root pitch class.
    assert!(!st.try_replace(2, ChordSpec::fixed(5, ChordKind::Dom7), Role::SubV));
    // Slot 0 and protected slots (except for TRITONE).
    assert!(!st.try_replace(0, ChordSpec::fixed(9, ChordKind::Dom7), Role::Borrowed));
    assert!(!st.try_replace(3, ChordSpec::fixed(10, ChordKind::Maj), Role::Borrowed));
    assert_eq!(st.specs, base);
    assert_eq!(st.budget, 2);

    // A7 (V7/ii) instead of F: accepted.
    let a7 = ChordSpec::fixed(9, ChordKind::Dom7);
    assert!(st.try_replace(1, a7, Role::SecDom { target: 2 }));
    assert_eq!(st.specs[1], a7);
    assert_eq!(st.roles[1], Role::SecDom { target: 2 });
    assert_eq!(st.budget, 1);
    assert!(st.try_replace(3, ChordSpec::fixed(1, ChordKind::Dom7), Role::SubV));

    st.lock(2);
    assert!(!st.try_replace(2, ChordSpec::fixed(8, ChordKind::Maj), Role::Borrowed));
}

#[test]
fn cap_limits_harmonic_changes() {
    assert_eq!(cap(8, 5), 2);
    assert_eq!(cap(8, 10), 4);
    assert_eq!(cap(1, 1), 1);
    assert_eq!(cap(16, 0), 0);
    assert_eq!(cap(4, 99), 2);

    let key = Key::new(PitchClass::C, Scale::Major);
    let base: Vec<ChordSpec> = [0, 3, 5, 1, 4, 3, 1, 4]
        .iter()
        .map(|&d| ChordSpec::scale(d, ChordType::Triad))
        .collect();
    let protected = [false; 8];
    let tension = [0; 8];
    let c = ctx(&protected, &tension, false);
    let mut st = State::new(key, base, &c, 3, 7);
    assert_eq!(st.budget, 2);
    let bb = ChordSpec::fixed(10, ChordKind::Maj);
    assert!(st.try_replace(1, bb, Role::Borrowed));
    assert!(st.try_replace(5, bb, Role::Borrowed));
    assert!(!st.try_replace(7, bb, Role::Borrowed));
    // Bass-only changes do not count against the cap.
    let slash = st.specs[3].with_bass(5);
    assert!(st.try_replace(3, slash, Role::Slash));
    let pedal = st.specs[4].with_bass(0);
    assert!(st.try_replace(4, pedal, Role::Pedal));
}

#[test]
fn chance_weight_and_style_multipliers() {
    let key = Key::new(PitchClass::C, Scale::Major);
    let base = vec![ChordSpec::scale(0, ChordType::Triad); 4];
    let protected = [false; 4];
    let tension = [0; 4];
    let c = ctx(&protected, &tension, false);
    let mut st = State::new(key, base, &c, 5, 3);
    assert_eq!(st.chance(40, 100), 20);
    assert_eq!(st.chance(40, 25), 5);
    assert!(!st.roll(0));
    assert!(st.roll(100));

    assert_eq!(place_weight(0, ChordKind::Maj), 8);
    assert_eq!(place_weight(3, ChordKind::Dom7), 8);
    assert_eq!(place_weight(0, ChordKind::Dim7), 2);

    let modal = deco_mul(Style::Modal);
    assert_eq!((modal.secdom, modal.tritone, modal.borrow), (25, 25, 150));
    for s in [Style::Classic, Style::Pop] {
        let m = deco_mul(s);
        assert!([m.secdom, m.borrow, m.tritone, m.slash, m.pedal]
            .iter()
            .all(|&x| x == 100));
    }
}

const BORROW_ONLY: Deco = Deco {
    secdom: false,
    borrow: true,
    tritone: false,
    slash: false,
    pedal: false,
    amount: 10,
};

struct BorrowRun {
    base: Vec<ChordSpec>,
    specs: Vec<ChordSpec>,
    roles: Vec<Role>,
    closed: bool,
}

fn run_borrow(key: Key, p: &GenParams, amount: u8) -> BorrowRun {
    let base = super::super::generate_base(key, p);
    let tension = super::super::form::tension_curve(p.bars, p.phrase_bars, p.tension.min(10));
    let c = DecoCtx {
        protected: &base.protected,
        closed: base.closed,
        tension: &tension,
        complexity: p.complexity.min(10),
        prof: profile(key.scale),
        mul: deco_mul(p.style),
    };
    let mut st = State::new(key, base.specs.clone(), &c, amount, p.seed);
    borrow::apply(&mut st);
    BorrowRun {
        base: base.specs.clone(),
        specs: st.specs,
        roles: st.roles,
        closed: base.closed,
    }
}

fn base_degree(spec: &ChordSpec) -> usize {
    match spec.body {
        ChordBody::Scale { degree, .. } => degree % 7,
        ChordBody::Fixed { .. } => panic!("base chord is not diatonic: {spec:?}"),
    }
}

fn fixed_root(spec: &ChordSpec) -> u8 {
    match spec.body {
        ChordBody::Fixed { root, .. } => root % 12,
        ChordBody::Scale { .. } => panic!("borrowed chord is diatonic: {spec:?}"),
    }
}

#[test]
fn borrow_keeps_source_scale_function_and_spacing() {
    let (mut borrowed, mut slots, mut picardy) = (0usize, 0usize, 0usize);
    for style in Style::ALL {
        for scale in Scale::ALL {
            let major = borrow::major_tonic(scale);
            let src = borrow::source(scale);
            for root in 0..12 {
                let key = Key::new(PitchClass::new(root), scale);
                let src_pcs = Key::new(key.root, src).pitch_classes();
                for seed in 0..30 {
                    let p = GenParams {
                        style,
                        bars: [4, 8, 12, 16][(seed % 4) as usize],
                        seed,
                        ending: [Ending::Loop, Ending::Authentic, Ending::Plagal]
                            [(seed % 3) as usize],
                        deco: BORROW_ONLY,
                        ..GenParams::default()
                    };
                    let r = run_borrow(key, &p, 10);
                    let n = r.base.len();
                    assert_eq!(r.specs.len(), n, "{p:?}");
                    assert_eq!(r.specs[0], r.base[0], "{p:?}");
                    assert_eq!(generate_chords(key, &p), r.specs, "{p:?}");
                    assert_eq!(run_borrow(key, &p, 10).specs, r.specs, "{p:?}");
                    let zero = GenParams {
                        deco: Deco {
                            amount: 0,
                            ..BORROW_ONLY
                        },
                        ..p
                    };
                    assert_eq!(generate_chords(key, &zero), r.base, "{p:?}");
                    slots += n - 1;
                    for i in 0..n {
                        match r.roles[i] {
                            Role::Base => assert_eq!(r.specs[i], r.base[i], "{p:?}"),
                            Role::Borrowed => {
                                borrowed += 1;
                                assert!(i > 0);
                                let pcs = r.specs[i].pitch_classes(key);
                                assert!(pcs.iter().all(|pc| src_pcs.contains(pc)), "{p:?} {i}");
                                let rt = fixed_root(&r.specs[i]);
                                let s = src.intervals().iter().position(|&x| x == rt);
                                let s = s.expect("root in the source scale");
                                assert_eq!(
                                    Func::of_degree(s),
                                    Func::of_degree(base_degree(&r.base[i])),
                                    "{p:?} slot {i}"
                                );
                                if i + 1 < n && r.roles[i + 1] == Role::Borrowed {
                                    let target = r.base.get(i + 2).map(base_degree);
                                    assert!(
                                        major
                                            && rt == 8
                                            && fixed_root(&r.specs[i + 1]) == 10
                                            && target == Some(0),
                                        "adjacent borrowed outside bVI-bVII-I: {p:?} slot {i}"
                                    );
                                    assert!(i == 1 || r.roles[i - 1] != Role::Borrowed);
                                }
                            }
                            Role::Picardy => {
                                picardy += 1;
                                assert!(i + 1 == n && r.closed && !major, "{p:?}");
                                assert_eq!(base_degree(&r.base[i]), 0);
                                assert_eq!(fixed_root(&r.specs[i]), 0);
                                let third = key.root.transpose(4);
                                assert!(r.specs[i].pitch_classes(key).contains(&third));
                            }
                            other => panic!("unexpected role {other:?}"),
                        }
                    }
                }
            }
        }
    }
    let share = borrowed as f64 / slots as f64;
    eprintln!("BORROW share {share:.3} ({borrowed}/{slots}), picardy {picardy}");
    assert!(share > 0.05 && share < 0.5, "{share}");
    assert!(picardy > 0);
}

/// Seeds 0..200 of BORROW alone on `degrees` (triads); returns every distinct result.
fn borrow_examples(
    key: Key,
    degrees: &[usize],
    protected: &[bool],
    closed: bool,
) -> Vec<Vec<ChordSpec>> {
    let base: Vec<ChordSpec> = degrees
        .iter()
        .map(|&d| ChordSpec::scale(d, ChordType::Triad))
        .collect();
    let tension = vec![0; base.len()];
    let c = ctx(protected, &tension, closed);
    let mut out: Vec<Vec<ChordSpec>> = Vec::new();
    for seed in 0..200 {
        let mut st = State::new(key, base.clone(), &c, 10, seed);
        borrow::apply(&mut st);
        if !out.contains(&st.specs) {
            out.push(st.specs);
        }
    }
    out
}

#[test]
fn borrow_examples_c_major_and_a_minor() {
    let s = |d| ChordSpec::scale(d, ChordType::Triad);
    let f = ChordSpec::fixed;
    let c = Key::new(PitchClass::C, Scale::Major);
    let got = borrow_examples(c, &[0, 3, 0, 4], &[true, false, false, false], false);
    assert!(
        got.contains(&vec![s(0), f(5, ChordKind::Min), s(0), s(4)]),
        "{got:?}"
    );

    // C-F-Am-G-C: bVI-bVII-I gives C-F-Ab-Bb-C.
    let got = borrow_examples(
        c,
        &[0, 3, 5, 4, 0],
        &[true, false, false, false, true],
        true,
    );
    let pattern = vec![
        s(0),
        s(3),
        f(8, ChordKind::Maj),
        f(10, ChordKind::Maj),
        s(0),
    ];
    assert!(got.contains(&pattern), "{got:?}");

    // A minor, closed: Am-Dm-Em-Am -> E7, D and the Picardy A major.
    let a = Key::new(PitchClass::new(9), Scale::NaturalMinor);
    let got = borrow_examples(a, &[0, 3, 4, 0], &[true, false, false, true], true);
    let has = |slot: usize, spec: ChordSpec| got.iter().any(|g| g[slot] == spec);
    assert!(has(2, f(7, ChordKind::Dom7)), "{got:?}");
    assert!(has(1, f(5, ChordKind::Maj)), "{got:?}");
    assert!(has(3, f(0, ChordKind::Maj)), "{got:?}");
}

const BASS_ONLY: Deco = Deco {
    secdom: false,
    borrow: false,
    tritone: false,
    slash: true,
    pedal: true,
    amount: 10,
};

/// Pop and Modal over 7 scales x 12 keys x 40 seeds, with `deco`.
fn each_bass_case(deco: Deco, mut f: impl FnMut(Key, GenParams)) {
    for scale in Scale::ALL {
        for root in 0..12 {
            let key = Key::new(PitchClass::new(root), scale);
            for seed in 0..40 {
                let p = GenParams {
                    style: [Style::Pop, Style::Modal][(seed % 2) as usize],
                    bars: [4, 8, 12, 16][(seed / 2 % 4) as usize],
                    seed,
                    deco,
                    ..GenParams::default()
                };
                f(key, p);
            }
        }
    }
}

fn step(a: PitchClass, b: PitchClass) -> u8 {
    let d = (a.value() + 12 - b.value()) % 12;
    d.min(12 - d)
}

#[test]
fn slash_basses_are_chord_tones_stepping_to_the_next_bass() {
    let only = Deco {
        pedal: false,
        ..BASS_ONLY
    };
    let (mut slots, mut slashed) = (0usize, 0usize);
    each_bass_case(only, |key, p| {
        let base = generate_inner(key, &p).0;
        let out = generate_chords(key, &p);
        assert_eq!(out.len(), base.len());
        assert_eq!(out[0], base[0], "{p:?}");
        let n = out.len();
        for i in 0..n {
            assert_eq!(out[i].body, base[i].body, "{p:?}");
            if out[i].bass.is_none() {
                continue;
            }
            let bass = out[i].bass_pitch_class(key);
            assert!(out[i].pitch_classes(key).contains(&bass), "{p:?} {out:?}");
            assert_ne!(bass, out[i].root_pitch_class(key), "{p:?}");
            let next = out[(i + 1) % n].bass_pitch_class(key);
            assert!(
                (1..=2).contains(&step(bass, next)),
                "{p:?} slot {i} {out:?}"
            );
            assert_ne!(bass, out[i - 1].bass_pitch_class(key), "{p:?}");
            slashed += 1;
        }
        assert_eq!(generate_chords(key, &p), out, "determinism");
        slots += n;
    });
    let share = slashed as f64 / slots as f64;
    eprintln!("slash: {slashed}/{slots} slots ({share:.3})");
    assert!((0.05..0.5).contains(&share), "{share}");
}

#[test]
fn slash_skips_pedal_slots() {
    let (mut slots, mut pedal, mut slash) = (0usize, 0usize, 0usize);
    each_bass_case(BASS_ONLY, |key, p| {
        let base = generate_inner(key, &p).0;
        let out = generate_chords(key, &p);
        assert_eq!(out[0], base[0], "{p:?}");
        let pedal_only = GenParams {
            deco: Deco {
                slash: false,
                ..BASS_ONLY
            },
            ..p
        };
        let pedalled = generate_chords(key, &pedal_only);
        for i in 0..out.len() {
            assert_eq!(out[i].body, base[i].body, "{p:?}");
            // PEDAL runs first with its own draws, so its slots survive SLASH unchanged.
            if pedalled[i].bass.is_some() {
                assert_eq!(out[i], pedalled[i], "{p:?}");
                pedal += 1;
            } else if out[i].bass.is_some() {
                let bass = out[i].bass_pitch_class(key);
                assert!(out[i].pitch_classes(key).contains(&bass), "{p:?}");
                assert_ne!(bass, out[i].root_pitch_class(key), "{p:?}");
                slash += 1;
            }
        }
        slots += out.len();
    });
    eprintln!("pedal + slash: {pedal} pedal, {slash} slash of {slots} slots");
    assert!(pedal > 0 && slash > 0);
}

#[test]
fn slash_examples_in_c_major() {
    let key = Key::new(PitchClass::C, Scale::Major);
    // C - G - C/E - F - Dm - G/B - C: I/3 before IV in slot 2, V/3 before I in slot 5.
    let base: Vec<ChordSpec> = [0, 4, 0, 3, 1, 4, 0]
        .iter()
        .map(|&d| ChordSpec::scale(d, ChordType::Triad))
        .collect();
    let protected = [true, false, false, false, false, false, false];
    let tension = [0; 7];
    let c = ctx(&protected, &tension, false);
    let (mut c_e, mut g_b) = (0, 0);
    for seed in 0..300 {
        let mut st = State::new(key, base.clone(), &c, 10, seed);
        slash::apply(&mut st);
        c_e += usize::from(st.specs[2].bass == Some(4)); // C/E -> F
        g_b += usize::from(st.specs[5].bass == Some(11)); // G/B -> C
        for (s, r) in st.specs.iter().zip(&st.roles) {
            assert_eq!(s.bass.is_some(), *r == Role::Slash);
        }
    }
    assert!(c_e > 50 && g_b > 50, "{c_e} {g_b}");

    // C - Em - A7/C# -> Dm after SEC.DOM: the secondary dominant is not locked, its target is.
    let base: Vec<ChordSpec> = [0, 2, 0, 3, 4, 0, 4]
        .iter()
        .map(|&d| ChordSpec::scale(d, ChordType::Triad))
        .collect();
    let mut st = State::new(key, base, &c, 10, 0);
    assert!(st.try_replace(
        2,
        ChordSpec::fixed(9, ChordKind::Dom7),
        Role::SecDom { target: 3 }
    ));
    st.specs[3] = ChordSpec::scale(1, ChordType::Triad);
    st.lock(3);
    let mut hit = false;
    for seed in 0..100 {
        let mut s2 = State::new(key, st.specs.clone(), &c, 10, seed);
        s2.locked[3] = true;
        slash::apply(&mut s2);
        assert_eq!(s2.specs[3].bass, None);
        hit |= s2.specs[2].bass == Some(1);
    }
    assert!(hit, "A7/C# never chosen");
}

const TRITONE_ONLY: Deco = Deco {
    secdom: false,
    borrow: false,
    tritone: true,
    slash: false,
    pedal: false,
    amount: 10,
};

struct TritoneRun {
    base: Vec<ChordSpec>,
    /// After the techniques before TRITONE.
    before: Vec<ChordSpec>,
    before_roles: Vec<Role>,
    specs: Vec<ChordSpec>,
    roles: Vec<Role>,
}

/// Runs SEC.DOM (if on) and TRITONE as `decorate` would.
fn run_tritone(key: Key, p: &GenParams) -> TritoneRun {
    let base = super::super::generate_base(key, p);
    let tension = super::super::form::tension_curve(p.bars, p.phrase_bars, p.tension.min(10));
    let c = DecoCtx {
        protected: &base.protected,
        closed: base.closed,
        tension: &tension,
        complexity: p.complexity.min(10),
        prof: profile(key.scale),
        mul: deco_mul(p.style),
    };
    let mut st = State::new(key, base.specs.clone(), &c, p.deco.amount, p.seed);
    if p.deco.secdom {
        secdom::apply(&mut st);
    }
    let (before, before_roles) = (st.specs.clone(), st.roles.clone());
    tritone::apply(&mut st);
    TritoneRun {
        base: base.specs.clone(),
        before,
        before_roles,
        specs: st.specs,
        roles: st.roles,
    }
}

fn kind_of_fixed(spec: &ChordSpec) -> Option<ChordKind> {
    match spec.body {
        ChordBody::Fixed { kind, .. } => Some(kind),
        ChordBody::Scale { .. } => None,
    }
}

#[test]
fn tritone_resolves_down_a_semitone_and_keeps_targets() {
    let (mut progs, mut with, mut subv, mut slots) = (0usize, 0usize, 0usize, 0usize);
    for deco in [
        TRITONE_ONLY,
        Deco {
            secdom: true,
            ..TRITONE_ONLY
        },
    ] {
        for style in Style::ALL {
            for scale in Scale::ALL {
                for root in [0, 2, 7, 9] {
                    let key = Key::new(PitchClass::new(root), scale);
                    for seed in 0..40 {
                        let p = GenParams {
                            style,
                            bars: [4, 8, 12, 16][(seed % 4) as usize],
                            complexity: [1, 3, 6, 10][(seed / 4 % 4) as usize],
                            seed,
                            deco,
                            ..GenParams::default()
                        };
                        let r = run_tritone(key, &p);
                        let n = r.base.len();
                        assert_eq!(r.specs.len(), n, "{p:?}");
                        assert_eq!(r.specs[0], r.base[0], "{p:?}");
                        assert_eq!(generate_chords(key, &p), r.specs, "{p:?}");
                        assert_eq!(run_tritone(key, &p).specs, r.specs, "{p:?}");
                        let zero = GenParams {
                            deco: Deco { amount: 0, ..deco },
                            ..p
                        };
                        assert_eq!(generate_chords(key, &zero), r.base, "{p:?}");
                        for (t, role) in r.before_roles.iter().enumerate() {
                            if let Role::SecDom { target } | Role::PreII { target } = *role {
                                assert_eq!(r.specs[target], r.before[target], "{p:?} {t}");
                            }
                        }
                        let mut any = false;
                        for i in 0..n {
                            if r.roles[i] != Role::SubV {
                                assert_eq!(r.specs[i], r.before[i], "{p:?} slot {i}");
                                continue;
                            }
                            any = true;
                            subv += 1;
                            assert!(i > 0);
                            assert!(
                                matches!(
                                    kind_of_fixed(&r.specs[i]),
                                    Some(ChordKind::Dom7 | ChordKind::Dom9)
                                ),
                                "{p:?} slot {i}"
                            );
                            let own = r.specs[i].root_pitch_class(key);
                            let next = r.specs[(i + 1) % n].root_pitch_class(key);
                            assert_eq!(next, own.transpose(-1), "{p:?} slot {i}");
                            let old = r.before[i].root_pitch_class(key);
                            assert_eq!(own, old.transpose(6), "{p:?} slot {i}");
                        }
                        if p.bars >= 8 && style != Style::Modal {
                            progs += 1;
                            with += usize::from(any);
                            slots += n - 1;
                        }
                    }
                }
            }
        }
    }
    let share = subv as f64 / slots as f64;
    eprintln!("TRITONE progressions {with}/{progs}, SubV slots {subv}/{slots} ({share:.3})");
    assert!(with * 100 >= progs * 30, "{with}/{progs}");
}

/// Every distinct result of seeds 0..200 on C major triads `degrees` (slot 0 and last protected).
fn tritone_examples(degrees: &[usize], secdom_on: bool) -> Vec<Vec<ChordSpec>> {
    let key = Key::new(PitchClass::C, Scale::Major);
    let base: Vec<ChordSpec> = degrees
        .iter()
        .map(|&d| ChordSpec::scale(d, ChordType::Triad))
        .collect();
    let n = base.len();
    let protected: Vec<bool> = (0..n).map(|i| i == 0 || i + 1 == n).collect();
    let tension = vec![0; n];
    let mut c = ctx(&protected, &tension, false);
    c.complexity = 0;
    let mut out: Vec<Vec<ChordSpec>> = Vec::new();
    for seed in 0..200 {
        let mut st = State::new(key, base.clone(), &c, 10, seed);
        if secdom_on {
            secdom::apply(&mut st);
        }
        tritone::apply(&mut st);
        if !out.contains(&st.specs) {
            out.push(st.specs);
        }
    }
    out
}

#[test]
fn tritone_examples_c_major() {
    let s = |d| ChordSpec::scale(d, ChordType::Triad);
    let f = ChordSpec::fixed;
    // C-F-Dm-G, looping back to C: G -> C becomes Db7 -> C.
    let got = tritone_examples(&[0, 3, 1, 4], false);
    assert!(
        got.contains(&vec![s(0), s(3), s(1), f(1, ChordKind::Dom7)]),
        "{got:?}"
    );
    // SEC.DOM gives C-A7-Dm-G; TRITONE turns A7 -> Dm into Eb7 -> Dm.
    let got = tritone_examples(&[0, 3, 1, 4], true);
    assert!(
        got.iter()
            .any(|g| g[1] == f(3, ChordKind::Dom7) && g[2] == s(1)),
        "{got:?}"
    );
}
