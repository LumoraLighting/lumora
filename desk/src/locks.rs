//! What a user changes is theirs for a while, so that two people do not undo
//! the work of each other: a cue, preset, group, effect, macro, snapshot or
//! cue list, until [`CHANGED`] after their last change of it, or with `lock`
//! until `unlock` or until they have been away for [`AWAY`].
//!
//! The person at the computer, each user on the network and each other program
//! is one of those who can have them. A cue list covers its cues, but who has a
//! cue of it keeps that one.
//!
//! What a change is about is found by comparing the show before and after it,
//! in [`crate::editor`]. Nothing here is in the show or in a file.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lumora_engine::cues::CueList;

use crate::history::Made;
use crate::show::{List, Show};
use crate::users::same_name;

/// What was changed is theirs for so long after the change.
pub const CHANGED: Duration = Duration::from_secs(30);
/// What was locked opens when its user has not asked for anything for so long.
pub const AWAY: Duration = Duration::from_secs(60);

/// What time it is.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// One who can have something.
#[derive(Debug, Clone)]
pub(crate) enum Person {
    Desk,
    User(String),
    Program(String),
    /// The calendar is nobody who is here, and has nothing of the desk's.
    Calendar,
}

impl Person {
    /// Who makes what is made now.
    pub(crate) fn of(made: &Made) -> Person {
        match made.from.strip_prefix("app ") {
            _ if made.user => Person::User(made.who.clone()),
            Some(name) => Person::Program(name.to_string()),
            None if made.from == "calendar" => Person::Calendar,
            None => Person::Desk,
        }
    }

    pub(crate) fn is(&self, other: &Person) -> bool {
        match (self, other) {
            (Person::Desk, Person::Desk) | (Person::Calendar, Person::Calendar) => true,
            (Person::User(a), Person::User(b)) => same_name(a, b),
            (Person::Program(a), Person::Program(b)) => a == b,
            _ => false,
        }
    }

    pub(crate) fn name(&self) -> String {
        match self {
            Person::Desk => "the person at the computer".into(),
            Person::User(name) => name.clone(),
            Person::Program(name) => format!("the program {name}"),
            Person::Calendar => "the calendar".into(),
        }
    }
}

/// What can be had, by the id that the show knows it by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Thing {
    /// A cue, by its list and its id.
    Cue(u64, String),
    /// A cue list: how it is set up, and that it is there.
    List(u64),
    Group(String),
    Preset(String),
    Effect(String),
    Macro(String),
    Snapshot(String),
}

impl Thing {
    /// What to call it, as it is in the first of these shows that has it.
    pub(crate) fn call(&self, shows: &[&Show]) -> String {
        let found = shows.iter().find_map(|show| {
            let numbered = |kind: &str, about: &crate::objects::About| {
                format!("{kind} {} {}", about.exact(), about.name)
            };
            match self {
                Thing::Cue(list, id) => {
                    let list = show.lists.get(list)?;
                    let number = list.cues.number(id).ok()?;
                    Some(format!(
                        "cue {number} of {}",
                        crate::editor::call_list(list)
                    ))
                }
                Thing::List(id) => show.lists.get(id).map(crate::editor::call_list),
                Thing::Group(id) => show.groups.get(id).map(|o| numbered("group", &o.about)),
                Thing::Preset(id) => show
                    .presets
                    .get(id)
                    .map(|o| numbered("preset", &o.about))
                    .or_else(|| show.palettes.get(id).map(|o| numbered("palette", &o.about))),
                Thing::Effect(id) => show.effects.get(id).map(|o| numbered("effect", &o.about)),
                Thing::Macro(id) => show.macros.get(id).map(|o| numbered("macro", &o.about)),
                Thing::Snapshot(id) => show
                    .snapshots
                    .get(id)
                    .map(|o| numbered("snapshot", &o.about)),
            }
        });
        found.unwrap_or_else(|| "something that was deleted".into())
    }

    pub(crate) fn is_in(&self, show: &Show) -> bool {
        match self {
            Thing::Cue(list, id) => {
                let list = show.lists.get(list);
                list.is_some_and(|l| l.cues.number(id).is_ok())
            }
            Thing::List(id) => show.lists.contains_key(id),
            Thing::Group(id) => show.groups.get(id).is_some(),
            Thing::Preset(id) => show.presets.get(id).is_some() || show.palettes.get(id).is_some(),
            Thing::Effect(id) => show.effects.get(id).is_some(),
            Thing::Macro(id) => show.macros.get(id).is_some(),
            Thing::Snapshot(id) => show.snapshots.get(id).is_some(),
        }
    }
}

/// All that a change from `old` to `new` is a change of. Every part of a show
/// is named here, so that a new one gets a place too.
pub(crate) fn changed(old: &Show, new: &Show) -> Vec<Thing> {
    let Show {
        lists,
        groups,
        presets,
        preset_types,
        preset_shared,
        palettes,
        palette_links,
        group_recipes,
        effects,
        macros,
        snapshots,
        // These are not locked.
        lists_gone: _,
        deleted: _,
        engine_numbers: _,
        features: _,
        families: _,
        curves: _,
        masters: _,
        exempt: _,
        songs: _,
        calendar: _,
        calendar_place: _,
        calendar_off: _,
        timelines: _,
        timecode: _,
        outside: _,
        tempo: _,
        speeds: _,
        patch: _,
        places: _,
        targets: _,
        variables: _,
        outputs: _,
        pages: _,
        plugins: _,
        hands: _,
        keys: _,
        controls: _,
        midi: _,
        midi_clock: _,
        sound_input: _,
        sound_follow: _,
    } = old;
    let mut found = Vec::new();

    if *lists != new.lists {
        let ids: BTreeSet<&u64> = lists.keys().chain(new.lists.keys()).collect();
        for &id in ids {
            changed_list(id, lists.get(&id), new.lists.get(&id), &mut found);
        }
    }

    macro_rules! objects {
        ($old:expr, $new:expr, $thing:expr) => {
            for id in $old.ids().union(&$new.ids()) {
                if $old.get(id) != $new.get(id) {
                    found.push($thing(id.clone()));
                }
            }
        };
    }
    objects!(groups, new.groups, Thing::Group);
    objects!(effects, new.effects, Thing::Effect);
    objects!(macros, new.macros, Thing::Macro);
    objects!(snapshots, new.snapshots, Thing::Snapshot);
    let palette_ids: BTreeSet<_> = palettes
        .iter()
        .chain(new.palettes.iter())
        .map(|(_, id, _)| id)
        .collect();
    for id in palette_ids {
        if palettes.get(id) != new.palettes.get(id) {
            found.push(Thing::Preset(id.clone()));
        }
    }
    for id in presets.ids().union(&new.presets.ids()) {
        if palettes.get(id) != new.palettes.get(id)
            || palette_links.get(id) != new.palette_links.get(id)
            || presets.get(id) != new.presets.get(id)
            || preset_types.get(id) != new.preset_types.get(id)
            || preset_shared.get(id) != new.preset_shared.get(id)
            || group_recipes.presets.get(id) != new.group_recipes.presets.get(id)
        {
            found.push(Thing::Preset(id.clone()));
        }
    }
    for at in group_recipes
        .cues
        .keys()
        .chain(new.group_recipes.cues.keys())
        .chain(group_recipes.shields.keys())
        .chain(new.group_recipes.shields.keys())
        .chain(group_recipes.order.keys())
        .chain(new.group_recipes.order.keys())
        .chain(group_recipes.parts.keys())
        .chain(new.group_recipes.parts.keys())
        .collect::<BTreeSet<_>>()
    {
        let (a, b) = (group_recipes.cues.get(at), new.group_recipes.cues.get(at));
        let (x, y) = (
            group_recipes.shields.get(at),
            new.group_recipes.shields.get(at),
        );
        let (o, p) = (group_recipes.order.get(at), new.group_recipes.order.get(at));
        let (m, n) = (group_recipes.parts.get(at), new.group_recipes.parts.get(at));
        for cue in a
            .into_iter()
            .chain(b)
            .flat_map(|c| c.keys())
            .chain(x.into_iter().chain(y).flat_map(|c| c.keys()))
            .chain(o.into_iter().chain(p).flat_map(|c| c.keys()))
            .chain(m.into_iter().chain(n).flat_map(|c| c.keys()))
            .collect::<BTreeSet<_>>()
        {
            if a.and_then(|c| c.get(cue)) != b.and_then(|c| c.get(cue))
                || x.and_then(|c| c.get(cue)) != y.and_then(|c| c.get(cue))
                || o.and_then(|c| c.get(cue)) != p.and_then(|c| c.get(cue))
                || m.and_then(|c| c.get(cue)) != n.and_then(|c| c.get(cue))
            {
                found.push(Thing::Cue(*at, cue.clone()));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn changed_list(id: u64, old: Option<&List>, new: Option<&List>, found: &mut Vec<Thing>) {
    if old == new {
        return;
    }
    let setup = |list: &List| {
        let List {
            number,
            marks,
            name,
            priority,
            priorities,
            mix,
            cue_only,
            fade_us,
            faders,
            release_us,
            // Each cue is looked at by itself.
            cues: _,
            cue_marks: _,
            gone: _,
        } = list;
        (
            (*number, marks.clone(), name.clone()),
            (*priority, priorities.clone(), mix.clone(), *cue_only),
            (*fade_us, faders.clone(), *release_us),
        )
    };
    if old.map(setup) != new.map(setup) {
        found.push(Thing::List(id));
    }
    let none = CueList::default();
    let (was, is) = (
        old.map_or(&none, |l| &l.cues),
        new.map_or(&none, |l| &l.cues),
    );
    // Those that are new or differ, and those that are gone.
    let (differ, gone) = is.since(was);
    let mut cues: BTreeSet<String> = gone.into_iter().collect();
    let differ = differ.order().into_iter();
    cues.extend(differ.filter(|cue| !same_cue(was, is, cue)));
    let marks = [old, new].into_iter().flatten();
    for cue in marks.flat_map(|l| l.cue_marks.keys()) {
        let of = |l: Option<&List>| l.and_then(|l| l.cue_marks.get(cue).cloned());
        if of(old) != of(new) {
            cues.insert(cue.clone());
        }
    }
    found.extend(cues.into_iter().map(|cue| Thing::Cue(id, cue)));
}

/// Whether nothing of the cue differs but values that follow a preset, which
/// are changes of the preset.
fn same_cue(old: &CueList, new: &CueList, id: &str) -> bool {
    let rest = |c: &CueList| {
        (
            c.number(id).ok().map(str::to_string),
            c.is_block(id),
            c.timing(id),
            c.own_times(id).cloned(),
            c.shifts(id).cloned(),
            c.parts(id).cloned(),
            c.name(id).map(|n| n.map(str::to_string)),
            c.tempo(id),
            c.follow_us(id),
            c.hang_us(id),
            c.mib(id),
            c.asserts(id),
        )
    };
    let (Ok(was), Ok(is)) = (old.changes(id), new.changes(id)) else {
        return false;
    };
    rest(old) == rest(new)
        && was.len() == is.len()
        && was.iter().zip(is).all(|((key, a), (other, b))| {
            let link = new.link_in(id, key);
            key == other && old.link_in(id, key) == link && (link.is_some() || a == b)
        })
}

#[derive(Clone)]
pub(crate) struct Held {
    pub(crate) by: Person,
    /// When they changed it last.
    changed: Option<Instant>,
    /// Whether they have locked it.
    kept: bool,
}

/// Who has what now.
#[derive(Clone)]
pub(crate) struct Locks {
    pub(crate) held: BTreeMap<Thing, Held>,
    /// While the person at the computer takes back steps, which can be those
    /// of programs, as they answer for what programs do there.
    pub(crate) answering: bool,
    /// When each asked for something last.
    seen: Vec<(Person, Instant)>,
    clock: Clock,
}

impl Default for Locks {
    fn default() -> Locks {
        Locks {
            held: BTreeMap::new(),
            answering: false,
            seen: Vec::new(),
            clock: Arc::new(Instant::now),
        }
    }
}

impl Locks {
    pub(crate) fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// Forget what has run out.
    pub(crate) fn expire(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let now = (self.clock)();
        let seen = &self.seen;
        self.held.retain(|_, held| {
            let here = |(who, at): &(Person, Instant)| {
                who.is(&held.by) && now.saturating_duration_since(*at) < AWAY
            };
            held.kept &= seen.iter().any(here);
            let fresh = |at| now.saturating_duration_since(at) < CHANGED;
            held.kept || held.changed.is_some_and(fresh)
        });
    }

    /// This one has asked for something.
    pub(crate) fn seen(&mut self, who: &Person) {
        // First, as one who was away does not get back what has opened.
        self.expire();
        let now = (self.clock)();
        match self.seen.iter_mut().find(|(other, _)| other.is(who)) {
            Some((_, at)) => *at = now,
            None => self.seen.push((who.clone(), now)),
        }
    }

    /// Whether this one has not asked for anything for [`AWAY`].
    pub(crate) fn away(&self, who: &Person) -> bool {
        let now = (self.clock)();
        !self
            .seen
            .iter()
            .any(|(other, at)| other.is(who) && now.saturating_duration_since(*at) < AWAY)
    }

    /// Whether another than this one has anything.
    pub(crate) fn others(&mut self, who: &Person) -> bool {
        self.expire();
        self.held.values().any(|h| !h.by.is(who))
    }

    fn other(&self, who: &Person, thing: &Thing) -> Option<&Person> {
        let held = self.held.get(thing).filter(|h| {
            // Unless they have locked it.
            let answered = self.answering && matches!(h.by, Person::Program(_));
            !h.by.is(who) && (h.kept || !answered)
        });
        held.map(|h| &h.by)
    }

    /// Who keeps this one from changing the thing, and what of theirs does.
    pub(crate) fn in_the_way(&self, who: &Person, thing: &Thing) -> Option<(Thing, Person)> {
        if let Some(by) = self.other(who, thing) {
            return Some((thing.clone(), by.clone()));
        }
        let Thing::Cue(list, _) = thing else {
            return None;
        };
        // One who has the cue keeps it, also in the list of another.
        if self.held.contains_key(thing) {
            return None;
        }
        let list = Thing::List(*list);
        let by = self.other(who, &list)?.clone();
        Some((list, by))
    }

    /// A cue of this list that another has.
    pub(crate) fn cue_of_another(&self, who: &Person, list: u64) -> Option<(Thing, Person)> {
        let mut held = self.held.iter();
        held.find(|(thing, h)| matches!(thing, Thing::Cue(l, _) if *l == list) && !h.by.is(who))
            .map(|(thing, h)| (thing.clone(), h.by.clone()))
    }

    fn held_by(&mut self, who: &Person, thing: Thing) -> &mut Held {
        let held = self.held.entry(thing).or_insert_with(|| Held {
            by: who.clone(),
            changed: None,
            kept: false,
        });
        if !held.by.is(who) {
            (held.by, held.changed, held.kept) = (who.clone(), None, false);
        }
        held
    }

    /// This one has changed these things, and `show` is as it is after that.
    pub(crate) fn take(&mut self, who: &Person, things: Vec<Thing>, show: &Show) {
        let now = (self.clock)();
        for thing in things {
            // What is deleted could not be named to unlock it.
            let there = thing.is_in(show);
            let held = self.held_by(who, thing);
            held.changed = Some(now);
            held.kept &= there;
        }
    }

    /// `lock`
    pub(crate) fn keep(&mut self, who: &Person, thing: Thing) {
        self.held_by(who, thing).kept = true;
    }

    /// Drop all that this one has.
    pub(crate) fn forget(&mut self, who: &Person) {
        self.held.retain(|_, h| !h.by.is(who));
    }
}
