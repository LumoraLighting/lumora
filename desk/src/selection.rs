//! Ordered fixture selections and named groups.
//! Port of `lumora/selection.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

use lumora_engine::text::write_json_string;

/// `groups` refuses to build more groups than this, so a huge count cannot
/// exhaust memory. Python has no such limit.
pub const MAX_GROUPS: i64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    EmptyId,
    DuplicateId,
    AlreadySelected,
    NotSelected,
    /// An integer argument was below its minimum.
    InvalidInt(&'static str, i64),
    TooManyGroups,
    EmptyName,
    UnknownGroup,
    Parse(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyId => write!(f, "fixture id must be a non-empty string"),
            Error::DuplicateId => write!(f, "duplicate fixture id"),
            Error::AlreadySelected => write!(f, "fixture already selected"),
            Error::NotSelected => write!(f, "fixture not selected"),
            Error::InvalidInt(n, min) => write!(f, "{n} must be an integer >= {min}"),
            Error::TooManyGroups => write!(f, "group count too large"),
            Error::EmptyName => write!(f, "group name must be a non-empty string"),
            Error::UnknownGroup => write!(f, "unknown group"),
            Error::Parse(m) => write!(f, "invalid groups text: {m}"),
        }
    }
}

impl std::error::Error for Error {}

fn check_int(v: i64, name: &'static str, min: i64) -> Result<usize, Error> {
    if v < min {
        return Err(Error::InvalidInt(name, min));
    }
    // Only fails on targets narrower than 64 bits; clamping is harmless there.
    Ok(usize::try_from(v).unwrap_or(usize::MAX))
}

fn unique_ids<I>(ids: I) -> Result<Vec<String>, Error>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let ids: Vec<String> = ids.into_iter().map(|i| i.as_ref().to_string()).collect();
    if ids.iter().any(|i| i.is_empty()) {
        return Err(Error::EmptyId);
    }
    let distinct: BTreeSet<&String> = ids.iter().collect();
    if distinct.len() != ids.len() {
        return Err(Error::DuplicateId);
    }
    Ok(ids)
}

/// An ordered list of unique stable fixture IDs.
///
/// Mutators (`add`, `remove`) leave the selection unchanged on error. All
/// other operations return new values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    ids: Vec<String>,
}

impl Selection {
    pub fn new<I>(ids: I) -> Result<Self, Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        Ok(Selection {
            ids: unique_ids(ids)?,
        })
    }

    pub fn ids(&self) -> Vec<String> {
        self.ids.clone()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Append an ID at the end. Duplicates are rejected.
    pub fn add(&mut self, fixture_id: &str) -> Result<(), Error> {
        if fixture_id.is_empty() {
            return Err(Error::EmptyId);
        }
        if self.ids.iter().any(|i| i == fixture_id) {
            return Err(Error::AlreadySelected);
        }
        self.ids.push(fixture_id.to_string());
        Ok(())
    }

    /// Remove an ID, keeping the order of the rest.
    pub fn remove(&mut self, fixture_id: &str) -> Result<(), Error> {
        let pos = self
            .ids
            .iter()
            .position(|i| i == fixture_id)
            .ok_or(Error::NotSelected)?;
        self.ids.remove(pos);
        Ok(())
    }

    pub fn reverse(&self) -> Selection {
        Selection {
            ids: self.ids.iter().rev().cloned().collect(),
        }
    }

    /// Items at positions offset, offset+n, ... (n >= 1, offset >= 0).
    pub fn every_nth(&self, n: i64, offset: i64) -> Result<Selection, Error> {
        let n = check_int(n, "n", 1)?;
        let offset = check_int(offset, "offset", 0)?;
        Ok(Selection {
            ids: self.ids.iter().skip(offset).step_by(n).cloned().collect(),
        })
    }

    /// Consecutive lists of `size` IDs (size >= 1); the last may be shorter.
    pub fn blocks(&self, size: i64) -> Result<Vec<Vec<String>>, Error> {
        let size = check_int(size, "size", 1)?;
        Ok(self.ids.chunks(size).map(<[String]>::to_vec).collect())
    }

    /// Exactly `count` consecutive lists (count >= 1). The first `len % count`
    /// groups hold one extra ID. Trailing groups are empty if count > len.
    pub fn groups(&self, count: i64) -> Result<Vec<Vec<String>>, Error> {
        let n = check_int(count, "count", 1)?;
        if count > MAX_GROUPS {
            return Err(Error::TooManyGroups);
        }
        let (q, r) = (self.ids.len() / n, self.ids.len() % n);
        let mut out = Vec::with_capacity(n);
        let mut start = 0;
        for g in 0..n {
            let end = start + q + usize::from(g < r);
            out.push(self.ids[start..end].to_vec());
            start = end;
        }
        Ok(out)
    }

    /// (left, centre, right), symmetric about the middle. `right` is the last
    /// n/2 IDs in reverse; `centre` is the middle ID when n is odd.
    #[allow(clippy::type_complexity)]
    pub fn wings(&self) -> (Vec<String>, Vec<String>, Vec<String>) {
        let n = self.ids.len();
        let half = n / 2;
        let left = self.ids[..half].to_vec();
        let right = self.ids[n - half..].iter().rev().cloned().collect();
        let centre = if n % 2 == 1 {
            vec![self.ids[half].clone()]
        } else {
            Vec::new()
        };
        (left, centre, right)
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

/// Named groups of stable IDs, each keeping its order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedGroups {
    groups: BTreeMap<String, Vec<String>>,
}

impl NamedGroups {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create or replace a group. Duplicate IDs are rejected.
    pub fn set<I>(&mut self, name: &str, ids: I) -> Result<(), Error>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        let ids = unique_ids(ids)?;
        self.groups.insert(name.to_string(), ids);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Result<Vec<String>, Error> {
        self.groups.get(name).cloned().ok_or(Error::UnknownGroup)
    }

    pub fn remove(&mut self, name: &str) -> Result<(), Error> {
        self.groups
            .remove(name)
            .map(|_| ())
            .ok_or(Error::UnknownGroup)
    }

    /// Group names, sorted.
    pub fn names(&self) -> Vec<String> {
        self.groups.keys().cloned().collect()
    }

    /// Same bytes as Python `json.dumps(..., separators=(",", ":"))` with sorted names.
    pub fn dumps(&self) -> String {
        let mut out = String::from("{");
        for (i, (name, ids)) in self.groups.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_json_string(&mut out, name);
            out.push_str(":[");
            for (j, id) in ids.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                write_json_string(&mut out, id);
            }
            out.push(']');
        }
        out.push('}');
        out
    }

    /// Parse `dumps` output. Duplicate group names or IDs are errors.
    pub fn loads(text: &str) -> Result<Self, Error> {
        let Pairs(pairs) = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        let names: BTreeSet<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
        if names.len() != pairs.len() {
            return Err(Error::Parse("duplicate group name".to_string()));
        }
        let mut groups = Self::new();
        for (name, value) in &pairs {
            let list = value
                .as_array()
                .ok_or_else(|| Error::Parse("group ids must be a list".to_string()))?;
            let ids = list
                .iter()
                .map(|v| v.as_str().ok_or(Error::EmptyId))
                .collect::<Result<Vec<_>, _>>()?;
            groups.set(name, ids)?;
        }
        Ok(groups)
    }
}
