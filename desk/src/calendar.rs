//! The calendar: a command at a time of day or by the sun. The show keeps the
//! entries as [`crate::objects::Objects`], with the place that sun times are for
//! and one switch for all of the calendar.
//!
//! Which entries are due is worked out here, from the moment that the caller
//! gives, see [`Memory`]; [`crate::runner::Runner::run_calendar`] runs them.
//! Nothing here reads the clock.
//!
//! In commands, when an entry is for is written as
//! `at TIME|sunrise|sunset [OFFSET] REPEAT [until DATE] [skip|catch up]`, see
//! [`read_timing`] and [`timing_words`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::ics;
use crate::keys::{self, Line};
use crate::objects::Objects;
use crate::outside;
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

impl Timing {
    /// The latest time that is after `from` and not after `to`. A time by the
    /// sun needs the place.
    pub fn latest(
        &self,
        from: Timestamp,
        to: Timestamp,
        zone: &TimeZone,
        place: Option<sun::Place>,
    ) -> Option<Timestamp> {
        let sun = match self {
            Timing::Clock(when) => return when.missed(from, to, zone),
            Timing::Sun(sun) => sun,
        };
        let place = place?;
        // The dates of the rule, each as its midnight in UTC.
        let days = When {
            time: Time::midnight(),
            repeat: sun.repeat.clone(),
            until: sun.until,
        };
        // A time of the sun is less than three days from that of its date.
        let around = SignedDuration::from_hours(3 * 24);
        let first = from.checked_sub(around).ok()?;
        let mut last = to.checked_add(around).ok()?;
        loop {
            let midnight = days.missed(first, last, &TimeZone::UTC)?;
            let date = TimeZone::UTC.to_datetime(midnight).date();
            let date = sun::Date {
                year: date.year().into(),
                month: date.month().unsigned_abs(),
                day: date.day().unsigned_abs(),
            };
            let event = sun::sun_day(date, place).ok().and_then(|day| {
                let event = match sun.event {
                    SunEvent::Sunrise => day.sunrise,
                    SunEvent::Sunset => day.sunset,
                };
                event.offset(sun.offset).ok()
            });
            if let Some(sun::Event::At(at)) = event {
                let at = Timestamp::from_second(at).ok()?;
                if at <= from {
                    return None;
                }
                if at <= to {
                    return Some(at);
                }
            }
            last = midnight.checked_sub(SignedDuration::from_secs(1)).ok()?;
        }
    }
}

impl Timing {
    /// The first time after `after`, or none if there is no more. A time by the
    /// sun needs the place.
    pub fn next(
        &self,
        after: Timestamp,
        zone: &TimeZone,
        place: Option<sun::Place>,
    ) -> Option<Timestamp> {
        let sun = match self {
            Timing::Clock(when) => return when.next(after, zone),
            Timing::Sun(sun) => sun,
        };
        let place = place?;
        let days = When {
            time: Time::midnight(),
            repeat: sun.repeat.clone(),
            until: sun.until,
        };
        // As in `latest`.
        let around = SignedDuration::from_hours(3 * 24);
        let mut from = after.checked_sub(around).ok()?;
        // Near a pole the sun can be up or down on every date of a rule.
        for _ in 0..800 {
            let midnight = days.next(from, &TimeZone::UTC)?;
            if let Some(at) = sun.on(midnight, place) {
                if at > after {
                    return Some(at);
                }
            }
            from = midnight;
        }
        None
    }
}

impl SunTime {
    /// The moment on the date of this midnight in UTC, if the sun has one.
    fn on(&self, midnight: Timestamp, place: sun::Place) -> Option<Timestamp> {
        let date = TimeZone::UTC.to_datetime(midnight).date();
        let date = sun::Date {
            year: date.year().into(),
            month: date.month().unsigned_abs(),
            day: date.day().unsigned_abs(),
        };
        let day = sun::sun_day(date, place).ok()?;
        let event = match self.event {
            SunEvent::Sunrise => day.sunrise,
            SunEvent::Sunset => day.sunset,
        };
        match event.offset(self.offset).ok()? {
            sun::Event::At(at) => Timestamp::from_second(at).ok(),
            _ => None,
        }
    }
}

/// What came of the last run of an entry.
#[derive(Debug, Clone)]
pub(crate) struct Last {
    pub at: String,
    pub said: String,
    pub failed: bool,
}

/// What a page is told of the calendar beyond what the show has. It is kept,
/// as a page is told often: the next time of an entry is worked out again only
/// when it has passed or something that it is worked out from has changed.
#[derive(Debug, Default)]
pub(crate) struct Told {
    /// The show, the zone, the place and the time of the last look.
    seen: Option<(u64, TimeZone, Option<sun::Place>, Timestamp)>,
    /// By the id of the entry, its rule and its next time, also in words.
    next: BTreeMap<String, (Timing, Option<(Timestamp, String)>)>,
    last: BTreeMap<String, Last>,
    /// Whether this computer had the light at the last look.
    pub runs: bool,
}

impl Told {
    pub fn look(
        &mut self,
        show: u64,
        entries: &Objects<Entry>,
        place: Option<sun::Place>,
        zone: &TimeZone,
        now: Timestamp,
    ) {
        match &self.seen {
            Some((old, ..)) if *old != show => {
                self.next.clear();
                self.last.clear();
            }
            // Also when the clock is set back.
            Some((_, z, p, then)) if z != zone || *p != place || *then > now => self.next.clear(),
            _ => {}
        }
        self.seen = Some((show, zone.clone(), place, now));
        self.next.retain(|id, _| entries.get(id).is_some());
        for (id, object) in entries.iter() {
            let when = &object.holds.when;
            let kept = self.next.get(id).is_some_and(|(rule, next)| {
                rule == when && next.as_ref().is_none_or(|(at, _)| *at > now)
            });
            if !kept {
                let next = when.next(now, zone, place);
                let next = next.map(|at| (at, in_words(at, zone)));
                self.next.insert(id.clone(), (when.clone(), next));
            }
        }
    }

    /// The next time, or `Some(None)` if there is none. `None` if it has not
    /// been worked out for this show, rule and place.
    pub fn next(
        &self,
        show: u64,
        id: &str,
        when: &Timing,
        place: Option<sun::Place>,
    ) -> Option<Option<&str>> {
        let (seen, _, at, _) = self.seen.as_ref()?;
        let same = *seen == show && (matches!(when, Timing::Clock(_)) || *at == place);
        let (_, next) = self.next.get(id).filter(|(rule, _)| same && rule == when)?;
        Some(next.as_ref().map(|next| next.1.as_str()))
    }

    /// The time of [`Told::next`], if there is one.
    pub fn next_at(
        &self,
        show: u64,
        id: &str,
        when: &Timing,
        place: Option<sun::Place>,
    ) -> Option<Timestamp> {
        self.next(show, id, when, place)??;
        let (_, next) = self.next.get(id)?;
        next.as_ref().map(|next| next.0)
    }

    /// A moment as the clocks of the last look show it.
    pub fn in_words(&self, at: Timestamp) -> Option<String> {
        self.seen.as_ref().map(|(_, zone, ..)| in_words(at, zone))
    }

    /// An entry was run at the time of the last look.
    pub fn ran(&mut self, id: &str, said: &str, failed: bool) {
        if let Some((_, zone, _, now)) = &self.seen {
            let at = in_words(*now, zone);
            let said = said.to_string();
            self.last.insert(id.to_string(), Last { at, said, failed });
        }
    }

    /// What came of the last run, in the show that is `show`.
    pub fn last(&self, show: u64, id: &str) -> Option<&Last> {
        let same = self.seen.as_ref().is_some_and(|s| s.0 == show);
        self.last.get(id).filter(|_| same)
    }
}

/// A moment as the clocks of the zone show it.
fn in_words(at: Timestamp, zone: &TimeZone) -> String {
    let at = zone.to_datetime(at);
    at.strftime("%a %Y-%m-%d %H:%M:%S").to_string()
}

/// Whether this computer has the light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Has,
    /// Not now, and no other computer is known to have had it: a dry run, or an
    /// engine that listens or does not answer.
    Not,
    /// A backup or another computer has it, or may have.
    Elsewhere,
}

/// A time that is noticed later than this was missed.
pub const LATE: SignedDuration = SignedDuration::from_secs(60);
/// How far back missed times are looked for when nothing is remembered.
pub const UNKNOWN: SignedDuration = SignedDuration::from_hours(24);
/// A remembered time that is further ahead than this is from a clock that was
/// wrong, and is forgotten.
const AHEAD: SignedDuration = SignedDuration::from_hours(48);

/// What is remembered of the calendar of one show on one computer, so that each
/// time of an entry is taken once, also over a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    /// When the calendar was last looked at.
    upto: Option<Timestamp>,
    /// Another computer has had the light since then.
    #[serde(default)]
    elsewhere: bool,
    /// By the id of the entry, its latest time that has been taken: run, or
    /// left out as it was missed or switched off.
    #[serde(default)]
    ran: BTreeMap<String, Timestamp>,
    /// When the outside calendar was last looked at, see [`crate::outside`].
    /// Only for a show that has had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outside: Option<Timestamp>,
    /// The entries that are said to have no place.
    #[serde(skip)]
    unplaced: BTreeSet<String>,
}

/// What the outside calendar is at a look.
#[derive(Default)]
pub(crate) enum Outer<'a> {
    /// The show has nothing of one.
    #[default]
    Nothing,
    /// No file is chosen.
    NoFile,
    /// The file has not been read: nothing is taken as done.
    Unread,
    Read(&'a ics::Calendar, Vec<Named<'a>>),
}

/// An event name with a command.
pub(crate) struct Named<'a> {
    pub name: &'a str,
    pub missed: Missed,
    /// What its command works on.
    pub thing: String,
}

/// Before the key of an event name in [`Due::run`] and [`Memory::ran`]. The
/// ids of entries are numbers.
pub(crate) const OUTSIDE: &str = "outside ";
/// The furthest back that the file is looked through.
const BACK: SignedDuration = SignedDuration::from_hours(31 * 24);

/// What a look at the calendar gave.
#[derive(Debug, Default)]
pub struct Due {
    /// The ids of the entries to run now, in this order.
    pub run: Vec<String>,
    /// The ids of entries that cannot run, as there is no place for the sun.
    /// Each is given once.
    pub unplaced: Vec<String>,
}

impl Memory {
    /// Nothing before `now` is missed.
    pub fn starting(now: Timestamp) -> Memory {
        Memory {
            upto: Some(now),
            outside: Some(now),
            ..Memory::default()
        }
    }

    /// The times that have been taken, by the id of the entry.
    pub fn ran(&self) -> &BTreeMap<String, Timestamp> {
        &self.ran
    }

    /// Another computer has the light, and runs what it runs.
    pub fn given_away(&mut self) {
        self.elsewhere = true;
    }

    /// The light is here at `now`. If another computer had it, all times up to
    /// now are taken as done, so that nothing that it ran is run again.
    pub fn come_back(&mut self, now: Timestamp) {
        if std::mem::take(&mut self.elsewhere) {
            self.upto = Some(now);
            // Also if there was none: nothing before now is missed.
            self.outside = Some(now);
        }
    }

    /// When the outside calendar was last looked at.
    pub(crate) fn outside_upto(&self) -> Option<Timestamp> {
        self.outside
    }

    /// What is due at `now`, which is taken as done. `thing` says what an entry
    /// works on: of the missed times for the same thing, only the latest can be
    /// caught up, and only if nothing for it is due later.
    pub fn due(
        &mut self,
        entries: &Objects<Entry>,
        off: bool,
        place: Option<sun::Place>,
        zone: &TimeZone,
        now: Timestamp,
        thing: impl Fn(&Entry) -> String,
    ) -> Due {
        self.due_with(entries, off, place, zone, now, thing, Outer::Nothing)
    }

    /// [`Memory::due`] together with the outside calendar. An event name in
    /// [`Due::run`] has [`OUTSIDE`] before it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn due_with(
        &mut self,
        entries: &Objects<Entry>,
        off: bool,
        place: Option<sun::Place>,
        zone: &TimeZone,
        now: Timestamp,
        thing: impl Fn(&Entry) -> String,
        outside: Outer,
    ) -> Due {
        let mut due = Due::default();
        let ahead = now.checked_add(AHEAD).unwrap_or(Timestamp::MAX);
        self.ran.retain(|_, at| *at <= ahead);
        let unknown = || now.checked_sub(UNKNOWN).unwrap_or(now);
        // A clock that is set back is followed. What has run is in `ran`.
        let upto = self.upto.map_or_else(unknown, |upto| upto.min(now));
        self.upto = Some(now);
        let mut found = Vec::new();
        for (id, object) in entries.iter() {
            let entry = &object.holds;
            let on = entry.on && !off;
            if matches!(entry.when, Timing::Sun(_)) && place.is_none() {
                if on && self.unplaced.insert(id.clone()) {
                    due.unplaced.push(id.clone());
                }
                continue;
            }
            self.unplaced.remove(id);
            let from = self.ran.get(id).map_or(upto, |ran| upto.max(*ran));
            if from >= now {
                continue;
            }
            let Some(at) = entry.when.latest(from, now, zone, place) else {
                continue;
            };
            self.ran.insert(id.clone(), at);
            if on {
                let number = object.about.number;
                found.push((at, number, id.clone(), entry.missed, thing(entry)));
            }
        }
        match outside {
            Outer::Nothing => self.outside = self.outside.map(|_| now),
            Outer::NoFile => self.outside = Some(now),
            Outer::Unread => {}
            Outer::Read(calendar, names) => {
                let upto = self.outside.map_or_else(unknown, |upto| upto.min(now));
                self.outside = Some(now);
                for (at, named) in self.starts(calendar, &names, upto, zone, now) {
                    if !off {
                        let key = format!("{OUTSIDE}{}", named.name);
                        // After the entries of the same moment.
                        found.push((at, u64::MAX, key, named.missed, named.thing.clone()));
                    }
                }
            }
        }
        found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        let last: BTreeMap<&String, usize> = found.iter().map(|f| &f.4).zip(0..).collect();
        for (i, (at, _, id, policy, thing)) in found.iter().enumerate() {
            let missed = now.duration_since(*at) > LATE;
            let caught = *policy == Missed::CatchUp && last.get(thing) == Some(&i);
            if !missed || caught {
                due.run.push(id.clone());
            }
        }
        due
    }

    /// The latest start of each name after `upto` and not after `now`, which is
    /// taken as done.
    fn starts<'a, 'n>(
        &mut self,
        calendar: &ics::Calendar,
        names: &'a [Named<'n>],
        upto: Timestamp,
        zone: &TimeZone,
        now: Timestamp,
    ) -> Vec<(Timestamp, &'a Named<'n>)> {
        let by_name: BTreeMap<&str, (Timestamp, &Named)> = names
            .iter()
            .map(|named| {
                let ran = self.ran.get(&format!("{OUTSIDE}{}", named.name));
                let from = ran.map_or(upto, |ran| upto.max(*ran));
                (named.name, (from, named))
            })
            .collect();
        let Some(low) = by_name.values().map(|n| n.0).min() else {
            return Vec::new();
        };
        let mut low = low.max(now.checked_sub(BACK).unwrap_or(low));
        let to = now.checked_add(SignedDuration::from_secs(1)).unwrap_or(now);
        let mut latest: BTreeMap<&str, Timestamp> = BTreeMap::new();
        loop {
            let found = calendar.between(low, to, zone);
            for event in &found.occurrences {
                let name = outside::plain(event.name);
                if let Some((&name, (from, _))) = by_name.get_key_value(name.as_str()) {
                    if event.at > *from && event.at <= now {
                        latest.insert(name, event.at);
                    }
                }
            }
            // More than are given at once: go on after the last.
            let on = found.occurrences.last().map(|e| e.at);
            match on.filter(|at| found.cut && *at > low) {
                Some(at) => low = at,
                None => break,
            }
        }
        latest
            .into_iter()
            .map(|(name, at)| {
                self.ran.insert(format!("{OUTSIDE}{name}"), at);
                (at, by_name[name].1)
            })
            .collect()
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
