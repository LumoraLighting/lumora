//! The calendar runs, by a clock that is made up here. Nothing is sent, but by
//! the last test to itself.

mod common;

use common::{Desk, Stage};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use lumora_desk::calendar::Memory;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::sun::{sun_day, Date, Event, Place};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn desk(lines: &[&str]) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in lines {
        say(&mut r, line);
    }
    r
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap()
}

/// Look at the calendar at `time`, and give what was said.
fn look_in(r: &mut Runner, m: &mut Memory, time: &str, zone: &TimeZone) -> Vec<String> {
    let ran = r.run_calendar(m, true, at(time), zone, |_| {});
    ran.into_iter().map(|ran| ran.text).collect()
}

fn look(r: &mut Runner, m: &mut Memory, time: &str) -> Vec<String> {
    look_in(r, m, time, &TimeZone::UTC)
}

fn master(r: &Runner) -> f64 {
    r.view(0).unwrap()["master"].as_f64().unwrap()
}

#[test]
fn an_entry_runs_once_each_time() {
    let mut r = desk(&["calendar add Dim at 18:00 once 2027-03-01 do master 40"]);
    let mut m = Memory::starting(at("2027-03-01T17:59:00Z"));
    assert!(look(&mut r, &mut m, "2027-03-01T17:59:59Z").is_empty());
    assert_eq!(master(&r), 100.0);
    let ran = look(&mut r, &mut m, "2027-03-01T18:00:00Z");
    assert_eq!(ran, ["calendar entry 1 Dim: master at 40%"]);
    assert_eq!(master(&r), 40.0);
    for time in [
        "2027-03-01T18:00:00Z",
        "2027-03-01T18:00:01Z",
        "2027-03-02T18:00:00Z",
    ] {
        assert!(look(&mut r, &mut m, time).is_empty(), "{time}");
    }
}

#[test]
fn a_repeat_runs_each_day_and_a_restart_does_not_run_it_again() {
    let mut r = desk(&["calendar add Dim at 18:00 daily catch up do master 40"]);
    let mut m = Memory::starting(at("2027-03-01T12:00:00Z"));
    for day in ["01", "02", "03"] {
        say(&mut r, "master 100");
        let time = format!("2027-03-{day}T18:00:00Z");
        assert_eq!(look(&mut r, &mut m, &time).len(), 1, "{day}");
    }
    let kept = serde_json::to_string(&m).unwrap();
    let mut again: Memory = serde_json::from_str(&kept).unwrap();
    assert!(look(&mut r, &mut again, "2027-03-03T18:00:05Z").is_empty());
}

#[test]
fn sunset_is_that_of_the_place() {
    let place = Place {
        latitude: 55.68,
        longitude: 12.57,
    };
    let date = Date {
        year: 2027,
        month: 3,
        day: 1,
    };
    let Event::At(sunset) = sun_day(date, place).unwrap().sunset else {
        panic!("no sunset");
    };
    let due = sunset - 30 * 60;
    let time = |s: i64| Timestamp::from_second(s).unwrap().to_string();
    let mut r = desk(&["calendar add Dusk at sunset -30m daily do master 40"]);
    let mut m = Memory::starting(at("2027-03-01T12:00:00Z"));
    let ran = look(&mut r, &mut m, "2027-03-01T12:00:01Z");
    assert!(ran[0].contains("no place is set"), "{ran:?}");
    assert!(look(&mut r, &mut m, "2027-03-01T12:00:02Z").is_empty());
    say(&mut r, "calendar place 55.68 12.57");
    assert!(look(&mut r, &mut m, &time(due - 1)).is_empty());
    assert_eq!(look(&mut r, &mut m, &time(due)).len(), 1);
    assert!(look(&mut r, &mut m, &time(due + 1)).is_empty());
    assert_eq!(
        look(&mut r, &mut m, &time(due + 24 * 3600 + 200)).len(),
        0,
        "skipped"
    );
}

#[test]
fn missed_times_are_skipped_or_the_latest_for_a_thing_is_caught_up() {
    let mut r = desk(&[
        "calendar add Skipped at 09:00 daily do blackout on",
        "calendar add Early at 10:00 daily catch up do master 20",
        "calendar add Late at 11:00 daily catch up do master 30",
    ]);
    let mut m = Memory::starting(at("2027-03-01T08:00:00Z"));
    // Asleep for three days.
    let ran = look(&mut r, &mut m, "2027-03-04T12:00:00Z");
    assert_eq!(ran, ["calendar entry 3 Late: master at 30%"]);
    assert_eq!(r.view(0).unwrap()["blackout"], false);

    // A later time for the same thing that is skipped leaves nothing to catch up.
    let mut r = desk(&[
        "calendar add On at 10:00 daily catch up do master 20",
        "calendar add Off at 11:00 daily do master 100",
    ]);
    let mut m = Memory::starting(at("2027-03-01T08:00:00Z"));
    assert!(look(&mut r, &mut m, "2027-03-01T12:00:00Z").is_empty());
}

#[test]
fn a_clock_set_back_runs_nothing_again() {
    let mut r = desk(&["calendar add Dim at 18:00 daily catch up do master 40"]);
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    assert_eq!(look(&mut r, &mut m, "2027-03-01T18:00:00Z").len(), 1);
    for time in [
        "2027-03-01T17:00:00Z",
        "2027-03-01T18:00:00Z",
        "2027-03-01T19:00:00Z",
    ] {
        assert!(look(&mut r, &mut m, time).is_empty(), "{time}");
    }
    // From a clock that was years ahead, it goes on.
    assert_eq!(look(&mut r, &mut m, "2035-01-01T18:00:00Z").len(), 1);
    assert!(look(&mut r, &mut m, "2027-03-02T12:00:00Z").is_empty());
    assert_eq!(look(&mut r, &mut m, "2027-03-02T18:00:00Z").len(), 1);
}

#[test]
fn summer_time_runs_at_the_jump_and_once_when_doubled() {
    let zone = zone("Europe/Copenhagen");
    let mut r = desk(&["calendar add Night at 02:30 daily do master 40"]);
    let mut m = Memory::starting(at("2027-03-28T00:00:00Z"));
    assert_eq!(
        look_in(&mut r, &mut m, "2027-03-28T01:00:00Z", &zone).len(),
        1
    );
    let mut m = Memory::starting(at("2027-10-31T00:00:00Z"));
    assert_eq!(
        look_in(&mut r, &mut m, "2027-10-31T00:30:00Z", &zone).len(),
        1
    );
    assert!(look_in(&mut r, &mut m, "2027-10-31T01:30:00Z", &zone).is_empty());
}

#[test]
fn what_is_switched_off_does_not_run_and_is_not_caught_up() {
    let mut r = desk(&[
        "calendar add Dim at 18:00 daily catch up do master 40",
        "calendar off",
    ]);
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    assert!(look(&mut r, &mut m, "2027-03-01T18:00:00Z").is_empty());
    say(&mut r, "calendar on");
    assert!(look(&mut r, &mut m, "2027-03-01T18:00:01Z").is_empty());
    say(&mut r, "calendar 1 off");
    assert!(look(&mut r, &mut m, "2027-03-02T18:00:00Z").is_empty());
    say(&mut r, "calendar 1 on");
    assert_eq!(look(&mut r, &mut m, "2027-03-03T18:00:00Z").len(), 1);
}

#[test]
fn a_backup_runs_nothing_and_takes_nothing_as_done() {
    let mut r = desk(&["calendar add Dim at 18:00 daily catch up do master 40"]);
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    let before = m.clone();
    let time = at("2027-03-01T18:00:00Z");
    let ran = r.run_calendar(&mut m, false, time, &TimeZone::UTC, |_| panic!("saved"));
    assert!(ran.is_empty());
    assert_eq!((master(&r), &m), (100.0, &before));
    // Once it has the light.
    assert_eq!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").len(), 1);
}

#[test]
fn an_entry_that_fails_says_why_and_the_others_run() {
    let mut r = desk(&[
        "record",
        "master 50",
        "macro Gone",
        "calendar add Broken at 18:00 daily do run Gone",
        "calendar add Dim at 18:00 daily do master 40",
        "delete macro Gone",
    ]);
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    let time = at("2027-03-01T18:00:00Z");
    let ran = r.run_calendar(&mut m, true, time, &TimeZone::UTC, |_| {});
    assert_eq!(
        ran.iter().map(|r| r.failed).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(r.view(0).unwrap()["wrong"][1], ran[0].text.as_str());
    assert_eq!(master(&r), 40.0);
}

#[test]
fn an_entry_leaves_the_selection_and_the_recording_alone() {
    let mut r = desk(&[
        "calendar add Dim at 18:00 daily do master 40",
        "f 1",
        "record",
    ]);
    let selected = r.view(0).unwrap()["selection"].clone();
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    look(&mut r, &mut m, "2027-03-01T18:00:00Z");
    assert_eq!(r.view(0).unwrap()["selection"], selected);
    assert!(r.command("macro Empty", 0).is_err(), "nothing was recorded");
}

/// A show with a macro whose steps were written by hand into the file.
fn with_macro(steps: &[&str]) -> Runner {
    let r = desk(&[
        "record",
        "master 90",
        "macro Hand",
        "calendar add Hand at 18:00 daily do run Hand",
    ]);
    let mut show: serde_json::Value = serde_json::from_str(&r.show()).unwrap();
    let steps: Vec<_> = steps
        .iter()
        .map(|s| serde_json::json!([{ "text": s }]))
        .collect();
    let text = show.to_string();
    let old = serde_json::json!([[{ "text": "master 90" }]]).to_string();
    assert!(text.contains(&old), "{text}");
    show = serde_json::from_str(&text.replace(&old, &serde_json::Value::from(steps).to_string()))
        .unwrap();
    Runner::load(PATCH, FIXTURES, PROFILE, &show.to_string(), 0).unwrap()
}

#[test]
fn each_step_of_a_macro_is_checked_also_after_a_wait() {
    for steps in [
        &["output 1 sacn"][..],
        &["wait 1", "output 1 sacn"],
        &["wait 1", "calendar off"],
        &["wait 1", "delete calendar 1"],
    ] {
        let mut r = with_macro(steps);
        let before = r.snapshot().clone();
        let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
        let time = at("2027-03-01T18:00:00Z");
        let ran = r.run_calendar(&mut m, true, time, &TimeZone::UTC, |_| {});
        let later = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let wrong = r.go_on(later, 0);
        let all = format!("{ran:?}{wrong:?}");
        assert!(all.contains("calendar"), "{steps:?}: {all}");
        assert!(
            ran.iter().any(|r| r.failed) || !wrong.is_empty(),
            "{steps:?}"
        );
        let after = r.snapshot();
        assert_eq!(after.outputs, before.outputs, "{steps:?}");
        assert_eq!(after.calendar, before.calendar, "{steps:?}");
    }
}

#[test]
fn a_timed_undo_changes_neither_the_calendar_nor_the_outputs() {
    for change in ["calendar 1 name Other", "output 1 sacn"] {
        let mut r = desk(&["calendar add Back at 18:00 daily do undo"]);
        say(&mut r, change);
        let before = r.snapshot().clone();
        let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
        let time = at("2027-03-01T18:00:00Z");
        let ran = r.run_calendar(&mut m, true, time, &TimeZone::UTC, |_| {});
        assert!(ran[0].failed, "{change}: {ran:?}");
        assert_eq!(r.snapshot(), before, "{change}");
    }
}

/// The program itself, with its own clock.
#[test]
fn only_the_program_that_has_the_light_runs_it_and_once_over_a_restart() {
    let stage = Stage::new("calendar_run");
    // A time an hour ago, which is caught up.
    let due = Timestamp::now() - jiff::SignedDuration::from_hours(1);
    let due = TimeZone::system().to_datetime(due);
    let entry = format!(
        "calendar add Dim at {:02}:{:02} once {} catch up do master 40\nsave\nq\n",
        due.hour(),
        due.minute(),
        due.date()
    );
    let mut desk = Desk::open(stage.play("show.json", &[]));
    desk.say(&entry);
    let said = desk.until("saved") + &rest(&mut desk);
    assert!(
        !said.contains("calendar entry 1 Dim: master"),
        "a dry run: {said}"
    );

    let mut desk = Desk::open(stage.send("show.json"));
    desk.until("calendar entry 1 Dim: master at 40%");
    desk.say("q\n");
    rest(&mut desk);

    let mut desk = Desk::open(stage.send("show.json"));
    desk.until("SENDING");
    std::thread::sleep(std::time::Duration::from_secs(2));
    desk.say("q\n");
    let said = rest(&mut desk);
    assert!(!said.contains("calendar entry 1 Dim: master"), "{said}");
}

/// What it says until it ends.
fn rest(desk: &mut Desk) -> String {
    let lines = desk.lines.by_ref().map_while(Result::ok);
    lines.map(|line| line + "\n").collect()
}
