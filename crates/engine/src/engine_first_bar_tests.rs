//! Tests of [`Cmd::StartPartsAt`]: the progression is in phase with a host bar number.
//! 120 BPM (a bar is exactly 2 s), virtual clock, tolerance 0.

use crate::clock::{Clock, VirtualClock};
use crate::engine::{ApplyAt, Cmd, Config, Engine};
use crate::engine_parts_tests::{at_time, bass, ons, pad, prog, replace, run_until, start, BAR};
use crate::grid::Rhythm;
use crate::parts::{ChordBars, PartSpec};
use crate::routes::PAD_ROUTE;

/// Eight chords, the last one equal to chord 2: positions are told apart by the notes.
const DEGREES: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 2];

fn parts() -> Vec<PartSpec> {
    vec![pad(Rhythm::Hold), bass(Rhythm::Hold)]
}

fn start_at(first_bar: u64, chord_bars: ChordBars) -> Cmd {
    Cmd::StartPartsAt {
        parts: parts(),
        progression: prog(&DEGREES),
        chord_bars,
        first_bar,
    }
}

/// Notes of the Pad's current chord, sorted.
fn chord(e: &Engine) -> Vec<u8> {
    let state = e.parts_state();
    let pad = state.parts.iter().find(|p| p.route == PAD_ROUTE).unwrap();
    let mut notes: Vec<u8> = pad.notes.clone();
    notes.sort_unstable();
    notes
}

/// Chord that bar `bar` plays when the engine runs from bar 0.
fn reference_chord(bar: u64, chord_bars: ChordBars) -> Vec<u8> {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start(parts(), &DEGREES, chord_bars));
    run_until(&mut e, &clock, bar * BAR);
    chord(&e)
}

fn new_chord_0() -> Vec<u8> {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start(parts(), &[4, 5], ChordBars::One));
    chord(&e)
}

#[test]
fn first_bar_7_plays_chord_7_with_one_bar_per_chord() {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let ev = e.handle(clock.now(), start_at(7, ChordBars::One));
    assert!(!ons(&ev, PAD_ROUTE).is_empty());
    assert_eq!(chord(&e), reference_chord(7, ChordBars::One));
    assert_ne!(chord(&e), reference_chord(0, ChordBars::One));
    let state = e.state();
    assert_eq!((state.bar, state.chord_index), (7, 7));
}

#[test]
fn first_bar_7_with_two_bars_per_chord_plays_chord_3() {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start_at(7, ChordBars::Two));
    assert_eq!(chord(&e), reference_chord(7, ChordBars::Two));
    assert_eq!(e.state().chord_index, 3);
    // bar 8 is the first bar of chord 4
    run_until(&mut e, &clock, BAR);
    assert_eq!(chord(&e), reference_chord(8, ChordBars::Two));
    assert_eq!(e.state().chord_index, 4);
}

#[test]
fn first_bar_wraps_around_the_progression() {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start_at(8 * 5 + 2, ChordBars::One));
    assert_eq!(chord(&e), reference_chord(2, ChordBars::One));
    assert_eq!(e.state().chord_index, 2);
}

#[test]
fn first_bar_zero_is_identical_to_start_parts() {
    for chord_bars in [ChordBars::One, ChordBars::Two, ChordBars::Four] {
        let run = |cmd: Cmd| {
            let clock = VirtualClock::new();
            let mut e = Engine::new(Config::default());
            let mut ev = e.handle(clock.now(), cmd);
            ev.extend(run_until(&mut e, &clock, 20 * BAR));
            ev
        };
        assert_eq!(
            run(start_at(0, chord_bars)),
            run(start(parts(), &DEGREES, chord_bars))
        );
    }
}

fn swap(when: ApplyAt) -> Cmd {
    replace(parts(), &[4, 5], ChordBars::One, when)
}

#[test]
fn first_bar_next_sequence_lands_on_the_next_multiple_of_the_sequence() {
    // 8 chords, 1 bar each: bar 7 is the last bar of the sequence, bar 8 starts the next one
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start_at(7, ChordBars::One));
    at_time(&mut e, &clock, BAR / 2, swap(ApplyAt::NextSequence));
    assert!(e.state().pending_replace);
    assert_eq!(chord(&e), reference_chord(7, ChordBars::One));
    run_until(&mut e, &clock, BAR);
    assert!(!e.state().pending_replace);
    assert_eq!(chord(&e), new_chord_0());
    assert_eq!((e.state().bar, e.state().chord_index), (8, 0));
}

#[test]
fn first_bar_next_sequence_with_two_bars_per_chord_waits_for_bar_16() {
    // sequence = 16 bars: a start at bar 7 reaches the boundary after 9 bars
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start_at(7, ChordBars::Two));
    at_time(&mut e, &clock, 0, swap(ApplyAt::NextSequence));
    run_until(&mut e, &clock, 8 * BAR);
    assert!(
        e.state().pending_replace,
        "bar 15 still belongs to the old sequence"
    );
    assert_eq!(chord(&e), reference_chord(15, ChordBars::Two));
    run_until(&mut e, &clock, 9 * BAR);
    assert!(!e.state().pending_replace);
    assert_eq!(chord(&e), new_chord_0());
    assert_eq!((e.state().bar, e.state().chord_index), (16, 0));
}

#[test]
fn first_bar_on_a_sequence_boundary_waits_a_full_sequence() {
    // bar 8 has already started at `now`: a queued replacement waits for bar 16
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start_at(8, ChordBars::One));
    at_time(&mut e, &clock, 0, swap(ApplyAt::NextSequence));
    assert!(e.state().pending_replace);
    run_until(&mut e, &clock, 7 * BAR);
    assert!(e.state().pending_replace);
    assert_eq!(chord(&e), reference_chord(15, ChordBars::One));
    run_until(&mut e, &clock, 8 * BAR);
    assert!(!e.state().pending_replace);
    assert_eq!(chord(&e), new_chord_0());
}

#[test]
fn first_bar_next_bar_keeps_the_host_phase() {
    // a NextBar swap to a 2-chord progression taken in at bar 8: chord index is `bar % 2`
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    e.handle(clock.now(), start_at(7, ChordBars::One));
    at_time(&mut e, &clock, 0, swap(ApplyAt::NextBar));
    run_until(&mut e, &clock, BAR);
    assert_eq!(e.state().chord_index, 0);
    run_until(&mut e, &clock, 2 * BAR);
    assert_eq!(e.state().chord_index, 1);
}
