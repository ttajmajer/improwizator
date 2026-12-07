//! Engine tests of the Arp part on the virtual clock, 120 BPM (a bar is
//! exactly 2 s), tolerance 0: every time is compared as whole nanoseconds against the grid formula.

use impro_core::{
    next_direction, ArpConfig, ArpPattern, ArpRestart, PadConfig, PATTERN_1324, RND_DIRECTIONS,
};

use crate::clock::VirtualClock;
use crate::engine::{bar_duration, Action, ApplyAt, Cmd, Config, Engine, Timed};
use crate::engine_parts_tests::{
    assert_balanced, assert_ordered, at_time, chord_bass, mute, notes_at, offs, on_times, ons, pad,
    pad_chord, prog, replace, run_until, start, steps, t, BAR, MS,
};
use crate::grid::{bar_events, tick_time, GridKind, Rate, Rhythm};
use crate::parts::{ChordBars, PartId, PartNotes, PartSpec};
use crate::routes::{Route, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

fn arp_with(config: ArpConfig, rhythm: Rhythm) -> PartSpec {
    PartSpec {
        rhythm,
        ..PartSpec::arp(config)
    }
}

fn arp(rhythm: Rhythm) -> PartSpec {
    arp_with(ArpConfig::default(), rhythm)
}

fn free(rate: Rate) -> PartSpec {
    let config = ArpConfig {
        restart: ArpRestart::Free,
        ..ArpConfig::default()
    };
    arp_with(config, steps(rate, 500))
}

fn three() -> Vec<PartSpec> {
    vec![
        pad(steps(Rate::Bar, 900)),
        chord_bass(steps(Rate::Eighth, 500)),
        arp(steps(Rate::Sixteenth, 500)),
    ]
}

/// The arpeggio cycle of chord `index` of the progression `degrees` (C major triads).
fn cycle(config: ArpConfig, degrees: &[usize], index: usize) -> Vec<u8> {
    PartSpec::arp(config)
        .render(&prog(degrees))
        .unwrap()
        .remove(index)
}

/// What a bar of sixteenths plays when it starts `first_step` steps into `cycle`.
fn bar_notes(cycle: &[u8], first_step: usize) -> Vec<u8> {
    (0..16)
        .map(|i| cycle[(first_step + i) % cycle.len()])
        .collect()
}

/// Notes of the Arp NOTE ONs that start in bar `bar`.
fn arp_bar(events: &[Timed], bar: u64) -> Vec<u8> {
    ons(events, ARP_ROUTE)
        .into_iter()
        .filter(|o| o.0 / BAR == bar)
        .map(|o| o.1)
        .collect()
}

fn engine() -> (Engine, VirtualClock) {
    (Engine::new(Config::default()), VirtualClock::new())
}

#[test]
fn the_cycle_comes_from_the_pitch_classes_of_each_chord() {
    let config = ArpConfig::default();
    assert_eq!(cycle(config, &[0, 3, 4], 0), [60, 64, 67]);
    assert_eq!(cycle(config, &[0, 3, 4], 1), [60, 65, 69]);
    assert_eq!(cycle(config, &[0, 3, 4], 2), [62, 67, 71]);
}

#[test]
fn sixteenths_at_120_bpm_start_every_125_ms() {
    let (mut e, clock) = engine();
    let parts = vec![arp(steps(Rate::Sixteenth, 500))];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    let on = ons(&ev, ARP_ROUTE);
    assert_eq!(on.len(), 32);
    for (i, &(at, note, velocity)) in on.iter().enumerate() {
        let (bar, step) = (i as u64 / 16, i as u64 % 16);
        assert_eq!(at, bar * BAR + step * 125 * MS, "step {i}");
        assert_eq!(note, [60, 64, 67][step as usize % 3], "step {i}");
        assert_eq!(velocity, 100);
    }
    // gate 50% of 120 ticks = 60 ticks = 62.5 ms
    let off = offs(&ev, ARP_ROUTE);
    assert_eq!(off.len(), 32);
    for (&(on_at, ..), &(off_at, _)) in on.iter().zip(&off) {
        assert_eq!(off_at, on_at + 62_500_000);
    }
    assert!(ons(&ev, PAD_ROUTE).is_empty() && ons(&ev, BASS_ROUTE).is_empty());
    assert_ordered(&ev);
    assert_balanced(&ev);
}

#[test]
fn sixteenth_triplets_give_24_steps_on_the_grid() {
    let (mut e, clock) = engine();
    let parts = vec![arp(steps(Rate::SixteenthTriplet, 500))];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let times = on_times(&ev, ARP_ROUTE);
    assert_eq!(times.len(), 24);
    for (i, &at) in times.iter().enumerate() {
        assert_eq!(at, tick_time(0, BAR, 80 * i as u32));
    }
    assert_balanced(&ev);
}

#[test]
fn pad_bass_and_arp_in_the_same_tick_share_the_exact_instant() {
    let mut e = Engine::new(Config {
        bpm: 137.0,
        ..Config::default()
    });
    let clock = VirtualClock::new();
    let len = bar_duration(137.0).as_nanos() as u64;
    assert_ne!(len % 1920, 0, "a bar that does not divide into whole ticks");
    let mut ev = e.handle(t(0), start(three(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 2 * len - 1));
    for bar in 0..2u64 {
        let first = bar * len;
        let at = |tick| tick_time(first, len, tick);
        let (pad_t, bass_t, arp_t) = (
            on_times(&ev, PAD_ROUTE),
            on_times(&ev, BASS_ROUTE),
            on_times(&ev, ARP_ROUTE),
        );
        // the three parts start on the very same instant
        assert!(pad_t.contains(&first) && bass_t.contains(&first) && arp_t.contains(&first));
        for k in 0..8 {
            assert!(bass_t.contains(&at(240 * k)), "bass {k}");
        }
        for k in 0..16 {
            assert!(arp_t.contains(&at(120 * k)), "arp {k}");
        }
        // every eighth of the bass is also a sixteenth of the arp
        for &b in bass_t.iter().filter(|&&b| b >= first && b < first + len) {
            assert!(arp_t.contains(&b), "{b}");
        }
    }
    assert_ordered(&ev);
    assert_balanced(&ev);
}

#[test]
fn per_chord_restarts_the_cycle_at_every_chord_and_free_does_not() {
    let config = ArpConfig::default();
    let c = cycle(config, &[0, 3], 0);
    let f = cycle(config, &[0, 3], 1);
    for chord_bars in [ChordBars::One, ChordBars::Two] {
        for restart in [ArpRestart::PerChord, ArpRestart::Free] {
            let (mut e, clock) = engine();
            let part = arp_with(ArpConfig { restart, ..config }, steps(Rate::Sixteenth, 500));
            let mut ev = e.handle(t(0), start(vec![part], &[0, 3], chord_bars));
            ev.extend(run_until(&mut e, &clock, 6 * BAR - 1));
            for bar in 0..6u64 {
                let chord = (bar / chord_bars.bars()) % 2;
                let notes = if chord == 0 { &c } else { &f };
                // steps played since the cycle restarted
                let since = match restart {
                    ArpRestart::PerChord => bar % chord_bars.bars(),
                    ArpRestart::Free => bar,
                } as usize;
                assert_eq!(
                    arp_bar(&ev, bar),
                    bar_notes(notes, since * 16),
                    "{chord_bars:?} {restart:?} bar {bar}"
                );
            }
            assert_balanced(&ev);
        }
    }
}

#[test]
fn replace_next_bar_changes_all_three_parts_in_the_same_bar() {
    let (mut e, clock) = engine();
    let mut ev = e.handle(t(0), start(three(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    let cmd = replace(three(), &[4, 4], ChordBars::One, ApplyAt::NextBar);
    assert!(at_time(&mut e, &clock, 500 * MS, cmd).is_empty());
    assert!(e.state().pending_replace);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    assert!(e.state().pending_replace, "waits for the bar boundary");
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    assert!(!e.state().pending_replace);

    let config = ArpConfig::default();
    assert_eq!(arp_bar(&ev, 0), bar_notes(&cycle(config, &[0], 0), 0));
    assert_eq!(arp_bar(&ev, 1), bar_notes(&[62, 67, 71], 0));
    // all three parts switch at the very same instant, to the new chord (not F of the old bar 1)
    assert_eq!(notes_at(&ev, PAD_ROUTE, BAR), pad_chord(&[4], 0));
    assert_eq!(notes_at(&ev, BASS_ROUTE, BAR), [43]);
    assert_eq!(notes_at(&ev, ARP_ROUTE, BAR), [62]);
    assert_ordered(&ev);
    assert_balanced(&ev);
}

#[test]
fn replace_next_sequence_starts_the_cycle_from_zero_with_the_new_progression() {
    let (mut e, clock) = engine();
    let parts = || {
        vec![
            pad(steps(Rate::Bar, 900)),
            chord_bass(steps(Rate::Eighth, 500)),
            free(Rate::Sixteenth),
        ]
    };
    let mut ev = e.handle(t(0), start(parts(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    let cmd = replace(parts(), &[5, 1, 4], ChordBars::One, ApplyAt::NextSequence);
    assert!(at_time(&mut e, &clock, 500 * MS, cmd).is_empty());
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    assert!(e.state().pending_replace);
    ev.extend(run_until(&mut e, &clock, 5 * BAR - 1));
    assert!(!e.state().pending_replace);

    let config = ArpConfig::default();
    let (c, f) = (cycle(config, &[0, 3], 0), cycle(config, &[0, 3], 1));
    // the old progression keeps its free phase up to the loop
    assert_eq!(arp_bar(&ev, 0), bar_notes(&c, 0));
    assert_eq!(arp_bar(&ev, 1), bar_notes(&f, 16));
    // bar 2 is the start of the new sequence: A, D, G, counted from zero (the old phase would
    // be 32 steps in)
    for (bar, degree) in [(2u64, 0usize), (3, 1), (4, 2)] {
        let new = cycle(config, &[5, 1, 4], degree);
        let since = (bar - 2) as usize;
        assert_eq!(arp_bar(&ev, bar), bar_notes(&new, since * 16), "bar {bar}");
        assert_eq!(
            notes_at(&ev, ARP_ROUTE, bar * BAR)[0],
            new[since * 16 % new.len()]
        );
    }
    assert_eq!(notes_at(&ev, PAD_ROUTE, 2 * BAR), pad_chord(&[5, 1, 4], 0));
    assert_balanced(&ev);
}

#[test]
fn immediate_replace_retriggers_the_running_arp_step_and_keeps_the_phase() {
    let (mut e, clock) = engine();
    let parts = vec![arp(steps(Rate::Sixteenth, 500))];
    let mut ev = e.handle(t(0), start(parts.clone(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_050 * MS));
    // step 8 (1.0 s) plays C[8 % 3] = 67 until 1062.5 ms
    let cmd = replace(parts.clone(), &[4, 0], ChordBars::One, ApplyAt::Immediate);
    let moved = at_time(&mut e, &clock, 1_050 * MS, cmd);
    let now = 1_050 * MS;
    assert_eq!(offs(&moved, ARP_ROUTE), [(now, 67)]);
    assert_eq!(ons(&moved, ARP_ROUTE), [(now, 71, 100)], "G[8 % 3]");
    ev.extend(moved);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let after: Vec<(u64, u8)> = ons(&ev, ARP_ROUTE)
        .into_iter()
        .filter(|o| o.0 > now)
        .map(|o| (o.0, o.1))
        .collect();
    let g = [62, 67, 71];
    let expected: Vec<(u64, u8)> = (9..16).map(|i| (i as u64 * 125 * MS, g[i % 3])).collect();
    assert_eq!(after, expected);
    assert_balanced(&ev);

    // after the gate nothing sounds: no retrigger, the new cycle plays from the next step
    let (mut e, clock) = engine();
    let mut ev = e.handle(t(0), start(parts.clone(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_070 * MS));
    let cmd = replace(parts, &[4, 0], ChordBars::One, ApplyAt::Immediate);
    let moved = at_time(&mut e, &clock, 1_070 * MS, cmd);
    assert!(moved.is_empty(), "{moved:?}");
    ev.extend(run_until(&mut e, &clock, 1_200 * MS));
    assert_eq!(
        ons(&ev, ARP_ROUTE).last().copied(),
        Some((1_125 * MS, 62, 100))
    );
}

#[test]
fn mute_silences_the_arp_at_once_and_unmute_resumes_from_the_next_step() {
    let (mut e, clock) = engine();
    let parts = vec![arp(steps(Rate::Sixteenth, 500))];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_050 * MS));
    let muted = at_time(&mut e, &clock, 1_050 * MS, mute(PartId::Arp, true));
    assert_eq!(offs(&muted, ARP_ROUTE), [(1_050 * MS, 67)]);
    assert!(ons(&muted, ARP_ROUTE).is_empty());
    assert!(e.parts_state().parts[0].muted);
    ev.extend(muted);
    ev.extend(run_until(&mut e, &clock, 1_300 * MS));
    let unmuted = at_time(&mut e, &clock, 1_300 * MS, mute(PartId::Arp, false));
    assert!(
        unmuted.is_empty(),
        "a stepped part resumes at its next step"
    );
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let later: Vec<u64> = on_times(&ev, ARP_ROUTE)
        .into_iter()
        .filter(|&at| at > 1_000 * MS)
        .collect();
    assert_eq!(
        later,
        [1_375 * MS, 1_500 * MS, 1_625 * MS, 1_750 * MS, 1_875 * MS]
    );
    assert_balanced(&ev);
}

#[test]
fn route_change_releases_the_old_route_and_the_next_steps_use_the_new_one() {
    let new = Route::new(0, 9);
    let (mut e, clock) = engine();
    let parts = vec![arp(steps(Rate::Sixteenth, 500))];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_050 * MS));
    let cmd = Cmd::SetRoute {
        part: PartId::Arp,
        route: new,
    };
    let moved = at_time(&mut e, &clock, 1_050 * MS, cmd);
    assert_eq!(offs(&moved, ARP_ROUTE), [(1_050 * MS, 67)]);
    assert!(moved
        .iter()
        .any(|m| m.action == Action::ChannelNotesOff { route: ARP_ROUTE }));
    assert!(ons(&moved, new).is_empty());
    assert_eq!(e.parts_state().parts[0].route, new);
    ev.extend(moved);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    assert_eq!(on_times(&ev, new).first(), Some(&(1_125 * MS)));
    assert!(on_times(&ev, ARP_ROUTE).iter().all(|&at| at <= 1_000 * MS));
    assert_balanced(&ev);
}

#[test]
fn a_route_taken_by_another_part_is_refused() {
    let (mut e, clock) = engine();
    e.handle(t(0), start(three(), &[0], ChordBars::One));
    run_until(&mut e, &clock, 100 * MS);
    for route in [PAD_ROUTE, BASS_ROUTE, Route::new(2, 16)] {
        let cmd = Cmd::SetRoute {
            part: PartId::Arp,
            route,
        };
        assert!(at_time(&mut e, &clock, 100 * MS, cmd).is_empty());
    }
    assert_eq!(e.parts_state().rejected, 3);
    assert_eq!(e.parts_state().parts[2].route, ARP_ROUTE);
    // two parts on one (port, channel) never start
    let mut clash = three();
    clash[2].route = PAD_ROUTE;
    e.handle(t(200 * MS), start(clash, &[0], ChordBars::One));
    assert_eq!(e.parts_state().rejected, 4);
}

#[test]
fn velocity_applies_to_the_next_notes_only() {
    let (mut e, clock) = engine();
    let parts = vec![arp(steps(Rate::Sixteenth, 500))];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_050 * MS));
    let cmd = Cmd::SetVelocity {
        part: PartId::Arp,
        velocity: 50,
    };
    assert!(
        at_time(&mut e, &clock, 1_050 * MS, cmd).is_empty(),
        "no retrigger"
    );
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    for (at, _, velocity) in ons(&ev, ARP_ROUTE) {
        assert_eq!(velocity, if at <= 1_000 * MS { 100 } else { 50 }, "{at}");
    }
    let cmd = Cmd::SetVelocity {
        part: PartId::Arp,
        velocity: 0,
    };
    at_time(&mut e, &clock, BAR, cmd);
    assert_eq!(e.parts_state().parts[0].velocity, 1, "clamped to 1");
}

#[test]
fn hold_is_refused_for_the_arp_and_counted() {
    let (mut e, clock) = engine();
    let hold = vec![pad(Rhythm::default()), arp(Rhythm::Hold)];
    assert!(e
        .handle(t(0), start(hold.clone(), &[0], ChordBars::One))
        .is_empty());
    assert!(!e.state().playing);
    assert_eq!(e.parts_state().rejected, 1);
    assert!(e
        .handle(t(0), start(vec![arp(Rhythm::Hold)], &[0], ChordBars::One))
        .is_empty());
    assert_eq!(e.parts_state().rejected, 2);

    // a refused replacement leaves the running plan and the queue alone
    let mut ev = e.handle(t(0), start(three(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 200 * MS));
    let cmd = replace(hold, &[4], ChordBars::One, ApplyAt::NextBar);
    assert!(at_time(&mut e, &clock, 200 * MS, cmd).is_empty());
    assert!(!e.state().pending_replace);
    assert_eq!(e.parts_state().rejected, 3);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    assert_eq!(arp_bar(&ev, 0), bar_notes(&[60, 64, 67], 0));

    // an Arp spec whose notes are of another part is inconsistent too
    let mut mismatch = arp(Rhythm::default());
    mismatch.notes = PartNotes::Pad(PadConfig::default());
    e.handle(t(300 * MS), start(vec![mismatch], &[0], ChordBars::One));
    assert_eq!(e.parts_state().rejected, 4);
}

#[test]
fn the_gate_stays_between_one_tick_and_the_part_minus_one_tick() {
    for rate in [
        Rate::Quarter,
        Rate::Eighth,
        Rate::Sixteenth,
        Rate::SixteenthTriplet,
    ] {
        for ratchet in 1..=4u8 {
            for gate_permille in [0u16, 1, 500, 999, 1000, u16::MAX] {
                let config = ArpConfig {
                    ratchet,
                    ..ArpConfig::default()
                };
                let (mut e, clock) = engine();
                let parts = vec![arp_with(config, steps(rate, gate_permille))];
                let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
                ev.extend(run_until(&mut e, &clock, BAR - 1));
                let r = if rate.ticks() % u32::from(ratchet) == 0 {
                    u32::from(ratchet)
                } else {
                    1
                };
                let part = rate.ticks() / r;
                let events: Vec<&Timed> = ev
                    .iter()
                    .filter(|m| matches!(m.action, Action::NoteOn { .. } | Action::NoteOff { .. }))
                    .collect();
                assert_eq!(events.len() as u32, 2 * rate.steps_per_bar() * r);
                for (n, pair) in events.chunks(2).enumerate() {
                    let base = n as u32 * part;
                    let case = format!("{rate:?} r{ratchet} gate {gate_permille} part {n}");
                    assert!(matches!(pair[0].action, Action::NoteOn { .. }), "{case}");
                    assert!(matches!(pair[1].action, Action::NoteOff { .. }), "{case}");
                    assert_eq!(pair[0].at, t(tick_time(0, BAR, base)), "{case}");
                    assert!(pair[1].at >= t(tick_time(0, BAR, base + 1)), "{case}");
                    assert!(
                        pair[1].at <= t(tick_time(0, BAR, base + part - 1)),
                        "{case}"
                    );
                }
                assert_balanced(&ev);
            }
        }
    }
}

#[test]
fn ratchet_splits_the_step_and_repeats_the_note() {
    for (rate, ratchet, per_step) in [
        (Rate::Sixteenth, 2u8, 2u32),
        (Rate::Sixteenth, 3, 3),
        (Rate::Sixteenth, 4, 4),
        (Rate::SixteenthTriplet, 4, 4),
        // 160 ticks do not divide by 3: no ratchet
        (Rate::EighthTriplet, 3, 1),
    ] {
        let config = ArpConfig {
            ratchet,
            ..ArpConfig::default()
        };
        let (mut e, clock) = engine();
        let parts = vec![arp_with(config, steps(rate, 500))];
        let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
        ev.extend(run_until(&mut e, &clock, BAR - 1));
        let on = ons(&ev, ARP_ROUTE);
        assert_eq!(on.len() as u32, rate.steps_per_bar() * per_step, "{rate:?}");
        let part = rate.ticks() / per_step;
        for (n, &(at, note, _)) in on.iter().enumerate() {
            assert_eq!(
                at,
                tick_time(0, BAR, n as u32 * part),
                "{rate:?} r{ratchet}"
            );
            assert_eq!(note, [60, 64, 67][(n / per_step as usize) % 3]);
        }
        assert_balanced(&ev);
    }
}

#[test]
fn parts_state_lists_the_arp_after_pad_and_bass_with_its_cycle() {
    let (mut e, clock) = engine();
    let mut parts = three();
    parts.reverse();
    parts[0].velocity = 80;
    let mut ev = e.handle(t(0), start(parts, &[0, 3], ChordBars::One));
    let state = e.parts_state();
    let ids: Vec<PartId> = state.parts.iter().map(|p| p.id).collect();
    assert_eq!(ids, [PartId::Pad, PartId::Bass, PartId::Arp]);
    let arp_state = &state.parts[2];
    assert_eq!(arp_state.route, ARP_ROUTE);
    assert_eq!(arp_state.notes, [60, 64, 67]);
    assert_eq!(arp_state.velocity, 80);
    assert_eq!(arp_state.rhythm, steps(Rate::Sixteenth, 500));
    ev.extend(run_until(&mut e, &clock, BAR));
    assert_eq!(e.parts_state().parts[2].notes, [60, 65, 69], "F at bar 1");
    e.handle(t(BAR), Cmd::Stop);
    assert_eq!(e.parts_state().parts, []);
}

#[test]
fn stop_after_arp_notes_releases_every_one() {
    let (mut e, clock) = engine();
    let config = ArpConfig {
        pattern: ArpPattern::Random,
        ratchet: 4,
        ..ArpConfig::default()
    };
    let parts = vec![arp_with(config, steps(Rate::Sixteenth, 900))];
    let mut ev = e.handle(t(0), start(parts, &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_010 * MS));
    ev.extend(e.handle(t(1_010 * MS), Cmd::Stop));
    assert_eq!(e.next_deadline(), None);
    assert!(assert_balanced(&ev).values().all(|&sounding| !sounding));
}

/// Pad and Bass without an Arp play exactly what the grid says (independent reconstruction from
/// `bar_events` and `tick_time`), so adding the third part changed nothing for them.
#[test]
fn pad_and_bass_without_an_arp_follow_the_grid_formula_exactly() {
    let (mut e, clock) = engine();
    let parts = || {
        vec![
            pad(steps(Rate::Bar, 900)),
            chord_bass(steps(Rate::Eighth, 500)),
        ]
    };
    let mut actual = e.handle(t(0), start(parts(), &[0, 3, 4], ChordBars::One));
    actual.extend(run_until(&mut e, &clock, 4 * BAR - 1));

    let mut expected: Vec<(u64, u8, usize, Action)> = Vec::new();
    for bar in 0..4u64 {
        let index = (bar % 3) as usize;
        let degrees = [0, 3, 4];
        let notes = [
            (pad_chord(&degrees, index), steps(Rate::Bar, 900), PAD_ROUTE),
            (
                vec![[36u8, 41, 43][index]],
                steps(Rate::Eighth, 500),
                BASS_ROUTE,
            ),
        ];
        for (part, (chord, rhythm, route)) in notes.into_iter().enumerate() {
            for ev in bar_events(rhythm, &chord, 100) {
                let at = tick_time(bar * BAR, BAR, ev.tick);
                let (rank, action) = match ev.kind {
                    GridKind::On => (
                        1,
                        Action::NoteOn {
                            route,
                            note: ev.note,
                            velocity: ev.velocity,
                        },
                    ),
                    GridKind::Off => (
                        0,
                        Action::NoteOff {
                            route,
                            note: ev.note,
                        },
                    ),
                };
                expected.push((at, rank, part, action));
            }
        }
    }
    expected.sort_by_key(|&(at, rank, part, action)| {
        let note = match action {
            Action::NoteOn { note, .. } | Action::NoteOff { note, .. } => note,
            _ => 0,
        };
        (at, rank, part, note)
    });
    let expected: Vec<Timed> = expected
        .into_iter()
        .map(|(at, _, _, action)| Timed { at: t(at), action })
        .collect();
    assert_eq!(actual, expected);
}

fn rnd_arp(pattern: ArpPattern) -> PartSpec {
    let config = ArpConfig {
        pattern,
        octaves: 2,
        rnd_dir: true,
        ..ArpConfig::default()
    };
    arp_with(config, steps(Rate::Sixteenth, 500))
}

/// Directions (indices into `RND_DIRECTIONS`) of chords `0..n` after a start: the chosen
/// pattern first, then a draw at every chord change.
fn directions(spec: &PartSpec, degrees: &[usize], n: u64) -> Vec<Option<u8>> {
    let PartNotes::Arp(config) = spec.notes else {
        unreachable!()
    };
    let (_, seed) = spec.render_directions(&prog(degrees)).unwrap();
    let base = RND_DIRECTIONS
        .iter()
        .position(|&p| p == config.pattern)
        .map(|d| d as u8);
    let mut dirs = vec![None];
    for ordinal in 1..n {
        let prev = dirs.last().copied().flatten().or(base);
        dirs.push(Some(next_direction(seed, ordinal, prev)));
    }
    dirs
}

/// The cycle chord `index` plays in direction `dir` (`None` = the chosen pattern).
fn dir_cycle(spec: &PartSpec, degrees: &[usize], index: usize, dir: Option<u8>) -> Vec<u8> {
    let PartNotes::Arp(config) = spec.notes else {
        unreachable!()
    };
    let pattern = dir.map_or(config.pattern, |d| RND_DIRECTIONS[usize::from(d)]);
    cycle(
        ArpConfig {
            pattern,
            rnd_dir: false,
            ..config
        },
        degrees,
        index,
    )
}

#[test]
fn random_direction_draws_a_new_direction_at_every_chord_change() {
    let degrees = [0, 3, 4, 5];
    for pattern in [ArpPattern::Up, ArpPattern::UpDown, ArpPattern::Random] {
        let spec = rnd_arp(pattern);
        let (mut e, clock) = engine();
        let mut ev = e.handle(t(0), start(vec![spec], &degrees, ChordBars::One));
        ev.extend(run_until(&mut e, &clock, 24 * BAR - 1));
        let dirs = directions(&spec, &degrees, 24);
        assert_eq!(dirs[0], None, "the first chord plays the chosen pattern");
        for pair in dirs[1..].windows(2) {
            assert_ne!(pair[0], pair[1], "{pattern:?}: the same direction twice");
        }
        let mut changed = false;
        for (bar, &dir) in dirs.iter().enumerate() {
            let index = bar % degrees.len();
            let expected = bar_notes(&dir_cycle(&spec, &degrees, index, dir), 0);
            assert_eq!(arp_bar(&ev, bar as u64), expected, "{pattern:?} bar {bar}");
            changed |= expected != bar_notes(&dir_cycle(&spec, &degrees, index, None), 0);
        }
        assert!(
            changed,
            "{pattern:?}: the direction never changed the notes"
        );
        assert_ordered(&ev);
        assert_balanced(&ev);
    }
}

#[test]
fn random_direction_holds_for_the_whole_chord_and_restarts_with_start() {
    let degrees = [0];
    let spec = rnd_arp(ArpPattern::Down);
    let (mut e, clock) = engine();
    let mut ev = e.handle(t(0), start(vec![spec], &degrees, ChordBars::Two));
    ev.extend(run_until(&mut e, &clock, 12 * BAR - 1));
    // a progression of one chord still changes direction at every chord (every 2 bars)
    let dirs = directions(&spec, &degrees, 6);
    for bar in 0..12u64 {
        let dir = dirs[bar as usize / 2];
        let cycle = dir_cycle(&spec, &degrees, 0, dir);
        let first = (bar as usize % 2) * 16;
        assert_eq!(arp_bar(&ev, bar), bar_notes(&cycle, first), "bar {bar}");
    }
    assert_balanced(&ev);
    // a new start plays the chosen pattern again and draws the same directions
    let mut again = e.handle(t(12 * BAR), start(vec![spec], &degrees, ChordBars::Two));
    again.extend(run_until(&mut e, &clock, 24 * BAR - 1));
    let shifted: Vec<Timed> = again
        .iter()
        .map(|e| Timed {
            at: e.at - t(12 * BAR),
            ..*e
        })
        .collect();
    for bar in 0..12 {
        assert_eq!(arp_bar(&shifted, bar), arp_bar(&ev, bar), "bar {bar}");
    }
}

#[test]
fn random_direction_is_deterministic() {
    let parts = vec![
        pad(steps(Rate::Bar, 900)),
        rnd_arp(ArpPattern::custom(&PATTERN_1324)),
    ];
    let run = || {
        let (mut e, clock) = engine();
        let mut ev = e.handle(t(0), start(parts.clone(), &[0, 3, 4], ChordBars::One));
        ev.extend(run_until(&mut e, &clock, 16 * BAR - 1));
        ev
    };
    assert_eq!(run(), run());
}

#[test]
fn without_random_direction_every_chord_plays_the_chosen_pattern() {
    let degrees = [0, 3, 4, 5];
    let config = ArpConfig {
        pattern: ArpPattern::UpDown,
        octaves: 2,
        ..ArpConfig::default()
    };
    let spec = arp_with(config, steps(Rate::Sixteenth, 500));
    assert!(spec.render_directions(&prog(&degrees)).is_none());
    let (mut e, clock) = engine();
    let mut ev = e.handle(t(0), start(vec![spec], &degrees, ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 12 * BAR - 1));
    for bar in 0..12u64 {
        let index = bar as usize % degrees.len();
        assert_eq!(
            arp_bar(&ev, bar),
            bar_notes(&cycle(config, &degrees, index), 0)
        );
    }
}
