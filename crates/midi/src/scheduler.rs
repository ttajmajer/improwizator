//! Realtime thread: the only owner of all MIDI outputs. A thin shell around [`Engine`].
//! The thread waits for the next deadline with `recv_timeout` on the command channel (so a command
//! wakes it immediately), spins for the last `SPIN_WINDOW` and never sleeps. On start it sends
//! CC 123 on every port and route channel (stuck notes left by a killed process); on
//! shutdown, panic or drop of the outputs it silences every active note on every port.

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::Clock;
use crate::MidiOut;
use crate::PartsState;
use crate::{Action, Cmd, Config, Engine, State};
use crate::{Outputs, Route};
use crate::{PortSet, SyncState};

/// The last stretch before a deadline is spent spinning instead of blocking in `recv_timeout`:
/// a futex wakeup costs timer slack plus scheduler latency, a spin does not.
const SPIN_WINDOW: Duration = Duration::from_micros(300);

/// Options of the realtime thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpawnOptions {
    /// Best-effort `SCHED_FIFO` priority (1-99) for the thread; `None` keeps the default policy.
    /// Needs `RLIMIT_RTPRIO` or `CAP_SYS_NICE`; without them the request is only reported
    /// in [`Scheduler::rt_status`], the thread runs normally.
    pub rt_priority: Option<u8>,
}

/// Outcome of the realtime priority request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtStatus {
    NotRequested,
    Enabled,
    /// The kernel refused; carries `errno` (`EPERM` = 1 without privileges).
    Denied(i32),
}

fn request_fifo(priority: u8) -> RtStatus {
    let param = libc::sched_param {
        sched_priority: libc::c_int::from(priority.clamp(1, 99)),
    };
    // SAFETY: `param` is a valid sched_param; pid 0 means the calling thread.
    let rc = unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &param) };
    if rc == 0 {
        RtStatus::Enabled
    } else {
        RtStatus::Denied(io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }
}

/// Handle to the realtime thread. Dropping it shuts the thread down and joins it.
pub struct Scheduler {
    cmd_tx: Sender<Cmd>,
    state_rx: Receiver<State>,
    parts_rx: Receiver<PartsState>,
    sync_rx: Receiver<SyncState>,
    thread: Option<JoinHandle<Outputs>>,
    rt_status: RtStatus,
}

impl Scheduler {
    /// One output, one route (port 0, channel 0): a thin wrapper over [`Scheduler::spawn_multi`].
    pub fn spawn<O, C>(out: O, clock: C, config: Config) -> io::Result<Self>
    where
        O: MidiOut + Send + 'static,
        C: Clock + Send + 'static,
    {
        Self::spawn_with(out, clock, config, SpawnOptions::default())
    }

    pub fn spawn_with<O, C>(
        out: O,
        clock: C,
        config: Config,
        options: SpawnOptions,
    ) -> io::Result<Self>
    where
        O: MidiOut + Send + 'static,
        C: Clock + Send + 'static,
    {
        let mut outputs = Outputs::new();
        outputs.push(out);
        Self::spawn_multi(outputs, clock, config, options, &[Route::default()])
    }

    /// Moves `outputs` onto the realtime thread. `routes` lists the (port, channel) pairs in use
    /// (one per part, pairwise distinct, ports must exist): CC 123 goes to each of them at start
    /// and on every panic. `routes[0]` is where the legacy `Cmd::Start { chords }` plays; the
    /// routes of `Cmd::StartParts`/`ReplaceParts`/`SetRoute` are validated against the ports and
    /// registered for panics on the realtime thread (a refused command is counted in
    /// `PartsState::rejected`). Invalid routes give `ErrorKind::InvalidInput`.
    pub fn spawn_multi<C>(
        mut outputs: Outputs,
        clock: C,
        config: Config,
        options: SpawnOptions,
        routes: &[Route],
    ) -> io::Result<Self>
    where
        C: Clock + Send + 'static,
    {
        outputs
            .set_routes(routes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let main_route = routes[0];
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (state_tx, state_rx) = mpsc::channel();
        let (parts_tx, parts_rx) = mpsc::channel();
        let (sync_tx, sync_rx) = mpsc::channel();
        let (rt_tx, rt_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("midi-rt".into())
            .spawn(move || {
                let status = options
                    .rt_priority
                    .map_or(RtStatus::NotRequested, request_fifo);
                let _ = rt_tx.send(status);
                run(
                    outputs,
                    clock,
                    config,
                    main_route,
                    cmd_rx,
                    Feedback::new(state_tx, parts_tx, sync_tx),
                )
            })?;
        Ok(Self {
            cmd_tx,
            state_rx,
            parts_rx,
            sync_rx,
            thread: Some(thread),
            rt_status: rt_rx.recv().unwrap_or(RtStatus::NotRequested),
        })
    }

    pub fn rt_status(&self) -> RtStatus {
        self.rt_status
    }

    /// Fails only when the thread has already ended.
    pub fn send(&self, cmd: Cmd) -> Result<(), SendError<Cmd>> {
        self.cmd_tx.send(cmd)
    }

    /// State updates, sent whenever the state changes (first message: the initial state).
    pub fn states(&self) -> &Receiver<State> {
        &self.state_rx
    }

    /// Part information (routes, mute, velocity, rejected commands), sent whenever it changes
    /// (first message: the initial, empty one).
    pub fn part_states(&self) -> &Receiver<PartsState> {
        &self.parts_rx
    }

    /// Clock setting and running ports, sent whenever they change (first message: the initial,
    /// disabled one).
    pub fn sync_states(&self) -> &Receiver<SyncState> {
        &self.sync_rx
    }

    /// Sends `Shutdown` and waits for the thread to end.
    pub fn shutdown(mut self) {
        self.stop_thread();
    }

    /// Like [`Scheduler::shutdown`], but hands back the outputs, silenced (NOTE OFF of every
    /// sounding note, CC 123, Stop to a running clock), so they can be reused or changed
    /// without closing the ports. `None` when the realtime thread had panicked (the outputs
    /// were then dropped, and silenced, on its way down).
    pub fn into_outputs(mut self) -> Option<Outputs> {
        self.stop_thread()
    }

    fn stop_thread(&mut self) -> Option<Outputs> {
        let thread = self.thread.take()?;
        let _ = self.cmd_tx.send(Cmd::Shutdown);
        thread.join().ok()
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.stop_thread();
    }
}

pub(crate) fn apply(outputs: &mut Outputs, action: Action) {
    let _ = match action {
        Action::NoteOn {
            route,
            note,
            velocity,
        } => outputs.note_on(route, note, velocity),
        Action::NoteOff { route, note } => outputs.note_off(route, note),
        Action::AllNotesOff { port: None } => outputs.panic_all(),
        Action::AllNotesOff { port: Some(port) } => outputs.panic_port(port),
        Action::ChannelNotesOff { route } => outputs.panic_route(route),
        Action::Realtime { ports, byte } => outputs.realtime(ports, byte),
    };
}

/// Lets a command through only if the routes it would put in use are valid for `outputs` (ports
/// exist, channels in range, pairs distinct); they are registered for panics on the way. A
/// command with invalid routes is dropped and counted, so the engine never addresses a missing
/// port.
pub(crate) fn admit(engine: &mut Engine, outputs: &mut Outputs, cmd: Cmd) -> Option<Cmd> {
    if let Cmd::SetSync(mut config) = cmd {
        // targets that are not outputs are dropped; an enabled clock without any is refused
        let mut existing = PortSet::new();
        for port in config.targets.iter().filter(|&p| outputs.has_port(p)) {
            existing.insert(port);
        }
        if config.enabled && existing.is_empty() {
            engine.note_rejected();
            return None;
        }
        config.targets = existing;
        return Some(Cmd::SetSync(config));
    }
    if let Some(routes) = engine.routes_after(&cmd) {
        if outputs.set_routes(&routes).is_err() {
            engine.note_rejected();
            return None;
        }
    }
    Some(cmd)
}

/// Hands a command to the engine (after [`admit`]) and its actions to the outputs.
pub(crate) fn dispatch(engine: &mut Engine, outputs: &mut Outputs, now: Duration, cmd: Cmd) {
    if let Some(cmd) = admit(engine, outputs, cmd) {
        for ev in engine.handle(now, cmd) {
            apply(outputs, ev.action);
        }
    }
}

/// State channels of the realtime thread; a message goes out only when something changed.
struct Feedback {
    state_tx: Sender<State>,
    parts_tx: Sender<PartsState>,
    sync_tx: Sender<SyncState>,
    last_state: Option<State>,
    last_parts: Option<PartsState>,
    last_sync: Option<SyncState>,
}

impl Feedback {
    fn new(
        state_tx: Sender<State>,
        parts_tx: Sender<PartsState>,
        sync_tx: Sender<SyncState>,
    ) -> Self {
        Self {
            state_tx,
            parts_tx,
            sync_tx,
            last_state: None,
            last_parts: None,
            last_sync: None,
        }
    }

    fn publish(&mut self, engine: &Engine) {
        let state = engine.state();
        if self.last_state.as_ref() != Some(&state) {
            let _ = self.state_tx.send(state.clone());
            self.last_state = Some(state);
        }
        let parts = engine.parts_state();
        if self.last_parts.as_ref() != Some(&parts) {
            let _ = self.parts_tx.send(parts.clone());
            self.last_parts = Some(parts);
        }
        let sync = engine.sync_state();
        if self.last_sync != Some(sync) {
            let _ = self.sync_tx.send(sync);
            self.last_sync = Some(sync);
        }
    }
}

fn run<C: Clock>(
    mut outputs: Outputs,
    clock: C,
    config: Config,
    route: Route,
    cmd_rx: Receiver<Cmd>,
    mut feedback: Feedback,
) -> Outputs {
    outputs.all_notes_off_cc();
    let mut engine = Engine::with_route(config, route);
    feedback.publish(&engine);

    loop {
        let now = clock.now();
        for ev in engine.poll(now) {
            apply(&mut outputs, ev.action);
        }
        feedback.publish(&engine);

        let cmd = match engine.next_deadline() {
            Some(deadline) if deadline.saturating_sub(now) > SPIN_WINDOW => {
                match cmd_rx.recv_timeout(deadline - now - SPIN_WINDOW) {
                    Ok(cmd) => Some(cmd),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            Some(deadline) => match spin_until(&clock, deadline, &cmd_rx) {
                Spin::Cmd(cmd) => Some(cmd),
                Spin::Due => None,
                Spin::Disconnected => break,
            },
            None => match cmd_rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            },
        };
        if let Some(cmd) = cmd {
            let shutdown = cmd == Cmd::Shutdown;
            dispatch(&mut engine, &mut outputs, clock.now(), cmd);
            feedback.publish(&engine);
            if shutdown {
                break;
            }
        }
    }
    // Returned silent; when dropped (or on unwind), every port's TrackedMidi::drop runs panic().
    let _ = outputs.panic_all();
    outputs.stop_clocks();
    outputs
}

enum Spin {
    Cmd(Cmd),
    Due,
    Disconnected,
}

/// Busy-waits (bounded by [`SPIN_WINDOW`]) until `deadline`, taking a command if one arrives.
fn spin_until<C: Clock>(clock: &C, deadline: Duration, cmd_rx: &Receiver<Cmd>) -> Spin {
    loop {
        match cmd_rx.try_recv() {
            Ok(cmd) => return Spin::Cmd(cmd),
            Err(TryRecvError::Disconnected) => return Spin::Disconnected,
            Err(TryRecvError::Empty) => {}
        }
        if clock.now() >= deadline {
            return Spin::Due;
        }
        std::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use impro_core::Note;

    use super::*;
    use crate::MonotonicClock;
    use crate::SyncConfig;
    use crate::{bar_duration, ApplyAt, Timed};
    use crate::{AlsaMidiOut, MidiError, MockMidi};

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn chords() -> Vec<Vec<Note>> {
        [[60, 64, 67], [65, 69, 72]]
            .iter()
            .map(|c| c.iter().map(|&n| Note::new(n).unwrap()).collect())
            .collect()
    }

    fn fast() -> Config {
        Config {
            bpm: 400.0,
            ..Config::default()
        }
    }

    fn count(msgs: &[Vec<u8>], status: u8) -> usize {
        msgs.iter().filter(|m| m[0] == status).count()
    }

    fn wait_state(s: &Scheduler, pred: impl Fn(&State) -> bool) -> State {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let st = s
                .states()
                .recv_timeout(left)
                .expect("expected state before timeout");
            if pred(&st) {
                return st;
            }
        }
    }

    /// Runs `f` on a helper thread and fails if it does not finish within `TIMEOUT`.
    fn finishes_in_time(f: impl FnOnce() + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(());
        });
        rx.recv_timeout(TIMEOUT).expect("join timed out");
    }

    #[test]
    fn alsa_output_can_move_to_the_rt_thread() {
        fn assert_send<T: Send>() {}
        assert_send::<AlsaMidiOut>();
    }

    #[test]
    fn apply_stop_sends_note_off_for_all_active_notes() {
        let mock = MockMidi::new();
        let mut outputs = Outputs::new();
        outputs.push(mock.clone());
        for note in [60, 64, 67] {
            apply(
                &mut outputs,
                Action::NoteOn {
                    route: Route::default(),
                    note,
                    velocity: 100,
                },
            );
        }
        let mut engine = Engine::new(Config::default());
        let events: Vec<Timed> = engine.handle(Duration::ZERO, Cmd::Stop);
        for ev in events {
            apply(&mut outputs, ev.action);
        }
        let msgs = mock.messages();
        for note in [60, 64, 67] {
            assert!(msgs.contains(&vec![0x80, note, 0]));
        }
        assert!(msgs.contains(&vec![0xB0, 123, 0]));
        assert!(outputs.active_notes(0).is_empty());
    }

    #[test]
    fn thread_sends_cc123_first_and_shutdown_joins() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        wait_state(&sched, |_| true);
        finishes_in_time(move || sched.shutdown());
        let msgs = mock.messages();
        assert_eq!(msgs.first(), Some(&vec![0xB0, 123, 0]));
    }

    #[test]
    fn into_outputs_hands_back_silent_outputs_that_can_play_again() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        let outputs = sched.into_outputs().expect("thread ended normally");
        assert_eq!(outputs.len(), 1);
        assert!(outputs.active_notes(0).is_empty());
        let msgs = mock.messages();
        assert_eq!(
            count(&msgs, 0x90),
            count(&msgs, 0x80),
            "every NOTE ON got its NOTE OFF"
        );

        let sched = Scheduler::spawn_multi(
            outputs,
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &[Route::default()],
        )
        .unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        finishes_in_time(move || sched.shutdown());
        let msgs = mock.messages();
        assert_eq!(count(&msgs, 0x90), count(&msgs, 0x80));
        assert!(count(&msgs, 0x90) >= 6, "the same port played twice");
    }

    #[test]
    fn shutdown_command_ends_thread_and_drop_joins() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Shutdown).unwrap();
        finishes_in_time(move || drop(sched));
    }

    #[test]
    fn plays_then_stop_releases_every_note() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        let st = wait_state(&sched, |s| s.playing);
        assert_eq!((st.bar, st.chord_index), (0, 0));
        let msgs = mock.messages();
        assert_eq!(count(&msgs, 0x90), 3);
        for note in [60, 64, 67] {
            assert!(msgs.contains(&vec![0x90, note, 100]));
        }

        sched.send(Cmd::Stop).unwrap();
        wait_state(&sched, |s| !s.playing);
        let msgs = mock.messages();
        assert_eq!(count(&msgs, 0x90), count(&msgs, 0x80));
        assert_eq!(msgs.last(), Some(&vec![0xB0, 123, 0]));
    }

    #[test]
    fn advances_to_next_chord_in_real_time() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        let st = wait_state(&sched, |s| s.playing && s.bar == 1);
        assert_eq!(st.chord_index, 1);
        assert!(mock.messages().contains(&vec![0x90, 65, 100]));
        let st = wait_state(&sched, |s| s.bar == 2);
        assert_eq!(st.chord_index, 0);
    }

    #[test]
    fn drop_while_playing_sends_note_off() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        finishes_in_time(move || drop(sched));
        let msgs = mock.messages();
        assert_eq!(count(&msgs, 0x90), count(&msgs, 0x80));
        assert_eq!(msgs.last(), Some(&vec![0xB0, 123, 0]));
    }

    /// Wraps a mock and panics once, right after recording the next NOTE ON, when `trigger` is set.
    struct PanickingMidi {
        inner: MockMidi,
        trigger: Arc<AtomicBool>,
    }

    impl MidiOut for PanickingMidi {
        fn send(&mut self, msg: &[u8]) -> Result<(), MidiError> {
            self.inner.send(msg)?;
            if msg[0] == 0x90 && self.trigger.swap(false, Ordering::SeqCst) {
                panic!("injected midi output failure");
            }
            Ok(())
        }
    }

    #[test]
    fn realtime_priority_request_never_breaks_the_thread() {
        let mock = MockMidi::new();
        let options = SpawnOptions {
            rt_priority: Some(10),
        };
        let sched =
            Scheduler::spawn_with(mock.clone(), MonotonicClock::new(), fast(), options).unwrap();
        // without RLIMIT_RTPRIO / CAP_SYS_NICE the kernel says EPERM; either way the thread runs
        assert!(matches!(
            sched.rt_status(),
            RtStatus::Enabled | RtStatus::Denied(_)
        ));
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    #[test]
    fn default_spawn_does_not_request_realtime() {
        let sched =
            Scheduler::spawn(MockMidi::new(), MonotonicClock::new(), Config::default()).unwrap();
        assert_eq!(sched.rt_status(), RtStatus::NotRequested);
    }

    #[test]
    fn rt_thread_panic_still_releases_notes() {
        let mock = MockMidi::new();
        let trigger = Arc::new(AtomicBool::new(false));
        let out = PanickingMidi {
            inner: mock.clone(),
            trigger: trigger.clone(),
        };
        let sched = Scheduler::spawn(out, MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        trigger.store(true, Ordering::SeqCst);
        // the state channel disconnects when the thread ends (here: by unwinding)
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if sched.states().recv_timeout(left) == Err(RecvTimeoutError::Disconnected) {
                break;
            }
            assert!(Instant::now() < deadline, "thread did not panic");
        }
        assert!(!trigger.load(Ordering::SeqCst), "failure was not injected");
        finishes_in_time(move || drop(sched));
        let msgs = mock.messages();
        assert_eq!(count(&msgs, 0x90), count(&msgs, 0x80));
        assert_eq!(msgs.last(), Some(&vec![0xB0, 123, 0]));
    }

    fn assert_balanced_and_silenced(msgs: &[Vec<u8>]) {
        assert_eq!(count(msgs, 0x90), count(msgs, 0x80));
        assert_eq!(msgs.last(), Some(&vec![0xB0, 123, 0]));
    }

    #[test]
    fn shutdown_command_while_playing_releases_notes() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched.send(Cmd::Shutdown).unwrap();
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    #[test]
    fn restart_while_playing_releases_previous_notes() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing && s.bar == 1);
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    #[test]
    fn panic_command_silences_notes_and_playback_continues() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched.send(Cmd::Panic).unwrap();
        let st = wait_state(&sched, |s| s.bar == 1);
        assert!(st.playing);
        assert!(mock.messages().contains(&vec![0xB0, 123, 0]));
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    fn other_chords() -> Vec<Vec<Note>> {
        [[50, 54, 57], [52, 55, 59]]
            .iter()
            .map(|c| c.iter().map(|&n| Note::new(n).unwrap()).collect())
            .collect()
    }

    fn wait_message(mock: &MockMidi, msg: &[u8]) {
        let deadline = Instant::now() + TIMEOUT;
        while !mock.messages().iter().any(|m| m == msg) {
            assert!(Instant::now() < deadline, "message {msg:?} never sent");
            std::thread::yield_now();
        }
    }

    #[test]
    fn immediate_replace_swaps_the_sounding_chord_and_keeps_notes_balanced() {
        let mock = MockMidi::new();
        // 60 BPM: the 4 s bar leaves plenty of time before the gate
        let config = Config {
            bpm: 60.0,
            ..Config::default()
        };
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), config).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched
            .send(Cmd::Replace {
                chords: other_chords(),
                when: ApplyAt::Immediate,
            })
            .unwrap();
        wait_message(&mock, &[0x90, 50, 100]);
        let msgs = mock.messages();
        for note in [60, 64, 67] {
            let off = msgs.iter().position(|m| m == &vec![0x80, note, 0]).unwrap();
            let on = msgs.iter().position(|m| m == &vec![0x90, 50, 100]).unwrap();
            assert!(off < on, "old note {note} must be released before the swap");
        }
        sched.send(Cmd::Stop).unwrap();
        wait_state(&sched, |s| !s.playing);
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    #[test]
    fn next_bar_replace_is_reported_pending_then_plays_at_the_boundary() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched
            .send(Cmd::Replace {
                chords: other_chords(),
                when: ApplyAt::NextBar,
            })
            .unwrap();
        wait_state(&sched, |s| s.pending_replace);
        wait_state(&sched, |s| !s.pending_replace);
        wait_message(&mock, &[0x90, 50, 100]);
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    #[test]
    fn next_sequence_replace_is_reported_pending_then_plays_from_its_first_chord() {
        let mock = MockMidi::new();
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), fast()).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched
            .send(Cmd::Replace {
                chords: other_chords(),
                when: ApplyAt::NextSequence,
            })
            .unwrap();
        wait_state(&sched, |s| s.pending_replace);
        let s = wait_state(&sched, |s| !s.pending_replace);
        assert_eq!(s.chord_index, 0);
        wait_message(&mock, &[0x90, 50, 100]);
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    #[test]
    fn drop_with_a_queued_replace_releases_notes() {
        let mock = MockMidi::new();
        let config = Config {
            bpm: 60.0,
            ..Config::default()
        };
        let sched = Scheduler::spawn(mock.clone(), MonotonicClock::new(), config).unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched
            .send(Cmd::Replace {
                chords: other_chords(),
                when: ApplyAt::NextBar,
            })
            .unwrap();
        wait_state(&sched, |s| s.pending_replace);
        finishes_in_time(move || drop(sched));
        assert_balanced_and_silenced(&mock.messages());
    }

    /// Two mock ports with notes already sounding on both (as if left by an earlier user of
    /// the outputs), routes (0,0) and (1,1); the engine plays through `main`.
    fn seeded_two_ports() -> (Outputs, MockMidi, MockMidi) {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let mut outputs = Outputs::pad_bass(a.clone(), b.clone());
        outputs.note_on(Route::new(0, 0), 40, 90).unwrap();
        outputs.note_on(Route::new(1, 1), 28, 90).unwrap();
        (outputs, a, b)
    }

    const TWO_ROUTES: [Route; 2] = [Route::new(0, 0), Route::new(1, 1)];

    fn assert_port_silenced(msgs: &[Vec<u8>]) {
        assert_eq!(count(msgs, 0x90), count(msgs, 0x80));
        assert!(msgs
            .last()
            .is_some_and(|m| m[0] & 0xF0 == 0xB0 && m[1] == 123));
    }

    #[test]
    fn spawn_multi_rejects_invalid_routes() {
        for routes in [
            vec![],
            vec![Route::new(0, 0), Route::new(0, 0)],
            vec![Route::new(2, 0)],
            vec![Route::new(0, 16)],
        ] {
            let (outputs, _, _) = seeded_two_ports();
            let err = Scheduler::spawn_multi(
                outputs,
                MonotonicClock::new(),
                fast(),
                SpawnOptions::default(),
                &routes,
            )
            .err()
            .unwrap_or_else(|| panic!("{routes:?} should be rejected"));
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn spawn_multi_sends_cc123_on_every_port_and_route_channel_first() {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let outputs = Outputs::pad_bass(a.clone(), b.clone());
        let sched = Scheduler::spawn_multi(
            outputs,
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &[Route::new(0, 0), Route::new(0, 4), Route::new(1, 1)],
        )
        .unwrap();
        wait_state(&sched, |_| true);
        finishes_in_time(move || sched.shutdown());
        let (ma, mb) = (a.messages(), b.messages());
        assert_eq!(&ma[..2], &[vec![0xB0, 123, 0], vec![0xB4, 123, 0]]);
        assert_eq!(mb.first(), Some(&vec![0xB1, 123, 0]));
    }

    #[test]
    fn spawn_multi_plays_through_the_first_route() {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let outputs = Outputs::pad_bass(a.clone(), b.clone());
        let sched = Scheduler::spawn_multi(
            outputs,
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &[Route::new(1, 3), Route::new(0, 0)],
        )
        .unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        assert!(b.messages().contains(&vec![0x93, 60, 100]));
        assert_eq!(count(&a.messages(), 0x90), 0, "port 0 must stay silent");
        finishes_in_time(move || drop(sched));
        let mb = b.messages();
        assert_eq!(count(&mb, 0x90), count(&mb, 0x80));
        assert!(mb.contains(&vec![0x83, 60, 0]));
    }

    #[test]
    fn panic_command_silences_every_port() {
        let (outputs, a, b) = seeded_two_ports();
        let sched = Scheduler::spawn_multi(
            outputs,
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &TWO_ROUTES,
        )
        .unwrap();
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        wait_state(&sched, |s| s.playing);
        sched.send(Cmd::Panic).unwrap();
        wait_message(&a, &[0x80, 40, 0]);
        wait_message(&b, &[0x81, 28, 0]);
        finishes_in_time(move || drop(sched));
    }

    #[test]
    fn stop_shutdown_and_drop_silence_every_port() {
        for how in ["stop", "shutdown", "drop"] {
            let (outputs, a, b) = seeded_two_ports();
            let sched = Scheduler::spawn_multi(
                outputs,
                MonotonicClock::new(),
                fast(),
                SpawnOptions::default(),
                &TWO_ROUTES,
            )
            .unwrap();
            sched.send(Cmd::Start { chords: chords() }).unwrap();
            wait_state(&sched, |s| s.playing);
            match how {
                "stop" => {
                    sched.send(Cmd::Stop).unwrap();
                    wait_state(&sched, |s| !s.playing);
                    assert!(a.messages().contains(&vec![0x80, 40, 0]), "{how}");
                    assert!(b.messages().contains(&vec![0x81, 28, 0]), "{how}");
                }
                "shutdown" => sched.send(Cmd::Shutdown).unwrap(),
                _ => {}
            }
            finishes_in_time(move || drop(sched));
            assert_port_silenced(&a.messages());
            assert_port_silenced(&b.messages());
            assert!(b.messages().contains(&vec![0x81, 28, 0]), "{how}");
        }
    }

    #[test]
    fn rt_thread_panic_silences_every_port() {
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let trigger = Arc::new(AtomicBool::new(false));
        let mut outputs = Outputs::new();
        outputs.push(a.clone());
        outputs.push(PanickingMidi {
            inner: b.clone(),
            trigger: trigger.clone(),
        });
        outputs.note_on(Route::new(0, 0), 40, 90).unwrap();
        // the engine plays on port 1, whose output will panic on the first NOTE ON
        let sched = Scheduler::spawn_multi(
            outputs,
            MonotonicClock::new(),
            Config {
                bpm: 60.0,
                ..Config::default()
            },
            SpawnOptions::default(),
            &[Route::new(1, 0), Route::new(0, 0)],
        )
        .unwrap();
        wait_state(&sched, |_| true);
        trigger.store(true, Ordering::SeqCst);
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        let deadline = Instant::now() + TIMEOUT;
        while sched.states().recv_timeout(TIMEOUT) != Err(RecvTimeoutError::Disconnected) {
            assert!(Instant::now() < deadline, "thread did not panic");
        }
        finishes_in_time(move || drop(sched));
        assert!(a.messages().contains(&vec![0x80, 40, 0]));
        let mb = b.messages();
        assert_eq!(count(&mb, 0x90), count(&mb, 0x80));
        assert!(count(&mb, 0x90) > 0, "the failure must come from a NOTE ON");
        assert_port_silenced(&a.messages());
        assert_port_silenced(&mb);
    }

    fn wait_parts(s: &Scheduler, pred: impl Fn(&PartsState) -> bool) -> PartsState {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let st = s
                .part_states()
                .recv_timeout(left)
                .expect("expected parts state before timeout");
            if pred(&st) {
                return st;
            }
        }
    }

    fn pad_and_drone() -> Cmd {
        use impro_core::{BassConfig, ChordStep, ChordType, Key, PadConfig, PitchClass, Scale};

        use crate::{ChordBars, PartSpec, Progression};
        Cmd::StartParts {
            parts: vec![
                PartSpec::pad(PadConfig::default()),
                PartSpec::bass(BassConfig::default()),
            ],
            progression: Progression {
                key: Key::new(PitchClass::C, Scale::Major),
                steps: vec![ChordStep {
                    degree: 0,
                    chord_type: ChordType::Triad,
                }],
            },
            chord_bars: ChordBars::One,
        }
    }

    #[test]
    fn parts_play_on_two_ports_follow_live_commands_and_report_their_state() {
        use crate::PartId;
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let sched = Scheduler::spawn_multi(
            Outputs::pad_bass(a.clone(), b.clone()),
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &TWO_ROUTES,
        )
        .unwrap();
        assert!(wait_parts(&sched, |_| true).parts.is_empty());
        sched.send(pad_and_drone()).unwrap();
        let st = wait_parts(&sched, |s| s.parts.len() == 2);
        assert!(!st.parts[0].muted);
        wait_message(&a, &[0x90, 48, 100]);
        wait_message(&b, &[0x91, 36, 100]);

        sched
            .send(Cmd::SetMute {
                part: PartId::Bass,
                muted: true,
            })
            .unwrap();
        wait_parts(&sched, |s| s.parts.len() == 2 && s.parts[1].muted);
        wait_message(&b, &[0x81, 36, 0]);

        // a route on a missing port is refused, a valid one moves the part (unmuted: it sounds)
        let bad = Cmd::SetRoute {
            part: PartId::Bass,
            route: Route::new(9, 0),
        };
        sched.send(bad).unwrap();
        assert_eq!(wait_parts(&sched, |s| s.rejected == 1).parts.len(), 2);
        sched
            .send(Cmd::SetMute {
                part: PartId::Bass,
                muted: false,
            })
            .unwrap();
        sched
            .send(Cmd::SetRoute {
                part: PartId::Bass,
                route: Route::new(0, 5),
            })
            .unwrap();
        wait_message(&a, &[0x95, 36, 100]);
        wait_parts(&sched, |s| {
            s.parts.len() == 2 && s.parts[1].route == Route::new(0, 5)
        });

        sched.send(Cmd::Stop).unwrap();
        wait_state(&sched, |s| !s.playing);
        finishes_in_time(move || drop(sched));
        assert_port_silenced(&a.messages());
        assert_port_silenced(&b.messages());
    }

    fn pad_bass_arp_start() -> Cmd {
        use impro_core::Scale;
        use impro_core::{ArpConfig, BassConfig, ChordStep, ChordType, Key, PadConfig, PitchClass};

        use crate::{ChordBars, PartSpec, Progression};
        Cmd::StartParts {
            parts: vec![
                PartSpec::pad(PadConfig::default()),
                PartSpec::bass(BassConfig::default()),
                PartSpec::arp(ArpConfig::default()),
            ],
            progression: Progression {
                key: Key::new(PitchClass::C, Scale::Major),
                steps: vec![ChordStep {
                    degree: 0,
                    chord_type: ChordType::Triad,
                }],
            },
            chord_bars: ChordBars::One,
        }
    }

    #[test]
    fn arp_plays_on_the_third_port_and_two_ports_refuse_it() {
        use crate::{ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};
        let (a, b, c) = (MockMidi::new(), MockMidi::new(), MockMidi::new());
        let sched = Scheduler::spawn_multi(
            Outputs::pad_bass_arp(a.clone(), b.clone(), c.clone()),
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE],
        )
        .unwrap();
        sched.send(pad_bass_arp_start()).unwrap();
        assert_eq!(wait_parts(&sched, |s| s.parts.len() == 3).rejected, 0);
        wait_message(&a, &[0x90, 48, 100]);
        wait_message(&b, &[0x91, 36, 100]);
        // C, E, G, C, ... one note per sixteenth on channel 3
        wait_message(&c, &[0x92, 60, 100]);
        wait_message(&c, &[0x92, 64, 100]);
        wait_message(&c, &[0x92, 67, 100]);
        sched.send(Cmd::Stop).unwrap();
        wait_state(&sched, |s| !s.playing);
        finishes_in_time(move || drop(sched));
        for mock in [&a, &b, &c] {
            assert_port_silenced(&mock.messages());
        }
        assert!(!c
            .messages()
            .iter()
            .any(|m| m[0] & 0xF0 == 0x90 && m[0] != 0x92));

        // the same plan on two ports: the route of the Arp has no port, so it is refused
        let (a, b) = (MockMidi::new(), MockMidi::new());
        let sched = Scheduler::spawn_multi(
            Outputs::pad_bass(a.clone(), b.clone()),
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &TWO_ROUTES,
        )
        .unwrap();
        sched.send(pad_bass_arp_start()).unwrap();
        let st = wait_parts(&sched, |s| s.rejected == 1);
        assert!(st.parts.is_empty());
        finishes_in_time(move || drop(sched));
        assert_eq!(count(&a.messages(), 0x90) + count(&b.messages(), 0x91), 0);
    }

    fn four_ports() -> (Outputs, [MockMidi; 4]) {
        let m = [
            MockMidi::new(),
            MockMidi::new(),
            MockMidi::new(),
            MockMidi::new(),
        ];
        let o = Outputs::pad_bass_arp_sync(m[0].clone(), m[1].clone(), m[2].clone(), m[3].clone());
        (o, m)
    }

    fn spawn_four(o: Outputs) -> Scheduler {
        use crate::{ARP_ROUTE, BASS_ROUTE, PAD_ROUTE};
        Scheduler::spawn_multi(
            o,
            MonotonicClock::new(),
            fast(),
            SpawnOptions::default(),
            &[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE],
        )
        .unwrap()
    }

    fn wait_sync(s: &Scheduler, pred: impl Fn(&SyncState) -> bool) -> SyncState {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let st = s
                .sync_states()
                .recv_timeout(left)
                .expect("expected sync state before timeout");
            if pred(&st) {
                return st;
            }
        }
    }

    #[test]
    fn the_clock_runs_on_the_sync_port_only_and_stops_with_the_playback() {
        let (o, m) = four_ports();
        let sched = spawn_four(o);
        assert!(!wait_sync(&sched, |_| true).enabled(), "off by default");
        sched
            .send(Cmd::SetSync(SyncConfig {
                enabled: true,
                ..SyncConfig::default()
            }))
            .unwrap();
        wait_sync(&sched, |s| s.enabled());
        sched.send(pad_bass_arp_start()).unwrap();
        wait_sync(&sched, |s| s.running.contains(crate::SYNC_PORT));
        wait_message(&m[3], &[0xF8]);
        sched.send(Cmd::Panic).unwrap();
        sched.send(Cmd::Stop).unwrap();
        wait_sync(&sched, |s| s.running.is_empty());
        wait_state(&sched, |s| !s.playing);
        finishes_in_time(move || drop(sched));

        let sync = m[3].messages();
        assert_eq!(sync.first(), Some(&vec![0xFA]));
        assert_eq!(sync.last(), Some(&vec![0xFC]));
        assert_eq!(count(&sync, 0xFA), 1);
        assert_eq!(count(&sync, 0xFC), 1, "Stop once, not again on drop");
        assert!(sync[1..sync.len() - 1].iter().all(|b| b == &vec![0xF8]));
        assert!(sync.len() >= 3);
        // the note ports got no real-time byte at all
        for port in &m[..3] {
            assert!(port.messages().iter().all(|b| b[0] < 0xF8));
        }
    }

    #[test]
    fn dropping_the_scheduler_while_the_clock_runs_sends_stop() {
        let (o, m) = four_ports();
        let sched = spawn_four(o);
        sched
            .send(Cmd::SetSync(SyncConfig {
                enabled: true,
                ..SyncConfig::default()
            }))
            .unwrap();
        sched.send(pad_bass_arp_start()).unwrap();
        wait_message(&m[3], &[0xF8]);
        finishes_in_time(move || drop(sched));
        let sync = m[3].messages();
        assert_eq!(sync.last(), Some(&vec![0xFC]));
        assert!(sync.iter().all(|b| b.len() == 1 && b[0] >= 0xF8));
    }

    #[test]
    fn sync_targets_without_an_output_are_dropped_or_the_command_is_refused() {
        let (o, _m) = four_ports();
        let mut engine = Engine::new(fast());
        let mut o = o;
        let mut targets = crate::PortSet::new();
        targets.insert(3);
        targets.insert(9);
        let cfg = SyncConfig {
            enabled: true,
            targets,
        };
        let Some(Cmd::SetSync(kept)) = admit(&mut engine, &mut o, Cmd::SetSync(cfg)) else {
            panic!("a clock with one existing target is admitted");
        };
        assert_eq!(kept.targets.iter().collect::<Vec<_>>(), vec![3]);

        let none = SyncConfig {
            enabled: true,
            targets: crate::PortSet::single(9),
        };
        assert_eq!(admit(&mut engine, &mut o, Cmd::SetSync(none)), None);
        assert_eq!(engine.parts_state().rejected, 1);
        // disabling needs no target
        let disabled = SyncConfig {
            enabled: false,
            targets: crate::PortSet::single(9),
        };
        assert!(admit(&mut engine, &mut o, Cmd::SetSync(disabled)).is_some());
    }

    #[test]
    fn a_part_cannot_be_routed_to_the_sync_port() {
        use crate::{Route, ARP_ROUTE};
        let (o, _m) = four_ports();
        let sched = spawn_four(o);
        sched.send(pad_bass_arp_start()).unwrap();
        wait_parts(&sched, |s| s.parts.len() == 3);
        sched
            .send(Cmd::SetRoute {
                part: crate::PartId::Arp,
                route: Route::new(3, 2),
            })
            .unwrap();
        let st = wait_parts(&sched, |s| s.rejected == 1);
        assert_eq!(st.parts.len(), 3);
        let arp = st
            .parts
            .iter()
            .find(|p| p.id == crate::PartId::Arp)
            .unwrap();
        assert_eq!(arp.route, ARP_ROUTE);
        finishes_in_time(move || drop(sched));
    }

    type Stamps = Arc<Mutex<Vec<(Duration, [u8; 3])>>>;

    /// Records the time (same origin as the scheduler's clock) at which every message is sent.
    struct StampedMidi {
        clock: MonotonicClock,
        log: Stamps,
    }

    impl MidiOut for StampedMidi {
        fn send(&mut self, msg: &[u8]) -> Result<(), MidiError> {
            let at = self.clock.now();
            let msg = <[u8; 3]>::try_from(msg).map_err(|e| MidiError(e.to_string()))?;
            self.log.lock().unwrap().push((at, msg));
            Ok(())
        }
    }

    /// Monotonic clock that remembers its first reading after `armed` is set: that is the value
    /// the thread passes to `Engine::handle` for `Cmd::Start`, i.e. the anchor of the timeline.
    struct AnchorClock {
        inner: MonotonicClock,
        armed: Arc<AtomicBool>,
        anchor: Arc<AtomicU64>,
    }

    impl Clock for AnchorClock {
        fn now(&self) -> Duration {
            let t = self.inner.now();
            if self.armed.load(Ordering::Relaxed) && self.armed.swap(false, Ordering::SeqCst) {
                self.anchor.store(t.as_nanos() as u64, Ordering::SeqCst);
            }
            t
        }
    }

    fn percentile(sorted: &[i64], p: f64) -> i64 {
        let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
        sorted[rank.clamp(1, sorted.len()) - 1]
    }

    /// Measures the deviation of the actual send time from the planned time (`Timed::at`) on the
    /// real clock. Slow (60 s), so ignored; run:
    /// `cargo test -p midi --release -- --ignored jitter --nocapture`.
    #[test]
    #[ignore = "takes 60 s; measures real-time jitter"]
    fn jitter_of_scheduler_on_real_clock() {
        const BPM: f64 = 400.0; // highest tempo: most events per second of test
        const BARS: u64 = 100; // 100 bars * 0.6 s = 60 s
        const P99_LIMIT: Duration = Duration::from_millis(1);
        const MAX_LIMIT: Duration = Duration::from_millis(3);
        let config = Config {
            bpm: BPM,
            ..Config::default()
        };

        let clock = MonotonicClock::new();
        let log = Arc::new(Mutex::new(Vec::with_capacity(4096)));
        let armed = Arc::new(AtomicBool::new(false));
        let anchor = Arc::new(AtomicU64::new(0));
        let out = StampedMidi {
            clock,
            log: log.clone(),
        };
        let clk = AnchorClock {
            inner: clock,
            armed: armed.clone(),
            anchor: anchor.clone(),
        };
        // IMPRO_RT_PRIO=<1-99> additionally requests SCHED_FIFO for the thread
        let rt_priority = std::env::var("IMPRO_RT_PRIO")
            .ok()
            .and_then(|v| v.parse().ok());
        let sched = Scheduler::spawn_with(out, clk, config, SpawnOptions { rt_priority }).unwrap();
        let rt_status = sched.rt_status();
        wait_state(&sched, |_| true);

        armed.store(true, Ordering::SeqCst);
        sched.send(Cmd::Start { chords: chords() }).unwrap();
        let started = Instant::now();
        let deadline = started + Duration::from_secs(120);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let st = sched.states().recv_timeout(left).expect("state in time");
            if st.bar >= BARS {
                break;
            }
        }
        let elapsed = started.elapsed();
        finishes_in_time(move || drop(sched));

        assert!(!armed.load(Ordering::SeqCst), "anchor was not captured");
        let anchor = Duration::from_nanos(anchor.load(Ordering::SeqCst));

        // the same timeline computed offline by a pure engine started at the same instant
        let end = anchor + bar_duration(BPM) * BARS as u32;
        let mut engine = Engine::new(config);
        let mut planned = engine.handle(anchor, Cmd::Start { chords: chords() });
        while let Some(d) = engine.next_deadline() {
            if d > end {
                break;
            }
            planned.extend(engine.poll(d));
        }
        let log = log.lock().unwrap();
        // log[0] is the CC 123 sent at thread start
        let actual = &log[1..];
        assert!(actual.len() >= planned.len());

        let mut dev = Vec::new();
        for (ev, (sent, msg)) in planned.iter().zip(actual) {
            let expected = match ev.action {
                Action::NoteOn { note, velocity, .. } => [0x90, note, velocity],
                Action::NoteOff { note, .. } => [0x80, note, 0],
                Action::AllNotesOff { .. }
                | Action::ChannelNotesOff { .. }
                | Action::Realtime { .. } => unreachable!(),
            };
            assert_eq!(*msg, expected, "message order differs from the plan");
            dev.push(sent.as_nanos() as i64 - ev.at.as_nanos() as i64);
        }
        dev.sort_unstable();
        let us = |ns: i64| ns as f64 / 1000.0;
        let (min, p50, p99, max) = (
            dev[0],
            percentile(&dev, 50.0),
            percentile(&dev, 99.0),
            *dev.last().unwrap(),
        );
        println!(
            "jitter: {} bpm, {} messages in {:.1} s, rt {:?}; deviation from plan (us): \
             min {:.1}  p50 {:.1}  p99 {:.1}  max {:.1}",
            BPM,
            dev.len(),
            elapsed.as_secs_f64(),
            rt_status,
            us(min),
            us(p50),
            us(p99),
            us(max)
        );
        assert!(min >= 0, "message sent before its planned time");
        assert!(p99 < P99_LIMIT.as_nanos() as i64, "p99 over target");
        assert!(max < MAX_LIMIT.as_nanos() as i64, "max over target");
    }
}
