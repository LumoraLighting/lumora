//! The track sheet, and changing a cue without the programmer. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};
use lumora_engine::profile::Profile;
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn open(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn run(r: &mut Runner, t: i64, lines: &[&str]) -> String {
    let mut last = String::new();
    for line in lines {
        match r.command(line, t) {
            Ok(Reply::Text(text)) => last = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    last
}

fn dimmer(r: &mut Runner, t: i64) -> u8 {
    r.tick(t).unwrap();
    r.frames()[0][52]
}

/// Units 1 to 3 at 100, 1 at 50 in cue 3, and unit 1 out of cue 5.
fn four() -> Runner {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "f 1 thru 3",
            "dimmer 100",
            "store 1",
            "clear",
            "f 9",
            "cyan 50",
            "store 2",
            "clear",
            "f 1",
            "dimmer 50",
            "store 3",
            "clear",
            "f 9",
            "cyan 0",
            "store 5",
            "clear",
            "f none",
        ],
    );
    r
}

fn set(sheet: &Value, cue: usize) -> Value {
    sheet["cues"][cue]["set"].clone()
}

#[test]
fn the_sheet_has_what_each_cue_sets() {
    let mut r = four();
    let sheet = r.track(1, "dimmer").unwrap();
    let units: Vec<&Value> = sheet["units"].as_array().unwrap().iter().collect();
    assert_eq!(units.len(), 3);
    assert_eq!(units[2]["number"], "3");
    let rows = [
        json!([[0, 65535, null], [1, 65535, null], [2, 65535, null]]),
        json!([]),
        json!([[0, 32768, null]]),
        json!([]),
    ];
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(set(&sheet, i), *row, "{i}");
    }
    assert_eq!(sheet["cues"][3]["number"], "5");
    // Those that are selected, also without anything in the list.
    run(&mut r, 0, &["f 3 20 9"]);
    let sheet = r.track(1, "cyan").unwrap();
    let units = sheet["units"].as_array().unwrap();
    let numbers: Vec<&str> = units.iter().filter_map(|u| u["number"].as_str()).collect();
    assert_eq!(numbers, ["3", "9", "20"]);
    assert_eq!(set(&sheet, 1), json!([[1, 32768, null]]));
    // A preset is told by its name.
    run(
        &mut r,
        0,
        &[
            "f 9",
            "cyan 20",
            "preset Sea",
            "in 3 cyan 5",
            "store 3",
            "clear",
        ],
    );
    let sheet = r.track(1, "cyan").unwrap();
    assert_eq!(set(&sheet, 2), json!([[0, 13107, "Sea"]]));
    assert!(r.track(7, "cyan").is_err());
    assert_eq!(r.track(1, "nothing").unwrap()["units"], json!([]));
}

#[test]
fn cells_are_there_too() {
    let mut r = four();
    let bar = Profile::loads(include_str!("../../profiles/generic-bar-12-rgb.json"));
    r.add_type("bar-12-rgb", bar.unwrap()).unwrap();
    run(&mut r, 0, &["patch 31 bar-12-rgb 9.1"]);
    run(
        &mut r,
        0,
        &["f 31.2 31.10", "dimmer 40", "store 1", "clear", "f none"],
    );
    let numbers = |r: &Runner| -> Vec<String> {
        let sheet = r.track(1, "dimmer").unwrap();
        let units = sheet["units"].as_array().unwrap().iter();
        units
            .map(|u| u["number"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(numbers(&r), ["1", "2", "3", "31.2", "31.10"]);
    run(&mut r, 0, &["in 3 dimmer 10 for 31.2"]);
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(set(&sheet, 2), json!([[0, 32768, null], [3, 6554, null]]));
    run(&mut r, 0, &["f 31.10"]);
    assert_eq!(numbers(&r), ["31.10"]);
}

#[test]
fn a_cue_is_changed_without_the_programmer() {
    let mut r = four();
    let before = r.track(1, "dimmer").unwrap();
    // It says how far that goes.
    let reply = run(&mut r, 0, &["in 1 dimmer 30 for 1"]);
    assert!(reply.ends_with("in cue 1. It goes on to cue 2"), "{reply}");
    let reply = run(&mut r, 0, &["in 1 dimmer 30 for 1 thru 2"]);
    assert!(reply.ends_with("to the end of the list"), "{reply}");
    let reply = run(&mut r, 0, &["in 5 dimmer 30 for 1"]);
    assert!(reply.ends_with("in cue 5"), "{reply}");
    let view = r.view(0).unwrap();
    assert_eq!(
        (&view["programmer"], &view["selection"]),
        (&json!(0), &json!([]))
    );
    run(&mut r, 0, &["undo", "undo", "undo"]);
    assert_eq!(r.track(1, "dimmer").unwrap(), before);

    // Off lets the cue before go on, and release lets go.
    run(&mut r, 0, &["in 3 dimmer off for 1"]);
    assert_eq!(set(&r.track(1, "dimmer").unwrap(), 2), json!([]));
    let reply = run(&mut r, 0, &["in 3 dimmer off for 1"]);
    assert!(reply.contains("already"), "{reply}");
    run(&mut r, 0, &["in 3 dimmer release for 1"]);
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(set(&sheet, 2), json!([[0, null, null]]));

    // The selection, a spread, degrees and DMX.
    run(&mut r, 0, &["f 1 thru 3", "in 3 dimmer 0 thru 100"]);
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(
        set(&sheet, 2),
        json!([[0, 0, null], [1, 32768, null], [2, 65535, null]])
    );
    run(
        &mut r,
        0,
        &["in 3 pan 0deg for 1", "in 3 cyan dmx 128 for 1", "f none"],
    );
    let sheet = r.track(1, "cyan").unwrap();
    assert_eq!(set(&sheet, 2), json!([[0, 32768, null]]));

    for wrong in [
        "in 3",
        "in 3 dimmer",
        "in 3 dimmer 50",
        "in 4 dimmer 50 for 1",
        "in 3 dimmer 101 for 1",
        "in 3 dimmer 50 for 99",
        "in 3 dimmer 50 for",
        "in 3 nothing 50 for 1",
        "in x dimmer 5 for 1",
        "in 3 dimmer for 1",
        "in 3 dimmer.speed 50 for 1",
    ] {
        assert!(r.command(wrong, 0).is_err(), "{wrong}");
    }
}

#[test]
fn a_change_in_the_cue_on_stage_shows() {
    let mut r = four();
    run(&mut r, 0, &["time 1 0", "time 2 0", "g", "g"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    // It comes from cue 1, and cue 2 is on.
    run(&mut r, S, &["in 1 dimmer 20 for 1"]);
    assert_eq!(dimmer(&mut r, 30 * S), 51);
    // Not what comes later.
    run(&mut r, 30 * S, &["in 3 dimmer 90 for 1"]);
    assert_eq!(dimmer(&mut r, 60 * S), 51);
    run(&mut r, 60 * S, &["in 2 dimmer 40 for 1"]);
    assert_eq!(dimmer(&mut r, 90 * S), 102);
    run(&mut r, 90 * S, &["undo"]);
    assert_eq!(dimmer(&mut r, 120 * S), 51);
}
