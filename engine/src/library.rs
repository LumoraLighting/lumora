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
//! that none of its actions has a level for, or on one that snaps.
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
//! # Order, run, grouping and trail
//!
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

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::cells;
use crate::cues::MAX_TIME_US;
use crate::effects::{random_place, SPEED_MASTERS};

pub const MAX_EFFECTS: usize = 1000;
pub const MIN_ACTIONS: usize = 2;
pub const MAX_ACTIONS: usize = 50;
/// Attributes with a level in one action.
pub const MAX_LEVELS: usize = 64;
/// Levels for single units in all effects together.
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
    if action.levels.len() > MAX_LEVELS {
        return Err(format!("an action has at most {MAX_LEVELS} levels"));
    }
    for (attribute, level) in &action.levels {
        check_name(attribute)?;
        if let Level::Units(units) = level {
            *unit_levels = unit_levels.saturating_add(units.len());
            if *unit_levels > MAX_UNIT_LEVELS {
                return Err(format!(
                    "there are at most {MAX_UNIT_LEVELS} levels for single units"
                ));
            }
            units.keys().try_for_each(|unit| check_name(unit))?;
        }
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
        let fits = match effect.cycle {
            Cycle::Time(us) => (1..=MAX_CYCLE_US).contains(&us),
            Cycle::Beats { beats, master } => {
                beats > 0 && (1..=SPEED_MASTERS).contains(&usize::from(master))
            }
        };
        if !fits {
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
        let Kind::Absolute(actions) = &effect.kind;
        if !(MIN_ACTIONS..=MAX_ACTIONS).contains(&actions.len()) {
            return Err(wrong(format!(
                "it has {MIN_ACTIONS} to {MAX_ACTIONS} actions"
            )));
        }
        for action in actions {
            check_action(action, &mut unit_levels).map_err(wrong)?;
        }
    }
    Ok(())
}

/// An action that has a level for an attribute. Times are parts of the cycle.
#[derive(Debug)]
struct Move {
    at: f64,
    fade: f64,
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
}

/// Start, time to fade and level of an action that a unit has for an attribute.
type Step = (f64, f64, f64);

/// What an attribute of a unit does, at least one step.
struct Course<'a>(&'a [Step]);

impl Course<'_> {
    fn first(&self) -> f64 {
        self.0[0].0
    }

    /// From the start of one to that of the next.
    fn lasts(&self, i: usize) -> f64 {
        match self.0.get(i + 1) {
            Some(next) => next.0 - self.0[i].0,
            None => 1.0 - self.0[i].0 + self.first(),
        }
    }

    /// Where a fade from `from` is after so much of the cycle.
    fn gone(from: f64, (_, fade, to): Step, time: f64) -> f64 {
        let part = if time < fade { time / fade } else { 1.0 };
        from + (to - from) * part
    }

    /// Where the light is at `phase` of the cycle, from the first step on, of a
    /// pass that started at `x`. At the `end` of a pass that stops there, the
    /// action that starts then does not count.
    fn pass(&self, mut x: f64, phase: f64, end: bool) -> f64 {
        for (i, &step) in self.0.iter().enumerate() {
            let into = phase - step.0;
            let lasts = self.lasts(i);
            let here = into < lasts || (end && into <= lasts + 1e-9);
            if i + 1 == self.0.len() || here {
                return Self::gone(x, step, into.max(0.0));
            }
            x = Self::gone(x, step, lasts);
        }
        x
    }

    /// A pass of this length takes `x` to `kept * x + added`.
    fn part(&self, length: f64) -> (f64, f64) {
        let added = self.pass(0.0, self.first() + length, true);
        // The same with all levels at 0.
        let mut kept = 1.0;
        for (i, &(at, fade, _)) in self.0.iter().enumerate() {
            let into = self.first() + length - at;
            if into <= 1e-9 && i > 0 {
                break;
            }
            let time = into.clamp(0.0, self.lasts(i));
            kept *= 1.0 - Self::gone(0.0, (at, fade, 1.0), time);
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
}

impl Orders {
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

/// An effect, ready to be played.
#[derive(Debug)]
pub(crate) struct Ready {
    pub(crate) cycle: Cycle,
    seed: Seed,
    order: Order,
    pub(crate) run: Run,
    grouping: Grouping,
    trail: Trail,
    /// What each attribute does, in order.
    attributes: BTreeMap<String, Vec<Move>>,
}

impl Ready {
    fn new(effect: &Effect) -> Ready {
        let Kind::Absolute(actions) = &effect.kind;
        let all: i64 = actions.iter().map(Action::duration_us).sum();
        let part = |us: i64| us as f64 / all.max(1) as f64;
        let mut attributes: BTreeMap<String, Vec<Move>> = BTreeMap::new();
        let mut at = 0;
        for action in actions {
            for (attribute, level) in &action.levels {
                let next = Move {
                    at: part(at),
                    fade: part(action.fade_us),
                    // The levels of single units are not copied.
                    level: level.clone(),
                };
                match attributes.get_mut(attribute) {
                    Some(moves) => moves.push(next),
                    None => {
                        attributes.insert(attribute.clone(), vec![next]);
                    }
                }
            }
            at += action.duration_us();
        }
        Ready {
            cycle: effect.cycle,
            seed: effect.seed,
            order: effect.order,
            run: effect.run,
            grouping: effect.grouping,
            trail: effect.trail,
            attributes,
        }
    }

    /// Where the attribute of the unit at `place` is, with `base` under the
    /// effect. `from` is where its first turn starts, if not there. None if the
    /// effect does not move it now. Nothing is allocated here, and the work has
    /// a bound.
    pub(crate) fn level(
        &self,
        name: (&str, &str),
        (place, places): Place,
        now: Now,
        (base, from): (f64, Option<f64>),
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
        };
        let start = from.unwrap_or(base);
        let found = self.course(name, base, |course| match self.trail {
            Trail::Solo => self.solo(&course, orders, now, (base, start)),
            _ if matches!(self.order, Order::Bounce | Order::Random) => {
                self.changing(&course, orders, now, start)
            }
            _ => self.steady(&course, orders.behind(0), now, start),
        });
        found.flatten()
    }

    fn cycles(&self) -> u64 {
        match self.run {
            Run::Cycles(cycles) => u64::from(cycles),
            _ => u64::MAX,
        }
    }

    /// With the same order in each cycle.
    fn steady(&self, course: &Course, behind: f64, now: Now, start: f64) -> Option<f64> {
        let (more, phase) = split(now.phase - behind);
        let turn = now.turns.checked_add_signed(more);
        // The turn of this attribute, which may start later in the cycle.
        let own = turn.and_then(|t| t.checked_sub(u64::from(phase < course.first())));
        match own.is_some_and(|t| t >= self.cycles()) {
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
        let (more, phase) = split(now.phase - course.first());
        let whole = now.turns.saturating_add(now.lead);
        let Some(whole) = whole.checked_add_signed(more) else {
            return Some(start);
        };
        let groups = u64::from(orders.groups);
        let (round, slot) = (whole / groups, whole % groups);
        if round >= self.cycles() {
            return None;
        }
        let own = u64::from(orders.position(round));
        if slot != own {
            return (round == 0 && slot < own).then_some(start);
        }
        let from = if round == 0 { start } else { base };
        Some(course.pass(from, course.first() + phase, false))
    }

    /// With an order that changes from cycle to cycle.
    fn changing(&self, course: &Course, orders: Orders, now: Now, start: f64) -> Option<f64> {
        // An order lasts long enough for all groups to start in it.
        let lasts = orders.delay(orders.groups - 1).floor() as u64 + 1;
        let (more, phase) = split(now.phase - course.first());
        let whole = now.turns.saturating_add(now.lead);
        let Some(whole) = whole.checked_add_signed(more) else {
            return Some(start);
        };
        let mut round = whole / lasts;
        let mut into = (whole % lasts) as f64 + phase;
        let mut next = None;
        let behind = orders.behind(round);
        if into < behind {
            // Still in the order before.
            let Some(before) = round.checked_sub(1) else {
                return Some(start);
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
        let cycles = self.cycles();
        let over = match lasts {
            1 => round >= cycles || (round == cycles - 1 && since >= 1.0),
            _ => {
                let end = orders.behind(0) + cycles as f64 - 1e-9;
                let next = (round as f64 + 1.0) * lasts as f64 + next;
                let waits = gone >= 1.0 && next >= end;
                passes.start() >= end || waits
            }
        };
        if over {
            return None;
        }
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
            let (k, a) = course.part(passes.length());
            added += kept * a;
            kept *= k;
            back += 1;
            if back == LOOK_BACK || kept * f64::from(u16::MAX) < 0.5 {
                break course.settled(start);
            }
        };
        let x = added + kept * first;
        // After the end it waits there.
        let end = gone >= 1.0;
        Some(course.pass(x, course.first() + gone.min(1.0), end))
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
        self.course((unit, attribute), base, |course| {
            course.turn(from.unwrap_or(base), (turn, phase))
        })
    }

    /// Call `with` with what the attribute of the unit does, if anything.
    fn course<T>(
        &self,
        (unit, attribute): (&str, &str),
        base: f64,
        with: impl FnOnce(Course) -> T,
    ) -> Option<T> {
        let cell = cells::split(attribute);
        let moves = self.attributes.get(attribute);
        let moves = moves.or_else(|| self.attributes.get(cell?.0))?;
        let full = f64::from(u16::MAX);
        // The name of the cell as in `cells::id`, without a `String`. One that
        // does not fit cannot be in the levels.
        let mut name = [0; MAX_NAME + 1];
        let cell = cell.and_then(|(_, c)| {
            let mut rest = &mut name[..];
            write!(rest, "{unit}#{c}").ok()?;
            let used = MAX_NAME + 1 - rest.len();
            std::str::from_utf8(&name[..used]).ok()
        });
        let target = |level: &Level| match level {
            Level::Value(v) => Some(f64::from(*v)),
            Level::Units(units) => {
                let own = cell.and_then(|c| units.get(c));
                own.or_else(|| units.get(unit)).map(|&v| f64::from(v))
            }
            Level::Background => Some(base),
            Level::Plus(by) => Some((base + f64::from(*by)).min(full)),
            Level::Minus(by) => Some((base - f64::from(*by)).max(0.0)),
        };
        // Start, time to fade and level of those that this unit has.
        let mut all = [(0.0, 0.0, 0.0); MAX_ACTIONS];
        let mut count = 0;
        let found = moves
            .iter()
            .filter_map(|m| Some((m.at, m.fade, target(&m.level)?)));
        for (slot, found) in all.iter_mut().zip(found) {
            *slot = found;
            count += 1;
        }
        (count > 0).then(|| with(Course(&all[..count])))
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
}
