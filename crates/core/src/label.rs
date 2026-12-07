//! Chord labels: roman-numeral analysis and chord symbol, also for chords beyond the scale.
//!
//! Diatonic chords ([`ChordBody::Scale`]) are numbered by scale degree. Chords with explicit
//! intervals ([`ChordBody::Fixed`]) are analysed in context with the next chord (cyclically):
//! secondary dominants (`V7/ii`), tritone substitutes (`SubV/ii`), their ii chords (`ii7/V`),
//! otherwise a degree altered against the key's scale (`bVII`, `iv`). A slash bass adds `/3`,
//! `/5`, `/7` (chord tone) or `/ped` (pedal) to the numeral and `/<bass>` to the name.
//!
//! Names are spelled for the key: the tonic takes the letter its key signature gives (flat
//! parent majors F, Bb, Eb, Ab, Db; the six-accidental parent is spelled so the tonic reads
//! F#, Eb, Ab, Bb, B, Db or F), each scale degree the next letter, an altered degree the letter
//! of its numeral (`bVII` in C is Bb), a secondary dominant the letter a fifth (`SubV`: a second)
//! above its target. A double accidental falls back to the simpler enharmonic name.

use crate::{
    chord_pitch_classes, mode_offset, ChordBody, ChordKind, ChordSpec, ChordStep, ChordType, Key,
};

/// Longest numeral and name a pad can show.
pub const MAX_NUMERAL: usize = 8;
pub const MAX_NAME: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChordLabel {
    pub numeral: String,
    pub name: String,
}

const NUMERALS: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];
/// Fallback names when a letter spelling would need a double accidental; also the preferred
/// tonic names of the keys whose parent major has six accidentals.
const FLAT_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
const LETTERS: [&str; 7] = ["C", "D", "E", "F", "G", "A", "B"];
const LETTER_PCS: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
/// Letter of each parent major root: sharps, but flats for F, Bb, Eb, Ab and Db.
const PARENT_LETTER: [usize; 12] = [0, 1, 1, 2, 2, 3, 3, 4, 5, 5, 6, 6];
/// Parent major with six accidentals either way (F# / Gb).
const PARENT_SIX: u8 = 6;
/// Degree (0-based) of each semitone above the tonic in the major-scale table
/// `I bII II bIII III IV #IV V bVI VI bVII VII`.
const MAJOR_DEGREE: [usize; 12] = [0, 1, 1, 2, 2, 3, 3, 4, 5, 5, 6, 6];

/// Quality of a triad from the intervals of its third and fifth: (suffix, numeral mark, minor).
fn triad_quality(third: u8, fifth: u8) -> (&'static str, &'static str, bool) {
    match (third, fifth) {
        (3, 7) => ("m", "", true),
        (3, 6) => ("dim", "°", true),
        (4, 8) => ("aug", "+", false),
        (3, 8) => ("m#5", "", true),
        (4, 6) => ("b5", "", false),
        _ => ("", "", false),
    }
}

/// Seventh chord from the intervals of its third, fifth and seventh.
fn seventh_quality(third: u8, fifth: u8, seventh: u8) -> (String, String, bool) {
    let known = match (third, fifth, seventh) {
        (4, 7, 11) => Some(("maj7", "maj7", false)),
        (4, 7, 10) => Some(("7", "7", false)),
        (3, 7, 10) => Some(("m7", "7", true)),
        (3, 6, 10) => Some(("m7b5", "ø7", true)),
        (3, 6, 9) => Some(("dim7", "°7", true)),
        (3, 7, 11) => Some(("mMaj7", "maj7", true)),
        (4, 8, 11) => Some(("maj7#5", "+maj7", false)),
        _ => None,
    };
    if let Some((suffix, mark, minor)) = known {
        return (suffix.into(), mark.into(), minor);
    }
    let (tri, mark, minor) = triad_quality(third, fifth);
    let top = match seventh {
        11 => "maj7",
        10 => "7",
        _ => "6",
    };
    (format!("{tri}{top}"), format!("{mark}{top}"), minor)
}

fn fifth_alteration(fifth: u8) -> &'static str {
    match fifth {
        6 => "b5",
        8 => "#5",
        _ => "",
    }
}

/// (suffix, numeral mark, minor) of a chord type from the intervals of its upper notes above
/// the root. Total: every combination a scale can produce gets a name, never a placeholder.
fn chord_quality(ty: ChordType, rel: &[u8]) -> (String, String, bool) {
    let at = |i: usize, default: u8| rel.get(i).copied().unwrap_or(default);
    match ty {
        ChordType::Triad => {
            let (suffix, mark, minor) = triad_quality(at(0, 4), at(1, 7));
            (suffix.into(), mark.into(), minor)
        }
        ChordType::Seventh => seventh_quality(at(0, 4), at(1, 7), at(2, 11)),
        ChordType::Sixth => {
            let (tri, mark, minor) = triad_quality(at(0, 4), at(1, 7));
            let six = if at(2, 9) == 9 { "6" } else { "b6" };
            (format!("{tri}{six}"), format!("{mark}{six}"), minor)
        }
        ChordType::Ninth => {
            let (suffix, mark, minor) = seventh_quality(at(0, 4), at(1, 7), at(2, 11));
            let ninth = |text: &str| {
                if at(3, 2) == 2 {
                    text.replacen('7', "9", 1)
                } else {
                    format!("{text}b9")
                }
            };
            (ninth(&suffix), ninth(&mark), minor)
        }
        ChordType::Sus2 => {
            let second = if at(0, 2) == 2 { "sus2" } else { "susb2" };
            let suffix = format!("{second}{}", fifth_alteration(at(1, 7)));
            (suffix.clone(), suffix, false)
        }
        ChordType::Sus4 => {
            let fourth = if at(0, 5) == 5 { "sus4" } else { "sus#4" };
            let suffix = format!("{fourth}{}", fifth_alteration(at(1, 7)));
            (suffix.clone(), suffix, false)
        }
    }
}

/// Letter (0 = C) of the key's tonic, from the key signature of its parent major.
fn tonic_letter(key: Key) -> usize {
    let offset = mode_offset(key.scale);
    let mode_degree = MAJOR_DEGREE[usize::from(offset)];
    let parent = (key.root.value() + 12 - offset) % 12;
    if parent != PARENT_SIX {
        return (PARENT_LETTER[usize::from(parent)] + mode_degree) % 7;
    }
    let (sharp, flat) = ((3 + mode_degree) % 7, (4 + mode_degree) % 7);
    if spell(flat, key.root.value()) == FLAT_NAMES[usize::from(key.root.value())] {
        flat
    } else {
        sharp
    }
}

/// Name of the key's tonic as its key signature spells it (`Bb` in Bb major, `F#` in F# major).
pub fn tonic_name(key: Key) -> String {
    spell(tonic_letter(key), key.root.value())
}

/// Label of a diatonic chord: scale-degree numeral (case by the third) and chord name.
pub fn chord_label(key: Key, step: ChordStep) -> ChordLabel {
    let pcs = chord_pitch_classes(key, step.degree, step.chord_type);
    let root = pcs[0];
    let rel: Vec<u8> = pcs[1..]
        .iter()
        .map(|p| (p.value() + 12 - root.value()) % 12)
        .collect();
    let (suffix, mark, minor) = chord_quality(step.chord_type, &rel);
    let roman = NUMERALS[step.degree % 7];
    let roman = if minor {
        roman.to_lowercase()
    } else {
        roman.to_string()
    };
    ChordLabel {
        numeral: format!("{roman}{mark}"),
        name: format!(
            "{}{suffix}",
            spell(tonic_letter(key) + step.degree, root.value())
        ),
    }
}

/// Labels of a whole progression; `Fixed` chords are analysed against the next chord
/// (the last one against the first).
pub fn progression_labels(key: Key, specs: &[ChordSpec]) -> Vec<ChordLabel> {
    (0..specs.len()).map(|i| label_at(key, specs, i)).collect()
}

/// Semitones of `spec`'s root above the key root.
fn root_offset(key: Key, spec: &ChordSpec) -> u8 {
    (spec.root_pitch_class(key).value() + 12 - key.root.value()) % 12
}

/// Degree (0-based) and accidental (-2..=2 semitones) of a root `offset` semitones above the
/// tonic, against the key's own scale: a scale tone keeps its plain degree (in A minor C is
/// III), any other tone takes the degree of the major-scale table, altered (Bb in C is bVII).
fn degree_of(key: Key, offset: u8) -> (usize, i8) {
    let ivs = key.scale.intervals();
    if let Some(d) = ivs.iter().position(|&i| i == offset) {
        return (d, 0);
    }
    let d = MAJOR_DEGREE[usize::from(offset % 12)];
    let diff = (i16::from(offset) - i16::from(ivs[d]) + 6).rem_euclid(12) - 6;
    (d, diff as i8)
}

fn accidental(acc: i8) -> &'static str {
    match acc {
        -2 => "bb",
        -1 => "b",
        1 => "#",
        2 => "##",
        _ => "",
    }
}

fn roman(key: Key, offset: u8, minor: bool) -> String {
    let (d, acc) = degree_of(key, offset);
    let numeral = if minor {
        NUMERALS[d].to_lowercase()
    } else {
        NUMERALS[d].to_string()
    };
    format!("{}{numeral}", accidental(acc))
}

/// Note name of `pc` spelled on `letter`; flat-name fallback for double accidentals.
fn spell(letter: usize, pc: u8) -> String {
    let letter = letter % 7;
    let diff = (i16::from(pc) - i16::from(LETTER_PCS[letter]) + 6).rem_euclid(12) - 6;
    match diff {
        -1 => format!("{}b", LETTERS[letter]),
        0 => LETTERS[letter].to_string(),
        1 => format!("{}#", LETTERS[letter]),
        _ => FLAT_NAMES[usize::from(pc % 12)].to_string(),
    }
}

/// Letter (0 = C) of the degree `offset` semitones above the tonic.
fn letter_of(key: Key, offset: u8) -> usize {
    tonic_letter(key) + degree_of(key, offset).0
}

/// Letter of a `Fixed` chord's root: a secondary dominant (and its ii) by its target's letter,
/// any other chord by the degree of its numeral.
fn fixed_letter(key: Key, specs: &[ChordSpec], i: usize, kind: ChordKind) -> usize {
    let target_letter = |t: usize| letter_of(key, root_offset(key, &specs[t]));
    if let Some((f, target)) = function_at(key, specs, i) {
        return target_letter(target) + if f == Function::V { 4 } else { 1 };
    }
    if matches!(kind, ChordKind::Min7 | ChordKind::HalfDim7) {
        let next = (i + 1) % specs.len();
        if let Some((_, target)) = function_at(key, specs, next) {
            let offset = root_offset(key, &specs[i]);
            if (offset + 12 - root_offset(key, &specs[target])) % 12 == 2 {
                return target_letter(target) + 1;
            }
        }
    }
    letter_of(key, root_offset(key, &specs[i]))
}

/// Letter steps above the chord root for a chord tone `interval` semitones above it.
fn tone_steps(kind: ChordKind, interval: u8) -> usize {
    match interval {
        1 | 2 => 1,
        3 | 4 => 2,
        5 => 3,
        6 | 7 => 4,
        8 if kind == ChordKind::Aug => 4,
        8 => 5,
        9 if kind == ChordKind::Dim7 => 6,
        9 => 5,
        _ => 6,
    }
}

fn is_minor_kind(kind: ChordKind) -> bool {
    let ivs = kind.intervals();
    ivs.contains(&3) && !ivs.contains(&4)
}

fn is_dominant(spec: &ChordSpec) -> Option<ChordKind> {
    match spec.body {
        ChordBody::Fixed {
            kind: kind @ (ChordKind::Dom7 | ChordKind::Dom9),
            ..
        } => Some(kind),
        _ => None,
    }
}

/// Whether `spec` has a minor (or diminished) third, for the case of its numeral.
fn is_minor(key: Key, spec: &ChordSpec) -> bool {
    match spec.body {
        ChordBody::Fixed { kind, .. } => is_minor_kind(kind),
        ChordBody::Scale { degree, .. } => {
            let pcs = chord_pitch_classes(key, degree, ChordType::Triad);
            (pcs[1].value() + 12 - pcs[0].value()) % 12 == 3
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Function {
    /// Dominant a fifth above the target.
    V,
    /// Dominant a semitone above the target (tritone substitute).
    SubV,
}

/// Secondary function of the chord at `i` towards the next one, with the target's index.
fn function_at(key: Key, specs: &[ChordSpec], i: usize) -> Option<(Function, usize)> {
    is_dominant(&specs[i])?;
    let next = (i + 1) % specs.len();
    let (cur, target) = (root_offset(key, &specs[i]), root_offset(key, &specs[next]));
    match (cur + 12 - target) % 12 {
        7 => Some((Function::V, next)),
        1 => Some((Function::SubV, next)),
        _ => None,
    }
}

/// `/x` for a target chord, empty for the tonic.
fn target_suffix(key: Key, target: &ChordSpec) -> String {
    let offset = root_offset(key, target);
    if offset == 0 {
        String::new()
    } else {
        format!("/{}", roman(key, offset, is_minor(key, target)))
    }
}

/// Numeral mark of a chord kind, in the style of the diatonic labels.
fn kind_mark(kind: ChordKind) -> &'static str {
    match kind {
        ChordKind::Maj | ChordKind::Min => "",
        ChordKind::Dim => "°",
        ChordKind::Aug => "+",
        ChordKind::Sus2 => "sus2",
        ChordKind::Sus4 => "sus4",
        ChordKind::Maj7 | ChordKind::MinMaj7 => "maj7",
        ChordKind::Dom7 | ChordKind::Min7 => "7",
        ChordKind::HalfDim7 => "ø7",
        ChordKind::Dim7 => "°7",
        ChordKind::Maj6 | ChordKind::Min6 => "6",
        ChordKind::Add9 | ChordKind::MinAdd9 => "add9",
        ChordKind::Maj9 => "maj9",
        ChordKind::Dom9 | ChordKind::Min9 => "9",
        ChordKind::Dom7sus4 => "7sus4",
    }
}

/// Numeral split into parts that can be dropped to fit [`MAX_NUMERAL`].
struct Numeral {
    base: String,
    mark: String,
    target: String,
    /// Plain altered degree for a functional numeral that does not fit.
    plain: Option<(String, String)>,
}

fn fixed_numeral(key: Key, specs: &[ChordSpec], i: usize, kind: ChordKind) -> Numeral {
    let spec = &specs[i];
    let offset = root_offset(key, spec);
    let plain = (
        roman(key, offset, is_minor_kind(kind)),
        kind_mark(kind).to_string(),
    );
    let functional = |base: &str, mark: &str, target: usize| Numeral {
        base: base.into(),
        mark: mark.into(),
        target: target_suffix(key, &specs[target]),
        plain: Some(plain.clone()),
    };
    if let Some((f, target)) = function_at(key, specs, i) {
        let mark = if kind == ChordKind::Dom9 { "9" } else { "7" };
        return match f {
            Function::V => functional("V", mark, target),
            Function::SubV => functional("SubV", "", target),
        };
    }
    if matches!(kind, ChordKind::Min7 | ChordKind::HalfDim7) {
        let next = (i + 1) % specs.len();
        if let Some((_, target)) = function_at(key, specs, next) {
            if (offset + 12 - root_offset(key, &specs[target])) % 12 == 2 {
                return functional("ii", kind_mark(kind), target);
            }
        }
    }
    Numeral {
        base: plain.0,
        mark: plain.1,
        target: String::new(),
        plain: None,
    }
}

/// `/3`, `/5`, `/7` when the slash bass is that chord tone, `/ped` otherwise; empty without one.
fn inversion(key: Key, spec: &ChordSpec) -> String {
    let root = spec.root_pitch_class(key);
    let bass = spec.bass_pitch_class(key);
    if bass == root {
        return String::new();
    }
    let pcs = spec.pitch_classes(key);
    let rel = |pc: u8| (pc + 12 - root.value()) % 12;
    let has = |i: u8| pcs.iter().any(|p| rel(p.value()) == i);
    let interval = rel(bass.value());
    if !has(interval) {
        return "/ped".into();
    }
    match interval {
        3 | 4 => "/3",
        6..=8 => "/5",
        10 | 11 => "/7",
        9 if has(3) && has(6) && !has(7) => "/7",
        _ => "/ped",
    }
    .into()
}

/// First candidate that fits [`MAX_NUMERAL`]: drop the mark, then the inversion, then fall back
/// to the plain altered degree.
fn fit_numeral(n: &Numeral, inv: &str) -> String {
    let Numeral {
        base,
        mark,
        target,
        plain,
    } = n;
    let mut candidates = vec![
        format!("{base}{mark}{target}{inv}"),
        format!("{base}{target}{inv}"),
        format!("{base}{mark}{target}"),
        format!("{base}{target}"),
    ];
    if let Some((pb, pm)) = plain {
        candidates.extend([
            format!("{pb}{pm}{inv}"),
            format!("{pb}{inv}"),
            format!("{pb}{pm}"),
            pb.clone(),
        ]);
    }
    let last = candidates.last().cloned().unwrap_or_default();
    candidates
        .into_iter()
        .find(|c| c.chars().count() <= MAX_NUMERAL)
        .unwrap_or(last)
}

fn fit_name(chord: String, bass: Option<String>) -> String {
    match bass {
        Some(b) if chord.chars().count() + 1 + b.chars().count() <= MAX_NAME => {
            format!("{chord}/{b}")
        }
        _ => chord,
    }
}

fn label_at(key: Key, specs: &[ChordSpec], i: usize) -> ChordLabel {
    let spec = &specs[i];
    let inv = inversion(key, spec);
    let bass_pc = spec.bass_pitch_class(key).value();
    match spec.body {
        ChordBody::Scale { degree, ty } => {
            let base = chord_label(
                key,
                ChordStep {
                    degree,
                    chord_type: ty,
                },
            );
            if inv.is_empty() {
                return base;
            }
            let (roman, mark) = base.numeral.split_at(NUMERALS[degree % 7].len());
            let n = Numeral {
                base: roman.into(),
                mark: mark.into(),
                target: String::new(),
                plain: None,
            };
            let bass = spell(
                letter_of(key, (bass_pc + 12 - key.root.value()) % 12),
                bass_pc,
            );
            ChordLabel {
                numeral: fit_numeral(&n, &inv),
                name: fit_name(base.name, Some(bass)),
            }
        }
        ChordBody::Fixed { kind, .. } => {
            let numeral = fit_numeral(&fixed_numeral(key, specs, i, kind), &inv);
            let root_pc = spec.root_pitch_class(key).value();
            let root_letter = fixed_letter(key, specs, i, kind);
            let chord = format!("{}{}", spell(root_letter, root_pc), kind.symbol());
            let bass = (!inv.is_empty()).then(|| {
                let interval = (bass_pc + 12 - root_pc) % 12;
                let letter = if inv == "/ped" {
                    letter_of(key, (bass_pc + 12 - key.root.value()) % 12)
                } else {
                    root_letter + tone_steps(kind, interval)
                };
                spell(letter, bass_pc)
            });
            ChordLabel {
                numeral,
                name: fit_name(chord, bass),
            }
        }
    }
}

#[cfg(test)]
mod tests;
