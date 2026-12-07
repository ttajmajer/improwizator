//! Property tests of the musical rules (diatonic version) and a printout for review.

use super::profile::{eligible, profile};
use super::repair::problems;
use super::*;
use crate::{Func, PitchClass, Scale};

const SEEDS: u64 = 200;
const BARS: [usize; 7] = [1, 2, 3, 4, 8, 12, 16];
const SLIDERS: [(u8, u8); 5] = [(0, 0), (5, 5), (10, 10), (0, 10), (10, 0)];
const ENDINGS: [Ending; 4] = [
    Ending::Loop,
    Ending::Authentic,
    Ending::Plagal,
    Ending::Half,
];
const TONAL: [Style; 2] = [Style::Pop, Style::Modal];

fn params(style: Style, bars: usize, sliders: (u8, u8), ending: Ending, seed: u64) -> GenParams {
    GenParams {
        style,
        bars,
        complexity: sliders.0,
        tension: sliders.1,
        ending,
        seed,
        ..GenParams::default()
    }
}

fn degrees(specs: &[ChordSpec]) -> Vec<usize> {
    specs.iter().map(phrase::degree_of).collect()
}

fn funcs(scale: Scale, specs: &[ChordSpec]) -> Vec<Func> {
    let prof = profile(scale);
    degrees(specs).iter().map(|&d| prof.funcs[d]).collect()
}

/// Calls `f` for every combination of the property grid.
fn for_each(seeds: u64, mut f: impl FnMut(&GenParams, Key, &[ChordSpec])) {
    for style in TONAL {
        for scale in Scale::ALL {
            for root in [0u8, 7] {
                let key = Key::new(PitchClass::new(root), scale);
                for bars in BARS {
                    for sliders in SLIDERS {
                        for ending in ENDINGS {
                            for seed in 0..seeds {
                                let p = params(style, bars, sliders, ending, seed);
                                let (specs, fallback) = generate_inner(key, &p);
                                assert!(!fallback, "safe template needed for {p:?} {scale:?}");
                                f(&p, key, &specs);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn closed(p: &GenParams) -> bool {
    matches!(p.ending, Ending::Authentic | Ending::Plagal) && p.bars >= 3
}

#[test]
fn deterministic_and_right_length() {
    for_each(SEEDS, |p, key, specs| {
        assert_eq!(specs.len(), p.bars, "{p:?}");
        assert_eq!(specs, generate_chords(key, p));
    });
    let p = params(Style::Pop, 8, (5, 5), Ending::Loop, 1);
    let key = Key::new(PitchClass::C, Scale::Major);
    assert!(generate_chords(key, &GenParams { bars: 0, ..p }).is_empty());
    assert_ne!(
        generate_chords(key, &p),
        generate_chords(key, &GenParams { seed: 2, ..p })
    );
}

#[test]
fn classic_equals_old_generator() {
    for scale in Scale::ALL {
        let key = Key::new(PitchClass::new(2), scale);
        for ty in ChordType::ALL {
            for bars in [0, 1, 4, 8, 16] {
                for seed in 0..200 {
                    let old = generate_progression(key, bars, ty, seed);
                    let p = GenParams {
                        style: Style::Classic,
                        bars,
                        chord_type: ty,
                        seed,
                        // Everything else is ignored by Classic.
                        complexity: 9,
                        tension: 9,
                        ending: Ending::Authentic,
                        ..GenParams::default()
                    };
                    let new = generate_chords(key, &p);
                    assert_eq!(to_steps(&new).unwrap(), old);
                    assert_eq!(
                        new,
                        old.iter().map(|&s| ChordSpec::from(s)).collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}

#[test]
fn starts_on_tonic_function() {
    for_each(SEEDS, |p, key, specs| {
        assert_eq!(funcs(key.scale, specs)[0], Func::Tonic, "{p:?} {specs:?}");
    });
}

#[test]
fn ending_matches_setting() {
    for_each(SEEDS, |p, key, specs| {
        let prof = profile(key.scale);
        let d = degrees(specs);
        let f = funcs(key.scale, specs);
        let n = p.bars;
        let eff = match p.ending {
            Ending::Authentic | Ending::Plagal if n < 3 => Ending::Loop,
            e => e,
        };
        if n < 2 {
            return;
        }
        let ctx = format!("{p:?} {:?} {d:?}", key.scale);
        match eff {
            Ending::Loop => assert!(f[n - 1] != Func::Tonic, "{ctx}"),
            Ending::Half => {
                let ok = if p.style == Style::Pop {
                    f[n - 1] == Func::Dominant
                } else {
                    f[n - 1] != Func::Tonic
                };
                assert!(ok, "{ctx}");
            }
            Ending::Authentic => {
                assert_eq!(d[n - 1], 0, "{ctx}");
                assert!(prof.authentic[d[n - 2]] > 0, "{ctx}");
            }
            Ending::Plagal => {
                assert_eq!(d[n - 1], 0, "{ctx}");
                assert!(prof.plagal[d[n - 2]] > 0, "{ctx}");
            }
        }
    });
}

#[test]
fn inner_half_cadence_from_eight_bars() {
    for_each(SEEDS, |p, key, specs| {
        if p.bars < 8 {
            return;
        }
        let f = funcs(key.scale, specs);
        let end = f[3];
        let ok = if p.style == Style::Pop {
            end == Func::Dominant
        } else {
            end != Func::Tonic
        };
        assert!(ok, "{p:?} {:?} {:?}", key.scale, degrees(specs));
    });
}

#[test]
fn no_equal_neighbours_and_no_long_swing() {
    for_each(SEEDS, |p, _, specs| {
        let d = degrees(specs);
        assert_eq!(problems(&d, closed(p)), 0, "{p:?} {d:?}");
        // The join of the loop is only allowed to repeat a tonic that closes the progression.
        if p.bars >= 2 && !closed(p) {
            assert_ne!(d[0], d[p.bars - 1], "{p:?} {d:?}");
        }
        assert!(d.windows(2).all(|w| w[0] != w[1]), "{p:?} {d:?}");
    });
}

#[test]
fn dictionary_is_diatonic_and_respects_complexity() {
    for_each(SEEDS, |p, key, specs| {
        let prof = profile(key.scale);
        let pcs = key.pitch_classes();
        for spec in specs {
            let ChordBody::Scale { degree, ty } = spec.body else {
                panic!("G1 is diatonic: {spec:?}");
            };
            assert!(prof.weight[degree] > 0);
            assert!(eligible(key.scale, degree, ty), "{key:?} {degree} {ty:?}");
            assert!(spec.pitch_classes(key).iter().all(|pc| pcs.contains(pc)));
            assert_eq!((spec.bass, spec.len), (None, ChordSpec::BAR));
            if p.complexity == 0 {
                assert_eq!(ty, ChordType::Triad);
            }
        }
        assert!(to_steps(specs).is_some());
    });
}

fn shares(style: Style, scale: Scale, tension: u8) -> [f64; 3] {
    let mut count = [0usize; 3];
    for seed in 0..300 {
        for bars in [4, 8, 12, 16] {
            let p = params(style, bars, (3, tension), Ending::Loop, seed);
            let key = Key::new(PitchClass::C, scale);
            for f in funcs(scale, &generate_chords(key, &p)) {
                count[funcs::idx(f)] += 1;
            }
        }
    }
    let total = count.iter().sum::<usize>() as f64;
    count.map(|c| c as f64 / total)
}

#[test]
fn function_shares_stay_in_bands() {
    for scale in Scale::ALL {
        let [t, s, d] = shares(Style::Pop, scale, 5);
        assert!((0.30..=0.65).contains(&t), "Pop {scale:?} T {t:.2}");
        assert!((0.10..=0.45).contains(&s), "Pop {scale:?} S {s:.2}");
        assert!((0.08..=0.40).contains(&d), "Pop {scale:?} D {d:.2}");
        let [t, s, d] = shares(Style::Modal, scale, 5);
        assert!(d < 0.10, "Modal {scale:?} D {d:.2}");
        assert!((0.30..=0.70).contains(&t), "Modal {scale:?} T {t:.2}");
        assert!(s >= 0.25, "Modal {scale:?} S {s:.2}");
    }
}

#[test]
fn dominant_resolves_to_tonic() {
    for scale in Scale::ALL {
        let (mut d_total, mut d_to_t) = (0, 0);
        for seed in 0..300 {
            for bars in [4, 8, 12, 16] {
                let p = params(Style::Pop, bars, (3, 5), Ending::Loop, seed);
                let f = funcs(scale, &generate_chords(Key::new(PitchClass::C, scale), &p));
                for i in 0..bars {
                    if f[i] == Func::Dominant {
                        d_total += 1;
                        d_to_t += usize::from(f[(i + 1) % bars] == Func::Tonic);
                    }
                }
            }
        }
        let ratio = d_to_t as f64 / d_total as f64;
        assert!(ratio >= 0.70, "{scale:?} D->T {ratio:.2}");
    }
}

#[test]
fn sliders_change_the_result_in_the_right_direction() {
    let avg_notes = |c: u8| {
        let (mut notes, mut chords) = (0, 0);
        for seed in 0..200 {
            let p = params(Style::Pop, 8, (c, 5), Ending::Loop, seed);
            for spec in generate_chords(Key::new(PitchClass::C, Scale::Major), &p) {
                notes += spec
                    .pitch_classes(Key::new(PitchClass::C, Scale::Major))
                    .len();
                chords += 1;
            }
        }
        notes as f64 / chords as f64
    };
    let (a, b, c) = (avg_notes(0), avg_notes(5), avg_notes(10));
    assert!((a - 3.0).abs() < 1e-9 && a < b && b < c, "{a} {b} {c}");

    let d_share = |t| shares(Style::Pop, Scale::Major, t)[2];
    assert!(d_share(0) < d_share(10), "{} {}", d_share(0), d_share(10));
}

#[test]
fn phrase_length_and_repeat_structure() {
    let key = Key::new(PitchClass::C, Scale::Major);
    for phrase_bars in 2..=8u8 {
        for bars in [1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 16, 24] {
            for style in TONAL {
                for scale in Scale::ALL {
                    for ending in ENDINGS {
                        for seed in 0..12 {
                            let p = GenParams {
                                style,
                                phrase_bars,
                                bars,
                                ending,
                                seed,
                                ..GenParams::default()
                            };
                            let key = Key::new(PitchClass::C, scale);
                            let (specs, fallback) = generate_inner(key, &p);
                            assert_eq!(specs.len(), bars);
                            assert!(!fallback, "{p:?} {scale:?}");
                        }
                    }
                }
            }
        }
    }
    // A' repeats A except for a substituted chord and the cadence.
    let (mut same, mut total) = (0, 0);
    for seed in 0..200 {
        let p = GenParams {
            seed,
            ..GenParams::default()
        };
        let d = degrees(&generate_chords(key, &p));
        same += d[..3].iter().zip(&d[4..7]).filter(|(a, b)| a == b).count();
        total += 3;
    }
    assert!(same * 100 >= total * 60, "{same}/{total}");
}

#[test]
fn parameters_are_clamped() {
    let key = Key::new(PitchClass::C, Scale::Dorian);
    let all_deco = Deco {
        secdom: true,
        borrow: true,
        tritone: true,
        slash: true,
        pedal: true,
        amount: 10,
    };
    let wild = GenParams {
        complexity: 200,
        tension: 99,
        deco: Deco {
            amount: 77,
            ..all_deco
        },
        phrase_bars: 0,
        ..GenParams::default()
    };
    let tame = GenParams {
        complexity: 10,
        tension: 10,
        deco: all_deco,
        phrase_bars: 2,
        ..GenParams::default()
    };
    assert_eq!(generate_chords(key, &wild), generate_chords(key, &tame));
    let b = GenParams {
        deco: all_deco,
        ..GenParams::default()
    };
    assert_eq!(
        generate_chords(key, &b).len(),
        generate_chords(key, &GenParams::default()).len()
    );
}

// ---- printout for human review ----

const NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
const ROMAN: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];

/// "Roman numeral[chord name]" in the scale's own key, e.g. `bVII[Bb]`, `ii7[Dm7]`.
fn label(key: Key, spec: &ChordSpec) -> String {
    let ChordBody::Scale { degree, ty } = spec.body else {
        return "?".into();
    };
    let rel = |pcs: &[PitchClass], i: usize| (pcs[i].value() + 12 - pcs[0].value()) % 12;
    let triad = ChordSpec::scale(degree, ChordType::Triad).pitch_classes(key);
    let (minor, dim) = (rel(&triad, 1) == 3, rel(&triad, 2) == 6);
    let pcs = spec.pitch_classes(key);
    let seventh = pcs.get(3).map(|_| rel(&pcs, 3));
    let major_degree = [0i16, 2, 4, 5, 7, 9, 11][degree];
    let root_offset = i16::from((pcs[0].value() + 12 - key.root.value()) % 12);
    let accidental = match (root_offset - major_degree).rem_euclid(12) {
        0 => "",
        11 => "b",
        _ => "#",
    };
    let lower = minor || dim;
    let numeral_ext = match (ty, seventh) {
        (ChordType::Triad, _) => if dim { "°" } else { "" }.to_string(),
        (ChordType::Seventh, Some(10)) if dim => "ø7".into(),
        (ChordType::Seventh, Some(9)) => "°7".into(),
        (ChordType::Seventh, Some(10)) => "7".into(),
        (ChordType::Seventh, _) => "M7".into(),
        (ChordType::Ninth, Some(10)) => "9".into(),
        (ChordType::Ninth, _) => "M9".into(),
        (ChordType::Sixth, _) => "6".into(),
        (ChordType::Sus2, _) => "sus2".into(),
        (ChordType::Sus4, _) => "sus4".into(),
    };
    let name_ext = match (ty, seventh) {
        (ChordType::Triad, _) if dim => "dim",
        (ChordType::Triad, _) if minor => "m",
        (ChordType::Triad, _) => "",
        (ChordType::Seventh, Some(10)) if dim => "m7b5",
        (ChordType::Seventh, Some(9)) => "dim7",
        (ChordType::Seventh, Some(10)) if minor => "m7",
        (ChordType::Seventh, Some(10)) => "7",
        (ChordType::Seventh, _) if minor => "mMaj7",
        (ChordType::Seventh, _) => "maj7",
        (ChordType::Ninth, Some(10)) if minor => "m9",
        (ChordType::Ninth, Some(10)) => "9",
        (ChordType::Ninth, _) if minor => "mMaj9",
        (ChordType::Ninth, _) => "maj9",
        (ChordType::Sixth, _) if minor => "m6",
        (ChordType::Sixth, _) => "6",
        (ChordType::Sus2, _) => "sus2",
        (ChordType::Sus4, _) => "sus4",
    };
    let roman = if lower {
        ROMAN[degree].to_lowercase()
    } else {
        ROMAN[degree].to_string()
    };
    let note = NAMES[usize::from(pcs[0].value())];
    format!("{accidental}{roman}{numeral_ext}[{note}{name_ext}]")
}

#[test]
fn labels_read_like_music() {
    let c = Key::new(PitchClass::C, Scale::Major);
    let l = |scale, d, ty| label(Key::new(PitchClass::C, scale), &ChordSpec::scale(d, ty));
    assert_eq!(l(Scale::Major, 0, ChordType::Triad), "I[C]");
    assert_eq!(l(Scale::Major, 5, ChordType::Triad), "vi[Am]");
    assert_eq!(l(Scale::Major, 4, ChordType::Seventh), "V7[G7]");
    assert_eq!(l(Scale::Major, 6, ChordType::Triad), "vii°[Bdim]");
    assert_eq!(l(Scale::Mixolydian, 6, ChordType::Triad), "bVII[Bb]");
    assert_eq!(l(Scale::Phrygian, 1, ChordType::Triad), "bII[Db]");
    assert_eq!(l(Scale::Major, 3, ChordType::Sus2), "IVsus2[Fsus2]");
    assert_eq!(l(Scale::Major, 1, ChordType::Seventh), "ii7[Dm7]");
    assert_eq!(
        label(c, &ChordSpec::scale(0, ChordType::Seventh)),
        "IM7[Cmaj7]"
    );
}

/// `cargo test -p impro-core dump -- --ignored --nocapture`
#[test]
#[ignore]
fn dump_progressions_for_review() {
    let scale_name = |s: Scale| match s {
        Scale::Major => "dur",
        Scale::NaturalMinor => "moll nat.",
        Scale::Dorian => "dorycki",
        Scale::Phrygian => "frygijski",
        Scale::Lydian => "lidyjski",
        Scale::Mixolydian => "miksolidyjski",
        Scale::Locrian => "lokrycki",
    };
    for style in TONAL {
        for scale in Scale::ALL {
            let key = Key::new(PitchClass::C, scale);
            for seed in 1..=5u64 {
                let p = GenParams {
                    style,
                    bars: 8,
                    complexity: 3,
                    tension: 5,
                    seed,
                    ..GenParams::default()
                };
                let line: Vec<String> = generate_chords(key, &p)
                    .iter()
                    .map(|s| label(key, s))
                    .collect();
                println!(
                    "{:?} {} #{seed}: {}",
                    style,
                    scale_name(scale),
                    line.join(" ")
                );
            }
        }
    }
    let key = Key::new(PitchClass::C, Scale::Major);
    for (style, bars, complexity) in [
        (Style::Pop, 16, 3),
        (Style::Pop, 12, 6),
        (Style::Modal, 16, 3),
    ] {
        for seed in 1..=2u64 {
            let p = GenParams {
                style,
                bars,
                complexity,
                seed,
                ..GenParams::default()
            };
            let line: Vec<String> = generate_chords(key, &p)
                .iter()
                .map(|s| label(key, s))
                .collect();
            println!(
                "{style:?} dur {bars} taktow zl.{complexity} #{seed}: {}",
                line.join(" ")
            );
        }
    }
    for ending in ENDINGS {
        for seed in 1..=3u64 {
            let p = GenParams {
                ending,
                seed,
                bars: 4,
                ..GenParams::default()
            };
            let line: Vec<String> = generate_chords(key, &p)
                .iter()
                .map(|s| label(key, s))
                .collect();
            println!("Pop dur 4 takty {ending:?} #{seed}: {}", line.join(" "));
        }
    }
}
