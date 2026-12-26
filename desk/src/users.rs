//! The people who may use Lumora from elsewhere: a name, what they may do, and
//! a key that each sends to say who they are.
//!
//! They are in `users.json` next to `apps.json`, not in the show. The file is
//! read each time, so one who was removed is gone at once, also if another
//! Lumora took them away.

use std::path::{Path, PathBuf};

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
            Order::List => {
                let line = |u: &User| format!("{}: may {}", u.name, u.role.word());
                let lines: Vec<String> = all.iter().map(line).collect();
                let text = match lines.is_empty() {
                    true => "no users. user add NAME look adds one".to_string(),
                    false => lines.join("\n"),
                };
                Ok((text, None))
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
