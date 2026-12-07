mod bridge;
mod config;
mod dialogs;
mod midi_learn;

use impro_model::{accept, i18n};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dialogs::{InputState, MidiInWindow, PortsWindow};
use eframe::egui;
use impro_model::accept::{AcceptMode, Trigger};
use impro_model::i18n::{Msg, Notice};
use impro_model::logic::{
    bpm_command, bridge_view, jump_command, next_chord_command, seed_from_nanos, view_of,
    ChordLabel, Plan, View,
};
use impro_model::logic_parts::{
    build_plan, build_replace, live_commands, needs_restart, Live, PartsView, PlanError, Setup,
};
use impro_model::pending::{Pending, Playing};
use impro_ui::{panel, Panel, PanelHost, PanelView, UiAction};
use midi::{
    ApplyAt, Cmd, Config, MonotonicClock, Opened, OutputKind, Outputs, PartsState, PortTarget,
    Scheduler, SpawnOptions, State, SystemInputs, SystemPorts, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE,
};
use midi_learn::{InputChange, MidiLearn};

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
    panel: Panel,
    ports: PortsWindow,
    midi_in: MidiInWindow,
    /// The port each output of the running scheduler uses.
    in_use: Vec<PortTarget>,
    /// Outputs whose chosen system port was missing at the last START.
    fallbacks: Vec<OutputKind>,
    /// The MIDI input, the learned mappings and what the panel shows about them.
    learn: MidiLearn<SystemInputs>,
    /// `IMPRO_DEBUG_MIDI` is set: every effect from the MIDI input goes to stderr.
    debug_midi: bool,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let ports = PortsWindow::new();
        let (scheduler, in_use, message) = match spawn_scheduler(&ports.wanted) {
            Ok((s, opened)) => (Some(s), opened.targets, None),
            Err(e) => (None, ports.wanted.clone(), Some(Notice::NoOutput(e))),
        };
        let repaint = ctx.clone();
        let mut learn = MidiLearn::new(
            SystemInputs,
            config::config_path(|k| std::env::var(k).ok()),
            Some(Arc::new(move || repaint.request_repaint())),
        );
        let message = message.or_else(|| learn.take_notice());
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
            panel: Panel::new(),
            ports,
            midi_in: MidiInWindow::new(),
            in_use,
            fallbacks: Vec::new(),
            learn,
            debug_midi: std::env::var_os("IMPRO_DEBUG_MIDI").is_some(),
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
        let active = self.playing.active().unwrap_or(&self.setup);
        match build_replace(active, &self.setup) {
            Ok(plan) => {
                let plan_bridge = plan.bridge.clone();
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
                self.playing
                    .replaced_with(&self.setup, at, plan_bridge.as_ref());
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

    fn clear_route_message(&mut self) {
        if matches!(self.message, Some(Notice::Plan(PlanError::Route(_)))) {
            self.message = None;
        }
    }

    /// Carries out what the user did on the panel, in order.
    fn act(&mut self, action: UiAction, playing: bool) {
        match action {
            UiAction::Start => self.start(),
            UiAction::Stop => self.send(Cmd::Stop),
            UiAction::Panic => self.send(Cmd::Panic),
            UiAction::Apply => self.react(Trigger::ApplyClicked, playing),
            UiAction::ToggleManual => self.setup.params.toggle_manual(),
            UiAction::NextChord => {
                let manual = self.setup.params.manual;
                if let Some(cmd) = next_chord_command(manual, playing) {
                    self.send(cmd);
                }
            }
            UiAction::JumpTo(k) => {
                let manual = self.setup.params.manual;
                let len = self.plan.as_ref().map_or(0, |p| p.labels.len());
                if let Some(cmd) = jump_command(manual, playing, k, len) {
                    self.send(cmd);
                }
            }
            UiAction::RandomizeSeed => self.setup.params.seed = seed_from_nanos(now_nanos()),
            UiAction::TempoChanged => self.send(bpm_command(&self.setup.params)),
            UiAction::AcceptModeChanged => self.react(Trigger::ModeSelected, playing),
            UiAction::RouteStepped(Ok(())) => self.clear_route_message(),
            UiAction::RouteStepped(Err(e)) => {
                self.message = Some(Notice::Plan(PlanError::Route(e)));
            }
            UiAction::SetLang(lang) => i18n::set_lang(lang),
            UiAction::ToggleMidiPorts => self.ports.toggle(),
            UiAction::LearnArm(key) => self.learn.arm(key),
            UiAction::LearnCancel => self.learn.cancel(),
            UiAction::LearnClear(key) => self.learn.clear(key),
        }
        if let Some(notice) = self.learn.take_notice() {
            self.message = Some(notice);
        }
    }

    fn refresh_inputs(&mut self) {
        let ports = self.learn.list_inputs();
        self.midi_in.set_ports(ports);
    }

    fn toggle_midi_in(&mut self) {
        self.midi_in.open = !self.midi_in.open;
        if self.midi_in.open {
            self.refresh_inputs();
        }
    }

    fn show_midi_in(&mut self, ctx: &egui::Context) {
        let state = InputState {
            wanted: self.learn.wanted_port(),
            omni: self.learn.config().omni,
            mappings: self.learn.config().map.len(),
        };
        for change in self.midi_in.show(ctx, state) {
            if change == InputChange::Refresh {
                self.refresh_inputs();
            }
            self.learn.apply_change(change);
        }
        if let Some(notice) = self.learn.take_notice() {
            self.message = Some(notice);
        }
    }

    /// Carries out what the MIDI input brought since the last frame, the way a click would.
    fn apply_midi(&mut self, now: Instant, playing: bool) {
        for effect in self.learn.poll(now) {
            let action = bridge::apply_effect(effect, &mut self.setup, &mut self.mode, playing);
            if self.debug_midi {
                eprintln!(
                    "midi learn: {effect:?} -> {action:?}; pad.velocity={} bpm={}",
                    self.setup.pad.velocity, self.setup.params.bpm
                );
            }
            if let Some(action) = action {
                self.act(action, playing);
            }
        }
        if let Some(notice) = self.learn.take_notice() {
            self.message = Some(notice);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_states(&ctx);
        let plan_len = self.plan.as_ref().map_or(0, |p| p.labels.len());
        let view = self.state.as_ref().map_or_else(
            || View {
                playing: false,
                current: None,
                status: Msg::Stopped.t().into(),
                manual: false,
                queued_chord: None,
                parts: PartsView::default(),
                bridge: None,
            },
            |s| View {
                bridge: bridge_view(s, &self.playing),
                ..view_of(s, &self.parts, plan_len)
            },
        );
        let now = Instant::now();
        self.apply_midi(now, view.playing);
        self.refresh_preview();
        let dirty = self.changed_since_sent(view.playing);
        let apply = accept::apply_button(self.mode, view.playing, dirty);
        let pend = Pending::of(self.mode, view.playing, dirty, &self.playing, &self.setup);

        let playing_plan = view.playing.then_some(self.plan.as_ref()).flatten();
        let labels: &[ChordLabel] = match (playing_plan, &self.preview) {
            (Some(p), _) => &p.labels,
            (None, Some((_, labels))) => labels,
            (None, None) => &[],
        };
        let frame = self.learn.frame(now);
        let pairs = frame.pairs();
        let panel_view = PanelView {
            view: &view,
            active: self.playing.active(),
            pending: &pend,
            apply,
            labels,
            bar: self.state.as_ref().map_or(0, |s| s.bar),
            queued: self.queued.is_some(),
            message: self.message.as_ref(),
            online: self.scheduler.is_some(),
            learn: frame.view(&pairs),
        };
        let actions = self.panel.show(
            ui,
            &PanelHost::APP,
            &panel_view,
            &mut self.setup,
            &mut self.mode,
        );
        for action in actions {
            self.act(action, view.playing);
        }
        if self.panel.midi_in_clicked() {
            self.toggle_midi_in();
        }
        if self.ports.open {
            self.ports.show(&ctx, view.playing, &self.fallbacks);
        }
        if self.midi_in.open {
            self.show_midi_in(&ctx);
        }
        self.sync_live(view.playing);
        self.react(Trigger::Edited, view.playing);
        if let Some(wake) = self.learn.next_wake(Instant::now()) {
            ctx.request_repaint_after(wake);
        }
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
            impro_ui::setup_context(&cc.egui_ctx, impro_ui::theme_from_env());
            Ok(Box::new(App::new(&cc.egui_ctx)))
        }),
    )
}
