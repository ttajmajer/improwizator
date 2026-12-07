use std::collections::BTreeSet;

use impro_plugin::PARAMS;

#[test]
fn panel_learn_keys_are_known_targets() {
    let known: BTreeSet<&str> = PARAMS
        .iter()
        .map(|p| p.key)
        .chain(["app.bpm", "action.start_stop", "action.panic"])
        .collect();
    let keys = impro_ui::learn_keys();
    assert!(keys.len() > 90, "{}", keys.len());
    for k in &keys {
        assert!(known.contains(k), "unknown learn key {k}");
    }
    let used: BTreeSet<&str> = keys.into_iter().collect();
    let unmapped = ["arp.position", "tempo_fallback"];
    for p in PARAMS {
        assert!(
            used.contains(p.key) || unmapped.contains(&p.key),
            "no control for {}",
            p.key
        );
    }
}

#[test]
fn every_panel_learn_key_but_the_actions_has_a_plugin_target() {
    for k in impro_ui::learn_keys() {
        let target = impro_vst3::editor::target_of_key(k);
        assert_eq!(target.is_none(), k.starts_with("action."), "{k}");
    }
}
