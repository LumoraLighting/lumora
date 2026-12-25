//! Variables: levels with a name. Nothing is sent.

use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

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
