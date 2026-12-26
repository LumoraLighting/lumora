//! The calendar in the show file. Nothing is run and nothing is sent.

use jiff::civil::{date, time};
use lumora_desk::actions::ACTIONS;
use lumora_desk::apps::{needs, Right};
use lumora_desk::calendar::{Entry, Missed, SunEvent, SunTime, Timing, MAX_ENTRIES};
use lumora_desk::history::print_of;
use lumora_desk::keys::{Line, Piece};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::sun::{Place, MAX_OFFSET};
use lumora_desk::when::{Day, Repeat, When};
use serde_json::{json, Value};

fn line(text: &str) -> Line {
    vec![Piece::Text(text.into())]
}

fn at_six() -> Entry {
    Entry {
        when: Timing::Clock(When {
            time: time(18, 0, 0, 0),
            repeat: Repeat::Daily,
            until: None,
        }),
        command: line("go"),
        missed: Missed::Skip,
        on: true,
    }
}

fn at_sunset() -> Entry {
    Entry {
        when: Timing::Sun(SunTime {
            event: SunEvent::Sunset,
            offset: -1800,
            repeat: Repeat::Weekdays([Day::Friday, Day::Saturday].into()),
            until: Some(date(2027, 8, 31)),
        }),
        command: vec![Piece::Text("go list".into()), Piece::List(1)],
        missed: Missed::CatchUp,
        on: false,
    }
}

const HERE: Place = Place {
    latitude: 55.68,
    longitude: 12.57,
};

/// A show file with one entry that is this.
fn file(entry: Value) -> String {
    json!({ "calendar": { "entry-1": entry } }).to_string()
}

fn good() -> Value {
    json!({ "when": { "clock": { "time": "18:00:00", "repeat": "daily" } },
            "command": [{ "text": "go" }] })
}

#[test]
fn what_is_written_is_read_again() {
    let mut show = Show::default();
    let first = show.set_calendar_entry("Doors", at_six()).unwrap();
    let second = show.set_calendar_entry("7 Evening", at_sunset()).unwrap();
    show.set_calendar_place(Some(HERE)).unwrap();
    show.calendar_off = true;

    let text = show.dumps();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded, show);
    assert_eq!(loaded.dumps(), text);
    let all: Vec<_> = loaded
        .calendar
        .iter()
        .map(|(id, e)| (id.clone(), e.about.number, e.about.name.clone()))
        .collect();
    assert_eq!(
        all,
        [(first, 1, "Doors".into()), (second, 7, "Evening".into())]
    );
    assert_eq!(loaded.calendar_place(), Some(HERE));
    assert!(loaded.calendar_off);

    // What is as usual is not written.
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["calendar"]["entry-1"], good());
}

#[test]
fn what_is_not_given_is_skip_and_on() {
    let show = Show::loads(&file(good())).unwrap();
    assert_eq!(show.calendar.get("entry-1").unwrap().holds, at_six());
    assert!(!show.calendar_off);
    assert_eq!(show.calendar_place(), None);
}

#[test]
fn an_older_show_is_unchanged() {
    let text = Show::default().dumps();
    assert!(!text.contains("calendar"));
    let loaded = Show::loads(&text).unwrap();
    assert!(loaded.calendar.is_empty());
    assert_eq!(loaded.dumps(), text);
    assert_eq!(print_of(&loaded), print_of(&Show::default()));
}

#[test]
fn entries_are_renamed_renumbered_deleted_and_kept() {
    let mut show = Show::default();
    let id = show.set_calendar_entry("Doors", at_six()).unwrap();
    show.calendar.rename(&id, "House open").unwrap();
    show.calendar.renumber(&id, "5").unwrap();
    // By number, it is the same one.
    assert_eq!(show.set_calendar_entry("5", at_sunset()).unwrap(), id);
    assert_eq!(show.calendar.len(), 1);

    assert_eq!(show.delete_calendar_entry(&id).unwrap(), "House open");
    assert!(show.calendar.is_empty());
    let loaded = Show::loads(&show.dumps()).unwrap();
    assert_eq!(loaded, show);
    let kept = loaded.deleted.iter().next().unwrap();
    assert_eq!(kept.alone.calendar.get(&id).unwrap().holds, at_sunset());
    // The id is not given again.
    assert_ne!(show.set_calendar_entry("Doors", at_six()).unwrap(), id);
}

#[test]
fn the_desk_brings_a_deleted_entry_back() {
    let mut show = Show::default();
    let id = show.set_calendar_entry("Doors", at_six()).unwrap();
    show.delete_calendar_entry(&id).unwrap();
    let mut desk = Runner::load(
        include_str!("../../rigs/iforte-ltx-24/patch.json"),
        include_str!("../../rigs/iforte-ltx-24/fixtures.json"),
        include_str!("../../profiles/robe-iforte-ltx-mode-1.json"),
        &show.dumps(),
        0,
    )
    .unwrap();
    let mut say = |line: &str| match desk.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    };
    assert_eq!(say("deleted"), "1: calendar entry 1 Doors");
    assert_eq!(say("restore"), "calendar entry 1 Doors is back");
    let back = desk.snapshot().calendar;
    assert_eq!(back.get(&id).unwrap().holds, at_six());
}

#[test]
fn uses_names_the_calendar_entry() {
    let mut show = Show::default();
    let id = show.macros.make("Blackout").unwrap();
    let entry = Entry {
        command: vec![Piece::Text("run".into()), Piece::Macro(id)],
        ..at_six()
    };
    show.set_calendar_entry("Closing", entry).unwrap();
    let mut desk = Runner::load(
        include_str!("../../rigs/iforte-ltx-24/patch.json"),
        include_str!("../../rigs/iforte-ltx-24/fixtures.json"),
        include_str!("../../profiles/robe-iforte-ltx-mode-1.json"),
        &show.dumps(),
        0,
    )
    .unwrap();
    match desk.command("uses macro 1", 0) {
        Ok(Reply::Text(text)) => assert_eq!(text, "In the calendar entry Closing"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn there_is_a_most_of_entries() {
    let mut show = Show::default();
    for n in 1..=MAX_ENTRIES {
        show.set_calendar_entry(&n.to_string(), at_six()).unwrap();
    }
    let before = show.clone();
    let refused = show.set_calendar_entry("One more", at_six());
    assert!(refused.unwrap_err().contains("at most"));
    assert_eq!(show, before);
    // One that is there can still be changed.
    show.set_calendar_entry("1", at_sunset()).unwrap();
    Show::loads(&show.dumps()).unwrap();

    let all: serde_json::Map<String, Value> = (0..=MAX_ENTRIES)
        .map(|n| (format!("entry-{n}"), good()))
        .collect();
    let error = Show::loads(&json!({ "calendar": all }).to_string());
    assert!(error.unwrap_err().contains("at most"));
}

#[test]
fn numbers_names_places_and_commands_have_limits() {
    let mut show = Show::default();
    let before = show.clone();
    assert!(show.set_calendar_entry("100000", at_six()).is_err());
    assert!(show.set_calendar_entry(&"a".repeat(61), at_six()).is_err());
    for command in [vec![], line(""), line("a\nb"), line(&"a".repeat(201))] {
        let entry = Entry {
            command,
            ..at_six()
        };
        assert!(show.set_calendar_entry("Doors", entry).is_err());
    }
    for (latitude, longitude) in [(91.0, 0.0), (0.0, -181.0), (f64::NAN, 0.0)] {
        let place = Place {
            latitude,
            longitude,
        };
        assert!(show.set_calendar_place(Some(place)).is_err());
    }
    assert_eq!(show, before);
}

#[test]
fn broken_entries_are_refused() {
    let sun = |part: &str, to: Value| {
        let mut entry = good();
        entry["when"] = json!({ "sun": { "event": "sunrise", "repeat": "daily" } });
        entry["when"]["sun"][part] = to;
        entry
    };
    Show::loads(&file(sun("offset", json!(MAX_OFFSET)))).unwrap();
    let with = |part: &str, to: Value| {
        let mut entry = good();
        entry[part] = to;
        entry
    };
    let wrong = [
        with("when", json!({})),
        with("when", json!({ "moon": {} })),
        with(
            "when",
            json!({ "clock": { "time": "25:00", "repeat": "daily" } }),
        ),
        with(
            "when",
            json!({ "clock": { "time": "18:00", "repeat": { "monthly": 32 } } }),
        ),
        sun("event", json!("noon")),
        sun("offset", json!(MAX_OFFSET + 1)),
        sun("repeat", json!({ "weekdays": [] })),
        sun("repeat", json!({ "once": "1800-01-01" })),
        sun("until", json!("2200-01-01")),
        with("command", json!([])),
        with("missed", json!("later")),
        with("on", json!("yes")),
        with("extra", json!(1)),
        json!({ "command": [{ "text": "go" }] }),
    ];
    for entry in wrong {
        let error = Show::loads(&file(entry.clone())).unwrap_err();
        assert!(error.starts_with("calendar:"), "{entry}: {error}");
    }
    for (part, value) in [
        ("calendar_place", json!({ "latitude": 91, "longitude": 0 })),
        ("calendar_place", json!({ "latitude": 1 })),
        ("calendar_off", json!(1)),
    ] {
        let error = Show::loads(&json!({ part: value }).to_string()).unwrap_err();
        assert!(error.starts_with(part), "{error}");
    }
    // A name for an entry that is not there.
    let about = json!({ "about": { "entry-1": { "number": 1, "name": "Doors" } } });
    let text = json!({ "objects": { "calendar": about } }).to_string();
    assert!(Show::loads(&text).is_err());
}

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
        other => panic!("{line}: {other:?}"),
    }
}

/// All of the calendar.
fn state(r: &Runner) -> (Vec<(u64, String, Entry)>, Option<Place>, bool) {
    let show = r.snapshot();
    let entries = show.calendar.iter();
    let entries = entries
        .map(|(_, e)| (e.about.number, e.about.name.clone(), e.holds.clone()))
        .collect();
    (entries, show.calendar_place(), show.calendar_off)
}

/// Do it, then take it back and do it again.
fn step(r: &mut Runner, line: &str) -> String {
    let before = state(r);
    let reply = say(r, line);
    let after = state(r);
    assert_ne!(after, before, "{line}");
    say(r, "undo");
    assert_eq!(state(r), before, "{line}");
    say(r, "redo");
    assert_eq!(state(r), after, "{line}");
    reply
}

fn refused(r: &mut Runner, line: &str) -> String {
    let before = state(r);
    let why = r.command(line, 0).expect_err(line);
    assert_eq!(state(r), before, "{line}");
    why
}

#[test]
fn each_command_does_its_part_and_can_be_undone() {
    let mut r = desk("[]", &[]);
    assert!(say(&mut r, "calendar").contains("no entries"));
    step(&mut r, "calendar add House open at 18:00 daily do g");
    step(
        &mut r,
        "calendar add 7 Look at what we do at sunset -30m weekdays fri, saturday until 2027-08-31 catch up do r all",
    );
    let (entries, ..) = state(&r);
    assert_eq!(entries[0].0, 1);
    assert_eq!(entries[0].1, "House open");
    assert_eq!(entries[0].2, at_six_with("g"));
    assert_eq!(
        (entries[1].0, entries[1].1.as_str()),
        (7, "Look at what we do")
    );
    assert_eq!(entries[1].2.when, at_sunset().when);
    assert_eq!(entries[1].2.missed, Missed::CatchUp);
    assert!(entries[1].2.on);

    step(&mut r, "calendar 1 do blackout on");
    step(&mut r, "calendar 1 name Doors at last");
    step(&mut r, "calendar 1 off");
    assert!(
        say(&mut r, "calendar").contains("1 Doors at last (off): at 18:00 daily do blackout on")
    );
    step(&mut r, "calendar 1 on");
    step(&mut r, "calendar off");
    assert!(say(&mut r, "calendar").starts_with("the calendar is off"));
    step(&mut r, "calendar on");
    step(&mut r, "calendar place 55.68 12.57");
    assert_eq!(state(&r).1, Some(HERE));
    step(&mut r, "calendar place off");

    // What is not said about a missed time stays.
    step(&mut r, "calendar 7 at sunrise +1h30m daily");
    assert_eq!(state(&r).0[1].2.missed, Missed::CatchUp);
    step(&mut r, "calendar 7 at 8:05:30 weekly mon skip");
    assert_eq!(state(&r).0[1].2.missed, Missed::Skip);

    step(&mut r, "delete calendar Doors at last");
    assert_eq!(state(&r).0.len(), 1);
    step(&mut r, "restore");
    step(&mut r, "delete calendar 7");
}

fn at_six_with(command: &str) -> Entry {
    Entry {
        command: line(command),
        ..at_six()
    }
}

#[test]
fn each_way_to_say_when_is_listed_as_it_was_said() {
    let mut r = desk("[]", &[]);
    for (n, when) in [
        "at 18:00 daily",
        "at 00:00:30 once 2027-01-31",
        "at sunrise once 2027-01-31",
        "at sunset +12h daily catch up",
        "at sunrise -1h5s weekly sunday",
        "at 23:59 weekdays monday,wednesday until 2027-12-31",
        "at 12:00 monthly 31 catch up",
        "at 12:00 yearly 02-29 until 2040-01-01",
    ]
    .iter()
    .enumerate()
    {
        let added = say(&mut r, &format!("calendar add E{n} {when} do g"));
        assert!(added.ends_with(&format!("E{n}: {when} do g")), "{added}");
    }
    let text = r.show();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded.calendar, r.snapshot().calendar);
}

#[test]
fn a_command_follows_what_it_is_for() {
    let mut r = desk("[]", &["f 1", "record", "f 2", "macro Evening"]);
    say(&mut r, "calendar add Dusk at sunset daily do run Evening");
    say(&mut r, "name macro 1 Night");
    assert!(say(&mut r, "calendar").contains("do run 1"));
    assert!(say(&mut r, "uses macro 1").contains("In the calendar entry Dusk"));
}

#[test]
fn what_cannot_be_done_is_refused_and_nothing_changes() {
    let mut r = desk(
        "[]",
        &[
            "calendar add Doors at 18:00 daily do g",
            "calendar add 2 Late at 23:00 daily do g",
        ],
    );
    let long = format!("calendar add {} at 18:00 daily do g", "a".repeat(61));
    for line in [
        "calendar add",
        "calendar add Doors at 19:00 daily do g",
        "calendar add 2 Other at 19:00 daily do g",
        "calendar add 9 Doors at 19:00 daily do g",
        "calendar add 9 at 19:00 daily do g",
        "calendar add at 19:00 daily do g",
        "calendar add X do g",
        "calendar add X at 19:00 daily",
        "calendar add X at 19:00 daily do",
        "calendar add X at 25:00 daily do g",
        "calendar add X at 19 daily do g",
        "calendar add X at noon daily do g",
        "calendar add X at 19:00 do g",
        "calendar add X at 19:00 sometimes do g",
        "calendar add X at 19:00 +30m daily do g",
        "calendar add X at sunset +13h daily do g",
        "calendar add X at sunset +30 daily do g",
        "calendar add X at sunset +99999999999999999999h daily do g",
        "calendar add X at 19:00 once 2027-02-30 do g",
        "calendar add X at 19:00 once 2027-01-01 until 2027-02-01 do g",
        "calendar add X at 19:00 weekdays , do g",
        "calendar add X at 19:00 weekly someday do g",
        "calendar add X at 19:00 monthly 32 do g",
        "calendar add X at 19:00 yearly 02-30 do g",
        &long,
        "calendar 3 off",
        "calendar 3 do g",
        "calendar 3 at 18:00 daily",
        "calendar 3 name X",
        "calendar 1 at 18:00",
        "calendar 1 do",
        "calendar 1 name",
        "calendar 1 name late",
        "calendar 1 name 5",
        "calendar Doors off",
        "calendar place",
        "calendar place 55",
        "calendar place 91 0",
        "calendar place 0 181",
        "calendar place north east",
        "calendar place nan 0",
        "calendar maybe",
        "delete calendar 3",
        "delete calendar Nobody",
    ] {
        refused(&mut r, line);
    }
}

#[test]
fn an_entry_runs_no_more_than_a_song_does() {
    let mut r = desk(
        "[]",
        &["calendar add Doors at 18:00 daily do g", "song add One"],
    );
    for command in [
        "song next",
        "song 1 off",
        "calendar off",
        "calendar",
        "delete calendar 1",
        "fly",
        "help",
        "key F5 g",
        "map cc:1:1 off",
        "lock list 1",
        "wait 2",
        "use 7",
        "save",
        "save x.json",
        "open x.json",
        "output 1 sacn",
        "app mine change",
        "plugin mine on",
        "midi x on",
        "sound input x",
        "network 1 off",
        "gel save Mine 1",
        "programmer give 1 Kim",
    ] {
        refused(&mut r, &format!("calendar 1 do {command}"));
        refused(
            &mut r,
            &format!("calendar add X at 18:00 daily do {command}"),
        );
    }
}

#[test]
fn macros_songs_keys_and_inputs_cannot_change_the_calendar() {
    let mut r = desk(
        "[]",
        &["calendar add Doors at 18:00 daily do g", "song add One"],
    );
    for command in [
        "calendar off",
        "calendar place off",
        "calendar 1 off",
        "calendar add X at 18:00 daily do g",
        "delete calendar 1",
    ] {
        for line in [
            format!("key F5 {command}"),
            format!("song 1 do {command}"),
            format!("map cc:1:1 do {command}"),
            format!("map osc:/a let go {command}"),
        ] {
            refused(&mut r, &line);
        }
    }
    // A recording keeps none of it.
    for line in [
        "record",
        "f 1",
        "calendar 1 off",
        "delete calendar 1",
        "restore",
        "macro Kept",
    ] {
        say(&mut r, line);
    }
    let show = r.snapshot();
    let steps = show.macros.iter().map(|(_, m)| m.holds.len());
    // `restore` is one that a macro can do, see the next part.
    assert_eq!(steps.collect::<Vec<_>>(), [2]);
    refused(&mut r, "add Kept calendar off");
    refused(&mut r, "insert Kept 1 delete calendar 1");

    // By way of what brings back or takes back.
    say(&mut r, "delete calendar 1");
    let why = refused(&mut r, "run Kept");
    assert!(why.contains("a macro cannot change the calendar"), "{why}");
    say(&mut r, "song 1 do restore");
    let why = refused(&mut r, "song go 1");
    assert!(why.contains("a song cannot change the calendar"), "{why}");
    say(&mut r, "song 1 do undo");
    say(&mut r, "calendar off");
    let why = refused(&mut r, "song go 1");
    assert!(why.contains("a song cannot change the calendar"), "{why}");

    // A show file edited by hand.
    let mut show: Value = serde_json::from_str(&r.show()).unwrap();
    show["songs"][0]["command"] = json!([{ "text": "calendar on" }]);
    show["macros"]["macro-1"] = json!([[{ "text": "calendar on" }]]);
    let mut r = desk(&show.to_string(), &[]);
    refused(&mut r, "song go 1");
    refused(&mut r, "run Kept");
}

#[test]
fn other_programs_cannot_change_the_calendar() {
    let mut r = desk("[]", &["calendar add Doors at 18:00 daily do g"]);
    let before = state(&r);
    let work = |r: &mut Runner, line: &str| {
        let lines = [line.to_string()];
        r.work_for("tool", &mut None, 1, &lines, |_| Ok(()))
    };
    for line in [
        "calendar off",
        "calendar place 1 1",
        "calendar 1 do r all",
        "delete calendar 1",
    ] {
        let done = work(&mut r, line);
        let why = done["error"].as_str().unwrap();
        assert!(
            why.contains("another program cannot change the calendar"),
            "{why}"
        );
        assert_eq!(state(&r), before, "{line}");
    }
    say(&mut r, "delete calendar 1");
    let done = work(&mut r, "restore");
    assert!(
        done["error"].as_str().unwrap().contains("calendar"),
        "{done}"
    );
    assert!(state(&r).0.is_empty());
    // It can look.
    assert_eq!(work(&mut r, "calendar")["error"], Value::Null);
    assert_eq!(needs("calendar"), Ok(Right::Look));
}

#[test]
fn who_may_change_is_as_for_songs() {
    for line in ["calendar off", "calendar 1 do g", "delete calendar 1"] {
        assert_eq!(needs(line), Ok(Right::Change), "{line}");
    }
    let mut r = desk("[]", &[]);
    let mut as_user =
        |right, line: &str| r.work_as("Kim", "10.0.0.2", right, None, &[line.to_string()]);
    assert!(as_user(Right::Play, "calendar off").is_err());
    as_user(Right::Change, "calendar off").unwrap();
    assert!(state(&r).2);
}

#[test]
fn help_says_each() {
    let help = lumora_desk::actions::help("calendar").unwrap();
    let forms = ACTIONS.iter().filter(|a| a.word() == "calendar");
    assert_eq!(forms.clone().count(), 9);
    for a in forms {
        assert!(help.contains(a.form), "{}", a.form);
    }
    assert!(help.contains(lumora_desk::calendar::WHEN));
    let delete = lumora_desk::actions::help("delete").unwrap();
    assert!(delete.contains("delete calendar OLD"));
    for (line, form) in [
        (
            "calendar add off at 1:00 daily do g",
            "Add a calendar entry",
        ),
        ("calendar 1 name off", "Give an entry another name"),
        ("calendar 1 do blackout on", "Change what an entry does"),
        ("calendar 1 off", "Switch an entry on or off"),
        ("calendar off", "Switch the whole calendar on or off"),
    ] {
        assert_eq!(lumora_desk::actions::name_of(line), Some(form), "{line}");
    }
}
