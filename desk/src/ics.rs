//! The events of an iCalendar (`.ics`) text, as Google and Apple write them.
//!
//! The text is not trusted: its size, the number of events and dates, and the
//! work spent on repeats all have limits. What is not understood is named in
//! [`Calendar::left_out`] and left out, never guessed. An event whose times
//! cannot all be known is left out as a whole.
//!
//! Only when an event starts is read, not how long it lasts. A time without a
//! zone, and a whole day, are those of the zone the caller gives. Nights when
//! the clocks are changed are as in [`crate::when`].

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp, Unit};

use crate::when::{moment, Day};

/// The most bytes a file may have.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
/// The most `VEVENT`s a file may have.
pub const MAX_EVENTS: usize = 5_000;
/// The most dates of `EXDATE` and `RDATE` together in a file.
pub const MAX_DATES: usize = 50_000;
/// The largest `COUNT`.
pub const MAX_COUNT: u32 = 100_000;
/// The largest `INTERVAL`.
pub const MAX_INTERVAL: u32 = 100_000;
/// The most occurrences [`Calendar::between`] gives.
pub const MAX_OCCURRENCES: usize = 10_000;
/// The most things left out that are named one by one.
pub const MAX_LEFT_OUT: usize = 100;
/// The work on repeats when a file is read, and again for one `between`.
const MAX_STEPS: u64 = 5_000_000;
/// So many days, weeks, months or years in a row without a time end a rule.
const MAX_EMPTY: u32 = 5_000;
const MAX_DEPTH: usize = 8;

/// The events of a file.
#[derive(Debug, Clone, Default)]
pub struct Calendar {
    /// A changed time of a repeating event is an event of its own, see
    /// [`Event::replaces`]. Cancelled events are not here.
    pub events: Vec<Event>,
    /// What was not understood, at most [`MAX_LEFT_OUT`] of them.
    pub left_out: Vec<LeftOut>,
    /// How many more were left out than are named.
    pub more_left_out: usize,
}

/// Something that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// The line where it begins, the first being 1.
    pub line: usize,
    /// The name of the event, or its UID, or the kind of component.
    pub what: String,
    pub why: String,
}

/// In which zone the start of an event is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    /// A whole day. The time of the start is midnight.
    AllDay,
    /// The time on the clock wherever it is read.
    Floating,
    /// UTC or a zone with an IANA name.
    Named(TimeZone),
}

/// One time of an event, as `EXDATE`, `RDATE`, `UNTIL` and `RECURRENCE-ID`
/// write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stamp {
    Day(Date),
    Floating(DateTime),
    At(Timestamp),
}

/// How often.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// An `RRULE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub frequency: Frequency,
    pub interval: u32,
    /// The number of times, the start included.
    pub count: Option<u32>,
    pub until: Option<Stamp>,
    /// `BYDAY`: a weekday, in a month perhaps only the nth, from the end if
    /// below zero.
    pub weekdays: Vec<(Option<i8>, Day)>,
    /// `BYMONTHDAY`, from the end if below zero.
    pub month_days: Vec<i8>,
    /// `BYMONTH`.
    pub months: BTreeSet<i8>,
    /// `BYSETPOS`.
    pub positions: Vec<i16>,
    /// `WKST`.
    pub week_start: Day,
}

/// An event.
#[derive(Debug, Clone)]
pub struct Event {
    pub uid: String,
    /// The summary, perhaps empty.
    pub name: String,
    /// The first time, on the clock of [`Event::zone`].
    pub start: DateTime,
    pub zone: Zone,
    pub repeat: Option<Rule>,
    /// Times besides those of the rule.
    pub extra: Vec<Stamp>,
    /// Times that are not to be: exceptions, and those changed or cancelled.
    pub except: BTreeSet<Stamp>,
    /// For a changed single time: the time it was.
    pub replaces: Option<Stamp>,
    /// The last date a `COUNT` allows.
    last: Option<Date>,
}

/// An event at one time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence<'a> {
    pub at: Timestamp,
    pub name: &'a str,
    pub uid: &'a str,
    pub all_day: bool,
}

/// What [`Calendar::between`] found.
#[derive(Debug, Clone)]
pub struct Found<'a> {
    /// In the order of time.
    pub occurrences: Vec<Occurrence<'a>>,
    /// There is more than is given, because of a limit.
    pub cut: bool,
}

impl Calendar {
    /// The times that are `from` or later and before `to`. `local` is the zone
    /// of floating times and whole days, normally that of the computer.
    pub fn between(&self, from: Timestamp, to: Timestamp, local: &TimeZone) -> Found<'_> {
        let mut found: Vec<(Timestamp, usize)> = Vec::new();
        let (mut to, mut cut, mut steps) = (to, false, MAX_STEPS);
        for (index, event) in self.events.iter().enumerate() {
            let mut taken = 0;
            let done = event.times(from, local, &mut steps, |at| {
                if at >= to {
                    // A time the clocks skip can come before one on an
                    // earlier date, so the walk goes on for two days.
                    return at.as_second() - to.as_second() < 2 * 86_400;
                }
                if at >= from {
                    found.push((at, index));
                    taken += 1;
                }
                // The extra times come first and out of order.
                let most = MAX_OCCURRENCES + event.extra.len();
                cut |= taken > most;
                taken <= most
            });
            cut |= !done;
            if found.len() > MAX_OCCURRENCES {
                found.sort_unstable();
                found.dedup();
                if found.len() > MAX_OCCURRENCES {
                    found.truncate(MAX_OCCURRENCES);
                    cut = true;
                    // Nothing later than the last one kept is of use.
                    to = found[MAX_OCCURRENCES - 1].0;
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        let occurrences = found.iter().map(|&(at, i)| self.events[i].occurrence(at));
        Found {
            occurrences: occurrences.collect(),
            cut,
        }
    }

    /// The first time after `after`, or none if there is no more. Of several
    /// at the same moment it is the first in the file.
    pub fn next(&self, after: Timestamp, local: &TimeZone) -> Option<Occurrence<'_>> {
        let mut best: Option<(Timestamp, &Event)> = None;
        for event in &self.events {
            // Each walk is short: it starts at `after`, and the rule was seen
            // to have times when it was read.
            let mut steps = u64::MAX;
            event.times(after, local, &mut steps, |at| {
                let best_at = best.map(|b| b.0);
                if at > after && best_at.is_none_or(|b| at < b) {
                    best = Some((at, event));
                }
                best.is_none_or(|b| at.as_second() - b.0.as_second() < 2 * 86_400)
            });
        }
        best.map(|(at, event)| event.occurrence(at))
    }
}

impl Event {
    fn occurrence(&self, at: Timestamp) -> Occurrence<'_> {
        Occurrence {
            at,
            name: &self.name,
            uid: &self.uid,
            all_day: self.zone == Zone::AllDay,
        }
    }

    /// The time on the clock of this event, as a key and as a moment.
    fn stamp(&self, at: DateTime, local: &TimeZone) -> Option<(Stamp, Timestamp)> {
        Some(match &self.zone {
            Zone::AllDay => (Stamp::Day(at.date()), moment(at, local)?),
            Zone::Floating => (Stamp::Floating(at), moment(at, local)?),
            Zone::Named(zone) => {
                let at = moment(at, zone)?;
                (Stamp::At(at), at)
            }
        })
    }

    /// Gives `take` the times from a little before `from`: the extra ones,
    /// then the others in the order of their dates until `take` says no.
    /// False if the steps ran out.
    fn times(
        &self,
        from: Timestamp,
        local: &TimeZone,
        steps: &mut u64,
        mut take: impl FnMut(Timestamp) -> bool,
    ) -> bool {
        for stamp in &self.extra {
            let at = match *stamp {
                Stamp::Day(day) => moment(day.to_datetime(Time::midnight()), local),
                Stamp::Floating(at) => moment(at, local),
                Stamp::At(at) => Some(at),
            };
            if let Some(at) = at.filter(|_| !self.except.contains(stamp)) {
                take(at);
            }
        }
        let mut give = |at: DateTime| -> bool {
            let Some((stamp, moment)) = self.stamp(at, local) else {
                return true;
            };
            let over = match self.repeat.as_ref().and_then(|r| r.until) {
                Some(Stamp::Day(until)) => at.date() > until,
                Some(Stamp::Floating(until)) => at > until,
                Some(Stamp::At(until)) => moment > until,
                None => false,
            };
            // The start is a time even if it is after `UNTIL`.
            if over && at > self.start {
                return false;
            }
            self.except.contains(&stamp) || take(moment)
        };
        let zone = match &self.zone {
            Zone::Named(zone) => zone,
            _ => local,
        };
        // Two days early, for times that the clocks skip.
        let mut early = zone.to_datetime(from).date();
        for _ in 0..2 {
            early = early.yesterday().unwrap_or(early);
        }
        if self.start.date() >= early && !give(self.start) {
            return true;
        }
        let Some(rule) = &self.repeat else {
            return true;
        };
        let start = self.start.date();
        if self.last.is_some_and(|last| last <= start || last < early) {
            return true;
        }
        let mut period = rule.period_of(start, early.max(start));
        let mut empty = 0;
        while empty < MAX_EMPTY {
            let Some((dates, work)) = rule.dates(start, period) else {
                return true;
            };
            let Some(left) = steps.checked_sub(work) else {
                return false;
            };
            *steps = left;
            empty = if dates.is_empty() { empty + 1 } else { 0 };
            for date in dates {
                if self.last.is_some_and(|last| date > last) {
                    return true;
                }
                if date > start && date >= early && !give(date.to_datetime(self.start.time())) {
                    return true;
                }
            }
            period += 1;
        }
        true
    }
}

fn days_between(from: Date, to: Date) -> i64 {
    from.until((Unit::Day, to))
        .map_or(0, |span| i64::from(span.get_days()))
}

fn add_days(date: Date, days: i64) -> Option<Date> {
    date.checked_add(Span::new().try_days(days).ok()?).ok()
}

/// 0 for Monday.
fn number(day: Day) -> i8 {
    day as i8
}

fn week_start_of(date: Date, first: Day) -> Option<Date> {
    let back = (date.weekday().to_monday_zero_offset() - number(first)).rem_euclid(7);
    add_days(date, -i64::from(back))
}

impl Rule {
    /// The number of the period that has `date`, or one before it.
    fn period_of(&self, start: Date, date: Date) -> i64 {
        let months = |d: Date| i64::from(d.year()) * 12 + i64::from(d.month()) - 1;
        let passed = match self.frequency {
            Frequency::Daily => days_between(start, date),
            Frequency::Weekly => week_start_of(start, self.week_start)
                .map_or(0, |first| days_between(first, date) / 7),
            Frequency::Monthly => months(date) - months(start),
            Frequency::Yearly => i64::from(date.year()) - i64::from(start.year()),
        };
        passed.max(0) / i64::from(self.interval)
    }

    /// The dates of a period in order, and the work it was. None when the
    /// calendar has ended.
    fn dates(&self, start: Date, period: i64) -> Option<(Vec<Date>, u64)> {
        let ahead = period.checked_mul(i64::from(self.interval))?;
        let in_months = |d: &Date| self.months.is_empty() || self.months.contains(&d.month());
        let on_weekday = |d: &Date| {
            let day = d.weekday().to_monday_zero_offset();
            self.weekdays.iter().any(|w| number(w.1) == day)
        };
        let mut examined = 1;
        let mut dates = Vec::new();
        match self.frequency {
            Frequency::Daily => {
                let date = add_days(start, ahead)?;
                if in_months(&date) && (self.weekdays.is_empty() || on_weekday(&date)) {
                    dates.push(date);
                }
            }
            Frequency::Weekly => {
                let first = week_start_of(start, self.week_start)?;
                let first = add_days(first, ahead.checked_mul(7)?)?;
                examined = 7;
                for i in 0..7 {
                    let Some(date) = add_days(first, i) else {
                        break;
                    };
                    let chosen = if self.weekdays.is_empty() {
                        date.weekday() == start.weekday()
                    } else {
                        on_weekday(&date)
                    };
                    if chosen && in_months(&date) {
                        dates.push(date);
                    }
                }
            }
            Frequency::Monthly => {
                let months = i64::from(start.year()) * 12 + i64::from(start.month()) - 1;
                let months = months.checked_add(ahead)?;
                let year = i16::try_from(months / 12).ok().filter(|y| *y <= 9999)?;
                let month = (months % 12) as i8 + 1;
                if self.months.is_empty() || self.months.contains(&month) {
                    examined = 31;
                    self.month(year, month, start.day(), &mut dates);
                }
            }
            Frequency::Yearly => {
                let year = i64::from(start.year()).checked_add(ahead)?;
                let year = i16::try_from(year).ok().filter(|y| *y <= 9999)?;
                let own = BTreeSet::from([start.month()]);
                let months = if self.months.is_empty() {
                    &own
                } else {
                    &self.months
                };
                for &month in months {
                    examined += 31;
                    self.month(year, month, start.day(), &mut dates);
                }
            }
        }
        if !self.positions.is_empty() {
            let count = dates.len() as i64;
            let chosen: BTreeSet<Date> = self
                .positions
                .iter()
                .filter_map(|&p| {
                    let i = i64::from(p) + if p < 0 { count } else { -1 };
                    dates.get(usize::try_from(i).ok()?).copied()
                })
                .collect();
            dates = chosen.into_iter().collect();
        }
        // Every day is held against every item of the lists.
        let items = (self.weekdays.len() + self.month_days.len()) as u64;
        let work = examined * (4 + items) / 16 + self.positions.len() as u64;
        Some((dates, 1 + work))
    }

    /// The dates of a month that the rule chooses.
    fn month(&self, year: i16, month: i8, start_day: i8, dates: &mut Vec<Date>) {
        let Ok(first) = Date::new(year, month, 1) else {
            return;
        };
        let length = first.days_in_month();
        if self.month_days.is_empty() && self.weekdays.is_empty() {
            dates.extend(Date::new(year, month, start_day).ok());
            return;
        }
        for day in 1..=length {
            let Ok(date) = Date::new(year, month, day) else {
                continue;
            };
            let weekday = date.weekday().to_monday_zero_offset();
            let by_number = self.month_days.is_empty()
                || self
                    .month_days
                    .iter()
                    .any(|&n| n == day || n == day - length - 1);
            let by_weekday = self.weekdays.is_empty()
                || self.weekdays.iter().any(|&(nth, w)| {
                    number(w) == weekday
                        && nth.is_none_or(|n| {
                            n == (day - 1) / 7 + 1 || n == -((length - day) / 7 + 1)
                        })
                });
            if by_number && by_weekday {
                dates.push(date);
            }
        }
    }
}

// Reading.

/// A content line: `NAME;PARAM=value:value`.
struct Line {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Line {
    fn param(&self, name: &str) -> Option<&str> {
        let found = self.params.iter().find(|p| p.0 == name);
        found.map(|p| p.1.as_str())
    }
}

/// A `VEVENT` as it stands in the file.
struct Block {
    line: usize,
    lines: Vec<Line>,
    /// A line of it could not be read.
    broken: Option<String>,
}

/// The text cut short, without control characters, for a name or a reason.
fn short(text: &str) -> String {
    let clean = |c: char| if c.is_control() { ' ' } else { c };
    text.chars().take(200).map(clean).collect()
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push(' '),
            Some(c @ ('\\' | ';' | ',')) => out.push(c),
            other => {
                out.push('\\');
                out.extend(other);
            }
        }
    }
    out
}

fn split_line(text: &str) -> Option<Line> {
    // The places of `;` and `:` that are not between quotes.
    let mut quoted = false;
    let mut cuts = Vec::new();
    let mut colon = None;
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => cuts.push(i),
            ':' if !quoted => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    cuts.push(colon);
    let name = text[..cuts[0]].to_ascii_uppercase();
    let mut params = Vec::new();
    if cuts.len() > 17 {
        return None;
    }
    for pair in cuts.windows(2) {
        let (key, value) = text[pair[0] + 1..pair[1]].split_once('=')?;
        params.push((
            key.to_ascii_uppercase(),
            value.trim_matches('"').to_string(),
        ));
    }
    Some(Line {
        name,
        params,
        value: text[colon + 1..].to_string(),
    })
}

/// The lines with the folding undone, each with its number.
fn unfold(bytes: &[u8]) -> impl Iterator<Item = (usize, Vec<u8>)> + '_ {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let lines = bytes.split(|&b| b == b'\n').enumerate();
    let mut lines = lines
        .map(|(i, l)| (i + 1, l.strip_suffix(b"\r").unwrap_or(l)))
        .filter(|(_, l)| !l.is_empty())
        .peekable();
    std::iter::from_fn(move || {
        let (number, first) = lines.next()?;
        let mut line = first.to_vec();
        while let Some((_, more)) = lines.next_if(|(_, l)| matches!(l[0], b' ' | b'\t')) {
            line.extend_from_slice(&more[1..]);
        }
        Some((number, line))
    })
}

/// The `VEVENT`s, and whether the file as a whole cancels them.
fn blocks(bytes: &[u8], calendar: &mut Calendar) -> Result<(Vec<Block>, bool), String> {
    let mut open: Vec<String> = Vec::new();
    let mut events: Vec<Block> = Vec::new();
    let mut unknown = BTreeSet::new();
    let (mut seen, mut cancels) = (false, false);
    for (number, raw) in unfold(bytes) {
        let text = std::str::from_utf8(&raw);
        let line = text.ok().and_then(split_line);
        let in_event = open.len() == 2 && open[1] == "VEVENT";
        let Some(line) = line else {
            if open.is_empty() {
                return Err(format!("line {number} is not in a calendar"));
            }
            if in_event {
                if let Some(block) = events.last_mut() {
                    block.broken = Some(format!("line {number} cannot be read"));
                }
            } else {
                calendar.leave(number, "line", "cannot be read");
            }
            continue;
        };
        match line.name.as_str() {
            "BEGIN" => {
                let kind = line.value.trim().to_ascii_uppercase();
                if open.is_empty() && kind != "VCALENDAR" {
                    return Err("this is not a calendar file".into());
                }
                if open.len() >= MAX_DEPTH {
                    return Err("too many parts inside one another".into());
                }
                seen = true;
                if open.len() == 1 {
                    match kind.as_str() {
                        "VEVENT" => {
                            if events.len() >= MAX_EVENTS {
                                return Err(format!("more than {MAX_EVENTS} events"));
                            }
                            events.push(Block {
                                line: number,
                                lines: Vec::new(),
                                broken: None,
                            });
                        }
                        "VTIMEZONE" => {}
                        _ if unknown.insert(kind.clone()) => {
                            calendar.leave(number, &kind, "only events are read");
                        }
                        _ => {}
                    }
                }
                open.push(kind);
            }
            "END" => {
                let kind = line.value.trim().to_ascii_uppercase();
                if open.pop() != Some(kind) {
                    return Err(format!("line {number} ends what was not begun"));
                }
            }
            _ if open.is_empty() => return Err("this is not a calendar file".into()),
            "METHOD" if open.len() == 1 => cancels = line.value.eq_ignore_ascii_case("CANCEL"),
            "UID" | "SUMMARY" | "DTSTART" | "RRULE" | "EXDATE" | "RDATE" | "EXRULE"
            | "RECURRENCE-ID" | "STATUS" | "SEQUENCE"
                if in_event =>
            {
                if let Some(block) = events.last_mut() {
                    block.lines.push(line);
                }
            }
            _ => {}
        }
    }
    if !seen {
        return Err("this is not a calendar file".into());
    }
    if !open.is_empty() {
        return Err("the file ends early".into());
    }
    Ok((events, cancels))
}

fn digits(text: &str) -> Option<u32> {
    let all = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    all.then(|| text.parse().ok()).flatten()
}

fn date_value(text: &str) -> Option<Date> {
    if text.len() != 8 {
        return None;
    }
    let n = digits(text)?;
    Date::new((n / 10_000) as i16, (n / 100 % 100) as i8, (n % 100) as i8).ok()
}

/// `20260131T180000`, and whether a `Z` follows.
fn time_value(text: &str) -> Option<(DateTime, bool)> {
    let (text, utc) = match text.strip_suffix('Z') {
        Some(text) => (text, true),
        None => (text, false),
    };
    let (date, time) = text.split_once('T')?;
    if time.len() != 6 {
        return None;
    }
    let n = digits(time)?;
    let time = Time::new(
        (n / 10_000) as i8,
        (n / 100 % 100) as i8,
        (n % 100) as i8,
        0,
    );
    Some((date_value(date)?.to_datetime(time.ok()?), utc))
}

/// The values of a `DTSTART`, `EXDATE`, `RDATE` or `RECURRENCE-ID`.
fn times_of(line: &Line) -> Result<Vec<(DateTime, Zone)>, String> {
    let name = &line.name;
    let all_day = match line.param("VALUE") {
        None | Some("DATE-TIME") => false,
        Some("DATE") => true,
        Some(other) => return Err(format!("{name} of the kind {}", short(other))),
    };
    let named = match line.param("TZID") {
        Some(id) => {
            let zone = TimeZone::get(id).ok().filter(|z| !z.is_unknown());
            Some(zone.ok_or_else(|| format!("time zone {} is not known", short(id)))?)
        }
        None => None,
    };
    let bad = || format!("{name} {} is not a time", short(&line.value));
    line.value
        .split(',')
        .map(|text| {
            if all_day {
                let date = date_value(text).ok_or_else(bad)?;
                return Ok((date.to_datetime(Time::midnight()), Zone::AllDay));
            }
            let (at, utc) = time_value(text).ok_or_else(bad)?;
            let zone = match (&named, utc) {
                (None, true) => Zone::Named(TimeZone::UTC),
                (None, false) => Zone::Floating,
                (Some(zone), false) => Zone::Named(zone.clone()),
                (Some(_), true) => return Err(bad()),
            };
            Ok((at, zone))
        })
        .collect()
}

/// The key of a time, if it is of the same kind as the start of the event.
fn key(at: DateTime, zone: &Zone, start: &Zone) -> Result<Stamp, String> {
    Ok(match (zone, start) {
        (Zone::AllDay, Zone::AllDay) => Stamp::Day(at.date()),
        (Zone::Floating, Zone::Floating) => Stamp::Floating(at),
        (Zone::Named(zone), Zone::Named(_)) => {
            Stamp::At(moment(at, zone).ok_or("a time is out of range")?)
        }
        _ => return Err("a time is not of the same kind as the start".into()),
    })
}

fn weekday(text: &str) -> Option<Day> {
    use Day::*;
    Some(match text {
        "MO" => Monday,
        "TU" => Tuesday,
        "WE" => Wednesday,
        "TH" => Thursday,
        "FR" => Friday,
        "SA" => Saturday,
        "SU" => Sunday,
        _ => return None,
    })
}

/// A list of numbers from `-most` to `most`, zero not among them.
fn numbers(text: &str, most: i16) -> Option<Vec<i16>> {
    let one = |t: &str| {
        let n: i16 = t.parse().ok()?;
        (n != 0 && (-most..=most).contains(&n)).then_some(n)
    };
    // More than there are numbers is a list of the same ones again.
    let list: BTreeSet<i16> = text.split(',').map(one).collect::<Option<_>>()?;
    Some(list.into_iter().collect())
}

fn rule(text: &str, zone: &Zone) -> Result<Rule, String> {
    let mut rule = Rule {
        frequency: Frequency::Daily,
        interval: 1,
        count: None,
        until: None,
        weekdays: Vec::new(),
        month_days: Vec::new(),
        months: BTreeSet::new(),
        positions: Vec::new(),
        week_start: Day::Monday,
    };
    let mut seen = BTreeSet::new();
    let mut frequency = None;
    for part in text.split(';').filter(|p| !p.is_empty()) {
        let part = part.to_ascii_uppercase();
        let bad = || format!("repeat {} is not understood", short(&part));
        let (name, value) = part.split_once('=').ok_or_else(bad)?;
        if !seen.insert(name.to_string()) {
            return Err(bad());
        }
        match name {
            "FREQ" => {
                frequency = Some(match value {
                    "DAILY" => Frequency::Daily,
                    "WEEKLY" => Frequency::Weekly,
                    "MONTHLY" => Frequency::Monthly,
                    "YEARLY" => Frequency::Yearly,
                    _ => return Err(bad()),
                });
            }
            "INTERVAL" => {
                let n = digits(value).filter(|n| (1..=MAX_INTERVAL).contains(n));
                rule.interval = n.ok_or_else(bad)?;
            }
            "COUNT" => {
                let n = digits(value).filter(|n| (1..=MAX_COUNT).contains(n));
                rule.count = Some(n.ok_or_else(bad)?);
            }
            "UNTIL" => {
                rule.until = Some(match (time_value(value), zone) {
                    (Some((at, true)), Zone::Named(_)) => {
                        Stamp::At(moment(at, &TimeZone::UTC).ok_or_else(bad)?)
                    }
                    (Some((at, false)), Zone::Floating) => Stamp::Floating(at),
                    (None, Zone::AllDay) => Stamp::Day(date_value(value).ok_or_else(bad)?),
                    _ => return Err(bad()),
                });
            }
            "BYDAY" => {
                for text in value.split(',') {
                    let at = text.len().checked_sub(2).ok_or_else(bad)?;
                    let (nth, day) = text.split_at_checked(at).ok_or_else(bad)?;
                    let nth = match nth {
                        "" => None,
                        n => Some(n.parse::<i8>().ok().ok_or_else(bad)?),
                    };
                    if nth.is_some_and(|n| n == 0 || !(-5..=5).contains(&n)) {
                        return Err(bad());
                    }
                    let item = (nth, weekday(day).ok_or_else(bad)?);
                    if !rule.weekdays.contains(&item) {
                        rule.weekdays.push(item);
                    }
                }
            }
            "BYMONTHDAY" => {
                let list = numbers(value, 31).ok_or_else(bad)?;
                rule.month_days = list.into_iter().map(|n| n as i8).collect();
            }
            "BYMONTH" => {
                let list = numbers(value, 12).filter(|l| l.iter().all(|n| *n > 0));
                rule.months = list.ok_or_else(bad)?.into_iter().map(|n| n as i8).collect();
            }
            "BYSETPOS" => rule.positions = numbers(value, 366).ok_or_else(bad)?,
            "WKST" => rule.week_start = weekday(value).ok_or_else(bad)?,
            _ => return Err(bad()),
        }
    }
    rule.frequency = frequency.ok_or("a repeat without FREQ")?;
    let nth = rule.weekdays.iter().any(|w| w.0.is_some());
    let fine = match rule.frequency {
        Frequency::Daily | Frequency::Weekly => !nth && rule.month_days.is_empty(),
        Frequency::Monthly => true,
        // Without a month these would count through the whole year.
        Frequency::Yearly => {
            !rule.months.is_empty() || (rule.weekdays.is_empty() && rule.month_days.is_empty())
        }
    };
    if !fine || (rule.count.is_some() && rule.until.is_some()) {
        return Err(format!("repeat {} is not understood", short(text)));
    }
    Ok(rule)
}

/// Walks a rule as far as its `COUNT`, or to its first time after the start.
/// This finds the last date, and rules that never come again.
fn settle(event: &mut Event, steps: &mut u64) -> Result<(), String> {
    let Some(rule) = &event.repeat else {
        return Ok(());
    };
    let start = event.start.date();
    let mut left = rule.count.map_or(1, |count| count - 1);
    let (mut last, mut period, mut empty) = (start, 0, 0);
    while left > 0 && empty < MAX_EMPTY {
        let Some((dates, work)) = rule.dates(start, period) else {
            break;
        };
        *steps = steps
            .checked_sub(work)
            .ok_or("too much to reckon in the repeats of this file")?;
        empty = if dates.is_empty() { empty + 1 } else { 0 };
        for date in dates.into_iter().filter(|d| *d > start) {
            if left > 0 {
                left -= 1;
                last = date;
            }
        }
        period += 1;
    }
    // With no time after the start, or a count, the last date is known.
    if rule.count.is_some() || left > 0 {
        event.last = Some(last);
    }
    Ok(())
}

/// What one `VEVENT` says.
struct Read {
    uid: String,
    sequence: u32,
    cancelled: bool,
    /// The time it replaces, for a changed single time.
    id: Option<(DateTime, Zone)>,
}

/// The line with this name, if there is one and only one.
fn single<'a>(block: &'a Block, name: &str) -> Result<Option<&'a Line>, String> {
    let mut found = block.lines.iter().filter(|l| l.name == name);
    let first = found.next();
    match found.next() {
        Some(_) => Err(format!("{name} comes more than once")),
        None => Ok(first),
    }
}

fn head(block: &Block) -> Result<Read, String> {
    if let Some(why) = &block.broken {
        return Err(why.clone());
    }
    let text = |name| single(block, name).map(|l| l.map(|l| l.value.trim()));
    let id = match single(block, "RECURRENCE-ID")? {
        Some(line) if line.param("RANGE").is_some() => {
            return Err("a change of this and all later times".into());
        }
        Some(line) => times_of(line)?.into_iter().next(),
        None => None,
    };
    Ok(Read {
        uid: text("UID")?.unwrap_or("").to_string(),
        sequence: text("SEQUENCE")?.and_then(digits).unwrap_or(0),
        cancelled: text("STATUS")?.is_some_and(|s| s.eq_ignore_ascii_case("CANCELLED")),
        id,
    })
}

fn event(block: &Block, head: &Read, name: &str, dates: &mut usize) -> Result<Event, String> {
    let start = single(block, "DTSTART")?.ok_or("it has no DTSTART")?;
    let mut times = times_of(start)?.into_iter();
    let (Some((start, zone)), None) = (times.next(), times.next()) else {
        return Err("DTSTART is not one time".into());
    };
    let repeat = match single(block, "RRULE")? {
        Some(line) if head.id.is_none() => Some(rule(&line.value, &zone)?),
        Some(_) => return Err("a changed time that repeats".into()),
        None => None,
    };
    let mut event = Event {
        uid: head.uid.clone(),
        name: name.to_string(),
        start,
        zone,
        repeat,
        extra: Vec::new(),
        except: BTreeSet::new(),
        replaces: None,
        last: None,
    };
    for line in &block.lines {
        match line.name.as_str() {
            "EXDATE" | "RDATE" => {
                for (at, zone) in times_of(line)? {
                    *dates += 1;
                    if *dates > MAX_DATES {
                        return Err(format!("more than {MAX_DATES} dates in the file"));
                    }
                    let stamp = key(at, &zone, &event.zone)?;
                    if line.name == "EXDATE" {
                        event.except.insert(stamp);
                    } else {
                        event.extra.push(stamp);
                    }
                }
            }
            "EXRULE" => return Err("EXRULE is not understood".into()),
            _ => {}
        }
    }
    Ok(event)
}

impl Calendar {
    fn leave(&mut self, line: usize, what: &str, why: &str) {
        let what = if what.is_empty() {
            format!("line {line}")
        } else {
            short(what)
        };
        if self.left_out.len() < MAX_LEFT_OUT {
            self.left_out.push(LeftOut {
                line,
                what,
                why: why.to_string(),
            });
        } else {
            self.more_left_out += 1;
        }
    }
}

/// Reads a file. An error means that nothing in it can be used.
pub fn read(bytes: &[u8]) -> Result<Calendar, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("the file is over {MAX_BYTES} bytes"));
    }
    let mut calendar = Calendar::default();
    let (blocks, cancels) = blocks(bytes, &mut calendar)?;

    // The series first, then the changed times of each.
    let mut series: BTreeMap<String, (u32, usize)> = BTreeMap::new();
    // By the moment, however it is written.
    let mut changes: BTreeMap<(String, Stamp), ((u32, bool), usize)> = BTreeMap::new();
    let mut heads = Vec::new();
    // Series of which some change cannot be placed.
    let mut unsure = BTreeSet::new();
    for (i, block) in blocks.iter().enumerate() {
        let name = block.lines.iter().find(|l| l.name == "SUMMARY");
        let name = short(&unescape(name.map_or("", |l| &l.value)));
        let head = head(block);
        match &head {
            Ok(head) if head.uid.is_empty() => {}
            Ok(head) => {
                let Some((at, zone)) = &head.id else {
                    let best = series.entry(head.uid.clone()).or_insert((head.sequence, i));
                    if head.sequence > best.0 {
                        *best = (head.sequence, i);
                    }
                    heads.push((name, Ok(())));
                    continue;
                };
                // A time out of range has no key, and is named further down.
                if let Ok(stamp) = key(*at, zone, zone) {
                    // Of two that are as new, a cancellation holds.
                    let rank = (head.sequence, head.cancelled);
                    let best = changes
                        .entry((head.uid.clone(), stamp))
                        .or_insert((rank, i));
                    if rank >= best.0 {
                        *best = (rank, i);
                    }
                }
            }
            Err(why) => {
                for line in block.lines.iter().filter(|l| l.name == "UID") {
                    unsure.insert(line.value.trim().to_string());
                }
                heads.push((name, Err(why.clone())));
                continue;
            }
        }
        heads.push((name, Ok(())));
    }

    let (mut dates, mut steps) = (0, MAX_STEPS);
    let mut masters: BTreeMap<&str, usize> = BTreeMap::new();
    let mut read_blocks = Vec::new();
    for (i, (block, (name, ok))) in blocks.iter().zip(&heads).enumerate() {
        match ok.clone().and_then(|()| head(block)) {
            Ok(head) => read_blocks.push((i, block, name, head)),
            Err(why) => {
                let uid = block.lines.iter().find(|l| l.name == "UID");
                let uid = uid.map_or("", |l| l.value.trim());
                let what = if name.is_empty() { uid } else { name };
                calendar.leave(block.line, what, &why);
            }
        }
    }
    // Series before changes, wherever they stand in the file.
    read_blocks.sort_by_key(|(i, _, _, head)| (head.id.is_some(), *i));
    let mut cancelled = BTreeSet::new();
    // Series that are left out, with all their changes.
    let mut gone: BTreeSet<&str> = unsure.iter().map(String::as_str).collect();
    // Those of them that were read before this was known.
    let mut dropped = BTreeSet::new();
    let first_change = read_blocks.partition_point(|r| r.3.id.is_none());
    for (n, (i, block, name, head)) in read_blocks.iter().enumerate() {
        // All series are read: see whether each change can be placed.
        if n == first_change {
            for (_, _, _, head) in &read_blocks[n..] {
                let (Some((at, zone)), Some(&master)) = (&head.id, masters.get(head.uid.as_str()))
                else {
                    continue;
                };
                if let Err(why) = key(*at, zone, &calendar.events[master].zone) {
                    if dropped.insert(master) {
                        gone.insert(&head.uid);
                        let line = blocks[series[&head.uid].1].line;
                        let name = calendar.events[master].name.clone();
                        let what = if name.is_empty() { &head.uid } else { &name };
                        calendar.leave(line, what, &why);
                    }
                }
            }
        }
        let what = if name.is_empty() { &head.uid } else { *name };
        let known = !head.uid.is_empty();
        if head.id.is_none() {
            if known && series.get(&head.uid).is_some_and(|s| s.1 != *i) {
                calendar.leave(block.line, what, "another event has the same UID");
                continue;
            }
            if head.cancelled || cancels {
                cancelled.insert(head.uid.as_str());
                continue;
            }
            if gone.contains(head.uid.as_str()) {
                calendar.leave(block.line, what, "a change to it cannot be read");
                continue;
            }
        }
        let made = event(block, head, name, &mut dates).and_then(|mut event| {
            settle(&mut event, &mut steps)?;
            Ok(event)
        });
        let Some((at, zone)) = &head.id else {
            match made {
                Ok(event) => {
                    if known {
                        masters.insert(&head.uid, calendar.events.len());
                    }
                    calendar.events.push(event);
                }
                Err(why) => {
                    if known {
                        gone.insert(&head.uid);
                    }
                    calendar.leave(block.line, what, &why);
                }
            }
            continue;
        };
        let newest = key(*at, zone, zone)
            .ok()
            .and_then(|stamp| changes.get(&(head.uid.clone(), stamp)));
        if known && newest.is_some_and(|c| c.1 != *i) {
            continue;
        }
        // The time it replaces is not to be, even if the new one is unreadable.
        let mut replaces = None;
        if let Some(&master) = masters.get(head.uid.as_str()) {
            let master = &mut calendar.events[master];
            // One that cannot be placed has its series left out, see above.
            if let Ok(stamp) = key(*at, zone, &master.zone) {
                master.except.insert(stamp);
                replaces = Some(stamp);
            }
        }
        if head.cancelled || cancels || cancelled.contains(head.uid.as_str()) {
            continue;
        }
        if gone.contains(head.uid.as_str()) {
            calendar.leave(block.line, what, "its series is left out");
            continue;
        }
        match made {
            Ok(mut event) => {
                event.replaces = replaces.or_else(|| key(*at, zone, zone).ok());
                calendar.events.push(event);
            }
            Err(why) => calendar.leave(block.line, what, &why),
        }
    }
    let mut index = 0;
    calendar.events.retain(|_| {
        index += 1;
        !dropped.contains(&(index - 1))
    });
    Ok(calendar)
}
