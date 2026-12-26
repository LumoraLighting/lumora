use std::collections::BTreeSet;

use jiff::tz::TimeZone;
use jiff::Timestamp;
use lumora_desk::when::{Day, Repeat, When};

fn zone() -> TimeZone {
    TimeZone::get("Europe/Copenhagen").unwrap()
}

/// A moment, written with its offset: `2026-03-29 03:00+02`.
fn t(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn rule(time: &str, repeat: Repeat) -> When {
    let when = When {
        time: time.parse().unwrap(),
        repeat,
        until: None,
    };
    when.check().unwrap();
    when
}

/// The times after `after`, as they are on the clock in Copenhagen.
fn times(when: &When, after: &str, count: usize) -> Vec<String> {
    let mut at = t(after);
    let mut found = Vec::new();
    while found.len() < count {
        let Some(next) = when.next(at, &zone()) else {
            break;
        };
        let local = next.to_zoned_datetime(zone());
        found.push(local.strftime("%Y-%m-%d %H:%M%:z").to_string());
        at = next;
    }
    found
}

#[test]
fn once() {
    let when = rule("19:30", Repeat::Once("2026-05-01".parse().unwrap()));
    let all = times(&when, "2026-01-01 00:00+01", 3);
    assert_eq!(all, ["2026-05-01 19:30+02:00"]);
    assert_eq!(when.next(t("2026-05-01 19:30+02"), &zone()), None);
}

#[test]
fn daily() {
    let when = rule("08:00", Repeat::Daily);
    assert_eq!(
        times(&when, "2026-12-31 07:59+01", 2),
        ["2026-12-31 08:00+01:00", "2027-01-01 08:00+01:00"]
    );
    // The next one is after the moment, not at it.
    assert_eq!(
        times(&when, "2026-12-31 08:00+01", 1),
        ["2027-01-01 08:00+01:00"]
    );
}

#[test]
fn weekdays_and_weekly() {
    // 1 May 2026 is a Friday.
    let days = BTreeSet::from([Day::Monday, Day::Friday]);
    assert_eq!(
        times(
            &rule("10:00", Repeat::Weekdays(days)),
            "2026-05-01 00:00+02",
            3
        ),
        [
            "2026-05-01 10:00+02:00",
            "2026-05-04 10:00+02:00",
            "2026-05-08 10:00+02:00"
        ]
    );
    assert_eq!(
        times(
            &rule("10:00", Repeat::Weekly(Day::Thursday)),
            "2026-05-01 00:00+02",
            2
        ),
        ["2026-05-07 10:00+02:00", "2026-05-14 10:00+02:00"]
    );
}

#[test]
fn monthly_skips_months_without_the_day() {
    assert_eq!(
        times(
            &rule("12:00", Repeat::Monthly(31)),
            "2026-01-31 13:00+01",
            3
        ),
        [
            "2026-03-31 12:00+02:00",
            "2026-05-31 12:00+02:00",
            "2026-07-31 12:00+02:00"
        ]
    );
}

#[test]
fn yearly_skips_years_without_the_day() {
    let when = rule("12:00", Repeat::Yearly { month: 2, day: 29 });
    // 2100 is no leap year.
    assert_eq!(
        times(&when, "2096-03-01 00:00+01", 2),
        ["2104-02-29 12:00+01:00", "2108-02-29 12:00+01:00"]
    );
    assert_eq!(
        when.missed(t("2000-01-01 00:00+01"), t("2103-01-01 00:00+01"), &zone()),
        Some(t("2096-02-29 12:00+01"))
    );
}

#[test]
fn clocks_go_forward() {
    // On 29 March 2026 the clocks go from 02:00 to 03:00.
    let when = rule("02:30", Repeat::Daily);
    assert_eq!(
        times(&when, "2026-03-28 00:00+01", 3),
        [
            "2026-03-28 02:30+01:00",
            "2026-03-29 03:00+02:00",
            "2026-03-30 02:30+02:00"
        ]
    );
    assert_eq!(
        when.missed(t("2026-03-28 12:00+01"), t("2026-03-29 03:00+02"), &zone()),
        Some(t("2026-03-29 03:00+02"))
    );
    assert_eq!(
        when.missed(t("2026-03-29 03:00+02"), t("2026-03-29 23:00+02"), &zone()),
        None
    );
}

#[test]
fn clocks_go_back() {
    // On 25 October 2026 the clocks go from 03:00 to 02:00.
    let when = rule("02:30", Repeat::Daily);
    assert_eq!(
        times(&when, "2026-10-24 12:00+02", 2),
        ["2026-10-25 02:30+02:00", "2026-10-26 02:30+01:00"]
    );
    // Not again at the second 02:30, or between the two.
    for after in ["2026-10-25 02:15+01", "2026-10-25 02:30+01"] {
        assert_eq!(times(&when, after, 1), ["2026-10-26 02:30+01:00"]);
    }
    assert_eq!(
        when.missed(t("2026-10-25 02:45+02"), t("2026-10-25 04:00+01"), &zone()),
        None
    );
}

#[test]
fn last_date() {
    let mut when = rule("20:00", Repeat::Daily);
    when.until = Some("2026-06-02".parse().unwrap());
    assert_eq!(
        times(&when, "2026-06-01 00:00+02", 5),
        ["2026-06-01 20:00+02:00", "2026-06-02 20:00+02:00"]
    );
    assert_eq!(
        when.missed(t("2026-01-01 00:00+01"), t("2030-01-01 00:00+01"), &zone()),
        Some(t("2026-06-02 20:00+02"))
    );
}

#[test]
fn missed() {
    let when = rule("20:00", Repeat::Daily);
    let missed = |from, to| when.missed(t(from), t(to), &zone());
    // The latest only.
    assert_eq!(
        missed("2026-06-01 00:00+02", "2026-06-05 12:00+02"),
        Some(t("2026-06-04 20:00+02"))
    );
    // `from` is not counted, `to` is.
    assert_eq!(missed("2026-06-04 20:00+02", "2026-06-05 19:59+02"), None);
    assert_eq!(
        missed("2026-06-04 20:00+02", "2026-06-05 20:00+02"),
        Some(t("2026-06-05 20:00+02"))
    );
    // A clock that was set back.
    assert_eq!(missed("2026-06-05 00:00+02", "2026-06-01 00:00+02"), None);
    // Centuries are no more work than a day.
    assert_eq!(
        missed("0001-01-02 00:00Z", "9999-06-01 00:00Z"),
        Some(t("9999-05-31 20:00+02"))
    );
}

#[test]
fn kept_and_checked() {
    let text =
        r#"{"time":"19:30:00","repeat":{"weekdays":["monday","friday"]},"until":"2027-01-01"}"#;
    let when: When = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_string(&when).unwrap(), text);
    for repeat in [
        Repeat::Once("2026-05-01".parse().unwrap()),
        Repeat::Daily,
        Repeat::Weekly(Day::Sunday),
        Repeat::Monthly(1),
        Repeat::Yearly { month: 12, day: 24 },
    ] {
        let when = rule("00:00", repeat);
        let text = serde_json::to_string(&when).unwrap();
        assert_eq!(serde_json::from_str::<When>(&text).unwrap(), when);
    }
    for repeat in [
        Repeat::Weekdays(BTreeSet::new()),
        Repeat::Monthly(0),
        Repeat::Monthly(32),
        Repeat::Yearly { month: 2, day: 30 },
        Repeat::Yearly { month: 13, day: 1 },
    ] {
        let mut when = rule("00:00", Repeat::Daily);
        when.repeat = repeat;
        assert!(when.check().is_err(), "{when:?}");
    }
    let mut when = rule("00:00", Repeat::Once("2026-05-01".parse().unwrap()));
    when.until = Some("2026-06-01".parse().unwrap());
    assert!(when.check().is_err());
}
