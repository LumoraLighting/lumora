//! Fixture registry with stable IDs independent of user-visible numbers.
//! Port of `lumora/fixtures.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

use crate::text::write_json_string;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidNumber,
    DuplicateId,
    DuplicateNumber,
    UnknownId,
    EmptyId,
    Parse(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidNumber => write!(f, "fixture number must be a positive integer"),
            Error::DuplicateId => write!(f, "duplicate stable id"),
            Error::DuplicateNumber => write!(f, "duplicate fixture number"),
            Error::UnknownId => write!(f, "unknown stable id"),
            Error::EmptyId => write!(f, "stable id must not be empty"),
            Error::Parse(m) => write!(f, "invalid registry text: {m}"),
        }
    }
}

impl std::error::Error for Error {}

fn check_number(number: u64) -> Result<(), Error> {
    if number < 1 {
        Err(Error::InvalidNumber)
    } else {
        Ok(())
    }
}

/// Object entries in source order; repeated keys are kept so they can be rejected.
struct Pairs(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Pairs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Pairs;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Pairs, A::Error> {
                let mut v = Vec::new();
                while let Some(kv) = m.next_entry::<String, Value>()? {
                    v.push(kv);
                }
                Ok(Pairs(v))
            }
        }
        d.deserialize_map(V)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixtureRegistry {
    numbers: BTreeMap<String, u64>, // stable id -> fixture number
}

impl FixtureRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Unlike Python, the stable id is required (no random id generation).
    pub fn add(&mut self, number: u64, stable_id: &str) -> Result<(), Error> {
        check_number(number)?;
        if stable_id.is_empty() {
            return Err(Error::EmptyId);
        }
        if self.numbers.contains_key(stable_id) {
            return Err(Error::DuplicateId);
        }
        if self.numbers.values().any(|&n| n == number) {
            return Err(Error::DuplicateNumber);
        }
        self.numbers.insert(stable_id.to_string(), number);
        Ok(())
    }

    pub fn number(&self, stable_id: &str) -> Option<u64> {
        self.numbers.get(stable_id).copied()
    }

    /// mapping: stable id -> new number. Applied atomically.
    pub fn renumber(&mut self, mapping: &BTreeMap<String, u64>) -> Result<(), Error> {
        let mut new = self.numbers.clone();
        new.extend(mapping.iter().map(|(k, v)| (k.clone(), *v)));
        if mapping.keys().any(|k| !self.numbers.contains_key(k)) {
            return Err(Error::UnknownId);
        }
        for &n in mapping.values() {
            check_number(n)?;
        }
        let distinct: BTreeSet<u64> = new.values().copied().collect();
        if distinct.len() != new.len() {
            return Err(Error::DuplicateNumber);
        }
        self.numbers = new;
        Ok(())
    }

    /// Same bytes as Python `json.dumps(..., sort_keys=True)`.
    pub fn dumps(&self) -> String {
        let mut out = String::from("{");
        for (i, (id, n)) in self.numbers.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            write_json_string(&mut out, id);
            out.push_str(": ");
            out.push_str(&n.to_string());
        }
        out.push('}');
        out
    }

    pub fn loads(text: &str) -> Result<Self, Error> {
        let Pairs(pairs) = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        let ids: BTreeSet<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
        if ids.len() != pairs.len() {
            return Err(Error::DuplicateId);
        }
        let mut reg = Self::new();
        for (id, value) in &pairs {
            let number = value.as_u64().ok_or(Error::InvalidNumber)?;
            reg.add(number, id)?;
        }
        Ok(reg)
    }
}
