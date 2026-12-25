//! Effects: waveforms, spread, cues, fades and changes while running.
//! Nothing is sent.

use lumora_desk::runner::{Reply, Runner};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types};
use serde_json::Value;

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

/// Channel `c` of unit `n`, 0 to 100, at time `t`.
fn out(r: &mut Runner, t: i64, n: usize, c: usize) -> i64 {
    r.tick(t).unwrap();
    let v = r.frames()[(n - 1) / 9][(n - 1) % 9 * 54 + c - 1];
    (f64::from(v) / 2.55).round() as i64
}
const PAN: usize = 1;
const TILT: usize = 3;
const CYAN: usize = 14;
const DIMMER: usize = 53;
const GOBO: usize = 28;

fn all(r: &mut Runner, t: i64, units: usize, c: usize) -> Vec<i64> {
    (1..=units).map(|n| out(r, t, n, c)).collect()
}

fn effect(r: &Runner, t: i64, name: &str) -> Value {
    let view = r.view(t).unwrap();
    let all = view["attributes"].as_array().unwrap();
    all.iter().find(|a| a["name"] == name).unwrap()["effect"].clone()
}

#[test]
fn a_wave_moves_between_two_values() {
    // 30 BPM is 2 seconds for a cycle.
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "wave dimmer 0"]);
    let at = |r: &mut Runner, t| out(r, t, 1, DIMMER);
    assert_eq!(
        [0, S / 2, S, 3 * S / 2, 2 * S].map(|t| at(&mut r, t)),
        [100, 50, 0, 50, 100]
    );
    // Another base value, while it runs.
    run(&mut r, 2 * S, &["dimmer 40", "wave dimmer 80"]);
    assert_eq!([2 * S, 3 * S].map(|t| at(&mut r, t)), [40, 80]);
    run(&mut r, 4 * S, &["ramp dimmer 80"]);
    assert_eq!([4 * S, 5 * S].map(|t| at(&mut r, t)), [40, 60]);
    run(&mut r, 6 * S, &["step dimmer 80"]);
    assert_eq!(
        [6 * S, 69 * S / 10, 71 * S / 10].map(|t| at(&mut r, t)),
        [80, 80, 40]
    );
    run(&mut r, 8 * S, &["stop"]);
    assert_eq!(at(&mut r, 9 * S), 40);
}

#[test]
fn spread_and_chase_follow_the_selection_order() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1 thru 4", "ramp dimmer 100"]);
    assert_eq!(all(&mut r, 0, 4, DIMMER), [0, 75, 50, 25]);
    run(&mut r, 0, &["spread 0"]);
    assert_eq!(all(&mut r, S, 4, DIMMER), [50; 4]);
    assert_eq!(effect(&r, S, "dimmer")["spread"], 0.0);

    let mut r = load("[]");
    run(&mut r, 0, &["f 4 thru 1", "chase dimmer 100"]);
    for (i, lit) in [4, 3, 2, 1, 4].into_iter().enumerate() {
        let want: Vec<i64> = (1..=4).map(|n| if n == lit { 100 } else { 0 }).collect();
        assert_eq!(
            all(&mut r, i as i64 * S / 2 + S / 10, 4, DIMMER),
            want,
            "{i}"
        );
    }
    let e = effect(&r, 2 * S, "dimmer");
    assert_eq!(
        (&e["name"], &e["to"], &e["bpm"], &e["spread"]),
        (&"chase".into(), &100.0.into(), &30.0.into(), &100.0.into())
    );
}

#[test]
fn a_circle_goes_round_the_position() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "pan 40", "circle 20"]);
    let points: Vec<(i64, i64)> = (0..4)
        .map(|i| {
            (
                out(&mut r, i * S / 2, 1, PAN),
                out(&mut r, i * S / 2, 1, TILT),
            )
        })
        .collect();
    assert_eq!(points, [(40, 40), (50, 50), (40, 60), (30, 50)]);
    // Near the end of the range it stops at the end.
    run(&mut r, 2 * S, &["pan 0"]);
    assert_eq!(out(&mut r, 7 * S / 2, 1, PAN), 0);
}

#[test]
fn a_new_speed_carries_on_without_a_jump() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1 2", "ramp dimmer 100", "spread 0"]);
    out(&mut r, 0, 1, DIMMER);
    // A long time later, so that a jump would show.
    let t = 1001 * S;
    assert_eq!(out(&mut r, t, 1, DIMMER), 50);
    run(&mut r, t, &["f 1", "speed 60"]);
    assert_eq!(all(&mut r, t, 2, DIMMER), [50, 50]);
    assert_eq!(all(&mut r, t + S / 4, 2, DIMMER), [75, 62]);
    // One that starts later falls in with those that have its speed.
    run(&mut r, t + S / 4, &["f 3", "ramp dimmer 100", "speed 60"]);
    assert_eq!(all(&mut r, t + S / 4, 3, DIMMER), [75, 62, 75]);
}

#[test]
fn cues_fade_effects_in_and_out() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "store 1", "clear"]);
    run(
        &mut r,
        0,
        &["wave dimmer 0", "speed 60", "store 2", "clear", "time 2 4"],
    );
    // Cue 3 only changes colour, so the effect tracks through it.
    run(&mut r, 0, &["cyan 100", "store 3", "clear"]);
    run(&mut r, 0, &["c 1", "c 2"]);
    assert_eq!(
        run(&mut r, 0, &["list"]).lines().nth(1).unwrap(),
        "cue 2: 1 effects, up 4 s, down 4 s, delay 0 s"
    );
    let mut lows: Vec<i64> = Vec::new();
    for i in 0..240 {
        let now = out(&mut r, i * S / 40, 1, DIMMER);
        // In the middle of each cycle the light is as low as it gets.
        if i % 40 == 20 {
            lows.push(now);
        }
    }
    assert!(lows.windows(2).all(|w| w[1] <= w[0] + 1), "{lows:?}");
    assert!(lows[0] > 80 && lows[5] <= 1, "{lows:?}");
    let running = |r: &mut Runner, t: i64| {
        let v: Vec<i64> = (0..10).map(|i| out(r, t + i * S / 10, 1, DIMMER)).collect();
        v.iter().max().unwrap() - v.iter().min().unwrap()
    };
    run(&mut r, 6 * S, &["c 3"]);
    assert!(running(&mut r, 6 * S) > 90);
    // A cue that stops it.
    run(
        &mut r,
        7 * S,
        &["stop", "store 4", "clear", "time 4 2", "c 4"],
    );
    let way: Vec<i64> = [7, 8, 9, 10]
        .iter()
        .map(|t| running(&mut r, t * S))
        .collect();
    assert!(way[0] > 40 && way[1] < way[0] && way[1] > 0, "{way:?}");
    assert_eq!(way[2..], [0, 0]);
    assert_eq!(out(&mut r, 12 * S, 1, DIMMER), 100);
    // The show plays the same after a reload.
    let mut again = load(&r.show());
    run(&mut again, 0, &["c 3"]);
    assert!(running(&mut again, 0) > 90);
}

#[test]
fn release_keeps_the_movement_while_it_fades() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 4 * S).unwrap();
    run(
        &mut r,
        0,
        &["f 1", "circle 40", "store 1", "clear", "time 1 0", "c 1"],
    );
    out(&mut r, 0, 1, PAN);
    run(&mut r, 8 * S, &["r"]);
    // The size falls evenly from 20 percent to each side, and nothing jumps.
    let mut last = out(&mut r, 8 * S, 1, PAN);
    let mut widest = 0;
    for i in 1..=200 {
        let now = out(&mut r, 8 * S + i * S / 40, 1, PAN);
        assert!((now - last).abs() <= 2, "{i}: {last} to {now}");
        if i > 80 {
            widest = widest.max((now - 50).abs());
        }
        last = now;
    }
    assert!((5..=10).contains(&widest), "{widest}");
    assert_eq!(last, 50);
}

#[test]
fn pause_holds_and_presets_carry_effects() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "wave cyan 100", "preset blink", "clear"],
    );
    run(&mut r, 0, &["f 5", "use blink", "store 1", "clear", "c 1"]);
    out(&mut r, 0, 5, CYAN);
    assert_eq!(out(&mut r, S, 5, CYAN), 100);
    run(&mut r, S, &["p"]);
    assert_eq!(out(&mut r, 5 * S, 5, CYAN), 100);
    run(&mut r, 5 * S, &["p"]);
    assert_eq!(out(&mut r, 6 * S, 5, CYAN), 0);
    // Changing the preset changes the cue.
    run(
        &mut r,
        6 * S,
        &["f 1", "use blink", "wave cyan 60", "preset blink", "clear"],
    );
    assert_eq!(out(&mut r, 7 * S, 5, CYAN), 60);
    assert!(load(&r.show()).is_saved());
}

#[test]
fn bad_input_changes_nothing() {
    let mut r = load("[]");
    assert!(r.command("wave dimmer 0", 0).is_err());
    run(&mut r, 0, &["f 1 2"]);
    assert!(r.command("speed 10", 0).is_err());
    assert!(r.command("stop", 0).is_err());
    run(&mut r, 0, &["wave dimmer 50"]);
    let before = r.view(0).unwrap();
    for bad in [
        "wave",
        "wave dimmer",
        "wave nothing 5",
        "wave dimmer 101",
        "wave dimmer x",
        "wave dimmer 1 2",
        "wave gobo_wheel 50",
        "wave special_functions 50",
        "chase shutter 50",
        "wave dimmer.to 5",
        "dimmer.amount 50",
        "circle",
        "circle x",
        "circle 1 2",
        "speed",
        "speed 0",
        "speed 301",
        "speed x",
        "speed pan 5",
        "speed dimmer pan 5",
        "spread -1",
        "spread 1001",
        "stop pan",
        "stop dimmer pan",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.view(0).unwrap(), before);
    // Shows with effects that cannot run are found when they are loaded.
    for name in [
        "gobo_wheel.amount",
        "special_functions.amount",
        "dimmer.x",
        ".amount",
        "x.amount",
    ] {
        let change = format!(r#"[{{"fixture":"iforte-ltx-01","attribute":"{name}","value":5}}]"#);
        let show = format!(r#"[{{"id":"a","number":"1","block":false,"changes":{change}}}]"#);
        assert!(
            Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err(),
            "{name}"
        );
        let show = format!(r#"{{"presets":{{"p":{{"{name}":5}}}}}}"#);
        assert!(
            Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err(),
            "{name}"
        );
    }
}

#[test]
fn stop_leaves_nothing_behind_and_undo_works() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "circle 20", "wave dimmer 100", "stop pan"],
    );
    assert!(effect(&r, 0, "pan").is_null());
    assert!(!effect(&r, 0, "tilt").is_null());
    run(&mut r, 0, &["stop"]);
    assert_eq!(r.view(0).unwrap()["programmer"], 0);
    run(&mut r, 0, &["undo"]);
    assert_eq!(effect(&r, 0, "dimmer")["to"], 100.0);
    // Changing the target keeps the speed and the spread.
    run(
        &mut r,
        0,
        &[
            "f 1 thru 4",
            "wave dimmer 100",
            "speed 12,5",
            "spread 200",
            "chase dimmer 50",
        ],
    );
    let e = effect(&r, 0, "dimmer");
    assert_eq!(
        (&e["bpm"], &e["spread"], &e["to"]),
        (&12.5.into(), &200.0.into(), &e["to"])
    );
    // A stopped effect from a cue can be stored as stopped.
    run(&mut r, 0, &["store 1", "clear", "c 1", "stop"]);
    assert_eq!(r.view(0).unwrap()["programmer"], 5);
}

/// The output in the middle of each of `count` steps of a 2 second cycle.
fn middles(r: &mut Runner, from: i64, count: i64, n: usize, c: usize) -> Vec<i64> {
    let step = 2 * S / count;
    (0..count)
        .map(|i| out(r, from + i * step + step / 2, n, c))
        .collect()
}

#[test]
fn steps_jump_through_their_values() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "dimmer 20", "steps dimmer 100 0 60% 30"],
    );
    out(&mut r, 0, 1, DIMMER);
    assert_eq!(middles(&mut r, 0, 4, 1, DIMMER), [100, 0, 60, 30]);
    // Just before and after a change of step.
    assert_eq!(
        [49 * S / 100, 51 * S / 100].map(|t| out(&mut r, 2 * S + t, 1, DIMMER)),
        [100, 0]
    );
    let e = effect(&r, 2 * S, "dimmer");
    assert_eq!(
        (&e["name"], &e["to"], &e["bpm"]),
        (&"steps".into(), &100.0.into(), &30.0.into())
    );
    // Fewer steps, and nothing of the others stays.
    run(&mut r, 4 * S, &["steps dimmer 10 90"]);
    assert_eq!(middles(&mut r, 4 * S, 2, 1, DIMMER), [10, 90]);
    // A colour, from a cue list that plays.
    run(
        &mut r,
        6 * S,
        &["clear", "steps cyan 0 100 40", "store 1", "clear", "c 1"],
    );
    out(&mut r, 6 * S, 1, CYAN);
    assert_eq!(middles(&mut r, 6 * S, 3, 1, CYAN), [0, 100, 40]);
}

#[test]
fn steps_keep_speed_and_spread_and_jump_after_a_chase() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1 2", "chase dimmer 100", "speed 60", "spread 0"],
    );
    let reply = run(&mut r, 0, &["steps dimmer 100 0"]);
    assert_eq!(reply, "steps on dimmer of 2 units, 60 BPM");
    assert_eq!(
        [S / 10, 4 * S / 10, 6 * S / 10, 9 * S / 10].map(|t| all(&mut r, t, 2, DIMMER)),
        [[100, 100], [100, 100], [0, 0], [0, 0]]
    );
    let e = effect(&r, S, "dimmer");
    assert_eq!((&e["bpm"], &e["spread"]), (&60.0.into(), &0.0.into()));
    // New ones are spread as a wave is: the first one leads.
    let mut r = load("[]");
    run(&mut r, 0, &["f 1 2", "steps dimmer 100 0"]);
    assert_eq!(all(&mut r, S / 2, 2, DIMMER), [100, 0]);
}

/// Pan has 540 and tilt 270 degrees on these lamps.
#[test]
fn steps_move_pan_and_tilt_together_from_where_the_lamp_points() {
    for (pan, tilt) in [
        ("steps pan 0 10 -20", "steps tilt 20 0 -10"),
        ("steps pan 0deg 54deg -108 deg", "steps tilt 54deg 0 -27deg"),
    ] {
        let mut r = load("[]");
        run(&mut r, 0, &["f 1", "pan 40", "tilt 50", pan]);
        // Tilt starts later, at another time of the cycle, and still follows.
        out(&mut r, 0, 1, PAN);
        out(&mut r, 3 * S / 10, 1, PAN);
        run(&mut r, 3 * S / 10, &[tilt]);
        let both = |r: &mut Runner, t: i64| [PAN, TILT].map(|c| middles(r, t, 3, 1, c));
        assert_eq!(
            both(&mut r, 2 * S),
            [vec![40, 50, 20], vec![70, 50, 40]],
            "{pan}"
        );
        // The lamp is moved while the steps run.
        run(&mut r, 4 * S, &["pan 60", "tilt 30"]);
        assert_eq!(
            both(&mut r, 4 * S),
            [vec![60, 70, 40], vec![50, 30, 20]],
            "{pan}"
        );
        run(&mut r, 6 * S, &["stop"]);
        assert_eq!(out(&mut r, 7 * S, 1, PAN), 60);
        assert_eq!(out(&mut r, 7 * S, 1, TILT), 30);
    }
    // Tilt takes the speed that pan has.
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "steps pan 0 10", "speed 60"]);
    run(&mut r, 0, &["steps tilt 0 10"]);
    assert_eq!(effect(&r, 0, "tilt")["bpm"], 60.0);
}

#[test]
fn smooth_glides_between_the_steps() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "steps dimmer 100 0"]);
    out(&mut r, 0, 1, DIMMER);
    let quarters = |r: &mut Runner, t: i64| {
        [S / 4, 3 * S / 4, 5 * S / 4, 7 * S / 4].map(|d| out(r, t + d, 1, DIMMER))
    };
    assert_eq!(quarters(&mut r, 0), [100, 100, 0, 0]);
    run(&mut r, 2 * S, &["smooth 100"]);
    assert_eq!(quarters(&mut r, 2 * S), [25, 75, 75, 25]);
    run(&mut r, 4 * S, &["smooth dimmer 50%"]);
    assert_eq!(quarters(&mut r, 4 * S), [50, 100, 50, 0]);
    // New values jump again.
    run(&mut r, 6 * S, &["steps dimmer 100 0"]);
    assert_eq!(quarters(&mut r, 6 * S), [100, 100, 0, 0]);
    // Only steps can be smoothed.
    run(&mut r, 8 * S, &["wave cyan 100"]);
    for bad in ["smooth cyan 50", "smooth pan 50", "smooth 101", "smooth"] {
        assert!(r.command(bad, 8 * S).is_err(), "{bad}");
    }
}

#[test]
fn steps_are_stopped_undone_and_stored() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "dimmer 20", "steps dimmer 100 0"]);
    run(&mut r, 0, &["stop"]);
    assert_eq!(out(&mut r, 3 * S / 2, 1, DIMMER), 20);
    run(&mut r, 2 * S, &["undo"]);
    assert_eq!(middles(&mut r, 2 * S, 2, 1, DIMMER), [100, 0]);
    run(&mut r, 4 * S, &["undo"]);
    assert!(effect(&r, 4 * S, "dimmer").is_null());
    assert_eq!(out(&mut r, 5 * S, 1, DIMMER), 20);

    run(
        &mut r,
        6 * S,
        &["steps dimmer 80 40 10", "smooth 100", "store 1", "clear"],
    );
    let mut again = load(&r.show());
    run(&mut again, 0, &["c 1"]);
    out(&mut again, 0, 1, DIMMER);
    let ends = [2 * S / 3, 4 * S / 3, 2 * S].map(|t| out(&mut again, t - 1, 1, DIMMER));
    assert_eq!(ends, [80, 40, 10]);
    // What the cue runs can be changed and stopped by hand.
    run(&mut again, 2 * S, &["f 1", "smooth 0"]);
    assert_eq!(middles(&mut again, 2 * S, 3, 1, DIMMER), [80, 40, 10]);
    run(&mut again, 4 * S, &["stop", "store 2", "clear", "c 2"]);
    assert!(effect(&again, 30 * S, "dimmer").is_null());
}

#[test]
fn the_wrong_number_of_steps_changes_nothing() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "wave dimmer 50"]);
    let before = r.view(0).unwrap();
    for bad in ["steps dimmer", "steps dimmer 50", "steps dimmer 1 2 3 4 5"] {
        let e = r.command(bad, 0).unwrap_err();
        assert!(
            e.starts_with("steps takes from 2 to 4 values"),
            "{bad}: {e}"
        );
    }
    for bad in [
        "steps",
        "steps nothing 1 2",
        "steps dimmer 0 101",
        "steps dimmer 0 -1",
        "steps dimmer 0 10deg",
        "steps pan 0 101",
        "steps pan 0 -101",
        "steps pan 0 541deg",
        "steps pan 0 4000K",
        "steps tilt 0 x",
        // Locked, so nothing can set it.
        "steps special_functions 0 50",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.view(0).unwrap(), before);
    assert!(load("[]").command("steps dimmer 0 1", 0).is_err());
}

#[test]
fn steps_jump_on_what_snaps() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "steps gobo_wheel 20 80 40", "speed 30"]);
    out(&mut r, 0, 1, GOBO);
    // All the time on one of the values, also when asked to glide.
    let seen = |r: &mut Runner, from: i64| -> Vec<i64> {
        let mut seen: Vec<i64> = (0..60)
            .map(|i| out(r, from + i * S / 30, 1, GOBO))
            .collect();
        seen.dedup();
        seen
    };
    assert_eq!(seen(&mut r, 0), [20, 80, 40]);
    assert_eq!(effect(&r, 2 * S, "gobo_wheel")["name"], "steps");
    for bad in [
        "smooth 100",
        "smooth gobo_wheel 50",
        "wave gobo_wheel 50",
        "chase gobo_wheel 50",
    ] {
        assert!(r.command(bad, 2 * S).is_err(), "{bad}");
    }
    // With a dimmer beside it, only that one glides.
    run(&mut r, 2 * S, &["steps dimmer 0 100", "smooth 100"]);
    assert_eq!(seen(&mut r, 2 * S), [20, 80, 40]);
    run(&mut r, 4 * S, &["stop"]);
    assert_eq!(seen(&mut r, 4 * S), [0]);

    // A cue with a fade time, and a preset, after a reload.
    run(
        &mut r,
        6 * S,
        &[
            "steps gobo_wheel 80 20",
            "preset spin",
            "clear",
            "f 1",
            "use spin",
        ],
    );
    run(&mut r, 6 * S, &["store 1", "time 1 3", "clear"]);
    let mut again = load(&r.show());
    run(&mut again, 0, &["c 1"]);
    out(&mut again, 0, 1, GOBO);
    assert_eq!(seen(&mut again, 0), [80, 20]);
    run(&mut again, 2 * S, &["f 2", "use spin"]);
    assert!(!effect(&again, 2 * S, "gobo_wheel").is_null());
}

/// A preset that stops steps on what snaps, saved and used.
#[test]
fn a_preset_can_stop_steps_on_what_snaps() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "steps gobo_wheel 20 80", "store 1", "clear", "c 1"],
    );
    run(&mut r, 0, &["f 1", "stop", "preset halt as selective"]);
    let mut again = load(&r.show());
    run(&mut again, 0, &["c 1", "f 1"]);
    out(&mut again, 0, 1, GOBO);
    assert!(!effect(&again, 0, "gobo_wheel").is_null());
    run(&mut again, 0, &["use halt"]);
    assert!(effect(&again, 0, "gobo_wheel").is_null());
    assert_eq!(out(&mut again, 3 * S / 2, 1, GOBO), 0);
    // An amount that starts something there still needs a form.
    for amount in ["5", r#"{"iforte-ltx-01":5}"#] {
        let show = format!(r#"{{"presets":{{"p":{{"gobo_wheel.amount":{amount}}}}}}}"#);
        assert!(
            Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err(),
            "{amount}"
        );
    }
}

/// Pan and tilt of a unit step at the same times.
fn together(r: &mut Runner, from: i64, n: usize) {
    r.tick(from).unwrap();
    let both = [PAN, TILT];
    let mut last = both.map(|c| out(r, from, n, c));
    let mut moves = 0;
    for i in 1..400 {
        let now = both.map(|c| out(r, from + i * S / 100, n, c));
        assert_eq!(now[0] != last[0], now[1] != last[1], "unit {n} at {i}");
        moves += usize::from(now[0] != last[0]);
        last = now;
    }
    assert!(moves > 2, "unit {n} moves {moves} times");
}

#[test]
fn steps_of_more_units_keep_pan_and_tilt_together() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1 thru 2", "steps pan 0 10", "steps tilt 0 10"],
    );
    out(&mut r, 0, 1, PAN);
    run(&mut r, S / 4, &["f 1 thru 4", "steps pan 0 10"]);
    together(&mut r, S / 2, 2);
    run(&mut r, 5 * S, &["steps tilt 0 10"]);
    for (i, n) in (1..=4).enumerate() {
        together(&mut r, (6 + 4 * i as i64) * S, n);
    }
}

#[test]
fn steps_bring_pan_and_tilt_together_from_other_effects() {
    for first in [
        ["steps pan 0 10", "steps tilt 0 10"],
        ["steps tilt 0 10", "steps pan 0 10"],
    ] {
        let mut r = load("[]");
        run(&mut r, 0, &["f 1", "wave tilt 20", "speed 45"]);
        out(&mut r, 0, 1, TILT);
        out(&mut r, 7 * S / 10, 1, TILT);
        // With and without the engine seeing the first before the second.
        run(&mut r, 7 * S / 10, &first[..1]);
        out(&mut r, 9 * S / 10, 1, TILT);
        run(&mut r, 9 * S / 10, &first[1..]);
        together(&mut r, S, 1);
    }
}

#[test]
fn a_fading_amount_loads_though_another_type_snaps_it() {
    let mut fades: Value = serde_json::from_str(PROFILE).unwrap();
    for a in fades["attributes"].as_array_mut().unwrap() {
        if a["name"] == "gobo_wheel" {
            a.as_object_mut().unwrap().remove("transition");
        }
    }
    let load = |text: &str| Profile::loads(text).unwrap();
    let types = Types::from([
        ("unit".to_string(), load(&fades.to_string())),
        ("snaps".to_string(), load(PROFILE)),
    ]);
    for amount in ["5", r#"{"iforte-ltx-01":5}"#] {
        let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types.clone()).unwrap();
        let show = format!(r#"{{"presets":{{"p":{{"gobo_wheel.amount":{amount}}}}}}}"#);
        assert!(Runner::open(rig, &show, 0).is_ok(), "{amount}");
    }
}

#[test]
fn tilt_takes_the_speed_master_of_pan_with_its_beats() {
    let pan = [
        ("pan.form", 4),
        ("pan.steps", 2),
        ("pan.amount", 65_535),
        ("pan.to", 36_000),
        ("pan.to2", 30_000),
        ("pan.beats", 400),
        ("pan.master", 2),
    ];
    let changes = pan.map(|(name, value)| {
        format!(r#"{{"fixture":"iforte-ltx-01","attribute":"{name}","value":{value}}}"#)
    });
    let show = format!(
        r#"[{{"id":"a","number":"1","block":false,"changes":[{}]}}]"#,
        changes.join(",")
    );
    let mut r = load(&show);
    run(&mut r, 0, &["c 1", "f 1", "steps tilt 0 10", "store 2"]);
    let saved: Value = serde_json::from_str(&r.show()).unwrap();
    let text = saved.to_string();
    for (name, value) in [("tilt.beats", 400), ("tilt.master", 2)] {
        let one = format!(r#""attribute":"{name}","fixture":"iforte-ltx-01","value":{value}"#);
        assert!(text.contains(&one), "{name}: {text}");
    }
}
