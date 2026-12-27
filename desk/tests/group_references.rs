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
    let unit = fixtures
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, n)| *n == unit)
        .unwrap()
        .0;
    cues.state_at(&id)
        .unwrap()
        .get(&(unit.to_string(), attr.to_string()))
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

#[test]
fn earlier_fixed_override_takes_priority_immediately() {
    let mut r = runner("[]");
    for line in [
        "f 1 thru 3",
        "Store Group 201",
        "Fixture 8 At 50",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 2",
        "clear",
        "Fixture 2 At 25",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    assert_eq!(level(&r, "2", 2, "dimmer"), level(&r, "1", 2, "dimmer"));
    assert_ne!(level(&r, "2", 2, "dimmer"), level(&r, "2", 3, "dimmer"));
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
}
