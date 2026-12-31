//! Effects in the show. Nothing is sent.

use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_engine::cues::CueList;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types};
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

/// One key frame, which is at `level` all the time.
fn frames(level: Value) -> Value {
    of(json!({ "Frames": [{
        "start": 0, "fade": 0, "curve": "Linear", "size": 100,
        "levels": { "dimmer": level },
    }] }))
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

/// The 16 bit dimmers of units 1 to 4 at this time, in percent.
fn four(r: &mut Runner, at: i64) -> [u32; 4] {
    r.tick(at).unwrap();
    [53, 107, 161, 215].map(|i| {
        let frame = &r.frames()[0];
        let level = u32::from(frame[i - 1]) * 256 + u32::from(frame[i]);
        (level * 100 + 32767) / 65535
    })
}

/// What they are at each quarter of the first cycle, and a little after it.
fn quarters(r: &mut Runner) -> [[u32; 4]; 5] {
    [1, 3, 5, 7, 9].map(|n| four(r, n * S / 4))
}

/// A show with this effect, put on units 1 to 4.
fn on_four(effect: &Value) -> Runner {
    let mut r = open("[]").unwrap();
    r.set_effect("E", effect, 0).unwrap();
    say(&mut r, "f 1 thru 4");
    assert_eq!(say(&mut r, "effect 1"), "effect 1 E on 4 units");
    r
}

/// A step effect that lights unit 1, then 2, then 3, half a second each.
fn chase() -> Value {
    let steps = [ONE, TWO, "iforte-ltx-03"].map(|unit| {
        json!({
            "units": [unit], "step_us": S, "in_us": 0, "dwell_us": S, "decay_us": 0,
            "on": { "dimmer": { "Value": 65535 } }, "off": { "dimmer": { "Value": 0 } },
        })
    });
    let mut effect = of(json!({ "Step": { "steps": steps } }));
    effect["cycle"] = json!({ "Time": 3 * S });
    effect
}

fn full_level() -> Value {
    absolute(json!({ "Value": 65535 }))
}

/// The state of the running effect on the dimmer.
fn shown(r: &Runner) -> Value {
    let view = r.view(0).unwrap();
    let mut all = view["attributes"].as_array().unwrap().iter();
    all.find(|a| a["name"] == "dimmer").unwrap()["effect"].clone()
}

#[test]
fn an_absolute_effect_goes_over_four_units_in_the_order_selected() {
    let mut r = on_four(&full_level());
    let first = quarters(&mut r);
    assert_eq!(
        first,
        [
            [100, 0, 0, 0],
            [100, 100, 0, 0],
            [0, 100, 100, 0],
            [0, 0, 100, 100],
            [100, 0, 0, 100],
        ]
    );
    // In the other order the places are the other way round.
    let mut r = open("[]").unwrap();
    r.set_effect("E", &full_level(), 0).unwrap();
    say(&mut r, "f 4 3 2 1");
    say(&mut r, "effect E");
    for (at, want) in quarters(&mut r).into_iter().zip(first) {
        let mut want = want;
        want.reverse();
        assert_eq!(at, want);
    }
}

#[test]
fn a_relative_effect_moves_four_units_from_where_they_are() {
    let mut r = open("[]").unwrap();
    r.set_effect("E", &relative(), 0).unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "dimmer 20");
    say(&mut r, "effect 1");
    assert_eq!(
        quarters(&mut r),
        [
            [20, 20, 20, 20],
            [26, 20, 20, 20],
            [33, 26, 20, 20],
            [39, 33, 26, 20],
            [20, 39, 33, 26],
        ]
    );
}

#[test]
fn a_random_effect_tells_four_units_apart() {
    let mut r = on_four(&random());
    let all = quarters(&mut r);
    assert!(
        all.iter().any(|at| at.iter().any(|v| *v != at[0])),
        "{all:?}"
    );
}

#[test]
fn a_step_effect_goes_on_the_units_in_its_steps() {
    // Without a selection on all of them.
    let mut r = open("[]").unwrap();
    r.set_effect("Chase", &chase(), 0).unwrap();
    assert_eq!(say(&mut r, "effect 1"), "effect 1 Chase on 3 units");
    assert_eq!(
        [1, 3, 5].map(|n| four(&mut r, n * S / 2)),
        [[100, 0, 0, 0], [0, 100, 0, 0], [0, 0, 100, 0]]
    );
    // With one, on those of it that are in the steps.
    let mut r = open("[]").unwrap();
    r.set_effect("Chase", &chase(), 0).unwrap();
    say(&mut r, "f 4 2");
    assert_eq!(say(&mut r, "effect 1"), "effect 1 Chase on 1 units");
    assert_eq!(
        [1, 3, 5].map(|n| four(&mut r, n * S / 2)),
        [[0, 0, 0, 0], [0, 100, 0, 0], [0, 0, 0, 0]]
    );
    say(&mut r, "clear");
    say(&mut r, "f 4");
    assert_eq!(
        r.command("effect 1", 0).unwrap_err(),
        "none of the selected units is in the steps of effect 1 Chase"
    );
    // The other kinds need a selection.
    say(&mut r, "f 4");
    r.set_effect("Up", &full_level(), 0).unwrap();
    let mut r = open(&r.show()).unwrap();
    assert_eq!(
        r.command("effect Up", 0).unwrap_err(),
        "select units first, for example f 1 thru 12"
    );
}

#[test]
fn a_stored_cue_follows_a_change_of_the_effect() {
    let mut r = on_four(&full_level());
    say(&mut r, "store 1");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "c 1");
    assert_eq!(four(&mut r, S / 4), [100, 0, 0, 0]);
    let half = absolute(json!({ "Value": 32768 }));
    r.set_effect("E", &half, S / 4).unwrap();
    assert_eq!(four(&mut r, 3 * S / 4), [50, 50, 0, 0]);
}

#[test]
fn two_cues_have_their_own_size_and_rate_of_one_effect() {
    let mut r = on_four(&full_level());
    say(&mut r, "store 1");
    assert_eq!(say(&mut r, "effect size 50"), "size 50% on dimmer");
    assert_eq!(say(&mut r, "effect rate 200"), "rate 200% on dimmer");
    say(&mut r, "store 2");
    let show = r.show();
    let mut r = open(&show).unwrap();
    say(&mut r, "c 1");
    assert_eq!(four(&mut r, S / 4), [100, 0, 0, 0]);
    assert_eq!(four(&mut r, 3 * S / 4), [100, 100, 0, 0]);
    say(&mut r, "f 1 thru 4");
    assert_eq!(shown(&r)["to"], 100.0);
    let mut r = open(&show).unwrap();
    say(&mut r, "c 2");
    assert_eq!(four(&mut r, S / 8), [50, 0, 0, 0]);
    // Twice as fast.
    assert_eq!(four(&mut r, 3 * S / 8), [50, 50, 0, 0]);
    say(&mut r, "f 1 thru 4");
    assert_eq!(shown(&r)["to"].as_f64().map(f64::round), Some(50.0));
    for bad in [
        "effect size 0",
        "effect size 101",
        "effect rate 1000",
        "effect rate",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
}

#[test]
fn it_is_shown_ended_and_undone() {
    let mut r = open("[]").unwrap();
    r.set_effect("Rise", &full_level(), 0).unwrap();
    say(&mut r, "f 1 thru 4");
    let before = r.show();
    say(&mut r, "effect 1");
    assert_eq!(shown(&r)["name"], "library");
    assert_eq!(shown(&r)["library"], "Rise");
    let why = say(&mut r, "why 1 dimmer");
    assert!(
        why.contains("library effect 1 Rise moves it: set by hand"),
        "{why}"
    );

    let error = r.command("spread 50", 0).unwrap_err();
    assert!(error.contains("Grouping and Trail"), "{error}");
    let error = r.command("speed 60", 0).unwrap_err();
    assert!(error.contains("effect rate"), "{error}");
    say(&mut r, "beats 4 on 2");
    assert_eq!(shown(&r)["beats"], 4.0);
    assert_eq!(shown(&r)["master"], 2);

    assert_eq!(say(&mut r, "effect off"), "stopped dimmer");
    assert_eq!(four(&mut r, S / 4), [0; 4]);
    assert_eq!(shown(&r), Value::Null);
    assert_eq!(
        r.command("effect off", 0).unwrap_err(),
        "the selected units have no library effect"
    );
    say(&mut r, "undo");
    assert_eq!(shown(&r)["library"], "Rise");
    assert_eq!(say(&mut r, "stop"), "stopped dimmer");
    say(&mut r, "undo");
    say(&mut r, "undo");
    say(&mut r, "undo");
    assert_eq!(shown(&r), Value::Null);
    assert_eq!(four(&mut r, S / 4), [0; 4]);
    assert_eq!(r.show(), before);
}

#[test]
fn it_takes_the_place_of_a_phaser_and_the_other_way_round() {
    let mut r = open("[]").unwrap();
    r.set_effect("E", &full_level(), 0).unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "wave dimmer 100");
    say(&mut r, "store 1");
    say(&mut r, "effect 1");
    assert_eq!(shown(&r)["library"], "E");
    assert_eq!(four(&mut r, S / 4), [100, 0, 0, 0]);
    say(&mut r, "store 2");
    say(&mut r, "wave dimmer 100");
    assert_eq!(shown(&r)["name"], "wave");
    // Nothing of the rate and the place is kept.
    assert_eq!(shown(&r)["bpm"], 30.0);
    assert_eq!(shown(&r)["spread"], 100.0);
    say(&mut r, "store 3");
    assert_eq!(say(&mut r, "uses effect 1"), "effect 1 E is in cue 2");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "f 1 thru 4");
    for (cue, name) in [("c 1", "wave"), ("c 2", "library"), ("c 3", "wave")] {
        say(&mut r, cue);
        assert_eq!(shown(&r)["name"], name, "{cue}");
    }
}

#[test]
fn uses_tells_which_cues_presets_and_keys_have_it() {
    let mut r = on_four(&full_level());
    assert_eq!(
        say(&mut r, "uses effect E"),
        "no cue or preset has effect 1 E"
    );
    say(&mut r, "store 1");
    say(&mut r, "preset Moving");
    say(&mut r, "clear");
    say(&mut r, "f 1");
    say(&mut r, "dimmer 10");
    say(&mut r, "store 2");
    say(&mut r, "key F5 effect 1");
    say(&mut r, "renumber effect 1 7");
    let uses = say(&mut r, "uses effect 7");
    assert!(
        uses.starts_with("effect 7 E is in cue 1, cue 2, preset 1 Moving"),
        "{uses}"
    );
    assert!(uses.contains("F5"), "{uses}");
    // A preset gives it, and the key still puts it on.
    say(&mut r, "clear");
    say(&mut r, "f 1 thru 4");
    say(&mut r, "use 1");
    assert_eq!(four(&mut r, S / 4), [100, 0, 0, 0]);
}

#[test]
fn a_unit_without_the_attribute_is_left_as_it_is() {
    let load = |text| Profile::loads(text).unwrap();
    let types = Types::from([
        ("unit".to_string(), load(PROFILE)),
        (
            "rgb".to_string(),
            load(include_str!("../../profiles/generic-rgb.json")),
        ),
    ]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    say(&mut r, "patch 31 rgb 9.1");
    let zoom = json!({ "Value": 65535 });
    let action = json!({ "fade_us": 0, "dwell_us": S, "levels": { "zoom": zoom } });
    let effect = of(json!({ "Absolute": [action.clone(), action] }));
    r.set_effect("Zoom", &effect, 0).unwrap();
    say(&mut r, "f 31 1");
    assert_eq!(say(&mut r, "effect 1"), "effect 1 Zoom on 1 units");
    say(&mut r, "f 31");
    assert_eq!(
        r.command("effect 1", 0).unwrap_err(),
        "the selected units have nothing that effect 1 Zoom moves"
    );
}

#[test]
fn one_that_there_is_no_room_for_is_not_put_on() {
    let mut r = open("[]").unwrap();
    for line in ["f 1 thru 2", "dimmer 20", "preset Low", "clear"] {
        say(&mut r, line);
    }
    full(&mut r, 1);
    r.set_effect("Even", &absolute(json!({ "Preset": "preset-1" })), 0)
        .unwrap();
    for line in [
        "f 1",
        "dimmer 20",
        "f 2",
        "dimmer 60",
        "preset Low",
        "clear",
        "f 1",
    ] {
        say(&mut r, line);
    }
    let error = r.command("effect Even", 0).unwrap_err();
    assert!(error.ends_with("so effect 6 Even is not played"), "{error}");
}

#[test]
fn a_rate_is_refused_on_the_beat_and_putting_it_on_again_ends_that() {
    let mut r = on_four(&full_level());
    say(&mut r, "effect size 50");
    say(&mut r, "beats 4");
    let error = r.command("effect rate 200", 0).unwrap_err();
    assert!(error.contains("goes by beats"), "{error}");
    say(&mut r, "effect 1");
    assert_eq!(shown(&r)["beats"], Value::Null);
    assert_eq!(shown(&r)["to"].as_f64().map(f64::round), Some(50.0));
    say(&mut r, "effect rate 200");

    // Also one that was made in beats.
    let mut beats = full_level();
    beats["cycle"] = json!({ "Beats": { "beats": 200, "master": 1 } });
    let mut r = on_four(&beats);
    let error = r.command("effect rate 200", 0).unwrap_err();
    assert!(error.contains("goes by beats"), "{error}");
}

#[test]
fn a_unit_keeps_its_phaser_where_the_effect_gives_it_nothing() {
    // Levels for single units, and steps with something else for each.
    let each = absolute(json!({ "Units": { ONE: 65535 } }));
    let mut each = each;
    each["kind"]["Absolute"][1]["levels"]["dimmer"] = json!({ "Units": { ONE: 0 } });
    let step = |unit: &str, attribute: &str| {
        json!({
            "units": [unit], "step_us": S, "in_us": 0, "dwell_us": S, "decay_us": 0,
            "on": { attribute: { "Value": 65535 } }, "off": {},
        })
    };
    let steps = of(json!({ "Step": { "steps": [step(ONE, "dimmer"), step(TWO, "zoom")] } }));
    for (effect, reply) in [(each, "1 units"), (steps, "2 units")] {
        let mut r = open("[]").unwrap();
        r.set_effect("E", &effect, 0).unwrap();
        say(&mut r, "f 1 2");
        say(&mut r, "wave dimmer 100");
        assert_eq!(say(&mut r, "effect 1"), format!("effect 1 E on {reply}"));
        say(&mut r, "f 1");
        assert_eq!(shown(&r)["name"], "library");
        say(&mut r, "f 2");
        assert_eq!(shown(&r)["name"], "wave");
    }
}

#[test]
fn a_deleted_effect_is_not_shown_as_running() {
    let mut r = on_four(&full_level());
    say(&mut r, "store 1");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "c 1");
    say(&mut r, "f 1 thru 4");
    say(&mut r, "delete effect E");
    assert_eq!(shown(&r), Value::Null);
    let why = say(&mut r, "why 1 dimmer");
    assert!(!why.contains("moves it"), "{why}");
    assert!(
        why.contains("a deleted library effect is here and moves nothing"),
        "{why}"
    );
    say(&mut r, "undo");
    assert_eq!(shown(&r)["library"], "E");
}

#[test]
fn a_preset_for_all_gives_other_units_places_of_their_own() {
    for kind in ["global", "universal"] {
        let mut r = open("[]").unwrap();
        r.set_effect("E", &full_level(), 0).unwrap();
        say(&mut r, "f 1");
        say(&mut r, "effect 1");
        say(&mut r, &format!("preset Moving as {kind}"));
        say(&mut r, "clear");
        say(&mut r, "f 1 thru 4");
        say(&mut r, "use 1");
        say(&mut r, "store 1");
        let apart = [[100, 0, 0, 0], [100, 100, 0, 0]];
        let mut r = open(&r.show()).unwrap();
        say(&mut r, "c 1");
        assert_eq!([1, 3].map(|n| four(&mut r, n * S / 4)), apart, "{kind}");
    }
}

fn refused(r: &mut Runner, line: &str) -> String {
    let before = r.show();
    let error = r.command(line, 0).unwrap_err();
    assert_eq!(r.show(), before, "{line}");
    error
}

/// Whether the light is not the same all through the first seconds.
fn moves(r: &mut Runner) -> bool {
    let frames: Vec<_> = (1..16)
        .map(|n| {
            r.tick(n * S / 4).unwrap();
            r.frames()[0].to_vec()
        })
        .collect();
    frames.iter().any(|f| *f != frames[0])
}

#[test]
fn one_of_each_kind_is_made_and_moves() {
    for kind in ["step", "absolute", "linear", "focus", "colour", "random"] {
        let mut r = open("[]").unwrap();
        say(&mut r, "f 1 thru 4");
        assert_eq!(
            say(&mut r, &format!("effect 3 new {kind}")),
            format!("{kind} effect 3 Effect 3 made")
        );
        assert!(!moves(&mut r), "{kind}: making it puts it nowhere");
        let mut r = open(&r.show()).unwrap();
        say(&mut r, "f 1 thru 4");
        // An absolute one goes from 0 to what is there.
        say(&mut r, "dimmer 50");
        say(&mut r, "effect 3");
        assert!(moves(&mut r), "{kind}");
    }
}

#[test]
fn a_new_step_effect_has_a_step_for_each_selected_unit() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 3 1 2");
    say(&mut r, "effect 1 new step");
    let steps = effects(&r)[0]["effect"]["kind"]["Step"]["steps"].clone();
    let units: Vec<_> = (0..3).map(|i| steps[i]["units"][0].clone()).collect();
    assert_eq!(units, [json!("iforte-ltx-03"), json!(ONE), json!(TWO)]);
    say(&mut r, "effect 1");
    assert_eq!(
        [1, 3, 5].map(|n| four(&mut r, n * S / 4)),
        [[0, 0, 100, 0], [100, 0, 0, 0], [0, 100, 0, 0]]
    );
    // Other attributes, each once.
    say(&mut r, "effect 2 new absolute zoom iris zoom");
    let levels = &effects(&r)[1]["effect"]["kind"]["Absolute"][0]["levels"];
    let names: Vec<_> = levels.as_object().unwrap().keys().collect();
    assert_eq!(names, ["iris", "zoom"]);
}

#[test]
fn every_property_is_set_and_found_after_save_and_open() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    for line in [
        "effect 1 new step",
        "effect 2 new linear dimmer zoom",
        "effect 3 new focus",
        "effect 4 new random dimmer pan",
        "effect 5 new colour",
        "effect 1 set build on",
        "effect 1 set negative on",
        "effect 1 set time 4.5",
        "effect 1 set order reverse",
        "effect 2 set beats 2.5",
        "effect 2 set master 3",
        "effect 2 set order bounce",
        "effect 2 set run 3 cycles",
        "effect 2 set seed new",
        "effect 2 set grouping 2",
        "effect 2 set trail 25%",
        "effect 2 set shape saw up",
        "effect 2 set scale 50",
        "effect 3 set order random",
        "effect 3 set run 2.5",
        "effect 3 set seed 42",
        "effect 3 set trail solo",
        "effect 3 set shape figure-eight",
        "effect 3 set scale 100",
        "effect 4 set grouping 2",
        "effect 4 set dimmer speed 90",
        "effect 4 set dimmer speed variance 1",
        "effect 4 set dimmer phase 180",
        "effect 4 set dimmer phase variance 2",
        "effect 4 set dimmer low 10",
        "effect 4 set dimmer low variance 3",
        "effect 4 set dimmer high 80",
        "effect 4 set dimmer high variance 4",
        "effect 4 set dimmer ratio 30",
        "effect 4 set dimmer ratio variance 5",
        "effect 4 set dimmer attack 20",
        "effect 4 set dimmer decay 25",
        "effect 4 set pan beats 4",
        "effect 4 set pan master 2",
        "effect 5 set shape square",
        "effect 5 set scale 0",
    ] {
        say(&mut r, line);
    }
    let all = effects(&open(&r.show()).unwrap());
    assert_eq!(all, effects(&r));
    let of = |n: usize| all[n]["effect"].clone();
    // The numbers that the engine knows them by stay.
    assert_eq!(all[3]["engine_number"], 4);
    let step = of(0);
    assert_eq!(step["kind"]["Step"]["build"], true);
    assert_eq!(step["kind"]["Step"]["negative"], true);
    assert_eq!(step["cycle"], json!({ "Time": 4_500_000 }));
    assert_eq!(step["order"], "Reverse");
    let linear = of(1);
    assert_eq!(
        linear["cycle"],
        json!({ "Beats": { "beats": 250, "master": 3 } })
    );
    assert_eq!(linear["order"], "Bounce");
    assert_eq!(linear["run"], json!({ "Cycles": 3 }));
    assert_eq!(linear["seed"], "New");
    assert_eq!(linear["grouping"], json!({ "Of": 2 }));
    assert_eq!(linear["trail"], json!({ "Percent": 25 }));
    let relative = &linear["kind"]["Relative"];
    assert_eq!(relative["shape"]["points"].as_array().unwrap().len(), 2);
    assert_eq!(
        relative["moves"],
        json!({ "Linear": { "dimmer": 32768, "zoom": 32768 } })
    );
    let focus = of(2);
    assert_eq!(focus["order"], "Random");
    assert_eq!(focus["run"], json!({ "Time": 2_500_000 }));
    assert_eq!(focus["seed"], json!({ "Number": 42 }));
    assert_eq!(focus["trail"], "Solo");
    assert_eq!(
        focus["kind"]["Relative"]["moves"],
        json!({ "Focus": { "pan": 65535, "tilt": 65535 } })
    );
    let random = of(3);
    assert_eq!(random["grouping"], json!({ "Of": 2 }));
    assert_eq!(
        random["kind"]["Random"]["dimmer"],
        json!({
            "cycle": { "Time": 666_667 }, "speed_variance": 1, "phase": 180,
            "phase_variance": 2, "moves": false, "low": 6554, "low_variance": 3,
            "high": 52428, "high_variance": 4, "ratio": 30, "ratio_variance": 5,
            "attack": 20, "decay": 25,
        })
    );
    assert_eq!(
        random["kind"]["Random"]["pan"]["cycle"],
        json!({ "Beats": { "beats": 400, "master": 2 } })
    );
    let colour = &of(4)["kind"]["Relative"];
    assert_eq!(colour["shape"]["smooth"], false);
    assert_eq!(
        colour["moves"],
        json!({ "Colour": { "hue": 0, "saturation": 0 } })
    );
    // And back to what they were.
    for line in [
        "effect 2 set run on",
        "effect 2 set grouping spread",
        "effect 2 set trail even",
        "effect 2 set order forward",
    ] {
        say(&mut r, line);
    }
    let linear = &effects(&r)[1]["effect"];
    assert_eq!(linear["run"], "On");
    assert_eq!(linear["grouping"], "Spread");
    assert_eq!(linear["trail"], "Even");
}

#[test]
fn what_cannot_be_made_or_set_is_refused() {
    let mut r = open("[]").unwrap();
    assert!(refused(&mut r, "effect 1 new step").starts_with("select the units"));
    say(&mut r, "f 1 thru 4");
    for line in [
        "effect 1 new",
        "effect 1 new wobble",
        "effect 0 new linear",
        "effect 100000 new linear",
        "effect 1 new focus dimmer",
        "effect 1 new linear nothing",
        "effect 1 new linear gobo_wheel_1",
    ] {
        refused(&mut r, line);
    }
    say(&mut r, "effect 1 new step");
    say(&mut r, "effect 2 new linear");
    say(&mut r, "effect 3 new random");
    assert_eq!(
        refused(&mut r, "effect 1 new linear"),
        "there is an effect 1 already"
    );
    assert_eq!(
        refused(&mut r, "effect 1 set trail solo"),
        "a step effect has no trail. It has time, beats, master, order, run, seed, build, negative"
    );
    assert!(refused(&mut r, "effect 2 set build on").starts_with("a linear effect has no build"));
    let error = refused(&mut r, "effect 3 set order reverse");
    assert!(
        error.starts_with("a random effect has no order. It has run, seed, grouping, and for")
            && error.contains("(dimmer) speed"),
        "{error}"
    );
    assert!(refused(&mut r, "effect 3 set zoom low 1").starts_with("a random effect has no zoom"));
    assert!(refused(&mut r, "effect 3 set dimmer wobble 1").starts_with("dimmer takes one of"));
    assert_eq!(
        refused(&mut r, "effect 2 set master 2"),
        "it goes by time, so it has no speed master. Set beats first"
    );
    say(&mut r, "effect 3 set dimmer high 50");
    assert_eq!(
        refused(&mut r, "effect 3 set dimmer low 60"),
        "low is not above high"
    );
    say(&mut r, "effect 3 set dimmer attack 60");
    assert!(refused(&mut r, "effect 3 set dimmer decay 60").starts_with("attack and decay"));
    for line in [
        "effect 9 set time 1",
        "effect 2 set",
        "effect 2 set time",
        "effect 2 set time 0",
        "effect 2 set time 1e99",
        "effect 2 set time 1 2",
        "effect 2 set beats 0",
        "effect 2 set order up",
        "effect 2 set run 0 cycles",
        "effect 2 set seed 0",
        "effect 2 set grouping 0",
        "effect 2 set trail 201",
        "effect 2 set shape circle",
        "effect 2 set scale 101",
        "effect 1 set negative maybe",
        "effect 3 set dimmer speed 0",
        "effect 3 set dimmer phase 361",
        "effect 3 set dimmer low -1",
        "copy effect 9",
        "copy effect 1 2",
        "copy effect 1 x",
        "random dimmer 60 40",
        "random dimmer 0 101",
        "random nothing 0 100",
        "random dimmer 0",
    ] {
        refused(&mut r, line);
    }
}

#[test]
fn a_copy_is_one_of_its_own_and_keeps_presets_and_marks() {
    let mut r = with_preset(absolute(json!({ "Preset": "preset-1" })));
    say(&mut r, "colour effect 1 3");
    say(&mut r, "tag effect 1 ballad");
    assert_eq!(
        say(&mut r, "copy effect 1"),
        "effect 1 Pulse copied to effect 2 Pulse 2"
    );
    say(&mut r, "copy effect Pulse 7");
    let all = effects(&r);
    assert_eq!(all[2]["name"], "Pulse 3");
    assert_eq!(all[2]["number"], 7);
    assert_eq!(all[2]["engine_number"], 3);
    assert_eq!(all[1]["effect"], all[0]["effect"]);
    assert_eq!(all[1]["colour"], 3);
    assert_eq!(all[1]["tags"], json!(["ballad"]));
    say(&mut r, "effect 2 set time 8");
    assert_eq!(effects(&r)[0]["effect"], all[0]["effect"]);
    // The preset stays one through a change.
    assert_eq!(
        effects(&r)[1]["effect"]["kind"]["Absolute"][0]["levels"]["dimmer"],
        json!({ "Preset": "preset-1" })
    );
}

#[test]
fn random_makes_one_and_puts_it_on_the_selection_in_one_step() {
    let mut r = open("[]").unwrap();
    assert!(refused(&mut r, "random dimmer 0 100").starts_with("select units first"));
    say(&mut r, "f 1 thru 4");
    let before = r.show();
    assert_eq!(
        say(&mut r, "random dimmer 20 80"),
        "effect 1 Effect 1 made and put on 4 units"
    );
    assert_eq!(shown(&r)["library"], "Effect 1");
    let channel = effects(&r)[0]["effect"]["kind"]["Random"]["dimmer"].clone();
    assert_eq!([&channel["low"], &channel["high"]], [13107, 52428]);
    for n in 1..16 {
        let levels = four(&mut r, n * S / 4);
        assert!(levels.iter().all(|v| [20, 80].contains(v)), "{levels:?}");
    }
    assert!(moves(&mut r));
    say(&mut r, "undo");
    // The number of the engine stays taken, as for any effect.
    let mut after = saved(&r);
    after.as_object_mut().unwrap().remove("engine_numbers");
    assert_eq!(after, serde_json::from_str::<Value>(&before).unwrap());
    assert_eq!(shown(&r), Value::Null);
}

#[test]
fn a_change_is_one_step_and_running_cues_follow_it() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 1 new absolute");
    say(&mut r, "dimmer 80");
    say(&mut r, "effect 1");
    say(&mut r, "store 1");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "c 1");
    let slow = four(&mut r, S / 2);
    let before = r.show();
    say(&mut r, "effect 1 set time 1");
    assert_ne!(four(&mut r, 3 * S / 4), slow);
    say(&mut r, "undo");
    assert_eq!(r.show(), before);
    let kept = effects(&r);
    say(&mut r, "copy effect 1");
    say(&mut r, "undo");
    assert_eq!(effects(&r), kept);
    // A key keeps the effect, not its number.
    say(&mut r, "key F5 effect 1 set order reverse");
    say(&mut r, "renumber effect 1 6");
    assert!(r.show().contains("\"effect-1\""));
    say(&mut r, "delete effect 6");
    say(&mut r, "restore");
    assert_eq!(effects(&r)[0]["number"], 6);
}

#[test]
fn a_new_one_gets_a_free_name_after_a_renumber() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 2 new linear");
    say(&mut r, "renumber effect 2 1");
    assert_eq!(
        say(&mut r, "random dimmer 0 100"),
        "effect 2 Effect 2 2 made and put on 4 units"
    );
    assert_eq!(
        say(&mut r, "effect 3 new linear"),
        "linear effect 3 Effect 3 made"
    );
    say(&mut r, "renumber effect 3 9");
    assert_eq!(
        say(&mut r, "effect 3 new linear"),
        "linear effect 3 Effect 3 2 made"
    );
}

#[test]
fn copy_takes_a_name_of_more_words_before_a_number() {
    let mut r = open("[]").unwrap();
    for name in ["Big fire", "Pulse", "Pulse 2"] {
        r.set_effect(name, &relative(), 0).unwrap();
    }
    assert_eq!(
        say(&mut r, "copy effect Big fire"),
        "effect 1 Big fire copied to effect 4 Big fire 2"
    );
    assert_eq!(
        say(&mut r, "copy effect Big fire 8"),
        "effect 1 Big fire copied to effect 8 Big fire 3"
    );
    // There is one with this name, so it is not Pulse to number 2.
    assert_eq!(
        say(&mut r, "copy effect Pulse 2"),
        "effect 3 Pulse 2 copied to effect 9 Pulse 2 2"
    );
    assert_eq!(
        say(&mut r, "copy effect Pulse 2 20"),
        "effect 3 Pulse 2 copied to effect 20 Pulse 2 3"
    );
    assert_eq!(refused(&mut r, "copy effect Big ice"), "no effect Big ice");
}

#[test]
fn the_history_names_what_was_set() {
    let name = |line: &str| lumora_desk::actions::name_of(line).unwrap();
    assert_eq!(name("effect 1 set run on"), "How long an effect runs");
    assert_eq!(name("effect 1 set run 2.5"), "How long an effect runs");
    assert_eq!(
        name("effect 1 set run 3 cycles"),
        "How many cycles an effect runs"
    );
    for shape in ["sine", "saw up", "circle", "square"] {
        let line = format!("effect 1 set shape {shape}");
        assert_eq!(name(&line), "Shape of an effect");
    }
}

/// The pan of unit 1 at this time, in percent.
fn pan(r: &mut Runner, at: i64) -> u32 {
    r.tick(at).unwrap();
    let level = u32::from(r.frames()[0][0]) * 256 + u32::from(r.frames()[0][1]);
    (level * 100 + 32767) / 65535
}

/// Presets 1 to 3 with these pans on unit 1, and `effect 1` that moves pan and
/// tilt with three actions of one second.
fn three_positions() -> Runner {
    let mut r = open("[]").unwrap();
    for (name, pan) in [("Left", 20), ("Mid", 40), ("Right", 80)] {
        say(&mut r, "f 1");
        say(&mut r, &format!("pan {pan}"));
        say(&mut r, "tilt 30");
        say(&mut r, &format!("preset {name}"));
        say(&mut r, "clear");
    }
    say(&mut r, "effect 1 new absolute pan tilt");
    say(&mut r, "effect 1 action 3 insert");
    say(&mut r, "effect 1 action 1 thru 3 preset 1 thru 3");
    r
}

fn actions_of(r: &Runner) -> Value {
    effects(r)[0]["effect"]["kind"]["Absolute"].clone()
}

fn steps_of(r: &Runner) -> Value {
    effects(r)[0]["effect"]["kind"]["Step"]["steps"].clone()
}

/// One level of each action.
fn each(r: &Runner, attribute: &str) -> Vec<Value> {
    let actions = actions_of(r);
    let actions = actions.as_array().unwrap().iter();
    actions.map(|a| a["levels"][attribute].clone()).collect()
}

fn times(all: &Value, name: &str) -> Vec<i64> {
    let all = all.as_array().unwrap().iter();
    all.map(|a| a[name].as_i64().unwrap_or(-1)).collect()
}

fn cycle(r: &Runner) -> Value {
    effects(r)[0]["effect"]["cycle"]["Time"].clone()
}

/// Do it, and check that one undo takes all of it back.
fn one_step(r: &mut Runner, line: &str) {
    let before = r.show();
    say(r, line);
    let after = r.show();
    assert_ne!(after, before, "{line}");
    say(r, "undo");
    assert_eq!(r.show(), before, "{line}");
    say(r, "redo");
    assert_eq!(r.show(), after, "{line}");
}

#[test]
fn lamps_go_between_positions_from_presets_and_follow_them() {
    let mut r = three_positions();
    assert_eq!(cycle(&r), 3 * S);
    let preset = |n: u8| json!({ "Preset": format!("preset-{n}") });
    assert_eq!(each(&r, "pan"), [preset(1), preset(2), preset(3)]);
    assert_eq!(each(&r, "tilt"), [preset(1), preset(2), preset(3)]);
    say(&mut r, "f 1");
    say(&mut r, "effect 1");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    let mut r = open(&r.show()).unwrap();
    say(&mut r, "c 1");
    // It starts from where the lamp is, then goes round. Shown in the second
    // turn, at each half second.
    pan(&mut r, 0);
    let turn = |r: &mut Runner, from: i64| [0, 1, 2, 3, 4, 5].map(|n| pan(r, from + n * S / 2));
    assert_eq!(turn(&mut r, 4 * S), [20, 30, 40, 60, 80, 50]);
    for line in ["f 1", "pan 60", "preset Mid", "clear"] {
        say(&mut r, line);
    }
    assert_eq!(turn(&mut r, 7 * S), [20, 40, 60, 70, 80, 50]);
    // And it follows a change of the effect.
    say(&mut r, "effect 1 action 3 pan 0");
    assert_eq!(turn(&mut r, 10 * S), [20, 40, 60, 30, 0, 10]);
}

#[test]
fn a_range_of_presets_is_repeated_and_of_levels_spread() {
    let mut r = three_positions();
    say(&mut r, "effect 1 action 4 thru 7 insert");
    one_step(&mut r, "effect 1 action 1 thru 7 preset 3 thru 1");
    let preset = |n: u8| json!({ "Preset": format!("preset-{n}") });
    assert_eq!(each(&r, "pan"), [3, 2, 1, 3, 2, 1, 3].map(preset));
    say(&mut r, "effect 1 action 1 thru 7 preset Mid");
    assert_eq!(each(&r, "pan"), [2; 7].map(preset));
    one_step(&mut r, "effect 1 action 1 thru 4 dimmer 10 thru 100");
    let values = |all: &[u16]| {
        all.iter()
            .map(|v| json!({ "Value": v }))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        each(&r, "dimmer")[..4],
        values(&[6554, 26214, 45875, 65535])
    );
    say(&mut r, "effect 1 action 1 thru 2 dimmer dmx 0 thru 255");
    assert_eq!(each(&r, "dimmer")[..2], values(&[0, 65280]));
    say(&mut r, "effect 1 action 1 thru 3 pan -90 thru 90deg");
    let found = each(&r, "pan");
    let value = |n: usize| found[n]["Value"].as_i64().unwrap();
    assert!((value(1) - value(0) - (value(2) - value(1))).abs() <= 1);
    assert!(value(0) < value(1));
    one_step(&mut r, "effect 1 action 1 dimmer background");
    one_step(&mut r, "effect 1 action 2 dimmer background +10");
    one_step(&mut r, "effect 1 action 3 dimmer background -10");
    assert_eq!(
        each(&r, "dimmer")[..3],
        [
            json!("Background"),
            json!({ "Plus": 6554 }),
            json!({ "Minus": 6554 })
        ]
    );
}

#[test]
fn take_puts_in_the_programmer_for_each_unit_if_they_differ() {
    let mut r = three_positions();
    assert!(refused(&mut r, "effect 1 action 1 take").starts_with("the programmer has no values"));
    for line in ["f 1 2", "dimmer 50", "f 1", "pan 10", "f 2", "pan 70"] {
        say(&mut r, line);
    }
    one_step(&mut r, "effect 1 action 2 thru 3 take");
    let pans = json!({ "Units": { ONE: 6554, TWO: 45875 } });
    assert_eq!(each(&r, "pan")[1..], [pans.clone(), pans]);
    let half = json!({ "Value": 32768 });
    assert_eq!(each(&r, "dimmer")[1..], [half.clone(), half]);
    // What was not set stays.
    assert_eq!(each(&r, "tilt")[1], json!({ "Preset": "preset-2" }));
    assert_eq!(each(&r, "pan")[0], json!({ "Preset": "preset-1" }));
}

#[test]
fn actions_are_timed_inserted_and_deleted() {
    let mut r = three_positions();
    one_step(&mut r, "effect 1 action 2 time 0.5");
    one_step(&mut r, "effect 1 action 2 dwell 2");
    assert_eq!(cycle(&r), 4_500_000);
    one_step(&mut r, "effect 1 action 1 step 3");
    assert_eq!(times(&actions_of(&r), "step_us"), [3 * S, -1, -1]);
    assert_eq!(cycle(&r), 6_500_000);
    // A new one is like the one before, also in its preset.
    one_step(&mut r, "effect 1 action 3 insert");
    let preset = |n: u8| json!({ "Preset": format!("preset-{n}") });
    assert_eq!(each(&r, "pan"), [1, 2, 2, 3].map(preset));
    assert_eq!(times(&actions_of(&r), "dwell_us"), [0, 2 * S, 2 * S, 0]);
    assert_eq!(cycle(&r), 9 * S);
    // Before the first one is the last one.
    one_step(&mut r, "effect 1 action 1 insert");
    assert_eq!(each(&r, "pan"), [3, 1, 2, 2, 3].map(preset));
    one_step(&mut r, "effect 1 action 2 thru 4 delete");
    assert_eq!(each(&r, "pan"), [3, 3].map(preset));
    assert_eq!(cycle(&r), 2 * S);
    // Seconds are seconds also after the time of the cycle was set.
    say(&mut r, "effect 1 set time 4");
    say(&mut r, "effect 1 action 2 time 1");
    assert_eq!(times(&actions_of(&r), "fade_us"), [2 * S, S]);
    assert_eq!(cycle(&r), 3 * S);
    // In beats they are parts of the cycle.
    say(&mut r, "effect 1 set beats 4");
    say(&mut r, "effect 1 action 2 time 7");
    assert_eq!(times(&actions_of(&r), "fade_us"), [2 * S, 7 * S]);
}

#[test]
fn twelve_units_go_over_six_steps() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 6");
    say(&mut r, "effect 1 new step");
    say(&mut r, "f 1 thru 12");
    one_step(&mut r, "effect 1 step 1 thru 6 units");
    let steps = steps_of(&r);
    for i in 0..6 {
        let unit = |n: usize| format!("iforte-ltx-{n:02}");
        assert_eq!(steps[i]["units"], json!([unit(i + 1), unit(i + 7)]));
    }
    assert_eq!(say(&mut r, "effect 1"), "effect 1 Effect 1 on 12 units");
    assert_eq!(four(&mut r, S / 4), [100, 0, 0, 0]);
    assert_eq!(four(&mut r, 3 * S / 4), [0, 100, 0, 0]);
    say(&mut r, "f 3 4");
    one_step(&mut r, "effect 1 step 1 units");
    assert_eq!(
        steps_of(&r)[0]["units"],
        json!(["iforte-ltx-03", "iforte-ltx-04"])
    );
    assert_eq!(four(&mut r, S / 4 + 3 * S), [0, 0, 100, 100]);
}

#[test]
fn steps_have_states_times_and_are_inserted_and_deleted() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1");
    say(&mut r, "pan 20");
    say(&mut r, "preset Left");
    say(&mut r, "clear");
    say(&mut r, "f 1 thru 3");
    say(&mut r, "effect 1 new step");
    one_step(&mut r, "effect 1 step 1 thru 3 on dimmer 20 thru 60");
    one_step(&mut r, "effect 1 step 2 off dimmer background +10");
    one_step(&mut r, "effect 1 step 2 on preset Left");
    let steps = steps_of(&r);
    assert_eq!(steps[0]["on"]["dimmer"], json!({ "Value": 13107 }));
    assert_eq!(steps[1]["on"]["dimmer"], json!({ "Value": 26214 }));
    assert_eq!(steps[1]["on"]["pan"], json!({ "Preset": "preset-1" }));
    assert_eq!(steps[1]["off"]["dimmer"], json!({ "Plus": 6554 }));
    for (word, name) in [
        ("step", "step_us"),
        ("in", "in_us"),
        ("dwell", "dwell_us"),
        ("decay", "decay_us"),
    ] {
        one_step(&mut r, &format!("effect 1 step 2 {word} 0.25"));
        assert_eq!(times(&steps_of(&r), name)[1], S / 4);
    }
    assert_eq!(cycle(&r), 1_250_000);
    one_step(&mut r, "effect 1 step 3 insert");
    let steps = steps_of(&r);
    assert_eq!(steps[2], steps[1]);
    assert_eq!(cycle(&r), 1_500_000);
    one_step(&mut r, "effect 1 step 5 thru 6 insert");
    assert_eq!(steps_of(&r)[5], steps_of(&r)[3]);
    one_step(&mut r, "effect 1 step 1 thru 5 delete");
    assert_eq!(steps_of(&r).as_array().unwrap().len(), 1);
    assert_eq!(cycle(&r), S / 2);
}

#[test]
fn what_cannot_be_done_with_actions_and_steps_is_refused() {
    let mut r = three_positions();
    say(&mut r, "f 1 2");
    say(&mut r, "effect 2 new step");
    say(&mut r, "effect 3 new linear");
    assert_eq!(
        refused(&mut r, "effect 3 action 1 dimmer 1"),
        "effect 3 Effect 3 is of the kind linear. action is for the kind absolute"
    );
    assert!(refused(&mut r, "effect 1 step 1 units").contains("of the kind absolute"));
    assert_eq!(
        refused(&mut r, "effect 1 action 4 dimmer 1"),
        "effect 1 Effect 1 has 3 actions"
    );
    assert_eq!(
        refused(&mut r, "effect 1 action 5 insert"),
        "effect 1 Effect 1 has 3 actions"
    );
    assert_eq!(
        refused(&mut r, "effect 1 action 1 thru 48 insert"),
        "effect 1 Effect 1 can have 50 actions"
    );
    assert_eq!(
        refused(&mut r, "effect 2 step 1 thru 99 insert"),
        "effect 2 Effect 2 can have 100 steps"
    );
    assert!(refused(&mut r, "effect 1 action 1 thru 2 delete").contains("2 to 50 actions"));
    assert!(refused(&mut r, "effect 2 step 1 thru 2 delete").contains("1 to 100 steps"));
    assert!(refused(&mut r, "effect 1 action 1 dimmer 10 thru 100").starts_with("thru spreads"));
    for line in [
        "effect 1 action 0 dimmer 1",
        "effect 1 action 51 insert",
        "effect 1 action 2 thru 1 delete",
        "effect 1 action 1 thru 999999999 dimmer 1",
        "effect 1 action 1 dimmer",
        "effect 1 action 1 dimmer 101",
        "effect 1 action 1 nothing 1",
        "effect 1 action 1 dimmer background 10",
        "effect 1 action 1 dimmer background +101",
        "effect 1 action 1 preset",
        "effect 1 action 1 preset 9",
        "effect 1 action 1 preset 7 thru 9",
        "effect 1 action 1 time -1",
        "effect 1 action 1 time 86401",
        "effect 1 action 1 time 0",
        "effect 1 action 1 in 1",
        "effect 1 action 1 on dimmer 1",
        "effect 1 action 1 units",
        "effect 9 action 1 take",
        "effect 2 step 1 dimmer 1",
        "effect 2 step 1 take",
        "effect 2 step 1 time 1",
        "effect 2 step 1 step 0",
    ] {
        refused(&mut r, line);
    }
    say(&mut r, "f 1");
    assert!(refused(&mut r, "effect 2 step 1 thru 2 units").starts_with("select at least 2"));
    say(&mut r, "f none");
    assert!(refused(&mut r, "effect 2 step 1 units").starts_with("select units first"));
}

#[test]
fn keys_and_history_know_actions_and_steps() {
    let mut r = three_positions();
    say(&mut r, "key F5 effect 1 action 1 preset 2");
    say(&mut r, "renumber effect 1 6");
    say(&mut r, "renumber preset 2 8");
    assert!(r.show().contains("\"preset-2\""));
    let keys = r.view(0).unwrap()["keys"].clone();
    let mut keys = keys.as_array().unwrap().iter();
    let line = keys.find(|k| k["key"] == "F5").unwrap()["line"].clone();
    assert_eq!(line, "effect 6 action 1 preset 8");
    say(&mut r, line.as_str().unwrap());
    assert_eq!(each(&r, "pan")[0], json!({ "Preset": "preset-2" }));
    let name = |line: &str| lumora_desk::actions::name_of(line).unwrap();
    for (line, found) in [
        (
            "effect 1 action 1 thru 3 preset 1 thru 3",
            "Preset in an action of an effect",
        ),
        (
            "effect 1 action 1 dimmer 50",
            "Level in an action of an effect",
        ),
        (
            "effect 1 action 1 dwell 2",
            "Times of an action of an effect",
        ),
        ("effect 1 step 1 step 2", "Times of a step of an effect"),
        (
            "effect 1 step 1 on dimmer background +10",
            "Background level in a step of an effect",
        ),
        (
            "effect 1 step 1 thru 6 units",
            "Units of a step of an effect",
        ),
        ("effect 1", "Put an effect of the library on the units"),
    ] {
        assert_eq!(name(line), found, "{line}");
    }
}

#[test]
fn a_deleted_preset_comes_back_to_the_actions_that_had_it() {
    let preset = |n: u8| json!({ "Preset": format!("preset-{n}") });
    for (line, back) in [
        ("effect 1 action 1 insert", &[3, 1, 2, 3][..]),
        ("effect 1 action 3 insert", &[1, 2, 2, 3]),
        ("effect 1 action 1 delete", &[2, 3]),
        ("effect 1 action 3 delete", &[1, 2]),
    ] {
        let mut r = three_positions();
        say(&mut r, "delete preset 2");
        say(&mut r, line);
        let mut r = open(&r.show()).unwrap();
        say(&mut r, "restore");
        let back: Vec<_> = back.iter().map(|&n| preset(n)).collect();
        assert_eq!(each(&r, "pan"), back, "{line}");
    }
    let mut r = three_positions();
    say(&mut r, "f 1 thru 2");
    say(&mut r, "effect 2 new step");
    say(&mut r, "effect 2 step 2 on preset 2");
    say(&mut r, "delete preset 2");
    say(&mut r, "effect 2 step 1 insert");
    say(&mut r, "restore");
    let steps = effects(&r)[1]["effect"]["kind"]["Step"]["steps"].clone();
    assert_eq!(steps[0]["on"]["pan"], preset(2));
    assert_eq!(steps[2]["on"]["pan"], preset(2));
    assert_eq!(steps[1]["on"].get("pan"), None);
}

#[test]
fn take_keeps_the_level_of_the_units_that_were_not_set() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 1 new absolute");
    say(&mut r, "effect 1 action 1 dimmer 80");
    say(&mut r, "f 1 2");
    say(&mut r, "dimmer 20");
    one_step(&mut r, "effect 1 action 1 take");
    let level = each(&r, "dimmer")[0]["Units"].clone();
    assert_eq!(level.as_object().unwrap().len(), 24);
    assert_eq!([&level[ONE], &level[TWO]], [13107, 13107]);
    assert_eq!(level["iforte-ltx-03"], 52428);
    // Again, over a level for each unit.
    say(&mut r, "clear");
    say(&mut r, "f 3");
    say(&mut r, "dimmer 40");
    say(&mut r, "effect 1 action 1 take");
    let level = each(&r, "dimmer")[0]["Units"].clone();
    assert_eq!([&level[ONE], &level["iforte-ltx-03"]], [13107, 26214]);
    assert_eq!(level["iforte-ltx-04"], 52428);
    // Background cannot be for some units only.
    assert!(refused(&mut r, "effect 1 action 2 take").starts_with("dimmer is background there"));
    say(&mut r, "f all");
    say(&mut r, "dimmer 50");
    say(&mut r, "effect 1 action 2 take");
    assert_eq!(each(&r, "dimmer")[1], json!({ "Value": 32768 }));
}

#[test]
fn a_range_of_presets_is_not_for_one_action() {
    let mut r = three_positions();
    assert!(refused(&mut r, "effect 1 action 1 preset 1 thru 3").starts_with("thru spreads"));
}

#[test]
fn an_attribute_new_in_an_effect_runs_after_it_is_put_on_again() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 1 new absolute");
    say(&mut r, "effect 1");
    say(&mut r, "store 1");
    say(&mut r, "effect 1 action 1 pan 10");
    say(&mut r, "effect 1 action 2 pan 90");
    say(&mut r, "clear");
    say(&mut r, "c 1");
    let start = pan(&mut r, 0);
    assert_eq!(pan(&mut r, 3 * S), start);
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 1");
    say(&mut r, "store 1");
    say(&mut r, "clear");
    say(&mut r, "c 1");
    let found = [6, 7, 8, 9].map(|n| pan(&mut r, n * S / 2));
    assert!(found.iter().any(|&p| p != start), "{found:?}");
    let help = lumora_desk::actions::help("effect").unwrap();
    assert!(help.contains("put it on again"));
}

#[test]
fn the_desk_is_told_what_runs_on_the_selection() {
    let mut r = open("{}").unwrap();
    say(&mut r, "effect 1 new random");
    say(&mut r, "effect 2 new focus");
    say(&mut r, "f 1 thru 2");
    say(&mut r, "effect 1");
    say(&mut r, "effect size 40");
    let view = r.view(0).unwrap();
    assert_eq!(view["effects"][0]["on"], true);
    assert_eq!(view["effects"][1].get("on"), None);
    assert_eq!(view["library_on"]["rate"], 100.0);
    assert!((view["library_on"]["size"].as_f64().unwrap() - 40.0).abs() < 0.01);
    // Not on all of them.
    say(&mut r, "f 1 thru 3");
    assert_eq!(r.view(0).unwrap()["effects"][0].get("on"), None);
    // On the beat a rate does not count.
    say(&mut r, "effect 2 set beats 4");
    say(&mut r, "effect 2");
    say(&mut r, "beats pan keep on 2");
    let view = r.view(0).unwrap();
    assert_eq!(view["library_on"]["rate"], Value::Null);
    let all = view["attributes"].as_array().unwrap();
    let pan = all.iter().find(|a| a["name"] == "pan").unwrap();
    assert_eq!(pan["effect"]["rate"], Value::Null);
    assert_eq!(pan["effect"]["master"], 2);
    say(&mut r, "effect off");
    assert_eq!(r.view(0).unwrap()["library_on"], Value::Null);
}

#[test]
fn channels_are_added_and_removed_each_as_one_step() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 1 new random dimmer");
    say(&mut r, "effect 2 new focus");
    let channels = |r: &Runner| effects(r)[0]["effect"]["kind"]["Random"].clone();
    let one = channels(&r);
    say(&mut r, "effect 1 add pan");
    let two = channels(&r);
    assert_eq!(two["dimmer"], one["dimmer"]);
    assert_eq!(two["pan"], one["dimmer"]);
    assert_eq!(effects(&open(&r.show()).unwrap()), effects(&r));
    say(&mut r, "undo");
    assert_eq!(channels(&r), one);
    say(&mut r, "redo");
    say(&mut r, "effect 1 remove dimmer");
    assert_eq!(channels(&r), json!({ "pan": two["pan"] }));
    say(&mut r, "undo");
    assert_eq!(channels(&r), two);
    let before = r.show();
    for (line, why) in [
        ("effect 1 add pan", "has pan already"),
        ("effect 1 add nothing", "no lamp has a nothing"),
        ("effect 1 remove zoom", "has no channel zoom"),
        ("effect 2 add zoom", "is for the kind random"),
        ("effect 2 remove pan", "is for the kind random"),
        ("effect 9 add zoom", "no effect 9"),
        ("effect 1 add", "wrong use"),
        ("effect 1 remove pan dimmer", "wrong use"),
    ] {
        let said = refused(&mut r, line);
        assert!(said.contains(why), "{line}: {said}");
    }
    assert_eq!(r.show(), before);
    say(&mut r, "effect 1 remove pan");
    assert_eq!(
        refused(&mut r, "effect 1 remove dimmer"),
        "a random effect has at least one channel"
    );
}

#[test]
fn one_scale_is_set_or_all_of_them() {
    let mut r = open("[]").unwrap();
    say(&mut r, "effect 1 new focus");
    say(&mut r, "effect 2 new linear dimmer zoom");
    say(&mut r, "effect 3 new colour");
    say(&mut r, "effect 1 set scale tilt 100");
    say(&mut r, "effect 2 set scale zoom 0");
    say(&mut r, "effect 3 set scale hue 50");
    let moves = |r: &Runner, n: usize| effects(r)[n]["effect"]["kind"]["Relative"]["moves"].clone();
    assert_eq!(
        moves(&r, 0),
        json!({ "Focus": { "pan": 16384, "tilt": 65535 } })
    );
    assert_eq!(
        moves(&r, 1),
        json!({ "Linear": { "dimmer": 16384, "zoom": 0 } })
    );
    assert_eq!(
        moves(&r, 2),
        json!({ "Colour": { "hue": 32768, "saturation": 16384 } })
    );
    assert_eq!(
        refused(&mut r, "effect 1 set scale hue 5"),
        "it has no hue scale. It has pan, tilt"
    );
    refused(&mut r, "effect 1 set scale pan 101");
}

#[test]
fn the_desk_tells_what_a_channel_can_be_added_for() {
    let mut r = open("[]").unwrap();
    say(&mut r, "effect 1 new random dimmer");
    let all = r.view(0).unwrap()["attributes"].as_array().unwrap().clone();
    assert!(all.iter().any(|a| a["moveable"] == false));
    for a in all {
        let name = a["name"].as_str().unwrap();
        if name == "dimmer" {
            continue;
        }
        let line = format!("effect 1 add {name}");
        if a["moveable"] == true {
            say(&mut r, &line);
        } else {
            assert!(refused(&mut r, &line).starts_with("no lamp has"), "{name}");
        }
    }
}

#[test]
fn a_shape_of_its_own_is_followed_saved_and_undone() {
    let mut r = open("[]").unwrap();
    r.set_effect("E", &relative(), 0).unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "dimmer 20");
    say(&mut r, "effect 1");
    let before = r.show();
    let was = quarters(&mut r);
    // Up in the first half of the cycle and down in the second, at the scale of
    // 25 percent.
    assert_eq!(
        say(&mut r, "effect 1 shape -100,0 -50,100 0,0 50,-50.0"),
        "effect 1 E: a shape of 4 points"
    );
    let of = |r: &Runner| effects(r)[0]["effect"]["kind"]["Relative"]["shape"].clone();
    let drawn = json!({ "smooth": false, "points": [
        { "x": -10000, "y": 0 }, { "x": -5000, "y": 10000 },
        { "x": 0, "y": 0 }, { "x": 5000, "y": -5000 },
    ] });
    assert_eq!(of(&r), drawn);
    // The cycle of 2 s started at the first tick, so unit 1 is at the top here and
    // at the bottom a second later.
    assert_eq!(four(&mut r, 11 * S / 4)[0], 45);
    assert_eq!(four(&mut r, 15 * S / 4)[0], 7);
    let again = open(&r.show()).unwrap();
    assert_eq!(of(&again), drawn);
    // One step.
    say(&mut r, "undo");
    assert_eq!(r.show(), before);
    assert_eq!(quarters(&mut r), was);
    say(&mut r, "redo");
    assert_eq!(of(&r), drawn);
}

#[test]
fn shapes_that_cannot_be_are_refused() {
    let mut r = open("[]").unwrap();
    say(&mut r, "f 1 thru 4");
    say(&mut r, "effect 1 new linear dimmer");
    say(&mut r, "effect 2 new focus");
    say(&mut r, "effect 3 new step dimmer");
    say(&mut r, "effect 4 new random dimmer");
    say(&mut r, "effect 5 new absolute dimmer");
    let before = r.show();
    let points = |n: usize| vec!["0,0"; n].join(" ");
    let cases = [
        ("shape".to_string(), "wrong use of effect"),
        ("shape 0,0".into(), "a shape has 2 to 64 points"),
        (
            format!("shape {}", points(65)),
            "a shape has 2 to 64 points",
        ),
        ("shape 0,0 101,0".into(), "101 is not from -100 to 100"),
        (
            "shape 0,0 0,-100.1".into(),
            "-100.1 is not from -100 to 100",
        ),
        ("shape 0,0 0,nan".into(), "nan is not from -100 to 100"),
        ("shape 0,0 a,0".into(), "a is not a number"),
        ("shape 0,0 50".into(), "50 is not a point"),
        ("shape 0,0 1,2,3".into(), "2,3 is not a number"),
        ("shape 50,0 -50,0".into(), "x is the time here"),
    ];
    for (words, why) in cases {
        let line = format!("effect 1 {words}");
        let error = r.command(&line, 0).unwrap_err();
        assert!(error.contains(why), "{line}: {error}");
    }
    for (number, why) in [
        (3, "a step effect has no shape"),
        (4, "a random effect has no shape"),
        (5, "an absolute effect has no shape"),
    ] {
        let line = format!("effect {number} shape 0,0 100,100");
        assert_eq!(r.command(&line, 0).unwrap_err(), why);
    }
    assert!(r.command("effect 9 shape 0,0 100,100", 0).is_err());
    assert_eq!(r.show(), before);
    // Around, x can go back. 64 points are the most.
    say(&mut r, "effect 2 shape 50,0 -50,0");
    say(&mut r, &format!("effect 1 shape {}", points(64)));
}

#[test]
fn key_frames_are_named_as_such_and_have_no_shape() {
    let mut r = open("[]").unwrap();
    r.set_effect("Keys", &frames(json!({ "Value": 1 })), 0)
        .unwrap();
    let before = r.show();
    let has = "a key frames effect has no";
    let all = "It has time, beats, master, order, run, seed, grouping, trail";
    for (line, error) in [
        ("effect 1 set shape sine", format!("{has} shape. {all}")),
        ("effect 1 set scale 50", format!("{has} scale. {all}")),
        ("effect 1 shape 0,0 100,100", format!("{has} shape")),
        (
            "effect 1 action 1 fade 1",
            "effect 1 Keys is of the kind key frames. action is for the kind absolute".into(),
        ),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), error, "{line}");
    }
    assert_eq!(r.show(), before);
    say(&mut r, "effect 1 set trail solo");
    assert_eq!(effects(&r)[0]["effect"]["trail"], "Solo");
}

/// As [`frames`], in the second of two layers. The first is only for pan.
fn layers(level: Value) -> Value {
    let frame =
        |levels| json!({ "start": 0, "fade": 0, "curve": "Linear", "size": 100, "levels": levels });
    of(json!({ "Frames": { "overlap": 100, "layers": [
        { "frames": [frame(json!({ "pan": { "Value": 1 } }))] },
        { "frames": [frame(json!({ "dimmer": level }))] },
    ] } }))
}

#[test]
fn layers_go_on_the_selected_units_and_lose_those_that_leave() {
    let mut r = open("[]").unwrap();
    let level = json!({ "Units": { ONE: 65535, TWO: 65535 } });
    r.set_effect("Keys", &layers(level.clone()), 0).unwrap();
    say(&mut r, "f 1 thru 2");
    assert_eq!(say(&mut r, "effect 1"), "effect 1 Keys on 2 units");
    assert_eq!(dimmers(&mut r, 0), [100, 0]);
    assert_eq!(dimmers(&mut r, 3 * S / 2), [100, 100]);
    say(&mut r, "unpatch 2");
    let levels = |r: &Runner| {
        let kind = &effects(r)[0]["effect"]["kind"];
        kind["Frames"]["layers"][1]["frames"][0]["levels"]["dimmer"].clone()
    };
    assert_eq!(levels(&r), json!({ "Units": { ONE: 65535 } }));
    say(&mut r, "undo");
    assert_eq!(levels(&r), level);
}

#[test]
fn wrong_key_frames_are_refused_with_what_is_wrong() {
    let mut r = open("[]").unwrap();
    let mut effect = frames(json!({ "Value": 1 }));
    effect["kind"]["Frames"][0]["curve"] = json!("Lin");
    let error = r.set_effect("Keys", &effect, 0).unwrap_err();
    assert!(error.contains("unknown variant `Lin`"), "{error}");
}

#[test]
fn key_frames_go_on_the_selected_units() {
    let mut r = open("[]").unwrap();
    r.set_effect("Keys", &frames(json!({ "Value": 65535 })), 0)
        .unwrap();
    say(&mut r, "f 1 thru 2");
    assert_eq!(say(&mut r, "effect 1"), "effect 1 Keys on 2 units");
    // The second starts half a cycle after the first.
    assert_eq!(dimmers(&mut r, 0), [100, 0]);
    assert_eq!(dimmers(&mut r, 3 * S / 2), [100, 100]);
}

#[test]
fn a_unit_that_leaves_the_patch_leaves_the_key_frames() {
    let mut r = open("[]").unwrap();
    let level = json!({ "Units": { ONE: 1, TWO: 2 } });
    r.set_effect("Keys", &frames(level.clone()), 0).unwrap();
    say(&mut r, "unpatch 2");
    let levels = |r: &Runner| effects(r)[0]["effect"]["kind"]["Frames"][0]["levels"].clone();
    assert_eq!(levels(&r)["dimmer"], json!({ "Units": { ONE: 1 } }));
    say(&mut r, "undo");
    assert_eq!(levels(&r)["dimmer"], level);
}

#[test]
fn levels_of_key_frames_count_to_the_limit_for_single_units() {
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
    // The preset is a level for each of the 24 units in the patch. Without the
    // key frames there is just room for it.
    full(&mut r, 24);
    r.set_effect("Keys", &layers(json!({ "Units": { ONE: 1 } })), 0)
        .unwrap();
    let before = r.show();
    let preset = absolute(json!({ "Preset": "preset-1" }));
    let error = r.set_effect("Low", &preset, 0).unwrap_err();
    assert!(
        error.starts_with("there are at most 500000 levels"),
        "{error}"
    );
    assert_eq!(r.show(), before);
}
