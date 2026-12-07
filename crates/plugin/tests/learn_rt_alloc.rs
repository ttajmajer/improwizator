//! `process_message` must not touch the heap: a counting global allocator tallies this thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use impro_plugin::learn::{CcMemory, LearnMap, Mapping, MidiMsg, Source, SourceKind, Target};
use impro_plugin::learn_rt::{process_message, LearnShared, LearnTable};
use impro_plugin::PARAMS;

static ALLOCS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

struct CountingAlloc;

fn counting() -> bool {
    COUNTING.try_with(Cell::get).unwrap_or(false)
}

// SAFETY: every call is forwarded unchanged to `System`; counting only touches an atomic and a
// const-initialised thread-local flag, neither of which allocates.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Relaxed);
        }
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Relaxed);
        }
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if counting() {
            ALLOCS.fetch_add(1, Relaxed);
        }
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn process_message_does_not_allocate() {
    let mut map = LearnMap::new();
    for (i, spec) in PARAMS.iter().take(20).enumerate() {
        let kind = if i % 2 == 0 {
            SourceKind::Cc
        } else {
            SourceKind::Note
        };
        map.insert(Mapping {
            source: Source {
                kind,
                number: (i / 2) as u8,
                channel: 0,
            },
            target: Target::Param(spec.key),
        });
    }
    let table = LearnTable::new();
    table.load(&map);
    let shared = LearnShared::new();
    let mut mem = CcMemory::new();

    COUNTING.with(|c| c.set(true));
    std::hint::black_box(Box::new(0u64));
    COUNTING.with(|c| c.set(false));
    assert!(ALLOCS.swap(0, Relaxed) > 0, "probe does not count");

    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut effects = 0u64;
    COUNTING.with(|c| c.set(true));
    for i in 0..1_000_000u32 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let msg = MidiMsg {
            kind: if state & 1 == 0 {
                SourceKind::Cc
            } else {
                SourceKind::Note
            },
            number: ((state >> 8) % 12) as u8,
            channel: ((state >> 16) % 2) as u8,
            value: 1 + ((state >> 24) % 127) as u8,
        };
        if i % 100_000 == 0 {
            shared.arm();
        }
        effects +=
            u64::from(process_message(&table, &shared, i % 2 == 0, &mut mem, &msg).is_some());
        if i % 1000 == 0 {
            shared.take_captured();
            shared.take_dirty();
        }
    }
    COUNTING.with(|c| c.set(false));
    assert!(effects > 1000, "probe exercised too few effects: {effects}");
    assert_eq!(ALLOCS.load(Relaxed), 0);
}
