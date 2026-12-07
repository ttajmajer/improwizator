//! Chord progression generator, first stage: diatonic chords only.
//!
//! Pipeline (pure, seeded, deterministic): form (phrases of `phrase_bars`, A A' B A'') ->
//! cadences -> chain over harmonic functions T/S/D with a rising tension curve -> chords of the
//! mode's dictionary ([`profile`]) -> decoration with chord types by `complexity` -> repair of the
//! hard rules (no equal neighbours, no endless swing) -> optional harmonic decoration ([`Deco`],
//! chords outside the scale). [`Style::Classic`] is the old [`generate_progression`] and ignores
//! every other parameter except `bars`, `chord_type`, `seed` and `deco`.
//!
//! With every decoration switch off or `deco.amount == 0` the result is exactly the undecorated
//! progression.

mod deco;
mod form;
mod funcs;
mod phrase;
mod profile;
mod repair;
mod style;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_deco;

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
    /// Harmonic decoration applied after repair.
    pub deco: Deco,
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
            deco: Deco::default(),
            phrase_bars: 4,
            ending: Ending::Loop,
            chord_type: ChordType::Triad,
            seed: 0,
        }
    }
}

/// Harmonic decoration switches. `amount` is 0..=10 (clamped) and scales both the chance of each
/// technique and the cap on replaced chords.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Deco {
    /// Secondary dominants (V7/x) and ii-V/x.
    pub secdom: bool,
    /// Chords borrowed from the parallel mode.
    pub borrow: bool,
    /// Tritone substitution of dominants.
    pub tritone: bool,
    /// Inversions leading the bass by step.
    pub slash: bool,
    /// Pedal bass under 2-4 chords.
    pub pedal: bool,
    pub amount: u8,
}

impl Default for Deco {
    fn default() -> Self {
        Deco {
            secdom: false,
            borrow: false,
            tritone: false,
            slash: false,
            pedal: false,
            amount: 5,
        }
    }
}

impl Deco {
    /// Whether any technique is switched on.
    pub fn any(&self) -> bool {
        self.secdom || self.borrow || self.tritone || self.slash || self.pedal
    }
}

/// Generates `p.bars` chords in `key`.
pub fn generate_chords(key: Key, p: &GenParams) -> Vec<ChordSpec> {
    let base = generate_base(key, p);
    let tension = form::tension_curve(p.bars, p.phrase_bars, p.tension.min(10));
    let ctx = deco::DecoCtx {
        protected: &base.protected,
        closed: base.closed,
        tension: &tension,
        complexity: p.complexity.min(10),
        prof: profile::profile(key.scale),
        mul: style::deco_mul(p.style),
    };
    deco::decorate(key, base.specs, &ctx, &p.deco, p.seed)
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

/// The undecorated progression with the slots decoration must respect.
struct Base {
    specs: Vec<ChordSpec>,
    protected: Vec<bool>,
    closed: bool,
    /// The safe template had to be used (checked by the tests).
    #[cfg_attr(not(test), allow(dead_code))]
    fallback: bool,
}

/// Slot 0 and, if `last`, the final slot are protected.
fn edge_protection(bars: usize, last: bool) -> Vec<bool> {
    (0..bars)
        .map(|i| i == 0 || (last && i + 1 == bars))
        .collect()
}

/// The undecorated progression and whether the safe template had to be used.
#[cfg(test)]
fn generate_inner(key: Key, p: &GenParams) -> (Vec<ChordSpec>, bool) {
    let b = generate_base(key, p);
    (b.specs, b.fallback)
}

fn generate_base(key: Key, p: &GenParams) -> Base {
    let Some(st) = style::table(p.style) else {
        let steps = generate_progression(key, p.bars, p.chord_type, p.seed);
        return Base {
            specs: steps.into_iter().map(ChordSpec::from).collect(),
            protected: edge_protection(p.bars, false),
            closed: false,
            fallback: false,
        };
    };
    if p.bars == 0 {
        return Base {
            specs: Vec::new(),
            protected: Vec::new(),
            closed: false,
            fallback: false,
        };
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
        Base {
            specs,
            protected,
            closed,
            fallback: false,
        }
    } else {
        Base {
            specs: repair::fallback(&g, p.bars),
            protected: edge_protection(p.bars, true),
            closed: false,
            fallback: true,
        }
    }
}
