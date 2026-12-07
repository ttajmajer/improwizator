//! Parts of the engine: which notes a part plays (`core` renders
//! them), how it is timed ([`Rhythm`] from the grid) and where it is sent ([`Route`]).
//!
//! The set of parts is closed ([`PartId`]); the engine knows only MIDI numbers once a
//! [`PartSpec`] has been rendered against the shared [`Progression`].

use std::hash::{Hash, Hasher};

use impro_core::{
    render_arp, render_bass_chord, render_pad_chords, ArpConfig, BassConfig, ChordBody, ChordSpec,
    ChordStep, Key, Note, PadConfig, RND_DIRECTIONS,
};

use crate::grid::{Accent, Rate, Rhythm};
use crate::routes::{Route, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

/// A part of the arrangement (closed set; a Motif part may join later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartId {
    Pad,
    Bass,
    Arp,
}

impl PartId {
    pub const ALL: [PartId; 3] = [PartId::Pad, PartId::Bass, PartId::Arp];
}

/// Bars per chord of the shared progression: the chord of bar `n` is `steps[(n / bars) % len]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum ChordBars {
    #[default]
    One,
    Two,
    Four,
}

impl ChordBars {
    pub const fn bars(self) -> u64 {
        match self {
            ChordBars::One => 1,
            ChordBars::Two => 2,
            ChordBars::Four => 4,
        }
    }

    pub const fn from_bars(bars: u32) -> Option<Self> {
        match bars {
            1 => Some(ChordBars::One),
            2 => Some(ChordBars::Two),
            4 => Some(ChordBars::Four),
            _ => None,
        }
    }
}

/// The chord progression all parts share: the key and one step (degree + chord type) per chord.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progression {
    pub key: Key,
    pub steps: Vec<ChordSpec>,
}

impl Progression {
    /// Progression of diatonic chords only (each step becomes a `ChordBody::Scale` spec).
    pub fn diatonic(key: Key, steps: Vec<ChordStep>) -> Self {
        Progression {
            key,
            steps: steps.into_iter().map(ChordSpec::from).collect(),
        }
    }

    /// The diatonic steps, or `None` when any chord leaves the scale (`ChordBody::Fixed`).
    pub fn scale_steps(&self) -> Option<Vec<ChordStep>> {
        self.steps
            .iter()
            .map(|spec| match spec.body {
                ChordBody::Scale { degree, ty } => Some(ChordStep {
                    degree,
                    chord_type: ty,
                }),
                ChordBody::Fixed { .. } => None,
            })
            .collect()
    }
}

/// Note selection of a part: the `core` configuration it is rendered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartNotes {
    /// `render_pad_chords`; the chord type comes from the config (`ChordSpec::with_type`) or
    /// (`None`) from each step, voice leading included.
    Pad(PadConfig),
    /// `render_bass_chord` per step (slash bass included).
    Bass(BassConfig),
    /// `render_arp` per step: one cycle of notes (pitch classes of the chord, or of the chord
    /// re-voiced as the forced `chord_type`). Needs a stepped rhythm (no [`Rhythm::Hold`]).
    Arp(ArpConfig),
}

impl PartNotes {
    pub const fn part(&self) -> PartId {
        match self {
            PartNotes::Pad(_) => PartId::Pad,
            PartNotes::Bass(_) => PartId::Bass,
            PartNotes::Arp(_) => PartId::Arp,
        }
    }
}

/// Everything the engine needs to play one part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartSpec {
    /// Must agree with `notes` (`Pad` with [`PartNotes::Pad`], `Bass` with [`PartNotes::Bass`],
    /// `Arp` with [`PartNotes::Arp`]).
    pub id: PartId,
    pub notes: PartNotes,
    pub rhythm: Rhythm,
    pub route: Route,
    pub muted: bool,
    /// Clamped to 1..=127 (velocity 0 would be a NOTE OFF on the wire).
    pub velocity: u8,
}

impl PartSpec {
    /// Pad on [`PAD_ROUTE`], one chord per bar (the MVP behaviour), velocity 100.
    pub fn pad(config: PadConfig) -> Self {
        Self {
            id: PartId::Pad,
            notes: PartNotes::Pad(config),
            rhythm: Rhythm::default(),
            route: PAD_ROUTE,
            muted: false,
            velocity: 100,
        }
    }

    /// Bass on [`BASS_ROUTE`] as a drone ([`Rhythm::Hold`]), velocity 100.
    pub fn bass(config: BassConfig) -> Self {
        Self {
            id: PartId::Bass,
            notes: PartNotes::Bass(config),
            rhythm: Rhythm::Hold,
            route: BASS_ROUTE,
            muted: false,
            velocity: 100,
        }
    }

    /// Arp on [`ARP_ROUTE`]: sixteenths, gate 50%, no accent, velocity 100.
    pub fn arp(config: ArpConfig) -> Self {
        Self {
            id: PartId::Arp,
            notes: PartNotes::Arp(config),
            rhythm: Rhythm::Steps {
                rate: Rate::Sixteenth,
                gate_permille: 500,
                accent: Accent::Flat,
            },
            route: ARP_ROUTE,
            muted: false,
            velocity: 100,
        }
    }

    /// MIDI notes of every chord of `progression` (one `Vec` per step; for an Arp part the
    /// arpeggio cycle of the step, in playing order, repeats possible). `None` when the spec is
    /// inconsistent (`id` against `notes`, or an Arp with [`Rhythm::Hold`]), the progression is
    /// empty or `core` cannot render a chord (see `render_pad`). A bass chord or an arp cycle
    /// outside the MIDI range is just empty.
    pub fn render(&self, progression: &Progression) -> Option<Vec<Vec<u8>>> {
        if self.id != self.notes.part() || progression.steps.is_empty() {
            return None;
        }
        if matches!(self.notes, PartNotes::Arp(_)) && self.rhythm == Rhythm::Hold {
            return None;
        }
        let key = progression.key;
        let steps = &progression.steps;
        let chords = match &self.notes {
            PartNotes::Pad(config) => render_pad_chords(key, steps, config)?,
            PartNotes::Bass(config) => steps
                .iter()
                .map(|spec| render_bass_chord(key, spec, config))
                .collect(),
            PartNotes::Arp(config) => (0..steps.len())
                .map(|index| arp_cycle(progression, index, config))
                .collect(),
        };
        Some(chords.iter().map(|c| midi_numbers(c)).collect())
    }

    /// For an Arp part with `rnd_dir`: the cycle of every chord in each of [`RND_DIRECTIONS`],
    /// at `index * RND_DIRECTIONS.len() + direction`, plus the seed of the direction draw.
    /// `None` for any other part (or an Arp without `rnd_dir`). Call after a successful
    /// [`Self::render`].
    pub(crate) fn render_directions(
        &self,
        progression: &Progression,
    ) -> Option<(Vec<Vec<u8>>, u64)> {
        let PartNotes::Arp(config) = self.notes else {
            return None;
        };
        if !config.rnd_dir {
            return None;
        }
        let alt = (0..progression.steps.len())
            .flat_map(|index| {
                RND_DIRECTIONS.iter().map(move |&pattern| {
                    let config = ArpConfig { pattern, ..config };
                    midi_numbers(&arp_cycle(progression, index, &config))
                })
            })
            .collect();
        Some((alt, arp_seed(progression, 0)))
    }
}

/// The arp cycle of chord `index` of `progression`.
fn arp_cycle(progression: &Progression, index: usize, config: &ArpConfig) -> Vec<Note> {
    let spec = progression.steps[index];
    let spec = config.chord_type.map_or(spec, |t| spec.with_type(t));
    let pcs = spec.pitch_classes(progression.key);
    render_arp(&pcs, config, arp_seed(progression, index))
        .into_iter()
        .map(|s| s.note)
        .collect()
}

/// Seed of the `Random` pattern for chord `index`: a stable (FNV-1a) hash of the progression, so
/// the same progression always gives the same cycles and the engine needs no seed of its own.
fn arp_seed(progression: &Progression, index: usize) -> u64 {
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
            }
        }
    }
    let mut hasher = Fnv(0xCBF2_9CE4_8422_2325);
    progression.key.hash(&mut hasher);
    progression.steps.len().hash(&mut hasher);
    for spec in &progression.steps {
        match spec.body {
            // the same bytes as hashing the `ChordStep`, so diatonic seeds did not change
            ChordBody::Scale { degree, ty } => ChordStep {
                degree,
                chord_type: ty,
            }
            .hash(&mut hasher),
            ChordBody::Fixed { .. } => spec.hash(&mut hasher),
        }
    }
    hasher.finish() ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn midi_numbers(notes: &[Note]) -> Vec<u8> {
    notes.iter().map(|n| n.midi()).collect()
}

/// What the engine reports about one part (for the UI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartStatus {
    pub id: PartId,
    pub route: Route,
    pub muted: bool,
    pub velocity: u8,
    pub rhythm: Rhythm,
    /// Notes of the chord of the current bar (what the part plays, whether or not it is muted).
    pub notes: Vec<u8>,
}

/// Part information published next to [`crate::State`] (see `Scheduler::part_states`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartsState {
    /// Empty while stopped.
    pub parts: Vec<PartStatus>,
    pub chord_bars: ChordBars,
    /// Commands the engine or the scheduler refused: duplicate or unknown (port, channel),
    /// inconsistent or unrenderable parts. The refused command had no effect.
    pub rejected: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use impro_core::{ArpPattern, BassNotes, BassTrigger, ChordKind, ChordType, PitchClass, Scale};

    fn key() -> Key {
        Key::new(PitchClass::C, Scale::Major)
    }

    fn steps(degrees: &[usize]) -> Vec<ChordStep> {
        degrees
            .iter()
            .map(|&degree| ChordStep {
                degree,
                chord_type: ChordType::Triad,
            })
            .collect()
    }

    #[test]
    fn chord_bars_accept_only_1_2_4() {
        assert_eq!(ChordBars::from_bars(1), Some(ChordBars::One));
        assert_eq!(ChordBars::from_bars(2), Some(ChordBars::Two));
        assert_eq!(ChordBars::from_bars(4), Some(ChordBars::Four));
        for bars in [0, 3, 5, 8] {
            assert_eq!(ChordBars::from_bars(bars), None);
        }
        assert_eq!(ChordBars::default().bars(), 1);
    }

    #[test]
    fn bass_renders_one_chord_per_step() {
        let spec = PartSpec::bass(BassConfig {
            trigger: BassTrigger::Chord,
            octave: 2,
            notes: BassNotes::RootFifth,
        });
        let p = Progression::diatonic(key(), steps(&[0, 3, 4]));
        assert_eq!(
            spec.render(&p),
            Some(vec![vec![36, 43], vec![41, 48], vec![43, 50]])
        );
    }

    #[test]
    fn pad_renders_through_core() {
        let config = PadConfig::default();
        let p = Progression::diatonic(key(), steps(&[0, 4]));
        let rendered = PartSpec::pad(config).render(&p).unwrap();
        assert_eq!(rendered.len(), 2);
        assert_eq!(rendered[0], vec![48, 52, 55]);
    }

    #[test]
    fn inconsistent_or_unrenderable_specs_give_none() {
        let p = Progression::diatonic(key(), steps(&[0]));
        let mut mismatch = PartSpec::pad(PadConfig::default());
        mismatch.id = PartId::Bass;
        assert_eq!(mismatch.render(&p), None);
        let no_voices = PartSpec::pad(PadConfig {
            voices: 0,
            ..PadConfig::default()
        });
        assert_eq!(no_voices.render(&p), None);
        let empty = Progression::diatonic(key(), vec![]);
        assert_eq!(PartSpec::pad(PadConfig::default()).render(&empty), None);
    }

    #[test]
    fn arp_renders_one_cycle_per_chord_through_core() {
        let p = Progression::diatonic(key(), steps(&[0, 3, 4]));
        let rendered = PartSpec::arp(ArpConfig::default()).render(&p).unwrap();
        assert_eq!(
            rendered,
            vec![vec![60, 64, 67], vec![60, 65, 69], vec![62, 67, 71]]
        );
        let two_octaves = ArpConfig {
            octaves: 2,
            pattern: ArpPattern::UpDown,
            ..ArpConfig::default()
        };
        let rendered = PartSpec::arp(two_octaves).render(&p).unwrap();
        assert_eq!(rendered[0], vec![60, 64, 67, 72, 76, 79, 76, 72, 67, 64]);
    }

    #[test]
    fn arp_chord_type_none_follows_the_progression_and_some_forces_it() {
        let p = Progression::diatonic(
            key(),
            vec![ChordStep {
                degree: 0,
                chord_type: ChordType::Seventh,
            }],
        );
        let follow = PartSpec::arp(ArpConfig::default()).render(&p).unwrap();
        assert_eq!(follow[0], vec![60, 64, 67, 71]);
        let forced = ArpConfig {
            chord_type: Some(ChordType::Triad),
            ..ArpConfig::default()
        };
        assert_eq!(
            PartSpec::arp(forced).render(&p).unwrap()[0],
            vec![60, 64, 67]
        );
    }

    #[test]
    fn arp_random_cycle_is_a_function_of_the_progression() {
        let random = ArpConfig {
            pattern: ArpPattern::Random,
            octaves: 2,
            ..ArpConfig::default()
        };
        let p = Progression::diatonic(key(), steps(&[0, 0, 4]));
        let a = PartSpec::arp(random).render(&p).unwrap();
        assert_eq!(a, PartSpec::arp(random).render(&p).unwrap());
        assert!(a.iter().all(|c| c.len() == 32));
        // the chord index is part of the seed: equal chords still get their own cycle
        assert_ne!(a[0], a[1]);
        let other = Progression::diatonic(key(), steps(&[0, 0, 3]));
        assert_ne!(a[0], PartSpec::arp(random).render(&other).unwrap()[0]);
    }

    #[test]
    fn arp_refuses_hold_and_an_inconsistent_id() {
        let p = Progression::diatonic(key(), steps(&[0]));
        let mut hold = PartSpec::arp(ArpConfig::default());
        hold.rhythm = Rhythm::Hold;
        assert_eq!(hold.render(&p), None);
        let mut mismatch = PartSpec::arp(ArpConfig::default());
        mismatch.id = PartId::Pad;
        assert_eq!(mismatch.render(&p), None);
    }

    #[test]
    fn arp_window_outside_the_midi_range_is_an_empty_cycle_not_a_refusal() {
        let p = Progression::diatonic(key(), steps(&[0, 1]));
        let high = ArpConfig {
            position: 127,
            ..ArpConfig::default()
        };
        let rendered = PartSpec::arp(high).render(&p).unwrap();
        assert_eq!(rendered.len(), 2);
        assert!(rendered.iter().all(|c| c.len() <= 1));
    }

    #[test]
    fn default_routes_and_rhythms() {
        assert_eq!(PartSpec::arp(ArpConfig::default()).route, ARP_ROUTE);
        assert_eq!(PartId::ALL, [PartId::Pad, PartId::Bass, PartId::Arp]);
        assert!(PartId::Pad < PartId::Bass && PartId::Bass < PartId::Arp);
        assert_eq!(PartSpec::pad(PadConfig::default()).route, PAD_ROUTE);
        assert_eq!(PartSpec::bass(BassConfig::default()).route, BASS_ROUTE);
        assert_eq!(
            PartSpec::pad(PadConfig::default()).rhythm,
            Rhythm::default()
        );
        assert_eq!(PartSpec::bass(BassConfig::default()).rhythm, Rhythm::Hold);
    }

    #[test]
    fn arp_seed_of_diatonic_progressions_is_stable() {
        let cases: [(&[usize], ChordType, &[u64]); 3] = [
            (
                &[0, 3, 4],
                ChordType::Triad,
                &[0x0b62857fa3fb26bb, 0x9555fcc6dcb15aae, 0x370c760d5d6fde91],
            ),
            (
                &[0, 4, 5, 3],
                ChordType::Seventh,
                &[
                    0x685cf1796c2f9619,
                    0xf66b88c01365ea0c,
                    0x5432020b92bb6e33,
                    0xb2fa9c5511f0e226,
                ],
            ),
            (&[1], ChordType::Sus4, &[0x975db8dcf7fcb6dc]),
        ];
        for (degrees, chord_type, seeds) in cases {
            let steps = degrees
                .iter()
                .map(|&degree| ChordStep { degree, chord_type })
                .collect();
            let p = Progression::diatonic(key(), steps);
            for (index, &seed) in seeds.iter().enumerate() {
                assert_eq!(arp_seed(&p, index), seed, "{degrees:?} {index}");
            }
        }
    }

    fn c_a7_dm_g() -> Progression {
        let mut p = Progression::diatonic(key(), steps(&[0, 5, 1, 4]));
        p.steps[1] = ChordSpec::fixed(9, ChordKind::Dom7);
        p
    }

    #[test]
    fn fixed_chords_render_in_every_part() {
        let p = c_a7_dm_g();
        let pad = PartSpec::pad(PadConfig {
            voices: 4,
            lead: impro_core::Lead::Smooth,
            ..PadConfig::default()
        })
        .render(&p)
        .unwrap();
        assert_eq!(pad.len(), 4);
        assert!(pad[1].iter().any(|&n| n % 12 == 1), "{pad:?}");
        assert!(pad[1].iter().all(|&n| [9, 1, 4, 7].contains(&(n % 12))));
        let bass = PartSpec::bass(BassConfig {
            trigger: BassTrigger::Chord,
            octave: 2,
            notes: BassNotes::RootFifth,
        })
        .render(&p)
        .unwrap();
        assert_eq!(
            bass,
            vec![vec![36, 43], vec![45, 52], vec![38, 45], vec![43, 50]]
        );
        let arp = PartSpec::arp(ArpConfig::default()).render(&p).unwrap();
        assert_eq!(arp[1], vec![61, 64, 67, 69]);
        let triads = ArpConfig {
            chord_type: Some(ChordType::Triad),
            ..ArpConfig::default()
        };
        assert_eq!(
            PartSpec::arp(triads).render(&p).unwrap()[1],
            vec![61, 64, 69]
        );
        assert_ne!(
            arp_seed(&p, 0),
            arp_seed(&Progression::diatonic(key(), steps(&[0, 5, 1, 4])), 0)
        );
    }

    #[test]
    fn slash_and_pedal_basses_render() {
        let mut p = Progression::diatonic(key(), steps(&[0, 4]));
        p.steps[0] = p.steps[0].with_bass(4);
        p.steps[1] = ChordSpec::fixed(7, ChordKind::Maj).with_bass(0);
        let bass = PartSpec::bass(BassConfig {
            trigger: BassTrigger::Chord,
            octave: 2,
            notes: BassNotes::Root,
        });
        assert_eq!(bass.render(&p), Some(vec![vec![40], vec![36]]));
        let key_bass = PartSpec::bass(BassConfig::default());
        assert_eq!(key_bass.render(&p), Some(vec![vec![36], vec![36]]));
    }

    #[test]
    fn diatonic_render_is_unchanged_by_chord_specs() {
        use impro_core::{render_bass, render_pad_progression, ArpPattern};
        let k = Key::new(PitchClass::new(2), Scale::Dorian);
        let st: Vec<ChordStep> = (0..7)
            .map(|degree| ChordStep {
                degree,
                chord_type: ChordType::ALL[degree % ChordType::ALL.len()],
            })
            .collect();
        let p = Progression::diatonic(k, st.clone());
        for chord_type in [None, Some(ChordType::Seventh)] {
            let pad = PadConfig {
                chord_type,
                voices: 4,
                lead: impro_core::Lead::Smooth,
                ..PadConfig::default()
            };
            let want: Vec<Vec<u8>> = render_pad_progression(k, &st, &pad)
                .unwrap()
                .iter()
                .map(|c| midi_numbers(c))
                .collect();
            assert_eq!(PartSpec::pad(pad).render(&p), Some(want));
            let arp = ArpConfig {
                chord_type,
                pattern: ArpPattern::Random,
                ..ArpConfig::default()
            };
            let want: Vec<Vec<u8>> = st
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let ty = chord_type.unwrap_or(s.chord_type);
                    let pcs = impro_core::chord_pitch_classes(k, s.degree, ty);
                    render_arp(&pcs, &arp, arp_seed(&p, i))
                        .into_iter()
                        .map(|s| s.note.midi())
                        .collect()
                })
                .collect();
            assert_eq!(PartSpec::arp(arp).render(&p), Some(want));
        }
        let bass = BassConfig {
            trigger: BassTrigger::Chord,
            octave: 2,
            notes: BassNotes::RootFifthOct,
        };
        let want: Vec<Vec<u8>> = st
            .iter()
            .map(|s| midi_numbers(&render_bass(k, s.degree, s.chord_type, &bass)))
            .collect();
        assert_eq!(PartSpec::bass(bass).render(&p), Some(want));
    }
}
