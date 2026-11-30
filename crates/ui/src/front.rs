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
}

/// The front panel with the state that lives only in the UI (layout, About window).
pub struct Panel {
    layout: Layout,
    parts_layout: PartsLayout,
    about_open: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    pub fn new() -> Self {
        Self {
            layout: Layout::new(),
            parts_layout: PartsLayout::new(),
            about_open: false,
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
        };

        let mut actions = Vec::new();
        let l = &self.layout;
        g.chassis(window);
        for plate in l.plates {
            g.plate(plate);
        }
        g.header(l.header, view.online);
        if let Some(lang) = g.lang_switch(ui, l.header, i18n::lang()) {
            actions.push(UiAction::SetLang(lang));
        }
        let mut links = vec![(Msg::About.t(), Msg::TipAbout.t())];
        if host.show_midi_ports {
            links.push((Msg::MidiPorts.t(), Msg::TipMidiPorts.t()));
        }
        match g.header_links(ui, l.header, &links) {
            Some(0) => self.about_open = !self.about_open,
            Some(_) => actions.push(UiAction::ToggleMidiPorts),
            None => {}
        }
        if self.about_open {
            about::about(&ctx, &mut self.about_open);
        }
        g.section_marks(
            self.parts_layout.harmony_caption,
            self.parts_layout.divider_y,
        );

        let labels = view.labels;
        g.caption(l.pads_caption, Msg::Progression.t());
        for (i, cell) in l.pads(labels.len()).into_iter().enumerate() {
            g.pad(
                cell,
                &labels[i].numeral,
                &labels[i].name,
                view.view.current == Some(i),
            );
        }

        let current = view.view.current.and_then(|i| labels.get(i));
        let message_text = view.message.map(Notice::text);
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
        });
        g.screen(
            l.display_bezel,
            l.display,
            &text,
            view.view.playing,
            view.message.is_some(),
        );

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
        d.actions
    }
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
        let out = g.knob(
            ui,
            Id::unique("knob_tempo"),
            tempo,
            &Ring::Range(panel::norm(bpm, MIN_BPM, MAX_BPM)),
            2.5,
            Msg::TipTempo.t(),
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
        let out = g.knob(
            ui,
            Id::unique("knob_bars"),
            bars,
            &Ring::Range(panel::norm(shown as f64, 1.0, logic::MAX_BARS as f64)),
            14.0,
            Msg::TipBars.t(),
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
            if g.button(ui, Id::unique(("scale", i)), l.scales[i], &b)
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
            if g.button(ui, Id::unique(("chord_bars", i)), l.chord_bars[i], &b)
                .clicked()
            {
                self.setup.params.chord_bars = bars;
            }
        }
        g.caption(l.keys_caption, Msg::Key.t());
        for (i, name) in logic::ROOT_NAMES.iter().enumerate() {
            let led = choice_led(
                &(i as u8),
                &self.setup.params.root,
                active.map(|a| &a.params.root),
                pend.key,
            );
            let b = Btn {
                label: name,
                label_size: 14.0,
                led: Self::level(g, led),
                led_color: g.pal.amber,
                led_pos: LedPos::Top,
                enabled: true,
            };
            if g.button(ui, Id::unique(("key", i)), l.keys[i], &b)
                .clicked()
            {
                self.setup.params.root = i as u8;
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
                .button(ui, Id::unique(("accept", i)), l.accept[i], &b)
                .on_hover_text(mode.hint());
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
            if g.button(ui, Id::unique("start"), l.start, &b).clicked() {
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
        if g.button(ui, Id::unique("apply"), l.apply, &b).clicked() {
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
        if g.button(ui, Id::unique("random"), l.random, &b).clicked() {
            self.actions.push(UiAction::RandomizeSeed);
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
            if g.button(ui, Id::unique("panic"), l.panic, &b).clicked() {
                self.actions.push(UiAction::Panic);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knob_defaults_match_the_defaults_of_the_setup() {
        let p = logic::Params::default();
        assert_eq!(DEFAULT_BARS, p.bars);
        assert_eq!(DEFAULT_BPM, p.bpm);
        assert_eq!(DEFAULT_SEED, p.seed);
    }
}
