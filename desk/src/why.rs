//! Why a unit looks as it does, for people to read.
//!
//! The engine knows what wants something for each attribute, see
//! [`lumora_engine::wire::Why`], and the show knows what those things are called.

use std::collections::BTreeMap;

use lumora_engine::cells;
use lumora_engine::effects::{offset_of, Form, Param};
use lumora_engine::masters::Does;
use lumora_engine::playback::{Key, Mix, NORMAL};
use lumora_engine::profile::{Physical, DIMMER};
use lumora_engine::wire::{Look, Origin, Source, Why};
use serde_json::{json, Value};

use crate::editor::{call_cue, call_hand, call_list, real_text, Editor};
use crate::hands::{Entry, Hand};

const FULL: u16 = u16::MAX;

pub fn percent(level: u16) -> String {
    let tenths = (f64::from(level) / 65.535).round();
    format!("{}%", tenths / 10.0)
}

/// For the page.
pub fn physical(p: Physical) -> Value {
    let (from, to) = p.ends();
    json!({"from": from, "to": to, "unit": p.unit().name()})
}

struct Teller<'a> {
    editor: &'a Editor,
    look: &'a Look,
    unit: &'a str,
    /// The values of the effects that run, and the ids of the library effects
    /// that there is no room for.
    running: &'a BTreeMap<Key, u16>,
    left_out: &'a [String],
}

impl Teller<'_> {
    fn physical(&self, attribute: &str) -> Option<Physical> {
        self.editor.profile(self.unit)?.physical(attribute)
    }

    /// `, preset 3 Blue` if the value is from one.
    fn preset(&self, id: Option<String>) -> String {
        let Some(id) = id else {
            return String::new();
        };
        let show = self.editor.show();
        if let Some(p) = show.presets.get(&id) {
            return format!(", preset {} {}", p.about.exact(), p.about.name);
        }
        if let Some((family, _, p)) = show.palettes.iter().find(|(_, key, _)| *key == &id) {
            return format!(
                ", {} palette {} {}",
                family.word(),
                p.about.exact(),
                p.about.name
            );
        }
        if let Some(rule) = show.group_recipes.rules.get(&id) {
            if let Some(g) = show.groups.get(&rule.group) {
                return format!(", group {} {} (reference)", g.about.exact(), g.about.name);
            }
        }
        String::new()
    }

    /// The library effect that moves this attribute, if it is one.
    fn library(&self, attribute: &str) -> Option<String> {
        let value = |param: Param| {
            let key = (self.unit.to_string(), param.of(attribute));
            let held = self.editor.holders(&key);
            let held = held.first().map(|(_, _, entry)| entry.value);
            held.or_else(|| self.running.get(&key).copied())
        };
        if value(Param::Form) != Some(Form::Library.code()) {
            return None;
        }
        let Some((id, about)) = self.editor.library_effect(value(Param::Effect)?) else {
            return Some("a deleted library effect is here and moves nothing, from".into());
        };
        let called = format!("library effect {} {}", about.number, about.name);
        Some(match self.left_out.contains(id) {
            true => format!("{called} is not played, as there is no room for it"),
            false => format!("{called} moves it"),
        })
    }

    fn hand(&self, (number, hand, entry): &(u64, &Hand, &Entry)) -> String {
        let mut out = match self.editor.hands().0.len() > 1 || hand.name.is_some() {
            true => format!("set by hand in {}", call_hand(*number, hand)),
            false => "set by hand".to_string(),
        };
        out += &self.preset(entry.preset.clone());
        if hand.priority != NORMAL {
            out += &format!(", priority {}", hand.priority);
        }
        out
    }

    fn source(&self, attribute: &str, s: &Source) -> String {
        let key: Key = (self.unit.to_string(), attribute.to_string());
        let mut out = match &s.from {
            Origin::Hand => match self.editor.holders(&key).first() {
                Some(held) => self.hand(held),
                None => "a programmer fades out".into(),
            },
            Origin::Plugin(name) => format!("plugin {name}"),
            Origin::List {
                number,
                cue,
                released,
                level,
            } => {
                // It was deleted, and its light fades out.
                let Some(list) = self.editor.show().lists.get(number) else {
                    return "a deleted cue list fades out".into();
                };
                let name = call_list(list);
                let now = self.look.lists.iter().find(|l| l.number == *number);
                let now = now.and_then(|l| l.current.as_ref());
                let now = now.filter(|id| list.cues.number(id).is_ok());
                let mut out = match (cue, now) {
                    _ if *released => format!("{name} lets go"),
                    (Some(cue), _) => {
                        let mut out = call_cue(list, cue);
                        if self.editor.show().lists.len() > 1 {
                            out += &format!(" in {name}");
                        }
                        if let Some(now) = now.filter(|now| *now != cue) {
                            let now = list.cues.number(now).unwrap_or(now);
                            out += &format!(", still in cue {now}");
                        }
                        out + &self.preset(list.cues.link_in(cue, &key))
                    }
                    (None, Some(_)) => format!("{name} gets ready for a later cue"),
                    (None, None) => format!("{name}, from a cue that is gone"),
                };
                let priority = self.editor.show().priority_for(list, attribute);
                if priority != NORMAL {
                    out += &format!(", priority {priority}");
                }
                if let (Mix::Own(f), true) = (&list.mix, Mix::is_for(attribute)) {
                    out += &format!(", mixes as {}", f.name());
                } else if Mix::is_for(attribute) {
                    out += match &list.mix {
                        Mix::Highest => ", the highest wins",
                        Mix::Lowest => ", the lowest wins",
                        Mix::Add => ", added to what is under it",
                        Mix::Subtract => ", taken from what is under it",
                        Mix::Multiply => ", scales what is under it",
                        Mix::Latest | Mix::Own(_) => "",
                    };
                }
                if *level < FULL {
                    out += &format!(", its level is {}", percent(*level));
                }
                for held in self.editor.show().held_list(self.look, *number) {
                    out += &format!(", {held}");
                }
                out
            }
        };
        if s.moving {
            out += ", on its way";
        }
        out
    }

    fn row(&self, why: &Why, all: &[Why]) -> Value {
        let key: Key = (self.unit.to_string(), why.attribute.clone());
        let source = |s: &Source| {
            let (from, released) = match &s.from {
                Origin::Hand => ("hand", self.editor.holders(&key).is_empty()),
                Origin::Plugin(_) => ("plugin", false),
                Origin::List { released, .. } => ("list", *released),
            };
            json!({
                "from": from,
                "text": self.source(&why.attribute, s),
                "value": (!released).then_some(s.value),
                "cover": s.cover,
            })
        };
        let mut then = Vec::new();
        for offset in &why.offset {
            let from = self.source(&Param::Offset.of(&why.attribute), offset);
            let by = f64::from(offset_of(offset.value)) / f64::from(FULL);
            if by == 0.0 {
                then.push(format!("an offset goes away: {from}"));
                continue;
            }
            let percent = (by * 1000.0).round() / 10.0;
            let real = self.physical(&why.attribute).map(|p| {
                let (from, to) = p.ends();
                let by = by * (to - from);
                let sign = if by > 0.0 { "+" } else { "" };
                format!(", {sign}{}", real_text(by, p.unit()))
            });
            let real = real.unwrap_or_default();
            then.push(format!("an offset of {percent:+}%{real}: {from}"));
        }
        if let Some(effect) = why.effect.last() {
            let from = self.source(&format!("{}.amount", why.attribute), effect);
            let what = self.library(&why.attribute);
            let what = what.unwrap_or_else(|| "an effect moves it".into());
            then.push(format!("{what}: {from}"));
        }
        let show = self.editor.show();
        for does in [Does::Effects, Does::Speed, Does::Values] {
            if does == Does::Values || !why.effect.is_empty() {
                let mut held = show.held(self.look, &key, does);
                // Those over the dimmer of the whole unit are told there.
                if does == Does::Values && !why.scaled_by.is_empty() {
                    let whole = (key.0.clone(), DIMMER.to_string());
                    let there = show.held(self.look, &whole, does);
                    held.retain(|h| !there.contains(h));
                }
                then.extend(held);
            }
        }
        if why.attribute == DIMMER {
            let masters = show.engine_masters();
            let (free, lit) = (
                masters.free.contains(self.unit),
                masters.lit.contains(self.unit),
            );
            if self.look.blackout && !lit {
                then.push("blackout holds it at 0%".into());
            } else if self.look.master < FULL && !free {
                then.push(format!("the master is at {}", percent(self.look.master)));
            }
        }
        for by in &why.scaled_by {
            let level = all.iter().find(|w| w.attribute == *by);
            let level = level.map_or(FULL, |w| w.output);
            then.push(format!("{by} at {} scales it", percent(level)));
        }
        if why.inverted {
            then.push("the lamp counts it the other way".into());
        }
        // The engine only knows the programmer that wins.
        let covered = |s: &Source| {
            let holders = match s.from {
                Origin::Hand => self.editor.holders(&key),
                _ => Vec::new(),
            };
            let row = |held: &(u64, &Hand, &Entry)| {
                json!({
                    "from": "hand",
                    "text": self.hand(held),
                    "value": held.2.value,
                    "cover": FULL,
                })
            };
            holders.iter().skip(1).map(row).collect::<Vec<_>>()
        };
        let sources = why.sources.iter().rev();
        let sources = sources.flat_map(|s| [vec![source(s)], covered(s)].concat());
        json!({
            "attribute": why.attribute,
            "default": why.default,
            "physical": self.physical(&why.attribute).map(physical),
            // The one that wins first.
            "sources": sources.collect::<Vec<_>>(),
            "plain": why.plain,
            "then": then,
            "output": why.output,
            "channels": why.channels,
        })
    }
}

/// Every attribute of the unit, or of one of its cells with those of the whole
/// unit. Levels are 0 to 65535.
pub fn view(
    editor: &Editor,
    look: &Look,
    (unit, cell): (&str, Option<u64>),
    why: &[Why],
    (running, left_out): (&BTreeMap<Key, u16>, &[String]),
) -> Vec<Value> {
    let teller = Teller {
        editor,
        look,
        unit,
        running,
        left_out,
    };
    let mine = |w: &&Why| match (cell, cells::split(&w.attribute)) {
        (Some(cell), Some((_, of))) => cell == of,
        _ => true,
    };
    let rows = why.iter().filter(mine);
    rows.map(|w| teller.row(w, why)).collect()
}

/// One line for each attribute that something holds, or for the one that is
/// asked for.
pub fn text(editor: &Editor, unit: &str, rows: &[Value], only: Option<&str>) -> Vec<String> {
    let level = |v: &Value| v.as_u64().map_or(0, |v| v as u16);
    let texts = |v: &Value| -> Vec<String> {
        let all = v.as_array().into_iter().flatten();
        all.filter_map(|t| t.as_str().map(str::to_string)).collect()
    };
    let line = |row: &Value| {
        let name = row["attribute"].as_str()?;
        let sources = row["sources"].as_array()?;
        let wanted = match only {
            Some(only) => name == only || cells::split(name).is_some_and(|(a, _)| a == only),
            None => !sources.is_empty() || row["output"] != row["default"],
        };
        if !wanted {
            return None;
        }
        let physical = editor.profile(unit).and_then(|p| p.physical(name));
        let shown = |v: &Value| {
            let level = level(v);
            let real = physical.map(|p| format!(", {}", real_text(p.at(level), p.unit())));
            percent(level) + &real.unwrap_or_default()
        };
        let mut parts: Vec<String> = Vec::new();
        for (i, s) in sources.iter().enumerate() {
            let mut part = s["text"].as_str()?.to_string();
            if !s["value"].is_null() {
                part += &format!(" ({})", shown(&s["value"]));
            }
            parts.push(match i {
                0 => part,
                _ => format!("over {part}"),
            });
        }
        if sources.is_empty() {
            parts.push("nothing sets it, so it is as the lamp starts".into());
        }
        parts.extend(texts(&row["then"]));
        let channels = row["channels"].as_array()?.iter();
        let channels: Vec<String> = channels
            .map(|c| format!("{}.{} = {}", c[0], c[1], c[2]))
            .collect();
        if !channels.is_empty() {
            parts.push(format!("DMX {}", channels.join(", ")));
        }
        Some(format!(
            "{name} {}: {}",
            shown(&row["output"]),
            parts.join("; ")
        ))
    };
    rows.iter().filter_map(line).collect()
}
