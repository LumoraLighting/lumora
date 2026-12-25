//! Effects in the show. Nothing is sent.

use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_engine::cues::CueList;
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const ONE: &str = "iforte-ltx-01";
const TWO: &str = "iforte-ltx-02";
/// The dimmers of the first two units in a frame.
const DIMMERS: [usize; 2] = [53, 107];
const S: i64 = 1_000_000;

fn open(show: &str) -> Result<Runner, String> {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0)
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

/// An effect of a kind, in a cycle of 2 s.
fn of(kind: Value) -> Value {
    json!({ "cycle": { "Time": 2 * S }, "seed": { "Number": 7 }, "kind": kind })
}

/// 1 s at `level`, then 1 s at nothing.
fn absolute(level: Value) -> Value {
    let action = |level| json!({ "fade_us": 0, "dwell_us": S, "levels": { "dimmer": level } });
    of(json!({ "Absolute": [action(level), action(json!({ "Value": 0 }))] }))
}

fn step(level: Value) -> Value {
    let step = json!({
        "units": [ONE, TWO, "iforte-ltx-02#1"],
        "step_us": S, "in_us": 0, "dwell_us": S, "decay_us": 0,
        "on": { "dimmer": level },
        "off": { "dimmer": { "Units": { ONE: 0, TWO: 100 } } },
    });
    of(json!({ "Step": { "steps": [step] } }))
}

fn relative() -> Value {
    of(json!({ "Relative": {
        "shape": { "points": [{ "x": -10000, "y": 0 }, { "x": 10000, "y": 10000 }] },
        "moves": { "Linear": { "dimmer": 16384 } },
    } }))
}

fn random() -> Value {
    of(json!({ "Random": { "dimmer": {
        "cycle": { "Time": S }, "speed_variance": 10, "phase": 0, "phase_variance": 10,
        "moves": false, "low": 0, "low_variance": 0, "high": 60000, "high_variance": 0,
        "ratio": 50, "ratio_variance": 0, "attack": 0, "decay": 0,
    } } }))
}

/// A cue in which units 1 and 2 play the effect with this engine number.
fn cues(number: i64) -> Value {
    let mut values = Vec::new();
    for unit in [ONE, TWO] {
        for (name, value) in [
            ("dimmer", 0),
            ("dimmer.effect", number),
            ("dimmer.form", 6),
            ("dimmer.amount", 65535),
            ("dimmer.speed", 10000),
        ] {
            values.push((unit, name, Some(value)));
        }
    }
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &values).unwrap();
    serde_json::from_str(&cues.dumps()).unwrap()
}

/// The dimmers of units 1 and 2 at this time, in percent.
fn dimmers(r: &mut Runner, at: i64) -> [u32; 2] {
    r.tick(at).unwrap();
    DIMMERS.map(|i| (u32::from(r.frames()[0][i]) * 100 + 127) / 255)
}

fn effects(r: &Runner) -> Value {
    r.view(0).unwrap()["effects"].clone()
}

fn saved(r: &Runner) -> Value {
    serde_json::from_str(&r.show()).unwrap()
}

/// Presets `Low` with 20 % and 60 %, and an effect that goes to it in cue 1.
fn with_preset(effect: Value) -> Runner {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "dimmer 20",
        "f 2",
        "dimmer 60",
        "preset Low",
        "clear",
    ] {
        say(&mut r, line);
    }
    let mut show = saved(&r);
    show["cues"] = cues(1);
    let mut r = open(&show.to_string()).unwrap();
    r.set_effect("Pulse", &effect, 0).unwrap();
    say(&mut r, "c 1");
    r
}

#[test]
fn one_of_each_kind_is_saved_and_opened() {
    let mut r = open("[]").unwrap();
    let kinds = [
        ("Up", absolute(json!({ "Value": 40000 }))),
        ("Steps", step(json!("Background"))),
        ("Ramp", relative()),
        ("Sparkle", random()),
    ];
    for (name, effect) in &kinds {
        r.set_effect(name, effect, 0).unwrap();
    }
    say(&mut r, "colour effect 2 3");
    say(&mut r, "note effect Ramp slow one");
    say(&mut r, "tag effect Ramp ballad");
    say(&mut r, "name effect 1 Rise");
    say(&mut r, "renumber effect Sparkle 9");
    assert_eq!(say(&mut r, "effects"), "1 Rise\n2 Steps\n3 Ramp\n9 Sparkle");
    let all = effects(&r);
    assert_eq!(all[1]["colour"], 3);
    assert_eq!(all[2]["note"], "slow one");
    assert_eq!(all[3]["number"], 9);
    assert_eq!(all[3]["engine_number"], 4);

    let show = r.show();
    let again = open(&show).unwrap();
    assert_eq!(effects(&again), all);
    assert_eq!(again.show(), show);
    assert_eq!(
        Show::loads(&show).unwrap(),
        Show::loads(&again.show()).unwrap()
    );

    // A change keeps the number that the engine knows it by.
    r.set_effect("1", &relative(), 0).unwrap();
    assert_eq!(effects(&r)[0]["engine_number"], 1);
    assert_eq!(effects(&r)[0]["name"], "Rise");
}

#[test]
fn broken_ones_are_refused() {
    let mut r = open("[]").unwrap();
    r.set_effect("Good", &relative(), 0).unwrap();
    let before = r.show();
    let mut unknown = relative();
    unknown["faster"] = json!(true);
    let mut endless = relative();
    endless["cycle"] = json!({ "Time": 0 });
    for bad in [
        json!({}),
        unknown,
        endless,
        absolute(json!({ "Preset": "preset-1" })),
        absolute(json!({ "Preset": "preset-1", "Value": 1 })),
        absolute(json!({ "Value": 70000 })),
        of(json!({ "Absolute": [] })),
        of(json!({ "Step": { "steps": [] } })),
        of(json!({ "Random": {} })),
    ] {
        assert!(r.set_effect("Bad", &bad, 0).is_err(), "{bad}");
        assert!(r.set_effect("Good", &bad, 0).is_err(), "{bad}");
        assert_eq!(r.show(), before);
    }
    // And in a file.
    let good: Value = serde_json::from_str(&before).unwrap();
    let broken = |change: &dyn Fn(&mut Value)| {
        let mut show = good.clone();
        change(&mut show);
        assert!(open(&show.to_string()).is_err(), "{show}");
    };
    broken(&|s| s["effects"]["effect-1"]["engine_number"] = json!(0));
    broken(&|s| s["effects"]["effect-1"]["more"] = json!(1));
    broken(&|s| s["effects"]["effect-1"]["effect"] = absolute(json!({ "Preset": "no" })));
    broken(&|s| s["effects"]["effect-2"] = s["effects"]["effect-1"].clone());
    broken(&|s| s["engine_numbers"] = json!(70000));
}

#[test]
fn a_number_of_the_engine_is_not_used_again() {
    let number = |r: &Runner, at: usize| effects(r)[at]["engine_number"].clone();
    let mut r = open("[]").unwrap();
    r.set_effect("a", &relative(), 0).unwrap();
    say(&mut r, "delete effect a");
    r.set_effect("b", &relative(), 0).unwrap();
    assert_eq!(number(&r, 0), 2);
    say(&mut r, "undo");
    r.set_effect("c", &relative(), 0).unwrap();
    assert_eq!(number(&r, 0), 3);

    // Also after a restart, and after going back over steps of before.
    let mut next = open(&r.show()).unwrap();
    let history = Packer::default().pack(r.history());
    assert_eq!(next.remember(&history), Ok(true));
    say(&mut next, "undo");
    say(&mut next, "undo");
    assert_eq!(effects(&next).as_array().unwrap().len(), 1);
    next.set_effect("d", &relative(), 0).unwrap();
    assert_eq!(number(&next, 1), 4);

    // Also when what was deleted is gone for good.
    for n in 0..51 {
        say(&mut next, &format!("f {}", n % 24 + 1));
        say(&mut next, &format!("group g{n}"));
        say(&mut next, &format!("delete group g{n}"));
    }
    say(&mut next, "delete effect d");
    say(&mut next, "delete effect a");
    let mut last = open(&next.show()).unwrap();
    last.set_effect("e", &relative(), 0).unwrap();
    assert_eq!(number(&last, 0), 5);
}

#[test]
fn one_that_a_cue_uses_is_deleted_and_brought_back() {
    let mut show = json!({ "cues": cues(1), "groups": {}, "presets": {} });
    let mut r = open(&show.to_string()).unwrap();
    r.set_effect("Up", &absolute(json!({ "Value": 65535 })), 0)
        .unwrap();
    say(&mut r, "c 1");
    assert_eq!(dimmers(&mut r, S / 2), [100, 100]);
    // A show that is opened sends it too.
    show = saved(&r);
    let mut again = open(&show.to_string()).unwrap();
    say(&mut again, "c 1");
    assert_eq!(dimmers(&mut again, S / 2), [100, 100]);

    assert_eq!(say(&mut r, "delete effect Up"), "effect Up deleted");
    assert_eq!(effects(&r), json!([]));
    assert_eq!(dimmers(&mut r, S / 2), [0, 0]);
    assert_eq!(say(&mut r, "deleted"), "1: effect 1 Up");
    let mut r = open(&r.show()).unwrap();
    assert_eq!(say(&mut r, "restore"), "effect 1 Up is back");
    assert_eq!(effects(&r)[0]["engine_number"], 1);
    say(&mut r, "c 1");
    assert_eq!(dimmers(&mut r, S / 2), [100, 100]);
}

#[test]
fn a_preset_that_is_a_level_is_followed() {
    let level = json!({ "Preset": "preset-1" });
    let mut r = with_preset(absolute(level.clone()));
    assert_eq!(dimmers(&mut r, S / 2), [20, 60]);
    // The show keeps the preset, not its values.
    assert_eq!(
        effects(&r)[0]["effect"]["kind"]["Absolute"][0]["levels"]["dimmer"],
        level
    );
    for line in ["f 1", "dimmer 80", "preset Low", "clear"] {
        say(&mut r, line);
    }
    assert_eq!(dimmers(&mut r, S / 2), [80, 60]);
    say(&mut r, "undo");
    say(&mut r, "undo");
    assert_eq!(dimmers(&mut r, S / 2), [20, 60]);
    let mut again = open(&r.show()).unwrap();
    say(&mut again, "c 1");
    assert_eq!(dimmers(&mut again, S / 2), [20, 60]);
}

#[test]
fn a_deleted_preset_leaves_its_values() {
    let level = json!({ "Preset": "preset-1" });
    let mut r = with_preset(absolute(level.clone()));
    let levels = |r: &Runner| effects(r)[0]["effect"]["kind"]["Absolute"][0]["levels"].clone();
    say(&mut r, "delete preset Low");
    assert!(levels(&r)["dimmer"]["Units"].is_object(), "{}", levels(&r));
    assert_eq!(dimmers(&mut r, S / 2), [20, 60]);
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "restore");
    assert_eq!(levels(&r)["dimmer"], level);
    // A deleted effect needs its preset.
    say(&mut r, "delete effect Pulse");
    say(&mut r, "delete preset Low");
    assert_eq!(
        r.command("restore 1", 0).unwrap_err(),
        "a preset of effect Pulse is deleted. Bring that back first"
    );
    say(&mut r, "restore");
    assert_eq!(say(&mut r, "restore"), "effect 1 Pulse is back");
}

#[test]
fn a_unit_that_leaves_the_patch_leaves_the_steps() {
    let mut r = open("[]").unwrap();
    r.set_effect("Steps", &step(json!({ "Value": 9 })), 0)
        .unwrap();
    say(&mut r, "unpatch 2");
    let step = &effects(&r)[0]["effect"]["kind"]["Step"]["steps"][0];
    assert_eq!(step["units"], json!([ONE]));
    assert_eq!(step["off"]["dimmer"], json!({ "Units": { ONE: 0 } }));
    say(&mut r, "undo");
    let units = &effects(&r)[0]["effect"]["kind"]["Step"]["steps"][0]["units"];
    assert_eq!(units.as_array().unwrap().len(), 3);
}

#[test]
fn an_older_show_opens_as_before() {
    for show in ["[]", r#"{"cues":[],"groups":{},"presets":{}}"#] {
        let r = open(show).unwrap();
        assert_eq!(effects(&r), json!([]));
        let now = saved(&r);
        assert!(now.get("effects").is_none() && now.get("engine_numbers").is_none());
    }
}

/// Effects with so many units in their steps that there is room for only `room`
/// more levels for single units.
fn full(r: &mut Runner, room: usize) {
    for n in 0..5 {
        let count = 100_000 - if n == 4 { room } else { 0 };
        let units: Vec<String> = (0..count).map(|u| format!("x{u}")).collect();
        let step = json!({
            "units": units, "step_us": S, "in_us": 0, "dwell_us": 0, "decay_us": 0,
            "on": {}, "off": {},
        });
        let effect = of(json!({ "Step": { "steps": [step] } }));
        r.set_effect(&format!("full{n}"), &effect, 0).unwrap();
    }
}

#[test]
fn levels_of_presets_count_and_none_is_left_out_silently() {
    let level = json!({ "Preset": "preset-1" });
    let mut r = open("[]").unwrap();
    for line in ["f 1 thru 2", "dimmer 20", "preset Low", "clear"] {
        say(&mut r, line);
    }
    full(&mut r, 1);
    // One value for all units takes no room.
    r.set_effect("Even", &absolute(level.clone()), 0).unwrap();
    let one = absolute(json!({ "Units": { ONE: 1 } }));
    r.set_effect("One", &one, 0).unwrap();
    say(&mut r, "delete effect One");

    // A change of the preset makes it need more, which is said.
    for line in ["f 1", "dimmer 20", "f 2", "dimmer 60"] {
        say(&mut r, line);
    }
    let reply = say(&mut r, "preset Low");
    assert!(reply.ends_with("so effect 6 Even is not played"), "{reply}");
    assert_eq!(effects(&r)[5]["left_out"], true);
    // Also a new one, or a change, that does not fit is refused.
    let before = r.show();
    for which in ["New", "Even"] {
        let error = r
            .set_effect(which, &absolute(level.clone()), 0)
            .unwrap_err();
        assert!(
            error.starts_with("there are at most 500000 levels"),
            "{error}"
        );
    }
    assert_eq!(r.show(), before);

    // The preset can be deleted all the same, and brought back.
    let reply = say(&mut r, "delete preset Low");
    assert!(
        reply.ends_with("so effect 6 Even got no values from it"),
        "{reply}"
    );
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "restore");
    let levels = &effects(&r)[5]["effect"]["kind"]["Absolute"][0]["levels"];
    assert_eq!(levels["dimmer"], level);
}

#[test]
fn a_preset_comes_back_after_a_unit_has_left() {
    let level = json!({ "Preset": "preset-1" });
    let mut r = with_preset(absolute(level.clone()));
    say(&mut r, "delete preset Low");
    say(&mut r, "unpatch 2");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "restore 1");
    let levels = &effects(&r)[0]["effect"]["kind"]["Absolute"][0]["levels"];
    assert_eq!(levels["dimmer"], level);
}

#[test]
fn undoing_a_new_effect_leaves_the_show_saved() {
    let mut r = open("[]").unwrap();
    r.saved();
    r.set_effect("a", &relative(), 0).unwrap();
    assert!(!r.is_saved());
    say(&mut r, "undo");
    assert!(r.is_saved());
    // Saved now, the number is in the file.
    let mut next = open(&r.show()).unwrap();
    next.set_effect("b", &relative(), 0).unwrap();
    assert_eq!(effects(&next)[0]["engine_number"], 2);
}
