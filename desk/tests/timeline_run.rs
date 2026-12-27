//! Timelines play, by a clock and timecode that are made up here. Nothing is
//! sent.

use lumora_desk::apps::{needs, Right};
use lumora_desk::calendar::Light;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::timecode::{Rate, Timecode};
use lumora_desk::tracks::Source;
use serde_json::Value;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

/// Lists 1 and 2, each with cues 1, 2 and 3, all off.
fn desk(lines: &[&str]) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in ["f 1", "dimmer 10", "store 1", "dimmer 20", "store 2"] {
        say(&mut r, line);
    }
    for line in ["dimmer 30", "store 3", "clear", "list 2 Two", "f 2"] {
        say(&mut r, line);
    }
    for line in ["dimmer 40", "store 1", "dimmer 50", "store 2"] {
        say(&mut r, line);
    }
    for line in ["dimmer 60", "store 3", "clear", "list 1", "r all"] {
        say(&mut r, line);
    }
    for line in lines {
        say(&mut r, line);
    }
    r
}

/// The cue of each list, or `-`.
fn cues(r: &Runner) -> [String; 2] {
    let view = r.view(0).unwrap();
    [0, 1].map(|i| {
        view["lists"][i]["cue"]
            .as_str()
            .filter(|_| view["lists"][i]["active"] != Value::Bool(false))
            .unwrap_or("-")
            .to_string()
    })
}

fn master(r: &Runner) -> f64 {
    r.view(0).unwrap()["master"].as_f64().unwrap()
}

fn pass(r: &mut Runner, t: i64) -> Vec<String> {
    let ran = r.run_timelines(Light::Has, t);
    ran.into_iter().map(|ran| ran.text).collect()
}

/// Look every second from `from` to `to`.
fn play(r: &mut Runner, from: i64, to: i64) -> Vec<String> {
    (from..=to).flat_map(|s| pass(r, s * S)).collect()
}

fn song() -> Runner {
    desk(&[
        "record",
        "master 70",
        "macro Dim",
        "timeline add Song rate 25",
        "timeline 1 at 00:00:00:00 do c 1 1",
        "timeline 1 at 00:00:02:00 do g 1",
        "timeline 1 at 00:00:04:00 do run Dim",
        "timeline 1 at 00:00:06:00 do c 2 2",
        "timeline 1 at 00:00:08:00 do g 1",
    ])
}

#[test]
fn each_event_runs_once_as_its_time_passes() {
    let mut r = song();
    say(&mut r, "master 100");
    assert!(pass(&mut r, 0).is_empty());
    say(&mut r, "timeline 1 start");
    let ran = pass(&mut r, 100 * S);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(
        ran[0].starts_with("timeline 1 Song at 00:00:00:00: "),
        "{ran:?}"
    );
    assert_eq!(cues(&r), ["1", "-"]);
    assert!(pass(&mut r, 100 * S).is_empty());
    assert_eq!(play(&mut r, 101, 102).len(), 1);
    assert_eq!(cues(&r), ["2", "-"]);
    // Paused, the time stands.
    say(&mut r, "timeline 1 pause");
    assert!(pass(&mut r, 150 * S).is_empty());
    say(&mut r, "timeline 1 start");
    assert!(pass(&mut r, 200 * S).is_empty());
    assert_eq!(play(&mut r, 201, 204).len(), 2);
    assert_eq!((cues(&r), master(&r)), (["2".into(), "2".into()], 70.0));
    assert!(say(&mut r, "timeline").contains("playing at 00:00:06:00"));
    say(&mut r, "timeline 1 stop");
    assert!(play(&mut r, 205, 220).is_empty());
    assert!(!r.timelines_run());
    say(&mut r, "timeline 1 start");
    assert_eq!(pass(&mut r, 300 * S).len(), 1);
    assert_eq!(cues(&r)[0], "1");
}

#[test]
fn a_seek_forward_and_back_sets_the_cue_lists_and_says_what_was_left_out() {
    let mut r = song();
    say(&mut r, "master 100");
    say(&mut r, "timeline 1 go 00:00:07:00");
    let ran = pass(&mut r, 0);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(ran[0].contains("gone to 00:00:07:00"), "{ran:?}");
    assert!(ran[0].contains("Left out, 1 events: run 1"), "{ran:?}");
    assert_eq!((cues(&r), master(&r)), (["2".into(), "2".into()], 100.0));
    // It is paused until it is started, and goes on from there.
    assert!(play(&mut r, 1, 5).is_empty());
    say(&mut r, "timeline 1 start");
    assert!(play(&mut r, 10, 10).is_empty());
    assert_eq!(play(&mut r, 11, 11).len(), 1);
    assert_eq!(cues(&r), ["3", "2"]);
    // Back while it plays: list 2 has nothing by then, so it is released.
    say(&mut r, "timeline 1 go 00:00:01:00");
    let ran = pass(&mut r, 20 * S);
    assert!(!ran[0].contains("Left out"), "{ran:?}");
    assert_eq!(cues(&r), ["1", "-"]);
    assert_eq!(play(&mut r, 21, 22).len(), 1);
    assert_eq!(cues(&r), ["2", "-"]);
    // Forward again: only what is skipped is told.
    say(&mut r, "timeline 1 go 00:00:09:00");
    let ran = pass(&mut r, 30 * S);
    assert!(ran[0].contains("run 1"), "{ran:?}");
    assert_eq!((cues(&r), master(&r)), (["3".into(), "2".into()], 100.0));
}

/// Feed each source a frame each 40 ms from its start, and look.
fn feed(r: &mut Runner, sources: &[(&Source, Rate, &str)], now: &mut i64, ms: i64) -> Vec<String> {
    let mut ran = Vec::new();
    for n in 0..ms / 40 {
        *now += 40_000;
        for (source, rate, start) in sources {
            let start = Timecode::parse(*rate, start).unwrap();
            let gone = Timecode::from_micros(*rate, start.micros() + n * 40_000 + 1000);
            r.timecode_in(source, gone, *now);
        }
        ran.extend(pass(r, *now));
    }
    ran
}

/// Look without timecode.
fn quiet(r: &mut Runner, now: &mut i64, ms: i64) -> Vec<String> {
    let mut ran = Vec::new();
    for _ in 0..ms / 40 {
        *now += 40_000;
        ran.extend(pass(r, *now));
    }
    ran
}

#[test]
fn a_timeline_follows_timecode_over_a_jump_and_a_loss() {
    let mut r = desk(&[
        "timecode 1 source artnet",
        "timeline add Song rate 25",
        "timeline 1 source 1",
        "timeline 1 offset -01:00:00:00",
        "timeline 1 at 00:00:01:00 do c 1 1",
        "timeline 1 at 00:00:05:00 do master 40",
        "timeline 1 at 00:00:20:00 do c 2 1",
        "timeline 1 at 00:00:23:00 do g 1",
        "timeline 1 at 00:00:30:00 do c 3 1",
        "timeline 1 start",
    ]);
    let tc = Source::Artnet;
    let mut now = 0;
    assert!(quiet(&mut r, &mut now, 1000).is_empty());
    let from = |start| [(&tc, Rate::Fps25, start)];
    let ran = feed(&mut r, &from("01:00:00:00"), &mut now, 2000);
    assert_eq!(cues(&r), ["1", "-"], "{ran:?}");
    assert!(r.command("timeline 1 go 00:00:05:00", 0).is_err());
    // A jump is a seek.
    let ran = feed(&mut r, &from("01:00:21:00"), &mut now, 1000);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(ran[0].contains("Left out, 1 events: master 40"), "{ran:?}");
    assert_eq!((cues(&r), master(&r)), (["2".into(), "-".into()], 100.0));
    // And one back.
    feed(&mut r, &from("01:00:02:00"), &mut now, 1000);
    assert_eq!(cues(&r), ["1", "-"]);
    // Lost: it stops, and goes on when timecode is back.
    feed(&mut r, &from("01:00:21:00"), &mut now, 1000);
    assert!(quiet(&mut r, &mut now, 5000).is_empty());
    assert_eq!(cues(&r), ["2", "-"]);
    let ran = feed(&mut r, &from("01:00:22:00"), &mut now, 2000);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(cues(&r), ["3", "-"]);
    // Set to run on, the timeline runs on.
    say(&mut r, "timecode 1 loss run 3");
    feed(&mut r, &from("01:00:28:00"), &mut now, 1000);
    let ran = quiet(&mut r, &mut now, 5000);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(ran[0].contains("at 00:00:30:00"), "{ran:?}");
}

#[test]
fn three_timelines_on_three_tracks_of_different_kinds() {
    let mut r = desk(&[
        "timecode 1 source artnet",
        "timecode 2 source mtc Desk",
        "timecode 3 source ltc Line",
        "timeline add One rate 25",
        "timeline 1 source 1",
        "timeline 1 at 00:00:01:00 do c 1 1",
        "timeline add Two rate 30",
        "timeline 2 source 2",
        "timeline 2 at 00:00:11:00 do c 2 2",
        "timeline add Three rate 25",
        "timeline 3 source 3",
        "timeline 3 at 00:00:21:00 do master 40",
        // Two on one track.
        "timeline add Four rate 30",
        "timeline 4 source 2",
        "timeline 4 at 00:00:11:15 do blackout on",
        "timeline 1 start",
        "timeline 2 start",
        "timeline 3 start",
        "timeline 4 start",
    ]);
    let artnet = Source::Artnet;
    let mtc = Source::Mtc("Desk".into());
    let ltc = Source::Ltc("Line".into());
    let all = [
        (&artnet, Rate::Fps25, "00:00:00:00"),
        (&mtc, Rate::Fps30, "00:00:10:00"),
        (&ltc, Rate::Fps25, "00:00:20:00"),
    ];
    let mut now = 0;
    let ran = feed(&mut r, &all, &mut now, 2000);
    assert_eq!(
        ran.iter().filter(|t| t.contains(" at 00")).count(),
        4,
        "{ran:?}"
    );
    assert_eq!((cues(&r), master(&r)), (["1".into(), "2".into()], 40.0));
    assert_eq!(r.view(0).unwrap()["blackout"], true);
}

#[test]
fn a_backup_runs_nothing_and_goes_on_from_its_timecode_when_it_takes_over() {
    let lines = [
        "timecode 1 source artnet",
        "timeline add Song rate 25",
        "timeline 1 source 1",
        "timeline 1 at 00:00:01:00 do c 1 1",
        "timeline 1 at 00:00:04:00 do c 2 2",
        "timeline add Clock rate 25",
        "timeline 2 at 00:00:01:00 do master 40",
        "timeline 2 at 00:00:09:00 do blackout on",
        "timeline add Stood rate 25",
        "timeline 3 source 1",
        "timeline 3 at 00:00:04:00 do master 10",
    ];
    for joined in [false, true] {
        let mut r = desk(&lines);
        let tc = Source::Artnet;
        let mut now = 0;
        match joined {
            true => {
                let playing = r.snapshot().timelines.find("Song").unwrap();
                let wall = r.snapshot().timelines.find("Clock").unwrap();
                let said = r.join_timelines(Some(&[playing, wall])).join("\n");
                assert!(said.contains("timeline 1 Song goes on"), "{said}");
                assert!(said.contains("timeline 2 Clock PLAYED ON"), "{said}");
                assert!(!said.contains("Stood"), "{said}");
            }
            false => {
                say(&mut r, "timeline 1 start");
                say(&mut r, "timeline 2 start");
                for n in 0..75 {
                    now += 40_000;
                    r.timecode_in(&tc, Timecode::from_frame(Rate::Fps25, n), now);
                    assert!(r.run_timelines(Light::Not, now).is_empty());
                }
                assert_eq!(cues(&r), ["-", "-"]);
            }
        }
        // It takes over at 00:00:03:00.
        let from = [(&tc, Rate::Fps25, "00:00:03:00")];
        let ran = feed(&mut r, &from, &mut now, 2000);
        assert_eq!(cues(&r), ["-", "2"], "{ran:?}");
        assert_eq!((ran.len(), master(&r)), (1, 100.0), "{ran:?}");
    }
}

#[test]
fn many_events_at_once_run_over_several_passes() {
    let mut r = desk(&["timeline add Many rate 25"]);
    for _ in 0..40 {
        say(&mut r, "timeline 1 at 00:00:00:00 do master 40");
    }
    say(&mut r, "timeline 1 start");
    assert_eq!(pass(&mut r, 0).len(), 32);
    assert_eq!(r.timelines_due(), Some(std::time::Duration::ZERO));
    assert_eq!(pass(&mut r, 0).len(), 8);
    assert!(pass(&mut r, 0).is_empty());
}

#[test]
fn only_the_person_and_users_change_timelines_and_events_do_what_the_calendar_does() {
    let mut r = desk(&["timeline add Song", "f 1"]);
    for command in [
        "timeline 1 go 00:00:01:00",
        "timeline add Two",
        "delete timeline 1",
        "output 1 sacn",
        "calendar off",
        "song next",
    ] {
        let line = format!("timeline 1 at 00:00:00:00 do {command}");
        assert!(r.command(&line, 0).is_err(), "{line}");
    }
    assert!(r.command("key F1 delete timeline 1", 0).is_err());
    let calendar = "calendar add Play at 18:00 daily do timeline 1 start";
    assert!(r.command(calendar, 0).is_err());
    let add = "timeline 1 at 00:00:00:00 do f 2".to_string();
    assert!(needs(&add).unwrap() > Right::Play);
    let mut place = None;
    let said = r.work_for("app", &mut place, 1, std::slice::from_ref(&add), |line| {
        needs(line).map(|_| ())
    });
    assert!(said["error"]
        .as_str()
        .unwrap()
        .contains("cannot change timelines"));

    // An event leaves the selection, and cannot undo or change a timeline,
    // also as a step of a macro in a show file edited by hand.
    say(&mut r, &add);
    say(&mut r, "record");
    say(&mut r, "master 90");
    say(&mut r, "macro Hand");
    say(&mut r, "timeline 1 at 00:00:00:00 do run Hand");
    let old = serde_json::json!([[{ "text": "master 90" }]]).to_string();
    for step in [
        "undo",
        "delete timeline 1",
        "timeline 1 stop",
        "output 1 sacn",
    ] {
        for wait in [false, true] {
            let mut steps = vec![serde_json::json!([{ "text": step }])];
            if wait {
                steps.insert(0, serde_json::json!([{ "text": "wait 1" }]));
            }
            let text = r.show().replace(&old, &Value::from(steps).to_string());
            let mut r = Runner::load(PATCH, FIXTURES, PROFILE, &text, 0).unwrap();
            say(&mut r, "f 1");
            let selected = r.view(0).unwrap()["selection"].clone();
            let before = r.snapshot().clone();
            say(&mut r, "timeline 1 start");
            let ran = format!("{:?}", pass(&mut r, 0));
            let later = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let all = format!("{ran}{:?}", r.go_on(later, 0));
            assert!(all.contains("a timeline cannot"), "{step}: {all}");
            assert_eq!(r.snapshot().timelines, before.timelines, "{step}");
            assert_eq!(r.snapshot().outputs, before.outputs, "{step}");
            assert_eq!(r.view(0).unwrap()["selection"], selected, "{step}");
        }
    }
}

#[test]
fn a_waiting_macro_of_a_timeline_stops_without_the_light_and_on_a_seek() {
    let mut r = desk(&[
        "record",
        "wait 1",
        "master 40",
        "macro Slow",
        "master 100",
        "timeline add Song rate 25",
        "timeline 1 at 00:00:00:00 do run Slow",
    ]);
    let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
    for stop in ["light", "seek", "stop"] {
        say(&mut r, "timeline 1 stop");
        say(&mut r, "timeline 1 start");
        pass(&mut r, 0);
        assert!(r.due().is_some(), "{stop}");
        match stop {
            "light" => {
                let ran = r.run_timelines(Light::Not, 0);
                assert!(ran[0].text.contains("does not have the light"));
            }
            "seek" => {
                say(&mut r, "timeline 1 go 00:00:05:00");
            }
            _ => {
                say(&mut r, "timeline 1 stop");
            }
        }
        assert!(r.go_on(later, 0).is_empty(), "{stop}");
        assert_eq!(master(&r), 100.0, "{stop}");
    }
}

#[test]
fn timelines_are_made_changed_and_removed() {
    let mut r = desk(&["timeline add 3 Walk in rate 29.97df"]);
    assert!(r.command("timeline add Walk in", 0).is_err());
    say(&mut r, "timeline 3 at 00:01:00;02 do c 1 1");
    say(&mut r, "timeline 3 at 00:00:01;00 do g 2");
    let shown = say(&mut r, "timeline 3");
    assert!(shown.contains("1: at 00:00:01;00 do g 2"), "{shown}");
    say(&mut r, "timeline 3 event 1 off");
    say(&mut r, "timeline 3 name Doors");
    assert!(say(&mut r, "timeline").starts_with("3 Doors: rate 29.97df, clock"));
    say(&mut r, "delete timeline Doors");
    assert!(r.snapshot().timelines.is_empty());
    say(&mut r, "restore");
    assert_eq!(r.snapshot().timelines.len(), 1);
    assert!(say(&mut r, "help timeline").contains("timeline NUMBER go TIME"));
}

#[test]
fn a_backup_that_does_not_know_what_was_played_starts_none() {
    let mut r = desk(&["timeline add Song", "timeline 1 source 1"]);
    let said = r.join_timelines(None).join("\n");
    assert!(said.contains("NONE IS STARTED"), "{said}");
    assert!(
        said.contains("timeline 1 start (timeline 1 Song)"),
        "{said}"
    );
    assert!(!r.timelines_run());
}

#[test]
fn a_seek_does_not_release_a_list_of_which_only_the_level_was_set() {
    let mut r = desk(&[
        "timeline add Song rate 25",
        "timeline 1 at 00:00:02:00 do level 50 2",
    ]);
    say(&mut r, "c 2 2");
    say(&mut r, "timeline 1 start");
    play(&mut r, 0, 3);
    say(&mut r, "timeline 1 go 00:00:01:00");
    pass(&mut r, 10 * S);
    assert_eq!(cues(&r), ["-", "2"]);
}

#[test]
fn a_jump_back_restores_a_level_that_the_timeline_set() {
    let mut r = desk(&[
        "timeline add Song rate 25",
        "timeline 1 at 00:00:00:00 do c 1 1",
        "timeline 1 at 00:00:02:00 do level 0",
        "timeline 1 at 00:00:05:00 do level 30",
    ]);
    let level = |r: &Runner| r.view(0).unwrap()["lists"][0]["level"].as_f64().unwrap();
    say(&mut r, "timeline 1 start");
    play(&mut r, 0, 3);
    assert_eq!(level(&r), 0.0);
    say(&mut r, "timeline 1 go 00:00:01:00");
    let ran = pass(&mut r, 10 * S);
    assert!(ran[0].contains("level 100%"), "{ran:?}");
    assert_eq!(level(&r), 100.0);
    // One that was set before the target is that.
    say(&mut r, "timeline 1 go 00:00:06:00");
    pass(&mut r, 20 * S);
    assert_eq!(level(&r), 30.0);
    // Also after a stop.
    say(&mut r, "timeline 1 stop");
    say(&mut r, "timeline 1 go 00:00:00:00");
    pass(&mut r, 30 * S);
    assert_eq!(level(&r), 100.0);
    // Once restored, what the operator pulls down stays.
    say(&mut r, "level 20");
    say(&mut r, "timeline 1 go 00:00:01:00");
    pass(&mut r, 40 * S);
    assert_eq!(level(&r), 20.0);
}

#[test]
fn pause_and_start_on_a_standing_track_do_nothing_again() {
    let mut r = desk(&[
        "timecode 1 source artnet",
        "timeline add Song rate 25",
        "timeline 1 source 1",
        "timeline 1 at 00:00:00:00 do master 40",
        "timeline 1 at 00:00:10:00 do g 1",
        "timeline 1 start",
    ]);
    let tc = Source::Artnet;
    let stands = Timecode::parse(Rate::Fps25, "00:00:10:00").unwrap();
    let mut now = 0;
    let mut stand = |r: &mut Runner| {
        let mut ran = Vec::new();
        for _ in 0..25 {
            now += 40_000;
            r.timecode_in(&tc, stands, now);
            ran.extend(pass(r, now));
        }
        ran
    };
    let ran = stand(&mut r);
    assert!(ran.iter().any(|t| t.contains("at 00:00:10:00")), "{ran:?}");
    let before = cues(&r);
    say(&mut r, "timeline 1 pause");
    assert!(stand(&mut r).is_empty());
    say(&mut r, "timeline 1 start");
    let ran = stand(&mut r);
    assert!(ran.is_empty(), "{ran:?}");
    assert_eq!(cues(&r), before);
}
