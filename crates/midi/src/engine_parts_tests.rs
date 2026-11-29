//! Engine tests for the part engine on the virtual clock, 120 BPM (a bar is exactly 2 s),
//! tolerance 0: every time is compared as whole nanoseconds against the grid formula.

use std::collections::BTreeMap;
use std::time::Duration;

use impro_core::{
    BassConfig, BassNotes, BassTrigger, ChordStep, ChordType, Key, Note, PadConfig, PitchClass,
    Scale,
};

use crate::clock::{Clock, VirtualClock};
use crate::engine::{Action, ApplyAt, Cmd, Config, Engine, Timed};
use crate::grid::{gate_ticks, tick_time, Accent, Rate, Rhythm, TICKS_PER_BAR};
use crate::outputs::{Route, BASS_ROUTE, PAD_ROUTE};
use crate::parts::{ChordBars, PartId, PartSpec, Progression};

pub(crate) const BAR: u64 = 2_000_000_000;
pub(crate) const MS: u64 = 1_000_000;

pub(crate) fn t(ns: u64) -> Duration {
    Duration::from_nanos(ns)
}

pub(crate) fn key() -> Key {
    Key::new(PitchClass::C, Scale::Major)
}

pub(crate) fn prog(degrees: &[usize]) -> Progression {
    Progression {
        key: key(),
        steps: degrees
            .iter()
            .map(|&degree| ChordStep {
                degree,
                chord_type: ChordType::Triad,
            })
            .collect(),
    }
}

pub(crate) fn steps(rate: Rate, gate_permille: u16) -> Rhythm {
    Rhythm::Steps {
        rate,
        gate_permille,
        accent: Accent::Flat,
    }
}

pub(crate) fn pad(rhythm: Rhythm) -> PartSpec {
    PartSpec {
        rhythm,
        ..PartSpec::pad(PadConfig::default())
    }
}

fn bass_on(trigger: BassTrigger, notes: BassNotes, rhythm: Rhythm) -> PartSpec {
    PartSpec {
        rhythm,
        ..PartSpec::bass(BassConfig {
            trigger,
            octave: 2,
            notes,
        })
    }
}

/// Bass on the key's root (C2 = 36).
pub(crate) fn bass(rhythm: Rhythm) -> PartSpec {
    bass_on(BassTrigger::Root, BassNotes::Root, rhythm)
}

/// Bass on the root of each chord (C2 = 36, F2 = 41, G2 = 43, ...).
pub(crate) fn chord_bass(rhythm: Rhythm) -> PartSpec {
    bass_on(BassTrigger::Chord, BassNotes::Root, rhythm)
}

pub(crate) fn start(parts: Vec<PartSpec>, degrees: &[usize], chord_bars: ChordBars) -> Cmd {
    Cmd::StartParts {
        parts,
        progression: prog(degrees),
        chord_bars,
    }
}

pub(crate) fn replace(
    parts: Vec<PartSpec>,
    degrees: &[usize],
    chord_bars: ChordBars,
    when: ApplyAt,
) -> Cmd {
    Cmd::ReplaceParts {
        parts,
        progression: prog(degrees),
        chord_bars,
        when,
    }
}

/// Drives the engine on the virtual clock deadline by deadline, up to and including `until`.
pub(crate) fn run_until(engine: &mut Engine, clock: &VirtualClock, until: u64) -> Vec<Timed> {
    let mut out = Vec::new();
    while let Some(d) = engine.next_deadline() {
        if d > t(until) {
            break;
        }
        clock.set(d);
        out.extend(engine.poll(clock.now()));
    }
    out
}

pub(crate) fn at_time(engine: &mut Engine, clock: &VirtualClock, ns: u64, cmd: Cmd) -> Vec<Timed> {
    clock.set(t(ns));
    engine.handle(t(ns), cmd)
}

pub(crate) fn ns(d: Duration) -> u64 {
    d.as_nanos() as u64
}

/// NOTE ONs on `route` as (time in ns, note, velocity).
pub(crate) fn ons(events: &[Timed], route: Route) -> Vec<(u64, u8, u8)> {
    events
        .iter()
        .filter_map(|e| match e.action {
            Action::NoteOn {
                route: r,
                note,
                velocity,
            } if r == route => Some((ns(e.at), note, velocity)),
            _ => None,
        })
        .collect()
}

pub(crate) fn offs(events: &[Timed], route: Route) -> Vec<(u64, u8)> {
    events
        .iter()
        .filter_map(|e| match e.action {
            Action::NoteOff { route: r, note } if r == route => Some((ns(e.at), note)),
            _ => None,
        })
        .collect()
}

pub(crate) fn on_times(events: &[Timed], route: Route) -> Vec<u64> {
    ons(events, route).into_iter().map(|e| e.0).collect()
}

fn rank(action: &Action) -> u8 {
    match action {
        Action::NoteOn { .. } => 1,
        _ => 0,
    }
}

/// Events are time-ordered and NOTE OFF sorts before NOTE ON at the same instant (across parts).
pub(crate) fn assert_ordered(events: &[Timed]) {
    for w in events.windows(2) {
        assert!(w[0].at <= w[1].at, "{:?} before {:?}", w[0], w[1]);
        if w[0].at == w[1].at {
            assert!(
                rank(&w[0].action) <= rank(&w[1].action),
                "NOTE ON before NOTE OFF at {:?}",
                w[0].at
            );
        }
    }
}

/// Every NOTE ON finds its (route, note) silent and every NOTE OFF finds it sounding.
pub(crate) fn assert_balanced(events: &[Timed]) -> BTreeMap<(Route, u8), bool> {
    let mut sounding = BTreeMap::new();
    for e in events {
        match e.action {
            Action::NoteOn { route, note, .. } => {
                assert!(
                    !sounding.insert((route, note), true).unwrap_or(false),
                    "{note} doubled on {route:?}"
                );
            }
            Action::NoteOff { route, note } => {
                assert_eq!(sounding.insert((route, note), false), Some(true), "{e:?}");
            }
            Action::AllNotesOff { .. } | Action::ChannelNotesOff { .. } => sounding.clear(),
            Action::Realtime { .. } => {}
        }
    }
    sounding
}

fn legacy_chords(spec: &PartSpec, p: &Progression) -> Vec<Vec<Note>> {
    spec.render(p)
        .unwrap()
        .iter()
        .map(|c| c.iter().map(|&n| Note::new(n).unwrap()).collect())
        .collect()
}

#[test]
fn default_pad_plays_the_same_stream_as_the_legacy_start() {
    let spec = PartSpec::pad(PadConfig::default());
    let p = prog(&[0, 3, 4]);
    let chords = legacy_chords(&spec, &p);

    let run = |cmd: Cmd| {
        let clock = VirtualClock::new();
        let mut e = Engine::new(Config::default());
        let mut ev = e.handle(Duration::ZERO, cmd);
        ev.extend(run_until(&mut e, &clock, 13 * BAR));
        ev
    };
    let legacy = run(Cmd::Start { chords });
    let parts = run(start(vec![spec], &[0, 3, 4], ChordBars::One));
    assert!(!legacy.is_empty());
    assert_eq!(parts, legacy);
}

#[test]
fn bass_eighths_start_every_250_ms() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(
        t(0),
        start(vec![bass(steps(Rate::Eighth, 500))], &[0], ChordBars::One),
    );
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let times = on_times(&ev, BASS_ROUTE);
    assert_eq!(times, (0..8).map(|k| k * 250_000_000).collect::<Vec<_>>());
    assert!(ons(&ev, BASS_ROUTE)
        .iter()
        .all(|&(_, n, v)| n == 36 && v == 100));
    assert_ordered(&ev);
}

#[test]
fn sixteenths_and_triplets_follow_the_grid_formula_exactly() {
    let cases = [
        (Rate::Sixteenth, 16, 120),
        (Rate::EighthTriplet, 12, 160),
        (Rate::SixteenthTriplet, 24, 80),
    ];
    for (rate, per_bar, step) in cases {
        let mut e = Engine::new(Config::default());
        let clock = VirtualClock::new();
        let cmd = start(vec![bass(steps(rate, 999))], &[0], ChordBars::One);
        let mut ev = e.handle(t(0), cmd);
        ev.extend(run_until(&mut e, &clock, 3 * BAR - 1));
        let expected: Vec<u64> = (0..3 * per_bar)
            .map(|i| {
                let (bar, k) = (u64::from(i / per_bar), i % per_bar);
                tick_time(bar * BAR, BAR, k * step)
            })
            .collect();
        assert_eq!(on_times(&ev, BASS_ROUTE), expected, "{rate:?}");
        assert_balanced(&ev);
        assert_ordered(&ev);
    }
    // worked example: expected tick numbers
    let mut e = Engine::new(Config::default());
    let cmd = start(
        vec![bass(steps(Rate::EighthTriplet, 500))],
        &[0],
        ChordBars::One,
    );
    let mut ev = e.handle(t(0), cmd);
    ev.extend(e.poll(t(BAR - 1)));
    assert_eq!(
        on_times(&ev, BASS_ROUTE)[..7],
        [
            0,
            166_666_666,
            333_333_333,
            500_000_000,
            666_666_666,
            833_333_333,
            1_000_000_000
        ]
    );
}

#[test]
fn pad_and_bass_in_the_same_tick_share_the_exact_instant() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let parts = vec![
        pad(steps(Rate::Eighth, 500)),
        bass(steps(Rate::Eighth, 500)),
    ];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    let pad_ons = ons(&ev, PAD_ROUTE);
    let bass_ons = ons(&ev, BASS_ROUTE);
    assert_eq!(pad_ons.len(), 16 * 3);
    assert_eq!(bass_ons.len(), 16);
    for (i, b) in bass_ons.iter().enumerate() {
        assert!(pad_ons[3 * i..3 * i + 3].iter().all(|p| p.0 == b.0));
    }
    assert_ordered(&ev);

    // quarter notes of the Pad coincide with every sixth sixteenth triplet of the Bass
    let mut e = Engine::new(Config::default());
    let parts = vec![
        pad(steps(Rate::Quarter, 500)),
        bass(steps(Rate::SixteenthTriplet, 500)),
    ];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(e.poll(t(3 * BAR)));
    let bass_times = on_times(&ev, BASS_ROUTE);
    let pad_times: Vec<u64> = on_times(&ev, PAD_ROUTE).into_iter().step_by(3).collect();
    assert!(!pad_times.is_empty());
    assert!(pad_times.iter().all(|p| bass_times.contains(p)));
    assert_ordered(&ev);
}

#[test]
fn hold_with_an_unchanged_chord_never_retriggers() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(
        t(0),
        start(vec![bass(Rhythm::Hold)], &[0, 0], ChordBars::One),
    );
    ev.extend(run_until(&mut e, &clock, 8 * BAR));
    assert_eq!(ons(&ev, BASS_ROUTE), [(0, 36, 100)]);
    assert!(offs(&ev, BASS_ROUTE).is_empty());
    // only Stop releases the drone
    let stop = at_time(&mut e, &clock, 8 * BAR + 5, Cmd::Stop);
    assert_eq!(
        stop[0].action,
        Action::AllNotesOff { port: None },
        "released by the port panic"
    );
}

#[test]
fn hold_changes_only_the_notes_that_differ_in_one_instant() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let spec = bass_on(BassTrigger::Chord, BassNotes::RootFifth, Rhythm::Hold);
    let mut ev = e.handle(t(0), start(vec![spec], &[0, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 4 * BAR));
    // C: {36, 43}, G: {43, 50}; 43 is common
    assert_eq!(
        ons(&ev, BASS_ROUTE),
        [
            (0, 36, 100),
            (0, 43, 100),
            (BAR, 50, 100),
            (2 * BAR, 36, 100),
            (3 * BAR, 50, 100),
            (4 * BAR, 36, 100)
        ]
    );
    assert_eq!(
        offs(&ev, BASS_ROUTE),
        [(BAR, 36), (2 * BAR, 50), (3 * BAR, 36), (4 * BAR, 50)]
    );
    assert_ordered(&ev);
    let sounding = assert_balanced(&ev);
    assert_eq!(sounding.values().filter(|&&s| s).count(), 2);
}

pub(crate) fn pad_chord(degrees: &[usize], index: usize) -> Vec<u8> {
    PartSpec::pad(PadConfig::default())
        .render(&prog(degrees))
        .unwrap()
        .remove(index)
}

fn pad_and_chord_bass() -> Vec<PartSpec> {
    vec![
        pad(steps(Rate::Bar, 900)),
        chord_bass(steps(Rate::Eighth, 500)),
    ]
}

pub(crate) fn notes_at(events: &[Timed], route: Route, at: u64) -> Vec<u8> {
    ons(events, route)
        .into_iter()
        .filter(|o| o.0 == at)
        .map(|o| o.1)
        .collect()
}

pub(crate) fn mute(part: PartId, muted: bool) -> Cmd {
    Cmd::SetMute { part, muted }
}

#[test]
fn replace_next_bar_changes_both_parts_in_the_same_bar() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(pad_and_chord_bass(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    let cmd = replace(
        pad_and_chord_bass(),
        &[4, 4],
        ChordBars::One,
        ApplyAt::NextBar,
    );
    assert!(at_time(&mut e, &clock, 500 * MS, cmd).is_empty());
    assert!(e.state().pending_replace);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    assert!(e.state().pending_replace, "waits for the bar boundary");
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    assert!(!e.state().pending_replace);

    let (pad_ons, bass_ons) = (ons(&ev, PAD_ROUTE), ons(&ev, BASS_ROUTE));
    let (c, g) = (pad_chord(&[0], 0), pad_chord(&[4], 0));
    assert!(pad_ons
        .iter()
        .filter(|o| o.0 < BAR)
        .all(|o| c.contains(&o.1)));
    assert!(bass_ons.iter().filter(|o| o.0 < BAR).all(|o| o.1 == 36));
    // both parts switch at the very same instant, to the new chord (not F of the old bar 1)
    assert_eq!(notes_at(&ev, PAD_ROUTE, BAR), g);
    assert_eq!(notes_at(&ev, BASS_ROUTE, BAR), [43]);
    assert!(pad_ons
        .iter()
        .filter(|o| o.0 >= BAR)
        .all(|o| g.contains(&o.1)));
    assert!(bass_ons.iter().filter(|o| o.0 >= BAR).all(|o| o.1 == 43));
    assert_ordered(&ev);
    assert_balanced(&ev);
}

#[test]
fn replace_next_sequence_changes_both_parts_at_the_loop_and_starts_at_chord_0() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(pad_and_chord_bass(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    let cmd = replace(
        pad_and_chord_bass(),
        &[5, 1, 4],
        ChordBars::One,
        ApplyAt::NextSequence,
    );
    assert!(at_time(&mut e, &clock, 500 * MS, cmd).is_empty());
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    assert!(e.state().pending_replace);
    // bar 1 still plays F of the old progression
    assert_eq!(notes_at(&ev, BASS_ROUTE, BAR), [41]);
    assert_eq!(notes_at(&ev, PAD_ROUTE, BAR), pad_chord(&[0, 3], 1));
    ev.extend(run_until(&mut e, &clock, 5 * BAR));
    assert!(!e.state().pending_replace);
    // new progression A, D, G from its chord 0 at the loop (bar 2), a 3-bar sequence
    for (bar, degree, bass_note) in [(2, 0, 45), (3, 1, 38), (4, 2, 43), (5, 0, 45)] {
        let at = bar * BAR;
        assert_eq!(notes_at(&ev, BASS_ROUTE, at), [bass_note], "bar {bar}");
        assert_eq!(
            notes_at(&ev, PAD_ROUTE, at),
            pad_chord(&[5, 1, 4], degree),
            "bar {bar}"
        );
    }
    assert_eq!((e.state().bar, e.state().chord_index), (5, 0));
    assert_balanced(&ev);
}

#[test]
fn immediate_retriggers_only_the_parts_that_sound_and_keeps_the_grid() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(pad_and_chord_bass(), &[0, 3], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_200 * MS));
    // 1.2 s: the Pad (gate until 1.8 s) sounds, the Bass step of 1.0 s ended at 1.125 s
    let cmd = replace(
        pad_and_chord_bass(),
        &[4, 4],
        ChordBars::One,
        ApplyAt::Immediate,
    );
    let swap = at_time(&mut e, &clock, 1_200 * MS, cmd);
    let g = pad_chord(&[4], 0);
    assert_eq!(
        offs(&swap, PAD_ROUTE),
        [(1_200 * MS, 48), (1_200 * MS, 52), (1_200 * MS, 55)]
    );
    assert_eq!(notes_at(&swap, PAD_ROUTE, 1_200 * MS), g);
    assert!(offs(&swap, BASS_ROUTE).is_empty() && ons(&swap, BASS_ROUTE).is_empty());
    ev.extend(swap);
    assert!(!e.state().pending_replace);
    ev.extend(run_until(&mut e, &clock, 2 * BAR));

    let late_bass: Vec<(u64, u8)> = ons(&ev, BASS_ROUTE)
        .into_iter()
        .filter(|o| o.0 > 1_200 * MS)
        .map(|o| (o.0, o.1))
        .collect();
    assert_eq!(late_bass.first(), Some(&(1_250 * MS, 43)));
    assert!(late_bass
        .iter()
        .all(|&(at, n)| at % (250 * MS) == 0 && n == 43));
    // the new pad chord ends at the original gate and the next bar starts on the grid
    assert!(offs(&ev, PAD_ROUTE).contains(&(1_800 * MS, g[0])));
    assert_eq!(notes_at(&ev, PAD_ROUTE, BAR), g);
    assert_balanced(&ev);
    assert_ordered(&ev);
}

#[test]
fn immediate_hold_changes_only_the_differing_notes() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let spec = bass_on(BassTrigger::Chord, BassNotes::RootFifth, Rhythm::Hold);
    let mut ev = e.handle(t(0), start(vec![spec], &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    let cmd = replace(vec![spec], &[4], ChordBars::One, ApplyAt::Immediate);
    let swap = at_time(&mut e, &clock, 500 * MS, cmd);
    // C {36, 43} -> G {43, 50}
    assert_eq!(offs(&swap, BASS_ROUTE), [(500 * MS, 36)]);
    assert_eq!(ons(&swap, BASS_ROUTE), [(500 * MS, 50, 100)]);
    ev.extend(swap);
    ev.extend(run_until(&mut e, &clock, 4 * BAR));
    assert_eq!(ons(&ev, BASS_ROUTE).len(), 3, "no retrigger on later bars");
}

#[test]
fn mute_silences_at_once_and_unmute_resumes_from_the_next_step() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let parts = vec![pad(steps(Rate::Bar, 900)), bass(steps(Rate::Eighth, 500))];
    let mut ev = e.handle(t(0), start(parts, &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_050 * MS));
    // 1.05 s: the Bass note of 1.0 s still sounds (until 1.125 s), the Pad chord too
    let muted = at_time(&mut e, &clock, 1_050 * MS, mute(PartId::Pad, true));
    assert_eq!(
        offs(&muted, PAD_ROUTE),
        [(1_050 * MS, 48), (1_050 * MS, 52), (1_050 * MS, 55)]
    );
    ev.extend(muted);
    let muted = at_time(&mut e, &clock, 1_050 * MS, mute(PartId::Bass, true));
    assert_eq!(offs(&muted, BASS_ROUTE), [(1_050 * MS, 36)]);
    ev.extend(muted);
    ev.extend(run_until(&mut e, &clock, 1_300 * MS));
    for part in PartId::ALL {
        let unmuted = at_time(&mut e, &clock, 1_300 * MS, mute(part, false));
        assert!(
            unmuted.is_empty(),
            "a stepped part resumes at its next step"
        );
    }
    ev.extend(run_until(&mut e, &clock, BAR));

    let bass_after: Vec<u64> = on_times(&ev, BASS_ROUTE)
        .into_iter()
        .filter(|&at| at > 1_000 * MS)
        .collect();
    assert_eq!(bass_after, [1_500 * MS, 1_750 * MS, 2_000 * MS]);
    // the Pad skips the rest of bar 0 (it has no later step) and sounds again in bar 1
    assert_eq!(on_times(&ev, PAD_ROUTE), [0, 0, 0, BAR, BAR, BAR]);
    assert_balanced(&ev);
}

#[test]
fn mute_and_unmute_a_hold_part_are_immediate() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(vec![bass(Rhythm::Hold)], &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_000 * MS));
    let muted = at_time(&mut e, &clock, 1_000 * MS, mute(PartId::Bass, true));
    assert_eq!(offs(&muted, BASS_ROUTE), [(1_000 * MS, 36)]);
    ev.extend(muted);
    ev.extend(run_until(&mut e, &clock, 3_200 * MS));
    assert!(e.parts_state().parts[0].muted);
    let unmuted = at_time(&mut e, &clock, 3_200 * MS, mute(PartId::Bass, false));
    assert_eq!(ons(&unmuted, BASS_ROUTE), [(3_200 * MS, 36, 100)]);
    ev.extend(unmuted);
    ev.extend(run_until(&mut e, &clock, 8 * BAR));
    assert_eq!(ons(&ev, BASS_ROUTE).len(), 2);
    assert_balanced(&ev);
}

#[test]
fn live_changes_also_reach_a_queued_replacement() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(pad_and_chord_bass(), &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 100 * MS));
    let cmd = replace(pad_and_chord_bass(), &[4], ChordBars::One, ApplyAt::NextBar);
    at_time(&mut e, &clock, 100 * MS, cmd);
    ev.extend(at_time(&mut e, &clock, 200 * MS, mute(PartId::Bass, true)));
    let quiet = Cmd::SetVelocity {
        part: PartId::Pad,
        velocity: 64,
    };
    at_time(&mut e, &clock, 300 * MS, quiet);
    ev.extend(run_until(&mut e, &clock, 2 * BAR));
    assert!(ons(&ev, BASS_ROUTE).iter().all(|o| o.0 < 200 * MS));
    assert_eq!(notes_at(&ev, PAD_ROUTE, BAR), pad_chord(&[4], 0));
    assert!(ons(&ev, PAD_ROUTE)
        .iter()
        .filter(|o| o.0 == BAR)
        .all(|o| o.2 == 64));
    assert!(e
        .parts_state()
        .parts
        .iter()
        .any(|p| p.id == PartId::Bass && p.muted));
}

#[test]
fn chord_bars_two_changes_the_chord_every_two_bars() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let parts = vec![pad(steps(Rate::Bar, 900)), chord_bass(Rhythm::Hold)];
    let mut ev = e.handle(t(0), start(parts, &[0, 3, 4], ChordBars::Two));
    ev.extend(run_until(&mut e, &clock, BAR));
    assert_eq!((e.state().bar, e.state().chord_index), (1, 0));
    ev.extend(run_until(&mut e, &clock, 2 * BAR));
    assert_eq!((e.state().bar, e.state().chord_index), (2, 1));
    ev.extend(run_until(&mut e, &clock, 6 * BAR));
    assert_eq!(
        ons(&ev, BASS_ROUTE),
        [
            (0, 36, 100),
            (2 * BAR, 41, 100),
            (4 * BAR, 43, 100),
            (6 * BAR, 36, 100)
        ]
    );
    assert_eq!(
        offs(&ev, BASS_ROUTE),
        [(2 * BAR, 36), (4 * BAR, 41), (6 * BAR, 43)]
    );
    // the Pad (a chord per bar) repeats the chord in the second bar and moves on after it
    assert_eq!(notes_at(&ev, PAD_ROUTE, 0), notes_at(&ev, PAD_ROUTE, BAR));
    assert_eq!(notes_at(&ev, PAD_ROUTE, 2 * BAR), pad_chord(&[0, 3, 4], 1));
    assert_eq!(notes_at(&ev, PAD_ROUTE, 3 * BAR), pad_chord(&[0, 3, 4], 1));
    assert_eq!(notes_at(&ev, PAD_ROUTE, 4 * BAR), pad_chord(&[0, 3, 4], 2));
    assert_eq!(e.parts_state().chord_bars, ChordBars::Two);
}

#[test]
fn next_sequence_counts_chord_bars_and_a_hold_keeps_its_notes_across_the_swap() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let parts = || vec![chord_bass(Rhythm::Hold)];
    let mut ev = e.handle(t(0), start(parts(), &[0, 3, 4], ChordBars::Two));
    ev.extend(run_until(&mut e, &clock, 1_000 * MS));
    // a sequence is 3 chords x 2 bars = 6 bars; the swap waits for bar 6
    let cmd = replace(parts(), &[3], ChordBars::One, ApplyAt::NextSequence);
    ev.extend(at_time(&mut e, &clock, 1_000 * MS, cmd));
    ev.extend(run_until(&mut e, &clock, 8 * BAR));
    assert_eq!(
        ons(&ev, BASS_ROUTE),
        [
            (0, 36, 100),
            (2 * BAR, 41, 100),
            (4 * BAR, 43, 100),
            (6 * BAR, 41, 100)
        ]
    );
    assert_eq!(
        offs(&ev, BASS_ROUTE),
        [(2 * BAR, 36), (4 * BAR, 41), (6 * BAR, 43)]
    );
    assert_eq!(e.parts_state().chord_bars, ChordBars::One);
}

#[test]
fn gate_stays_within_one_tick_and_the_step_minus_one_tick() {
    let gates = [0, 1, 500, 900, 999, 1000, u16::MAX];
    for rate in Rate::ALL {
        for gate in gates {
            let mut e = Engine::new(Config::default());
            let cmd = start(vec![bass(steps(rate, gate))], &[0], ChordBars::One);
            let mut ev = e.handle(t(0), cmd);
            ev.extend(e.poll(t(BAR - 1)));
            let (step, gate_len) = (rate.ticks(), gate_ticks(rate.ticks(), gate));
            assert!((1..step).contains(&gate_len), "{rate:?} {gate}");
            let (on, off) = (on_times(&ev, BASS_ROUTE), offs(&ev, BASS_ROUTE));
            assert_eq!(on.len(), rate.steps_per_bar() as usize);
            assert_eq!(off.len(), on.len());
            for i in 0..on.len() as u32 {
                let next = tick_time(0, BAR, (i + 1) * step);
                let off_at = tick_time(0, BAR, i * step + gate_len);
                assert_eq!(on[i as usize], tick_time(0, BAR, i * step));
                assert_eq!(off[i as usize].0, off_at, "{rate:?} {gate}");
                assert!(on[i as usize] < off_at && off_at < next, "{rate:?} {gate}");
            }
            assert_ordered(&ev);
        }
    }
    assert_eq!(TICKS_PER_BAR, 1920);
}

#[test]
fn route_change_releases_the_old_route_first_and_a_hold_follows_at_once() {
    let new = Route::new(1, 5);
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(vec![bass(Rhythm::Hold)], &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 1_000 * MS));
    let cmd = Cmd::SetRoute {
        part: PartId::Bass,
        route: new,
    };
    let moved = at_time(&mut e, &clock, 1_000 * MS, cmd);
    let at = t(1_000 * MS);
    assert_eq!(
        moved,
        [
            Timed {
                at,
                action: Action::NoteOff {
                    route: BASS_ROUTE,
                    note: 36
                }
            },
            Timed {
                at,
                action: Action::ChannelNotesOff { route: BASS_ROUTE }
            },
            Timed {
                at,
                action: Action::NoteOn {
                    route: new,
                    note: 36,
                    velocity: 100
                }
            },
        ]
    );
    assert_eq!(e.parts_state().parts[0].route, new);
    ev.extend(moved);
    ev.extend(run_until(&mut e, &clock, 4 * BAR));
    assert_eq!(ons(&ev, BASS_ROUTE).len() + ons(&ev, new).len(), 2);
    assert_balanced(&ev);
}

#[test]
fn route_change_of_a_stepped_part_goes_to_the_new_route_from_the_next_step() {
    let new = Route::new(0, 7);
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let cmd = start(vec![bass(steps(Rate::Eighth, 500))], &[0], ChordBars::One);
    let mut ev = e.handle(t(0), cmd);
    ev.extend(run_until(&mut e, &clock, 1_050 * MS));
    let cmd = Cmd::SetRoute {
        part: PartId::Bass,
        route: new,
    };
    let moved = at_time(&mut e, &clock, 1_050 * MS, cmd);
    assert_eq!(offs(&moved, BASS_ROUTE), [(1_050 * MS, 36)]);
    assert!(moved
        .iter()
        .any(|e| e.action == Action::ChannelNotesOff { route: BASS_ROUTE }));
    assert!(ons(&moved, new).is_empty());
    ev.extend(moved);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    assert_eq!(on_times(&ev, new).first(), Some(&(1_250 * MS)));
    assert!(on_times(&ev, BASS_ROUTE).iter().all(|&at| at <= 1_000 * MS));
    assert!(offs(&ev, BASS_ROUTE)
        .iter()
        .all(|&(at, _)| at <= 1_050 * MS));
    assert_balanced(&ev);
}

#[test]
fn invalid_route_changes_are_refused_without_effect() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let parts = vec![pad(steps(Rate::Bar, 900)), bass(Rhythm::Hold)];
    e.handle(t(0), start(parts, &[0], ChordBars::One));
    let before = e.parts_state();
    for route in [PAD_ROUTE, Route::new(1, 16)] {
        let cmd = Cmd::SetRoute {
            part: PartId::Bass,
            route,
        };
        assert!(
            at_time(&mut e, &clock, 100 * MS, cmd).is_empty(),
            "{route:?}"
        );
    }
    let after = e.parts_state();
    assert_eq!(after.parts, before.parts);
    assert_eq!(after.rejected, 2);
    // the same route again is a no-op, not a refusal
    let same = Cmd::SetRoute {
        part: PartId::Bass,
        route: BASS_ROUTE,
    };
    assert!(at_time(&mut e, &clock, 200 * MS, same).is_empty());
    assert_eq!(e.parts_state().rejected, 2);
}

#[test]
fn velocity_applies_to_the_next_notes_only_and_accents_follow_it() {
    let rhythm = Rhythm::Steps {
        rate: Rate::Eighth,
        gate_permille: 500,
        accent: Accent::OnBeat,
    };
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(vec![bass(rhythm)], &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 300 * MS));
    let set = |velocity| Cmd::SetVelocity {
        part: PartId::Bass,
        velocity,
    };
    let change = at_time(&mut e, &clock, 300 * MS, set(110));
    assert!(change.is_empty(), "sounding notes are not retriggered");
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let vel: Vec<(u64, u8)> = ons(&ev, BASS_ROUTE).iter().map(|o| (o.0, o.2)).collect();
    assert_eq!(
        vel[..6],
        [
            (0, 120),
            (250 * MS, 100),
            (500 * MS, 127),
            (750 * MS, 110),
            (1_000 * MS, 127),
            (1_250 * MS, 110)
        ]
    );
    // out-of-range values are clamped (0 would be a NOTE OFF on the wire)
    for (given, stored) in [(0, 1), (200, 127)] {
        at_time(&mut e, &clock, 1_400 * MS, set(given));
        assert_eq!(e.parts_state().parts[0].velocity, stored);
    }
}

#[test]
fn velocity_of_a_hold_part_changes_without_a_retrigger() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let spec = bass_on(BassTrigger::Chord, BassNotes::Root, Rhythm::Hold);
    e.handle(t(0), start(vec![spec], &[0, 3], ChordBars::One));
    let cmd = Cmd::SetVelocity {
        part: PartId::Bass,
        velocity: 40,
    };
    assert!(at_time(&mut e, &clock, 100 * MS, cmd).is_empty());
    let next = run_until(&mut e, &clock, BAR);
    assert_eq!(ons(&next, BASS_ROUTE), [(BAR, 41, 40)]);
}

#[test]
fn refused_commands_change_nothing_and_are_counted() {
    let mut e = Engine::new(Config::default());
    let valid = vec![pad(Rhythm::default()), bass(Rhythm::Hold)];
    let mut dup_route = valid.clone();
    dup_route[1].route = dup_route[0].route;
    let mut dup_id = valid.clone();
    dup_id[1] = PartSpec {
        route: Route::new(1, 3),
        ..pad(Rhythm::default())
    };
    let mut mismatch = valid.clone();
    mismatch[1].id = PartId::Pad;
    let bad_pad = vec![PartSpec::pad(PadConfig {
        voices: 0,
        ..PadConfig::default()
    })];
    let cases: Vec<(Vec<PartSpec>, &[usize])> = vec![
        (dup_route, &[0]),
        (dup_id, &[0]),
        (mismatch, &[0]),
        (vec![], &[0]),
        (valid, &[]),
        (bad_pad, &[0]),
    ];
    for (n, (parts, degrees)) in cases.iter().enumerate() {
        let ev = e.handle(t(0), start(parts.clone(), degrees, ChordBars::One));
        assert!(ev.is_empty() && !e.state().playing, "case {n}");
        assert_eq!(e.parts_state().rejected, n as u64 + 1);
    }
    // a refused replacement leaves the running plan and the queue alone
    e.handle(
        t(0),
        start(vec![pad(Rhythm::default())], &[0], ChordBars::One),
    );
    let state = e.state();
    let bad = replace(vec![], &[0], ChordBars::One, ApplyAt::NextBar);
    assert!(e.handle(t(100 * MS), bad).is_empty());
    assert_eq!(e.state(), state);
    assert!(!e.state().pending_replace);
    assert_eq!(e.parts_state().rejected, cases.len() as u64 + 1);
    // while stopped a replacement is ignored, not counted
    e.handle(t(200 * MS), Cmd::Stop);
    let before = e.parts_state().rejected;
    let parts = vec![pad(Rhythm::default())];
    let ignored = replace(parts, &[0], ChordBars::One, ApplyAt::Immediate);
    assert!(e.handle(t(300 * MS), ignored).is_empty());
    assert_eq!(e.parts_state().rejected, before);
    assert!(!e.state().playing);
}

#[test]
fn parts_state_describes_the_parts_and_empties_on_stop() {
    let mut e = Engine::new(Config::default());
    assert_eq!(e.parts_state().parts, []);
    let mut hold = bass_on(BassTrigger::Chord, BassNotes::RootFifth, Rhythm::Hold);
    hold.velocity = 90;
    hold.muted = true;
    let parts = vec![hold, pad(Rhythm::default())];
    e.handle(t(0), start(parts, &[0, 4], ChordBars::Four));
    let state = e.parts_state();
    assert_eq!(state.chord_bars, ChordBars::Four);
    let ids: Vec<PartId> = state.parts.iter().map(|p| p.id).collect();
    assert_eq!(ids, [PartId::Pad, PartId::Bass], "ordered Pad, Bass");
    let bass = &state.parts[1];
    assert_eq!(
        (bass.route, bass.muted, bass.velocity),
        (BASS_ROUTE, true, 90)
    );
    assert_eq!(bass.notes, [36, 43]);
    assert_eq!(state.parts[0].notes, pad_chord(&[0, 4], 0));
    let stop = e.handle(t(BAR), Cmd::Stop);
    assert_eq!(stop[0].action, Action::AllNotesOff { port: None });
    assert_eq!(e.parts_state().parts, []);
    assert_eq!(e.next_deadline(), None);
    for cmd in [
        mute(PartId::Pad, true),
        Cmd::SetVelocity {
            part: PartId::Pad,
            velocity: 1,
        },
        Cmd::SetRoute {
            part: PartId::Pad,
            route: Route::new(0, 9),
        },
    ] {
        assert!(e.handle(t(BAR), cmd).is_empty());
    }
}

#[test]
fn restart_with_parts_silences_the_running_ones_first() {
    let mut e = Engine::new(Config::default());
    e.handle(t(0), start(pad_and_chord_bass(), &[0], ChordBars::One));
    let ev = e.handle(
        t(500 * MS),
        start(pad_and_chord_bass(), &[3], ChordBars::One),
    );
    assert_eq!(ev[0].action, Action::AllNotesOff { port: None });
    assert_eq!(notes_at(&ev, BASS_ROUTE, 500 * MS), [41]);
    assert_eq!(e.state().bar, 0);
    // the grid restarts at the new Start: the next event is the Bass gate of the first step
    assert_eq!(e.next_deadline(), Some(t(500 * MS + 125 * MS)));
}

mod with_outputs {
    use super::*;
    use crate::outputs::Outputs;
    use crate::scheduler::{apply, dispatch};
    use crate::MockMidi;

    fn count(msgs: &[Vec<u8>], status: u8) -> usize {
        msgs.iter().filter(|m| m[0] & 0xF0 == status).count()
    }

    fn drive(e: &mut Engine, o: &mut Outputs, clock: &VirtualClock, until: u64) {
        while let Some(d) = e.next_deadline() {
            if d > t(until) {
                break;
            }
            clock.set(d);
            for ev in e.poll(d) {
                apply(o, ev.action);
            }
        }
    }

    fn send(e: &mut Engine, o: &mut Outputs, clock: &VirtualClock, at: u64, cmd: Cmd) {
        drive(e, o, clock, at);
        clock.set(t(at));
        dispatch(e, o, t(at), cmd);
    }

    #[test]
    fn stop_releases_the_notes_of_both_parts_on_both_ports() {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let mut o = Outputs::pad_bass(a.clone(), b.clone());
        let (mut e, clock) = (Engine::new(Config::default()), VirtualClock::new());
        let parts = vec![pad(steps(Rate::Bar, 900)), bass(Rhythm::Hold)];
        send(
            &mut e,
            &mut o,
            &clock,
            0,
            start(parts, &[0], ChordBars::One),
        );
        drive(&mut e, &mut o, &clock, 500 * MS);
        assert_eq!(o.active_notes(0).len(), 3);
        assert_eq!(o.active_notes(1), [(1, 36)]);
        send(&mut e, &mut o, &clock, 500 * MS, Cmd::Stop);
        assert!(o.active_notes(0).is_empty() && o.active_notes(1).is_empty());
        for m in [&a, &b] {
            let msgs = m.messages();
            assert_eq!(count(&msgs, 0x90), count(&msgs, 0x80));
        }
        assert!(a.messages().contains(&vec![0xB0, 123, 0]));
        assert!(b.messages().contains(&vec![0xB1, 123, 0]));
    }

    #[test]
    fn routes_on_a_missing_port_are_refused_before_the_engine_sees_them() {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let mut o = Outputs::pad_bass(a.clone(), b.clone());
        let (mut e, clock) = (Engine::new(Config::default()), VirtualClock::new());
        let mut lost = bass(Rhythm::Hold);
        lost.route = Route::new(7, 0);
        let parts = vec![pad(Rhythm::default()), lost];
        send(
            &mut e,
            &mut o,
            &clock,
            0,
            start(parts, &[0], ChordBars::One),
        );
        assert!(!e.state().playing);
        assert_eq!(e.parts_state().rejected, 1);

        let good = vec![pad(Rhythm::default()), bass(Rhythm::Hold)];
        send(
            &mut e,
            &mut o,
            &clock,
            BAR,
            start(good, &[0], ChordBars::One),
        );
        assert!(e.state().playing);
        let moved = Cmd::SetRoute {
            part: PartId::Bass,
            route: Route::new(2, 0),
        };
        send(&mut e, &mut o, &clock, BAR + 10, moved);
        assert_eq!(e.parts_state().rejected, 2);
        assert_eq!(e.parts_state().parts[1].route, BASS_ROUTE);
        assert_eq!(o.active_notes(1), [(1, 36)], "still sounding where it was");
    }

    #[test]
    fn a_route_change_moves_the_drone_to_the_new_port_and_registers_its_channel() {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let mut o = Outputs::pad_bass(a.clone(), b.clone());
        let (mut e, clock) = (Engine::new(Config::default()), VirtualClock::new());
        let parts = vec![pad(Rhythm::default()), bass(Rhythm::Hold)];
        send(
            &mut e,
            &mut o,
            &clock,
            0,
            start(parts, &[0], ChordBars::One),
        );
        let moved = Cmd::SetRoute {
            part: PartId::Bass,
            route: Route::new(0, 3),
        };
        send(&mut e, &mut o, &clock, 100 * MS, moved);
        assert!(o.active_notes(1).is_empty());
        assert!(o.active_notes(0).contains(&(3, 36)));
        assert!(b.messages().contains(&vec![0x81, 36, 0]));
        assert!(
            b.messages().contains(&vec![0xB1, 123, 0]),
            "CC 123 on the old channel"
        );
        assert!(a.messages().contains(&vec![0x93, 36, 100]));
        // the new channel is now part of every panic, also the one on drop
        drop(o);
        assert!(a.messages().contains(&vec![0x83, 36, 0]));
        assert!(a.messages().contains(&vec![0xB3, 123, 0]));
        for m in [&a, &b] {
            let msgs = m.messages();
            assert_eq!(count(&msgs, 0x90), count(&msgs, 0x80));
        }
    }
}
