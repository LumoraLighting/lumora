//! Virtual patch: maps stable fixture IDs to universe/address ranges.
//! Port of `lumora/patch.py`.
//!
//! A fixture with several start addresses has a range for each, called its parts
//! 1, 2 and so on. Most fixtures only have part 1.

use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value;

use crate::text::write_json_string;

pub const UNIVERSE_SIZE: u64 = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidFixtureId,
    AlreadyPatched,
    InvalidUniverse,
    InvalidChannels,
    InvalidAddress,
    InvalidPart,
    Collision(String),
    Parse(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidFixtureId => write!(f, "fixture id must be a non-empty string"),
            Error::AlreadyPatched => write!(f, "fixture already patched"),
            Error::InvalidUniverse => write!(f, "universe must be an integer >= 1"),
            Error::InvalidChannels => write!(f, "channels must be an integer >= 1"),
            Error::InvalidAddress => write!(f, "address range outside 1..512"),
            Error::InvalidPart => write!(f, "part must be an integer >= 1"),
            Error::Collision(other) => write!(f, "channel collision with {other}"),
            Error::Parse(m) => write!(f, "invalid patch text: {m}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub fixture: String,
    pub universe: u64,
    pub address: u64,
    pub channels: u64,
    pub part: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    // (fixture id, part) -> (universe, address, channels)
    entries: BTreeMap<(String, u64), (u64, u64, u64)>,
}

impl Patch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(
        &mut self,
        fixture_id: &str,
        universe: u64,
        address: u64,
        channels: u64,
    ) -> Result<(), Error> {
        self.add_part(fixture_id, 1, universe, address, channels)
    }

    pub fn add_part(
        &mut self,
        fixture_id: &str,
        part: u64,
        universe: u64,
        address: u64,
        channels: u64,
    ) -> Result<(), Error> {
        if fixture_id.is_empty() {
            return Err(Error::InvalidFixtureId);
        }
        if part < 1 {
            return Err(Error::InvalidPart);
        }
        let key = (fixture_id.to_string(), part);
        if self.entries.contains_key(&key) {
            return Err(Error::AlreadyPatched);
        }
        if universe < 1 {
            return Err(Error::InvalidUniverse);
        }
        if channels < 1 {
            return Err(Error::InvalidChannels);
        }
        let end = address.checked_add(channels - 1);
        if address < 1 || end.is_none_or(|e| e > UNIVERSE_SIZE) {
            return Err(Error::InvalidAddress);
        }
        for ((other, _), &(u, a, c)) in &self.entries {
            if u == universe && address < a + c && a < address + channels {
                return Err(Error::Collision(other.clone()));
            }
        }
        self.entries.insert(key, (universe, address, channels));
        Ok(())
    }

    /// Where part 1 is.
    pub fn get(&self, fixture_id: &str) -> Option<(u64, u64, u64)> {
        self.entries.get(&(fixture_id.to_string(), 1)).copied()
    }

    /// Snapshot of the parts of a fixture, in order.
    pub fn parts(&self, fixture_id: &str) -> Vec<Entry> {
        let mut parts = self.entries();
        parts.retain(|e| e.fixture == fixture_id);
        parts.sort_by_key(|e| e.part);
        parts
    }

    /// Snapshot of all parts, sorted by universe, address, channels, then id.
    pub fn entries(&self) -> Vec<Entry> {
        let mut rows: Vec<Entry> = self
            .entries
            .iter()
            .map(|((f, part), &(u, a, c))| Entry {
                fixture: f.clone(),
                universe: u,
                address: a,
                channels: c,
                part: *part,
            })
            .collect();
        rows.sort_by(|x, y| {
            (x.universe, x.address, x.channels, &x.fixture)
                .cmp(&(y.universe, y.address, y.channels, &y.fixture))
        });
        rows
    }

    /// Same bytes as the Python `Patch.dumps`.
    pub fn dumps(&self) -> String {
        let mut out = String::from("[");
        for (i, e) in self.entries().iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"address\":");
            out.push_str(&e.address.to_string());
            out.push_str(",\"channels\":");
            out.push_str(&e.channels.to_string());
            out.push_str(",\"fixture\":");
            write_json_string(&mut out, &e.fixture);
            if e.part > 1 {
                out.push_str(&format!(",\"part\":{}", e.part));
            }
            out.push_str(",\"universe\":");
            out.push_str(&e.universe.to_string());
            out.push('}');
        }
        out.push(']');
        out
    }

    pub fn loads(text: &str) -> Result<Self, Error> {
        let parse = |m: &str| Error::Parse(m.to_string());
        let value: Value = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        let rows = value.as_array().ok_or_else(|| parse("expected an array"))?;
        let mut patch = Self::new();
        for row in rows {
            let obj = row
                .as_object()
                .ok_or_else(|| parse("row must be an object"))?;
            let field = |k: &str| {
                obj.get(k)
                    .ok_or_else(|| Error::Parse(format!("missing {k}")))
            };
            let fixture = field("fixture")?.as_str().ok_or(Error::InvalidFixtureId)?;
            let universe = field("universe")?.as_u64().ok_or(Error::InvalidUniverse)?;
            let address = field("address")?.as_u64().ok_or(Error::InvalidAddress)?;
            let channels = field("channels")?.as_u64().ok_or(Error::InvalidChannels)?;
            let part = match obj.get("part") {
                None => 1,
                Some(p) => p.as_u64().ok_or(Error::InvalidPart)?,
            };
            patch.add_part(fixture, part, universe, address, channels)?;
        }
        Ok(patch)
    }
}
