//! Key modulation: distance between keys and a two-bar bridge into the new key (plan 0008).
//!
//! Every chord returned here is a [`ChordBody::Fixed`] whose root (and slash bass) is given in
//! semitones above the root of the **target** key `to`; the bridge is labelled in `to` too.

use crate::label::ChordLabel;
use crate::{
    chord_pitch_classes, progression_labels, ChordBody, ChordKind, ChordSpec, ChordType, Key,
    PitchClass, Scale,
};

/// Semitones from the parent major key's root up to the mode's root, in [`Scale::ALL`] order.
pub const MODE_OFFSET: [u8; 7] = [0, 9, 2, 4, 5, 7, 11];

/// [`MODE_OFFSET`] of one scale.
pub const fn mode_offset(scale: Scale) -> u8 {
    match scale {
        Scale::Major => 0,
        Scale::NaturalMinor => 9,
        Scale::Dorian => 2,
        Scale::Phrygian => 4,
        Scale::Lydian => 5,
        Scale::Mixolydian => 7,
        Scale::Locrian => 11,
    }
}

/// Distance from one key to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relation {
    /// Interval between the tonics, `(to - from) mod 12`.
    pub t: u8,
    /// Key signatures apart on the circle of fifths, 0..=6.
    pub d: u8,
}

fn semis(from: PitchClass, to: PitchClass) -> u8 {
    (to.value() + 12 - from.value()) % 12
}

pub fn relation(from: Key, to: Key) -> Relation {
    let parent = |k: Key| k.root.transpose(-i32::from(mode_offset(k.scale)));
    let k = semis(parent(from), parent(to)) * 7 % 12;
    Relation {
        t: semis(from.root, to.root),
        d: k.min(12 - k),
    }
}

/// How a key button relates to the selected key (LED hint, plan 0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hint {
    Current,
    /// Key signatures apart on the circle of fifths, 1..=3.
    Near(u8),
    /// Parent major for modal and minor scales, relative minor for major.
    Relative,
    None,
}

/// Hint for the button `root`, whose target key keeps the scale of `from`.
pub fn key_hint(from: Key, root: PitchClass) -> Hint {
    if root == from.root {
        return Hint::Current;
    }
    let up = match from.scale {
        Scale::Major => 9,
        s => -i32::from(mode_offset(s)),
    };
    if root == from.root.transpose(up) {
        return Hint::Relative;
    }
    match relation(from, Key::new(root, from.scale)).d {
        d @ 1..=3 => Hint::Near(d),
        _ => Hint::None,
    }
}

/// Root of the cadence chord above the tonic: V for major and minor, bVII for Dorian and
/// Mixolydian, bII for Phrygian and Locrian, II for Lydian.
const fn cadence_root(scale: Scale) -> u8 {
    match scale {
        Scale::Major | Scale::NaturalMinor => 7,
        Scale::Dorian | Scale::Mixolydian => 10,
        Scale::Phrygian | Scale::Locrian => 1,
        Scale::Lydian => 2,
    }
}

const fn tonal(scale: Scale) -> bool {
    matches!(scale, Scale::Major | Scale::NaturalMinor)
}

/// Cadence chord D of `to`: V7 (harmonic) for major and minor, otherwise the mode's
/// characteristic major triad (bVII, bII, II).
pub fn cadence(to: Key) -> ChordSpec {
    let kind = if tonal(to.scale) {
        ChordKind::Dom7
    } else {
        ChordKind::Maj
    };
    ChordSpec::fixed(cadence_root(to.scale), kind)
}

/// Diatonic chord of `key` on `degree` as a `Fixed` chord.
fn diatonic(key: Key, degree: usize, ty: ChordType) -> ChordSpec {
    let pcs = chord_pitch_classes(key, degree, ty);
    let ivs: Vec<u8> = pcs.iter().map(|&p| semis(pcs[0], p)).collect();
    let kind = ChordKind::from_intervals(&ivs).expect("diatonic triads and sevenths have a kind");
    ChordSpec::fixed(semis(key.root, pcs[0]), kind)
}

fn degree_at(key: Key, offset: u8) -> usize {
    key.scale
        .intervals()
        .iter()
        .position(|&i| i == offset)
        .expect("offset is a scale tone")
}

/// Degree of P, the diatonic chord a fifth above the cadence root (ii in major).
fn pre_degree(to: Key) -> usize {
    degree_at(to, (cadence_root(to.scale) + 7) % 12)
}

/// Preparing chord P of `to` (diatonic, `ty` = `Triad` or `Seventh`).
pub fn pre(to: Key, ty: ChordType) -> ChordSpec {
    diatonic(to, pre_degree(to), ty)
}

fn kind_of(spec: &ChordSpec) -> ChordKind {
    match spec.body {
        ChordBody::Fixed { kind, .. } => kind,
        ChordBody::Scale { .. } => unreachable!("modulation chords are Fixed"),
    }
}

fn root_of(spec: &ChordSpec) -> u8 {
    match spec.body {
        ChordBody::Fixed { root, .. } => root,
        ChordBody::Scale { .. } => unreachable!("modulation chords are Fixed"),
    }
}

/// Triad diatonic to both keys: a triad of `to` whose tones all lie in `from`; not diminished,
/// augmented, the tonic of `to` or the cadence chord. Searched on P, IV, ii, vi, iii of `to`.
pub fn pivot(from: Key, to: Key) -> Option<ChordSpec> {
    let d_root = cadence_root(to.scale);
    [pre_degree(to), 3, 1, 5, 2]
        .into_iter()
        .map(|deg| diatonic(to, deg, ChordType::Triad))
        .find(|c| {
            matches!(kind_of(c), ChordKind::Maj | ChordKind::Min)
                && root_of(c) != 0
                && root_of(c) != d_root
                && c.pitch_classes(to).iter().all(|&p| from.contains(p))
        })
}

/// Rule of plan 0008 that builds the bridge (first match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeRule {
    /// Same tonic, other scale: S – D.
    Parallel,
    /// Same key signature: pivot – D.
    SameSignature,
    /// One fifth apart with a pivot: pivot – D.
    Fifth,
    /// Semitone up: Dsus – D.
    SemitoneUp,
    /// Two or three fifths (or one without a pivot): P7 – D.
    TwoFive,
    /// Distant keys whose tonic triads share a tone: old I over that tone – D.
    CommonTone,
    /// Distant keys without a common tone: P7 – D.
    Distant,
}

fn tonic_triad(key: Key) -> ChordSpec {
    diatonic(key, 0, ChordType::Triad)
}

/// Old tonic over the tone it shares with the new tonic, expressed in `to`.
fn common_tone_chord(from: Key, to: Key) -> Option<ChordSpec> {
    let new = tonic_triad(to).pitch_classes(to);
    let old = tonic_triad(from);
    let tone = old
        .pitch_classes(from)
        .into_iter()
        .find(|p| new.contains(p))?;
    let chord = ChordSpec::fixed(semis(to.root, from.root), kind_of(&old));
    Some(if tone == from.root {
        chord
    } else {
        chord.with_bass(semis(to.root, tone))
    })
}

/// Two-bar bridge from `from` into `to` with the rule that built it; `None` for the same key.
pub fn bridge_with_rule(from: Key, to: Key) -> Option<(BridgeRule, [ChordSpec; 2])> {
    if from == to {
        return None;
    }
    let Relation { t, d } = relation(from, to);
    let dom = cadence(to);
    let two_five = |rule| (rule, [pre(to, ChordType::Seventh), dom]);
    let piv = pivot(from, to);
    Some(if t == 0 {
        let s = if tonal(to.scale) {
            diatonic(to, 3, ChordType::Triad)
        } else {
            pre(to, ChordType::Triad)
        };
        (BridgeRule::Parallel, [s, dom])
    } else if let (0, Some(p)) = (d, piv) {
        (BridgeRule::SameSignature, [p, dom])
    } else if let (1, Some(p)) = (d, piv) {
        (BridgeRule::Fifth, [p, dom])
    } else if t == 1 {
        let sus = if tonal(to.scale) {
            ChordKind::Dom7sus4
        } else {
            ChordKind::Sus4
        };
        let sus = ChordSpec::fixed(root_of(&dom), sus);
        (BridgeRule::SemitoneUp, [sus, dom])
    } else if d <= 3 {
        two_five(BridgeRule::TwoFive)
    } else if let Some(c) = common_tone_chord(from, to) {
        (BridgeRule::CommonTone, [c, dom])
    } else {
        two_five(BridgeRule::Distant)
    })
}

/// Two-bar bridge from `from` into `to` (chords relative to `to.root`); `None` for the same key.
pub fn bridge(from: Key, to: Key) -> Option<[ChordSpec; 2]> {
    bridge_with_rule(from, to).map(|(_, b)| b)
}

/// Labels of a bridge in the new key, analysed as leading into its tonic (so D reads `V7`).
pub fn bridge_labels(to: Key, bridge: &[ChordSpec; 2]) -> [ChordLabel; 2] {
    let specs = [bridge[0], bridge[1], ChordSpec::scale(0, ChordType::Triad)];
    let mut labels = progression_labels(to, &specs).into_iter();
    [
        labels.next().expect("three labels"),
        labels.next().expect("three labels"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::label::{MAX_NAME, MAX_NUMERAL};

    fn key(root: u8, scale: Scale) -> Key {
        Key::new(PitchClass::new(root), scale)
    }

    fn all_keys() -> Vec<Key> {
        Scale::ALL.into_iter().flat_map(Key::all_roots).collect()
    }

    fn names(to: Key, b: &[ChordSpec; 2]) -> [String; 2] {
        bridge_labels(to, b).map(|l| l.name)
    }

    #[test]
    fn mode_offset_table_matches_scale_order() {
        for (i, s) in Scale::ALL.into_iter().enumerate() {
            assert_eq!(MODE_OFFSET[i], mode_offset(s));
        }
    }

    #[test]
    fn key_hint_examples() {
        let pc = PitchClass::new;
        let c = key(0, Scale::Major);
        assert_eq!(key_hint(c, pc(0)), Hint::Current);
        assert_eq!(key_hint(c, pc(7)), Hint::Near(1));
        assert_eq!(key_hint(c, pc(5)), Hint::Near(1));
        assert_eq!(key_hint(c, pc(2)), Hint::Near(2));
        assert_eq!(key_hint(c, pc(10)), Hint::Near(2));
        assert_eq!(key_hint(c, pc(9)), Hint::Relative);
        assert_eq!(key_hint(c, pc(6)), Hint::None);
        assert_eq!(key_hint(key(2, Scale::Dorian), pc(0)), Hint::Relative);
        let am = key(9, Scale::NaturalMinor);
        assert_eq!(key_hint(am, pc(0)), Hint::Relative);
        assert_eq!(key_hint(am, pc(9)), Hint::Current);
        assert_eq!(key_hint(am, pc(4)), Hint::Near(1));
        assert_eq!(key_hint(am, pc(2)), Hint::Near(1));
        assert_eq!(key_hint(am, pc(11)), Hint::Near(2));
        assert_eq!(key_hint(am, pc(1)), Hint::None);
    }

    #[test]
    fn relation_examples() {
        let c = key(0, Scale::Major);
        assert_eq!(
            relation(c, key(9, Scale::NaturalMinor)),
            Relation { t: 9, d: 0 }
        );
        assert_eq!(relation(c, key(7, Scale::Major)), Relation { t: 7, d: 1 });
        assert_eq!(relation(c, key(2, Scale::Dorian)), Relation { t: 2, d: 0 });
        assert_eq!(relation(c, key(6, Scale::Major)), Relation { t: 6, d: 6 });
        assert_eq!(relation(c, key(1, Scale::Major)), Relation { t: 1, d: 5 });
    }

    #[test]
    fn golden_examples_from_c() {
        use BridgeRule::*;
        let c = key(0, Scale::Major);
        let cases: [(Key, BridgeRule, [&str; 2], [&str; 2]); 8] = [
            (
                key(0, Scale::NaturalMinor),
                Parallel,
                ["Fm", "G7"],
                ["iv", "V7"],
            ),
            (
                key(9, Scale::NaturalMinor),
                SameSignature,
                ["Dm", "E7"],
                ["iv", "V7"],
            ),
            (key(7, Scale::Major), Fifth, ["Am", "D7"], ["ii", "V7"]),
            (key(5, Scale::Major), Fifth, ["Dm", "C7"], ["vi", "V7"]),
            (
                key(1, Scale::Major),
                SemitoneUp,
                ["Ab7sus4", "Ab7"],
                ["V7sus4", "V7"],
            ),
            (key(2, Scale::Major), TwoFive, ["Em7", "A7"], ["ii7", "V7"]),
            (
                key(4, Scale::Major),
                CommonTone,
                ["C/E", "B7"],
                ["bVI/3", "V7"],
            ),
            (
                key(6, Scale::Major),
                Distant,
                ["G#m7", "C#7"],
                ["ii7", "V7"],
            ),
        ];
        for (to, rule, want_names, want_numerals) in cases {
            let (got_rule, b) = bridge_with_rule(c, to).unwrap();
            let labels = bridge_labels(to, &b);
            assert_eq!(got_rule, rule, "{to:?}");
            assert_eq!(names(to, &b), want_names, "{to:?}");
            assert_eq!(labels.map(|l| l.numeral), want_numerals, "{to:?}");
        }
    }

    #[test]
    fn modal_examples() {
        let c = key(0, Scale::Major);
        let cases = [
            (c, key(0, Scale::Dorian), ["F", "Bb"]),
            (c, key(0, Scale::Lydian), ["Am", "D"]),
            (c, key(0, Scale::Phrygian), ["Ab", "Db"]),
            (c, key(2, Scale::Dorian), ["G", "C"]),
            (c, key(4, Scale::NaturalMinor), ["Am", "B7"]),
            (
                key(9, Scale::NaturalMinor),
                key(4, Scale::Phrygian),
                ["C", "F"],
            ),
            (key(3, Scale::Major), key(8, Scale::Major), ["Fm", "Eb7"]),
            (c, key(10, Scale::Major), ["Cm7", "F7"]),
            (c, key(9, Scale::Major), ["Bm7", "E7"]),
            (c, key(3, Scale::Major), ["Fm7", "Bb7"]),
            (c, key(8, Scale::Major), ["C", "Eb7"]),
            (c, key(11, Scale::Major), ["C#m7", "F#7"]),
        ];
        for (from, to, want) in cases {
            let got = names(to, &bridge(from, to).unwrap());
            assert_eq!(got, want, "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn every_pair_has_a_bridge_resolving_to_the_new_tonic() {
        let keys = all_keys();
        assert_eq!(keys.len(), 84);
        for &from in &keys {
            for &to in &keys {
                let Some((rule, b)) = bridge_with_rule(from, to) else {
                    assert_eq!(from, to);
                    continue;
                };
                assert_ne!(from, to);
                let last = b[1];
                assert_eq!(last, cadence(to), "{from:?} -> {to:?}");
                let want = if tonal(to.scale) {
                    7
                } else {
                    cadence_root(to.scale)
                };
                assert_eq!(root_of(&last), want);
                assert!(b.iter().all(|c| matches!(c.body, ChordBody::Fixed { .. })));
                let labels = bridge_labels(to, &b);
                for l in &labels {
                    assert!(l.numeral.chars().count() <= MAX_NUMERAL, "{l:?}");
                    assert!(l.name.chars().count() <= MAX_NAME, "{l:?}");
                }
                if tonal(to.scale) {
                    assert_eq!(labels[1].numeral, "V7", "{from:?} -> {to:?}");
                }
                if matches!(rule, BridgeRule::SameSignature | BridgeRule::Fifth) {
                    assert_eq!(Some(b[0]), pivot(from, to));
                }
            }
        }
    }

    #[test]
    fn pivots_lie_in_the_old_key_and_are_plain_triads() {
        let keys = all_keys();
        let mut found = 0;
        for &from in &keys {
            for &to in &keys {
                let Some(p) = pivot(from, to) else { continue };
                found += 1;
                assert!(p.pitch_classes(to).iter().all(|&pc| from.contains(pc)));
                assert!(p.pitch_classes(to).iter().all(|&pc| to.contains(pc)));
                assert!(matches!(kind_of(&p), ChordKind::Maj | ChordKind::Min));
                assert_ne!(root_of(&p), 0);
            }
        }
        assert!(found > 0);
        for &from in &keys {
            for &to in &keys {
                if relation(from, to).d == 0 && from.root != to.root {
                    assert!(pivot(from, to).is_some(), "{from:?} -> {to:?}");
                }
            }
        }
    }
}
