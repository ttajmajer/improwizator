use impro_core::{ArpPattern, ArpRestart, BassTrigger, ChordType, Lead, Scale, Style, Voicing};
use impro_engine::{ChordBars, Rate, MAX_BPM, MIN_BPM};
use impro_model::accept::AcceptMode;
use impro_model::logic::{MAX_BARS, MIN_BARS, PHRASE_MAX, PHRASE_MIN, SLIDER_MAX};
use impro_model::logic_parts::{
    build_plan, PartRhythm, Setup, BASS_OCTAVE_MAX, BASS_OCTAVE_MIN, GATE_MAX, GATE_MIN,
};
use impro_plugin::{
    is_rising_edge, param_by_id, param_by_key, ParamKind, PluginState, StateError, TriggerAction,
    PARAMS, STATE_HEADER, TRIGGER_APPLY, TRIGGER_RANDOMIZE_SEED,
};
use std::collections::HashSet;

const GOLDEN: &[u8] = include_bytes!("data/state-v1.txt");

/// Deterministic xorshift64* generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn state_without_triggers(state: &PluginState) -> Vec<f64> {
    PARAMS.iter().map(|p| p.get(state)).collect()
}

fn text(state: &PluginState) -> String {
    String::from_utf8(state.to_bytes()).unwrap()
}

#[test]
fn ids_and_keys_are_unique() {
    let ids: HashSet<u32> = PARAMS.iter().map(|p| p.id).collect();
    let keys: HashSet<&str> = PARAMS.iter().map(|p| p.key).collect();
    assert_eq!(ids.len(), PARAMS.len());
    assert_eq!(keys.len(), PARAMS.len());
    assert!(!keys.contains("seed"), "seed is a state-only key");
    for p in PARAMS {
        assert!(!p.name.is_empty());
        assert_eq!(param_by_id(p.id).unwrap().key, p.key);
        assert_eq!(param_by_key(p.key).unwrap().id, p.id);
    }
}

#[test]
fn defaults_are_in_range_and_equal_the_model_defaults() {
    let default = PluginState::default();
    let mut model = Setup::default();
    model.params.style = Style::Pop;
    assert_eq!(default.setup, model);
    assert_eq!(default.accept, AcceptMode::default());
    for p in PARAMS {
        let (lo, hi) = p.range();
        assert!(
            (lo..=hi).contains(&p.default),
            "{}: default {} outside {lo}..={hi}",
            p.key,
            p.default
        );
        assert_eq!(p.get(&default), p.default, "{}", p.key);
    }
}

#[test]
fn ranges_follow_the_model_constants() {
    let int = |key: &str| match param_by_key(key).unwrap().kind {
        ParamKind::Int { min, max } => (min, max),
        other => panic!("{key}: {other:?}"),
    };
    assert_eq!(int("bars"), (MIN_BARS as i32, MAX_BARS as i32));
    assert_eq!(int("complexity"), (0, i32::from(SLIDER_MAX)));
    assert_eq!(int("tension"), (0, i32::from(SLIDER_MAX)));
    assert_eq!(
        int("phrase"),
        (i32::from(PHRASE_MIN), i32::from(PHRASE_MAX))
    );
    assert_eq!(int("bass.gate"), (i32::from(GATE_MIN), i32::from(GATE_MAX)));
    assert_eq!(int("arp.gate"), (i32::from(GATE_MIN), i32::from(GATE_MAX)));
    assert_eq!(int("bass.octave"), (BASS_OCTAVE_MIN, BASS_OCTAVE_MAX));
    assert_eq!(int("arp.octaves"), (1, 4));
    assert_eq!(int("arp.ratchet"), (1, 4));
    assert_eq!(int("pad.voices"), (1, impro_core::MAX_VOICES as i32));
    assert_eq!(
        param_by_key("tempo_fallback").unwrap().kind,
        ParamKind::Float {
            min: MIN_BPM,
            max: MAX_BPM,
            unit: "BPM"
        }
    );
}

#[test]
fn set_then_get_returns_the_value_at_min_max_and_default() {
    for p in PARAMS {
        if p.kind == ParamKind::Trigger {
            continue;
        }
        let (lo, hi) = p.range();
        for v in [lo, hi, p.default] {
            let mut state = PluginState::default();
            p.set(&mut state, v);
            assert_eq!(p.get(&state), v, "{} at {v}", p.key);
        }
        let mut state = PluginState::default();
        p.set(&mut state, hi + 1000.0);
        assert_eq!(p.get(&state), hi, "{} clamps high", p.key);
        p.set(&mut state, lo - 1000.0);
        assert_eq!(p.get(&state), lo, "{} clamps low", p.key);
        let before = state.clone();
        p.set(&mut state, f64::NAN);
        p.set(&mut state, f64::INFINITY);
        assert_eq!(state, before, "{} ignores non-finite", p.key);
    }
}

#[test]
fn set_changes_only_its_own_parameter() {
    for p in PARAMS {
        if p.kind == ParamKind::Trigger {
            continue;
        }
        let mut state = PluginState::default();
        let other = if p.default == p.range().1 {
            p.range().0
        } else {
            p.range().1
        };
        let before = state_without_triggers(&state);
        p.set(&mut state, other);
        let after = state_without_triggers(&state);
        for (i, q) in PARAMS.iter().enumerate() {
            assert_eq!(
                before[i] != after[i],
                q.id == p.id,
                "{} vs {}",
                p.key,
                q.key
            );
        }
    }
}

#[test]
fn normalize_round_trips_every_value() {
    for p in PARAMS {
        let (lo, hi) = p.range();
        let mut values = vec![lo, hi, p.default];
        if p.steps() > 0 && p.steps() < 200 {
            values.extend((0..p.steps()).map(|i| lo + f64::from(i)));
        }
        for v in values {
            let back = p.denormalize(p.normalize(v));
            assert!((back - v).abs() < 1e-9, "{}: {v} -> {back}", p.key);
        }
    }
}

#[test]
fn enum_labels_and_display() {
    for p in PARAMS {
        if let ParamKind::Enum { labels } = p.kind {
            assert!(labels.len() >= 2, "{}", p.key);
            let unique: HashSet<_> = labels.iter().collect();
            assert_eq!(unique.len(), labels.len(), "{}", p.key);
            assert_eq!(p.display(1.0), labels[1]);
        }
    }
    assert_eq!(param_by_key("scale").unwrap().display(1.0), "Minor");
    assert_eq!(param_by_key("pad.mute").unwrap().display(1.0), "On");
}

#[test]
fn triggers_never_change_the_state() {
    let triggers: Vec<_> = PARAMS
        .iter()
        .filter(|p| p.kind == ParamKind::Trigger)
        .collect();
    assert_eq!(triggers.len(), TriggerAction::COUNT);
    assert_eq!(
        param_by_id(TRIGGER_RANDOMIZE_SEED)
            .unwrap()
            .trigger_action(),
        Some(TriggerAction::RandomizeSeed)
    );
    assert_eq!(
        param_by_id(TRIGGER_APPLY).unwrap().trigger_action(),
        Some(TriggerAction::Apply)
    );
    for p in triggers {
        let mut state = PluginState::default();
        p.set(&mut state, 1.0);
        assert_eq!(state, PluginState::default());
        assert_eq!(p.get(&state), 0.0);
        assert!(!text(&state).contains(p.key));
    }
    assert!(PARAMS
        .iter()
        .filter(|p| p.kind != ParamKind::Trigger)
        .all(|p| p.trigger_action().is_none()));
}

#[test]
fn rising_edge_fires_once() {
    assert!(is_rising_edge(0.0, 1.0));
    assert!(is_rising_edge(0.49, 0.5));
    assert!(!is_rising_edge(1.0, 1.0));
    assert!(!is_rising_edge(1.0, 0.0));
    assert!(!is_rising_edge(0.0, 0.2));
}

#[test]
fn reseed_changes_the_seed_only() {
    let mut state = PluginState::default();
    let before = state.clone();
    state.reseed(123_456_789);
    assert_ne!(state.setup.params.seed, before.setup.params.seed);
    let mut other = state.clone();
    other.reseed(123_456_790);
    assert_ne!(other.setup.params.seed, state.setup.params.seed);
    state.setup.params.seed = before.setup.params.seed;
    assert_eq!(state, before);
}

fn random_state(rng: &mut Rng) -> PluginState {
    let mut state = PluginState::default();
    for p in PARAMS {
        let v = p.denormalize(rng.unit());
        p.set(&mut state, v);
    }
    state.setup.params.seed = rng.next();
    state
}

#[test]
fn random_settings_round_trip_through_the_blob() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for n in 0..200 {
        let state = random_state(&mut rng);
        let blob = state.to_bytes();
        let loaded = PluginState::from_bytes(&blob).unwrap();
        assert_eq!(loaded, state, "setting {n}:\n{}", text(&state));
        assert_eq!(loaded.to_bytes(), blob);
    }
}

#[test]
fn random_settings_still_build_a_plan() {
    let mut rng = Rng(42);
    for _ in 0..50 {
        let state = random_state(&mut rng);
        build_plan(&state.setup).expect("plan");
    }
}

#[test]
fn blob_starts_with_the_header_and_lists_every_parameter() {
    let blob = text(&PluginState::default());
    assert_eq!(blob.lines().next(), Some(STATE_HEADER));
    assert_eq!(STATE_HEADER, "impro-state v1");
    for p in PARAMS.iter().filter(|p| p.kind != ParamKind::Trigger) {
        assert!(blob.contains(&format!("\n{}=", p.key)), "{}", p.key);
    }
    assert!(blob.contains("\nseed=0x0000000000000001\n"));
}

#[test]
fn empty_blob_gives_defaults() {
    assert_eq!(
        PluginState::from_bytes(b"").unwrap(),
        PluginState::default()
    );
    assert_eq!(
        PluginState::from_bytes(b"  \n\n").unwrap(),
        PluginState::default()
    );
    assert_eq!(
        PluginState::from_bytes(STATE_HEADER.as_bytes()).unwrap(),
        PluginState::default()
    );
}

#[test]
fn missing_keys_keep_their_defaults() {
    let state = PluginState::from_bytes(b"impro-state v1\npad.voices=7\n").unwrap();
    let mut expected = PluginState::default();
    expected.setup.pad.voices = 7;
    assert_eq!(state, expected);
}

#[test]
fn unknown_keys_and_garbage_lines_are_ignored() {
    let blob = "impro-state v1\n\
        pad.voices=3\n\
        something.new=1\n\
        garbage without equals\n\
        =5\n\
        pad.velocity=loud\n\
        arp.ratchet=\n\
        \u{0}\u{1}\u{2}\n\
        # a comment\n\
        trigger.apply=1\n\
        seed=zzz\n\
        bass.octave=3\n";
    let state = PluginState::from_bytes(blob.as_bytes()).unwrap();
    let mut expected = PluginState::default();
    expected.setup.pad.voices = 3;
    expected.setup.bass.octave = 3;
    assert_eq!(state, expected);
}

#[test]
fn invalid_utf8_does_not_panic() {
    let mut blob = b"impro-state v1\npad.voices=2\n".to_vec();
    blob.extend_from_slice(&[0xff, 0xfe, b'\n']);
    blob.extend_from_slice(b"bass.octave=1\n");
    let state = PluginState::from_bytes(&blob).unwrap();
    assert_eq!(state.setup.pad.voices, 2);
    assert_eq!(state.setup.bass.octave, 1);
}

#[test]
fn old_blob_without_deco_keys_keeps_decorations_off() {
    let state = PluginState::from_bytes(b"impro-state v1\nkey=2\n").unwrap();
    let d = &state.setup.params.deco;
    assert!(!d.secdom && !d.borrow && !d.tritone && !d.slash && !d.pedal);
    assert_eq!(d.amount, 5);
}

#[test]
fn old_blob_without_manual_key_keeps_it_off() {
    let state = PluginState::from_bytes(b"impro-state v1\nkey=2\n").unwrap();
    assert!(!state.setup.params.manual);
}

#[test]
fn old_blob_without_key_change_key_means_jump() {
    let state = PluginState::from_bytes(b"impro-state v1\nkey=2\n").unwrap();
    assert_eq!(
        state.setup.params.key_change,
        impro_model::logic::KeyChange::Jump
    );
}

#[test]
fn chord_triggers_map_to_actions() {
    use impro_plugin::{TRIGGER_CHORD_1, TRIGGER_CHORD_8, TRIGGER_NEXT_CHORD};
    let action = |id| param_by_id(id).unwrap().trigger_action();
    assert_eq!(action(TRIGGER_NEXT_CHORD), Some(TriggerAction::NextChord));
    assert_eq!(action(TRIGGER_CHORD_1), Some(TriggerAction::Chord(0)));
    assert_eq!(action(TRIGGER_CHORD_8), Some(TriggerAction::Chord(7)));
    assert_eq!(PARAMS.len(), 62);
}

#[test]
fn old_blob_without_rnd_dir_key_keeps_it_off() {
    let state = PluginState::from_bytes(b"impro-state v1\nkey=2\n").unwrap();
    assert!(!state.setup.arp.rnd_dir);
}

#[test]
fn out_of_range_values_are_clamped() {
    let blob = "impro-state v1\n\
        key=99\nscale=-4\nbars=1000\ntempo_fallback=9999\nstyle=7\n\
        pad.velocity=0\npad.channel=40\npad.voices=0\npad.position=1\n\
        bass.gate=5000\nbass.octave=-3\narp.octaves=9\narp.ratchet=0\narp.position=500\n\
        pad.mute=7\naccept=3\n";
    let state = PluginState::from_bytes(blob.as_bytes()).unwrap();
    let p = &state.setup;
    assert_eq!(p.params.root, 11);
    assert_eq!(p.params.scale, Scale::Major);
    assert_eq!(p.params.bars, MAX_BARS);
    assert_eq!(p.params.bpm, MAX_BPM);
    assert_eq!(p.params.style, Style::Modal);
    assert_eq!(p.pad.velocity, 1);
    assert_eq!(p.pad.route.channel, 15);
    assert_eq!(p.pad.voices, 1);
    assert_eq!(p.pad.position, 36);
    assert_eq!(p.bass.gate_permille, GATE_MAX);
    assert_eq!(p.bass.octave, BASS_OCTAVE_MIN);
    assert_eq!(p.arp.octaves, 4);
    assert_eq!(p.arp.ratchet, 1);
    assert_eq!(p.arp.position, 96);
    assert!(p.pad.muted);
    assert_eq!(state.accept, AcceptMode::SequenceOnApply);
}

#[test]
fn tolerant_value_syntax_and_last_key_wins() {
    let blob = "  impro-state   v1  \r\n pad.mute = true \r\npad.voices=2\r\npad.voices=5.0\r\n\
        bass.mute=off\r\nseed=42\r\n";
    let state = PluginState::from_bytes(blob.as_bytes()).unwrap();
    assert!(state.setup.pad.muted);
    assert_eq!(state.setup.pad.voices, 5);
    assert!(!state.setup.bass.muted);
    assert_eq!(state.setup.params.seed, 42);
}

#[test]
fn bad_header_is_an_error_value() {
    for blob in [
        &b"hello\nkey=3\n"[..],
        b"key=3\n",
        b"impro-state\n",
        b"impro-state v\n",
        b"impro-state vx1\n",
        b"impro-statev1\n",
    ] {
        assert_eq!(PluginState::from_bytes(blob), Err(StateError::BadHeader));
    }
    assert!(!StateError::BadHeader.to_string().is_empty());
}

#[test]
fn newer_version_is_read_best_effort() {
    let state = PluginState::from_bytes(b"impro-state v7\npad.voices=3\nnew.thing=1\n").unwrap();
    assert_eq!(state.setup.pad.voices, 3);
}

#[test]
fn golden_blob_keeps_loading() {
    let state = PluginState::from_bytes(GOLDEN).unwrap();
    let p = &state.setup.params;
    assert_eq!((p.root, p.scale, p.bars), (9, Scale::NaturalMinor, 12));
    assert_eq!(p.chord_bars, ChordBars::Two);
    assert_eq!(p.bpm, 96.5);
    assert_eq!(p.style, Style::Modal);
    assert_eq!((p.complexity, p.tension, p.phrase_bars), (7, 2, 6));
    assert_eq!(p.ending, impro_core::Ending::Half);
    assert_eq!(p.seed, 0xdead_beef_cafe_f00d);
    assert_eq!(state.accept, AcceptMode::Bar);
    let d = &p.deco;
    assert!(d.secdom && !d.borrow && d.tritone && !d.slash && d.pedal);
    assert_eq!(d.amount, 8);

    let pad = &state.setup.pad;
    assert!(pad.muted && !pad.follow);
    assert_eq!((pad.velocity, pad.route.channel, pad.voices), (70, 4, 6));
    assert_eq!(pad.rhythm, PartRhythm::Steps(Rate::Quarter));
    assert_eq!(pad.position, 48);
    assert_eq!(pad.voicing, Voicing::Wide);
    assert_eq!(pad.lead, Lead::Off);
    assert_eq!(pad.inversion, Some(2));
    assert_eq!(pad.chord_type, ChordType::Sixth);

    let bass = &state.setup.bass;
    assert!(!bass.muted && !bass.accent);
    assert_eq!((bass.velocity, bass.gate_permille), (110, 350));
    assert_eq!((bass.route.channel, bass.octave), (5, 1));
    assert_eq!(bass.rhythm, PartRhythm::Steps(Rate::EighthTriplet));
    assert_eq!(bass.trigger, BassTrigger::Chord);
    assert_eq!(bass.notes, impro_core::BassNotes::RootFifthOct);

    let arp = &state.setup.arp;
    assert!(arp.muted && !arp.accent);
    assert_eq!((arp.velocity, arp.gate_permille), (64, 800));
    assert_eq!((arp.route.channel, arp.octaves, arp.ratchet), (6, 3, 4));
    assert_eq!(arp.rate, Rate::EighthTriplet);
    assert_eq!(arp.pattern, ArpPattern::custom(&[1, 3, 2, 4]));
    assert_eq!(arp.position, 72);
    assert_eq!(arp.restart, ArpRestart::Free);
    assert!(arp.rnd_dir);

    build_plan(&state.setup).expect("golden settings build a plan");
}

#[test]
fn golden_blob_names_every_current_key() {
    let golden = String::from_utf8_lossy(GOLDEN);
    let keys: HashSet<&str> = golden
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once('=').map(|(k, _)| k))
        .collect();
    for p in PARAMS.iter().filter(|p| p.kind != ParamKind::Trigger) {
        assert!(keys.contains(p.key), "golden blob lacks {}", p.key);
    }
    for key in &keys {
        let known = *key == "seed" || *key == "future.parameter" || param_by_key(key).is_some();
        assert!(known, "unknown key {key} in the golden blob");
    }
}

#[test]
fn golden_blob_survives_a_save_and_load() {
    let state = PluginState::from_bytes(GOLDEN).unwrap();
    assert_eq!(PluginState::from_bytes(&state.to_bytes()).unwrap(), state);
}
