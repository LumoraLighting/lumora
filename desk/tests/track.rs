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
fn offsets_and_effects_are_there_too() {
    let mut r = four();
    let before = r.track(1, "dimmer").unwrap();
    assert_eq!(before["also"], json!([]));
    assert_eq!(before["only_shown"], false);
    run(
        &mut r,
        0,
        &[
            "f 1",
            "offset dimmer -20",
            "store 6",
            "clear",
            "f 2",
            "wave dimmer 50",
            "store 7",
            "clear",
            "f none",
        ],
    );
    // A plain attribute has what it had, and nothing in the two new cues.
    let plain = r.track(1, "dimmer").unwrap();
    assert_eq!(plain["units"], before["units"]);
    assert_eq!(plain["only_shown"], false);
    for i in 0..4 {
        assert_eq!(plain["cues"][i], before["cues"][i], "{i}");
    }
    assert_eq!(set(&plain, 4), json!([]));
    assert_eq!(set(&plain, 5), json!([]));
    let also = plain["also"].as_array().unwrap();
    for name in [
        "dimmer.offset",
        "dimmer.amount",
        "dimmer.to",
        "dimmer.speed",
    ] {
        assert!(also.contains(&json!(name)), "{name}");
    }
    let offset = r.track(1, "dimmer.offset").unwrap();
    assert_eq!(offset["only_shown"], true);
    assert_eq!(offset["units"][0]["number"], "1");
    assert_eq!(set(&offset, 4), json!([[0, 26215, null]]));
    assert_eq!(set(&offset, 5), json!([]));
    let amount = r.track(1, "dimmer.amount").unwrap();
    assert_eq!(amount["only_shown"], true);
    assert_eq!(amount["units"][0]["number"], "2");
    assert_eq!(set(&amount, 4), json!([]));
    assert_eq!(set(&amount, 5), json!([[0, 65535, null]]));
    for line in ["in 6 dimmer.offset 5 for 1", "in 7 dimmer.amount off for 2"] {
        assert!(r.command(line, 0).is_err(), "{line}");
    }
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

/// Five cues: units 1 to 3 at 50 from cue 1, and unit 1 at 80 from cue 3.
fn five() -> Runner {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "f 1 thru 3",
            "dimmer 50",
            "store 1",
            "clear",
            "f 9",
            "cyan 10",
            "store 2",
            "clear",
            "f 1",
            "dimmer 80",
            "store 3",
            "clear",
            "f 9",
            "cyan 20",
            "store 4",
            "clear",
            "f 9",
            "cyan 30",
            "store 5",
            "clear",
            "f none",
        ],
    );
    r
}

/// 20, 50 and 80 percent, and 50 and 80 with 10 taken off.
const P20: u16 = 13107;
const P40: u16 = 26215;
const P50: u16 = 32768;
const P70: u16 = 45875;
const P80: u16 = 52428;

/// What unit 1 has in the five cues, `"on"` where it only goes on.
fn row(cues: [Option<u16>; 5]) -> Vec<Value> {
    cues.iter()
        .map(|c| c.map_or(json!("on"), |v| json!(v)))
        .collect()
}

#[test]
fn several_cues_get_a_value() {
    let mut r = five();
    let start = r.show();
    assert_eq!(sheet(&r), row([Some(P50), None, Some(P80), None, None]));
    let said = run(&mut r, 0, &["in 2 thru 4 dimmer 20 only for 1"]);
    assert_eq!(said, "dimmer 20 on 1 units in cues 2 to 4");
    // Cue 5 is as before.
    assert_eq!(
        sheet(&r),
        row([Some(P50), Some(P20), None, None, Some(P80)])
    );
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    // Without only it goes on.
    let said = run(&mut r, 0, &["in 2 thru 4 dimmer 20 for 1"]);
    assert!(
        said.ends_with("It goes on to the end of the list"),
        "{said}"
    );
    assert_eq!(sheet(&r), row([Some(P50), Some(P20), None, None, None]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    // A list that is cue only, and track for one time.
    run(&mut r, 0, &["tracking off"]);
    let only = r.show();
    run(&mut r, 0, &["in 2 thru 4 dimmer 20 for 1"]);
    assert_eq!(
        sheet(&r),
        row([Some(P50), Some(P20), None, None, Some(P80)])
    );
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), only);
    run(&mut r, 0, &["in 2 thru 4 dimmer 20 track for 1"]);
    assert_eq!(sheet(&r), row([Some(P50), Some(P20), None, None, None]));
}

#[test]
fn several_cues_are_changed_by_an_amount() {
    let mut r = five();
    let start = r.show();
    let said = run(&mut r, 0, &["in 2 thru 4 dimmer by -10 for 1"]);
    assert_eq!(
        said,
        "dimmer by -10 on 1 units in cues 2 to 4. It goes on to the end of the list"
    );
    // Cue 4 tracks, and needs no value of its own.
    assert_eq!(
        sheet(&r),
        row([Some(P50), Some(P40), Some(P70), None, None])
    );
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    for line in [
        "in 2 thru 4 dimmer by -10 only for 1",
        "in 2 thru 4 dimmer by -10 for 1 only",
    ] {
        run(&mut r, 0, &[line]);
        assert_eq!(
            sheet(&r),
            row([Some(P50), Some(P40), Some(P70), None, Some(P80)]),
            "{line}"
        );
        run(&mut r, 0, &["undo"]);
        assert_eq!(r.show(), start);
    }
    // Spread over the units, the same in each cue.
    run(
        &mut r,
        0,
        &["in 2 thru 4 dimmer by -10 thru 10 for 1 thru 3"],
    );
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(set(&sheet, 1), json!([[0, P40, null], [2, 39322, null]]));
    assert_eq!(set(&sheet, 2), json!([[0, P70, null]]));
    assert_eq!(set(&sheet, 3), json!([]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    // Where there is nothing, from the default, and it is not added twice.
    run(&mut r, 0, &["in 2 thru 4 dimmer by 20 for 4"]);
    let sheet = r.track(1, "dimmer").unwrap();
    assert_eq!(sheet["units"][3]["number"], "4");
    assert_eq!(set(&sheet, 0).as_array().unwrap().len(), 3);
    assert_eq!(set(&sheet, 1), json!([[3, P20, null]]));
    assert_eq!(set(&sheet, 2), json!([[0, P80, null]]));
    assert_eq!(set(&sheet, 3), json!([]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
}

#[test]
fn several_cues_let_values_be() {
    let mut r = five();
    let start = r.show();
    let said = run(&mut r, 0, &["in 2 thru 4 dimmer off for 1"]);
    assert_eq!(
        said,
        "cues 2 to 4 leave dimmer as before on 1 units. It goes on to the end of the list"
    );
    assert_eq!(sheet(&r), row([Some(P50), None, None, None, None]));
    let said = run(&mut r, 0, &["in 2 thru 4 dimmer off for 1"]);
    assert!(said.contains("already"), "{said}");
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    run(&mut r, 0, &["in 2 thru 4 dimmer off only for 1"]);
    assert_eq!(sheet(&r), row([Some(P50), None, None, None, Some(P80)]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
}

#[test]
fn a_release_over_several_cues() {
    let mut r = five();
    let start = r.show();
    run(&mut r, 0, &["in 2 thru 4 dimmer release only for 1"]);
    let has = |r: &Runner, cue: usize| set(&r.track(1, "dimmer").unwrap(), cue);
    assert_eq!(has(&r, 1), json!([[0, null, null]]));
    assert_eq!(has(&r, 2), json!([]));
    assert_eq!(has(&r, 3), json!([]));
    assert_eq!(has(&r, 4), json!([[0, P80, null]]));
    // What is released stays released, and nothing is added to it.
    let released = r.show();
    let said = run(&mut r, 0, &["in 2 thru 4 dimmer by 10 for 1"]);
    assert!(said.contains("nothing changes"), "{said}");
    assert_eq!(r.show(), released);
    run(&mut r, 0, &["in 1 thru 4 dimmer by 10 only for 1"]);
    assert_eq!(has(&r, 1), json!([[0, null, null]]));
    assert_eq!(has(&r, 3), json!([]));
    run(&mut r, 0, &["undo", "undo"]);
    assert_eq!(r.show(), start);
}

#[test]
fn a_block_among_several_cues_sets_its_own() {
    let mut r = five();
    run(&mut r, 0, &["block 3"]);
    let start = r.show();
    let has = |r: &Runner, cue: usize| set(&r.track(1, "dimmer").unwrap(), cue);
    run(&mut r, 0, &["in 2 thru 4 dimmer 20 for 1"]);
    assert_eq!(has(&r, 1)[0], json!([0, P20, null]));
    assert_eq!(has(&r, 2)[0], json!([0, P20, null]));
    assert_eq!(has(&r, 3), json!([]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    run(&mut r, 0, &["in 2 thru 4 dimmer by -10 for 1"]);
    assert_eq!(has(&r, 1)[0], json!([0, P40, null]));
    assert_eq!(has(&r, 2)[0], json!([0, P70, null]));
    assert_eq!(has(&r, 3), json!([]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
    // The cue after the range is a block, so nothing goes on into it.
    let said = run(&mut r, 0, &["in 1 thru 2 dimmer 20 for 2"]);
    assert_eq!(said, "dimmer 20 on 1 units in cues 1 to 2");
    assert_eq!(has(&r, 2)[1], json!([1, P50, null]));
}

#[test]
fn presets_stay_linked_where_nothing_changes() {
    let mut r = five();
    run(
        &mut r,
        0,
        &["f 9", "cyan 20", "preset Sea", "store 2", "clear", "f none"],
    );
    let start = r.show();
    let cyan = |r: &Runner, cue: usize| set(&r.track(1, "cyan").unwrap(), cue);
    assert_eq!(cyan(&r, 1), json!([[0, P20, "Sea"]]));
    run(&mut r, 0, &["in 2 thru 3 cyan by 0 for 9"]);
    assert_eq!(r.show(), start);
    // The cue after the range gets its link back, and those in it lose theirs.
    run(&mut r, 0, &["in 1 thru 2 cyan 5 only for 9"]);
    assert_eq!(cyan(&r, 1), json!([]));
    assert_eq!(cyan(&r, 2), json!([[0, P20, "Sea"]]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.show(), start);
}

#[test]
fn a_wrong_range_changes_nothing() {
    let mut r = five();
    let start = r.show();
    for (line, why) in [
        ("in 4 thru 2 dimmer 20 for 1", "cue 2 is before cue 4"),
        ("in 2 thru 9 dimmer 20 for 1", "no cue 9"),
        ("in 9 thru 4 dimmer off for 1", "no cue 9"),
        ("in 4 thru 2 dimmer by -10 for 1", "cue 2 is before cue 4"),
        ("in 2 thru 9 dimmer by -10 for 1", "no cue 9"),
        ("in 2 thru 4 dimmer 20 to 5 for 1", "to CUE is for one cue"),
        (
            "in 2 thru 4 dimmer by -10 for 1 to 5",
            "to CUE is for one cue",
        ),
        ("in 2 thru 4 dimmer for 1", "which value"),
        ("in 2 thru 4 dimmer", "wrong use"),
    ] {
        let e = r.command(line, 0).unwrap_err();
        assert!(e.contains(why), "{line}: {e}");
        assert_eq!(r.show(), start, "{line}");
    }
}

#[test]
fn sheets_preserve_exact_sources_and_group_intent() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "clear",
            "Fixture 1",
            "cyan 25",
            "Store Palette Color 12",
            "clear",
            "Fixture 1",
            "Color 12",
            "Store Preset 200.1",
            "Store Cue 1",
            "clear",
            "Group 201 Reference At 80",
            "Store Cue 2",
            "clear",
            "Fixture 2",
            "At 25",
            "Store Cue 3",
            "clear",
            "Fixture None",
        ],
    );
    let sheet = r.track(1, "cyan").unwrap();
    let source = &sheet["cues"][0]["sources"][0][1];
    assert_eq!(source["kind"], "preset", "sheet={sheet} show={}", r.show());
    assert_eq!(source["number"], "200.1");
    assert_eq!(source["linked"]["kind"], "palette");
    assert_eq!(source["linked"]["number"], "12");
    let dimmer = r.track(1, "dimmer").unwrap();
    assert_eq!(dimmer["cues"][1]["sources"][0][1]["kind"], "group");
    assert_eq!(dimmer["cues"][2]["sources"], json!([]));
    let before = r.show();
    let group = r.group_sheet(1).unwrap();
    assert_eq!(group["rows"][0]["group"], 201);
    assert_eq!(group["rows"][0]["cue"], "2");
    assert_eq!(group["rows"][0]["members"], json!(["1", "2", "3"]));
    run(&mut r, 0, &["Fixture 3 Thru 5", "Store Group 201"]);
    let group = r.group_sheet(1).unwrap();
    assert_eq!(group["rows"][0]["members"], json!(["3", "4", "5"]));
    assert_ne!(before, r.show());
}

#[test]
fn fixture_sheet_shows_output_and_current_programmer_without_writing() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &["Fixture 1 Thru 3", "At 80", "clear", "Fixture 2", "At 25"],
    );
    r.tick(0).unwrap();
    let saved = r.show();
    let sheet = r.fixture_sheet(true, true, 0).unwrap();
    assert_eq!(sheet["rows"].as_array().unwrap().len(), 1);
    let row = &sheet["rows"][0];
    assert_eq!(row["number"], "2");
    assert_eq!(row["values"]["dimmer"]["programmer"], 16384);
    assert_eq!(row["values"]["dimmer"]["value"], 16384);
    assert!(row["values"]["dimmer"]["sources"].is_array());
    assert_eq!(r.show(), saved);
    let all = r.fixture_sheet(false, false, 0).unwrap();
    assert_eq!(all["rows"].as_array().unwrap().len(), 24);
    assert_eq!(all["total"], 24);
    assert_eq!(
        r.fixture_sheet_page(false, false, 1, 0).unwrap()["rows"],
        json!([])
    );
    let bar = Profile::loads(include_str!("../../profiles/generic-bar-12-rgb.json")).unwrap();
    r.add_type("bar-12-rgb", bar).unwrap();
    run(
        &mut r,
        0,
        &["patch 31 bar-12-rgb 9.1", "Fixture 31.1 31.10"],
    );
    let cells = r.fixture_sheet(true, false, 0).unwrap();
    let numbers: Vec<_> = cells["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["number"].as_str().unwrap())
        .collect();
    assert_eq!(numbers, ["31.1", "31.10"]);
}

#[test]
fn matrix_group_history_restores_and_fixed_override_stays_separate() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Group 201 Reference At 30",
            "Store Cue 1",
            "clear",
            "Fixture 8 At 25",
            "Store Cue 2",
            "clear",
            "Fixture 9",
            "cyan 40",
            "Store Cue 3",
            "clear",
            "Group 201 Reference At 80",
            "store 2 only",
            "clear",
            "Fixture 2 At 25",
            "Store Cue 3",
            "clear",
            "Fixture None",
        ],
    );
    let before = r.show();
    let sheet = r.track_matrix(1, "list", "family-all", "both", 0).unwrap();
    let units = sheet["units"].as_array().unwrap();
    let group = units
        .iter()
        .position(|u| u["kind"] == "group" && u["number"] == "201" && u["attribute"] == "dimmer")
        .unwrap();
    assert_eq!(units[group]["editable"], false);
    let at = |cue: usize, col: usize| {
        sheet["cues"][cue]["set"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e[0] == col)
            .map(|e| e[1].clone())
    };
    assert_eq!(at(0, group), Some(json!({"constant":19661})));
    assert_eq!(at(1, group), Some(json!({"constant":52428})));
    assert_eq!(at(2, group), Some(json!({"constant":19661})));
    let fixed = units
        .iter()
        .position(|u| u["kind"] == "fixture" && u["number"] == "2" && u["attribute"] == "dimmer")
        .unwrap();
    assert_eq!(at(2, fixed), Some(json!(16384)));
    let detail = r.group_sheet(1).unwrap();
    let boundary = detail["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["cue"] == "3" && row["shield"] == true)
        .unwrap();
    assert_eq!(boundary["intent"], json!({"constant":19661}));
    assert!(boundary["fixed"].as_array().unwrap().contains(&json!("2")));
    assert!(units
        .iter()
        .any(|u| u["attribute"] == "cyan" && u["number"] == "9"));
    assert_eq!(r.show(), before);
    run(
        &mut r,
        0,
        &["Fixture 4 Thru 6", "Store Group 201", "Fixture None"],
    );
    let remap = r.track_matrix(1, "list", "dimmer", "both", 0).unwrap();
    let columns = remap["units"].as_array().unwrap();
    assert!(columns
        .iter()
        .any(|u| u["kind"] == "group" && u["id"] == units[group]["id"]));
    assert!(columns.iter().any(|u| u["number"] == "4"));
    assert!(columns.iter().any(|u| u["number"] == "2"));
    assert!(!columns.iter().any(|u| u["number"] == "1"));
}

#[test]
fn matrix_pages_selection_and_family_are_explicit() {
    let mut r = four();
    run(&mut r, 0, &["Fixture 1 3"]);
    let selected = r
        .track_matrix(1, "selected", "family-colour", "fixtures", 0)
        .unwrap();
    assert!(selected["units"]
        .as_array()
        .unwrap()
        .iter()
        .all(|u| u["number"] == "1" || u["number"] == "3"));
    assert!(selected["units"]
        .as_array()
        .unwrap()
        .iter()
        .all(|u| lumora_engine::cues::group_of(u["attribute"].as_str().unwrap()) == "colour"));
    let all = r
        .track_matrix(1, "all", "family-all", "fixtures", 0)
        .unwrap();
    let two = r
        .track_matrix(1, "all", "family-all", "fixtures", 1)
        .unwrap();
    assert_eq!(all["units"].as_array().unwrap().len(), 200);
    assert!(all["more"].as_u64().unwrap() > 0);
    let ids = |v: &Value| {
        v["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| format!("{} {}", u["id"], u["attribute"]))
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert!(ids(&all).is_disjoint(&ids(&two)));
    assert_eq!(
        all["cues"].as_array().unwrap().len(),
        two["cues"].as_array().unwrap().len()
    );
    assert!(r.track_matrix(1, "bogus", "dimmer", "fixtures", 0).is_err());
    run(&mut r, 0, &["Fixture None"]);
    assert_eq!(
        r.track_matrix(1, "selected", "dimmer", "fixtures", 0)
            .unwrap()["total"],
        0
    );
}

#[test]
fn matrix_reads_and_edits_real_500_cue_show_without_touching_other_fixtures() {
    let cues: Vec<_> = (1..=500).map(|cue| {
        let changes: Vec<_> = match cue {
            1 => (1..=24).flat_map(|n| ["cyan","pan"].map(move |a|
                json!({"fixture":format!("iforte-ltx-{n:02}"),"attribute":a,"value":26214}))).collect(),
            250 => ["cyan","pan"].map(|a|json!({"fixture":"iforte-ltx-20","attribute":a,"value":52428})).to_vec(),
            300 => vec![json!({"fixture":"iforte-ltx-01","attribute":"cyan","value":26214})],
            500 => vec![json!({"fixture":"iforte-ltx-20","attribute":"cyan","value":null})],
            _ => Vec::new(),
        };
        json!({"id":format!("cue-{cue}"),"number":cue.to_string(),"block":false,"changes":changes})
    }).collect();
    let mut r = open(&json!(cues).to_string());
    let before = r.show();
    let matrix = r
        .track_matrix(1, "list", "family-all", "fixtures", 0)
        .unwrap();
    assert_eq!(matrix["cues"].as_array().unwrap().len(), 500);
    assert_eq!(matrix["units"].as_array().unwrap().len(), 48);
    assert_eq!(matrix["cues"][249]["set"].as_array().unwrap().len(), 2);
    assert_eq!(matrix["cues"][299]["set"].as_array().unwrap().len(), 1);
    assert_eq!(matrix["cues"][499]["set"][0][1], Value::Null);
    assert_eq!(r.show(), before);
    // Exactly the explicit members of a nonconsecutive compact selection.
    run(&mut r, 0, &["in 250 cyan 30 only for 1 3"]);
    let after = r.track_matrix(1, "list", "cyan", "fixtures", 0).unwrap();
    let values = |cue: usize| {
        after["cues"][cue]["set"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    after["units"][e[0].as_u64().unwrap() as usize]["number"]
                        .as_str()
                        .unwrap(),
                    e[1].clone(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(values(249).get("1"), Some(&json!(19661)));
    assert_eq!(values(249).get("3"), Some(&json!(19661)));
    assert_eq!(values(249).get("20"), Some(&json!(52428)));
    assert!(!values(249).contains_key("2"));
    assert_eq!(values(250).get("1"), Some(&json!(26214)));
    assert_eq!(values(250).get("3"), Some(&json!(26214)));
}

/// A lamp with two cells that have dimmers of their own, besides that of the
/// lamp.
#[test]
fn matrix_shows_cell_dimmers_that_differ_from_the_lamps() {
    let profile = r#"{"manufacturer": "Made up", "model": "Bar", "mode": "1", "channels": 3,
        "attributes": [
            {"name": "dimmer", "coarse": 1, "fine": null, "default": 0},
            {"name": "dimmer.1", "coarse": 2, "fine": null, "default": 0},
            {"name": "dimmer.2", "coarse": 3, "fine": null, "default": 0}]}"#;
    let patch = r#"[{"fixture": "bar", "universe": 1, "address": 1, "channels": 3}]"#;
    let mut r = Runner::load(patch, r#"{"bar": 1}"#, profile, "[]", 0).unwrap();
    let shown = |r: &Runner, scope: &str| -> Vec<String> {
        let sheet = r.track_matrix(1, scope, "dimmer", "fixtures", 0).unwrap();
        let units = sheet["units"].as_array().unwrap().iter();
        units
            .map(|u| u["number"].as_str().unwrap().to_owned())
            .collect()
    };
    run(&mut r, 0, &["f 1", "dimmer 50", "store 1"]);
    for scope in ["all", "selected", "list"] {
        assert_eq!(shown(&r, scope), ["1"], "{scope}");
    }
    // In the programmer, another level than that of the lamp.
    run(&mut r, 0, &["f 1.2", "dimmer 20"]);
    assert_eq!(shown(&r, "all"), ["1", "1.2"]);
    assert_eq!(shown(&r, "list"), ["1", "1.2"]);
    // The same level as that of the lamp says nothing more.
    run(&mut r, 0, &["f 1.2", "dimmer 50"]);
    assert_eq!(shown(&r, "all"), ["1"]);
    // What a cue sets has its column also without the programmer.
    run(
        &mut r,
        0,
        &["f 1.1", "dimmer 70", "store 2", "clear", "f 1"],
    );
    for scope in ["all", "selected", "list"] {
        assert!(shown(&r, scope).contains(&"1.1".to_string()), "{scope}");
    }
}
