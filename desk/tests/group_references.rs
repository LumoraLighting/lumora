use lumora_desk::{runner::Runner, show::Show};
use serde_json::Value;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn runner(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn run(r: &mut Runner, line: &str) {
    r.command(line, 0).unwrap_or_else(|e| panic!("{line}: {e}"));
}

fn level(r: &Runner, cue: &str, unit: usize, attr: &str) -> Option<u16> {
    let show = Show::loads(&r.show()).unwrap();
    let cues = &show.lists.values().next().unwrap().cues;
    let id = cues.find_number(cue).unwrap().unwrap();
    let fixtures: Value = serde_json::from_str(FIXTURES).unwrap();
    let unit_id = show
        .patch
        .as_ref()
        .and_then(|patch| patch.get(&(unit as u64)))
        .map(|unit| unit.fixture.as_str())
        .or_else(|| {
            fixtures
                .as_object()
                .unwrap()
                .iter()
                .find(|(_, n)| *n == unit)
                .map(|(id, _)| id.as_str())
        })
        .unwrap();
    cues.state_at(&id)
        .unwrap()
        .get(&(unit_id.to_string(), attr.to_string()))
        .map(|(v, _)| *v)
}

#[test]
fn touring_mix_remaps_group_but_keeps_fixture_and_tracking() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "clear",
        "f 2",
        "dimmer 25",
        "Group 201 Reference At 80",
        "Store Cue 1 Fade 3",
        "clear",
        "f 5",
        "dimmer 40",
        "Store Cue 2",
        "clear",
    ] {
        run(&mut r, line);
    }
    let before = r.show();
    let cue = level(&r, "1", 2, "dimmer");
    assert!(cue.is_some());
    let group = level(&r, "1", 1, "dimmer");
    assert_ne!(cue, group);
    for line in ["f 3 thru 4", "Store Group 201"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 2, "dimmer"), cue);
    assert_eq!(level(&r, "1", 4, "dimmer"), group);
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert_eq!(level(&r, "2", 4, "dimmer"), group);
    assert!(Show::loads(&r.show()).is_ok());
    run(&mut r, "undo");
    assert_eq!(r.show(), before);
}

#[test]
fn reference_fan_and_fixed_group_selection() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 At 20",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 0 Thru 100",
        "Store Cue 2",
        "clear",
        "f 5 thru 9",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert!(level(&r, "1", 1, "dimmer").is_some());
    assert_eq!(level(&r, "1", 5, "dimmer"), None);
    assert_eq!(level(&r, "2", 5, "dimmer"), Some(0));
    assert_eq!(level(&r, "2", 9, "dimmer"), Some(u16::MAX));
}

#[test]
fn preset_recipes_keep_their_group_and_fixed_values() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "f 8",
        "dimmer 25",
        "f 1 thru 3 + 8",
        "Store Preset 200.1",
        "clear",
        "f 1 thru 3 + 8",
        "Preset 200.1",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    let old = level(&r, "1", 1, "dimmer");
    let fixed = level(&r, "1", 8, "dimmer");
    assert!(old.is_some() && fixed.is_some() && old != fixed);
    for line in ["f 4 thru 6", "Store Group 201"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 4, "dimmer"), old);
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert_eq!(level(&r, "1", 8, "dimmer"), fixed);
    let mut r = runner(&r.show());
    for line in ["clear", "f 4 thru 6 + 8", "Preset 200.1", "Store Cue 2"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 6, "dimmer"), old);
    assert_eq!(level(&r, "2", 8, "dimmer"), fixed);
}

#[test]
fn effect_phase_is_distributed_again_on_the_new_group() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 4",
        "Store Group 201",
        "Group 201 Reference",
        "wave dimmer 80",
        "Store Cue 1",
        "clear",
        "f 5 thru 10",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer.phase"), None);
    assert_eq!(level(&r, "1", 5, "dimmer.phase"), Some(0));
    // -1/6 and -1/2 of a cycle, not the old four-fixture endpoints.
    assert_eq!(level(&r, "1", 6, "dimmer.phase"), Some(54614));
    assert_eq!(level(&r, "1", 8, "dimmer.phase"), Some(32768));
    assert!(level(&r, "1", 10, "dimmer.amount").is_some());
    assert!(Show::loads(&r.show()).is_ok());
}

#[test]
fn group_cue_only_restores_previous_group_value_after_remap() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 30",
        "Store Cue 1",
        "clear",
        "Fixture 8 At 50",
        "Store Cue 2",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 3",
        "clear",
        "Group 201 Reference At 80",
        "store 2 only",
        "clear",
    ] {
        run(&mut r, line);
    }
    let old = level(&r, "1", 1, "dimmer");
    let new = level(&r, "2", 1, "dimmer");
    assert_ne!(old, new);
    assert_eq!(level(&r, "3", 1, "dimmer"), old);
    for line in ["f 4 thru 6", "Store Group 201"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 4, "dimmer"), old);
    assert_eq!(level(&r, "2", 4, "dimmer"), new);
    assert_eq!(level(&r, "3", 4, "dimmer"), old);
    assert_eq!(level(&r, "3", 1, "dimmer"), None);
    assert!(Show::loads(&r.show()).is_ok());
}

#[test]
fn group_cue_only_releases_new_members_at_next_cue() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 8 At 50",
        "Store Cue 1",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 2",
        "clear",
        "Group 201 Reference At 80",
        "store 1 only",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert!(level(&r, "1", 1, "dimmer").is_some());
    assert_eq!(level(&r, "2", 1, "dimmer"), None);
    for line in ["f 4 thru 6", "Store Group 201"] {
        run(&mut r, line);
    }
    assert!(level(&r, "1", 4, "dimmer").is_some());
    assert_eq!(level(&r, "2", 4, "dimmer"), None);
    assert_eq!(level(&r, "2", 1, "dimmer"), None);
    assert!(level(&r, "2", 8, "dimmer").is_some());
}

// The newest value wins: the reference stored in cue 2 is above a fixed value
// from cue 1, also when that one is stored into cue 1 afterwards.
#[test]
fn reference_in_a_later_cue_wins_over_an_earlier_fixed_value() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 2 At 25",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 2",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 2, "dimmer"), Some(16384));
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(52428));
    for line in ["Fixture 2 At 30", "Store Cue 1", "clear"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(52428));
    reopens(&r);
}

#[test]
fn fixed_value_stored_after_the_reference_wins() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Cue 1",
        "clear",
        "Fixture 2 At 25",
        "Store Cue 2",
        "clear",
        "Fixture 3 At 30",
        "Store Cue 1",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 3",
        "clear",
    ] {
        run(&mut r, line);
    }
    let check = |r: &Runner| {
        assert_eq!(level(r, "1", 3, "dimmer"), Some(19661));
        assert_eq!(level(r, "2", 2, "dimmer"), Some(16384));
        assert_eq!(level(r, "3", 2, "dimmer"), Some(16384));
        assert_eq!(level(r, "3", 3, "dimmer"), Some(19661));
        assert_eq!(level(r, "3", 1, "dimmer"), Some(52428));
    };
    check(&r);
    reopens(&r);
    check(&r);
    // unblock takes away what is the same, but not what is above a reference.
    for line in ["block 2", "unblock 2"] {
        run(&mut r, line);
    }
    check(&r);
}

#[test]
fn new_member_of_a_group_takes_the_reference_over_an_earlier_fixed_value() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 5 At 25",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 2",
        "clear",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 5, "dimmer"), Some(16384));
    assert_eq!(level(&r, "2", 5, "dimmer"), Some(52428));
    reopens(&r);
}

#[test]
fn cue_only_reference_gives_back_the_fixed_value_after_it() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 2 At 25",
        "Store Cue 1",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 2",
        "clear",
        "Fixture 8 At 40",
        "Store Cue 3",
        "clear",
        "Group 201 Reference At 80",
        "store 2 only",
        "clear",
    ] {
        run(&mut r, line);
    }
    let check = |r: &Runner| {
        assert_eq!(level(r, "2", 2, "dimmer"), Some(52428));
        assert_eq!(level(r, "3", 2, "dimmer"), Some(16384));
        assert_eq!(level(r, "3", 1, "dimmer"), None);
    };
    check(&r);
    reopens(&r);
    check(&r);
    for line in ["Fixture 2 At 30", "Store Cue 1 track", "clear"] {
        run(&mut r, line);
    }
    // What was given back is an ordinary fixed value of cue 3, as after a
    // cue-only store of fixed values, so a later change of cue 1 stops there.
    assert_eq!(level(&r, "3", 2, "dimmer"), Some(16384));
    reopens(&r);
}

#[test]
fn delete_and_restore_keep_the_reference_above_the_deleted_fixed_value() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 2 At 25",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 2",
        "clear",
    ] {
        run(&mut r, line);
    }
    run(&mut r, "delete cue 1");
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(52428));
    reopens(&r);
    run(&mut r, "restore");
    assert_eq!(level(&r, "1", 2, "dimmer"), Some(16384));
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(52428));
    reopens(&r);
}

#[test]
fn delete_keeps_the_fixed_value_given_back_after_a_cue_only_reference() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 3 At 10",
        "Store Cue 1",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 2",
        "clear",
        "Fixture 8 At 40",
        "Store Cue 3",
        "clear",
        "Group 201 Reference At 80",
        "store 2 only",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "3", 3, "dimmer"), Some(6554));
    run(&mut r, "delete cue 1");
    assert_eq!(level(&r, "2", 3, "dimmer"), Some(52428));
    assert_eq!(level(&r, "3", 3, "dimmer"), Some(6554));
    reopens(&r);
    run(&mut r, "restore");
    assert_eq!(level(&r, "1", 3, "dimmer"), Some(6554));
    assert_eq!(level(&r, "3", 3, "dimmer"), Some(6554));
    reopens(&r);
}

/// The saved show opens and can be recovered, with nothing compiled anew. A
/// programmer is paused when a show is opened, so that is not compared.
fn reopens(r: &Runner) {
    let saved = r.show();
    let content = |text: &str| {
        let show = Show::loads(text).unwrap();
        let hands: Vec<_> = show
            .hands
            .0
            .values()
            .filter(|h| !h.values.is_empty() || !h.recipes.is_empty())
            .map(|h| (h.values.clone(), h.recipes.clone()))
            .collect();
        (show.lists, show.group_recipes, show.presets, hands)
    };
    let mut loaded = runner(&saved);
    assert!(content(&loaded.show()) == content(&saved), "{saved}");
    loaded.recover(&saved, 0).unwrap();
    assert!(content(&loaded.show()) == content(&saved), "{saved}");
}

fn moving(r: &Runner, cue: &str) -> bool {
    (1..=3).any(|unit| level(r, cue, unit, "dimmer.amount").is_some_and(|v| v > 0))
}

#[test]
fn stopped_group_effect_stays_stopped_and_the_show_opens() {
    for end in ["stop", "effect off"] {
        let mut r = runner("[]");
        let effect: &[&str] = match end {
            "stop" => &["wave dimmer 0"],
            _ => &[
                "effect 1 new step dimmer",
                "Group 201 Reference",
                "effect 1",
            ],
        };
        for line in [
            "f 1 thru 3",
            "Store Group 201",
            "Group 201 Reference",
            "dimmer 80",
        ]
        .iter()
        .chain(effect)
        .chain(&[end])
        {
            run(&mut r, line);
        }
        reopens(&r);
        run(&mut r, "store 1");
        assert!(!moving(&r, "1"), "{end}");
        assert_eq!(level(&r, "1", 1, "dimmer.amount"), None, "{end}");
        assert_eq!(level(&r, "1", 1, "dimmer"), Some(52428), "{end}");
        reopens(&r);
    }
}

#[test]
fn stopping_a_running_group_effect_or_a_part_of_one() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference",
        "wave dimmer 80",
        "Store Cue 1",
        "clear",
        "Group 201 Reference",
        "wave dimmer 50",
        "clear",
        "g",
        "Group 201 Reference",
        "stop",
    ] {
        run(&mut r, line);
    }
    reopens(&r);
    run(&mut r, "store 2");
    assert!(moving(&r, "1") && !moving(&r, "2"));
    reopens(&r);
    // Only a part of a group cannot lose an effect of the programmer.
    for line in ["clear", "Group 201 Reference", "wave dimmer 50", "f 1"] {
        run(&mut r, line);
    }
    let mut r = runner(&r.show());
    for line in ["clear", "Group 201 Reference", "wave pan 20", "f 1"] {
        run(&mut r, line);
    }
    let before = r.show();
    let error = r.command("stop", 0).unwrap_err();
    assert!(error.contains("whole group"), "{error}");
    assert_eq!(r.show(), before);
    reopens(&r);
}

#[test]
fn removed_group_offset_stays_removed() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference",
        "dimmer 80",
        "offset dimmer 10",
        "offset dimmer off",
    ] {
        run(&mut r, line);
    }
    reopens(&r);
    run(&mut r, "store 1");
    assert_eq!(level(&r, "1", 1, "dimmer.offset"), None);
    assert_eq!(level(&r, "1", 1, "dimmer"), Some(52428));
    reopens(&r);
}

#[test]
fn steps_and_library_effect_replace_a_group_chase() {
    for next in ["effect 1", "steps dimmer 10 50"] {
        let mut r = runner("[]");
        for line in [
            "f 1 thru 4",
            "Store Group 201",
            "effect 1 new step dimmer",
            "Group 201 Reference",
            "chase dimmer 100",
            next,
        ] {
            run(&mut r, line);
        }
        reopens(&r);
        run(&mut r, "store 1");
        assert_ne!(level(&r, "1", 1, "dimmer.width"), Some(16384), "{next}");
        reopens(&r);
    }
}

#[test]
fn set_type_family_compiles_group_references_again() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "family unit spots",
        "At 80",
        "Store Preset 5 as family",
        "clear",
        "Group 201 Reference",
        "Preset 5",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    for line in ["family unit off", "family unit spots"] {
        // Refused or compiled, but never a show that cannot be opened.
        let _ = r.command(line, 0);
        run(&mut r, "families");
        reopens(&r);
    }
}

#[test]
fn preview_then_convert_fixed_cue_without_changing_light() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 At 80",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    let before = r.show();
    run(&mut r, "group-reference-preview 1 201 intensity");
    assert_eq!(r.show(), before);
    run(&mut r, "group-reference-convert 1 201 intensity");
    assert_eq!(level(&r, "1", 1, "dimmer"), Some(52428));
    run(&mut r, "undo");
    assert_eq!(r.show(), before);
    run(&mut r, "group-reference-convert 1 201 intensity");
    for line in ["f 4 thru 6", "Store Group 201"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert_eq!(level(&r, "1", 4, "dimmer"), Some(52428));
}

#[test]
fn empty_referenced_group_survives_unpatch_and_can_be_reassigned() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Cue 1",
        "clear",
        "unpatch 1 thru 3",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert!(level(&r, "1", 4, "dimmer").is_some());
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert!(Show::loads(&r.show()).is_ok());
}

#[test]
fn show_with_stale_group_cache_is_refused_before_playback() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    let saved = r.show();
    let _load = runner(&saved);
    // Simulate an external change to the group's membership but not its cache.
    let mut show = Show::loads(&saved).unwrap();
    let id = show.groups.find("201").unwrap();
    show.groups.get_mut(&id).unwrap().holds.pop();
    let error = Runner::load(PATCH, FIXTURES, PROFILE, &show.dumps(), 0)
        .err()
        .unwrap();
    assert!(error.contains("group recipe cache"), "{error}");
    let before = r.show();
    let error = r.recover(&show.dumps(), 0).unwrap_err();
    assert!(error.contains("group recipe cache"), "{error}");
    assert_eq!(r.show(), before);
}

#[test]
fn touring_two_groups_mixed_palette_preset_and_new_fixture_type() {
    use lumora_engine::{
        profile::Profile,
        rig::{Rig, Types},
    };
    let types = Types::from([
        ("unit".into(), Profile::loads(PROFILE).unwrap()),
        (
            "generic-dimmer-rgbw".into(),
            Profile::loads(include_str!("../../profiles/generic-dimmer-rgbw.json")).unwrap(),
        ),
    ]);
    let open = |show: &str| {
        let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types.clone()).unwrap();
        Runner::open(rig, show, 0).unwrap()
    };
    let mut r = open("[]");
    for line in [
        "f 1 thru 4",
        "Store Group 201",
        "f 11 thru 14",
        "Store Group 202",
        "f 1",
        "cyan 25",
        "Store Palette Color 12 as universal",
        "zoom 80",
        "Store Palette Beam 80 as universal",
        "Palette Beam 80 Mode Absolute",
        "clear",
        "Group 201 Reference",
        "Color 12",
        "Beam 80",
        "At 70",
        "Store Preset 200.1",
        "clear",
        "Group 201",
        "Preset 200.1",
        "Fixture 20",
        "cyan 90",
        "pan 20",
        "At 45",
        "Group 202 Reference",
        "wave dimmer 80",
        "Store Cue 1 Fade 3 Delay 1",
        "clear",
        "Fixture 21 At 30",
        "Store Cue 2",
        "clear",
        "patch 25 thru 30 dimmer-rgbw 10.1",
        "f 7 thru 10",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    let old_phase = level(&r, "1", 12, "dimmer.phase");
    let fixed = level(&r, "1", 20, "cyan");
    let color = level(&r, "1", 7, "cyan");
    let zoom = level(&r, "1", 7, "zoom");
    assert!(old_phase.is_some() && fixed.is_some() && color.is_some() && zoom.is_some());
    let before = r.show();
    for line in ["f 30 thru 25", "Store Group 202"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "cyan"), None);
    assert_eq!(level(&r, "1", 12, "dimmer.phase"), None);
    assert_eq!(level(&r, "1", 30, "dimmer.phase"), Some(0));
    assert_eq!(level(&r, "1", 29, "dimmer.phase"), Some(54614));
    assert_eq!(level(&r, "2", 7, "cyan"), color);
    assert_eq!(level(&r, "2", 20, "cyan"), fixed);
    run(&mut r, "undo");
    assert_eq!(r.show(), before);
    run(&mut r, "redo");
    for line in [
        "Fixture 7",
        "cyan 75",
        "Store Palette Color 12 as universal",
        "clear",
        "Fixture 7",
        "zoom 20",
        "Store Palette Beam 80 as universal",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_ne!(level(&r, "1", 7, "cyan"), color);
    assert_eq!(level(&r, "2", 7, "zoom"), zoom);
    assert_eq!(level(&r, "2", 20, "cyan"), fixed);
    let saved = r.show();
    let mut loaded = open(&saved);
    run(&mut loaded, "g");
    loaded.tick(5_000_000).unwrap();
    let actual = loaded.why("7", 5_000_000).unwrap()["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["attribute"] == "cyan")
        .unwrap()["output"]
        .as_u64()
        .unwrap();
    assert_eq!(Some(actual as u16), level(&loaded, "1", 7, "cyan"));
    assert_eq!(loaded.show(), saved);
}

#[test]
fn live_group_remap_updates_the_active_cue_through_the_engine_edit() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Fixture 20 At 45",
        "Store Cue 1 Fade 0",
        "clear",
        "g",
    ] {
        run(&mut r, line);
    }
    let output = |r: &Runner, fixture: &str, now| {
        r.why(fixture, now).unwrap()["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["attribute"] == "dimmer")
            .unwrap()["output"]
            .as_u64()
            .unwrap()
    };
    r.tick(1_000_000).unwrap();
    let group = output(&r, "1", 1_000_000);
    let fixed = output(&r, "20", 1_000_000);
    assert!(group > fixed && fixed > 0);
    for line in ["f 2 thru 4", "Store Group 201"] {
        r.command(line, 1_000_000).unwrap();
    }
    r.tick(2_000_000).unwrap();
    assert_eq!(output(&r, "1", 2_000_000), 0);
    assert_eq!(output(&r, "2", 2_000_000), group);
    assert_eq!(output(&r, "4", 2_000_000), group);
    assert_eq!(output(&r, "20", 2_000_000), fixed);
}

#[test]
fn overlapping_cue_only_reveals_older_group_after_boundary_and_remap() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "f 2 thru 4",
        "Store Group 202",
        "Group 201 Reference At 30",
        "Store Cue 1",
        "clear",
        "Fixture 20 At 50",
        "Store Cue 2",
        "clear",
        "Fixture 21 At 40",
        "Store Cue 3",
        "clear",
        "Group 202 Reference At 80",
        "store 2 only",
        "clear",
    ] {
        run(&mut r, line);
    }
    let old = level(&r, "1", 1, "dimmer");
    let new = level(&r, "2", 4, "dimmer");
    assert_ne!(old, new);
    assert_eq!(level(&r, "2", 2, "dimmer"), new);
    assert_eq!(level(&r, "3", 2, "dimmer"), old);
    assert_eq!(level(&r, "3", 4, "dimmer"), None);
    for line in ["f 3 thru 5", "Store Group 202"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 2, "dimmer"), old);
    assert_eq!(level(&r, "2", 3, "dimmer"), new);
    assert_eq!(level(&r, "3", 3, "dimmer"), old);
    assert_eq!(level(&r, "3", 4, "dimmer"), None);
    assert_eq!(level(&r, "3", 5, "dimmer"), None);
    let reopened = runner(&r.show());
    assert_eq!(reopened.show(), r.show());
}

#[test]
fn block_snapshots_logical_groups_including_hidden_contributions() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "f 2 thru 4",
        "Store Group 202",
        "Group 201 Reference At 30",
        "Store Cue 1",
        "clear",
        "Group 202 Reference At 80",
        "Store Cue 2",
        "clear",
        "Fixture 20 At 50",
        "Store Cue 3",
        "clear",
        "block 3",
        "Group 201 Reference At 50",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    let old = level(&r, "3", 1, "dimmer");
    assert_ne!(level(&r, "1", 1, "dimmer"), old);
    let winner = level(&r, "3", 2, "dimmer");
    assert_ne!(winner, old);
    for line in ["f 4 thru 6", "Store Group 202"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "3", 2, "dimmer"), old);
    assert_eq!(level(&r, "3", 6, "dimmer"), winner);
    assert!(level(&r, "3", 20, "dimmer").is_some());
    let saved = r.show();
    let mut r = runner(&saved);
    run(&mut r, "unblock 3");
    assert_eq!(level(&r, "3", 2, "dimmer"), old);
    assert_eq!(level(&r, "3", 6, "dimmer"), winner);
}

#[test]
fn only_store_stops_at_a_block_without_freezing_old_members() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 30",
        "Store Cue 1",
        "clear",
        "Fixture 20 At 50",
        "Store Cue 2",
        "clear",
        "Fixture 21 At 40",
        "Store Cue 3",
        "clear",
        "block 3",
        "Group 201 Reference At 80",
        "store 2 only",
        "clear",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_ne!(level(&r, "2", 4, "dimmer"), level(&r, "3", 4, "dimmer"));
    assert_eq!(level(&r, "1", 4, "dimmer"), level(&r, "3", 4, "dimmer"));
    assert_eq!(level(&r, "3", 1, "dimmer"), None);
    assert!(level(&r, "3", 21, "dimmer").is_some());
}

#[test]
fn delete_and_restore_group_cue_preserves_hidden_reference_after_remap() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "f 2 thru 4",
        "Store Group 202",
        "Group 201 Reference At 30",
        "Store Cue 1",
        "clear",
        "Group 202 Reference At 80",
        "Store Cue 2",
        "clear",
        "Fixture 20 At 50",
        "Store Cue 3",
        "clear",
    ] {
        run(&mut r, line);
    }
    let old = level(&r, "1", 1, "dimmer");
    let winner = level(&r, "2", 2, "dimmer");
    run(&mut r, "delete cue 1");
    assert_eq!(level(&r, "2", 1, "dimmer"), old);
    assert_eq!(level(&r, "2", 2, "dimmer"), winner);
    for line in ["f 3 thru 5", "Store Group 201"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 5, "dimmer"), old);
    assert_eq!(level(&r, "2", 3, "dimmer"), winner);
    r = runner(&r.show());
    run(&mut r, "restore");
    assert_eq!(level(&r, "1", 5, "dimmer"), old);
    assert_eq!(level(&r, "2", 3, "dimmer"), winner);
    assert_eq!(level(&r, "3", 5, "dimmer"), old);
    let restored = runner(&r.show());
    assert_eq!(restored.show(), r.show());
}

#[test]
fn delete_and_restore_dynamic_preset_without_flattening_cues() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Preset 200.1",
        "clear",
        "delete preset 200.1",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    r = runner(&r.show());
    for line in [
        "restore",
        "Group 201",
        "Preset 200.1",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert!(level(&r, "1", 4, "dimmer").is_some());
    let before = r.show();
    assert!(r.command("delete preset 200.1", 0).is_err());
    assert_eq!(r.show(), before);
}

#[test]
fn store_palette_from_whole_reference_group_keeps_dynamic_intent() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference",
        "cyan 25",
        "Store Palette Color 12 as universal",
        "Store Cue 1",
        "clear",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    let old = level(&r, "1", 4, "cyan");
    assert!(old.is_some());
    assert_eq!(level(&r, "1", 1, "cyan"), None);
    for line in [
        "Fixture 4",
        "cyan 80",
        "Store Palette Color 12 as universal",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_ne!(level(&r, "1", 4, "cyan"), old);
    assert_eq!(level(&r, "1", 5, "cyan"), level(&r, "1", 4, "cyan"));
}

#[test]
fn spatial_group_effect_recalculates_phase_from_the_new_fixture_positions() {
    let mut r = runner("[]");
    for line in [
        "place 1 0 0 0",
        "place 2 2 0 0",
        "place 3 4 0 0",
        "place 4 10 0 0",
        "place 5 0 0 0",
        "place 6 5 0 0",
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference",
        "wave dimmer 80",
        "spread dimmer 100 along x",
        "Store Cue 1",
        "clear",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 5, "dimmer.phase"), Some(0));
    assert_eq!(level(&r, "1", 6, "dimmer.phase"), Some(43691));
    assert_eq!(level(&r, "1", 4, "dimmer.phase"), Some(21846));
    run(&mut r, "place 4 0 0 0");
    assert_eq!(level(&r, "1", 4, "dimmer.phase"), Some(0));
    assert_eq!(level(&r, "1", 6, "dimmer.phase"), Some(32768));
    let reopened = runner(&r.show());
    assert_eq!(reopened.show(), r.show());
}

#[test]
fn storing_recalled_dynamic_preset_does_not_create_self_reference() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Preset 200.1",
        "clear",
        "Group 201",
        "Preset 200.1",
        "Store Preset 200.1",
        "clear",
        "f 4 thru 6",
        "Store Group 201",
        "clear",
        "Group 201",
        "Preset 200.1",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert_eq!(level(&r, "1", 4, "dimmer"), Some(52428));
}

#[test]
fn whole_group_cue_part_follows_membership_and_survives_reopen() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Cue 1",
        "clear",
        "cuepart 1 2 for 1 thru 3",
        "cuepart 1 2 time 4",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    let show = Show::loads(&r.show()).unwrap();
    let cues = &show.lists.values().next().unwrap().cues;
    let id = cues.find_number("1").unwrap().unwrap();
    let parts = cues.parts(&id).unwrap();
    assert_eq!(parts[&2].time.up_us, 4_000_000);
    assert_eq!(
        parts[&2].keys,
        cues.changes(&id).unwrap().keys().cloned().collect()
    );
    assert_eq!(parts[&2].keys.len(), 3);
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert!(level(&r, "1", 4, "dimmer").is_some());
    r = runner(&r.show());
    run(&mut r, "delete cue 1");
    run(&mut r, "restore");
    assert_eq!(
        Show::loads(&r.show())
            .unwrap()
            .lists
            .values()
            .next()
            .unwrap()
            .cues
            .parts(&id)
            .unwrap()[&2],
        parts[&2]
    );
    run(&mut r, "cuepart 1 2 off");
    run(&mut r, "f 7 thru 9");
    run(&mut r, "Store Group 201");
    assert!(level(&r, "1", 7, "dimmer").is_some());
}

#[test]
fn update_of_group_value_changes_authored_rule_not_fixture_cache() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 30",
        "Store Cue 1",
        "clear",
        "c 1",
        "Group 201 Reference At 80",
        "Update",
        "clear",
        "f 4 thru 6",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert_eq!(level(&r, "1", 4, "dimmer"), Some(52428));
}

#[test]
fn library_effect_and_chase_redistribute_count_width_and_order() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 4",
        "Store Group 201",
        "effect 1 new step dimmer",
        "Group 201 Reference",
        "effect 1",
        "Store Cue 1",
        "clear",
        "Group 201 Reference",
        "chase dimmer 100",
        "Store Cue 2",
        "clear",
        "f 10 thru 5",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer.effect"), None);
    assert_eq!(level(&r, "1", 10, "dimmer.phase"), Some(0));
    assert_eq!(level(&r, "1", 5, "dimmer.phase"), Some(5));
    assert_eq!(level(&r, "1", 7, "dimmer.steps"), Some(6));
    assert_eq!(level(&r, "2", 10, "dimmer.width"), Some(10923));
    assert_eq!(level(&r, "2", 7, "dimmer.phase"), Some(32768));
    r = runner(&r.show());
    run(&mut r, "f 12");
    run(&mut r, "Store Group 201");
    assert_eq!(level(&r, "1", 12, "dimmer.steps"), Some(1));
    assert_eq!(level(&r, "2", 12, "dimmer.phase"), Some(0));
}

#[test]
fn cleared_unstored_group_recipes_do_not_pin_their_sources() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Group 201 Reference At 80",
        "Store Palette Intensity 12",
        "clear",
        "palette-delete intensity 12",
        "delete group 201",
        "restore",
        "restore",
        "Group 201 Reference",
        "Intensity Palette 12",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert!(r.command("delete group 201", 0).is_err());
    assert!(r.command("palette-delete intensity 12", 0).is_err());
    r = runner(&r.show());
    assert_eq!(level(&r, "1", 1, "dimmer"), Some(52428));
}

#[test]
fn selective_palette_remap_is_atomic_and_shared_store_enables_new_members() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 4",
        "Store Group 201",
        "At 80",
        "Store Palette Intensity 12",
        "clear",
        "Group 201 Reference",
        "Intensity Palette 12",
        "Store Preset 200.1",
        "Store Cue 1",
        "clear",
        "Fixture 5 Thru 7",
    ] {
        run(&mut r, line);
    }
    let before = r.show();
    let err = r.command("Store Group 201", 0).unwrap_err();
    assert!(err.contains("intensity palette 12"), "{err}");
    assert!(err.contains("universal"), "{err}");
    assert_eq!(r.show(), before);
    assert_eq!(level(&r, "1", 1, "dimmer"), Some(52428));
    assert_eq!(level(&r, "1", 5, "dimmer"), None);

    for line in [
        "Fixture 1 Thru 4 At 80",
        "Store Palette Intensity 12 as universal",
        "clear",
        "Fixture 5 Thru 7",
        "Store Group 201",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "1", 1, "dimmer"), None);
    assert_eq!(level(&r, "1", 5, "dimmer"), Some(52428));
    assert_eq!(level(&r, "1", 7, "dimmer"), Some(52428));
}

// Saved by the version before, where the tracked fixed value of fixture 2 in
// cue 1 stayed above the reference of cue 2. It opens and looks the same.
#[test]
fn show_saved_with_the_earlier_rule_opens_unchanged() {
    let old = include_str!("data/group-reference-earlier-rule.json");
    let mut r = runner(old);
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(16384));
    assert_eq!(level(&r, "2", 1, "dimmer"), Some(52428));
    reopens(&r);
    let mut recovered = runner("[]");
    recovered.recover(old, 0).unwrap();
    assert_eq!(recovered.show(), r.show());
    // A change of the group keeps what was seen, and a new store wins.
    for line in ["f 1 thru 4", "Store Group 201"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(16384));
    for line in ["Group 201 Reference At 80", "Store Cue 2", "clear"] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 2, "dimmer"), Some(52428));
    reopens(&r);
}

// Saved by the version before, after a stop that left its recipe behind.
#[test]
fn show_saved_after_a_stopped_group_effect_opens() {
    let old = include_str!("data/group-reference-stopped.json");
    let r = runner(old);
    reopens(&r);
    let mut r = runner(old);
    run(&mut r, "programmer 1");
    run(&mut r, "store 1");
    assert!(!moving(&r, "1"));
    assert_eq!(level(&r, "1", 1, "dimmer"), Some(52428));
}

/// Cue 2 holds a reference for itself only, after fixed 25 on fixture 2.
fn cue_only_between() -> Runner {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 2 At 25",
        "Store Cue 1",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 2",
        "clear",
        "Fixture 8 At 40",
        "Store Cue 3",
        "clear",
        "Group 201 Reference At 80",
        "store 2 only",
        "clear",
    ] {
        run(&mut r, line);
    }
    r
}

#[test]
fn explicit_store_of_the_given_back_value_is_kept() {
    let mut r = cue_only_between();
    for line in [
        "Fixture 2 At 25",
        "Store Cue 3",
        "clear",
        "Fixture 2 At 30",
        "Store Cue 1 track",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "3", 2, "dimmer"), Some(16384));
    reopens(&r);
}

#[test]
fn deleting_another_cue_keeps_later_behaviour() {
    let edit = |unrelated: bool| {
        let mut r = cue_only_between();
        for line in ["Fixture 7 At 40", "Store Cue 4", "clear"] {
            run(&mut r, line);
        }
        if unrelated {
            run(&mut r, "delete cue 4");
        }
        for line in ["Fixture 2 At 30", "Store Cue 1 track", "clear"] {
            run(&mut r, line);
        }
        reopens(&r);
        (1..=3)
            .map(|unit| level(&r, "3", unit, "dimmer"))
            .collect::<Vec<_>>()
    };
    assert_eq!(edit(true), edit(false));
}

#[test]
fn later_range_edit_wins_over_the_reference() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 2 At 30",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 2",
        "clear",
        "Fixture 9 At 40",
        "Store Cue 3",
        "clear",
        "in 1 thru 3 dimmer 30 for 2",
    ] {
        run(&mut r, line);
    }
    for cue in ["1", "2", "3"] {
        assert_eq!(level(&r, cue, 2, "dimmer"), Some(19661), "cue {cue}");
    }
    assert_eq!(level(&r, "2", 1, "dimmer"), Some(52428));
    reopens(&r);
}

// Saved by the version before, after a delete. It comes back as it did there.
#[test]
fn restore_of_what_was_deleted_before_the_upgrade_keeps_its_light() {
    for (name, old, lists) in [
        (
            "reference cue",
            include_str!("data/group-reference-deleted-reference-cue.json"),
            1,
        ),
        (
            "fixed cue",
            include_str!("data/group-reference-deleted-fixed-cue.json"),
            1,
        ),
        (
            "list",
            include_str!("data/group-reference-deleted-list.json"),
            2,
        ),
    ] {
        let mut r = runner(old);
        run(&mut r, "restore");
        let show = Show::loads(&r.show()).unwrap();
        assert_eq!(show.lists.len(), lists, "{name}");
        for list in show.lists.values() {
            let seen = |cue: &str, unit: usize| {
                let id = list.cues.find_number(cue).unwrap().unwrap();
                let key = (format!("iforte-ltx-{unit:02}"), "dimmer".to_string());
                list.cues.state_at(&id).unwrap().get(&key).map(|(v, _)| *v)
            };
            assert_eq!(seen("1", 2), Some(16384), "{name}");
            assert_eq!(seen("2", 2), Some(16384), "{name}");
            assert_eq!(seen("2", 1), Some(52428), "{name}");
            assert_eq!(seen("2", 3), Some(52428), "{name}");
        }
        reopens(&r);
    }
}
