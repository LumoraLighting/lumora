//! The iForte LTX rig files load in Rust and give the expected frames.

use std::collections::BTreeMap;

use lumora_engine::fixtures::FixtureRegistry;
use lumora_engine::link::unregistered_fixtures;
use lumora_engine::patch::Patch;
use lumora_engine::profile::{render_frames, Profile, Values};

/// Robe DMX protocol version 1.7, mode 1: default value for channels 1..54.
const DEFAULTS: [u8; 54] = [
    128, 0, 128, 0, 0, 0, 10, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 0, 0, 0, 128, 0, 128, 0,
    0, 0, 128, 0, 0, 128, 0, 128, 0, 0, 0, 128, 0, 128, 0, 128, 0, 128, 0, 128, 0, 128, 0, 128, 32,
    0, 0,
];

#[test]
fn rig_files_render() {
    let profile =
        Profile::loads(include_str!("../../profiles/robe-iforte-ltx-mode-1.json")).unwrap();
    let patch = Patch::loads(include_str!("../../rigs/iforte-ltx-24/patch.json")).unwrap();
    let registry =
        FixtureRegistry::loads(include_str!("../../rigs/iforte-ltx-24/fixtures.json")).unwrap();
    assert!(unregistered_fixtures(&patch, &registry).is_empty());
    let profiles: BTreeMap<String, Profile> = patch
        .entries()
        .into_iter()
        .map(|e| (e.fixture, profile.clone()))
        .collect();
    assert_eq!(profiles.len(), 24);

    let mut values = Values::new();
    values.insert(
        "iforte-ltx-24".to_string(),
        BTreeMap::from([("dimmer".to_string(), 0x1234)]),
    );
    let frames = render_frames(&patch, &profiles, &values).unwrap();
    assert_eq!(frames.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
    let mut full = DEFAULTS.repeat(9);
    full.resize(512, 0);
    assert_eq!(frames[&1][..], full[..]);
    assert_eq!(frames[&2][..], full[..]);
    let mut last = DEFAULTS.repeat(6);
    last.resize(512, 0);
    // Unit 24 starts at address 271; its dimmer is channels 53 and 54.
    last[322] = 0x12;
    last[323] = 0x34;
    assert_eq!(frames[&3][..], last[..]);
}
