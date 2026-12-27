//! An outside calendar from a file beside the show or from a link, by a clock
//! and a server that are made up here.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use jiff::Timestamp;
use lumora_desk::apps::Right;
use lumora_desk::calendar::{Light, Memory};
use lumora_desk::history::Packer;
use lumora_desk::outside_link::{Failed, Fetch, Limits};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Users};
use lumora_desk::web::{self, Call, OutsideAsk};
use serde_json::{json, Value};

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
    #[cfg_attr(not(unix), allow(unused_variables))]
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
    // Not followed yet, so that it cannot have been read.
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

/// Not a real one. `SECRET` must be found nowhere but in the file of the links.
const LINK: &str = "https://calendar.invalid/private/SECRET-made-up/basic.ics";
const SECRET: &str = "SECRET-made-up";

type Server = Arc<Mutex<Result<Vec<u8>, Failed>>>;

/// Gives a byte at a time, slowly.
struct Trickle;

impl std::io::Read for Trickle {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(Duration::from_millis(20));
        into[0] = b'x';
        Ok(1)
    }
}

fn limits() -> Limits {
    Limits {
        every: Duration::from_millis(20),
        again: Duration::from_millis(20),
        time: Duration::from_secs(5),
        bytes: 4096,
    }
}

fn made_up(server: &Server) -> Fetch {
    let server = server.clone();
    Arc::new(move |link, _| {
        assert_eq!(link, LINK);
        let now = server.lock().unwrap().clone();
        now.map(|bytes| Box::new(std::io::Cursor::new(bytes)) as Box<dyn std::io::Read>)
    })
}

/// A desk with a show file and users in `home`, that reads links from `server`.
fn linked(home: &Path, show: &str, server: &Server) -> Runner {
    let mut r = desk(&[]);
    r.set_users(Users::open(home).0);
    r.set_id(show);
    r.set_fetch(made_up(server), limits());
    r
}

/// Every file under `folder`, with what is in it.
fn files(folder: &Path) -> Vec<(PathBuf, String)> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => all.extend(files(&path)),
            false => {
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                all.push((path, text));
            }
        }
    }
    all
}

/// Wait for news with `word` in it, and keep all that was said.
fn news(r: &mut Runner, show: &Path, word: &str, said: &mut String) {
    let start = Instant::now();
    loop {
        let new = r.follow_outside(Some(show)).join("\n");
        *said += &new;
        if new.contains(word) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{word}: {said}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_link_is_read_and_the_last_copy_used_when_it_cannot_be() {
    let (home, folder) = (Folder::new("link-home"), Folder::new("link-show"));
    let server: Server = Arc::new(Mutex::new(Ok(ics(&[("20270301T180000Z", "Show")]).into())));
    let mut r = linked(&home.0, "show-a", &server);
    let mut said = String::new();
    said += &say(&mut r, &format!("outside link {LINK}"));
    said += &say(&mut r, "outside Show do master 40");
    news(&mut r, &folder.show(), "read 1 events", &mut said);

    server.lock().unwrap().clone_from(&Err(Failed::Status(500)));
    news(
        &mut r,
        &folder.show(),
        "answered 500. The last good copy",
        &mut said,
    );
    *server.lock().unwrap() = Ok(vec![b'x'; 5000]);
    news(
        &mut r,
        &folder.show(),
        "over 4096 bytes. The last good copy",
        &mut said,
    );
    *server.lock().unwrap() = Ok(format!("<html>{LINK}</html>").into());
    news(&mut r, &folder.show(), "not a calendar", &mut said);
    let told = say(&mut r, "outside");
    assert!(
        told.contains("from a link") && told.contains("less than a minute old"),
        "{told}"
    );
    said += &told;

    // Also after a restart, when the link cannot be read at all.
    *server.lock().unwrap() = Err(Failed::Unreachable);
    let show = r.show();
    let mut again = linked(&home.0, "show-a", &server);
    again.recover(&show, 0).unwrap();
    news(
        &mut again,
        &folder.show(),
        "cannot be read. The last good copy",
        &mut said,
    );
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    assert_eq!(look(&mut again, &mut m, "2027-03-01T18:00:00Z").len(), 1);
    assert_eq!(master(&again), 40.0);

    // A backup has the show and no link: without a copy, and with one.
    let other = Folder::new("link-backup");
    let mut backup = linked(&other.0, "show-a", &server);
    backup.recover(&show, 0).unwrap();
    news(&mut backup, &folder.show(), "MISSING", &mut said);
    assert!(say(&mut backup, "outside").contains("There is no copy"));
    for (path, text) in files(&home.0) {
        if path.extension().is_some_and(|e| e == "ics") {
            std::fs::write(other.0.join(path.file_name().unwrap()), text).unwrap();
        }
    }
    let mut backup = linked(&other.0, "show-a", &server);
    backup.recover(&show, 0).unwrap();
    news(&mut backup, &folder.show(), "MISSING", &mut said);
    let told = say(&mut backup, "outside");
    assert!(
        told.contains("MISSING") && told.contains("copy, less than a minute old"),
        "{told}"
    );
    assert!(!said.contains(SECRET), "{said}");

    // Saved under another name, it keeps its link.
    again.set_id("show-b");
    news(&mut again, &folder.show(), "cannot be read", &mut said);
    let links = std::fs::read_to_string(home.0.join("links.json")).unwrap();
    assert!(
        links.contains("show-a") && links.contains("show-b"),
        "{links}"
    );
    say(&mut again, "outside link off");
    say(&mut r, "outside link off");
    let left = files(&home.0);
    assert!(
        left.iter()
            .all(|(_, text)| !text.contains(SECRET) && !text.contains("VEVENT")),
        "{left:?}"
    );
}

#[test]
fn a_slow_link_is_given_up() {
    let (home, folder) = (Folder::new("slow-home"), Folder::new("slow-show"));
    let server: Server = Arc::new(Mutex::new(Ok(Vec::new())));
    let mut r = linked(&home.0, "show-a", &server);
    let time = Duration::from_millis(100);
    r.set_fetch(
        Arc::new(|_, _| Ok(Box::new(Trickle))),
        Limits { time, ..limits() },
    );
    say(&mut r, &format!("outside link {LINK}"));
    let mut said = String::new();
    news(&mut r, &folder.show(), "the link took over", &mut said);
    assert!(!said.contains(SECRET), "{said}");
}

#[test]
fn the_link_is_only_in_the_file_that_only_the_owner_can_read() {
    let (home, folder) = (Folder::new("secret-home"), Folder::new("secret-show"));
    let with = format!("URL:{LINK}\r\nEND:VEVENT");
    let text = ics(&[("20270301T180000Z", "Show")]).replace("END:VEVENT", &with);
    let server: Server = Arc::new(Mutex::new(Ok(text.into())));
    let show_file = folder.show();
    let mut r = linked(&home.0, &show_file.display().to_string(), &server);
    let mut said = String::new();
    say(&mut r, "record");
    say(&mut r, "master 90");

    // Refused lines, each of which holds the link.
    let order = format!("outside link {LINK}");
    for line in [
        format!("outside link {LINK} more"),
        format!("outside link http{}", &LINK[5..]),
        format!("outside Link {LINK}/a b"),
        format!("outside lnk {LINK} do master 1"),
        format!("add 1 {order}"),
        format!("key F1 {order}"),
        format!("calendar add A at 18:00 daily do {order}"),
        format!("song 1 do {order}"),
        LINK.to_string(),
    ] {
        said += &r.command(&line, 0).unwrap_err();
    }
    // Only the person at the computer, in its terminal.
    for from in ["page", "app Ann", "plugin x"] {
        r.set_from(from);
        said += &r.command(&order, 0).unwrap_err();
    }
    r.set_from("");
    let by_user = r.as_user("Ann", "192.0.2.1", true, |r| r.command(&order, 0));
    said += &by_user.unwrap().unwrap_err();
    let lines = vec![order.clone()];
    said += &r
        .work_as("Ann", "192.0.2.1", Right::Change, None, &lines)
        .unwrap_err();
    said += &r
        .work_as("Ann", "192.0.2.1", Right::Look, None, &lines)
        .unwrap_err();
    let mut place = None;
    said += &r
        .work_for("App", &mut place, 1, &lines, |_| Ok(()))
        .to_string();
    said += &r
        .work_for("App", &mut place, 1, &lines, |_| Err("no".into()))
        .to_string();
    said += &format!("{:?}", r.action(&order));
    assert!(!files(&home.0).iter().any(|(_, t)| t.contains(SECRET)));

    said += &say(&mut r, &order);
    news(&mut r, &show_file, "read 1", &mut said);
    said += &say(&mut r, "macro 1 Kept");
    said += &say(&mut r, "outside");
    std::fs::write(&show_file, r.show()).unwrap();
    said += &r.show();
    said += &r.view(0).unwrap().to_string();
    said += &r.changes().to_string();
    said += &r.mvr_scene().unwrap();
    said += &say(&mut r, "undo");
    said += &say(&mut r, "redo");
    assert!(!said.contains(SECRET), "{said}");
    assert!(!files(&folder.0).iter().any(|(_, t)| t.contains(SECRET)));

    // The link, and a copy that holds it. Its thread is let end first, so that
    // it does not write the copy while the files are read.
    drop(r);
    std::thread::sleep(Duration::from_millis(200));
    let kept: Vec<PathBuf> = files(&home.0)
        .into_iter()
        .filter_map(|(path, t)| t.contains(SECRET).then_some(path))
        .collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
    #[cfg(unix)]
    for path in kept {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{}", path.display());
    }
}

/// The files of the copies in `home`.
fn copies(home: &Path) -> Vec<PathBuf> {
    let all = files(home).into_iter().map(|(path, _)| path);
    all.filter(|p| p.extension().is_some_and(|e| e == "ics"))
        .collect()
}

#[test]
fn saved_under_a_used_name_nothing_of_the_old_show_is_left() {
    let (home, folder) = (Folder::new("reuse-home"), Folder::new("reuse-show"));
    let server: Server = Arc::new(Mutex::new(Ok(ics(&[("20270301T180000Z", "Show")]).into())));
    let mut said = String::new();
    let mut old = linked(&home.0, "used", &server);
    say(&mut old, &format!("outside link {LINK}"));
    news(&mut old, &folder.show(), "read 1", &mut said);
    drop(old);

    // A show without a link takes the name.
    let mut r = linked(&home.0, "plain", &server);
    r.set_id("used");
    let links = std::fs::read_to_string(home.0.join("links.json")).unwrap();
    assert!(!links.contains("used"), "{links}");
    assert!(copies(&home.0).is_empty());

    // One with a link and a copy from two days ago takes it.
    say(&mut r, &format!("outside link {LINK}"));
    news(&mut r, &folder.show(), "read 1", &mut said);
    let show = r.show();
    drop(r);
    // Let its thread end, so that it does not write the copy again.
    std::thread::sleep(Duration::from_millis(200));
    let then = std::time::SystemTime::now() - Duration::from_secs(49 * 3600);
    let copy = copies(&home.0).remove(0);
    let file = std::fs::File::options().write(true).open(&copy).unwrap();
    file.set_modified(then).unwrap();
    *server.lock().unwrap() = Err(Failed::Unreachable);
    let mut r = linked(&home.0, "used", &server);
    r.recover(&show, 0).unwrap();
    r.set_id("new name");
    news(&mut r, &folder.show(), "2 days old", &mut said);
}

#[test]
fn a_song_cannot_set_or_forget_the_link() {
    let home = Folder::new("song-home");
    let server: Server = Arc::new(Mutex::new(Err(Failed::Unreachable)));
    let mut r = linked(&home.0, "show-a", &server);
    say(&mut r, &format!("outside link {LINK}"));
    say(&mut r, "song add One");
    let set = format!("song 1 do outside link {LINK}");
    assert!(r.command(&set, 0).is_err());
    // Nor can it be kept in a song, but a show file can be changed by hand.
    assert!(r.command("song 1 do outside link off", 0).is_err());
    say(&mut r, "song 1 do master 90");
    let show = r.show().replace("master 90", "outside link off");
    assert!(show.contains("outside link off"), "{show}");
    r.recover(&show, 0).unwrap();
    let told = match r.command("song go 1", 0) {
        Ok(Reply::Text(text)) => text,
        Ok(other) => panic!("{other:?}"),
        Err(e) => e,
    };
    assert!(told.contains("only typed by itself"), "{told}");
    let links = std::fs::read_to_string(home.0.join("links.json")).unwrap();
    assert!(links.contains(SECRET), "{links}");
}

fn told(r: &Runner) -> Value {
    r.view(0).unwrap()["calendar"].clone()
}

/// Look until what comes has been found, which is done once a page asks.
fn come(r: &mut Runner, m: &mut Memory, time: &str) {
    let start = Instant::now();
    loop {
        let coming = told(r)["coming"].clone();
        let mut coming = coming.as_array().unwrap().iter();
        if coming.any(|next| next["from"] == "outside") {
            return;
        }
        look(r, m, time);
        assert!(start.elapsed() < Duration::from_secs(20), "{time}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn page(r: &mut Runner, show: &Path, asked: Value) -> Result<Value, String> {
    let asked: OutsideAsk = serde_json::from_value(asked).unwrap();
    r.page_outside(Some(show), &asked, 0)
}

#[test]
fn the_page_is_told_the_names_and_what_comes_next() {
    let folder = Folder::new("page");
    folder.write(&ics(&[
        ("20270301T180000Z", "Doors open"),
        ("20270301T200000Z", "<b>Lunch</b>"),
        ("20270301T210000Z", "Say \"hi\" now"),
        ("20270301T220000Z", "see https://a.example/private"),
    ]));
    let mut r = desk(&[
        "calendar add House at 19:00 daily do master 50",
        "outside Doors open catch up do master 40",
        "outside Gone do blackout on",
    ]);
    let found = page(&mut r, &folder.show(), json!({ "files": null })).unwrap();
    assert_eq!(found["files"], json!(["events.ics"]));
    say(&mut r, "outside file events.ics");
    read(&mut r, &folder.show(), "read 4 events");
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    come(&mut r, &mut m, "2027-03-01T17:00:00Z");

    let outside = told(&r)["outside"].clone();
    assert_eq!(outside["file"], "events.ics");
    assert_eq!(outside["link"], false);
    assert!(outside["read"].is_string() && outside["age"].is_string());
    assert_eq!(outside["problem"], Value::Null);
    let names = outside["names"].as_array().unwrap();
    let name = |n: &str| names.iter().find(|v| v["name"] == n).unwrap();
    assert_eq!(name("Doors open")["word"], "\"Doors open\"");
    assert_eq!(name("Doors open")["catch_up"], true);
    assert_eq!(name("Doors open")["command"][1], "master 40");
    assert_eq!(name("Doors open")["next"], "Mon 2027-03-01 18:00:00");
    assert_eq!(name("<b>Lunch</b>")["command"], Value::Null);
    assert_eq!(name("Gone")["next"], Value::Null);
    // No command can name it.
    assert_eq!(name("Say \"hi\" now")["word"], Value::Null);
    assert!(!outside.to_string().contains("a.example"), "{outside}");

    let coming = told(&r)["coming"].clone();
    let coming: Vec<_> = coming.as_array().unwrap().iter().take(3).collect();
    let of = |i: usize| {
        let c = coming[i];
        [&c["from"], &c["name"], &c["command"]].map(Value::clone)
    };
    assert_eq!(
        of(0),
        [
            json!("outside"),
            json!("Doors open"),
            json!("Master: master 40")
        ]
    );
    assert_eq!(
        of(1),
        [
            json!("Lumora"),
            json!("1 House"),
            json!("Master: master 50")
        ]
    );
    assert_eq!(
        of(2),
        [json!("outside"), json!("<b>Lunch</b>"), Value::Null]
    );

    say(&mut r, "calendar off");
    assert_eq!(told(&r)["coming"], json!([]));
    say(&mut r, "outside file off");
    assert_eq!(told(&r)["outside"]["file"], Value::Null);
}

#[test]
fn the_page_sets_a_link_and_is_never_told_it() {
    let (home, folder) = (Folder::new("page-home"), Folder::new("page-show"));
    let server: Server = Arc::new(Mutex::new(Ok(ics(&[("20270301T180000Z", "Show")]).into())));
    let mut r = linked(&home.0, "show-a", &server);
    let show = folder.show();
    let ask = json!({ "link": LINK });

    // Not for a user from the network, and the command stays refused.
    let by_user = r.as_user("Ann", "192.0.2.1", true, |r| page(r, &show, ask.clone()));
    let mut said = by_user.unwrap().unwrap_err();
    r.set_from("page");
    said += &r.command(&format!("outside link {LINK}"), 0).unwrap_err();
    let bad = json!({ "link": format!("http{}", &LINK[5..]) });
    said += &page(&mut r, &show, bad).unwrap_err();
    assert_eq!(told(&r)["outside"]["link"], false);

    said += &page(&mut r, &show, ask).unwrap().to_string();
    news(&mut r, &show, "read 1", &mut said);
    let mut m = Memory::starting(at("2027-03-01T17:00:00Z"));
    come(&mut r, &mut m, "2027-03-01T17:00:00Z");
    let outside = told(&r)["outside"].clone();
    assert_eq!(outside["link"], true);
    assert_eq!(outside["names"][0]["name"], "Show");
    assert!(outside["read"].is_string());

    *server.lock().unwrap() = Err(Failed::Status(500));
    news(&mut r, &show, "answered 500", &mut said);
    let outside = told(&r)["outside"].clone();
    let problem = outside["problem"].as_str().unwrap();
    assert!(
        problem.contains("answered 500. The last good copy"),
        "{problem}"
    );
    said += &r.view(0).unwrap().to_string();
    said += &r.changes().to_string();
    said += &r.show();
    said += &Packer::default().pack(r.history());

    said += &page(&mut r, &show, json!({ "link": null }))
        .unwrap()
        .to_string();
    assert_eq!(told(&r)["outside"]["link"], false);
    assert!(!said.contains(SECRET), "{said}");
    assert!(!files(&home.0).iter().any(|(_, t)| t.contains(SECRET)));
}

/// The status and body of the answer to a `POST /outside`.
fn post(port: u16, key: &str, origin: bool, body: &str) -> (String, String) {
    let host = format!("127.0.0.1:{port}");
    let origin = match origin {
        true => format!("Origin: http://{host}\r\n"),
        false => String::new(),
    };
    let request = format!(
        "POST /outside HTTP/1.1\r\nHost: {host}\r\n{origin}Authorization: Bearer {key}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(&host).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (head.lines().next().unwrap().to_string(), body.to_string())
}

#[test]
fn only_the_page_at_the_computer_can_ask_for_a_link() {
    let home = Folder::new("web-home");
    let (users, _) = Users::open(&home.0);
    let add = order("add Ann change").unwrap().unwrap();
    let key = users.order(add).unwrap().1.unwrap();
    let listen = || TcpListener::bind("127.0.0.1:0").unwrap();
    let (local, network) = (listen(), listen());
    let [here, there] = [&local, &network].map(|l| l.local_addr().unwrap().port());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let calls = asked.clone();
    web::serve_all(local, Some((network, users)), move |call| {
        calls.lock().unwrap().push(call);
        Ok(json!({ "reply": "done" }))
    })
    .unwrap();
    let body = json!({ "link": LINK }).to_string();

    let (_, answer) = post(there, &key, true, &body);
    assert!(answer.contains("only the user at the computer"), "{answer}");
    assert!(!answer.contains(SECRET), "{answer}");
    let (status, _) = post(here, "", false, &body);
    assert!(status.contains("403"), "{status}");
    let (status, answer) = post(here, "", true, &format!("{{\"lnk\":\"{LINK}\"}}"));
    assert!(
        status.contains("400") && !answer.contains(SECRET),
        "{answer}"
    );
    assert!(asked.lock().unwrap().is_empty());

    let (status, _) = post(here, "", true, &body);
    assert!(status.contains("200"), "{status}");
    let asked = asked.lock().unwrap();
    let link = OutsideAsk::Link(Some(LINK.into()));
    assert_eq!(*asked, [Call::Outside(link)]);
    assert!(!format!("{asked:?}").contains(SECRET), "{asked:?}");
}
