//! One phrase: pinned cadence chords, function chain for the rest, then chord types.

use super::funcs::{next_func, tension_target, FUNCS};
use super::profile::{eligible, ModeProfile, Weights};
use super::style::StyleTable;
use crate::rng::SplitMix64;
use crate::{ChordBody, ChordSpec, ChordType, Func};

pub(super) struct Gen {
    pub prof: &'static ModeProfile,
    pub st: &'static StyleTable,
    pub complexity: u8,
    pub tension: u8,
    pub rng: SplitMix64,
}

/// A chord slot while a phrase is being built.
#[derive(Clone, Copy)]
pub(super) enum Slot {
    Free,
    /// Degree is decided, the chord type still is not.
    Degree(usize),
    /// Finished chord (copied from an earlier phrase).
    Fixed(ChordSpec),
}

/// Forces slot `slot` to a degree drawn from `weights`. A protected slot is never changed by repair.
pub(super) struct Pin {
    pub slot: usize,
    pub weights: Weights,
    pub protect: bool,
}

pub(super) fn degree_of(spec: &ChordSpec) -> usize {
    match spec.body {
        ChordBody::Scale { degree, .. } => degree,
        ChordBody::Fixed { .. } => unreachable!("G1 builds diatonic chords only"),
    }
}

impl Slot {
    pub(super) fn degree(&self) -> Option<usize> {
        match self {
            Slot::Free => None,
            Slot::Degree(d) => Some(*d),
            Slot::Fixed(spec) => Some(degree_of(spec)),
        }
    }
}

impl Gen {
    pub(super) fn func(&self, degree: usize) -> Func {
        self.prof.funcs[degree]
    }

    /// Draws a degree of function `f` whose tension is close to `target`, avoiding `exclude`.
    pub(super) fn pick_degree(
        &mut self,
        f: Func,
        target: u8,
        exclude: &[Option<usize>],
    ) -> Option<usize> {
        let mut w = [0u32; 7];
        for (d, slot) in w.iter_mut().enumerate() {
            if self.prof.funcs[d] != f || exclude.contains(&Some(d)) {
                continue;
            }
            let diff = target.abs_diff(self.prof.tension[d]).min(4);
            let boost = if self.prof.characteristic[d] {
                self.st.char_boost
            } else {
                1
            };
            *slot = self.prof.weight[d] * [8, 6, 4, 3, 2][usize::from(diff)] * boost;
        }
        (w.iter().any(|&x| x > 0)).then(|| self.rng.weighted(&w))
    }

    /// Chord type of a diatonic chord: a triad, or with probability `complexity * 10` %
    /// an extension that suits the function and the scale.
    fn pick_type(&mut self, degree: usize) -> ChordType {
        if self.rng.below(100) >= usize::from(self.complexity) * 10 {
            return ChordType::Triad;
        }
        let sus = 1 + u32::from(self.tension) / 3;
        let f = self.func(degree);
        let candidates: [(ChordType, u32); 5] = match f {
            Func::Tonic => [
                (ChordType::Seventh, 5),
                (ChordType::Ninth, 2),
                (ChordType::Sixth, 2),
                (ChordType::Sus2, sus),
                (ChordType::Sus4, 0),
            ],
            Func::Subdominant => [
                (ChordType::Seventh, 5),
                (ChordType::Ninth, 2),
                (ChordType::Sixth, 2),
                (ChordType::Sus2, sus),
                (ChordType::Sus4, sus),
            ],
            Func::Dominant => [
                (ChordType::Seventh, 6),
                (ChordType::Ninth, 2),
                (ChordType::Sixth, 0),
                (ChordType::Sus2, 0),
                (ChordType::Sus4, sus),
            ],
        };
        let w: Vec<u32> = candidates
            .iter()
            .map(|&(ty, w)| {
                if eligible(self.prof.scale, degree, ty) {
                    w
                } else {
                    0
                }
            })
            .collect();
        candidates[self.rng.weighted(&w)].0
    }

    /// Builds one phrase from `slots`. Returns the chords and which slots repair must not touch.
    pub(super) fn build_phrase(
        &mut self,
        mut slots: Vec<Slot>,
        pins: &[Pin],
        vamp: Option<&[usize]>,
        bias: u8,
    ) -> (Vec<ChordSpec>, Vec<bool>) {
        let len = slots.len();
        let mut protected = vec![false; len];
        for pin in pins {
            if pin.slot < len
                && matches!(slots[pin.slot], Slot::Free)
                && pin.weights.iter().any(|&w| w > 0)
            {
                // Neighbouring pins must differ, as repair does not touch protected chords.
                let mut w = pin.weights;
                let prev = pin.slot.checked_sub(1).and_then(|j| slots[j].degree());
                let next = slots.get(pin.slot + 1).and_then(Slot::degree);
                for d in [prev, next].into_iter().flatten() {
                    w[d] = 0;
                }
                if w.iter().all(|&x| x == 0) {
                    w = pin.weights;
                }
                slots[pin.slot] = Slot::Degree(self.rng.weighted(&w));
                protected[pin.slot] = pin.protect;
            }
        }
        if let Some(vamp) = vamp {
            for (i, slot) in slots.iter_mut().enumerate() {
                if matches!(slot, Slot::Free) {
                    *slot = Slot::Degree(vamp[i % vamp.len()]);
                }
            }
        }
        for i in 0..len {
            if !matches!(slots[i], Slot::Free) {
                continue;
            }
            let prev = i.checked_sub(1).and_then(|j| slots[j].degree());
            let next = slots.get(i + 1).and_then(Slot::degree);
            let target = tension_target(i, len, self.tension, bias);
            let from = prev.map_or(Func::Dominant, |d| self.func(d));
            let ahead = next.map(|d| self.func(d));
            let first = next_func(&mut self.rng, self.st, from, ahead, self.tension);
            let degree = std::iter::once(first)
                .chain(FUNCS.into_iter().filter(|&f| f != first))
                .find_map(|f| self.pick_degree(f, target, &[prev, next]))
                .unwrap_or_else(|| self.any_degree(&[prev, next]));
            slots[i] = Slot::Degree(degree);
        }
        let specs = slots
            .iter()
            .map(|slot| match *slot {
                Slot::Fixed(spec) => spec,
                Slot::Degree(d) => ChordSpec::scale(d, self.pick_type(d)),
                Slot::Free => unreachable!("all slots are filled"),
            })
            .collect();
        (specs, protected)
    }

    /// Last resort: any degree of the dictionary, preferring ones outside `exclude`.
    pub(super) fn any_degree(&mut self, exclude: &[Option<usize>]) -> usize {
        let mut w = self.prof.weight;
        for (d, slot) in w.iter_mut().enumerate() {
            if exclude.contains(&Some(d)) {
                *slot = 0;
            }
        }
        if w.iter().all(|&x| x == 0) {
            w = self.prof.weight;
        }
        self.rng.weighted(&w)
    }
}
