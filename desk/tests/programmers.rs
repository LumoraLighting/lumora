//! Several programmers. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};
use serde_json::Value;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn load(show: &str) -> Runner {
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

fn of(r: &Runner, t: i64, attribute: &str) -> Value {
    let view = r.why("1", t).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.find(|a| a["attribute"] == attribute).unwrap().clone()
}

/// What goes out from unit 1, in percent.
fn out(r: &Runner, t: i64, attribute: &str) -> f64 {
    let level = of(r, t, attribute)["output"].as_f64().unwrap();
    (level / 65.535).round() / 10.0
}

/// What the page shows for the selection, and whether it is set by hand.
fn fader(r: &Runner, attribute: &str) -> (f64, bool) {
    let view = r.view(0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    let found = all.find(|a| a["name"] == attribute).unwrap();
    let level = found["value"].as_f64().unwrap();
    ((level / 65.535).round() / 10.0, found["programmer"] == true)
}

fn hands(r: &mut Runner) -> String {
    run(r, 0, &["programmers"])
}

/// Three versions of a scene, of which the last is on.
fn three() -> Runner {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1 2", "dimmer 100", "cyan 100", "programmer 1 Cold"],
    );
    run(
        &mut r,
        0,
        &["programmer copy 1 Warm", "cyan 0", "yellow 60"],
    );
    run(&mut r, 0, &["programmer copy Warm Dim", "dimmer 20"]);
    run(&mut r, 0, &["programmer only 3"]);
    r
}

#[test]
fn three_versions_of_a_scene_can_be_compared() {
    let mut r = three();
    assert_eq!(
        hands(&mut r),
        "programmer 1 Cold: paused, 4 values\nprogrammer 2 Warm: paused, 6 values\nprogrammer 3 Dim: on, 6 values, worked in"
    );
    assert_eq!((out(&r, 0, "dimmer"), out(&r, 0, "yellow")), (20.0, 60.0));
    assert_eq!(
        run(&mut r, 0, &["programmer only Cold 4"]),
        "only programmer 1 Cold is on"
    );
    let at = |r: &mut Runner, t| {
        r.tick(t).unwrap();
        (out(r, t, "dimmer"), out(r, t, "cyan"), out(r, t, "yellow"))
    };
    assert_eq!(at(&mut r, 0), (20.0, 0.0, 60.0));
    assert_eq!(at(&mut r, 2 * S), (60.0, 50.0, 30.0));
    let why = run(&mut r, 2 * S, &["why 1 yellow"]);
    assert!(why.contains("a programmer fades out"), "{why}");
    assert_eq!(at(&mut r, 4 * S), (100.0, 100.0, 0.0));
    assert_eq!(
        run(&mut r, 5 * S, &["programmer pause 1 2"]),
        "programmer 1 Cold is paused, and keeps its values"
    );
    assert_eq!(at(&mut r, 6 * S), (50.0, 50.0, 0.0));
    assert_eq!(at(&mut r, 7 * S), (0.0, 0.0, 0.0));
    // Undo is at once.
    run(&mut r, 7 * S, &["undo"]);
    assert_eq!(at(&mut r, 7 * S), (100.0, 100.0, 0.0));
}

#[test]
fn a_paused_one_can_be_worked_in_without_light() {
    let mut r = three();
    let reply = run(&mut r, 0, &["programmer 2", "dimmer 70"]);
    assert!(
        reply.ends_with("programmer 2 Warm is paused, so no lamp shows it"),
        "{reply}"
    );
    assert_eq!(out(&r, 0, "dimmer"), 20.0);
    assert_eq!(fader(&r, "dimmer"), (70.0, true));
    run(&mut r, 0, &["dimmer by -10"]);
    assert_eq!(fader(&r, "dimmer"), (60.0, true));
    // It can be stored, and only what it holds is.
    let reply = run(&mut r, 0, &["store 1"]);
    assert!(
        reply.contains("with 6 values. The programmer is paused"),
        "{reply}"
    );
    run(&mut r, 0, &["clear", "programmer pause 3", "time 1 0", "g"]);
    assert_eq!((out(&r, 0, "dimmer"), out(&r, 0, "yellow")), (60.0, 60.0));
    assert!(hands(&mut r).contains("programmer 1 Cold: paused, 4 values"));
}

#[test]
fn priority_and_activation_decide_not_the_editing_target() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "dimmer 10", "programmer 2", "dimmer 20"],
    );
    assert_eq!(out(&r, 0, "dimmer"), 20.0);
    run(&mut r, 0, &["programmer 1"]);
    assert_eq!(out(&r, 0, "dimmer"), 20.0);
    run(&mut r, 0, &["programmer on 1"]);
    assert_eq!(out(&r, 0, "dimmer"), 10.0);
    run(&mut r, 0, &["programmer priority 2 7"]);
    assert_eq!(out(&r, 0, "dimmer"), 20.0);
    let dimmer = of(&r, 0, "dimmer");
    let texts: Vec<&str> = dimmer["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        [
            "set by hand in programmer 2, priority 7",
            "set by hand in programmer 1"
        ]
    );
    // Off and on again changes who came last.
    run(
        &mut r,
        0,
        &["programmer priority 2 5", "programmer on 2", "programmer 3"],
    );
    assert_eq!(out(&r, 0, "dimmer"), 20.0);
    run(&mut r, 0, &["programmer pause 1", "programmer on 1"]);
    assert_eq!(out(&r, 0, "dimmer"), 10.0);
    // What one does not have comes from the other, also parts of effects.
    run(
        &mut r,
        0,
        &["cyan 30", "programmer 2", "wave dimmer 100", "speed 60"],
    );
    run(&mut r, 0, &["programmer 1", "speed 30"]);
    let view = r.view(0).unwrap();
    let found = view["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "dimmer")
        .unwrap()["effect"]
        .clone();
    assert_eq!(
        (&found["name"], &found["bpm"]),
        (&"wave".into(), &30.0.into())
    );
}

#[test]
fn they_are_saved_and_wait_when_the_show_is_opened() {
    let mut r = three();
    run(&mut r, 0, &["preset Look", "programmer priority Warm 8"]);
    assert!(!r.is_saved());
    r.saved();
    // Which is on is no change of the show, but what they hold is.
    run(&mut r, 0, &["programmer only 1"]);
    assert!(r.is_saved());
    let mut next = load(&r.show());
    assert!(next.is_saved());
    assert_eq!(out(&next, 0, "dimmer"), 0.0);
    assert_eq!(
        hands(&mut next),
        "programmer 1 Cold: paused, 4 values\nprogrammer 2 Warm: paused, 6 values, priority 8\nprogrammer 3 Dim: paused, 6 values\nprogrammer 4: on, empty, worked in".replace("6 values, priority 8", "priority 8, 6 values")
    );
    // One that is empty and has no name is not kept.
    run(&mut next, 0, &["programmer only 3"]);
    assert_eq!(out(&next, 0, "dimmer"), 20.0);
    assert!(!hands(&mut next).contains("programmer 4"));
    // A preset still changes what came from it.
    run(
        &mut next,
        0,
        &["programmer 4", "f 1 2", "dimmer 35", "preset Look"],
    );
    run(&mut next, 0, &["programmer 3"]);
    assert_eq!(fader(&next, "dimmer").0, 35.0);
    run(&mut next, 0, &["delete preset Look"]);
    assert!(load(&next.show()).is_saved());
}

#[test]
fn a_single_one_does_not_make_the_show_unsaved() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "dimmer 50"]);
    assert!(r.is_saved());
    // It is saved all the same.
    let mut next = load(&r.show());
    assert_eq!(
        hands(&mut next),
        "programmer 1: paused, 1 values\nprogrammer 2: on, empty, worked in"
    );
    run(&mut r, 0, &["clear"]);
    assert!(!r.show().contains("programmers"));
}

#[test]
fn deleting_and_undo() {
    let mut r = three();
    assert_eq!(
        run(&mut r, 0, &["programmer delete Dim"]),
        "programmer 3 Dim deleted"
    );
    assert_eq!(out(&r, 0, "dimmer"), 0.0);
    run(&mut r, 0, &["undo"]);
    assert_eq!(out(&r, 0, "dimmer"), 20.0);
    run(
        &mut r,
        0,
        &[
            "programmer delete 1",
            "programmer delete 2",
            "programmer delete 3",
        ],
    );
    assert_eq!(hands(&mut r), "programmer 1: on, empty, worked in");
    run(&mut r, 0, &["programmer delete 1", "dimmer 40"]);
    assert_eq!(out(&r, 0, "dimmer"), 40.0);
}

#[test]
fn what_does_not_fit_changes_nothing() {
    let mut r = three();
    let before = hands(&mut r);
    for (line, text) in [
        ("programmer", "wrong use of programmer"),
        ("programmer on", "wrong use of programmer"),
        ("programmer 0", "from 1 to 9999"),
        ("programmer 10000", "from 1 to 9999"),
        ("programmer Blue", "no programmer Blue"),
        ("programmer only 9", "no programmer 9"),
        ("programmer only 2 x", "x is not"),
        ("programmer only 2 -1", "-1 is not"),
        ("programmer priority 2 10", "from 1 to 9"),
        ("programmer copy 9", "no programmer 9"),
        ("programmer delete 9", "no programmer 9"),
    ] {
        let error = r.command(line, 0).unwrap_err();
        assert!(error.contains(text), "{line}: {error}");
    }
    assert_eq!(hands(&mut r), before);
    for bad in [
        r#"{"0":{"on":true,"priority":5,"since":1,"values":[]}}"#,
        r#"{"1":{"on":true,"priority":0,"since":1,"values":[]}}"#,
        r#"{"1":{"on":true,"priority":5,"since":1,"values":[["a","b",70000,null]]}}"#,
    ] {
        let show = format!(r#"{{"cues":[],"programmers":{bad}}}"#);
        assert!(
            Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err(),
            "{bad}"
        );
    }
}

/// Unit `number` in the picture of a programmer, or in the state.
fn unit(view: &Value, number: u64) -> &Value {
    let mut all = view["units"].as_array().unwrap().iter();
    all.find(|u| u["number"] == number).unwrap()
}

/// A level in percent.
fn level(view: &Value, number: u64, attribute: &str) -> f64 {
    let level = unit(view, number)["levels"][attribute].as_f64().unwrap();
    (level / 65.535).round() / 10.0
}

/// Two programmers that are paused, over a light from a third.
fn two() -> Runner {
    let mut r = load("[]");
    run(&mut r, 0, &["place 1 thru 2 0 thru 2 0 6"]);
    run(&mut r, 0, &["f 1 2", "dimmer 40", "yellow 20"]);
    run(
        &mut r,
        0,
        &[
            "programmer 2 Blue",
            "f 1",
            "dimmer 100",
            "cyan 80",
            "tilt 80",
        ],
    );
    run(&mut r, 0, &["programmer pause 2"]);
    run(&mut r, 0, &["programmer 3 Low", "f 1 2", "dimmer 10"]);
    run(&mut r, 0, &["programmer pause 3", "programmer 1"]);
    r
}

#[test]
fn two_programmers_give_two_pictures_and_change_nothing() {
    let mut r = two();
    r.tick(0).unwrap();
    let frames = r.frames().to_vec();
    let (state, show, revision) = (r.view(0).unwrap(), r.show(), r.revision());

    let blue = r.picture(2, 0).unwrap();
    let low = r.picture(3, 0).unwrap();
    assert_eq!(
        (&blue["name"], &low["name"]),
        (&"Blue".into(), &"Low".into())
    );
    // Only placed units are drawn.
    assert_eq!(blue["units"].as_array().unwrap().len(), 2);
    assert_eq!(
        (level(&blue, 1, "dimmer"), level(&blue, 1, "cyan")),
        (100.0, 80.0)
    );
    // What it does not hold is as it is now.
    assert_eq!(
        (level(&blue, 1, "yellow"), level(&blue, 2, "dimmer")),
        (20.0, 40.0)
    );
    assert_eq!(
        (level(&low, 1, "dimmer"), level(&low, 2, "dimmer")),
        (10.0, 10.0)
    );
    assert_ne!(unit(&blue, 1)["beam"], unit(&low, 1)["beam"]);
    assert_eq!(unit(&low, 1)["beam"], unit(&state, 1)["beam"]);

    r.tick(0).unwrap();
    assert_eq!(r.frames(), frames);
    assert_eq!(r.view(0).unwrap(), state);
    assert_eq!((r.show(), r.revision()), (show, revision));
    assert_eq!(r.picture(9, 0).unwrap_err(), "no programmer 9");
}

#[test]
fn a_picture_is_held_back_as_the_light_would_be() {
    let mut r = two();
    run(&mut r, 0, &["master 50"]);
    let blue = r.picture(2, 0).unwrap();
    assert_eq!(
        (level(&blue, 1, "dimmer"), level(&blue, 2, "dimmer")),
        (50.0, 20.0)
    );
    run(&mut r, 0, &["blackout on"]);
    let blue = r.picture(2, 0).unwrap();
    assert_eq!(
        (level(&blue, 1, "dimmer"), level(&blue, 1, "cyan")),
        (0.0, 80.0)
    );
}

#[test]
fn a_picture_has_presets_and_offsets_but_runs_no_effects() {
    let mut r = two();
    run(&mut r, 0, &["programmer 2", "f 1", "preset Look"]);
    run(
        &mut r,
        0,
        &["f 2", "offset dimmer 20", "wave cyan 100", "programmer 1"],
    );
    // The preset follows what is saved in it, also in a programmer.
    run(&mut r, 0, &["f 1", "dimmer 70", "preset Look", "clear"]);
    run(&mut r, 0, &["f 1 2", "dimmer 40"]);
    let blue = r.picture(2, 0).unwrap();
    assert_eq!(level(&blue, 1, "dimmer"), 70.0);
    assert_eq!(level(&blue, 2, "dimmer"), 60.0);
    assert_eq!(level(&blue, 2, "cyan"), 0.0);
    assert_eq!(blue["effects"], true);
    assert_eq!(r.picture(3, 0).unwrap()["effects"], false);
}

/// What the picture of a programmer has, and then what goes out when it is on.
fn drawn_and_sent(r: &mut Runner, t: i64, number: u64, attribute: &str) -> (Value, f64, f64) {
    r.tick(t).unwrap();
    let picture = r.picture(number, t).unwrap();
    let drawn = level(&picture, 1, attribute);
    run(r, t, &[&format!("programmer on {number} 0")]);
    r.tick(t).unwrap();
    let sent = out(r, t, attribute);
    run(r, t, &[&format!("programmer pause {number} 0")]);
    r.tick(t).unwrap();
    (picture, drawn, sent)
}

#[test]
fn an_offset_goes_on_top_of_a_running_effect_on_pan() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["place 1 0 0 6", "f 1", "wave pan 40", "speed 60"],
    );
    run(&mut r, 0, &["store 1", "clear", "time 1 0", "g"]);
    run(&mut r, 0, &["programmer 2", "f 1", "offset pan 10"]);
    run(&mut r, 0, &["programmer pause 2 0", "programmer 1"]);
    let mut seen = Vec::new();
    for tenths in [1, 3, 6, 9] {
        let (picture, drawn, sent) = drawn_and_sent(&mut r, tenths * S / 10, 2, "pan");
        assert!((drawn - sent).abs() <= 0.1, "{drawn} {sent}");
        assert_eq!(picture["still"], false);
        seen.push(sent);
    }
    // It does move.
    assert!(
        seen.windows(2).any(|w| (w[0] - w[1]).abs() > 5.0),
        "{seen:?}"
    );
    // Also under a value of the programmer.
    run(&mut r, S, &["programmer 2", "pan 55", "programmer 1"]);
    let (_, drawn, sent) = drawn_and_sent(&mut r, 13 * S / 10, 2, "pan");
    assert!((drawn - sent).abs() <= 0.1, "{drawn} {sent}");
}

#[test]
fn a_picture_says_when_it_leaves_a_running_effect_out() {
    let mut r = load("[]");
    run(&mut r, 0, &["place 1 0 0 6", "f 1", "dimmer 20"]);
    run(&mut r, 0, &["wave dimmer 60", "speed 60"]);
    run(&mut r, 0, &["store 1", "clear", "time 1 0", "g"]);
    run(&mut r, 0, &["programmer 2", "f 1", "offset dimmer 10"]);
    run(&mut r, 0, &["programmer pause 2 0", "programmer 3", "f 1"]);
    run(&mut r, 0, &["cyan 50", "programmer 1"]);
    r.tick(S / 2).unwrap();
    let picture = r.picture(2, S / 2).unwrap();
    assert_eq!(picture["still"], true);
    assert_eq!(level(&picture, 1, "dimmer"), 30.0);
    // What it does not touch moves as before, and nothing is left out.
    let other = r.picture(3, S / 2).unwrap();
    assert_eq!(other["still"], false);
    assert_eq!(level(&other, 1, "dimmer"), out(&r, S / 2, "dimmer"));
}

#[test]
fn saving_keeps_which_show_is_open_and_opening_another_does_not() {
    let mut r = two();
    let opened = r.view(0).unwrap()["opened"].clone();
    // As `save NAME` does.
    r.set_id("another-name.json");
    r.saved();
    assert_eq!(r.view(0).unwrap()["opened"], opened);
    let next = load(&r.show());
    r.change_show(next, "another.json", 0).unwrap();
    assert_ne!(r.view(0).unwrap()["opened"], opened);
}

#[test]
fn ten_programmers_remember_selections_without_changing_the_light() {
    let mut r = load("[]");
    for number in 1..=10 {
        let selection = if number % 2 == 0 { "f 2" } else { "f 1" };
        let name = format!("programmer {number} Look {number}");
        let dimmer = format!("dimmer {}", number * 5);
        run(&mut r, 0, &[&name, selection, &dimmer]);
    }
    let before = r.view(0).unwrap();
    let actual = (out(&r, 0, "dimmer"), of(&r, 0, "dimmer")["sources"].clone());
    for number in (1..=10).rev() {
        run(&mut r, 0, &[&format!("programmer {number}")]);
        let view = r.view(0).unwrap();
        assert_eq!(
            view["selection"],
            serde_json::json!([if number % 2 == 0 { 2 } else { 1 }])
        );
        assert_eq!(view["programmers"].as_array().unwrap().len(), 10);
        assert_eq!(
            (out(&r, 0, "dimmer"), of(&r, 0, "dimmer")["sources"].clone()),
            actual
        );
    }
    assert_eq!(before["programmers"].as_array().unwrap().len(), 10);
    let reopened = load(&r.show());
    let saved = reopened.view(0).unwrap();
    assert_eq!(
        saved["programmers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["name"].is_string() && h["on"] == false)
            .count(),
        10
    );
}
