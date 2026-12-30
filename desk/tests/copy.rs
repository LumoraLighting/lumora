//! `copy cue`: the copy looks as its original, and no other cue changes.

use std::collections::BTreeMap;

use lumora_desk::{runner::Runner, show::Show};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

/// (unit, attribute) -> (value, preset or group reference).
type Look = BTreeMap<(String, String), (u16, Option<String>)>;

fn runner(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn run(r: &mut Runner, lines: &[&str]) {
    for line in lines {
        r.command(line, 0).unwrap_or_else(|e| panic!("{line}: {e}"));
    }
}

const LATER: &str = "After a later change of the groups";

fn reply(r: &mut Runner, line: &str) -> String {
    let done = r.command(line, 0);
    format!("{:?}", done.unwrap_or_else(|e| panic!("{line}: {e}")))
}

fn refused(r: &mut Runner, line: &str) -> String {
    let before = r.show();
    let why = match r.command(line, 0) {
        Ok(reply) => panic!("{line}: {reply:?}"),
        Err(why) => why.to_string(),
    };
    assert_eq!(r.show(), before, "{line}");
    why
}

/// Every cue of a list by its number.
fn looks(r: &Runner, list: u64) -> BTreeMap<String, Look> {
    let show = Show::loads(&r.show()).unwrap();
    let list = show.lists.values().find(|l| l.number == list).unwrap();
    let cues = &list.cues;
    let look = |id: String| {
        let state = cues.state_at(&id).unwrap().into_iter();
        let look: Look = state
            .map(|(key, (value, from))| {
                // A copy of a group reference is the same reference.
                let link = cues.link_in(&from, &key).map(|link| {
                    let rule = show.group_recipes.rules.get(&link);
                    rule.map_or(link, |rule| format!("{rule:?}"))
                });
                (key, (value, link))
            })
            .collect();
        (cues.number(&id).unwrap().to_string(), look)
    };
    cues.order().into_iter().map(look).collect()
}

/// Run a copy, and see that each copy looks as its original and that all other
/// cues look as before, also after the show is opened again. Then one undo.
fn copies(r: &mut Runner, line: &str, list: (u64, u64), made: &[(&str, &str)]) {
    let show = r.show();
    let from = looks(r, list.0);
    let before = looks(r, list.1);
    run(r, &[line]);
    let after = looks(r, list.1);
    assert_eq!(after.len(), before.len() + made.len(), "{line}");
    for (original, copy) in made {
        assert_eq!(after[*copy], from[*original], "{line}: cue {copy}");
    }
    for (number, look) in &before {
        assert_eq!(&after[number], look, "{line}: cue {number}");
    }
    let saved = r.show();
    assert_eq!(looks(&runner(&saved), list.1), after, "{line}: reopened");
    run(r, &["undo"]);
    assert_eq!(r.show(), show, "{line}: undo");
    run(r, &["redo"]);
    assert_eq!(r.show(), saved, "{line}: redo");
}

const CUES: &[&str] = &[
    "f 1 thru 4",
    "dimmer 30",
    "cyan 10",
    "preset 1 Base",
    "store 1",
    "clear",
    "f 2",
    "dimmer 70",
    "wave dimmer 90",
    "Store Cue 2 Fade 3",
    "cuepart 2 1 for 2",
    "cuepart 2 1 time 5",
    "name cue 2 Chorus",
    "note cue 2 Watch the singer",
    "clear",
    "f 5",
    "dimmer 40",
    "preset 1",
    "store 3 only",
    "clear",
    "f 6",
    "dimmer 55",
    "store 4",
    "clear",
    "f 7",
    "pan 20",
    "store 8",
    "clear",
];

#[test]
fn a_copy_looks_as_its_original_with_tracking_on_and_off() {
    for tracking in ["tracking on", "tracking off"] {
        for (line, original, copy) in [
            // Before and after its original, and after all.
            ("copy cue 2 5", "2", "5"),
            ("copy cue 2 0.5", "2", "0.5"),
            ("copy cue 2 3.5", "2", "3.5"),
            ("Copy Cue 3 To 12", "3", "12"),
            ("copy cue 4 to 1.5", "4", "1.5"),
        ] {
            let mut r = runner("[]");
            run(&mut r, CUES);
            run(&mut r, &[tracking]);
            copies(&mut r, line, (1, 1), &[(original, copy)]);
        }
    }
}

#[test]
fn times_parts_notes_and_effects_come_along() {
    let mut r = runner("[]");
    run(&mut r, CUES);
    run(&mut r, &["copy cue 2 9"]);
    let show = Show::loads(&r.show()).unwrap();
    let list = show.lists.values().next().unwrap();
    let id = |n| list.cues.find_number(n).unwrap().unwrap();
    let (old, new) = (id("2"), id("9"));
    let cues = &list.cues;
    assert_eq!(cues.timing(&new).unwrap(), cues.timing(&old).unwrap());
    assert!(cues.timing(&new).unwrap().is_some());
    assert_eq!(cues.parts(&new).unwrap(), cues.parts(&old).unwrap());
    assert!(!cues.parts(&new).unwrap().is_empty());
    assert_eq!(cues.name(&new).unwrap(), Some("Chorus"));
    assert_eq!(list.cue_marks.get(&new), list.cue_marks.get(&old));
    assert!(list.cue_marks.contains_key(&new));
    let effect = |key: &(String, String)| key.1.contains("dimmer.");
    assert!(looks(&r, 1)["9"].keys().any(effect));
}

#[test]
fn a_range_keeps_its_spacing_and_a_taken_number_is_refused() {
    let mut r = runner("[]");
    run(&mut r, CUES);
    assert!(refused(&mut r, "copy cue 1 4").contains("cue 4 is there already"));
    assert!(refused(&mut r, "copy cue 1 thru 3 7").contains("cue 8 is there already"));
    refused(&mut r, "copy cue 3 thru 1 10");
    refused(&mut r, "copy cue 9 10");
    refused(&mut r, "copy cue 1");
    refused(&mut r, "copy cue 1 x");
    refused(&mut r, "copy cue 1 10 2");
    refused(&mut r, "copy cue 1 to 10 7");
    let made = [("2", "10"), ("3", "11"), ("4", "12")];
    copies(&mut r, "copy cue 2 thru 4 10", (1, 1), &made);
    // Also into its own middle.
    let mut r = runner("[]");
    run(&mut r, CUES);
    let made = [("1", "2.5"), ("2", "3.5"), ("3", "4.5")];
    copies(&mut r, "copy cue 1 thru 3 2.5", (1, 1), &made);
}

#[test]
fn a_cue_is_copied_to_another_list() {
    let mut r = runner("[]");
    run(&mut r, CUES);
    run(
        &mut r,
        &[
            "list 2 Other",
            "list 2",
            "f 8",
            "dimmer 20",
            "store 1",
            "clear",
            "f 9",
            "dimmer 25",
            "store 6",
            "list 1",
        ],
    );
    copies(&mut r, "copy cue 3 to 5 2", (1, 2), &[("3", "5")]);
    let made = [("1", "2"), ("2", "3")];
    copies(&mut r, "copy cue 1 thru 2 to 2 2", (1, 2), &made);
    refused(&mut r, "copy cue 1 to 6 2");
    refused(&mut r, "copy cue 1 to 7 9");
}

#[test]
fn group_references_stay_references_and_stay_where_they_were() {
    let cues = [
        "f 1 thru 3",
        "Store Group 201",
        "clear",
        "f 3 thru 5",
        "Store Group 202",
        "clear",
        "f 8",
        "dimmer 10",
        "Store Cue 1",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 2",
        "clear",
        "f 2",
        "dimmer 25",
        "Store Cue 3",
        "clear",
        "Group 202 Reference At 40",
        "Store Cue 4",
        "clear",
        "f 9",
        "dimmer 5",
        "Store Cue 6",
        "clear",
    ];
    for tracking in ["tracking on", "tracking off"] {
        for (line, original, copy) in [
            // Before and after its original, and after all.
            ("copy cue 2 0.5", "2", "0.5"),
            ("copy cue 1 1.5", "1", "1.5"),
            ("copy cue 3 2.5", "3", "2.5"),
            ("copy cue 4 2.5", "4", "2.5"),
            ("copy cue 3 7", "3", "7"),
        ] {
            let mut r = runner("[]");
            run(&mut r, &[tracking]);
            run(&mut r, &cues);
            copies(&mut r, line, (1, 1), &[(original, copy)]);
        }
    }
    // Cue 6 needs a fixed value to take back the copy, which a lamp that
    // joins Group 202 would then keep. It is copied, and the reply says so.
    let mut r = runner("[]");
    run(&mut r, &cues);
    copies(&mut r, "copy cue 2 5", (1, 1), &[("2", "5")]);
    run(&mut r, &["undo"]);
    let said = reply(&mut r, "copy cue 2 5");
    assert!(said.contains(LATER) && said.contains("cue 6 may"), "{said}");
    // The copy and the later cues follow their groups as before.
    let mut r = runner("[]");
    run(&mut r, &cues);
    run(&mut r, &["copy cue 2 0.5"]);
    let before = looks(&r, 1);
    run(&mut r, &["f 10", "f 1 thru 3", "Store Group 201", "clear"]);
    run(&mut r, &["f 1 thru 3", "f 10", "Store Group 201", "clear"]);
    let after = looks(&r, 1);
    assert_eq!(after["0.5"], after["2"]);
    assert_ne!(after["0.5"], before["0.5"]);
    assert_eq!(after["1"], before["1"]);

    let mut r = runner("[]");
    run(&mut r, &cues);
    run(
        &mut r,
        &[
            "list 2 Other",
            "list 2",
            "f 7",
            "dimmer 3",
            "store 1",
            "list 1",
        ],
    );
    copies(&mut r, "copy cue 2 to 2 2", (1, 2), &[("2", "2")]);
}

#[test]
fn later_group_changes_move_the_cues_after_a_copy_as_before() {
    let cues = [
        "f 1 thru 3",
        "Store Group 201",
        "clear",
        "f 4",
        "Store Group 202",
        "clear",
        "Group 201 Reference At 80",
        "Store Cue 1",
        "clear",
        "Group 202 Reference At 40",
        "Store Cue 2",
        "clear",
        "f 8",
        "dimmer 10",
        "Store Cue 3",
        "clear",
    ];
    let change = ["f 4", "f 1", "Store Group 202", "clear"];
    let mut plain = runner("[]");
    run(&mut plain, &cues);
    run(&mut plain, &change);
    let mut r = runner("[]");
    run(&mut r, &cues);
    let said = reply(&mut r, "copy cue 1 2.5");
    assert!(!said.contains(LATER), "{said}");
    run(&mut r, &change);
    assert_eq!(looks(&r, 1)["3"], looks(&plain, 1)["3"]);

    // The lamp that leaves its group would show the fixed value of the copy.
    let mut r = runner("[]");
    run(
        &mut r,
        &[
            "f 1",
            "Store Group 201",
            "clear",
            "f 1",
            "dimmer 30",
            "Store Cue 1",
            "clear",
            "f 8",
            "dimmer 10",
            "Store Cue 2",
            "clear",
            "Group 201 Reference At 80",
            "Store Cue 3",
            "clear",
            "f 1",
            "dimmer 60",
            "Store Cue 0.5 only",
            "clear",
        ],
    );
    let said = reply(&mut r, "copy cue 0.5 2.5");
    assert!(said.contains(LATER) && said.contains("cue 3 may"), "{said}");
}

#[test]
fn with_too_many_groups_the_reply_says_that_later_changes_are_not_checked() {
    let mut r = runner("[]");
    for n in 1..=10 {
        run(
            &mut r,
            &[
                &format!("f {n}"),
                &format!("Store Group {}", 200 + n),
                "clear",
                &format!("Group {} Reference At 50", 200 + n),
                &format!("Store Cue {n}"),
                "clear",
            ],
        );
    }
    let said = reply(&mut r, "copy cue 10 0.5");
    assert!(said.contains("Not checked"), "{said}");
}

#[test]
fn a_long_list_is_copied_at_once() {
    let mut r = runner("[]");
    for n in 1..=501 {
        run(
            &mut r,
            &[
                &format!("f {}", n % 8 + 1),
                &format!("dimmer {}", n % 90 + 1),
                &format!("store {n}"),
                "clear",
            ],
        );
    }
    assert!(refused(&mut r, "copy cue 1 thru 501 2000").contains("at most 500"));
    let before = looks(&r, 1);
    let start = std::time::Instant::now();
    run(&mut r, &["copy cue 1 thru 500 0.001"]);
    println!("500 cues copied in {:?}", start.elapsed());
    let after = looks(&r, 1);
    assert_eq!(after.len(), 1001);
    assert_eq!(after["499.001"], before["500"]);
    assert_eq!(after["501"], before["501"]);
}

#[test]
fn a_cue_that_another_has_is_not_changed_by_a_copy() {
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("copy-locks");
    let _ = std::fs::remove_dir_all(&home);
    let users = lumora_desk::users::Users::open(&home).0;
    for who in ["Kim", "Lee"] {
        let words = format!("add {who} change");
        users
            .order(lumora_desk::users::order(&words).unwrap().unwrap())
            .unwrap();
    }
    let mut r = runner("[]");
    r.set_users(lumora_desk::users::Users::open(&home).0);
    run(&mut r, CUES);
    r.set_clock(|| std::time::Instant::now() + std::time::Duration::from_secs(60));
    let mut work = |who: &str, line: &str| {
        let lines = [line.to_string()];
        r.work_as(
            who,
            "127.0.0.1",
            lumora_desk::apps::Right::Change,
            None,
            &lines,
        )
    };
    work("Kim", "lock cue 4").unwrap();
    // Cue 4 would have to take back what the copy adds.
    let why = work("Lee", "copy cue 2 3.5").unwrap_err();
    assert!(why.contains("cue 4"), "{why}");
    // To read a cue that another has is fine.
    work("Lee", "copy cue 4 20").unwrap();
}
