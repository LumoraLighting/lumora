//! Edits a cue list from text commands: select units, set values in the
//! programmer, store them in cues, undo.
//!
//! Units are named by fixture number, values are in percent. Nothing here
//! plays or sends anything; [`crate::runner`] shows the result.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::sync::Arc;

use crate::cues::CueList;
use crate::effects::{self, Form, Param, SPEED_UNIT};
use crate::fade::{Curve, FadeSettings};
use crate::playback::Key;
use crate::profile::{Profile, Transition};
use crate::rig::{self, Rig, Types, Unit, Units};
use crate::show::{self, preset_value, Show};

pub const HELP: &str = "f 1 thru 12: select units (also f all, f 1 5 9) | dimmer 50: set percent | pan 40 thru 60: spread
colour_wheel_1 dmx 43: set a DMX value | attributes: list names | clear: empty the programmer
store NUMBER: save the programmer in a cue | time NUMBER UP [DOWN [DELAY]] | follow NUMBER SECONDS (or off)
group NAME: name the selected units, then f NAME | preset NAME: name the programmer values, then use NAME
delete cue NUMBER (or group NAME, preset NAME) | renumber OLD NEW
wave ATTRIBUTE PERCENT: move between the value now and this one (also chase, step, ramp) | circle SIZE | wave pan SIZE
speed BPM | beats N: a cycle takes N beats of the tempo | spread PERCENT: 0 is all units together | stop: for all effects on the units, or speed ATTRIBUTE BPM and so on
name NUMBER TEXT: name a cue, without TEXT the name is removed
patch 25 thru 30 TYPE 4.1: add units from universe 4, address 1, or change them | unpatch 25 thru 30 | patch: list | types
list: show the cues | groups | presets | undo | redo";

/// Effects in the cues: where their values are going.
pub type Running = BTreeMap<Key, u16>;

const NEW_SPEED: f64 = 30.0;
/// Faster movement cannot be seen as a cycle at 40 frames per second.
const MAX_SPEED: f64 = 300.0;
const MAX_NAME: usize = 60;

/// The effect that an attribute has on the selected units.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub name: &'static str,
    /// Percent: the value it moves to, or the size for pan and tilt.
    pub to: f64,
    pub bpm: f64,
    /// Beats for a cycle, if it follows the tempo.
    pub beats: Option<f64>,
    pub spread: f64,
}

/// Where unit `i` of `n` starts, so that the first one leads.
fn phase(i: usize, n: usize, spread: f64) -> u16 {
    let behind = spread / 100.0 * i as f64 / n.max(1) as f64;
    // Rounded up like the width of a chase, so that the last unit is off when
    // the first one starts. 65536 is the start again.
    ((-behind).rem_euclid(1.0) * 65536.0 - 1e-6).ceil() as u32 as u16
}

/// Counts for messages, without the many values that make up an effect.
fn count<'a>(keys: impl Iterator<Item = &'a Key>) -> String {
    let (mut values, mut running) = (0, 0);
    for (_, name) in keys {
        match effects::split(name) {
            None => values += 1,
            Some((_, Param::Amount)) => running += 1,
            Some(_) => {}
        }
    }
    match running {
        0 => format!("{values} values"),
        _ if values == 0 => format!("{running} effects"),
        _ => format!("{values} values and {running} effects"),
    }
}

const MAX_UNDO: usize = 200;

/// A programmer value and the preset it came from.
#[derive(Clone, PartialEq)]
struct Entry {
    value: u16,
    preset: Option<String>,
}

#[derive(Clone, PartialEq)]
struct State {
    show: Show,
    programmer: BTreeMap<Key, Entry>,
}

pub struct Editor {
    types: Arc<Types>,
    /// The patch of a show without its own.
    rig: Units,
    /// Fixture number to stable id.
    units: BTreeMap<u64, String>,
    /// Stable id to type.
    kinds: BTreeMap<String, String>,
    /// Attributes that some unit has.
    attributes: Vec<String>,
    /// Selected ids in the order they were given.
    selection: Vec<String>,
    state: State,
    undo: Vec<State>,
    redo: Vec<State>,
    /// The mouse or touch movement that edits belong to now, and the one the
    /// last undo step was made for. One movement is one undo step.
    gesture: Option<u64>,
    last_gesture: Option<u64>,
    /// Counts changes, also undo and redo.
    revision: u64,
}

fn text(e: impl Display) -> String {
    e.to_string()
}

/// A name for a group or preset. It must not look like a unit number, and
/// capital letters make no difference.
fn name(word: &str) -> Result<String, String> {
    let name = word.to_lowercase();
    let letters = name.chars().all(|c| c.is_alphanumeric() || c == '_');
    let starts = name.chars().next().is_some_and(char::is_alphabetic);
    if !letters || !starts || ["all", "none", "thru"].contains(&name.as_str()) {
        return Err(format!(
            "{word} cannot be a name. Use letters, digits and _, starting with a letter"
        ));
    }
    Ok(name)
}

/// A decimal number from 0 to `max`; a comma works as a decimal point.
fn decimal(word: &str, max: f64) -> Result<f64, String> {
    let n: Result<f64, _> = word.replace(',', ".").parse();
    n.ok()
        .filter(|n| (0.0..=max).contains(n))
        .ok_or_else(|| format!("{word} is not a number from 0 to {max}"))
}

fn percent(word: &str) -> Result<f64, String> {
    decimal(word.strip_suffix('%').unwrap_or(word), 100.0)
}

fn seconds(word: &str) -> Result<i64, String> {
    Ok((decimal(word, 86_400.0)? * 1e6).round() as i64)
}

fn level(percent: f64) -> u16 {
    (percent / 100.0 * 65535.0).round() as u16
}

/// More than this in one command is a typing mistake.
const MAX_UNITS: u64 = 512;

/// `25`, `25 thru 30` or `25-30`, and the words after it.
fn range<'a>(args: &'a [&'a str]) -> Result<(u64, u64, &'a [&'a str]), String> {
    let (first, rest) = args.split_first().ok_or("which units?")?;
    let (first, last, rest) = match (first.split_once('-'), rest) {
        (Some((a, b)), _) => (a, b, rest),
        (None, ["thru", last, rest @ ..]) => (*first, *last, rest),
        _ => (*first, *first, rest),
    };
    let number = |w: &str| {
        let n = w.parse::<u64>().ok().filter(|n| (1..=99_999).contains(n));
        n.ok_or_else(|| format!("{w} is not a unit number"))
    };
    let (from, to) = (number(first)?, number(last)?);
    if from > to || to - from >= MAX_UNITS {
        return Err(format!(
            "give the lowest unit first, and at most {MAX_UNITS} units"
        ));
    }
    Ok((from, to, rest))
}

fn kinds(patch: &Units) -> BTreeMap<String, String> {
    let units = patch.values();
    units.map(|u| (u.fixture.clone(), u.kind.clone())).collect()
}

fn takes(kinds: &BTreeMap<String, String>, types: &Types, (fixture, name): &Key) -> bool {
    let profile = kinds.get(fixture).and_then(|kind| types.get(kind));
    profile.is_some_and(|p| rig::takes(p, name))
}

impl Editor {
    pub fn new(rig: Rig, show: Show) -> Editor {
        let mut editor = Editor {
            types: Arc::new(rig.types),
            rig: rig.units,
            units: BTreeMap::new(),
            kinds: BTreeMap::new(),
            attributes: Vec::new(),
            selection: Vec::new(),
            state: State {
                show,
                programmer: BTreeMap::new(),
            },
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            last_gesture: None,
            revision: 0,
        };
        editor.patched();
        editor
    }

    /// Look at the patch again after it changed.
    fn patched(&mut self) {
        let patch = self.patch();
        let units = patch.iter().map(|(n, u)| (*n, u.fixture.clone())).collect();
        let types: BTreeSet<&String> = patch.values().map(|u| &u.kind).collect();
        let profiles = types.iter().filter_map(|t| self.types.get(*t));
        let names: BTreeSet<String> = profiles
            .flat_map(|p| p.names().filter(|n| rig::takes(p, n)))
            .map(str::to_string)
            .collect();
        self.kinds = kinds(self.patch());
        self.units = units;
        self.attributes = names.into_iter().collect();
        let units: BTreeSet<&String> = self.units.values().collect();
        self.selection.retain(|id| units.contains(id));
    }

    /// Another type to patch. One that is there cannot become something else,
    /// because units may use it, also after undo.
    pub fn add_type(&mut self, name: &str, profile: Profile) -> Result<(), String> {
        match self.types.get(name) {
            Some(old) if *old == profile => Ok(()),
            Some(_) => Err(format!("there is another type {name}")),
            None => {
                Arc::make_mut(&mut self.types).insert(name.to_string(), profile);
                Ok(())
            }
        }
    }

    pub fn types(&self) -> &Types {
        &self.types
    }

    /// The units, their types and addresses.
    pub fn patch(&self) -> &Units {
        self.state.show.patch.as_ref().unwrap_or(&self.rig)
    }

    /// The selected units that have the attribute, and with `effect` only those
    /// where it can move.
    pub fn having(&self, attribute: &str, effect: bool) -> Vec<String> {
        let has = |id: &&String| {
            let profile = self.kinds.get(*id).and_then(|k| self.types.get(k));
            profile.is_some_and(|p| match p.transition(attribute) {
                Some(Transition::Fade) => true,
                Some(Transition::Snap) => !effect,
                _ => false,
            })
        };
        self.selection.iter().filter(has).cloned().collect()
    }

    pub fn show(&self) -> &Show {
        &self.state.show
    }

    /// Another number means that something may have changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Take another version of the show, as one undo step.
    pub fn replace(&mut self, show: Show) {
        let _ = self.edit(|s, _, _| {
            s.show = show;
            Ok(String::new())
        });
    }

    pub fn cues(&self) -> &CueList {
        &self.state.show.cues
    }

    /// Unit numbers and ids.
    pub fn units(&self) -> &BTreeMap<u64, String> {
        &self.units
    }

    /// Selected unit ids, in the order they were selected.
    pub fn selection(&self) -> &[String] {
        &self.selection
    }

    /// Names that can be set.
    pub fn attributes(&self) -> &[String] {
        &self.attributes
    }

    /// Edits from now on belong to this movement, or are steps of their own.
    pub fn set_gesture(&mut self, gesture: Option<u64>) {
        self.gesture = gesture;
    }

    /// Values set but not cleared. They override the cues.
    pub fn programmer(&self) -> impl ExactSizeIterator<Item = (&Key, u16)> {
        self.state.programmer.iter().map(|(k, e)| (k, e.value))
    }

    /// Run a command, or return `None` if it is not an editing command. A
    /// failed command changes nothing.
    pub fn command(
        &mut self,
        word: &str,
        rest: &str,
        running: &Running,
    ) -> Option<Result<String, String>> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let result = match (word, args.as_slice()) {
            ("f", _) => self.select(rest),
            ("attributes", []) => Ok(self.attributes.join(" ")),
            ("wave" | "ramp" | "step" | "chase", [attribute, to]) => {
                self.effect(running, word, &[attribute], to)
            }
            ("circle", [size]) => self.effect(running, word, &["pan", "tilt"], size),
            ("speed" | "beats" | "spread", [attribute @ .., n]) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                self.edit(|s, units, _| s.adjust(running, units, word, only, n))
            }
            ("stop", attribute) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                self.edit(|s, units, _| s.stop(running, units, only))
            }
            ("list", []) => Ok(self.list()),
            ("groups", []) => Ok(self.groups()),
            ("presets", []) => Ok(self.presets()),
            ("group", [name]) => self.edit(|s, selection, _| s.group(name, selection)),
            ("preset", [name]) => self.edit(|s, _, units| s.preset(name, units)),
            ("use", [name]) => {
                let (types, kinds) = (self.types.clone(), self.kinds.clone());
                let fits = |key: &Key| takes(&kinds, &types, key);
                self.edit(|s, selection, _| s.recall(name, selection, fits))
            }
            ("patch", []) => Ok(self.patch_list()),
            ("types", []) => Ok(self.type_list()),
            ("patch", args) => self.repatch(args),
            ("unpatch", args) => self.unpatch(args),
            ("delete", [what, name]) => self.edit(|s, _, _| s.delete(what, name)),
            ("renumber", [old, new]) => self.edit(|s, _, _| s.renumber(old, new)),
            ("undo", []) => {
                self.last_gesture = None;
                self.revision += 1;
                let done = Self::swap(&mut self.state, &mut self.undo, &mut self.redo);
                self.patched();
                done.map(|_| "undone".into())
                    .ok_or("nothing to undo".into())
            }
            ("redo", []) => {
                self.last_gesture = None;
                self.revision += 1;
                let done = Self::swap(&mut self.state, &mut self.redo, &mut self.undo);
                self.patched();
                done.map(|_| "done again".into())
                    .ok_or("nothing to redo".into())
            }
            ("clear", []) => self.edit(|s, _, _| {
                s.programmer.clear();
                Ok("programmer is empty".into())
            }),
            ("store", [number]) => self.edit(|s, _, _| s.store(number)),
            ("time", [number, times @ ..]) if (1..=3).contains(&times.len()) => {
                self.edit(|s, _, _| s.time(number, times))
            }
            ("name", [number, ..]) => {
                let name = rest.trim_start().strip_prefix(number).unwrap_or("").trim();
                self.edit(|s, _, _| s.name(number, name))
            }
            ("follow", [number, time]) => self.edit(|s, _, _| s.follow(number, time)),
            (
                "wave" | "ramp" | "step" | "chase" | "circle" | "speed" | "beats" | "spread"
                | "stop" | "store" | "time" | "follow" | "group" | "preset" | "use" | "delete"
                | "renumber",
                _,
            ) => Err(format!("wrong use of {word}\n{HELP}")),
            _ if self.types.values().any(|p| rig::takes(p, word))
                && effects::split(word)
                    .is_none_or(|_| self.attributes.iter().any(|a| a == word)) =>
            {
                let units = self.having(word, false);
                if units.is_empty() && !self.selection.is_empty() {
                    return Some(Err(format!("the selected units have no {word}")));
                }
                self.edit(|s, _, _| s.set(&units, word, &args))
            }
            _ => return None,
        };
        Some(result)
    }

    fn effect(
        &mut self,
        running: &Running,
        word: &str,
        attributes: &[&str],
        to: &str,
    ) -> Result<String, String> {
        let mut units = self.selection.clone();
        for a in attributes {
            let with = self.having(a, true);
            units.retain(|u| with.contains(u));
            let possible = self
                .types
                .values()
                .any(|p| p.transition(a) == Some(Transition::Fade));
            if !possible || (units.is_empty() && !self.selection.is_empty()) {
                return Err(format!("{a} cannot have an effect on the selected units"));
            }
        }
        self.edit(|s, _, _| s.effect(running, &units, word, attributes, to))
    }

    /// The effect that runs on this attribute of the first selected unit.
    pub fn effect_on(&self, running: &Running, attribute: &str) -> Option<Effect> {
        let units = &self.having(attribute, true);
        let get = |i: usize, p| self.state.param(running, units.get(i)?, attribute, p);
        let part = |p| f64::from(get(0, p).unwrap_or(0)) * 100.0 / 65535.0;
        let amount = get(0, Param::Amount).filter(|&a| a > 0)?;
        let position = effects::is_position(attribute);
        let turn = |i| f64::from(get(i, Param::Phase).unwrap_or(0)) / 65536.0;
        let half = u16::MAX / 2 + 1;
        Some(Effect {
            name: match Form::from_code(get(0, Param::Form).unwrap_or(0)) {
                Form::Sine | Form::Cosine => "wave",
                Form::Ramp => "ramp",
                Form::Step if get(0, Param::Width) == Some(half) => "step",
                Form::Step => "chase",
            },
            to: if position {
                f64::from(amount) * 100.0 / 65535.0
            } else {
                part(Param::To)
            },
            bpm: f64::from(get(0, Param::Speed).unwrap_or(0)) / SPEED_UNIT,
            beats: get(0, Param::Beats)
                .filter(|&b| b > 0)
                .map(|b| f64::from(b) / 100.0),
            spread: match units.len() {
                0 | 1 => 0.0,
                n => (turn(0) - turn(1)).rem_euclid(1.0) * n as f64 * 100.0,
            },
        })
    }

    /// Apply a change to a copy, and keep it with an undo step if it worked.
    fn edit(
        &mut self,
        change: impl FnOnce(&mut State, &[String], &[String]) -> Result<String, String>,
    ) -> Result<String, String> {
        let mut new = self.state.clone();
        let units: Vec<String> = self.units.values().cloned().collect();
        let reply = change(&mut new, &self.selection, &units)?;
        if new != self.state {
            let old = std::mem::replace(&mut self.state, new);
            if old.show.patch != self.state.show.patch {
                self.patched();
            }
            if self.gesture.is_none() || self.gesture != self.last_gesture {
                self.undo.push(old);
            }
            self.last_gesture = self.gesture;
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.revision += 1;
        }
        Ok(reply)
    }

    /// `patch 25 thru 30 TYPE 4.1`. Without a type, units that exist move.
    fn repatch(&mut self, args: &[&str]) -> Result<String, String> {
        let usage = "for example patch 25 thru 30 generic-rgb 4.1, where 4 is the universe";
        let (from, to, rest) = range(args)?;
        let (kind, at) = match rest {
            [kind, at] => (Some(self.kind(kind)?), at),
            [at] => (None, at),
            _ => return Err(usage.into()),
        };
        let at = at.split_once('.').ok_or(usage)?;
        let (mut universe, mut address): (u64, u64) = match (at.0.parse(), at.1.parse()) {
            (Ok(u), Ok(a)) => (u, a),
            _ => return Err(usage.into()),
        };
        let mut units = self.patch().clone();
        let mut last = (universe, address);
        for number in from..=to {
            let old = units.get(&number);
            let kind = kind.clone().or(old.map(|u| u.kind.clone()));
            let kind = kind.ok_or(format!("unit {number} is new, so give a type. {usage}"))?;
            let channels = self.types.get(&kind).map_or(1, |p| p.channels());
            if number > from && address > crate::patch::UNIVERSE_SIZE + 1 - channels {
                (universe, address) = (universe + 1, 1);
            }
            let fixture = old.map(|u| u.fixture.clone()).unwrap_or_else(|| {
                let mut id = format!("unit-{number}");
                while units.values().any(|u| u.fixture == id) {
                    id.push('x');
                }
                id
            });
            last = (universe, address);
            let unit = Unit {
                fixture,
                kind,
                universe,
                address,
            };
            units.insert(number, unit);
            address = address.saturating_add(channels);
        }
        let gone = self.set_patch(units)?;
        let what = match kind {
            Some(kind) => format!(" as {kind}"),
            None => " again".into(),
        };
        let place = match from == to {
            true => format!("unit {from} is patched{what} at {}.{}", at.0, at.1),
            false => format!(
                "units {from} to {to} are patched{what} from {}.{}, the last one at {}.{}",
                at.0, at.1, last.0, last.1
            ),
        };
        Ok(place + &gone)
    }

    fn unpatch(&mut self, args: &[&str]) -> Result<String, String> {
        let (from, to, rest) = range(args)?;
        if !rest.is_empty() {
            return Err("for example unpatch 25 thru 30".into());
        }
        let mut units = self.patch().clone();
        let before = units.len();
        units.retain(|n, _| !(from..=to).contains(n));
        let count = before - units.len();
        if count == 0 {
            return Err("there are no such units".into());
        }
        let gone = self.set_patch(units)?;
        Ok(format!("{count} units removed{gone}"))
    }

    /// Change the patch and forget what it has no place for.
    fn set_patch(&mut self, units: Units) -> Result<String, String> {
        rig::check(&units, &self.types)?;
        let (types, kinds) = (self.types.clone(), kinds(&units));
        let ids: BTreeSet<&String> = units.values().map(|u| &u.fixture).collect();
        let removed: Vec<String> = self
            .units
            .values()
            .filter(|id| !ids.contains(id))
            .cloned()
            .collect();
        self.edit(|s, _, _| {
            let fits = |key: &Key| takes(&kinds, &types, key);
            s.programmer.retain(|k, _| fits(k));
            let gone = s.show.cues.retain(fits);
            s.show.remove_units(&removed)?;
            s.show.patch = Some(units.clone());
            Ok(match gone {
                0 => String::new(),
                n => format!(". {n} values are gone from the cues, undo brings them back"),
            })
        })
    }

    /// The name of a type. `generic-` may be left out.
    fn kind(&self, word: &str) -> Result<String, String> {
        let word = word.to_lowercase();
        let known = |name: &String| self.types.contains_key(name);
        let names = [word.clone(), format!("generic-{word}")];
        names
            .into_iter()
            .find(known)
            .ok_or_else(|| format!("no type {word}. These exist:\n{}", self.type_list()))
    }

    fn type_list(&self) -> String {
        let line = |(name, p): (&String, &Profile)| {
            format!("{name}: {}, {} channels", p.label(), p.channels())
        };
        self.types.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    fn patch_list(&self) -> String {
        let line =
            |(n, u): (&u64, &Unit)| format!("unit {n}: {}.{} {}", u.universe, u.address, u.kind);
        let lines: Vec<String> = self.patch().iter().map(line).collect();
        if lines.is_empty() {
            return "no units, for example patch 1 thru 4 generic-rgb 1.1".into();
        }
        lines.join("\n")
    }

    fn swap(state: &mut State, from: &mut Vec<State>, to: &mut Vec<State>) -> Option<()> {
        to.push(std::mem::replace(state, from.pop()?));
        Some(())
    }

    fn select(&mut self, rest: &str) -> Result<String, String> {
        let spaced = rest.replace([',', '+'], " ").replace('-', " thru ");
        let words: Vec<&str> = spaced.split_whitespace().collect();
        if words == ["none"] {
            self.selection.clear();
            return Ok("no units selected".into());
        }
        let number = |w: &str| {
            w.parse::<u64>()
                .map_err(|_| format!("{w} is not a unit number or group"))
        };
        let mut found: Vec<&String> = Vec::new();
        if words == ["all"] {
            found.extend(self.units.values());
        } else {
            let mut rest = words.as_slice();
            while let [first, tail @ ..] = rest {
                if let Ok(group) = self.state.show.groups.get(&first.to_lowercase()) {
                    // The show may come from a rig with other units.
                    let known = self.units.values().filter(|u| group.contains(u));
                    let mut known: Vec<&String> = known.collect();
                    known.sort_by_key(|u| group.iter().position(|g| g == *u));
                    found.extend(known);
                    rest = tail;
                    continue;
                }
                let from = number(first)?;
                rest = tail;
                if let ["thru", tail @ ..] = rest {
                    let (last, tail) = tail.split_first().ok_or("thru needs a unit after it")?;
                    let to = number(last)?;
                    rest = tail;
                    // Numbers without a unit are skipped inside a range.
                    let range = self.units.range(from.min(to)..=from.max(to));
                    let mut ids: Vec<&String> = range.map(|(_, id)| id).collect();
                    if ids.is_empty() {
                        return Err(format!("no units from {from} to {to}"));
                    }
                    if from > to {
                        ids.reverse();
                    }
                    found.extend(ids);
                } else {
                    found.push(self.units.get(&from).ok_or(format!("no unit {from}"))?);
                }
            }
        }
        if found.is_empty() {
            return Err("which units? For example f 1 thru 12, or f all".into());
        }
        let mut selection: Vec<String> = Vec::new();
        for id in found {
            if !selection.contains(id) {
                selection.push(id.clone());
            }
        }
        self.selection = selection;
        Ok(format!("{} units selected", self.selection.len()))
    }

    fn groups(&self) -> String {
        let groups = &self.state.show.groups;
        let number = |id: &String| self.units.iter().find(|(_, u)| *u == id).map(|(n, _)| n);
        let line = |name: String| {
            let ids = groups.get(&name).unwrap_or_default();
            let numbers: Vec<String> = ids.iter().filter_map(number).map(text).collect();
            format!("{name}: {}", numbers.join(" "))
        };
        let lines: Vec<String> = groups.names().into_iter().map(line).collect();
        if lines.is_empty() {
            return "no groups".into();
        }
        lines.join("\n")
    }

    fn presets(&self) -> String {
        let line = |(name, preset): (&String, &show::Preset)| {
            let attributes: Vec<&str> = preset.keys().map(String::as_str).collect();
            format!("{name}: {}", attributes.join(" "))
        };
        let lines: Vec<String> = self.state.show.presets.iter().map(line).collect();
        if lines.is_empty() {
            return "no presets".into();
        }
        lines.join("\n")
    }

    fn list(&self) -> String {
        let cues = self.cues();
        let s = |us: i64| us as f64 / 1e6;
        let mut out: Vec<String> = Vec::new();
        for id in cues.order() {
            let mut line = format!("cue {}", cues.number(&id).unwrap_or(&id));
            if let Ok(Some(name)) = cues.name(&id) {
                line += &format!(" {name}");
            }
            line += &format!(
                ": {}",
                cues.changes(&id).map_or(String::new(), |c| count(c.keys()))
            );
            if let Ok(Some(t)) = cues.timing(&id) {
                let (up, down, delay) = (s(t.up_us), s(t.down_us), s(t.delay_us));
                line += &format!(", up {up} s, down {down} s, delay {delay} s");
            }
            if let Ok(Some(us)) = cues.follow_us(&id) {
                line += &format!(", next cue after {} s", s(us));
            }
            out.push(line);
        }
        if out.is_empty() {
            return "no cues".into();
        }
        out.join("\n")
    }
}

impl State {
    /// An effect value as it is now, from the programmer or the cues.
    fn param(&self, running: &Running, unit: &str, attribute: &str, p: Param) -> Option<u16> {
        let key = (unit.to_string(), p.of(attribute));
        let own = self.programmer.get(&key).map(|e| e.value);
        own.or_else(|| running.get(&key).copied())
    }

    fn put(&mut self, unit: &str, attribute: &str, p: Param, value: u16) {
        let entry = Entry {
            value,
            preset: None,
        };
        self.programmer
            .insert((unit.to_string(), p.of(attribute)), entry);
    }

    /// Start an effect or change what it does. If it already runs on all the
    /// units, it keeps its speed and spread.
    fn effect(
        &mut self,
        running: &Running,
        units: &[String],
        word: &str,
        attributes: &[&str],
        to: &str,
    ) -> Result<String, String> {
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let to = level(percent(to)?);
        let half = u16::MAX / 2 + 1;
        let all: Vec<(&String, &str)> = units
            .iter()
            .flat_map(|u| attributes.iter().map(move |&a| (u, a)))
            .collect();
        let on = |s: &State, (u, a): &(&String, &str)| {
            s.param(running, u, a, Param::Amount).unwrap_or(0) > 0
        };
        let keep = all.iter().all(|k| on(self, k));
        let speed = all.iter().find(|k| on(self, k));
        let speed = speed.and_then(|(u, a)| self.param(running, u, a, Param::Speed));
        let speed = speed.unwrap_or((NEW_SPEED * SPEED_UNIT) as u16);
        for (i, unit) in units.iter().enumerate() {
            for &a in attributes {
                let form = match word {
                    "ramp" => Form::Ramp,
                    "step" | "chase" => Form::Step,
                    "circle" if a == "pan" => Form::Cosine,
                    _ => Form::Sine,
                };
                if effects::is_position(a) {
                    self.put(unit, a, Param::Amount, to);
                } else {
                    self.put(unit, a, Param::Amount, u16::MAX);
                    self.put(unit, a, Param::To, to);
                }
                self.put(unit, a, Param::Form, form.code());
                match word {
                    "step" => self.put(unit, a, Param::Width, half),
                    // One unit at a time. Rounded up, so there is no gap.
                    "chase" => {
                        let width = 65536_usize.div_ceil(units.len().max(2));
                        let width = u16::try_from(width).unwrap_or(half);
                        self.put(unit, a, Param::Width, width);
                    }
                    _ => {}
                }
                let old = |s: &State, p| s.param(running, unit, a, p).filter(|_| keep);
                let phase = old(self, Param::Phase).unwrap_or(phase(i, units.len(), 100.0));
                let speed = old(self, Param::Speed).unwrap_or(speed);
                self.put(unit, a, Param::Phase, phase);
                self.put(unit, a, Param::Speed, speed);
                if let Some(beats) = old(self, Param::Beats) {
                    self.put(unit, a, Param::Beats, beats);
                }
            }
        }
        Ok(format!(
            "{word} on {} of {} units, {} BPM",
            attributes.join(" and "),
            units.len(),
            f64::from(speed) / SPEED_UNIT
        ))
    }

    /// The units that have each effect, in the order they are selected.
    fn effects(
        &self,
        running: &Running,
        units: &[String],
        only: Option<&str>,
    ) -> Result<BTreeMap<String, Vec<String>>, String> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for unit in units {
            let own = self.programmer.keys().chain(running.keys());
            let names = own.filter(|(u, _)| u == unit).filter_map(|(_, name)| {
                let (attribute, p) = effects::split(name)?;
                (p == Param::Amount).then_some(attribute)
            });
            for a in names.collect::<std::collections::BTreeSet<_>>() {
                let on = self.param(running, unit, a, Param::Amount).unwrap_or(0) > 0;
                if on && only.is_none_or(|o| o == a) {
                    out.entry(a.to_string()).or_default().push(unit.clone());
                }
            }
        }
        if out.is_empty() {
            return Err("the selected units have no such effect".into());
        }
        Ok(out)
    }

    fn adjust(
        &mut self,
        running: &Running,
        units: &[String],
        word: &str,
        only: Option<&str>,
        number: &str,
    ) -> Result<String, String> {
        let (min, max) = match word {
            "speed" => (0.1, MAX_SPEED),
            // At the fastest tempo, one beat is the fastest speed.
            "beats" => (1.0, 64.0),
            _ => (0.0, 1000.0),
        };
        let n = decimal(number, max)?;
        if n < min {
            return Err(format!("{word} goes from {min} to {max}"));
        }
        let value = (n * SPEED_UNIT).round() as u16;
        let found = self.effects(running, units, only)?;
        for (attribute, units) in &found {
            for (i, unit) in units.iter().enumerate() {
                match word {
                    "beats" => self.put(unit, attribute, Param::Beats, value),
                    "speed" => {
                        self.put(unit, attribute, Param::Speed, value);
                        if self.param(running, unit, attribute, Param::Beats).is_some() {
                            self.put(unit, attribute, Param::Beats, 0);
                        }
                    }
                    _ => {
                        let value = phase(i, units.len(), n);
                        self.put(unit, attribute, Param::Phase, value);
                    }
                }
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        let unit = match word {
            "speed" => " BPM",
            "beats" => "",
            _ => "%",
        };
        Ok(format!("{word} {n}{unit} on {}", names.join(" and ")))
    }

    /// End effects. One that is only in the programmer is taken out of it.
    fn stop(
        &mut self,
        running: &Running,
        units: &[String],
        only: Option<&str>,
    ) -> Result<String, String> {
        let found = self.effects(running, units, only)?;
        for (attribute, units) in &found {
            for unit in units {
                self.programmer.retain(|(u, name), _| {
                    u != unit || effects::split(name).is_none_or(|(a, _)| a != attribute)
                });
                let key = (unit.clone(), Param::Amount.of(attribute));
                if running.get(&key).is_some_and(|&v| v > 0) {
                    self.put(unit, attribute, Param::Amount, 0);
                }
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        Ok(format!("stopped {}", names.join(" and ")))
    }

    fn set(&mut self, units: &[String], attribute: &str, args: &[&str]) -> Result<String, String> {
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let levels: Vec<u16> = match args {
            ["dmx", n] => {
                let n: u8 = n
                    .parse()
                    .map_err(|_| format!("{n} is not a DMX value from 0 to 255"))?;
                vec![u16::from(n) << 8; units.len()]
            }
            [one] => vec![level(percent(one)?); units.len()],
            [first, "thru", last] => {
                let (a, b) = (percent(first)?, percent(last)?);
                let steps = (units.len() - 1).max(1) as f64;
                (0..units.len())
                    .map(|i| level(a + (b - a) * i as f64 / steps))
                    .collect()
            }
            _ => {
                return Err(format!(
                    "for example: {attribute} 50, or {attribute} 40 thru 60"
                ))
            }
        };
        for (id, level) in units.iter().zip(levels) {
            let entry = Entry {
                value: level,
                preset: None,
            };
            self.programmer
                .insert((id.clone(), attribute.to_string()), entry);
        }
        Ok(format!(
            "{attribute} {} on {} units",
            args.join(" "),
            units.len()
        ))
    }

    fn group(&mut self, word: &str, units: &[String]) -> Result<String, String> {
        let name = name(word)?;
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        self.show.groups.set(&name, units).map_err(text)?;
        Ok(format!("group {name} has {} units", units.len()))
    }

    /// Create or change a preset from the values that do not already come from
    /// a preset. They are then linked to it, so a cue stored from the
    /// programmer follows later changes.
    fn preset(&mut self, word: &str, units: &[String]) -> Result<String, String> {
        let name = name(word)?;
        let new = self.programmer.iter().filter(|(_, e)| e.preset.is_none());
        let new: BTreeMap<Key, u16> = new.map(|(k, e)| (k.clone(), e.value)).collect();
        if new.is_empty() {
            return Err("no new values in the programmer, set some first".into());
        }
        let preset = self.show.presets.entry(name.clone()).or_default();
        show::merge(preset, &new, units);
        for (key, entry) in &mut self.programmer {
            if entry.preset.as_ref().is_none_or(|p| *p == name) {
                entry.value = preset_value(preset, key).unwrap_or(entry.value);
                entry.preset = Some(name.clone());
            }
        }
        let changed = self
            .show
            .cues
            .update_links(&name, |k| preset_value(preset, k));
        Ok(format!(
            "preset {name} saved, {changed} values changed in cues"
        ))
    }

    /// Put a preset in the programmer for the selected units.
    fn recall(
        &mut self,
        word: &str,
        units: &[String],
        fits: impl Fn(&Key) -> bool,
    ) -> Result<String, String> {
        let name = word.to_lowercase();
        let preset = self.show.presets.get(&name);
        let preset = preset.ok_or_else(|| format!("no preset {name}"))?;
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let mut hit = 0;
        for unit in units {
            let mut any = false;
            for (attribute, level) in preset {
                let key = (unit.clone(), attribute.clone());
                if let Some(value) = level.get(unit).filter(|_| fits(&key)) {
                    let preset = Some(name.clone());
                    self.programmer.insert(key, Entry { value, preset });
                    any = true;
                }
            }
            hit += usize::from(any);
        }
        if hit == 0 {
            return Err(format!(
                "preset {name} has no values for the selected units"
            ));
        }
        Ok(format!("{name} on {hit} of {} units", units.len()))
    }

    fn delete(&mut self, what: &str, word: &str) -> Result<String, String> {
        let name = word.to_lowercase();
        match what {
            "cue" => {
                let id = self.cue(word)?;
                self.show.cues.delete_cue(&id).map_err(text)?;
                Ok(format!("cue {word} deleted, the other cues look the same"))
            }
            "group" => {
                let gone = self.show.groups.remove(&name);
                gone.map_err(|_| format!("no group {name}"))?;
                Ok(format!("group {name} deleted"))
            }
            "preset" => {
                let gone = self.show.presets.remove(&name);
                gone.ok_or_else(|| format!("no preset {name}"))?;
                self.show.cues.update_links(&name, |_| None);
                for entry in self.programmer.values_mut() {
                    entry.preset.take_if(|p| *p == name);
                }
                Ok(format!("preset {name} deleted, cues keep their values"))
            }
            _ => Err("delete cue NUMBER, delete group NAME or delete preset NAME".into()),
        }
    }

    fn renumber(&mut self, old: &str, new: &str) -> Result<String, String> {
        let id = self.cue(old)?;
        self.show.cues.renumber(&id, new).map_err(text)?;
        Ok(format!("cue {old} is now cue {new}"))
    }

    fn cue(&self, number: &str) -> Result<String, String> {
        let id = self.show.cues.find_number(number).map_err(text)?;
        id.ok_or_else(|| format!("no cue {number}"))
    }

    fn store(&mut self, number: &str) -> Result<String, String> {
        if self.programmer.is_empty() {
            return Err("the programmer is empty, set some values first".into());
        }
        let found = self.show.cues.find_number(number).map_err(text)?;
        let what = if found.is_some() { "updated" } else { "stored" };
        let id = match found {
            Some(id) => id,
            None => {
                // An old cue may have this id after a renumber.
                let mut id = format!("cue-{number}");
                while self.show.cues.number(&id).is_ok() {
                    id.push('x');
                }
                self.show.cues.add_cue(&id, number, &[]).map_err(text)?;
                id
            }
        };
        for ((unit, attribute), entry) in &self.programmer {
            let cues = &mut self.show.cues;
            cues.set_value(&id, unit, attribute, i64::from(entry.value), false)
                .map_err(text)?;
            if let Some(preset) = &entry.preset {
                cues.link(&id, unit, attribute, preset).map_err(text)?;
            }
        }
        Ok(format!(
            "cue {number} {what} with {}. The programmer still overrides the cues until clear",
            count(self.programmer.keys())
        ))
    }

    fn time(&mut self, number: &str, times: &[&str]) -> Result<String, String> {
        let id = self.cue(number)?;
        let times: Vec<i64> = times.iter().map(|t| seconds(t)).collect::<Result<_, _>>()?;
        let old = self.show.cues.timing(&id).map_err(text)?;
        let timing = FadeSettings {
            up_us: times[0],
            down_us: *times.get(1).unwrap_or(&times[0]),
            delay_us: *times.get(2).unwrap_or(&old.map_or(0, |t| t.delay_us)),
            curve: old.map_or(Curve::Linear, |t| t.curve),
        };
        self.show.cues.set_timing(&id, Some(timing)).map_err(text)?;
        Ok(format!("time set for cue {number}"))
    }

    fn name(&mut self, number: &str, name: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(format!("a name has at most {MAX_NAME} characters"));
        }
        let name = Some(name).filter(|n| !n.is_empty());
        self.show.cues.set_name(&id, name).map_err(text)?;
        Ok(match name {
            Some(name) => format!("cue {number} is named {name}"),
            None => format!("cue {number} has no name"),
        })
    }

    fn follow(&mut self, number: &str, time: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        let follow = match time {
            "off" => None,
            t => Some(seconds(t)?),
        };
        self.show.cues.set_follow(&id, follow).map_err(text)?;
        Ok(format!("follow set for cue {number}"))
    }
}
