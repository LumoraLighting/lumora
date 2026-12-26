//! Undo after a restart, and who did what. Nothing is sent.

use std::time::Instant;

use lumora_desk::history::{Packer, Refused};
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

/// The id of the latest step for this command.
fn step(r: &Runner, what: &str) -> u64 {
    let steps = r.done_steps();
    let found = steps.iter().rev().find(|m| m.what == what);
    found.unwrap_or_else(|| panic!("no step {what}")).id
}

fn run(r: &mut Runner, lines: &[&str]) {
    for line in lines {
        say(r, line);
    }
}

/// Refused, naming who and what, with nothing changed.
fn refused(r: &mut Runner, id: u64, who: &str, what: &str) {
    let (show, steps) = (r.show(), r.done_steps());
    let why = r.take_back(id, 0).unwrap_err();
    let by = why.by.as_ref().unwrap_or_else(|| panic!("{why}"));
    assert_eq!((by.who.as_str(), by.what.as_str()), (who, what), "{why}");
    assert!(why.to_string().contains(who), "{why}");
    assert!(why.to_string().contains(what), "{why}");
    assert_eq!((r.show(), r.done_steps()), (show, steps));
}

fn two_cues() -> Runner {
    let mut r = open("[]");
    run(
        &mut r,
        &["f 1", "dimmer 10", "store 1", "dimmer 20", "store 2"],
    );
    r
}

#[test]
fn a_step_is_taken_back_after_one_in_another_cue() {
    let mut r = two_cues();
    let before = content(&r.show());
    run(&mut r, &["name 1 House"]);
    let first = step(&r, "name 1 House");
    r.set_who("Robin");
    run(&mut r, &["name 2 Storm"]);
    r.set_who("Kim");
    assert_eq!(r.take_back(first, 0).unwrap(), "take back: name 1 House");
    let now = content(&r.show());
    assert_eq!(now["cues"][0], before["cues"][0]);
    assert_eq!(now["cues"][1]["name"], "Storm");
    assert_eq!(r.done_steps().last().unwrap().who, "Kim");
    assert_eq!(r.done_steps().last().unwrap().takes, Some(first));
    // The undo of all goes over it.
    assert_eq!(say(&mut r, "undo"), "undone: take back: name 1 House");
    assert_eq!(content(&r.show())["cues"][0]["name"], "House");
    assert_eq!(say(&mut r, "undo"), "undone: name 2 Storm");
    assert_eq!(say(&mut r, "undo"), "undone: name 1 House");
    assert_eq!(content(&r.show()), before);
}

#[test]
fn the_same_value_changed_twice() {
    let mut r = two_cues();
    run(&mut r, &["name 1 House"]);
    let first = step(&r, "name 1 House");
    r.set_who("Robin");
    run(&mut r, &["name 1 Doors"]);
    let second = step(&r, "name 1 Doors");
    r.set_who("Kim");
    refused(&mut r, first, "Robin", "name 1 Doors");
    // Once that is taken back, nothing is in the way.
    r.take_back(second, 0).unwrap();
    r.take_back(first, 0).unwrap();
    assert!(content(&r.show())["cues"][0].get("name").is_none());
}

#[test]
fn a_preset_that_a_later_cue_uses_stays() {
    let mut r = open("[]");
    run(&mut r, &["f 1", "cyan 20", "preset Warm"]);
    let made = step(&r, "preset Warm");
    r.set_who("Robin");
    run(&mut r, &["store 1"]);
    refused(&mut r, made, "Robin", "store 1");
    // Also the patch of a unit that a later cue has values for.
    run(&mut r, &["patch 25 unit 9.1"]);
    let patched = step(&r, "patch 25 unit 9.1");
    r.set_who("Kim");
    run(&mut r, &["f 25", "dimmer 50", "store 2"]);
    refused(&mut r, patched, "Kim", "store 2");
}

#[test]
fn what_was_taken_back_can_be_done_again_after_a_restart() {
    let mut r = two_cues();
    run(&mut r, &["name 1 House"]);
    let first = step(&r, "name 1 House");
    let named = content(&r.show());
    run(&mut r, &["name 2 Storm"]);
    let second = step(&r, "name 2 Storm");

    // The ids are the same after a restart, and so is what can be done.
    let mut r = again(&r);
    assert_eq!(step(&r, "name 1 House"), first);
    assert_eq!(step(&r, "name 2 Storm"), second);
    r.take_back(first, 0).unwrap();
    assert!(content(&r.show())["cues"][0].get("name").is_none());
    let taken = step(&r, "take back: name 1 House");
    assert!(taken > second);

    let mut r = again(&r);
    r.take_back(taken, 0).unwrap();
    let now = content(&r.show());
    assert_eq!(now["cues"][0], named["cues"][0]);
    assert_eq!(now["cues"][1]["name"], "Storm");
    r.take_back(second, 0).unwrap();
    assert_eq!(content(&r.show()), named);
    let why = r.take_back(1, 0).unwrap_err().to_string();
    assert_eq!(why, "there is no such step");
    // It was taken back already, so there is nothing left of it to take.
    refused(&mut r, taken, "Kim", "take back: take back: name 1 House");
    say(&mut r, "undo");
    say(&mut r, "undo");
    let why = r.take_back(second, 0).unwrap();
    assert_eq!(why, "take back: name 2 Storm");
}

#[test]
fn an_older_history_opens() {
    let mut r = two_cues();
    run(&mut r, &["name 1 House", "name 2 Storm"]);
    // As before steps had ids.
    let mut old: Value = serde_json::from_str(&file(&r)).unwrap();
    for part in ["steps", "log"] {
        for entry in old[part].as_array_mut().unwrap() {
            let made = match part {
                "steps" => &mut entry["made"],
                _ => entry,
            };
            made.as_object_mut().unwrap().remove("id").unwrap();
        }
    }
    let mut next = open(&r.show());
    assert_eq!(next.remember(&old.to_string()), Ok(true));
    let first = step(&next, "name 1 House");
    next.take_back(first, 0).unwrap();
    assert!(content(&next.show())["cues"][0].get("name").is_none());
    assert_eq!(content(&next.show())["cues"][1]["name"], "Storm");
    let mut next = again(&next);
    assert_eq!(say(&mut next, "undo"), "undone: take back: name 1 House");
    assert_eq!(content(&next.show()), content(&r.show()));
}

/// Things of many kinds, some of which build on each other.
const MANY: [&str; 34] = [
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
    "list 1",
    "patch 25 unit 9.1",
    "f 25",
    "dimmer 30",
    "group Back",
    "store 3",
    "rename group Front Fore",
    "renumber group 1 7",
    "name 2 Storm",
    "renumber 2 2.5",
    "delete 3",
    "cyan 40",
    "preset Warm",
    "variable Wash 50",
    "snapshot Look save",
    "key F5 group Back",
    "delete group Back",
    "unpatch 25",
    "place 1 2 3 4",
    "target Desk 1 2 3",
    "delete preset Warm",
    "delete list 2",
    "tags group Fore big",
];

/// The show in parts that two steps can change on their own.
fn parts(show: &str) -> Vec<(String, Value)> {
    let mut all = Vec::new();
    for (name, value) in content(show).as_object().unwrap() {
        match value {
            Value::Object(map) => {
                all.extend(map.iter().map(|(k, v)| (format!("{name} {k}"), v.clone())));
            }
            Value::Array(rows) if name == "cues" => {
                let cue = |c: &Value| (format!("cue {}", c["id"]), c.clone());
                all.extend(rows.iter().map(cue));
            }
            other => all.push((name.clone(), other.clone())),
        }
    }
    all
}

#[test]
fn taking_back_loses_nothing_that_another_step_did() {
    let mut r = open("[]");
    // What each step changed.
    let mut changed: Vec<(u64, Vec<String>)> = Vec::new();
    for line in MANY {
        let before = parts(&r.show());
        let last = r.done_steps().last().map(|m| m.id);
        // Some of them cannot be done here, and change nothing.
        let _ = r.command(line, 0);
        let after = parts(&r.show());
        let made = r.done_steps().last().map(|m| m.id);
        if let Some(id) = made.filter(|_| made != last) {
            let differ = before.iter().filter(|p| !after.contains(p));
            let differ = differ.chain(after.iter().filter(|p| !before.contains(p)));
            changed.push((id, differ.map(|p| p.0.clone()).collect()));
        }
    }
    assert!(changed.len() > 20, "{}", changed.len());
    let history = file(&r);
    let show = r.show();
    let mut done = 0;
    for (id, of) in &changed {
        let mut r = open(&show);
        assert_eq!(r.remember(&history), Ok(true));
        let (opened, before) = (r.show(), parts(&show));
        if r.take_back(*id, 0).is_err() {
            assert_eq!(r.show(), opened);
            continue;
        }
        done += 1;
        // It can be opened.
        open(&r.show());
        let after = parts(&r.show());
        // Parts that the step did not change are as they were. The registers of
        // names and the patch hold many things, and are looked at apart.
        let apart = |name: &str| name.starts_with("objects ") || name == "patch";
        for part in before.iter().filter(|p| !after.contains(p)) {
            assert!(apart(&part.0) || of.contains(&part.0), "{id}: {part:?}");
        }
        for part in after.iter().filter(|p| !before.contains(p)) {
            assert!(apart(&part.0) || of.contains(&part.0), "{id}: {part:?}");
        }
        // And it can be done again, to just what it was.
        let taken = r.done_steps().last().unwrap().id;
        r.take_back(taken, 0).unwrap();
        assert_eq!(parts(&r.show()), before, "{id}");
    }
    assert!(done > 5, "{done}");
    // The same in the run that did the steps, as from the file of them.
    for (id, _) in changed.iter().rev() {
        let mut kept = open(&r.show());
        assert_eq!(kept.remember(&file(&r)), Ok(true));
        let (here, there) = (r.take_back(*id, 0), kept.take_back(*id, 0));
        let by = |e: &Refused| e.by.as_ref().map(|m| m.what.clone());
        assert_eq!(
            here.as_ref().map_err(by),
            there.as_ref().map_err(by),
            "{id}"
        );
        assert_eq!(parts(&r.show()), parts(&kept.show()), "{id}");
        if here.is_ok() {
            say(&mut r, "undo");
        }
    }
}

#[test]
fn the_show_keeps_its_own_patch() {
    let mut r = two_cues();
    // A patch of its own, which in the end is that of the rig again.
    run(
        &mut r,
        &["name 1 House", "patch 1 unit 9.100", "patch 1 unit 1.1"],
    );
    for mut r in [again(&r), r] {
        let patch = content(&r.show())["patch"].clone();
        assert!(patch.is_array());
        r.take_back(step(&r, "name 1 House"), 0).unwrap();
        assert_eq!(content(&r.show())["patch"], patch);
    }
}

#[test]
fn a_tag_that_a_later_master_is_over_stays() {
    let mut r = two_cues();
    run(
        &mut r,
        &["f 1 thru 2", "group Front", "list 2 Chase", "list 1"],
    );
    run(&mut r, &["submaster Big", "submaster Slow"]);
    for (tag, line) in [
        ("tag group Front big", "scope Big add tag big"),
        ("tag list Chase slow", "scope Slow add tag SLOW"),
        ("tag group Front out", "exempt blackout add tag out"),
        ("tag group Front late", "key F6 scope Big add tag late"),
    ] {
        r.set_who("Kim");
        run(&mut r, &[tag]);
        let tagged = step(&r, tag);
        r.set_who("Robin");
        run(&mut r, &[line]);
        let mut next = again(&r);
        for r in [&mut next, &mut r] {
            refused(r, tagged, "Robin", line);
        }
    }
    // A tag that nothing is over can go.
    run(&mut r, &["tag group Front other"]);
    r.take_back(step(&r, "tag group Front other"), 0).unwrap();
}

#[test]
fn taking_back_does_not_write_the_show_for_each_step() {
    let mut r = open("[]");
    run(&mut r, &["f 1 thru 24", "dimmer 50", "cyan 20"]);
    for n in 1..=40 {
        run(&mut r, &[&format!("store {n}")]);
    }
    run(&mut r, &["name 1 House"]);
    let first = step(&r, "name 1 House");
    for n in 0..60 {
        run(&mut r, &[&format!("name 2 Storm {n}")]);
    }
    let show = r.show();
    let start = Instant::now();
    open(&show);
    let opening = start.elapsed();
    for mut r in [again(&r), r] {
        let start = Instant::now();
        r.take_back(first, 0).unwrap();
        let took = start.elapsed();
        // Much less than once for each of the 60 later steps.
        assert!(took < opening * 15, "{took:?}, opening {opening:?}");
    }
}

/// Each of these is done by another user, and the step before them is refused,
/// naming the one of `culprit`.
fn blamed(set_up: &[&str], target: &str, later: &[(&str, &str)], culprit: &str) {
    let mut r = open("[]");
    run(&mut r, set_up);
    run(&mut r, &[target]);
    let id = step(&r, target);
    let mut who = "";
    for (user, line) in later {
        r.set_who(user);
        run(&mut r, &[line]);
        if *line == culprit {
            who = user;
        }
    }
    for mut r in [again(&r), r] {
        refused(&mut r, id, who, culprit);
    }
}

#[test]
fn the_step_that_is_in_the_way_is_named() {
    // What is used, not what was done with the user of it afterwards.
    blamed(
        &["f 1", "cyan 20"],
        "preset Warm",
        &[("Robin", "store 1"), ("Alex", "name 1 House")],
        "store 1",
    );
    // What took the number, not what came after.
    blamed(
        &["f 1", "dimmer 10", "store 1", "dimmer 20", "store 2"],
        "renumber 2 2.5",
        &[("Robin", "store 2"), ("Alex", "store 7")],
        "store 2",
    );
    blamed(
        &["f 1", "dimmer 10", "store 1", "list 2 Chase", "list 1"],
        "curve Soft 0 0 50 20 100 100",
        &[("Robin", "fader Soft 1"), ("Alex", "release 2 1")],
        "fader Soft 1",
    );
    // Also far back, behind many steps.
    let many: Vec<String> = (0..40).map(|n| format!("name 1 Storm {n}")).collect();
    let mut later = vec![("Robin", "store 2")];
    later.extend(many.iter().map(|line| ("Alex", line.as_str())));
    blamed(
        &["f 1", "dimmer 10", "store 1", "dimmer 20", "store 2"],
        "renumber 2 2.5",
        &later,
        "store 2",
    );
}

#[test]
fn a_tag_that_something_else_has_can_be_taken_back() {
    let mut r = open("[]");
    run(&mut r, &["f 1", "group Front", "f 2", "group Back"]);
    run(&mut r, &["tag group Front big"]);
    let front = step(&r, "tag group Front big");
    run(&mut r, &["tag group Back big", "submaster Big"]);
    run(&mut r, &["scope Big add tag big"]);
    let back = step(&r, "tag group Back big");
    r.take_back(front, 0).unwrap();
    // Now the other is the only one, since the first was taken back.
    refused(&mut r, back, "Kim", "take back: tag group Front big");
}
