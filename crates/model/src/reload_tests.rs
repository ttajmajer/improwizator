//! A change of a GENERATOR knob (ZLOZONOSC, NAPIECIE, FRAZA) while playing must reach the engine:
//! the setup differs, the plan differs for the same seed, and every acceptance mode sends it.

use crate::accept::{self, AcceptMode, Trigger};
use crate::logic::GenKnob;
use crate::logic_parts::{build_plan, needs_restart, Setup};
use impro_engine::{ApplyAt, Cmd};

fn progression(s: &Setup) -> Vec<impro_core::ChordStep> {
    match build_plan(s).unwrap().commands.last() {
        Some(Cmd::StartParts { progression, .. }) => progression.scale_steps().unwrap(),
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

#[test]
fn deco_is_off_by_default_and_a_change_needs_a_restart() {
    let base = Setup::default();
    assert!(!base.params.deco.any());
    let mut amount = base.clone();
    amount.params.deco.amount = 9;
    assert!(needs_restart(&base, &amount));
    for switch in crate::logic::DecoSwitch::ALL {
        let mut now = base.clone();
        now.params.toggle_deco(switch);
        assert!(needs_restart(&base, &now), "{switch:?}");
        let mut beyond = now.clone();
        beyond.params.deco.amount = 200;
        let mut at_max = now.clone();
        at_max.params.deco.amount = 10;
        assert!(
            !needs_restart(&beyond, &at_max),
            "amount is compared clamped"
        );
        assert!(build_plan(&now).is_ok(), "{switch:?}");
    }
    let mut all = base.clone();
    for switch in crate::logic::DecoSwitch::ALL {
        all.params.toggle_deco(switch);
    }
    assert!(build_plan(&all).is_ok());
}

#[test]
fn deco_off_keeps_the_progression_of_the_plain_generator() {
    let s = Setup::default();
    let mut off_amount = s.clone();
    off_amount.params.deco.amount = 10;
    assert_eq!(progression(&s), progression(&off_amount));
}

#[test]
fn deco_change_is_sent_in_every_acceptance_mode() {
    let (played, mut now) = (Setup::default(), Setup::default());
    now.params.toggle_deco(crate::logic::DecoSwitch::SecDom);
    let dirty = needs_restart(&played, &now);
    assert!(dirty);
    for (mode, trigger, at) in [
        (AcceptMode::Bar, Trigger::Edited, ApplyAt::NextBar),
        (AcceptMode::Sequence, Trigger::Edited, ApplyAt::NextSequence),
        (
            AcceptMode::SequenceOnApply,
            Trigger::ApplyClicked,
            ApplyAt::NextSequence,
        ),
    ] {
        assert_eq!(
            accept::react(mode, trigger, true, dirty),
            Some(at),
            "{mode:?}"
        );
    }
}

#[test]
fn every_decoration_builds_a_plan_with_labels_for_the_whole_progression() {
    use crate::logic::DecoSwitch;
    use impro_core::Scale;
    let mut combos: Vec<Vec<DecoSwitch>> = DecoSwitch::ALL.iter().map(|s| vec![*s]).collect();
    combos.push(DecoSwitch::ALL.to_vec());
    for combo in &combos {
        for scale in Scale::ALL {
            for root in 0..12 {
                for seed in 0..3 {
                    for amount in [5, 10] {
                        let mut s = Setup::default();
                        s.params.scale = scale;
                        s.params.root = root;
                        s.params.seed = seed;
                        s.params.deco.amount = amount;
                        for sw in combo {
                            s.params.toggle_deco(*sw);
                        }
                        let ctx = format!("{combo:?} {scale:?} {root} {seed} {amount}");
                        let plan = build_plan(&s).unwrap_or_else(|e| panic!("{ctx}: {e:?}"));
                        let len = match plan.commands.last() {
                            Some(Cmd::StartParts { progression, .. }) => progression.steps.len(),
                            other => panic!("{ctx}: no StartParts: {other:?}"),
                        };
                        assert_eq!(plan.labels.len(), len, "{ctx}");
                        assert!(plan.labels.iter().all(|l| !l.numeral.is_empty()), "{ctx}");
                    }
                }
            }
        }
    }
}

mod manual {
    use crate::i18n::{status_text, Lang};
    use crate::logic::{jump_command, next_chord_command, view_of};
    use crate::logic_parts::{build_plan, live_commands, needs_restart, Setup};
    use impro_engine::{Cmd, PartsState, State};

    fn engine_state(manual: bool, queued: Option<usize>) -> State {
        State {
            playing: true,
            bar: 2,
            chord_index: 3,
            bpm: 120.0,
            pending_replace: false,
            manual,
            queued_chord: queued,
            bridge: None,
            landing: false,
        }
    }

    #[test]
    fn toggling_sends_set_manual_without_restart() {
        let before = Setup::default();
        let mut after = before.clone();
        after.params.toggle_manual();
        assert!(!needs_restart(&before, &after));
        assert_eq!(
            live_commands(&before.live(), &after.live()),
            vec![Cmd::SetManual(true)]
        );
        assert_eq!(
            live_commands(&after.live(), &before.live()),
            vec![Cmd::SetManual(false)]
        );
        assert!(live_commands(&after.live(), &after.live()).is_empty());
    }

    #[test]
    fn plan_starts_with_the_manual_flag() {
        let mut s = Setup::default();
        s.params.manual = true;
        let cmds = build_plan(&s).unwrap().commands;
        assert!(matches!(
            cmds.as_slice(),
            [Cmd::SetBpm(_), Cmd::SetManual(true), Cmd::StartParts { .. }]
        ));
    }

    #[test]
    fn jump_only_in_manual_mode_while_playing() {
        assert_eq!(jump_command(false, true, 2, 8), None);
        assert_eq!(jump_command(true, false, 2, 8), None);
        assert_eq!(jump_command(true, true, 8, 8), None);
        assert_eq!(jump_command(true, true, 2, 8), Some(Cmd::QueueChord(2)));
        assert_eq!(next_chord_command(false, true), None);
        assert_eq!(next_chord_command(true, false), None);
        assert_eq!(next_chord_command(true, true), Some(Cmd::NextChord));
    }

    #[test]
    fn display_shows_manual_and_waiting_jump() {
        let parts = PartsState::default();
        let v = view_of(&engine_state(true, Some(4)), &parts, 8);
        assert!(v.manual);
        assert_eq!(v.queued_chord, Some(4));
        assert!(v.status.contains("MANUAL") || v.status.contains("RĘCZNIE"));
        assert!(v.status.ends_with("→ 5"), "{}", v.status);
        let v = view_of(&engine_state(true, None), &parts, 8);
        assert!(!v.status.contains('→'));
        let v = view_of(&engine_state(false, None), &parts, 8);
        assert!(!v.status.contains("MANUAL") && !v.status.contains("RĘCZNIE"));
        assert_eq!(
            status_text(Lang::En, true, 3, 120.0, true, Some(0)),
            "Playing: bar 3, 120 BPM | MANUAL → 1"
        );
        assert_eq!(
            status_text(Lang::Pl, false, 1, 90.0, true, None),
            "Zatrzymany, 90 BPM | RĘCZNIE"
        );
    }
}
