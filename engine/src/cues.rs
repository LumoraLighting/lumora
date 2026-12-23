//! Cue list with tracking. Port of `lumora/cues.py`.
//!
//! Each cue stores only changed 16-bit values per (fixture id, attribute).
//! Values track forward until changed or released. A block cue stores the
//! full tracked state and stops earlier edits passing through.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

use crate::fade::{Curve, FadeSettings};
use crate::text::write_json_string;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A required text (cue id, fixture id, attribute) was empty.
    EmptyText(&'static str),
    InvalidNumber,
    InvalidValue,
    DuplicateId,
    DuplicateNumber,
    DuplicateChange,
    /// A time outside 0..=[`MAX_TIME_US`].
    InvalidTime,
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
            Error::InvalidTime => write!(f, "time must be an integer from 0 to one day"),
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
    follow_us: Option<i64>,
}

fn time(us: i64) -> Result<i64, Error> {
    if (0..=MAX_TIME_US).contains(&us) {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CueList {
    cues: BTreeMap<String, Cue>,
}

impl CueList {
    pub fn new() -> Self {
        Self::default()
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
            Cue {
                number: number.to_string(),
                parsed,
                block: false,
                changes: clean,
                timing: None,
                follow_us: None,
            },
        );
        Ok(())
    }

    pub fn renumber(&mut self, cue_id: &str, number: &str) -> Result<(), Error> {
        if !self.cues.contains_key(cue_id) {
            return Err(Error::UnknownCue);
        }
        let parsed = self.check_number(number, Some(cue_id))?;
        if let Some(cue) = self.cues.get_mut(cue_id) {
            cue.number = number.to_string();
            cue.parsed = parsed;
        }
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
            for us in [t.delay_us, t.up_us, t.down_us] {
                time(us)?;
            }
        }
        let cue = self.cues.get_mut(cue_id).ok_or(Error::UnknownCue)?;
        cue.timing = timing;
        Ok(())
    }

    /// Time from this cue's start to the automatic start of the next cue.
    pub fn follow_us(&self, cue_id: &str) -> Result<Option<i64>, Error> {
        self.cues
            .get(cue_id)
            .map(|c| c.follow_us)
            .ok_or(Error::UnknownCue)
    }

    pub fn set_follow(&mut self, cue_id: &str, follow_us: Option<i64>) -> Result<(), Error> {
        let follow_us = follow_us.map(time).transpose()?;
        let cue = self.cues.get_mut(cue_id).ok_or(Error::UnknownCue)?;
        cue.follow_us = follow_us;
        Ok(())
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
                    let prev = self.state_at(cue_id)?.get(&key).map(|(p, _)| *p);
                    if let Some(n) = self.cues.get_mut(next) {
                        n.changes.insert(key.clone(), prev);
                    }
                }
            }
        }
        if let Some(cue) = self.cues.get_mut(cue_id) {
            cue.changes.insert(key, Some(v));
        }
        Ok(())
    }

    pub fn release(&mut self, cue_id: &str, fixture: &str, attribute: &str) -> Result<(), Error> {
        let key = key(fixture, attribute)?;
        let cue = self.cues.get_mut(cue_id).ok_or(Error::UnknownCue)?;
        if cue.block {
            cue.changes.remove(&key); // absent from a block means released
        } else {
            cue.changes.insert(key, None);
        }
        Ok(())
    }

    /// Record the full tracked state in the cue and mark it as a block.
    pub fn make_block(&mut self, cue_id: &str) -> Result<(), Error> {
        let state = self.state_at(cue_id)?;
        if let Some(cue) = self.cues.get_mut(cue_id) {
            cue.changes = state.into_iter().map(|(k, (v, _))| (k, Some(v))).collect();
            cue.block = true;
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

    /// Same bytes as Python `json.dumps(rows, sort_keys=True, separators=(",", ":"))`.
    pub fn dumps(&self) -> String {
        let mut out = String::from("[");
        for (i, cid) in self.order().iter().enumerate() {
            let cue = &self.cues[cid];
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"block\":");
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
            out.push_str(",\"id\":");
            write_json_string(&mut out, cid);
            out.push_str(",\"number\":");
            write_json_string(&mut out, &cue.number);
            if let Some(t) = cue.timing {
                out.push_str(&format!(
                    ",\"timing\":{{\"curve\":\"{}\",\"delay_us\":{},\"down_us\":{},\"up_us\":{}}}",
                    t.curve.name(),
                    t.delay_us,
                    t.down_us,
                    t.up_us
                ));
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
            }
            let id = field("id")?.as_str().ok_or(Error::EmptyText("cue id"))?;
            let number = field("number")?.as_str().ok_or(Error::InvalidNumber)?;
            list.add_cue(id, number, &changes)?;
            if let Some(cue) = list.cues.get_mut(id) {
                cue.block = block;
            }
            list.set_timing(id, load_timing(obj.get("timing"))?)?;
            let follow = match obj.get("follow_us") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_i64().ok_or(Error::InvalidTime)?),
            };
            list.set_follow(id, follow)?;
        }
        Ok(list)
    }
}
