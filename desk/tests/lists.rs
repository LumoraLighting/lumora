//! Several cue lists on the desk. Nothing is sent.

use std::sync::Arc;

use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_engine::formula::Formula;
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
            other => panic!("{line}: {other:?}"),
        }
    }
    last
}

fn dimmer(r: &mut Runner, t: i64) -> u8 {
    r.tick(t).unwrap();
    r.frames()[0][52]
}

fn list(r: &Runner, i: usize) -> Value {
    r.view(0).unwrap()["lists"][i].clone()
}

/// Cue 1 with unit 1 at full, and cue 1 of list 2 with it at 20 %.
fn two() -> Runner {
    let mut r = open("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "store 1", "clear"]);
    run(
        &mut r,
        0,
        &["list 2 Crowd light", "dimmer 20", "store 1", "clear"],
    );
    r
}

#[test]
fn each_list_plays_by_itself() {
    let mut r = two();
    assert_eq!(r.view(0).unwrap()["cues"].as_array().unwrap().len(), 1);
    let text = run(&mut r, 0, &["g 1"]);
    assert!(text.starts_with("list 1: cue 1"), "{text}");
    assert_eq!(dimmer(&mut r, 0), 255);
    // Without a number it is the list that is worked with.
    let text = run(&mut r, 0, &["g"]);
    assert!(text.starts_with("list 2 Crowd light: cue 1"), "{text}");
    assert!(text.contains("| list 1: cue 1"), "{text}");
    assert_eq!(dimmer(&mut r, 0), 51);
    run(&mut r, 0, &["level 50"]);
    assert_eq!(dimmer(&mut r, 0), 25);
    let now = list(&r, 1);
    assert_eq!((&now["level"], &now["cue"]), (&50.0.into(), &"1".into()));
    assert_eq!(list(&r, 0)["level"], 100.0);
    run(&mut r, 0, &["r 2"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    assert_eq!(list(&r, 1)["active"], false);
    run(&mut r, 0, &["c 1 2", "level 100 2"]);
    assert_eq!(dimmer(&mut r, 0), 51);
    // The only cue of a list starts again, and takes the unit back.
    run(&mut r, 0, &["g 1"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    assert_eq!(list(&r, 1)["can_go"], true);
    run(&mut r, 0, &["g 2"]);
    assert_eq!(dimmer(&mut r, 0), 51);
    run(&mut r, 0, &["r all"]);
    assert_eq!(dimmer(&mut r, 0), 0);
    for wrong in [
        "g 3",
        "c 1 3",
        "c 7 2",
        "level 101",
        "level 5 3",
        "r x",
        "list 3",
        "list 0 x",
    ] {
        assert!(r.command(wrong, 0).is_err(), "{wrong}");
    }
}

#[test]
fn lists_are_edited_one_at_a_time() {
    let mut r = two();
    run(&mut r, 0, &["g 1", "list 1", "name 1 Verse"]);
    let show = Show::loads(&r.show()).unwrap();
    let name = |n: u64| show.lists[&n].cues.name("cue-1").unwrap();
    assert_eq!((name(1), name(2)), (Some("Verse"), None));
    // Undo goes back to the list that the edit was in.
    run(&mut r, 0, &["list 2", "undo"]);
    assert_eq!(list(&r, 0)["chosen"], true);
    let text = run(&mut r, 0, &["lists"]);
    assert_eq!(text, "list 1: 1 cues, chosen\nlist 2 Crowd light: 1 cues");

    // A preset changes in all lists, also in what plays.
    run(&mut r, 0, &["f 1", "dimmer 60", "preset warm", "store 1"]);
    run(&mut r, 0, &["list 2", "store 1", "clear", "g 2"]);
    run(&mut r, 0, &["dimmer 40", "preset warm", "clear"]);
    assert_eq!(dimmer(&mut r, 0), 102);
    run(&mut r, 0, &["r 2"]);
    assert_eq!(dimmer(&mut r, 0), 102);
    assert!(run(&mut r, 0, &["unpatch 1"]).contains("2 values are gone"));
}

#[test]
fn a_deleted_list_lets_go_and_undo_brings_it_back() {
    let mut r = two();
    assert!(r.command("delete list 1", 0).is_err());
    run(&mut r, 0, &["g 1", "g 2", "delete list 2"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    assert_eq!(list(&r, 0)["chosen"], true);
    assert!(r.command("g 2", 0).is_err());
    run(&mut r, S, &["undo", "g 2"]);
    assert_eq!(dimmer(&mut r, S), 51);
}

#[test]
fn a_show_with_one_list_is_written_as_before() {
    let mut r = open("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "store 1"]);
    assert!(!r.show().contains("lists"));
    let mut r = two();
    run(&mut r, 0, &["list 1 Song"]);
    let text = r.show();
    let mut again = open(&text);
    assert_eq!(again.show(), text);
    assert_eq!(list(&again, 0)["name"], "Song");
    run(&mut again, 0, &["g 2"]);
    assert_eq!(dimmer(&mut again, 0), 51);
    for wrong in [
        r#"{"lists":[]}"#,
        r#"{"lists":{"0":{}}}"#,
        r#"{"lists":{"1":{"cues":[]}}}"#,
        r#"{"lists":{"2":{"speed":1}}}"#,
    ] {
        assert!(Show::loads(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_store_on_stage_stays_after_clear_in_every_list() {
    let mut r = two();
    // The song is started last, and covers list 2.
    run(&mut r, 0, &["g 2", "g 1", "f 1", "dimmer 60"]);
    run(&mut r, 0, &["store 1", "clear"]);
    assert_eq!(dimmer(&mut r, 0), 153);
    run(&mut r, 0, &["g 1", "dimmer 60", "store 1", "clear"]);
    assert_eq!(dimmer(&mut r, 0), 153);

    // Where it cannot stay, the reply says why.
    run(&mut r, 0, &["dimmer 10", "r 2"]);
    let text = run(&mut r, 0, &["store 1"]);
    assert!(text.contains("Press go in list 2 Crowd light"), "{text}");
    run(&mut r, 0, &["g 2", "priority 9 1"]);
    let text = run(&mut r, 0, &["store 1"]);
    assert!(text.contains("list 1 has a higher priority"), "{text}");
    run(&mut r, 0, &["clear"]);
    assert_eq!(dimmer(&mut r, 0), 255);
}

#[test]
fn priorities_belong_to_the_show() {
    let mut r = two();
    run(&mut r, 0, &["priority 7"]);
    run(&mut r, 0, &["g 2", "g 1"]);
    assert_eq!(dimmer(&mut r, 0), 51);
    let mut again = open(&r.show());
    assert_eq!(list(&again, 1)["priority"], 7);
    run(&mut again, 0, &["g 2", "g 1"]);
    assert_eq!(dimmer(&mut again, 0), 51);
    run(&mut r, 0, &["undo"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    assert!(!r.show().contains("priority"));
    for wrong in [
        "priority",
        "priority 0",
        "priority 10",
        "priority 5 9",
        "priority x",
    ] {
        assert!(r.command(wrong, 0).is_err(), "{wrong}");
    }
    assert!(Show::loads(r#"{"lists":{"1":{"priority":10}}}"#).is_err());
}

#[test]
fn each_list_has_its_time_for_release() {
    let mut r = two();
    run(&mut r, 0, &["g 1", "g 2"]);
    assert_eq!(dimmer(&mut r, 0), 51);
    let text = run(&mut r, 0, &["release 10 2"]);
    assert!(text.contains("fades out in 10 s"), "{text}");
    assert_eq!(list(&r, 1)["release"], 10.0);
    assert!(list(&r, 0)["release"].is_null());
    let show = r.show();
    // List 2 goes from 51 to what list 1 has under it.
    run(&mut r, 0, &["r 2"]);
    assert_eq!(dimmer(&mut r, 5 * S), 153);
    assert_eq!(dimmer(&mut r, 10 * S), 255);
    // List 1 has no time of its own.
    run(&mut r, 10 * S, &["r 1"]);
    assert_eq!(dimmer(&mut r, 10 * S), 0);

    // Saved, for all lists at once, and when the list is deleted.
    let mut again = open(&show);
    assert_eq!(again.show(), show);
    run(&mut again, 0, &["g 1", "g 2", "r all"]);
    assert_eq!(dimmer(&mut again, 5 * S), 25);
    let mut again = open(&show);
    run(&mut again, 0, &["g 1", "g 2", "delete list 2"]);
    assert_eq!(dimmer(&mut again, 5 * S), 153);

    // For the chosen list, off, and undo.
    let mut again = open(&show);
    run(&mut again, 0, &["list 1", "release 4", "release off 2"]);
    assert_eq!(list(&again, 0)["release"], 4.0);
    assert!(list(&again, 1)["release"].is_null());
    run(&mut again, 0, &["undo", "undo"]);
    assert_eq!(again.show(), show);
    for wrong in [
        "release",
        "release x",
        "release -1",
        "release 90000",
        "release 1 9",
    ] {
        assert!(r.command(wrong, 0).is_err(), "{wrong}");
    }
    for wrong in ["-1", "1.5", "\"1\"", "86400000001", "null"] {
        let show = format!(r#"{{"lists":{{"1":{{"release_us":{wrong}}}}}}}"#);
        assert!(Show::loads(&show).is_err(), "{wrong}");
    }
}

#[test]
fn lists_follow_on_their_own() {
    let mut r = two();
    run(
        &mut r,
        0,
        &["f 1", "dimmer 40", "store 2", "clear", "follow 1 2"],
    );
    run(
        &mut r,
        0,
        &[
            "list 1",
            "f 2",
            "dimmer 100",
            "store 2",
            "clear",
            "follow 1 1",
        ],
    );
    run(&mut r, 0, &["g 1", "g 2"]);
    assert_eq!(list(&r, 1)["follow_left"], 2.0);
    assert_eq!(dimmer(&mut r, S), 51);
    let view = r.view(S).unwrap();
    assert_eq!(view["lists"][0]["cue"], "2");
    assert_eq!(view["lists"][1]["cue"], "1");
    // Both are late at once, and each still starts at its own time.
    let mut late = two();
    run(
        &mut late,
        0,
        &[
            "f 1",
            "dimmer 40",
            "store 2",
            "clear",
            "follow 1 2",
            "g 1",
            "g 2",
        ],
    );
    assert_eq!(dimmer(&mut late, 5 * S), 102);
}

#[test]
fn how_a_list_mixes_belongs_to_the_show() {
    let mut r = two();
    run(&mut r, 0, &["g 2", "g 1"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    let reply = run(&mut r, 0, &["mix lowest 1"]);
    assert!(reply.contains("the lowest"), "{reply}");
    assert_eq!(dimmer(&mut r, 100 * S), 51);
    let why = run(&mut r, 100 * S, &["why 1 dimmer"]);
    assert!(why.contains("the lowest wins"), "{why}");
    assert!(run(&mut r, 100 * S, &["lists"]).contains("mixes as lowest"));
    let mut again = open(&r.show());
    assert_eq!(list(&again, 0)["mix"], "lowest");
    run(&mut again, 0, &["g 1", "g 2"]);
    assert_eq!(dimmer(&mut again, 0), 51);
    run(&mut r, 100 * S, &["undo"]);
    assert_eq!(dimmer(&mut r, 200 * S), 255);
    assert!(!r.show().contains("mix"));
    for wrong in ["mix", "mix htp", "mix add 9", "mix 5"] {
        assert!(r.command(wrong, 200 * S).is_err(), "{wrong}");
    }
    assert!(Show::loads(r#"{"lists":{"1":{"mix":"x"}}}"#).is_err());
}

#[test]
fn a_list_keeps_the_way_to_mix_of_a_plugin() {
    let way = |formula: &str| {
        let way = Formula::new("blends/screen", "Screen", formula);
        vec![Arc::new(way.unwrap())]
    };
    let mut r = two();
    run(&mut r, 0, &["g 2", "g 1"]);
    // Only while the plugin is on.
    let wrong = r.command("mix blends/screen 1", 0).unwrap_err();
    assert!(wrong.contains("must be on"), "{wrong}");
    r.set_mixes(way("abs(under - own)"));
    assert!(run(&mut r, 0, &["mixes"]).contains("blends/screen: Screen, abs(under - own)"));
    let reply = run(&mut r, 0, &["mix blends/screen 1"]);
    assert!(reply.contains("mix as Screen"), "{reply}");
    let after = dimmer(&mut r, 100 * S);
    assert_eq!(after, 204);
    let why = run(&mut r, 100 * S, &["why 1 dimmer"]);
    assert!(why.contains("mixes as Screen"), "{why}");
    assert_eq!(r.view(100 * S).unwrap()["mixes"][0]["id"], "blends/screen");
    // Neither a new formula nor none changes the show.
    for mixes in [way("0"), Vec::new()] {
        r.set_mixes(mixes);
        run(&mut r, 100 * S, &["level 100 1"]);
        assert_eq!(dimmer(&mut r, 200 * S), after);
    }
    let mut again = open(&r.show());
    run(&mut again, 0, &["g 2", "g 1"]);
    assert_eq!(dimmer(&mut again, 0), after);
    assert_eq!(list(&again, 0)["mix"], "blends/screen");
    assert_eq!(list(&again, 0)["mix_own"]["formula"], "abs(under - own)");
    run(&mut r, 200 * S, &["undo", "undo"]);
    let bad = r#"{"lists":{"1":{"mix":{"own":{"id":"a/b","name":"B","formula":"under +"}}}}}"#;
    let e = Show::loads(bad).unwrap_err();
    assert!(e.contains("missing at the end"), "{e}");
}

#[test]
fn a_part_of_the_values_has_its_own_priority() {
    let mut r = two();
    run(&mut r, 0, &["g 2", "g 1"]);
    assert_eq!(dimmer(&mut r, 0), 255);
    run(&mut r, 0, &["priority 7 2 dimmer"]);
    assert_eq!(dimmer(&mut r, 100 * S), 51);
    assert_eq!(list(&r, 1)["priorities"]["dimmer"], 7);
    let why = run(&mut r, 100 * S, &["why 1 dimmer"]);
    assert!(why.contains("priority 7"), "{why}");
    assert!(run(&mut r, 100 * S, &["lists"]).contains("priority 7 for dimmer"));
    let mut again = open(&r.show());
    run(&mut again, 0, &["g 2", "g 1"]);
    assert_eq!(dimmer(&mut again, 0), 51);
    run(&mut r, 100 * S, &["priority off 2 dimmer"]);
    assert_eq!(dimmer(&mut r, 200 * S), 255);
    assert!(!r.show().contains("priorities"));
    for wrong in [
        "priority 0 2 dimmer",
        "priority 7 2 nothing",
        "priority 7 9 dimmer",
        "priority off 2 dimmer",
    ] {
        assert!(r.command(wrong, 200 * S).is_err(), "{wrong}");
    }
    assert!(Show::loads(r#"{"lists":{"1":{"priorities":{"dimmer":10}}}}"#).is_err());
}

#[test]
fn feature_groups_have_priorities_and_times() {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "f all",
            "zoom 20",
            "pan 20",
            "store 1",
            "clear",
            "time 1 0",
            "list 2 Two",
        ],
    );
    run(
        &mut r,
        0,
        &["zoom 80", "pan 80", "store 1", "clear", "time 1 0"],
    );
    let text = run(&mut r, 0, &["feature Optics zoom", "features"]);
    assert_eq!(text, "optics: zoom");
    run(&mut r, 0, &["priority 8 1 Optics", "g 1", "g 2"]);
    let why = |r: &mut Runner, t, a: &str| run(r, t, &[&format!("why 1 {a}")]);
    assert!(why(&mut r, 0, "zoom").contains("priority 8"));
    // The dimmer can be in one too, though a part has that name.
    run(&mut r, 0, &["feature light dimmer shutter"]);
    // What is put in it follows on stage.
    run(&mut r, 0, &["feature optics zoom pan"]);
    assert!(why(&mut r, 9 * S, "pan").contains("priority 8"));
    let text = run(&mut r, 9 * S, &["time 1 optics 4"]);
    assert_eq!(text, "time set for optics in cue 1");
    assert_eq!(list(&open(&r.show()), 0)["priorities"]["optics"], 8);
    // One attribute goes before the group.
    run(&mut r, 9 * S, &["priority 3 1 pan"]);
    assert!(why(&mut r, 9 * S, "pan").contains("priority 3"));
    for wrong in [
        "feature",
        "feature zoom pan",
        "feature colour pan",
        "feature x nothing",
        "feature 1a tilt",
        "feature other zoom",
        "feature other off",
    ] {
        assert!(r.command(wrong, 9 * S).is_err(), "{wrong}");
    }
    run(&mut r, 9 * S, &["feature optics off"]);
    assert!(!r.show().contains("optics"));
    run(&mut r, 9 * S, &["undo"]);
    assert_eq!(list(&open(&r.show()), 0)["priorities"]["optics"], 8);
}

#[test]
fn a_list_has_its_time_to_fade_in() {
    let mut r = two();
    run(&mut r, 0, &["fadein 4 2", "g 2"]);
    assert_eq!(dimmer(&mut r, 2 * S), 25);
    assert_eq!(dimmer(&mut r, 4 * S), 51);
    let mut again = open(&r.show());
    assert_eq!(list(&again, 1)["fade_in"], 4.0);
    assert!(run(&mut again, 0, &["lists"]).contains("fade in 4 s"));
    run(&mut again, 0, &["fadein off 2"]);
    assert!(!again.show().contains("fade_us"));
    for wrong in ["fadein", "fadein x", "fadein 4 9"] {
        assert!(again.command(wrong, 0).is_err(), "{wrong}");
    }
}

#[test]
fn faders_have_curves() {
    let mut r = open("[]");
    let lines = [
        "f all",
        "dimmer 100",
        "cyan 100",
        "store 1",
        "clear",
        "time 1 0",
        "g",
        "curve late 0 0 50 0 100 100",
        "fader late 1",
        "fader linear 1 colour",
        "level 75 1",
    ];
    run(&mut r, 0, &lines);
    let cyan = |r: &mut Runner, t| run(r, t, &["why 1 cyan"]);
    assert_eq!(dimmer(&mut r, 9 * S), 127);
    assert!(
        cyan(&mut r, 9 * S).contains("75%"),
        "{}",
        cyan(&mut r, 9 * S)
    );
    let text = run(&mut r, 9 * S, &["curves"]);
    assert_eq!(
        text,
        "always there: linear, slow, fast, smooth, full\nlate: 0 0, 50 0, 100 100"
    );
    assert!(run(&mut r, 9 * S, &["lists"]).contains("dimmer by late on the fader"));
    let again = open(&r.show());
    assert_eq!(list(&again, 0)["faders"]["dimmer"], "late");
    // Another shape for it is there at once for the list.
    run(&mut r, 9 * S, &["curve late 0 0 100 20"]);
    assert_eq!(dimmer(&mut r, 19 * S), 38);
    run(&mut r, 19 * S, &["curve late off"]);
    assert_eq!(dimmer(&mut r, 29 * S), 191);
    run(&mut r, 29 * S, &["fader off 1 colour", "fader off 1"]);
    assert!(!r.show().contains("faders"));
    for wrong in [
        "curve",
        "curve x 0 0",
        "curve x 0 0 100",
        "curve x 50 0 20 100",
        "curve x 0 0 101 100",
        "curve linear 0 0 100 100",
        "curve linear off",
        "fader nothing 1",
        "fader off 1",
        "fader linear 9",
        "fader linear 1 nothing",
    ] {
        assert!(r.command(wrong, 29 * S).is_err(), "{wrong}");
    }
    let bad = r#"{"curves":{"x":[[5,0],[5,1]]}}"#;
    assert!(Show::loads(bad).is_err());
}

/// The parts of the first cue in the state.
fn parts(r: &Runner) -> Value {
    r.view(0).unwrap()["cues"][0]["parts"].clone()
}

fn part(number: u8, time: [f64; 3], values: usize) -> Value {
    serde_json::json!({ "number": number, "time": time, "values": values })
}

/// Cue 1 in 2 s with unit 1 at full and zoomed, and unit 2 at half.
fn to_split() -> Runner {
    let mut r = open("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "zoom 40"]);
    run(&mut r, 0, &["f 2", "dimmer 50", "store 1", "clear"]);
    run(&mut r, 0, &["time 1 2"]);
    r
}

#[test]
fn a_cue_has_parts_with_their_own_times() {
    let mut r = to_split();
    assert_eq!(parts(&r), serde_json::json!([]));
    let reply = run(&mut r, 0, &["cuepart 1 1 dimmer for 1 thru 2"]);
    assert_eq!(reply, "part 1 of cue 1 has got 2 values");
    run(&mut r, 0, &["cuepart 1 2 for 1"]);
    // A new part has the time of the cue, and takes what another had.
    let two_s = [2.0, 2.0, 0.0];
    let both = serde_json::json!([part(1, two_s, 1), part(2, two_s, 2)]);
    assert_eq!(parts(&r), both);
    run(&mut r, 0, &["cuepart 1 1 time 4", "cuepart 1 2 time 6 8 1"]);
    run(&mut r, 0, &["cuepart 1 2 time 5"]);
    let both = serde_json::json!([part(1, [4.0, 4.0, 0.0], 1), part(2, [5.0, 5.0, 1.0], 2)]);
    assert_eq!(parts(&r), both);
    let text = run(&mut r, 0, &["list"]);
    let line = "part 1 with 1 values up 4 s, down 4 s, delay 0 s";
    assert!(text.contains(line), "{text}");

    // Saved and opened, and it plays by the time of the part.
    let show = r.show();
    let mut again = open(&show);
    assert_eq!(again.show(), show);
    assert_eq!(parts(&again), both);
    run(&mut again, 0, &["g"]);
    assert_eq!(dimmer(&mut again, S), 0);
    assert_eq!(dimmer(&mut again, 6 * S), 255);

    // Removed, the values go by the time of the cue again.
    let reply = run(&mut r, 0, &["cuepart 1 2 off"]);
    assert_eq!(reply, "part 2 of cue 1 is gone");
    assert_eq!(parts(&r), serde_json::json!([part(1, [4.0, 4.0, 0.0], 1)]));
    let mut without = open(&r.show());
    run(&mut without, 0, &["g"]);
    assert_eq!(dimmer(&mut without, 2 * S), 255);

    // Each is one step to undo.
    run(&mut r, 0, &["undo"]);
    assert_eq!(parts(&r), both);
    run(&mut r, 0, &["undo", "undo", "undo"]);
    let first = serde_json::json!([part(1, two_s, 1), part(2, two_s, 2)]);
    assert_eq!(parts(&r), first);
    run(&mut r, 0, &["undo"]);
    assert_eq!(parts(&r), serde_json::json!([part(1, two_s, 2)]));
    run(&mut r, 0, &["undo"]);
    assert_eq!(parts(&r), serde_json::json!([]));
    assert!(!r.show().contains("parts"));
}

#[test]
fn a_part_is_of_what_the_cue_sets() {
    let mut r = to_split();
    run(&mut r, 0, &["f 1", "dimmer 20", "store 2", "clear"]);
    let show = r.show();
    for wrong in [
        // Not set by the cue, though it goes on into it.
        "cuepart 2 1 for 2",
        "cuepart 2 1 position for 1",
        "cuepart 1 1 for 3",
        "cuepart 1 1 nothing for 1",
        "cuepart 3 1 for 1",
        "cuepart 1 0 for 1",
        "cuepart 1 100 for 1",
        "cuepart 1 1 for",
        "cuepart 1 1",
        "cuepart 1 1 time 4",
        "cuepart 1 1 time",
        "cuepart 1 1 off",
    ] {
        assert!(r.command(wrong, 0).is_err(), "{wrong}");
    }
    assert_eq!(r.show(), show);
    assert_eq!(parts(&r), serde_json::json!([]));
    // What the cue lets go of is set by it too, and so is an effect.
    run(&mut r, 0, &["in 2 dimmer release for 2"]);
    let reply = run(&mut r, 0, &["cuepart 2 1 for 2"]);
    assert_eq!(reply, "part 1 of cue 2 has got 1 values");
    run(&mut r, 0, &["f 1", "wave dimmer 100", "store 3", "clear"]);
    let reply = run(&mut r, 0, &["cuepart 3 1 dimmer for 1"]);
    assert!(reply.ends_with("1 effects"), "{reply}");
    assert_eq!(r.view(0).unwrap()["cues"][2]["parts"][0]["values"], 1);
}

#[test]
fn a_part_of_a_cue_without_a_time_has_that_of_the_desk() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 3 * S).unwrap();
    run(&mut r, 0, &["f 1", "dimmer 100", "store 1", "clear"]);
    // On stage, a part changes nothing by itself.
    run(&mut r, 0, &["g"]);
    run(&mut r, 9 * S, &["cuepart 1 1 for 1"]);
    assert_eq!(dimmer(&mut r, 9 * S), 255);
    let now = &r.view(9 * S).unwrap()["cues"][0]["parts"];
    assert_eq!(*now, serde_json::json!([part(1, [3.0, 3.0, 0.0], 1)]));
}
