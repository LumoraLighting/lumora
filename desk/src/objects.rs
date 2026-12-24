//! What the things in a show have in common.
//!
//! Each has an id that never changes, and a number, a name and a colour that
//! people can change as they like. Everything else in the show points to the id,
//! so another name or number breaks nothing. Groups and presets are [`Objects`].
//! Cue lists and cues have the same, but the engine knows their ids and numbers
//! too, so they are in [`crate::show::List`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 60;
pub const MAX_NUMBER: u64 = 99_999;
pub const MAX_COLOUR: u8 = 99;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct About {
    pub number: u64,
    pub name: String,
    /// Which of the marking colours, whatever those are. From 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object<T> {
    pub about: About,
    pub holds: T,
}

/// All objects of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Objects<T> {
    /// `group` or `preset`.
    kind: &'static str,
    /// How many ids were given, so that none is used again.
    made: u64,
    all: BTreeMap<String, Object<T>>,
}

/// [`Objects`] in a file, without what they hold.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Register {
    #[serde(default)]
    made: u64,
    #[serde(default)]
    about: BTreeMap<String, About>,
}

/// A name in one way of writing, as `f` reads its words.
pub fn plain(name: &str) -> String {
    let spaced = name.to_lowercase().replace([',', '+'], " ");
    let words = spaced.replace('-', " thru ");
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// With single spaces, if it can be a name. It must not look like a number, as
/// both can be used to say which object is meant.
fn check(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = plain(&name);
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("a name has 1 to {MAX_NAME} characters"));
    }
    let digit = plain.starts_with(|c: char| c.is_ascii_digit());
    let taken = ["", "all", "none"].contains(&plain.as_str());
    match digit || taken || plain.split(' ').next() == Some("thru") {
        true => Err(format!("{name} cannot be a name. Start with a letter")),
        false => Ok(name),
    }
}

fn number(word: &str) -> Result<u64, String> {
    let n = word.parse().ok().filter(|n| (1..=MAX_NUMBER).contains(n));
    n.ok_or_else(|| format!("{word} is not a number from 1 to {MAX_NUMBER}"))
}

/// A marking colour from a word: `off` or a number.
pub fn colour(word: &str) -> Result<Option<u8>, String> {
    let known = |c: &u8| (1..=MAX_COLOUR).contains(c);
    match word {
        "off" => Ok(None),
        word => match word.parse().ok().filter(known) {
            Some(colour) => Ok(Some(colour)),
            None => Err("colours are numbers from 1, or off".into()),
        },
    }
}

impl<T> Objects<T> {
    pub fn new(kind: &'static str) -> Self {
        Objects {
            kind,
            made: 0,
            all: BTreeMap::new(),
        }
    }

    /// Objects from a file. One that the register does not know has its id as
    /// its name, and the next number: shows from before there was a register.
    pub fn load(
        kind: &'static str,
        holds: impl IntoIterator<Item = (String, T)>,
        register: Register,
    ) -> Result<Self, String> {
        let mut objects = Objects::new(kind);
        objects.made = register.made;
        let mut about = register.about;
        let mut unknown = Vec::new();
        for (id, holds) in holds {
            match about.remove(&id) {
                Some(about) => {
                    let known = check(&about.name)? == about.name
                        && (1..=MAX_NUMBER).contains(&about.number)
                        && about.colour.is_none_or(|c| (1..=MAX_COLOUR).contains(&c));
                    if !known {
                        return Err(format!("{kind} {id} has a wrong name, number or colour"));
                    }
                    objects.free(&about.name, about.number, None)?;
                    objects.all.insert(id, Object { about, holds });
                }
                None => unknown.push((id, holds)),
            }
        }
        if let Some(id) = about.keys().next() {
            return Err(format!("{kind} {id} has a name but nothing else"));
        }
        for (id, holds) in unknown {
            let about = About {
                number: objects.next_number(),
                name: id.clone(),
                colour: None,
            };
            objects.all.insert(id, Object { about, holds });
        }
        Ok(objects)
    }

    /// `None` if [`Objects::load`] finds the same without it.
    pub fn register(&self) -> Option<Register> {
        let same = |(i, (id, o)): (usize, (&String, &Object<T>))| {
            let a = &o.about;
            a.number == i as u64 + 1 && a.name == *id && a.colour.is_none()
        };
        if self.made == 0 && self.all.iter().enumerate().all(same) {
            return None;
        }
        let about = self.all.iter().map(|(id, o)| (id.clone(), o.about.clone()));
        Some(Register {
            made: self.made,
            about: about.collect(),
        })
    }

    /// By number.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Object<T>)> {
        let mut all: Vec<_> = self.all.iter().collect();
        all.sort_by_key(|(_, o)| o.about.number);
        all.into_iter()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn ids(&self) -> BTreeSet<String> {
        self.all.keys().cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<&Object<T>> {
        self.all.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Object<T>> {
        self.all.get_mut(id)
    }

    pub fn all_mut(&mut self) -> impl Iterator<Item = &mut Object<T>> {
        self.all.values_mut()
    }

    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.all.retain(|_, o| keep(&o.holds));
    }

    /// The id for a number or a name.
    pub fn find(&self, text: &str) -> Result<String, String> {
        let number = text.trim().parse::<u64>().ok();
        let name = plain(text);
        let mut all = self.all.iter();
        let found = all.find(|(_, o)| match number {
            Some(n) => o.about.number == n,
            None => plain(&o.about.name) == name,
        });
        let found = found.map(|(id, _)| id.clone());
        found.ok_or_else(|| format!("no {} {}", self.kind, text.trim()))
    }

    fn next_number(&self) -> u64 {
        let numbers = self.all.values().map(|o| o.about.number);
        numbers.max().unwrap_or(0) + 1
    }

    /// Whether no other object than `me` has this name or number.
    fn free(&self, name: &str, number: u64, me: Option<&str>) -> Result<(), String> {
        let name = plain(name);
        let mut others = self.all.iter().filter(|(id, _)| Some(id.as_str()) != me);
        match others.find(|(_, o)| o.about.number == number || plain(&o.about.name) == name) {
            None => Ok(()),
            Some((_, o)) => Err(format!(
                "{} {} is called {} already",
                self.kind, o.about.number, o.about.name
            )),
        }
    }

    /// The object for `NAME`, `NUMBER` or `NUMBER NAME`. If there is none, it is
    /// made. A number with another name gives the object that name.
    pub fn make(&mut self, text: &str) -> Result<String, String>
    where
        T: Default,
    {
        let words = text.trim();
        let (first, rest) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
        let (number, name) = match first.parse::<u64>() {
            Ok(_) => (number(first)?, rest),
            Err(_) => match self.find(words) {
                Ok(id) => return Ok(id),
                Err(_) => (self.next_number(), words),
            },
        };
        if let Ok(id) = self.find(&number.to_string()) {
            if !name.trim().is_empty() {
                self.rename(&id, name)?;
            }
            return Ok(id);
        }
        if number > MAX_NUMBER {
            return Err(format!("numbers go to {MAX_NUMBER}"));
        }
        let name = match name.trim() {
            "" => {
                let (first, rest) = self.kind.split_at(1);
                format!("{}{rest} {number}", first.to_uppercase())
            }
            name => check(name)?,
        };
        self.free(&name, number, None)?;
        let id = loop {
            self.made += 1;
            let id = format!("{}-{}", self.kind, self.made);
            if !self.all.contains_key(&id) {
                break id;
            }
        };
        let about = About {
            number,
            name,
            colour: None,
        };
        let holds = T::default();
        self.all.insert(id.clone(), Object { about, holds });
        Ok(id)
    }

    fn about(&mut self, id: &str) -> Result<&mut About, String> {
        let gone = format!("no {} {id}", self.kind);
        self.all.get_mut(id).map(|o| &mut o.about).ok_or(gone)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = check(name)?;
        let number = self.about(id)?.number;
        self.free(&name, number, Some(id))?;
        self.about(id)?.name = name;
        Ok(())
    }

    pub fn renumber(&mut self, id: &str, to: &str) -> Result<(), String> {
        let to = number(to)?;
        let name = self.about(id)?.name.clone();
        self.free(&name, to, Some(id))?;
        self.about(id)?.number = to;
        Ok(())
    }

    /// `off` or a number.
    pub fn colour(&mut self, id: &str, word: &str) -> Result<(), String> {
        self.about(id)?.colour = colour(word)?;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Option<Object<T>> {
        self.all.remove(id)
    }
}
