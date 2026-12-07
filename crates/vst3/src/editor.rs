//! The plugin editor: the front panel of the desktop app (`impro-ui`) in the host's plugin
//! window, drawn with egui through `nice-plug-egui`.
//!
//! # State
//!
//! The editor keeps a mirror of the settings ([`PluginState`]) that it rebuilds from the host
//! parameters every frame, so automation and the host's generic panel show up at once. The panel
//! edits the mirror in place; after drawing, [`param_changes`] compares it with the state before
//! the frame and every changed parameter goes to the host as an automation gesture. While the
//! pointer is held down the gestures stay open (one gesture per drag) and the mirror is not
//! rebuilt. Values sent to the host are kept over the host values until the host reports them
//! back, because hosts that process audio deliver GUI edits with their next block.
//!
//! The seed is not a host parameter: a seed set on the panel goes to the plugin directly
//! ([`ImproParams::request_seed`]). APPLY and RANDOM SEED pulse their trigger parameters.
//!
//! # Feedback
//!
//! Playing, the current bar and chord, a queued replacement, changes waiting for APPLY, the
//! time-signature warning and the host tempo come from the core's [`Monitor`], which reads
//! atomics the audio thread and the builder write; the audio thread never waits for the editor.
//!
//! # MIDI learn
//!
//! The panel's learn actions go to [`EditorLearn`], which arms the audio thread's capture
//! ([`LearnHub::shared`]), takes the captured source on the next frames and, if the armed target
//! accepts it, saves the mapping in the hub (the audio thread's table follows at once). The
//! plugin keeps no host-visible trace of a mapping change: the host is not told that the project
//! changed.
//!
//! # Language
//!
//! The panel language is a setting of the plugin instance saved with the project. It is set
//! for the editor's GUI thread at the start of every frame.

use crate::params::{ImproParams, LearnHub};
use impro_engine::ApplyAt;
use impro_model::accept::{self, AcceptMode};
use impro_model::i18n::{self, Lang, Notice};
use impro_model::logic::{bridge_view_of, BridgeView, ChordLabel, View};
use impro_model::logic_parts::{build_plan, needs_restart, PartsView, PlanError, Setup};
use impro_model::pending::{Pending, Playing};
use impro_plugin::learn::{
    Action, AppParam, Learned, Learner, Mapping, MidiMsg, Source, SourceKind, Target,
};
use impro_plugin::{
    Bridges, Feedback, Monitor, PluginState, PARAMS, TRIGGER_APPLY, TRIGGER_CHORD_1,
    TRIGGER_NEXT_CHORD, TRIGGER_RANDOMIZE_SEED,
};
use impro_ui::{panel, LearnNotice, LearnView, Panel, PanelHost, PanelView, UiAction};
use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::ParamPtr;

use nice_plug_egui::NiceEguiApp;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a trigger stays on: longer than the builder's poll interval and a host block.
pub const PULSE_SECONDS: f64 = 0.1;

/// How long a value sent to the host is shown before the host value is trusted again, when the
/// host does not report it back.
pub const ECHO_TIMEOUT_SECONDS: f64 = 0.5;

/// How long the settings must stay unchanged, with nothing queued or waiting, before they count
/// as the ones that play (the builder and the processor need a moment to take a change).
pub const SETTLE_SECONDS: f64 = 0.15;

/// Repaint interval for the live status.
const REFRESH: Duration = Duration::from_millis(50);

/// The changed parameters between two states as (parameter id, normalized value), in table
/// order. Triggers never differ between states, so they never show up.
pub fn param_changes(old: &PluginState, new: &PluginState) -> Vec<(u32, f64)> {
    changed_indices(old, new)
        .map(|(i, plain)| (PARAMS[i].id, PARAMS[i].normalize(plain)))
        .collect()
}

/// (index in [`PARAMS`], new plain value) of each changed parameter.
fn changed_indices<'a>(
    old: &'a PluginState,
    new: &'a PluginState,
) -> impl Iterator<Item = (usize, f64)> + 'a {
    PARAMS.iter().enumerate().filter_map(|(i, spec)| {
        let (a, b) = (
            crate::params::snapped(spec, spec.get(old)),
            crate::params::snapped(spec, spec.get(new)),
        );
        (a != b).then_some((i, b))
    })
}

/// What the editor does for a panel action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCommand {
    /// Switch the trigger parameter with this id on for [`PULSE_SECONDS`].
    Pulse(u32),
    SetLang(Lang),
}

/// The editor's answer to a panel action; `None` for actions a plugin has no use for (the
/// transport follows the host, MIDI ports belong to the host) or that only report an edit the
/// parameter comparison already covers.
pub fn command_of(action: UiAction) -> Option<EditorCommand> {
    match action {
        UiAction::Apply => Some(EditorCommand::Pulse(TRIGGER_APPLY)),
        UiAction::RandomizeSeed => Some(EditorCommand::Pulse(TRIGGER_RANDOMIZE_SEED)),
        UiAction::NextChord => Some(EditorCommand::Pulse(TRIGGER_NEXT_CHORD)),
        UiAction::JumpTo(k) => {
            let id = TRIGGER_CHORD_1 + u32::try_from(k).ok().filter(|k| *k < 8)?;
            Some(EditorCommand::Pulse(id))
        }
        UiAction::SetLang(lang) => Some(EditorCommand::SetLang(lang)),
        UiAction::ToggleManual
        | UiAction::Start
        | UiAction::Stop
        | UiAction::Panic
        | UiAction::ToggleMidiPorts
        | UiAction::TempoChanged
        | UiAction::AcceptModeChanged
        | UiAction::RouteStepped(_)
        | UiAction::LearnArm(_)
        | UiAction::LearnCancel
        | UiAction::LearnClear(_) => None,
    }
}

/// The host side of parameter edits, by index in [`PARAMS`].
pub trait ParamHost {
    fn begin(&mut self, index: usize);
    fn set(&mut self, index: usize, normalized: f64);
    fn end(&mut self, index: usize);
}

/// Open gestures, values waiting for the host's echo and running trigger pulses.
#[derive(Debug, Default)]
pub struct Edits {
    /// Parameters with an open gesture (the pointer is down).
    open: Vec<usize>,
    /// (index, plain value, time sent) not reported back by the host yet.
    sent: Vec<(usize, f64, f64)>,
    /// (index, time to switch off) of the triggers that are on.
    pulses: Vec<(usize, f64)>,
}

impl Edits {
    /// Sends `changes` (index, plain value) to the host. With the pointer down a gesture opens
    /// for each parameter and stays open; otherwise each change is a gesture of its own.
    pub fn send(
        &mut self,
        changes: &[(usize, f64)],
        pointer_down: bool,
        now: f64,
        host: &mut impl ParamHost,
    ) {
        for &(index, plain) in changes {
            let open = self.open.contains(&index);
            if !open {
                host.begin(index);
            }
            host.set(index, PARAMS[index].normalize(plain));
            if pointer_down {
                if !open {
                    self.open.push(index);
                }
            } else if !open {
                host.end(index);
            }
            self.sent.retain(|s| s.0 != index);
            self.sent.push((index, plain, now));
        }
        if !pointer_down {
            for index in self.open.drain(..) {
                host.end(index);
            }
        }
    }

    /// Switches the trigger at `index` on; [`Edits::tick`] switches it off again.
    pub fn pulse(&mut self, index: usize, now: f64, host: &mut impl ParamHost) {
        host.begin(index);
        host.set(index, 1.0);
        host.end(index);
        self.pulses.retain(|p| p.0 != index);
        self.pulses.push((index, now + PULSE_SECONDS));
    }

    /// Switches off the triggers whose pulse is over.
    pub fn tick(&mut self, now: f64, host: &mut impl ParamHost) {
        self.pulses.retain(|&(index, off_at)| {
            if now < off_at {
                return true;
            }
            host.begin(index);
            host.set(index, 0.0);
            host.end(index);
            false
        });
    }

    /// Closes the open gestures (the editor closes).
    pub fn close(&mut self, host: &mut impl ParamHost) {
        for index in self.open.drain(..) {
            host.end(index);
        }
        self.tick(f64::INFINITY, host);
    }

    /// A gesture is open: the mirror is kept as the user edits it.
    pub fn busy(&self) -> bool {
        !self.open.is_empty()
    }

    /// Something still runs that needs further frames (a pulse to switch off, an echo to wait for).
    pub fn pending(&self) -> bool {
        !self.pulses.is_empty() || !self.sent.is_empty()
    }

    /// Puts the values sent to the host over `state` until `host_value` (plain, by index)
    /// reports them or they time out.
    pub fn overlay(
        &mut self,
        state: &mut PluginState,
        host_value: impl Fn(usize) -> f64,
        now: f64,
    ) {
        self.sent.retain(|&(index, plain, at)| {
            let spec = &PARAMS[index];
            let echoed = crate::params::snapped(spec, host_value(index)) == plain;
            let keep = !echoed && now - at < ECHO_TIMEOUT_SECONDS;
            if keep {
                spec.set(state, plain);
            }
            keep
        });
    }
}

/// Parameter edits through the host's GUI context.
struct HostEdits<'a> {
    gui: &'a GuiContext,
    params: &'a ImproParams,
}

impl HostEdits<'_> {
    fn ptr(&self, index: usize) -> ParamPtr {
        self.params.ptr(index)
    }
}

impl ParamHost for HostEdits<'_> {
    fn begin(&mut self, index: usize) {
        // SAFETY: the pointer comes from the plugin's own parameter object, which the wrapper
        // knows and keeps alive as long as the editor.
        unsafe { self.gui.raw_begin_set_parameter(self.ptr(index)) }
    }

    fn set(&mut self, index: usize, normalized: f64) {
        // SAFETY: as in `begin`.
        unsafe {
            self.gui
                .raw_set_parameter_normalized(self.ptr(index), normalized as f32)
        }
    }

    fn end(&mut self, index: usize) {
        // SAFETY: as in `begin`.
        unsafe { self.gui.raw_end_set_parameter(self.ptr(index)) }
    }
}

/// Labels of a setup's progression, rebuilt only when the progression changes.
#[derive(Default)]
struct Labels {
    of: Option<(Setup, Result<Vec<ChordLabel>, PlanError>)>,
}

impl Labels {
    fn get(&mut self, setup: &Setup) -> &Result<Vec<ChordLabel>, PlanError> {
        let stale = self
            .of
            .as_ref()
            .is_none_or(|(s, _)| needs_restart(s, setup));
        if stale {
            let labels = build_plan(setup).map(|p| p.labels);
            self.of = Some((setup.clone(), labels));
        }
        &self.of.as_ref().expect("filled above").1
    }
}

/// How long a learn notice stays on the screen.
pub const LEARN_NOTICE_SECONDS: f64 = 2.0;

/// The plugin parameter behind the panel's TEMPO knob (`app.bpm` in the application).
const TEMPO_KEY: &str = "tempo_fallback";

/// The learn target of a panel control key. `None` for keys that have no target in a plugin: the
/// `action.*` controls (the transport follows the host) and unknown keys.
pub fn target_of_key(key: &str) -> Option<Target> {
    match key {
        "app.bpm" => Target::param(TEMPO_KEY),
        k if k.starts_with("action.") => None,
        k => Target::param(k),
    }
}

/// The panel control key of a mapped target, the inverse of [`target_of_key`].
fn key_of_target(target: Target) -> &'static str {
    match target {
        Target::Param(TEMPO_KEY) | Target::App(AppParam::Bpm) => "app.bpm",
        Target::Param(key) => key,
        Target::Action(Action::StartStop) => "action.start_stop",
        Target::Action(Action::Panic) => "action.panic",
    }
}

/// A source as the panel shows it: `CC 74 · ch 1`.
pub fn describe_source(source: Source) -> String {
    let kind = match source.kind {
        SourceKind::Cc => "CC",
        SourceKind::Note => "Note",
    };
    format!("{kind} {} · ch {}", source.number, source.channel + 1)
}

/// What the learn line of the screen reports besides the prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearnNote {
    NeedsCc,
    /// The source was mapped to the control with this key before.
    Moved(&'static str),
}

/// The editor's MIDI learn state: what the panel armed, the mappings it shows and the notice.
#[derive(Debug, Default)]
pub struct EditorLearn {
    learner: Learner,
    /// Panel key of the armed control.
    armed_key: Option<&'static str>,
    /// (panel key, source description) of the mapped controls.
    mapped: Vec<(&'static str, String)>,
    /// The notice and the time it goes off.
    note: Option<(LearnNote, f64)>,
}

impl EditorLearn {
    /// Handles a panel learn action; other actions are ignored.
    pub fn on_action(&mut self, action: UiAction, hub: &LearnHub, now: f64) {
        match action {
            UiAction::LearnArm(key) => {
                let Some(target) = target_of_key(key) else {
                    return;
                };
                self.learner.arm(target);
                self.armed_key = Some(key);
                self.note = None;
                hub.shared.arm();
            }
            UiAction::LearnCancel => self.disarm(hub),
            UiAction::LearnClear(key) => {
                let Some(target) = target_of_key(key) else {
                    return;
                };
                let mut config = hub.config();
                if config.map.remove_target(target) {
                    hub.set_config(&config);
                }
                self.note = None;
                self.refresh(hub, now);
            }
            _ => {}
        }
    }

    /// Takes what the audio thread captured and refreshes the shown mappings and notice.
    pub fn poll(&mut self, hub: &LearnHub, now: f64) {
        if let Some(source) = hub.shared.take_captured() {
            if let Some(target) = self.learner.armed() {
                self.accept(source, target, hub, now);
            }
        }
        self.refresh(hub, now);
    }

    /// The editor closes: nothing stays armed.
    pub fn close(&mut self, hub: &LearnHub) {
        self.disarm(hub);
        self.note = None;
    }

    fn disarm(&mut self, hub: &LearnHub) {
        self.learner.cancel();
        self.armed_key = None;
        hub.shared.cancel();
    }

    fn accept(&mut self, source: Source, target: Target, hub: &LearnHub, now: f64) {
        let msg = MidiMsg {
            kind: source.kind,
            number: source.number,
            channel: source.channel,
            value: 0,
        };
        let mut config = hub.config();
        match self.learner.feed(&msg, &mut config.map) {
            Some(Learned::Mapped { displaced, .. }) => {
                hub.set_config(&config);
                self.armed_key = None;
                self.note = moved_from(&displaced, source, target)
                    .map(|key| (LearnNote::Moved(key), now + LEARN_NOTICE_SECONDS));
            }
            Some(Learned::Rejected(_)) => {
                hub.shared.arm();
                self.note = Some((LearnNote::NeedsCc, now + LEARN_NOTICE_SECONDS));
            }
            None => {}
        }
    }

    fn refresh(&mut self, hub: &LearnHub, now: f64) {
        if self.note.is_some_and(|(_, until)| now >= until) {
            self.note = None;
        }
        self.mapped = hub
            .config()
            .map
            .iter()
            .map(|m| (key_of_target(m.target), describe_source(m.source)))
            .collect();
    }

    /// Whether a learn is waiting for a message.
    pub fn armed(&self) -> Option<&'static str> {
        self.armed_key
    }

    pub fn note(&self) -> Option<LearnNote> {
        self.note.map(|(note, _)| note)
    }

    /// The panel's view; `mapped` is [`EditorLearn::mapped_refs`] kept alive by the caller.
    pub fn view<'a>(&'a self, mapped: &'a [(&'a str, &'a str)]) -> LearnView<'a> {
        LearnView {
            armed: self.armed_key,
            mapped,
            midi_in_lit: false,
            notice: self.note().map(|n| match n {
                LearnNote::NeedsCc => LearnNotice::NeedsCc,
                LearnNote::Moved(from) => LearnNotice::Moved { from },
            }),
        }
    }

    /// The mappings as the panel takes them.
    pub fn mapped_refs(&self) -> Vec<(&str, &str)> {
        self.mapped
            .iter()
            .map(|(key, text)| (*key, text.as_str()))
            .collect()
    }
}

/// The control that held `source` before the new mapping took it over.
fn moved_from(displaced: &[Mapping], source: Source, target: Target) -> Option<&'static str> {
    displaced
        .iter()
        .find(|m| m.source == source && m.target != target)
        .map(|m| key_of_target(m.target))
}

/// What the editor shares with the plugin.
pub struct EditorLink {
    pub params: Arc<ImproParams>,
    /// The core's monitor; replaced when the plugin starts over with a new core.
    pub monitor: Mutex<Monitor>,
}

impl EditorLink {
    fn bridges(&self) -> Bridges {
        self.monitor.lock().map(|m| m.bridges()).unwrap_or_default()
    }

    fn feedback(&self) -> Feedback {
        self.monitor
            .lock()
            .map(|m| m.feedback())
            .unwrap_or_default()
    }
}

/// The bridge the display shows, from what the core reports; `bridges` is read only when
/// something of a bridge happens, so most frames take no lock.
fn bridge_of(fb: &Feedback, bridges: impl FnOnce() -> Bridges) -> Option<BridgeView> {
    if !fb.status.playing || (fb.bridge.is_none() && !fb.landing && !fb.replacement_queued) {
        return None;
    }
    let bridges = bridges();
    bridge_view_of(
        fb.bridge.map(|b| (b.index, b.len)),
        fb.landing,
        bridges.playing.as_ref(),
        bridges.queued.as_ref(),
    )
}

/// The egui app of the editor window.
pub struct EditorApp {
    link: Arc<EditorLink>,
    gui: Option<GuiContext>,
    panel: Panel,
    mirror: PluginState,
    edits: Edits,
    /// The setup taken to be playing, with its labels.
    active: Option<Setup>,
    active_labels: Labels,
    preview: Labels,
    /// Last time the mirror's progression changed.
    changed_at: f64,
    route_message: Option<Notice>,
    learn: EditorLearn,
    /// Size saved with the project, to restore on the first frame after opening.
    restore_size: Option<(f32, f32)>,
    /// The first frame after opening has run (window sizes reported before it are the default).
    shown: bool,
}

impl EditorApp {
    pub fn new(link: Arc<EditorLink>) -> Self {
        let mirror = link.params.snapshot();
        Self {
            link,
            gui: None,
            panel: Panel::new(),
            mirror,
            edits: Edits::default(),
            active: None,
            active_labels: Labels::default(),
            preview: Labels::default(),
            changed_at: f64::NEG_INFINITY,
            route_message: None,
            learn: EditorLearn::default(),
            restore_size: None,
            shown: false,
        }
    }

    /// Rebuilds the mirror from the host values (unless a gesture is open).
    fn refresh_mirror(&mut self, fb: &Feedback, now: f64) {
        if !self.edits.busy() {
            let params = &self.link.params;
            let mut state = params.snapshot();
            self.edits.overlay(&mut state, |i| params.value(i), now);
            if needs_restart(&self.mirror.setup, &state.setup) {
                self.changed_at = now;
            }
            self.mirror = state;
        }
        if let Some(bpm) = fb.host_tempo {
            // the TEMPO knob only shows the host tempo then; the parameter keeps its value
            self.mirror.setup.params.bpm = bpm;
        }
    }

    /// The mirror becomes the playing setup once nothing waits for a while.
    fn follow_active(&mut self, fb: &Feedback, now: f64) {
        let settled = !fb.status.changes_waiting
            && !fb.replacement_queued
            && !self.edits.busy()
            && now - self.changed_at >= SETTLE_SECONDS;
        let stale = self
            .active
            .as_ref()
            .is_none_or(|a| needs_restart(a, &self.mirror.setup));
        if (settled || !fb.status.playing) && stale {
            self.active = Some(self.mirror.setup.clone());
        }
    }

    fn run(&mut self, command: EditorCommand, now: f64) {
        match command {
            EditorCommand::Pulse(id) => {
                let Some(index) = PARAMS.iter().position(|p| p.id == id) else {
                    return;
                };
                if let Some(gui) = &self.gui {
                    let mut host = HostEdits {
                        gui,
                        params: &self.link.params,
                    };
                    self.edits.pulse(index, now, &mut host);
                }
            }
            EditorCommand::SetLang(lang) => {
                self.link.params.set_lang(lang);
                i18n::set_lang(lang);
            }
        }
    }

    fn react(&mut self, action: UiAction, now: f64) {
        match action {
            UiAction::RouteStepped(Ok(())) => self.route_message = None,
            UiAction::RouteStepped(Err(e)) => {
                self.route_message = Some(Notice::Plan(PlanError::Route(e)));
            }
            _ => {}
        }
        self.learn.on_action(action, self.link.params.learn(), now);
        if let Some(command) = command_of(action) {
            self.run(command, now);
        }
    }
}

/// The theme of `IMPRO_THEME`, dark when it is not set.
pub fn editor_theme() -> egui::ThemePreference {
    match impro_ui::theme_from_env() {
        egui::ThemePreference::System => egui::ThemePreference::Dark,
        theme => theme,
    }
}

impl NiceEguiApp for EditorApp {
    fn build(
        &mut self,
        egui_ctx: egui::Context,
        nice_gui_ctx: GuiContext,
        _frame: &mut nice_plug_egui::Frame,
    ) -> Result<(), nice_plug_egui::baseview::HandlerError> {
        impro_ui::setup_context(&egui_ctx, editor_theme());
        self.gui = Some(nice_gui_ctx);
        self.restore_size = self.link.params.editor_size();
        self.shown = false;
        Ok(())
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut nice_plug_egui::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        i18n::set_lang(self.link.params.lang());
        if !self.shown {
            self.shown = true;
            if let Some((w, h)) = self.restore_size.take() {
                let size = ctx.content_rect().size();
                if (size.x - w).abs() >= 1.0 || (size.y - h).abs() >= 1.0 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                }
            }
        }

        self.learn.poll(self.link.params.learn(), now);
        let fb = self.link.feedback();
        self.refresh_mirror(&fb, now);
        self.follow_active(&fb, now);
        let before = self.mirror.clone();

        let playing = fb.status.playing;
        let dirty = fb.status.changes_waiting;
        let mode: AcceptMode = self.mirror.accept;
        let preview = self.preview.get(&self.mirror.setup).clone();
        let labels: Vec<ChordLabel> = match (&self.active, playing) {
            (Some(active), true) => self.active_labels.get(active).clone().unwrap_or_default(),
            _ => preview.clone().unwrap_or_default(),
        };
        let bpm = fb.host_tempo.unwrap_or(self.mirror.setup.params.bpm);
        let view = View {
            playing,
            current: (playing && fb.chord_index < labels.len()).then_some(fb.chord_index),
            status: i18n::engine_status(i18n::lang(), playing, fb.bar + 1, bpm),
            manual: self.mirror.setup.params.manual,
            queued_chord: fb.queued_chord.filter(|_| playing),
            parts: PartsView::default(),
            bridge: bridge_of(&fb, || self.link.bridges()),
        };
        let mut model = Playing::default();
        if let Some(active) = &self.active {
            model.started(active);
        }
        if fb.replacement_queued {
            model.replaced(&self.mirror.setup, ApplyAt::NextBar);
        }
        let pending = Pending::of(mode, playing, dirty, &model, &self.mirror.setup);
        let message = match &preview {
            Err(e) => Some(Notice::Plan(*e)),
            Ok(_) if fb.status.waiting_for_plan => Some(Notice::WaitingForPlan),
            Ok(_) if fb.status.time_signature_warning => Some(Notice::TimeSignature),
            Ok(_) => self.route_message.clone(),
        };
        let mapped = self.learn.mapped_refs();
        let panel_view = PanelView {
            view: &view,
            active: self.active.as_ref(),
            pending: &pending,
            apply: accept::apply_button(mode, playing, dirty),
            labels: &labels,
            bar: fb.bar,
            queued: fb.replacement_queued,
            message: message.as_ref(),
            online: true,
            learn: self.learn.view(&mapped),
        };
        let host = PanelHost {
            show_transport_buttons: false,
            show_midi_ports: false,
            tempo_editable: fb.host_tempo.is_none(),
        };
        let actions = self.panel.show(
            ui,
            &host,
            &panel_view,
            &mut self.mirror.setup,
            &mut self.mirror.accept,
        );

        if actions.contains(&UiAction::ToggleManual) {
            self.mirror.setup.params.toggle_manual();
        }
        let changes: Vec<(usize, f64)> = changed_indices(&before, &self.mirror).collect();
        if !changes.is_empty() {
            self.changed_at = now;
        }
        let seed = self.mirror.setup.params.seed;
        if seed != before.setup.params.seed {
            self.link.params.request_seed(seed);
            self.changed_at = now;
        }
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        if let Some(gui) = &self.gui {
            let mut host = HostEdits {
                gui,
                params: &self.link.params,
            };
            self.edits.send(&changes, pointer_down, now, &mut host);
        }
        for action in actions {
            self.react(action, now);
        }
        if let Some(gui) = &self.gui {
            let mut host = HostEdits {
                gui,
                params: &self.link.params,
            };
            self.edits.tick(now, &mut host);
        }
        ctx.request_repaint_after(REFRESH);
    }

    fn resized(&mut self, new_size: nice_plug_egui::baseview::WindowSize) {
        if self.shown {
            let size = new_size.logical;
            self.link
                .params
                .set_editor_size(size.width as f32, size.height as f32);
        }
    }

    fn editor_closed(&mut self) {
        self.learn.close(self.link.params.learn());
        if let Some(gui) = self.gui.take() {
            let mut host = HostEdits {
                gui: &gui,
                params: &self.link.params,
            };
            self.edits.close(&mut host);
        }
        self.shown = false;
    }
}

/// Size of a new editor window: the saved one or the panel's base size.
pub fn initial_size(params: &ImproParams) -> (f32, f32) {
    params
        .editor_size()
        .unwrap_or((panel::BASE_W, panel::BASE_H))
}

#[cfg(test)]
mod tests {
    use super::*;
    use impro_plugin::param_by_key;

    fn index(key: &str) -> usize {
        PARAMS.iter().position(|p| p.key == key).unwrap()
    }

    #[derive(Default)]
    struct Recorder(Vec<String>);

    impl ParamHost for Recorder {
        fn begin(&mut self, index: usize) {
            self.0.push(format!("begin {}", PARAMS[index].key));
        }
        fn set(&mut self, index: usize, normalized: f64) {
            self.0
                .push(format!("set {} {normalized}", PARAMS[index].key));
        }
        fn end(&mut self, index: usize) {
            self.0.push(format!("end {}", PARAMS[index].key));
        }
    }

    #[test]
    fn unchanged_states_give_no_changes() {
        let s = PluginState::default();
        assert!(param_changes(&s, &s.clone()).is_empty());
    }

    #[test]
    fn each_changed_parameter_gives_its_id_and_normalized_value() {
        let old = PluginState::default();
        let mut new = old.clone();
        let key = param_by_key("key").unwrap();
        let mute = param_by_key("pad.mute").unwrap();
        key.set(&mut new, 11.0);
        mute.set(&mut new, 1.0);
        new.setup.params.seed ^= 1;
        assert_eq!(param_changes(&old, &new), [(key.id, 1.0), (mute.id, 1.0)]);
    }

    #[test]
    fn the_accept_mode_is_a_parameter_change() {
        let old = PluginState::default();
        let mut new = old.clone();
        new.accept = AcceptMode::Bar;
        let spec = param_by_key("accept").unwrap();
        let changes = param_changes(&old, &new);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0, spec.id);
        assert_eq!(changes[0].1, spec.normalize(spec.get(&new)));
    }

    #[test]
    fn panel_actions_map_to_triggers_language_or_nothing() {
        assert_eq!(
            command_of(UiAction::Apply),
            Some(EditorCommand::Pulse(TRIGGER_APPLY))
        );
        assert_eq!(
            command_of(UiAction::RandomizeSeed),
            Some(EditorCommand::Pulse(TRIGGER_RANDOMIZE_SEED))
        );
        assert_eq!(
            command_of(UiAction::NextChord),
            Some(EditorCommand::Pulse(902))
        );
        assert_eq!(
            command_of(UiAction::JumpTo(2)),
            Some(EditorCommand::Pulse(905))
        );
        assert_eq!(command_of(UiAction::JumpTo(8)), None);
        assert_eq!(command_of(UiAction::ToggleManual), None);
        assert_eq!(
            command_of(UiAction::SetLang(Lang::Pl)),
            Some(EditorCommand::SetLang(Lang::Pl))
        );
        for ignored in [
            UiAction::Start,
            UiAction::Stop,
            UiAction::Panic,
            UiAction::ToggleMidiPorts,
            UiAction::TempoChanged,
            UiAction::AcceptModeChanged,
            UiAction::RouteStepped(Ok(())),
        ] {
            assert_eq!(command_of(ignored), None, "{ignored:?}");
        }
    }

    #[test]
    fn a_click_is_one_gesture_and_a_drag_keeps_it_open() {
        let mut edits = Edits::default();
        let mut host = Recorder::default();
        let key = index("key");
        edits.send(&[(key, 11.0)], false, 0.0, &mut host);
        assert_eq!(host.0, ["begin key", "set key 1", "end key"]);

        host.0.clear();
        edits.send(&[(key, 0.0)], true, 0.1, &mut host);
        edits.send(&[(key, 11.0)], true, 0.2, &mut host);
        assert!(edits.busy());
        edits.send(&[], true, 0.3, &mut host);
        edits.send(&[], false, 0.4, &mut host);
        assert!(!edits.busy());
        assert_eq!(host.0, ["begin key", "set key 0", "set key 1", "end key"]);
    }

    #[test]
    fn the_editor_view_shows_the_waiting_playing_and_landing_bridge() {
        use impro_model::logic::KeyChange;
        use impro_model::logic_parts::build_replace;
        let from = Setup::default();
        let mut now = from.clone();
        now.params.root = 7;
        now.params.key_change = KeyChange::Bridge;
        let info = build_replace(&from, &now).unwrap().bridge.unwrap();
        let both = Bridges {
            playing: Some(info.clone()),
            queued: Some(info.clone()),
        };
        let playing = |fb: Feedback| Feedback {
            status: impro_plugin::Status {
                playing: true,
                ..Default::default()
            },
            ..fb
        };
        let idle = playing(Feedback::default());
        assert_eq!(bridge_of(&idle, || panic!("no lock when idle")), None);
        let stopped = Feedback {
            replacement_queued: true,
            ..Feedback::default()
        };
        assert_eq!(bridge_of(&stopped, || both.clone()), None);

        let waiting = playing(Feedback {
            replacement_queued: true,
            ..Feedback::default()
        });
        let v = bridge_of(&waiting, || both.clone()).unwrap();
        assert!(!v.playing && !v.landing);
        assert!(v.status.ends_with("→ G"), "{}", v.status);

        let sounding = playing(Feedback {
            bridge: Some(impro_plugin::BridgeState { index: 1, len: 2 }),
            ..Feedback::default()
        });
        let v = bridge_of(&sounding, || both.clone()).unwrap();
        assert!(v.playing && !v.landing);
        assert!(v.status.ends_with("C→G 2/2"), "{}", v.status);
        assert_eq!(v.chord.as_ref(), Some(&info.labels[1]));

        let landing = playing(Feedback {
            landing: true,
            ..Feedback::default()
        });
        let v = bridge_of(&landing, || both.clone()).unwrap();
        assert!(v.playing && v.landing);
        assert_eq!(v.chord, None);
        assert_eq!(v.landing_label, info.landing_label);
    }

    #[test]
    fn a_pulse_switches_the_trigger_off_after_its_time() {
        let mut edits = Edits::default();
        let mut host = Recorder::default();
        let apply = index("trigger.apply");
        edits.pulse(apply, 1.0, &mut host);
        edits.tick(1.0 + PULSE_SECONDS / 2.0, &mut host);
        assert_eq!(host.0.len(), 3);
        assert!(edits.pending());
        edits.tick(1.0 + PULSE_SECONDS, &mut host);
        assert_eq!(
            host.0,
            [
                "begin trigger.apply",
                "set trigger.apply 1",
                "end trigger.apply",
                "begin trigger.apply",
                "set trigger.apply 0",
                "end trigger.apply",
            ]
        );
    }

    #[test]
    fn sent_values_show_until_the_host_reports_them_or_time_out() {
        let mut edits = Edits::default();
        let mut host = Recorder::default();
        let key = index("key");
        edits.send(&[(key, 5.0)], false, 0.0, &mut host);

        let mut state = PluginState::default();
        edits.overlay(&mut state, |_| 0.0, 0.1);
        assert_eq!(PARAMS[key].get(&state), 5.0, "host still has the old value");

        let mut state = PluginState::default();
        edits.overlay(&mut state, |_| 5.0, 0.2);
        assert_eq!(
            PARAMS[key].get(&state),
            0.0,
            "echoed: the host value counts"
        );
        assert!(!edits.pending());

        edits.send(&[(key, 7.0)], false, 1.0, &mut host);
        let mut state = PluginState::default();
        edits.overlay(&mut state, |_| 0.0, 1.0 + ECHO_TIMEOUT_SECONDS);
        assert_eq!(PARAMS[key].get(&state), 0.0, "timed out");
    }

    mod learn {
        use super::*;
        use impro_plugin::learn::CcMemory;
        use impro_plugin::ParamKind;

        fn first(pred: impl Fn(&ParamKind) -> bool) -> &'static impro_plugin::ParamSpec {
            PARAMS
                .iter()
                .find(|p| p.key != "tempo_fallback" && pred(&p.kind))
                .unwrap()
        }

        fn msg(kind: SourceKind, number: u8, value: u8) -> MidiMsg {
            MidiMsg {
                kind,
                number,
                channel: 0,
                value,
            }
        }

        fn send(params: &ImproParams, m: MidiMsg) {
            params.apply_midi(&mut CcMemory::new(), &m);
        }

        #[test]
        fn arming_a_parameter_arms_the_audio_capture_and_cancel_releases_it() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            let float = first(|k| matches!(k, ParamKind::Int { .. })).key;
            learn.on_action(UiAction::LearnArm(float), hub, 0.0);
            assert!(hub.shared.is_armed());
            assert_eq!(learn.armed(), Some(float));
            learn.on_action(UiAction::LearnCancel, hub, 0.1);
            assert!(!hub.shared.is_armed());
            assert_eq!(learn.armed(), None);
        }

        #[test]
        fn a_captured_cc_becomes_a_mapping_the_table_follows() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            let spec = first(|k| matches!(k, ParamKind::Int { .. }));
            let index = PARAMS.iter().position(|p| p.key == spec.key).unwrap();
            learn.on_action(UiAction::LearnArm(spec.key), hub, 0.0);
            send(&params, msg(SourceKind::Cc, 20, 100));
            learn.poll(hub, 0.1);

            assert_eq!(learn.armed(), None);
            assert!(!hub.shared.is_armed());
            assert_eq!(learn.note(), None);
            let target = Target::param(spec.key).unwrap();
            let source = hub.config().map.source_of(target).unwrap();
            assert_eq!(describe_source(source), "CC 20 · ch 1");
            assert_eq!(learn.mapped_refs(), [(spec.key, "CC 20 · ch 1")]);

            let (lo, hi) = spec.range();
            send(&params, msg(SourceKind::Cc, 20, 127));
            assert!((params.value(index) - hi).abs() < 1e-3);
            send(&params, msg(SourceKind::Cc, 20, 0));
            assert!((params.value(index) - lo).abs() < 1e-3);
        }

        #[test]
        fn a_note_on_for_a_float_keeps_learn_armed_with_a_notice_that_expires() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            let float = first(|k| matches!(k, ParamKind::Int { .. })).key;
            learn.on_action(UiAction::LearnArm(float), hub, 0.0);
            send(&params, msg(SourceKind::Note, 36, 100));
            learn.poll(hub, 1.0);

            assert_eq!(learn.note(), Some(LearnNote::NeedsCc));
            assert_eq!(learn.armed(), Some(float));
            assert!(hub.shared.is_armed(), "armed again for the next message");
            assert!(hub.config().map.is_empty());

            learn.poll(hub, 1.0 + LEARN_NOTICE_SECONDS - 0.1);
            assert_eq!(learn.note(), Some(LearnNote::NeedsCc));
            learn.poll(hub, 1.0 + LEARN_NOTICE_SECONDS);
            assert_eq!(learn.note(), None);

            send(&params, msg(SourceKind::Cc, 7, 64));
            learn.poll(hub, 4.0);
            assert_eq!(hub.config().map.len(), 1);
        }

        #[test]
        fn a_note_on_maps_a_bool() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            let spec = first(|k| matches!(k, ParamKind::Bool));
            let index = PARAMS.iter().position(|p| p.key == spec.key).unwrap();
            learn.on_action(UiAction::LearnArm(spec.key), hub, 0.0);
            send(&params, msg(SourceKind::Note, 40, 100));
            learn.poll(hub, 0.1);
            assert_eq!(learn.mapped_refs(), [(spec.key, "Note 40 · ch 1")]);
            let before = params.value(index);
            send(&params, msg(SourceKind::Note, 40, 100));
            assert_ne!(params.value(index), before);
        }

        #[test]
        fn clear_removes_the_mapping_from_the_table() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            let spec = first(|k| matches!(k, ParamKind::Int { .. }));
            let index = PARAMS.iter().position(|p| p.key == spec.key).unwrap();
            learn.on_action(UiAction::LearnArm(spec.key), hub, 0.0);
            send(&params, msg(SourceKind::Cc, 20, 0));
            learn.poll(hub, 0.1);
            assert_eq!(learn.mapped_refs().len(), 1);

            learn.on_action(UiAction::LearnClear(spec.key), hub, 0.2);
            assert!(learn.mapped_refs().is_empty());
            assert!(hub.config().map.is_empty());
            let before = params.value(index);
            send(&params, msg(SourceKind::Cc, 20, 127));
            assert_eq!(params.value(index), before, "the table no longer maps it");
        }

        #[test]
        fn the_tempo_knob_maps_to_the_fallback_parameter() {
            assert_eq!(target_of_key("app.bpm"), Target::param("tempo_fallback"));
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            learn.on_action(UiAction::LearnArm("app.bpm"), hub, 0.0);
            assert_eq!(learn.armed(), Some("app.bpm"));
            send(&params, msg(SourceKind::Cc, 21, 0));
            learn.poll(hub, 0.1);
            assert_eq!(learn.mapped_refs(), [("app.bpm", "CC 21 · ch 1")]);
            let index = PARAMS
                .iter()
                .position(|p| p.key == "tempo_fallback")
                .unwrap();
            send(&params, msg(SourceKind::Cc, 21, 127));
            assert!((params.value(index) - PARAMS[index].range().1).abs() < 1e-3);
        }

        #[test]
        fn actions_are_app_only_and_unknown_keys_are_ignored() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            for key in ["action.start_stop", "action.panic", "no.such.key"] {
                learn.on_action(UiAction::LearnArm(key), hub, 0.0);
                assert!(!hub.shared.is_armed(), "{key}");
                assert_eq!(learn.armed(), None, "{key}");
            }
        }

        #[test]
        fn taking_over_a_source_reports_where_it_was() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            let mut floats = PARAMS
                .iter()
                .filter(|p| !matches!(p.kind, ParamKind::Trigger | ParamKind::Bool));
            let (a, b) = (floats.next().unwrap().key, floats.next().unwrap().key);
            learn.on_action(UiAction::LearnArm(a), hub, 0.0);
            send(&params, msg(SourceKind::Cc, 20, 0));
            learn.poll(hub, 0.1);
            learn.on_action(UiAction::LearnArm(b), hub, 1.0);
            send(&params, msg(SourceKind::Cc, 20, 0));
            learn.poll(hub, 1.1);
            assert_eq!(learn.note(), Some(LearnNote::Moved(a)));
            assert_eq!(learn.mapped_refs(), [(b, "CC 20 · ch 1")]);
        }

        #[test]
        fn closing_the_editor_leaves_nothing_armed() {
            let params = ImproParams::default();
            let hub = params.learn();
            let mut learn = EditorLearn::default();
            learn.on_action(UiAction::LearnArm(PARAMS[0].key), hub, 0.0);
            learn.close(hub);
            assert!(!hub.shared.is_armed());
            assert_eq!(learn.armed(), None);
        }
    }
}
