//! Which units there are, what type each one is and where it is patched.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cells;
use crate::effects::{self, Param};
use crate::fixtures::FixtureRegistry;
use crate::link::unregistered_fixtures;
use crate::patch::{Patch, UNIVERSE_SIZE};
use crate::profile::{Profile, Renderer, Transition};

/// The last universe that sACN can carry.
pub const MAX_UNIVERSE: u64 = 63_999;

/// Profiles by type name.
pub type Types = BTreeMap<String, Profile>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    /// The id that cues use. It stays when the unit moves or changes type.
    pub fixture: String,
    pub kind: String,
    pub universe: u64,
    pub address: u64,
    /// Universe and address of its other parts, if the type has several start
    /// addresses.
    pub more: Vec<(u64, u64)>,
}

impl Unit {
    /// Universe and address of every part.
    pub fn starts(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        std::iter::once((self.universe, self.address)).chain(self.more.iter().copied())
    }
}

/// Such as "4.1", or "4.1 and 5.1" for a unit with two start addresses.
pub fn places(starts: impl IntoIterator<Item = (u64, u64)>) -> String {
    let starts = starts.into_iter().map(|(u, a)| format!("{u}.{a}"));
    starts.collect::<Vec<_>>().join(" and ")
}

/// Units by number.
pub type Units = BTreeMap<u64, Unit>;

pub struct Rig {
    pub units: Units,
    pub types: Types,
}

impl Rig {
    /// A rig from `patch.json` and `fixtures.json`, where every unit has the
    /// same type.
    pub fn of_one_type(
        patch: &str,
        fixtures: &str,
        kind: &str,
        types: Types,
    ) -> Result<Rig, String> {
        let patch = Patch::loads(patch).map_err(|e| format!("patch: {e}"))?;
        let registry = FixtureRegistry::loads(fixtures).map_err(|e| format!("fixtures: {e}"))?;
        if let Some(id) = unregistered_fixtures(&patch, &registry).first() {
            return Err(format!("fixtures: {id} has no number"));
        }
        let profile = types.get(kind).ok_or(format!("no type {kind}"))?;
        let mut units = Units::new();
        for e in patch.entries() {
            if e.part > 1 {
                continue;
            }
            let parts = patch.parts(&e.fixture);
            let has = parts.iter().map(|p| (p.part, p.channels));
            if !has.eq((1..).zip(profile.parts().iter().copied())) {
                return Err(format!(
                    "patch: {} does not have the {} of its type",
                    e.fixture,
                    profile.size()
                ));
            }
            let Some(number) = registry.number(&e.fixture) else {
                continue;
            };
            let unit = Unit {
                fixture: e.fixture,
                kind: kind.to_string(),
                universe: e.universe,
                address: e.address,
                more: parts[1..].iter().map(|p| (p.universe, p.address)).collect(),
            };
            units.insert(number, unit);
        }
        if units.is_empty() {
            return Err("patch: no fixtures".into());
        }
        check(&units, &types)?;
        Ok(Rig { units, types })
    }
}

/// Whether every unit has a known type and channels of its own.
pub fn check(units: &Units, types: &Types) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    let mut taken: Vec<(u64, u64, u64, u64)> = Vec::new();
    for (&number, unit) in units {
        let Unit { fixture, kind, .. } = unit;
        if number < 1 || fixture.is_empty() || !ids.insert(fixture) {
            return Err(format!("unit {number}: the number or id cannot be used"));
        }
        let profile = types
            .get(kind)
            .ok_or_else(|| format!("unit {number}: there is no type {kind}"))?;
        let parts = profile.parts();
        if unit.more.len() + 1 != parts.len() {
            return Err(format!(
                "unit {number}: {kind} has {}, so it needs {} start {}",
                profile.size(),
                parts.len(),
                if parts.len() == 1 {
                    "address"
                } else {
                    "addresses"
                }
            ));
        }
        for ((universe, address), channels) in unit.starts().zip(parts) {
            if !(1..=MAX_UNIVERSE).contains(&universe) {
                return Err(format!("universes go from 1 to {MAX_UNIVERSE}"));
            }
            let end = address.saturating_add(channels - 1);
            if address < 1 || end > UNIVERSE_SIZE {
                return Err(format!(
                    "unit {number} does not fit at {universe}.{address}, it has {channels} channels there"
                ));
            }
            taken.push((universe, address, end, number));
        }
    }
    taken.sort_unstable();
    for pair in taken.windows(2) {
        let ((u, _, end, a), (v, start, _, b)) = (pair[0], pair[1]);
        if u == v && start <= end && a == b {
            return Err(format!(
                "the parts of unit {a} overlap at {v}.{start}, nothing is changed"
            ));
        }
        if u == v && start <= end {
            return Err(format!(
                "units {a} and {b} overlap at {v}.{start}, nothing is changed"
            ));
        }
    }
    Ok(())
}

pub fn renderer(units: &Units, types: &Types) -> Result<Renderer, String> {
    check(units, types)?;
    let mut patch = Patch::new();
    let mut profiles = BTreeMap::new();
    for unit in units.values() {
        let profile = &types[&unit.kind];
        for ((part, (universe, address)), &channels) in
            (1..).zip(unit.starts()).zip(profile.parts())
        {
            patch
                .add_part(&unit.fixture, part, universe, address, channels)
                .map_err(|e| format!("patch: {e}"))?;
        }
        profiles.insert(unit.fixture.clone(), profile.clone());
    }
    Renderer::new(&patch, &profiles).map_err(|e| format!("patch: {e}"))
}

/// Whether a unit with this profile can have a value, or part of an effect,
/// called `name`.
pub fn takes(profile: &Profile, name: &str) -> bool {
    match (profile.transition(name), effects::split(name)) {
        (Some(t), _) => t != Transition::Locked,
        (None, Some((attribute, Param::Offset))) => takes(profile, attribute),
        // What snaps can only have steps, see [`crate::effects`].
        (None, Some((attribute, _))) => profile
            .transition(attribute)
            .is_some_and(|t| t != Transition::Locked),
        (None, None) => false,
    }
}

/// Whether `name` is such a value of the unit or of its cells.
pub fn reaches(profile: &Profile, name: &str) -> bool {
    let mut cells = profile.cells().iter();
    takes(profile, name) || cells.any(|&c| takes(profile, &cells::of(name, Some(c))))
}

pub fn dumps(units: &Units) -> String {
    let row = |(number, u): (&u64, &Unit)| {
        let mut row = json!({
            "unit": number,
            "fixture": u.fixture,
            "type": u.kind,
            "universe": u.universe,
            "address": u.address,
        });
        // Left out for most units, so older versions can read them.
        if !u.more.is_empty() {
            let more = u.more.iter();
            let more = more.map(|(u, a)| json!({ "universe": u, "address": a }));
            row["more"] = more.collect();
        }
        row
    };
    Value::Array(units.iter().map(row).collect()).to_string()
}

pub fn loads(value: &Value) -> Result<Units, String> {
    let rows = value.as_array().ok_or("patch must be a list")?;
    let mut units = Units::new();
    for row in rows {
        let whole = |row: &Value, key: &str| {
            row[key]
                .as_u64()
                .ok_or_else(|| format!("patch: {key} must be a whole number"))
        };
        let number = |key: &str| whole(row, key);
        let text = |key: &str| match &row[key] {
            Value::String(s) if !s.is_empty() => Ok(s.clone()),
            _ => Err(format!("patch: {key} is missing")),
        };
        // Dropping something unknown would lose it at the next save.
        let more = row.get("more");
        let size = |row: &Value| row.as_object().map(|r| r.len());
        if size(row) != Some(5 + usize::from(more.is_some())) {
            return Err(
                "patch: a unit has unit, fixture, type, universe, address and maybe more".into(),
            );
        }
        let other = |at: &Value| match size(at) {
            Some(2) => Ok((whole(at, "universe")?, whole(at, "address")?)),
            _ => Err("patch: more must list universes and addresses".to_string()),
        };
        let more = match more {
            None => Vec::new(),
            Some(more) => {
                let more = more.as_array().ok_or("patch: more must be a list")?;
                more.iter().map(other).collect::<Result<_, _>>()?
            }
        };
        let unit = Unit {
            fixture: text("fixture")?,
            kind: text("type")?,
            universe: number("universe")?,
            address: number("address")?,
            more,
        };
        let number = number("unit")?;
        if units.insert(number, unit).is_some() {
            return Err(format!("patch: unit {number} is there twice"));
        }
    }
    Ok(units)
}
