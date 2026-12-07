//! Tests of a bridge ([`Plan::with_intro`]) played before the plan it leads to, on the virtual
//! clock, 120 BPM (a bar is exactly 2 s), tolerance 0.

use std::time::Duration;

use impro_core::{ArpConfig, ArpPattern};

use crate::clock::{Clock, VirtualClock};
use std::collections::BTreeSet;

use crate::engine::{Action, ApplyAt, BridgeState, Cmd, Config, Engine, Plan, Timed};
use crate::engine_parts_tests::{
    assert_balanced, assert_ordered, at_time, chord_bass, notes_at, ns, offs, on_times, ons, pad,
    pad_chord, prog, replace, run_until, start, steps, BAR, MS,
};
use crate::grid::{Rate, Rhythm};
use crate::parts::{ChordBars, PartNotes, PartSpec};
use crate::routes::{Route, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};

/// Old progression: C F G Am.
const OLD: [usize; 4] = [0, 3, 4, 5];
/// Target progression: Am Dm G C.
const TARGET: [usize; 4] = [5, 1, 4, 0];
/// Bridge: Em Bdim (chords found in neither progression).
const BRIDGE: [usize; 2] = [2, 6];

fn arp(rhythm: Rhythm) -> PartSpec {
    PartSpec {
        rhythm,
        ..PartSpec::arp(ArpConfig::default())
    }
}

fn three() -> Vec<PartSpec> {
    vec![
        pad(steps(Rate::Bar, 900)),
        chord_bass(steps(Rate::Eighth, 500)),
        arp(steps(Rate::Sixteenth, 500)),
    ]
}

fn plan(parts: &[PartSpec], degrees: &[usize], chord_bars: ChordBars) -> Plan {
    Plan::build(parts, &prog(degrees), chord_bars).expect("valid plan")
}

fn bridged(parts: &[PartSpec], chord_bars: ChordBars) -> Box<Plan> {
    Box::new(
        plan(parts, &TARGET, chord_bars).with_intro(plan(parts, &BRIDGE, ChordBars::One), None),
    )
}

fn replace_bridged(parts: &[PartSpec], chord_bars: ChordBars, when: ApplyAt) -> Cmd {
    Cmd::ReplacePlan {
        plan: bridged(parts, chord_bars),
        when,
    }
}

fn sorted(mut notes: Vec<u8>) -> Vec<u8> {
    notes.sort_unstable();
    notes
}

fn pad_at(events: &[Timed], bar: u64) -> Vec<u8> {
    sorted(notes_at(events, PAD_ROUTE, bar * BAR))
}

fn old(i: usize) -> Vec<u8> {
    sorted(pad_chord(&OLD, i))
}

fn target(i: usize) -> Vec<u8> {
    sorted(pad_chord(&TARGET, i))
}

fn bridge(i: usize) -> Vec<u8> {
    sorted(pad_chord(&BRIDGE, i))
}

fn engine(parts: &[PartSpec], chord_bars: ChordBars) -> (Engine, VirtualClock, Vec<Timed>) {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let ev = e.handle(clock.now(), start(parts.to_vec(), &OLD, chord_bars));
    (e, clock, ev)
}

/// State in the middle of bar `bar`: (chord index, bridge).
fn state_in(
    e: &mut Engine,
    clock: &VirtualClock,
    ev: &mut Vec<Timed>,
    bar: u64,
) -> (usize, Option<BridgeState>) {
    ev.extend(run_until(e, clock, bar * BAR + 500 * MS));
    let s = e.state();
    assert_eq!(s.bar, bar);
    (s.chord_index, s.bridge)
}

fn at(index: u8) -> Option<BridgeState> {
    Some(BridgeState { index, len: 2 })
}

#[test]
fn next_bar_plays_the_bridge_for_two_bars_then_the_target_from_chord_0() {
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, BAR + 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextBar),
    ));
    assert!(e.state().pending_replace);
    assert_eq!(e.state().bridge, None);
    assert_eq!(state_in(&mut e, &clock, &mut ev, 2), (0, at(0)));
    assert!(!e.state().pending_replace);
    assert_eq!(state_in(&mut e, &clock, &mut ev, 3), (1, at(1)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 4), (0, None));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 5), (1, None));
    ev.extend(run_until(&mut e, &clock, 10 * BAR - 1));
    assert_eq!(pad_at(&ev, 1), old(1));
    assert_eq!(pad_at(&ev, 2), bridge(0));
    assert_eq!(pad_at(&ev, 3), bridge(1));
    for bar in 4..10 {
        assert_eq!(
            pad_at(&ev, bar),
            target((bar as usize - 4) % 4),
            "bar {bar}"
        );
    }
    assert_ordered(&ev);
    assert_balanced(&ev);
}

#[test]
fn next_sequence_bridge_stands_in_for_the_last_two_bars() {
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextSequence),
    ));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 1), (1, None));
    assert!(e.state().pending_replace);
    assert_eq!(state_in(&mut e, &clock, &mut ev, 2), (0, at(0)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 3), (1, at(1)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 4), (0, None));
    ev.extend(run_until(&mut e, &clock, 9 * BAR - 1));
    assert_eq!(
        (0..9).map(|b| pad_at(&ev, b)).collect::<Vec<_>>(),
        vec![
            old(0),
            old(1),
            bridge(0),
            bridge(1),
            target(0),
            target(1),
            target(2),
            target(3),
            target(0)
        ]
    );
    assert_balanced(&ev);
}

#[test]
fn next_sequence_bridge_of_one_bar_chords_ends_a_sequence_of_two_bar_chords() {
    // old sequence: 8 bars; the bridge plays bars 6 and 7, the target (2 bars a chord) from 8
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::Two);
    ev.extend(run_until(&mut e, &clock, BAR + 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        replace_bridged(&three(), ChordBars::Two, ApplyAt::NextSequence),
    ));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 5), (2, None));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 6), (0, at(0)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 7), (1, at(1)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 8), (0, None));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 9), (0, None));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 10), (1, None));
    ev.extend(run_until(&mut e, &clock, 12 * BAR - 1));
    assert_eq!(pad_at(&ev, 5), old(2));
    assert_eq!(pad_at(&ev, 6), bridge(0));
    assert_eq!(pad_at(&ev, 7), bridge(1));
    assert_eq!(pad_at(&ev, 8), target(0));
    assert_eq!(pad_at(&ev, 10), target(1));
    assert_balanced(&ev);
}

#[test]
fn next_sequence_on_the_bar_of_the_bridge_takes_it_in_there() {
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    ev.extend(at_time(
        &mut e,
        &clock,
        2 * BAR,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextSequence),
    ));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 2), (0, at(0)));
    ev.extend(run_until(&mut e, &clock, 5 * BAR - 1));
    assert_eq!(pad_at(&ev, 2), bridge(0));
    assert_eq!(pad_at(&ev, 4), target(0));
}

#[test]
fn late_next_sequence_plays_the_bridge_after_the_sequence() {
    // the command comes in the last two bars: the old sequence ends, then the bridge
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, 2 * BAR + 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        2 * BAR + 500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextSequence),
    ));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 3), (3, None));
    assert!(e.state().pending_replace);
    assert_eq!(state_in(&mut e, &clock, &mut ev, 4), (0, at(0)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 5), (1, at(1)));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 6), (0, None));
    ev.extend(run_until(&mut e, &clock, 8 * BAR - 1));
    assert_eq!(
        (2..8).map(|b| pad_at(&ev, b)).collect::<Vec<_>>(),
        vec![old(2), old(3), bridge(0), bridge(1), target(0), target(1)]
    );
    assert_balanced(&ev);
}

#[test]
fn hold_parts_through_a_bridge_stay_balanced() {
    let parts = vec![pad(Rhythm::Hold), chord_bass(Rhythm::Hold)];
    let (mut e, clock, mut ev) = engine(&parts, ChordBars::One);
    ev.extend(run_until(&mut e, &clock, BAR + 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        replace_bridged(&parts, ChordBars::One, ApplyAt::NextBar),
    ));
    ev.extend(run_until(&mut e, &clock, 6 * BAR - 1));
    assert_eq!(pad_at(&ev, 2), bridge(0));
    ev.extend(at_time(&mut e, &clock, 6 * BAR - 1, Cmd::Stop));
    assert_ordered(&ev);
    let sounding = assert_balanced(&ev);
    assert!(sounding.values().all(|&s| !s));
}

#[test]
fn immediate_drops_the_bridge() {
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(run_until(&mut e, &clock, BAR + 500 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::Immediate),
    ));
    assert_eq!(e.state().bridge, None);
    assert_eq!(e.state().chord_index, 1);
    ev.extend(run_until(&mut e, &clock, 4 * BAR - 1));
    assert_eq!(pad_at(&ev, 2), target(2));
    assert_balanced(&ev);
}

#[test]
fn immediate_stop_and_start_during_a_bridge_cancel_it() {
    for cancel in 0..4 {
        let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
        ev.extend(at_time(
            &mut e,
            &clock,
            500 * MS,
            replace_bridged(&three(), ChordBars::One, ApplyAt::NextBar),
        ));
        assert_eq!(state_in(&mut e, &clock, &mut ev, 1), (0, at(0)));
        let cmd = match cancel {
            0 => Cmd::ReplacePlan {
                plan: Box::new(plan(&three(), &OLD, ChordBars::One)),
                when: ApplyAt::Immediate,
            },
            1 => Cmd::Stop,
            2 => Cmd::StartPlan {
                plan: Box::new(plan(&three(), &OLD, ChordBars::One)),
                first_bar: 0,
            },
            _ => Cmd::StartPartsAt {
                parts: three(),
                progression: prog(&OLD),
                chord_bars: ChordBars::One,
                first_bar: 8,
            },
        };
        let when = BAR + 700 * MS;
        ev.extend(at_time(&mut e, &clock, when, cmd));
        assert_eq!(e.state().bridge, None, "cancel {cancel}");
        assert!(!e.state().pending_replace, "cancel {cancel}");
        if cancel >= 2 {
            assert_eq!(
                sorted(notes_at(&ev, PAD_ROUTE, when)),
                old(0),
                "cancel {cancel}"
            );
        }
        ev.extend(run_until(&mut e, &clock, when + 4 * BAR));
        assert_eq!(e.state().bridge, None, "cancel {cancel}");
        assert_eq!(e.state().playing, cancel != 1);
        assert_balanced(&ev);
    }
}

#[test]
fn start_plan_with_a_bridge_starts_on_the_target() {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let mut ev = e.handle(
        clock.now(),
        Cmd::StartPlan {
            plan: bridged(&three(), ChordBars::One),
            first_bar: 0,
        },
    );
    assert_eq!(e.state().bridge, None);
    ev.extend(run_until(&mut e, &clock, 3 * BAR - 1));
    assert_eq!(pad_at(&ev, 0), target(0));
    assert_eq!(pad_at(&ev, 1), target(1));
}

#[test]
fn a_plan_without_a_bridge_is_unchanged() {
    let base = plan(&three(), &TARGET, ChordBars::One);
    let empty = Plan::default();
    assert_eq!(base.clone().with_intro(empty, None), base);
    let with = base
        .clone()
        .with_intro(plan(&three(), &BRIDGE, ChordBars::One), None);
    assert_ne!(with, base);
    assert_eq!(with.clone(), with);
}

/// Second target: Dm G C; its bridge: F G.
const TARGET2: [usize; 3] = [1, 4, 0];
const BRIDGE2: [usize; 2] = [3, 4];

fn target2(i: usize) -> Vec<u8> {
    sorted(pad_chord(&TARGET2, i))
}

fn bridge2(i: usize) -> Vec<u8> {
    sorted(pad_chord(&BRIDGE2, i))
}

fn bridged2(parts: &[PartSpec]) -> Box<Plan> {
    Box::new(
        plan(parts, &TARGET2, ChordBars::One)
            .with_intro(plan(parts, &BRIDGE2, ChordBars::One), None),
    )
}

fn manual_engine(parts: &[PartSpec], chord_bars: ChordBars) -> (Engine, VirtualClock, Vec<Timed>) {
    let clock = VirtualClock::new();
    let mut e = Engine::new(Config::default());
    let mut ev = e.handle(clock.now(), Cmd::SetManual(true));
    ev.extend(e.handle(clock.now(), start(parts.to_vec(), &OLD, chord_bars)));
    (e, clock, ev)
}

#[test]
fn manual_mode_plays_the_bridge_from_the_next_bar_then_holds_chord_0() {
    for when in [ApplyAt::NextBar, ApplyAt::NextSequence] {
        for chord_bars in [ChordBars::One, ChordBars::Two] {
            let case = format!("{when:?} {chord_bars:?}");
            let (mut e, clock, mut ev) = manual_engine(&three(), chord_bars);
            ev.extend(at_time(&mut e, &clock, 300 * MS, Cmd::QueueChord(2)));
            ev.extend(at_time(
                &mut e,
                &clock,
                BAR + 500 * MS,
                replace_bridged(&three(), chord_bars, when),
            ));
            // a jump queued before the bridge comes in is dropped
            ev.extend(at_time(&mut e, &clock, BAR + 600 * MS, Cmd::QueueChord(3)));
            assert_eq!(state_in(&mut e, &clock, &mut ev, 2), (0, at(0)), "{case}");
            assert_eq!(e.state().queued_chord, None, "{case}");
            // the cursor is suspended: jumps during the bridge are ignored
            ev.extend(at_time(
                &mut e,
                &clock,
                2 * BAR + 600 * MS,
                Cmd::QueueChord(1),
            ));
            ev.extend(at_time(&mut e, &clock, 2 * BAR + 700 * MS, Cmd::NextChord));
            assert_eq!(e.state().queued_chord, None, "{case}");
            assert_eq!(state_in(&mut e, &clock, &mut ev, 3), (1, at(1)), "{case}");
            ev.extend(at_time(&mut e, &clock, 3 * BAR + 600 * MS, Cmd::NextChord));
            assert_eq!(e.state().queued_chord, None, "{case}");
            for bar in 4..8 {
                assert_eq!(state_in(&mut e, &clock, &mut ev, bar), (0, None), "{case}");
            }
            assert!(e.state().manual);
            ev.extend(at_time(&mut e, &clock, 8 * BAR - 100 * MS, Cmd::NextChord));
            assert_eq!(state_in(&mut e, &clock, &mut ev, 8), (1, None), "{case}");
            ev.extend(run_until(&mut e, &clock, 9 * BAR - 1));
            assert_eq!(pad_at(&ev, 1), old(2), "{case}");
            assert_eq!(pad_at(&ev, 2), bridge(0), "{case}");
            assert_eq!(pad_at(&ev, 3), bridge(1), "{case}");
            // the pad plays once a chord: at the jump and every `chord_bars` while held
            for bar in (4..8).step_by(chord_bars.bars() as usize) {
                assert_eq!(pad_at(&ev, bar), target(0), "{case} bar {bar}");
            }
            assert_eq!(pad_at(&ev, 8), target(1), "{case}");
            ev.extend(at_time(&mut e, &clock, 9 * BAR - 1, Cmd::Stop));
            assert_ordered(&ev);
            assert!(assert_balanced(&ev).values().all(|&s| !s), "{case}");
        }
    }
}

/// Runs a bridge to TARGET from bar 1 and, in bar `chain_bar`, sends `second`; returns the
/// events up to the end of bar 9.
fn chained(manual: bool, chain_bar: u64, second: Cmd) -> (Engine, Vec<Timed>) {
    let (mut e, clock, mut ev) = if manual {
        manual_engine(&three(), ChordBars::One)
    } else {
        engine(&three(), ChordBars::One)
    };
    ev.extend(at_time(
        &mut e,
        &clock,
        500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextBar),
    ));
    assert_eq!(state_in(&mut e, &clock, &mut ev, 1), (0, at(0)));
    ev.extend(run_until(&mut e, &clock, chain_bar * BAR + 500 * MS));
    ev.extend(at_time(&mut e, &clock, chain_bar * BAR + 500 * MS, second));
    if chain_bar < 3 {
        // the second replacement waits for the bridge
        assert!(e.state().pending_replace);
        assert_eq!(state_in(&mut e, &clock, &mut ev, 2), (1, at(1)));
        assert_eq!(pad_at(&ev, 2), bridge(1));
    }
    ev.extend(run_until(&mut e, &clock, 10 * BAR - 1));
    (e, ev)
}

#[test]
fn a_bridge_during_a_bridge_chains_after_it() {
    for manual in [false, true] {
        for chain_bar in [1, 2] {
            for when in [ApplyAt::NextBar, ApplyAt::NextSequence] {
                let case = format!("manual {manual} bar {chain_bar} {when:?}");
                let cmd = Cmd::ReplacePlan {
                    plan: bridged2(&three()),
                    when,
                };
                let (mut e, mut ev) = chained(manual, chain_bar, cmd);
                let pads: Vec<_> = (1..10).map(|b| pad_at(&ev, b)).collect();
                // the first target never plays; the second bridge leads to the second target
                let after: Vec<_> = if manual {
                    vec![target2(0); 5]
                } else {
                    (0..5).map(|i| target2(i % 3)).collect()
                };
                let mut expect = vec![bridge(0), bridge(1), bridge2(0), bridge2(1)];
                expect.extend(after);
                assert_eq!(pads, expect, "{case}");
                assert_eq!(e.state().bridge, None, "{case}");
                assert!(!e.state().pending_replace, "{case}");
                ev.extend(e.handle(Duration::from_nanos(10 * BAR - 1), Cmd::Stop));
                assert_ordered(&ev);
                assert!(assert_balanced(&ev).values().all(|&s| !s), "{case}");
            }
        }
    }
}

#[test]
fn a_plan_without_a_bridge_during_a_bridge_replaces_its_target() {
    for manual in [false, true] {
        for when in [ApplyAt::NextBar, ApplyAt::NextSequence] {
            let case = format!("manual {manual} {when:?}");
            let cmd = Cmd::ReplacePlan {
                plan: Box::new(plan(&three(), &TARGET2, ChordBars::One)),
                when,
            };
            let (mut e, mut ev) = chained(manual, 2, cmd);
            let pads: Vec<_> = (1..8).map(|b| pad_at(&ev, b)).collect();
            let after: Vec<_> = if manual {
                vec![target2(0); 5]
            } else {
                (0..5).map(|i| target2(i % 3)).collect()
            };
            let mut expect = vec![bridge(0), bridge(1)];
            expect.extend(after);
            assert_eq!(pads, expect, "{case}");
            ev.extend(e.handle(Duration::from_nanos(10 * BAR - 1), Cmd::Stop));
            assert!(assert_balanced(&ev).values().all(|&s| !s), "{case}");
        }
    }
}

#[test]
fn the_last_replacement_during_a_bridge_wins() {
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(at_time(
        &mut e,
        &clock,
        500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextBar),
    ));
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        Cmd::ReplacePlan {
            plan: Box::new(plan(&three(), &OLD, ChordBars::One)),
            when: ApplyAt::NextBar,
        },
    ));
    ev.extend(at_time(
        &mut e,
        &clock,
        2 * BAR + 500 * MS,
        Cmd::ReplacePlan {
            plan: bridged2(&three()),
            when: ApplyAt::NextBar,
        },
    ));
    ev.extend(run_until(&mut e, &clock, 6 * BAR - 1));
    assert_eq!(
        (1..6).map(|b| pad_at(&ev, b)).collect::<Vec<_>>(),
        vec![bridge(0), bridge(1), bridge2(0), bridge2(1), target2(0)]
    );
    assert_balanced(&ev);
}

#[test]
fn set_manual_during_a_bridge_takes_effect_when_it_ends() {
    for on in [true, false] {
        let (mut e, clock, mut ev) = if on {
            engine(&three(), ChordBars::One)
        } else {
            manual_engine(&three(), ChordBars::One)
        };
        ev.extend(at_time(
            &mut e,
            &clock,
            500 * MS,
            replace_bridged(&three(), ChordBars::One, ApplyAt::NextBar),
        ));
        assert_eq!(state_in(&mut e, &clock, &mut ev, 1), (0, at(0)));
        ev.extend(at_time(&mut e, &clock, BAR + 600 * MS, Cmd::SetManual(on)));
        assert_eq!(e.state().manual, on);
        assert_eq!(state_in(&mut e, &clock, &mut ev, 2), (1, at(1)), "on {on}");
        let indices: Vec<_> = (3..8)
            .map(|b| state_in(&mut e, &clock, &mut ev, b).0)
            .collect();
        let expect = if on { vec![0; 5] } else { vec![0, 1, 2, 3, 0] };
        assert_eq!(indices, expect, "on {on}");
        ev.extend(run_until(&mut e, &clock, 8 * BAR - 1));
        assert_eq!(pad_at(&ev, 2), bridge(1));
        for (i, bar) in (3..8).enumerate() {
            assert_eq!(pad_at(&ev, bar), target(expect[i]), "on {on} bar {bar}");
        }
        assert_balanced(&ev);
    }
}

fn arp_bar(events: &[Timed], bar: u64) -> Vec<u8> {
    ons(events, ARP_ROUTE)
        .into_iter()
        .filter(|o| o.0 / BAR == bar)
        .map(|o| o.1)
        .collect()
}

#[test]
fn every_bridge_chord_and_chord_0_after_it_draw_a_new_arp_direction() {
    // all chords are C, so only the direction can change the notes
    let spec = arp(steps(Rate::Sixteenth, 500));
    let spec = PartSpec {
        notes: PartNotes::Arp(ArpConfig {
            pattern: ArpPattern::UpDown,
            octaves: 2,
            rnd_dir: true,
            ..ArpConfig::default()
        }),
        ..spec
    };
    let parts = [spec];
    for manual in [false, true] {
        let (mut e, clock, mut ev) = if manual {
            manual_engine(&parts, ChordBars::One)
        } else {
            engine(&parts, ChordBars::One)
        };
        let bridged = plan(&parts, &[0, 0, 0, 0], ChordBars::One)
            .with_intro(plan(&parts, &[0, 0], ChordBars::One), None);
        ev.extend(at_time(
            &mut e,
            &clock,
            500 * MS,
            Cmd::ReplacePlan {
                plan: Box::new(bridged),
                when: ApplyAt::NextBar,
            },
        ));
        ev.extend(run_until(&mut e, &clock, 7 * BAR - 1));
        let bars: Vec<_> = (0..7).map(|b| arp_bar(&ev, b)).collect();
        assert_ne!(bars[1], bars[0], "manual {manual}: bridge chord 0");
        assert_ne!(bars[2], bars[1], "manual {manual}: bridge chord 1");
        assert_ne!(
            bars[3], bars[2],
            "manual {manual}: chord 0 after the bridge"
        );
        for bar in 4..7 {
            if manual {
                // the held chord loops in its direction
                assert_eq!(bars[bar], bars[3], "manual bar {bar}");
            } else {
                assert_ne!(bars[bar], bars[bar - 1], "auto bar {bar}");
            }
        }
        assert_balanced(&ev);
    }
}

/// TARGET with the tonic in chord 0: the landing after a bridge.
const LANDED: [usize; 4] = [0, 1, 4, 0];

fn tonic() -> Vec<u8> {
    sorted(pad_chord(&LANDED, 0))
}

fn landed(parts: &[PartSpec], chord_bars: ChordBars) -> Box<Plan> {
    Box::new(plan(parts, &TARGET, chord_bars).with_intro(
        plan(parts, &BRIDGE, ChordBars::One),
        Some(plan(parts, &LANDED, chord_bars)),
    ))
}

fn replace_landed(parts: &[PartSpec], chord_bars: ChordBars, when: ApplyAt) -> Cmd {
    Cmd::ReplacePlan {
        plan: landed(parts, chord_bars),
        when,
    }
}

/// Pitch classes of the NOTE ONs on `route` in bar `bar`.
fn classes_in(events: &[Timed], route: Route, bar: u64) -> BTreeSet<u8> {
    ons(events, route)
        .into_iter()
        .filter(|o| o.0 / BAR == bar)
        .map(|o| o.1 % 12)
        .collect()
}

/// Notes sounding on `route` just after time `at`.
fn sounding_after(events: &[Timed], route: Route, at: u64) -> Vec<u8> {
    let mut on = BTreeSet::new();
    for e in events.iter().filter(|e| ns(e.at) <= at) {
        match e.action {
            Action::NoteOn { route: r, note, .. } if r == route => {
                on.insert(note);
            }
            Action::NoteOff { route: r, note } if r == route => {
                on.remove(&note);
            }
            _ => {}
        }
    }
    on.into_iter().collect()
}

fn landing_in(e: &mut Engine, clock: &VirtualClock, ev: &mut Vec<Timed>, bar: u64) -> bool {
    state_in(e, clock, ev, bar);
    e.state().landing
}

#[test]
fn auto_mode_lands_on_the_tonic_for_the_block_of_chord_0() {
    for chord_bars in [ChordBars::One, ChordBars::Two] {
        let cb = chord_bars.bars();
        let (mut e, clock, mut ev) = engine(&three(), chord_bars);
        // the bridge comes in at the next bar
        ev.extend(at_time(
            &mut e,
            &clock,
            500 * MS,
            replace_landed(&three(), chord_bars, ApplyAt::NextBar),
        ));
        let first = 1;
        let land = first + 2;
        let after = land + cb;
        let again = land + 4 * cb;
        assert!(
            !landing_in(&mut e, &clock, &mut ev, first),
            "{chord_bars:?}"
        );
        for bar in land..after {
            assert!(
                landing_in(&mut e, &clock, &mut ev, bar),
                "{chord_bars:?} {bar}"
            );
            assert_eq!(e.state().chord_index, 0);
        }
        for bar in after..again + cb {
            assert!(
                !landing_in(&mut e, &clock, &mut ev, bar),
                "{chord_bars:?} {bar}"
            );
        }
        ev.extend(run_until(&mut e, &clock, (again + cb) * BAR - 1));
        assert_eq!(pad_at(&ev, first), bridge(0), "{chord_bars:?}");
        for bar in land..after {
            assert_eq!(pad_at(&ev, bar), tonic(), "{chord_bars:?} {bar}");
            assert_eq!(
                classes_in(&ev, BASS_ROUTE, bar),
                [0].into(),
                "{chord_bars:?}"
            );
            assert!(classes_in(&ev, ARP_ROUTE, bar).is_subset(&[0, 4, 7].into()));
        }
        assert_eq!(pad_at(&ev, after), target(1), "{chord_bars:?}");
        assert_eq!(pad_at(&ev, again), target(0), "{chord_bars:?}");
        assert_eq!(
            classes_in(&ev, BASS_ROUTE, again),
            [9].into(),
            "{chord_bars:?}"
        );
        ev.extend(at_time(&mut e, &clock, (again + cb) * BAR - 1, Cmd::Stop));
        assert!(!e.state().landing);
        assert_ordered(&ev);
        assert!(assert_balanced(&ev).values().all(|&s| !s), "{chord_bars:?}");
    }
}

#[test]
fn manual_mode_holds_the_tonic_until_the_first_jump() {
    for chord_bars in [ChordBars::One, ChordBars::Two] {
        let (mut e, clock, mut ev) = manual_engine(&three(), chord_bars);
        ev.extend(at_time(
            &mut e,
            &clock,
            BAR + 500 * MS,
            replace_landed(&three(), chord_bars, ApplyAt::NextBar),
        ));
        for bar in 4..8 {
            assert!(
                landing_in(&mut e, &clock, &mut ev, bar),
                "{chord_bars:?} {bar}"
            );
        }
        // a jump to chord 0 itself ends the landing
        ev.extend(at_time(
            &mut e,
            &clock,
            8 * BAR - 100 * MS,
            Cmd::QueueChord(0),
        ));
        assert!(!landing_in(&mut e, &clock, &mut ev, 8), "{chord_bars:?}");
        assert_eq!(e.state().chord_index, 0);
        ev.extend(run_until(&mut e, &clock, 9 * BAR - 1));
        for bar in (4..8).step_by(chord_bars.bars() as usize) {
            assert_eq!(pad_at(&ev, bar), tonic(), "{chord_bars:?} {bar}");
        }
        assert_eq!(pad_at(&ev, 8), target(0), "{chord_bars:?}");
        ev.extend(at_time(&mut e, &clock, 9 * BAR - 1, Cmd::Stop));
        assert_ordered(&ev);
        assert!(assert_balanced(&ev).values().all(|&s| !s), "{chord_bars:?}");
    }
}

#[test]
fn hold_parts_move_from_the_tonic_to_the_generator_chord() {
    let parts = vec![pad(Rhythm::Hold), chord_bass(Rhythm::Hold)];
    for manual in [false, true] {
        let (mut e, clock, mut ev) = if manual {
            manual_engine(&parts, ChordBars::One)
        } else {
            engine(&parts, ChordBars::One)
        };
        ev.extend(at_time(
            &mut e,
            &clock,
            BAR + 500 * MS,
            replace_landed(&parts, ChordBars::One, ApplyAt::NextBar),
        ));
        if manual {
            ev.extend(at_time(
                &mut e,
                &clock,
                6 * BAR - 100 * MS,
                Cmd::QueueChord(0),
            ));
        }
        ev.extend(run_until(&mut e, &clock, 9 * BAR - 1));
        assert_eq!(
            sounding_after(&ev, PAD_ROUTE, 4 * BAR),
            tonic(),
            "manual {manual}"
        );
        assert_eq!(
            sounding_after(&ev, BASS_ROUTE, 4 * BAR),
            [36],
            "manual {manual}"
        );
        let (next, expect) = if manual {
            (6, target(0))
        } else {
            (5, target(1))
        };
        assert_eq!(
            sounding_after(&ev, PAD_ROUTE, next * BAR),
            expect,
            "manual {manual}"
        );
        let gone: Vec<_> = offs(&ev, PAD_ROUTE)
            .into_iter()
            .filter(|o| o.0 == next * BAR)
            .map(|o| o.1)
            .collect();
        assert!(!gone.is_empty(), "manual {manual}");
        assert!(gone.iter().all(|n| tonic().contains(n)), "manual {manual}");
        if !manual {
            assert_eq!(sounding_after(&ev, PAD_ROUTE, 8 * BAR), target(0));
        }
        ev.extend(at_time(&mut e, &clock, 9 * BAR - 1, Cmd::Stop));
        assert_ordered(&ev);
        assert!(
            assert_balanced(&ev).values().all(|&s| !s),
            "manual {manual}"
        );
    }
}

#[test]
fn a_random_direction_arp_lands_on_the_tonic_cycles() {
    let spec = PartSpec {
        notes: PartNotes::Arp(ArpConfig {
            pattern: ArpPattern::UpDown,
            rnd_dir: true,
            ..ArpConfig::default()
        }),
        ..arp(steps(Rate::Sixteenth, 500))
    };
    let parts = [spec];
    let (mut e, clock, mut ev) = engine(&parts, ChordBars::One);
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        replace_landed(&parts, ChordBars::One, ApplyAt::NextBar),
    ));
    ev.extend(run_until(&mut e, &clock, 9 * BAR - 1));
    let tonic = classes_in(&ev, ARP_ROUTE, 4);
    assert!(tonic.contains(&7) && !tonic.contains(&9), "{tonic:?}");
    assert!(classes_in(&ev, ARP_ROUTE, 8).contains(&9));
    assert_balanced(&ev);
}

#[test]
fn other_plans_immediate_and_start_end_the_landing() {
    // F G Am Dm: no tonic
    const OTHER: [usize; 4] = [3, 4, 5, 1];
    let cmds = [
        replace(three(), &OTHER, ChordBars::One, ApplyAt::NextBar),
        replace(three(), &OTHER, ChordBars::One, ApplyAt::Immediate),
        start(three(), &OTHER, ChordBars::One),
    ];
    for cmd in cmds {
        let case = format!("{cmd:?}").chars().take(30).collect::<String>();
        let (mut e, clock, mut ev) = engine(&three(), ChordBars::Two);
        ev.extend(at_time(
            &mut e,
            &clock,
            500 * MS,
            replace_landed(&three(), ChordBars::Two, ApplyAt::NextBar),
        ));
        // bridge in bars 1 and 2, landing in bars 3 and 4
        assert!(landing_in(&mut e, &clock, &mut ev, 3), "{case}");
        ev.extend(at_time(&mut e, &clock, 3 * BAR + 600 * MS, cmd));
        ev.extend(run_until(&mut e, &clock, 4 * BAR + 500 * MS));
        assert!(!e.state().landing, "{case}");
        ev.extend(run_until(&mut e, &clock, 5 * BAR - 1));
        for t in on_times(&ev, PAD_ROUTE)
            .into_iter()
            .filter(|&t| t >= 3 * BAR + 600 * MS)
        {
            assert_ne!(sorted(notes_at(&ev, PAD_ROUTE, t)), tonic(), "{case} {t}");
        }
        ev.extend(at_time(&mut e, &clock, 5 * BAR - 1, Cmd::Stop));
        assert!(assert_balanced(&ev).values().all(|&s| !s), "{case}");
    }
}

#[test]
fn a_bridge_without_a_landing_plays_chord_0_at_once() {
    let (mut e, clock, mut ev) = engine(&three(), ChordBars::One);
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 500 * MS,
        replace_bridged(&three(), ChordBars::One, ApplyAt::NextBar),
    ));
    for bar in 2..9 {
        assert!(!landing_in(&mut e, &clock, &mut ev, bar), "{bar}");
    }
    assert_eq!(pad_at(&ev, 4), target(0));
}
