//! What was changed, by whom and when, in `SHOW.history` next to the show, so
//! that Undo goes on after a restart.
//!
//! A step is kept as the parts of the show that it changed, as they were before
//! and after. The show has a print, and the steps begin at the place that has the
//! same one: the show can be saved, not saved, or from just before a crash.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::autosave::with_ending;
use crate::editor::State;
use crate::show::Show;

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
        let history: History = serde_json::from_str(text).map_err(|e| e.to_string())?;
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

    pub fn from_parts(older: &[Arc<Step>], newer: &[Arc<Step>]) -> History {
        History {
            at: older.len(),
            steps: older.iter().chain(newer.iter().rev()).cloned().collect(),
            log: Log::default(),
        }
    }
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
