//! Variables: levels with a name, and effects that go by them. Nothing is sent.

use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;
const PAN: usize = 1;
const DIMMER: usize = 53;

fn open(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn variables(r: &Runner) -> Value {
    r.view(0).unwrap()["variables"].clone()
}

fn one(number: u16, name: &str, level: f64) -> Value {
    json!({ "number": number, "name": name, "level": level })
}

#[test]
fn a_variable_is_made_and_set() {
    let mut r = open("[]");
    assert_eq!(variables(&r), json!([]));
    assert_eq!(say(&mut r, "variable size 50"), "variable 1 size at 50%");
    say(&mut r, "variable Big  speed 12,5%");
    assert_eq!(
        variables(&r),
        json!([one(1, "size", 50.0), one(2, "Big speed", 12.5)])
    );
    r.saved();
    // A level is neither a change of the show nor an undo step.
    let undo = r.view(0).unwrap()["undo"].clone();
    assert_eq!(say(&mut r, "variable SIZE 0"), "variable 1 size at 0%");
    say(&mut r, "variable 2 100");
    assert!(r.is_saved());
    assert_eq!(r.view(0).unwrap()["undo"], undo);
    assert_eq!(
        variables(&r),
        json!([one(1, "size", 0.0), one(2, "Big speed", 100.0)])
    );
}

#[test]
fn removing_and_undo() {
    let mut r = open("[]");
    say(&mut r, "variable size 50");
    say(&mut r, "variable speed 25");
    r.saved();
    assert_eq!(
        say(&mut r, "variable size off"),
        "variable 1 size is removed"
    );
    assert!(!r.is_saved());
    assert_eq!(variables(&r), json!([one(2, "speed", 25.0)]));
    // It comes back with its number, and at 100 as when it was away.
    say(&mut r, "undo");
    assert!(r.is_saved());
    assert_eq!(
        variables(&r),
        json!([one(1, "size", 100.0), one(2, "speed", 25.0)])
    );
    say(&mut r, "redo");
    assert_eq!(variables(&r), json!([one(2, "speed", 25.0)]));
    // A number is not used again.
    say(&mut r, "variable size 10");
    assert_eq!(
        variables(&r),
        json!([one(2, "speed", 25.0), one(3, "size", 10.0)])
    );
    // Also making is an undo step.
    say(&mut r, "undo");
    assert_eq!(variables(&r), json!([one(2, "speed", 25.0)]));
    say(&mut r, "redo");
    assert_eq!(
        variables(&r),
        json!([one(2, "speed", 25.0), one(3, "size", 100.0)])
    );
}

#[test]
fn undo_does_not_free_a_number() {
    let mut r = open("[]");
    say(&mut r, "variable a 10");
    say(&mut r, "undo");
    say(&mut r, "variable b 10");
    assert_eq!(variables(&r), json!([one(2, "b", 10.0)]));
    say(&mut r, "undo");
    assert_eq!(variables(&r), json!([]));
    say(&mut r, "variable c 10");
    assert_eq!(variables(&r), json!([one(3, "c", 10.0)]));
}

#[test]
fn undo_after_a_restart_does_not_free_a_number() {
    let mut r = open("[]");
    say(&mut r, "variable a 10");
    say(&mut r, "variable a off");
    say(&mut r, "variable b 10");
    say(&mut r, "undo");
    let mut next = open(&r.show());
    let history = Packer::default().pack(r.history());
    assert_eq!(next.remember(&history), Ok(true));
    // Back over steps of the earlier run, and forth again.
    say(&mut next, "undo");
    assert_eq!(variables(&next), json!([one(1, "a", 100.0)]));
    say(&mut next, "undo");
    say(&mut next, "redo");
    say(&mut next, "redo");
    say(&mut next, "redo");
    assert_eq!(variables(&next), json!([one(2, "b", 100.0)]));
    say(&mut next, "undo");
    say(&mut next, "variable c 10");
    assert_eq!(variables(&next), json!([one(3, "c", 10.0)]));
}

#[test]
fn the_show_keeps_names_and_numbers() {
    let mut r = open("[]");
    say(&mut r, "variable size 50");
    say(&mut r, "variable speed 25");
    say(&mut r, "variable speed off");
    let saved = r.show();
    let file: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        file["variables"],
        json!({ "made": 2, "names": { "1": "size" } })
    );
    let mut again = open(&saved);
    assert_eq!(variables(&again), json!([one(1, "size", 100.0)]));
    assert!(again.is_saved());
    // Not that of the one that was removed before.
    say(&mut again, "variable other 1");
    assert_eq!(again.view(0).unwrap()["variables"][1]["number"], 3);
}

#[test]
fn an_older_show_opens() {
    let r = open(r#"{"cues":[],"groups":{},"presets":{}}"#);
    assert_eq!(variables(&r), json!([]));
    assert!(!r.show().contains("variables"));
}

#[test]
fn a_wrong_file_is_refused() {
    for wrong in [
        r#"{"made":1,"names":{"2":"a"}}"#,
        r#"{"made":1,"names":{"0":"a"}}"#,
        r#"{"made":65,"names":{}}"#,
        r#"{"made":2,"names":{"1":"a","2":"A"}}"#,
        r#"{"made":1,"names":{"1":"2 a"}}"#,
        r#"{"made":1,"names":{"1":"a"},"levels":{}}"#,
    ] {
        let show = format!(r#"{{"variables":{wrong}}}"#);
        assert!(Show::loads(&show).is_err(), "{wrong}");
    }
}

#[test]
fn bad_names_and_levels() {
    let mut r = open("[]");
    say(&mut r, "variable size 50");
    let before = r.show();
    let long = format!("variable {} 1", "a".repeat(61));
    for bad in [
        "variable",
        "variable a",
        "variable 50",
        "variable off",
        "variable 2 50",
        "variable 2b 50",
        "variable all 50",
        "variable none 50",
        "variable thru 50",
        "variable a 101",
        "variable a -1",
        "variable a half",
        "variable size 101",
        "variable a off",
        "variable a\u{7} 1",
        &long,
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad:?}");
    }
    assert_eq!(r.show(), before);
    assert_eq!(variables(&r), json!([one(1, "size", 50.0)]));
}

#[test]
fn a_show_makes_at_most_64() {
    let mut r = open("[]");
    for n in 1..=64 {
        say(&mut r, &format!("variable v{n} 1"));
    }
    assert!(r.command("variable more 1", 0).is_err());
    say(&mut r, "variable v1 off");
    assert!(r.command("variable more 1", 0).is_err());
    say(&mut r, "variable v64 2");
}

#[test]
fn a_macro_keeps_the_last_level_of_a_movement() {
    let mut r = open("[]");
    say(&mut r, "record");
    for line in [
        "variable a 10",
        "variable a 20",
        "variable b 30",
        "variable a 40",
        "variable a off",
    ] {
        r.command_in(Some(1), line, 0).unwrap();
    }
    let view = r.view(0).unwrap();
    let steps = view["recording"].as_array().unwrap().iter();
    let steps: Vec<&str> = steps.map(|s| s[1].as_str().unwrap()).collect();
    assert_eq!(steps, ["variable a 40", "variable b 30", "variable a off"]);
}

fn run(r: &mut Runner, t: i64, lines: &[&str]) {
    for line in lines {
        if let Err(e) = r.command(line, t) {
            panic!("{line}: {e}");
        }
        // Effects start and change speed when the light is made.
        r.tick(t).unwrap();
    }
}

/// Channel `c` of unit 1, 0 to 100, at time `t`.
fn out(r: &mut Runner, t: i64, c: usize) -> i64 {
    r.tick(t).unwrap();
    (f64::from(r.frames()[0][c - 1]) / 2.55).round() as i64
}

/// How many values are set by hand.
fn set_by_hand(r: &Runner) -> Value {
    r.view(0).unwrap()["programmer"].clone()
}

/// A wave from 100 down to 0 that takes 2 s, so it is lowest at 1 s.
fn waving() -> Runner {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &["variable deep 50", "f 1", "dimmer 100", "wave dimmer 0"],
    );
    r
}

/// A ramp from 0 to 100 that takes 2 s.
fn ramping() -> Runner {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &["variable rate 50", "f 1", "dimmer 0", "ramp dimmer 100"],
    );
    r
}

#[test]
fn size_by_a_variable() {
    let mut r = waving();
    assert_eq!(out(&mut r, S, DIMMER), 0);
    assert_eq!(say(&mut r, "size by deep"), "size by variable 1 on dimmer");
    assert_eq!(out(&mut r, S, DIMMER), 50);
    run(&mut r, S, &["variable deep 20"]);
    assert_eq!(out(&mut r, S, DIMMER), 80);
    // Removed, it counts as all of it.
    run(&mut r, S, &["variable deep off"]);
    assert_eq!(out(&mut r, S, DIMMER), 0);

    // By number, on one attribute, and no longer.
    run(&mut r, S, &["variable other 40", "size dimmer by 2"]);
    assert_eq!(out(&mut r, S, DIMMER), 60);
    assert_eq!(
        say(&mut r, "size dimmer by off"),
        "size by no variable on dimmer"
    );
    assert_eq!(out(&mut r, S, DIMMER), 0);
    run(&mut r, S, &["variable other 10"]);
    assert_eq!(out(&mut r, S, DIMMER), 0);
}

#[test]
fn speed_by_a_variable() {
    let mut r = ramping();
    run(&mut r, 0, &["speed by rate"]);
    assert_eq!(out(&mut r, S, DIMMER), 25);
    // No jump, and then at full speed.
    run(&mut r, S, &["variable rate 100"]);
    assert_eq!(out(&mut r, S, DIMMER), 25);
    assert_eq!(out(&mut r, 2 * S, DIMMER), 75);
    // Removed, it counts as all of it.
    run(&mut r, 2 * S, &["variable rate 0"]);
    assert_eq!(out(&mut r, 3 * S, DIMMER), 75);
    run(&mut r, 3 * S, &["variable rate off"]);
    assert_eq!(out(&mut r, 7 * S / 2, DIMMER), 0);

    run(&mut r, 4 * S, &["variable slow 0", "speed dimmer by slow"]);
    assert_eq!(out(&mut r, 5 * S, DIMMER), 25);
    run(&mut r, 5 * S, &["speed dimmer by off"]);
    assert_eq!(out(&mut r, 6 * S, DIMMER), 75);
}

#[test]
fn follow_a_variable() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &["variable big wash 50", "f 1", "dimmer 20", "pan 50"],
    );
    assert_eq!(
        say(&mut r, "follow dimmer 100 big wash"),
        "follow on dimmer of 1 units, by variable 1"
    );
    run(&mut r, 0, &["follow pan 10 big wash"]);
    let both = |r: &mut Runner, t| [out(r, t, DIMMER), out(r, t, PAN)];
    for t in [0, S / 2, 7 * S] {
        assert_eq!(both(&mut r, t), [60, 55]);
    }
    run(&mut r, 7 * S, &["variable big wash 25"]);
    assert_eq!(both(&mut r, 7 * S), [40, 53]);
    run(&mut r, 7 * S, &["variable big wash off"]);
    assert_eq!(both(&mut r, 7 * S), [100, 60]);
    // In degrees too, of the 540 that the unit has.
    run(
        &mut r,
        7 * S,
        &["variable turn 50", "follow pan 108 deg turn"],
    );
    assert_eq!(out(&mut r, 7 * S, PAN), 60);
    run(&mut r, 7 * S, &["stop"]);
    assert_eq!(both(&mut r, 8 * S), [20, 50]);
}

#[test]
fn stop_removes_them_all() {
    let mut r = waving();
    run(&mut r, 0, &["size by deep", "speed by deep"]);
    run(&mut r, 0, &["stop"]);
    assert_eq!(out(&mut r, S, DIMMER), 100);
    // Only the dimmer itself is left.
    assert_eq!(set_by_hand(&r), 1);
    // A new effect has neither.
    run(&mut r, 2 * S, &["wave dimmer 0"]);
    assert_eq!(out(&mut r, 3 * S, DIMMER), 0);

    // Also when they are in a cue.
    run(
        &mut r,
        4 * S,
        &["size by deep", "speed by deep", "store 1", "clear", "g"],
    );
    run(&mut r, 20 * S, &["f 1", "stop"]);
    assert_eq!(out(&mut r, 21 * S, DIMMER), 100);
    run(&mut r, 22 * S, &["wave dimmer 0"]);
    assert_eq!(out(&mut r, 23 * S, DIMMER), 0);
}

#[test]
fn a_new_effect_keeps_or_drops_the_variables() {
    // Changed while it runs, it keeps both.
    let mut r = waving();
    run(
        &mut r,
        0,
        &["size by deep", "speed by deep", "wave dimmer 20"],
    );
    assert_eq!(out(&mut r, 2 * S, DIMMER), 60);

    // The variable of follow is not the size of what comes after it.
    let mut r = waving();
    run(&mut r, 0, &["follow dimmer 0 deep", "wave dimmer 0"]);
    assert_eq!(out(&mut r, S, DIMMER), 0);
    // Nor is the size of a wave what follow goes by.
    run(
        &mut r,
        2 * S,
        &["size by deep", "variable far 20", "follow dimmer 0 far"],
    );
    assert_eq!(out(&mut r, 2 * S, DIMMER), 80);

    // With more units it starts over, but the speed and its variable stay.
    let mut r = ramping();
    run(&mut r, 0, &["speed by rate", "size by rate"]);
    run(&mut r, 0, &["f 1 2", "ramp dimmer 100", "spread 0"]);
    assert_eq!(out(&mut r, S, DIMMER), 25);
}

#[test]
fn a_cue_keeps_what_an_effect_goes_by() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "variable deep 50",
            "variable rate 50",
            "variable near 50",
            "f 1",
            "dimmer 100",
            "pan 50",
            "wave dimmer 0",
            "size by deep",
            "speed by rate",
            "follow pan 10 near",
            "store 1",
            "clear",
        ],
    );
    let saved = r.show();
    assert_eq!(out(&mut r, S, DIMMER), 0);
    // Half the speed, so lowest at 2 s.
    run(&mut r, 10 * S, &["g"]);
    assert_eq!(out(&mut r, 12 * S, DIMMER), 50);
    assert_eq!(out(&mut r, 12 * S, PAN), 55);
    run(&mut r, 12 * S, &["variable deep 20", "variable near 100"]);
    assert_eq!(out(&mut r, 12 * S, DIMMER), 80);
    assert_eq!(out(&mut r, 12 * S, PAN), 60);

    // A show that is opened starts with all of each, also on the same engine.
    run(&mut r, 12 * S, &["variable deep 0", "variable near 0"]);
    r.change_show(open(&saved), "other", 20 * S).unwrap();
    // What was on stage has faded out.
    r.tick(30 * S).unwrap();
    run(&mut r, 40 * S, &["g"]);
    assert_eq!(out(&mut r, 41 * S, DIMMER), 0);
    assert_eq!(out(&mut r, 41 * S, PAN), 60);
    run(&mut r, 41 * S, &["variable deep 50", "variable near 50"]);
    assert_eq!(out(&mut r, 41 * S, DIMMER), 50);
    assert_eq!(out(&mut r, 41 * S, PAN), 55);
}

#[test]
fn a_preset_keeps_what_an_effect_goes_by() {
    let mut r = waving();
    run(&mut r, 0, &["size by deep", "preset Deep", "clear"]);
    run(&mut r, 0, &["f 1", "dimmer 100", "use Deep"]);
    assert_eq!(out(&mut r, S, DIMMER), 50);
    run(&mut r, S, &["variable deep 20"]);
    assert_eq!(out(&mut r, S, DIMMER), 80);
}

#[test]
fn what_cannot_go_by_a_variable() {
    let mut r = waving();
    let before = r.show();
    let set = set_by_hand(&r);
    for bad in [
        "size",
        "size 50",
        "size by",
        "size dimmer by",
        "size by missing",
        "size by 2",
        "size pan by deep",
        "size pan by off",
        "size dimmer pan by deep",
        "speed by missing",
        "speed pan by deep",
        "follow dimmer 50",
        "follow dimmer 50 missing",
        "follow dimmer 101 deep",
        "follow dimmer half deep",
        "follow pan 101 deep",
        "follow gobo 50 deep",
        "follow nothing 50 deep",
        "follow 1 50 deep",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad:?}");
    }
    assert_eq!(set_by_hand(&r), set);
    assert_eq!(out(&mut r, S, DIMMER), 0);
    assert_eq!(r.show(), before);
    run(&mut r, 0, &["clear"]);
    for bad in ["size by deep", "speed by off"] {
        assert!(r.command(bad, 0).is_err(), "{bad:?}");
    }
    // Without a selection there is nothing to start it on.
    let mut r = open("[]");
    run(&mut r, 0, &["variable deep 50"]);
    assert!(r.command("follow dimmer 50 deep", 0).is_err());
}

const TILT: usize = 3;

/// The dimmer of unit 2, 0 to 100, at time `t`.
fn second(r: &mut Runner, t: i64) -> i64 {
    r.tick(t).unwrap();
    (f64::from(r.frames()[0][54 + DIMMER - 1]) / 2.55).round() as i64
}

#[test]
fn a_preset_effect_goes_by_no_variable_of_the_one_before() {
    let mut r = open("[]");
    // Saved before there is a variable, so it names none.
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 100",
            "wave dimmer 0",
            "preset Plain",
            "clear",
        ],
    );
    run(
        &mut r,
        0,
        &[
            "variable deep 20",
            "f 1",
            "dimmer 100",
            "follow dimmer 0 deep",
        ],
    );
    run(&mut r, 0, &["use Plain"]);
    assert_eq!(out(&mut r, S, DIMMER), 0);
}

#[test]
fn a_stored_effect_does_not_track_the_variables_of_the_one_before() {
    for before in [
        &["follow dimmer 0 v"][..],
        &["wave dimmer 0", "size by v", "speed by v"],
    ] {
        let mut r = open("[]");
        run(&mut r, 0, &["variable v 20", "f 1", "dimmer 100"]);
        run(&mut r, 0, before);
        run(&mut r, 0, &["store 1", "clear"]);
        // Cue 2 is made while nothing plays.
        run(
            &mut r,
            0,
            &["f 1", "dimmer 100", "wave dimmer 0", "store 2", "clear"],
        );
        run(&mut r, 10 * S, &["g"]);
        run(&mut r, 20 * S, &["g"]);
        let seen = [40, 41, 42, 43].map(|half| out(&mut r, half * S / 2, DIMMER));
        // All the way, and there and back in 2 s.
        assert_eq!((seen[0] + seen[2], seen[1] + seen[3]), (100, 100));
        assert_eq!(
            seen[0].abs_diff(seen[2]).max(seen[1].abs_diff(seen[3])),
            100
        );
    }
}

#[test]
fn a_changed_effect_gives_no_unit_the_variable_of_another() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &["variable rate 50", "f 1 2", "ramp dimmer 100", "spread 0"],
    );
    run(
        &mut r,
        0,
        &["f 1", "speed by rate", "f 1 2", "ramp dimmer 100"],
    );
    assert_eq!(out(&mut r, S, DIMMER), 25);
    assert_eq!(second(&mut r, S), 50);
}

#[test]
fn steps_of_pan_and_tilt_go_by_the_same() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "variable v 50",
            "f 1",
            "pan 50",
            "tilt 50",
            "wave tilt 20",
            "speed tilt by v",
            "steps pan 10 -10",
            "steps tilt 10 -10",
        ],
    );
    for t in [S / 2, 3 * S / 2, 5 * S / 2, 7 * S / 2] {
        assert_eq!(out(&mut r, t, PAN), out(&mut r, t, TILT), "{t}");
    }
}

#[test]
fn size_and_speed_by_leave_follow_alone() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "variable far 20",
            "variable deep 50",
            "f 1",
            "dimmer 100",
            "follow dimmer 0 far",
            "f 2",
            "dimmer 100",
            "wave dimmer 0",
        ],
    );
    run(&mut r, 0, &["f 1 2", "size by deep", "speed by deep"]);
    assert_eq!(out(&mut r, 2 * S, DIMMER), 80);
    assert_eq!(second(&mut r, 2 * S), 50);
    run(&mut r, 2 * S, &["f 1"]);
    for bad in ["size by deep", "size by off", "speed by deep"] {
        assert!(r.command(bad, 2 * S).is_err(), "{bad:?}");
    }
    assert_eq!(out(&mut r, 2 * S, DIMMER), 80);
}

#[test]
fn the_page_is_told_what_follow_does() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &["variable v 50", "f 1", "pan 50", "follow pan -10 v"],
    );
    let view = r.view(0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    let effect = &all.find(|a| a["name"] == "pan").unwrap()["effect"];
    assert_eq!(effect["name"], "follow");
    assert!((effect["to"].as_f64().unwrap() + 10.0).abs() < 0.01);
    for none in ["bpm", "beats", "spread"] {
        assert!(effect[none].is_null(), "{none}");
    }
}

/// What the page is told runs on this attribute.
fn told(r: &Runner, name: &str) -> Value {
    let view = r.view(0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.find(|a| a["name"] == name).unwrap()["effect"].clone()
}

#[test]
fn a_follow_is_only_told_if_all_the_effects_are() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "variable v 50",
            "f 1",
            "dimmer 100",
            "follow dimmer 0 v",
            "f 2",
            "dimmer 100",
            "wave dimmer 20",
        ],
    );
    for (units, name) in [("f 1 2", "wave"), ("f 2 1", "wave"), ("f 1", "follow")] {
        run(&mut r, 0, &[units]);
        assert_eq!(told(&r, "dimmer")["name"], name, "{units}");
    }
    run(&mut r, 0, &["f 1 2"]);
    let effect = told(&r, "dimmer");
    assert_eq!(effect["bpm"], 30.0);
    assert!((effect["to"].as_f64().unwrap() - 20.0).abs() < 0.01);
}

#[test]
fn update_preset_takes_no_variable_as_nothing_said() {
    let mut r = open("[]");
    // Stored before there is a variable, so the cue says nothing about one.
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 100",
            "wave dimmer 0",
            "preset Deep",
            "store 1",
        ],
    );
    run(&mut r, 0, &["clear", "variable v 50", "g"]);
    run(&mut r, S, &["f 1", "use Deep"]);
    let nothing = r.command("update preset", S).unwrap_err();
    assert!(!nothing.contains("without a preset"), "{nothing}");
    run(&mut r, S, &["dimmer 60"]);
    let done = say(&mut r, "update preset");
    assert!(!done.contains("settings of effects"), "{done}");
}

#[test]
fn a_fader_sets_a_level_that_no_macro_records() {
    let mut r = open("[]");
    say(&mut r, "variable size 50");
    say(&mut r, "record");
    r.saved();
    let undo = r.view(0).unwrap()["undo"].clone();
    r.set_variable(1, u16::MAX / 4, 0).unwrap();
    assert_eq!(variables(&r), json!([one(1, "size", 25.0)]));
    assert!(r.is_saved());
    assert_eq!(r.view(0).unwrap()["undo"], undo);
    assert_eq!(r.view(0).unwrap()["recording"].as_array().unwrap().len(), 0);
    assert_eq!(r.set_variable(2, 0, 0).unwrap_err(), "no variable 2");
    assert_eq!(variables(&r), json!([one(1, "size", 25.0)]));
}

#[test]
fn the_page_is_told_which_variables_an_effect_goes_by() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "variable my size 100",
            "variable pace 100",
            "f 1 2",
            "dimmer 100",
        ],
    );
    run(&mut r, 0, &["variable my size 50", "variable pace 50"]);
    run(&mut r, 0, &["wave dimmer 0"]);
    let by = |r: &Runner| {
        let effect = told(r, "dimmer");
        (effect["size_by"].clone(), effect["speed_by"].clone())
    };
    assert_eq!(by(&r), (json!(0), json!(0)));
    run(
        &mut r,
        0,
        &["size dimmer by my size", "speed dimmer by pace"],
    );
    assert_eq!(by(&r), (json!(1), json!(2)));
    run(&mut r, 0, &["f 1", "speed dimmer by off", "f 1 2"]);
    assert_eq!(by(&r), (json!(1), Value::Null));
    run(&mut r, 0, &["follow dimmer 50 my size"]);
    assert_eq!(by(&r), (json!(1), json!(0)));
}

#[test]
fn follow_by_changes_only_the_variable_of_follows() {
    let mut r = open("[]");
    run(&mut r, 0, &["variable a 100", "variable b 50"]);
    run(&mut r, 0, &["f 1", "follow dimmer 80 a"]);
    run(&mut r, 0, &["f 2", "follow dimmer 40 a"]);
    run(&mut r, 0, &["f 3", "wave dimmer 20"]);
    run(&mut r, 0, &["f 1 thru 4", "follow dimmer by b"]);
    let effect = |r: &mut Runner, unit: u16| {
        run(r, 0, &[&format!("f {unit}")]);
        told(r, "dimmer")
    };
    for (unit, to) in [(1, 80.0), (2, 40.0)] {
        let e = effect(&mut r, unit);
        assert_eq!((&e["name"], &e["size_by"]), (&json!("follow"), &json!(2)));
        assert!((e["to"].as_f64().unwrap() - to).abs() < 0.01, "{unit}");
    }
    assert_eq!(effect(&mut r, 3)["size_by"], 0);
    assert!(effect(&mut r, 4).is_null());
    // A wave has none.
    run(&mut r, 0, &["f 3"]);
    for (line, want) in [
        ("follow by a", "the selected units have no follow"),
        ("follow by off", "no variable off"),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), want);
    }
}

#[test]
fn new_never_touches_a_variable_that_is_there() {
    let mut r = open("[]");
    say(&mut r, "variable my size 30");
    for name in ["My  Size", "my,size"] {
        let line = format!("variable {name} new");
        let e = r.command(&line, 0).unwrap_err();
        assert_eq!(e, "variable 1 has this name already", "{name}");
    }
    // A number is another way to say which, and not a name.
    for name in ["+1", "1"] {
        assert!(r.command(&format!("variable {name} new"), 0).is_err());
    }
    assert_eq!(variables(&r), json!([one(1, "my size", 30.0)]));
    say(&mut r, "variable pace new");
    assert_eq!(variables(&r)[1], one(2, "pace", 100.0));
}

#[test]
fn a_level_for_another_show_or_variable_is_refused() {
    let mut r = open("[]");
    say(&mut r, "variable size 50");
    let opened = r.view(0).unwrap()["opened"].as_u64().unwrap();
    r.is_variable(1, Some("size"), Some(opened)).unwrap();
    // A fader says neither.
    r.is_variable(1, None, None).unwrap();
    assert_eq!(
        r.is_variable(1, Some("speed"), Some(opened)).unwrap_err(),
        "no variable 1 named speed"
    );
    // Another show, also one whose variable has the same number and name.
    let mut next = open("[]");
    say(&mut next, "variable size 100");
    r.change_show(next, "other", 0).unwrap();
    assert_eq!(
        r.is_variable(1, Some("size"), Some(opened)).unwrap_err(),
        "no variable 1: another show is open"
    );
    assert_eq!(variables(&r), json!([one(1, "size", 100.0)]));
}

fn levels(r: &Runner) -> Vec<f64> {
    let all = variables(r);
    let all = all.as_array().unwrap().iter();
    all.map(|v| (v["level"].as_f64().unwrap() * 10.0).round() / 10.0)
        .collect()
}

#[test]
fn a_chain_of_calculations_drives_an_effect() {
    let mut r = waving();
    // `deep` is 50.
    run(
        &mut r,
        0,
        &[
            "variable half = deep / 2",
            "variable size = min(half + 5, 100)",
            "size by size",
        ],
    );
    assert_eq!(levels(&r), [50.0, 25.0, 30.0]);
    assert_eq!(out(&mut r, S, DIMMER), 70);
    run(&mut r, S, &["variable deep 90"]);
    assert_eq!(levels(&r), [90.0, 45.0, 50.0]);
    assert_eq!(out(&mut r, S, DIMMER), 50);
    // A fader too.
    r.set_variable(1, 0, S).unwrap();
    assert_eq!(levels(&r), [0.0, 0.0, 5.0]);
    assert_eq!(out(&mut r, S, DIMMER), 95);
    assert_eq!(variables(&r)[1]["calculated"], "deep / 2");
    assert!(variables(&r)[0].get("calculated").is_none());

    // Another calculation counts at once, also back and forth with undo.
    r.set_variable(1, u16::MAX, S).unwrap();
    run(&mut r, S, &["variable half = deep - 20"]);
    assert_eq!(levels(&r), [100.0, 80.0, 85.0]);
    run(&mut r, S, &["undo"]);
    assert_eq!(levels(&r), [100.0, 50.0, 55.0]);
    run(&mut r, S, &["redo"]);
    assert_eq!(levels(&r), [100.0, 80.0, 85.0]);
    assert_eq!(out(&mut r, S, DIMMER), 15);
}

#[test]
fn what_an_expression_can_say() {
    let mut r = open("[]");
    say(&mut r, "variable big wash 40");
    say(&mut r, "variable min 10");
    for (expression, want) in [
        ("big wash + min", 50.0),
        ("Big   Wash*2", 80.0),
        ("min(big wash, min)", 10.0),
        ("max (big wash, min) - min", 30.0),
        ("abs(min - big wash)", 30.0),
        ("sqrt(big wash * min)", 20.0),
        ("-min + 25%", 15.0),
        ("(min + 2) * 3 - 6 / 2", 33.0),
        ("12.5", 12.5),
        ("big wash * 3", 100.0),
        ("min - big wash", 0.0),
        ("big wash / 0", 0.0),
        ("sqrt(0 - 4) + 1", 1.0),
    ] {
        say(&mut r, &format!("variable x = {expression}"));
        assert_eq!(levels(&r)[2], want, "{expression}");
    }
    // Too large for any number, and what is left of that.
    let huge = format!("1{}", "0".repeat(60));
    let huge = [huge.as_str(); 3].join(" * ");
    say(&mut r, &format!("variable x = {huge}"));
    assert_eq!(levels(&r)[2], 100.0);
    assert_eq!(variables(&r).as_array().unwrap().len(), 3);
    // A name can start with a point, and a number too.
    say(&mut r, "variable x = .5 + 1");
    assert_eq!(levels(&r)[2], 1.5);
    say(&mut r, "variable .w 9");
    say(&mut r, "variable x = .w + .5");
    assert_eq!(levels(&r)[2], 9.5);
    // Names can be off and new.
    say(&mut r, "variable off 7");
    say(&mut r, "variable new 8");
    say(&mut r, "variable x = off");
    assert_eq!(levels(&r)[2], 7.0);
    say(&mut r, "variable x = off + new");
    assert_eq!(levels(&r)[2], 15.0);
}

#[test]
fn what_is_refused_for_a_calculation() {
    let mut r = open("[]");
    say(&mut r, "variable a 10");
    say(&mut r, "variable b = a * 2");
    say(&mut r, "variable c = b + 1");
    let (show, before) = (r.show(), variables(&r));
    for (line, want) in [
        ("variable a = a", "a cannot be calculated from itself"),
        ("variable d = d + 1", "d cannot be calculated from itself"),
        (
            "variable a = b",
            "b is calculated from a, so this would go in a circle",
        ),
        (
            "variable a = 1 + c",
            "c is calculated from a, so this would go in a circle",
        ),
        ("variable d = a + nothing", "no variable nothing"),
        ("variable d = a a", "no variable a a"),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), want, "{line}");
    }
    let deep = format!("variable d = {}a{}", "(".repeat(40), ")".repeat(40));
    let signs = format!("variable d = {}a", "-".repeat(40));
    let long = format!("variable d = a{}", " + 1".repeat(60));
    for bad in [
        "variable d =",
        "variable = a",
        "variable d = a +",
        "variable d = (a",
        "variable d = a)",
        "variable d = a = 1",
        "variable d = min(a)",
        "variable d = pow(a, 2)",
        "variable d = 2 a",
        "variable d = 1.2.3",
        "variable 9 = a",
        &deep,
        &signs,
        &long,
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad:?}");
    }
    // It cannot be set by hand, whichever way.
    let set = "variable 2 is calculated as a * 2, so it cannot be set";
    assert_eq!(r.command("variable b 50", 0).unwrap_err(), set);
    assert_eq!(r.command_in(Some(1), "variable 2 0", 0).unwrap_err(), set);
    assert_eq!(r.set_variable(2, 0, 0).unwrap_err(), set);
    assert!(r.command("variable b new", 0).is_err());
    assert_eq!(r.show(), show);
    assert_eq!(variables(&r), before);
}

#[test]
fn a_variable_that_is_read_stays() {
    let mut r = open("[]");
    say(&mut r, "variable a 10");
    say(&mut r, "variable b = a * 2");
    assert_eq!(
        r.command("variable a off", 0).unwrap_err(),
        "b is calculated from a. Remove b or change its calculation first"
    );
    assert_eq!(levels(&r), [10.0, 20.0]);
    say(&mut r, "variable b off");
    say(&mut r, "variable a off");
    assert_eq!(variables(&r), json!([]));
    // Both come back, and the calculation is done again.
    say(&mut r, "undo");
    say(&mut r, "undo");
    assert_eq!(levels(&r), [100.0, 100.0]);
    say(&mut r, "variable a 30");
    assert_eq!(levels(&r), [30.0, 60.0]);
}

#[test]
fn the_show_keeps_the_calculation() {
    let mut r = open("[]");
    say(&mut r, "variable a 10");
    say(&mut r, "variable b = a  / 2");
    // One made before what it is calculated from.
    say(&mut r, "variable c 1");
    say(&mut r, "variable a = c - 40");
    let saved = r.show();
    let file: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        file["variables"]["calculated"],
        json!({ "1": "c - 40", "2": "a / 2" })
    );
    let mut again = open(&saved);
    assert!(again.is_saved());
    assert_eq!(levels(&again), [60.0, 30.0, 100.0]);
    say(&mut again, "variable c 50");
    assert_eq!(levels(&again), [10.0, 5.0, 50.0]);
    // Also when changes that were not saved are taken up again.
    let mut next = open("[]");
    next.recover(&saved, 0).unwrap();
    assert_eq!(levels(&next), [60.0, 30.0, 100.0]);

    for wrong in [
        r#"{"made":1,"names":{"1":"a"},"calculated":{"2":"1"}}"#,
        r#"{"made":1,"names":{"1":"a"},"calculated":{"1":"a"}}"#,
        r#"{"made":1,"names":{"1":"a"},"calculated":{"1":"b"}}"#,
        r#"{"made":2,"names":{"1":"a","2":"b"},"calculated":{"1":"b","2":"a"}}"#,
    ] {
        let show = format!(r#"{{"variables":{wrong}}}"#);
        assert!(Show::loads(&show).is_err(), "{wrong}");
    }
}
