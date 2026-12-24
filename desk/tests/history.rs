//! Undo after a restart, and who did what. Nothing is sent.

use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use serde_json::Value;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn open(show: &str) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap();
    r.set_who("Kim");
    r.set_from("page");
    r
}

/// The show without the programmers, which undo leaves as they are.
fn content(show: &str) -> Value {
    let mut show: Value = serde_json::from_str(show).unwrap();
    if let Some(all) = show.as_object_mut() {
        all.remove("programmers");
    }
    show
}

fn say_in(r: &mut Runner, gesture: Option<u64>, line: &str) -> String {
    match r.command_in(gesture, line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn say(r: &mut Runner, line: &str) -> String {
    say_in(r, None, line)
}

fn file(r: &Runner) -> String {
    Packer::default().pack(r.history())
}

/// As if Lumora was closed and started again.
fn again(r: &Runner) -> Runner {
    let mut next = open(&r.show());
    assert_eq!(next.remember(&file(r)), Ok(true));
    next
}

const WORK: [&str; 14] = [
    "f 1 thru 4",
    "dimmer 100",
    "group Front",
    "store 1",
    "cyan 20",
    "preset Warm",
    "store 2",
    "name 1 House",
    "note 1 when the doors open",
    "list 2 Chase",
    "store 1",
    "patch 25 robe-x 9.1",
    "delete preset Warm",
    "tags preset Warm",
];

#[test]
fn each_step_goes_back_and_forth_after_a_restart() {
    let mut r = open("[]");
    let mut shows = vec![content(&r.show())];
    for line in WORK {
        // Some of them cannot be done here, and change nothing.
        let _ = r.command(line, 0);
        if *shows.last().unwrap() != content(&r.show()) {
            shows.push(content(&r.show()));
        }
    }
    assert!(shows.len() > 8, "{}", shows.len());
    let last = shows.len() - 1;
    let mut r = again(&r);
    for i in (0..last).rev() {
        assert!(say(&mut r, "undo").starts_with("undone: "));
        assert_eq!(content(&r.show()), shows[i]);
        // Also with a restart at any place.
        if i % 3 == 0 {
            r = again(&r);
        }
    }
    assert_eq!(r.command("undo", 0).unwrap_err(), "nothing to undo");
    for show in &shows[1..] {
        say(&mut r, "redo");
        assert_eq!(content(&r.show()), *show);
    }
    assert_eq!(r.command("redo", 0).unwrap_err(), "nothing to redo");
    // Something new after an undo takes the place of what was undone.
    say(&mut r, "undo");
    let mut r = again(&r);
    say(&mut r, "name 1 Doors");
    assert!(r.command("redo", 0).is_err());
    let mut r = again(&r);
    assert_eq!(say(&mut r, "undo"), "undone: name 1 Doors");
    assert_eq!(content(&r.show()), shows[last - 1]);
}

#[test]
fn what_was_not_saved_has_its_place() {
    let mut r = open("[]");
    for line in ["f 1", "dimmer 100", "store 1"] {
        say(&mut r, line);
    }
    let saved = r.show();
    say(&mut r, "name 1 House");
    say(&mut r, "store 2");
    let (now, history) = (r.show(), file(&r));

    // The changes come back, and each is still a step.
    let mut r = open(&saved);
    assert_eq!(r.remember(&history), Ok(true));
    r.recover(&now, 0).unwrap();
    assert_eq!(content(&r.show()), content(&now));
    assert!(!r.is_saved());
    assert_eq!(say(&mut r, "undo"), "undone: store 2");
    assert_eq!(say(&mut r, "undo"), "undone: name 1 House");
    assert!(r.is_saved());

    // They were given up with q!, but can be done again.
    let mut r = open(&saved);
    r.remember(&history).unwrap();
    assert_eq!(say(&mut r, "redo"), "done again: name 1 House");

    // Another show, or a file that is broken.
    let mut r = open("[]");
    say(&mut r, "f 1");
    say(&mut r, "group Other");
    let other = r.show();
    let mut r = open(&other);
    assert_eq!(r.remember(&history), Ok(false));
    assert!(r.command("undo", 0).is_err());
    for bad in ["", "{", "[]", r#"{"at":1,"steps":[],"log":[]}"#] {
        assert!(r.remember(bad).is_err(), "{bad}");
    }
    assert_eq!(r.show(), other);
}

#[test]
fn it_says_who_did_what() {
    let mut r = open("[]");
    // Light set by hand does not change the show.
    for line in ["f 1", "dimmer 100", "store 1"] {
        say(&mut r, line);
    }
    r.set_from("terminal");
    say_in(&mut r, Some(7), "name 1 Ho");
    say_in(&mut r, Some(7), "name 1 House");
    say(&mut r, "undo");
    let log = r.changes();
    let what = |v: &Value| {
        let get = |k: &str| v[k].as_str().unwrap().to_string();
        assert!(v["at"].as_u64().unwrap() > 1_700_000_000_000);
        format!("{} {}: {}", get("who"), get("from"), get("what"))
    };
    let log: Vec<String> = log.as_array().unwrap().iter().map(what).collect();
    let wanted = [
        "Kim terminal: undo: name 1 House",
        "Kim terminal: name 1 House",
        "Kim page: store 1",
    ];
    assert_eq!(log, wanted);
    let mut r = again(&r);
    let text = say(&mut r, "history");
    assert!(
        text.ends_with("less than a minute ago: store 1 (Kim, page)"),
        "{text}"
    );
    let view = r.view(0).unwrap();
    assert_eq!(
        (&view["undo"], &view["redo"]),
        (&"store 1".into(), &"name 1 House".into())
    );
    // Values set by hand stay when an older step is undone.
    say(&mut r, "f 2");
    say(&mut r, "dimmer 40");
    say(&mut r, "undo");
    assert_eq!(r.view(0).unwrap()["programmer"], 0);
    say(&mut r, "redo");
    assert_eq!(r.view(0).unwrap()["programmer"], 1);
}
