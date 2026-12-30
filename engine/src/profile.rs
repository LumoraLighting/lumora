//! Fixture profiles and frame rendering. Port of `lumora/profile.py`.
//!
//! A fixture that mixes red, green and blue has the attributes cyan, magenta
//! and yellow like any other, listed as `inverted`: the channel is full when the
//! attribute is zero. One without a dimmer channel lists the attributes that its
//! `dimmer` scales as `dimmed`. It then has that attribute, with default 0.
//!
//! The attributes of the cells of an LED bar are called `cyan.1`, `cyan.2` and so
//! on, see [`crate::cells`]. If `dimmed` lists one of cell 3, that cell gets a
//! `dimmer.3`, full by default. The `dimmer` of the whole bar scales it too,
//! unless that is a channel, because then the fixture does it.
//!
//! A fixture with several start addresses lists the number of channels at each of
//! them in `parts`. The offsets go on from one part to the next: with parts
//! `[24, 1]`, offset 25 is the first channel at the second address.
//!
//! An attribute can tell what it is in real life with `physical`: what the values 0
//! and 65535 stand for, in degrees (`deg`) or kelvin (`K`). What is between them
//! follows a straight line. Nothing that is sent depends on it.
//!
//! A [`Renderer`] validates a patch and its profiles once; `draw` then fills
//! caller-owned buffers from numbers alone.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use serde_json::Value;

use crate::cells;
use crate::patch::{Patch, UNIVERSE_SIZE};
use crate::shown::Names;
use crate::text::write_json_string;

pub const MAX_VALUE: u64 = 65535;
/// Bytes per DMX frame.
pub const FRAME_SIZE: usize = 512;

/// One frame per patched universe.
pub type Frame = [u8; FRAME_SIZE];
/// Values keyed by fixture id, then attribute name.
pub type Values = BTreeMap<String, BTreeMap<String, u64>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidText(&'static str),
    InvalidChannels,
    /// `parts` is not two or more numbers that add up to `channels`.
    InvalidParts,
    InvalidOffset,
    DuplicateAttribute,
    ChannelUsedTwice,
    InvalidLevel,
    UnknownFixture,
    MissingProfile,
    UnknownAttribute,
    LockedAttribute,
    UnknownTransition,
    /// `inverted` or `dimmed` names something it cannot.
    InvalidMixing,
    /// `physical` is not two different numbers and a unit that is known.
    InvalidPhysical,
    ChannelMismatch,
    BufferSize,
    Parse(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidText(n) => write!(f, "{n} must be a non-empty string"),
            Error::InvalidChannels => write!(f, "channels must be 1..512"),
            Error::InvalidParts => write!(f, "parts must be two or more, and add up to channels"),
            Error::InvalidOffset => write!(f, "offset outside channel count"),
            Error::DuplicateAttribute => write!(f, "duplicate attribute name"),
            Error::ChannelUsedTwice => write!(f, "channel used twice"),
            Error::InvalidLevel => write!(f, "value must be 0..65535"),
            Error::UnknownFixture => write!(f, "unknown fixture"),
            Error::MissingProfile => write!(f, "fixture without profile"),
            Error::UnknownAttribute => write!(f, "unknown attribute"),
            Error::LockedAttribute => write!(f, "attribute is locked"),
            Error::UnknownTransition => write!(f, "transition must be fade, snap or locked"),
            Error::InvalidMixing => write!(f, "inverted and dimmed must list attributes once, and dimmed ones have no dimmer channel"),
            Error::InvalidPhysical => write!(f, "physical must have different numbers in from and to, up to 100000, and the unit deg or K"),
            Error::ChannelMismatch => write!(f, "channel count differs from patch"),
            Error::BufferSize => write!(f, "frame buffer count differs from universe count"),
            Error::Parse(m) => write!(f, "invalid profile text: {m}"),
        }
    }
}

impl std::error::Error for Error {}

fn text(value: &str, name: &'static str) -> Result<(), Error> {
    if value.is_empty() {
        Err(Error::InvalidText(name))
    } else {
        Ok(())
    }
}

/// The attribute that `dimmed` profiles make themselves.
pub const DIMMER: &str = "dimmer";

/// How an attribute may change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Transition {
    #[default]
    Fade,
    /// Goes straight to a new value, never through the values between.
    Snap,
    /// Always renders the default; values are rejected.
    Locked,
}

impl Transition {
    fn name(self) -> &'static str {
        match self {
            Transition::Fade => "fade",
            Transition::Snap => "snap",
            Transition::Locked => "locked",
        }
    }
}

impl std::str::FromStr for Transition {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        [Transition::Fade, Transition::Snap, Transition::Locked]
            .into_iter()
            .find(|t| t.name() == s)
            .ok_or(Error::UnknownTransition)
    }
}

/// A unit of the real world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Degrees,
    Kelvin,
}

impl Unit {
    pub fn name(self) -> &'static str {
        match self {
            Unit::Degrees => "deg",
            Unit::Kelvin => "K",
        }
    }
}

/// What the ends of an attribute are in the real world. The first can be the
/// higher one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Physical {
    // Thousandths.
    from: i64,
    to: i64,
    unit: Unit,
}

impl Physical {
    pub fn new(from: f64, to: f64, unit: Unit) -> Result<Self, Error> {
        let whole = |v: f64| (v.abs() <= 100_000.0).then(|| (v * 1000.0 + 0.5).floor() as i64);
        match (whole(from), whole(to)) {
            (Some(from), Some(to)) if from != to => Ok(Self { from, to, unit }),
            _ => Err(Error::InvalidPhysical),
        }
    }

    /// At the values 0 and 65535.
    pub fn ends(&self) -> (f64, f64) {
        (self.from as f64 / 1000.0, self.to as f64 / 1000.0)
    }

    pub fn unit(&self) -> Unit {
        self.unit
    }

    pub fn at(&self, level: u16) -> f64 {
        let (from, to) = self.ends();
        from + (to - from) * f64::from(level) / MAX_VALUE as f64
    }

    /// The value that comes closest, or `None` outside the range.
    pub fn level(&self, real: f64) -> Option<u16> {
        let (from, to) = self.ends();
        let part = (real - from) / (to - from);
        let inside = (0.0..=1.0).contains(&part);
        inside.then(|| (part * MAX_VALUE as f64).round() as u16)
    }

    fn loads(value: &Value) -> Result<Self, Error> {
        let number = |k: &str| value.get(k).and_then(Value::as_f64);
        let unit = [Unit::Degrees, Unit::Kelvin]
            .into_iter()
            .find(|u| value.get("unit").and_then(Value::as_str) == Some(u.name()));
        match (number("from"), number("to"), unit) {
            (Some(from), Some(to), Some(unit)) => Self::new(from, to, unit),
            _ => Err(Error::InvalidPhysical),
        }
    }
}

/// An attribute row: coarse offset, optional fine offset (both 1-based) and a
/// 16-bit default, and how it may change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub coarse: u64,
    pub fine: Option<u64>,
    pub default: u64,
    pub transition: Transition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    manufacturer: String,
    model: String,
    mode: String,
    channels: u64,
    /// Channels at each start address.
    parts: Vec<u64>,
    // name -> (coarse, fine, default, transition)
    attrs: BTreeMap<String, (u64, Option<u64>, u64, Transition)>,
    inverted: BTreeSet<String>,
    /// With the dimmer of its cell, where the profile makes that.
    dimmed: BTreeMap<String, Option<String>>,
    /// Dimmers without a channel, and their defaults.
    made: BTreeMap<String, u64>,
    cells: Vec<u64>,
    physical: BTreeMap<String, Physical>,
    // Optional fixture-relative XYZ, stored as micrometres for exact round trips.
    cell_um: BTreeMap<u64, [i64; 3]>,
}

impl Profile {
    pub fn new(
        manufacturer: &str,
        model: &str,
        mode: &str,
        channels: u64,
        attributes: &[Attribute],
    ) -> Result<Self, Error> {
        Self::in_parts(manufacturer, model, mode, &[channels], attributes)
    }

    /// A fixture with this many channels at each of its start addresses.
    pub fn in_parts(
        manufacturer: &str,
        model: &str,
        mode: &str,
        parts: &[u64],
        attributes: &[Attribute],
    ) -> Result<Self, Error> {
        text(manufacturer, "manufacturer")?;
        text(model, "model")?;
        text(mode, "mode")?;
        let fits = |c: &u64| (1..=UNIVERSE_SIZE).contains(c);
        if parts.is_empty() || !parts.iter().all(fits) {
            return Err(Error::InvalidChannels);
        }
        let channels = parts.iter().sum();
        let mut attrs = BTreeMap::new();
        let mut used = BTreeSet::new();
        for a in attributes {
            text(&a.name, "attribute name")?;
            if attrs.contains_key(&a.name) {
                return Err(Error::DuplicateAttribute);
            }
            for off in std::iter::once(a.coarse).chain(a.fine) {
                if !(1..=channels).contains(&off) {
                    return Err(Error::InvalidOffset);
                }
                if !used.insert(off) {
                    return Err(Error::ChannelUsedTwice);
                }
            }
            if a.default > MAX_VALUE {
                return Err(Error::InvalidLevel);
            }
            attrs.insert(a.name.clone(), (a.coarse, a.fine, a.default, a.transition));
        }
        let cells: BTreeSet<u64> = attrs
            .keys()
            .filter_map(|n| cells::split(n))
            .map(|(_, cell)| cell)
            .collect();
        Ok(Self {
            manufacturer: manufacturer.to_string(),
            model: model.to_string(),
            mode: mode.to_string(),
            channels,
            parts: parts.to_vec(),
            attrs,
            inverted: BTreeSet::new(),
            dimmed: BTreeMap::new(),
            made: BTreeMap::new(),
            cells: cells.into_iter().collect(),
            physical: BTreeMap::new(),
            cell_um: BTreeMap::new(),
        })
    }

    /// The same profile, with what these attributes are in the real world.
    pub fn with_physical(mut self, all: BTreeMap<String, Physical>) -> Result<Self, Error> {
        if !all.keys().all(|n| self.attrs.contains_key(n)) {
            return Err(Error::UnknownAttribute);
        }
        self.physical = all;
        Ok(self)
    }

    pub fn physical(&self, attribute: &str) -> Option<Physical> {
        self.physical.get(attribute).copied()
    }

    /// The same profile with inverted and dimmed attributes.
    pub fn with_mixing(mut self, inverted: &[String], dimmed: &[String]) -> Result<Self, Error> {
        let set = |names: &[String]| {
            let set: BTreeSet<String> = names.iter().cloned().collect();
            let known = set.iter().all(|n| self.attrs.contains_key(n));
            (known && set.len() == names.len())
                .then_some(set)
                .ok_or(Error::InvalidMixing)
        };
        let (inverted, dimmed) = (set(inverted)?, set(dimmed)?);
        let whole = !dimmed.is_empty() && !self.attrs.contains_key(DIMMER);
        let mut made = BTreeMap::new();
        if whole {
            made.insert(DIMMER.to_string(), 0);
        }
        let mut scaled = BTreeMap::new();
        for name in dimmed {
            let cell = match cells::split(&name) {
                Some((attribute, cell)) if attribute != DIMMER => {
                    Some(cells::of(DIMMER, Some(cell)))
                }
                _ if whole => None,
                _ => return Err(Error::InvalidMixing),
            };
            if let Some(dimmer) = &cell {
                if self.attrs.contains_key(dimmer) {
                    return Err(Error::InvalidMixing);
                }
                made.insert(dimmer.clone(), MAX_VALUE);
            }
            scaled.insert(name, cell);
        }
        (self.inverted, self.dimmed, self.made) = (inverted, scaled, made);
        Ok(self)
    }

    /// Attach measured cell centres in micrometres.
    pub fn with_cell_um(mut self, places: BTreeMap<u64, [i64; 3]>) -> Result<Self, Error> {
        if places.iter().any(|(id, xyz)| {
            !self.cells.contains(id) || xyz.iter().any(|x| x.unsigned_abs() > 1_000_000_000)
        }) {
            return Err(Error::Parse("invalid cell position".into()));
        }
        self.cell_um = places;
        Ok(self)
    }

    /// The cell centre in metres relative to the fixture origin.
    pub fn cell_position(&self, id: u64) -> Option<[f64; 3]> {
        self.cell_um.get(&id).map(|p| p.map(|v| v as f64 / 1e6))
    }

    /// The numbers of the cells, in order. None for most fixtures.
    pub fn cells(&self) -> &[u64] {
        &self.cells
    }

    /// Manufacturer, model and mode.
    pub fn label(&self) -> String {
        format!("{} {}, {}", self.manufacturer, self.model, self.mode)
    }

    /// Everything that has a value: the rows, and dimmers without a channel.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let all = self.attrs.keys().chain(self.made.keys());
        all.map(String::as_str)
    }

    /// Attributes whose DMX representation is inverted by this profile.
    pub fn inverted(&self) -> impl Iterator<Item = &str> {
        self.inverted.iter().map(String::as_str)
    }

    /// At all its start addresses together.
    pub fn channels(&self) -> u64 {
        self.channels
    }

    /// Channels at each start address.
    pub fn parts(&self) -> &[u64] {
        &self.parts
    }

    /// Such as "26 channels", or "24 and 2 channels" at two start addresses.
    pub fn size(&self) -> String {
        let parts: Vec<String> = self.parts.iter().map(u64::to_string).collect();
        format!("{} channels", parts.join(" and "))
    }

    /// The attributes with channels, a snapshot sorted by name.
    pub fn attributes(&self) -> Vec<Attribute> {
        self.attrs
            .iter()
            .map(|(n, &(coarse, fine, default, transition))| Attribute {
                name: n.clone(),
                coarse,
                fine,
                default,
                transition,
            })
            .collect()
    }

    pub fn has(&self, attribute: &str) -> bool {
        self.made.contains_key(attribute) || self.attrs.contains_key(attribute)
    }

    pub fn default(&self, attribute: &str) -> Option<u64> {
        let made = self.made.get(attribute).copied();
        made.or_else(|| self.attrs.get(attribute).map(|a| a.2))
    }

    pub fn transition(&self, attribute: &str) -> Option<Transition> {
        if self.made.contains_key(attribute) {
            return Some(Transition::Fade);
        }
        self.attrs.get(attribute).map(|a| a.3)
    }

    /// Same bytes as the Python `Profile.dumps`.
    pub fn dumps(&self) -> String {
        let mut out = String::from("{\"attributes\":[");
        for (i, (name, &(coarse, fine, default, transition))) in self.attrs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"coarse\":");
            out.push_str(&coarse.to_string());
            out.push_str(",\"default\":");
            out.push_str(&default.to_string());
            out.push_str(",\"fine\":");
            match fine {
                Some(f) => out.push_str(&f.to_string()),
                None => out.push_str("null"),
            }
            out.push_str(",\"name\":");
            write_json_string(&mut out, name);
            if let Some(physical) = self.physical.get(name) {
                let (from, to) = physical.ends();
                let unit = physical.unit.name();
                out.push_str(&format!(
                    ",\"physical\":{{\"from\":{from},\"to\":{to},\"unit\":\"{unit}\"}}"
                ));
            }
            if transition != Transition::Fade {
                out.push_str(",\"transition\":");
                write_json_string(&mut out, transition.name());
            }
            out.push('}');
        }
        out.push(']');
        if !self.cell_um.is_empty() {
            out.push_str(r#","cell_um":"#);
            out.push_str(&serde_json::to_string(&self.cell_um).expect("integer coordinates"));
        }
        out.push_str(r#","channels":"#);
        out.push_str(&self.channels.to_string());
        let dimmed: Vec<&String> = self.dimmed.keys().collect();
        let inverted: Vec<&String> = self.inverted.iter().collect();
        for (key, names) in [("dimmed", dimmed), ("inverted", inverted)] {
            for (i, name) in names.iter().enumerate() {
                if i == 0 {
                    out.push_str(&format!(",\"{key}\":["));
                } else {
                    out.push(',');
                }
                write_json_string(&mut out, name);
            }
            if !names.is_empty() {
                out.push(']');
            }
        }
        for (key, value) in [
            ("manufacturer", &self.manufacturer),
            ("mode", &self.mode),
            ("model", &self.model),
        ] {
            out.push_str(",\"");
            out.push_str(key);
            out.push_str("\":");
            write_json_string(&mut out, value);
        }
        if self.parts.len() > 1 {
            let parts: Vec<String> = self.parts.iter().map(u64::to_string).collect();
            out.push_str(&format!(",\"parts\":[{}]", parts.join(",")));
        }
        out.push('}');
        out
    }

    pub fn loads(text: &str) -> Result<Self, Error> {
        let parse = |m: &str| Error::Parse(m.to_string());
        let data: Value = serde_json::from_str(text).map_err(|e| Error::Parse(e.to_string()))?;
        let obj = data
            .as_object()
            .ok_or_else(|| parse("expected an object"))?;
        let field = |o: &serde_json::Map<String, Value>, k: &str| {
            o.get(k)
                .cloned()
                .ok_or_else(|| Error::Parse(format!("missing {k}")))
        };
        let string = |o: &serde_json::Map<String, Value>, k: &'static str| match o.get(k) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(Error::InvalidText(k)),
        };
        let int = |v: Value, m: &str| v.as_u64().ok_or_else(|| parse(m));
        let rows = match obj.get("attributes") {
            Some(Value::Array(rows)) => rows,
            _ => return Err(parse("attributes must be an array")),
        };
        let mut attributes = Vec::with_capacity(rows.len());
        let mut physical = BTreeMap::new();
        for row in rows {
            let r = row
                .as_object()
                .ok_or_else(|| parse("attribute must be an object"))?;
            let fine = match r.get("fine") {
                None | Some(Value::Null) => None,
                Some(v) => Some(int(v.clone(), "fine must be an integer")?),
            };
            let transition = match r.get("transition") {
                None => Transition::Fade,
                Some(Value::String(t)) => t.parse()?,
                Some(_) => return Err(Error::UnknownTransition),
            };
            let name = string(r, "name")?;
            if let Some(real) = r.get("physical").filter(|p| !p.is_null()) {
                physical.insert(name.clone(), Physical::loads(real)?);
            }
            attributes.push(Attribute {
                name,
                coarse: int(field(r, "coarse")?, "coarse must be an integer")?,
                fine,
                default: int(field(r, "default")?, "default must be an integer")?,
                transition,
            });
        }
        let names = |k: &str| match obj.get(k) {
            None => Ok(Vec::new()),
            Some(Value::Array(names)) => names
                .iter()
                .map(|n| n.as_str().map(str::to_string).ok_or(Error::InvalidMixing))
                .collect(),
            Some(_) => Err(Error::InvalidMixing),
        };
        let (inverted, dimmed) = (names("inverted")?, names("dimmed")?);
        let channels = int(field(obj, "channels")?, "channels must be an integer")?;
        let parts = match obj.get("parts") {
            None | Some(Value::Null) => vec![channels],
            Some(Value::Array(parts)) if parts.len() > 1 => {
                let parts = parts
                    .iter()
                    .map(|p| p.as_u64().filter(|p| *p <= UNIVERSE_SIZE))
                    .collect::<Option<Vec<u64>>>()
                    .ok_or(Error::InvalidParts)?;
                if parts.iter().sum::<u64>() != channels {
                    return Err(Error::InvalidParts);
                }
                parts
            }
            Some(_) => return Err(Error::InvalidParts),
        };
        Self::in_parts(
            &string(obj, "manufacturer")?,
            &string(obj, "model")?,
            &string(obj, "mode")?,
            &parts,
            &attributes,
        )?
        .with_mixing(&inverted, &dimmed)?
        .with_physical(physical)?
        .with_cell_um(match obj.get("cell_um") {
            None => BTreeMap::new(),
            Some(v) => {
                serde_json::from_value(v.clone()).map_err(|_| parse("invalid cell positions"))?
            }
        })
    }

    /// What this fixture's channels come from. Its attributes have the places
    /// from `first` on, in the order of `names`. The caller has checked that there
    /// is an address for each part, and that it fits there.
    fn sources(&self, first: usize, names: &[String], at: &[Place]) -> Vec<Source> {
        let place = |name: &str| {
            let found = names.binary_search_by(|n| (**n).cmp(name));
            found.map_or(NONE, |i| (first + i) as u32)
        };
        let channel = |offset: u64| {
            let mut index = offset as usize - 1;
            for (place, &count) in at.iter().zip(&self.parts) {
                if index < count as usize {
                    return (place.universe as u32, (place.base + index) as u32);
                }
                index -= count as usize;
            }
            (NONE, 0)
        };
        let whole = match self.made.contains_key(DIMMER) {
            true => place(DIMMER),
            false => NONE,
        };
        let source = |(name, &(coarse, fine, ..)): (&String, &(u64, Option<u64>, _, _))| {
            let dimmed = self.dimmed.get(name);
            let cell = dimmed.and_then(Option::as_ref);
            Source {
                place: place(name),
                inverted: self.inverted.contains(name),
                cell: cell.map_or(NONE, |c| place(c)),
                whole: dimmed.map_or(NONE, |_| whole),
                coarse: channel(coarse),
                fine: fine.map_or((NONE, 0), channel),
            }
        };
        self.attrs.iter().map(source).collect()
    }
}

/// In place of a number that is not there.
const NONE: u32 = u32::MAX;

/// Where one attribute goes. All but the channels are places in [`Names`].
struct Source {
    place: u32,
    inverted: bool,
    /// Dimmers that scale it.
    cell: u32,
    whole: u32,
    /// Index of the universe, and of the channel in it.
    coarse: (u32, u32),
    fine: (u32, u32),
}

/// How an attribute gets to its channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    /// Place of the attribute, and of the dimmers that scale it.
    pub place: usize,
    pub scaled_by: Vec<usize>,
    pub inverted: bool,
    /// Index of the universe, and of the channel in it: coarse, and then fine.
    pub channels: Vec<(usize, usize)>,
}

/// The type of a fixture.
struct Kind {
    profile: Profile,
    /// In order.
    names: Arc<Vec<String>>,
}

/// Where a part of a fixture starts.
struct Place {
    universe: usize, // index into `Renderer::universes`
    base: usize,     // 0-based channel index
}

/// A validated patch plus profiles, ready to render.
pub struct Renderer {
    universes: Vec<u64>,
    by_fixture: BTreeMap<String, Arc<Kind>>,
    names: Arc<Names>,
    /// By place.
    defaults: Vec<u16>,
    /// Whether the attribute snaps, by place.
    snaps: Vec<bool>,
    /// Whether a profile attribute rejects values, by place.
    locked: Vec<bool>,
    sources: Vec<Source>,
    /// The dimmers of whole fixtures.
    dimmers: Vec<usize>,
}

impl Renderer {
    pub fn new(patch: &Patch, profiles: &BTreeMap<String, Profile>) -> Result<Self, Error> {
        if profiles.keys().any(|f| patch.get(f).is_none()) {
            return Err(Error::UnknownFixture);
        }
        let mut universes: Vec<u64> = Vec::new();
        let mut found: BTreeMap<String, BTreeMap<u64, (u64, Place)>> = BTreeMap::new();
        for e in patch.entries() {
            // Entries are sorted by universe, so a new universe is always last.
            if universes.last() != Some(&e.universe) {
                universes.push(e.universe);
            }
            let place = Place {
                universe: universes.len() - 1,
                base: (e.address - 1) as usize,
            };
            let parts = found.entry(e.fixture).or_default();
            parts.insert(e.part, (e.channels, place));
        }
        let mut kinds: Vec<Arc<Kind>> = Vec::new();
        let mut by_fixture = BTreeMap::new();
        let (mut defaults, mut sources, mut dimmers) = (Vec::new(), Vec::new(), Vec::new());
        let (mut snaps, mut locked) = (Vec::new(), Vec::new());
        for (fixture, parts) in found {
            let profile = profiles.get(&fixture).ok_or(Error::MissingProfile)?;
            let has = parts.iter().map(|(&part, &(channels, _))| (part, channels));
            if !has.eq((1..).zip(profile.parts.iter().copied())) {
                return Err(Error::ChannelMismatch);
            }
            let known = kinds.iter().find(|k| k.profile == *profile).cloned();
            let kind = known.unwrap_or_else(|| {
                let mut names: Vec<String> = profile.names().map(str::to_string).collect();
                names.sort();
                let kind = Arc::new(Kind {
                    profile: profile.clone(),
                    names: Arc::new(names),
                });
                kinds.push(kind.clone());
                kind
            });
            let places: Vec<Place> = parts.into_values().map(|(_, place)| place).collect();
            let first = defaults.len();
            sources.extend(profile.sources(first, &kind.names, &places));
            for (i, name) in kind.names.iter().enumerate() {
                if name == DIMMER {
                    dimmers.push(first + i);
                }
                // Profiles have no value above that.
                let default = profile.default(name).unwrap_or(0);
                defaults.push(u16::try_from(default).unwrap_or(u16::MAX));
                let transition = profile.transition(name);
                snaps.push(transition == Some(Transition::Snap));
                locked.push(transition == Some(Transition::Locked));
            }
            by_fixture.insert(fixture, kind);
        }
        let names = |(id, kind): (&String, &Arc<Kind>)| (id.clone(), kind.names.clone());
        let names = Arc::new(Names::new(by_fixture.iter().map(names)));
        Ok(Self {
            universes,
            by_fixture,
            names,
            defaults,
            snaps,
            locked,
            sources,
            dimmers,
        })
    }

    /// Profile default of a patched fixture's attribute, if both exist.
    pub fn default_of(&self, fixture: &str, attribute: &str) -> Option<u64> {
        self.by_fixture.get(fixture)?.profile.default(attribute)
    }

    /// Names of a patched fixture's attributes.
    pub fn names(&self, fixture: &str) -> impl Iterator<Item = &str> {
        let kind = self.by_fixture.get(fixture);
        kind.into_iter().flat_map(|k| k.profile.names())
    }

    /// Ids of all patched fixtures.
    pub fn fixtures(&self) -> impl Iterator<Item = &String> {
        self.by_fixture.keys()
    }

    /// Transition of a patched fixture's attribute, if both exist.
    pub fn transition_of(&self, fixture: &str, attribute: &str) -> Option<Transition> {
        self.by_fixture.get(fixture)?.profile.transition(attribute)
    }

    /// Patched universes in ascending order; `render_into` buffers follow it.
    pub fn universes(&self) -> &[u64] {
        &self.universes
    }

    /// The places of all attributes.
    pub fn places(&self) -> &Arc<Names> {
        &self.names
    }

    /// Default values, by place.
    pub fn defaults(&self) -> &[u16] {
        &self.defaults
    }

    /// Whether each attribute snaps, by place.
    pub fn snaps(&self) -> &[bool] {
        &self.snaps
    }

    /// A resolved profile attribute that must not be assigned a value.
    pub(crate) fn locked(&self, place: usize) -> bool {
        self.locked[place]
    }

    /// Places of the dimmers for a whole fixture.
    pub fn dimmers(&self) -> &[usize] {
        &self.dimmers
    }

    /// The place, universe and coarse channel of each way, without making a list.
    pub(crate) fn coarse(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        let all = self.sources.iter().filter(|s| s.coarse.0 != NONE);
        all.map(|s| {
            let (universe, channel) = s.coarse;
            (s.place as usize, universe as usize, channel as usize)
        })
    }

    /// The ways of these places. Those without channels have none.
    pub fn ways(&self, places: Range<usize>) -> Vec<Way> {
        let mine = |s: &&Source| places.contains(&(s.place as usize));
        let way = |s: &Source| Way {
            place: s.place as usize,
            scaled_by: [s.cell, s.whole]
                .into_iter()
                .filter(|by| *by != NONE)
                .map(|by| by as usize)
                .collect(),
            inverted: s.inverted,
            channels: [s.coarse, s.fine]
                .into_iter()
                .filter(|(universe, _)| *universe != NONE)
                .map(|(universe, channel)| (universe as usize, channel as usize))
                .collect(),
        };
        self.sources.iter().filter(mine).map(way).collect()
    }

    /// Fill `frames` (one per universe, in `universes()` order) from values by
    /// place, one for each of [`Renderer::places`].
    pub fn draw(&self, values: &[Option<u16>], frames: &mut [Frame]) -> Result<(), Error> {
        if frames.len() != self.universes.len() || values.len() != self.defaults.len() {
            return Err(Error::BufferSize);
        }
        let level = |place: u32| {
            let place = place as usize;
            u64::from(values[place].unwrap_or(self.defaults[place]))
        };
        for f in frames.iter_mut() {
            *f = [0; FRAME_SIZE];
        }
        for source in &self.sources {
            let mut v = level(source.place);
            if source.inverted {
                v = MAX_VALUE - v;
            }
            for by in [source.cell, source.whole] {
                if by != NONE {
                    v = v * level(by) / MAX_VALUE;
                }
            }
            let (universe, channel) = source.coarse;
            frames[universe as usize][channel as usize] = (v >> 8) as u8;
            let (universe, channel) = source.fine;
            if universe != NONE {
                frames[universe as usize][channel as usize] = (v & 0xFF) as u8;
            }
        }
        Ok(())
    }

    /// [`Renderer::draw`] with names. On error the buffers are untouched.
    pub fn render_into(&self, values: &Values, frames: &mut [Frame]) -> Result<(), Error> {
        if frames.len() != self.universes.len() {
            return Err(Error::BufferSize);
        }
        let mut all = vec![None; self.defaults.len()];
        for (fixture, attrs) in values.iter().filter(|(_, attrs)| !attrs.is_empty()) {
            let kind = self.by_fixture.get(fixture).ok_or(Error::UnknownFixture)?;
            for (attr, &v) in attrs {
                match kind.profile.transition(attr) {
                    None => return Err(Error::UnknownAttribute),
                    Some(Transition::Locked) => return Err(Error::LockedAttribute),
                    Some(_) => {}
                }
                let v = u16::try_from(v).map_err(|_| Error::InvalidLevel)?;
                if let Some(place) = self.names.find(fixture, attr) {
                    all[place] = Some(v);
                }
            }
        }
        self.draw(&all, frames)
    }

    /// Allocating convenience wrapper around `render_into`.
    pub fn render(&self, values: &Values) -> Result<Vec<Frame>, Error> {
        let mut frames = vec![[0; FRAME_SIZE]; self.universes.len()];
        self.render_into(values, &mut frames)?;
        Ok(frames)
    }
}

/// Python `render_frames`: `{universe: frame}` for every patched universe.
pub fn render_frames(
    patch: &Patch,
    profiles: &BTreeMap<String, Profile>,
    values: &Values,
) -> Result<BTreeMap<u64, Frame>, Error> {
    let r = Renderer::new(patch, profiles)?;
    let frames = r.render(values)?;
    Ok(r.universes.iter().copied().zip(frames).collect())
}
