//! Session-scoped designer assignments. Drafts never enter the saved show.
use std::collections::{BTreeMap, BTreeSet};

use lumora_engine::{effects, playback::Key};

use crate::{hands::Values, history::Made, palettes::Family};

#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub id: String,
    pub hand: u64,
    pub owner: Option<String>,
    pub designer: String,
    pub owner_account: Option<u64>,
    pub designer_account: u64,
    /// Who asked. What is returned is a step of theirs.
    pub asked: Made,
    pub family: Family,
    pub selection: Vec<String>,
    pub keys: BTreeSet<Key>,
    pub draft: Values,
    pub edited: usize,
    /// What a cue has had at some time while this was pending. A preview that
    /// is cancelled leaves it with the cue.
    pub taken: BTreeSet<Key>,
    /// What an effect command took out of the programmer. The draft has for
    /// these what nothing sets them to, and Done takes them out.
    pub removed: BTreeSet<Key>,
    /// The cue list that the owner was in when they asked. Times are proposed
    /// for its cues.
    pub list: u64,
    /// Proposed cue times. They are in no cue until the owner takes them.
    pub time: Option<CueTime>,
    /// The group that was selected by reference.
    pub reference: Option<String>,
    /// The groups whose references can come back, as they were.
    pub groups: BTreeMap<String, Vec<String>>,
    /// The effect commands that were given, which say how a phase is spread.
    pub effects: Vec<String>,
    /// What came back as references and what as fixed values.
    pub report: String,
}

/// Proposed times for what a cue sets of what was given.
#[derive(Clone, Debug)]
pub(crate) struct CueTime {
    /// The id of the cue, so that it can be renumbered meanwhile.
    pub cue: String,
    pub up_us: i64,
    pub down_us: i64,
    /// Without one, the delay stays as it is.
    pub delay_us: Option<i64>,
}

impl Request {
    /// Whether it is an assigned attribute or a value of an effect on one.
    pub fn covers(&self, (unit, name): &Key) -> bool {
        let attribute = effects::split(name).map_or(name.as_str(), |(a, _)| a);
        self.keys.contains(&(unit.clone(), attribute.to_string()))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Delegations {
    pub active: BTreeMap<String, Request>,
    /// Bounded terminal status; values remain in the originating programmer after Done.
    pub finished: Vec<(Request, &'static str)>,
}

impl Delegations {
    pub fn close(&mut self, mut request: Request, status: &'static str) {
        request.keys.clear();
        request.draft.clear();
        request.taken.clear();
        request.removed.clear();
        request.time = None;
        request.groups.clear();
        request.effects.clear();
        self.finished.push((request, status));
        if self.finished.len() > 32 {
            self.finished.remove(0);
        }
    }
}
