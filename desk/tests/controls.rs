//! What MIDI and OSC inputs do: in the show file, and `map`.

use lumora_desk::apps::{needs, Right};
use lumora_desk::controls::{check_input, Control, Controls, Fader, MAX_CONTROLS, MAX_PATH};
use lumora_desk::keys::Piece;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_engine::rig::{Rig, Types};
use serde_json::{json, Value};

fn file(controls: Value) -> String {
    json!({ "controls": controls }).to_string()
}

fn error(controls: Value) -> String {
    Show::loads(&file(controls)).unwrap_err()
}

fn saved(controls: &[(&str, Control)]) -> Show {
    let mut show = Show::default();
    let all = controls.iter().map(|(i, c)| (i.to_string(), c.clone()));
    show.controls = Controls(all.collect());
    let text = show.dumps();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded, show);
    assert_eq!(loaded.dumps(), text);
    loaded
}

#[test]
fn each_kind_is_saved_and_loaded() {
    let line = |text: &str| vec![Piece::Text(text.into())];
    let button = |press, release| Control::Button { press, release };
    saved(&[
        ("cc:1:0", Control::Fader(Fader::Variable(1))),
        ("cc:1:1", Control::Fader(Fader::Variable(64))),
        ("cc:16:127", Control::Fader(Fader::Master)),
        ("note:1:0", Control::Fader(Fader::Named("master-1".into()))),
        ("osc:/fader/1", Control::Fader(Fader::List(3))),
        ("note:10:36", button(line("tap"), None)),
        ("osc:/go", button(vec![Piece::List(2)], Some(line("off")))),
    ]);
}

#[test]
fn the_file_is_written_like_this() {
    let written = json!({
        "cc:1:7": { "fader": "master" },
        "cc:1:8": { "fader": { "variable": 2 } },
        "cc:1:9": { "fader": { "named": "master-1" } },
        "cc:1:10": { "fader": { "list": 4 } },
        "note:1:1": { "button": { "press": [{ "text": "go" }] } },
        "note:1:2": { "button": {
            "press": [{ "macro": "macro-1" }],
            "release": [{ "snapshot": "snapshot-1" }],
        } },
    });
    let show = Show::loads(&file(written.clone())).unwrap();
    let dumped: Value = serde_json::from_str(&show.dumps()).unwrap();
    assert_eq!(dumped["controls"], written);
}

#[test]
fn an_older_show_is_as_before() {
    let older = json!({
        "keys": { "F5": [{ "text": "go" }] },
        "songs": [{ "name": "Opening" }],
    });
    let show = Show::loads(&older.to_string()).unwrap();
    assert!(show.controls.0.is_empty());
    assert_eq!(show.keys.0.len(), 1);
    assert_eq!(show.songs.len(), 1);
    let text = show.dumps();
    assert!(!text.contains("controls"), "{text}");
    assert_eq!(Show::loads(&text).unwrap(), show);
    let empty = Show::loads("{}").unwrap();
    assert_eq!(Show::loads(&file(json!({}))).unwrap(), empty);
}

#[test]
fn an_input_is_written_in_one_way() {
    let longest = format!("osc:/{}", "a".repeat(MAX_PATH - 1));
    assert_eq!(MAX_PATH, 100);
    for input in [
        "cc:1:0",
        "cc:16:127",
        "note:9:60",
        "osc:/a",
        "osc:/Fader/1:2",
        &longest,
    ] {
        assert!(check_input(input).is_ok(), "{input}");
    }
    let long = longest.clone() + "a";
    for input in [
        "",
        "cc",
        "cc:1",
        "cc:0:1",
        "cc:17:1",
        "cc:1:128",
        "cc:1:256",
        "cc:01:1",
        "cc:1:007",
        "cc:+1:1",
        "cc:1:-0",
        "cc: 1:1",
        "cc:1:1 ",
        "cc:1:1:1",
        "CC:1:1",
        "Note:1:1",
        "pitch:1:1",
        "osc:",
        "osc:/",
        "osc:a",
        "osc:ab",
        "osc:/a b",
        "osc:/a\n",
        "osc:/å",
        "OSC:/a",
        &long,
    ] {
        assert!(check_input(input).is_err(), "{input:?}");
        let controls = json!({ input: { "fader": "master" } });
        assert!(error(controls).starts_with("controls: "), "{input:?}");
    }
}

#[test]
fn wrong_controls_are_not_loaded() {
    let press = json!([{ "text": "go" }]);
    for control in [
        json!(null),
        json!("fader"),
        json!({}),
        json!({ "knob": "master" }),
        json!({ "fader": "grand" }),
        json!({ "fader": { "variable": 0 } }),
        json!({ "fader": { "variable": 65 } }),
        json!({ "fader": { "variable": "speed" } }),
        json!({ "fader": { "named": "" } }),
        json!({ "fader": { "named": "a\n" } }),
        json!({ "fader": { "named": "a".repeat(101) } }),
        json!({ "fader": { "list": 0 } }),
        json!({ "fader": { "list": -1 } }),
        json!({ "fader": { "list": 1, "variable": 1 } }),
        json!({ "fader": "master", "button": { "press": press } }),
        json!({ "button": {} }),
        json!({ "button": { "release": press } }),
        json!({ "button": { "press": [] } }),
        json!({ "button": { "press": [{ "text": "" }] } }),
        json!({ "button": { "press": press, "release": [] } }),
        json!({ "button": { "press": press, "release": [{ "text": "a\u{7}" }] } }),
        json!({ "button": { "press": press, "extra": 1 } }),
    ] {
        let message = error(json!({ "cc:1:1": control }));
        assert!(message.starts_with("controls: "), "{control}: {message}");
    }
    for controls in [json!([]), json!(null), json!("a")] {
        assert!(error(controls).starts_with("controls: "));
    }
}

#[test]
fn a_control_for_what_is_gone_stays_and_the_show_opens() {
    saved(&[
        ("cc:1:1", Control::Fader(Fader::Variable(9))),
        ("cc:1:2", Control::Fader(Fader::Named("master-9".into()))),
        ("cc:1:3", Control::Fader(Fader::List(99))),
    ]);
}

#[test]
fn a_show_has_at_most_500_controls() {
    assert_eq!(MAX_CONTROLS, 500);
    let controls = |n: usize| {
        let all = (0..n).map(|i| (format!("osc:/{i}"), json!({ "fader": "master" })));
        Value::Object(all.collect())
    };
    assert!(Show::loads(&file(controls(MAX_CONTROLS))).is_ok());
    assert!(error(controls(MAX_CONTROLS + 1)).contains("at most 500"));
}

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn desk() -> Runner {
    let unit = lumora_engine::profile::Profile::loads(PROFILE).unwrap();
    let types = Types::from([("unit".to_string(), unit)]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    for line in [
        "f 1 2",
        "group Front",
        "cyan 50",
        "preset Warm",
        "store 1",
        "store 2",
        "list 2 The songs",
        "submaster Back wall",
        "variable fog level 50",
        "variable half = fog level / 2",
        "record",
        "cyan 20",
        "macro Blue",
        "clear",
    ] {
        run(&mut r, line);
    }
    r
}

fn run(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        Ok(_) => panic!("{line}: no text"),
        Err(e) => panic!("{line}: {e}"),
    }
}

fn kept(r: &Runner) -> Value {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    show.get("controls").cloned().unwrap_or(json!({}))
}

fn refused(r: &mut Runner, line: &str) -> String {
    let before = r.show();
    let Err(e) = r.command(line, 0) else {
        panic!("{line} was done");
    };
    assert_eq!(r.show(), before, "{line}");
    e
}

/// The one control after `line`, which one Undo takes back and Redo does again.
fn mapped(r: &mut Runner, line: &str) -> Value {
    let before = kept(r);
    run(r, line);
    let after = kept(r);
    assert_ne!(before, after, "{line}");
    assert_eq!(run(r, "undo"), format!("undone: {line}"));
    assert_eq!(kept(r), before, "{line}");
    run(r, "redo");
    assert_eq!(kept(r), after, "{line}");
    after[line.split(' ').nth(1).unwrap()].clone()
}

#[test]
fn a_fader_is_mapped_by_name_or_number() {
    let mut r = desk();
    for (what, fader) in [
        ("variable fog level", json!({ "variable": 1 })),
        ("variable 1", json!({ "variable": 1 })),
        ("master", json!("master")),
        ("master Back wall", json!({ "named": "master-1" })),
        ("level 2", json!({ "list": 2 })),
        ("level The songs", json!({ "list": 2 })),
    ] {
        run(&mut r, "map cc:1:7 do g");
        let control = mapped(&mut r, &format!("map cc:1:7 {what}"));
        assert_eq!(control, json!({ "fader": fader }), "{what}");
    }
    for line in [
        "map cc:1:7 variable smoke",
        "map cc:1:7 variable half",
        "map cc:1:7 master Front wall",
        "map cc:1:7 level 9",
        "map cc:17:7 master",
        "map osc:x master",
        "map cc:1:7",
        "map cc:1:7 variable",
        "map cc:1:7 level",
        "map cc:1:7 do",
        "map cc:1:7 let go",
        "map",
    ] {
        refused(&mut r, line);
    }
}

#[test]
fn a_button_is_mapped_and_let_go_stays() {
    let mut r = desk();
    let e = refused(&mut r, "map note:1:36 let go g");
    assert!(e.contains("do COMMAND first"), "{e}");
    run(&mut r, "map note:1:36 master");
    refused(&mut r, "map note:1:36 let go g");

    let control = mapped(&mut r, "map note:1:36 do g 2");
    let press = json!([{ "text": "g" }, { "list": 2 }]);
    assert_eq!(control, json!({ "button": { "press": press } }));
    let control = mapped(&mut r, "map note:1:36 let go r 2");
    let release = json!([{ "text": "r" }, { "list": 2 }]);
    let both = json!({ "button": { "press": press, "release": release } });
    assert_eq!(control, both);
    let control = mapped(&mut r, "map note:1:36 do p");
    let button = json!({ "press": [{ "text": "p" }], "release": release });
    assert_eq!(control, json!({ "button": button }));

    assert_eq!(mapped(&mut r, "map note:1:36 off"), Value::Null);
    assert_eq!(kept(&r), json!({}));
    let e = refused(&mut r, "map note:1:36 off");
    assert_eq!(e, "note:1:36 does nothing");
}

#[test]
fn the_things_in_a_command_are_kept_by_id() {
    let mut r = desk();
    run(&mut r, "map osc:/blue do run Blue");
    run(&mut r, "map osc:/blue let go f Front");
    let button = &kept(&r)["osc:/blue"]["button"];
    assert_eq!(button["press"][1], json!({ "macro": "macro-1" }));
    assert_eq!(button["release"][1], json!({ "group": "group-1" }));
    run(&mut r, "name macro 1 Sea");
    let reply = run(&mut r, "map osc:/blue off");
    assert!(reply.contains("macro 1 Sea"), "{reply}");
    assert!(reply.contains("group 1 Front"), "{reply}");
    run(&mut r, "map osc:/warm do use Warm");
    let used = run(&mut r, "uses preset Warm");
    assert!(used.ends_with("On the input osc:/warm"), "{used}");
}

#[test]
fn only_what_plays_selects_sets_values_or_runs_effects_is_taken() {
    let mut r = desk();
    for command in [
        "g",
        "c 2 1",
        "run Blue",
        "song next",
        "blackout",
        "f 1 thru 2",
        "cyan 20",
        "clear",
        "use Warm",
        "tap",
        "tempo 120",
        "follow dimmer 50 fog level",
    ] {
        run(&mut r, &format!("map cc:1:1 do {command}"));
        run(&mut r, &format!("map cc:1:1 let go {command}"));
    }
    for command in [
        "store 3",
        "store 1 only",
        "update",
        "follow 2 5",
        "tempo 2 120",
        "list 2",
        "save",
        "save shows/x.json",
        "open shows/x.json",
        "open! shows/x.json",
        "plugin mine on",
        "output 1 off",
        "delete cue 1",
        "name 1 First",
        "snapshot One save",
        "song add Opening",
        "key T tap",
        "map cc:1:2 master",
        "wait 2",
        "undo",
        "redo",
        "record",
        "help",
        "fly",
    ] {
        for how in ["do", "let go"] {
            refused(&mut r, &format!("map cc:1:1 {how} {command}"));
        }
    }
    // For what they are, and not for another fault.
    for command in ["store 3", "save", "open shows/x.json", "plugin mine on"] {
        let e = refused(&mut r, &format!("map cc:1:1 do {command}"));
        assert!(e.starts_with("an input cannot do"), "{e}");
    }
}

#[test]
fn a_macro_a_key_and_a_song_cannot_map() {
    let mut r = desk();
    refused(&mut r, "key F5 map cc:1:1 off");
    refused(&mut r, "add Blue map cc:1:1 master");
    run(&mut r, "record");
    run(&mut r, "map cc:1:1 master");
    run(&mut r, "cyan 10");
    let reply = run(&mut r, "macro Ten");
    assert!(reply.ends_with("has 1 steps"), "{reply}");
}

#[test]
fn an_app_needs_the_right_of_the_command_inside() {
    for line in ["map cc:1:1 master", "map cc:1:1 do g", "map cc:1:1 off"] {
        assert_eq!(needs(line), Ok(Right::Change), "{line}");
    }
    for line in [
        "map cc:1:1 do save",
        "map cc:1:1 let go open shows/x.json",
        "map cc:1:1 do plugin mine on",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
}

/// The dimmer of unit 1, 0 to 255, at time `t`.
fn dimmer(r: &mut Runner, t: i64) -> u8 {
    r.tick(t).unwrap();
    r.frames()[0][52]
}

fn moved(r: &mut Runner, input: &str, value: f64) {
    r.control(input, value, 0)
        .unwrap_or_else(|e| panic!("{input} {value}: {e}"));
}

/// The desk with a show that was changed by hand.
fn by_hand(r: &Runner, change: impl FnOnce(&mut Value)) -> Runner {
    let mut show: Value = serde_json::from_str(&r.show()).unwrap();
    change(&mut show);
    let unit = lumora_engine::profile::Profile::loads(PROFILE).unwrap();
    let types = Types::from([("unit".to_string(), unit)]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    Runner::open(rig, &show.to_string(), 0).unwrap()
}

#[test]
fn a_master_fader_sets_its_master_without_an_undo_step() {
    for what in ["master", "master Back wall"] {
        let mut r = desk();
        run(&mut r, &format!("map cc:1:1 {what}"));
        run(&mut r, "f 1");
        run(&mut r, "dimmer 100");
        assert_eq!(dimmer(&mut r, 0), 255, "{what}");
        let before = (r.show(), r.changes());
        for (value, out) in [(0.0, 0), (0.5, 128), (0.2, 51), (1.0, 255), (0.0, 0)] {
            moved(&mut r, "cc:1:1", value);
            assert_eq!(dimmer(&mut r, 0), out, "{what} {value}");
        }
        assert_eq!((r.show(), r.changes()), before, "{what}");
    }
}

#[test]
fn a_list_fader_sets_the_level_of_its_list() {
    let mut r = desk();
    run(&mut r, "f 1");
    run(&mut r, "dimmer 100");
    run(&mut r, "list 2");
    run(&mut r, "store 1");
    run(&mut r, "clear");
    run(&mut r, "list 1");
    run(&mut r, "map cc:1:1 level 2");
    run(&mut r, "g 2");
    assert_eq!(dimmer(&mut r, 0), 255);
    let before = r.changes();
    for (value, out) in [(0.5, 128), (0.0, 0), (1.0, 255)] {
        moved(&mut r, "cc:1:1", value);
        assert_eq!(dimmer(&mut r, 0), out, "{value}");
    }
    assert_eq!(r.changes(), before);
}

#[test]
fn a_variable_fader_drives_the_size_of_an_effect() {
    let mut r = desk();
    for line in ["f 1", "dimmer 0", "wave dimmer 100", "size by fog level"] {
        run(&mut r, line);
    }
    run(&mut r, "map cc:1:1 variable fog level");
    let mut t = 0;
    let mut highest = |r: &mut Runner| {
        let all = (0..100).map(|_| {
            t += 37_000;
            dimmer(r, t)
        });
        all.max().unwrap()
    };
    let before = (r.show(), r.changes(), r.revision());
    for (value, least, most) in [(1.0, 250, 255), (0.0, 0, 0), (0.5, 124, 129)] {
        moved(&mut r, "cc:1:1", value);
        let top = highest(&mut r);
        assert!((least..=most).contains(&top), "{value}: {top}");
    }
    assert_eq!((r.show(), r.changes(), r.revision()), before);
}

#[test]
fn a_fader_for_what_is_gone_or_calculated_changes_nothing() {
    let mut r = by_hand(&desk(), |show| {
        show["controls"] = json!({
            "cc:1:1": { "fader": { "variable": 9 } },
            "cc:1:2": { "fader": { "variable": 2 } },
            "cc:1:3": { "fader": { "named": "master-9" } },
            "cc:1:4": { "fader": { "list": 9 } },
        });
    });
    let before = r.show();
    for n in 1..=4 {
        assert!(r.control(&format!("cc:1:{n}"), 0.3, 0).is_err(), "{n}");
    }
    assert_eq!(r.show(), before);
}

#[test]
fn an_input_that_is_not_mapped_and_a_wrong_value_do_nothing() {
    let mut r = desk();
    let before = r.show();
    assert_eq!(r.control("cc:1:1", 1.0, 0), Ok(None));
    assert_eq!(r.control("nonsense", 1.0, 0), Ok(None));
    run(&mut r, "map note:1:1 do blackout");
    let mapped = r.show();
    for value in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
        assert!(r.control("note:1:1", value, 0).is_err(), "{value}");
    }
    assert_eq!(r.show(), mapped);
    assert_ne!(mapped, before);
    assert!(!dark(&r));
}

fn dark(r: &Runner) -> bool {
    r.look(0).unwrap().blackout
}

#[test]
fn a_button_presses_and_lets_go_once() {
    let mut r = desk();
    run(&mut r, "map note:1:1 do blackout");
    // Nothing was pressed, so there is nothing to let go.
    run(&mut r, "map note:1:2 do clear");
    run(&mut r, "map note:1:2 let go blackout on");
    moved(&mut r, "note:1:2", 0.0);
    assert!(!dark(&r));
    // It is a switch, so a second press would show.
    for value in [0.5, 1.0, 0.7, 0.5] {
        moved(&mut r, "note:1:1", value);
        assert!(dark(&r), "{value}");
    }
    moved(&mut r, "note:1:1", 0.49);
    assert!(dark(&r));
    moved(&mut r, "note:1:1", 1.0);
    assert!(!dark(&r));
    moved(&mut r, "note:1:2", 1.0);
    moved(&mut r, "note:1:2", 0.0);
    assert!(dark(&r));
}

#[test]
fn a_press_that_fails_is_not_tried_again_until_let_go() {
    let mut r = desk();
    run(&mut r, "map note:1:1 do run Blue");
    run(&mut r, "delete macro Blue");
    assert!(r.control("note:1:1", 1.0, 0).is_err());
    assert_eq!(r.control("note:1:1", 1.0, 0), Ok(None));
    assert_eq!(r.control("note:1:1", 0.0, 0), Ok(None));
    assert!(r.control("note:1:1", 1.0, 0).is_err());
}

#[test]
fn a_button_that_was_mapped_anew_or_is_in_another_show_does_not_let_go() {
    let mut r = desk();
    run(&mut r, "map note:1:1 do clear");
    moved(&mut r, "note:1:1", 1.0);
    run(&mut r, "map note:1:1 let go blackout on");
    moved(&mut r, "note:1:1", 1.0);
    moved(&mut r, "note:1:1", 0.0);
    assert!(!dark(&r));

    moved(&mut r, "note:1:1", 1.0);
    let next = by_hand(&r, |_| {});
    r.change_show(next, "next", 0).unwrap();
    // Still down: it neither presses again nor lets go.
    moved(&mut r, "note:1:1", 1.0);
    moved(&mut r, "note:1:1", 0.0);
    assert!(!dark(&r));
    moved(&mut r, "note:1:1", 1.0);
    moved(&mut r, "note:1:1", 0.0);
    assert!(dark(&r));
}

#[test]
fn a_command_of_the_wrong_kind_in_a_show_file_is_not_run() {
    let text = |line: &str| json!({ "button": { "press": [{ "text": line }] } });
    let lines = [
        "save",
        " save  shows/x.json",
        "open! shows/x.json",
        "plugin mine on",
        "output 1 off",
        "store 3",
        "map cc:1:1 master",
        "undo",
        " redo ",
    ];
    let mut r = by_hand(&desk(), |show| {
        for (i, line) in lines.iter().enumerate() {
            show["controls"][format!("note:1:{i}")] = text(line);
        }
    });
    let before = r.show();
    for (i, line) in lines.iter().enumerate() {
        let e = r.control(&format!("note:1:{i}"), 1.0, 0).unwrap_err();
        assert!(!e.is_empty(), "{line}");
    }
    assert_eq!(r.show(), before);
}

#[test]
fn a_macro_or_song_that_an_input_runs_cannot_reach_files_or_the_output() {
    let steps = ["save", "output 1 off", "plugin mine on", "undo"];
    for step in steps {
        let mut r = by_hand(&desk(), |show| {
            show["macros"]["macro-1"] = json!([[{ "text": step }]]);
            show["songs"] = json!([{ "name": "One", "command": [{ "text": "run Blue" }] }]);
            show["controls"] = json!({
                "note:1:1": { "button": { "press": [{ "text": "run Blue" }] } },
                "note:1:2": { "button": { "press": [{ "text": "song next" }] } },
            });
        });
        let before = r.show();
        for input in ["note:1:1", "note:1:2"] {
            let e = r.control(input, 1.0, 0).unwrap_err();
            assert!(e.contains("an input cannot do this"), "{step}: {e}");
        }
        assert_eq!(r.show(), before, "{step}");
    }
}

#[test]
fn a_macro_that_waits_is_still_from_the_input_afterwards() {
    let mut r = by_hand(&desk(), |show| {
        show["macros"]["macro-1"] = json!([[{ "text": "wait 1" }], [{ "text": "output 1 off" }]]);
        show["controls"] = json!({
            "note:1:1": { "button": { "press": [{ "text": "run Blue" }] } },
        });
    });
    moved(&mut r, "note:1:1", 1.0);
    let wrong = r.go_on(r.due().unwrap(), 0);
    assert!(wrong[0].contains("an input cannot do this"), "{wrong:?}");
}

#[test]
fn a_macro_of_the_user_may_store_and_the_history_names_the_input() {
    let mut r = desk();
    for line in ["record", "f 1", "dimmer 100", "store 3", "clear", "macro S"] {
        run(&mut r, line);
    }
    run(&mut r, "delete cue 3");
    run(&mut r, "map note:1:1 do run S");
    moved(&mut r, "note:1:1", 1.0);
    assert_eq!(r.changes()[0]["from"], "input note:1:1");
    run(&mut r, "c 3");
    assert_eq!(dimmer(&mut r, 0), 255);
}

#[test]
fn a_macro_keeps_the_last_move_of_a_fader_and_no_variable() {
    let mut r = desk();
    run(&mut r, "map cc:1:1 master");
    run(&mut r, "map cc:1:2 variable fog level");
    run(&mut r, "record");
    for value in [0.1, 0.4, 0.25] {
        moved(&mut r, "cc:1:1", value);
        moved(&mut r, "cc:1:2", value);
    }
    let reply = run(&mut r, "macro Fade");
    assert!(reply.ends_with("has 1 steps"), "{reply}");
}

#[test]
fn a_button_cannot_take_back_that_an_output_was_turned_off() {
    let mut r = desk();
    run(&mut r, "output 1 off");
    for line in ["undo", "redo"] {
        let e = refused(&mut r, &format!("map note:1:1 do {line}"));
        assert!(e.starts_with("an input cannot do"), "{e}");
    }
    let mut r = by_hand(&r, |show| {
        show["controls"] = json!({
            "note:1:1": { "button": { "press": [{ "text": "undo" }] } },
        });
    });
    // So that there is something to undo.
    run(&mut r, "output 1 sacn");
    run(&mut r, "output 1 off");
    let before = r.show();
    assert!(r.control("note:1:1", 1.0, 0).is_err());
    assert_eq!(r.show(), before);
}

#[test]
fn a_song_that_an_input_plays_cannot_undo_or_reach_the_output() {
    for command in ["undo", " redo", "output 1 off", "save"] {
        let mut r = by_hand(&desk(), |show| {
            show["songs"] = json!([{ "name": "One", "command": [{ "text": command }] }]);
            show["controls"] = json!({
                "note:1:1": { "button": { "press": [{ "text": "song next" }] } },
            });
        });
        run(&mut r, "output 1 off");
        let before = r.show();
        assert!(r.control("note:1:1", 1.0, 0).is_err(), "{command}");
        assert_eq!(r.show(), before, "{command}");
    }
}

#[test]
fn an_input_that_is_down_when_it_becomes_a_button_does_not_press() {
    for before in [None, Some("master")] {
        let mut r = desk();
        if let Some(fader) = before {
            run(&mut r, &format!("map note:1:1 {fader}"));
        }
        moved(&mut r, "note:1:1", 1.0);
        run(&mut r, "map note:1:1 do blackout");
        run(&mut r, "map note:1:1 let go blackout");
        moved(&mut r, "note:1:1", 0.8);
        assert!(!dark(&r), "{before:?}");
        // It pressed nothing, so there is nothing to let go.
        moved(&mut r, "note:1:1", 0.0);
        assert!(!dark(&r), "{before:?}");
        moved(&mut r, "note:1:1", 1.0);
        assert!(dark(&r), "{before:?}");
    }
}

#[test]
fn the_state_gives_the_map() {
    let mut r = desk();
    assert_eq!(r.view(0).unwrap()["controls"], json!([]));
    for line in [
        "map osc:/fog variable fog level",
        "map cc:1:7 master",
        "map cc:1:8 level The songs",
        "map cc:1:9 master Back wall",
        "map note:1:36 do g 2",
        "map note:1:36 let go r 2",
    ] {
        run(&mut r, line);
    }
    let list = json!({ "list": 2 });
    let button = json!({ "button": {
        "press": [{ "text": "g" }, list],
        "release": [{ "text": "r" }, list],
    } });
    let one = |input: &str, control: Value, does: &str| json!({ "input": input, "control": control, "does": does });
    let view = r.view(0).unwrap();
    let all = view["controls"].as_array().unwrap();
    let fader = |of: Value| json!({ "fader": of });
    assert_eq!(
        all[0],
        one("cc:1:7", fader(json!("master")), "the grand master")
    );
    assert_eq!(
        all[1],
        one(
            "cc:1:8",
            fader(list.clone()),
            "the level of list 2 The songs"
        )
    );
    assert_eq!(
        all[2],
        one(
            "cc:1:9",
            fader(json!({ "named": "master-1" })),
            "master 1 Back wall"
        )
    );
    let does = all[3]["does"].as_str().unwrap();
    assert!(does.contains("When let go: "), "{does}");
    assert_eq!(all[3], one("note:1:36", button, does));
    assert_eq!(
        all[4],
        one(
            "osc:/fog",
            fader(json!({ "variable": 1 })),
            "variable 1 fog level"
        )
    );
    assert_eq!(all.len(), 5);
    assert_eq!(view["midi"]["own"], cfg!(any(target_os = "macos", windows)));

    // What is gone is still there to be removed.
    run(&mut r, "variable half off");
    run(&mut r, "variable 1 off");
    let view = r.view(0).unwrap();
    assert_eq!(view["controls"][4]["does"], "what it is for was deleted");
    run(&mut r, "map osc:/fog off");
    assert_eq!(r.view(0).unwrap()["controls"].as_array().unwrap().len(), 4);
}
