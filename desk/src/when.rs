//! When something is to happen: once, or again and again, at a time of day.
//!
//! The times are those of a time zone, normally that of the computer
//! ([`TimeZone::system`]). Nothing here reads the clock or the zone of the
//! computer: the caller gives the moments and the zone.
//!
//! A time that does not exist on the night the clocks go forward is the moment
//! they have gone forward. A time that comes twice is the first of the two. A
//! day that a month or a year does not have is skipped.

use std::collections::BTreeSet;

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::{AmbiguousOffset, TimeZone};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    fn of(date: Date) -> Day {
        use Day::*;
        let days = [
            Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday,
        ];
        days[date.weekday().to_monday_zero_offset() as usize]
    }
}

/// On which days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Repeat {
    /// One day only.
    Once(Date),
    Daily,
    /// The chosen days of each week.
    Weekdays(BTreeSet<Day>),
    /// One day of each week.
    Weekly(Day),
    /// The day of each month with this number, 1 to 31.
    Monthly(u8),
    /// The same day of each year.
    Yearly {
        month: u8,
        day: u8,
    },
}

/// A rule for when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// The time of day.
    pub time: Time,
    pub repeat: Repeat,
    /// The last day, itself included. Not for [`Repeat::Once`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Date>,
}

impl When {
    /// Whether the rule can be kept.
    pub fn check(&self) -> Result<(), String> {
        let wrong = |why: &str| Err(why.to_string());
        match &self.repeat {
            Repeat::Once(_) if self.until.is_some() => wrong("what happens once has no last date"),
            Repeat::Weekdays(days) if days.is_empty() => wrong("choose at least one weekday"),
            Repeat::Monthly(day) if !(1..=31).contains(day) => {
                wrong("the day of the month is 1 to 31")
            }
            // 2000 is a leap year, so it has every day that any year has.
            Repeat::Yearly { month, day } if date(2000, i16::from(*month), *day).is_none() => {
                wrong("no year has that day")
            }
            _ => Ok(()),
        }
    }

    /// The first time after `after`, or none if there is no more.
    pub fn next(&self, after: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        // Two days early: a time that the clocks skip can end up on a later day.
        let mut from = shift(zone.to_datetime(after).date(), -2);
        loop {
            let date = self.first_day(from)?;
            if self.until.is_some_and(|until| date > until) {
                return None;
            }
            let at = self.at(date, zone)?;
            if at > after {
                return Some(at);
            }
            from = date.tomorrow().ok()?;
        }
    }

    /// The latest time that is after `from` and not after `to`: what was missed
    /// if nothing ran between the two. Earlier ones are not given.
    pub fn missed(&self, from: Timestamp, to: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        let mut back = shift(zone.to_datetime(to).date(), 2);
        if let Some(until) = self.until {
            back = back.min(until);
        }
        loop {
            let date = self.last_day(back)?;
            // A time out of range is after every `to`.
            if let Some(at) = self.at(date, zone) {
                if at <= from {
                    return None;
                }
                if at <= to {
                    return Some(at);
                }
            }
            back = date.yesterday().ok()?;
        }
    }

    /// The moment of the time of day on a date.
    fn at(&self, date: Date, zone: &TimeZone) -> Option<Timestamp> {
        moment(date.to_datetime(self.time), zone)
    }

    /// The first day of the rule that is `from` or later, `until` not counted.
    fn first_day(&self, from: Date) -> Option<Date> {
        self.near(from, 1)
    }

    /// The last day of the rule that is `from` or earlier, `until` not counted.
    fn last_day(&self, from: Date) -> Option<Date> {
        self.near(from, -1)
    }

    /// The day of the rule nearest to `from` in the direction of `step`, which
    /// is 1 or -1. It looks at no more than a few days, months or years.
    fn near(&self, from: Date, step: i16) -> Option<Date> {
        let ok = |date: &Date| {
            if step > 0 {
                *date >= from
            } else {
                *date <= from
            }
        };
        // A week, from `from` on.
        let week = || (0..7).map(|i| shift(from, i * step));
        match &self.repeat {
            Repeat::Once(date) => Some(*date).filter(ok),
            Repeat::Daily => Some(from),
            Repeat::Weekdays(days) => week().find(|date| days.contains(&Day::of(*date))),
            Repeat::Weekly(day) => week().find(|date| Day::of(*date) == *day),
            Repeat::Monthly(day) => (0..=12)
                .filter_map(|i| {
                    let months = i32::from(from.year()) * 12 + i32::from(from.month() - 1);
                    let months = months + i32::from(i * step);
                    let year = i16::try_from(months.div_euclid(12)).ok()?;
                    date(year, months.rem_euclid(12) as i16 + 1, *day)
                })
                .find(ok),
            // Eight years: 29 February is not in 2100.
            Repeat::Yearly { month, day } => (0..=8)
                .filter_map(|i| {
                    let year = from.year().checked_add(i * step)?;
                    date(year, i16::from(*month), *day)
                })
                .find(ok),
        }
    }
}

/// The moment of a time on the clock, by the rules above for the nights when
/// the clocks are changed.
pub(crate) fn moment(local: DateTime, zone: &TimeZone) -> Option<Timestamp> {
    let found = zone.to_ambiguous_timestamp(local);
    if let AmbiguousOffset::Gap { after, .. } = found.offset() {
        // With the offset from after the gap this is a moment before it.
        let before = after.to_timestamp(local).ok()?;
        return Some(zone.following(before).next()?.timestamp());
    }
    found.compatible().ok()
}

/// The date, if there is such a date.
fn date(year: i16, month: i16, day: u8) -> Option<Date> {
    Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()
}

/// The date some days later, or earlier. At the ends of the calendar it stays
/// at the end.
fn shift(mut date: Date, days: i16) -> Date {
    for _ in 0..days.unsigned_abs() {
        let next = if days > 0 {
            date.tomorrow()
        } else {
            date.yesterday()
        };
        date = next.unwrap_or(date);
    }
    date
}
