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

/// What unit 1 has in each cue: set there, or `None` if it only goes on.
fn sheet(r: &Runner) -> Vec<Value> {
    let sheet = r.track(1, "dimmer").unwrap();
    let cues = sheet["cues"].as_array().unwrap();
    let first = |c: &Value| {
        let set = c["set"].as_array().unwrap().iter().find(|s| s[0] == 0);
        set.map_or(json!("on"), |s| s[1].clone())
    };
    cues.iter().map(first).collect()
}

#[test]
fn a_change_goes_as_far_as_it_is_told() {
    const FULL: u16 = 65535;
    const HALF: u16 = 32768;
    let mut r = four();
    assert_eq!(
        sheet(&r),
        [json!(FULL), json!("on"), json!(HALF), json!("on")]
    );
    let said = run(&mut r, 0, &["in 1 dimmer 20 only for 1"]);
    assert_eq!(said, "dimmer 20 on 1 units in cue 1");
    assert_eq!(
        sheet(&r),
        [json!(13107), json!(FULL), json!(HALF), json!("on")]
    );
    run(&mut r, 0, &["undo"]);
    // Cue 3 sets it, so there is nothing to stop.
    let said = run(&mut r, 0, &["in 1 dimmer 20 to 2 for 1"]);
    assert!(said.ends_with("It goes on to cue 2"), "{said}");
    assert_eq!(
        sheet(&r),
        [json!(13107), json!("on"), json!(HALF), json!("on")]
    );
    run(&mut r, 0, &["undo"]);
    let said = run(&mut r, 0, &["in 1 dimmer 20 to 3 for 2"]);
    assert!(said.ends_with("It goes on to cue 3"), "{said}");
    let two = r.track(1, "dimmer").unwrap();
    assert_eq!(two["cues"][3]["set"], json!([[1, FULL, null]]));
    run(&mut r, 0, &["undo"]);
    // Letting go, and saying nothing, are changes too.
    run(&mut r, 0, &["in 3 dimmer off only for 1"]);
    assert_eq!(
        sheet(&r),
        [json!(FULL), json!("on"), json!("on"), json!(HALF)]
    );
    run(&mut r, 0, &["undo", "in 3 dimmer release only for 1"]);
    assert_eq!(
        sheet(&r),
        [json!(FULL), json!("on"), json!(null), json!(HALF)]
    );
    run(&mut r, 0, &["undo"]);
    for (line, why) in [
        ("in 3 dimmer 20 to 1 for 1", "cue 1 is before"),
        ("in 3 dimmer 20 to 9 for 1", "no cue 9"),
        ("in 3 dimmer only for 1", "which value"),
        ("store 3 5", "store CUE"),
    ] {
        let e = r.command(line, 0).unwrap_err();
        assert!(e.contains(why), "{line}: {e}");
    }
}

#[test]
fn a_cue_is_stored_for_itself() {
    let mut r = four();
    run(&mut r, 0, &["f 1 2", "dimmer 10"]);
    let before = r.show();
    let said = run(&mut r, 0, &["store 2 only"]);
    assert!(!said.contains("goes on"), "{said}");
    let after = r.track(1, "dimmer").unwrap();
    // Unit 1 is set in cue 3 already. What unit 2 had comes back there.
    assert_eq!(
        after["cues"][2]["set"],
        json!([[0, 32768, null], [1, 65535, null]])
    );
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), before);
    // Also one that is new, and nothing is stored if it is told wrong.
    assert!(r.command("store 2.5 to 1", 0).is_err());
    assert_eq!(r.show(), before);
    let said = run(&mut r, 0, &["store 2.5 to 3"]);
    assert!(
        said.contains("It goes on to cue 3. The programmer"),
        "{said}"
    );
    run(&mut r, 0, &["undo", "clear"]);
    // The list can have it so always, with an exception for one time.
    run(&mut r, 0, &["f 2", "tracking off", "in 1 dimmer 20"]);
    assert_eq!(r.view(0).unwrap()["lists"][0]["cue_only"], true);
    let has = |r: &Runner| r.track(1, "dimmer").unwrap()["cues"][1]["set"].clone();
    assert_eq!(has(&r), json!([[0, 65535, null]]));
    run(&mut r, 0, &["undo", "in 1 dimmer 20 track"]);
    assert_eq!(has(&r), json!([]));
    let again = open(&r.show());
    assert_eq!(again.view(0).unwrap()["lists"][0]["cue_only"], true);
    run(&mut r, 0, &["tracking on 1"]);
    assert!(!r.show().contains("cue_only"));
}

#[test]
fn blocks_stop_what_goes_on() {
    let mut r = four();
    let said = run(&mut r, 0, &["block 2 dimmer for 1"]);
    assert!(said.contains("1 value"), "{said}");
    assert_eq!(sheet(&r)[1], json!(65535));
    let said = run(&mut r, 0, &["in 1 dimmer 20 for 1 2"]);
    assert!(said.contains("to the end"), "unit 2 is not blocked: {said}");
    assert_eq!(sheet(&r)[1], json!(65535));
    run(&mut r, 0, &["undo", "unblock 2"]);
    assert_eq!(sheet(&r)[1], json!("on"));
    // By parts. Cue 5 has colour itself, and dimmers from before.
    assert!(run(&mut r, 0, &["block 5 colour"]).contains("already"));
    assert!(r
        .command("block 5 zoom", 0)
        .unwrap_err()
        .contains("nothing of that"));
    let said = run(&mut r, 0, &["block 5 dimmer"]);
    assert!(said.contains("3 values"), "{said}");
    assert!(run(&mut r, 0, &["unblock 5 dimmer"]).contains("3 values"));
    // As a whole, also for what comes later.
    let before = r.show();
    run(&mut r, 0, &["block 3"]);
    assert_eq!(r.view(0).unwrap()["cues"][2]["block"], true);
    let said = run(&mut r, 0, &["in 1 zoom 20 for 7"]);
    assert!(said.contains("It goes on to cue 2"), "{said}");
    assert!(r.command("block 3 dimmer", 0).is_err());
    run(&mut r, 0, &["undo", "unblock 3"]);
    assert_eq!(r.show(), before);
}

#[test]
fn a_cue_takes_back_what_goes_on_into_it() {
    let mut r = four();
    run(
        &mut r,
        0,
        &[
            "time 1 0",
            "time 2 0",
            "time 3 0",
            "list 2 Other",
            "f 2",
            "dimmer 10",
            "store 1",
            "time 1 0",
            "clear",
            "list 1",
            "g",
        ],
    );
    let two = |r: &mut Runner, t: i64| {
        r.tick(t).unwrap();
        r.view(t).unwrap()["units"][1]["levels"]["dimmer"]
            .as_u64()
            .unwrap()
            / 655
    };
    assert_eq!(two(&mut r, S), 100);
    r.command("g 2", 2 * S).unwrap();
    assert_eq!(two(&mut r, 3 * S), 10);
    // It only goes on into cue 2, so the other list keeps it.
    r.command("g", 4 * S).unwrap();
    assert_eq!(two(&mut r, 5 * S), 10);
    r.command("assert 3 on", 6 * S).unwrap();
    r.command("g", 7 * S).unwrap();
    assert_eq!(two(&mut r, 8 * S), 100);
    assert_eq!(r.view(8 * S).unwrap()["cues"][2]["assert"], true);
    let mut again = open(&r.show());
    assert!(again.show().contains("\"assert\":true"));
    run(&mut again, 0, &["assert 3 off"]);
    assert!(!again.show().contains("assert"));
}

#[test]
fn a_cue_is_changed_by_an_amount() {
    let mut r = four();
    let start = r.show();
    let has = |r: &Runner, cue: usize| set(&r.track(1, "dimmer").unwrap(), cue);
    // From what is set in the cue.
    run(&mut r, 0, &["in 3 dimmer 40 for 1"]);
    let said = run(&mut r, 0, &["in 3 dimmer by -10 for 1"]);
    assert_eq!(
        said,
        "dimmer by -10 on 1 units in cue 3. It goes on to the end of the list"
    );
    assert_eq!(has(&r, 2), json!([[0, 19661, null]]));
    run(&mut r, 0, &["undo", "undo"]);
    assert_eq!(r.show(), start);
    // From what is tracked into it.
    let said = run(&mut r, 0, &["in 2 dimmer by -10 for 1"]);
    assert!(said.ends_with("in cue 2"), "{said}");
    assert_eq!(has(&r, 1), json!([[0, 58982, null]]));
    assert_eq!(has(&r, 0)[0], json!([0, 65535, null]));
    // One step.
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    // It stops at 0 and at full.
    run(&mut r, 0, &["in 3 dimmer by -80% for 1"]);
    assert_eq!(has(&r, 2), json!([[0, 0, null]]));
    run(&mut r, 0, &["undo", "in 3 dimmer by 80 for 1"]);
    assert_eq!(has(&r, 2), json!([[0, 65535, null]]));
    run(&mut r, 0, &["undo"]);
    // Spread over the units, from half, so that neither end stops it.
    run(&mut r, 0, &["in 2 dimmer 50 for 1 thru 3"]);
    run(&mut r, 0, &["in 2 dimmer by -10 thru 10 for 1 thru 3"]);
    assert_eq!(
        has(&r, 1),
        json!([[0, 26215, null], [1, 32768, null], [2, 39322, null]])
    );
    run(&mut r, 0, &["undo", "undo"]);
    assert_eq!(r.show(), start);
    // Without anything there, from the default of the profile.
    run(&mut r, 0, &["in 1 dimmer by 20 for 4"]);
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(sheet["cues"][0]["set"][3], json!([3, 13107, null]));
    run(&mut r, 0, &["undo"]);
    // The default of pan is the middle, not 0.
    run(&mut r, 0, &["in 1 pan by 10 for 1"]);
    let pan = r.track(1, "pan").unwrap();
    assert_eq!(set(&pan, 0), json!([[0, 39322, null]]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    // only, before for as with a value, or at the end.
    for line in [
        "in 1 dimmer by -20 only for 1",
        "in 1 dimmer by -20 for 1 only",
    ] {
        let said = run(&mut r, 0, &[line]);
        assert_eq!(said, "dimmer by -20 on 1 units in cue 1");
        assert_eq!(has(&r, 0)[0], json!([0, 52428, null]), "{line}");
        assert_eq!(has(&r, 1), json!([[0, 65535, null]]), "{line}");
        run(&mut r, 0, &["undo"]);
        assert_eq!(r.show(), start);
    }
    let said = run(&mut r, 0, &["in 1 dimmer by -20 for 2 to 3"]);
    assert!(said.ends_with("It goes on to cue 3"), "{said}");
    assert_eq!(has(&r, 3), json!([[1, 65535, null]]));
    run(&mut r, 0, &["undo"]);
    for wrong in [
        "in 1 dimmer by for 1",
        "in 1 dimmer by x for 1",
        "in 1 dimmer by 101 for 1",
        "in 1 dimmer by -10 only for 1 track",
        "in 1 dimmer.speed by 10 for 1",
    ] {
        assert!(r.command(wrong, 0).is_err(), "{wrong}");
    }
    assert_eq!(r.show(), start);
}

#[test]
fn what_is_released_stays_released_and_presets_are_let_go() {
    let mut r = four();
    run(&mut r, 0, &["in 2 dimmer release for 1"]);
    run(
        &mut r,
        0,
        &["f 9", "cyan 1", "store 2.5", "clear", "f none"],
    );
    let before = r.show();
    // Released there, and also what goes on from there. No step to undo.
    for line in ["in 2 dimmer by 10 for 1", "in 2.5 dimmer by 10 for 1"] {
        let said = run(&mut r, 0, &[line]);
        assert!(said.contains("nothing changes"), "{said}");
        assert_eq!(r.show(), before);
    }
    // The others still change.
    let said = run(&mut r, 0, &["in 2 dimmer by -10 for 1 2"]);
    assert!(said.starts_with("dimmer by -10 on 1 units"), "{said}");
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(set(&sheet, 1), json!([[0, null, null], [1, 58982, null]]));

    run(
        &mut r,
        0,
        &["f 9", "cyan 20", "preset Sea", "store 2", "clear", "f none"],
    );
    let cyan = |r: &Runner| set(&r.track(1, "cyan").unwrap(), 1);
    // What stays the same still comes from the preset.
    run(&mut r, 0, &["in 2 cyan by 0 for 9"]);
    assert_eq!(cyan(&r), json!([[0, 13107, "Sea"]]));
    run(&mut r, 0, &["in 2 cyan by 10 for 9"]);
    assert_eq!(cyan(&r), json!([[0, 19661, null]]));
}
