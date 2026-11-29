//! Jitter of the MIDI clock on the real scheduler and real ALSA-seq, seen by a receiver
//! with kernel timestamps (the approach of `examples/sync_spike.rs listen`).
//!
//! Run (nothing else heavy on the machine; prints load average before and after each scenario):
//! `cargo test -p midi --release -- --ignored sync_jitter --nocapture`
//!
//! A receiver thread in this process subscribes to `improwizator-sync:sync` with real-time queue
//! timestamps; the clock is 120 BPM (20.8333 ms per pulse). Two scenarios of `IMPRO_SYNC_BARS`
//! bars (default 16 = 32 s): "clock only" (a lone Pad playing a chord per bar, almost no other
//! traffic) and "3 parts" (Pad + Bass + Arp 1/16T). The other ports have no subscriber.
//! Reported per scenario: |interval - 20.8333 ms| and the deviation from the planned pulse
//! times (aligned on the median offset), as p50/p99/max. `IMPRO_RT_PRIO=<1-99>` also asks for
//! SCHED_FIFO. Targets: p99 < 1 ms, max < 3 ms.

use std::ffi::CString;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use alsa::seq::{Addr, ClientIter, EventType, PortCap, PortInfo, PortSubscribe, PortType, Seq};
use impro_core::{ArpConfig, BassConfig, ChordStep, ChordType, Key, PadConfig, PitchClass, Scale};
use midi::{
    pulse_time, Accent, ChordBars, Cmd, Config, MonotonicClock, Outputs, PartSpec, Progression,
    Rate, Rhythm, Scheduler, SpawnOptions, SyncConfig, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE,
    PULSES_PER_BAR, SYNC_CLIENT,
};

const BPM: f64 = 120.0;
const BAR_NS: u64 = 2_000_000_000;
const PULSE_MS: f64 = 2000.0 / 96.0;
const P99_LIMIT_MS: f64 = 1.0;
const MAX_LIMIT_MS: f64 = 3.0;

#[derive(Debug)]
struct Received {
    starts: usize,
    stops: usize,
    clocks: Vec<Duration>,
}

/// Subscribes to the sync client, reports readiness, collects until Stop.
fn receiver(ready: mpsc::Sender<Result<(), String>>) -> Option<Received> {
    let setup = || -> Result<(Seq, i32), Box<dyn std::error::Error>> {
        let seq = Seq::open(None, None, false)?;
        seq.set_client_name(&CString::new("sync-jitter-listener")?)?;
        let queue = seq.alloc_queue()?;
        let mut info = PortInfo::empty()?;
        info.set_name(&CString::new("in")?);
        info.set_capability(PortCap::WRITE | PortCap::SUBS_WRITE);
        info.set_type(PortType::MIDI_GENERIC | PortType::APPLICATION);
        info.set_timestamping(true);
        info.set_timestamp_real(true);
        info.set_timestamp_queue(queue);
        seq.create_port(&info)?;
        let me = seq.get_any_port_info(Addr {
            client: seq.client_id()?,
            port: 0,
        })?;
        let sender = ClientIter::new(&seq)
            .find(|c| c.get_name().is_ok_and(|n| n == SYNC_CLIENT))
            .ok_or("client improwizator-sync not found")?;
        let sub = PortSubscribe::empty()?;
        sub.set_sender(Addr {
            client: sender.get_client(),
            port: 0,
        });
        sub.set_dest(me.addr());
        sub.set_queue(queue);
        sub.set_time_update(true);
        sub.set_time_real(true);
        seq.subscribe_port(&sub)?;
        seq.control_queue(queue, EventType::Start, 0, None)?;
        seq.drain_output()?;
        Ok((seq, queue))
    };
    let (seq, _queue) = match setup() {
        Ok(ok) => {
            let _ = ready.send(Ok(()));
            ok
        }
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return None;
        }
    };
    let mut input = seq.input();
    let mut got = Received {
        starts: 0,
        stops: 0,
        clocks: Vec::new(),
    };
    loop {
        let ev = input.event_input().ok()?;
        match ev.get_type() {
            EventType::Start => got.starts += 1,
            EventType::Clock => got.clocks.extend(ev.get_time()),
            EventType::Stop => {
                got.stops += 1;
                return Some(got);
            }
            _ => {}
        }
    }
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "?".into())
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

#[derive(Debug, Clone, Copy)]
struct Stats {
    p50: f64,
    p99: f64,
    max: f64,
}

fn stats(mut values: Vec<f64>) -> Stats {
    values.sort_by(f64::total_cmp);
    Stats {
        p50: percentile(&values, 50.0),
        p99: percentile(&values, 99.0),
        max: *values.last().unwrap(),
    }
}

fn progression() -> Progression {
    Progression {
        key: Key::new(PitchClass::C, Scale::Major),
        steps: [0, 3, 4, 0]
            .iter()
            .map(|&degree| ChordStep {
                degree,
                chord_type: ChordType::Triad,
            })
            .collect(),
    }
}

fn parts(three: bool) -> Vec<PartSpec> {
    let pad = PartSpec {
        route: PAD_ROUTE,
        ..PartSpec::pad(PadConfig::default())
    };
    if !three {
        return vec![pad];
    }
    let arp = PartSpec {
        rhythm: Rhythm::Steps {
            rate: Rate::SixteenthTriplet,
            gate_permille: 500,
            accent: Accent::Flat,
        },
        route: ARP_ROUTE,
        ..PartSpec::arp(ArpConfig::default())
    };
    let bass = PartSpec {
        route: BASS_ROUTE,
        ..PartSpec::bass(BassConfig::default())
    };
    vec![pad, bass, arp]
}

struct Outcome {
    name: &'static str,
    clocks: usize,
    interval: Stats,
    plan: Stats,
    load_before: String,
    load_after: String,
    /// (bar, pulse) of the pulse that ended the worst interval.
    worst_at: (usize, usize),
    /// Intervals above 1 ms.
    over_1ms: usize,
}

fn run_scenario(name: &'static str, three: bool, bars: u64) -> Outcome {
    let outputs = Outputs::alsa_pad_bass_arp_sync().expect("ALSA sequencer available");
    let rt_priority = std::env::var("IMPRO_RT_PRIO")
        .ok()
        .and_then(|v| v.parse().ok());
    let sched = Scheduler::spawn_multi(
        outputs,
        MonotonicClock::new(),
        Config {
            bpm: BPM,
            ..Config::default()
        },
        SpawnOptions { rt_priority },
        &[PAD_ROUTE, BASS_ROUTE, ARP_ROUTE],
    )
    .unwrap();

    let (ready_tx, ready_rx) = mpsc::channel();
    let listener = std::thread::spawn(move || receiver(ready_tx));
    ready_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("receiver did not start")
        .expect("receiver setup failed");

    let load_before = loadavg();
    sched
        .send(Cmd::SetSync(SyncConfig {
            enabled: true,
            ..SyncConfig::default()
        }))
        .unwrap();
    sched
        .send(Cmd::StartParts {
            parts: parts(three),
            progression: progression(),
            chord_bars: ChordBars::One,
        })
        .unwrap();
    let began = Instant::now();
    let deadline = began + Duration::from_secs(bars * 2 + 30);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let st = sched.states().recv_timeout(left).expect("state in time");
        if st.bar >= bars {
            break;
        }
    }
    sched.send(Cmd::Stop).unwrap();
    let got = listener
        .join()
        .expect("receiver thread")
        .expect("receiver saw no Stop");
    let load_after = loadavg();
    drop(sched);

    assert_eq!((got.starts, got.stops), (1, 1), "{name}");
    assert!(
        got.clocks.len() >= (bars * u64::from(PULSES_PER_BAR)) as usize,
        "{name}"
    );
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let interval = stats(
        got.clocks
            .windows(2)
            .map(|w| (ms(w[1] - w[0]) - PULSE_MS).abs())
            .collect(),
    );

    let errors: Vec<f64> = got
        .clocks
        .windows(2)
        .map(|w| (ms(w[1] - w[0]) - PULSE_MS).abs())
        .collect();
    let worst = errors
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(0, |(i, _)| i + 1);
    let worst_at = (
        worst / PULSES_PER_BAR as usize,
        worst % PULSES_PER_BAR as usize,
    );
    let over_1ms = errors.iter().filter(|&&e| e > 1.0).count();

    // deviation from the planned pulse times, aligned on the median offset
    let planned = |i: usize| {
        let (bar, k) = (
            i as u64 / u64::from(PULSES_PER_BAR),
            i as u32 % PULSES_PER_BAR,
        );
        pulse_time(bar * BAR_NS, BAR_NS, k) as f64 / 1e6
    };
    let mut offsets: Vec<f64> = got
        .clocks
        .iter()
        .enumerate()
        .map(|(i, &t)| ms(t) - planned(i))
        .collect();
    let mut sorted = offsets.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    for o in &mut offsets {
        *o = (*o - median).abs();
    }
    Outcome {
        name,
        clocks: got.clocks.len(),
        interval,
        plan: stats(offsets),
        load_before,
        load_after,
        worst_at,
        over_1ms,
    }
}

#[test]
#[ignore = "takes about 70 s; needs ALSA sequencer; measures real-time clock jitter"]
fn sync_jitter_of_the_clock_on_real_scheduler() {
    let bars: u64 = std::env::var("IMPRO_SYNC_BARS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16);
    let outcomes = [
        run_scenario("clock only (Pad 1/1)", false, bars),
        run_scenario("3 parts (Pad + Bass + Arp 1/16T)", true, bars),
    ];
    for o in &outcomes {
        println!(
            "sync jitter [{}]: {} bars, {} pulses at {BPM} BPM, load avg before [{}] after [{}]",
            o.name, bars, o.clocks, o.load_before, o.load_after
        );
        println!(
            "  |interval - 20.8333 ms| ms: p50 {:.3}  p99 {:.3}  max {:.3}",
            o.interval.p50, o.interval.p99, o.interval.max
        );
        println!(
            "  worst interval ends at bar {} pulse {}; intervals over 1 ms: {}",
            o.worst_at.0, o.worst_at.1, o.over_1ms
        );
        println!(
            "  deviation from plan ms:     p50 {:.3}  p99 {:.3}  max {:.3}",
            o.plan.p50, o.plan.p99, o.plan.max
        );
    }
    for o in &outcomes {
        assert!(
            o.interval.p99 < P99_LIMIT_MS,
            "{}: interval p99 over target",
            o.name
        );
        assert!(
            o.interval.max < MAX_LIMIT_MS,
            "{}: interval max over target",
            o.name
        );
    }
}
