//! Value merging: resolves 16-bit values per (fixture id, attribute).
//! Port of `lumora/merge.py`.
//!
//! Highest source priority wins. Among sources with equal priority the
//! attribute's mode decides: "htp" (highest), "ltp" (highest activation
//! counter, never the clock) or "lowest". Remaining ties go to the
//! lexicographically smallest source id. An active programmer value
//! overrides all playback. Every result carries its winning source.
//!
//! All maps are ordered, so results never depend on hash iteration order.

use std::collections::BTreeMap;
use std::fmt;

/// Reserved source id of programmer values.
pub const PROGRAMMER: &str = "programmer";
pub const MAX_VALUE: i64 = 65535;

/// (fixture id, attribute)
pub type Key = (String, String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Htp,
    Ltp,
    Lowest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    EmptyText(&'static str),
    InvalidMode,
    ReservedSource,
    UnknownSource,
    InvalidValue,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyText(name) => write!(f, "{name} must be a non-empty string"),
            Error::InvalidMode => write!(f, "mode must be one of htp, ltp, lowest"),
            Error::ReservedSource => write!(f, "source id is reserved"),
            Error::UnknownSource => write!(f, "unknown source"),
            Error::InvalidValue => write!(f, "value must be 0..65535"),
        }
    }
}

impl std::error::Error for Error {}

fn name<'a>(v: &'a str, what: &'static str) -> Result<&'a str, Error> {
    if v.is_empty() {
        Err(Error::EmptyText(what))
    } else {
        Ok(v)
    }
}

fn level(v: i64) -> Result<u16, Error> {
    u16::try_from(v).map_err(|_| Error::InvalidValue)
}

#[derive(Debug, Clone, Default)]
pub struct Merger {
    priority: BTreeMap<String, i64>,
    // (fixture, attribute) -> source -> (value, activation)
    values: BTreeMap<Key, BTreeMap<String, (u16, i64)>>,
    modes: BTreeMap<String, Mode>,
    programmer: BTreeMap<Key, u16>,
}

impl Merger {
    pub fn new() -> Self {
        Self::default()
    }

    /// `mode` is "htp", "ltp" or "lowest".
    pub fn set_mode(&mut self, attribute: &str, mode: &str) -> Result<(), Error> {
        name(attribute, "attribute")?;
        let mode = match mode {
            "htp" => Mode::Htp,
            "ltp" => Mode::Ltp,
            "lowest" => Mode::Lowest,
            _ => return Err(Error::InvalidMode),
        };
        self.modes.insert(attribute.to_string(), mode);
        Ok(())
    }

    /// Adds a source or changes its priority.
    pub fn add_source(&mut self, source: &str, priority: i64) -> Result<(), Error> {
        if name(source, "source")? == PROGRAMMER {
            return Err(Error::ReservedSource);
        }
        self.priority.insert(source.to_string(), priority);
        Ok(())
    }

    pub fn set_value(
        &mut self,
        source: &str,
        fixture: &str,
        attribute: &str,
        value: i64,
        activation: i64,
    ) -> Result<(), Error> {
        if !self.priority.contains_key(source) {
            return Err(Error::UnknownSource);
        }
        name(fixture, "fixture id")?;
        name(attribute, "attribute")?;
        let value = level(value)?;
        self.values
            .entry((fixture.to_string(), attribute.to_string()))
            .or_default()
            .insert(source.to_string(), (value, activation));
        Ok(())
    }

    /// Removing an unknown value is not an error.
    pub fn clear_value(&mut self, source: &str, fixture: &str, attribute: &str) {
        let key = (fixture.to_string(), attribute.to_string());
        if let Some(sources) = self.values.get_mut(&key) {
            sources.remove(source);
            if sources.is_empty() {
                self.values.remove(&key);
            }
        }
    }

    pub fn set_programmer(
        &mut self,
        fixture: &str,
        attribute: &str,
        value: i64,
    ) -> Result<(), Error> {
        name(fixture, "fixture id")?;
        name(attribute, "attribute")?;
        let value = level(value)?;
        self.programmer
            .insert((fixture.to_string(), attribute.to_string()), value);
        Ok(())
    }

    /// Clear matching programmer values. `None` matches everything.
    pub fn clear_programmer(&mut self, fixture: Option<&str>, attribute: Option<&str>) {
        self.programmer.retain(|(f, a), _| {
            fixture.is_some_and(|x| x != f) || attribute.is_some_and(|x| x != a)
        });
    }

    /// (fixture, attribute) -> (value, winning source).
    pub fn resolve(&self) -> BTreeMap<Key, (u16, String)> {
        let mut out = BTreeMap::new();
        for (key, sources) in &self.values {
            let prio = |s: &String| self.priority.get(s).copied().unwrap_or(i64::MIN);
            let Some(top) = sources.keys().map(prio).max() else {
                continue;
            };
            let mode = self.modes.get(&key.1).copied().unwrap_or(Mode::Htp);
            let winner = sources.iter().filter(|(s, _)| prio(s) == top).min_by(
                |(sa, &(va, aa)), (sb, &(vb, ab))| match mode {
                    Mode::Htp => vb.cmp(&va).then_with(|| sa.cmp(sb)),
                    Mode::Lowest => va.cmp(&vb).then_with(|| sa.cmp(sb)),
                    Mode::Ltp => ab.cmp(&aa).then_with(|| sa.cmp(sb)),
                },
            );
            if let Some((s, &(v, _))) = winner {
                out.insert(key.clone(), (v, s.clone()));
            }
        }
        for (key, &v) in &self.programmer {
            out.insert(key.clone(), (v, PROGRAMMER.to_string()));
        }
        out
    }
}
