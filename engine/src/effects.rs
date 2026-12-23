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

use std::collections::BTreeMap;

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
    /// The part of the cycle that a step is on, of 65536.
    Width,
}

const PARAMS: [(Param, &str); 6] = [
    (Param::Amount, "amount"),
    (Param::To, "to"),
    (Param::Form, "form"),
    (Param::Speed, "speed"),
    (Param::Phase, "phase"),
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

#[derive(Debug, Clone, Copy, PartialEq)]
struct Clock {
    /// Position in the cycle at `at_us`, 0 to 1.
    phase: f64,
    at_us: i64,
    speed: u16,
}

impl Clock {
    fn phase_at(&self, now_us: i64) -> f64 {
        let minutes = now_us.saturating_sub(self.at_us) as f64 / 60e6;
        (self.phase + minutes * f64::from(self.speed) / SPEED_UNIT).rem_euclid(1.0)
    }
}

/// The running effects and where they are in their cycle.
#[derive(Debug, Clone, Default)]
pub struct Clocks(BTreeMap<Key, Clock>);

fn value(values: &BTreeMap<Key, u16>, (unit, attribute): &Key, param: Param) -> u16 {
    let key = (unit.clone(), param.of(attribute));
    values.get(&key).copied().unwrap_or(0)
}

/// The attributes with an effect that shows.
fn running(values: &BTreeMap<Key, u16>) -> impl Iterator<Item = Key> + '_ {
    values.iter().filter(|(_, &v)| v > 0).filter_map(|(k, _)| {
        let (attribute, param) = split(&k.1)?;
        (param == Param::Amount).then(|| (k.0.clone(), attribute.to_string()))
    })
}

impl Clocks {
    /// Start, stop and change the speed of effects. A new one falls in with an
    /// effect that already has its speed, first of all one on the same unit.
    pub fn update(&mut self, values: &BTreeMap<Key, u16>, now_us: i64) {
        let mut next = BTreeMap::new();
        let mut new = Vec::new();
        for key in running(values) {
            let speed = value(values, &key, Param::Speed);
            match self.0.get(&key) {
                Some(old) => {
                    let phase = old.phase_at(now_us);
                    let at_us = now_us;
                    next.insert(
                        key,
                        Clock {
                            phase,
                            at_us,
                            speed,
                        },
                    );
                }
                None => new.push((key, speed)),
            }
        }
        let old = next.clone();
        for (key, speed) in new {
            let same = || old.iter().filter(|(_, c)| c.speed == speed);
            let found = same().find(|(k, _)| k.0 == key.0).or_else(|| same().next());
            let phase = found.map_or(0.0, |(_, c)| c.phase);
            let at_us = now_us;
            next.insert(
                key,
                Clock {
                    phase,
                    at_us,
                    speed,
                },
            );
        }
        self.0 = next;
    }

    /// Replace each value that has an effect, and remove the effect values.
    /// `default` gives the value of an attribute that is not in `values`.
    pub fn apply(
        &self,
        mut values: BTreeMap<Key, u16>,
        now_us: i64,
        default: impl Fn(&Key) -> u16,
    ) -> BTreeMap<Key, u16> {
        let mut moved = Vec::new();
        for key in running(&values) {
            let part = |p| f64::from(value(&values, &key, p)) / FULL;
            let base = values.get(&key).copied().unwrap_or_else(|| default(&key));
            let clock = self.0.get(&key).map_or(0.0, |c| c.phase_at(now_us));
            let offset = f64::from(value(&values, &key, Param::Phase)) / 65536.0;
            let phase = (clock + offset).rem_euclid(1.0);
            let form = Form::from_code(value(&values, &key, Param::Form));
            let at = form.at(
                phase,
                f64::from(value(&values, &key, Param::Width)) / 65536.0,
            );
            let base = f64::from(base);
            let way = if is_position(&key.1) {
                (at - 0.5) * FULL
            } else {
                at * (part(Param::To) * FULL - base)
            };
            let out = base + way * part(Param::Amount);
            moved.push((key, out.round().clamp(0.0, FULL) as u16));
        }
        values.retain(|k, _| split(&k.1).is_none());
        values.extend(moved);
        values
    }
}
