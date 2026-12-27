//! Authored group targets. Each rule has a stable link ID. The ordinary
//! programmer and cue changes are only their resolved fixture-level cache.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Constant(u16),
    Fan {
        first: u16,
        last: u16,
    },
    Linked(String),
    /// A step in a cycle, not an interpolation between old fixture phases.
    Spread(u32), // thousandths of a percent
    LibraryIndex,
    LibraryCount,
    ChaseWidth,
}

impl Value {
    pub fn level(&self, index: usize, n: usize) -> Option<u16> {
        match *self {
            Self::Constant(v) => Some(v),
            Self::Fan { first, last } => {
                if n <= 1 {
                    return Some(first);
                }
                let d = (n - 1) as i64;
                let x = i64::from(first) * (d - index as i64) + i64::from(last) * index as i64;
                Some(((x + d / 2) / d) as u16)
            }
            Self::Spread(spread) => {
                let behind = f64::from(spread) / 100_000.0 * index as f64 / n.max(1) as f64;
                Some(((-behind).rem_euclid(1.0) * 65536.0 - 1e-6).ceil() as u32 as u16)
            }
            Self::LibraryIndex => u16::try_from(index).ok(),
            Self::LibraryCount => u16::try_from(n).ok(),
            Self::ChaseWidth => u16::try_from(65536_usize.div_ceil(n.max(2))).ok(),
            Self::Linked(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub group: String,
    pub attribute: String,
    pub value: Value,
}

/// A tracking shield at a cue boundary. The release keys are only a cache:
/// they must move along with the group and never become fixed fixture data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shield {
    pub restore: Option<String>,
    #[serde(default)]
    pub releases: BTreeSet<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Recipes {
    made: u64,
    pub rules: BTreeMap<String, Rule>,
    pub cues: BTreeMap<u64, BTreeMap<String, BTreeSet<String>>>,
    /// List, boundary cue, rule being shielded, its previous logical value.
    pub shields: BTreeMap<u64, BTreeMap<String, BTreeMap<String, Shield>>>,
    /// Per preset rule, the keys written by the resolver (rather than fixed by the operator).
    pub presets: BTreeMap<String, BTreeMap<String, BTreeSet<(String, String)>>>,
}

impl Recipes {
    pub fn add(&mut self, rule: Rule) -> String {
        self.made += 1;
        let id = format!("recipe-{:020}", self.made);
        self.rules.insert(id.clone(), rule);
        id
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn same_target(&self, a: &str, b: &str) -> bool {
        self.rules
            .get(a)
            .zip(self.rules.get(b))
            .is_some_and(|(a, b)| a.group == b.group && a.attribute == b.attribute)
    }

    pub fn active_at(&self, at: u64, order: &[String], target: &str) -> Option<String> {
        let mut active = None;
        for cue in order {
            if let Some(shields) = self.shields.get(&at).and_then(|cs| cs.get(cue)) {
                for (id, shield) in shields {
                    if self.same_target(id, target) {
                        active.clone_from(&shield.restore);
                    }
                }
            }
            if let Some(ids) = self.cues.get(&at).and_then(|cs| cs.get(cue)) {
                for id in ids {
                    if self.same_target(id, target) {
                        active = Some(id.clone());
                    }
                }
            }
        }
        active
    }

    pub fn shield(&mut self, at: u64, cue: &str, id: &str, restore: Option<String>) {
        self.shields
            .entry(at)
            .or_default()
            .entry(cue.into())
            .or_default()
            .insert(
                id.into(),
                Shield {
                    restore,
                    releases: BTreeSet::new(),
                },
            );
    }

    pub fn assign(&mut self, at: u64, cue: &str, ids: &BTreeSet<String>) {
        let mut old = self
            .cues
            .get(&at)
            .and_then(|cs| cs.get(cue))
            .cloned()
            .unwrap_or_default();
        old.retain(|a| !ids.iter().any(|b| self.same_target(a, b)));
        old.extend(ids.iter().cloned());
        if !old.is_empty() {
            self.cues.entry(at).or_default().insert(cue.into(), old);
        }
    }
}
