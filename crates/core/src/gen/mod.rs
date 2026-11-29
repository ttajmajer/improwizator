//! Chord progression generator, first stage: diatonic chords only.
//!
//! Pipeline (pure, seeded, deterministic): form (phrases of `phrase_bars`, A A' B A'') ->
//! cadences -> chain over harmonic functions T/S/D with a rising tension curve -> chords of the
//! mode's dictionary ([`profile`]) -> decoration with chord types by `complexity` -> repair of the
//! hard rules (no equal neighbours, no endless swing). [`Style::Classic`] is the old
//! [`generate_progression`] and ignores every other parameter except `bars`, `chord_type`, `seed`.
//!
//! The sliders `complexity`, `tension`, `phrase_bars` are active; `borrowed` is reserved for
//! stage G2 (chords outside the scale) and has no effect yet.

mod form;
mod funcs;
mod phrase;
mod profile;
mod repair;
mod style;
#[cfg(test)]
mod tests;

use crate::rng::SplitMix64;
use crate::{generate_progression, ChordBody, ChordSpec, ChordStep, ChordType, Key};

/// Generator style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    /// The original table-driven generator: same seeds, same progressions.
    Classic,
    /// Functional pop harmony: T-S-D flow, V resolves, phrases end on D.
    Pop,
    /// Mode colour: characteristic chords, vamps, almost no dominants.
    Modal,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Classic, Style::Pop, Style::Modal];
}

/// How the progression ends. The engine loops, so [`Ending::Loop`] leaves the last chord
/// open (D or S) to lead back to the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ending {
    /// Ends on D or S that leads back to the start (default).
    Loop,
    /// Penultimate dominant-like chord, then the tonic. The loop join repeats the tonic.
    Authentic,
    /// Penultimate subdominant, then the tonic.
    Plagal,
    /// Ends on D.
    Half,
}

/// Generator settings. Sliders are 0..=10, out-of-range values are clamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GenParams {
    pub style: Style,
    /// Number of chords (one per bar).
    pub bars: usize,
    /// Share of extended chords (7, 9, 6, sus).
    pub complexity: u8,
    /// Amplitude of the tension curve and share of dominants and sus chords.
    pub tension: u8,
    /// Chords borrowed from other modes: inactive in G1.
    pub borrowed: u8,
    /// Bars per phrase, 2..=8 (default 4).
    pub phrase_bars: u8,
    pub ending: Ending,
    /// Chord type of every chord in [`Style::Classic`]; other styles choose their own.
    pub chord_type: ChordType,
    pub seed: u64,
}

impl Default for GenParams {
    fn default() -> Self {
        GenParams {
            style: Style::Pop,
            bars: 8,
            complexity: 3,
            tension: 5,
            borrowed: 0,
            phrase_bars: 4,
            ending: Ending::Loop,
            chord_type: ChordType::Triad,
            seed: 0,
        }
    }
}

/// Generates `p.bars` chords in `key` (only the scale matters in G1).
pub fn generate_chords(key: Key, p: &GenParams) -> Vec<ChordSpec> {
    generate_inner(key, p).0
}

/// Old-style steps for engines that do not know [`ChordSpec`] yet.
/// `None` if a chord is not diatonic (never the case in G1).
pub fn to_steps(specs: &[ChordSpec]) -> Option<Vec<ChordStep>> {
    specs
        .iter()
        .map(|s| match s.body {
            ChordBody::Scale { degree, ty } => Some(ChordStep {
                degree,
                chord_type: ty,
            }),
            ChordBody::Fixed { .. } => None,
        })
        .collect()
}

/// The progression and whether the safe template had to be used.
fn generate_inner(key: Key, p: &GenParams) -> (Vec<ChordSpec>, bool) {
    let Some(st) = style::table(p.style) else {
        let steps = generate_progression(key, p.bars, p.chord_type, p.seed);
        return (steps.into_iter().map(ChordSpec::from).collect(), false);
    };
    if p.bars == 0 {
        return (Vec::new(), false);
    }
    let mut g = phrase::Gen {
        prof: profile::profile(key.scale),
        st,
        complexity: p.complexity.min(10),
        tension: p.tension.min(10),
        rng: SplitMix64::new(p.seed),
    };
    let form::Built {
        mut specs,
        protected,
        closed,
    } = form::build(&mut g, p.bars, p.phrase_bars, p.ending);
    if repair::repair(&mut g, &mut specs, &protected, closed) {
        (specs, false)
    } else {
        (repair::fallback(&g, p.bars), true)
    }
}
