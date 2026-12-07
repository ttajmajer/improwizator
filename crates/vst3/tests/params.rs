use impro_model::i18n::Lang;
use impro_plugin::learn::{CcMemory, LearnConfig, Mapping, MidiMsg, Source, SourceKind, Target};
use impro_plugin::ParamSource;
use impro_plugin::{ParamKind, ParamSpec, PluginState, PARAMS};
use impro_vst3::editor::param_changes;
use impro_vst3::params::{ImproParams, LANG_FIELD, LEARN_FIELD, SIZE_FIELD, STATE_FIELD};
use nice_plug::params::persist::serialize_field;
use nice_plug::prelude::*;
use std::collections::{BTreeMap, HashSet};

fn ptr(params: &ImproParams, spec: &ParamSpec) -> ParamPtr {
    params.by_key(spec.key).expect("param exists")
}

#[test]
fn exposes_every_table_entry_with_stable_ids() {
    assert_eq!(PARAMS.len(), 62);
    let params = ImproParams::default();
    let map = params.param_map();
    assert_eq!(map.len(), 62);
    let ids: HashSet<&str> = map.iter().map(|(id, _, _)| id.as_str()).collect();
    assert_eq!(ids.len(), 62);
    for (spec, (id, p, group)) in PARAMS.iter().zip(&map) {
        assert_eq!(id, spec.key);
        assert_eq!(unsafe { p.name() }, spec.name);
        assert!(!group.is_empty() && !group.contains('/'));
    }
}

#[test]
fn defaults_ranges_and_steps_match_the_table() {
    let params = ImproParams::default();
    for spec in PARAMS {
        let p = ptr(&params, spec);
        let default = unsafe { p.default_normalized_value() };
        assert!(
            (f64::from(default) - spec.normalize(spec.default)).abs() < 1e-6,
            "{}: default {default}",
            spec.key
        );
        let steps = unsafe { p.step_count() };
        match spec.kind {
            ParamKind::Float { .. } => assert_eq!(steps, None, "{}", spec.key),
            _ => assert_eq!(steps, Some(spec.steps() as usize - 1), "{}", spec.key),
        }
        let (lo, hi) = spec.range();
        unsafe {
            assert_eq!(p.preview_plain(0.0) as f64, lo, "{} low end", spec.key);
            assert_eq!(p.preview_plain(1.0) as f64, hi, "{} high end", spec.key);
        }
    }
}

#[test]
fn display_strings_and_labels_match_the_table() {
    let params = ImproParams::default();
    for spec in PARAMS {
        let p = ptr(&params, spec);
        let (lo, hi) = spec.range();
        let values: Vec<f64> = match spec.kind {
            ParamKind::Float { .. } => vec![lo, spec.default, 133.5, hi],
            _ => (lo as i64..=hi as i64).map(|v| v as f64).collect(),
        };
        for v in values {
            let shown = unsafe { p.normalized_value_to_string(spec.normalize(v) as f32, true) };
            assert_eq!(shown, spec.display(v), "{} at {v}", spec.key);
            if let ParamKind::Enum { .. } = spec.kind {
                let back = unsafe { p.string_to_normalized_value(&shown) }.unwrap();
                assert!(
                    (f64::from(back) - spec.normalize(v)).abs() < 1e-6,
                    "{shown}"
                );
            }
        }
    }
}

#[test]
fn normalize_round_trips_through_the_params() {
    let params = ImproParams::default();
    for spec in PARAMS {
        let p = ptr(&params, spec);
        let (lo, hi) = spec.range();
        let values: Vec<f64> = match spec.kind {
            ParamKind::Float { .. } => vec![lo, 97.25, spec.default, hi],
            _ => (lo as i64..=hi as i64).map(|v| v as f64).collect(),
        };
        for v in values {
            let n = unsafe { p.preview_normalized(v as f32) };
            assert!(
                (f64::from(n) - spec.normalize(v)).abs() < 1e-6,
                "{} at {v}",
                spec.key
            );
            let back = unsafe { p.preview_plain(n) };
            assert!(
                (f64::from(back) - spec.denormalize(spec.normalize(v))).abs() < 1e-4,
                "{} at {v}: {back}",
                spec.key
            );
        }
    }
}

fn busy_state() -> PluginState {
    let mut state = PluginState::default();
    for spec in PARAMS {
        let (lo, hi) = spec.range();
        let value = match spec.kind {
            ParamKind::Float { .. } => 133.5,
            _ if spec.default == hi => lo,
            _ => hi,
        };
        spec.set(&mut state, value);
    }
    state.setup.params.seed = 0xdead_beef_1234_5678;
    state
}

#[test]
fn state_round_trips_through_serialize_and_deserialize_fields() {
    let state = busy_state();
    assert_ne!(state, PluginState::default());

    let params = ImproParams::default();
    params.apply_state(&state);
    assert_eq!(params.snapshot(), state);

    let fields = params.serialize_fields();
    assert!(fields.contains_key(STATE_FIELD));

    let restored = ImproParams::default();
    assert_eq!(restored.snapshot(), PluginState::default());
    restored.deserialize_fields(&fields);
    assert_eq!(restored.snapshot(), state);
    assert_eq!(restored.seed(), 0xdead_beef_1234_5678);

    for spec in PARAMS {
        let (a, b) = (ptr(&params, spec), ptr(&restored, spec));
        let (a, b) = unsafe {
            (
                a.unmodulated_normalized_value(),
                b.unmodulated_normalized_value(),
            )
        };
        assert_eq!(a, b, "{}", spec.key);
    }
}

#[test]
fn saved_blob_is_the_state_blob() {
    let state = busy_state();
    let params = ImproParams::default();
    params.apply_state(&state);
    let json = &params.serialize_fields()[STATE_FIELD];
    let blob: String = nice_plug::params::persist::deserialize_field(json).unwrap();
    assert_eq!(blob.as_bytes(), state.to_bytes());
    assert!(blob.starts_with("impro-state v1\n"));
    assert!(blob.contains("seed=0xdeadbeef12345678"));
}

#[test]
fn loading_ignores_junk_and_releases_triggers() {
    let params = ImproParams::default();
    let busy = busy_state();
    params.apply_state(&busy);

    let junk = BTreeMap::from([(STATE_FIELD.to_string(), "{not json".to_string())]);
    params.deserialize_fields(&junk);
    let not_a_blob = BTreeMap::from([(STATE_FIELD.to_string(), "\"hello\"".to_string())]);
    params.deserialize_fields(&not_a_blob);
    params.deserialize_fields(&BTreeMap::new());
    assert_eq!(params.snapshot(), busy);

    let apply = params.by_key("trigger.apply").unwrap();
    unsafe { apply._internal_set_normalized_value(1.0) };
    assert_eq!(unsafe { apply.unmodulated_normalized_value() }, 1.0);
    params.deserialize_fields(&params.serialize_fields());
    assert_eq!(unsafe { apply.unmodulated_normalized_value() }, 0.0);
}

#[test]
fn gates_snap_to_five_percent_steps() {
    let params = ImproParams::default();
    let mut state = PluginState::default();
    state.setup.bass.gate_permille = 333;
    state.setup.arp.gate_permille = 874;
    params.apply_state(&state);
    let snap = params.snapshot();
    assert_eq!(snap.setup.bass.gate_permille, 350);
    assert_eq!(snap.setup.arp.gate_permille, 850);
}

#[test]
fn editor_language_and_size_are_saved_with_the_project() {
    let params = ImproParams::default();
    params.set_lang(Lang::Pl);
    assert_eq!(params.editor_size(), None);
    assert!(!params.serialize_fields().contains_key(SIZE_FIELD));
    params.set_editor_size(1300.0, 700.0);
    let fields = params.serialize_fields();
    assert!(fields.contains_key(LANG_FIELD) && fields.contains_key(SIZE_FIELD));

    let restored = ImproParams::default();
    restored.set_lang(Lang::En);
    restored.deserialize_fields(&fields);
    assert_eq!(restored.lang(), Lang::Pl);
    assert_eq!(restored.editor_size(), Some((1300.0, 700.0)));

    // a project saved before the editor existed keeps the defaults
    let old = BTreeMap::from([(STATE_FIELD.to_string(), fields[STATE_FIELD].clone())]);
    let plain = ImproParams::default();
    plain.set_lang(Lang::En);
    plain.deserialize_fields(&old);
    assert_eq!(plain.lang(), Lang::En);
    assert_eq!(plain.editor_size(), None);
}

#[test]
fn a_seed_from_the_editor_is_shown_at_once_and_taken_once() {
    let params = ImproParams::default();
    assert_eq!(params.take_seed_request(), None);
    params.request_seed(42);
    assert_eq!(params.snapshot().setup.params.seed, 42);
    assert_eq!(params.take_seed_request(), Some(42));
    assert_eq!(params.take_seed_request(), None);
}

#[test]
fn editor_changes_normalize_like_the_host_parameters() {
    let params = ImproParams::default();
    let old = PluginState::default();
    for spec in PARAMS {
        if spec.trigger_action().is_some() {
            continue;
        }
        let (lo, hi) = spec.range();
        for value in [lo, hi, (lo + hi) / 2.0] {
            let mut new = old.clone();
            spec.set(&mut new, value);
            for (id, normalized) in param_changes(&old, &new) {
                assert_eq!(id, spec.id);
                let plain = spec.get(&new);
                let host = unsafe { ptr(&params, spec).preview_normalized(plain as f32) };
                assert!(
                    (f64::from(host) - normalized).abs() < 1e-5,
                    "{} = {plain}: editor {normalized}, host {host}",
                    spec.key
                );
            }
        }
    }
}

fn trigger_index(key: &str) -> usize {
    PARAMS.iter().position(|s| s.key == key).unwrap()
}

#[test]
fn fired_trigger_counts_one_edge_however_short_or_long() {
    let params = ImproParams::default();
    let i = trigger_index("trigger.apply");
    assert_eq!(params.trigger_count(i), Some(0));
    params.fire(i);
    for _ in 0..5 {
        assert_eq!(params.trigger_count(i), Some(1));
    }
    params.fire(i);
    assert_eq!(params.trigger_count(i), Some(2));
    assert_eq!(params.trigger_count(trigger_index("pad.voices")), None);
}

#[test]
fn host_held_trigger_counts_one_edge_per_press() {
    let params = ImproParams::default();
    let i = trigger_index("trigger.apply");
    let p = ptr(&params, &PARAMS[i]);
    unsafe { p._internal_set_normalized_value(1.0) };
    for _ in 0..5 {
        assert_eq!(params.trigger_count(i), Some(1));
    }
    unsafe { p._internal_set_normalized_value(0.0) };
    assert_eq!(params.trigger_count(i), Some(1));
    unsafe { p._internal_set_normalized_value(1.0) };
    assert_eq!(params.trigger_count(i), Some(2));
}

fn learn_config() -> LearnConfig {
    let mut cfg = LearnConfig {
        omni: true,
        input: Some("not saved in the plugin".into()),
        ..LearnConfig::default()
    };
    for (kind, number, channel, key) in [
        (SourceKind::Cc, 20, 0, "tempo_fallback"),
        (SourceKind::Note, 36, 3, "trigger.apply"),
    ] {
        cfg.map.insert(Mapping {
            source: Source {
                kind,
                number,
                channel,
            },
            target: Target::param(key).unwrap(),
        });
    }
    cfg
}

fn cc20(value: u8) -> MidiMsg {
    MidiMsg {
        kind: SourceKind::Cc,
        number: 20,
        channel: 0,
        value,
    }
}

#[test]
fn learn_map_round_trips_through_the_saved_fields() {
    let params = ImproParams::default();
    params.learn().set_config(&learn_config());
    let fields = params.serialize_fields();
    assert!(fields.contains_key(LEARN_FIELD));

    let restored = ImproParams::default();
    restored.deserialize_fields(&fields);
    let saved = LearnConfig {
        input: None,
        ..learn_config()
    };
    assert_eq!(restored.learn().config(), saved);
    assert!(restored.learn().omni());
    // the audio-side table was rebuilt: the mapped CC now moves the parameter
    let i = trigger_index("tempo_fallback");
    let before = restored.value(i);
    restored.apply_midi(&mut CcMemory::new(), &cc20(127));
    assert_ne!(restored.value(i), before);
}

#[test]
fn a_state_without_the_learn_field_has_an_empty_map_and_the_same_parameters() {
    let source = ImproParams::default();
    source.apply_state(&busy_state());
    let mut fields = source.serialize_fields();
    fields.remove(LEARN_FIELD);

    let params = ImproParams::default();
    params.learn().set_config(&learn_config());
    params.deserialize_fields(&fields);
    assert_eq!(params.learn().config(), LearnConfig::default());
    assert!(!params.learn().omni());
    assert_eq!(params.snapshot(), source.snapshot());
    let before = params.snapshot();
    params.apply_midi(&mut CcMemory::new(), &cc20(127));
    assert_eq!(params.snapshot(), before, "the audio table was cleared too");
}

#[test]
fn damaged_learn_lines_are_skipped_and_junk_leaves_the_parameters_alone() {
    let source = ImproParams::default();
    source.apply_state(&busy_state());
    let mut fields = source.serialize_fields();
    let text = "impro-learn v1\nomni=1\nmap=cc:1:20=tempo_fallback\nmap=cc:99:1=tempo_fallback\nmap=bogus\nmap=cc:1:21=no.such.key\nnonsense\n";
    fields.insert(LEARN_FIELD.into(), serialize_field(&text).unwrap());

    let params = ImproParams::default();
    params.deserialize_fields(&fields);
    let cfg = params.learn().config();
    assert!(cfg.omni);
    assert_eq!(cfg.map.len(), 1);
    assert_eq!(params.snapshot(), source.snapshot());

    for junk in ["{not json", "42", "\"\""] {
        fields.insert(LEARN_FIELD.into(), junk.into());
        let params = ImproParams::default();
        params.deserialize_fields(&fields);
        assert!(params.learn().config().map.is_empty(), "{junk}");
        assert_eq!(params.snapshot(), source.snapshot(), "{junk}");
    }
}

#[test]
fn a_state_with_the_learn_field_loads_the_same_parameters_as_without() {
    let source = ImproParams::default();
    source.apply_state(&busy_state());
    source.learn().set_config(&learn_config());
    let with = source.serialize_fields();
    let mut without = with.clone();
    without.remove(LEARN_FIELD);

    let a = ImproParams::default();
    a.deserialize_fields(&with);
    let b = ImproParams::default();
    b.deserialize_fields(&without);
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(a.snapshot(), source.snapshot());
}
