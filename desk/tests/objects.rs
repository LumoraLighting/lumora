//! Groups and presets keep their id, whatever they are called. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn open(show: &str) -> Result<Runner, String> {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0)
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn error(r: &mut Runner, line: &str) -> String {
    r.command(line, 0).unwrap_err()
}

/// Cyan of unit 1.
fn cyan(r: &mut Runner) -> u8 {
    r.tick(0).unwrap();
    r.frames()[0][13]
}

#[test]
fn another_name_or_number_breaks_nothing() {
    let mut r = open("[]").unwrap();
    for line in ["f 1", "cyan 100", "preset Warm", "store 1", "clear", "c 1"] {
        say(&mut r, line);
    }
    say(&mut r, "use warm");
    say(&mut r, "name preset 1 Varm  solnedgang");
    say(&mut r, "renumber preset 1 12");
    say(&mut r, "colour preset 12 5");
    assert_eq!(say(&mut r, "presets"), "12 Varm solnedgang: cyan");
    // Another one can have the old name. It is not the same preset.
    say(&mut r, "clear");
    say(&mut r, "cyan 40");
    say(&mut r, "preset Warm");
    say(&mut r, "clear");
    assert_eq!(
        say(&mut r, "presets"),
        "12 Varm solnedgang: cyan\n13 Warm: cyan"
    );
    assert_eq!(cyan(&mut r), 255);
    // The cue follows the one it was made with, also after the show is opened.
    let mut r = open(&r.show()).unwrap();
    for line in ["c 1", "f 1", "cyan 20", "Store Preset 12", "clear"] {
        say(&mut r, line);
    }
    assert_eq!(cyan(&mut r), 51);
    let v = r.view(0).unwrap();
    assert_eq!(v["presets"][0]["name"], "Varm solnedgang");
    assert_eq!(v["presets"][0]["colour"], 5);
    assert_eq!(
        say(&mut r, "use VARM solnedgang"),
        "Varm solnedgang on 1 of 1 units"
    );
    // The number of one that is gone can be used, but its id is not.
    let id = v["presets"][1]["id"].clone();
    for line in ["delete preset 13", "cyan 60", "preset 13 Other"] {
        say(&mut r, line);
    }
    let v = r.view(0).unwrap();
    assert_eq!(v["presets"][1]["number"], 13);
    assert_ne!(v["presets"][1]["id"], id);
    say(&mut r, "undo");
    say(&mut r, "undo");
    say(&mut r, "undo");
    assert_eq!(r.view(0).unwrap()["presets"][1]["id"], id);
}

#[test]
fn names_and_numbers_are_taken_once() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    assert_eq!(say(&mut r, "Store Group 7"), "group Group 7 has 4 units");
    say(&mut r, "group front");
    say(&mut r, "f 1");
    say(&mut r, "group Front-left");
    say(&mut r, "f 2 thru 3");
    say(&mut r, "group 3 Side");
    let all = "3 Side: 2 3\n7 Group 7: 1 2 3 4\n8 front: 1 2 3 4\n9 Front-left: 1";
    assert_eq!(say(&mut r, "groups"), all);
    for bad in [
        "name group 7 FRONT",
        "renumber group 7 8",
        "group 5 side",
        "group 7 side",
    ] {
        assert!(error(&mut r, bad).contains("already"), "{bad}");
    }
    assert_eq!(say(&mut r, "groups"), all);
    // The longest name, and names among units.
    assert_eq!(say(&mut r, "f front-left"), "1 units selected");
    // This is front, and then something that is no group.
    assert!(error(&mut r, "f front left").contains("left is not"));
    assert_eq!(say(&mut r, "f 9 side group 7 12"), "6 units selected");
    // A number that is there gets the selection, and a new name.
    say(&mut r, "f 5");
    say(&mut r, "group 3 Middle");
    assert!(say(&mut r, "groups").starts_with("3 Middle: 5\n"));
}

#[test]
fn older_shows_open_and_stay_as_they_were() {
    let old = r#"{"cues":[{"id":"a","number":"1","block":false,"changes":[
        {"fixture":"iforte-ltx-01","attribute":"cyan","value":65535,"preset":"blue"}]}],
        "groups":{"left":["iforte-ltx-01"],"all_left":["iforte-ltx-02"]},
        "presets":{"blue":{"cyan":65535},"amber":{"yellow":65535}}}"#;
    let mut r = open(old).unwrap();
    assert!(!r.show().contains("objects"));
    assert_eq!(say(&mut r, "presets"), "1 amber: yellow\n2 blue: cyan");
    say(&mut r, "name preset blue Night");
    let mut again = open(&r.show()).unwrap();
    assert_eq!(again.show(), r.show());
    for line in ["c 1", "f 1", "cyan 20", "preset night", "clear"] {
        say(&mut again, line);
    }
    assert_eq!(cyan(&mut again), 51);
}

#[test]
fn a_damaged_register_is_refused() {
    let show = |about: &str| {
        format!(r#"{{"groups":{{"a":[],"b":[]}},"objects":{{"groups":{{"about":{{{about}}}}}}}}}"#)
    };
    let a = r#""a":{"number":4,"name":"A"}"#;
    // One that is not in it gets the next number.
    let mut r = open(&show(a)).unwrap();
    assert_eq!(say(&mut r, "groups"), "4 A: \n5 b: ");
    for bad in [
        r#""c":{"number":4,"name":"A"}"#.to_string(),
        r#""a":{"number":0,"name":"A"}"#.into(),
        r#""a":{"number":4,"name":"4"}"#.into(),
        r#""a":{"number":4,"name":"A","colour":0}"#.into(),
        r#""a":{"number":4,"name":"A","new":1}"#.into(),
        format!(r#"{a},"b":{{"number":4,"name":"B"}}"#),
        format!(r#"{a},"b":{{"number":5,"name":"a"}}"#),
    ] {
        assert!(open(&show(&bad)).is_err(), "{bad}");
    }
}

#[test]
fn cue_lists_keep_their_id_whatever_their_number_is() {
    let mut r = open("[]").unwrap();
    for line in ["f 1", "cyan 100", "list 2 Song", "store 1", "clear"] {
        say(&mut r, line);
    }
    assert!(!r.show().contains("number\":2"));
    say(&mut r, "c 1 2");
    say(&mut r, "renumber list 2 5");
    say(&mut r, "name list 5 Second  song");
    say(&mut r, "colour list 5 3");
    // It plays on, and is found by its new number and name.
    assert_eq!(cyan(&mut r), 255);
    say(&mut r, "level 50 5");
    assert!(error(&mut r, "g 2").contains("no list 2"));
    assert!(say(&mut r, "list second song").contains("Second"));
    let v = r.view(0).unwrap();
    let list = &v["lists"][1];
    assert_eq!(list["id"], 2);
    assert_eq!(list["number"], 5);
    assert_eq!(list["colour"], 3);
    assert_eq!(list["active"], true);
    // Another one with the old number is another list, in order of the numbers.
    say(&mut r, "list 2 New");
    let v = r.view(0).unwrap();
    let ids = |v: &serde_json::Value| {
        let lists = v["lists"].as_array().unwrap().iter();
        lists.map(|l| l["id"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    assert_eq!(ids(&v), [1, 3, 2]);
    assert_eq!(v["lists"][1]["chosen"], true);
    // List 1 can have another number too, but it stays.
    say(&mut r, "renumber list 1 9");
    assert!(error(&mut r, "delete list 9").contains("always there"));
    assert!(error(&mut r, "renumber list 9 2").contains("already"));
    assert!(error(&mut r, "renumber list 9 0").contains("from 1"));
    let again = open(&r.show()).unwrap();
    assert_eq!(again.show(), r.show());
    assert_eq!(ids(&r.view(0).unwrap()), [3, 2, 1]);
    // An id is not given again, also not after the show is opened.
    say(&mut r, "delete list 2");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "list 2 Newer");
    say(&mut r, "list 3 Third");
    assert_eq!(ids(&r.view(0).unwrap()), [4, 5, 2, 1]);
}

#[test]
fn cues_have_a_colour_and_an_id_of_their_own() {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "cyan 100",
        "store 1",
        "store 2",
        "colour cue 2 4",
        "name cue 2 Night train",
        "renumber cue 2 3",
    ] {
        say(&mut r, line);
    }
    let mut r = open(&r.show()).unwrap();
    let cue = r.view(0).unwrap()["cues"][1].clone();
    assert_eq!(cue["id"], "cue-2");
    assert_eq!(cue["number"], "3");
    assert_eq!(cue["name"], "Night train");
    assert_eq!(cue["colour"], 4);
    assert!(error(&mut r, "colour cue 3 0").contains("colours are"));
    assert!(error(&mut r, "colour cue 7 1").contains("no cue 7"));
    // A new cue 3 does not take the place of the one that was deleted.
    say(&mut r, "delete cue 3");
    say(&mut r, "undo");
    assert_eq!(r.view(0).unwrap()["cues"][1]["colour"], 4);
    say(&mut r, "delete cue 3");
    let mut r = open(&r.show()).unwrap();
    for line in ["f 1", "cyan 100", "store 2"] {
        say(&mut r, line);
    }
    let cue = r.view(0).unwrap()["cues"][1].clone();
    assert_eq!(cue["id"], "cue-2x");
    assert_eq!(cue["colour"], serde_json::Value::Null);
    say(&mut r, "colour cue 1 2");
    say(&mut r, "colour cue 1 off");
    assert!(!r.show().contains("colours"));
}

#[test]
fn damaged_lists_are_refused() {
    for bad in [
        r#"{"2":{"number":1}}"#,
        r#"{"2":{"number":0}}"#,
        r#"{"2":{"colour":0}}"#,
        r#"{"2":{"colours":{"a":100}}}"#,
        r#"{"2":{"gone":"a"}}"#,
        r#"{"2":{"note":" a"}}"#,
        r#"{"2":{"tags":["a","A"]}}"#,
        r#"{"2":{"marks":{"a":{"tags":["a,b"]}}}}"#,
        r#"{"2":{"marks":{"a":{"size":1}}}}"#,
    ] {
        assert!(open(&format!(r#"{{"lists":{bad}}}"#)).is_err(), "{bad}");
    }
    assert!(open(r#"{"lists":{"2":{"number":1},"1":{"number":2}}}"#).is_ok());
}

#[test]
fn everything_can_have_a_note_and_tags() {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "cyan 100",
        "store 1",
        "name 1 Doors",
        "group Front",
        "preset Warm",
        "clear",
        "note cue 1 Wait for the\nsinger  to turn",
        "tag cue 1 Ballad, act  one",
        "tag group 1 ballad",
        "tag preset warm BALLAD",
        "tag list 1 Act One",
        "note list 1 First half",
        "colour cue 1 2",
    ] {
        say(&mut r, line);
    }
    // Written in one way in the whole show.
    assert_eq!(
        say(&mut r, "tags"),
        "act one: cue 1 Doors, list 1\nBallad: group 1 Front, preset 1 Warm, cue 1 Doors"
    );
    assert_eq!(say(&mut r, "tags ACT one"), "act one: cue 1 Doors, list 1");
    assert_eq!(say(&mut r, "note cue 1"), "Wait for the\nsinger  to turn");
    let mut r = open(&r.show()).unwrap();
    let v = r.view(0).unwrap();
    assert_eq!(v["cues"][0]["note"], "Wait for the\nsinger  to turn");
    assert_eq!(v["cues"][0]["tags"][0], "Ballad");
    assert_eq!(v["cues"][0]["colour"], 2);
    assert_eq!(v["groups"][0]["tags"][0], "Ballad");
    assert_eq!(v["presets"][0]["note"], "");
    assert_eq!(v["lists"][0]["note"], "First half");
    for (line, why) in [
        ("untag cue 1 act two", "has no tag act two"),
        ("tag cue 1 a,,b", "a tag has"),
        ("tag cue 2 a", "no cue 2"),
        ("note group 7 a", "no group 7"),
        ("tags blue", "nothing has the tag blue"),
        ("tag cue 1", "wrong use of tag"),
    ] {
        assert!(error(&mut r, line).contains(why), "{line}");
    }
    assert!(error(&mut r, &format!("note cue 1 {}", "a".repeat(1001))).contains("at most 1000"));
    // Nothing is left of them, and undo brings the last one back.
    for line in [
        "untag cue 1 ballad, act one",
        "untag group 1 ballad",
        "untag preset 1 ballad",
        "untag list 1 act one",
        "colour cue 1 off",
        "note list 1 off",
        "note cue 1 off",
    ] {
        say(&mut r, line);
    }
    let bare = r.show();
    assert!(!["marks", "tags", "note"].iter().any(|w| bare.contains(w)));
    assert!(say(&mut r, "tags").starts_with("no tags"));
    say(&mut r, "undo");
    assert!(say(&mut r, "note cue 1").starts_with("Wait"));
}

#[test]
fn colours_of_cues_from_before_the_notes_are_kept() {
    let show = r#"{"cues":[{"id":"a","number":"1","block":false,"changes":[]}],
        "lists":{"1":{"colours":{"a":4}}}}"#;
    let mut r = open(show).unwrap();
    assert_eq!(r.view(0).unwrap()["cues"][0]["colour"], 4);
    say(&mut r, "note cue 1 Soft");
    assert!(!r.show().contains("colours"));
}

#[test]
fn the_desk_tells_where_a_preset_is_used() {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "cyan 100",
        "preset Warm",
        "store 1",
        "name 1 Doors",
        "store 2",
        "clear",
        "f 1",
        "cyan 10",
        "preset Cold",
        "clear",
    ] {
        say(&mut r, line);
    }
    let presets = |r: &Runner, i: usize| r.view(0).unwrap()["cues"][i]["presets"].clone();
    assert_eq!(
        say(&mut r, "uses preset warm"),
        "preset 1 Warm is in cue 1 Doors, cue 2"
    );
    assert_eq!(say(&mut r, "uses preset 2"), "no cue uses preset 2 Cold");
    assert_eq!(say(&mut r, "uses cue 1"), "cue 1 has preset 1 Warm");
    assert_eq!(presets(&r, 1), serde_json::json!(["preset-1"]));
    // Another value in its place, and it is not used there any more.
    for line in ["f 1", "cyan 30", "store 2", "clear"] {
        say(&mut r, line);
    }
    assert_eq!(presets(&r, 1), serde_json::json!([]));
    assert_eq!(say(&mut r, "uses cue 2"), "no presets in cue 2");
    say(&mut r, "undo");
    say(&mut r, "undo");
    assert_eq!(presets(&r, 1), serde_json::json!(["preset-1"]));
    // In all lists.
    for line in [
        "clear",
        "list 3 Song",
        "f 1",
        "use cold",
        "store 1",
        "clear",
    ] {
        say(&mut r, line);
    }
    assert_eq!(
        say(&mut r, "uses preset 2"),
        "preset 2 Cold is in cue 1 in list 3 Song"
    );
    assert!(error(&mut r, "uses preset 7").contains("no preset 7"));
    assert!(error(&mut r, "uses list 1").contains("wrong use"));
    say(&mut r, "f 1");
    say(&mut r, "group Front");
    assert!(say(&mut r, "uses group 1").contains("1 Front"));
}

/// The show as it is saved.
fn file(r: &Runner) -> String {
    r.snapshot().dumps()
}

#[test]
fn what_was_deleted_can_be_brought_back() {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "group Front",
        "cyan 100",
        "preset Warm",
        "store 1",
        "clear",
        "f 1",
        "cyan 50",
        "store 2",
        "name 2 Night",
        "tag cue 2 slow",
        "clear",
        "f 2",
        "use warm",
        "store 3",
        "clear",
        "colour group 1 3",
    ] {
        say(&mut r, line);
    }
    let before = file(&r);
    assert_eq!(say(&mut r, "deleted"), "nothing was deleted");
    assert!(error(&mut r, "restore").contains("nothing was deleted"));
    for line in ["delete group front", "delete cue 2", "delete preset 1"] {
        say(&mut r, line);
    }
    assert_eq!(say(&mut r, "uses cue 1"), "no presets in cue 1");
    // Saved, and opened again.
    let mut r = open(&file(&r)).unwrap();
    assert_eq!(
        say(&mut r, "deleted"),
        "3: preset 1 Warm\n2: cue 2 Night\n1: group 1 Front"
    );
    assert_eq!(r.view(0).unwrap()["deleted"][1][1], "cue 2 Night");
    assert_eq!(say(&mut r, "restore"), "preset 1 Warm is back");
    assert_eq!(
        say(&mut r, "uses preset 1"),
        "preset 1 Warm is in cue 1, cue 3"
    );
    assert_eq!(say(&mut r, "restore 1"), "group 1 Front is back");
    assert_eq!(say(&mut r, "restore 2"), "cue 2 Night is back");
    assert_eq!(file(&r), before);
    // One step for undo.
    say(&mut r, "undo");
    assert_eq!(say(&mut r, "deleted"), "2: cue 2 Night");
    assert!(error(&mut r, "restore 1").contains("nothing deleted has number 1"));
}

#[test]
fn a_thing_comes_back_beside_what_took_its_place() {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1 2",
        "group Front",
        "cyan 100",
        "preset Warm",
        "store 1",
        "store 2",
        "clear",
        "delete group 1",
        "delete preset 1",
        "delete cue 2",
        "f 3",
        "group Front",
        "cyan 10",
        "preset Warm",
        "store 2",
        "clear",
    ] {
        say(&mut r, line);
    }
    assert_eq!(say(&mut r, "restore 3"), "cue 2.1 is back");
    assert_eq!(say(&mut r, "restore 2"), "preset 2 Warm 2 is back");
    assert_eq!(say(&mut r, "restore 1"), "group 2 Front 2 is back");
    assert_eq!(
        say(&mut r, "uses preset 2"),
        "preset 2 Warm 2 is in cue 1, cue 2.1"
    );
    // The last 50 are kept.
    for _ in 0..60 {
        for line in ["f 1", "group Many", "delete group many"] {
            say(&mut r, line);
        }
    }
    assert_eq!(say(&mut r, "deleted").lines().count(), 50);
}

#[test]
fn a_list_comes_back_with_its_cues() {
    let mut r = open("[]").unwrap();
    for line in [
        "list 2 Song",
        "f 1",
        "cyan 100",
        "preset Warm",
        "store 1",
        "store 2",
        "clear",
        "delete cue 2",
        "renumber list 1 9",
        "renumber list 2 1",
        "delete list 1",
    ] {
        say(&mut r, line);
    }
    let mut r = open(&file(&r)).unwrap();
    assert!(error(&mut r, "restore 1").contains("Bring that back first"));
    // Presets go on changing while it is away.
    for line in ["f 1", "cyan 0", "preset Warm", "clear", "list 1 New"] {
        say(&mut r, line);
    }
    assert_eq!(say(&mut r, "restore 2"), "list 2 Song is back");
    assert_eq!(say(&mut r, "restore 1"), "cue 2 in list 2 Song is back");
    say(&mut r, "c 2");
    assert_eq!(cyan(&mut r), 0);
    assert_eq!(say(&mut r, "deleted"), "nothing was deleted");
}

#[test]
fn units_that_are_gone_do_not_come_back() {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "group One",
        "f 1 2",
        "group Two",
        "cyan 100",
        "store 1",
        "store 2",
        "clear",
        "delete cue 1",
        "delete cue 2",
        "delete group one",
        "delete group two",
        "unpatch 1",
    ] {
        say(&mut r, line);
    }
    assert!(error(&mut r, "restore 3").contains("not in the patch"));
    assert_eq!(say(&mut r, "restore 4"), "group 2 Two is back");
    say(&mut r, "restore 1");
    let show: serde_json::Value = serde_json::from_str(&file(&r)).unwrap();
    assert_eq!(show["cues"][0]["changes"].as_array().unwrap().len(), 1);
    // The show can be opened with it.
    open(&file(&r)).unwrap();
}
