//! What the things in a show have in common.
//!
//! Each has an id that never changes, and a number, a name and [`Marks`] that
//! people can change as they like. Everything else in the show points to the id,
//! so another name or number breaks nothing. Groups, presets and effects are
//! [`Objects`].
//! Cue lists and cues have the same, but the engine knows their ids and numbers
//! too, so they are in [`crate::show::List`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 60;
const MAX_NOTE: usize = 1000;
const MAX_TAG: usize = 40;
const MAX_TAGS: usize = 20;
pub const MAX_NUMBER: u64 = 99_999;
pub const MAX_COLOUR: u8 = 99;

/// What people put on a thing to find it and to remember something. It changes
/// nothing in the light.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Marks {
    /// Which of the marking colours, whatever those are. From 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<u8>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        *self == Marks::default()
    }

    /// Whether they could have been made with the methods here.
    pub fn check(&self) -> Result<(), String> {
        let mut same = Marks::default();
        if self.colour.is_some_and(|c| !(1..=MAX_COLOUR).contains(&c)) {
            return Err("colours are numbers from 1".into());
        }
        same.colour = self.colour;
        same.set_note(&self.note)?;
        for tag in &self.tags {
            same.tag(&tag_name(tag)?)?;
        }
        match same == *self {
            true => Ok(()),
            false => Err("a note or a tag is written in a wrong way".into()),
        }
    }

    /// Lines are kept. An empty one removes it.
    pub fn set_note(&mut self, text: &str) -> Result<(), String> {
        let text = text.replace("\r\n", "\n").replace('\t', " ");
        let text = text.trim();
        let wrong = |c: char| c.is_control() && c != '\n';
        if text.chars().count() > MAX_NOTE || text.chars().any(wrong) {
            return Err(format!("a note has at most {MAX_NOTE} characters"));
        }
        self.note = text.to_string();
        Ok(())
    }

    /// `name` is from [`tag_name`].
    pub fn tag(&mut self, name: &str) -> Result<(), String> {
        if self.has(name) {
            return Ok(());
        }
        if self.tags.len() == MAX_TAGS {
            return Err(format!("more than {MAX_TAGS} tags on one thing"));
        }
        self.tags.push(name.to_string());
        Ok(())
    }

    /// `false` if it was not there.
    pub fn untag(&mut self, name: &str) -> bool {
        let before = self.tags.len();
        self.tags.retain(|t| !same_tag(t, name));
        self.tags.len() < before
    }

    pub fn has(&self, name: &str) -> bool {
        self.tags.iter().any(|t| same_tag(t, name))
    }
}

pub fn same_tag(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// With single spaces, if it can be a tag. Commas are between tags.
pub fn tag_name(text: &str) -> Result<String, String> {
    let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let wrong = |c: char| c.is_control() || c == ',';
    match name.is_empty() || name.chars().count() > MAX_TAG || name.chars().any(wrong) {
        true => Err(format!("a tag has 1 to {MAX_TAG} characters")),
        false => Ok(name),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Entry", into = "Entry")]
pub struct About {
    pub number: u64,
    /// Thousandths of the number. Only presets and palettes can have these.
    fraction: u16,
    pub name: String,
    pub marks: Marks,
}

/// [`About`] in a file. All in one, as `flatten` lets unknown fields through.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    number: OnFile,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    colour: Option<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    note: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
}

/// Exact decimal identifier in the permitted range. It is not a level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Number(u64, u16);

impl Number {
    pub fn parse(word: &str) -> Result<Self, String> {
        let wrong = || {
            format!("{word} is not a number from 1 to {MAX_NUMBER} with up to three decimal places")
        };
        let (whole, frac) = word.split_once('.').unwrap_or((word, ""));
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if word.len() > 32
            || !digits(whole)
            || (word.contains('.') && (!digits(frac) || frac.len() > 3))
        {
            return Err(wrong());
        }
        let whole = whole
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=MAX_NUMBER).contains(n))
            .ok_or_else(wrong)?;
        let fraction = frac.parse::<u16>().unwrap_or(0) * 10u16.pow(3 - frac.len() as u32);
        Ok(Self(whole, fraction))
    }

    fn integer(n: u64) -> Self {
        Self(n, 0)
    }
}

impl std::fmt::Display for Number {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.1 == 0 {
            write!(out, "{}", self.0)
        } else {
            let frac = format!("{:03}", self.1);
            write!(out, "{}.{}", self.0, frac.trim_end_matches('0'))
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum OnFile {
    Integer(u64),
    Decimal(String),
}

impl About {
    pub fn exact(&self) -> Number {
        Number(self.number, self.fraction)
    }

    fn set_number(&mut self, n: Number) {
        (self.number, self.fraction) = (n.0, n.1);
    }

    /// Keep old integer clients working; fractional numbers are strings.
    pub fn number_json(&self) -> serde_json::Value {
        if self.fraction == 0 {
            serde_json::json!(self.number)
        } else {
            serde_json::json!(self.exact().to_string())
        }
    }
}

impl TryFrom<Entry> for About {
    type Error = String;

    fn try_from(e: Entry) -> Result<About, Self::Error> {
        let n = match e.number {
            OnFile::Integer(n) => Number::parse(&n.to_string())?,
            OnFile::Decimal(s) => Number::parse(&s)?,
        };
        let marks = Marks {
            colour: e.colour,
            note: e.note,
            tags: e.tags,
        };
        Ok(About {
            number: n.0,
            fraction: n.1,
            name: e.name,
            marks,
        })
    }
}

impl From<About> for Entry {
    fn from(a: About) -> Entry {
        Entry {
            number: if a.fraction == 0 {
                OnFile::Integer(a.number)
            } else {
                OnFile::Decimal(a.exact().to_string())
            },
            name: a.name,
            colour: a.marks.colour,
            note: a.marks.note,
            tags: a.marks.tags,
        }
    }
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
pub(crate) fn check(name: &str) -> Result<String, String> {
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
                        && objects.parse_number(&about.exact().to_string()).is_ok();
                    if !known {
                        return Err(format!("{kind} {id} has a wrong name or number"));
                    }
                    let marks = about.marks.check();
                    marks.map_err(|e| format!("{kind} {id}: {e}"))?;
                    objects.free(&about.name, about.exact(), None)?;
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
                fraction: 0,
                name: id.clone(),
                marks: Marks::default(),
            };
            objects.all.insert(id, Object { about, holds });
        }
        Ok(objects)
    }

    /// `None` if [`Objects::load`] finds the same without it.
    pub fn register(&self) -> Option<Register> {
        let same = |(i, (id, o)): (usize, (&String, &Object<T>))| {
            let a = &o.about;
            a.exact() == Number::integer(i as u64 + 1) && a.name == *id && a.marks.is_empty()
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
        all.sort_by_key(|(_, o)| o.about.exact());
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

    pub fn parse_number(&self, word: &str) -> Result<Number, String> {
        let n = Number::parse(word)?;
        if word.contains('.') && self.kind != "preset" && !self.kind.starts_with("palette-") {
            return Err(format!("{} numbers must be integers", self.kind));
        }
        Ok(n)
    }

    /// The id for a number or a name.
    pub fn find(&self, text: &str) -> Result<String, String> {
        let number = self.parse_number(text.trim()).ok();
        let name = plain(text);
        let mut all = self.all.iter();
        let found = all.find(|(_, o)| match number {
            Some(n) => o.about.exact() == n,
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
    fn free(&self, name: &str, number: Number, me: Option<&str>) -> Result<(), String> {
        let name = plain(name);
        let mut others = self.all.iter().filter(|(id, _)| Some(id.as_str()) != me);
        match others.find(|(_, o)| o.about.exact() == number || plain(&o.about.name) == name) {
            None => Ok(()),
            Some((_, o)) => Err(format!(
                "{} {} is called {} already",
                self.kind,
                o.about.exact(),
                o.about.name
            )),
        }
    }

    /// The object for `NAME`, `NUMBER` or `NUMBER NAME`. If there is none, it is
    /// made. A number with another name gives the object that name.
    pub fn make(&mut self, text: &str) -> Result<String, String>
    where
        T: Default,
    {
        self.make_with(text, T::default)
    }

    /// As [`Objects::make`], with what a new one holds.
    pub fn make_with(&mut self, text: &str, new: impl FnOnce() -> T) -> Result<String, String> {
        let words = text.trim();
        let (first, rest) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
        let (number, name) = if first.starts_with(|c: char| c.is_ascii_digit()) {
            (self.parse_number(first)?, rest)
        } else {
            match self.find(words) {
                Ok(id) => return Ok(id),
                Err(_) => (Number::integer(self.next_number()), words),
            }
        };
        if let Ok(id) = self.find(&number.to_string()) {
            if !name.trim().is_empty() {
                self.rename(&id, name)?;
            }
            return Ok(id);
        }
        if number.0 > MAX_NUMBER {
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
            number: number.0,
            fraction: number.1,
            name,
            marks: Marks::default(),
        };
        let holds = new();
        self.all.insert(id.clone(), Object { about, holds });
        Ok(id)
    }

    fn about(&mut self, id: &str) -> Result<&mut About, String> {
        let gone = format!("no {} {id}", self.kind);
        self.all.get_mut(id).map(|o| &mut o.about).ok_or(gone)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = check(name)?;
        let number = self.about(id)?.exact();
        self.free(&name, number, Some(id))?;
        self.about(id)?.name = name;
        Ok(())
    }

    pub fn renumber(&mut self, id: &str, to: &str) -> Result<(), String> {
        let to = self.parse_number(to)?;
        let name = self.about(id)?.name.clone();
        self.free(&name, to, Some(id))?;
        self.about(id)?.set_number(to);
        Ok(())
    }

    pub fn marks(&mut self, id: &str) -> Result<&mut Marks, String> {
        Ok(&mut self.about(id)?.marks)
    }

    /// This object alone.
    pub fn only(&self, id: &str) -> Self
    where
        T: Clone,
    {
        let all = self.all.get_key_value(id);
        Objects {
            kind: self.kind,
            made: self.made,
            all: all
                .map(|(id, o)| (id.clone(), o.clone()))
                .into_iter()
                .collect(),
        }
    }

    /// Those that `other` does not have like this.
    pub(crate) fn differing(&self, other: &Self) -> Self
    where
        T: Clone + PartialEq,
    {
        let all = self.all.iter();
        let all = all.filter(|(id, o)| other.all.get(*id) != Some(*o));
        Objects {
            kind: self.kind,
            made: self.made,
            all: all.map(|(id, o)| (id.clone(), o.clone())).collect(),
        }
    }

    /// Put back an object that was removed. If its number or name is taken, it
    /// gets another one.
    pub fn put(&mut self, id: &str, mut object: Object<T>) -> Result<(), String> {
        if self.all.contains_key(id) {
            return Err(format!(
                "{} {} is here already",
                self.kind, object.about.name
            ));
        }
        let mut others = self.all.values();
        if others.any(|o| o.about.exact() == object.about.exact()) {
            object.about.set_number(Number::integer(self.next_number()));
            if object.about.number > MAX_NUMBER {
                return Err(format!("numbers go to {MAX_NUMBER}"));
            }
        }
        let name = object.about.name.clone();
        let taken = |name: &str| {
            self.all
                .values()
                .any(|o| plain(&o.about.name) == plain(name))
        };
        let mut n = 2;
        while taken(&object.about.name) {
            let end = format!(" {n}");
            let room = MAX_NAME - end.chars().count();
            let start: String = name.chars().take(room).collect();
            object.about.name = start.trim_end().to_string() + &end;
            n += 1;
        }
        self.all.insert(id.to_string(), object);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Option<Object<T>> {
        self.all.remove(id)
    }
}
