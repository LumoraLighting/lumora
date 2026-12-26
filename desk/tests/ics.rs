use jiff::tz::TimeZone;
use jiff::Timestamp;
use lumora_desk::ics::*;

fn zone() -> TimeZone {
    TimeZone::get("Europe/Copenhagen").unwrap()
}

fn t(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn file(body: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{body}END:VCALENDAR\r\n")
}

fn vevent(lines: &[&str]) -> String {
    format!("BEGIN:VEVENT\r\n{}\r\nEND:VEVENT\r\n", lines.join("\r\n"))
}

fn calendar(events: &[&[&str]]) -> Calendar {
    let body: String = events.iter().map(|e| vevent(e)).collect();
    read(file(&body).as_bytes()).unwrap()
}

/// The times from `from` on, on the clock in Copenhagen, with the names.
fn times(calendar: &Calendar, from: &str, count: usize) -> Vec<String> {
    let found = calendar.between(t(from), t("2100-01-01 00:00Z"), &zone());
    let show = |o: &Occurrence| {
        let local = o.at.to_zoned_datetime(zone());
        format!("{} {}", local.strftime("%Y-%m-%d %H:%M"), o.name)
    };
    found.occurrences.iter().take(count).map(show).collect()
}

/// The dates of a rule that starts at 18:00 on `start`.
fn dates(start: &str, rule: &str) -> Vec<String> {
    let start = format!("DTSTART;TZID=Europe/Copenhagen:{start}T180000");
    let rule = format!("RRULE:{rule}");
    let found = calendar(&[&["UID:a", &start, &rule]]);
    assert_eq!(found.left_out, []);
    let all = times(&found, "2000-01-01 00:00Z", 6);
    all.iter().map(|s| s[..10].to_string()).collect()
}

#[test]
fn a_google_file() {
    let zone_part = "BEGIN:VTIMEZONE\r\nTZID:Europe/Copenhagen\r\nBEGIN:STANDARD\r\n\
                     DTSTART:19701025T030000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n";
    let body = vevent(&[
        "DTSTART;TZID=Europe/Copenhagen:20260105T190000",
        "RRULE:FREQ=WEEKLY;WKST=MO;UNTIL=20260202T225959Z;BYDAY=MO",
        "EXDATE;TZID=Europe/Copenhagen:20260112T190000",
        "UID:made-up@google.com",
        "SUMMARY:Rehearsal\\, the lon",
        " g one\\; hall \\\\ 2",
        "BEGIN:VALARM",
        "SUMMARY:not this",
        "END:VALARM",
    ]) + &vevent(&[
        "UID:made-up@google.com",
        "RECURRENCE-ID;TZID=Europe/Copenhagen:20260119T190000",
        "DTSTART;TZID=Europe/Copenhagen:20260120T200000",
        "SUMMARY:Moved",
    ]) + &vevent(&[
        "UID:made-up@google.com",
        "RECURRENCE-ID:20260126T180000Z",
        "DTSTART:20260126T180000Z",
        "STATUS:CANCELLED",
    ]);
    let found = read(file(&format!("{zone_part}{body}")).as_bytes()).unwrap();
    assert_eq!(found.left_out, []);
    let long = "Rehearsal, the long one; hall \\ 2";
    assert_eq!(
        times(&found, "2026-01-01 00:00Z", 9),
        [
            format!("2026-01-05 19:00 {long}"),
            "2026-01-20 20:00 Moved".into(),
            format!("2026-02-02 19:00 {long}"),
        ]
    );
    let next = found.next(t("2026-01-05 19:00+01"), &zone()).unwrap();
    assert_eq!(next.name, "Moved");
    assert_eq!(found.next(t("2026-02-02 19:00+01"), &zone()), None);
}

#[test]
fn an_apple_file_with_all_day_utc_and_floating() {
    let found = calendar(&[
        &[
            "UID:b",
            "SUMMARY:Birthday",
            "DTSTART;VALUE=DATE:20240229",
            "RRULE:FREQ=YEARLY",
        ],
        &["UID:u", "SUMMARY:Call", "DTSTART:20260301T120000Z"],
        &[
            "UID:f",
            "SUMMARY:Lunch",
            "DTSTART:20260301T120000",
            "RDATE:20260303T120000",
        ],
    ]);
    assert_eq!(
        times(&found, "2026-01-01 00:00Z", 5),
        [
            "2026-03-01 12:00 Lunch",
            "2026-03-01 13:00 Call",
            "2026-03-03 12:00 Lunch",
            "2028-02-29 00:00 Birthday",
            "2032-02-29 00:00 Birthday",
        ]
    );
    assert!(found.next(t("2028-01-01 00:00Z"), &zone()).unwrap().all_day);
}

#[test]
fn the_kinds_of_repeats() {
    assert_eq!(
        dates("20260101", "FREQ=DAILY;INTERVAL=2;COUNT=3"),
        ["2026-01-01", "2026-01-03", "2026-01-05"]
    );
    // Thursday, every other week, Tuesdays and Thursdays.
    assert_eq!(
        dates("20260101", "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;COUNT=4"),
        ["2026-01-01", "2026-01-13", "2026-01-15", "2026-01-27"]
    );
    // Months without a 31st are skipped.
    assert_eq!(
        dates("20260131", "FREQ=MONTHLY;COUNT=3"),
        ["2026-01-31", "2026-03-31", "2026-05-31"]
    );
    for rule in [
        "FREQ=MONTHLY;BYDAY=-1FR",
        "FREQ=MONTHLY;BYDAY=FR;BYSETPOS=-1",
    ] {
        assert_eq!(
            dates("20260130", rule)[..3],
            ["2026-01-30", "2026-02-27", "2026-03-27"]
        );
    }
    assert_eq!(
        dates("20260131", "FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=2"),
        ["2026-01-31", "2026-02-28"]
    );
    assert_eq!(
        dates("20260329", "FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU;COUNT=2"),
        ["2026-03-29", "2027-03-28"]
    );
    // A rule that never comes again is only its start.
    assert_eq!(
        dates("20260101", "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30"),
        ["2026-01-01"]
    );
}

#[test]
fn the_nights_the_clocks_change() {
    for (start, expected) in [
        ("20260328T023000", ["03-28 02:30+01", "03-29 03:00+02"]),
        ("20261024T023000", ["10-24 02:30+02", "10-25 02:30+02"]),
    ] {
        let start = format!("DTSTART;TZID=Europe/Copenhagen:{start}");
        let found = calendar(&[&["UID:n", &start, "RRULE:FREQ=DAILY;COUNT=2"]]);
        let all = found.between(Timestamp::MIN, Timestamp::MAX, &zone());
        let expected = expected.map(|s| {
            let (time, offset) = s.split_at(11);
            t(&format!("2026-{time}{offset}"))
        });
        let at: Vec<_> = all.occurrences.iter().map(|o| o.at).collect();
        assert_eq!(at, expected);
    }
}

#[test]
fn what_is_not_understood_is_named_and_left_out() {
    let start = "DTSTART:20260101T100000Z";
    let cases: &[(&[&str], &str)] = &[
        (
            &["DTSTART;TZID=Romance Standard Time:20260101T100000"],
            "Romance",
        ),
        (&[start, "RRULE:FREQ=HOURLY"], "HOURLY"),
        (&[start, "RRULE:FREQ=YEARLY;BYWEEKNO=2"], "BYWEEKNO"),
        (&[start, "RRULE:FREQ=YEARLY;BYDAY=MO"], "BYDAY"),
        (&[start, "RRULE:FREQ=DAILY;COUNT=999999999999"], "COUNT"),
        (&[start, "RRULE:FREQ=DAILY;INTERVAL=0"], "INTERVAL"),
        (&[start, "RRULE:FREQ=DAILY;BYDAY=é"], "BYDAY"),
        (&[start, "RRULE:FREQ=DAILY;UNTIL=20260201"], "UNTIL"),
        (&[start, "EXDATE;VALUE=DATE:20260101"], "same kind"),
        (&[start, "EXRULE:FREQ=DAILY"], "EXRULE"),
        (&["DTSTART:20260230T100000Z"], "not a time"),
        (&["SUMMARY:x"], "DTSTART"),
        (&[start, "no colon here"], "cannot be read"),
        (
            &[start, "RECURRENCE-ID;RANGE=THISANDFUTURE:20260101T100000Z"],
            "later",
        ),
    ];
    for (lines, why) in cases {
        let found = calendar(&[lines]);
        assert!(found.events.is_empty(), "{lines:?}");
        assert!(
            found.left_out[0].why.contains(why),
            "{:?}",
            found.left_out[0]
        );
    }
    // A series with a change that cannot be placed is not guessed at.
    let found = calendar(&[
        &["UID:s", start, "RRULE:FREQ=DAILY"],
        &["UID:s", "RECURRENCE-ID:nonsense", start],
    ]);
    assert!(found.events.is_empty());
    assert_eq!(found.left_out.len(), 2);
    let found = calendar(&[
        &["UID:s", start, "RRULE:FREQ=DAILY"],
        &["UID:s", "RECURRENCE-ID;VALUE=DATE:20260102", start],
    ]);
    assert!(found.events.is_empty());
    let todo = file("BEGIN:VTODO\r\nEND:VTODO\r\n");
    assert_eq!(read(todo.as_bytes()).unwrap().left_out[0].what, "VTODO");
}

#[test]
fn a_change_is_found_by_its_moment_however_it_is_written() {
    let series: &[&str] = &[
        "UID:s",
        "DTSTART;TZID=Europe/Copenhagen:20260105T190000",
        "RRULE:FREQ=DAILY;COUNT=2",
    ];
    let moved: &[&str] = &[
        "UID:s",
        "RECURRENCE-ID;TZID=Europe/Copenhagen:20260106T190000",
        "DTSTART:20260107T100000Z",
    ];
    let cancelled: &[&str] = &[
        "UID:s",
        "RECURRENCE-ID:20260106T180000Z",
        "DTSTART:20260106T180000Z",
        "STATUS:CANCELLED",
    ];
    for events in [[series, moved, cancelled], [series, cancelled, moved]] {
        let found = calendar(&events);
        assert_eq!(times(&found, "2026-01-01 00:00Z", 9), ["2026-01-05 19:00 "]);
    }
    let found = calendar(&[series, moved, moved]);
    assert_eq!(times(&found, "2026-01-01 00:00Z", 9).len(), 2);
}

#[test]
fn the_changes_of_a_series_that_is_left_out_are_left_out() {
    let start = "DTSTART:20260101T100000Z";
    let change: &[&str] = &["UID:s", "RECURRENCE-ID:20260102T100000Z", start];
    let series: [&[&str]; 3] = [
        &["UID:s", start, "RRULE:FREQ=HOURLY"],
        &["UID:s", start, "STATUS:x", "STATUS:y"],
        &["UID:s", start, "no colon here"],
    ];
    let nonsense: &[&str] = &["UID:s", "RECURRENCE-ID:nonsense", start];
    let other: &[&str] = &["UID:s", "RECURRENCE-ID;VALUE=DATE:20260103", start];
    let daily: &[&str] = &["UID:s", start, "RRULE:FREQ=DAILY"];
    let mut files: Vec<Vec<&[&str]>> = series.iter().map(|s| vec![change, *s]).collect();
    files.push(vec![change, daily, nonsense]);
    files.push(vec![change, daily, other]);
    for events in files {
        let found = calendar(&events);
        assert!(found.events.is_empty(), "{events:?}");
        assert_eq!(found.left_out.len(), events.len(), "{events:?}");
        // With no summary it is named by its UID.
        assert!(found.left_out.iter().all(|l| l.what == "s"));
    }
    let found = calendar(&[&["RRULE:FREQ=DAILY"]]);
    assert_eq!(found.left_out[0].what, "line 3");
}

#[test]
fn a_broken_file() {
    let whole = file(&vevent(&["DTSTART:20260101T100000Z"]));
    for text in [
        "",
        "hello",
        "BEGIN:VEVENT\r\n",
        &whole[..whole.len() - 20],
        "BEGIN:VCALENDAR\r\nEND:VEVENT\r\n",
    ] {
        assert!(read(text.as_bytes()).is_err(), "{text:?}");
    }
    assert!(read(&[0xff; 100]).is_err());
    // Cut off and damaged anywhere, it does not panic.
    let whole = file(&vevent(&[
        "UID:é",
        "SUMMARY:æ\\",
        "DTSTART;TZID=\"Europe/Copenhagen\":20260101T100000",
        "RRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=5",
    ]));
    for i in 0..whole.len() {
        let _ = read(&whole.as_bytes()[..i]);
        for byte in [b':', b';', b'=', b'9', 0xc3] {
            let mut damaged = whole.clone().into_bytes();
            damaged[i] = byte;
            if let Ok(found) = read(&damaged) {
                found.next(Timestamp::MIN, &zone());
            }
        }
    }
}

#[test]
fn limits() {
    assert!(read(&vec![b'a'; MAX_BYTES + 1]).is_err());
    let one = vevent(&["DTSTART:20260101T100000Z"]);
    assert!(read(file(&one.repeat(MAX_EVENTS + 1)).as_bytes()).is_err());
    let deep = "BEGIN:X\r\n".repeat(100);
    assert!(read(file(&deep).as_bytes()).is_err());

    // Daily from the year 1.
    let found = calendar(&[&["DTSTART:00010101T100000Z", "RRULE:FREQ=DAILY"]]);
    let next = found.next(t("2026-06-01 12:00Z"), &zone()).unwrap();
    assert_eq!(next.at, t("2026-06-02 10:00Z"));
    let all = found.between(Timestamp::MIN, Timestamp::MAX, &zone());
    assert!(all.cut);
    assert_eq!(all.occurrences.len(), MAX_OCCURRENCES);

    // The earliest are kept, whichever event has them.
    let found = calendar(&[
        &["DTSTART:20260101T100000Z", "RRULE:FREQ=DAILY"],
        &["DTSTART:20000101T100000Z", "RRULE:FREQ=DAILY"],
    ]);
    let all = found.between(Timestamp::MIN, Timestamp::MAX, &zone());
    assert_eq!(all.occurrences[0].at, t("2000-01-01 10:00Z"));
    assert!(all.occurrences[MAX_OCCURRENCES - 1].at < t("2028-01-01 00:00Z"));

    // Huge counts and intervals.
    let rules = ["COUNT=100000", "INTERVAL=100000", "INTERVAL=100000;COUNT=9"];
    for rule in rules {
        let rule = format!("RRULE:FREQ=YEARLY;{rule}");
        let found = calendar(&[&["DTSTART:00010101T100000Z", &rule]]);
        found.between(Timestamp::MIN, Timestamp::MAX, &zone());
        found.next(Timestamp::MAX, &zone());
    }
    // More work than a file may ask for is named, not done.
    let heavy: &[&str] = &["DTSTART:00010101T100000Z", "RRULE:FREQ=DAILY;COUNT=100000"];
    let found = calendar(&vec![heavy; 100]);
    assert!(!found.events.is_empty() && !found.left_out.is_empty());
    assert!(found.left_out[0].why.contains("too much"));
}
