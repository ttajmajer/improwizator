//! UI-independent logic: model -> commands, chord labels, scheduler state -> view.

use impro_core::{
    chord_pitch_classes, ChordStep, ChordType, Ending, Key, PitchClass, Scale, Style,
};
use impro_engine::{ApplyAt, ChordBars, Cmd, PartsState, State, MAX_BPM, MIN_BPM};

use crate::i18n::{self, Msg};
use crate::logic_parts::{parts_view, PartsView};

pub const MIN_BARS: usize = 1;
pub const MAX_BARS: usize = 16;
pub const ROOT_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
/// Generator styles in the order of the STYL control, with their labels.
pub const STYLES: [Style; 3] = [Style::Classic, Style::Pop, Style::Modal];
/// Progression endings in the order of the KONIEC control, with their labels.
pub const ENDINGS: [Ending; 4] = [
    Ending::Loop,
    Ending::Authentic,
    Ending::Plagal,
    Ending::Half,
];
/// Range of the generator sliders (complexity, tension).
pub const SLIDER_MAX: u8 = 10;
pub const PHRASE_MIN: u8 = 2;
pub const PHRASE_MAX: u8 = 8;
/// Environment variable that picks the generator style a fresh [`Params`] starts with (`classic`,
/// `pop`, `modal`); the STYL keys of the GENERATOR plate change it afterwards.
pub const STYLE_ENV: &str = "IMPRO_STYLE";
const NUMERALS: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];

pub fn scale_label(scale: Scale) -> &'static str {
    match scale {
        Scale::Major => Msg::ScaleMajor.t(),
        Scale::NaturalMinor => Msg::ScaleMinor.t(),
        Scale::Dorian => Msg::ScaleDorian.t(),
        Scale::Phrygian => Msg::ScalePhrygian.t(),
        Scale::Lydian => Msg::ScaleLydian.t(),
        Scale::Mixolydian => Msg::ScaleMixolydian.t(),
        Scale::Locrian => Msg::ScaleLocrian.t(),
    }
}

pub fn chord_type_label(ty: ChordType) -> &'static str {
    match ty {
        ChordType::Triad => Msg::Triad.t(),
        ChordType::Seventh => Msg::Seventh.t(),
        ChordType::Sus2 => "Sus2",
        ChordType::Sus4 => "Sus4",
        ChordType::Sixth => Msg::Sixth.t(),
        ChordType::Ninth => Msg::Ninth.t(),
    }
}

pub fn style_label(style: Style) -> &'static str {
    match style {
        Style::Classic => Msg::StyleClassic.t(),
        Style::Modal => Msg::StyleModal.t(),
        _ => "Pop",
    }
}

pub fn ending_label(ending: Ending) -> &'static str {
    match ending {
        Ending::Loop => Msg::EndingLoop.t(),
        Ending::Authentic => Msg::EndingAuthentic.t(),
        Ending::Plagal => Msg::EndingPlagal.t(),
        Ending::Half => Msg::EndingHalf.t(),
    }
}

/// Style named `classic`, `pop` or `modal` (any case); `None` for anything else.
pub fn style_from_name(name: &str) -> Option<Style> {
    match name.trim().to_ascii_lowercase().as_str() {
        "classic" | "klasyk" => Some(Style::Classic),
        "pop" => Some(Style::Pop),
        "modal" | "modalny" => Some(Style::Modal),
        _ => None,
    }
}

/// Pop, or the style named by [`STYLE_ENV`]. Tests always get Pop, whatever the environment says.
fn default_style() -> Style {
    if cfg!(test) {
        return Style::Pop;
    }
    std::env::var(STYLE_ENV)
        .ok()
        .and_then(|v| style_from_name(&v))
        .unwrap_or(Style::Pop)
}

/// Moves `index` by `delta` in a list of `len` entries, wrapping around.
fn cycle_index(index: usize, delta: i32, len: usize) -> usize {
    (index as i64 + i64::from(delta)).rem_euclid(len as i64) as usize
}

fn step_u8(value: u8, delta: i32, min: u8, max: u8) -> u8 {
    i64::from(value)
        .saturating_add(i64::from(delta))
        .clamp(i64::from(min), i64::from(max)) as u8
}

/// The three knobs of the GENERATOR plate, in the order of their positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenKnob {
    Complexity,
    Tension,
    Phrase,
}

impl GenKnob {
    pub const ALL: [GenKnob; 3] = [GenKnob::Complexity, GenKnob::Tension, GenKnob::Phrase];

    pub fn name(self) -> &'static str {
        match self {
            GenKnob::Complexity => Msg::Complexity.t(),
            GenKnob::Tension => Msg::Tension.t(),
            GenKnob::Phrase => Msg::Phrase.t(),
        }
    }

    /// (lowest, highest) value of the knob.
    pub fn range(self) -> (u8, u8) {
        match self {
            GenKnob::Complexity | GenKnob::Tension => (0, SLIDER_MAX),
            GenKnob::Phrase => (PHRASE_MIN, PHRASE_MAX),
        }
    }

    /// Text of the value chip under the knob.
    pub fn value_text(self, value: u8) -> String {
        match self {
            GenKnob::Complexity | GenKnob::Tension => format!("{value}/{SLIDER_MAX}"),
            GenKnob::Phrase => format!("{value} {}", Msg::BarsAbbrev.t()),
        }
    }
}

/// The harmony section of the window: what all parts share. The chord type belongs to the Pad
/// (`PadParams::chord_type`, `PadParams::follow`). The generator settings (`style` ... `ending`)
/// are part of the progression: changing one is like changing the seed.
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    pub root: u8,
    pub scale: Scale,
    /// Number of chords in the progression.
    pub bars: usize,
    pub seed: u64,
    pub bpm: f64,
    /// Bars per chord (1, 2 or 4).
    pub chord_bars: ChordBars,
    pub style: Style,
    /// Share of extended chords, 0..=[`SLIDER_MAX`].
    pub complexity: u8,
    /// Tension curve and share of dominants, 0..=[`SLIDER_MAX`].
    pub tension: u8,
    /// Bars per phrase, [`PHRASE_MIN`]..=[`PHRASE_MAX`].
    pub phrase_bars: u8,
    pub ending: Ending,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            root: 0,
            scale: Scale::Major,
            bars: 8,
            seed: 1,
            bpm: 120.0,
            chord_bars: ChordBars::One,
            style: default_style(),
            complexity: 3,
            tension: 5,
            phrase_bars: 4,
            ending: Ending::Loop,
        }
    }
}

impl Params {
    pub fn key(&self) -> Key {
        Key::new(PitchClass::new(self.root), self.scale)
    }

    pub fn clamped_bars(&self) -> usize {
        self.bars.clamp(MIN_BARS, MAX_BARS)
    }

    pub fn clamped_complexity(&self) -> u8 {
        self.complexity.min(SLIDER_MAX)
    }

    pub fn clamped_tension(&self) -> u8 {
        self.tension.min(SLIDER_MAX)
    }

    pub fn clamped_phrase_bars(&self) -> u8 {
        self.phrase_bars.clamp(PHRASE_MIN, PHRASE_MAX)
    }

    /// STYL: `delta` entries along [`STYLES`], wrapping around.
    pub fn step_style(&mut self, delta: i32) {
        let i = STYLES.iter().position(|s| *s == self.style).unwrap_or(0);
        self.style = STYLES[cycle_index(i, delta, STYLES.len())];
    }

    /// KONIEC: `delta` entries along [`ENDINGS`], wrapping around.
    pub fn step_ending(&mut self, delta: i32) {
        let i = ENDINGS.iter().position(|e| *e == self.ending).unwrap_or(0);
        self.ending = ENDINGS[cycle_index(i, delta, ENDINGS.len())];
    }

    pub fn step_complexity(&mut self, delta: i32) {
        self.complexity = step_u8(self.complexity, delta, 0, SLIDER_MAX);
    }

    pub fn step_tension(&mut self, delta: i32) {
        self.tension = step_u8(self.tension, delta, 0, SLIDER_MAX);
    }

    pub fn step_phrase_bars(&mut self, delta: i32) {
        self.phrase_bars = step_u8(self.phrase_bars, delta, PHRASE_MIN, PHRASE_MAX);
    }

    pub fn generator_value(&self, knob: GenKnob) -> u8 {
        match knob {
            GenKnob::Complexity => self.clamped_complexity(),
            GenKnob::Tension => self.clamped_tension(),
            GenKnob::Phrase => self.clamped_phrase_bars(),
        }
    }

    /// Turns a knob of the GENERATOR plate by `steps` detents (stops at both ends).
    pub fn turn_generator(&mut self, knob: GenKnob, steps: i32) {
        match knob {
            GenKnob::Complexity => self.step_complexity(steps),
            GenKnob::Tension => self.step_tension(steps),
            GenKnob::Phrase => self.step_phrase_bars(steps),
        }
    }

    /// Double click on a knob: back to the value of a fresh [`Params`].
    pub fn reset_generator(&mut self, knob: GenKnob) {
        let default = Self::default();
        match knob {
            GenKnob::Complexity => self.complexity = default.complexity,
            GenKnob::Tension => self.tension = default.tension,
            GenKnob::Phrase => self.phrase_bars = default.phrase_bars,
        }
    }

    pub fn clamped_bpm(&self) -> f64 {
        if self.bpm.is_finite() {
            self.bpm.clamp(MIN_BPM, MAX_BPM)
        } else {
            120.0
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChordLabel {
    pub numeral: String,
    pub name: String,
}

/// A generated progression: labels for display and the commands that start it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub labels: Vec<ChordLabel>,
    pub commands: Vec<Cmd>,
}

impl Plan {
    /// `ReplaceParts` with this plan's parts, progression and `chord_bars` (what `StartParts`
    /// would play), for a running engine: one command, so both parts change in the same bar.
    pub fn replace_command(&self, when: ApplyAt) -> Option<Cmd> {
        self.commands.iter().find_map(|c| match c {
            Cmd::StartParts {
                parts,
                progression,
                chord_bars,
            } => Some(Cmd::ReplaceParts {
                parts: parts.clone(),
                progression: progression.clone(),
                chord_bars: *chord_bars,
                when,
            }),
            _ => None,
        })
    }
}

pub fn bpm_command(params: &Params) -> Cmd {
    Cmd::SetBpm(params.clamped_bpm())
}

/// Seed from a time value (nanoseconds since the epoch), SplitMix64-mixed so close values differ.
pub fn seed_from_nanos(nanos: u128) -> u64 {
    let mut z = (nanos as u64) ^ ((nanos >> 64) as u64);
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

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
        name: format!("{}{suffix}", ROOT_NAMES[usize::from(root.value())]),
    }
}

/// What the window shows about playback.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub playing: bool,
    /// Index into the displayed progression; `None` when stopped or out of range.
    pub current: Option<usize>,
    pub status: String,
    /// What the engine reports about the parts (notes of the current chord, mute, route).
    pub parts: PartsView,
}

/// Engine state and part information merged into one view.
pub fn view_of(state: &State, parts: &PartsState, progression_len: usize) -> View {
    let current =
        (state.playing && state.chord_index < progression_len).then_some(state.chord_index);
    let status = i18n::engine_status(i18n::lang(), state.playing, state.bar + 1, state.bpm);
    View {
        playing: state.playing,
        current,
        status,
        parts: parts_view(parts),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic_parts::PartsView;

    fn state(playing: bool, bar: u64, chord_index: usize) -> State {
        State {
            playing,
            bar,
            chord_index,
            bpm: 120.0,
            pending_replace: false,
        }
    }

    fn label(params: &Params, ty: ChordType, degree: usize) -> ChordLabel {
        chord_label(
            params.key(),
            ChordStep {
                degree,
                chord_type: ty,
            },
        )
    }

    fn names(params: &Params, ty: ChordType) -> Vec<String> {
        (0..7).map(|d| label(params, ty, d).name).collect()
    }

    #[test]
    fn c_major_triad_numerals_and_names() {
        let p = Params::default();
        let want = [
            ("I", "C"),
            ("ii", "Dm"),
            ("iii", "Em"),
            ("IV", "F"),
            ("V", "G"),
            ("vi", "Am"),
            ("vii°", "Bdim"),
        ];
        for (d, w) in want.iter().enumerate() {
            let l = label(&p, ChordType::Triad, d);
            assert_eq!((l.numeral.as_str(), l.name.as_str()), *w);
        }
    }

    #[test]
    fn c_major_names_of_every_chord_type() {
        let p = Params::default();
        let table: [(ChordType, [&str; 7]); 6] = [
            (ChordType::Triad, ["C", "Dm", "Em", "F", "G", "Am", "Bdim"]),
            (
                ChordType::Seventh,
                ["Cmaj7", "Dm7", "Em7", "Fmaj7", "G7", "Am7", "Bm7b5"],
            ),
            (
                ChordType::Sus2,
                [
                    "Csus2", "Dsus2", "Esusb2", "Fsus2", "Gsus2", "Asus2", "Bsusb2b5",
                ],
            ),
            (
                ChordType::Sus4,
                [
                    "Csus4", "Dsus4", "Esus4", "Fsus#4", "Gsus4", "Asus4", "Bsus4b5",
                ],
            ),
            (
                ChordType::Sixth,
                ["C6", "Dm6", "Emb6", "F6", "G6", "Amb6", "Bdimb6"],
            ),
            (
                ChordType::Ninth,
                ["Cmaj9", "Dm9", "Em7b9", "Fmaj9", "G9", "Am9", "Bm7b5b9"],
            ),
        ];
        for (ty, want) in table {
            assert_eq!(names(&p, ty), want, "{ty:?}");
        }
    }

    #[test]
    fn numerals_of_new_chord_types() {
        let p = Params::default();
        let table = [
            (ChordType::Sus2, 0, "Isus2"),
            (ChordType::Sus4, 3, "IVsus#4"),
            (ChordType::Sixth, 0, "I6"),
            (ChordType::Sixth, 1, "ii6"),
            (ChordType::Ninth, 0, "Imaj9"),
            (ChordType::Ninth, 4, "V9"),
            (ChordType::Ninth, 6, "viiø7b9"),
        ];
        for (ty, d, want) in table {
            assert_eq!(label(&p, ty, d).numeral, want, "{ty:?} {d}");
        }
    }

    #[test]
    fn no_chord_label_shows_a_placeholder_for_any_key_scale_type_or_degree() {
        for root in 0..12 {
            for scale in Scale::ALL {
                let p = Params {
                    root,
                    scale,
                    ..Params::default()
                };
                for ty in ChordType::ALL {
                    for degree in 0..7 {
                        let l = label(&p, ty, degree);
                        assert!(
                            !l.name.contains('?') && !l.numeral.contains('?'),
                            "{root} {scale:?} {ty:?} {degree}: {l:?}"
                        );
                        assert!(!l.numeral.is_empty());
                        assert!(ROOT_NAMES.iter().any(|n| l.name.starts_with(n)));
                    }
                }
            }
        }
    }

    #[test]
    fn names_follow_root_and_scale() {
        let p = Params {
            root: 9,
            scale: Scale::NaturalMinor,
            ..Params::default()
        };
        assert_eq!(label(&p, ChordType::Triad, 0).name, "Am");
        assert_eq!(label(&p, ChordType::Triad, 0).numeral, "i");
        assert_eq!(label(&p, ChordType::Triad, 2).name, "C");
        let p = Params {
            root: 6,
            ..Params::default()
        };
        assert_eq!(label(&p, ChordType::Triad, 0).name, "F#");
        assert_eq!(label(&p, ChordType::Seventh, 4).numeral, "V7");
        assert_eq!(label(&p, ChordType::Seventh, 6).numeral, "viiø7");
    }

    #[test]
    fn replace_command_carries_the_start_parts_of_the_plan() {
        let plan = crate::logic_parts::build_plan(&crate::logic_parts::Setup::default()).unwrap();
        let Some(Cmd::StartParts {
            parts,
            progression,
            chord_bars,
        }) = plan.commands.last().cloned()
        else {
            panic!("plan has no StartParts");
        };
        assert_eq!(parts.len(), 3);
        for when in [ApplyAt::NextBar, ApplyAt::NextSequence] {
            assert_eq!(
                plan.replace_command(when),
                Some(Cmd::ReplaceParts {
                    parts: parts.clone(),
                    progression: progression.clone(),
                    chord_bars,
                    when
                })
            );
        }
        let empty = Plan {
            labels: Vec::new(),
            commands: vec![Cmd::SetBpm(120.0)],
        };
        assert_eq!(empty.replace_command(ApplyAt::NextBar), None);
    }

    #[test]
    fn bars_and_bpm_are_clamped() {
        let p = Params {
            bars: 0,
            bpm: 1.0,
            ..Params::default()
        };
        assert_eq!(p.clamped_bars(), MIN_BARS);
        assert_eq!(bpm_command(&p), Cmd::SetBpm(MIN_BPM));
        let p = Params {
            bars: 99,
            bpm: 1e9,
            ..Params::default()
        };
        assert_eq!(p.clamped_bars(), MAX_BARS);
        assert_eq!(bpm_command(&p), Cmd::SetBpm(MAX_BPM));
        let p = Params {
            bpm: f64::NAN,
            ..Params::default()
        };
        assert_eq!(bpm_command(&p), Cmd::SetBpm(120.0));
    }

    #[test]
    fn seed_mixing_separates_close_inputs() {
        assert_ne!(seed_from_nanos(1), seed_from_nanos(2));
        assert_eq!(seed_from_nanos(7), seed_from_nanos(7));
    }

    #[test]
    fn view_highlights_only_while_playing() {
        let parts = PartsState::default();
        let v = view_of(&state(true, 5, 1), &parts, 4);
        assert_eq!(v.current, Some(1));
        assert!(v.playing);
        assert_eq!(v.status, "Gra: takt 6, 120 BPM");
        let v = view_of(&state(false, 0, 0), &parts, 4);
        assert_eq!(v.current, None);
        assert_eq!(v.status, "Zatrzymany, 120 BPM");
        assert_eq!(v.parts, PartsView::default());
    }

    #[test]
    fn view_ignores_index_outside_progression() {
        let parts = PartsState::default();
        assert_eq!(view_of(&state(true, 9, 3), &parts, 2).current, None);
        assert_eq!(view_of(&state(true, 0, 0), &parts, 0).current, None);
    }

    #[test]
    fn style_names_and_labels() {
        for (name, style) in [
            ("classic", Some(Style::Classic)),
            ("Pop", Some(Style::Pop)),
            (" MODAL ", Some(Style::Modal)),
            ("klasyk", Some(Style::Classic)),
            ("jazz", None),
            ("", None),
        ] {
            assert_eq!(style_from_name(name), style, "{name:?}");
        }
        assert_eq!(STYLES, Style::ALL);
        assert_eq!(style_label(Style::Pop), "Pop");
        let labels: Vec<&str> = ENDINGS.iter().map(|e| ending_label(*e)).collect();
        assert_eq!(labels, ["Pętla", "Autentyczna", "Plagalna", "Półkadencja"]);
        assert_eq!(ending_label(Ending::Half), "Półkadencja");
    }

    #[test]
    fn generator_knobs_map_to_params_through_one_table() {
        // (knob, value read in a fresh Params, lowest, highest, text at 0 steps from default)
        let table = [
            (GenKnob::Complexity, 3, 0, 10, "3/10", "ZŁOŻONOŚĆ"),
            (GenKnob::Tension, 5, 0, 10, "5/10", "NAPIĘCIE"),
            (GenKnob::Phrase, 4, 2, 8, "4 TAKT.", "FRAZA"),
        ];
        assert_eq!(GenKnob::ALL, table.map(|t| t.0));
        for (knob, default, lo, hi, text, name) in table {
            let mut p = Params::default();
            assert_eq!(p.generator_value(knob), default, "{name}");
            assert_eq!(knob.range(), (lo, hi), "{name}");
            assert_eq!(knob.value_text(p.generator_value(knob)), text, "{name}");
            assert_eq!(knob.name(), name);
            p.turn_generator(knob, 1);
            assert_eq!(p.generator_value(knob), default + 1, "{name} up");
            p.turn_generator(knob, -2);
            assert_eq!(p.generator_value(knob), default - 1, "{name} down");
            p.turn_generator(knob, 1000);
            assert_eq!(p.generator_value(knob), hi, "{name} stops at the top");
            p.turn_generator(knob, -1000);
            assert_eq!(p.generator_value(knob), lo, "{name} stops at the bottom");
            p.reset_generator(knob);
            assert_eq!(p.generator_value(knob), default, "{name} reset");
            for other in GenKnob::ALL.into_iter().filter(|o| *o != knob) {
                let mut q = Params::default();
                q.turn_generator(knob, 2);
                assert_eq!(
                    q.generator_value(other),
                    Params::default().generator_value(other),
                    "{name} leaves {other:?} alone"
                );
            }
        }
        let mut p = Params::default();
        p.turn_generator(GenKnob::Complexity, 2);
        p.turn_generator(GenKnob::Phrase, 2);
        p.reset_generator(GenKnob::Complexity);
        assert_eq!((p.complexity, p.phrase_bars), (3, 6), "reset is per knob");
    }

    #[test]
    fn style_and_ending_lists_cover_every_choice_once() {
        let mut styles = Vec::new();
        let mut p = Params::default();
        for _ in 0..STYLES.len() {
            styles.push(p.style);
            p.step_style(1);
        }
        styles.sort_by_key(|s| style_label(*s));
        styles.dedup();
        assert_eq!(styles.len(), STYLES.len(), "stepping visits every style");
        let mut endings = Vec::new();
        for _ in 0..ENDINGS.len() {
            endings.push(p.ending);
            p.step_ending(1);
        }
        endings.sort_by_key(|e| ending_label(*e));
        endings.dedup();
        assert_eq!(endings.len(), ENDINGS.len());
    }

    #[test]
    fn generator_steppers_wrap_or_clamp() {
        let mut p = Params::default();
        assert_eq!((p.style, p.ending), (Style::Pop, Ending::Loop));
        p.step_style(1);
        assert_eq!(p.style, Style::Modal);
        p.step_style(1);
        assert_eq!(p.style, Style::Classic);
        p.step_style(-1);
        assert_eq!(p.style, Style::Modal);
        p.step_style(-7);
        assert_eq!(p.style, Style::Pop);
        p.step_ending(-1);
        assert_eq!(p.ending, Ending::Half);
        p.step_ending(1);
        assert_eq!(p.ending, Ending::Loop);
        p.step_complexity(100);
        p.step_tension(-100);
        p.step_phrase_bars(100);
        assert_eq!((p.complexity, p.tension, p.phrase_bars), (10, 0, 8));
        p.step_complexity(-100);
        p.step_tension(100);
        p.step_phrase_bars(-100);
        assert_eq!((p.complexity, p.tension, p.phrase_bars), (0, 10, 2));
        p.step_complexity(i32::MIN);
        assert_eq!(p.complexity, 0);
        p.complexity = 200;
        p.phrase_bars = 0;
        assert_eq!((p.clamped_complexity(), p.clamped_phrase_bars()), (10, 2));
    }
}
