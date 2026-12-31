//! Effects: attributes that move by themselves.
//!
//! An effect on `dimmer` is a set of values next to it: `dimmer.amount`,
//! `dimmer.to` and so on. They are recorded, tracked, faded and put in presets
//! like all other values, so cues need no knowledge of effects.
//!
//! * An effect moves between the value the attribute has without it and `to`.
//!   Pan and tilt instead move around that value, and `amount` is the whole
//!   width of the movement as a part of the range.
//! * An attribute that snaps can only have [`Form::Steps`], and jumps whatever
//!   `width` says. It never has a value between those of its steps.
//! * [`Form::Steps`] goes through `to`, `to2` and so on, `steps` of them. On
//!   pan and tilt each of them is a movement from the value underneath, stored as
//!   an offset is, and `amount` scales it.
//! * `amount` is how much of the effect shows. It fades with the cue, and at 0
//!   the effect does not run.
//! * The position in the cycle is kept in [`Clocks`], so a new speed carries on
//!   from where the effect is instead of jumping.
//! * A [`Clock`] also counts its whole turns, from 0 when the effect starts: one
//!   each time the cycle goes on past its start. A change of speed, beats, speed
//!   master or tempo keeps the count, and so does a restart of the beat. Where
//!   the place in the cycle jumps, as at such a restart, the jump counts nothing.
//! * [`random`] and [`random_place`] give the same numbers for the same seed and
//!   turn, everywhere and without state.
//! * With `beats`, an effect follows a shared [`Beat`] instead of its own
//!   speed: one cycle takes that many beats, and effects with the same number
//!   of them on the same beat are always together.
//! * There are [`SPEED_MASTERS`] such beats, each with a tempo of its own, and
//!   `master` says which one an effect with `beats` follows. They are not the
//!   masters of [`crate::masters`], of which those for speed hold back effects
//!   with a speed of their own.
//! * `sizeby` and `speedby` are numbers of [`Variables`], 0 for none. The level
//!   of the first multiplies `amount`, that of the second the own speed. An
//!   effect on the beat keeps the beat.
//! * [`Form::Follow`] has no cycle. It goes from the value underneath towards
//!   `to`, as far as `amount` times the level of `sizeby`. On pan and tilt `to`
//!   is a movement from the value underneath, as a step is.
//! * [`Form::Library`] plays the effect of [`crate::library`] with the number in
//!   `effect`. There `phase` is a place in an order, `steps` how many places
//!   there are and `speed` a rate, see that module.
//!
//! `dimmer.offset` is no effect, but lies next to the attribute in the same way. It
//! is added to the value, before effects. [`NO_OFFSET`] is nothing, 0 takes the
//! whole range away and 65535 adds it. Those of several cue lists are added up.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cells;
use crate::crew;
use crate::library::{self, Cycle};
use crate::masters::AS_IT_IS;
use crate::playback::Key;
use crate::shown::Names;

const FULL: f64 = 65535.0;
/// How many steps [`Form::Steps`] can have. Each needs its name in `PARAMS`.
pub const MAX_STEPS: usize = 4;
/// Speeds are stored in hundredths of a cycle per minute.
pub const SPEED_UNIT: f64 = 100.0;
/// Variables have the numbers 1 to this.
pub const VARIABLES: u16 = 64;
/// Speed masters have the numbers 1 to this. Each is a [`Beat`].
pub const SPEED_MASTERS: usize = 10;

/// Where the speed master with this number is in [`SpeedMasters`]. A number
/// that there is none of, such as 0, is number 1.
pub fn speed_master(number: u16) -> usize {
    let at = usize::from(number).saturating_sub(1);
    if at < SPEED_MASTERS {
        at
    } else {
        0
    }
}

/// The beats that effects can follow, number 1 first.
pub type SpeedMasters = [Beat; SPEED_MASTERS];

/// The level of each variable that has been set, by its number. 65535 is 100 %.
pub type Variables = BTreeMap<u16, u16>;

/// The level of a variable. One that is not set, and none, is 100 %.
fn level_of(variables: &Variables, number: u16) -> u16 {
    variables.get(&number).copied().unwrap_or(u16::MAX)
}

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
    /// What is added to the value, see [`offset_of`].
    Offset,
    /// How many steps [`Form::Steps`] has, from 2 to [`MAX_STEPS`].
    Steps,
    /// `to2` and so on: a step after `to`, by its number.
    Next(u8),
    /// The variable that multiplies `amount`.
    Sizeby,
    /// The variable that multiplies `speed`.
    Speedby,
    /// The speed master that an effect with `beats` follows, see
    /// [`speed_master`].
    Master,
    /// The number of the library effect that [`Form::Library`] plays.
    Effect,
}

/// The value of [`Param::Offset`] that adds nothing.
pub const NO_OFFSET: u16 = 1 << 15;

/// How much an offset adds. The whole range is 65535.
pub fn offset_of(value: u16) -> i32 {
    (i32::from(value) - i32::from(NO_OFFSET)) * 2
}

/// The value for an offset by this part of the range, from -1 to 1.
pub fn offset_by(part: f64) -> u16 {
    let value = f64::from(NO_OFFSET) + part * FULL / 2.0;
    value.round().clamp(0.0, FULL) as u16
}

pub fn is_offset(name: &str) -> bool {
    name.ends_with(".offset")
}

const PARAMS: [(Param, &str); 12 + MAX_STEPS] = [
    (Param::Amount, "amount"),
    (Param::To, "to"),
    (Param::Form, "form"),
    (Param::Speed, "speed"),
    (Param::Phase, "phase"),
    (Param::Beats, "beats"),
    (Param::Width, "width"),
    (Param::Offset, "offset"),
    (Param::Steps, "steps"),
    (Param::Next(2), "to2"),
    (Param::Next(3), "to3"),
    (Param::Next(4), "to4"),
    (Param::Sizeby, "sizeby"),
    (Param::Speedby, "speedby"),
    (Param::Master, "master"),
    (Param::Effect, "effect"),
];

impl Param {
    /// Where it is in [`Params`].
    pub const fn index(self) -> usize {
        match self {
            Param::Amount => 0,
            Param::To => 1,
            Param::Form => 2,
            Param::Speed => 3,
            Param::Phase => 4,
            Param::Beats => 5,
            Param::Width => 6,
            Param::Offset => 7,
            Param::Steps => 8,
            // `to2` is the first after those.
            Param::Next(number) => 7 + number as usize,
            // After the last step.
            Param::Sizeby => 8 + MAX_STEPS,
            Param::Speedby => 9 + MAX_STEPS,
            Param::Master => 10 + MAX_STEPS,
            Param::Effect => 11 + MAX_STEPS,
        }
    }

    /// The value of a step, counted from 0.
    fn step(step: usize) -> Param {
        match step {
            0 => Param::To,
            _ => Param::Next(step as u8 + 1),
        }
    }

    /// Whether it is where an effect goes: `to`, `to2` and so on.
    pub fn is_goal(self) -> bool {
        matches!(self, Param::To | Param::Next(_))
    }

    /// The value that it has on this attribute if nothing sets it. An offset,
    /// and a step of pan or tilt, then move nothing.
    pub fn unset(self, attribute: &str) -> u16 {
        if self == Param::Offset || (self.is_goal() && is_position(attribute)) {
            NO_OFFSET
        } else {
            0
        }
    }

    /// The name of this value for an attribute, such as `dimmer.speed`.
    pub fn of(self, attribute: &str) -> String {
        let name = PARAMS.iter().find(|(p, _)| *p == self).map_or("", |p| p.1);
        format!("{attribute}.{name}")
    }

    /// Whether a change of this value fades. The others change at once.
    pub fn fades(self) -> bool {
        self.is_goal() || matches!(self, Param::Amount | Param::Offset)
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
    /// Through `to`, `to2` and so on, each for an equal part of the cycle.
    Steps,
    /// As far towards `to` as the variable in `sizeby` says, whatever the time.
    Follow,
    /// The effect of the library with the number in `effect`.
    Library,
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
            4 => Form::Steps,
            5 => Form::Follow,
            6 => Form::Library,
            _ => Form::Sine,
        }
    }

    /// The part of the way to `to`, 0 to 1, at `phase` (0 to 1). [`Form::Steps`]
    /// has more than one way to go, so it has none here, see [`steps`].
    fn at(self, phase: f64, width: f64) -> f64 {
        let turn = |p: f64| (1.0 - (p * std::f64::consts::TAU).cos()) / 2.0;
        match self {
            Form::Sine => turn(phase),
            Form::Cosine => turn(phase + 0.25),
            Form::Ramp => phase,
            Form::Step => f64::from(u8::from(phase < width)),
            Form::Steps => 0.0,
            // Nor has this, see `library`.
            Form::Library => 0.0,
            // All the way. The size says how far it goes.
            Form::Follow => 1.0,
        }
    }
}

/// Where [`Form::Steps`] is at `phase` (0 to 1). Each of the `count` steps has an
/// equal part of the cycle, and spends `width` of that part (0 to 1) moving there
/// from the one before.
fn steps(phase: f64, width: f64, count: usize, step: impl Fn(usize) -> f64) -> f64 {
    let at = phase * count as f64;
    let mut from = step(count - 1);
    for n in 0..count {
        let to = step(n);
        let into = at - n as f64;
        if into < 1.0 {
            let gone = if into < width { into / width } else { 1.0 };
            return from + (to - from) * gone;
        }
        from = to;
    }
    from
}

/// A tempo that effects can follow: that of one speed master.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Beat {
    /// Beats since the start, at `at_us`.
    position: f64,
    at_us: i64,
    /// Hundredths of a beat per minute, always above 0.
    tempo: u16,
    /// Still to be added, evenly over the next `window` beats. Never less than
    /// `-window`, so time never runs backwards.
    correction: f64,
    /// Above 0, at most 1. A state from before has none, which is one beat.
    #[serde(default = "one_beat")]
    window: f64,
    /// How many beats earlier the count was until [`Beat::restart`].
    moved: f64,
}

pub const DEFAULT_TEMPO: u16 = 12_000;

fn one_beat() -> f64 {
    1.0
}

impl Beat {
    pub fn new(tempo: u16) -> Beat {
        Beat {
            position: 0.0,
            at_us: 0,
            tempo: tempo.max(1),
            correction: 0.0,
            window: one_beat(),
            moved: 0.0,
        }
    }

    pub fn tempo(&self) -> u16 {
        self.tempo
    }

    /// Whole numbers are beats.
    pub fn position_at(&self, now_us: i64) -> f64 {
        let beats = self.beats_since(now_us);
        let done = (beats / self.window).clamp(0.0, 1.0);
        self.position + beats + self.correction * done
    }

    /// Without the correction.
    fn beats_since(&self, now_us: i64) -> f64 {
        let minutes = now_us.saturating_sub(self.at_us) as f64 / 60e6;
        minutes * f64::from(self.tempo) / SPEED_UNIT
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
        self.window = one_beat();
        self.at_us = now_us;
        self.tempo = tempo.max(1);
    }

    /// There is a beat now. The effects get there during the next beat.
    pub fn align(&mut self, now_us: i64) {
        self.position = self.position_at(now_us);
        self.at_us = now_us;
        self.correction = self.position.round() - self.position;
        self.window = one_beat();
    }

    /// Take the tempo of a source without a jump, and get to its `place` during
    /// the next beat, by the shortest way. The place counts within so many beats.
    ///
    /// Calls during that beat do not put its end off, or a source that says often
    /// where it is would never be reached. Only what differs from the way it is
    /// on gets time of its own, a beat for each beat of it and at most one.
    /// One more than a beat ahead of its source waits for it, and then goes on
    /// towards it with the next call.
    pub fn follow(&mut self, tempo: u16, place: f64, within: f64, now_us: i64) {
        let beats = self.beats_since(now_us);
        let left = self.window - beats;
        let undone = self.correction * (left / self.window).clamp(0.0, 1.0);
        self.position = self.position_at(now_us);
        self.at_us = now_us;
        self.tempo = tempo.max(1);
        let ahead = (place - self.position).rem_euclid(within);
        let short = if ahead > within / 2.0 {
            ahead - within
        } else {
            ahead
        };
        // Less is only what rounding leaves at the end.
        self.window = if left > 1e-6 {
            left.max((short - undone).abs().min(1.0)).min(1.0)
        } else {
            one_beat()
        };
        self.correction = short.max(-self.window);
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

/// Mixes all bits of `x` into all bits of the result (the end of SplitMix64).
/// No two `x` give the same.
fn mix(x: u64) -> u64 {
    let x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// A number from 0 up to, but not, 1 for the lamp at `place` in the order, in
/// this turn. `purpose` tells numbers for different things apart. The same four
/// always give the same number, on every computer. Stored shows look as these
/// numbers say, so they must not change.
pub fn random(seed: u64, turn: u64, place: u32, purpose: u32) -> f64 {
    let bits = mix(mix(mix(mix(seed) ^ turn) ^ u64::from(place)) ^ u64::from(purpose));
    // 53 bits fit an f64 exactly.
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

/// Enough to mix any number of lamps that there can be.
const ROUNDS: u64 = 64;

/// Where the lamp at `place` of `n` is in a random order of them, for this seed
/// and turn. The places 0 to `n - 1` each come once. A `place` of `n` or more
/// counts from the start again, and with no lamps it is 0.
///
/// This is the swap-or-not shuffle: in each round a lamp may change places with
/// one partner, so no list of them is needed. Like [`random`], it must not change.
pub fn random_place(seed: u64, turn: u64, place: u32, n: u32) -> u32 {
    if n == 0 {
        return 0;
    }
    // Apart from the numbers of `random`.
    let key = mix(mix(!seed) ^ turn);
    let n = u64::from(n);
    let mut at = u64::from(place) % n;
    for round in 0..ROUNDS {
        let drawn = mix(key ^ round);
        // Below `n`, from the high bits.
        let sum = ((u128::from(drawn) * u128::from(n)) >> 64) as u64;
        let partner = (sum + n - at) % n;
        // Both of a pair ask the same, so they swap or neither does.
        if mix(drawn ^ (1 << 32 | at.max(partner))) >> 63 == 1 {
            at = partner;
        }
    }
    at as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Clock {
    /// Position in the cycle at `at_us`, 0 to 1.
    phase: f64,
    at_us: i64,
    speed: u16,
    beats: u16,
    /// Whether it went through steps at the last update.
    #[serde(default)]
    steps: bool,
    /// Where in [`SpeedMasters`] the beat is that it follows with `beats`. A
    /// state from an engine with one beat has none, which is the first.
    #[serde(default)]
    master: u8,
    /// Whole turns at `at_us`. A state from an engine that did not count them has
    /// none, which is 0.
    #[serde(default)]
    turns: u64,
    /// With `beats`, the cycle of the beat that was turn 0. It only changes when
    /// the count of the cycles does, not from one update to the next.
    #[serde(default)]
    origin: Option<i64>,
    /// For a library effect with a time: how long a turn takes at a `speed` of
    /// [`AS_IT_IS`]. 0 for all others, whose `speed` is turns per minute.
    #[serde(default, skip_serializing_if = "is_zero")]
    cycle_us: i64,
    /// The number of the library effect that it plays, 0 for all others.
    #[serde(default, skip_serializing_if = "is_no_effect")]
    effect: u16,
    /// Where the light was when it went over to this library effect from
    /// another one. Its first turn starts there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<u16>,
    /// Its place in the order and how many places there were at the last
    /// update. 0 for all but library effects, as are those below.
    #[serde(default)]
    place: u16,
    #[serde(default)]
    places: u16,
    /// When the library effect started here.
    #[serde(default)]
    start_us: i64,
    /// What a new seed is made from: when the command was given that started it,
    /// or those that it fell in with.
    #[serde(default)]
    seed_us: i64,
    /// Turns that those that it fell in with had done before that.
    #[serde(default)]
    lead: u64,
    /// With `beats` and a run that ends: the cycle of the beat, with its part,
    /// that was its start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    began: Option<f64>,
}

fn is_no_effect(number: &u16) -> bool {
    *number == 0
}

fn is_zero(us: &i64) -> bool {
    *us == 0
}

impl Clock {
    /// The cycles of its beat so far, with `beats`.
    fn cycles_at(&self, now_us: i64, masters: &SpeedMasters) -> f64 {
        let beat = masters.get(usize::from(self.master));
        let beat = beat.unwrap_or(&masters[0]);
        beat.cycles_at(now_us, f64::from(self.beats) / 100.0)
    }

    /// With a speed of its own, the cycles since the one that it was in at `at_us`.
    fn own_cycles_at(&self, now_us: i64) -> f64 {
        let since = now_us.saturating_sub(self.at_us) as f64;
        if self.cycle_us > 0 {
            let rate = f64::from(self.speed) / f64::from(AS_IT_IS);
            return self.phase + since * rate / self.cycle_us as f64;
        }
        self.phase + since / 60e6 * f64::from(self.speed) / SPEED_UNIT
    }

    /// The cycles since its start, if it counts from there on the beat.
    fn since_began(&self, now_us: i64, masters: &SpeedMasters) -> Option<f64> {
        let began = self.began.filter(|_| self.beats > 0)?;
        Some((self.cycles_at(now_us, masters) - began).max(0.0))
    }

    fn phase_at(&self, now_us: i64, masters: &SpeedMasters) -> f64 {
        if let Some(since) = self.since_began(now_us, masters) {
            return since.rem_euclid(1.0);
        }
        if self.beats > 0 {
            return self.cycles_at(now_us, masters).rem_euclid(1.0);
        }
        self.own_cycles_at(now_us).rem_euclid(1.0)
    }

    /// Whole turns since the effect started.
    fn turns_at(&self, now_us: i64, masters: &SpeedMasters) -> u64 {
        if self.beats == 0 {
            // Never below 0, and the cast stops at the ends.
            let more = self.own_cycles_at(now_us).floor() as i64;
            return self.turns.saturating_add_signed(more);
        }
        if let Some(since) = self.since_began(now_us, masters) {
            return since as u64;
        }
        let Some(origin) = self.origin else {
            return self.turns;
        };
        let cycle = self.cycles_at(now_us, masters).floor() as i64;
        u64::try_from(cycle.saturating_sub(origin)).unwrap_or(0)
    }

    /// Go on from so many cycles after the start, with `beats`.
    fn begin_at(&mut self, cycles: f64, now_us: i64, masters: &SpeedMasters) {
        self.began = Some(self.cycles_at(now_us, masters) - cycles);
        self.origin = None;
    }

    /// What a library effect is told about it.
    fn now(&self, now_us: i64, masters: &SpeedMasters) -> library::Now {
        library::Now {
            turns: self.turns_at(now_us, masters),
            phase: self.phase_at(now_us, masters),
            lead: self.lead,
            start_us: self.start_us,
            seed_us: self.seed_us,
            now_us,
            beats: self.beats > 0,
        }
    }

    /// Count on from `turns`, whatever the number of the cycle that its beat is in.
    fn count_from(&mut self, turns: u64, now_us: i64, masters: &SpeedMasters) {
        self.turns = turns;
        self.origin = (self.beats > 0).then(|| {
            let cycle = self.cycles_at(now_us, masters).floor() as i64;
            cycle.saturating_sub_unsigned(turns)
        });
    }
}

/// The running effects by their place, in order, and where they are in their cycle.
#[derive(Debug, Clone, Default)]
pub struct Clocks(Vec<(u32, Clock)>);

/// [`Clocks`] with names, for another program. Quick to make.
#[derive(Debug, Clone)]
pub enum Kept {
    Here(Arc<Names>, Clocks),
    Read(Vec<(Key, Clock)>),
}

impl Serialize for Kept {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Kept::Read(clocks) => clocks.serialize(s),
            Kept::Here(names, Clocks(clocks)) => {
                let named = clocks.iter();
                s.collect_seq(named.filter_map(|(p, c)| Some((names.at(*p as usize)?, c))))
            }
        }
    }
}

impl<'de> Deserialize<'de> for Kept {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Kept, D::Error> {
        Vec::deserialize(d).map(Kept::Read)
    }
}

/// What effects that can fall in with each other have in common: their speed,
/// `speedby`, library effect and its time.
type Alike = (u16, u16, u16, i64);

/// Steps of pan and of tilt on the same unit, with the same speed and
/// `speedby`, are at the same place in their cycle. One that had other steps before follows the one
/// that has been stepping, or else tilt follows pan. With beats their place
/// comes from the beat, so they are together on the same speed master.
fn run_together(next: &mut [(u32, Clock)], kinds: &[Alike], stepped: &[bool], names: &Names) {
    for tilt in 0..next.len() {
        let (place, clock) = next[tilt];
        if !clock.steps || clock.beats > 0 {
            continue;
        }
        let Some((unit, name)) = names.at(place as usize) else {
            continue;
        };
        let (attribute, cell) = cells::plain(name);
        if attribute != "tilt" {
            continue;
        }
        let pan = names.find(unit, &cells::of("pan", cell));
        let pan = pan.and_then(|at| {
            let at = u32::try_from(at).ok()?;
            next.binary_search_by_key(&at, |(p, _)| *p).ok()
        });
        let Some(pan) = pan else {
            continue;
        };
        let other = next[pan].1;
        if !other.steps || other.beats > 0 || kinds[pan] != kinds[tilt] {
            continue;
        }
        match stepped[tilt] && !stepped[pan] {
            true => next[pan].1.phase = clock.phase,
            false => next[tilt].1.phase = other.phase,
        }
    }
}

/// The place of a unit in the order, and how many places there are.
fn place_of(params: &Params) -> library::Place {
    let count = params[Param::Steps.index()].max(1);
    (params[Param::Phase.index()] % count, count)
}

/// Where a library effect has an attribute of the unit at `place`.
fn of_library(
    effect: &library::Ready,
    name: (&str, &str),
    place: library::Place,
    now: library::Now,
    (base, from): (f64, Option<u16>),
    under: &dyn Fn(&str) -> Option<f64>,
) -> Option<f64> {
    effect.level(name, place, now, (base, from.map(f64::from)), under)
}

/// The values that describe an effect, by [`Param`].
pub type Params = [u16; PARAMS.len()];

/// Of an attribute that nothing moves.
pub fn still(attribute: &str) -> Params {
    let mut params = [0; PARAMS.len()];
    for (param, _) in PARAMS {
        params[param.index()] = param.unset(attribute);
    }
    params
}

/// Add the offsets to the values, both by place.
pub fn shift(values: &mut [Option<u16>], running: &Running, defaults: &[u16]) {
    for (place, params) in running {
        let by = offset_of(params[Param::Offset.index()]);
        if by != 0 {
            let at = *place as usize;
            let now = i32::from(values[at].unwrap_or(defaults[at]));
            values[at] = Some((now + by).clamp(0, i32::from(u16::MAX)) as u16);
        }
    }
}

/// Effects in order of the place of the attribute that they move, which is first.
pub type Running = [(u32, Params)];

/// Those that show.
fn showing(running: &Running) -> impl Iterator<Item = &(u32, Params)> {
    running.iter().filter(|(_, p)| p[Param::Amount.index()] > 0)
}

/// A speed of its own, as far as its variable leaves of it.
fn paced(speed: u16, level: u16) -> u16 {
    let full = u32::from(u16::MAX);
    let paced = (u32::from(speed) * u32::from(level) + full / 2) / full;
    u16::try_from(paced).unwrap_or(u16::MAX)
}

impl Clocks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The whole turns of the effect at this place, and where it is in its cycle,
    /// 0 to 1, without the `phase` of the unit.
    pub fn turn_at(&self, place: u32, now_us: i64, masters: &SpeedMasters) -> Option<(u64, f64)> {
        let at = self.0.binary_search_by_key(&place, |(p, _)| *p).ok()?;
        let clock = &self.0[at].1;
        let turns = clock.turns_at(now_us, masters);
        Some((turns, clock.phase_at(now_us, masters)))
    }

    /// The beat of a speed master, by its place in [`SpeedMasters`], starts anew
    /// at `now_us`, which counts its cycles from the start. Turns carry on.
    pub fn restarted(
        &mut self,
        master: usize,
        now_us: i64,
        old: &SpeedMasters,
        new: &SpeedMasters,
    ) {
        let on_it = |c: &Clock| c.beats > 0 && usize::from(c.master) == master;
        for (_, clock) in self.0.iter_mut().filter(|(_, c)| on_it(c)) {
            if let Some(since) = clock.since_began(now_us, old) {
                clock.begin_at(since, now_us, new);
            } else {
                clock.count_from(clock.turns_at(now_us, old), now_us, new);
            }
        }
    }

    pub fn keep(&self, names: &Arc<Names>) -> Kept {
        Kept::Here(names.clone(), self.clone())
    }

    /// Those that have a place in `names`.
    pub fn take(kept: Kept, names: &Names) -> Clocks {
        let place = |unit: &str, attribute: &str| {
            let place = names.find(unit, attribute)?;
            u32::try_from(place).ok()
        };
        let mut clocks: Vec<(u32, Clock)> = match kept {
            Kept::Read(clocks) => clocks
                .into_iter()
                .filter_map(|((unit, attribute), c)| Some((place(&unit, &attribute)?, c)))
                .collect(),
            Kept::Here(old, Clocks(clocks)) => clocks
                .into_iter()
                .filter_map(|(at, c)| {
                    let (unit, attribute) = old.at(at as usize)?;
                    Some((place(unit, attribute)?, c))
                })
                .collect(),
        };
        clocks.sort_by_key(|(place, _)| *place);
        Clocks(clocks)
    }

    /// Start, stop and change the speed of effects. A new one falls in with an
    /// effect that already has its speed and the same `speedby`, whatever the
    /// level of that is, first of all one on the same unit. A library effect
    /// with a run that ends starts at the beginning instead. One that goes from a
    /// library effect to another starts anew, from where the light is with
    /// `values` under it.
    pub fn update(
        &mut self,
        running: &Running,
        (names, values, defaults): (&Names, &[Option<u16>], &[u16]),
        (variables, library): (&Variables, &library::Held),
        (now_us, begun): (i64, &dyn Fn(u32) -> Option<i64>),
        masters: &SpeedMasters,
    ) {
        let mut next = Vec::with_capacity(self.0.len());
        // What each has in common with those that it can fall in with.
        let mut kinds = Vec::with_capacity(self.0.len());
        let mut new = Vec::new();
        // Which of `next` have a run that ends: nothing falls in with those.
        let mut alone = Vec::with_capacity(self.0.len());
        let mut old = self.0.iter().peekable();
        // Which of `next` had steps before.
        let mut stepped = Vec::new();
        for &(place, params) in showing(running) {
            let own = params[Param::Speed.index()];
            let by = params[Param::Speedby.index()];
            let by = if by > VARIABLES { 0 } else { by };
            let speed = paced(own, level_of(variables, by));
            let mut beats = params[Param::Beats.index()];
            let mut master = params[Param::Master.index()];
            let form = Form::from_code(params[Param::Form.index()]);
            // Only the same library effect is of the same kind.
            let (mut number, mut cycle_us, mut ends) = (0, 0, false);
            if form == Form::Library {
                number = params[Param::Effect.index()];
                // One that is not there starts when it comes.
                let Some(effect) = library.get(number) else {
                    continue;
                };
                let (unit, attribute) = names.at(place as usize).unwrap_or_default();
                ends = effect.ends(unit, attribute);
                // A channel of a random effect and a layer of key frames have a
                // cycle of their own.
                match effect.cycle_of(unit, attribute) {
                    Cycle::Time(us) if beats == 0 => cycle_us = us,
                    Cycle::Time(_) => {}
                    Cycle::Beats {
                        beats: its,
                        master: on,
                    } => {
                        beats = if beats == 0 { its } else { beats };
                        master = if master == 0 { on } else { master };
                    }
                }
            }
            let master = speed_master(master) as u8;
            let (order, places) = match number {
                0 => (0, 0),
                _ => place_of(&params),
            };
            while old.next_if(|(p, _)| *p < place).is_some() {}
            let mut clock = Clock {
                phase: 0.0,
                at_us: now_us,
                speed,
                beats,
                steps: form == Form::Steps,
                master,
                turns: 0,
                origin: None,
                cycle_us,
                effect: number,
                from: None,
                place: order,
                places,
                start_us: if number == 0 { 0 } else { now_us },
                seed_us: 0,
                lead: 0,
                began: None,
            };
            if number != 0 {
                let same = old.peek();
                let same = same.filter(|(p, c)| *p == place && c.effect == number);
                clock.seed_us = match same {
                    Some((_, old)) => old.seed_us,
                    None => begun(place).unwrap_or(now_us),
                };
            }
            let mut had = false;
            // What it has counted, and its cycle of the beat if that is as before.
            let mut turns = 0;
            let mut origin = None;
            // The same with the part of a turn, and where it began on the beat.
            let (mut cycles, mut began) = (0.0, None);
            match old.next_if(|(p, _)| *p == place) {
                Some((_, old)) if number == 0 || old.effect == number => {
                    clock.phase = old.phase_at(now_us, masters);
                    clock.from = old.from.filter(|_| number != 0);
                    had = old.steps;
                    turns = old.turns_at(now_us, masters);
                    cycles = turns as f64 + clock.phase;
                    if number != 0 {
                        (clock.start_us, clock.lead) = (old.start_us, old.lead);
                    }
                    if (old.beats, old.master) == (beats, master) {
                        origin = old.origin;
                        began = old.began;
                    }
                }
                // Another library effect starts anew, from where the light is.
                Some((_, old)) if old.effect != 0 => {
                    let at = place as usize;
                    let offset = offset_of(params[Param::Offset.index()]);
                    let base = i32::from(values[at].unwrap_or(defaults[at])) + offset;
                    let base = f64::from(base.clamp(0, i32::from(u16::MAX)));
                    let was = library.get(old.effect).zip(names.at(at));
                    let was = was.and_then(|(effect, name)| {
                        let place = (old.place, old.places);
                        let now = old.now(now_us, masters);
                        let under = |attribute: &str| {
                            let at = names.find(name.0, attribute)?;
                            Some(f64::from(values[at].unwrap_or(defaults[at])))
                        };
                        of_library(effect, name, place, now, (base, old.from), &under)
                    });
                    clock.from = was.map(|v| v.round().clamp(0.0, FULL) as u16);
                }
                // The first library effect after another kind of effect, or a new
                // one. One with a run that ends starts at the beginning.
                _ if ends => {}
                _ => new.push(next.len()),
            }
            if ends && beats > 0 {
                match began {
                    Some(_) => clock.began = began,
                    None => clock.begin_at(cycles, now_us, masters),
                }
            } else {
                match origin {
                    Some(_) => (clock.turns, clock.origin) = (turns, origin),
                    None => clock.count_from(turns, now_us, masters),
                }
            }
            alone.push(ends);
            stepped.push(had);
            next.push((place, clock));
            kinds.push((own, by, number, cycle_us));
        }
        if !new.is_empty() {
            let old = |i: &usize| new.binary_search(i).is_err();
            // The first of all of each kind.
            let mut first: BTreeMap<Alike, f64> = BTreeMap::new();
            // The turns and the seed of the first library effect of each kind
            // on each beat, for those that fall in with it.
            let mut counted = BTreeMap::new();
            let taken = next.iter().enumerate();
            for (i, (_, clock)) in taken.filter(|(i, _)| old(i) && !alone[*i]) {
                if clock.effect != 0 {
                    let turns = clock.turns_at(now_us, masters);
                    let turns = turns.saturating_add(clock.lead);
                    counted
                        .entry((kinds[i], clock.beats, clock.master))
                        .or_insert((turns, clock.seed_us));
                }
                if clock.beats == 0 {
                    first.entry(kinds[i]).or_insert(clock.phase);
                }
            }
            let phase = |&i: &usize| {
                let (place, kind) = (next[i].0, kinds[i]);
                let unit = names.around(place as usize);
                let from = next.partition_point(|(p, _)| (*p as usize) < unit.start);
                let near = next[from..].iter().enumerate();
                let mut near = near
                    .take_while(|(_, (p, _))| (*p as usize) < unit.end)
                    .filter(|(n, (_, c))| {
                        let n = from + n;
                        kinds[n] == kind && c.beats == 0 && old(&n) && !alone[n]
                    });
                let near = near.next().map(|(_, (_, c))| c.phase);
                near.or_else(|| first.get(&kind).copied()).unwrap_or(0.0)
            };
            let phases: Vec<f64> = new.iter().map(phase).collect();
            for (i, phase) in new.into_iter().zip(phases) {
                let clock = &mut next[i].1;
                clock.phase = phase;
                let found = counted.get(&(kinds[i], clock.beats, clock.master));
                if let Some(&(turns, seed_us)) = found {
                    let own = clock.turns_at(now_us, masters);
                    (clock.lead, clock.seed_us) = (turns.saturating_sub(own), seed_us);
                }
            }
        }
        run_together(&mut next, &kinds, &stepped, names);
        self.0 = next;
    }

    /// Replace each value that has an effect, both by place.
    pub fn apply(
        &self,
        values: &mut [Option<u16>],
        running: &Running,
        (names, defaults, snaps): (&Names, &[u16], &[bool]),
        (variables, library): (&Variables, &library::Held),
        now_us: i64,
        masters: &SpeedMasters,
    ) {
        // The clocks are those of the last update.
        let mut clocks = self.0.iter().peekable();
        let running: Vec<(&(u32, Params), Option<&Clock>)> = showing(running)
            .map(|effect| {
                while clocks.next_if(|(p, _)| *p < effect.0).is_some() {}
                let clock = clocks.next_if(|(p, _)| *p == effect.0);
                (effect, clock.map(|(_, c)| c))
            })
            .collect();
        let before = &*values;
        let moved = crew::split(&running, 2000, |running| {
            let each = running.iter().filter_map(|&(&(place, params), clock)| {
                let at = place as usize;
                let value = |p: Param| f64::from(params[p.index()]);
                let part = |p| value(p) / FULL;
                let base = f64::from(before[at].unwrap_or(defaults[at]));
                let form = Form::from_code(params[Param::Form.index()]);
                // One of another library effect says nothing about this one.
                let number = params[Param::Effect.index()];
                let clock = clock.filter(|c| form != Form::Library || c.effect == number);
                let own = clock;
                let clock = clock.map_or(0.0, |c| c.phase_at(now_us, masters));
                let offset = value(Param::Phase) / 65536.0;
                let phase = (clock + offset).rem_euclid(1.0);
                // What snaps only has steps, and is never between two values:
                // the effect is all there or not at all, and it jumps.
                let snap = snaps[at];
                if snap && form != Form::Steps {
                    return None;
                }
                let width = if snap { 0.0 } else { part(Param::Width) };
                let position = names.at(at).is_some_and(|(_, a)| is_position(a));
                let turn = || form.at(phase, value(Param::Width) / 65536.0);
                // From the value underneath to where the effect is.
                let way = match form {
                    Form::Library => {
                        let effect = library.get(number)?;
                        let timing = own.map_or(
                            library::Now {
                                turns: 0,
                                phase: 0.0,
                                lead: 0,
                                start_us: now_us,
                                seed_us: now_us,
                                now_us,
                                beats: false,
                            },
                            |c| c.now(now_us, masters),
                        );
                        let start = (base, own.and_then(|c| c.from));
                        let name = names.at(at)?;
                        let under = |attribute: &str| {
                            let at = names.find(name.0, attribute)?;
                            Some(f64::from(before[at].unwrap_or(defaults[at])))
                        };
                        let place = place_of(&params);
                        of_library(effect, name, place, timing, start, &under)? - base
                    }
                    Form::Steps => {
                        let count = usize::from(params[Param::Steps.index()]);
                        let count = count.clamp(2, MAX_STEPS);
                        steps(phase, width, count, |n| {
                            let step = params[Param::step(n).index()];
                            if position {
                                f64::from(offset_of(step))
                            } else {
                                f64::from(step) - base
                            }
                        })
                    }
                    Form::Follow if position => f64::from(offset_of(params[Param::To.index()])),
                    _ if position => (turn() - 0.5) * FULL,
                    _ => turn() * (part(Param::To) * FULL - base),
                };
                // Not before now: at a level of 0 the cycle still goes on.
                let level = level_of(variables, params[Param::Sizeby.index()]);
                let size = part(Param::Amount) * (f64::from(level) / FULL);
                // What snaps is all there or not at all.
                let size = match snap {
                    true if size <= 0.5 => return None,
                    true => 1.0,
                    false => size,
                };
                let out = base + way * size;
                Some((at, out.round().clamp(0.0, FULL) as u16))
            });
            each.collect::<Vec<_>>()
        });
        for (at, v) in moved.into_iter().flatten() {
            values[at] = Some(v);
        }
    }
}
