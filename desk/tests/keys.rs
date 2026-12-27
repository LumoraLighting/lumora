//! What the keys of the keyboard do. Nothing is sent.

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

fn show() -> Runner {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "group Front",
        "cyan 100",
        "preset Warm",
        "store 1",
        "store 2",
        "name 2 Night",
        "clear",
        "list 2 Song",
        "f 1",
        "use 1",
        "store 1",
        "clear",
        "list 1",
    ] {
        say(&mut r, line);
    }
    r
}

/// The command of a key now.
fn line(r: &Runner, key: &str) -> Option<String> {
    let view = r.view(0).unwrap();
    let keys = view["keys"].as_array().unwrap();
    let found = keys.iter().find(|k| k["key"] == key).unwrap();
    found["line"].as_str().map(str::to_string)
}

#[test]
fn keys_go_on_working_with_other_numbers_and_names() {
    let mut r = show();
    let reply = say(&mut r, "key f5 c 2");
    assert_eq!(reply, "F5 is for: Start a cue: cue 2 Night in list 1");
    say(&mut r, "key F6 g song");
    say(&mut r, "key F7 use warm");
    say(&mut r, "key shift+a f Front");
    say(&mut r, "key F8 cyan 20");
    for line in [
        "renumber cue 2 7",
        "renumber list 1 9",
        "renumber list 2 1",
        "renumber preset 1 4",
        "renumber group 1 3",
        "name group 3 Back",
    ] {
        say(&mut r, line);
    }
    let mut r = open(&r.snapshot().dumps()).unwrap();
    for (key, is) in [
        ("F5", "c 7 9"),
        ("F6", "g 1"),
        ("F7", "use 4"),
        ("Shift+A", "f group 3"),
        ("F8", "cyan 20"),
        ("T", "tap"),
    ] {
        assert_eq!(line(&r, key).as_deref(), Some(is));
    }
    for key in ["F5", "F6", "Shift+A", "F7", "F8"] {
        let line = line(&r, key).unwrap();
        say(&mut r, &line);
    }
    assert!(say(&mut r, "uses preset 4").ends_with(". On the key F7"));
    assert!(say(&mut r, "keys").contains("F5: c 7 9 (Start a cue: cue 7 Night in list 9)"));
}

#[test]
fn a_key_for_what_was_deleted_works_again_when_it_is_back() {
    let mut r = show();
    say(&mut r, "key F5 c 2");
    say(&mut r, "delete cue 2");
    assert_eq!(line(&r, "F5"), None);
    assert!(say(&mut r, "keys").contains("F5: what it is for was deleted"));
    let mut r = open(&r.snapshot().dumps()).unwrap();
    say(&mut r, "restore");
    assert_eq!(line(&r, "F5").as_deref(), Some("c 2 1"));
}

#[test]
fn keys_can_be_changed_and_taken_away() {
    let mut r = show();
    let before = r.snapshot().dumps();
    assert!(!before.contains("\"keys\""), "older versions can read it");
    assert_eq!(
        say(&mut r, "key t g"),
        "T is for: Go: start the next cue. It was for: Tap the tempo"
    );
    say(&mut r, "undo");
    assert_eq!(r.snapshot().dumps(), before);
    say(&mut r, "key T off");
    say(&mut r, "key Shift+T off");
    let mut r = open(&r.snapshot().dumps()).unwrap();
    assert_eq!(say(&mut r, "keys"), "no key does anything");
    for (line, why) in [
        ("key F5 fly", "there is no action"),
        ("key F5 key F6 g", "there is no action"),
        ("key F5 off", "does nothing"),
        ("key F5 g 7", "no list 7"),
        ("key F5 c 9", "no cue 9"),
        ("key Escape g", "not a key"),
        ("key Cmd+K g", "is used by"),
        ("key F5", "wrong use"),
    ] {
        assert!(error(&mut r, line).contains(why), "{line}");
    }
    let bad = r#"{"cues":[],"groups":{},"presets":{},"keys":{"f5":[{"text":"g"}]}}"#;
    assert!(open(bad).is_err());
}

#[test]
fn a_new_show_has_the_keys_that_mean_something_there() {
    let mut r = show();
    for line in ["key F5 c 2", "key F6 f front", "key F7 g"] {
        say(&mut r, line);
    }
    let keys = |lamps| r.blank(lamps).keys.0.into_keys().collect::<Vec<_>>();
    assert_eq!(keys(false), ["F7", "Shift+T", "T"]);
    assert_eq!(keys(true), ["F6", "F7", "Shift+T", "T"]);
}

#[test]
fn program_key_switch_is_reserved() {
    assert!(lumora_desk::keys::name("F12").is_err());
    let mut r = show();
    assert!(error(&mut r, "key F12 tap").contains("used"));
}
