//! Library effects: effects that are made once, and that any number of units
//! play by their number.
//!
//! The desk sends all of them as [`crate::wire::Edit::library`], as it does the
//! masters. A unit plays one with `dimmer.effect`, its number, and
//! [`crate::effects::Form::Library`]. These are effect values like the others, so
//! cues store and fade them:
//!
//! * `amount` is the size, from nothing to all the way to the levels.
//! * `speed` is the rate, where 10000 is 100 %. At 0 the effect stands still.
//! * `phase` is the place of the unit in the order, from 0, and `steps` how many
//!   places there are. Before its first turn a unit is where it would be without
//!   the effect.
//! * `beats` and `master` go before those of the effect. On the beat the rate
//!   does not count.
//!
//! An effect that is not there moves nothing, and nor does one on an attribute
//! that it has nothing for, or on one that snaps.
//!
//! # Absolute
//!
//! Actions follow each other. Each fades from where the light is to its levels,
//! and the next one starts after [`Action::duration_us`], whether the fade is
//! done or not. An attribute without a level in an action goes on as it was
//! until the next action that has one. The cycle time or the beats are for all
//! actions together, which are stretched to fit.
//!
//! The first turn starts where the light is without the effect, or where
//! another library effect had it when the unit goes over to this one. That
//! starts it anew, while a new version of the same number goes on. On the beat,
//! the place in the cycle is that of the beat all the same. Where the light
//! is later is worked out from the turn and the place in the cycle, so nothing
//! else has to be kept.
//!
//! # Step
//!
//! [`Steps`] follow each other, and the cycle is all their step times, which the
//! cycle time or the beats stretch together with the in, dwell and decay times.
//! A unit of a step fades from where the light is to the on-state, stays there
//! for the dwell and fades to the off-state. Of the steps that a unit is in, the
//! one that started last counts, also after the cycle has ended. An attribute
//! with a level in neither state of a step is not touched by that step. Without
//! a level in one of the two states it goes on as it was in that one. With
//! `build`, the dwell is until the end of the cycle. With a run that ends, a
//! unit that is still on finishes its fade, and then has the background.
//!
//! The order is that of the steps, each with its own times. [`Grouping`], [`Trail`]
//! and the places of the units do not count.
//!
//! # Relative
//!
//! [`Relative`] adds a movement along a [`Shape`] to what is under the effect,
//! kept within the range. A unit does not move before its first pass, and one
//! that waits for its next pass, or for its turn with solo, stays where the
//! shape ends. No pass is cut off, as that would make the light jump: with an
//! order that changes, one that has less than a cycle goes faster, and one that
//! has less than half a cycle is left out. It does not use where another effect
//! had the light.
//!
//! # Random
//!
//! As the Random generator of grandMA3: each attribute has a [`Channel`] with a
//! cycle of its own, which counts in place of that of the effect. The rate,
//! `beats`, `master` and `speedby` of a unit work on it as on any cycle. In each
//! cycle a unit goes up from low to high during the attack, stays there for the
//! ratio, goes down during the decay and stays low for the rest. A ratio that
//! does not fit beside attack and decay is cut.
//!
//! The variances are in percent, and their numbers are those of
//! [`crate::effects::random`] for the seed, the group of the unit and the name
//! of the channel:
//!
//! * Speed: each group has a rate of its own, up to 1 + variance times as fast
//!   or as slow. On the beat it does nothing.
//! * Phase: a cycle starts up to half the variance of a cycle later. One that
//!   has less than a cycle until the next one starts goes faster, at most twice
//!   as fast, and one that has more stays low.
//! * Low and high: up to the variance of the way to the other one. High is never
//!   below the low before or after it. The low that a cycle goes down to is the
//!   one that the next cycle starts from.
//! * Ratio: up to the variance of the ratio more or less.
//!
//! The effect acts from its start: a unit that waits for its first cycle is at
//! its first low. It does not use where another effect had the light.
//!
//! [`Run`], the seed and [`Grouping`] count: the units of a group move alike.
//! The [`Order`] and [`Trail`] do not: the phase and its variance say when a
//! unit starts. A run of so many cycles counts those of each channel and group.
//!
//! A change of a channel counts at once, so the light can jump then, but a new
//! cycle time goes on from the same place.
//!
//! # Key frames
//!
//! Each [`Frame`] starts at its part of the round and has its own time until the
//! next one starts, or the round ends. It fades from where the frame before left
//! the light to its levels during its part of that time, along its curve, and
//! then holds. The frame before the first is the last. An attribute without a
//! level in a frame stays as it was. The size of a frame is how far it goes from
//! what is under the effect to its levels.
//!
//! The rest is as for absolute effects, also that the first turn starts where
//! the light is.
//!
//! [`Layer`]s run at once, each with its frames and its own cycle, offset and
//! rounds. A round is a turn. Of the layers that have a level for an attribute
//! of a unit, the last one has it, also when it has ended: then nothing is held,
//! and the light is as it is without the effect. A [`Run`] of the effect counts
//! for all layers, and of its cycles and the rounds of a layer the fewer do.
//! With rounds on one layer, the whole effect starts at its beginning and does
//! not fall in with others, as with a [`Run`] that ends, so that its layers are
//! in step on the beat too.
//!
//! [`Keys::overlap`] says how the groups share the time of a frame, until the
//! next one starts. At 100 % each has all of it. At 0 % they have a part each,
//! one after the other in the [`Order`], so a frame is done for one group before
//! it starts for the next. In between the parts overlap. A group holds what it
//! had until its part, and fades for the fade of the frame of that part. This is
//! on top of [`Trail`]. With [`Trail::Solo`] a group is alone, with all the time.
//!
//! # Order, run, grouping and trail
//!//!
//! [`Grouping`] puts the places into groups, and [`Trail`] says how far each
//! group is behind the one before it in the [`Order`]. A cycle of the order
//! starts with the first turn of the effect.
//!
//! With [`Order::Bounce`] and [`Order::Random`] a group is not always as far
//! behind. It starts the effect when its place in the new order says so, from
//! where the light is. One that has more than a cycle until then waits where
//! the effect ended, and one that has less does not get to the end of it, as
//! with a step time shorter than the fade. So the light only jumps where the
//! effect does. If the last group of an order is a whole cycle or more behind
//! the first, an order lasts as many whole cycles as it takes for all groups to
//! start, and a group goes through the effect every cycle until it starts in
//! the next one. A run of so many cycles then has the passes that start within
//! that many cycles of the group's first.
//!
//! Where a light is in such an order is worked out from the passes before, back
//! to the last one that left nothing of where it started from, and at most
//! [`LOOK_BACK`] of them. Only fades that are several times longer than their
//! action are not done by then, and can show a small step.
//!
//! With [`Trail::Solo`] an order lasts one cycle for each group. Only the group
//! whose cycle it is has the effect, and after it the background again.
//!
//! A [`Run`] that ends starts at the beginning, on the beat too, and does not
//! fall in with others. [`Run::Cycles`] is so many turns of each group, which
//! one that is behind ends later. With solo it is so many orders. [`Run::Time`]
//! ends for all at once. A run starts again when the effect does.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::cells;
use crate::cues::MAX_TIME_US;
use crate::effects::{random, random_place, SPEED_MASTERS};
use crate::fade::{fade_value, Curve, MAX_VALUE};

pub const MAX_EFFECTS: usize = 1000;
pub const MIN_ACTIONS: usize = 2;
pub const MAX_ACTIONS: usize = 50;
/// The most frames of a [`Layer`], which has at least 1.
pub const MAX_FRAMES: usize = MAX_ACTIONS;
/// The most layers of [`Kind::Frames`], which has at least 1.
pub const MAX_LAYERS: usize = 8;
/// 1 in the start and fade of a [`Frame`].
pub const FRAME_ONE: u16 = 10000;
/// The most steps of [`Kind::Step`], which has at least 1.
pub const MAX_STEPS: usize = 100;
pub const MIN_POINTS: usize = 2;
pub const MAX_POINTS: usize = 64;
/// 1 in the x and y of a [`Point`].
pub const POINT_ONE: i16 = 10000;
/// The scale of a new [`Relative`] effect, 25 % of the range.
pub const NEW_SCALE: u16 = 16384;
/// Attributes with a level in one action.
pub const MAX_LEVELS: usize = 64;
/// Levels for single units, and units of steps, in all effects together.
pub const MAX_UNIT_LEVELS: usize = 500_000;
/// Bytes in the name of an attribute or a unit.
pub const MAX_NAME: usize = 200;
/// The longest cycle: all actions as long as can be, with fade and dwell.
pub const MAX_CYCLE_US: i64 = 2 * MAX_TIME_US * MAX_ACTIONS as i64;
/// Seeds are from 1 to this.
pub const MAX_SEED: u16 = 9999;
/// The most cycles that a run can be, apart from [`Run::On`].
pub const MAX_CYCLES: u16 = 9999;
/// The longest [`Trail::Percent`].
pub const MAX_TRAIL: u16 = 200;
/// How many passes through an effect say where the light is, with an order that
/// is not the same in each cycle.
pub const LOOK_BACK: usize = 32;

/// The effects by their numbers, from 1. A number is never used again.
pub type Library = BTreeMap<u16, Effect>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    pub cycle: Cycle,
    /// For what is random, see [`crate::effects::random_place`].
    pub seed: Seed,
    #[serde(default)]
    pub order: Order,
    #[serde(default)]
    pub run: Run,
    /// Not for steps, nor is `trail`.
    #[serde(default)]
    pub grouping: Grouping,
    #[serde(default)]
    pub trail: Trail,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seed {
    /// From 1 to [`MAX_SEED`].
    Number(u16),
    /// Another one at each start, made from the time of the command that starts
    /// it. Units that it starts share it, whatever their delays.
    New,
}

/// The order that the groups go in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Forward,
    Reverse,
    /// One cycle forward, one back.
    Bounce,
    /// Another one in each cycle.
    Random,
}

/// How long the effect runs. Then it leaves the background.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Run {
    #[default]
    On,
    /// From its start, at any rate. At most 24 hours.
    Time(i64),
    /// From 1 to [`MAX_CYCLES`].
    Cycles(u16),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Grouping {
    /// Each place is a group.
    #[default]
    Spread,
    /// So many groups, at least 1: the places `i`, `i + g`, `i + 2g` and so on
    /// go together.
    Of(u16),
}

/// How far each group is behind the one before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trail {
    /// The cycle divided by the number of groups.
    #[default]
    Even,
    /// Of the cycle, 0 to [`MAX_TRAIL`].
    Percent(u16),
    /// One group goes through the whole effect, then the next.
    Solo,
}

/// How long one turn takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cycle {
    /// At a rate of 100 %.
    Time(i64),
    /// So many beats, in hundredths, of a speed master.
    Beats { beats: u16, master: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Absolute(Vec<Action>),
    Step(Steps),
    Relative(Relative),
    /// By attribute, 1 to [`MAX_LEVELS`]. `dimmer` is also for the dimmers of
    /// cells.
    Random(BTreeMap<String, Channel>),
    /// Key frames.
    Frames(Keys),
}

/// The key frames of [`Kind::Frames`]. One layer that has nothing of its own,
/// with all overlap, is written as its frames alone, which is also how it was
/// before there were layers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(into = "Written")]
pub struct Keys {
    /// 1 to [`MAX_LAYERS`]. A later one goes before an earlier one.
    pub layers: Vec<Layer>,
    /// 0 to 100 %.
    pub overlap: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// 1 to [`MAX_FRAMES`].
    pub frames: Vec<Frame>,
    /// How long a round takes, if not as the cycle of the effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Cycle>,
    /// How much later each round starts, 0 to 360 degrees of it.
    #[serde(default)]
    pub offset: u16,
    /// How many rounds it runs, at most [`MAX_CYCLES`]. 0 is without end.
    #[serde(default)]
    pub rounds: u16,
}

impl From<Vec<Frame>> for Keys {
    /// One layer.
    fn from(frames: Vec<Frame>) -> Keys {
        let layer = Layer {
            frames,
            ..Layer::default()
        };
        Keys {
            layers: vec![layer],
            overlap: 100,
        }
    }
}

impl Keys {
    /// Those of all layers, one layer after the other.
    pub fn frames(&self) -> impl Iterator<Item = &Frame> {
        self.layers.iter().flat_map(|l| &l.frames)
    }

    /// As [`Keys::frames`].
    pub fn frames_mut(&mut self) -> impl Iterator<Item = &mut Frame> {
        self.layers.iter_mut().flat_map(|l| &mut l.frames)
    }
}

/// [`Keys`] as they are written.
#[derive(Serialize)]
#[serde(untagged)]
enum Written {
    Frames(Vec<Frame>),
    Layers(Layered),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layered {
    layers: Vec<Layer>,
    overlap: u8,
}

/// By hand, so that the error says what is wrong in the frames or the layers,
/// which an untagged enum does not.
impl<'de> Deserialize<'de> for Keys {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Keys, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Keys;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list of frames, or layers with overlap")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Keys, A::Error> {
                let frames: Vec<Frame> = Vec::deserialize(SeqAccessDeserializer::new(seq))?;
                Ok(frames.into())
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Keys, A::Error> {
                let read = Layered::deserialize(MapAccessDeserializer::new(map))?;
                let Layered { layers, overlap } = read;
                Ok(Keys { layers, overlap })
            }
        }
        d.deserialize_any(Read)
    }
}

impl From<Keys> for Written {
    fn from(
        Keys {
            mut layers,
            overlap,
        }: Keys,
    ) -> Written {
        let plain = |l: &Layer| l.cycle.is_none() && l.offset == 0 && l.rounds == 0;
        match overlap == 100 && layers.len() == 1 && plain(&layers[0]) {
            true => Written::Frames(layers.swap_remove(0).frames),
            false => Written::Layers(Layered { layers, overlap }),
        }
    }
}

/// One of a [`Layer`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    /// The part of the round, of [`FRAME_ONE`], that it starts at. The first
    /// is at 0 and they go upwards.
    pub start: u16,
    /// The part of its own time, of [`FRAME_ONE`], that it fades for.
    pub fade: u16,
    pub curve: Curve,
    /// From 0 to 100 %.
    pub size: u8,
    /// As [`Action::levels`].
    pub levels: BTreeMap<String, Level>,
}

/// How one attribute moves in [`Kind::Random`]. Variances, `ratio`, `attack` and
/// `decay` are from 0 to 100 %, the last three of a cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub cycle: Cycle,
    pub speed_variance: u8,
    /// How much later each cycle starts, 0 to 360 degrees of it.
    pub phase: u16,
    pub phase_variance: u8,
    /// Whether `low` and `high` are movements from the background, in place of
    /// values.
    pub moves: bool,
    /// Not above `high`. A value is from 0 to 65535, a movement from -65535 to
    /// 65535 and kept within the range.
    pub low: i32,
    /// Only upwards.
    pub low_variance: u8,
    pub high: i32,
    /// Only downwards.
    pub high_variance: u8,
    pub ratio: u8,
    pub ratio_variance: u8,
    /// Not more than 100 % with `decay`.
    pub attack: u8,
    pub decay: u8,
}

/// The numbers of a channel, for [`random`]. Like it, they must not change.
const RATE: u32 = 0;
const DELAY: u32 = 1;
const LOW: u32 = 2;
const HIGH: u32 = 3;
const RATIO: u32 = 4;

impl Channel {
    /// Where the light is for this group, with `base` under the effect, in a run
    /// of `cycles`. None when that is over.
    fn level(
        &self,
        (seed, group, name): (u64, u32, &str),
        now: Now,
        cycles: u64,
        base: f64,
    ) -> Option<f64> {
        // FNV-1a, so that each channel has numbers of its own.
        let name = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        let draw = |turn, what| {
            let purpose = name.wrapping_mul(8).wrapping_add(what);
            random(seed, turn, group, purpose)
        };
        let part = |percent: u8| f64::from(percent) / 100.0;
        let rate = match now.beats {
            true => 1.0,
            false => {
                let by = part(self.speed_variance) * (2.0 * draw(0, RATE) - 1.0);
                if by < 0.0 {
                    1.0 / (1.0 - by)
                } else {
                    1.0 + by
                }
            }
        };
        let delay = |k| part(self.phase_variance) * draw(k, DELAY) / 2.0;
        let (low, high) = (f64::from(self.low), f64::from(self.high));
        let low_of = |k| low + part(self.low_variance) * draw(k, LOW) * (high - low);
        let value = |v: f64| {
            let under = if self.moves { base } else { 0.0 };
            Some((under + v).clamp(0.0, f64::from(u16::MAX)))
        };
        // Cycles of this group since the first one could start.
        let turns = now.turns.saturating_add(now.lead) as f64;
        let phase = f64::from(self.phase) / 360.0;
        let at = (turns + now.phase) * rate - phase + 1e-9;
        let whole = at.floor();
        let found = match at >= 0.0 {
            true => {
                let k = whole as u64;
                match at - whole < delay(k) {
                    true => k.checked_sub(1),
                    false => Some(k),
                }
            }
            false => None,
        };
        let Some(found) = found else {
            return value(low_of(0));
        };
        // The last cycle of a run is a whole one.
        let k = found.min(cycles - 1);
        let next = k.saturating_add(1);
        let last = next >= cycles;
        let into = at - (k as f64 + delay(k));
        if last && into >= 1.0 {
            return None;
        }
        let length = match last {
            true => 1.0,
            false => (1.0 + delay(next) - delay(k)).min(1.0),
        };
        let gone = 100.0 * (into / length).min(1.0);
        let (from, to) = (low_of(k), low_of(next));
        let top = high - part(self.high_variance) * draw(k, HIGH) * (high - from.max(to));
        let attack = f64::from(self.attack);
        let decay = f64::from(self.decay);
        let vary = part(self.ratio_variance) * (2.0 * draw(k, RATIO) - 1.0);
        let ratio = f64::from(self.ratio) * (1.0 + vary);
        let down = attack + ratio.min(100.0 - attack - decay).max(0.0);
        value(if gone < attack {
            from + (top - from) * gone / attack
        } else if gone < down {
            top
        } else if gone < down + decay {
            top + (to - top) * (gone - down) / decay
        } else {
            to
        })
    }
}

/// The channel of an attribute, or of its plain one if it is in a cell, and the
/// name that it has.
fn channel_of<'a>(
    channels: &'a BTreeMap<String, Channel>,
    attribute: &str,
) -> Option<(&'a String, &'a Channel)> {
    let own = channels.get_key_value(attribute);
    own.or_else(|| channels.get_key_value(cells::split(attribute)?.0))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Steps {
    /// 1 to [`MAX_STEPS`].
    pub steps: Vec<Step>,
    /// Units stay on until the end of the cycle.
    #[serde(default)]
    pub build: bool,
    /// The on-state and the off-state of each step change places.
    #[serde(default)]
    pub negative: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// Units, and cells as in [`cells::id`]. A unit is also all its cells.
    pub units: BTreeSet<String>,
    /// From its start to that of the next one.
    pub step_us: i64,
    /// The time to fade to the on-state.
    pub in_us: i64,
    pub dwell_us: i64,
    /// The time to fade to the off-state.
    pub decay_us: i64,
    /// By attribute, as in [`Action::levels`].
    pub on: BTreeMap<String, Level>,
    pub off: BTreeMap<String, Level>,
}

/// A movement around what is under the effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relative {
    pub shape: Shape,
    pub moves: Moves,
}

/// What the shape moves. A scale is a part of the range, 65535 is all of it, and
/// says how far 1 of the shape goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Moves {
    /// y over the cycle, for each of these attributes with its scale. `dimmer`
    /// is also for the dimmers of cells. The x of the points is the time, from
    /// -1 at the start of the cycle to 1 at its end, so it never goes down.
    Linear(BTreeMap<String, u16>),
    /// x for pan and y for tilt. Each point takes the same time to the next.
    Focus {
        #[serde(default = "new_scale")]
        pan: u16,
        #[serde(default = "new_scale")]
        tilt: u16,
    },
    /// x for the hue, where the range is once round, and y for the saturation,
    /// with the same times as focus. Cyan, magenta and yellow keep the strongest
    /// of red, green and blue. White has the hue of red.
    Colour {
        #[serde(default = "new_scale")]
        hue: u16,
        #[serde(default = "new_scale")]
        saturation: u16,
    },
}

fn new_scale() -> u16 {
    NEW_SCALE
}

/// x and y from -[`POINT_ONE`] to [`POINT_ONE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i16,
    pub y: i16,
}

/// A closed line through [`MIN_POINTS`] to [`MAX_POINTS`] points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub points: Vec<Point>,
    /// A curve through the points in place of straight lines.
    #[serde(default)]
    pub smooth: bool,
}

/// Ready-made shapes. The first five are for [`Moves::Linear`].
impl Shape {
    fn of(smooth: bool, points: impl IntoIterator<Item = (f64, f64)>) -> Shape {
        let whole = |v: f64| (v * f64::from(POINT_ONE)).round() as i16;
        let point = |(x, y)| Point {
            x: whole(x),
            y: whole(y),
        };
        Shape {
            points: points.into_iter().map(point).collect(),
            smooth,
        }
    }

    /// 16 points of a turn.
    fn turn(point: impl Fn(f64, f64) -> (f64, f64)) -> Shape {
        let at = |i| f64::from(i) / 16.0;
        Shape::of(
            true,
            (0..16).map(|i| point(at(i), at(i) * std::f64::consts::TAU)),
        )
    }

    pub fn sine() -> Shape {
        Shape::turn(|part, angle| (2.0 * part - 1.0, angle.sin()))
    }

    pub fn triangle() -> Shape {
        Shape::of(false, [(-1.0, 0.0), (-0.5, 1.0), (0.5, -1.0)])
    }

    /// Up in the first half of the cycle.
    pub fn square_wave() -> Shape {
        let points = [(-1.0, 1.0), (0.0, 1.0), (0.0, -1.0), (1.0, -1.0)];
        Shape::of(false, points)
    }

    pub fn saw_up() -> Shape {
        Shape::of(false, [(-1.0, -1.0), (1.0, 1.0)])
    }

    pub fn saw_down() -> Shape {
        Shape::of(false, [(-1.0, 1.0), (1.0, -1.0)])
    }

    /// For focus and colour, clockwise from the top.
    pub fn circle() -> Shape {
        Shape::turn(|_, angle| (angle.sin(), angle.cos()))
    }

    pub fn figure_eight() -> Shape {
        Shape::turn(|_, angle| (angle.sin(), (2.0 * angle).sin()))
    }

    /// For focus, clockwise from the top left corner.
    pub fn square() -> Shape {
        let points = [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
        Shape::of(false, points)
    }

    /// For focus, from left to right and back.
    pub fn line() -> Shape {
        Shape::of(false, [(-1.0, 0.0), (1.0, 0.0)])
    }

    fn point(&self, i: usize) -> (f64, f64) {
        let p = self.points[i % self.points.len()];
        let one = f64::from(POINT_ONE);
        (f64::from(p.x) / one, f64::from(p.y) / one)
    }

    /// x and y after this part of the cycle, with the same time between points.
    fn around(&self, part: f64) -> (f64, f64) {
        let n = self.points.len();
        let along = part * n as f64;
        let (i, t) = (along.floor() as usize % n, along - along.floor());
        let (before, from) = (self.point(i + n - 1), self.point(i));
        let (to, after) = (self.point(i + 1), self.point(i + 2));
        let value = |before: f64, from: f64, to: f64, after: f64| match self.smooth {
            true => {
                let out = hermite(t, (from, (to - before) / 2.0), (to, (after - from) / 2.0));
                out.clamp(-1.0, 1.0)
            }
            false => from + (to - from) * t,
        };
        (
            value(before.0, from.0, to.0, after.0),
            value(before.1, from.1, to.1, after.1),
        )
    }

    /// y after this part of the cycle, with x as the time. At the `end` of a
    /// pass, a jump at that time has not happened.
    fn over(&self, part: f64, end: bool) -> f64 {
        let n = self.points.len();
        let x = if end { 1.0 } else { 2.0 * part - 1.0 };
        let passed = self.points.partition_point(|p| {
            let at = f64::from(p.x) / f64::from(POINT_ONE);
            at < x || (!end && at == x)
        });
        // The point `k` places on from the first, also from rounds before.
        let at = |k: usize| {
            let (px, py) = self.point(k % n);
            (px + 2.0 * (k / n) as f64 - 2.0, py)
        };
        let from = passed + n - 1;
        let (a, b) = (at(from), at(from + 1));
        let h = b.0 - a.0;
        let t = if h > 0.0 { (x - a.0) / h } else { 0.0 };
        if !self.smooth {
            return a.1 + (b.1 - a.1) * t;
        }
        // The slope at a point, which does not see jumps.
        let slope = |k: usize| {
            let (before, here, after) = (at(k - 1), at(k), at(k + 1));
            let (left, right) = (here.0 - before.0, after.0 - here.0);
            match (left > 1e-12, right > 1e-12) {
                (true, true) => (after.1 - before.1) / (left + right),
                (false, true) => (after.1 - here.1) / right,
                (true, false) => (here.1 - before.1) / left,
                (false, false) => 0.0,
            }
        };
        let out = hermite(t, (a.1, slope(from) * h), (b.1, slope(from + 1) * h));
        out.clamp(-1.0, 1.0)
    }
}

/// The cubic curve from one value and slope to another, at `t` from 0 to 1.
fn hermite(t: f64, (from, out): (f64, f64), (to, into): (f64, f64)) -> f64 {
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * from
        + (t3 - 2.0 * t2 + t) * out
        + (-2.0 * t3 + 3.0 * t2) * to
        + (t3 - t2) * into
}

/// Cyan, magenta and yellow after a change of hue, in turns, and saturation.
fn recolour(cmy: [f64; 3], hue: f64, saturation: f64) -> [f64; 3] {
    let full = f64::from(u16::MAX);
    let rgb = cmy.map(|c| full - c);
    let [r, g, b] = rgb;
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let range = high - low;
    let sixth = if range <= 0.0 {
        0.0
    } else if high == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if high == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    let sixth = (sixth + 6.0 * hue).rem_euclid(6.0);
    let own = if high > 0.0 { range / high } else { 0.0 };
    let range = high * (own + saturation).clamp(0.0, 1.0);
    [5.0, 3.0, 1.0].map(|n: f64| {
        let k = (n + sixth).rem_euclid(6.0);
        full - (high - range * k.min(4.0 - k).clamp(0.0, 1.0))
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub fade_us: i64,
    pub dwell_us: i64,
    /// If given, the next action starts this long after this one does, in place
    /// of after the fade and the dwell.
    pub step_us: Option<i64>,
    /// By attribute. `dimmer` is also for the dimmers of cells.
    pub levels: BTreeMap<String, Level>,
}

impl Action {
    /// From its start to that of the next one.
    pub fn duration_us(&self) -> i64 {
        let both = self.fade_us.saturating_add(self.dwell_us);
        self.step_us.unwrap_or(both)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    /// For all units.
    Value(u16),
    /// By unit, or cell as in [`cells::id`]. A cell that is not there has that
    /// of its unit. A unit that is not there has no level in this action.
    /// Shared with what plays it.
    Units(Arc<BTreeMap<String, u16>>),
    /// What the attribute has without the effect.
    Background,
    /// The background and this much more.
    Plus(u16),
    /// The background less this much.
    Minus(u16),
}

fn check_name(name: &str) -> Result<(), String> {
    match (1..=MAX_NAME).contains(&name.len()) {
        true => Ok(()),
        false => Err(format!("a name has 1 to {MAX_NAME} bytes")),
    }
}

/// Count units against [`MAX_UNIT_LEVELS`] and check their names.
fn check_units<'a>(
    units: impl ExactSizeIterator<Item = &'a String>,
    unit_levels: &mut usize,
) -> Result<(), String> {
    *unit_levels = unit_levels.saturating_add(units.len());
    if *unit_levels > MAX_UNIT_LEVELS {
        return Err(format!(
            "there are at most {MAX_UNIT_LEVELS} levels for single units"
        ));
    }
    units.into_iter().try_for_each(|unit| check_name(unit))
}

fn check_levels(levels: &BTreeMap<String, Level>, unit_levels: &mut usize) -> Result<(), String> {
    if levels.len() > MAX_LEVELS {
        return Err(format!("an action has at most {MAX_LEVELS} levels"));
    }
    for (attribute, level) in levels {
        check_name(attribute)?;
        if let Level::Units(units) = level {
            check_units(units.keys(), unit_levels)?;
        }
    }
    Ok(())
}

fn check_step(step: &Step, unit_levels: &mut usize) -> Result<(), String> {
    let times = [step.step_us, step.in_us, step.dwell_us, step.decay_us];
    if !times.iter().all(|t| (0..=MAX_TIME_US).contains(t)) {
        return Err("a time is from 0 to 24 hours".into());
    }
    if step.step_us == 0 {
        return Err("each step must take some time".into());
    }
    check_units(step.units.iter(), unit_levels)?;
    check_levels(&step.on, unit_levels)?;
    check_levels(&step.off, unit_levels)
}

fn check_relative(relative: &Relative) -> Result<(), String> {
    let points = &relative.shape.points;
    if !(MIN_POINTS..=MAX_POINTS).contains(&points.len()) {
        return Err(format!("a shape has {MIN_POINTS} to {MAX_POINTS} points"));
    }
    let fits = |v: i16| (-POINT_ONE..=POINT_ONE).contains(&v);
    if !points.iter().all(|p| fits(p.x) && fits(p.y)) {
        return Err("x and y of a point are from -1 to 1".into());
    }
    if let Moves::Linear(attributes) = &relative.moves {
        if !(1..=MAX_LEVELS).contains(&attributes.len()) {
            return Err(format!("it moves 1 to {MAX_LEVELS} attributes"));
        }
        attributes.keys().try_for_each(|a| check_name(a))?;
        if points.windows(2).any(|p| p[1].x < p[0].x) {
            return Err("x is the time here, and does not go down".into());
        }
    }
    Ok(())
}

fn check_action(action: &Action, unit_levels: &mut usize) -> Result<(), String> {
    let times = [Some(action.fade_us), Some(action.dwell_us), action.step_us];
    if !times
        .into_iter()
        .flatten()
        .all(|t| (0..=MAX_TIME_US).contains(&t))
    {
        return Err("a time is from 0 to 24 hours".into());
    }
    if action.duration_us() == 0 {
        return Err("each action must take some time".into());
    }
    check_levels(&action.levels, unit_levels)
}

fn fits_cycle(cycle: Cycle) -> bool {
    match cycle {
        Cycle::Time(us) => (1..=MAX_CYCLE_US).contains(&us),
        Cycle::Beats { beats, master } => {
            beats > 0 && (1..=SPEED_MASTERS).contains(&usize::from(master))
        }
    }
}

fn check_channel(channel: &Channel) -> Result<(), String> {
    if !fits_cycle(channel.cycle) {
        return Err("the cycle cannot be used".into());
    }
    let percent = [
        channel.speed_variance,
        channel.phase_variance,
        channel.low_variance,
        channel.high_variance,
        channel.ratio,
        channel.ratio_variance,
        channel.attack,
        channel.decay,
    ];
    if percent.iter().any(|&p| p > 100) {
        return Err("a variance or part of the cycle is at most 100 %".into());
    }
    if u16::from(channel.attack) + u16::from(channel.decay) > 100 {
        return Err("attack and decay are at most a cycle together".into());
    }
    if channel.phase > 360 {
        return Err("a phase is at most 360 degrees".into());
    }
    let full = i32::from(u16::MAX);
    let least = if channel.moves { -full } else { 0 };
    let range = least..=full;
    if !range.contains(&channel.low) || !range.contains(&channel.high) {
        return Err(format!("low and high are from {least} to {full}"));
    }
    if channel.low > channel.high {
        return Err("low is not above high".into());
    }
    Ok(())
}

fn check_frames(frames: &[Frame], unit_levels: &mut usize) -> Result<(), String> {
    if !(1..=MAX_FRAMES).contains(&frames.len()) {
        return Err(format!("it has 1 to {MAX_FRAMES} frames"));
    }
    if frames[0].start != 0 || frames.windows(2).any(|f| f[1].start <= f[0].start) {
        return Err("the first frame starts at 0 and the others after each other".into());
    }
    for frame in frames {
        if frame.start >= FRAME_ONE || frame.fade > FRAME_ONE {
            return Err("a frame starts and fades within its time".into());
        }
        if frame.size > 100 {
            return Err("the size of a frame is at most 100 %".into());
        }
        check_levels(&frame.levels, unit_levels)?;
    }
    Ok(())
}

fn check_keys(keys: &Keys, unit_levels: &mut usize) -> Result<(), String> {
    if !(1..=MAX_LAYERS).contains(&keys.layers.len()) {
        return Err(format!("it has 1 to {MAX_LAYERS} layers"));
    }
    if keys.overlap > 100 {
        return Err("overlap is at most 100 %".into());
    }
    for layer in &keys.layers {
        if layer.cycle.is_some_and(|c| !fits_cycle(c)) {
            return Err("the cycle of a layer cannot be used".into());
        }
        if layer.offset > 360 {
            return Err("an offset is at most 360 degrees".into());
        }
        if layer.rounds > MAX_CYCLES {
            return Err(format!("a layer runs at most {MAX_CYCLES} rounds"));
        }
        check_frames(&layer.frames, unit_levels)?;
    }
    Ok(())
}

/// Whether all of them can be played.
pub fn check(library: &Library) -> Result<(), String> {
    if library.len() > MAX_EFFECTS {
        return Err(format!("there can be {MAX_EFFECTS} library effects"));
    }
    let mut unit_levels = 0;
    for (&number, effect) in library {
        let wrong = |why: String| format!("library effect {number}: {why}");
        if number == 0 {
            return Err(wrong("numbers start at 1".into()));
        }
        if !fits_cycle(effect.cycle) {
            return Err(wrong("the cycle cannot be used".into()));
        }
        if matches!(effect.seed, Seed::Number(n) if !(1..=MAX_SEED).contains(&n)) {
            return Err(wrong(format!("a seed is from 1 to {MAX_SEED}")));
        }
        let ends = match effect.run {
            Run::On => true,
            Run::Time(us) => (1..=MAX_TIME_US).contains(&us),
            Run::Cycles(cycles) => (1..=MAX_CYCLES).contains(&cycles),
        };
        if !ends {
            return Err(wrong("the run cannot be used".into()));
        }
        if effect.grouping == Grouping::Of(0) {
            return Err(wrong("there is at least 1 group".into()));
        }
        if matches!(effect.trail, Trail::Percent(p) if p > MAX_TRAIL) {
            return Err(wrong(format!("a trail is at most {MAX_TRAIL} %")));
        }
        match &effect.kind {
            Kind::Absolute(actions) => {
                if !(MIN_ACTIONS..=MAX_ACTIONS).contains(&actions.len()) {
                    return Err(wrong(format!(
                        "it has {MIN_ACTIONS} to {MAX_ACTIONS} actions"
                    )));
                }
                for action in actions {
                    check_action(action, &mut unit_levels).map_err(wrong)?;
                }
            }
            Kind::Step(steps) => {
                if !(1..=MAX_STEPS).contains(&steps.steps.len()) {
                    return Err(wrong(format!("it has 1 to {MAX_STEPS} steps")));
                }
                for step in &steps.steps {
                    check_step(step, &mut unit_levels).map_err(wrong)?;
                }
            }
            Kind::Relative(relative) => check_relative(relative).map_err(wrong)?,
            Kind::Frames(keys) => check_keys(keys, &mut unit_levels).map_err(wrong)?,
            Kind::Random(channels) => {
                if !(1..=MAX_LEVELS).contains(&channels.len()) {
                    return Err(wrong(format!("it has 1 to {MAX_LEVELS} channels")));
                }
                for (attribute, channel) in channels {
                    check_name(attribute).map_err(wrong)?;
                    check_channel(channel).map_err(wrong)?;
                }
            }
        }
    }
    Ok(())
}

/// An action or frame that has a level for an attribute. Times are parts of the
/// cycle.
#[derive(Debug)]
struct Move {
    at: f64,
    fade: f64,
    /// The time of its frame, which overlap shares. 0 for an action.
    window: f64,
    curve: Curve,
    /// How far it goes from what is under the effect to the level, 0 to 1.
    size: f64,
    level: Level,
}

/// The place of a unit in the order, and how many places there are.
pub(crate) type Place = (u16, u16);

/// Where the clock of an effect is for a unit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Now {
    /// Whole turns since its start, and where it is in the next one, 0 to 1.
    pub(crate) turns: u64,
    pub(crate) phase: f64,
    /// Turns that those that it fell in with had done before its start.
    pub(crate) lead: u64,
    pub(crate) start_us: i64,
    /// What a new seed is made from.
    pub(crate) seed_us: i64,
    pub(crate) now_us: i64,
    /// Whether the clock follows a speed master.
    pub(crate) beats: bool,
}

/// What a unit does from the start of an action or step for an attribute. Times
/// are parts of the cycle.
#[derive(Debug, Clone, Copy, Default)]
struct Part {
    at: f64,
    /// How long after `at` the fade to `to` starts, for each place in the order.
    wait: f64,
    fade: f64,
    /// The way that the fade to `to` goes.
    curve: Curve,
    /// Where it fades to, if not staying.
    to: Option<f64>,
    /// How long it stays there before it fades to `off`.
    hold: f64,
    decay: f64,
    off: Option<f64>,
}

impl Part {
    /// How long until it does not move any more.
    fn length(&self) -> f64 {
        match self.off {
            Some(_) => self.fade + self.hold + self.decay,
            None => self.fade,
        }
    }
}

/// How far a fade along this curve is after this `part` of its time.
fn shaped(curve: Curve, part: f64) -> f64 {
    const ALL: i64 = 1_000_000_000;
    let at = (part * ALL as f64).round() as i64;
    let gone = fade_value(0, MAX_VALUE, at, 0, ALL, ALL, curve);
    gone.map_or(part, |gone| f64::from(gone) / MAX_VALUE as f64)
}

/// What an attribute of a unit does, at least one part, and the place of its
/// group in the order, for [`Part::wait`].
struct Course<'a>(&'a [Part], f64);

impl Course<'_> {
    fn first(&self) -> f64 {
        self.0[0].at
    }

    /// From the start of one to that of the next.
    fn lasts(&self, i: usize) -> f64 {
        match self.0.get(i + 1) {
            Some(next) => next.at - self.0[i].at,
            None => 1.0 - self.0[i].at + self.first(),
        }
    }

    /// Where a fade from `from` is after so much of the cycle.
    fn gone(&self, from: f64, step: Part, time: f64) -> f64 {
        let time = time - step.wait * self.1;
        if time < 0.0 {
            return from;
        }
        let part = if time < step.fade {
            time / step.fade
        } else {
            1.0
        };
        let part = match step.curve {
            Curve::Linear => part,
            curve => shaped(curve, part),
        };
        let on = step.to.map_or(from, |to| from + (to - from) * part);
        let since = time - step.fade - step.hold;
        match step.off {
            Some(off) if since >= 0.0 => {
                let part = if since < step.decay {
                    since / step.decay
                } else {
                    1.0
                };
                on + (off - on) * part
            }
            _ => on,
        }
    }

    /// Where the light is at `phase` of the cycle, from the first step on, of a
    /// pass that started at `x`. At the `end` of a pass that stops there, the
    /// action that starts then does not count.
    fn pass(&self, mut x: f64, phase: f64, end: bool) -> f64 {
        for (i, &step) in self.0.iter().enumerate() {
            let into = phase - step.at;
            let lasts = self.lasts(i);
            let here = into < lasts || (end && into <= lasts + 1e-9);
            if i + 1 == self.0.len() || here {
                return self.gone(x, step, into.max(0.0));
            }
            x = self.gone(x, step, lasts);
        }
        x
    }

    /// A pass of this length takes `x` to `kept * x + added`.
    fn part(&self, length: f64) -> (f64, f64) {
        let added = self.pass(0.0, self.first() + length, true);
        // The same with all levels at 0.
        let mut kept = 1.0;
        for (i, &step) in self.0.iter().enumerate() {
            let into = self.first() + length - step.at;
            if into <= 1e-9 && i > 0 {
                break;
            }
            // The last one goes on past the cycle if the next pass starts later.
            let lasts = self.lasts(i);
            let time = match i + 1 == self.0.len() && into > lasts + 1e-9 {
                true => into,
                false => into.clamp(0.0, lasts),
            };
            // How much of where it started is left: all levels at 0, from 1.
            let none = Part {
                to: step.to.map(|_| 0.0),
                off: step.off.map(|_| 0.0),
                ..step
            };
            kept *= self.gone(1.0, none, time);
        }
        (kept, added)
    }

    /// Where all passes start in the end, if they are all whole.
    fn settled(&self, start: f64) -> f64 {
        let (kept, added) = self.part(1.0);
        match 1.0 - kept > 1e-12 {
            true => added / (1.0 - kept),
            false => start,
        }
    }

    /// As [`Ready::at`].
    fn turn(&self, start: f64, (turn, phase): (Option<u64>, f64)) -> f64 {
        // Before the first one, it is still the turn before.
        let early = phase < self.first();
        let turn = turn.and_then(|turn| turn.checked_sub(u64::from(early)));
        let Some(turn) = turn else {
            return start;
        };
        let (kept, _) = self.part(1.0);
        // Where this turn began, on the way from `start` to where all turns
        // begin in the end.
        let settled = self.settled(start);
        let x = settled + f64::powf(kept, turn as f64) * (start - settled);
        let phase = if early { phase + 1.0 } else { phase };
        self.pass(x, phase, false)
    }
}

/// The groups of the units and the order that they are in.
#[derive(Clone, Copy)]
struct Orders {
    groups: u32,
    group: u32,
    order: Order,
    trail: Trail,
    seed: u64,
    /// How much later the layer starts each round, in cycles.
    offset: f64,
    /// The most turns of each group.
    cycles: u64,
}

impl Orders {
    /// The place in this round that [`Part::wait`] counts.
    fn slot(&self, round: u64) -> f64 {
        match self.trail {
            Trail::Solo => 0.0,
            _ => f64::from(self.position(round)),
        }
    }

    /// Where the group is in the order of this round.
    fn position(&self, round: u64) -> u32 {
        let (group, last) = (self.group, self.groups - 1);
        match self.order {
            Order::Forward => group,
            Order::Reverse => last - group,
            Order::Bounce if round & 1 == 0 => group,
            Order::Bounce => last - group,
            Order::Random => random_place(self.seed, round, group, self.groups),
        }
    }

    /// How far behind the first one that place is, in cycles.
    fn delay(&self, position: u32) -> f64 {
        match self.trail {
            Trail::Even => f64::from(position) / f64::from(self.groups),
            Trail::Percent(p) => f64::from(position) * f64::from(p) / 100.0,
            Trail::Solo => f64::from(position),
        }
    }

    fn behind(&self, round: u64) -> f64 {
        self.delay(self.position(round))
    }
}

/// Whole turns and the rest. The little more is so that rounding does not leave
/// it just before a time.
fn split(cycles: f64) -> (i64, f64) {
    let here = cycles + 1e-9;
    (here.floor() as i64, here - here.floor())
}

/// The passes of a group through the effect, with an order that changes. An
/// order, or round, lasts `lasts` cycles.
struct Passes {
    orders: Orders,
    lasts: u64,
    round: u64,
    /// Which pass of the round, from 0, and how many it has.
    pass: u64,
    count: u64,
    /// How far behind it is in this round, and from the start of its first pass
    /// in it to that in the next round.
    behind: f64,
    until: f64,
}

impl Passes {
    /// The last pass of the round.
    fn of(orders: Orders, lasts: u64, round: u64, next: f64) -> Passes {
        let behind = orders.behind(round);
        let until = lasts as f64 + next - behind;
        // With an order in each cycle, a group goes through the effect once in
        // it. A longer order is longer only so that all can start.
        let count = (until - 1e-9).ceil().max(1.0) as u64;
        let count = if lasts == 1 { 1 } else { count };
        Passes {
            orders,
            lasts,
            round,
            pass: count - 1,
            count,
            behind,
            until,
        }
    }

    /// How much of a cycle the pass has until the next one starts.
    fn length(&self) -> f64 {
        match self.pass + 1 < self.count {
            true => 1.0,
            false => (self.until - self.pass as f64).min(1.0),
        }
    }

    fn start(&self) -> f64 {
        self.round.saturating_mul(self.lasts) as f64 + self.behind + self.pass as f64
    }

    /// Go to the one before, if there is one.
    fn back(&mut self) -> bool {
        if self.pass > 0 {
            self.pass -= 1;
            return true;
        }
        let Some(round) = self.round.checked_sub(1) else {
            return false;
        };
        *self = Passes::of(self.orders, self.lasts, round, self.behind);
        true
    }
}

/// A step, ready to be played.
#[derive(Debug)]
struct ReadyStep {
    /// Its step time, and those of the steps before it.
    step_us: i64,
    before_us: i64,
    fade: f64,
    hold: f64,
    decay: f64,
    on: BTreeMap<String, Level>,
    off: BTreeMap<String, Level>,
}

#[derive(Debug)]
struct ReadySteps {
    steps: Vec<ReadyStep>,
    /// All step times.
    all_us: i64,
    build: bool,
    /// The steps of each unit and cell, in order.
    units: BTreeMap<String, Vec<u8>>,
    /// With a random order, those of the last cycles that were asked for, so
    /// that each is only worked out once. Empty otherwise.
    mixed: Mutex<Vec<Mixed>>,
}

/// How many random orders of steps are kept: those that the look back needs,
/// and as many for units with another seed.
const KEPT_ORDERS: usize = 2 * LOOK_BACK;

/// A random order of steps.
#[derive(Debug, Clone, Copy)]
struct Mixed {
    /// The seed and the cycle.
    of: Option<(u64, u64)>,
    /// The steps as they follow each other.
    steps: [u8; MAX_STEPS],
}

#[derive(Debug)]
enum Play {
    /// Actions are one layer.
    Absolute(Vec<ReadyLayer>),
    Step(ReadySteps),
    Relative(Relative),
    Random(BTreeMap<String, Channel>),
}

/// A [`Layer`], ready to be played.
#[derive(Debug)]
struct ReadyLayer {
    cycle: Cycle,
    /// In cycles.
    offset: f64,
    /// The most rounds.
    rounds: u64,
    /// What each attribute does, in order.
    moves: BTreeMap<String, Vec<Move>>,
}

/// What is under the effect on another attribute of the unit, by its name.
type Under<'a> = &'a dyn Fn(&str) -> Option<f64>;

/// Where a group is in its pass through the effect.
enum PassNow {
    /// It has not started the first one.
    Before,
    /// The run is over.
    Over,
    /// In a pass, `gone` cycles after its start.
    In(Passes, f64),
}

/// An effect, ready to be played.
#[derive(Debug)]
pub(crate) struct Ready {
    cycle: Cycle,
    seed: Seed,
    order: Order,
    pub(crate) run: Run,
    grouping: Grouping,
    trail: Trail,
    /// 0 to 1.
    overlap: f64,
    play: Play,
}

/// The name of the cell of a unit as in `cells::id`, or of an attribute in a
/// cell, without a `String`. None if it does not fit.
fn joined<'a>(
    buffer: &'a mut [u8; MAX_NAME + 1],
    name: &str,
    between: char,
    cell: u64,
) -> Option<&'a str> {
    let mut rest = &mut buffer[..];
    write!(rest, "{name}{between}{cell}").ok()?;
    let used = MAX_NAME + 1 - rest.len();
    std::str::from_utf8(&buffer[..used]).ok()
}

/// What a level is for a unit, or its cell, with `base` under the effect.
fn target(level: &Level, (unit, cell): (&str, Option<&str>), base: f64) -> Option<f64> {
    let full = f64::from(u16::MAX);
    match level {
        Level::Value(v) => Some(f64::from(*v)),
        Level::Units(units) => {
            let own = cell.and_then(|c| units.get(c));
            own.or_else(|| units.get(unit)).map(|&v| f64::from(v))
        }
        Level::Background => Some(base),
        Level::Plus(by) => Some((base + f64::from(*by)).min(full)),
        Level::Minus(by) => Some((base - f64::from(*by)).max(0.0)),
    }
}

impl Ready {
    fn new(effect: &Effect) -> Ready {
        let mut overlap = 1.0;
        let play = match &effect.kind {
            Kind::Absolute(actions) => Play::Absolute(vec![ReadyLayer {
                cycle: effect.cycle,
                offset: 0.0,
                rounds: u64::MAX,
                moves: Ready::actions(actions),
            }]),
            Kind::Step(steps) => Play::Step(ReadySteps::new(steps, effect.order)),
            Kind::Relative(relative) => Play::Relative(relative.clone()),
            Kind::Random(channels) => Play::Random(channels.clone()),
            // They are played as actions are, with a curve and size of their own.
            Kind::Frames(keys) => {
                overlap = f64::from(keys.overlap) / 100.0;
                let layers = keys.layers.iter().map(|layer| ReadyLayer {
                    cycle: layer.cycle.unwrap_or(effect.cycle),
                    offset: f64::from(layer.offset) / 360.0,
                    rounds: match layer.rounds {
                        0 => u64::MAX,
                        rounds => u64::from(rounds),
                    },
                    moves: Ready::frames(&layer.frames),
                });
                Play::Absolute(layers.collect())
            }
        };
        Ready {
            cycle: effect.cycle,
            seed: effect.seed,
            order: effect.order,
            run: effect.run,
            grouping: effect.grouping,
            trail: effect.trail,
            overlap,
            play,
        }
    }

    /// The cycle that the clock of this attribute of the unit goes by.
    pub(crate) fn cycle_of(&self, unit: &str, attribute: &str) -> Cycle {
        let own = match &self.play {
            Play::Random(channels) => channel_of(channels, attribute).map(|(_, c)| c.cycle),
            _ => self.layer(unit, attribute).map(|(layer, _)| layer.cycle),
        };
        own.unwrap_or(self.cycle)
    }

    /// Whether its run or one of its layers ends. Then all of it starts at the
    /// beginning, so that the layers are in step with each other.
    pub(crate) fn ends(&self) -> bool {
        let rounds = match &self.play {
            Play::Absolute(layers) => layers.iter().any(|l| l.rounds != u64::MAX),
            _ => false,
        };
        self.run != Run::On || rounds
    }

    /// The last layer that has the attribute of the unit, and what it does.
    fn layer(&self, unit: &str, attribute: &str) -> Option<(&ReadyLayer, &[Move])> {
        let Play::Absolute(layers) = &self.play else {
            return None;
        };
        let cell = cells::split(attribute);
        // One that does not fit cannot be in the levels.
        let mut name = [0; MAX_NAME + 1];
        let id = cell.and_then(|(_, c)| joined(&mut name, unit, '#', c));
        layers.iter().rev().find_map(|layer| {
            let moves = layer.moves.get(attribute);
            let moves = moves.or_else(|| layer.moves.get(cell?.0))?;
            let has = |m: &Move| target(&m.level, (unit, id), 0.0).is_some();
            moves.iter().any(has).then_some((layer, moves.as_slice()))
        })
    }

    fn actions(actions: &[Action]) -> BTreeMap<String, Vec<Move>> {
        let all: i64 = actions.iter().map(Action::duration_us).sum();
        let part = |us: i64| us as f64 / all.max(1) as f64;
        let mut at = 0;
        Ready::moves(actions.iter().map(|action| {
            let from = part(at);
            at += action.duration_us();
            let next = Move {
                at: from,
                fade: part(action.fade_us),
                window: 0.0,
                curve: Curve::Linear,
                size: 1.0,
                level: Level::Background,
            };
            (next, &action.levels)
        }))
    }

    fn frames(frames: &[Frame]) -> BTreeMap<String, Vec<Move>> {
        let part = |of: u16| f64::from(of) / f64::from(FRAME_ONE);
        let ends = frames.iter().skip(1).map(|f| part(f.start)).chain([1.0]);
        Ready::moves(frames.iter().zip(ends).map(|(frame, end)| {
            let at = part(frame.start);
            let next = Move {
                at,
                fade: (end - at) * part(frame.fade),
                window: end - at,
                curve: frame.curve,
                size: f64::from(frame.size) / 100.0,
                level: Level::Background,
            };
            (next, &frame.levels)
        }))
    }

    /// By attribute, from each and its levels, whose place in it is taken.
    fn moves<'a>(
        all: impl Iterator<Item = (Move, &'a BTreeMap<String, Level>)>,
    ) -> BTreeMap<String, Vec<Move>> {
        let mut attributes: BTreeMap<String, Vec<Move>> = BTreeMap::new();
        for (of, levels) in all {
            for (attribute, level) in levels {
                let next = Move {
                    // The levels of single units are not copied.
                    level: level.clone(),
                    ..of
                };
                match attributes.get_mut(attribute) {
                    Some(moves) => moves.push(next),
                    None => {
                        attributes.insert(attribute.clone(), vec![next]);
                    }
                }
            }
        }
        attributes
    }

    /// Where the attribute of the unit at `place` is, with `base` under the
    /// effect. `from` is where its first turn starts, if not there. `under`
    /// says what is under another attribute of the unit. None if the effect
    /// does not move it now. Nothing is allocated here, and the work has a
    /// bound.
    pub(crate) fn level(
        &self,
        name: (&str, &str),
        (place, places): Place,
        now: Now,
        (base, from): (f64, Option<f64>),
        under: Under,
    ) -> Option<f64> {
        if let Run::Time(us) = self.run {
            if now.now_us.saturating_sub(now.start_us) >= us {
                return None;
            }
        }
        let places = places.max(1);
        let place = place % places;
        let (groups, group) = match self.grouping {
            Grouping::Spread => (places, place),
            Grouping::Of(g) => (places.min(g.max(1)), place % g.max(1)),
        };
        let orders = Orders {
            groups: u32::from(groups),
            group: u32::from(group),
            order: self.order,
            trail: self.trail,
            seed: match self.seed {
                Seed::Number(n) => u64::from(n),
                Seed::New => now.seed_us as u64,
            },
            offset: 0.0,
            cycles: self.cycles(),
        };
        let start = from.unwrap_or(base);
        match &self.play {
            Play::Absolute(_) => {
                // How many share the time of a frame.
                let sharing = match self.trail {
                    Trail::Solo => 1,
                    _ => groups,
                };
                let found = self.course(name, base, sharing, |layer, parts| {
                    let orders = Orders {
                        offset: layer.offset,
                        cycles: orders.cycles.min(layer.rounds),
                        ..orders
                    };
                    let course = Course(parts, orders.slot(0));
                    match self.trail {
                        Trail::Solo => self.solo(&course, orders, now, (base, start)),
                        _ if self.changes() => self.changing(&course, orders, now, start),
                        _ => self.steady(&course, orders, now, start),
                    }
                });
                found.flatten()
            }
            Play::Step(steps) => self.stepped(steps, name, orders, now, (base, start)),
            Play::Relative(relative) => self.relative(relative, name, orders, now, (base, under)),
            Play::Random(channels) => {
                let (own, channel) = channel_of(channels, name.1)?;
                let of = (orders.seed, orders.group, own.as_str());
                channel.level(of, now, self.cycles(), base)
            }
        }
    }

    /// Whether the order is not the same in each cycle.
    fn changes(&self) -> bool {
        matches!(self.order, Order::Bounce | Order::Random)
    }

    fn stepped(
        &self,
        steps: &ReadySteps,
        (unit, attribute): (&str, &str),
        orders: Orders,
        now: Now,
        (base, start): (f64, f64),
    ) -> Option<f64> {
        let cell = cells::split(attribute);
        let (mut id, plain) = ([0; MAX_NAME + 1], cell.map(|(a, _)| a));
        let id = cell.and_then(|(_, c)| joined(&mut id, unit, '#', c));
        let of = |name: &str| steps.units.get(name).map_or(&[][..], Vec::as_slice);
        // The steps of the unit and of the cell, each once.
        let mut own = [false; MAX_STEPS];
        for &i in of(unit).iter().chain(id.map_or(&[][..], of)) {
            own[usize::from(i)] = true;
        }
        let level = |levels: &BTreeMap<String, Level>| {
            let found = levels.get(attribute);
            let found = found.or_else(|| levels.get(plain?));
            found.and_then(|l| target(l, (unit, id), base))
        };
        let mut found = [(0, Part::default()); MAX_STEPS];
        let mut count = 0;
        for (i, step) in steps.steps.iter().enumerate().filter(|(i, _)| own[*i]) {
            let (to, off) = (level(&step.on), level(&step.off));
            if to.is_none() && off.is_none() {
                continue;
            }
            let part = Part {
                at: 0.0,
                wait: 0.0,
                fade: step.fade,
                curve: Curve::Linear,
                to,
                hold: step.hold,
                decay: step.decay,
                off,
            };
            found[count] = (i, part);
            count += 1;
        }
        if count == 0 {
            return None;
        }
        let found = &found[..count];
        // The parts of the unit in the order of this cycle.
        let course = |round: u64| {
            let mut parts = [Part::default(); MAX_STEPS];
            let starts = steps.starts(orders, round);
            for (slot, &(i, part)) in parts.iter_mut().zip(found) {
                let at = starts(i) as f64 / steps.all_us as f64;
                let hold = match steps.build {
                    true => (1.0 - at - part.fade).max(0.0),
                    false => part.hold,
                };
                *slot = Part { at, hold, ..part };
            }
            parts[..count].sort_unstable_by(|a, b| a.at.total_cmp(&b.at));
            parts
        };
        let changes = self.changes();
        let lead = if changes { now.lead } else { 0 };
        let (more, mut phase) = split(now.phase);
        let turns = now.turns.saturating_add(lead);
        let mut round = turns.saturating_add_signed(more);
        let mut parts = course(round);
        if phase < parts[0].at {
            // Still the cycle before.
            let Some(before) = round.checked_sub(1) else {
                return Some(start);
            };
            round = before;
            phase += 1.0;
            if changes {
                parts = course(round);
            }
        }
        // After the last cycle, a fade that has not ended goes on.
        let cycles = self.cycles();
        let over = round >= cycles || (round == cycles - 1 && phase >= 1.0);
        if round >= cycles {
            phase += (round - (cycles - 1)) as f64;
            round = cycles - 1;
            if changes {
                parts = course(round);
            }
        }
        let own = Course(&parts[..count], 0.0);
        let last = parts[count - 1];
        if over && phase - last.at >= last.length() {
            return None;
        }
        if !changes {
            return Some(own.turn(start, (Some(round), phase)));
        }
        // Where this cycle started from: what those before made of where the
        // first one did.
        let (mut kept, mut added) = (1.0, 0.0);
        let mut next = own.first();
        let mut back = 0;
        let first = loop {
            if round <= lead {
                break start;
            }
            round -= 1;
            let before = course(round);
            let before = Course(&before[..count], 0.0);
            let (k, a) = before.part(1.0 - before.first() + next);
            added += kept * a;
            kept *= k;
            next = before.first();
            back += 1;
            if back == LOOK_BACK || kept * f64::from(u16::MAX) < 0.5 {
                break before.settled(start);
            }
        };
        Some(own.pass(added + kept * first, phase, false))
    }

    fn relative(
        &self,
        relative: &Relative,
        (_, attribute): (&str, &str),
        orders: Orders,
        now: Now,
        (base, under): (f64, Under),
    ) -> Option<f64> {
        let cell = cells::split(attribute);
        let plain = cell.map_or(attribute, |(a, _)| a);
        let colour = ["cyan", "magenta", "yellow"];
        let colour = colour.iter().position(|&c| c == plain);
        // What the attribute takes of the shape, and what it needs for it.
        let mut cmy = [0.0; 3];
        match &relative.moves {
            Moves::Linear(attributes) => {
                let found = attributes.get(attribute);
                found.or_else(|| attributes.get(plain))?;
            }
            Moves::Focus { .. } => {
                if plain != "pan" && plain != "tilt" {
                    return None;
                }
            }
            Moves::Colour { .. } => {
                colour?;
                for (value, name) in cmy.iter_mut().zip(["cyan", "magenta", "yellow"]) {
                    let mut buffer = [0; MAX_NAME + 1];
                    let name = match cell {
                        Some((_, c)) => joined(&mut buffer, name, '.', c)?,
                        None => name,
                    };
                    *value = under(name)?;
                }
            }
        }
        let (part, end) = self.along(orders, now)?;
        let shape = &relative.shape;
        match &relative.moves {
            Moves::Linear(attributes) => {
                let found = attributes.get(attribute);
                let scale = found.or_else(|| attributes.get(plain))?;
                Some(base + shape.over(part, end) * f64::from(*scale))
            }
            Moves::Focus { pan, tilt } => {
                let (x, y) = shape.around(part);
                Some(match plain {
                    "pan" => base + x * f64::from(*pan),
                    _ => base + y * f64::from(*tilt),
                })
            }
            Moves::Colour { hue, saturation } => {
                let (x, y) = shape.around(part);
                let full = f64::from(u16::MAX);
                let hue = x * f64::from(*hue) / full;
                let saturation = y * f64::from(*saturation) / full;
                Some(recolour(cmy, hue, saturation)[colour?])
            }
        }
    }

    /// How far through the shape the group is, 0 to 1, and whether it is at the
    /// end of a pass. None if it does not move now.
    fn along(&self, orders: Orders, now: Now) -> Option<(f64, bool)> {
        let cycles = self.cycles();
        match self.trail {
            Trail::Solo => {
                let (more, phase) = split(now.phase);
                let whole = now.turns.saturating_add(now.lead);
                let whole = whole.checked_add_signed(more)?;
                let groups = u64::from(orders.groups);
                let (round, slot) = (whole / groups, whole % groups);
                let own = u64::from(orders.position(round));
                if round >= cycles {
                    return None;
                }
                if slot == own {
                    return Some((phase, false));
                }
                // It stays where its last turn of its own ended.
                let last = match slot > own {
                    true => Some(round),
                    false => round.checked_sub(1),
                };
                let moved = last.is_some_and(|r| {
                    let at = u64::from(orders.position(r));
                    r.saturating_mul(groups).saturating_add(at) >= now.lead
                });
                moved.then_some((1.0, true))
            }
            _ if self.changes() => match self.pass_now(orders, now, 0.0) {
                PassNow::In(passes, gone) => {
                    // A pass that has less than a cycle goes faster, at most
                    // twice as fast. With less time than that it is left out,
                    // and the group stays where the shape ends.
                    let length = passes.length();
                    if length >= 0.5 {
                        Some(((gone / length).min(1.0), gone >= length))
                    } else {
                        (passes.round > 0 || passes.pass > 0).then_some((1.0, true))
                    }
                }
                _ => None,
            },
            _ => {
                let (more, phase) = split(now.phase - orders.behind(0));
                let turn = now.turns.checked_add_signed(more)?;
                (turn < cycles).then_some((phase, false))
            }
        }
    }

    fn cycles(&self) -> u64 {
        match self.run {
            Run::Cycles(cycles) => u64::from(cycles),
            _ => u64::MAX,
        }
    }

    /// With the same order in each cycle.
    fn steady(&self, course: &Course, orders: Orders, now: Now, start: f64) -> Option<f64> {
        let (more, phase) = split(now.phase - orders.behind(0) - orders.offset);
        let turn = now.turns.checked_add_signed(more);
        // The turn of this attribute, which may start later in the cycle.
        let own = turn.and_then(|t| t.checked_sub(u64::from(phase < course.first())));
        match own.is_some_and(|t| t >= orders.cycles) {
            true => None,
            false => Some(course.turn(start, (turn, phase))),
        }
    }

    /// One group at a time.
    fn solo(
        &self,
        course: &Course,
        orders: Orders,
        now: Now,
        (base, start): (f64, f64),
    ) -> Option<f64> {
        let (more, phase) = split(now.phase - course.first() - orders.offset);
        let whole = now.turns.saturating_add(now.lead);
        let Some(whole) = whole.checked_add_signed(more) else {
            return Some(start);
        };
        let groups = u64::from(orders.groups);
        let (round, slot) = (whole / groups, whole % groups);
        if round >= orders.cycles {
            return None;
        }
        let own = u64::from(orders.position(round));
        if slot != own {
            return (round == 0 && slot < own).then_some(start);
        }
        let from = if round == 0 { start } else { base };
        Some(course.pass(from, course.first() + phase, false))
    }

    /// The pass of a group with an order that changes, for an attribute whose
    /// pass starts `first` into the cycle.
    fn pass_now(&self, orders: Orders, now: Now, first: f64) -> PassNow {
        // An order lasts long enough for all groups to start in it.
        let lasts = orders.delay(orders.groups - 1).floor() as u64 + 1;
        let (more, phase) = split(now.phase - first - orders.offset);
        let whole = now.turns.saturating_add(now.lead);
        let Some(whole) = whole.checked_add_signed(more) else {
            return PassNow::Before;
        };
        let mut round = whole / lasts;
        let mut into = (whole % lasts) as f64 + phase;
        let mut next = None;
        let behind = orders.behind(round);
        if into < behind {
            // Still in the order before.
            let Some(before) = round.checked_sub(1) else {
                return PassNow::Before;
            };
            round = before;
            into += lasts as f64;
            next = Some(behind);
        }
        let next = next.unwrap_or_else(|| orders.behind(round.saturating_add(1)));
        let mut passes = Passes::of(orders, lasts, round, next);
        let since = into - passes.behind;
        passes.pass = (since.floor() as u64).min(passes.count - 1);
        let gone = since - passes.pass as f64;
        // A run of so many cycles. With an order in each cycle that is so many
        // orders. Longer ones do not have the same number of passes each, so
        // there it is the passes that start within that many cycles of the
        // first.
        let cycles = orders.cycles;
        let over = match lasts {
            1 => round >= cycles || (round == cycles - 1 && since >= 1.0),
            _ => {
                let end = orders.behind(0) + cycles as f64 - 1e-9;
                let next = (round as f64 + 1.0) * lasts as f64 + next;
                let waits = gone >= 1.0 && next >= end;
                passes.start() >= end || waits
            }
        };
        match over {
            true => PassNow::Over,
            false => PassNow::In(passes, gone),
        }
    }

    /// With an order that changes from cycle to cycle.
    fn changing(&self, course: &Course, orders: Orders, now: Now, start: f64) -> Option<f64> {
        let (mut passes, gone) = match self.pass_now(orders, now, course.first()) {
            PassNow::Before => return Some(start),
            PassNow::Over => return None,
            PassNow::In(passes, gone) => (passes, gone),
        };
        // The same, with the place of the group in that round.
        let of = |round| Course(course.0, orders.slot(round));
        let own = of(passes.round);
        // Where this pass started from: what the passes before made of where
        // the first one did.
        let (mut kept, mut added) = (1.0, 0.0);
        let mut back = 0;
        let lead = now.lead as f64;
        let first = loop {
            // The first of those that a unit fell in with was not its own.
            if passes.start() <= lead || !passes.back() {
                break start;
            }
            let before = of(passes.round);
            let (k, a) = before.part(passes.length());
            added += kept * a;
            kept *= k;
            back += 1;
            if back == LOOK_BACK || kept * f64::from(u16::MAX) < 0.5 {
                break before.settled(start);
            }
        };
        let x = added + kept * first;
        // After the end it waits there.
        let end = gone >= 1.0;
        Some(own.pass(x, own.first() + gone.min(1.0), end))
    }

    /// Where the attribute of this unit is, `phase` (0 to 1) into this `turn`,
    /// with `base` under the effect. `from` is where the first turn starts, if
    /// not there. Without a turn, the unit has not had its first one. None if
    /// the effect does not move it.
    #[cfg(test)]
    fn at(
        &self,
        (unit, attribute): (&str, &str),
        (base, from): (f64, Option<f64>),
        (turn, phase): (Option<u64>, f64),
    ) -> Option<f64> {
        self.course((unit, attribute), base, 1, |_, parts| {
            Course(parts, 0.0).turn(from.unwrap_or(base), (turn, phase))
        })
    }

    /// Call `with` with the layer that has the attribute of the unit and what
    /// it does, if any, with the time of each frame shared by `sharing` groups.
    fn course<T>(
        &self,
        (unit, attribute): (&str, &str),
        base: f64,
        sharing: u16,
        with: impl FnOnce(&ReadyLayer, &[Part]) -> T,
    ) -> Option<T> {
        let (layer, moves) = self.layer(unit, attribute)?;
        let mut name = [0; MAX_NAME + 1];
        let cell = cells::split(attribute);
        let cell = cell.and_then(|(_, c)| joined(&mut name, unit, '#', c));
        // The part of its time that each group has, and how far apart they are.
        let apart = 1.0 - self.overlap;
        let each = 1.0 / (1.0 + f64::from(sharing - 1) * apart);
        // Those that this unit has.
        let mut all = [Part::default(); MAX_ACTIONS];
        let mut count = 0;
        let found = moves.iter().filter_map(|m| {
            let to = target(&m.level, (unit, cell), base)?;
            // An action has no time of a frame to share.
            let each = if m.window > 0.0 { each } else { 1.0 };
            Some(Part {
                at: m.at,
                wait: m.window * each * apart,
                fade: m.fade * each,
                curve: m.curve,
                to: Some(base + (to - base) * m.size),
                ..Part::default()
            })
        });
        for (slot, found) in all.iter_mut().zip(found) {
            *slot = found;
            count += 1;
        }
        (count > 0).then(|| with(layer, &all[..count]))
    }
}

impl ReadySteps {
    fn new(steps: &Steps, order: Order) -> ReadySteps {
        let all_us: i64 = steps.steps.iter().map(|s| s.step_us).sum();
        let all_us = all_us.max(1);
        let part = |us: i64| us as f64 / all_us as f64;
        let mut units: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut before_us = 0;
        let ready = steps.steps.iter().take(MAX_STEPS).enumerate();
        let ready = ready.map(|(i, step)| {
            for unit in &step.units {
                units.entry(unit.clone()).or_default().push(i as u8);
            }
            let (on, off) = match steps.negative {
                true => (&step.off, &step.on),
                false => (&step.on, &step.off),
            };
            let ready = ReadyStep {
                step_us: step.step_us,
                before_us,
                fade: part(step.in_us),
                hold: part(step.dwell_us),
                decay: part(step.decay_us),
                // The levels of single units are not copied.
                on: on.clone(),
                off: off.clone(),
            };
            before_us += step.step_us;
            ready
        });
        ReadySteps {
            steps: ready.collect(),
            all_us,
            build: steps.build,
            units,
            mixed: Mutex::new(match order {
                Order::Random => vec![
                    Mixed {
                        of: None,
                        steps: [0; MAX_STEPS],
                    };
                    KEPT_ORDERS
                ],
                _ => Vec::new(),
            }),
        }
    }

    /// The steps of a random order as they follow each other. It only depends
    /// on the seed and the cycle, so all units share it.
    fn mixed(&self, orders: Orders, round: u64) -> [u8; MAX_STEPS] {
        let of = Some((orders.seed, round));
        // Cycles that follow each other are kept apart.
        let spread = orders.seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        let at = (spread.wrapping_add(round) % KEPT_ORDERS as u64) as usize;
        let lock = || self.mixed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = lock().get(at).filter(|m| m.of == of) {
            return found.steps;
        }
        let groups = self.steps.len() as u32;
        let mut steps = [0; MAX_STEPS];
        for step in 0..groups {
            let slot = random_place(orders.seed, round, step, groups);
            steps[slot as usize] = step as u8;
        }
        if let Some(slot) = lock().get_mut(at) {
            *slot = Mixed { of, steps };
        }
        steps
    }

    /// When each step starts in this cycle. Each takes its step time with it.
    fn starts(&self, orders: Orders, round: u64) -> impl Fn(usize) -> i64 + '_ {
        // A random order needs all of them.
        let mut mixed = [0; MAX_STEPS];
        if orders.order == Order::Random {
            let mut before = 0;
            for &step in &self.mixed(orders, round)[..self.steps.len()] {
                mixed[usize::from(step)] = before;
                before += self.steps[usize::from(step)].step_us;
            }
        }
        let back = match orders.order {
            Order::Reverse => true,
            Order::Bounce => round & 1 == 1,
            Order::Forward | Order::Random => false,
        };
        move |i| {
            let step = &self.steps[i];
            match orders.order {
                Order::Random => mixed[i],
                _ if back => self.all_us - step.before_us - step.step_us,
                _ => step.before_us,
            }
        }
    }
}

/// The library as it is played.
#[derive(Debug, Default)]
pub struct Held {
    all: Arc<Library>,
    ready: BTreeMap<u16, Ready>,
}

impl Held {
    /// Fails if one of them cannot be played, see [`check`].
    pub fn new(all: Library) -> Result<Held, String> {
        check(&all)?;
        let ready = all.iter().map(|(&n, e)| (n, Ready::new(e))).collect();
        Ok(Held {
            all: Arc::new(all),
            ready,
        })
    }

    pub fn all(&self) -> &Arc<Library> {
        &self.all
    }

    pub(crate) fn get(&self, number: u16) -> Option<&Ready> {
        self.ready.get(&number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_has_its_own_level_or_that_of_its_unit() {
        let units = [("bar".to_string(), 100), ("bar#2".to_string(), 200)];
        let action = Action {
            fade_us: 0,
            dwell_us: 1,
            step_us: None,
            levels: BTreeMap::from([(
                "dimmer".to_string(),
                Level::Units(Arc::new(BTreeMap::from(units))),
            )]),
        };
        let ready = Ready::new(&Effect {
            cycle: Cycle::Time(2),
            seed: Seed::Number(1),
            order: Order::default(),
            run: Run::default(),
            grouping: Grouping::default(),
            trail: Trail::default(),
            kind: Kind::Absolute(vec![action.clone(), action]),
        });
        let at = |unit, attribute| ready.at((unit, attribute), (0.0, None), (Some(1), 0.0));
        assert_eq!(at("bar", "dimmer"), Some(100.0));
        assert_eq!(at("bar", "dimmer.1"), Some(100.0));
        assert_eq!(at("bar", "dimmer.2"), Some(200.0));
        assert_eq!(at("other", "dimmer.2"), None);
        assert_eq!(at(&"x".repeat(MAX_NAME), "dimmer.2"), None);
    }

    #[test]
    fn colour_needs_all_three_of_a_unit_or_cell() {
        let ready = Ready::new(&Effect {
            cycle: Cycle::Time(4),
            seed: Seed::Number(1),
            order: Order::default(),
            run: Run::default(),
            grouping: Grouping::default(),
            trail: Trail::default(),
            kind: Kind::Relative(Relative {
                shape: Shape::circle(),
                moves: Moves::Colour {
                    hue: NEW_SCALE,
                    saturation: NEW_SCALE,
                },
            }),
        });
        let now = Now {
            turns: 0,
            phase: 0.25,
            lead: 0,
            start_us: 0,
            seed_us: 0,
            now_us: 1,
            beats: false,
        };
        // Cell 2 has no yellow of its own, and that of the unit is not its.
        let under = |name: &str| (name != "yellow.2").then_some(30000.0);
        let at = |attribute| {
            let name = ("bar", attribute);
            ready.level(name, (0, 1), now, (30000.0, None), &under)
        };
        assert!(at("cyan.1").is_some() && at("yellow").is_some());
        assert_eq!(at("cyan.2"), None);
        assert_eq!(at("magenta.2"), None);
        assert_eq!(at("dimmer"), None);
    }
}
