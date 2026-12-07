//! Randomised host sessions against the plugin core: random block sizes, sample rates, play,
//! stop, seek, loop, tempo and time signature changes, parameter edits. Every session ends
//! silent with balanced NOTE ON/OFF, and a counting global allocator proves that
//! `process_block` never touches the heap (allocation or free) on the audio thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use impro_plugin::{Block, Builder, MidiEvent, PluginCore, PluginState, Processor, Transport};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static HEAP_CALLS: Cell<u64> = const { Cell::new(0) };
}

struct CountingAlloc;

fn count_call() {
    if COUNTING.try_with(Cell::get).unwrap_or(false) {
        let _ = HEAP_CALLS.try_with(|n| n.set(n.get() + 1));
    }
}

// SAFETY: every call is forwarded unchanged to `System`; counting only touches const-initialised
// thread-local cells, which never allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_call();
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_call();
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_call();
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_call();
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Heap calls (allocations, reallocations and frees) made by `f` on this thread.
fn measure(f: impl FnOnce()) -> u64 {
    HEAP_CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    f();
    COUNTING.with(|c| c.set(false));
    HEAP_CALLS.with(Cell::get)
}

/// xorshift64*, deterministic per seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Host {
    sample_rate: f64,
    transport: bool,
    playing: bool,
    pos: f64,
    tempo: f64,
    sig: (u8, u8),
}

impl Host {
    fn block(&self, frames: u32) -> Block {
        Block {
            frames,
            sample_rate: self.sample_rate,
            transport: self.transport.then_some(Transport {
                playing: self.playing,
                tempo_bpm: Some(self.tempo),
                pos_beats: Some(self.pos),
                time_sig: Some(self.sig),
                bar_start_beats: Some((self.pos / 4.0).floor() * 4.0),
            }),
        }
    }

    fn advance(&mut self, frames: u32) {
        if self.transport && self.playing {
            self.pos += f64::from(frames) / self.sample_rate * self.tempo / 60.0;
        }
    }
}

/// Counts what went out on the wire and checks the order inside a block.
#[derive(Default)]
struct Wire {
    count: Vec<i64>,
    notes_on: u64,
}

impl Wire {
    fn new() -> Self {
        Self {
            count: vec![0; 16 * 128],
            notes_on: 0,
        }
    }

    fn take(&mut self, frames: u32, events: &[MidiEvent]) {
        let mut last = 0;
        for e in events {
            assert!(e.offset < frames.max(1), "offset {} of {frames}", e.offset);
            assert!(e.offset >= last, "events out of order");
            last = e.offset;
            let i = usize::from(e.channel()) * 128 + usize::from(e.bytes[1]);
            if e.is_note_on() {
                self.count[i] += 1;
                self.notes_on += 1;
            } else if e.is_note_off() {
                self.count[i] -= 1;
            }
        }
    }

    fn assert_balanced(&self, context: &str) {
        for (i, &c) in self.count.iter().enumerate() {
            assert_eq!(c, 0, "{context}: channel {} note {}", i / 128, i % 128);
        }
    }
}

/// Runs one block, measuring the heap calls of `process_block` alone.
fn run_block(proc: &mut Processor, host: &Host, frames: u32, buf: &mut Vec<MidiEvent>) -> u64 {
    buf.clear();
    let block = host.block(frames);
    measure(|| proc.process_block(&block, &mut |e| buf.push(e)))
}

fn random_edit(builder: &mut Builder, rng: &mut Rng) {
    let (id, value) = match rng.below(13) {
        0 => (100, rng.below(12) as f64),
        1 => (200, rng.below(2) as f64),
        2 => (300, rng.below(2) as f64),
        3 => (401, rng.range(1, 127) as f64),
        4 => (302, rng.range(50, 950) as f64),
        5 => (303, rng.range(1, 16) as f64),
        6 => (110, rng.below(3) as f64),
        7 => (405, rng.below(4) as f64),
        8 => (104, 40.0 + rng.unit() * 200.0),
        9 => (117, rng.below(2) as f64),
        10 | 11 => {
            let id = 902 + rng.below(9) as u32;
            builder.set_param(id, 0.0);
            (id, 1.0)
        }
        _ => {
            builder.set_param(901, 0.0);
            (901, 1.0)
        }
    };
    builder.set_param(id, value);
    if rng.chance(10) {
        builder.randomize_seed(u128::from(rng.next()));
    }
}

fn random_host_change(host: &mut Host, rng: &mut Rng) {
    match rng.below(1000) {
        0..=9 => host.playing = !host.playing,
        10..=15 => host.pos = rng.unit() * 64.0,
        16..=21 => host.pos = (host.pos - rng.range(4, 16) as f64).max(0.0).floor(),
        22..=27 => host.tempo = 40.0 + rng.unit() * 200.0,
        28..=33 => host.tempo = (host.tempo + rng.unit() * 2.0 - 1.0).max(20.0),
        34..=36 => host.sig = if host.sig == (4, 4) { (3, 4) } else { (4, 4) },
        37..=38 => host.transport = !host.transport,
        _ => {}
    }
}

fn session(seed: u64) -> (u64, u64) {
    let mut rng = Rng::new(seed);
    let mut state = PluginState::default();
    impro_plugin::param_by_id(110)
        .unwrap()
        .set(&mut state, rng.below(3) as f64);
    let (mut builder, mut proc) = PluginCore::new(state);
    let mut host = Host {
        sample_rate: [44_100.0, 48_000.0, 96_000.0][rng.below(3) as usize],
        transport: true,
        playing: rng.chance(80),
        pos: rng.unit() * 32.0,
        tempo: 60.0 + rng.unit() * 120.0,
        sig: (4, 4),
    };
    let mut buf = Vec::with_capacity(1 << 16);
    let mut wire = Wire::new();
    let mut heap = 0;
    let blocks = rng.range(150, 400);
    for i in 0..blocks {
        random_host_change(&mut host, &mut rng);
        if rng.chance(3) {
            random_edit(&mut builder, &mut rng);
        }
        let frames = rng.range(16, 4096) as u32;
        let calls = run_block(&mut proc, &host, frames, &mut buf);
        // the very first block is the warm-up
        if i > 0 {
            heap += calls;
        }
        wire.take(frames, &buf);
        host.advance(frames);
        if rng.chance(90) {
            builder.maintain();
        }
    }
    host.transport = true;
    host.playing = false;
    for _ in 0..2 {
        heap += run_block(&mut proc, &host, 256, &mut buf);
        wire.take(256, &buf);
    }
    assert!(
        proc.active_notes().is_empty(),
        "seed {seed}: notes left after the final stop"
    );
    wire.assert_balanced(&format!("seed {seed}"));
    builder.maintain();
    (heap, wire.notes_on)
}

#[test]
fn random_sessions_end_silent_balanced_and_allocation_free() {
    let mut notes = 0;
    for seed in 0..240 {
        let (heap, on) = session(seed);
        assert_eq!(heap, 0, "seed {seed}: heap calls inside process_block");
        notes += on;
    }
    assert!(
        notes > 10_000,
        "the sessions played something ({notes} notes)"
    );
}

#[test]
fn builder_on_another_thread_never_blocks_or_allocates_on_the_audio_thread() {
    let (mut builder, mut proc) = PluginCore::new(PluginState::default());
    let done = Arc::new(AtomicBool::new(false));
    let edits = {
        let done = Arc::clone(&done);
        thread::spawn(move || {
            let mut rng = Rng::new(7);
            let mut n = 0u64;
            while !done.load(Ordering::Relaxed) {
                random_edit(&mut builder, &mut rng);
                builder.maintain();
                n += 1;
                thread::sleep(Duration::from_micros(200));
            }
            builder.maintain();
            n
        })
    };
    let mut rng = Rng::new(11);
    let mut host = Host {
        sample_rate: 48_000.0,
        transport: true,
        playing: true,
        pos: 0.0,
        tempo: 140.0,
        sig: (4, 4),
    };
    let mut buf = Vec::with_capacity(1 << 16);
    let mut wire = Wire::new();
    let mut heap = 0;
    let mut playing_blocks = 0;
    for i in 0..3_000 {
        random_host_change(&mut host, &mut rng);
        host.transport = true;
        host.playing = true;
        let frames = rng.range(16, 1024) as u32;
        let calls = run_block(&mut proc, &host, frames, &mut buf);
        if i > 0 {
            heap += calls;
        }
        wire.take(frames, &buf);
        host.advance(frames);
        if proc.is_playing() {
            playing_blocks += 1;
        }
        if i % 50 == 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }
    done.store(true, Ordering::Relaxed);
    let edits = edits.join().expect("builder thread");
    assert!(edits > 0);
    host.playing = false;
    heap += run_block(&mut proc, &host, 256, &mut buf);
    wire.take(256, &buf);
    assert!(proc.active_notes().is_empty());
    wire.assert_balanced("threaded");
    assert_eq!(heap, 0, "heap calls inside process_block");
    assert!(
        wire.notes_on > 100,
        "{} notes, playing {playing_blocks}",
        wire.notes_on
    );
}
