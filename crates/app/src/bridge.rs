//! Carries a resolved MIDI learn [`Effect`] over to the app state.
//!
//! The effect changes the same fields a mouse click does (through [`PluginState`] and the
//! `ParamSpec` table, the way a plugin host would) and returns the [`UiAction`] the panel would
//! have reported, so that `App::act` and `react(Trigger::Edited)` treat a knob and a click alike:
//! in the SEQUENCE + APPLY mode a change from MIDI waits for APPLY as well.

use impro_model::accept::AcceptMode;
use impro_model::logic_parts::Setup;
use impro_plugin::learn::{Action, AppParam, Effect};
use impro_plugin::{ParamSpec, PluginState, TriggerAction, PARAMS};
use impro_ui::UiAction;
use midi::{PartId, Route};

/// The part whose MIDI channel `key` sets. A channel goes through `Setup::set_route`, which
/// refuses a (port, channel) pair another part already uses, as the CH stepper does.
fn channel_part(key: &str) -> Option<PartId> {
    match key {
        "pad.channel" => Some(PartId::Pad),
        "bass.channel" => Some(PartId::Bass),
        "arp.channel" => Some(PartId::Arp),
        _ => None,
    }
}

/// Runs `edit` on the parameter at `index` of a [`PluginState`] made of `setup` and `mode`, and
/// names the panel action that goes with a change of the tempo or of the accept mode.
fn edit_param(
    index: usize,
    setup: &mut Setup,
    mode: &mut AcceptMode,
    edit: impl FnOnce(&ParamSpec, &mut PluginState),
) -> Option<UiAction> {
    let spec = PARAMS.get(index)?;
    let (bpm, accept) = (setup.params.bpm, *mode);
    let mut state = PluginState {
        setup: setup.clone(),
        accept,
    };
    edit(spec, &mut state);
    *setup = state.setup;
    *mode = state.accept;
    if *mode != accept {
        Some(UiAction::AcceptModeChanged)
    } else if setup.params.bpm != bpm {
        Some(UiAction::TempoChanged)
    } else {
        None
    }
}

/// Applies `effect` to `setup` and `mode`; `playing` decides what START/STOP does.
pub fn apply_effect(
    effect: Effect,
    setup: &mut Setup,
    mode: &mut AcceptMode,
    playing: bool,
) -> Option<UiAction> {
    match effect {
        Effect::Act(Action::StartStop) => Some(if playing {
            UiAction::Stop
        } else {
            UiAction::Start
        }),
        Effect::Act(Action::Panic) => Some(UiAction::Panic),
        Effect::Fire { index } => match PARAMS.get(index)?.trigger_action()? {
            TriggerAction::RandomizeSeed => Some(UiAction::RandomizeSeed),
            TriggerAction::Apply => Some(UiAction::Apply),
            TriggerAction::NextChord => Some(UiAction::NextChord),
            TriggerAction::Chord(k) => Some(UiAction::JumpTo(usize::from(k))),
        },
        Effect::SetApp {
            param: AppParam::Bpm,
            value,
        } => {
            let (lo, hi) = AppParam::Bpm.range();
            let bpm = value.round().clamp(lo, hi);
            let changed = bpm != setup.params.bpm;
            setup.params.bpm = bpm;
            changed.then_some(UiAction::TempoChanged)
        }
        Effect::SetParam { index, value } => {
            if let Some(part) = PARAMS.get(index).and_then(|p| channel_part(p.key)) {
                let route = setup.route_of(part);
                let channel = (value.round().clamp(1.0, 16.0) as u8) - 1;
                if channel == route.channel {
                    return None;
                }
                let stepped = setup.set_route(part, Route::new(route.port, channel));
                return Some(UiAction::RouteStepped(stepped));
            }
            edit_param(index, setup, mode, |spec, state| spec.set(state, value))
        }
        Effect::Toggle { index } => edit_param(index, setup, mode, |spec, state| {
            let on = spec.get(state) >= 0.5;
            spec.set(state, f64::from(u8::from(!on)));
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impro_plugin::ParamKind;

    fn state(setup: &Setup, mode: AcceptMode) -> PluginState {
        PluginState {
            setup: setup.clone(),
            accept: mode,
        }
    }

    fn values(setup: &Setup, mode: AcceptMode) -> Vec<f64> {
        let st = state(setup, mode);
        PARAMS.iter().map(|p| p.get(&st)).collect()
    }

    fn index_of(key: &str) -> usize {
        PARAMS.iter().position(|p| p.key == key).unwrap()
    }

    #[test]
    fn every_parameter_takes_its_extreme_values_and_nothing_else_moves() {
        for (index, spec) in PARAMS.iter().enumerate() {
            if spec.kind == ParamKind::Trigger {
                continue;
            }
            let (lo, hi) = spec.range();
            for target in [hi, lo] {
                let mut setup = Setup::default();
                let mut mode = AcceptMode::default();
                let before = values(&setup, mode);
                apply_effect(
                    Effect::SetParam {
                        index,
                        value: target,
                    },
                    &mut setup,
                    &mut mode,
                    false,
                );
                let after = values(&setup, mode);
                assert_eq!(after[index], target, "{}", spec.key);
                for (i, (a, b)) in after.iter().zip(&before).enumerate() {
                    if i != index {
                        assert_eq!(a, b, "{} moved {}", spec.key, PARAMS[i].key);
                    }
                }
            }
        }
    }

    #[test]
    fn a_bool_toggles_on_and_off() {
        for (index, spec) in PARAMS.iter().enumerate() {
            if spec.kind != ParamKind::Bool {
                continue;
            }
            let mut setup = Setup::default();
            let mut mode = AcceptMode::default();
            let start = spec.get(&state(&setup, mode));
            let toggle = Effect::Toggle { index };
            apply_effect(toggle, &mut setup, &mut mode, false);
            let flipped = spec.get(&state(&setup, mode));
            assert_eq!(flipped, 1.0 - start, "{}", spec.key);
            apply_effect(toggle, &mut setup, &mut mode, false);
            assert_eq!(spec.get(&state(&setup, mode)), start, "{}", spec.key);
        }
    }

    #[test]
    fn triggers_become_the_panel_actions() {
        let mut setup = Setup::default();
        let mut mode = AcceptMode::default();
        let fire = |key: &str, setup: &mut Setup, mode: &mut AcceptMode| {
            apply_effect(
                Effect::Fire {
                    index: index_of(key),
                },
                setup,
                mode,
                false,
            )
        };
        assert_eq!(
            fire("trigger.apply", &mut setup, &mut mode),
            Some(UiAction::Apply)
        );
        assert_eq!(
            fire("trigger.randomize_seed", &mut setup, &mut mode),
            Some(UiAction::RandomizeSeed)
        );
        assert_eq!(setup, Setup::default(), "the app draws the seed itself");
    }

    #[test]
    fn actions_follow_the_transport_state() {
        let mut setup = Setup::default();
        let mut mode = AcceptMode::default();
        let mut act = |e, playing| apply_effect(e, &mut setup, &mut mode, playing);
        assert_eq!(
            act(Effect::Act(Action::StartStop), false),
            Some(UiAction::Start)
        );
        assert_eq!(
            act(Effect::Act(Action::StartStop), true),
            Some(UiAction::Stop)
        );
        assert_eq!(act(Effect::Act(Action::Panic), true), Some(UiAction::Panic));
    }

    #[test]
    fn tempo_is_rounded_clamped_and_reported_only_on_change() {
        let mut setup = Setup::default();
        let mut mode = AcceptMode::default();
        let mut set = |value| {
            apply_effect(
                Effect::SetApp {
                    param: AppParam::Bpm,
                    value,
                },
                &mut setup,
                &mut mode,
                false,
            )
        };
        assert_eq!(set(133.4), Some(UiAction::TempoChanged));
        assert_eq!(set(133.0), None);
        assert_eq!(set(1000.0), Some(UiAction::TempoChanged));
        assert_eq!(setup.params.bpm, AppParam::Bpm.range().1);
    }

    #[test]
    fn accept_mode_and_tempo_parameters_report_their_change() {
        let mut setup = Setup::default();
        let mut mode = AcceptMode::SequenceOnApply;
        let accept = Effect::SetParam {
            index: index_of("accept"),
            value: 0.0,
        };
        assert_eq!(
            apply_effect(accept, &mut setup, &mut mode, true),
            Some(UiAction::AcceptModeChanged)
        );
        assert_eq!(mode, AcceptMode::Bar);
        assert_eq!(apply_effect(accept, &mut setup, &mut mode, true), None);
        let tempo = Effect::SetParam {
            index: index_of("tempo_fallback"),
            value: 90.0,
        };
        assert_eq!(
            apply_effect(tempo, &mut setup, &mut mode, true),
            Some(UiAction::TempoChanged)
        );
        assert_eq!(setup.params.bpm, 90.0);
    }

    #[test]
    fn a_change_waits_for_apply_like_a_click_does() {
        use impro_model::accept::{react, Trigger};
        use impro_model::logic_parts::needs_restart;
        let before = Setup::default();
        let mut setup = before.clone();
        let mut mode = AcceptMode::SequenceOnApply;
        let voices = Effect::SetParam {
            index: index_of("pad.voices"),
            value: 6.0,
        };
        assert_eq!(apply_effect(voices, &mut setup, &mut mode, true), None);
        let dirty = needs_restart(&before, &setup);
        assert!(dirty);
        assert_eq!(react(mode, Trigger::Edited, true, dirty), None);
        assert!(react(AcceptMode::Bar, Trigger::Edited, true, dirty).is_some());
    }

    #[test]
    fn a_channel_goes_through_the_route_check() {
        let mut setup = Setup::default();
        let mut mode = AcceptMode::default();
        let set = |key: &str, value, setup: &mut Setup, mode: &mut AcceptMode| {
            apply_effect(
                Effect::SetParam {
                    index: index_of(key),
                    value,
                },
                setup,
                mode,
                false,
            )
        };
        assert_eq!(
            set("bass.channel", 9.0, &mut setup, &mut mode),
            Some(UiAction::RouteStepped(Ok(())))
        );
        assert_eq!(setup.bass.route.channel, 8);
        assert_eq!(set("bass.channel", 9.0, &mut setup, &mut mode), None);
        setup.bass.route.port = setup.pad.route.port;
        let taken = setup.pad.route.channel + 1;
        let stepped = set("bass.channel", f64::from(taken), &mut setup, &mut mode);
        assert!(
            matches!(stepped, Some(UiAction::RouteStepped(Err(_)))),
            "{stepped:?}"
        );
        assert_eq!(
            setup.bass.route.channel, 8,
            "a refused route stays as it was"
        );
    }
}
