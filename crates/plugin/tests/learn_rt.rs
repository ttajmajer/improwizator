use impro_plugin::learn::{
    CcMemory, Effect, LearnMap, Mapping, MidiMsg, Source, SourceKind, Target,
};
use impro_plugin::learn_rt::{process_message, LearnShared, LearnTable};
use impro_plugin::PARAMS;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn kind(rng: &mut Rng) -> SourceKind {
    if rng.below(2) == 0 {
        SourceKind::Cc
    } else {
        SourceKind::Note
    }
}

fn random_map(rng: &mut Rng) -> LearnMap {
    let mut map = LearnMap::new();
    for _ in 0..rng.below(25) {
        let source = Source {
            kind: kind(rng),
            number: rng.below(10) as u8,
            channel: rng.below(4) as u8,
        };
        let clash = map
            .iter()
            .any(|m| m.source.kind == source.kind && m.source.number == source.number);
        if clash {
            continue;
        }
        let target = Target::Param(PARAMS[rng.below(PARAMS.len() as u64) as usize].key);
        map.insert(Mapping { source, target });
    }
    map
}

fn random_msg(rng: &mut Rng) -> MidiMsg {
    let kind = kind(rng);
    let value = match kind {
        SourceKind::Cc => rng.below(128) as u8,
        SourceKind::Note => 1 + rng.below(127) as u8,
    };
    MidiMsg {
        kind,
        number: rng.below(10) as u8,
        channel: rng.below(4) as u8,
        value,
    }
}

#[test]
fn params_fit_dirty_mask() {
    assert!(PARAMS.len() <= 64);
}

#[test]
fn matches_learn_map_resolve() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut hits = 0;
    for _ in 0..200 {
        let map = random_map(&mut rng);
        let table = LearnTable::new();
        table.load(&map);
        let shared = LearnShared::new();
        let (mut expected_mem, mut actual_mem) = (CcMemory::new(), CcMemory::new());
        for _ in 0..400 {
            let msg = random_msg(&mut rng);
            let omni = rng.below(2) == 0;
            let expected = map.resolve(&msg, omni, &mut expected_mem);
            let actual = process_message(&table, &shared, omni, &mut actual_mem, &msg);
            assert_eq!(actual, expected, "msg {msg:?} omni {omni}");
            hits += usize::from(expected.is_some());
        }
        assert_eq!(expected_mem, actual_mem);
    }
    assert!(hits > 1000, "test exercised too few effects: {hits}");
}

#[test]
fn load_skips_action_and_app_and_clears_old_entries() {
    use impro_plugin::learn::{Action, AppParam};
    let cc = |n| Source {
        kind: SourceKind::Cc,
        number: n,
        channel: 0,
    };
    let mut map = LearnMap::new();
    map.insert(Mapping {
        source: cc(1),
        target: Target::Action(Action::Panic),
    });
    map.insert(Mapping {
        source: cc(2),
        target: Target::App(AppParam::Bpm),
    });
    map.insert(Mapping {
        source: cc(3),
        target: Target::param("pad.velocity").unwrap(),
    });
    let table = LearnTable::new();
    let shared = LearnShared::new();
    let mut mem = CcMemory::new();
    table.load(&map);
    let msg = |n| MidiMsg {
        kind: SourceKind::Cc,
        number: n,
        channel: 0,
        value: 100,
    };
    assert!(process_message(&table, &shared, false, &mut mem, &msg(1)).is_none());
    assert!(process_message(&table, &shared, false, &mut mem, &msg(2)).is_none());
    assert!(process_message(&table, &shared, false, &mut mem, &msg(3)).is_some());
    table.load(&LearnMap::new());
    assert!(process_message(&table, &shared, false, &mut mem, &msg(3)).is_none());
}

#[test]
fn same_number_on_two_channels_first_wins() {
    let src = |channel| Source {
        kind: SourceKind::Cc,
        number: 74,
        channel,
    };
    let mut map = LearnMap::new();
    map.insert(Mapping {
        source: src(0),
        target: Target::param("pad.velocity").unwrap(),
    });
    map.insert(Mapping {
        source: src(1),
        target: Target::param("pad.voices").unwrap(),
    });
    let table = LearnTable::new();
    table.load(&map);
    let shared = LearnShared::new();
    let mut mem = CcMemory::new();
    let msg = |channel| MidiMsg {
        kind: SourceKind::Cc,
        number: 74,
        channel,
        value: 90,
    };
    let first = process_message(&table, &shared, false, &mut mem, &msg(0));
    assert!(matches!(first, Some(Effect::SetParam { .. })));
    assert!(process_message(&table, &shared, false, &mut mem, &msg(1)).is_none());
    let omni = process_message(&table, &shared, true, &mut mem, &msg(1));
    assert_eq!(omni, map.resolve(&msg(1), true, &mut CcMemory::new()));
}

#[test]
fn armed_captures_then_resolves_normally() {
    let mut map = LearnMap::new();
    let source = Source {
        kind: SourceKind::Cc,
        number: 7,
        channel: 2,
    };
    map.insert(Mapping {
        source,
        target: Target::param("pad.velocity").unwrap(),
    });
    let table = LearnTable::new();
    table.load(&map);
    let shared = LearnShared::new();
    let mut mem = CcMemory::new();
    let msg = MidiMsg {
        kind: SourceKind::Cc,
        number: 7,
        channel: 2,
        value: 127,
    };
    assert!(shared.take_captured().is_none());
    shared.arm();
    assert!(shared.is_armed());
    assert_eq!(
        process_message(&table, &shared, false, &mut mem, &msg),
        None
    );
    assert!(!shared.is_armed());
    assert_eq!(shared.take_dirty(), 0);
    assert_eq!(shared.take_captured(), Some(source));
    assert_eq!(shared.take_captured(), None);
    assert!(matches!(
        process_message(&table, &shared, false, &mut mem, &msg),
        Some(Effect::SetParam { .. })
    ));

    let note = MidiMsg {
        kind: SourceKind::Note,
        number: 60,
        channel: 15,
        value: 100,
    };
    shared.arm();
    process_message(&table, &shared, false, &mut mem, &note);
    assert_eq!(
        shared.take_captured(),
        Some(Source {
            kind: SourceKind::Note,
            number: 60,
            channel: 15
        })
    );

    shared.arm();
    process_message(&table, &shared, false, &mut mem, &note);
    shared.cancel();
    assert!(!shared.is_armed());
    assert_eq!(shared.take_captured(), None);
}

#[test]
fn dirty_marks_set_param_and_toggle_only() {
    let index_of = |key| PARAMS.iter().position(|p| p.key == key).unwrap();
    let bool_key = PARAMS
        .iter()
        .find(|p| matches!(p.kind, impro_plugin::ParamKind::Bool))
        .unwrap()
        .key;
    let trigger_key = PARAMS
        .iter()
        .find(|p| matches!(p.kind, impro_plugin::ParamKind::Trigger))
        .unwrap()
        .key;
    let src = |kind, number| Source {
        kind,
        number,
        channel: 0,
    };
    let mut map = LearnMap::new();
    map.insert(Mapping {
        source: src(SourceKind::Cc, 1),
        target: Target::param("pad.velocity").unwrap(),
    });
    map.insert(Mapping {
        source: src(SourceKind::Note, 2),
        target: Target::param(bool_key).unwrap(),
    });
    map.insert(Mapping {
        source: src(SourceKind::Note, 3),
        target: Target::param(trigger_key).unwrap(),
    });
    let table = LearnTable::new();
    table.load(&map);
    let shared = LearnShared::new();
    let mut mem = CcMemory::new();
    let msg = |kind, number| MidiMsg {
        kind,
        number,
        channel: 0,
        value: 100,
    };

    let fire = process_message(&table, &shared, false, &mut mem, &msg(SourceKind::Note, 3));
    assert!(matches!(fire, Some(Effect::Fire { .. })));
    assert_eq!(shared.take_dirty(), 0);

    process_message(&table, &shared, false, &mut mem, &msg(SourceKind::Cc, 1));
    process_message(&table, &shared, false, &mut mem, &msg(SourceKind::Note, 2));
    let expected = (1u64 << index_of("pad.velocity")) | (1u64 << index_of(bool_key));
    assert_eq!(shared.take_dirty(), expected);
    assert_eq!(shared.take_dirty(), 0);
}
