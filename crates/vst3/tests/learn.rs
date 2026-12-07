//! MIDI learn input of the plugin: the mapping from nice-plug events to messages and the
//! audio-thread path that applies a mapped message to the parameter slots. The host-level path is
//! covered in `factory.rs`.

use impro_plugin::learn::{CcMemory, Mapping, MidiMsg, Source, SourceKind, Target};
use impro_plugin::{ParamKind, PARAMS};
use impro_vst3::midi_message;
use impro_vst3::params::ImproParams;
use nice_plug::midi::{Channel, Key, NoteEvent, VoiceID};

fn index_of(pred: impl Fn(&ParamKind) -> bool) -> usize {
    PARAMS.iter().position(|p| pred(&p.kind)).expect("param")
}

fn cc(number: u8, value: u8) -> MidiMsg {
    MidiMsg {
        kind: SourceKind::Cc,
        number,
        channel: 0,
        value,
    }
}

fn note(number: u8) -> MidiMsg {
    MidiMsg {
        kind: SourceKind::Note,
        number,
        channel: 0,
        value: 100,
    }
}

fn map(params: &ImproParams, entries: &[(SourceKind, u8, usize)]) {
    let mut map = impro_plugin::learn::LearnMap::new();
    for &(kind, number, index) in entries {
        map.insert(Mapping {
            source: Source {
                kind,
                number,
                channel: 0,
            },
            target: Target::param(PARAMS[index].key).unwrap(),
        });
    }
    params.learn().table.load(&map);
}

#[test]
fn mapped_cc_sets_the_parameter_and_unmapped_does_nothing() {
    let params = ImproParams::default();
    let float = index_of(|k| matches!(k, ParamKind::Float { .. }));
    let (lo, hi) = PARAMS[float].range();
    map(&params, &[(SourceKind::Cc, 20, float)]);
    let mut mem = CcMemory::new();
    let before = params.snapshot();

    params.apply_midi(&mut mem, &cc(21, 127));
    assert_eq!(params.snapshot(), before, "unmapped CC changes nothing");

    params.apply_midi(&mut mem, &cc(20, 127));
    assert!((params.value(float) - hi).abs() < 1e-3);
    params.apply_midi(&mut mem, &cc(20, 0));
    assert!((params.value(float) - lo).abs() < 1e-3);
    assert_ne!(params.learn().shared.take_dirty() & (1 << float), 0);
}

#[test]
fn note_on_toggles_a_bool_and_fires_a_trigger() {
    let params = ImproParams::default();
    let boolean = index_of(|k| matches!(k, ParamKind::Bool));
    let trigger = index_of(|k| matches!(k, ParamKind::Trigger));
    let cc_trigger = PARAMS
        .iter()
        .rposition(|p| matches!(p.kind, ParamKind::Trigger))
        .unwrap();
    assert_ne!(trigger, cc_trigger, "a target has one source");
    map(
        &params,
        &[
            (SourceKind::Note, 36, boolean),
            (SourceKind::Note, 37, trigger),
            (SourceKind::Cc, 38, cc_trigger),
        ],
    );
    let mut mem = CcMemory::new();
    let start = params.value(boolean);

    params.apply_midi(&mut mem, &note(36));
    assert_eq!(params.value(boolean), 1.0 - start);
    params.apply_midi(&mut mem, &note(36));
    assert_eq!(params.value(boolean), start);

    assert_eq!(params.trigger_edges(trigger), Some(0));
    params.apply_midi(&mut mem, &note(37));
    assert_eq!(params.trigger_edges(trigger), Some(1));
    params.apply_midi(&mut mem, &note(35));
    assert_eq!(params.trigger_edges(trigger), Some(1), "unmapped note");

    params.apply_midi(&mut mem, &cc(38, 127));
    params.apply_midi(&mut mem, &cc(38, 127));
    assert_eq!(
        params.trigger_edges(cc_trigger),
        Some(1),
        "one edge per crossing"
    );
    params.apply_midi(&mut mem, &cc(38, 0));
    params.apply_midi(&mut mem, &cc(38, 127));
    assert_eq!(params.trigger_edges(cc_trigger), Some(2));
}

#[test]
fn omni_ignores_the_channel() {
    let params = ImproParams::default();
    let float = index_of(|k| matches!(k, ParamKind::Float { .. }));
    map(&params, &[(SourceKind::Cc, 20, float)]);
    let mut mem = CcMemory::new();
    let other = MidiMsg {
        channel: 5,
        ..cc(20, 127)
    };
    let before = params.value(float);
    params.apply_midi(&mut mem, &other);
    assert_eq!(params.value(float), before);
    params.learn().set_omni(true);
    params.apply_midi(&mut mem, &other);
    assert_ne!(params.value(float), before);
}

#[test]
fn armed_learn_captures_the_source_without_applying_it() {
    let params = ImproParams::default();
    let float = index_of(|k| matches!(k, ParamKind::Float { .. }));
    map(&params, &[(SourceKind::Cc, 20, float)]);
    let mut mem = CcMemory::new();
    let before = params.snapshot();
    let shared = &params.learn().shared;

    shared.arm();
    assert!(shared.is_armed());
    params.apply_midi(&mut mem, &cc(20, 127));
    assert_eq!(params.snapshot(), before, "captured, not applied");
    assert!(!shared.is_armed());
    assert_eq!(
        shared.take_captured(),
        Some(Source {
            kind: SourceKind::Cc,
            number: 20,
            channel: 0
        })
    );
    assert_eq!(shared.take_captured(), None);

    shared.arm();
    shared.cancel();
    params.apply_midi(&mut mem, &cc(20, 127));
    assert_ne!(params.snapshot(), before, "applied again after cancel");
}

#[test]
fn host_events_become_messages() {
    let cc_event = NoteEvent::MidiCC {
        timing: 3,
        channel: 2,
        cc: 74,
        value: 0.5,
    };
    assert_eq!(
        midi_message(&cc_event),
        Some(MidiMsg {
            kind: SourceKind::Cc,
            number: 74,
            channel: 2,
            value: 64
        })
    );
    let on = |velocity| NoteEvent::<()>::NoteOn {
        timing: 0,
        voice_id: VoiceID::Wildcard,
        channel: Channel::Number(1),
        key: Key::Number(60),
        velocity,
    };
    assert_eq!(
        midi_message(&on(0.8)),
        Some(MidiMsg {
            kind: SourceKind::Note,
            number: 60,
            channel: 1,
            value: 102
        })
    );
    assert_eq!(midi_message(&on(0.0)), None, "velocity 0 is a Note Off");
    assert_eq!(midi_message(&on(0.001)).map(|m| m.value), Some(1));
    let off = NoteEvent::<()>::NoteOff {
        timing: 0,
        voice_id: VoiceID::Wildcard,
        channel: Channel::Number(1),
        key: Key::Number(60),
        velocity: 0.0,
    };
    assert_eq!(midi_message(&off), None);
    let bend = NoteEvent::<()>::MidiPitchBend {
        timing: 0,
        channel: 0,
        value: 0.5,
    };
    assert_eq!(midi_message(&bend), None);
}
