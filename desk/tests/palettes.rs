use lumora_desk::{objects::Objects, runner::Runner, show::Show};
use lumora_engine::{
    profile::Profile,
    rig::{Rig, Types},
};
use serde_json::Value;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn runner(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn run(r: &mut Runner, line: &str) {
    r.command(line, 0).unwrap_or_else(|e| panic!("{line}: {e}"));
}

#[test]
fn exact_pool_numbers_and_legacy_integer_objects() {
    let mut objects = Objects::<()>::new("preset");
    for n in ["201", "200.2", "200.1", "200.101", "200.01", "200"] {
        objects.make(n).unwrap();
    }
    let order: Vec<_> = objects
        .iter()
        .map(|(_, o)| o.about.exact().to_string())
        .collect();
    assert_eq!(order, ["200", "200.01", "200.1", "200.101", "200.2", "201"]);
    assert_eq!(
        objects.find("0200.100").unwrap(),
        objects.find("200.1").unwrap()
    );
    assert!(objects.make("200.0001").is_err());
    let id = objects.find("200.1").unwrap();
    objects.renumber(&id, "205.5").unwrap();
    assert_eq!(objects.find("205.5").unwrap(), id);
    let mut ordinary = Objects::<()>::new("group");
    assert!(ordinary.make("200.1").is_err());
}

#[test]
fn palette_modes_and_transitive_links() {
    let mut r = runner("[]");
    for line in [
        "f 1",
        "zoom 80",
        "Store Palette Beam 80",
        "Palette Beam 80 Mode Absolute",
        "clear",
        "f 1",
        "cyan 25",
        "Store Palette Color 12",
        "clear",
        "f 1",
        "Beam 80",
        "Color 12",
        "Store Preset 200.1",
        "Store Cue 15",
        "clear",
    ] {
        run(&mut r, line);
    }
    let data: Value = serde_json::from_str(&r.show()).unwrap();
    let links = data["palette_links"].as_object().unwrap();
    assert_eq!(links.len(), 1);
    let link_text = data["palette_links"].to_string();
    assert!(link_text.contains("palette-color"), "{link_text}");
    assert!(!link_text.contains("palette-beam"), "{link_text}");
    let cue = data["cues"][0].clone();
    assert!(cue.to_string().contains("preset-"), "{cue}");
    // Round trip the exact decimal number and the indirect link.
    let saved = r.show();
    let show = Show::loads(&saved).unwrap();
    assert_eq!(
        show.presets.find("200.10").unwrap(),
        show.presets.find("200.1").unwrap()
    );
    r = runner(&saved);
    for line in ["f 1", "cyan 75", "Store Palette Color 12", "clear"] {
        run(&mut r, line);
    }
    let after: Value = serde_json::from_str(&r.show()).unwrap();
    assert_ne!(after["cues"][0], cue);
    let after_color = after["cues"][0].clone();
    for line in ["f 1", "zoom 20", "Store Palette Beam 80", "clear"] {
        run(&mut r, line);
    }
    let after: Value = serde_json::from_str(&r.show()).unwrap();
    assert_eq!(after["cues"][0], after_color);
    assert_eq!(after["palette_links"], data["palette_links"]);
}

#[test]
fn four_pools_share_numbers_no_family_leak_and_direct_cue_links() {
    let mut r = runner("[]");
    for line in [
        "f 1",
        "dimmer 40",
        "cyan 20",
        "pan 30",
        "zoom 50",
        "Store Palette Intensity 200.1",
        "Store Palette Color 200.1",
        "Store Palette Position 200.1",
        "Store Palette Beam 200.1",
        "clear",
        "f 1",
        "Intensity Palette 200.1",
        "Store Cue 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    let data: Value = serde_json::from_str(&r.show()).unwrap();
    assert_eq!(data["palettes"].as_object().unwrap().len(), 4);
    let cue = data["cues"][0].to_string();
    assert!(cue.contains("palette-intensity"), "{cue}");
    assert!(
        !cue.contains("cyan") && !cue.contains("pan") && !cue.contains("zoom"),
        "{cue}"
    );
    assert!(Show::loads(&r.show()).is_ok());
    run(&mut r, "f 1");
    run(&mut r, "dimmer 80");
    run(&mut r, "Store Palette Intensity 200.1");
    let after: Value = serde_json::from_str(&r.show()).unwrap();
    assert_ne!(data["cues"], after["cues"]);
}

#[test]
fn palette_delete_restore_marks_and_ids_survive_an_empty_pool() {
    let mut r = runner("[]");
    for line in [
        "f 1",
        "cyan 25",
        "Store Palette Color 12",
        "palette-name Color 12 Green",
        "palette-colour Color 12 3",
        "palette-note Color 12 Festival green",
        "palette-tag Color 12 tour, green",
        "clear",
    ] {
        run(&mut r, line);
    }
    let old = Show::loads(&r.show()).unwrap();
    let f = lumora_desk::palettes::Family::Color;
    let id = old.palettes.pool(f).unwrap().find("12").unwrap();
    let original = old.palettes.get(&id).unwrap().clone();
    run(&mut r, "palette-delete Color 12");
    let empty = r.show();
    r = runner(&empty);
    for line in [
        "f 1",
        "cyan 50",
        "Store Palette Color 13",
        "clear",
        "restore",
    ] {
        run(&mut r, line);
    }
    let restored = Show::loads(&r.show()).unwrap();
    assert_eq!(restored.palettes.get(&id), Some(&original));
    assert_ne!(restored.palettes.pool(f).unwrap().find("13").unwrap(), id);
    run(&mut r, "palette-untag Color 12 tour");
    assert_eq!(
        Show::loads(&r.show())
            .unwrap()
            .palettes
            .get(&id)
            .unwrap()
            .about
            .marks
            .tags,
        ["green"]
    );
}

#[test]
fn a_deleted_palette_linked_preset_is_restored_with_its_links() {
    let mut r = runner("[]");
    for line in [
        "f 1",
        "cyan 25",
        "Store Palette Color 12",
        "Store Preset 200.1",
        "Store Cue 1",
        "clear",
        "delete preset 200.1",
        "f 1",
        "cyan 75",
        "Store Palette Color 12",
        "clear",
    ] {
        run(&mut r, line);
    }
    r = runner(&r.show());
    for line in ["restore", "f 1", "Preset 200.1", "Store Cue 2", "clear"] {
        run(&mut r, line);
    }
    let show = Show::loads(&r.show()).unwrap();
    let id = show.presets.find("200.1").unwrap();
    assert!(show.palette_links.contains_key(&id));
    let before = r.show();
    for line in ["f 1", "cyan 50", "Store Palette Color 12", "clear"] {
        run(&mut r, line);
    }
    assert_ne!(r.show(), before);
}

#[test]
fn update_preset_can_update_direct_palette_source_and_preserves_mode() {
    let mut r = runner("[]");
    for line in [
        "f 1",
        "cyan 25",
        "Store Palette Color 12",
        "Store Cue 1",
        "clear",
        "f 1",
        "Color 12",
        "Store Preset 200.1",
        "Store Cue 2",
        "clear",
        "Palette Color 12 Mode Absolute",
        "c 1",
        "f 1",
        "cyan 75",
        "update preset",
        "clear",
    ] {
        run(&mut r, line);
    }
    let show = Show::loads(&r.show()).unwrap();
    let cues = &show.lists.values().next().unwrap().cues;
    for n in ["1", "2"] {
        let cue = cues.find_number(n).unwrap().unwrap();
        assert!(cues
            .state_at(&cue)
            .unwrap()
            .iter()
            .any(|(k, (v, _))| k.1 == "cyan" && *v == 49151));
    }
    assert_eq!(r.view(0).unwrap()["palettes"][0]["apply_mode"], "absolute");
}

/// Units 1 to 24 of one type, until a test patches some as another.
fn two_types(show: &str) -> Runner {
    let load = || Profile::loads(PROFILE).unwrap();
    let types = ["unit", "other", "third"].map(|name| (name.to_string(), load()));
    let types = Types::from(types);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    Runner::open(rig, show, 0).unwrap()
}

/// What a cue has for the cyan of unit 25.
fn cyan_of_25(r: &Runner, cue: &str) -> u16 {
    let show = Show::loads(&r.show()).unwrap();
    let cues = &show.lists.values().next().unwrap().cues;
    let cue = cues.find_number(cue).unwrap().unwrap();
    let state = cues.state_at(&cue).unwrap();
    let found = state
        .iter()
        .find(|((unit, name), _)| unit == "unit-25" && name == "cyan");
    found.unwrap().1 .0
}

/// Unit 25 has a source for all units, which also has another value for the
/// family of unit 1. It gets that one when its type joins the family.
#[test]
fn what_uses_a_preset_or_palette_follows_when_its_families_change() {
    const UNIVERSAL: u16 = 16384;
    const FAMILY: u16 = 49151;
    let palette: &[&str] = &[
        "f 1",
        "cyan 25",
        "Store Palette Color 1 as universal",
        "clear",
        "f 1",
        "cyan 75",
        "Store Palette Color 1 as family",
        "clear",
    ];
    let preset: &[&str] = &[
        "f 1",
        "cyan 25",
        "Store Preset 1 as universal",
        "clear",
        "f 1",
        "cyan 75",
        "Store Preset 1 as family",
        "clear",
    ];
    let of_palette: &[&str] = &["f 1 25", "Color 1", "Store Preset 2", "clear"];
    let cases: [(&str, &[&str], &[&str]); 6] = [
        ("cue with a preset", preset, &["f 25", "Preset 1"]),
        ("cue with a palette", palette, &["f 25", "Color 1"]),
        ("preset with a palette", palette, &["f 25", "Preset 2"]),
        (
            "group reference to a preset",
            preset,
            &["Group 1 Reference", "Preset 1"],
        ),
        (
            "group reference to a palette",
            palette,
            &["Group 1 Reference", "Color 1"],
        ),
        (
            "group reference to a preset with a palette",
            palette,
            &["Group 1 Reference", "Preset 2"],
        ),
    ];
    let mut wrong = Vec::new();
    // Unit 25 joins the family by the command, or by getting another type.
    for change in ["family other Big", "patch 25 unit 7.1"] {
        for (what, source, used) in cases {
            let mut r = two_types("[]");
            let start = ["family unit Big", "patch 25 other 7.1"];
            for line in start.iter().chain(&["f 25", "Store Group 1", "clear"]) {
                run(&mut r, line);
            }
            let through = what.ends_with("with a palette");
            let through = if through { of_palette } else { &[] };
            for line in source.iter().chain(through).chain(used) {
                run(&mut r, line);
            }
            run(&mut r, "Store Cue 1");
            run(&mut r, "clear");
            let before = r.show();
            assert_eq!(cyan_of_25(&r, "1"), UNIVERSAL, "{what}");
            run(&mut r, change);
            let after = r.show();
            let mut check = |step: &str, r: &Runner, want: u16| {
                let found = cyan_of_25(r, "1");
                if found != want {
                    wrong.push(format!("{what}, {change}, {step}: {found}"));
                }
            };
            check("at once", &r, FAMILY);
            check("reopened", &two_types(&after), FAMILY);
            run(&mut r, "undo");
            check("undone", &r, UNIVERSAL);
            assert_eq!(r.show(), before, "{what}, {change}");
            run(&mut r, "redo");
            check("redone", &r, FAMILY);
            assert_eq!(r.show(), after, "{what}, {change}");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A preset from before layers gives a unit the values of one in its family.
#[test]
fn a_cue_follows_a_preset_without_layers_to_another_family() {
    let mut r = two_types("[]");
    for line in [
        "family unit Big",
        "patch 13 third 7.101",
        "family third Small",
        "patch 25 other 7.1",
        "family other Big",
        "f 1",
        "cyan 75",
        "f 13",
        "cyan 25",
        "f 1 13",
        "Store Preset 1 as selective",
        "clear",
    ] {
        run(&mut r, line);
    }
    let mut old: Value = serde_json::from_str(&r.show()).unwrap();
    old.as_object_mut()
        .unwrap()
        .remove("preset_shared")
        .unwrap();
    let mut r = two_types(&old.to_string());
    for line in ["f 25", "Preset 1", "Store Cue 1", "clear"] {
        run(&mut r, line);
    }
    assert_eq!(cyan_of_25(&r, "1"), 49151);
    run(&mut r, "family other Small");
    assert_eq!(cyan_of_25(&r, "1"), 16384);
    assert_eq!(cyan_of_25(&two_types(&r.show()), "1"), 16384);
    run(&mut r, "undo");
    assert_eq!(cyan_of_25(&r, "1"), 49151);
}

fn output_of_25(r: &Runner) -> u64 {
    let view = r.why("25", 0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    let cyan = all.find(|a| a["attribute"] == "cyan").unwrap();
    cyan["output"].as_u64().unwrap()
}

/// Unit 25 has taken the value of unit 1 from a preset without layers. Another
/// unit is the lowest after an unpatch or a renumbering, which changes what the
/// preset gives but nothing that is stored.
#[test]
fn a_patch_change_does_not_follow_a_preset_without_layers() {
    let mut r = two_types("[]");
    for line in [
        "family unit Big",
        "patch 25 other 7.1",
        "family other Big",
        "f 1",
        "cyan 75",
        "f 2",
        "cyan 25",
        "f 1 2",
        "Store Preset 1 as selective",
        "clear",
    ] {
        run(&mut r, line);
    }
    let mut old: Value = serde_json::from_str(&r.show()).unwrap();
    let entries = old.as_object_mut().unwrap();
    entries.remove("preset_shared").unwrap();
    let mut r = two_types(&old.to_string());
    for line in [
        "f 25",
        "Preset 1",
        "Store Cue 1",
        "clear",
        "f 25",
        "Preset 1",
    ] {
        run(&mut r, line);
    }
    let stored: Value = serde_json::from_str(&r.show()).unwrap();

    // Unit 1 and unit 2 change numbers.
    let mut renumbered = stored.clone();
    for row in renumbered["patch"].as_array_mut().unwrap() {
        match row["unit"].as_u64() {
            Some(1) => row["unit"] = 2.into(),
            Some(2) => row["unit"] = 1.into(),
            _ => {}
        }
    }
    let renumbered = two_types(&renumbered.to_string());

    // The first one still has the value in the programmer too.
    for (what, mut r, change) in [
        ("unpatch", r, "unpatch 1"),
        ("renumber", renumbered, "patch 24 7.301"),
    ] {
        // Then an ordinary move, and a family that has nothing to do with it.
        for line in [change, "patch 25 7.201", "family third Small"] {
            run(&mut r, line);
            assert_eq!(cyan_of_25(&r, "1"), 49151, "{what}: {line}");
            if what == "unpatch" {
                assert_eq!(output_of_25(&r), 49151, "{what}: {line}");
            }
        }
        assert_eq!(cyan_of_25(&two_types(&r.show()), "1"), 49151, "{what}");
    }
}
