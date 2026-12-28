//! The people who may use Lumora from elsewhere: a name, what they may do, and
//! a key that each sends to say who they are.
//!
//! They are in `users.json` next to `apps.json`, not in the show. The file is
//! read each time, so one who was removed is gone at once, also if another
//! Lumora took them away.
//!
//! A user can be limited to some groups of units, families of attributes and
//! cue lists. Without a limit they have all, and with an empty one nothing.
//! They have the ids of groups and lists, and nothing is put in the show. One
//! that the open show does not have gives nothing. Shows give the same ids, so
//! in another show, or after Undo, an id can be that of another group or list,
//! which is then the limit.
//!
//! What a user with limits changes is checked where the show is changed, in
//! [`crate::editor`], and what they ask of the engine in [`crate::runner`].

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

/// A new limit of one kind. `None` takes it away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Limit {
    Units(Option<Vec<String>>),
    Attributes(Option<Vec<String>>),
    Lists(Option<Vec<u64>>),
}

/// What the groups and cue lists of a show are called, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub groups: BTreeMap<String, String>,
    pub lists: BTreeMap<u64, String>,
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

/// The limits of one user, at least one of which is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Ids of groups.
    pub units: Option<Vec<String>>,
    /// Families of attributes.
    pub attributes: Option<Vec<String>>,
    /// Ids of cue lists.
    pub lists: Option<Vec<u64>>,
}

impl Limits {
    /// Nothing at all.
    fn nothing() -> Limits {
        Limits {
            units: Some(Vec::new()),
            attributes: Some(Vec::new()),
            lists: Some(Vec::new()),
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
    units: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attributes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lists: Option<Vec<u64>>,
}

/// The line of a user in `users`.
fn line(user: &User, names: &Names) -> String {
    let mut line = format!("{}: may {}", user.name, user.role.word());
    let units = user.units.as_ref().map(|all| held(all, &names.groups));
    let attributes = user.attributes.as_ref().map(|all| match all.is_empty() {
        true => "nothing".to_string(),
        false => all.join(", "),
    });
    let lists = user.lists.as_ref().map(|all| held(all, &names.lists));
    for (part, text) in [
        ("units", units),
        ("attributes", attributes),
        ("lists", lists),
    ] {
        if let Some(text) = text {
            line += &format!("; {part}: {text}");
        }
    }
    line
}

/// What a limit to these ids gives in the show with these names.
fn held<I: Ord>(all: &[I], names: &BTreeMap<I, String>) -> String {
    let here: Vec<&str> = all
        .iter()
        .filter_map(|id| names.get(id).map(String::as_str))
        .collect();
    let gone = all.len() - here.len();
    match (here.is_empty(), gone) {
        (true, 0) => "nothing".to_string(),
        (true, _) => format!("nothing ({gone} not in this show)"),
        (false, 0) => here.join(", "),
        (false, _) => format!("{} ({gone} not in this show)", here.join(", ")),
    }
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
        let mut families = user.attributes.iter().flatten();
        if families.any(|f| !GROUPS.contains(&f.as_str())) {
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
    identities: std::hash::RandomState,
}

impl Users {
    /// Those in this folder. If their file cannot be used, the text says why,
    /// and it stays as it is until the user has put it right.
    pub fn open(home: &Path) -> (Users, Option<String>) {
        let users = Users {
            file: home.join("users.json"),
            identities: std::hash::RandomState::new(),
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

    /// Where their file is, and other files of this computer that are secret.
    pub(crate) fn folder(&self) -> PathBuf {
        self.file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    /// The names of all users.
    pub(crate) fn names(&self) -> Result<Vec<String>, String> {
        Ok(self.read()?.into_iter().map(|u| u.name).collect())
    }

    /// Session-local account fingerprints distinguish an account from a later
    /// account with the same name. Neither credentials nor fingerprints are sent.
    pub(crate) fn roles(&self) -> Result<Vec<(String, Right, u64)>, String> {
        use std::hash::BuildHasher;
        Ok(self
            .read()?
            .into_iter()
            .map(|u| (u.name, u.role, self.identities.hash_one(&u.key)))
            .collect())
    }

    /// The names of those who have limits, with them. If the file cannot
    /// be used, it says why.
    pub(crate) fn all_limits(&self) -> Result<Vec<(String, Limits)>, String> {
        let all = self.read()?.into_iter();
        let limited = all.filter_map(|u| {
            let none = u.units.is_none() && u.attributes.is_none() && u.lists.is_none();
            let limits = Limits {
                units: u.units,
                attributes: u.attributes,
                lists: u.lists,
            };
            (!none).then_some((u.name, limits))
        });
        Ok(limited.collect())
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

    /// The limits of the user with this name, or nothing if they have none. One
    /// who is not among the users, or whose file cannot be used, may use
    /// nothing. Where there are no users at all, there are no limits.
    pub(crate) fn limits(&self, name: &str) -> Option<Limits> {
        let Ok(all) = self.read() else {
            return Some(Limits::nothing());
        };
        if all.is_empty() {
            return None;
        }
        let Some(user) = all.into_iter().find(|u| same_name(&u.name, name)) else {
            return Some(Limits::nothing());
        };
        let limits = Limits {
            units: user.units,
            attributes: user.attributes,
            lists: user.lists,
        };
        let none = limits.units.is_none() && limits.attributes.is_none() && limits.lists.is_none();
        (!none).then_some(limits)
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
