//! Recording and running macros. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn open(show: &str) -> Result<Runner, String> {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0)
}

fn say(r: &mut Runner, line: &str) -> String {
    say_in(r, None, line)
}

fn say_in(r: &mut Runner, gesture: Option<u64>, line: &str) -> String {
    match r.command_in(gesture, line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn error(r: &mut Runner, line: &str) -> String {
    r.command(line, 0).unwrap_err()
}

fn lines(r: &mut Runner, lines: &[&str]) {
    for line in lines {
        say(r, line);
    }
}

/// The commands recorded until now.
fn recorded(r: &Runner) -> Vec<String> {
    let view = r.view(0).unwrap();
    let all = view["recording"].as_array().unwrap().iter();
    all.map(|s| s[1].as_str().unwrap().to_string()).collect()
}

fn values(r: &Runner) -> u64 {
    r.view(0).unwrap()["programmer"].as_u64().unwrap()
}

fn show() -> Runner {
    let mut r = open("[]").unwrap();
    lines(
        &mut r,
        &[
            "f 1",
            "cyan 100",
            "preset Warm",
            "store 1",
            "store 2",
            "clear",
            "f none",
        ],
    );
    r
}

#[test]
fn what_is_done_can_be_done_again() {
    let mut r = show();
    lines(
        &mut r,
        &[
            "record",
            "f 1 2",
            "use Warm",
            "dimmer 50",
            "help",
            "presets",
            "keys",
            "c 2",
        ],
    );
    assert!(r.command("save x.json", 0).is_ok(), "a file is not a step");
    assert!(
        r.command("cyan much", 0).is_err(),
        "what fails is not a step"
    );
    assert_eq!(recorded(&r), ["f 1 2", "use 1", "dimmer 50", "c 2 1"]);
    assert_eq!(say(&mut r, "macro Start"), "macro 1 Start has 4 steps");
    assert!(r.view(0).unwrap()["recording"].is_null());
    lines(
        &mut r,
        &[
            "r",
            "clear",
            "f none",
            "renumber preset 1 4",
            "renumber cue 2 7",
        ],
    );
    let mut r = open(&r.snapshot().dumps()).unwrap();
    assert_eq!(say(&mut r, "run start"), "macro 1 Start is done, 4 steps");
    assert_eq!((values(&r), r.cue().as_deref()), (4, Some("7")));
    // All of it is one step for Undo.
    say(&mut r, "undo");
    assert_eq!(values(&r), 0);
}

#[test]
fn a_fader_is_one_step() {
    let mut r = show();
    say(&mut r, "record");
    for line in ["f 1", "f 1 2", "f 1 2 3"] {
        say(&mut r, line);
    }
    for n in 1..5 {
        say_in(&mut r, Some(1), &format!("cyan {n}"));
        say_in(&mut r, Some(1), &format!("magenta {n}"));
    }
    for n in 1..5 {
        say_in(&mut r, Some(2), &format!("level {n}0 1"));
    }
    // Each of these is meant, though they come together.
    for line in ["f 1", "cyan 10", "f 2", "cyan 20"] {
        say_in(&mut r, Some(3), line);
    }
    lines(&mut r, &["cyan 5", "cyan 6"]);
    assert_eq!(
        recorded(&r),
        [
            "f 1 2 3",
            "cyan 4",
            "magenta 4",
            "level 40 1",
            "f 1",
            "cyan 10",
            "f 2",
            "cyan 20",
            "cyan 5",
            "cyan 6"
        ]
    );
}

#[test]
fn undo_takes_the_step_back_too() {
    let mut r = show();
    lines(
        &mut r,
        &["record", "f 1", "cyan 10", "g", "cyan 20", "undo"],
    );
    assert_eq!(recorded(&r), ["f 1", "cyan 10", "g"]);
    say(&mut r, "redo");
    assert_eq!(recorded(&r), ["f 1", "cyan 10", "g", "cyan 20"]);
    lines(&mut r, &["undo", "undo", "undo"]);
    assert_eq!(recorded(&r), ["f 1", "g"]);
}

#[test]
fn a_macro_can_be_changed_deleted_and_used() {
    let mut r = show();
    lines(
        &mut r,
        &[
            "record",
            "f 1",
            "macro One",
            "add 1 cyan 20",
            "add 1 c 1",
            "cut 1 1",
        ],
    );
    assert_eq!(
        say(&mut r, "macros"),
        "1 One\n  1. cyan 20 (Set a value: cyan 20)\n  2. c 1 1 (Start a cue: cue 1)"
    );
    lines(
        &mut r,
        &[
            "key F5 run one",
            "colour macro 1 2",
            "name macro 1 First",
            "renumber macro 1 5",
        ],
    );
    assert_eq!(say(&mut r, "uses macro 5"), "On the key F5");
    assert!(say(&mut r, "uses cue 1").ends_with(". In the macro First"));
    say(&mut r, "delete macro 5");
    let mut r = open(&r.snapshot().dumps()).unwrap();
    assert!(error(&mut r, "run 5").contains("no macro 5"));
    assert_eq!(say(&mut r, "restore"), "macro 5 First is back");
    say(&mut r, "delete cue 1");
    let e = error(&mut r, "run 5");
    assert_eq!(
        e,
        "step 2 of macro 5 First: what it is for was deleted. Nothing was done"
    );
    for (line, why) in [
        ("add 5 save", "cannot do"),
        ("add 5 undo", "cannot do"),
        ("add 5 lists", "cannot do"),
        ("add 5 list", "cannot do"),
        ("add 5 fly", "no action"),
        ("cut 5 9", "no step 9"),
        ("macro Two", "nothing is recorded"),
        ("record off", "nothing is recorded"),
    ] {
        assert!(error(&mut r, line).contains(why), "{line}");
    }
    say(&mut r, "record");
    assert!(error(&mut r, "macro Two").contains("nothing was done"));
    assert!(error(&mut r, "record").contains("already"));
}

#[test]
fn a_macro_can_run_another_but_not_itself() {
    let mut r = show();
    lines(
        &mut r,
        &["record", "f 1", "macro One", "record", "run One", "cyan 30"],
    );
    assert_eq!(recorded(&r), ["run 1", "cyan 30"]);
    lines(&mut r, &["macro Two", "clear", "f none", "run Two"]);
    assert_eq!(values(&r), 1);
    say(&mut r, "add 1 run Two");
    assert!(error(&mut r, "run 1").contains("macro 1 One runs itself"));
    // It can go on after that.
    lines(&mut r, &["cut 1 2", "run 2"]);
}

#[test]
fn a_macro_stops_where_something_is_wrong() {
    let mut r = show();
    lines(&mut r, &["record", "f 1", "cyan 30", "f none", "macro One"]);
    say(&mut r, "add 1 cyan 40");
    say(&mut r, "add 1 r");
    let e = error(&mut r, "run 1");
    assert!(
        e.starts_with("macro 1 One stopped at step 4 (cyan 40): "),
        "{e}"
    );
}

#[test]
fn older_shows_and_versions() {
    assert!(!show().snapshot().dumps().contains("macros"));
    let bad = r#"{"cues":[],"groups":{},"presets":{},"macros":{"macro-1":[[]]}}"#;
    assert!(open(bad).is_err());
}
