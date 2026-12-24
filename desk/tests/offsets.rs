//! Offsets that lie on top of values, and changes from what a value is now.
//! Nothing is sent.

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

fn of(r: &Runner, t: i64, unit: u64, attribute: &str) -> Value {
    let view = r.why(&unit.to_string(), t).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.find(|a| a["attribute"] == attribute).unwrap().clone()
}

/// What goes out, in percent.
fn out(r: &Runner, t: i64, unit: u64, attribute: &str) -> f64 {
    let level = of(r, t, unit, attribute)["output"].as_f64().unwrap();
    (level / 65.535).round() / 10.0
}

fn shown(r: &Runner, attribute: &str) -> Value {
    let view = r.view(0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.find(|a| a["name"] == attribute).unwrap().clone()
}

#[test]
fn an_offset_is_kept_in_a_cue_and_follows_what_is_under_it() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1 2", "dimmer 50", "store 1"]);
    run(&mut r, 0, &["dimmer 70", "store 2", "clear"]);
    run(&mut r, 0, &["list 2 Accent", "f 1", "offset dimmer 20"]);
    assert_eq!(out(&r, 0, 1, "dimmer"), 20.0);
    run(&mut r, 0, &["store 1", "clear", "time 1 4", "list 1"]);
    run(&mut r, 0, &["time 1 0", "time 2 0", "g", "g 2"]);
    assert_eq!(out(&r, 2 * S, 1, "dimmer"), 60.0);
    assert_eq!(out(&r, 4 * S, 1, "dimmer"), 70.0);
    assert_eq!(out(&r, 4 * S, 2, "dimmer"), 50.0);
    run(&mut r, 4 * S, &["g"]);
    assert_eq!(out(&r, 4 * S, 1, "dimmer"), 90.0);
    let dimmer = of(&r, 4 * S, 1, "dimmer");
    assert_eq!(
        dimmer["then"][0],
        "an offset of +20%: cue 1 in list 2 Accent"
    );
    // The value is what it was, and a third list adds its own.
    assert_eq!(dimmer["sources"].as_array().unwrap().len(), 1);
    run(&mut r, 4 * S, &["list 3 Dip", "f 1", "offset dimmer -50"]);
    run(&mut r, 4 * S, &["store 1", "clear", "time 1 0", "g 3"]);
    assert_eq!(out(&r, 4 * S, 1, "dimmer"), 40.0);
    // It is the same after the show is opened again.
    let mut again = load(&r.show());
    run(&mut again, 0, &["g 3", "c 2 1"]);
    assert_eq!(out(&again, 0, 1, "dimmer"), 20.0);
}

#[test]
fn offsets_have_units_and_can_be_taken_away() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1 thru 3", "pan 45deg", "offset pan 10deg"]);
    let real = |r: &Runner, unit| {
        of(r, 0, unit, "pan")["output"].as_f64().unwrap() / 65535.0 * 540.0 - 270.0
    };
    assert!((real(&r, 1) - 55.0).abs() < 0.02);
    let text = run(&mut r, 0, &["why 1 pan"]);
    assert!(
        text.contains("an offset of +1.9%, +10°: set by hand"),
        "{text}"
    );
    // From wide to narrow, so wider is less.
    run(&mut r, 0, &["zoom 20deg", "offset zoom 5 deg"]);
    assert!(shown(&r, "zoom")["offset"].as_i64().unwrap() < 0);
    run(&mut r, 0, &["offset pan -10 thru 10"]);
    assert!((real(&r, 2) - 45.0).abs() < 0.02);
    let pan = shown(&r, "pan");
    assert_eq!(
        (&pan["offset_mixed"], &pan["offset_held"]),
        (&true.into(), &true.into())
    );
    assert_eq!(run(&mut r, 0, &["offset pan off"]), "no offset on pan");
    assert_eq!(shown(&r, "pan")["offset"], 0);
    assert_eq!(shown(&r, "pan")["offset_held"], false);
    // One in a cue is ended by the next cue.
    run(
        &mut r,
        0,
        &["store 1", "clear", "time 1 0", "g", "f 1", "offset off"],
    );
    assert_eq!(shown(&r, "zoom")["offset"], 0);
    run(&mut r, 0, &["store 2", "clear", "time 2 0", "g"]);
    assert_eq!(shown(&r, "zoom")["offset"], 0);
    run(&mut r, 0, &["f 2"]);
    assert_ne!(shown(&r, "zoom")["offset"], 0);
    // An effect on the same attribute is something else.
    run(&mut r, 0, &["wave zoom 50", "stop"]);
    assert_ne!(shown(&r, "zoom")["offset"], 0);
}

#[test]
fn presets_and_undo_know_offsets() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "offset dimmer 30", "preset Bump", "clear"],
    );
    run(&mut r, 0, &["f 2 3", "dimmer 10", "use Bump"]);
    assert_eq!(out(&r, 0, 3, "dimmer"), 40.0);
    run(&mut r, 0, &["undo"]);
    assert_eq!(out(&r, 0, 3, "dimmer"), 10.0);
}

#[test]
fn a_value_can_change_from_what_it_is_now() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "dimmer 50", "f 2", "dimmer 80", "f 1 2"],
    );
    run(&mut r, 0, &["store 1", "clear", "time 1 0", "g", "f 1 2"]);
    assert_eq!(
        run(&mut r, 0, &["dimmer by -10"]),
        "dimmer by -10 on 2 units"
    );
    assert_eq!(
        (out(&r, 0, 1, "dimmer"), out(&r, 0, 2, "dimmer")),
        (40.0, 70.0)
    );
    // Again and again, as far as it goes. An offset is not counted in.
    run(
        &mut r,
        0,
        &["offset dimmer 5", "dimmer by 40", "offset off"],
    );
    assert_eq!(
        (out(&r, 0, 1, "dimmer"), out(&r, 0, 2, "dimmer")),
        (80.0, 100.0)
    );
    run(&mut r, 0, &["undo", "undo"]);
    assert_eq!(out(&r, 0, 1, "dimmer"), 45.0 - 5.0 + 5.0);
    run(&mut r, 0, &["f 3", "pan by 45deg", "pan by -15 deg"]);
    let pan = of(&r, 0, 3, "pan")["output"].as_f64().unwrap() / 65535.0 * 540.0;
    assert!((pan - 300.0).abs() < 0.02, "{pan}");
    // Also in a macro.
    run(
        &mut r,
        0,
        &["record", "dimmer by 10", "macro Up", "run Up", "run Up"],
    );
    assert_eq!(out(&r, 0, 3, "dimmer"), 30.0);
}

#[test]
fn what_does_not_fit_changes_nothing() {
    let mut r = load("[]");
    let wrong = |r: &mut Runner, line: &str, text: &str| {
        let error = r.command(line, 0).err().unwrap_or_else(|| panic!("{line}"));
        assert!(error.contains(text), "{line}: {error}");
    };
    wrong(&mut r, "offset pan 10", "select units first");
    wrong(&mut r, "pan by 10", "select units first");
    run(&mut r, 0, &["f 1 2"]);
    let before = r.show();
    for (line, text) in [
        ("offset", "wrong use of offset"),
        ("offset pan", "wrong use of offset"),
        ("offset nothing 10", "no unit has nothing"),
        ("offset special_functions 10", "no unit has"),
        ("offset pan 101", "pan can change by 100% at most"),
        ("offset pan 600deg", "pan can change by 540° at most"),
        ("offset pan 10K", "what pan is in kelvin"),
        ("offset pan x", "x is not a number"),
        ("offset pan nan", "is not a number"),
        ("offset pan 1 2", "for example"),
        ("offset pan off", "no such offset"),
        ("offset off", "no such offset"),
        ("pan by", "for example"),
        ("pan by x", "x is not a number"),
        ("pan.offset 50", "pan.offset"),
        ("pan.offset by 5", "no unit has"),
    ] {
        wrong(&mut r, line, text);
    }
    assert_eq!(r.show(), before);
    assert_eq!(shown(&r, "pan")["programmer"], false);
}
