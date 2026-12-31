//! Cue list with tracking. Port of `lumora/cues.py`.
//!
//! Each cue stores only changed 16-bit values per (fixture id, attribute).
//! Values track forward until changed or released. A block cue stores the
//! full tracked state and stops earlier edits passing through.
//!
//! A cue may have own times for some of its values, by the name of an attribute
//! or of one of the [`GROUPS`]. [`time_of`] says which one applies.
//!
//! A cue has a follow or a hang, not both. Both are times that may start the next
//! cue by itself. A hang may be negative. They are only stored here.
//!
//! A cue may have numbered parts, each with its own time and some of the cue's
//! changes. They are only stored here.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::fade::{Curve, FadeSettings};
use crate::text::write_json_string;
use crate::{cells, effects};

/// Longest time a cue may hold: one day.
pub const MAX_TIME_US: i64 = 86_400_000_000;

/// Largest 16-bit value.
pub const MAX_VALUE: i64 = 65535;

/// (fixture id, attribute)
pub type Key = (String, String);
/// Tracked state: key -> (value, id of the cue that set it).
pub type State = BTreeMap<Key, (u16, String)>;
/// One stored change: `None` means "release this attribute".
pub type Changes = BTreeMap<Key, Option<u16>>;

/// 20 to 300 beats per minute.
pub const MIN_TEMPO: u16 = 2_000;
pub const MAX_TEMPO: u16 = 30_000;

/// Own times of a cue: name -> time.
pub type Times = BTreeMap<String, FadeSettings>;

/// Highest number of a [`Part`]; the lowest is 1.
pub const MAX_PART: u8 = 99;

/// A part of a cue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub time: FadeSettings,
    /// Only keys that the cue has a change of, and none that another part has.
    pub keys: BTreeSet<Key>,
}

/// Parts of a cue by number.
pub type Parts = BTreeMap<u8, Part>;

/// Which unit of a [`Shift`] starts first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Start,
    Reverse,
    /// From the middle out.
    Middle,
    /// From the ends in.
    Ends,
}

impl Direction {
    const ALL: [Direction; 4] = [
        Direction::Start,
        Direction::Reverse,
        Direction::Middle,
        Direction::Ends,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Direction::Start => "start",
            Direction::Reverse => "reverse",
            Direction::Middle => "middle",
            Direction::Ends => "ends",
        }
    }

    pub fn named(name: &str) -> Option<Direction> {
        Direction::ALL.into_iter().find(|d| d.name() == name)
    }
}

/// Units start one after another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shift {
    pub from: Direction,
    /// Ids of units and cells, in order.
    pub units: Vec<String>,
    /// How much later the last one starts than the first.
    pub us: i64,
}

impl Shift {
    fn check(&self) -> Result<(), Error> {
        time(self.us)?;
        let mut seen = BTreeSet::new();
        for unit in &self.units {
            if !seen.insert(text(unit, "unit")?) {
                return Err(Error::DuplicateUnit);
            }
        }
        Ok(())
    }

    /// How much later each unit starts.
    pub fn delays(&self) -> impl Iterator<Item = (&str, i64)> {
        let last = self.units.len() as i64 - 1;
        let odd = last % 2;
        let step = move |i: i64| match self.from {
            Direction::Start => (i, last),
            Direction::Reverse => (last - i, last),
            Direction::Middle => ((2 * i - last).abs() - odd, last - odd),
            Direction::Ends => (last - (2 * i - last).abs(), last - odd),
        };
        let delay = move |i: usize| {
            let (step, steps) = step(i as i64);
            let late = i128::from(self.us) * i128::from(step);
            late.checked_div(i128::from(steps)).unwrap_or(0) as i64
        };
        let units = self.units.iter().enumerate();
        units.map(move |(i, unit)| (unit.as_str(), delay(i)))
    }
}

/// Shifts of a cue: name as in [`Times`], or [`ALL`].
pub type Shifts = BTreeMap<String, Shift>;

/// The name of a shift for the whole cue.
pub const ALL: &str = "all";

/// [`Shifts`], quick to look up.
pub struct Delays<'a>(BTreeMap<&'a str, BTreeMap<&'a str, i64>>);

impl<'a> Delays<'a> {
    pub fn new(shifts: &'a Shifts) -> Delays<'a> {
        let one = |(name, shift): (&'a String, &'a Shift)| {
            let mut delays: BTreeMap<&str, i64> = shift.delays().collect();
            // What belongs to the whole unit goes with the first of its cells.
            for (id, us) in shift.delays() {
                if let Some((unit, _)) = cells::from_id(id) {
                    if !shift.units.iter().any(|u| u == unit) {
                        let first = delays.entry(unit).or_insert(us);
                        *first = us.min(*first);
                    }
                }
            }
            (name.as_str(), delays)
        };
        Delays(shifts.iter().map(one).collect())
    }

    /// How much later the attribute of this unit starts, by its own shift, or
    /// that of its group, or that of the cue.
    pub fn of(&self, unit: &str, attribute: &str) -> i64 {
        if self.0.is_empty() {
            return 0;
        }
        let attribute = effects::split(attribute).map_or(attribute, |(a, _)| a);
        let (attribute, cell) =
            cells::split(attribute).map_or((attribute, None), |(a, c)| (a, Some(c)));
        let named = |name: &str| self.0.get(name);
        let shift = named(attribute).or_else(|| named(group_of(attribute)));
        let Some(delays) = shift.or_else(|| named(ALL)) else {
            return 0;
        };
        let cell = cell.and_then(|c| delays.get(cells::id(unit, Some(c)).as_str()));
        cell.or_else(|| delays.get(unit)).copied().unwrap_or(0)
    }
}

/// Names that stand for many attributes in the times of a cue.
pub const GROUPS: [&str; 4] = ["dimmer", "position", "colour", "beam"];

const COLOURS: [&str; 21] = [
    "cyan",
    "magenta",
    "yellow",
    "red",
    "green",
    "blue",
    "white",
    "amber",
    "lime",
    "uv",
    "purple",
    "pink",
    "blue_green",
    "light_blue",
    "warm_white",
    "cool_white",
    "cto",
    "ctb",
    "ctc",
    "tint",
    "green_correction",
];

/// The one of the [`GROUPS`] that an attribute is in, given without a cell.
pub fn group_of(attribute: &str) -> &'static str {
    let base = attribute.strip_suffix("_led").unwrap_or(attribute);
    match base {
        "dimmer" => "dimmer",
        "pan" | "tilt" | "pan_tilt_speed" => "position",
        _ if COLOURS.contains(&base) || base.contains("colour") => "colour",
        _ => "beam",
    }
}

/// What there is for an attribute, also in a cell and for all values of its effect:
/// its own, or that of its group.
pub fn part_of<'a, T>(parts: &'a BTreeMap<String, T>, attribute: &str) -> Option<&'a T> {
    if parts.is_empty() {
        return None;
    }
    let attribute = effects::split(attribute).map_or(attribute, |(a, _)| a);
    let attribute = cells::split(attribute).map_or(attribute, |(a, _)| a);
    let own = parts.get(attribute);
    own.or_else(|| parts.get(group_of(attribute)))
}

/// The time for an attribute, or `other`.
pub fn time_of(times: &Times, attribute: &str, other: FadeSettings) -> FadeSettings {
    *part_of(times, attribute).unwrap_or(&other)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A required text (cue id, fixture id, attribute) was empty.
    EmptyText(&'static str),
    InvalidNumber,
    InvalidValue,
    DuplicateId,
    DuplicateNumber,
    DuplicateChange,
    DuplicateUnit,
    /// A time outside 0..=[`MAX_TIME_US`], or a hang further than that from 0.
    InvalidTime,
    InvalidTempo,
    /// The cue has no value that could be linked to a preset.
    NothingToLink,
    InvalidPart,
    UnknownPart,
    /// The cue has no change that could be in a part.
    NotInCue,
    UnknownCue,
    Parse(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyText(name) => write!(f, "{name} must be a non-empty string"),
            Error::InvalidNumber => {
                write!(f, "cue number must be a string such as '1' or '1.5'")
            }
            Error::InvalidValue => write!(f, "value must be an integer 0..65535"),
            Error::DuplicateId => write!(f, "duplicate cue id"),
            Error::DuplicateNumber => write!(f, "duplicate cue number"),
            Error::DuplicateChange => write!(f, "duplicate change in cue"),
            Error::DuplicateUnit => write!(f, "duplicate unit in shift"),
            Error::InvalidTime => write!(
                f,
                "time must be an integer from 0 to one day, or for a hang from minus one day"
            ),
            Error::InvalidTempo => write!(f, "tempo must be 2000 to 30000"),
            Error::NothingToLink => write!(f, "no value to link"),
            Error::InvalidPart => write!(f, "part number must be 1 to 99"),
            Error::UnknownPart => write!(f, "unknown part"),
            Error::NotInCue => write!(f, "the cue has no change for the part"),
            Error::UnknownCue => write!(f, "unknown cue id"),
            Error::Parse(m) => write!(f, "invalid cue list text: {m}"),
        }
    }
}

impl std::error::Error for Error {}

fn text<'a>(value: &'a str, name: &'static str) -> Result<&'a str, Error> {
    if value.is_empty() {
        Err(Error::EmptyText(name))
    } else {
        Ok(value)
    }
}

fn value(v: i64) -> Result<u16, Error> {
    u16::try_from(v).map_err(|_| Error::InvalidValue)
}

fn key(fixture: &str, attribute: &str) -> Result<Key, Error> {
    Ok((
        text(fixture, "fixture id")?.to_string(),
        text(attribute, "attribute")?.to_string(),
    ))
}

fn part_number(n: i64) -> Result<u8, Error> {
    u8::try_from(n)
        .ok()
        .filter(|n| (1..=MAX_PART).contains(n))
        .ok_or(Error::InvalidPart)
}

/// A cue number compared numerically, so "1", "1.0" and "01" are equal.
/// Field order gives the derived ordering: integer length, integer digits,
/// then fraction digits (without trailing zeros).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Number {
    int_len: usize,
    int: String,
    frac: String,
}

impl Number {
    /// Accepts exactly `[0-9]+(\.[0-9]+)?` (ASCII digits only).
    fn parse(s: &str) -> Result<Self, Error> {
        let (int, frac) = match s.split_once('.') {
            Some((i, f)) => (i, f),
            None => (s, "0"),
        };
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if !digits(int) || !digits(frac) {
            return Err(Error::InvalidNumber);
        }
        let int = int.trim_start_matches('0');
        Ok(Number {
            int_len: int.len(),
            int: int.to_string(),
            frac: frac.trim_end_matches('0').to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cue {
    number: String,
    parsed: Number,
    block: bool,
    changes: Changes,
    timing: Option<FadeSettings>,
    times: Times,
    shifts: Shifts,
    /// Units that are dark before it get ready for it.
    mib: bool,
    /// What goes on from the cues before counts as set by this one when it starts.
    assert: bool,
    follow_us: Option<i64>,
    /// Never there together with `follow_us`.
    hang_us: Option<i64>,
    /// Preset names for values that come from a preset. Only for keys that
    /// have a value in `changes`.
    links: BTreeMap<Key, String>,
    name: Option<String>,
    /// Hundredths of a beat per minute, from the start of the cue.
    tempo: Option<u16>,
    parts: Parts,
}

impl Cue {
    /// Take what is no longer a change of the cue out of its parts.
    fn trim_parts(&mut self) {
        for part in self.parts.values_mut() {
            part.keys.retain(|k| self.changes.contains_key(k));
        }
    }
}

fn time(us: i64) -> Result<i64, Error> {
    if (0..=MAX_TIME_US).contains(&us) {
        Ok(us)
    } else {
        Err(Error::InvalidTime)
    }
}

/// Like [`time`], but also as far the other way.
fn hang(us: i64) -> Result<i64, Error> {
    if (-MAX_TIME_US..=MAX_TIME_US).contains(&us) {
        Ok(us)
    } else {
        Err(Error::InvalidTime)
    }
}

/// `up_us` and `down_us` are required; `null` or a missing value is no timing.
fn load_timing(value: Option<&Value>) -> Result<Option<FadeSettings>, Error> {
    let o = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(Error::Parse("timing must be an object".into())),
    };
    let int = |v: Option<&Value>| v.and_then(Value::as_i64).ok_or(Error::InvalidTime);
    Ok(Some(FadeSettings {
        up_us: int(o.get("up_us"))?,
        down_us: int(o.get("down_us"))?,
        delay_us: o.get("delay_us").map_or(Ok(0), |v| int(Some(v)))?,
        curve: match o.get("curve") {
            None => Curve::Linear,
            Some(v) => v
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| Error::Parse("unknown curve".into()))?,
        },
    }))
}

fn load_times(value: Option<&Value>) -> Result<Times, Error> {
    let o = match value {
        None | Some(Value::Null) => return Ok(Times::new()),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(Error::Parse("times must be an object".into())),
    };
    let mut out = Times::new();
    for (name, value) in o {
        text(name, "name")?;
        if let Some(t) = load_timing(Some(value))? {
            check_timing(&t)?;
            out.insert(name.clone(), t);
        }
    }
    Ok(out)
}

fn load_shifts(value: Option<&Value>) -> Result<Shifts, Error> {
    let parse = |m: &str| Error::Parse(m.to_string());
    let o = match value {
        None | Some(Value::Null) => return Ok(Shifts::new()),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(parse("shifts must be an object")),
    };
    let mut out = Shifts::new();
    for (name, value) in o {
        text(name, "name")?;
        if value.is_null() {
            continue;
        }
        let from = value.get("from").and_then(Value::as_str);
        let units = value.get("units").and_then(Value::as_array);
        let units = units.ok_or_else(|| parse("units must be a list"))?;
        let unit = |u: &Value| u.as_str().map(str::to_string);
        let units = units.iter().map(unit).collect::<Option<_>>();
        let shift = Shift {
            from: from
                .and_then(Direction::named)
                .ok_or_else(|| parse("unknown direction"))?,
            units: units.ok_or(Error::EmptyText("unit"))?,
            us: value
                .get("us")
                .and_then(Value::as_i64)
                .ok_or(Error::InvalidTime)?,
        };
        shift.check()?;
        out.insert(name.clone(), shift);
    }
    Ok(out)
}

fn write_shifts(out: &mut String, shifts: &Shifts) {
    for (i, (name, shift)) in shifts.iter().enumerate() {
        out.push_str(if i == 0 { ",\"shifts\":{" } else { "," });
        write_json_string(out, name);
        out.push_str(&format!(
            ":{{\"from\":\"{}\",\"units\":[",
            shift.from.name()
        ));
        for (i, unit) in shift.units.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_json_string(out, unit);
        }
        out.push_str(&format!("],\"us\":{}}}", shift.us));
    }
    if !shifts.is_empty() {
        out.push('}');
    }
}

/// Parts as they are written; the caller checks them against the changes.
fn load_parts(value: Option<&Value>) -> Result<Vec<(i64, FadeSettings, Vec<Key>)>, Error> {
    let parse = |m: &str| Error::Parse(m.to_string());
    let o = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(parse("parts must be an object")),
    };
    let mut out = Vec::new();
    for (name, value) in o {
        // Only as written by `dumps`: no sign and no leading zero.
        let number = name.parse::<i64>().ok();
        let number = number.filter(|n| n.to_string() == *name);
        let time = load_timing(value.get("time"))?.ok_or(Error::InvalidTime)?;
        let keys = value.get("keys").and_then(Value::as_array);
        let one = |k: &Value| {
            let get = |name: &str| k.get(name).and_then(Value::as_str);
            key(
                get("fixture").ok_or(Error::EmptyText("fixture id"))?,
                get("attribute").ok_or(Error::EmptyText("attribute"))?,
            )
        };
        let keys = keys.ok_or_else(|| parse("keys must be a list"))?;
        out.push((
            number.ok_or(Error::InvalidPart)?,
            time,
            keys.iter().map(one).collect::<Result<_, _>>()?,
        ));
    }
    Ok(out)
}

fn write_parts(out: &mut String, parts: &Parts) {
    // In the order of the names as text, as Python sorts them: "10" before "2".
    let named: BTreeMap<String, &Part> = parts.iter().map(|(n, p)| (n.to_string(), p)).collect();
    for (i, (name, part)) in named.iter().enumerate() {
        out.push_str(if i == 0 { ",\"parts\":{" } else { "," });
        write_json_string(out, name);
        out.push_str(":{\"keys\":[");
        for (i, (f, a)) in part.keys.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"attribute\":");
            write_json_string(out, a);
            out.push_str(",\"fixture\":");
            write_json_string(out, f);
            out.push('}');
        }
        out.push_str("],\"time\":");
        write_timing(out, &part.time);
        out.push('}');
    }
    if !parts.is_empty() {
        out.push('}');
    }
}

fn check_timing(t: &FadeSettings) -> Result<(), Error> {
    for us in [t.delay_us, t.up_us, t.down_us] {
        time(us)?;
    }
    Ok(())
}

fn write_timing(out: &mut String, t: &FadeSettings) {
    out.push_str(&format!(
        "{{\"curve\":\"{}\",\"delay_us\":{},\"down_us\":{},\"up_us\":{}}}",
        t.curve.name(),
        t.delay_us,
        t.down_us,
        t.up_us
    ));
}

/// `number` as far after `to` as it is after `from`, so that a range of cues
/// keeps its spacing. Nothing for what is not a cue number or is before `from`.
pub fn number_from(number: &str, from: &str, to: &str) -> Option<String> {
    let parsed = [number, from, to].map(|n| Number::parse(n).ok());
    let [Some(number), Some(from), Some(to)] = parsed else {
        return None;
    };
    let all = [number, from, to];
    let places = all.iter().map(|n| n.frac.len()).max().unwrap_or(0);
    let scaled = |n: &Number| {
        let digits = format!("0{}{:0<places$}", n.int, n.frac);
        digits.parse::<u128>().ok()
    };
    let [number, from, to] = all.each_ref().map(scaled);
    let sum = to?.checked_add(number?.checked_sub(from?)?)?;
    let digits = format!("{sum:0>width$}", width = places + 1);
    let (int, frac) = digits.split_at(digits.len() - places);
    let frac = frac.trim_end_matches('0');
    Some(match frac {
        "" => int.to_string(),
        _ => format!("{int}.{frac}"),
    })
}

fn apply(state: &mut State, cue_id: &str, cue: &Cue) {
    if cue.block {
        state.clear();
    }
    for (k, change) in &cue.changes {
        match change {
            None => {
                state.remove(k);
            }
            Some(v) => {
                state.insert(k.clone(), (*v, cue_id.to_string()));
            }
        }
    }
}

/// What a cue has for something, and the preset it comes from. `None` is nothing.
pub type Held = Option<(u16, Option<String>)>;

/// What a cue wants for an attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aim<'a> {
    pub key: &'a Key,
    pub value: u16,
    /// The cue itself says so, and not an earlier one.
    pub set: bool,
}

/// What these changes come to, one after another. Both halves on their own first,
/// so that no change is looked at more often than it must be.
fn all_of<'a>(changes: &[&'a Changes]) -> Vec<(&'a Key, Option<u16>)> {
    let (first, second) = match changes {
        [] => return Vec::new(),
        [one] => return one.iter().map(|(k, v)| (k, *v)).collect(),
        more => more.split_at(more.len() / 2),
    };
    let (first, second) = (all_of(first), all_of(second));
    let mut out = Vec::with_capacity(first.len().max(second.len()));
    let mut second = second.into_iter().peekable();
    for old in first {
        while let Some(new) = second.next_if(|(k, _)| *k < old.0) {
            out.push(new);
        }
        out.push(second.next_if(|(k, _)| *k == old.0).unwrap_or(old));
    }
    out.extend(second);
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CueList {
    /// Shared, so that a copy of a long list is quick: a cue is copied when it
    /// is changed.
    cues: BTreeMap<String, Arc<Cue>>,
}

/// Give `next` what `cue` set, for when `cue` is no longer before it.
fn take_over(next: &mut Cue, cue: &Cue) {
    if next.block {
        return;
    }
    for (key, v) in &cue.changes {
        if !next.changes.contains_key(key) {
            if let Some(link) = cue.links.get(key) {
                next.links.insert(key.clone(), link.clone());
            }
            next.changes.insert(key.clone(), *v);
        }
    }
    if cue.block {
        next.block = true;
        next.changes.retain(|_, v| v.is_some());
        next.trim_parts();
    }
}

impl CueList {
    pub fn new() -> Self {
        Self::default()
    }

    /// What has to be done to `old` to make it this list, for [`CueList::update`]:
    /// the cues that are new or different, and the ids of those that are gone.
    pub fn since(&self, old: &CueList) -> (CueList, Vec<String>) {
        let new = self
            .cues
            .iter()
            .filter(|(id, c)| old.cues.get(*id) != Some(c));
        let cues = new.map(|(id, c)| (id.clone(), c.clone())).collect();
        let gone = old.cues.keys().filter(|id| !self.cues.contains_key(*id));
        (CueList { cues }, gone.cloned().collect())
    }

    pub fn update(&mut self, new: CueList, gone: &[String]) {
        self.cues.retain(|id, _| !gone.contains(id));
        self.cues.extend(new.cues);
    }

    fn check_number(&self, number: &str, ignore_id: Option<&str>) -> Result<Number, Error> {
        let parsed = Number::parse(number)?;
        for (id, cue) in &self.cues {
            if Some(id.as_str()) != ignore_id && cue.parsed == parsed {
                return Err(Error::DuplicateNumber);
            }
        }
        Ok(parsed)
    }

    /// Cue IDs sorted numerically by cue number.
    pub fn order(&self) -> Vec<String> {
        let mut rows: Vec<(&Number, &String)> =
            self.cues.iter().map(|(id, c)| (&c.parsed, id)).collect();
        rows.sort();
        rows.into_iter().map(|(_, id)| id.clone()).collect()
    }

    pub fn number(&self, cue_id: &str) -> Result<&str, Error> {
        self.cues
            .get(cue_id)
            .map(|c| c.number.as_str())
            .ok_or(Error::UnknownCue)
    }

    /// The cue with this number, compared numerically: "1.0" finds cue "1".
    pub fn find_number(&self, number: &str) -> Result<Option<String>, Error> {
        let wanted = Number::parse(number)?;
        let mut cues = self.cues.iter();
        Ok(cues
            .find(|(_, c)| c.parsed == wanted)
            .map(|(id, _)| id.clone()))
    }

    pub fn is_block(&self, cue_id: &str) -> Result<bool, Error> {
        self.cues
            .get(cue_id)
            .map(|c| c.block)
            .ok_or(Error::UnknownCue)
    }

    /// The stored changes of a cue (not the tracked state).
    pub fn changes(&self, cue_id: &str) -> Result<&Changes, Error> {
        self.cues
            .get(cue_id)
            .map(|c| &c.changes)
            .ok_or(Error::UnknownCue)
    }

    /// `changes`: (fixture, attribute, value); `None` releases. A repeated
    /// (fixture, attribute) is rejected. Nothing is stored on error.
    pub fn add_cue(
        &mut self,
        cue_id: &str,
        number: &str,
        changes: &[(&str, &str, Option<i64>)],
    ) -> Result<(), Error> {
        text(cue_id, "cue id")?;
        if self.cues.contains_key(cue_id) {
            return Err(Error::DuplicateId);
        }
        let parsed = self.check_number(number, None)?;
        let mut clean = Changes::new();
        for &(fixture, attribute, v) in changes {
            let v = v.map(value).transpose()?;
            if clean.insert(key(fixture, attribute)?, v).is_some() {
                return Err(Error::DuplicateChange);
            }
        }
        self.cues.insert(
            cue_id.to_string(),
            Arc::new(Cue {
                number: number.to_string(),
                parsed,
                block: false,
                changes: clean,
                timing: None,
                times: Times::new(),
                shifts: Shifts::new(),
                assert: false,
                mib: false,
                follow_us: None,
                hang_us: None,
                links: BTreeMap::new(),
                name: None,
                tempo: None,
                parts: Parts::new(),
            }),
        );
        Ok(())
    }

    pub fn renumber(&mut self, cue_id: &str, number: &str) -> Result<(), Error> {
        if !self.cues.contains_key(cue_id) {
            return Err(Error::UnknownCue);
        }
        let parsed = self.check_number(number, Some(cue_id))?;
        if let Some(cue) = self.cues.get_mut(cue_id).map(Arc::make_mut) {
            cue.number = number.to_string();
            cue.parsed = parsed;
        }
        Ok(())
    }

    /// Add all that the cue `cue_id` of `from` holds as a new cue. What the cues
    /// before either of them have is not looked at.
    pub fn add_copy(
        &mut self,
        from: &CueList,
        cue_id: &str,
        new_id: &str,
        number: &str,
    ) -> Result<(), Error> {
        let mut cue = Cue::clone(from.cues.get(cue_id).ok_or(Error::UnknownCue)?);
        text(new_id, "cue id")?;
        if self.cues.contains_key(new_id) {
            return Err(Error::DuplicateId);
        }
        cue.parsed = self.check_number(number, None)?;
        cue.number = number.to_string();
        self.cues.insert(new_id.to_string(), Arc::new(cue));
        Ok(())
    }

    /// The cue's own timing, if it has one.
    pub fn timing(&self, cue_id: &str) -> Result<Option<FadeSettings>, Error> {
        self.cues
            .get(cue_id)
            .map(|c| c.timing)
            .ok_or(Error::UnknownCue)
    }

    pub fn set_timing(&mut self, cue_id: &str, timing: Option<FadeSettings>) -> Result<(), Error> {
        if let Some(t) = timing {
            check_timing(&t)?;
        }
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.timing = timing;
        Ok(())
    }

    pub fn own_times(&self, cue_id: &str) -> Result<&Times, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(&cue.times)
    }

    /// `None` removes it, so that the timing of the cue applies.
    pub fn set_own_time(
        &mut self,
        cue_id: &str,
        name: &str,
        timing: Option<FadeSettings>,
    ) -> Result<(), Error> {
        text(name, "name")?;
        if let Some(t) = &timing {
            check_timing(t)?;
        }
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        match timing {
            Some(t) => cue.times.insert(name.to_string(), t),
            None => cue.times.remove(name),
        };
        Ok(())
    }

    pub fn shifts(&self, cue_id: &str) -> Result<&Shifts, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(&cue.shifts)
    }

    /// `None` removes it.
    pub fn set_shift(
        &mut self,
        cue_id: &str,
        name: &str,
        shift: Option<Shift>,
    ) -> Result<(), Error> {
        text(name, "name")?;
        if let Some(s) = &shift {
            s.check()?;
        }
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        match shift {
            Some(s) => cue.shifts.insert(name.to_string(), s),
            None => cue.shifts.remove(name),
        };
        Ok(())
    }

    /// Take units and their cells out of all shifts.
    pub fn forget_units(&mut self, units: &[String]) {
        let gone = |id: &str| units.iter().any(|u| u == id);
        // Only those that change are copied, here and below.
        let shifted = self.cues.values_mut().filter(|c| !c.shifts.is_empty());
        for cue in shifted.map(Arc::make_mut) {
            for shift in cue.shifts.values_mut() {
                let of = |id: &str| cells::from_id(id).is_some_and(|(u, _)| gone(u));
                shift.units.retain(|id| !gone(id) && !of(id));
            }
            cue.shifts.retain(|_, shift| !shift.units.is_empty());
        }
    }

    /// Move in black: whether units that are dark before the cue get ready for it.
    pub fn mib(&self, cue_id: &str) -> Result<bool, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(cue.mib)
    }

    pub fn set_mib(&mut self, cue_id: &str, on: bool) -> Result<(), Error> {
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.mib = on;
        Ok(())
    }

    /// Whether what goes on from the cues before starts with this cue as if the cue
    /// set it: with its times, and over other lists.
    pub fn asserts(&self, cue_id: &str) -> Result<bool, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(cue.assert)
    }

    pub fn set_assert(&mut self, cue_id: &str, on: bool) -> Result<(), Error> {
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.assert = on;
        Ok(())
    }

    /// Time from this cue's start to the automatic start of the next cue.
    pub fn follow_us(&self, cue_id: &str) -> Result<Option<i64>, Error> {
        self.cues
            .get(cue_id)
            .map(|c| c.follow_us)
            .ok_or(Error::UnknownCue)
    }

    /// Setting a follow takes the hang away. `None` leaves it.
    pub fn set_follow(&mut self, cue_id: &str, follow_us: Option<i64>) -> Result<(), Error> {
        let follow_us = follow_us.map(time).transpose()?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.follow_us = follow_us;
        if follow_us.is_some() {
            cue.hang_us = None;
        }
        Ok(())
    }

    /// Time from the end of this cue's fades to the automatic start of the next
    /// cue. Negative is before the end.
    pub fn hang_us(&self, cue_id: &str) -> Result<Option<i64>, Error> {
        self.cues
            .get(cue_id)
            .map(|c| c.hang_us)
            .ok_or(Error::UnknownCue)
    }

    /// Setting a hang takes the follow away. `None` leaves it.
    pub fn set_hang(&mut self, cue_id: &str, hang_us: Option<i64>) -> Result<(), Error> {
        let hang_us = hang_us.map(hang).transpose()?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.hang_us = hang_us;
        if hang_us.is_some() {
            cue.follow_us = None;
        }
        Ok(())
    }

    pub fn name(&self, cue_id: &str) -> Result<Option<&str>, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(cue.name.as_deref())
    }

    /// `None` removes the name. Names need not be unique.
    pub fn set_name(&mut self, cue_id: &str, name: Option<&str>) -> Result<(), Error> {
        let name = name.map(|n| text(n, "name")).transpose()?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.name = name.map(str::to_string);
        Ok(())
    }

    pub fn tempo(&self, cue_id: &str) -> Result<Option<u16>, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(cue.tempo)
    }

    /// `None` leaves the tempo as it is when the cue starts.
    pub fn set_tempo(&mut self, cue_id: &str, tempo: Option<i64>) -> Result<(), Error> {
        let check = |t: i64| {
            let t = u16::try_from(t).ok();
            t.filter(|t| (MIN_TEMPO..=MAX_TEMPO).contains(t))
                .ok_or(Error::InvalidTempo)
        };
        let tempo = tempo.map(check).transpose()?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.tempo = tempo;
        Ok(())
    }

    /// The parts of a cue by number.
    pub fn parts(&self, cue_id: &str) -> Result<&Parts, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(&cue.parts)
    }

    /// Set the time of a part. A part that is not there is added, empty.
    pub fn set_part_time(
        &mut self,
        cue_id: &str,
        part: i64,
        time: FadeSettings,
    ) -> Result<(), Error> {
        let part = part_number(part)?;
        check_timing(&time)?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        let new = || Part {
            time,
            keys: BTreeSet::new(),
        };
        cue.parts.entry(part).or_insert_with(new).time = time;
        Ok(())
    }

    /// Put changes of the cue in a part that is there, taking them from any
    /// other. Nothing is moved on error.
    pub fn put_in_part(&mut self, cue_id: &str, part: i64, keys: &[Key]) -> Result<(), Error> {
        let part = part_number(part)?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        if !cue.parts.contains_key(&part) {
            return Err(Error::UnknownPart);
        }
        if !keys.iter().all(|k| cue.changes.contains_key(k)) {
            return Err(Error::NotInCue);
        }
        for (number, other) in &mut cue.parts {
            if *number == part {
                other.keys.extend(keys.iter().cloned());
            } else {
                for key in keys {
                    other.keys.remove(key);
                }
            }
        }
        Ok(())
    }

    /// Take keys out of the parts they are in. Returns how many were in one.
    pub fn take_from_parts(&mut self, cue_id: &str, keys: &[Key]) -> Result<usize, Error> {
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        let mut count = 0;
        for part in cue.parts.values_mut() {
            count += keys.iter().filter(|k| part.keys.remove(*k)).count();
        }
        Ok(count)
    }

    /// Remove a part; its changes stay in the cue. Returns whether it was there.
    pub fn remove_part(&mut self, cue_id: &str, part: i64) -> Result<bool, Error> {
        let part = part_number(part)?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        Ok(cue.parts.remove(&part).is_some())
    }

    /// Record a value in a cue. With `cue_only`, later cues are unaffected:
    /// the following cue gets the value this cue had before the edit (or a
    /// release), unless it already changes it or is a block.
    pub fn set_value(
        &mut self,
        cue_id: &str,
        fixture: &str,
        attribute: &str,
        v: i64,
        cue_only: bool,
    ) -> Result<(), Error> {
        let key = key(fixture, attribute)?;
        let v = value(v)?;
        if !self.cues.contains_key(cue_id) {
            return Err(Error::UnknownCue);
        }
        if cue_only {
            let order = self.order();
            let next = order
                .iter()
                .position(|c| c == cue_id)
                .and_then(|i| order.get(i + 1));
            if let Some(next) = next {
                let n = &self.cues[next];
                if !n.changes.contains_key(&key) && !n.block {
                    let state = self.state_at(cue_id)?;
                    let prev = state.get(&key);
                    let link = prev.and_then(|(_, src)| self.link_in(src, &key));
                    if let Some(n) = self.cues.get_mut(next).map(Arc::make_mut) {
                        n.changes.insert(key.clone(), prev.map(|(p, _)| *p));
                        if let Some(link) = link {
                            n.links.insert(key.clone(), link);
                        }
                    }
                }
            }
        }
        if let Some(cue) = self.cues.get_mut(cue_id).map(Arc::make_mut) {
            cue.links.remove(&key);
            cue.changes.insert(key, Some(v));
        }
        Ok(())
    }

    /// The preset that this value in the cue comes from.
    pub fn link_in(&self, cue_id: &str, key: &Key) -> Option<String> {
        self.cues.get(cue_id)?.links.get(key).cloned()
    }

    /// Say that a value recorded in this cue comes from a preset. Recording
    /// another value or a release removes the link.
    pub fn link(
        &mut self,
        cue_id: &str,
        fixture: &str,
        attribute: &str,
        preset: &str,
    ) -> Result<(), Error> {
        let key = key(fixture, attribute)?;
        let preset = text(preset, "preset")?.to_string();
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        if !matches!(cue.changes.get(&key), Some(Some(_))) {
            return Err(Error::NothingToLink);
        }
        cue.links.insert(key, preset);
        Ok(())
    }

    /// Write new preset values to every cue linked to it. A key without a new
    /// value keeps its old one and loses the link. Returns the number of
    /// values changed.
    pub fn update_links(&mut self, preset: &str, value: impl Fn(&Key) -> Option<u16>) -> usize {
        let mut changed = 0;
        let linked = self.cues.values_mut();
        let linked = linked.filter(|c| c.links.values().any(|n| n == preset));
        for cue in linked.map(Arc::make_mut) {
            let changes = &mut cue.changes;
            cue.links.retain(|key, name| {
                if name != preset {
                    return true;
                }
                let new = value(key);
                if new.is_some() && changes.get(key) != Some(&new) {
                    changes.insert(key.clone(), new);
                    changed += 1;
                }
                new.is_some()
            });
        }
        changed
    }

    /// Forget changes for keys that `keep` says no to, in every cue. Returns how
    /// many there were.
    pub fn retain(&mut self, keep: impl Fn(&Key) -> bool) -> usize {
        let mut gone = 0;
        let losing = self.cues.values_mut();
        let losing = losing.filter(|c| c.changes.keys().any(|k| !keep(k)));
        for cue in losing.map(Arc::make_mut) {
            let before = cue.changes.len();
            cue.changes.retain(|k, _| keep(k));
            cue.links.retain(|k, _| keep(k));
            cue.trim_parts();
            gone += before - cue.changes.len();
        }
        gone
    }

    /// Whether this value comes from a preset.
    pub fn is_linked(&self, cue_id: &str, key: &Key) -> bool {
        self.link_in(cue_id, key).is_some()
    }

    /// The values in this cue that come from this preset.
    pub fn linked(&self, cue_id: &str, preset: &str) -> Result<Vec<Key>, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        let links = cue.links.iter().filter(|(_, name)| *name == preset);
        Ok(links.map(|(key, _)| key.clone()).collect())
    }

    /// The presets that values recorded in this cue come from.
    pub fn presets_in(&self, cue_id: &str) -> Result<BTreeSet<&str>, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(cue.links.values().map(String::as_str).collect())
    }

    /// Names of all presets that cues are linked to.
    pub fn linked_presets(&self) -> BTreeSet<String> {
        let links = self.cues.values().flat_map(|c| c.links.values());
        links.cloned().collect()
    }

    /// Remove a cue. The next cue takes over what it set, so the state of
    /// every other cue stays the same.
    pub fn delete_cue(&mut self, cue_id: &str) -> Result<(), Error> {
        let order = self.order();
        let cue = self.cues.remove(cue_id).ok_or(Error::UnknownCue)?;
        let next = order
            .iter()
            .position(|c| c == cue_id)
            .and_then(|i| order.get(i + 1))
            .and_then(|id| self.cues.get_mut(id).map(Arc::make_mut));
        if let Some(next) = next {
            take_over(next, &cue);
        }
        Ok(())
    }

    /// A list with this cue alone.
    pub fn only(&self, cue_id: &str) -> Result<CueList, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        Ok(CueList {
            cues: BTreeMap::from([(cue_id.to_string(), cue.clone())]),
        })
    }

    /// The cue after this one.
    pub fn after(&self, cue_id: &str) -> Option<String> {
        let order = self.order();
        let at = order.iter().position(|c| c == cue_id)?;
        order.get(at + 1).cloned()
    }

    /// Put back a cue from [`CueList::only`]. The state of every other cue stays
    /// the same. `next` is the cue that was after it, as it was before
    /// [`CueList::delete_cue`]. It is as before again, if it was not changed.
    pub fn bring_back(&mut self, cue: &CueList, next: Option<&CueList>) -> Result<(), Error> {
        let (id, cue) = cue.cues.iter().next().ok_or(Error::UnknownCue)?;
        if self.cues.contains_key(id) {
            return Err(Error::DuplicateId);
        }
        self.check_number(&cue.number, None)?;
        self.cues.insert(id.clone(), cue.clone());
        let Some(after) = self.after(id) else {
            return Ok(());
        };
        self.cues.remove(id);
        let was = self.state_at(&after)?;
        let mut links: BTreeMap<Key, String> = BTreeMap::new();
        for (key, (_, src)) in &was {
            if let Some(link) = self.link_in(src, key) {
                links.insert(key.clone(), link);
            }
        }
        self.cues.insert(id.clone(), cue.clone());
        let before = next.and_then(|n| n.cues.get(&after));
        if let (Some(before), Some(now)) = (before, self.cues.get_mut(&after).map(Arc::make_mut)) {
            let mut then = Cue::clone(before);
            take_over(&mut then, cue);
            if (&then.changes, &then.links, then.block) == (&now.changes, &now.links, now.block) {
                // Parts that were changed since are left as they are.
                if then.parts == now.parts {
                    now.parts = before.parts.clone();
                }
                now.changes = before.changes.clone();
                now.links = before.links.clone();
                now.block = before.block;
            }
        }
        let is = self.state_at(&after)?;
        let level = |state: &State, key: &Key| state.get(key).map(|(v, _)| *v);
        let keys: BTreeSet<&Key> = was.keys().chain(is.keys()).collect();
        if let Some(now) = self.cues.get_mut(&after).map(Arc::make_mut) {
            for key in keys {
                let old = level(&was, key);
                if old != level(&is, key) {
                    now.changes.insert(key.clone(), old);
                    if let Some(link) = links.get(key).filter(|_| old.is_some()) {
                        now.links.insert(key.clone(), link.clone());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn release(&mut self, cue_id: &str, fixture: &str, attribute: &str) -> Result<(), Error> {
        let key = key(fixture, attribute)?;
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.links.remove(&key);
        if cue.block {
            cue.changes.remove(&key); // absent from a block means released
            cue.trim_parts();
        } else {
            cue.changes.insert(key, None);
        }
        Ok(())
    }

    /// Let the cue say nothing about this, so that it goes on as it was before. A
    /// block cue lets go of it. Returns whether the cue said something.
    pub fn unset(&mut self, cue_id: &str, key: &Key) -> Result<bool, Error> {
        let cue = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .ok_or(Error::UnknownCue)?;
        cue.links.remove(key);
        let said = cue.changes.remove(key).is_some();
        cue.trim_parts();
        Ok(said)
    }

    /// What a cue has for each of `keys`, set there or before, and the preset that
    /// it comes from.
    pub fn held(&self, cue_id: &str, keys: &[Key]) -> Result<Vec<Held>, Error> {
        let state = self.state_at(cue_id)?;
        let held = |k| {
            let (value, from) = state.get(k)?;
            Some((*value, self.link_in(from, k)))
        };
        Ok(keys.iter().map(held).collect())
    }

    /// Let a cue have this again, from [`CueList::held`] before an edit, so that
    /// the edit stops there. The cue sets only what became something else.
    pub fn hold(&mut self, cue_id: &str, keys: &[Key], held: Vec<Held>) -> Result<(), Error> {
        let now = self.held(cue_id, keys)?;
        for ((key, old), now) in keys.iter().zip(held).zip(now) {
            if old == now {
                continue;
            }
            let Some((value, preset)) = old else {
                self.release(cue_id, &key.0, &key.1)?;
                continue;
            };
            self.set_value(cue_id, &key.0, &key.1, i64::from(value), false)?;
            if let Some(preset) = preset {
                self.link(cue_id, &key.0, &key.1, &preset)?;
            }
        }
        Ok(())
    }

    /// Let the cue itself set what goes on from the cues before, for `keys`.
    /// Returns how many were not set there already.
    pub fn block(&mut self, cue_id: &str, keys: &[Key]) -> Result<usize, Error> {
        let held = self.held(cue_id, keys)?;
        let mut count = 0;
        for (key, held) in keys.iter().zip(held) {
            let own = self.changes(cue_id)?.contains_key(key);
            let Some((value, preset)) = held.filter(|_| !own) else {
                continue;
            };
            self.set_value(cue_id, &key.0, &key.1, i64::from(value), false)?;
            if let Some(preset) = preset {
                self.link(cue_id, &key.0, &key.1, &preset)?;
            }
            count += 1;
        }
        Ok(count)
    }

    /// Take out of the cue what would be the same without it, for those of its
    /// changes that `which` says yes to. Returns how many there were.
    pub fn unblock(&mut self, cue_id: &str, which: impl Fn(&Key) -> bool) -> Result<usize, Error> {
        let order = self.order();
        let at = order.iter().position(|id| id == cue_id);
        let at = at.ok_or(Error::UnknownCue)?;
        let before = match at {
            0 => State::new(),
            at => self.state_at(&order[at - 1])?,
        };
        let has = |k: &Key| {
            let (value, from) = before.get(k)?;
            Some((*value, self.link_in(from, k)))
        };
        let own = &self.cues[cue_id];
        let same = |(k, v): &(&Key, &Option<u16>)| {
            which(k) && has(k) == v.map(|v| (v, own.links.get(*k).cloned()))
        };
        let same: Vec<Key> = own
            .changes
            .iter()
            .filter(same)
            .map(|(k, _)| k.clone())
            .collect();
        for key in &same {
            self.unset(cue_id, key)?;
        }
        Ok(same.len())
    }

    /// Let a block cue be as others again, with the same light.
    pub fn end_block(&mut self, cue_id: &str) -> Result<(), Error> {
        let order = self.order();
        let at = order.iter().position(|id| id == cue_id);
        let at = at.ok_or(Error::UnknownCue)?;
        let before = match at {
            0 => State::new(),
            at => self.state_at(&order[at - 1])?,
        };
        if let Some(cue) = self
            .cues
            .get_mut(cue_id)
            .map(Arc::make_mut)
            .filter(|c| c.block)
        {
            cue.block = false;
            for key in before.into_keys() {
                cue.changes.entry(key).or_insert(None);
            }
        }
        self.unblock(cue_id, |_| true)?;
        Ok(())
    }

    /// The last cue that has what this cue has for any of `keys`, as no cue
    /// before it says something else.
    pub fn reach(&self, cue_id: &str, keys: &[Key]) -> Result<String, Error> {
        let order = self.order();
        let from = order.iter().position(|id| id == cue_id);
        let from = from.ok_or(Error::UnknownCue)?;
        let mut keys: Vec<&Key> = keys.iter().collect();
        let mut last = from;
        for (i, id) in order.iter().enumerate().skip(from + 1) {
            let cue = &self.cues[id];
            keys.retain(|k| !cue.block && !cue.changes.contains_key(*k));
            if keys.is_empty() {
                break;
            }
            last = i;
        }
        Ok(order[last].clone())
    }

    /// Record the full tracked state in the cue and mark it as a block.
    pub fn make_block(&mut self, cue_id: &str) -> Result<(), Error> {
        let state = self.state_at(cue_id)?;
        let links = state
            .iter()
            .filter_map(|(k, (_, src))| Some((k.clone(), self.link_in(src, k)?)))
            .collect();
        if let Some(cue) = self.cues.get_mut(cue_id).map(Arc::make_mut) {
            cue.links = links;
            cue.changes = state.into_iter().map(|(k, (v, _))| (k, Some(v))).collect();
            cue.block = true;
            cue.trim_parts();
        }
        Ok(())
    }

    /// A new state after applying one cue to a previous state.
    pub fn step(&self, state: &State, cue_id: &str) -> Result<State, Error> {
        let cue = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        let mut new = state.clone();
        apply(&mut new, cue_id, cue);
        Ok(new)
    }

    /// Full state at a cue: (fixture, attribute) -> (value, source cue id).
    pub fn state_at(&self, cue_id: &str) -> Result<State, Error> {
        if !self.cues.contains_key(cue_id) {
            return Err(Error::UnknownCue);
        }
        let mut state = State::new();
        for cid in self.order() {
            apply(&mut state, &cid, &self.cues[&cid]);
            if cid == cue_id {
                break;
            }
        }
        Ok(state)
    }

    /// [`CueList::state_at`] for one fixture, by attribute.
    pub fn state_of(
        &self,
        cue_id: &str,
        fixture: &str,
    ) -> Result<BTreeMap<&str, (u16, &str)>, Error> {
        let last = self.cues.get(cue_id).ok_or(Error::UnknownCue)?;
        let cues = self.cues.iter().filter(|(_, c)| c.parsed <= last.parsed);
        let mut cues: Vec<(&String, &Cue)> = cues.map(|(id, c)| (id, &**c)).collect();
        cues.sort_by_key(|(_, cue)| &cue.parsed);
        let mut state = BTreeMap::new();
        for (id, cue) in cues {
            if cue.block {
                state.clear();
            }
            let first = (fixture.to_string(), String::new());
            let own = cue.changes.range(first..);
            for ((_, attribute), change) in own.take_while(|((f, _), _)| f == fixture) {
                match change {
                    None => state.remove(attribute.as_str()),
                    Some(v) => state.insert(attribute.as_str(), (*v, id.as_str())),
                };
            }
        }
        Ok(state)
    }

    /// [`CueList::state_at`] in order and without copies, for big shows.
    pub fn aims(&self, cue_id: &str) -> Result<Vec<Aim<'_>>, Error> {
        if !self.cues.contains_key(cue_id) {
            return Err(Error::UnknownCue);
        }
        let cues = self.cues.iter().map(|(id, c)| (id, &**c));
        let mut cues: Vec<(&String, &Cue)> = cues.collect();
        cues.sort_by_key(|(_, cue)| &cue.parsed);
        let last = cues.iter().position(|(id, _)| *id == cue_id);
        let last = last.ok_or(Error::UnknownCue)?;
        // Nothing from before a block cue is left.
        let block = cues[..=last].iter().rposition(|(_, cue)| cue.block);
        let changes = cues[block.unwrap_or(0)..=last]
            .iter()
            .map(|(_, c)| &c.changes);
        let all = all_of(&changes.collect::<Vec<_>>());
        let own = &cues[last].1.changes;
        let mut own = own.keys().peekable();
        let mut aims = Vec::with_capacity(all.len());
        for (key, value) in all {
            while own.next_if(|k| *k < key).is_some() {}
            let set = own.next_if(|k| *k == key).is_some();
            aims.extend(value.map(|value| Aim { key, value, set }));
        }
        Ok(aims)
    }

    /// Same bytes as Python `json.dumps(rows, sort_keys=True, separators=(",", ":"))`.
    pub fn dumps(&self) -> String {
        let mut out = String::from("[");
        for (i, cid) in self.order().iter().enumerate() {
            let cue = &self.cues[cid];
            if i > 0 {
                out.push(',');
            }
            out.push('{');
            if cue.assert {
                out.push_str("\"assert\":true,");
            }
            out.push_str("\"block\":");
            out.push_str(if cue.block { "true" } else { "false" });
            out.push_str(",\"changes\":[");
            for (j, ((f, a), v)) in cue.changes.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push_str("{\"attribute\":");
                write_json_string(&mut out, a);
                out.push_str(",\"fixture\":");
                write_json_string(&mut out, f);
                if let Some(preset) = cue.links.get(&(f.clone(), a.clone())) {
                    out.push_str(",\"preset\":");
                    write_json_string(&mut out, preset);
                }
                out.push_str(",\"value\":");
                match v {
                    Some(v) => out.push_str(&v.to_string()),
                    None => out.push_str("null"),
                }
                out.push('}');
            }
            out.push(']');
            if let Some(us) = cue.follow_us {
                out.push_str(&format!(",\"follow_us\":{us}"));
            }
            if let Some(us) = cue.hang_us {
                out.push_str(&format!(",\"hang_us\":{us}"));
            }
            out.push_str(",\"id\":");
            write_json_string(&mut out, cid);
            if cue.mib {
                out.push_str(",\"mib\":true");
            }
            if let Some(name) = &cue.name {
                out.push_str(",\"name\":");
                write_json_string(&mut out, name);
            }
            out.push_str(",\"number\":");
            write_json_string(&mut out, &cue.number);
            write_parts(&mut out, &cue.parts);
            write_shifts(&mut out, &cue.shifts);
            if let Some(tempo) = cue.tempo {
                out.push_str(&format!(",\"tempo\":{tempo}"));
            }
            for (i, (name, t)) in cue.times.iter().enumerate() {
                out.push_str(if i == 0 { ",\"times\":{" } else { "," });
                write_json_string(&mut out, name);
                out.push(':');
                write_timing(&mut out, t);
            }
            if !cue.times.is_empty() {
                out.push('}');
            }
            if let Some(t) = &cue.timing {
                out.push_str(",\"timing\":");
                write_timing(&mut out, t);
            }
            out.push('}');
        }
        out.push(']');
        out
    }

    pub fn loads(text: &str) -> Result<Self, Error> {
        let parse = |m: &str| Error::Parse(m.to_string());
        let doc: Value = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        // Python iterates the parsed value, so an empty object or string
        // also reads as "no rows".
        let rows: &[Value] = match &doc {
            Value::Array(a) => a,
            Value::Object(o) if o.is_empty() => &[],
            Value::String(s) if s.is_empty() => &[],
            _ => return Err(parse("expected an array")),
        };
        let mut list = Self::new();
        for row in rows {
            let obj = row
                .as_object()
                .ok_or_else(|| parse("row must be an object"))?;
            let field = |k: &str| {
                obj.get(k)
                    .ok_or_else(|| Error::Parse(format!("missing {k}")))
            };
            let block = field("block")?
                .as_bool()
                .ok_or_else(|| parse("block must be a boolean"))?;
            let rows = match field("changes")? {
                Value::Array(a) => a.as_slice(),
                Value::Object(o) if o.is_empty() => &[],
                Value::String(s) if s.is_empty() => &[],
                _ => return Err(parse("changes must be an array")),
            };
            let mut changes = Vec::with_capacity(rows.len());
            let mut links = Vec::new();
            for c in rows {
                let c = c
                    .as_object()
                    .ok_or_else(|| parse("change must be an object"))?;
                let get = |k: &str| c.get(k).ok_or_else(|| Error::Parse(format!("missing {k}")));
                let fixture = get("fixture")?
                    .as_str()
                    .ok_or(Error::EmptyText("fixture id"))?;
                let attribute = get("attribute")?
                    .as_str()
                    .ok_or(Error::EmptyText("attribute"))?;
                let v = match get("value")? {
                    Value::Null => None,
                    other => Some(other.as_i64().ok_or(Error::InvalidValue)?),
                };
                changes.push((fixture, attribute, v));
                match c.get("preset") {
                    None | Some(Value::Null) => {}
                    Some(p) => {
                        let preset = p.as_str().ok_or(Error::EmptyText("preset"))?;
                        links.push((fixture, attribute, preset));
                    }
                }
            }
            let id = field("id")?.as_str().ok_or(Error::EmptyText("cue id"))?;
            let number = field("number")?.as_str().ok_or(Error::InvalidNumber)?;
            list.add_cue(id, number, &changes)?;
            if let Some(cue) = list.cues.get_mut(id).map(Arc::make_mut) {
                cue.block = block;
                cue.times = load_times(obj.get("times"))?;
                cue.shifts = load_shifts(obj.get("shifts"))?;
                let flag = |name: &str| match obj.get(name) {
                    None => Ok(false),
                    Some(Value::Bool(on)) => Ok(*on),
                    Some(_) => Err(Error::Parse(format!("{name} must be a boolean"))),
                };
                cue.mib = flag("mib")?;
                cue.assert = flag("assert")?;
            }
            for (fixture, attribute, preset) in links {
                list.link(id, fixture, attribute, preset)?;
            }
            list.set_timing(id, load_timing(obj.get("timing"))?)?;
            let follow = match obj.get("follow_us") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_i64().ok_or(Error::InvalidTime)?),
            };
            list.set_follow(id, follow)?;
            let hang = match obj.get("hang_us") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_i64().ok_or(Error::InvalidTime)?),
            };
            if follow.is_some() && hang.is_some() {
                return Err(parse("a cue cannot have both a follow and a hang"));
            }
            list.set_hang(id, hang)?;
            let name = match obj.get("name") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_str().ok_or(Error::EmptyText("name"))?),
            };
            list.set_name(id, name)?;
            let tempo = match obj.get("tempo") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_i64().ok_or(Error::InvalidTempo)?),
            };
            list.set_tempo(id, tempo)?;
            for (part, time, keys) in load_parts(obj.get("parts"))? {
                list.set_part_time(id, part, time)?;
                let mut placed = list.parts(id)?.values().flat_map(|p| &p.keys);
                let twice = placed.any(|k| keys.contains(k));
                if twice || keys.iter().collect::<BTreeSet<_>>().len() != keys.len() {
                    return Err(parse("a key is in a part twice"));
                }
                list.put_in_part(id, part, &keys)?;
            }
        }
        Ok(list)
    }
}
