//! Which controls blink while a change waits to be taken into play. egui-free.
//!
//! "Waiting" = the engine has a queued replacement that has not started yet, or (mode
//! SEKW.+OK) the window holds changes that were not sent yet. A control blinks when it is
//! waiting and its selected value differs from the one in the setup that plays now. The setup
//! covers the harmony and the three parts, so a replacement always carries Pad, Bass and Arp together;
//! mute, route, velocity and gate are sent at once and never wait.

use impro_engine::{ApplyAt, State};

use crate::accept::{self, AcceptMode, ApplyButton};
use crate::logic::{BridgeInfo, Params};
use crate::logic_parts::{ArpParams, BassParams, PadParams, Setup};

/// Blink period of the waiting controls (2 Hz).
pub const BLINK_PERIOD: f64 = 0.5;

#[derive(Debug, Clone, PartialEq)]
struct QueuedCfg {
    setup: Setup,
    /// See [`accept::queue_applied`].
    seen: bool,
    bridge: Option<BridgeInfo>,
}

/// The configuration the engine plays now, and the one queued behind it.
#[derive(Debug, Clone, Default)]
pub struct Playing {
    active: Option<Setup>,
    queued: Option<QueuedCfg>,
    /// Bridge of the replacement that became `active` (it plays while `State::bridge` is set).
    bridge: Option<BridgeInfo>,
}

impl Playing {
    pub fn active(&self) -> Option<&Setup> {
        self.active.as_ref()
    }

    pub fn is_queued(&self) -> bool {
        self.queued.is_some()
    }

    /// Bridge into the active configuration (taken into play with it).
    pub fn bridge(&self) -> Option<&BridgeInfo> {
        self.bridge.as_ref()
    }

    /// Bridge of the queued replacement.
    pub fn queued_bridge(&self) -> Option<&BridgeInfo> {
        self.queued.as_ref().and_then(|q| q.bridge.as_ref())
    }

    /// `StartParts` was sent.
    pub fn started(&mut self, setup: &Setup) {
        self.active = Some(setup.clone());
        self.queued = None;
        self.bridge = None;
    }

    /// `ReplaceParts` was sent with `setup`.
    pub fn replaced(&mut self, setup: &Setup, at: ApplyAt) {
        self.replaced_with(setup, at, None);
    }

    /// A replacement with `setup` was sent, with `bridge` before it
    /// ([`crate::logic::Plan::replace_command`]); `Immediate` drops the bridge.
    pub fn replaced_with(&mut self, setup: &Setup, at: ApplyAt, bridge: Option<&BridgeInfo>) {
        match at {
            ApplyAt::Immediate => self.started(setup),
            ApplyAt::NextBar | ApplyAt::NextSequence => {
                // The engine's queue has one slot and reports `pending_replace` only when it
                // changes: a replacement sent while an earlier one waits (a knob turned over
                // several frames) produces no new "pending" state, so what was seen stays seen.
                let seen = self.queued.as_ref().is_some_and(|q| q.seen);
                self.queued = Some(QueuedCfg {
                    setup: setup.clone(),
                    seen,
                    bridge: bridge.cloned(),
                });
            }
        }
    }

    /// Feeds an engine state. True when the queued replacement was taken into play just now
    /// (it becomes the active configuration). A stopped engine drops the queue.
    pub fn observe(&mut self, state: &State) -> bool {
        let Some(mut q) = self.queued.take() else {
            return false;
        };
        if !state.playing {
            return false;
        }
        if accept::queue_applied(&mut q.seen, state.pending_replace) {
            self.active = Some(q.setup);
            self.bridge = q.bridge;
            true
        } else {
            self.queued = Some(q);
            false
        }
    }
}

/// Lamp of one button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Led {
    Off,
    On,
    Blink,
}

/// Pad controls that wait.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PadPending {
    pub chord_type: bool,
    pub follow: bool,
    pub voices: bool,
    pub position: bool,
    pub voicing: bool,
    pub inversion: bool,
    pub lead: bool,
    pub rhythm: bool,
}

/// Bass controls that wait.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BassPending {
    pub trigger: bool,
    pub notes: bool,
    pub octave: bool,
    pub rhythm: bool,
    pub accent: bool,
}

/// Arp controls that wait.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArpPending {
    pub pattern: bool,
    pub octaves: bool,
    pub rate: bool,
    pub accent: bool,
    pub ratchet: bool,
    pub restart: bool,
    pub rnd_dir: bool,
}

impl PadPending {
    fn of(selected: &PadParams, active: &PadParams) -> Self {
        Self {
            chord_type: selected.chord_type != active.chord_type,
            follow: selected.follow != active.follow,
            voices: selected.voices != active.voices,
            position: selected.position != active.position,
            voicing: selected.voicing != active.voicing,
            inversion: selected.inversion != active.inversion,
            lead: selected.lead != active.lead,
            rhythm: selected.rhythm != active.rhythm,
        }
    }
}

impl BassPending {
    fn of(selected: &BassParams, active: &BassParams) -> Self {
        Self {
            trigger: selected.trigger != active.trigger,
            notes: selected.notes != active.notes,
            octave: selected.octave != active.octave,
            rhythm: selected.rhythm != active.rhythm,
            accent: selected.accent != active.accent,
        }
    }
}

impl ArpPending {
    fn of(selected: &ArpParams, active: &ArpParams) -> Self {
        Self {
            pattern: selected.pattern != active.pattern,
            octaves: selected.octaves != active.octaves,
            rate: selected.rate != active.rate,
            accent: selected.accent != active.accent,
            ratchet: selected.ratchet != active.ratchet,
            restart: selected.restart != active.restart,
            rnd_dir: selected.rnd_dir != active.rnd_dir,
        }
    }
}

/// Harmony decoration controls that wait.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecoPending {
    pub secdom: bool,
    pub borrow: bool,
    pub tritone: bool,
    pub slash: bool,
    pub pedal: bool,
    pub amount: bool,
}

impl DecoPending {
    fn of(selected: &Params, active: &Params) -> Self {
        let (s, a) = (selected.clamped_deco(), active.clamped_deco());
        Self {
            secdom: s.secdom != a.secdom,
            borrow: s.borrow != a.borrow,
            tritone: s.tritone != a.tritone,
            slash: s.slash != a.slash,
            pedal: s.pedal != a.pedal,
            amount: s.amount != a.amount,
        }
    }
}

/// Which controls blink right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pending {
    /// Something waits (drives repaints).
    pub waiting: bool,
    pub key: bool,
    pub scale: bool,
    pub bars: bool,
    pub seed: bool,
    pub chord_bars: bool,
    pub style: bool,
    pub complexity: bool,
    pub tension: bool,
    pub phrase_bars: bool,
    pub ending: bool,
    pub apply: bool,
    pub deco: DecoPending,
    pub pad: PadPending,
    pub bass: BassPending,
    pub arp: ArpPending,
}

impl Pending {
    /// `dirty`: the window holds parameters not sent to the engine yet.
    pub fn of(
        mode: AcceptMode,
        playing: bool,
        dirty: bool,
        model: &Playing,
        selected: &Setup,
    ) -> Self {
        let apply = accept::apply_button(mode, playing, dirty) == ApplyButton::Blinking;
        let waiting = playing && (apply || model.is_queued());
        let Some(active) = model.active().filter(|_| waiting) else {
            return Self::default();
        };
        let (s, a) = (&selected.params, &active.params);
        Self {
            waiting,
            key: s.root != a.root,
            scale: s.scale != a.scale,
            bars: s.clamped_bars() != a.clamped_bars(),
            seed: s.seed != a.seed,
            chord_bars: s.chord_bars != a.chord_bars,
            style: s.style != a.style,
            complexity: s.clamped_complexity() != a.clamped_complexity(),
            tension: s.clamped_tension() != a.clamped_tension(),
            phrase_bars: s.clamped_phrase_bars() != a.clamped_phrase_bars(),
            ending: s.ending != a.ending,
            apply,
            deco: DecoPending::of(s, a),
            pad: PadPending::of(&selected.pad, &active.pad),
            bass: BassPending::of(&selected.bass, &active.bass),
            arp: ArpPending::of(&selected.arp, &active.arp),
        }
    }
}

/// Lamp of the choice `item` among a group where `selected` is picked and `active` plays.
/// `blinking`: the group is waiting (selected != active): the new choice blinks, the playing one
/// stays lit.
pub fn choice_led<T: PartialEq>(item: &T, selected: &T, active: Option<&T>, blinking: bool) -> Led {
    if blinking {
        if item == selected {
            Led::Blink
        } else if Some(item) == active {
            Led::On
        } else {
            Led::Off
        }
    } else if item == selected {
        Led::On
    } else {
        Led::Off
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic_parts::{needs_restart, PartRhythm};
    use impro_core::{ArpPattern, ArpRestart, BassNotes, ChordType, Scale, Voicing};
    use impro_engine::{ChordBars, Rate};

    const MODES: [AcceptMode; 3] = [
        AcceptMode::Bar,
        AcceptMode::Sequence,
        AcceptMode::SequenceOnApply,
    ];

    fn state(playing: bool, pending_replace: bool) -> State {
        State {
            playing,
            bar: 0,
            chord_index: 0,
            bpm: 120.0,
            pending_replace,
            manual: false,
            queued_chord: None,
            bridge: None,
            landing: false,
        }
    }

    /// App-like driver: GUI setup, last sent setup, engine model.
    struct Sim {
        mode: AcceptMode,
        gui: Setup,
        sent: Setup,
        model: Playing,
        /// Replacements sent so far, as the app would send them.
        sends: Vec<ApplyAt>,
    }

    impl Sim {
        fn playing(mode: AcceptMode) -> Self {
            let gui = Setup::default();
            let mut model = Playing::default();
            model.started(&gui);
            Self {
                mode,
                sent: gui.clone(),
                gui,
                model,
                sends: Vec::new(),
            }
        }

        fn dirty(&self) -> bool {
            needs_restart(&self.sent, &self.gui)
        }

        fn react(&mut self, trigger: accept::Trigger) {
            if let Some(at) = accept::react(self.mode, trigger, true, self.dirty()) {
                self.model.replaced(&self.gui, at);
                self.sent = self.gui.clone();
                self.sends.push(at);
            }
        }

        fn edit(&mut self, f: impl FnOnce(&mut Setup)) {
            f(&mut self.gui);
            self.react(accept::Trigger::Edited);
        }

        fn pending(&self) -> Pending {
            Pending::of(self.mode, true, self.dirty(), &self.model, &self.gui)
        }

        fn engine(&mut self, pending_replace: bool) {
            self.model.observe(&state(true, pending_replace));
        }
    }

    #[test]
    fn nothing_blinks_without_changes() {
        for mode in MODES {
            assert_eq!(Sim::playing(mode).pending(), Pending::default());
        }
    }

    #[test]
    fn apply_mode_blinks_changed_controls_and_apply_until_taken() {
        let mut s = Sim::playing(AcceptMode::SequenceOnApply);
        s.edit(|p| p.params.root = 2);
        s.edit(|p| p.params.scale = Scale::Dorian);
        assert_eq!(
            s.pending(),
            Pending {
                waiting: true,
                key: true,
                scale: true,
                apply: true,
                ..Pending::default()
            }
        );
        s.react(accept::Trigger::ApplyClicked);
        assert_eq!(
            s.pending(),
            Pending {
                waiting: true,
                key: true,
                scale: true,
                ..Pending::default()
            },
            "sent, queued: ZASTOSUJ stops, the rest still blinks"
        );
        s.engine(false);
        assert!(s.pending().key, "state from before the engine got it");
        s.engine(true);
        assert!(s.pending().scale);
        s.engine(false);
        assert_eq!(s.pending(), Pending::default());
        assert_eq!(s.model.active().unwrap().params.root, 2);
    }

    #[test]
    fn immediate_modes_blink_from_edit_until_engine_takes_it() {
        for mode in [AcceptMode::Bar, AcceptMode::Sequence] {
            let mut s = Sim::playing(mode);
            s.edit(|p| p.pad.chord_type = ChordType::Triad);
            s.edit(|p| p.params.bars = 5);
            s.edit(|p| p.params.seed = 9);
            s.edit(|p| p.params.chord_bars = ChordBars::Two);
            assert_eq!(
                s.pending(),
                Pending {
                    waiting: true,
                    bars: true,
                    seed: true,
                    chord_bars: true,
                    pad: PadPending {
                        chord_type: true,
                        ..PadPending::default()
                    },
                    ..Pending::default()
                },
                "{mode:?}"
            );
            s.engine(true);
            s.engine(false);
            assert_eq!(s.pending(), Pending::default(), "{mode:?}");
        }
    }

    #[test]
    fn knob_turned_over_several_frames_is_applied_and_stops_blinking() {
        use crate::logic::GenKnob;
        // The engine reports `pending_replace` only when it changes: a second replacement sent
        // while the first still waits produces no new "pending" state.
        for mode in [AcceptMode::Bar, AcceptMode::Sequence] {
            for knob in GenKnob::ALL {
                let mut s = Sim::playing(mode);
                let start = s.gui.params.generator_value(knob);
                s.edit(|p| p.params.turn_generator(knob, 1));
                s.engine(true);
                s.edit(|p| p.params.turn_generator(knob, 1));
                s.edit(|p| p.params.turn_generator(knob, 1));
                assert!(s.pending().waiting, "{mode:?} {knob:?}");
                s.engine(false);
                assert_eq!(s.pending(), Pending::default(), "{mode:?} {knob:?}");
                assert!(!s.model.is_queued(), "{mode:?} {knob:?}");
                let active = s.model.active().unwrap();
                assert_eq!(
                    active.params.generator_value(knob),
                    start + 3,
                    "{mode:?} {knob:?}"
                );
            }
        }
    }

    #[test]
    fn generator_settings_blink_like_the_seed() {
        use impro_core::{Ending, Style};
        let mut s = Sim::playing(AcceptMode::Bar);
        s.edit(|p| p.params.style = Style::Modal);
        s.edit(|p| p.params.complexity = 9);
        s.edit(|p| p.params.tension = 1);
        s.edit(|p| p.params.phrase_bars = 8);
        s.edit(|p| p.params.ending = Ending::Half);
        s.edit(|p| p.pad.follow = false);
        assert_eq!(
            s.pending(),
            Pending {
                waiting: true,
                style: true,
                complexity: true,
                tension: true,
                phrase_bars: true,
                ending: true,
                pad: PadPending {
                    follow: true,
                    ..PadPending::default()
                },
                ..Pending::default()
            }
        );
        s.engine(true);
        s.engine(false);
        assert_eq!(s.pending(), Pending::default());
        let mut held = Sim::playing(AcceptMode::SequenceOnApply);
        held.edit(|p| p.params.style = Style::Modal);
        held.edit(|p| p.params.style = Style::Pop);
        assert_eq!(
            held.pending(),
            Pending::default(),
            "reverting stops the blink"
        );
    }

    #[test]
    fn each_generator_control_blinks_alone_and_waits_in_every_accept_mode() {
        use impro_core::{Ending, Style};
        type Edit = fn(&mut Setup);
        type Mark = fn(&mut Pending);
        let controls: [(&str, Edit, Mark); 12] = [
            (
                "style",
                |s| s.params.style = Style::Modal,
                |p| p.style = true,
            ),
            (
                "complexity",
                |s| {
                    s.params
                        .turn_generator(crate::logic::GenKnob::Complexity, 5)
                },
                |p| p.complexity = true,
            ),
            (
                "tension",
                |s| s.params.turn_generator(crate::logic::GenKnob::Tension, -5),
                |p| p.tension = true,
            ),
            (
                "phrase",
                |s| s.params.turn_generator(crate::logic::GenKnob::Phrase, 4),
                |p| p.phrase_bars = true,
            ),
            (
                "ending",
                |s| s.params.ending = Ending::Plagal,
                |p| p.ending = true,
            ),
            ("follow", |s| s.pad.follow = false, |p| p.pad.follow = true),
            (
                "secdom",
                |s| s.params.toggle_deco(crate::logic::DecoSwitch::SecDom),
                |p| p.deco.secdom = true,
            ),
            (
                "borrow",
                |s| s.params.toggle_deco(crate::logic::DecoSwitch::Borrow),
                |p| p.deco.borrow = true,
            ),
            (
                "tritone",
                |s| s.params.toggle_deco(crate::logic::DecoSwitch::Tritone),
                |p| p.deco.tritone = true,
            ),
            (
                "slash",
                |s| s.params.toggle_deco(crate::logic::DecoSwitch::Slash),
                |p| p.deco.slash = true,
            ),
            (
                "pedal",
                |s| s.params.toggle_deco(crate::logic::DecoSwitch::Pedal),
                |p| p.deco.pedal = true,
            ),
            (
                "deco amount",
                |s| s.params.turn_deco_amount(3),
                |p| p.deco.amount = true,
            ),
        ];
        let expected_send = |mode| match mode {
            AcceptMode::Bar => Some(ApplyAt::NextBar),
            AcceptMode::Sequence => Some(ApplyAt::NextSequence),
            AcceptMode::SequenceOnApply => None,
        };
        for mode in MODES {
            for (name, edit, mark) in controls {
                let mut s = Sim::playing(mode);
                s.edit(edit);
                assert_eq!(
                    s.sends.first().copied(),
                    expected_send(mode),
                    "{name} {mode:?}"
                );
                let mut want = Pending {
                    waiting: true,
                    apply: mode == AcceptMode::SequenceOnApply,
                    ..Pending::default()
                };
                mark(&mut want);
                assert_eq!(s.pending(), want, "{name} {mode:?}");
                if mode == AcceptMode::SequenceOnApply {
                    s.react(accept::Trigger::ApplyClicked);
                    assert_eq!(s.sends, [ApplyAt::NextSequence], "{name}: ZASTOSUJ sends");
                }
                s.engine(true);
                s.engine(false);
                assert_eq!(s.pending(), Pending::default(), "{name} {mode:?}: taken");
            }
        }
    }

    #[test]
    fn reverting_the_selection_stops_the_blink_of_that_control() {
        let mut s = Sim::playing(AcceptMode::SequenceOnApply);
        s.edit(|p| p.params.root = 5);
        s.edit(|p| p.params.root = 0);
        assert_eq!(s.pending(), Pending::default());
        s.edit(|p| p.bass.octave = 3);
        s.edit(|p| p.bass.octave = 2);
        assert_eq!(s.pending(), Pending::default());
    }

    #[test]
    fn editing_again_while_queued_keeps_comparing_with_the_playing_config() {
        let mut s = Sim::playing(AcceptMode::Bar);
        s.edit(|p| p.params.root = 7);
        s.edit(|p| p.params.scale = Scale::Lydian);
        let p = s.pending();
        assert!(p.key && p.scale && !p.apply);
        s.engine(true);
        s.engine(false);
        assert_eq!(s.model.active().unwrap().params.scale, Scale::Lydian);
        assert!(!s.pending().waiting);
    }

    #[test]
    fn stopped_engine_never_blinks_and_drops_the_queue() {
        let mut s = Sim::playing(AcceptMode::Sequence);
        s.edit(|p| p.params.root = 3);
        s.model.observe(&state(false, false));
        assert!(!s.model.is_queued());
        for mode in MODES {
            let p = Pending::of(mode, false, true, &s.model, &s.gui);
            assert_eq!(p, Pending::default());
        }
    }

    #[test]
    fn bpm_change_does_not_blink() {
        let mut s = Sim::playing(AcceptMode::SequenceOnApply);
        s.edit(|p| p.params.bpm = 90.0);
        assert_eq!(s.pending(), Pending::default());
    }

    #[test]
    fn mute_route_velocity_and_gate_never_wait_or_blink() {
        for mode in MODES {
            let mut s = Sim::playing(mode);
            s.edit(|p| p.pad.muted = true);
            s.edit(|p| p.bass.velocity = 50);
            s.edit(|p| p.bass.route.channel = 7);
            s.edit(|p| p.bass.gate_permille = 300);
            s.edit(|p| p.arp.gate_permille = 900);
            assert!(
                s.sends.is_empty(),
                "{mode:?}: no replacement for live values"
            );
            assert_eq!(s.pending(), Pending::default(), "{mode:?}");
        }
    }

    #[test]
    fn edits_of_both_parts_wait_together_and_go_out_in_one_send() {
        let mut s = Sim::playing(AcceptMode::SequenceOnApply);
        s.edit(|p| p.pad.voicing = Voicing::Wide);
        s.edit(|p| p.pad.rhythm = PartRhythm::Hold);
        s.edit(|p| p.bass.notes = BassNotes::RootFifth);
        s.edit(|p| p.bass.accent = false);
        assert!(s.sends.is_empty(), "SEKW.+OK sends nothing before ZASTOSUJ");
        let want = Pending {
            waiting: true,
            apply: true,
            pad: PadPending {
                voicing: true,
                rhythm: true,
                ..PadPending::default()
            },
            bass: BassPending {
                notes: true,
                accent: true,
                ..BassPending::default()
            },
            ..Pending::default()
        };
        assert_eq!(s.pending(), want);
        s.react(accept::Trigger::ApplyClicked);
        assert_eq!(
            s.sends,
            [ApplyAt::NextSequence],
            "one replacement for both parts"
        );
        let queued = s.model.queued.as_ref().unwrap();
        assert_eq!(queued.setup.pad.voicing, Voicing::Wide);
        assert_eq!(queued.setup.bass.notes, BassNotes::RootFifth);
        s.engine(true);
        s.engine(false);
        assert_eq!(s.pending(), Pending::default());
        let active = s.model.active().unwrap();
        assert_eq!(active.pad.rhythm, PartRhythm::Hold);
        assert!(!active.bass.accent);
    }

    #[test]
    fn immediate_modes_send_each_edit_of_either_part_at_the_right_time() {
        let table = [
            (AcceptMode::Bar, ApplyAt::NextBar),
            (AcceptMode::Sequence, ApplyAt::NextSequence),
        ];
        for (mode, at) in table {
            let mut s = Sim::playing(mode);
            s.edit(|p| p.pad.voices = 3);
            s.edit(|p| p.bass.rhythm = PartRhythm::Steps(Rate::Sixteenth));
            assert_eq!(s.sends, [at, at], "{mode:?}");
            let q = s.model.queued.as_ref().unwrap();
            assert_eq!(q.setup.pad.voices, 3, "the last send carries both edits");
            assert_eq!(q.setup.bass.rhythm, PartRhythm::Steps(Rate::Sixteenth));
        }
    }

    #[test]
    fn arp_edits_wait_with_the_other_parts_and_live_values_do_not() {
        for mode in MODES {
            let mut s = Sim::playing(mode);
            s.edit(|p| p.arp.muted = true);
            s.edit(|p| p.arp.velocity = 30);
            s.edit(|p| p.arp.route.channel = 9);
            assert!(s.sends.is_empty(), "{mode:?}");
            assert_eq!(s.pending(), Pending::default(), "{mode:?}");
        }
        let mut s = Sim::playing(AcceptMode::SequenceOnApply);
        s.edit(|p| p.arp.pattern = ArpPattern::Down);
        s.edit(|p| p.arp.octaves = 3);
        s.edit(|p| p.arp.rate = Rate::Eighth);
        s.edit(|p| p.arp.accent = false);
        s.edit(|p| p.arp.ratchet = 2);
        s.edit(|p| p.arp.restart = ArpRestart::Free);
        s.edit(|p| p.arp.rnd_dir = true);
        s.edit(|p| p.pad.voices = 3);
        assert!(s.sends.is_empty());
        assert_eq!(
            s.pending(),
            Pending {
                waiting: true,
                apply: true,
                pad: PadPending {
                    voices: true,
                    ..PadPending::default()
                },
                arp: ArpPending {
                    pattern: true,
                    octaves: true,
                    rate: true,
                    accent: true,
                    ratchet: true,
                    restart: true,
                    rnd_dir: true,
                },
                ..Pending::default()
            }
        );
        s.react(accept::Trigger::ApplyClicked);
        assert_eq!(s.sends, [ApplyAt::NextSequence], "Pad and Arp in one send");
        s.engine(true);
        s.engine(false);
        assert_eq!(s.pending(), Pending::default());
        assert_eq!(s.model.active().unwrap().arp.octaves, 3);
        s.edit(|p| p.arp.octaves = 2);
        s.edit(|p| p.arp.octaves = 3);
        assert_eq!(s.pending(), Pending::default(), "reverted: no blink");
    }

    #[test]
    fn immediate_modes_send_an_arp_edit_at_the_right_time() {
        for (mode, at) in [
            (AcceptMode::Bar, ApplyAt::NextBar),
            (AcceptMode::Sequence, ApplyAt::NextSequence),
        ] {
            let mut s = Sim::playing(mode);
            s.edit(|p| p.arp.pattern = ArpPattern::UpDown);
            assert_eq!(s.sends, [at], "{mode:?}");
            assert!(s.pending().arp.pattern);
        }
    }

    #[test]
    fn choice_led_keeps_the_playing_value_lit_and_blinks_the_new_one() {
        let leds = |sel: u8, act: u8, blinking: bool| -> Vec<Led> {
            (0..4u8)
                .map(|i| choice_led(&i, &sel, Some(&act), blinking))
                .collect()
        };
        assert_eq!(leds(2, 1, true), [Led::Off, Led::On, Led::Blink, Led::Off]);
        assert_eq!(leds(2, 2, false), [Led::Off, Led::Off, Led::On, Led::Off]);
        assert_eq!(
            choice_led(&1, &1, None, false),
            Led::On,
            "stopped: selection lit"
        );
    }
}
