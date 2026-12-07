//! Decoration: replaces slots of the repaired progression with chords outside the scale, slash
//! chords and pedals. Never inserts or removes slots, never touches slot 0, and leaves the input
//! untouched (without even seeding a RNG) when every switch is off or `amount == 0`.
//!
//! Techniques run in the order SEC.DOM -> BORROW -> TRITONE -> PEDAL -> SLASH, each on the shared
//! [`State`]; every change goes through [`State::try_replace`].

mod borrow;
mod pedal;
mod secdom;
mod slash;
#[cfg(test)]
mod tests;
mod tritone;

use super::profile::ModeProfile;
use super::repair::problems;
use super::style::DecoMul;
use super::Deco;
use crate::rng::SplitMix64;
use crate::{ChordBody, ChordKind, ChordSpec, Key};

/// Keeps the decoration stream independent of the base generator's stream.
const DECO_SALT: u64 = 0xDEC0_7A7E_5EED_0001;

/// Why a slot holds its chord.
#[allow(dead_code)] // variants other than Base are used by HZ-08..12
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Base,
    /// Secondary dominant of the chord in slot `target`.
    SecDom {
        target: usize,
    },
    /// The ii of a ii-V/x towards slot `target`.
    PreII {
        target: usize,
    },
    /// Tritone substitute of a dominant.
    SubV,
    Borrowed,
    Picardy,
    Slash,
    Pedal,
}

impl Role {
    /// Changes the harmony (counted against the cap) rather than only the bass.
    fn harmonic(self) -> bool {
        !matches!(self, Role::Base | Role::Slash | Role::Pedal)
    }
}

/// What the base generator knows about the progression.
#[allow(dead_code)] // tension, complexity, prof, mul are used by HZ-08..12
pub(crate) struct DecoCtx<'a> {
    /// Cadence slots: only TRITONE may change them.
    pub protected: &'a [bool],
    /// The progression ends on the tonic (the loop join repeats it).
    pub closed: bool,
    /// Target tension 0..=4 of every slot.
    pub tension: &'a [u8],
    pub complexity: u8,
    pub prof: &'static ModeProfile,
    pub mul: DecoMul,
}

/// Cap on harmonic replacements: `ceil(bars * amount / 20)`.
pub(crate) fn cap(bars: usize, amount: u8) -> usize {
    (bars * usize::from(amount.min(10))).div_ceil(20)
}

/// Weight of a slot for a chord of `kind`: the closer its tension to the slot's target, the higher.
pub(crate) fn place_weight(target: u8, kind: ChordKind) -> u32 {
    [8, 6, 4, 3, 2][usize::from(target.abs_diff(kind.tension()).min(4))]
}

/// The progression being decorated.
#[allow(dead_code)] // read by the techniques of HZ-08..12
pub(crate) struct State<'a> {
    pub key: Key,
    pub specs: Vec<ChordSpec>,
    pub roles: Vec<Role>,
    /// Slots no later technique may change (slot 0, targets of secondary dominants).
    pub locked: Vec<bool>,
    pub ctx: &'a DecoCtx<'a>,
    pub rng: SplitMix64,
    /// Clamped `amount`, 1..=10.
    pub amount: u8,
    /// Harmonic replacements still allowed.
    pub budget: usize,
}

impl<'a> State<'a> {
    pub(crate) fn new(
        key: Key,
        base: Vec<ChordSpec>,
        ctx: &'a DecoCtx<'a>,
        amount: u8,
        seed: u64,
    ) -> Self {
        let n = base.len();
        let amount = amount.min(10);
        State {
            key,
            specs: base,
            roles: vec![Role::Base; n],
            locked: (0..n).map(|i| i == 0).collect(),
            ctx,
            rng: SplitMix64::new(seed ^ DECO_SALT),
            amount,
            budget: cap(n, amount),
        }
    }

    fn roots(&self) -> Vec<u8> {
        self.specs
            .iter()
            .map(|s| s.root_pitch_class(self.key).value())
            .collect()
    }

    /// Puts `spec` into `slot` with `role` if the slot is free for it, the cap allows it and the
    /// hard rules (over root pitch classes) do not get worse. Returns whether it was applied.
    ///
    /// A locked slot is accepted only for [`Role::SubV`] over a dominant placed by an earlier
    /// technique (see [`State::subv_may_unlock`]). Replacing a chord that already counts against
    /// the cap does not count again.
    pub(crate) fn try_replace(&mut self, slot: usize, spec: ChordSpec, role: Role) -> bool {
        if slot >= self.specs.len() || self.specs[slot] == spec {
            return false;
        }
        if self.locked[slot] && !(role == Role::SubV && self.subv_may_unlock(slot)) {
            return false;
        }
        // TRITONE may change cadences; the Picardy third only ever touches the closing tonic.
        if self.ctx.protected.get(slot).copied().unwrap_or(false)
            && !matches!(role, Role::SubV | Role::Picardy)
        {
            return false;
        }
        let counted = role.harmonic() && !self.roles[slot].harmonic();
        if counted && self.budget == 0 {
            return false;
        }
        let mut roots = self.roots();
        let before = problems(&roots, self.ctx.closed);
        roots[slot] = spec.root_pitch_class(self.key).value();
        if problems(&roots, self.ctx.closed) > before {
            return false;
        }
        self.specs[slot] = spec;
        self.roles[slot] = role;
        if counted {
            self.budget -= 1;
        }
        true
    }

    /// A locked `slot` may still take a tritone substitute: it holds a secondary or borrowed
    /// dominant, is not slot 0 and is not the target of a SEC.DOM or ii-V.
    fn subv_may_unlock(&self, slot: usize) -> bool {
        let dominant = match self.roles[slot] {
            Role::SecDom { .. } => true,
            Role::Borrowed => matches!(
                self.specs[slot].body,
                ChordBody::Fixed {
                    kind: ChordKind::Dom7 | ChordKind::Dom9,
                    ..
                }
            ),
            _ => false,
        };
        slot > 0 && dominant && !self.is_target(slot)
    }

    /// `slot` is the target of a secondary dominant or of a ii-V.
    pub(crate) fn is_target(&self, slot: usize) -> bool {
        self.roles.iter().any(
            |r| matches!(r, Role::SecDom { target } | Role::PreII { target } if *target == slot),
        )
    }

    /// Protects `slot` from later techniques.
    pub(crate) fn lock(&mut self, slot: usize) {
        if let Some(l) = self.locked.get_mut(slot) {
            *l = true;
        }
    }

    /// Percent chance of a technique: `base_pct * amount / 10`, times the style multiplier.
    pub(crate) fn chance(&self, base_pct: u32, mul: u32) -> u32 {
        base_pct * u32::from(self.amount) * mul / 1000
    }

    /// True with probability `pct` percent.
    pub(crate) fn roll(&mut self, pct: u32) -> bool {
        (self.rng.below(100) as u32) < pct
    }
}

/// Decorates `base` according to `deco`. Returns `base` unchanged, without creating a RNG, when
/// no technique is on or `deco.amount == 0`.
pub(crate) fn decorate(
    key: Key,
    base: Vec<ChordSpec>,
    ctx: &DecoCtx,
    deco: &Deco,
    seed: u64,
) -> Vec<ChordSpec> {
    if !deco.any() || deco.amount == 0 || base.is_empty() {
        return base;
    }
    let mut st = State::new(key, base, ctx, deco.amount, seed);
    if deco.secdom {
        secdom::apply(&mut st);
    }
    if deco.borrow {
        borrow::apply(&mut st);
    }
    if deco.tritone {
        tritone::apply(&mut st);
    }
    if deco.pedal {
        pedal::apply(&mut st);
    }
    if deco.slash {
        slash::apply(&mut st);
    }
    st.specs
}
