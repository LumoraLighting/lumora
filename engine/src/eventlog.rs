//! Persistent append-only event log with undo and redo (JSON Lines).
//! Port of `lumora/eventlog.py`; the file format is identical.
//!
//! Each line: `{"payload":..,"seq":n,"ts":number,"type":str,"v":1}` with keys
//! sorted, compact separators and ASCII-only output, as `json.dumps` writes it.
//!
//! Known limits against Python (see the pull request): integers beyond 64 bits
//! load as floats, and `NaN`/`Infinity` literals or lone surrogates in a stored
//! payload are rejected as corrupt, where Python accepts them.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Number, Value};

use crate::text::write_json_string;

pub const VERSION: u64 = 1;
pub const UNDO: &str = "undo";
pub const REDO: &str = "redo";
/// Arrays and objects nested in each other, counting the event object itself.
/// serde_json refuses to parse more, so never write them.
const MAX_NESTING: usize = 127;

#[derive(Debug)]
pub enum Error {
    InvalidEventType,
    InvalidPayload,
    NothingToUndo,
    NothingToRedo,
    Corrupt(String),
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidEventType => write!(f, "invalid event type"),
            Error::InvalidPayload => write!(f, "payload must be JSON serializable"),
            Error::NothingToUndo => write!(f, "nothing to undo"),
            Error::NothingToRedo => write!(f, "nothing to redo"),
            Error::Corrupt(m) => write!(f, "corrupt event log: {m}"),
            Error::Io(e) => write!(f, "event log I/O error: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub etype: String,
    pub payload: Value,
    pub ts: Number,
}

impl Event {
    /// The event as the JSON object stored on disk.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("v".into(), Value::from(VERSION));
        m.insert("seq".into(), Value::from(self.seq));
        m.insert("type".into(), Value::from(self.etype.clone()));
        m.insert("payload".into(), self.payload.clone());
        m.insert("ts".into(), Value::Number(self.ts.clone()));
        Value::Object(m)
    }
}

// -- JSON text identical to Python's json.dumps(sort_keys, compact) ----------

/// `repr(float)` as Python prints it.
fn py_float(f: f64) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let sci = format!("{:e}", f.abs());
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let decpt = exp.parse::<i32>().unwrap_or(0) + 1;
    let n = digits.len() as i32;
    let mut out = String::new();
    if f < 0.0 {
        out.push('-');
    }
    if -4 < decpt && decpt <= 16 {
        if decpt <= 0 {
            out.push_str("0.");
            out.extend(std::iter::repeat_n('0', (-decpt) as usize));
            out.push_str(&digits);
        } else if decpt >= n {
            out.push_str(&digits);
            out.extend(std::iter::repeat_n('0', (decpt - n) as usize));
            out.push_str(".0");
        } else {
            out.push_str(&digits[..decpt as usize]);
            out.push('.');
            out.push_str(&digits[decpt as usize..]);
        }
    } else {
        out.push_str(&digits[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let e = decpt - 1;
        out.push('e');
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", e.abs()));
    }
    out
}

fn write_number(out: &mut String, n: &Number) {
    if let Some(i) = n.as_i64() {
        out.push_str(&i.to_string());
    } else if let Some(u) = n.as_u64() {
        out.push_str(&u.to_string());
    } else {
        out.push_str(&py_float(n.as_f64().unwrap_or(0.0)));
    }
}

fn write_value(out: &mut String, v: &Value, depth: usize) -> Result<(), Error> {
    if depth >= MAX_NESTING && matches!(v, Value::Array(_) | Value::Object(_)) {
        return Err(Error::InvalidPayload);
    }
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(out, n),
        Value::String(s) => write_json_string(out, s),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, x, depth + 1)?;
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_string(out, k);
                out.push(':');
                write_value(out, &m[k], depth + 1)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn line_for(ev: &Event) -> Result<String, Error> {
    let mut out = String::new();
    write_value(&mut out, &ev.to_value(), 0)?;
    out.push('\n');
    Ok(out)
}

// -- log ---------------------------------------------------------------------

#[derive(Debug)]
pub struct EventLog {
    path: PathBuf,
    events: Vec<Event>,           // every event, including undo/redo
    active: Vec<usize>,           // indexes into events, oldest first
    redo: Vec<usize>,             // indexes, most recently undone last
    good_size: u64,               // bytes of valid complete lines
    dirty: bool,                  // a failed write may have left bytes behind
    ignored_tail: Option<String>, // text of an incomplete final line, if any
}

fn corrupt<T>(msg: String) -> Result<T, Error> {
    Err(Error::Corrupt(msg))
}

/// Mirrors `EventLog._apply` on scratch stacks.
fn apply(
    etype: &str,
    index: usize,
    active: &mut Vec<usize>,
    redo: &mut Vec<usize>,
    wher: &str,
) -> Result<(), Error> {
    if etype == UNDO {
        match active.pop() {
            Some(i) => redo.push(i),
            None => return corrupt(format!("{wher} undoes nothing")),
        }
    } else if etype == REDO {
        match redo.pop() {
            Some(i) => active.push(i),
            None => return corrupt(format!("{wher} redoes nothing")),
        }
    } else {
        active.push(index);
        redo.clear();
    }
    Ok(())
}

fn parse_line(raw: &[u8], n: usize, expected_seq: u64) -> Result<Event, Error> {
    let v: Value = match serde_json::from_slice(raw) {
        Ok(v) => v,
        Err(_) => return corrupt(format!("line {n} is not valid JSON")),
    };
    let malformed = || Error::Corrupt(format!("line {n} is malformed"));
    let Value::Object(mut m) = v else {
        return Err(malformed());
    };
    if m.len() != 5 {
        return Err(malformed());
    }
    let mut take = |k: &str| m.remove(k).ok_or_else(malformed);
    let (ver, seq, etype, payload, ts) = (
        take("v")?,
        take("seq")?,
        take("type")?,
        take("payload")?,
        take("ts")?,
    );
    // Python compares `v != 1`, so 1.0 and true are accepted there too.
    let ver_ok = match &ver {
        Value::Bool(b) => *b,
        Value::Number(x) => x.as_f64() == Some(1.0),
        _ => false,
    };
    let etype = match etype {
        Value::String(s) if !s.is_empty() => s,
        _ => return Err(malformed()),
    };
    if !ver_ok {
        return Err(malformed());
    }
    let Value::Number(ts) = ts else {
        return corrupt("timestamp must be a finite number".into());
    };
    match seq.as_u64() {
        Some(s) if matches!(seq, Value::Number(_)) && s == expected_seq => {}
        _ => {
            return corrupt(format!(
                "line {n} has an unexpected sequence, expected {expected_seq}"
            ))
        }
    }
    Ok(Event {
        seq: expected_seq,
        etype,
        payload,
        ts,
    })
}

impl EventLog {
    /// Open the log at `path`, replaying it if it exists.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref().to_path_buf();
        let mut log = EventLog {
            path,
            events: Vec::new(),
            active: Vec::new(),
            redo: Vec::new(),
            good_size: 0,
            dirty: false,
            ignored_tail: None,
        };
        if log.path.exists() {
            log.load()?;
        }
        Ok(log)
    }

    fn load(&mut self) -> Result<(), Error> {
        let data = fs::read(&self.path)?;
        let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let (complete, tail) = data.split_at(end);
        let (mut events, mut active, mut redo) = (Vec::new(), Vec::new(), Vec::new());
        if !complete.is_empty() {
            for (i, raw) in complete[..end - 1].split(|b| *b == b'\n').enumerate() {
                let n = i + 1;
                let ev = parse_line(raw, n, events.len() as u64 + 1)?;
                apply(
                    &ev.etype,
                    events.len(),
                    &mut active,
                    &mut redo,
                    &format!("line {n}"),
                )?;
                events.push(ev);
            }
        }
        self.events = events;
        self.active = active;
        self.redo = redo;
        self.good_size = end as u64;
        if !tail.is_empty() {
            self.ignored_tail = Some(String::from_utf8_lossy(tail).into_owned());
        }
        Ok(())
    }

    fn write(&mut self, line: &str) -> Result<(), Error> {
        // Append mode does not truncate; drop any incomplete tail first.
        let dirty = self.dirty || self.ignored_tail.is_some();
        self.dirty = true;
        let good = self.good_size;
        let result = (|| -> std::io::Result<()> {
            let mut f = OpenOptions::new()
                .append(true)
                .create(true)
                .open(&self.path)?;
            if dirty {
                f.set_len(good)?;
            }
            f.write_all(line.as_bytes())?;
            f.flush()?;
            f.sync_all()
        })();
        if let Err(e) = result {
            // The event is rejected, so it must not reappear on reopen. If
            // this also fails, `dirty` makes the next write remove leftovers.
            let _ = OpenOptions::new()
                .write(true)
                .open(&self.path)
                .and_then(|f| f.set_len(good));
            return Err(Error::Io(e));
        }
        self.dirty = false;
        self.good_size += line.len() as u64;
        self.ignored_tail = None;
        Ok(())
    }

    fn record(&mut self, etype: &str, payload: Value, ts: Number) -> Result<u64, Error> {
        let ev = Event {
            seq: self.events.len() as u64 + 1,
            etype: etype.to_string(),
            payload,
            ts,
        };
        let line = line_for(&ev)?;
        // Validate on copies so a rejected event changes nothing.
        let (mut active, mut redo) = (self.active.clone(), self.redo.clone());
        apply(
            etype,
            self.events.len(),
            &mut active,
            &mut redo,
            "new event",
        )?;
        self.write(&line)?;
        let seq = ev.seq;
        self.events.push(ev);
        self.active = active;
        self.redo = redo;
        Ok(seq)
    }

    pub fn append(&mut self, etype: &str, payload: Value, ts: Number) -> Result<u64, Error> {
        if etype.is_empty() || etype == UNDO || etype == REDO {
            return Err(Error::InvalidEventType);
        }
        self.record(etype, payload, ts)
    }

    pub fn undo(&mut self, ts: Number) -> Result<u64, Error> {
        if self.active.is_empty() {
            return Err(Error::NothingToUndo);
        }
        self.record(UNDO, Value::Null, ts)
    }

    pub fn redo(&mut self, ts: Number) -> Result<u64, Error> {
        if self.redo.is_empty() {
            return Err(Error::NothingToRedo);
        }
        self.record(REDO, Value::Null, ts)
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Text of an incomplete final line found on open, until the next write.
    pub fn ignored_tail(&self) -> Option<&str> {
        self.ignored_tail.as_deref()
    }

    pub fn active_events(&self) -> Vec<Event> {
        self.active
            .iter()
            .map(|i| self.events[*i].clone())
            .collect()
    }

    pub fn can_undo(&self) -> bool {
        !self.active.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Fold active events: `state = reducer(state, event)`.
    pub fn state<S: Clone>(&self, mut reducer: impl FnMut(S, &Event) -> S, initial: &S) -> S {
        let mut state = initial.clone();
        for i in &self.active {
            state = reducer(state, &self.events[*i]);
        }
        state
    }
}
