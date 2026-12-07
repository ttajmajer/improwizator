//! MIDI learn in the app: the input connection, the mapping table with its saved file, the
//! learner and the little bits of state the panel shows (notice, input LED).
//!
//! Everything runs on the UI thread. The midir callback only pushes raw bytes into a channel;
//! [`MidiLearn::poll`] reads it once per frame and turns the messages into [`Effect`]s, which
//! [`crate::bridge::apply_effect`] applies to the app state.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use impro_model::i18n::Notice;
use impro_plugin::learn::{
    coalesce, parse_message, parse_target, target_key, Action, AppParam, CcMemory, Effect,
    LearnConfig, Learned, Learner, Rejected, Source, SourceKind, Target,
};
use impro_plugin::param_by_key;
use impro_ui::{LearnNotice, LearnView};
use midi::{AfterSend, InputConnection, MidiInBackend, RawMidi, INPUT_CLIENT};

use crate::config;

/// How long the screen keeps the outcome of a learn.
const NOTICE_FOR: Duration = Duration::from_secs(2);
/// How long the MIDI IN LED stays lit after a message.
const LIT_FOR: Duration = Duration::from_millis(100);
/// Value of `input=` for the app's own virtual port.
pub const VIRTUAL: &str = "virtual";

/// Called from the midir thread after a message was queued.
pub type Repaint = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    NeedsCc,
    /// Name of the control the source used to drive.
    Moved(String),
}

/// What the panel needs for one frame, owned so that a [`LearnView`] can borrow it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub armed: Option<&'static str>,
    pub mapped: Vec<(&'static str, String)>,
    pub lit: bool,
    pub notice: Option<Shown>,
}

impl Frame {
    /// `(key, source text)` pairs for [`Frame::view`].
    pub fn pairs(&self) -> Vec<(&str, &str)> {
        self.mapped.iter().map(|(k, d)| (*k, d.as_str())).collect()
    }

    pub fn view<'a>(&'a self, pairs: &'a [(&'a str, &'a str)]) -> LearnView<'a> {
        LearnView {
            armed: self.armed,
            mapped: pairs,
            midi_in_lit: self.lit,
            notice: self.notice.as_ref().map(|n| match n {
                Shown::NeedsCc => LearnNotice::NeedsCc,
                Shown::Moved(from) => LearnNotice::Moved { from },
            }),
        }
    }
}

/// `CC 74 · ch 1`, `Note 36 · ch 10`.
pub fn describe_source(source: Source) -> String {
    let kind = match source.kind {
        SourceKind::Cc => "CC",
        SourceKind::Note => "Note",
    };
    format!(
        "{kind} {} · ch {}",
        source.number,
        u32::from(source.channel) + 1
    )
}

/// How a target is called in the notice about a moved source.
fn target_name(target: Target) -> String {
    match target {
        Target::Param(key) => param_by_key(key).map_or(key, |p| p.name).to_string(),
        Target::Action(Action::StartStop) => "Start/Stop".into(),
        Target::Action(Action::Panic) => "Panic".into(),
        Target::App(AppParam::Bpm) => "Tempo".into(),
    }
}

/// What the MIDI input window asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputChange {
    /// The port to read (`None`: the app's virtual port).
    Select(Option<String>),
    Omni(bool),
    ClearAll,
    /// Read the list of ports again.
    Refresh,
}

pub struct MidiLearn<B: MidiInBackend> {
    backend: B,
    path: Option<PathBuf>,
    config: LearnConfig,
    learner: Learner,
    memory: CcMemory,
    tx: Sender<RawMidi>,
    rx: Receiver<RawMidi>,
    conn: Option<InputConnection>,
    repaint: Option<Repaint>,
    shown: Option<(Shown, Instant)>,
    lit_until: Option<Instant>,
    /// Problem to put on the screen, taken by [`MidiLearn::take_notice`].
    pending: Option<Notice>,
}

impl<B: MidiInBackend> MidiLearn<B> {
    /// Loads the saved file (a bad one gives the defaults and a notice) and opens the input.
    pub fn new(backend: B, path: Option<PathBuf>, repaint: Option<Repaint>) -> Self {
        let (tx, rx) = channel();
        let mut pending = None;
        let config = match path.as_deref().map(config::load) {
            Some(Ok(cfg)) => cfg,
            Some(Err(e)) => {
                pending = Some(Notice::LearnConfig(e));
                LearnConfig::default()
            }
            None => LearnConfig::default(),
        };
        let mut me = Self {
            backend,
            path,
            config,
            learner: Learner::default(),
            memory: CcMemory::new(),
            tx,
            rx,
            conn: None,
            repaint,
            shown: None,
            lit_until: None,
            pending,
        };
        me.connect();
        me
    }

    pub fn config(&self) -> &LearnConfig {
        &self.config
    }

    /// The input port the config asks for; `None` is the virtual port.
    pub fn wanted_port(&self) -> Option<&str> {
        self.config.input.as_deref().filter(|p| *p != VIRTUAL)
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.conn.is_some()
    }

    pub fn list_inputs(&mut self) -> Result<Vec<String>, String> {
        self.backend.list_inputs().map_err(|e| e.to_string())
    }

    pub fn take_notice(&mut self) -> Option<Notice> {
        self.pending.take()
    }

    fn after(&self) -> Option<AfterSend> {
        self.repaint
            .clone()
            .map(|f| -> AfterSend { Box::new(move || f()) })
    }

    /// (Re)opens the input the config asks for. The old connection is dropped first, so the
    /// virtual port can be created again under the same name. A named port that is gone falls
    /// back to the virtual one.
    fn connect(&mut self) {
        self.conn = None;
        if let Some(port) = self.wanted_port().map(str::to_owned) {
            match self.backend.connect(&port, self.tx.clone(), self.after()) {
                Ok(conn) => {
                    self.conn = Some(conn);
                    return;
                }
                Err(_) => self.pending = Some(Notice::MidiInFallback(port)),
            }
        }
        match self
            .backend
            .open_virtual(INPUT_CLIENT, self.tx.clone(), self.after())
        {
            Ok(conn) => self.conn = Some(conn),
            Err(e) => self.pending = Some(Notice::NoMidiIn(e.to_string())),
        }
    }

    fn save(&mut self) {
        if let Some(path) = &self.path {
            if let Err(e) = config::save(path, &self.config) {
                self.pending = Some(Notice::LearnConfig(e));
            }
        }
    }

    /// Switches to `port` (`None`: the virtual port), saves the choice and reconnects.
    pub fn select_input(&mut self, port: Option<&str>) {
        self.config.input = Some(port.unwrap_or(VIRTUAL).to_string());
        self.save();
        self.connect();
    }

    pub fn set_omni(&mut self, omni: bool) {
        if self.config.omni != omni {
            self.config.omni = omni;
            self.save();
        }
    }

    pub fn clear_all(&mut self) {
        self.config.map.clear();
        self.save();
    }

    /// Carries out a change from the window; [`InputChange::Refresh`] is up to the caller.
    pub fn apply_change(&mut self, change: InputChange) {
        match change {
            InputChange::Select(port) => self.select_input(port.as_deref()),
            InputChange::Omni(omni) => self.set_omni(omni),
            InputChange::ClearAll => self.clear_all(),
            InputChange::Refresh => {}
        }
    }

    /// Arms the learn for the control with this panel key; an unknown key is ignored.
    pub fn arm(&mut self, key: &str) {
        if let Some(target) = parse_target(key) {
            self.learner.arm(target);
        }
    }

    pub fn cancel(&mut self) {
        self.learner.cancel();
    }

    pub fn clear(&mut self, key: &str) {
        if let Some(target) = parse_target(key) {
            if self.config.map.remove_target(target) {
                self.save();
            }
        }
    }

    /// Reads what arrived since the last frame: learns when armed, otherwise resolves the
    /// messages through the mapping table. CCs of one source in the batch merge into the last.
    pub fn poll(&mut self, now: Instant) -> Vec<Effect> {
        let mut any = false;
        let mut msgs = Vec::new();
        while let Ok(raw) = self.rx.try_recv() {
            any = true;
            msgs.extend(parse_message(&raw.bytes));
        }
        if any {
            self.lit_until = Some(now + LIT_FOR);
        }
        coalesce(&mut msgs);
        let mut effects = Vec::new();
        let mut learned = false;
        for msg in msgs {
            match self.learner.feed(&msg, &mut self.config.map) {
                Some(Learned::Mapped { mapping, displaced }) => {
                    learned = true;
                    self.shown = displaced
                        .iter()
                        .find(|d| d.source == mapping.source && d.target != mapping.target)
                        .map(|d| (Shown::Moved(target_name(d.target)), now));
                }
                Some(Learned::Rejected(Rejected::NeedsCc)) => {
                    self.shown = Some((Shown::NeedsCc, now));
                }
                None => effects.extend(self.config.map.resolve(
                    &msg,
                    self.config.omni,
                    &mut self.memory,
                )),
            }
        }
        if learned {
            self.save();
        }
        effects
    }

    pub fn frame(&mut self, now: Instant) -> Frame {
        if self
            .shown
            .as_ref()
            .is_some_and(|(_, at)| now >= *at + NOTICE_FOR)
        {
            self.shown = None;
        }
        Frame {
            armed: self.learner.armed().map(target_key),
            mapped: self
                .config
                .map
                .iter()
                .map(|m| (target_key(m.target), describe_source(m.source)))
                .collect(),
            lit: self.lit_until.is_some_and(|t| now < t),
            notice: self.shown.as_ref().map(|(s, _)| s.clone()),
        }
    }

    /// When the screen has to be drawn again for the LED or the notice to go out.
    pub fn next_wake(&self, now: Instant) -> Option<Duration> {
        let lit = self.lit_until.map(|t| t.saturating_duration_since(now));
        let shown = self
            .shown
            .as_ref()
            .map(|(_, at)| (*at + NOTICE_FOR).saturating_duration_since(now));
        [lit, shown].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::apply_effect;
    use impro_model::accept::AcceptMode;
    use impro_model::logic_parts::Setup;
    use impro_plugin::learn::Mapping;
    use impro_plugin::PARAMS;
    use midi::MockMidiIn;
    use std::fs;

    fn tmp_file(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("impro-learn-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d.join("improwizator").join("midi-learn.conf")
    }

    fn cleanup(path: &std::path::Path) {
        let _ = fs::remove_dir_all(path.parent().and_then(|p| p.parent()).unwrap());
    }

    fn velocity_index() -> usize {
        PARAMS.iter().position(|p| p.key == "pad.velocity").unwrap()
    }

    #[test]
    fn arm_learn_save_and_then_the_cc_changes_the_parameter() {
        let mock = MockMidiIn::new(&[]);
        let path = tmp_file("e2e");
        let mut ml = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        assert!(ml.is_open());
        let now = Instant::now();

        ml.arm("pad.velocity");
        assert_eq!(ml.frame(now).armed, Some("pad.velocity"));
        mock.inject(&[0xB0, 74, 10]);
        assert_eq!(ml.poll(now), vec![]);
        let frame = ml.frame(now);
        assert_eq!(frame.armed, None);
        assert_eq!(frame.mapped, vec![("pad.velocity", "CC 74 · ch 1".into())]);
        assert!(frame.lit);

        let saved = config::load(&path).unwrap();
        assert_eq!(
            saved.map.source_of(Target::param("pad.velocity").unwrap()),
            Some(Source {
                kind: SourceKind::Cc,
                number: 74,
                channel: 0
            })
        );

        mock.inject(&[0xB0, 74, 127]);
        let effects = ml.poll(now);
        assert_eq!(
            effects,
            vec![Effect::SetParam {
                index: velocity_index(),
                value: 127.0
            }]
        );
        let (mut setup, mut mode) = (Setup::default(), AcceptMode::default());
        apply_effect(effects[0], &mut setup, &mut mode, false);
        assert_eq!(setup.pad.velocity, 127);

        let again = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        assert_eq!(
            again.config(),
            ml.config(),
            "the mapping comes back on restart"
        );
        cleanup(&path);
    }

    #[test]
    fn ccs_of_one_source_in_a_frame_merge_into_the_last() {
        let mock = MockMidiIn::new(&[]);
        let mut ml = MidiLearn::new(mock.clone(), None, None);
        ml.config.map.insert(Mapping {
            source: Source {
                kind: SourceKind::Cc,
                number: 7,
                channel: 0,
            },
            target: Target::param("pad.velocity").unwrap(),
        });
        for v in [1u8, 50, 99] {
            mock.inject(&[0xB0, 7, v]);
        }
        let effects = ml.poll(Instant::now());
        assert_eq!(effects.len(), 1);
        assert_eq!(
            effects[0],
            Effect::SetParam {
                index: velocity_index(),
                value: 99.0
            }
        );
    }

    #[test]
    fn a_note_on_a_continuous_target_asks_for_a_cc_and_stays_armed() {
        let mock = MockMidiIn::new(&[]);
        let mut ml = MidiLearn::new(mock.clone(), None, None);
        let now = Instant::now();
        ml.arm("pad.velocity");
        mock.inject(&[0x90, 36, 100]);
        ml.poll(now);
        let f = ml.frame(now);
        assert_eq!(f.notice, Some(Shown::NeedsCc));
        assert_eq!(f.armed, Some("pad.velocity"));
        assert!(ml.config().map.is_empty());
        let f = ml.frame(now + NOTICE_FOR);
        assert_eq!(f.notice, None, "the notice goes out after two seconds");
    }

    #[test]
    fn learning_a_taken_source_reports_where_it_came_from() {
        let mock = MockMidiIn::new(&[]);
        let mut ml = MidiLearn::new(mock.clone(), None, None);
        let now = Instant::now();
        ml.arm("pad.mute");
        mock.inject(&[0x99, 36, 100]);
        ml.poll(now);
        assert_eq!(
            ml.frame(now).mapped,
            vec![("pad.mute", "Note 36 · ch 10".into())]
        );
        ml.arm("action.panic");
        mock.inject(&[0x99, 36, 90]);
        ml.poll(now);
        let f = ml.frame(now);
        assert_eq!(f.notice, Some(Shown::Moved("Pad Mute".into())));
        assert_eq!(f.mapped, vec![("action.panic", "Note 36 · ch 10".into())]);
    }

    #[test]
    fn clear_removes_one_mapping_and_the_file_follows() {
        let mock = MockMidiIn::new(&[]);
        let path = tmp_file("clear");
        let mut ml = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        let now = Instant::now();
        for (key, cc) in [("pad.velocity", 1u8), ("bass.velocity", 2)] {
            ml.arm(key);
            mock.inject(&[0xB0, cc, 5]);
            ml.poll(now);
        }
        assert_eq!(ml.config().map.len(), 2);
        ml.clear("pad.velocity");
        assert_eq!(config::load(&path).unwrap().map.len(), 1);
        ml.clear_all();
        assert!(config::load(&path).unwrap().map.is_empty());
        ml.clear("nonsense");
        cleanup(&path);
    }

    #[test]
    fn the_input_led_lights_for_a_moment_on_any_message() {
        let mock = MockMidiIn::new(&[]);
        let mut ml = MidiLearn::new(mock.clone(), None, None);
        let now = Instant::now();
        assert!(!ml.frame(now).lit);
        assert_eq!(ml.next_wake(now), None);
        mock.inject(&[0x80, 60, 0]);
        ml.poll(now);
        assert!(ml.frame(now + Duration::from_millis(99)).lit);
        assert!(!ml.frame(now + LIT_FOR).lit);
        assert_eq!(ml.next_wake(now), Some(LIT_FOR));
    }

    #[test]
    fn a_missing_port_falls_back_to_the_virtual_input_with_a_notice() {
        let mock = MockMidiIn::new(&["Keys:out 20:0"]);
        let path = tmp_file("fallback");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "impro-learn v1\ninput=Gone:out 1:0\n").unwrap();
        let mut ml = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        assert!(ml.is_open());
        assert_eq!(mock.open_count(), 1);
        assert_eq!(
            ml.take_notice(),
            Some(Notice::MidiInFallback("Gone:out 1:0".into()))
        );
        assert_eq!(ml.take_notice(), None);
        cleanup(&path);
    }

    #[test]
    fn selecting_an_input_reconnects_once_and_is_saved() {
        let mock = MockMidiIn::new(&["Keys:out 20:0"]);
        let path = tmp_file("select");
        let mut ml = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        assert_eq!(mock.open_count(), 1);
        assert_eq!(ml.list_inputs().unwrap(), vec!["Keys:out 20:0".to_string()]);

        ml.select_input(Some("Keys:out 20:0"));
        assert_eq!(mock.open_count(), 1, "the old connection was dropped");
        assert_eq!(ml.wanted_port(), Some("Keys:out 20:0"));
        assert_eq!(
            config::load(&path).unwrap().input.as_deref(),
            Some("Keys:out 20:0")
        );
        assert_eq!(ml.take_notice(), None);

        ml.select_input(None);
        assert_eq!(mock.open_count(), 1);
        assert_eq!(ml.wanted_port(), None);
        assert_eq!(config::load(&path).unwrap().input.as_deref(), Some(VIRTUAL));

        mock.set_ports(&[]);
        ml.select_input(Some("Keys:out 20:0"));
        assert_eq!(mock.open_count(), 1, "fell back to the virtual port");
        assert!(matches!(ml.take_notice(), Some(Notice::MidiInFallback(_))));
        cleanup(&path);
    }

    #[test]
    fn window_changes_select_omni_and_clear_all() {
        let mock = MockMidiIn::new(&["Keys:out 20:0"]);
        let path = tmp_file("changes");
        let mut ml = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        let now = Instant::now();
        ml.arm("pad.velocity");
        mock.inject(&[0xB0, 74, 1]);
        ml.poll(now);
        assert_eq!(ml.config().map.len(), 1);

        ml.apply_change(InputChange::Select(Some("Keys:out 20:0".into())));
        ml.apply_change(InputChange::Omni(true));
        let saved = config::load(&path).unwrap();
        assert_eq!(saved.input.as_deref(), Some("Keys:out 20:0"));
        assert!(saved.omni);
        assert_eq!(mock.open_count(), 1);
        mock.inject(&[0xB3, 74, 90]);
        assert_eq!(ml.poll(now).len(), 1, "the new connection delivers");

        ml.apply_change(InputChange::Select(Some("Gone:out 1:0".into())));
        assert_eq!(mock.open_count(), 1, "the virtual port took over");
        assert_eq!(
            ml.take_notice(),
            Some(Notice::MidiInFallback("Gone:out 1:0".into()))
        );
        assert_eq!(ml.wanted_port(), Some("Gone:out 1:0"), "the choice is kept");

        ml.apply_change(InputChange::Refresh);
        ml.apply_change(InputChange::ClearAll);
        assert!(ml.config().map.is_empty());
        assert!(config::load(&path).unwrap().map.is_empty());
        assert_eq!(
            config::load(&path).unwrap().input.as_deref(),
            Some("Gone:out 1:0")
        );
        cleanup(&path);
    }

    #[test]
    fn omni_is_saved_and_widens_the_match_to_every_channel() {
        let mock = MockMidiIn::new(&[]);
        let path = tmp_file("omni");
        let mut ml = MidiLearn::new(mock.clone(), Some(path.clone()), None);
        let now = Instant::now();
        ml.arm("pad.velocity");
        mock.inject(&[0xB0, 74, 1]);
        ml.poll(now);
        mock.inject(&[0xB5, 74, 100]);
        assert!(ml.poll(now).is_empty(), "channel 6 is not channel 1");
        ml.set_omni(true);
        assert!(config::load(&path).unwrap().omni);
        mock.inject(&[0xB5, 74, 100]);
        assert_eq!(ml.poll(now).len(), 1);
        cleanup(&path);
    }

    #[test]
    fn a_bad_file_gives_the_defaults_and_a_notice() {
        let path = tmp_file("bad");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, [0xff, 0xfe]).unwrap();
        let mut ml = MidiLearn::new(MockMidiIn::new(&[]), Some(path.clone()), None);
        assert_eq!(ml.config(), &LearnConfig::default());
        assert!(matches!(ml.take_notice(), Some(Notice::LearnConfig(_))));
        cleanup(&path);
    }

    #[test]
    fn the_repaint_hook_runs_for_every_message() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let hook: Repaint = Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        let mock = MockMidiIn::new(&[]);
        let _ml = MidiLearn::new(mock.clone(), None, Some(hook));
        mock.inject(&[0xB0, 1, 1]);
        mock.inject(&[0xB0, 1, 2]);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
