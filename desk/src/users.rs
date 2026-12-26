//! The people who may use Lumora from elsewhere: a name, what they may do, and
//! a key that each sends to say who they are.
//!
//! They are in `users.json` next to `apps.json`, not in the show. The file is
//! read each time, so one who was removed is gone at once, also if another
//! Lumora took them away.
//!
//! A user can be limited to some groups of units, families of attributes and
//! cue lists. Without a limit they have all, and with an empty one nothing.
//! Ids of groups and lists are small numbers that each show gives again, so the
//! show also has a tag with a random mark on each that is in a limit. One is
//! only meant if both the id and the mark are its own. Nothing goes by the
//! limits yet.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lumora_engine::cues::GROUPS;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::apps::{new_key, same, Right, KEY_BYTES};
use crate::autosave::write_private;
use crate::hands;

/// In letters.
pub(crate) const MAX_NAME: usize = 64;

/// What the user at the computer wants with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    List,
    Add(String, Right),
    Remove(String),
    /// [`Order::List`], with what the open show calls what is in the limits.
    ListIn(Names),
    /// Limit a user. `said` is what to tell about it.
    Limit {
        user: String,
        limit: Limit,
        said: String,
    },
}

/// A group or cue list in a limit: its id, and the mark that the show has on it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Held {
    pub id: String,
    pub mark: String,
}

/// A new limit of one kind. `None` takes it away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Limit {
    Units(Option<Vec<Held>>),
    Attributes(Option<Vec<String>>),
    Lists(Option<Vec<Held>>),
}

/// The groups and cue lists of a show that can be in a limit, as they are called.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub groups: BTreeMap<Held, String>,
    pub lists: BTreeMap<Held, String>,
}

/// What a limit is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Units,
    Attributes,
    Lists,
}

impl Part {
    fn from_word(word: &str) -> Option<Part> {
        match word {
            "units" => Some(Part::Units),
            "attributes" => Some(Part::Attributes),
            "lists" => Some(Part::Lists),
            _ => None,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Part::Units => "units",
            Part::Attributes => "attributes",
            Part::Lists => "lists",
        }
    }
}

/// What the words after `user` mean.
pub(crate) enum Reading {
    /// As [`order`] reads them.
    Plain(Option<Result<Order, String>>),
    /// `NAME units|attributes|lists ITEMS`.
    Limit {
        user: String,
        part: Part,
        items: String,
    },
}

/// Read the words after `user`, with the names of the users there are. A limit is
/// for a user that there is, whose name is before the word, as it is or in
/// double quotes. If the words can mean more than one thing, it is an error.
pub(crate) fn reading(words: &str, users: &[String]) -> Result<Reading, String> {
    let words = words.trim();
    let mut limits = Vec::new();
    let mut unknown = None;
    let mut start = 0;
    for piece in words.split_inclusive(char::is_whitespace) {
        let at = start;
        start += piece.len();
        let Some(part) = Part::from_word(piece.trim_end()) else {
            continue;
        };
        let (name, items) = (words[..at].trim_end(), words[start..].trim());
        if name.is_empty() || items.is_empty() {
            continue;
        }
        let quoted = name.strip_prefix('"').and_then(|n| n.strip_suffix('"'));
        let is_it =
            |user: &&String| same_name(user, name) || quoted.is_some_and(|q| same_name(user, q));
        let mut found = users.iter().filter(is_it).peekable();
        if found.peek().is_none() {
            unknown.get_or_insert(quoted.unwrap_or(name));
        }
        limits.extend(found.map(|user| (user.clone(), part, items.to_string())));
    }
    let plain = order(words);
    let also = match &plain {
        Some(Ok(Order::Add(..))) => true,
        Some(Ok(Order::Remove(name))) => users.iter().any(|u| same_name(u, name)),
        _ => false,
    };
    if !limits.is_empty() && limits.len() + usize::from(also) > 1 {
        return Err("this can mean more than one thing. Put the name of the user in double quotes, as in user \"Kim\" lists 2".into());
    }
    match (limits.pop(), unknown) {
        (Some((user, part, items)), _) => Ok(Reading::Limit { user, part, items }),
        (None, Some(name)) if plain.is_none() => {
            Err(format!("there is no user {name}. users lists them"))
        }
        (None, _) => Ok(Reading::Plain(plain)),
    }
}

/// How the tag begins that marks a group or list that is in a limit.
const MARK: &str = "limit-";

/// A new mark, from the secure random source.
pub(crate) fn new_mark() -> Result<String, String> {
    Ok(format!("{MARK}{}", &new_key()?[..16]))
}

/// Whether this tag is one that [`new_mark`] makes.
pub(crate) fn is_mark(tag: &str) -> bool {
    let hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    let rest = tag.strip_prefix(MARK);
    rest.is_some_and(|r| r.len() == 16 && r.bytes().all(hex))
}

/// `add NAME look|play|change` or `remove NAME`. A name can have spaces.
pub fn order(words: &str) -> Option<Result<Order, String>> {
    let (what, rest) = words.trim().split_once(char::is_whitespace)?;
    match what {
        "add" => {
            let (name, role) = rest.trim().rsplit_once(char::is_whitespace)?;
            let role = Right::from_word(role)?;
            Some(name_of(name).map(|name| Order::Add(name, role)))
        }
        "remove" => Some(name_of(rest).map(Order::Remove)),
        _ => None,
    }
}

fn name_of(text: &str) -> Result<String, String> {
    let name = text.trim();
    // The last two end a line, though they are not control characters.
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    if name.is_empty() || name.chars().count() > MAX_NAME || name.contains(breaks) {
        return Err(format!(
            "a name is one line of at most {MAX_NAME} letters, without control characters"
        ));
    }
    Ok(name.to_string())
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The name of the programmer of a user: theirs, or if that is too long for a
/// programmer, its start and a number that is made from all of it. It is kept in
/// the show, so it must be the same in each version of Lumora.
pub fn programmer_name(user: &str) -> String {
    if user.chars().count() <= hands::MAX_NAME {
        return user.to_string();
    }
    // FNV-1a.
    let all = user.to_lowercase();
    let number = all.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |n, b| {
        (n ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    let start: String = user.chars().take(hands::MAX_NAME - 17).collect();
    format!("{start}~{number:016x}")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct User {
    name: String,
    role: Right,
    key: String,
    // Without a limit they are left out, so that older versions can read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    units: Option<Vec<Held>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attributes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lists: Option<Vec<Held>>,
}

/// The line of a user in `users`.
fn line(user: &User, names: &Names) -> String {
    let mut line = format!("{}: may {}", user.name, user.role.word());
    let held = |part: &str, all: &Option<Vec<Held>>, names: &BTreeMap<Held, String>| {
        let all = all.as_ref()?;
        let here: Vec<&str> = all
            .iter()
            .filter_map(|h| names.get(h).map(String::as_str))
            .collect();
        let gone = all.len() - here.len();
        let text = match (here.is_empty(), gone) {
            (true, 0) => "nothing".to_string(),
            (true, _) => format!("nothing ({gone} not in this show)"),
            (false, 0) => here.join(", "),
            (false, _) => format!("{} ({gone} not in this show)", here.join(", ")),
        };
        Some(format!("; {part}: {text}"))
    };
    line.extend(held("units", &user.units, &names.groups));
    if let Some(all) = &user.attributes {
        let text = match all.is_empty() {
            true => "nothing".to_string(),
            false => all.join(", "),
        };
        line += &format!("; attributes: {text}");
    }
    line.extend(held("lists", &user.lists, &names.lists));
    line
}

/// An error if it is not what Lumora writes. It names entries by number only, as
/// after a slip in an edit by hand any field can hold a key.
fn check(all: &[User]) -> Result<(), String> {
    for (i, user) in all.iter().enumerate() {
        let n = i + 1;
        if name_of(&user.name).as_ref() != Ok(&user.name) {
            return Err(format!("user {n} has a name that cannot be"));
        }
        let hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if user.key.len() != 2 * KEY_BYTES || !user.key.bytes().all(hex) {
            return Err(format!("the key of user {n} is not one"));
        }
        let mut held = user.units.iter().chain(&user.lists).flatten();
        let mut families = user.attributes.iter().flatten();
        if held.any(|h| h.id.is_empty() || !is_mark(&h.mark))
            || families.any(|f| !GROUPS.contains(&f.as_str()))
        {
            return Err(format!("user {n} has a limit that cannot be"));
        }
        for (j, other) in all[..i].iter().enumerate() {
            let what = if same_name(&other.name, &user.name) {
                "name"
            } else if other.key == user.key {
                "key"
            } else {
                continue;
            };
            return Err(format!("users {} and {n} have the same {what}", j + 1));
        }
    }
    Ok(())
}

pub struct Users {
    file: PathBuf,
}

impl Users {
    /// Those in this folder. If their file cannot be used, the text says why,
    /// and it stays as it is until the user has put it right.
    pub fn open(home: &Path) -> (Users, Option<String>) {
        let users = Users {
            file: home.join("users.json"),
        };
        let problem = users.read().err();
        (users, problem)
    }

    fn read(&self) -> Result<Vec<User>, String> {
        let failed = |e: String| format!("{}: {e}", self.file.display());
        let text = match std::fs::read_to_string(&self.file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(failed(e.to_string())),
        };
        // Not what serde says, which can quote a key.
        let all: Vec<User> = serde_json::from_str(&text).map_err(|e| {
            let (line, column) = (e.line(), e.column());
            failed(format!("damaged at line {line}, column {column}"))
        })?;
        check(&all).map_err(failed)?;
        Ok(all)
    }

    fn keep(&self, all: &[User]) -> Result<(), String> {
        let failed = |e| format!("not kept: {}: {e}", self.file.display());
        write_private(&self.file, &json!(all).to_string()).map_err(failed)
    }

    /// The names of all users.
    pub(crate) fn names(&self) -> Result<Vec<String>, String> {
        Ok(self.read()?.into_iter().map(|u| u.name).collect())
    }

    /// Do what the user wants. Returns the reply, and the key of a new user.
    pub fn order(&self, order: Order) -> Result<(String, Option<String>), String> {
        let mut all = self.read()?;
        match order {
            Order::List => self.order(Order::ListIn(Names::default())),
            Order::ListIn(names) => {
                let lines: Vec<String> = all.iter().map(|u| line(u, &names)).collect();
                let text = match lines.is_empty() {
                    true => "no users. user add NAME look adds one".to_string(),
                    false => lines.join("\n"),
                };
                Ok((text, None))
            }
            Order::Limit { user, limit, said } => {
                let found = all.iter_mut().find(|u| same_name(&u.name, &user));
                let found =
                    found.ok_or_else(|| format!("there is no user {user}. users lists them"))?;
                match limit {
                    Limit::Units(to) => found.units = to,
                    Limit::Attributes(to) => found.attributes = to,
                    Limit::Lists(to) => found.lists = to,
                }
                self.keep(&all)?;
                Ok((said, None))
            }
            Order::Add(name, role) => {
                if let Some(u) = all.iter().find(|u| same_name(&u.name, &name)) {
                    return Err(format!("there is a user {} already", u.name));
                }
                let key = new_key()?;
                let text = format!("{name} may {}. Their key is {key}", role.word());
                all.push(User {
                    name,
                    role,
                    key: key.clone(),
                    units: None,
                    attributes: None,
                    lists: None,
                });
                self.keep(&all)?;
                Ok((text, Some(key)))
            }
            Order::Remove(name) => {
                let at = all.iter().position(|u| same_name(&u.name, &name));
                let at = at.ok_or_else(|| format!("there is no user {name}. users lists them"))?;
                let gone = all.remove(at);
                self.keep(&all)?;
                Ok((format!("{} is no user any more", gone.name), None))
            }
        }
    }

    /// The name and role of the user with this key. Nobody if the file cannot be
    /// used. It takes the same time whoever it is, and if it is nobody.
    pub fn by_key(&self, key: &str) -> Option<(String, Right)> {
        self.by_keys(&[key]).pop().flatten()
    }

    /// [`Users::by_key`] for each of these, with their file read once.
    pub(crate) fn by_keys(&self, keys: &[&str]) -> Vec<Option<(String, Right)>> {
        let all = self.read().unwrap_or_default();
        let find = |key: &&str| {
            let mut found = None;
            for user in &all {
                if same(&user.key, key) {
                    found = Some((user.name.clone(), user.role));
                }
            }
            found
        };
        keys.iter().map(find).collect()
    }
}
