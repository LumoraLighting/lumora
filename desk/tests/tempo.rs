//! Cue names, and the tempo and speed masters that effects follow. Nothing is sent.

use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use lumora_engine::effects::Beat;
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn load(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn run(r: &mut Runner, t: i64, lines: &[&str]) -> String {
    let mut last = String::new();
    for line in lines {
        match r.command(line, t) {
            Ok(Reply::Text(text)) => last = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    last
}

/// Dimmer of unit `n`, 0 to 1.
fn dimmer(r: &mut Runner, t: i64, n: usize) -> f64 {
    r.tick(t).unwrap();
    let at = (n - 1) * 54 + 52;
    f64::from(u16::from_be_bytes([
        r.frames()[0][at],
        r.frames()[0][at + 1],
    ])) / 65535.0
}

fn tempo(r: &Runner, t: i64) -> f64 {
    r.view(t).unwrap()["tempo"].as_f64().unwrap()
}

#[test]
fn cues_have_names() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "store 1", "store 2"]);
    assert_eq!(
        run(&mut r, 0, &["name 1  Vers æ  1 "]),
        "cue 1 is named Vers æ  1"
    );
    run(&mut r, 0, &["name 2 2"]);
    assert!(run(&mut r, 0, &["c 1"]).starts_with("cue 1 Vers æ  1 |"));
    assert_eq!(
        run(&mut r, 0, &["list"]),
        "cue 1 Vers æ  1: 1 values\ncue 2 2: 1 values"
    );
    run(&mut r, 0, &["renumber 1 3"]);
    let again = load(&r.show());
    assert_eq!(again.view(0).unwrap()["cues"][1]["name"], "Vers æ  1");
    run(&mut r, 0, &["name 3"]);
    assert!(r.view(0).unwrap()["cues"][1]["name"].is_null());
    run(&mut r, 0, &["undo"]);
    let before = r.show();
    let long = format!("name 3 {}", "æ".repeat(61));
    for bad in ["name", "name 9 x", "name x y", "name 3 a\tb", &long] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.show(), before);
}

#[test]
fn taps_set_the_tempo() {
    let mut r = load("[]");
    assert_eq!(tempo(&r, 0), 120.0);
    let mut t = 10 * S;
    let mut tap = |r: &mut Runner, ms: i64| {
        t += ms * 1000;
        r.command("tap", t).map(|_| tempo(r, t))
    };
    // One tap says nothing about the tempo.
    assert_eq!(tap(&mut r, 0), Ok(120.0));
    assert_eq!(tap(&mut r, 500), Ok(120.0));
    // Uneven taps are evened out.
    for ms in [490, 510, 480, 520] {
        tap(&mut r, ms).unwrap();
    }
    assert_eq!(tap(&mut r, 500), Ok(120.0));
    // A new rhythm counts from its first interval.
    assert_eq!(tap(&mut r, 1000), Ok(60.0));
    assert_eq!(tap(&mut r, 1000), Ok(60.0));
    assert_eq!(tap(&mut r, 800), Ok(75.0));
    assert_eq!(tap(&mut r, 400), Ok(150.0));
    // After a pause the first tap keeps the tempo.
    assert_eq!(tap(&mut r, 3001), Ok(150.0));
    assert_eq!(tap(&mut r, 3000), Ok(20.0));
    // A double click is not a beat.
    assert!(tap(&mut r, 100).is_err());
    assert_eq!(tap(&mut r, 400), Ok(120.0));
    assert_eq!(tap(&mut r, 190), Ok(300.0));
    for bad in [
        "tap 1",
        "tempo",
        "tempo 19",
        "tempo 301",
        "tempo x",
        "tempo NaN",
        "tempo 1 2",
    ] {
        assert!(r.command(bad, 100 * S).is_err(), "{bad}");
    }
    assert_eq!(run(&mut r, 100 * S, &["tempo 127,5"]), "tempo 127.5 BPM");
}

#[test]
fn the_beat_moves_to_the_tap_without_a_jump() {
    let mut beat = Beat::new(12_000);
    let mut last = 0.0;
    let mut check = |beat: &Beat, t: i64| {
        let now = beat.position_at(t);
        // Never backwards, and at most half again as fast.
        assert!(now >= last && now - last < 0.04, "{t}: {last} {now}");
        last = now;
    };
    for ms in 0..5000 {
        let t = ms * 10_000;
        match ms {
            130 | 1717 => beat.align(t),
            // In the middle of a correction.
            145 | 1730 => beat.set_tempo(9_000 + ms as u16, t),
            _ => {}
        }
        check(&beat, t);
        if ms == 1717 || ms == 130 {
            // One beat later it is on a whole beat again.
            let end = t + 60_000_000 * 100 / i64::from(beat.tempo());
            let at = beat.position_at(end);
            assert!((at - at.round()).abs() < 1e-4, "{at}");
        }
    }
    // A change of tempo during the correction keeps the rest of it.
    let mut beat = Beat::new(6_000);
    beat.align(300_000);
    beat.set_tempo(12_000, 800_000);
    let at = beat.position_at(800_000 + 500_000);
    assert!((at - 1.5).abs() < 1e-6, "{at}");
}

#[test]
fn effects_follow_the_beat_together() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &[
            "tempo 60",
            "f 1",
            "ramp dimmer 100",
            "beats 4",
            "store 1",
            "clear",
            "c 1",
        ],
    );
    for (t, want) in [
        (0, 0.0),
        (S, 0.25),
        (3 * S, 0.75),
        (4 * S, 0.0),
        (5 * S, 0.25),
    ] {
        assert!((dimmer(&mut r, t, 1) - want).abs() < 0.001, "{t}");
    }
    // One that starts later is with it at once.
    run(&mut r, 5 * S, &["f 2", "ramp dimmer 100", "beats 4"]);
    assert_eq!(dimmer(&mut r, 6 * S, 1), dimmer(&mut r, 6 * S, 2));
    // A new tempo carries on from here, for cues too.
    let before = dimmer(&mut r, 6 * S, 1);
    run(&mut r, 6 * S, &["tempo 120"]);
    assert_eq!(dimmer(&mut r, 6 * S, 1), before);
    assert!((dimmer(&mut r, 7 * S, 1) - 1.0).abs() < 0.001 || dimmer(&mut r, 7 * S, 1) < 0.001);
    // Back to its own speed it goes on from where it is.
    let before = dimmer(&mut r, 15 * S / 2, 2);
    let view = r.view(15 * S / 2).unwrap();
    let of = |v: &serde_json::Value| {
        let all = v["attributes"].as_array().unwrap();
        all.iter().find(|a| a["name"] == "dimmer").unwrap()["effect"]["beats"].clone()
    };
    assert_eq!(of(&view), 4.0);
    run(&mut r, 15 * S / 2, &["speed 6"]);
    assert!((dimmer(&mut r, 15 * S / 2, 2) - before).abs() < 0.001);
    assert!((dimmer(&mut r, 17 * S / 2, 2) - before - 0.1).abs() < 0.001);
    assert!(of(&r.view(17 * S / 2).unwrap()).is_null());
    // Another form keeps the beats. Pause holds the beat.
    run(&mut r, 9 * S, &["beats 8", "wave dimmer 50"]);
    assert_eq!(of(&r.view(9 * S).unwrap()), 8.0);
    run(&mut r, 9 * S, &["p"]);
    assert_eq!(dimmer(&mut r, 9 * S, 1), dimmer(&mut r, 12 * S, 1));
    for bad in [
        "beats",
        "beats 0",
        "beats 0.5",
        "beats 65",
        "beats x",
        "beats pan 4",
    ] {
        assert!(r.command(bad, 12 * S).is_err(), "{bad}");
    }
}

#[test]
fn the_show_remembers_the_tempo() {
    let mut r = load("[]");
    assert!(!r.show().contains("tempo"));
    run(&mut r, 0, &["tempo 128.5"]);
    // Tapping along does not make the show unsaved.
    assert!(r.is_saved());
    let again = load(&r.show());
    assert_eq!(tempo(&again, 0), 128.5);
    assert!(again.is_saved());
    for bad in ["1999", "30001", "\"x\"", "null", "12000.5"] {
        let show = format!("{{\"tempo\":{bad}}}");
        assert!(
            Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_cue_sets_the_tempo_when_it_starts() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 100",
            "store 1",
            "store 2",
            "store 3",
            "clear",
        ],
    );
    let said = run(&mut r, 0, &["tempo 1 96,5"]);
    assert_eq!(said, "cue 1 sets the tempo to 96.5 BPM");
    run(&mut r, 0, &["tempo 3 140", "follow 2 2"]);
    // An edit alone changes nothing that plays, and undo takes it back.
    assert_eq!(tempo(&r, 0), 120.0);
    run(&mut r, 0, &["tempo 1 off"]);
    assert_eq!(
        r.view(0).unwrap()["cues"][0]["tempo"],
        serde_json::Value::Null
    );
    run(&mut r, 0, &["undo"]);
    assert!(run(&mut r, 0, &["list"]).starts_with("cue 1: 1 values, 96.5 BPM\n"));
    assert_eq!(r.view(0).unwrap()["cues"][0]["tempo"], 96.5);

    let mut again = load(&r.show());
    for r in [&mut r, &mut again] {
        run(r, 0, &["g"]);
        assert_eq!(tempo(r, 0), 96.5);
        // A cue without a tempo leaves it, also one that was set by hand.
        run(r, S, &["tempo 100", "g"]);
        assert_eq!(tempo(r, S), 100.0);
        // Cue 3 starts by itself at 3 s, however late that is seen.
        let beats = |r: &Runner, t| r.view(t).unwrap()["beat"].as_f64().unwrap();
        let before = beats(r, S);
        r.tick(5 * S).unwrap();
        assert_eq!(tempo(r, 5 * S), 140.0);
        let want = before + 2.0 * 100.0 / 60.0 + 2.0 * 140.0 / 60.0;
        assert!((beats(r, 5 * S) - want).abs() < 1e-6);
        run(r, 6 * S, &["b"]);
        assert_eq!(tempo(r, 6 * S), 140.0);
        run(r, 6 * S, &["b"]);
        assert_eq!(tempo(r, 6 * S), 96.5);
    }
    // A tap after the cue starts a new row.
    run(&mut r, 7 * S, &["tap", "c 1"]);
    run(&mut r, 15 * S / 2, &["tap"]);
    assert_eq!(tempo(&r, 15 * S / 2), 96.5);
    let before = r.show();
    for bad in [
        "tempo 1 19",
        "tempo 1 x",
        "tempo 9 120",
        "tempo 1 120 2",
        "one 2",
    ] {
        assert!(r.command(bad, 8 * S).is_err(), "{bad}");
    }
    assert_eq!(r.show(), before);
}

#[test]
fn beat_one_starts_every_cycle() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &[
            "tempo 60",
            "f 1",
            "ramp dimmer 100",
            "beats 4",
            "f 2",
            "wave dimmer 100",
            "beats 8",
            "f 3",
            "wave dimmer 100",
            "speed 6",
        ],
    );
    let own = |r: &mut Runner| [1, 2].map(|n| dimmer(r, 6_700_000, n));
    let before = own(&mut r);
    run(&mut r, 6_700_000, &["one"]);
    // No jump, and in place one beat later.
    assert_eq!(own(&mut r), before);
    assert_eq!(r.view(6_700_000).unwrap()["beat"], 0.0);
    let mut last = before[1];
    for ms in (0..1000).step_by(25) {
        let now = dimmer(&mut r, 6_700_000 + ms * 1000, 2);
        assert!((now - last).abs() < 0.06, "{ms}: {last} {now}");
        last = now;
    }
    for (t, want) in [(1, 0.25), (3, 0.75), (4, 0.0), (9, 0.25)] {
        let at = 6_700_000 + t * S;
        assert!((dimmer(&mut r, at, 1) - want).abs() < 0.001, "{t}");
    }
    // The wave of 8 beats is at its top after 4.
    assert!((dimmer(&mut r, 6_700_000 + 12 * S, 2) - 1.0).abs() < 0.001);
    // Its own speed does not care: two cycles of 10 s since the first frame.
    assert!(dimmer(&mut r, 26_700_000, 3) < 0.001);
    // Taps move the beat but not the count.
    run(&mut r, 6_700_000 + 26 * S - 100_000, &["tap"]);
    let beat = r.view(6_700_000 + 27 * S).unwrap()["beat"]
        .as_f64()
        .unwrap();
    assert!((beat - 27.1).abs() < 0.001, "{beat}");
}

/// A speed master as the state tells it.
fn master(r: &Runner, t: i64, number: usize) -> Value {
    r.view(t).unwrap()["speed_masters"][number - 1].clone()
}

#[test]
fn each_speed_master_has_its_own_tempo_and_beat() {
    let mut r = load("[]");
    let all = r.view(0).unwrap()["speed_masters"].clone();
    assert_eq!(all.as_array().unwrap().len(), 10);
    assert_eq!(
        all[9],
        json!({"number": 10, "name": null, "tempo": 120.0, "beat": 0.0, "source": "hand", "lost": false})
    );
    assert_eq!(
        run(&mut r, 0, &["speedmaster 3 90,5"]),
        "speed master 3: tempo 90.5 BPM"
    );
    assert_eq!(master(&r, 0, 3)["tempo"], 90.5);
    assert_eq!(
        (tempo(&r, 0), &master(&r, 0, 2)["tempo"]),
        (120.0, &json!(120.0))
    );
    // Speed master 1 is the one of tempo, tap and one.
    run(&mut r, 0, &["speedmaster 1 100"]);
    assert_eq!(tempo(&r, 0), 100.0);
    run(&mut r, 0, &["tempo 110"]);
    assert_eq!(master(&r, 0, 1)["tempo"], 110.0);

    assert_eq!(
        run(&mut r, S, &["speedmaster 4 tap"]),
        "speed master 4: beat is here, tap on to set the tempo"
    );
    assert_eq!(
        run(&mut r, 2 * S, &["speedmaster 4 tap"]),
        "speed master 4: tempo 60 BPM"
    );
    assert_eq!(master(&r, 2 * S, 4)["tempo"], 60.0);
    assert_eq!(
        run(&mut r, 3 * S, &["speedmaster 4 one"]),
        "speed master 4: this is beat 1"
    );
    assert_eq!(master(&r, 3 * S, 4)["beat"], 0.0);
    assert_eq!(master(&r, 4 * S, 4)["beat"], 1.0);
    assert_eq!(tempo(&r, 4 * S), 110.0);
}

#[test]
fn name_and_source_are_undo_steps_and_tempo_is_not() {
    let mut r = load("[]");
    assert_eq!(
        run(&mut r, 0, &["speedmaster 2 name  The  drums "]),
        "speed master 2 is named The  drums"
    );
    assert_eq!(
        run(&mut r, 0, &["speedmaster 2 sync midi"]),
        "speed master 2 follows midi"
    );
    assert!(!r.is_saved());
    assert_eq!(master(&r, 0, 2)["name"], "The  drums");
    assert_eq!(master(&r, 0, 2)["source"], "midi");
    // Nothing has been heard from it.
    assert_eq!(master(&r, 0, 2)["lost"], true);
    run(&mut r, 0, &["speedmaster 3 90", "undo"]);
    assert_eq!(master(&r, 0, 2)["source"], "hand");
    assert_eq!(master(&r, 0, 2)["name"], "The  drums");
    assert_eq!(master(&r, 0, 3)["tempo"], 90.0);
    run(&mut r, 0, &["undo"]);
    assert!(master(&r, 0, 2)["name"].is_null());
    assert_eq!(master(&r, 0, 3)["tempo"], 90.0);
    assert!(r.is_saved());
    run(&mut r, 0, &["redo", "redo"]);
    assert_eq!(master(&r, 0, 2)["source"], "midi");
    assert_eq!(master(&r, 0, 2)["name"], "The  drums");
    assert_eq!(master(&r, 0, 3)["tempo"], 90.0);
    run(&mut r, 0, &["speedmaster 2 name"]);
    assert!(master(&r, 0, 2)["name"].is_null());
    // Tapping along does not make the show unsaved.
    r.saved();
    run(&mut r, 0, &["speedmaster 3 95"]);
    assert!(r.is_saved());
}

#[test]
fn the_show_keeps_the_speed_masters() {
    let mut r = load("[]");
    assert!(!r.show().contains("speeds"));
    run(
        &mut r,
        0,
        &[
            "speedmaster 3 60",
            "speedmaster 3 name Drums",
            "speedmaster 5 140",
            "speedmaster 5 sync link",
            "f 1",
            "ramp dimmer 100",
            "beats 4 on 3",
            "f 2",
            "ramp dimmer 100",
            "beats 4",
            "store 1",
            "clear",
        ],
    );
    let mut again = load(&r.show());
    assert!(again.is_saved());
    assert_eq!(master(&again, 0, 3)["tempo"], 60.0);
    assert_eq!(master(&again, 0, 3)["name"], "Drums");
    assert_eq!(master(&again, 0, 5)["tempo"], 140.0);
    assert_eq!(master(&again, 0, 5)["source"], "link");
    run(&mut again, 0, &["c 1"]);
    // Unit 1 goes by speed master 3, and unit 2 by number 1.
    assert!((dimmer(&mut again, S, 1) - 0.25).abs() < 0.001);
    assert!((dimmer(&mut again, S, 2) - 0.5).abs() < 0.001);
    // Without on they stay with the one that they have.
    run(&mut again, S, &["f 1", "beats 8", "speedmaster 3 120"]);
    let before = dimmer(&mut again, S, 1);
    assert!((dimmer(&mut again, 2 * S, 1) - before - 0.25).abs() < 0.001);
    // So does another form.
    run(
        &mut again,
        2 * S,
        &["wave dimmer 100", "store 2", "clear", "c 2"],
    );
    let before = dimmer(&mut again, 2 * S, 1);
    run(&mut again, 2 * S, &["speedmaster 3 one"]);
    assert_eq!(dimmer(&mut again, 2 * S, 1), before);
}

#[test]
fn another_show_sets_every_speed_master() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &[
            "speedmaster 3 60",
            "speedmaster 4 sync midi",
            "speedmaster 7 70",
        ],
    );
    let next = load(r#"{"speeds":{"4":{"tempo":9000,"source":"sound"}}}"#);
    r.change_show(next, "next", 0).unwrap();
    for (number, tempo, source) in [(3, 120.0, "hand"), (4, 90.0, "sound"), (7, 120.0, "hand")] {
        let found = master(&r, 0, number);
        assert_eq!(
            (&found["tempo"], &found["source"]),
            (&json!(tempo), &json!(source))
        );
    }
}

#[test]
fn an_older_show_opens_and_wrong_ones_do_not() {
    let r = load(r#"{"tempo":9000}"#);
    assert_eq!(tempo(&r, 0), 90.0);
    assert_eq!(master(&r, 0, 2)["tempo"], 120.0);
    assert_eq!(r.show(), load(&r.show()).show());
    assert!(!r.show().contains("speeds"));
    for bad in [
        r#"{"0":{}}"#,
        r#"{"11":{}}"#,
        r#"{"1":{"tempo":9000}}"#,
        r#"{"2":{"tempo":1999}}"#,
        r#"{"2":{"source":"wind"}}"#,
        r#"{"2":{"beat":1}}"#,
    ] {
        let show = format!("{{\"speeds\":{bad}}}");
        assert!(
            Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn what_a_speed_master_refuses() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["speedmaster 2 sync midi", "speedmaster 1 sync link"],
    );
    let before = r.show();
    for bad in [
        "speedmaster 2 100",
        "speedmaster 2 tap",
        "speedmaster 1 100",
        "tempo 100",
        "tap",
    ] {
        let e = r.command(bad, 0).unwrap_err();
        assert!(e.ends_with("set it to hand first"), "{bad}: {e}");
    }
    for bad in [
        "speedmaster 0 100",
        "speedmaster 11 100",
        "speedmaster 0 tap",
        "speedmaster 11 one",
        "speedmaster 0 name x",
        "speedmaster 11 sync hand",
    ] {
        let e = r.command(bad, 0).unwrap_err();
        assert_eq!(e, "there are speed masters 1 to 10", "{bad}");
    }
    for bad in [
        "speedmaster",
        "speedmaster 2",
        "speedmaster 3 19",
        "speedmaster 3 100 2",
        "speedmaster 3 sync",
        "speedmaster 3 sync wind",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.show(), before);
    run(&mut r, 0, &["f 1", "ramp dimmer 100"]);
    let before = r.show();
    for bad in ["beats 4 on 0", "beats 4 on 11", "beats 4 on", "beats on 3"] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.show(), before);
}

#[test]
fn undo_after_a_restart_leaves_the_tempos() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["speedmaster 3 name Drums", "speedmaster 3 sync midi"],
    );
    run(&mut r, 0, &["speedmaster 4 70"]);
    let history = Packer::default().pack(r.history());
    let mut next = load(&r.show());
    assert_eq!(next.remember(&history), Ok(true));
    run(&mut next, 0, &["speedmaster 4 80", "undo", "undo"]);
    assert!(master(&next, 0, 3)["name"].is_null());
    assert_eq!(master(&next, 0, 3)["source"], "hand");
    assert_eq!(master(&next, 0, 4)["tempo"], 80.0);
    run(&mut next, 0, &["redo", "redo"]);
    assert_eq!(master(&next, 0, 3)["name"], "Drums");
    assert_eq!(master(&next, 0, 4)["tempo"], 80.0);
}

#[test]
fn another_speed_master_keeps_the_beats_of_each_effect() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &[
            "f 1",
            "wave dimmer 100",
            "beats 2",
            "f 2",
            "wave dimmer 100",
            "beats 8",
            "f 3",
            "wave dimmer 100",
            "f 4",
            "wave dimmer 100",
            "beats 4 on 2",
        ],
    );
    let effect = |r: &Runner| {
        let view = r.view(0).unwrap();
        let all = view["attributes"].as_array().unwrap();
        let found = all.iter().find(|a| a["name"] == "dimmer").unwrap();
        found["effect"].clone()
    };
    run(&mut r, 0, &["f 3"]);
    assert_eq!(effect(&r)["master"], Value::Null);
    let refused = r.command("beats dimmer keep on 3", 0).err().unwrap();
    assert_eq!(
        refused,
        "the selected units have no effect that goes by beats"
    );
    run(&mut r, 0, &["f 1 2 3"]);
    assert_eq!(effect(&r)["master"], 1);
    run(&mut r, 0, &["f 2 4"]);
    assert_eq!(effect(&r)["master"], 0);
    // Not unit 4, which is not selected, nor unit 3, which has its own speed.
    run(&mut r, 0, &["f 1 2 3", "beats dimmer keep on 3"]);
    assert_eq!(effect(&r)["master"], 3);
    for (unit, master, beats) in [(1, 3, json!(2.0)), (2, 3, json!(8.0)), (4, 2, json!(4.0))] {
        run(&mut r, 0, &[&format!("f {unit}")]);
        let found = effect(&r);
        assert_eq!(
            (&found["master"], &found["beats"]),
            (&json!(master), &beats)
        );
    }
    run(&mut r, 0, &["f 3"]);
    assert_eq!(effect(&r)["beats"], Value::Null);
}

#[test]
fn a_source_for_another_show_is_refused() {
    let mut r = load("[]");
    let opened = r.view(0).unwrap()["opened"].as_u64().unwrap();
    r.is_show(Some(opened)).unwrap();
    // Another program may not say which.
    r.is_show(None).unwrap();
    r.change_show(load("[]"), "other", 0).unwrap();
    assert_eq!(r.is_show(Some(opened)).unwrap_err(), "another show is open");
}
