//! An outside calendar from a file beside the show, by a clock that is made up
//! here.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use jiff::Timestamp;
use lumora_desk::calendar::{Light, Memory};
use lumora_desk::runner::{Reply, Runner};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

/// A folder for a show, which is removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let name = format!("lumora-outside-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    fn show(&self) -> PathBuf {
        self.0.join("show.json")
    }

    fn write(&self, text: &str) {
        std::fs::write(self.0.join("events.ics"), text).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ics(events: &[(&str, &str)]) -> String {
    let mut text = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n");
    for (i, (time, name)) in events.iter().enumerate() {
        text += &format!(
            "BEGIN:VEVENT\r\nUID:{i}\r\nDTSTART:{time}\r\nSUMMARY:{name}\r\nEND:VEVENT\r\n"
        );
    }
    text + "END:VCALENDAR\r\n"
}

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

/// Wait until the reader has something to say that has `word` in it.
fn read(r: &mut Runner, show: &Path, word: &str) {
    let start = Instant::now();
    loop {
        let said = r.follow_outside(Some(show));
        if said.iter().any(|s| s.contains(word)) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{word}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn at(time: &str) -> Timestamp {
    time.parse().unwrap()
}

fn look(r: &mut Runner, m: &mut Memory, time: &str) -> Vec<String> {
    let ran = r.run_calendar(m, Light::Has, at(time), &TimeZone::UTC, |_| {});
    ran.into_iter().map(|ran| ran.text).collect()
}

fn master(r: &Runner) -> f64 {
    r.view(0).unwrap()["master"].as_f64().unwrap()
}

#[test]
fn a_mapped_name_runs_once_and_an_unmapped_one_does_nothing() {
    let folder = Folder::new("mapped");
    folder.write(&ics(&[
        ("20270301T180000Z", "Doors  open"),
        ("20270301T190000Z", "Lunch"),
    ]));
    let mut r = desk(&["outside file events.ics", "outside Doors open do master 40"]);
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    // Not read yet: nothing is taken as done.
    assert!(look(&mut r, &mut m, "2027-03-01T17:30:00Z").is_empty());
    read(&mut r, &folder.show(), "read 2 events");
    assert!(say(&mut r, "outside").contains("Names in it: Doors open, Lunch"));
    let ran = look(&mut r, &mut m, "2027-03-01T18:00:00Z");
    assert_eq!(ran, ["outside calendar Doors open: master at 40%"]);
    assert_eq!(master(&r), 40.0);
    assert!(look(&mut r, &mut m, "2027-03-01T18:00:01Z").is_empty());
    assert!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").is_empty());
    // Also not again after a restart.
    let kept = serde_json::to_string(&m).unwrap();
    let mut m: Memory = serde_json::from_str(&kept).unwrap();
    assert!(look(&mut r, &mut m, "2027-03-01T18:00:00Z").is_empty());
}

#[test]
fn a_missed_event_is_skipped_or_caught_up_and_waits_for_the_light() {
    let folder = Folder::new("missed");
    folder.write(&ics(&[
        ("20270301T180000Z", "Skipped"),
        ("20270301T180000Z", "Caught"),
    ]));
    let mut r = desk(&[
        "outside file events.ics",
        "outside Skipped skip do master 10",
        "outside Caught catch up do blackout on",
    ]);
    read(&mut r, &folder.show(), "read 2");
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    let time = at("2027-03-01T18:30:00Z");
    let none = r.run_calendar(&mut m, Light::Not, time, &TimeZone::UTC, |_| {});
    assert!(none.is_empty());
    let ran = look(&mut r, &mut m, "2027-03-01T18:30:00Z");
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(ran[0].starts_with("outside calendar Caught:"), "{ran:?}");
}

#[test]
fn a_changed_file_is_read_and_a_broken_one_keeps_the_last_good_copy() {
    let folder = Folder::new("changed");
    folder.write(&ics(&[("20270301T180000Z", "Show")]));
    let mut r = desk(&["outside file events.ics", "outside Show do master 40"]);
    read(&mut r, &folder.show(), "read 1");
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));

    // Moved an hour.
    folder.write(&ics(&[("20270301T190000Z", "Show")]));
    read(&mut r, &folder.show(), "read 1");
    assert!(look(&mut r, &mut m, "2027-03-01T18:00:00Z").is_empty());

    // Half written.
    folder.write("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n");
    read(&mut r, &folder.show(), "The last good copy is used");
    assert_eq!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").len(), 1);
    assert_eq!(master(&r), 40.0);
    assert!(say(&mut r, "outside").contains("The last good copy"));
}

#[test]
fn a_name_that_looks_like_a_command_is_not_run() {
    let folder = Folder::new("command");
    folder.write(&ics(&[
        ("20270301T180000Z", "master 10"),
        ("20270301T190000Z", "blackout on"),
    ]));
    let mut r = desk(&["outside file events.ics"]);
    say(&mut r, "outside \"blackout on\" do master 70");
    read(&mut r, &folder.show(), "read 2");
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    assert!(look(&mut r, &mut m, "2027-03-01T18:00:00Z").is_empty());
    assert_eq!(master(&r), 100.0);
    let ran = look(&mut r, &mut m, "2027-03-01T19:00:00Z");
    assert_eq!(ran, ["outside calendar blackout on: master at 70%"]);
    assert_eq!(master(&r), 70.0);
}

#[test]
fn only_a_plain_file_beside_the_show_is_read() {
    let folder = Folder::new("plain");
    let mut r = desk(&[]);
    for name in [
        "../events.ics",
        "/tmp/events.ics",
        ".events.ics",
        "show.json",
    ] {
        let line = format!("outside file {name}");
        assert!(r.command(&line, 0).is_err(), "{name}");
    }
    for command in ["outside file other.ics", "calendar off", "song next"] {
        let line = format!("outside Show do {command}");
        assert!(r.command(&line, 0).is_err(), "{command}");
    }
    // Not by a user on the network, who may change what a name does.
    let by_user = r.as_user("Ann", "192.0.2.1", true, |r| {
        say(r, "outside Show do master 40");
        r.command("outside file events.ics", 0)
    });
    assert!(by_user.unwrap().unwrap_err().contains("cannot choose"));
    #[cfg(unix)]
    {
        let other = Folder::new("elsewhere");
        other.write(&ics(&[("20270301T180000Z", "Show")]));
        let link = folder.0.join("events.ics");
        std::os::unix::fs::symlink(other.0.join("events.ics"), link).unwrap();
        say(&mut r, "outside file events.ics");
        read(&mut r, &folder.show(), "is a link");
    }
}

#[test]
fn the_show_keeps_the_names_and_not_the_events() {
    let mut r = desk(&[]);
    assert!(!r.show().contains("outside"));
    say(&mut r, "outside file events.ics");
    say(&mut r, "outside Show catch up do master 40");
    let text = r.show();
    assert!(text.contains("\"outside\":{\"file\":\"events.ics\",\"names\":{\"Show\""));
    say(&mut r, "outside Show off");
    say(&mut r, "outside file off");
    assert!(!r.show().contains("outside\":{\"file"));
}

#[test]
fn a_takeover_does_not_run_again_what_the_other_computer_ran() {
    let folder = Folder::new("takeover");
    folder.write(&ics(&[("20270301T180000Z", "Show")]));
    let mut r = desk(&[
        "outside file events.ics",
        "outside Show catch up do master 40",
    ]);
    read(&mut r, &folder.show(), "read 1");
    let mut m = Memory::default();
    let time = at("2027-03-01T17:00:00Z");
    r.run_calendar(&mut m, Light::Elsewhere, time, &TimeZone::UTC, |_| {});
    assert!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").is_empty());
    assert_eq!(master(&r), 100.0);
}

#[test]
fn after_a_restart_the_newest_of_both_calendars_is_caught_up() {
    let folder = Folder::new("restart");
    folder.write(&ics(&[("20270301T180000Z", "Show")]));
    let lines = [
        "outside file events.ics",
        "outside Show catch up do master 40",
        "calendar add Late at 18:30 daily catch up do master 80",
    ];
    let before = Memory::starting(at("2027-03-01T17:00:00Z"));

    let mut r = desk(&lines);
    let mut m = before.clone();
    r.follow_outside(Some(&folder.show()));
    assert!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").is_empty());
    read(&mut r, &folder.show(), "read 1");
    let ran = look(&mut r, &mut m, "2027-03-01T19:00:01Z");
    assert_eq!(ran, ["calendar entry 1 Late: master at 80%"]);
    assert!(look(&mut r, &mut m, "2027-03-01T19:00:02Z").is_empty());

    // A file that cannot be read is not waited for.
    folder.write("broken");
    let mut r = desk(&lines);
    let mut m = before.clone();
    read(&mut r, &folder.show(), "error");
    assert_eq!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").len(), 1);

    // Nor one that is never read, for long.
    let mut r = desk(&lines);
    let mut m = before;
    assert!(look(&mut r, &mut m, "2027-03-01T19:00:00Z").is_empty());
    assert_eq!(look(&mut r, &mut m, "2027-03-01T19:00:05Z").len(), 1);
}
