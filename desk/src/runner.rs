//! Turns text commands into edits of the show and orders to the engine, and
//! describes both for a control page.
//!
//! The engine plays and sends; see `lumora_engine::stage`. It usually is a
//! program of its own. Tests, and the check of a show before it is played, have
//! one in here instead and give it the time.
//!
//! Editing commands go to the [`Editor`]. What the engine plays then follows:
//! programmer values show at once, and so does an edit of the current cue.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Display;

use lumora_engine::cells;
use lumora_engine::client::Client;
use lumora_engine::cues::CueList;
use lumora_engine::effects::SPEED_UNIT;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::output::Output;
use lumora_engine::playback::{Key, Playback};
use lumora_engine::profile::{Frame, Profile, Transition, Values};
use lumora_engine::rig::{self, Rig, Types, Units};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{
    decode, encode, Address, Answer, Ask, Do, Edit, Look, Patched, Plugin, Plugins, Request, Rights,
};
use serde_json::{json, Value};

use crate::editor::{self, Editor, Target};
use crate::show::Show;

pub const HELP: &str =
    "Enter or g: go | b: back | c NUMBER: go to cue | p: pause or resume | r: release | s: status | tap, or tempo BPM: the beat for effects | one: this is the first beat | blackout: off or back on | master PERCENT | save [FILE] | q: quit | plugins | help: editing commands";

const PLUGIN: &str = "plugin NAME, and what it may do: play, values, master, or nothing to only look. plugin NAME off puts it out";

/// Commands that depend on the effects in the cues that are playing.
const EFFECTS: [&str; 9] = [
    "wave", "ramp", "step", "chase", "circle", "speed", "beats", "spread", "stop",
];

/// An engine that speaks the same version never gives another kind of answer.
const ODD: &str = "the engine gave an answer that does not fit";

/// Attributes that a control page draws on each unit, where it has them.
const ON_UNIT: [&str; 11] = [
    "dimmer",
    "white",
    "cyan",
    "magenta",
    "yellow",
    "cto",
    "colour_wheel_1",
    "colour_wheel_2",
    "pan",
    "tilt",
    "zoom",
];

/// The first ones are what is drawn on a cell.
const CELL_COLOURS: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    /// Save [`Runner::show`], to this file if one is given, and call
    /// [`Runner::saved`] when that worked.
    Save(Option<String>),
    Quit,
    /// Tell a plugin how to reach the engine, or that it may not any more.
    Plugin(String, Option<Address>),
}

/// The engine: a program of its own, or one in here that is given the time.
enum Link {
    Here(Box<Stage>),
    There(Client),
}

/// Everything that is said to an engine in here is also written and read once
/// in debug builds, so that tests notice what would not survive it.
fn as_sent<T: serde::Serialize + serde::de::DeserializeOwned + PartialEq>(
    message: T,
) -> Result<T, String> {
    if !cfg!(debug_assertions) {
        return Ok(message);
    }
    let read = decode(&encode(&message)?)?;
    assert!(
        read == message,
        "changed on the way: {:?}",
        encode(&message)
    );
    Ok(read)
}

impl Link {
    fn ask(&self, ask: Ask, now_us: i64) -> Result<Answer, String> {
        match self {
            Link::Here(stage) => as_sent(stage.ask(&as_sent(ask)?, now_us)?),
            Link::There(client) => client.request(&Request::Ask(ask)),
        }
    }

    fn act(&mut self, what: Do, now_us: i64) -> Result<Answer, String> {
        match self {
            Link::Here(stage) => as_sent(stage.act(as_sent(what)?, now_us)?),
            Link::There(client) => client.request(&Request::Do(what)),
        }
    }

    fn plugins(&self, what: Plugins) -> Result<Answer, String> {
        match self {
            Link::Here(_) => Err("plugins need an engine that runs by itself".into()),
            Link::There(client) => client.request(&Request::Plugins(what)),
        }
    }
}

/// The parts of the show that the engine has.
#[derive(Default)]
struct Sent {
    /// The revision of the editor that this was.
    revision: Option<u64>,
    cues: CueList,
    patch: Option<Units>,
    values: BTreeMap<Key, u16>,
}

pub struct Runner {
    link: Link,
    sent: Sent,
    /// As the engine last told.
    universes: Vec<i64>,
    editor: Editor,
    /// The show as last loaded or saved.
    saved: Show,
    /// For release, and for cues without their own timing.
    fade: FadeSettings,
}

fn text(e: impl Display) -> String {
    e.to_string()
}

impl Runner {
    /// Load a rig where every fixture uses the same profile.
    pub fn load(
        patch: &str,
        fixtures: &str,
        profile: &str,
        show: &str,
        fade_us: i64,
    ) -> Result<Runner, String> {
        let profile = Profile::loads(profile).map_err(|e| format!("profile: {e}"))?;
        let types = Types::from([("unit".to_string(), profile)]);
        let rig = Rig::of_one_type(patch, fixtures, "unit", types)?;
        Runner::open(rig, show, fade_us)
    }

    /// Open a show. It uses the units of `rig` until it has a patch of its own.
    /// Every cue is tried first, so a cue that cannot play is found here and not
    /// in a show.
    pub fn open(rig: Rig, show: &str, fade_us: i64) -> Result<Runner, String> {
        let show = Show::loads(show)?;
        let cues = &show.cues;
        let patch = show.patch.clone().unwrap_or_else(|| rig.units.clone());
        rig::check(&patch, &rig.types)?;
        for (name, preset) in &show.presets {
            let known = |a: &String| rig.types.values().any(|p| rig::reaches(p, a));
            if let Some(a) = preset.keys().find(|a| !known(a)) {
                return Err(format!("preset {name}: {a} cannot be set"));
            }
        }
        let playback = || rig::renderer(&patch, &rig.types).map(Playback::new);
        let fade = FadeSettings {
            delay_us: 0,
            up_us: fade_us,
            down_us: fade_us,
            curve: Curve::Linear,
        };
        if fade_us < 0 {
            return Err("fade time must not be negative".into());
        }
        let mut trial = playback()?;
        for id in &cues.order() {
            trial
                .goto(cues, id, 0, fade)
                .map_err(|e| format!("cue {}: {e}", cues.number(id).unwrap_or(id)))?;
        }
        let tempo = show.tempo;
        let mut runner = Runner {
            link: Link::Here(Box::new(Stage::new()?)),
            sent: Sent::default(),
            universes: Vec::new(),
            saved: show.clone(),
            editor: Editor::new(rig, show),
            fade,
        };
        runner.tell(0)?;
        runner.link.act(Do::Tempo(tempo), 0)?;
        Ok(runner)
    }

    /// Go over to an engine that runs as a program of its own. If it already
    /// plays, from an earlier desk, it goes on, and its values come here.
    pub fn connect(&mut self, client: Client) -> Result<(), String> {
        let tempo = self.tempo(0);
        let loaded = client.welcome.loaded;
        self.link = Link::There(client);
        self.sent = Sent::default();
        if loaded {
            let Answer::Programmer(values) = self.link.ask(Ask::Programmer, 0)? else {
                return Err(ODD.into());
            };
            let values = values.into_iter().map(|(u, a, v)| ((u, a), v));
            self.editor.hold(values);
        }
        self.tell(0)?;
        if !loaded {
            self.link.act(Do::Tempo(tempo), 0)?;
        }
        Ok(())
    }

    pub fn universes(&self) -> &[i64] {
        &self.universes
    }

    /// Send frames of the engine in here through `output` from now on. It must
    /// be enabled.
    pub fn attach(&mut self, output: Output) -> Result<(), String> {
        match &mut self.link {
            Link::Here(stage) => stage.attach(output),
            Link::There(_) => Err("the engine has its own output".into()),
        }
    }

    /// Add a type that units can be patched as.
    pub fn add_type(&mut self, name: &str, profile: Profile) -> Result<(), String> {
        self.editor.add_type(name, profile)
    }

    /// Frames of the engine in here.
    pub fn frames(&self) -> &[Frame] {
        match &self.link {
            Link::Here(stage) => stage.frames(),
            Link::There(_) => &[],
        }
    }

    /// The next frame of the engine in here. Another one does it by itself.
    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        match &mut self.link {
            Link::Here(stage) => stage.tick(now_us),
            Link::There(_) => Ok(()),
        }
    }

    /// End the engine and what it sends.
    pub fn stop(&mut self) -> Result<(), String> {
        self.link.act(Do::Stop, 0).map(|_| ())
    }

    pub fn look(&self, now_us: i64) -> Result<Look, String> {
        match self.link.ask(Ask::Look, now_us)? {
            Answer::Look(look) => Ok(look),
            _ => Err(ODD.into()),
        }
    }

    /// The tempo now, or that of the show if the engine does not say.
    fn tempo(&self, now_us: i64) -> u16 {
        match &self.link {
            Link::Here(stage) => stage.tempo(),
            Link::There(_) => match self.look(now_us) {
                Ok(look) => look.tempo,
                Err(_) => self.editor.show().tempo,
            },
        }
    }

    fn cues(&self) -> &CueList {
        self.editor.cues()
    }

    /// The show as text, for saving. It takes the tempo along, but a new tempo
    /// alone does not make the show unsaved.
    pub fn show(&self) -> String {
        self.snapshot().dumps()
    }

    /// The show as it is now, to turn into text somewhere else.
    pub fn snapshot(&self) -> Show {
        let mut show = self.editor.show().clone();
        show.tempo = self.tempo(0);
        show
    }

    pub fn saved(&mut self) {
        self.saved = self.editor.show().clone();
    }

    /// Another number means that the show may have changed.
    pub fn revision(&self) -> u64 {
        self.editor.revision()
    }

    /// Go on with changes that were not saved, from [`Runner::show`] of an
    /// earlier run. Undo goes back to the saved show. Check first that they
    /// can be loaded with this rig.
    pub fn recover(&mut self, show: &str, now_us: i64) -> Result<(), String> {
        let show = Show::loads(show)?;
        self.link.act(Do::Tempo(show.tempo), now_us)?;
        self.editor.replace(show);
        self.tell(now_us)
    }

    pub fn is_saved(&self) -> bool {
        self.saved == *self.editor.show()
    }

    /// Run one command line. A failed command changes nothing.
    pub fn command(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        // First of all, so that no other problem can stand in the way.
        if let Some(what) = darken(word, rest.trim()) {
            let Answer::Dark { blackout, master } = self.link.act(what?, now_us)? else {
                return Err(ODD.into());
            };
            let dark = dark(blackout, master);
            return Ok(Reply::Text(dark.unwrap_or("full light".into())));
        }
        if let Link::Here(stage) = &mut self.link {
            stage.advance(now_us)?;
        }
        let what = match (word, rest.trim()) {
            ("" | "g", "") => Some(Do::Go),
            ("b", "") => Some(Do::Back),
            ("c", number) if !number.is_empty() => {
                let found = self.cues().find_number(number).map_err(text)?;
                Some(Do::Goto(found.ok_or_else(|| format!("no cue {number}"))?))
            }
            ("r", "") => Some(Do::Release),
            ("p", "") => Some(Do::Pause),
            ("s", "") => None,
            ("tap", "") => {
                let answer = self.link.act(Do::Tap, now_us)?;
                return Ok(Reply::Text(match answer {
                    Answer::Tapped(true) => self.tempo_text(now_us),
                    _ => "beat is here, tap on to set the tempo".into(),
                }));
            }
            ("one", "") => {
                self.link.act(Do::One, now_us)?;
                return Ok(Reply::Text("this is beat 1".into()));
            }
            // With a cue number first, it is an edit.
            ("tempo", bpm) if !bpm.contains(' ') => {
                self.link.act(Do::Tempo(editor::tempo(bpm)?), now_us)?;
                return Ok(Reply::Text(self.tempo_text(now_us)));
            }
            ("save", "") => return Ok(Reply::Save(None)),
            ("save", file) => return Ok(Reply::Save(Some(file.to_string()))),
            ("plugins", "") => return self.plugins().map(Reply::Text),
            ("plugin", words) => return self.plugin(words),
            ("help", "") => return Ok(Reply::Text(format!("{HELP}\n{}", editor::HELP))),
            ("q", "") if !self.is_saved() => {
                return Err("the show is not saved. Use save, or q! to quit without saving".into())
            }
            ("q" | "q!", "") => return Ok(Reply::Quit),
            (_, rest) => return self.change(word, rest, now_us).map(Reply::Text),
        };
        if let Some(what) = what {
            self.link.act(what, now_us)?;
        }
        self.status(now_us).map(Reply::Text)
    }

    /// `NAME`, what it may do, or `NAME off`.
    fn plugin(&self, words: &str) -> Result<Reply, String> {
        let mut words = words.split_whitespace();
        let name = words.next().ok_or(PLUGIN)?.to_lowercase();
        // It is also the name of a file.
        let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if name.len() > 32 || !name.chars().all(fits) {
            return Err("a plugin name has at most 32 letters a to z, digits, - and _".into());
        }
        let words: Vec<&str> = words.collect();
        if words == ["off"] {
            self.link.plugins(Plugins::Dismiss(name.clone()))?;
            return Ok(Reply::Plugin(name, None));
        }
        let mut may = Rights::default();
        for word in words {
            match word {
                "look" => {}
                "play" => may.play = true,
                "values" => may.values = true,
                "master" => may.master = true,
                _ => return Err(PLUGIN.into()),
            }
        }
        let admit = Plugins::Admit(Plugin {
            name: name.clone(),
            may,
        });
        match self.link.plugins(admit)? {
            Answer::Address(address) => Ok(Reply::Plugin(name, Some(address))),
            _ => Err(ODD.into()),
        }
    }

    fn plugins(&self) -> Result<String, String> {
        let Answer::Plugins(all) = self.link.plugins(Plugins::List)? else {
            return Err(ODD.into());
        };
        let row = |(plugin, here): &(Plugin, bool)| {
            let here = if *here { "connected" } else { "not connected" };
            format!("{}: may {}, {here}", plugin.name, plugin.may)
        };
        let rows: Vec<String> = all.iter().map(row).collect();
        match rows.is_empty() {
            true => Ok(format!("no plugins. {PLUGIN}")),
            false => Ok(rows.join("\n")),
        }
    }

    fn change(&mut self, word: &str, rest: &str, now_us: i64) -> Result<String, String> {
        // Only commands about effects ask what is running.
        let running = match EFFECTS.contains(&word) {
            true => self.running(now_us)?,
            false => BTreeMap::new(),
        };
        let Some(result) = self.editor.command(word, rest, &running) else {
            return Err(format!("unknown command. {HELP}"));
        };
        let mut reply = result?;
        let before = self.universes.clone();
        self.tell(now_us)?;
        if self.universes != before {
            reply += &format!(". Universes: {:?}", self.universes);
        }
        Ok(reply)
    }

    /// The effects that cues are running.
    fn running(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, String> {
        let Answer::Targets(units) = self.link.ask(Ask::Targets, now_us)? else {
            return Err(ODD.into());
        };
        let of = |(unit, values): (String, BTreeMap<String, u16>)| {
            let values = values.into_iter();
            values.map(move |(attribute, v)| ((unit.clone(), attribute), v))
        };
        Ok(units.into_iter().flat_map(of).collect())
    }

    /// Tell the engine what has changed in the show and the programmer.
    fn tell(&mut self, now_us: i64) -> Result<(), String> {
        let revision = Some(self.editor.revision());
        if self.sent.revision == revision {
            return Ok(());
        }
        let whole = self.sent.revision.is_none();
        let (cues, cues_gone) = self.editor.cues().since(&self.sent.cues);
        let units = self.editor.patch();
        let patch = (self.sent.patch.as_ref() != Some(units)).then(|| {
            let types = units.values().filter_map(|u| {
                let profile = self.editor.types().get(&u.kind)?;
                Some((u.kind.clone(), profile.clone()))
            });
            Patched {
                units: units.clone(),
                types: types.collect(),
            }
        });
        let mut old = self.sent.values.clone();
        let mut values = Vec::new();
        for (key, v) in self.editor.programmer() {
            if old.remove(key) != Some(v) {
                values.push((key.0.clone(), key.1.clone(), v));
            }
        }
        let edit = Edit {
            whole,
            fade: whole.then_some(self.fade),
            cues: cues.clone(),
            cues_gone: cues_gone.clone(),
            values,
            values_gone: old.into_keys().collect(),
            patch,
        };
        let Answer::Universes(universes) = self.link.act(Do::Edit(Box::new(edit)), now_us)? else {
            return Err(ODD.into());
        };
        self.universes = universes;
        self.sent.cues.update(cues, &cues_gone);
        self.sent.patch = Some(self.editor.patch().clone());
        self.sent.values = self
            .editor
            .programmer()
            .map(|(k, v)| (k.clone(), v))
            .collect();
        self.sent.revision = revision;
        Ok(())
    }

    /// Like [`Runner::command`], for one of many edits made by the same mouse or
    /// touch movement. Together they are one undo step.
    pub fn command_in(
        &mut self,
        gesture: Option<u64>,
        line: &str,
        now_us: i64,
    ) -> Result<Reply, String> {
        self.editor.set_gesture(gesture);
        let result = self.command(line, now_us);
        self.editor.set_gesture(None);
        result
    }

    /// Everything a control page shows. Levels are 0 to 65535.
    pub fn view(&self, now_us: i64) -> Result<Value, String> {
        let look = self.look(now_us)?;
        let Answer::Values { output, plain } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let running = self.running(now_us)?;
        let level_in = |values: &Values, unit: &str, attribute: &str| {
            let set = values.get(unit).and_then(|v| v.get(attribute));
            let default = || self.editor.profile(unit)?.default(attribute);
            set.copied().or_else(default)
        };
        let mut held: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for ((unit, attribute), _) in self.editor.programmer() {
            held.entry(unit).or_default().insert(attribute);
        }
        let selection = self.editor.selection();
        let selected: HashSet<&str> = selection.iter().map(String::as_str).collect();
        let numbers = |ids: &[String]| -> Vec<Value> {
            let numbers = ids.iter().filter_map(|id| self.editor.number(id));
            // A unit is a number and a cell is text such as "25.3".
            let value = |n: String| n.parse::<u64>().map_or(json!(n), |n| json!(n));
            numbers.map(value).collect()
        };

        let unit = |(number, u): (&u64, &rig::Unit)| {
            let id = &u.fixture;
            let levels = |cell: Option<u64>| {
                let names = if cell.is_some() {
                    &ON_UNIT[..CELL_COLOURS]
                } else {
                    &ON_UNIT[..]
                };
                let level = |a: &str| level_in(&output, id, &cells::of(a, cell));
                let found = names.iter().filter_map(|a| Some((a, level(a)?)));
                let found = found.map(|(a, v)| (a.to_string(), json!(v)));
                found.collect::<serde_json::Map<_, _>>()
            };
            let held = held.get(id.as_str());
            let cell = |&c: &u64| {
                let mine = |name: &&str| cells::plain(name).1 == Some(c);
                json!({
                    "number": c,
                    "selected": selected.contains(&*cells::id(id, Some(c))),
                    "programmer": held.is_some_and(|h| h.iter().any(mine)),
                    "levels": levels(Some(c)),
                })
            };
            json!({
                "number": number,
                "type": u.kind,
                "universe": u.universe,
                "address": u.address,
                "more": u.more,
                "selected": selected.contains(id.as_str()),
                "programmer": held.is_some(),
                "levels": levels(None),
                "cells": self.editor.cells(id).iter().map(cell).collect::<Vec<_>>(),
            })
        };
        let attribute = |name: &String| {
            let having = self.editor.having(name, false);
            let first = having.first();
            let of = |t: &Target| level_in(&plain, &t.unit, &t.name(name));
            let example = match first {
                None => self.editor.example(name),
                Some(_) => None,
            };
            let shown = first.or(example.as_ref());
            let snap = shown.and_then(|t| {
                let profile = self.editor.profile(&t.unit)?;
                profile.transition(&t.name(name))
            });
            json!({
                "name": name,
                // Nothing selected shows what there is.
                "available": selection.is_empty() || first.is_some(),
                "snap": snap == Some(Transition::Snap),
                "effect": self.editor.effect_on(&running, name).map(|e| json!({
                    "name": e.name,
                    "to": e.to,
                    "bpm": e.bpm,
                    "beats": e.beats,
                    "spread": e.spread,
                })),
                "moves": snap != Some(Transition::Snap),
                "value": shown.and_then(of),
                "mixed": having.iter().any(|id| Some(of(id)) != first.map(of)),
                "programmer": having.iter().any(|t| {
                    let held = held.get(t.unit.as_str());
                    held.is_some_and(|h| h.contains(t.name(name).as_str()))
                }),
            })
        };
        let cues = self.cues();
        let order = cues.order();
        let next = match &look.current {
            None => order.first(),
            Some(id) => {
                let now = order.iter().position(|c| c == id);
                now.and_then(|i| order.get(i + 1))
            }
        };
        let cue = |id: &String| {
            let timing = cues.timing(id).ok().flatten();
            let time = timing.as_ref().map(|t| {
                let s = |us: i64| us as f64 / 1e6;
                json!([s(t.up_us), s(t.down_us), s(t.delay_us)])
            });
            json!({
                "number": cues.number(id).unwrap_or(id),
                "name": cues.name(id).ok().flatten(),
                "current": look.current.as_ref() == Some(id),
                "next": next == Some(id),
                "time": time,
                "tempo": cues.tempo(id).ok().flatten().map(|t| f64::from(t) / SPEED_UNIT),
                "follow": cues.follow_us(id).ok().flatten().map(|us| us as f64 / 1e6),
            })
        };
        let show = self.editor.show();
        let group = |name: String| {
            let ids = show.groups.get(&name).unwrap_or_default();
            json!({ "name": name, "units": numbers(&ids) })
        };
        let left = look.follow_left_us.map(|left| left.max(0) as f64);
        Ok(json!({
            "types": self.editor.types().iter().map(|(name, p)| json!({
                "name": name,
                "label": p.label(),
                "channels": p.channels(),
                "parts": p.parts(),
            })).collect::<Vec<_>>(),
            "units": self.editor.patch().iter().map(unit).collect::<Vec<_>>(),
            "selection": numbers(selection),
            "attributes": self.editor.attributes().iter().map(attribute).collect::<Vec<_>>(),
            "cues": order.iter().map(cue).collect::<Vec<_>>(),
            "groups": show.groups.names().into_iter().map(group).collect::<Vec<_>>(),
            "presets": show.presets.keys().collect::<Vec<_>>(),
            "active": look.current.is_some(),
            "paused": look.paused,
            "fading": look.fading,
            "follow_left": left.map(|us| us / 1e6),
            "default_time": self.fade.up_us as f64 / 1e6,
            "master": master(look.master),
            "blackout": look.blackout,
            "tempo": f64::from(look.tempo) / SPEED_UNIT,
            "beat": look.beat,
            "programmer": self.editor.programmer().len(),
            "saved": self.is_saved(),
            "sending": look.sending,
            "plugins": look.plugins,
            "problem": look.problem,
        }))
    }

    fn tempo_text(&self, now_us: i64) -> String {
        format!("tempo {} BPM", f64::from(self.tempo(now_us)) / SPEED_UNIT)
    }

    /// Number of the current cue.
    pub fn cue(&self) -> Option<String> {
        let id = match &self.link {
            Link::Here(stage) => stage.current_cue()?.to_string(),
            Link::There(_) => self.look(0).ok()?.current?,
        };
        self.cues().number(&id).ok().map(str::to_string)
    }

    fn status(&self, now_us: i64) -> Result<String, String> {
        let look = self.look(now_us)?;
        let mut out = match &look.current {
            Some(id) => {
                let number = self.cues().number(id).unwrap_or(id);
                match self.cues().name(id) {
                    Ok(Some(name)) => format!("cue {number} {name}"),
                    _ => format!("cue {number}"),
                }
            }
            None => "no cue".to_string(),
        };
        if look.paused {
            out.push_str(", paused");
        } else if look.fading {
            out.push_str(", fading");
        }
        if let Some(left) = look.follow_left_us {
            out.push_str(&format!(", next cue in {:.1} s", left as f64 / 1e6));
        }
        let first = self.editor.units().values().next();
        if let Some(first) = first {
            out.push_str(&format!(" | {first}:"));
        }
        let first = first.cloned().unwrap_or_default();
        let Answer::Unit { values, moving } = self.link.ask(Ask::Unit(first), now_us)? else {
            return Err(ODD.into());
        };
        for (attribute, v) in values {
            let percent = f64::from(v) * 100.0 / 65535.0;
            out.push_str(&format!(" {attribute} {percent:.0}%"));
        }
        if moving > 0 {
            out.push_str(&format!(" | effects on {moving} units"));
        }
        if let Some(dark) = dark(look.blackout, look.master) {
            out.push_str(&format!(" | {dark}"));
        }
        for (name, n) in &look.plugins {
            out.push_str(&format!(" | plugin {name}: {n} values over the cues"));
        }
        let values = self.editor.programmer().len();
        if values > 0 {
            out.push_str(&format!(" | programmer: {values} values override the cues"));
        }
        Ok(out)
    }
}

fn darken(word: &str, rest: &str) -> Option<Result<Do, String>> {
    Some(match (word, rest) {
        ("blackout", "") => Ok(Do::Blackout(None)),
        ("blackout", "on" | "off") => Ok(Do::Blackout(Some(rest == "on"))),
        ("blackout", _) => Err("blackout, blackout on or blackout off".into()),
        ("master", level) => {
            let level = level.strip_suffix('%').unwrap_or(level).replace(',', ".");
            let level = level.parse::<f64>().ok();
            let level = level.filter(|l| (0.0..=100.0).contains(l));
            let level = level.map(|l| Do::Master((l * 655.35).round() as u16));
            level.ok_or("master goes from 0 to 100".into())
        }
        _ => return None,
    })
}

/// In percent, with one decimal.
fn master(level: u16) -> f64 {
    (f64::from(level) / 65.535).round() / 10.0
}

/// What holds the light down, if anything does.
fn dark(blackout: bool, level: u16) -> Option<String> {
    match (blackout, level) {
        (true, _) => Some("BLACKOUT, all dimmers are at 0".into()),
        (_, u16::MAX) => None,
        _ => Some(format!("master at {}%", master(level))),
    }
}
