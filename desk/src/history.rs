//! What was changed, by whom and when, in `SHOW.history` next to the show, so
//! that Undo goes on after a restart.
//!
//! A step is kept as the parts of the show that it changed, as they were before
//! and after. The show has a print, and the steps begin at the place that has the
//! same one: the show can be saved, not saved, or from just before a crash.
//!
//! One step can also be taken back alone, after others. For that the show is
//! looked at in parts, such as one cue, one preset or one unit of the patch.
//! A part gets the value from before the step, if no later step has changed it
//! and nothing that was made later needs what would go.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::autosave::with_ending;
use crate::editor::State;
use crate::objects::same_tag;
use crate::show::{List, Show};
use lumora_engine::cues::CueList;
use lumora_engine::wire::MAIN;

/// In the list of what was changed.
const MAX_LOG: usize = 1000;
/// All steps in the file, in letters. The oldest go when there is more.
const MAX_TEXT: usize = 8_000_000;
const MAX_WORDS: usize = 200;

pub fn path_for(show: &Path) -> PathBuf {
    with_ending(show, ".history")
}

/// Who did something.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Made {
    /// In milliseconds since 1970.
    pub at: u64,
    pub who: String,
    /// Where they did it, such as in the terminal, or the address of a user.
    pub from: String,
    /// The command.
    pub what: String,
    /// Whether a user on the network did it, see `Runner::as_user`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub user: bool,
    /// What the step is known by, also after a restart. 0 is not known, as in
    /// the list of changes of an older file.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub id: u64,
    /// The id of the step that this one took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes: Option<u64>,
    /// The others that it took back with that one, all of one movement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub takes_too: Vec<u64>,
    /// The movement of a page that it is a piece of. All pieces of one are
    /// taken back together.
    #[serde(default, skip_serializing_if = "not_of_a_page")]
    pub movement: Option<u64>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Such as a macro, which are counted anew at each start.
fn not_of_a_page(movement: &Option<u64>) -> bool {
    movement.is_none_or(|m| m >> 62 != 0)
}

fn is_false(b: &bool) -> bool {
    !*b
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |t| u64::try_from(t.as_millis()).unwrap_or(0))
}

impl Made {
    /// The ids of the steps that this one took back.
    pub fn taken(&self) -> impl Iterator<Item = u64> + '_ {
        self.takes.iter().chain(&self.takes_too).copied()
    }

    /// One movement or press can do more than one thing.
    pub fn also(&mut self, what: &str) {
        let first = |text: &str| text.split(' ').next().map(str::to_string);
        let last = self.what.rfind(", ").map_or(0, |i| i + 2);
        if first(&self.what[last..]) == first(what) {
            self.what.truncate(last);
        } else {
            self.what += ", ";
        }
        self.what += what;
        self.shorten();
    }

    /// A note can be long.
    pub fn shorten(&mut self) {
        if self.what.chars().count() > MAX_WORDS {
            self.what = self.what.chars().take(MAX_WORDS).collect::<String>() + "…";
        }
    }
}

/// What was changed, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Log(pub Vec<Made>);

impl Log {
    pub fn put(&mut self, made: Made) {
        self.0.push(made);
        if self.0.len() > MAX_LOG {
            self.0.remove(0);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum Seg {
    Index(usize),
    Key(String),
}

/// One place in the show. A number last means what is in an array from there on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    at: Vec<Seg>,
    /// Nothing if it was not there.
    was: Vec<Value>,
    is: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub made: Made,
    /// The prints of the show before and after.
    before: String,
    after: String,
    /// The cue lists that were worked with.
    list_before: u64,
    list_after: u64,
    changes: Vec<Change>,
}

/// The show without what Undo does not change.
fn plain(show: &Show) -> Value {
    let mut value = serde_json::from_str(&show.dumps()).unwrap_or(Value::Null);
    if let Value::Object(parts) = &mut value {
        // Nor the numbers of effects that were given.
        for part in ["tempo", "pages", "plugins", "engine_numbers"] {
            parts.remove(part);
        }
        // Nor the tempos of the other speed masters.
        if let Some(Value::Object(speeds)) = parts.get_mut("speeds") {
            for speed in speeds.values_mut().filter_map(Value::as_object_mut) {
                speed.remove("tempo");
            }
            speeds.retain(|_, s| s.as_object().is_none_or(|s| !s.is_empty()));
            if speeds.is_empty() {
                parts.remove("speeds");
            }
        }
        // Nor the numbers of variables that were given.
        if let Some(Value::Object(variables)) = parts.get_mut("variables") {
            variables.remove("made");
            let names = variables.get("names").and_then(Value::as_object);
            if names.is_none_or(Map::is_empty) {
                parts.remove("variables");
            }
        }
    }
    value
}

/// FNV-1a, which is the same in every version of Lumora.
fn print(value: &Value) -> String {
    let start = 0xcbf2_9ce4_8422_2325_u64;
    let text = value.to_string();
    let hash = text.bytes().fold(start, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

pub fn print_of(show: &Show) -> String {
    print(&plain(show))
}

fn differ(a: &Value, b: &Value, at: &mut Vec<Seg>, out: &mut Vec<Change>) {
    if a == b {
        return;
    }
    let mut put = |seg: Option<Seg>, was: &[Value], is: &[Value]| {
        out.push(Change {
            at: at.iter().cloned().chain(seg).collect(),
            was: was.to_vec(),
            is: is.to_vec(),
        });
    };
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (key, was) in a.iter().filter(|(key, _)| !b.contains_key(*key)) {
                put(Some(Seg::Key(key.clone())), std::slice::from_ref(was), &[]);
            }
            for (key, is) in b.iter().filter(|(key, _)| !a.contains_key(*key)) {
                put(Some(Seg::Key(key.clone())), &[], std::slice::from_ref(is));
            }
            for (key, was) in a {
                if let Some(is) = b.get(key) {
                    at.push(Seg::Key(key.clone()));
                    differ(was, is, at, out);
                    at.pop();
                }
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (i, (was, is)) in a.iter().zip(b).enumerate() {
                at.push(Seg::Index(i));
                differ(was, is, at, out);
                at.pop();
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            let start = a.iter().zip(b).take_while(|(a, b)| a == b).count();
            let (a, b) = (&a[start..], &b[start..]);
            let end = a.iter().rev().zip(b.iter().rev());
            let end = end.take_while(|(a, b)| a == b).count();
            let (was, is) = (&a[..a.len() - end], &b[..b.len() - end]);
            put(Some(Seg::Index(start)), was, is);
        }
        _ => put(None, std::slice::from_ref(a), std::slice::from_ref(b)),
    }
}

/// `None` if it does not fit.
fn change(value: &mut Value, at: &[Seg], was: &[Value], is: &[Value]) -> Option<()> {
    let (last, way) = at.split_last()?;
    let mut place = value;
    for seg in way {
        place = match seg {
            Seg::Key(key) => place.get_mut(key)?,
            Seg::Index(i) => place.get_mut(*i)?,
        };
    }
    match last {
        Seg::Key(key) => {
            let parts: &mut Map<String, Value> = place.as_object_mut()?;
            if parts.get(key) != was.first() || is.len() > 1 {
                return None;
            }
            match is.first() {
                Some(is) => parts.insert(key.clone(), is.clone()),
                None => parts.remove(key),
            };
        }
        Seg::Index(i) => {
            let all = place.as_array_mut()?;
            let until = i.checked_add(was.len())?;
            if all.get(*i..until)? != was {
                return None;
            }
            all.splice(*i..until, is.iter().cloned());
        }
    }
    Some(())
}

impl Step {
    fn between(made: Made, a: (&Value, u64), b: (&Value, u64)) -> Step {
        let mut changes = Vec::new();
        differ(a.0, b.0, &mut Vec::new(), &mut changes);
        Step {
            made,
            before: print(a.0),
            after: print(b.0),
            list_before: a.1,
            list_after: b.1,
            changes,
        }
    }

    /// The show before this step, or after it, and the list that was worked with.
    pub fn go(&self, show: &Show, back: bool) -> Result<(Show, u64), String> {
        let lost = "the history does not fit the show";
        let mut value = plain(show);
        for c in &self.changes {
            let (was, is) = if back {
                (&c.is, &c.was)
            } else {
                (&c.was, &c.is)
            };
            change(&mut value, &c.at, was, is).ok_or(lost)?;
        }
        let (wanted, list) = match back {
            true => (&self.before, self.list_before),
            false => (&self.after, self.list_after),
        };
        if print(&value) != *wanted {
            return Err(lost.into());
        }
        // The numbers of those that are there, so that it can be loaded.
        if let Some(variables) = value.get_mut("variables") {
            let names = variables.get("names").and_then(Value::as_object);
            let numbers = names.into_iter().flat_map(Map::keys);
            let made = numbers.filter_map(|n| n.parse::<u16>().ok()).max();
            variables["made"] = json!(made.unwrap_or(0));
        }
        let mut new = Show::loads(&value.to_string())?;
        new.variables.keep_made(&show.variables);
        new.keep_engine_numbers(show);
        new.tempo = show.tempo;
        new.keep_speed_tempos(show);
        let list = if new.lists.contains_key(&list) {
            list
        } else {
            1
        };
        Ok((new, list))
    }
}

/// The file.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    /// How many of the steps were done, and not taken back.
    at: usize,
    steps: Vec<Arc<Step>>,
    pub log: Log,
}

impl History {
    pub fn load(text: &str) -> Result<History, String> {
        let mut history: History = serde_json::from_str(text).map_err(|e| e.to_string())?;
        // Steps of an older file are known by their place in it.
        for (place, step) in (1..).zip(&mut history.steps) {
            if step.made.id == 0 {
                Arc::make_mut(step).made.id = place;
            }
        }
        let steps = &history.steps;
        if history.at > steps.len() || steps.windows(2).any(|s| s[0].after != s[1].before) {
            return Err("the steps do not follow each other".into());
        }
        Ok(history)
    }

    /// The steps before and after the place where the show was like this, the
    /// nearest last. `None` if it never was.
    #[allow(clippy::type_complexity)]
    pub fn around(&self, print: &str) -> Option<(Vec<Arc<Step>>, Vec<Arc<Step>>)> {
        let is = |i: usize| match i.checked_sub(1) {
            Some(before) => self.steps[before].after == print,
            None => self.steps.first().is_some_and(|s| s.before == print),
        };
        let places = (0..=self.steps.len()).filter(|i| is(*i));
        let place = places.min_by_key(|i| i.abs_diff(self.at))?;
        let (older, newer) = self.steps.split_at(place);
        Some((older.to_vec(), newer.iter().rev().cloned().collect()))
    }

    /// The highest id of a step.
    pub(crate) fn last_id(&self) -> u64 {
        let ids = self.steps.iter().map(|s| s.made.id);
        ids.max().unwrap_or(0)
    }

    pub fn from_parts(older: &[Arc<Step>], newer: &[Arc<Step>]) -> History {
        History {
            at: older.len(),
            steps: older.iter().chain(newer.iter().rev()).cloned().collect(),
            log: Log::default(),
        }
    }
}

/// Why a step was not taken back. Nothing was changed then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The later step that is in the way, if it is one.
    pub by: Option<Box<Made>>,
    pub why: String,
}

impl Refused {
    pub(crate) fn new(why: impl Into<String>) -> Refused {
        Refused {
            by: None,
            why: why.into(),
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.by {
            None => f.write_str(&self.why),
            Some(made) => {
                let who = match made.who.as_str() {
                    "" => "somebody",
                    who => who,
                };
                write!(f, "{who} did \"{}\" later, {}", made.what, self.why)
            }
        }
    }
}

/// Where the show from before a step comes from.
pub(crate) enum Source<'a> {
    /// A step of this run, with the show from before it.
    State(&'a Show, &'a Made),
    /// One of an earlier run.
    Kept(&'a Step),
}

/// A part of the show: the way to it in what [`split`] gives.
type Part = Vec<String>;

/// A part with what it was before a step and after it.
type Edit = (Part, Option<Value>, Option<Value>);

/// A step after the one that is to be taken back.
struct Later<'a> {
    made: &'a Made,
    /// The parts that it changed, as they were before it.
    parts: BTreeMap<Part, Option<Value>>,
}

/// The kinds of things that have a name and a number next to what they hold.
const KINDS: [&str; 9] = [
    "groups",
    "presets",
    "effects",
    "macros",
    "snapshots",
    "masters",
    "targets",
    "calendar",
    "timelines",
];

/// How far down the parts of a section are.
fn depth(section: &str) -> usize {
    match section {
        "cue" | "about" | "cuemark" | "gone" => 3,
        "places" | "features" | "families" | "curves" | "keys" | "controls" | "speeds"
        | "preset_types" | "preset_shared" | "patch" | "deleted" | "midi" | "list" | "timecode"
        | "lists_gone" | "variable" | "calculation" => 2,
        kind if KINDS.contains(&kind) => 2,
        // Also what is not known here: all of it is one part.
        _ => 1,
    }
}

fn object(value: Option<Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn array(value: Option<Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(all)) => all,
        _ => Vec::new(),
    }
}

/// A map from the rows of an array, each by its key.
fn by_key(rows: Vec<Value>, key: impl Fn(&Value) -> Option<String>) -> Value {
    let rows = rows.into_iter().filter_map(|row| Some((key(&row)?, row)));
    Value::Object(rows.collect())
}

/// The show of [`plain`] with each part at a place of its own, and what is left
/// out of a file when it is as at the start put in. `rig` is the patch of a show
/// without its own.
fn split(plain: Value, rig: &Value) -> Value {
    let id = |row: &Value| row.get("id")?.as_str().map(str::to_string);
    let text = |v: &Value| v.as_str().map(str::to_string);
    let set_of = |all: Vec<Value>, key: &dyn Fn(&Value) -> Option<String>| {
        let all = all.iter().filter_map(key).map(|k| (k, json!(true)));
        Value::Object(all.collect())
    };
    let mut all = object(Some(plain));
    let mut out = Map::new();
    let mut lists = object(all.remove("lists"));
    lists.entry(MAIN.to_string()).or_insert_with(|| json!({}));
    let mut main = Some(array(all.remove("cues")));
    let (mut cues, mut marks, mut gone) = (Map::new(), Map::new(), Map::new());
    for (number, list) in &mut lists {
        let Some(list) = list.as_object_mut() else {
            continue;
        };
        let own = match *number == MAIN.to_string() {
            true => main.take().unwrap_or_default(),
            false => array(list.remove("cues")),
        };
        cues.insert(number.clone(), by_key(own, id));
        let marked = object(list.remove("marks"));
        marks.insert(number.clone(), Value::Object(marked));
        let ids = array(list.remove("gone"));
        gone.insert(number.clone(), set_of(ids, &text));
    }
    out.insert("list".into(), Value::Object(lists));
    out.insert("cue".into(), Value::Object(cues));
    out.insert("cuemark".into(), Value::Object(marks));
    out.insert("gone".into(), Value::Object(gone));

    let mut objects = object(all.remove("objects"));
    let ids = array(objects.remove("lists_gone"));
    out.insert("lists_gone".into(), set_of(ids, &|id| Some(id.to_string())));
    let (mut about, mut made) = (Map::new(), Map::new());
    for kind in KINDS {
        let holds = object(all.remove(kind));
        let mut register = object(objects.remove(kind));
        let given = register.remove("made").unwrap_or_else(|| json!(0));
        let own = match register.remove("about") {
            Some(own) => object(Some(own)),
            // As [`crate::objects::Objects::load`] takes it.
            None => (1_u64..)
                .zip(holds.keys())
                .map(|(n, id)| (id.clone(), json!({ "number": n, "name": id })))
                .collect(),
        };
        about.insert(kind.into(), Value::Object(own));
        made.insert(kind.into(), given);
        out.insert(kind.into(), Value::Object(holds));
    }
    out.insert("about".into(), Value::Object(about));
    out.insert("made".into(), Value::Object(made));

    let patch = all.remove("patch").unwrap_or_else(|| rig.clone());
    let unit = |row: &Value| Some(row.get("unit")?.to_string());
    out.insert("patch".into(), by_key(array(Some(patch)), unit));
    let number = |row: &Value| Some(row.get("number")?.to_string());
    out.insert(
        "deleted".into(),
        by_key(array(all.remove("deleted")), number),
    );
    out.insert("midi".into(), set_of(array(all.remove("midi")), &text));
    let mut variables = object(all.remove("variables"));
    let names = object(variables.remove("names"));
    let calculated = object(variables.remove("calculated"));
    out.insert("variable".into(), Value::Object(names));
    out.insert("calculation".into(), Value::Object(calculated));
    all.entry("keys")
        .or_insert_with(|| json!(crate::keys::Keys::default()));
    out.extend(all);
    Value::Object(out)
}

/// The values of a map, in the order of the number that `key` names.
fn rows(map: Option<Value>, key: &str) -> Vec<Value> {
    let mut all: Vec<Value> = object(map).into_iter().map(|(_, row)| row).collect();
    all.sort_by_key(|row| row[key].as_u64());
    all
}

/// A show file from what [`split`] gives. `own_patch` says to write the patch
/// also if it is that of the rig.
fn join(split: &Value, rig: &Value, own_patch: bool) -> Value {
    let mut all = object(Some(split.clone()));
    let mut out = Map::new();
    let mut cues = object(all.remove("cue"));
    let mut marks = object(all.remove("cuemark"));
    let mut gone = object(all.remove("gone"));
    let mut lists = object(all.remove("list"));
    let main = MAIN.to_string();
    for (id, list) in &mut lists {
        let Some(list) = list.as_object_mut() else {
            continue;
        };
        let own = object(cues.remove(id)).into_iter().map(|(_, cue)| cue);
        let own = Value::Array(own.collect());
        match *id == main {
            true => out.insert("cues".into(), own),
            false => list.insert("cues".into(), own),
        };
        let marked = object(marks.remove(id));
        if !marked.is_empty() {
            list.insert("marks".into(), Value::Object(marked));
        }
        let ids: Vec<String> = object(gone.remove(id)).keys().cloned().collect();
        if !ids.is_empty() {
            list.insert("gone".into(), json!(ids));
        }
    }
    let empty = |list: &Value| list.as_object().is_some_and(Map::is_empty);
    if lists.get(&main).is_some_and(empty) {
        lists.remove(&main);
    }
    out.insert("lists".into(), Value::Object(lists));
    let mut objects = Map::new();
    let ids = object(all.remove("lists_gone"));
    let ids: Vec<u64> = ids.keys().filter_map(|id| id.parse().ok()).collect();
    objects.insert("lists_gone".into(), json!(ids));
    let mut about = object(all.remove("about"));
    let mut made = object(all.remove("made"));
    for kind in KINDS {
        let own = json!({ "made": made.remove(kind), "about": object(about.remove(kind)) });
        objects.insert(kind.into(), own);
        out.insert(kind.into(), Value::Object(object(all.remove(kind))));
    }
    out.insert("objects".into(), Value::Object(objects));
    let patch = Value::Array(rows(all.remove("patch"), "unit"));
    if own_patch || patch != *rig {
        out.insert("patch".into(), patch);
    }
    let deleted = rows(all.remove("deleted"), "number");
    if !deleted.is_empty() {
        out.insert("deleted".into(), Value::Array(deleted));
    }
    let midi: Vec<String> = object(all.remove("midi")).keys().cloned().collect();
    if !midi.is_empty() {
        out.insert("midi".into(), json!(midi));
    }
    let names = object(all.remove("variable"));
    let calculated = object(all.remove("calculation"));
    if !names.is_empty() || !calculated.is_empty() {
        let numbers = names.keys().filter_map(|n| n.parse::<u16>().ok());
        let highest = numbers.max().unwrap_or(0);
        let variables = json!({ "made": highest, "names": names, "calculated": calculated });
        out.insert("variables".into(), variables);
    }
    out.extend(all);
    Value::Object(out)
}

fn get<'a>(split: &'a Value, part: &[String]) -> Option<&'a Value> {
    part.iter().try_fold(split, |value, key| value.get(key))
}

/// [`get`] for a way that is written here.
fn find<'a>(split: &'a Value, way: &[&str]) -> Option<&'a Value> {
    way.iter().try_fold(split, |value, key| value.get(*key))
}

fn set(split: &mut Value, part: &[String], to: Option<Value>) {
    let Some((last, way)) = part.split_last() else {
        return;
    };
    let mut place = split;
    for key in way {
        let Some(map) = place.as_object_mut() else {
            return;
        };
        place = map.entry(key.clone()).or_insert_with(|| json!({}));
    }
    if let Some(map) = place.as_object_mut() {
        match to {
            Some(to) => map.insert(last.clone(), to),
            None => map.remove(last),
        };
    }
}

fn walk(a: Option<&Value>, b: Option<&Value>, left: usize, at: &mut Part, out: &mut Vec<Part>) {
    if a == b {
        return;
    }
    if left == 0 {
        out.push(at.clone());
        return;
    }
    let none = Map::new();
    let a = a.and_then(Value::as_object).unwrap_or(&none);
    let b = b.and_then(Value::as_object).unwrap_or(&none);
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for key in keys {
        at.push(key.clone());
        walk(a.get(key), b.get(key), left - 1, at, out);
        at.pop();
    }
}

/// The parts that differ.
fn changed(a: &Value, b: &Value) -> Vec<Part> {
    let none = Map::new();
    let a = a.as_object().unwrap_or(&none);
    let b = b.as_object().unwrap_or(&none);
    let sections: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let mut out = Vec::new();
    // The counts of ids that were given are not taken back.
    for section in sections.into_iter().filter(|s| *s != "made") {
        let mut at = vec![section.clone()];
        let left = depth(section) - 1;
        walk(a.get(section), b.get(section), left, &mut at, &mut out);
    }
    out
}

/// How something else can say that it needs a thing.
enum Token {
    /// Its id. For a unit also that of its cells.
    Id(String),
    List(u64),
    Cue(u64, String),
    /// The number of a variable.
    Variable(u64),
    /// The engine number of an effect.
    Effect(u64),
    /// A tag of a group or cue list, which a master can be over.
    Tag(String),
}

impl Token {
    /// What goes with a part that held `was`.
    fn of(part: &[String], was: &Value) -> Option<Token> {
        let number = |text: &String| text.parse::<u64>().ok();
        match part {
            [section, _] if section == "patch" => {
                Some(Token::Id(was["fixture"].as_str()?.to_string()))
            }
            [section, id]
                if KINDS.contains(&section.as_str())
                    || ["curves", "features", "families"].contains(&section.as_str()) =>
            {
                Some(Token::Id(id.clone()))
            }
            [section, id] if section == "list" => Some(Token::List(number(id)?)),
            [section, id] if section == "variable" => Some(Token::Variable(number(id)?)),
            [section, list, id] if section == "cue" => Some(Token::Cue(number(list)?, id.clone())),
            _ => None,
        }
    }

    fn id(&self, text: &str) -> bool {
        let Token::Id(id) = self else {
            return false;
        };
        let rest = text.strip_prefix(id.as_str());
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
    }

    /// Whether something in this value needs it.
    fn in_value(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.id(text),
            Value::Array(all) => all.iter().any(|v| self.in_value(v)),
            Value::Object(map) => {
                if self.tagged(map) {
                    return true;
                }
                // A value of a cue.
                let attribute = map.get("attribute").and_then(Value::as_str);
                if let (Some(attribute), Some(value)) = (attribute, map.get("value")) {
                    if self.in_level(attribute, value) {
                        return true;
                    }
                }
                map.iter().any(|(key, v)| {
                    self.named(map, key, v)
                        || self.id(key)
                        || self.in_level(key, v)
                        || self.in_value(v)
                })
            }
            _ => false,
        }
    }

    /// Whether `map` is a scope over this tag, or a command that makes one.
    fn tagged(&self, map: &Map<String, Value>) -> bool {
        let Token::Tag(tag) = self else {
            return false;
        };
        let word = |key: &str| map.get(key).and_then(Value::as_str);
        if word("tag").is_some_and(|t| same_tag(t, tag)) {
            return true;
        }
        // `scope 1 add tag NAME` or `exempt`, kept as it is written.
        word("text").is_some_and(|text| {
            let text = text.to_lowercase();
            let words: Vec<&str> = text.split_whitespace().collect();
            let named = format!(" tag {}", tag.to_lowercase());
            words.iter().any(|w| *w == "scope" || *w == "exempt")
                && format!(" {} ", words.join(" ")).contains(&(named + " "))
        })
    }

    /// Whether `key` of `map`, which holds `v`, names a list, cue or variable.
    fn named(&self, map: &Map<String, Value>, key: &str, v: &Value) -> bool {
        let first = || v.get(0).and_then(Value::as_u64);
        match self {
            Token::List(id) => {
                key == "list" && v.as_u64() == Some(*id) || key == "cue" && first() == Some(*id)
            }
            // In a command `[list, id]`, and in a snapshot next to the list.
            Token::Cue(list, id) if key == "cue" => {
                let piece = first() == Some(*list) && v.get(1).and_then(Value::as_str) == Some(id);
                let playing = map.get("list").and_then(Value::as_u64) == Some(*list);
                piece || playing && v.as_str() == Some(id)
            }
            Token::Variable(n) => key == "variable" && v.as_u64() == Some(*n),
            _ => false,
        }
    }

    /// Whether an attribute with this value needs it.
    fn in_level(&self, attribute: &str, level: &Value) -> bool {
        let number = match self {
            Token::Variable(n)
                if attribute.ends_with(".sizeby") || attribute.ends_with(".speedby") =>
            {
                *n
            }
            Token::Effect(n) if attribute.ends_with(".effect") => *n,
            _ => return false,
        };
        let is = |v: &Value| v.as_u64() == Some(number);
        is(level) || level.as_object().is_some_and(|m| m.values().any(is))
    }
}

/// What goes when `part` no longer holds `was`, but `now`.
fn goes(part: &[String], was: &Value, now: Option<&Value>) -> Vec<Token> {
    let mut out = Vec::new();
    // Masters are over tags of groups and cue lists.
    let tagged = match part {
        [section, kind, _] => section == "about" && kind == "groups",
        [section, _] => section == "list",
        _ => false,
    };
    if tagged {
        let tags = |v: Option<&Value>| array(v.and_then(|v| v.get("tags")).cloned());
        let kept = tags(now);
        for tag in tags(Some(was)).iter().filter_map(Value::as_str) {
            let is = |k: &Value| k.as_str().is_some_and(|k| same_tag(k, tag));
            if !kept.iter().any(is) {
                out.push(Token::Tag(tag.to_string()));
            }
        }
    }
    // A unit that gets another type loses what only the old one had.
    let retyped = || part[0] == "patch" && now.is_some_and(|now| now["type"] != was["type"]);
    if now.is_some() && !retyped() {
        return out;
    }
    let effect = (part[0] == "effects").then(|| was["engine_number"].as_u64());
    out.extend(effect.flatten().map(Token::Effect));
    out.extend(Token::of(part, was));
    out
}

/// Whether some group or cue list has the tag, so that a master over it still
/// has something.
fn carried(split: &Value, tag: &str) -> bool {
    let has = |thing: &Value| {
        let tags = thing.get("tags").and_then(Value::as_array);
        let mut tags = tags.into_iter().flatten().filter_map(Value::as_str);
        tags.any(|t| same_tag(t, tag))
    };
    [&["about", "groups"][..], &["list"]].iter().any(|way| {
        let all = find(split, way).and_then(Value::as_object);
        all.is_some_and(|all| all.values().any(has))
    })
}

/// What to call a part.
fn called(part: &[String], split: [&Value; 2]) -> String {
    let look = |way: &[&str]| split.iter().find_map(|s| find(s, way));
    let list = |id: &str| {
        let number = look(&["list", id, "number"]).and_then(Value::as_u64);
        number.map_or_else(|| id.to_string(), |n| n.to_string())
    };
    let thing = |kind: &str, id: &str| {
        let name = look(&["about", kind, id, "name"]).and_then(Value::as_str);
        let one = match kind {
            "calendar" => "calendar entry",
            kind => kind.trim_end_matches('s'),
        };
        format!("{one} {}", name.unwrap_or(id))
    };
    let words: Vec<&str> = part.iter().map(String::as_str).collect();
    match words[..] {
        ["cue" | "cuemark" | "gone", of, id] => {
            let number = look(&["cue", of, id, "number"]).and_then(Value::as_str);
            format!("cue {} of list {}", number.unwrap_or(id), list(of))
        }
        ["list" | "lists_gone", id] => format!("list {}", list(id)),
        ["about", kind, id] => thing(kind, id),
        [kind, id] if KINDS.contains(&kind) => thing(kind, id),
        ["preset_types" | "preset_shared", id] => thing("presets", id),
        ["calendar_place"] => "the place of the calendar".into(),
        ["outside", ..] => "the outside calendar".into(),
        ["calendar_off"] => "the switch of the calendar".into(),
        ["timecode", number] => format!("timecode track {number}"),
        ["patch", unit] => format!("the patch of unit {unit}"),
        ["variable" | "calculation", number] => format!("variable {number}"),
        ["deleted", ..] => "what was deleted".into(),
        _ => words.join(" "),
    }
}

/// The two shows with only what differs in them, so that the parts that
/// differ are found without writing all of both.
fn differing(a: &Show, b: &Show) -> (Show, Show) {
    let (mut x, mut y) = (Show::default(), Show::default());
    macro_rules! whole {
        ($($field:ident),+) => {$(
            if a.$field != b.$field {
                x.$field.clone_from(&a.$field);
                y.$field.clone_from(&b.$field);
            }
        )+};
    }
    macro_rules! each {
        ($($field:ident),+) => {$(
            x.$field = a.$field.differing(&b.$field);
            y.$field = b.$field.differing(&a.$field);
        )+};
    }
    whole!(
        lists_gone,
        preset_types,
        preset_shared,
        palettes,
        palette_links,
        group_recipes,
        features,
        families,
        curves
    );
    whole!(exempt, songs, speeds, patch, places, variables, outputs, keys, controls);
    whole!(midi, midi_clock, sound_input, sound_follow);
    whole!(calendar_place, calendar_off, outside, timecode);
    each!(
        groups, presets, effects, masters, macros, snapshots, targets, calendar, timelines, deleted
    );
    for (into, one, other) in [(&mut x, a, b), (&mut y, b, a)] {
        for (&id, list) in &one.lists {
            let old = other.lists.get(&id);
            if old == Some(list) {
                continue;
            }
            let none = CueList::default();
            let cues = list.cues.since(old.map_or(&none, |l| &l.cues)).0;
            let list = List {
                number: list.number,
                marks: list.marks.clone(),
                name: list.name.clone(),
                priority: list.priority,
                priorities: list.priorities.clone(),
                mix: list.mix.clone(),
                cue_only: list.cue_only,
                fade_us: list.fade_us,
                faders: list.faders.clone(),
                release_us: list.release_us,
                cues,
                cue_marks: list.cue_marks.clone(),
                gone: list.gone.clone(),
            };
            into.lists.insert(id, list);
        }
    }
    (x, y)
}

/// The parts that differ between what [`split`] gives of two shows.
fn edits(before: &Value, after: &Value) -> Vec<Edit> {
    let one = |p: Part| {
        let (was, is) = (get(before, &p).cloned(), get(after, &p).cloned());
        (p, was, is)
    };
    changed(before, after).into_iter().map(one).collect()
}

/// The keys of the things with a name that a step of an earlier run is about.
fn things(changes: &[Change]) -> BTreeSet<(&'static str, String)> {
    let mut out = BTreeSet::new();
    for c in changes {
        for value in c.was.iter().chain(&c.is) {
            // As if all of the show but this was not there.
            let mut alone = value.clone();
            for seg in c.at.iter().rev() {
                alone = match seg {
                    Seg::Key(key) => json!({ key: alone }),
                    Seg::Index(_) => alone,
                };
            }
            for kind in KINDS {
                let holds = alone.get(kind);
                let about = find(&alone, &["objects", kind, "about"]);
                let ids = [holds, about].into_iter().flatten();
                let ids = ids.filter_map(Value::as_object).flat_map(Map::keys);
                out.extend(ids.map(|id| (kind, id.clone())));
            }
        }
        // Also one that is changed somewhere inside, or taken away.
        let way: Vec<&str> =
            c.at.iter()
                .map_while(|seg| match seg {
                    Seg::Key(key) => Some(key.as_str()),
                    Seg::Index(_) => None,
                })
                .collect();
        for kind in KINDS {
            match way[..] {
                [first, id, ..] if first == kind => out.insert((kind, id.to_string())),
                ["objects", of, "about", id, ..] if of == kind => {
                    out.insert((kind, id.to_string()))
                }
                _ => false,
            };
        }
    }
    out
}

/// Put `value` at this way of keys, or with `None` only the maps that lead there.
fn put(into: &mut Value, way: &[&str], value: Option<Value>) {
    let Some((last, way)) = way.split_last() else {
        return;
    };
    let mut place = into;
    for key in way {
        let Some(map) = place.as_object_mut() else {
            return;
        };
        place = map.entry(*key).or_insert_with(|| json!({}));
    }
    if let (Some(map), Some(value)) = (place.as_object_mut(), value) {
        map.insert((*last).to_string(), value);
    }
}

/// As much of a show file as a step of an earlier run is about, from the show
/// on one side of it. `after` says which side. `things` are from [`things`].
fn fragment(
    show: &Value,
    changes: &[Change],
    after: bool,
    things: &BTreeSet<(&str, String)>,
) -> Value {
    let mut out = json!({});
    // The rows of the lists in which each has an id of its own.
    let mut rows: BTreeMap<Vec<&str>, (BTreeSet<usize>, Vec<Value>)> = BTreeMap::new();
    for c in changes {
        let own = if after { &c.is } else { &c.was };
        let way: Vec<&str> =
            c.at.iter()
                .map_while(|seg| match seg {
                    Seg::Key(key) => Some(key.as_str()),
                    Seg::Index(_) => None,
                })
                .collect();
        let listed = match way[..] {
            ["cues" | "patch" | "deleted", ..] => Some(1),
            ["lists", _, "cues", ..] => Some(3),
            _ => None,
        };
        if let Some(n) = listed.filter(|n| c.at.len() > *n) {
            let list = way[..n].to_vec();
            let (seen, all) = rows.entry(list).or_default();
            match c.at[n] {
                // Rows that came or went.
                _ if c.at.len() == n + 1 => all.extend(own.iter().cloned()),
                Seg::Index(i) if seen.insert(i) => {
                    let list = find(show, &way[..n]);
                    all.extend(list.and_then(|list| list.get(i)).cloned());
                }
                _ => {}
            }
            continue;
        }
        // How far down what is taken whole is.
        let deep = match way[..] {
            ["objects", "lists_gone", ..] => 2,
            ["objects", _, "about", ..] => 4,
            ["objects", ..] | ["variables", ..] | ["lists", ..] => 3,
            ["places" | "features" | "families" | "curves" | "keys" | "controls" | "speeds"
            | "preset_types" | "preset_shared", ..] => 2,
            [kind, ..] if KINDS.contains(&kind) => 2,
            _ => 1,
        };
        if c.at.len() < deep {
            put(&mut out, &way, own.first().cloned());
        } else if let ["lists", id, ..] = way[..] {
            // All but the cues.
            let list = find(show, &["lists", id]).and_then(Value::as_object);
            for (key, value) in list.into_iter().flatten().filter(|(k, _)| *k != "cues") {
                put(&mut out, &["lists", id, key], Some(value.clone()));
            }
            put(&mut out, &["lists", id, ""], None);
        } else {
            let root = &way[..deep.min(way.len())];
            put(&mut out, root, find(show, root).cloned());
        }
    }
    for (way, (_, all)) in rows {
        put(&mut out, &way, Some(Value::Array(all)));
    }
    // Their names and numbers, which the file can leave out.
    for (kind, id) in things {
        let said = find(show, &["objects", kind, "about"]);
        let about = match said {
            Some(said) => said.get(id).cloned(),
            None => {
                let holds = show.get(kind).and_then(Value::as_object);
                let place = holds.and_then(|h| h.keys().position(|k| k == id));
                place.map(|n| json!({ "number": n + 1, "name": id }))
            }
        };
        put(&mut out, &["objects", kind, "about", id], about);
    }
    out
}

/// The steps that leave things as they were: each that took others back, and
/// those, if all of them are here. `steps` are the latest first.
fn cancelled<'a>(steps: impl Iterator<Item = &'a Made> + Clone) -> BTreeSet<u64> {
    let ids: BTreeSet<u64> = steps.clone().map(|m| m.id).collect();
    let mut cancelled = BTreeSet::new();
    for made in steps {
        let all = made.takes.is_some() && made.taken().all(|t| ids.contains(&t));
        if all && !cancelled.contains(&made.id) {
            cancelled.insert(made.id);
            cancelled.extend(made.taken());
        }
    }
    cancelled
}

/// What [`walk_back`] found.
struct Found<'a> {
    /// What the step that is to be taken back changed.
    parts: Vec<Edit>,
    /// Those after it, the latest first.
    later: Vec<Later<'a>>,
    /// What the parts that those changed were just after it.
    then: BTreeMap<Part, Option<Value>>,
    /// Whether the show had its own patch before it.
    own_patch: bool,
}

/// Look at the steps that lead to the show now, back to the oldest of those
/// with these ids. `steps` are those that were done, the latest first.
///
/// What those changed is taken together. Another step between them may have
/// changed a part before all of them did, but not between two that did.
fn walk_back<'a>(
    now: &'a Show,
    rig: &Value,
    ids: &BTreeSet<u64>,
    steps: impl Iterator<Item = Source<'a>>,
) -> Result<Found<'a>, Refused> {
    let lost = || Refused::new("the history does not fit the show");
    let made_of = |source: &Source<'a>| match *source {
        Source::State(_, made) => made,
        Source::Kept(step) => &step.made,
    };
    let steps: Vec<Source> = steps.collect();
    let found = steps.iter().filter(|s| ids.contains(&made_of(s).id));
    if found.count() != ids.len() {
        return Err(Refused::new("there is no such step"));
    }
    let oldest = steps.iter().rposition(|s| ids.contains(&made_of(s).id));
    let steps = steps.into_iter().take(oldest.map_or(0, |i| i + 1));
    let steps: Vec<Source> = steps.collect();
    let others = steps.iter().map(made_of).filter(|m| !ids.contains(&m.id));
    let cancelled = cancelled(others);

    // The show after the step that is looked at, as long as they are of this
    // run, and then as a file.
    let mut newer = now;
    let mut file: Option<Value> = None;
    let mut later = Vec::new();
    let mut then = BTreeMap::new();
    let mut mine: BTreeMap<Part, (Option<Value>, Option<Value>)> = BTreeMap::new();
    // What others changed before one of these that was seen already.
    let mut between: BTreeMap<Part, &Made> = BTreeMap::new();
    let mut own_patch = false;
    for source in steps {
        let made = made_of(&source);
        let found = ids.contains(&made.id);
        let (parts, had_patch) = match source {
            Source::State(show, _) => {
                let (a, b) = differing(show, newer);
                newer = show;
                let parts = edits(&split(plain(&a), rig), &split(plain(&b), rig));
                (parts, show.patch.is_some())
            }
            Source::Kept(step) => {
                let value = file.get_or_insert_with(|| plain(newer));
                let things = things(&step.changes);
                let after = fragment(value, &step.changes, true, &things);
                for c in &step.changes {
                    change(value, &c.at, &c.is, &c.was).ok_or_else(lost)?;
                }
                if found && print(value) != step.before {
                    return Err(lost());
                }
                let before = fragment(value, &step.changes, false, &things);
                let parts = edits(&split(before, rig), &split(after, rig));
                (parts, value.get("patch").is_some())
            }
        };
        if found {
            own_patch = had_patch;
            for (part, was, is) in parts {
                if let Some(other) = between.get(&part) {
                    let split = split(plain(now), rig);
                    let name = called(&part, [&split, &Value::Null]);
                    return Err(Refused {
                        by: Some(Box::new((*other).clone())),
                        why: format!("which changed {name} too"),
                    });
                }
                mine.entry(part).or_insert((None, is)).0 = was;
            }
            continue;
        }
        let mut kept = BTreeMap::new();
        for (part, was, _) in parts {
            then.insert(part.clone(), was.clone());
            if !mine.contains_key(&part) {
                kept.insert(part, was);
            } else if !cancelled.contains(&made.id) {
                between.entry(part).or_insert(made);
            }
        }
        later.push(Later { made, parts: kept });
    }
    let parts = mine.into_iter().map(|(part, (was, is))| (part, was, is));
    Ok(Found {
        parts: parts.collect(),
        later,
        then,
        own_patch,
    })
}

/// The most later steps that are tried one by one to find which makes the show
/// not load. Before those of earlier ones the rest is halved.
const TRIED: usize = 24;

/// One step that is to be taken back, in the show that there is.
struct Back<'a> {
    found: Found<'a>,
    /// What [`split`] gives of the show now.
    now: Value,
    /// Of what has changed or gone since, as it was just after the step.
    then: Value,
}

impl Back<'_> {
    fn is_mine(&self, part: &[String]) -> bool {
        self.found.parts.iter().any(|(p, ..)| p == part)
    }

    fn name(&self, part: &[String]) -> String {
        called(part, [&self.now, &self.then])
    }

    /// That no later step changed what this one did. Cheap, so it comes first.
    fn not_changed_since(&self) -> Result<(), Refused> {
        let later = &self.found.later;
        let cancelled = cancelled(later.iter().map(|l| l.made));
        for step in later.iter().filter(|l| !cancelled.contains(&l.made.id)) {
            if let Some(part) = step.parts.keys().find(|p| self.is_mine(p)) {
                return Err(Refused {
                    by: Some(Box::new(step.made.clone())),
                    why: format!("which changed {} too", self.name(part)),
                });
            }
        }
        for (part, _, is) in &self.found.parts {
            if get(&self.now, part) != is.as_ref() {
                let name = self.name(part);
                return Err(Refused::new(format!("{name} has changed since")));
            }
        }
        Ok(())
    }

    /// The show `at` without the step.
    fn reverted(&self, at: &Value) -> Value {
        let mut new = at.clone();
        for (part, was, _) in &self.found.parts {
            set(&mut new, part, was.clone());
        }
        new
    }

    /// Whether the step can be taken out of the show `at`, as far as that can be
    /// seen without loading it. `later` are the steps that led there.
    fn fits(&self, at: &Value, later: &[Later]) -> Result<Value, String> {
        let new = self.reverted(at);
        self.holds_together(&new)?;
        self.nothing_needed(&new, later)?;
        Ok(new)
    }

    /// The show `at` without the step, if nothing is in the way.
    fn without(
        &self,
        at: &Value,
        later: &[Later],
        rig: &Value,
        own_patch: bool,
        load: &impl Fn(&str) -> Result<Show, String>,
    ) -> Result<Show, String> {
        let new = self.fits(at, later)?;
        let show = load(&join(&new, rig, own_patch).to_string())?;
        // Loading puts some things right, which would change what others did.
        let loaded = split(plain(&show), rig);
        match changed(&new, &loaded).first() {
            None => Ok(show),
            Some(part) => Err(format!("{} would not stay as it is", self.name(part))),
        }
    }

    /// Refused for `why`, naming the later step without which it could be done.
    /// The later steps are taken out one by one, the latest first. `check` says
    /// whether it can be done in the show that there then is.
    fn blame(
        &self,
        why: String,
        most: usize,
        check: impl Fn(&Value, &[Later]) -> Result<(), String>,
    ) -> Refused {
        let later = &self.found.later;
        // The show with the latest `n` steps taken out.
        let out = |at: &mut Value, from: usize, n: usize| {
            for step in &later[from..n] {
                for (part, was) in &step.parts {
                    set(at, part, was.clone());
                }
            }
        };
        let found = |n: usize, why: &str| Refused {
            by: Some(Box::new(later[n - 1].made.clone())),
            why: format!("which is in the way: {why}"),
        };
        let mut at = self.now.clone();
        let mut last = why.clone();
        let tried = later.len().min(most);
        for n in 1..=tried {
            out(&mut at, n - 1, n);
            match check(&at, &later[n..]) {
                Ok(()) => return found(n, &last),
                Err(e) => last = e,
            }
        }
        // It cannot be done with `low` taken out, and can with `high`.
        let (mut low, mut high) = (tried, later.len());
        let mut all = at.clone();
        out(&mut all, low, high);
        if low < high && check(&all, &[]).is_ok() {
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                let mut some = at.clone();
                out(&mut some, tried, middle);
                match check(&some, &later[middle..]) {
                    Ok(()) => high = middle,
                    Err(e) => (low, last) = (middle, e),
                }
            }
            return found(high, &last);
        }
        match later.is_empty() {
            true => Refused::new(why),
            false => Refused::new(format!(
                "{why}. Which later step is in the way cannot be told"
            )),
        }
    }

    /// That nothing made later needs what would go, and nothing that would come
    /// back needs what has gone later.
    fn nothing_needed(&self, new: &Value, later: &[Later]) -> Result<(), String> {
        let touched: BTreeSet<&Part> = later
            .iter()
            .flat_map(|l| l.parts.keys())
            .filter(|p| !self.is_mine(p))
            .collect();
        let needs = |user: &[String], used: &[String]| {
            format!("{} needs {}", self.name(user), self.name(used))
        };
        // A tag is only gone when nothing has it.
        let gone = |part: &[String], was: &Value, now: Option<&Value>| {
            let mut all = goes(part, was, now);
            all.retain(|t| !matches!(t, Token::Tag(tag) if carried(new, tag)));
            all
        };
        for (part, was, is) in &self.found.parts {
            let Some(is) = is else { continue };
            for token in gone(part, is, was.as_ref()) {
                for other in &touched {
                    let Some(value) = get(new, other) else {
                        continue;
                    };
                    if other.last().is_some_and(|k| token.id(k)) || token.in_value(value) {
                        return Err(needs(other, part));
                    }
                }
            }
        }
        for other in &touched {
            let Some(Some(was)) = self.found.then.get(*other) else {
                continue;
            };
            for token in gone(other, was, get(new, other)) {
                for (part, back, _) in &self.found.parts {
                    if back.as_ref().is_some_and(|v| token.in_value(v)) {
                        return Err(needs(part, other));
                    }
                }
            }
        }
        Ok(())
    }

    /// What loading a show does not look at, or would only make up.
    fn holds_together(&self, new: &Value) -> Result<(), String> {
        let has = |way: &[&str]| find(new, way).is_some();
        let filled = |section: &str, list: &str| {
            let all = find(new, &[section, list]).and_then(Value::as_object);
            all.is_some_and(|all| !all.is_empty())
        };
        for (part, ..) in &self.found.parts {
            let words: Vec<&str> = part.iter().map(String::as_str).collect();
            let wrong = match words[..] {
                ["about", kind, id] => has(&[kind, id]) != has(&words),
                [kind, id] if KINDS.contains(&kind) => has(&["about", kind, id]) != has(&words),
                ["list", id] => {
                    !has(&words) && ["cue", "cuemark", "gone"].iter().any(|s| filled(s, id))
                }
                ["cue", list, id] => match has(&words) {
                    true => !has(&["list", list]),
                    false => has(&["cuemark", list, id]),
                },
                ["cuemark", list, id] => has(&words) && !has(&["cue", list, id]),
                _ => false,
            };
            if wrong {
                let name = self.name(part);
                return Err(format!("{name} would be left with only a part of it"));
            }
        }
        Ok(())
    }
}

/// The show `now` with the step with this id taken back. `steps` are those that
/// were done, the latest first. `load` checks a show as one that is opened.
pub(crate) fn take_back<'a>(
    now: &'a Show,
    rig: &Value,
    ids: &BTreeSet<u64>,
    steps: impl Iterator<Item = Source<'a>>,
    load: impl Fn(&str) -> Result<Show, String>,
) -> Result<Show, Refused> {
    let found = walk_back(now, rig, ids, steps)?;
    if found.parts.is_empty() {
        return Err(Refused::new("that step changed nothing in the show"));
    }
    // Its own patch stays, or the show would follow the rig that it is opened
    // with.
    let own_patch = now.patch.is_some() || found.own_patch;
    let mut then = json!({});
    let mine = found.parts.iter().map(|(p, _, is)| (p, is));
    for (part, value) in found.then.iter().chain(mine) {
        set(&mut then, part, value.clone());
    }
    let back = Back {
        found,
        now: split(plain(now), rig),
        then,
    };
    back.not_changed_since()?;
    let later = &back.found.later;
    // What can be seen without loading is cheap, so every step can be tried.
    if let Err(why) = back.fits(&back.now, later) {
        let check = |at: &Value, later: &[Later]| back.fits(at, later).map(drop);
        return Err(back.blame(why, later.len(), check));
    }
    let load = |at: &Value, later: &[Later]| back.without(at, later, rig, own_patch, &load);
    load(&back.now, later)
        .map_err(|why| back.blame(why, TRIED, |at, later| load(at, later).map(drop)))
}

/// The steps of now, to turn into text somewhere else.
pub struct Snapshot {
    pub(crate) older: Vec<Arc<Step>>,
    /// The states of this run from the first to the last, and what was done
    /// between them, if that changed the show.
    pub(crate) states: Vec<Arc<State>>,
    pub(crate) made: Vec<Option<Made>>,
    /// Which of the states is now.
    pub(crate) now: usize,
    /// The nearest last.
    pub(crate) newer: Vec<Arc<Step>>,
    pub(crate) log: Log,
}

type Pair = (Arc<State>, Arc<State>, Arc<Step>);

/// Finds out what the steps changed, each only once.
#[derive(Default)]
pub struct Packer {
    known: Vec<Pair>,
}

impl Packer {
    pub fn pack(&mut self, s: Snapshot) -> String {
        let mut steps = s.older;
        let mut at = steps.len();
        let mut known = Vec::new();
        // What the state before was, if it was looked at.
        let mut last: Option<(usize, Value)> = None;
        for (i, made) in s.made.into_iter().enumerate() {
            let Some(made) = made else { continue };
            let (a, b) = (&s.states[i], &s.states[i + 1]);
            let same =
                |(x, y, step): &&Pair| Arc::ptr_eq(x, a) && Arc::ptr_eq(y, b) && step.made == made;
            let step = match self.known.iter().find(same) {
                Some((_, _, step)) => step.clone(),
                None => {
                    let before = match last.take() {
                        Some((of, value)) if of == i => value,
                        _ => plain(&a.show),
                    };
                    let after = plain(&b.show);
                    let step = Step::between(made, (&before, a.list), (&after, b.list));
                    last = Some((i + 1, after));
                    Arc::new(step)
                }
            };
            known.push((a.clone(), b.clone(), step.clone()));
            steps.push(step);
            at += usize::from(i < s.now);
        }
        self.known = known;
        steps.extend(s.newer.into_iter().rev());
        let mut texts: Vec<String> = steps.iter().map(|s| json!(s).to_string()).collect();
        let mut length: usize = texts.iter().map(String::len).sum();
        let mut gone = 0;
        while length > MAX_TEXT && gone < at {
            length -= texts[gone].len();
            gone += 1;
        }
        texts.drain(..gone);
        format!(
            "{{\"at\":{},\"steps\":[{}],\"log\":{}}}",
            at - gone,
            texts.join(","),
            json!(s.log)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_change_goes_both_ways() {
        let all = [
            json!({}),
            json!({ "a": null, "b": [1, 2, 3] }),
            json!({ "a": { "x": 1.5 }, "b": [1, 3] }),
            json!({ "a": { "x": null, "y": [] }, "b": [0, 1, 3, 4] }),
            json!({ "a": { "y": [[1], [2]] }, "b": {} }),
            json!({ "a": { "y": [[1, 5], [3]] }, "b": [] }),
        ];
        for a in &all {
            for b in &all {
                let mut changes = Vec::new();
                differ(a, b, &mut Vec::new(), &mut changes);
                let text = serde_json::to_string(&changes).unwrap();
                let changes: Vec<Change> = serde_json::from_str(&text).unwrap();
                let (mut there, mut back) = (a.clone(), b.clone());
                for c in &changes {
                    change(&mut there, &c.at, &c.was, &c.is).unwrap();
                    change(&mut back, &c.at, &c.is, &c.was).unwrap();
                }
                assert_eq!((&there, &back), (b, a));
            }
        }
        assert!(change(&mut json!({}), &[Seg::Key("a".into())], &[json!(1)], &[]).is_none());
    }

    #[test]
    fn a_movement_is_told_by_its_end() {
        let mut made = Made {
            what: "store 5".into(),
            ..Made::default()
        };
        made.also("name 5 House");
        made.also("name 5 Home");
        assert_eq!(made.what, "store 5, name 5 Home");
    }
}
