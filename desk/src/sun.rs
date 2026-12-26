//! Sunrise and sunset at a place on a date, worked out here, without a table or
//! a service.
//!
//! The formula is the one of the NOAA Solar Calculator (NOAA Global Monitoring
//! Laboratory, "Solar Calculation Details",
//! <https://gml.noaa.gov/grad/solcalc/calcdetails.html>), which takes it from
//! Jean Meeus, *Astronomical Algorithms*. Sunrise and sunset are when the middle
//! of the sun is 0.833 degrees below a flat horizon: half the sun's width and
//! the usual bending of the light. Hills, height above the sea and the weather
//! are not counted, and towards the poles a small error in the height of the sun
//! is a large one in the time.
//!
//! **What a date means.** It is the day of the sun *at the place*: the events
//! are those around the solar noon that is nearest to 12:00 of that date by
//! local mean time, which is UTC plus four minutes for each degree east. So a
//! moment in UTC can be on the date before or after (sunrise in Tokyo, sunset in
//! Los Angeles). The clocks of a country are not used. Longitudes 180 and -180
//! are one meridian but give dates that are a day apart, and where the clocks
//! are far from the sun (Samoa keeps UTC+13 at 172 west) the caller's date is
//! the one before theirs.

/// The height of the middle of the sun at sunrise and sunset, in degrees.
const HORIZON: f64 = -0.833;
/// The largest offset, in seconds, to either side.
pub const MAX_OFFSET: i64 = 12 * 60 * 60;

/// A day of the Gregorian calendar, in the years 1900 to 2100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    /// From 1.
    pub month: u8,
    /// From 1.
    pub day: u8,
}

/// A place on the earth, in degrees. North and east are positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// From -90 to 90.
    pub latitude: f64,
    /// From -180 to 180.
    pub longitude: f64,
}

/// Sunrise or sunset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// In whole seconds since 1970-01-01 00:00 UTC, without leap seconds.
    At(i64),
    /// There is none, as the sun stays up.
    StaysUp,
    /// There is none, as the sun stays down.
    StaysDown,
}

/// The two of a day. Near the start and the end of a polar day or night there
/// can be one without the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SunDay {
    pub sunrise: Event,
    pub sunset: Event,
}

/// What was wrong with what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SunError {
    Date,
    Latitude,
    Longitude,
    Offset,
}

impl std::fmt::Display for SunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SunError::Date => "not a date from 1900 to 2100",
            SunError::Latitude => "the latitude is not from -90 to 90",
            SunError::Longitude => "the longitude is not from -180 to 180",
            SunError::Offset => "the offset is more than 12 hours",
        })
    }
}

impl std::error::Error for SunError {}

impl Event {
    /// This many seconds later, or earlier if negative, by at most
    /// [`MAX_OFFSET`]. Where there is no event, there is none after the offset.
    pub fn offset(self, seconds: i64) -> Result<Event, SunError> {
        if !(-MAX_OFFSET..=MAX_OFFSET).contains(&seconds) {
            return Err(SunError::Offset);
        }
        Ok(match self {
            Event::At(at) => Event::At(at + seconds),
            none => none,
        })
    }
}

/// Sunrise and sunset at `place` on `date`.
pub fn sun_day(date: Date, place: Place) -> Result<SunDay, SunError> {
    let days = days_since_epoch(date).ok_or(SunError::Date)?;
    if !(-90.0..=90.0).contains(&place.latitude) {
        return Err(SunError::Latitude);
    }
    if !(-180.0..=180.0).contains(&place.longitude) {
        return Err(SunError::Longitude);
    }
    Ok(SunDay {
        sunrise: event(days, place, -1.0),
        sunset: event(days, place, 1.0),
    })
}

/// Sunrise for a `side` of -1, sunset for 1.
fn event(days: i64, place: Place, side: f64) -> Event {
    let midnight = days as f64 * 86_400.0;
    // Mean noon at the place, then six hours to the side of it.
    let mean_noon = midnight + 43_200.0 - place.longitude * 240.0;
    let mut at = mean_noon + side * 21_600.0;
    let latitude = place.latitude.to_radians();
    let mut cos_hour = 0.0;
    // The sun moves while we look for it, so work it out again at each answer.
    for _ in 0..10 {
        let (declination, equation) = sun_at(at);
        cos_hour = (HORIZON.to_radians().sin() - latitude.sin() * declination.sin())
            / (latitude.cos() * declination.cos());
        // Without an event this goes to noon or midnight, where it is decided.
        let hour = cos_hour.clamp(-1.0, 1.0).acos().to_degrees();
        at = mean_noon - equation + side * hour * 240.0;
    }
    if cos_hour > 1.0 {
        Event::StaysDown
    } else if cos_hour < -1.0 {
        Event::StaysUp
    } else {
        Event::At(at.round() as i64)
    }
}

/// The declination of the sun in radians and the equation of time in seconds,
/// at a moment in seconds since the epoch.
fn sun_at(at: f64) -> (f64, f64) {
    // Julian centuries from 2000-01-01 12:00.
    let t = (at / 86_400.0 + 2_440_587.5 - 2_451_545.0) / 36_525.0;
    let mean_longitude = (280.46646 + t * (36_000.769_83 + t * 0.000_303_2))
        .rem_euclid(360.0)
        .to_radians();
    let anomaly = (357.52911 + t * (35_999.050_29 - 0.000_153_7 * t)).to_radians();
    let eccentricity = 0.016_708_634 - t * (0.000_042_037 + 0.000_000_126_7 * t);
    let centre = anomaly.sin() * (1.914_602 - t * (0.004_817 + 0.000_014 * t))
        + (2.0 * anomaly).sin() * (0.019_993 - 0.000_101 * t)
        + (3.0 * anomaly).sin() * 0.000_289;
    let node = (125.04 - 1_934.136 * t).to_radians();
    let longitude =
        (mean_longitude.to_degrees() + centre - 0.005_69 - 0.004_78 * node.sin()).to_radians();
    let seconds = 21.448 - t * (46.815 + t * (0.000_59 - t * 0.001_813));
    let obliquity = (23.0 + (26.0 + seconds / 60.0) / 60.0 + 0.002_56 * node.cos()).to_radians();
    let declination = (obliquity.sin() * longitude.sin()).asin();
    let y = (obliquity / 2.0).tan().powi(2);
    let equation = y * (2.0 * mean_longitude).sin() - 2.0 * eccentricity * anomaly.sin()
        + 4.0 * eccentricity * y * anomaly.sin() * (2.0 * mean_longitude).cos()
        - 0.5 * y * y * (4.0 * mean_longitude).sin()
        - 1.25 * eccentricity * eccentricity * (2.0 * anomaly).sin();
    // Radians of the earth's turn to seconds of time.
    (declination, equation.to_degrees() * 240.0)
}

/// Days from 1970-01-01, or nothing for what is not a date we take.
fn days_since_epoch(date: Date) -> Option<i64> {
    let Date { year, month, day } = date;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1900..=2100).contains(&year) || !(1..=length).contains(&day) {
        return None;
    }
    // Howard Hinnant, "chrono-Compatible Low-Level Date Algorithms",
    // days_from_civil: count years from March, so the leap day is last.
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((i64::from(month) + 9) % 12) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}
