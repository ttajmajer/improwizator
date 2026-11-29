//! Engine driven through real `Outputs` (mock ports) by the scheduler's `dispatch`.

use crate::scheduler::{apply, dispatch};
use crate::MockMidi;
use crate::Outputs;
use impro_engine::engine_parts_tests::*;
use impro_engine::*;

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
