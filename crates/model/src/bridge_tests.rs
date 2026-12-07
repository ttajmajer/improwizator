//! Key modulation in the model (plan 0008, MD-07): JUMP leaves the replacement as it was, BRIDGE
//! adds two bridge chords (Bass on the chord root) and the landing on I of the new key.

use crate::i18n::{set_lang, Lang};
use crate::logic::{bridge_view, BridgeInfo, KeyChange, Params, Plan};
use crate::logic_parts::{build_plan, build_replace, needs_restart, Setup};
use crate::pending::Playing;
use impro_core::{BassTrigger, ChordBody, ChordType, Scale};
use impro_engine::{
    ApplyAt, BridgeState, ChordBars, Cmd, PartId, PartNotes, PartSpec, Plan as EnginePlan,
    Progression, State,
};

fn setup(root: u8, scale: Scale, key_change: KeyChange) -> Setup {
    Setup {
        params: Params {
            root,
            scale,
            key_change,
            ..Params::default()
        },
        ..Setup::default()
    }
}

fn c_major() -> Setup {
    setup(0, Scale::Major, KeyChange::Jump)
}

fn start_parts(plan: &Plan) -> (Vec<PartSpec>, Progression, ChordBars) {
    match plan.commands.last() {
        Some(Cmd::StartParts {
            parts,
            progression,
            chord_bars,
        }) => (parts.clone(), progression.clone(), *chord_bars),
        other => panic!("no StartParts: {other:?}"),
    }
}

fn bridge_of(active: &Setup, now: &Setup) -> BridgeInfo {
    build_replace(active, now)
        .unwrap()
        .bridge
        .expect("a bridge")
}

fn names(b: &BridgeInfo) -> [&str; 2] {
    [b.labels[0].name.as_str(), b.labels[1].name.as_str()]
}

fn bass(parts: &[PartSpec]) -> PartSpec {
    *parts.iter().find(|p| p.id == PartId::Bass).unwrap()
}

fn trigger(spec: PartSpec) -> BassTrigger {
    match spec.notes {
        PartNotes::Bass(cfg) => cfg.trigger,
        other => panic!("not a bass: {other:?}"),
    }
}

#[test]
fn a_fresh_params_jumps() {
    assert_eq!(Params::default().key_change, KeyChange::Jump);
    assert_eq!(KeyChange::ALL.map(KeyChange::label), ["SKOK", "MOST"]);
}

#[test]
fn jump_replaces_bit_for_bit_as_before() {
    let active = c_major();
    for (root, scale) in [
        (7, Scale::Major),
        (0, Scale::NaturalMinor),
        (2, Scale::Dorian),
    ] {
        let now = setup(root, scale, KeyChange::Jump);
        let plan = build_replace(&active, &now).unwrap();
        assert_eq!(plan, build_plan(&now).unwrap());
        assert_eq!(plan.bridge, None);
        let (parts, progression, chord_bars) = start_parts(&plan);
        for when in [ApplyAt::NextBar, ApplyAt::NextSequence, ApplyAt::Immediate] {
            assert_eq!(
                plan.replace_command(when),
                Some(Cmd::ReplaceParts {
                    parts: parts.clone(),
                    progression: progression.clone(),
                    chord_bars,
                    when
                })
            );
        }
    }
}

#[test]
fn bridge_needs_a_key_change() {
    let active = setup(0, Scale::Major, KeyChange::Bridge);
    let mut now = active.clone();
    now.params.seed = 99;
    now.pad.voices = 3;
    assert_eq!(build_replace(&active, &now).unwrap().bridge, None);
}

#[test]
fn bridge_c_to_g_is_am_d7_with_the_bass_on_the_chord_root() {
    let now = setup(7, Scale::Major, KeyChange::Bridge);
    let plan = build_replace(&c_major(), &now).unwrap();
    assert_eq!(
        plan.commands,
        build_plan(&now).unwrap().commands,
        "the progression after the bridge is the one of a jump"
    );
    let b = plan.bridge.clone().unwrap();
    assert_eq!((b.from, b.to), (c_major().params.key(), now.params.key()));
    assert_eq!(names(&b), ["Am", "D7"]);
    assert_eq!(
        [b.labels[0].numeral.as_str(), b.labels[1].numeral.as_str()],
        ["ii", "V7"]
    );
    assert_eq!(b.progression.key, now.params.key());

    let (parts, progression, chord_bars) = start_parts(&plan);
    assert_eq!(
        trigger(bass(&parts)),
        BassTrigger::Root,
        "the target keeps its bass"
    );
    assert_eq!(trigger(bass(&b.parts)), BassTrigger::Chord);
    let notes = bass(&b.parts).render(&b.progression).unwrap();
    let roots: Vec<u8> = notes.iter().map(|chord| chord[0] % 12).collect();
    assert_eq!(roots, [9, 2], "A then D");
    for (bridge_part, part) in b.parts.iter().zip(&parts) {
        if part.id != PartId::Bass {
            assert_eq!(bridge_part, part);
        }
    }

    let intro = EnginePlan::build(&b.parts, &b.progression, ChordBars::One).unwrap();
    let landing = b.landing.map(|chord| {
        let mut landed = progression.clone();
        landed.steps[0] = chord;
        EnginePlan::build(&parts, &landed, chord_bars).unwrap()
    });
    let want = EnginePlan::build(&parts, &progression, chord_bars)
        .unwrap()
        .with_intro(intro, landing);
    for when in [ApplyAt::NextBar, ApplyAt::NextSequence] {
        assert_eq!(
            plan.replace_command(when),
            Some(Cmd::ReplacePlan {
                plan: Box::new(want.clone()),
                when
            })
        );
    }
    assert!(
        matches!(
            plan.replace_command(ApplyAt::Immediate),
            Some(Cmd::ReplaceParts { .. })
        ),
        "Immediate would drop the bridge"
    );
}

#[test]
fn without_follow_the_bridge_takes_the_pad_chord_type() {
    let mut now = setup(7, Scale::Major, KeyChange::Bridge);
    now.pad.follow = false;
    now.pad.chord_type = ChordType::Triad;
    assert_eq!(names(&bridge_of(&c_major(), &now)), ["Am", "D"]);
}

#[test]
fn a_scale_change_alone_goes_over_a_bridge() {
    let now = setup(0, Scale::NaturalMinor, KeyChange::Bridge);
    let b = bridge_of(&c_major(), &now);
    assert_eq!(names(&b), ["Fm", "G7"]);
    assert_eq!(b.landing_label.name.chars().next(), Some('C'));
    assert!(b.landing_label.numeral.starts_with('i'));
}

#[test]
fn landing_on_i_only_when_slot_0_is_not_i() {
    let (mut landed, mut kept) = (0, 0);
    for seed in 1..=200 {
        let mut now = setup(7, Scale::Major, KeyChange::Bridge);
        now.params.seed = seed;
        let plan = build_replace(&c_major(), &now).unwrap();
        let b = plan.bridge.clone().unwrap();
        let (parts, progression, chord_bars) = start_parts(&plan);
        let first = progression.steps[0];
        let first_is_i =
            matches!(first.body, ChordBody::Scale { degree: 0, .. }) && first.bass.is_none();
        let ty = match first.body {
            ChordBody::Scale { ty, .. } => ty,
            ChordBody::Fixed { .. } => now.pad.chord_type,
        };
        assert!(
            b.landing_label.numeral.starts_with('I'),
            "{seed}: {:?}",
            b.landing_label
        );
        assert!(
            b.landing_label.name.starts_with('G'),
            "{seed}: {:?}",
            b.landing_label
        );
        if first_is_i {
            kept += 1;
            assert_eq!(b.landing, None, "seed {seed}");
        } else {
            landed += 1;
            let landing = b.landing.expect("landing");
            assert_eq!(
                landing.body,
                ChordBody::Scale { degree: 0, ty },
                "seed {seed}"
            );
            let intro = || EnginePlan::build(&b.parts, &b.progression, ChordBars::One).unwrap();
            let target = || EnginePlan::build(&parts, &progression, chord_bars).unwrap();
            let Some(Cmd::ReplacePlan { plan: sent, .. }) = plan.replace_command(ApplyAt::NextBar)
            else {
                panic!("seed {seed}: no ReplacePlan");
            };
            assert_ne!(
                *sent,
                target().with_intro(intro(), None),
                "seed {seed}: landing is sent"
            );
        }
    }
    assert!(landed > 0 && kept > 0, "landed {landed}, kept {kept}");
}

#[test]
fn needs_restart_reacts_to_the_key_and_not_to_the_switch() {
    let jump = c_major();
    let bridge = setup(0, Scale::Major, KeyChange::Bridge);
    assert!(!needs_restart(&jump, &bridge));
    for key_change in KeyChange::ALL {
        assert!(needs_restart(&jump, &setup(7, Scale::Major, key_change)));
        assert!(needs_restart(&jump, &setup(0, Scale::Dorian, key_change)));
    }
}

fn state(pending_replace: bool, bridge: Option<BridgeState>) -> State {
    State {
        playing: true,
        bar: 7,
        chord_index: 0,
        bpm: 120.0,
        pending_replace,
        manual: false,
        queued_chord: None,
        bridge,
        landing: false,
    }
}

#[test]
fn display_shows_the_waiting_and_the_playing_bridge() {
    let now = setup(7, Scale::Major, KeyChange::Bridge);
    let plan = build_replace(&c_major(), &now).unwrap();
    let mut model = Playing::default();
    model.started(&c_major());
    assert_eq!(bridge_view(&state(false, None), &model), None);
    model.replaced_with(&now, ApplyAt::NextSequence, plan.bridge.as_ref());

    let waiting = bridge_view(&state(true, None), &model).unwrap();
    assert_eq!(waiting.status, "MOST → G");
    assert!(!waiting.playing);
    assert_eq!(waiting.chord, None);
    set_lang(Lang::En);
    assert_eq!(
        bridge_view(&state(true, None), &model).unwrap().status,
        "BRIDGE → G"
    );
    set_lang(Lang::Pl);
    assert!(!model.observe(&state(true, None)));

    let first = Some(BridgeState { index: 0, len: 2 });
    assert!(
        model.observe(&state(false, first)),
        "taken into play with the bridge"
    );
    let v = bridge_view(&state(false, first), &model).unwrap();
    assert!(v.playing);
    assert_eq!(v.status, "MOST C→G 1/2");
    let chord = v.chord.unwrap();
    assert_eq!((chord.name.as_str(), chord.numeral.as_str()), ("Am", "ii"));
    assert!(v.landing_label.name.starts_with('G'));
    let second = Some(BridgeState { index: 1, len: 2 });
    let v = bridge_view(&state(false, second), &model).unwrap();
    assert_eq!(v.status, "MOST C→G 2/2");
    assert_eq!(v.chord.unwrap().name, "D7");

    let landing_state = State {
        landing: true,
        ..state(false, None)
    };
    let v = bridge_view(&landing_state, &model).unwrap();
    assert_eq!((v.playing, v.landing), (true, true));
    assert_eq!(v.chord, None);
    assert_eq!(v.status, "MOST C→G");
    assert!(v.landing_label.name.starts_with('G'));

    assert_eq!(
        bridge_view(&state(false, None), &model),
        None,
        "bridge over"
    );
    let stopped = State {
        playing: false,
        ..state(false, second)
    };
    assert_eq!(bridge_view(&stopped, &model), None);
}

#[test]
fn immediate_and_start_drop_the_bridge_of_the_view() {
    let now = setup(7, Scale::Major, KeyChange::Bridge);
    let plan = build_replace(&c_major(), &now).unwrap();
    let mut model = Playing::default();
    model.started(&c_major());
    model.replaced_with(&now, ApplyAt::Immediate, plan.bridge.as_ref());
    let playing = Some(BridgeState { index: 0, len: 2 });
    assert_eq!(bridge_view(&state(false, playing), &model), None);
    model.replaced_with(&now, ApplyAt::NextBar, plan.bridge.as_ref());
    model.started(&now);
    assert_eq!(bridge_view(&state(true, None), &model), None);
}
