//! Plays what a client gives it and sends the frames.
//!
//! The caller supplies the time and decides when to call [`Stage::tick`], so
//! everything here can be tested without a clock. Without an [`Output`] it is a
//! dry run: frames are rendered and nothing is sent.
//!
//! A cue uses its own timing, or the default fade when it has none. A cue with
//! a follow time starts the next cue by itself, exactly that long after its own
//! start however often `tick` is called. A cue with a hang starts the next one
//! that long after it is complete instead, which is when the last fade that its
//! start began has arrived, or that much before if the hang is negative, but not
//! before the cue itself. Pausing holds both times too. After [`Play::Back`]
//! nothing follows until the next go, so going back stays there.
//!
//! [`Stage::keep`] gives all that another stage needs to go on with
//! [`Stage::resume`], except for what plugins have set. A stage that already
//! runs, with a clock of its own, gets the same with [`Stage::take_over`], as
//! often as it is wanted.

pub mod pixel_session;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

use crate::awake::Moment;
use crate::cues::{self, CueList, MAX_TEMPO, MIN_TEMPO};
use crate::effects::{self, speed_master, Param, NO_OFFSET, SPEED_MASTERS, SPEED_UNIT};
use crate::fade::{Curve, FadeSettings};
use crate::library::{self, Library};
use crate::masters::Masters;
use crate::news::Snapshot;
use crate::output::{self, Output};
use crate::playback::{self, Drawn, Key, Mix, Playback, Saved, Shape};
use crate::profile::{Frame, Renderer, FRAME_SIZE};
use crate::rig::{self, Types, Unit, Units};
use crate::route::{Protocol, Routes};
use crate::shown::Shown;
use crate::wire::{
    Answer, Ask, Cue, Do, Edit, List, ListEdit, ListLook, Look, Origin, Patched, Play, Preview,
    Rhythm, RigUnit, Source, SpeedMaster, TempoSource, Timing, Why, MAIN,
};
use serde::{Deserialize, Serialize};

/// A source that says nothing for this long is lost, and free for another sender.
const SILENT_US: i64 = 2_000_000;
/// A source may not tell of a time longer ago than this.
const OLDEST_US: u64 = 1_000_000;
/// Taps further apart than this start over.
const TAP_PAUSE_US: i64 = 3_000_000;
const TAPS: usize = 8;

/// A client may get a frame that is this old.
const FRESH_US: i64 = 50_000;

#[derive(Default)]
struct Listed {
    /// See [`ListEdit::shown`].
    shown: Option<u64>,
    name: Option<String>,
    cues: Arc<CueList>,
    /// See [`ListEdit::release_us`].
    release_us: Option<i64>,
    /// Whether the current cue may start the next one by itself.
    follow: bool,
}

#[derive(Clone)]
struct LoadedList {
    number: u64,
    shown: Option<u64>,
    name: Option<String>,
    priority: u8,
    priorities: BTreeMap<String, u8>,
    mix: Mix,
    fade_us: Option<i64>,
    faders: BTreeMap<String, Shape>,
    release_us: Option<i64>,
    cues: Arc<CueList>,
}

/// The show in a stage. Quick to make, and to be written somewhere else.
#[derive(Clone)]
pub struct Loaded {
    show: Option<String>,
    patch: Option<Arc<Patched>>,
    lists: Vec<LoadedList>,
    fade: FadeSettings,
    routes: Routes,
    masters: Masters,
    library: Arc<Library>,
}

impl Loaded {
    pub fn edit(&self) -> Edit {
        let list = |l: &LoadedList| ListEdit {
            number: l.number,
            shown: l.shown,
            name: l.name.clone(),
            priority: l.priority,
            priorities: l.priorities.clone(),
            mix: l.mix.clone(),
            fade_us: l.fade_us,
            faders: l.faders.clone(),
            release_us: l.release_us,
            cues: CueList::clone(&l.cues),
            ..ListEdit::default()
        };
        Edit {
            whole: true,
            show: self.show.clone(),
            patch: self.patch.as_deref().cloned(),
            lists: self.lists.iter().map(list).collect(),
            fade: Some(self.fade),
            routes: Some(self.routes.clone()),
            masters: Some(self.masters.clone()),
            library: Some(Library::clone(&self.library)),
            ..Edit::default()
        }
    }
}

/// What goes on in a stage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Live {
    playback: Saved,
    /// The lists where the current cue may start the next one.
    follow: Vec<u64>,
    values: Vec<(String, String, u16)>,
    #[serde(default)]
    previews: Vec<Preview>,
    /// What each speed master follows, number 1 first.
    #[serde(default)]
    sources: Vec<TempoSource>,
}

impl Live {
    /// Of the last command. No time may be earlier.
    pub fn last_us(&self) -> i64 {
        self.playback.last_us()
    }
}

/// The state of one stage, for another that takes it over with
/// [`Stage::take_over`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transfer {
    /// [`Loaded::edit`], so `whole`.
    pub show: Edit,
    /// [`Stage::keep`], of the same moment.
    pub live: Live,
    /// What the clock of the one that takes over reads, less what the clock of
    /// the other one reads at the same moment.
    pub offset_us: i64,
}

pub struct Stage {
    /// Which one it is, if somebody has said.
    show: Option<String>,
    playback: Playback,
    patch: Option<Arc<Patched>>,
    /// How often the show has changed, and everything.
    changes: (u64, u64),
    lists: BTreeMap<u64, Listed>,
    /// Values that override the cues.
    values: BTreeMap<Key, u16>,
    /// See [`Preview`].
    previews: Vec<Preview>,
    /// Names of the plugins that have set values, by a number that is never
    /// used again.
    plugins: BTreeMap<u64, String>,
    pixel_sessions: BTreeMap<u64, crate::pixelwire::Receiver>,
    /// Their values, under those above. The latest is last.
    plugin_values: BTreeMap<Key, Vec<(u64, u16)>>,
    rig: Vec<RigUnit>,
    frames: Vec<Frame>,
    output: Option<Output>,
    awake: Option<(Moment, Duration)>,
    routes: Routes,
    /// For release of lists without their own time, and for cues without theirs.
    fade: FadeSettings,
    /// What the last frame showed and when, until something changes.
    drawn: Option<(i64, Drawn)>,
    /// Times of the latest taps in one row, of each speed master.
    taps: [Vec<i64>; SPEED_MASTERS],
    /// What each speed master follows.
    sources: [TempoSource; SPEED_MASTERS],
    /// Who sent each source last, none for the desk, and when.
    heard: BTreeMap<TempoSource, (Option<u64>, i64)>,
    problem: Option<String>,
    /// See [`Look::one_card`].
    one_card: Option<u8>,
}

fn text(e: impl Display) -> String {
    e.to_string()
}

impl Stage {
    /// Without units or cues.
    pub fn new() -> Result<Stage, String> {
        let renderer = rig::renderer(&Units::new(), &Types::new())?;
        Ok(Stage {
            show: None,
            playback: Playback::new(renderer),
            patch: None,
            changes: (0, 0),
            lists: BTreeMap::from([(MAIN, Listed::default())]),
            values: BTreeMap::new(),
            previews: Vec::new(),
            plugins: BTreeMap::new(),
            pixel_sessions: BTreeMap::new(),
            plugin_values: BTreeMap::new(),
            rig: Vec::new(),
            frames: Vec::new(),
            output: None,
            awake: None,
            routes: Routes::default(),
            fade: FadeSettings {
                delay_us: 0,
                up_us: 0,
                down_us: 0,
                curve: Curve::Linear,
            },
            drawn: None,
            taps: Default::default(),
            sources: Default::default(),
            heard: BTreeMap::new(),
            problem: None,
            one_card: None,
        })
    }

    pub fn universes(&self) -> Vec<i64> {
        universes(self.playback.renderer())
    }

    /// Which show it is, if an edit has said.
    pub fn show(&self) -> Option<&str> {
        self.show.as_deref()
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// Send frames through `output` from now on, and enable it.
    pub fn attach(&mut self, output: Output) -> Result<(), String> {
        self.try_attach(output).map_err(|(_, why)| why)
    }

    /// As [`Stage::attach`], and gives the output back if that fails.
    pub fn try_attach(&mut self, mut output: Output) -> Result<(), (Box<Output>, String)> {
        // Before it is enabled, or streams that never began are ended.
        if let Err(e) = output.set(&self.universes(), &self.routes) {
            return Err((Box::new(output), text(e)));
        }
        output.enable();
        self.note_cards(&mut output);
        self.output = Some(output);
        Ok(())
    }

    /// See [`Output::lead`]. Does nothing in a dry run.
    pub fn lead(&mut self, priority: u8) -> Result<(), String> {
        match &mut self.output {
            Some(output) => output.lead(priority.into(), &self.routes).map_err(text),
            None => Ok(()),
        }
    }

    /// Two counts that go up: when the show changes, and when anything does that
    /// [`Stage::keep`] gives.
    pub fn changes(&self) -> (u64, u64) {
        self.changes
    }

    /// Whether effects run. Where they are changes all the time.
    pub fn has_effects(&self) -> bool {
        self.playback.has_effects()
    }

    /// The number of the next packet.
    pub fn sequence(&self) -> u32 {
        self.output.as_ref().map_or(0, Output::sequence)
    }

    pub fn loaded(&self) -> Loaded {
        let lists = self.lists.iter();
        let lists = lists.map(|(&number, l)| LoadedList {
            number,
            shown: l.shown,
            name: l.name.clone(),
            priority: self.playback.priority(number),
            priorities: self.playback.priorities(number),
            mix: self.playback.mix(number),
            fade_us: self.playback.fade_in(number),
            faders: self.playback.faders(number),
            release_us: l.release_us,
            cues: l.cues.clone(),
        });
        Loaded {
            show: self.show.clone(),
            patch: self.patch.clone(),
            lists: lists.collect(),
            fade: self.fade,
            routes: self.routes.clone(),
            masters: self.playback.masters().clone(),
            library: self.playback.library().clone(),
        }
    }

    pub fn keep(&self) -> Live {
        let follow = self.lists.iter().filter(|(_, l)| l.follow);
        let values = self.values.iter();
        Live {
            playback: self.playback.save(),
            follow: follow.map(|(&n, _)| n).collect(),
            values: values
                .map(|((u, a), &v)| (u.clone(), a.clone(), v))
                .collect(),
            previews: self.previews.clone(),
            sources: self.sources.to_vec(),
        }
    }

    /// Go on where another stage was. It must have got the show already, with
    /// [`Loaded::edit`].
    pub fn resume(&mut self, live: Live) -> Result<(), String> {
        self.drawn = None;
        let passed = live.playback.passed.clone();
        self.playback.restore(live.playback);
        let mut sources = live.sources.into_iter();
        self.sources = std::array::from_fn(|_| sources.next().unwrap_or_default());
        for (&number, list) in &self.lists {
            // Without the current cue there is nothing to get ready for.
            let _ = self.playback.replan(number, &list.cues);
        }
        for (number, list) in &mut self.lists {
            list.follow = live.follow.contains(number);
        }
        let playback = &self.playback;
        let values = live.values.into_iter();
        // The patch may have changed since.
        let values = values.filter(|(u, a, _)| playback.can_set(u, a).is_ok());
        self.values = values.map(|(u, a, v)| ((u, a), v)).collect();
        self.previews = live.previews;
        self.override_cues(None)?;
        self.playback.pass(&passed);
        Ok(())
    }

    /// What of the show and the sources of speed masters of another stage is
    /// not as here.
    pub fn differs(&self, show: &Edit, live: &Live) -> Vec<&'static str> {
        let own = self.loaded().edit();
        let theirs = live.sources.iter().copied();
        let theirs = theirs.chain(std::iter::repeat(TempoSource::default()));
        let speeds = self.sources.iter().zip(theirs).any(|(a, b)| *a != b);
        [
            (own.patch != show.patch, "the patch"),
            (own.lists != show.lists, "the cue lists"),
            (own.routes != show.routes, "where the universes go"),
            (own.masters != show.masters, "the masters"),
            (own.library != show.library, "effects and presets"),
            (speeds, "what speed masters follow"),
        ]
        .into_iter()
        .filter_map(|(differs, what)| differs.then_some(what))
        .collect()
    }

    /// See [`Output::only_while_awake`]. Also for an output that is attached
    /// later.
    pub(crate) fn only_while_awake(&mut self, awake: Option<(Moment, Duration)>) {
        self.awake = awake;
    }

    /// Take the output back, so that nothing is sent until it is attached again.
    pub fn detach(&mut self) -> Option<Output> {
        let mut output = self.output.take();
        if let Some(output) = &mut output {
            output.discard();
            output.all_on();
        }
        output
    }

    /// Be as another stage is, whatever went on here before: from `now_us` on
    /// both send the same frames. All that was here is replaced, including what
    /// plugins have set, taps and who sends the sources of speed masters. The
    /// output stays, and its sequence goes on. One that fails changes nothing.
    pub fn take_over(&mut self, from: Transfer, now_us: i64) -> Result<(), String> {
        let Transfer {
            show,
            mut live,
            offset_us,
        } = from;
        if !show.whole {
            return Err("the show must be whole".into());
        }
        let moved = live.playback.move_clock(offset_us, now_us);
        moved.map_err(text)?;
        let glides = live.playback.take_glides();
        let leaving = live.playback.take_leaving();
        // All that can fail happens in a new stage, or changes nothing.
        let mut next = Stage::new()?;
        next.edit(show, now_us)?;
        next.resume(live)?;
        next.playback.set_glides(glides);
        next.playback.set_leaving(leaving);
        next.playback.status(now_us).map_err(text)?;
        let universes = next.universes();
        if let Some(output) = &mut self.output {
            output.set(&universes, &next.routes).map_err(text)?;
        }
        // Until the next frame has been rendered, the last one stands.
        let last = self.universes();
        for (universe, frame) in universes.iter().zip(&mut next.frames) {
            let at = last.iter().position(|u| u == universe);
            if let Some(last) = at.and_then(|at| self.frames.get(at)) {
                *frame = *last;
            }
        }
        // The takeover replaces the mixer, not the plugin TCP connections.
        // Retain their sequence and baseline, as a JSON sender does locally.
        next.pixel_sessions = std::mem::take(&mut self.pixel_sessions);
        next.output = self.output.take();
        next.problem = self.problem.take();
        next.one_card = self.one_card;
        next.changes = (self.changes.0 + 1, self.changes.1 + 1);
        *self = next;
        Ok(())
    }

    pub fn ask(&self, ask: &Ask, now_us: i64) -> Result<Answer, String> {
        Ok(match ask {
            Ask::Look => Answer::Look(self.look(now_us)?),
            Ask::Values => {
                let Drawn { plain, output } = self.shown(now_us)?;
                Answer::Values { output, plain }
            }
            Ask::Under => {
                let drawn = self.playback.drawn_under(now_us).map_err(text)?;
                let Drawn { plain, output } = drawn;
                Answer::Values { output, plain }
            }
            Ask::Targets => Answer::Targets(by_unit(self.playback.effect_targets())),
            Ask::Unit(id) => self.unit(id, now_us)?,
            Ask::Why(id) => Answer::Why(self.why(id, now_us)?),
            Ask::Holders => Answer::Holders(self.playback.holders(now_us).map_err(text)?),
            Ask::Programmer => {
                let mut held = self.values.clone();
                for (unit, attribute, under, _) in &self.previews {
                    let key = (unit.clone(), attribute.clone());
                    match under {
                        Some(v) => held.insert(key, *v),
                        None => held.remove(&key),
                    };
                }
                let values = held.iter();
                let values = values.map(|((u, a), &v)| (u.clone(), a.clone(), v));
                Answer::Programmer(values.collect())
            }
            Ask::Rig => Answer::Rig(self.rig.clone()),
            Ask::Cues => Answer::Cues(cues_of(self.cues(MAIN)?)?),
            Ask::Lists => Answer::Lists(self.lists()?),
            Ask::Show => Answer::Show(Box::new(self.loaded().edit())),
            // The door has taken care of these.
            Ask::Settings | Ask::Backups | Ask::Networks => return Err("not here".into()),
        })
    }

    fn lists(&self) -> Result<Vec<List>, String> {
        let list = |(&number, list): (&u64, &Listed)| {
            Ok(List {
                number,
                shown: list.shown,
                name: list.name.clone(),
                cues: cues_of(&list.cues)?,
            })
        };
        let mut lists: Vec<_> = self.lists.iter().collect();
        lists.sort_by_key(|(&number, list)| list.shown.unwrap_or(number));
        lists.into_iter().map(list).collect()
    }

    /// One that fails changes nothing.
    pub fn act(&mut self, what: Do, now_us: i64) -> Result<Answer, String> {
        self.act_from(None, what, now_us)
    }

    /// As [`Stage::act`], for a plugin by its number as in [`Stage::set`], or
    /// for the desk with none. It matters only for [`Do::Sync`].
    pub fn act_from(
        &mut self,
        sender: Option<u64>,
        what: Do,
        now_us: i64,
    ) -> Result<Answer, String> {
        if let Do::SpeedMaster(number, _) = what {
            if !(1..=SPEED_MASTERS).contains(&usize::from(number)) {
                return Err(format!("no speed master {number}"));
            }
        }
        self.drawn = None;
        self.changes.1 += 1;
        match what {
            // First of all, so that no other problem can stand in the way.
            Do::Blackout(on) => {
                let on = on.unwrap_or(!self.playback.is_blackout());
                self.playback.set_blackout(on);
                return Ok(self.dark());
            }
            Do::Master(level) => {
                self.playback.set_master(level);
                return Ok(self.dark());
            }
            Do::Submaster(id, level) => {
                return match self.playback.set_master_level(&id, level) {
                    true => Ok(self.dark()),
                    false => Err(format!("no master {id}")),
                };
            }
            Do::Variable(number, level) => {
                return match self.playback.set_variable(number, level) {
                    true => Ok(Answer::Done),
                    false => Err(format!("no variable {number}")),
                };
            }
            Do::Over(values) => {
                self.playback.set_over(values);
                return Ok(Answer::Done);
            }
            Do::Freeze(on) => {
                let on = on.unwrap_or(!self.playback.is_freeze());
                self.playback.set_freeze(on);
                return Ok(Answer::Done);
            }
            Do::Stop => {
                self.stop()?;
                return Ok(Answer::Done);
            }
            _ => {}
        }
        self.advance(now_us)?;
        match what {
            Do::Go => self.play(MAIN, Play::Go, now_us)?,
            Do::Back => self.play(MAIN, Play::Back, now_us)?,
            Do::Goto(id) => self.play(MAIN, Play::Goto(id), now_us)?,
            Do::Release => self.play(MAIN, Play::Release, now_us)?,
            Do::List(list, what) => self.play(list, what, now_us)?,
            Do::Pause if self.playback.is_paused() => self.playback.resume(now_us).map_err(text)?,
            Do::Pause => self.playback.pause(now_us).map_err(text)?,
            Do::Tap => return self.rhythm(1, Rhythm::Tap, now_us),
            Do::One => return self.rhythm(1, Rhythm::One, now_us),
            Do::Tempo(tempo) => return self.rhythm(1, Rhythm::Tempo(tempo), now_us),
            Do::SpeedMaster(number, what) => return self.rhythm(number, what, now_us),
            Do::Sync(timing) => self.sync(sender, timing, now_us)?,
            Do::Edit(edit) => {
                self.edit(*edit, now_us)?;
                return Ok(Answer::Universes(self.universes()));
            }
            Do::Blackout(_)
            | Do::Master(_)
            | Do::Submaster(..)
            | Do::Variable(..)
            | Do::Freeze(_)
            | Do::Over(_)
            | Do::Stop => {}
        }
        Ok(Answer::Done)
    }

    /// Do something to the beat of a speed master that there is.
    fn rhythm(&mut self, number: u16, what: Rhythm, now_us: i64) -> Result<Answer, String> {
        let source = self.sources[speed_master(number)];
        if source != TempoSource::Hand && matches!(what, Rhythm::Tap | Rhythm::Tempo(_)) {
            return Err(format!(
                "speed master {number} follows {source}, set it to hand first"
            ));
        }
        match what {
            Rhythm::Source(source) => {
                self.taps[speed_master(number)].clear();
                self.sources[speed_master(number)] = source;
            }
            Rhythm::Tap => return self.tap(number, now_us).map(Answer::Tapped),
            Rhythm::One => {
                let done = self.playback.restart_beat(number, now_us);
                done.map_err(text)?;
            }
            Rhythm::Tempo(tempo) => self.set_tempo(number, tempo, now_us)?,
        }
        Ok(Answer::Done)
    }

    /// See [`Do::Sync`].
    fn sync(&mut self, sender: Option<u64>, at: Timing, now_us: i64) -> Result<(), String> {
        let source = at.source;
        if source == TempoSource::Hand {
            return Err("hand is not a source that can be sent".into());
        }
        if !(MIN_TEMPO..=MAX_TEMPO).contains(&at.tempo) {
            return Err("the tempo must be 20 to 300 BPM".into());
        }
        if !at.beat.is_finite() {
            return Err("the place is not a number of beats".into());
        }
        if ![1, 4].contains(&at.within) {
            return Err("a place counts within 1 or 4 beats".into());
        }
        if at.ago_us > OLDEST_US {
            return Err("the time is more than a second old".into());
        }
        let other = |&(who, _): &(Option<u64>, i64)| who != sender;
        if !self.silent(source, now_us) && self.heard.get(&source).is_some_and(other) {
            return Err(format!("another sender has {source}"));
        }
        self.heard.insert(source, (sender, now_us));
        let within = f64::from(at.within);
        let since = at.ago_us as f64 / 60e6 * f64::from(at.tempo) / SPEED_UNIT;
        // Within first, so that a huge number loses nothing of what is added.
        let place = at.beat.rem_euclid(within) + since;
        for (number, of) in (1..).zip(self.sources) {
            if of == source {
                let done = self
                    .playback
                    .follow_beat(number, at.tempo, (place, within), now_us);
                done.map_err(text)?;
            }
        }
        Ok(())
    }

    fn silent(&self, source: TempoSource, now_us: i64) -> bool {
        let heard = self.heard.get(&source);
        heard.is_none_or(|&(_, at)| now_us.saturating_sub(at) >= SILENT_US)
    }

    /// A tempo that is given, which ends what was tapped.
    fn set_tempo(&mut self, number: u16, tempo: u16, now_us: i64) -> Result<(), String> {
        self.taps[speed_master(number)].clear();
        let done = self.playback.set_tempo(number, tempo, now_us);
        done.map_err(text)
    }

    fn cues(&self, list: u64) -> Result<&CueList, String> {
        let found = self.lists.get(&list).map(|l| &*l.cues);
        found.ok_or_else(|| format!("no cue list {list}"))
    }

    fn release_time(&self, list: Option<&Listed>) -> FadeSettings {
        match list.and_then(|l| l.release_us) {
            None => self.fade,
            Some(us) => FadeSettings {
                delay_us: 0,
                up_us: us,
                down_us: us,
                ..self.fade
            },
        }
    }

    fn play(&mut self, list: u64, what: Play, now_us: i64) -> Result<(), String> {
        let cues = self.cues(list)?;
        match what {
            Play::Go => {
                // A list with one cue can take back what other lists took.
                let id = match &cues.order()[..] {
                    [only] => only.clone(),
                    _ => self.playback.next_cue(list, cues).map_err(text)?,
                };
                self.start(list, &id, now_us, true)
            }
            Play::Back => {
                let id = self.playback.previous_cue(list, cues).map_err(text)?;
                self.start(list, &id, now_us, false)
            }
            Play::Goto(id) => self.start(list, &id, now_us, true),
            Play::Release => {
                let time = self.release_time(self.lists.get(&list));
                self.playback.release(list, now_us, time).map_err(text)
            }
            Play::Level(level) => {
                self.playback.set_level(list, level);
                Ok(())
            }
        }
    }

    /// See [`crate::wire::Request::Set`]. `id` is a number for this plugin only.
    pub fn set(
        &mut self,
        id: u64,
        name: &str,
        values: Vec<(String, String, u16)>,
        gone: Vec<(String, String)>,
    ) -> Result<Answer, String> {
        // Preflight the complete frame before touching any plugin ownership.
        // Keep resolved places only for this call; a patch can never change
        // between preflight and apply.
        let places = values
            .iter()
            .map(|(unit, attribute, value)| {
                self.playback
                    .checked_place(unit, attribute, *value)
                    .map_err(|e| format!("{unit} {attribute}: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.drawn = None;
        self.plugins.insert(id, name.to_string());
        for key in &gone {
            if let Some(all) = self.plugin_values.get_mut(key) {
                all.retain(|(of, _)| *of != id);
            }
        }
        let mut pins_changed = false;
        for ((unit, attribute, v), place) in values.into_iter().zip(places) {
            let key = (unit, attribute);
            if !self.values.contains_key(&key) || self.playback.is_lost(&key) {
                self.playback.apply_checked_plugin_value(&key, v, place);
            }
            let all = self.plugin_values.entry(key).or_default();
            pins_changed |= all.is_empty();
            all.retain(|(of, _)| *of != id);
            all.push((id, v));
        }
        // A normal streaming frame changes values, not the set of held keys.
        // Avoid cloning and rebuilding every pinned key on every such frame.
        if !gone.is_empty() {
            self.override_cues(None)?;
        } else if pins_changed {
            self.pin();
        }
        Ok(Answer::Done)
    }

    /// Bound to a single authenticated Values connection and current patch.
    pub fn register_pixels(
        &mut self,
        id: u64,
        keys: Vec<Key>,
        epoch: [u8; 16],
    ) -> Result<Answer, String> {
        if self
            .plugin_values
            .values()
            .any(|rows| rows.iter().any(|(owner, _)| *owner == id))
            || self.pixel_sessions.contains_key(&id)
            || self.patch.is_none()
        {
            return Err("expected a fresh pixel session".into());
        }
        let dictionary = crate::pixelwire::Dictionary::new(keys)?;
        for (u, a) in dictionary.keys() {
            if self.playback.renderer().default_of(u, a).is_none() {
                return Err("invalid pixel attribute".into());
            }
            self.playback.can_set(u, a).map_err(text)?;
        }
        self.pixel_sessions
            .insert(id, crate::pixelwire::Receiver::new(dictionary, epoch));
        Ok(Answer::Done)
    }

    pub fn apply_pixels(&mut self, id: u64, name: &str, frame: &[u8]) -> Result<Answer, String> {
        let mut receiver = self
            .pixel_sessions
            .remove(&id)
            .ok_or("register the pixel map first")?;
        let applied = (|| -> Result<(), String> {
            let tx = receiver.prepare(frame)?;
            if frame[4] == 3 {
                self.leave(id)?;
            } else if !tx.sets().is_empty() || !tx.releases().is_empty() {
                let values: Vec<_> = tx
                    .changes()
                    .map(|(slot, v)| {
                        let (u, a) = &tx.keys()[usize::from(slot)];
                        (u.clone(), a.clone(), v)
                    })
                    .collect();
                let gone: Vec<_> = tx
                    .releases()
                    .iter()
                    .map(|slot| tx.keys()[*slot as usize].clone())
                    .collect();
                if !values.is_empty() || !gone.is_empty() {
                    self.set(id, name, values, gone)?;
                }
            }
            tx.commit();
            Ok(())
        })();
        if let Err(why) = applied {
            self.leave(id)?;
            return Err(why);
        }
        if !receiver.closed() {
            self.pixel_sessions.insert(id, receiver);
        }
        Ok(Answer::Done)
    }

    /// Take back everything that the plugin has set.
    pub fn leave(&mut self, id: u64) -> Result<(), String> {
        self.pixel_sessions.remove(&id);
        if self.plugins.remove(&id).is_none() {
            return Ok(());
        }
        self.drawn = None;
        for all in self.plugin_values.values_mut() {
            all.retain(|(of, _)| *of != id);
        }
        self.override_cues(None)
    }

    /// What overrides the cues: values of plugins, and over them the others.
    fn overriding(&self) -> impl Iterator<Item = (&Key, u16)> {
        let plugins = self.plugin_values.iter();
        let plugins = plugins.filter_map(|(k, all)| Some((k, all.last()?.1)));
        let own = self
            .values
            .iter()
            .filter(|(k, _)| !self.playback.is_lost(k));
        plugins.chain(own.map(|(k, &v)| (k, v)))
    }

    /// No cue takes what a plugin sets.
    fn pin(&mut self) {
        let held = self.plugin_values.iter().filter(|(_, all)| !all.is_empty());
        let pins = held.map(|(k, _)| k.clone()).collect();
        self.playback.set_pins(pins);
    }

    /// Give the playback all of [`Stage::overriding`] anew. With a time, the
    /// change fades.
    fn override_cues(&mut self, fade: Option<(i64, i64)>) -> Result<(), String> {
        // Plugins do not know of a new patch.
        let playback = &self.playback;
        self.plugin_values
            .retain(|(unit, a), all| !all.is_empty() && playback.can_set(unit, a).is_ok());
        self.pin();
        let all: BTreeMap<Key, u16> = self.overriding().map(|(k, v)| (k.clone(), v)).collect();
        self.playback.change_programmer(&all, fade).map_err(text)
    }

    /// The id of the cue that the list started last.
    pub fn current_cue(&self, list: u64) -> Option<&str> {
        self.playback.current_cue(list)
    }

    /// That of speed master 1.
    pub fn tempo(&self) -> u16 {
        self.playback.tempo(1)
    }

    /// That of the speed master with this number.
    pub fn speed_tempo(&self, number: u16) -> u16 {
        self.playback.tempo(number)
    }

    fn dark(&self) -> Answer {
        Answer::Dark {
            blackout: self.playback.is_blackout(),
            master: self.playback.master(),
        }
    }

    fn look(&self, now_us: i64) -> Result<Look, String> {
        let status = self.playback.status(now_us).map_err(text)?;
        let mut held: BTreeMap<u64, usize> = BTreeMap::new();
        for (id, _) in self.plugin_values.values().flatten() {
            *held.entry(*id).or_default() += 1;
        }
        let list = |&number: &u64| {
            Ok(ListLook {
                number,
                current: self.playback.current_cue(number).map(str::to_string),
                follow_left_us: self.following(number, now_us)?.map(|(_, left)| left),
                level: self.playback.level(number),
            })
        };
        let lists = self.lists.keys().map(list);
        let lists = lists.collect::<Result<Vec<ListLook>, String>>()?;
        let main = lists.iter().find(|l| l.number == MAIN);
        let name = |(id, n)| Some((self.plugins.get(&id)?.clone(), n));
        let master = |number| {
            let source = self.sources[speed_master(number)];
            Ok::<_, String>(SpeedMaster {
                source,
                lost: source != TempoSource::Hand && self.silent(source, now_us),
                tempo: self.playback.tempo(number),
                beat: self.playback.beat_at(number, now_us).map_err(text)?,
            })
        };
        let speed_masters = (1..=SPEED_MASTERS as u16).map(master);
        let speed_masters = speed_masters.collect::<Result<Vec<_>, _>>()?;
        Ok(Look {
            plugins: held.into_iter().filter_map(name).collect(),
            current: main.and_then(|l| l.current.clone()),
            fading: status.fading,
            paused: status.paused,
            follow_left_us: main.and_then(|l| l.follow_left_us),
            lists,
            tempo: self.playback.tempo(1),
            beat: self.playback.beat_at(1, now_us).map_err(text)?,
            speed_masters,
            master: self.playback.master(),
            masters: self.playback.master_levels().clone(),
            variables: self.playback.variable_levels().clone(),
            blackout: self.playback.is_blackout(),
            freeze: self.playback.is_freeze(),
            passed: self.playback.passed(),
            sending: self.output.is_some(),
            universes: self.universes(),
            problem: self.problem.clone(),
            one_card: self.one_card,
        })
    }

    fn shown(&self, now_us: i64) -> Result<Drawn, String> {
        match &self.drawn {
            // The last frame will do, and saves calculating all of it again.
            Some((at, shown)) if (0..FRESH_US).contains(&(now_us - at)) => Ok(shown.clone()),
            _ => self.playback.drawn_at(now_us).map_err(text),
        }
    }

    /// How it is after the frame at `now_us`. `last` is an earlier one, and the
    /// count that [`Stage::changes`] had then.
    pub fn snapshot(
        &self,
        now_us: i64,
        last: Option<&(u64, Snapshot)>,
    ) -> Result<Snapshot, String> {
        let same = last.filter(|(changes, _)| *changes == self.changes.0);
        let (rig, lists) = match same {
            Some((_, last)) => (last.rig.clone(), last.lists.clone()),
            None => (Arc::new(self.rig.clone()), Arc::new(self.lists()?)),
        };
        Ok(Snapshot {
            now_us,
            look: Arc::new(self.look(now_us)?),
            values: self.shown(now_us)?.output,
            rig,
            lists,
        })
    }

    fn unit(&self, id: &str, now_us: i64) -> Result<Answer, String> {
        let mut moving = BTreeSet::new();
        let mut values = Vec::new();
        for ((unit, attribute), v) in self.playback.piles_at(now_us).map_err(text)? {
            if let Some((_, param)) = effects::split(attribute) {
                if param == Param::Amount && v > 0 {
                    moving.insert(unit);
                }
            } else if unit == id {
                values.push((attribute.clone(), v));
            }
        }
        let moving = moving.len();
        Ok(Answer::Unit { values, moving })
    }

    /// Where the values of a unit come from.
    fn why(&self, id: &str, now_us: i64) -> Result<Vec<Why>, String> {
        let renderer = self.playback.renderer();
        let names = renderer.places();
        let places = names.of_unit(id).ok_or("no such unit")?;
        let claims = self.playback.claims(id, now_us).map_err(text)?;
        let mut states = BTreeMap::new();
        for (&number, list) in &self.lists {
            let current = self.playback.current_cue(number);
            // The current cue may have been removed.
            let state = current.and_then(|cue| list.cues.state_of(cue, id).ok());
            states.insert(number, state.unwrap_or_default());
        }
        let sources = |attribute: &str| {
            let claims = claims.get(attribute).map_or(&[][..], |(_, all)| all);
            let mut all: Vec<Source> = claims
                .iter()
                .map(|c| {
                    let state = states.get(&c.list).and_then(|s| s.get(attribute));
                    let state = state.filter(|(v, _)| !c.released && *v == c.target);
                    Source {
                        from: Origin::List {
                            number: c.list,
                            cue: state.map(|(_, cue)| cue.to_string()),
                            released: c.released,
                            level: c.level,
                        },
                        value: c.target,
                        cover: c.cover,
                        moving: c.moving,
                    }
                })
                .collect();
            let over = |from, value| Source {
                from,
                value,
                cover: u16::MAX,
                moving: false,
            };
            let key = (id.to_string(), attribute.to_string());
            let plugins = self.plugin_values.get(&key).into_iter().flatten();
            all.extend(plugins.filter_map(|(plugin, v)| {
                let name = self.plugins.get(plugin)?.clone();
                Some(over(Origin::Plugin(name), *v))
            }));
            let glide = self.playback.glide(&key, now_us);
            let hand = self.values.get(&key).map(|v| Source {
                moving: glide.is_some_and(|(_, out)| !out),
                ..over(Origin::Hand, *v)
            });
            match self.playback.is_passed(&key) {
                false => all.extend(hand),
                // Under the list that has it. An effect can also be gone because of
                // what it moves, and offsets of lists are not over each other.
                true if !all.is_empty() && !attribute.ends_with(".offset") => {
                    all.splice(all.len() - 1..all.len() - 1, hand);
                }
                true => {}
            }
            if let Some((v, true)) = glide {
                all.push(Source {
                    moving: true,
                    ..over(Origin::Hand, v)
                });
            }
            all
        };
        let Drawn { plain, output } = self.shown(now_us)?;
        let level = |shown: &Shown, place: usize| {
            let set = shown.values().get(place).copied().flatten();
            set.unwrap_or(renderer.defaults()[place])
        };
        let name = |place: usize| names.at(place).map_or("", |(_, a)| a);
        let mut out: Vec<Why> = places
            .clone()
            .map(|place| {
                let attribute = name(place);
                let amount = Param::Amount.of(attribute);
                let mut effect = sources(&amount);
                // One that is set to nothing, or that another list hides, moves
                // nothing.
                let moves = match effect.last() {
                    Some(Source {
                        from: Origin::List { .. },
                        ..
                    }) => claims.get(amount.as_str()).map_or(0, |(v, _)| *v),
                    last => last.map_or(0, |s| s.value),
                };
                if moves == 0 {
                    effect.clear();
                }
                let mut offset = sources(&Param::Offset.of(attribute));
                // One that is set by hand or by a plugin goes before the lists.
                let over = |s: &Source| !matches!(s.from, Origin::List { .. });
                if offset.last().is_some_and(over) {
                    offset.drain(..offset.len() - 1);
                }
                offset.retain(|s| s.value != NO_OFFSET || s.moving);
                Why {
                    attribute: attribute.to_string(),
                    default: renderer.defaults()[place],
                    sources: sources(attribute),
                    effect,
                    offset,
                    plain: level(&plain, place),
                    output: level(&output, place),
                    scaled_by: Vec::new(),
                    inverted: false,
                    channels: Vec::new(),
                }
            })
            .collect();
        for way in renderer.ways(places.clone()) {
            let why = &mut out[way.place - places.start];
            why.scaled_by = way.scaled_by.iter().map(|&p| name(p).into()).collect();
            why.inverted = way.inverted;
            let channel = |&(universe, channel): &(usize, usize)| {
                let frame = self.frames.get(universe)?;
                let number = *renderer.universes().get(universe)?;
                Some((number, channel as u16 + 1, *frame.get(channel)?))
            };
            why.channels = way.channels.iter().filter_map(channel).collect();
        }
        Ok(out)
    }

    /// Fade everything out, and begin without lists.
    fn let_go(&mut self, now_us: i64) -> Result<(), String> {
        if self.playback.is_paused() {
            self.playback.resume(now_us).map_err(text)?;
        }
        for (&number, list) in &self.lists {
            if self.playback.current_cue(number).is_some() {
                let time = self.release_time(Some(list));
                let done = self.playback.release(number, now_us, time);
                done.map_err(text)?;
            }
        }
        self.playback.retire();
        self.lists = BTreeMap::from([(MAIN, Listed::default())]);
        self.taps.iter_mut().for_each(Vec::clear);
        Ok(())
    }

    fn edit(&mut self, edit: Edit, now_us: i64) -> Result<(), String> {
        // This can fail, so it comes before everything that changes something.
        let renderer = match &edit.patch {
            Some(patch) => Some(rig::renderer(&patch.units, &patch.types)?),
            None => None,
        };
        let library = edit.library.map(library::Held::new).transpose()?;
        let new_patch = renderer.is_some();
        let new_routes = edit.routes.is_some();
        let routes = edit.routes.unwrap_or_else(|| self.routes.clone());
        if new_patch || new_routes {
            let renderer = renderer.as_ref().unwrap_or(self.playback.renderer());
            routes.targets(&universes(renderer))?;
        }
        // LPX1 slots name stable fixture/attribute pairs, never addresses.
        // As with Set, override_cues drops missing keys and set checks the
        // new renderer. Keep the epoch so a rig change can still release.
        if edit.fresh {
            self.let_go(now_us)?;
        }
        self.routes = routes;
        if let Some(patch) = &edit.patch {
            let unit = |(&number, unit): (&u64, &Unit)| {
                let profile = patch.types.get(&unit.kind);
                let names = profile.into_iter().flat_map(|p| {
                    let names = p.names().filter(|n| rig::takes(p, n));
                    names.map(str::to_string)
                });
                RigUnit {
                    number,
                    id: unit.fixture.clone(),
                    attributes: names.collect(),
                    kind: unit.kind.clone(),
                    inverted: profile
                        .into_iter()
                        .flat_map(|p| p.inverted())
                        .map(str::to_string)
                        .collect(),
                }
            };
            self.rig = patch.units.iter().map(unit).collect();
        }
        if edit.patch.is_some()
            || new_routes
            || edit.whole
            || edit.show.is_some()
            || library.is_some()
            || !edit.lists.is_empty()
            || !edit.lists_gone.is_empty()
        {
            self.changes.0 += 1;
        }
        self.show = edit.show.or(self.show.take());
        if let Some(patch) = edit.patch {
            self.patch = Some(Arc::new(patch));
        }
        let passed = self.playback.passed_keys();
        if let Some(renderer) = renderer {
            self.playback.set_renderer(renderer);
            self.frames = vec![[0; FRAME_SIZE]; self.universes().len()];
        }
        if new_patch || new_routes {
            let universes = self.universes();
            if let Some(output) = &mut self.output {
                output.set(&universes, &self.routes).map_err(text)?;
            }
        }
        self.fade = edit.fade.unwrap_or(self.fade);
        if let Some(masters) = edit.masters {
            self.playback.set_masters(masters);
        }
        if let Some(library) = library {
            self.playback.set_library(library);
        }
        let new_cues = edit.whole || !edit.lists.is_empty();
        let mut gone = edit.lists_gone;
        if edit.whole {
            let kept = |n: &u64| *n == MAIN || edit.lists.iter().any(|l| l.number == *n);
            gone.extend(self.lists.keys().filter(|n| !kept(n)));
            for list in self.lists.values_mut() {
                list.cues = Arc::default();
            }
            self.values.clear();
        }
        for number in gone {
            let list = self.lists.remove(&number);
            let time = self.release_time(list.as_ref());
            // Its light fades out as after a release.
            if self.playback.current_cue(number).is_some() {
                let done = self.playback.release(number, now_us, time);
                done.map_err(text)?;
            }
        }
        let mut stored = BTreeMap::new();
        for new in edit.lists {
            let priority = self.playback.set_priorities(
                new.number,
                new.priority,
                new.priorities,
                now_us,
                self.fade,
            );
            priority.map_err(text)?;
            let mix = self
                .playback
                .set_mix(new.number, new.mix, now_us, self.fade);
            mix.map_err(text)?;
            self.playback.set_fade_in(new.number, new.fade_us);
            let faders = self
                .playback
                .set_faders(new.number, new.faders, now_us, self.fade);
            faders.map_err(text)?;
            if let Some(what) = new.stored {
                stored.insert(new.number, what);
            }
            let list = self.lists.entry(new.number).or_default();
            list.shown = new.shown;
            list.name = new.name;
            list.release_us = new.release_us;
            Arc::make_mut(&mut list.cues).update(new.cues, &new.cues_gone);
        }
        for key in &edit.values_gone {
            self.values.remove(key);
        }
        for (unit, attribute, v) in &edit.values {
            let key = (unit.clone(), attribute.clone());
            self.values.insert(key, *v);
        }
        // What cues have taken comes back where it is set now.
        let set: BTreeSet<Key> = match edit.whole {
            true => edit.values_new.iter().cloned().collect(),
            false => {
                let set = edit.values.iter();
                set.map(|(u, a, _)| (u.clone(), a.clone())).collect()
            }
        };
        let values = &self.values;
        self.playback
            .find_again(|k| set.contains(k) || !values.contains_key(k));
        let fade = edit.values_us.map(|us| (us, now_us));
        if fade.is_some() {
            self.override_cues(fade)?;
        } else if edit.whole || new_patch || !edit.values_gone.is_empty() {
            self.override_cues(None)?;
        } else {
            for (unit, attribute, v) in &edit.values {
                let set = self.playback.set_programmer(unit, attribute, (*v).into());
                set.map_err(text)?;
            }
        }
        // A preview that is gone with the desk that showed it, as after a
        // restart, leaves a cue what it had.
        let before = std::mem::replace(&mut self.previews, edit.previews);
        let ended: Vec<Key> = match edit.whole {
            true => before
                .into_iter()
                .filter(|(u, a, _, taken)| {
                    let still = |p: &Preview| p.0 == *u && p.1 == *a;
                    *taken && !self.previews.iter().any(still)
                })
                .map(|(u, a, ..)| (u, a))
                // What is set now, as a returned value, is not the cue's.
                .filter(|key| !set.contains(key))
                .collect(),
            false => Vec::new(),
        };
        // Cues keep what they have taken, except for what is set now.
        if edit.whole || new_patch {
            self.playback.pass(&passed);
        }
        for key in &set {
            self.playback.touch(key);
        }
        for key in edit.values_taken.iter().chain(&ended) {
            self.playback.give_back(key);
        }
        if !new_cues && !new_patch {
            return Ok(());
        }
        for (&number, list) in &self.lists {
            match self
                .playback
                .refresh(number, &list.cues, stored.get(&number), now_us)
            {
                // The current cue was removed: its look stays until the next one.
                Err(playback::Error::Cues(cues::Error::UnknownCue)) => {}
                other => other.map_err(text)?,
            }
        }
        Ok(())
    }

    /// A beat now. From the second tap in a row, the time between them is the
    /// tempo. One tap alone only moves the beat.
    fn tap(&mut self, number: u16, now_us: i64) -> Result<bool, String> {
        let taps = &mut self.taps[speed_master(number)];
        let last = taps.last().map(|t| now_us - t);
        let shortest = 60e6 * SPEED_UNIT / f64::from(MAX_TEMPO);
        // Allow for taps that are a little early at the fastest tempo.
        if last.is_some_and(|d| (d as f64) < shortest * 0.8) {
            return Err("tapped too fast, the highest tempo is 300 BPM".into());
        }
        if last.is_some_and(|d| d > TAP_PAUSE_US) {
            taps.clear();
        }
        // A tap far from the rhythm so far is a new tempo.
        if let (Some(last), [first, .., end]) = (last, taps.as_slice()) {
            let usual = (end - first) as f64 / (taps.len() - 1) as f64;
            if !(0.82..1.22).contains(&(last as f64 / usual)) {
                taps.drain(..taps.len() - 1);
            }
        }
        taps.push(now_us);
        if taps.len() > TAPS {
            taps.remove(0);
        }
        let mut found = false;
        if let [first, .., end] = taps.as_slice() {
            let each = (end - first) as f64 / (taps.len() - 1) as f64;
            let tempo = (60e6 * SPEED_UNIT / each).round();
            let tempo = tempo.clamp(f64::from(MIN_TEMPO), f64::from(MAX_TEMPO));
            self.playback
                .set_tempo(number, tempo as u16, now_us)
                .map_err(text)?;
            found = true;
        }
        self.playback.align_beat(number, now_us).map_err(text)?;
        Ok(found)
    }

    fn start(&mut self, number: u64, id: &str, now_us: i64, follow: bool) -> Result<(), String> {
        let list = self.lists.get_mut(&number);
        let list = list.ok_or_else(|| format!("no cue list {number}"))?;
        self.changes.1 += 1;
        let fade = list.cues.timing(id).map_err(text)?.unwrap_or(self.fade);
        self.playback
            .goto(number, &list.cues, id, now_us, fade)
            .map_err(text)?;
        list.follow = follow;
        // A speed master that follows a source keeps to it.
        let tempo = list.cues.tempo(id).map_err(text)?;
        if let Some(tempo) = tempo.filter(|_| self.sources[0] == TempoSource::Hand) {
            self.set_tempo(1, tempo, now_us)?;
        }
        Ok(())
    }

    /// The next cue of a list and the time until it starts by itself (negative if that
    /// time has passed).
    fn following(&self, number: u64, now_us: i64) -> Result<Option<(String, i64)>, String> {
        let Some(list) = self.lists.get(&number).filter(|l| l.follow) else {
            return Ok(None);
        };
        let elapsed = self.playback.cue_elapsed_us(number, now_us);
        let current = self.playback.current_cue(number);
        let (Some(id), Some(elapsed)) = (current, elapsed.map_err(text)?) else {
            return Ok(None);
        };
        // The current cue may have been removed; then nothing follows it.
        let follow = list.cues.follow_us(id).unwrap_or(None);
        let hang = list.cues.hang_us(id).unwrap_or(None);
        let paced = |us| self.playback.paced_us(number, us);
        // From the start of the current cue. A time that cannot be worked out
        // starts nothing.
        let after = match follow {
            Some(follow) => Some(paced(follow)),
            None => hang
                .zip(self.playback.cue_complete_us(number))
                .and_then(|(hang, complete)| complete.checked_add(paced(hang)))
                .map(|after| after.max(0)),
        };
        // The last cue has nothing to follow it.
        let next = self.playback.next_cue(number, &list.cues).ok();
        Ok(next.zip(after.and_then(|after| after.checked_sub(elapsed))))
    }

    /// The coarse channels of each unit in the frame that was rendered at
    /// `now_us`, or `None` if there is no such frame. Units that a plugin holds
    /// a value of are left out, and with `artnet_alone` those that go only as
    /// Art-Net.
    pub fn levels(&self, artnet_alone: bool, now_us: i64) -> Option<Vec<Option<Vec<u8>>>> {
        let rendered = self.drawn.as_ref().is_some_and(|(at, _)| *at == now_us);
        rendered.then(|| self.coarse_of(&self.frames, artnet_alone))
    }

    /// The same of what a frame at `now_us` would be. Changes nothing.
    pub fn levels_at(&self, now_us: i64) -> Result<Vec<Option<Vec<u8>>>, String> {
        let drawn = self.playback.drawn_at(now_us).map_err(text)?;
        let mut frames = vec![[0; FRAME_SIZE]; self.frames.len()];
        let renderer = self.playback.renderer();
        let done = renderer.draw(drawn.output.values(), &mut frames);
        done.map_err(text)?;
        Ok(self.coarse_of(&frames, false))
    }

    /// For each unit, in order of id. Fine channels are left out, as the least
    /// difference in time turns them over.
    fn coarse_of(&self, frames: &[Frame], artnet_alone: bool) -> Vec<Option<Vec<u8>>> {
        let renderer = self.playback.renderer();
        let places = renderer.places();
        let universes = self.universes();
        let skip = |universe: &i64| {
            let routes = self.routes.of(*universe);
            artnet_alone
                && !routes.is_empty()
                && routes.iter().all(|r| r.protocol == Protocol::Artnet)
        };
        let skipped: Vec<bool> = universes.iter().map(skip).collect();
        let mut unit_of = vec![0; renderer.defaults().len()];
        let mut units = Vec::new();
        let held = self.plugin_values.iter();
        let held = held.filter(|(_, all)| !all.is_empty());
        let held = held.map(|((unit, _), _)| unit.as_str());
        // Nor has a backup what is laid over the output.
        let held: BTreeSet<&str> = held.chain(self.playback.laid_over_units()).collect();
        for (n, unit) in renderer.fixtures().enumerate() {
            units.push((!held.contains(unit.as_str())).then(Vec::new));
            for place in places.of_unit(unit).into_iter().flatten() {
                unit_of[place] = n;
            }
        }
        for (place, universe, channel) in renderer.coarse() {
            let unit = &mut units[unit_of[place]];
            match unit {
                _ if skipped[universe] => *unit = None,
                Some(levels) => levels.push(frames[universe][channel]),
                None => {}
            }
        }
        units
    }

    /// Start the cues that were due by `now_us`, each at its exact time.
    pub fn advance(&mut self, now_us: i64) -> Result<(), String> {
        while !self.playback.is_paused() {
            // Time does not run backwards, so the earliest of all lists is first.
            let mut first: Option<(i64, u64, String)> = None;
            for &number in self.lists.keys() {
                if let Some((next, left)) = self.following(number, now_us)? {
                    if left <= 0 && first.as_ref().is_none_or(|(l, ..)| left < *l) {
                        first = Some((left, number, next));
                    }
                }
            }
            let Some((left, number, next)) = first else {
                break;
            };
            // An edit can make a cue due before the last command, and time does
            // not run backwards.
            let at = now_us.saturating_add(left).max(self.playback.last_us());
            self.start(number, &next, at, true)?;
        }
        for (&number, list) in &self.lists {
            let done = self.playback.prepare(number, &list.cues, now_us);
            if done.map_err(text)? {
                self.changes.1 += 1;
                self.drawn = None;
            }
        }
        Ok(())
    }

    /// Render the frames for `now_us` and send them, if there is an output.
    /// If rendering fails, the previous frames are sent again.
    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        let result = self.frame(now_us);
        self.problem = result.clone().err();
        let lone = self.output.as_ref().and_then(Output::lone_trouble);
        // Not if something else is wrong too.
        let lone = lone.filter(|(_, why)| Some(why) == self.problem.as_ref());
        self.one_card = lone.map(|(card, _)| card);
        result
    }

    /// Say what is wrong with the network cards of `output` if nothing else is,
    /// also for one that is held back and not [attached](Stage::attach).
    pub fn note_cards(&mut self, output: &mut Output) {
        output.watch();
        if self.problem.is_none() {
            self.problem = output.trouble();
            self.one_card = output.lone_trouble().map(|(card, _)| card);
        }
    }

    fn frame(&mut self, now_us: i64) -> Result<(), String> {
        let advanced = self.advance(now_us);
        let rendered = self.playback.render_into(now_us, &mut self.frames);
        let rendered = rendered.map(|out| self.drawn = Some((now_us, out)));
        let universes = self.universes();
        if let Some(out) = &mut self.output {
            out.watch();
            out.only_while_awake(self.awake);
        }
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
        // Of one of two network cards, which is more than of one universe.
        if let Some(wrong) = self.output.as_ref().and_then(Output::trouble) {
            return Err(wrong);
        }
        report(failed)
    }

    /// See [`Output::switch`].
    pub fn switch_network(&mut self, network: usize, on: bool) -> Result<(), String> {
        match &mut self.output {
            Some(output) => output.switch(network, on),
            None if on => Ok(()),
            None => Err("nothing is sent now, so there is nothing to try".into()),
        }
    }

    /// Send on all networks again.
    pub fn networks_on(&mut self) {
        if let Some(output) = &mut self.output {
            output.all_on();
        }
    }

    /// The output that sends, if there is one.
    pub fn output(&self) -> Option<&Output> {
        self.output.as_ref()
    }

    /// End what is sent. Does nothing in a dry run.
    pub fn stop(&mut self) -> Result<(), String> {
        report(self.output.as_mut().map(Output::stop).unwrap_or_default())
    }
}

fn universes(renderer: &Renderer) -> Vec<i64> {
    let all = renderer.universes().iter();
    // Out of range becomes 0, which is refused.
    all.map(|&u| i64::try_from(u).unwrap_or(0)).collect()
}

fn cues_of(cues: &CueList) -> Result<Vec<Cue>, String> {
    let cue = |id: String| {
        let number = cues.number(&id).map_err(text)?.to_string();
        let name = cues.name(&id).map_err(text)?.map(str::to_string);
        Ok(Cue { id, number, name })
    };
    cues.order().into_iter().map(cue).collect()
}

fn by_unit<V: From<u16>>(values: BTreeMap<Key, u16>) -> BTreeMap<String, BTreeMap<String, V>> {
    let mut out: BTreeMap<String, BTreeMap<String, V>> = BTreeMap::new();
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
