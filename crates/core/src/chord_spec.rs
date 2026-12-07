//! Chord description that can leave the scale: pure data plus pitch-class helpers.
//!
//! Additive: [`ChordStep`] and [`ChordType`] keep working; `ChordSpec::from(step)` wraps them.

use crate::{chord_pitch_classes, ChordStep, ChordType, Key, Note, PitchClass};

/// Chord quality with explicit semitone intervals above the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChordKind {
    Maj,
    Min,
    Dim,
    Aug,
    Sus2,
    Sus4,
    Maj7,
    Dom7,
    Min7,
    HalfDim7,
    Dim7,
    MinMaj7,
    Maj6,
    Min6,
    Add9,
    MinAdd9,
    Maj9,
    Dom9,
    Min9,
    Dom7sus4,
}

impl ChordKind {
    pub const ALL: [ChordKind; 20] = [
        ChordKind::Maj,
        ChordKind::Min,
        ChordKind::Dim,
        ChordKind::Aug,
        ChordKind::Sus2,
        ChordKind::Sus4,
        ChordKind::Maj7,
        ChordKind::Dom7,
        ChordKind::Min7,
        ChordKind::HalfDim7,
        ChordKind::Dim7,
        ChordKind::MinMaj7,
        ChordKind::Maj6,
        ChordKind::Min6,
        ChordKind::Add9,
        ChordKind::MinAdd9,
        ChordKind::Maj9,
        ChordKind::Dom9,
        ChordKind::Min9,
        ChordKind::Dom7sus4,
    ];

    /// Semitones above the root, ascending (may exceed 11 for ninths).
    pub const fn intervals(self) -> &'static [u8] {
        match self {
            ChordKind::Maj => &[0, 4, 7],
            ChordKind::Min => &[0, 3, 7],
            ChordKind::Dim => &[0, 3, 6],
            ChordKind::Aug => &[0, 4, 8],
            ChordKind::Sus2 => &[0, 2, 7],
            ChordKind::Sus4 => &[0, 5, 7],
            ChordKind::Maj7 => &[0, 4, 7, 11],
            ChordKind::Dom7 => &[0, 4, 7, 10],
            ChordKind::Min7 => &[0, 3, 7, 10],
            ChordKind::HalfDim7 => &[0, 3, 6, 10],
            ChordKind::Dim7 => &[0, 3, 6, 9],
            ChordKind::MinMaj7 => &[0, 3, 7, 11],
            ChordKind::Maj6 => &[0, 4, 7, 9],
            ChordKind::Min6 => &[0, 3, 7, 9],
            ChordKind::Add9 => &[0, 4, 7, 14],
            ChordKind::MinAdd9 => &[0, 3, 7, 14],
            ChordKind::Maj9 => &[0, 4, 7, 11, 14],
            ChordKind::Dom9 => &[0, 4, 7, 10, 14],
            ChordKind::Min9 => &[0, 3, 7, 10, 14],
            ChordKind::Dom7sus4 => &[0, 5, 7, 10],
        }
    }

    /// Chord symbol suffix ("" = major, "m7b5", ...).
    pub const fn symbol(self) -> &'static str {
        match self {
            ChordKind::Maj => "",
            ChordKind::Min => "m",
            ChordKind::Dim => "dim",
            ChordKind::Aug => "aug",
            ChordKind::Sus2 => "sus2",
            ChordKind::Sus4 => "sus4",
            ChordKind::Maj7 => "maj7",
            ChordKind::Dom7 => "7",
            ChordKind::Min7 => "m7",
            ChordKind::HalfDim7 => "m7b5",
            ChordKind::Dim7 => "dim7",
            ChordKind::MinMaj7 => "mMaj7",
            ChordKind::Maj6 => "6",
            ChordKind::Min6 => "m6",
            ChordKind::Add9 => "add9",
            ChordKind::MinAdd9 => "madd9",
            ChordKind::Maj9 => "maj9",
            ChordKind::Dom9 => "9",
            ChordKind::Min9 => "m9",
            ChordKind::Dom7sus4 => "7sus4",
        }
    }

    /// Inverse of [`intervals`](Self::intervals): matches the interval set mod 12
    /// (order and octave ignored; the root 0 must be present).
    pub fn from_intervals(intervals: &[u8]) -> Option<ChordKind> {
        let set = |ivs: &[u8]| {
            let mut m = 0u16;
            for &i in ivs {
                m |= 1 << (i % 12);
            }
            m
        };
        let want = set(intervals);
        ChordKind::ALL
            .into_iter()
            .find(|k| set(k.intervals()) == want)
    }

    /// Same harmonic colour expressed as another [`ChordType`]; total and idempotent.
    ///
    /// Keeps the third (major/minor/diminished/augmented) and dominant character:
    /// - Triad: plain triad of that quality (sus kinds give Sus4/Sus2, Dom7sus4 gives Sus4).
    /// - Seventh: Maj7 / Dom7 (stays dominant) / Min7 (MinMaj7 stays); diminished kinds keep
    ///   HalfDim7 or Dim7 and a plain Dim becomes Dim7; Aug becomes Dom7; Sus4 becomes Dom7sus4,
    ///   Sus2 stays Sus2 (no 7sus2 kind).
    /// - Sus2 / Sus4: always that sus chord.
    /// - Sixth: Maj6 for major, dominant, augmented and sus; Min6 for minor and diminished.
    /// - Ninth: Maj9 / Dom9 / Min9; diminished gives Min9, Aug and sus4 give Dom9, Sus2 gives Maj9.
    pub const fn with_type(self, ty: ChordType) -> ChordKind {
        use ChordKind::*;
        match ty {
            ChordType::Sus2 => Sus2,
            ChordType::Sus4 => Sus4,
            ChordType::Triad => match self {
                Maj | Add9 | Maj6 | Maj7 | Dom7 | Maj9 | Dom9 => Maj,
                Min | MinAdd9 | Min6 | Min7 | MinMaj7 | Min9 => Min,
                Dim | HalfDim7 | Dim7 => Dim,
                Aug => Aug,
                Sus2 => Sus2,
                Sus4 | Dom7sus4 => Sus4,
            },
            ChordType::Seventh => match self {
                Maj | Add9 | Maj6 | Maj7 | Maj9 => Maj7,
                Dom7 | Dom9 | Aug => Dom7,
                Min | MinAdd9 | Min6 | Min7 | Min9 => Min7,
                MinMaj7 => MinMaj7,
                Dim | Dim7 => Dim7,
                HalfDim7 => HalfDim7,
                Sus2 => Sus2,
                Sus4 | Dom7sus4 => Dom7sus4,
            },
            ChordType::Sixth => match self {
                Maj | Add9 | Maj6 | Maj7 | Dom7 | Maj9 | Dom9 | Aug | Sus2 | Sus4 | Dom7sus4 => {
                    Maj6
                }
                Min | MinAdd9 | Min6 | Min7 | MinMaj7 | Min9 | Dim | HalfDim7 | Dim7 => Min6,
            },
            ChordType::Ninth => match self {
                Maj | Add9 | Maj6 | Maj7 | Maj9 | Sus2 => Maj9,
                Dom7 | Dom9 | Aug | Sus4 | Dom7sus4 => Dom9,
                Min | MinAdd9 | Min6 | Min7 | MinMaj7 | Min9 | Dim | HalfDim7 | Dim7 => Min9,
            },
        }
    }

    /// Harmonic tension 0..=4 (0 = stable triad, 4 = half/fully diminished seventh).
    pub const fn tension(self) -> u8 {
        match self {
            ChordKind::Maj | ChordKind::Min => 0,
            ChordKind::Sus2
            | ChordKind::Sus4
            | ChordKind::Maj6
            | ChordKind::Min6
            | ChordKind::Add9
            | ChordKind::MinAdd9
            | ChordKind::Maj7
            | ChordKind::Min7 => 1,
            ChordKind::Maj9 | ChordKind::Min9 | ChordKind::MinMaj7 | ChordKind::Dom7sus4 => 2,
            ChordKind::Dom7 | ChordKind::Dom9 | ChordKind::Aug | ChordKind::Dim => 3,
            ChordKind::HalfDim7 | ChordKind::Dim7 => 4,
        }
    }
}

/// Harmonic function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Func {
    /// Tonic (T).
    Tonic,
    /// Subdominant (S).
    Subdominant,
    /// Dominant (D).
    Dominant,
}

impl Func {
    /// Function of a diatonic degree (0-based): I iii vi = T, ii IV = S, V vii = D.
    pub const fn of_degree(degree: usize) -> Func {
        match degree % 7 {
            0 | 2 | 5 => Func::Tonic,
            1 | 3 => Func::Subdominant,
            _ => Func::Dominant,
        }
    }

    /// One-letter symbol: T, S or D.
    pub const fn symbol(self) -> char {
        match self {
            Func::Tonic => 'T',
            Func::Subdominant => 'S',
            Func::Dominant => 'D',
        }
    }
}

/// What the chord is built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChordBody {
    /// Diatonic chord on a scale degree (0-based), stacked by scale degrees (as `ChordStep`).
    Scale { degree: usize, ty: ChordType },
    /// Chord with explicit intervals; `root` is semitones above the key root (taken mod 12).
    Fixed { root: u8, kind: ChordKind },
}

/// Chord that may leave the scale, with optional slash bass and length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChordSpec {
    pub body: ChordBody,
    /// Bass note as semitones above the key root (mod 12); `None` = chord root.
    pub bass: Option<u8>,
    /// Length in half-bars (2 = one bar, the only value used by the current engine).
    pub len: u8,
}

impl ChordSpec {
    /// Length of one bar in half-bars.
    pub const BAR: u8 = 2;

    pub const fn scale(degree: usize, ty: ChordType) -> Self {
        ChordSpec {
            body: ChordBody::Scale { degree, ty },
            bass: None,
            len: Self::BAR,
        }
    }

    pub const fn fixed(root: u8, kind: ChordKind) -> Self {
        ChordSpec {
            body: ChordBody::Fixed { root, kind },
            bass: None,
            len: Self::BAR,
        }
    }

    /// Same chord re-voiced as another [`ChordType`]; bass and length are kept.
    pub const fn with_type(mut self, ty: ChordType) -> Self {
        self.body = match self.body {
            ChordBody::Scale { degree, .. } => ChordBody::Scale { degree, ty },
            ChordBody::Fixed { root, kind } => ChordBody::Fixed {
                root,
                kind: kind.with_type(ty),
            },
        };
        self
    }

    /// Same chord over another bass note (semitones above the key root).
    pub const fn with_bass(mut self, bass: u8) -> Self {
        self.bass = Some(bass);
        self
    }

    /// Same chord with another length in half-bars.
    pub const fn with_len(mut self, len: u8) -> Self {
        self.len = len;
        self
    }

    /// Pitch class of the chord root in `key`.
    pub fn root_pitch_class(&self, key: Key) -> PitchClass {
        match self.body {
            ChordBody::Scale { degree, .. } => {
                let ivs = key.scale.intervals();
                key.root.transpose(i32::from(ivs[degree % ivs.len()]))
            }
            ChordBody::Fixed { root, .. } => key.root.transpose(i32::from(root)),
        }
    }

    /// Pitch class of the bass: the slash bass if set, otherwise the chord root.
    pub fn bass_pitch_class(&self, key: Key) -> PitchClass {
        match self.bass {
            Some(b) => key.root.transpose(i32::from(b)),
            None => self.root_pitch_class(key),
        }
    }

    /// Pitch classes of the chord tones in chord order (root first, no slash bass added).
    pub fn pitch_classes(&self, key: Key) -> Vec<PitchClass> {
        match self.body {
            ChordBody::Scale { degree, ty } => chord_pitch_classes(key, degree, ty),
            ChordBody::Fixed { kind, .. } => {
                let root = self.root_pitch_class(key);
                kind.intervals()
                    .iter()
                    .map(|&i| root.transpose(i32::from(i)))
                    .collect()
            }
        }
    }

    /// Pool: chord pitch classes in every octave (MIDI 0-127), ascending.
    pub fn pool(&self, key: Key) -> Vec<Note> {
        let pcs = self.pitch_classes(key);
        (0..=127u8)
            .filter(|&m| pcs.contains(&PitchClass::new(m)))
            .filter_map(Note::new)
            .collect()
    }
}

impl From<ChordStep> for ChordSpec {
    fn from(step: ChordStep) -> Self {
        ChordSpec::scale(step.degree, step.chord_type)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chord_pool, Scale};

    #[test]
    fn from_chord_step_matches_chord_pitch_classes_everywhere() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for degree in 0..7 {
                    for chord_type in ChordType::ALL {
                        let spec = ChordSpec::from(ChordStep { degree, chord_type });
                        assert_eq!(
                            spec.pitch_classes(key),
                            chord_pitch_classes(key, degree, chord_type)
                        );
                        assert_eq!(spec.pool(key), chord_pool(key, degree, chord_type));
                        assert_eq!(spec.bass, None);
                        assert_eq!(spec.len, ChordSpec::BAR);
                    }
                }
            }
        }
    }

    #[test]
    fn kind_intervals_match_table() {
        assert_eq!(ChordKind::Dom7.intervals(), [0, 4, 7, 10]);
        assert_eq!(ChordKind::HalfDim7.intervals(), [0, 3, 6, 10]);
        assert_eq!(ChordKind::Add9.intervals(), [0, 4, 7, 14]);
        assert_eq!(ChordKind::Maj.intervals(), [0, 4, 7]);
        assert_eq!(ChordKind::Dim7.intervals(), [0, 3, 6, 9]);
        assert_eq!(ChordKind::Dom7sus4.intervals(), [0, 5, 7, 10]);
        assert_eq!(ChordKind::Min9.intervals(), [0, 3, 7, 10, 14]);
    }

    #[test]
    fn symbols_are_unique() {
        let syms: std::collections::HashSet<_> =
            ChordKind::ALL.iter().map(|k| k.symbol()).collect();
        assert_eq!(syms.len(), ChordKind::ALL.len());
        assert_eq!(ChordKind::Maj.symbol(), "");
        assert_eq!(ChordKind::HalfDim7.symbol(), "m7b5");
    }

    #[test]
    fn from_intervals_inverts_intervals() {
        for k in ChordKind::ALL {
            assert_eq!(ChordKind::from_intervals(k.intervals()), Some(k));
        }
        assert_eq!(ChordKind::from_intervals(&[7, 4, 0]), Some(ChordKind::Maj));
        assert_eq!(
            ChordKind::from_intervals(&[0, 4, 7, 2]),
            Some(ChordKind::Add9)
        );
        assert_eq!(ChordKind::from_intervals(&[0, 1, 2]), None);
        assert_eq!(ChordKind::from_intervals(&[]), None);
    }

    #[test]
    fn with_type_is_total_idempotent_and_keeps_quality() {
        for k in ChordKind::ALL {
            for ty in ChordType::ALL {
                let r = k.with_type(ty);
                assert!(ChordKind::ALL.contains(&r));
                assert_eq!(r.with_type(ty), r, "{k:?} {ty:?}");
            }
        }
        use ChordKind::*;
        assert_eq!(Dom7.with_type(ChordType::Triad), Maj);
        assert_eq!(HalfDim7.with_type(ChordType::Triad), Dim);
        assert_eq!(Dom7sus4.with_type(ChordType::Triad), Sus4);
        assert_eq!(Maj.with_type(ChordType::Seventh), Maj7);
        assert_eq!(Dom9.with_type(ChordType::Seventh), Dom7);
        assert_eq!(Min.with_type(ChordType::Seventh), Min7);
        assert_eq!(HalfDim7.with_type(ChordType::Seventh), HalfDim7);
        assert_eq!(Dim.with_type(ChordType::Seventh), Dim7);
        assert_eq!(Min7.with_type(ChordType::Sixth), Min6);
        assert_eq!(Dom7.with_type(ChordType::Ninth), Dom9);
        assert_eq!(Min.with_type(ChordType::Sus4), Sus4);
    }

    #[test]
    fn spec_with_type_keeps_bass_and_len() {
        let s = ChordSpec::scale(4, ChordType::Triad).with_type(ChordType::Seventh);
        assert_eq!(s, ChordSpec::scale(4, ChordType::Seventh));
        let f = ChordSpec::fixed(7, ChordKind::Dom7)
            .with_bass(11)
            .with_len(1)
            .with_type(ChordType::Triad);
        assert_eq!(
            f,
            ChordSpec::fixed(7, ChordKind::Maj)
                .with_bass(11)
                .with_len(1)
        );
    }

    #[test]
    fn kinds_are_well_formed_and_unique() {
        let unique: std::collections::HashSet<_> = ChordKind::ALL.into_iter().collect();
        assert_eq!(unique.len(), ChordKind::ALL.len());
        let ivs: std::collections::HashSet<_> =
            ChordKind::ALL.iter().map(|k| k.intervals()).collect();
        assert_eq!(ivs.len(), ChordKind::ALL.len());
        for kind in ChordKind::ALL {
            let iv = kind.intervals();
            assert_eq!(iv[0], 0, "{kind:?}");
            assert!(iv.windows(2).all(|w| w[0] < w[1]), "{kind:?}");
            assert!((3..=5).contains(&iv.len()), "{kind:?}");
            assert!(kind.tension() <= 4, "{kind:?}");
        }
        assert_eq!(ChordKind::Maj.tension(), 0);
        assert_eq!(ChordKind::Dim7.tension(), 4);
    }

    #[test]
    fn fixed_chords_in_c_and_transposed() {
        let c = Key::new(PitchClass::C, Scale::Major);
        let pcs = |s: ChordSpec, k| {
            s.pitch_classes(k)
                .iter()
                .map(|p| p.value())
                .collect::<Vec<_>>()
        };
        assert_eq!(pcs(ChordSpec::fixed(7, ChordKind::Dom7), c), [7, 11, 2, 5]);
        assert_eq!(pcs(ChordSpec::fixed(0, ChordKind::Add9), c), [0, 4, 7, 2]);
        // root offset is relative to the key and wraps
        let d = Key::new(PitchClass::new(2), Scale::Dorian);
        assert_eq!(pcs(ChordSpec::fixed(10, ChordKind::Maj), d), [0, 4, 7]);
        assert_eq!(pcs(ChordSpec::fixed(22, ChordKind::Maj), d), [0, 4, 7]);
    }

    #[test]
    fn pools_are_sorted_in_range_and_cover_chord_tones() {
        for scale in Scale::ALL {
            for key in Key::all_roots(scale) {
                for root in 0..12 {
                    for kind in ChordKind::ALL {
                        let spec = ChordSpec::fixed(root, kind);
                        let pool = spec.pool(key);
                        let pcs = spec.pitch_classes(key);
                        assert!(pool.windows(2).all(|w| w[0] < w[1]));
                        assert!(pool.iter().all(|n| n.midi() <= 127));
                        assert!(pool.iter().all(|n| pcs.contains(&n.pitch_class())));
                        for pc in &pcs {
                            assert!(pool.iter().any(|n| n.pitch_class() == *pc));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn root_bass_and_slash() {
        let c = Key::new(PitchClass::C, Scale::Major);
        let g7 = ChordSpec::fixed(7, ChordKind::Dom7);
        assert_eq!(g7.root_pitch_class(c).value(), 7);
        assert_eq!(g7.bass_pitch_class(c).value(), 7);
        let slash = g7.with_bass(11);
        assert_eq!(slash.bass_pitch_class(c).value(), 11);
        assert_eq!(slash.pitch_classes(c), g7.pitch_classes(c));
        assert_eq!(g7.with_len(1).len, 1);
        let iv = ChordSpec::scale(3, ChordType::Triad);
        assert_eq!(iv.root_pitch_class(c).value(), 5);
    }

    #[test]
    fn func_of_degree() {
        let f: Vec<char> = (0..7).map(|d| Func::of_degree(d).symbol()).collect();
        assert_eq!(f, ['T', 'S', 'T', 'S', 'D', 'T', 'D']);
    }
}
