//! Masters: what they hold back, how they go together, and what is free of them.

use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use serde_json::Value;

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
            Ok(_) => {}
            Err(e) => panic!("{line}: {e}"),
        }
    }
    last
}

fn state(r: &Runner, t: i64) -> Value {
    r.view(t).unwrap()
}

/// What is sent, in percent, from the first of two channels.
fn sent(r: &mut Runner, t: i64, unit: usize, attribute: &str) -> i64 {
    r.tick(t).unwrap();
    let line = run(r, t, &[&format!("why {unit} {attribute}")]);
    let end = line.find('%').unwrap_or_else(|| panic!("{line}"));
    let from = line[..end].rfind(' ').unwrap();
    line[from..end].trim().parse::<f64>().unwrap().round() as i64
}

fn lit() -> (Runner, usize, usize) {
    let mut r = open("[]");
    let lines = [
        "f 1 thru 4",
        "group Hall",
        "f all",
        "dimmer 100",
        "cyan 80",
        "pan 100",
        "store 1",
        "clear",
        "time 1 0",
        "g",
    ];
    run(&mut r, 0, &lines);
    (r, 1, 9)
}

#[test]
fn a_master_holds_back_its_part_of_its_units() {
    let (mut r, hall, stage) = lit();
    let text = run(
        &mut r,
        S,
        &[
            "submaster House",
            "scope 1 add group Hall",
            "master House 50",
        ],
    );
    assert_eq!(text, "master House at 50%");
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 50);
    assert_eq!(sent(&mut r, S, hall, "cyan"), 80);
    assert_eq!(sent(&mut r, S, stage, "dimmer"), 100);
    let why = run(&mut r, S, &["why 1 dimmer"]);
    assert!(why.contains("master House is at 50%"), "{why}");
    let why = run(&mut r, S, &["why 9 dimmer"]);
    assert!(!why.contains("House"), "{why}");
    // What is set by hand is held back too.
    run(&mut r, S, &["f 1", "dimmer 60"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 30);
    run(&mut r, S, &["clear"]);
    // The group changes, and so does what the master is over.
    run(&mut r, S, &["f 9", "group Hall"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 100);
    assert_eq!(sent(&mut r, S, stage, "dimmer"), 50);
    run(&mut r, S, &["scope 1 all"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 50);
    // Colours go to their default.
    run(&mut r, S, &["holds 1 colour", "master 1 50"]);
    assert_eq!(sent(&mut r, S, hall, "cyan"), 40);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 100);
    run(&mut r, S, &["master 1 0"]);
    assert_eq!(sent(&mut r, S, hall, "cyan"), 0);
    run(&mut r, S, &["delete master 1"]);
    assert_eq!(sent(&mut r, S, hall, "cyan"), 80);
}

#[test]
fn masters_are_under_each_other_and_multiply() {
    let (mut r, hall, _) = lit();
    let lines = [
        "submaster Top",
        "submaster House",
        "holds Top position",
        "under House Top",
        "master Top 50",
        "master House 50",
    ];
    run(&mut r, S, &lines);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 25);
    let why = run(&mut r, S, &["why 1 dimmer"]);
    assert!(why.contains("master Top is at 50%"), "{why}");
    assert!(why.contains("master House is at 50%"), "{why}");
    for wrong in ["under Top House", "under Top Top", "under House 7"] {
        assert!(r.command(wrong, S).is_err(), "{wrong}");
    }
    run(&mut r, S, &["master 100", "master 50"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 13);
    // One for pace cannot be over one for light.
    let text = run(&mut r, S, &["master 100", "holds Top speed"]);
    assert!(text.contains("no other master"), "{text}");
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 50);
    assert!(r.command("under House Top", S).is_err());
    run(&mut r, S, &["undo"]);
    assert_eq!(state(&r, S)["masters"][1]["under"], 1);
}

#[test]
fn units_can_be_free_of_the_grand_master_and_blackout() {
    let (mut r, hall, stage) = lit();
    let lines = ["exempt grand add group Hall", "master 20"];
    run(&mut r, S, &lines);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 100);
    assert_eq!(sent(&mut r, S, stage, "dimmer"), 20);
    let why = run(&mut r, S, &["why 1 dimmer"]);
    assert!(!why.contains("the master is at"), "{why}");
    run(&mut r, S, &["blackout on"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 0);
    run(&mut r, S, &["exempt blackout add unit 1 thru 2"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 100);
    let other = 3;
    assert_eq!(sent(&mut r, S, other, "dimmer"), 0);
    // A master of its own is still over them.
    run(
        &mut r,
        S,
        &["submaster House", "scope 1 add group Hall", "master 1 40"],
    );
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 40);
    run(&mut r, S, &["exempt grand none", "blackout off"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 8);
    assert!(r.command("exempt grand add list 1", S).is_err());
    assert!(r.command("exempt grand remove unit 9", S).is_err());
}

#[test]
fn a_master_is_over_cue_lists_by_name_or_tag() {
    let (mut r, hall, _) = lit();
    let lines = [
        "list 2 Song",
        "f 1",
        "cyan 40",
        "dimmer 100",
        "store 1",
        "clear",
        "time 1 0",
        "g 2",
        "submaster Songs",
        "holds 1 lists",
        "scope 1 add tag song",
        "master 1 50",
    ];
    run(&mut r, S, &lines);
    assert_eq!(sent(&mut r, 2 * S, hall, "dimmer"), 100);
    run(&mut r, 2 * S, &["tag list 2 Song"]);
    // As the level of the list itself.
    assert_eq!(sent(&mut r, 9 * S, hall, "dimmer"), 50);
    let why = run(&mut r, 9 * S, &["why 1 dimmer"]);
    assert!(why.contains("master Songs is at 50%"), "{why}");
    run(&mut r, 9 * S, &["level 50 2"]);
    assert_eq!(sent(&mut r, 9 * S, hall, "dimmer"), 25);
    run(
        &mut r,
        9 * S,
        &["scope 1 remove tag song", "scope 1 add list 1"],
    );
    assert_eq!(sent(&mut r, 9 * S, hall, "dimmer"), 50);
    assert!(r.command("scope 1 add unit 1", S).is_err());
    let text = run(&mut r, 9 * S, &["holds 1 dimmer"]);
    assert!(text.contains("over all now"), "{text}");
}

#[test]
fn effects_get_smaller_and_slower() {
    let mut r = open("[]");
    let lines = [
        "f 1",
        "dimmer 0",
        "wave dimmer 100",
        "speed 60",
        "spread 0",
        "submaster Size",
        "holds 1 effects dimmer",
        "submaster Speed",
        "holds 2 speed",
    ];
    run(&mut r, 0, &lines);
    let unit = 1;
    let most = |r: &mut Runner, from: i64, to: i64| {
        let steps = (from..to).step_by(20_000);
        steps.map(|t| sent(r, t, unit, "dimmer")).max().unwrap()
    };
    assert!(most(&mut r, 0, S) > 97);
    run(&mut r, S, &["master Size 30"]);
    assert_eq!(most(&mut r, S, 2 * S), 30);
    run(&mut r, 2 * S, &["master Size 100", "master Speed 0"]);
    // It stands still where it is, and goes on from there.
    let at = sent(&mut r, 2 * S, unit, "dimmer");
    assert_eq!(sent(&mut r, 5 * S + S / 3, unit, "dimmer"), at);
    run(&mut r, 5 * S + S / 3, &["master Speed 100"]);
    assert_eq!(sent(&mut r, 5 * S + S / 3, unit, "dimmer"), at);
    let half = sent(&mut r, 5 * S + S / 3 + S / 2, unit, "dimmer");
    assert_eq!(half, 100 - at);
    run(&mut r, 6 * S, &["master Speed 400"]);
    assert_eq!(state(&r, 6 * S)["masters"][1]["level"], 400.0);
    for wrong in ["master Speed 401", "master Size 101", "master Nobody 10"] {
        assert!(r.command(wrong, 6 * S).is_err(), "{wrong}");
    }
}

#[test]
fn a_rate_makes_cues_faster_from_the_next_one() {
    let mut r = open("[]");
    let lines = [
        "f 1",
        "dimmer 100",
        "store 1",
        "dimmer 0",
        "store 2",
        "clear",
        "time 1 4",
        "time 2 4",
        "follow 1 4",
        "submaster Rate",
        "holds 1 rate",
        "master 1 200",
        "g",
    ];
    run(&mut r, 0, &lines);
    let unit = 1;
    assert_eq!(sent(&mut r, S, unit, "dimmer"), 50);
    // What runs goes on as it began.
    run(&mut r, S, &["master 1 50"]);
    assert_eq!(sent(&mut r, 2 * S, unit, "dimmer"), 100);
    assert_eq!(state(&r, 2 * S)["lists"][0]["cue"], "2");
    assert_eq!(sent(&mut r, 6 * S, unit, "dimmer"), 50);
    assert_eq!(sent(&mut r, 10 * S, unit, "dimmer"), 0);
    assert!(r.command("master 1 5", 10 * S).is_err());
}

#[test]
fn they_are_in_the_show_and_come_back() {
    let (mut r, hall, _) = lit();
    let lines = [
        "submaster 3 House",
        "scope 3 add group Hall",
        "scope 3 add unit 9",
        "submaster Haze",
        "holds Haze zoom colour",
        "under Haze House",
        "exempt blackout add tag exit",
        "colour master 3 2",
        "master 3 50",
    ];
    run(&mut r, S, &lines);
    let text = run(&mut r, S, &["masters"]);
    assert_eq!(
        text,
        "3 House: dimmer, for 1 unit, group Hall\n4 Haze: colour, zoom, under House\nblackout leaves tag exit alone"
    );
    let again = open(&r.show());
    let (was, is) = (state(&r, S), state(&again, 0));
    // The level is not of the show.
    assert_eq!(is["masters"][0]["level"], 100.0);
    assert_eq!(was["masters"][0]["over"], is["masters"][0]["over"]);
    assert_eq!(was["masters"][1], is["masters"][1]);
    assert_eq!(was["exempt"], is["exempt"]);
    run(&mut r, S, &["delete master House"]);
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 100);
    run(&mut r, S, &["restore"]);
    assert_eq!(state(&r, S)["masters"][0]["name"], "House");
    run(
        &mut r,
        S,
        &["undo", "undo", "master 3 50", "delete group Hall"],
    );
    assert_eq!(sent(&mut r, S, hall, "dimmer"), 100);
    // One without masters is as it always was.
    assert!(!open("[]").show().contains("master"));
    for bad in [
        r#"{"masters":{"master-1":{"does":"nothing"}}}"#,
        r#"{"masters":{"master-1":{"does":"values","more":1}}}"#,
        r#"{"exempt":{"grand":[{"cue":"1"}]}}"#,
    ] {
        assert!(Show::loads(bad).is_err(), "{bad}");
    }
}
