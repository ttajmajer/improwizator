//! The real-time API of `Engine` (`poll_into`, `handle_into` with prebuilt plans) never touches
//! the heap once warmed up, and it emits exactly the same event stream as the allocating
//! `poll`/`handle`. A counting global allocator tallies the allocations of the measuring thread,
//! only inside `measure` (the counters are per thread, so parallel tests do not disturb each
//! other).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Duration;

use impro_core::{
    ArpConfig, ArpPattern, ArpRestart, BassConfig, BassNotes, BassTrigger, ChordStep, ChordType,
    Key, PadConfig, PitchClass, Scale,
};
use impro_engine::{
    Accent, Action, ApplyAt, ChordBars, Cmd, Config, Engine, PartId, PartSpec, Plan, PortSet,
    Progression, Rate, Rhythm, Route, SyncConfig, Timed, SYNC_PORT,
};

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
fn measure(f: impl FnOnce()) -> u64 {
    HEAP_CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    f();
    COUNTING.with(|c| c.set(false));
    HEAP_CALLS.with(Cell::get)
}

/// One audio block of 256 samples at 48 kHz.
const BLOCK: Duration = Duration::from_nanos(5_333_333);
const BAR_120: Duration = Duration::from_secs(2);

fn progression(degrees: &[usize]) -> Progression {
    Progression::diatonic(
        Key::new(PitchClass::C, Scale::Major),
        degrees
            .iter()
            .map(|&degree| ChordStep {
                degree,
                chord_type: if degree.is_multiple_of(2) {
                    ChordType::Seventh
                } else {
                    ChordType::Triad
                },
            })
            .collect(),
    )
}

fn steps(rate: Rate, gate_permille: u16, accent: Accent) -> Rhythm {
    Rhythm::Steps {
        rate,
        gate_permille,
        accent,
    }
}

/// Pad (eighth triplets), Bass (eighths) and Arp (sixteenth triplets, ratchet 4, random
/// direction).
fn three_parts() -> Vec<PartSpec> {
    vec![
        PartSpec {
            rhythm: steps(Rate::EighthTriplet, 700, Accent::OnBeat),
            ..PartSpec::pad(PadConfig {
                voices: 6,
                ..PadConfig::default()
            })
        },
        PartSpec {
            rhythm: steps(Rate::Eighth, 500, Accent::Flat),
            ..PartSpec::bass(BassConfig {
                trigger: BassTrigger::Chord,
                octave: 2,
                notes: BassNotes::RootFifthOct,
            })
        },
        PartSpec {
            rhythm: steps(Rate::SixteenthTriplet, 400, Accent::OnBeat),
            ..PartSpec::arp(ArpConfig {
                pattern: ArpPattern::UpDown,
                octaves: 2,
                ratchet: 4,
                rnd_dir: true,
                ..ArpConfig::default()
            })
        },
    ]
}

fn sync_on() -> SyncConfig {
    SyncConfig {
        enabled: true,
        targets: PortSet::single(SYNC_PORT),
    }
}

fn plan(parts: &[PartSpec], degrees: &[usize], chord_bars: ChordBars) -> Box<Plan> {
    Box::new(Plan::build(parts, &progression(degrees), chord_bars).expect("valid plan"))
}

/// Drops whatever the engine retired, as the non-real-time side would.
fn drain(engine: &mut Engine) {
    while engine.take_retired().is_some() {}
}

#[test]
fn a_thousand_bars_of_three_parts_with_clock_do_not_allocate() {
    let mut engine = Engine::new(Config::default());
    let mut now = Duration::ZERO;
    let mut sink = |_: Timed| {};
    engine.handle_into(now, Cmd::SetSync(sync_on()), &mut sink);
    engine.handle_into(
        now,
        Cmd::StartPlan {
            plan: plan(&three_parts(), &[0, 3, 4, 5, 1], ChordBars::Two),
            first_bar: 0,
        },
        &mut sink,
    );
    drain(&mut engine);
    // warm-up: a few bars
    let warm_end = BAR_120 * 4;
    while now < warm_end {
        now += BLOCK;
        engine.poll_into(now, &mut sink);
    }
    let mut events = 0u64;
    let end = now + BAR_120 * 1000;
    let calls = measure(|| {
        let mut count = |_: Timed| events += 1;
        while now < end {
            now += BLOCK;
            engine.poll_into(now, &mut count);
        }
    });
    assert_eq!(calls, 0, "heap calls over 1000 bars");
    assert_eq!(engine.state().bar, 1004);
    // 1000 bars: 96 pulses each plus the notes of the three parts
    assert!(events > 1000 * 96 * 2, "{events} events");
}

#[test]
fn real_time_commands_do_not_allocate() {
    let mut engine = Engine::new(Config::default());
    let mut now = Duration::ZERO;
    let mut events = 0u64;
    let mut sink = |_: Timed| events += 1;
    engine.handle_into(now, Cmd::SetSync(sync_on()), &mut sink);
    // the plans are built (and later dropped) off the real-time path
    let mut plans: Vec<Box<Plan>> = Vec::new();
    for i in 0..44 {
        let degrees: &[usize] = match i % 3 {
            0 => &[0, 3, 4],
            1 => &[5, 1, 4, 0],
            _ => &[0, 4, 5, 3, 1],
        };
        let bars = [ChordBars::One, ChordBars::Two, ChordBars::Four][i % 3];
        plans.push(plan(&three_parts(), degrees, bars));
    }
    engine.handle_into(
        now,
        Cmd::StartPlan {
            plan: plan(&three_parts(), &[0, 3, 4], ChordBars::One),
            first_bar: 0,
        },
        &mut sink,
    );
    for _ in 0..1000 {
        now += BLOCK;
        engine.poll_into(now, &mut sink);
    }
    drain(&mut engine);

    let pad_route = three_parts()[0].route;
    let mut retired = 0;
    let mut total = 0;
    for round in 0..40u64 {
        let mut cmds = vec![
            Cmd::SetMute {
                part: PartId::Bass,
                muted: true,
            },
            Cmd::SetVelocity {
                part: PartId::Arp,
                velocity: 60 + round as u8,
            },
            Cmd::SetGate {
                part: PartId::Pad,
                gate_permille: 300 + 10 * round as u16,
            },
            Cmd::SetRoute {
                part: PartId::Pad,
                route: Route::new(pad_route.port, 5 + (round % 2) as u8),
            },
            Cmd::SetMute {
                part: PartId::Bass,
                muted: false,
            },
            Cmd::SetBpm(90.0 + round as f64),
            Cmd::Panic,
        ];
        cmds.push(Cmd::ReplacePlan {
            plan: plans.pop().expect("plan"),
            when: [ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence][round as usize % 3],
        });
        if round % 10 == 9 {
            cmds.push(Cmd::Stop);
            cmds.push(Cmd::StartPlan {
                plan: plans.pop().expect("plan"),
                first_bar: round,
            });
        }
        for cmd in cmds {
            total += 1;
            let calls = measure(|| {
                engine.handle_into(now, cmd, &mut sink);
                for _ in 0..97 {
                    now += BLOCK;
                    engine.poll_into(now, &mut sink);
                }
            });
            assert_eq!(calls, 0, "heap calls in round {round}");
            while let Some(old) = engine.take_retired() {
                retired += 1;
                drop(old);
            }
        }
    }
    assert!(total > 300);
    assert!(retired >= 40, "{retired} plans retired");
    assert!(engine.state().playing);
    let calls = measure(|| engine.handle_into(now, Cmd::Stop, &mut sink));
    assert_eq!(calls, 0, "heap calls of the final Stop");
    drain(&mut engine);
    assert!(events > 10_000);
}

#[test]
fn manual_chord_commands_do_not_allocate() {
    let mut engine = Engine::new(Config::default());
    let mut now = Duration::ZERO;
    let mut events = 0u64;
    let mut sink = |_: Timed| events += 1;
    engine.handle_into(now, Cmd::SetSync(sync_on()), &mut sink);
    let mut plans: Vec<Box<Plan>> = (0..4)
        .map(|i| {
            plan(
                &three_parts(),
                &[0, 3, 4, 5, 1],
                [ChordBars::One, ChordBars::Two][i % 2],
            )
        })
        .collect();
    engine.handle_into(now, Cmd::SetManual(true), &mut sink);
    engine.handle_into(
        now,
        Cmd::StartPlan {
            plan: plans.pop().expect("plan"),
            first_bar: 0,
        },
        &mut sink,
    );
    for _ in 0..1000 {
        now += BLOCK;
        engine.poll_into(now, &mut sink);
    }
    drain(&mut engine);

    // replacements of other lengths in manual mode (a held chord past the end, NextSequence
    // waiting for a jump)
    let mut swaps: Vec<Box<Plan>> = (0..15)
        .map(|i| {
            let degrees: &[usize] = [&[0, 3][..], &[5, 1, 4], &[0, 3, 4, 5, 1]][i % 3];
            plan(
                &three_parts(),
                degrees,
                [ChordBars::Two, ChordBars::One][i % 2],
            )
        })
        .collect();
    let mut jumps = 0;
    for round in 0..120u64 {
        let cmd = match round % 8 {
            0 | 3 => Cmd::NextChord,
            1 => Cmd::QueueChord((round % 7) as u8),
            2 => Cmd::SetManual(false),
            4 => Cmd::SetManual(true),
            6 => Cmd::ReplacePlan {
                plan: swaps.pop().expect("plan"),
                when: [ApplyAt::NextBar, ApplyAt::NextSequence, ApplyAt::Immediate]
                    [(round / 8 % 3) as usize],
            },
            7 => Cmd::QueueChord(4),
            _ => Cmd::QueueChord(2),
        };
        let before = engine.state().chord_index;
        let calls = measure(|| {
            engine.handle_into(now, cmd, &mut sink);
            for _ in 0..(50 + round % 200) {
                now += BLOCK;
                engine.poll_into(now, &mut sink);
            }
        });
        assert_eq!(calls, 0, "heap calls in round {round}");
        if engine.state().chord_index != before {
            jumps += 1;
        }
        if round % 40 == 39 {
            let calls = measure(|| engine.handle_into(now, Cmd::Stop, &mut sink));
            assert_eq!(calls, 0, "heap calls of Stop in round {round}");
            let calls = measure(|| {
                engine.handle_into(
                    now,
                    Cmd::StartPlan {
                        plan: plans.pop().expect("plan"),
                        first_bar: round,
                    },
                    &mut sink,
                );
            });
            assert_eq!(calls, 0, "heap calls of Start in round {round}");
            drain(&mut engine);
        }
    }
    assert!(jumps > 15, "{jumps} chord changes");
    assert!(engine.state().manual);
    drain(&mut engine);
    assert!(events > 10_000);
}

/// A bridge of two one-bar chords before `degrees`, with a landing on the tonic.
fn bridged(parts: &[PartSpec], degrees: &[usize], chord_bars: ChordBars) -> Box<Plan> {
    let intro = Plan::build(parts, &progression(&[2, 6]), ChordBars::One).expect("valid plan");
    let mut landing = degrees.to_vec();
    landing[0] = 0;
    let landing = Plan::build(parts, &progression(&landing), chord_bars).expect("valid plan");
    Box::new(plan(parts, degrees, chord_bars).with_intro(intro, Some(landing)))
}

#[test]
fn bridges_do_not_allocate() {
    let mut engine = Engine::new(Config::default());
    let mut now = Duration::ZERO;
    let mut events = 0u64;
    let mut bridges = 0u32;
    let mut sink = |_: Timed| events += 1;
    engine.handle_into(now, Cmd::SetSync(sync_on()), &mut sink);
    let degrees: [&[usize]; 3] = [&[5, 1, 4, 0], &[0, 3, 4], &[3, 4, 5, 1, 0]];
    let mut swaps: Vec<Box<Plan>> = (0..60)
        .map(|i| {
            let bars = [ChordBars::One, ChordBars::Two, ChordBars::Four][i % 3];
            bridged(&three_parts(), degrees[i % 3], bars)
        })
        .collect();
    engine.handle_into(
        now,
        Cmd::StartPlan {
            plan: plan(&three_parts(), &[0, 3, 4, 5], ChordBars::One),
            first_bar: 0,
        },
        &mut sink,
    );
    for _ in 0..1000 {
        now += BLOCK;
        engine.poll_into(now, &mut sink);
    }
    drain(&mut engine);
    for round in 0..48u64 {
        let cmd = match round % 8 {
            // a replacement while a bridge plays waits for its end
            0 | 1 | 3 | 5 => Cmd::ReplacePlan {
                plan: swaps.pop().expect("plan"),
                when: ApplyAt::NextBar,
            },
            2 | 4 => Cmd::ReplacePlan {
                plan: swaps.pop().expect("plan"),
                when: ApplyAt::NextSequence,
            },
            6 => Cmd::ReplacePlan {
                plan: swaps.pop().expect("plan"),
                when: ApplyAt::Immediate,
            },
            _ => Cmd::SetMute {
                part: PartId::Arp,
                muted: round % 16 == 7,
            },
        };
        let calls = measure(|| {
            engine.handle_into(now, cmd, &mut sink);
            for _ in 0..(200 + round % 300) {
                now += BLOCK;
                engine.poll_into(now, &mut sink);
                if engine.state().bridge.is_some() {
                    bridges += 1;
                }
            }
        });
        assert_eq!(calls, 0, "heap calls in round {round}");
        drain(&mut engine);
        if round % 16 == 15 {
            let calls = measure(|| {
                engine.handle_into(now, Cmd::Stop, &mut sink);
                engine.handle_into(
                    now,
                    Cmd::StartPlan {
                        plan: swaps.pop().expect("plan"),
                        first_bar: round,
                    },
                    &mut sink,
                );
            });
            assert_eq!(calls, 0, "heap calls of Stop and Start in round {round}");
            drain(&mut engine);
        }
    }
    assert!(bridges > 1000, "{bridges} blocks inside a bridge");
    assert!(engine.state().playing);
    let calls = measure(|| engine.handle_into(now, Cmd::Stop, &mut sink));
    assert_eq!(calls, 0, "heap calls of the final Stop");
    drain(&mut engine);
    assert!(events > 10_000);
}

#[test]
fn manual_bridges_and_chains_do_not_allocate() {
    let mut engine = Engine::new(Config::default());
    let mut now = Duration::ZERO;
    let mut events = 0u64;
    let mut bridges = 0u32;
    let mut sink = |_: Timed| events += 1;
    engine.handle_into(now, Cmd::SetSync(sync_on()), &mut sink);
    engine.handle_into(now, Cmd::SetManual(true), &mut sink);
    let degrees: [&[usize]; 3] = [&[5, 1, 4, 0], &[0, 3, 4], &[3, 4, 5, 1, 0]];
    let mut swaps: Vec<Box<Plan>> = (0..80)
        .map(|i| {
            let bars = [ChordBars::One, ChordBars::Two, ChordBars::Four][i % 3];
            if i % 5 == 4 {
                plan(&three_parts(), degrees[i % 3], bars)
            } else {
                bridged(&three_parts(), degrees[i % 3], bars)
            }
        })
        .collect();
    engine.handle_into(
        now,
        Cmd::StartPlan {
            plan: plan(&three_parts(), &[0, 3, 4, 5], ChordBars::One),
            first_bar: 0,
        },
        &mut sink,
    );
    for _ in 0..1000 {
        now += BLOCK;
        engine.poll_into(now, &mut sink);
    }
    drain(&mut engine);
    for round in 0..96u64 {
        let cmd = match round % 8 {
            // replacements in a row chain their bridges
            0 | 1 | 4 => Cmd::ReplacePlan {
                plan: swaps.pop().expect("plan"),
                when: ApplyAt::NextBar,
            },
            2 => Cmd::QueueChord((round % 3) as u8),
            3 => Cmd::NextChord,
            5 => Cmd::ReplacePlan {
                plan: swaps.pop().expect("plan"),
                when: ApplyAt::NextSequence,
            },
            6 => Cmd::SetManual(round % 16 != 6),
            _ => Cmd::SetMute {
                part: PartId::Arp,
                muted: round % 16 == 7,
            },
        };
        let calls = measure(|| {
            engine.handle_into(now, cmd, &mut sink);
            for _ in 0..(150 + round % 250) {
                now += BLOCK;
                engine.poll_into(now, &mut sink);
                if engine.state().bridge.is_some() {
                    bridges += 1;
                }
            }
        });
        assert_eq!(calls, 0, "heap calls in round {round}");
        drain(&mut engine);
    }
    assert!(bridges > 1000, "{bridges} blocks inside a bridge");
    let calls = measure(|| engine.handle_into(now, Cmd::Stop, &mut sink));
    assert_eq!(calls, 0, "heap calls of the final Stop");
    drain(&mut engine);
    assert!(events > 10_000);
}

/// Polls `bars` bars in blocks; returns the blocks that played a landing.
fn play_bars(
    engine: &mut Engine,
    now: &mut Duration,
    bars: u32,
    sink: &mut impl FnMut(Timed),
) -> u32 {
    let mut landing = 0;
    let end = *now + BAR_120 * bars;
    while *now < end {
        *now += BLOCK;
        engine.poll_into(*now, &mut *sink);
        if engine.state().landing {
            landing += 1;
        }
    }
    landing
}

#[test]
fn landings_do_not_allocate() {
    let hold = |mut parts: Vec<PartSpec>| {
        parts[0].rhythm = Rhythm::Hold;
        parts[1].rhythm = Rhythm::Hold;
        parts
    };
    for manual in [false, true] {
        for parts in [three_parts(), hold(three_parts())] {
            let mut engine = Engine::new(Config::default());
            let mut now = Duration::ZERO;
            let mut events = 0u64;
            let mut landing = 0u32;
            let mut sink = |_: Timed| events += 1;
            engine.handle_into(now, Cmd::SetSync(sync_on()), &mut sink);
            engine.handle_into(now, Cmd::SetManual(manual), &mut sink);
            let mut swaps: Vec<Box<Plan>> = [ChordBars::Two, ChordBars::One, ChordBars::Four]
                .into_iter()
                .map(|bars| bridged(&parts, &[5, 1, 4, 0], bars))
                .collect();
            let other = plan(&parts, &[3, 4, 5, 1], ChordBars::One);
            let first = plan(&parts, &[0, 3, 4, 5], ChordBars::One);
            let restart = plan(&parts, &[0, 3, 4, 5], ChordBars::One);
            let calls = measure(|| {
                engine.handle_into(
                    now,
                    Cmd::StartPlan {
                        plan: first,
                        first_bar: 0,
                    },
                    &mut sink,
                );
                let replace = |plan| Cmd::ReplacePlan {
                    plan,
                    when: ApplyAt::NextBar,
                };
                // a landing that ends by itself (auto) or with a jump (manual)
                engine.handle_into(now, replace(swaps.pop().expect("plan")), &mut sink);
                landing += play_bars(&mut engine, &mut now, 5, &mut sink);
                engine.handle_into(
                    now,
                    Cmd::SetMute {
                        part: PartId::Bass,
                        muted: true,
                    },
                    &mut sink,
                );
                engine.handle_into(
                    now,
                    Cmd::SetMute {
                        part: PartId::Bass,
                        muted: false,
                    },
                    &mut sink,
                );
                engine.handle_into(now, Cmd::NextChord, &mut sink);
                landing += play_bars(&mut engine, &mut now, 6, &mut sink);
                // a landing ended by another plan
                engine.handle_into(now, replace(swaps.pop().expect("plan")), &mut sink);
                landing += play_bars(&mut engine, &mut now, 3, &mut sink);
                engine.handle_into(
                    now,
                    Cmd::ReplacePlan {
                        plan: other,
                        when: ApplyAt::Immediate,
                    },
                    &mut sink,
                );
                landing += play_bars(&mut engine, &mut now, 2, &mut sink);
                // a landing ended by Stop and Start
                engine.handle_into(now, replace(swaps.pop().expect("plan")), &mut sink);
                landing += play_bars(&mut engine, &mut now, 3, &mut sink);
                engine.handle_into(now, Cmd::Stop, &mut sink);
                engine.handle_into(
                    now,
                    Cmd::StartPlan {
                        plan: restart,
                        first_bar: 0,
                    },
                    &mut sink,
                );
                landing += play_bars(&mut engine, &mut now, 2, &mut sink);
                engine.handle_into(now, Cmd::Stop, &mut sink);
            });
            assert_eq!(calls, 0, "heap calls, manual {manual}");
            drain(&mut engine);
            assert!(
                landing > 3 * 375,
                "manual {manual}: {landing} blocks of a landing"
            );
            assert!(events > 1000);
        }
    }
}

/// Deterministic xorshift generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }
}

fn random_rhythm(rng: &mut Rng) -> Rhythm {
    steps(
        rng.pick(&Rate::ALL),
        50 + rng.below(900) as u16,
        rng.pick(&[Accent::Flat, Accent::OnBeat]),
    )
}

fn random_parts(rng: &mut Rng) -> Vec<PartSpec> {
    let mut parts = Vec::new();
    if rng.below(4) != 0 {
        parts.push(PartSpec {
            rhythm: if rng.below(3) == 0 {
                Rhythm::Hold
            } else {
                random_rhythm(rng)
            },
            velocity: 40 + rng.below(80) as u8,
            ..PartSpec::pad(PadConfig {
                voices: 1 + rng.below(8) as usize,
                ..PadConfig::default()
            })
        });
    }
    if rng.below(4) != 0 {
        parts.push(PartSpec {
            rhythm: if rng.below(2) == 0 {
                Rhythm::Hold
            } else {
                random_rhythm(rng)
            },
            ..PartSpec::bass(BassConfig {
                trigger: rng.pick(&[BassTrigger::Root, BassTrigger::Chord]),
                octave: 2,
                notes: rng.pick(&[
                    BassNotes::Root,
                    BassNotes::RootOct,
                    BassNotes::RootFifth,
                    BassNotes::RootFifthOct,
                ]),
            })
        });
    }
    if parts.is_empty() || rng.below(3) != 0 {
        parts.push(PartSpec {
            rhythm: random_rhythm(rng),
            ..PartSpec::arp(ArpConfig {
                pattern: rng.pick(&[
                    ArpPattern::Up,
                    ArpPattern::Down,
                    ArpPattern::UpDown,
                    ArpPattern::UpDownInclusive,
                    ArpPattern::Random,
                ]),
                octaves: 1 + rng.below(3) as u8,
                restart: rng.pick(&[ArpRestart::PerChord, ArpRestart::Free]),
                ratchet: 1 + rng.below(4) as u8,
                ..ArpConfig::default()
            })
        });
    }
    parts
}

fn random_degrees(rng: &mut Rng) -> Vec<usize> {
    (0..2 + rng.below(5))
        .map(|_| rng.below(7) as usize)
        .collect()
}

fn random_chord_bars(rng: &mut Rng) -> ChordBars {
    rng.pick(&[ChordBars::One, ChordBars::Two, ChordBars::Four])
}

fn random_part(rng: &mut Rng) -> PartId {
    rng.pick(&PartId::ALL)
}

/// A random command of the scenario, in its parts-based form.
fn random_cmd(rng: &mut Rng, sync: bool) -> Cmd {
    match rng.below(14) {
        0 | 1 => Cmd::ReplaceParts {
            parts: random_parts(rng),
            progression: progression(&random_degrees(rng)),
            chord_bars: random_chord_bars(rng),
            when: rng.pick(&[ApplyAt::Immediate, ApplyAt::NextBar, ApplyAt::NextSequence]),
        },
        2 => Cmd::SetMute {
            part: random_part(rng),
            muted: rng.below(2) == 0,
        },
        3 => Cmd::SetVelocity {
            part: random_part(rng),
            velocity: rng.below(140) as u8,
        },
        4 | 5 => Cmd::SetGate {
            part: random_part(rng),
            gate_permille: rng.below(1100) as u16,
        },
        6 => Cmd::SetRoute {
            part: random_part(rng),
            route: Route::new(rng.below(3) as usize, rng.below(4) as u8),
        },
        7 => Cmd::SetBpm(60.0 + rng.below(200) as f64),
        8 => Cmd::Panic,
        9 => Cmd::SetSync(SyncConfig {
            enabled: sync || rng.below(4) == 0,
            targets: PortSet::single(SYNC_PORT),
        }),
        10 => Cmd::Stop,
        11 => Cmd::StartPartsAt {
            parts: random_parts(rng),
            progression: progression(&random_degrees(rng)),
            chord_bars: random_chord_bars(rng),
            first_bar: rng.below(64),
        },
        _ => Cmd::StartParts {
            parts: random_parts(rng),
            progression: progression(&random_degrees(rng)),
            chord_bars: random_chord_bars(rng),
        },
    }
}

/// The real-time form of a command: parts-based commands carry their prebuilt plan.
fn prebuilt(cmd: Cmd) -> Cmd {
    match cmd {
        Cmd::StartParts {
            parts,
            progression,
            chord_bars,
        } => match Plan::build(&parts, &progression, chord_bars) {
            Some(plan) => Cmd::StartPlan {
                plan: Box::new(plan),
                first_bar: 0,
            },
            None => Cmd::StartParts {
                parts,
                progression,
                chord_bars,
            },
        },
        Cmd::StartPartsAt {
            parts,
            progression,
            chord_bars,
            first_bar,
        } => match Plan::build(&parts, &progression, chord_bars) {
            Some(plan) => Cmd::StartPlan {
                plan: Box::new(plan),
                first_bar,
            },
            None => Cmd::StartPartsAt {
                parts,
                progression,
                chord_bars,
                first_bar,
            },
        },
        Cmd::ReplaceParts {
            parts,
            progression,
            chord_bars,
            when,
        } => match Plan::build(&parts, &progression, chord_bars) {
            Some(plan) => Cmd::ReplacePlan {
                plan: Box::new(plan),
                when,
            },
            None => Cmd::ReplaceParts {
                parts,
                progression,
                chord_bars,
                when,
            },
        },
        other => other,
    }
}

/// FNV-1a over a stable encoding of the event stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Digest {
    hash: u64,
    events: u64,
}

impl Digest {
    fn new() -> Self {
        Self {
            hash: 0xCBF2_9CE4_8422_2325,
            events: 0,
        }
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.hash = (self.hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    }

    fn add(&mut self, t: &Timed) {
        self.events += 1;
        self.bytes(&(t.at.as_nanos() as u64).to_le_bytes());
        let route = |r: Route| [r.port as u8, r.channel];
        match t.action {
            Action::NoteOn {
                route: r,
                note,
                velocity,
            } => {
                self.bytes(&[1]);
                self.bytes(&route(r));
                self.bytes(&[note, velocity]);
            }
            Action::NoteOff { route: r, note } => {
                self.bytes(&[2]);
                self.bytes(&route(r));
                self.bytes(&[note]);
            }
            Action::AllNotesOff { port } => {
                self.bytes(&[3, port.map_or(255, |p| p as u8)]);
            }
            Action::ChannelNotesOff { route: r } => {
                self.bytes(&[4]);
                self.bytes(&route(r));
            }
            Action::Realtime { ports, byte } => {
                self.bytes(&[5, byte]);
                for p in ports.iter() {
                    self.bytes(&[p as u8]);
                }
            }
        }
    }
}

/// Runs a random scenario of `bars` bars (120 BPM nominal) through the allocating API or the
/// real-time one; returns the digest of everything emitted.
fn run_scenario(seed: u64, bars: u32, real_time: bool) -> Digest {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let sync = seed.is_multiple_of(2);
    let mut engine = Engine::new(Config::default());
    let mut digest = Digest::new();
    let mut now = Duration::ZERO;
    let mut cmds = vec![
        Cmd::SetSync(SyncConfig {
            enabled: sync,
            targets: PortSet::single(SYNC_PORT),
        }),
        Cmd::StartParts {
            parts: random_parts(&mut rng),
            progression: progression(&random_degrees(&mut rng)),
            chord_bars: random_chord_bars(&mut rng),
        },
    ];
    let end = BAR_120 * bars;
    while now < end {
        if rng.below(300) == 0 {
            cmds.push(random_cmd(&mut rng, sync));
        }
        for cmd in cmds.drain(..) {
            if real_time {
                engine.handle_into(now, prebuilt(cmd), |t| digest.add(&t));
                drain(&mut engine);
            } else {
                for t in engine.handle(now, cmd) {
                    digest.add(&t);
                }
            }
        }
        if real_time {
            engine.poll_into(now, |t| digest.add(&t));
        } else {
            for t in engine.poll(now) {
                digest.add(&t);
            }
        }
        // irregular blocks, so commands land anywhere in a bar
        now += BLOCK + Duration::from_nanos(rng.below(3) * 1_777_777);
    }
    digest
}

/// Digests of the allocating API recorded before the real-time API existed: the event stream
/// must never change.
const GOLDEN: [(u64, Digest); 8] = [
    (
        1,
        // an Immediate swap at 193.086 s releases the Hold Bass before the Pad's retrigger
        Digest {
            hash: 0xDFB7_5BC4_AEC5_F922,
            events: 17500,
        },
    ),
    (
        2,
        Digest {
            hash: 0x7B53_A0F8_2D8A_D2DD,
            events: 48005,
        },
    ),
    (
        3,
        Digest {
            hash: 0x2805_C713_BA2E_9B2C,
            events: 27111,
        },
    ),
    (
        4,
        Digest {
            hash: 0x1680_5DBB_E8C9_F306,
            events: 42485,
        },
    ),
    (
        5,
        Digest {
            hash: 0x8788_9A4A_A0DB_0040,
            events: 12269,
        },
    ),
    (
        6,
        Digest {
            hash: 0xB33F_102D_F5EE_0216,
            events: 42575,
        },
    ),
    (
        7,
        Digest {
            hash: 0x60BE_CA78_8BCD_F336,
            events: 19557,
        },
    ),
    (
        8,
        Digest {
            hash: 0x8092_532C_D6BC_7F33,
            events: 39457,
        },
    ),
];

#[test]
fn real_time_api_emits_the_same_stream_as_the_allocating_one() {
    for (seed, golden) in GOLDEN {
        let old = run_scenario(seed, 240, false);
        let new = run_scenario(seed, 240, true);
        assert_eq!(old, golden, "allocating API, seed {seed}");
        assert_eq!(new, golden, "real-time API, seed {seed}");
        assert!(golden.events > 10_000, "seed {seed}: {golden:?}");
    }
}

#[test]
fn the_probe_sees_allocations() {
    let mut engine = Engine::new(Config::default());
    let calls = measure(|| {
        let events = engine.handle(
            Duration::ZERO,
            Cmd::StartParts {
                parts: three_parts(),
                progression: progression(&[0, 3, 4]),
                chord_bars: ChordBars::One,
            },
        );
        assert!(!events.is_empty());
    });
    assert!(calls > 0);
}
