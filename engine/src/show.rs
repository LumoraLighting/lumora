//! A show: cues, named groups, presets, the tempo and the patch in one file.
//!
//! A cue keeps the value of a preset as well as its name, so cues play without
//! looking presets up. Changing a preset rewrites the cues that use it.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use crate::cells;
use crate::cues::CueList;
use crate::effects::{self, DEFAULT_TEMPO};
use crate::playback::Key;
use crate::rig::{self, Units};
use crate::selection::NamedGroups;

/// What a preset holds for one attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    /// The same value for every unit, also those it was not made with.
    All(u16),
    /// A value per unit id.
    Each(BTreeMap<String, u16>),
}

impl Level {
    pub fn get(&self, unit: &str) -> Option<u16> {
        match self {
            Level::All(v) => Some(*v),
            Level::Each(m) => m.get(unit).copied(),
        }
    }
}

/// 20 to 300 beats per minute.
pub const MIN_TEMPO: u16 = 2_000;
pub const MAX_TEMPO: u16 = 30_000;

/// Attribute name to level.
pub type Preset = BTreeMap<String, Level>;

/// A cell without a value of its own has the one that is for all cells.
pub fn preset_value(preset: &Preset, (unit, attribute): &Key) -> Option<u16> {
    let level = |name: &str| preset.get(name)?.get(unit);
    level(attribute).or_else(|| match cells::plain(attribute) {
        (name, Some(_)) => level(&name),
        _ => None,
    })
}

/// Take new values into a preset. Attributes that are not mentioned stay.
///
/// Position belongs to each unit, so pan and tilt are always kept per unit. For
/// other attributes one common value applies to every unit; `units` is the
/// whole rig, needed when a common value is split up.
pub fn merge(preset: &mut Preset, values: &BTreeMap<Key, u16>, units: &[String]) {
    let mut new: BTreeMap<&String, BTreeMap<String, u16>> = BTreeMap::new();
    for ((unit, attribute), &v) in values {
        new.entry(attribute).or_default().insert(unit.clone(), v);
    }
    for (attribute, each) in new {
        let position = effects::is_position(attribute);
        let distinct: BTreeSet<u16> = each.values().copied().collect();
        let common = match distinct.first() {
            Some(&v) if distinct.len() == 1 && !position => Some(v),
            _ => None,
        };
        let level = match (preset.remove(attribute), common) {
            (None | Some(Level::All(_)), Some(v)) => Level::All(v),
            (None, None) => Level::Each(each),
            (Some(old), _) => {
                let mut merged = match old {
                    Level::Each(m) => m,
                    Level::All(v) => units.iter().map(|u| (u.clone(), v)).collect(),
                };
                merged.extend(each);
                Level::Each(merged)
            }
        };
        preset.insert(attribute.clone(), level);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Show {
    pub cues: CueList,
    pub groups: NamedGroups,
    pub presets: BTreeMap<String, Preset>,
    /// The tempo to start with, in hundredths of a beat per minute.
    pub tempo: u16,
    /// `None` until the patch is changed: the show uses the rig it is opened with.
    pub patch: Option<Units>,
}

impl Default for Show {
    fn default() -> Show {
        Show {
            cues: CueList::default(),
            groups: NamedGroups::default(),
            presets: BTreeMap::new(),
            tempo: DEFAULT_TEMPO,
            patch: None,
        }
    }
}

impl Show {
    /// Take units out of the groups and presets. A group without units goes too.
    pub fn remove_units(&mut self, units: &[String]) -> Result<(), String> {
        for name in self.groups.names() {
            let mut ids = self.groups.get(&name).unwrap_or_default();
            let before = ids.len();
            let gone = |id: &str| units.iter().any(|u| u == id);
            ids.retain(|id| !gone(id) && !cells::from_id(id).is_some_and(|(u, _)| gone(u)));
            if ids.is_empty() && before > 0 {
                self.groups.remove(&name).map_err(|e| e.to_string())?;
            } else if ids.len() < before {
                self.groups.set(&name, &ids).map_err(|e| e.to_string())?;
            }
        }
        for level in self.presets.values_mut().flat_map(|p| p.values_mut()) {
            if let Level::Each(each) = level {
                each.retain(|id, _| !units.contains(id));
            }
        }
        Ok(())
    }

    pub fn dumps(&self) -> String {
        let mut presets = Map::new();
        for (name, preset) in &self.presets {
            let mut attributes = Map::new();
            for (attribute, level) in preset {
                let value = match level {
                    Level::All(v) => json!(v),
                    Level::Each(m) => json!(m),
                };
                attributes.insert(attribute.clone(), value);
            }
            presets.insert(name.clone(), Value::Object(attributes));
        }
        // Left out where it says nothing, so older versions can read the show.
        let tempo = match self.tempo {
            DEFAULT_TEMPO => String::new(),
            t => format!(",\"tempo\":{t}"),
        };
        let patch = match &self.patch {
            None => String::new(),
            Some(units) => format!(",\"patch\":{}", rig::dumps(units)),
        };
        format!(
            "{{\"cues\":{},\"groups\":{},\"presets\":{}{tempo}{patch}}}",
            self.cues.dumps(),
            self.groups.dumps(),
            Value::Object(presets)
        )
    }

    /// Parse `dumps` output, or a plain cue list without groups and presets.
    pub fn loads(text: &str) -> Result<Show, String> {
        let data: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let Value::Object(data) = data else {
            let cues = CueList::loads(text).map_err(|e| format!("cues: {e}"))?;
            return Ok(Show {
                cues,
                ..Show::default()
            });
        };
        let mut show = Show::default();
        for (key, value) in &data {
            match key.as_str() {
                "cues" => {
                    show.cues =
                        CueList::loads(&value.to_string()).map_err(|e| format!("cues: {e}"))?
                }
                "groups" => {
                    show.groups = NamedGroups::loads(&value.to_string())
                        .map_err(|e| format!("groups: {e}"))?
                }
                "presets" => show.presets = load_presets(value)?,
                "patch" => show.patch = Some(rig::loads(value)?),
                "tempo" => {
                    let tempo = value.as_u64().and_then(|t| u16::try_from(t).ok());
                    let tempo = tempo.filter(|t| (MIN_TEMPO..=MAX_TEMPO).contains(t));
                    show.tempo = tempo.ok_or("tempo must be 2000 to 30000")?;
                }
                // Dropping it would lose data at the next save.
                other => return Err(format!("unknown part {other}, from a newer version?")),
            }
        }
        for name in show.cues.linked_presets() {
            if !show.presets.contains_key(&name) {
                return Err(format!("a cue uses preset {name}, which does not exist"));
            }
        }
        // The preset decides if a file was edited by hand.
        for (name, preset) in &show.presets {
            show.cues.update_links(name, |k| preset_value(preset, k));
        }
        Ok(show)
    }
}

fn load_presets(value: &Value) -> Result<BTreeMap<String, Preset>, String> {
    let object = |v: &Value, what: &str| match v {
        Value::Object(o) => Ok(o.clone()),
        _ => Err(format!("{what} must be an object")),
    };
    let level = |v: &Value| {
        let n = v.as_u64().and_then(|n| u16::try_from(n).ok());
        n.ok_or_else(|| "preset values must be integers 0..65535".to_string())
    };
    let mut out = BTreeMap::new();
    for (name, preset) in object(value, "presets")? {
        let mut attributes = Preset::new();
        for (attribute, v) in object(&preset, "a preset")? {
            let v = match &v {
                Value::Object(each) => {
                    let each = each.iter().map(|(u, v)| Ok((u.clone(), level(v)?)));
                    Level::Each(each.collect::<Result<_, String>>()?)
                }
                v => Level::All(level(v)?),
            };
            attributes.insert(attribute, v);
        }
        out.insert(name, attributes);
    }
    Ok(out)
}
