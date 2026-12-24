//! Buttons on the canvas that do commands. Nothing is sent.

use lumora_desk::canvas::Page;
use lumora_desk::runner::Runner;
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn open(show: &str) -> Result<Runner, String> {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0)
}

fn put(r: &mut Runner, own: Value) -> Result<(), String> {
    let page = json!([{ "id": "p", "name": "Show", "parts": [
        { "type": "button", "x": 0, "y": 0, "w": 200, "h": 90, "own": own },
    ] }]);
    let pages: Vec<Page> = serde_json::from_value(page).unwrap();
    let known = r.view(0).unwrap()["pages"]["count"].as_u64().unwrap();
    r.set_pages(known, pages).map(|_| ())
}

fn lines(r: &Runner) -> Vec<Value> {
    let view = r.view(0).unwrap();
    let all = view["buttons"].as_array().unwrap().iter();
    all.map(|b| b[1].clone()).collect()
}

#[test]
fn a_button_stays_with_its_things() {
    let mut r = open("[]").unwrap();
    for line in ["f 1", "cyan 100", "store 1", "store 2", "clear"] {
        r.command(line, 0).unwrap();
    }
    let kept = |r: &Runner, line: &str| r.action(line).unwrap()[0].clone();
    let (cue, off, value) = (kept(&r, "c 2"), kept(&r, "r 1"), kept(&r, "cyan 20"));
    assert_eq!(r.action("cyan 20").unwrap()[2], "Set a value: cyan 20");
    put(
        &mut r,
        json!({ "press": [cue, value], "let_go": [off], "hold": [cue], "colour": 2 }),
    )
    .unwrap();
    assert_eq!(lines(&r), ["c 2 1", "cyan 20", "r 1"]);
    for line in ["renumber cue 2 5", "renumber list 1 3"] {
        r.command(line, 0).unwrap();
    }
    let mut r = open(&r.snapshot().dumps()).unwrap();
    assert_eq!(lines(&r), ["c 5 3", "cyan 20", "r 3"]);
    r.command("delete cue 5", 0).unwrap();
    assert_eq!(lines(&r)[0], Value::Null);
    r.command("restore", 0).unwrap();
    assert_eq!(lines(&r)[0], "c 5 3");
}

#[test]
fn a_button_has_only_what_can_be_done() {
    let mut r = open("[]").unwrap();
    for line in ["fly", "", "key F5 g", "c 9", "use Nothing"] {
        assert!(r.action(line).is_err(), "{line}");
    }
    for own in [
        json!({ "press": "g" }),
        json!({ "press": ["g"] }),
        json!({ "hold": [[]] }),
        json!({ "shift": [[{ "text": "g\n" }]] }),
    ] {
        assert!(put(&mut r, own.clone()).is_err(), "{own}");
    }
    assert!(put(&mut r, json!({ "words": "Later" })).is_ok());
}
