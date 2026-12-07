//! Form: phrases (A, A', B, A''), cadence pins, copying of A into its repeats.

use super::funcs::{idx, tension_target};
use super::phrase::{degree_of, Gen, Pin, Slot};
use super::profile::Weights;
use super::Ending;
use crate::{ChordSpec, Func};

pub(super) struct Built {
    pub specs: Vec<ChordSpec>,
    pub protected: Vec<bool>,
    /// The progression ends on the tonic, so the join of the loop repeats it (allowed).
    pub closed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    A,
    /// Repeat of the first phrase with a substituted chord and its own cadence.
    Copy,
    /// Contrast: starts on a subdominant, higher tension.
    B,
}

/// A A' B A'' A' B ...
fn role_of(i: usize) -> Role {
    match i {
        0 => Role::A,
        _ if i % 4 == 2 => Role::B,
        _ => Role::Copy,
    }
}

/// Lengths of the phrases: `phrase` bars each, a short remainder (< 3) joins the previous one.
fn layout(bars: usize, phrase: usize) -> Vec<usize> {
    if bars <= phrase {
        return vec![bars];
    }
    let mut lens = vec![phrase; bars / phrase];
    match bars % phrase {
        0 => {}
        r if r >= 3 => lens.push(r),
        r => *lens.last_mut().expect("bars > phrase") += r,
    }
    lens
}

fn weights_of(f: impl Fn(usize) -> u32) -> Weights {
    std::array::from_fn(f)
}

/// Lowers every non-dominant chord's share in cadence sets for styles that avoid dominants.
fn damp(g: &Gen, mut w: Weights) -> Weights {
    for (d, slot) in w.iter_mut().enumerate() {
        if g.func(d) != Func::Dominant {
            *slot *= g.st.d_damp;
        }
    }
    w
}

fn start_set(g: &Gen, role: Role) -> Weights {
    if role == Role::B {
        weights_of(|d| {
            if g.func(d) == Func::Subdominant {
                g.prof.weight[d]
            } else {
                0
            }
        })
    } else {
        g.prof.start
    }
}

fn half_set(g: &Gen) -> Weights {
    damp(
        g,
        weights_of(|d| {
            if g.st.half_funcs[idx(g.func(d))] {
                g.prof.half[d]
            } else {
                0
            }
        }),
    )
}

/// Chords that may end a looping progression: subdominants and dominants leading back to I.
fn loop_set(g: &Gen) -> Weights {
    damp(
        g,
        weights_of(|d| match g.func(d) {
            Func::Tonic => 0,
            Func::Subdominant => g.prof.weight[d],
            Func::Dominant => g.prof.weight[d],
        }),
    )
}

fn ending_pins(g: &Gen, ending: Ending, len: usize) -> Vec<Pin> {
    let pin = |slot, weights| Pin {
        slot,
        weights,
        protect: true,
    };
    let tonic = [1, 0, 0, 0, 0, 0, 0];
    match (ending, len) {
        (_, 0 | 1) => vec![],
        (Ending::Loop, _) => vec![pin(len - 1, loop_set(g))],
        (Ending::Half, _) => vec![pin(len - 1, half_set(g))],
        (Ending::Authentic, _) => vec![pin(len - 1, tonic), pin(len - 2, g.prof.authentic)],
        (Ending::Plagal, _) => vec![pin(len - 1, tonic), pin(len - 2, g.prof.plagal)],
    }
}

/// Replaces `count` inner chords of a copied phrase with another chord of the same function.
fn substitute(g: &mut Gen, slots: &mut [Slot], fixed: usize, count: usize, bias: u8) {
    if fixed < 2 {
        return;
    }
    for _ in 0..count {
        let j = 1 + g.rng.below(fixed - 1);
        let Some(cur) = slots[j].degree() else {
            continue;
        };
        let prev = slots[j - 1].degree();
        let next = if j + 1 < fixed {
            slots[j + 1].degree()
        } else {
            None
        };
        let target = tension_target(j, slots.len(), g.tension, bias);
        if let Some(alt) = g.pick_degree(g.func(cur), target, &[Some(cur), prev, next]) {
            slots[j] = Slot::Degree(alt);
        }
    }
}

/// Target tension of every slot, as the phrases of [`build`] use it (no randomness).
pub(super) fn tension_curve(bars: usize, phrase_bars: u8, tension: u8) -> Vec<u8> {
    if bars == 0 {
        return Vec::new();
    }
    layout(bars, usize::from(phrase_bars.clamp(2, 8)))
        .iter()
        .enumerate()
        .flat_map(|(i, &len)| {
            let bias = u8::from(role_of(i) == Role::B);
            (0..len).map(move |j| tension_target(j, len, tension, bias))
        })
        .collect()
}

pub(super) fn build(g: &mut Gen, bars: usize, phrase_bars: u8, ending: Ending) -> Built {
    let lens = layout(bars, usize::from(phrase_bars.clamp(2, 8)));
    let n = lens.len();
    let last_len = lens[n - 1];
    let ending = match ending {
        Ending::Authentic | Ending::Plagal if n == 1 && last_len < 3 => Ending::Loop,
        e => e,
    };
    let closed = matches!(ending, Ending::Authentic | Ending::Plagal) && last_len >= 2;
    let half_between = bars >= 8;

    let mut specs: Vec<ChordSpec> = Vec::with_capacity(bars);
    let mut protected: Vec<bool> = Vec::with_capacity(bars);
    let mut first: Vec<ChordSpec> = Vec::new();

    for (i, &len) in lens.iter().enumerate() {
        let is_last = i == n - 1;
        let role = role_of(i);
        let mut pins = Vec::new();
        if i == 0 {
            pins.push(Pin {
                slot: 0,
                weights: start_set(g, Role::A),
                protect: true,
            });
        }
        let mut end_pins = Vec::new();
        if is_last {
            end_pins = ending_pins(g, ending, len);
        } else if half_between && role == Role::Copy && role_of(i + 1) == Role::B && len >= 3 {
            // A' answers A with a full close, so the contrasting B starts from a settled tonic.
            end_pins = ending_pins(g, Ending::Authentic, len);
        } else if half_between && !(closed && i + 1 == n - 1 && lens[n - 1] <= 2) {
            end_pins.push(Pin {
                slot: len - 1,
                weights: half_set(g),
                protect: true,
            });
        }
        let cadence = end_pins.len();
        pins.extend(end_pins);
        if i > 0 {
            pins.push(Pin {
                slot: 0,
                weights: start_set(g, role),
                protect: false,
            });
        }
        let bias = u8::from(role == Role::B);
        let (phrase, flags) = if role == Role::Copy && len == lens[0] {
            let fixed = len.saturating_sub(cadence);
            let mut slots: Vec<Slot> = (0..len)
                .map(|j| {
                    if j < fixed {
                        Slot::Fixed(first[j])
                    } else {
                        Slot::Free
                    }
                })
                .collect();
            substitute(g, &mut slots, fixed, if len >= 6 { 2 } else { 1 }, bias);
            g.build_phrase(slots, &pins, None, bias)
        } else {
            let vamp = if role != Role::B && g.rng.below(100) < g.st.vamp_chance {
                let vamps = g.prof.vamps;
                Some(vamps[g.rng.below(vamps.len())])
            } else {
                None
            };
            g.build_phrase(vec![Slot::Free; len], &pins, vamp, bias)
        };
        if i == 0 {
            first.clone_from(&phrase);
        }
        debug_assert!(phrase.iter().all(|s| degree_of(s) < 7));
        specs.extend(phrase);
        protected.extend(flags);
    }
    Built {
        specs,
        protected,
        closed,
    }
}
