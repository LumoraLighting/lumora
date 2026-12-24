//! Where lamps hang, in the show file.

use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::{Place, Show};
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
