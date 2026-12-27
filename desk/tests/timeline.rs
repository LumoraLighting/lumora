//! Timelines in the show file. Nothing is run and nothing is sent.

use lumora_desk::keys::{Line, Piece};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::timecode::Rate;
use lumora_desk::timeline::{
    Event, Marker, TimeSource, Timeline, MAX_EVENTS, MAX_MARKERS, MAX_MARKER_NAME, MAX_TIMELINES,
};
use serde_json::{json, Value};

fn line(text: &str) -> Line {
    vec![Piece::Text(text.into())]
}

fn event(at: u32) -> Event {
    Event {
        at,
        command: line("go"),
    }
}

fn marker(at: u32, name: &str) -> Marker {
    Marker {
        at,
        name: name.into(),
    }
}

fn full() -> Timeline {
    Timeline {
        rate: Rate::Fps29_97Drop,
        offset: -300,
        source: TimeSource::Track(10),
        events: vec![
            event(0),
            Event {
                at: 900,
                command: vec![Piece::Text("go list".into()), Piece::List(1)],
            },
        ],
        markers: vec![marker(900, "Chorus")],
    }
}

fn desk(show: &Show) -> Runner {
    Runner::load(
        include_str!("../../rigs/iforte-ltx-24/patch.json"),
        include_str!("../../rigs/iforte-ltx-24/fixtures.json"),
        include_str!("../../profiles/robe-iforte-ltx-mode-1.json"),
        &show.dumps(),
        0,
    )
    .unwrap()
}

fn say(desk: &mut Runner, line: &str) -> String {
    match desk.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

#[test]
fn what_is_written_is_read_again() {
    let mut show = Show::default();
    let first = show.set_timeline("Song", full()).unwrap();
    let second = show
        .set_timeline("7 Walk in", Timeline::new(Rate::Fps25))
        .unwrap();

    let text = show.dumps();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded, show);
    assert_eq!(loaded.dumps(), text);
    let all: Vec<_> = loaded
        .timelines
        .iter()
        .map(|(id, t)| (id.clone(), t.about.number, t.about.name.clone()))
        .collect();
    assert_eq!(
        all,
        [(first, 1, "Song".into()), (second, 7, "Walk in".into())]
    );
    // What is as usual is not written.
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["timelines"]["timeline-2"], json!({ "rate": "25" }));
    assert_eq!(data["timelines"]["timeline-1"]["rate"], "29.97df");
    assert_eq!(
        data["timelines"]["timeline-1"]["source"],
        json!({ "track": 10 })
    );
}

#[test]
fn events_and_markers_are_put_in_order() {
    let mut show = Show::default();
    let mut given = Timeline::new(Rate::Fps25);
    given.events = vec![event(50), event(10)];
    given.markers = vec![marker(50, "B"), marker(10, "A")];
    let id = show.set_timeline("Song", given).unwrap();
    let kept = &show.timelines.get(&id).unwrap().holds;
    assert_eq!(kept.events, [event(10), event(50)]);
    assert_eq!(kept.markers, [marker(10, "A"), marker(50, "B")]);
}

#[test]
fn an_older_show_is_unchanged() {
    let text = Show::default().dumps();
    assert!(!text.contains("timeline"));
    let older = r#"{"cues":[],"calendar_off":true}"#;
    let show = Show::loads(older).unwrap();
    assert!(show.timelines.is_empty());
    assert!(!show.dumps().contains("timeline"));
}

#[test]
fn a_deleted_timeline_is_kept_and_brought_back() {
    let mut show = Show::default();
    let id = show.set_timeline("Song", full()).unwrap();
    show.delete_timeline(&id).unwrap();
    assert!(show.timelines.is_empty());
    assert_eq!(Show::loads(&show.dumps()).unwrap(), show);

    let mut desk = desk(&show);
    assert_eq!(say(&mut desk, "deleted"), "1: timeline 1 Song");
    assert_eq!(say(&mut desk, "restore"), "timeline 1 Song is back");
    assert_eq!(desk.snapshot().timelines.get(&id).unwrap().holds, full());
    say(&mut desk, "undo");
    assert!(desk.snapshot().timelines.is_empty());
    say(&mut desk, "redo");
    assert_eq!(desk.snapshot().timelines.get(&id).unwrap().holds, full());
}

#[test]
fn uses_names_the_timeline() {
    let mut show = Show::default();
    let id = show.macros.make("Blackout").unwrap();
    let mut given = Timeline::new(Rate::Fps25);
    given.events = vec![Event {
        at: 0,
        command: vec![Piece::Text("run".into()), Piece::Macro(id)],
    }];
    show.set_timeline("Closing", given).unwrap();
    assert_eq!(
        say(&mut desk(&show), "uses macro 1"),
        "In the timeline Closing"
    );
}

#[test]
fn there_is_a_most_of_timelines() {
    let mut show = Show::default();
    for n in 1..=MAX_TIMELINES {
        show.set_timeline(&n.to_string(), Timeline::new(Rate::Fps30))
            .unwrap();
    }
    let before = show.clone();
    let refused = show.set_timeline("One more", Timeline::new(Rate::Fps30));
    assert!(refused.unwrap_err().contains("at most"));
    assert_eq!(show, before);
    // One that is there can still be changed.
    show.set_timeline("1", full()).unwrap();

    let mut data: Value = serde_json::from_str(&before.dumps()).unwrap();
    data["timelines"]["more"] = json!({ "rate": "30" });
    let error = Show::loads(&data.to_string()).unwrap_err();
    assert!(error.contains("at most"), "{error}");
}

#[test]
fn what_is_in_a_timeline_has_limits() {
    let day = Rate::Fps25.day();
    let base = Timeline::new(Rate::Fps25);
    let good = Timeline {
        offset: -i64::from(day - 1),
        source: TimeSource::Track(1),
        events: vec![event(day - 1); MAX_EVENTS],
        markers: vec![marker(day - 1, &"x".repeat(MAX_MARKER_NAME)); MAX_MARKERS],
        ..base.clone()
    };
    good.check().unwrap();

    let bad = [
        Timeline {
            offset: i64::from(day),
            ..base.clone()
        },
        Timeline {
            offset: i64::MIN,
            ..base.clone()
        },
        Timeline {
            source: TimeSource::Track(0),
            ..base.clone()
        },
        Timeline {
            source: TimeSource::Track(11),
            ..base.clone()
        },
        Timeline {
            events: vec![event(day)],
            ..base.clone()
        },
        Timeline {
            events: vec![event(0); MAX_EVENTS + 1],
            ..base.clone()
        },
        Timeline {
            events: vec![Event {
                at: 0,
                command: Vec::new(),
            }],
            ..base.clone()
        },
        Timeline {
            markers: vec![marker(day, "A")],
            ..base.clone()
        },
        Timeline {
            markers: vec![marker(0, "A"); MAX_MARKERS + 1],
            ..base.clone()
        },
        Timeline {
            markers: vec![marker(0, " ")],
            ..base.clone()
        },
        Timeline {
            markers: vec![marker(0, &"x".repeat(MAX_MARKER_NAME + 1))],
            ..base.clone()
        },
    ];
    for timeline in bad {
        assert!(timeline.check().is_err());
        let mut show = Show::default();
        assert!(show.set_timeline("Song", timeline.clone()).is_err());
        assert_eq!(show, Show::default());
        let file = json!({ "timelines": { "timeline-1": timeline } });
        assert!(Show::loads(&file.to_string()).is_err());
    }
}

#[test]
fn broken_timelines_are_refused() {
    let file = |timeline: Value| json!({ "timelines": { "timeline-1": timeline } }).to_string();
    Show::loads(&file(json!({ "rate": "24", "source": "clock" }))).unwrap();
    for broken in [
        json!({}),
        json!({ "rate": "26" }),
        json!({ "rate": "24", "speed": 1 }),
        json!({ "rate": "24", "source": "mtc" }),
        json!({ "rate": "24", "events": [{ "at": -1, "command": [{ "text": "go" }] }] }),
        // Out of order.
        json!({ "rate": "24", "markers": [{ "at": 2, "name": "B" }, { "at": 1, "name": "A" }] }),
    ] {
        assert!(Show::loads(&file(broken.clone())).is_err(), "{broken}");
    }
}
