//! Edits a cue list from text commands: select units, set values in the
//! programmer, store them in cues, undo.
//!
//! Units are named by fixture number, values are in percent. Nothing here
//! plays or sends anything; [`crate::runner`] shows the result.

use std::collections::BTreeMap;
use std::fmt::Display;

use crate::cues::CueList;
use crate::fade::{Curve, FadeSettings};
use crate::playback::Key;
use crate::show::{self, preset_value, Show};

pub const HELP: &str = "f 1 thru 12: select units (also f all, f 1 5 9) | dimmer 50: set percent | pan 40 thru 60: spread
colour_wheel_1 dmx 43: set a DMX value | attributes: list names | clear: empty the programmer
store NUMBER: save the programmer in a cue | time NUMBER UP [DOWN [DELAY]] | follow NUMBER SECONDS (or off)
group NAME: name the selected units, then f NAME | preset NAME: name the programmer values, then use NAME
delete cue NUMBER (or group NAME, preset NAME) | renumber OLD NEW
list: show the cues | groups | presets | undo | redo";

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
    /// Fixture number to stable id.
    units: BTreeMap<u64, String>,
    /// Attributes that can be set.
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

impl Editor {
    pub fn new(units: BTreeMap<u64, String>, attributes: Vec<String>, show: Show) -> Editor {
        Editor {
            units,
            attributes,
            selection: Vec::new(),
            state: State {
                show,
                programmer: BTreeMap::new(),
            },
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            last_gesture: None,
        }
    }

    pub fn show(&self) -> &Show {
        &self.state.show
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
    pub fn command(&mut self, word: &str, rest: &str) -> Option<Result<String, String>> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let result = match (word, args.as_slice()) {
            ("f", _) => self.select(rest),
            ("attributes", []) => Ok(self.attributes.join(" ")),
            ("list", []) => Ok(self.list()),
            ("groups", []) => Ok(self.groups()),
            ("presets", []) => Ok(self.presets()),
            ("group", [name]) => self.edit(|s, selection, _| s.group(name, selection)),
            ("preset", [name]) => self.edit(|s, _, units| s.preset(name, units)),
            ("use", [name]) => self.edit(|s, selection, _| s.recall(name, selection)),
            ("delete", [what, name]) => self.edit(|s, _, _| s.delete(what, name)),
            ("renumber", [old, new]) => self.edit(|s, _, _| s.renumber(old, new)),
            ("undo", []) => {
                self.last_gesture = None;
                Self::swap(&mut self.state, &mut self.undo, &mut self.redo)
                    .map(|_| "undone".into())
                    .ok_or("nothing to undo".into())
            }
            ("redo", []) => {
                self.last_gesture = None;
                Self::swap(&mut self.state, &mut self.redo, &mut self.undo)
                    .map(|_| "done again".into())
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
            ("follow", [number, time]) => self.edit(|s, _, _| s.follow(number, time)),
            (
                "store" | "time" | "follow" | "group" | "preset" | "use" | "delete" | "renumber",
                _,
            ) => Err(format!("wrong use of {word}\n{HELP}")),
            _ if self.attributes.iter().any(|a| a == word) => {
                self.edit(|s, selection, _| s.set(selection, word, &args))
            }
            _ => return None,
        };
        Some(result)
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
            if self.gesture.is_none() || self.gesture != self.last_gesture {
                self.undo.push(old);
            }
            self.last_gesture = self.gesture;
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        Ok(reply)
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
            line += &format!(": {} values", cues.changes(&id).map_or(0, |c| c.len()));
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
    fn recall(&mut self, word: &str, units: &[String]) -> Result<String, String> {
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
                if let Some(value) = level.get(unit) {
                    let preset = Some(name.clone());
                    self.programmer
                        .insert((unit.clone(), attribute.clone()), Entry { value, preset });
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
            "cue {number} {what} with {} values. The programmer still overrides the cues until clear",
            self.programmer.len()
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
