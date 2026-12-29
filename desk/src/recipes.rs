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
    SpatialSpread {
        spread: u32,
        by: Spatial,
    },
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
            Self::Linked(_) | Self::SpatialSpread { .. } => None,
        }
    }
}

/// Keep the spatial distribution as intent, not the phases of the old rig.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spatial {
    X,
    Y,
    Z,
    From([String; 3]),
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
    /// Fixed values from before the shielded group store, put back at this
    /// boundary. Also only a cache: unit, attribute and value.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub holds: BTreeSet<(String, String, u16)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Recipes {
    made: u64,
    pub rules: BTreeMap<String, Rule>,
    pub cues: BTreeMap<u64, BTreeMap<String, BTreeSet<String>>>,
    /// Explicit order for snapshots or moved assignments. Ordinary assignments
    /// without an order use the stable rule creation IDs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub order: BTreeMap<u64, BTreeMap<String, Vec<String>>>,
    /// Whole-group cue parts retain timing across a change in membership.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub parts: BTreeMap<u64, BTreeMap<String, BTreeMap<String, u8>>>,
    /// List, boundary cue, rule being shielded, its previous logical value.
    pub shields: BTreeMap<u64, BTreeMap<String, BTreeMap<String, Shield>>>,
    /// Per preset rule, the keys written by the resolver (rather than fixed by the operator).
    pub presets: BTreeMap<String, BTreeMap<String, BTreeSet<(String, String)>>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CueRecipes {
    pub ids: BTreeSet<String>,
    pub order: Vec<String>,
    pub shields: BTreeMap<String, Shield>,
    pub parts: BTreeMap<String, u8>,
}

impl CueRecipes {
    pub(crate) fn same_authored(&self, other: &Self) -> bool {
        let normalize = |data: &Self| {
            let mut data = data.clone();
            for shield in data.shields.values_mut() {
                shield.releases.clear();
                shield.holds.clear();
            }
            for id in &data.ids {
                if !data.order.contains(id) {
                    data.order.push(id.clone());
                }
            }
            data
        };
        normalize(self) == normalize(other)
    }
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

    pub(crate) fn has_registry(&self) -> bool {
        self.made != 0 || !self.is_empty()
    }

    /// Authored IDs (including the old value kept by a tracking boundary).
    pub(crate) fn authored_ids(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for assigned in self.cues.values().flat_map(|cs| cs.values()) {
            ids.extend(assigned.iter().cloned());
        }
        for shields in self.shields.values().flat_map(|cs| cs.values()) {
            for (id, shield) in shields {
                ids.insert(id.clone());
                ids.extend(shield.restore.iter().cloned());
            }
        }
        for preset in self.presets.values() {
            ids.extend(preset.keys().cloned());
        }
        ids
    }

    pub fn same_target(&self, a: &str, b: &str) -> bool {
        self.rules
            .get(a)
            .zip(self.rules.get(b))
            .is_some_and(|(a, b)| a.group == b.group && a.attribute == b.attribute)
    }

    pub(crate) fn cue_data(&self, at: u64, cue: &str) -> CueRecipes {
        CueRecipes {
            ids: self
                .cues
                .get(&at)
                .and_then(|cs| cs.get(cue))
                .cloned()
                .unwrap_or_default(),
            order: self
                .order
                .get(&at)
                .and_then(|cs| cs.get(cue))
                .cloned()
                .unwrap_or_default(),
            parts: self
                .parts
                .get(&at)
                .and_then(|cs| cs.get(cue))
                .cloned()
                .unwrap_or_default(),
            shields: self
                .shields
                .get(&at)
                .and_then(|cs| cs.get(cue))
                .cloned()
                .unwrap_or_default(),
        }
    }

    pub(crate) fn set_cue_data(&mut self, at: u64, cue: &str, data: CueRecipes) {
        fn set<T>(
            map: &mut BTreeMap<u64, BTreeMap<String, T>>,
            at: u64,
            cue: &str,
            v: T,
            empty: bool,
        ) {
            if empty {
                if let Some(cs) = map.get_mut(&at) {
                    cs.remove(cue);
                    if cs.is_empty() {
                        map.remove(&at);
                    }
                }
            } else {
                map.entry(at).or_default().insert(cue.into(), v);
            }
        }
        let no_ids = data.ids.is_empty();
        let no_order = data.order.is_empty();
        let no_shields = data.shields.is_empty();
        set(&mut self.cues, at, cue, data.ids, no_ids);
        set(&mut self.order, at, cue, data.order, no_order);
        set(&mut self.shields, at, cue, data.shields, no_shields);
        let no_parts = data.parts.is_empty();
        set(&mut self.parts, at, cue, data.parts, no_parts);
    }

    pub(crate) fn only_cues(&self, at: u64, cues: &[String]) -> Self {
        let mut alone = Self {
            made: self.made,
            rules: self.rules.clone(),
            ..Self::default()
        };
        for cue in cues {
            alone.set_cue_data(at, cue, self.cue_data(at, cue));
        }
        let ids = alone.authored_ids();
        alone.rules.retain(|id, _| ids.contains(id));
        alone
    }

    pub(crate) fn only_preset(&self, id: &str) -> Self {
        let mut alone = Self {
            made: self.made,
            rules: self.rules.clone(),
            ..Self::default()
        };
        if let Some(data) = self.presets.get(id) {
            alone.presets.insert(id.into(), data.clone());
        }
        let ids = alone.authored_ids();
        alone.rules.retain(|id, _| ids.contains(id));
        alone
    }

    pub(crate) fn ordered_ids(&self, at: u64, cue: &str, ids: &BTreeSet<String>) -> Vec<String> {
        let mut order = self
            .order
            .get(&at)
            .and_then(|cs| cs.get(cue))
            .cloned()
            .unwrap_or_default();
        order.retain(|id| ids.contains(id));
        for id in ids {
            if !order.contains(id) {
                order.push(id.clone());
            }
        }
        order
    }

    pub(crate) fn active_rules(
        &self,
        at: u64,
        order: &[String],
        block: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        self.visit_active(at, order, block, |_, _| {})
    }

    /// The authored logical state after each cue, including hidden overlapping
    /// rules. The same transition logic is used for group tracking inspection
    /// and the editor's active-at lookup.
    pub(crate) fn visit_active(
        &self,
        at: u64,
        order: &[String],
        block: impl Fn(&str) -> bool,
        mut visit: impl FnMut(&str, &[String]),
    ) -> Vec<String> {
        let mut active = Vec::<String>::new();
        let mut rank = BTreeMap::<String, usize>::new();
        let mut serial = 0usize;
        for cue in order {
            if block(cue) {
                active.clear();
            }
            let data = self.cue_data(at, cue);
            for (id, shield) in &data.shields {
                active.retain(|a| !self.same_target(a, id));
                if let Some(restore) = &shield.restore {
                    active.push(restore.clone());
                }
            }
            active.sort_by_key(|id| rank.get(id).copied().unwrap_or(0));
            for id in self.ordered_ids(at, cue, &data.ids) {
                active.retain(|a| !self.same_target(a, &id));
                serial += 1;
                rank.insert(id.clone(), serial);
                active.push(id);
            }
            visit(cue, &active);
        }
        active
    }

    pub fn active_at(
        &self,
        at: u64,
        order: &[String],
        target: &str,
        block: impl Fn(&str) -> bool,
    ) -> Option<String> {
        self.active_rules(at, order, block)
            .into_iter()
            .find(|id| self.same_target(id, target))
    }

    /// The logical result when a deleted cue hands its values to the next.
    pub(crate) fn merge_cue_data(
        &self,
        mut first: CueRecipes,
        second: CueRecipes,
        second_block: bool,
    ) -> CueRecipes {
        if second_block {
            return second;
        }
        let second_targets: Vec<_> = second.ids.iter().chain(second.shields.keys()).collect();
        let moved = |id: &str| {
            !second_targets
                .iter()
                .any(|other| self.same_target(id, other))
        };
        let ordered = |data: &CueRecipes| {
            let mut ids = data.order.clone();
            for id in &data.ids {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            ids
        };
        let mut order = ordered(&first);
        order.retain(|id| moved(id));
        first.ids.retain(|id| moved(id));
        first.shields.retain(|id, _| moved(id));
        order.extend(ordered(&second));
        first.ids.extend(second.ids);
        first.shields.extend(second.shields);
        first.order = order;
        // Like fixed cue deletion, timing belongs to the surviving cue.
        first.parts = second.parts;
        first
    }

    /// Let the values that were put back at boundaries be ordinary fixed
    /// values from now on.
    pub(crate) fn keep_holds(&mut self, at: u64) {
        let shields = self.shields.get_mut(&at).into_iter();
        for shield in shields.flat_map(|cues| cues.values_mut()) {
            shield.values_mut().for_each(|s| s.holds.clear());
        }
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
                    holds: BTreeSet::new(),
                },
            );
    }

    pub fn assign(&mut self, at: u64, cue: &str, ids: &BTreeSet<String>) {
        if ids.is_empty() {
            return;
        }
        let mut data = self.cue_data(at, cue);
        for new in ids {
            if let Some(old) = data
                .parts
                .keys()
                .find(|old| self.same_target(old, new))
                .cloned()
            {
                let part = data.parts.remove(&old).unwrap();
                data.parts.insert(new.clone(), part);
            }
        }
        data.ids
            .retain(|a| !ids.iter().any(|b| self.same_target(a, b)));
        data.order.retain(|a| data.ids.contains(a));
        if !data.order.is_empty() {
            data.order.extend(ids.iter().cloned());
        }
        data.ids.extend(ids.iter().cloned());
        self.set_cue_data(at, cue, data);
    }
}
