//! The ten timecode tracks, with made-up sources and a made-up clock. Nothing
//! is sent.

use lumora_desk::apps::{needs, Right};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::timecode::{Rate, Timecode};
use lumora_desk::tracks::{Source, State, Status, Track, MAX_TRACKS};
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn desk(show: &str, lines: &[&str]) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap();
    for line in lines {
        say(&mut r, line);
    }
    r
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        Ok(_) => panic!("{line}: not a text"),
        Err(e) => panic!("{line}: {e}"),
    }
}

fn refused(r: &mut Runner, line: &str) -> String {
    let before = r.show();
    let why = match r.command(line, 0) {
        Err(e) => e,
        Ok(_) => panic!("{line} was done"),
    };
    assert_eq!(r.show(), before, "{line}");
    why
}

fn artnet() -> Source {
    Source::Artnet
}

fn tc(rate: Rate, text: &str) -> Timecode {
    Timecode::parse(rate, text).unwrap()
}

/// The time of frame `n` at this rate, in microseconds.
fn when(rate: Rate, n: i64) -> i64 {
    let (num, den) = rate.per_second();
    n * i64::from(den) * 1_000_000 / i64::from(num)
}

/// Feed `count` frames in a row, `step` frames apart, from `start`, the first
/// at `now`. Returns the time of the last.
fn run(r: &mut Runner, source: &Source, start: Timecode, step: i64, count: i64, now: i64) -> i64 {
    let mut t = now;
    for n in 0..count {
        t = now + when(start.rate(), n);
        r.timecode_in(source, start.offset(n * step), t);
    }
    t
}

fn track(r: &mut Runner, number: u8, now: i64) -> Status {
    r.timecode_tracks(now)[usize::from(number) - 1]
}

fn at(r: &mut Runner, number: u8, now: i64) -> (State, String) {
    let status = track(r, number, now);
    let position = status.position.map(|p| p.to_string());
    (status.state, position.unwrap_or_default())
}

fn is(state: State, position: &str) -> (State, String) {
    (state, position.into())
}

#[test]
fn ten_tracks_at_their_own_rates() {
    let mut r = desk("[]", &[]);
    for n in 1..=MAX_TRACKS {
        let rate = Rate::ALL[usize::from(n) % 6].name();
        say(&mut r, &format!("timecode {n} source ltc In {n}"));
        say(&mut r, &format!("timecode {n} rate {rate}"));
    }
    let start = |n: u8| Timecode::new(Rate::ALL[usize::from(n) % 6], n, 0, 0, 0).unwrap();
    let source = |n: u8| Source::Ltc(format!("In {n}"));
    for k in 0..30 {
        for n in 1..=MAX_TRACKS {
            let t = when(start(n).rate(), k);
            r.timecode_in(&source(n), start(n).offset(k), t);
        }
    }
    for n in 1..=MAX_TRACKS {
        let t = when(start(n).rate(), 29);
        let want = start(n).offset(29).to_string();
        assert_eq!(at(&mut r, n, t), is(State::Locked, &want), "{n}");
    }
}

#[test]
fn it_locks_after_a_few_and_smooths_jitter() {
    let mut r = desk("[]", &["timecode 1 source artnet"]);
    let start = tc(Rate::Fps25, "01:00:00:00");
    for n in 0..3 {
        r.timecode_in(&artnet(), start.offset(n), when(Rate::Fps25, n));
        assert_eq!(at(&mut r, 1, when(Rate::Fps25, n)), is(State::None, ""));
    }
    for n in 3..100 {
        // Up to 15 ms early or late.
        let jitter = [0, 15_000, -12_000, 9_000, -15_000][n as usize % 5];
        r.timecode_in(&artnet(), start.offset(n), when(Rate::Fps25, n) + jitter);
    }
    assert_eq!(
        at(&mut r, 1, when(Rate::Fps25, 99) + 20_000),
        is(State::Locked, "01:00:03:24")
    );
}

#[test]
fn one_wrong_position_is_left_out_and_a_jump_needs_more() {
    let mut r = desk("[]", &["timecode 1 source artnet"]);
    let start = tc(Rate::Fps25, "01:00:00:00");
    let t = run(&mut r, &artnet(), start, 1, 25, 0);
    let wrong = tc(Rate::Fps25, "05:00:00:00");
    r.timecode_in(&artnet(), wrong, t + 40_000);
    assert_eq!(at(&mut r, 1, t + 40_000), is(State::Locked, "01:00:01:00"));
    r.timecode_in(&artnet(), start.offset(26), t + 80_000);
    assert_eq!(at(&mut r, 1, t + 80_000).1, "01:00:01:01");

    // Two that fit each other are not yet a seek, three are.
    let mut t = t + 80_000;
    for n in 0..3 {
        t += 40_000;
        r.timecode_in(&artnet(), wrong.offset(n), t);
        let hours = track(&mut r, 1, t).position.unwrap().parts()[0];
        assert_eq!(hours, if n < 2 { 1 } else { 5 }, "{n}");
    }
    assert_eq!(at(&mut r, 1, t), is(State::Locked, "05:00:00:02"));
}

#[test]
fn loss_stops_or_runs_on() {
    let mut r = desk(
        "[]",
        &[
            "timecode 1 source artnet",
            "timecode 2 source artnet",
            "timecode 2 loss run 5",
        ],
    );
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, 1, 26, 0);
    assert_eq!(at(&mut r, 1, t + 200_000).0, State::Locked);
    assert_eq!(at(&mut r, 1, t + 300_000), is(State::Locked, "00:01:01:07"));
    assert_eq!(at(&mut r, 1, t + 2_000_000), is(State::Lost, "00:01:01:07"));
    assert_eq!(
        at(&mut r, 2, t + 2_000_000),
        is(State::RunningOn, "00:01:03:00")
    );
    assert_eq!(at(&mut r, 2, t + 9_000_000), is(State::Lost, "00:01:06:00"));

    // After a loss it locks again.
    let later = t + 10_000_000;
    let again = tc(Rate::Fps25, "00:02:00:00");
    let t = run(&mut r, &artnet(), again, 1, 3, later);
    assert_eq!(at(&mut r, 1, t).0, State::Lost);
    r.timecode_in(&artnet(), again.offset(3), t + 40_000);
    assert_eq!(at(&mut r, 1, t + 40_000), is(State::Locked, "00:02:00:03"));
}

#[test]
fn a_source_that_stands_still_has_stopped() {
    let mut r = desk("[]", &["timecode 1 source artnet"]);
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, 1, 10, 0);
    let t = run(&mut r, &artnet(), start.offset(9), 0, 20, t + 40_000);
    assert_eq!(at(&mut r, 1, t), is(State::Stopped, "00:01:00:09"));
    let t = run(&mut r, &artnet(), start.offset(10), 1, 3, t + 40_000);
    assert_eq!(at(&mut r, 1, t), is(State::Locked, "00:01:00:12"));
}

#[test]
fn backwards() {
    let mut r = desk("[]", &["timecode 1 source artnet", "timecode 1 loss run 2"]);
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, -1, 26, 0);
    assert_eq!(at(&mut r, 1, t), is(State::Locked, "00:00:59:00"));
    assert_eq!(
        at(&mut r, 1, t + 1_000_000),
        is(State::RunningOn, "00:00:58:00")
    );
    // A jump back while it runs forwards is a seek too.
    let t = run(&mut r, &artnet(), start, 1, 25, t + 3_000_000);
    let t = run(
        &mut r,
        &artnet(),
        tc(Rate::Fps25, "00:00:10:00"),
        1,
        5,
        t + 40_000,
    );
    assert_eq!(at(&mut r, 1, t), is(State::Locked, "00:00:10:04"));
}

#[test]
fn midnight_and_offsets() {
    let mut r = desk(
        "[]",
        &[
            "timecode 1 source artnet",
            "timecode 2 source artnet",
            "timecode 2 offset -00:00:10:00",
            "timecode 3 source artnet",
            "timecode 3 offset 00:00:01:00",
        ],
    );
    let start = tc(Rate::Fps29_97Drop, "23:59:59;00");
    let t = run(&mut r, &artnet(), start, 1, 60, 0);
    assert_eq!(at(&mut r, 1, t), is(State::Locked, "00:00:00;29"));
    assert_eq!(at(&mut r, 2, t), is(State::Locked, "23:59:50;29"));
    assert_eq!(at(&mut r, 3, t), is(State::Locked, "00:00:01;29"));
}

#[test]
fn another_rate_is_said_and_not_followed() {
    let mut r = desk("[]", &["timecode 1 source artnet", "timecode 1 rate 25"]);
    let start = tc(Rate::Fps30, "01:00:00:00");
    let t = run(&mut r, &artnet(), start, 1, 10, 0);
    let status = track(&mut r, 1, t);
    assert_eq!((status.state, status.position), (State::None, None));
    assert_eq!(status.wrong_rate, Some(Rate::Fps30));
    let listed = match r.command("timecode", t).unwrap() {
        Reply::Text(text) => text,
        _ => panic!(),
    };
    assert!(listed.contains("The source is at 30, which is not followed"));
    assert_eq!(listed.lines().count(), usize::from(MAX_TRACKS));
}

#[test]
fn commands_set_list_and_undo() {
    let mut r = desk("[]", &[]);
    let empty = r.show();
    assert!(!empty.contains("timecode"));
    say(&mut r, "timecode 10 name Main act");
    say(&mut r, "timecode 10 source mtc Desk MIDI");
    say(&mut r, "timecode 10 rate 29.97df");
    say(&mut r, "timecode 10 offset -01:00:00;00");
    say(&mut r, "timecode 10 loss run 8");
    let list = say(&mut r, "timecode");
    assert!(list.contains("10 Main act: source mtc Desk MIDI, rate 29.97df, offset -01:00:00:00, when lost run on for 8 s. none"), "{list}");
    let show = Show::loads(&r.show()).unwrap();
    assert_eq!(Show::loads(&show.dumps()).unwrap(), show);
    let kept: Value = serde_json::from_str(&show.dumps()).unwrap();
    assert_eq!(
        kept["timecode"]["10"]["source"],
        json!({ "mtc": "Desk MIDI" })
    );
    assert_eq!(show.timecode.get(1), Track::default());

    for _ in 0..5 {
        say(&mut r, "undo");
    }
    assert!(Show::loads(&r.show()).unwrap().timecode.is_empty());
    say(&mut r, "redo");
    assert!(r.show().contains("Main act"));

    for line in [
        "timecode 0 name x",
        "timecode 11 name x",
        "timecode 1 rate 26",
        "timecode 1 offset 10",
        "timecode 1 loss run 0",
        "timecode 1 source mtc",
    ] {
        refused(&mut r, line);
    }
}

#[test]
fn an_older_show_opens_unchanged() {
    let older = Show::loads("{}").unwrap();
    assert!(older.timecode.is_empty());
    assert!(!older.dumps().contains("timecode"));
    for wrong in [
        json!({ "11": {} }),
        json!({ "1": { "rate": "26" } }),
        json!({ "1": { "offset": "x" } }),
        json!({ "1": { "run_on": 0 } }),
    ] {
        let text = json!({ "timecode": wrong }).to_string();
        assert!(Show::loads(&text).is_err(), "{text}");
    }
}

#[test]
fn only_the_person_at_the_computer_chooses_a_source() {
    let line = "timecode 1 source artnet";
    assert!(needs(line).unwrap_err().contains("person at the computer"));
    assert_eq!(needs("timecode"), Ok(Right::Look));
    assert_eq!(needs("timecode 1 name x"), Ok(Right::Change));

    let mut r = desk("[]", &["song add A"]);
    refused(&mut r, &format!("song 1 do {line}"));
    refused(&mut r, &format!("calendar add A at 1:00 daily do {line}"));

    // A user on the network and another program.
    let lines = [line.to_string()];
    assert!(r
        .work_as("Kim", "10.0.0.2", Right::Change, None, &lines)
        .is_err());
    let done = r.work_for("tool", &mut None, 1, &lines, |_| Ok(()));
    assert!(done["error"].as_str().unwrap().contains("cannot"), "{done}");

    // Nor by taking back what was chosen.
    say(&mut r, line);
    let undo = ["undo all".to_string()];
    let done = r.work_for("tool", &mut None, 2, &undo, |_| Ok(()));
    assert!(done["error"].is_string(), "{done}");
    say(&mut r, "song 1 do undo");
    say(&mut r, "timecode 1 source off");
    let why = refused(&mut r, "song go 1");
    assert!(
        why.contains("a song cannot choose a timecode source"),
        "{why}"
    );
    let done = r.work_for("tool", &mut None, 3, &["timecode 1 name x".into()], |_| {
        Ok(())
    });
    assert_eq!(done["error"], Value::Null);
    assert!(!r.show().contains("artnet"));
    say(&mut r, line);

    // A show file edited by hand.
    let mut show: Value = serde_json::from_str(&r.show()).unwrap();
    show["songs"][0]["command"] = json!([{ "text": "timecode 1 source off" }]);
    let mut r = desk(&show.to_string(), &[]);
    refused(&mut r, "song go 1");
}

#[test]
fn an_offset_that_is_not_text_of_numbers_is_refused() {
    let mut r = desk("[]", &["timecode 1 rate 29.97df"]);
    for offset in ["00:00:00\u{e9}0", "0000000\u{e9}00", "00:00:0\u{20ac}0"] {
        refused(&mut r, &format!("timecode 1 offset {offset}"));
        let track = json!({ "rate": "29.97df", "offset": offset });
        let text = json!({ "timecode": { "1": track } }).to_string();
        assert!(Show::loads(&text).is_err(), "{offset}");
    }
}

#[test]
fn one_repeated_position_does_not_take_a_track_back() {
    let mut r = desk("[]", &["timecode 1 source artnet", "timecode 1 loss run 5"]);
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, 1, 26, 0);
    for after in [200_000, 1_000_000] {
        r.timecode_in(&artnet(), start.offset(25), t + after);
        let (_, position) = at(&mut r, 1, t + after);
        assert_ne!(position, "00:01:01:00", "{after}");
    }
    // Several of them are a source that stands still.
    let t = run(&mut r, &artnet(), start.offset(25), 0, 10, t + 2_000_000);
    assert_eq!(at(&mut r, 1, t), is(State::Stopped, "00:01:01:00"));
}

#[test]
fn the_loss_setting_counts_as_it_was_at_the_loss() {
    let mut r = desk(
        "[]",
        &[
            "timecode 1 source artnet",
            "timecode 2 source artnet",
            "timecode 2 loss run 5",
        ],
    );
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, 1, 26, 0);
    say(&mut r, "timecode 1 loss run 60");
    // Nothing asked between the loss and the change.
    r.command("timecode 1 loss run 60", t + 1_000_000).unwrap();
    assert_eq!(at(&mut r, 2, t + 1_000_000).0, State::RunningOn);
    r.command("timecode 2 loss stop", t + 2_000_000).unwrap();
    assert_eq!(at(&mut r, 2, t + 3_000_000).0, State::RunningOn);
    r.command("timecode 1 loss stop", t + 3_000_000).unwrap();
    r.command("timecode 1 loss run 60", t + 4_000_000).unwrap();
    assert_eq!(at(&mut r, 2, t + 9_000_000), is(State::Lost, "00:01:06:00"));
}

#[test]
fn a_lost_track_is_not_started_by_a_new_setting() {
    let mut r = desk("[]", &["timecode 1 source artnet"]);
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, 1, 26, 0);
    r.command("timecode 1 loss run 60", t + 1_000_000).unwrap();
    assert_eq!(at(&mut r, 1, t + 2_000_000), is(State::Lost, "00:01:01:07"));
}

#[test]
fn one_reading_at_another_rate_keeps_the_lock() {
    let mut r = desk("[]", &["timecode 1 source artnet"]);
    let start = tc(Rate::Fps25, "00:01:00:00");
    let t = run(&mut r, &artnet(), start, 1, 26, 0);
    let other = tc(Rate::Fps30, "00:01:01:00");
    r.timecode_in(&artnet(), other, t + 40_000);
    assert_eq!(at(&mut r, 1, t + 40_000), is(State::Locked, "00:01:01:01"));
    r.timecode_in(&artnet(), start.offset(27), t + 80_000);
    assert_eq!(at(&mut r, 1, t + 80_000), is(State::Locked, "00:01:01:02"));
    // Several in a row are the rate of the source now.
    let t = run(&mut r, &artnet(), other, 1, 5, t + 120_000);
    assert_eq!(at(&mut r, 1, t), is(State::Locked, "00:01:01:04"));
    assert_eq!(track(&mut r, 1, t).position.unwrap().rate(), Rate::Fps30);
}

#[test]
fn twice_the_speed_is_not_followed() {
    let mut r = desk("[]", &["timecode 1 source artnet"]);
    let start = tc(Rate::Fps25, "00:01:00:00");
    for step in [2, -2] {
        let t = run(&mut r, &artnet(), start, step, 50, 0);
        assert_eq!(at(&mut r, 1, t), is(State::None, ""), "{step}");
    }
    // Nor after it was locked.
    let t = run(&mut r, &artnet(), start, 1, 26, 10_000_000);
    let t = run(&mut r, &artnet(), start.offset(27), 2, 50, t + 40_000);
    assert_eq!(at(&mut r, 1, t).0, State::Lost);
}

#[test]
fn the_page_is_told_the_ten_tracks() {
    let mut r = desk(
        "[]",
        &[
            "timecode 1 name Band",
            "timecode 1 source artnet 127.0.0.1 stream 2 from 127.0.0.3",
            "timecode 1 loss run 5",
            "timecode 2 source mtc <b>MTC</b> in",
            "timecode 2 offset -00:00:10:00",
            "timecode 3 source ltc Stage box channel 2",
            "timecode 3 rate 29.97df",
            "timeline add Song",
            "timeline 1 source 1",
        ],
    );
    let told = |r: &Runner, now| r.view(now).unwrap()["timecode"]["tracks"].clone();
    let tracks = told(&r, 0);
    assert_eq!(tracks.as_array().unwrap().len(), usize::from(MAX_TRACKS));
    assert_eq!(
        tracks[0]["source"],
        json!({ "kind": "artnet", "card": "127.0.0.1", "stream": 2, "from": "127.0.0.3" })
    );
    assert_eq!(
        (&tracks[0]["name"], &tracks[0]["run_on"]),
        (&json!("Band"), &json!(5))
    );
    // A name of a device is told as it is, for the page to show as text.
    assert_eq!(
        tracks[1]["source"],
        json!({ "kind": "mtc", "input": "<b>MTC</b> in" })
    );
    assert_eq!(tracks[1]["offset"], "-00:00:10:00");
    assert_eq!(
        tracks[2]["source"],
        json!({ "kind": "ltc", "input": "Stage box", "channel": 2 })
    );
    assert_eq!(tracks[2]["rate"], "29.97df");
    assert_eq!(tracks[3]["source"], Value::Null);
    for n in 0..4 {
        assert_eq!(tracks[n]["state"], "none", "{n}");
        assert_eq!(tracks[n]["position"], Value::Null, "{n}");
    }
    // The page finds which timelines follow a track here.
    assert_eq!(r.view(0).unwrap()["timelines"][0]["source"], "track 1");

    let source = Source::ArtnetIn(lumora_desk::tracks::ArtnetIn {
        card: "127.0.0.1".parse().unwrap(),
        stream: 2,
        from: Some("127.0.0.3".parse().unwrap()),
    });
    let t = run(&mut r, &source, tc(Rate::Fps25, "00:01:00:00"), 1, 26, 0);
    let one = |now| told(&r, now)[0].clone();
    let locked = one(t);
    assert_eq!(
        (&locked["state"], &locked["speed"]),
        (&json!("locked"), &json!(1))
    );
    assert_eq!(
        locked["position"],
        json!({ "frame": 1525, "per_second": [25, 1], "numbers": 25, "drop": false, "rate": "25" })
    );
    assert_eq!(one(t + 1_000_000)["state"], "running on");
    assert_eq!(one(t + 1_000_000)["speed"], 1);
    let lost = one(t + 9_000_000);
    assert_eq!(
        (&lost["state"], &lost["speed"]),
        (&json!("lost"), &json!(0))
    );
    // To be told does not move a track.
    assert_eq!(one(t)["state"], "locked");

    let cards = vec![("lo".to_string(), "127.0.0.1".parse().unwrap())];
    r.set_choices([("Stage box".to_string(), 8)].into(), cards);
    // Not in the state of users on the network and programs, only in what the
    // program adds for the page at this computer.
    let mut view = r
        .as_user("Kim", "10.0.0.2", false, |r| r.view(0))
        .unwrap()
        .unwrap();
    for key in ["channels", "cards"] {
        assert_eq!(view["timecode"].get(key), None, "{key}");
        assert_eq!(r.view(0).unwrap()["timecode"].get(key), None, "{key}");
    }
    r.add_timecode_choices(&mut view);
    assert_eq!(view["timecode"]["channels"], json!({ "Stage box": 8 }));
    assert_eq!(
        view["timecode"]["cards"],
        json!([{ "name": "lo", "address": "127.0.0.1" }])
    );
}

#[test]
fn a_user_on_the_network_cannot_choose_a_source() {
    let mut r = desk("[]", &["timecode 1 source artnet 127.0.0.1"]);
    for words in [
        "off",
        "mtc Desk MIDI",
        "ltc Stage box channel 2",
        "artnet 10.0.0.2 stream 1",
    ] {
        let line = format!("timecode 1 source {words}");
        let before = r.show();
        // Whatever the page offers, also after another command in one request
        // and kept for later.
        for lines in [
            vec![line.clone()],
            vec!["timecode 2 name x".into(), line.clone()],
            vec![format!("  timecode\t1  source {words}")],
        ] {
            let why = r
                .work_as("Kim", "10.0.0.2", Right::Change, None, &lines)
                .unwrap_err();
            assert!(why.contains("person at the computer"), "{why}");
        }
        let kept = r
            .as_user("Kim", "10.0.0.2", false, |r| r.action(&line))
            .unwrap();
        assert!(kept.is_err(), "{line}");
        assert_eq!(r.show(), before, "{line}");
    }
}
