use super::*;
use crate::{PitchClass, Scale};

const TYPES: [ChordType; 6] = [
    ChordType::Triad,
    ChordType::Seventh,
    ChordType::Sus2,
    ChordType::Sus4,
    ChordType::Sixth,
    ChordType::Ninth,
];

fn c_major() -> Key {
    Key::new(PitchClass::C, Scale::Major)
}

fn a_minor() -> Key {
    Key::new(PitchClass::new(9), Scale::NaturalMinor)
}

fn s(degree: usize) -> ChordSpec {
    ChordSpec::scale(degree, ChordType::Triad)
}

fn f(root: u8, kind: ChordKind) -> ChordSpec {
    ChordSpec::fixed(root, kind)
}

/// "numeral · name" of every chord.
fn show(key: Key, specs: &[ChordSpec]) -> Vec<String> {
    progression_labels(key, specs)
        .into_iter()
        .map(|l| format!("{} · {}", l.numeral, l.name))
        .collect()
}

fn numerals(key: Key, specs: &[ChordSpec]) -> Vec<String> {
    progression_labels(key, specs)
        .into_iter()
        .map(|l| l.numeral)
        .collect()
}

fn assert_fits(l: &ChordLabel, what: &dyn Fn() -> String) {
    assert!(
        l.numeral.chars().count() <= MAX_NUMERAL,
        "numeral {:?} too long: {}",
        l.numeral,
        what()
    );
    assert!(
        l.name.chars().count() <= MAX_NAME,
        "name {:?} too long: {}",
        l.name,
        what()
    );
}

#[test]
fn label_scale_chords_match_chord_label_everywhere() {
    for scale in Scale::ALL {
        for key in Key::all_roots(scale) {
            for degree in 0..7 {
                for ty in TYPES {
                    let old = chord_label(
                        key,
                        ChordStep {
                            degree,
                            chord_type: ty,
                        },
                    );
                    let spec = ChordSpec::scale(degree, ty);
                    assert_eq!(progression_labels(key, &[spec]), vec![old.clone()]);
                    let in_context = progression_labels(key, &[spec, f(7, ChordKind::Dom7)]);
                    assert_eq!(in_context[0], old);
                }
            }
        }
    }
}

#[test]
fn label_c_major_secondary_dominants() {
    let k = c_major();
    assert_eq!(
        show(k, &[s(0), f(9, ChordKind::Dom7), s(1), s(4)]),
        ["I · C", "V7/ii · A7", "ii · Dm", "V · G"]
    );
    assert_eq!(
        show(
            k,
            &[s(0), f(9, ChordKind::Min7), f(2, ChordKind::Dom7), s(4)]
        ),
        ["I · C", "ii7/V · Am7", "V7/V · D7", "V · G"]
    );
    assert_eq!(
        show(
            k,
            &[f(11, ChordKind::HalfDim7), f(4, ChordKind::Dom7), s(5)]
        ),
        ["iiø7/vi · Bm7b5", "V7/vi · E7", "vi · Am"]
    );
    assert_eq!(
        show(k, &[f(7, ChordKind::Dom9), s(0)]),
        ["V9 · G9", "I · C"]
    );
}

#[test]
fn label_c_major_borrowed_chords() {
    let k = c_major();
    assert_eq!(
        numerals(k, &[s(0), f(5, ChordKind::Min), s(0), s(4)]),
        ["I", "iv", "I", "V"]
    );
    assert_eq!(
        show(k, &[s(0), f(10, ChordKind::Maj), s(3), s(0)]),
        ["I · C", "bVII · Bb", "IV · F", "I · C"]
    );
    assert_eq!(show(k, &[f(8, ChordKind::Maj)]), ["bVI · Ab"]);
    assert_eq!(show(k, &[f(3, ChordKind::Maj)]), ["bIII · Eb"]);
    assert_eq!(show(k, &[f(6, ChordKind::Dim7)]), ["#iv°7 · F#dim7"]);
    assert_eq!(show(k, &[f(5, ChordKind::Min7)]), ["iv7 · Fm7"]);
}

#[test]
fn label_c_major_tritone_substitutes() {
    let k = c_major();
    assert_eq!(
        show(k, &[f(1, ChordKind::Dom7), s(0)]),
        ["SubV · Db7", "I · C"]
    );
    assert_eq!(
        show(k, &[f(3, ChordKind::Dom7), s(1)]),
        ["SubV/ii · Eb7", "ii · Dm"]
    );
    assert_eq!(
        numerals(k, &[f(2, ChordKind::Min7), f(1, ChordKind::Dom7), s(0)]),
        ["ii7", "SubV", "I"]
    );
}

#[test]
fn label_c_major_slash_and_pedal() {
    let k = c_major();
    assert_eq!(show(k, &[s(0).with_bass(4), s(3)]), ["I/3 · C/E", "IV · F"]);
    assert_eq!(show(k, &[s(4).with_bass(11), s(0)]), ["V/3 · G/B", "I · C"]);
    assert_eq!(show(k, &[s(4).with_bass(2)]), ["V/5 · G/D"]);
    assert_eq!(
        show(k, &[s(0), s(3).with_bass(0), s(4).with_bass(0)]),
        ["I · C", "IV/5 · F/C", "V/ped · G/C"]
    );
    assert_eq!(
        show(
            k,
            &[ChordSpec::scale(4, ChordType::Seventh).with_bass(5), s(0)]
        ),
        ["V7/7 · G7/F", "I · C"]
    );
    assert_eq!(
        show(k, &[f(9, ChordKind::Dom7).with_bass(1), s(1)]),
        ["V7/ii/3 · A7/C#", "ii · Dm"]
    );
    assert_eq!(
        show(k, &[f(10, ChordKind::Maj).with_bass(0)]),
        ["bVII/ped · Bb/C"]
    );
}

#[test]
fn label_a_minor() {
    let k = a_minor();
    assert_eq!(
        show(k, &[f(10, ChordKind::Dom7), s(2)]),
        ["V7/III · G7", "III · C"]
    );
    assert_eq!(
        show(k, &[f(0, ChordKind::Dom7), s(3)]),
        ["V7/iv · A7", "iv · Dm"]
    );
    assert_eq!(
        show(k, &[f(7, ChordKind::HalfDim7), f(0, ChordKind::Dom7), s(3)]),
        ["iiø7/iv · Em7b5", "V7/iv · A7", "iv · Dm"]
    );
    assert_eq!(
        show(k, &[f(7, ChordKind::Dom7), s(0)]),
        ["V7 · E7", "i · Am"]
    );
    assert_eq!(
        show(k, &[f(1, ChordKind::Dom7), s(0)]),
        ["SubV · Bb7", "i · Am"]
    );
    assert_eq!(
        show(k, &[s(0), f(5, ChordKind::Maj), f(7, ChordKind::Dom7)]),
        ["i · Am", "IV · D", "V7 · E7"]
    );
    assert_eq!(
        show(k, &[s(3), f(7, ChordKind::Dom7), f(0, ChordKind::Maj)]),
        ["iv · Dm", "V7 · E7", "I · A"]
    );
    assert_eq!(
        show(k, &[f(7, ChordKind::Maj).with_bass(11), s(0)]),
        ["V/3 · E/G#", "i · Am"]
    );
    assert_eq!(
        show(k, &[f(11, ChordKind::Dim7), s(0)]),
        ["#vii°7 · G#dim7", "i · Am"]
    );
    assert_eq!(show(k, &[f(9, ChordKind::Min)]), ["#vi · F#m"]);
}

#[test]
fn label_numeral_drops_parts_that_do_not_fit() {
    let k = c_major();
    // SubV towards bVII: "SubV/bVII" has 9 characters, the plain degree is shown instead.
    assert_eq!(
        numerals(k, &[f(11, ChordKind::Dom7), f(10, ChordKind::Maj)]),
        ["VII7", "bVII"]
    );
    // Secondary dominant over a pedal: "V7/vi/ped" has 9 characters, the mark goes.
    assert_eq!(
        show(k, &[f(4, ChordKind::Dom7).with_bass(0), s(5)]),
        ["V/vi/ped · E7/C", "vi · Am"]
    );
    assert_eq!(show(k, &[f(10, ChordKind::Dom7sus4)]), ["bVII · Bb7sus4"]);
}

#[test]
fn label_fixed_chords_fit_the_limits_everywhere() {
    let mut targets: Vec<ChordSpec> = (0..12)
        .flat_map(|r| {
            [
                f(r, ChordKind::Maj),
                f(r, ChordKind::Min),
                f(r, ChordKind::Dim),
            ]
        })
        .collect();
    targets.extend((0..7).map(s));
    let basses = || std::iter::once(None).chain((0..12).map(Some));
    for scale in Scale::ALL {
        let key = Key::new(PitchClass::C, scale);
        for root in 0..12 {
            for kind in ChordKind::ALL {
                for bass in basses() {
                    let mut cur = f(root, kind);
                    cur.bass = bass;
                    for target in &targets {
                        let l = &progression_labels(key, &[cur, *target])[0];
                        assert_fits(l, &|| format!("{key:?} {cur:?} -> {target:?}"));
                    }
                }
            }
        }
        // ii-V and ii-SubV chains towards every target.
        for target in &targets {
            let t = root_offset(key, target);
            for v in [(t + 7) % 12, (t + 1) % 12] {
                for ii_kind in [ChordKind::Min7, ChordKind::HalfDim7] {
                    for bass in basses() {
                        let mut ii = f((t + 2) % 12, ii_kind);
                        ii.bass = bass;
                        let mut dom = f(v, ChordKind::Dom9);
                        dom.bass = bass;
                        let specs = [ii, dom, *target];
                        for l in progression_labels(key, &specs) {
                            assert_fits(&l, &|| format!("{key:?} {specs:?}"));
                        }
                    }
                }
            }
        }
    }
    // Names in every key (spelling depends on the key root).
    for scale in Scale::ALL {
        for key in Key::all_roots(scale) {
            for root in 0..12 {
                for kind in ChordKind::ALL {
                    for bass in basses() {
                        let mut cur = f(root, kind);
                        cur.bass = bass;
                        let l = &progression_labels(key, &[cur])[0];
                        assert_fits(l, &|| format!("{key:?} {cur:?}"));
                    }
                }
            }
        }
    }
}

#[test]
fn label_scale_slash_chords_fit_the_limits() {
    for scale in Scale::ALL {
        for key in Key::all_roots(scale) {
            for degree in 0..7 {
                for ty in TYPES {
                    for bass in 0..12 {
                        let spec = ChordSpec::scale(degree, ty).with_bass(bass);
                        // Bass on the root: the diatonic label, kept as it was.
                        if spec.bass_pitch_class(key) == spec.root_pitch_class(key) {
                            continue;
                        }
                        let l = &progression_labels(key, &[spec])[0];
                        assert_fits(l, &|| format!("{key:?} {spec:?}"));
                    }
                }
            }
        }
    }
}

fn key(root: u8, scale: Scale) -> Key {
    Key::new(PitchClass::new(root), scale)
}

fn names(key: Key, specs: &[ChordSpec]) -> Vec<String> {
    progression_labels(key, specs)
        .into_iter()
        .map(|l| l.name)
        .collect()
}

#[test]
fn label_names_are_spelled_for_the_key() {
    let (major, minor) = (Scale::Major, Scale::NaturalMinor);
    let cases: Vec<(Key, Vec<ChordSpec>, Vec<&str>)> = vec![
        // F major: IV, V7, ii.
        (
            key(5, major),
            vec![s(3), f(7, ChordKind::Dom7), s(1)],
            vec!["Bb", "C7", "Gm"],
        ),
        // Bb major: bVII.
        (key(10, major), vec![f(10, ChordKind::Maj)], vec!["Ab"]),
        // C major: SubV, bVI, bIII, V7/ii.
        (
            c_major(),
            vec![f(1, ChordKind::Dom7), s(0)],
            vec!["Db7", "C"],
        ),
        (c_major(), vec![f(8, ChordKind::Maj)], vec!["Ab"]),
        (c_major(), vec![f(3, ChordKind::Maj)], vec!["Eb"]),
        (
            c_major(),
            vec![f(9, ChordKind::Dom7), s(1)],
            vec!["A7", "Dm"],
        ),
        // G major: V7/vi.
        (
            key(7, major),
            vec![f(4, ChordKind::Dom7), s(5)],
            vec!["B7", "Em"],
        ),
        // A minor: V7.
        (
            a_minor(),
            vec![f(7, ChordKind::Dom7), s(0)],
            vec!["E7", "Am"],
        ),
        // D minor: VI, V7, iv.
        (
            key(2, minor),
            vec![s(5), f(7, ChordKind::Dom7), s(3)],
            vec!["Bb", "A7", "Gm"],
        ),
        // E major: iii, vi, V7.
        (
            key(4, major),
            vec![s(2), s(5), ChordSpec::scale(4, ChordType::Seventh)],
            vec!["G#m", "C#m", "B7"],
        ),
        // F# major: iii, vii°, I, vi.
        (key(6, major), vec![s(2), s(6)], vec!["A#m", "E#dim"]),
        (key(6, major), vec![s(0), s(5)], vec!["F#", "D#m"]),
        // Eb minor (not D# minor), Ab major slash bass, Db major ii-V into the tonic.
        (key(3, minor), vec![s(0), s(5)], vec!["Ebm", "Cb"]),
        (key(8, major), vec![s(0).with_bass(4)], vec!["Ab/C"]),
        (
            key(1, major),
            vec![f(2, ChordKind::Min7), f(7, ChordKind::Dom7), s(0)],
            vec!["Ebm7", "Ab7", "Db"],
        ),
        // SubV/V in C: Ab7 (a second above G), not G#7.
        (
            c_major(),
            vec![f(8, ChordKind::Dom7), s(4)],
            vec!["Ab7", "G"],
        ),
    ];
    for (k, specs, want) in cases {
        assert_eq!(names(k, &specs), want, "{k:?} {specs:?}");
    }
}

#[test]
fn label_tonic_names_follow_the_key_signature() {
    let (major, minor) = (Scale::Major, Scale::NaturalMinor);
    let majors: Vec<String> = Key::all_roots(major).into_iter().map(tonic_name).collect();
    assert_eq!(
        majors,
        ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"]
    );
    let minors: Vec<String> = Key::all_roots(minor).into_iter().map(tonic_name).collect();
    assert_eq!(
        minors,
        ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "G#", "A", "Bb", "B"]
    );
    assert_eq!(tonic_name(key(10, Scale::Dorian)), "Bb");
    assert_eq!(tonic_name(key(11, Scale::Lydian)), "B");
    assert_eq!(tonic_name(key(5, Scale::Locrian)), "F");
    assert_eq!(tonic_name(key(1, Scale::Mixolydian)), "Db");
}

#[test]
fn label_diatonic_roots_use_seven_letters_in_every_key() {
    for scale in Scale::ALL {
        for k in Key::all_roots(scale) {
            for ty in TYPES {
                let mut letters: Vec<char> = (0..7)
                    .map(|degree| {
                        let l = chord_label(
                            k,
                            ChordStep {
                                degree,
                                chord_type: ty,
                            },
                        );
                        assert!(!l.name.contains("bb") && !l.name.contains("##"), "{l:?}");
                        l.name.chars().next().unwrap()
                    })
                    .collect();
                letters.sort_unstable();
                letters.dedup();
                assert_eq!(letters.len(), 7, "{k:?} {ty:?}");
            }
        }
    }
}
