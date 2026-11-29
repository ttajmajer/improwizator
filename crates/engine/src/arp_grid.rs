//! Pure tick grid of the Arp part. No I/O, no clock.
//!
//! One bar of arpeggio on the shared tick grid of [`crate::grid`]: one note of `cycle` per step,
//! the step phase being a stateless function of `first_step` (the number of steps played before
//! this bar), so replacing the part mid-sequence needs no engine state.

use crate::grid::{
    gate_ticks, Accent, GridEvent, GridKind, Rate, Rhythm, ACCENT_BOOST, TICKS_PER_BEAT,
};

pub const MAX_RATCHET: u8 = 4;

/// Ticks of one repeat inside a step: the step split into `ratchet` (clamped to
/// 1..=[`MAX_RATCHET`]) equal parts, or the whole step when it does not divide evenly.
pub(crate) fn part_ticks(rate: Rate, ratchet: u8) -> u32 {
    let step = rate.ticks();
    let ratchet = u32::from(ratchet.clamp(1, MAX_RATCHET));
    if step.is_multiple_of(ratchet) {
        step / ratchet
    } else {
        step
    }
}

/// NOTE ON/OFF events of one bar of arpeggio, sorted by (tick, Off before On, note).
///
/// Step `i` of the bar plays `cycle[(first_step + i) % cycle.len()]`; the next bar of a
/// continuing arpeggio uses `first_step + rate.steps_per_bar()`. `ratchet` (clamped to
/// 1..=[`MAX_RATCHET`]) repeats the note inside the step in equal parts; when the step does not
/// divide evenly the ratchet is 1. The gate applies to each part and stays within `[1, part - 1]`.
/// `Hold` and an empty `cycle` give no events.
pub fn arp_bar_events(
    rhythm: Rhythm,
    cycle: &[u8],
    first_step: u64,
    ratchet: u8,
    velocity: u8,
) -> Vec<GridEvent> {
    let mut events = Vec::with_capacity(arp_event_count(rhythm, cycle.len(), ratchet));
    arp_bar_events_into(rhythm, cycle, first_step, ratchet, velocity, &mut events);
    events
}

/// Number of events [`arp_bar_events`] gives for a cycle of `cycle_len` notes.
pub(crate) fn arp_event_count(rhythm: Rhythm, cycle_len: usize, ratchet: u8) -> usize {
    match rhythm {
        Rhythm::Steps { rate, .. } if cycle_len > 0 => {
            2 * (rate.steps_per_bar() * (rate.ticks() / part_ticks(rate, ratchet))) as usize
        }
        _ => 0,
    }
}

/// [`arp_bar_events`] into `events` (cleared first); allocates only when `events` is too small.
pub(crate) fn arp_bar_events_into(
    rhythm: Rhythm,
    cycle: &[u8],
    first_step: u64,
    ratchet: u8,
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
    if cycle.is_empty() {
        return;
    }
    let step = rate.ticks();
    let part = part_ticks(rate, ratchet);
    let ratchet = step / part;
    let gate = gate_ticks(part, gate_permille);
    let len = cycle.len() as u64;
    for i in 0..rate.steps_per_bar() {
        let note = cycle[((first_step + u64::from(i)) % len) as usize];
        for r in 0..ratchet {
            let on = i * step + r * part;
            let vel = match accent {
                Accent::OnBeat if on.is_multiple_of(TICKS_PER_BEAT) => {
                    velocity.saturating_add(ACCENT_BOOST)
                }
                _ => velocity,
            }
            .min(127);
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
    use crate::grid::{Rate, TICKS_PER_BAR};

    fn steps(rate: Rate, gate_permille: u16, accent: Accent) -> Rhythm {
        Rhythm::Steps {
            rate,
            gate_permille,
            accent,
        }
    }

    fn flat(rate: Rate) -> Rhythm {
        steps(rate, 500, Accent::Flat)
    }

    fn ons(events: &[GridEvent]) -> Vec<&GridEvent> {
        events.iter().filter(|e| e.kind == GridKind::On).collect()
    }

    const CYCLE: [u8; 3] = [60, 64, 67];

    #[test]
    fn sixteenths_give_16_ons_every_120_ticks_with_cycle_notes() {
        let ev = arp_bar_events(flat(Rate::Sixteenth), &CYCLE, 0, 1, 90);
        let on = ons(&ev);
        assert_eq!(on.len(), 16);
        assert_eq!(ev.len(), 32);
        for (i, e) in on.iter().enumerate() {
            assert_eq!(e.tick, i as u32 * 120);
            assert_eq!(e.note, CYCLE[i % 3]);
            assert_eq!(e.velocity, 90);
        }
    }

    #[test]
    fn phase_continues_across_bars() {
        let rhythm = flat(Rate::Sixteenth);
        let cycle = [60u8, 62, 64, 65, 67];
        let mut played = Vec::new();
        for k in 0..3u64 {
            let ev = arp_bar_events(rhythm, &cycle, k * 16, 1, 100);
            played.extend(ons(&ev).iter().map(|e| e.note));
        }
        let expected: Vec<u8> = (0..48).map(|i| cycle[i % 5]).collect();
        assert_eq!(played, expected);
        let ev = arp_bar_events(rhythm, &cycle, 7, 1, 100);
        assert_eq!(ons(&ev)[0].note, cycle[7 % 5]);
    }

    #[test]
    fn off_precedes_next_on_and_gate_matches_gate_ticks() {
        for rate in Rate::ALL {
            for gate_permille in [0u16, 1, 500, 900, 999, 1000, u16::MAX] {
                for ratchet in 1..=4u8 {
                    let ev = arp_bar_events(
                        steps(rate, gate_permille, Accent::Flat),
                        &CYCLE,
                        0,
                        ratchet,
                        100,
                    );
                    let step = rate.ticks();
                    let r = if step % u32::from(ratchet) == 0 {
                        u32::from(ratchet)
                    } else {
                        1
                    };
                    let part = step / r;
                    let gate = gate_ticks(part, gate_permille);
                    let on = ons(&ev);
                    assert_eq!(on.len() as u32, rate.steps_per_bar() * r, "{rate:?}");
                    for (j, e) in on.iter().enumerate() {
                        assert_eq!(e.tick, j as u32 * part, "{rate:?} r{r}");
                        let off = ev
                            .iter()
                            .find(|o| o.kind == GridKind::Off && o.tick == e.tick + gate)
                            .unwrap();
                        assert_eq!(off.note, e.note);
                        assert!(gate >= 1 && gate < part);
                    }
                    let mut sorted = ev.clone();
                    sorted.sort_by_key(|e| (e.tick, e.kind, e.note));
                    assert_eq!(sorted, ev);
                }
            }
        }
    }

    #[test]
    fn triplet_rates_give_12_and_24_steps() {
        let a = arp_bar_events(flat(Rate::EighthTriplet), &CYCLE, 0, 1, 100);
        let b = arp_bar_events(flat(Rate::SixteenthTriplet), &CYCLE, 0, 1, 100);
        assert_eq!(ons(&a).len(), 12);
        assert_eq!(ons(&b).len(), 24);
        assert_eq!(ons(&b)[1].tick, 80);
    }

    #[test]
    fn ratchet_splits_step_evenly() {
        for (ratchet, parts) in [(2u8, 2usize), (3, 3), (4, 4)] {
            let ev = arp_bar_events(flat(Rate::Sixteenth), &CYCLE, 0, ratchet, 100);
            let on = ons(&ev);
            assert_eq!(on.len(), 16 * parts);
            let part = 120 / parts as u32;
            for (j, e) in on.iter().enumerate() {
                assert_eq!(e.tick, j as u32 * part);
                assert_eq!(e.note, CYCLE[(j / parts) % 3]);
            }
        }
        let ev = arp_bar_events(flat(Rate::SixteenthTriplet), &CYCLE, 0, 4, 100);
        assert_eq!(ons(&ev).len(), 24 * 4);
        let ev = arp_bar_events(flat(Rate::Sixteenth), &CYCLE, 0, 9, 100);
        assert_eq!(ons(&ev).len(), 16 * usize::from(MAX_RATCHET));
        let ev = arp_bar_events(flat(Rate::Sixteenth), &CYCLE, 0, 0, 100);
        assert_eq!(ons(&ev).len(), 16);
    }

    #[test]
    fn ratchet_not_dividing_the_step_gives_one() {
        // 1/4T = 320 ticks and 1/8T = 160 divide by 4, 1/16T = 80 too; 3 never divides a triplet
        // step of 320, 160 or 80
        for rate in [
            Rate::QuarterTriplet,
            Rate::EighthTriplet,
            Rate::SixteenthTriplet,
        ] {
            let ev = arp_bar_events(flat(rate), &CYCLE, 0, 3, 100);
            assert_eq!(ons(&ev).len() as u32, rate.steps_per_bar(), "{rate:?}");
        }
        let ev = arp_bar_events(flat(Rate::Sixteenth), &CYCLE, 0, 1, 100);
        assert_eq!(ons(&ev).len(), 16);
    }

    #[test]
    fn on_beat_accent_only_at_quarter_starts() {
        let ev = arp_bar_events(
            steps(Rate::Sixteenth, 500, Accent::OnBeat),
            &CYCLE,
            0,
            2,
            100,
        );
        for e in ons(&ev) {
            let expected = if e.tick % TICKS_PER_BEAT == 0 {
                120
            } else {
                100
            };
            assert_eq!(e.velocity, expected, "tick {}", e.tick);
        }
        let loud = arp_bar_events(steps(Rate::Quarter, 500, Accent::OnBeat), &CYCLE, 0, 1, 120);
        assert!(ons(&loud).iter().all(|e| e.velocity == 127));
    }

    #[test]
    fn hold_and_empty_cycle_give_no_events() {
        assert!(arp_bar_events(Rhythm::Hold, &CYCLE, 0, 1, 100).is_empty());
        assert!(arp_bar_events(flat(Rate::Sixteenth), &[], 0, 1, 100).is_empty());
    }

    #[test]
    fn all_events_fall_inside_the_bar() {
        for rate in Rate::ALL {
            let ev = arp_bar_events(steps(rate, u16::MAX, Accent::Flat), &CYCLE, 5, 4, 100);
            assert!(ev.iter().all(|e| e.tick < TICKS_PER_BAR));
        }
    }
}
