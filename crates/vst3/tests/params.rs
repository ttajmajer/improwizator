use impro_plugin::{ParamKind, ParamSpec, PluginState, PARAMS};
use impro_vst3::params::{ImproParams, STATE_FIELD};
use nice_plug::prelude::*;
use std::collections::{BTreeMap, HashSet};

fn ptr(params: &ImproParams, spec: &ParamSpec) -> ParamPtr {
    params.by_key(spec.key).expect("param exists")
}

#[test]
fn exposes_every_table_entry_with_stable_ids() {
    assert_eq!(PARAMS.len(), 44);
    let params = ImproParams::default();
    let map = params.param_map();
    assert_eq!(map.len(), 44);
    let ids: HashSet<&str> = map.iter().map(|(id, _, _)| id.as_str()).collect();
    assert_eq!(ids.len(), 44);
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
    assert_eq!(fields.keys().collect::<Vec<_>>(), [STATE_FIELD]);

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
