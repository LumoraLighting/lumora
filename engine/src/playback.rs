//! Cue playback with fades. Runs cue lists and produces DMX frames.
//!
//! Built from [`CueList`], [`Fade`] and [`Renderer`]; nothing is
//! reimplemented here. Time is always an argument in microseconds and no clock
//! is read. Reading values never changes what later commands or reads return.
//!
//! * Every command (`go`, `back`, `goto`, `pause`, `resume`, `release`) takes
//!   the current time and, where it starts a fade, [`FadeSettings`]. Own times in
//!   a cue go before those. A command
//!   that fails changes nothing. Time going backwards is an error, for
//!   commands and for reads.
//! * The target state is taken from the cue list when the command is given.
//!   Later edits to the cue list take effect at the next command.
//! * Each attribute fades from its current value. An attribute whose target
//!   is unchanged keeps its running fade. A newly active attribute fades from
//!   its profile default. A released one fades to its profile default and is
//!   then removed from the values.
//! * An attribute with [`Transition::Snap`] holds its value during the delay
//!   and then goes straight to the target; up and down times and the curve do
//!   not apply to it.
//! * Each list plays by itself, and several can hold the same attribute. The one
//!   whose cue set it last wins; what a cue only tracks from earlier cues does
//!   not take anything back. A new value fades from what is on stage, and a
//!   released one fades to what the lists under it say by then. A list
//!   with a higher priority goes before that.
//! * A list that wins an attribute also hides the effects that other lists had
//!   on it from before.
//! * The level of a list scales the dimmers that it holds.
//! * `pause` freezes a virtual clock, so all values are held exactly and a
//!   resumed fade continues with its remaining time. A command while paused
//!   first resumes, from the held values. `pause` while paused and `resume`
//!   while running are no-ops.
//! * `go` and `back` move relative to the current cue ID. If that cue no
//!   longer exists, they return [`Error::CurrentCueMissing`]; `goto` and
//!   `release` still work. A renumbered cue is still found by its ID, and
//!   next/previous follow the new order. `release` clears the current cue, so
//!   the next `go` starts at the first cue.
//! * A cue whose attribute has no profile default (unpatched fixture or
//!   unknown attribute) makes the command fail with
//!   [`Error::UnknownAttribute`]. So does `set_programmer`, because one
//!   unknown value would otherwise stop every frame from rendering. Setting a
//!   [`Transition::Locked`] attribute fails the same way with
//!   [`Error::LockedAttribute`]; releasing one is allowed and does nothing.
//! * A cue may shift its values from unit to unit, see [`cues::Shift`]. That comes
//!   on top of the delay.
//! * Move in black: a unit that is dark takes over early what it will have in the
//!   cue that lights it next, if that cue wants it ([`CueList::mib`]). Call
//!   [`Playback::prepare`] for that. It counts what is on stage, so a unit that
//!   another list or the programmer lights waits, and one that another list
//!   holds in any way is left alone.
//! * Values such as `dimmer.speed` describe an effect, see [`crate::effects`].
//!   Only attributes that fade can have one. `amount` and `to` fade with the
//!   cue. The others change at once, or after `amount` has faded out when the
//!   effect is released, so an effect keeps its movement while it fades.
//!   Pausing holds effects too.
//! * The master and blackout come last. They scale `dimmer` on every fixture
//!   that has one, whatever cues, effects and the programmer say, and they work
//!   while paused. No stored value changes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cells;
use crate::cues::{self, CueList, Delays};
use crate::effects::{self, Beat, Clocks, Param, Running, DEFAULT_TEMPO};
pub use crate::fade::FadeSettings;
use crate::fade::{self, Fade};
use crate::merge;
use crate::profile::{self, Frame, Renderer, Transition, Values, DIMMER};
use crate::text::pairs;

pub type Key = (String, String);

const FULL: u16 = u16::MAX;
/// How long units take to get ready in the dark.
const PREPARE: FadeSettings = FadeSettings {
    delay_us: 0,
    up_us: 2_000_000,
    down_us: 2_000_000,
    curve: fade::Curve::EaseInOut,
};
/// The priority of a list that has not been given one.
pub const NORMAL: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// `go` on the last cue.
    EndOfList,
    /// `go` on an empty list.
    EmptyList,
    /// `back` on the first cue.
    StartOfList,
    /// `back` while no cue is current.
    NoCurrentCue,
    /// The current cue was deleted from the list.
    CurrentCueMissing,
    /// An effect on an attribute that does not fade, such as a wheel.
    NoEffect,
    /// A cue or programmer value sets an attribute that has no profile default.
    UnknownAttribute,
    /// A cue or programmer value sets an attribute that the profile locks.
    LockedAttribute,
    TimeWentBackwards,
    TimeOverflow,
    Cues(cues::Error),
    Fade(fade::Error),
    Merge(merge::Error),
    Render(profile::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EndOfList => write!(f, "already at the last cue"),
            Error::EmptyList => write!(f, "cue list is empty"),
            Error::StartOfList => write!(f, "already at the first cue"),
            Error::NoCurrentCue => write!(f, "no current cue"),
            Error::CurrentCueMissing => write!(
                f,
                "current cue no longer exists, go to another cue by number"
            ),
            Error::NoEffect => write!(f, "attribute cannot have an effect"),
            Error::UnknownAttribute => write!(f, "attribute has no profile default"),
            Error::LockedAttribute => write!(f, "attribute is locked"),
            Error::TimeWentBackwards => write!(f, "time must not go backwards"),
            Error::TimeOverflow => write!(f, "time out of range"),
            Error::Cues(e) => e.fmt(f),
            Error::Fade(e) => e.fmt(f),
            Error::Merge(e) => e.fmt(f),
            Error::Render(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<cues::Error> for Error {
    fn from(e: cues::Error) -> Self {
        Error::Cues(e)
    }
}
impl From<fade::Error> for Error {
    fn from(e: fade::Error) -> Self {
        Error::Fade(e)
    }
}
impl From<merge::Error> for Error {
    fn from(e: merge::Error) -> Self {
        Error::Merge(e)
    }
}
impl From<profile::Error> for Error {
    fn from(e: profile::Error) -> Self {
        Error::Render(e)
    }
}

impl Saved {
    pub fn last_us(&self) -> i64 {
        self.last_us.unwrap_or(0)
    }
}

/// Playback state at a given time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Some attribute has not reached its target (also true while paused).
    pub fading: bool,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Track {
    /// The value, and how much this covers what is under it, where 65535 is
    /// all. Only needed until `settled_us`, so they are not in the way of the
    /// rest, which is read for every frame.
    fades: Box<(Fade, Fade)>,
    /// What was under it when the fade began. The fade counts on that, so only
    /// what has changed there since is added, as far as it is not covered.
    base: u16,
    /// Target value of the fade.
    target: u16,
    /// From here on, `fades` no longer change.
    settled_us: i128,
    /// Virtual time at which the fade is complete.
    end_us: i128,
    /// Fading to (and then removed at) what is under it.
    released: bool,
    default: u16,
    /// Goes straight to the target after the delay.
    snap: bool,
}

/// Where a [`Track`] begins.
struct Begin {
    from: u16,
    cover: u16,
    base: u16,
    /// Whether other lists hold the attribute too.
    shared: bool,
}

impl Track {
    fn start(
        begin: Begin,
        to: u16,
        vt: i64,
        s: FadeSettings,
        released: bool,
        (default, snap): (u16, bool),
    ) -> Result<Track, Error> {
        let from = begin.from;
        // A fade without duration steps to its target after the delay.
        let s = if snap {
            FadeSettings {
                up_us: 0,
                down_us: 0,
                ..s
            }
        } else {
            s
        };
        let fade = Fade::new(
            i64::from(from),
            i64::from(to),
            vt,
            s.delay_us,
            s.up_us,
            s.down_us,
            s.curve,
        )?;
        let span = match to.cmp(&from) {
            // Alone, there is nothing to wait for.
            std::cmp::Ordering::Equal if !begin.shared => 0,
            std::cmp::Ordering::Equal => i128::from(s.delay_us) + i128::from(s.up_us),
            std::cmp::Ordering::Greater => i128::from(s.delay_us) + i128::from(s.up_us),
            std::cmp::Ordering::Less => i128::from(s.delay_us) + i128::from(s.down_us),
        };
        let time = if to < from { s.down_us } else { s.up_us };
        let cover = Fade::new(
            i64::from(begin.cover),
            if released { 0 } else { i64::from(FULL) },
            vt,
            s.delay_us,
            time,
            time,
            s.curve,
        )?;
        Ok(Track {
            fades: Box::new((fade, cover)),
            base: begin.base,
            target: to,
            end_us: i128::from(vt) + span,
            settled_us: i128::from(vt) + i128::from(s.delay_us) + i128::from(time),
            released,
            default,
            snap,
        })
    }

    fn value(&self, vt: i64) -> u16 {
        match i128::from(vt) < self.settled_us {
            true => self.fades.0.value_at(vt),
            false => self.target,
        }
    }

    fn covers(&self, vt: i64) -> u16 {
        match i128::from(vt) < self.settled_us {
            true => self.fades.1.value_at(vt),
            false if self.released => 0,
            false => FULL,
        }
    }

    /// It has not reached its target.
    fn moving(&self, vt: i64) -> bool {
        i128::from(vt) < self.end_us && !(self.released && self.value(vt) == self.target)
    }

    /// Turn a fade that goes the right way into a release.
    fn released(&self, vt: i64, s: FadeSettings) -> Result<Track, Error> {
        let cover = self
            .fades
            .1
            .retarget(vt, 0, s.delay_us, s.up_us, s.down_us, s.curve)?;
        let end = i128::from(vt) + i128::from(s.delay_us) + i128::from(s.down_us);
        Ok(Track {
            released: true,
            settled_us: self.settled_us.max(end),
            fades: Box::new((self.fades.0.clone(), cover)),
            ..self.clone()
        })
    }
}

/// What one list wants for an attribute.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Layer {
    list: u64,
    /// The higher one wins: the priority of its list, and then which command put
    /// it where it is.
    rank: (u8, u64),
    track: Track,
}

/// The layers of each attribute, with the one that wins last.
type Tracks = BTreeMap<Key, Vec<Layer>>;

/// All that goes on, for a playback that carries on from here. Quick to make.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    lists: BTreeMap<u64, Playing>,
    #[serde(serialize_with = "write_tracks", deserialize_with = "read_tracks")]
    tracks: Arc<Tracks>,
    count: u64,
    last_us: Option<i64>,
    offset_us: i64,
    paused_at: Option<i64>,
    clocks: Clocks,
    beat: Beat,
    master: u16,
    blackout: bool,
}

fn write_tracks<S: Serializer>(tracks: &Arc<Tracks>, s: S) -> Result<S::Ok, S::Error> {
    pairs::serialize(tracks, s)
}

fn read_tracks<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Tracks>, D::Error> {
    pairs::deserialize(d).map(Arc::new)
}

/// A dark unit that a later cue lights.
struct Next {
    /// What lights it: its dimmers, and the effects on them.
    lights: Vec<Key>,
    /// What it will have in that cue, without `lights`.
    values: Vec<(Key, (u16, String))>,
}

/// By unit.
type Plan = BTreeMap<String, Next>;

/// Whether the attribute, or an effect on it, is about brightness.
fn is_light(attribute: &str) -> bool {
    let attribute = effects::split(attribute).map_or(attribute, |(a, _)| a);
    let attribute = cells::split(attribute).map_or(attribute, |(a, _)| a);
    cues::group_of(attribute) == DIMMER
}

/// `target` where the units that are `ready` have what is planned for them.
fn ahead(mut target: cues::State, plan: &Plan, ready: &BTreeSet<String>) -> cues::State {
    if ready.is_empty() {
        return target;
    }
    target.retain(|(unit, attribute), _| !ready.contains(unit) || is_light(attribute));
    let next = ready.iter().filter_map(|unit| plan.get(unit));
    target.extend(next.flat_map(|n| n.values.iter().cloned()));
    target
}

/// The last layer of a pile and the result.
#[derive(Clone, Copy)]
struct Pile {
    /// Without the last layer.
    under: u16,
    /// With the last layer, but before the level of its list.
    own: u16,
    value: u16,
    /// Whether any list still holds it.
    held: bool,
}

/// One cue list.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Playing {
    current: Option<String>,
    /// Virtual time at which the last fade command was given.
    started_us: Option<i64>,
    level: u16,
    priority: u8,
    /// Units that are dark and have gone ahead to a later cue.
    #[serde(default)]
    ready: BTreeSet<String>,
}

impl Default for Playing {
    fn default() -> Playing {
        Playing {
            current: None,
            started_us: None,
            level: FULL,
            priority: NORMAL,
            ready: BTreeSet::new(),
        }
    }
}

/// `a` with `part` of 65535 of the way to `b`.
fn between(a: u16, b: u16, part: u16) -> u16 {
    let step = (i64::from(b) - i64::from(a)) * i64::from(part);
    let full = i64::from(FULL);
    (i64::from(a) + (step + full / 2).div_euclid(full)) as u16
}

/// Whether the level of a list applies to its value. A cell without a dimmer
/// for the whole unit in the same list is scaled by itself.
fn dims<'a>(name: &str, list: u64, near: impl Fn(&str) -> Option<&'a [Layer]>) -> bool {
    let attribute = match effects::split(name) {
        Some((attribute, Param::To)) => attribute,
        Some(_) => return false,
        None => name,
    };
    match cells::split(attribute) {
        Some((DIMMER, _)) => !near(DIMMER).is_some_and(|p| p.iter().any(|l| l.list == list)),
        _ => attribute == DIMMER,
    }
}

/// How much of an effect shows, after what other lists have set since for the
/// attribute that it moves. 65535 for all that is not an effect.
fn shows<'a>(
    name: &str,
    layer: &Layer,
    vt: i64,
    near: impl Fn(&str) -> Option<&'a [Layer]>,
) -> u16 {
    let Some((attribute, Param::Amount)) = effects::split(name) else {
        return FULL;
    };
    near(attribute)
        .into_iter()
        .flatten()
        .fold(FULL, |shows, over| {
            let cover = over.track.covers(vt);
            match over.list == layer.list {
                true => between(shows, FULL, cover),
                false if over.rank > layer.rank => between(shows, 0, cover),
                false => shows,
            }
        })
}

/// The attributes of a unit so far, going through [`Tracks`] in order. An
/// attribute comes before its cells and effects, so what these need is always
/// there, without looking it up among all units.
#[derive(Default)]
struct Before<'a> {
    unit: &'a str,
    seen: Vec<(&'a str, &'a [Layer])>,
}

impl<'a> Before<'a> {
    fn push(&mut self, (unit, attribute): &'a Key, layers: &'a [Layer]) {
        if self.unit != unit {
            self.unit = unit;
            self.seen.clear();
        }
        self.seen.push((attribute, layers));
    }

    fn get(&self, attribute: &str) -> Option<&'a [Layer]> {
        let i = self.seen.binary_search_by(|(a, _)| (*a).cmp(attribute));
        Some(self.seen[i.ok()?].1)
    }
}

fn position(order: &[String], cue_id: &str) -> Result<usize, Error> {
    let found = order.iter().position(|c| c == cue_id);
    found.ok_or(Error::CurrentCueMissing)
}

pub struct Playback {
    renderer: Renderer,
    /// These override the cues.
    programmer: BTreeMap<Key, u16>,
    lists: BTreeMap<u64, Playing>,
    /// Of the lists with units that can get ready.
    plans: BTreeMap<u64, Plan>,
    tracks: Arc<Tracks>,
    /// Counts the commands that start or release cues.
    count: u64,
    /// Time of the last command; nothing may be earlier.
    last_us: Option<i64>,
    /// Total time spent paused. Virtual time is real time minus this.
    offset_us: i64,
    paused_at: Option<i64>,
    clocks: Clocks,
    beat: Beat,
    /// 65535 is full.
    master: u16,
    blackout: bool,
}

impl Playback {
    pub fn new(renderer: Renderer) -> Self {
        Playback {
            renderer,
            programmer: BTreeMap::new(),
            lists: BTreeMap::new(),
            plans: BTreeMap::new(),
            tracks: Arc::default(),
            count: 0,
            last_us: None,
            offset_us: 0,
            paused_at: None,
            clocks: Clocks::default(),
            beat: Beat::new(DEFAULT_TEMPO),
            master: u16::MAX,
            blackout: false,
        }
    }

    pub fn save(&self) -> Saved {
        Saved {
            lists: self.lists.clone(),
            tracks: self.tracks.clone(),
            count: self.count,
            last_us: self.last_us,
            offset_us: self.offset_us,
            paused_at: self.paused_at,
            clocks: self.clocks.clone(),
            beat: self.beat,
            master: self.master,
            blackout: self.blackout,
        }
    }

    /// Carry on from there, except for the programmer. Nothing may ask for an
    /// earlier time than [`Saved::last_us`]. Call [`Playback::replan`] with the cues.
    pub fn restore(&mut self, saved: Saved) {
        self.lists = saved.lists;
        self.plans.clear();
        self.tracks = saved.tracks;
        self.count = saved.count;
        self.last_us = saved.last_us;
        self.offset_us = saved.offset_us;
        self.paused_at = saved.paused_at;
        self.clocks = saved.clocks;
        self.beat = saved.beat;
        self.master = saved.master;
        self.blackout = saved.blackout;
        // The patch may have changed since.
        self.fit();
    }

    /// Whether effects run, so that they are somewhere in their cycle.
    pub fn has_effects(&self) -> bool {
        !self.clocks.is_empty()
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// Go on with another patch. Values that it has no place for are gone. Call
    /// [`Playback::refresh`] with cues that fit it.
    pub fn set_renderer(&mut self, renderer: Renderer) {
        self.renderer = renderer;
        self.fit();
        self.clear_programmer(None, None);
    }

    /// Drop what the patch has no place for.
    fn fit(&mut self) {
        let mut tracks = Arc::unwrap_or_clone(std::mem::take(&mut self.tracks));
        tracks.retain(|k, pile| {
            let Ok((default, snap)) = self.settable(&k.0, &k.1) else {
                return false;
            };
            pile.retain_mut(|Layer { track: t, .. }| {
                // One on its way to the default of another type never gets there.
                if t.released && default != t.default {
                    return false;
                }
                if t.base == t.default {
                    t.base = default;
                }
                (t.default, t.snap) = (default, snap);
                true
            });
            !pile.is_empty()
        });
        self.tracks = Arc::new(tracks);
    }

    /// Default value, and whether the attribute snaps. Fails if it cannot be set.
    fn settable(&self, fixture: &str, attribute: &str) -> Result<(u16, bool), Error> {
        // An attribute of the profile goes before an effect value.
        if self.renderer.default_of(fixture, attribute).is_none() {
            if let Some((attribute, param)) = effects::split(attribute) {
                let (_, snap) = self.settable(fixture, attribute)?;
                return if snap {
                    Err(Error::NoEffect)
                } else {
                    Ok((0, !param.fades()))
                };
            }
        }
        let default = self
            .renderer
            .default_of(fixture, attribute)
            .and_then(|d| u16::try_from(d).ok())
            .ok_or(Error::UnknownAttribute)?;
        match self.renderer.transition_of(fixture, attribute) {
            Some(Transition::Locked) => Err(Error::LockedAttribute),
            t => Ok((default, t == Some(Transition::Snap))),
        }
    }

    /// Whether [`Playback::set_programmer`] takes it.
    pub fn can_set(&self, fixture: &str, attribute: &str) -> Result<(), Error> {
        self.settable(fixture, attribute).map(|_| ())
    }

    /// Programmer values override playback until cleared.
    pub fn set_programmer(
        &mut self,
        fixture: &str,
        attribute: &str,
        value: i64,
    ) -> Result<(), Error> {
        self.settable(fixture, attribute)?;
        let value = u16::try_from(value).map_err(|_| merge::Error::InvalidValue)?;
        let key = (fixture.to_string(), attribute.to_string());
        self.programmer.insert(key, value);
        Ok(())
    }

    /// Clear matching programmer values. `None` matches everything.
    pub fn clear_programmer(&mut self, fixture: Option<&str>, attribute: Option<&str>) {
        self.programmer.retain(|(f, a), _| {
            fixture.is_some_and(|x| x != f) || attribute.is_some_and(|x| x != a)
        });
    }

    fn check_time(&self, now_us: i64) -> Result<(), Error> {
        match self.last_us {
            Some(last) if now_us < last => Err(Error::TimeWentBackwards),
            _ => Ok(()),
        }
    }

    /// Virtual time at `now_us` without changing state.
    fn virtual_time(&self, now_us: i64) -> Result<i64, Error> {
        self.check_time(now_us)?;
        let real = self.paused_at.unwrap_or(now_us);
        real.checked_sub(self.offset_us).ok_or(Error::TimeOverflow)
    }

    /// Offset after resuming at `now_us` (unchanged when running).
    fn resumed_offset(&self, now_us: i64) -> Result<i64, Error> {
        self.check_time(now_us)?;
        match self.paused_at {
            None => Ok(self.offset_us),
            Some(p) => now_us
                .checked_sub(p)
                .and_then(|d| self.offset_us.checked_add(d))
                .ok_or(Error::TimeOverflow),
        }
    }

    /// The cue that a list started last.
    pub fn current_cue(&self, list: u64) -> Option<&str> {
        self.lists.get(&list)?.current.as_deref()
    }

    pub fn level(&self, list: u64) -> u16 {
        self.lists.get(&list).map_or(FULL, |l| l.level)
    }

    pub fn set_level(&mut self, list: u64, level: u16) {
        self.lists.entry(list).or_default().level = level;
    }

    pub fn priority(&self, list: u64) -> u8 {
        self.lists.get(&list).map_or(NORMAL, |l| l.priority)
    }

    /// Change which lists go before others. What that changes on stage fades.
    pub fn set_priority(
        &mut self,
        list: u64,
        priority: u8,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let old = self.priority(list);
        if old == priority {
            return Ok(());
        }
        let vt = self.virtual_time(now_us)?;
        let mut tracks = Tracks::clone(&self.tracks);
        for (k, layers) in &mut tracks {
            let mine = |l: &Layer| l.list == list && !l.track.released;
            // The attribute that an effect moves, and whether it is this one.
            let moves = effects::split(&k.1).filter(|(_, p)| *p == Param::Amount);
            let near = |name: String| self.tracks.get(&(k.0.clone(), name));
            let Some(i) = layers.iter().position(mine) else {
                // Between an effect and the attribute that it moves, one hides the
                // other.
                let other = match (moves, effects::split(&k.1)) {
                    (Some((attribute, _)), _) => near(attribute.to_string()),
                    (None, Some(_)) => None,
                    (None, None) => near(Param::Amount.of(&k.1)),
                };
                let over = other.and_then(|p| p.iter().find(|l| mine(l)));
                if let Some((_, at)) = over.map(|l| l.rank) {
                    let shown = |l: &Layer| l.rank < (old, at) && l.rank > (priority, at);
                    for i in 0..layers.len() {
                        if shown(&layers[i]) && !layers[i].track.released {
                            let its = layers[i].rank;
                            self.lift(k, layers, (i, i), its, vt, s)?;
                        }
                    }
                }
                continue;
            };
            let rank = (priority, layers[i].rank.1);
            if priority > old {
                let above = &layers[i + 1..];
                let to = i + above.iter().take_while(|l| l.rank < rank).count();
                let hides = || near(Param::Amount.of(&k.1)).is_some();
                if to > i || moves.is_some() || hides() {
                    self.lift(k, layers, (i, to), rank, vt, s)?;
                } else {
                    layers[i].rank = rank;
                }
                continue;
            }
            layers[i].rank = rank;
            self.sink(k, layers, i, vt, s)?;
        }
        self.lists.entry(list).or_default().priority = priority;
        self.tracks = Arc::new(tracks);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// Let the layers under number `i` that rank higher go up past it, the lowest
    /// first.
    fn sink(
        &self,
        k: &Key,
        layers: &mut Vec<Layer>,
        i: usize,
        vt: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let rank = layers[i].rank;
        let low = layers[..i].iter().take_while(|l| l.rank < rank).count();
        let mut next = low;
        for _ in low..i {
            if layers[next].track.released {
                // This one goes on fading out under it.
                layers[next].rank = (rank.0, 0);
                next += 1;
            } else {
                let its = layers[next].rank;
                self.lift(k, layers, (next, i), its, vt, s)?;
            }
        }
        Ok(())
    }

    /// Put a layer over those up to `to`. It fades from what is there now to
    /// its target.
    fn lift(
        &self,
        k: &Key,
        layers: &mut Vec<Layer>,
        (from, to): (usize, usize),
        rank: (u8, u64),
        vt: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let target = layers[from].track.target;
        self.lift_to(target, k, layers, (from, to), rank, vt, s)
    }

    /// [`Playback::lift`] with a new target.
    #[allow(clippy::too_many_arguments)]
    fn lift_to(
        &self,
        target: u16,
        k: &Key,
        layers: &mut Vec<Layer>,
        (from, to): (usize, usize),
        rank: (u8, u64),
        vt: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let old = self.pile(k, &layers[..=to], vt).value;
        let Layer { list, track: t, .. } = layers.remove(from);
        let base = match to {
            0 => t.default,
            _ => self.pile(k, &layers[..to], vt).value,
        };
        let begin = Begin {
            from: old,
            cover: 0,
            base,
            shared: !layers.is_empty(),
        };
        let track = Track::start(begin, target, vt, s, false, (t.default, t.snap))?;
        layers.insert(to, Layer { list, rank, track });
        Ok(())
    }

    /// The result of these layers of `key`, of which there is at least one.
    fn pile(&self, key: &Key, layers: &[Layer], vt: i64) -> Pile {
        self.pile_in(&key.1, layers, vt, |attribute| {
            let pile = self.tracks.get(&(key.0.clone(), attribute.to_string()));
            pile.map(Vec::as_slice)
        })
    }

    /// `near` gives the layers of another attribute of the same unit. This is
    /// for every frame, so it should be quick.
    fn pile_in<'a>(
        &self,
        name: &str,
        layers: &[Layer],
        vt: i64,
        near: impl Fn(&str) -> Option<&'a [Layer]>,
    ) -> Pile {
        let default = layers.first().map_or(0, |l| l.track.default);
        let mut out = Pile {
            under: default,
            own: default,
            value: default,
            held: false,
        };
        for layer in layers {
            let t = &layer.track;
            let (under, v) = (out.value, t.value(vt));
            out.under = under;
            let moved = i64::from(under) - i64::from(t.base);
            let arrived = v == t.target && moved == 0;
            if t.released && (arrived || i128::from(vt) >= t.end_us) {
                out.own = under;
                continue;
            }
            let cover = t.covers(vt);
            let open = moved * i64::from(FULL - cover) / i64::from(FULL);
            let own = (i64::from(v) + open).clamp(0, i64::from(FULL)) as u16;
            let mut value = own;
            let level = self.level(layer.list);
            if level < FULL && dims(name, layer.list, &near) {
                value = between(value, between(0, value, level), cover);
            }
            let shows = match self.lists.len() {
                0 | 1 => FULL,
                _ => shows(name, layer, vt, &near),
            };
            if shows < FULL {
                value = between(under, value, shows);
            }
            out = Pile {
                under,
                own,
                value,
                held: true,
            };
        }
        out
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn status(&self, now_us: i64) -> Result<Status, Error> {
        let vt = self.virtual_time(now_us)?;
        let mut layers = self.tracks.values().flatten();
        Ok(Status {
            fading: layers.any(|l| l.track.moving(vt)),
            paused: self.is_paused(),
        })
    }

    /// [`Playback::values_at`] without the values that describe effects, and with
    /// the programmer.
    pub fn plain_values_at(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        let plain = |k: &Key| effects::split(&k.1).is_none();
        let programmer = self.programmer.iter().filter(|(k, _)| plain(k));
        Ok(self
            .piles(vt)
            .filter(|(k, _)| plain(k))
            .chain(programmer.map(|(k, &v)| (k, v)))
            .map(|(k, v)| (k.clone(), v))
            .collect())
    }

    /// Playback values at `now_us` (programmer values excluded). Released
    /// attributes that reached their default are absent.
    pub fn values_at(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        Ok(self.piles(vt).map(|(k, v)| (k.clone(), v)).collect())
    }

    fn piles(&self, vt: i64) -> impl Iterator<Item = (&Key, u16)> + '_ {
        // A list by itself needs them for its level.
        let several = self.lists.len() > 1 || self.lists.values().any(|l| l.level < FULL);
        let mut before = Before::default();
        self.tracks.iter().filter_map(move |(k, layers)| {
            if several {
                before.push(k, layers);
            }
            let pile = self.pile_in(&k.1, layers, vt, |attribute| before.get(attribute));
            pile.held.then_some((k, pile.value))
        })
    }

    /// Where the effects of the cues are going: `amount`, `speed` and so on,
    /// without those that are on their way out.
    pub fn effect_targets<'a>(&'a self) -> BTreeMap<Key, u16> {
        fn top(pile: &[Layer]) -> Option<&Layer> {
            pile.iter().rev().find(|l| !l.track.released)
        }
        let mut before = Before::default();
        let target = |(k, pile): (_, &'a Vec<Layer>)| {
            before.push(k, pile);
            let (attribute, _) = effects::split(&k.1)?;
            let layer = top(pile)?;
            let plain = before.get(attribute);
            let hidden = plain
                .and_then(top)
                .is_some_and(|p| p.list != layer.list && p.rank > layer.rank);
            (!hidden).then(|| (k.clone(), layer.track.target))
        };
        self.tracks.iter().filter_map(target).collect()
    }

    /// Hundredths of a beat per minute.
    pub fn tempo(&self) -> u16 {
        self.beat.tempo()
    }

    /// Beats since the start. Pausing holds the beat with the effects.
    pub fn beat_at(&self, now_us: i64) -> Result<f64, Error> {
        Ok(self.beat.position_at(self.virtual_time(now_us)?))
    }

    /// Change the tempo without a jump in the effects that follow it.
    pub fn set_tempo(&mut self, tempo: u16, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        self.beat.set_tempo(tempo, vt);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// There is a beat now, in the music.
    pub fn align_beat(&mut self, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        self.beat.align(vt);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// This is the first beat of the bar, and of all effects that follow it.
    pub fn restart_beat(&mut self, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        self.beat.restart(vt);
        self.last_us = Some(now_us);
        Ok(())
    }

    pub fn master(&self) -> u16 {
        self.master
    }

    pub fn set_master(&mut self, level: u16) {
        self.master = level;
    }

    pub fn is_blackout(&self) -> bool {
        self.blackout
    }

    pub fn set_blackout(&mut self, on: bool) {
        self.blackout = on;
    }

    /// What `values` become at `now_us` with their effects, the master and
    /// blackout.
    pub fn output(
        &self,
        mut values: BTreeMap<Key, u16>,
        now_us: i64,
    ) -> Result<BTreeMap<Key, u16>, Error> {
        let mut running = Running::default();
        values.retain(|k, v| !running.take(k, *v));
        self.moved(values, &running, now_us)
    }

    fn moved(
        &self,
        values: BTreeMap<Key, u16>,
        running: &Running,
        now_us: i64,
    ) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        let default = |k: &Key| {
            let default = self.renderer.default_of(&k.0, &k.1);
            default.and_then(|d| u16::try_from(d).ok()).unwrap_or(0)
        };
        let mut out = self.clocks.apply(values, running, vt, &self.beat, default);
        let master = if self.blackout { 0 } else { self.master };
        if master < u16::MAX {
            for fixture in self.renderer.fixtures() {
                if self.renderer.default_of(fixture, DIMMER).is_some() {
                    let key = (fixture.clone(), DIMMER.to_string());
                    let full = out.get(&key).copied().unwrap_or_else(|| default(&key));
                    let level = u32::from(full) * u32::from(master) / u32::from(u16::MAX);
                    out.insert(key, level as u16);
                }
            }
        }
        Ok(out)
    }

    /// Merge playback values with programmer values and render one frame per
    /// universe into `frames` (in `renderer().universes()` order). On error
    /// the buffers are untouched.
    /// Returns what was rendered.
    pub fn render_into(&mut self, now_us: i64, frames: &mut [Frame]) -> Result<Values, Error> {
        let out = self.values_out(now_us)?;
        self.renderer.render_into(&out, frames)?;
        Ok(out)
    }

    /// What `render_into` renders, by fixture. Effects start and stop here.
    fn values_out(&mut self, now_us: i64) -> Result<Values, Error> {
        let vt = self.virtual_time(now_us)?;
        // Both are in order, and the programmer goes before the cues.
        let mut programmer = self.programmer.iter().peekable();
        let mut plain = Vec::new();
        let mut running = Running::default();
        let mut take = |k: &Key, v: u16| {
            if !running.take(k, v) {
                plain.push((k.clone(), v));
            }
        };
        for (k, v) in self.piles(vt) {
            while let Some((over, &v)) = programmer.next_if(|(over, _)| *over < k) {
                take(over, v);
            }
            match programmer.next_if(|(over, _)| *over == k) {
                Some((_, &v)) => take(k, v),
                None => take(k, v),
            }
        }
        programmer.for_each(|(k, &v)| take(k, v));
        self.clocks.update(&running, vt, &self.beat);
        let plain = plain.into_iter().collect();
        let mut out = Values::new();
        for ((fixture, attribute), v) in self.moved(plain, &running, now_us)? {
            out.entry(fixture)
                .or_default()
                .insert(attribute, u64::from(v));
        }
        Ok(out)
    }

    /// The cue that `go` would start (the first one when none is current).
    pub fn next_cue(&self, list: u64, cues: &CueList) -> Result<String, Error> {
        let order = cues.order();
        let i = match self.current_cue(list) {
            None if order.is_empty() => return Err(Error::EmptyList),
            None => 0,
            Some(c) => 1 + position(&order, c)?,
        };
        order.get(i).cloned().ok_or(Error::EndOfList)
    }

    /// The cue that `back` would start.
    pub fn previous_cue(&self, list: u64, cues: &CueList) -> Result<String, Error> {
        let order = cues.order();
        let i = position(&order, self.current_cue(list).ok_or(Error::NoCurrentCue)?)?;
        let i = i.checked_sub(1).ok_or(Error::StartOfList)?;
        order.get(i).cloned().ok_or(Error::StartOfList)
    }

    /// Time since the current cue was started, not counting pauses.
    pub fn cue_elapsed_us(&self, list: u64, now_us: i64) -> Result<Option<i64>, Error> {
        let vt = self.virtual_time(now_us)?;
        let playing = self.lists.get(&list);
        match playing.and_then(|l| l.current.as_ref().and(l.started_us)) {
            Some(t) => vt.checked_sub(t).map(Some).ok_or(Error::TimeOverflow),
            _ => Ok(None),
        }
    }

    /// Go to the next cue.
    pub fn go(
        &mut self,
        list: u64,
        cues: &CueList,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let next = self.next_cue(list, cues)?;
        self.start(list, cues, &next, now_us, s)
    }

    /// Go to the previous cue.
    pub fn back(
        &mut self,
        list: u64,
        cues: &CueList,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let previous = self.previous_cue(list, cues)?;
        self.start(list, cues, &previous, now_us, s)
    }

    /// Go to a cue by ID. The end state equals stepping there.
    pub fn goto(
        &mut self,
        list: u64,
        cues: &CueList,
        cue_id: &str,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        self.start(list, cues, cue_id, now_us, s)
    }

    /// Fade out what a list holds, to the other lists or to profile defaults. No
    /// cue of it is current afterwards.
    pub fn release(&mut self, list: u64, now_us: i64, s: FadeSettings) -> Result<(), Error> {
        let offset = self.resumed_offset(now_us)?;
        let vt = now_us.checked_sub(offset).ok_or(Error::TimeOverflow)?;
        let tracks = self.retarget(list, &cues::State::new(), |_, _| false, vt, |_| s)?;
        self.commit(list, now_us, offset, None, tracks);
        self.expect(list, Plan::new(), BTreeSet::new());
        Ok(())
    }

    /// Take edits of the cue list into the current cue at once, without a
    /// fade. Running fades with the same target, a pause and the cue's start
    /// time are kept. Does nothing when no cue is current; if the current cue
    /// is gone, it fails and all values stay.
    ///
    /// What was `stored` in the current cue wins as if the cue had set it now, so
    /// that the light stays when the programmer is cleared.
    pub fn refresh(
        &mut self,
        list: u64,
        cues: &CueList,
        stored: Option<&(String, BTreeSet<Key>)>,
        now_us: i64,
    ) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        let Some(id) = self.current_cue(list) else {
            return Ok(());
        };
        let at_once = FadeSettings {
            delay_us: 0,
            up_us: 0,
            down_us: 0,
            curve: fade::Curve::Linear,
        };
        let (target, plan, ready) = match self.ahead(list, cues, id) {
            Ok(found) => found,
            Err(e) => {
                self.plans.remove(&list);
                return Err(e);
            }
        };
        self.tracks = {
            let stored = stored.filter(|(cue, _)| cue == id);
            let set = |k: &Key, _| stored.is_some_and(|(_, keys)| keys.contains(k));
            Arc::new(self.retarget(list, &target, set, vt, |_| at_once)?)
        };
        self.expect(list, plan, ready);
        self.count += 1;
        self.last_us = Some(now_us);
        Ok(())
    }

    /// Hold all values exactly.
    pub fn pause(&mut self, now_us: i64) -> Result<(), Error> {
        self.check_time(now_us)?;
        let paused = self.paused_at.or(Some(now_us));
        self.last_us = Some(now_us);
        self.paused_at = paused;
        Ok(())
    }

    /// Continue fades with their remaining time.
    pub fn resume(&mut self, now_us: i64) -> Result<(), Error> {
        let offset = self.resumed_offset(now_us)?;
        self.last_us = Some(now_us);
        self.offset_us = offset;
        self.paused_at = None;
        Ok(())
    }

    fn start(
        &mut self,
        list: u64,
        cues: &CueList,
        cue_id: &str,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let offset = self.resumed_offset(now_us)?;
        let vt = now_us.checked_sub(offset).ok_or(Error::TimeOverflow)?;
        let (target, plan, ready) = self.ahead(list, cues, cue_id)?;
        let changes = cues.changes(cue_id)?;
        let set = |k: &Key, new| new || changes.contains_key(k);
        let times = cues.own_times(cue_id)?;
        let delays = Delays::new(cues.shifts(cue_id)?);
        let time = |k: &Key| {
            if ready.contains(&k.0) && !is_light(&k.1) {
                return PREPARE;
            }
            let s = cues::time_of(times, &k.1, s);
            let delay_us = s.delay_us.saturating_add(delays.of(&k.0, &k.1));
            FadeSettings { delay_us, ..s }
        };
        let tracks = self.retarget(list, &target, set, vt, time)?;
        self.commit(list, now_us, offset, Some(cue_id.to_string()), tracks);
        self.expect(list, plan, ready);
        Ok(())
    }

    /// What the list goes to in this cue, what dark units can get ready for then,
    /// and those that already are.
    fn ahead(
        &self,
        list: u64,
        cues: &CueList,
        cue_id: &str,
    ) -> Result<(cues::State, Plan, BTreeSet<String>), Error> {
        let target = cues.state_at(cue_id)?;
        let plan = self.plan(cues, cue_id, &target)?;
        let ready = self.lists.get(&list).map(|l| &l.ready);
        let ready = ready.into_iter().flatten();
        let ready = ready.filter(|unit| plan.contains_key(*unit)).cloned();
        let ready: BTreeSet<String> = ready.collect();
        Ok((ahead(target, &plan, &ready), plan, ready))
    }

    fn expect(&mut self, list: u64, plan: Plan, ready: BTreeSet<String>) {
        self.lists.entry(list).or_default().ready = ready;
        match plan.is_empty() {
            true => self.plans.remove(&list),
            false => self.plans.insert(list, plan),
        };
    }

    /// The units that are dark in this cue, where `state` is what it holds, and
    /// that the next cue to light them wants to get ready.
    fn plan(&self, cues: &CueList, cue_id: &str, state: &cues::State) -> Result<Plan, Error> {
        let mut plan = Plan::new();
        let order = cues.order();
        let mut later = &order[position(&order, cue_id)? + 1..];
        while let [rest @ .., last] = later {
            if cues.mib(last)? {
                break;
            }
            later = rest;
        }
        if later.is_empty() {
            return Ok(plan);
        }
        let value = |state: &cues::State, k: &Key| match state.get(k) {
            Some(&(v, _)) => u64::from(v),
            None => self.renderer.default_of(&k.0, &k.1).unwrap_or(0),
        };
        let mut dark: BTreeMap<&String, Vec<Key>> = BTreeMap::new();
        for unit in self.renderer.fixtures() {
            let names = self.renderer.names(unit).filter(|a| is_light(a));
            let lights = names.flat_map(|a| {
                let key = |a: String| (unit.clone(), a);
                [key(a.to_string()), key(Param::Amount.of(a))]
            });
            let lights: Vec<Key> = lights.collect();
            if !lights.is_empty() && lights.iter().all(|k| value(state, k) == 0) {
                dark.insert(unit, lights);
            }
        }
        let mut state = state.clone();
        for id in later {
            cues.step_in(&mut state, id)?;
            // Only these can have become lit, or all of them.
            let changes = cues.changes(id)?;
            let lit: Vec<String> = match cues.is_block(id)? {
                true => dark.keys().map(|u| (*u).clone()).collect(),
                false => {
                    let lights = changes.keys().filter(|(_, a)| is_light(a));
                    let units: BTreeSet<&String> = lights.map(|(u, _)| u).collect();
                    units.into_iter().cloned().collect()
                }
            };
            for unit in lit {
                let is_lit = |l: &Vec<Key>| l.iter().any(|k| value(&state, k) > 0);
                if !dark.get(&unit).is_some_and(is_lit) {
                    continue;
                }
                let lights = dark.remove(&unit).unwrap_or_default();
                if cues.mib(id)? {
                    let from = (unit.clone(), String::new());
                    let values = state.range(from..).take_while(|(k, _)| k.0 == unit);
                    // One that cannot be set is for that cue to complain about.
                    let values = values
                        .filter(|(k, _)| !is_light(&k.1) && self.settable(&k.0, &k.1).is_ok())
                        .map(|(k, v)| (k.clone(), v.clone()));
                    let values = values.collect();
                    plan.insert(unit, Next { lights, values });
                }
            }
            if dark.is_empty() {
                break;
            }
        }
        Ok(plan)
    }

    /// Find out again what can get ready, after [`Playback::restore`].
    pub fn replan(&mut self, list: u64, cues: &CueList) -> Result<(), Error> {
        let Some(id) = self.current_cue(list) else {
            return Ok(());
        };
        let (_, plan, ready) = self.ahead(list, cues, id)?;
        self.expect(list, plan, ready);
        Ok(())
    }

    /// Let units that have become dark get ready for a later cue. Returns whether
    /// any did. Call this for every frame.
    pub fn prepare(&mut self, list: u64, cues: &CueList, now_us: i64) -> Result<bool, Error> {
        let (Some(plan), false) = (self.plans.get(&list), self.is_paused()) else {
            return Ok(false);
        };
        let vt = self.virtual_time(now_us)?;
        let Some(playing) = self.lists.get(&list) else {
            return Ok(false);
        };
        let waiting = plan.iter().filter(|(u, _)| !playing.ready.contains(*u));
        let now = waiting.filter(|(unit, next)| self.is_free(list, unit, next, vt));
        let now: Vec<String> = now.map(|(unit, _)| unit.clone()).collect();
        let (false, Some(id)) = (now.is_empty(), &playing.current) else {
            return Ok(false);
        };
        let mut ready = playing.ready.clone();
        ready.extend(now);
        let target = ahead(cues.state_at(id)?, plan, &ready);
        let tracks = self.retarget(list, &target, |_, _| false, vt, |_| PREPARE)?;
        self.tracks = Arc::new(tracks);
        self.lists.entry(list).or_default().ready = ready;
        self.count += 1;
        self.last_us = Some(now_us);
        Ok(true)
    }

    /// Whether the unit is dark on stage, and no other list holds it.
    fn is_free(&self, list: u64, unit: &String, next: &Next, vt: i64) -> bool {
        let dark = |k: &Key| {
            let on_stage = || match self.tracks.get(k) {
                Some(layers) => self.pile(k, layers, vt).value,
                None => 0,
            };
            self.programmer.get(k).copied().unwrap_or_else(on_stage) == 0
        };
        let from = (unit.clone(), String::new());
        let mut held = self.tracks.range(from..).take_while(|(k, _)| k.0 == *unit);
        next.lights.iter().all(dark)
            && held.all(|(_, layers)| layers.iter().all(|l| l.list == list || l.track.released))
    }

    /// New tracks where `list` goes to `target` at virtual time `vt`. Does not
    /// change `self`. What it `sets`, given an attribute and whether it gets
    /// another value, and what the list did not hold, goes over the other lists
    /// with the same priority.
    fn retarget(
        &self,
        list: u64,
        target: &cues::State,
        sets: impl Fn(&Key, bool) -> bool,
        vt: i64,
        time: impl Fn(&Key) -> FadeSettings,
    ) -> Result<Tracks, Error> {
        let rank = (self.priority(list), self.count + 1);
        // Over all those that have a lower one.
        let place = |layers: &[Layer]| layers.iter().take_while(|l| l.rank < rank).count();
        let mut out = Tracks::new();
        for (k, pile) in self.tracks.iter() {
            let s = time(k);
            let mut layers = pile.clone();
            let fits = |i: usize| self.pile(k, &pile[..=i], vt).held;
            // Those at the bottom that are done. One in between may still let
            // something through.
            while !layers.is_empty() && !fits(pile.len() - layers.len()) {
                layers.remove(0);
            }
            let Some(i) = layers.iter().position(|l| l.list == list) else {
                if !layers.is_empty() {
                    out.insert(k.clone(), layers);
                }
                continue;
            };
            let t = layers[i].track.clone();
            let here = self.pile(k, &layers[..=i], vt);
            let form = (t.default, t.snap);
            let shared = layers.len() > 1;
            let to = place(&layers).max(i + 1) - 1;
            // From where it is, and as far as it covers now.
            let begin = Begin {
                from: here.own,
                cover: t.covers(vt),
                base: here.under,
                shared,
            };
            let track = match target.get(k) {
                Some(&(v, _)) => {
                    let same = t.target == v && !(t.released && shared);
                    // The rank of one that was let go may be an old one.
                    let set = sets(k, t.target != v) || t.released;
                    if set && to > i {
                        self.lift_to(v, k, &mut layers, (i, to), rank, vt, s)?;
                        out.insert(k.clone(), layers);
                        continue;
                    }
                    if set {
                        layers[i].rank = rank;
                    }
                    match (same, t.released) {
                        (true, false) => t,
                        (true, true) => {
                            let new = Track::start(begin, v, vt, s, false, form)?;
                            Track {
                                released: false,
                                settled_us: t.settled_us.max(new.settled_us),
                                fades: Box::new((t.fades.0, new.fades.1)),
                                ..t
                            }
                        }
                        _ => Track::start(begin, v, vt, s, false, form)?,
                    }
                }
                None if t.released => t,
                None if t.target == here.under && t.base == here.under => t.released(vt, s)?,
                None if effects::split(&k.1).is_some_and(|(_, p)| p != Param::Amount) => {
                    // Hold it until the amount has faded out.
                    let s = FadeSettings {
                        delay_us: s.delay_us.saturating_add(s.down_us),
                        up_us: 0,
                        down_us: 0,
                        ..s
                    };
                    Track::start(begin, here.under, vt, s, true, form)?
                }
                None => Track::start(begin, here.under, vt, s, true, form)?,
            };
            layers[i].track = track;
            self.sink(k, &mut layers, i, vt, s)?;
            out.insert(k.clone(), layers);
        }
        for (k, &(v, _)) in target {
            let pile = out.get(k).map_or(&[][..], Vec::as_slice);
            if pile.iter().any(|l| l.list == list) {
                continue;
            }
            let (default, snap) = self.settable(&k.0, &k.1)?;
            let shared = !pile.is_empty();
            let to = place(pile);
            let old = match to {
                0 => default,
                _ => self.pile(k, &pile[..to], vt).value,
            };
            // A new effect has its form and speed from the start of its fade.
            let from = match effects::split(&k.1) {
                Some((_, p)) if p != Param::Amount && !shared => v,
                _ => old,
            };
            let begin = Begin {
                from,
                cover: 0,
                base: old,
                shared,
            };
            let track = Track::start(begin, v, vt, time(k), false, (default, snap))?;
            let layer = Layer { list, rank, track };
            out.entry(k.clone()).or_default().insert(to, layer);
        }
        Ok(out)
    }

    fn commit(
        &mut self,
        list: u64,
        now_us: i64,
        offset: i64,
        current: Option<String>,
        tracks: Tracks,
    ) {
        self.last_us = Some(now_us);
        self.offset_us = offset;
        self.paused_at = None;
        let playing = self.lists.entry(list).or_default();
        playing.current = current;
        // The caller has already computed this difference without overflow.
        playing.started_us = now_us.checked_sub(offset);
        self.tracks = Arc::new(tracks);
        self.count += 1;
    }
}
