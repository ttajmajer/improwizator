//! Engine tests of the live gate ([`Cmd::SetGate`]) on the virtual clock, 120 BPM (a bar is
//! exactly 2 s), tolerance 0: every time is compared as whole nanoseconds against the grid
//! formula.

use impro_core::ArpConfig;

use crate::arp_grid::{arp_bar_events, part_ticks};
use crate::clock::VirtualClock;
use crate::engine::{Action, ApplyAt, Cmd, Config, Engine};
use crate::engine_parts_tests::{
    assert_balanced, assert_ordered, at_time, bass, chord_bass, mute, offs, on_times, ons, pad,
    prog, replace, run_until, start, steps, t, BAR, MS,
};
use crate::grid::{bar_events, gate_ticks, tick_time, GridKind, Rate, Rhythm};
use crate::outputs::{ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};
use crate::parts::{ChordBars, PartId, PartSpec};

fn set_gate(part: PartId, gate_permille: u16) -> Cmd {
    Cmd::SetGate {
        part,
        gate_permille,
    }
}

/// Bass eighths (step 240 ticks = 250 ms) at gate 500 (120 ticks = 125 ms), running at `until`.
fn eighths(until: u64) -> (Engine, VirtualClock, Vec<crate::engine::Timed>) {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(
        t(0),
        start(vec![bass(steps(Rate::Eighth, 500))], &[0], ChordBars::One),
    );
    ev.extend(run_until(&mut e, &clock, until));
    (e, clock, ev)
}

fn grid(tick: u32) -> u64 {
    tick_time(0, BAR, tick)
}

#[test]
fn a_longer_gate_moves_the_off_of_the_sounding_note_and_of_the_steps_ahead() {
    let (mut e, clock, mut ev) = eighths(300 * MS);
    // step 1 started at 250 ms and ends at 375 ms; the first step has ended at 125 ms
    let change = at_time(&mut e, &clock, 300 * MS, set_gate(PartId::Bass, 900));
    assert!(change.is_empty(), "the new end is still ahead: {change:?}");
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let gate = gate_ticks(240, 900);
    assert_eq!(gate, 216);
    let on: Vec<u64> = (0..8).map(|i| grid(i * 240)).collect();
    assert_eq!(on_times(&ev, BASS_ROUTE), on);
    let mut want: Vec<u64> = vec![grid(120)];
    want.extend((1..8).map(|i| grid(i * 240 + gate)));
    let got: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
    assert_eq!(got, want);
    assert_ordered(&ev);
    assert!(assert_balanced(&ev).values().all(|on| !on));
}

#[test]
fn a_shorter_gate_releases_the_sounding_note_at_once_when_its_new_end_has_passed() {
    let (mut e, clock, mut ev) = eighths(300 * MS);
    // gate 100 = 24 ticks: step 1 would have ended at tick 264 (275 ms), before now (300 ms)
    let change = at_time(&mut e, &clock, 300 * MS, set_gate(PartId::Bass, 100));
    assert_eq!(change.len(), 1, "{change:?}");
    assert_eq!(change[0].at, t(300 * MS));
    assert!(matches!(
        change[0].action,
        Action::NoteOff { route, .. } if route == BASS_ROUTE
    ));
    ev.extend(change);
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let mut want: Vec<u64> = vec![grid(120), 300 * MS];
    want.extend((2..8).map(|i| grid(i * 240 + 24)));
    let got: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
    assert_eq!(got, want);
    assert_eq!(on_times(&ev, BASS_ROUTE).len(), 8);
    assert_ordered(&ev);
    assert!(assert_balanced(&ev).values().all(|on| !on));
}

#[test]
fn a_shorter_gate_that_still_ends_ahead_moves_the_off_there() {
    let (mut e, clock, mut ev) = eighths(300 * MS);
    // gate 300 = 72 ticks: step 1 ends at tick 312 (325 ms), after now
    let change = at_time(&mut e, &clock, 300 * MS, set_gate(PartId::Bass, 300));
    assert!(change.is_empty());
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let got: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
    assert_eq!(got[..3], [grid(120), grid(240 + 72), grid(480 + 72)]);
}

#[test]
fn the_change_is_exact_at_the_instants_around_a_note_on_and_a_note_off() {
    // step 1: NOTE ON at 250 ms, NOTE OFF at 375 ms under gate 500, at 475 ms under gate 900
    for at in [
        250 * MS - 1,
        250 * MS,
        250 * MS + 1,
        375 * MS - 1,
        375 * MS,
        375 * MS + 1,
    ] {
        let (mut e, clock, mut ev) = eighths(at);
        ev.extend(at_time(&mut e, &clock, at, set_gate(PartId::Bass, 900)));
        ev.extend(run_until(&mut e, &clock, BAR - 1));
        let got: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
        // a step that has started (even at `at` itself) takes the new end; a NOTE OFF that
        // is due at or before `at` is already out and stays
        let want_step1 = if at < 375 * MS {
            grid(240 + 216)
        } else {
            375 * MS
        };
        assert_eq!(got[1], want_step1, "command at {at}");
        assert_eq!(on_times(&ev, BASS_ROUTE).len(), 8, "command at {at}");
        assert_ordered(&ev);
        assert!(assert_balanced(&ev).values().all(|on| !on), "at {at}");
    }
}

#[test]
fn a_queued_replacement_takes_the_new_gate_too() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(
        t(0),
        start(vec![bass(steps(Rate::Eighth, 500))], &[0], ChordBars::One),
    );
    ev.extend(run_until(&mut e, &clock, 100 * MS));
    let queued = replace(
        vec![bass(steps(Rate::Eighth, 500))],
        &[0],
        ChordBars::One,
        ApplyAt::NextBar,
    );
    at_time(&mut e, &clock, 100 * MS, queued);
    ev.extend(at_time(
        &mut e,
        &clock,
        200 * MS,
        set_gate(PartId::Bass, 900),
    ));
    ev.extend(run_until(&mut e, &clock, 2 * BAR - 1));
    let off_times: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
    // the first bar ran at gate 500 until 200 ms, then at 900; the second bar is the queued
    // plan with the gate it got from the command
    assert_eq!(off_times[0], grid(120));
    let second: Vec<u64> = off_times.iter().copied().filter(|&o| o >= BAR).collect();
    let want: Vec<u64> = (0..8).map(|i| BAR + grid(i * 240 + 216)).collect();
    assert_eq!(second, want);
}

#[test]
fn a_hold_part_ignores_the_gate_and_nothing_is_counted_as_refused() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let spec = PartSpec {
        rhythm: Rhythm::Hold,
        ..chord_bass(Rhythm::Hold)
    };
    e.handle(t(0), start(vec![spec], &[0, 3], ChordBars::One));
    let change = at_time(&mut e, &clock, 100 * MS, set_gate(PartId::Bass, 300));
    assert!(change.is_empty());
    assert_eq!(e.parts_state().rejected, 0);
    let next = run_until(&mut e, &clock, BAR);
    assert_eq!(ons(&next, BASS_ROUTE).len(), 1);
}

#[test]
fn a_part_that_is_not_running_or_not_in_the_plan_is_left_alone() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    assert!(at_time(&mut e, &clock, 0, set_gate(PartId::Bass, 300)).is_empty());
    e.handle(
        t(0),
        start(vec![bass(steps(Rate::Eighth, 500))], &[0], ChordBars::One),
    );
    assert!(at_time(&mut e, &clock, 100 * MS, set_gate(PartId::Arp, 300)).is_empty());
    assert_eq!(e.parts_state().rejected, 0);
}

#[test]
fn a_muted_part_plays_the_new_gate_after_the_unmute() {
    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(
        t(0),
        start(vec![bass(steps(Rate::Eighth, 500))], &[0], ChordBars::One),
    );
    ev.extend(run_until(&mut e, &clock, 100 * MS));
    ev.extend(at_time(&mut e, &clock, 100 * MS, mute(PartId::Bass, true)));
    assert!(at_time(&mut e, &clock, 200 * MS, set_gate(PartId::Bass, 900)).is_empty());
    ev.extend(at_time(&mut e, &clock, 600 * MS, mute(PartId::Bass, false)));
    ev.extend(run_until(&mut e, &clock, BAR - 1));
    let got: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
    // step 0 is muted at 100 ms (NOTE OFF at once), steps from 750 ms play at the new gate
    assert_eq!(got[0], 100 * MS);
    assert_eq!(got[1], grid(3 * 240 + 216));
    assert!(assert_balanced(&ev).values().all(|on| !on));
}

#[test]
fn every_gate_stays_within_one_tick_and_the_step_minus_one_tick() {
    for gate in [0, 1, 500, 999, 1000, u16::MAX] {
        let (mut e, clock, mut ev) = eighths(300 * MS);
        ev.extend(at_time(
            &mut e,
            &clock,
            300 * MS,
            set_gate(PartId::Bass, gate),
        ));
        ev.extend(run_until(&mut e, &clock, BAR - 1));
        let ticks = gate_ticks(240, gate);
        assert!((1..240).contains(&ticks));
        let got: Vec<u64> = offs(&ev, BASS_ROUTE).iter().map(|o| o.0).collect();
        for i in 2..8u32 {
            assert_eq!(got[i as usize], grid(i * 240 + ticks), "gate {gate}");
        }
        assert!(assert_balanced(&ev).values().all(|on| !on));
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// One bar of `spec` with the gate switched from `g0` to `g1` at `at`: the NOTE ONs are the grid
/// of the bar, and every NOTE OFF is where the formula puts it (see the arms below).
fn check_switch(id: PartId, rate: Rate, ratchet: u8, g0: u16, g1: u16, at: u64) {
    let rhythm = |gate| steps(rate, gate);
    let arp_config = ArpConfig {
        ratchet,
        ..ArpConfig::default()
    };
    let spec = |gate| match id {
        PartId::Pad => pad(rhythm(gate)),
        PartId::Bass => chord_bass(rhythm(gate)),
        PartId::Arp => PartSpec {
            rhythm: rhythm(gate),
            ..PartSpec::arp(arp_config)
        },
    };
    let route = match id {
        PartId::Pad => PAD_ROUTE,
        PartId::Bass => BASS_ROUTE,
        PartId::Arp => ARP_ROUTE,
    };
    let context = format!("{id:?} {rate:?} ratchet {ratchet} gate {g0} -> {g1} at {at}");
    let notes = spec(g0).render(&prog(&[0])).unwrap().remove(0);
    let velocity = spec(g0).velocity;
    let render = |gate| match id {
        PartId::Arp => arp_bar_events(rhythm(gate), &notes, 0, ratchet, velocity),
        _ => bar_events(rhythm(gate), &notes, velocity),
    };
    let unit = match id {
        PartId::Arp => part_ticks(rate, ratchet),
        _ => rate.ticks(),
    };

    let mut e = Engine::new(Config::default());
    let clock = VirtualClock::new();
    let mut ev = e.handle(t(0), start(vec![spec(g0)], &[0], ChordBars::One));
    ev.extend(run_until(&mut e, &clock, at));
    ev.extend(at_time(&mut e, &clock, at, set_gate(id, g1)));
    ev.extend(run_until(&mut e, &clock, BAR - 1));

    let mut want_on: Vec<(u64, u8, u8)> = render(g1)
        .iter()
        .filter(|g| g.kind == GridKind::On)
        .map(|g| (grid(g.tick), g.note, g.velocity))
        .collect();
    want_on.sort_unstable();
    let mut got_on = ons(&ev, route);
    got_on.sort_unstable();
    assert_eq!(got_on, want_on, "{context}: NOTE ONs");

    let mut want_off: Vec<(u64, u8)> = render(g1)
        .iter()
        .filter(|g| g.kind == GridKind::Off)
        .map(|g| {
            let start = g.tick / unit * unit;
            let (on_at, old, new) = (
                grid(start),
                grid(start + gate_ticks(unit, g0)),
                grid(g.tick),
            );
            let when = if on_at > at {
                new
            } else if old <= at {
                old
            } else {
                new.max(at)
            };
            (when, g.note)
        })
        .collect();
    want_off.sort_unstable();
    let mut got_off = offs(&ev, route);
    got_off.sort_unstable();
    assert_eq!(got_off, want_off, "{context}: NOTE OFFs");

    assert_ordered(&ev);
    assert!(
        assert_balanced(&ev).values().all(|on| !on),
        "{context}: a note hangs"
    );
}

#[test]
fn every_note_off_follows_the_formula_for_random_switches_on_every_part_and_rate() {
    let gates = [0, 1, 100, 300, 500, 700, 900, 999, 1000, u16::MAX];
    let mut rng = Rng(7);
    for _ in 0..6000 {
        let id = PartId::ALL[rng.below(3) as usize];
        let rate = Rate::ALL[rng.below(8) as usize];
        let ratchet = 1 + rng.below(4) as u8;
        let (g0, g1) = (gates[rng.below(10) as usize], gates[rng.below(10) as usize]);
        let at = match rng.below(3) {
            0 => rng.below(BAR - 1),
            1 => grid(rng.below(1920) as u32),
            _ => (grid(rng.below(1920) as u32) + rng.below(3)).saturating_sub(1),
        };
        check_switch(id, rate, ratchet, g0, g1, at);
    }
}
