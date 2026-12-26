//! The calendar: a command at a time of day or by the sun. The show keeps the
//! entries as [`crate::objects::Objects`], with the place that sun times are for
//! and one switch for all of the calendar.
//!
//! Nothing here runs an entry.
//!
//! In commands, when an entry is for is written as
//! `at TIME|sunrise|sunset [OFFSET] REPEAT [until DATE] [skip|catch up]`, see
//! [`read_timing`] and [`timing_words`].

use std::fmt::Write as _;

use jiff::civil::{Date, Time};
use serde::{Deserialize, Serialize};

use crate::keys::{self, Line};
use crate::sun::{self, MAX_OFFSET};
use crate::when::{Day, Repeat, When};

/// The most entries in a show.
pub const MAX_ENTRIES: usize = 500;

/// For [`crate::show::Show`].
/// [`crate::show::Show::set_calendar_place`] lets in no number that differs
/// from itself.
impl Eq for sun::Place {}

/// Which of the two times of the sun.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SunEvent {
    Sunrise,
    Sunset,
}

/// A time by the sun, at the place of the show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SunTime {
    pub event: SunEvent,
    /// Seconds after it, or before it if negative.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: i64,
    /// On which days. A date is the day of the sun at the place, see
    /// [`crate::sun`], and the offset does not change which day it is.
    pub repeat: Repeat,
    /// The last day, itself included. Not for [`Repeat::Once`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Date>,
}

fn is_zero(offset: &i64) -> bool {
    *offset == 0
}

/// When an entry is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Timing {
    /// A time of day.
    Clock(When),
    Sun(SunTime),
}

impl Timing {
    /// Whether the rule can be kept.
    pub fn check(&self) -> Result<(), String> {
        let sun = match self {
            Timing::Clock(when) => return when.check(),
            Timing::Sun(sun) => sun,
        };
        // The days follow the rules of a time of day.
        let days = When {
            time: Time::midnight(),
            repeat: sun.repeat.clone(),
            until: sun.until,
        };
        days.check()?;
        if !(-MAX_OFFSET..=MAX_OFFSET).contains(&sun.offset) {
            return Err(sun::SunError::Offset.to_string());
        }
        let known = |date: Date| (1900..=2100).contains(&date.year());
        let once = matches!(sun.repeat, Repeat::Once(date) if !known(date));
        if once || sun.until.is_some_and(|date| !known(date)) {
            return Err(sun::SunError::Date.to_string());
        }
        Ok(())
    }
}

/// What to do with a time that passed while nothing ran.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missed {
    #[default]
    Skip,
    CatchUp,
}

fn is_skip(missed: &Missed) -> bool {
    *missed == Missed::Skip
}

fn yes() -> bool {
    true
}

fn is_yes(on: &bool) -> bool {
    *on
}

/// What an entry of the calendar holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub when: Timing,
    /// The things in it are kept by id, as for a key.
    pub command: Line,
    #[serde(default, skip_serializing_if = "is_skip")]
    pub missed: Missed,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub on: bool,
}

/// Whether an entry can be kept. A command for something that is not in the
/// show is no fault, as it can be deleted after the entry was made. Which
/// commands an entry may run is not looked at here.
pub fn check(entry: &Entry) -> Result<(), String> {
    entry.when.check()?;
    match keys::fits(&entry.command) {
        true => Ok(()),
        false => Err("the command is empty or too long".into()),
    }
}

/// The error for more than [`MAX_ENTRIES`].
pub(crate) fn too_many() -> String {
    format!("a show has at most {MAX_ENTRIES} calendar entries")
}

/// How the words after `calendar` say when. Also in `help`.
pub const WHEN: &str = "at TIME|sunrise|sunset [OFFSET] once DATE|daily|weekdays DAY,DAY|weekly DAY|monthly 1-31|yearly MM-DD [until DATE] [skip|catch up]";

const DAYS: [(&str, Day); 7] = [
    ("monday", Day::Monday),
    ("tuesday", Day::Tuesday),
    ("wednesday", Day::Wednesday),
    ("thursday", Day::Thursday),
    ("friday", Day::Friday),
    ("saturday", Day::Saturday),
    ("sunday", Day::Sunday),
];

/// Read the words of [`WHEN`], from `at` on. What to do with a missed time is
/// nothing if it is not said.
pub fn read_timing(words: &[&str]) -> Result<(Timing, Option<Missed>), String> {
    let wrong = || format!("when is written as {WHEN}");
    let (words, missed) = match words {
        [rest @ .., "catch", "up"] => (rest, Some(Missed::CatchUp)),
        [rest @ .., "skip"] => (rest, Some(Missed::Skip)),
        rest => (rest, None),
    };
    let (words, until) = match words {
        [rest @ .., "until", date] => (rest, Some(read_date(date)?)),
        rest => (rest, None),
    };
    let ["at", at, rest @ ..] = words else {
        return Err(wrong());
    };
    let event = match *at {
        "sunrise" => Some(SunEvent::Sunrise),
        "sunset" => Some(SunEvent::Sunset),
        _ => None,
    };
    let (offset, rest) = match rest {
        [word, rest @ ..] if event.is_some() && word.starts_with(['+', '-']) => {
            (read_offset(word)?, rest)
        }
        rest => (0, rest),
    };
    let day = |word: &str| {
        let short = |name: &str| name == word || name.get(..3) == Some(word);
        let found = DAYS.iter().find(|(name, _)| short(name));
        found
            .map(|d| d.1)
            .ok_or_else(|| format!("{word} is not a day"))
    };
    let repeat = match rest {
        ["once", date] => Repeat::Once(read_date(date)?),
        ["daily"] => Repeat::Daily,
        // Also with spaces after the commas.
        ["weekdays", days @ ..] if !days.is_empty() => {
            let days = days.iter().flat_map(|d| d.split(','));
            let days = days.filter(|d| !d.is_empty()).map(day);
            Repeat::Weekdays(days.collect::<Result<_, _>>()?)
        }
        ["weekly", name] => Repeat::Weekly(day(name)?),
        ["monthly", number] => Repeat::Monthly(number.parse().map_err(|_| wrong())?),
        ["yearly", date] => {
            let parts = date.split_once('-');
            let parts = parts.and_then(|(m, d)| Some((m.parse().ok()?, d.parse().ok()?)));
            let (month, day) = parts.ok_or_else(wrong)?;
            Repeat::Yearly { month, day }
        }
        _ => return Err(wrong()),
    };
    let timing = match event {
        Some(event) => Timing::Sun(SunTime {
            event,
            offset,
            repeat,
            until,
        }),
        None => Timing::Clock(When {
            time: read_time(at)?,
            repeat,
            until,
        }),
    };
    timing.check()?;
    Ok((timing, missed))
}

/// `18:00` or `18:00:30`.
fn read_time(word: &str) -> Result<Time, String> {
    let digits = |p: &str| {
        let fits = (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
        fits.then(|| p.parse::<i8>().ok()).flatten()
    };
    let parts: Option<Vec<i8>> = word.split(':').map(digits).collect();
    let time = match parts.as_deref() {
        Some(&[hour, minute]) => Time::new(hour, minute, 0, 0).ok(),
        Some(&[hour, minute, second]) => Time::new(hour, minute, second, 0).ok(),
        _ => None,
    };
    time.ok_or_else(|| format!("{word} is not a time such as 18:00, sunrise or sunset"))
}

fn read_date(word: &str) -> Result<Date, String> {
    let date = (word.len() == 10).then(|| word.parse().ok()).flatten();
    date.ok_or_else(|| format!("{word} is not a date such as 2027-08-31"))
}

/// `+30m`, `-1h30m` or `+45s`, in seconds.
fn read_offset(word: &str) -> Result<i64, String> {
    let wrong = || format!("{word} is not an offset such as -30m or +1h30m");
    let sign = if word.starts_with('-') { -1 } else { 1 };
    let mut total: i64 = 0;
    let mut number: Option<i64> = None;
    for c in word.chars().skip(1) {
        if let Some(digit) = c.to_digit(10) {
            let more = number.unwrap_or(0).checked_mul(10);
            number = more.and_then(|n| n.checked_add(digit.into()));
            number.ok_or_else(wrong)?;
            continue;
        }
        let unit = match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return Err(wrong()),
        };
        let part = number.take().and_then(|n| n.checked_mul(unit));
        total = part.and_then(|p| total.checked_add(p)).ok_or_else(wrong)?;
    }
    match number.is_none() && word.len() > 1 {
        true => Ok(sign * total),
        false => Err(wrong()),
    }
}

/// When an entry is for, as [`read_timing`] reads it.
pub fn timing_words(timing: &Timing, missed: Missed) -> String {
    // Writing to a string does not fail.
    let mut said = String::from("at ");
    let (repeat, until) = match timing {
        Timing::Clock(when) => {
            let time = when.time;
            let _ = write!(said, "{:02}:{:02}", time.hour(), time.minute());
            if time.second() != 0 {
                let _ = write!(said, ":{:02}", time.second());
            }
            (&when.repeat, when.until)
        }
        Timing::Sun(sun) => {
            said += match sun.event {
                SunEvent::Sunrise => "sunrise",
                SunEvent::Sunset => "sunset",
            };
            if sun.offset != 0 {
                said += if sun.offset < 0 { " -" } else { " +" };
                let all = sun.offset.unsigned_abs();
                for (much, unit) in [(all / 3600, 'h'), (all / 60 % 60, 'm'), (all % 60, 's')] {
                    if much != 0 {
                        let _ = write!(said, "{much}{unit}");
                    }
                }
            }
            (&sun.repeat, sun.until)
        }
    };
    let name = |day: &Day| {
        let found = DAYS.iter().find(|d| d.1 == *day);
        found.map_or("", |d| d.0)
    };
    let _ = match repeat {
        Repeat::Once(date) => write!(said, " once {date}"),
        Repeat::Daily => write!(said, " daily"),
        Repeat::Weekdays(days) => {
            let days: Vec<&str> = days.iter().map(name).collect();
            write!(said, " weekdays {}", days.join(","))
        }
        Repeat::Weekly(day) => write!(said, " weekly {}", name(day)),
        Repeat::Monthly(day) => write!(said, " monthly {day}"),
        Repeat::Yearly { month, day } => write!(said, " yearly {month:02}-{day:02}"),
    };
    if let Some(date) = until {
        let _ = write!(said, " until {date}");
    }
    if missed == Missed::CatchUp {
        said += " catch up";
    }
    said
}
