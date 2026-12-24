//! Masters as people make them. The engine gets them with units and attributes in place
//! of groups, tags and feature groups, see [`lumora_engine::masters`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::objects::same_tag;
use crate::show::Show;
use lumora_engine::masters::{Does, Master, Masters, AS_IT_IS};
use lumora_engine::playback::Key;
use lumora_engine::wire::Look;

/// The fastest for speed and rate, and the slowest for rate, as a level.
const FASTEST: u16 = 4 * AS_IT_IS;
const SLOWEST: u16 = AS_IT_IS / 10;

/// What a master is over, or what is free of one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// The id of a unit or a cell.
    Unit(String),
    Group(String),
    /// Groups or cue lists that have it.
    Tag(String),
    List(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub does: Does,
    /// Attributes, groups and feature groups. `None` is all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<BTreeSet<String>>,
    /// `None` is all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<BTreeSet<Scope>>,
    /// The id of the one that this is under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<String>,
}

impl Default for Hold {
    fn default() -> Hold {
        Hold {
            does: Does::Values,
            parts: Some(BTreeSet::from(["dimmer".into()])),
            over: None,
            under: None,
        }
    }
}

impl Hold {
    /// Whether it can be over this.
    pub fn takes(&self, scope: &Scope) -> bool {
        match scope {
            Scope::Tag(_) => true,
            Scope::List(_) => self.does.is_for_lists(),
            _ => !self.does.is_for_lists(),
        }
    }

    /// `the dimmer`, in words.
    pub fn what(&self) -> String {
        let parts = self.parts.iter().flatten().cloned().collect::<Vec<_>>();
        let of = match parts.is_empty() {
            true => String::new(),
            false => format!(" of {}", parts.join(", ")),
        };
        match self.does {
            Does::Values if parts.is_empty() => "all values".into(),
            Does::Values => parts.join(", "),
            Does::Effects => format!("the size of effects{of}"),
            Does::Speed => format!("the speed of effects{of}"),
            Does::Lists => "the level of cue lists".into(),
            Does::Rate => "how fast cues go".into(),
        }
    }

    /// From percent, if it goes there.
    pub fn level(&self, percent: &str) -> Result<u16, String> {
        let number = percent.strip_suffix('%').unwrap_or(percent);
        let number = number.replace(',', ".").parse::<f64>().ok();
        let (least, most) = self.range();
        let number = number.filter(|p| (least..=most).contains(p));
        let number =
            number.ok_or_else(|| format!("it goes from {least} to {most}, not {percent}"))?;
        Ok((number / 100.0 * f64::from(self.does.rest())).round() as u16)
    }

    pub fn percent(&self, level: u16) -> f64 {
        (f64::from(level) * 1000.0 / f64::from(self.does.rest())).round() / 10.0
    }

    /// In percent.
    pub fn range(&self) -> (f64, f64) {
        let of = |level: u16| f64::from(level) * 100.0 / f64::from(AS_IT_IS);
        match self.does {
            Does::Speed => (0.0, of(FASTEST)),
            Does::Rate => (of(SLOWEST), of(FASTEST)),
            _ => (0.0, 100.0),
        }
    }
}

/// What the grand master and blackout leave alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Exempt {
    pub grand: BTreeSet<Scope>,
    pub blackout: BTreeSet<Scope>,
}

impl Exempt {
    pub fn is_empty(&self) -> bool {
        self.grand.is_empty() && self.blackout.is_empty()
    }
}

impl Show {
    fn units_in(&self, over: &BTreeSet<Scope>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for scope in over {
            match scope {
                Scope::Unit(id) => {
                    out.insert(id.clone());
                }
                Scope::Group(id) => {
                    out.extend(
                        self.groups
                            .get(id)
                            .into_iter()
                            .flat_map(|g| g.holds.clone()),
                    );
                }
                Scope::Tag(tag) => {
                    let with = self.groups.iter().filter(|(_, g)| g.about.marks.has(tag));
                    out.extend(with.flat_map(|(_, g)| g.holds.clone()));
                }
                Scope::List(_) => {}
            }
        }
        out
    }

    fn lists_in(&self, over: &BTreeSet<Scope>) -> BTreeSet<u64> {
        let is = |id: u64, tags: &[String]| {
            over.iter().any(|scope| match scope {
                Scope::List(list) => *list == id,
                Scope::Tag(tag) => tags.iter().any(|t| same_tag(t, tag)),
                _ => false,
            })
        };
        let lists = self.lists.iter();
        let lists = lists.filter(|(id, l)| is(**id, &l.marks.tags));
        lists.map(|(id, _)| *id).collect()
    }

    /// As the engine wants them.
    pub fn engine_masters(&self) -> Masters {
        let master = |h: &Hold| {
            let parts = h.parts.as_ref().map(|parts| {
                let each = |p: &String| match self.features.get(p) {
                    Some(attributes) => attributes.clone(),
                    None => BTreeSet::from([p.clone()]),
                };
                parts.iter().flat_map(each).collect()
            });
            let over = h.over.as_ref();
            Master {
                does: h.does,
                parts,
                units: over.map(|o| self.units_in(o)),
                lists: over.map(|o| self.lists_in(o)),
                under: h.under.clone(),
            }
        };
        let all = self.masters.iter();
        Masters {
            all: all.map(|(id, m)| (id.clone(), master(&m.holds))).collect(),
            free: self.units_in(&self.exempt.grand),
            lit: self.units_in(&self.exempt.blackout),
        }
    }

    /// `group Hall`, for all but units, which are told together by `units`.
    pub fn call_scope(&self, scope: &Scope) -> String {
        match scope {
            Scope::Unit(id) => format!("unit {id}"),
            Scope::Group(id) => match self.groups.get(id) {
                Some(g) => format!("group {}", g.about.name),
                None => "a deleted group".into(),
            },
            Scope::Tag(tag) => format!("tag {tag}"),
            Scope::List(id) => match self.lists.get(id) {
                Some(l) => crate::editor::list_name(l),
                None => "a deleted list".into(),
            },
        }
    }

    /// For the control page. `number` is what people call a unit.
    pub fn scopes(
        &self,
        over: &BTreeSet<Scope>,
        number: impl Fn(&str) -> Option<String>,
    ) -> Vec<Value> {
        let one = |scope: &Scope| {
            let (kind, which, name) = match scope {
                Scope::Unit(id) => {
                    let n = number(id)?;
                    ("unit", n.clone(), format!("unit {n}"))
                }
                Scope::Group(id) => {
                    let g = self.groups.get(id)?;
                    ("group", g.about.number.to_string(), self.call_scope(scope))
                }
                Scope::Tag(tag) => ("tag", tag.clone(), self.call_scope(scope)),
                Scope::List(id) => {
                    let l = self.lists.get(id)?;
                    ("list", l.number.to_string(), self.call_scope(scope))
                }
            };
            Some(json!({ "kind": kind, "which": which, "name": name }))
        };
        over.iter().filter_map(one).collect()
    }

    /// The masters over a value that hold it back now, or make its effect slower or
    /// faster, in words.
    pub fn held(&self, look: &Look, (unit, name): &Key, does: Does) -> Vec<String> {
        let engine = self.engine_masters();
        let over = |id: &&String| {
            let m = engine.all.get(*id);
            m.is_some_and(|m| m.does == does && m.is_over(unit, name))
        };
        self.down(look, &engine.all.keys().filter(over).collect::<Vec<_>>())
    }

    /// The same for a cue list.
    pub fn held_list(&self, look: &Look, list: u64) -> Vec<String> {
        let engine = self.engine_masters();
        let over = |id: &&String| {
            let m = engine.all.get(*id);
            m.is_some_and(|m| m.does == Does::Lists && m.is_over_list(list))
        };
        self.down(look, &engine.all.keys().filter(over).collect::<Vec<_>>())
    }

    /// Those that are not at rest, and what they are under.
    fn down(&self, look: &Look, ids: &[&String]) -> Vec<String> {
        let mut told: BTreeMap<&str, String> = BTreeMap::new();
        for id in ids {
            let mut next = Some(id.as_str());
            while let Some((id, m)) = next.and_then(|id| Some((id, self.masters.get(id)?))) {
                if told.contains_key(id) {
                    break;
                }
                let level = look.masters.get(id).copied();
                let text = level.map(|l| {
                    let percent = m.holds.percent(l);
                    format!("master {} is at {percent}%", m.about.name)
                });
                told.insert(id, text.unwrap_or_default());
                next = m.holds.under.as_deref();
            }
        }
        told.into_values().filter(|t| !t.is_empty()).collect()
    }
}
