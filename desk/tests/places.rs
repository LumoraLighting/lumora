//! Where lamps hang and what they can be aimed at, in the show file.

use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::{Place, Point, Show};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};
use serde_json::{json, Value};

/// A third and `0.1 + 0.2` have no short form, so they show that nothing is rounded.
fn hung() -> Place {
    Place {
        x: -3.5,
        y: 1.0 / 3.0,
        z: 6.0,
        rx: 180.0,
        ry: -0.1,
        rz: 0.1 + 0.2,
    }
}

fn with(x: f64) -> Value {
    json!({ "x": x, "y": 0.0, "z": 0.0, "rx": 0.0, "ry": 0.0, "rz": 0.0 })
}

fn file(places: Value) -> String {
    json!({ "cues": [], "groups": {}, "presets": {}, "places": places }).to_string()
}

fn open(show: &str) -> Runner {
    let rig = Rig {
        units: Units::new(),
        types: Types::new(),
    };
    Runner::open(rig, show, 0).unwrap()
}

#[test]
fn places_are_saved_and_opened() {
    let mut show = Show::default();
    show.set_place("unit-1", Some(hung())).unwrap();
    let text = show.dumps();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        saved["places"],
        json!({ "unit-1": {
            "x": -3.5, "y": 1.0 / 3.0, "z": 6.0,
            "rx": 180.0, "ry": -0.1, "rz": 0.1 + 0.2,
        }})
    );
    let opened = Show::loads(&text).unwrap();
    assert_eq!(opened.place("unit-1"), Some(hung()));
    assert_eq!(opened.place("unit-2"), None);
    assert_eq!(opened, show);
    assert_eq!(opened.dumps(), text);
}

#[test]
fn a_show_without_places_stays_as_it_is() {
    let old = r#"{"cues":[],"groups":{},"presets":{}}"#;
    let mut show = Show::loads(old).unwrap();
    assert_eq!(show.place("unit-1"), None);
    assert!(!show.dumps().contains("places"));
    // Also one that had a place and lost it.
    let before = show.dumps();
    show.set_place("unit-1", Some(hung())).unwrap();
    show.set_place("unit-1", None).unwrap();
    assert_eq!(show.dumps(), before);
}

#[test]
fn minus_zero_is_zero() {
    let mut show = Show::default();
    let place = Place {
        x: -0.0,
        rz: -0.0,
        ..Place::default()
    };
    show.set_place("unit-1", Some(place)).unwrap();
    assert!(!show.dumps().contains("-0.0"));
    let opened = Show::loads(&file(json!({ "unit-1": with(-0.0) }))).unwrap();
    assert!(!opened.dumps().contains("-0.0"));
}

#[test]
fn wrong_values_are_refused() {
    let mut show = Show::default();
    show.set_place("unit-1", Some(hung())).unwrap();
    let fields: [fn(&mut Place) -> &mut f64; 6] = [
        |p| &mut p.x,
        |p| &mut p.y,
        |p| &mut p.z,
        |p| &mut p.rx,
        |p| &mut p.ry,
        |p| &mut p.rz,
    ];
    for (i, field) in fields.iter().enumerate() {
        let most = if i < 3 { 1000.0 } else { 360.0 };
        for sign in [1.0, -1.0] {
            let mut place = Place::default();
            *field(&mut place) = sign * most;
            show.set_place("unit-2", Some(place)).unwrap();
            for wrong in [sign * (most + 0.001), sign * f64::INFINITY, f64::NAN] {
                *field(&mut place) = wrong;
                let before = show.clone();
                assert!(show.set_place("unit-1", Some(place)).is_err(), "{place:?}");
                assert_eq!(show, before);
            }
        }
    }
}

#[test]
fn a_file_with_wrong_places_does_not_open() {
    assert!(Show::loads(&file(json!({ "unit-1": with(1000.0) }))).is_ok());
    let mut turned = with(0.0);
    turned["ry"] = json!(361);
    let mut more = with(0.0);
    more["w"] = json!(0);
    let mut less = with(0.0);
    less.as_object_mut().unwrap().remove("rz");
    let mut word = with(0.0);
    word["x"] = json!("1");
    let mut nothing = with(0.0);
    nothing["x"] = Value::Null;
    for wrong in [with(1000.5), turned, more, less, word, nothing] {
        let e = Show::loads(&file(json!({ "unit-1": wrong }))).unwrap_err();
        assert!(e.starts_with("places: "), "{e}");
    }
    let huge = file(json!({ "unit-1": with(7.0) })).replace("7.0", "1e999");
    assert!(Show::loads(&huge).is_err());
}

#[test]
fn a_new_show_with_the_same_lamps_keeps_the_places() {
    let mut show = Show::default();
    show.set_place("unit-1", Some(hung())).unwrap();
    let r = open(&show.dumps());
    let same = Show::loads(&r.blank(true).dumps()).unwrap();
    assert_eq!(same.place("unit-1"), Some(hung()));
    assert_eq!(r.blank(false).place("unit-1"), None);
}

#[test]
fn a_change_of_places_is_unsaved_and_can_be_undone() {
    let mut r = open("[]");
    let mut show = r.snapshot();
    show.set_place("unit-1", Some(hung())).unwrap();
    r.recover(&show.dumps(), 0).unwrap();
    assert!(!r.is_saved());
    assert!(matches!(r.command("undo", 0), Ok(Reply::Text(_))));
    assert!(r.is_saved());
    assert!(matches!(r.command("redo", 0), Ok(Reply::Text(_))));
    assert!(!r.is_saved());
    assert!(r.show().contains("\"places\""));
}

/// Six moving lights, and a bar with cells as unit 7.
fn patched() -> Runner {
    let load = |text| Profile::loads(text).unwrap();
    let types = Types::from([
        (
            "ltx".to_string(),
            load(include_str!("../../profiles/robe-iforte-ltx-mode-1.json")),
        ),
        (
            "bar".to_string(),
            load(include_str!("../../profiles/generic-bar-8-rgb.json")),
        ),
    ]);
    let rig = Rig {
        units: Units::new(),
        types,
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    run(&mut r, "patch 1 thru 6 ltx 1.1");
    run(&mut r, "patch 7 bar 2.1");
    r
}

fn run(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

/// `place` of each unit in the state, by its number.
fn state(r: &Runner) -> Vec<Value> {
    let view = r.view(0).unwrap();
    let units = view["units"].as_array().unwrap();
    units.iter().map(|u| u["place"].clone()).collect()
}

fn at(x: f64, y: f64, z: f64, rx: f64, ry: f64, rz: f64) -> Value {
    json!({ "x": x, "y": y, "z": z, "rx": rx, "ry": ry, "rz": rz })
}

/// The x of each unit that has a place.
fn across(r: &Runner) -> Vec<Option<f64>> {
    state(r).iter().map(|p| p["x"].as_f64()).collect()
}

#[test]
fn units_are_placed_with_a_spread() {
    let mut r = patched();
    assert_eq!(state(&r), vec![Value::Null; 7]);
    assert_eq!(
        run(&mut r, "place 1 thru 4 -3 thru 3 -1,5 6"),
        "4 units placed"
    );
    let all = state(&r);
    for (i, x) in [-3.0, -1.0, 1.0, 3.0].into_iter().enumerate() {
        assert_eq!(all[i], at(x, -1.5, 6.0, 0.0, 0.0, 0.0));
    }
    assert_eq!(all[4..], vec![Value::Null; 3]);
    // In the order that they are given, also back and with a list.
    run(&mut r, "place 4 thru 1 0 thru 3 0 0");
    assert_eq!(
        across(&r)[..4],
        [Some(3.0), Some(2.0), Some(1.0), Some(0.0)]
    );
    run(&mut r, "place 5, 2 + 6 10 thru -10 0 0");
    let x = across(&r);
    assert_eq!((x[4], x[1], x[5]), (Some(10.0), Some(0.0), Some(-10.0)));
    // One unit has the first.
    run(&mut r, "place 3 2.5 thru 9 0 4");
    assert_eq!(across(&r)[2], Some(2.5));
    // A group, by its name, and all.
    run(&mut r, "f 6 5");
    run(&mut r, "group Truss 2");
    run(&mut r, "place Truss 2 1 thru 2 0 0");
    assert_eq!(across(&r)[4..6], [Some(2.0), Some(1.0)]);
    assert_eq!(run(&mut r, "place all 0 0 8"), "7 units placed");
}

#[test]
fn a_cell_hangs_where_its_unit_does() {
    let mut r = patched();
    assert_eq!(run(&mut r, "place 7.1 thru 7.4 1 2 3"), "1 units placed");
    assert_eq!(state(&r)[6], at(1.0, 2.0, 3.0, 0.0, 0.0, 0.0));
    run(&mut r, "place 7.2 off");
    assert_eq!(state(&r)[6], Value::Null);
}

#[test]
fn turn_keeps_the_place_and_place_keeps_the_angles() {
    let mut r = patched();
    run(&mut r, "place 1 thru 3 -2 thru 2 1 6");
    assert_eq!(
        run(&mut r, "turn 1 thru 3 180 -45,5 -10 thru 10"),
        "3 units turned"
    );
    assert_eq!(state(&r)[0], at(-2.0, 1.0, 6.0, 180.0, -45.5, -10.0));
    assert_eq!(state(&r)[2], at(2.0, 1.0, 6.0, 180.0, -45.5, 10.0));
    run(&mut r, "place 1 0 0 0");
    assert_eq!(state(&r)[0], at(0.0, 0.0, 0.0, 180.0, -45.5, -10.0));
}

#[test]
fn what_cannot_be_changes_nothing() {
    let mut r = patched();
    run(&mut r, "place 1 thru 2 0 0 6");
    let (before, show) = (state(&r), r.show());
    for line in [
        "place 1 thru 2 0 0 1001",
        "place 1 thru 2 -1001 thru 0 0 0",
        // Also the end that one unit does not get.
        "place 1 0 thru 5000 0 0",
        "place 1 0 0 nan",
        "place 1 0 0 high",
        "place 1 0 0",
        "place 1 thru 4 0 0",
        "place 0 0 6",
        "place 9 0 0 6",
        "place none 0 0 6",
        "place off",
        "place 9 off",
        "turn 1 0 0 361",
        "turn 1 off",
        // Unit 3 has no place to keep.
        "turn 1 thru 3 0 0 90",
    ] {
        assert!(r.command(line, 0).is_err(), "{line}");
        assert_eq!(
            (state(&r), r.show()),
            (before.clone(), show.clone()),
            "{line}"
        );
    }
    assert_eq!(
        r.command("turn 3 0 0 90", 0).unwrap_err(),
        "unit 3 has no place. Say first where it hangs, for example place 3 0 0 6"
    );
}

#[test]
fn a_forgotten_number_after_a_list_of_units_is_refused() {
    let mut r = patched();
    run(&mut r, "place all 0 0 6");
    let show = r.show();
    for (line, end) in [
        ("place 3, 1 thru 4 5 6", "3,"),
        ("place 1 thru 4, 6 0 6", "4,"),
        ("place 1 thru 4 + 6 0 6", "+"),
        ("turn 1 thru 4, 6 0 90", "4,"),
        ("turn 1 thru 4 + 6 0 90", "+"),
    ] {
        assert_eq!(
            r.command(line, 0).unwrap_err(),
            format!("the units end in {end}, so a unit or one of the three numbers is missing"),
            "{line}"
        );
        assert_eq!(r.show(), show, "{line}");
    }
    // With all three, a list is as before.
    assert_eq!(run(&mut r, "place 1, 3 + 5 0 0 7"), "3 units placed");
}

#[test]
fn off_takes_both_away_and_each_change_is_one_step() {
    let mut r = patched();
    run(&mut r, "place 1 thru 3 0 thru 2 0 6");
    run(&mut r, "turn 1 thru 3 0 0 90");
    let hung = state(&r);
    assert_eq!(
        run(&mut r, "place 1 thru 3 off"),
        "3 units have no place now"
    );
    assert_eq!(state(&r), vec![Value::Null; 7]);
    assert!(!r.show().contains("\"places\""));
    run(&mut r, "undo");
    assert_eq!(state(&r), hung);
    run(&mut r, "undo");
    assert_eq!(state(&r)[2], at(2.0, 0.0, 6.0, 0.0, 0.0, 0.0));
    run(&mut r, "undo");
    assert_eq!(state(&r), vec![Value::Null; 7]);
    run(&mut r, "redo");
    run(&mut r, "redo");
    assert_eq!(state(&r), hung);
}

#[test]
fn unpatch_takes_the_place_away() {
    let mut r = patched();
    run(&mut r, "place 1 thru 2 0 thru 1 0 6");
    let hung = state(&r);
    run(&mut r, "unpatch 2");
    assert!(!r.show().contains("unit-2"));
    run(&mut r, "patch 2 ltx 3.1");
    assert_eq!(state(&r)[1], Value::Null);
    run(&mut r, "undo");
    run(&mut r, "undo");
    assert_eq!(state(&r), hung);
    // Moving it to another address does not take it down.
    run(&mut r, "patch 2 3.1");
    assert_eq!(state(&r), hung);
}

#[test]
fn a_macro_and_a_key_can_place_units() {
    let mut r = patched();
    run(&mut r, "record");
    run(&mut r, "place 1 1 2 3");
    run(&mut r, "macro Hang");
    run(&mut r, "key F5 place 1 off");
    let does = r.view(0).unwrap()["keys"].to_string();
    assert!(
        does.contains("Take away where units hang: place 1 off"),
        "{does}"
    );
    run(&mut r, "place 1 off");
    run(&mut r, "run Hang");
    assert_eq!(state(&r)[0], at(1.0, 2.0, 3.0, 0.0, 0.0, 0.0));
}

/// The show with cue 1 stored after these lines, with units 1 to 4 hung from
/// right to left.
fn stored(lines: &[&str]) -> String {
    let mut r = patched();
    run(&mut r, "place 1 thru 4 3 thru -3 0 6");
    for line in lines {
        run(&mut r, line);
    }
    run(&mut r, "store 1");
    r.show()
}

/// The selection, as the page gets it.
fn selected(r: &Runner) -> Value {
    r.view(0).unwrap()["selection"].clone()
}

#[test]
fn a_selection_is_sorted_along_each_axis_and_both_ways() {
    let mut r = patched();
    run(&mut r, "place 1 3 0 5");
    run(&mut r, "place 2 -1 2 6");
    run(&mut r, "place 3 2 1 4");
    run(&mut r, "place 4 -2 3 7");
    let show = r.show();
    for (line, order) in [
        ("sort x", [4, 2, 3, 1, 6, 5]),
        ("sort x down", [1, 3, 2, 4, 6, 5]),
        ("sort y", [1, 3, 2, 4, 6, 5]),
        ("sort y down", [4, 2, 3, 1, 6, 5]),
        ("sort z", [3, 1, 2, 4, 6, 5]),
        ("sort z down", [4, 2, 1, 3, 6, 5]),
    ] {
        // Units 6 and 5 have no place.
        run(&mut r, "f 6 1 2 5 3 4");
        assert_eq!(
            run(&mut r, line),
            format!("6 units {}", line.replace("sort", "sorted by"))
        );
        assert_eq!(selected(&r), json!(order), "{line}");
    }
    // It is the selection that changes, not the show.
    assert_eq!(r.show(), show);
}

#[test]
fn equal_places_keep_their_order_and_no_place_comes_last() {
    let mut r = patched();
    run(&mut r, "place 1, 3 1 0 0");
    run(&mut r, "place 2, 4 0 0 0");
    for (line, order) in [
        ("sort x", [4, 2, 3, 1, 6, 5]),
        ("sort x down", [3, 1, 4, 2, 6, 5]),
        ("sort y", [6, 3, 4, 1, 2, 5]),
    ] {
        run(&mut r, "f 6 3 4 1 2 5");
        if line == "sort y" {
            // All that have a place are at the same y.
            run(&mut r, "place 6 0 0 0");
        }
        run(&mut r, line);
        assert_eq!(selected(&r), json!(order), "{line}");
    }
}

#[test]
fn cells_are_sorted_by_where_their_unit_hangs() {
    let mut r = patched();
    run(&mut r, "place 1 3 0 0");
    run(&mut r, "place 7 -3 0 0");
    run(&mut r, "f 7.3 1 7.1 5 7.2");
    assert_eq!(run(&mut r, "sort x"), "2 units and 3 cells sorted by x");
    assert_eq!(selected(&r), json!(["7.3", "7.1", "7.2", 1, 5]));
    run(&mut r, "sort x down");
    assert_eq!(selected(&r), json!([1, "7.3", "7.1", "7.2", 5]));
    // At one place, or without one, they stay as they were selected.
    run(&mut r, "patch 8 bar 3.1");
    run(&mut r, "place 8 -3 0 0");
    for line in ["sort x", "sort x down"] {
        run(&mut r, "f 7.1 8.1 7.2 8.2");
        run(&mut r, line);
        assert_eq!(selected(&r), json!(["7.1", "8.1", "7.2", "8.2"]), "{line}");
    }
    run(&mut r, "f 7.1 8.1 1 7.2 8.2");
    run(&mut r, "sort x");
    assert_eq!(selected(&r), json!(["7.1", "8.1", "7.2", "8.2", 1]));
    run(&mut r, "place 7 thru 8 off");
    run(&mut r, "f 7.1 8.1 1 7.2 8.2");
    run(&mut r, "sort x");
    assert_eq!(selected(&r), json!([1, "7.1", "8.1", "7.2", "8.2"]));
}

#[test]
fn first_thru_last_follows_the_sorted_order() {
    let sorted = stored(&["f 1 thru 4", "sort x", "pan 0deg thru 90deg"]);
    assert_eq!(sorted, stored(&["f 4 3 2 1", "pan 0deg thru 90deg"]));
    assert_ne!(sorted, stored(&["f 1 thru 4", "pan 0deg thru 90deg"]));
}

#[test]
fn effects_follow_the_sorted_order() {
    let new = ["wave dimmer 100", "spread 100"];
    let fresh = stored(&["f 1 thru 4", "sort x", new[0], new[1]]);
    assert_eq!(fresh, stored(&["f 4 3 2 1", new[0], new[1]]));
    assert_ne!(fresh, stored(&["f 1 thru 4", new[0], new[1]]));
    // One that runs already takes the new order with spread.
    let running = stored(&["f 1 thru 4", new[0], new[1], "sort x", new[1]]);
    assert_eq!(running, fresh);
}

#[test]
fn a_sort_that_cannot_be_leaves_the_selection() {
    let mut r = patched();
    assert_eq!(
        r.command("sort x", 0).unwrap_err(),
        "select units first, for example f 1 thru 12"
    );
    run(&mut r, "place 1 thru 3 3 thru 1 0 0");
    run(&mut r, "f 1 thru 3");
    for line in ["sort", "sort w", "sort x up", "sort down", "sort x y"] {
        let e = r.command(line, 0).unwrap_err();
        assert!(e.starts_with("wrong use of sort"), "{line}: {e}");
        assert_eq!(selected(&r), json!([1, 2, 3]), "{line}");
    }
}

/// A show with one target, 2 `Lead singer`, in blue and with a tag.
fn aimed_at() -> (Show, String) {
    let mut show = Show::default();
    let point = Point {
        x: -3.5,
        y: 1.0 / 3.0,
        z: 0.1 + 0.2,
    };
    let id = show.set_target("2 Lead singer", point).unwrap();
    let marks = show.targets.marks(&id).unwrap();
    marks.colour = Some(3);
    marks.tag("Front").unwrap();
    (show, id)
}

#[test]
fn targets_are_saved_and_opened() {
    let (show, id) = aimed_at();
    let text = show.dumps();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        saved["targets"],
        json!({ "target-1": { "x": -3.5, "y": 1.0 / 3.0, "z": 0.1 + 0.2 } })
    );
    assert_eq!(
        saved["objects"]["targets"],
        json!({ "made": 1, "about": { "target-1": {
            "number": 2, "name": "Lead singer", "colour": 3, "tags": ["Front"],
        }}})
    );
    let opened = Show::loads(&text).unwrap();
    assert_eq!(opened.targets, show.targets);
    assert_eq!(opened.targets.find("lead singer"), Ok(id));
    assert_eq!(opened, show);
    assert_eq!(opened.dumps(), text);
}

#[test]
fn a_target_is_moved_by_its_name_or_number() {
    let (mut show, id) = aimed_at();
    let to = Point {
        x: 1.0,
        y: -0.0,
        z: 2.0,
    };
    for word in ["lead singer", "2"] {
        assert_eq!(show.set_target(word, to), Ok(id.clone()));
    }
    assert_eq!(show.targets.len(), 1);
    assert_eq!(show.targets.get(&id).unwrap().holds, to);
    assert!(!show.dumps().contains("-0.0"));
}

#[test]
fn a_wrong_point_changes_nothing() {
    let (mut show, _) = aimed_at();
    let before = show.clone();
    for wrong in [1000.001, -1000.001, f64::INFINITY, f64::NAN] {
        for axis in 0..3 {
            let mut at = [0.0; 3];
            at[axis] = wrong;
            let [x, y, z] = at;
            // Neither a new one, nor another name for the one that is there.
            for word in ["Drums", "2 Drums"] {
                assert!(show.set_target(word, Point { x, y, z }).is_err());
                assert_eq!(show, before);
            }
        }
    }
    let edge = Point {
        x: 1000.0,
        y: -1000.0,
        z: 0.0,
    };
    show.set_target("Drums", edge).unwrap();
}

#[test]
fn a_file_with_wrong_targets_does_not_open() {
    let good = json!({ "x": 0.0, "y": 0.0, "z": 0.0 });
    let file = |targets: Value, about: Value| {
        json!({
            "cues": [], "groups": {}, "presets": {}, "targets": targets,
            "objects": { "targets": { "made": 2, "about": about } },
        })
        .to_string()
    };
    let one = |point: Value| file(json!({ "target-1": point }), json!({}));
    assert!(Show::loads(&one(good.clone())).is_ok());
    for wrong in [
        json!({ "x": 1000.5, "y": 0, "z": 0 }),
        json!({ "x": 0, "y": 0 }),
        json!({ "x": 0, "y": 0, "z": 0, "rx": 0 }),
        json!({ "x": "1", "y": 0, "z": 0 }),
        json!({ "x": null, "y": 0, "z": 0 }),
    ] {
        let e = Show::loads(&one(wrong)).unwrap_err();
        assert!(e.starts_with("targets: "), "{e}");
    }
    let two = json!({ "target-1": good, "target-2": good });
    let about = |number: u64, name: &str| {
        json!({
            "target-1": { "number": 1, "name": "Drums" },
            "target-2": { "number": number, "name": name },
        })
    };
    assert!(Show::loads(&file(two.clone(), about(2, "Bass"))).is_ok());
    for (number, name) in [(1, "Bass"), (2, "drums"), (0, "Bass"), (2, "7")] {
        let wrong = file(two.clone(), about(number, name));
        assert!(Show::loads(&wrong).is_err(), "{number} {name}");
    }
    // A name for a target that is not there.
    let wrong = file(json!({ "target-1": good }), about(2, "Bass"));
    assert!(Show::loads(&wrong).is_err());
}

#[test]
fn a_show_without_targets_stays_as_it_is() {
    let old = r#"{"cues":[],"groups":{},"presets":{}}"#;
    let show = Show::loads(old).unwrap();
    assert!(show.targets.is_empty());
    assert!(!show.dumps().contains("targets"));
}

#[test]
fn a_deleted_target_is_kept_and_can_be_brought_back() {
    let (show, id) = aimed_at();
    let mut r = open(&show.dumps());
    let mut gone = r.snapshot();
    assert_eq!(gone.delete_target(&id), Ok("Lead singer".to_string()));
    assert!(gone.delete_target(&id).is_err());
    let text = gone.dumps();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(saved.get("targets"), None);
    assert_eq!(saved["deleted"][0]["kind"], "target");
    assert_eq!(Show::loads(&text).unwrap(), gone);
    r.recover(&text, 0).unwrap();
    assert!(r.snapshot().targets.is_empty());
    assert_eq!(run(&mut r, "deleted"), "1: target 2 Lead singer");
    assert_eq!(run(&mut r, "restore"), "target 2 Lead singer is back");
    assert_eq!(r.snapshot().targets, show.targets);
    assert!(r.snapshot().deleted.is_empty());
    // Each is one step.
    run(&mut r, "undo");
    assert!(r.snapshot().targets.is_empty());
    run(&mut r, "undo");
    assert_eq!(r.snapshot().targets, show.targets);
}

#[test]
fn a_target_that_comes_back_makes_room() {
    let (mut show, id) = aimed_at();
    show.delete_target(&id).unwrap();
    // Its number and name are taken now, and its id is not used again.
    let new = show.set_target("2 Lead singer", Point::default()).unwrap();
    assert_ne!(new, id);
    let mut r = open(&show.dumps());
    assert_eq!(run(&mut r, "restore"), "target 3 Lead singer 2 is back");
    assert!(r.snapshot().targets.get(&id).is_some());
}

#[test]
fn a_new_show_with_the_same_lamps_keeps_the_targets() {
    let (mut show, id) = aimed_at();
    let gone = show.set_target("Drums", Point::default()).unwrap();
    show.delete_target(&gone).unwrap();
    let r = open(&show.dumps());
    let mut same = Show::loads(&r.blank(true).dumps()).unwrap();
    assert_eq!(same.targets, show.targets);
    // As with groups, what was deleted stays behind, and its id is not used again.
    assert!(same.deleted.is_empty());
    let new = same.set_target("Bass", Point::default()).unwrap();
    assert!(new != id && new != gone);
    assert!(r.blank(false).targets.is_empty());
}

/// The phase that each unit, or each of its cells, gets for an attribute, by
/// what is stored of the programmer. 65536 is a cycle, and one that is a part
/// `p` of a cycle behind the first has `65536 * (1 - p)`.
fn phases(r: &mut Runner, attribute: &str) -> Vec<(u64, u64)> {
    run(r, "store 99");
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    run(r, "undo");
    let name = format!("{attribute}.phase");
    let changes = show["cues"][0]["changes"].as_array().unwrap();
    let of = changes.iter().filter(|c| c["attribute"] == name.as_str());
    let number = |c: &Value| c["fixture"].as_str().unwrap()["unit-".len()..].parse();
    let mut all: Vec<(u64, u64)> = of
        .map(|c| (number(c).unwrap(), c["value"].as_u64().unwrap()))
        .collect();
    all.sort_unstable();
    all
}

/// Units 1 to 4 with a wave on the dimmer, hung at these places.
fn waving(places: [&str; 4]) -> Runner {
    let mut r = patched();
    for (n, place) in places.iter().enumerate() {
        run(&mut r, &format!("place {} {place}", n + 1));
    }
    run(&mut r, "f 1 thru 4");
    run(&mut r, "wave dimmer 100");
    r
}

#[test]
fn a_spread_goes_by_where_units_hang_along_each_axis() {
    // 0, 1, 4 and 10 metres along: 0, .075, .3 and .75 of a cycle behind.
    let along = [(1, 0), (2, 60621), (3, 45876), (4, 16384)];
    // In another order than they are selected, and with other axes not equal.
    for (axis, places) in [
        ("x", ["-3 9 1", "-2 7 5", "1 5 2", "7 1 3"]),
        ("y", ["9 -3 1", "7 -2 5", "5 1 2", "1 7 3"]),
        ("z", ["9 1 -3", "7 5 -2", "5 2 1", "1 3 7"]),
    ] {
        let mut r = waving(places);
        let line = format!("spread 100 along {axis}");
        assert_eq!(
            run(&mut r, &line),
            format!("spread 100% on dimmer along {axis}")
        );
        assert_eq!(phases(&mut r, "dimmer"), along, "{axis}");
    }
    let mut r = waving(["10 0 0", "4 0 0", "1 0 0", "0 0 0"]);
    run(&mut r, "spread dimmer 50 along x");
    assert_eq!(
        phases(&mut r, "dimmer"),
        [(1, 40960), (2, 55706), (3, 63079), (4, 0)]
    );
}

#[test]
fn evenly_hung_units_spread_as_plain_spread_does() {
    let mut r = waving(["0 0 0", "1 0 0", "2 0 0", "3 0 0"]);
    run(&mut r, "spread 100");
    let plain = phases(&mut r, "dimmer");
    run(&mut r, "spread 0");
    run(&mut r, "spread 100 along x");
    assert_eq!(phases(&mut r, "dimmer"), plain);
}

#[test]
fn a_spread_goes_by_the_distance_from_a_point() {
    // 1, 2, 5 and 5 metres from 1 2 3: three places, so 0, 1/6, 2/3 and 2/3.
    let mut r = waving(["2 2 3", "1 0 3", "4 6 3", "1 2 -2"]);
    assert_eq!(
        run(&mut r, "spread 100 from 1 2 3"),
        "spread 100% on dimmer from 1 2 3"
    );
    assert_eq!(
        phases(&mut r, "dimmer"),
        [(1, 0), (2, 54614), (3, 21846), (4, 21846)]
    );
}

#[test]
fn units_within_a_millimetre_are_at_the_same_place() {
    let mut r = waving(["1 0 0", "1.0009 0 0", "1.001 0 0", "1.0021 0 0"]);
    run(&mut r, "spread 100 along x");
    assert_eq!(
        phases(&mut r, "dimmer"),
        [(1, 0), (2, 0), (3, 0), (4, 32768)]
    );
    // All at one place start together.
    run(&mut r, "spread 100 along y");
    assert_eq!(phases(&mut r, "dimmer"), [(1, 0), (2, 0), (3, 0), (4, 0)]);
}

#[test]
fn a_spread_by_place_gives_all_cells_of_a_unit_the_same() {
    let mut r = patched();
    run(&mut r, "patch 8 bar 3.1");
    run(&mut r, "place 7 5 0 0");
    run(&mut r, "place 8 -5 0 0");
    run(&mut r, "f 7 8");
    run(&mut r, "wave cyan 100");
    run(&mut r, "spread 100 along x");
    for cell in 1..=8 {
        let got = phases(&mut r, &format!("cyan.{cell}"));
        assert_eq!(got, [(7, 32768), (8, 0)], "{cell}");
    }
    // Also cells that are selected one by one.
    run(&mut r, "f 7.2 8.1 7.1");
    run(&mut r, "spread 50 along x");
    assert_eq!(phases(&mut r, "cyan.1"), [(7, 49152), (8, 0)]);
    // Cell 2 of unit 8 is not selected and keeps what it had.
    assert_eq!(phases(&mut r, "cyan.2"), [(7, 49152), (8, 0)]);
}

#[test]
fn pan_and_tilt_of_a_unit_stay_together_in_a_spread_by_place() {
    let mut r = patched();
    run(&mut r, "place 1 thru 3 0 thru 2 0 6");
    // Unit 1 has only pan, so the two attributes are not on the same units.
    run(&mut r, "f 1 thru 3");
    run(&mut r, "steps pan 10 -10");
    run(&mut r, "f 2 thru 3");
    run(&mut r, "steps tilt 10 -10");
    run(&mut r, "f 1 thru 3");
    run(&mut r, "spread 100 along x");
    let pan = phases(&mut r, "pan");
    assert_eq!(pan, [(1, 0), (2, 43691), (3, 21846)]);
    assert_eq!(phases(&mut r, "tilt"), pan[1..]);
    // One alone is changed alone, as with plain spread.
    run(&mut r, "spread pan 50 along x");
    assert_eq!(phases(&mut r, "tilt"), pan[1..]);
    assert_eq!(phases(&mut r, "pan"), [(1, 0), (2, 54614), (3, 43691)]);
}

#[test]
fn a_spread_by_place_is_one_step_to_undo() {
    let mut r = waving(["0 0 0", "1 0 0", "4 0 0", "10 0 0"]);
    let before = phases(&mut r, "dimmer");
    run(&mut r, "spread 100 along x");
    // Reading stores and undoes, so go back before it.
    run(&mut r, "undo");
    assert_eq!(phases(&mut r, "dimmer"), before);
    run(&mut r, "spread 100 along x");
    let after = phases(&mut r, "dimmer");
    assert_ne!(before, after);
    run(&mut r, "spread 50 along x");
    run(&mut r, "undo");
    assert_eq!(phases(&mut r, "dimmer"), after);
}

#[test]
fn a_spread_by_place_that_cannot_be_changes_nothing() {
    let mut r = waving(["0 0 0", "1 0 0", "4 0 0", "10 0 0"]);
    run(&mut r, "place 3 off");
    let before = phases(&mut r, "dimmer");
    for line in ["spread 100 along x", "spread dimmer 100 from 0 0 0"] {
        assert_eq!(
            r.command(line, 0).unwrap_err(),
            "unit 3 has no place. Say first where it hangs, for example place 3 0 0 6"
        );
    }
    // Also one that is selected and has no effect.
    run(&mut r, "f 1 thru 6");
    assert_eq!(
        r.command("spread 100 along x", 0).unwrap_err(),
        "units 3, 5, 6 have no place. Say first where they hang, for example place 3 0 0 6"
    );
    run(&mut r, "f 1 2");
    for line in [
        "spread -1 along x",
        "spread 1001 from 0 0 0",
        "spread 100 along w",
        "spread 100 along",
        "spread 100 from 0 0",
        "spread 100 from 0 0 1001",
        "spread along x",
        "spread pan 100 along x",
    ] {
        assert!(r.command(line, 0).is_err(), "{line}");
    }
    assert_eq!(phases(&mut r, "dimmer"), before);
}

#[test]
fn a_spread_by_place_is_named_and_recorded_as_other_actions() {
    let mut r = waving(["0 0 0", "1 0 0", "4 0 0", "10 0 0"]);
    run(&mut r, "key F5 spread 100 along x");
    run(&mut r, "key F6 spread dimmer 50 from 0 0 0");
    let keys = r.view(0).unwrap()["keys"].to_string();
    for does in [
        "Spread the effects by where units hang: spread 100 along x",
        "Spread the effects by the distance from a point: spread dimmer 50 from 0 0 0",
    ] {
        assert!(keys.contains(does), "{keys}");
    }
    // Of a value that is dragged, only the last is a step.
    run(&mut r, "record");
    for line in [
        "spread 10 along x",
        "spread 20 along x",
        "spread 30 from 0 0 0",
        "spread 40 from 0 0 0",
    ] {
        r.command_in(Some(1), line, 0).unwrap();
    }
    run(&mut r, "macro Fan");
    let macros = run(&mut r, "macros");
    for gone in ["spread 10", "spread 30"] {
        assert!(!macros.contains(gone), "{macros}");
    }
    for kept in ["spread 20 along x", "spread 40 from 0 0 0"] {
        assert!(macros.contains(kept), "{macros}");
    }
}

/// The spread that the page is told for the dimmer.
fn told(r: &Runner) -> Value {
    let view = r.view(0).unwrap();
    let all = view["attributes"].as_array().unwrap();
    let dimmer = all.iter().find(|a| a["name"] == "dimmer").unwrap();
    dimmer["effect"]["spread"].clone()
}

#[test]
fn the_percent_of_a_spread_by_place_is_told() {
    for places in [
        ["0 0 0", "1 0 0", "4 0 0", "10 0 0"],
        ["10 0 0", "4 0 0", "1 0 0", "0 0 0"],
        ["0 0 0", "0 0 0", "4 0 0", "10 0 0"],
        ["0 10 0", "0 4 0", "0 1 0", "0 0 0"],
    ] {
        let mut r = waving(places);
        let axis = if places[0] == "0 10 0" { "y" } else { "x" };
        for percent in [100.0, 50.0, 37.5] {
            run(&mut r, &format!("spread {percent} along {axis}"));
            assert_eq!(told(&r), json!(percent), "{places:?}");
        }
    }
}

#[test]
fn the_percent_of_a_plain_spread_is_told_as_before() {
    let mut r = waving(["10 0 0", "4 0 0", "1 0 0", "0 0 0"]);
    for percent in [0.0, 50.0, 100.0, 250.0] {
        run(&mut r, &format!("spread {percent}"));
        let got = told(&r).as_f64().unwrap();
        assert!((got - percent).abs() < 0.05, "{percent}: {got}");
    }
}

#[test]
fn a_spread_that_cannot_be_told_is_left_out() {
    let mut r = waving(["0 0 0", "1 0 0", "4 0 0", "10 0 0"]);
    run(&mut r, "spread 100 from 3 0 0");
    assert_eq!(told(&r), Value::Null);
}
