//! When does an edit of the setup (key, scale, bars, seed, chord bars and everything that sounds in
//! the Pad and Bass parts) reach the engine while it plays? egui-free: mode + event -> what to
//! send, state of the APPLY button. Mute, route, velocity and gate never go through here: they are sent
//! at once.
//!
//! A "sequence" is one pass of the progression from its first chord; the engine starts a new
//! progression at the start of the next sequence (`ApplyAt::NextSequence`).

use impro_engine::ApplyAt;

use crate::i18n::Msg;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AcceptMode {
    /// Every edit is sent at once and enters at the next bar start (the current chord plays out).
    Bar,
    /// Every edit is sent at once, the new progression starts at the start of the next sequence.
    Sequence,
    /// Edits wait; APPLY sends them and the new progression starts at the start of the next
    /// sequence.
    #[default]
    SequenceOnApply,
}

impl AcceptMode {
    pub const ALL: [AcceptMode; 3] = [
        AcceptMode::Bar,
        AcceptMode::Sequence,
        AcceptMode::SequenceOnApply,
    ];

    /// Text on the panel key.
    pub fn label(self) -> &'static str {
        match self {
            AcceptMode::Bar => Msg::ModeBarLabel.t(),
            AcceptMode::Sequence => Msg::ModeSeqLabel.t(),
            AcceptMode::SequenceOnApply => Msg::ModeSeqOkLabel.t(),
        }
    }

    /// Text on the display.
    pub fn display(self) -> &'static str {
        match self {
            AcceptMode::Bar => Msg::ModeBarDisplay.t(),
            AcceptMode::Sequence => Msg::ModeSeqDisplay.t(),
            AcceptMode::SequenceOnApply => Msg::ModeSeqOkDisplay.t(),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            AcceptMode::Bar => Msg::ModeBarHint.t(),
            AcceptMode::Sequence => Msg::ModeSeqHint.t(),
            AcceptMode::SequenceOnApply => Msg::ModeSeqOkHint.t(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The progression parameters were changed in the window.
    Edited,
    ApplyClicked,
    /// The mode switch was pressed (changes made earlier may be waiting).
    ModeSelected,
}

/// Replace timing to send to the engine for `trigger`, `None` = send nothing.
/// `dirty`: the parameters differ from what was last sent to the engine.
/// While stopped nothing is sent: START plays the current parameters.
pub fn react(mode: AcceptMode, trigger: Trigger, playing: bool, dirty: bool) -> Option<ApplyAt> {
    if !playing || !dirty {
        return None;
    }
    match (mode, trigger) {
        (AcceptMode::Bar, Trigger::Edited | Trigger::ModeSelected) => Some(ApplyAt::NextBar),
        (AcceptMode::Sequence, Trigger::Edited | Trigger::ModeSelected) => {
            Some(ApplyAt::NextSequence)
        }
        (AcceptMode::SequenceOnApply, Trigger::ApplyClicked) => Some(ApplyAt::NextSequence),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyButton {
    /// Not used in this mode, or nothing to apply.
    Inactive,
    /// Changes are waiting: the LED blinks and the key can be pressed.
    Blinking,
}

pub fn apply_button(mode: AcceptMode, playing: bool, dirty: bool) -> ApplyButton {
    if mode == AcceptMode::SequenceOnApply && playing && dirty {
        ApplyButton::Blinking
    } else {
        ApplyButton::Inactive
    }
}

/// Follows the engine's `pending_replace` flag to learn when a queued `NextBar`/`NextSequence` replacement
/// has been taken into play. `seen` must be false right after the command is sent: states that
/// were produced before the engine got it must not count as "applied".
pub fn queue_applied(seen: &mut bool, pending_replace: bool) -> bool {
    if pending_replace {
        *seen = true;
        false
    } else {
        *seen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_TRIGGERS: [Trigger; 3] = [
        Trigger::Edited,
        Trigger::ApplyClicked,
        Trigger::ModeSelected,
    ];

    #[test]
    fn event_table_for_the_three_modes() {
        use ApplyAt::{NextBar as Bar, NextSequence as Seq};
        use Trigger::{ApplyClicked as Apply, Edited, ModeSelected as Mode};
        // (mode, trigger) -> what is sent while playing with unsent changes
        let table = [
            (AcceptMode::Bar, Edited, Some(Bar)),
            (AcceptMode::Bar, Mode, Some(Bar)),
            (AcceptMode::Bar, Apply, None),
            (AcceptMode::Sequence, Edited, Some(Seq)),
            (AcceptMode::Sequence, Mode, Some(Seq)),
            (AcceptMode::Sequence, Apply, None),
            (AcceptMode::SequenceOnApply, Edited, None),
            (AcceptMode::SequenceOnApply, Mode, None),
            (AcceptMode::SequenceOnApply, Apply, Some(Seq)),
        ];
        for (mode, trigger, expected) in table {
            assert_eq!(
                react(mode, trigger, true, true),
                expected,
                "{mode:?} {trigger:?}"
            );
        }
    }

    #[test]
    fn no_mode_uses_the_immediate_timing() {
        for mode in AcceptMode::ALL {
            for t in ALL_TRIGGERS {
                assert_ne!(react(mode, t, true, true), Some(ApplyAt::Immediate));
            }
        }
    }

    #[test]
    fn nothing_is_sent_when_stopped_or_unchanged() {
        for mode in AcceptMode::ALL {
            for t in ALL_TRIGGERS {
                assert_eq!(react(mode, t, false, true), None, "{mode:?} {t:?} stopped");
                assert_eq!(react(mode, t, true, false), None, "{mode:?} {t:?} clean");
            }
        }
    }

    #[test]
    fn apply_button_blinks_only_in_apply_mode_with_waiting_changes() {
        use ApplyButton::{Blinking, Inactive};
        for playing in [false, true] {
            for dirty in [false, true] {
                for mode in [AcceptMode::Bar, AcceptMode::Sequence] {
                    assert_eq!(apply_button(mode, playing, dirty), Inactive);
                }
            }
        }
        let m = AcceptMode::SequenceOnApply;
        assert_eq!(apply_button(m, true, true), Blinking);
        assert_eq!(apply_button(m, true, false), Inactive);
        assert_eq!(apply_button(m, false, true), Inactive);
    }

    #[test]
    fn queue_is_applied_when_pending_flag_falls_after_it_was_seen() {
        let mut seen = false;
        assert!(
            !queue_applied(&mut seen, false),
            "state from before the command"
        );
        assert!(!queue_applied(&mut seen, true));
        assert!(!queue_applied(&mut seen, true));
        assert!(queue_applied(&mut seen, false));
    }

    #[test]
    fn labels_are_distinct_and_short() {
        let labels: Vec<&str> = AcceptMode::ALL.iter().map(|m| m.label()).collect();
        assert!(labels.iter().all(|l| l.len() <= 8));
        assert_ne!(labels[0], labels[1]);
        assert_ne!(labels[1], labels[2]);
        assert_eq!(AcceptMode::default(), AcceptMode::SequenceOnApply);
    }
}
