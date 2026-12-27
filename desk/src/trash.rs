//! What was deleted, so that it can be brought back.
//!
//! It is a part of the show and of its undo. A thing keeps its id here, so that
//! a button for it works again when it is back.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue, Value};

use lumora_engine::cues::CueList;
use lumora_engine::library::Level;
use lumora_engine::playback::Key;

use crate::show::{retain_level, Show, Slot};

/// The oldest go when there are more.
const MOST: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Group(String),
    Palette(String),
    /// Also the list, cue and values that it was used for, and the levels of
    /// effects that it was.
    Preset(String, Vec<(u64, String, Vec<Key>)>, Vec<Left>),
    Effect(String),
    Macro(String),
    Master(String),
    Target(String),
    /// An entry of the calendar.
    Calendar(String),
    Timeline(String),
    List(u64),
    /// The list that it was in, its id, and the cue after it as that was before
    /// it took over what this one set.
    Cue(u64, String, Option<CueList>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Thrown {
    /// To ask for it by.
    pub number: u64,
    pub what: What,
    /// A show with this alone.
    pub alone: Show,
    /// As it is in a file. It never changes, and can be long.
    text: String,
}

/// An effect, where in it, and the level that it got in place of a preset.
pub type Left = (String, Slot, Level);

/// Oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trash(Vec<Arc<Thrown>>);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry<'a> {
    number: u64,
    kind: String,
    id: Value,
    #[serde(borrow)]
    show: &'a RawValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    list: Option<u64>,
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    next: Option<&'a RawValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    used: Vec<(u64, String, Vec<Key>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    levels: Vec<Left>,
}

impl Thrown {
    fn new(number: u64, what: What, alone: Show) -> Result<Thrown, String> {
        let raw = |text: String| RawValue::from_string(text).map_err(|e| e.to_string());
        let show = raw(alone.dumps())?;
        let next = match &what {
            What::Cue(_, _, Some(next)) => Some(raw(next.dumps())?),
            _ => None,
        };
        let levels = match &what {
            What::Preset(_, _, levels) => levels.clone(),
            _ => vec![],
        };
        let (kind, id, list, used) = match &what {
            What::Group(id) => ("group", json!(id), None, vec![]),
            What::Palette(id) => ("palette", json!(id), None, vec![]),
            What::Preset(id, used, _) => ("preset", json!(id), None, used.clone()),
            What::Effect(id) => ("effect", json!(id), None, vec![]),
            What::Macro(id) => ("macro", json!(id), None, vec![]),
            What::Master(id) => ("master", json!(id), None, vec![]),
            What::Target(id) => ("target", json!(id), None, vec![]),
            What::Calendar(id) => ("calendar", json!(id), None, vec![]),
            What::Timeline(id) => ("timeline", json!(id), None, vec![]),
            What::List(id) => ("list", json!(id), None, vec![]),
            What::Cue(list, id, _) => ("cue", json!(id), Some(*list), vec![]),
        };
        let text = serde_json::to_string(&Entry {
            number,
            kind: kind.into(),
            id,
            show: &show,
            list,
            next: next.as_deref(),
            used,
            levels,
        });
        Ok(Thrown {
            number,
            what,
            alone,
            text: text.map_err(|e| e.to_string())?,
        })
    }

    fn load(text: &str) -> Result<Thrown, String> {
        let e: Entry = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let alone = Show::loads_part(e.show.get())?;
        let next = e.next.map(|n| CueList::loads(n.get())).transpose();
        let next = next.map_err(|e| e.to_string())?;
        let name = e.id.as_str().map(str::to_string);
        let what = match (e.kind.as_str(), name, e.id.as_u64(), e.list) {
            ("group", Some(id), ..) if alone.groups.get(&id).is_some() => What::Group(id),
            ("palette", Some(id), ..) if alone.palettes.get(&id).is_some() => What::Palette(id),
            ("preset", Some(id), ..) if alone.presets.get(&id).is_some() => {
                What::Preset(id, e.used, e.levels)
            }
            ("effect", Some(id), ..) if alone.effects.get(&id).is_some() => What::Effect(id),
            ("macro", Some(id), ..) if alone.macros.get(&id).is_some() => What::Macro(id),
            ("master", Some(id), ..) if alone.masters.get(&id).is_some() => What::Master(id),
            ("target", Some(id), ..) if alone.targets.get(&id).is_some() => What::Target(id),
            ("calendar", Some(id), ..) if alone.calendar.get(&id).is_some() => What::Calendar(id),
            ("timeline", Some(id), ..) if alone.timelines.get(&id).is_some() => What::Timeline(id),
            ("list", _, Some(id), _) if alone.lists.contains_key(&id) => What::List(id),
            ("cue", Some(id), _, Some(list))
                if alone
                    .lists
                    .get(&list)
                    .is_some_and(|l| l.cues.number(&id).is_ok()) =>
            {
                What::Cue(list, id, next)
            }
            _ => return Err("it is not in its own part".into()),
        };
        Thrown::new(e.number, what, alone)
    }
}

impl Trash {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Newest first.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Thrown>> {
        self.0.iter().rev()
    }

    /// Those that `other` does not have like this.
    pub(crate) fn differing(&self, other: &Trash) -> Trash {
        let same = |t: &&Arc<Thrown>| {
            let number = other.0.binary_search_by_key(&t.number, |o| o.number);
            number.is_ok_and(|at| other.0[at] == **t)
        };
        Trash(self.0.iter().filter(|t| !same(t)).cloned().collect())
    }

    pub fn put(&mut self, what: What, alone: Show) -> Result<(), String> {
        let number = self.0.last().map_or(0, |t| t.number) + 1;
        self.0.push(Arc::new(Thrown::new(number, what, alone)?));
        if self.0.len() > MOST {
            self.0.remove(0);
        }
        Ok(())
    }

    /// Take units that are gone out of the levels that deleted presets left.
    pub(crate) fn retain_levels(&mut self, stays: impl Fn(&String) -> bool) {
        for thrown in &mut self.0 {
            let What::Preset(id, used, left) = &thrown.what else {
                continue;
            };
            let mut kept = left.clone();
            for (_, _, level) in &mut kept {
                retain_level(level, &stays);
            }
            if kept != *left {
                let what = What::Preset(id.clone(), used.clone(), kept);
                // It was written before with more in it, so it can be again.
                if let Ok(new) = Thrown::new(thrown.number, what, thrown.alone.clone()) {
                    *thrown = Arc::new(new);
                }
            }
        }
    }

    /// Follow the actions or steps of an effect that got new places, in the
    /// levels that deleted presets left. `to` is where the one at a place is
    /// now: nowhere if it is gone, and more than one place if it was copied.
    pub(crate) fn move_levels(&mut self, effect: &str, to: impl Fn(usize) -> Vec<usize>) {
        for thrown in &mut self.0 {
            let What::Preset(id, used, left) = &thrown.what else {
                continue;
            };
            let mut moved = Vec::new();
            for (of, slot, level) in left {
                if of != effect {
                    moved.push((of.clone(), slot.clone(), level.clone()));
                    continue;
                }
                for at in to(slot.1) {
                    let slot = (slot.0, at, slot.2.clone());
                    moved.push((of.clone(), slot, level.clone()));
                }
            }
            if moved != *left {
                let what = What::Preset(id.clone(), used.clone(), moved);
                // Only copies make it longer, and an effect has few places.
                if let Ok(new) = Thrown::new(thrown.number, what, thrown.alone.clone()) {
                    *thrown = Arc::new(new);
                }
            }
        }
    }

    pub fn remove(&mut self, number: u64) {
        self.0.retain(|t| t.number != number);
    }

    pub fn dumps(&self) -> String {
        let all: Vec<&str> = self.0.iter().map(|t| t.text.as_str()).collect();
        format!("[{}]", all.join(","))
    }

    pub fn load(value: &Value) -> Result<Trash, String> {
        let all = value.as_array().ok_or("deleted must be an array")?;
        let mut trash = Trash::default();
        for value in all {
            let thrown = Thrown::load(&value.to_string()).map_err(|e| format!("deleted: {e}"))?;
            if trash.0.last().is_some_and(|t| t.number >= thrown.number) {
                return Err("deleted: the numbers must go up".into());
            }
            trash.0.push(Arc::new(thrown));
        }
        Ok(trash)
    }
}
