//! Property tests of the whole harmonic decoration (every technique together) and a printout of
//! decorated progressions for review.

use super::repair::problems;
use super::*;
use crate::label::{MAX_NAME, MAX_NUMERAL};
use crate::{
    progression_labels, render_arp, render_bass_chord, render_pad_chords, ArpConfig, BassConfig,
    BassNotes, BassTrigger, Lead, PadConfig, PitchClass, Scale,
};

/// Seeds per case in the default run; the full run (`--ignored`) uses [`FULL_SEEDS`].
const SEEDS: u64 = 8;
const FULL_SEEDS: u64 = 200;
const AMOUNTS: [u8; 6] = [1, 2, 4, 5, 7, 10];

fn deco_of(mask: u8, amount: u8) -> Deco {
    Deco {
        secdom: mask & 1 != 0,
        borrow: mask & 2 != 0,
        tritone: mask & 4 != 0,
        pedal: mask & 8 != 0,
        slash: mask & 16 != 0,
        amount,
    }
}

const SLASH_BIT: u8 = 16;

/// Sorted pitch classes of the chord tones (the slash bass is not a chord tone).
fn harmony(key: Key, spec: &ChordSpec) -> Vec<u8> {
    let mut v: Vec<u8> = spec.pitch_classes(key).iter().map(|p| p.value()).collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn roots(key: Key, specs: &[ChordSpec]) -> Vec<u8> {
    specs
        .iter()
        .map(|s| s.root_pitch_class(key).value())
        .collect()
}

/// Every switch combination x style x scale x key x `seeds`, with `bars` in 4..=16 and an
/// `amount` from [`AMOUNTS`] chosen per case.
fn for_each_case(seeds: u64, mut f: impl FnMut(Key, &GenParams, u8)) {
    for mask in 0..32u8 {
        for style in Style::ALL {
            for scale in Scale::ALL {
                for root in 0..12u8 {
                    let key = Key::new(PitchClass::new(root), scale);
                    for seed in 0..seeds {
                        let i = seed as usize + usize::from(root) + usize::from(mask);
                        let p = GenParams {
                            style,
                            bars: 4 + (seed as usize * 7 + usize::from(mask + root)) % 13,
                            complexity: [3, 6, 10][i % 3],
                            seed,
                            deco: deco_of(mask, AMOUNTS[i % AMOUNTS.len()]),
                            ..GenParams::default()
                        };
                        f(key, &p, mask);
                    }
                }
            }
        }
    }
}

fn check_case(key: Key, p: &GenParams, mask: u8) {
    let base = generate_base(key, p);
    let out = generate_chords(key, p);
    let ctx = || format!("{key:?} {p:?}");

    // Identity: everything off, or amount 0.
    let off = GenParams {
        deco: deco_of(0, p.deco.amount),
        ..*p
    };
    assert_eq!(generate_chords(key, &off), base.specs, "off: {}", ctx());
    let zero = GenParams {
        deco: deco_of(mask, 0),
        ..*p
    };
    assert_eq!(
        generate_chords(key, &zero),
        base.specs,
        "amount 0: {}",
        ctx()
    );

    // Shape and determinism.
    assert_eq!(out.len(), base.specs.len(), "length: {}", ctx());
    assert_eq!(out.first(), base.specs.first(), "slot 0: {}", ctx());
    assert_eq!(generate_chords(key, p), out, "determinism: {}", ctx());

    // Cap: chords whose chord tones differ from the base (bass-only changes are free).
    let changed = out
        .iter()
        .zip(&base.specs)
        .filter(|(a, b)| harmony(key, a) != harmony(key, b))
        .count();
    assert!(
        changed <= deco::cap(p.bars, p.deco.amount),
        "{changed} harmonic changes over cap: {} {out:?}",
        ctx()
    );

    // Hard rules over root pitch classes never get worse than the base.
    assert!(
        problems(&roots(key, &out), base.closed) <= problems(&roots(key, &base.specs), base.closed),
        "neighbours/swing: {} {out:?}",
        ctx()
    );

    // SLASH only moves the bass and draws from the RNG last.
    if mask & SLASH_BIT != 0 {
        let no_slash = GenParams {
            deco: deco_of(mask & !SLASH_BIT, p.deco.amount),
            ..*p
        };
        let other = generate_chords(key, &no_slash);
        let bodies = |v: &[ChordSpec]| v.iter().map(|s| s.body).collect::<Vec<_>>();
        assert_eq!(bodies(&out), bodies(&other), "slash isolation: {}", ctx());
    }

    // Rendering: pad (plain and smooth), bass, arp.
    for lead in [Lead::Off, Lead::Smooth] {
        let cfg = PadConfig {
            lead,
            ..PadConfig::default()
        };
        let pads = render_pad_chords(key, &out, &cfg)
            .unwrap_or_else(|| panic!("pad {lead:?} failed: {} {out:?}", ctx()));
        for (notes, spec) in pads.iter().zip(&out) {
            assert!(notes.len() >= 3, "pad {notes:?} for {spec:?}: {}", ctx());
            assert!(notes.iter().all(|n| n.midi() <= 127));
        }
    }
    let bass_cfg = BassConfig {
        trigger: BassTrigger::Chord,
        notes: BassNotes::RootFifthOct,
        ..BassConfig::default()
    };
    for spec in &out {
        let bass = render_bass_chord(key, spec, &bass_cfg);
        assert!(!bass.is_empty(), "bass for {spec:?}: {}", ctx());
        if spec.bass.is_some() {
            assert_eq!(
                bass[0].pitch_class(),
                spec.bass_pitch_class(key),
                "{}",
                ctx()
            );
        }
        let arp = render_arp(&spec.pitch_classes(key), &ArpConfig::default(), p.seed);
        assert!(!arp.is_empty(), "arp for {spec:?}: {}", ctx());
    }

    // Labels fit the pads.
    for (l, spec) in progression_labels(key, &out).iter().zip(&out) {
        assert!(
            l.numeral.chars().count() <= MAX_NUMERAL && l.name.chars().count() <= MAX_NAME,
            "label {l:?} too long for {spec:?}: {}",
            ctx()
        );
    }
}

#[test]
fn decoration_properties_hold_for_every_combination() {
    for_each_case(SEEDS, check_case);
}

/// Full grid, 200 seeds per case: `cargo test -p impro-core --release full -- --ignored`.
#[test]
#[ignore = "slow: full grid with 200 seeds"]
fn decoration_properties_hold_full() {
    for_each_case(FULL_SEEDS, check_case);
}

/// Share of slots differing from the base when only technique `bit` is on.
fn share(bit: u8, amount: u8) -> f64 {
    let (mut changed, mut total) = (0usize, 0usize);
    for style in Style::ALL {
        for scale in Scale::ALL {
            for root in [0u8, 5, 9] {
                let key = Key::new(PitchClass::new(root), scale);
                for seed in 0..40u64 {
                    let p = GenParams {
                        style,
                        bars: [4, 8, 12, 16][(seed % 4) as usize],
                        seed,
                        deco: deco_of(bit, amount),
                        ..GenParams::default()
                    };
                    let base = generate_base(key, &p).specs;
                    let out = generate_chords(key, &p);
                    changed += out.iter().zip(&base).filter(|(a, b)| a != b).count();
                    total += out.len();
                }
            }
        }
    }
    changed as f64 / total as f64
}

#[test]
fn each_technique_grows_with_amount() {
    for (bit, name) in [
        (1, "secdom"),
        (2, "borrow"),
        (4, "tritone"),
        (8, "pedal"),
        (16, "slash"),
    ] {
        let s: Vec<f64> = [0, 3, 6, 10].iter().map(|&a| share(bit, a)).collect();
        assert_eq!(s[0], 0.0, "{name}: {s:?}");
        assert!(
            s.windows(2).all(|w| w[0] <= w[1]) && s[3] > s[0],
            "{name} does not grow with amount: {s:?}"
        );
    }
}

/// `cargo test -p impro-core dump_deco -- --ignored --nocapture`
#[test]
#[ignore]
fn dump_deco_progressions_for_review() {
    let show = |key: Key, specs: &[ChordSpec]| {
        progression_labels(key, specs)
            .into_iter()
            .map(|l| format!("{} · {}", l.numeral, l.name))
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let variants: [(&str, u8); 7] = [
        ("baza", 0),
        ("SEC.DOM", 1),
        ("BORROW", 2),
        ("TRITONE", 4),
        ("PEDAL", 8),
        ("SLASH", 16),
        ("WSZYSTKO", 31),
    ];
    for (key_name, key) in [
        ("C-dur", Key::new(PitchClass::C, Scale::Major)),
        ("a-moll", Key::new(PitchClass::new(9), Scale::NaturalMinor)),
    ] {
        for style in [Style::Pop, Style::Modal, Style::Classic] {
            for seed in 1..=4u64 {
                println!("== {key_name} {style:?} 8 taktow #{seed}");
                for (name, mask) in variants {
                    for amount in [5u8, 10] {
                        if mask == 0 && amount == 10 {
                            continue;
                        }
                        let p = GenParams {
                            style,
                            bars: 8,
                            seed,
                            deco: deco_of(mask, amount),
                            ..GenParams::default()
                        };
                        let label = if mask == 0 {
                            name.to_string()
                        } else {
                            format!("{name} a={amount}")
                        };
                        println!("  {label:<14} {}", show(key, &generate_chords(key, &p)));
                    }
                }
            }
        }
    }
}
