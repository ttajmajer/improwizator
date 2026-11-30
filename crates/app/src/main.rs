mod dialogs;
mod panel;
mod panel_parts;
mod parts_ui;
mod theme;
mod widgets;

use impro_model::{accept, i18n, logic};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dialogs::PortsWindow;
use eframe::egui::{self, Id};
use impro_core::Scale;
use impro_model::accept::{AcceptMode, ApplyButton, Trigger};
use impro_model::i18n::{Msg, Notice};
use impro_model::logic::{bpm_command, seed_from_nanos, view_of, ChordLabel, Plan, View};
use impro_model::logic_parts::{build_plan, live_commands, needs_restart, Live, PartsView, Setup};
use impro_model::pending::{choice_led, Led, Pending, Playing, BLINK_PERIOD};
use midi::{
    ApplyAt, Cmd, Config, MonotonicClock, Opened, OutputKind, Outputs, PartsState, PortTarget,
    Scheduler, SpawnOptions, State, SystemPorts, ARP_ROUTE, BASS_ROUTE, MAX_BPM, MIN_BPM,
    PAD_ROUTE,
};
use panel::{DisplayInput, Layout};
use panel_parts::PartsLayout;
use theme::Palette;
use widgets::{Btn, Gfx, LedPos, Ring};

const DEFAULT_BPM: f64 = 120.0;
const DEFAULT_BARS: usize = 8;
const DEFAULT_SEED: u64 = 1;

struct App {
    scheduler: Option<Scheduler>,
    /// Everything the window sets: harmony, Pad and Bass.
    setup: Setup,
    mode: AcceptMode,
    /// The progression the engine plays now (shown on the pads).
    plan: Option<Plan>,
    /// Progression queued in the engine, not sounding yet.
    queued: Option<Plan>,
    /// Setups of the playing and of the queued progression.
    playing: Playing,
    /// Setup last sent to the engine (started, replaced or queued).
    played: Option<Setup>,
    /// Mute, route, velocity and gate as the engine has them.
    live: Option<Live>,
    /// Progression of the current settings, shown on the pads while stopped.
    preview: Option<(Setup, Vec<ChordLabel>)>,
    state: Option<State>,
    parts: PartsState,
    /// Commands the engine had refused when we last looked.
    seen_rejected: u64,
    message: Option<Notice>,
    layout: Layout,
    parts_layout: PartsLayout,
    ports: PortsWindow,
    /// The port each output of the running scheduler uses.
    in_use: Vec<PortTarget>,
    /// Outputs whose chosen system port was missing at the last START.
    fallbacks: Vec<OutputKind>,
    about_open: bool,
}

impl App {
    fn new() -> Self {
        let ports = PortsWindow::new();
        let (scheduler, in_use, message) = match spawn_scheduler(&ports.wanted) {
            Ok((s, opened)) => (Some(s), opened.targets, None),
            Err(e) => (None, ports.wanted.clone(), Some(Notice::NoOutput(e))),
        };
        Self {
            scheduler,
            setup: Setup::default(),
            mode: AcceptMode::default(),
            plan: None,
            queued: None,
            playing: Playing::default(),
            played: None,
            live: None,
            preview: None,
            state: None,
            parts: PartsState::default(),
            seen_rejected: 0,
            message,
            layout: Layout::new(),
            parts_layout: PartsLayout::new(),
            ports,
            in_use,
            fallbacks: Vec::new(),
            about_open: false,
        }
    }

    /// Before START: when the chosen ports differ from those in use, takes the outputs back
    /// from the stopped realtime thread, reopens only the outputs that changed (the others keep
    /// their ports and connections) and starts a new thread with them. A chosen system port
    /// that is missing falls back to the virtual port; the returned notice says so.
    fn apply_ports(&mut self) -> Option<Notice> {
        if self.ports.wanted == self.in_use {
            return None;
        }
        let scheduler = self.scheduler.take()?;
        let reopened = match scheduler.into_outputs() {
            Some(mut outputs) => outputs
                .retarget(&mut SystemPorts, &self.in_use, &self.ports.wanted)
                .map(|opened| (outputs, opened)),
            None => Outputs::open_targets(&mut SystemPorts, &self.ports.wanted),
        };
        let (scheduler, opened) = match reopened
            .map_err(|e| e.to_string())
            .and_then(|(outputs, opened)| Ok((start_thread(outputs)?, opened)))
        {
            Ok(ok) => ok,
            Err(e) => return Some(Notice::NoOutput(e)),
        };
        self.scheduler = Some(scheduler);
        self.state = None;
        self.parts = PartsState::default();
        self.seen_rejected = 0;
        self.in_use = opened.targets;
        self.fallbacks = opened.fallbacks;
        (!self.fallbacks.is_empty())
            .then(|| Notice::PortFallback(dialogs::kinds_text(&self.fallbacks)))
    }

    fn send(&mut self, cmd: Cmd) {
        if let Some(s) = &self.scheduler {
            if s.send(cmd).is_err() {
                self.message = Some(Notice::EngineStopped);
            }
        }
    }

    fn start(&mut self) {
        let port_notice = self.apply_ports();
        if self.scheduler.is_none() {
            self.message = port_notice;
            return;
        }
        match build_plan(&self.setup) {
            Ok(plan) => {
                for cmd in plan.commands.clone() {
                    self.send(cmd);
                }
                self.plan = Some(plan);
                self.queued = None;
                self.playing.started(&self.setup);
                self.played = Some(self.setup.clone());
                self.live = Some(self.setup.live());
                self.message = port_notice;
            }
            Err(e) => self.message = Some(Notice::Plan(e)),
        }
    }

    /// Header links and the windows they open.
    fn dialogs(&mut self, ui: &mut egui::Ui, g: &Gfx, header: panel::R, playing: bool) {
        let links = [
            (Msg::About.t(), Msg::TipAbout.t()),
            (Msg::MidiPorts.t(), Msg::TipMidiPorts.t()),
        ];
        match g.header_links(ui, header, &links) {
            Some(0) => self.about_open = !self.about_open,
            Some(_) => self.ports.toggle(),
            None => {}
        }
        let ctx = ui.ctx().clone();
        if self.ports.open {
            self.ports.show(&ctx, playing, &self.fallbacks);
        }
        if self.about_open {
            dialogs::about(&ctx, &mut self.about_open);
        }
    }

    /// Mute, route, velocity and gate act at once: sends what changed since the engine last got them.
    fn sync_live(&mut self, playing: bool) {
        let Some(old) = self.live.filter(|_| playing) else {
            return;
        };
        let now = self.setup.live();
        for cmd in live_commands(&old, &now) {
            self.send(cmd);
        }
        self.live = Some(now);
    }

    /// Sends the current setup (both parts at once) as a replacement of the running progression.
    fn replace(&mut self, at: ApplyAt) {
        match build_plan(&self.setup) {
            Ok(plan) => {
                if let Some(cmd) = plan.replace_command(at) {
                    self.send(cmd);
                }
                match at {
                    ApplyAt::Immediate => {
                        self.plan = Some(plan);
                        self.queued = None;
                    }
                    ApplyAt::NextBar | ApplyAt::NextSequence => {
                        self.queued = Some(plan);
                    }
                }
                self.playing.replaced(&self.setup, at);
                self.played = Some(self.setup.clone());
                self.live = Some(self.setup.live());
                self.message = None;
            }
            Err(e) => self.message = Some(Notice::Plan(e)),
        }
    }

    fn changed_since_sent(&self, playing: bool) -> bool {
        playing
            && self
                .played
                .as_ref()
                .is_some_and(|p| needs_restart(p, &self.setup))
    }

    fn react(&mut self, trigger: Trigger, playing: bool) {
        let dirty = self.changed_since_sent(playing);
        if let Some(at) = accept::react(self.mode, trigger, playing, dirty) {
            self.replace(at);
        }
    }

    /// A queued replacement becomes the displayed progression once the engine starts it.
    fn track_queue(&mut self, state: &State) {
        let applied = self.playing.observe(state);
        if !self.playing.is_queued() {
            let queued = self.queued.take();
            if applied {
                self.plan = queued;
            }
        }
    }

    fn drain_states(&mut self, ctx: &egui::Context) {
        loop {
            let Some(s) = &self.scheduler else { return };
            match s.states().try_recv() {
                Ok(state) => {
                    self.track_queue(&state);
                    self.state = Some(state);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.message = Some(Notice::EngineStopped);
                    break;
                }
            }
        }
        self.drain_parts();
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    /// Keeps the newest part information and reports commands the engine refused.
    fn drain_parts(&mut self) {
        let Some(s) = &self.scheduler else { return };
        while let Ok(parts) = s.part_states().try_recv() {
            self.parts = parts;
        }
        if self.parts.rejected > self.seen_rejected {
            self.seen_rejected = self.parts.rejected;
            self.message = Some(Notice::Rejected);
        }
    }

    fn refresh_preview(&mut self) {
        let stale = self
            .preview
            .as_ref()
            .is_none_or(|(p, _)| needs_restart(p, &self.setup));
        if stale {
            let labels = build_plan(&self.setup).map_or_else(|_| Vec::new(), |p| p.labels);
            self.preview = Some((self.setup.clone(), labels));
        }
    }

    fn set_bpm(&mut self, bpm: f64) {
        self.setup.params.bpm = bpm.clamp(MIN_BPM, MAX_BPM);
        self.send(bpm_command(&self.setup.params));
    }

    /// Lamp level of a waiting control: blinks between lit and dim (like APPLY).
    fn level(g: &Gfx, led: Led) -> f32 {
        match led {
            Led::Off => 0.0,
            Led::On => 1.0,
            Led::Blink if panel::blink(g.time, BLINK_PERIOD) => 1.0,
            Led::Blink => 0.15,
        }
    }

    fn knobs(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let active = self.playing.active().cloned().unwrap_or_default();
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
        if out.reset {
            self.set_bpm(DEFAULT_BPM);
        } else if out.steps != 0 {
            self.set_bpm((bpm + f64::from(out.steps)).round());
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
        let l = self.layout.clone();
        let active = self.playing.active().cloned();
        g.caption(l.scales_caption, Msg::Scale.t());
        for (i, scale) in Scale::ALL.into_iter().enumerate() {
            let led = choice_led(
                &scale,
                &self.setup.params.scale,
                active.as_ref().map(|a| &a.params.scale),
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
                active.as_ref().map(|a| &a.params.chord_bars),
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
                active.as_ref().map(|a| &a.params.root),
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

    fn accept_switch(&mut self, ui: &mut egui::Ui, g: &Gfx, playing: bool) {
        let l = self.layout.clone();
        g.caption(l.accept_caption, Msg::AcceptChanges.t());
        for (i, mode) in AcceptMode::ALL.into_iter().enumerate() {
            let b = Btn {
                label: mode.label(),
                label_size: 8.5,
                led: f32::from(u8::from(self.mode == mode)),
                led_color: g.pal.amber,
                led_pos: LedPos::Top,
                enabled: true,
            };
            let resp = g
                .button(ui, Id::unique(("accept", i)), l.accept[i], &b)
                .on_hover_text(mode.hint());
            if resp.clicked() && self.mode != mode {
                self.mode = mode;
                self.react(Trigger::ModeSelected, playing);
            }
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui, g: &Gfx, view: &View, apply: ApplyButton) {
        let l = self.layout.clone();
        let online = self.scheduler.is_some();
        let b = Btn {
            label: if view.playing { "STOP" } else { "START" },
            label_size: 26.0,
            led: f32::from(u8::from(view.playing)),
            led_color: g.pal.green,
            led_pos: LedPos::Top,
            enabled: online,
        };
        if g.button(ui, Id::unique("start"), l.start, &b).clicked() {
            if view.playing {
                self.send(Cmd::Stop);
            } else {
                self.start();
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
            self.react(Trigger::ApplyClicked, view.playing);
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
            self.setup.params.seed = seed_from_nanos(now_nanos());
        }
        let b = Btn {
            label: "PANIC",
            label_size: 13.0,
            led: 0.35,
            led_color: g.pal.red,
            led_pos: LedPos::Top,
            enabled: online,
        };
        if g.button(ui, Id::unique("panic"), l.panic, &b).clicked() {
            self.send(Cmd::Panic);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_states(&ctx);
        self.refresh_preview();
        let plan_len = self.plan.as_ref().map_or(0, |p| p.labels.len());
        let view = self.state.as_ref().map_or_else(
            || View {
                playing: false,
                current: None,
                status: Msg::Stopped.t().into(),
                parts: PartsView::default(),
            },
            |s| view_of(s, &self.parts, plan_len),
        );
        let dirty = self.changed_since_sent(view.playing);
        let apply = accept::apply_button(self.mode, view.playing, dirty);
        let pend = Pending::of(self.mode, view.playing, dirty, &self.playing, &self.setup);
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

        let l = self.layout.clone();
        g.chassis(window);
        for plate in l.plates {
            g.plate(plate);
        }
        g.header(l.header, self.scheduler.is_some());
        if let Some(lang) = g.lang_switch(ui, l.header, i18n::lang()) {
            i18n::set_lang(lang);
        }
        self.dialogs(ui, &g, l.header, view.playing);
        g.section_marks(
            self.parts_layout.harmony_caption,
            self.parts_layout.divider_y,
        );

        let playing_plan = view.playing.then_some(self.plan.as_ref()).flatten();
        let labels: &[ChordLabel] = match (playing_plan, &self.preview) {
            (Some(p), _) => &p.labels,
            (None, Some((_, labels))) => labels,
            (None, None) => &[],
        };
        g.caption(l.pads_caption, Msg::Progression.t());
        for (i, cell) in l.pads(labels.len()).into_iter().enumerate() {
            g.pad(
                cell,
                &labels[i].numeral,
                &labels[i].name,
                view.current == Some(i),
            );
        }

        let current = view.current.and_then(|i| labels.get(i));
        let message_text = self.message.as_ref().map(Notice::text);
        let text = panel::display_text(&DisplayInput {
            setup: &self.setup,
            parts: &view.parts,
            playing: view.playing,
            bar: self.state.as_ref().map_or(0, |s| s.bar),
            current,
            chord_index: view.current.unwrap_or(0),
            progression_len: labels.len(),
            mode: self.mode,
            queued: self.queued.is_some(),
            waiting_for_apply: apply == ApplyButton::Blinking,
            message: message_text.as_deref(),
        });
        g.screen(
            l.display_bezel,
            l.display,
            &text,
            view.playing,
            self.message.is_some(),
        );

        self.knobs(ui, &g, &pend);
        self.selectors(ui, &g, &pend);
        self.accept_switch(ui, &g, view.playing);
        self.transport(ui, &g, &view, apply);
        self.pad_plate(ui, &g, &pend);
        self.bass_plate(ui, &g, &pend);
        self.arp_plate(ui, &g, &pend);
        self.generator_plate(ui, &g, &pend);
        self.sync_live(view.playing);
        self.react(Trigger::Edited, view.playing);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(s) = self.scheduler.take() {
            s.shutdown();
        }
    }
}

fn spawn_scheduler(targets: &[PortTarget]) -> Result<(Scheduler, Opened), String> {
    let (outputs, opened) =
        Outputs::open_targets(&mut SystemPorts, targets).map_err(|e| e.to_string())?;
    Ok((start_thread(outputs)?, opened))
}

fn start_thread(outputs: Outputs) -> Result<Scheduler, String> {
    Scheduler::spawn_multi(
        outputs,
        MonotonicClock::new(),
        Config::default(),
        SpawnOptions::default(),
        &[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE],
    )
    .map_err(|e| e.to_string())
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// `IMPRO_THEME=light|dark` forces a variant; otherwise the system theme is used.
fn theme_override() -> egui::ThemePreference {
    match std::env::var("IMPRO_THEME").as_deref() {
        Ok("light") => egui::ThemePreference::Light,
        Ok("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([panel::BASE_W, panel::BASE_H])
            .with_min_inner_size(panel::MIN_WINDOW)
            .with_title("Improwizator"),
        ..Default::default()
    };
    i18n::set_lang(i18n::detect_from_env());
    eframe::run_native(
        "Improwizator",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_theme(theme_override());
            Ok(Box::new(App::new()))
        }),
    )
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
