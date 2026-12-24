//! Values in degrees and kelvin. Nothing is sent.

use lumora_desk::editor::Editor;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::{Layers, PresetType, Shared, Show};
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

const BAR: &str = include_str!("../../profiles/generic-bar-8-rgb.json");
const RGB: &str = include_str!("../../profiles/generic-rgb.json");

/// A desk with T1 lamps at 31, 32, 33, 99, 100 and 101, T2 lamps at 34 and 35
/// that have no yellow, a T1 of another maker at 40, bars at 41 and 42 and
/// RGB lamps at 43 and 44. Units 1 to 24 have no family.
fn family_desk(show: &str) -> Runner {
    let load = |text: &str| Profile::loads(text).unwrap();
    let t2 = PROFILE.replace("\"yellow\"", "\"amber\"");
    let t2 = t2.replace("Robin iForte LTX", "Robin T2 Profile");
    let types = Types::from([
        ("unit".to_string(), load(PROFILE)),
        ("t1".to_string(), made_up("Robe", "Robin T1 Profile", "1")),
        ("t2".to_string(), load(&t2)),
        (
            "other".to_string(),
            made_up("Acme", "Robin T1 Profile", "1"),
        ),
        ("bar".to_string(), load(BAR)),
        ("rgb".to_string(), load(RGB)),
    ]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    Runner::open(rig, show, 0).unwrap()
}

fn patched() -> Runner {
    let mut r = family_desk("[]");
    for line in [
        "patch 31 t1 7.1",
        "patch 32 t1 7.101",
        "patch 33 t1 7.201",
        "patch 34 t2 7.301",
        "patch 35 t2 7.401",
        "patch 40 other 8.1",
        "patch 100 t1 8.101",
        "patch 99 t1 8.201",
        "patch 101 t1 8.301",
        "patch 41 bar 9.1",
        "patch 42 bar 9.101",
        "patch 43 rgb 9.201",
        "patch 44 rgb 9.301",
    ] {
        say(&mut r, line);
    }
    r
}

/// What a value of a percent is sent as.
fn sent(r: &mut Runner, percent: u64) -> u64 {
    say(r, "f 24");
    say(r, &format!("cyan {percent}"));
    let value = level(r, 24, "cyan");
    say(r, "clear");
    value
}

fn has(r: &Runner, unit: u64, attribute: &str) -> bool {
    let view = r.why(&unit.to_string(), 0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.any(|a| a["attribute"] == attribute)
}

/// The units that have a value of their own in any preset.
fn in_presets(r: &Runner) -> Vec<String> {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    let presets = show["presets"].as_object().unwrap().values();
    let levels = presets.flat_map(|p| p.as_object().unwrap().values());
    let units = levels.filter_map(Value::as_object);
    units.flat_map(|u| u.keys().cloned()).collect()
}

/// Preset Mix, made on the T1 lamps 31 and 32 with a colour each.
fn mix(r: &mut Runner) {
    say(r, "f 31");
    say(r, "cyan 10");
    say(r, "yellow 20");
    say(r, "pan 80");
    say(r, "f 32");
    say(r, "cyan 60");
    say(r, "yellow 70");
    say(r, "pan 90");
    say(r, "preset Mix");
    say(r, "clear");
}

#[test]
fn a_lamp_that_is_not_in_a_preset_takes_from_its_type_and_family() {
    let mut r = patched();
    let (ten, sixty) = (sent(&mut r, 10), sent(&mut r, 60));
    let twenty = sent(&mut r, 20);
    mix(&mut r);
    let shown = r.show();

    say(&mut r, "f 33 34 32");
    say(&mut r, "use Mix");
    assert_eq!(level(&r, 33, "cyan"), ten);
    assert_eq!(level(&r, 34, "cyan"), ten);
    // Its own value stays.
    assert_eq!(level(&r, 32, "cyan"), sixty);
    // Pan is where it was.
    assert_eq!(level(&r, 33, "pan"), 32768);
    assert_eq!(level(&r, 34, "pan"), 32768);
    // A T2 has no yellow.
    assert!(!has(&r, 34, "yellow"));
    assert_eq!(level(&r, 33, "yellow"), twenty);
    // Using it puts nothing into the preset.
    say(&mut r, "clear");
    assert_eq!(r.show(), shown);

    // No family, and then another family, with the same colour attributes.
    say(&mut r, "f 1 40");
    assert!(wrong(&mut r, "use Mix").contains("no values for the selected units"));
    say(&mut r, "family other Acme T");
    say(&mut r, "family unit Washes");
    assert!(wrong(&mut r, "use Mix").contains("no values for the selected units"));
}

#[test]
fn the_same_type_goes_before_the_family_and_the_lowest_number_first() {
    let mut r = patched();
    let (ten, thirty, fifty) = (sent(&mut r, 10), sent(&mut r, 30), sent(&mut r, 50));
    say(&mut r, "f 100");
    say(&mut r, "cyan 50");
    say(&mut r, "f 99");
    say(&mut r, "cyan 30");
    say(&mut r, "preset Blue");
    say(&mut r, "clear");
    // 99 is the lowest number, though its id comes after that of 100.
    say(&mut r, "f 101 35");
    say(&mut r, "use Blue");
    assert_eq!(level(&r, 101, "cyan"), thirty);
    assert_eq!(level(&r, 35, "cyan"), thirty);
    say(&mut r, "clear");

    say(&mut r, "f 34");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Blue");
    say(&mut r, "clear");
    say(&mut r, "f 101 35");
    say(&mut r, "use Blue");
    assert_eq!(level(&r, 101, "cyan"), thirty);
    assert_eq!(level(&r, 35, "cyan"), ten);
    assert_ne!(ten, fifty);
}

#[test]
fn cues_and_programmers_follow_what_was_taken() {
    let mut r = patched();
    let [ten, thirty, forty, fifty] = [10, 30, 40, 50].map(|p| sent(&mut r, p));
    mix(&mut r);
    say(&mut r, "f 33 34");
    say(&mut r, "use Mix");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    say(&mut r, "g");
    assert_eq!(level(&r, 34, "cyan"), ten);

    // The links are there after the show is opened again.
    let mut r = family_desk(&r.show());
    say(&mut r, "g");
    say(&mut r, "f 35");
    say(&mut r, "use Mix");
    say(&mut r, "f 31");
    say(&mut r, "cyan 30");
    say(&mut r, "preset Mix");
    // The programmer too, and it is not stored as a value of 35.
    assert_eq!(level(&r, 35, "cyan"), thirty);
    say(&mut r, "clear");
    assert_eq!(level(&r, 33, "cyan"), thirty);
    assert_eq!(level(&r, 34, "cyan"), thirty);

    // A preset that was deleted and is back has the cues again.
    say(&mut r, "delete preset Mix");
    say(&mut r, "restore");
    say(&mut r, "f 31");
    say(&mut r, "cyan 40");
    say(&mut r, "preset Mix");
    say(&mut r, "clear");
    assert_eq!(level(&r, 33, "cyan"), forty);
    assert_eq!(level(&r, 34, "cyan"), forty);
    let own = in_presets(&r);
    for unit in ["unit-33", "unit-34", "unit-35"] {
        assert!(!own.iter().any(|u| u == unit), "{own:?}");
    }

    // A value of its own goes first from then on.
    say(&mut r, "f 34");
    say(&mut r, "cyan 50");
    say(&mut r, "update preset");
    say(&mut r, "clear");
    assert_eq!(level(&r, 34, "cyan"), fifty);
    assert_eq!(level(&r, 33, "cyan"), forty);
}

#[test]
fn cells_take_from_cells_and_from_whole_units() {
    let mut r = patched();
    let [ten, sixty] = [10, 60].map(|p| sent(&mut r, p));
    say(&mut r, "f 41");
    say(&mut r, "cells");
    say(&mut r, "cyan 10 thru 60");
    say(&mut r, "preset Steps");
    say(&mut r, "clear");
    say(&mut r, "f 42");
    say(&mut r, "use Steps");
    assert_eq!(
        (level(&r, 42, "cyan.1"), level(&r, 42, "cyan.8")),
        (ten, sixty)
    );
    say(&mut r, "clear");

    // Another type takes nothing until it is in the family of the bar.
    say(&mut r, "f 43");
    say(&mut r, "cyan 60");
    say(&mut r, "f 44");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Red");
    say(&mut r, "clear");
    say(&mut r, "f 42");
    assert!(wrong(&mut r, "use Red").contains("no values"));
    say(&mut r, "family bar LEDs");
    say(&mut r, "family rgb LEDs");
    say(&mut r, "use Red");
    assert_eq!(
        (level(&r, 42, "cyan.1"), level(&r, 42, "cyan.8")),
        (sixty, sixty)
    );
}

/// A show with the presets Sel, Glob, Uni and Plain, and their ids. All but
/// Plain have the type that the name says.
fn typed() -> (String, [String; 4]) {
    let mut r = patched();
    say(&mut r, "f 31");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Sel");
    for (percent, name) in [(20, "Glob"), (30, "Uni"), (40, "Plain")] {
        say(&mut r, &format!("cyan {percent}"));
        say(&mut r, &format!("preset {name}"));
    }
    say(&mut r, "clear");
    let mut show = Show::loads(&r.show()).unwrap();
    let ids = ["Sel", "Glob", "Uni", "Plain"].map(|n| show.presets.find(n).unwrap());
    let types = [
        PresetType::Selective,
        PresetType::Global,
        PresetType::Universal,
    ];
    for (id, to) in ids.iter().zip(types) {
        show.set_preset_type(id, to).unwrap();
    }
    (show.dumps(), ids)
}

fn types_of(show: &str, ids: &[String; 4]) -> [PresetType; 4] {
    let show = Show::loads(show).unwrap();
    ids.each_ref().map(|id| show.preset_type(id))
}

const TYPES: [PresetType; 4] = [
    PresetType::Selective,
    PresetType::Global,
    PresetType::Universal,
    PresetType::ColourFamily,
];

#[test]
fn each_type_of_preset_is_saved_and_opened() {
    let (text, ids) = typed();
    let file: Value = serde_json::from_str(&text).unwrap();
    let [sel, glob, uni, _] = &ids;
    assert_eq!(
        file["preset_types"],
        json!({ sel: "selective", glob: "global", uni: "universal" })
    );
    assert_eq!(types_of(&text, &ids), TYPES);
    assert_eq!(family_desk(&text).show(), text);
    // Another name or number is the same preset.
    let mut r = family_desk(&text);
    say(&mut r, "name preset Sel Other");
    say(&mut r, "renumber preset 2 9");
    assert_eq!(types_of(&r.show(), &ids), TYPES);
}

#[test]
fn a_show_without_preset_types_has_colour_families() {
    let (text, ids) = typed();
    let mut file: Value = serde_json::from_str(&text).unwrap();
    file.as_object_mut().unwrap().remove("preset_types");
    let old = file.to_string();
    assert_eq!(types_of(&old, &ids), [PresetType::ColourFamily; 4]);
    assert!(!family_desk(&old).show().contains("preset_types"));

    // Nor is it saved when the last one is a colour family again.
    let mut show = Show::loads(&text).unwrap();
    for id in &ids {
        show.set_preset_type(id, PresetType::ColourFamily).unwrap();
    }
    assert!(!show.dumps().contains("preset_types"));
    assert!(show.set_preset_type("nothing", PresetType::Global).is_err());
}

#[test]
fn preset_types_that_do_not_fit_are_refused() {
    let (text, ids) = typed();
    let file: Value = serde_json::from_str(&text).unwrap();
    for word in [
        json!("local"),
        json!("Global"),
        json!("colour family"),
        json!("colourfamily"),
        json!(1),
        Value::Null,
    ] {
        let mut file = file.clone();
        file["preset_types"][&ids[0]] = word.clone();
        let error = Show::loads(&file.to_string()).unwrap_err();
        assert!(error.starts_with("preset_types:"), "{word}: {error}");
    }
    let mut file = file.clone();
    file["preset_types"]["preset-99"] = json!("global");
    assert_eq!(
        Show::loads(&file.to_string()).unwrap_err(),
        "preset_types: there is no preset preset-99"
    );
}

#[test]
fn a_deleted_preset_has_its_type_when_it_is_back() {
    let (text, ids) = typed();
    let mut r = family_desk(&text);
    for (name, at) in [("Sel", 0), ("Glob", 1), ("Uni", 2), ("Plain", 3)] {
        say(&mut r, &format!("delete preset {name}"));
        let gone = r.show();
        let file: Value = serde_json::from_str(&gone).unwrap();
        assert!(file["preset_types"].get(&ids[at]).is_none(), "{gone}");
        assert_eq!(types_of(&gone, &ids)[at], PresetType::ColourFamily);

        // Also after save and open.
        let mut again = family_desk(&gone);
        say(&mut again, "restore");
        assert_eq!(types_of(&again.show(), &ids), TYPES, "{name}");

        say(&mut r, "restore");
        assert_eq!(types_of(&r.show(), &ids), TYPES, "{name}");
    }

    say(&mut r, "delete preset Glob");
    say(&mut r, "undo");
    assert_eq!(types_of(&r.show(), &ids), TYPES);
    say(&mut r, "redo");
    assert_eq!(types_of(&r.show(), &ids)[1], PresetType::ColourFamily);
}

fn values(all: &[(&str, u16)]) -> Shared {
    all.iter().map(|(a, v)| (a.to_string(), *v)).collect()
}

/// Every kind of shared value, also for a cell.
fn layers() -> Layers {
    let one = |name: &str, all| [(name.to_string(), values(all))].into();
    Layers {
        types: one("unit", &[("cyan", 1), ("cyan.3", 2), ("dimmer.speed", 3)]),
        families: one("Robe T", &[("magenta", 4)]),
        universal: values(&[("yellow", 65535)]),
    }
}

/// The presets of [`typed`]: Sel has every kind of shared value, Glob an empty
/// entry and the others none.
fn layered() -> (String, [String; 4]) {
    let (text, ids) = typed();
    let mut show = Show::loads(&text).unwrap();
    show.set_preset_shared(&ids[0], Some(layers())).unwrap();
    show.set_preset_shared(&ids[1], Some(Layers::default()))
        .unwrap();
    (show.dumps(), ids)
}

fn layers_of(show: &str, ids: &[String; 4]) -> [Option<Layers>; 4] {
    let show = Show::loads(show).unwrap();
    ids.each_ref().map(|id| show.preset_shared(id).cloned())
}

#[test]
fn shared_values_of_presets_are_saved_and_opened() {
    let (text, ids) = layered();
    let file: Value = serde_json::from_str(&text).unwrap();
    let [sel, glob, ..] = &ids;
    assert_eq!(
        file["preset_shared"],
        json!({
            sel: {
                "types": { "unit": { "cyan": 1, "cyan.3": 2, "dimmer.speed": 3 } },
                "families": { "Robe T": { "magenta": 4 } },
                "universal": { "yellow": 65535 },
            },
            glob: {},
        })
    );
    let want = [Some(layers()), Some(Layers::default()), None, None];
    assert_eq!(layers_of(&text, &ids), want);
    assert_eq!(family_desk(&text).show(), text);
    // Another name or number is the same preset.
    let mut r = family_desk(&text);
    say(&mut r, "name preset Sel Other");
    say(&mut r, "renumber preset 2 9");
    assert_eq!(layers_of(&r.show(), &ids), want);
}

#[test]
fn a_show_without_shared_values_opens_as_before() {
    let (text, ids) = layered();
    let mut file: Value = serde_json::from_str(&text).unwrap();
    file.as_object_mut().unwrap().remove("preset_shared");
    let old = file.to_string();
    assert_eq!(layers_of(&old, &ids), [None, None, None, None]);
    assert!(!family_desk(&old).show().contains("preset_shared"));

    // Nor is it saved when no preset has layers any more.
    let mut show = Show::loads(&text).unwrap();
    for id in &ids {
        show.set_preset_shared(id, None).unwrap();
    }
    assert!(!show.dumps().contains("preset_shared"));
    assert!(show
        .set_preset_shared("nothing", Some(Layers::default()))
        .is_err());
}

#[test]
fn a_deleted_preset_has_its_shared_values_when_it_is_back() {
    let (text, ids) = layered();
    let want = layers_of(&text, &ids);
    let mut r = family_desk(&text);
    for (name, at) in [("Sel", 0), ("Glob", 1)] {
        say(&mut r, &format!("delete preset {name}"));
        let gone = r.show();
        let file: Value = serde_json::from_str(&gone).unwrap();
        assert!(file["preset_shared"].get(&ids[at]).is_none(), "{gone}");

        // Also after save and open.
        let mut again = family_desk(&gone);
        say(&mut again, "restore");
        assert_eq!(layers_of(&again.show(), &ids), want, "{name}");

        say(&mut r, "restore");
        assert_eq!(layers_of(&r.show(), &ids), want, "{name}");
    }

    // A new preset with the same name does not get them.
    say(&mut r, "delete preset Sel");
    say(&mut r, "f 31");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Sel");
    let show = Show::loads(&r.show()).unwrap();
    let new = show.presets.find("Sel").unwrap();
    assert_ne!(new, ids[0]);
    assert_eq!(show.preset_shared(&new), None);
}

#[test]
fn shared_values_that_do_not_fit_are_refused() {
    let (text, ids) = layered();
    let file: Value = serde_json::from_str(&text).unwrap();
    let mut show = Show::loads(&text).unwrap();
    for attribute in ["pan", "tilt", "pan.2", "tilt.offset"] {
        let shared = values(&[(attribute, 1)]);
        let named = |name: &str| [(name.to_string(), shared.clone())].into();
        for (kind, bad) in [
            (
                "types",
                Layers {
                    types: named("unit"),
                    ..Layers::default()
                },
            ),
            (
                "families",
                Layers {
                    families: named("Robe T"),
                    ..Layers::default()
                },
            ),
            (
                "universal",
                Layers {
                    universal: shared.clone(),
                    ..Layers::default()
                },
            ),
        ] {
            let error = show.set_preset_shared(&ids[0], Some(bad)).unwrap_err();
            assert!(error.contains(attribute), "{kind}: {error}");
        }
        let mut file = file.clone();
        file["preset_shared"][&ids[0]]["universal"][attribute] = json!(1);
        let error = Show::loads(&file.to_string()).unwrap_err();
        assert!(error.starts_with("preset_shared:"), "{error}");
    }
    // What was there stays.
    assert_eq!(show.preset_shared(&ids[0]), Some(&layers()));

    for wrong in [
        json!({ "universal": { "cyan": 65536 } }),
        json!({ "universal": { "cyan": -1 } }),
        json!({ "types": { "unit": 1 } }),
        json!({ "families": { "off": { "cyan": 1 } } }),
        json!({ "selective": {} }),
        Value::Null,
    ] {
        let mut file = file.clone();
        file["preset_shared"][&ids[0]] = wrong.clone();
        let error = Show::loads(&file.to_string()).unwrap_err();
        assert!(error.starts_with("preset_shared:"), "{wrong}: {error}");
    }
    let mut file = file.clone();
    file["preset_shared"]["preset-99"] = json!({});
    assert_eq!(
        Show::loads(&file.to_string()).unwrap_err(),
        "preset_shared: no preset preset-99"
    );
}

/// A show with the preset Mix, made with a cyan of its own on unit 31, and then
/// given these shared values.
fn shared_mix(layers: Layers) -> (Runner, String) {
    let mut r = patched();
    say(&mut r, "f 31");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Mix");
    say(&mut r, "clear");
    let (text, id) = with_layers(&own_only(&r.show()), layers);
    (family_desk(&text), id)
}

/// Keep what the presets have for all units as the value of unit 31 alone, as it
/// is in a preset that is recorded in layers.
fn own_only(show: &str) -> String {
    let mut file: Value = serde_json::from_str(show).unwrap();
    for preset in file["presets"].as_object_mut().unwrap().values_mut() {
        for level in preset.as_object_mut().unwrap().values_mut() {
            if level.is_u64() {
                *level = json!({ "unit-31": level.clone() });
            }
        }
    }
    file.to_string()
}

fn with_layers(show: &str, layers: Layers) -> (String, String) {
    let mut show = Show::loads(show).unwrap();
    let id = show.presets.find("Mix").unwrap();
    show.set_preset_shared(&id, Some(layers)).unwrap();
    (show.dumps(), id)
}

fn of(name: &str, all: &[(&str, u16)]) -> std::collections::BTreeMap<String, Shared> {
    [(name.to_string(), values(all))].into()
}

/// A cyan for the T1 lamps, one for their family and one for all.
fn each_layer(kind: u16, family: u16, universal: u16) -> Layers {
    Layers {
        types: of("t1", &[("cyan", kind)]),
        families: of("Robe T", &[("cyan", family)]),
        universal: values(&[("cyan", universal)]),
    }
}

/// What a value of the preset is on 31, 32, 34 and 40.
fn cyans(r: &Runner) -> [u64; 4] {
    [31, 32, 34, 40].map(|unit| level(r, unit, "cyan"))
}

#[test]
fn a_unit_takes_from_the_narrowest_layer_that_has_it() {
    let mut r = patched();
    let ten = sent(&mut r, 10);
    let (mut r, _) = shared_mix(each_layer(20000, 30000, 40000));
    // Its own, its type, its family and another family.
    say(&mut r, "f 31 32 34 40");
    say(&mut r, "use Mix");
    assert_eq!(cyans(&r), [ten, 20000, 30000, 40000]);

    // A universal and a selective value are in one preset.
    say(&mut r, "clear");
    say(&mut r, "f 31 1");
    say(&mut r, "use Mix");
    assert_eq!((level(&r, 31, "cyan"), level(&r, 1, "cyan")), (ten, 40000));
}

#[test]
fn a_unit_takes_nothing_from_another_and_only_what_its_type_has() {
    let layers = Layers {
        types: of("t2", &[("magenta", 20000)]),
        universal: values(&[("yellow", 40000)]),
        ..Layers::default()
    };
    let (mut r, _) = shared_mix(layers);
    // Only unit 31 has a cyan, and it is of the type of 32.
    say(&mut r, "f 32");
    assert_eq!(say(&mut r, "use Mix"), "Mix on 1 of 1 units");
    assert_eq!(level(&r, 32, "cyan"), 0);
    assert_eq!(level(&r, 32, "yellow"), 40000);
    // A T2 has no yellow, and magenta is in the values of its type.
    say(&mut r, "clear");
    say(&mut r, "f 34");
    say(&mut r, "use Mix");
    assert!(!has(&r, 34, "yellow"));
    assert_eq!(level(&r, 34, "magenta"), 20000);
}

#[test]
fn a_preset_with_only_shared_values_is_used_like_any_other() {
    let (r, id) = shared_mix(each_layer(20000, 30000, 40000));
    let mut file: Value = serde_json::from_str(&r.show()).unwrap();
    file["presets"][&id] = json!({});
    let mut r = family_desk(&file.to_string());
    assert!(say(&mut r, "presets").ends_with("Mix: cyan"));

    say(&mut r, "f 31 34 40");
    assert_eq!(say(&mut r, "use Mix"), "Mix on 3 of 3 units");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    assert!(say(&mut r, "uses preset Mix").contains("cue 1"));
    say(&mut r, "g");
    let want = [20000, 30000, 40000];
    assert_eq!([31, 34, 40].map(|u| level(&r, u, "cyan")), want);

    say(&mut r, "delete preset Mix");
    say(&mut r, "restore");
    assert!(say(&mut r, "uses preset Mix").contains("cue 1"));
}

#[test]
fn cues_follow_the_layers_and_get_no_values_of_their_own_from_them() {
    let mut r = patched();
    let ten = sent(&mut r, 10);
    let (mut r, id) = shared_mix(each_layer(20000, 30000, 40000));
    say(&mut r, "f 31 32 34 40");
    say(&mut r, "use Mix");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    let stored = r.show();
    let file: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(file["presets"][&id]["cyan"].as_object().unwrap().len(), 1);

    // The cues follow when the preset is saved again.
    let (changed, _) = with_layers(&stored, each_layer(21000, 31000, 41000));
    let mut r = family_desk(&changed);
    say(&mut r, "f 33");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Mix");
    say(&mut r, "clear");
    say(&mut r, "g");
    assert_eq!(cyans(&r), [ten, 21000, 31000, 41000]);

    // A cue that was away follows them when it is back.
    say(&mut r, "delete cue 1");
    let (changed, _) = with_layers(&r.show(), each_layer(22000, 32000, 42000));
    let mut r = family_desk(&changed);
    say(&mut r, "restore");
    say(&mut r, "g");
    assert_eq!(cyans(&r), [ten, 22000, 32000, 42000]);
}

#[test]
fn saving_and_updating_a_layered_preset_leaves_the_shared_values() {
    let layers = each_layer(20000, 30000, 40000);
    let mut r = patched();
    let [fifty, sixty] = [50, 60].map(|p| sent(&mut r, p));
    let (mut r, id) = shared_mix(layers.clone());
    let shared = |r: &Runner| Show::loads(&r.show()).unwrap().preset_shared(&id).cloned();
    say(&mut r, "f 32 34 40");
    say(&mut r, "use Mix");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    say(&mut r, "g");

    // One value is for that unit alone.
    say(&mut r, "f 33");
    say(&mut r, "cyan 50");
    say(&mut r, "preset Mix");
    say(&mut r, "clear");
    assert_eq!(shared(&r), Some(layers.clone()));
    say(&mut r, "f 33 32");
    say(&mut r, "use Mix");
    assert_eq!(level(&r, 32, "cyan"), 20000);
    assert_eq!(level(&r, 33, "cyan"), fifty);
    say(&mut r, "clear");

    say(&mut r, "f 34");
    say(&mut r, "cyan 60");
    say(&mut r, "update preset");
    say(&mut r, "clear");
    assert_eq!(shared(&r), Some(layers));
    assert_eq!(level(&r, 34, "cyan"), sixty);
    assert_eq!(level(&r, 32, "cyan"), 20000);
    assert_eq!(level(&r, 40, "cyan"), 40000);
    let file: Value = serde_json::from_str(&r.show()).unwrap();
    let own = file["presets"][&id]["cyan"].as_object().unwrap();
    let own: Vec<&String> = own.keys().collect();
    assert_eq!(own, ["unit-31", "unit-33", "unit-34"]);
}

#[test]
fn a_value_for_all_units_from_before_goes_after_the_layers() {
    let mut r = patched();
    let [ten, fifty] = [10, 50].map(|p| sent(&mut r, p));
    say(&mut r, "f 31");
    say(&mut r, "cyan 10");
    say(&mut r, "preset Mix");
    say(&mut r, "clear");
    let layers = Layers {
        types: of("t2", &[("cyan", 20000)]),
        ..Layers::default()
    };
    let (text, id) = with_layers(&r.show(), layers);
    let mut r = family_desk(&text);
    say(&mut r, "f 32 34");
    say(&mut r, "use Mix");
    assert_eq!((level(&r, 32, "cyan"), level(&r, 34, "cyan")), (ten, 20000));
    say(&mut r, "clear");

    // Saving another value leaves every other unit with what it had.
    say(&mut r, "f 33");
    say(&mut r, "cyan 50");
    say(&mut r, "preset Mix");
    say(&mut r, "clear");
    say(&mut r, "f 31 32 33 34");
    say(&mut r, "use Mix");
    let got = [31, 32, 33, 34].map(|u| level(&r, u, "cyan"));
    assert_eq!(got, [ten, ten, fifty, 20000]);
    let file: Value = serde_json::from_str(&r.show()).unwrap();
    assert_eq!(file["presets"][&id]["cyan"].get("unit-34"), None);
}

#[test]
fn a_narrower_layer_wins_for_a_cell() {
    let layers = Layers {
        types: of("bar", &[("cyan", 10000), ("cyan.2", 11000)]),
        families: of("LEDs", &[("cyan.3", 20000), ("magenta.3", 21000)]),
        universal: values(&[("cyan.4", 30000), ("magenta", 31000)]),
    };
    let (mut r, _) = shared_mix(layers);
    say(&mut r, "family bar LEDs");
    say(&mut r, "f 41");
    say(&mut r, "use Mix");
    for (attribute, want) in [
        ("cyan.1", 10000),
        ("cyan.2", 11000),
        ("cyan.3", 10000),
        ("cyan.4", 10000),
        ("magenta.3", 21000),
        ("magenta.4", 31000),
    ] {
        assert_eq!(level(&r, 41, attribute), want, "{attribute}");
    }
}

#[test]
fn unpatching_a_unit_leaves_the_shared_values() {
    let layers = each_layer(20000, 30000, 40000);
    let (mut r, id) = shared_mix(layers.clone());
    say(&mut r, "unpatch 31");
    let show = Show::loads(&r.show()).unwrap();
    assert_eq!(show.preset_shared(&id), Some(&layers));
    say(&mut r, "f 32");
    say(&mut r, "use Mix");
    assert_eq!(level(&r, 32, "cyan"), 20000);
}

/// The show opens as it was saved, and as it is.
fn opens_as_saved(r: &Runner) {
    let text = r.show();
    let again = family_desk(&text);
    assert_eq!(again.show(), text);
    assert!(again.is_saved());
}

/// [`shared_mix`] on 31, 32, 34 and 40 in cue 1, which is running.
fn playing_mix(layers: Layers) -> (Runner, String) {
    let (mut r, id) = shared_mix(layers);
    say(&mut r, "f 31 32 34 40");
    say(&mut r, "use Mix");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    say(&mut r, "g");
    (r, id)
}

/// What cue 1 has for the cyan of a unit.
fn in_cue(r: &Runner, id: &str) -> Value {
    let file: Value = serde_json::from_str(&r.show()).unwrap();
    let changes = file["cues"][0]["changes"].as_array().unwrap();
    let is = |c: &&Value| c["fixture"] == id && c["attribute"] == "cyan";
    changes.iter().find(is).unwrap()["value"].clone()
}

#[test]
fn cues_follow_the_layers_at_once_when_a_family_or_type_changes() {
    let (mut r, _) = playing_mix(each_layer(20000, 30000, 40000));
    for (line, unit, want) in [
        ("family t2 off", 34, 40000),
        ("family other Robe T", 40, 30000),
        // By now a T2 has no family.
        ("patch 32 t2 7.101", 32, 40000),
    ] {
        let before = r.show();
        let id = format!("unit-{unit}");
        let old = in_cue(&r, &id);
        say(&mut r, line);
        assert_eq!(in_cue(&r, &id), want, "{line}");
        opens_as_saved(&r);
        // One step takes it all back.
        say(&mut r, "undo");
        assert_eq!(in_cue(&r, &id), old, "{line}");
        assert_eq!(r.show(), before, "{line}");
        say(&mut r, "redo");
        assert_eq!(in_cue(&r, &id), want, "{line}");
    }
}

#[test]
fn a_value_that_no_layer_gives_any_more_stays_linked() {
    let layers = Layers {
        families: of("Robe T", &[("cyan", 30000)]),
        ..Layers::default()
    };
    let (mut r, _) = shared_mix(layers);
    say(&mut r, "f 34");
    say(&mut r, "use Mix");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    say(&mut r, "family t2 off");
    assert_eq!(in_cue(&r, "unit-34"), 30000);
    assert!(say(&mut r, "uses preset Mix").contains("cue 1"));
    opens_as_saved(&r);
    assert!(say(&mut family_desk(&r.show()), "uses preset Mix").contains("cue 1"));
}
