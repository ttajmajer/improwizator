//! A change of a GENERATOR knob (ZLOZONOSC, NAPIECIE, FRAZA) while playing must reach the engine:
//! the setup differs, the plan differs for the same seed, and every acceptance mode sends it.

use crate::accept::{self, AcceptMode, Trigger};
use crate::logic::GenKnob;
use crate::logic_parts::{build_plan, needs_restart, Setup};
use impro_engine::{ApplyAt, Cmd};

fn progression(s: &Setup) -> Vec<impro_core::ChordStep> {
    match build_plan(s).unwrap().commands.last() {
        Some(Cmd::StartParts { progression, .. }) => progression.steps.clone(),
        other => panic!("no StartParts: {other:?}"),
    }
}

/// (knob, value before, value after)
const CHANGES: [(GenKnob, u8, u8); 6] = [
    (GenKnob::Complexity, 3, 8),
    (GenKnob::Complexity, 8, 3),
    (GenKnob::Tension, 5, 9),
    (GenKnob::Tension, 5, 1),
    (GenKnob::Phrase, 4, 8),
    (GenKnob::Phrase, 4, 2),
];

fn with(knob: GenKnob, value: u8) -> Setup {
    let mut s = Setup::default();
    match knob {
        GenKnob::Complexity => s.params.complexity = value,
        GenKnob::Tension => s.params.tension = value,
        GenKnob::Phrase => s.params.phrase_bars = value,
    }
    s
}

#[test]
fn a_knob_change_needs_a_restart() {
    for (knob, from, to) in CHANGES {
        let (played, now) = (with(knob, from), with(knob, to));
        assert!(needs_restart(&played, &now), "{knob:?} {from} -> {to}");
    }
}

#[test]
fn each_knob_changes_the_plan_for_the_same_seed() {
    for knob in GenKnob::ALL {
        let differs = CHANGES
            .iter()
            .filter(|(k, _, _)| *k == knob)
            .any(|&(_, from, to)| progression(&with(knob, from)) != progression(&with(knob, to)));
        assert!(differs, "{knob:?} does not change the progression");
    }
}

#[test]
fn a_knob_change_is_sent_in_every_acceptance_mode() {
    for (knob, from, to) in CHANGES {
        let (played, now) = (with(knob, from), with(knob, to));
        let dirty = needs_restart(&played, &now);
        for (mode, trigger, at) in [
            (AcceptMode::Bar, Trigger::Edited, ApplyAt::NextBar),
            (AcceptMode::Sequence, Trigger::Edited, ApplyAt::NextSequence),
            (
                AcceptMode::SequenceOnApply,
                Trigger::ApplyClicked,
                ApplyAt::NextSequence,
            ),
        ] {
            let sent = accept::react(mode, trigger, true, dirty);
            assert_eq!(sent, Some(at), "{mode:?} {knob:?} {from} -> {to}");
            let cmd = build_plan(&now).unwrap().replace_command(at);
            assert!(
                matches!(cmd, Some(Cmd::ReplaceParts { when, .. }) if when == at),
                "{mode:?} {knob:?}"
            );
        }
    }
}
