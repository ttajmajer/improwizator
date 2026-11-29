//! Parts of the engine: which notes a part plays (`core` renders
//! them), how it is timed ([`Rhythm`] from the grid) and where it is sent ([`Route`]).
//!
//! The set of parts is closed ([`PartId`]); the engine knows only MIDI numbers once a
//! [`PartSpec`] has been rendered against the shared [`Progression`].

use std::hash::{Hash, Hasher};

use impro_core::{
    chord_pitch_classes, render_arp, render_bass, render_pad_progression, ArpConfig, BassConfig,
    ChordStep, Key, Note, PadConfig,
};

use crate::grid::{Accent, Rate, Rhythm};
use crate::outputs::{Route, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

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
    pub steps: Vec<ChordStep>,
}

/// Note selection of a part: the `core` configuration it is rendered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartNotes {
    /// `render_pad_progression`; the chord type comes from the config or (`None`) from each step, voice leading included.
    Pad(PadConfig),
    /// `render_bass` per step.
    Bass(BassConfig),
    /// `render_arp` per step: one cycle of notes (pitch classes of the chord, or of the forced
    /// `chord_type`). Needs a stepped rhythm (no [`Rhythm::Hold`]).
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
        let chords = match &self.notes {
            PartNotes::Pad(config) => {
                render_pad_progression(progression.key, &progression.steps, config)?
            }
            PartNotes::Bass(config) => progression
                .steps
                .iter()
                .map(|s| render_bass(progression.key, s.degree, s.chord_type, config))
                .collect(),
            PartNotes::Arp(config) => progression
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| {
                    let ty = config.chord_type.unwrap_or(step.chord_type);
                    let pcs = chord_pitch_classes(progression.key, step.degree, ty);
                    let seed = arp_seed(progression, index);
                    render_arp(&pcs, config, seed)
                        .into_iter()
                        .map(|s| s.note)
                        .collect()
                })
                .collect(),
        };
        Some(chords.iter().map(|c| midi_numbers(c)).collect())
    }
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
    progression.steps.hash(&mut hasher);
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
    use impro_core::{ArpPattern, BassNotes, BassTrigger, ChordType, PitchClass, Scale};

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
        let p = Progression {
            key: key(),
            steps: steps(&[0, 3, 4]),
        };
        assert_eq!(
            spec.render(&p),
            Some(vec![vec![36, 43], vec![41, 48], vec![43, 50]])
        );
    }

    #[test]
    fn pad_renders_through_core() {
        let config = PadConfig::default();
        let p = Progression {
            key: key(),
            steps: steps(&[0, 4]),
        };
        let rendered = PartSpec::pad(config).render(&p).unwrap();
        assert_eq!(rendered.len(), 2);
        assert_eq!(rendered[0], vec![48, 52, 55]);
    }

    #[test]
    fn inconsistent_or_unrenderable_specs_give_none() {
        let p = Progression {
            key: key(),
            steps: steps(&[0]),
        };
        let mut mismatch = PartSpec::pad(PadConfig::default());
        mismatch.id = PartId::Bass;
        assert_eq!(mismatch.render(&p), None);
        let no_voices = PartSpec::pad(PadConfig {
            voices: 0,
            ..PadConfig::default()
        });
        assert_eq!(no_voices.render(&p), None);
        let empty = Progression {
            key: key(),
            steps: vec![],
        };
        assert_eq!(PartSpec::pad(PadConfig::default()).render(&empty), None);
    }

    #[test]
    fn arp_renders_one_cycle_per_chord_through_core() {
        let p = Progression {
            key: key(),
            steps: steps(&[0, 3, 4]),
        };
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
        let p = Progression {
            key: key(),
            steps: vec![ChordStep {
                degree: 0,
                chord_type: ChordType::Seventh,
            }],
        };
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
        let p = Progression {
            key: key(),
            steps: steps(&[0, 0, 4]),
        };
        let a = PartSpec::arp(random).render(&p).unwrap();
        assert_eq!(a, PartSpec::arp(random).render(&p).unwrap());
        assert!(a.iter().all(|c| c.len() == 32));
        // the chord index is part of the seed: equal chords still get their own cycle
        assert_ne!(a[0], a[1]);
        let other = Progression {
            key: key(),
            steps: steps(&[0, 0, 3]),
        };
        assert_ne!(a[0], PartSpec::arp(random).render(&other).unwrap()[0]);
    }

    #[test]
    fn arp_refuses_hold_and_an_inconsistent_id() {
        let p = Progression {
            key: key(),
            steps: steps(&[0]),
        };
        let mut hold = PartSpec::arp(ArpConfig::default());
        hold.rhythm = Rhythm::Hold;
        assert_eq!(hold.render(&p), None);
        let mut mismatch = PartSpec::arp(ArpConfig::default());
        mismatch.id = PartId::Pad;
        assert_eq!(mismatch.render(&p), None);
    }

    #[test]
    fn arp_window_outside_the_midi_range_is_an_empty_cycle_not_a_refusal() {
        let p = Progression {
            key: key(),
            steps: steps(&[0, 1]),
        };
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
}
