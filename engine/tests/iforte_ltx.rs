//! The iForte LTX rig files load in Rust and give the expected frames.

use std::collections::BTreeMap;

use lumora_engine::cues::CueList;
use lumora_engine::fade::Curve;
use lumora_engine::fixtures::FixtureRegistry;
use lumora_engine::link::unregistered_fixtures;
use lumora_engine::patch::Patch;
use lumora_engine::playback::{FadeSettings, Playback};
use lumora_engine::profile::{render_frames, Profile, Renderer, Transition, Values, FRAME_SIZE};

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

#[test]
fn a_long_fade_never_sends_other_functions() {
    let profile =
        Profile::loads(include_str!("../../profiles/robe-iforte-ltx-mode-1.json")).unwrap();
    let names = |t: Transition| {
        let rows = profile.attributes().into_iter();
        rows.filter(|a| a.transition == t)
            .map(|a| a.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(Transition::Locked),
        ["max_light_intensity", "special_functions"]
    );
    let snap = names(Transition::Snap);
    assert_eq!(snap.len(), 17);

    let patch = Patch::loads(include_str!("../../rigs/iforte-ltx-24/patch.json")).unwrap();
    let ids: Vec<String> = patch.entries().into_iter().map(|e| e.fixture).collect();
    let profiles: BTreeMap<String, Profile> =
        ids.iter().map(|f| (f.clone(), profile.clone())).collect();
    let mut playback = Playback::new(Renderer::new(&patch, &profiles).unwrap());

    // Every snap attribute goes to 0xC800 while the dimmer opens.
    let mut changes = Vec::new();
    for id in &ids {
        changes.push((id.as_str(), "dimmer", Some(0xFFFF)));
        changes.extend(snap.iter().map(|a| (id.as_str(), a.as_str(), Some(0xC800))));
    }
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &changes).unwrap();
    let settings = FadeSettings {
        delay_us: 500_000,
        up_us: 4_000_000,
        down_us: 4_000_000,
        curve: Curve::Linear,
    };
    playback.go(1, &cues, 0, settings).unwrap();

    let snap_channels: Vec<usize> = profile
        .attributes()
        .iter()
        .filter(|a| a.transition == Transition::Snap)
        .map(|a| a.coarse as usize - 1)
        .collect();
    let mut frames = [[0u8; FRAME_SIZE]; 3];
    let mut dimmer_levels = std::collections::BTreeSet::new();
    for ms in (0..5_000).step_by(25) {
        playback.render_into(ms * 1000, &mut frames).unwrap();
        for e in patch.entries() {
            let base = e.address as usize - 1;
            let unit = &frames[e.universe as usize - 1][base..base + 54];
            for &c in &snap_channels {
                let want = if ms < 500 { DEFAULTS[c] } else { 0xC8 };
                assert_eq!(unit[c], want, "channel {} at {ms} ms", c + 1);
            }
            assert_eq!((unit[5], unit[8]), (0, 0));
            dimmer_levels.insert(unit[52]);
        }
    }
    assert!(dimmer_levels.len() > 100);
    assert_eq!(dimmer_levels.last(), Some(&255));
}
