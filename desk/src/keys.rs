//! Keys of the keyboard that do something.
//!
//! What a key does is a command. The things in it are kept by their id, so that
//! the key goes on working when they get another number or name.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

const MAX_KEYS: usize = 200;
const MAX_LINE: usize = 200;

/// A part of a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Piece {
    Text(String),
    List(u64),
    /// The id of its list, and its own.
    Cue(u64, String),
    Group(String),
    Preset(String),
    Palette(String),
    Macro(String),
    Snapshot(String),
    Target(String),
    Effect(String),
}

pub type Line = Vec<Piece>;

/// Migrate the unbound operator lines that Step 11 could save as raw text.
/// Bound lines and explicit Palette commands are not reinterpreted.
pub(crate) fn migrate_family_recall(
    line: &mut Line,
    find: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<(), String> {
    migrate_family_recall_inner(line, &find)
}

fn migrate_family_recall_inner(
    line: &mut Line,
    find: &dyn Fn(&str, &str) -> Result<String, String>,
) -> Result<(), String> {
    // Older compound lines can have a bound selection followed by raw
    // family recall words. Migrate each contiguous text run while leaving
    // the already bound pieces and explicit palette syntax untouched.
    if line.iter().any(|p| !matches!(p, Piece::Text(_))) {
        let mut migrated = Vec::new();
        let mut run = Vec::new();
        let flush = |run: &mut Line, migrated: &mut Line| -> Result<(), String> {
            if !run.is_empty() {
                migrate_family_recall_inner(run, find)?;
                migrated.append(run);
            }
            Ok(())
        };
        for piece in line.iter().cloned() {
            if matches!(piece, Piece::Text(_)) {
                run.push(piece);
            } else {
                flush(&mut run, &mut migrated)?;
                migrated.push(piece);
            }
        }
        flush(&mut run, &mut migrated)?;
        *line = migrated;
        return Ok(());
    }
    let Some(text) = line
        .iter()
        .map(|p| match p {
            Piece::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join(" "))
    else {
        return Ok(());
    };
    let Ok(Some(actions)) = crate::words::translate(&text) else {
        return Ok(());
    };
    if !actions.iter().any(|a| {
        ["color", "position", "beam"]
            .iter()
            .any(|family| a.starts_with(&format!("palette-use {family} ")))
    }) {
        return Ok(());
    }
    let tokens: Vec<_> = text.split_whitespace().collect();
    let mut at = 0;
    let mut migrated = false;
    let mut pieces = Vec::new();
    while at < tokens.len() {
        let family = tokens[at].to_ascii_lowercase();
        let bare = at == 0 || !tokens[at - 1].eq_ignore_ascii_case("palette");
        if bare && matches!(family.as_str(), "color" | "position" | "beam") {
            if let Some(number) = tokens
                .get(at + 1)
                .filter(|n| crate::objects::Number::parse(n).is_ok())
            {
                let id = find(&family, number)?;
                pieces.extend([
                    Piece::Text("Preset".into()),
                    Piece::Preset(id),
                    Piece::Text(family),
                ]);
                at += 2;
                migrated = true;
                continue;
            }
        }
        pieces.push(Piece::Text(tokens[at].into()));
        at += 1;
    }
    if migrated {
        *line = pieces;
    }
    Ok(())
}

/// By the name of the key, such as `Shift+F5`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Keys(pub BTreeMap<String, Line>);

pub fn fits(line: &Line) -> bool {
    let fits = |p: &Piece| match p {
        Piece::Text(text) => {
            text.len() <= MAX_LINE && !text.is_empty() && !text.contains(char::is_control)
        }
        _ => true,
    };
    !line.is_empty() && line.len() <= MAX_LINE && line.iter().all(fits)
}

impl Default for Keys {
    fn default() -> Keys {
        let one = |key: &str, line: &str| (key.to_string(), vec![Piece::Text(line.into())]);
        Keys(BTreeMap::from([one("T", "tap"), one("Shift+T", "one")]))
    }
}

impl Keys {
    pub fn check(&self) -> Result<(), String> {
        if self.0.len() > MAX_KEYS {
            return Err(format!("there can be {MAX_KEYS} keys"));
        }
        for (key, line) in &self.0 {
            if key != "F12" && name(key)? != *key {
                return Err(format!("{key} is not the name of a key"));
            }
            if !fits(line) {
                return Err(format!("what the key {key} does is empty or too long"));
            }
        }
        Ok(())
    }
}

const NAMED: [&str; 20] = [
    "Space",
    "Enter",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Up",
    "Down",
    "Left",
    "Right",
    "Plus",
    "NumPlus",
    "NumMinus",
    "NumTimes",
    "NumDivide",
    "NumPoint",
    "NumEnter",
];
const WITH: [&str; 4] = ["Cmd", "Ctrl", "Alt", "Shift"];
/// With Ctrl or Cmd the browser has these for itself, and K is for Find.
const TAKEN: &str = "KLNQRTW";

/// The one way to write a key, from any that says which it is.
pub fn name(word: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = word.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let mut with = [false; WITH.len()];
    for part in parts {
        let found = WITH.iter().position(|w| w.eq_ignore_ascii_case(part));
        let at = found.ok_or_else(|| format!("{part} is not Shift, Ctrl, Alt or Cmd"))?;
        with[at] = true;
    }
    let mut named = NAMED.iter().map(|n| n.to_string());
    let upper = key.to_uppercase();
    let number = |start: &str, to: u32| {
        let n = upper.strip_prefix(start)?.parse::<u32>().ok()?;
        let least = u32::from(start == "F");
        ((least..=to).contains(&n)).then(|| format!("{}{n}", capital(start)))
    };
    let mut letters = key.chars();
    let one = match (letters.next(), letters.next()) {
        (Some(c), None) if !c.is_whitespace() && !c.is_control() => Some(upper.clone()),
        _ => None,
    };
    let key = one
        .or_else(|| named.find(|n| n.eq_ignore_ascii_case(key)))
        .or_else(|| number("F", 24))
        .or_else(|| number("NUM", 9))
        .ok_or_else(|| {
            format!("{word} is not a key that can be used. For example F5, Space, Shift+A or Num1")
        })?;
    if key == "F12" || (with[0] || with[1]) && key.len() == 1 && TAKEN.contains(&*key) {
        return Err(format!("{word} is used by Lumora or the browser"));
    }
    let with = WITH.iter().zip(with).filter(|(_, on)| *on);
    let with: String = with.map(|(name, _)| format!("{name}+")).collect();
    Ok(with + &key)
}

fn capital(word: &str) -> String {
    let (first, rest) = word.split_at(1);
    first.to_string() + &rest.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_has_one_name() {
        for (word, is) in [
            ("f5", "F5"),
            ("shift+ctrl+a", "Ctrl+Shift+A"),
            ("space", "Space"),
            ("num1", "Num1"),
            ("NUMENTER", "NumEnter"),
            ("å", "Å"),
            ("cmd+s", "Cmd+S"),
            ("-", "-"),
            ("pageup", "PageUp"),
        ] {
            assert_eq!(name(word).unwrap(), is);
            assert_eq!(name(is).unwrap(), is);
        }
        for word in [
            "", "+", "F0", "F25", "Escape", "Tab", "Hyper+A", "Cmd+K", "Ctrl+w", "ab",
        ] {
            assert!(name(word).is_err(), "{word}");
        }
    }
}
