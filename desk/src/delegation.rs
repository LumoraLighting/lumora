//! Session-scoped designer assignments. Drafts never enter the saved show.
use std::collections::{BTreeMap, BTreeSet};

use lumora_engine::playback::Key;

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
        self.finished.push((request, status));
        if self.finished.len() > 32 {
            self.finished.remove(0);
        }
    }
}
