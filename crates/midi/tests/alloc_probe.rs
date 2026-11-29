//! Allocation probe: how many heap allocations does the pure `Engine` make per call?
//!
//! A counting global allocator tallies allocations, reallocations and frees of the measuring
//! thread only, and only inside `measure`. This is a measurement, not a guard: the assertions
//! check that the probe itself works. Run with
//! `cargo test -p midi --test alloc_probe --release -- --nocapture`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use impro_core::{
    ArpConfig, BassConfig, BassNotes, BassTrigger, ChordStep, ChordType, Key, PadConfig,
    PitchClass, Scale,
};
use midi::{
    Accent, ApplyAt, ChordBars, Cmd, Config, Engine, PartId, PartSpec, Progression, Rate, Rhythm,
};

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);
static FREES: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

struct CountingAlloc;

fn counting() -> bool {
    COUNTING.try_with(Cell::get).unwrap_or(false)
}

// SAFETY: every call is forwarded unchanged to `System`; counting only touches atomics and a
// const-initialised thread-local flag, none of which allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Relaxed);
            BYTES.fetch_add(layout.size() as u64, Relaxed);
        }
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Relaxed);
            BYTES.fetch_add(layout.size() as u64, Relaxed);
        }
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if counting() {
            FREES.fetch_add(1, Relaxed);
        }
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if counting() {
            REALLOCS.fetch_add(1, Relaxed);
            BYTES.fetch_add(new_size as u64, Relaxed);
        }
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Counts {
    allocs: u64,
    reallocs: u64,
    frees: u64,
    bytes: u64,
}

impl Counts {
    fn heap_calls(&self) -> u64 {
        self.allocs + self.reallocs
    }
}

/// Runs `f` with counting on for this thread; the result is dropped before counting stops.
fn measure<R>(f: impl FnOnce() -> R) -> Counts {
    for c in [&ALLOCS, &REALLOCS, &FREES, &BYTES] {
        c.store(0, Relaxed);
    }
    COUNTING.with(|c| c.set(true));
    let result = f();
    drop(result);
    COUNTING.with(|c| c.set(false));
    Counts {
        allocs: ALLOCS.load(Relaxed),
        reallocs: REALLOCS.load(Relaxed),
        frees: FREES.load(Relaxed),
        bytes: BYTES.load(Relaxed),
    }
}

#[derive(Default)]
struct Row {
    calls: u64,
    total: Counts,
    max_heap_calls: u64,
    events: u64,
}

impl Row {
    fn add(&mut self, c: Counts, events: usize) {
        self.calls += 1;
        self.total.allocs += c.allocs;
        self.total.reallocs += c.reallocs;
        self.total.frees += c.frees;
        self.total.bytes += c.bytes;
        self.max_heap_calls = self.max_heap_calls.max(c.heap_calls());
        self.events += events as u64;
    }
}

type Table = BTreeMap<&'static str, Row>;

fn print_table(title: &str, table: &Table) {
    println!("\n== {title} ==");
    println!(
        "{:<36} {:>6} {:>8} {:>8} {:>8} {:>10} {:>8} {:>9} {:>7}",
        "section",
        "calls",
        "allocs",
        "reallocs",
        "frees",
        "al+re/call",
        "max/call",
        "bytes",
        "events"
    );
    for (name, r) in table {
        let avg = if r.calls == 0 {
            0.0
        } else {
            r.total.heap_calls() as f64 / r.calls as f64
        };
        println!(
            "{:<36} {:>6} {:>8} {:>8} {:>8} {:>10.2} {:>8} {:>9} {:>7}",
            name,
            r.calls,
            r.total.allocs,
            r.total.reallocs,
            r.total.frees,
            avg,
            r.max_heap_calls,
            r.total.bytes,
            r.events
        );
    }
}

const SAMPLE_RATE: u64 = 48_000;
const BLOCK: u64 = 256;
const BARS: u64 = 100;
const BAR_NS: u64 = 2_000_000_000;

fn block_time(k: u64) -> Duration {
    Duration::from_nanos(k * BLOCK * 1_000_000_000 / SAMPLE_RATE)
}

fn progression(degrees: &[usize]) -> Progression {
    Progression {
        key: Key::new(PitchClass::C, Scale::Major),
        steps: degrees
            .iter()
            .map(|&degree| ChordStep {
                degree,
                chord_type: ChordType::Triad,
            })
            .collect(),
    }
}

fn parts() -> Vec<PartSpec> {
    let pad = PartSpec::pad(PadConfig::default());
    let bass = PartSpec {
        rhythm: Rhythm::Steps {
            rate: Rate::Eighth,
            gate_permille: 500,
            accent: Accent::Flat,
        },
        ..PartSpec::bass(BassConfig {
            trigger: BassTrigger::Chord,
            octave: 2,
            notes: BassNotes::Root,
        })
    };
    let arp = PartSpec::arp(ArpConfig::default());
    assert_eq!(
        [pad.id, bass.id, arp.id],
        [PartId::Pad, PartId::Bass, PartId::Arp]
    );
    vec![pad, bass, arp]
}

fn start_cmd() -> Cmd {
    Cmd::StartParts {
        parts: parts(),
        progression: progression(&[0, 3, 4, 3]),
        chord_bars: ChordBars::One,
    }
}

fn replace_cmd(when: ApplyAt) -> Cmd {
    Cmd::ReplaceParts {
        parts: parts(),
        progression: progression(&[0, 5, 3, 4, 1]),
        chord_bars: ChordBars::Two,
        when,
    }
}

/// One scenario: 3 parts, 120 BPM, 100 bars polled every block. `changes` are
/// (time, label, command) and are handed to `handle` in the block that reaches the time.
fn run(title: &str, changes: Vec<(Duration, &'static str, Cmd)>) -> Table {
    let mut table = Table::new();
    let mut changes = changes.into_iter().peekable();

    let mut engine = None;
    let c = measure(|| engine = Some(Engine::new(Config::default())));
    table.entry("Engine::new").or_default().add(c, 0);
    let mut engine = engine.expect("engine was built");

    let cmd = start_cmd();
    let mut n = 0;
    let c = measure(|| n = engine.handle(Duration::ZERO, cmd).len());
    table
        .entry("handle(StartParts) = start")
        .or_default()
        .add(c, n);

    let end = Duration::from_nanos(BARS * BAR_NS);
    let mut k = 1;
    loop {
        let now = block_time(k);
        if now >= end {
            break;
        }
        while changes.peek().is_some_and(|(t, _, _)| *t <= now) {
            let (_, label, cmd) = changes.next().expect("peeked");
            let c = measure(|| n = engine.handle(now, cmd).len());
            table.entry(label).or_default().add(c, n);
        }
        let before = engine.state();
        let c = measure(|| n = engine.poll(now).len());
        let after = engine.state();
        let label = if before.pending_replace && !after.pending_replace {
            "poll: bar start + install Replace"
        } else if after.bar != before.bar {
            "poll: bar start (queue rebuild)"
        } else if n > 0 {
            "poll: events, no bar start"
        } else {
            "poll: no events"
        };
        table.entry(label).or_default().add(c, n);
        k += 1;
    }
    assert!(engine.state().bar >= BARS - 1, "the run reached the end");
    assert!(changes.next().is_none(), "every change was delivered");

    let c = measure(|| n = engine.handle(end, Cmd::SetBpm(100.0)).len());
    table.entry("handle(SetBpm)").or_default().add(c, n);
    let velocity = Cmd::SetVelocity {
        part: PartId::Pad,
        velocity: 90,
    };
    let c = measure(|| n = engine.handle(end, velocity).len());
    table.entry("handle(SetVelocity)").or_default().add(c, n);
    let mute = Cmd::SetMute {
        part: PartId::Arp,
        muted: true,
    };
    let c = measure(|| n = engine.handle(end, mute).len());
    table.entry("handle(SetMute)").or_default().add(c, n);
    let c = measure(|| n = engine.handle(end, Cmd::Panic).len());
    table.entry("handle(Panic)").or_default().add(c, n);
    let c = measure(|| n = engine.handle(end, Cmd::Stop).len());
    table.entry("handle(Stop)").or_default().add(c, n);

    print_table(title, &table);
    table
}

/// A quarter of the way into bar `bar`.
fn in_bar(bar: u64) -> Duration {
    Duration::from_nanos(bar * BAR_NS + BAR_NS / 4)
}

#[test]
fn alloc_probe() {
    let empty = measure(|| ());
    assert_eq!(empty, Counts::default(), "an empty section counts nothing");
    let known = measure(|| Vec::<u64>::with_capacity(16));
    assert!(known.allocs >= 1 && known.frees >= 1 && known.bytes >= 128);
    let grown = measure(|| {
        let mut v: Vec<u8> = Vec::with_capacity(1);
        v.extend(0..200);
        v
    });
    assert!(grown.reallocs >= 1, "growth shows up as a realloc");

    let plain = run("no plan change, 100 bars", Vec::new());
    let changed = run(
        "ReplaceParts NextBar (bar 20), NextSequence (bar 60), Immediate (bar 80)",
        vec![
            (
                in_bar(20),
                "handle(ReplaceParts NextBar)",
                replace_cmd(ApplyAt::NextBar),
            ),
            (
                in_bar(60),
                "handle(ReplaceParts NextSequence)",
                replace_cmd(ApplyAt::NextSequence),
            ),
            (
                in_bar(80),
                "handle(ReplaceParts Immediate)",
                replace_cmd(ApplyAt::Immediate),
            ),
        ],
    );

    for table in [&plain, &changed] {
        assert!(table["poll: bar start (queue rebuild)"].calls >= BARS - 3);
        assert!(table["poll: events, no bar start"].events > 0);
        assert!(table["handle(StartParts) = start"].events > 0);
    }
    assert!(changed["poll: bar start + install Replace"].calls >= 2);
}
