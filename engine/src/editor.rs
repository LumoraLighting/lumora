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

pub const HELP: &str = "f 1 thru 12: select units (also f all, f 1 5 9) | dimmer 50: set percent | pan 40 thru 60: spread
colour_wheel_1 dmx 43: set a DMX value | attributes: list names | clear: empty the programmer
store NUMBER: save the programmer in a cue | time NUMBER UP [DOWN [DELAY]] | follow NUMBER SECONDS (or off)
list: show the cues | undo | redo";

const MAX_UNDO: usize = 200;

#[derive(Clone, PartialEq)]
struct State {
    cues: CueList,
    programmer: BTreeMap<Key, u16>,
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
}

fn text(e: impl Display) -> String {
    e.to_string()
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
    pub fn new(units: BTreeMap<u64, String>, attributes: Vec<String>, cues: CueList) -> Editor {
        Editor {
            units,
            attributes,
            selection: Vec::new(),
            state: State {
                cues,
                programmer: BTreeMap::new(),
            },
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn cues(&self) -> &CueList {
        &self.state.cues
    }

    /// Values set but not cleared. They override the cues.
    pub fn programmer(&self) -> &BTreeMap<Key, u16> {
        &self.state.programmer
    }

    /// Run a command, or return `None` if it is not an editing command. A
    /// failed command changes nothing.
    pub fn command(&mut self, word: &str, rest: &str) -> Option<Result<String, String>> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let result = match (word, args.as_slice()) {
            ("f", _) => self.select(rest),
            ("attributes", []) => Ok(self.attributes.join(" ")),
            ("list", []) => Ok(self.list()),
            ("undo", []) => Self::swap(&mut self.state, &mut self.undo, &mut self.redo)
                .map(|_| "undone".into())
                .ok_or("nothing to undo".into()),
            ("redo", []) => Self::swap(&mut self.state, &mut self.redo, &mut self.undo)
                .map(|_| "done again".into())
                .ok_or("nothing to redo".into()),
            ("clear", []) => self.edit(|s, _| {
                s.programmer.clear();
                Ok("programmer is empty".into())
            }),
            ("store", [number]) => self.edit(|s, _| s.store(number)),
            ("time", [number, times @ ..]) if (1..=3).contains(&times.len()) => {
                self.edit(|s, _| s.time(number, times))
            }
            ("follow", [number, time]) => self.edit(|s, _| s.follow(number, time)),
            ("store" | "time" | "follow", _) => Err(format!("wrong use of {word}\n{HELP}")),
            _ if self.attributes.iter().any(|a| a == word) => {
                self.edit(|s, selection| s.set(selection, word, &args))
            }
            _ => return None,
        };
        Some(result)
    }

    /// Apply a change to a copy, and keep it with an undo step if it worked.
    fn edit(
        &mut self,
        change: impl FnOnce(&mut State, &[String]) -> Result<String, String>,
    ) -> Result<String, String> {
        let mut new = self.state.clone();
        let reply = change(&mut new, &self.selection)?;
        if new != self.state {
            self.undo.push(std::mem::replace(&mut self.state, new));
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
        let number = |w: &str| {
            w.parse::<u64>()
                .map_err(|_| format!("{w} is not a unit number"))
        };
        let mut found: Vec<&String> = Vec::new();
        if words == ["all"] {
            found.extend(self.units.values());
        } else {
            let mut rest = words.as_slice();
            while let [first, tail @ ..] = rest {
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

    fn list(&self) -> String {
        let cues = &self.state.cues;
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
            self.programmer
                .insert((id.clone(), attribute.to_string()), level);
        }
        Ok(format!(
            "{attribute} {} on {} units",
            args.join(" "),
            units.len()
        ))
    }

    fn cue(&self, number: &str) -> Result<String, String> {
        let id = self.cues.find_number(number).map_err(text)?;
        id.ok_or_else(|| format!("no cue {number}"))
    }

    fn store(&mut self, number: &str) -> Result<String, String> {
        if self.programmer.is_empty() {
            return Err("the programmer is empty, set some values first".into());
        }
        let found = self.cues.find_number(number).map_err(text)?;
        let what = if found.is_some() { "updated" } else { "stored" };
        let id = match found {
            Some(id) => id,
            None => {
                // An old cue may have this id after a renumber.
                let mut id = format!("cue-{number}");
                while self.cues.number(&id).is_ok() {
                    id.push('x');
                }
                self.cues.add_cue(&id, number, &[]).map_err(text)?;
                id
            }
        };
        for ((unit, attribute), &v) in &self.programmer {
            self.cues
                .set_value(&id, unit, attribute, i64::from(v), false)
                .map_err(text)?;
        }
        Ok(format!(
            "cue {number} {what} with {} values. The programmer still overrides the cues until clear",
            self.programmer.len()
        ))
    }

    fn time(&mut self, number: &str, times: &[&str]) -> Result<String, String> {
        let id = self.cue(number)?;
        let times: Vec<i64> = times.iter().map(|t| seconds(t)).collect::<Result<_, _>>()?;
        let old = self.cues.timing(&id).map_err(text)?;
        let timing = FadeSettings {
            up_us: times[0],
            down_us: *times.get(1).unwrap_or(&times[0]),
            delay_us: *times.get(2).unwrap_or(&old.map_or(0, |t| t.delay_us)),
            curve: old.map_or(Curve::Linear, |t| t.curve),
        };
        self.cues.set_timing(&id, Some(timing)).map_err(text)?;
        Ok(format!("time set for cue {number}"))
    }

    fn follow(&mut self, number: &str, time: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        let follow = match time {
            "off" => None,
            t => Some(seconds(t)?),
        };
        self.cues.set_follow(&id, follow).map_err(text)?;
        Ok(format!("follow set for cue {number}"))
    }
}
