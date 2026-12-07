//! Tests of manual chord change ([`Cmd::SetManual`], [`Cmd::QueueChord`], [`Cmd::NextChord`]) on
//! the virtual clock, 120 BPM (a bar is exactly 2 s), tolerance 0.

use impro_core::ArpConfig;

use crate::clock::{Clock, VirtualClock};
use crate::engine::{Action, ApplyAt, Cmd, Config, Engine, Timed};
use crate::engine_parts_tests::{
    assert_balanced, assert_ordered, at_time, bass, chord_bass, notes_at, ons, pad, pad_chord,
    replace, run_until, start, steps, BAR, MS,
};
use crate::grid::{Rate, Rhythm};
use crate::parts::{ChordBars, PartSpec};
use crate::routes::{ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

const DEGREES: [usize; 4] = [0, 3, 4, 5];

fn arp(rhythm: Rhythm) -> PartSpec {
    PartSpec {
        rhythm,
        ..PartSpec::arp(ArpConfig::default())
    }
}

/// Pad once a bar, bass on the chord root in eighths, arp in sixteenths (restart per chord).
fn three() -> Vec<PartSpec> {
    vec![
        pad(steps(Rate::Bar, 900)),
        chord_bass(steps(Rate::Eighth, 500)),
        arp(steps(Rate::Sixteenth, 500)),
    ]
}

fn sorted(mut notes: Vec<u8>) -> Vec<u8> {
    notes.sort_unstable();
    notes
}

/// Pad chord that sounds at the start of bar `bar`.
fn pad_at(events: &[Timed], bar: u64) -> Vec<u8> {
    sorted(notes_at(events, PAD_ROUTE, bar * BAR))
}

fn chord(index: usize) -> Vec<u8> {
    sorted(pad_chord(&DEGREES, index))
}

/// Events of bar `bar`, shifted to start at 0.
fn bar_slice(events: &[Timed], bar: u64) -> Vec<Timed> {
    let (from, to) = (bar * BAR, (bar + 1) * BAR);
    events
        .iter()
        .filter(|e| {
            let at = e.at.as_nanos() as u64;
            (from..to).contains(&at)
        })
        .map(|e| Timed {
            at: e.at - std::time::Duration::from_nanos(from),
            ..*e
        })
        .collect()
}

fn manual_engine(
    parts: Vec<PartSpec>,
    chord_bars: ChordBars,
) -> (Engine, VirtualClock, Vec<Timed>) {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let mut ev = e.handle(clock.now(), Cmd::SetManual(true));
    assert!(ev.is_empty());
    ev.extend(e.handle(clock.now(), start(parts, &DEGREES, chord_bars)));
    (e, clock, ev)
}

#[test]
fn manual_holds_chord_0_and_every_part_loops_it() {
    let clock = VirtualClock::new();
    let mut auto = Engine::new(Config::default());
    let mut reference = auto.handle(clock.now(), start(three(), &DEGREES, ChordBars::One));
    reference.extend(run_until(&mut auto, &clock, BAR - 1));
    let first_bar = bar_slice(&reference, 0);

    let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, 6 * BAR - 1));
    for bar in 0..6 {
        assert_eq!(bar_slice(&ev, bar), first_bar, "bar {bar}");
    }
    let state = e.state();
    assert_eq!((state.bar, state.chord_index), (5, 0));
    assert!(state.manual);
    assert_eq!(state.queued_chord, None);
    let bass_roots: Vec<u8> = ons(&ev, BASS_ROUTE).iter().map(|o| o.1).collect();
    assert!(bass_roots.iter().all(|&n| n == bass_roots[0]));
    assert!(!ons(&ev, ARP_ROUTE).is_empty());
}

#[test]
fn held_hold_pad_never_retriggers() {
    let parts = vec![pad(Rhythm::Hold), bass(Rhythm::Hold)];
    let (mut e, clock, mut ev) = manual_engine(parts, ChordBars::One);
    ev.extend(run_until(&mut e, &clock, 8 * BAR));
    assert_eq!(
        sorted(ons(&ev, PAD_ROUTE).iter().map(|o| o.1).collect()),
        chord(0)
    );
    assert_eq!(ons(&ev, BASS_ROUTE).len(), 1);
}

#[test]
fn queued_chord_starts_exactly_at_the_next_bar() {
    let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, BAR + 500 * MS));
    ev.extend(at_time(&mut e, &clock, BAR + 500 * MS, Cmd::QueueChord(2)));
    assert_eq!(e.state().queued_chord, Some(2));
    assert_eq!(e.state().chord_index, 0);
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    assert_eq!(e.state().chord_index, 0);
    ev.extend(run_until(&mut e, &clock, 5 * BAR));
    assert_eq!(pad_at(&ev, 1), chord(0));
    for bar in 2..=5 {
        assert_eq!(pad_at(&ev, bar), chord(2), "bar {bar}");
    }
    let state = e.state();
    assert_eq!((state.chord_index, state.queued_chord), (2, None));
    // nothing of chord 0 starts after the jump
    let c0 = chord(0);
    let c2 = chord(2);
    assert!(ons(&ev, PAD_ROUTE)
        .iter()
        .filter(|o| o.0 >= 2 * BAR)
        .all(|o| c2.contains(&o.1)));
    assert!(ons(&ev, PAD_ROUTE)
        .iter()
        .filter(|o| o.0 < 2 * BAR)
        .all(|o| c0.contains(&o.1)));
}

#[test]
fn a_jump_is_quantised_to_the_bar_also_with_longer_chords() {
    for chord_bars in [ChordBars::Two, ChordBars::Four] {
        let (mut e, clock, mut ev) = manual_engine(three(), chord_bars);
        ev.extend(run_until(&mut e, &clock, 700 * MS));
        ev.extend(at_time(&mut e, &clock, 700 * MS, Cmd::QueueChord(3)));
        ev.extend(run_until(&mut e, &clock, 6 * BAR));
        assert_eq!(pad_at(&ev, 0), chord(0));
        for bar in 1..=6 {
            assert_eq!(pad_at(&ev, bar), chord(3), "{chord_bars:?} bar {bar}");
        }
    }
}

#[test]
fn a_command_on_a_due_bar_start_jumps_at_the_bar_after() {
    let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    // the bar start at BAR is due but not polled yet: it still plays the held chord
    ev.extend(at_time(&mut e, &clock, BAR, Cmd::QueueChord(1)));
    ev.extend(run_until(&mut e, &clock, 2 * BAR));
    assert_eq!(pad_at(&ev, 1), chord(0));
    assert_eq!(pad_at(&ev, 2), chord(1));
}

#[test]
fn next_chord_walks_the_slots_and_wraps() {
    let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
    let mut seen = vec![e.state().chord_index];
    for bar in 0..6u64 {
        ev.extend(at_time(
            &mut e,
            &clock,
            bar * BAR + 300 * MS,
            Cmd::NextChord,
        ));
        ev.extend(run_until(&mut e, &clock, (bar + 1) * BAR));
        seen.push(e.state().chord_index);
    }
    assert_eq!(seen, [0, 1, 2, 3, 0, 1, 2]);
    for bar in 0..=6u64 {
        assert_eq!(pad_at(&ev, bar), chord(seen[bar as usize]), "bar {bar}");
    }
}

#[test]
fn several_requests_in_one_bar_the_last_wins_and_next_moves_further() {
    let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
    for (ms, cmd) in [
        (100, Cmd::QueueChord(3)),
        (200, Cmd::QueueChord(1)),
        (300, Cmd::NextChord),
        (400, Cmd::NextChord),
    ] {
        ev.extend(at_time(&mut e, &clock, ms * MS, cmd));
    }
    assert_eq!(e.state().queued_chord, Some(3));
    ev.extend(run_until(&mut e, &clock, BAR));
    assert_eq!(e.state().chord_index, 3);
    // three NEXT in one bar from the held chord 3: 0, 1, 2
    for ms in [100, 200, 300] {
        ev.extend(at_time(&mut e, &clock, BAR + ms * MS, Cmd::NextChord));
    }
    ev.extend(run_until(&mut e, &clock, 2 * BAR));
    assert_eq!(e.state().chord_index, 2);
    assert_eq!(pad_at(&ev, 1), chord(3));
    assert_eq!(pad_at(&ev, 2), chord(2));
}

#[test]
fn requests_are_ignored_in_auto_mode_when_stopped_and_past_the_progression() {
    let clock = VirtualClock::new();
    let mut plain = Engine::new(Config::default());
    let mut reference = plain.handle(clock.now(), start(three(), &DEGREES, ChordBars::One));
    reference.extend(run_until(&mut plain, &clock, 4 * BAR));

    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    assert!(e.handle(clock.now(), Cmd::QueueChord(1)).is_empty());
    assert!(e.handle(clock.now(), Cmd::NextChord).is_empty());
    let mut ev = e.handle(clock.now(), start(three(), &DEGREES, ChordBars::One));
    ev.extend(at_time(&mut e, &clock, 500 * MS, Cmd::QueueChord(3)));
    ev.extend(at_time(&mut e, &clock, 600 * MS, Cmd::NextChord));
    assert_eq!(e.state().queued_chord, None);
    ev.extend(run_until(&mut e, &clock, 4 * BAR));
    assert_eq!(ev, reference);

    let (mut e, clock, _) = manual_engine(three(), ChordBars::One);
    at_time(&mut e, &clock, 500 * MS, Cmd::QueueChord(4));
    at_time(&mut e, &clock, 600 * MS, Cmd::QueueChord(255));
    assert_eq!(e.state().queued_chord, None);
    run_until(&mut e, &clock, BAR);
    assert_eq!(e.state().chord_index, 0);
}

#[test]
fn turning_manual_on_holds_the_sounding_chord() {
    for (chord_bars, bar, held) in [(ChordBars::One, 2, 2), (ChordBars::Two, 3, 1)] {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(clock.now(), start(three(), &DEGREES, chord_bars));
        let now = bar * BAR + 900 * MS;
        ev.extend(run_until(&mut e, &clock, now));
        assert_eq!(e.state().chord_index, held);
        ev.extend(at_time(&mut e, &clock, now, Cmd::SetManual(true)));
        ev.extend(run_until(&mut e, &clock, (bar + 6) * BAR));
        for b in bar..=bar + 6 {
            assert_eq!(pad_at(&ev, b), chord(held), "{chord_bars:?} bar {b}");
        }
        assert!(e.state().manual);
    }
}

#[test]
fn turning_manual_off_drops_the_queued_jump() {
    let (mut e, clock, _) = manual_engine(three(), ChordBars::One);
    at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(2));
    at_time(&mut e, &clock, 400 * MS, Cmd::SetManual(false));
    let state = e.state();
    assert!(!state.manual);
    assert_eq!(state.queued_chord, None);
}

#[test]
fn stop_clears_the_cursor_and_start_begins_at_chord_0() {
    let (mut e, clock, _) = manual_engine(three(), ChordBars::One);
    at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(2));
    run_until(&mut e, &clock, 2 * BAR);
    assert_eq!(e.state().chord_index, 2);
    at_time(&mut e, &clock, 2 * BAR + 100 * MS, Cmd::NextChord);
    let ev = at_time(&mut e, &clock, 2 * BAR + 200 * MS, Cmd::Stop);
    assert!(ev
        .iter()
        .any(|t| t.action == Action::AllNotesOff { port: None }));
    let state = e.state();
    assert!(state.manual, "the mode survives Stop");
    assert_eq!(
        (state.playing, state.chord_index, state.queued_chord),
        (false, 0, None)
    );

    let base = 10 * BAR;
    let ev = at_time(
        &mut e,
        &clock,
        base,
        start(three(), &DEGREES, ChordBars::One),
    );
    assert_eq!(sorted(notes_at(&ev, PAD_ROUTE, base)), chord(0));
    let ev = run_until(&mut e, &clock, base + 3 * BAR);
    assert_eq!(sorted(notes_at(&ev, PAD_ROUTE, base + 3 * BAR)), chord(0));
    assert_eq!(e.state().chord_index, 0);

    // a start at a host bar also begins with chord 0
    let ev = at_time(
        &mut e,
        &clock,
        base + 3 * BAR + 500 * MS,
        Cmd::StartPartsAt {
            parts: three(),
            progression: crate::engine_parts_tests::prog(&DEGREES),
            chord_bars: ChordBars::One,
            first_bar: 7,
        },
    );
    assert_eq!(
        sorted(notes_at(&ev, PAD_ROUTE, base + 3 * BAR + 500 * MS)),
        chord(0)
    );
    let state = e.state();
    assert_eq!((state.bar, state.chord_index), (7, 0));
}

#[test]
fn a_restart_drops_the_queued_jump() {
    let (mut e, clock, _) = manual_engine(three(), ChordBars::One);
    at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(3));
    at_time(
        &mut e,
        &clock,
        400 * MS,
        start(three(), &DEGREES, ChordBars::One),
    );
    assert_eq!(e.state().queued_chord, None);
    run_until(&mut e, &clock, 400 * MS + BAR);
    assert_eq!(e.state().chord_index, 0);
}

#[test]
fn every_note_on_gets_its_note_off_across_jumps() {
    let part_sets = [
        three(),
        vec![
            pad(Rhythm::Hold),
            chord_bass(Rhythm::Hold),
            arp(steps(Rate::Sixteenth, 900)),
        ],
        vec![
            pad(steps(Rate::EighthTriplet, 999)),
            chord_bass(steps(Rate::Half, 999)),
        ],
    ];
    let cmds = |i: u64| match i % 5 {
        0 => Cmd::NextChord,
        1 => Cmd::QueueChord((i % 4) as u8),
        2 => Cmd::QueueChord(0),
        3 => Cmd::NextChord,
        _ => Cmd::QueueChord(((i * 7) % 4) as u8),
    };
    for parts in part_sets {
        for chord_bars in [ChordBars::One, ChordBars::Two] {
            let (mut e, clock, mut ev) = manual_engine(parts.clone(), chord_bars);
            for i in 0..40u64 {
                // just before, on (not polled yet) and after the bar line, and in the middle
                let at = i * BAR + [BAR - 1, 0, 1, BAR / 2][(i % 4) as usize];
                ev.extend(run_until(&mut e, &clock, at.saturating_sub(1)));
                ev.extend(at_time(&mut e, &clock, at, cmds(i)));
            }
            ev.extend(run_until(&mut e, &clock, 45 * BAR));
            assert_ordered(&ev);
            let sounding = assert_balanced(&ev);
            // only the notes of the current bar may still sound, and Stop ends them
            let held = e.state().chord_index;
            for (&(route, note), &on) in &sounding {
                if on && route == PAD_ROUTE {
                    assert!(pad_chord(&DEGREES, held).contains(&note), "{note}");
                }
            }
            ev.extend(at_time(&mut e, &clock, 45 * BAR + 1, Cmd::Stop));
            assert!(matches!(
                ev.last().map(|t| t.action),
                Some(Action::AllNotesOff { port: None })
            ));
        }
    }
}

/// Events of `route` in bar `bar`, shifted to start at 0.
fn route_bar(events: &[Timed], route: crate::routes::Route, bar: u64) -> Vec<Timed> {
    bar_slice(events, bar)
        .into_iter()
        .filter(|e| match e.action {
            Action::NoteOn { route: r, .. } | Action::NoteOff { route: r, .. } => r == route,
            _ => false,
        })
        .collect()
}

fn rnd_arp() -> PartSpec {
    PartSpec {
        rhythm: steps(Rate::Sixteenth, 500),
        ..PartSpec::arp(ArpConfig {
            pattern: impro_core::ArpPattern::UpDown,
            octaves: 2,
            rnd_dir: true,
            ..ArpConfig::default()
        })
    }
}

/// The auto engine playing `parts` for `bars` bars from bar 0.
fn auto_reference(parts: Vec<PartSpec>, chord_bars: ChordBars, bars: u64) -> Vec<Timed> {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let mut ev = e.handle(clock.now(), start(parts, &DEGREES, chord_bars));
    ev.extend(run_until(&mut e, &clock, bars * BAR - 1));
    ev
}

#[test]
fn a_jump_restarts_the_per_chord_arp_and_a_held_chord_loops_its_block() {
    // auto: chord 2 sounds in bars 4 and 5 (two bars a chord), the arp phase runs on in bar 5
    let reference = auto_reference(three(), ChordBars::Two, 6);
    let (first, second) = (
        route_bar(&reference, ARP_ROUTE, 4),
        route_bar(&reference, ARP_ROUTE, 5),
    );
    assert_ne!(first, second, "the phase of the second bar differs");

    // manual: the jump to chord 2 is taken at bar 1, an odd bar of the auto grid
    let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::Two);
    ev.extend(at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(2)));
    ev.extend(run_until(&mut e, &clock, 7 * BAR - 1));
    for bar in [1, 3, 5] {
        assert_eq!(route_bar(&ev, ARP_ROUTE, bar), first, "bar {bar}");
        assert_eq!(
            route_bar(&ev, ARP_ROUTE, bar + 1),
            second,
            "bar {}",
            bar + 1
        );
    }
}

#[test]
fn turning_manual_on_in_a_block_keeps_the_arp_phase_of_the_block() {
    let reference = auto_reference(three(), ChordBars::Two, 4);
    let (first, second) = (
        route_bar(&reference, ARP_ROUTE, 2),
        route_bar(&reference, ARP_ROUTE, 3),
    );
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let mut ev = e.handle(clock.now(), start(three(), &DEGREES, ChordBars::Two));
    ev.extend(run_until(&mut e, &clock, 3 * BAR + 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        3 * BAR + 500 * MS,
        Cmd::SetManual(true),
    ));
    ev.extend(run_until(&mut e, &clock, 8 * BAR - 1));
    assert_eq!(route_bar(&ev, ARP_ROUTE, 3), second);
    for bar in [4, 6] {
        assert_eq!(route_bar(&ev, ARP_ROUTE, bar), first, "bar {bar}");
        assert_eq!(
            route_bar(&ev, ARP_ROUTE, bar + 1),
            second,
            "bar {}",
            bar + 1
        );
    }
}

#[test]
fn the_random_arp_direction_changes_only_with_a_jump_taken() {
    for chord_bars in [ChordBars::One, ChordBars::Two] {
        let (mut e, clock, mut ev) = manual_engine(vec![rnd_arp()], chord_bars);
        ev.extend(run_until(&mut e, &clock, 6 * BAR - 1));
        let block = chord_bars.bars();
        // the held chord loops in the chosen direction, across the auto slot boundaries too
        for bar in block..6 {
            assert_eq!(
                route_bar(&ev, ARP_ROUTE, bar),
                route_bar(&ev, ARP_ROUTE, bar % block),
                "{chord_bars:?} bar {bar}"
            );
        }
        // a jump to the same chord is a new chord: a new direction, held from there
        ev.extend(at_time(
            &mut e,
            &clock,
            6 * BAR - 100 * MS,
            Cmd::QueueChord(0),
        ));
        ev.extend(run_until(&mut e, &clock, 12 * BAR - 1));
        assert_ne!(
            route_bar(&ev, ARP_ROUTE, 6),
            route_bar(&ev, ARP_ROUTE, 0),
            "{chord_bars:?}"
        );
        for bar in 6 + block..12 {
            assert_eq!(
                route_bar(&ev, ARP_ROUTE, bar),
                route_bar(&ev, ARP_ROUTE, 6 + (bar - 6) % block),
                "{chord_bars:?} bar {bar}"
            );
        }
    }
}

#[test]
fn turning_manual_off_goes_on_from_the_chord_after_the_held_one() {
    // (chord bars, jump target, bar of the switch, chord of the bars from the switch on)
    let cases: [(ChordBars, u8, u64, &[usize]); 4] = [
        (ChordBars::One, 2, 3, &[2, 3, 0, 1, 2]),
        // the sequence start lies after the current bar
        (ChordBars::One, 3, 1, &[3, 0, 1, 2, 3]),
        // the held chord plays out its block of two bars
        (ChordBars::Two, 1, 3, &[1, 1, 2, 2, 3, 3, 0]),
        (ChordBars::Two, 3, 2, &[3, 0, 0, 1, 1]),
    ];
    for (chord_bars, target, bar, expect) in cases {
        let (mut e, clock, mut ev) = manual_engine(three(), chord_bars);
        ev.extend(at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(target)));
        let now = bar * BAR + 700 * MS;
        ev.extend(run_until(&mut e, &clock, now));
        let off = at_time(&mut e, &clock, now, Cmd::SetManual(false));
        assert!(off.is_empty(), "nothing plays differently at once");
        ev.extend(off);
        let state = e.state();
        assert!(!state.manual);
        assert_eq!(state.chord_index, usize::from(target), "{chord_bars:?}");
        let last = bar + expect.len() as u64 - 1;
        ev.extend(run_until(&mut e, &clock, last * BAR));
        for (i, &index) in expect.iter().enumerate() {
            let b = bar + i as u64;
            assert_eq!(pad_at(&ev, b), chord(index), "{chord_bars:?} bar {b}");
        }
    }
}

#[test]
fn turning_manual_off_while_stopped_only_sets_the_flag() {
    let (mut e, clock, _) = manual_engine(three(), ChordBars::One);
    at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(3));
    run_until(&mut e, &clock, 2 * BAR);
    at_time(&mut e, &clock, 2 * BAR + 100 * MS, Cmd::Stop);
    assert!(at_time(&mut e, &clock, 3 * BAR, Cmd::SetManual(false)).is_empty());
    assert!(!e.state().manual);
    let base = 4 * BAR;
    let mut ev = at_time(
        &mut e,
        &clock,
        base,
        start(three(), &DEGREES, ChordBars::One),
    );
    ev.extend(run_until(&mut e, &clock, base + 3 * BAR));
    for bar in 0..4u64 {
        let notes = sorted(notes_at(&ev, PAD_ROUTE, base + bar * BAR));
        assert_eq!(notes, chord(bar as usize), "bar {bar}");
    }
}

const SHORT: [usize; 2] = [1, 4];

fn short_chord(index: usize) -> Vec<u8> {
    sorted(pad_chord(&SHORT, index))
}

#[test]
fn a_next_bar_replacement_keeps_the_held_chord_or_falls_back_to_0() {
    // (held, chord of the new progression from the next bar)
    for (held, expect) in [(1u8, 1usize), (3, 0)] {
        let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
        ev.extend(at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(held)));
        ev.extend(run_until(&mut e, &clock, BAR + 100 * MS));
        // a queued jump past the new end is dropped
        ev.extend(at_time(&mut e, &clock, BAR + 200 * MS, Cmd::QueueChord(3)));
        let cmd = replace(three(), &SHORT, ChordBars::One, ApplyAt::NextBar);
        ev.extend(at_time(&mut e, &clock, BAR + 300 * MS, cmd));
        ev.extend(run_until(&mut e, &clock, 5 * BAR));
        assert_eq!(pad_at(&ev, 1), chord(usize::from(held)));
        for bar in 2..=5 {
            assert_eq!(
                pad_at(&ev, bar),
                short_chord(expect),
                "held {held} bar {bar}"
            );
        }
        let state = e.state();
        assert_eq!((state.chord_index, state.queued_chord), (expect, None));
        assert!(state.manual);
    }
}

#[test]
fn an_immediate_replacement_plays_the_held_chord_of_the_new_plan_now() {
    for (held, expect) in [(1u8, 1usize), (2, 0)] {
        let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
        ev.extend(at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(held)));
        ev.extend(run_until(&mut e, &clock, BAR + 100 * MS));
        let cmd = replace(three(), &SHORT, ChordBars::One, ApplyAt::Immediate);
        let now = BAR + 200 * MS;
        let swap = at_time(&mut e, &clock, now, cmd);
        assert_eq!(sorted(notes_at(&swap, PAD_ROUTE, now)), short_chord(expect));
        ev.extend(swap);
        assert_eq!(e.state().chord_index, expect);
        ev.extend(run_until(&mut e, &clock, 4 * BAR));
        for bar in 2..=4 {
            assert_eq!(
                pad_at(&ev, bar),
                short_chord(expect),
                "held {held} bar {bar}"
            );
        }
    }
}

#[test]
fn a_next_sequence_replacement_waits_for_the_next_jump() {
    // (jump target, chord of the new progression it plays)
    for (target, expect) in [(Some(1u8), 1usize), (Some(3), 0), (None, 0)] {
        let (mut e, clock, mut ev) = manual_engine(three(), ChordBars::One);
        ev.extend(at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(3)));
        let cmd = replace(three(), &SHORT, ChordBars::One, ApplyAt::NextSequence);
        ev.extend(at_time(&mut e, &clock, BAR + 300 * MS, cmd));
        // the held chord loops, also over the boundaries of the auto sequence
        ev.extend(run_until(&mut e, &clock, 9 * BAR + 100 * MS));
        for bar in 1..=9 {
            assert_eq!(pad_at(&ev, bar), chord(3), "bar {bar}");
        }
        assert!(e.state().pending_replace);
        let jump = match target {
            Some(index) => Cmd::QueueChord(index),
            // NEXT from the held chord 3 wraps to 0
            None => Cmd::NextChord,
        };
        ev.extend(at_time(&mut e, &clock, 9 * BAR + 200 * MS, jump));
        ev.extend(run_until(&mut e, &clock, 12 * BAR));
        for bar in 10..=12 {
            assert_eq!(
                pad_at(&ev, bar),
                short_chord(expect),
                "{target:?} bar {bar}"
            );
        }
        let state = e.state();
        assert!(!state.pending_replace);
        assert_eq!((state.chord_index, state.queued_chord), (expect, None));
        // NEXT walks the new progression
        ev.extend(at_time(&mut e, &clock, 12 * BAR + 100 * MS, Cmd::NextChord));
        ev.extend(run_until(&mut e, &clock, 13 * BAR));
        assert_eq!(pad_at(&ev, 13), short_chord((expect + 1) % 2));
    }
}

#[test]
fn every_note_on_gets_its_note_off_across_mode_switches_and_replacements() {
    let part_sets = [
        vec![
            pad(steps(Rate::Bar, 900)),
            chord_bass(steps(Rate::Eighth, 500)),
            rnd_arp(),
        ],
        vec![pad(Rhythm::Hold), chord_bass(Rhythm::Hold), rnd_arp()],
    ];
    let progs: [&[usize]; 3] = [&SHORT, &DEGREES, &[5, 1, 4]];
    for parts in part_sets {
        for chord_bars in [ChordBars::One, ChordBars::Two] {
            let (mut e, clock, mut ev) = manual_engine(parts.clone(), chord_bars);
            for i in 0..60u64 {
                let at = i * BAR + [BAR - 1, 0, 1, BAR / 2, BAR / 3][(i % 5) as usize];
                let cmd = match i % 7 {
                    0 => Cmd::NextChord,
                    1 => Cmd::QueueChord((i % 5) as u8),
                    2 => Cmd::SetManual(i % 3 != 0),
                    3 => replace(
                        parts.clone(),
                        progs[(i % 3) as usize],
                        [ChordBars::One, ChordBars::Two][(i % 2) as usize],
                        [ApplyAt::NextBar, ApplyAt::NextSequence, ApplyAt::Immediate]
                            [(i / 7 % 3) as usize],
                    ),
                    4 => Cmd::SetManual(true),
                    5 => Cmd::QueueChord(2),
                    _ => Cmd::NextChord,
                };
                ev.extend(run_until(&mut e, &clock, at.saturating_sub(1)));
                ev.extend(at_time(&mut e, &clock, at, cmd));
            }
            ev.extend(run_until(&mut e, &clock, 65 * BAR));
            // time order only: an Immediate swap of several Hold parts interleaves their NOTE OFF
            // and NOTE ON of one instant part by part (as in auto mode)
            assert!(ev.windows(2).all(|w| w[0].at <= w[1].at));
            assert_balanced(&ev);
            ev.extend(at_time(&mut e, &clock, 65 * BAR + 1, Cmd::Stop));
            assert!(matches!(
                ev.last().map(|t| t.action),
                Some(Action::AllNotesOff { port: None })
            ));
        }
    }
}
