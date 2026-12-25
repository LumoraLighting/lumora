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
//!   places there are. Place `n` is `n` parts of the cycle behind place 0, and
//!   before its first turn it is where it would be without the effect.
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

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::cells;
use crate::cues::MAX_TIME_US;
use crate::effects::SPEED_MASTERS;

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

/// The effects by their numbers, from 1. A number is never used again.
pub type Library = BTreeMap<u16, Effect>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    pub cycle: Cycle,
    /// For kinds that draw random numbers, see [`crate::effects::random`].
    pub seed: u64,
    pub kind: Kind,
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

/// An effect, ready to be played.
#[derive(Debug)]
pub(crate) struct Ready {
    pub(crate) cycle: Cycle,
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
            attributes,
        }
    }

    /// Where the attribute of this unit is, `phase` (0 to 1) into this `turn`,
    /// with `base` under the effect. `from` is where the first turn starts, if
    /// not there. Without a turn, the unit has not had its first one. None if
    /// the effect does not move it. Nothing is allocated here.
    pub(crate) fn at(
        &self,
        (unit, attribute): (&str, &str),
        (base, from): (f64, Option<f64>),
        (turn, phase): (Option<u64>, f64),
    ) -> Option<f64> {
        let cell = cells::split(attribute);
        let moves = self.attributes.get(attribute);
        let moves = moves.or_else(|| self.attributes.get(cell?.0))?;
        let full = f64::from(u16::MAX);
        let start = from.unwrap_or(base);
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
        let all = &all[..count];
        let (first, last) = (all.first()?, all.last()?);
        // Where a fade from `from` is after so much of the cycle.
        let gone = |from: f64, (_, fade, to): (f64, f64, f64), time: f64| {
            let part = if time < fade { time / fade } else { 1.0 };
            from + (to - from) * part
        };
        // From the start of one to that of the next.
        let lasts = |i: usize| match all.get(i + 1) {
            Some(next) => next.0 - all[i].0,
            None => 1.0 - last.0 + first.0,
        };
        // A whole turn takes `x` to `kept * x + added`.
        let (mut kept, mut added) = (1.0, 0.0);
        for (i, &step) in all.iter().enumerate() {
            let next = gone(added, step, lasts(i));
            kept *= 1.0 - gone(0.0, (0.0, step.1, 1.0), lasts(i));
            added = next;
        }
        // Before the first one, it is still the turn before.
        let early = phase < first.0;
        let turn = turn.and_then(|turn| turn.checked_sub(u64::from(early)));
        let Some(turn) = turn else {
            return Some(start);
        };
        // Where this turn began, on the way from `start` to where all turns
        // begin in the end.
        let settled = match 1.0 - kept > 1e-12 {
            true => added / (1.0 - kept),
            false => start,
        };
        let mut x = settled + f64::powf(kept, turn as f64) * (start - settled);
        let phase = if early { phase + 1.0 } else { phase };
        for (i, &step) in all.iter().enumerate() {
            let into = phase - step.0;
            if i + 1 == all.len() || into < lasts(i) {
                return Some(gone(x, step, into.max(0.0)));
            }
            x = gone(x, step, lasts(i));
        }
        None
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
            seed: 0,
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
