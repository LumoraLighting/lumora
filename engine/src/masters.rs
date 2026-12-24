//! Masters: faders that hold something back, wherever it comes from.
//!
//! The grand master and blackout are over all dimmers but those that are free of them.
//! Besides these there can be any number of masters. Each does one thing, see [`Does`].
//!
//! A master can be under another one that counts in the same way, which then holds it
//! back too. Where several are over the same, all of them count.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::cells;
use crate::cues;
use crate::effects::{Param, Params};
use crate::profile::DIMMER;
use crate::shown::Names;

const FULL: u16 = u16::MAX;

/// Where a master for speed or rate changes nothing: 100 %, in hundredths of a percent.
pub const AS_IT_IS: u16 = 10_000;

/// By the id of the master.
pub type Levels = BTreeMap<String, u16>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Does {
    /// Holds back values that are sent, after effects. A dimmer goes to 0 and all else
    /// to its default, so colours go to white on a lamp that mixes with cyan, magenta
    /// and yellow. What does not fade changes at half.
    #[default]
    Values,
    /// Holds back how much effects move.
    Effects,
    /// Holds back the levels of cue lists.
    Lists,
    /// How fast effects with a speed of their own go. The others follow the beat.
    Speed,
    /// How fast cues go: their fades, delays and follow times, when they start.
    Rate,
}

impl Does {
    /// Whether it goes over 100 %, and slower or faster in place of down.
    pub fn is_pace(self) -> bool {
        matches!(self, Does::Speed | Does::Rate)
    }

    /// The level that changes nothing.
    pub fn rest(self) -> u16 {
        if self.is_pace() {
            AS_IT_IS
        } else {
            FULL
        }
    }

    pub fn is_for_lists(self) -> bool {
        matches!(self, Does::Lists | Does::Rate)
    }

    fn both(self, a: u16, b: u16) -> u16 {
        let out = u32::from(a) * u32::from(b) / u32::from(self.rest());
        u16::try_from(out).unwrap_or(FULL)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Master {
    pub does: Does,
    /// Attributes and groups of them, as in [`cues::GROUPS`]. `None` is all.
    pub parts: Option<BTreeSet<String>>,
    /// Ids of units and cells. `None` is all.
    pub units: Option<BTreeSet<String>>,
    /// For those over cue lists. `None` is all.
    pub lists: Option<BTreeSet<u64>>,
    /// The one that this is under.
    pub under: Option<String>,
}

impl Master {
    /// Whether it is over this attribute, which can be one of a cell.
    pub fn is_over(&self, unit: &str, name: &str) -> bool {
        if self.does.is_for_lists() {
            return false;
        }
        let (attribute, cell) = cells::plain(name);
        let parts = self.parts.as_ref();
        let group = cues::group_of(&attribute);
        parts.is_none_or(|p| p.contains(&attribute) || p.contains(group))
            && self.units.as_ref().is_none_or(|all| {
                let whole = all.contains(unit);
                whole || cell.is_some_and(|c| all.contains(&cells::id(unit, Some(c))))
            })
    }

    pub fn is_over_list(&self, list: u64) -> bool {
        self.does.is_for_lists() && self.lists.as_ref().is_none_or(|all| all.contains(&list))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Masters {
    pub all: BTreeMap<String, Master>,
    /// Units that the grand master does not hold back.
    pub free: BTreeSet<String>,
    /// Units that stay in a blackout.
    pub lit: BTreeSet<String>,
}

/// Where a value goes when a master is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Dark,
    Home,
    /// The same without a fade.
    Snap,
}

/// Masters with their levels, and the places in a rig that they are over.
#[derive(Debug, Clone, Default)]
pub struct Holding {
    masters: Masters,
    /// Only those that change something.
    levels: Levels,
    /// The same with the masters that they are under.
    gains: Levels,
    values: Vec<(String, Vec<(u32, Way)>)>,
    /// Those for effects and speed, each in order of place.
    effects: Vec<(String, Does, Vec<u32>)>,
    free: BTreeSet<usize>,
    lit: BTreeSet<usize>,
}

impl Holding {
    pub fn masters(&self) -> &Masters {
        &self.masters
    }

    /// Those that are not at rest.
    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    /// Those that stay and do the same keep their levels. Call [`Holding::reach`] next.
    pub fn set(&mut self, masters: Masters) {
        let old = std::mem::replace(&mut self.masters, masters).all;
        let all = &self.masters.all;
        self.levels.retain(|id, _| {
            let pace = |m: &Master| m.does.is_pace();
            all.get(id).map(pace) == old.get(id).map(pace)
        });
        self.weigh();
    }

    /// Whether there is such a master.
    pub fn set_level(&mut self, id: &str, level: u16) -> bool {
        let Some(m) = self.masters.all.get(id) else {
            return false;
        };
        if level == m.does.rest() {
            self.levels.remove(id);
        } else {
            self.levels.insert(id.to_string(), level);
        }
        self.weigh();
        true
    }

    fn weigh(&mut self) {
        let all = &self.masters.all;
        let gain = |(id, m): (&String, &Master)| {
            let (mut gain, mut next) = (m.does.rest(), Some(id));
            let mut seen = BTreeSet::new();
            // One that is under itself stops there.
            while let Some(id) = next.filter(|id| seen.insert(*id)) {
                let Some(over) = all.get(id) else { break };
                if over.does.is_pace() != m.does.is_pace() {
                    break;
                }
                if let Some(&level) = self.levels.get(id) {
                    gain = m.does.both(gain, level);
                }
                next = over.under.as_ref();
            }
            (gain != m.does.rest()).then(|| (id.clone(), gain))
        };
        self.gains = all.iter().filter_map(gain).collect();
    }

    /// Find the places. `snaps` tells which attributes do not fade.
    pub fn reach(&mut self, names: &Names, snaps: impl Fn(&str, &str) -> bool) {
        let masters = &self.masters;
        let dimmers = |units: &BTreeSet<String>| {
            let found = units.iter().filter_map(|u| names.find(u, DIMMER));
            found.collect()
        };
        (self.free, self.lit) = (dimmers(&masters.free), dimmers(&masters.lit));
        self.values.clear();
        self.effects.clear();
        for (id, m) in masters.all.iter().filter(|(_, m)| !m.does.is_for_lists()) {
            let over = (0..names.len()).filter_map(|at| {
                let (unit, name) = names.at(at)?;
                m.is_over(unit, name).then_some((at as u32, unit, name))
            });
            if m.does != Does::Values {
                let at = over.map(|(at, ..)| at).collect();
                self.effects.push((id.clone(), m.does, at));
                continue;
            }
            let over = over.filter_map(|(at, unit, name)| {
                let way = match cells::plain(name) {
                    (a, None) if a == DIMMER => Way::Dark,
                    // That of the whole unit scales it already.
                    (a, Some(_)) if a == DIMMER => {
                        let whole = names.find(unit, DIMMER).is_some() && m.is_over(unit, DIMMER);
                        if whole {
                            return None;
                        }
                        Way::Dark
                    }
                    _ if snaps(unit, name) => Way::Snap,
                    _ => Way::Home,
                };
                Some((at, way))
            });
            self.values.push((id.clone(), over.collect()));
        }
    }

    /// Hold back all but the dimmers under the grand master.
    pub fn hold(&self, out: &mut [Option<u16>], defaults: &[u16]) {
        for (id, places) in &self.values {
            let Some(&gain) = self.gains.get(id) else {
                continue;
            };
            for &(at, way) in places {
                let at = at as usize;
                let home = defaults[at];
                let v = out[at].unwrap_or(home);
                out[at] = Some(match way {
                    Way::Dark => part(v, gain),
                    Way::Home if v >= home => home + part(v - home, gain),
                    Way::Home => home - part(home - v, gain),
                    Way::Snap if gain > FULL / 2 => v,
                    Way::Snap => home,
                });
            }
        }
    }

    /// The grand master, and blackout.
    pub fn darken(
        &self,
        out: &mut [Option<u16>],
        (defaults, dimmers): (&[u16], &[usize]),
        (grand, blackout): (u16, bool),
    ) {
        if grand == FULL && !blackout {
            return;
        }
        for &at in dimmers {
            let level = match blackout && !self.lit.contains(&at) {
                true => 0,
                false if self.free.contains(&at) => FULL,
                false => grand,
            };
            if level < FULL {
                out[at] = Some(part(out[at].unwrap_or(defaults[at]), level));
            }
        }
    }

    /// Effects as far, and as fast, as the masters let them.
    pub fn damp(&self, running: &mut [(u32, Params)]) {
        for (id, does, places) in &self.effects {
            let Some(&gain) = self.gains.get(id) else {
                continue;
            };
            let param = match does {
                Does::Speed => Param::Speed,
                _ => Param::Amount,
            };
            for (at, params) in running.iter_mut() {
                if places.binary_search(at).is_ok() {
                    let v = &mut params[param as usize];
                    *v = does.both(*v, gain);
                }
            }
        }
    }

    /// What is left of the level of a cue list, or how fast its cues go.
    pub fn for_list(&self, does: Does, list: u64) -> u16 {
        let gains = self.gains.iter();
        gains.fold(does.rest(), |level, (id, &gain)| {
            let m = self.masters.all.get(id);
            match m.is_some_and(|m| m.does == does && m.is_over_list(list)) {
                true => does.both(level, gain),
                false => level,
            }
        })
    }
}

/// As the grand master has always counted.
fn part(v: u16, level: u16) -> u16 {
    (u32::from(v) * u32::from(level) / u32::from(FULL)) as u16
}
