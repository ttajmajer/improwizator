//! The whole front panel in one call: [`Panel::show`] paints it from a view of the state,
//! applies what the user turns and presses to the setup and the accept mode, and reports what
//! only the host can do (transport, APPLY, language, ...) as [`UiAction`]s.

use std::time::Duration;

use egui::Id;
use impro_core::Scale;
use impro_engine::{RouteError, MAX_BPM, MIN_BPM};
use impro_model::accept::{AcceptMode, ApplyButton};
use impro_model::i18n::{self, Lang, Msg, Notice};
use impro_model::logic::{self, ChordLabel, View};
use impro_model::logic_parts::Setup;
use impro_model::pending::{choice_led, Led, Pending, BLINK_PERIOD};

use crate::about;
use crate::panel::{self, DisplayInput, Layout};
use crate::panel_parts::PartsLayout;
use crate::theme::Palette;
use crate::widgets::{Btn, Gfx, LedPos, Ring};

const DEFAULT_BPM: f64 = 120.0;
const DEFAULT_BARS: usize = 8;
const DEFAULT_SEED: u64 = 1;

/// What the host of the panel offers; the panel leaves out the controls of what it lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelHost {
    /// START/STOP and PANIC keys (a plugin follows the transport of its host instead).
    pub show_transport_buttons: bool,
    /// MIDI PORTS link in the header (the choice of system output ports).
    pub show_midi_ports: bool,
    /// The TEMPO knob sets `setup.params.bpm`; otherwise it only shows it (e.g. the host tempo).
    pub tempo_editable: bool,
}

impl PanelHost {
    /// The standalone app: every control.
    pub const APP: Self = Self {
        show_transport_buttons: true,
        show_midi_ports: true,
        tempo_editable: true,
    };
}

impl Default for PanelHost {
    fn default() -> Self {
        Self::APP
    }
}

/// What the user did that the host has to carry out or react to. Edits of the setup and of
/// the accept mode are already applied when [`Panel::show`] returns; the actions about them
/// (`TempoChanged`, `AcceptModeChanged`, `RouteStepped`) only say that they happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    Start,
    Stop,
    Panic,
    /// APPLY: send the waiting changes.
    Apply,
    /// MANUAL key: switch the manual chord mode on or off.
    ToggleManual,
    /// NEXT key: go to the next chord at the next bar (manual mode).
    NextChord,
    /// Click on pad `k` (0-based) in manual mode: go to that chord at the next bar.
    JumpTo(usize),
    /// RANDOM SEED: the host puts a new seed into the setup.
    RandomizeSeed,
    /// The TEMPO knob changed `setup.params.bpm` (already clamped).
    TempoChanged,
    /// An ACCEPT key changed the accept mode.
    AcceptModeChanged,
    /// A PORT or CH step of a part: the setup holds the new route, or the error says why it
    /// stayed as it was.
    RouteStepped(Result<(), RouteError>),
    /// EN | PL in the header.
    SetLang(Lang),
    /// MIDI PORTS in the header (only with [`PanelHost::show_midi_ports`]).
    ToggleMidiPorts,
    /// MIDI LEARN on the control with this target key: the next MIDI message maps to it.
    LearnArm(&'static str),
    /// Leave the armed MIDI learn (menu or Esc).
    LearnCancel,
    /// CLEAR MAPPING on the control with this target key.
    LearnClear(&'static str),
}

/// MIDI learn keys of pads 1-8.
const PAD_KEYS: [&str; 8] = [
    "trigger.chord_1",
    "trigger.chord_2",
    "trigger.chord_3",
    "trigger.chord_4",
    "trigger.chord_5",
    "trigger.chord_6",
    "trigger.chord_7",
    "trigger.chord_8",
];

/// MIDI learn state the panel shows; target keys are the ones of the saved mappings.
#[derive(Debug, Clone, Copy, Default)]
pub struct LearnView<'a> {
    /// The target waiting for a MIDI message.
    pub armed: Option<&'a str>,
    /// Mapped targets with the description of their source, e.g. `("pad.velocity", "CC 74 · ch 1")`.
    pub mapped: &'a [(&'a str, &'a str)],
    /// A MIDI message came in lately.
    pub midi_in_lit: bool,
    /// Outcome of the last MIDI learn that the screen reports.
    pub notice: Option<LearnNotice<'a>>,
}

/// What the screen says about a finished or refused MIDI learn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearnNotice<'a> {
    /// The message was a note, but the parameter takes a CC.
    NeedsCc,
    /// The source was mapped to another control before: its name or key.
    Moved { from: &'a str },
}

impl LearnView<'_> {
    /// Text of the screen line: the prompt while armed, else the notice.
    pub fn screen_text(&self) -> Option<String> {
        if self.armed.is_some() {
            return Some(Msg::LearnPrompt.t().to_string());
        }
        self.notice.map(|n| match n {
            LearnNotice::NeedsCc => Msg::LearnNeedsCc.t().to_string(),
            LearnNotice::Moved { from } => format!("{} {from}", Msg::LearnMovedFrom.t()),
        })
    }
}

impl LearnView<'_> {
    pub const fn empty() -> Self {
        LearnView {
            armed: None,
            mapped: &[],
            midi_in_lit: false,
            notice: None,
        }
    }
}

/// What the panel shows besides the settings it edits.
pub struct PanelView<'a> {
    /// Playing or not, the current chord, the notes of the parts.
    pub view: &'a View,
    /// Setup of the progression that sounds now: waiting controls blink between it and the
    /// edited setup.
    pub active: Option<&'a Setup>,
    /// Which controls wait for the accept mode.
    pub pending: &'a Pending,
    pub apply: ApplyButton,
    /// Chords on the pads: the playing progression, or a preview of the setup while stopped.
    pub labels: &'a [ChordLabel],
    /// Bars counted from START.
    pub bar: u64,
    /// A replacement waits in the engine for its bar start.
    pub queued: bool,
    /// Shown on the screen instead of the status line.
    pub message: Option<&'a Notice>,
    /// The MIDI output is ready: lights MIDI OUT and enables START, APPLY and PANIC.
    pub online: bool,
    pub learn: LearnView<'a>,
}

/// The front panel with the state that lives only in the UI (layout, About window).
pub struct Panel {
    layout: Layout,
    parts_layout: PartsLayout,
    about_open: bool,
    learn_keys: Vec<&'static str>,
    midi_in_clicked: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    /// MIDI learn target keys of the controls of the last frame, one entry per control (the
    /// keys of a choice group repeat).
    pub fn learn_keys(&self) -> &[&'static str] {
        &self.learn_keys
    }

    /// The MIDI IN link of the header was clicked in the last frame (only with
    /// [`PanelHost::show_midi_ports`]). Not a [`UiAction`], so that hosts that match every action
    /// need no new arm.
    pub fn midi_in_clicked(&self) -> bool {
        self.midi_in_clicked
    }

    pub fn new() -> Self {
        Self {
            layout: Layout::new(),
            parts_layout: PartsLayout::new(),
            about_open: false,
            learn_keys: Vec::new(),
            midi_in_clicked: false,
        }
    }

    /// Paints the panel over the whole window of `ui` and applies the user's edits to `setup`
    /// and `mode`; returns what the host has to do, in the order the user did it.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        host: &PanelHost,
        view: &PanelView,
        setup: &mut Setup,
        mode: &mut AcceptMode,
    ) -> Vec<UiAction> {
        let ctx = ui.ctx().clone();
        let pend = view.pending;
        if pend.waiting {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        let window = ctx.content_rect();
        ui.set_clip_rect(window);
        let mut fit = panel::fit(window.width(), window.height());
        fit.ox += window.min.x;
        fit.oy += window.min.y;
        let painter = ui.painter().with_clip_rect(window);
        let g = Gfx {
            painter: &painter,
            fit,
            pal: Palette::for_dark_mode(ctx.theme() == egui::Theme::Dark),
            time: ctx.input(|i| i.time),
            learn: view.learn,
            learn_acts: Default::default(),
            learn_keys: Default::default(),
        };

        let mut actions = Vec::new();
        let l = &self.layout;
        g.chassis(window);
        for plate in l.plates {
            g.plate(plate);
        }
        g.header(l.header, view.online, view.learn.midi_in_lit);
        if let Some(lang) = g.lang_switch(ui, l.header, i18n::lang()) {
            actions.push(UiAction::SetLang(lang));
        }
        let mut links = vec![(Msg::About.t(), Msg::TipAbout.t())];
        if host.show_midi_ports {
            links.push((Msg::MidiPorts.t(), Msg::TipMidiPorts.t()));
            links.push((Msg::MidiIn.t(), Msg::TipMidiIn.t()));
        }
        self.midi_in_clicked = false;
        match g.header_links(ui, l.header, &links) {
            Some(0) => self.about_open = !self.about_open,
            Some(1) => actions.push(UiAction::ToggleMidiPorts),
            Some(_) => self.midi_in_clicked = true,
            None => {}
        }
        if self.about_open {
            about::about(&ctx, &mut self.about_open);
        }
        g.section_marks(
            self.parts_layout.harmony_caption,
            &[self.parts_layout.divider_y],
        );

        let labels = view.labels;
        g.caption(l.pads_caption, Msg::Progression.t());
        let manual = setup.params.manual;
        for (i, cell) in l.pads(labels.len()).into_iter().enumerate() {
            let key = PAD_KEYS.get(i).copied();
            let mut state = (
                view.view.current == Some(i),
                view.view.queued_chord == Some(i),
            );
            let mut label = (labels[i].numeral.as_str(), labels[i].name.as_str());
            let mut dim = false;
            if let Some(b) = view.view.bridge.as_ref().filter(|b| b.playing) {
                if b.landing {
                    if i == 0 {
                        state = (true, false);
                        label = (
                            b.landing_label.numeral.as_str(),
                            b.landing_label.name.as_str(),
                        );
                    }
                } else {
                    dim = true;
                    state = (false, i == 0);
                    if i == 0 {
                        label = (
                            b.landing_label.numeral.as_str(),
                            b.landing_label.name.as_str(),
                        );
                    }
                }
            }
            let id = Id::unique(("chord_pad", i));
            if g.pad(
                ui,
                id,
                cell,
                label,
                state,
                (manual, dim),
                (Msg::TipPadJump.t(), key),
            ) {
                actions.push(UiAction::JumpTo(i));
            }
        }

        let current = view.view.current.and_then(|i| labels.get(i));
        let message_text = view
            .learn
            .screen_text()
            .or_else(|| view.message.map(Notice::text));
        let text = panel::display_text(&DisplayInput {
            setup: &*setup,
            parts: &view.view.parts,
            playing: view.view.playing,
            bar: view.bar,
            current,
            chord_index: view.view.current.unwrap_or(0),
            progression_len: labels.len(),
            mode: *mode,
            queued: view.queued,
            waiting_for_apply: view.apply == ApplyButton::Blinking,
            message: message_text.as_deref(),
            bridge: view.view.bridge.as_ref(),
        });
        g.screen(
            l.display_bezel,
            l.display,
            &text,
            view.view.playing,
            message_text.is_some(),
        );

        if view.learn.armed.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            actions.push(UiAction::LearnCancel);
        }

        let mut d = Draw {
            setup,
            mode,
            active: view.active,
            layout: &self.layout,
            parts_layout: &self.parts_layout,
            host,
            online: view.online,
            actions,
        };
        d.knobs(ui, &g, pend);
        d.selectors(ui, &g, pend);
        d.accept_switch(ui, &g);
        d.transport(ui, &g, view.view.playing, view.apply);
        d.pad_plate(ui, &g, pend);
        d.bass_plate(ui, &g, pend);
        d.arp_plate(ui, &g, pend);
        d.generator_plate(ui, &g, pend);
        let mut actions = d.actions;
        actions.extend(g.learn_acts.take());
        self.learn_keys = g.learn_keys.take();
        actions
    }
}

/// Target keys of every MIDI learn control of the panel (one entry per control, the keys of a
/// choice group repeat), found by drawing one headless frame of the standalone app panel.
pub fn learn_keys() -> Vec<&'static str> {
    let ctx = egui::Context::default();
    let mut panel = Panel::new();
    let mut setup = Setup::default();
    let mut mode = AcceptMode::default();
    let pending = Pending::default();
    let labels = vec![
        ChordLabel {
            numeral: String::new(),
            name: String::new(),
        };
        8
    ];
    let view = View {
        playing: false,
        current: None,
        status: String::new(),
        manual: false,
        queued_chord: None,
        parts: Default::default(),
        bridge: None,
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400.0, 900.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        let pv = PanelView {
            view: &view,
            active: None,
            pending: &pending,
            apply: ApplyButton::Blinking,
            labels: &labels,
            bar: 0,
            queued: false,
            message: None,
            online: true,
            learn: LearnView::empty(),
        };
        panel.show(ui, &PanelHost::APP, &pv, &mut setup, &mut mode);
    });
    out.textures_delta.clear();
    panel.learn_keys().to_vec()
}

/// One frame of the panel: the controls paint themselves and apply the user's edits here.
pub(crate) struct Draw<'a> {
    pub(crate) setup: &'a mut Setup,
    pub(crate) mode: &'a mut AcceptMode,
    pub(crate) active: Option<&'a Setup>,
    pub(crate) layout: &'a Layout,
    pub(crate) parts_layout: &'a PartsLayout,
    pub(crate) host: &'a PanelHost,
    pub(crate) online: bool,
    pub(crate) actions: Vec<UiAction>,
}

impl Draw<'_> {
    fn set_bpm(&mut self, bpm: f64) {
        self.setup.params.bpm = bpm.clamp(MIN_BPM, MAX_BPM);
        self.actions.push(UiAction::TempoChanged);
    }

    /// Lamp level of a waiting control: blinks between lit and dim (like APPLY).
    pub(crate) fn level(g: &Gfx, led: Led) -> f32 {
        match led {
            Led::Off => 0.0,
            Led::On => 1.0,
            Led::Blink if panel::blink(g.time, BLINK_PERIOD) => 1.0,
            Led::Blink => 0.15,
        }
    }

    fn knobs(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let active = self.active.cloned().unwrap_or_default();
        // A waiting ring alternates between the value picked and the value that plays.
        let show_new = !pend.waiting || panel::blink(g.time, BLINK_PERIOD);
        let [tempo, bars, seed] = self.layout.knobs;
        let bpm = self.setup.params.clamped_bpm();
        let out = g.knob_k(
            ui,
            Id::unique("knob_tempo"),
            tempo,
            &Ring::Range(panel::norm(bpm, MIN_BPM, MAX_BPM)),
            2.5,
            Msg::TipTempo.t(),
            Some("app.bpm"),
        );
        if self.host.tempo_editable {
            if out.reset {
                self.set_bpm(DEFAULT_BPM);
            } else if out.steps != 0 {
                self.set_bpm((bpm + f64::from(out.steps)).round());
            }
        }
        g.knob_caption(
            tempo,
            "TEMPO",
            &format!("{:.0} BPM", self.setup.params.clamped_bpm()),
        );

        let cur = self.setup.params.clamped_bars();
        let shown = if pend.bars && !show_new {
            active.params.clamped_bars()
        } else {
            cur
        };
        let out = g.knob_k(
            ui,
            Id::unique("knob_bars"),
            bars,
            &Ring::Range(panel::norm(shown as f64, 1.0, logic::MAX_BARS as f64)),
            14.0,
            Msg::TipBars.t(),
            Some("bars"),
        );
        if out.reset {
            self.setup.params.bars = DEFAULT_BARS;
        } else if out.steps != 0 {
            self.setup.params.bars = panel::apply_steps_bars(cur, out.steps);
        }
        g.knob_caption(
            bars,
            Msg::Bars.t(),
            &format!("{:02}", self.setup.params.clamped_bars()),
        );

        let shown = if pend.seed && !show_new {
            active.params.seed
        } else {
            self.setup.params.seed
        };
        let out = g.knob(
            ui,
            Id::unique("knob_seed"),
            seed,
            &Ring::Endless(panel::seed_phase(shown)),
            6.0,
            Msg::TipSeed.t(),
        );
        if out.reset {
            self.setup.params.seed = DEFAULT_SEED;
        } else if out.steps != 0 {
            self.setup.params.seed = panel::apply_steps_seed(self.setup.params.seed, out.steps);
        }
        g.knob_caption(
            seed,
            Msg::Seed.t(),
            &panel::seed_text(self.setup.params.seed),
        );
    }

    fn selectors(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let l = self.layout;
        let active = self.active;
        g.caption(l.scales_caption, Msg::Scale.t());
        for (i, scale) in Scale::ALL.into_iter().enumerate() {
            let led = choice_led(
                &scale,
                &self.setup.params.scale,
                active.map(|a| &a.params.scale),
                pend.scale,
            );
            let b = Btn {
                label: panel::short_scale_label(scale),
                label_size: 11.0,
                led: Self::level(g, led),
                led_color: g.pal.amber,
                led_pos: LedPos::Left,
                enabled: true,
            };
            if g.learn_hover(
                g.button_k(ui, Id::unique(("scale", i)), l.scales[i], &b, Some("scale")),
                Some("scale"),
            )
            .clicked()
            {
                self.setup.params.scale = scale;
            }
        }
        g.caption(l.chord_caption, Msg::BarsPerChord.t());
        for (i, bars) in panel::CHORD_BARS.into_iter().enumerate() {
            let led = choice_led(
                &bars,
                &self.setup.params.chord_bars,
                active.map(|a| &a.params.chord_bars),
                pend.chord_bars,
            );
            let b = Btn {
                label: &bars.bars().to_string(),
                label_size: 13.0,
                led: Self::level(g, led),
                led_color: g.pal.amber,
                led_pos: LedPos::Top,
                enabled: true,
            };
            if g.learn_hover(
                g.button_k(
                    ui,
                    Id::unique(("chord_bars", i)),
                    l.chord_bars[i],
                    &b,
                    Some("chord_bars"),
                ),
                Some("chord_bars"),
            )
            .clicked()
            {
                self.setup.params.chord_bars = bars;
            }
        }
        g.caption(l.keys_caption, Msg::Key.t());
        let selected = self.setup.params.key();
        for (i, name) in logic::ROOT_NAMES.iter().enumerate() {
            let led = choice_led(
                &(i as u8),
                &self.setup.params.root,
                active.map(|a| &a.params.root),
                pend.key,
            );
            let hint = panel::key_hint_led(impro_core::key_hint(
                selected,
                impro_core::PitchClass::new(i as u8),
            ));
            let hinted = led == Led::Off && hint.is_some();
            let (level, color) = match hint {
                Some((level, green)) if hinted => {
                    (level, if green { g.pal.green } else { g.pal.amber })
                }
                _ => (Self::level(g, led), g.pal.amber),
            };
            let b = Btn {
                label: name,
                label_size: 14.0,
                led: level,
                led_color: color,
                led_pos: LedPos::Top,
                enabled: true,
            };
            let tip = match impro_core::key_hint(selected, impro_core::PitchClass::new(i as u8)) {
                impro_core::Hint::Near(_) => Msg::TipKeyHint.t(),
                impro_core::Hint::Relative => Msg::TipKeyRelative.t(),
                _ => "",
            };
            let resp = g.button_k(ui, Id::unique(("key", i)), l.keys[i], &b, Some("key"));
            if resp.on_hover_text(g.learn_tip(Some("key"), tip)).clicked() {
                self.setup.params.root = i as u8;
            }
        }
        g.caption(l.key_change_caption, Msg::KeyChange.t());
        for (i, mode) in logic::KeyChange::ALL.into_iter().enumerate() {
            let b = Btn {
                label: mode.label(),
                label_size: 8.5,
                led: f32::from(u8::from(self.setup.params.key_change == mode)),
                led_color: g.pal.amber,
                led_pos: LedPos::Top,
                enabled: true,
            };
            let tip = match mode {
                logic::KeyChange::Jump => Msg::TipKeyJump.t(),
                logic::KeyChange::Bridge => Msg::TipKeyBridge.t(),
            };
            let resp = g
                .button_k(
                    ui,
                    Id::unique(("key_change", i)),
                    l.key_change[i],
                    &b,
                    Some("key_change"),
                )
                .on_hover_text(g.learn_tip(Some("key_change"), tip));
            if resp.clicked() {
                self.setup.params.key_change = mode;
            }
        }
    }

    fn accept_switch(&mut self, ui: &mut egui::Ui, g: &Gfx) {
        let l = self.layout;
        g.caption(l.accept_caption, Msg::AcceptChanges.t());
        for (i, mode) in AcceptMode::ALL.into_iter().enumerate() {
            let b = Btn {
                label: mode.label(),
                label_size: 8.5,
                led: f32::from(u8::from(*self.mode == mode)),
                led_color: g.pal.amber,
                led_pos: LedPos::Top,
                enabled: true,
            };
            let resp = g
                .button_k(
                    ui,
                    Id::unique(("accept", i)),
                    l.accept[i],
                    &b,
                    Some("accept"),
                )
                .on_hover_text(g.learn_tip(Some("accept"), mode.hint()));
            if resp.clicked() && *self.mode != mode {
                *self.mode = mode;
                self.actions.push(UiAction::AcceptModeChanged);
            }
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui, g: &Gfx, playing: bool, apply: ApplyButton) {
        let l = self.layout;
        let online = self.online;
        let transport = self.host.show_transport_buttons;
        if transport {
            let b = Btn {
                label: if playing { "STOP" } else { "START" },
                label_size: 26.0,
                led: f32::from(u8::from(playing)),
                led_color: g.pal.green,
                led_pos: LedPos::Top,
                enabled: online,
            };
            let resp = g.button_k(
                ui,
                Id::unique("start"),
                l.start,
                &b,
                Some("action.start_stop"),
            );
            if g.learn_hover(resp, Some("action.start_stop")).clicked() {
                self.actions.push(if playing {
                    UiAction::Stop
                } else {
                    UiAction::Start
                });
            }
        }
        let waiting = apply == ApplyButton::Blinking;
        let blink_on = waiting && panel::blink(g.time, BLINK_PERIOD);
        let b = Btn {
            label: Msg::Apply.t(),
            label_size: 12.0,
            led: if blink_on {
                1.0
            } else {
                f32::from(u8::from(waiting)) * 0.15
            },
            led_color: g.pal.amber,
            led_pos: LedPos::Top,
            enabled: online && waiting,
        };
        let resp = g.button_k(ui, Id::unique("apply"), l.apply, &b, Some("trigger.apply"));
        if g.learn_hover(resp, Some("trigger.apply")).clicked() {
            self.actions.push(UiAction::Apply);
        }
        let b = Btn {
            label: Msg::RandomSeed.t(),
            label_size: 11.0,
            led: 0.0,
            led_color: g.pal.amber,
            led_pos: LedPos::Top,
            enabled: true,
        };
        let key = Some("trigger.randomize_seed");
        let resp = g.button_k(ui, Id::unique("random"), l.random, &b, key);
        if g.learn_hover(resp, key).clicked() {
            self.actions.push(UiAction::RandomizeSeed);
        }
        let manual = self.setup.params.manual;
        let b = Btn {
            label: Msg::Manual.t(),
            label_size: 12.0,
            led: f32::from(u8::from(manual)),
            led_color: g.pal.amber,
            led_pos: LedPos::Left,
            enabled: true,
        };
        let resp = g.button_k(ui, Id::unique("manual"), l.manual, &b, Some("manual"));
        if resp
            .on_hover_text(g.learn_tip(Some("manual"), Msg::TipManual.t()))
            .clicked()
        {
            self.actions.push(UiAction::ToggleManual);
        }
        let key = Some("trigger.next_chord");
        let b = Btn {
            label: Msg::NextChord.t(),
            label_size: 12.0,
            led: 0.0,
            led_color: g.pal.amber,
            led_pos: LedPos::Top,
            enabled: manual,
        };
        let resp = g.button_k(ui, Id::unique("next_chord"), l.next, &b, key);
        if resp
            .on_hover_text(g.learn_tip(key, Msg::TipNextChord.t()))
            .clicked()
        {
            self.actions.push(UiAction::NextChord);
        }
        if transport {
            let b = Btn {
                label: "PANIC",
                label_size: 13.0,
                led: 0.35,
                led_color: g.pal.red,
                led_pos: LedPos::Top,
                enabled: online,
            };
            let key = Some("action.panic");
            let resp = g.button_k(ui, Id::unique("panic"), l.panic, &b, key);
            if g.learn_hover(resp, key).clicked() {
                self.actions.push(UiAction::Panic);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_frame(
        ctx: &egui::Context,
        input: egui::RawInput,
        learn: LearnView,
        setup: &mut Setup,
    ) -> Vec<UiAction> {
        run_frame_with(ctx, input, learn, setup, ApplyButton::Blinking).0
    }

    fn run_frame_with(
        ctx: &egui::Context,
        input: egui::RawInput,
        learn: LearnView,
        setup: &mut Setup,
        apply: ApplyButton,
    ) -> (Vec<UiAction>, Vec<&'static str>, Vec<String>) {
        run_frame_bridge(ctx, input, learn, setup, apply, None)
    }

    fn run_frame_bridge(
        ctx: &egui::Context,
        input: egui::RawInput,
        learn: LearnView,
        setup: &mut Setup,
        apply: ApplyButton,
        bridge: Option<logic::BridgeView>,
    ) -> (Vec<UiAction>, Vec<&'static str>, Vec<String>) {
        let mut panel = Panel::new();
        let mut mode = AcceptMode::default();
        let pending = Pending::default();
        let labels = vec![
            ChordLabel {
                numeral: "I".into(),
                name: "C".into(),
            };
            8
        ];
        let view = View {
            playing: false,
            current: None,
            status: String::new(),
            manual: false,
            queued_chord: None,
            parts: Default::default(),
            bridge,
        };
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input, |ui| {
            let pv = PanelView {
                view: &view,
                active: None,
                pending: &pending,
                apply,
                labels: &labels,
                bar: 0,
                queued: false,
                message: None,
                online: true,
                learn,
            };
            actions = panel.show(ui, &PanelHost::APP, &pv, setup, &mut mode);
        });
        out.textures_delta.clear();
        let texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        (actions, panel.learn_keys().to_vec(), texts)
    }

    fn input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            events,
            ..Default::default()
        }
    }

    fn right_click_opens_a_menu(
        at: impl Fn(&Layout, panel::Fit) -> egui::Pos2,
        apply: ApplyButton,
    ) -> bool {
        let ctx = egui::Context::default();
        let mut setup = Setup::default();
        let size = egui::vec2(1400.0, 900.0);
        let fit = panel::fit(size.x, size.y);
        let pos = at(&Layout::new(), fit);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![egui::Event::PointerMoved(pos)],
            vec![click(true)],
            vec![click(false)],
            vec![],
        ];
        for events in frames {
            run_frame_with(&ctx, input(events), LearnView::empty(), &mut setup, apply);
        }
        ctx.any_popup_open()
    }

    fn left_click_actions(manual: bool, at: impl Fn(&Layout) -> panel::R) -> Vec<UiAction> {
        let ctx = egui::Context::default();
        let mut setup = Setup::default();
        setup.params.manual = manual;
        let fit = panel::fit(1400.0, 900.0);
        let r = at(&Layout::new());
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let pos = egui::pos2(fit.ox + cx * fit.scale, fit.oy + cy * fit.scale);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![egui::Event::PointerMoved(pos)],
            vec![click(true)],
            vec![click(false)],
            vec![],
        ];
        let mut all = Vec::new();
        for events in frames {
            let apply = ApplyButton::Blinking;
            let (a, ..) =
                run_frame_with(&ctx, input(events), LearnView::empty(), &mut setup, apply);
            all.extend(a);
        }
        all
    }

    #[test]
    fn pad_1_shows_chord_i_of_the_new_key_while_it_lands() {
        let landing_view = |landing| logic::BridgeView {
            playing: true,
            landing,
            status: "MOST C→G".into(),
            chord: None,
            landing_label: ChordLabel {
                numeral: "I".into(),
                name: "Gsus".into(),
            },
        };
        let texts = |bridge| {
            let ctx = egui::Context::default();
            let mut setup = Setup::default();
            let apply = ApplyButton::Blinking;
            run_frame_bridge(
                &ctx,
                input(vec![]),
                LearnView::empty(),
                &mut setup,
                apply,
                bridge,
            )
            .2
        };
        let count = |t: &[String]| t.iter().filter(|s| s.as_str() == "Gsus").count();
        assert_eq!(count(&texts(None)), 0);
        assert_eq!(count(&texts(Some(landing_view(true)))), 1);
        assert_eq!(count(&texts(Some(landing_view(false)))), 1);
    }

    #[test]
    fn manual_keys_and_pads_act_only_in_manual_mode() {
        let manual_key = |l: &Layout| l.manual;
        let next_key = |l: &Layout| l.next;
        let pad_2 = |l: &Layout| l.pads(8)[2];
        assert_eq!(
            left_click_actions(false, manual_key),
            [UiAction::ToggleManual]
        );
        assert_eq!(left_click_actions(true, next_key), [UiAction::NextChord]);
        assert_eq!(left_click_actions(true, pad_2), [UiAction::JumpTo(2)]);
        assert!(left_click_actions(false, next_key).is_empty());
        assert!(left_click_actions(false, pad_2).is_empty());
    }

    #[test]
    fn only_controls_with_a_key_have_a_learn_menu() {
        let centre = |r: crate::panel::R, fit: panel::Fit| {
            egui::pos2(
                fit.ox + (r.x + r.w / 2.0) * fit.scale,
                fit.oy + (r.y + r.h / 2.0) * fit.scale,
            )
        };
        let on = ApplyButton::Blinking;
        assert!(right_click_opens_a_menu(|l, f| centre(l.apply, f), on));
        assert!(right_click_opens_a_menu(|l, f| centre(l.scales[0], f), on));
        let idle = ApplyButton::Inactive;
        assert!(right_click_opens_a_menu(|l, f| centre(l.apply, f), idle));
        let port = crate::panel_parts::PartsLayout::new()
            .pad
            .frame
            .route
            .port
            .plus;
        assert!(!right_click_opens_a_menu(|_, f| centre(port, f), on));
    }

    #[test]
    fn learn_keys_are_unique_per_control_and_cover_the_panel() {
        let ctx = egui::Context::default();
        let mut setup = Setup::default();
        let (_, keys, _) = run_frame_with(
            &ctx,
            input(vec![]),
            LearnView::empty(),
            &mut setup,
            ApplyButton::Blinking,
        );
        let groups: &[(&str, usize)] = &[
            ("scale", 7),
            ("chord_bars", 3),
            ("key", 12),
            ("key_change", 2),
            ("accept", 3),
            ("pad.chord_type", 6),
            ("pad.spread", 3),
            ("pad.rhythm", 5),
            ("bass.root", 2),
            ("bass.notes", 4),
            ("bass.rhythm", 8),
            ("arp.pattern", 6),
            ("arp.rate", 4),
            ("style", 3),
            ("ending", 4),
            ("pad.channel", 2),
            ("bass.channel", 2),
            ("arp.channel", 2),
        ];
        let mut counts = std::collections::BTreeMap::new();
        for k in &keys {
            *counts.entry(*k).or_insert(0usize) += 1;
        }
        for (key, n) in &counts {
            let want = groups.iter().find(|(g, _)| g == key).map_or(1, |g| g.1);
            assert_eq!(*n, want, "{key}");
        }
        for (g, _) in groups {
            assert!(counts.contains_key(g), "{g}");
        }
        assert_eq!(keys.len(), 123, "controls with a key");
        assert!(!counts.contains_key("app.seed"));
    }

    fn texts_of(learn: LearnView) -> Vec<String> {
        let ctx = egui::Context::default();
        let mut setup = Setup::default();
        run_frame_with(
            &ctx,
            input(vec![]),
            learn,
            &mut setup,
            ApplyButton::Blinking,
        )
        .2
    }

    #[test]
    fn armed_learn_prompts_on_the_screen_and_notices_replace_it() {
        let has = |texts: &[String], what: &str| texts.iter().any(|t| t.contains(what));
        let idle = texts_of(LearnView::empty());
        assert!(!has(&idle, "LEARN:"));
        assert!(has(&idle, "MIDI IN"));
        let armed = LearnView {
            armed: Some("pad.mute"),
            ..LearnView::empty()
        };
        assert!(has(
            &texts_of(armed),
            "LEARN: RUSZ POKRĘTŁEM / NACIŚNIJ KLAWISZ"
        ));
        let needs = LearnView {
            notice: Some(LearnNotice::NeedsCc),
            ..LearnView::empty()
        };
        assert!(has(&texts_of(needs), "Ten parametr wymaga CC"));
        let moved = LearnView {
            notice: Some(LearnNotice::Moved { from: "pad.mute" }),
            ..LearnView::empty()
        };
        assert_eq!(
            moved.screen_text().as_deref(),
            Some("Przeniesiono z pad.mute")
        );
        assert!(has(&texts_of(moved), "Przeniesiono z pad.mute"));
    }

    #[test]
    fn escape_cancels_an_armed_learn_only() {
        let esc = |pressed| {
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        let mut setup = Setup::default();
        let armed = LearnView {
            armed: Some("app.bpm"),
            ..LearnView::empty()
        };
        let ctx = egui::Context::default();
        let a = run_frame(&ctx, input(esc(true)), armed, &mut setup);
        assert!(a.contains(&UiAction::LearnCancel), "{a:?}");
        let ctx = egui::Context::default();
        let a = run_frame(&ctx, input(esc(true)), LearnView::empty(), &mut setup);
        assert!(!a.contains(&UiAction::LearnCancel), "{a:?}");
    }

    #[test]
    fn knob_defaults_match_the_defaults_of_the_setup() {
        let p = logic::Params::default();
        assert_eq!(DEFAULT_BARS, p.bars);
        assert_eq!(DEFAULT_BPM, p.bpm);
        assert_eq!(DEFAULT_SEED, p.seed);
    }
}
