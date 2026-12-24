//! Why a unit looks as it does, in words. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn desk(lines: &[&str]) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in lines {
        say(&mut r, line);
    }
    r
}

fn of(r: &Runner, unit: &str, attribute: &str) -> Value {
    let view = r.why(unit, 0).unwrap();
    let all = view["attributes"].as_array().unwrap();
    let found = all.iter().find(|a| a["attribute"] == attribute);
    found.unwrap().clone()
}

fn texts(row: &Value) -> Vec<&str> {
    let all = row["sources"].as_array().unwrap();
    all.iter().map(|s| s["text"].as_str().unwrap()).collect()
}

#[test]
fn it_names_what_wins_and_what_is_under_it() {
    let mut r = desk(&[
        "f 1 thru 4",
        "dimmer 100",
        "store 1",
        "name 1 Front",
        "cyan 60",
        "store 2",
        "clear",
    ]);
    assert_eq!(say(&mut r, "why 1"), "nothing sets anything on unit 1");
    say(&mut r, "time 1 0");
    say(&mut r, "time 2 0");
    say(&mut r, "g");
    say(&mut r, "g");
    let dimmer = of(&r, "1", "dimmer");
    assert_eq!(texts(&dimmer), ["cue 2"], "{dimmer}");
    say(&mut r, "f 1");
    say(&mut r, "dimmer 80");
    say(&mut r, "master 50");
    let dimmer = of(&r, "1", "dimmer");
    assert_eq!(texts(&dimmer), ["set by hand", "cue 2"]);
    assert_eq!(dimmer["then"], json!(["the master is at 50%"]));
    let text = say(&mut r, "why 1 dimmer");
    assert!(
        text.starts_with(
            "dimmer 40%: set by hand (80%); over cue 2 (100%); the master is at 50%; DMX 1."
        ),
        "{text}"
    );
    say(&mut r, "blackout on");
    let dimmer = of(&r, "1", "dimmer");
    assert_eq!(dimmer["then"], json!(["blackout holds it at 0%"]));
    assert_eq!(dimmer["output"], 0);
    // The others are as in the cue.
    assert_eq!(texts(&of(&r, "2", "dimmer")), ["cue 2"]);
    assert_eq!(of(&r, "9", "dimmer")["sources"], json!([]));

    for (line, wrong) in [
        ("why 99", "no unit 99"),
        ("why 1.3", "no unit 1.3"),
        ("why x", "no unit x"),
        ("why 1 smoke", "unit 1 has no smoke"),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), wrong);
    }
    assert!(r.command("why", 0).is_err());
}

#[test]
fn it_tells_which_cue_and_preset_it_is_from() {
    let mut r = desk(&[
        "f 1",
        "cyan 60",
        "preset 3 Blue",
        "clear",
        "f 1",
        "use 3",
        "store 1",
        "clear",
        "f 1",
        "dimmer 50",
        "store 2",
        "clear",
        "time 1 0",
        "time 2 0",
        "g",
        "g",
    ]);
    assert_eq!(
        texts(&of(&r, "1", "cyan")),
        ["cue 1, still in cue 2, preset 3 Blue"]
    );
    say(&mut r, "f 1");
    say(&mut r, "use 3");
    assert_eq!(texts(&of(&r, "1", "cyan"))[0], "set by hand, preset 3 Blue");
}
