use lumora_desk::{objects::Objects, runner::Runner, show::Show};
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
