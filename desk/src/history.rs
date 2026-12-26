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

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::autosave::with_ending;
use crate::editor::State;
use crate::show::Show;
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
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |t| u64::try_from(t.as_millis()).unwrap_or(0))
}

impl Made {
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

/// What a later step gave the parts that it changed.
struct Later<'a> {
    made: &'a Made,
    parts: Vec<(Part, Option<Value>)>,
}

/// The kinds of things that have a name and a number next to what they hold.
const KINDS: [&str; 7] = [
    "groups",
    "presets",
    "effects",
    "macros",
    "snapshots",
    "masters",
    "targets",
];

/// How far down the parts of a section are.
fn depth(section: &str) -> usize {
    match section {
        "cue" | "about" | "cuemark" | "gone" => 3,
        "places" | "features" | "families" | "curves" | "keys" | "controls" | "speeds"
        | "preset_types" | "preset_shared" | "patch" | "deleted" | "midi" | "list"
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
    // A unit that gets another type loses what only the old one had.
    let retyped = || part[0] == "patch" && now.is_some_and(|now| now["type"] != was["type"]);
    if now.is_some() && !retyped() {
        return Vec::new();
    }
    let effect = (part[0] == "effects").then(|| was["engine_number"].as_u64());
    let effect = effect.flatten().map(Token::Effect);
    Token::of(part, was).into_iter().chain(effect).collect()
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
        format!("{} {}", kind.trim_end_matches('s'), name.unwrap_or(id))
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
        ["patch", unit] => format!("the patch of unit {unit}"),
        ["variable" | "calculation", number] => format!("variable {number}"),
        ["deleted", ..] => "what was deleted".into(),
        _ => words.join(" "),
    }
}

/// One step that is to be taken back.
struct Back<'a> {
    rig: &'a Value,
    /// Each part that it changed, before and after it.
    parts: Vec<(Part, Option<Value>, Option<Value>)>,
    /// The show just after it.
    after: Value,
    /// Whether the show had its own patch before it.
    own_patch: bool,
}

impl Back<'_> {
    fn is_mine(&self, part: &[String]) -> bool {
        self.parts.iter().any(|(p, ..)| p == part)
    }

    /// The show `now` without the step, if nothing is in the way. `later` are the
    /// steps that lead from the show after it to `now`.
    fn without(
        &self,
        now: &Value,
        later: &[Later],
        load: &impl Fn(&str) -> Result<Show, String>,
    ) -> Result<Show, String> {
        let mut new = now.clone();
        for (part, was, _) in &self.parts {
            set(&mut new, part, was.clone());
        }
        self.holds_together(&new)?;
        self.nothing_needed(now, &new, later)?;
        let show = load(&join(&new, self.rig, self.own_patch).to_string())?;
        // Loading puts some things right, which would change what others did.
        let loaded = split(plain(&show), self.rig);
        match changed(&new, &loaded).first() {
            None => Ok(show),
            Some(part) => Err(format!(
                "{} would not stay as it is",
                called(part, [&loaded, &new])
            )),
        }
    }

    /// That nothing made later needs what would go, and nothing that would come
    /// back needs what has gone later.
    fn nothing_needed(&self, now: &Value, new: &Value, later: &[Later]) -> Result<(), String> {
        let touched: BTreeSet<&Part> = later
            .iter()
            .flat_map(|l| l.parts.iter().map(|(p, _)| p))
            .filter(|p| !self.is_mine(p))
            .collect();
        let name = |part: &[String]| called(part, [&self.after, now]);
        for (part, was, is) in &self.parts {
            let Some(is) = is else { continue };
            for token in goes(part, is, was.as_ref()) {
                for other in &touched {
                    let Some(value) = get(new, other) else {
                        continue;
                    };
                    if other.last().is_some_and(|k| token.id(k)) || token.in_value(value) {
                        return Err(format!("{} needs {}", name(other), name(part)));
                    }
                }
            }
        }
        for other in &touched {
            let Some(was) = get(&self.after, other) else {
                continue;
            };
            for token in goes(other, was, get(new, other)) {
                for (part, back, _) in &self.parts {
                    if back.as_ref().is_some_and(|v| token.in_value(v)) {
                        return Err(format!("{} needs {}", name(part), name(other)));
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
        for (part, ..) in &self.parts {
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
                let name = called(part, [new, &self.after]);
                return Err(format!("{name} would be left with only a part of it"));
            }
        }
        Ok(())
    }
}

/// Go from the show now back to just after the step with this id. Gives that
/// step and those after it, the latest first. `steps` are those that were done,
/// the latest first.
fn walk_back<'a>(
    now: Value,
    rig: &'a Value,
    id: u64,
    steps: impl Iterator<Item = Source<'a>>,
) -> Result<(Back<'a>, Vec<Later<'a>>), Refused> {
    let lost = || Refused::new("the history does not fit the show");
    let mut value = now;
    let mut here = split(value.clone(), rig);
    let mut later = Vec::new();
    for source in steps {
        let made = match source {
            Source::State(_, made) => made,
            Source::Kept(step) => &step.made,
        };
        let found = made.id == id;
        match source {
            Source::State(show, _) => value = plain(show),
            Source::Kept(step) => {
                for c in &step.changes {
                    change(&mut value, &c.at, &c.is, &c.was).ok_or_else(lost)?;
                }
                if found && print(&value) != step.before {
                    return Err(lost());
                }
            }
        }
        let own_patch = match source {
            Source::State(show, _) => show.patch.is_some(),
            Source::Kept(_) => value.get("patch").is_some(),
        };
        let before = split(value.clone(), rig);
        let parts = changed(&before, &here).into_iter();
        if found {
            let parts = parts.map(|p| {
                let (was, is) = (get(&before, &p).cloned(), get(&here, &p).cloned());
                (p, was, is)
            });
            let back = Back {
                rig,
                parts: parts.collect(),
                after: here,
                own_patch,
            };
            return Ok((back, later));
        }
        let parts = parts.map(|p| {
            let is = get(&here, &p).cloned();
            (p, is)
        });
        later.push(Later {
            made,
            parts: parts.collect(),
        });
        here = before;
    }
    Err(Refused::new("there is no such step"))
}

/// The show `now` with the step with this id taken back. `steps` are those that
/// were done, the latest first. `load` checks a show as one that is opened.
pub(crate) fn take_back<'a>(
    now: &Show,
    rig: &'a Value,
    id: u64,
    steps: impl Iterator<Item = Source<'a>>,
    load: impl Fn(&str) -> Result<Show, String>,
) -> Result<Show, Refused> {
    let value = plain(now);
    let now = split(value.clone(), rig);
    let (back, later) = walk_back(value, rig, id, steps)?;
    if back.parts.is_empty() {
        return Err(Refused::new("that step changed nothing in the show"));
    }
    // A later step and the one that took it back leave things as they were.
    let ids: BTreeSet<u64> = later.iter().map(|l| l.made.id).collect();
    let mut cancelled = BTreeSet::new();
    for step in &later {
        let taken = step.made.takes.filter(|t| ids.contains(t));
        if let Some(taken) = taken.filter(|_| !cancelled.contains(&step.made.id)) {
            cancelled.extend([step.made.id, taken]);
        }
    }
    for step in later.iter().filter(|l| !cancelled.contains(&l.made.id)) {
        if let Some((part, _)) = step.parts.iter().find(|(p, _)| back.is_mine(p)) {
            return Err(Refused {
                by: Some(Box::new(step.made.clone())),
                why: format!("which changed {} too", called(part, [&now, &back.after])),
            });
        }
    }
    for (part, _, is) in &back.parts {
        if get(&now, part) != is.as_ref() {
            let name = called(part, [&now, &back.after]);
            return Err(Refused::new(format!("{name} has changed since")));
        }
    }
    let why = match back.without(&now, &later, &load) {
        Ok(show) => return Ok(show),
        Err(why) => why,
    };
    // Find the first later step with which it cannot be done.
    let mut then = back.after.clone();
    for (i, step) in later.iter().enumerate().rev() {
        for (part, is) in &step.parts {
            set(&mut then, part, is.clone());
        }
        if let Err(why) = back.without(&then, &later[i..], &load) {
            return Err(Refused {
                by: Some(Box::new(step.made.clone())),
                why: format!("which is in the way: {why}"),
            });
        }
    }
    Err(Refused::new(why))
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
