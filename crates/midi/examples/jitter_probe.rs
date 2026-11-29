//! End-to-end MIDI delivery jitter probe (research tool).
//!
//! Sends chords on a fixed grid through a virtual ALSA-seq port and timestamps their arrival in a
//! receiver process, so the whole path (sender -> ALSA-seq [-> PipeWire bridge] -> receiver) is measured.
//!
//! ```text
//! jitter_probe [--send midir|queue] [--recv alsa|pw] [--period-ms 125] [--chords 240]
//!              [--notes 3] [--load N] [--rt none|fifo:P|rtkit:P] [--label TEXT]
//! ```
//!
//! * `--send midir`: like the scheduler: sleep, then spin the last 300 us, send "now" with `midir`.
//! * `--send queue`: events are pushed 100 ms ahead into an ALSA-seq queue with an absolute real-time
//!   timestamp (crate `alsa`); the kernel timer delivers them.
//! * `--recv alsa`: `aseqdump` subscribes directly to the port (no PipeWire).
//! * `--recv pw`: `pw-mididump` linked to the PipeWire `Midi-Bridge` port; besides the arrival time
//!   the in-stream event time (`sec:`) is evaluated too.
//! * `--load N`: N `yes` processes for the duration of the run (killed at the end).
//! * `--rt`: priority of the sending thread: `fifo:P` directly (`sched_setscheduler`), `rtkit:P`
//!   through `org.freedesktop.RealtimeKit1` (needs `busctl`).
//!
//! Clock: `CLOCK_MONOTONIC` (`Instant`) for send and arrival. Arrival is stamped when the receiver's
//! stdout line is read, so it includes the receiver's own wakeup (about 0.1 ms).

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use alsa::seq::{
    Addr, ClientIter, EvNote, Event, EventType, PortCap, PortInfo, PortSubscribe, PortType, Seq,
};
use alsa::Direction;
use midir::os::unix::VirtualOutput;
use midir::{MidiOutput, MidiOutputConnection};

const CLIENT: &str = "jitterprobe";
const PORT: &str = "out";
const BASE_NOTE: u8 = 60;
const LOOKAHEAD: Duration = Duration::from_millis(100);
const SPIN: Duration = Duration::from_micros(300);
const WARMUP_CHORDS: usize = 8;

#[derive(Clone, Copy, PartialEq)]
enum SendKind {
    Midir,
    Queue,
}

#[derive(Clone, Copy, PartialEq)]
enum RecvKind {
    Alsa,
    Kernel,
    Pw,
}

#[derive(Clone, Copy)]
enum Rt {
    None,
    Fifo(u8),
    Rtkit(u8),
}

struct Opts {
    send: SendKind,
    recv: RecvKind,
    period: Duration,
    chords: usize,
    notes: usize,
    load: usize,
    rt: Rt,
    label: String,
}

fn parse<T: std::str::FromStr>(s: &str) -> Result<T, String> {
    s.parse().map_err(|_| format!("bad number {s}"))
}

fn parse_args() -> Result<Opts, String> {
    let mut o = Opts {
        send: SendKind::Midir,
        recv: RecvKind::Alsa,
        period: Duration::from_millis(125),
        chords: 240,
        notes: 3,
        load: 0,
        rt: Rt::None,
        label: String::new(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let val = args.next().ok_or(format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--send" => {
                o.send = match val.as_str() {
                    "midir" => SendKind::Midir,
                    "queue" => SendKind::Queue,
                    v => return Err(format!("--send {v}?")),
                }
            }
            "--recv" => {
                o.recv = match val.as_str() {
                    "alsa" => RecvKind::Alsa,
                    "kernel" => RecvKind::Kernel,
                    "pw" => RecvKind::Pw,
                    v => return Err(format!("--recv {v}?")),
                }
            }
            "--period-ms" => o.period = Duration::from_secs_f64(parse::<f64>(&val)? / 1000.0),
            "--chords" => o.chords = parse(&val)?,
            "--notes" => o.notes = parse(&val)?,
            "--load" => o.load = parse(&val)?,
            "--label" => o.label = val,
            "--rt" => {
                o.rt = match val.split_once(':') {
                    None if val == "none" => Rt::None,
                    Some(("fifo", p)) => Rt::Fifo(parse(p)?),
                    Some(("rtkit", p)) => Rt::Rtkit(parse(p)?),
                    _ => return Err(format!("--rt {val}?")),
                }
            }
            _ => return Err(format!("unknown flag {flag}")),
        }
    }
    if o.chords <= WARMUP_CHORDS || o.notes == 0 || o.notes > 8 {
        return Err("need chords > 8 and 1..=8 notes".into());
    }
    Ok(o)
}

/// One Note On seen by the receiver.
struct Arrival {
    at: Duration,
    velocity: u8,
    /// `pw-mididump` only: in-stream event time in seconds.
    stream_sec: Option<f64>,
}

fn velocity_in(line: &str) -> Option<u8> {
    line.split("velocity")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn parse_line(line: &str) -> Option<(u8, Option<f64>)> {
    if line.contains("Note on") {
        return Some((velocity_in(line)?, None));
    }
    if line.contains("Note On") {
        let sec = line
            .split("sec:")
            .nth(1)?
            .split_whitespace()
            .next()?
            .replace(',', ".")
            .parse()
            .ok()?;
        return Some((velocity_in(line)?, Some(sec)));
    }
    None
}

fn command_lines(program: &str, args: &[&str]) -> Vec<String> {
    Command::new(program)
        .args(args)
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn apply_rt(rt: Rt) -> String {
    match rt {
        Rt::None => "none".into(),
        Rt::Fifo(p) => {
            let param = libc::sched_param {
                sched_priority: i32::from(p),
            };
            // SAFETY: valid sched_param, pid 0 = calling thread.
            let rc = unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &param) };
            if rc == 0 {
                format!("fifo:{p} ok")
            } else {
                format!("fifo:{p} denied ({})", std::io::Error::last_os_error())
            }
        }
        Rt::Rtkit(p) => {
            // rtkit refuses processes without a finite RLIMIT_RTTIME
            let lim = libc::rlimit {
                rlim_cur: 200_000,
                rlim_max: 200_000,
            };
            // SAFETY: valid rlimit struct.
            unsafe { libc::setrlimit(libc::RLIMIT_RTTIME, &lim) };
            // SAFETY: gettid has no preconditions.
            let tid = unsafe { libc::syscall(libc::SYS_gettid) }.to_string();
            let out = Command::new("busctl")
                .args([
                    "--system",
                    "call",
                    "org.freedesktop.RealtimeKit1",
                    "/org/freedesktop/RealtimeKit1",
                    "org.freedesktop.RealtimeKit1",
                    // rtkit checks that the thread belongs to the *calling* process, so a `busctl`
                    // subprocess has to name our pid explicitly
                    "MakeThreadRealtimeWithPID",
                    "ttu",
                    &std::process::id().to_string(),
                    &tid,
                    &p.to_string(),
                ])
                .output();
            // SAFETY: querying the calling thread.
            let policy = unsafe { libc::sched_getscheduler(0) };
            match out {
                Ok(o) if o.status.success() => format!("rtkit:{p} ok (policy {policy})"),
                Ok(o) => format!(
                    "rtkit:{p} denied (policy {policy}): {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
                Err(e) => format!("rtkit:{p} busctl failed: {e}"),
            }
        }
    }
}

/// CPU hogs, killed on drop.
struct Load(Vec<Child>);

impl Load {
    fn start(n: usize) -> Self {
        Self(
            (0..n)
                .filter_map(|_| {
                    Command::new("yes")
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .ok()
                })
                .collect(),
        )
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

struct Receiver {
    child: Option<Child>,
    arrivals: mpsc::Receiver<Arrival>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// In-process ALSA-seq receiver whose events are stamped by the kernel at delivery (port
/// timestamping on a real-time queue), so receiver scheduling noise is excluded.
fn spawn_kernel_receiver(base: Instant) -> Result<Receiver, String> {
    let e = |e: alsa::Error| e.to_string();
    let seq = Seq::open(None, None, false).map_err(e)?;
    seq.set_client_name(c"jitterprobe-rx").map_err(e)?;
    let queue = seq.alloc_named_queue(c"jitterprobe-rx").map_err(e)?;
    let info = PortInfo::empty().map_err(e)?;
    info.set_capability(PortCap::WRITE | PortCap::SUBS_WRITE);
    info.set_type(PortType::MIDI_GENERIC | PortType::APPLICATION);
    info.set_timestamping(true);
    info.set_timestamp_real(true);
    info.set_timestamp_queue(queue);
    seq.create_port(&info).map_err(e)?;
    seq.control_queue(queue, EventType::Start, 0, None)
        .map_err(e)?;
    seq.drain_output().map_err(e)?;
    let origin = Instant::now();
    let queue_zero = seq.get_queue_status(queue).map_err(e)?.get_real_time();

    let sender = ClientIter::new(&seq)
        .find(|c| c.get_name() == Ok(CLIENT))
        .ok_or("sender client not found")?;
    let sub = PortSubscribe::empty().map_err(e)?;
    sub.set_sender(Addr {
        client: sender.get_client(),
        port: 0,
    });
    sub.set_dest(Addr {
        client: seq.client_id().map_err(e)?,
        port: info.get_port(),
    });
    seq.subscribe_port(&sub).map_err(e)?;

    let (tx, arrivals) = mpsc::channel();
    thread::spawn(move || {
        let mut input = seq.input();
        while let Ok(ev) = input.event_input() {
            if ev.get_type() != EventType::Noteon {
                continue;
            }
            let (Some(note), Some(t)) = (ev.get_data::<EvNote>(), ev.get_time()) else {
                continue;
            };
            let at = origin.saturating_duration_since(base) + t.saturating_sub(queue_zero);
            let _ = tx.send(Arrival {
                at,
                velocity: note.velocity,
                stream_sec: None,
            });
        }
    });
    Ok(Receiver {
        child: None,
        arrivals,
    })
}

fn spawn_receiver(kind: RecvKind, base: Instant) -> Result<Receiver, String> {
    let before: BTreeSet<String> = command_lines("pw-link", &["-i"]).into_iter().collect();
    let mut cmd = Command::new("stdbuf");
    cmd.arg("-oL");
    match kind {
        RecvKind::Alsa => cmd.args(["aseqdump", "-p", CLIENT]),
        RecvKind::Kernel => return spawn_kernel_receiver(base),
        RecvKind::Pw => cmd.arg("pw-mididump"),
    };
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("receiver: {e}"))?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, arrivals) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let at = base.elapsed();
            if let Some((velocity, stream_sec)) = parse_line(&line) {
                let _ = tx.send(Arrival {
                    at,
                    velocity,
                    stream_sec,
                });
            }
        }
    });
    let rx = Receiver {
        child: Some(child),
        arrivals,
    };
    if kind == RecvKind::Pw {
        // wait for the new input port of pw-mididump and for the bridge port, then link them
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let inputs = command_lines("pw-link", &["-i"]);
            let outputs = command_lines("pw-link", &["-o"]);
            let sink = inputs
                .iter()
                .find(|l| l.contains("midi-dump") && !before.contains(*l));
            let src = outputs.iter().find(|l| l.contains(CLIENT));
            if let (Some(sink), Some(src)) = (sink, src) {
                let st = Command::new("pw-link")
                    .args([src.as_str(), sink.as_str()])
                    .status()
                    .map_err(|e| e.to_string())?;
                if !st.success() {
                    return Err("pw-link failed".into());
                }
                break;
            }
            if Instant::now() > deadline {
                return Err("bridge or midi-dump port did not appear".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        thread::sleep(Duration::from_millis(300));
    } else {
        thread::sleep(Duration::from_millis(400));
    }
    Ok(rx)
}

/// Sleeps, then spins the last `SPIN`, like the scheduler's wait.
fn wait_until(target: Instant) {
    let now = Instant::now();
    if target > now + SPIN {
        thread::sleep(target - now - SPIN);
    }
    while Instant::now() < target {
        std::hint::spin_loop();
    }
}

fn velocity_of(chord: usize) -> u8 {
    20 + (chord % 100) as u8
}

/// Sender backends. Both own a virtual output port named `jitterprobe:out`.
enum Out {
    Midir(MidiOutputConnection),
    Queue {
        seq: Seq,
        port: i32,
        queue: i32,
        /// queue real time at `origin`
        queue_zero: Duration,
        origin: Instant,
    },
}

impl Out {
    fn open(kind: SendKind) -> Result<Out, String> {
        match kind {
            SendKind::Midir => {
                let conn = MidiOutput::new(CLIENT)
                    .map_err(|e| e.to_string())?
                    .create_virtual(PORT)
                    .map_err(|e| e.to_string())?;
                Ok(Out::Midir(conn))
            }
            SendKind::Queue => {
                let e = |e: alsa::Error| e.to_string();
                let seq = Seq::open(None, Some(Direction::Playback), false).map_err(e)?;
                seq.set_client_name(c"jitterprobe").map_err(e)?;
                let port = seq
                    .create_simple_port(
                        c"out",
                        PortCap::READ | PortCap::SUBS_READ,
                        PortType::MIDI_GENERIC | PortType::APPLICATION,
                    )
                    .map_err(e)?;
                let queue = seq.alloc_named_queue(c"jitterprobe").map_err(e)?;
                seq.control_queue(queue, EventType::Start, 0, None)
                    .map_err(e)?;
                seq.drain_output().map_err(e)?;
                let origin = Instant::now();
                let queue_zero = seq.get_queue_status(queue).map_err(e)?.get_real_time();
                Ok(Out::Queue {
                    seq,
                    port,
                    queue,
                    queue_zero,
                    origin,
                })
            }
        }
    }
}

/// Plays `chords` chords on the grid `t0 + i * period` (note off at half a period).
/// Returns the send time of each chord's first Note On, relative to `base` (for the queue backend:
/// the scheduled time, which is also what the kernel is asked to deliver at).
fn play(out: &mut Out, o: &Opts, base: Instant, t0: Instant) -> Result<Vec<Duration>, String> {
    let mut actual = Vec::with_capacity(o.chords);
    for i in 0..o.chords {
        let t_on = t0 + o.period * i as u32;
        let t_off = t_on + o.period / 2;
        let vel = velocity_of(i);
        match out {
            Out::Midir(conn) => {
                wait_until(t_on);
                actual.push(Instant::now() - base);
                for n in 0..o.notes {
                    conn.send(&[0x90, BASE_NOTE + 4 * n as u8, vel])
                        .map_err(|e| e.to_string())?;
                }
                wait_until(t_off);
                for n in 0..o.notes {
                    conn.send(&[0x80, BASE_NOTE + 4 * n as u8, 0])
                        .map_err(|e| e.to_string())?;
                }
            }
            Out::Queue {
                seq,
                port,
                queue,
                queue_zero,
                origin,
            } => {
                // push this chord LOOKAHEAD before its time, like a scheduler with a planning horizon
                thread::sleep((t_on - LOOKAHEAD).saturating_duration_since(Instant::now()));
                for (when, kind, v) in [
                    (t_on, EventType::Noteon, vel),
                    (t_off, EventType::Noteoff, 0),
                ] {
                    for n in 0..o.notes {
                        let note = EvNote {
                            channel: 0,
                            note: BASE_NOTE + 4 * n as u8,
                            velocity: v,
                            off_velocity: 0,
                            duration: 0,
                        };
                        let mut ev = Event::new(kind, &note);
                        ev.set_source(*port);
                        ev.set_subs();
                        ev.schedule_real(*queue, false, *queue_zero + (when - *origin));
                        seq.event_output(&mut ev).map_err(|e| e.to_string())?;
                    }
                }
                seq.drain_output().map_err(|e| e.to_string())?;
                actual.push(t_on - base);
            }
        }
    }
    thread::sleep(o.period);
    Ok(actual)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

struct Stats {
    min: f64,
    p50: f64,
    p99: f64,
    max: f64,
}

fn stats(values: &[f64]) -> Stats {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    Stats {
        min: v[0],
        p50: percentile(&v, 50.0),
        p99: percentile(&v, 99.0),
        max: v[v.len() - 1],
    }
}

/// Least-squares line `y = a + b x`; returns residuals of `y`.
fn residuals(x: &[f64], y: &[f64]) -> Vec<f64> {
    let n = x.len() as f64;
    let (mx, my) = (x.iter().sum::<f64>() / n, y.iter().sum::<f64>() / n);
    let sxy: f64 = x.iter().zip(y).map(|(a, b)| (a - mx) * (b - my)).sum();
    let sxx: f64 = x.iter().map(|a| (a - mx) * (a - mx)).sum();
    let b = sxy / sxx;
    x.iter()
        .zip(y)
        .map(|(a, c)| c - (my + b * (a - mx)))
        .collect()
}

/// Quantum settings and the quantum of the running drivers, as one line (empty without PipeWire).
fn pipewire_summary() -> String {
    let meta = |key: &str| {
        command_lines("pw-metadata", &["-n", "settings", "0", key])
            .iter()
            .find_map(|l| {
                l.split("value:'")
                    .nth(1)?
                    .split('\'')
                    .next()
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "?".into())
    };
    let top = command_lines("pw-top", &["-b", "-n", "2"]);
    let drivers: Vec<String> = top
        .iter()
        .rev()
        .take_while(|l| !l.starts_with("S   ID"))
        .filter(|l| l.starts_with("R ") && !l.contains(" + "))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            format!("{}@{}", f.get(2).unwrap_or(&"?"), f.get(3).unwrap_or(&"?"))
        })
        .collect();
    format!(
        "pipewire: quantum {} force-quantum {} running drivers (quantum@rate) {:?}",
        meta("clock.quantum"),
        meta("clock.force-quantum"),
        drivers
    )
}

fn run(o: &Opts) -> Result<(), String> {
    let load_before = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let base = Instant::now();
    let mut out = Out::open(o.send)?;
    let rt = apply_rt(o.rt);
    let receiver = spawn_receiver(o.recv, base)?;
    let load = Load::start(o.load);
    thread::sleep(Duration::from_millis(600));

    let t0 = Instant::now() + Duration::from_millis(600);
    let sent = play(&mut out, o, base, t0)?;
    let pw = if o.recv == RecvKind::Pw {
        pipewire_summary()
    } else {
        String::new()
    };
    drop(load);
    let load_after = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    drop(out);
    thread::sleep(Duration::from_millis(300));

    let arrivals: Vec<Arrival> = receiver.arrivals.try_iter().collect();
    drop(receiver);
    let total = o.chords * o.notes;
    let mut mismatches = 0;
    let (mut lat, mut sched, mut spread) = (Vec::new(), Vec::new(), Vec::new());
    let (mut planned_s, mut stream_s) = (Vec::new(), Vec::new());
    let t0_off = t0 - base;
    for (m, a) in arrivals.iter().take(total).enumerate() {
        let chord = m / o.notes;
        if a.velocity != velocity_of(chord) {
            mismatches += 1;
            continue;
        }
        if chord < WARMUP_CHORDS {
            continue;
        }
        let planned = t0_off + o.period * chord as u32;
        lat.push((a.at.as_secs_f64() - planned.as_secs_f64()) * 1e6);
        if m % o.notes == 0 {
            sched.push((sent[chord].as_secs_f64() - planned.as_secs_f64()) * 1e6);
        }
        if m % o.notes == o.notes - 1 {
            let first = &arrivals[m + 1 - o.notes];
            spread.push((a.at.as_secs_f64() - first.at.as_secs_f64()) * 1e6);
        }
        if let Some(s) = a.stream_sec {
            planned_s.push(planned.as_secs_f64());
            stream_s.push(s);
        }
    }
    if lat.len() < 10 {
        return Err(format!(
            "too few matching arrivals: {} of {total} ({} velocity mismatches)",
            arrivals.len(),
            mismatches
        ));
    }
    let l = stats(&lat);
    let s = stats(&sched);
    let sp = stats(&spread);
    println!(
        "== {} send={} recv={} period={:?} chords={} notes={}",
        o.label,
        if o.send == SendKind::Midir {
            "midir"
        } else {
            "queue"
        },
        match o.recv {
            RecvKind::Alsa => "alsa",
            RecvKind::Kernel => "kernel",
            RecvKind::Pw => "pw",
        },
        o.period,
        o.chords,
        o.notes
    );
    println!(
        "loadavg before: {}loadavg after:  {}load procs: {}  rt: {}  received {}/{} (mismatch {})",
        load_before.trim_end().to_owned() + "\n",
        load_after.trim_end().to_owned() + "\n",
        o.load,
        rt,
        arrivals.len(),
        total,
        mismatches
    );
    if !pw.is_empty() {
        println!("{pw}");
    }
    println!("(us)            min      p50      p99      max   p99-p50  max-min");
    let row = |name: &str, st: &Stats| {
        println!(
            "{name:<12} {:8.0} {:8.0} {:8.0} {:8.0} {:8.0} {:8.0}",
            st.min,
            st.p50,
            st.p99,
            st.max,
            st.p99 - st.p50,
            st.max - st.min
        )
    };
    row("arrival-plan", &l);
    if o.send == SendKind::Midir {
        row("send-plan", &s);
    }
    row("chord-spread", &sp);
    if stream_s.len() >= 10 {
        let r: Vec<f64> = residuals(&planned_s, &stream_s)
            .iter()
            .map(|v| v * 1e6)
            .collect();
        row("stream-time", &stats(&r));
    }
    Ok(())
}

fn main() {
    match parse_args().and_then(|o| run(&o)) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
