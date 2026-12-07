//! Pad voicing renderer (pure, deterministic, no I/O).
//!
//! The pool is the chord's pitch classes in every octave, restricted to `lo..=hi`. The Close window
//! is `voices` consecutive pool notes starting at the first note >= `position`; Open and Wide are
//! derived from it:
//! - `Close`: the window as is;
//! - `Open`: from 3 notes up, the second voice from the top drops an octave. The window position is
//!   kept, so the dropped voice may lie below `position` (never below `lo`). If the lowered note is
//!   already in the window (more voices than the chord has notes, plus one) or would leave the
//!   range, the window stays Close;
//! - `Wide`: the lowest note stays, all others rise an octave (notes above `hi` are dropped).
//!
//! `inversion = Some(n)` puts the n-th chord component (modulo the chord size) at the bottom of the
//! Close window. For `Open` the dropped voice may then become the lowest note.
//!
//! `chord_type = None` is Follow: [`render_pad_progression`] takes the type of every chord from its
//! `ChordStep` (the generator's choice); `Some(t)` forces `t` for all chords. [`render_pad`] has no
//! step, so for it `None` means a triad.
//!
//! [`render_pad_progression`] renders a sequence of chords. With [`Lead::Smooth`] the first chord
//! is the plain window at `position`; every next chord is chosen among the windows whose lowest
//! note lies in `position..position + 12` (same voicing and inversion rules) as the one with the
//! least [`voice_motion`] from the previous chord. A fixed `inversion` leaves exactly one such
//! window, so Smooth then equals Off.

use crate::voicing::{MAX_NOTE, MIN_NOTE};
use crate::{ChordSpec, ChordStep, ChordType, Key, Note, PitchClass};

/// Largest number of voices.
pub const MAX_VOICES: usize = 8;

/// Spacing of the voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Voicing {
    Close,
    Open,
    Wide,
}

impl Voicing {
    pub const ALL: [Voicing; 3] = [Voicing::Close, Voicing::Open, Voicing::Wide];
}

/// Voice leading between consecutive chords.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lead {
    /// Every chord is the plain window at `position`.
    Off,
    /// Picks the window with the least voice motion from the previous chord.
    Smooth,
}

/// Pad settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PadConfig {
    /// `None` (Follow): the type of each chord comes from its `ChordStep`; `Some(t)`: always `t`.
    pub chord_type: Option<ChordType>,
    /// 1..=[`MAX_VOICES`].
    pub voices: usize,
    /// Lowest note of the Close window (MIDI).
    pub position: u8,
    /// Lowest allowed note.
    pub lo: u8,
    /// Highest allowed note.
    pub hi: u8,
    pub voicing: Voicing,
    /// `None`: determined by `position`; `Some(n)`: n-th component at the bottom.
    pub inversion: Option<usize>,
    /// Used by [`render_pad_progression`] only; [`render_pad`] renders a single chord.
    pub lead: Lead,
}

impl Default for PadConfig {
    fn default() -> Self {
        PadConfig {
            chord_type: None,
            voices: 3,
            position: 48,
            lo: MIN_NOTE,
            hi: MAX_NOTE,
            voicing: Voicing::Close,
            inversion: None,
            lead: Lead::Off,
        }
    }
}

/// Chord pool restricted to the allowed range, with the chord's pitch classes.
struct Prepared {
    pool: Vec<Note>,
    pcs: Vec<PitchClass>,
}

fn prepare(key: Key, spec: &ChordSpec, config: &PadConfig) -> Option<Prepared> {
    if !(1..=MAX_VOICES).contains(&config.voices) || config.lo > config.hi {
        return None;
    }
    let pool = spec
        .pool(key)
        .into_iter()
        .filter(|n| (config.lo..=config.hi).contains(&n.midi()))
        .collect();
    let pcs = spec.pitch_classes(key);
    Some(Prepared { pool, pcs })
}

/// Renders the Pad notes of the chord on `degree` (0-based), ascending. `None` for an invalid
/// config (`voices` outside 1..=8, `lo > hi`) or when the pool has no suitable start note in range.
/// The result has `voices` notes, fewer only when the range ends first.
/// Without `config.chord_type` (Follow) the chord is a triad.
pub fn render_pad(key: Key, degree: usize, config: &PadConfig) -> Option<Vec<Note>> {
    let ty = config.chord_type.unwrap_or(ChordType::Triad);
    let prepared = prepare(key, &ChordSpec::scale(degree, ty), config)?;
    render_from(&prepared, config, config.position)
}

/// Renders a diatonic progression, see [`render_pad_chords`] (each step is a `ChordBody::Scale` spec).
pub fn render_pad_progression(
    key: Key,
    steps: &[ChordStep],
    config: &PadConfig,
) -> Option<Vec<Vec<Note>>> {
    let specs: Vec<ChordSpec> = steps.iter().map(|&s| ChordSpec::from(s)).collect();
    render_pad_chords(key, &specs, config)
}

/// Renders a progression of chord specs (pool and pitch classes from [`ChordSpec::pool`] and
/// [`ChordSpec::pitch_classes`]; the slash bass is not voiced). With `config.chord_type = Some(t)`
/// every chord is re-voiced as `t` ([`ChordSpec::with_type`]); `None` (Follow) keeps each spec.
/// `None` if any chord cannot be rendered, see [`render_pad`].
pub fn render_pad_chords(
    key: Key,
    specs: &[ChordSpec],
    config: &PadConfig,
) -> Option<Vec<Vec<Note>>> {
    let mut out: Vec<Vec<Note>> = Vec::with_capacity(specs.len());
    for spec in specs {
        let spec = config.chord_type.map_or(*spec, |t| spec.with_type(t));
        let prepared = prepare(key, &spec, config)?;
        let notes = match (config.lead, out.last()) {
            (Lead::Smooth, Some(prev)) => lead::smooth(&prepared, config, prev)?,
            _ => render_from(&prepared, config, config.position)?,
        };
        out.push(notes);
    }
    Some(out)
}

/// Renders the chord with the Close window starting at the first note >= `position`.
fn render_from(p: &Prepared, config: &PadConfig, position: u8) -> Option<Vec<Note>> {
    let k = p.pcs.len();
    let bass_pc = config.inversion.map(|n| p.pcs[n % k]);
    let start = p
        .pool
        .iter()
        .position(|n| n.midi() >= position && bass_pc.is_none_or(|pc| n.pitch_class() == pc))?;
    let end = (start + config.voices).min(p.pool.len());
    let mut idx: Vec<usize> = (start..end).collect();
    match config.voicing {
        Voicing::Close => {}
        Voicing::Open => {
            let m = idx.len();
            if m >= 3 && m - 2 < k {
                if let Some(lowered) = (start + m - 2).checked_sub(k) {
                    idx[m - 2] = lowered;
                    idx.sort_unstable();
                }
            }
        }
        Voicing::Wide => {
            let from = start + 1 + k;
            idx.truncate(1);
            idx.extend((from..from + config.voices - 1).take_while(|&i| i < p.pool.len()));
        }
    }
    Some(idx.into_iter().map(|i| p.pool[i]).collect())
}

mod lead {
    use super::*;
    use crate::voice_motion;

    /// Largest jump of a single voice that Smooth accepts when a candidate allows it.
    const MAX_JUMP: u8 = 12;

    pub(super) fn smooth(p: &Prepared, config: &PadConfig, prev: &[Note]) -> Option<Vec<Note>> {
        let mut candidates: Vec<Vec<Note>> = (0..12u8)
            .filter_map(|d| config.position.checked_add(d))
            .filter_map(|pos| render_from(p, config, pos))
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let smooth_jump = |c: &&Vec<Note>| {
            c.len() == prev.len()
                && c.iter()
                    .zip(prev)
                    .all(|(a, b)| a.midi().abs_diff(b.midi()) <= MAX_JUMP)
        };
        let pick = |iter: &mut dyn Iterator<Item = &Vec<Note>>| {
            iter.min_by_key(|c| (voice_motion(prev, c), (*c).clone()))
                .cloned()
        };
        pick(&mut candidates.iter().filter(smooth_jump)).or_else(|| pick(&mut candidates.iter()))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::{generate_progression, total_motion, voice_motion, voiced_progression, Scale};

        fn midi(chord: &[Note]) -> Vec<u8> {
            chord.iter().map(|n| n.midi()).collect()
        }

        fn config(ty: ChordType, voices: usize, voicing: Voicing, lead: Lead) -> PadConfig {
            PadConfig {
                chord_type: Some(ty),
                voices,
                voicing,
                lead,
                position: 48,
                ..PadConfig::default()
            }
        }

        /// Fed with the `voice_lead` chord as the previous one, Smooth picks exactly the next
        /// `voice_lead` chord whenever that is a Close window (its lowest note defines the band);
        /// otherwise Smooth can only be as close as `voice_lead`, never closer. Triads always are
        /// windows; for sevenths `voice_lead` sometimes prefers a shape of non-consecutive pool notes.
        #[test]
        fn smooth_step_equals_voice_lead_step() {
            let (mut same, mut total) = ([0, 0], [0, 0]);
            for scale in Scale::ALL {
                for root in [0, 2, 5, 9, 11] {
                    let key = Key::new(PitchClass::new(root), scale);
                    for (n, ty) in [ChordType::Triad, ChordType::Seventh]
                        .into_iter()
                        .enumerate()
                    {
                        for seed in 0..50 {
                            let steps = generate_progression(key, 8, ty, seed);
                            let led = voiced_progression(key, &steps, 3).unwrap();
                            for (i, w) in led.windows(2).enumerate() {
                                let band = PadConfig {
                                    position: w[1][0].midi(),
                                    ..config(ty, ty.offsets().len(), Voicing::Close, Lead::Smooth)
                                };
                                let p =
                                    prepare(key, &ChordSpec::scale(steps[i + 1].degree, ty), &band)
                                        .unwrap();
                                let got = smooth(&p, &band, &w[0]).unwrap();
                                total[n] += 1;
                                if got == w[1] {
                                    same[n] += 1;
                                } else {
                                    assert!(n == 1, "triad step differs: {w:?} {got:?}");
                                    assert!(
                                        voice_motion(&w[0], &got) >= voice_motion(&w[0], &w[1])
                                    );
                                }
                            }
                        }
                    }
                }
            }
            assert_eq!(same[0], total[0]);
            assert!(same[1] * 10 > total[1] * 9, "{same:?} of {total:?}");
        }

        /// A progression that stays in one band is reproduced whole by Smooth (the first chord is the
        /// plain window at `position`, so the band starts at the bass of the first `voice_lead` chord
        /// or lower, as long as that does not change the first window).
        #[test]
        fn smooth_reproduces_voice_lead_progressions_that_stay_in_the_band() {
            let mut matched = 0;
            for scale in Scale::ALL {
                for root in [0, 2, 5, 9, 11] {
                    let key = Key::new(PitchClass::new(root), scale);
                    for ty in [ChordType::Triad, ChordType::Seventh] {
                        for seed in 0..50 {
                            let steps = generate_progression(key, 8, ty, seed);
                            let led = voiced_progression(key, &steps, 3).unwrap();
                            let bass = led.iter().map(|c| c[0].midi());
                            let (lo, hi) = (bass.clone().min().unwrap(), bass.max().unwrap());
                            if hi - lo > 11 || lo != led[0][0].midi() {
                                continue;
                            }
                            let c = PadConfig {
                                position: lo,
                                ..config(ty, ty.offsets().len(), Voicing::Close, Lead::Smooth)
                            };
                            let got = render_pad_progression(key, &steps, &c).unwrap();
                            assert_eq!(got, led, "{key:?} {ty:?} seed {seed}");
                            matched += 1;
                        }
                    }
                }
            }
            assert!(matched > 100, "{matched}");
        }

        #[test]
        fn smooth_never_moves_more_than_off_when_voices_equal_chord_size() {
            for scale in Scale::ALL {
                for root in [0, 2, 5, 9] {
                    let key = Key::new(PitchClass::new(root), scale);
                    for ty in ChordType::ALL {
                        for voicing in Voicing::ALL {
                            for seed in 0..50 {
                                let steps = generate_progression(key, 8, ty, seed);
                                let motion = |lead| {
                                    let c = config(ty, ty.offsets().len(), voicing, lead);
                                    total_motion(&render_pad_progression(key, &steps, &c).unwrap())
                                };
                                let (off, smooth) = (motion(Lead::Off), motion(Lead::Smooth));
                                assert!(
                                    smooth <= off,
                                    "{scale:?} {ty:?} {voicing:?} seed {seed}: {smooth} > {off}"
                                );
                            }
                        }
                    }
                }
            }
        }

        /// Smooth is greedy: for any voice count each chord is at least as close to its predecessor
        /// as the plain window would be (whenever that window does not jump over an octave).
        #[test]
        fn smooth_step_is_never_worse_than_the_plain_window() {
            let key = Key::new(PitchClass::new(2), Scale::Dorian);
            for ty in ChordType::ALL {
                for voices in 1..=MAX_VOICES {
                    for voicing in Voicing::ALL {
                        for seed in 0..20 {
                            let steps = generate_progression(key, 8, ty, seed);
                            let c = config(ty, voices, voicing, Lead::Smooth);
                            let chords = render_pad_progression(key, &steps, &c).unwrap();
                            for (w, step) in chords.windows(2).zip(&steps[1..]) {
                                let plain = render_pad(key, step.degree, &c).unwrap();
                                let ok = plain.len() == w[0].len()
                                    && plain
                                        .iter()
                                        .zip(&w[0])
                                        .all(|(a, b)| a.midi().abs_diff(b.midi()) <= 12);
                                if ok {
                                    assert!(
                                        voice_motion(&w[0], &w[1]) <= voice_motion(&w[0], &plain)
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        #[test]
        fn close_voices_never_jump_more_than_an_octave() {
            for scale in Scale::ALL {
                let key = Key::new(PitchClass::C, scale);
                for ty in ChordType::ALL {
                    for seed in 0..50 {
                        let steps = generate_progression(key, 8, ty, seed);
                        let c = config(ty, ty.offsets().len(), Voicing::Close, Lead::Smooth);
                        let chords = render_pad_progression(key, &steps, &c).unwrap();
                        for w in chords.windows(2) {
                            for (a, b) in w[0].iter().zip(&w[1]) {
                                assert!(a.midi().abs_diff(b.midi()) <= 12, "{w:?}");
                            }
                        }
                    }
                }
            }
        }

        #[test]
        fn smooth_is_deterministic_and_keeps_chord_properties() {
            let key = Key::new(PitchClass::new(7), Scale::Mixolydian);
            let steps = generate_progression(key, 16, ChordType::Ninth, 3);
            let c = config(ChordType::Ninth, 5, Voicing::Open, Lead::Smooth);
            let a = render_pad_progression(key, &steps, &c).unwrap();
            assert_eq!(a, render_pad_progression(key, &steps, &c).unwrap());
            assert_eq!(a.len(), 16);
            for chord in &a {
                assert!(chord.windows(2).all(|w| w[0] < w[1]));
                assert!(chord.iter().all(|n| key.contains(n.pitch_class())));
                assert!((c.lo..=c.hi).contains(&chord[0].midi()));
            }
        }

        #[test]
        fn first_chord_is_the_plain_window_and_fixed_inversion_disables_smoothing() {
            let key = Key::new(PitchClass::C, Scale::Major);
            let steps = generate_progression(key, 6, ChordType::Triad, 1);
            let smooth = config(ChordType::Triad, 3, Voicing::Close, Lead::Smooth);
            let off = PadConfig {
                lead: Lead::Off,
                ..smooth
            };
            let s = render_pad_progression(key, &steps, &smooth).unwrap();
            let o = render_pad_progression(key, &steps, &off).unwrap();
            assert_eq!(s[0], o[0]);
            let fixed = PadConfig {
                inversion: Some(1),
                ..smooth
            };
            let fixed_off = PadConfig {
                lead: Lead::Off,
                ..fixed
            };
            assert_eq!(
                render_pad_progression(key, &steps, &fixed),
                render_pad_progression(key, &steps, &fixed_off)
            );
            assert!(render_pad_progression(key, &[], &smooth)
                .unwrap()
                .is_empty());
            assert_eq!(midi(&o[0]), [48, 52, 55]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chord_pitch_classes, chord_pool, generate_progression, ChordKind, Scale};

    fn f_major() -> Key {
        Key::new(PitchClass::new(5), Scale::Major)
    }

    fn midi(notes: &[Note]) -> Vec<u8> {
        notes.iter().map(|n| n.midi()).collect()
    }

    fn cfg(voices: usize, position: u8, voicing: Voicing) -> PadConfig {
        PadConfig {
            voices,
            position,
            voicing,
            ..PadConfig::default()
        }
    }

    #[test]
    fn examples_in_f_major() {
        let a = render_pad(f_major(), 0, &cfg(5, 41, Voicing::Close)).unwrap();
        assert_eq!(midi(&a), [41, 45, 48, 53, 57]);
        let b = render_pad(f_major(), 0, &cfg(3, 48, Voicing::Close)).unwrap();
        assert_eq!(midi(&b), [48, 53, 57]);
    }

    #[test]
    fn invalid_config_and_missing_room_give_none() {
        let k = f_major();
        assert_eq!(render_pad(k, 0, &cfg(0, 48, Voicing::Close)), None);
        assert_eq!(render_pad(k, 0, &cfg(9, 48, Voicing::Close)), None);
        let reversed = PadConfig {
            lo: 70,
            hi: 60,
            ..PadConfig::default()
        };
        assert_eq!(render_pad(k, 0, &reversed), None);
        assert_eq!(render_pad(k, 0, &cfg(3, 120, Voicing::Close)), None);
    }

    #[test]
    fn range_ends_truncate_instead_of_wrapping() {
        let c = cfg(8, 80, Voicing::Close);
        let notes = render_pad(f_major(), 0, &c).unwrap();
        assert_eq!(midi(&notes), [81, 84, 89, 93, 96]);
        let low = cfg(3, 0, Voicing::Close);
        assert_eq!(midi(&render_pad(f_major(), 0, &low).unwrap()), [36, 41, 45]);
    }

    #[test]
    fn inversion_puts_nth_component_in_the_bass() {
        for ty in ChordType::ALL {
            let pcs = chord_pitch_classes(f_major(), 0, ty);
            for n in 0..pcs.len() {
                for voicing in [Voicing::Close, Voicing::Wide] {
                    let c = PadConfig {
                        chord_type: Some(ty),
                        inversion: Some(n),
                        ..cfg(pcs.len(), 41, voicing)
                    };
                    let notes = render_pad(f_major(), 0, &c).unwrap();
                    assert_eq!(notes[0].pitch_class(), pcs[n], "{ty:?} inv {n} {voicing:?}");
                    assert!(notes[0].midi() >= 41);
                }
            }
        }
        let c = PadConfig {
            inversion: Some(1),
            ..cfg(3, 41, Voicing::Close)
        };
        assert_eq!(midi(&render_pad(f_major(), 0, &c).unwrap()), [45, 48, 53]);
        let wrapped = PadConfig {
            inversion: Some(4),
            ..c
        };
        assert_eq!(
            render_pad(f_major(), 0, &wrapped),
            render_pad(f_major(), 0, &c)
        );
    }

    #[test]
    fn open_drops_second_voice_from_top_by_an_octave() {
        for ty in ChordType::ALL {
            let k = ty.offsets().len();
            for voices in 3..=k + 1 {
                let close = PadConfig {
                    chord_type: Some(ty),
                    ..cfg(voices, 55, Voicing::Close)
                };
                let open = PadConfig {
                    voicing: Voicing::Open,
                    ..close
                };
                let mut expected = midi(&render_pad(f_major(), 0, &close).unwrap());
                expected[voices - 2] -= 12;
                expected.sort_unstable();
                let got = midi(&render_pad(f_major(), 0, &open).unwrap());
                assert_eq!(got, expected, "{ty:?} voices {voices}");
            }
        }
        let open = cfg(3, 48, Voicing::Open);
        assert_eq!(
            midi(&render_pad(f_major(), 0, &open).unwrap()),
            [41, 48, 57]
        );
    }

    #[test]
    fn open_stays_close_when_lowered_note_is_not_free() {
        let at_lo = PadConfig {
            lo: 41,
            ..cfg(3, 41, Voicing::Open)
        };
        assert_eq!(
            midi(&render_pad(f_major(), 0, &at_lo).unwrap()),
            [41, 45, 48]
        );
        let many = cfg(8, 41, Voicing::Open);
        let close = cfg(8, 41, Voicing::Close);
        assert_eq!(
            render_pad(f_major(), 0, &many),
            render_pad(f_major(), 0, &close)
        );
        let two = cfg(2, 41, Voicing::Open);
        assert_eq!(midi(&render_pad(f_major(), 0, &two).unwrap()), [41, 45]);
    }

    #[test]
    fn wide_raises_everything_above_the_bass() {
        let w = cfg(3, 41, Voicing::Wide);
        assert_eq!(midi(&render_pad(f_major(), 0, &w).unwrap()), [41, 57, 60]);
        let one = cfg(1, 41, Voicing::Wide);
        assert_eq!(midi(&render_pad(f_major(), 0, &one).unwrap()), [41]);
    }

    #[test]
    fn properties_hold_for_every_scale_key_type_voicing_and_voice_count() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for ty in ChordType::ALL {
                        let pcs = chord_pitch_classes(key, degree, ty);
                        let pool = chord_pool(key, degree, ty);
                        for voicing in Voicing::ALL {
                            for voices in 1..=MAX_VOICES {
                                for position in [30, 55, 80] {
                                    for inversion in [None, Some(1)] {
                                        let c = PadConfig {
                                            chord_type: Some(ty),
                                            voices,
                                            position,
                                            voicing,
                                            inversion,
                                            ..PadConfig::default()
                                        };
                                        let got = render_pad(key, degree, &c);
                                        check(key, &pcs, &pool, &c, got);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn check(key: Key, pcs: &[PitchClass], pool: &[Note], c: &PadConfig, got: Option<Vec<Note>>) {
        let bass = c.inversion.map(|n| pcs[n % pcs.len()]);
        let has_start = pool.iter().any(|n| {
            (c.lo..=c.hi).contains(&n.midi())
                && n.midi() >= c.position
                && bass.is_none_or(|pc| n.pitch_class() == pc)
        });
        let Some(notes) = got else {
            assert!(!has_start, "{c:?}");
            return;
        };
        assert!(has_start, "{c:?}");
        assert!(!notes.is_empty() && notes.len() <= c.voices, "{c:?}");
        assert!(notes.windows(2).all(|w| w[0] < w[1]), "{c:?} {notes:?}");
        assert!(
            notes.iter().all(|n| key.contains(n.pitch_class())
                && pcs.contains(&n.pitch_class())
                && (c.lo..=c.hi).contains(&n.midi())),
            "{c:?} {notes:?}"
        );
        if notes.len() < c.voices {
            let top = notes.last().unwrap().midi();
            let above = pool
                .iter()
                .filter(|n| n.midi() > top && n.midi() <= c.hi)
                .count();
            if c.voicing == Voicing::Wide && notes.len() == 1 {
                assert!(above <= pcs.len(), "{c:?} {notes:?}");
            } else {
                assert_eq!(above, 0, "{c:?} {notes:?}");
            }
        }
    }

    #[test]
    fn deterministic() {
        let c = cfg(5, 47, Voicing::Open);
        assert_eq!(render_pad(f_major(), 3, &c), render_pad(f_major(), 3, &c));
    }

    fn mixed_steps() -> Vec<ChordStep> {
        let types = ChordType::ALL;
        (0..12)
            .map(|i| ChordStep {
                degree: i % 7,
                chord_type: types[i % types.len()],
            })
            .collect()
    }

    #[test]
    fn follow_takes_each_chord_type_from_its_step() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                let steps = mixed_steps();
                for lead in [Lead::Off, Lead::Smooth] {
                    let follow = PadConfig {
                        lead,
                        voices: 4,
                        ..PadConfig::default()
                    };
                    assert_eq!(follow.chord_type, None);
                    let got = render_pad_progression(key, &steps, &follow).unwrap();
                    for (step, notes) in steps.iter().zip(&got) {
                        let pcs = chord_pitch_classes(key, step.degree, step.chord_type);
                        assert!(
                            notes.iter().all(|n| pcs.contains(&n.pitch_class())),
                            "{key:?} {step:?} {notes:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn follow_equals_a_fixed_type_when_all_steps_have_it() {
        for scale in Scale::ALL {
            let key = Key::new(PitchClass::new(2), scale);
            for ty in ChordType::ALL {
                for seed in 0..10 {
                    let steps = generate_progression(key, 8, ty, seed);
                    for lead in [Lead::Off, Lead::Smooth] {
                        let base = PadConfig {
                            lead,
                            voices: 4,
                            ..PadConfig::default()
                        };
                        let fixed = PadConfig {
                            chord_type: Some(ty),
                            ..base
                        };
                        assert_eq!(
                            render_pad_progression(key, &steps, &base),
                            render_pad_progression(key, &steps, &fixed),
                            "{scale:?} {ty:?} {seed} {lead:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn some_overrides_the_step_types() {
        let key = f_major();
        let steps = mixed_steps();
        let forced = PadConfig {
            chord_type: Some(ChordType::Sus4),
            ..PadConfig::default()
        };
        let as_triads: Vec<ChordStep> = steps
            .iter()
            .map(|s| ChordStep {
                chord_type: ChordType::Sus4,
                ..*s
            })
            .collect();
        assert_eq!(
            render_pad_progression(key, &steps, &forced),
            render_pad_progression(key, &as_triads, &PadConfig::default())
        );
    }

    #[test]
    fn single_chord_follow_is_a_triad() {
        let key = f_major();
        let follow = cfg(4, 48, Voicing::Close);
        let triad = PadConfig {
            chord_type: Some(ChordType::Triad),
            ..follow
        };
        assert_eq!(render_pad(key, 4, &follow), render_pad(key, 4, &triad));
    }

    #[test]
    fn scale_specs_prepare_exactly_like_chord_pool() {
        let c = PadConfig {
            lo: 30,
            hi: 100,
            ..PadConfig::default()
        };
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for ty in ChordType::ALL {
                        let p = prepare(key, &ChordSpec::scale(degree, ty), &c).unwrap();
                        let pool: Vec<Note> = chord_pool(key, degree, ty)
                            .into_iter()
                            .filter(|n| (c.lo..=c.hi).contains(&n.midi()))
                            .collect();
                        assert_eq!(p.pool, pool);
                        assert_eq!(p.pcs, chord_pitch_classes(key, degree, ty));
                    }
                }
            }
        }
    }

    #[test]
    fn forced_type_on_specs_matches_forced_type_on_steps() {
        let key = f_major();
        let steps = mixed_steps();
        let specs: Vec<ChordSpec> = steps.iter().map(|&s| ChordSpec::from(s)).collect();
        for ty in [None, Some(ChordType::Seventh), Some(ChordType::Sus2)] {
            for lead in [Lead::Off, Lead::Smooth] {
                let c = PadConfig {
                    chord_type: ty,
                    voices: 4,
                    lead,
                    ..PadConfig::default()
                };
                assert_eq!(
                    render_pad_chords(key, &specs, &c),
                    render_pad_progression(key, &steps, &c)
                );
            }
        }
    }

    fn c_a7_dm_g() -> Vec<ChordSpec> {
        vec![
            ChordSpec::scale(0, ChordType::Triad),
            ChordSpec::fixed(9, ChordKind::Dom7),
            ChordSpec::scale(1, ChordType::Triad),
            ChordSpec::scale(4, ChordType::Triad),
        ]
    }

    #[test]
    fn fixed_secondary_dominant_has_its_chromatic_third() {
        let key = Key::new(PitchClass::C, Scale::Major);
        for lead in [Lead::Off, Lead::Smooth] {
            let c = PadConfig {
                voices: 4,
                lead,
                ..PadConfig::default()
            };
            let chords = render_pad_chords(key, &c_a7_dm_g(), &c).unwrap();
            let pcs: Vec<u8> = chords[1].iter().map(|n| n.pitch_class().value()).collect();
            assert!(pcs.contains(&1), "{pcs:?}");
            assert!(pcs.iter().all(|pc| [9, 1, 4, 7].contains(pc)));
        }
        let forced = PadConfig {
            chord_type: Some(ChordType::Triad),
            ..PadConfig::default()
        };
        let chords = render_pad_chords(key, &c_a7_dm_g(), &forced).unwrap();
        let mut pcs: Vec<u8> = chords[1].iter().map(|n| n.pitch_class().value()).collect();
        pcs.sort_unstable();
        assert_eq!(pcs, [1, 4, 9]);
    }

    #[test]
    fn smooth_voice_leading_through_fixed_chords_stays_within_an_octave() {
        let kinds = [
            ChordKind::Dom7,
            ChordKind::Maj7,
            ChordKind::Dim7,
            ChordKind::Min7,
        ];
        for root in 0..12u8 {
            for kind in kinds {
                let key = Key::new(PitchClass::C, Scale::Major);
                let specs = [
                    ChordSpec::scale(0, ChordType::Seventh),
                    ChordSpec::fixed(root, kind),
                    ChordSpec::scale(4, ChordType::Seventh),
                    ChordSpec::fixed(root, kind).with_bass(0),
                ];
                let c = PadConfig {
                    voices: 4,
                    lead: Lead::Smooth,
                    ..PadConfig::default()
                };
                let chords = render_pad_chords(key, &specs, &c).unwrap();
                for w in chords.windows(2) {
                    assert_eq!(w[0].len(), w[1].len());
                    for (a, b) in w[0].iter().zip(&w[1]) {
                        assert!(a.midi().abs_diff(b.midi()) <= 12, "{w:?}");
                    }
                }
            }
        }
    }
}
