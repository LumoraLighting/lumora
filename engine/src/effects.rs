//! Effects: attributes that move by themselves.
//!
//! An effect on `dimmer` is a set of values next to it: `dimmer.amount`,
//! `dimmer.to` and so on. They are recorded, tracked, faded and put in presets
//! like all other values, so cues need no knowledge of effects.
//!
//! * An effect moves between the value the attribute has without it and `to`.
//!   Pan and tilt instead move around that value, and `amount` is the whole
//!   width of the movement as a part of the range.
//! * `amount` is how much of the effect shows. It fades with the cue, and at 0
//!   the effect does not run.
//! * The position in the cycle is kept in [`Clocks`], so a new speed carries on
//!   from where the effect is instead of jumping.
//! * With `beats`, an effect follows the shared [`Beat`] instead of its own
//!   speed: one cycle takes that many beats, and effects with the same number
//!   are always together.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cells;
use crate::playback::Key;

const FULL: f64 = 65535.0;
/// Speeds are stored in hundredths of a cycle per minute.
pub const SPEED_UNIT: f64 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Param {
    Amount,
    To,
    Form,
    Speed,
    /// Where in the cycle this unit starts, of 65536.
    Phase,
    /// Beats for a cycle, in hundredths. 0 is no beat: `speed` is used.
    Beats,
    /// The part of the cycle that a step is on, of 65536.
    Width,
}

const PARAMS: [(Param, &str); 7] = [
    (Param::Amount, "amount"),
    (Param::To, "to"),
    (Param::Form, "form"),
    (Param::Speed, "speed"),
    (Param::Phase, "phase"),
    (Param::Beats, "beats"),
    (Param::Width, "width"),
];

impl Param {
    /// The name of this value for an attribute, such as `dimmer.speed`.
    pub fn of(self, attribute: &str) -> String {
        let name = PARAMS.iter().find(|(p, _)| *p == self).map_or("", |p| p.1);
        format!("{attribute}.{name}")
    }

    /// Whether a change of this value fades. The others change at once.
    pub fn fades(self) -> bool {
        matches!(self, Param::Amount | Param::To)
    }
}

/// `dimmer.speed` is the speed of `dimmer`; `dimmer` is no effect value.
pub fn split(name: &str) -> Option<(&str, Param)> {
    let (attribute, param) = name.rsplit_once('.')?;
    let found = PARAMS.iter().find(|(_, n)| *n == param)?;
    (!attribute.is_empty()).then_some((attribute, found.0))
}

/// Pan and tilt belong to each unit, and effects move around them.
pub fn is_position(attribute: &str) -> bool {
    let attribute = cells::split(attribute).map_or(attribute, |(a, _)| a);
    attribute == "pan" || attribute == "tilt"
}

/// Stored as a number in the show, so the order must not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Sine,
    Ramp,
    Step,
    /// A quarter ahead of `Sine`. Together they make a circle.
    Cosine,
}

impl Form {
    pub fn code(self) -> u16 {
        self as u16
    }

    /// An unknown form, from a newer version, is a sine.
    pub fn from_code(code: u16) -> Form {
        match code {
            1 => Form::Ramp,
            2 => Form::Step,
            3 => Form::Cosine,
            _ => Form::Sine,
        }
    }

    /// The part of the way to `to`, 0 to 1, at `phase` (0 to 1).
    fn at(self, phase: f64, width: f64) -> f64 {
        let turn = |p: f64| (1.0 - (p * std::f64::consts::TAU).cos()) / 2.0;
        match self {
            Form::Sine => turn(phase),
            Form::Cosine => turn(phase + 0.25),
            Form::Ramp => phase,
            Form::Step => f64::from(u8::from(phase < width)),
        }
    }
}

/// The tempo that effects can follow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Beat {
    /// Beats since the start, at `at_us`.
    position: f64,
    at_us: i64,
    /// Hundredths of a beat per minute, always above 0.
    tempo: u16,
    /// Still to be added, evenly over the next beat. Less than a beat, so time
    /// never runs backwards.
    correction: f64,
    /// How many beats earlier the count was until [`Beat::restart`].
    moved: f64,
}

pub const DEFAULT_TEMPO: u16 = 12_000;

impl Beat {
    pub fn new(tempo: u16) -> Beat {
        Beat {
            position: 0.0,
            at_us: 0,
            tempo: tempo.max(1),
            correction: 0.0,
            moved: 0.0,
        }
    }

    pub fn tempo(&self) -> u16 {
        self.tempo
    }

    /// Whole numbers are beats.
    pub fn position_at(&self, now_us: i64) -> f64 {
        let minutes = now_us.saturating_sub(self.at_us) as f64 / 60e6;
        let beats = minutes * f64::from(self.tempo) / SPEED_UNIT;
        self.position + beats + self.correction * beats.clamp(0.0, 1.0)
    }

    /// Another tempo from now on, without a jump.
    pub fn set_tempo(&mut self, tempo: u16, now_us: i64) {
        let old = *self;
        self.position = old.position_at(now_us);
        // Without its correction, the rest of it is what is left to add.
        let plain = Beat {
            correction: 0.0,
            ..old
        };
        let added = self.position - plain.position_at(now_us);
        self.correction = old.correction - added;
        self.at_us = now_us;
        self.tempo = tempo.max(1);
    }

    /// There is a beat now. The effects get there during the next beat.
    pub fn align(&mut self, now_us: i64) {
        self.position = self.position_at(now_us);
        self.at_us = now_us;
        self.correction = self.position.round() - self.position;
    }

    /// This is beat one: every cycle starts here.
    pub fn restart(&mut self, now_us: i64) {
        *self = Beat {
            at_us: now_us,
            moved: self.position_at(now_us),
            ..Beat::new(self.tempo)
        };
    }

    /// Where a cycle of so many beats is, in cycles. After a restart it gets to
    /// its new place during the first beat, by the shortest way.
    fn cycles_at(&self, now_us: i64, beats: f64) -> f64 {
        let position = self.position_at(now_us);
        let ahead = self.moved / beats;
        let left = 1.0 - position.clamp(0.0, 1.0);
        position / beats + (ahead - ahead.round()) * left
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Clock {
    /// Position in the cycle at `at_us`, 0 to 1.
    phase: f64,
    at_us: i64,
    speed: u16,
    beats: u16,
}

impl Clock {
    fn phase_at(&self, now_us: i64, beat: &Beat) -> f64 {
        if self.beats > 0 {
            let cycles = beat.cycles_at(now_us, f64::from(self.beats) / 100.0);
            return cycles.rem_euclid(1.0);
        }
        let minutes = now_us.saturating_sub(self.at_us) as f64 / 60e6;
        (self.phase + minutes * f64::from(self.speed) / SPEED_UNIT).rem_euclid(1.0)
    }
}

/// The running effects and where they are in their cycle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Clocks(#[serde(with = "crate::text::pairs")] BTreeMap<Key, Clock>);

impl Clocks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The values of the effects that are in some values.
#[derive(Debug, Clone, Default)]
pub struct Running(Vec<(Key, [u16; PARAMS.len()])>);

impl Running {
    /// The values of one effect must come after each other, as they do in a map.
    /// Returns false if `key` is not a value of an effect.
    pub fn take(&mut self, (unit, name): &Key, value: u16) -> bool {
        let Some((attribute, param)) = split(name) else {
            return false;
        };
        let last = self.0.last();
        if !last.is_some_and(|((u, a), _)| u == unit && a == attribute) {
            let key = (unit.clone(), attribute.to_string());
            self.0.push((key, [0; PARAMS.len()]));
        }
        if let Some((_, params)) = self.0.last_mut() {
            params[param as usize] = value;
        }
        true
    }

    /// Those that show.
    fn iter(&self) -> impl Iterator<Item = &(Key, [u16; PARAMS.len()])> {
        let shows = |(_, params): &&(Key, [u16; PARAMS.len()])| params[Param::Amount as usize] > 0;
        self.0.iter().filter(shows)
    }
}

impl Clocks {
    /// Start, stop and change the speed of effects. A new one falls in with an
    /// effect that already has its speed, first of all one on the same unit.
    pub fn update(&mut self, running: &Running, now_us: i64, beat: &Beat) {
        let mut next = BTreeMap::new();
        let mut new = Vec::new();
        for (key, params) in running.iter() {
            let speed = params[Param::Speed as usize];
            let beats = params[Param::Beats as usize];
            match self.0.get(key) {
                Some(old) => {
                    let phase = old.phase_at(now_us, beat);
                    let at_us = now_us;
                    next.insert(
                        key.clone(),
                        Clock {
                            phase,
                            at_us,
                            speed,
                            beats,
                        },
                    );
                }
                None => new.push((key.clone(), speed, beats)),
            }
        }
        if new.is_empty() {
            self.0 = next;
            return;
        }
        let old = next.clone();
        for (key, speed, beats) in new {
            let same = || old.iter().filter(|(_, c)| c.speed == speed && c.beats == 0);
            let found = same().find(|(k, _)| k.0 == key.0).or_else(|| same().next());
            let phase = found.map_or(0.0, |(_, c)| c.phase);
            let at_us = now_us;
            next.insert(
                key,
                Clock {
                    phase,
                    at_us,
                    speed,
                    beats,
                },
            );
        }
        self.0 = next;
    }

    /// Replace each value that has an effect. `values` has none of effects.
    /// `default` gives the value of an attribute that is not in `values`.
    pub fn apply(
        &self,
        mut values: BTreeMap<Key, u16>,
        running: &Running,
        now_us: i64,
        beat: &Beat,
        default: impl Fn(&Key) -> u16,
    ) -> BTreeMap<Key, u16> {
        let mut moved = Vec::new();
        for (key, params) in running.iter() {
            let value = |p: Param| f64::from(params[p as usize]);
            let part = |p| value(p) / FULL;
            let base = values.get(key).copied().unwrap_or_else(|| default(key));
            let clock = self.0.get(key).map_or(0.0, |c| c.phase_at(now_us, beat));
            let offset = value(Param::Phase) / 65536.0;
            let phase = (clock + offset).rem_euclid(1.0);
            let form = Form::from_code(params[Param::Form as usize]);
            let at = form.at(phase, value(Param::Width) / 65536.0);
            let base = f64::from(base);
            let way = if is_position(&key.1) {
                (at - 0.5) * FULL
            } else {
                at * (part(Param::To) * FULL - base)
            };
            let out = base + way * part(Param::Amount);
            moved.push((key.clone(), out.round().clamp(0.0, FULL) as u16));
        }
        values.extend(moved);
        values
    }
}
