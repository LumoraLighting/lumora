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
    for line in ["c 1", "f 1", "cyan 20", "preset 12", "clear"] {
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
    assert_eq!(say(&mut r, "group 7"), "group Group 7 has 4 units");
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
