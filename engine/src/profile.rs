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
//! A [`Renderer`] validates a patch and its profiles once; `render_into` then
//! fills caller-owned buffers without allocating.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::Value;

use crate::cells;
use crate::patch::{Patch, UNIVERSE_SIZE};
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
        })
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
            if transition != Transition::Fade {
                out.push_str(",\"transition\":");
                write_json_string(&mut out, transition.name());
            }
            out.push('}');
        }
        out.push_str("],\"channels\":");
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
            attributes.push(Attribute {
                name: string(r, "name")?,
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
        .with_mixing(&inverted, &dimmed)
    }

    /// Write this fixture's channels into `frames`. The caller has checked that
    /// there is a place for each part, that it fits there, and the values.
    fn write(
        &self,
        frames: &mut [Frame],
        places: &[Place],
        values: Option<&BTreeMap<String, u64>>,
    ) {
        let mut put = |offset: u64, byte: u8| {
            let mut index = offset as usize - 1;
            for (place, &count) in places.iter().zip(&self.parts) {
                if index < count as usize {
                    frames[place.universe][place.base + index] = byte;
                    return;
                }
                index -= count as usize;
            }
        };
        let level = |name: &str, default| {
            let set = values.and_then(|m| m.get(name));
            set.copied().unwrap_or(default)
        };
        let whole = match self.made.contains_key(DIMMER) {
            true => level(DIMMER, 0),
            false => MAX_VALUE,
        };
        for (name, &(coarse, fine, default, _)) in &self.attrs {
            let mut v = level(name, default);
            if self.inverted.contains(name) {
                v = MAX_VALUE - v;
            }
            if let Some(cell) = self.dimmed.get(name) {
                if let Some(cell) = cell {
                    v = v * level(cell, MAX_VALUE) / MAX_VALUE;
                }
                v = v * whole / MAX_VALUE;
            }
            put(coarse, (v >> 8) as u8);
            if let Some(fine) = fine {
                put(fine, (v & 0xFF) as u8);
            }
        }
    }
}

struct Slot {
    profile: Profile,
    places: Vec<Place>, // one for each part
}

/// Where a part of a fixture starts.
struct Place {
    universe: usize, // index into `Renderer::universes`
    base: usize,     // 0-based channel index
}

/// A validated patch plus profiles, ready to render without further allocation.
pub struct Renderer {
    universes: Vec<u64>,
    slots: Vec<Slot>,
    by_fixture: BTreeMap<String, usize>,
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
        let mut slots = Vec::new();
        let mut by_fixture = BTreeMap::new();
        for (fixture, parts) in found {
            let profile = profiles.get(&fixture).ok_or(Error::MissingProfile)?;
            let has = parts.iter().map(|(&part, &(channels, _))| (part, channels));
            if !has.eq((1..).zip(profile.parts.iter().copied())) {
                return Err(Error::ChannelMismatch);
            }
            by_fixture.insert(fixture, slots.len());
            slots.push(Slot {
                profile: profile.clone(),
                places: parts.into_values().map(|(_, place)| place).collect(),
            });
        }
        Ok(Self {
            universes,
            slots,
            by_fixture,
        })
    }

    /// Profile default of a patched fixture's attribute, if both exist.
    pub fn default_of(&self, fixture: &str, attribute: &str) -> Option<u64> {
        let slot = self.by_fixture.get(fixture)?;
        self.slots[*slot].profile.default(attribute)
    }

    /// Names of a patched fixture's attributes.
    pub fn names(&self, fixture: &str) -> impl Iterator<Item = &str> {
        let slot = self.by_fixture.get(fixture);
        slot.into_iter()
            .flat_map(|&s| self.slots[s].profile.names())
    }

    /// Ids of all patched fixtures.
    pub fn fixtures(&self) -> impl Iterator<Item = &String> {
        self.by_fixture.keys()
    }

    /// Transition of a patched fixture's attribute, if both exist.
    pub fn transition_of(&self, fixture: &str, attribute: &str) -> Option<Transition> {
        let slot = self.by_fixture.get(fixture)?;
        self.slots[*slot].profile.transition(attribute)
    }

    /// Patched universes in ascending order; `render_into` buffers follow it.
    pub fn universes(&self) -> &[u64] {
        &self.universes
    }

    /// Fill `frames` (one per universe, in `universes()` order). Does not
    /// allocate. On error the buffers are untouched.
    pub fn render_into(&self, values: &Values, frames: &mut [Frame]) -> Result<(), Error> {
        if frames.len() != self.universes.len() {
            return Err(Error::BufferSize);
        }
        for (fixture, attrs) in values {
            if attrs.is_empty() {
                continue;
            }
            let slot = self.by_fixture.get(fixture).ok_or(Error::UnknownFixture)?;
            let profile = &self.slots[*slot].profile;
            for (attr, &v) in attrs {
                match profile.transition(attr) {
                    None => return Err(Error::UnknownAttribute),
                    Some(Transition::Locked) => return Err(Error::LockedAttribute),
                    Some(_) => {}
                }
                if v > MAX_VALUE {
                    return Err(Error::InvalidLevel);
                }
            }
        }
        for f in frames.iter_mut() {
            *f = [0; FRAME_SIZE];
        }
        for (fixture, slot) in &self.by_fixture {
            let s = &self.slots[*slot];
            s.profile.write(frames, &s.places, values.get(fixture));
        }
        Ok(())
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
