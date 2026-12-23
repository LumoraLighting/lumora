//! Cue names and the tempo that effects follow. Nothing is sent.

use lumora_engine::effects::Beat;
use lumora_engine::runner::{Reply, Runner};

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
