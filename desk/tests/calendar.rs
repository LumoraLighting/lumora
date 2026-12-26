//! The calendar in the show file. Nothing is run and nothing is sent.

use jiff::civil::{date, time};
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
