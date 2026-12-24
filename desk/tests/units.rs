//! Values in degrees and kelvin. Nothing is sent.

use lumora_desk::editor::Editor;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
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

/// A made-up profile with this manufacturer and model.
fn made_up(manufacturer: &str, model: &str, mode: &str) -> Profile {
    let text = PROFILE
        .replace(
            r#""manufacturer": "Robe""#,
            &format!(r#""manufacturer": "{manufacturer}""#),
        )
        .replace("Robin iForte LTX", model)
        .replace(r#""mode": ""#, &format!(r#""mode": "{mode} "#));
    Profile::loads(&text).unwrap()
}

/// [`desk`] with more types, and these lamps: 31 and 32 are a T1 and a T2 of
/// Robe.
fn lamps(show: &str) -> Runner {
    let load = |text: &str| Profile::loads(text).unwrap();
    let types = Types::from([("unit".to_string(), load(PROFILE))]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut r = Runner::open(rig, show, 0).unwrap();
    for (name, manufacturer, model, mode) in [
        ("t1", "Robe", "Robin T1 Profile", "1"),
        ("t1-mode-2", "Robe", "Robin T1 Profile", "2"),
        ("t2", "Robe", "Robin T2 Profile", "1"),
        ("t11", "Robe", "Robin T11 Profile", "1"),
        ("other-t1", "Acme", "Robin T1 Profile", "1"),
        ("my t1 lamp", "Acme", "Wash", "1"),
    ] {
        r.add_type(name, made_up(manufacturer, model, mode))
            .unwrap();
    }
    r
}

#[test]
fn t1_and_t2_of_robe_are_one_family_from_the_start() {
    let mut r = lamps("[]");
    assert_eq!(
        say(&mut r, "families"),
        "t1: Robe T\nt1-mode-2: Robe T\nt2: Robe T"
    );
    // Nothing is said in the show, so it is saved as before.
    assert!(!r.show().contains("families"));
}

#[test]
fn a_type_can_be_put_in_a_family_and_taken_out() {
    let mut r = lamps("[]");
    assert_eq!(say(&mut r, "family t2 off"), "t2 is in no family");
    assert_eq!(
        say(&mut r, "family other-t1 robe  t"),
        "other-t1 is in family Robe T"
    );
    assert_eq!(
        say(&mut r, "family my t1 lamp Big washes"),
        "my t1 lamp is in family Big washes"
    );
    say(&mut r, "family t11 Robe T");
    say(&mut r, "family t11 Off");
    let want = "my t1 lamp: Big washes\nother-t1: Robe T\nt1: Robe T\nt1-mode-2: Robe T";
    assert_eq!(say(&mut r, "families"), want);

    // After save and open, also before the types are back.
    let text = r.show();
    let mut r = lamps(&text);
    assert_eq!(say(&mut r, "families"), want);
    assert_eq!(r.show(), text);

    say(&mut r, "family t2 Robe T");
    assert!(say(&mut r, "families").contains("t2: Robe T"));
    say(&mut r, "undo");
    assert_eq!(say(&mut r, "families"), want);
    say(&mut r, "redo");
    assert!(say(&mut r, "families").contains("t2: Robe T"));

    assert!(wrong(&mut r, "family fly Robe T").starts_with("no type fly"));
    assert!(wrong(&mut r, "family t1").starts_with("wrong use of family"));
    let long = "a".repeat(61);
    assert!(wrong(&mut r, &format!("family t1 {long}")).contains("1 to 60"));
}

#[test]
fn a_type_that_is_gone_keeps_what_the_show_says() {
    let mut r = lamps("[]");
    say(&mut r, "family t11 Robe T");
    let text = r.show();
    let load = |text: &str| Profile::loads(text).unwrap();
    let types = Types::from([("unit".to_string(), load(PROFILE))]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut r = Runner::open(rig, &text, 0).unwrap();
    assert_eq!(say(&mut r, "families"), "t11: Robe T (no such type now)");
    say(&mut r, "family t11 off");
    assert!(say(&mut r, "families").starts_with("no type is in a family"));
}

#[test]
fn the_family_of_a_unit_can_be_asked() {
    let load = |text: &str| Profile::loads(text).unwrap();
    let t1 = made_up("Robe", "Robin T1 Profile", "1");
    let types = Types::from([("unit".to_string(), load(PROFILE)), ("t1".to_string(), t1)]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "t1", types).unwrap();
    let id = rig.units[&1].fixture.clone();
    let editor = Editor::new(rig, Show::default());
    assert_eq!(editor.family("t1"), Some("Robe T"));
    assert_eq!(editor.family_of(&id), Some("Robe T"));
    assert_eq!(editor.family("unit"), None);
    assert_eq!(editor.family_of("nothing"), None);
}

#[test]
fn robe_is_known_as_its_files_write_it() {
    let load = |text: &str| Profile::loads(text).unwrap();
    for (manufacturer, family) in [
        ("Robe", Some("Robe T")),
        ("Robe Lighting", Some("Robe T")),
        ("ROBE LIGHTING S.R.O.", Some("Robe T")),
        ("Robe Lights", None),
        ("Robe Lighting Copies", None),
        ("Robert", None),
    ] {
        let t1 = made_up(manufacturer, "Robin T1 Profile", "1");
        let types = Types::from([("unit".to_string(), load(PROFILE)), ("t1".to_string(), t1)]);
        let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
        let editor = Editor::new(rig, Show::default());
        assert_eq!(editor.family("t1"), family, "{manufacturer}");
    }
}
