//! Drives a [`Playback`] from text commands and sends its frames.
//!
//! The caller supplies the time and decides when to call [`Runner::tick`], so
//! everything here can be tested without a clock. Without an [`Output`] it is a
//! dry run: frames are rendered and nothing is sent.
//!
//! A cue uses its own timing, or the default fade when it has none. A cue with
//! a follow time starts the next cue by itself, exactly that long after its own
//! start however often `tick` is called. Pausing holds that time too. After
//! `b` nothing follows until the next `g` or `c`, so going back stays there.
//!
//! Editing commands go to the [`Editor`]. Programmer values show at once, and
//! so does an edit that changes the current cue.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Display;

use serde_json::{json, Value};

use crate::cells;
use crate::cues::{self, CueList};
use crate::editor::{self, Editor, Target};
use crate::effects::{self, Param, SPEED_UNIT};
use crate::fade::Curve;
use crate::output::{self, Output};
use crate::playback::{self, FadeSettings, Playback};
use crate::profile::{Frame, Profile, Transition, Values, FRAME_SIZE};
use crate::rig::{self, Rig, Types, Units};
use crate::show::{Show, MAX_TEMPO, MIN_TEMPO};

pub const HELP: &str =
    "Enter or g: go | b: back | c NUMBER: go to cue | p: pause or resume | r: release | s: status | tap, or tempo BPM: the beat for effects | one: this is the first beat | blackout: off or back on | master PERCENT | save [FILE] | q: quit | help: editing commands";

/// Taps further apart than this start over.
const TAP_PAUSE_US: i64 = 3_000_000;
const TAPS: usize = 8;

/// A control page may show a frame that is this old.
const FRESH_US: i64 = 50_000;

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
}

pub struct Runner {
    playback: Playback,
    editor: Editor,
    /// The show as last loaded or saved.
    saved: Show,
    frames: Vec<Frame>,
    output: Option<Output>,
    /// For release, and for cues without their own timing.
    fade: FadeSettings,
    /// Whether the current cue may start the next one by itself.
    follow: bool,
    /// The patch that plays, to see when the editor has another one.
    patch: Units,
    /// What the last frame showed and when, until something changes.
    drawn: Option<(i64, Values)>,
    /// Times of the latest taps in one row.
    taps: Vec<i64>,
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
        let mut playback = playback()?;
        playback.set_tempo(show.tempo, 0).map_err(text)?;
        let frames = vec![[0; FRAME_SIZE]; playback.renderer().universes().len()];
        Ok(Runner {
            playback,
            saved: show.clone(),
            editor: Editor::new(rig, show),
            frames,
            output: None,
            fade,
            follow: false,
            patch,
            drawn: None,
            taps: Vec::new(),
        })
    }

    pub fn universes(&self) -> Vec<i64> {
        let all = self.playback.renderer().universes().iter();
        // Out of range becomes 0, which the output rejects.
        all.map(|&u| i64::try_from(u).unwrap_or(0)).collect()
    }

    /// Send frames through `output` from now on. It must be enabled.
    pub fn attach(&mut self, mut output: Output) -> Result<(), String> {
        output.set_universes(&self.universes()).map_err(text)?;
        self.output = Some(output);
        Ok(())
    }

    /// Add a type that units can be patched as.
    pub fn add_type(&mut self, name: &str, profile: Profile) -> Result<(), String> {
        self.editor.add_type(name, profile)
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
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
        show.tempo = self.playback.tempo();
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
        self.playback.set_tempo(show.tempo, now_us).map_err(text)?;
        self.editor.replace(show);
        self.show_edits(now_us)
    }

    pub fn is_saved(&self) -> bool {
        self.saved == *self.editor.show()
    }

    /// Run one command line. A failed command changes nothing.
    pub fn command(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        self.drawn = None;
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        // First of all, so that no other problem can stand in the way.
        if let Some(reply) = self.darken(word, rest.trim()) {
            return reply.map(Reply::Text);
        }
        self.advance(now_us)?;
        match (word, rest.trim()) {
            ("" | "g", "") => {
                let id = self.playback.next_cue(self.cues()).map_err(text)?;
                self.start(&id, now_us, true)?;
            }
            ("b", "") => {
                let id = self.playback.previous_cue(self.cues()).map_err(text)?;
                self.start(&id, now_us, false)?;
            }
            ("c", number) if !number.is_empty() => {
                let found = self.cues().find_number(number).map_err(text)?;
                let id = found.ok_or_else(|| format!("no cue {number}"))?;
                self.start(&id, now_us, true)?;
            }
            ("r", "") => self.playback.release(now_us, self.fade).map_err(text)?,
            ("p", "") if self.playback.is_paused() => self.playback.resume(now_us).map_err(text)?,
            ("p", "") => self.playback.pause(now_us).map_err(text)?,
            ("s", "") => {}
            ("tap", "") => return self.tap(now_us).map(Reply::Text),
            ("one", "") => {
                self.playback.restart_beat(now_us).map_err(text)?;
                return Ok(Reply::Text("this is beat 1".into()));
            }
            // With a cue number first, it is an edit.
            ("tempo", bpm) if !bpm.contains(' ') => {
                let tempo = editor::tempo(bpm)?;
                self.taps.clear();
                self.playback.set_tempo(tempo, now_us).map_err(text)?;
                return Ok(Reply::Text(self.tempo()));
            }
            ("save", "") => return Ok(Reply::Save(None)),
            ("save", file) => return Ok(Reply::Save(Some(file.to_string()))),
            ("help", "") => return Ok(Reply::Text(format!("{HELP}\n{}", editor::HELP))),
            ("q", "") if !self.is_saved() => {
                return Err("the show is not saved. Use save, or q! to quit without saving".into())
            }
            ("q" | "q!", "") => return Ok(Reply::Quit),
            (_, rest) => {
                let running = self.playback.effect_targets();
                return match self.editor.command(word, rest, &running) {
                    Some(result) => {
                        let mut reply = result?;
                        let before = self.universes();
                        self.show_edits(now_us)?;
                        if self.universes() != before {
                            reply += &format!(". Universes: {:?}", self.universes());
                        }
                        Ok(Reply::Text(reply))
                    }
                    None => Err(format!("unknown command. {HELP}")),
                };
            }
        }
        self.status(now_us).map(Reply::Text)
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
        let status = self.playback.status(now_us).map_err(text)?;
        let shown = self.playback.plain_values_at(now_us).map_err(text)?;
        // The last frame will do, and saves calculating all of it again.
        let fresh = |at: i64| (0..FRESH_US).contains(&(now_us - at));
        let new;
        let output = match &self.drawn {
            Some((at, output)) if fresh(*at) => output,
            _ => {
                let mut values = self.playback.values_at(now_us).map_err(text)?;
                values.extend(self.editor.programmer().map(|(k, v)| (k.clone(), v)));
                let output = self.playback.output(values, now_us).map_err(text)?;
                new = by_unit(output.into_iter());
                &new
            }
        };
        let running = self.playback.effect_targets();
        let values = by_unit(shown.into_iter());
        let level_in = |values: &Values, unit: &str, attribute: &str| {
            let set = values.get(unit).and_then(|v| v.get(attribute));
            let default = || self.playback.renderer().default_of(unit, attribute);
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
                let level = |a: &str| level_in(output, id, &cells::of(a, cell));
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
            let renderer = self.playback.renderer();
            let having = self.editor.having(name, false);
            let first = having.first();
            let of = |t: &Target| level_in(&values, &t.unit, &t.name(name));
            let example = match first {
                None => self.editor.example(name),
                Some(_) => None,
            };
            let shown = first.or(example.as_ref());
            let snap = shown.and_then(|t| renderer.transition_of(&t.unit, &t.name(name)));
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
        let next = self.playback.next_cue(cues).ok();
        let cue = |id: &String| {
            let timing = cues.timing(id).ok().flatten();
            let time = timing.as_ref().map(|t| {
                let s = |us: i64| us as f64 / 1e6;
                json!([s(t.up_us), s(t.down_us), s(t.delay_us)])
            });
            json!({
                "number": cues.number(id).unwrap_or(id),
                "name": cues.name(id).ok().flatten(),
                "current": status.current.as_ref() == Some(id),
                "next": next.as_ref() == Some(id),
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
        let left = self.following(now_us)?.map(|(_, left)| left.max(0) as f64);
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
            "cues": cues.order().iter().map(cue).collect::<Vec<_>>(),
            "groups": show.groups.names().into_iter().map(group).collect::<Vec<_>>(),
            "presets": show.presets.keys().collect::<Vec<_>>(),
            "active": status.current.is_some(),
            "paused": status.paused,
            "fading": status.fading,
            "follow_left": left.map(|us| us / 1e6),
            "default_time": self.fade.up_us as f64 / 1e6,
            "master": self.master(),
            "blackout": self.playback.is_blackout(),
            "tempo": f64::from(self.playback.tempo()) / SPEED_UNIT,
            "beat": self.playback.beat_at(now_us).map_err(text)?,
            "programmer": self.editor.programmer().len(),
            "saved": self.is_saved(),
            "sending": self.output.is_some(),
        }))
    }

    fn darken(&mut self, word: &str, rest: &str) -> Option<Result<String, String>> {
        match (word, rest) {
            ("blackout", "" | "on" | "off") => {
                let on = match rest {
                    "" => !self.playback.is_blackout(),
                    word => word == "on",
                };
                self.playback.set_blackout(on);
            }
            ("blackout", _) => return Some(Err("blackout, blackout on or blackout off".into())),
            ("master", level) => {
                let level = level.strip_suffix('%').unwrap_or(level).replace(',', ".");
                let level = level.parse::<f64>().ok();
                match level.filter(|l| (0.0..=100.0).contains(l)) {
                    Some(l) => self.playback.set_master((l * 655.35).round() as u16),
                    None => return Some(Err("master goes from 0 to 100".into())),
                }
            }
            _ => return None,
        }
        Some(Ok(self.dark().unwrap_or("full light".into())))
    }

    /// In percent, with one decimal.
    fn master(&self) -> f64 {
        (f64::from(self.playback.master()) / 65.535).round() / 10.0
    }

    /// What holds the light down, if anything does.
    fn dark(&self) -> Option<String> {
        match (self.playback.is_blackout(), self.playback.master()) {
            (true, _) => Some("BLACKOUT, all dimmers are at 0".into()),
            (_, u16::MAX) => None,
            _ => Some(format!("master at {}%", self.master())),
        }
    }

    fn tempo(&self) -> String {
        format!(
            "tempo {} BPM",
            f64::from(self.playback.tempo()) / SPEED_UNIT
        )
    }

    /// A beat now. From the second tap in a row, the time between them is the
    /// tempo. One tap alone only moves the beat.
    fn tap(&mut self, now_us: i64) -> Result<String, String> {
        let last = self.taps.last().map(|t| now_us - t);
        let shortest = 60e6 * SPEED_UNIT / f64::from(MAX_TEMPO);
        // Allow for taps that are a little early at the fastest tempo.
        if last.is_some_and(|d| (d as f64) < shortest * 0.8) {
            return Err("tapped too fast, the highest tempo is 300 BPM".into());
        }
        if last.is_some_and(|d| d > TAP_PAUSE_US) {
            self.taps.clear();
        }
        // A tap far from the rhythm so far is a new tempo.
        if let (Some(last), [first, .., end]) = (last, self.taps.as_slice()) {
            let usual = (end - first) as f64 / (self.taps.len() - 1) as f64;
            if !(0.82..1.22).contains(&(last as f64 / usual)) {
                self.taps.drain(..self.taps.len() - 1);
            }
        }
        self.taps.push(now_us);
        if self.taps.len() > TAPS {
            self.taps.remove(0);
        }
        let mut reply = "beat is here, tap on to set the tempo".to_string();
        if let [first, .., end] = self.taps.as_slice() {
            let each = (end - first) as f64 / (self.taps.len() - 1) as f64;
            let tempo = (60e6 * SPEED_UNIT / each).round();
            let tempo = tempo.clamp(f64::from(MIN_TEMPO), f64::from(MAX_TEMPO));
            self.playback
                .set_tempo(tempo as u16, now_us)
                .map_err(text)?;
            reply = self.tempo();
        }
        self.playback.align_beat(now_us).map_err(text)?;
        Ok(reply)
    }

    /// Bring playback up to date with the editor.
    fn show_edits(&mut self, now_us: i64) -> Result<(), String> {
        if *self.editor.patch() != self.patch {
            let renderer = rig::renderer(self.editor.patch(), self.editor.types())?;
            self.playback.set_renderer(renderer);
            self.patch = self.editor.patch().clone();
            let universes = self.universes();
            self.frames = vec![[0; FRAME_SIZE]; universes.len()];
            if let Some(output) = &mut self.output {
                output.set_universes(&universes).map_err(text)?;
            }
        }
        self.playback.clear_programmer(None, None);
        for ((unit, attribute), v) in self.editor.programmer() {
            self.playback
                .set_programmer(unit, attribute, i64::from(v))
                .map_err(text)?;
        }
        match self.playback.refresh(self.editor.cues(), now_us) {
            // Undo removed the current cue: its look stays until the next one.
            Err(playback::Error::Cues(cues::Error::UnknownCue)) => Ok(()),
            other => other.map_err(text),
        }
    }

    fn start(&mut self, id: &str, now_us: i64, follow: bool) -> Result<(), String> {
        let fade = self.cues().timing(id).map_err(text)?.unwrap_or(self.fade);
        self.playback
            .goto(self.editor.cues(), id, now_us, fade)
            .map_err(text)?;
        self.follow = follow;
        if let Some(tempo) = self.cues().tempo(id).map_err(text)? {
            self.taps.clear();
            self.playback.set_tempo(tempo, now_us).map_err(text)?;
        }
        Ok(())
    }

    /// The next cue and the time until it starts by itself (negative if that
    /// time has passed).
    fn following(&self, now_us: i64) -> Result<Option<(String, i64)>, String> {
        let elapsed = self.playback.cue_elapsed_us(now_us).map_err(text)?;
        let (Some(id), Some(elapsed), true) = (self.playback.current_cue(), elapsed, self.follow)
        else {
            return Ok(None);
        };
        // Undo can remove the current cue; then nothing follows it.
        let follow = self.cues().follow_us(id).unwrap_or(None);
        // The last cue has nothing to follow it.
        let next = self.playback.next_cue(self.cues()).ok();
        Ok(next.zip(follow.map(|f| f - elapsed)))
    }

    /// Start the cues that were due by `now_us`, each at its exact time.
    fn advance(&mut self, now_us: i64) -> Result<(), String> {
        while !self.playback.is_paused() {
            match self.following(now_us)? {
                Some((next, left)) if left <= 0 => self.start(&next, now_us + left, true)?,
                _ => break,
            }
        }
        Ok(())
    }

    /// Number of the current cue.
    pub fn cue(&self) -> Option<&str> {
        let id = self.playback.current_cue()?;
        self.cues().number(id).ok()
    }

    fn status(&self, now_us: i64) -> Result<String, String> {
        let s = self.playback.status(now_us).map_err(text)?;
        let mut out = match &s.current {
            Some(id) => {
                let number = self.cues().number(id).unwrap_or(id);
                match self.cues().name(id) {
                    Ok(Some(name)) => format!("cue {number} {name}"),
                    _ => format!("cue {number}"),
                }
            }
            None => "no cue".to_string(),
        };
        if s.paused {
            out.push_str(", paused");
        } else if s.fading {
            out.push_str(", fading");
        }
        if let Some((_, left)) = self.following(now_us)? {
            out.push_str(&format!(", next cue in {:.1} s", left as f64 / 1e6));
        }
        let first = self.editor.units().values().next();
        if let Some(first) = first {
            out.push_str(&format!(" | {first}:"));
        }
        let mut moving = BTreeSet::new();
        for ((fixture, attribute), v) in self.playback.values_at(now_us).map_err(text)? {
            if let Some((_, param)) = effects::split(&attribute) {
                if param == Param::Amount && v > 0 {
                    moving.insert(fixture);
                }
            } else if Some(&fixture) == first {
                let percent = f64::from(v) * 100.0 / 65535.0;
                out.push_str(&format!(" {attribute} {percent:.0}%"));
            }
        }
        if !moving.is_empty() {
            out.push_str(&format!(" | effects on {} units", moving.len()));
        }
        if let Some(dark) = self.dark() {
            out.push_str(&format!(" | {dark}"));
        }
        let values = self.editor.programmer().len();
        if values > 0 {
            out.push_str(&format!(" | programmer: {values} values override the cues"));
        }
        Ok(out)
    }

    /// Render the frames for `now_us` and send them, if there is an output.
    /// If rendering fails, the previous frames are sent again.
    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        let advanced = self.advance(now_us);
        let rendered = self.playback.render_into(now_us, &mut self.frames);
        let rendered = rendered.map(|out| self.drawn = Some((now_us, out)));
        let universes = self.universes();
        let failed = match &mut self.output {
            None => Vec::new(),
            Some(out) => {
                let frames: Vec<(i64, &[u8])> = universes
                    .into_iter()
                    .zip(self.frames.iter().map(|f| f.as_slice()))
                    .collect();
                out.send_all(&frames)
            }
        };
        advanced?;
        rendered.map_err(text)?;
        report(failed)
    }

    /// End the sACN streams. Does nothing in a dry run.
    pub fn stop(&mut self) -> Result<(), String> {
        report(self.output.as_mut().map(Output::stop).unwrap_or_default())
    }
}

fn by_unit(values: impl Iterator<Item = (playback::Key, u16)>) -> Values {
    let mut out = Values::new();
    for ((unit, attribute), v) in values {
        out.entry(unit).or_default().insert(attribute, v.into());
    }
    out
}

fn report(failed: Vec<(i64, output::Error)>) -> Result<(), String> {
    if failed.is_empty() {
        return Ok(());
    }
    let parts: Vec<String> = failed
        .iter()
        .map(|(u, e)| format!("universe {u}: {e}"))
        .collect();
    Err(parts.join("; "))
}
