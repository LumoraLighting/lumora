//! Cue playback with fades. Runs one cue list and produces DMX frames.
//!
//! Built from [`CueList`], [`Fade`] and [`Renderer`]; nothing is
//! reimplemented here. Time is always an argument in microseconds and no clock
//! is read. Reading values never changes what later commands or reads return.
//!
//! * Every command (`go`, `back`, `goto`, `pause`, `resume`, `release`) takes
//!   the current time and, where it starts a fade, [`FadeSettings`]. A command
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
//! * Values such as `dimmer.speed` describe an effect, see [`crate::effects`].
//!   Only attributes that fade can have one. `amount` and `to` fade with the
//!   cue. The others change at once, or after `amount` has faded out when the
//!   effect is released, so an effect keeps its movement while it fades.
//!   Pausing holds effects too.
//! * The master and blackout come last. They scale `dimmer` on every fixture
//!   that has one, whatever cues, effects and the programmer say, and they work
//!   while paused. No stored value changes.

use std::collections::BTreeMap;
use std::fmt;

use crate::cues::{self, CueList};
use crate::effects::{self, Beat, Clocks, Param, DEFAULT_TEMPO};
pub use crate::fade::FadeSettings;
use crate::fade::{self, Fade};
use crate::merge;
use crate::profile::{self, Frame, Renderer, Transition, Values, DIMMER};

pub type Key = (String, String);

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

/// Playback state at a given time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub current: Option<String>,
    /// Some attribute has not reached its target (also true while paused).
    pub fading: bool,
    pub paused: bool,
}

#[derive(Debug, Clone)]
struct Track {
    fade: Fade,
    /// Target value of the fade.
    target: u16,
    /// Virtual time at which the fade is complete.
    end_us: i128,
    /// Fading to (and then removed at) the profile default.
    released: bool,
    default: u16,
    /// Goes straight to the target after the delay.
    snap: bool,
}

impl Track {
    fn start(
        from: u16,
        to: u16,
        vt: i64,
        s: FadeSettings,
        released: bool,
        (default, snap): (u16, bool),
    ) -> Result<Track, Error> {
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
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => i128::from(s.delay_us) + i128::from(s.up_us),
            std::cmp::Ordering::Less => i128::from(s.delay_us) + i128::from(s.down_us),
        };
        Ok(Track {
            fade,
            target: to,
            end_us: i128::from(vt) + span,
            released,
            default,
            snap,
        })
    }

    fn value(&self, vt: i64) -> u16 {
        self.fade.value_at(vt)
    }

    /// A released track that has arrived at its default is removed.
    fn gone(&self, vt: i64) -> bool {
        self.released && self.value(vt) == self.default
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
    current: Option<String>,
    /// Virtual time at which the last fade command was given.
    started_us: Option<i64>,
    tracks: BTreeMap<Key, Track>,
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
            current: None,
            started_us: None,
            tracks: BTreeMap::new(),
            last_us: None,
            offset_us: 0,
            paused_at: None,
            clocks: Clocks::default(),
            beat: Beat::new(DEFAULT_TEMPO),
            master: u16::MAX,
            blackout: false,
        }
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// Go on with another patch. Values that it has no place for are gone. Call
    /// [`Playback::refresh`] with cues that fit it.
    pub fn set_renderer(&mut self, renderer: Renderer) {
        self.renderer = renderer;
        let mut tracks = std::mem::take(&mut self.tracks);
        tracks.retain(|k, t| match self.settable(&k.0, &k.1) {
            // One on its way to the default of another type never gets there.
            Ok((default, _)) if t.released && default != t.default => false,
            Ok(new) => {
                (t.default, t.snap) = new;
                true
            }
            Err(_) => false,
        });
        self.tracks = tracks;
        self.clear_programmer(None, None);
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

    pub fn current_cue(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn status(&self, now_us: i64) -> Result<Status, Error> {
        let vt = self.virtual_time(now_us)?;
        Ok(Status {
            current: self.current.clone(),
            fading: self
                .tracks
                .values()
                .any(|t| i128::from(vt) < t.end_us && !t.gone(vt)),
            paused: self.is_paused(),
        })
    }

    /// [`Playback::values_at`] without the values that describe effects, and with
    /// the programmer.
    pub fn plain_values_at(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        let plain = |k: &Key| effects::split(&k.1).is_none();
        let tracks = self.tracks.iter().filter(|(k, t)| plain(k) && !t.gone(vt));
        let programmer = self.programmer.iter().filter(|(k, _)| plain(k));
        let tracks = tracks.map(|(k, t)| (k.clone(), t.value(vt)));
        Ok(tracks
            .chain(programmer.map(|(k, &v)| (k.clone(), v)))
            .collect())
    }

    /// Playback values at `now_us` (programmer values excluded). Released
    /// attributes that reached their default are absent.
    pub fn values_at(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        Ok(self
            .tracks
            .iter()
            .filter(|(_, t)| !t.gone(vt))
            .map(|(k, t)| (k.clone(), t.value(vt)))
            .collect())
    }

    /// Where the effects of the cues are going: `amount`, `speed` and so on,
    /// without those that are on their way out.
    pub fn effect_targets(&self) -> BTreeMap<Key, u16> {
        let tracks = self.tracks.iter().filter(|(_, t)| !t.released);
        tracks
            .filter(|(k, _)| effects::split(&k.1).is_some())
            .map(|(k, t)| (k.clone(), t.target))
            .collect()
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
        values: BTreeMap<Key, u16>,
        now_us: i64,
    ) -> Result<BTreeMap<Key, u16>, Error> {
        let vt = self.virtual_time(now_us)?;
        let default = |k: &Key| {
            let default = self.renderer.default_of(&k.0, &k.1);
            default.and_then(|d| u16::try_from(d).ok()).unwrap_or(0)
        };
        let mut out = self.clocks.apply(values, vt, &self.beat, default);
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
        let mut merged = self.values_at(now_us)?;
        let programmer = self.programmer.iter();
        merged.extend(programmer.map(|(k, &v)| (k.clone(), v)));
        let vt = self.virtual_time(now_us)?;
        self.clocks.update(&merged, vt, &self.beat);
        let mut out = Values::new();
        for ((fixture, attribute), v) in self.output(merged, now_us)? {
            out.entry(fixture)
                .or_default()
                .insert(attribute, u64::from(v));
        }
        Ok(out)
    }

    /// The cue that `go` would start (the first one when none is current).
    pub fn next_cue(&self, cues: &CueList) -> Result<String, Error> {
        let order = cues.order();
        let i = match &self.current {
            None if order.is_empty() => return Err(Error::EmptyList),
            None => 0,
            Some(c) => 1 + position(&order, c)?,
        };
        order.get(i).cloned().ok_or(Error::EndOfList)
    }

    /// The cue that `back` would start.
    pub fn previous_cue(&self, cues: &CueList) -> Result<String, Error> {
        let order = cues.order();
        let i = position(&order, self.current.as_ref().ok_or(Error::NoCurrentCue)?)?;
        let i = i.checked_sub(1).ok_or(Error::StartOfList)?;
        order.get(i).cloned().ok_or(Error::StartOfList)
    }

    /// Time since the current cue was started, not counting pauses.
    pub fn cue_elapsed_us(&self, now_us: i64) -> Result<Option<i64>, Error> {
        let vt = self.virtual_time(now_us)?;
        match (&self.current, self.started_us) {
            (Some(_), Some(t)) => vt.checked_sub(t).map(Some).ok_or(Error::TimeOverflow),
            _ => Ok(None),
        }
    }

    /// Go to the next cue.
    pub fn go(&mut self, cues: &CueList, now_us: i64, s: FadeSettings) -> Result<(), Error> {
        let next = self.next_cue(cues)?;
        self.start(cues, &next, now_us, s)
    }

    /// Go to the previous cue.
    pub fn back(&mut self, cues: &CueList, now_us: i64, s: FadeSettings) -> Result<(), Error> {
        let previous = self.previous_cue(cues)?;
        self.start(cues, &previous, now_us, s)
    }

    /// Go to a cue by ID. The end state equals stepping there.
    pub fn goto(
        &mut self,
        cues: &CueList,
        cue_id: &str,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        self.start(cues, cue_id, now_us, s)
    }

    /// Fade everything out to profile defaults; no cue is current afterwards.
    pub fn release(&mut self, now_us: i64, s: FadeSettings) -> Result<(), Error> {
        let offset = self.resumed_offset(now_us)?;
        let vt = now_us.checked_sub(offset).ok_or(Error::TimeOverflow)?;
        let tracks = self.retarget(&cues::State::new(), vt, s)?;
        self.commit(now_us, offset, None, tracks);
        Ok(())
    }

    /// Take edits of the cue list into the current cue at once, without a
    /// fade. Running fades with the same target, a pause and the cue's start
    /// time are kept. Does nothing when no cue is current; if the current cue
    /// is gone, it fails and all values stay.
    pub fn refresh(&mut self, cues: &CueList, now_us: i64) -> Result<(), Error> {
        let vt = self.virtual_time(now_us)?;
        let Some(id) = &self.current else {
            return Ok(());
        };
        let at_once = FadeSettings {
            delay_us: 0,
            up_us: 0,
            down_us: 0,
            curve: fade::Curve::Linear,
        };
        self.tracks = self.retarget(&cues.state_at(id)?, vt, at_once)?;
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
        cues: &CueList,
        cue_id: &str,
        now_us: i64,
        s: FadeSettings,
    ) -> Result<(), Error> {
        let offset = self.resumed_offset(now_us)?;
        let vt = now_us.checked_sub(offset).ok_or(Error::TimeOverflow)?;
        let target = cues.state_at(cue_id)?;
        let tracks = self.retarget(&target, vt, s)?;
        self.commit(now_us, offset, Some(cue_id.to_string()), tracks);
        Ok(())
    }

    /// New tracks for `target` at virtual time `vt`. Does not change `self`.
    fn retarget(
        &self,
        target: &cues::State,
        vt: i64,
        s: FadeSettings,
    ) -> Result<BTreeMap<Key, Track>, Error> {
        let mut out = BTreeMap::new();
        for (k, t) in &self.tracks {
            if t.gone(vt) {
                continue;
            }
            let now = t.value(vt);
            let track = match target.get(k) {
                Some(&(v, _)) if t.target == v => Track {
                    released: false,
                    ..t.clone()
                },
                Some(&(v, _)) => Track::start(now, v, vt, s, false, (t.default, t.snap))?,
                None if t.target == t.default => Track {
                    released: true,
                    ..t.clone()
                },
                None if effects::split(&k.1).is_some_and(|(_, p)| p != Param::Amount) => {
                    // Hold it until the amount has faded out.
                    let s = FadeSettings {
                        delay_us: s.delay_us.saturating_add(s.down_us),
                        up_us: 0,
                        down_us: 0,
                        ..s
                    };
                    Track::start(now, t.default, vt, s, true, (t.default, t.snap))?
                }
                None => Track::start(now, t.default, vt, s, true, (t.default, t.snap))?,
            };
            out.insert(k.clone(), track);
        }
        for (k, &(v, _)) in target {
            if out.contains_key(k) {
                continue;
            }
            let (default, snap) = self.settable(&k.0, &k.1)?;
            // A new effect has its form and speed from the start of its fade.
            let from = match effects::split(&k.1) {
                Some((_, p)) if p != Param::Amount => v,
                _ => default,
            };
            out.insert(
                k.clone(),
                Track::start(from, v, vt, s, false, (default, snap))?,
            );
        }
        Ok(out)
    }

    fn commit(
        &mut self,
        now_us: i64,
        offset: i64,
        current: Option<String>,
        tracks: BTreeMap<Key, Track>,
    ) {
        self.last_us = Some(now_us);
        self.offset_us = offset;
        self.paused_at = None;
        self.current = current;
        // The caller has already computed this difference without overflow.
        self.started_us = now_us.checked_sub(offset);
        self.tracks = tracks;
    }
}
