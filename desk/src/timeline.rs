//! Timelines: commands at times. The show keeps them as
//! [`crate::objects::Objects`].
//!
//! Every time in a timeline is a frame at its own rate, counted as
//! [`Timecode::frame`](crate::timecode::Timecode::frame) counts. Nothing here
//! runs or reads a clock: a [`Player`] is told where its time is, and
//! [`crate::runner::Runner::run_timelines`] runs what it gives.

use std::collections::{BTreeSet, VecDeque};

use lumora_engine::wire::Play;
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

/// The most events that are run in one pass, of all timelines together. The
/// rest run in the next, so that all else gets its turn.
pub(crate) const EVENTS_PER_PASS: usize = 32;

/// Whether a timeline plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// How a timeline is playing. It is not saved.
#[derive(Debug, Clone, Default)]
pub(crate) struct Player {
    pub state: State,
    /// The source that it was started on.
    pub source: TimeSource,
    /// Where it is.
    pub at: u32,
    /// Whether its timecode track had a position that was not lost, when last
    /// looked at.
    pub heard: bool,
    /// The events before this frame are done. Without it, the next position is
    /// a seek, or with `quiet` it is just gone on from.
    pub mark: Option<u32>,
    /// What a seek has done already: it tells what was left out from here.
    pub from: u32,
    /// Go on from where the time is, and leave the cue lists: another computer
    /// has had the light.
    pub quiet: bool,
    /// On Lumora's clock, the time in microseconds at which it was at a frame.
    pub anchor: Option<(i64, u32)>,
    /// The commands of the events that are due.
    pub queue: VecDeque<(u32, Line)>,
    /// The cue lists that it has moved to a cue, or released.
    pub moved: BTreeSet<u64>,
    /// The cue lists whose level it has set.
    pub levelled: BTreeSet<u64>,
    /// Started again after a pause, on a track: what the track has passed by
    /// itself is a jump.
    pub resumed: bool,
}

impl Player {
    pub fn new(state: State, source: TimeSource) -> Player {
        Player {
            state,
            source,
            ..Player::default()
        }
    }

    /// Whether it has something to do as time goes.
    pub fn active(&self) -> bool {
        match self.state {
            State::Playing => true,
            // A seek is also made while it is paused.
            State::Paused => self.mark.is_none() && self.source == TimeSource::Clock,
            State::Stopped => false,
        }
    }

    /// It has given this order to this cue list.
    pub fn ordered(&mut self, list: u64, order: &Play) {
        match order {
            Play::Level(_) => self.levelled.insert(list),
            _ => self.moved.insert(list),
        };
    }

    /// Forget where it was, so that the next position is a seek from there.
    pub fn leave(&mut self) {
        self.from = self.mark.take().unwrap_or(self.from);
        self.queue.clear();
        self.quiet = false;
    }

    /// Where it is on Lumora's clock at `now_us`. It stops at the end of a day.
    pub fn clock(&mut self, rate: Rate, now_us: i64) -> u32 {
        if self.state == State::Playing {
            let (t0, frame) = *self.anchor.get_or_insert((now_us, self.at));
            let (num, den) = rate.per_second();
            let gone = i128::from(now_us.saturating_sub(t0).max(0)) * i128::from(num)
                / (i128::from(den) * 1_000_000);
            let last = i128::from(rate.day() - 1);
            self.at = (i128::from(frame) + gone).min(last) as u32;
        }
        self.at
    }

    /// The time is at frame `to`. Events that it has passed are put in the
    /// queue. Gives from where and to where it has jumped, if it has and
    /// `may_jump`: the cue lists are then to be set.
    ///
    /// A jump is more than two seconds forwards, or more than a quarter of a
    /// second back. A smaller step back is waited out.
    pub fn advance(&mut self, timeline: &Timeline, to: u32, may_jump: bool) -> Option<(u32, u32)> {
        let day = timeline.rate.day();
        let second = timeline.rate.numbers();
        let way = |from: u32, to: u32| (to + day - from % day) % day;
        self.at = to;
        let mut jumped = None;
        let mark = match self.mark {
            Some(mark) => mark,
            None if self.quiet => to,
            None if may_jump => {
                let from = if self.from <= to { self.from } else { 0 };
                jumped = Some((from, to));
                to
            }
            None => return None,
        };
        (self.mark, self.quiet) = (Some(mark), false);
        if self.state != State::Playing {
            return jumped;
        }
        let next = (to + 1) % day;
        let mut mark = mark;
        if self.resumed {
            // Where it stood, or hardly moved: nothing is done again.
            if way(next, mark) <= second / 4 {
                self.resumed = false;
                return jumped;
            }
            if !may_jump {
                return jumped;
            }
            self.resumed = false;
            if mark != next && jumped.is_none() {
                self.queue.clear();
                jumped = Some((if mark <= to { mark } else { 0 }, to));
                mark = to;
            }
        }
        if way(mark, next) > 2 * second {
            if way(next, mark) <= second / 4 || !may_jump {
                return jumped;
            }
            self.queue.clear();
            jumped = Some((if mark <= to { mark } else { 0 }, to));
            mark = to;
        }
        let span = way(mark, next);
        let mut due: Vec<(u32, &Event)> = timeline
            .events
            .iter()
            .map(|e| (way(mark, e.at), e))
            .filter(|(into, _)| *into < span)
            .collect();
        due.sort_by_key(|(into, _)| *into);
        let room = MAX_EVENTS.saturating_sub(self.queue.len());
        let due = due.into_iter().take(room);
        self.queue
            .extend(due.map(|(_, e)| (e.at, e.command.clone())));
        self.mark = Some(next);
        jumped
    }
}

/// What a person does while a timeline records. It is put into the timeline
/// when the recording ends, so that nothing of it runs in the same pass, and
/// Undo takes it back as one step.
#[derive(Debug, Clone)]
pub(crate) struct Pass {
    /// The id of the timeline.
    pub id: String,
    pub events: Vec<Event>,
    /// Who started it, for the history and Undo.
    pub made: crate::history::Made,
}

/// The step of a quantize, in frames at `rate`: `count` of `unit`, which is
/// `frames`, `seconds` or `beats` at `tempo`, in beats per minute.
pub(crate) fn grid(rate: Rate, count: &str, unit: &str, tempo: f64) -> Result<f64, String> {
    let wrong = || format!("{count} is not a number of {unit}");
    let count: f64 = count.parse().map_err(|_| wrong())?;
    let (num, den) = rate.per_second();
    let second = f64::from(num) / f64::from(den);
    let step = match unit {
        "frames" if count.fract() == 0.0 => count,
        "seconds" => count * second,
        "beats" => count * second * 60.0 / tempo,
        _ => return Err(wrong()),
    };
    match step >= 1.0 && step < f64::from(rate.day()) {
        true => Ok(step),
        false => Err("a step is a frame or more, and less than a day".into()),
    }
}

impl Timeline {
    /// Move each event to the nearest step from time 0, and give how many
    /// moved. Those that come to the same time stay in their order.
    pub(crate) fn quantize(&mut self, step: f64) -> usize {
        let last = f64::from(self.rate.day() - 1);
        let mut moved = 0;
        for event in &mut self.events {
            let at = (f64::from(event.at) / step).round() * step;
            let at = at.round().min(last) as u32;
            moved += usize::from(at != event.at);
            event.at = at;
        }
        self.sort();
        moved
    }
}

/// The error for more than [`MAX_TIMELINES`].
pub(crate) fn too_many() -> String {
    format!("a show has at most {MAX_TIMELINES} timelines")
}
