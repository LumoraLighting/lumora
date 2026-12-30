//! `home`, `sneak`, `select last` and `select active`, by what goes out. The
//! times are made up. Nothing is sent.

use std::path::Path;

use lumora_desk::apps::Right;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Users};
use serde_json::{json, Map, Value};

const PROFILE: &str = r#"{"manufacturer": "Test", "model": "head", "mode": "test", "channels": 3,
  "attributes": [
    {"name": "pan", "coarse": 1, "fine": null, "default": 32768,
     "physical": {"from": -270, "to": 270, "unit": "deg"}},
    {"name": "dimmer", "coarse": 2, "fine": null, "default": 0},
    {"name": "cyan", "coarse": 3, "fine": null, "default": 0}
  ]}"#;

const S: i64 = 1_000_000;

fn load() -> Runner {
    let id = |n| format!("head-{n}");
    let patch: Vec<Value> = (1..=4)
        .map(|n| json!({"fixture": id(n), "universe": 1, "address": 3 * n - 2, "channels": 3}))
        .collect();
    let fixtures: Map<String, Value> = (1..=4).map(|n| (id(n), json!(n))).collect();
    let (patch, fixtures) = (json!(patch).to_string(), json!(fixtures).to_string());
    Runner::load(&patch, &fixtures, PROFILE, "[]", 0).unwrap()
}

fn at(r: &mut Runner, now: i64, lines: &[&str]) -> String {
    let mut said = String::new();
    for line in lines {
        match r.command(line, now) {
            Ok(Reply::Text(text)) => said = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    said
}

fn out(r: &Runner, unit: u64, attribute: &str, now: i64) -> u64 {
    let why = r.why(&unit.to_string(), now).unwrap();
    let mut all = why["attributes"].as_array().unwrap().iter();
    let found = all.find(|a| a["attribute"] == attribute).unwrap();
    found["output"].as_u64().unwrap()
}

fn percent(p: f64) -> u64 {
    (p / 100.0 * 65535.0).round() as u64
}

/// About there, as fades are in whole steps.
#[track_caller]
fn near(is: u64, p: f64) {
    assert!(is.abs_diff(percent(p)) <= 2, "{is} is not {p} %");
}

/// Cue 1 has dimmer 40 and cyan 20 on all, and is on stage.
fn playing() -> Runner {
    let mut r = load();
    at(
        &mut r,
        0,
        &["f all", "dimmer 40", "cyan 20", "store 1", "clear", "g"],
    );
    r
}

#[test]
fn home_sets_the_defaults_by_hand_and_is_undone() {
    let mut r = playing();
    at(&mut r, S, &["f 1 thru 2", "dimmer 90", "pan 10", "home"]);
    for unit in [1, 2] {
        assert_eq!(out(&r, unit, "dimmer", S), 0);
        assert_eq!(out(&r, unit, "cyan", S), 0);
        assert_eq!(out(&r, unit, "pan", S), 32768);
    }
    near(out(&r, 3, "dimmer", S), 40.0);
    at(&mut r, 2 * S, &["undo"]);
    near(out(&r, 1, "dimmer", 2 * S), 90.0);
    near(out(&r, 1, "pan", 2 * S), 10.0);
    near(out(&r, 1, "cyan", 2 * S), 20.0);

    at(&mut r, 3 * S, &["home dimmer"]);
    assert_eq!(out(&r, 1, "dimmer", 3 * S), 0);
    near(out(&r, 1, "pan", 3 * S), 10.0);
    near(out(&r, 1, "cyan", 3 * S), 20.0);
    assert!(r.command("home gobo", 3 * S).is_err());
    assert!(r.command("home dimmer cyan", 3 * S).is_err());
}

#[test]
fn home_stops_an_effect_that_would_move_the_unit_away() {
    let mut r = load();
    at(
        &mut r,
        0,
        &["f 1", "wave dimmer 90", "store 1", "clear", "g"],
    );
    at(&mut r, S, &["f 1", "home"]);
    for quarter in 4..12 {
        assert_eq!(out(&r, 1, "dimmer", quarter * S / 4), 0);
    }
}

#[test]
fn sneak_fades_to_what_is_under() {
    let mut r = playing();
    at(&mut r, S, &["f 1 thru 2", "dimmer 100", "f 1", "sneak"]);
    near(out(&r, 1, "dimmer", S), 100.0);
    near(out(&r, 1, "dimmer", S + 5 * S / 2), 70.0);
    near(out(&r, 1, "dimmer", 6 * S), 40.0);
    // Only the selected unit lets go.
    near(out(&r, 2, "dimmer", 6 * S), 100.0);
    // Undo brings it back at once.
    at(&mut r, 7 * S, &["undo"]);
    near(out(&r, 1, "dimmer", 7 * S), 100.0);
    near(out(&r, 1, "dimmer", 20 * S), 100.0);

    at(&mut r, 20 * S, &["sneak 10"]);
    near(out(&r, 1, "dimmer", 25 * S), 70.0);
    near(out(&r, 1, "dimmer", 30 * S), 40.0);
    at(&mut r, 31 * S, &["dimmer 100", "sneak 0"]);
    near(out(&r, 1, "dimmer", 31 * S), 40.0);
}

#[test]
fn a_new_value_by_hand_wins_over_a_sneak() {
    let mut r = playing();
    at(&mut r, S, &["f 1", "dimmer 100", "sneak"]);
    at(&mut r, 3 * S, &["dimmer 80"]);
    near(out(&r, 1, "dimmer", 3 * S), 80.0);
    near(out(&r, 1, "dimmer", 20 * S), 80.0);
}

#[test]
fn a_cue_wins_over_a_sneak_in_its_own_time() {
    // From 88, where the sneak is, half way to the 10 of the cue.
    for (time, halfway) in [("0", 10.0), ("2", 49.0)] {
        let mut r = playing();
        let cue = format!("time 2 {time}");
        at(&mut r, 0, &["f 1", "dimmer 10", "store 2", &cue, "clear"]);
        at(&mut r, S, &["f 1", "dimmer 100", "cyan 60", "sneak"]);
        at(&mut r, 2 * S, &["g"]);
        near(out(&r, 1, "dimmer", 3 * S), halfway);
        near(out(&r, 1, "dimmer", 4 * S), 10.0);
        near(out(&r, 1, "dimmer", 20 * S), 10.0);
        // The cue says nothing new about cyan, which sneaks on.
        near(out(&r, 1, "cyan", 7 * S / 2), 40.0);
        near(out(&r, 1, "cyan", 6 * S), 20.0);
    }
}

#[test]
fn sneak_goes_to_the_value_of_another_programmer() {
    let mut r = playing();
    at(&mut r, S, &["f 1", "dimmer 60", "programmer new Two"]);
    at(&mut r, S, &["f 1", "dimmer 100", "sneak"]);
    near(out(&r, 1, "dimmer", 7 * S / 2), 80.0);
    near(out(&r, 1, "dimmer", 6 * S), 60.0);
}

#[test]
fn nothing_selected_or_set() {
    let mut r = playing();
    at(&mut r, S, &["f none"]);
    for line in ["home", "home dimmer", "sneak", "sneak 2"] {
        assert!(r.command(line, S).is_err(), "{line}");
    }
    let said = at(&mut r, S, &["f 1", "sneak 60"]);
    assert_eq!(said, "nothing is set by hand on 1 units");
    // No time is left over for the next change.
    at(&mut r, S, &["dimmer 100", "clear"]);
    near(out(&r, 1, "dimmer", S), 40.0);
    assert!(r.command("sneak soon", S).is_err());
}

#[test]
fn select_last_and_active() {
    let mut r = load();
    assert!(r.command("select last", 0).is_err());
    at(&mut r, 0, &["f 1 thru 2", "f 3"]);
    assert_eq!(at(&mut r, 0, &["select last"]), "2 units selected");
    assert_eq!(at(&mut r, 0, &["Select Last"]), "1 units selected");
    at(&mut r, 0, &["f none", "select last", "dimmer 50"]);
    near(out(&r, 3, "dimmer", 0), 50.0);
    at(&mut r, 0, &["f 1", "dimmer 1", "f 2", "cyan 50", "f none"]);
    assert_eq!(at(&mut r, 0, &["select active"]), "2 units selected");
    at(&mut r, 0, &["Home"]);
    assert_eq!(at(&mut r, 0, &["select active"]), "no units selected");
}

#[test]
fn the_limits_of_a_user_hold() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("home-limits");
    let _ = std::fs::remove_dir_all(&home);
    let users = Users::open(&home).0;
    for words in ["add Kim change", "add Lee change"] {
        users.order(order(words).unwrap().unwrap()).unwrap();
    }
    let mut r = playing();
    r.set_users(Users::open(&home).0);
    at(&mut r, 0, &["f 1 thru 2", "group 1 Front", "clear"]);
    for words in ["user Kim units Front", "user Lee attributes colour"] {
        match r.command(words, 0).unwrap() {
            Reply::Users(order) => Users::open(&home).0.order(order).unwrap(),
            other => panic!("{words}: {other:?}"),
        };
    }
    let mut work = |who: &str, lines: &[&str]| {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        let done = r.work_as(who, "127.0.0.1", Right::Change, None, &lines);
        (
            done,
            out(&r, 1, "dimmer", 10 * S),
            out(&r, 3, "dimmer", 10 * S),
        )
    };
    let (done, _, other) = work("Kim", &["f 3", "home"]);
    assert!(done.is_err(), "{done:?}");
    near(other, 40.0);
    let (done, own, _) = work("Kim", &["f 1", "home"]);
    assert!(done.is_ok(), "{done:?}");
    assert_eq!(own, 0);
    let (done, own, _) = work("Kim", &["f 1", "sneak"]);
    assert!(done.is_ok(), "{done:?}");
    near(own, 40.0);
    let (done, own, _) = work("Lee", &["f 1", "home"]);
    assert!(done.is_err(), "{done:?}");
    near(own, 40.0);
    let (done, own, _) = work("Lee", &["f 1", "home cyan"]);
    assert!(done.is_ok(), "{done:?}");
    near(own, 40.0);
}

/// Where the cue does not take the light from where it is, it must not jump.
#[test]
fn a_cue_that_lets_go_during_a_sneak_does_not_jump() {
    for (cued, by_hand, attribute) in [
        ("pan 20", "pan 80", "pan"),
        ("offset pan 10", "offset pan 30", "pan"),
    ] {
        let mut r = load();
        at(&mut r, 0, &["f 1", "dimmer 10", "store 1", cued, "store 2"]);
        at(&mut r, 0, &["time 1 2", "clear", "g", "g"]);
        at(&mut r, S, &["f 1", by_hand, "sneak"]);
        let before = out(&r, 1, attribute, 2 * S);
        at(&mut r, 2 * S, &["b"]);
        let after = out(&r, 1, attribute, 2 * S);
        assert!(after.abs_diff(before) <= 2, "{cued}: {before} to {after}");
        // Both are over: what cue 1 gives.
        assert_eq!(out(&r, 1, attribute, 20 * S), 32768, "{cued}");
    }
}

/// `select` had no other use before than `select floor`, and `f` goes on as it
/// did beside groups with these names.
#[test]
fn groups_named_last_and_active_are_as_before() {
    let mut r = load();
    at(&mut r, 0, &["f 1 thru 2", "group last", "group active"]);
    assert_eq!(at(&mut r, 0, &["f 4", "f active"]), "2 units selected");
    // `f last` is the unit before, also with such a group.
    at(&mut r, 0, &["f 4", "f last", "dimmer 50"]);
    near(out(&r, 3, "dimmer", 0), 50.0);
}
