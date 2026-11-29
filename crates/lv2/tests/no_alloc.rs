//! `run` must not allocate: the plugin is linked in (not dlopened) so that a counting global
//! allocator sees its allocations. Only the calling thread counts, which leaves the builder
//! thread out.

mod common;

use common::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

fn note() {
    if COUNTING.try_with(Cell::get).unwrap_or(false) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Runs `blocks` blocks of `frames`, counting allocations inside `run` only; returns the number
/// of MIDI events the blocks produced.
fn counted(h: &mut Host, blocks: usize, frames: u32) -> usize {
    let mut events = 0;
    for _ in 0..blocks {
        COUNTING.set(true);
        h.run_raw(frames);
        COUNTING.set(false);
        events += h.read_output().len();
    }
    events
}

#[test]
fn run_does_not_allocate() {
    COUNTING.set(true);
    drop(std::hint::black_box(Box::new(1u64)));
    COUNTING.set(false);
    assert_eq!(
        ALLOCATIONS.swap(0, Ordering::Relaxed),
        2,
        "the counter works"
    );

    let desc = impro_lv2::lv2_descriptor(0) as *const Descriptor;
    let mut h = Host::with_descriptor(desc, 48_000.0);
    h.set_control("accept", 0.0);
    h.activate();
    let settle = || std::thread::sleep(Duration::from_millis(100));
    counted(&mut h, 4, 256);
    settle();

    h.locate(0, 1.0, 1.0, 120.0);
    let mut events = counted(&mut h, 900, 256);
    // a control-port change, a trigger pulse and a new plan while playing
    h.set_control("key", 7.0);
    h.set_control("trigger.randomize_seed", 1.0);
    events += counted(&mut h, 1, 256);
    h.set_control("trigger.randomize_seed", 0.0);
    settle();
    events += counted(&mut h, 900, 256);
    // stop, then a restart elsewhere
    h.locate(4, 0.0, 0.0, 120.0);
    events += counted(&mut h, 100, 256);
    h.locate(2, 2.0, 1.0, 120.0);
    events += counted(&mut h, 900, 256);
    // a deactivate flush delivered by the next run, with a tiny output buffer
    h.deactivate();
    h.activate();
    h.out_cap = 8 + 24;
    events += counted(&mut h, 64, 256);

    assert!(events > 100, "the scenario plays notes ({events})");
    assert_eq!(ALLOCATIONS.load(Ordering::Relaxed), 0, "allocations in run");
}
