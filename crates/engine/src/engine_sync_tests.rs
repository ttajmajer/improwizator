//! Engine tests of the MIDI clock on the virtual clock, 120 BPM (a bar is
//! exactly 2 s), tolerance 0: every time is compared as whole nanoseconds against `pulse_time`.

use crate::clock::VirtualClock;
use crate::engine::{Action, ApplyAt, Cmd, Config, Engine, Timed};
use crate::engine_parts_tests::{
    assert_balanced, at_time, chord_bass, pad, run_until, start, steps, t, BAR, MS,
};
use crate::grid::Rate;
use crate::parts::ChordBars;
use crate::sync::{
    pulse_time, PortSet, SyncConfig, MIDI_CLOCK, MIDI_START, MIDI_STOP, PULSES_PER_BAR, SYNC_PORT,
};

fn engine() -> (Engine, VirtualClock) {
    (Engine::new(Config::default()), VirtualClock::new())
}

fn on(ports: &[usize]) -> SyncConfig {
    let mut targets = PortSet::new();
    for &p in ports {
        targets.insert(p);
    }
    SyncConfig {
        enabled: true,
        targets,
    }
}

fn sync_on() -> SyncConfig {
    on(&[SYNC_PORT])
}

fn off() -> SyncConfig {
    SyncConfig {
        enabled: false,
        ..sync_on()
    }
}

fn two_parts() -> Vec<crate::parts::PartSpec> {
    vec![
        pad(steps(Rate::Bar, 900)),
        chord_bass(steps(Rate::Eighth, 500)),
    ]
}

/// Real-time messages as (time in ns, byte, ports).
fn rt(events: &[Timed]) -> Vec<(u64, u8, Vec<usize>)> {
    events
        .iter()
        .filter_map(|e| match e.action {
            Action::Realtime { ports, byte } => Some((
                e.at.as_nanos() as u64,
                byte,
                ports.iter().collect::<Vec<_>>(),
            )),
            _ => None,
        })
        .collect()
}

fn starts(events: &[Timed]) -> Vec<(u64, u8, Vec<usize>)> {
    rt(events)
        .into_iter()
        .filter(|m| m.1 == MIDI_START)
        .collect()
}

fn bytes(events: &[Timed], byte: u8) -> Vec<u64> {
    rt(events)
        .into_iter()
        .filter(|m| m.1 == byte)
        .map(|m| m.0)
        .collect()
}

fn position(events: &[Timed], pred: impl Fn(&Action) -> bool) -> usize {
    events
        .iter()
        .position(|e| pred(&e.action))
        .expect("event present")
}

fn is_byte(action: &Action, byte: u8) -> bool {
    matches!(action, Action::Realtime { byte: b, .. } if *b == byte)
}

/// Plays `bars` bars from time 0 with the clock enabled before the start.
fn play(bars: u64, parts: Vec<crate::parts::PartSpec>) -> Vec<Timed> {
    let (mut e, clock) = engine();
    let mut ev = e.handle(t(0), Cmd::SetSync(sync_on()));
    ev.extend(e.handle(t(0), start(parts, &[0, 3, 4], ChordBars::One)));
    ev.extend(run_until(&mut e, &clock, bars * BAR - 1));
    ev
}

#[test]
fn a_disabled_clock_emits_nothing_and_changes_no_note() {
    let (mut plain, clock) = engine();
    let mut a = plain.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    a.extend(run_until(&mut plain, &clock, 4 * BAR - 1));

    let (mut with, clock) = engine();
    let mut b = with.handle(t(0), Cmd::SetSync(off()));
    b.extend(with.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One)));
    b.extend(run_until(&mut with, &clock, 4 * BAR - 1));

    assert!(rt(&b).is_empty());
    assert_eq!(a, b);
    assert_eq!(with.sync_state().running, PortSet::new());
    assert!(!with.sync_state().enabled());
}

#[test]
fn the_clock_is_off_by_default() {
    let (e, _) = engine();
    assert!(!e.sync_state().enabled());
    assert!(e.sync_state().running.is_empty());
}

#[test]
fn ninety_six_pulses_per_bar_at_the_pulse_times_exactly() {
    let ev = play(3, two_parts());
    let clocks = bytes(&ev, MIDI_CLOCK);
    assert_eq!(clocks.len(), 3 * PULSES_PER_BAR as usize);
    for (i, &at) in clocks.iter().enumerate() {
        let (bar, k) = (i as u64 / 96, i as u32 % 96);
        assert_eq!(at, pulse_time(bar * BAR, BAR, k), "pulse {i}");
    }
    // 120 BPM: a quarter note is 24 pulses = exactly 500 ms
    assert_eq!(clocks[24] - clocks[0], 500 * MS);
    assert!(rt(&ev)
        .iter()
        .all(|m| m.2 == vec![SYNC_PORT] || m.1 == MIDI_START));
}

#[test]
fn start_comes_at_bar_zero_before_the_first_clock_and_the_first_note() {
    let ev = play(1, two_parts());
    let starts = bytes(&ev, MIDI_START);
    assert_eq!(starts, vec![0]);
    let start_at = position(&ev, |a| is_byte(a, MIDI_START));
    let first_clock = position(&ev, |a| is_byte(a, MIDI_CLOCK));
    let first_on = position(&ev, |a| matches!(a, Action::NoteOn { .. }));
    assert_eq!(start_at, 0);
    assert!(start_at < first_clock && first_clock < first_on);
    assert_eq!(ev[first_clock].at, ev[first_on].at);
}

#[test]
fn stop_sends_0xfc_at_once_and_no_clock_follows() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(sync_on()));
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, BAR + 300 * MS));
    let stop = at_time(&mut e, &clock, BAR + 300 * MS, Cmd::Stop);
    let stops = rt(&stop);
    assert_eq!(stops, vec![(BAR + 300 * MS, MIDI_STOP, vec![SYNC_PORT])]);
    assert!(e.sync_state().running.is_empty());
    ev.extend(stop);
    ev.extend(run_until(&mut e, &clock, 5 * BAR));
    let last_stop = ev
        .iter()
        .rposition(|e| is_byte(&e.action, MIDI_STOP))
        .unwrap();
    assert!(ev[last_stop + 1..]
        .iter()
        .all(|e| !matches!(e.action, Action::Realtime { .. })));
    assert_eq!(bytes(&ev, MIDI_START).len(), 1);
    // clocks of bars 0 (96) and 1 up to 300 ms (pulses at 20.83 ms spacing: 0..=14)
    assert_eq!(bytes(&ev, MIDI_CLOCK).len(), 96 + 15);
    assert!(e.next_deadline().is_none());
}

#[test]
fn shutdown_stops_the_clock_too_and_a_stopped_engine_sends_nothing() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(sync_on()));
    e.handle(t(0), start(two_parts(), &[0], ChordBars::One));
    let sd = at_time(&mut e, &clock, 100 * MS, Cmd::Shutdown);
    assert_eq!(rt(&sd), vec![(100 * MS, MIDI_STOP, vec![SYNC_PORT])]);
    // nothing running: a second Stop, and a Stop of an engine that never ran, send no byte
    assert!(rt(&at_time(&mut e, &clock, 200 * MS, Cmd::Stop)).is_empty());
    let (mut fresh, _) = engine();
    assert!(rt(&fresh.handle(t(0), Cmd::Stop)).is_empty());
}

#[test]
fn the_order_is_clock_then_note_off_then_note_on_in_the_same_nanosecond() {
    // Pad: one chord a bar, gate 250 = NOTE OFF at tick 480 (pulse 24); Bass: quarters, NOTE ON
    // at tick 480 too.
    let parts = vec![
        pad(steps(Rate::Bar, 250)),
        chord_bass(steps(Rate::Quarter, 500)),
    ];
    let ev = play(2, parts);
    let rank = |a: &Action| match a {
        Action::Realtime { .. } => 0,
        Action::NoteOff { .. } => 1,
        Action::NoteOn { .. } => 2,
        _ => panic!("unexpected {a:?}"),
    };
    let mut triple = 0;
    for w in ev.windows(2) {
        assert!(w[0].at <= w[1].at);
        if w[0].at == w[1].at {
            assert!(rank(&w[0].action) <= rank(&w[1].action), "{w:?}");
        }
    }
    for at in [500 * MS, BAR + 500 * MS] {
        let here: Vec<_> = ev.iter().filter(|e| e.at == t(at)).collect();
        let mut kinds: Vec<_> = here.iter().map(|e| rank(&e.action)).collect();
        kinds.dedup();
        assert_eq!(kinds, vec![0, 1, 2], "at {at}: {here:?}");
        triple += 1;
    }
    assert_eq!(triple, 2);
}

#[test]
fn a_bpm_change_changes_the_pulse_spacing_from_the_next_bar() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(sync_on()));
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 700 * MS));
    ev.extend(at_time(&mut e, &clock, 700 * MS, Cmd::SetBpm(60.0)));
    ev.extend(run_until(&mut e, &clock, BAR + 4 * BAR - 1));
    let clocks = bytes(&ev, MIDI_CLOCK);
    // bar 0 keeps 120 BPM, bar 1 (from 2 s) lasts 4 s at 60 BPM
    assert_eq!(clocks.len(), 96 + 96 + 96);
    for k in 0..96 {
        assert_eq!(clocks[k], pulse_time(0, BAR, k as u32), "bar 0 pulse {k}");
        assert_eq!(
            clocks[96 + k],
            pulse_time(BAR, 2 * BAR, k as u32),
            "bar 1 pulse {k}"
        );
        assert_eq!(
            clocks[192 + k],
            pulse_time(3 * BAR, 2 * BAR, k as u32),
            "bar 2 pulse {k}"
        );
    }
    assert_eq!(clocks[96 + 1] - clocks[96], 2 * BAR / 96);
}

#[test]
fn enabling_in_the_middle_of_a_bar_starts_on_the_next_bar_boundary() {
    let (mut e, clock) = engine();
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 700 * MS));
    let enable = at_time(&mut e, &clock, 700 * MS, Cmd::SetSync(sync_on()));
    assert!(rt(&enable).is_empty(), "nothing before the boundary");
    assert!(e.sync_state().enabled() && e.sync_state().running.is_empty());
    ev.extend(enable);
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    assert_eq!(bytes(&ev, MIDI_START), vec![BAR]);
    let clocks = bytes(&ev, MIDI_CLOCK);
    assert_eq!(clocks.len(), 96);
    assert_eq!(clocks[0], BAR);
    let start_at = position(&ev, |a| is_byte(a, MIDI_START));
    let first_clock = position(&ev, |a| is_byte(a, MIDI_CLOCK));
    let first_on_bar1 = ev
        .iter()
        .position(|x| x.at == t(BAR) && matches!(x.action, Action::NoteOn { .. }))
        .unwrap();
    assert!(start_at < first_clock && first_clock < first_on_bar1);
    assert_eq!(e.sync_state().running.iter().collect::<Vec<_>>(), [3]);
}

#[test]
fn disabling_in_the_middle_of_a_bar_stops_at_once_and_drops_the_rest_of_the_bar() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(sync_on()));
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, BAR + 500 * MS));
    let disable = at_time(&mut e, &clock, BAR + 510 * MS, Cmd::SetSync(off()));
    let stops = rt(&disable);
    assert_eq!(stops, vec![(BAR + 510 * MS, MIDI_STOP, vec![SYNC_PORT])]);
    ev.extend(disable);
    ev.extend(run_until(&mut e, &clock, 4 * BAR));
    let last_clock = *bytes(&ev, MIDI_CLOCK).last().unwrap();
    assert!(last_clock <= BAR + 510 * MS, "{last_clock}");
    assert_eq!(bytes(&ev, MIDI_STOP).len(), 1);
    // the notes were not touched
    assert!(ev
        .iter()
        .any(|x| x.at == t(3 * BAR) && matches!(x.action, Action::NoteOn { .. })));
    // and re-enabling starts on the next boundary with a new Start
    let again = at_time(&mut e, &clock, 4 * BAR + MS, Cmd::SetSync(sync_on()));
    assert!(rt(&again).is_empty());
    let more = run_until(&mut e, &clock, 5 * BAR);
    assert_eq!(bytes(&more, MIDI_START), vec![5 * BAR]);
}

#[test]
fn replace_never_sends_start_and_keeps_every_pulse() {
    for when in [ApplyAt::NextBar, ApplyAt::NextSequence, ApplyAt::Immediate] {
        let (mut e, clock) = engine();
        e.handle(t(0), Cmd::SetSync(sync_on()));
        let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
        ev.extend(run_until(&mut e, &clock, BAR + 700 * MS));
        ev.extend(at_time(
            &mut e,
            &clock,
            BAR + 700 * MS,
            crate::engine_parts_tests::replace(two_parts(), &[0, 4], ChordBars::One, when),
        ));
        ev.extend(run_until(&mut e, &clock, 6 * BAR - 1));
        assert_eq!(bytes(&ev, MIDI_START), vec![0], "{when:?}");
        let clocks = bytes(&ev, MIDI_CLOCK);
        assert_eq!(clocks.len(), 6 * 96, "{when:?}");
        for (i, &at) in clocks.iter().enumerate() {
            assert_eq!(
                at,
                pulse_time((i as u64 / 96) * BAR, BAR, i as u32 % 96),
                "{when:?} {i}"
            );
        }
        assert!(bytes(&ev, MIDI_STOP).is_empty());
    }
}

#[test]
fn a_restart_while_playing_sends_start_again_without_a_stop() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(sync_on()));
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, BAR + 300 * MS));
    ev.extend(at_time(
        &mut e,
        &clock,
        BAR + 300 * MS,
        start(two_parts(), &[0, 3], ChordBars::One),
    ));
    ev.extend(run_until(&mut e, &clock, 3 * BAR));
    assert_eq!(bytes(&ev, MIDI_START), vec![0, BAR + 300 * MS]);
    assert!(bytes(&ev, MIDI_STOP).is_empty());
    // the new bar 0 pulses start at the restart instant
    let after: Vec<u64> = bytes(&ev, MIDI_CLOCK)
        .into_iter()
        .filter(|&a| a >= BAR + 300 * MS)
        .collect();
    assert_eq!(after[0], BAR + 300 * MS);
    assert_eq!(after[1], pulse_time(BAR + 300 * MS, BAR, 1));
}

#[test]
fn panic_and_mute_leave_the_clock_alone() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(sync_on()));
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 300 * MS));
    let panic = at_time(&mut e, &clock, 300 * MS, Cmd::Panic);
    assert!(rt(&panic).is_empty());
    let mute = at_time(
        &mut e,
        &clock,
        310 * MS,
        Cmd::SetMute {
            part: crate::parts::PartId::Pad,
            muted: true,
        },
    );
    assert!(rt(&mute).is_empty());
    ev.extend(panic);
    ev.extend(mute);
    ev.extend(at_time(
        &mut e,
        &clock,
        320 * MS,
        Cmd::SetVelocity {
            part: crate::parts::PartId::Bass,
            velocity: 50,
        },
    ));
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    let clocks = bytes(&ev, MIDI_CLOCK);
    assert_eq!(clocks.len(), 192);
    for (i, &at) in clocks.iter().enumerate() {
        assert_eq!(
            at,
            pulse_time((i as u64 / 96) * BAR, BAR, i as u32 % 96),
            "{i}"
        );
    }
    assert!(e.sync_state().running.contains(SYNC_PORT));
}

#[test]
fn the_setting_is_kept_while_stopped_and_used_by_the_next_start() {
    let (mut e, clock) = engine();
    assert!(e.handle(t(0), Cmd::SetSync(sync_on())).is_empty());
    assert!(e.sync_state().enabled());
    assert!(e.sync_state().running.is_empty());
    let ev0 = e.handle(t(MS), start(two_parts(), &[0], ChordBars::One));
    assert_eq!(starts(&ev0), vec![(MS, MIDI_START, vec![SYNC_PORT])]);
    let _ = run_until(&mut e, &clock, 3 * BAR);
    e.handle(t(3 * BAR), Cmd::Stop);
    let ev1 = e.handle(t(4 * BAR), start(two_parts(), &[0], ChordBars::One));
    assert_eq!(starts(&ev1), vec![(4 * BAR, MIDI_START, vec![SYNC_PORT])]);
}

#[test]
fn changing_the_targets_stops_the_removed_and_starts_the_added_on_the_next_bar() {
    let (mut e, clock) = engine();
    e.handle(t(0), Cmd::SetSync(on(&[3])));
    let mut ev = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, 500 * MS));
    // add port 0
    let add = at_time(&mut e, &clock, 500 * MS, Cmd::SetSync(on(&[0, 3])));
    assert!(rt(&add).is_empty());
    ev.extend(add);
    ev.extend(run_until(&mut e, &clock, BAR));
    let starts: Vec<_> = rt(&ev).into_iter().filter(|m| m.1 == MIDI_START).collect();
    assert_eq!(
        starts,
        vec![(0, MIDI_START, vec![3]), (BAR, MIDI_START, vec![0])]
    );
    let on_bar1: Vec<_> = rt(&ev)
        .into_iter()
        .filter(|m| m.1 == MIDI_CLOCK && m.0 == BAR)
        .collect();
    assert_eq!(on_bar1, vec![(BAR, MIDI_CLOCK, vec![0, 3])]);
    // drop port 3
    let drop3 = at_time(&mut e, &clock, BAR + 100 * MS, Cmd::SetSync(on(&[0])));
    assert_eq!(bytes(&drop3, MIDI_STOP), vec![BAR + 100 * MS]);
    assert!(rt(&drop3)
        .iter()
        .filter(|m| m.1 == MIDI_STOP)
        .all(|m| m.2 == vec![3]));
    ev.extend(drop3);
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    let late: Vec<_> = rt(&ev)
        .into_iter()
        .filter(|m| m.1 == MIDI_CLOCK && m.0 > BAR + 100 * MS)
        .collect();
    assert!(!late.is_empty() && late.iter().all(|m| m.2 == vec![0]));
}

#[test]
fn the_notes_are_the_same_with_and_without_the_clock() {
    let with: Vec<Timed> = play(4, two_parts())
        .into_iter()
        .filter(|e| !matches!(e.action, Action::Realtime { .. }))
        .collect();
    let (mut e, clock) = engine();
    let mut without = e.handle(t(0), start(two_parts(), &[0, 3, 4], ChordBars::One));
    without.extend(run_until(&mut e, &clock, 4 * BAR - 1));
    assert_eq!(with, without);
    assert_balanced(&with);
}
