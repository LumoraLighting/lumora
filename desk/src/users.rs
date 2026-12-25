//! The people who may use Lumora from elsewhere: a name, what they may do, and
//! a key that each sends to say who they are.
//!
//! They are in `users.json` next to `apps.json`, not in the show. The file is
//! read each time, so one who was removed is gone at once, also if another
//! Lumora took them away.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::apps::{same, Right};
use crate::autosave::write_private;

/// In letters.
const MAX_NAME: usize = 64;
/// In bytes. The key is written with two letters for each.
const KEY_BYTES: usize = 32;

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

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// From the secure random source of the system.
fn new_key() -> Result<String, String> {
    let mut bytes = [0; KEY_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| format!("the system gives no random key: {e}"))?;
    Ok(bytes.iter().fold(String::new(), |mut key, b| {
        // Writing to a string does not fail.
        let _ = write!(key, "{b:02x}");
        key
    }))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct User {
    name: String,
    role: Right,
    key: String,
}

/// An error if it is not what Lumora writes.
fn check(all: &[User]) -> Result<(), String> {
    for (i, user) in all.iter().enumerate() {
        if name_of(&user.name).as_ref() != Ok(&user.name) {
            return Err(format!("user {} has a name that cannot be", i + 1));
        }
        let hex = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if user.key.len() != 2 * KEY_BYTES || !user.key.bytes().all(hex) {
            return Err(format!("the key of {} is not one", user.name));
        }
        if all[..i].iter().any(|u| same_name(&u.name, &user.name)) {
            return Err(format!("{} is there twice", user.name));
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
        let mut found = None;
        for user in self.read().ok()? {
            if same(&user.key, key) {
                found = Some((user.name, user.role));
            }
        }
        found
    }
}
