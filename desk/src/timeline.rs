//! Timelines: commands at times. The show keeps them as
//! [`crate::objects::Objects`].
//!
//! Every time in a timeline is a frame at its own rate, counted as
//! [`Timecode::frame`](crate::timecode::Timecode::frame) counts. Nothing here
//! runs or reads a clock.

use serde::{Deserialize, Serialize};

use crate::keys::{self, Line};
use crate::timecode::Rate;
use crate::tracks::MAX_TRACKS;

/// The most timelines in a show.
pub const MAX_TIMELINES: usize = 100;
/// The most events in a timeline.
pub const MAX_EVENTS: usize = 1000;
/// The most markers in a timeline.
pub const MAX_MARKERS: usize = 200;
/// The longest name of a marker.
pub const MAX_MARKER_NAME: usize = 60;

/// Where a timeline gets its time from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum TimeSource {
    /// Lumora's own clock.
    #[default]
    Clock,
    /// The timecode track with this number, see [`crate::tracks`].
    Track(u8),
}

/// One command at one time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub at: u32,
    /// Of the kind that a calendar entry may run. The things in it are kept by
    /// id, as for a key.
    pub command: Line,
}

/// A name at a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub at: u32,
    pub name: String,
}

/// What a timeline holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    /// In a file, its [`Rate::name`].
    #[serde(with = "rate_name")]
    pub rate: Rate,
    /// Frames added to the time of the source, or taken from it if negative.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: i64,
    #[serde(default, skip_serializing_if = "is_clock")]
    pub source: TimeSource,
    /// In the order of their times.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<Event>,
    /// In the order of their times.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
}

fn is_zero(offset: &i64) -> bool {
    *offset == 0
}

fn is_clock(source: &TimeSource) -> bool {
    *source == TimeSource::Clock
}

mod rate_name {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    use crate::timecode::Rate;

    pub fn serialize<S: Serializer>(rate: &Rate, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(rate.name())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Rate, D::Error> {
        let name = String::deserialize(from)?;
        Rate::named(&name).ok_or_else(|| D::Error::custom(format!("{name} is not a frame rate")))
    }
}

impl Timeline {
    /// An empty one on Lumora's clock.
    pub fn new(rate: Rate) -> Timeline {
        Timeline {
            rate,
            offset: 0,
            source: TimeSource::Clock,
            events: Vec::new(),
            markers: Vec::new(),
        }
    }

    /// Put events and markers in the order of their times. Those at the same
    /// time stay as they were.
    pub fn sort(&mut self) {
        self.events.sort_by_key(|e| e.at);
        self.markers.sort_by_key(|m| m.at);
    }

    /// Whether it can be kept. As for a calendar entry, a command for something
    /// that is not in the show is no fault.
    pub fn check(&self) -> Result<(), String> {
        let day = self.rate.day();
        if self.offset.unsigned_abs() >= u64::from(day) {
            return Err("the offset is less than a day".into());
        }
        if let TimeSource::Track(number) = self.source {
            if !(1..=MAX_TRACKS).contains(&number) {
                return Err(format!("timecode tracks are 1 to {MAX_TRACKS}"));
            }
        }
        if self.events.len() > MAX_EVENTS {
            return Err(format!("a timeline has at most {MAX_EVENTS} events"));
        }
        if self.markers.len() > MAX_MARKERS {
            return Err(format!("a timeline has at most {MAX_MARKERS} markers"));
        }
        let events = self.events.iter().map(|e| e.at);
        let markers = self.markers.iter().map(|m| m.at);
        if events.clone().chain(markers.clone()).any(|at| at >= day) {
            return Err("a time is less than a day".into());
        }
        if !events.is_sorted() || !markers.is_sorted() {
            return Err("events and markers are in the order of their times".into());
        }
        if !self.events.iter().all(|e| keys::fits(&e.command)) {
            return Err("the command is empty or too long".into());
        }
        let wrong = |name: &str| {
            name.trim().is_empty()
                || name.chars().count() > MAX_MARKER_NAME
                || name.chars().any(char::is_control)
        };
        if self.markers.iter().any(|m| wrong(&m.name)) {
            return Err(format!(
                "a marker's name has 1 to {MAX_MARKER_NAME} characters"
            ));
        }
        Ok(())
    }
}

/// The error for more than [`MAX_TIMELINES`].
pub(crate) fn too_many() -> String {
    format!("a show has at most {MAX_TIMELINES} timelines")
}
