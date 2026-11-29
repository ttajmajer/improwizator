//! Spike: do single-byte realtime messages (0xFA Start, 0xF8 Clock, 0xFC Stop) reach ALSA-seq
//! as Start/Clock/Stop events?
//!
//! Usage: `sync_spike [midir|alsa] [lead_in_s] [bars]`
//! - Opens client `improwizator-sync`, port `sync` (virtual, not connected to anything).
//! - After `lead_in_s` (time to start `aseqdump -p improwizator-sync:sync`) sends 0xFA, then per bar
//!   96 x 0xF8 at 120 BPM (bar = 2 s, pulse k at `floor(2e9 * k / 96)` ns after Start), then 0xFC.
//! - `midir`: `MidiOutputConnection::send(&[byte])`. `alsa`: `alsa::seq` events Start/Clock/Stop.
//! - Prints the sender-side deviation of each send from its deadline (p50/p99/max).
//! - `sync_spike listen` (second process, start ~1 s after the sender): subscribes with kernel real-time
//!   timestamps, prints event names and Clock spacing error; ends after Stop.
//!   Example: `timeout 20 sync_spike midir 4 5 & timeout 20 sync_spike listen`.
//!
//! No sound is played; only the ALSA port is touched.
use std::ffi::CString;
use std::time::{Duration, Instant};

use alsa::seq::{EvQueueControl, Event, EventType, PortCap, PortType, Seq};
use midir::os::unix::VirtualOutput;
use midir::MidiOutput;

const BAR_NS: u64 = 2_000_000_000;
const PULSES: u64 = 96;
const START: u8 = 0xFA;
const CLOCK: u8 = 0xF8;
const STOP: u8 = 0xFC;

trait Sink {
    fn send(&mut self, byte: u8) -> Result<(), Box<dyn std::error::Error>>;
}

struct Midir(midir::MidiOutputConnection);

impl Sink for Midir {
    fn send(&mut self, byte: u8) -> Result<(), Box<dyn std::error::Error>> {
        self.0.send(&[byte])?;
        Ok(())
    }
}

struct AlsaSeq {
    seq: Seq,
    port: i32,
}

impl Sink for AlsaSeq {
    fn send(&mut self, byte: u8) -> Result<(), Box<dyn std::error::Error>> {
        let t = match byte {
            START => EventType::Start,
            CLOCK => EventType::Clock,
            _ => EventType::Stop,
        };
        let mut ev = Event::new(
            t,
            &EvQueueControl {
                queue: 0,
                value: (),
            },
        );
        ev.set_source(self.port);
        ev.set_subs();
        ev.set_direct();
        self.seq.event_output_direct(&mut ev)?;
        Ok(())
    }
}

fn wait_until(deadline: Instant) {
    // Coarse sleep, then spin for the last 300 us (spike tool, not the engine).
    let spin = Duration::from_micros(300);
    if let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if left > spin {
            std::thread::sleep(left - spin);
        }
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

/// Receiver with kernel real-time timestamps: subscribes to `improwizator-sync:sync`, prints the
/// event names seen and the Clock spacing (p50/p99/max |interval - 20.8333 ms|). Ends after Stop.
fn listen() -> Result<(), Box<dyn std::error::Error>> {
    let seq = Seq::open(None, None, false)?;
    seq.set_client_name(&CString::new("sync-listener")?)?;
    let q = seq.alloc_queue()?;
    let mut info = alsa::seq::PortInfo::empty()?;
    info.set_name(&CString::new("in")?);
    info.set_capability(PortCap::WRITE | PortCap::SUBS_WRITE);
    info.set_type(PortType::MIDI_GENERIC | PortType::APPLICATION);
    info.set_timestamping(true);
    info.set_timestamp_real(true);
    info.set_timestamp_queue(q);
    seq.create_port(&info)?;
    let me = seq.get_any_port_info(alsa::seq::Addr {
        client: seq.client_id()?,
        port: 0,
    })?;
    let sender = alsa::seq::ClientIter::new(&seq)
        .find(|c| c.get_name().is_ok_and(|n| n == "improwizator-sync"))
        .ok_or("client improwizator-sync not found")?;
    let sub = alsa::seq::PortSubscribe::empty()?;
    sub.set_sender(alsa::seq::Addr {
        client: sender.get_client(),
        port: 0,
    });
    sub.set_dest(me.addr());
    sub.set_queue(q);
    sub.set_time_update(true);
    sub.set_time_real(true);
    seq.subscribe_port(&sub)?;
    seq.control_queue(q, EventType::Start, 0, None)?;
    seq.drain_output()?;
    println!("listening on {}:0 (queue {q})", sender.get_client());

    let mut input = seq.input();
    let mut counts: std::collections::BTreeMap<String, u32> = Default::default();
    let mut clocks: Vec<Duration> = Vec::new();
    loop {
        let ev = input.event_input()?;
        let t = ev.get_type();
        *counts.entry(format!("{t:?}")).or_default() += 1;
        if t == EventType::Clock {
            clocks.extend(ev.get_time());
        }
        if t == EventType::Stop {
            break;
        }
    }
    println!("events (kernel view): {counts:?}");
    let mut dev: Vec<f64> = clocks
        .windows(2)
        .map(|w| ((w[1] - w[0]).as_secs_f64() * 1e3 - 2000.0 / 96.0).abs())
        .collect();
    dev.sort_by(|a, b| a.total_cmp(b));
    if !dev.is_empty() {
        let pick = |q: f64| dev[((dev.len() - 1) as f64 * q).round() as usize];
        println!(
            "receiver: {} clocks, |interval - 20.8333 ms| ms: p50 {:.3} p99 {:.3} max {:.3}",
            clocks.len(),
            pick(0.5),
            pick(0.99),
            pick(1.0)
        );
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let backend = args.next().unwrap_or_else(|| "midir".into());
    if backend == "listen" {
        return listen();
    }
    let lead_in: f64 = args.next().map(|a| a.parse()).transpose()?.unwrap_or(3.0);
    let bars: u64 = args.next().map(|a| a.parse()).transpose()?.unwrap_or(1);

    let mut sink: Box<dyn Sink> = match backend.as_str() {
        "midir" => {
            let conn = MidiOutput::new("improwizator-sync")?
                .create_virtual("sync")
                .map_err(|e| e.to_string())?;
            Box::new(Midir(conn))
        }
        "alsa" => {
            let seq = Seq::open(None, Some(alsa::Direction::Playback), false)?;
            seq.set_client_name(&CString::new("improwizator-sync")?)?;
            let port = seq.create_simple_port(
                &CString::new("sync")?,
                PortCap::READ | PortCap::SUBS_READ,
                PortType::MIDI_GENERIC | PortType::APPLICATION,
            )?;
            Box::new(AlsaSeq { seq, port })
        }
        other => return Err(format!("unknown backend {other:?}, use midir|alsa").into()),
    };
    println!("backend {backend}: improwizator-sync:sync, lead-in {lead_in} s, {bars} bar(s)");
    std::thread::sleep(Duration::from_secs_f64(lead_in));

    let mut dev_ns: Vec<i64> = Vec::new();
    let t0 = Instant::now();
    let mut fire = |at_ns: u64, byte: u8| -> Result<(), Box<dyn std::error::Error>> {
        let deadline = t0 + Duration::from_nanos(at_ns);
        wait_until(deadline);
        sink.send(byte)?;
        dev_ns.push(Instant::now().duration_since(deadline).as_nanos() as i64);
        Ok(())
    };
    fire(0, START)?;
    for bar in 0..bars {
        for k in 0..PULSES {
            fire(bar * BAR_NS + BAR_NS * k / PULSES, CLOCK)?;
        }
    }
    fire(bars * BAR_NS, STOP)?;

    dev_ns.sort_unstable();
    let pick = |q: f64| dev_ns[((dev_ns.len() - 1) as f64 * q).round() as usize] as f64 / 1e3;
    println!(
        "sent {} messages; sender deviation us: p50 {:.1} p99 {:.1} max {:.1}",
        dev_ns.len(),
        pick(0.5),
        pick(0.99),
        pick(1.0)
    );
    Ok(())
}
