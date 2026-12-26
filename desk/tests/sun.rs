//! The reference times are not from `sun.rs`. They were worked out with another
//! method: the low-precision position of the sun of the Astronomical Almanac
//! (as the US Naval Observatory gives it), sidereal time, and halving the time
//! until the sun is 0.833 degrees below the horizon. For Copenhagen they agree
//! to a few minutes or better with published times as remembered; no published
//! table was fetched.

use lumora_desk::sun::{sun_day, Date, Event, Place, SunDay, SunError, MAX_OFFSET};

const COPENHAGEN: Place = Place {
    latitude: 55.6761,
    longitude: 12.5683,
};
const LONGYEARBYEN: Place = Place {
    latitude: 78.2232,
    longitude: 15.6267,
};

fn date(year: i32, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// 2026-01-01 00:00 UTC.
const NEW_YEAR: i64 = 1_767_225_600;

/// A moment in 2026, by the day of the year from 1.
fn utc(day_of_year: i64, hour: i64, minute: i64) -> i64 {
    NEW_YEAR + (day_of_year - 1) * 86_400 + hour * 3_600 + minute * 60
}

fn near(event: Event, expected: i64) {
    match event {
        Event::At(at) => assert!(
            (at - expected).abs() <= 180,
            "{} s from the reference",
            at - expected
        ),
        other => panic!("{other:?}"),
    }
}

fn at(event: Event) -> i64 {
    match event {
        Event::At(at) => at,
        other => panic!("{other:?}"),
    }
}

#[test]
fn copenhagen_at_the_solstices_and_an_equinox() {
    for (month, day, of_year, rise, set) in [
        (3, 20, 79, (5, 12), (17, 23)),
        (6, 21, 172, (2, 25), (19, 58)),
        (12, 21, 355, (7, 37), (14, 38)),
    ] {
        let found = sun_day(date(2026, month, day), COPENHAGEN).unwrap();
        near(found.sunrise, utc(of_year, rise.0, rise.1));
        near(found.sunset, utc(of_year, set.0, set.1));
    }
}

#[test]
fn the_date_is_the_one_at_the_place() {
    // Sunrise in Tokyo is on the date before in UTC, sunset in Los Angeles on
    // the date after.
    let tokyo = Place {
        latitude: 35.68,
        longitude: 139.69,
    };
    let found = sun_day(date(2026, 6, 21), tokyo).unwrap();
    near(found.sunrise, utc(171, 19, 26));
    near(found.sunset, utc(172, 10, 0));
    let los_angeles = Place {
        latitude: 34.05,
        longitude: -118.24,
    };
    let found = sun_day(date(2026, 6, 21), los_angeles).unwrap();
    near(found.sunrise, utc(172, 12, 42));
    near(found.sunset, utc(173, 3, 8));
}

#[test]
fn on_both_sides_of_the_date_line() {
    let on = |longitude| {
        let place = Place {
            latitude: 0.0,
            longitude,
        };
        sun_day(date(2026, 3, 20), place).unwrap()
    };
    // One meridian, a day apart.
    let apart = at(on(-180.0).sunrise) - at(on(180.0).sunrise);
    assert!((apart - 86_400).abs() < 60, "{apart}");
    for longitude in [-180.0, -179.9, 179.9, 180.0] {
        let found = on(longitude);
        let length = at(found.sunset) - at(found.sunrise);
        assert!((length - 43_600).abs() < 200, "{length}");
    }
}

#[test]
fn polar_day_and_night() {
    let both = |event| SunDay {
        sunrise: event,
        sunset: event,
    };
    let on = |month, place| sun_day(date(2026, month, 21), place).unwrap();
    assert_eq!(on(6, LONGYEARBYEN), both(Event::StaysUp));
    assert_eq!(on(12, LONGYEARBYEN), both(Event::StaysDown));
    for (latitude, june, december) in [
        (90.0, Event::StaysUp, Event::StaysDown),
        (-90.0, Event::StaysDown, Event::StaysUp),
    ] {
        let pole = Place {
            latitude,
            longitude: 0.0,
        };
        assert_eq!(on(6, pole), both(june));
        assert_eq!(on(12, pole), both(december));
    }
}

#[test]
fn offsets() {
    let event = Event::At(1_000_000);
    assert_eq!(event.offset(0), Ok(event));
    assert_eq!(event.offset(-1_800), Ok(Event::At(998_200)));
    assert_eq!(event.offset(MAX_OFFSET), Ok(Event::At(1_043_200)));
    assert_eq!(event.offset(-MAX_OFFSET), Ok(Event::At(956_800)));
    assert_eq!(Event::StaysUp.offset(60), Ok(Event::StaysUp));
    assert_eq!(Event::StaysDown.offset(-60), Ok(Event::StaysDown));
    for seconds in [MAX_OFFSET + 1, -MAX_OFFSET - 1, i64::MIN, i64::MAX] {
        assert_eq!(event.offset(seconds), Err(SunError::Offset));
    }
}

#[test]
fn what_is_not_taken() {
    let on = |date| sun_day(date, COPENHAGEN).map(|_| ());
    for wrong in [
        date(2026, 0, 1),
        date(2026, 13, 1),
        date(2026, 1, 0),
        date(2026, 4, 31),
        date(2026, 2, 29),
        date(2100, 2, 29),
        date(1899, 12, 31),
        date(2101, 1, 1),
        date(i32::MIN, 1, 1),
    ] {
        assert_eq!(on(wrong), Err(SunError::Date), "{wrong:?}");
    }
    for right in [date(1900, 1, 1), date(2000, 2, 29), date(2100, 12, 31)] {
        assert_eq!(on(right), Ok(()), "{right:?}");
    }
    let day = date(2026, 6, 21);
    for wrong in [90.1, -90.1, f64::NAN, f64::INFINITY] {
        let place = Place {
            latitude: wrong,
            ..COPENHAGEN
        };
        assert_eq!(sun_day(day, place), Err(SunError::Latitude));
    }
    for wrong in [180.1, -180.1, f64::NAN, f64::NEG_INFINITY] {
        let place = Place {
            longitude: wrong,
            ..COPENHAGEN
        };
        assert_eq!(sun_day(day, place), Err(SunError::Longitude));
    }
}
