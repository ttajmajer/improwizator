//! `ActiveNotes` never touches the heap: a counting global allocator tallies the allocations of
//! the measuring thread, and only inside `measure` (the counters are per thread, so tests that
//! run in parallel do not disturb each other).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use impro_engine::{Action, ActiveNotes, FlushEvent, Route};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static HEAP_CALLS: Cell<u64> = const { Cell::new(0) };
}

struct CountingAlloc;

fn counting() -> bool {
    COUNTING.try_with(Cell::get).unwrap_or(false)
}

fn count_call() {
    if counting() {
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
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_call();
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Heap calls (allocations and reallocations) made by `f` on this thread.
fn measure<R>(f: impl FnOnce() -> R) -> u64 {
    HEAP_CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    drop(result);
    HEAP_CALLS.with(Cell::get)
}

#[test]
fn active_probe_sees_allocations() {
    assert!(measure(|| vec![1u8; 64]) > 0);
}

#[test]
fn active_notes_operations_do_not_allocate() {
    let mut set = ActiveNotes::new();
    let mut offs = 0u32;
    let mut ccs = 0u32;
    let mut seen = 0usize;
    let heap_calls = measure(|| {
        for round in 0..50u8 {
            for port in 0..8 {
                for channel in 0..16 {
                    let route = Route::new(port, channel);
                    for note in (round..128).step_by(7) {
                        set.note_on(route, note);
                        assert!(set.is_on(route, note));
                    }
                    set.note_off(route, round);
                }
            }
            seen += set.iter().count() + set.len();
            assert!(!set.is_empty());
            let action = Action::NoteOn {
                route: Route::new(1, 2),
                note: 60,
                velocity: 100,
            };
            set.track(&action);
            set.track(&Action::NoteOff {
                route: Route::new(1, 2),
                note: 60,
            });
            let mut count = |e: FlushEvent| match e {
                FlushEvent::NoteOff { .. } => offs += 1,
                FlushEvent::AllNotesOff { .. } => ccs += 1,
            };
            match round % 3 {
                0 => set.flush(&mut count),
                1 => {
                    set.flush_port(1, &mut count);
                    set.apply(&Action::AllNotesOff { port: None }, &mut count);
                }
                _ => {
                    set.flush_route(Route::new(0, 0), &mut count);
                    set.apply(
                        &Action::ChannelNotesOff {
                            route: Route::new(1, 2),
                        },
                        &mut count,
                    );
                    set.flush(&mut count);
                }
            }
            assert!(set.is_empty());
        }
    });
    assert_eq!(heap_calls, 0, "ActiveNotes touched the heap");
    assert!(offs > 0 && ccs > 0 && seen > 0);
}
