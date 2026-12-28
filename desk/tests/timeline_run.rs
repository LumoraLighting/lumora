//! Timelines play, by a clock and timecode that are made up here. Nothing is
//! sent.

use lumora_desk::apps::{needs, Right};
use lumora_desk::calendar::Light;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::timecode::{Rate, Timecode};
use lumora_desk::tracks::Source;
use serde_json::{json, Value};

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

fn events(r: &mut Runner) -> Vec<String> {
    let text = say(r, "timeline 1");
    text.lines().skip(1).map(String::from).collect()
}

#[test]
fn a_recording_keeps_what_a_person_does_and_undo_takes_it_back_as_one_step() {
    let mut r = desk(&[
        "record",
        "g 1",
        "macro Step",
        "c 1 1",
        "snapshot Look save",
        "r all",
        "timeline add Song rate 25",
        "timeline 1 at 00:00:30:00 do g 2",
    ]);
    assert!(say(&mut r, "timeline 1 record").contains("records"));
    assert!(pass(&mut r, 0).is_empty());
    say(&mut r, "g");
    assert!(play(&mut r, 1, 2).is_empty());
    // What a person does besides does not break up the step.
    say(&mut r, "f 1");
    say(&mut r, "dimmer 5");
    say(&mut r, "store 4");
    say(&mut r, "clear");
    r.control("osc:/go", 1.0, 0).unwrap();
    say(&mut r, "c 3 2");
    // What is refused is not kept, nor a level, nor what a program does.
    assert!(r.command("c 9", 0).is_err());
    say(&mut r, "level 50");
    let mut place = None;
    r.work_for("App", &mut place, 1, &["g 2".to_string()], |_| Ok(()));
    assert!(play(&mut r, 3, 4).is_empty());
    say(&mut r, "b 2");
    say(&mut r, "r 2");
    say(&mut r, "snapshot Look");
    say(&mut r, "run Step");
    r.work_as("Ann", "1.2.3.4", Right::Play, None, &["r all".to_string()])
        .unwrap();
    assert!(say(&mut r, "timeline").contains("recording 7 events"));
    assert!(!r.is_saved());
    // Back in time, what was recorded does not run again in this pass.
    say(&mut r, "timeline 1 go 00:00:00:00");
    pass(&mut r, 10 * S);
    say(&mut r, "timeline 1 start");
    assert!(play(&mut r, 11, 15).is_empty());
    let said = say(&mut r, "timeline 1 record off");
    assert!(said.contains("kept 7 recorded events"), "{said}");
    let all = events(&mut r);
    let expected = [
        "at 00:00:00:00 do g 1",
        "at 00:00:02:00 do c 3 2",
        "at 00:00:04:00 do b 2",
        "at 00:00:04:00 do r 2",
        "at 00:00:04:00 do snapshot",
        "at 00:00:04:00 do g 1",
        "at 00:00:04:00 do r all",
        "at 00:00:30:00 do g 2",
    ];
    assert_eq!(all.len(), expected.len(), "{all:?}");
    for (event, wanted) in all.iter().zip(expected) {
        assert!(event.contains(wanted), "{all:?}");
    }
    // Nothing more is kept, and one undo takes the pass back.
    say(&mut r, "g");
    assert_eq!(events(&mut r).len(), 8);
    say(&mut r, "undo");
    assert_eq!(events(&mut r).len(), 1);
    say(&mut r, "redo");
    assert_eq!(events(&mut r).len(), 8);
}

#[test]
fn a_recording_ends_on_stop_without_the_light_and_when_the_timeline_is_full() {
    let mut r = desk(&["timeline add Song rate 25"]);
    say(&mut r, "timeline 1 record");
    say(&mut r, "g");
    assert!(say(&mut r, "timeline 1 stop").contains("kept 1 recorded"));
    assert!(r.command("timeline 1 record off", 0).is_err());
    say(&mut r, "timeline 1 record");
    say(&mut r, "g");
    let ran = r.run_timelines(Light::Not, S);
    assert!(ran[0].text.contains("kept 1 recorded"), "{ran:?}");
    // Undo during a pass ends it and takes it back.
    say(&mut r, "timeline 1 record");
    say(&mut r, "g");
    say(&mut r, "undo");
    assert_eq!(events(&mut r).len(), 2);
    say(&mut r, "timeline 1 record");
    let mut last = String::new();
    for _ in 0..998 {
        last = say(&mut r, "c 1");
    }
    assert!(last.contains("RECORDING ENDED"), "{last}");
    assert_eq!(events(&mut r).len(), 1000);
    assert!(r.command("timeline 1 record", 0).is_err());
    // Not a macro, and not another program.
    say(&mut r, "timeline 1 event 1 off");
    let mut place = None;
    let line = ["timeline 1 record".to_string()];
    let done = r.work_for("App", &mut place, 1, &line, |_| Ok(()));
    assert!(done["error"].is_string(), "{done}");
    assert!(r.command("key F1 timeline 1 record", 0).is_err());
}

#[test]
fn events_are_moved_and_quantized_to_frames_seconds_and_beats() {
    let mut r = desk(&[
        "timeline add Song rate 25",
        "timeline 1 at 00:00:00:07 do g 1",
        "timeline 1 at 00:00:01:13 do g 2",
        "timeline 1 at 00:00:02:02 do r all",
    ]);
    let times = |r: &mut Runner| -> Vec<String> {
        let all = events(r);
        all.iter()
            .map(|e| e[e.find("00:").unwrap()..][..11].to_string())
            .collect()
    };
    say(&mut r, "timeline 1 event 1 at 00:00:03:01");
    assert_eq!(times(&mut r), ["00:00:01:13", "00:00:02:02", "00:00:03:01"]);
    say(&mut r, "timeline 1 quantize 5 frames");
    assert_eq!(times(&mut r), ["00:00:01:15", "00:00:02:00", "00:00:03:00"]);
    say(&mut r, "timeline 1 quantize 1 seconds");
    assert_eq!(times(&mut r), ["00:00:02:00", "00:00:02:00", "00:00:03:00"]);
    say(&mut r, "undo");
    assert_eq!(times(&mut r), ["00:00:01:15", "00:00:02:00", "00:00:03:00"]);
    // At 120 BPM a beat is half a second.
    say(&mut r, "speedmaster 2 40");
    say(&mut r, "tempo 120");
    say(&mut r, "timeline 1 quantize 1 beats");
    assert_eq!(times(&mut r), ["00:00:01:13", "00:00:02:00", "00:00:03:00"]);
    say(&mut r, "timeline 1 quantize 1 beats speedmaster 2");
    assert_eq!(times(&mut r), ["00:00:01:13", "00:00:01:13", "00:00:03:00"]);
    for wrong in ["0 frames", "1.5 frames", "1 minutes", "nan seconds"] {
        let line = format!("timeline 1 quantize {wrong}");
        assert!(r.command(&line, 0).is_err(), "{line}");
    }
}

#[test]
fn only_what_is_done_ends_a_recording_and_the_end_is_said() {
    let mut r = desk(&["timeline add record rate 25", "f 1", "dimmer 5"]);
    say(&mut r, "store 9");
    say(&mut r, "undo");
    say(&mut r, "timeline record record");
    say(&mut r, "g");
    // Refused: the show is as it was, and it still records.
    for line in ["q", "open other.json", "timeline 1 at x do g"] {
        assert!(r.command(line, 0).is_err(), "{line}");
    }
    assert!(say(&mut r, "timeline").contains("recording 1 events"));
    assert!(events(&mut r).is_empty());
    // Redo keeps what there is to redo, and a list of versions is harmless.
    let said = say(&mut r, "redo");
    assert_eq!(said, "done again: store 9");
    assert!(matches!(r.command("earlier", 0), Ok(Reply::Versions)));
    assert!(say(&mut r, "timeline").contains("recording 1 events"));
    assert!(matches!(r.command("save", 0), Ok(Reply::Save(None))));
    let news = r.recording_news();
    assert!(news[0].contains("kept 1 recorded events"), "{news:?}");
    assert_eq!(events(&mut r).len(), 1);
    // With nothing in the pass, undo takes back what was before it.
    say(&mut r, "timeline 1 record");
    say(&mut r, "undo");
    assert!(say(&mut r, "timeline").contains("recording 0 events"));
}

#[test]
fn a_timeline_on_a_track_records_only_where_there_is_a_position() {
    let mut r = desk(&[
        "timecode 1 source artnet",
        "timeline add Song rate 25",
        "timeline 1 source 1",
    ]);
    let refused = r.command("timeline 1 record", 0).unwrap_err();
    assert!(refused.contains("has no position"), "{refused}");
    let tc = Source::Artnet;
    let mut now = 0;
    feed(&mut r, &[(&tc, Rate::Fps25, "00:00:05:00")], &mut now, 1000);
    match r.command("timeline 1 record", now) {
        Ok(Reply::Text(_)) => {}
        other => panic!("{other:?}"),
    }
    say(&mut r, "g");
    quiet(&mut r, &mut now, 5000);
    assert!(say(&mut r, "g").contains("NOT RECORDED"));
    say(&mut r, "timeline 1 record off");
    let all = events(&mut r);
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].contains("at 00:00:05:"), "{all:?}");
}

fn told(r: &Runner) -> (Value, Value) {
    let view = r.view(0).unwrap();
    (view["timelines"].clone(), view["transport"].clone())
}

fn held(r: &Runner, at: usize) -> Value {
    let id = told(r).0[at]["id"].as_str().unwrap().to_string();
    r.timeline_view(&id).unwrap()
}

#[test]
fn the_page_is_told_the_timelines_and_where_they_are() {
    let mut r = desk(&[
        "timecode 1 source artnet",
        "timeline add 2 Song rate 25",
        "timeline add 1 Doors",
        "timeline 1 source 1",
        "timeline 1 offset -00:00:10:00",
        "timeline 2 at 00:00:02:00 do g 1",
        "timeline 2 marker at 00:00:01:00 Verse",
    ]);
    let (all, transport) = told(&r);
    let id = all[1]["id"].as_str().unwrap().to_string();
    assert_eq!(
        all[1],
        json!({ "id": id, "number": 2, "name": "Song", "rate": "25", "source": "clock",
            "offset": "00:00:00:00", "events": 1, "markers": 1 })
    );
    assert_eq!(all[0]["source"], "track 1");
    assert_eq!(all[0]["offset"], "-00:00:10:00");
    // Stopped ones are not there.
    assert_eq!(transport, json!({}));

    say(&mut r, "timeline 2 start");
    play(&mut r, 0, 3);
    assert_eq!(
        told(&r).1[&id],
        json!({ "state": "playing", "at": "00:00:03:00", "frame": 75, "seconds": 3.0, "waits": false, "recording": null })
    );
    say(&mut r, "timeline 2 pause");
    assert_eq!(told(&r).1[&id]["state"], "paused");
    say(&mut r, "timeline 2 record");
    say(&mut r, "g 1");
    assert_eq!(told(&r).1[&id]["recording"], 1);
    say(&mut r, "timeline 2 stop");
    say(&mut r, "timeline 1 start");
    let doors = all[0]["id"].as_str().unwrap();
    assert_eq!(told(&r).1[doors]["waits"], true);
    assert_eq!(told(&r).1[&id], Value::Null);
    assert_eq!(told(&r).0[1]["events"], 2);
    assert!(r.timeline_view("nothing").is_err());
}

#[test]
fn the_page_is_told_the_events_and_markers_and_they_can_be_changed() {
    let mut r = desk(&["timeline add Song rate 25"]);
    let list = |r: &Runner| {
        let held = held(r, 0);
        let events = held["events"].as_array().unwrap().iter();
        let events: Vec<String> = events
            .map(|e| format!("{} {}", e["at"], e["command"][1]).replace('"', ""))
            .collect();
        let markers = held["markers"].as_array().unwrap().iter();
        let markers: Vec<String> = markers
            .map(|m| format!("{} {}", m["at"], m["name"]).replace('"', ""))
            .collect();
        (events, markers)
    };
    say(&mut r, "timeline 1 at 00:00:02:00 do g 1");
    say(&mut r, "timeline 1 marker at 00:00:08:00 Chorus");
    // A name is only a name, whatever words it has.
    say(&mut r, "timeline 1 marker at 00:00:01:00 do  <b>off</b>");
    let (events, markers) = list(&r);
    assert_eq!(events, ["00:00:02:00 g 1"]);
    assert_eq!(markers, ["00:00:01:00 do <b>off</b>", "00:00:08:00 Chorus"]);
    assert_eq!(held(&r, 0)["events"][0]["frame"], 50);
    let shown = say(&mut r, "timeline 1");
    assert!(shown.contains("marker 2: at 00:00:08:00 Chorus"), "{shown}");

    say(&mut r, "timeline 1 event 1 do c 2 2");
    say(&mut r, "timeline 1 event 1 at 00:00:03:00");
    say(&mut r, "timeline 1 marker 1 name Verse 2");
    say(&mut r, "timeline 1 marker 1 at 00:00:09:00");
    let (events, markers) = list(&r);
    assert_eq!(events, ["00:00:03:00 c 2 2"]);
    assert_eq!(markers, ["00:00:08:00 Chorus", "00:00:09:00 Verse 2"]);
    say(&mut r, "timeline 1 marker 1 off");
    say(&mut r, "timeline 1 event 1 off");
    assert_eq!(list(&r), (vec![], vec!["00:00:09:00 Verse 2".to_string()]));
    say(&mut r, "undo");
    assert_eq!(list(&r).0.len(), 1);

    let long = format!("timeline 1 marker 1 name {}", "x".repeat(61));
    for line in [
        "timeline 1 event 1 do timeline 1 start",
        "timeline 1 event 2 do g 1",
        "timeline 1 marker 2 off",
        "timeline 1 marker 0 off",
        "timeline 1 marker at soon Chorus",
        &long,
    ] {
        assert!(r.command(line, 0).is_err(), "{line}");
    }
    assert_eq!(list(&r).1, ["00:00:09:00 Verse 2"]);
    // Only who may change can change them.
    for line in [
        "timeline 1 event 1 do g 1",
        "timeline 1 marker at 00:00:00:00 A",
        "timeline 1 marker 1 off",
    ] {
        assert!(lumora_desk::actions::changes_timeline(line), "{line}");
        assert_eq!(needs(line), Ok(Right::Change), "{line}");
    }
}

#[test]
fn an_event_number_is_that_of_the_list_without_what_is_being_recorded() {
    let listed = |line: &str| {
        let mut r = desk(&[
            "timeline add Song rate 25",
            "timeline 1 at 00:00:10:00 do master 10",
            "timeline 1 at 00:00:20:00 do master 20",
            "timeline 1 record",
            // Recorded at the start, before both.
            "g 1",
        ]);
        say(&mut r, line);
        let shown = say(&mut r, "timeline 1");
        let events = shown.lines().skip(1);
        let events = events.map(|l| l.split_once(": at ").unwrap().1.to_string());
        events.collect::<Vec<_>>()
    };
    let (first, ten, twenty) = (
        "00:00:00:00 do g 1",
        "00:00:10:00 do master 10",
        "00:00:20:00 do master 20",
    );
    assert_eq!(listed("timeline 1 event 1 off"), [first, twenty]);
    assert_eq!(
        listed("timeline 1 event 2 do master 30"),
        [first, ten, "00:00:20:00 do master 30"]
    );
    assert_eq!(
        listed("timeline 1 event 1 at 00:00:30:00"),
        [first, twenty, "00:00:30:00 do master 10"]
    );
    assert_eq!(
        listed("timeline 1 event 1 at 00:00:30:00 do master 40"),
        [first, twenty, "00:00:30:00 do master 40"]
    );
    // One that is not there does not come to be a recorded one.
    let mut r = desk(&["timeline add Song rate 25", "timeline 1 record", "g 1"]);
    assert!(r.command("timeline 1 event 1 off", 0).is_err());
    assert!(say(&mut r, "timeline").contains("recording 1 events"));
}

#[test]
fn transport_seconds_are_the_rational_drop_frame_position() {
    let mut r = desk(&["timeline add 1 Reference rate 29.97df"]);
    say(&mut r, "timeline 1 go 00:01:00;02");
    let (all, transport) = told(&r);
    let id = all[0]["id"].as_str().unwrap();
    assert_eq!(transport[id]["at"], "00:01:00;02");
    assert_eq!(transport[id]["frame"], 1800);
    assert!((transport[id]["seconds"].as_f64().unwrap() - 60.06).abs() < 1e-9);
}
