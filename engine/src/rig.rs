//! Which units there are, what type each one is and where it is patched.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::cells;
use crate::effects;
use crate::fixtures::FixtureRegistry;
use crate::link::unregistered_fixtures;
use crate::patch::{Patch, UNIVERSE_SIZE};
use crate::profile::{Profile, Renderer, Transition};

/// The last universe that sACN can carry.
pub const MAX_UNIVERSE: u64 = 63_999;

/// Profiles by type name.
pub type Types = BTreeMap<String, Profile>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The id that cues use. It stays when the unit moves or changes type.
    pub fixture: String,
    pub kind: String,
    pub universe: u64,
    pub address: u64,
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
            if e.channels != profile.channels() {
                let channels = profile.channels();
                return Err(format!(
                    "patch: {} has {} channels and its type has {channels}",
                    e.fixture, e.channels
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
        let Unit {
            fixture,
            kind,
            universe,
            address,
        } = unit;
        if number < 1 || fixture.is_empty() || !ids.insert(fixture) {
            return Err(format!("unit {number}: the number or id cannot be used"));
        }
        let profile = types
            .get(kind)
            .ok_or_else(|| format!("unit {number}: there is no type {kind}"))?;
        if !(1..=MAX_UNIVERSE).contains(universe) {
            return Err(format!("universes go from 1 to {MAX_UNIVERSE}"));
        }
        let end = address.saturating_add(profile.channels() - 1);
        if *address < 1 || end > UNIVERSE_SIZE {
            return Err(format!(
                "unit {number} does not fit at {universe}.{address}, it has {} channels",
                profile.channels()
            ));
        }
        taken.push((*universe, *address, end, number));
    }
    taken.sort_unstable();
    for pair in taken.windows(2) {
        let ((u, _, end, a), (v, start, _, b)) = (pair[0], pair[1]);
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
        patch
            .add(
                &unit.fixture,
                unit.universe,
                unit.address,
                profile.channels(),
            )
            .map_err(|e| format!("patch: {e}"))?;
        profiles.insert(unit.fixture.clone(), profile.clone());
    }
    Renderer::new(&patch, &profiles).map_err(|e| format!("patch: {e}"))
}

/// Whether a unit with this profile can have a value, or part of an effect,
/// called `name`.
pub fn takes(profile: &Profile, name: &str) -> bool {
    match (profile.transition(name), effects::split(name)) {
        (Some(t), _) => t != Transition::Locked,
        (None, Some((attribute, _))) => profile.transition(attribute) == Some(Transition::Fade),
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
        json!({
            "unit": number,
            "fixture": u.fixture,
            "type": u.kind,
            "universe": u.universe,
            "address": u.address,
        })
    };
    Value::Array(units.iter().map(row).collect()).to_string()
}

pub fn loads(value: &Value) -> Result<Units, String> {
    let rows = value.as_array().ok_or("patch must be a list")?;
    let mut units = Units::new();
    for row in rows {
        let number = |key: &str| {
            row[key]
                .as_u64()
                .ok_or_else(|| format!("patch: {key} must be a whole number"))
        };
        let text = |key: &str| match &row[key] {
            Value::String(s) if !s.is_empty() => Ok(s.clone()),
            _ => Err(format!("patch: {key} is missing")),
        };
        // Dropping something unknown would lose it at the next save.
        if row.as_object().is_none_or(|r| r.len() != 5) {
            return Err("patch: a unit has unit, fixture, type, universe and address".into());
        }
        let unit = Unit {
            fixture: text("fixture")?,
            kind: text("type")?,
            universe: number("universe")?,
            address: number("address")?,
        };
        let number = number("unit")?;
        if units.insert(number, unit).is_some() {
            return Err(format!("patch: unit {number} is there twice"));
        }
    }
    Ok(units)
}
