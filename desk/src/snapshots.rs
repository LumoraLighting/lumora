//! Snapshots: which cue lists were on, at which cue and level. The show keeps
//! them as [`crate::objects::Objects`].

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The most cue lists in one snapshot.
pub const MAX_LISTS: usize = 500;

/// A cue list that was on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playing {
    /// The id of the cue list, its key in [`crate::show::Show::lists`]. Not its
    /// number, which can be changed.
    pub list: u64,
    /// The id of the cue that it was at.
    pub cue: String,
    /// The level of the list. 65535 is full.
    pub level: u16,
}

pub type Snapshot = Vec<Playing>;

/// Whether a snapshot can be kept. A list or cue that is not in the show is no
/// fault, as they can be deleted after the snapshot was made.
pub fn check(snapshot: &[Playing]) -> Result<(), String> {
    if snapshot.len() > MAX_LISTS {
        return Err(format!("a snapshot has at most {MAX_LISTS} cue lists"));
    }
    let mut seen = BTreeSet::new();
    for playing in snapshot {
        if playing.list == 0 {
            return Err("cue lists have ids from 1".into());
        }
        if playing.cue.is_empty() {
            return Err(format!("the cue list with id {} has no cue", playing.list));
        }
        if !seen.insert(playing.list) {
            return Err(format!(
                "the cue list with id {} is there twice",
                playing.list
            ));
        }
    }
    Ok(())
}
