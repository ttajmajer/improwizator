//! Pure tick grid for rhythmic parts. No I/O, no clock.
//!
//! A 4/4 bar is [`TICKS_PER_BAR`] integer ticks; every supported step length divides it. The time
//! of an event is `bar_start + bar_len * tick / TICKS_PER_BAR` (integer, floored), so errors never
//! accumulate across bars and events of different parts in the same tick share one instant.

pub const TICKS_PER_BEAT: u32 = 480;
pub const TICKS_PER_BAR: u32 = 4 * TICKS_PER_BEAT;

/// Velocity added on the first tick of a beat for [`Accent::OnBeat`] (clamped to 127).
pub const ACCENT_BOOST: u8 = 20;

/// Step length of a rhythmic part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rate {
    Bar,
    Half,
    Quarter,
    QuarterTriplet,
    Eighth,
    EighthTriplet,
    Sixteenth,
    SixteenthTriplet,
}

impl Rate {
    pub const ALL: [Rate; 8] = [
        Rate::Bar,
        Rate::Half,
        Rate::Quarter,
        Rate::QuarterTriplet,
        Rate::Eighth,
        Rate::EighthTriplet,
        Rate::Sixteenth,
        Rate::SixteenthTriplet,
    ];

    pub const fn ticks(self) -> u32 {
        match self {
            Rate::Bar => TICKS_PER_BAR,
            Rate::Half => TICKS_PER_BAR / 2,
            Rate::Quarter => TICKS_PER_BEAT,
            Rate::QuarterTriplet => TICKS_PER_BEAT * 2 / 3,
            Rate::Eighth => TICKS_PER_BEAT / 2,
            Rate::EighthTriplet => TICKS_PER_BEAT / 3,
            Rate::Sixteenth => TICKS_PER_BEAT / 4,
            Rate::SixteenthTriplet => TICKS_PER_BEAT / 6,
        }
    }

    pub const fn steps_per_bar(self) -> u32 {
        TICKS_PER_BAR / self.ticks()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Flat,
    /// Louder note on the first tick of each beat.
    OnBeat,
}

/// Rhythm of one part. `Hold` produces no per-bar events: the engine keeps the notes sounding
/// until the note set changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rhythm {
    Hold,
    Steps {
        rate: Rate,
        gate_permille: u16,
        accent: Accent,
    },
}

impl Default for Rhythm {
    /// One chord per bar, gate 90%: the MVP behaviour.
    fn default() -> Self {
        Rhythm::Steps {
            rate: Rate::Bar,
            gate_permille: 900,
            accent: Accent::Flat,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GridKind {
    /// Sorts before `On` at the same tick, so a release never follows a retrigger.
    Off,
    On,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridEvent {
    pub tick: u32,
    pub kind: GridKind,
    pub note: u8,
    pub velocity: u8,
}

/// Time of `tick` within a bar that starts at `bar_start_ns` and lasts `bar_len_ns`.
pub fn tick_time(bar_start_ns: u64, bar_len_ns: u64, tick: u32) -> u64 {
    let offset = u128::from(bar_len_ns) * u128::from(tick) / u128::from(TICKS_PER_BAR);
    bar_start_ns + offset as u64
}

/// Gate length in ticks: `step * permille / 1000`, kept within `[1, step - 1]` so the NOTE OFF
/// is strictly after its NOTE ON and strictly before the next step.
pub fn gate_ticks(step: u32, gate_permille: u16) -> u32 {
    let raw = u64::from(step) * u64::from(gate_permille) / 1000;
    (raw as u32).clamp(1, step - 1)
}

/// NOTE ON/OFF events of one bar for `notes`, sorted by (tick, Off before On, note).
/// `Hold` and an empty note set give no events.
pub fn bar_events(rhythm: Rhythm, notes: &[u8], velocity: u8) -> Vec<GridEvent> {
    let mut events = Vec::with_capacity(bar_event_count(rhythm, notes.len()));
    bar_events_into(rhythm, notes, velocity, &mut events);
    events
}

/// Number of events [`bar_events`] gives for `notes` notes.
pub(crate) fn bar_event_count(rhythm: Rhythm, notes: usize) -> usize {
    match rhythm {
        Rhythm::Steps { rate, .. } => notes * 2 * rate.steps_per_bar() as usize,
        Rhythm::Hold => 0,
    }
}

/// [`bar_events`] into `events` (cleared first); allocates only when `events` is too small.
pub(crate) fn bar_events_into(
    rhythm: Rhythm,
    notes: &[u8],
    velocity: u8,
    events: &mut Vec<GridEvent>,
) {
    events.clear();
    let Rhythm::Steps {
        rate,
        gate_permille,
        accent,
    } = rhythm
    else {
        return;
    };
    let step = rate.ticks();
    let gate = gate_ticks(step, gate_permille);
    for i in 0..rate.steps_per_bar() {
        let on = i * step;
        let vel = match accent {
            Accent::OnBeat if on % TICKS_PER_BEAT == 0 => velocity.saturating_add(ACCENT_BOOST),
            _ => velocity,
        }
        .min(127);
        for &note in notes {
            events.push(GridEvent {
                tick: on,
                kind: GridKind::On,
                note,
                velocity: vel,
            });
            events.push(GridEvent {
                tick: on + gate,
                kind: GridKind::Off,
                note,
                velocity: 0,
            });
        }
    }
    // equal keys are equal events, so an unstable (in-place) sort gives the stable order
    events.sort_unstable_by_key(|e| (e.tick, e.kind, e.note));
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR_120: u64 = 2_000_000_000;

    fn steps(rate: Rate, gate_permille: u16, accent: Accent) -> Rhythm {
        Rhythm::Steps {
            rate,
            gate_permille,
            accent,
        }
    }

    fn times(rate: Rate, bar_len: u64) -> Vec<u64> {
        (0..rate.steps_per_bar())
            .map(|i| tick_time(0, bar_len, i * rate.ticks()))
            .collect()
    }

    #[test]
    fn every_rate_divides_the_bar_exactly() {
        for rate in Rate::ALL {
            assert_eq!(
                rate.ticks() * rate.steps_per_bar(),
                TICKS_PER_BAR,
                "{rate:?}"
            );
        }
        let ticks: Vec<u32> = Rate::ALL.iter().map(|r| r.ticks()).collect();
        assert_eq!(ticks, [1920, 960, 480, 320, 240, 160, 120, 80]);
    }

    #[test]
    fn sixteenths_at_120_bpm_are_multiples_of_125_ms() {
        let t = times(Rate::Sixteenth, BAR_120);
        assert_eq!(t.len(), 16);
        for (k, ns) in t.iter().enumerate() {
            assert_eq!(*ns, k as u64 * 125_000_000);
        }
    }

    #[test]
    fn eighth_triplets_at_120_bpm_floor_to_whole_nanoseconds() {
        let t = times(Rate::EighthTriplet, BAR_120);
        assert_eq!(t.len(), 12);
        assert_eq!(&t[..4], &[0, 166_666_666, 333_333_333, 500_000_000]);
        assert_eq!(t[6], 1_000_000_000);
    }

    #[test]
    fn sixteenth_triplets_give_24_steps_and_hit_beats_exactly() {
        let t = times(Rate::SixteenthTriplet, BAR_120);
        assert_eq!(t.len(), 24);
        for beat in 0..4 {
            assert_eq!(t[beat * 6], beat as u64 * 500_000_000);
        }
    }

    #[test]
    fn anchor_after_10000_bars_equals_n_times_bar_len() {
        for bar_len in [BAR_120, 1_999_999_999, 2_400_000_001] {
            let mut anchor = 0u64;
            for n in 1..=10_000u64 {
                anchor += bar_len;
                assert_eq!(anchor, n * bar_len);
                assert_eq!(tick_time(anchor, bar_len, 0), n * bar_len);
            }
            assert_eq!(tick_time(0, bar_len, TICKS_PER_BAR), bar_len);
        }
    }

    #[test]
    fn same_tick_gives_same_time_for_any_part() {
        assert_eq!(tick_time(7, BAR_120, 480), tick_time(7, BAR_120, 480));
        assert_eq!(tick_time(7, BAR_120, 480), 7 + 500_000_000);
    }

    #[test]
    fn gate_is_clamped_to_one_and_step_minus_one() {
        for rate in Rate::ALL {
            let step = rate.ticks();
            assert_eq!(gate_ticks(step, 0), 1, "{rate:?}");
            assert_eq!(gate_ticks(step, 1), 1, "{rate:?}");
            assert_eq!(gate_ticks(step, 999), step * 999 / 1000, "{rate:?}");
            assert!(gate_ticks(step, 999) < step, "{rate:?}");
            assert_eq!(gate_ticks(step, 1000), step - 1, "{rate:?}");
            assert_eq!(gate_ticks(step, u16::MAX), step - 1, "{rate:?}");
        }
        assert_eq!(gate_ticks(1920, 900), 1728);
        assert_eq!(gate_ticks(120, 500), 60);
    }

    #[test]
    fn off_follows_on_inside_the_step_for_all_rates_and_gates() {
        for rate in Rate::ALL {
            for gate in [0, 1, 500, 900, 999, 1000] {
                let ev = bar_events(steps(rate, gate, Accent::Flat), &[60], 100);
                assert_eq!(ev.len(), 2 * rate.steps_per_bar() as usize);
                for pair in ev.chunks(2) {
                    assert_eq!(pair[0].kind, GridKind::On);
                    assert_eq!(pair[1].kind, GridKind::Off);
                    assert!(pair[1].tick > pair[0].tick);
                    assert!(pair[1].tick < pair[0].tick + rate.ticks());
                }
                assert!(ev.last().unwrap().tick < TICKS_PER_BAR);
            }
        }
    }

    #[test]
    fn default_rhythm_is_one_chord_per_bar() {
        let ev = bar_events(Rhythm::default(), &[60, 64, 67], 90);
        assert_eq!(ev.len(), 6);
        assert!(ev[..3]
            .iter()
            .all(|e| e.kind == GridKind::On && e.tick == 0));
        assert!(ev[3..]
            .iter()
            .all(|e| e.kind == GridKind::Off && e.tick == 1728));
        assert_eq!(ev[0].velocity, 90);
    }

    #[test]
    fn hold_and_empty_notes_give_no_events() {
        assert!(bar_events(Rhythm::Hold, &[36], 100).is_empty());
        assert!(bar_events(Rhythm::default(), &[], 100).is_empty());
    }

    #[test]
    fn sixteenths_give_16_on_events_per_bar_spaced_by_120_ticks() {
        let ev = bar_events(steps(Rate::Sixteenth, 500, Accent::Flat), &[36], 100);
        let on: Vec<u32> = ev
            .iter()
            .filter(|e| e.kind == GridKind::On)
            .map(|e| e.tick)
            .collect();
        assert_eq!(on, (0..16).map(|i| i * 120).collect::<Vec<_>>());
    }

    #[test]
    fn triplet_rates_give_12_and_24_steps() {
        for (rate, n) in [(Rate::EighthTriplet, 12), (Rate::SixteenthTriplet, 24)] {
            let ev = bar_events(steps(rate, 500, Accent::Flat), &[36], 100);
            assert_eq!(ev.iter().filter(|e| e.kind == GridKind::On).count(), n);
        }
    }

    #[test]
    fn on_beat_accent_boosts_only_beat_starts_and_clamps() {
        let ev = bar_events(steps(Rate::Eighth, 500, Accent::OnBeat), &[36], 100);
        for e in ev.iter().filter(|e| e.kind == GridKind::On) {
            let expected = if e.tick % 480 == 0 { 120 } else { 100 };
            assert_eq!(e.velocity, expected, "tick {}", e.tick);
        }
        let ev = bar_events(steps(Rate::Quarter, 500, Accent::OnBeat), &[36], 120);
        assert!(ev
            .iter()
            .filter(|e| e.kind == GridKind::On)
            .all(|e| e.velocity == 127));
    }

    #[test]
    fn off_sorts_before_on_at_the_same_tick() {
        let ev = bar_events(steps(Rate::Sixteenth, 999, Accent::Flat), &[60, 64], 100);
        let sorted = ev
            .windows(2)
            .all(|w| (w[0].tick, w[0].kind) <= (w[1].tick, w[1].kind));
        assert!(sorted);
    }
}
