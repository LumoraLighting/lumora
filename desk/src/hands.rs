//! Programmers: what is set by hand, in as many versions as needed.
//!
//! Each holds values of its own. Those that are on lie over the cues, until a cue
//! sets the same after them (see the playback of the engine). Where more
//! than one has the same value, the one with the highest priority wins, then a
//! programmer of the local desk, then the one most recently activated. Editing
//! focus does not change the order. One that is
//! paused keeps its values and does nothing to the light, also while it is
//! worked in.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lumora_engine::playback::{Key, NORMAL};
use serde::{Deserialize, Serialize};

use crate::show::PRIORITIES;
use crate::users;

pub const MAX_NUMBER: u64 = 9999;
pub const MAX_NAME: usize = 60;

/// A value and the id of the preset it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub value: u16,
    pub preset: Option<String>,
}

pub type Values = BTreeMap<Key, Entry>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hand {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The user on the network whose it is. One without is of the person at the
    /// computer, also if it has the name of a user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Paused only because its show was opened, and not by anybody. It is kept,
    /// so that this is still known when the show is opened again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asleep: bool,
    pub on: bool,
    pub priority: u8,
    /// Goes up each time one is turned on.
    pub since: u64,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub recipes: BTreeSet<String>,
    #[serde(with = "rows")]
    pub values: Arc<Values>,
}

impl Hand {
    pub fn new(since: u64) -> Hand {
        Hand {
            name: None,
            user: None,
            asleep: false,
            on: true,
            priority: NORMAL,
            since,
            recipes: BTreeSet::new(),
            values: Arc::default(),
        }
    }

    /// Whether anybody would miss it.
    pub fn matters(&self) -> bool {
        self.name.is_some()
            || self.user.is_some()
            || !self.values.is_empty()
            || !self.recipes.is_empty()
    }
}

/// By number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Hands(pub BTreeMap<u64, Hand>);

impl Hands {
    /// For what comes from a file.
    pub fn check(&self) -> Result<(), String> {
        for (number, hand) in &self.0 {
            let named = hand.name.as_ref().is_none_or(|n| {
                !n.trim().is_empty()
                    && n.chars().count() <= MAX_NAME
                    && !n.chars().any(char::is_control)
            });
            let owned = hand.user.as_ref().is_none_or(|n| {
                !n.trim().is_empty()
                    && n.chars().count() <= users::MAX_NAME
                    && !n.chars().any(char::is_control)
            });
            let number_fits = (1..=MAX_NUMBER).contains(number);
            if !number_fits || !PRIORITIES.contains(&hand.priority) || !named || !owned {
                return Err(format!("programmers: {number} cannot be like that"));
            }
        }
        Ok(())
    }

    /// Those that are on, the one that wins last.
    pub fn active(&self) -> Vec<(u64, &Hand)> {
        let mut all: Vec<_> = self.0.iter().map(|(n, h)| (*n, h)).collect();
        all.retain(|(_, h)| h.on);
        all.sort_by_key(|(n, h)| (h.priority, h.user.is_none(), h.since, *n));
        all
    }

    /// What wins for each value, and the number of its programmer.
    pub fn together(&self) -> BTreeMap<&Key, (u16, u64)> {
        let active = self.active().into_iter();
        let each = active.flat_map(|(n, h)| h.values.iter().map(move |(k, e)| (k, (e.value, n))));
        each.collect()
    }

    /// What makes the show unsaved: not which are on, not the automatically
    /// made empty first programmer of a network user, and not a single one
    /// without a name, which is only what is in hand right now.
    pub fn worth(&self) -> Hands {
        let mut all = self.clone();
        all.0.retain(|_, h| {
            h.matters()
                && (h.user.is_none()
                    || !h.values.is_empty()
                    || !h.recipes.is_empty()
                    || h.name.as_ref() != h.user.as_ref())
        });
        if all.0.len() == 1 && all.0.values().all(|h| h.name.is_none()) {
            all.0.clear();
        }
        for hand in all.0.values_mut() {
            (hand.on, hand.since, hand.asleep) = (false, 0, false);
        }
        all
    }

    pub fn next_since(&self) -> u64 {
        let last = self.0.values().map(|h| h.since).max();
        last.unwrap_or(0).saturating_add(1)
    }

    /// The first number that nothing has.
    pub fn free(&self) -> u64 {
        let free = (1..).find(|n| !self.0.contains_key(n));
        free.unwrap_or(1)
    }
}

/// In a file: unit, attribute, value and preset.
mod rows {
    use std::sync::Arc;

    use super::{Entry, Values};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    type Row = (String, String, u16, Option<String>);

    pub fn serialize<S: Serializer>(values: &Arc<Values>, to: S) -> Result<S::Ok, S::Error> {
        let row = |((u, a), e): (&(String, String), &Entry)| -> Row {
            (u.clone(), a.clone(), e.value, e.preset.clone())
        };
        values.iter().map(row).collect::<Vec<_>>().serialize(to)
    }

    pub fn deserialize<'a, D: Deserializer<'a>>(from: D) -> Result<Arc<Values>, D::Error> {
        let rows = Vec::<Row>::deserialize(from)?.into_iter();
        let entry = |(u, a, value, preset)| ((u, a), Entry { value, preset });
        Ok(Arc::new(rows.map(entry).collect()))
    }
}
