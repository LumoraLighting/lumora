//! Virtual patch: maps stable fixture IDs to universe/address ranges.
//! Port of `lumora/patch.py`.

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
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    // fixture id -> (universe, address, channels)
    entries: BTreeMap<String, (u64, u64, u64)>,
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
        if fixture_id.is_empty() {
            return Err(Error::InvalidFixtureId);
        }
        if self.entries.contains_key(fixture_id) {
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
        for (other, &(u, a, c)) in &self.entries {
            if u == universe && address < a + c && a < address + channels {
                return Err(Error::Collision(other.clone()));
            }
        }
        self.entries
            .insert(fixture_id.to_string(), (universe, address, channels));
        Ok(())
    }

    pub fn get(&self, fixture_id: &str) -> Option<(u64, u64, u64)> {
        self.entries.get(fixture_id).copied()
    }

    /// Snapshot sorted by universe, address, channels, then id.
    pub fn entries(&self) -> Vec<Entry> {
        let mut rows: Vec<Entry> = self
            .entries
            .iter()
            .map(|(f, &(u, a, c))| Entry {
                fixture: f.clone(),
                universe: u,
                address: a,
                channels: c,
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
            patch.add(fixture, universe, address, channels)?;
        }
        Ok(patch)
    }
}
