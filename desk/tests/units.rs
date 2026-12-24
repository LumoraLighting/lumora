//! Values in degrees and kelvin. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types};
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn wrong(r: &mut Runner, line: &str) -> String {
    r.command(line, 0).err().unwrap_or_else(|| panic!("{line}"))
}

/// Units 1 to 24 as they are, 25 that pans half as far, and 26 that does not
/// tell its angles.
fn desk() -> Runner {
    let load = |text: &str| Profile::loads(text).unwrap();
    let half = PROFILE.replace(r#""from": -270, "to": 270"#, r#""from": 135, "to": -135"#);
    let none = PROFILE.replace("\"physical\"", "\"old\"");
    let types = Types::from([
        ("unit".to_string(), load(PROFILE)),
        ("half".to_string(), load(&half)),
        ("none".to_string(), load(&none)),
    ]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    say(&mut r, "patch 25 half 7.1");
    say(&mut r, "patch 26 none 7.101");
    r
}

fn level(r: &Runner, unit: u64, attribute: &str) -> u64 {
    let view = r.why(&unit.to_string(), 0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    let found = all.find(|a| a["attribute"] == attribute).unwrap();
    found["output"].as_u64().unwrap()
}

fn shown(r: &Runner, attribute: &str) -> Value {
    let view = r.view(0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.find(|a| a["name"] == attribute).unwrap().clone()
}

#[test]
fn a_value_can_be_set_in_degrees_and_kelvin() {
    let mut r = desk();
    say(&mut r, "f 1");
    for (line, attribute, want) in [
        ("pan 0deg", "pan", 32768),
        ("pan 270°", "pan", 65535),
        ("pan -270 degrees", "pan", 0),
        ("pan 67,5deg", "pan", 40959),
        ("tilt -67.5DEG", "tilt", 16384),
        // From wide to narrow, and from cold to warm.
        ("zoom 52deg", "zoom", 0),
        ("zoom 3.5deg", "zoom", 65535),
        ("cto 6700K", "cto", 0),
        ("cto 4850 kelvin", "cto", 32768),
        ("cto 3000k", "cto", 65535),
        // As before.
        ("pan 50%", "pan", 32768),
        ("pan dmx 128", "pan", 32768),
    ] {
        say(&mut r, line);
        assert_eq!(level(&r, 1, attribute), want, "{line}");
    }
    say(&mut r, "pan 45deg");
    say(&mut r, "cto 4000K");
    assert!(say(&mut r, "why 1 pan").starts_with("pan 58.3%, 45°: set by hand (58.3%, 45°)"));
    assert!(say(&mut r, "why 1 cto").starts_with("cto 73%, 4000 K"));
    assert_eq!(
        shown(&r, "pan")["physical"],
        json!({"from": -270.0, "to": 270.0, "unit": "deg"})
    );
    assert_eq!(shown(&r, "dimmer")["physical"], Value::Null);
}

#[test]
fn each_type_gets_the_value_that_is_right_for_it() {
    let mut r = desk();
    say(&mut r, "f 1 25");
    say(&mut r, "pan 45deg");
    assert_eq!(level(&r, 1, "pan"), 38229);
    // The other way round, and half as far.
    assert_eq!(level(&r, 25, "pan"), 21845);
    // They do not share one scale, so a fader shows percent.
    assert_eq!(shown(&r, "pan")["physical"], Value::Null);
    say(&mut r, "pan -90 thru 90deg");
    assert_eq!((level(&r, 1, "pan"), level(&r, 25, "pan")), (21845, 10923));
    say(&mut r, "f 1 thru 3");
    say(&mut r, "pan -30deg thru 30deg");
    assert_eq!(level(&r, 2, "pan"), 32768);
    say(&mut r, "gobo_wheel dmx 10 thru 20");
    assert_eq!(level(&r, 2, "gobo_wheel"), 15 << 8);
}

#[test]
fn what_does_not_fit_changes_nothing() {
    let mut r = desk();
    say(&mut r, "f 1 25");
    say(&mut r, "pan 10deg");
    let before = (level(&r, 1, "pan"), level(&r, 25, "pan"));
    for (line, text) in [
        // One of them cannot.
        ("pan 200deg", "pan goes from -135° to 135° there, not 200°"),
        ("pan 0 thru 200deg", "not 200°"),
        ("pan 4000K", "what pan is in kelvin"),
        ("dimmer 20deg", "what dimmer is in degrees"),
        ("pan deg", "is not a number"),
        ("pan 1.2.3deg", "is not a number"),
        ("pan 10deg thru 20K", "not in the same unit"),
        ("pan -10", "not a number from 0 to 100"),
        ("pan 10m", "not a number from 0 to 100"),
        ("pan dmx 256", "not a DMX value"),
    ] {
        let error = wrong(&mut r, line);
        assert!(error.contains(text), "{line}: {error}");
    }
    assert_eq!((level(&r, 1, "pan"), level(&r, 25, "pan")), before);
    say(&mut r, "f 1 26");
    assert!(wrong(&mut r, "pan 10deg").contains("so use percent"));
    assert_eq!(shown(&r, "pan")["physical"], Value::Null);
    say(&mut r, "pan 10");
}
