//! The plugin library driven through its C ABI by a simulated host (see `common`).

mod common;

use common::*;
use impro_plugin::{param_by_key, ParamKind, PluginState, PARAMS};
use std::ffi::CStr;
use std::time::Duration;

/// One bar at 120 BPM and 48 kHz, in samples.
const BAR: u64 = 96_000;
const BEAT: u64 = BAR / 4;

/// Gives the builder thread time to pick up port changes and restores.
fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}

/// Events with absolute frame positions, recorded block by block.
struct Rec {
    h: Host,
    frame: u64,
    ev: Vec<(u64, Vec<u8>)>,
}

impl Rec {
    fn new() -> Self {
        let mut h = Host::new(48_000.0);
        h.activate();
        Rec {
            h,
            frame: 0,
            ev: Vec::new(),
        }
    }

    /// Runs until absolute frame `until` in blocks of `block`.
    fn to(&mut self, until: u64, block: u32) {
        while self.frame < until {
            let n = (until - self.frame).min(u64::from(block)) as u32;
            for e in self.h.run(n) {
                self.ev.push((self.frame + u64::from(e.offset), e.bytes));
            }
            self.frame += u64::from(n);
        }
    }

    fn between(&self, from: u64, to: u64) -> Vec<(u64, Vec<u8>)> {
        self.ev
            .iter()
            .filter(|(t, _)| (from..to).contains(t))
            .cloned()
            .collect()
    }
}

fn note_on_frames(ev: &[(u64, Vec<u8>)], channel: u8) -> Vec<u64> {
    ev.iter()
        .filter(|(_, b)| is_on(b) && b[0] & 0x0F == channel)
        .map(|(t, _)| *t)
        .collect()
}

fn first_note_on(ev: &[(u64, Vec<u8>)]) -> u64 {
    ev.iter().find(|(_, b)| is_on(b)).expect("no NOTE ON").0
}

/// Every NOTE ON is matched by a later NOTE OFF of the same channel and key.
fn assert_balanced(ev: &[(u64, Vec<u8>)]) {
    let mut on = std::collections::HashMap::new();
    for (t, b) in ev {
        let key = (b[0] & 0x0F, b[1]);
        if is_on(b) {
            assert!(
                on.insert(key, *t).is_none(),
                "double NOTE ON {key:?} at {t}"
            );
        } else if is_off(b) {
            assert!(
                on.remove(&key).is_some(),
                "NOTE OFF without NOTE ON {key:?} at {t}"
            );
        }
    }
    assert!(on.is_empty(), "hanging notes {on:?}");
}

// ---- bundle files and port layout ----

#[test]
fn descriptor_uri_and_generated_files_agree() {
    let d = load();
    let uri = unsafe { CStr::from_ptr((*d).uri) }.to_str().unwrap();
    assert_eq!(uri, "urn:improwizator:plugin");
    let manifest = impro_lv2::ttl::manifest_ttl();
    let ttl = impro_lv2::ttl::plugin_ttl();
    assert!(manifest.contains(&format!("<{uri}>")) && ttl.contains(&format!("<{uri}>")));
    assert!(manifest.contains("<improwizator.so>"));
    assert!(manifest.contains(&format!("<{}>", impro_lv2::ttl::PLUGIN_TTL_NAME)));
    for needle in [
        "a lv2:Plugin , lv2:MIDIPlugin",
        "doap:name \"Improwizator\"",
        "lv2:requiredFeature urid:map",
        "lv2:extensionData state:interface",
        "atom:supports time:Position",
        "lv2:designation lv2:control",
        "atom:supports midi:MidiEvent",
    ] {
        assert!(ttl.contains(needle), "missing {needle}");
    }
}

#[test]
fn port_layout_is_two_atom_ports_then_controls_then_midi_in() {
    assert_eq!(PARAMS.len(), 62);
    assert_eq!(impro_lv2::port_count(), 65);
    assert_eq!(impro_lv2::port_midi_in(), 64);
    let ttl = impro_lv2::ttl::plugin_ttl();
    let indices: Vec<u32> = ttl
        .lines()
        .filter_map(|l| l.trim().strip_prefix("lv2:index "))
        .map(|v| v.trim_end_matches(" ;").parse().unwrap())
        .collect();
    assert_eq!(indices, (0..65).collect::<Vec<u32>>());
    assert_eq!(ttl.matches("atom:AtomPort").count(), 3);
    assert!(ttl.contains("lv2:symbol \"midi_in\""));
    assert_eq!(ttl.matches("lv2:ControlPort").count(), 62);
}

/// Reads `lv2:<name> <number>` from a port block.
fn field(block: &str, name: &str) -> Option<f64> {
    let prefix = format!("lv2:{name} ");
    block
        .lines()
        .find_map(|l| l.trim().strip_prefix(&prefix))
        .map(|v| v.trim_end_matches(" ;").parse().unwrap())
}

#[test]
fn generated_control_ports_match_the_param_table() {
    let ttl = impro_lv2::ttl::plugin_ttl();
    let blocks: Vec<&str> = ttl
        .split("a lv2:InputPort , lv2:ControlPort")
        .skip(1)
        .collect();
    assert_eq!(blocks.len(), PARAMS.len());
    let mut symbols = std::collections::HashSet::new();
    for (i, (spec, block)) in PARAMS.iter().zip(&blocks).enumerate() {
        let block = block.split("\n    ]").next().unwrap();
        assert_eq!(
            field(block, "index"),
            Some(f64::from(CONTROL_BASE) + i as f64)
        );
        let symbol = spec.key.replace('.', "_");
        assert!(
            block.contains(&format!("lv2:symbol \"{symbol}\"")),
            "{symbol}"
        );
        assert!(symbols.insert(symbol), "symbols are unique");
        assert!(block.contains(&format!("lv2:name \"{}\"", spec.name)));
        let (min, max) = spec.range();
        assert_eq!(field(block, "minimum"), Some(min), "{}", spec.key);
        assert_eq!(field(block, "maximum"), Some(max), "{}", spec.key);
        assert_eq!(field(block, "default"), Some(spec.default), "{}", spec.key);
        let props = block.contains("lv2:portProperty");
        let has = |p: &str| block.contains(p);
        match spec.kind {
            ParamKind::Bool => assert!(has("lv2:integer") && has("lv2:toggled")),
            ParamKind::Int { .. } => assert!(has("lv2:integer") && !has("lv2:enumeration")),
            ParamKind::Enum { labels } => {
                assert!(has("lv2:integer") && has("lv2:enumeration"));
                assert_eq!(block.matches("lv2:scalePoint").count(), labels.len());
                for (n, label) in labels.iter().enumerate() {
                    assert!(
                        block.contains(&format!("rdfs:label \"{label}\" ; rdf:value {n} ]")),
                        "{} {label}",
                        spec.key
                    );
                }
            }
            ParamKind::Float { unit, .. } => {
                assert!(!props, "{}", spec.key);
                assert_eq!(has("units:unit units:bpm"), unit == "BPM");
            }
            ParamKind::Trigger => assert!(has("pprops:trigger")),
        }
    }
    assert!(blocks[param_index("tempo_fallback")].contains("units:unit units:bpm"));
}

#[test]
fn port_indices_of_the_first_params_are_pinned() {
    // Saved projects refer to ports by index: the table may only grow at its end.
    const PINNED: &[&str] = &[
        "key",
        "scale",
        "bars",
        "chord_bars",
        "tempo_fallback",
        "style",
        "complexity",
        "tension",
        "phrase",
        "ending",
        "accept",
        "deco.secdom",
        "deco.borrow",
        "deco.tritone",
        "deco.slash",
        "deco.pedal",
        "deco.amount",
        "manual",
        "key_change",
        "pad.mute",
        "pad.velocity",
        "pad.channel",
        "pad.rhythm",
        "pad.voices",
        "pad.position",
        "pad.spread",
        "pad.smooth",
        "pad.inversion",
        "pad.chord_type",
        "pad.follow",
        "bass.mute",
        "bass.velocity",
        "bass.gate",
        "bass.channel",
        "bass.octave",
        "bass.rhythm",
        "bass.accent",
        "bass.root",
        "bass.notes",
        "arp.mute",
        "arp.velocity",
        "arp.gate",
        "arp.channel",
        "arp.octaves",
        "arp.rate",
        "arp.pattern",
        "arp.position",
        "arp.accent",
        "arp.continuous",
        "arp.ratchet",
        "arp.rnd_dir",
        "trigger.randomize_seed",
        "trigger.apply",
        "trigger.next_chord",
        "trigger.chord_1",
        "trigger.chord_2",
        "trigger.chord_3",
        "trigger.chord_4",
        "trigger.chord_5",
        "trigger.chord_6",
        "trigger.chord_7",
        "trigger.chord_8",
    ];
    assert!(PARAMS.len() >= PINNED.len());
    for (i, key) in PINNED.iter().enumerate() {
        assert_eq!(PARAMS[i].key, *key, "port {}", CONTROL_BASE as usize + i);
    }
}

#[test]
fn gen_ttl_binary_writes_the_library_output() {
    let dir = std::env::temp_dir().join(format!("impro-gen-ttl-{}", std::process::id()));
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_gen-ttl"))
        .arg(&dir)
        .status()
        .unwrap();
    assert!(status.success());
    let manifest = std::fs::read_to_string(dir.join("manifest.ttl")).unwrap();
    let ttl = std::fs::read_to_string(dir.join(impro_lv2::ttl::PLUGIN_TTL_NAME)).unwrap();
    assert_eq!(manifest, impro_lv2::ttl::manifest_ttl());
    assert_eq!(ttl, impro_lv2::ttl::plugin_ttl());
    std::fs::remove_dir_all(&dir).unwrap();
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_gen-ttl"))
        .status()
        .unwrap();
    assert!(!status.success(), "no argument is a usage error");
}

#[test]
fn instantiate_without_urid_map_fails() {
    let d = load();
    let inst = unsafe { ((*d).instantiate)(d, 48_000.0, c"/tmp".as_ptr(), std::ptr::null()) };
    assert!(inst.is_null());
    let empty: [*const Feature; 1] = [std::ptr::null()];
    let inst = unsafe { ((*d).instantiate)(d, 48_000.0, c"/tmp".as_ptr(), empty.as_ptr()) };
    assert!(inst.is_null());
}

#[test]
fn unknown_extension_data_is_null() {
    let d = load();
    let ext = unsafe { ((*d).extension_data.unwrap())(c"urn:other".as_ptr()) };
    assert!(ext.is_null());
}

// ---- transport and MIDI ----

#[test]
fn notes_start_on_the_next_bar_with_exact_offsets_any_block_size() {
    let play = |block: u32| {
        let mut r = Rec::new();
        r.h.locate(0, 1.0, 1.0, 120.0);
        r.to(4 * BAR + BEAT, block);
        r.h.locate(4, 1.0, 0.0, 120.0);
        r.to(5 * BAR, block);
        r.ev
    };
    let ev = play(512);
    assert_eq!(
        first_note_on(&ev),
        3 * BEAT,
        "beat 1 -> the bar starts 3 beats later"
    );
    for channel in 0..3 {
        let ons = note_on_frames(&ev, channel);
        assert_eq!(
            ons.first(),
            Some(&(3 * BEAT)),
            "channel {} starts on the bar",
            channel + 1
        );
    }
    assert!(
        note_on_frames(&ev, 0)
            .iter()
            .all(|t| (t - 3 * BEAT).is_multiple_of(BAR)),
        "pad chords change on bar boundaries"
    );
    assert!(ev.iter().all(|(_, b)| b[0] & 0x0F < 3), "only channels 1-3");
    assert!(ev.windows(2).all(|w| w[0].0 <= w[1].0), "time order");
    assert_balanced(&ev);
    for block in [64, 480, 1000, 4096, 96_000] {
        assert_eq!(play(block), ev, "block {block}");
    }
}

#[test]
fn start_on_a_bar_boundary_plays_at_once() {
    let mut r = Rec::new();
    r.h.locate(2, 0.0, 1.0, 120.0);
    r.to(BAR, 333);
    assert_eq!(first_note_on(&r.ev), 0);
    for channel in 0..3 {
        assert_eq!(note_on_frames(&r.ev, channel).first(), Some(&0));
    }
}

#[test]
fn stop_sends_note_offs_and_all_notes_off_then_silence() {
    let mut r = Rec::new();
    r.h.locate(0, 0.0, 1.0, 120.0);
    r.to(BAR + BEAT + 100, 512);
    r.h.locate(1, 1.5, 0.0, 120.0);
    let stop = r.h.run(512);
    assert!(!stop.is_empty());
    assert!(stop.iter().all(|e| e.offset == 0), "all at offset 0");
    let mut ev = r.ev.clone();
    ev.extend(stop.iter().map(|e| (r.frame, e.bytes.clone())));
    assert_balanced(&ev);
    for channel in 0..3u8 {
        assert!(
            stop.iter().any(|e| e.bytes == [0xB0 | channel, 123, 0]),
            "CC 123 on channel {}",
            channel + 1
        );
    }
    r.frame += 512;
    let before = r.ev.len();
    r.to(r.frame + 2 * BAR, 480);
    assert_eq!(r.ev.len(), before, "silence while stopped");
}

#[test]
fn restart_from_beat_10_starts_on_bar_4_in_phase() {
    let mut r = Rec::new();
    r.h.locate(0, 0.0, 1.0, 120.0);
    r.to(2 * BAR, 512);
    r.h.locate(2, 0.0, 0.0, 120.0);
    r.to(3 * BAR, 512);
    let restart = r.frame;
    r.h.locate(2, 2.0, 1.0, 120.0);
    r.to(restart + 2 * BAR, 512);
    let second = r.between(restart, restart + 2 * BAR);
    assert_eq!(
        first_note_on(&second),
        restart + 2 * BEAT,
        "bar 4 starts 2 beats later"
    );

    // the same bar of a run from bar 1 plays the same chord
    let mut fresh = Rec::new();
    fresh.h.locate(0, 0.0, 1.0, 120.0);
    fresh.to(4 * BAR, 512);
    let pad = |ev: &[(u64, Vec<u8>)], at: u64| -> Vec<Vec<u8>> {
        ev.iter()
            .filter(|(t, b)| *t == at && is_on(b) && b[0] & 0x0F == 0)
            .map(|(_, b)| b.clone())
            .collect()
    };
    let chord = pad(&second, restart + 2 * BEAT);
    assert!(!chord.is_empty());
    assert_eq!(chord, pad(&fresh.ev, 3 * BAR));
}

#[test]
fn without_a_position_the_core_runs_free_from_the_first_block() {
    let mut r = Rec::new();
    r.h.transport(1.0, 120.0);
    r.to(BAR, 256);
    assert_eq!(first_note_on(&r.ev), 0);
}

#[test]
fn fallback_tempo_param_is_used_when_the_host_sends_none() {
    let mut r = Rec::new();
    r.h.set_control("tempo_fallback", 60.0);
    r.h.run(64);
    r.frame = 64;
    settle();
    r.h.set_input(&[("speed", Prop::F(1.0))]);
    r.to(64 + 2 * BAR + BEAT, 4096);
    let pad: Vec<u64> = note_on_frames(&r.ev, 0);
    assert_eq!(pad.first(), Some(&64));
    assert!(pad.contains(&(64 + 2 * BAR)), "one bar at 60 BPM is 4 s");
    assert!(pad.iter().all(|t| *t == 64 || *t == 64 + 2 * BAR));
}

#[test]
fn silent_until_the_host_reports_a_rolling_transport() {
    let mut h = Host::new(48_000.0);
    h.activate();
    assert!(
        run_blocks(&mut h, 96_000, 512).is_empty(),
        "no position yet"
    );
    h.locate(0, 0.0, 0.0, 120.0);
    assert!(run_blocks(&mut h, 96_000, 512).is_empty(), "stopped");
}

/// A host playing 4/4 at 120 BPM from bar 1 with `controls` set; `edit` runs at frame `at`.
fn play_with_edit(controls: &[(&str, f32)], at: u64, edit: &dyn Fn(&mut Host), until: u64) -> Rec {
    let mut r = Rec::new();
    for (key, value) in controls {
        r.h.set_control(key, *value);
    }
    r.to(64, 64);
    settle();
    r.h.locate(0, 0.0, 1.0, 120.0);
    r.to(at, 512);
    edit(&mut r.h);
    r.to(at + 512, 512);
    settle();
    r.to(until, 512);
    r
}

fn set_key(h: &mut Host) {
    h.set_control("key", 7.0);
}

/// Bar index (from the start of playback at frame 64) where the edited run first differs.
fn first_difference(a: &Rec, b: &Rec) -> u64 {
    let n = a.ev.iter().zip(&b.ev).take_while(|(x, y)| x == y).count();
    let t = a.ev.get(n).or(b.ev.get(n)).expect("no difference").0;
    (t - 64) / BAR
}

#[test]
fn key_change_enters_at_the_next_bar_or_sequence_per_accept_mode() {
    // "From bar": the edit at bar 1.5 is heard from bar 2
    let base = [("accept", 0.0), ("bars", 4.0)];
    let at = 64 + BAR + BAR / 2;
    let plain = play_with_edit(&base, at, &|_| {}, 64 + 6 * BAR);
    let edited = play_with_edit(&base, at, &set_key, 64 + 6 * BAR);
    assert_eq!(first_difference(&plain, &edited), 2);
    assert_balanced(&edited.between(0, 64 + 5 * BAR));

    // "From sequence": with four chords of one bar, from bar 4
    let base = [("accept", 1.0), ("bars", 4.0)];
    let plain = play_with_edit(&base, at, &|_| {}, 64 + 6 * BAR);
    let edited = play_with_edit(&base, at, &set_key, 64 + 6 * BAR);
    assert_eq!(first_difference(&plain, &edited), 4);
}

#[test]
fn apply_trigger_sends_waiting_changes_at_the_next_sequence() {
    // "From sequence + Apply" (the default): the key waits for Apply, then the next sequence
    let base = [("bars", 2.0)];
    let at = 64 + BAR / 2;
    let edit = |h: &mut Host| set_key(h);
    let plain = play_with_edit(&base, at, &|_| {}, 64 + 8 * BAR);
    let mut edited = play_with_edit(&base, at, &edit, 64 + 4 * BAR + BAR / 4);
    assert_eq!(
        edited.between(0, edited.frame),
        plain.between(0, edited.frame),
        "waits"
    );
    edited.h.set_control("trigger.apply", 1.0);
    let frame = edited.frame;
    edited.to(frame + 512, 512);
    edited.h.set_control("trigger.apply", 0.0);
    settle();
    edited.to(64 + 8 * BAR, 512);
    assert_eq!(first_difference(&plain, &edited), 6);
}

#[test]
fn deactivate_flushes_at_the_start_of_the_next_run() {
    let mut h = Host::new(48_000.0);
    h.activate();
    h.locate(0, 0.0, 1.0, 120.0);
    let ev = h.run(100);
    let sounding = ev.iter().filter(|e| is_on(&e.bytes)).count();
    assert!(sounding >= 3);
    let before = h.out_buf.clone();
    h.deactivate();
    assert_eq!(h.out_buf, before, "nothing is written outside of run");
    h.activate();
    let after = h.run(64);
    assert!(after.iter().all(|e| e.offset == 0));
    assert_eq!(after.iter().filter(|e| is_off(&e.bytes)).count(), sounding);
    assert_eq!(after.iter().filter(|e| e.bytes[1] == 123).count(), 3);
    assert_eq!(
        after.iter().filter(|e| is_on(&e.bytes)).count(),
        0,
        "waits for the next bar"
    );
}

#[test]
fn full_output_buffer_defers_events_to_the_next_runs_in_order() {
    let play = |cap: u32| {
        let mut h = Host::new(48_000.0);
        h.out_cap = cap;
        h.activate();
        h.locate(0, 0.0, 1.0, 120.0);
        let mut ev = Vec::new();
        for _ in 0..(2 * BAR / 256) {
            let out = h.run(256);
            assert!(out.len() <= ((cap as usize - 8) / 24));
            assert!(
                h.out_buf[((8 + cap as usize) / 8).min(BUF_BYTES / 8)..]
                    .iter()
                    .all(|&w| w == 0),
                "no write past capacity"
            );
            ev.extend(out.into_iter().map(|e| e.bytes));
        }
        h.locate(2, 0.0, 0.0, 120.0);
        for _ in 0..64 {
            ev.extend(h.run(256).into_iter().map(|e| e.bytes));
        }
        ev
    };
    let roomy = play((BUF_BYTES - 8) as u32);
    let tight = play(8 + 2 * 24);
    assert_eq!(tight, roomy, "same events in the same order");
}

// ---- control ports and state ----

#[test]
fn control_port_changes_reach_the_saved_state() {
    let mut h = Host::new(48_000.0);
    h.activate();
    h.run(64);
    assert_eq!(h.saved_state(), PluginState::default(), "defaults first");
    h.set_control("pad.voices", 6.0);
    h.set_control("key", 9.0);
    h.set_control("pad.mute", 1.0);
    h.set_control("tempo_fallback", 133.5);
    h.run(64);
    let mut expect = PluginState::default();
    for (key, value) in [
        ("pad.voices", 6.0),
        ("key", 9.0),
        ("pad.mute", 1.0),
        ("tempo_fallback", 133.5),
    ] {
        impro_plugin::param_by_key(key)
            .unwrap()
            .set(&mut expect, value);
    }
    assert_eq!(h.saved_state(), expect);
    h.set_control("pad.voices", 99.0);
    h.run(64);
    let voices = impro_plugin::param_by_key("pad.voices").unwrap();
    assert_eq!(voices.get(&h.saved_state()), voices.range().1, "clamped");
}

#[test]
fn state_round_trip_reproduces_the_plugin_state_including_the_seed() {
    let original = sample_state();
    assert_ne!(original, PluginState::default());
    let mut a = Host::new(48_000.0);
    let mut store = a.blob_store(&original.to_bytes(), "http://lv2plug.in/ns/ext/atom#String");
    assert_eq!(a.restore(&mut store), 0);
    a.activate();
    a.run(64);
    let saved = a.saved_state();
    assert_eq!(saved, original);
    assert_eq!(saved.setup.params.seed, 0x1234_5678_9abc_def0);

    let mut b = Host::new(44_100.0);
    let mut copy = a.save();
    assert_eq!(b.restore(&mut copy), 0);
    b.run(64);
    assert_eq!(b.saved_state(), original);
}

#[test]
fn restored_state_survives_ports_still_at_defaults_until_a_port_moves() {
    let original = sample_state();
    let mut h = Host::new(48_000.0);
    let mut store = h.blob_store(&original.to_bytes(), "http://lv2plug.in/ns/ext/atom#String");
    assert_eq!(h.restore(&mut store), 0);
    h.run(64);
    assert_eq!(h.saved_state(), original);
    h.set_control("pad.voices", 2.0);
    h.run(64);
    let mut expect = original;
    impro_plugin::param_by_key("pad.voices")
        .unwrap()
        .set(&mut expect, 2.0);
    assert_eq!(h.saved_state(), expect, "the host moved a port, it wins");
}

#[test]
fn restore_reports_missing_or_wrong_data_and_keeps_the_state() {
    let mut h = Host::new(48_000.0);
    h.run(64);
    let mut empty = Store::new();
    assert_eq!(h.restore(&mut empty), 5, "no property");
    let mut wrong_type = h.blob_store(
        &sample_state().to_bytes(),
        "http://lv2plug.in/ns/ext/atom#Chunk",
    );
    assert_eq!(h.restore(&mut wrong_type), 2, "bad type");
    let mut garbage = h.blob_store(b"not a state", "http://lv2plug.in/ns/ext/atom#String");
    assert_ne!(h.restore(&mut garbage), 0);
    h.run(64);
    assert_eq!(h.saved_state(), PluginState::default());
}

#[test]
fn randomize_seed_trigger_fires_on_the_rising_edge_only() {
    let mut h = Host::new(48_000.0);
    h.activate();
    h.run(64);
    let seed0 = h.saved_state().setup.params.seed;
    h.set_control("trigger.randomize_seed", 1.0);
    h.run(64);
    let seed1 = wait_for_seed(&mut h, |s| s != seed0);
    h.run(64);
    settle();
    assert_eq!(
        h.saved_state().setup.params.seed,
        seed1,
        "held high does not repeat"
    );
    h.set_control("trigger.randomize_seed", 0.0);
    h.run(64);
    settle();
    assert_eq!(
        h.saved_state().setup.params.seed,
        seed1,
        "falling edge does nothing"
    );
    // a pulse of a single block (an LV2 trigger port) is not missed
    h.set_control("trigger.randomize_seed", 1.0);
    h.run(64);
    h.set_control("trigger.randomize_seed", 0.0);
    h.run(64);
    wait_for_seed(&mut h, |s| s != seed1);
    let blob = String::from_utf8(h.saved_state().to_bytes()).unwrap();
    assert!(
        !blob.contains("trigger."),
        "triggers are not part of the state"
    );
}

/// Waits until the builder thread has published a seed that passes `ok`.
fn wait_for_seed(h: &mut Host, ok: impl Fn(u64) -> bool) -> u64 {
    for _ in 0..200 {
        let seed = h.saved_state().setup.params.seed;
        if ok(seed) {
            return seed;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no new seed");
}

#[test]
fn restored_seed_drives_the_notes() {
    let play = |seed: u64| {
        let mut st = PluginState::default();
        st.setup.params.seed = seed;
        let mut h = Host::new(48_000.0);
        let mut store = h.blob_store(&st.to_bytes(), "http://lv2plug.in/ns/ext/atom#String");
        assert_eq!(h.restore(&mut store), 0);
        h.activate();
        settle();
        h.locate(0, 0.0, 1.0, 120.0);
        run_blocks(&mut h, 8 * BAR as u32, 1024)
    };
    let a = play(0x1234_5678_9abc_def0);
    assert_eq!(a, play(0x1234_5678_9abc_def0), "same seed, same notes");
    assert_ne!(a, play(0x0fed_cba9_8765_4321), "another seed, other notes");
}

// ---- MIDI learn input ----

const LEARN_MAP: &str = "impro-learn v1\nomni=0\nmap=cc:1:20=pad.voices\nmap=cc:1:21=trigger.randomize_seed\nmap=note:1:36=pad.mute\nmap=cc:2:22=key\n";

fn learned_host() -> Host {
    let mut h = Host::new(48_000.0);
    let mut store = h.learn_store(LEARN_MAP);
    assert_eq!(h.restore(&mut store), 0);
    h.activate();
    h.run(64);
    settle();
    h
}

fn value_of(h: &mut Host, key: &str) -> f64 {
    param_by_key(key).unwrap().get(&h.saved_state())
}

#[test]
fn mapped_cc_and_note_change_parameters_and_unmapped_do_nothing() {
    let mut h = learned_host();
    let voices = param_by_key("pad.voices").unwrap();
    let before = value_of(&mut h, "pad.voices");
    h.set_midi(&[&[0xB0, 20, 127]]);
    h.run(64);
    let after = value_of(&mut h, "pad.voices");
    assert_ne!(after, before);
    assert_eq!(after, impro_plugin::learn::cc_to_value(voices, 127));

    assert_eq!(value_of(&mut h, "pad.mute"), 0.0);
    h.set_midi(&[&[0x90, 36, 100]]);
    h.run(64);
    assert_eq!(value_of(&mut h, "pad.mute"), 1.0, "Note On toggles");
    h.set_midi(&[&[0x80, 36, 0], &[0x90, 36, 0]]);
    h.run(64);
    assert_eq!(
        value_of(&mut h, "pad.mute"),
        1.0,
        "Note Off / velocity 0 ignored"
    );
    h.set_midi(&[&[0x90, 36, 100]]);
    h.run(64);
    assert_eq!(value_of(&mut h, "pad.mute"), 0.0);

    let state = h.saved_state();
    h.set_midi(&[
        &[0xB0, 99, 127],
        &[0xB1, 20, 127],
        &[0x90, 40, 100],
        &[0xE0, 0, 64],
        &[0xB0, 20],
    ]);
    h.run(64);
    assert_eq!(h.saved_state(), state, "unmapped or invalid messages");
}

#[test]
fn mapped_cc_fires_a_trigger_and_the_host_port_can_still_override() {
    let mut h = learned_host();
    let seed0 = h.saved_state().setup.params.seed;
    h.set_midi(&[&[0xB0, 21, 127]]);
    h.run(64);
    let seed1 = wait_for_seed(&mut h, |s| s != seed0);
    assert_ne!(seed1, seed0);

    h.set_midi(&[&[0xB0, 20, 127]]);
    h.run(64);
    let midi_value = value_of(&mut h, "pad.voices");
    h.run(64);
    assert_eq!(value_of(&mut h, "pad.voices"), midi_value, "port unchanged");
    h.set_control("pad.voices", 2.0);
    h.run(64);
    assert_eq!(value_of(&mut h, "pad.voices"), 2.0, "a moved port wins");
    // in one block, MIDI is applied after the ports
    h.set_control("pad.voices", 3.0);
    h.set_midi(&[&[0xB0, 20, 0]]);
    h.run(64);
    assert_eq!(
        value_of(&mut h, "pad.voices"),
        impro_plugin::learn::cc_to_value(param_by_key("pad.voices").unwrap(), 0)
    );
}

#[test]
fn midi_without_a_loaded_map_does_nothing() {
    let mut h = Host::new(48_000.0);
    h.activate();
    h.run(64);
    h.set_midi(&[&[0xB0, 20, 127], &[0x90, 36, 100]]);
    h.run(64);
    assert_eq!(h.saved_state(), PluginState::default());
}

#[test]
fn learn_map_is_saved_with_the_state_and_survives_a_round_trip() {
    let mut a = learned_host();
    let key = a.urid(LEARN_KEY);
    let string = a.urid(ATOM_STRING);
    let mut store = a.save();
    let (bytes, ty, flags) = &store[&key];
    assert_eq!(*ty, string);
    assert_eq!(*flags, 1 | 2);
    assert_eq!(bytes.last(), Some(&0), "NUL-terminated");
    let text = std::str::from_utf8(&bytes[..bytes.len() - 1]).unwrap();
    assert_eq!(
        impro_plugin::learn::LearnConfig::from_text(text),
        impro_plugin::learn::LearnConfig::from_text(LEARN_MAP)
    );

    let mut b = Host::new(44_100.0);
    assert_eq!(b.restore(&mut store), 0);
    b.activate();
    b.run(64);
    b.set_midi(&[&[0xB0, 20, 127], &[0x90, 36, 100]]);
    b.run(64);
    assert_eq!(value_of(&mut b, "pad.mute"), 1.0);
    assert_ne!(
        value_of(&mut b, "pad.voices"),
        param_by_key("pad.voices").unwrap().default
    );
    let again = b.save();
    assert_eq!(again[&key].0, store[&key].0, "saved text is stable");
}

#[test]
fn state_without_the_learn_property_clears_the_map() {
    let mut h = learned_host();
    let state_key = h.urid(STATE_KEY);
    let mut old = h.save();
    old.retain(|k, _| *k == state_key);
    assert_eq!(h.restore(&mut old), 0);
    h.run(64);
    h.set_midi(&[&[0xB0, 20, 127], &[0x90, 36, 100]]);
    h.run(64);
    assert_eq!(h.saved_state(), PluginState::default(), "map is empty");
    let learn_key = h.urid(LEARN_KEY);
    let saved = h.save();
    let text = std::str::from_utf8(&saved[&learn_key].0[..saved[&learn_key].0.len() - 1]).unwrap();
    assert!(impro_plugin::learn::LearnConfig::from_text(text)
        .map
        .is_empty());
}

#[test]
fn learn_property_of_the_wrong_type_or_garbage_gives_an_empty_map() {
    let mut h = learned_host();
    let key = h.urid(LEARN_KEY);
    let chunk = h.urid("http://lv2plug.in/ns/ext/atom#Chunk");
    let mut store = h.learn_store(LEARN_MAP);
    store.get_mut(&key).unwrap().1 = chunk;
    assert_eq!(h.restore(&mut store), 0);
    h.set_midi(&[&[0xB0, 20, 127]]);
    h.run(64);
    assert_eq!(h.saved_state(), PluginState::default());

    let mut garbage = h.learn_store("nonsense\nmap=cc:99:1=nothing\n\u{1}\u{2}");
    assert_eq!(h.restore(&mut garbage), 0);
    h.set_midi(&[&[0xB0, 20, 127]]);
    h.run(64);
    assert_eq!(h.saved_state(), PluginState::default());
}
