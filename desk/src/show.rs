//! A show: cue lists, named groups, presets, effects, targets, variables, the
//! tempo and the patch in one file.
//!
//! A cue keeps the value of a preset as well as its name, so cues play without
//! looking presets up. Changing a preset rewrites the cues that use it.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::calendar;
use crate::canvas::{self, Page};
use crate::controls::{check_midi, Controls};
use crate::families::{self, Families};
use crate::hands::{Entry, Hand, Hands};
use crate::keys::{self, Keys, Line};
use crate::masters::{Exempt, Hold};
use crate::objects::{self, Marks, Objects, Register};
use crate::outside::Outside;
use crate::selection::NamedGroups;
use crate::snapshots::{self, Snapshot};
use crate::songs::{self, Song};
use crate::sound::{Follow, MAX_GAIN};
use crate::sun;
use crate::timeline::{self, Timeline};
use crate::tracks::Tracks;
use crate::trash::{Trash, What};
use calculation::{Step, Wrong};
use lumora_engine::cells;
use lumora_engine::cues::{self, CueList};
pub use lumora_engine::cues::{MAX_TEMPO, MIN_TEMPO};
use lumora_engine::effects::{self, DEFAULT_TEMPO, SPEED_MASTERS, VARIABLES};
use lumora_engine::library;
use lumora_engine::playback::{Key, Mix, Shape, NORMAL};
use lumora_engine::rig::{self, Units};
use lumora_engine::route::Routes;
use lumora_engine::wire::TempoSource;
use lumora_engine::wire::{Settings, MAIN};

/// The furthest that a unit hangs from the middle along an axis, in metres.
pub const FARTHEST_M: f64 = 1000.0;
/// The most that a unit is turned around an axis, in degrees.
pub const FULL_TURN: f64 = 360.0;

/// Where a unit hangs, in metres, and how it is turned, in degrees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub rx: f64,
    pub ry: f64,
    pub rz: f64,
}

/// For [`Show`]. [`Show::set_place`] lets in no number that differs from itself.
impl Eq for Place {}

impl Place {
    /// The place as a show keeps it, if its numbers can be right.
    fn checked(mut self) -> Result<Place, String> {
        let metres = [&mut self.x, &mut self.y, &mut self.z];
        let degrees = [&mut self.rx, &mut self.ry, &mut self.rz];
        let metres = metres.map(|v| (v, FARTHEST_M, "metres"));
        let degrees = degrees.map(|v| (v, FULL_TURN, "degrees"));
        for (v, most, unit) in metres.into_iter().chain(degrees) {
            // Also refuses what is not a number.
            if !(-most..=most).contains(v) {
                return Err(format!("{v} is not from -{most} to {most} {unit}"));
            }
            // -0 is the same place, and would read as another one in the file.
            *v += 0.0;
        }
        Ok(self)
    }
}

/// A point that lamps can be aimed at, in metres, measured as a [`Place`] is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// For [`Show`]. [`Show::set_target`] lets in no number that differs from itself.
impl Eq for Point {}

impl Point {
    /// The point as a show keeps it, with the limits of a [`Place`].
    fn checked(self) -> Result<Point, String> {
        let Point { x, y, z } = self;
        let place = Place {
            x,
            y,
            z,
            ..Place::default()
        };
        let Place { x, y, z, .. } = place.checked()?;
        Ok(Point { x, y, z })
    }
}

/// What a variable that is calculated from others says, such as
/// `min(wash, 2 * side) + 10`. It is like [`lumora_engine::formula`], but it
/// reads variables by name and all numbers are percent: a variable at 50 is the
/// number 50. Only the desk reads it, and the engine gets levels.
///
/// A name is the words between the signs, so it can have spaces, and one with a
/// sign in it cannot be read here. `min`, `max`, `abs` and `sqrt` are functions
/// only where `(` follows, and names elsewhere. Dividing by 0, the root of a
/// negative number and what is not a number give 0, and the result is kept in
/// 0 to 100.
mod calculation {
    const MOST_LETTERS: usize = 200;
    /// Parentheses, functions and minus signs inside each other.
    const DEEP: usize = 32;
    const SIGNS: &str = "+-*/(),=";

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(super) enum Step {
        Number(f64),
        Variable(u16),
        Add,
        Subtract,
        Multiply,
        Divide,
        Min,
        Max,
        Negate,
        Abs,
        Sqrt,
    }

    pub(super) enum Wrong {
        /// No variable has this name.
        Unknown(String),
        Text(String),
    }

    fn wrong<T>(why: impl Into<String>) -> Result<T, Wrong> {
        Err(Wrong::Text(why.into()))
    }

    /// Values first, and then what is done with them. `find` gives the number
    /// of the variable with a name.
    pub(super) fn read(text: &str, find: impl Fn(&str) -> Option<u16>) -> Result<Vec<Step>, Wrong> {
        if text.chars().count() > MOST_LETTERS {
            return wrong(format!("a calculation has at most {MOST_LETTERS} letters"));
        }
        let mut reader = Reader {
            words: words(text),
            at: 0,
            deep: 0,
            steps: Vec::new(),
            find,
        };
        reader.sum()?;
        match reader.peek() {
            Some(word) => wrong(format!("{word} is not expected there")),
            None => Ok(reader.steps),
        }
    }

    /// The level that comes out, 65535 being 100 %. `None` if `level` does not
    /// know one that is read.
    pub(super) fn value(steps: &[Step], mut level: impl FnMut(u16) -> Option<u16>) -> Option<u16> {
        let full = f64::from(u16::MAX);
        let mut stack: Vec<f64> = Vec::new();
        for &step in steps {
            let value = match step {
                Step::Number(n) => n,
                Step::Variable(n) => f64::from(level(n)?) * 100.0 / full,
                Step::Negate => -stack.pop()?,
                Step::Abs => stack.pop()?.abs(),
                Step::Sqrt => stack.pop()?.max(0.0).sqrt(),
                _ => {
                    let (b, a) = (stack.pop()?, stack.pop()?);
                    match step {
                        Step::Add => a + b,
                        Step::Subtract => a - b,
                        Step::Multiply => a * b,
                        Step::Min => a.min(b),
                        Step::Max => a.max(b),
                        _ if b == 0.0 => 0.0,
                        _ => a / b,
                    }
                }
            };
            // So that min and max do not pass over it.
            stack.push(if value.is_nan() { 0.0 } else { value });
        }
        Some((stack.pop()?.clamp(0.0, 100.0) * full / 100.0).round() as u16)
    }

    /// Signs, and what is between them with single spaces.
    fn words(text: &str) -> Vec<String> {
        let mut spaced = String::new();
        for c in text.chars() {
            match SIGNS.contains(c) {
                true => spaced.extend(['\n', c, '\n']),
                false => spaced.push(c),
            }
        }
        let parts = spaced.split('\n');
        let words = parts.map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "));
        words.filter(|w| !w.is_empty()).collect()
    }

    struct Reader<F> {
        words: Vec<String>,
        at: usize,
        deep: usize,
        steps: Vec<Step>,
        find: F,
    }

    impl<F: Fn(&str) -> Option<u16>> Reader<F> {
        fn peek(&self) -> Option<&str> {
            self.words.get(self.at).map(String::as_str)
        }

        /// The next word, if it is one of these.
        fn take(&mut self, of: &[&str]) -> Option<String> {
            let word = self.peek().filter(|w| of.contains(w))?.to_string();
            self.at += 1;
            Some(word)
        }

        fn need(&mut self, word: &str) -> Result<(), Wrong> {
            match (self.take(&[word]), self.peek()) {
                (Some(_), _) => Ok(()),
                (None, Some(other)) => wrong(format!("{word} is expected before {other}")),
                (None, None) => wrong(format!("{word} is missing at the end")),
            }
        }

        fn sum(&mut self) -> Result<(), Wrong> {
            self.product()?;
            while let Some(word) = self.take(&["+", "-"]) {
                self.product()?;
                self.steps.push(match word.as_str() {
                    "+" => Step::Add,
                    _ => Step::Subtract,
                });
            }
            Ok(())
        }

        fn product(&mut self) -> Result<(), Wrong> {
            self.value()?;
            while let Some(word) = self.take(&["*", "/"]) {
                self.value()?;
                self.steps.push(match word.as_str() {
                    "*" => Step::Multiply,
                    _ => Step::Divide,
                });
            }
            Ok(())
        }

        fn value(&mut self) -> Result<(), Wrong> {
            let Some(word) = self.peek().map(str::to_string) else {
                return wrong("something is missing at the end");
            };
            self.at += 1;
            // This calls itself.
            self.deep += 1;
            if self.deep > DEEP {
                return wrong("the calculation has too many parentheses or signs");
            }
            let called = self.peek() == Some("(");
            match word.as_str() {
                "-" => {
                    self.value()?;
                    self.steps.push(Step::Negate);
                }
                "(" => {
                    self.sum()?;
                    self.need(")")?;
                }
                "abs" | "sqrt" if called => {
                    self.need("(")?;
                    self.sum()?;
                    self.need(")")?;
                    self.steps.push(match word.as_str() {
                        "abs" => Step::Abs,
                        _ => Step::Sqrt,
                    });
                }
                "min" | "max" if called => {
                    self.need("(")?;
                    self.sum()?;
                    self.need(",")?;
                    self.sum()?;
                    self.need(")")?;
                    self.steps.push(match word.as_str() {
                        "min" => Step::Min,
                        _ => Step::Max,
                    });
                }
                sign if SIGNS.contains(sign) => {
                    return wrong(format!("{sign} is not expected there"));
                }
                // No name starts with a digit, but one can start with a point.
                number
                    if number
                        .strip_prefix('.')
                        .unwrap_or(number)
                        .starts_with(|c: char| c.is_ascii_digit()) =>
                {
                    let digits = number.strip_suffix('%').unwrap_or(number).trim_end();
                    let value = digits.parse::<f64>().ok().filter(|n| n.is_finite());
                    let Some(value) = value else {
                        return wrong(format!("{number} is not a number"));
                    };
                    self.steps.push(Step::Number(value));
                }
                name => {
                    let found = (self.find)(name);
                    let found = found.ok_or_else(|| Wrong::Unknown(name.to_string()))?;
                    self.steps.push(Step::Variable(found));
                }
            }
            self.deep -= 1;
            Ok(())
        }
    }
}

/// The variables of a show: their numbers and names. A level is not part of the
/// show, see [`crate::runner::Runner`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variables {
    /// The highest number that was given. None is given again, as what refers
    /// to a removed variable must not get another one.
    made: u16,
    names: BTreeMap<u16, String>,
    /// What is calculated from others, by number, as it was written.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    calculated: BTreeMap<u16, String>,
}

impl Variables {
    /// Do not give a number again that `other` has given. Undo does not take
    /// that back.
    pub(crate) fn keep_made(&mut self, other: &Variables) {
        self.made = self.made.max(other.made);
    }

    /// Whether one was ever made, so that something can refer to it.
    pub(crate) fn any_made(&self) -> bool {
        self.made > 0
    }

    /// Numbers and names, by number.
    pub fn iter(&self) -> impl Iterator<Item = (u16, &str)> {
        self.names.iter().map(|(n, name)| (*n, name.as_str()))
    }

    /// The number for a number or a name.
    pub fn find(&self, text: &str) -> Option<u16> {
        let number = text.trim().parse::<u16>().ok();
        let name = objects::plain(text);
        let mut all = self.iter();
        let found = all.find(|(n, other)| match number {
            Some(number) => *n == number,
            None => objects::plain(other) == name,
        });
        found.map(|(n, _)| n)
    }

    /// Make one with a name that no other has, and give its number.
    pub fn make(&mut self, name: &str) -> Result<u16, String> {
        let name = objects::check(name)?;
        if let Some(n) = self.find(&name) {
            return Err(format!("variable {n} has this name already"));
        }
        if self.made >= VARIABLES {
            return Err(format!(
                "a show can make {VARIABLES} variables, and a number is not used again"
            ));
        }
        self.made += 1;
        self.names.insert(self.made, name);
        Ok(self.made)
    }

    /// Remove one, and give its name. One that others are calculated from
    /// stays.
    pub fn remove(&mut self, number: u16) -> Result<String, String> {
        let gone = || format!("no variable {number}");
        let name = self.names.get(&number).ok_or_else(gone)?;
        let reader = self.calculated.keys().find(|&&n| {
            let steps = self.steps_of(n);
            steps.contains(&Step::Variable(number))
        });
        if let Some(reader) = reader {
            let reader = &self.names[reader];
            return Err(format!(
                "{reader} is calculated from {name}. Remove {reader} or change its calculation first"
            ));
        }
        self.calculated.remove(&number);
        self.names.remove(&number).ok_or_else(gone)
    }

    /// The expression of one that is calculated.
    pub fn calculation(&self, number: u16) -> Option<&str> {
        self.calculated.get(&number).map(String::as_str)
    }

    /// Say that the variable `name` is calculated from others, which is made
    /// if there is none. Gives its number.
    pub fn calculate(&mut self, name: &str, expression: &str) -> Result<u16, String> {
        let text = expression.split_whitespace().collect::<Vec<_>>().join(" ");
        let own = self.find(name);
        let steps = self.read(&text).map_err(|e| match e {
            Wrong::Unknown(other) if objects::plain(&other) == objects::plain(name) => {
                format!("{name} cannot be calculated from itself")
            }
            Wrong::Unknown(other) => format!("no variable {other}"),
            Wrong::Text(e) => e,
        })?;
        if let Some(own) = own {
            let mut seen = BTreeSet::new();
            for step in &steps {
                let Step::Variable(n) = *step else {
                    continue;
                };
                if self.reads(n, own, &mut seen) {
                    let (a, b) = (&self.names[&own], &self.names[&n]);
                    return Err(match n == own {
                        true => format!("{a} cannot be calculated from itself"),
                        false => {
                            format!("{b} is calculated from {a}, so this would go in a circle")
                        }
                    });
                }
            }
        }
        let number = match own {
            Some(number) => number,
            None => self.make(name)?,
        };
        self.calculated.insert(number, text);
        Ok(number)
    }

    /// The level of each calculated variable, from the levels `has` of all
    /// from number 1. `None` if it reads one whose level is not known.
    pub(crate) fn levels(&self, has: &[Option<u16>]) -> BTreeMap<u16, Option<u16>> {
        let mut done = BTreeMap::new();
        for &number in self.calculated.keys() {
            self.level(number, has, &mut done);
        }
        done
    }

    fn level(
        &self,
        number: u16,
        has: &[Option<u16>],
        done: &mut BTreeMap<u16, Option<u16>>,
    ) -> Option<u16> {
        if !self.calculated.contains_key(&number) {
            return has[usize::from(number - 1)];
        }
        if let Some(&level) = done.get(&number) {
            return level;
        }
        // Loading and `calculate` see to it that there is no circle.
        let level = calculation::value(&self.steps_of(number), |n| self.level(n, has, done));
        done.insert(number, level);
        level
    }

    fn read(&self, text: &str) -> Result<Vec<Step>, Wrong> {
        calculation::read(text, |name| {
            let name = objects::plain(name);
            let mut all = self.iter();
            let found = all.find(|(_, other)| objects::plain(other) == name);
            found.map(|(n, _)| n)
        })
    }

    /// Nothing for one that is not calculated.
    fn steps_of(&self, number: u16) -> Vec<Step> {
        let text = self.calculated.get(&number);
        text.and_then(|t| self.read(t).ok()).unwrap_or_default()
    }

    /// Whether `from` is `target`, or is calculated from it, also through
    /// others.
    fn reads(&self, from: u16, target: u16, seen: &mut BTreeSet<u16>) -> bool {
        from == target
            || seen.insert(from)
                && self
                    .steps_of(from)
                    .iter()
                    .any(|step| matches!(*step, Step::Variable(n) if self.reads(n, target, seen)))
    }

    /// Whether they could have been made with the methods here.
    fn check(&self) -> Result<(), String> {
        let mut same = BTreeSet::new();
        for (n, name) in &self.names {
            let own = objects::check(name)? == *name && same.insert(objects::plain(name));
            if !own || !(1..=self.made).contains(n) {
                return Err(format!("variable {n} has a wrong name or number"));
            }
        }
        if self.made > VARIABLES {
            return Err(format!("there are at most {VARIABLES}"));
        }
        for (&n, text) in &self.calculated {
            let wrong = |why: &str| Err(format!("the calculation of variable {n} {why}"));
            if !self.names.contains_key(&n) {
                return wrong("has no variable");
            }
            let Ok(steps) = self.read(text) else {
                return wrong("cannot be read");
            };
            let mut seen = BTreeSet::new();
            let circle = steps
                .iter()
                .any(|step| matches!(*step, Step::Variable(m) if self.reads(m, n, &mut seen)));
            if circle {
                return wrong("goes in a circle");
            }
        }
        Ok(())
    }
}

/// What a preset holds for one attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Level {
    /// The same value for every unit, also those it was not made with.
    All(u16),
    /// A value per unit id.
    Each(BTreeMap<String, u16>),
}

impl Level {
    pub fn get(&self, unit: &str) -> Option<u16> {
        match self {
            Level::All(v) => Some(*v),
            Level::Each(m) => m.get(unit).copied(),
        }
    }
}

/// Attribute name to level.
pub type Preset = BTreeMap<String, Level>;

/// Where a level is in an effect: the part, the index of the action or step, and
/// the attribute. The parts are [`IN_ACTION`], [`IN_ON`] and [`IN_OFF`].
pub(crate) type Slot = (u8, usize, String);
const IN_ACTION: u8 = 0;
const IN_ON: u8 = 1;
const IN_OFF: u8 = 2;

/// In the JSON of an effect, `{"Preset": id}` in place of a level.
const PRESET: &str = "Preset";

/// What an effect of the show holds: the effect as the engine has it, apart from
/// the levels that are presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    /// What the engine and the cues know it by. Never used again.
    engine_number: u16,
    /// Where a level is a preset, this has [`library::Level::Background`].
    effect: library::Effect,
    /// The id of the preset for each such level.
    presets: BTreeMap<Slot, String>,
}

/// The levels of the actions and of the states of the steps.
fn levels_mut(
    effect: &mut library::Effect,
) -> Vec<(u8, usize, &mut BTreeMap<String, library::Level>)> {
    match &mut effect.kind {
        library::Kind::Absolute(actions) => {
            let all = actions.iter_mut().enumerate();
            all.map(|(i, a)| (IN_ACTION, i, &mut a.levels)).collect()
        }
        library::Kind::Step(steps) => {
            let all = steps.steps.iter_mut().enumerate();
            all.flat_map(|(i, s)| [(IN_ON, i, &mut s.on), (IN_OFF, i, &mut s.off)])
                .collect()
        }
        library::Kind::Frames(frames) => {
            let all = frames.iter_mut().enumerate();
            all.map(|(i, f)| (IN_ACTION, i, &mut f.levels)).collect()
        }
        library::Kind::Relative(_) | library::Kind::Random(_) => Vec::new(),
    }
}

/// Take `{"Preset": id}` out of the levels in the JSON of an effect.
fn take_presets(value: &mut Value) -> Result<BTreeMap<Slot, String>, String> {
    let mut found = BTreeMap::new();
    let mut take = |part, at, levels: Option<&mut Value>| {
        let levels = levels.and_then(Value::as_object_mut);
        for (attribute, level) in levels.into_iter().flatten() {
            let Some(preset) = level.get(PRESET) else {
                continue;
            };
            let alone = level.as_object().is_some_and(|l| l.len() == 1);
            let id = preset.as_str().filter(|_| alone);
            let id = id.ok_or("a preset level is {\"Preset\": ID}")?;
            found.insert((part, at, attribute.clone()), id.to_string());
            *level = json!("Background");
        }
        Ok::<(), String>(())
    };
    let Some(kind) = value.get_mut("kind") else {
        return Ok(found);
    };
    if let Some(actions) = kind.get_mut("Absolute").and_then(Value::as_array_mut) {
        for (i, action) in actions.iter_mut().enumerate() {
            take(IN_ACTION, i, action.get_mut("levels"))?;
        }
    }
    let steps = kind.get_mut("Step").and_then(|s| s.get_mut("steps"));
    if let Some(steps) = steps.and_then(Value::as_array_mut) {
        for (i, step) in steps.iter_mut().enumerate() {
            take(IN_ON, i, step.get_mut("on"))?;
            take(IN_OFF, i, step.get_mut("off"))?;
        }
    }
    Ok(found)
}

/// Whether all that is in `given` is in `read` too. The engine skips what it does
/// not know, which would be lost at the next save.
fn all_read(given: &Value, read: &Value) -> bool {
    match (given, read) {
        (Value::Object(a), Value::Object(b)) => a
            .iter()
            .all(|(k, v)| b.get(k).is_some_and(|w| all_read(v, w))),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(v, w)| all_read(v, w))
        }
        _ => true,
    }
}

/// How many levels and steps are for single units, as [`library::check`] counts.
pub(crate) fn unit_levels(effect: &library::Effect) -> usize {
    let of = |levels: &BTreeMap<String, library::Level>| {
        let units = levels.values().map(|level| match level {
            library::Level::Units(units) => units.len(),
            _ => 0,
        });
        units.sum::<usize>()
    };
    match &effect.kind {
        library::Kind::Absolute(actions) => actions.iter().map(|a| of(&a.levels)).sum(),
        library::Kind::Step(steps) => {
            let steps = steps.steps.iter();
            steps.map(|s| s.units.len() + of(&s.on) + of(&s.off)).sum()
        }
        library::Kind::Frames(frames) => frames.iter().map(|f| of(&f.levels)).sum(),
        library::Kind::Relative(_) | library::Kind::Random(_) => 0,
    }
}

/// Take out of a level the units and cells that do not stay.
pub(crate) fn retain_level(level: &mut library::Level, stays: impl Fn(&String) -> bool) {
    if let library::Level::Units(units) = level {
        if !units.keys().all(&stays) {
            Arc::make_mut(units).retain(|unit, _| stays(unit));
        }
    }
}

impl Stored {
    /// Without what presets add, see [`unit_levels`].
    pub(crate) fn unit_levels(&self) -> usize {
        unit_levels(&self.effect)
    }

    /// Whether it can be played is for [`Show::check_effects`].
    fn parse(engine_number: u16, value: &Value) -> Result<Stored, String> {
        let mut value = value.clone();
        let presets = take_presets(&mut value)?;
        let effect = library::Effect::deserialize(&value).map_err(|e| e.to_string())?;
        let read = serde_json::to_value(&effect).map_err(|e| e.to_string())?;
        if !all_read(&value, &read) {
            return Err("it has something that is not known".into());
        }
        Ok(Stored {
            engine_number,
            effect,
            presets,
        })
    }

    pub fn engine_number(&self) -> u16 {
        self.engine_number
    }

    /// The effect, without the levels that are presets.
    pub(crate) fn effect(&self) -> &library::Effect {
        &self.effect
    }

    /// The effect as it is in the file and for a page.
    pub fn json(&self) -> Value {
        let mut value = json!(self.effect);
        for ((part, at, attribute), id) in &self.presets {
            let kind = &mut value["kind"];
            let levels = match *part {
                IN_ACTION => &mut kind["Absolute"][*at]["levels"],
                IN_ON => &mut kind["Step"]["steps"][*at]["on"],
                _ => &mut kind["Step"]["steps"][*at]["off"],
            };
            levels[attribute] = json!({ PRESET: id });
        }
        value
    }

    /// The ids of the presets that are levels.
    pub fn presets(&self) -> impl Iterator<Item = &String> {
        self.presets.values()
    }

    /// The effect as the engine plays it, with `of` a preset and an attribute in
    /// place of each preset.
    pub(crate) fn resolve(
        &self,
        mut of: impl FnMut(&str, &str) -> library::Level,
    ) -> library::Effect {
        let mut effect = self.effect.clone();
        for (part, at, levels) in levels_mut(&mut effect) {
            for (attribute, level) in levels {
                if let Some(id) = self.presets.get(&(part, at, attribute.clone())) {
                    *level = of(id, attribute);
                }
            }
        }
        effect
    }

    /// Put levels in place of a preset, and give what was changed.
    pub(crate) fn let_go(
        &mut self,
        preset: &str,
        mut of: impl FnMut(&str) -> library::Level,
    ) -> Vec<(Slot, library::Level)> {
        let mut changed = Vec::new();
        for (part, at, levels) in levels_mut(&mut self.effect) {
            for (attribute, level) in levels {
                let slot = (part, at, attribute.clone());
                if self.presets.get(&slot).is_some_and(|id| id == preset) {
                    *level = of(attribute);
                    changed.push((slot, level.clone()));
                }
            }
        }
        for (slot, _) in &changed {
            self.presets.remove(slot);
        }
        changed
    }

    /// Make a level the preset again, if it still is what [`Stored::let_go`] put.
    pub(crate) fn take_again(&mut self, preset: &str, slot: &Slot, was: &library::Level) {
        for (part, at, levels) in levels_mut(&mut self.effect) {
            if (part, at) != (slot.0, slot.1) || self.presets.contains_key(slot) {
                continue;
            }
            if let Some(level) = levels.get_mut(&slot.2).filter(|l| *l == was) {
                *level = library::Level::Background;
                self.presets.insert(slot.clone(), preset.to_string());
            }
        }
    }

    /// Take out of the steps and levels the units and cells that do not stay.
    pub(crate) fn retain_units(&mut self, stays: impl Fn(&String) -> bool) {
        if let library::Kind::Step(steps) = &mut self.effect.kind {
            for step in &mut steps.steps {
                step.units.retain(&stays);
            }
        }
        for (_, _, levels) in levels_mut(&mut self.effect) {
            for level in levels.values_mut() {
                retain_level(level, &stays);
            }
        }
    }
}

/// The highest number that was given. It is not a change of the show, so two
/// shows that differ only in it are the same, and Undo leaves a show saved.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Given(pub u16);

impl PartialEq for Given {
    fn eq(&self, _: &Given) -> bool {
        true
    }
}

impl Eq for Given {}

/// An effect in a file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectPart {
    engine_number: u16,
    effect: Value,
}

/// Which lamps a preset is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresetType {
    Selective,
    Global,
    Universal,
    /// What a preset is when nothing is said, so it is never in the file.
    #[default]
    #[serde(skip)]
    ColourFamily,
}

/// Values that are not for one unit, by attribute. As in a [`Preset`], `cyan`
/// is for all cells and `cyan.3` for cell 3.
pub type Shared = BTreeMap<String, u16>;

/// The shared values of a preset that is recorded in layers. The values that the
/// [`Preset`] holds per unit are its selective ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Layers {
    /// By the name of the type, as the patch has it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub types: BTreeMap<String, Shared>,
    /// By the name of the family, see [`families::of`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub families: BTreeMap<String, Shared>,
    #[serde(skip_serializing_if = "Shared::is_empty")]
    pub universal: Shared,
}

impl Layers {
    /// What a unit can take from, the narrowest first. `kind` is its type.
    fn of<'a>(&'a self, kind: &str, family: Option<&str>) -> impl Iterator<Item = &'a Shared> {
        let family = family.and_then(|f| self.families.get(f));
        let narrow = self.types.get(kind).into_iter().chain(family);
        narrow.chain([&self.universal])
    }

    /// What a unit of this type and family takes for an attribute. A narrower
    /// layer wins, also with what it has for all cells over a cell of a wider one.
    pub fn value(&self, kind: &str, family: Option<&str>, attribute: &str) -> Option<u16> {
        let mut layers = self.of(kind, family);
        layers.find_map(|values| for_cell(attribute, |name| values.get(name).copied()))
    }

    /// The attributes that such a unit can take something for.
    pub fn names<'a>(
        &'a self,
        kind: &str,
        family: Option<&str>,
    ) -> impl Iterator<Item = &'a String> {
        self.of(kind, family).flat_map(Shared::keys)
    }

    /// The attributes of all shared values.
    pub fn all_names(&self) -> impl Iterator<Item = &String> {
        let narrow = self.types.values().chain(self.families.values());
        narrow.chain([&self.universal]).flat_map(Shared::keys)
    }
}

/// A cell without a value of its own has the one that is for all cells.
fn for_cell(attribute: &str, value: impl Fn(&str) -> Option<u16>) -> Option<u16> {
    value(attribute).or_else(|| match cells::plain(attribute) {
        (name, Some(_)) => value(&name),
        _ => None,
    })
}

/// What a preset without layers has for a unit or cell.
pub fn preset_value(preset: &Preset, (unit, attribute): &Key) -> Option<u16> {
    for_cell(attribute, |name| preset.get(name)?.get(unit))
}

/// What a unit or cell has for itself in a preset that is recorded in layers.
pub fn own_value(preset: &Preset, (unit, attribute): &Key) -> Option<u16> {
    for_cell(attribute, |name| match preset.get(name)? {
        Level::Each(each) => each.get(unit).copied(),
        Level::All(_) => None,
    })
}

/// The value for all units that a preset had before it got layers. A unit takes
/// it only if no layer has something for it.
pub fn common_value(preset: &Preset, (_, attribute): &Key) -> Option<u16> {
    for_cell(attribute, |name| match preset.get(name)? {
        Level::All(v) => Some(*v),
        Level::Each(_) => None,
    })
}

/// Whether a unit without a value of its own may take one from another unit, or
/// from a shared layer.
fn may_take(preset: &Preset, layers: Option<&Layers>, key: &Key) -> bool {
    let name = effects::split(&key.1).map_or(key.1.as_str(), |(a, _)| a);
    let plain = cells::plain(&key.1).0;
    let is = |n: &String| *n == key.1 || *n == plain;
    let held = preset.contains_key(&key.1) || preset.contains_key(&plain);
    let held = held || layers.is_some_and(|l| l.all_names().any(is));
    let own = match layers {
        Some(_) => own_value(preset, key),
        None => preset_value(preset, key),
    };
    held && !effects::is_position(name) && own.is_none()
}

/// Take new values into a preset. Attributes that are not mentioned stay.
///
/// Position belongs to each unit, so pan and tilt are always kept per unit. For
/// other attributes one common value applies to every unit; `units` is the
/// whole rig, needed when a common value is split up.
pub fn merge(preset: &mut Preset, values: &BTreeMap<Key, u16>, units: &[String]) {
    let mut new: BTreeMap<&String, BTreeMap<String, u16>> = BTreeMap::new();
    for ((unit, attribute), &v) in values {
        new.entry(attribute).or_default().insert(unit.clone(), v);
    }
    for (attribute, each) in new {
        let position = effects::is_position(attribute);
        let distinct: BTreeSet<u16> = each.values().copied().collect();
        let common = match distinct.first() {
            Some(&v) if distinct.len() == 1 && !position => Some(v),
            _ => None,
        };
        let level = match (preset.remove(attribute), common) {
            (None | Some(Level::All(_)), Some(v)) => Level::All(v),
            (None, None) => Level::Each(each),
            (Some(old), _) => {
                let mut merged = match old {
                    Level::Each(m) => m,
                    Level::All(v) => units.iter().map(|u| (u.clone(), v)).collect(),
                };
                merged.extend(each);
                Level::Each(merged)
            }
        };
        preset.insert(attribute.clone(), level);
    }
}

/// The most points in a curve.
pub const MAX_POINTS: usize = 20;
/// Curves that are always there.
pub const CURVES: [&str; 5] = ["linear", "slow", "fast", "smooth", "full"];

fn ready_made(name: &str) -> Option<Shape> {
    let of: fn(f64) -> f64 = match name {
        "linear" => return Some(straight()),
        // Whatever the fader does.
        "full" => return Some(Shape(vec![(0, u16::MAX)])),
        "slow" => |x| x * x,
        "fast" => |x| 1.0 - (1.0 - x) * (1.0 - x),
        "smooth" => |x| x * x * (3.0 - 2.0 * x),
        _ => return None,
    };
    let point = |i: u16| {
        let x = f64::from(i) / 32.0;
        let to = |v: f64| (v * f64::from(u16::MAX)).round() as u16;
        (to(x), to(of(x)))
    };
    Some(Shape((0..=32).map(point).collect()))
}

fn straight() -> Shape {
    Shape(vec![(0, 0), (u16::MAX, u16::MAX)])
}

/// Whether it can be one that people have made.
pub fn is_curve(shape: &Shape) -> bool {
    let rises = shape.0.windows(2).all(|p| p[0].0 < p[1].0);
    (2..=MAX_POINTS).contains(&shape.0.len()) && rises
}

/// A cue list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    /// What people call it by. The key in [`Show::lists`] is its id.
    pub number: u64,
    pub marks: Marks,
    pub name: Option<String>,
    /// 1 to 9. Lists with a higher one win, whatever is started last.
    pub priority: u8,
    /// Those of attributes, of [`cues::GROUPS`] and of [`Show::features`] that have
    /// another one.
    pub priorities: BTreeMap<String, u8>,
    /// How its dimmers go together with those of other lists.
    pub mix: Mix,
    /// Whether a change in a cue leaves the cues after it as they are, unless
    /// something else is said.
    pub cue_only: bool,
    /// How long its light fades in when it starts. Without it, as the cue says.
    pub fade_us: Option<i64>,
    /// The curves by which its fader moves parts of the values, by what the part is
    /// called. The dimmers are straight if they have none, and the rest stays.
    pub faders: BTreeMap<String, String>,
    /// How long its light takes to fade out. Without it, as cues without a time.
    pub release_us: Option<i64>,
    pub cues: CueList,
    /// Those of its cues that have any, by id.
    pub cue_marks: BTreeMap<String, Marks>,
    /// Ids of cues that were deleted. They are not used again.
    pub gone: BTreeSet<String>,
}

/// A day.
pub const LONGEST_US: i64 = 86_400_000_000;
pub const PRIORITIES: RangeInclusive<u8> = 1..=9;

impl List {
    pub fn new(number: u64) -> List {
        List {
            number,
            marks: Marks::default(),
            cue_marks: BTreeMap::new(),
            gone: BTreeSet::new(),
            name: None,
            priority: NORMAL,
            priorities: BTreeMap::new(),
            mix: Mix::Latest,
            cue_only: false,
            fade_us: None,
            faders: BTreeMap::new(),
            release_us: None,
            cues: CueList::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Show {
    /// By id, which is the number it was made with, if that was free. The engine
    /// and what is on the canvas know a list by its id. [`MAIN`] is always there.
    pub lists: BTreeMap<u64, List>,
    /// Ids of lists that were deleted. They are not used again.
    pub lists_gone: BTreeSet<u64>,
    /// Ids of units and cells, in order.
    pub groups: Objects<Vec<String>>,
    /// Cues point to a preset by its id.
    pub presets: Objects<Preset>,
    pub palettes: crate::palettes::Pools,
    pub palette_links: crate::palettes::Links,
    pub group_recipes: crate::recipes::Recipes,
    /// By the id of the preset, for those that are not [`PresetType::ColourFamily`].
    /// Changed with [`Show::set_preset_type`].
    pub(crate) preset_types: BTreeMap<String, PresetType>,
    /// By the id of the preset, for those that are recorded in layers. Changed
    /// with [`Show::set_preset_shared`].
    pub(crate) preset_shared: BTreeMap<String, Layers>,
    /// Changed with [`Show::set_effect`]. Their levels can point to a preset by
    /// its id.
    pub effects: Objects<Stored>,
    /// The highest number that the engine knew an effect by. Cues have these
    /// numbers, so none is given again, and Undo does not take that back.
    pub(crate) engine_numbers: Given,
    /// Groups of attributes that people have made, by name. An attribute is in no
    /// more than one.
    pub features: BTreeMap<String, BTreeSet<String>>,
    /// The families of types of lamps, as far as the show says. See
    /// [`families::of`] for the family that a type has.
    pub families: Families,
    /// Curves for faders that people have made, by name.
    pub curves: BTreeMap<String, Shape>,
    /// All but the grand master.
    pub masters: Objects<Hold>,
    pub exempt: Exempt,
    /// Commands that run together.
    pub macros: Objects<Vec<Line>>,
    /// Which cue lists were on, to go back to.
    pub snapshots: Objects<Snapshot>,
    /// The setlist, in order.
    pub songs: Vec<Song>,
    /// The entries of the calendar. Put in and changed with
    /// [`Show::set_calendar_entry`].
    pub calendar: Objects<calendar::Entry>,
    /// Where on earth the show is, for the times of the sun. Changed with
    /// [`Show::set_calendar_place`].
    pub(crate) calendar_place: Option<sun::Place>,
    /// The one switch of the calendar. It is on unless this is set.
    pub calendar_off: bool,
    /// The outside calendar, see [`crate::outside`].
    pub outside: Outside,
    /// Put in and changed with [`Show::set_timeline`].
    pub timelines: Objects<Timeline>,
    /// The timecode tracks, see [`crate::tracks`].
    pub timecode: Tracks,
    /// The tempo to start with, in hundredths of a beat per minute. That of
    /// speed master 1.
    pub tempo: u16,
    /// By number, the speed masters that the show says something about.
    pub(crate) speeds: BTreeMap<u16, Speed>,
    /// `None` until the patch is changed: the show uses the rig it is opened with.
    pub patch: Option<Units>,
    /// By the id of the unit, for those that have been given a place. Changed
    /// with [`Show::set_place`].
    pub(crate) places: BTreeMap<String, Place>,
    /// Named points to aim at. Put in and moved with [`Show::set_target`].
    pub targets: Objects<Point>,
    /// Levels that effects and others can go by.
    pub variables: Variables,
    /// Where the universes go.
    pub outputs: Routes,
    /// The canvas. Empty until it is changed. [`crate::runner::Runner`] has the
    /// pages of the show that is open, so that undo leaves them alone.
    pub pages: Vec<Page>,
    /// What was set in the parts of plugins, by plugin. As with the pages, the
    /// runner has those of the show that is open.
    pub plugins: BTreeMap<String, Settings>,
    /// As with the pages, the editor has those of the show that is open.
    pub hands: Hands,
    /// What keys of the keyboard do.
    pub keys: Keys,
    /// What MIDI and OSC inputs do.
    pub controls: Controls,
    /// The names of the MIDI inputs that are used, see
    /// [`crate::midi::Input::label`].
    pub midi: BTreeSet<String>,
    /// The MIDI input whose clock is the tempo source `midi`, by its label.
    pub midi_clock: Option<String>,
    /// The sound input whose beat is the tempo source `sound`, by its label,
    /// see [`crate::sound::Input::label`].
    pub sound_input: Option<String>,
    /// The variable that follows the level of that input.
    pub sound_follow: Option<Follow>,
    /// What was deleted and can be brought back.
    pub deleted: Trash,
}

/// Whether this can be the label of a sound input.
pub fn check_sound_input(name: &str) -> Result<(), String> {
    // With the number of one that has the same name as others.
    let most = crate::sound::MAX_NAME + " (64) channel 64".len();
    let long = name.chars().count() > most;
    match name.is_empty() || name == "off" || long || name.chars().any(char::is_control) {
        true => Err(format!("{name:?} is not the name of a sound input")),
        false => Ok(()),
    }
}

/// What a show keeps of a speed master.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speed {
    pub name: Option<String>,
    /// The tempo to start with. Speed master 1 has its own in [`Show::tempo`],
    /// and this stays as it is.
    pub(crate) tempo: u16,
    pub source: TempoSource,
}

impl Default for Speed {
    fn default() -> Speed {
        Speed {
            name: None,
            tempo: DEFAULT_TEMPO,
            source: TempoSource::Hand,
        }
    }
}

impl Speed {
    fn json(&self) -> Value {
        let mut out = Map::new();
        if let Some(name) = &self.name {
            out.insert("name".into(), json!(name));
        }
        if self.tempo != DEFAULT_TEMPO {
            out.insert("tempo".into(), json!(self.tempo));
        }
        if self.source != TempoSource::Hand {
            out.insert("source".into(), json!(self.source.to_string()));
        }
        Value::Object(out)
    }
}

/// As the file has it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpeedPart {
    name: Option<String>,
    tempo: Option<u16>,
    source: Option<String>,
}

/// The number of a speed master.
pub fn speed_number(word: &str) -> Result<u16, String> {
    let number = word.parse().ok();
    let number = number.filter(|n| (1..=SPEED_MASTERS).contains(&usize::from(*n)));
    number.ok_or_else(|| format!("there are speed masters 1 to {SPEED_MASTERS}"))
}

/// The source that a word names.
pub fn tempo_source(word: &str) -> Option<TempoSource> {
    use TempoSource::{Hand, Link, Midi, Sound};
    let all = [Hand, Midi, Link, Sound];
    all.into_iter().find(|s| s.to_string() == word)
}

fn load_speeds(value: &Value) -> Result<BTreeMap<u16, Speed>, String> {
    let parts = BTreeMap::<String, SpeedPart>::deserialize(value);
    let mut out = BTreeMap::new();
    for (number, part) in parts.map_err(|e| e.to_string())? {
        let number = speed_number(&number)?;
        let tempo = part.tempo.unwrap_or(DEFAULT_TEMPO);
        // Speed master 1 has its tempo in `tempo`.
        if !(MIN_TEMPO..=MAX_TEMPO).contains(&tempo) || number == 1 && part.tempo.is_some() {
            return Err(format!("wrong tempo of speed master {number}"));
        }
        let source = match &part.source {
            None => TempoSource::Hand,
            Some(word) => tempo_source(word).ok_or_else(|| format!("no source {word}"))?,
        };
        if let Some(name) = &part.name {
            crate::editor::check_name(name)?;
        }
        let speed = Speed {
            name: part.name.filter(|n| !n.is_empty()),
            tempo,
            source,
        };
        if speed != Speed::default() {
            out.insert(number, speed);
        }
    }
    Ok(out)
}

impl Default for Show {
    fn default() -> Show {
        Show {
            lists: BTreeMap::from([(MAIN, List::new(MAIN))]),
            lists_gone: BTreeSet::new(),
            groups: Objects::new("group"),
            presets: Objects::new("preset"),
            preset_types: BTreeMap::new(),
            preset_shared: BTreeMap::new(),
            palettes: crate::palettes::Pools::default(),
            palette_links: BTreeMap::new(),
            group_recipes: crate::recipes::Recipes::default(),
            effects: Objects::new("effect"),
            engine_numbers: Given::default(),
            features: BTreeMap::new(),
            families: Families::new(),
            curves: BTreeMap::new(),
            masters: Objects::new("master"),
            exempt: Exempt::default(),
            macros: Objects::new("macro"),
            snapshots: Objects::new("snapshot"),
            songs: Vec::new(),
            calendar: Objects::new("entry"),
            calendar_place: None,
            calendar_off: false,
            outside: Outside::default(),
            timelines: Objects::new("timeline"),
            timecode: Tracks::default(),
            tempo: DEFAULT_TEMPO,
            speeds: BTreeMap::new(),
            patch: None,
            places: BTreeMap::new(),
            targets: Objects::new("target"),
            variables: Variables::default(),
            outputs: Routes::default(),
            pages: Vec::new(),
            plugins: BTreeMap::new(),
            hands: Hands::default(),
            keys: Keys::default(),
            controls: Controls::default(),
            midi: BTreeSet::new(),
            midi_clock: None,
            sound_input: None,
            sound_follow: None,
            deleted: Trash::default(),
        }
    }
}

impl Show {
    pub fn speed(&self, number: u16) -> Speed {
        self.speeds.get(&number).cloned().unwrap_or_default()
    }

    pub(crate) fn set_speed(&mut self, number: u16, speed: Speed) {
        match speed == Speed::default() {
            true => self.speeds.remove(&number),
            false => self.speeds.insert(number, speed),
        };
    }

    /// The tempo that a speed master starts with.
    pub fn speed_tempo(&self, number: u16) -> u16 {
        match number {
            1 => self.tempo,
            number => self.speed(number).tempo,
        }
    }

    pub(crate) fn set_speed_tempo(&mut self, number: u16, tempo: u16) {
        match number {
            1 => self.tempo = tempo,
            number => {
                let speed = self.speed(number);
                self.set_speed(number, Speed { tempo, ..speed });
            }
        }
    }

    /// Take the tempos of speed masters 2 and up from another show, as Undo and
    /// Redo leave them alone.
    pub(crate) fn keep_speed_tempos(&mut self, other: &Show) {
        for number in 2..=SPEED_MASTERS as u16 {
            self.set_speed_tempo(number, other.speed_tempo(number));
        }
    }

    pub fn main(&mut self) -> &mut List {
        self.lists.entry(MAIN).or_insert_with(|| List::new(MAIN))
    }

    /// The type of the preset with this id.
    pub fn preset_type(&self, id: &str) -> PresetType {
        self.preset_types.get(id).copied().unwrap_or_default()
    }

    /// Say what type the preset with this id is.
    pub fn set_preset_type(&mut self, id: &str, to: PresetType) -> Result<(), String> {
        if self.presets.get(id).is_none() {
            return Err(format!("no preset {id}"));
        }
        match to {
            PresetType::ColourFamily => self.preset_types.remove(id),
            to => self.preset_types.insert(id.to_string(), to),
        };
        Ok(())
    }

    /// The shared values of the preset with this id. `None` if it is from before
    /// layers, which an empty [`Layers`] is not.
    pub fn preset_shared(&self, id: &str) -> Option<&Layers> {
        self.preset_shared.get(id)
    }

    /// Give the preset with this id these shared values, or with `None` make it
    /// one without layers. Position belongs to each unit, so it is refused.
    pub fn set_preset_shared(&mut self, id: &str, to: Option<Layers>) -> Result<(), String> {
        if self.presets.get(id).is_none() {
            return Err(format!("no preset {id}"));
        }
        let Some(mut layers) = to else {
            self.preset_shared.remove(id);
            return Ok(());
        };
        if !layers.families.keys().all(|n| families::fits(n)) {
            return Err("a family name is empty, too long or off".into());
        }
        // Also what an effect does with it, as for `may_take`.
        let position =
            |a: &&String| effects::is_position(effects::split(a).map_or(a, |(name, _)| name));
        let all = layers.types.values().chain(layers.families.values());
        let mut names = all.chain([&layers.universal]).flat_map(Shared::keys);
        let found = names.find(position).cloned();
        drop(names);
        if let Some(a) = found {
            return Err(format!("{a} belongs to each unit and cannot be shared"));
        }
        layers.types.retain(|_, values| !values.is_empty());
        layers.families.retain(|_, values| !values.is_empty());
        self.preset_shared.insert(id.to_string(), layers);
        Ok(())
    }

    /// Do not give a number again that `other` has given.
    pub(crate) fn keep_engine_numbers(&mut self, other: &Show) {
        self.engine_numbers.0 = self.engine_numbers.0.max(other.engine_numbers.0);
    }

    /// Save the effect for `NAME`, `NUMBER` or `NUMBER NAME`, or change the one
    /// that is there, and give its id. `effect` is as the engine has it, where a
    /// level can also be `{"Preset": id}`. Nothing changes if it is refused.
    pub fn set_effect(&mut self, text: &str, effect: &Value) -> Result<String, String> {
        let mut new = Stored::parse(0, effect)?;
        if let Some(id) = new.presets().find(|id| self.presets.get(id).is_none()) {
            return Err(format!("there is no preset {id}"));
        }
        let mut next = Show {
            effects: self.effects.clone(),
            ..Show::default()
        };
        let before = next.effects.ids();
        let id = next.effects.make_with(text, || new.clone())?;
        let mut made = self.engine_numbers.0;
        new.engine_number = match before.contains(&id) {
            true => next.effects.get(&id).map_or(0, |e| e.holds.engine_number),
            false => {
                made = made.checked_add(1).ok_or_else(|| {
                    format!(
                        "a show can make {} effects, and a number is not used again",
                        u16::MAX
                    )
                })?;
                made
            }
        };
        next.effects.get_mut(&id).ok_or("the effect is gone")?.holds = new;
        next.check_effects()?;
        self.effects = next.effects;
        self.engine_numbers.0 = made;
        Ok(id)
    }

    /// Whether the engine can play all effects, apart from what presets add.
    pub(crate) fn check_effects(&self) -> Result<(), String> {
        if self.effects.len() > library::MAX_EFFECTS {
            return Err(format!("there can be {} effects", library::MAX_EFFECTS));
        }
        let mut all = library::Library::new();
        for (_, object) in self.effects.iter() {
            let stored = &object.holds;
            let number = stored.engine_number;
            if all.insert(number, stored.effect.clone()).is_some() {
                return Err(format!("two effects have engine number {number}"));
            }
        }
        library::check(&all)
    }

    /// Delete the effect with this id, so that it can be brought back, and give
    /// its name.
    pub fn delete_effect(&mut self, id: &str) -> Result<String, String> {
        let mut alone = Show {
            effects: self.effects.only(id),
            ..Show::default()
        };
        let gone = self.effects.remove(id);
        let gone = gone.ok_or_else(|| format!("no effect {id}"))?;
        // As it is read again.
        alone.engine_numbers.0 = gone.holds.engine_number;
        self.deleted.put(What::Effect(id.to_string()), alone)?;
        Ok(gone.about.name)
    }

    /// Where the unit with this id hangs, if that has been said.
    pub fn place(&self, unit: &str) -> Option<Place> {
        self.places.get(unit).copied()
    }

    /// Say where the unit with this id hangs, or with `None` that nothing is
    /// known. As with groups, the unit does not have to be in the patch.
    pub fn set_place(&mut self, unit: &str, to: Option<Place>) -> Result<(), String> {
        match to {
            None => self.places.remove(unit),
            Some(place) => self.places.insert(unit.to_string(), place.checked()?),
        };
        Ok(())
    }

    /// Save the target for `NAME`, `NUMBER` or `NUMBER NAME` at this point, or
    /// move the one that is there, and give its id. As [`Objects::make`] does, a
    /// number with another name gives the target that name.
    pub fn set_target(&mut self, text: &str, to: Point) -> Result<String, String> {
        // First, so that nothing is made or renamed for a point that is refused.
        let to = to.checked()?;
        let id = self.targets.make(text)?;
        self.targets.get_mut(&id).ok_or("the target is gone")?.holds = to;
        Ok(id)
    }

    /// Delete the target with this id, so that it can be brought back, and give
    /// its name.
    pub fn delete_target(&mut self, id: &str) -> Result<String, String> {
        let alone = Show {
            targets: self.targets.only(id),
            ..Show::default()
        };
        let gone = self.targets.remove(id);
        let gone = gone.ok_or_else(|| format!("no target {id}"))?;
        self.deleted.put(What::Target(id.to_string()), alone)?;
        Ok(gone.about.name)
    }

    /// Save the calendar entry for `NAME`, `NUMBER` or `NUMBER NAME`, or
    /// change the one that is there, and give its id. As [`Objects::make`]
    /// does, a number with another name gives the entry that name.
    pub fn set_calendar_entry(
        &mut self,
        text: &str,
        to: calendar::Entry,
    ) -> Result<String, String> {
        // First, so that nothing is made or renamed for what is refused.
        calendar::check(&to)?;
        // A copy, so that nothing is changed if there is no room.
        let mut entries = self.calendar.clone();
        let id = entries.make_with(text, || to.clone())?;
        if entries.len() > calendar::MAX_ENTRIES {
            return Err(calendar::too_many());
        }
        entries.get_mut(&id).ok_or("the entry is gone")?.holds = to;
        self.calendar = entries;
        Ok(id)
    }

    /// Delete the calendar entry with this id, so that it can be brought back,
    /// and give its name.
    pub fn delete_calendar_entry(&mut self, id: &str) -> Result<String, String> {
        let alone = Show {
            calendar: self.calendar.only(id),
            ..Show::default()
        };
        let gone = self.calendar.remove(id);
        let gone = gone.ok_or_else(|| format!("no entry {id}"))?;
        self.deleted.put(What::Calendar(id.to_string()), alone)?;
        Ok(gone.about.name)
    }

    /// Save the timeline for `NAME`, `NUMBER` or `NUMBER NAME`, or change the
    /// one that is there, and give its id, as [`Show::set_calendar_entry`]
    /// does. Its events and markers are put in order.
    pub fn set_timeline(&mut self, text: &str, mut to: Timeline) -> Result<String, String> {
        to.sort();
        to.check()?;
        let mut timelines = self.timelines.clone();
        let id = timelines.make_with(text, || to.clone())?;
        if timelines.len() > timeline::MAX_TIMELINES {
            return Err(timeline::too_many());
        }
        timelines.get_mut(&id).ok_or("the timeline is gone")?.holds = to;
        self.timelines = timelines;
        Ok(id)
    }

    /// Delete the timeline with this id, so that it can be brought back, and
    /// give its name.
    pub fn delete_timeline(&mut self, id: &str) -> Result<String, String> {
        let alone = Show {
            timelines: self.timelines.only(id),
            ..Show::default()
        };
        let gone = self.timelines.remove(id);
        let gone = gone.ok_or_else(|| format!("no timeline {id}"))?;
        self.deleted.put(What::Timeline(id.to_string()), alone)?;
        Ok(gone.about.name)
    }

    /// Where on earth the show is, if that has been said.
    pub fn calendar_place(&self) -> Option<sun::Place> {
        self.calendar_place
    }

    /// Say where on earth the show is, or with `None` that nothing is known.
    pub fn set_calendar_place(&mut self, to: Option<sun::Place>) -> Result<(), String> {
        let checked = |mut place: sun::Place| {
            // Also refuses what is not a number.
            if !(-90.0..=90.0).contains(&place.latitude) {
                return Err(sun::SunError::Latitude.to_string());
            }
            if !(-180.0..=180.0).contains(&place.longitude) {
                return Err(sun::SunError::Longitude.to_string());
            }
            // -0 is the same place, and would read as another one in the file.
            place.latitude += 0.0;
            place.longitude += 0.0;
            Ok(place)
        };
        self.calendar_place = to.map(checked).transpose()?;
        Ok(())
    }

    /// Ids and lists, by number.
    pub fn ordered(&self) -> Vec<(&u64, &List)> {
        let mut lists: Vec<_> = self.lists.iter().collect();
        lists.sort_by_key(|(_, list)| list.number);
        lists
    }

    /// The id of the list with this number.
    pub fn list(&self, number: u64) -> Option<u64> {
        let mut lists = self.lists.iter();
        let found = lists.find(|(_, list)| list.number == number);
        found.map(|(id, _)| *id)
    }

    /// The priorities of a list, with the attributes in place of [`Show::features`].
    pub fn priorities(&self, list: &List) -> BTreeMap<String, u8> {
        self.each(&list.priorities, |p| *p)
    }

    /// What the fader of a list does, with the attributes in place of
    /// [`Show::features`].
    pub fn faders(&self, list: &List) -> BTreeMap<String, Shape> {
        self.each(&list.faders, |name| {
            self.curve(name).unwrap_or_else(straight)
        })
    }

    /// One that was made here, or one that is always there.
    pub fn curve(&self, name: &str) -> Option<Shape> {
        let own = self.curves.get(name).cloned();
        own.or_else(|| ready_made(name))
    }

    fn each<T, U: Clone>(
        &self,
        parts: &BTreeMap<String, T>,
        of: impl Fn(&T) -> U,
    ) -> BTreeMap<String, U> {
        let mut out = BTreeMap::new();
        for (part, v) in parts {
            if let Some(attributes) = self.features.get(part) {
                let v = of(v);
                out.extend(attributes.iter().map(|a| (a.clone(), v.clone())));
            }
        }
        // What is said for one attribute goes before that.
        let own = parts.iter();
        let own = own.filter(|(part, _)| !self.features.contains_key(*part));
        out.extend(own.map(|(part, v)| (part.clone(), of(v))));
        out
    }

    pub fn priority_for(&self, list: &List, attribute: &str) -> u8 {
        let all = self.priorities(list);
        *cues::part_of(&all, attribute).unwrap_or(&list.priority)
    }

    /// Make a list, and give its id.
    pub fn add_list(&mut self, number: u64) -> u64 {
        let used = |id: &u64| self.lists.contains_key(id) || self.lists_gone.contains(id);
        let mut id = number;
        if used(&id) {
            let last = self.lists.keys().chain(&self.lists_gone).max();
            id = last.unwrap_or(&MAIN) + 1;
        }
        self.lists.insert(id, List::new(number));
        id
    }

    /// Take units out of the groups, presets and effects. A group without units
    /// goes too.
    pub fn remove_units(&mut self, units: &[String]) {
        // One that was empty before stays.
        let had = |ids: &Vec<String>| !ids.is_empty();
        let gone = |id: &str| units.iter().any(|u| u == id);
        let stays = |id: &String| !gone(id) && !cells::from_id(id).is_some_and(|(u, _)| gone(u));
        let referenced: BTreeSet<_> = self
            .group_recipes
            .rules
            .values()
            .map(|r| &r.group)
            .collect();
        let empty: Vec<_> = self
            .groups
            .iter()
            .filter(|(id, g)| {
                !referenced.contains(id) && had(&g.holds) && !g.holds.iter().any(stays)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in empty {
            self.groups.remove(&id);
        }
        for group in self.groups.all_mut() {
            group.holds.retain(stays);
        }
        for list in self.lists.values_mut() {
            list.cues.forget_units(units);
        }
        for level in self.presets.all_mut().flat_map(|p| p.holds.values_mut()) {
            if let Level::Each(each) = level {
                each.retain(|id, _| !units.contains(id));
            }
        }
        for units_of_preset in self.palette_links.values_mut() {
            units_of_preset.retain(|unit, _| !gone(unit));
        }
        self.palette_links.retain(|_, units| !units.is_empty());
        for rules in self.group_recipes.presets.values_mut() {
            for keys in rules.values_mut() {
                keys.retain(|(unit, _)| !gone(unit));
            }
        }
        for family in crate::palettes::Family::ALL {
            if self.palettes.pool(family).is_none() {
                continue;
            }
            for palette in self.palettes.pool_mut(family).all_mut() {
                for level in palette.holds.values.values_mut() {
                    if let Level::Each(each) = level {
                        each.retain(|unit, _| !gone(unit));
                    }
                }
            }
        }
        self.places.retain(|id, _| !units.contains(id));
        for effect in self.effects.all_mut() {
            effect.holds.retain_units(stays);
        }
        // So that a preset that is brought back still finds what it left.
        self.deleted.retain_levels(stays);
    }

    pub fn dumps(&self) -> String {
        let mut presets = Map::new();
        for (id, preset) in self.presets.iter() {
            let mut attributes = Map::new();
            for (attribute, level) in &preset.holds {
                let value = match level {
                    Level::All(v) => json!(v),
                    Level::Each(m) => json!(m),
                };
                attributes.insert(attribute.clone(), value);
            }
            presets.insert(id.clone(), Value::Object(attributes));
        }
        let groups = self
            .groups
            .iter()
            .map(|(id, g)| (id.clone(), json!(g.holds)));
        let groups: Map<String, Value> = groups.collect();
        let mut objects = Map::new();
        for (kind, register) in [
            ("groups", self.groups.register()),
            ("presets", self.presets.register()),
            ("macros", self.macros.register()),
            ("snapshots", self.snapshots.register()),
            ("calendar", self.calendar.register()),
            ("timelines", self.timelines.register()),
            ("masters", self.masters.register()),
            ("targets", self.targets.register()),
            ("effects", self.effects.register()),
        ] {
            if let Some(register) = register {
                objects.insert(kind.into(), json!(register));
            }
        }
        if !self.lists_gone.is_empty() {
            objects.insert("lists_gone".into(), json!(self.lists_gone));
        }
        let objects = match objects.is_empty() {
            true => String::new(),
            false => format!(",\"objects\":{}", Value::Object(objects)),
        };
        // Left out where it says nothing, so older versions can read the show.
        let tempo = match self.tempo {
            DEFAULT_TEMPO => String::new(),
            t => format!(",\"tempo\":{t}"),
        };
        let speeds: Map<String, Value> = self
            .speeds
            .iter()
            .map(|(n, s)| (n.to_string(), s.json()))
            .collect();
        let speeds = match speeds.is_empty() {
            true => String::new(),
            false => format!(",\"speeds\":{}", Value::Object(speeds)),
        };
        let patch = match &self.patch {
            None => String::new(),
            Some(units) => format!(",\"patch\":{}", rig::dumps(units)),
        };
        let places = match self.places.is_empty() {
            true => String::new(),
            false => format!(",\"places\":{}", json!(self.places)),
        };
        let targets = self.targets.iter();
        let targets: Map<String, Value> = targets
            .map(|(id, t)| (id.clone(), json!(t.holds)))
            .collect();
        let targets = match targets.is_empty() {
            true => String::new(),
            false => format!(",\"targets\":{}", Value::Object(targets)),
        };
        let variables = match self.variables == Variables::default() {
            true => String::new(),
            false => format!(",\"variables\":{}", json!(self.variables)),
        };
        let outputs = match self.outputs == Routes::default() {
            true => String::new(),
            false => format!(",\"outputs\":{}", json!(self.outputs)),
        };
        let pages = match self.pages.is_empty() {
            true => String::new(),
            false => format!(",\"pages\":{}", json!(self.pages)),
        };
        let plugins = match self.plugins.is_empty() {
            true => String::new(),
            false => format!(",\"plugins\":{}", json!(self.plugins)),
        };
        let hands = match self.hands.0.is_empty() {
            true => String::new(),
            false => format!(",\"programmers\":{}", json!(self.hands)),
        };
        let deleted = match self.deleted.is_empty() {
            true => String::new(),
            false => format!(",\"deleted\":{}", self.deleted.dumps()),
        };
        let keys = match self.keys == Keys::default() {
            true => String::new(),
            false => format!(",\"keys\":{}", json!(self.keys)),
        };
        let controls = match self.controls.0.is_empty() {
            true => String::new(),
            false => format!(",\"controls\":{}", json!(self.controls)),
        };
        let midi = match self.midi.is_empty() {
            true => String::new(),
            false => format!(",\"midi\":{}", json!(self.midi)),
        };
        let midi_clock = match &self.midi_clock {
            None => String::new(),
            Some(name) => format!(",\"midi_clock\":{}", json!(name)),
        };
        let sound_input = match &self.sound_input {
            None => String::new(),
            Some(name) => format!(",\"sound_input\":{}", json!(name)),
        };
        let sound_follow = match &self.sound_follow {
            None => String::new(),
            Some(follow) => format!(",\"sound_follow\":{}", json!(follow)),
        };
        let macros = self.macros.iter();
        let macros: Map<String, Value> =
            macros.map(|(id, m)| (id.clone(), json!(m.holds))).collect();
        let macros = match macros.is_empty() {
            true => String::new(),
            false => format!(",\"macros\":{}", Value::Object(macros)),
        };
        let snapshots = self.snapshots.iter();
        let snapshots: Map<String, Value> = snapshots
            .map(|(id, s)| (id.clone(), json!(s.holds)))
            .collect();
        let snapshots = match snapshots.is_empty() {
            true => String::new(),
            false => format!(",\"snapshots\":{}", Value::Object(snapshots)),
        };
        let songs = match self.songs.is_empty() {
            true => String::new(),
            false => format!(",\"songs\":{}", json!(self.songs)),
        };
        let entries = self.calendar.iter();
        let entries: Map<String, Value> = entries
            .map(|(id, e)| (id.clone(), json!(e.holds)))
            .collect();
        let mut calendar = match entries.is_empty() {
            true => String::new(),
            false => format!(",\"calendar\":{}", Value::Object(entries)),
        };
        if let Some(sun::Place {
            latitude,
            longitude,
        }) = self.calendar_place
        {
            let place = json!({ "latitude": latitude, "longitude": longitude });
            calendar += &format!(",\"calendar_place\":{place}");
        }
        if self.calendar_off {
            calendar += ",\"calendar_off\":true";
        }
        if !self.outside.is_empty() {
            calendar += &format!(",\"outside\":{}", json!(self.outside));
        }
        if !self.timecode.is_empty() {
            calendar += &format!(",\"timecode\":{}", json!(self.timecode));
        }
        let timelines = self.timelines.iter();
        let timelines: Map<String, Value> = timelines
            .map(|(id, t)| (id.clone(), json!(t.holds)))
            .collect();
        let timelines = match timelines.is_empty() {
            true => String::new(),
            false => format!(",\"timelines\":{}", Value::Object(timelines)),
        };
        let features = match self.features.is_empty() {
            true => String::new(),
            false => format!(",\"features\":{}", json!(self.features)),
        };
        let preset_types = match self.preset_types.is_empty() {
            true => String::new(),
            false => format!(",\"preset_types\":{}", json!(self.preset_types)),
        };
        let preset_shared = match self.preset_shared.is_empty() {
            true => String::new(),
            false => format!(",\"preset_shared\":{}", json!(self.preset_shared)),
        };
        let families = match self.families.is_empty() {
            true => String::new(),
            false => format!(",\"families\":{}", json!(self.families)),
        };
        let curves = match self.curves.is_empty() {
            true => String::new(),
            false => format!(",\"curves\":{}", json!(self.curves)),
        };
        let masters = self.masters.iter();
        let masters: Map<String, Value> = masters
            .map(|(id, m)| (id.clone(), json!(m.holds)))
            .collect();
        let mut masters = match masters.is_empty() {
            true => String::new(),
            false => format!(",\"masters\":{}", Value::Object(masters)),
        };
        if !self.exempt.is_empty() {
            masters += &format!(",\"exempt\":{}", json!(self.exempt));
        }
        let mut lists = Map::new();
        for (id, list) in &self.lists {
            let mut out = match json!(list.marks) {
                Value::Object(marks) => marks,
                _ => Map::new(),
            };
            if list.number != *id {
                out.insert("number".into(), json!(list.number));
            }
            if !list.cue_marks.is_empty() {
                out.insert("marks".into(), json!(list.cue_marks));
            }
            if !list.gone.is_empty() {
                out.insert("gone".into(), json!(list.gone));
            }
            if let Some(name) = &list.name {
                out.insert("name".into(), json!(name));
            }
            if list.priority != NORMAL {
                out.insert("priority".into(), json!(list.priority));
            }
            if !list.priorities.is_empty() {
                out.insert("priorities".into(), json!(list.priorities));
            }
            if list.mix != Mix::Latest {
                out.insert("mix".into(), json!(list.mix));
            }
            if list.cue_only {
                out.insert("cue_only".into(), json!(true));
            }
            if let Some(us) = list.fade_us {
                out.insert("fade_us".into(), json!(us));
            }
            if !list.faders.is_empty() {
                out.insert("faders".into(), json!(list.faders));
            }
            if let Some(us) = list.release_us {
                out.insert("release_us".into(), json!(us));
            }
            if *id != MAIN {
                let cues = serde_json::from_str(&list.cues.dumps());
                out.insert("cues".into(), cues.unwrap_or_default());
            } else if out.is_empty() {
                continue;
            }
            lists.insert(id.to_string(), Value::Object(out));
        }
        let lists = match lists.is_empty() {
            true => String::new(),
            false => format!(",\"lists\":{}", Value::Object(lists)),
        };
        let effects = self.effects.iter().map(|(id, e)| {
            let number = e.holds.engine_number;
            let effect = e.holds.json();
            (
                id.clone(),
                json!({ "engine_number": number, "effect": effect }),
            )
        });
        let effects: Map<String, Value> = effects.collect();
        let mut effects = match effects.is_empty() {
            true => String::new(),
            false => format!(",\"effects\":{}", Value::Object(effects)),
        };
        if self.engine_numbers.0 > 0 {
            effects += &format!(",\"engine_numbers\":{}", self.engine_numbers.0);
        }
        let group_recipes = if !self.group_recipes.has_registry() {
            String::new()
        } else {
            format!(",\"group_recipes\":{}", json!(self.group_recipes))
        };
        let palettes = if self.palettes.is_empty() {
            String::new()
        } else {
            format!(",\"palettes\":{}", json!(self.palettes))
        };
        let palette_links = if self.palette_links.is_empty() {
            String::new()
        } else {
            format!(",\"palette_links\":{}", json!(self.palette_links))
        };
        format!(
            "{{\"cues\":{},\"groups\":{},\"presets\":{}{objects}{lists}{tempo}{speeds}{patch}{places}{targets}{variables}{outputs}{pages}{plugins}{hands}{macros}{snapshots}{songs}{calendar}{timelines}{features}{preset_types}{preset_shared}{palettes}{palette_links}{group_recipes}{effects}{families}{curves}{masters}{keys}{controls}{midi}{midi_clock}{sound_input}{sound_follow}{deleted}}}",
            self.lists[&MAIN].cues.dumps(),
            Value::Object(groups),
            Value::Object(presets)
        )
    }

    /// Take out of a programmer what does not fit, and links to presets that are gone.
    pub fn fit(&self, hand: &mut Hand, takes: impl Fn(&Key) -> bool) {
        let gone = |e: &Entry| {
            e.preset.as_ref().is_some_and(|p| {
                self.presets.get(p).is_none()
                    && self.palettes.get(p).is_none()
                    && !self.group_recipes.rules.contains_key(p)
            })
        };
        if hand.values.iter().all(|(k, e)| takes(k) && !gone(e)) {
            return;
        }
        let values = Arc::make_mut(&mut hand.values);
        values.retain(|k, _| takes(k));
        for entry in values.values_mut().filter(|e| gone(e)) {
            entry.preset = None;
        }
    }

    /// Bind old raw family recalls before a preset can be renumbered. A raw
    /// recall with both meanings available has to be rewritten by its author.
    fn migrate_family_recalls(&mut self) -> Result<(), String> {
        let migrate = |line: &mut Line| {
            keys::migrate_family_recall(line, |family, number| {
                let f = crate::palettes::Family::parse(family)?;
                let error = || {
                    format!(
                    "ambiguous saved {family} {number}; use Preset {number} {family} or Palette {family} {number} explicitly"
                )
                };
                if self
                    .palettes
                    .pool(f)
                    .is_some_and(|p| p.find(number).is_ok())
                {
                    return Err(error());
                }
                self.presets.find(number).map_err(|_| error())
            })
        };
        for (key, line) in &mut self.keys.0 {
            migrate(line).map_err(|e| format!("key {key}: {e}"))?;
        }
        for item in self.macros.all_mut() {
            for line in &mut item.holds {
                migrate(line)?;
            }
        }
        for item in self.timelines.all_mut() {
            for event in &mut item.holds.events {
                migrate(&mut event.command)?;
            }
        }
        for item in self.calendar.all_mut() {
            migrate(&mut item.holds.command)?;
        }
        for item in self.outside.names.values_mut() {
            migrate(&mut item.command)?;
        }
        for song in &mut self.songs {
            if let Some(line) = &mut song.command {
                migrate(line)?;
            }
        }
        for control in self.controls.0.values_mut() {
            if let crate::controls::Control::Button { press, release } = control {
                migrate(press)?;
                if let Some(line) = release {
                    migrate(line)?;
                }
            }
        }
        for page in &mut self.pages {
            for part in &mut page.parts {
                part.migrate_family_recalls(&migrate)?;
            }
        }
        Ok(())
    }

    /// Parse `dumps` output, or a plain cue list without groups and presets.
    pub fn loads(text: &str) -> Result<Show, String> {
        let mut show = Show::loads_part(text)?;
        show.migrate_family_recalls()?;
        if let Some(Follow { variable, .. }) = show.sound_follow {
            let there = show.variables.iter().any(|(n, _)| n == variable);
            if !there || show.variables.calculation(variable).is_some() {
                return Err(format!(
                    "sound_follow: variable {variable} is not one that can be set"
                ));
            }
        }
        for id in show.lists.values().flat_map(|l| l.cues.linked_presets()) {
            if show.presets.get(&id).is_none()
                && show.palettes.get(&id).is_none()
                && !show.group_recipes.rules.contains_key(&id)
            {
                return Err(format!("a cue uses preset {id}, which does not exist"));
            }
        }
        for (_, effect) in show.effects.iter() {
            let mut presets = effect.holds.presets();
            if let Some(id) = presets.find(|id| show.presets.get(id).is_none()) {
                return Err(format!("an effect uses preset {id}, which does not exist"));
            }
        }
        for (preset, units) in &show.palette_links {
            let object = show
                .presets
                .get(preset)
                .ok_or_else(|| format!("palette link in missing preset {preset}"))?;
            for (unit, attrs) in units {
                for (attribute, id) in attrs {
                    if show.palettes.get(id).is_none()
                        || own_value(&object.holds, &(unit.clone(), attribute.clone())).is_none()
                    {
                        return Err(format!(
                            "invalid palette link {preset} {unit} {attribute} to {id}"
                        ));
                    }
                }
            }
        }
        for (id, rule) in &show.group_recipes.rules {
            if show.groups.get(&rule.group).is_none() {
                return Err(format!("group recipe {id} has a missing group"));
            }
            if let crate::recipes::Value::Linked(source) = &rule.value {
                if show.palettes.get(source).is_none() && show.presets.get(source).is_none() {
                    return Err(format!("group recipe {id} has a missing value source"));
                }
            }
        }
        for hand in show.hands.0.values() {
            if hand
                .recipes
                .iter()
                .any(|id| !show.group_recipes.rules.contains_key(id))
            {
                return Err("programmer group recipe is missing".into());
            }
        }
        for (at, cues) in &show.group_recipes.cues {
            let list = show
                .lists
                .get(at)
                .ok_or("group recipes have a missing list")?;
            for (cue, ids) in cues {
                if list.cues.number(cue).is_err()
                    || ids
                        .iter()
                        .any(|id| !show.group_recipes.rules.contains_key(id))
                {
                    return Err(format!("invalid group recipes in cue {cue}"));
                }
            }
        }
        for (at, cues) in &show.group_recipes.order {
            for (cue, order) in cues {
                let ids = show
                    .group_recipes
                    .cues
                    .get(at)
                    .and_then(|cs| cs.get(cue))
                    .ok_or("group recipe order has no cue assignments")?;
                let unique: BTreeSet<_> = order.iter().collect();
                if unique.len() != order.len() || !order.iter().all(|id| ids.contains(id)) {
                    return Err(format!("invalid group recipe order in cue {cue}"));
                }
            }
        }
        for (at, cues) in &show.group_recipes.parts {
            let list = show.lists.get(at).ok_or("group cue part list is missing")?;
            for (cue, timing) in cues {
                let ids = show
                    .group_recipes
                    .cues
                    .get(at)
                    .and_then(|cs| cs.get(cue))
                    .ok_or("group part has no cue assignments")?;
                let parts = list.cues.parts(cue).map_err(|e| e.to_string())?;
                if !timing
                    .iter()
                    .all(|(id, part)| ids.contains(id) && parts.contains_key(part))
                {
                    return Err(format!("invalid group part in cue {cue}"));
                }
            }
        }
        for (at, cues) in &show.group_recipes.shields {
            let list = show
                .lists
                .get(at)
                .ok_or("group tracking shield list is missing")?;
            for (cue, shields) in cues {
                if list.cues.number(cue).is_err()
                    || shields.iter().any(|(id, shield)| {
                        !show.group_recipes.rules.contains_key(id)
                            || shield
                                .restore
                                .as_ref()
                                .is_some_and(|r| !show.group_recipes.same_target(id, r))
                    })
                {
                    return Err(format!("invalid group tracking shield in cue {cue}"));
                }
            }
        }
        for (preset, rules) in &show.group_recipes.presets {
            let object = show
                .presets
                .get(preset)
                .ok_or("group recipe preset is missing")?;
            for (rule, keys) in rules {
                if !show.group_recipes.rules.contains_key(rule)
                    || keys
                        .iter()
                        .any(|key| own_value(&object.holds, key).is_none())
                {
                    return Err(format!("invalid group recipe in preset {preset}"));
                }
            }
        }
        // The preset decides if a file was edited by hand.
        for (id, preset) in show.presets.iter() {
            let layers = show.preset_shared.get(id);
            for list in show.lists.values_mut() {
                // A unit without a value of its own takes one from another or
                // from a layer. Only the editor knows the types, so what the cue
                // has stays.
                let mut taken = Vec::new();
                for cue in list.cues.order() {
                    let linked = list.cues.linked(&cue, id).map_err(|e| e.to_string())?;
                    let may = linked
                        .into_iter()
                        .filter(|k| may_take(&preset.holds, layers, k));
                    taken.extend(may.map(|k| (cue.clone(), k)));
                }
                list.cues.update_links(id, |k| match layers {
                    Some(_) => own_value(&preset.holds, k),
                    None => preset_value(&preset.holds, k),
                });
                for (cue, (unit, attribute)) in taken {
                    let linked = list.cues.link(&cue, &unit, &attribute, id);
                    linked.map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(show)
    }

    /// Without looking whether the presets in its cues are there too.
    pub fn loads_part(text: &str) -> Result<Show, String> {
        let data: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let Value::Object(data) = data else {
            let cues = CueList::loads(text).map_err(|e| format!("cues: {e}"))?;
            let mut show = Show::default();
            show.main().cues = cues;
            return Ok(show);
        };
        let mut show = Show::default();
        let (mut groups, mut presets) = (NamedGroups::default(), BTreeMap::new());
        let mut objects = Registers::default();
        let mut macros: BTreeMap<String, Vec<Line>> = BTreeMap::new();
        let mut masters: BTreeMap<String, Hold> = BTreeMap::new();
        let mut snapshots: BTreeMap<String, Snapshot> = BTreeMap::new();
        let mut entries: BTreeMap<String, calendar::Entry> = BTreeMap::new();
        let mut timelines: BTreeMap<String, Timeline> = BTreeMap::new();
        let mut shared: BTreeMap<String, Layers> = BTreeMap::new();
        let mut targets: BTreeMap<String, Point> = BTreeMap::new();
        let mut effects: BTreeMap<String, Stored> = BTreeMap::new();
        for (key, value) in &data {
            match key.as_str() {
                "cues" => {
                    show.main().cues =
                        CueList::loads(&value.to_string()).map_err(|e| format!("cues: {e}"))?
                }
                "groups" => {
                    groups = NamedGroups::loads(&value.to_string())
                        .map_err(|e| format!("groups: {e}"))?
                }
                "lists" => load_lists(value, &mut show.lists)?,
                "presets" => presets = load_presets(value)?,
                "palettes" => {
                    show.palettes = crate::palettes::Pools::deserialize(value)
                        .map_err(|e| format!("palettes: {e}"))?
                }
                "group_recipes" => {
                    show.group_recipes = crate::recipes::Recipes::deserialize(value)
                        .map_err(|e| format!("group recipes: {e}"))?
                }
                "palette_links" => {
                    show.palette_links = crate::palettes::Links::deserialize(value)
                        .map_err(|e| format!("palette links: {e}"))?
                }
                "objects" => {
                    objects = Registers::deserialize(value).map_err(|e| format!("objects: {e}"))?;
                }
                "patch" => show.patch = Some(rig::loads(value)?),
                "places" => {
                    let all: BTreeMap<String, Place> =
                        BTreeMap::deserialize(value).map_err(|e| format!("places: {e}"))?;
                    for (unit, place) in all {
                        let set = show.set_place(&unit, Some(place));
                        set.map_err(|e| format!("places: {unit}: {e}"))?;
                    }
                }
                "targets" => {
                    let all: BTreeMap<String, Point> =
                        BTreeMap::deserialize(value).map_err(|e| format!("targets: {e}"))?;
                    for (id, point) in all {
                        let point = point.checked();
                        let point = point.map_err(|e| format!("targets: {id}: {e}"))?;
                        targets.insert(id, point);
                    }
                }
                "variables" => {
                    let all = Variables::deserialize(value);
                    show.variables = all.map_err(|e| format!("variables: {e}"))?;
                    let check = show.variables.check();
                    check.map_err(|e| format!("variables: {e}"))?;
                }
                "macros" => {
                    macros = BTreeMap::deserialize(value).map_err(|e| format!("macros: {e}"))?;
                    if !macros.values().flatten().all(keys::fits) {
                        return Err("macros: a step is empty or too long".into());
                    }
                }
                "snapshots" => {
                    let all = BTreeMap::deserialize(value);
                    snapshots = all.map_err(|e| format!("snapshots: {e}"))?;
                    for (id, snapshot) in &snapshots {
                        let check = snapshots::check(snapshot);
                        check.map_err(|e| format!("snapshots: {id}: {e}"))?;
                    }
                }
                "songs" => {
                    let all = Vec::deserialize(value);
                    show.songs = all.map_err(|e| format!("songs: {e}"))?;
                    songs::check(&show.songs).map_err(|e| format!("songs: {e}"))?;
                }
                "calendar" => {
                    let all = BTreeMap::deserialize(value);
                    entries = all.map_err(|e| format!("calendar: {e}"))?;
                    if entries.len() > calendar::MAX_ENTRIES {
                        return Err(format!("calendar: {}", calendar::too_many()));
                    }
                    for (id, entry) in &entries {
                        let check = calendar::check(entry);
                        check.map_err(|e| format!("calendar: {id}: {e}"))?;
                    }
                }
                "timelines" => {
                    let all = BTreeMap::deserialize(value);
                    timelines = all.map_err(|e| format!("timelines: {e}"))?;
                    if timelines.len() > timeline::MAX_TIMELINES {
                        return Err(format!("timelines: {}", timeline::too_many()));
                    }
                    for (id, timeline) in &timelines {
                        let check = timeline.check();
                        check.map_err(|e| format!("timelines: {id}: {e}"))?;
                    }
                }
                "calendar_place" => {
                    let place = PlaceOnEarth::deserialize(value);
                    let place = place.map_err(|e| format!("calendar_place: {e}"))?;
                    let set = show.set_calendar_place(Some(sun::Place {
                        latitude: place.latitude,
                        longitude: place.longitude,
                    }));
                    set.map_err(|e| format!("calendar_place: {e}"))?;
                }
                "calendar_off" => {
                    let off = value.as_bool();
                    show.calendar_off = off.ok_or("calendar_off must be true or false")?;
                }
                "outside" => {
                    let all = Outside::deserialize(value);
                    show.outside = all.map_err(|e| format!("outside: {e}"))?;
                    show.outside.check().map_err(|e| format!("outside: {e}"))?;
                }
                "timecode" => {
                    let all = Tracks::deserialize(value);
                    show.timecode = all.map_err(|e| format!("timecode: {e}"))?;
                    show.timecode
                        .check()
                        .map_err(|e| format!("timecode: {e}"))?;
                }
                "keys" => {
                    show.keys = Keys::deserialize(value).map_err(|e| format!("keys: {e}"))?;
                    show.keys.check()?;
                }
                "controls" => {
                    let all = Controls::deserialize(value);
                    show.controls = all.map_err(|e| format!("controls: {e}"))?;
                    let check = show.controls.check();
                    check.map_err(|e| format!("controls: {e}"))?;
                }
                "midi" => {
                    let all = BTreeSet::deserialize(value);
                    show.midi = all.map_err(|e| format!("midi: {e}"))?;
                    check_midi(&show.midi).map_err(|e| format!("midi: {e}"))?;
                }
                "midi_clock" => {
                    let name = String::deserialize(value);
                    let name = name.map_err(|e| format!("midi_clock: {e}"))?;
                    check_midi(&BTreeSet::from([name.clone()]))
                        .map_err(|e| format!("midi_clock: {e}"))?;
                    show.midi_clock = Some(name);
                }
                "sound_input" => {
                    let name = String::deserialize(value);
                    let name = name.map_err(|e| format!("sound_input: {e}"))?;
                    check_sound_input(&name).map_err(|e| format!("sound_input: {e}"))?;
                    show.sound_input = Some(name);
                }
                "sound_follow" => {
                    let follow = Follow::deserialize(value);
                    let follow = follow.map_err(|e| format!("sound_follow: {e}"))?;
                    if follow.gain > MAX_GAIN {
                        return Err("sound_follow: the gain is 0 to 40 dB".into());
                    }
                    show.sound_follow = Some(follow);
                }
                "programmers" => {
                    let hands = Hands::deserialize(value);
                    show.hands = hands.map_err(|e| format!("programmers: {e}"))?;
                    show.hands.check()?;
                }
                "features" => {
                    let features = BTreeMap::deserialize(value);
                    show.features = features.map_err(|e| format!("features: {e}"))?;
                }
                "preset_types" => {
                    let types = BTreeMap::deserialize(value);
                    show.preset_types = types.map_err(|e| format!("preset_types: {e}"))?;
                }
                "preset_shared" => {
                    let all = BTreeMap::deserialize(value);
                    shared = all.map_err(|e| format!("preset_shared: {e}"))?;
                }
                "families" => {
                    let all = Families::deserialize(value);
                    show.families = all.map_err(|e| format!("families: {e}"))?;
                    let mut names = show.families.values().flatten();
                    if !names.all(|n| families::fits(n)) {
                        return Err("families: a name is empty, too long or off".into());
                    }
                }
                "curves" => {
                    let curves = BTreeMap::deserialize(value);
                    show.curves = curves.map_err(|e| format!("curves: {e}"))?;
                    if !show.curves.values().all(is_curve) {
                        return Err("curves: the points must go from left to right".into());
                    }
                }
                "effects" => {
                    let all: BTreeMap<String, EffectPart> =
                        BTreeMap::deserialize(value).map_err(|e| format!("effects: {e}"))?;
                    for (id, part) in all {
                        let stored = Stored::parse(part.engine_number, &part.effect);
                        let stored = stored.map_err(|e| format!("effects: {id}: {e}"))?;
                        effects.insert(id, stored);
                    }
                }
                "engine_numbers" => {
                    let made = value.as_u64().and_then(|n| u16::try_from(n).ok());
                    show.engine_numbers.0 = made.ok_or("engine_numbers must be 0 to 65535")?;
                }
                "masters" => {
                    masters = BTreeMap::deserialize(value).map_err(|e| format!("masters: {e}"))?;
                }
                "exempt" => {
                    show.exempt = Exempt::deserialize(value).map_err(|e| format!("exempt: {e}"))?;
                }
                "deleted" => show.deleted = Trash::load(value)?,
                "outputs" => {
                    show.outputs =
                        Routes::deserialize(value).map_err(|e| format!("outputs: {e}"))?;
                }
                "pages" => {
                    show.pages = Vec::deserialize(value).map_err(|e| format!("pages: {e}"))?;
                    canvas::check(&show.pages)?;
                }
                "plugins" => {
                    let plugins = BTreeMap::deserialize(value);
                    show.plugins = plugins.map_err(|e| format!("plugins: {e}"))?;
                }
                "tempo" => {
                    let tempo = value.as_u64().and_then(|t| u16::try_from(t).ok());
                    let tempo = tempo.filter(|t| (MIN_TEMPO..=MAX_TEMPO).contains(t));
                    show.tempo = tempo.ok_or("tempo must be 2000 to 30000")?;
                }
                "speeds" => {
                    show.speeds = load_speeds(value).map_err(|e| format!("speeds: {e}"))?;
                }
                // Dropping it would lose data at the next save.
                other => return Err(format!("unknown part {other}, from a newer version?")),
            }
        }
        let held = |name: String| groups.get(&name).ok().map(|ids| (name, ids));
        let held = groups.names().into_iter().filter_map(held);
        show.lists_gone = objects.lists_gone;
        show.groups = Objects::load("group", held, objects.groups)?;
        show.presets = Objects::load("preset", presets, objects.presets)?;
        show.macros = Objects::load("macro", macros, objects.macros)?;
        show.masters = Objects::load("master", masters, objects.masters)?;
        show.snapshots = Objects::load("snapshot", snapshots, objects.snapshots)?;
        show.targets = Objects::load("target", targets, objects.targets)?;
        show.calendar = Objects::load("entry", entries, objects.calendar)?;
        show.timelines = Objects::load("timeline", timelines, objects.timelines)?;
        show.effects = Objects::load("effect", effects, objects.effects)?;
        show.check_effects().map_err(|e| format!("effects: {e}"))?;
        // Also without the count, as after Undo, none is given again.
        let deleted = show.deleted.iter().map(|t| t.alone.engine_numbers.0);
        let here = show.effects.iter().map(|(_, e)| e.holds.engine_number);
        let highest = deleted.chain(here).max().unwrap_or(0);
        show.engine_numbers.0 = show.engine_numbers.0.max(highest);
        let mut typed = show.preset_types.keys();
        if let Some(id) = typed.find(|id| show.presets.get(id).is_none()) {
            return Err(format!("preset_types: there is no preset {id}"));
        }
        for (id, layers) in shared {
            let set = show.set_preset_shared(&id, Some(layers));
            set.map_err(|e| format!("preset_shared: {e}"))?;
        }
        Ok(show)
    }
}

/// The names, numbers and colours of what is in other parts, by id.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Registers {
    groups: Register,
    presets: Register,
    macros: Register,
    snapshots: Register,
    calendar: Register,
    timelines: Register,
    masters: Register,
    targets: Register,
    effects: Register,
    lists_gone: BTreeSet<u64>,
}

/// [`sun::Place`] as the file has it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceOnEarth {
    latitude: f64,
    longitude: f64,
}

/// The cues of the main list are in the part `cues`, where they always were.
fn load_lists(value: &Value, lists: &mut BTreeMap<u64, List>) -> Result<(), String> {
    let wrong =
        "lists must have ids from 1, and number, name, colour, note, tags, priority and priorities from 1 to 9, mix, cue_only, fade_us, faders, release_us, marks, gone and cues";
    let marks = |v: Value| {
        let marks = Marks::deserialize(v).map_err(|_| wrong.to_string())?;
        marks.check().map(|()| marks)
    };
    for (id, value) in value.as_object().ok_or(wrong)? {
        let id: u64 = id.parse().ok().filter(|n| *n > 0).ok_or(wrong)?;
        let list = lists.entry(id).or_insert_with(|| List::new(id));
        let mut own = Map::new();
        for (key, value) in value.as_object().ok_or(wrong)? {
            match (key.as_str(), value) {
                ("name", Value::String(name)) => list.name = Some(name.clone()),
                ("number", value) => {
                    let number = value.as_u64().filter(|n| *n > 0);
                    list.number = number.ok_or(wrong)?;
                }
                ("colour" | "note" | "tags", value) => {
                    own.insert(key.clone(), value.clone());
                }
                ("marks", Value::Object(all)) => {
                    let all = all
                        .iter()
                        .map(|(id, v)| Ok((id.clone(), marks(v.clone())?)));
                    list.cue_marks = all.collect::<Result<_, String>>()?;
                }
                // From LUM-059, when there were only colours.
                ("colours", Value::Object(all)) => {
                    let all = all.iter();
                    let all = all.map(|(id, c)| Ok((id.clone(), marks(json!({ "colour": c }))?)));
                    list.cue_marks = all.collect::<Result<_, String>>()?;
                }
                ("gone", value) => list.gone = BTreeSet::deserialize(value).map_err(|_| wrong)?,
                ("priority", value) => {
                    let priority = value.as_u64().and_then(|p| u8::try_from(p).ok());
                    let priority = priority.filter(|p| PRIORITIES.contains(p));
                    list.priority = priority.ok_or(wrong)?;
                }
                ("priorities", value) => {
                    let all: BTreeMap<String, u8> =
                        BTreeMap::deserialize(value).map_err(|_| wrong)?;
                    if !all.values().all(|p| PRIORITIES.contains(p)) {
                        return Err(wrong.into());
                    }
                    list.priorities = all;
                }
                ("mix", value) => {
                    let mix = Mix::deserialize(value);
                    list.mix = mix.map_err(|e| format!("{wrong}. mix: {e}"))?;
                }
                ("cue_only", value) => list.cue_only = value.as_bool().ok_or(wrong)?,
                ("fade_us", value) => {
                    let us = value.as_i64().filter(|us| (0..=LONGEST_US).contains(us));
                    list.fade_us = Some(us.ok_or(wrong)?);
                }
                ("faders", value) => {
                    list.faders = BTreeMap::deserialize(value).map_err(|_| wrong)?;
                }
                ("release_us", value) => {
                    let us = value.as_i64().filter(|us| (0..=LONGEST_US).contains(us));
                    list.release_us = Some(us.ok_or(wrong)?);
                }
                ("cues", _) if id != MAIN => {
                    let cues = CueList::loads(&value.to_string());
                    list.cues = cues.map_err(|e| format!("cues of list {id}: {e}"))?;
                }
                _ => return Err(wrong.into()),
            }
        }
        list.marks = marks(Value::Object(own))?;
    }
    let numbers: BTreeSet<u64> = lists.values().map(|l| l.number).collect();
    if numbers.len() < lists.len() {
        return Err("two lists have the same number".into());
    }
    Ok(())
}

fn load_presets(value: &Value) -> Result<BTreeMap<String, Preset>, String> {
    let object = |v: &Value, what: &str| match v {
        Value::Object(o) => Ok(o.clone()),
        _ => Err(format!("{what} must be an object")),
    };
    let level = |v: &Value| {
        let n = v.as_u64().and_then(|n| u16::try_from(n).ok());
        n.ok_or_else(|| "preset values must be integers 0..65535".to_string())
    };
    let mut out = BTreeMap::new();
    for (name, preset) in object(value, "presets")? {
        let mut attributes = Preset::new();
        for (attribute, v) in object(&preset, "a preset")? {
            let v = match &v {
                Value::Object(each) => {
                    let each = each.iter().map(|(u, v)| Ok((u.clone(), level(v)?)));
                    Level::Each(each.collect::<Result<_, String>>()?)
                }
                v => Level::All(level(v)?),
            };
            attributes.insert(attribute, v);
        }
        out.insert(name, attributes);
    }
    Ok(out)
}
