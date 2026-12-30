//! `highlight`, `remdim` and stepping through the selection, by what goes out.
//! The times are made up. Nothing is sent, but to the test itself.

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Desk, Stage, DIMMER};
use lumora_desk::apps::Right;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Users};
use serde_json::{json, Map, Value};

const PROFILE: &str = r#"{"manufacturer": "Test", "model": "head", "mode": "test", "channels": 7,
  "inverted": ["cyan"],
  "attributes": [
    {"name": "pan", "coarse": 1, "fine": null, "default": 32768},
    {"name": "dimmer", "coarse": 2, "fine": null, "default": 0},
    {"name": "cyan", "coarse": 3, "fine": null, "default": 0},
    {"name": "shutter", "coarse": 4, "fine": null, "default": 8224, "transition": "snap"},
    {"name": "colour_wheel_1", "coarse": 5, "fine": null, "default": 0, "transition": "snap"},
    {"name": "amber", "coarse": 6, "fine": null, "default": 0},
    {"name": "control", "coarse": 7, "fine": null, "default": 0, "transition": "locked"}
  ]}"#;

fn load() -> Runner {
    let id = |n| format!("head-{n}");
    let patch: Vec<Value> = (1..=4)
        .map(|n| json!({"fixture": id(n), "universe": 1, "address": 7 * n - 6, "channels": 7}))
        .collect();
    let fixtures: Map<String, Value> = (1..=4).map(|n| (id(n), json!(n))).collect();
    let (patch, fixtures) = (json!(patch).to_string(), json!(fixtures).to_string());
    Runner::load(&patch, &fixtures, PROFILE, "[]", 0).unwrap()
}

fn at(r: &mut Runner, lines: &[&str]) -> String {
    let mut said = String::new();
    for line in lines {
        match r.command(line, 0) {
            Ok(Reply::Text(text)) => said = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    said
}

fn out(r: &Runner, unit: u64, attribute: &str) -> u64 {
    let why = r.why(&unit.to_string(), 0).unwrap();
    let mut all = why["attributes"].as_array().unwrap().iter();
    let found = all.find(|a| a["attribute"] == attribute).unwrap();
    found["output"].as_u64().unwrap()
}

fn dimmers(r: &Runner) -> [u64; 4] {
    [1, 2, 3, 4].map(|n| (out(r, n, "dimmer") * 100 + 32767) / 65535)
}

/// All at 40 %, with colour, a closed shutter and amber, by hand.
fn coloured() -> Runner {
    let mut r = load();
    at(
        &mut r,
        &[
            "f all",
            "dimmer 40",
            "cyan 50",
            "shutter 0",
            "colour_wheel_1 30",
            "amber 60",
            "clear",
        ],
    );
    at(
        &mut r,
        &[
            "f all",
            "dimmer 40",
            "cyan 50",
            "shutter 0",
            "colour_wheel_1 30",
            "amber 60",
        ],
    );
    r
}

const LOOK: [&str; 5] = ["dimmer", "cyan", "shutter", "colour_wheel_1", "amber"];

fn look(r: &Runner, unit: u64) -> [u64; 5] {
    LOOK.map(|a| out(r, unit, a))
}

#[test]
fn highlight_and_remdim_lie_over_the_output_only() {
    let mut r = coloured();
    let before = [1, 2, 3, 4].map(|n| look(&r, n));
    at(&mut r, &["f 2", "highlight on"]);
    assert_eq!(look(&r, 2), [65535, 0, 8224, 0, 0]);
    assert_eq!(out(&r, 2, "control"), 0);
    assert_eq!(look(&r, 1), before[0]);
    at(&mut r, &["remdim on"]);
    assert_eq!(dimmers(&r), [0, 100, 0, 0]);
    // It follows the selection.
    at(&mut r, &["f 3"]);
    assert_eq!(dimmers(&r), [0, 0, 100, 0]);
    // With nothing selected nothing is laid over.
    at(&mut r, &["f none"]);
    assert_eq!(dimmers(&r), [40; 4]);
    at(&mut r, &["f 2", "highlight off"]);
    assert_eq!(dimmers(&r), [0, 40, 0, 0]);
    at(&mut r, &["remdim off"]);
    assert_eq!([1, 2, 3, 4].map(|n| look(&r, n)), before);
}

#[test]
fn a_store_and_undo_know_nothing_of_it() {
    let mut r = coloured();
    let before = look(&r, 2);
    at(&mut r, &["f 2", "highlight on", "remdim on", "store 1"]);
    // Undo takes back the store, and not the highlight.
    at(&mut r, &["undo"]);
    assert_eq!(dimmers(&r), [0, 100, 0, 0]);
    at(&mut r, &["redo", "capture"]);
    at(&mut r, &["highlight off", "remdim off", "clear", "g"]);
    assert_eq!(look(&r, 2), before);
    assert_eq!(look(&r, 1), before);
}

#[test]
fn blackout_and_the_grand_master_are_over_it() {
    let mut r = coloured();
    at(&mut r, &["f 2", "highlight on", "master 50"]);
    assert_eq!(dimmers(&r)[1], 50);
    at(&mut r, &["blackout on"]);
    assert_eq!(dimmers(&r), [0; 4]);
    at(&mut r, &["blackout off", "master 100"]);
    assert_eq!(dimmers(&r)[1], 100);
}

#[test]
fn next_and_last_step_through_the_selection() {
    let mut r = coloured();
    at(&mut r, &["f 2 thru 4", "highlight on", "remdim on"]);
    assert_eq!(dimmers(&r), [0, 100, 100, 100]);
    let lit = |r: &mut Runner, line: &str| {
        at(r, &[line]);
        dimmers(r)
    };
    assert_eq!(lit(&mut r, "next"), [0, 100, 0, 0]);
    assert_eq!(lit(&mut r, "next"), [0, 0, 100, 0]);
    assert_eq!(lit(&mut r, "f next"), [0, 0, 0, 100]);
    assert_eq!(lit(&mut r, "next"), [0, 100, 0, 0]);
    assert_eq!(lit(&mut r, "last"), [0, 0, 0, 100]);
    assert_eq!(lit(&mut r, "Previous"), [0, 0, 100, 0]);
    assert_eq!(lit(&mut r, "select all of them"), [0, 100, 100, 100]);
    // From the whole selection `last` starts at its end.
    assert_eq!(lit(&mut r, "last"), [0, 0, 0, 100]);
    // What was selected before is the whole, as with any selection.
    assert_eq!(lit(&mut r, "select last"), [0, 100, 100, 100]);
    // One unit that was chosen by itself steps through all units.
    at(
        &mut r,
        &["highlight off", "remdim off", "f 4", "next", "dimmer 7"],
    );
    assert_eq!(dimmers(&r), [7, 40, 40, 40]);
    assert!(r.command("select all of them", 0).is_err());
}

#[test]
fn each_user_has_their_own_within_their_limits() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("highlight-users");
    let _ = std::fs::remove_dir_all(&home);
    let users = Users::open(&home).0;
    for words in ["add Kim change", "add Lee change"] {
        users.order(order(words).unwrap().unwrap()).unwrap();
    }
    let mut r = coloured();
    r.set_users(Users::open(&home).0);
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = now.clone();
    r.set_clock(move || *clock.lock().unwrap());
    at(&mut r, &["f 1 thru 2", "group 1 Front"]);
    match r.command("user Kim units Front", 0).unwrap() {
        Reply::Users(order) => Users::open(&home).0.order(order).unwrap(),
        other => panic!("{other:?}"),
    };
    let work = |r: &mut Runner, who: &str, lines: &[&str]| {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        r.work_as(who, "127.0.0.1", Right::Change, None, &lines)
    };
    // Only their units, also of the others.
    work(&mut r, "Kim", &["f 1", "highlight on", "remdim on"]).unwrap();
    assert_eq!(dimmers(&r), [100, 0, 40, 40]);
    work(&mut r, "Kim", &["f 3", "highlight on"]).unwrap();
    assert_eq!(dimmers(&r), [40, 40, 40, 40]);
    work(&mut r, "Kim", &["f 1", "highlight on"]).unwrap();
    // Another's highlight is spared, and theirs stays while the desk works.
    work(&mut r, "Lee", &["f 2", "highlight on"]).unwrap();
    assert_eq!(dimmers(&r), [100, 100, 40, 40]);
    at(&mut r, &["f 4", "highlight on"]);
    assert_eq!(dimmers(&r), [100, 100, 40, 100]);
    // Kim goes away, Lee does not.
    *now.lock().unwrap() += Duration::from_secs(45);
    work(&mut r, "Lee", &["f 2"]).unwrap();
    *now.lock().unwrap() += Duration::from_secs(30);
    r.watch_highlight(0).unwrap();
    assert_eq!(dimmers(&r), [40, 100, 40, 100]);
    // Back again, it is not on.
    work(&mut r, "Kim", &["f 1"]).unwrap();
    assert_eq!(dimmers(&r), [40, 100, 40, 100]);
    r.forget_user("Lee");
    r.watch_highlight(0).unwrap();
    assert_eq!(dimmers(&r), [40, 40, 40, 100]);
}

#[test]
fn it_goes_with_the_desk_while_the_engine_goes_on() {
    let stage = Stage::new("highlight");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("f 1\ndimmer 40\nhighlight on\n");
    stage.wait_for(DIMMER, 255);
    // The desk is gone without a word, and the engine goes on.
    desk.child.kill().unwrap();
    desk.child.wait().unwrap();
    stage.wait_for(DIMMER, 102);
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("still running");
    stage.drain();
    stage.wait_for(DIMMER, 102);
    desk.say("q!\n");
}
