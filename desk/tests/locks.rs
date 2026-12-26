//! What a user changes is theirs for a while. Nothing is sent, and the time is
//! made up.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lumora_desk::apps::Right;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Users};
use serde_json::Value;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

/// What the computer has made. Its own locks have run out after it.
const SETUP: &[&str] = &[
    "f 1 thru 4",
    "dimmer 10",
    "group 1 Front",
    "preset 1 Wide",
    "store 1",
    "dimmer 20",
    "store 2",
    "use 1",
    "store 3",
    "snapshot 1 Now save",
    "record",
    "dimmer 30",
    "macro 1 Small",
    "record",
    "dimmer 31",
    "preset 2 Other",
    "dimmer 32",
    "preset 1 Wide",
    "macro 2 Both",
    "dimmer 33",
    "preset 1 Wide",
    "clear",
    "song add One",
    "song 1 do run Both",
];

struct Desk {
    r: Runner,
    now: Arc<Mutex<Instant>>,
}

impl Desk {
    /// With the users `Kim` and `Lee`.
    fn new(name: &str) -> Desk {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("locks-{name}"));
        let _ = std::fs::remove_dir_all(&home);
        let users = Users::open(&home).0;
        for who in ["Kim", "Lee"] {
            let words = format!("add {who} change");
            users.order(order(&words).unwrap().unwrap()).unwrap();
        }
        let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
        r.set_users(users);
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock = now.clone();
        r.set_clock(move || *clock.lock().unwrap());
        let mut desk = Desk { r, now };
        for line in SETUP {
            desk.desk(line);
        }
        desk.after(120);
        desk
    }

    fn after(&mut self, seconds: u64) {
        *self.now.lock().unwrap() += Duration::from_secs(seconds);
    }

    /// The person at the computer.
    #[track_caller]
    fn desk(&mut self, line: &str) -> String {
        match self.r.command(line, 0) {
            Ok(Reply::Text(text)) => text,
            other => panic!("{line}: {other:?}"),
        }
    }

    fn try_work(&mut self, who: &str, lines: &[&str]) -> Result<String, String> {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        self.r
            .work_as(who, "127.0.0.1", Right::Change, None, &lines)
    }

    #[track_caller]
    fn work(&mut self, who: &str, lines: &[&str]) -> String {
        self.try_work(who, lines)
            .unwrap_or_else(|e| panic!("{who} {lines:?}: {e}"))
    }

    /// The request is refused, says who has it and changes nothing.
    #[track_caller]
    fn refused(&mut self, who: &str, lines: &[&str], holder: &str) {
        let before = self.all_but_programmers();
        let error = match who {
            "desk" => self.r.command(lines[0], 0).map(drop),
            _ => self.try_work(who, lines).map(drop),
        };
        let error = error.expect_err(&format!("{who} {lines:?}"));
        assert!(
            error.contains(&format!("{holder} has ")),
            "{who} {lines:?}: {error}"
        );
        assert_eq!(
            self.all_but_programmers(),
            before,
            "{who} {lines:?}: {error}"
        );
    }

    /// A user gets a programmer with their first request, also if it is
    /// refused.
    fn all_but_programmers(&self) -> Value {
        let mut show = self.show();
        show.as_object_mut().unwrap().remove("programmers");
        show
    }

    /// A request of several lines is refused as a whole.
    #[track_caller]
    fn refused_all(&mut self, who: &str, lines: &[&str]) {
        let before = self.all_but_programmers();
        let error = self.try_work(who, lines).expect_err(who);
        assert!(error.contains("Nothing was done"), "{error}");
        assert_eq!(self.all_but_programmers(), before, "{error}");
    }

    fn program(&mut self, lines: &[&str]) -> Value {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        self.r
            .work_for("Bot", &mut None, 1 << 62, &lines, |_| Ok(()))
    }

    fn show(&self) -> Value {
        serde_json::from_str(&self.r.show()).unwrap()
    }
}

/// Changes of each kind of thing, and others of the same thing.
const CHANGES: &[(&str, &str)] = &[
    ("name preset 1 Mine", "delete preset 1"),
    ("name group 1 Mine", "delete group 1"),
    ("name macro 1 Mine", "add 1 dimmer 4"),
    ("name snapshot 1 Mine", "snapshot 1 off"),
    ("effect 1 new step dimmer", "delete effect 1"),
    ("name cue 1 Mine", "delete cue 1"),
    ("name cue 1 Mine", "renumber cue 1 9"),
    ("name list 1 Mine", "priority 7"),
    // A list covers its cues.
    ("name list 1 Mine", "name cue 2 Theirs"),
];

#[test]
fn what_one_changes_the_others_cannot() {
    for (i, (change, other)) in CHANGES.iter().enumerate() {
        let mut desk = Desk::new(&format!("kinds-{i}"));
        desk.work("Kim", &["f 1", change]);
        desk.refused("Lee", &[other], "Kim");
        desk.refused("desk", &[other], "Kim");
        desk.work("Kim", &[other]);
    }
    let mut desk = Desk::new("desk-has");
    desk.desk("name preset 1 Mine");
    desk.refused("Kim", &["delete preset 1"], "the person at the computer");
}

#[test]
fn it_is_theirs_for_thirty_seconds_after_the_last_change() {
    let mut desk = Desk::new("thirty");
    desk.work("Kim", &["name preset 1 A"]);
    desk.after(20);
    desk.work("Kim", &["name preset 1 B"]);
    desk.after(29);
    desk.refused("Lee", &["name preset 1 C"], "Kim");
    desk.after(1);
    desk.work("Lee", &["name preset 1 C"]);
    desk.refused("Kim", &["name preset 1 D"], "Lee");
}

#[test]
fn lock_keeps_it_until_unlock() {
    let mut desk = Desk::new("lock");
    assert_eq!(
        desk.work("Kim", &["lock preset Wide"]),
        "preset 1 Wide is locked"
    );
    desk.after(45);
    desk.work("Kim", &["f 1"]);
    desk.after(45);
    desk.refused("Lee", &["delete preset 1"], "Kim");
    desk.refused("Lee", &["lock preset 1"], "Kim");
    desk.refused("Lee", &["unlock preset 1"], "Kim");
    desk.refused("desk", &["delete preset 1"], "Kim");
    desk.work("Kim", &["unlock preset 1"]);
    desk.work("Lee", &["name preset 1 Free"]);
    // The person at the computer can open what others have.
    desk.after(30);
    desk.work("Kim", &["lock cue 2 1", "lock list 1"]);
    desk.refused("Lee", &["name cue 1 X"], "Kim");
    desk.refused("desk", &["name cue 2 X"], "Kim");
    desk.desk("unlock cue 2");
    // The list is still theirs, and so is what is in it.
    desk.refused("Lee", &["name cue 2 X"], "Kim");
    desk.desk("unlock list 1");
    desk.work("Lee", &["name cue 2 X"]);
    // A list with a cue of another cannot be locked.
    desk.refused("Kim", &["lock list 1"], "Lee");
    assert_eq!(
        desk.work("Kim", &["unlock group 1"]),
        "nobody has group 1 Front"
    );
}

#[test]
fn a_user_who_is_away_for_a_minute_loses_their_locks() {
    let mut desk = Desk::new("away");
    desk.work("Kim", &["lock group 1"]);
    desk.after(59);
    desk.refused("Lee", &["name group 1 X"], "Kim");
    desk.after(1);
    desk.work("Lee", &["name group 1 X"]);
    // Coming back does not give it back.
    desk.after(30);
    desk.work("Kim", &["lock group 1"]);
    desk.after(60);
    desk.work("Kim", &["f 1"]);
    desk.work("Lee", &["name group 1 Y"]);
    // A page that asks for the state is here too.
    desk.after(30);
    desk.work("Kim", &["lock group 1"]);
    desk.desk("lock preset 1");
    for _ in 0..3 {
        desk.after(50);
        desk.r.as_user("Kim", "127.0.0.1", false, |_| ()).unwrap();
        desk.r.desk_seen();
    }
    desk.refused("Lee", &["name group 1 Z"], "Kim");
    desk.refused("Lee", &["name preset 1 Z"], "the person at the computer");
    desk.after(60);
    desk.work("Lee", &["name group 1 Z", "name preset 1 Z"]);
}

#[test]
fn undo_is_refused_too() {
    let mut desk = Desk::new("undo");
    desk.work("Kim", &["name preset 1 Kims"]);
    desk.refused("desk", &["undo all"], "Kim");
    // Their own they can take back.
    desk.work("Kim", &["undo"]);
    desk.work("Kim", &["redo"]);
    desk.after(30);
    desk.work("Lee", &["name group 1 Lees"]);
    desk.after(30);
    desk.work("Kim", &["lock group 1"]);
    desk.refused("Lee", &["undo"], "Kim");
    desk.work("Kim", &["unlock group 1"]);
    desk.work("Lee", &["undo"]);
    // And what is taken back is theirs who did that.
    desk.refused("Kim", &["name group 1 Again"], "Lee");
}

#[test]
fn a_program_is_refused_and_has_locks_as_users_do() {
    let mut desk = Desk::new("program");
    desk.work("Kim", &["name preset 1 Kims"]);
    let before = desk.show();
    // The first line alone would be done.
    let done = desk.program(&["name group 1 Bots", "delete preset 1"]);
    let error = done["error"].as_str().unwrap();
    assert!(error.contains("Kim has preset 1"), "{error}");
    assert_eq!(done["done"].as_array().unwrap().len(), 0);
    assert_eq!(desk.show(), before);
    let done = desk.program(&["name group 1 Bots"]);
    assert_eq!(done["error"], Value::Null);
    desk.refused("Kim", &["delete group 1"], "the program Bot");
    desk.refused("desk", &["delete group 1"], "the program Bot");
    // The person at the computer answers for it, and can take it back.
    desk.desk("undo");
    desk.after(30);
    // But not what the program has locked.
    let done = desk.program(&["name group 1 Again", "lock group 1"]);
    assert_eq!(done["error"], Value::Null, "{done}");
    desk.refused("desk", &["undo"], "the program Bot");
}

#[test]
fn a_request_that_is_refused_does_nothing_and_takes_nothing() {
    let mut desk = Desk::new("all");
    desk.work("Kim", &["lock preset 1"]);
    desk.refused("Lee", &["name group 1 Lees", "name preset 1 Lees"], "Kim");
    // Nothing was taken by what was tried: the group is free.
    desk.work("Kim", &["name group 1 Free"]);
}

/// Words that cannot be tried after others must not leave a request half done.
#[test]
fn what_cannot_be_tried_is_refused_before_the_first_line() {
    let mut desk = Desk::new("untried");
    desk.desk("lock cue 1");
    let lines = [
        "name cue 2 Changed",
        "select floor 0 0 1000",
        "name cue 1 Lees",
    ];
    desk.refused_all("Lee", &lines);
    let done = desk.program(&lines);
    assert!(done["error"].as_str().unwrap().contains("cannot be tried"));
    assert_eq!(done["done"].as_array().unwrap().len(), 0);
    // The page and its buttons ask this first.
    let owned: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    desk.desk("unlock cue 1");
    desk.work("Lee", &["lock cue 1"]);
    let before = desk.show();
    assert!(desk.r.locked_out(&owned).is_err());
    assert_eq!(desk.show(), before);
    // Lines that only play and select are never refused.
    desk.work("Kim", &["g", "snapshot 1"]);
    desk.work("Kim", &["g", "select floor 0 0 1000"]);
}

#[test]
fn a_macro_and_a_song_play_on_past_a_lock() {
    let mut desk = Desk::new("skip");
    for line in [
        "record",
        "c 2",
        "name preset 2 Macro",
        "c 3",
        "macro 3 Show",
        "record",
        "wait 1",
        "name preset 2 Later",
        "c 1",
        "macro 4 Late",
        "song add Two",
        "song 2 do name preset 2 Song",
        "name preset 2 Now",
    ] {
        desk.desk(line);
    }
    desk.after(30);
    desk.work("Kim", &["lock preset 2"]);
    let preset = desk.show()["presets"].clone();
    for who in ["desk", "Lee"] {
        desk.desk("c 1");
        let reply = match who {
            "desk" => desk.desk("run Show"),
            _ => desk.work(who, &["run Show"]),
        };
        assert!(reply.contains("!!! NOT CHANGED"), "{reply}");
        assert!(reply.contains("Kim has preset 2"), "{reply}");
        assert_eq!(desk.r.cue().as_deref(), Some("3"), "{who}");
    }
    let done = desk.program(&["run Show", "c 2"]);
    assert_eq!(done["error"], Value::Null, "{done}");
    desk.desk("song go 1");
    let reply = desk.desk("song go 2");
    assert!(reply.contains("!!! NOT CHANGED"), "{reply}");
    // The song is the current one, so there is none after it.
    assert!(desk.r.command("song next", 0).is_err());
    desk.desk("run Late");
    let due = desk.r.due().unwrap();
    let wrong = desk.r.go_on(due, 0);
    assert!(wrong[0].contains("!!! NOT CHANGED"), "{wrong:?}");
    assert_eq!(desk.r.cue().as_deref(), Some("1"));
    assert_eq!(desk.show()["presets"], preset);
}

#[test]
fn locks_do_not_stop_anything_from_being_played() {
    let mut desk = Desk::new("play");
    desk.work(
        "Kim",
        &[
            "lock list 1",
            "lock macro 1",
            "lock snapshot 1",
            "lock preset 1",
        ],
    );
    desk.work("Lee", &["c 2"]);
    assert_eq!(desk.r.cue().as_deref(), Some("2"));
    for lines in [&["g"][..], &["r"], &["snapshot 1"], &["f 1", "run Small"]] {
        desk.work("Lee", lines);
    }
    desk.desk("g");
}

#[test]
fn a_preset_that_cues_follow_does_not_take_the_cues() {
    let mut desk = Desk::new("follow");
    desk.work("Kim", &["lock cue 3"]);
    desk.work("Lee", &["f 1 thru 4", "dimmer 77", "preset 1 Wide"]);
    desk.work("Kim", &["name cue 3 Kims"]);
}

#[test]
fn one_person_alone_notices_nothing() {
    let mut desk = Desk::new("alone");
    for line in [
        "name preset 1 A",
        "lock preset 1",
        "name preset 1 B",
        "f 1",
        "dimmer 3",
        "run Both",
        "song go 1",
        "delete preset 1",
        "undo",
        "undo",
        "redo",
        "unlock group 1",
    ] {
        desk.desk(line);
    }
}
