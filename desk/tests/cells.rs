//! LED bars: units with several cells.

use std::collections::BTreeMap;

use lumora_desk::runner::{Reply, Runner};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Units};
use serde_json::{json, Value};

fn types() -> BTreeMap<String, Profile> {
    let load = |t: &str| Profile::loads(t).unwrap();
    // Two cells with their own dimmer channels, and one for the whole.
    let duo = json!({
        "manufacturer": "Test", "model": "Duo", "mode": "m", "channels": 5,
        "attributes": [
            {"name": "dimmer", "coarse": 1, "default": 0},
            {"name": "dimmer.1", "coarse": 2, "default": 65535},
            {"name": "white.1", "coarse": 3, "default": 0},
            {"name": "dimmer.2", "coarse": 4, "default": 65535},
            {"name": "white.2", "coarse": 5, "default": 0},
        ],
    });
    BTreeMap::from([
        (
            "bar".into(),
            load(include_str!("../../profiles/generic-bar-8-rgb.json")),
        ),
        (
            "rgb".into(),
            load(include_str!("../../profiles/generic-rgb.json")),
        ),
        ("duo".into(), load(&duo.to_string())),
    ])
}

fn open(show: &str) -> Result<Runner, String> {
    let rig = Rig {
        units: Units::new(),
        types: types(),
    };
    Runner::open(rig, show, 0)
}

/// Bar 1 at channel 1, wash 2 at 25 and duo 3 at 28.
fn rig() -> Runner {
    let mut r = open("[]").unwrap();
    for line in ["patch 1 bar 1.1", "patch 2 rgb 1.25", "patch 3 duo 1.28"] {
        say(&mut r, line);
    }
    r
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(t)) => t,
        other => panic!("{line}: {other:?}"),
    }
}

fn fail(r: &mut Runner, line: &str) -> String {
    r.command(line, 0).unwrap_err()
}

fn dmx(r: &mut Runner, at_us: i64) -> Vec<u8> {
    r.tick(at_us).unwrap();
    r.frames()[0][..32].to_vec()
}

/// The red of the eight cells of the bar.
fn reds(r: &mut Runner, at_us: i64) -> Vec<u8> {
    dmx(r, at_us)[..24].iter().step_by(3).copied().collect()
}

#[test]
fn a_unit_sets_all_its_cells() {
    let mut r = rig();
    assert_eq!(say(&mut r, "f 1 2"), "2 units selected");
    assert_eq!(say(&mut r, "dimmer 100"), "dimmer 100 on 2 units");
    assert_eq!(say(&mut r, "cyan 100"), "cyan 100 on 1 units and 8 cells");
    assert_eq!(dmx(&mut r, 0)[..27], [0, 255, 255].repeat(9));
    // From one end of the bar to the other.
    say(&mut r, "f 1");
    say(&mut r, "cyan 100 thru 0");
    let reds = reds(&mut r, 0);
    assert_eq!((reds[0], reds[7]), (0, 255));
    assert!(reds.windows(2).all(|w| w[0] < w[1]), "{reds:?}");
    // The master works on the bar.
    say(&mut r, "blackout");
    assert_eq!(dmx(&mut r, 0)[..24], [0; 24]);
}

#[test]
fn a_master_holds_a_bar_back_once_and_can_be_over_one_cell() {
    let mut r = rig();
    for line in [
        "f 1",
        "dimmer 100",
        "cells",
        "dimmer 100",
        "submaster House",
        "master 1 50",
    ] {
        say(&mut r, line);
    }
    assert!(reds(&mut r, 0).iter().all(|v| (126..=128).contains(v)));
    say(&mut r, "scope 1 add unit 1.2");
    say(&mut r, "master 1 0");
    assert_eq!(reds(&mut r, 0), [255, 0, 255, 255, 255, 255, 255, 255]);
    say(&mut r, "scope 1 add unit 1");
    assert_eq!(reds(&mut r, 0), [0; 8]);
}

#[test]
fn cells_are_selected_by_number() {
    let mut r = rig();
    say(&mut r, "f 1");
    say(&mut r, "dimmer 100");
    assert_eq!(say(&mut r, "f 1.7 thru 1.8"), "2 cells selected");
    assert_eq!(say(&mut r, "dimmer 0"), "dimmer 0 on 2 cells");
    assert_eq!(reds(&mut r, 0), [255, 255, 255, 255, 255, 255, 0, 0]);
    // Backwards, across units, and a unit among cells.
    assert_eq!(
        say(&mut r, "f 3.1 thru 1.7, 2"),
        "1 units and 3 cells selected"
    );
    let view = r.view(0).unwrap();
    assert_eq!(view["selection"], json!(["3.1", "1.8", "1.7", 2]));
    assert_eq!(view["units"][0]["cells"][7]["selected"], true);
    assert_eq!(view["units"][0]["cells"][7]["levels"]["dimmer"], 0);
    assert_eq!(view["units"][0]["cells"][0]["levels"]["dimmer"], 65535);
    assert_eq!(view["units"][1]["cells"], json!([]));
    assert_eq!(say(&mut r, "f 1 3"), "2 units selected");
    assert_eq!(say(&mut r, "cells"), "10 cells selected");
    // A name is one fader, whatever cell it is in.
    let view = r.view(0).unwrap();
    let names = view["attributes"].as_array().unwrap().iter();
    let names: Vec<&str> = names.map(|a| a["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["cyan", "dimmer", "magenta", "white", "yellow"]);

    assert!(fail(&mut r, "f 1.9").contains("no such cell"));
    assert!(fail(&mut r, "f 2.1").contains("no such cell"));
    assert!(fail(&mut r, "f 1.x").contains("not a unit number"));
    assert!(fail(&mut r, "f 1.1 thru 8").contains("both ends"));
    say(&mut r, "f 2");
    assert!(fail(&mut r, "cells").contains("no cells"));
    // The wash part of a cell selection is not there.
    say(&mut r, "f 1.1");
    assert!(fail(&mut r, "white 50").contains("no white"));
}

#[test]
fn effects_run_along_the_cells() {
    let mut r = rig();
    say(&mut r, "f 1");
    say(&mut r, "dimmer 100");
    say(&mut r, "cells");
    say(&mut r, "dimmer 0");
    assert_eq!(
        say(&mut r, "chase dimmer 100"),
        "chase on dimmer of 8 cells, 30 BPM"
    );
    say(&mut r, "speed 60");
    // One cell at a time, a second for the round.
    for i in 0..8 {
        let mut want = [0; 8];
        want[i] = 255;
        assert_eq!(reds(&mut r, i as i64 * 125_000 + 60_000), want, "{i}");
    }
    let effect = |r: &Runner| {
        let view = r.view(1_000_000).unwrap();
        let list = view["attributes"].as_array().unwrap().clone();
        list.into_iter().find(|a| a["name"] == "dimmer").unwrap()["effect"].clone()
    };
    let shown = effect(&r);
    assert_eq!(
        (&shown["name"], &shown["bpm"]),
        (&json!("chase"), &json!(60.0))
    );
    assert_eq!(shown["spread"].as_f64().unwrap().round(), 100.0);
    // Stopped from the whole unit, and only in some cells.
    r.command("f 1.1 thru 1.7", 1_000_000).unwrap();
    r.command("stop", 1_000_000).unwrap();
    assert_eq!(effect(&r), Value::Null);
    r.command("f 1", 1_000_000).unwrap();
    r.command("stop dimmer", 1_000_000).unwrap();
    assert_eq!(reds(&mut r, 1_900_000), [0; 8]);
    // An attribute that is only in the cells runs along the bar at once.
    r.command("wave cyan 100", 1_900_000).unwrap();
    assert!(r.command("circle 10", 1_900_000).is_err());
}

#[test]
fn cues_groups_and_presets_know_cells() {
    let mut r = rig();
    say(&mut r, "f 1.1 thru 1.4");
    assert_eq!(say(&mut r, "group left"), "group left has 4 cells");
    say(&mut r, "f 2");
    say(&mut r, "group wash");
    say(&mut r, "f 1");
    // The same colour on all cells is a colour for everything.
    say(&mut r, "magenta 100");
    say(&mut r, "preset green as universal");
    say(&mut r, "clear");
    say(&mut r, "f 1 2 3");
    assert_eq!(say(&mut r, "use green"), "green on 2 of 3 units");
    say(&mut r, "dimmer 100");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    say(&mut r, "f left");
    // A pattern stays in its cells.
    say(&mut r, "yellow 100 thru 0");
    say(&mut r, "preset pattern");
    say(&mut r, "clear");
    say(&mut r, "f 1 2");
    assert_eq!(say(&mut r, "use pattern"), "pattern on 1 of 2 units");
    say(&mut r, "clear");
    say(&mut r, "f 1.4 1.5");
    assert_eq!(say(&mut r, "use pattern"), "pattern on 1 of 2 cells");
    say(&mut r, "clear");
    say(&mut r, "c 1");
    assert_eq!(dmx(&mut r, 0)[..27], [255, 0, 255].repeat(9));
    // Changing the preset changes the cells in the cue.
    say(&mut r, "f 2");
    say(&mut r, "magenta 0");
    say(&mut r, "preset green");
    say(&mut r, "clear");
    assert_eq!(dmx(&mut r, 0)[..27], [255; 27]);
    // One cell apart from the others.
    say(&mut r, "f 1.2");
    say(&mut r, "magenta 100");
    say(&mut r, "preset green");
    say(&mut r, "clear");
    assert_eq!(
        dmx(&mut r, 0)[..9],
        [255, 255, 255, 255, 0, 255, 255, 255, 255]
    );

    let show = r.show();
    let mut again = open(&show).unwrap();
    assert_eq!(again.show(), show);
    say(&mut again, "c 1");
    assert_eq!(dmx(&mut again, 0), dmx(&mut r, 0));
    assert_eq!(say(&mut again, "f left"), "4 cells selected");
    // The cells go with the unit.
    say(&mut again, "unpatch 1");
    assert_eq!(say(&mut again, "groups"), "2 wash: 2");
    assert_eq!(again.view(0).unwrap()["selection"], json!([]));
    say(&mut again, "undo");
    assert_eq!(
        say(&mut again, "groups"),
        "1 left: 1.1 1.2 1.3 1.4\n2 wash: 2"
    );
}

#[test]
fn a_dimmer_for_all_and_one_for_each() {
    let mut r = rig();
    say(&mut r, "f 3");
    say(&mut r, "white 100");
    assert_eq!(say(&mut r, "dimmer 100"), "dimmer 100 on 1 units");
    say(&mut r, "f 3.2");
    say(&mut r, "dimmer 0");
    assert_eq!(dmx(&mut r, 0)[27..], [255, 255, 255, 0, 255]);
    // The whole unit shows its own dimmer, and a cell its own.
    let level = |r: &Runner| {
        let view = r.view(0).unwrap();
        let list = view["attributes"].as_array().unwrap().clone();
        list.into_iter().find(|a| a["name"] == "dimmer").unwrap()["value"].clone()
    };
    assert_eq!(level(&r), 0);
    say(&mut r, "f 3");
    assert_eq!(level(&r), 65535);
}
