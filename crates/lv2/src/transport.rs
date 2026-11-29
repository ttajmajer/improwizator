//! Host transport as the plugin sees it, built from `time:Position` objects.
//!
//! Hosts send a position only when something changes (start, stop, locate, tempo), so between
//! two objects the plugin moves the position on by itself, block by block.

use crate::atom::Position;
use impro_plugin::Transport as CoreTransport;

/// What the host told the plugin about its timeline. Fields a host never sends keep their
/// defaults, so a host without transport information leaves the plugin stopped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    /// The timeline is rolling (`time:speed` above zero).
    pub playing: bool,
    /// Tempo of the host, `None` until it sends one.
    pub tempo_bpm: Option<f64>,
    /// Position in quarter notes from the start of the timeline at the start of the current
    /// block; `None` until the host sends `time:bar` and `time:barBeat`.
    pub pos_beats: Option<f64>,
    /// Time signature as (beats per bar, beat unit), e.g. (6, 8).
    pub time_sig: (u32, u32),
    /// Start of the bar that contains `pos_beats`, in quarter notes.
    pub bar_start_beats: Option<f64>,
}

impl Default for Transport {
    fn default() -> Self {
        Transport {
            playing: false,
            tempo_bpm: None,
            pos_beats: None,
            time_sig: (4, 4),
            bar_start_beats: None,
        }
    }
}

impl Transport {
    /// Merges a `time:Position` into the transport; fields the object does not carry stay as they were.
    pub fn apply(&mut self, p: &Position) {
        if let Some(speed) = p.speed.filter(|s| s.is_finite()) {
            self.playing = speed > 0.0;
        }
        if let Some(bpm) = p.bpm.filter(|b| b.is_finite() && *b > 0.0) {
            self.tempo_bpm = Some(f64::from(bpm));
        }
        if let Some(n) = p.beats_per_bar.filter(|b| b.is_finite() && *b >= 1.0) {
            self.time_sig.0 = n.round() as u32;
        }
        if let Some(d) = p.beat_unit.filter(|d| *d > 0) {
            self.time_sig.1 = d as u32;
        }
        if let (Some(bar), Some(beat)) = (p.bar, p.bar_beat.filter(|b| b.is_finite())) {
            let bar_start = bar as f64 * self.bar_beats();
            self.bar_start_beats = Some(bar_start);
            self.pos_beats = Some(bar_start + f64::from(beat) * 4.0 / f64::from(self.time_sig.1));
        }
    }

    /// Length of a bar in quarter notes.
    fn bar_beats(&self) -> f64 {
        f64::from(self.time_sig.0) * 4.0 / f64::from(self.time_sig.1)
    }

    /// Moves the position past a block of `frames` samples when the timeline is rolling.
    pub fn advance(&mut self, frames: u32, rate: f64, fallback_bpm: f64) {
        let Some(pos) = self.pos_beats.filter(|_| self.playing) else {
            return;
        };
        let bpm = self.tempo_bpm.unwrap_or(fallback_bpm);
        let pos = pos + f64::from(frames) / rate * bpm / 60.0;
        self.pos_beats = Some(pos);
        let len = self.bar_beats();
        if let Some(start) = self.bar_start_beats {
            let bars = ((pos - start) / len).floor();
            if bars >= 1.0 {
                self.bar_start_beats = Some(start + bars * len);
            }
        }
    }

    /// The transport in the form the plugin core takes.
    pub fn to_core(&self) -> CoreTransport {
        let clamp = |v: u32| v.clamp(1, 255) as u8;
        CoreTransport {
            playing: self.playing,
            tempo_bpm: self.tempo_bpm,
            pos_beats: self.pos_beats,
            time_sig: Some((clamp(self.time_sig.0), clamp(self.time_sig.1))),
            bar_start_beats: self.bar_start_beats,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_stopped_without_tempo_or_position() {
        let t = Transport::default();
        assert!(!t.playing);
        assert_eq!(t.tempo_bpm, None);
        assert_eq!(t.pos_beats, None);
        assert_eq!(t.time_sig, (4, 4));
    }

    #[test]
    fn position_maps_bars_and_beats_to_quarter_notes() {
        let mut t = Transport::default();
        t.apply(&Position {
            speed: Some(1.0),
            bpm: Some(90.0),
            bar: Some(2),
            bar_beat: Some(1.5),
            beats_per_bar: Some(6.0),
            beat_unit: Some(8),
            ..Position::default()
        });
        assert!(t.playing);
        assert_eq!(t.tempo_bpm, Some(90.0));
        assert_eq!(t.time_sig, (6, 8));
        assert_eq!(t.pos_beats, Some((2.0 * 6.0 + 1.5) * 0.5));
        assert_eq!(t.bar_start_beats, Some(6.0));
        let core = t.to_core();
        assert_eq!(core.time_sig, Some((6, 8)));
        assert_eq!(core.bar_start_beats, Some(6.0));
    }

    #[test]
    fn missing_fields_keep_previous_values_and_garbage_is_ignored() {
        let mut t = Transport::default();
        t.apply(&Position {
            speed: Some(1.0),
            bpm: Some(120.0),
            ..Position::default()
        });
        t.apply(&Position {
            bpm: Some(f32::NAN),
            beats_per_bar: Some(0.0),
            beat_unit: Some(0),
            ..Position::default()
        });
        assert!(t.playing);
        assert_eq!(t.tempo_bpm, Some(120.0));
        assert_eq!(t.time_sig, (4, 4));
        assert_eq!(t.pos_beats, None, "no bar and beat yet");
        t.apply(&Position {
            speed: Some(0.0),
            ..Position::default()
        });
        assert!(!t.playing);
        t.apply(&Position {
            speed: Some(-1.0),
            ..Position::default()
        });
        assert!(!t.playing);
    }

    #[test]
    fn advance_moves_only_while_playing_and_follows_the_bars() {
        let mut t = Transport::default();
        t.apply(&Position {
            bar: Some(0),
            bar_beat: Some(3.0),
            ..Position::default()
        });
        t.advance(48_000, 48_000.0, 120.0);
        assert_eq!(t.pos_beats, Some(3.0));
        t.playing = true;
        t.advance(48_000, 48_000.0, 120.0);
        assert!((t.pos_beats.unwrap() - 5.0).abs() < 1e-9);
        assert_eq!(t.bar_start_beats, Some(4.0));
        t.tempo_bpm = Some(60.0);
        t.advance(48_000 * 7, 48_000.0, 120.0);
        assert!((t.pos_beats.unwrap() - 12.0).abs() < 1e-9);
        assert_eq!(t.bar_start_beats, Some(12.0));
    }
}
