//! Voice leading (pure, deterministic, no I/O).
//!
//! Input chords are taken only for their pitch classes and voice count. Each chord is re-voiced
//! by choosing, for every voice, an octave in [`MIN_NOTE`]..=[`MAX_NOTE`]:
//! - the first chord is placed as close to the centre of the range (C4) as possible;
//! - every next chord minimises the total semitone motion from the previous voicing, where
//!   voices are matched in ascending order (optimal for one-dimensional matching), and no
//!   voice jumps by more than an octave;
//! - ties are broken towards the lexicographically lowest voicing, so the result is deterministic.
//!
//! Output voicings are sorted ascending. If no candidate satisfies the octave limit (only
//! possible for unusual input such as a changing voice count), the limit is relaxed for that chord.

use crate::{progression_chords, ChordStep, Key, Note};

/// Lowest allowed MIDI note (C2).
pub const MIN_NOTE: u8 = 36;
/// Highest allowed MIDI note (C7).
pub const MAX_NOTE: u8 = 96;
/// Anchor for the first chord (C4).
const CENTER: u8 = 60;
/// Maximal jump of a single voice, in semitones.
const MAX_JUMP: u8 = 12;

/// Total semitone motion between two voicings, voices matched in ascending order.
pub fn voice_motion(from: &[Note], to: &[Note]) -> u32 {
    let mut a: Vec<u8> = from.iter().map(|n| n.midi()).collect();
    let mut b: Vec<u8> = to.iter().map(|n| n.midi()).collect();
    a.sort_unstable();
    b.sort_unstable();
    sorted_cost(&a, &b)
}

/// Sum of [`voice_motion`] over consecutive chords.
pub fn total_motion(chords: &[Vec<Note>]) -> u32 {
    chords.windows(2).map(|w| voice_motion(&w[0], &w[1])).sum()
}

/// Re-voices `chords` (pitch classes taken from each chord) with minimal voice motion.
pub fn voice_lead(chords: &[Vec<Note>]) -> Vec<Vec<Note>> {
    let mut out: Vec<Vec<Note>> = Vec::with_capacity(chords.len());
    for chord in chords {
        let pcs: Vec<u8> = chord.iter().map(|n| n.pitch_class().value()).collect();
        let voiced = match out.last().filter(|p| !p.is_empty()) {
            None => best_first(&pcs),
            Some(p) => best_next(&pcs, p),
        };
        out.push(voiced);
    }
    out
}

/// Progression -> voice-led chords (root-position chords built in `octave`, then re-voiced).
/// `None` if the root-position chords leave the MIDI range.
pub fn voiced_progression(key: Key, steps: &[ChordStep], octave: i32) -> Option<Vec<Vec<Note>>> {
    progression_chords(key, steps, octave).map(|c| voice_lead(&c))
}

fn notes_of(pc: u8) -> impl Iterator<Item = u8> {
    (MIN_NOTE..=MAX_NOTE).filter(move |m| m % 12 == pc)
}

fn to_notes(midis: Option<(u32, Vec<u8>)>) -> Vec<Note> {
    midis
        .map(|b| b.1)
        .unwrap_or_default()
        .into_iter()
        .filter_map(Note::new)
        .collect()
}

fn best_first(pcs: &[u8]) -> Vec<Note> {
    let mut best = None;
    search(pcs, &|pc| notes_of(pc).collect(), &mut |cand| {
        let cost: u32 = cand.iter().map(|&m| u32::from(m.abs_diff(CENTER))).sum();
        consider(&mut best, cost, cand);
    });
    to_notes(best)
}

fn best_next(pcs: &[u8], prev: &[Note]) -> Vec<Note> {
    let prev: Vec<u8> = prev.iter().map(|n| n.midi()).collect();
    let near = |pc: u8| -> Vec<u8> {
        notes_of(pc)
            .filter(|&m| prev.iter().any(|&p| m.abs_diff(p) <= MAX_JUMP))
            .collect()
    };
    let mut best = None;
    search(pcs, &near, &mut |cand| {
        if within_jump(cand, &prev) {
            consider(&mut best, sorted_cost(cand, &prev), cand);
        }
    });
    if best.is_none() {
        search(pcs, &|pc| notes_of(pc).collect(), &mut |cand| {
            consider(&mut best, sorted_cost(cand, &prev), cand);
        });
    }
    to_notes(best)
}

fn sorted_cost(a: &[u8], b: &[u8]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u32::from(x.abs_diff(y)))
        .sum()
}

fn within_jump(cand: &[u8], prev: &[u8]) -> bool {
    cand.iter()
        .zip(prev)
        .all(|(&a, &b)| a.abs_diff(b) <= MAX_JUMP)
}

/// Keeps the cheapest candidate; ties go to the lexicographically smaller one.
fn consider(best: &mut Option<(u32, Vec<u8>)>, cost: u32, cand: &[u8]) {
    let better = match best {
        None => true,
        Some((c, v)) => cost < *c || (cost == *c && cand < v.as_slice()),
    };
    if better {
        *best = Some((cost, cand.to_vec()));
    }
}

/// Enumerates one note per voice (from `options`), calling `visit` with the sorted candidate.
fn search(pcs: &[u8], options: &dyn Fn(u8) -> Vec<u8>, visit: &mut dyn FnMut(&[u8])) {
    let opts: Vec<Vec<u8>> = pcs.iter().map(|&pc| options(pc)).collect();
    if opts.iter().any(Vec::is_empty) {
        return;
    }
    walk(&opts, &mut Vec::with_capacity(pcs.len()), visit);
}

fn walk(opts: &[Vec<u8>], current: &mut Vec<u8>, visit: &mut dyn FnMut(&[u8])) {
    match opts.split_first() {
        None => {
            let mut sorted = current.clone();
            sorted.sort_unstable();
            visit(&sorted);
        }
        Some((first, rest)) => {
            for &m in first {
                current.push(m);
                walk(rest, current, visit);
                current.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_chord, generate_progression, ChordType, PitchClass, Scale};

    fn c_major() -> Key {
        Key::new(PitchClass::C, Scale::Major)
    }

    fn steps(degrees: &[usize], ty: ChordType) -> Vec<ChordStep> {
        degrees
            .iter()
            .map(|&degree| ChordStep {
                degree,
                chord_type: ty,
            })
            .collect()
    }

    fn sorted_pcs(chord: &[Note]) -> Vec<u8> {
        let mut v: Vec<u8> = chord.iter().map(|n| n.pitch_class().value()).collect();
        v.sort_unstable();
        v
    }

    fn assert_valid(root: &[Vec<Note>], voiced: &[Vec<Note>]) {
        assert_eq!(root.len(), voiced.len());
        for (r, v) in root.iter().zip(voiced) {
            assert_eq!(r.len(), v.len());
            assert_eq!(sorted_pcs(r), sorted_pcs(v));
            assert!(v.windows(2).all(|w| w[0] <= w[1]));
            assert!(v.iter().all(|n| (MIN_NOTE..=MAX_NOTE).contains(&n.midi())));
        }
        for w in voiced.windows(2) {
            for (a, b) in w[0].iter().zip(&w[1]) {
                assert!(a.midi().abs_diff(b.midi()) <= 12, "{w:?}");
            }
        }
    }

    #[test]
    fn one_four_five_one_in_c_major() {
        let p = steps(&[0, 3, 4, 0], ChordType::Triad);
        let root = progression_chords(c_major(), &p, 4).unwrap();
        let voiced = voiced_progression(c_major(), &p, 4).unwrap();
        assert_valid(&root, &voiced);
        assert!(total_motion(&voiced) <= total_motion(&root));
        assert!(total_motion(&voiced) < total_motion(&root));
        let first: Vec<u8> = voiced[0].iter().map(|n| n.midi()).collect();
        assert_eq!(first, [55, 60, 64]);
    }

    #[test]
    fn deterministic() {
        let p = generate_progression(c_major(), 16, ChordType::Seventh, 42);
        assert_eq!(
            voiced_progression(c_major(), &p, 3),
            voiced_progression(c_major(), &p, 3)
        );
    }

    #[test]
    fn edge_cases() {
        assert!(voice_lead(&[]).is_empty());
        let one = vec![build_chord(c_major(), 4, 2, ChordType::Triad).unwrap()];
        let v = voice_lead(&one);
        assert_valid(&one, &v);
        assert_eq!(total_motion(&v), 0);
        let mean = v[0].iter().map(|n| u32::from(n.midi())).sum::<u32>() / 3;
        assert!(mean.abs_diff(60) <= 7, "{mean}");
    }

    #[test]
    fn four_voice_chords_never_worse_than_root_position() {
        for seed in 0..50 {
            let p = generate_progression(c_major(), 8, ChordType::Seventh, seed);
            let root = progression_chords(c_major(), &p, 3).unwrap();
            let voiced = voice_lead(&root);
            assert_valid(&root, &voiced);
            assert!(voiced.iter().all(|c| c.len() == 4));
            assert!(total_motion(&voiced) <= total_motion(&root), "seed {seed}");
        }
    }

    #[test]
    fn all_keys_stay_in_range() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                let p = generate_progression(key, 32, ChordType::Seventh, 7);
                let root = progression_chords(key, &p, 3).unwrap();
                assert_valid(&root, &voice_lead(&root));
            }
        }
    }
}
