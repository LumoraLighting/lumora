//! The calendar: a command at a time of day or by the sun. The show keeps the
//! entries as [`crate::objects::Objects`], with the place that sun times are for
//! and one switch for all of the calendar.
//!
//! Nothing here runs an entry.

use jiff::civil::{Date, Time};
use serde::{Deserialize, Serialize};

use crate::keys::{self, Line};
use crate::sun::{self, MAX_OFFSET};
use crate::when::{Repeat, When};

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
