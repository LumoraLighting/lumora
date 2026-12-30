//! Operator commands and their existing desk actions. Nothing is sent.
use lumora_desk::apps::{needs, needs_beside, Right};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::words::{translate, translate_beside, Taken, OTHER_NAMES};
use lumora_engine::profile::Profile;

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

/// Each name of the table: a line with it, and the line that it stands for.
const EXAMPLES: &[(&str, &str, &str)] = &[
    ("Chan", "Chan 1 Thru 4 At 80", "Fixture 1 Thru 4 At 80"),
    ("Channel", "CHANNEL 1 Plus Channel 3", "Fixture 1 Plus 3"),
    ("Record", "Record Cue 5 Fade 3", "Store Cue 5 Fade 3"),
    ("Record", "Record 5", "store 5"),
    ("Record", "Record 5 to 7", "store 5 to 7"),
    ("Record", "Record Group 12 Front", "Store Group 12 Front"),
    ("Record", "Record Preset 12 Warm", "Store Preset 12 Warm"),
    ("Enter", "Fixture 1 At 80 Enter", "Fixture 1 At 80 Please"),
    ("Enter", "Store Cue 5 Enter", "Store Cue 5 Please"),
    ("Enter", "store 5 Enter", "store 5"),
    ("Enter", "Clear Enter", "Clear Please"),
    ("Enter", "Go Enter", "g"),
    ("Oops", "Oops", "undo"),
    ("Oops", "Oops All", "undo all"),
    ("Previous", "Previous", "Last"),
    ("Label", "Label Cue 5 Big Finish", "name cue 5 Big Finish"),
    ("Label", "Label 5 Opening", "name 5 Opening"),
    ("Go", "Go", "g"),
    ("Go", "Go Other", "g Other"),
    ("Go+", "Go+ 2", "g 2"),
    ("Go-", "Go-", "b"),
    ("Back", "Back Other", "b Other"),
    ("Goto", "Goto 5", "c 5"),
    ("Goto", "Goto Cue 5 Other", "c 5 Other"),
    ("Go To Cue", "Go To Cue 5", "c 5"),
    ("Pause", "Pause", "p"),
    ("Off", "Off", "r"),
    ("Off", "Off Other", "r Other"),
    ("Off", "Off All", "r all"),
    ("Cue Only", "Store Cue 5 Cue Only", "Store Cue 5 only"),
    ("Cue Only", "Record 5 Cue Only", "store 5 only"),
    ("IP", "IP 3", "Intensity Palette 3"),
    ("FP", "Fixture 1 FP 3", "Fixture 1 Palette Position 3"),
    ("CP", "Group 2 At 50 CP 3", "Group 2 At 50 Palette Color 3"),
    ("CP", "Record CP 3 Warm", "Store Palette Color 3 Warm"),
    ("BP", "BP 3 Mode Absolute", "Palette Beam 3 Mode Absolute"),
    ("At +", "At + 10", "dimmer by 10"),
    ("At -", "At - 25", "dimmer by -25"),
    ("+%", "+%", "dimmer by 10"),
    ("-%", "Group 1 Thru 2 -%", "Group 1 Thru 2 At - 10"),
];

#[test]
fn every_name_of_another_desk_is_that_command() {
    // A line that is not translated is a command as it is.
    let lines = |line: &str| {
        translate(line)
            .unwrap_or_else(|e| panic!("{line}: {e}"))
            .unwrap_or_else(|| vec![line.to_string()])
    };
    for (name, ..) in OTHER_NAMES {
        assert!(EXAMPLES.iter().any(|e| e.0 == *name), "{name}");
    }
    for &(name, new, old) in EXAMPLES {
        assert!(OTHER_NAMES.iter().any(|n| n.0 == name), "{name}");
        assert_eq!(lines(new), lines(old), "{new}");
        assert_eq!(needs(new).unwrap(), needs(old).unwrap(), "{new}");
    }
}

#[test]
fn no_line_of_today_changes() {
    // Plain commands, which are not translated.
    for line in [
        "record",
        "record off",
        "g",
        "b Back",
        "g Enter",
        "r Enter",
        "c 5 Enter",
        "level 50 Enter",
        "group Enter",
        "group 5 Enter",
        "group Front Enter",
        "group 5 CP 3",
        "group 5 +%",
        "group 5 channel 1",
        "group 5 Go",
        "group Cue Only",
        "preset 12 Enter",
        "preset 12 Color Enter",
        "preset CP 3",
        "name cue 5 Press Enter",
        "name group 1 Go To Cue",
        "note cue 1 off",
        "macro Back",
        "list 2 Off",
        "song add Go",
        "timeline 1 record",
        "timeline 1 pause",
        "timeline 1 go 00:00:01:00",
        "song back",
        "programmer pause 2",
        "effect off",
        "offset off",
    ] {
        assert_eq!(translate(line).unwrap(), None, "{line}");
    }
    for (line, expected) in [
        ("record please", vec!["record"]),
        ("record off please", vec!["record off"]),
        ("Store Group 12 Enter", vec!["group-save 12 Enter"]),
        ("Store Group 12 CP 3", vec!["group-save 12 CP 3"]),
        ("Store Preset 12 Cue Only", vec!["preset-save 12 Cue Only"]),
        (
            "Store Palette Color 3 CP 4",
            vec!["palette-save color 3 CP 4"],
        ),
        (
            "Fixture 1 Color delegate to Channel 2",
            vec!["f 1", "delegate request color to Channel 2"],
        ),
        (
            "Fixture 1 Color delegate to Enter",
            vec!["f 1", "delegate request color to Enter"],
        ),
    ] {
        assert_eq!(translate(line).unwrap().unwrap(), expected, "{line}");
    }
    for wrong in [
        "Enter", "Goto", "Goto x", "Pause 2", "Label", "At + 101", "At +",
    ] {
        assert!(translate(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn the_new_names_work_on_the_desk_and_are_kept_as_the_command() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    // Beside a desk that is told the same with the commands of today.
    let mut old = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for (new, command) in [
        ("Chan 1 At 50", "f 1"),
        ("+%", "dimmer by 10"),
        ("At - 25", "dimmer by -25"),
        ("-%", "dimmer by -10"),
        ("Oops", "undo"),
    ] {
        say(&mut r, new);
        say(&mut old, command);
        if new == "Chan 1 At 50" {
            say(&mut old, "dimmer 50");
        }
        let units = |r: &Runner| r.view(0).unwrap()["units"].clone();
        assert_eq!(units(&r), units(&old), "{new}");
    }
    say(&mut r, "cyan 60");
    say(&mut r, "Record CP 3");
    say(&mut r, "Record Cue 1");
    say(&mut r, "Record Cue 2");
    say(&mut r, "Label Cue 1 Opening");
    for line in ["Go", "Go+", "Go-", "Go", "Back", "Pause", "Goto 1", "Off"] {
        say(&mut r, line);
    }
    say(&mut r, "key F5 Chan 1 CP 3");
    say(&mut r, "key F6 Goto 1");
    let keys = r.view(0).unwrap()["keys"].as_array().unwrap().clone();
    let line = |key: &str| {
        let found = keys.iter().find(|k| k["key"] == key).unwrap();
        found["line"].as_str().unwrap().to_string()
    };
    assert_eq!(line("F6"), "c 1 1");
    assert_eq!(line("F5"), "fixture 1 Palette color 3");
    say(&mut r, &line("F5"));
    // In a macro they are the commands too.
    say(&mut r, "record");
    say(&mut r, "Chan 2 At 30");
    say(&mut r, "macro Two");
    say(&mut r, "add Two Goto 1");
    say(&mut r, "Clear");
    say(&mut r, "run Two");
    assert_eq!(r.view(0).unwrap()["selection"], serde_json::json!([2]));
}

#[test]
fn enter_is_please_where_no_name_is_saved() {
    for (line, expected) in [
        ("Group 5 Enter", "f group 5"),
        ("Preset 3 Enter", "use 3"),
        ("Effect 3 Enter", "effect 3"),
    ] {
        assert_eq!(translate(line).unwrap().unwrap(), [expected], "{line}");
        let please = line.replace("Enter", "Please");
        assert_eq!(translate(&please).unwrap().unwrap(), [expected]);
    }
    assert_eq!(translate("effect 3 Enter"), translate("effect 3 Please"));
    for name in ["group 5 Enter", "preset 3 Enter"] {
        assert_eq!(translate(name).unwrap(), None, "{name}");
    }
}

#[test]
fn an_attribute_with_a_new_name_is_still_set() {
    for word in [
        "off", "pause", "label", "goto", "back", "channel", "record", "go", "cp",
    ] {
        let profile = PROFILE.replace("\"zoom\"", &format!("\"{word}\""));
        let taken = Taken::default();
        taken.add(&Profile::loads(&profile).unwrap());
        let set = format!("{word} by 10");
        assert_eq!(translate_beside(&set, &taken).unwrap(), None, "{set}");
        let please = translate_beside(&format!("{set} Please"), &taken).unwrap();
        assert_eq!(please.unwrap(), [set.as_str()]);
        assert_eq!(needs_beside(&set, &taken).unwrap(), Right::Change);

        let mut r = Runner::load(PATCH, FIXTURES, &profile, "[]", 0).unwrap();
        // What the programmer holds of the attribute.
        let held = |r: &Runner| {
            let show: serde_json::Value = serde_json::from_str(&r.show()).unwrap();
            let name = format!("\"{word}\"");
            show["programmers"].to_string().contains(&name)
        };
        say(&mut r, "Fixture 1");
        assert!(!held(&r), "{set}");
        say(&mut r, &set);
        assert!(held(&r), "{set}: {}", r.show());
        say(&mut r, "Undo");
        say(&mut r, &format!("key F5 {set}"));
        let keys = r.view(0).unwrap()["keys"].clone();
        assert_eq!(keys[0]["line"], set.as_str(), "{keys}");
        assert!(!held(&r), "{set}");
        say(&mut r, &set);
        assert!(held(&r), "{set}");
    }
}
