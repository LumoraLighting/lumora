//! Operator commands and their existing desk actions. Nothing is sent.
use lumora_desk::apps::{needs, Right};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::words::translate;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

#[test]
fn words_translate_to_actions() {
    for (input, expected) in [
        (
            "Fixture 5 tHrU 1 Plus 8 Minus 3",
            vec!["f 5 thru 1 plus 8 minus 3"],
        ),
        ("Fixture 1-4", vec!["f 1-4"]),
        ("gRoUp 5", vec!["f group 5"]),
        ("Next", vec!["f next"]),
        ("Last", vec!["f last"]),
        ("Fixture 1 Thru 4 At 80", vec!["f 1 thru 4", "dimmer 80"]),
        ("At Full", vec!["dimmer 100"]),
        ("At Out", vec!["dimmer 0"]),
        ("Intensity 5.5", vec!["dimmer 5.5"]),
        ("At 40 Thru 60", vec!["dimmer 40 thru 60"]),
        ("Color 12", vec!["palette-use color 12"]),
        ("Position 2", vec!["palette-use position 2"]),
        ("Beam 3", vec!["palette-use beam 3"]),
        ("Preset 2", vec!["use 2"]),
        ("Preset 200.1", vec!["use 200.1"]),
        ("Intensity Palette 80", vec!["palette-use intensity 80"]),
        ("Palette Position 200.1", vec!["palette-use position 200.1"]),
        ("Store Palette Color 12", vec!["palette-save color 12"]),
        (
            "Store Preset 200.1 Color",
            vec!["preset-save-part color 200.1"],
        ),
        (
            "Palette Beam 80 Mode Absolute",
            vec!["palette-mode beam 80 absolute"],
        ),
        ("Effect 4", vec!["effect 4"]),
        (
            "Store Cue 15 Fade 3 Delay 1 only Please",
            vec!["store 15 only", "time 15 3", "time 15 delay 1"],
        ),
        ("Cue 15 Fade 4", vec!["time 15 4"]),
        ("Cue 15 Delay 2", vec!["time 15 delay 2"]),
        ("Store Group 12", vec!["group-save 12"]),
        ("Store Preset 12 Warm", vec!["preset-save 12 Warm"]),
        ("Update Please", vec!["update"]),
        ("Clear", vec!["clear"]),
        ("Undo", vec!["undo"]),
    ] {
        assert_eq!(translate(input).unwrap().unwrap(), expected, "{input}");
    }
    for old in [
        "aim 1 at 0 0 0",
        "group 5 Front",
        "preset 12 Warm",
        "calendar 1 at 18:00",
        "store 2",
        "use 1",
    ] {
        assert_eq!(translate(old).unwrap(), None, "{old}");
    }
    for wrong in [
        "Fixture",
        "Fixture 1 Thru",
        "At 101",
        "At NaN",
        "Color blue",
        "Store Cue",
        "Cue 2 Delay -1",
        "Store Cue 2 Fade 1 Fade 2",
    ] {
        assert!(translate(wrong).is_err(), "{wrong}");
    }
}

fn say(r: &mut Runner, line: &str) {
    assert!(matches!(r.command(line, 0), Ok(Reply::Text(_))), "{line}");
}

#[test]
fn make_cue_and_edit_times() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    say(&mut r, "Fixture 1 Thru 5 Minus 3 At 80");
    assert_eq!(
        r.view(0).unwrap()["selection"],
        serde_json::json!([1, 2, 4, 5])
    );
    say(&mut r, "Store Cue 15 Fade 3 Delay 1");
    assert_eq!(
        r.view(0).unwrap()["cues"][0]["time"],
        serde_json::json!([3.0, 3.0, 1.0])
    );
    say(&mut r, "Cue 15 Fade 4");
    assert_eq!(
        r.view(0).unwrap()["cues"][0]["time"],
        serde_json::json!([4.0, 4.0, 1.0])
    );
    say(&mut r, "Undo");
    assert_eq!(
        r.view(0).unwrap()["cues"][0]["time"],
        serde_json::json!([3.0, 3.0, 1.0])
    );
    say(&mut r, "Undo");
    assert_eq!(r.view(0).unwrap()["cues"].as_array().unwrap().len(), 0);
}

#[test]
fn a_refused_action_leaves_selection_and_values_as_before() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    say(&mut r, "Fixture 1 At 20");
    let before = r.view(0).unwrap();
    assert!(r.command("Fixture 2 At 30 Color 999", 0).is_err());
    let after = r.view(0).unwrap();
    assert_eq!(before["selection"], after["selection"]);
    assert_eq!(before["units"], after["units"]);
    assert_eq!(needs("Fixture 2 At 30").unwrap(), Right::Change);
    assert_eq!(needs("Store Cue 15 Fade 3").unwrap(), Right::Change);
}

#[test]
fn operator_keys_and_macros_keep_references() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    say(&mut r, "Fixture 1");
    say(&mut r, "Store Group 12");
    say(&mut r, "cyan 60");
    say(&mut r, "Store Preset 12");
    say(&mut r, "Clear");
    say(&mut r, "key F5 Group 12 Preset 12 Color");
    say(&mut r, "renumber group 12 13");
    say(&mut r, "renumber preset 12 14");
    let keys = r.view(0).unwrap()["keys"].as_array().unwrap().clone();
    let line = keys.iter().find(|k| k["key"] == "F5").unwrap()["line"]
        .as_str()
        .unwrap();
    say(&mut r, line);
    assert_eq!(r.view(0).unwrap()["selection"], serde_json::json!([1]));
    say(&mut r, "record");
    say(&mut r, "Fixture 2 At 30");
    say(&mut r, "macro Test");
    say(&mut r, "Clear");
    say(&mut r, "run 1");
    assert_eq!(r.view(0).unwrap()["selection"], serde_json::json!([2]));
}

#[test]
fn program_with_play_right_is_refused_before_any_value_changes() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    let before = r.view(0).unwrap();
    let mut place = None;
    let result = r.work_for(
        "Viewer",
        &mut place,
        7,
        &["Fixture 1 At 50".into()],
        |line| {
            if needs(line)? <= Right::Play {
                Ok(())
            } else {
                Err("program may only play".into())
            }
        },
    );
    assert!(result["done"].as_array().unwrap().is_empty());
    assert!(result["error"]
        .as_str()
        .unwrap()
        .contains("program may only play"));
    assert_eq!(r.view(0).unwrap()["units"], before["units"]);
}

#[test]
fn raw_step_eleven_family_recall_migrates_or_refuses_ambiguity() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    say(&mut r, "Fixture 1");
    say(&mut r, "cyan 60");
    say(&mut r, "Store Preset 12");
    say(&mut r, "Clear");
    say(&mut r, "Fixture 1");
    say(&mut r, "Store Group 5");
    say(&mut r, "Clear");
    let with_raw = |r: &Runner| {
        let mut raw: serde_json::Value = serde_json::from_str(&r.show()).unwrap();
        raw["keys"]["F5"] = serde_json::json!([{"text":"Fixture 1 Color 12"}]);
        let group = raw["groups"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        raw["keys"]["F6"] = serde_json::json!([{"group":group},{"text":"Color"},{"text":"12"}]);
        raw.to_string()
    };
    let mut old = Runner::load(PATCH, FIXTURES, PROFILE, &with_raw(&r), 0).unwrap();
    say(&mut old, "renumber preset 12 14");
    let keys = old.view(0).unwrap()["keys"].as_array().unwrap().clone();
    let line = keys.iter().find(|k| k["key"] == "F5").unwrap()["line"]
        .as_str()
        .unwrap();
    assert_eq!(line, "Fixture 1 Preset 14 color");
    assert_eq!(
        keys.iter().find(|k| k["key"] == "F6").unwrap()["line"],
        "group 5 Preset 14 color"
    );
    say(&mut old, line);
    say(&mut r, "Fixture 1");
    say(&mut r, "cyan 90");
    say(&mut r, "Store Palette Color 12");
    let error = Runner::load(PATCH, FIXTURES, PROFILE, &with_raw(&r), 0)
        .err()
        .unwrap();
    assert!(error.contains("ambiguous saved color 12"), "{error}");
}

#[test]
fn both_ways_to_store_give_the_same_warnings() {
    let reply = |line: &str| {
        let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
        say(&mut r, "list 2 Other");
        say(&mut r, "Fixture 1 At 80");
        match r.command(line, 0) {
            Ok(Reply::Text(text)) => text,
            _ => panic!("{line}"),
        }
    };
    let plain = reply("Store Cue 5");
    let warning = ". Press go in ";
    assert!(plain.contains(warning), "{plain}");
    let (stored, warnings) = plain.split_at(plain.find(warning).unwrap());
    let timed = reply("Store Cue 5 Fade 3");
    assert!(timed.starts_with(stored), "{timed}");
    assert!(timed.ends_with(warnings), "{timed}");
}
