//! Cue playback with fades. Runs cue lists and produces DMX frames.
//!
//! Built from [`CueList`], [`Fade`] and [`Renderer`]; nothing is
//! reimplemented here. Time is always an argument in microseconds and no clock
//! is read. Reading values never changes what later commands or reads return.
//!
//! * Every command (`go`, `back`, `goto`, `pause`, `resume`, `release`) takes
//!   the current time and, where it starts a fade, [`FadeSettings`]. Own times in
//!   a cue go before those, and the time of a part ([`cues::Part`]) before them for
//!   the values in it. A command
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
//!   with a higher priority goes before that. A list can have other priorities for
//!   some attributes or groups of them.
//! * A list that wins an attribute also hides the effects that other lists had
//!   on it from before.
//! * A list can mix its dimmers with what is under it instead, see [`Mix`]. It lies
//!   over all lists with the same priority that do not, whatever is started last.
//! * The level of a list scales the dimmers that it holds.
//! * An offset, such as `pan.offset`, is added to what wins. Each list fades its own
//!   in and out, and all of them are added up, whatever their priority. The
//!   programmer goes before those of the lists.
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
//!   An attribute that snaps can only have steps: another form is refused when
//!   it is set, and never runs if a cue holds it. All its effect values change
//!   at once. A cue cannot start an effect on it without saying the form.
//!   `amount`, `to` and the steps after
//!   it (`to2` and so on) fade with the cue. The others change at once, or after
//!   `amount` has faded out when the effect is released, so an effect keeps its
//!   movement while it fades. A step that comes or goes while the effect stays
//!   on fades from or to what it is without one. Pausing holds effects too.
//! * The programmer goes together with the lists, as one with [`NORMAL`] priority that
//!   sets a value when it is set by hand: the last one wins. So a cue that sets an
//!   attribute takes it from the programmer, and what a cue only tracks does not. It
//!   stays lost to the programmer until it is set by hand again, also when the cue
//!   lets go. With
//!   [`Playback::set_freeze`] the programmer goes before all lists.
//! * Then come the masters, see [`crate::masters`].
//! * What [`Playback::set_over`] has laid over the output goes before all of
//!   these but the next, and is not saved.
//! * The grand master and blackout come last. They scale `dimmer` on every fixture
//!   that has one, whatever cues, effects and the programmer say, and they work
//!   while paused. No stored value changes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cells;
use crate::crew;
use crate::cues::{self, part_of, Aim, Changes, CueList, Delays};
use crate::effects::{
    self, is_offset, speed_master, Beat, Clocks, Form, Param, Params, Running, SpeedMasters,
    Variables, DEFAULT_TEMPO, NO_OFFSET, SPEED_MASTERS, VARIABLES,
};
pub use crate::fade::FadeSettings;
use crate::fade::{self, Fade};
use crate::formula::Formula;
use crate::library;
use crate::masters::{Does, Holding, Levels, Masters, AS_IT_IS};
use crate::merge;
use crate::profile::{self, Frame, Renderer, Transition, DIMMER};
use crate::shown::{Names, Shown};

pub type Key = (String, String);

const FULL: u16 = u16::MAX;
/// How long units take to get ready in the dark.
const PREPARE: FadeSettings = FadeSettings {
    delay_us: 0,
    up_us: 2_000_000,
    down_us: 2_000_000,
    curve: fade::Curve::EaseInOut,
};
const AT_ONCE: FadeSettings = FadeSettings {
    delay_us: 0,
    up_us: 0,
    down_us: 0,
    curve: fade::Curve::Linear,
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

    /// Move it to a clock that is `by` ahead of the one it was saved with, and
    /// reads `now_us`.
    ///
    /// Fades, effects, beats and the times of cues are all in virtual time,
    /// which is the clock less `offset_us`. So they move with the offset and
    /// stay as they are, and with them what effects work out from when they
    /// began. The other times are on the clock itself: `last_us`, `paused_at`
    /// and the programmer fades.
    pub(crate) fn move_clock(&mut self, by: i64, now_us: i64) -> Result<(), Error> {
        let moved = |t: i64| t.checked_add(by).ok_or(Error::TimeOverflow);
        self.offset_us = moved(self.offset_us)?;
        // The difference of two clocks is not exact, and a last command that
        // seems to be ahead would stop all that comes now.
        self.last_us = self.last_us.map(moved).transpose()?.map(|t| t.min(now_us));
        self.paused_at = self.paused_at.map(moved).transpose()?;
        for (_, glide) in &mut self.glides {
            glide.start_us = moved(glide.start_us)?;
        }
        Ok(())
    }

    /// The masters of the show before, for [`Playback::set_leaving`].
    pub(crate) fn take_leaving(&mut self) -> Option<Leaving> {
        self.leaving.take()
    }

    /// The programmer fades, for [`Playback::set_glides`].
    pub(crate) fn take_glides(&mut self) -> Glides {
        Glides(std::mem::take(&mut self.glides))
    }
}

/// The masters that the show before still has, and their levels, until a
/// virtual time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Leaving {
    masters: Masters,
    levels: Levels,
    until: i128,
}

/// Programmer values that are on their way.
pub(crate) struct Glides(Vec<(Key, Glide)>);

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
    fades: Box<(Fade, Fade, Fade)>,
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
    /// Virtual time of the command that started it, before its delay.
    #[serde(default)]
    begun_us: i64,
}

/// Where a [`Track`] begins.
struct Begin {
    from: u16,
    cover: u16,
    /// How much of `from` is of the list itself, for its level.
    mine: u16,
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
        let mine = Fade::new(
            i64::from(begin.mine),
            if released { 0 } else { i64::from(to) },
            vt,
            s.delay_us,
            time,
            time,
            s.curve,
        )?;
        Ok(Track {
            fades: Box::new((fade, cover, mine)),
            base: begin.base,
            target: to,
            end_us: i128::from(vt) + span,
            settled_us: i128::from(vt) + i128::from(s.delay_us) + i128::from(time),
            released,
            default,
            snap,
            begun_us: vt,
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

    /// How much of the value is of the list, and not of what was there before.
    fn mine(&self, vt: i64) -> u16 {
        match i128::from(vt) < self.settled_us {
            true => self.fades.2.value_at(vt),
            false if self.released => 0,
            false => self.target,
        }
    }

    /// It has not reached its target.
    fn moving(&self, vt: i64) -> bool {
        i128::from(vt) < self.end_us && !(self.released && self.value(vt) == self.target)
    }

    /// It has let go, and nothing is left of it.
    fn gone(&self, vt: i64) -> bool {
        self.released && (i128::from(vt) >= self.end_us || self.value(vt) == self.target)
    }

    /// Turn a fade that goes the right way into a release.
    fn released(&self, vt: i64, s: FadeSettings) -> Result<Track, Error> {
        let cover = self
            .fades
            .1
            .retarget(vt, 0, s.delay_us, s.up_us, s.down_us, s.curve)?;
        let mine = self
            .fades
            .2
            .retarget(vt, 0, s.delay_us, s.up_us, s.down_us, s.curve)?;
        let end = i128::from(vt) + i128::from(s.delay_us) + i128::from(s.down_us);
        Ok(Track {
            released: true,
            settled_us: self.settled_us.max(end),
            fades: Box::new((self.fades.0.clone(), cover, mine)),
            ..self.clone()
        })
    }
}

/// A curve for a fader: where it is, and what that gives. In between it goes
/// straight. The first are in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shape(pub Vec<(u16, u16)>);

impl Shape {
    pub fn of(&self, at: u16) -> u16 {
        let next = self.0.partition_point(|(x, _)| *x < at);
        match (next.checked_sub(1).map(|i| self.0[i]), self.0.get(next)) {
            (Some((x0, y0)), Some(&(x1, y1))) => {
                let part = u32::from(at - x0) * u32::from(FULL) / u32::from(x1 - x0).max(1);
                between(y0, y1, part.min(u32::from(FULL)) as u16)
            }
            (None, Some(&(_, y))) | (Some((_, y)), None) => y,
            (None, None) => at,
        }
    }
}

/// How the dimmers of a list go together with what is under it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mix {
    /// The one that was started last wins (LTP).
    #[default]
    Latest,
    /// HTP
    Highest,
    /// LoTP. Alone it is as it is.
    Lowest,
    Add,
    Subtract,
    Multiply,
    /// As a plugin says.
    Own(Arc<Formula>),
}

impl Mix {
    /// Those that are always there.
    pub const ALL: [Mix; 6] = [
        Mix::Latest,
        Mix::Highest,
        Mix::Lowest,
        Mix::Add,
        Mix::Subtract,
        Mix::Multiply,
    ];

    pub fn word(&self) -> &str {
        match self {
            Mix::Latest => "latest",
            Mix::Highest => "highest",
            Mix::Lowest => "lowest",
            Mix::Add => "add",
            Mix::Subtract => "subtract",
            Mix::Multiply => "multiply",
            Mix::Own(formula) => formula.id(),
        }
    }

    /// Whether lists do this with such an attribute.
    pub fn is_for(attribute: &str) -> bool {
        attribute == DIMMER || matches!(cells::split(attribute), Some((DIMMER, _)))
    }

    /// `there` is how much there is under it at all, and `level` that of the list.
    /// 65535 is all.
    fn of(&self, under: u16, v: u16, there: u16, level: u16) -> u16 {
        let part = between(0, v, level);
        match self {
            Mix::Latest => part,
            Mix::Highest => under.max(part),
            Mix::Lowest => between(part, between(under, under.min(v), level), there),
            Mix::Add => under.saturating_add(part),
            Mix::Subtract => under.saturating_sub(part),
            Mix::Multiply => between(under, between(0, under, v), level),
            Mix::Own(formula) => between(under, formula.at(under, v, there), level),
        }
    }
}

/// In a rank, for lists that mix. The rest is the number of the list, so that they
/// stay in the same order.
const MIXES: u64 = 1 << 63;

/// What one list wants for an attribute.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Layer {
    list: u64,
    /// The higher one wins: the priority of its list, and then which command put
    /// it where it is.
    rank: (u8, u64),
    /// How it goes together with those under it, and which command set it then.
    #[serde(default)]
    mix: Option<(Mix, u64)>,
    track: Track,
}

impl Layer {
    /// Its priority, and which command set it.
    fn set_at(&self) -> (u8, u64) {
        (
            self.rank.0,
            self.mix.as_ref().map_or(self.rank.1, |(_, at)| *at),
        )
    }

    /// It mixes, and has let go.
    fn is_over(&self, vt: i64) -> bool {
        self.mix.is_some() && self.track.released && i128::from(vt) >= self.track.end_us
    }

    fn moving(&self, vt: i64) -> bool {
        match self.mix {
            Some(_) => i128::from(vt) < self.track.end_us,
            None => self.track.moving(vt),
        }
    }
}

/// Where an attribute or a value of an effect on it is among all of a rig, see
/// [`Names`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    /// Of the attribute.
    at: u32,
    param: Option<Param>,
}

impl Place {
    fn find(names: &Names, unit: &str, attribute: &str) -> Option<Place> {
        let find = |name| u32::try_from(names.find(unit, name)?).ok();
        if let Some(at) = find(attribute) {
            return Some(Place { at, param: None });
        }
        let (attribute, param) = effects::split(attribute)?;
        let (at, param) = (find(attribute)?, Some(param));
        Some(Place { at, param })
    }
}

/// Nowhere, until there is a rig to look it up in.
impl Default for Place {
    fn default() -> Place {
        Place {
            at: NONE,
            param: None,
        }
    }
}

/// An attribute that lists hold.
#[derive(Debug, Clone)]
struct Held {
    key: Arc<Key>,
    place: Place,
    /// The one that wins is last. Shared with earlier tracks if nothing changes.
    layers: Arc<Vec<Layer>>,
}

/// All that is held, in order.
#[derive(Debug, Clone, Default)]
struct Tracks(Vec<Held>);

impl Tracks {
    fn get(&self, unit: &str, attribute: &str) -> Option<&[Layer]> {
        find(self.unit(unit), attribute)
    }

    /// What is held of one unit.
    fn unit(&self, unit: &str) -> &[Held] {
        let from = self.0.partition_point(|h| h.key.0.as_str() < unit);
        let rest = &self.0[from..];
        &rest[..rest.partition_point(|h| h.key.0 == unit)]
    }

    /// One unit after another.
    fn units(&self) -> impl Iterator<Item = &[Held]> {
        self.0.chunk_by(|a, b| a.key.0 == b.key.0)
    }
}

/// An attribute of the unit that all of these are of.
fn find<'a>(unit: &'a [Held], attribute: &str) -> Option<&'a [Layer]> {
    let i = unit.binary_search_by(|h| h.key.1.as_str().cmp(attribute));
    Some(&unit[i.ok()?].layers)
}

/// What there is at a virtual time, by place. Only what still moves has to be
/// calculated again for the next frame.
struct Course {
    vt: i64,
    /// Without effects.
    values: Vec<Option<u16>>,
    /// Also those of the programmer, but with what the cues say.
    effects: Vec<(u32, Params)>,
    /// For each place its number in `effects`, if there are any.
    rows: Vec<u32>,
    /// Ranges in [`Tracks`], each for a unit where something moves.
    live: Vec<Range<usize>>,
}

const NONE: u32 = u32::MAX;

impl Course {
    fn row(&self, at: u32) -> Option<usize> {
        let row = self.rows.get(at as usize).copied();
        row.filter(|r| *r != NONE).map(|r| r as usize)
    }
}

/// What one list does to an attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub list: u64,
    /// Where it is going.
    pub target: u16,
    /// Its level, if that counts here. 65535 is full.
    pub level: u16,
    /// How much it covers what is under it. 65535 is all.
    pub cover: u16,
    /// It is not there yet.
    pub moving: bool,
    /// It lets go.
    pub released: bool,
}

/// What decides an attribute, or a value of an effect or offset on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub unit: String,
    pub attribute: String,
    /// The list whose cue changed it last. None is the programmer.
    pub list: Option<u64>,
    /// The list whose value is seen. With mixing it can be another one.
    pub shows: Option<u64>,
    /// What comes of it, without effects and masters.
    pub value: u16,
    /// When that list changed it, to compare with others.
    pub at: i64,
    /// Which way the last fade of that list took what is seen, -1 or 1, where
    /// it mixes or has let go and that fade says.
    pub went: Option<i8>,
}

/// The values of a frame.
#[derive(Debug, Clone)]
pub struct Drawn {
    /// Of cues and programmer.
    pub plain: Shown,
    /// With effects, master and blackout.
    pub output: Shown,
}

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
    clocks: effects::Kept,
    /// That of speed master 1.
    beat: Beat,
    /// Those of speed master 2 and on. A state from an engine with one beat has
    /// none.
    #[serde(default)]
    more_beats: Vec<Beat>,
    master: u16,
    blackout: bool,
    #[serde(default)]
    masters: Masters,
    #[serde(default)]
    levels: Levels,
    #[serde(default)]
    variables: Variables,
    freeze: bool,
    /// See [`Playback::pass`]. The rest of the programmer is not in here.
    pub passed: Vec<Key>,
    lost: BTreeSet<Key>,
    /// [`Playback::restore`] leaves these out, see [`Playback::set_glides`].
    #[serde(default)]
    glides: Vec<(Key, Glide)>,
    /// Left out too, see [`Playback::set_leaving`].
    #[serde(default)]
    leaving: Option<Leaving>,
}

fn write_tracks<S: Serializer>(tracks: &Arc<Tracks>, s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(tracks.0.iter().map(|h| (&*h.key, &*h.layers)))
}

fn read_tracks<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Tracks>, D::Error> {
    let all = Vec::<(Key, Vec<Layer>)>::deserialize(d)?;
    let held = |(key, layers): (Key, _)| Held {
        key: Arc::new(key),
        // Known once there is a rig, see [`Playback::fit`].
        place: Place::default(),
        layers: Arc::new(layers),
    };
    Ok(Arc::new(Tracks(all.into_iter().map(held).collect())))
}

/// A dark unit that a later cue lights.
struct Next {
    /// What lights it: its dimmers, and the effects on them.
    lights: Vec<Key>,
    /// What it will have in that cue, without `lights`.
    values: Vec<(Key, u16)>,
}

/// By unit.
type Plan = BTreeMap<String, Next>;

/// Whether the attribute, or an effect on it, is about brightness.
fn is_light(attribute: &str) -> bool {
    let attribute = effects::split(attribute).map_or(attribute, |(a, _)| a);
    let attribute = cells::split(attribute).map_or(attribute, |(a, _)| a);
    cues::group_of(attribute) == DIMMER
}

/// Whether this value of something that [`is_light`] gives light.
fn glows(attribute: &str, value: u16) -> bool {
    value > if is_offset(attribute) { NO_OFFSET } else { 0 }
}

/// `target` where the units that are `ready` have what is planned for them.
fn ahead<'a>(
    mut target: Vec<Aim<'a>>,
    changes: &Changes,
    plan: &'a Plan,
    ready: &BTreeSet<String>,
) -> Vec<Aim<'a>> {
    if ready.is_empty() {
        return target;
    }
    target.retain(|aim| !ready.contains(&aim.key.0) || is_light(&aim.key.1));
    let next = ready.iter().filter_map(|unit| plan.get(unit));
    target.extend(next.flat_map(|n| &n.values).map(|(key, value)| Aim {
        key,
        value: *value,
        set: changes.contains_key(key),
    }));
    target.sort_by_key(|aim| aim.key);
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
    /// How long its light fades in when it starts, in place of the times of the cue.
    #[serde(default)]
    fade_us: Option<i64>,
    /// What its level does to attributes and groups of them.
    #[serde(default)]
    faders: BTreeMap<String, Shape>,
    priority: u8,
    /// For attributes and groups of them that have another one.
    #[serde(default)]
    priorities: BTreeMap<String, u8>,
    #[serde(default)]
    mix: Mix,
    /// How fast its cue goes, see [`Does::Rate`]. `None` is as it says.
    #[serde(default)]
    rate: Option<u16>,
    /// Units that are dark and have gone ahead to a later cue.
    #[serde(default)]
    ready: BTreeSet<String>,
    /// How long after `started_us` the last fade that the start of the current
    /// cue began arrives. `None` if that is not known, as in a state kept by an
    /// engine from before.
    #[serde(default)]
    complete_us: Option<i64>,
}

impl Default for Playing {
    fn default() -> Playing {
        Playing {
            current: None,
            started_us: None,
            level: FULL,
            fade_us: None,
            faders: BTreeMap::new(),
            priority: NORMAL,
            priorities: BTreeMap::new(),
            mix: Mix::Latest,
            rate: None,
            ready: BTreeSet::new(),
            complete_us: None,
        }
    }
}

/// The rank of a layer, and what it keeps if it mixes, from its priority and the
/// command that set it.
fn rank_of(list: u64, mix: Mix, (priority, at): (u8, u64)) -> ((u8, u64), Option<(Mix, u64)>) {
    match mix {
        Mix::Latest => ((priority, at), None),
        _ => ((priority, MIXES | list), Some((mix, at))),
    }
}

/// `a` with `part` of 65535 of the way to `b`.
fn between(a: u16, b: u16, part: u16) -> u16 {
    let step = (i64::from(b) - i64::from(a)) * i64::from(part);
    let full = i64::from(FULL);
    (i64::from(a) + (step + full / 2).div_euclid(full)) as u16
}

/// A time, for a cue that goes this fast.
fn pace(us: i64, rate: Option<u16>) -> i64 {
    let Some(rate) = rate else { return us };
    // Never so slow that it does not end.
    let rate = i128::from(rate.max(AS_IT_IS / 100));
    let us = i128::from(us) * i128::from(AS_IT_IS) / rate;
    i64::try_from(us).unwrap_or(i64::MAX)
}

fn paced(s: FadeSettings, rate: Option<u16>) -> FadeSettings {
    FadeSettings {
        delay_us: pace(s.delay_us, rate),
        up_us: pace(s.up_us, rate),
        down_us: pace(s.down_us, rate),
        ..s
    }
}

/// Whether the level of a list applies to its value. A cell without a dimmer
/// for the whole unit in the same list is scaled by itself.
fn dims<'a>(name: &str, list: u64, near: impl Fn(&str) -> Option<&'a [Layer]>) -> bool {
    let attribute = match effects::split(name) {
        Some((attribute, p)) if p.is_goal() || p == Param::Offset => attribute,
        Some(_) => return false,
        None => name,
    };
    match cells::split(attribute) {
        Some((DIMMER, _)) => !near(DIMMER).is_some_and(|p| p.iter().any(|l| l.list == list)),
        _ => attribute == DIMMER,
    }
}

/// How long after `vt` the last of the fades arrives that are in `new` and were
/// not in `old`, both in order. A fade that goes on is not new.
fn longest_fade(old: &Tracks, new: &Tracks, vt: i64) -> Option<i64> {
    let mut old = old.0.iter().peekable();
    let mut longest = 0;
    for held in &new.0 {
        while old.next_if(|o| o.key < held.key).is_some() {}
        let was = old.next_if(|o| o.key == held.key);
        if was.is_some_and(|w| Arc::ptr_eq(&w.layers, &held.layers)) {
            continue;
        }
        let was = was.map_or(&[][..], |w| &w.layers[..]);
        for layer in held.layers.iter() {
            let goes_on =
                |l: &Layer| l.list == layer.list && l.track.fades.0 == layer.track.fades.0;
            if !was.iter().any(goes_on) {
                longest = longest.max(layer.track.end_us - i128::from(vt));
            }
        }
    }
    i64::try_from(longest).ok()
}

fn position(order: &[String], cue_id: &str) -> Result<usize, Error> {
    let found = order.iter().position(|c| c == cue_id);
    found.ok_or(Error::CurrentCueMissing)
}

/// A programmer value that fades. It takes real time, so a pause of the cues does
/// not hold it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Glide {
    #[serde(skip)]
    place: Place,
    /// Whether it is of the programmer. If not, it only takes a jump away.
    own: bool,
    fades: bool,
    /// Nothing is what lies under the programmer, also while that changes.
    from: Option<u16>,
    to: Option<u16>,
    start_us: i64,
    us: i64,
}

impl Glide {
    fn is_over(&self, now_us: i64) -> bool {
        now_us.saturating_sub(self.start_us) >= self.us
    }

    /// The value at a time before it is over.
    fn at(&self, under: u16, now_us: i64) -> u16 {
        if !self.fades {
            // What an effect is like stays until the effect is gone.
            let stays = self.place.param.and(self.from);
            return self.to.or(stays).unwrap_or(under);
        }
        let [from, to] = [self.from, self.to].map(|v| i128::from(v.unwrap_or(under)));
        let gone = i128::from(now_us.saturating_sub(self.start_us).max(0));
        (from + (to - from) * gone / i128::from(self.us.max(1))) as u16
    }
}

/// A value of the programmer.
#[derive(Debug, Clone, Copy)]
struct Own {
    place: Place,
    value: u16,
    /// The count of commands when it was set. Its rank among the layers.
    at: u64,
    /// A cue has taken the attribute since.
    passed: bool,
}

impl Own {
    /// What it does to the light.
    fn shown(&self) -> Option<u16> {
        (!self.passed).then_some(self.value)
    }
}

/// A value of the programmer before a command: whether a cue had it, and what was seen.
type Before = Vec<(Key, bool, u16)>;

pub struct Playback {
    renderer: Renderer,
    programmer: BTreeMap<Key, Own>,
    /// What cues have taken for good.
    lost: BTreeSet<Key>,
    /// What [`Playback::passed`] gives, until that changes. It is asked for in every frame.
    taken: OnceLock<Arc<Vec<Key>>>,
    /// No cue takes these from the programmer.
    pins: BTreeSet<Key>,
    /// No cue takes anything from the programmer.
    freeze: bool,
    /// Those of them that are on their way, and those that fade out.
    glides: BTreeMap<Key, Glide>,
    lists: BTreeMap<u64, Playing>,
    /// Of the lists with units that can get ready.
    plans: BTreeMap<u64, Plan>,
    tracks: Arc<Tracks>,
    /// Of the last frame, until `tracks` or `lists` change.
    course: Option<Course>,
    /// Counts the commands that start or release cues.
    count: u64,
    /// Time of the last command; nothing may be earlier.
    last_us: Option<i64>,
    /// Total time spent paused. Virtual time is real time minus this.
    offset_us: i64,
    paused_at: Option<i64>,
    clocks: Clocks,
    speed_masters: SpeedMasters,
    /// See [`Playback::set_variable`].
    variables: Variables,
    /// See [`Playback::set_library`].
    library: library::Held,
    /// 65535 is full.
    master: u16,
    blackout: bool,
    /// See [`Playback::set_over`].
    over: BTreeMap<Key, u16>,
    holding: Holding,
    /// That of the show before, until its light has faded out.
    leaving: Option<(Holding, i128)>,
}

impl Playback {
    pub fn new(renderer: Renderer) -> Self {
        Playback {
            renderer,
            programmer: BTreeMap::new(),
            lost: BTreeSet::new(),
            taken: OnceLock::new(),
            pins: BTreeSet::new(),
            freeze: false,
            glides: BTreeMap::new(),
            lists: BTreeMap::new(),
            plans: BTreeMap::new(),
            tracks: Arc::default(),
            course: None,
            count: 0,
            last_us: None,
            offset_us: 0,
            paused_at: None,
            clocks: Clocks::default(),
            speed_masters: [Beat::new(DEFAULT_TEMPO); SPEED_MASTERS],
            variables: Variables::new(),
            library: library::Held::default(),
            master: u16::MAX,
            blackout: false,
            over: BTreeMap::new(),
            holding: Holding::default(),
            leaving: None,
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
            clocks: self.clocks.keep(self.renderer.places()),
            beat: self.speed_masters[0],
            more_beats: self.speed_masters[1..].to_vec(),
            master: self.master,
            blackout: self.blackout,
            masters: self.holding.masters().clone(),
            levels: self.holding.levels().clone(),
            variables: self.variables.clone(),
            freeze: self.freeze,
            passed: self.passed_keys(),
            lost: self.lost.clone(),
            glides: self.glides.iter().map(|(k, g)| (k.clone(), *g)).collect(),
            leaving: self.leaving.as_ref().map(|(holding, until)| Leaving {
                masters: holding.masters().clone(),
                levels: holding.levels().clone(),
                until: *until,
            }),
        }
    }

    /// Hold the light that is fading out as the masters of the show before did.
    pub(crate) fn set_leaving(&mut self, leaving: Option<Leaving>) {
        self.leaving = leaving.map(|old| {
            let mut holding = Holding::default();
            holding.set(old.masters);
            for (id, level) in old.levels {
                holding.set_level(&id, level);
            }
            (holding, old.until)
        });
        self.reach();
    }

    /// Go on with these programmer fades, on a playback that has the programmer
    /// they belong to. What the patch has no place for is left out.
    pub(crate) fn set_glides(&mut self, glides: Glides) {
        for (key, mut glide) in glides.0 {
            if let Some(place) = Place::find(self.renderer.places(), &key.0, &key.1) {
                glide.place = place;
                self.glides.insert(key, glide);
            }
        }
        self.course = None;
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
        self.clocks = Clocks::take(saved.clocks, self.renderer.places());
        let mut more = saved.more_beats.into_iter();
        self.speed_masters = std::array::from_fn(|at| match at {
            0 => saved.beat,
            _ => more.next().unwrap_or_else(|| Beat::new(DEFAULT_TEMPO)),
        });
        self.variables = saved.variables;
        self.master = saved.master;
        self.blackout = saved.blackout;
        self.holding.set(saved.masters);
        for (id, level) in saved.levels {
            self.holding.set_level(&id, level);
        }
        self.leaving = None;
        self.freeze = saved.freeze;
        self.lost = saved.lost;
        self.taken = OnceLock::new();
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
        let clocks = self.clocks.keep(self.renderer.places());
        self.clocks = Clocks::take(clocks, renderer.places());
        self.renderer = renderer;
        self.fit();
        self.clear_programmer(None, None);
        self.glides.clear();
    }

    /// Drop what the patch has no place for.
    fn fit(&mut self) {
        self.reach();
        let mut tracks = Arc::unwrap_or_clone(std::mem::take(&mut self.tracks));
        tracks.0.retain_mut(|held| {
            let (k, pile) = (&held.key, Arc::make_mut(&mut held.layers));
            let Ok((default, snap)) = self.settable(&k.0, &k.1) else {
                return false;
            };
            let Some(place) = Place::find(self.renderer.places(), &k.0, &k.1) else {
                return false;
            };
            held.place = place;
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
        let default = self.renderer.default_of(fixture, attribute);
        if default.is_none() {
            if let Some((attribute, param)) = effects::split(attribute) {
                let (_, snap) = self.settable(fixture, attribute)?;
                return Ok(match param {
                    Param::Offset => (NO_OFFSET, snap),
                    _ => (param.unset(attribute), snap || !param.fades()),
                });
            }
        }
        let default = default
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

    /// Yet more than can_set: validate the actual value without modifying state.
    /// A large plugin Set must check every row before applying any of them.
    pub fn can_set_value(&self, fixture: &str, attribute: &str, value: u16) -> Result<(), Error> {
        self.checked_place(fixture, attribute, value).map(|_| ())
    }

    /// Resolve and validate once against the current renderer. A caller may
    /// reuse this place only within the same synchronous transaction.
    pub(crate) fn checked_place(
        &self,
        fixture: &str,
        attribute: &str,
        value: u16,
    ) -> Result<Place, Error> {
        let place = Place::find(self.renderer.places(), fixture, attribute);
        if let Some(place) = place.filter(|p| p.param.is_none()) {
            // Profile construction already validated the default's range;
            // transition metadata is indexed alongside the renderer's names.
            if self.renderer.locked(place.at as usize) {
                return Err(Error::LockedAttribute);
            }
        } else {
            // Keep the original validation for effect parameters and unknown
            // attributes, including the distinction between locked/unknown.
            self.settable(fixture, attribute)?;
        }
        if let Some((of, _)) = effects::split(attribute).filter(|(_, p)| *p == Param::Form) {
            if self.settable(fixture, of)?.1 && value != Form::Steps.code() {
                return Err(Error::NoEffect);
            }
        }
        place.ok_or(Error::UnknownAttribute)
    }

    /// Apply a row checked against this renderer earlier in the current Set.
    /// No fallible lookup or patch mutation may occur between check and apply.
    pub(crate) fn apply_checked_plugin_value(&mut self, key: &Key, value: u16, place: Place) {
        if self.glides.get(key).is_some_and(|g| g.to != Some(value)) {
            self.glides.remove(key);
        }
        // Streaming values normally already hold a pin. No cue can take a
        // pinned value: update its existing entry without reallocating its key.
        // Leave effect/course setup and unpinned values on the normal path.
        if place.param.is_none() && self.pins.contains(key) {
            if let Some(own) = self.programmer.get_mut(key) {
                if own.passed {
                    self.taken = OnceLock::new();
                }
                *own = Own {
                    place,
                    value,
                    at: self.count,
                    passed: false,
                };
                return;
            }
        }
        self.enter_at(key.clone(), value, self.count, place);
    }

    /// Programmer values override playback until a cue takes them or they are cleared.
    pub fn set_programmer(
        &mut self,
        fixture: &str,
        attribute: &str,
        value: i64,
    ) -> Result<(), Error> {
        let value = u16::try_from(value).map_err(|_| merge::Error::InvalidValue)?;
        let place = self.checked_place(fixture, attribute, value)?;
        let key = (fixture.to_string(), attribute.to_string());
        // Only this key can change; scanning every other glide per pixel
        // would make large updates quadratic in the count of active glides.
        if self.glides.get(&key).is_some_and(|g| g.to != Some(value)) {
            self.glides.remove(&key);
        }
        self.enter_at(key, value, self.count, place);
        Ok(())
    }

    fn enter(&mut self, key: Key, value: u16, at: u64) -> Result<(), Error> {
        let place = Place::find(self.renderer.places(), &key.0, &key.1);
        let place = place.ok_or(Error::UnknownAttribute)?;
        self.enter_at(key, value, at, place);
        Ok(())
    }

    fn enter_at(&mut self, key: Key, value: u16, at: u64, place: Place) {
        let mut own = Own {
            place,
            value,
            at,
            passed: false,
        };
        own.passed = self.takes(&key, &own);
        self.taken = OnceLock::new();
        self.programmer.insert(key, own);
        let course = self.course.as_ref();
        if place.param.is_some() && course.is_some_and(|c| c.row(place.at).is_none()) {
            // It needs a row for this effect.
            self.course = None;
        }
    }

    /// Whether a list has set the attribute since the programmer did, or has a
    /// higher priority. One that sets what an effect moves takes the effect too.
    fn outranks(&self, k: &Key, own: &Own) -> bool {
        self.over(k, own, |_| true)
    }

    /// The same, only for layers with such a rank.
    fn over(&self, k: &Key, own: &Own, is: impl Fn((u8, u64)) -> bool) -> bool {
        let over = |name: &str| {
            let layers = self.tracks.get(&k.0, name).into_iter().flatten();
            let on = layers.filter(|l| !l.track.released);
            let mut on = on.filter(|l| l.mix.is_none() || name == k.1);
            on.any(|l| l.set_at() > (NORMAL, own.at) && is(l.set_at()))
        };
        let moved = || match effects::split(&k.1) {
            Some((attribute, p)) if own.place.param.is_some() => {
                p != Param::Offset && over(attribute)
            }
            _ => false,
        };
        over(&k.1) || moved()
    }

    fn takes(&self, k: &Key, own: &Own) -> bool {
        !self.freeze && !self.pins.contains(k) && self.outranks(k, own)
    }

    /// Whether a cue has taken this for good. The programmer does not have it.
    pub fn is_lost(&self, key: &Key) -> bool {
        self.lost.contains(key)
    }

    /// Forget which of these are lost, as they are set by hand again or cleared.
    pub fn find_again(&mut self, is: impl Fn(&Key) -> bool) {
        self.taken = OnceLock::new();
        self.lost.retain(|k| !is(k));
    }

    /// The values of the programmer that do not show, as lists go before them or
    /// have taken them.
    pub fn passed(&self) -> Arc<Vec<Key>> {
        let find = || {
            let passed = self.programmer.iter().filter(|(_, own)| own.passed);
            let passed = passed.map(|(k, _)| k);
            Arc::new(passed.chain(&self.lost).cloned().collect())
        };
        self.taken.get_or_init(find).clone()
    }

    /// Whether this is one of them.
    pub fn is_passed(&self, key: &Key) -> bool {
        self.is_lost(key) || self.programmer.get(key).is_some_and(|own| own.passed)
    }

    /// Those that lists go before, or would without freeze.
    pub fn passed_keys(&self) -> Vec<Key> {
        let all = self.programmer.iter();
        let passed = all.filter(|(k, own)| self.outranks(k, own));
        passed.map(|(k, _)| k.clone()).collect()
    }

    /// Let cues have these again, after the programmer was given anew.
    pub fn pass(&mut self, keys: &[Key]) {
        for k in keys {
            if let Some(own) = self.programmer.get_mut(k) {
                own.at = 0;
            }
        }
        self.look_again();
    }

    /// The programmer takes this back, as if it was set now.
    pub fn touch(&mut self, key: &Key) {
        if let Some(own) = self.programmer.get_mut(key) {
            own.at = self.count;
            let mut own = *own;
            let was = own.passed;
            own.passed = self.takes(key, &own);
            if was != own.passed {
                self.glides.remove(key);
            }
            self.taken = OnceLock::new();
            self.programmer.insert(key.clone(), own);
        }
    }

    /// Let a cue have this again, after the programmer showed something else for
    /// a while: the value does not show, as if the cue had just taken it.
    pub fn give_back(&mut self, key: &Key) {
        if self.programmer.get(key).is_some_and(|own| !own.passed) {
            self.programmer.remove(key);
            self.glides.remove(key);
            self.lost.insert(key.clone());
            self.taken = OnceLock::new();
            self.course = None;
        }
    }

    /// Say which values of the programmer no cue takes.
    pub fn set_pins(&mut self, keys: BTreeSet<Key>) {
        if keys != self.pins {
            self.pins = keys;
            self.look_again();
        }
    }

    pub fn is_freeze(&self) -> bool {
        self.freeze
    }

    /// Put the programmer before all lists, or back to where it was.
    pub fn set_freeze(&mut self, on: bool) {
        self.freeze = on;
        self.look_again();
    }

    /// Find out again what cues have taken from the programmer. It is seen at once.
    fn look_again(&mut self) {
        self.taken = OnceLock::new();
        let mut all = std::mem::take(&mut self.programmer);
        for (k, own) in &mut all {
            let now = self.takes(k, own);
            if own.passed != now {
                own.passed = now;
                self.glides.remove(k);
            }
        }
        self.programmer = all;
    }

    /// After a command that is no reason to take anything from the programmer.
    fn keep_over(&mut self) {
        for own in self.programmer.values_mut().filter(|own| !own.passed) {
            own.at = self.count;
        }
        let all = self.programmer.iter();
        let gone = all.filter(|(k, own)| own.passed && !self.takes(k, own));
        let gone: Vec<Key> = gone.map(|(k, _)| k.clone()).collect();
        for k in gone {
            self.programmer.remove(&k);
            self.lost.insert(k);
        }
        self.look_again();
    }

    /// What is seen where the programmer has values.
    fn before(&self, now_us: i64) -> Result<Before, Error> {
        let vt = self.virtual_time(now_us)?;
        let each = self.programmer.iter().map(|(k, own)| {
            let glide = self.glides.get(k).filter(|g| !g.is_over(now_us));
            if let (None, Some(v)) = (glide, own.shown()) {
                return Ok((k.clone(), own.passed, v));
            }
            let (default, _) = self.settable(&k.0, &k.1)?;
            let layers = self.tracks.get(&k.0, &k.1);
            let under = layers.map_or(default, |l| self.pile(k, l, vt).value);
            let now = glide.map_or(under, |g| g.at(under, now_us));
            Ok((k.clone(), own.passed, now))
        });
        each.collect()
    }

    /// What a cue of this list would take from the programmer, with what is seen.
    fn takeable(&self, list: u64, before: &Before) -> BTreeMap<Key, u16> {
        if self.freeze {
            return BTreeMap::new();
        }
        let open = before
            .iter()
            .filter(|(k, passed, _)| !passed && !self.pins.contains(k))
            .filter(|(k, ..)| self.priority_for(list, &k.1) >= NORMAL);
        open.map(|(k, _, v)| (k.clone(), *v)).collect()
    }

    /// Where an effect goes to stays while the effect fades out, if no list has
    /// another place for it.
    fn lasts(&self, k: &Key, to: Option<u16>) -> bool {
        let goal = effects::split(&k.1).is_some_and(|(_, p)| p.is_goal());
        goal && to.is_none() && self.tracks.get(&k.0, &k.1).is_none()
    }

    /// Fade where the light goes over from the programmer to a list. What a command
    /// has set is lost to the programmer until it is set by hand again. The tracks of `begun` already start from what was seen.
    /// Returns how long the longest of these fades takes to arrive, if that can be
    /// worked out.
    fn hand_over(
        &mut self,
        before: Before,
        begun: &BTreeMap<Key, u16>,
        now_us: i64,
        time: impl Fn(&Key) -> FadeSettings,
    ) -> Result<Option<i64>, Error> {
        self.taken = OnceLock::new();
        let mut longest = Some(0);
        for (k, was, seen) in before {
            let Some(mut own) = self.programmer.get(&k).copied() else {
                continue;
            };
            let passed = self.takes(&k, &own);
            // A list that lets go does not give it back.
            let lost = match passed {
                true => self.over(&k, &own, |rank| rank.1 == self.count),
                false => was,
            };
            if lost {
                self.programmer.remove(&k);
                self.lost.insert(k.clone());
            } else {
                own.passed = passed;
                self.programmer.insert(k.clone(), own);
            }
            if was || !passed {
                continue;
            }
            self.glides.remove(&k);
            let layers = self.tracks.get(&k.0, &k.1).unwrap_or_default();
            let mut on = layers.iter().filter(|l| !l.track.released);
            let mixes = layers.iter().any(|l| l.mix.is_some());
            if begun.contains_key(&k) && !mixes && on.any(|l| l.rank > (NORMAL, own.at)) {
                continue;
            }
            let (_, snap) = self.settable(&k.0, &k.1)?;
            let s = time(&k);
            let us = s.down_us;
            if us > 0 {
                let glide = Glide {
                    place: own.place,
                    own: true,
                    fades: !snap && !self.lasts(&k, None),
                    from: Some(seen),
                    to: None,
                    start_us: now_us.saturating_add(s.delay_us),
                    us,
                };
                // One that does not fade is there when its delay is over.
                let arrives = s.delay_us.checked_add(if glide.fades { us } else { 0 });
                longest = longest.zip(arrives).map(|(a, b)| a.max(b));
                self.glides.insert(k, glide);
            }
        }
        // Its effects may have got or lost a row.
        self.course = None;
        Ok(longest)
    }

    /// Clear matching programmer values. `None` matches everything.
    pub fn clear_programmer(&mut self, fixture: Option<&str>, attribute: Option<&str>) {
        self.taken = OnceLock::new();
        self.programmer.retain(|(f, a), _| {
            fixture.is_some_and(|x| x != f) || attribute.is_some_and(|x| x != a)
        });
    }

    /// Put these in place of all programmer values. With `fade`, a time and what it
    /// is now, what changes fades: from and to what lies under the programmer
    /// where only one of both has a value. Fades to a value that stays go on.
    pub fn change_programmer(
        &mut self,
        values: &BTreeMap<Key, u16>,
        fade: Option<(i64, i64)>,
    ) -> Result<(), Error> {
        for (unit, attribute) in values.keys() {
            self.settable(unit, attribute)?;
        }
        self.taken = OnceLock::new();
        let old = std::mem::take(&mut self.programmer);
        let mut before = std::mem::take(&mut self.glides);
        for (k, &v) in values {
            // One that stays is not set anew.
            let same = old.get(k).filter(|own| own.value == v);
            self.enter(k.clone(), v, same.map_or(self.count, |own| own.at))?;
        }
        let new = self.programmer.clone();
        let goal = |k: &Key| new.get(k).and_then(Own::shown);
        let goes_on = |k: &Key, g: &Glide| g.to == goal(k);
        let Some((us, now_us)) = fade.filter(|(us, _)| *us > 0) else {
            before.retain(|k, g| goes_on(k, g));
            self.glides = before;
            return Ok(());
        };
        let vt = self.virtual_time(now_us)?;
        let keys: BTreeSet<&Key> = old
            .keys()
            .chain(values.keys())
            .chain(before.keys())
            .collect();
        for k in keys {
            let to = goal(k);
            let glide = before.get(k).filter(|g| !g.is_over(now_us));
            if let Some(g) = glide.filter(|g| goes_on(k, g)) {
                self.glides.insert(k.clone(), *g);
                continue;
            }
            let (default, snap) = self.settable(&k.0, &k.1)?;
            let from = match glide {
                Some(g) => {
                    let layers = self.tracks.get(&k.0, &k.1);
                    let under = layers.map_or(default, |l| self.pile(k, l, vt).value);
                    Some(g.at(under, now_us))
                }
                None => old.get(k).and_then(Own::shown),
            };
            if from == to {
                continue;
            }
            let place = Place::find(self.renderer.places(), &k.0, &k.1);
            let glide = Glide {
                place: place.ok_or(Error::UnknownAttribute)?,
                own: true,
                fades: !snap && !self.lasts(k, to),
                from,
                to,
                start_us: now_us,
                us,
            };
            self.glides.insert(k.clone(), glide);
        }
        self.course = None;
        Ok(())
    }

    /// The programmer value of this that is on its way: where it is now, and
    /// whether it fades out.
    pub fn glide(&self, key: &Key, now_us: i64) -> Option<(u16, bool)> {
        let glide = self
            .glides
            .get(key)
            .filter(|g| g.own && !g.is_over(now_us))?;
        let (default, _) = self.settable(&key.0, &key.1).ok()?;
        let vt = self.virtual_time(now_us).ok()?;
        let layers = self.tracks.get(&key.0, &key.1);
        let under = layers.map_or(default, |l| self.pile(key, l, vt).value);
        Some((glide.at(under, now_us), glide.to.is_none()))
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
        self.course = None;
    }

    pub fn fade_in(&self, list: u64) -> Option<i64> {
        self.lists.get(&list)?.fade_us
    }

    /// `None` is as the cues say.
    pub fn set_fade_in(&mut self, list: u64, us: Option<i64>) {
        self.lists.entry(list).or_default().fade_us = us;
    }

    pub fn faders(&self, list: u64) -> BTreeMap<String, Shape> {
        let list = self.lists.get(&list);
        list.map_or_else(BTreeMap::new, |l| l.faders.clone())
    }

    /// What the level of a list does to attributes and groups of them. Without any it
    /// scales the dimmers. What that changes on stage fades.
    pub fn set_faders(
        &mut self,
        list: u64,
        faders: BTreeMap<String, Shape>,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        if self.faders(list) == faders {
            return Ok(());
        }
        let vt = self.virtual_time(now_us)?;
        let held = self.tracks.0.iter().filter(|h| !is_offset(&h.key.1));
        let seen: Result<Vec<_>, Error> = held.map(|h| self.seen(&h.key, now_us, vt)).collect();
        let seen = seen?;
        self.lists.entry(list).or_default().faders = faders;
        self.course = None;
        self.last_us = Some(now_us);
        self.settle(seen, now_us, |_, _| (0, s.down_us))?;
        Ok(())
    }

    pub fn priority(&self, list: u64) -> u8 {
        self.lists.get(&list).map_or(NORMAL, |l| l.priority)
    }

    /// Those for attributes and groups of them that have another one.
    pub fn priorities(&self, list: u64) -> BTreeMap<String, u8> {
        let list = self.lists.get(&list);
        list.map_or_else(BTreeMap::new, |l| l.priorities.clone())
    }

    fn priority_for(&self, list: u64, attribute: &str) -> u8 {
        self.lists.get(&list).map_or(NORMAL, |l| {
            *part_of(&l.priorities, attribute).unwrap_or(&l.priority)
        })
    }

    /// Go on without lists and masters. What the ones so far hold stays as it is, with their
    /// levels, under numbers that no list has. Release them first.
    pub fn retire(&mut self) {
        const FAR: u64 = 1 << 32;
        let mut tracks = Tracks::clone(&self.tracks);
        let mut used = BTreeSet::new();
        for held in &mut tracks.0 {
            for layer in Arc::make_mut(&mut held.layers) {
                used.insert(layer.list);
                layer.list += FAR;
            }
        }
        let old = std::mem::take(&mut self.lists).into_iter();
        let old = old.filter(|(n, _)| used.contains(n));
        let old = old.map(|(n, mut playing)| {
            let held = self.holding.for_list(Does::Lists, n);
            playing.level = between(0, playing.level, held);
            (n + FAR, playing)
        });
        self.lists = old.collect();
        let layers = tracks.0.iter().flat_map(|held| held.layers.iter());
        let until = layers.map(|l| l.track.settled_us.max(l.track.end_us)).max();
        let holding = std::mem::take(&mut self.holding);
        self.leaving = until.map(|until| (holding, until));
        self.plans.clear();
        self.replace(tracks);
    }

    /// Change which lists go before others. What that changes on stage fades.
    pub fn set_priority(
        &mut self,
        list: u64,
        whole: u8,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        self.set_priorities(list, whole, self.priorities(list), now_us, s)
    }

    /// `parts` are for attributes and groups of them that do not have that of the
    /// `whole` list.
    pub fn set_priorities(
        &mut self,
        list: u64,
        whole: u8,
        parts: BTreeMap<String, u8>,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        if self.priority(list) == whole && self.priorities(list) == parts {
            return Ok(());
        }
        let vt = self.virtual_time(now_us)?;
        let before = self.before(now_us)?;
        let mut tracks = Tracks::clone(&self.tracks);
        let mut mixed = Vec::new();
        for Held { key: k, layers, .. } in &mut tracks.0 {
            if is_offset(&k.1) {
                continue; // They are added up, so none is over another.
            }
            // An effect has the same as the attribute that it moves.
            let old = self.priority_for(list, &k.1);
            let priority = *part_of(&parts, &k.1).unwrap_or(&whole);
            if old == priority {
                continue;
            }
            if layers.iter().any(|l| l.mix.is_some()) {
                if layers.iter().any(|l| l.list == list) {
                    let layers = Arc::make_mut(layers);
                    let mine = layers.iter_mut().filter(|l| l.list == list);
                    mine.for_each(|l| l.rank.0 = priority);
                    layers.sort_by_key(|l| l.rank);
                    mixed.push(self.seen(k, now_us, vt)?);
                }
                continue;
            }
            let layers = Arc::make_mut(layers);
            let mine = |l: &Layer| l.list == list && !l.track.released;
            // The attribute that an effect moves, and whether it is this one.
            let moves = effects::split(&k.1).filter(|(_, p)| *p == Param::Amount);
            let near = |name: &str| self.tracks.get(&k.0, name);
            let Some(i) = layers.iter().position(mine) else {
                // Between an effect and the attribute that it moves, one hides the
                // other.
                let other = match (moves, effects::split(&k.1)) {
                    (Some((attribute, _)), _) => near(attribute),
                    (None, Some(_)) => None,
                    (None, None) => near(&Param::Amount.of(&k.1)),
                };
                let over = other.and_then(|p| p.iter().find(|l| mine(l) && l.mix.is_none()));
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
                let hides = || near(&Param::Amount.of(&k.1)).is_some();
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
        let playing = self.lists.entry(list).or_default();
        (playing.priority, playing.priorities) = (whole, parts);
        self.replace(tracks);
        self.last_us = Some(now_us);
        let mixed = mixed.into_iter().map(|(k, was)| (k, was, (0, s.down_us)));
        self.smooth(mixed.collect(), now_us)?;
        self.hand_over(before, &BTreeMap::new(), now_us, |_| s)?;
        Ok(())
    }

    pub fn mix(&self, list: u64) -> Mix {
        self.lists.get(&list).map_or(Mix::Latest, |l| l.mix.clone())
    }

    /// Change how the dimmers of a list mix with others. What that changes on stage
    /// fades.
    pub fn set_mix(
        &mut self,
        list: u64,
        mix: Mix,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        if self.mix(list) == mix {
            return Ok(());
        }
        let vt = self.virtual_time(now_us)?;
        let mut tracks = Tracks::clone(&self.tracks);
        let mut mixed = Vec::new();
        for Held { key: k, layers, .. } in &mut tracks.0 {
            if !Mix::is_for(&k.1) || !layers.iter().any(|l| l.list == list) {
                continue;
            }
            mixed.push(self.seen(k, now_us, vt)?);
            let layers = Arc::make_mut(layers);
            layers.retain(|l| l.list != list || !l.track.released);
            for l in layers.iter_mut().filter(|l| l.list == list) {
                let (priority, at) = l.set_at();
                (l.rank, l.mix) = rank_of(list, mix.clone(), (priority, at));
                let there = Begin {
                    from: l.track.target,
                    cover: FULL,
                    mine: l.track.target,
                    base: l.track.default,
                    shared: false,
                };
                let form = (l.track.default, l.track.snap);
                l.track = Track::start(there, l.track.target, vt, AT_ONCE, false, form)?;
            }
            layers.sort_by_key(|l| l.rank);
        }
        tracks.0.retain(|held| !held.layers.is_empty());
        self.lists.entry(list).or_default().mix = mix;
        self.replace(tracks);
        self.last_us = Some(now_us);
        let mixed = mixed.into_iter().map(|(k, was)| (k, was, (0, s.down_us)));
        self.smooth(mixed.collect(), now_us)?;
        Ok(())
    }

    /// What the lists and glides give now.
    fn seen(&self, k: &Key, now_us: i64, vt: i64) -> Result<(Key, u16), Error> {
        let (default, _) = self.settable(&k.0, &k.1)?;
        let layers = self.tracks.get(&k.0, &k.1);
        let under = layers.map_or(default, |l| self.pile(k, l, vt).value);
        let glide = self.glides.get(k).filter(|g| !g.is_over(now_us));
        Ok((k.clone(), glide.map_or(under, |g| g.at(under, now_us))))
    }

    /// Where any list mixes.
    fn seen_mixed(&self, now_us: i64) -> Result<Vec<(Key, u16)>, Error> {
        if self.lists.values().all(|l| l.mix == Mix::Latest) {
            return Ok(Vec::new());
        }
        let vt = self.virtual_time(now_us)?;
        let held = self.tracks.0.iter().filter(|h| Mix::is_for(&h.key.1));
        let mixed = held.filter(|h| h.layers.iter().any(|l| l.mix.is_some()));
        // Where the programmer is seen, it takes care of that itself.
        let own = |h: &&Held| self.programmer.get(&*h.key).and_then(Own::shown);
        let mixed = mixed.filter(|h| own(h).is_none());
        mixed.map(|h| self.seen(&h.key, now_us, vt)).collect()
    }

    /// [`Playback::smooth`] where a command has made a jump, as when there is nothing
    /// left for a list to mix with. `time` gives the delay and the time for a
    /// value that goes up, or down.
    fn settle(
        &mut self,
        before: Vec<(Key, u16)>,
        now_us: i64,
        time: impl Fn(&Key, bool) -> (i64, i64),
    ) -> Result<i64, Error> {
        let vt = self.virtual_time(now_us)?;
        let mut jumps = Vec::new();
        for (k, was) in before {
            let is = self.seen(&k, now_us, vt)?.1;
            if is.abs_diff(was) > 1 {
                let time = time(&k, is > was);
                jumps.push((k, was, time));
            }
        }
        self.smooth(jumps, now_us)
    }

    /// Fade from what was seen to what the lists give, where the programmer has
    /// nothing, each after its delay and in its time. Returns how long that takes,
    /// 0 if there is nothing to fade.
    fn smooth(&mut self, seen: Vec<(Key, u16, (i64, i64))>, now_us: i64) -> Result<i64, Error> {
        let mut longest = 0;
        for (k, from, (delay_us, us)) in seen {
            if delay_us <= 0 && us <= 0 {
                continue;
            }
            let own = self.programmer.get(&k).and_then(Own::shown);
            let (_, snap) = self.settable(&k.0, &k.1)?;
            if own.is_some() || snap {
                continue;
            }
            let glide = Glide {
                place: Place::find(self.renderer.places(), &k.0, &k.1)
                    .ok_or(Error::UnknownAttribute)?,
                own: false,
                fades: true,
                from: Some(from),
                to: None,
                start_us: now_us.saturating_add(delay_us),
                us,
            };
            self.glides.insert(k, glide);
            longest = longest.max(delay_us.saturating_add(us));
        }
        Ok(longest)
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
        self.lift_to((target, None), k, layers, (from, to), rank, vt, s)
    }

    /// [`Playback::lift`] with a new target, and from what is seen if the lists do
    /// not have it.
    #[allow(clippy::too_many_arguments)]
    fn lift_to(
        &self,
        (target, seen): (u16, Option<u16>),
        k: &Key,
        layers: &mut Vec<Layer>,
        (from, to): (usize, usize),
        rank: (u8, u64),
        vt: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let old = self.pile(k, &layers[..=to], vt).value;
        let Layer {
            list,
            track: t,
            mix,
            ..
        } = layers.remove(from);
        let base = match to {
            0 => t.default,
            _ => self.pile(k, &layers[..to], vt).value,
        };
        let begin = Begin {
            from: seen.unwrap_or(old),
            cover: 0,
            mine: 0,
            base,
            shared: !layers.is_empty(),
        };
        let track = Track::start(begin, target, vt, s, false, (t.default, t.snap))?;
        let layer = Layer {
            list,
            rank,
            mix,
            track,
        };
        layers.insert(to, layer);
        Ok(())
    }

    /// The offsets of all lists together.
    fn offsets<'a>(
        &self,
        name: &str,
        layers: &[Layer],
        vt: i64,
        near: impl Fn(&str) -> Option<&'a [Layer]>,
    ) -> Pile {
        let none = i64::from(NO_OFFSET);
        let (mut sum, mut held) = (none, false);
        for Layer { list, track, .. } in layers {
            if track.gone(vt) {
                continue;
            }
            held = true;
            let by = i64::from(track.value(vt)) - none;
            sum += match self.fader(name, *list, &near).0 {
                FULL => by,
                level => by * i64::from(level) / i64::from(FULL),
            };
        }
        let value = sum.clamp(0, i64::from(FULL)) as u16;
        Pile {
            under: NO_OFFSET,
            own: value,
            value,
            held,
        }
    }

    /// How far up a list is for an attribute, by its level and curves. And whether
    /// that scales the value, as for a dimmer, or fades it in over what is under it.
    fn fader<'a>(
        &self,
        name: &str,
        list: u64,
        near: impl Fn(&str) -> Option<&'a [Layer]>,
    ) -> (u16, bool) {
        let Some(playing) = self.lists.get(&list) else {
            return (FULL, true);
        };
        let held = self.holding.for_list(Does::Lists, list);
        let (level, faders) = (between(0, playing.level, held), &playing.faders);
        if faders.is_empty() {
            return match level < FULL && dims(name, list, near) {
                true => (level, true),
                false => (FULL, true),
            };
        }
        if dims(name, list, near) {
            let shape = part_of(faders, name);
            return (shape.map_or(level, |s| s.of(level)), true);
        }
        let attribute = match effects::split(name) {
            Some((attribute, Param::Amount | Param::Offset)) => attribute,
            Some(_) => return (FULL, true),
            None => name,
        };
        match part_of(faders, attribute).filter(|_| !is_light(attribute)) {
            Some(shape) => (shape.of(level), is_offset(name)),
            None => (FULL, true),
        }
    }

    /// How much of an effect shows, after what other lists have set since for the
    /// attribute that it moves. 65535 for all that is not an effect.
    fn shows<'a>(
        &self,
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
                let mut cover = over.track.covers(vt);
                if let (level, false) = self.fader(attribute, over.list, &near) {
                    cover = between(0, cover, level);
                }
                match over.list == layer.list {
                    true => between(shows, FULL, cover),
                    // One that mixes takes nothing away.
                    false if over.mix.is_none() && over.rank > layer.rank => {
                        between(shows, 0, cover)
                    }
                    false => shows,
                }
            })
    }

    /// The result of these layers of `key`, of which there is at least one.
    fn pile(&self, key: &Key, layers: &[Layer], vt: i64) -> Pile {
        let near = |attribute: &str| self.tracks.get(&key.0, attribute);
        self.pile_in(&key.1, layers, vt, near)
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
        self.pile_by(name, layers, vt, near, |_, _, _, _, _| {})
    }

    /// [`Playback::pile_in`]. `took` hears of each layer that takes part, whether
    /// it changes what is seen, what is under it, how much of that is there and
    /// the level of its list. Not for offsets, which are added up.
    fn pile_by<'a>(
        &self,
        name: &str,
        layers: &[Layer],
        vt: i64,
        near: impl Fn(&str) -> Option<&'a [Layer]>,
        mut took: impl FnMut(&Layer, bool, u16, u16, u16),
    ) -> Pile {
        if is_offset(name) {
            return self.offsets(name, layers, vt, near);
        }
        let default = layers.first().map_or(0, |l| l.track.default);
        let mut out = Pile {
            under: default,
            own: default,
            value: default,
            held: false,
        };
        // How much of `under` is not only the default.
        let mut there = 0;
        for layer in layers {
            let t = &layer.track;
            let (under, v) = (out.value, t.value(vt));
            out.under = under;
            if let Some((mix, _)) = &layer.mix {
                if layer.is_over(vt) {
                    took(layer, false, under, there, FULL);
                    out.own = under;
                    continue;
                }
                let level = self.fader(name, layer.list, &near).0;
                let cover = t.covers(vt);
                out = Pile {
                    under,
                    own: v,
                    value: between(under, mix.of(under, v, there, level), cover),
                    held: true,
                };
                took(layer, out.value != under, under, there, level);
                there = between(there, FULL, cover);
                continue;
            }
            let moved = i64::from(under) - i64::from(t.base);
            let arrived = v == t.target && moved == 0;
            if t.released && (arrived || i128::from(vt) >= t.end_us) {
                took(layer, false, under, there, FULL);
                out.own = under;
                continue;
            }
            let cover = t.covers(vt);
            there = between(there, FULL, cover);
            let open = moved * i64::from(FULL - cover) / i64::from(FULL);
            let own = (i64::from(v) + open).clamp(0, i64::from(FULL)) as u16;
            let mut value = own;
            let (mut level, scales) = self.fader(name, layer.list, &near);
            if level < FULL {
                if t.snap && !scales {
                    level = if level > FULL / 2 { FULL } else { 0 };
                }
                // Only of what is of this list, so that nothing shows on the way in
                // or out of a list that is down.
                let mut take = i64::from(t.mine(vt));
                if !scales {
                    take -= i64::from(between(0, under, cover));
                }
                let (full, off) = (i64::from(FULL), i64::from(FULL - level));
                let less = (2 * take * off + full).div_euclid(2 * full);
                value = (i64::from(own) - less).clamp(0, full) as u16;
            }
            let shows = match self.lists.len() {
                0 | 1 => FULL,
                _ => self.shows(name, layer, vt, &near),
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
            // One that is faded down, or whose effect is hidden, does not show.
            took(layer, value != under || level == FULL, under, there, level);
        }
        out
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn status(&self, now_us: i64) -> Result<Status, Error> {
        let vt = self.virtual_time(now_us)?;
        let moves = |held: &[Held]| {
            let mut layers = held.iter().flat_map(|h| &*h.layers);
            layers.any(|l| l.moving(vt))
        };
        let course = self.course.as_ref().filter(|c| c.vt <= vt);
        let fading = match course {
            Some(c) => c
                .live
                .iter()
                .any(|unit| moves(&self.tracks.0[unit.clone()])),
            None => moves(&self.tracks.0),
        };
        Ok(Status {
            fading,
            paused: self.is_paused(),
        })
    }

    /// Playback values at `now_us` (programmer values excluded). Released
    /// attributes that reached their default are absent.
    pub fn values_at(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        Ok(self.piles(vt).map(|(k, v)| (k.clone(), v)).collect())
    }

    /// [`Playback::values_at`] one after another.
    pub fn piles_at(&self, now_us: i64) -> Result<impl Iterator<Item = (&Key, u16)>, Error> {
        let vt = self.virtual_time(now_us)?;
        Ok(self.piles(vt))
    }

    fn piles(&self, vt: i64) -> impl Iterator<Item = (&Key, u16)> + '_ {
        self.tracks.units().flat_map(move |unit| {
            unit.iter().filter_map(move |h| {
                let pile = self.pile_in(&h.key.1, &h.layers, vt, |a| find(unit, a));
                pile.held.then_some((&*h.key, pile.value))
            })
        })
    }

    /// What decides each attribute, and each value of an effect or offset on
    /// one, that the programmer or a list holds, by the same rules as a frame.
    ///
    /// The list that is told of is the one that was changed last: by a cue that
    /// was started, or one that lets go. Those under one that replaces them do
    /// not count, nor does one that mixes and neither changes what is seen nor
    /// did before its last cue. Changes nothing, and is not for a frame.
    pub fn holders(&self, now_us: i64) -> Result<Vec<Holder>, Error> {
        let vt = self.virtual_time(now_us)?;
        let started = |list: u64| self.lists.get(&list).and_then(|l| l.started_us);
        let when = |layer: &Layer| {
            let begun = layer.track.begun_us;
            let at = started(layer.list).map_or(begun, |s| s.max(begun));
            (at, layer.set_at().1)
        };
        // The way the last fade of a layer takes what is seen, if it began with
        // the last cue of its list or later and takes it anywhere.
        let went = |layer: &Layer, under: u16, there: u16, level: u16| {
            let t = &layer.track;
            if started(layer.list).is_some_and(|s| t.begun_us < s) {
                return None;
            }
            let seen = |v| match &layer.mix {
                Some((mix, _)) => mix.of(under, v, there, level),
                None => v,
            };
            let before = between(under, seen(t.fades.0.start()), t.fades.1.start());
            let after = match t.released {
                true => under,
                false => seen(t.target),
            };
            Some(after.cmp(&before) as i8).filter(|way| *way != 0)
        };
        let mut all = BTreeMap::new();
        for unit in self.tracks.units() {
            for h in unit {
                let near = |a: &str| find(unit, a);
                let (mut changed, mut last) = (None, None);
                // When, which list, and which way.
                let mut latest: Option<((i64, u64), u64, Option<i8>)> = None;
                let pile = match is_offset(&h.key.1) {
                    true => {
                        let on = h.layers.iter().filter(|l| !l.track.gone(vt));
                        let newest = on.map(|l| (when(l), l.list)).max_by_key(|(at, _)| *at);
                        latest = newest.map(|(at, list)| (at, list, None));
                        changed = newest.map(|(_, list)| list);
                        self.offsets(&h.key.1, &h.layers, vt, near)
                    }
                    false => self.pile_by(
                        &h.key.1,
                        &h.layers,
                        vt,
                        near,
                        |layer, changes, under, there, level| {
                            let released = layer.track.released;
                            if !released {
                                last = Some(layer.list);
                            }
                            if changes {
                                changed = Some(layer.list);
                            }
                            let mixes = layer.mix.as_ref();
                            let counts = match mixes {
                                // It covers those under it.
                                None if changes => {
                                    latest = None;
                                    true
                                }
                                // It has let go of what it covered.
                                None => released,
                                Some((mix, _)) => {
                                    let from = layer.track.fades.0.start();
                                    changes || mix.of(under, from, there, level) != under
                                }
                            };
                            let at = when(layer);
                            if counts && latest.is_none_or(|(best, ..)| at >= best) {
                                let other_way = mixes.is_some() || released;
                                let way = other_way
                                    .then(|| went(layer, under, there, level))
                                    .flatten();
                                latest = Some((at, layer.list, way));
                            }
                        },
                    ),
                };
                if pile.held {
                    let shows = changed.or(last);
                    let ((at, _), list, way) = match latest {
                        Some((at, list, way)) => (at, Some(list), way),
                        None => ((0, 0), shows, None),
                    };
                    all.insert(&*h.key, (list, shows, pile.value, at, way));
                }
            }
        }
        for (key, own) in &self.programmer {
            if !own.passed {
                all.insert(key, (None, None, own.value, 0, None));
            }
        }
        // One that fades out, with nothing under it.
        for key in self.glides.keys() {
            if let Some((value, _)) = self.glide(key, now_us) {
                all.entry(key).or_insert((None, None, value, 0, None));
            }
        }
        let holder = |(key, held): (&Key, (_, _, u16, i64, _))| {
            let ((unit, attribute), (list, shows, value, at, went)) = (key.clone(), held);
            Holder {
                unit,
                attribute,
                list,
                shows,
                value,
                at,
                went,
            }
        };
        Ok(all.into_iter().map(holder).collect())
    }

    /// What lists hold of a fixture: each attribute, also of effects, with its
    /// value and what each list does to it. The one that wins is last.
    pub fn claims(
        &self,
        fixture: &str,
        now_us: i64,
    ) -> Result<BTreeMap<&str, (u16, Vec<Claim>)>, Error> {
        let vt = self.virtual_time(now_us)?;
        let unit = self.tracks.unit(fixture);
        let near = |a: &str| find(unit, a);
        let held = unit.iter().filter_map(|h| {
            let name = h.key.1.as_str();
            let pile = self.pile_in(name, &h.layers, vt, near);
            let claim = |l: &Layer| Claim {
                list: l.list,
                target: l.track.target,
                level: self.fader(name, l.list, near).0,
                cover: l.track.covers(vt),
                moving: l.moving(vt),
                released: l.track.released,
            };
            let gone = |l: &Layer| match is_offset(name) {
                true => l.track.gone(vt),
                false => l.track.released && i128::from(vt) >= l.track.end_us,
            };
            let claims = h.layers.iter().filter(|l| !gone(l)).map(claim).collect();
            pile.held.then_some((name, (pile.value, claims)))
        });
        Ok(held.collect())
    }

    /// Where the effects of the cues are going: `amount`, `speed` and so on,
    /// without those that are on their way out.
    pub fn effect_targets(&self) -> BTreeMap<Key, u16> {
        fn top(pile: &[Layer]) -> Option<&Layer> {
            let mut on = pile.iter().rev();
            on.find(|l| !l.track.released && l.mix.is_none())
        }
        let effects = self.tracks.0.iter().filter(|h| h.place.param.is_some());
        let target = |held: &Held| {
            let k = &held.key;
            let (attribute, param) = effects::split(&k.1)?;
            if param == Param::Offset {
                let on = held.layers.iter().filter(|l| !l.track.released);
                let each = on.map(|l| i64::from(l.track.target) - i64::from(NO_OFFSET));
                let sum = each.reduce(|a, b| a + b)? + i64::from(NO_OFFSET);
                return Some((Key::clone(k), sum.clamp(0, i64::from(FULL)) as u16));
            }
            let layer = top(&held.layers)?;
            let hidden = self
                .tracks
                .get(&k.0, attribute)
                .and_then(top)
                .is_some_and(|p| p.list != layer.list && p.rank > layer.rank);
            (!hidden).then(|| (Key::clone(k), layer.track.target))
        };
        effects.filter_map(target).collect()
    }

    /// Hundredths of a beat per minute of a speed master, see [`speed_master`].
    pub fn tempo(&self, number: u16) -> u16 {
        self.speed_masters[speed_master(number)].tempo()
    }

    /// Beats of a speed master since the start. Pausing holds the beats with the
    /// effects.
    pub fn beat_at(&self, number: u16, now_us: i64) -> Result<f64, Error> {
        let vt = self.virtual_time(now_us)?;
        Ok(self.speed_masters[speed_master(number)].position_at(vt))
    }

    /// Change a tempo without a jump in the effects that follow it.
    pub fn set_tempo(&mut self, number: u16, tempo: u16, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        self.speed_masters[speed_master(number)].set_tempo(tempo, vt);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// There is a beat now, in the music.
    pub fn align_beat(&mut self, number: u16, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        self.speed_masters[speed_master(number)].align(vt);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// Follow a source, see [`Beat::follow`].
    pub fn follow_beat(
        &mut self,
        number: u16,
        tempo: u16,
        (place, within): (f64, f64),
        now_us: i64,
    ) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        self.speed_masters[speed_master(number)].follow(tempo, place, within, vt);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// This is the first beat of the bar, and of all effects that follow it.
    pub fn restart_beat(&mut self, number: u16, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        let before = self.speed_masters;
        let master = speed_master(number);
        self.speed_masters[master].restart(vt);
        self.clocks
            .restarted(master, vt, &before, &self.speed_masters);
        self.last_us = Some(now_us);
        Ok(())
    }

    /// The whole turns of the effect on an attribute since it started, and where it
    /// is in its cycle, 0 to 1, without the `phase` of the unit. None if no effect
    /// runs there, as of the last [`Playback::render_into`].
    pub fn turn_at(
        &self,
        fixture: &str,
        attribute: &str,
        now_us: i64,
    ) -> Result<Option<(u64, f64)>, Error> {
        let vt = self.virtual_time(now_us)?;
        let place = self.renderer.places().find(fixture, attribute);
        let place = place.and_then(|at| u32::try_from(at).ok());
        Ok(place.and_then(|at| self.clocks.turn_at(at, vt, &self.speed_masters)))
    }

    pub fn variable_levels(&self) -> &Variables {
        &self.variables
    }

    /// The level of a variable, for the effects that name it. 65535 is 100 %,
    /// which is also what one without a level counts as. Returns whether there
    /// is such a variable.
    pub fn set_variable(&mut self, number: u16, level: u16) -> bool {
        let is_one = (1..=VARIABLES).contains(&number);
        if is_one {
            self.variables.insert(number, level);
        }
        is_one
    }

    /// The library effects, in place of those from before. One that runs goes on
    /// from where it is in its cycle.
    pub fn set_library(&mut self, library: library::Held) {
        self.library = library;
    }

    pub fn library(&self) -> &Arc<library::Library> {
        self.library.all()
    }

    pub fn master(&self) -> u16 {
        self.master
    }

    pub fn set_master(&mut self, level: u16) {
        self.master = level;
    }

    pub fn masters(&self) -> &Masters {
        self.holding.masters()
    }

    /// All but the grand master. Those that stay keep their levels.
    pub fn set_masters(&mut self, masters: Masters) {
        if *self.masters() != masters {
            self.holding.set(masters);
            self.reach();
        }
    }

    /// Of those that change something.
    pub fn master_levels(&self) -> &Levels {
        self.holding.levels()
    }

    /// Whether there is such a master.
    pub fn set_master_level(&mut self, id: &str, level: u16) -> bool {
        // It can be over cue lists.
        self.course = None;
        self.holding.set_level(id, level)
    }

    fn reach(&mut self) {
        self.course = None;
        let mut holding = std::mem::take(&mut self.holding);
        let mut leaving = self.leaving.take();
        let snaps = |unit: &str, name: &str| self.settable(unit, name).is_ok_and(|(_, snap)| snap);
        let names = self.renderer.places();
        for all in std::iter::once(&mut holding).chain(leaving.iter_mut().map(|l| &mut l.0)) {
            all.reach(names, snaps);
        }
        (self.holding, self.leaving) = (holding, leaving);
    }

    /// Those that count now.
    fn held_by(&self, vt: i64) -> impl Iterator<Item = &Holding> {
        let old = self.leaving.as_ref();
        let old = old.filter(|(_, until)| i128::from(vt) < *until);
        old.map(|(h, _)| h).into_iter().chain([&self.holding])
    }

    /// Lay these values over what is sent, in place of those from before. Those
    /// that the patch does not have do nothing.
    pub fn set_over(&mut self, values: Vec<(String, String, u16)>) {
        let values = values.into_iter();
        self.over = values.map(|(u, a, v)| ((u, a), v)).collect();
    }

    /// The units that something is laid over.
    pub fn laid_over_units(&self) -> impl Iterator<Item = &str> {
        self.over.keys().map(|(unit, _)| unit.as_str())
    }

    pub fn is_blackout(&self) -> bool {
        self.blackout
    }

    pub fn set_blackout(&mut self, on: bool) {
        self.blackout = on;
    }

    /// Everything that is held, still to be calculated.
    fn course(&self) -> Course {
        let names = self.renderer.places();
        let places = self.tracks.0.iter().map(|h| h.place);
        let places = places.chain(self.programmer.values().map(|own| own.place));
        let places = places.chain(self.glides.values().map(|g| g.place));
        let effects = places.filter(|p| p.param.is_some()).map(|p| p.at);
        let mut effects: Vec<u32> = effects.collect();
        effects.sort_unstable();
        effects.dedup();
        let mut rows = Vec::new();
        if !effects.is_empty() {
            rows = vec![NONE; names.len()];
            for (i, at) in effects.iter().enumerate() {
                rows[*at as usize] = i as u32;
            }
        }
        let mut live: Vec<Range<usize>> = Vec::new();
        let mut unit = 0..0;
        for (i, held) in self.tracks.0.iter().enumerate() {
            let at = held.place.at as usize;
            match live.last_mut().filter(|_| unit.contains(&at)) {
                Some(last) => last.end = i + 1,
                None => {
                    unit = names.around(at);
                    live.push(i..i + 1);
                }
            }
        }
        Course {
            vt: i64::MIN,
            values: vec![None; names.len()],
            effects: effects
                .into_iter()
                .map(|at| {
                    let attribute = names.at(at as usize).map_or("", |(_, a)| a);
                    (at, effects::still(attribute))
                })
                .collect(),
            rows,
            live,
        }
    }

    /// Bring `course` to a later time.
    fn go_on(&self, course: &mut Course, vt: i64) {
        let all: usize = course.live.iter().map(Range::len).sum();
        let least = course.live.len() * 3000 / all.max(1);
        let parts = crew::split(&course.live, least, |units| {
            let mut out = Vec::new();
            let mut live = Vec::new();
            for range in units {
                let unit = &self.tracks.0[range.clone()];
                let mut moves = false;
                for Held { key, place, layers } in unit {
                    let pile = self.pile_in(&key.1, layers, vt, |a| find(unit, a));
                    out.push((*place, pile.held.then_some(pile.value)));
                    let ends = layers
                        .iter()
                        .map(|l| l.track.settled_us.max(l.track.end_us));
                    moves |= ends.max().is_some_and(|end| end > i128::from(vt));
                }
                if moves {
                    live.push(range.clone());
                }
            }
            (out, live)
        });
        course.vt = vt;
        course.live.clear();
        for (values, live) in parts {
            for (Place { at, param }, v) in values {
                match param {
                    None => course.values[at as usize] = v,
                    Some(param) => {
                        if let Some(row) = course.row(at) {
                            let v = v.unwrap_or_else(|| {
                                let names = self.renderer.places();
                                param.unset(names.at(at as usize).map_or("", |(_, a)| a))
                            });
                            course.effects[row].1[param.index()] = v;
                        }
                    }
                }
            }
            course.live.extend(live);
        }
    }

    /// Put the programmer over it. Returns the values by place without effects,
    /// and the effects.
    fn override_with(
        &self,
        course: &Course,
        now_us: i64,
    ) -> (Vec<Option<u16>>, Vec<(u32, Params)>) {
        let mut values = course.values.clone();
        let mut effects = course.effects.clone();
        for own in self.programmer.values().filter(|own| !own.passed) {
            let (Place { at, param }, v) = (own.place, own.value);
            match param {
                None => values[at as usize] = Some(v),
                Some(param) => {
                    if let Some(row) = course.row(at) {
                        effects[row].1[param.index()] = v;
                    }
                }
            }
        }
        for glide in self.glides.values().filter(|g| !g.is_over(now_us)) {
            let at = glide.place.at as usize;
            match glide.place.param {
                // It goes back to what lies under it at once.
                None if !glide.fades && glide.to.is_none() => {}
                None => {
                    let under = course.values[at].unwrap_or(self.renderer.defaults()[at]);
                    values[at] = Some(glide.at(under, now_us));
                }
                Some(param) => {
                    if let Some(row) = course.row(glide.place.at) {
                        let under = course.effects[row].1[param.index()];
                        effects[row].1[param.index()] = glide.at(under, now_us);
                    }
                }
            }
        }
        (values, effects)
    }

    /// With effects, the master and blackout.
    fn finish(&self, plain: Vec<Option<u16>>, running: &Running, vt: i64, over: bool) -> Drawn {
        let names = self.renderer.places();
        let defaults = self.renderer.defaults();
        let mut out = plain.clone();
        effects::shift(&mut out, running, defaults);
        let rig = (names.as_ref(), defaults, self.renderer.snaps());
        self.clocks.apply(
            &mut out,
            running,
            rig,
            (&self.variables, &self.library),
            vt,
            &self.speed_masters,
        );
        for holding in self.held_by(vt) {
            holding.hold(&mut out, defaults);
        }
        for ((unit, attribute), &value) in self.over.iter().filter(|_| over) {
            if let Some(at) = names.find(unit, attribute) {
                out[at] = Some(value);
            }
        }
        self.holding.darken(
            &mut out,
            (defaults, self.renderer.dimmers()),
            (self.master, self.blackout),
        );
        Drawn {
            plain: Shown::new(names.clone(), plain),
            output: Shown::new(names.clone(), out),
        }
    }

    /// When the command was given that has the library effect on the attribute
    /// at `place` run: the same for all that it starts, whatever their delays.
    /// None if that is the programmer, which starts them at once.
    fn effect_begun(&self, place: u32) -> Option<i64> {
        let (unit, attribute) = self.renderer.places().at(place as usize)?;
        let of = |param: Param| {
            let key = (unit.to_string(), param.of(attribute));
            if self.programmer.get(&key).is_some_and(|own| !own.passed) {
                return None;
            }
            let layers = self.tracks.get(&key.0, &key.1)?.iter();
            let top = layers.filter(|l| !l.track.released).max_by_key(|l| l.rank);
            top.map(|l| l.track.begun_us)
        };
        of(Param::Amount).max(of(Param::Effect))
    }

    /// What a frame at `now_us` would show. Changes nothing.
    pub fn drawn_at(&self, now_us: i64) -> Result<Drawn, Error> {
        self.drawn(now_us, true)
    }

    /// The same without what [`Playback::set_over`] has laid over it.
    pub fn drawn_under(&self, now_us: i64) -> Result<Drawn, Error> {
        self.drawn(now_us, false)
    }

    fn drawn(&self, now_us: i64, over: bool) -> Result<Drawn, Error> {
        let vt = self.virtual_time(now_us)?;
        let mut course = self.course();
        self.go_on(&mut course, vt);
        let (plain, mut running) = self.override_with(&course, now_us);
        for holding in self.held_by(vt) {
            holding.damp(&mut running);
        }
        Ok(self.finish(plain, &running, vt, over))
    }

    /// Merge playback values with programmer values and render one frame per
    /// universe into `frames` (in `renderer().universes()` order). On error
    /// the buffers are untouched. Effects start and stop here.
    /// Returns what was rendered.
    pub fn render_into(&mut self, now_us: i64, frames: &mut [Frame]) -> Result<Drawn, Error> {
        let vt = self.virtual_time(now_us)?;
        let course = self.course.take().filter(|c| c.vt <= vt);
        let mut course = course.unwrap_or_else(|| self.course());
        self.go_on(&mut course, vt);
        self.glides.retain(|_, g| !g.is_over(now_us));
        let (plain, mut running) = self.override_with(&course, now_us);
        for holding in self.held_by(vt) {
            holding.damp(&mut running);
        }
        self.course = Some(course);
        let names = self.renderer.places().clone();
        let under = (names.as_ref(), &plain[..], self.renderer.defaults());
        let mut clocks = std::mem::take(&mut self.clocks);
        clocks.update(
            &running,
            under,
            (&self.variables, &self.library),
            (vt, &|place| self.effect_begun(place)),
            &self.speed_masters,
        );
        self.clocks = clocks;
        let drawn = self.finish(plain, &running, vt, true);
        self.renderer.draw(drawn.output.values(), frames)?;
        Ok(drawn)
    }

    /// Put new tracks in place of the old ones.
    fn replace(&mut self, tracks: Tracks) {
        self.course = None;
        let old = std::mem::replace(&mut self.tracks, Arc::new(tracks));
        // Nobody should wait for that.
        if old.0.len() > 5000 {
            crew::drop_later(old);
        }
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

    /// How long after its start the current cue is complete: when the last fade
    /// that its start began has arrived. As [`Playback::cue_elapsed_us`], it does
    /// not count pauses.
    pub fn cue_complete_us(&self, list: u64) -> Option<i64> {
        let playing = self.lists.get(&list).filter(|l| l.current.is_some());
        playing.and_then(|l| l.complete_us)
    }

    /// Of the last command; no later one may be earlier.
    pub fn last_us(&self) -> i64 {
        self.last_us.unwrap_or(0)
    }

    /// How fast the cues of a list go, if not as they say.
    fn rate(&self, list: u64) -> Option<u16> {
        let rate = self.holding.for_list(Does::Rate, list);
        Some(rate).filter(|rate| *rate != AS_IT_IS)
    }

    /// How long a time of the current cue takes, as fast as that goes.
    pub fn paced_us(&self, list: u64, us: i64) -> i64 {
        pace(us, self.lists.get(&list).and_then(|l| l.rate))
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
        let before = self.before(now_us)?;
        let mixed = self.seen_mixed(now_us)?;
        let none = BTreeMap::new();
        let s = paced(s, self.rate(list));
        let tracks = self.retarget(list, &[], (false, &none), vt, |_| s)?;
        self.commit(list, now_us, offset, None, tracks);
        self.expect(list, Plan::new(), BTreeSet::new());
        self.hand_over(before, &none, now_us, |_| s)?;
        self.settle(mixed, now_us, |_, _| (0, s.down_us))?;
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
        let (plan, ready) = match self.ahead(list, cues, id) {
            Ok(found) => found,
            Err(e) => {
                self.plans.remove(&list);
                return Err(e);
            }
        };
        let mut target = ahead(cues.aims(id)?, cues.changes(id)?, &plan, &ready);
        let stored = stored.filter(|(cue, _)| cue == id);
        for aim in &mut target {
            aim.set = stored.is_some_and(|(_, keys)| keys.contains(aim.key));
        }
        let none = BTreeMap::new();
        let tracks = self.retarget(list, &target, (false, &none), vt, |_| AT_ONCE)?;
        self.replace(tracks);
        self.expect(list, plan, ready);
        self.count += 1;
        self.keep_over();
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

    /// What snaps runs no effect without a form, as it could only be a sine.
    fn check_effects(&self, target: &[Aim]) -> Result<(), Error> {
        for &Aim { key, value, .. } in target {
            let Some((attribute, Param::Amount)) = effects::split(&key.1) else {
                continue;
            };
            if value == 0 || !self.settable(&key.0, attribute)?.1 {
                continue;
            }
            let form = Param::Form.of(attribute);
            if !target.iter().any(|a| a.key.0 == key.0 && a.key.1 == form) {
                return Err(Error::NoEffect);
            }
        }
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
        let (plan, ready) = self.ahead(list, cues, cue_id)?;
        let mut target = ahead(cues.aims(cue_id)?, cues.changes(cue_id)?, &plan, &ready);
        self.check_effects(&target)?;
        if cues.asserts(cue_id)? {
            target.iter_mut().for_each(|aim| aim.set = true);
        }
        // A list that starts can have a time for all.
        let first = self.lists.get(&list).filter(|l| l.current.is_none());
        let whole = first.and_then(|l| l.fade_us).map(|us| FadeSettings {
            delay_us: 0,
            up_us: us,
            down_us: us,
            ..s
        });
        let s = whole.unwrap_or(s);
        let rate = self.rate(list);
        let times = cues.own_times(cue_id)?;
        let delays = Delays::new(cues.shifts(cue_id)?);
        // Looked up once for all of them. A time for the whole list goes before.
        let parts = cues.parts(cue_id)?.values().filter(|_| whole.is_none());
        let parts: BTreeMap<&Key, FadeSettings> = parts
            .flat_map(|p| p.keys.iter().map(|k| (k, p.time)))
            .collect();
        let late = |k: &Key, s: FadeSettings| {
            let delay_us = s.delay_us.saturating_add(delays.of(&k.0, &k.1));
            paced(FadeSettings { delay_us, ..s }, rate)
        };
        let of_part = |k: &Key| parts.get(k).map(|s| late(k, *s));
        let time = |k: &Key| {
            if ready.contains(&k.0) && !is_light(&k.1) {
                return PREPARE;
            }
            if let Some(s) = whole {
                return paced(s, rate);
            }
            of_part(k).unwrap_or_else(|| late(k, cues::time_of(times, &k.1, s)))
        };
        let before = self.before(now_us)?;
        let mixed = self.seen_mixed(now_us)?;
        let mut seen = self.takeable(list, &before);
        // The newest wins: what the programmer is letting go of, a cue that sets
        // it takes from where it is seen.
        let leaving = self.glides.iter();
        let leaving = leaving.filter(|(_, g)| g.own && g.to.is_none() && !g.is_over(now_us));
        let leaving = leaving.map(|(k, _)| self.seen(k, now_us, vt));
        let leaving = leaving.collect::<Result<Vec<_>, _>>()?;
        seen.extend(leaving.iter().cloned());
        let tracks = self.retarget(list, &target, (true, &seen), vt, time)?;
        // Now, so that nothing that changes the stage later counts.
        let faded = longest_fade(&self.tracks, &tracks, vt);
        self.commit(list, now_us, offset, Some(cue_id.to_string()), tracks);
        self.lists.entry(list).or_default().rate = rate;
        self.expect(list, plan, ready);
        // Where the cue has taken one over from where it is seen, its fade is all
        // there is. Elsewhere, as where it lets go, the programmer goes on fading,
        // as the light would jump without.
        for (k, from) in leaving {
            let layers = self.tracks.get(&k.0, &k.1).unwrap_or_default();
            let taken = |l: &Layer| {
                let new = l.list == list && l.track.begun_us == vt;
                new && !l.track.released && l.mix.is_none()
            };
            // Offsets add up, others are covered by those above.
            let taken = match is_offset(&k.1) {
                true => layers.iter().any(taken),
                false => layers.last().is_some_and(taken),
            };
            // Just before it begins, so also one without a time is at its start.
            let start = self.pile(&k, layers, vt.saturating_sub(1)).value;
            if taken && start.abs_diff(from) <= 1 {
                self.glides.remove(&k);
            }
        }
        let s = paced(s, rate);
        // One that lets go has no time of its own, unless a part holds it.
        let handed = self.hand_over(before, &seen, now_us, |k| of_part(k).unwrap_or(s))?;
        // A value in a part is smoothed with the time of that part.
        let settled = self.settle(mixed, now_us, |k, rises| match of_part(k) {
            Some(p) => (p.delay_us, if rises { p.up_us } else { p.down_us }),
            None => (0, s.down_us),
        })?;
        let complete = faded.zip(handed).map(|(a, b)| a.max(b).max(settled));
        self.lists.entry(list).or_default().complete_us = complete;
        Ok(())
    }

    /// What dark units can get ready for in this cue, and those that already are.
    fn ahead(
        &self,
        list: u64,
        cues: &CueList,
        cue_id: &str,
    ) -> Result<(Plan, BTreeSet<String>), Error> {
        let plan = self.plan(cues, cue_id)?;
        let ready = self.lists.get(&list).map(|l| &l.ready);
        let ready = ready.into_iter().flatten();
        let ready = ready.filter(|unit| plan.contains_key(*unit)).cloned();
        let ready = ready.collect();
        Ok((plan, ready))
    }

    fn expect(&mut self, list: u64, plan: Plan, ready: BTreeSet<String>) {
        self.lists.entry(list).or_default().ready = ready;
        match plan.is_empty() {
            true => self.plans.remove(&list),
            false => self.plans.insert(list, plan),
        };
    }

    /// The units that are dark in this cue, and that the next cue to light them
    /// wants to get ready.
    fn plan(&self, cues: &CueList, cue_id: &str) -> Result<Plan, Error> {
        let mut plan = Plan::new();
        cues.changes(cue_id)?;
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
        let now = cues.aims(cue_id)?;
        let now_of = |unit: &str| {
            let rest = &now[now.partition_point(|a| a.key.0.as_str() < unit)..];
            &rest[..rest.partition_point(|a| a.key.0 == unit)]
        };
        let default = |unit: &str, a: &str| {
            let default = self.renderer.default_of(unit, a).unwrap_or(0);
            u16::try_from(default).unwrap_or(FULL)
        };
        let mut dark: BTreeMap<&str, Vec<Key>> = BTreeMap::new();
        // What they have, cue by cue.
        let mut state: BTreeMap<&Key, u16> = BTreeMap::new();
        for unit in self.renderer.fixtures() {
            let held = now_of(unit);
            let lit = |a: &str| match held.binary_search_by(|h| h.key.1.as_str().cmp(a)) {
                Ok(i) => glows(a, held[i].value),
                Err(_) => default(unit, a) > 0,
            };
            let names = || self.renderer.names(unit).filter(|a| is_light(a));
            // Most are lit, and the first dimmer tells it.
            let any = |a: &str| lit(a) || lit(&Param::Amount.of(a)) || lit(&Param::Offset.of(a));
            if names().next().is_none() || names().any(any) {
                continue;
            }
            let key = |a: String| (unit.clone(), a);
            let lights = names()
                .flat_map(|a| [a.to_string(), Param::Amount.of(a), Param::Offset.of(a)].map(key));
            dark.insert(unit, lights.collect());
            state.extend(held.iter().map(|a| (a.key, a.value)));
        }
        for id in later {
            if dark.is_empty() {
                break;
            }
            let block = cues.is_block(id)?;
            if block {
                state.clear();
            }
            // Only these can have become lit, or all of them.
            let mut changed: Vec<&str> = Vec::new();
            let mut last: Option<(&str, bool)> = None;
            for (k, change) in cues.changes(id)? {
                let unit = k.0.as_str();
                let is_dark = match last {
                    Some((u, is_dark)) if u == unit => is_dark,
                    _ => dark.contains_key(unit),
                };
                last = Some((unit, is_dark));
                if !is_dark {
                    continue;
                }
                match change {
                    Some(v) => state.insert(k, *v),
                    None => state.remove(k),
                };
                if is_light(&k.1) && changed.last() != Some(&unit) {
                    changed.push(unit);
                }
            }
            if block {
                changed = dark.keys().copied().collect();
            }
            for unit in changed {
                let is_lit = |k: &Key| match state.get(k) {
                    Some(v) => glows(&k.1, *v),
                    None => default(&k.0, &k.1) > 0,
                };
                if !dark.get(unit).is_some_and(|l| l.iter().any(is_lit)) {
                    continue;
                }
                let lights = dark.remove(unit).unwrap_or_default();
                if cues.mib(id)? {
                    let from = (unit.to_string(), String::new());
                    let values = state.range::<&Key, _>(&from..);
                    let values = values.take_while(|(k, _)| k.0 == unit);
                    // One that cannot be set is for that cue to complain about.
                    let values = values
                        .filter(|(k, _)| !is_light(&k.1) && self.settable(&k.0, &k.1).is_ok())
                        .map(|(k, v)| (Key::clone(k), *v));
                    let values = values.collect();
                    plan.insert(unit.to_string(), Next { lights, values });
                }
            }
        }
        Ok(plan)
    }

    /// Find out again what can get ready, after [`Playback::restore`].
    pub fn replan(&mut self, list: u64, cues: &CueList) -> Result<(), Error> {
        let Some(id) = self.current_cue(list) else {
            return Ok(());
        };
        let (plan, ready) = self.ahead(list, cues, id)?;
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
        let mut target = ahead(cues.aims(id)?, cues.changes(id)?, plan, &ready);
        target.iter_mut().for_each(|aim| aim.set = false);
        let none = BTreeMap::new();
        let tracks = self.retarget(list, &target, (false, &none), vt, |_| PREPARE)?;
        self.replace(tracks);
        self.lists.entry(list).or_default().ready = ready;
        self.count += 1;
        self.keep_over();
        self.last_us = Some(now_us);
        Ok(true)
    }

    /// Whether the unit is dark on stage, and no other list holds it.
    fn is_free(&self, list: u64, unit: &str, next: &Next, vt: i64) -> bool {
        let dark = |k: &Key| {
            let on_stage = || match self.tracks.get(&k.0, &k.1) {
                Some(layers) => self.pile(k, layers, vt).value,
                None => 0,
            };
            let own = self.programmer.get(k).and_then(Own::shown);
            let now = own.unwrap_or_else(on_stage);
            !glows(&k.1, now) && !self.glides.contains_key(k)
        };
        let mut layers = self.tracks.unit(unit).iter().flat_map(|h| &*h.layers);
        next.lights.iter().all(dark) && layers.all(|l| l.list == list || l.track.released)
    }

    /// New tracks where `list` goes to `target` at virtual time `vt`. Does not
    /// change `self`. What `target` sets, what the list did not hold and, with
    /// `new_wins`, what gets another value goes over the other lists with the same
    /// priority. It starts from what is `seen` where it takes that from the programmer.
    fn retarget(
        &self,
        list: u64,
        target: &[Aim],
        (new_wins, seen): (bool, &BTreeMap<Key, u16>),
        vt: i64,
        time: impl Fn(&Key) -> FadeSettings + Sync,
    ) -> Result<Tracks, Error> {
        // Parts of both that go together, cut where the longer one is.
        const PART: usize = 1000;
        let all_aims = target;
        let held = &self.tracks.0;
        let cuts = match held.len() > target.len() {
            true => held.iter().step_by(PART).map(|h| &*h.key).collect(),
            false => target
                .iter()
                .step_by(PART)
                .map(|a| a.key)
                .collect::<Vec<_>>(),
        };
        let mut parts: Vec<(&[Held], &[Aim])> = Vec::new();
        let (mut held, mut target) = (&held[..], target);
        for cut in cuts.into_iter().skip(1) {
            let (first, rest) = held.split_at(held.partition_point(|h| *h.key < *cut));
            let (aims, others) = target.split_at(target.partition_point(|a| a.key < cut));
            parts.push((first, aims));
            (held, target) = (rest, others);
        }
        parts.push((held, target));
        let done: Vec<Result<Vec<Held>, Error>> = crew::split(&parts, 2, |parts| {
            let mut out = Vec::new();
            for (held, target) in parts {
                let aims = (*target, all_aims);
                self.retarget_part(&mut out, list, (held, aims), (new_wins, seen), vt, &time)?;
            }
            Ok(out)
        });
        let mut all = Vec::new();
        for part in done {
            let mut part = part?;
            match all.is_empty() {
                true => all = part,
                false => all.append(&mut part),
            }
        }
        Ok(Tracks(all))
    }

    /// `held` and `target` are for the same part of the rig, `all` is all of the
    /// target.
    fn retarget_part(
        &self,
        out: &mut Vec<Held>,
        list: u64,
        (held, (target, all)): (&[Held], (&[Aim], &[Aim])),
        (new_wins, seen): (bool, &BTreeMap<Key, u16>),
        vt: i64,
        time: impl Fn(&Key) -> FadeSettings,
    ) -> Result<(), Error> {
        let rank_for = |k: &Key| (self.priority_for(list, &k.1), self.count + 1);
        let mut target = target.iter().peekable();
        for old in held {
            let Held { key: k, place, .. } = old;
            let pile = &old.layers;
            while let Some(aim) = target.next_if(|a| *a.key < **k) {
                let rank = rank_for(aim.key);
                out.push(self.new_track(list, (aim, seen), Vec::new(), rank, vt, time(aim.key))?);
            }
            let aim = target.next_if(|a| *a.key == **k);
            // Mostly, nothing happens to it.
            if let ([only], Some(aim)) = (&pile[..], aim) {
                let same = only.list == list && only.track.target == aim.value;
                if same && !aim.set && !only.track.released {
                    out.push(old.clone());
                    continue;
                }
            }
            let keep = |layers| Held {
                key: k.clone(),
                place: *place,
                layers: Arc::new(layers),
            };
            let s = time(k);
            let rank = rank_for(k);
            // Over all those that have a lower one.
            let over = |layers: &[Layer]| layers.iter().take_while(|l| l.rank < rank).count();
            let mut layers = Vec::clone(pile);
            if is_offset(&k.1) {
                let to = aim.map(|a| (a.value, a.set));
                self.offset(&mut layers, k, (list, rank), (to, seen), vt, s)?;
                if !layers.is_empty() {
                    out.push(keep(layers));
                }
                continue;
            }
            let fits = |i: usize| self.pile(k, &pile[..=i], vt).held;
            // Those at the bottom that are done. One in between may still let
            // something through.
            while !layers.is_empty() && !fits(pile.len() - layers.len()) {
                layers.remove(0);
            }
            layers.retain(|l| !l.is_over(vt));
            if self.mix(list) != Mix::Latest && Mix::is_for(&k.1) {
                self.mixed(&mut layers, k, (list, rank), (aim, new_wins), vt, s)?;
                if !layers.is_empty() {
                    out.push(keep(layers));
                }
                continue;
            }
            let Some(i) = layers.iter().position(|l| l.list == list) else {
                match aim {
                    Some(aim) => {
                        out.push(self.new_track(list, (aim, seen), layers, rank, vt, s)?)
                    }
                    None if layers.is_empty() => {}
                    None => out.push(keep(layers)),
                }
                continue;
            };
            let t = layers[i].track.clone();
            let here = self.pile(k, &layers[..=i], vt);
            let form = (t.default, t.snap);
            let shared = layers.len() > 1;
            let to = over(&layers).max(i + 1) - 1;
            // From where it is, and as far as it covers now.
            let begin = Begin {
                from: here.own,
                cover: t.covers(vt),
                mine: t.mine(vt),
                base: here.under,
                shared,
            };
            let track = match aim {
                Some(&Aim { value: v, set, .. }) => {
                    let same = t.target == v && !(t.released && shared);
                    // The rank of one that was let go may be an old one.
                    let set = set || new_wins && t.target != v || t.released;
                    let seen = seen.get(k).copied().filter(|_| set);
                    if set && to > i {
                        self.lift_to((v, seen), k, &mut layers, (i, to), rank, vt, s)?;
                        out.push(keep(layers));
                        continue;
                    }
                    if set {
                        layers[i].rank = rank;
                    }
                    let mut begin = begin;
                    if let Some(seen) = seen {
                        begin.from = seen;
                        // The level has nothing to do with what the programmer had.
                        let near = |a: &str| self.tracks.get(&k.0, a);
                        if self.fader(&k.1, list, near).0 < FULL {
                            (begin.cover, begin.mine) = (0, 0);
                        }
                    }
                    match (same && seen.is_none(), t.released) {
                        (true, false) => t,
                        (true, true) => {
                            let new = Track::start(begin, v, vt, s, false, form)?;
                            Track {
                                released: false,
                                settled_us: t.settled_us.max(new.settled_us),
                                fades: Box::new((t.fades.0, new.fades.1, new.fades.2)),
                                ..t
                            }
                        }
                        _ => Track::start(begin, v, vt, s, false, form)?,
                    }
                }
                None if t.released => t,
                None if t.target == here.under && t.base == here.under => t.released(vt, s)?,
                // A step of an effect that stays on fades like a value.
                None if effects::split(&k.1).is_some_and(|(attribute, p)| {
                    let amount = (k.0.clone(), Param::Amount.of(attribute));
                    let next = all.binary_search_by(|a| a.key.cmp(&amount));
                    let stays = match next {
                        Ok(i) => all[i].value > 0,
                        Err(_) => self.is_on(&amount, Some(list)),
                    };
                    p != Param::Amount && !(p.is_goal() && stays)
                }) =>
                {
                    // Hold it until the amount has faded out. If that is let go
                    // too, a part may give it another time.
                    let attribute = effects::split(&k.1).map_or("", |(a, _)| a);
                    let amount = (k.0.clone(), Param::Amount.of(attribute));
                    let on = |l: &Layer| l.list == list && !l.track.released;
                    let held = self.tracks.get(&amount.0, &amount.1);
                    let goes = held.is_some_and(|p| p.iter().any(on))
                        && all.binary_search_by(|a| a.key.cmp(&amount)).is_err();
                    let s = if goes { time(&amount) } else { s };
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
            out.push(keep(layers));
        }
        for aim in target {
            out.push(self.new_track(
                list,
                (aim, seen),
                Vec::new(),
                rank_for(aim.key),
                vt,
                time(aim.key),
            )?);
        }
        Ok(())
    }

    /// Let `list`, which mixes, go to another value or let go of it. Its own value
    /// has nothing to do with what is under it, and only how much it covers fades in
    /// and out.
    fn mixed(
        &self,
        layers: &mut Vec<Layer>,
        k: &Key,
        (list, rank): (u64, (u8, u64)),
        (aim, new_wins): (Option<&Aim>, bool),
        vt: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let at = layers.iter().position(|l| l.list == list);
        let Some(aim) = aim else {
            if let Some(l) = at.map(|i| &mut layers[i]).filter(|l| !l.track.released) {
                let v = l.track.value(vt);
                let begin = Begin {
                    from: v,
                    cover: l.track.covers(vt),
                    mine: v,
                    base: l.track.default,
                    shared: true,
                };
                let s = FadeSettings {
                    up_us: s.down_us,
                    ..s
                };
                let form = (l.track.default, l.track.snap);
                l.track = Track::start(begin, v, vt, s, true, form)?;
            }
            return Ok(());
        };
        let old = at.map(|i| &layers[i]);
        let on = old.filter(|l| !l.track.released);
        let same = on.is_some_and(|l| l.track.target == aim.value);
        let mut set_at = rank.1;
        if let Some(l) = on.filter(|_| !aim.set && (same || !new_wins)) {
            set_at = l.set_at().1;
        }
        let (rank, mix) = rank_of(list, self.mix(list), (rank.0, set_at));
        let track = match old {
            Some(l) if same => l.track.clone(),
            _ => {
                let form = self.settable(&k.0, &k.1)?;
                let begin = Begin {
                    from: old.map_or(aim.value, |l| l.track.value(vt)),
                    cover: old.map_or(0, |l| l.track.covers(vt)),
                    mine: 0,
                    base: form.0,
                    shared: true,
                };
                Track::start(begin, aim.value, vt, s, false, form)?
            }
        };
        layers.retain(|l| l.list != list);
        let to = layers.iter().take_while(|l| l.rank < rank).count();
        let layer = Layer {
            list,
            rank,
            mix,
            track,
        };
        layers.insert(to, layer);
        Ok(())
    }

    /// Let `list` go to another offset, or let go of it. Each list has its own.
    fn offset(
        &self,
        layers: &mut Vec<Layer>,
        k: &Key,
        (list, rank): (u64, (u8, u64)),
        (aim, seen): (Option<(u16, bool)>, &BTreeMap<Key, u16>),
        vt: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        layers.retain(|l| !l.track.gone(vt));
        let to = aim.map(|(v, _)| v);
        let at = layers.iter().position(|l| l.list == list);
        let old = at.map(|i| &layers[i].track);
        let released = to.is_none();
        let same = match old {
            Some(t) => t.released == released && to.is_none_or(|v| v == t.target),
            None => released,
        };
        if same && !aim.is_some_and(|(_, set)| set) {
            return Ok(());
        }
        // All together it starts from what is seen.
        let extra = match seen.get(k).filter(|_| aim.is_some()) {
            Some(v) if layers.is_empty() => i64::from(*v) - i64::from(NO_OFFSET),
            Some(v) => i64::from(*v) - i64::from(self.pile(k, layers, vt).value),
            None => 0,
        };
        if same && extra == 0 {
            if let Some(i) = at {
                layers[i].rank = rank;
            }
            return Ok(());
        }
        let from = i64::from(old.map_or(NO_OFFSET, |t| t.value(vt))) + extra;
        let begin = Begin {
            from: from.clamp(0, i64::from(FULL)) as u16,
            cover: old.map_or(0, |t| t.covers(vt)),
            mine: 0,
            base: NO_OFFSET,
            shared: false,
        };
        let form = self.settable(&k.0, &k.1);
        let form = old.map_or(form, |t| Ok((t.default, t.snap)))?;
        let track = Track::start(begin, to.unwrap_or(NO_OFFSET), vt, s, released, form)?;
        let layer = Layer {
            list,
            rank,
            mix: None,
            track,
        };
        match at {
            Some(i) => layers[i] = layer,
            None => layers.push(layer),
        }
        Ok(())
    }

    /// Whether an effect is on by hand, or by a list other than `but`, and is not
    /// on its way out.
    fn is_on(&self, amount: &Key, but: Option<u64>) -> bool {
        let own = self.programmer.get(amount).filter(|own| !own.passed);
        let mut layers = self.tracks.get(&amount.0, &amount.1).into_iter().flatten();
        own.is_some_and(|own| own.value > 0)
            || layers.any(|l| but != Some(l.list) && !l.track.released && l.track.target > 0)
    }

    /// Whether an effect on this attribute is on, or can still be seen.
    fn runs(&self, unit: &str, attribute: &str, vt: i64) -> bool {
        let amount = (unit.to_string(), Param::Amount.of(attribute));
        let mut layers = self.tracks.get(&amount.0, &amount.1).into_iter().flatten();
        self.is_on(&amount, None) || layers.any(|l| l.track.value(vt) > 0)
    }

    /// Add a layer to `pile` for what `list` did not hold.
    fn new_track(
        &self,
        list: u64,
        (
            &Aim {
                key: k, value: v, ..
            },
            seen,
        ): (&Aim, &BTreeMap<Key, u16>),
        mut pile: Vec<Layer>,
        rank: (u8, u64),
        vt: i64,
        s: FadeSettings,
    ) -> Result<Held, Error> {
        let (default, snap) = self.settable(&k.0, &k.1)?;
        let place = Place::find(self.renderer.places(), &k.0, &k.1);
        let place = place.ok_or(Error::UnknownAttribute)?;
        if is_offset(&k.1) {
            self.offset(&mut pile, k, (list, rank), (Some((v, true)), seen), vt, s)?;
            return Ok(Held {
                key: Arc::new(k.clone()),
                place,
                layers: Arc::new(pile),
            });
        }
        if self.mix(list) != Mix::Latest && Mix::is_for(&k.1) {
            let aim = Aim {
                key: k,
                value: v,
                set: true,
            };
            self.mixed(&mut pile, k, (list, rank), (Some(&aim), true), vt, s)?;
            return Ok(Held {
                key: Arc::new(k.clone()),
                place,
                layers: Arc::new(pile),
            });
        }
        let shared = !pile.is_empty();
        let to = pile.iter().take_while(|l| l.rank < rank).count();
        let old = match to {
            0 => default,
            _ => self.pile(k, &pile[..to], vt).value,
        };
        // A new effect has its form and speed from the start of its fade. A step
        // that is new to one that runs fades in.
        let from = match effects::split(&k.1) {
            Some((attribute, p))
                if p != Param::Amount
                    && !shared
                    && !(p.is_goal() && self.runs(&k.0, attribute, vt)) =>
            {
                v
            }
            _ => seen.get(k).copied().unwrap_or(old),
        };
        let begin = Begin {
            from,
            cover: 0,
            mine: 0,
            base: old,
            shared,
        };
        let track = Track::start(begin, v, vt, s, false, (default, snap))?;
        let layer = Layer {
            list,
            rank,
            mix: None,
            track,
        };
        pile.insert(to, layer);
        let key = Arc::new(k.clone());
        let layers = Arc::new(pile);
        Ok(Held { key, place, layers })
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
        playing.complete_us = None;
        // The caller has already computed this difference without overflow.
        playing.started_us = now_us.checked_sub(offset);
        self.replace(tracks);
        self.count += 1;
    }
}
