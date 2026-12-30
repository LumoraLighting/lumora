//! Edits cue lists from text commands: select units, set values in the
//! programmer, store them in cues, undo.
//!
//! Units are named by fixture number, values are in percent. Nothing here
//! plays or sends anything; [`crate::runner`] shows the result.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::net::SocketAddrV4;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::actions;
use crate::aim::{aim, direction, floor, Angles, Lamp, Travel};
use crate::apps;
use crate::calendar;
use crate::colour_library;
use crate::controls::{check_input, check_midi, Control, Fader};
use crate::earlier;
use crate::families::{self, Families};
use crate::gels::{Book, Filter, Saved};
use crate::hands::{Entry, Hand, Hands, Values, MAX_NUMBER};
use crate::history::{self, History, Log, Made, Refused, Snapshot, Source, Step};
use crate::keys::{self, Line, Piece};
use crate::locks::{self, Held, Locks, Person, Thing};
use crate::macros::{wait, Recording};
use crate::masters::{Hold, Scope};
use crate::match_selection::{
    by_flags, colour_channels, inverted, is_ink, match_selection, type_of, Matched,
};
use crate::mix;
use crate::mvr;
use crate::objects::{self, About, Marks, Object};
use crate::outside;
use crate::runner::check_show;
use crate::show::{
    self, check_sound_input, common_value, is_curve, own_value, preset_value, speed_number,
    tempo_source, Layers, Level, List, Preset, PresetType, Shared, Show, Variables, CURVES,
    MAX_POINTS, PRIORITIES,
};
use crate::snapshots::{self, Playing};
use crate::songs::{self, Song};
use crate::sound::{Band, Follow, GAIN, MAX_GAIN};
use crate::sun;
use crate::timecode::{self, Rate, Timecode};
use crate::timeline::{self, TimeSource, Timeline};
use crate::trash::{Thrown, What};
use crate::users::{self, Limit, Limits, Names, Part};
use crate::words::Taken;
use lumora_engine::cells;
use lumora_engine::cues::{self, CueList, Direction, Shift, GROUPS, MAX_TIME_US};
use lumora_engine::effects::{self, Form, Param, NO_OFFSET, SPEED_MASTERS, SPEED_UNIT};
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::formula::Formula;
use lumora_engine::library;
use lumora_engine::masters::Does;
use lumora_engine::playback::{Key, Mix, Shape, NORMAL};
use lumora_engine::profile::{Physical, Profile, Transition, Unit as Real};
use lumora_engine::rig::{self, places, Rig, Types, Unit, Units};
use lumora_engine::route::{Protocol, Route, Routes, ARTNET_PORT, SACN_PORT};
use lumora_engine::wire::MAIN;
use serde::Deserialize as _;
use serde_json::json;

/// Effects in the cues: where their values are going.
pub type Running = BTreeMap<Key, u16>;

const NEW_SPEED: f64 = 30.0;
/// Faster movement cannot be seen as a cycle at 40 frames per second.
const MAX_SPEED: f64 = 300.0;
const MAX_NAME: usize = 60;
const MAX_LIST: u64 = 999;
const PLACE_EXAMPLE: &str = "place 1 thru 4 -3 thru 3 0 6";

/// The effect that an attribute has on the selected units.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    /// The unit or cell that this is told from.
    pub of: Target,
    pub name: &'static str,
    /// Percent: the value it moves to, or the size for pan and tilt.
    pub to: f64,
    /// `None` for `follow`, which has no cycle.
    pub bpm: Option<f64>,
    /// Beats for a cycle, if it follows the tempo.
    pub beats: Option<f64>,
    /// The speed master that those of the selected units that go by beats
    /// follow, and 0 if they differ. `None` if none goes by beats.
    pub master: Option<u16>,
    /// `None` if it cannot be told from where the units start.
    pub spread: Option<f64>,
    /// The number of the variable of the size, or of a `follow`, and 0 for
    /// none. `None` if the selected units do not have the same.
    pub size_by: Option<u16>,
    /// Likewise for the speed.
    pub speed_by: Option<u16>,
    /// The name of the library effect, if `name` is `library`.
    pub library: Option<String>,
    /// Its rate in percent. `None` if it is on the beat, so a rate does not
    /// count, and for other effects.
    pub rate: Option<f64>,
}

/// The library effects on the selection.
#[derive(Debug, Default)]
pub struct LibraryOn {
    /// The engine numbers of those that run on all of the selected units.
    pub all: BTreeSet<u16>,
    /// The size and rate in percent of the first that runs, if one does. The
    /// rate is `None` if one is on the beat, as `effect rate` is then refused.
    pub first: Option<(f64, Option<f64>)>,
}

/// The rate of a library effect that is as it was made.
const RATE_AS_MADE: u16 = 10000;
/// The most percent of a rate that a value can hold.
const MAX_RATE: f64 = 655.0;

/// The attributes that a library effect has something for.
fn attributes_of(effect: &library::Effect) -> BTreeSet<String> {
    fn names<V>(of: &BTreeMap<String, V>) -> impl Iterator<Item = &str> {
        of.keys().map(String::as_str)
    }
    let found: Vec<&str> = match &effect.kind {
        library::Kind::Absolute(actions) => actions.iter().flat_map(|a| names(&a.levels)).collect(),
        library::Kind::Step(steps) => {
            let steps = steps.steps.iter();
            steps
                .flat_map(|s| names(&s.on).chain(names(&s.off)))
                .collect()
        }
        library::Kind::Relative(relative) => match &relative.moves {
            library::Moves::Linear(of) => names(of).collect(),
            library::Moves::Focus { .. } => vec!["pan", "tilt"],
            library::Moves::Colour { .. } => vec!["cyan", "magenta", "yellow"],
        },
        library::Kind::Random(channels) => names(channels).collect(),
    };
    found.into_iter().map(str::to_string).collect()
}

/// Ready-made shapes by name. A linear effect has those whose x is the time, and
/// focus and colour those that go around.
fn shape(word: &str, linear: bool) -> Result<library::Shape, String> {
    use library::Shape;
    Ok(match (word, linear) {
        ("sine", true) => Shape::sine(),
        ("triangle", true) => Shape::triangle(),
        ("square", true) => Shape::square_wave(),
        ("saw-up", true) => Shape::saw_up(),
        ("saw-down", true) => Shape::saw_down(),
        ("circle", false) => Shape::circle(),
        ("figure-eight", false) => Shape::figure_eight(),
        ("square", false) => Shape::square(),
        ("line", false) => Shape::line(),
        (_, true) => {
            return Err("a shape here is sine, triangle, square, saw-up or saw-down".into())
        }
        (_, false) => return Err("a shape here is circle, figure-eight, square or line".into()),
    })
}

/// A shape of its own from points as `X,Y`, each in percent from -100 to 100.
fn own_shape(words: &[&str]) -> Result<library::Shape, String> {
    let (least, most) = (library::MIN_POINTS, library::MAX_POINTS);
    if !(least..=most).contains(&words.len()) {
        return Err(format!("a shape has {least} to {most} points"));
    }
    let part = |word: &str| -> Result<i16, String> {
        let n: f64 = word
            .parse()
            .map_err(|_| format!("{word} is not a number"))?;
        match (-100.0..=100.0).contains(&n) {
            true => Ok((n / 100.0 * f64::from(library::POINT_ONE)).round() as i16),
            false => Err(format!("{word} is not from -100 to 100")),
        }
    };
    let point = |word: &&str| -> Result<library::Point, String> {
        let (x, y) = word
            .split_once(',')
            .ok_or_else(|| format!("{word} is not a point, as in -50,100"))?;
        let (x, y) = (part(x)?, part(y)?);
        Ok(library::Point { x, y })
    };
    Ok(library::Shape {
        points: words.iter().map(point).collect::<Result<_, _>>()?,
        smooth: false,
    })
}

/// The cycle of a new effect.
const NEW_CYCLE_US: i64 = 2_000_000;
/// The time of each step of a new step effect.
const NEW_STEP_US: i64 = 500_000;

/// A channel of a new random effect. Units start at places of their own.
fn new_channel(low: u16, high: u16) -> library::Channel {
    library::Channel {
        cycle: library::Cycle::Time(NEW_CYCLE_US / 2),
        speed_variance: 0,
        phase: 0,
        phase_variance: 100,
        moves: false,
        low: low.into(),
        low_variance: 0,
        high: high.into(),
        high_variance: 0,
        ratio: 50,
        ratio_variance: 0,
        attack: 0,
        decay: 0,
    }
}

fn new_effect(kind: library::Kind, cycle_us: i64) -> library::Effect {
    library::Effect {
        cycle: library::Cycle::Time(cycle_us),
        seed: library::Seed::Number(1),
        order: library::Order::default(),
        run: library::Run::default(),
        grouping: library::Grouping::default(),
        trail: library::Trail::default(),
        kind,
    }
}

/// A new effect of a kind that works as it is, for these attributes. `units` are
/// those of the steps.
fn made_effect(
    kind: &str,
    attributes: &[String],
    units: &[String],
) -> Result<library::Effect, String> {
    use library::{Kind, Level, Moves};
    let levels = |level: Level| -> BTreeMap<String, Level> {
        let each = attributes.iter().map(|a| (a.clone(), level.clone()));
        each.collect()
    };
    let relative = |moves, shape| {
        let relative = library::Relative { shape, moves };
        new_effect(Kind::Relative(relative), NEW_CYCLE_US)
    };
    let scale = library::NEW_SCALE;
    Ok(match kind {
        "step" => {
            let steps = units.iter().map(|unit| library::Step {
                units: BTreeSet::from([unit.clone()]),
                step_us: NEW_STEP_US,
                in_us: 0,
                dwell_us: NEW_STEP_US,
                decay_us: 0,
                on: levels(Level::Value(u16::MAX)),
                off: levels(Level::Background),
            });
            let steps = library::Steps {
                steps: steps.collect(),
                ..Default::default()
            };
            new_effect(Kind::Step(steps), NEW_STEP_US * units.len() as i64)
        }
        "absolute" => {
            let action = |level| library::Action {
                fade_us: NEW_CYCLE_US / 2,
                dwell_us: 0,
                step_us: None,
                levels: levels(level),
            };
            let actions = vec![action(Level::Value(0)), action(Level::Background)];
            new_effect(Kind::Absolute(actions), NEW_CYCLE_US)
        }
        "linear" => {
            let scales = attributes.iter().map(|a| (a.clone(), scale)).collect();
            relative(Moves::Linear(scales), library::Shape::sine())
        }
        "focus" => {
            let moves = Moves::Focus {
                pan: scale,
                tilt: scale,
            };
            relative(moves, library::Shape::circle())
        }
        "colour" => {
            let moves = Moves::Colour {
                hue: scale,
                saturation: scale,
            };
            relative(moves, library::Shape::circle())
        }
        "random" => {
            let channels = attributes.iter();
            let channels = channels.map(|a| (a.clone(), new_channel(0, u16::MAX)));
            new_effect(Kind::Random(channels.collect()), NEW_CYCLE_US)
        }
        _ => return Err("a kind is step, absolute, linear, focus, colour or random".into()),
    })
}

fn microseconds(word: &str) -> Result<i64, String> {
    let us = (number(word)? * 1e6).round();
    match (1.0..=MAX_TIME_US as f64).contains(&us) {
        true => Ok(us as i64),
        false => Err("a time is above 0 and at most 24 hours, in seconds".into()),
    }
}

/// A whole number from `least` to `most`, also with `unit` after it.
fn in_range(word: &str, unit: &str, least: i32, most: i32) -> Result<i32, String> {
    let n = number(word.strip_suffix(unit).unwrap_or(word))?;
    let range = f64::from(least)..=f64::from(most);
    match range.contains(&n) {
        true => Ok(n.round() as i32),
        false => Err(format!("{word} is not from {least} to {most}")),
    }
}

fn part_of_100(word: &str) -> Result<u8, String> {
    Ok(in_range(word, "%", 0, 100)? as u8)
}

/// The cycle after `beats N` or `master N`.
fn in_cycle(cycle: library::Cycle, what: &str, word: &str) -> Result<library::Cycle, String> {
    use library::Cycle;
    match (what, cycle) {
        ("beats", cycle) => {
            let hundredths = (number(word)? * 100.0).round();
            if !(1.0..=f64::from(u16::MAX)).contains(&hundredths) {
                return Err("beats are from 0.01 to 655".into());
            }
            let master = match cycle {
                Cycle::Beats { master, .. } => master,
                Cycle::Time(_) => 1,
            };
            let beats = hundredths as u16;
            Ok(Cycle::Beats { beats, master })
        }
        (_, Cycle::Beats { beats, .. }) => {
            let master = word.parse().ok();
            let master = master.filter(|n| (1..=SPEED_MASTERS).contains(&usize::from(*n)));
            let master = master.ok_or_else(|| format!("speed masters are 1 to {SPEED_MASTERS}"))?;
            Ok(Cycle::Beats { beats, master })
        }
        (_, Cycle::Time(_)) => {
            Err("it goes by time, so it has no speed master. Set beats first".into())
        }
    }
}

/// The properties of a channel of a random effect.
const CHANNEL: [&str; 14] = [
    "speed",
    "speed variance",
    "beats",
    "master",
    "phase",
    "phase variance",
    "low",
    "low variance",
    "high",
    "high variance",
    "ratio",
    "ratio variance",
    "attack",
    "decay",
];

fn change_channel(c: &mut library::Channel, what: &str, word: &str) -> Result<(), String> {
    // A movement can go down too.
    let least = if c.moves { -100 } else { 0 };
    let level = || -> Result<i32, String> {
        let n = f64::from(in_range(word, "%", least, 100)?);
        Ok((n / 100.0 * f64::from(u16::MAX)).round() as i32)
    };
    match what {
        "speed" => {
            let bpm = number(word)?;
            if !(bpm > 0.0 && bpm <= MAX_SPEED) {
                return Err(format!("a speed is above 0 and at most {MAX_SPEED} BPM"));
            }
            let us = (60e6 / bpm).round().min(library::MAX_CYCLE_US as f64);
            c.cycle = library::Cycle::Time(us as i64);
        }
        "beats" | "master" => c.cycle = in_cycle(c.cycle, what, word)?,
        "low" => c.low = level()?,
        "high" => c.high = level()?,
        "phase" => c.phase = in_range(word, "deg", 0, 360)? as u16,
        "speed variance" => c.speed_variance = part_of_100(word)?,
        "phase variance" => c.phase_variance = part_of_100(word)?,
        "low variance" => c.low_variance = part_of_100(word)?,
        "high variance" => c.high_variance = part_of_100(word)?,
        "ratio variance" => c.ratio_variance = part_of_100(word)?,
        "ratio" => c.ratio = part_of_100(word)?,
        "attack" => c.attack = part_of_100(word)?,
        _ => c.decay = part_of_100(word)?,
    }
    Ok(())
}

/// The kind of an effect as it is in the file, as `effect N new` names it.
fn kind_of(effect: &serde_json::Value) -> &'static str {
    let kind = &effect["kind"];
    let moves = &kind["Relative"]["moves"];
    if kind.get("Step").is_some() {
        "step"
    } else if kind.get("Absolute").is_some() {
        "absolute"
    } else if kind.get("Random").is_some() {
        "random"
    } else if moves.get("Focus").is_some() {
        "focus"
    } else if moves.get("Colour").is_some() {
        "colour"
    } else {
        "linear"
    }
}

/// What `effect N set` can change in an effect of this kind.
fn properties(kind: &str) -> &'static [&'static str] {
    match kind {
        "step" => &[
            "time", "beats", "master", "order", "run", "seed", "build", "negative",
        ],
        "absolute" => &[
            "time", "beats", "master", "order", "run", "seed", "grouping", "trail",
        ],
        // Each attribute has a cycle of its own, and no order.
        "random" => &["run", "seed", "grouping"],
        _ => &[
            "time", "beats", "master", "order", "run", "seed", "grouping", "trail", "shape",
            "scale",
        ],
    }
}

/// `effect N set ...` on an effect as it is in the file, so that levels that are
/// presets stay. `words` are at least a property and its value.
fn change_effect(effect: &mut serde_json::Value, words: &[&str]) -> Result<(), String> {
    use library::{Grouping, Order, Run, Seed, Trail};
    let read = |e: serde_json::Error| e.to_string();
    let kind = kind_of(effect);
    let has = properties(kind);
    let (what, value) = (words[0], &words[1..]);
    if let Some(channel) = effect["kind"]["Random"].get(what) {
        let rest = value.join(" ");
        let found = CHANNEL.iter().find_map(|&property| {
            let value = rest.strip_prefix(property)?.strip_prefix(' ')?;
            (!value.contains(' ')).then_some((property, value))
        });
        let (property, value) = found.ok_or_else(|| {
            let all = CHANNEL.join(", ");
            format!("{what} takes one of these and its value: {all}")
        })?;
        let mut channel = library::Channel::deserialize(channel).map_err(read)?;
        change_channel(&mut channel, property, value)?;
        effect["kind"]["Random"][what] = json!(channel);
        return Ok(());
    }
    if !has.contains(&what) {
        let mut all = has.join(", ");
        if let Some(channels) = effect["kind"]["Random"].as_object() {
            let names: Vec<&str> = channels.keys().map(String::as_str).collect();
            let (names, each) = (names.join(", "), CHANNEL.join(", "));
            all += &format!(", and for each of its attributes ({names}) {each}");
        }
        let a = if kind == "absolute" { "an" } else { "a" };
        return Err(format!("{a} {kind} effect has no {what}. It has {all}"));
    }
    let word = match value {
        [word] => *word,
        [_, percent] if what == "scale" => percent,
        [_, "cycles"] if what == "run" => value[0],
        _ if what == "shape" => "",
        _ => return Err(format!("{what} takes one value")),
    };
    let switch = || match word {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{what} is on or off")),
    };
    match what {
        "time" => effect["cycle"] = json!(library::Cycle::Time(microseconds(word)?)),
        "beats" | "master" => {
            let cycle = library::Cycle::deserialize(&effect["cycle"]).map_err(read)?;
            effect["cycle"] = json!(in_cycle(cycle, what, word)?);
        }
        "order" => {
            effect["order"] = json!(match word {
                "forward" => Order::Forward,
                "reverse" => Order::Reverse,
                "bounce" => Order::Bounce,
                "random" => Order::Random,
                _ => return Err("an order is forward, reverse, bounce or random".into()),
            })
        }
        "run" => {
            effect["run"] = json!(match value {
                ["on"] => Run::On,
                [n, "cycles"] => {
                    let cycles = n.parse().ok();
                    let cycles = cycles.filter(|n| (1..=library::MAX_CYCLES).contains(n));
                    let most = library::MAX_CYCLES;
                    Run::Cycles(cycles.ok_or_else(|| format!("a run is 1 to {most} cycles"))?)
                }
                _ => Run::Time(microseconds(word)?),
            })
        }
        "seed" => {
            effect["seed"] = json!(match word {
                "new" => Seed::New,
                n => {
                    let n = n.parse().ok();
                    let n = n.filter(|n| (1..=library::MAX_SEED).contains(n));
                    let most = library::MAX_SEED;
                    Seed::Number(n.ok_or_else(|| format!("a seed is from 1 to {most}, or new"))?)
                }
            })
        }
        "grouping" => {
            effect["grouping"] = json!(match word {
                "spread" => Grouping::Spread,
                n => {
                    let n = n.parse().ok().filter(|n| *n > 0);
                    Grouping::Of(n.ok_or("grouping is spread or a number of groups")?)
                }
            })
        }
        "trail" => {
            effect["trail"] = json!(match word {
                "even" => Trail::Even,
                "solo" => Trail::Solo,
                n => Trail::Percent(in_range(n, "%", 0, library::MAX_TRAIL.into())? as u16),
            })
        }
        "build" => effect["kind"]["Step"]["build"] = json!(switch()?),
        "negative" => effect["kind"]["Step"]["negative"] = json!(switch()?),
        _ => {
            let relative = &effect["kind"]["Relative"];
            let mut relative = library::Relative::deserialize(relative).map_err(read)?;
            if what == "shape" {
                let linear = matches!(relative.moves, library::Moves::Linear(_));
                relative.shape = shape(&value.join("-"), linear)?;
            } else {
                let only = (value.len() == 2).then(|| value[0]);
                set_scale(
                    &mut relative.moves,
                    only,
                    level(f64::from(part_of_100(word)?)),
                )?;
            }
            effect["kind"]["Relative"] = json!(relative);
        }
    }
    Ok(())
}

/// `scale PERCENT` for all that a shape moves, or `scale NAME PERCENT` for one.
fn set_scale(moves: &mut library::Moves, only: Option<&str>, scale: u16) -> Result<(), String> {
    let mut all: Vec<(&str, &mut u16)> = match moves {
        library::Moves::Linear(of) => of.iter_mut().map(|(a, s)| (a.as_str(), s)).collect(),
        library::Moves::Focus { pan, tilt } => vec![("pan", pan), ("tilt", tilt)],
        library::Moves::Colour { hue, saturation } => {
            vec![("hue", hue), ("saturation", saturation)]
        }
    };
    if let Some(only) = only {
        if !all.iter().any(|(name, _)| *name == only) {
            let names: Vec<&str> = all.iter().map(|(name, _)| *name).collect();
            return Err(format!(
                "it has no {only} scale. It has {}",
                names.join(", ")
            ));
        }
        all.retain(|(name, _)| *name == only);
    }
    all.into_iter().for_each(|(_, s)| *s = scale);
    Ok(())
}

/// The actions or the steps of an effect as it is in the file.
fn parts_of<'a>(
    effect: &'a mut serde_json::Value,
    part: &str,
) -> Result<&'a mut Vec<serde_json::Value>, String> {
    let kind = &mut effect["kind"];
    let found = match part {
        "action" => kind.get_mut("Absolute"),
        _ => kind.get_mut("Step").and_then(|s| s.get_mut("steps")),
    };
    let found = found.and_then(serde_json::Value::as_array_mut);
    found.ok_or_else(|| "the effect is gone".to_string())
}

/// The times of an action or a step.
const TIMES: [&str; 5] = ["fade_us", "dwell_us", "step_us", "in_us", "decay_us"];

/// From the start of an action or a step to that of the next one.
fn lasts(part: &serde_json::Value) -> i64 {
    let us = |name: &str| part[name].as_i64();
    let both = || us("fade_us").unwrap_or(0) + us("dwell_us").unwrap_or(0);
    us("step_us").unwrap_or_else(both)
}

/// The engine takes the times as parts of the cycle. Make them what they take,
/// so that SECONDS are seconds also after `effect N set time`. A cycle in beats
/// leaves them as parts.
fn in_real_time(effect: &mut serde_json::Value, part: &str) -> Result<(), String> {
    let cycle = effect["cycle"]["Time"].as_i64();
    let parts = parts_of(effect, part)?;
    let all: i64 = parts.iter().map(lasts).sum();
    let Some(cycle) = cycle.filter(|&cycle| cycle != all && all > 0) else {
        return Ok(());
    };
    let by = cycle as f64 / all as f64;
    for one in parts {
        for name in TIMES {
            if let Some(us) = one[name].as_i64().filter(|&us| us > 0) {
                one[name] = json!(((us as f64 * by).round() as i64).max(1));
            }
        }
    }
    Ok(())
}

/// A cycle that goes by time takes as long as its actions or steps.
fn fit_cycle(effect: &mut serde_json::Value, part: &str) -> Result<(), String> {
    if effect["cycle"]["Time"].is_i64() {
        let all: i64 = parts_of(effect, part)?.iter().map(lasts).sum();
        effect["cycle"] = json!(library::Cycle::Time(all.max(1)));
    }
    Ok(())
}

/// `K` or `K thru M` at the start of the words, and the words after it.
fn which_parts<'a>(
    words: &'a [&'a str],
    part: &str,
    most: usize,
) -> Result<(usize, usize, &'a [&'a str]), String> {
    let (first, last, rest) = match words {
        [first, "thru", last, rest @ ..] => (first, last, rest),
        [first, rest @ ..] => (first, first, rest),
        [] => return Err(format!("which {part}?")),
    };
    let number = |word: &str| {
        let n = word.parse().ok().filter(|n| (1..=most).contains(n));
        n.ok_or_else(|| format!("{part}s are numbered from 1 to {most}, not {word}"))
    };
    let (first, last) = (number(first)?, number(last)?);
    if first > last {
        return Err(format!("give the lowest {part} first"));
    }
    Ok((first, last, rest))
}

/// What comes after `background`: nothing, `+10` or `-10`.
fn background(words: &[&str]) -> Result<library::Level, String> {
    use library::Level;
    let wrong = || "after background comes nothing, +PERCENT or -PERCENT".to_string();
    Ok(match words {
        [] => Level::Background,
        [by] => {
            let (more, by) = match (by.strip_prefix('+'), by.strip_prefix('-')) {
                (Some(by), _) => (true, by),
                (_, Some(by)) => (false, by),
                _ => return Err(wrong()),
            };
            let by = level(percent(by)?);
            match more {
                true => Level::Plus(by),
                false => Level::Minus(by),
            }
        }
        _ => return Err(wrong()),
    })
}

/// One value if all are the same, else one for each.
fn level_of(units: BTreeMap<String, u16>) -> library::Level {
    match units.values().next() {
        Some(&v) if units.values().all(|&other| other == v) => library::Level::Value(v),
        _ => library::Level::Units(Arc::new(units)),
    }
}

/// The selected ones that have an effect, by their number in the selection, and
/// the unit and attribute of each value.
type Having<'a> = BTreeMap<usize, Vec<(&'a str, &'a str)>>;

/// Where a preset gives several units the same place in a library effect, as it
/// takes it from another unit, they get places in the order of the selection.
/// `given` are the keys of each selected one.
fn place_again(new: &mut Values, given: &[Vec<Key>], preset: &Preset) {
    let value = |new: &Values, unit: &str, name: String| {
        new.get(&(unit.to_string(), name)).map(|e| e.value)
    };
    // By effect: for each selected one that has it, its attributes.
    let mut effects: BTreeMap<u16, Having> = BTreeMap::new();
    for (at, keys) in given.iter().enumerate() {
        for (unit, name) in keys {
            let Some((attribute, Param::Effect)) = effects::split(name) else {
                continue;
            };
            let form = value(new, unit, Param::Form.of(attribute));
            let number = value(new, unit, name.clone()).unwrap_or(0);
            if form == Some(Form::Library.code()) && number > 0 {
                let of = effects.entry(number).or_default();
                of.entry(at).or_default().push((unit, attribute));
            }
        }
    }
    for of in effects.into_values() {
        let mut places = BTreeSet::new();
        let (mut same, mut borrowed) = (false, false);
        for keys in of.values() {
            let mut own = BTreeSet::new();
            for &(unit, attribute) in keys {
                let phase = Param::Phase.of(attribute);
                borrowed |=
                    !matches!(preset.get(&phase), Some(Level::Each(all)) if all.contains_key(unit));
                own.extend(value(new, unit, phase));
            }
            same |= own.iter().any(|p| places.contains(p));
            places.append(&mut own);
        }
        if !(same && borrowed) {
            continue;
        }
        let count = u16::try_from(of.len()).unwrap_or(u16::MAX);
        for (place, keys) in of.values().enumerate() {
            let place = u16::try_from(place).unwrap_or(u16::MAX);
            for &(unit, attribute) in keys {
                for (p, value) in [(Param::Phase, place), (Param::Steps, count)] {
                    // Not from the preset, so that it does not take them back.
                    let preset = None;
                    new.insert((unit.to_string(), p.of(attribute)), Entry { value, preset });
                }
            }
        }
    }
}

/// The cycle that the effect itself has for this attribute.
fn cycle_in(effect: &library::Effect, attribute: &str) -> library::Cycle {
    let channel = match &effect.kind {
        library::Kind::Random(channels) => {
            let plain = cells::plain(attribute).0;
            channels.get(attribute).or_else(|| channels.get(&*plain))
        }
        _ => None,
    };
    channel.map_or(effect.cycle, |c| c.cycle)
}

/// Whether the effect itself counts this attribute in beats.
fn in_beats(effect: &library::Effect, attribute: &str) -> bool {
    matches!(cycle_in(effect, attribute), library::Cycle::Beats { .. })
}

/// Where unit `i` of `n` starts, so that the first one leads.
fn phase(i: usize, n: usize, spread: f64) -> u16 {
    starts(spread / 100.0 * i as f64 / n.max(1) as f64)
}

/// The phase of one that starts `behind` cycles after the first.
fn starts(behind: f64) -> u16 {
    // Rounded up like the width of a chase, so that the last unit is off when
    // the first one starts. 65536 is the start again.
    ((-behind).rem_euclid(1.0) * 65536.0 - 1e-6).ceil() as u32 as u16
}

/// Units that are this close together, in metres, are at the same place.
const SAME_PLACE_M: f64 = 0.001;

/// What a spread by place goes by.
#[derive(Clone, Copy)]
enum By<'a> {
    /// `along x`, `along y` or `along z`.
    Along(&'a str),
    /// `from X Y Z`: the distance from this point.
    From([f64; 3]),
}

/// How far behind the first each of these is, as a part of the spread. The
/// smallest gets 0, the others are in proportion, and the largest of `n`
/// different ones gets (n - 1) / n. One that is at most [`SAME_PLACE_M`] above
/// the lowest of those at a place is there too, and gets the same.
fn parts(mut at: Vec<(String, f64)>) -> BTreeMap<String, f64> {
    at.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut places: Vec<f64> = Vec::new();
    let mut found = Vec::with_capacity(at.len());
    for (unit, value) in at {
        // What is exactly that far apart is not always so as a float.
        let near = |&place: &f64| value - place <= SAME_PLACE_M + 1e-9;
        if !places.last().is_some_and(near) {
            places.push(value);
        }
        found.push((unit, places.len() - 1));
    }
    let n = places.len();
    let part = |i: usize| match n {
        0 | 1 => 0.0,
        _ => (places[i] - places[0]) / (places[n - 1] - places[0]) * (n - 1) as f64 / n as f64,
    };
    found.into_iter().map(|(unit, i)| (unit, part(i))).collect()
}

/// Where an effect goes in a step, counted from 0: `to`, `to2` and so on.
fn step_param(step: usize) -> Param {
    match step {
        0 => Param::To,
        _ => Param::Next(step as u8 + 1),
    }
}

/// A unit or one of its cells, as something with values.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub unit: String,
    pub cell: Option<u64>,
}

impl Target {
    /// The name that the attribute has here.
    pub fn name(&self, attribute: &str) -> String {
        cells::of(attribute, self.cell)
    }

    pub fn key(&self, attribute: &str) -> Key {
        (self.unit.clone(), self.name(attribute))
    }
}

/// How far a change in a cue goes on.
#[derive(Clone, Copy)]
enum Goes<'a> {
    /// As the list has it.
    Usual,
    /// Until a cue says something else.
    On,
    Only,
    /// To the cue with this number at most.
    To(&'a str),
}

fn values(n: usize) -> String {
    match n {
        1 => "1 value".into(),
        n => format!("{n} values"),
    }
}

/// `only`, `track` or `to CUE` at the end, and the words before it.
fn goes<'a, 'b>(words: &'b [&'a str]) -> (Goes<'a>, &'b [&'a str]) {
    match words {
        [rest @ .., "only"] => (Goes::Only, rest),
        [rest @ .., "track"] => (Goes::On, rest),
        [rest @ .., "to", cue] => (Goes::To(cue), rest),
        words => (Goes::Usual, words),
    }
}

/// Where a change is to stop: the cue after it, and what that has now.
type Stop = Option<(String, Vec<cues::Held>)>;

/// What a cue is to say about something.
enum Say {
    /// As it was in the cue before.
    Nothing,
    Release,
    Values(Vec<u16>),
    /// Changed from what the cue has: how much, as a part of the range, and the
    /// default of the profile, for where it has nothing.
    By(Vec<(f64, u16)>),
}

/// A value with `part` of the range added, which stops at both ends.
fn added(old: u16, part: f64) -> u16 {
    let full = f64::from(u16::MAX);
    (f64::from(old) + part * full).round().clamp(0.0, full) as u16
}

/// For each cue of `ids`, which follow each other in the list: whether a cue up
/// to it says something about each of `keys`. Without a value there, it is then
/// released.
fn spoken_of(cues: &CueList, ids: &[String], keys: &[Key]) -> Vec<Vec<bool>> {
    let mut spoken = BTreeSet::new();
    let mut out = Vec::new();
    // One pass, as this is asked about many cues and units at once.
    for id in cues.order() {
        if out.len() == ids.len() {
            break;
        }
        if let Ok(changes) = cues.changes(&id) {
            spoken.extend(changes.keys());
        }
        if ids.get(out.len()) == Some(&id) {
            out.push(keys.iter().map(|key| spoken.contains(key)).collect());
        }
    }
    out
}

/// `4 units`, `8 cells` or both.
fn amount<'a>(targets: impl IntoIterator<Item = &'a Target>) -> String {
    let (mut units, mut cells) = (0, 0);
    for t in targets {
        match t.cell {
            None => units += 1,
            Some(_) => cells += 1,
        }
    }
    match (units, cells) {
        (_, 0) => format!("{units} units"),
        (0, _) => format!("{cells} cells"),
        _ => format!("{units} units and {cells} cells"),
    }
}

/// The type of each unit in the patch.
#[derive(Clone)]
struct Kinds {
    of: BTreeMap<String, String>,
    /// The unit ids, the one with the lowest number first.
    order: Vec<String>,
    types: Arc<Types>,
}

/// See [`Editor::rig_copy`]. Each does what that of [`Editor`] does.
pub(crate) struct RigCopy {
    units: BTreeMap<u64, String>,
    kinds: Kinds,
}

impl RigCopy {
    pub(crate) fn profile(&self, unit: &str) -> Option<&Profile> {
        self.kinds.profile(unit)
    }

    pub(crate) fn cells(&self, unit: &str) -> &[u64] {
        self.profile(unit).map_or(&[], |p| p.cells())
    }

    pub(crate) fn number(&self, id: &str) -> Option<String> {
        number_of(&self.units, &self.kinds, id)
    }
}

/// The number of a unit or cell, as it is said.
fn number_of(units: &BTreeMap<u64, String>, kinds: &Kinds, id: &str) -> Option<String> {
    let t = kinds.target(id)?;
    let (n, _) = units.iter().find(|(_, u)| **u == t.unit)?;
    Some(match t.cell {
        None => n.to_string(),
        Some(c) => format!("{n}.{c}"),
    })
}

impl Kinds {
    fn new(patch: &Units, types: &Arc<Types>) -> Kinds {
        let units = patch.values();
        Kinds {
            order: patch.values().map(|u| u.fixture.clone()).collect(),
            of: units.map(|u| (u.fixture.clone(), u.kind.clone())).collect(),
            types: types.clone(),
        }
    }

    fn profile(&self, unit: &str) -> Option<&Profile> {
        self.types.get(self.of.get(unit)?)
    }

    fn takes(&self, (unit, name): &Key) -> bool {
        self.profile(unit).is_some_and(|p| rig::takes(p, name))
    }

    fn snaps(&self, unit: &str, name: &str) -> bool {
        let how = self.profile(unit).and_then(|p| p.transition(name));
        how == Some(Transition::Snap)
    }

    /// What a selected id is, if it is still there.
    fn target(&self, id: &str) -> Option<Target> {
        if self.of.contains_key(id) {
            let unit = id.to_string();
            return Some(Target { unit, cell: None });
        }
        let (unit, cell) = cells::from_id(id)?;
        self.profile(unit)?.cells().contains(&cell).then(|| Target {
            unit: unit.to_string(),
            cell: Some(cell),
        })
    }

    /// Where `name` goes for these ids: to the unit, or to all its cells if it
    /// is only there. Each place comes once.
    fn having(&self, ids: &[String], name: &str) -> Vec<Target> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        // Whole units cannot lead to the same place twice.
        let twice = ids.iter().any(|id| !self.of.contains_key(id));
        for t in ids.iter().filter_map(|id| self.target(id)) {
            let Some(profile) = self.profile(&t.unit) else {
                continue;
            };
            let there = |t: &Target| rig::takes(profile, &t.name(name));
            let found = match t.cell {
                None if !there(&t) => {
                    let cells = profile.cells().iter().map(|&c| Target {
                        unit: t.unit.clone(),
                        cell: Some(c),
                    });
                    cells.filter(there).collect()
                }
                _ if there(&t) => vec![t],
                _ => vec![],
            };
            out.extend(
                found
                    .into_iter()
                    .filter(|t| !twice || seen.insert(t.clone())),
            );
        }
        out
    }
}

/// What a preset is as a level of an effect, for an attribute: one value if all
/// units and cells that can have it get the same, else one for each.
fn preset_level(show: &Show, sources: &Sources, id: &str, attribute: &str) -> library::Level {
    let Some(object) = show.presets.get(id) else {
        return library::Level::Units(Arc::default());
    };
    let preset = &object.holds;
    let layers = show.preset_shared(id);
    // Without layers this is for every unit, whatever is patched.
    if let (None, Some(Level::All(v))) = (layers, preset.get(attribute)) {
        let cell = |name: &String| matches!(cells::plain(name), (p, Some(_)) if p == attribute);
        if !preset.keys().any(cell) {
            return library::Level::Value(*v);
        }
    }
    let taking = sources.of(preset, layers);
    let mut units = BTreeMap::new();
    let mut without = false;
    for unit in &sources.kinds.order {
        let Some(profile) = sources.kinds.profile(unit) else {
            continue;
        };
        // `None` if it cannot have it, and then `Some(None)` if it gets none.
        let value = |name: String| {
            let key = (unit.clone(), name);
            sources.kinds.takes(&key).then(|| taking.value(&key))
        };
        let whole = value(attribute.to_string());
        match whole {
            Some(Some(v)) => drop(units.insert(unit.clone(), v)),
            Some(None) => without = true,
            None => {}
        }
        for &cell in profile.cells() {
            match value(format!("{attribute}.{cell}")) {
                // One that is as its unit needs none of its own.
                Some(Some(v)) if whole != Some(Some(v)) => {
                    units.insert(cells::id(unit, Some(cell)), v);
                }
                Some(None) => without = true,
                _ => {}
            }
        }
    }
    match units.values().next() {
        Some(&v) if !without && units.values().all(|&other| other == v) => library::Level::Value(v),
        _ => library::Level::Units(Arc::new(units)),
    }
}

/// On how many attributes of units a preview has something.
fn edited(draft: &Values) -> usize {
    let plain = |(unit, name): &Key| {
        let attribute = effects::split(name).map_or(name.as_str(), |(a, _)| a);
        (unit.clone(), attribute.to_string())
    };
    draft.keys().map(plain).collect::<BTreeSet<_>>().len()
}

/// What is said when effects do not all fit.
pub(crate) fn too_many_levels() -> String {
    format!(
        "there are at most {} levels for single units in all effects",
        library::MAX_UNIT_LEVELS
    )
}

/// See [`Editor::library`]. The engine refuses all of them if there are too many
/// levels for single units, so those that do not fit are not in it.
fn expand(show: &Show, kinds: &Kinds) -> (library::Library, Vec<String>) {
    let mut all = library::Library::new();
    let mut left_out = Vec::new();
    if show.effects.is_empty() {
        return (all, left_out);
    }
    let sources = Sources::new(kinds, &show.families, &show.variables);
    let mut levels = 0;
    for (id, object) in show.effects.iter() {
        let stored = &object.holds;
        let effect = stored.resolve(|id, name| preset_level(show, &sources, id, name));
        let own = show::unit_levels(&effect);
        if levels + own <= library::MAX_UNIT_LEVELS {
            levels += own;
            all.insert(stored.engine_number(), effect);
        } else {
            left_out.push(id.clone());
        }
    }
    (all, left_out)
}

/// What presets give to units, also those that have no value of their own in
/// them.
struct Sources<'a> {
    kinds: &'a Kinds,
    /// The family of each type in the patch that has one. Looked up once, as it
    /// takes reading the profile.
    families: BTreeMap<&'a str, String>,
    /// Whether the show has made variables. An effect of a preset then says
    /// that it goes by none, if it does not name one.
    varied: bool,
}

impl<'a> Sources<'a> {
    fn new(kinds: &'a Kinds, said: &Families, variables: &Variables) -> Sources<'a> {
        let patched: BTreeSet<&str> = kinds.of.values().map(String::as_str).collect();
        let family = |kind: &'a str| {
            let family = families::of(said, kind, kinds.types.get(kind))?;
            Some((kind, family.to_string()))
        };
        let families = patched.into_iter().filter_map(family).collect();
        Sources {
            kinds,
            families,
            varied: variables.any_made(),
        }
    }

    /// `layers` are the shared values, if the preset is recorded in layers.
    fn of<'p>(&'p self, preset: &'p Preset, layers: Option<&'p Layers>) -> Taking<'p> {
        Taking {
            sources: self,
            preset,
            layers,
            found: RefCell::default(),
        }
    }

    fn family(&self, kind: &str) -> Option<&str> {
        self.families.get(kind).map(String::as_str)
    }

    /// The unit that another one takes this attribute from: the one with the
    /// lowest number that has it, of the same type, or else of the same family.
    fn source(&self, preset: &Preset, kind: &str, name: &str) -> Option<&'a str> {
        let gives =
            |other: &String| preset_value(preset, &(other.clone(), name.to_string())).is_some();
        let lowest = |fits: &dyn Fn(&str) -> bool| {
            let mut units = self.kinds.order.iter();
            units.find(|&other| {
                let its = self.kinds.of.get(other);
                its.is_some_and(|k| fits(k)) && gives(other)
            })
        };
        let found = lowest(&|other| other == kind).or_else(|| {
            let own = self.families.get(kind)?;
            lowest(&|other| self.families.get(other) == Some(own))
        });
        found.map(String::as_str)
    }
}

/// What one preset gives while it stays as it is.
struct Taking<'a> {
    sources: &'a Sources<'a>,
    preset: &'a Preset,
    layers: Option<&'a Layers>,
    /// The source by type and attribute name, so that the patch is looked
    /// through once for each, however many units and cues ask.
    found: RefCell<BTreeMap<&'a str, BTreeMap<String, Option<&'a str>>>>,
}

impl<'a> Taking<'a> {
    /// The attributes that the preset can have something for on a unit of this
    /// type. Some of them can come twice.
    fn names<'s>(&'s self, kind: Option<&'s str>) -> impl Iterator<Item = &'a String> + 's {
        let shared = self.layers.zip(kind);
        let shared = shared.map(|(l, kind)| l.names(kind, self.sources.family(kind)));
        self.preset.keys().chain(shared.into_iter().flatten())
    }

    /// What the preset has for a unit or cell: its own value, or else one that
    /// is not its own, for what its type has. Without layers that is the one for
    /// all units or that of another unit. With layers it is that of its type, its
    /// family or all, and never that of another unit. Pan and tilt, also in
    /// effects, belong to each unit, so they are never taken.
    fn value(&self, key: &Key) -> Option<u16> {
        let found = self.held(key).or_else(|| self.no_variable(key))?;
        let (unit, name) = key;
        match effects::split(name) {
            // What snaps gets no effect but steps from a preset, and can be
            // stopped by one.
            Some((a, p)) if p != Param::Offset && self.sources.kinds.snaps(unit, a) => {
                let stops = p == Param::Amount && found == 0;
                let fits = match self.held(&(unit.clone(), Param::Form.of(a))) {
                    Some(form) => form == Form::Steps.code(),
                    // Without a form, only an amount would start something.
                    None => p != Param::Amount,
                };
                (stops || fits).then_some(found)
            }
            _ => Some(found),
        }
    }

    /// What the preset says about a variable of an effect that it has but names
    /// none for: none, so that one from before does not stay.
    fn no_variable(&self, (unit, name): &Key) -> Option<u16> {
        let (attribute, param) = effects::split(name)?;
        if !self.sources.varied || !matches!(param, Param::Sizeby | Param::Speedby) {
            return None;
        }
        self.held(&(unit.clone(), Param::Form.of(attribute)))?;
        Some(0)
    }

    fn held(&self, key: &Key) -> Option<u16> {
        let own = match self.layers {
            Some(_) => own_value(self.preset, key),
            None => preset_value(self.preset, key),
        };
        own.or_else(|| {
            let (unit, name) = key;
            let attribute = effects::split(name).map_or(name.as_str(), |(a, _)| a);
            let kinds = self.sources.kinds;
            if effects::is_position(attribute) || !kinds.takes(key) {
                return None;
            }
            let kind = kinds.of.get(unit)?.as_str();
            if let Some(layers) = self.layers {
                let shared = layers.value(kind, self.sources.family(kind), name);
                return shared.or_else(|| common_value(self.preset, key));
            }
            // What has a value of its own gives one, so no unit that gets this
            // far can be its own source, and the answer is the same for all of
            // its type.
            let mut found = self.found.borrow_mut();
            let names = found.entry(kind).or_default();
            let source = match names.get(name) {
                Some(&source) => source,
                None => {
                    let source = self.sources.source(self.preset, kind, name);
                    names.insert(name.clone(), source);
                    source
                }
            };
            preset_value(self.preset, &(source?.to_string(), name.clone()))
        })
    }
}

/// How many values and how many effects these are.
pub(crate) fn how_many<'a>(keys: impl Iterator<Item = &'a Key>) -> (usize, usize) {
    let (mut values, mut running) = (0, 0);
    for (_, name) in keys {
        match effects::split(name) {
            None | Some((_, Param::Offset)) => values += 1,
            Some((_, Param::Amount)) => running += 1,
            Some(_) => {}
        }
    }
    (values, running)
}

/// Counts for messages, without the many values that make up an effect.
fn count<'a>(keys: impl Iterator<Item = &'a Key>) -> String {
    let (values, running) = how_many(keys);
    match running {
        0 => format!("{values} values"),
        _ if values == 0 => format!("{running} effects"),
        _ => format!("{values} values and {running} effects"),
    }
}

/// [`count`], which leaves out the settings of effects, also when there is
/// nothing else.
fn tally(keys: &[Key]) -> String {
    let plain =
        |(_, name): &Key| effects::split(name).is_none_or(|(_, param)| param == Param::Offset);
    match count(keys.iter()) {
        _ if keys.iter().all(plain) => values(keys.len()),
        text if text == "0 values" => "settings of effects".into(),
        text => text,
    }
}

/// The name without its cell, if `value` is one value on all cells of the unit.
fn same_on_cells<V: PartialEq>(
    kinds: &Kinds,
    values: &BTreeMap<Key, V>,
    (unit, name): (&String, &str),
) -> Option<String> {
    let (plain, cell) = cells::plain(name);
    cell?;
    let all = kinds.having(std::slice::from_ref(unit), &plain);
    let value = values.get(&(unit.clone(), name.to_string()));
    let same = |t: &Target| t.cell.is_some() && values.get(&t.key(&plain)) == value;
    (!all.is_empty() && all.iter().all(same)).then_some(plain)
}

/// [`same_on_cells`] for a preset without layers, which can then keep it for the
/// unit.
fn one_for_cells(
    preset: &Preset,
    kinds: &Kinds,
    values: &BTreeMap<Key, u16>,
    (unit, name): (&String, &str),
) -> Option<String> {
    let plain = same_on_cells(kinds, values, (unit, name))?;
    // Old values for single cells would go before one for the unit.
    let split = |k: &String| matches!(cells::plain(k), (p, Some(_)) if p == plain);
    (!preset.keys().any(split)).then_some(plain)
}

/// Each value that is the same on all cells of a unit as one for the unit.
fn whole_units<V: PartialEq + Clone>(kinds: &Kinds, new: &BTreeMap<Key, V>) -> BTreeMap<Key, V> {
    let mut whole = BTreeMap::new();
    for ((unit, name), value) in new {
        let plain = same_on_cells(kinds, new, (unit, name));
        let name = plain.unwrap_or_else(|| name.clone());
        whole.insert((unit.clone(), name), value.clone());
    }
    whole
}

/// Write `new` values into a preset that is there. What is `held` keeps its
/// value, also where the preset had one value for all units.
fn take_into(
    preset: &mut Preset,
    new: &BTreeMap<Key, u16>,
    held: &BTreeMap<Key, u16>,
    kinds: &Kinds,
    units: &[String],
) {
    let mut both = held.clone();
    both.extend(new.clone());
    let mut values: BTreeMap<Key, u16> = BTreeMap::new();
    for ((unit, name), &value) in new {
        let plain = one_for_cells(preset, kinds, &both, (unit, name));
        let plain = plain.filter(|p| preset.contains_key(p));
        let name = plain.unwrap_or_else(|| name.clone());
        values.insert((unit.clone(), name), value);
    }
    let written: BTreeSet<String> = values.keys().map(|(_, name)| name.clone()).collect();
    for (key, &value) in held {
        if written.contains(&key.1) && preset.contains_key(&key.1) {
            values.entry(key.clone()).or_insert(value);
        }
    }
    // What is new for a single cell is for that unit alone, as the other units
    // have what is for all cells.
    let (there, cell): (BTreeMap<Key, u16>, BTreeMap<Key, u16>) = values
        .into_iter()
        .partition(|((_, name), _)| preset.contains_key(name));
    show::merge(preset, &there, units);
    let kept = held
        .iter()
        .filter(|(k, &v)| preset_value(preset, k) != Some(v));
    let kept: Vec<(&Key, &u16)> = kept.collect();
    for ((unit, name), &value) in cell.iter().chain(kept) {
        let level = preset.entry(name.clone());
        if let Level::Each(each) = level.or_insert_with(|| Level::Each(BTreeMap::new())) {
            each.insert(unit.clone(), value);
        }
    }
}

/// The words for the types of presets, as in `preset NAME as TYPE`.
const PRESET_TYPES: [(&str, PresetType); 4] = [
    ("selective", PresetType::Selective),
    ("global", PresetType::Global),
    ("family", PresetType::ColourFamily),
    ("universal", PresetType::Universal),
];

/// What the preset with this id was saved as last. One from before layers that
/// has a value for all units is universal.
fn saved_as(show: &Show, id: &str) -> PresetType {
    let preset = show.presets.get(id);
    let for_all =
        preset.is_some_and(|p| p.holds.values().any(|level| matches!(level, Level::All(_))));
    match show.preset_type(id) {
        PresetType::ColourFamily if for_all && show.preset_shared(id).is_none() => {
            PresetType::Universal
        }
        saved => saved,
    }
}

/// The word for [`saved_as`].
pub(crate) fn preset_type_word(show: &Show, id: &str) -> &'static str {
    storage_type_word(saved_as(show, id))
}

pub(crate) fn storage_type_word(saved: PresetType) -> &'static str {
    let found = PRESET_TYPES.iter().find(|(_, t)| *t == saved);
    found.map_or("family", |(word, _)| word)
}

/// The name, and the type if `as TYPE` follows it. What is the name of a preset
/// that is there is a name, also with `as` in it.
fn name_and_type<'a, T>(
    text: &'a str,
    presets: &objects::Objects<T>,
) -> Result<(String, Option<PresetType>), String> {
    let words: Vec<&'a str> = text.split_whitespace().collect();
    let [before @ .., joint, last] = words.as_slice() else {
        return Ok((text.to_string(), None));
    };
    if !joint.eq_ignore_ascii_case("as") {
        return Ok((text.to_string(), None));
    }
    let numbered = words
        .first()
        .is_some_and(|w| presets.parse_number(w).is_ok());
    let name = words[usize::from(numbered)..].join(" ");
    if presets.find(&name).is_ok() {
        return Ok((text.to_string(), None));
    }
    let found = PRESET_TYPES
        .iter()
        .find(|(word, _)| last.eq_ignore_ascii_case(word));
    match found {
        Some(_) if before.is_empty() => Err("give the preset a name before as".into()),
        Some(&(_, to)) => Ok((before.join(" "), Some(to))),
        None => Err(format!(
            "{last} is not a type of preset. Use selective, global, family or universal. \
             For a preset that is called {name}, add as family after it"
        )),
    }
}

/// Where in a preset that is recorded in layers a value is kept.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    /// As the unit's own.
    Own,
    Type(String),
    Family(String),
    Universal,
}

/// Pan and tilt, also in effects, belong to each unit.
fn per_unit(name: &str) -> bool {
    effects::is_position(effects::split(name).map_or(name, |(attribute, _)| attribute))
}

impl Sources<'_> {
    /// Where a preset that is saved as `to` keeps a value of a unit.
    fn saved_at(&self, (unit, name): &Key, to: PresetType) -> At {
        let Some(kind) = self.kinds.of.get(unit).filter(|_| !per_unit(name)) else {
            return At::Own;
        };
        match (to, self.family(kind)) {
            (PresetType::Selective, _) => At::Own,
            (PresetType::Universal, _) => At::Universal,
            (PresetType::ColourFamily, Some(family)) => At::Family(family.to_string()),
            _ => At::Type(kind.clone()),
        }
    }

    /// The layer that a unit takes its value from now.
    fn taken_from(&self, preset: &Preset, layers: &Layers, key: &Key) -> At {
        let (unit, name) = key;
        let kind = self.kinds.of.get(unit).filter(|_| !per_unit(name));
        let Some(kind) = kind.filter(|_| own_value(preset, key).is_none()) else {
            return At::Own;
        };
        let has = |values: Option<&show::Shared>| {
            let plain = cells::plain(name).0;
            values.is_some_and(|v| v.contains_key(name) || v.contains_key(&plain))
        };
        let family = self.family(kind);
        if has(layers.types.get(kind)) {
            At::Type(kind.clone())
        } else if let Some(family) = family.filter(|f| has(layers.families.get(*f))) {
            At::Family(family.to_string())
        } else if has(Some(&layers.universal)) || common_value(preset, key).is_some() {
            At::Universal
        } else {
            At::Own
        }
    }

    /// Where a unit keeps an attribute of its own: on itself, or on its cells.
    fn places(&self, unit: &str, name: &str) -> Vec<String> {
        let having = self.kinds.having(&[unit.to_string()], name);
        having.iter().map(|t| t.name(name)).collect()
    }

    /// The cells of the units of these types.
    fn cells_of<'k>(&self, kinds: impl Iterator<Item = &'k str>) -> BTreeSet<u64> {
        let profiles = kinds.filter_map(|kind| self.kinds.types.get(kind));
        profiles.flat_map(|p| p.cells().iter().copied()).collect()
    }
}

/// Give each type in the patch the value that its units without one of their own
/// take from another unit, so that they keep it when the preset gets layers.
fn keep_borrowed(preset: &Preset, layers: &mut Layers, sources: &Sources) {
    let patched: BTreeSet<&String> = sources.kinds.of.values().collect();
    for (name, level) in preset {
        let plain = cells::plain(name).0;
        let for_all = matches!(preset.get(&plain), Some(Level::All(_)));
        if per_unit(name) || for_all || matches!(level, Level::All(_)) {
            continue;
        }
        for &kind in &patched {
            let mut units = sources.kinds.of.iter();
            let takes = units.any(|(u, k)| k == kind && !sources.places(u, name).is_empty());
            let from = sources.source(preset, kind, name).filter(|_| takes);
            let value = from.and_then(|u| preset_value(preset, &(u.to_string(), name.clone())));
            if let Some(value) = value {
                let values = layers.types.entry(kind.clone()).or_default();
                values.insert(name.clone(), value);
            }
        }
    }
}

/// The values for all units from before the layers, of the attributes that are
/// saved now. Universal holds them just as well, also for units that are patched
/// later. Pan and tilt can only stay as one value for each unit, and for
/// `before_layers` all of them do, as layers have none for all units.
fn keep_common(
    preset: &mut Preset,
    layers: &mut Layers,
    saved: &BTreeSet<String>,
    before_layers: bool,
    sources: &Sources,
) {
    let old = preset.iter().filter_map(|(name, level)| match level {
        Level::All(v)
            if saved.contains(&cells::plain(name).0) || before_layers && per_unit(name) =>
        {
            Some((name.clone(), *v))
        }
        _ => None,
    });
    let old: Vec<(String, u16)> = old.collect();
    let there = layers.universal.clone();
    for (name, value) in old {
        preset.remove(&name);
        if !per_unit(&name) {
            // One that was there for all cells goes before this one for a cell.
            if !there.contains_key(&cells::plain(&name).0) {
                layers.universal.entry(name).or_insert(value);
            }
            continue;
        }
        let mut each = BTreeMap::new();
        for unit in &sources.kinds.order {
            if !sources.places(unit, &name).is_empty() {
                each.insert(unit.clone(), value);
            }
        }
        preset.insert(name, Level::Each(each));
    }
}

/// A value from before the layers for one cell of all units went before what a
/// unit or its type had for all cells. In layers it is the other way round, so it
/// is also kept beside each of those. Returns where it is now a unit's own.
fn keep_cells(preset: &mut Preset, layers: &mut Layers, sources: &Sources) -> Vec<Key> {
    let old = preset.iter().filter_map(|(name, level)| {
        let (plain, cell) = cells::plain(name);
        let each = matches!(preset.get(&plain), Some(Level::Each(_)));
        match level {
            Level::All(v) if cell.is_some() && each && !per_unit(name) => {
                Some((name.clone(), plain, *v))
            }
            _ => None,
        }
    });
    let old: Vec<(String, String, u16)> = old.collect();
    let mut kept = Vec::new();
    for (name, plain, value) in old {
        preset.remove(&name);
        layers.universal.insert(name.clone(), value);
        for values in layers.types.values_mut() {
            if values.contains_key(&plain) {
                values.entry(name.clone()).or_insert(value);
            }
        }
        for unit in &sources.kinds.order {
            let key = (unit.clone(), plain.clone());
            let cell = !sources.places(unit, &name).is_empty();
            if cell && own_value(preset, &key).is_some() {
                put_own(preset, unit, name.clone(), value);
                kept.push((unit.clone(), name.clone()));
            }
        }
    }
    kept
}

fn put_own(preset: &mut Preset, unit: &str, name: String, value: u16) {
    let level = preset.entry(name);
    if let Level::Each(each) = level.or_insert_with(|| Level::Each(BTreeMap::new())) {
        each.insert(unit.to_string(), value);
    }
}

/// Take away what a unit has of its own that would go before a new value of
/// `name`. One for all cells becomes one for each other cell.
fn drop_own(preset: &mut Preset, unit: &str, name: &str, sources: &Sources) {
    let (plain, cell) = cells::plain(name);
    for (held, level) in preset.iter_mut() {
        let same = held == name || cell.is_none() && cells::plain(held).0 == plain;
        if let Level::Each(each) = level {
            if same {
                each.remove(unit);
            }
        }
    }
    let Some(cell) = cell else {
        return;
    };
    let value = match preset.get_mut(&plain) {
        Some(Level::Each(each)) => each.remove(unit),
        _ => None,
    };
    let Some(value) = value else {
        return;
    };
    let cells = sources.kinds.profile(unit).map(Profile::cells);
    for &other in cells.into_iter().flatten().filter(|&&c| c != cell) {
        let held = cells::of(&plain, Some(other));
        if own_value(preset, &(unit.to_string(), held.clone())).is_none() {
            put_own(preset, unit, held, value);
        }
    }
}

/// [`drop_own`] for shared values, of which `shared` are the cells.
fn drop_shared(values: &mut show::Shared, name: &str, shared: impl FnOnce() -> BTreeSet<u64>) {
    let (plain, cell) = cells::plain(name);
    values.remove(name);
    let Some(cell) = cell else {
        values.retain(|held, _| cells::plain(held).0 != plain);
        return;
    };
    let shared = shared();
    // What no unit here has as a cell takes nothing away.
    if !shared.contains(&cell) {
        return;
    }
    let Some(value) = values.remove(&plain) else {
        return;
    };
    for other in shared.into_iter().filter(|&c| c != cell) {
        values
            .entry(cells::of(&plain, Some(other)))
            .or_insert(value);
    }
}

/// [`drop_shared`] for the values of a family. The types in it without cells
/// keep what was for all cells as values of their own type.
fn drop_family(
    layers: &mut Layers,
    family: &str,
    name: &str,
    patched: &BTreeSet<&str>,
    sources: &Sources,
) {
    let Some(values) = layers.families.get_mut(family) else {
        return;
    };
    let (plain, cell) = cells::plain(name);
    let members = patched.iter().copied();
    let members: Vec<&str> = members
        .filter(|k| sources.family(k) == Some(family))
        .collect();
    let shared = sources.cells_of(members.iter().copied());
    let splits = cell.is_some_and(|c| shared.contains(&c));
    if let Some(&value) = values.get(&plain).filter(|_| splits) {
        for kind in members {
            if sources.cells_of([kind].into_iter()).is_empty() {
                let own = layers.types.entry(kind.to_string()).or_default();
                own.entry(plain.clone()).or_insert(value);
            }
        }
    }
    drop_shared(values, name, || shared);
}

/// Write `new` values, each into its layer. The units of `new` lose narrower
/// values of these attributes, so that they show what was saved. Where units that
/// share a layer differ, the one with the lowest number gives the shared value and
/// the others keep their own. `before_layers` is a preset that has none yet.
fn save_layered(
    preset: &mut Preset,
    layers: &mut Layers,
    new: &BTreeMap<Key, (u16, At)>,
    before_layers: bool,
    sources: &Sources,
) {
    let mut cells_for_all = Vec::new();
    if before_layers {
        keep_borrowed(preset, layers, sources);
        cells_for_all = keep_cells(preset, layers, sources);
    }
    let saved = new.keys().map(|(_, name)| cells::plain(name).0).collect();
    keep_common(preset, layers, &saved, before_layers, sources);
    let patched: BTreeSet<&str> = sources.kinds.of.values().map(String::as_str).collect();
    for ((unit, name), (_, at)) in new {
        drop_own(preset, unit, name, sources);
        let kind = sources.kinds.of.get(unit).map_or("", String::as_str);
        let family = sources.family(kind);
        // The types and the family whose values are narrower than the new one.
        let mut types = BTreeSet::new();
        let mut families = None;
        match at {
            At::Own | At::Type(_) => {}
            At::Family(to) => {
                types.insert(kind);
                // What was borrowed gives way, also for the rest of the family.
                if before_layers {
                    let same = |k: &&str| sources.family(k) == Some(to.as_str());
                    types.extend(patched.iter().copied().filter(same));
                }
            }
            At::Universal => {
                types.insert(kind);
                families = family;
                if before_layers {
                    types.extend(patched.iter().copied());
                }
            }
        }
        for kind in types {
            if let Some(values) = layers.types.get_mut(kind) {
                drop_shared(values, name, || sources.cells_of([kind].into_iter()));
            }
        }
        if let Some(family) = families {
            drop_family(layers, family, name, &patched, sources);
        }
        // A whole value is not hidden by one for a cell in its own layer.
        let (plain, cell) = cells::plain(name);
        let slot = match at {
            At::Own => None,
            At::Type(kind) => layers.types.get_mut(kind),
            At::Family(family) => layers.families.get_mut(family),
            At::Universal => Some(&mut layers.universal),
        };
        if let (Some(values), None) = (slot, cell) {
            values.retain(|held, _| cells::plain(held).0 != plain);
        }
    }
    let number: BTreeMap<&String, usize> = sources.kinds.order.iter().zip(0..).collect();
    let mut in_order: Vec<(&Key, &(u16, At))> = new.iter().collect();
    in_order.sort_by_key(|((unit, _), _)| number.get(unit));
    let mut given: BTreeSet<(&At, &str)> = BTreeSet::new();
    for ((_, name), (value, at)) in in_order {
        let slot = match at {
            At::Own => continue,
            At::Type(kind) => layers.types.entry(kind.clone()).or_default(),
            At::Family(family) => layers.families.entry(family.clone()).or_default(),
            At::Universal => &mut layers.universal,
        };
        if !given.contains(&(at, cells::plain(name).0.as_str())) && given.insert((at, name)) {
            slot.insert(name.clone(), *value);
        }
    }
    for ((unit, name), (value, at)) in new {
        let kind = sources.kinds.of.get(unit).map_or("", String::as_str);
        let family = sources.family(kind);
        let places = sources.places(unit, name);
        let sees = |place: &String| layers.value(kind, family, place) == Some(*value);
        if *at == At::Own || places.is_empty() || !places.iter().all(sees) {
            put_own(preset, unit, name.clone(), *value);
        }
    }
    // A cell that is saved for all units changes for all of them, as it did.
    for (unit, name) in cells_for_all {
        let all = new
            .iter()
            .any(|((_, n), (_, at))| *n == name && *at == At::Universal);
        let value = layers.universal.get(&name).filter(|_| all);
        let key = (unit, name);
        if let Some(&value) = value.filter(|_| !new.contains_key(&key)) {
            put_own(preset, &key.0, key.1, value);
        }
    }
    preset.retain(|_, level| !matches!(level, Level::Each(each) if each.is_empty()));
}

const MAX_UNDO: usize = 200;

#[derive(Clone, PartialEq)]
pub(crate) struct State {
    /// What the lamp types keep from the names of other desks.
    taken: Taken,
    pub(crate) show: Show,
    /// The cue list that is worked with. Undo goes back to the one it was in.
    pub(crate) list: u64,
    /// The one that is worked in is always there.
    hands: Hands,
    hand: u64,
    /// What a command has set, until [`Editor::edit`] takes it.
    touched: BTreeSet<Key>,
}

/// A stored cache must agree with the authored recipes before the show plays.
pub(crate) fn check_recipe_cache(show: &Show, patch: &Units, types: &Types) -> Result<(), String> {
    upgrade_recipe_cache(&mut show.clone(), patch, types)
}

/// Where an earlier fixed value hid a group reference that was stored after it.
type Hidden = (u64, String, Key, u16, Option<String>);

/// Check the cache of a show from a file, and bring one from an earlier version
/// up to date without changing its light. Nothing is changed if it is refused.
pub(crate) fn upgrade_recipe_cache(
    show: &mut Show,
    patch: &Units,
    types: &Types,
) -> Result<(), String> {
    if show.group_recipes.is_empty() {
        return Ok(());
    }
    let kinds = Kinds::new(patch, &Arc::new(types.clone()));
    let bad = || {
        "group recipe cache disagrees with the show and patch; restore a matching backup"
            .to_string()
    };
    let mut found = show.clone();
    // Earlier versions could keep a stopped effect or removed offset in the
    // programmer's list of recipes, with none of its values left.
    for hand in found.hands.0.values_mut() {
        let mut dead = Vec::new();
        for id in &hand.recipes {
            let Some(rule) = found.group_recipes.rules.get(id) else {
                continue;
            };
            if effects::split(&rule.attribute).is_none() {
                continue;
            }
            let keys = State::recipe_keys(show, &kinds, rule)?;
            if !keys.is_empty() && keys.iter().all(|k| !hand.values.contains_key(k)) {
                dead.push(id.clone());
            }
        }
        for id in dead {
            hand.recipes.remove(&id);
        }
    }
    // Whether the show is what it becomes when it is compiled again.
    let compiled = |from: &Show, hidden: Option<&mut Vec<Hidden>>| -> Result<bool, String> {
        let mut trial = State {
            taken: Taken::default(),
            show: from.clone(),
            list: MAIN,
            hands: from.hands.clone(),
            hand: 1,
            touched: BTreeSet::new(),
        };
        trial.compile_recipes(&kinds, hidden)?;
        Ok(trial.show.lists == from.lists
            && trial.show.presets == from.presets
            && trial.show.group_recipes == from.group_recipes
            && trial.hands == from.hands)
    };
    if !compiled(&found, None)? {
        // Before, an earlier tracked fixed value stayed above a reference that
        // was stored later. Write those values into the cue of the reference,
        // where they are newer than it, so that the show looks as it did.
        let mut hidden = Vec::new();
        if !compiled(&found, Some(&mut hidden))? {
            return Err(bad());
        }
        for (at, cue, key, value, preset) in hidden {
            let cues = &mut found.lists.get_mut(&at).ok_or_else(bad)?.cues;
            cues.set_value(&cue, &key.0, &key.1, i64::from(value), false)
                .map_err(text)?;
            if let Some(preset) = preset {
                cues.link(&cue, &key.0, &key.1, &preset).map_err(text)?;
            }
        }
        if !compiled(&found, None)? {
            return Err(bad());
        }
    }
    *show = found;
    Ok(())
}

/// Selected ids, and the group if it is by reference.
type Chosen = (Vec<String>, Option<String>);

/// The selection that `next` and `last` step through, and where they are.
#[derive(Clone)]
struct Walk {
    all: Chosen,
    at: usize,
}

impl Walk {
    /// Whether the selection is still the step that was taken.
    fn is_at(&self, selection: &[String]) -> bool {
        matches!(selection, [one] if self.all.0.get(self.at) == Some(one))
    }
}

/// What is worked with: the selected units and the cue list.
#[derive(Clone)]
pub struct Place {
    selection: Vec<String>,
    reference: Option<String>,
    before: Option<Chosen>,
    walk: Option<Walk>,
    list: u64,
    applied: Option<Arc<Applied>>,
}

/// Where they are, whatever filter was applied there.
impl Place {
    pub(crate) fn selected(&self) -> &[String] {
        &self.selection
    }
    pub(crate) fn list_id(&self) -> u64 {
        self.list
    }
}

impl Seat {
    pub(crate) fn contexts(&self) -> BTreeMap<u64, Place> {
        let mut all = self.places.clone();
        if let Some(place) = &self.place {
            if self.hand != 0 {
                all.insert(self.hand, place.clone());
            }
        }
        all
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Place) -> bool {
        self.selection == other.selection
            && self.reference == other.reference
            && self.list == other.list
    }
}

/// The filter that `gel` applied to the selection, for `gel blend`. It is kept
/// with the selection, and forgotten with a new one.
struct Applied {
    /// The [`Editor::id`] of the show that is open.
    editor: u64,
    /// The programmer, and what was set in it.
    hand: u64,
    values: BTreeMap<Key, u16>,
    /// The patch then.
    patch: Units,
    book: String,
    filter: Filter,
    /// From [`mix::BRIGHTEST`] to [`mix::SPECTRAL`].
    fader: f64,
    /// The [`InMacro::run`] in which `gel` applied it.
    run: Option<u64>,
}

/// Whether the words after `gel` start with `check`, and what comes after it. A
/// book can be named check: then nothing is left before the number.
fn after_check(text: &str) -> (bool, &str) {
    match text.split_once(char::is_whitespace) {
        Some(("check", more)) if more.trim().contains(char::is_whitespace) => (true, more.trim()),
        _ => (false, text),
    }
}

/// What comes after `save`, if the words after `gel` say to save. A book can be
/// named save: then nothing is left before the number.
fn after_save(text: &str) -> Option<&str> {
    match text.split_once(char::is_whitespace) {
        Some(("save", more)) if more.trim().contains(char::is_whitespace) => Some(more.trim()),
        _ => None,
    }
}

/// What a filter does to the selection, with the saved mixes.
struct Outlook {
    found: Matched,
    /// Lamps that get a saved mix.
    saved: usize,
    /// Of those, the lamps with flags, which the fader does not move.
    fixed: usize,
    /// Lamps with a saved mix that get the calculated one, as the fader is
    /// elsewhere.
    moved: usize,
    /// Such lamps that get nothing, as there is no calculated mix for them.
    left: usize,
    /// Channels of saved lamps without a saved value, which are set dark.
    uncovered: usize,
    /// Where the fader is, from [`mix::BRIGHTEST`] to [`mix::SPECTRAL`].
    fader: f64,
}

/// The run of a macro that is being done.
#[derive(Clone, Copy)]
pub(crate) struct InMacro {
    pub run: u64,
    /// Whether it has waited, so that others may have done things meanwhile.
    pub waited: bool,
}

/// Tells apart the editors of the shows that were opened.
static EDITORS: AtomicU64 = AtomicU64::new(0);

/// What a user on the network keeps between their calls: where they work, and
/// the macro that they record. See [`Editor::enter`].
#[derive(Default)]
pub struct Seat {
    pub(crate) hand: u64,
    places: BTreeMap<u64, Place>,
    place: Option<Place>,
    recording: Option<Recording>,
}

/// The first part that differs of those that nobody with a limit can change.
/// Every part of a show is named here, so that a new one gets a place too.
fn changed_outside(old: &Show, new: &Show) -> Option<&'static str> {
    let Show {
        // These are looked at by what is in them, see [`Editor::check_limits`].
        lists: _,
        lists_gone: _,
        presets: _,
        preset_types: _,
        preset_shared: _,
        palettes: _,
        palette_links: _,
        group_recipes: _,
        deleted: _,
        // All numbers that were given are the same.
        engine_numbers: _,
        patch,
        outputs,
        groups,
        effects,
        masters,
        exempt,
        macros,
        songs,
        snapshots,
        calendar,
        calendar_place,
        calendar_off,
        outside,
        timelines,
        timecode,
        variables,
        keys,
        controls,
        places,
        targets,
        features,
        families,
        curves,
        tempo,
        speeds,
        pages,
        plugins,
        hands,
        midi,
        midi_clock,
        sound_input,
        sound_follow,
    } = old;
    let other = "this part of the show";
    let parts = [
        (*patch == new.patch, "the patch"),
        (*outputs == new.outputs, "the outputs"),
        (*groups == new.groups, "the groups"),
        (*effects == new.effects, "the effects of the library"),
        (*masters == new.masters, "the masters"),
        (*exempt == new.exempt, "the masters"),
        (*macros == new.macros, "the macros"),
        (*songs == new.songs, "the setlist"),
        (*snapshots == new.snapshots, "the snapshots"),
        (*calendar == new.calendar, "the calendar"),
        (*calendar_place == new.calendar_place, "the calendar"),
        (*calendar_off == new.calendar_off, "the calendar"),
        (*outside == new.outside, "the calendar"),
        (*timelines == new.timelines, "the timelines"),
        (*timecode == new.timecode, "the timecode tracks"),
        (*variables == new.variables, "the variables"),
        (*keys == new.keys, "the keys"),
        (*controls == new.controls, "the inputs"),
        (*places == new.places, "where units hang"),
        (*targets == new.targets, "the targets"),
        (*features == new.features, other),
        (*families == new.families, other),
        (*curves == new.curves, other),
        (*tempo == new.tempo && *speeds == new.speeds, "the tempo"),
        (*pages == new.pages && *plugins == new.plugins, other),
        (*hands == new.hands, other),
        (*midi == new.midi && *midi_clock == new.midi_clock, other),
        (*sound_input == new.sound_input, other),
        (*sound_follow == new.sound_follow, other),
    ];
    let differs = parts.iter().find(|(same, _)| !same);
    differs.map(|(_, what)| *what)
}

/// [`Limits`] with the units in place of the groups.
struct Bound {
    units: Option<BTreeSet<String>>,
    families: Option<Vec<String>>,
    lists: Option<Vec<u64>>,
}

/// What `highlight` and `remdim` of one person are.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shows {
    pub high: bool,
    pub rem: bool,
    /// What they had selected when they last did something.
    pub chosen: Vec<String>,
}

/// A lamp with one of these makes white with it alone, and one with all of one
/// of the mixes too. Else it needs all its emitters for it.
const WHITES: [&str; 3] = ["white", "warm_white", "cool_white"];
const MIXES: [[&str; 3]; 2] = [["cyan", "magenta", "yellow"], ["red", "green", "blue"]];

/// Whether it lets the light out: a dimmer or a shutter.
fn opens(name: &str) -> bool {
    name == "dimmer" || name.starts_with("shutter") || name.starts_with("strobe")
}

/// Where `highlight` has an attribute: full, open or white. Nothing else is
/// touched. `white` is whether the lamp can make white without the other
/// emitters.
fn highlighted(name: &str, white: bool, default: Option<u16>) -> Option<u16> {
    const EMITTERS: [&str; 10] = [
        "amber",
        "lime",
        "blue_green",
        "light_blue",
        "purple",
        "pink",
        "uv",
        "cyan_led",
        "magenta_led",
        "yellow_led",
    ];
    match name {
        "dimmer" => Some(u16::MAX),
        "cyan" | "magenta" | "yellow" => Some(0),
        "red" | "green" | "blue" | "white" | "warm_white" | "cool_white" => Some(u16::MAX),
        "cto" | "ctc" | "ctb" | "tint" => default,
        _ if opens(name) || name.starts_with("colour_wheel") => default,
        // Without another source of white these are needed for it.
        _ if EMITTERS.contains(&name) => Some(if white { 0 } else { u16::MAX }),
        _ => None,
    }
}

impl Bound {
    /// Those limits in this show.
    fn of(limits: &Limits, show: &Show) -> Bound {
        let units = limits.units.as_ref().map(|groups| {
            let held = groups.iter().filter_map(|id| show.groups.get(id));
            held.flat_map(|g| g.holds.iter().cloned()).collect()
        });
        Bound {
            units,
            families: limits.attributes.clone(),
            lists: limits.lists.clone(),
        }
    }

    fn family(&self, attribute: &str) -> bool {
        let (name, _) = cells::plain(attribute);
        let name = effects::split(&name).map_or(name.as_str(), |(a, _)| a);
        let group = cues::group_of(name);
        let families = self.families.as_ref();
        families.is_none_or(|all| all.iter().any(|f| f == group))
    }

    /// Whether the user may use this lamp and attribute. A cell is theirs with
    /// its unit, but a unit is not with only one of its cells.
    fn allows(&self, (unit, attribute): &Key) -> bool {
        let lamp = self.units.as_ref().is_none_or(|all| {
            let (_, cell) = cells::plain(attribute);
            all.contains(unit) || cell.is_some_and(|c| all.contains(&cells::id(unit, Some(c))))
        });
        lamp && self.family(attribute)
    }

    /// Whether all that the cues set is theirs.
    fn all_of(&self, cues: &CueList) -> bool {
        cues.order().iter().all(|id| {
            let changes = cues.changes(id);
            changes.is_ok_and(|c| c.keys().all(|k| self.allows(k)))
        })
    }

    fn all_of_preset(&self, preset: &Preset, shared: Option<&Layers>) -> bool {
        // A selective preset has layers with nothing in them.
        let shared_fits = shared.is_none_or(|l| {
            *l == Layers::default()
                || self.units.is_none() && l.all_names().all(|name| self.family(name))
        });
        shared_fits
            && preset.iter().all(|(attribute, level)| match level {
                Level::All(_) => self.units.is_none() && self.family(attribute),
                Level::Each(each) => {
                    let mut units = each.keys();
                    units.all(|unit| self.allows(&(unit.clone(), attribute.clone())))
                }
            })
    }

    /// Whether they may change the list with this id from `was` to `is`, where
    /// nothing is a list that is not there.
    fn list(&self, id: u64, was: Option<&List>, is: Option<&List>) -> bool {
        let order = |list: Option<&List>| list.map_or_else(Vec::new, |l| l.cues.order());
        let ids: BTreeSet<String> = order(was).into_iter().chain(order(is)).collect();
        let tempo = |list: Option<&List>, cue: &str| list.and_then(|l| l.cues.tempo(cue).ok()?);
        // It is the tempo of everything.
        if ids.iter().any(|cue| tempo(was, cue) != tempo(is, cue)) {
            return false;
        }
        let mine = [was, is].into_iter().flatten();
        let mine = mine.into_iter().all(|l| self.all_of(&l.cues));
        // A new list could get the id that a limit names.
        let (Some(was), Some(is)) = (was, is) else {
            return self.lists.is_none() && mine;
        };
        if self.lists.as_ref().is_some_and(|all| !all.contains(&id)) {
            return false;
        }
        if mine {
            return true;
        }
        // It has what is not theirs, so only their values can differ.
        let how = |l: &List| {
            (
                (l.number, l.priority, l.priorities.clone(), l.mix.clone()),
                (l.cue_only, l.fade_us, l.faders.clone(), l.release_us),
                l.marks.clone(),
            )
        };
        // Without a limit on lists, nothing says that this one is theirs.
        let shared = self.lists.is_none();
        let named = |l: &List| (l.name.clone(), l.cue_marks.clone());
        if how(was) != how(is) || shared && named(was) != named(is) {
            return false;
        }
        let (old, new) = (&was.cues, &is.cues);
        // Move in black moves what another family of the same unit has.
        let mib = |c: &CueList| c.order().iter().any(|cue| c.mib(cue) == Ok(true));
        if self.families.is_some() && (mib(old) || mib(new)) {
            return false;
        }
        let outside = |state: &cues::State| {
            let found = state.iter().filter(|(k, _)| !self.allows(k));
            let found = found.map(|(k, (v, _))| (k.clone(), *v));
            found.collect::<Vec<_>>()
        };
        // What is not theirs before each cue, and at it.
        let walk = |c: &CueList| {
            let mut state = cues::State::new();
            let mut found = BTreeMap::new();
            for cue in c.order() {
                let before = outside(&state);
                state = c.step(&state, &cue).unwrap_or_default();
                found.insert(cue, (before, outside(&state)));
            }
            found
        };
        let (at_old, at_new) = (walk(old), walk(new));
        // A cue that comes or goes right after one that goes on by itself
        // changes how far that runs.
        let after_one_that_goes_on = |c: &CueList, cue: &str| {
            let order = c.order();
            let at = order.iter().position(|id| id == cue);
            at.and_then(|at| at.checked_sub(1)).is_some_and(|before| {
                let before = &order[before];
                c.follow_us(before) != Ok(None) || c.hang_us(before) != Ok(None)
            })
        };
        ids.iter().all(|cue| {
            let changes = |c: &CueList| {
                let all = c.changes(cue).ok().into_iter().flatten();
                let found = all.filter(|(k, _)| !self.allows(k));
                let found = found.map(|(k, v)| (k.clone(), *v, c.link_in(cue, k)));
                found.collect::<Vec<_>>()
            };
            if changes(old) != changes(new) {
                return false;
            }
            // What goes on by itself, or takes over what others have.
            let acts = |c: &CueList| {
                (
                    c.is_block(cue) == Ok(true),
                    c.follow_us(cue).ok().flatten(),
                    c.hang_us(cue).ok().flatten(),
                    c.asserts(cue) == Ok(true),
                    c.mib(cue) == Ok(true),
                )
            };
            let times = |c: &CueList| {
                (
                    c.number(cue).ok().map(str::to_string),
                    c.timing(cue).ok(),
                    c.own_times(cue).ok().cloned(),
                    c.shifts(cue).ok().cloned(),
                    c.parts(cue).ok().cloned(),
                    c.name(cue)
                        .ok()
                        .flatten()
                        .filter(|_| shared)
                        .map(str::to_string),
                )
            };
            let idle = (false, None, None, false, false);
            match (at_old.get(cue), at_new.get(cue)) {
                (Some((_, a)), Some((_, b))) => {
                    a == b && acts(old) == acts(new) && times(old) == times(new)
                }
                (Some((before, at)), None) => {
                    before == at && acts(old) == idle && !after_one_that_goes_on(old, cue)
                }
                (None, Some((before, at))) => {
                    before == at && acts(new) == idle && !after_one_that_goes_on(new, cue)
                }
                (None, None) => true,
            }
        })
    }
}

/// What [`Editor::trial`] keeps.
pub(crate) struct Trial {
    backup: Backup,
    recording: Option<Recording>,
    stored: Option<Stored>,
    touched: BTreeSet<Key>,
    put: BTreeSet<Key>,
    kept: BTreeSet<Key>,
    hands_us: Option<i64>,
    current: Option<String>,
    held: BTreeMap<Thing, Held>,
}

/// What the person at the computer has, while a user on the network works.
pub struct Away {
    places: BTreeMap<u64, Place>,
    place: Place,
    recording: Option<Recording>,
}

/// The state on the other side of a step.
#[derive(Clone)]
struct Past {
    state: Arc<State>,
    made: Made,
    /// Whether the show was changed, and not only values set by hand.
    show: bool,
    /// What the step changed that is not the show.
    change: HandChange,
    /// Who undid it, while it is one that Redo brings back.
    by: Option<Made>,
    /// Its count in [`Editor::steps`], by which a recording knows it.
    num: u64,
    /// The movement it belongs to, see [`Editor::gesture`].
    gesture: Option<u64>,
    /// Whether more of the movement still belongs to it: until its maker asks
    /// for an Undo or Redo.
    open: bool,
    /// Whether it returned a designer's values, see [`Editor::on_behalf`].
    returned: bool,
}

/// The number of the programmer of the person at the computer, who is never put
/// in that of a user. It is made if there is none.
fn desk_programmer(hands: &mut Hands) -> u64 {
    let own = hands.active().into_iter().rev();
    let own = own.filter(|(_, h)| h.user.is_none()).map(|(n, _)| n);
    let own = own.take(1).next();
    let number = own.unwrap_or_else(|| hands.free());
    let since = hands.next_since();
    hands.0.entry(number).or_insert_with(|| Hand::new(since));
    number
}

/// What a step changed of the programmers, and of where its maker works: each
/// as it was before and after.
#[derive(Clone, Default)]
struct HandChange {
    hands: BTreeMap<u64, (Option<Hand>, Option<Hand>)>,
    list: Option<(u64, u64)>,
    hand: Option<(u64, u64)>,
}

impl HandChange {
    fn between(a: &State, b: &State) -> HandChange {
        let numbers: BTreeSet<&u64> = a.hands.0.keys().chain(b.hands.0.keys()).collect();
        let hands = numbers.into_iter().filter_map(|n| {
            let (was, is) = (a.hands.0.get(n), b.hands.0.get(n));
            (was != is).then(|| (*n, (was.cloned(), is.cloned())))
        });
        HandChange {
            hands: hands.collect(),
            list: (a.list != b.list).then_some((a.list, b.list)),
            hand: (a.hand != b.hand).then_some((a.hand, b.hand)),
        }
    }

    /// Put what was changed next after this one.
    fn then(&mut self, next: HandChange) {
        for (number, (was, is)) in next.hands {
            self.hands.entry(number).or_insert((was, None)).1 = is;
        }
        let join = |a: &mut Option<(u64, u64)>, b: Option<(u64, u64)>| {
            if let Some((was, is)) = b {
                *a = Some((a.map_or(was, |a| a.0), is));
            }
        };
        join(&mut self.list, next.list);
        join(&mut self.hand, next.hand);
    }

    fn reversed(&self) -> HandChange {
        let turn = |(a, b): (u64, u64)| (b, a);
        let hands = self.hands.iter();
        HandChange {
            hands: hands
                .map(|(n, (a, b))| (*n, (b.clone(), a.clone())))
                .collect(),
            list: self.list.map(turn),
            hand: self.hand.map(turn),
        }
    }

    /// Whether it changed this value of the programmer with this number.
    fn changed_value(&self, number: u64, key: &Key) -> bool {
        self.hands.get(&number).is_some_and(|(was, is)| {
            let of = |h: &Option<Hand>| h.as_ref().and_then(|h| h.values.get(key).cloned());
            of(was) != of(is)
        })
    }
}

/// What steps taken together changed of the programmers and of where their
/// maker works. What others did between them is not in it.
#[derive(Default)]
struct Net {
    hands: BTreeMap<u64, NetHand>,
    list: Option<(u64, u64)>,
    hand: Option<(u64, u64)>,
}

/// A programmer before the first of the steps that changed it, and after the
/// last. Its values are only those that the steps themselves changed.
struct NetHand {
    was: Option<Hand>,
    is: Option<Hand>,
    values: BTreeMap<Key, NetValue>,
}

struct NetValue {
    was: Option<Entry>,
    is: Option<Entry>,
    /// The places of the first and last of the steps that changed it.
    first: usize,
    last: usize,
}

impl Net {
    /// `steps` are the oldest first, each with its place.
    fn of(steps: &[(usize, &Past)]) -> Net {
        let mut net = Net::default();
        let mut others = HandChange::default();
        for &(at, past) in steps {
            for (&number, (was, is)) in &past.change.hands {
                let hand = net.hands.entry(number).or_insert_with(|| NetHand {
                    was: was.clone(),
                    is: is.clone(),
                    values: BTreeMap::new(),
                });
                match (&mut hand.is, is) {
                    // Only what this step changed, or what others did between
                    // them would be taken back too.
                    (Some(all), Some(is)) => {
                        let was = was.as_ref().unwrap_or(is);
                        if was.name != is.name {
                            all.name.clone_from(&is.name);
                        }
                        if was.priority != is.priority {
                            all.priority = is.priority;
                        }
                        if was.recipes != is.recipes {
                            all.recipes.clone_from(&is.recipes);
                        }
                        if was.on != is.on {
                            (all.on, all.asleep) = (is.on, is.asleep);
                        }
                    }
                    (all, is) => all.clone_from(is),
                }
                let of =
                    |h: &Option<Hand>| h.as_ref().map(|h| h.values.clone()).unwrap_or_default();
                let (was, is) = (of(was), of(is));
                let keys: BTreeSet<&Key> = was.keys().chain(is.keys()).collect();
                for key in keys {
                    let (was, is) = (was.get(key), is.get(key));
                    if was == is {
                        continue;
                    }
                    let value = hand.values.entry(key.clone()).or_insert_with(|| NetValue {
                        was: was.cloned(),
                        is: None,
                        first: at,
                        last: at,
                    });
                    (value.is, value.last) = (is.cloned(), at);
                }
            }
            others.then(HandChange {
                hands: BTreeMap::new(),
                ..past.change.clone()
            });
        }
        (net.list, net.hand) = (others.list, others.hand);
        net
    }
}

/// Who asks for an Undo or Redo, and what is theirs.
struct Asker {
    made: Made,
    /// For `undo all`, when all is theirs.
    all: bool,
}

impl Asker {
    fn program(&self) -> bool {
        !self.made.user && self.made.from.starts_with("app ")
    }

    fn desk(&self) -> bool {
        !self.made.user && !self.program()
    }

    /// The person at the computer also answers for what programs did there.
    fn owns(&self, made: &Made) -> bool {
        if self.all {
            true
        } else if self.made.user {
            made.user && users::same_name(&made.who, &self.made.who)
        } else {
            !made.user && (self.desk() || made.from == self.made.from)
        }
    }

    fn owns_hand(&self, hand: &Hand) -> bool {
        match &hand.user {
            _ if self.all => true,
            Some(user) => {
                let mine = users::programmer_name(&self.made.who);
                self.made.user && users::same_name(user, &mine)
            }
            None => !self.made.user,
        }
    }
}

/// Whether two steps were made by the same person, programs counting as the one
/// at the computer.
fn same_person(a: &Made, b: &Made) -> bool {
    a.user == b.user && (!a.user || users::same_name(&a.who, &b.who))
}

/// The ids of the steps that a later step has taken back.
fn taken<'a>(steps: impl DoubleEndedIterator<Item = &'a Made>) -> BTreeSet<u64> {
    let mut taken = BTreeSet::new();
    for made in steps.rev() {
        if !taken.contains(&made.id) {
            taken.extend(made.taken());
        }
    }
    taken
}

/// As a refusal names them.
fn who(made: &Made) -> &str {
    match made.who.as_str() {
        "" => "somebody",
        who => who,
    }
}

/// What Undo and Redo change, to try one and go back.
struct Backup {
    state: State,
    delegations: crate::delegation::Delegations,
    places: BTreeMap<u64, Place>,
    selection: Vec<String>,
    reference: Option<String>,
    before: Option<Chosen>,
    walk: Option<Walk>,
    applied: Option<Arc<Applied>>,
    undo: Vec<Past>,
    redo: Vec<Past>,
    older: Vec<Arc<Step>>,
    newer: Vec<Arc<Step>>,
    log: Log,
    steps: u64,
    last_id: u64,
    revision: u64,
    moved: Vec<u64>,
}

const SWITCH_LATER: &str =
    "a network is turned off or on at once, at the computer, and never kept for later";

pub struct Editor {
    /// The current cue of the chosen list, as the runner last gave it.
    current: Option<String>,
    types: Arc<Types>,
    /// The patch of a show without its own.
    rig: Units,
    /// Fixture number to stable id.
    units: BTreeMap<u64, String>,
    kinds: Kinds,
    /// Attributes that some unit has.
    attributes: Vec<String>,
    /// Selected ids in the order they were given.
    selection: Vec<String>,
    reference: Option<String>,
    /// The selection before this one, for `select last`.
    before: Option<Chosen>,
    walk: Option<Walk>,
    state: State,
    /// While a user on the network works, the programmer of the person at the
    /// computer. `state.hand` is then that of the user, or 0 for none.
    desk_hand: Option<u64>,
    /// Whether [`Editor::edit`] only changes the state, see
    /// [`Editor::delegate_effect`].
    scratch: bool,
    delegations: crate::delegation::Delegations,
    desk_contexts: BTreeMap<u64, Place>,
    /// Editing context of inactive programmers of the current operator.
    places: BTreeMap<u64, Place>,
    undo: Vec<Past>,
    redo: Vec<Past>,
    /// Steps of earlier runs before the first of these, and after the last. The
    /// nearest is last.
    older: Vec<Arc<Step>>,
    newer: Vec<Arc<Step>>,
    log: Log,
    /// Who does what now.
    made: Made,
    /// The mouse or touch movement that edits belong to now. One movement is
    /// one undo step for each who makes it.
    gesture: Option<u64>,
    /// The next change is a step, also if it changes nothing.
    keep_empty: bool,
    /// Whose step the next edit is, if not of the one who makes it.
    on_behalf: Option<Made>,
    /// Refuse an Undo or Redo that would change where the light is sent.
    keep_outputs: bool,
    /// A song is run, which cannot change the calendar.
    in_song: bool,
    /// The calendar runs an entry, which cannot change the calendar, is not
    /// recorded and takes no locks.
    in_calendar: bool,
    /// Whether it is a timeline that does, and not the calendar. Also then
    /// `in_calendar` is on.
    in_timeline: bool,
    /// Those of the user on the network who works now.
    limits: Option<Limits>,
    /// Who has what, see [`crate::locks`].
    pub(crate) locks: Locks,
    /// Whether the limits have refused something since it was last asked.
    denied: bool,
    /// Whether a lock has refused something in the step that is done now.
    blocked: bool,
    /// The counts of the steps that the last Undo or Redo was about.
    moved: Vec<u64>,
    /// Counts changes, also undo and redo.
    revision: u64,
    /// How many undo steps there were, also those that are forgotten.
    steps: u64,
    /// The highest id of a step, see [`Made::id`].
    last_id: u64,
    recording: Option<Recording>,
    /// Ways to mix from the plugins that are on.
    mixes: Vec<Arc<Formula>>,
    /// Emitter data and gel books from beside the show.
    colours: colour_library::Library,
    /// See [`Applied`].
    applied: Option<Arc<Applied>>,
    in_macro: Option<InMacro>,
    /// Which of the [`EDITORS`] this is.
    id: u64,
    stored: Option<Stored>,
    /// How long the last change of programmers takes, in microseconds.
    hands_us: Option<i64>,
    /// Set by hand since the last time, also to what it was.
    touched: BTreeSet<Key>,
    /// Returned by a designer since the last time, so set now whoever's it is.
    put: BTreeSet<Key>,
    /// Those that a cue keeps although what was under a preview is there again.
    kept: BTreeSet<Key>,
    /// The time of a cue without its own, for a new part of it.
    pub(crate) fade: FadeSettings,
    /// As they were saved, before they were paused at the start.
    asleep: Hands,
}

const MAX_STEPS: usize = 200;

/// How long `sneak` takes if it is not said.
const SNEAK_US: i64 = 5_000_000;

/// Of all that is kept for Undo, with each piece of a movement.
const MAX_PIECES: usize = 20 * MAX_UNDO;

/// As [`history::take_back`] ends what it says of such a step.
const NOT_IN_SHOW: &str = "changed nothing in the show";

/// What to say when another has a thing.
fn has(by: &Person, what: &str) -> String {
    format!("{} has {what}, so it is not changed", by.name())
}

/// What to say when a step could not be taken back.
fn refusal(asker: &Asker, word: &str, e: Refused) -> String {
    match (&e.by, asker.desk()) {
        (Some(_), false) => format!("you can only {word} what you did yourself, and {e}"),
        _ => e.to_string(),
    }
}

/// Of the history, in the terminal.
const MAX_LINES: usize = 30;

fn newest<'a>(past: &'a [Past], old: &'a [Arc<Step>]) -> Option<&'a str> {
    let made = past.last().map(|p| &p.made);
    let made = made.or(old.last().map(|s| &s.made));
    made.map(|m| m.what.as_str())
}

/// What the last `store` was: the list, the cue, and what it stored.
pub type Stored = (u64, String, BTreeSet<Key>);

fn text(e: impl Display) -> String {
    e.to_string()
}

/// A decimal number from 0 to `max`; a comma works as a decimal point.
fn decimal(word: &str, max: f64) -> Result<f64, String> {
    between(word, 0.0, max)
}

fn between(word: &str, min: f64, max: f64) -> Result<f64, String> {
    let n: Result<f64, _> = word.replace(',', ".").parse();
    n.ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{word} is not a number from {min} to {max}"))
}

/// The group that these words begin with, as `group NUMBER` or its name, and
/// the words after it.
#[allow(clippy::type_complexity)]
fn group_at<'a, 'b>(
    groups: &objects::Objects<Vec<String>>,
    words: &'a [&'b str],
) -> Result<Option<(String, &'a [&'b str])>, String> {
    if let ["group", number, rest @ ..] = words {
        if number.parse::<u64>().is_ok() {
            return Ok(Some((groups.find(number)?, rest)));
        }
    }
    // The longest name, so that `front left` goes before `front`.
    let fits = |g: &objects::Object<Vec<String>>| {
        let name = objects::plain(&g.about.name);
        let mut name = name.split(' ');
        let count = name.clone().count();
        let same =
            words.len() >= count && name.by_ref().zip(words).all(|(n, w)| n == w.to_lowercase());
        same.then_some(count)
    };
    let found = groups.iter().filter_map(|(id, g)| Some((fits(g)?, id)));
    let found = found.max_by_key(|(count, _)| *count);
    Ok(found.map(|(count, id)| (id.clone(), &words[count..])))
}

/// X, Y and Z in metres.
fn point(words: [&str; 3]) -> Result<[f64; 3], String> {
    let far = show::FARTHEST_M;
    let mut point = [0.0; 3];
    for (to, word) in point.iter_mut().zip(words) {
        *to = between(word, -far, far)?;
    }
    Ok(point)
}

/// The words before `at target NAME`, and the id of that target.
type AtTarget<'a, 'b> = Result<(&'a [&'b str], String), String>;

/// For words that end in `at target NAME` after some units. `None` if they are
/// not written so, also for `at X Y Z` after a group whose name has these words.
fn at_target<'a, 'b>(
    targets: &objects::Objects<show::Point>,
    words: &'a [&'b str],
) -> Option<AtTarget<'a, 'b>> {
    let mut none = None;
    // The first place where a target is named, as its name can have them too.
    for i in 1..words.len().saturating_sub(2) {
        if words[i..i + 2] != ["at", "target"] {
            continue;
        }
        match targets.find(&words[i + 2..].join(" ")) {
            Ok(id) => return Some(Ok((&words[..i], id))),
            Err(e) => {
                none.get_or_insert(e);
            }
        }
    }
    let point = matches!(words, [.., "at", _, _, _]);
    none.filter(|_| !point).map(Err)
}

/// `VARIABLE all|low|high [GAIN]`, the variable of which can be more words.
fn follow_words(words: &[&str]) -> Result<(String, Band, u8), String> {
    let band = |word: &str| match word {
        "all" => Some(Band::All),
        "low" => Some(Band::Low),
        "high" => Some(Band::High),
        _ => None,
    };
    let (name, last) = words.split_at(words.len() - 1);
    let (name, band, gain) = match (band(last[0]), name) {
        (Some(band), name) => (name, band, None),
        (None, [name @ .., before]) => match band(before) {
            Some(band) => (name, band, Some(last[0])),
            None => return Err(actions::wrong_use("sound")),
        },
        (None, []) => return Err(actions::wrong_use("sound")),
    };
    if name.is_empty() {
        return Err(actions::wrong_use("sound"));
    }
    let gain = match gain {
        None => GAIN,
        Some(word) => {
            let gain = word.parse().ok().filter(|&g| g <= MAX_GAIN);
            gain.ok_or("the gain is a whole number of dB from 0 to 40")?
        }
    };
    Ok((name.join(" "), band, gain))
}

fn percent(word: &str) -> Result<f64, String> {
    decimal(word.strip_suffix('%').unwrap_or(word), 100.0)
}

/// `45deg`, `45°` or `4000K`, or `None` without a unit.
fn real(word: &str) -> Option<(&str, Real)> {
    let start = word.find(|c: char| !(c.is_ascii_digit() || "+-.,".contains(c)))?;
    let (number, unit) = word.split_at(start);
    let unit = match unit.to_lowercase().as_str() {
        "°" | "deg" | "degrees" => Real::Degrees,
        "k" | "kelvin" => Real::Kelvin,
        _ => return None,
    };
    Some((number, unit))
}

/// A unit can stand by itself: `45 deg` becomes `45deg`.
fn join_units(args: &[&str]) -> Vec<String> {
    let mut joined: Vec<String> = Vec::new();
    for word in args {
        match joined.last_mut() {
            Some(n) if real(n).is_none() && real(word).is_some_and(|r| r.0.is_empty()) => {
                n.push_str(word)
            }
            _ => joined.push(word.to_string()),
        }
    }
    joined
}

fn is_number(word: &str) -> bool {
    word.parse::<u64>().is_ok()
}

fn number(word: &str) -> Result<f64, String> {
    let n: Option<f64> = word.replace(',', ".").parse().ok();
    n.filter(|n| n.is_finite())
        .ok_or_else(|| format!("{word} is not a number"))
}

/// How much to add on each unit, as a part of the range from -1 to 1: `10`, `-5%`,
/// `10deg` or `-10 thru 10`. `physical` is what the attribute is on each.
fn amounts(
    attribute: &str,
    args: &[&str],
    physical: &[Option<Physical>],
) -> Result<Vec<f64>, String> {
    let joined = join_units(args);
    let words: Vec<&str> = joined.iter().map(String::as_str).collect();
    let (first, last) = match words[..] {
        [one] => (one, one),
        [first, "thru", last] => (first, last),
        _ => return Err(format!("for example: {attribute} 10, -10 or -10 thru 10")),
    };
    let unit = match (real(first), real(last)) {
        (Some((_, a)), Some((_, b))) if a != b => {
            return Err(format!("{first} and {last} are not in the same unit"))
        }
        (a, b) => a.or(b).map(|(_, unit)| unit),
    };
    let bare = |word: &str| match real(word) {
        Some((n, _)) => number(n),
        None => number(word.strip_suffix('%').unwrap_or(word)),
    };
    let (a, b) = (bare(first)?, bare(last)?);
    let steps = (physical.len().max(2) - 1) as f64;
    let each = physical.iter().enumerate().map(|(i, physical)| {
        let n = a + (b - a) * i as f64 / steps;
        let (part, most) = match unit {
            None => (n / 100.0, "100%".to_string()),
            Some(unit) => {
                let (from, to) = physical_in(attribute, unit, *physical)?.ends();
                (n / (to - from), real_text((to - from).abs(), unit))
            }
        };
        match part.abs() <= 1.0 {
            true => Ok(part),
            false => Err(format!("{attribute} can change by {most} at most there")),
        }
    });
    each.collect()
}

/// What `50`, `40 thru 60`, `45deg` or `dmx 128` is on each. `physical` is what the
/// attribute is there.
fn levels(
    attribute: &str,
    args: &[&str],
    physical: &[Option<Physical>],
) -> Result<Vec<u16>, String> {
    let joined = join_units(args);
    let words: Vec<&str> = joined.iter().map(String::as_str).collect();
    let dmx = |n: &str| -> Result<u8, String> {
        let wrong = |_| format!("{n} is not a DMX value from 0 to 255");
        n.parse().map_err(wrong)
    };
    let steps = (physical.len() - 1).max(1) as f64;
    Ok(match words[..] {
        [one] if real(one).is_some() => {
            let (n, unit) = real(one).unwrap_or((one, Real::Degrees));
            let n = number(n)?;
            let each = physical.iter().map(|p| real_level(attribute, n, unit, *p));
            each.collect::<Result<_, _>>()?
        }
        // One unit is enough: pan -30 thru 30deg.
        [first, "thru", last] if real(first).or(real(last)).is_some() => {
            let (a, b) = (real(first), real(last));
            let unit = match (a, b) {
                (Some((_, a)), Some((_, b))) if a != b => {
                    return Err(format!("{first} and {last} are not in the same unit"))
                }
                (Some((_, unit)), _) | (_, Some((_, unit))) => unit,
                (None, None) => Real::Degrees,
            };
            let a = number(a.map_or(first, |a| a.0))?;
            let b = number(b.map_or(last, |b| b.0))?;
            let each = physical.iter().enumerate();
            let each =
                each.map(|(i, p)| real_level(attribute, a + (b - a) * i as f64 / steps, unit, *p));
            each.collect::<Result<_, _>>()?
        }
        ["dmx", n] => vec![u16::from(dmx(n)?) << 8; physical.len()],
        ["dmx", first, "thru", last] => {
            let (a, b) = (f64::from(dmx(first)?), f64::from(dmx(last)?));
            let each = (0..physical.len()).map(|i| (a + (b - a) * i as f64 / steps).round());
            each.map(|n| (n as u16) << 8).collect()
        }
        [one] => vec![level(percent(one)?); physical.len()],
        [first, "thru", last] => {
            let (a, b) = (percent(first)?, percent(last)?);
            (0..physical.len())
                .map(|i| level(a + (b - a) * i as f64 / steps))
                .collect()
        }
        _ => {
            return Err(format!(
                "for example: {attribute} 50, or {attribute} 40 thru 60"
            ))
        }
    })
}

/// Such as `-22.5°` or `4000 K`.
pub fn real_text(value: f64, unit: Real) -> String {
    match unit {
        // Adding zero takes the sign from -0.
        Real::Degrees => format!("{}°", (value * 10.0).round() / 10.0 + 0.0),
        Real::Kelvin => format!("{} K", (value / 10.0).round() * 10.0),
    }
}

/// What the attribute is in the real world, if it is in this unit.
fn physical_in(
    attribute: &str,
    unit: Real,
    physical: Option<Physical>,
) -> Result<Physical, String> {
    physical.filter(|p| p.unit() == unit).ok_or_else(|| {
        let unit = match unit {
            Real::Degrees => "degrees",
            Real::Kelvin => "kelvin",
        };
        format!("not every selected type tells what {attribute} is in {unit}, so use percent")
    })
}

/// The value of an attribute in this unit, on a type that has these ends.
fn real_level(
    attribute: &str,
    value: f64,
    unit: Real,
    physical: Option<Physical>,
) -> Result<u16, String> {
    let physical = physical_in(attribute, unit, physical)?;
    physical.level(value).ok_or_else(|| {
        let (a, b) = physical.ends();
        let end = |v| real_text(v, unit);
        format!(
            "{attribute} goes from {} to {} there, not {}",
            end(a.min(b)),
            end(a.max(b)),
            end(value)
        )
    })
}

/// Beats per minute, as hundredths.
pub fn tempo(word: &str) -> Result<u16, String> {
    let bpm: Option<f64> = word.replace(',', ".").parse().ok();
    let tempo = bpm.map(|b| (b * SPEED_UNIT).round());
    let range = f64::from(show::MIN_TEMPO)..=f64::from(show::MAX_TEMPO);
    let tempo = tempo.filter(|t| range.contains(t));
    let tempo = tempo.ok_or("tempo goes from 20 to 300, for example tempo 128")?;
    Ok(tempo as u16)
}

pub fn seconds(word: &str) -> Result<i64, String> {
    Ok((decimal(word, 86_400.0)? * 1e6).round() as i64)
}

/// `UP [DOWN [DELAY]]`. What is not given stays as it was.
fn timing(times: &[&str], old: Option<FadeSettings>) -> Result<FadeSettings, String> {
    let times: Vec<i64> = times.iter().map(|t| seconds(t)).collect::<Result<_, _>>()?;
    Ok(FadeSettings {
        up_us: times[0],
        down_us: *times.get(1).unwrap_or(&times[0]),
        delay_us: *times.get(2).unwrap_or(&old.map_or(0, |t| t.delay_us)),
        curve: old.map_or(Curve::Linear, |t| t.curve),
    })
}

fn no_part(cue: &str, part: u8) -> String {
    format!("cue {cue} has no part {part}")
}

/// Of something that is called by a name in commands.
/// The name, the time and the command in `[FREE] NAME at WHEN do COMMAND`.
/// A name can have `at` and `do` in it: WHEN is from the last `at` before the
/// first `do` that has a whole WHEN before it.
#[allow(clippy::type_complexity)]
fn add_words<'a, 'b>(
    words: &'b [&'a str],
) -> Result<
    (
        &'b [&'a str],
        calendar::Timing,
        Option<calendar::Missed>,
        &'b [&'a str],
    ),
    String,
> {
    let mut why = None;
    for (i, _) in words.iter().enumerate().filter(|(_, w)| **w == "do") {
        let head = &words[..i];
        let Some(at) = head.iter().rposition(|w| *w == "at") else {
            continue;
        };
        match calendar::read_timing(&head[at..]) {
            Ok((timing, missed)) if at > 0 && i + 1 < words.len() => {
                return Ok((&head[..at], timing, missed, &words[i + 1..]))
            }
            Ok(_) => {}
            Err(e) => why = why.or(Some(e)),
        }
    }
    Err(why.unwrap_or_else(|| actions::wrong_use("calendar")))
}

fn check_word(name: &str) -> Result<(), String> {
    let fits = |c: char| c.is_alphanumeric() || c == '_';
    let starts = name.starts_with(char::is_alphabetic);
    if !starts || !name.chars().all(fits) || name.chars().count() > 30 || name == cues::ALL {
        return Err("the name must be one word of letters and numbers, up to 30".into());
    }
    Ok(())
}

/// Points in percent: where the fader is, and what that gives.
fn curve(name: &str, words: &[&str]) -> Result<Shape, String> {
    check_word(name)?;
    if CURVES.contains(&name) || name == "off" {
        return Err(format!("{name} is always there, use another name"));
    }
    let all: Result<Vec<u16>, String> = words
        .iter()
        .map(|w| Ok(level(decimal(w.trim_end_matches(','), 100.0)?)))
        .collect();
    let all = all?;
    let (at, gives) = (all.iter().step_by(2), all.iter().skip(1).step_by(2));
    let shape = Shape(at.copied().zip(gives.copied()).collect());
    match all.len() % 2 == 0 && is_curve(&shape) {
        true => Ok(shape),
        false => Err(format!(
            "give 2 to {MAX_POINTS} points from left to right, each as fader and value in percent, for example 0 0 50 20 100 100"
        )),
    }
}

/// Percent, with a tenth if there is one.
fn whole(level: u16) -> f64 {
    (f64::from(level) / 65.535).round() / 10.0
}

fn level(percent: f64) -> u16 {
    (percent / 100.0 * 65535.0).round() as u16
}

/// A file can have thousands of fixtures, and a reply must still be read.
const MOST_RUNS: usize = 20;
const MOST_NAMES: usize = 10;
const LONGEST_NAME: usize = 40;

/// Numbers from low to high, such as `3, 5-8 and 12 more`.
fn number_list(numbers: &[u32]) -> String {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &n in numbers {
        match runs.last_mut() {
            Some((_, last)) if last.checked_add(1) == Some(n) => *last = n,
            _ => runs.push((n, n)),
        }
    }
    let shown = runs.iter().take(MOST_RUNS);
    let words = shown.map(|&(a, b)| match a == b {
        true => a.to_string(),
        false => format!("{a}-{b}"),
    });
    let mut out = words.collect::<Vec<_>>().join(", ");
    let rest = runs.iter().skip(MOST_RUNS);
    let more: u64 = rest.map(|&(a, b)| u64::from(b - a) + 1).sum();
    if more > 0 {
        out += &format!(" and {more} more");
    }
    out
}

/// The first of these names, and how many more there are.
fn name_list(names: &[&str]) -> String {
    let short = |name: &&str| match name.char_indices().nth(LONGEST_NAME) {
        _ if name.is_empty() => "(no name)".to_string(),
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.to_string(),
    };
    let shown = names.iter().take(MOST_NAMES).map(short);
    let mut out = shown.collect::<Vec<_>>().join(", ");
    if names.len() > MOST_NAMES {
        out += &format!(" and {} more", names.len() - MOST_NAMES);
    }
    out
}

/// More than this in one command is a typing mistake.
const MAX_UNITS: u64 = 512;

/// `25`, `25 thru 30` or `25-30`, and the words after it.
fn range<'a>(args: &'a [&'a str]) -> Result<(u64, u64, &'a [&'a str]), String> {
    let (first, rest) = args.split_first().ok_or("which units?")?;
    let (first, last, rest) = match (first.split_once('-'), rest) {
        (Some((a, b)), _) => (a, b, rest),
        (None, ["thru", last, rest @ ..]) => (*first, *last, rest),
        _ => (*first, *first, rest),
    };
    let number = |w: &str| {
        let n = w.parse::<u64>().ok().filter(|n| (1..=99_999).contains(n));
        n.ok_or_else(|| format!("{w} is not a unit number"))
    };
    let (from, to) = (number(first)?, number(last)?);
    if from > to || to - from >= MAX_UNITS {
        return Err(format!(
            "give the lowest unit first, and at most {MAX_UNITS} units"
        ));
    }
    Ok((from, to, rest))
}

/// In order.
pub fn universes(units: &Units) -> Vec<i64> {
    let all = units.values().flat_map(Unit::starts);
    let all: BTreeSet<i64> = all.filter_map(|(u, _)| i64::try_from(u).ok()).collect();
    all.into_iter().collect()
}

/// Also for universes that have their own places but no units yet.
fn check_outputs(outputs: &Routes, units: &Units) -> Result<(), String> {
    let mut all = universes(units);
    all.extend(outputs.own.keys());
    outputs.targets(&all).map(|_| ())
}

/// `sacn 10.0.0.5 101`, for universes from `from` on.
fn route(words: &[&str], from: i64) -> Result<Route, String> {
    let usage = "say how and where to send, for example output 1 thru 4 artnet 10.0.0.5";
    let (protocol, rest) = match words {
        ["sacn", rest @ ..] => (Protocol::Sacn, rest),
        ["artnet" | "art-net", rest @ ..] => (Protocol::Artnet, rest),
        _ => return Err(usage.into()),
    };
    let (to, rest) = match rest {
        [address, rest @ ..] if address.contains('.') => {
            let port = match protocol {
                Protocol::Sacn => SACN_PORT,
                Protocol::Artnet => ARTNET_PORT,
            };
            let one = |address: &str| {
                let plain = |_| address.parse().map(|ip| SocketAddrV4::new(ip, port));
                let to = address.parse().or_else(plain);
                to.map_err(|_| format!("{address} is not an address such as 10.0.0.5"))
            };
            let to = match address.split_once(',') {
                None => (one(address)?, None),
                Some((first, second)) => (one(first)?, Some(one(second)?)),
            };
            (Some(to), rest)
        }
        rest => (None, rest),
    };
    let (to, second) = (to.map(|t| t.0), to.and_then(|t| t.1));
    let shift = match rest {
        [] if protocol == Protocol::Sacn => 0,
        [] => -1,
        [first] => {
            let first = first.parse::<u16>();
            let first = first.map_err(|_| "the universe there must be a number")?;
            i64::from(first) - from
        }
        _ => return Err(usage.into()),
    };
    if to.is_none() && protocol == Protocol::Artnet {
        return Err("Art-Net needs the address of a receiver, for example output 1 artnet 10.0.0.5. It is not sent to everybody".into());
    }
    let route = Route {
        protocol,
        to,
        shift,
        second,
    };
    route.target(from).map(|_| route)
}

impl Editor {
    pub fn new(rig: Rig, show: Show) -> Editor {
        let types = Arc::new(rig.types);
        let taken = Taken::default();
        types.values().for_each(|profile| taken.add(profile));
        let mut show = show;
        let hands = std::mem::take(&mut show.hands);
        let mut editor = Editor {
            current: None,
            fade: FadeSettings {
                delay_us: 0,
                up_us: 0,
                down_us: 0,
                curve: Curve::Linear,
            },
            kinds: Kinds {
                of: BTreeMap::new(),
                order: Vec::new(),
                types: types.clone(),
            },
            types,
            rig: rig.units,
            units: BTreeMap::new(),
            attributes: Vec::new(),
            selection: Vec::new(),
            reference: None,
            before: None,
            walk: None,
            state: State {
                taken,
                show,
                list: MAIN,
                hands: Hands(BTreeMap::from([(1, Hand::new(1))])),
                hand: 1,
                touched: BTreeSet::new(),
            },
            undo: Vec::new(),
            redo: Vec::new(),
            older: Vec::new(),
            newer: Vec::new(),
            log: Log::default(),
            made: Made::default(),
            gesture: None,
            keep_empty: false,
            on_behalf: None,
            keep_outputs: false,
            in_song: false,
            in_calendar: false,
            in_timeline: false,
            moved: Vec::new(),
            last_id: 0,
            // Undo can go back further than this run.
            steps: 1 << 32,
            recording: None,
            desk_hand: None,
            delegations: Default::default(),
            scratch: false,
            desk_contexts: BTreeMap::new(),
            places: BTreeMap::new(),
            limits: None,
            locks: Locks::default(),
            denied: false,
            blocked: false,
            mixes: Vec::new(),
            colours: colour_library::Library::default(),
            applied: None,
            in_macro: None,
            id: EDITORS.fetch_add(1, Ordering::Relaxed),
            revision: 0,
            stored: None,
            hands_us: None,
            touched: BTreeSet::new(),
            put: BTreeSet::new(),
            kept: BTreeSet::new(),
            asleep: Hands::default(),
        };
        editor.patched();
        editor.set_hands(hands);
        editor
    }

    /// What the plugins that are on can do. A list that mixes in one of these ways has
    /// its formula, so it goes on without the plugin and does not change with it.
    pub fn set_mixes(&mut self, mixes: Vec<Arc<Formula>>) {
        self.mixes = mixes;
    }

    pub fn mixes(&self) -> &[Arc<Formula>] {
        &self.mixes
    }

    /// The emitter data and gel books that were read.
    pub fn colour_library(&self) -> &colour_library::Library {
        &self.colours
    }

    /// Read the colour library beside `show`, if it is in another folder than
    /// the one that was read last. What was left out and why, if it was read.
    pub fn follow_colours(&mut self, show: Option<&Path>) -> &[String] {
        match self.colours.follow(show) {
            true => self.colours.problems(),
            false => &[],
        }
    }

    /// Read the colour library again. What was left out and why.
    pub fn reread_colours(&mut self) -> &[String] {
        self.colours.reread();
        self.colours.problems()
    }

    /// `gel BOOK NUMBER`, and with `check` before it, to only say what it would
    /// do. Also `gel blend PERCENT`.
    fn gel(&mut self, rest: &str) -> Result<String, String> {
        let text = rest.trim();
        if let Some(percent) = self.blend_of(text) {
            return self.blend(percent);
        }
        if after_save(text).is_some() {
            return Err("gel save is only done at the desk".into());
        }
        if text.starts_with("import ") || text.starts_with("import! ") {
            let line = format!("gel {text}");
            if actions::is_gel_import(&line) {
                return Err("gel import is only done at the desk".into());
            }
        }
        let (check, text) = after_check(text);
        let (name, number) = text
            .rsplit_once(char::is_whitespace)
            .ok_or_else(|| actions::wrong_use("gel"))?;
        let book = self.colours.book(name).ok_or_else(|| {
            let books: Vec<&str> = self.colours.books().map(|b| b.name()).collect();
            let there = match books.is_empty() {
                true => "there is none in colour/books beside the show".to_string(),
                false => format!("there is {}", books.join(", ")),
            };
            format!("there is no gel book {}: {there}", name.trim())
        })?;
        let filter = book
            .filters()
            .iter()
            .find(|f| f.number().to_lowercase() == number.to_lowercase())
            .ok_or_else(|| format!("there is no filter {number} in {}", book.name()))?;
        if self.selection.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let (book, filter) = (book.name().to_string(), filter.clone());
        if check {
            return Ok(self.matched(&book, &filter, None)?.1);
        }
        let run = self.in_macro.map(|m| m.run);
        self.apply(book, filter, None, run)
    }

    /// Whether this is done in a macro.
    pub(crate) fn in_macro(&self) -> bool {
        self.in_macro.is_some()
    }

    /// `gel save BOOK NUMBER [NAME]`, from the words after `save`. `values` are
    /// what the selected units have, from [`Editor::capture_keys`]. With `dry`
    /// nothing is written.
    pub(crate) fn gel_save(
        &mut self,
        words: &str,
        values: &BTreeMap<Key, u16>,
        dry: bool,
    ) -> Result<String, String> {
        let (book, number, called) = self.save_words(words)?;
        let folder = self.colours.folder().map(Path::to_path_buf);
        let folder = folder.ok_or("there is no show, so there is no folder for the book")?;
        let (mixes, lamps, skipped) = self.mixes_now(values)?;
        let mut old_name = None;
        // Where the fader was for channels that are kept and now move with it.
        let mut moved_from = None;
        let mut change = |old: Option<&Book>| {
            old_name = old.map(|b| b.name().to_string());
            let mut filters = old.into_iter().flat_map(|b| b.filters());
            let filter = filters.find(|f| f.number().to_lowercase() == number.to_lowercase());
            moved_from = mixes.iter().find_map(|new| {
                let mut saved = filter?.saved().iter();
                let old = saved.find(|m| m.is(&new.manufacturer, &new.model, &new.mode))?;
                let kept = old.levels.keys().any(|k| !new.levels.contains_key(k));
                (kept && (old.fader - new.fader).abs() > 1e-6).then_some(old.fader)
            });
            Book::saving(old, &book, &number, called.as_deref(), &mixes)
        };
        let file = match dry {
            true => {
                let old = self.colours.book(&book);
                change(old)?;
                None
            }
            false => Some(colour_library::store_gel(&folder, &book, change)?),
        };
        let mut reply = format!(
            "saved {number} in {}: {}, lamps: {lamps}, skipped: {skipped}, fader at {:.0}",
            old_name.as_ref().unwrap_or(&book),
            match mixes.len() {
                1 => "1 type".to_string(),
                n => format!("{n} types"),
            },
            mixes[0].fader,
        );
        if let Some(from) = moved_from {
            reply += &format!(
                ". Channels saved before at fader {from:.0} are kept and now go with fader {:.0}",
                mixes[0].fader
            );
        }
        if let Some(file) = file {
            self.colours.reread();
            if self.colours.book(&book).is_none() {
                return Err(format!(
                    "{} was written but is not read: {}",
                    file.display(),
                    self.colours.problems().join("; ")
                ));
            }
            reply += &format!(", to {}", file.display());
        }
        Ok(reply)
    }

    /// The book, number and name in the words after `gel save`. The book is the
    /// longest one there that is followed by a number, or else all before the
    /// first word that starts with a digit.
    fn save_words(&self, words: &str) -> Result<(String, String, Option<String>), String> {
        let words: Vec<&str> = words.split_whitespace().collect();
        let digit = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit());
        let there = (1..words.len())
            .rev()
            .filter(|&i| digit(&words[i]))
            .find(|&i| self.colours.book(&words[..i].join(" ")).is_some());
        let at = there
            .or_else(|| words.iter().position(digit).filter(|&i| i > 0))
            .ok_or("say a book and then a number that starts with a digit, for example gel save Mine 1 Warm")?;
        let called = words[at + 1..].join(" ");
        Ok((
            words[..at].join(" "),
            words[at].to_string(),
            (!called.is_empty()).then_some(called),
        ))
    }

    /// The colour channels of the selected lamps, by type, then the lamps that
    /// have some and those that have none.
    fn mixes_now(&self, values: &BTreeMap<Key, u16>) -> Result<(Vec<Saved>, usize, usize), String> {
        let fader = self.applied.as_deref().filter(|a| a.editor == self.id);
        let fader = fader.map_or(mix::HYBRID, |a| a.fader) * 100.0;
        let mut mixes: Vec<Saved> = Vec::new();
        let (mut lamps, mut skipped) = (0, 0);
        for (unit, cells_of) in self.selected_cells() {
            let profile = self.kinds.profile(&unit);
            let kind = profile.and_then(type_of);
            let (Some(profile), Some([manufacturer, model, mode])) = (profile, kind) else {
                skipped += 1;
                continue;
            };
            let inverted = inverted(profile);
            let mut levels = BTreeMap::new();
            for name in colour_channels(profile, &cells_of, &inverted) {
                if let Some(&value) = values.get(&(unit.clone(), name.to_string())) {
                    let light = match inverted.contains(name) {
                        true => u16::MAX - value,
                        false => value,
                    };
                    levels.insert(name.to_string(), light);
                }
            }
            if levels.is_empty() {
                skipped += 1;
                continue;
            }
            lamps += 1;
            match mixes
                .iter_mut()
                .find(|m| m.is(&manufacturer, &model, &mode))
            {
                Some(mix) => {
                    for (name, level) in levels {
                        if *mix.levels.entry(name.clone()).or_insert(level) != level {
                            return Err(format!(
                                "two lamps of {manufacturer} {model}, {mode} have different values of {name}. Nothing was saved"
                            ));
                        }
                    }
                }
                None => mixes.push(Saved {
                    manufacturer,
                    model,
                    mode,
                    fader,
                    levels,
                }),
            }
        }
        match mixes.is_empty() {
            true => Err("select lamps with colour channels first".into()),
            false => Ok((mixes, lamps, skipped)),
        }
    }

    /// The selected units, each with its selected cells, `None` for all of it.
    fn selected_cells(&self) -> BTreeMap<String, BTreeSet<Option<u64>>> {
        let mut units: BTreeMap<String, BTreeSet<Option<u64>>> = BTreeMap::new();
        for target in self.selected() {
            units.entry(target.unit).or_default().insert(target.cell);
        }
        units
    }

    /// What `filter` does with the fader at `blend`, or as `gel` does it for
    /// `None`: saved mixes wherever their fader was, the rest in the middle.
    fn outlook(&self, filter: &Filter, blend: Option<f64>) -> Result<Outlook, String> {
        let mut values = BTreeMap::new();
        let mut rest = Vec::new();
        let (mut saved, mut uncovered, mut others) = (0, 0, 0);
        let mut fixed = 0;
        // Those with a saved mix that the fader is away from.
        let mut away = Vec::new();
        let mut positions = Vec::new();
        for (unit, cells_of) in self.selected_cells() {
            let found = self.kinds.profile(&unit).and_then(|profile| {
                let [manufacturer, model, mode] = type_of(profile)?;
                let mut all = filter.saved().iter();
                let mix = all.find(|m| m.is(&manufacturer, &model, &mode))?;
                let channels = colour_channels(profile, &cells_of, &inverted(profile));
                let has = channels.iter().any(|n| mix.levels.contains_key(*n));
                has.then_some((profile, mix, channels))
            });
            let elsewhere =
                |mix: &Saved| blend.is_some_and(|f| (f * 100.0 - mix.fader).abs() > 1e-6);
            // The fader does not move a lamp with flags, also not from a
            // saved mix to the guess.
            let flags = found.as_ref().is_some_and(|f| by_flags(&self.colours, f.0));
            match found {
                Some((profile, mix, channels)) if flags || !elsewhere(mix) => {
                    saved += 1;
                    fixed += usize::from(flags);
                    if !flags {
                        positions.push(mix.fader);
                    }
                    let inverted = inverted(profile);
                    for name in channels {
                        let turned = inverted.contains(name);
                        let light = mix.levels.get(name).copied();
                        uncovered += usize::from(light.is_none());
                        // An ink without a value is left, an emitter is dark.
                        if light.is_none() && is_ink(name, turned) {
                            continue;
                        }
                        let light = light.unwrap_or(0);
                        let value = if turned { u16::MAX - light } else { light };
                        values.insert((unit.clone(), name.to_string()), value);
                    }
                }
                found => {
                    if found.is_some() {
                        away.push(unit.clone());
                    }
                    others += 1;
                    let cells = cells_of.into_iter().map(|c| (unit.clone(), c));
                    rest.extend(cells);
                }
            }
        }
        let fader = blend.unwrap_or_else(|| match positions.first() {
            Some(&first) if others == 0 && positions.iter().all(|&p| p == first) => first / 100.0,
            _ => mix::HYBRID,
        });
        let selected = rest.iter().map(|(u, c)| (u.as_str(), *c));
        let kinds = &self.kinds;
        let calculated = match blend.is_none() && others == 0 && saved > 0 {
            true => None,
            false => Some(match_selection(
                &self.colours,
                filter,
                blend.unwrap_or(mix::HYBRID),
                selected,
                |u| kinds.profile(u),
            )),
        };
        let mut found = match calculated {
            Some(Ok(found)) => found,
            Some(Err(e)) if saved == 0 => return Err(e),
            _ => Matched {
                values: BTreeMap::new(),
                score: None,
                selected: others,
                estimated: 0,
                estimates: Vec::new(),
                guessed: 0,
                reached: true,
                skipped: others,
                dark: 0,
            },
        };
        found.selected += saved;
        let got = |unit: &&String| found.values.keys().any(|(u, _)| u == *unit);
        let moved = away.iter().filter(got).count();
        let left = away.len() - moved;
        found.values.extend(values);
        Ok(Outlook {
            found,
            saved,
            fixed,
            moved,
            left,
            uncovered,
            fader,
        })
    }

    /// What `filter` does to the selection, as `gel` would, the lamps that get
    /// a saved mix, and those of them with flags. Nothing is changed.
    pub(crate) fn gel_outlook(&self, filter: &Filter) -> Result<(Matched, usize, usize), String> {
        let outlook = self.outlook(filter, None)?;
        Ok((outlook.found, outlook.saved, outlook.fixed))
    }

    /// The command that applies the filter `number` of `book`. None if no
    /// command says that, as for a number with a space.
    pub(crate) fn gel_line(&self, book: &str, number: &str) -> Option<String> {
        if number.contains(char::is_whitespace) {
            return None;
        }
        // `gel` trims what it gets, and books are found without the space
        // around their names. A book whose name starts with `check ` is said with a capital, which
        // is not the word, as books are also found without regard to case.
        let short = book.trim();
        let said = match (short.strip_prefix("check"), short.strip_prefix("save")) {
            (Some(rest), _) => format!("Check{rest}"),
            (_, Some(rest)) => format!("Save{rest}"),
            _ => short.to_string(),
        };
        [short.to_string(), said].into_iter().find_map(|name| {
            let text = format!("{name} {number}");
            let (check, after) = after_check(&text);
            let (name, last) = after.rsplit_once(char::is_whitespace)?;
            let same = self.colours.book(name).is_some_and(|b| b.name() == book);
            let plain = !check && after_save(&text).is_none() && self.blend_of(&text).is_none();
            (plain && same && last == number).then(|| format!("gel {text}"))
        })
    }

    /// The percent of `gel blend PERCENT`, from the words after `gel`. As with
    /// `check`, a book can be named blend: what is one of its filters is that.
    fn blend_of<'a>(&self, rest: &'a str) -> Option<&'a str> {
        let ["blend", last] = rest.split_whitespace().collect::<Vec<_>>()[..] else {
            return None;
        };
        let filter = self.colours.book("blend").is_some_and(|book| {
            let mut numbers = book.filters().iter().map(|f| f.number().to_lowercase());
            numbers.any(|n| n == last.to_lowercase())
        });
        (!filter).then_some(last)
    }

    /// What `gel blend` would set again, if `rest` says that and a filter is
    /// applied.
    pub(crate) fn blend_keys(&self, rest: &str) -> impl Iterator<Item = &Key> {
        let applied = self.blend_of(rest).and(self.applied.as_deref());
        applied.into_iter().flat_map(|a| a.values.keys())
    }

    pub(crate) fn set_in_macro(&mut self, now: Option<InMacro>) -> Option<InMacro> {
        std::mem::replace(&mut self.in_macro, now)
    }

    /// `gel blend PERCENT`: the filter that `gel` applied, with the fader
    /// there, from 0 for the most light to 100 for the most like the filter.
    fn blend(&mut self, percent: &str) -> Result<String, String> {
        let fader = percent.parse::<f64>().ok();
        let fader = fader
            .filter(|p| (0.0..=100.0).contains(p))
            .ok_or_else(|| format!("{percent} is not a number from 0 to 100"))?;
        let applied = self.applied.clone().filter(|a| a.editor == self.id);
        let applied = applied.ok_or("use gel on this selection first, then gel blend")?;
        if self
            .in_macro
            .is_some_and(|m| m.waited && applied.run != Some(m.run))
        {
            return Err(
                "the macro has waited, so its gel blend moves only a filter that it applied itself"
                    .into(),
            );
        }
        if !self.still_there(&applied) {
            return Err("the filter has changed in the library, so use gel again".into());
        }
        if !self.unchanged(&applied) {
            return Err("what gel set has changed since, so use gel again".into());
        }
        let (book, filter) = (applied.book.clone(), applied.filter.clone());
        self.apply(book, filter, Some(fader / 100.0), applied.run)
    }

    /// Whether the library still has the filter as it was applied, also after
    /// it was read again.
    fn still_there(&self, applied: &Applied) -> bool {
        let book = self.colours.book(&applied.book);
        let number = applied.filter.number();
        let now = book.and_then(|b| b.filters().iter().find(|f| f.number() == number));
        now == Some(&applied.filter)
    }

    /// Whether what `gel` set is still there as it was.
    fn unchanged(&self, applied: &Applied) -> bool {
        if applied.hand != self.state.hand || applied.patch != *self.patch() {
            return false;
        }
        let own = self.state.own();
        applied.values.iter().all(|(key, value)| {
            own.get(key)
                .is_some_and(|e| e.value == *value && e.preset.is_none())
        })
    }

    /// The book and number of the filter that `gel blend` would move now, where
    /// its fader is, from 0 to 100, and what it has set.
    pub(crate) fn blendable(&self) -> Option<(&str, &str, f64, &BTreeMap<Key, u16>)> {
        let applied = self.applied.as_deref().filter(|a| a.editor == self.id)?;
        (self.still_there(applied) && self.unchanged(applied)).then(|| {
            let number = applied.filter.number();
            let percent = applied.fader * 100.0;
            (applied.book.as_str(), number, percent, &applied.values)
        })
    }

    /// Whether `gel blend PERCENT` moves the fader for every whole percent, and
    /// is not a filter of a book named blend.
    pub(crate) fn blend_is_free(&self) -> bool {
        (0..=100).all(|p| self.blend_of(&format!("blend {p}")).is_some())
    }

    /// Which of the editors of the shows that were opened this is.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// What `filter` does to the selection, see [`Editor::outlook`], and the
    /// reply.
    fn matched(
        &self,
        book: &str,
        filter: &Filter,
        blend: Option<f64>,
    ) -> Result<(Outlook, String), String> {
        let outlook = self.outlook(filter, blend)?;
        let found = &outlook.found;
        let estimate = match found.estimated {
            0 => "",
            _ => " (estimate)",
        };
        let dark = match found.dark {
            0 => String::new(),
            1 => ". 1 part is set dark, as it cannot mix colours".into(),
            n => format!(". {n} parts are set dark, as they cannot mix colours"),
        };
        let score = match found.score {
            Some(score) => format!("lowest score {score:.0}{estimate}"),
            None if found.guessed > 0 => format!("score N/A{estimate}"),
            None => "no score".into(),
        };
        let mut reply = format!(
            "{} {} from {}: {score}. {} selected, {} estimated, {} skipped{dark}",
            filter.number(),
            filter.name(),
            book,
            found.selected,
            found.estimated,
            found.skipped
        );
        if found.guessed > 0 && found.score.is_some() {
            reply += &format!(". {} guessed from flags, score N/A", found.guessed);
        }
        if blend.is_some() && found.guessed + outlook.fixed > 0 {
            reply += ". The fader does nothing for lamps with flags";
        }
        if outlook.saved > 0 {
            reply += &format!(". {} with the saved mix", outlook.saved);
        }
        if outlook.moved > 0 {
            reply += &format!(
                ". The fader is not where it was saved: {} with the calculated mix",
                outlook.moved
            );
        }
        if outlook.left > 0 {
            reply += &format!(
                ". The fader is not where it was saved and there is no calculated mix: {} left as they are",
                outlook.left
            );
        }
        if outlook.uncovered > 0 {
            reply += &format!(". {} channels have no saved value", outlook.uncovered);
        }
        if filter.curve().is_none() && found.skipped > outlook.left {
            reply += ". Without a curve, only saved types can be set";
        }
        Ok((outlook, reply))
    }

    /// Set what `filter` does, as one step, and keep it for `gel blend`.
    fn apply(
        &mut self,
        book: String,
        filter: Filter,
        blend: Option<f64>,
        run: Option<u64>,
    ) -> Result<String, String> {
        let (outlook, reply) = self.matched(&book, &filter, blend)?;
        let fader = outlook.fader;
        let values = outlook.found.values;
        let reply = self.edit(|s, _, _| {
            for (key, value) in &values {
                s.enter(key.clone(), *value);
            }
            Ok(reply)
        })?;
        self.applied = Some(Arc::new(Applied {
            editor: self.id,
            hand: self.state.hand,
            values,
            patch: self.patch().clone(),
            book,
            filter,
            fader,
            run,
        }));
        Ok(reply)
    }

    fn find_mix(&self, word: &str) -> Result<Mix, String> {
        if let Some(mix) = Mix::ALL.into_iter().find(|m| m.word() == word) {
            return Ok(mix);
        }
        let own = self.mixes.iter().find(|f| f.id() == word);
        own.cloned().map(Mix::Own).ok_or_else(|| {
            let ready = Mix::ALL;
            let own = self.mixes.iter().map(|f| f.id());
            let words: Vec<&str> = ready.iter().map(Mix::word).chain(own).collect();
            let more = match word.contains('/') {
                true => ". For one of a plugin, the plugin must be on",
                false => "",
            };
            format!("a list mixes as one of {}{more}", words.join(", "))
        })
    }

    fn mix_lines(&self) -> String {
        let own = self.mixes.iter();
        let own = own.map(|f| format!("{}: {}, {}", f.id(), f.name(), f.text()));
        let ready = Mix::ALL;
        let ready: Vec<&str> = ready.iter().map(Mix::word).collect();
        let first = format!("always there: {}", ready.join(", "));
        std::iter::once(first)
            .chain(own)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Look at the patch again after it changed.
    fn patched(&mut self) {
        let patch = self.patch();
        let units = patch.iter().map(|(n, u)| (*n, u.fixture.clone())).collect();
        let types: BTreeSet<&String> = patch.values().map(|u| &u.kind).collect();
        let profiles = types.iter().filter_map(|t| self.types.get(*t));
        let names: BTreeSet<String> = profiles
            .flat_map(|p| p.names().filter(|n| rig::takes(p, n)))
            .map(|n| cells::plain(n).0)
            .collect();
        self.kinds = Kinds::new(self.patch(), &self.types);
        self.units = units;
        self.attributes = names.into_iter().collect();
        let kinds = &self.kinds;
        self.selection.retain(|id| kinds.target(id).is_some());
    }

    /// Another type to patch. One that is there cannot become something else,
    /// because units may use it, also after undo.
    pub fn add_type(&mut self, name: &str, profile: Profile) -> Result<(), String> {
        match self.types.get(name) {
            Some(old) if *old == profile => Ok(()),
            Some(_) => Err(format!("there is another type {name}")),
            None => {
                self.state.taken.add(&profile);
                Arc::make_mut(&mut self.types).insert(name.to_string(), profile);
                self.kinds.types = self.types.clone();
                Ok(())
            }
        }
    }

    pub fn types(&self) -> &Types {
        &self.types
    }

    /// The units, their types and addresses.
    pub fn patch(&self) -> &Units {
        self.state.show.patch.as_ref().unwrap_or(&self.rig)
    }

    /// The selected units and cells that have the attribute, and with `effect`
    /// only those where it can move.
    pub fn having(&self, attribute: &str, effect: bool) -> Vec<Target> {
        let mut found = self.kinds.having(&self.selection, attribute);
        found.retain(|t| !effect || self.fades(t, attribute));
        found
    }

    fn fades(&self, target: &Target, attribute: &str) -> bool {
        let profile = self.kinds.profile(&target.unit);
        let how = profile.and_then(|p| p.transition(&target.name(attribute)));
        how == Some(Transition::Fade)
    }

    /// Whether an effect can move this on some patched lamp.
    pub fn moveable(&self, attribute: &str) -> bool {
        let all = self.kinds.having(&self.kinds.order, attribute);
        all.iter().any(|t| self.fades(t, attribute))
    }

    /// The first place in the rig that has the attribute.
    pub fn example(&self, attribute: &str) -> Option<Target> {
        let mut units = self.units.values();
        units.find_map(|id| {
            let found = self.kinds.having(std::slice::from_ref(id), attribute);
            found.into_iter().next()
        })
    }

    /// The type of a unit, by id.
    pub fn profile(&self, unit: &str) -> Option<&Profile> {
        self.kinds.profile(unit)
    }

    /// Take the programmers of a show. They wait, so that opening it changes no
    /// light, and there is a new one to work in.
    pub fn set_hands(&mut self, mut hands: Hands) {
        self.places.clear();
        self.delegations = Default::default();
        for hand in hands.0.values_mut() {
            self.state.show.fit(hand, |key| self.kinds.takes(key));
        }
        hands.0.retain(|_, h| h.matters());
        self.asleep = hands.clone();
        for hand in hands.0.values_mut() {
            // It wakes when its user sets something, see [`State::wake`], but
            // not if somebody had paused it.
            hand.asleep = hand.user.is_some() && (hand.on || hand.asleep);
            hand.on = false;
        }
        let new = hands.free();
        hands.0.insert(new, Hand::new(hands.next_since()));
        self.state.hands = hands;
        self.state.hand = new;
        self.revision += 1;
    }

    /// Take over what the engine of a desk that starts again still holds, which
    /// has no previews in it. The programmers of the show go on, each with its
    /// own values. What the engine holds is newer than the show: it goes to
    /// the programmer that wins there, and what it does not hold goes.
    pub fn hold(&mut self, values: BTreeMap<Key, u16>) {
        if values.is_empty() || self.asleep.active().is_empty() {
            return self.take_live(values);
        }
        let mut hands = self.asleep.clone();
        // One of which it holds nothing that should show was paused, or cleared,
        // since. It waits with its values. What another wins says nothing of
        // it: an overridden programmer stays as it was.
        let idle: Vec<u64> = {
            let active = hands.active();
            let mix = hands.together();
            let other = |number, key, value| {
                let mut others = active.iter().filter(|(n, _)| *n != number);
                others.any(|(_, h)| h.values.get(key).is_some_and(|e| e.value == value))
            };
            let idle = active.iter().filter(|(number, h)| {
                let won = h.values.iter();
                let mut won = won.filter(|(k, _)| mix.get(k).is_some_and(|(_, n)| n == number));
                won.clone().next().is_some()
                    && won.all(|(key, entry)| {
                        let held = values.get(key);
                        held.is_none_or(|&v| v != entry.value && other(*number, key, v))
                    })
            });
            idle.map(|(n, _)| *n).collect()
        };
        for (number, hand) in &mut hands.0 {
            if idle.contains(number) {
                hand.on = false;
            } else if hand.on && hand.values.keys().any(|k| !values.contains_key(k)) {
                Arc::make_mut(&mut hand.values).retain(|k, _| values.contains_key(k));
            }
        }
        let number = desk_programmer(&mut hands);
        let mix = hands.together();
        let newer = values.iter().filter(|(key, value)| {
            self.kinds.takes(key) && mix.get(key).is_none_or(|(v, _)| v != *value)
        });
        let newer: Vec<(Key, u16, u64)> = newer
            .map(|(key, &value)| {
                let holder = mix.get(key).map_or(number, |&(_, n)| n);
                (key.clone(), value, holder)
            })
            .collect();
        for (key, value, holder) in newer {
            if let Some(hand) = hands.0.get_mut(&holder) {
                let preset = None;
                Arc::make_mut(&mut hand.values).insert(key, Entry { value, preset });
            }
        }
        self.state.hands = hands;
        self.state.hand = number;
        self.revision += 1;
    }

    /// Take over what is live on a backup. If that is what the programmers of
    /// the show were, they go on. Otherwise all of it is in the programmer that
    /// is worked in.
    pub(crate) fn take_live(&mut self, values: BTreeMap<Key, u16>) {
        let last = self.asleep.active().last().map(|(n, _)| *n);
        let same = self.asleep.together();
        let same =
            same.len() == values.len() && same.iter().all(|(k, (v, _))| values.get(*k) == Some(v));
        if last.is_some() && same && !values.is_empty() {
            let mut hands = self.asleep.clone();
            self.state.hand = desk_programmer(&mut hands);
            self.state.hands = hands;
        } else {
            let values = values.into_iter().filter(|(key, _)| self.kinds.takes(key));
            let entry = |(key, value)| {
                (
                    key,
                    Entry {
                        value,
                        preset: None,
                    },
                )
            };
            *self.state.own_mut() = values.map(entry).collect();
        }
        self.revision += 1;
    }

    /// The values of the programmers where previews are, and whether a cue has
    /// had each.
    pub(crate) fn previews(&self) -> Vec<(Key, Option<u16>, bool)> {
        if self.delegations.active.is_empty() {
            return Vec::new();
        }
        let mix = self.state.hands.together();
        let each = self.delegations.active.values().flat_map(|r| {
            let on = self.state.hands.0.get(&r.hand).is_some_and(|h| h.on);
            let keys = r.draft.keys().filter(move |_| on);
            keys.map(|key| (key.clone(), r.taken.contains(key)))
        });
        each.map(|(key, taken)| {
            let under = mix.get(&key).map(|&(v, _)| v);
            (key, under, taken)
        })
        .collect()
    }

    /// The numbers of the cells of a unit, by id.
    pub fn cells(&self, unit: &str) -> &[u64] {
        self.kinds.profile(unit).map_or(&[], |p| p.cells())
    }

    /// What an id in a selection or group stands for.
    pub fn target(&self, id: &str) -> Option<Target> {
        self.kinds.target(id)
    }

    /// Whether a key or a button can do this later.
    fn can_wait(&self, line: &str) -> Result<(), String> {
        if let Some(commands) = crate::words::translate_beside(line, &self.state.taken)? {
            return commands
                .iter()
                .try_for_each(|line| self.can_wait_plain(line));
        }
        self.can_wait_plain(line)
    }

    fn can_wait_plain(&self, line: &str) -> Result<(), String> {
        let word = line.split_whitespace().next().unwrap_or_default();
        if word == "wait" {
            return Err("only a macro can wait. Make a macro with it, and use run here".into());
        }
        if actions::is_switch(line) {
            return Err(SWITCH_LATER.into());
        }
        if actions::is_gel_save(line) {
            return Err("gel save is done at once, it cannot be kept for later".into());
        }
        if actions::is_gel_import(line) || actions::is_emitter_import(line) {
            return Err("an import is done at once, it cannot be kept for later".into());
        }
        if actions::changes_calendar(line) {
            return Err("the calendar is changed at once, it cannot be kept for later".into());
        }
        if actions::changes_timeline(line) {
            return Err("a timeline is changed at once, it cannot be kept for later".into());
        }
        if actions::is_source(line) {
            return Err("a timecode source is chosen at once, it cannot be kept for later".into());
        }
        if actions::is_give(line) {
            return Err("programmer give is done at once, it cannot be kept for later".into());
        }
        let never = ["key", "map", "help", "lock", "unlock"];
        match !never.contains(&word) && (actions::known(word) || self.sets(word)) {
            true => Ok(()),
            false => Err(format!("there is no action {line}. {}", actions::HOW)),
        }
    }

    /// Whether the outside calendar is from a link, see [`crate::outside_link`].
    pub(crate) fn set_outside_link(&mut self, on: bool) -> Result<String, String> {
        self.edit(|s, _, _| {
            s.show.outside.link = on;
            if on {
                s.show.outside.file = None;
            }
            Ok(String::new())
        })
    }

    /// `outside NAME [skip|catch up] do COMMAND` or `outside NAME off`.
    fn outside_name(&mut self, words: &[&str]) -> Result<String, String> {
        let wrong = || actions::wrong_use("outside");
        let (name, rest) = outside::name_words(words).ok_or_else(wrong)?;
        if let ["off"] = rest {
            return self.edit(|s, _, _| match s.show.outside.names.remove(&name) {
                Some(_) => Ok(format!("events named {name} do nothing")),
                None => Err(format!("{name} has no command")),
            });
        }
        let (missed, command) = match rest {
            ["do", command @ ..] => (calendar::Missed::Skip, command),
            ["skip", "do", command @ ..] => (calendar::Missed::Skip, command),
            ["catch", "up", "do", command @ ..] => (calendar::Missed::CatchUp, command),
            _ => return Err(wrong()),
        };
        let command = self.calendar_command(command, "a calendar entry")?;
        let to = outside::Mapping { command, missed };
        self.edit(|s, _, _| {
            s.show.outside.names.insert(name.clone(), to.clone());
            s.show.outside.check()?;
            Ok(format!("events named {name} have a command"))
        })
    }

    /// What a calendar entry is to run, as it is kept. What a song cannot do,
    /// an entry cannot either.
    fn calendar_command(&self, words: &[&str], who: &str) -> Result<Line, String> {
        let line = words.join(" ");
        if let Some(word @ ("song" | "calendar" | "outside" | "timeline")) = words.first().copied()
        {
            return Err(format!("what {who} does cannot start with {word}"));
        }
        self.can_wait(&line)?;
        if apps::needs_beside(&line, &self.state.taken).is_err() {
            return Err(format!("{who} cannot do anything with files, plugins, other programs or where the light is sent"));
        }
        let kept = self.state.keep_ids(&line)?;
        match keys::fits(&kept) {
            true => Ok(kept),
            false => Err("the command is too long".into()),
        }
    }

    /// Whether it can be a step of a macro.
    fn can_step(&self, line: &str) -> Result<(), String> {
        if let Some(words) = line.strip_prefix("wait ") {
            return wait(words, f64::from(self.show().tempo) / SPEED_UNIT).map(|_| ());
        }
        self.can_wait(line)?;
        match actions::is_step_beside(line, &self.state.taken) {
            true => Ok(()),
            false => Err(format!("a macro cannot do {line}")),
        }
    }

    /// `snapshot NAME save`, with the lists that are on. One undo step.
    pub fn save_snapshot(&mut self, text: &str, on: Vec<Playing>) -> Result<String, String> {
        self.edit(|s, _, _| s.save_snapshot(text, on))
    }

    /// `snapshot SNAPSHOT off`
    pub fn remove_snapshot(&mut self, which: &str) -> Result<String, String> {
        self.edit(|s, _, _| s.remove_snapshot(which))
    }

    /// What to call a snapshot and what it holds, if all of it is still there.
    pub fn snapshot_for_use(&self, which: &str) -> Result<(String, Vec<Playing>), String> {
        self.state.snapshot_for_use(which)
    }

    /// A command as it is kept for a button, and what it does.
    pub fn action(&self, line: &str) -> Result<(Line, String), String> {
        self.can_wait(line)?;
        let kept = self.state.keep_ids(line)?;
        if !keys::fits(&kept) {
            return Err("the command is too long".into());
        }
        let does = self.state.key_does(&kept);
        Ok((kept, does))
    }

    /// The command now, or nothing if what it is for is gone, and what it does.
    pub fn does(&self, line: &Line) -> (Option<String>, String) {
        (self.state.command_of(line).ok(), self.state.key_does(line))
    }

    /// What a control does, in words.
    pub fn control_does(&self, control: &Control) -> String {
        self.state.control_does(control)
    }

    /// Whether a button of a control can do this.
    pub(crate) fn can_press(&self, line: &str) -> Result<(), String> {
        self.can_wait(line)?;
        let word = line.split_whitespace().next().unwrap_or_default();
        match actions::for_control(line, self.sets(word), &self.state.taken) {
            true => Ok(()),
            false => Err(format!(
                "an input cannot do {line}. It can do what plays, selects, sets values or runs effects"
            )),
        }
    }

    pub fn macro_id(&self, which: &str) -> Result<String, String> {
        self.state.show.macros.find(which)
    }

    /// The command that a step is now.
    pub fn command_of(&self, line: &Line) -> Result<String, String> {
        self.state.command_of(line)
    }

    /// The gesture that made the step that Undo takes back next, if one did.
    /// From now on, refuse an Undo or Redo that would change where the light
    /// is sent, for those who cannot choose that.
    pub fn keep_outputs(&mut self, keep: bool) {
        self.keep_outputs = keep;
    }

    /// Whether this is done by a song.
    pub(crate) fn in_song(&self) -> bool {
        self.in_song
    }

    /// From now on a song is run, or with `false` it no longer is. Gives what
    /// it was.
    pub(crate) fn set_in_song(&mut self, now: bool) -> bool {
        std::mem::replace(&mut self.in_song, now)
    }

    /// From now on the calendar runs an entry, or with `false` it no longer
    /// does.
    pub(crate) fn set_in_calendar(&mut self, now: bool) {
        self.in_calendar = now;
    }

    pub(crate) fn in_calendar(&self) -> bool {
        self.in_calendar
    }

    /// Whether a person does what is done now, and not the calendar, a
    /// timeline, a macro that has waited, another program or a plugin.
    pub(crate) fn by_person(&self) -> bool {
        let from = &self.made.from;
        let program = from.starts_with("app ") || from.starts_with("plugin ");
        let waited = self.in_macro.as_ref().is_some_and(|m| m.waited);
        !self.in_calendar && !waited && (self.made.user || !program)
    }

    /// The command as an event keeps it, or why an event cannot run it.
    pub(crate) fn event_command(&self, line: &str) -> Result<Line, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        self.calendar_command(&words, "an event")
    }

    /// Put what was recorded into its timeline, as one step of who started the
    /// recording, whatever does things now.
    pub(crate) fn add_recorded(&mut self, pass: timeline::Pass) -> Result<String, String> {
        let mine = std::mem::replace(&mut self.made, pass.made);
        self.made.what = format!("record {} events into a timeline", pass.events.len());
        let in_calendar = std::mem::replace(&mut self.in_calendar, false);
        let in_song = std::mem::replace(&mut self.in_song, false);
        let in_macro = self.in_macro.take();
        let limits = self.limits.take();
        let gesture = self.gesture.take();
        let done = self.edit(|s, _, _| {
            let found = s.show.timelines.get_mut(&pass.id);
            let found = found.ok_or("the timeline is gone")?;
            let count = pass.events.len();
            found.holds.events.extend(pass.events);
            found.holds.sort();
            found.holds.check()?;
            let (number, name) = (found.about.number, &found.about.name);
            Ok(format!(
                "timeline {number} {name} kept {count} recorded events"
            ))
        });
        (self.in_calendar, self.in_song, self.in_macro) = (in_calendar, in_song, in_macro);
        (self.limits, self.gesture, self.made) = (limits, gesture, mine);
        done
    }

    /// `timeline NUMBER quantize`, to steps of `count` of `unit`.
    pub(crate) fn quantize_timeline(
        &mut self,
        which: &str,
        count: &str,
        unit: &str,
        tempo: f64,
    ) -> Result<String, String> {
        self.edit(|s, _, _| {
            s.change_timeline(which, |t| {
                let step = timeline::grid(t.rate, count, unit, tempo)?;
                let moved = t.quantize(step);
                Ok(format!("{moved} events moved to steps of {count} {unit}"))
            })
        })
    }

    /// Whether what is done as the calendar now is done by a timeline.
    pub(crate) fn set_in_timeline(&mut self, now: bool) {
        self.in_timeline = now;
    }

    /// What to call the calendar or the timeline that does things now.
    pub(crate) fn scheduled(&self) -> &'static str {
        match self.in_timeline {
            true => "a timeline",
            false => "the calendar",
        }
    }

    /// Who does what is done now, if they cannot change the calendar.
    pub(crate) fn calendar_kept_from(&self) -> Option<&'static str> {
        let from = &self.made.from;
        let by = |start: &str| !self.made.user && from.starts_with(start);
        match () {
            _ if self.in_calendar => Some(self.scheduled()),
            _ if self.in_macro() => Some("a macro"),
            _ if self.in_song => Some("a song"),
            _ if by("input ") => Some("an input"),
            _ if by("app ") => Some("another program"),
            _ if by("plugin ") => Some("a plugin"),
            _ => None,
        }
    }

    /// The refusal if this change of the show is to a calendar that is kept
    /// from who makes it, also by way of `restore` or Undo.
    fn check_calendar(&self, old: &Show, new: &Show) -> Result<(), String> {
        let same = old.calendar == new.calendar
            && old.calendar_place == new.calendar_place
            && old.calendar_off == new.calendar_off
            && old.outside == new.outside;
        // The file is chosen only at this computer.
        if let Some(who) = self.sources_kept_from() {
            if old.outside.file != new.outside.file || old.outside.link != new.outside.link {
                return Err(format!(
                    "{who} cannot choose the file of the outside calendar"
                ));
            }
        }
        match self.calendar_kept_from() {
            Some(who) if old.timelines != new.timelines => {
                Err(format!("{who} cannot change timelines"))
            }
            Some(who) if !same => Err(format!("{who} cannot change the calendar")),
            _ => Ok(()),
        }
    }

    /// Who does what is done now, if they cannot choose a timecode source.
    /// Only the person at the computer can.
    fn sources_kept_from(&self) -> Option<&'static str> {
        let user = self.made.user.then_some("a user on the network");
        self.calendar_kept_from().or(user)
    }

    /// As [`Editor::check_calendar`], for the sources of the timecode tracks.
    fn check_sources(&self, old: &Show, new: &Show) -> Result<(), String> {
        match self.sources_kept_from() {
            Some(who) if old.timecode.sources_differ(&new.timecode) => {
                Err(format!("{who} cannot choose a timecode source"))
            }
            _ => Ok(()),
        }
    }

    /// The limits of the user on the network who works from now on. While there
    /// are some, a change that goes past them is refused.
    pub(crate) fn set_limits(&mut self, limits: Option<Limits>) {
        self.limits = limits;
    }

    pub(crate) fn limited(&self) -> bool {
        self.limits.is_some()
    }

    /// What to say when the limits do not allow to change `what`.
    pub(crate) fn deny(&mut self, what: &str) -> String {
        self.denied = true;
        format!("your limits do not let you change {what}")
    }

    /// What to say when `word` cannot be tried after the lines before it.
    pub(crate) fn untried(&mut self, word: &str) -> String {
        // Without limits, only a lock refuses what is tried.
        self.denied |= self.limits.is_some();
        let why = match self.limits.is_some() {
            true => "within your limits",
            false => "while others have locks",
        };
        format!("{word} goes by what the lines before it make the light do, which cannot be tried {why}: send it in a request of its own")
    }

    /// A step begins, which a lock can refuse, see [`Editor::skip_blocked`].
    pub(crate) fn begin_step(&mut self) -> bool {
        self.blocked = false;
        self.denied
    }

    /// Whether a lock refused the step. If so, it is left out and all goes on,
    /// with `denied` as [`Editor::begin_step`] gave it.
    pub(crate) fn skip_blocked(&mut self, denied: bool) -> bool {
        let blocked = std::mem::take(&mut self.blocked);
        if blocked {
            self.denied = denied;
        }
        blocked
    }

    /// Whether [`Editor::deny`] was called since the last time this was asked.
    pub(crate) fn take_denied(&mut self) -> bool {
        std::mem::take(&mut self.denied)
    }

    /// Keep all as it is now, to try something and go back with
    /// [`Editor::end_trial`].
    pub(crate) fn trial(&self) -> Trial {
        Trial {
            backup: self.backup(),
            recording: self.recording.clone(),
            stored: self.stored.clone(),
            touched: self.touched.clone(),
            put: self.put.clone(),
            kept: self.kept.clone(),
            hands_us: self.hands_us,
            current: self.current.clone(),
            held: self.locks.held.clone(),
        }
    }

    pub(crate) fn end_trial(&mut self, trial: Trial) {
        self.restore_backup(trial.backup);
        self.recording = trial.recording;
        self.stored = trial.stored;
        self.touched = trial.touched;
        self.put = trial.put;
        self.kept = trial.kept;
        self.hands_us = trial.hands_us;
        self.current = trial.current;
        self.locks.held = trial.held;
    }

    /// Whether the user may start, stop and set the level of this list. With a
    /// limit on lists it is one of theirs. Without one, all that is in it must
    /// be theirs, and it sets no tempo.
    pub(crate) fn may_play(&mut self, list: u64) -> Result<(), String> {
        let Some(bound) = self.bound(&self.state.show) else {
            return Ok(());
        };
        let found = self.state.show.lists.get(&list);
        let may = match &bound.lists {
            Some(lists) => lists.contains(&list),
            None => found.is_some_and(|l| {
                let order = l.cues.order();
                let mut tempos = order.iter().map(|id| l.cues.tempo(id));
                bound.all_of(&l.cues) && tempos.all(|t| t == Ok(None))
            }),
        };
        if may {
            return Ok(());
        }
        let called = found.map_or("that cue list".to_string(), call_list);
        Err(self.deny(&format!("what plays in {called}")))
    }

    /// What of a store is for the engine: it then takes these from all
    /// programmers, also where the cue had them already.
    fn within(&self, stored: Option<Stored>) -> Option<Stored> {
        let Some(bound) = self.bound(&self.state.show) else {
            return stored;
        };
        let theirs = |list| bound.lists.as_ref().is_none_or(|all| all.contains(&list));
        let (list, cue, mut keys) = stored.filter(|(list, ..)| theirs(*list))?;
        keys.retain(|key| bound.allows(key));
        Some((list, cue, keys))
    }

    /// The limits, with the units that the groups of `show` have.
    fn bound(&self, show: &Show) -> Option<Bound> {
        Some(Bound::of(self.limits.as_ref()?, show))
    }

    /// Whether all that differs between these is within the limits. If not,
    /// what is not.
    fn check_limits(&self, before: &State, after: &State) -> Result<(), String> {
        let Some(bound) = self.bound(&before.show) else {
            return Ok(());
        };
        let may = |key: &Key| match bound.allows(key) {
            true => Ok(()),
            false => {
                let unit = self.number(&key.0);
                let unit = unit.map_or("a unit".to_string(), |n| format!("unit {n}"));
                Err(format!("{} of {unit}", key.1))
            }
        };

        // What is set is sent again, also if it is as it was.
        after.touched.iter().try_for_each(may)?;

        // What the programmers set together.
        let was = before.hands.together();
        let is = after.hands.together();
        for key in was.keys().chain(is.keys()) {
            if was.get(key).map(|v| v.0) != is.get(key).map(|v| v.0) {
                may(key)?;
            }
        }
        // What each of them has.
        let numbers = before.hands.0.keys().chain(after.hands.0.keys());
        for number in numbers.collect::<BTreeSet<_>>() {
            let (was, is) = (before.hands.0.get(number), after.hands.0.get(number));
            if was == is {
                continue;
            }
            let values = |h: Option<&Hand>| h.map(|h| h.values.clone()).unwrap_or_default();
            let (old, new) = (values(was), values(is));
            for key in old.keys().chain(new.keys()) {
                if old.get(key) != new.get(key) {
                    may(key)?;
                }
            }
            // Nor how a programmer acts, if it has what is not theirs.
            let (Some(was), Some(is)) = (was, is) else {
                continue;
            };
            let how = |h: &Hand| (h.name.clone(), h.user.clone(), h.priority, h.on, h.since);
            if how(was) != how(is) {
                old.keys().chain(new.keys()).try_for_each(may)?;
            }
        }

        let (old, new) = (&before.show, &after.show);
        if let Some(what) = changed_outside(old, new) {
            return Err(what.into());
        }

        let lists = old.lists.keys().chain(new.lists.keys());
        for id in lists.collect::<BTreeSet<_>>() {
            let (was, is) = (old.lists.get(id), new.lists.get(id));
            if was != is && !bound.list(*id, was, is) {
                let list = was.or(is).map_or_else(String::new, call_list);
                return Err(format!("this in {list}"));
            }
        }
        self.check_reference_limits(&bound, old, new)?;
        self.check_presets(&bound, old, new)
    }

    /// Authored links may change even where their resolved values are the same.
    /// Check the logical scope as well as the actual hand and cue differences.
    fn check_reference_limits(&self, bound: &Bound, old: &Show, new: &Show) -> Result<(), String> {
        let palettes: BTreeSet<_> = old
            .palettes
            .iter()
            .chain(new.palettes.iter())
            .map(|(_, id, _)| id)
            .collect();
        for id in palettes {
            if old.palettes.get(id) == new.palettes.get(id) {
                continue;
            }
            for show in [old, new] {
                if let Some(p) = show.palettes.get(id) {
                    if !bound.all_of_preset(&p.holds.values, Some(&p.holds.layers)) {
                        return Err(format!("palette {}", p.about.exact()));
                    }
                }
            }
        }
        let presets: BTreeSet<_> = old
            .palette_links
            .keys()
            .chain(new.palette_links.keys())
            .collect();
        for preset in presets {
            let (before, after) = (old.palette_links.get(preset), new.palette_links.get(preset));
            if before == after {
                continue;
            }
            let units: BTreeSet<_> = before
                .into_iter()
                .chain(after)
                .flat_map(|u| u.keys())
                .collect();
            for unit in units {
                let (before, after) = (
                    before.and_then(|m| m.get(unit)),
                    after.and_then(|m| m.get(unit)),
                );
                let attrs: BTreeSet<_> = before
                    .into_iter()
                    .chain(after)
                    .flat_map(|a| a.keys())
                    .collect();
                for attr in attrs {
                    if before.and_then(|a| a.get(attr)) != after.and_then(|a| a.get(attr))
                        && !bound.allows(&(unit.clone(), attr.clone()))
                    {
                        return Err("palette references outside your scope".into());
                    }
                }
            }
        }
        let (a, b) = (&old.group_recipes, &new.group_recipes);
        if a == b {
            return Ok(());
        }
        let may = |id: &str| {
            [old, new].iter().all(|show| {
                show.group_recipes.rules.get(id).is_none_or(|rule| {
                    show.groups.get(&rule.group).is_some_and(|group| {
                        !group.holds.is_empty()
                            && group.holds.iter().all(|unit| {
                                self.kinds.target(unit).is_some_and(|t| {
                                    bound.allows(&(t.unit.clone(), rule.attribute.clone()))
                                })
                            })
                    })
                })
            })
        };
        let ids: BTreeSet<_> = a.rules.keys().chain(b.rules.keys()).collect();
        for id in ids {
            if a.rules.get(id) != b.rules.get(id) && !may(id) {
                return Err("group recipe outside your fixture or attribute scope".into());
            }
        }
        let lists: BTreeSet<_> = a
            .cues
            .keys()
            .chain(b.cues.keys())
            .chain(a.shields.keys())
            .chain(b.shields.keys())
            .chain(a.order.keys())
            .chain(b.order.keys())
            .chain(a.parts.keys())
            .chain(b.parts.keys())
            .collect();
        for at in lists {
            let (ac, bc, ash, bsh) = (
                a.cues.get(at),
                b.cues.get(at),
                a.shields.get(at),
                b.shields.get(at),
            );
            let (ao, bo) = (a.order.get(at), b.order.get(at));
            let (ap, bp) = (a.parts.get(at), b.parts.get(at));
            if ac == bc && ash == bsh && ao == bo && ap == bp {
                continue;
            }
            if bound
                .lists
                .as_ref()
                .is_some_and(|lists| !lists.contains(at))
            {
                return Err("group recipe outside your cue lists".into());
            }
            let cues: BTreeSet<_> = ac
                .into_iter()
                .chain(bc)
                .flat_map(|c| c.keys())
                .chain(ash.into_iter().chain(bsh).flat_map(|c| c.keys()))
                .chain(ao.into_iter().chain(bo).flat_map(|c| c.keys()))
                .chain(ap.into_iter().chain(bp).flat_map(|c| c.keys()))
                .collect();
            for cue in cues {
                let (x, y) = (ac.and_then(|c| c.get(cue)), bc.and_then(|c| c.get(cue)));
                let (xs, ys) = (ash.and_then(|c| c.get(cue)), bsh.and_then(|c| c.get(cue)));
                let (xo, yo) = (ao.and_then(|c| c.get(cue)), bo.and_then(|c| c.get(cue)));
                let (xp, yp) = (ap.and_then(|m| m.get(cue)), bp.and_then(|m| m.get(cue)));
                if xp != yp
                    && !xp
                        .into_iter()
                        .chain(yp)
                        .flat_map(|m| m.keys())
                        .all(|id| may(id))
                    || xo != yo && !xo.into_iter().chain(yo).flatten().all(|id| may(id))
                    || x != y
                        && !x
                            .into_iter()
                            .chain(y)
                            .flat_map(|s| s.iter())
                            .all(|id| may(id))
                    || xs != ys
                        && !xs
                            .into_iter()
                            .chain(ys)
                            .flat_map(|s| s.iter())
                            .all(|(id, shield)| {
                                may(id) && shield.restore.as_ref().is_none_or(|r| may(r))
                            })
                {
                    return Err("group cue recipe outside your scope".into());
                }
            }
        }
        for id in a
            .presets
            .keys()
            .chain(b.presets.keys())
            .collect::<BTreeSet<_>>()
        {
            let (x, y) = (a.presets.get(id), b.presets.get(id));
            if x != y
                && !x
                    .into_iter()
                    .chain(y)
                    .flat_map(|rules| rules.keys())
                    .all(|id| may(id))
            {
                return Err("group preset recipe outside your scope".into());
            }
        }
        Ok(())
    }

    /// The part of [`Editor::check_limits`] about presets.
    fn check_presets(&self, bound: &Bound, old: &Show, new: &Show) -> Result<(), String> {
        let mut ids = old.presets.ids();
        ids.extend(new.presets.ids());
        let mut changed = false;
        for id in &ids {
            let (was, is) = (old.presets.get(id), new.presets.get(id));
            let shared = (old.preset_shared.get(id), new.preset_shared.get(id));
            let kind = (old.preset_types.get(id), new.preset_types.get(id));
            if was == is && shared.0 == shared.1 && kind.0 == kind.1 {
                continue;
            }
            changed = true;
            let number = was
                .or(is)
                .map_or_else(|| "?".into(), |p| p.about.exact().to_string());
            let refused = || format!("preset {number}");
            let whole = |show: &Show| {
                let preset = show.presets.get(id);
                preset.is_none_or(|p| bound.all_of_preset(&p.holds, show.preset_shared.get(id)))
            };
            let about = was.zip(is).is_some_and(|(a, b)| a.about != b.about);
            // Another kind or shared value gives values to other units. One
            // that comes or goes must hold only what is theirs.
            let both = was.is_some() && is.is_some();
            let wider = both && (kind.0 != kind.1 || shared.0 != shared.1);
            if wider && bound.units.is_some()
                || (about || wider || !both) && !(whole(old) && whole(new))
            {
                return Err(refused());
            }
            let empty = Preset::new();
            let was = was.map_or(&empty, |p| &p.holds);
            let is = is.map_or(&empty, |p| &p.holds);
            for attribute in was.keys().chain(is.keys()) {
                let mut units: BTreeSet<&String> = self.units.values().collect();
                for preset in [was, is] {
                    if let Some(Level::Each(each)) = preset.get(attribute) {
                        units.extend(each.keys());
                    }
                }
                for unit in units {
                    let level = |p: &Preset| p.get(attribute).and_then(|l| l.get(unit));
                    if level(was) != level(is) && !bound.allows(&(unit.clone(), attribute.clone()))
                    {
                        return Err(refused());
                    }
                }
            }
        }
        // Effects take levels from presets, also for other units.
        let kinds = &self.kinds;
        if changed && !old.effects.is_empty() && expand(old, kinds) != expand(new, kinds) {
            return Err("the effects that use this preset".into());
        }
        Ok(())
    }

    pub fn place(&self) -> Place {
        Place {
            selection: self.selection.clone(),
            reference: self.reference.clone(),
            before: self.before.clone(),
            walk: self.walk.clone(),
            list: self.state.list,
            applied: self.applied.clone(),
        }
    }

    /// The programmer that is the user's with this name. One that the person at
    /// the computer made is never theirs, whatever its name. With `make`, one
    /// is made if they have none, and else that is 0.
    pub fn hand_of(&mut self, user: &str, preferred: u64, make: bool) -> Result<u64, String> {
        let (number, made) = self.state.hand_of(user, preferred, make)?;
        if made {
            self.revision += 1;
        }
        Ok(number)
    }

    /// `programmer give PROGRAMMER USER`, with the words after give, and the
    /// names of the users there are. One undo step.
    pub fn give_hand(&mut self, words: &[&str], users: &[String]) -> Result<String, String> {
        if words.len() < 2 {
            return Err(actions::wrong_use("programmer"));
        }
        // To a user on the network, the name of their own programmer means that.
        let own = self.desk_hand.map(|_| self.state.hand);
        let (from, user) = giving(&self.state.hands, own, words, users)?;
        self.edit(|s, _, _| s.give_hand(from, &user))
    }

    /// The limit that `items` says, for the user with this name, and what to
    /// tell about it. The show stays as it is.
    pub(crate) fn limit(
        &self,
        user: &str,
        part: Part,
        items: &str,
    ) -> Result<(Limit, String), String> {
        let (limit, called) = match part {
            Part::Attributes => {
                let families = limit_families(items)?;
                let called = families.as_ref().map(|f| f.join(", "));
                (Limit::Attributes(families), called)
            }
            Part::Units => {
                let groups = self.state.show.groups.iter();
                let all: Vec<Limited<String>> = groups
                    .map(|(id, o)| Limited {
                        id: id.clone(),
                        number: o.about.number,
                        name: Some(o.about.name.clone()),
                        called: format!("group {} {}", o.about.number, o.about.name),
                    })
                    .collect();
                let (ids, called) = held("group", &all, items)?;
                (Limit::Units(ids), called)
            }
            Part::Lists => {
                let (ids, called) = held("list", &self.limited_lists(), items)?;
                (Limit::Lists(ids), called)
            }
        };
        let what = part.word();
        let said = match called {
            Some(called) => format!("{user} is limited to {what}: {called}"),
            None => format!("{user} has no limit on {what}"),
        };
        Ok((limit, said))
    }

    /// What the groups and lists are called.
    pub(crate) fn limit_names(&self) -> Names {
        let groups = self.state.show.groups.iter();
        let group = |(id, o): (&String, &objects::Object<_>)| {
            let called = format!("group {} {}", o.about.number, o.about.name);
            (id.clone(), called)
        };
        let lists = self.limited_lists().into_iter();
        Names {
            groups: groups.map(group).collect(),
            lists: lists.map(|l| (l.id, l.called)).collect(),
        }
    }

    fn limited_lists(&self) -> Vec<Limited<u64>> {
        let lists = self.state.show.ordered().into_iter();
        lists
            .map(|(id, list)| Limited {
                id: *id,
                number: list.number,
                name: list.name.clone(),
                called: call_list(list),
            })
            .collect()
    }

    /// A user on the network works from now on, in the programmer `hand`, see
    /// [`Editor::hand_of`], with what they had in `seat`.
    pub fn enter(&mut self, hand: u64, mut seat: Seat) -> Away {
        let owner = users::programmer_name(&self.made.who);
        seat.places.retain(|number, _| {
            self.state
                .hands
                .0
                .get(number)
                .and_then(|h| h.user.as_deref())
                .is_some_and(|user| users::same_name(user, &owner))
        });
        if hand != seat.hand {
            if let Some(place) = seat.places.remove(&hand) {
                seat.place = Some(place);
            }
        }
        self.desk_contexts = self.places.clone();
        self.desk_contexts.insert(self.state.hand, self.place());
        let away = Away {
            places: std::mem::replace(&mut self.places, seat.places),
            place: self.place(),
            recording: std::mem::replace(&mut self.recording, seat.recording),
        };
        self.desk_hand = Some(self.state.hand);
        self.state.hand = hand;
        let place = seat.place.unwrap_or_else(|| self.nowhere());
        self.set_place(place);
        away
    }

    /// Back to the person at the computer. Returns what the user keeps.
    pub fn leave(&mut self, away: Away) -> Seat {
        let seat = Seat {
            hand: self.state.hand,
            places: std::mem::replace(&mut self.places, away.places),
            place: Some(self.place()),
            recording: std::mem::replace(&mut self.recording, away.recording),
        };
        if let Some(hand) = self.desk_hand.take() {
            self.state.desk_in(hand);
        }
        self.set_place(away.place);
        self.desk_contexts.clear();
        seat
    }

    /// The same list with nothing selected.
    pub fn nowhere(&self) -> Place {
        Place {
            selection: Vec::new(),
            reference: None,
            before: None,
            walk: None,
            list: self.state.list,
            applied: None,
        }
    }

    /// Go there, as far as it still exists.
    pub fn set_place(&mut self, place: Place) {
        self.selection = place.selection;
        self.before = place.before;
        self.walk = place.walk;
        self.reference = place
            .reference
            .filter(|id| self.state.show.groups.get(id).is_some());
        if let Some(group) = self
            .reference
            .as_ref()
            .and_then(|id| self.state.show.groups.get(id))
        {
            self.selection.clone_from(&group.holds);
        }
        self.applied = place.applied;
        let kinds = &self.kinds;
        self.selection.retain(|id| kinds.target(id).is_some());
        if self.state.show.lists.contains_key(&place.list) {
            self.state.list = place.list;
        }
    }

    /// Remember editing context, never mix priority. New programmers inherit the
    /// selection and list as a starting point, but not a reference or gel operation.
    fn move_hand_place(&mut self, old: u64, mut place: Place) {
        if old != self.state.hand {
            if self.state.hands.0.contains_key(&old) {
                self.places.insert(old, place.clone());
            }
            place.reference = None;
            place.applied = None;
            let next = self.places.remove(&self.state.hand).unwrap_or(place);
            self.set_place(next);
        }
        let owner = self
            .desk_hand
            .map(|_| users::programmer_name(&self.made.who));
        self.places.retain(|number, _| {
            self.state
                .hands
                .0
                .get(number)
                .is_some_and(|h| match (&h.user, &owner) {
                    (Some(a), Some(b)) => users::same_name(a, b),
                    (None, None) => true,
                    _ => false,
                })
        });
    }

    pub fn made(&self) -> &Made {
        &self.made
    }

    pub fn set_made(&mut self, made: Made) {
        self.made = made;
    }

    pub fn gesture(&self) -> Option<u64> {
        self.gesture
    }

    /// Keep a command that was done just now, if a macro is recorded. `before`
    /// is the revision before it.
    pub fn record(&mut self, line: &str, before: u64) {
        if self.in_calendar {
            return;
        }
        let Some(recording) = &mut self.recording else {
            return;
        };
        let words: Vec<&str> = line.split_whitespace().collect();
        let line = match &words[..] {
            ["undo"] | ["undo", "all"] => {
                return self.moved.iter().for_each(|&n| recording.undone(n))
            }
            ["redo"] => return self.moved.iter().for_each(|&n| recording.redone(n)),
            [] => "g".to_string(),
            words => words.join(" "),
        };
        if !actions::is_step_beside(&line, &self.state.taken) {
            return;
        }
        let kept = self.state.keep_ids(&line);
        let kept = kept.unwrap_or_else(|_| vec![Piece::Text(line.clone())]);
        let sets = self
            .types
            .values()
            .any(|p| rig::reaches(p, words.first().unwrap_or(&"")));
        let step = (self.revision != before).then_some(self.steps);
        recording.put(&line, kept, sets, self.gesture, step);
    }

    /// What was recorded until now, or nothing if no macro is.
    pub fn recorded(&self) -> Option<Vec<Line>> {
        self.recording.as_ref().map(Recording::lines)
    }

    /// The id, the name and the steps of a macro, if all of them can be done.
    pub fn steps_of(&self, which: &str) -> Result<(String, String, Vec<Line>), String> {
        let macros = &self.state.show.macros;
        let id = macros.find(which)?;
        let found = macros.get(&id).ok_or("the macro is gone")?;
        let name = format!("macro {} {}", found.about.number, found.about.name);
        for (i, line) in found.holds.iter().enumerate() {
            let command = self.state.command_of(line);
            command.map_err(|e| format!("step {} of {name}: {e}. Nothing was done", i + 1))?;
        }
        Ok((id, name, found.holds.clone()))
    }

    /// The keys: name, the command now or nothing if what it is for is gone,
    /// what that does, and the things in it.
    pub fn keys(&self) -> Vec<(&String, Option<String>, String, &Line)> {
        let keys = self.state.show.keys.0.iter();
        keys.map(|(key, line)| {
            let (command, does) = self.does(line);
            (key, command, does, line)
        })
        .collect()
    }

    /// What can be brought back, newest first: a number and what it is.
    pub fn deleted(&self) -> Vec<(u64, String)> {
        self.state.thrown()
    }

    pub fn show(&self) -> &Show {
        &self.state.show
    }

    /// See [`Show::set_effect`]. One undo step. Refused if, with the values of
    /// its presets, it or another effect would no longer be played.
    pub fn set_effect(&mut self, text: &str, effect: &serde_json::Value) -> Result<String, String> {
        let kinds = Kinds::new(self.patch(), &self.types);
        let mut id = String::new();
        self.edit(|s, _, _| {
            id = s.save_effect(text, effect, &kinds)?;
            Ok(String::new())
        })?;
        Ok(id)
    }

    /// The effects as the engine plays them, with the values of presets in place,
    /// and the ids of those that there is no room for.
    pub(crate) fn library(&self) -> (library::Library, Vec<String>) {
        expand(&self.state.show, &self.kinds)
    }

    /// Another number means that something may have changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// See [`upgrade_recipe_cache`].
    pub(crate) fn upgrade(&self, show: &mut Show) -> Result<(), String> {
        let patch = show.patch.as_ref().unwrap_or(&self.rig).clone();
        upgrade_recipe_cache(show, &patch, &self.types)
    }

    pub(crate) fn check_recovery(&self, show: &Show) -> Result<(), String> {
        check_show(show, show.patch.as_ref().unwrap_or(&self.rig), &self.types)
    }

    /// Take another version of the show, as one undo step.
    pub fn replace(&mut self, show: Show) {
        self.recording = None;
        // It is nobody's change, and ids can mean other things in it.
        self.locks.held.clear();
        // It can be a place in the history. Then Undo goes on from there.
        let history = History::from_parts(&self.older, &self.newer);
        let known = self.undo.is_empty() && self.redo.is_empty();
        let place = known.then(|| history.around(&history::print_of(&show)));
        if let Some((older, newer)) = place.flatten() {
            (self.older, self.newer) = (older, newer);
            let tempo = self.state.show.tempo;
            let mut show = Show { tempo, ..show };
            show.keep_speed_tempos(&self.state.show);
            show.keep_engine_numbers(&self.state.show);
            self.state.show = show;
            self.revision += 1;
            self.patched();
            return;
        }
        self.set_what("changes that were not saved");
        let _ = self.edit(|s, _, _| {
            let mut show = show;
            show.keep_speed_tempos(&s.show);
            show.keep_engine_numbers(&s.show);
            s.show = show;
            if !s.show.lists.contains_key(&s.list) {
                s.list = MAIN;
            }
            Ok(String::new())
        });
        self.locks.held.clear();
    }

    /// The cues of the list that is worked with.
    pub fn cues(&self) -> &CueList {
        &self.state.show.lists[&self.state.list].cues
    }

    pub fn list(&self) -> u64 {
        self.state.list
    }

    /// The list with this number, or without one the list that is worked with.
    pub fn list_of(&self, word: &str) -> Result<u64, String> {
        match word {
            "" => Ok(self.state.list),
            word => self.state.find_list(word),
        }
    }

    /// Unit numbers and ids.
    pub fn units(&self) -> &BTreeMap<u64, String> {
        &self.units
    }

    /// Selected ids of units and cells, in the order they were selected.
    pub fn selection(&self) -> &[String] {
        &self.selection
    }

    /// Names that can be set.
    pub fn attributes(&self) -> &[String] {
        &self.attributes
    }

    /// Edits from now on belong to this movement, or are steps of their own.
    pub fn set_gesture(&mut self, gesture: Option<u64>) {
        self.gesture = gesture;
    }

    /// What is set and not cleared in the programmer that is worked in.
    pub fn programmer(&self) -> impl ExactSizeIterator<Item = (&Key, u16)> {
        self.state.own().iter().map(|(k, e)| (k, e.value))
    }

    /// What the programmer that is worked in says.
    pub fn own(&self, unit: &str, attribute: &str) -> Option<u16> {
        let key = (unit.to_string(), attribute.to_string());
        self.state.own().get(&key).map(|e| e.value)
    }

    /// The number of the programmer that is worked in.
    pub fn hand(&self) -> u64 {
        self.state.hand
    }

    pub(crate) fn desk_programmer(&self) -> u64 {
        self.desk_hand.unwrap_or(self.state.hand)
    }

    pub fn hands(&self) -> &Hands {
        &self.state.hands
    }

    /// As they are saved: without empty ones, and in an order that still holds
    /// when none is worked in.
    pub fn hands_to_keep(&self) -> Hands {
        let mut hands = self.state.hands.clone();
        hands.0.retain(|_, h| h.matters());
        hands
    }

    /// What all programmers that are on set over the cues.
    pub fn over_cues(&self) -> BTreeMap<Key, u16> {
        self.mixed()
            .into_iter()
            .map(|(key, (value, _))| (key, value))
            .collect()
    }

    /// Actual programmer mix, independent of the editing position. The preview
    /// uses the source's exact priority, so committing it cannot change the mix.
    pub(crate) fn mixed(&self) -> BTreeMap<Key, (u16, u64)> {
        let mut result = BTreeMap::new();
        for (number, hand) in self.state.hands.active() {
            result.extend(
                hand.values
                    .iter()
                    .map(|(key, entry)| (key.clone(), (entry.value, number))),
            );
            for request in self
                .delegations
                .active
                .values()
                .filter(|r| r.hand == number)
            {
                result.extend(
                    request
                        .draft
                        .iter()
                        .map(|(key, entry)| (key.clone(), (entry.value, number))),
                );
            }
        }
        result
    }

    pub(crate) fn contexts(&self) -> BTreeMap<u64, Place> {
        let mut all = self.desk_contexts.clone();
        all.extend(self.places.clone());
        if self.hand() != 0 {
            all.insert(self.hand(), self.place());
        }
        all
    }

    pub(crate) fn delegations(&self) -> &crate::delegation::Delegations {
        &self.delegations
    }

    fn check_delegations(&self, before: &State, after: &State) -> Result<(), String> {
        if self.delegations.active.is_empty() {
            return Ok(());
        }
        let fixed = || {
            Err("finish or cancel designer assignments before changing the patch or groups".into())
        };
        if before.show.patch != after.show.patch {
            return fixed();
        }
        // A group that an assignment has references to may be changed. Done
        // then refuses it.
        if before.show.groups != after.show.groups {
            let (a, b) = (&before.show.groups, &after.show.groups);
            let mut all = a.iter().chain(b.iter()).map(|(id, _)| id);
            let used = |id: &String| {
                let mut active = self.delegations.active.values();
                active.any(|r| r.groups.contains_key(id))
            };
            if all.any(|id| a.get(id) != b.get(id) && !used(id)) {
                return fixed();
            }
        }
        for r in self.delegations.active.values() {
            let blocked = || {
                format!(
                    "designer assignment {} owns this scope; finish or cancel it first",
                    r.id
                )
            };
            let old = before.hands.0.get(&r.hand).ok_or_else(blocked)?;
            let new = after.hands.0.get(&r.hand).ok_or_else(blocked)?;
            if (old.on, old.priority, old.since, &old.user)
                != (new.on, new.priority, new.since, &new.user)
            {
                return Err(blocked());
            }
            // A reference elsewhere in the programmer is not this one's.
            for id in old.recipes.symmetric_difference(&new.recipes) {
                let rule = after.show.group_recipes.rules.get(id);
                let rule = rule.or_else(|| before.show.group_recipes.rules.get(id));
                let keys = State::recipe_keys(&after.show, &self.kinds, rule.ok_or_else(blocked)?)?;
                if keys.iter().any(|k| r.covers(k)) {
                    return Err(blocked());
                }
            }
            let moved = r.groups.keys().any(|id| {
                let holds = |s: &State| s.show.groups.get(id).map(|g| g.holds.clone());
                holds(before) != holds(after)
            });
            // What a changed group does to the cache of its references.
            let cache = |e: Option<&Entry>, s: &State| {
                e.is_none_or(|e| {
                    let source = e.preset.as_ref();
                    source.is_some_and(|id| s.show.group_recipes.rules.contains_key(id))
                })
            };
            if after.touched.iter().any(|key| r.covers(key)) {
                return Err(blocked());
            }
            for n in before
                .hands
                .0
                .keys()
                .chain(after.hands.0.keys())
                .collect::<BTreeSet<_>>()
            {
                let was = before.hands.0.get(n);
                let is = after.hands.0.get(n);
                if was == is {
                    continue;
                }
                // A competing source already holding any leased key cannot be
                // promoted/paused mid-assignment. Unrelated programmers remain free.
                let affecting =
                    |h: Option<&Hand>| h.is_some_and(|h| h.values.keys().any(|k| r.covers(k)));
                let mix = |h: Option<&Hand>| h.map(|h| (h.on, h.priority, h.since));
                if (affecting(was) || affecting(is)) && mix(was) != mix(is) {
                    return Err(blocked());
                }
                let held = was.into_iter().chain(is).flat_map(|h| h.values.keys());
                for key in held.filter(|k| r.covers(k)) {
                    let a = was.and_then(|h| h.values.get(key));
                    let b = is.and_then(|h| h.values.get(key));
                    if a != b && !(moved && cache(a, before) && cache(b, after)) {
                        return Err(blocked());
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn delegate_start(
        &mut self,
        family: crate::palettes::Family,
        designer: String,
        owner_account: Option<u64>,
        designer_account: u64,
    ) -> Result<String, String> {
        if self.delegations.active.len() >= 32 {
            return Err("too many pending assignments".into());
        }
        let number = self.hand();
        let hand = self
            .state
            .hands
            .0
            .get(&number)
            .ok_or("choose a programmer first")?;
        if !hand.on {
            return Err("activate the originating programmer before delegating live".into());
        }
        let owner = hand.user.clone();
        if owner
            .as_ref()
            .is_some_and(|u| users::same_name(u, &users::programmer_name(&designer)))
        {
            return Err("choose another user as designer".into());
        }
        let reference = self.reference.clone();
        let selection = match &reference {
            Some(id) => {
                let group = self.state.show.groups.get(id);
                group.ok_or("the group is gone")?.holds.clone()
            }
            None => self.selection.clone(),
        };
        let keys: BTreeSet<Key> = self
            .attributes
            .iter()
            .filter(|a| family.allows(a))
            .flat_map(|a| {
                self.kinds
                    .having(&selection, a)
                    .into_iter()
                    .map(move |t| t.key(a))
            })
            .collect();
        if keys.is_empty() {
            return Err("the selection has no attributes in this family".into());
        }
        if keys.len() > 4096 {
            return Err("assignment exceeds 4096 attributes; split the selection".into());
        }
        if self
            .delegations
            .active
            .values()
            .any(|r| !r.keys.is_disjoint(&keys))
        {
            return Err("this overlaps an existing designer assignment".into());
        }
        if self
            .bound(&self.state.show)
            .is_some_and(|b| keys.iter().any(|k| !b.allows(k)))
        {
            return Err(self.deny("the assigned scope"));
        }
        let mut used: BTreeSet<&String> = reference.iter().collect();
        for id in &hand.recipes {
            let rule = self.state.show.group_recipes.rules.get(id);
            let rule = rule.ok_or("recipe is gone")?;
            let held = State::recipe_keys(&self.state.show, &self.kinds, rule)?;
            if held.iter().any(|k| keys.contains(k)) {
                used.insert(&rule.group);
            }
        }
        let groups = used
            .into_iter()
            .map(|id| {
                let group = self.state.show.groups.get(id);
                let holds = group.ok_or("the group is gone")?.holds.clone();
                Ok((id.clone(), holds))
            })
            .collect::<Result<_, String>>()?;
        // Keep an otherwise empty local programmer alive while another one is edited.
        if !hand.matters() {
            self.edit(|s, _, _| {
                s.hands
                    .0
                    .get_mut(&number)
                    .ok_or("programmer disappeared")?
                    .name = Some(format!("Programmer {number}"));
                Ok(String::new())
            })?;
        }
        let id = crate::apps::new_key()?[..16].to_string();
        let request = crate::delegation::Request {
            id: id.clone(),
            hand: number,
            owner,
            designer,
            owner_account,
            designer_account,
            family,
            selection,
            reference,
            groups,
            effects: Vec::new(),
            report: String::new(),
            keys,
            draft: Values::new(),
            edited: 0,
            taken: BTreeSet::new(),
            removed: BTreeSet::new(),
            list: self.state.list,
            time: None,
            asked: self.made.clone(),
        };
        self.delegations.active.insert(id.clone(), request);
        self.revision += 1;
        Ok(id)
    }

    pub(crate) fn delegate_scope_allowed(&self, id: &str, limits: Option<Limits>) -> bool {
        let Some(r) = self.delegations.active.get(id) else {
            return false;
        };
        let Some(limits) = limits else {
            return true;
        };
        let show = &self.state.show;
        let bound = Bound {
            units: limits.units.as_ref().map(|groups| {
                groups
                    .iter()
                    .filter_map(|id| show.groups.get(id))
                    .flat_map(|g| g.holds.iter().cloned())
                    .collect()
            }),
            families: limits.attributes,
            lists: limits.lists,
        };
        let listed = bound.lists.as_ref();
        r.keys.iter().all(|k| bound.allows(k))
            && (r.time.is_none() || listed.is_none_or(|all| all.contains(&r.list)))
    }

    fn delegate_recipient(&self, r: &crate::delegation::Request) -> bool {
        self.made.user && users::same_name(&self.made.who, &r.designer)
    }

    fn delegate_owner(&self, r: &crate::delegation::Request) -> bool {
        !self.made.user
            || r.owner
                .as_ref()
                .is_some_and(|u| users::same_name(u, &users::programmer_name(&self.made.who)))
    }

    pub(crate) fn delegate_set(
        &mut self,
        id: &str,
        attribute: &str,
        value: &str,
    ) -> Result<String, String> {
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        if !self.delegate_recipient(r) {
            return Err("only the assigned designer may edit".into());
        }
        let keys: Vec<Key> = r
            .keys
            .iter()
            .filter(|(_, name)| cells::plain(name).0 == attribute)
            .cloned()
            .collect();
        if keys.is_empty() {
            return Err("attribute is outside the assigned scope".into());
        }
        let physical: Vec<_> = keys
            .iter()
            .map(|(unit, name)| self.profile(unit).and_then(|p| p.physical(name)))
            .collect();
        let levels = levels(attribute, &[value], &physical)?;
        let changes = keys
            .into_iter()
            .zip(levels)
            .map(|(key, value)| {
                (
                    key,
                    Entry {
                        value,
                        preset: None,
                    },
                )
            })
            .collect();
        self.delegate_values(id, changes)
    }

    /// `blend` is where the fader is, or none, as for `gel`.
    pub(crate) fn delegate_gel(
        &mut self,
        id: &str,
        text: &str,
        blend: Option<f64>,
    ) -> Result<String, String> {
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        if !self.delegate_recipient(r) || r.family != crate::palettes::Family::Color {
            return Err("only the assigned color designer may use filters".into());
        }
        let (book, number) = text
            .rsplit_once(char::is_whitespace)
            .ok_or("give a gel book and filter number")?;
        let filter = self
            .colours
            .book(book)
            .and_then(|b| {
                b.filters()
                    .iter()
                    .find(|f| f.number().eq_ignore_ascii_case(number))
            })
            .ok_or("no such gel filter")?
            .clone();
        let selection = std::mem::replace(&mut self.selection, r.selection.clone());
        let matched = self.outlook(&filter, blend);
        self.selection = selection;
        let changes = matched?
            .found
            .values
            .into_iter()
            .map(|(key, value)| {
                (
                    key,
                    Entry {
                        value,
                        preset: None,
                    },
                )
            })
            .collect();
        self.delegate_values(id, changes)
    }

    fn delegate_values(&mut self, id: &str, changes: Values) -> Result<String, String> {
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        if changes.is_empty() || changes.keys().any(|key| !r.keys.contains(key)) {
            return Err("no matching values, or a value lies outside the assigned scope".into());
        }
        if self
            .bound(&self.state.show)
            .is_some_and(|b| changes.keys().any(|key| !b.allows(key)))
        {
            return Err(self.deny("the delegated values"));
        }
        let request = self
            .delegations
            .active
            .get_mut(id)
            .ok_or("assignment gone")?;
        request.draft.extend(changes);
        request.edited = edited(&request.draft);
        self.revision += 1;
        Ok(format!("designer assignment {id} preview"))
    }

    /// `delegate time ID CUE UP [DOWN [DELAY]]`. It is kept with the
    /// assignment, and no cue changes until the owner gives `delegate done`.
    pub(crate) fn delegate_time(&mut self, id: &str, words: &[&str]) -> Result<String, String> {
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        if !self.delegate_recipient(r) {
            return Err("only the assigned designer may edit".into());
        }
        let (number, times) = match words {
            [number, times @ ..] if (1..=3).contains(&times.len()) => (*number, times),
            _ => return Err("use Delegate Time ID CUE UP DOWN DELAY".into()),
        };
        let new = timing(times, None)?;
        let list = self.state.show.lists.get(&r.list);
        let list = list.ok_or("the cue list of the assignment is gone")?;
        let cue = list.cues.find_number(number).map_err(text)?;
        let cue = cue.ok_or_else(|| format!("no cue {number}"))?;
        let changes = list.cues.changes(&cue).map_err(text)?;
        if !changes.keys().any(|k| r.covers(k)) {
            return Err(format!("cue {number} sets nothing of what was given"));
        }
        if let Some(bound) = self.bound(&self.state.show) {
            if bound.lists.is_some_and(|all| !all.contains(&r.list)) {
                return Err(self.deny("the cue list of the assignment"));
            }
        }
        // A lock of the owner is no hindrance, as they are the one to take it.
        let owner = r.owner.clone();
        let theirs = |by: &Person| match (by, &owner) {
            (Person::User(name), Some(owner)) => {
                users::same_name(owner, &users::programmer_name(name))
            }
            (Person::Desk, None) => true,
            _ => false,
        };
        let thing = Thing::Cue(r.list, cue.clone());
        self.locks.expire();
        let blocked = self.locks.in_the_way(&Person::of(&self.made), &thing);
        if let Some((thing, by)) = blocked.filter(|(_, by)| !theirs(by)) {
            let e = has(&by, &thing.call(&[&self.state.show]));
            return Err(self.locked(e));
        }
        let proposed = crate::delegation::CueTime {
            cue,
            up_us: new.up_us,
            down_us: new.down_us,
            delay_us: times.get(2).map(|_| new.delay_us),
        };
        let r = self
            .delegations
            .active
            .get_mut(id)
            .ok_or("assignment gone")?;
        r.time = Some(proposed);
        self.revision += 1;
        Ok(format!(
            "designer assignment {id} proposes times for cue {number}"
        ))
    }

    /// The proposed times of an assignment, as the owner sees them.
    pub(crate) fn delegate_times(
        &self,
        r: &crate::delegation::Request,
    ) -> Option<serde_json::Value> {
        let time = r.time.as_ref()?;
        let list = self.state.show.lists.get(&r.list);
        let cue = list.and_then(|l| l.cues.number(&time.cue).ok());
        let seconds = |us: i64| us as f64 / 1e6;
        Some(serde_json::json!({
            "list": list.map(|l| l.number), "list_name": list.map(call_list), "cue": cue, "up": seconds(time.up_us),
            "down": seconds(time.down_us), "delay": time.delay_us.map(seconds)
        }))
    }

    /// The programmer that an assignment came from.
    pub(crate) fn delegate_origin(&self, id: &str) -> Option<u64> {
        self.delegations.active.get(id).map(|r| r.hand)
    }

    /// `delegate effect ID` and the words of an effect command. It is run on a
    /// copy of the programmer that the assignment came from, with its preview
    /// and only what is assigned, and what it changes there goes in the
    /// preview. `running` is as for that programmer.
    pub(crate) fn delegate_effect(
        &mut self,
        id: &str,
        word: &str,
        rest: &str,
        running: &Running,
    ) -> Result<String, String> {
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        if !self.delegate_recipient(r) {
            return Err("only the assigned designer may edit".into());
        }
        let mut running = running.clone();
        running.retain(|key, _| r.covers(key));
        let mut state = self.state.clone();
        state.hand = r.hand;
        state.touched.clear();
        let hand = state.hands.0.get_mut(&r.hand);
        let values = Arc::make_mut(&mut hand.ok_or("origin programmer gone")?.values);
        values.extend(r.draft.clone());
        values.retain(|k, _| r.covers(k) && !r.removed.contains(k));
        let before = values.clone();
        let hand = r.hand;

        let selection = std::mem::replace(&mut self.selection, r.selection.clone());
        let reference = self.reference.take();
        let own = std::mem::replace(&mut self.state, state);
        self.scratch = true;
        let reply = self.command(word, rest, &running);
        self.scratch = false;
        let mut after = std::mem::replace(&mut self.state, own);
        self.selection = selection;
        self.reference = reference;
        let reply = reply.ok_or("that is no effect command")??;

        if after.show != self.state.show {
            return Err("an assignment cannot change the effects of the library".into());
        }
        let values = after.hands.0.remove(&hand);
        let values = values.ok_or("origin programmer gone")?.values;
        let mut put = std::mem::take(&mut after.touched);
        let changed = values.iter().filter(|(k, e)| before.get(*k) != Some(*e));
        put.extend(changed.map(|(k, _)| k.clone()));
        put.retain(|k| values.contains_key(k));
        let gone = before.keys().filter(|k| !values.contains_key(*k));
        let gone: Vec<Key> = gone.cloned().collect();
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        let effect = |k: &&Key| r.covers(k) && effects::split(&k.1).is_some();
        if !put.iter().chain(&gone).all(|k| effect(&k)) {
            return Err("attribute is outside the assigned scope".into());
        }
        if self
            .bound(&self.state.show)
            .is_some_and(|b| put.iter().chain(&gone).any(|k| !b.allows(k)))
        {
            return Err(self.deny("the delegated values"));
        }
        let held = self.state.hands.0.get(&hand).map(|h| h.values.clone());
        let held = held.ok_or("origin programmer gone")?;
        let r = self
            .delegations
            .active
            .get_mut(id)
            .ok_or("assignment gone")?;
        for key in &put {
            r.removed.remove(key);
            r.draft.insert(key.clone(), values[key].clone());
        }
        for key in gone {
            // What only the preview had is just dropped. What the programmer
            // has is hidden until Done takes it out.
            if !held.contains_key(&key) {
                r.draft.remove(&key);
                continue;
            }
            let Some((attribute, param)) = effects::split(&key.1) else {
                continue;
            };
            let value = param.unset(attribute);
            let entry = Entry {
                value,
                preset: None,
            };
            r.draft.insert(key.clone(), entry);
            r.removed.insert(key);
        }
        r.edited = edited(&r.draft);
        r.effects.retain(|line| *line != format!("{word} {rest}"));
        r.effects.push(format!("{word} {rest}"));
        if r.effects.len() > 32 {
            r.effects.remove(0);
        }
        // What is set again goes over a cue that has taken it.
        put.retain(|k| self.holders(k).first().is_some_and(|(n, ..)| *n == hand));
        self.put.extend(put);
        self.revision += 1;
        Ok(format!("designer assignment {id} preview: {reply}"))
    }

    /// Note what cues have now of the pending assignments.
    pub(crate) fn delegate_passed(&mut self, passed: &[Key]) {
        for r in self.delegations.active.values_mut() {
            let had = passed.iter().filter(|k| r.covers(k)).cloned();
            let had: Vec<Key> = had.collect();
            r.taken.extend(had);
        }
    }

    pub(crate) fn delegate_finish(&mut self, id: &str, done: bool) -> Result<String, String> {
        let r = self
            .delegations
            .active
            .get(id)
            .ok_or("no pending assignment")?;
        if done && r.time.is_some() {
            // It changes a cue, so it is for the owner to take.
            if !self.delegate_owner(r) {
                return Err("the owner takes proposed cue times with Delegate Done".into());
            }
        } else if if done {
            !self.delegate_recipient(r)
        } else {
            !self.delegate_recipient(r) && !self.delegate_owner(r)
        } {
            return Err("not your designer assignment".into());
        }
        if done {
            for (id, holds) in &r.groups {
                let group = self.state.show.groups.get(id);
                let why = match group {
                    Some(g) if g.holds == *holds => continue,
                    Some(g) => format!("group {} has changed", g.about.exact()),
                    None => "a referenced group is gone".into(),
                };
                return Err(format!(
                    "{why} since it was given; the preview is kept: put the group back as it was, or use Delegate Cancel"
                ));
            }
        }
        // The preview is only seen where its programmer wins.
        let seen: Vec<Key> = r
            .draft
            .keys()
            .filter(|k| self.holders(k).first().is_some_and(|(n, ..)| *n == r.hand))
            .cloned()
            .collect();
        let request = self
            .delegations
            .active
            .remove(id)
            .ok_or("assignment gone")?;
        let mut timed = String::new();
        let mut report = String::new();
        if done {
            let mut draft = request.draft.clone();
            // What was taken out stays out. A stop over the effect of a cue
            // was set as a value of its own, and is not among these.
            let gone = request.removed.clone();
            draft.retain(|key, _| !gone.contains(key));
            let seen: Vec<Key> = seen.into_iter().filter(|k| !gone.contains(k)).collect();
            let hand = request.hand;
            // Do not touch the designer's current programmer, selection or cue list.
            // What is returned is the newest, also where a cue has taken the
            // preview since.
            // It is a step of the one who asked, so their Undo takes it back.
            let mut asked = request.asked.clone();
            asked.what.clone_from(&self.made.what);
            self.on_behalf = Some(asked);
            let fade = self.fade;
            let kinds = self.kinds.clone();
            let result = self.edit(|s, _, _| {
                let mut reply = String::new();
                if let Some(time) = &request.time {
                    // The list that the owner works in stays theirs.
                    let was = s.list;
                    s.list = request.list;
                    let timed = s.time_given(time, fade, |k| request.covers(k));
                    s.list = was;
                    reply = timed?;
                }
                let h = s.hands.0.get(&hand).ok_or("origin programmer gone")?;
                let dynamic = request.reference.is_some() || !h.recipes.is_empty();
                let before = dynamic.then(|| s.clone());
                let h = s.hands.0.get_mut(&hand).ok_or("origin programmer gone")?;
                let values = Arc::make_mut(&mut h.values);
                values.retain(|key, _| !gone.contains(key));
                let rules = &s.show.group_recipes.rules;
                values.extend(draft.iter().map(|(key, entry)| {
                    let mut entry = entry.clone();
                    // What the designer set is fixed until a reference is made.
                    if entry.preset.as_ref().is_some_and(|p| rules.contains_key(p)) {
                        entry.preset = None;
                    }
                    (key.clone(), entry)
                }));
                if let Some(before) = before {
                    s.forget_removed_recipes(&before, &kinds, false)?;
                    report = s.return_references(&request, &draft, &kinds)?;
                    s.rebuild_recipes(&kinds)?;
                }
                Ok(reply)
            });
            self.on_behalf = None;
            match result {
                Ok(reply) => timed = reply,
                Err(e) => {
                    self.delegations.active.insert(id.to_string(), request);
                    return Err(e);
                }
            }
            self.put.extend(seen);
        } else {
            let taken = seen.into_iter().filter(|k| request.taken.contains(k));
            self.kept.extend(taken);
        }
        let status = if done { "returned" } else { "cancelled" };
        let mut request = request;
        request.report.clone_from(&report);
        self.delegations.close(request, status);
        self.revision += 1;
        let timed = match timed.is_empty() {
            true => timed,
            false => format!(": {timed}"),
        };
        if !report.is_empty() {
            report.insert_str(0, ". ");
        }
        Ok(format!("designer assignment {id} {status}{timed}{report}"))
    }

    /// How long the change of programmers since the last time takes.
    pub fn take_hands_us(&mut self) -> Option<i64> {
        self.hands_us.take()
    }

    /// What the programmer that is worked in was given since the last time, if it
    /// is the one that wins there.
    pub fn take_touched(&mut self) -> BTreeSet<Key> {
        let mut all = std::mem::take(&mut self.touched);
        let hand = self.state.hand;
        all.retain(|k| self.holders(k).first().is_some_and(|(n, ..)| *n == hand));
        all
    }

    /// What was returned since the last time, and what a cue keeps.
    pub(crate) fn take_returned(&mut self) -> (BTreeSet<Key>, BTreeSet<Key>) {
        (
            std::mem::take(&mut self.put),
            std::mem::take(&mut self.kept),
        )
    }

    /// The programmers that are on and set this, the one that wins first.
    pub fn holders(&self, key: &Key) -> Vec<(u64, &Hand, &Entry)> {
        let active = self.state.hands.active().into_iter();
        let holds = active.filter_map(|(n, h)| {
            let entry = self
                .delegations
                .active
                .values()
                .find(|r| r.hand == n && r.draft.contains_key(key))
                .and_then(|r| r.draft.get(key))
                .or_else(|| h.values.get(key))?;
            Some((n, h, entry))
        });
        holds.rev().collect()
    }

    /// See [`crate::words::Taken`].
    pub(crate) fn taken_names(&self) -> Taken {
        self.state.taken.clone()
    }

    /// Whether this is something that a unit can do, so that it can be set.
    pub fn sets(&self, word: &str) -> bool {
        self.types.values().any(|p| rig::reaches(p, word))
    }

    /// The current cue of the chosen list, for `update`.
    pub fn set_current(&mut self, cue: Option<String>) {
        self.current = cue;
    }

    /// `update`, or `update preset`.
    fn update(&mut self, preset: bool) -> Result<String, String> {
        let current = self.current.clone();
        let kinds = self.kinds.clone();
        let mut written = BTreeSet::new();
        let reply = self.edit(|s, _, units| {
            let current = current.as_deref();
            let (reply, keys) = match preset {
                true => s.update_presets(current, &kinds, units)?,
                false => s.update(current)?,
            };
            written = keys;
            Ok(reply)
        });
        if reply.is_ok() {
            // As after `store`, so that the light stays at `clear`.
            let stored = current.map(|cue| (self.state.list, cue, written));
            self.stored = self.within(stored);
        }
        reply
    }

    /// Run a command, or return `None` if it is not an editing command. A
    /// failed command changes nothing.
    pub fn command(
        &mut self,
        word: &str,
        rest: &str,
        running: &Running,
    ) -> Option<Result<String, String>> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let result = match (word, args.as_slice()) {
            ("f", _) => self.select(rest).inspect(|_| self.applied = None),
            ("gel", [_, _, ..]) => self.gel(rest),
            ("gel", _) => Err(actions::wrong_use(word)),
            ("lock", words) => self.lock(words, true),
            ("unlock", words) => self.lock(words, false),
            ("attributes", []) => Ok(self.attributes.join(" ")),
            ("wave" | "ramp" | "step" | "chase", [attribute, to]) => {
                self.effect(running, word, &[attribute], to)
            }
            ("circle", [size]) => self.effect(running, word, &["pan", "tilt"], size),
            ("effect", ["off"]) => {
                let units = self.selected();
                self.edit(|s, _, _| s.effect_off(running, &units))
            }
            ("effect", [what @ ("size" | "rate"), number]) => {
                let units = self.selected();
                let library = self.library().0;
                self.edit(|s, _, _| s.set_library(running, &units, what, number, &library))
            }
            ("effect", ["size" | "rate"]) => Err(actions::wrong_use(word)),
            // A number, as a name can have these words in it.
            ("effect", [which, "new", kind, attributes @ ..]) if is_number(which) => {
                self.new_effect(which, kind, attributes)
            }
            ("effect", [which, "set", words @ ..]) if is_number(which) && words.len() > 1 => {
                let kinds = self.kinds.clone();
                self.edit(|s, _, _| s.change_effect(which, words, &kinds))
            }
            ("effect", [which, "shape", points @ ..]) if is_number(which) && !points.is_empty() => {
                let kinds = self.kinds.clone();
                self.edit(|s, _, _| s.shape_effect(which, points, &kinds))
            }
            ("effect", [which, what @ ("add" | "remove"), attribute]) if is_number(which) => {
                self.change_channels(which, what, attribute)
            }
            ("effect", [which, "new" | "set" | "shape" | "add" | "remove", ..])
                if is_number(which) =>
            {
                Err(actions::wrong_use(word))
            }
            // Numbers around the word, as a name can have it in it.
            ("effect", [which, part @ ("action" | "step"), words @ ..])
                if is_number(which) && words.len() > 1 && is_number(words[0]) =>
            {
                self.change_parts(which, part, words)
            }
            ("copy", ["cue", words @ ..]) if !words.is_empty() => {
                let kinds = self.kinds.clone();
                self.edit(|s, _, units| s.copy_cues(words, units, &kinds))
            }
            ("copy", ["effect", words @ ..]) if !words.is_empty() => {
                let kinds = self.kinds.clone();
                self.edit(|s, _, _| s.copy_effect(words, &kinds))
            }
            ("random", [attribute, low, high]) => self.random_effect(running, attribute, low, high),
            ("effect", [_, ..]) => self.apply_effect(running, &args.join(" ")),
            ("steps", [attribute, values @ ..]) => self.steps(running, attribute, values),
            ("smooth", [attribute @ .., n]) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                let units = self.selected();
                let kinds = self.kinds.clone();
                self.edit(|s, _, _| s.smooth(running, &units, only, n, &kinds))
            }
            ("spread", [attribute @ .., n, "along", axis @ ("x" | "y" | "z")])
                if attribute.len() <= 1 =>
            {
                self.spread_by(running, attribute.first().copied(), n, By::Along(axis))
            }
            ("spread", [attribute @ .., n, "from", x, y, z]) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                point([x, y, z]).and_then(|at| self.spread_by(running, only, n, By::From(at)))
            }
            ("size" | "speed", ["by", name @ ..]) if !name.is_empty() => {
                self.by_variable(running, word, None, &name.join(" "))
            }
            ("size" | "speed", [attribute, "by", name @ ..]) if !name.is_empty() => {
                self.by_variable(running, word, Some(attribute), &name.join(" "))
            }
            ("follow", ["by", name @ ..]) if !name.is_empty() => {
                self.by_variable(running, word, None, &name.join(" "))
            }
            ("follow", [attribute, "by", name @ ..]) if !name.is_empty() => {
                self.by_variable(running, word, Some(attribute), &name.join(" "))
            }
            // A number first is a cue, see below.
            ("follow", [attribute, rest @ ..])
                if rest.len() >= 2 && attribute.parse::<f64>().is_err() =>
            {
                self.follow_variable(running, attribute, rest)
            }
            ("beats", [attribute @ .., n, "on", master]) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                let units = self.selected();
                let library = self.library().0;
                speed_number(master).and_then(|master| {
                    self.edit(|s, _, _| {
                        if *n == "keep" {
                            return s.move_paced(running, &units, only, master, &library);
                        }
                        let reply = s.adjust(running, &units, word, only, n, None)?;
                        s.on_master(running, &units, only, master)?;
                        Ok(format!("{reply}, following speed master {master}"))
                    })
                })
            }
            ("speed" | "beats" | "spread", [attribute @ .., n]) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                let units = self.selected();
                self.edit(|s, _, _| s.adjust(running, &units, word, only, n, None))
            }
            ("stop", attribute) if attribute.len() <= 1 => {
                let only = attribute.first().copied();
                let units = self.selected();
                self.edit(|s, _, _| s.stop(running, &units, only))
            }
            ("offset", ["off"]) => {
                let units = self.selected();
                self.edit(|s, _, _| s.no_offset(running, &units, None))
            }
            ("offset", [attribute, "off"]) => {
                let units = self.selected();
                self.edit(|s, _, _| s.no_offset(running, &units, Some(attribute)))
            }
            ("offset", [attribute, amount @ ..]) if !amount.is_empty() => {
                self.offset(attribute, amount)
            }
            ("list", []) => Ok(self.cue_lines()),
            ("lists", []) => Ok(self.list_lines()),
            ("list", [number]) => self.state.find_list(number).map(|n| {
                self.state.list = n;
                self.list_name()
            }),
            ("list", [first, ..]) if first.parse::<u64>().is_err() => {
                self.state.find_list(&args.join(" ")).map(|n| {
                    self.state.list = n;
                    self.list_name()
                })
            }
            ("list", [number, ..]) => {
                let name = rest.trim_start().strip_prefix(number).unwrap_or("").trim();
                self.edit(|s, _, _| s.name_list(number, name))
            }
            ("groups", []) => Ok(self.groups()),
            ("presets", []) => Ok(self.presets()),
            ("effects", []) => Ok(self.effects()),
            ("group" | "group-save", [_, ..]) => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| s.group(rest, selection, &kinds))
            }
            ("target", [text @ .., x, y, z]) if !text.is_empty() => {
                let text = text.join(" ");
                point([x, y, z]).and_then(|[x, y, z]| {
                    self.edit(|s, _, _| s.target(&text, show::Point { x, y, z }))
                })
            }
            // First, as a calculation can end in a variable named off or new.
            ("variable", words) if words.contains(&"=") => {
                let (name, expression) = rest.split_once('=').unwrap_or_default();
                let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                match name.is_empty() || expression.trim().is_empty() {
                    true => Err(actions::wrong_use(word)),
                    false => self.edit(|s, _, _| s.calculate_variable(&name, expression)),
                }
            }
            ("variable", [name @ .., "off"]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.remove_variable(&name))
            }
            // Only makes one, and never touches one that is there.
            ("variable", [name @ .., "new"]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.make_variable(&name))
            }
            ("variable", [name @ .., level]) if !name.is_empty() => {
                let name = name.join(" ");
                percent(level).and_then(|_| self.edit(|s, _, _| s.make_variable(&name)))
            }
            ("cells", []) => self.select_cells(),
            ("sort", [axis @ ("x" | "y" | "z")]) => self.sort(axis, false),
            ("sort", [axis @ ("x" | "y" | "z"), "down"]) => self.sort(axis, true),
            ("sort", _) => Err(actions::wrong_use("sort")),
            ("preset", [_, ..]) => {
                let kinds = self.kinds.clone();
                self.edit(|s, _, _| s.preset(rest, &kinds))
            }
            ("f-reference", [number]) => self.select_reference(number),
            ("preset-save", [_, ..]) => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| s.store_preset_subset(rest, selection, &kinds, None))
            }
            ("preset-save-part", [family, name @ ..]) if !name.is_empty() => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| {
                    s.store_preset_subset(
                        &name.join(" "),
                        selection,
                        &kinds,
                        Some(crate::palettes::Family::parse(family)?),
                    )
                })
            }
            ("palette-save", [family, name @ ..]) if !name.is_empty() => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| {
                    s.store_palette(
                        crate::palettes::Family::parse(family)?,
                        &name.join(" "),
                        selection,
                        &kinds,
                    )
                })
            }
            ("palette-use", [family, name @ ..]) if !name.is_empty() => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| {
                    s.recall_from(
                        &name.join(" "),
                        selection,
                        &kinds,
                        None,
                        Some(crate::palettes::Family::parse(family)?),
                    )
                })
            }
            ("palette-mode", [family, number, mode]) => self.edit(|s, _, _| {
                s.palette_mode(
                    crate::palettes::Family::parse(family)?,
                    number,
                    crate::palettes::ApplyMode::parse(mode)?,
                )
            }),
            ("palette-name", [family, number, name @ ..]) if !name.is_empty() => {
                self.edit(|s, _, _| {
                    let f = crate::palettes::Family::parse(family)?;
                    let pool = s.show.palettes.pool_mut(f);
                    let id = pool.find(number)?;
                    pool.rename(&id, &name.join(" "))?;
                    Ok(format!("{} palette renamed", f.word()))
                })
            }
            ("palette-colour", [family, number, colour]) => self.edit(|s, _, _| {
                let f = crate::palettes::Family::parse(family)?;
                let pool = s.show.palettes.pool_mut(f);
                let id = pool.find(number)?;
                pool.marks(&id)?.colour = objects::colour(colour)?;
                Ok(format!("{} palette marked", f.word()))
            }),
            ("palette-note" | "palette-tag" | "palette-untag", [family, number, rest @ ..])
                if !rest.is_empty() =>
            {
                self.edit(|s, _, _| {
                    let f = crate::palettes::Family::parse(family)?;
                    let pool = s.show.palettes.pool_mut(f);
                    let id = pool.find(number)?;
                    let marks = pool.marks(&id)?;
                    let text = rest.join(" ");
                    if word == "palette-note" {
                        marks.set_note(if text == "off" { "" } else { &text })?;
                    } else {
                        for tag in text.split(',') {
                            let name = objects::tag_name(tag)?;
                            if word == "palette-tag" {
                                marks.tag(&name)?;
                            } else if !marks.untag(&name) {
                                return Err(format!("palette has no tag {name}"));
                            }
                        }
                    }
                    Ok(format!("{} palette marked", f.word()))
                })
            }
            ("palette-move", [family, number, to]) => self.edit(|s, _, _| {
                let f = crate::palettes::Family::parse(family)?;
                let pool = s.show.palettes.pool_mut(f);
                let id = pool.find(number)?;
                pool.renumber(&id, to)?;
                Ok(format!("{} palette moved to {to}", f.word()))
            }),
            ("group-reference-preview" | "group-reference-convert", [cue, group, rest @ ..])
                if rest.len() <= 1 =>
            {
                let family = match rest
                    .first()
                    .map(|f| crate::palettes::Family::parse(f))
                    .transpose()
                {
                    Ok(f) => f,
                    Err(e) => return Some(Err(e)),
                };
                let kinds = self.kinds.clone();
                if word == "group-reference-preview" {
                    let mut trial = self.state.clone();
                    trial
                        .convert_group_reference(cue, group, family, &kinds)
                        .map(|report| format!("Preview: {report}; no changes made"))
                } else {
                    self.edit(|s, _, _| s.convert_group_reference(cue, group, family, &kinds))
                }
            }
            ("preset-copy", [number, to]) => self.edit(|s, _, _| {
                let id = s.show.presets.find(number)?;
                if s.show.presets.find(to).is_ok() {
                    return Err("target preset already exists".into());
                }
                let object = s.show.presets.get(&id).ok_or("preset gone")?.clone();
                let new = s.show.presets.make_with(to, || object.holds)?;
                *s.show.presets.marks(&new)? = object.about.marks;
                let layers = s.show.preset_shared(&id).cloned();
                s.show.set_preset_shared(&new, layers)?;
                s.show.set_preset_type(&new, s.show.preset_type(&id))?;
                if let Some(links) = s.show.palette_links.get(&id).cloned() {
                    s.show.palette_links.insert(new.clone(), links);
                }
                if let Some(rules) = s.show.group_recipes.presets.get(&id).cloned() {
                    s.show.group_recipes.presets.insert(new, rules);
                }
                Ok(format!("preset copied to {to}"))
            }),
            ("palette-copy", [family, number, to]) => self.edit(|s, _, _| {
                let f = crate::palettes::Family::parse(family)?;
                let pool = s.show.palettes.pool_mut(f);
                let id = pool.find(number)?;
                if pool.find(to).is_ok() {
                    return Err("target palette already exists".into());
                }
                let object = pool.get(&id).ok_or("palette gone")?.clone();
                let new = pool.make_with(to, || object.holds)?;
                *pool.marks(&new)? = object.about.marks;
                Ok(format!("{} palette copied to {to}", f.word()))
            }),
            ("palette-delete", [family, number]) => self.edit(|s, _, _| {
                s.prune_recipe_orphans();
                let f = crate::palettes::Family::parse(family)?;
                let pool = s.show.palettes.pool(f).ok_or("palette pool empty")?;
                let id = pool.find(number)?;
                let uses = s.palette_users(&id);
                if !uses.is_empty() {
                    return Err(format!("palette is in use: {}", uses.join(", ")));
                }
                let mut alone = Show::default();
                *alone.palettes.pool_mut(f) = pool.only(&id);
                s.show.palettes.pool_mut(f).remove(&id);
                s.show.deleted.put(What::Palette(id), alone)?;
                Ok(format!(
                    "{} palette deleted (restore or Undo brings it back)",
                    f.word()
                ))
            }),
            ("palette-uses", [family, number]) => {
                match crate::palettes::Family::parse(family).and_then(|f| {
                    self.state
                        .show
                        .palettes
                        .pool(f)
                        .ok_or_else(|| "palette pool empty".to_string())?
                        .find(number)
                }) {
                    Ok(id) => Ok(self.state.palette_users(&id).join(", ")),
                    Err(e) => Err(e),
                }
            }
            ("palettes", []) => Ok(self
                .state
                .show
                .palettes
                .iter()
                .map(|(f, _, o)| {
                    format!(
                        "{} {} {} ({:?})",
                        f.word(),
                        o.about.exact(),
                        o.about.name,
                        o.holds.mode
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")),
            ("use", [_, ..]) => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| s.recall(rest, selection, &kinds, None))
            }
            ("use-part", [part @ ("colour" | "position" | "beam" | "dimmer"), number]) => {
                let kinds = self.kinds.clone();
                self.edit(|s, selection, _| s.recall(number, selection, &kinds, Some(part)))
            }
            ("patch", []) => Ok(self.patch_list()),
            ("types", []) => Ok(self.type_list()),
            ("families", []) => Ok(self.family_lines()),
            ("family", [_, _, ..]) => self.set_family(&args),
            ("patch", args) => self.repatch(args),
            ("unpatch", args) => self.unpatch(args),
            ("place", [units @ .., "off"]) if !units.is_empty() => self.unhang(units),
            ("place" | "turn", [_, _, _, _, ..]) => self.hang_up(word, &args),
            ("output", []) => Ok(self.output_list()),
            ("output", args) => self.output(args),
            ("cells", _) => {
                Err("cells takes nothing after it. For some cells use f 25.1 thru 25.4".into())
            }
            ("delete", [what, _, ..]) => {
                let which = args[1..].join(" ");
                let kinds = Kinds::new(self.patch(), &self.types);
                self.edit(|s, _, _| s.delete(what, &which, &kinds))
            }
            ("macros", []) => Ok(self.state.macro_lines()),
            ("record", []) => match self.recording {
                Some(_) => Err("this is recorded already. macro NAME saves it".into()),
                None => {
                    self.recording = Some(Recording::default());
                    Ok("recording. Do what the macro should do, and then macro NAME".into())
                }
            },
            ("record", ["off"]) => match self.recording.take() {
                Some(_) => Ok("stopped, and nothing was kept".into()),
                None => Err("nothing is recorded".into()),
            },
            ("macro", [_, ..]) => {
                let lines = self.recording.as_ref().map(Recording::lines);
                match lines {
                    None => Err("nothing is recorded. Start with record".into()),
                    Some(lines) if lines.is_empty() => {
                        Err("nothing was done yet that a macro can do".into())
                    }
                    Some(lines) => {
                        let reply = self.edit(|s, _, _| s.save_macro(rest, lines));
                        if reply.is_ok() {
                            self.recording = None;
                        }
                        reply
                    }
                }
            }
            ("add", [which, _, ..]) => {
                let line = args[1..].join(" ");
                if let Err(e) = self.can_step(&line) {
                    return Some(Err(e));
                }
                self.edit(|s, _, _| s.add_step(which, None, &line))
            }
            ("insert", [which, step, _, ..]) => {
                let line = args[2..].join(" ");
                if let Err(e) = self.can_step(&line) {
                    return Some(Err(e));
                }
                self.edit(|s, _, _| s.add_step(which, Some(step), &line))
            }
            ("cut", [which, step]) => self.edit(|s, _, _| s.cut_step(which, step)),
            ("keys", []) => Ok(self.state.key_lines()),
            ("key", [key, _, ..]) => {
                let line = args[1..].join(" ");
                if line != "off" {
                    if let Err(e) = self.can_wait(&line) {
                        return Some(Err(e));
                    }
                }
                self.edit(|s, _, _| s.set_key(key, &line))
            }
            ("map", [input, "off"]) => self.edit(|s, _, _| s.unmap(input)),
            // Before the next, which would take it as an input named clock.
            ("midi", ["clock", "off"]) => self.edit(|s, _, _| s.use_clock(None)),
            ("midi", [name @ .., to @ ("on" | "off")]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.use_midi(&name, *to == "on"))
            }
            ("midi", ["clock", name @ ..]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.use_clock(Some(name)))
            }
            ("sound", ["follow", "off"]) => self.edit(|s, _, _| s.follow_sound(None)),
            ("sound", ["follow", words @ ..]) if words.len() > 1 => {
                follow_words(words).and_then(|(name, band, gain)| {
                    self.edit(|s, _, _| s.follow_sound(Some((&name, band, gain))))
                })
            }
            ("sound", ["input", "off"]) => self.edit(|s, _, _| s.use_sound(None)),
            ("sound", ["input", name @ ..]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.use_sound(Some(name)))
            }
            ("map", [input, "variable", name @ ..]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.map_variable(input, &name))
            }
            ("map", [input, "master", name @ ..]) => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.map_master(input, &name))
            }
            ("map", [input, "level", list @ ..]) if !list.is_empty() => {
                let list = list.join(" ");
                self.edit(|s, _, _| s.map_level(input, &list))
            }
            ("map", [input, "do", command @ ..]) if !command.is_empty() => {
                let line = command.join(" ");
                if let Err(e) = self.can_press(&line) {
                    return Some(Err(e));
                }
                self.edit(|s, _, _| s.map_press(input, &line))
            }
            ("map", [input, "let", "go", command @ ..]) if !command.is_empty() => {
                let line = command.join(" ");
                if let Err(e) = self.can_press(&line) {
                    return Some(Err(e));
                }
                self.edit(|s, _, _| s.map_release(input, &line))
            }
            ("song", ["add", name @ ..]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.add_song(&name))
            }
            ("song", [number, "name", name @ ..]) if !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.name_song(number, &name))
            }
            ("song", [number, "do", command @ ..]) if !command.is_empty() => {
                if command[0] == "song" {
                    return Some(Err("what a song does cannot start with song".into()));
                }
                let line = command.join(" ");
                if let Err(e) = self.can_wait(&line) {
                    return Some(Err(e));
                }
                self.edit(|s, _, _| s.set_song(number, &line))
            }
            ("song", [number, "move", to]) => self.edit(|s, _, _| s.move_song(number, to)),
            ("song", [number, "off"]) => self.edit(|s, _, _| s.remove_song(number)),
            ("timecode", []) => Ok(self.state.show.timecode.lines(&[])),
            ("timecode", [which, words @ ..]) if !words.is_empty() => {
                self.edit(|s, _, _| s.show.timecode.change(which, words))
            }
            ("outside", ["file", "off"]) => self.edit(|s, _, _| {
                s.show.outside.file = None;
                Ok("the outside calendar has no file".into())
            }),
            ("outside", ["file", name @ ..]) if !name.is_empty() => {
                let name = name.join(" ");
                outside::check_file(&name).and_then(|()| {
                    self.edit(|s, _, _| {
                        s.show.outside.file = Some(name.clone());
                        s.show.outside.link = false;
                        Ok(format!(
                            "the outside calendar is {name}, in the folder of the show"
                        ))
                    })
                })
            }
            ("outside", words) if !words.is_empty() => self.outside_name(words),
            ("timeline", ["add", words @ ..]) if !words.is_empty() => {
                self.edit(|s, _, _| s.add_timeline(words))
            }
            ("timeline", [which, "at", time, "do", command @ ..])
                if is_number(which) && !command.is_empty() =>
            {
                self.calendar_command(command, "an event")
                    .and_then(|line| self.edit(|s, _, _| s.add_event(which, time, line)))
            }
            ("timeline", [which, "event", event, "off"]) if is_number(which) => {
                self.edit(|s, _, _| {
                    s.change_timeline(which, |t| {
                        let at = event.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
                        let at = at.filter(|at| *at < t.events.len());
                        t.events
                            .remove(at.ok_or_else(|| format!("there is no event {event}"))?);
                        Ok(format!("event {event} removed"))
                    })
                })
            }
            ("timeline", [which, "event", event, "at", time]) if is_number(which) => {
                self.edit(|s, _, _| {
                    s.change_timeline(which, |t| {
                        let at = event.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
                        let found = at.and_then(|at| t.events.get_mut(at));
                        let found = found.ok_or_else(|| format!("there is no event {event}"))?;
                        found.at = Timecode::parse(t.rate, time)?.frame();
                        Ok(format!("event {event} is now at {time}"))
                    })
                })
            }
            ("timeline", [which, "event", event, "do", command @ ..])
                if is_number(which) && !command.is_empty() =>
            {
                self.calendar_command(command, "an event")
                    .and_then(|line| self.edit(|s, _, _| s.change_event(which, event, None, line)))
            }
            ("timeline", [which, "event", event, "at", time, "do", command @ ..])
                if is_number(which) && !command.is_empty() =>
            {
                self.calendar_command(command, "an event").and_then(|line| {
                    self.edit(|s, _, _| s.change_event(which, event, Some(time), line))
                })
            }
            ("timeline", [which, "marker", "at", time, name @ ..])
                if is_number(which) && !name.is_empty() =>
            {
                let name = name.join(" ");
                self.edit(|s, _, _| {
                    s.change_timeline(which, |t| {
                        let at = Timecode::parse(t.rate, time)?.frame();
                        let said = format!("marker {name} at {time}");
                        t.markers.push(timeline::Marker { at, name });
                        Ok(said)
                    })
                })
            }
            ("timeline", [which, "marker", marker, words @ ..]) if is_number(which) => {
                self.edit(|s, _, _| s.change_marker(which, marker, words))
            }
            ("timeline", [which, "source", source]) if is_number(which) => self.edit(|s, _, _| {
                s.change_timeline(which, |t| {
                    t.source = match *source {
                        "clock" => TimeSource::Clock,
                        track => TimeSource::Track(
                            track.parse().map_err(|_| "say clock or a timecode track")?,
                        ),
                    };
                    Ok(match t.source {
                        TimeSource::Clock => "it goes by Lumora's clock".into(),
                        TimeSource::Track(n) => format!("it follows timecode track {n}"),
                    })
                })
            }),
            ("timeline", [which, "offset", offset]) if is_number(which) => self.edit(|s, _, _| {
                s.change_timeline(which, |t| {
                    t.offset = match *offset {
                        "off" => 0,
                        text => timecode::parse_offset(t.rate, text)?,
                    };
                    Ok(format!("the offset is {offset}"))
                })
            }),
            ("timeline", [which, "name", name @ ..]) if is_number(which) && !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| {
                    let id = s.show.timelines.find(which)?;
                    s.show.timelines.rename(&id, &name)?;
                    Ok(format!("timeline {which} is now called {name}"))
                })
            }
            ("calendar", []) => Ok(self.state.calendar_lines()),
            ("calendar", ["add", words @ ..]) => match add_words(words) {
                Ok((name, timing, missed, command)) => self
                    .calendar_command(command, "a calendar entry")
                    .and_then(|line| {
                        let entry = calendar::Entry {
                            when: timing,
                            command: line,
                            missed: missed.unwrap_or_default(),
                            on: true,
                        };
                        self.edit(|s, _, _| s.add_entry(&name.join(" "), entry))
                    }),
                Err(e) => Err(e),
            },
            ("calendar", [switch @ ("on" | "off")]) => {
                let off = *switch == "off";
                self.edit(|s, _, _| {
                    s.show.calendar_off = off;
                    Ok(format!("the calendar is {switch}"))
                })
            }
            ("calendar", ["place", "off"]) => self.edit(|s, _, _| s.place_calendar(None)),
            ("calendar", ["place", latitude, longitude]) => number(latitude)
                .and_then(|latitude| {
                    Ok(sun::Place {
                        latitude,
                        longitude: number(longitude)?,
                    })
                })
                .and_then(|place| self.edit(|s, _, _| s.place_calendar(Some(place)))),
            ("calendar", [which, switch @ ("on" | "off")]) if is_number(which) => {
                let on = *switch == "on";
                self.edit(|s, _, _| {
                    let entry = s.entry(which)?;
                    entry.holds.on = on;
                    let about = &entry.about;
                    Ok(format!(
                        "calendar entry {} {} is {switch}",
                        about.exact(),
                        about.name
                    ))
                })
            }
            ("calendar", [which, words @ ..])
                if is_number(which) && words.first() == Some(&"at") =>
            {
                calendar::read_timing(words).and_then(|(timing, missed)| {
                    self.edit(|s, _, _| s.time_entry(which, timing, missed))
                })
            }
            ("calendar", [which, "do", command @ ..])
                if is_number(which) && !command.is_empty() =>
            {
                self.calendar_command(command, "a calendar entry")
                    .and_then(|line| {
                        self.edit(|s, _, _| {
                            let does = s.key_does(&line);
                            let entry = s.entry(which)?;
                            entry.holds.command = line;
                            calendar::check(&entry.holds)?;
                            let about = &entry.about;
                            Ok(format!(
                                "calendar entry {} {} does: {does}",
                                about.exact(),
                                about.name
                            ))
                        })
                    })
            }
            ("calendar", [which, "name", name @ ..]) if is_number(which) && !name.is_empty() => {
                let name = name.join(" ");
                self.edit(|s, _, _| {
                    let id = s.show.calendar.find(which)?;
                    s.show.calendar.rename(&id, &name)?;
                    Ok(format!("calendar entry {which} is now called {name}"))
                })
            }
            ("history", []) => Ok(self.log_lines()),
            ("deleted", []) => Ok(self.state.deleted()),
            ("restore", [] | [_]) => {
                let kinds = Kinds::new(self.patch(), &self.types);
                self.edit(|s, _, _| s.restore(args.first().copied(), &kinds))
            }
            ("name", ["cue", number, ..]) => {
                let name = args[2..].join(" ");
                self.edit(|s, _, _| s.name(number, &name))
            }
            ("name", ["list", number, ..]) => {
                let name = args[2..].join(" ");
                self.edit(|s, _, _| s.rename_list(number, &name))
            }
            (
                "name",
                [kind @ ("group" | "preset" | "effect" | "macro" | "master" | "target" | "snapshot"), which, _, ..],
            ) => {
                let name = args[2..].join(" ");
                self.edit(|s, _, _| s.rename_object(kind, which, &name))
            }
            ("renumber", ["cue", old, new]) => self.edit(|s, _, _| s.renumber(old, new)),
            (
                "renumber",
                [kind @ ("group" | "preset" | "effect" | "macro" | "master" | "list" | "target"
                | "snapshot"), old, new],
            ) => self.edit(|s, _, _| s.renumber_object(kind, old, new)),
            (
                "colour",
                [kind @ ("group" | "preset" | "effect" | "macro" | "master" | "list" | "cue"
                | "target"), which, colour],
            ) => self.edit(|s, _, _| s.colour_object(kind, which, colour)),
            (
                "note",
                [kind @ ("group" | "preset" | "effect" | "macro" | "master" | "list" | "cue"), which, ..],
            ) => {
                // As it was written, with its lines.
                let after =
                    |s: &'_ str| s.trim_start().find(char::is_whitespace).unwrap_or(s.len());
                let rest = rest.trim();
                let rest = rest[after(rest)..].trim_start();
                let note = rest[after(rest)..].trim();
                match note {
                    "" => self.state.note(kind, which),
                    note => self.edit(|s, _, _| s.set_note(kind, which, note)),
                }
            }
            (
                "tag" | "untag",
                [kind @ ("group" | "preset" | "effect" | "macro" | "master" | "list" | "cue"
                | "target"), which, _, ..],
            ) => {
                let tags = args[2..].join(" ");
                self.edit(|s, _, _| s.tag(kind, which, &tags, word == "tag"))
            }
            ("uses", [kind @ ("group" | "preset" | "effect" | "macro" | "cue"), _, ..]) => {
                self.state.uses(kind, &args[1..].join(" "))
            }
            ("tags", _) => self.state.tags(&args.join(" ")),
            ("renumber", [old, new]) => self.edit(|s, _, _| s.renumber(old, new)),
            ("undo", []) => {
                let done = self.back(true, false);
                done.map(|what| format!("undone: {what}"))
            }
            ("undo", ["all"]) => {
                let done = self.back(true, true);
                done.map(|what| format!("undone: {what}"))
            }
            ("redo", []) => {
                let done = self.back(false, false);
                done.map(|what| format!("done again: {what}"))
            }
            ("clear", []) => self.edit(|s, _, _| {
                s.own_mut().clear();
                if let Some(hand) = s.hands.0.get_mut(&s.hand) {
                    hand.recipes.clear();
                }
                Ok("programmer is empty".into())
            }),
            ("programmers", []) => Ok(self.hand_lines()),
            ("programmer", [_, ..]) => self.hand_command(&args),
            ("store", [number, words @ ..]) if goes(words).1.is_empty() => {
                let kinds = self.kinds.clone();
                let reply = self.edit(|s, _, _| s.store(number, goes(words).0, &kinds));
                if reply.is_ok() {
                    let cue = self.state.cue(number);
                    let what = self.state.own().keys().cloned().collect();
                    let stored = cue.ok().map(|cue| (self.state.list, cue, what));
                    self.stored = self.within(stored);
                }
                reply
            }
            // A word after it says what else to update.
            ("update", []) => self.update(false),
            ("update", ["preset"]) => self.update(true),
            ("in", [first, "thru", last, attribute, words @ ..]) if !words.is_empty() => {
                self.edit_in(first, Some(last), attribute, words)
            }
            ("in", [number, attribute, words @ ..])
                if *attribute != "thru" && !words.is_empty() =>
            {
                self.edit_in(number, None, attribute, words)
            }
            ("mixes", []) => Ok(self.mix_lines()),
            ("mix", [mix, list @ ..]) if list.len() < 2 => match self.find_mix(mix) {
                Ok(mix) => self.edit(|s, _, _| {
                    let list = list.first().map(|l| s.find_list(l)).transpose()?;
                    s.mix(mix, list.unwrap_or(s.list))
                }),
                Err(e) => Err(e),
            },
            ("priority", [priority]) => self.edit(|s, _, _| s.priority(priority, s.list)),
            ("priority", [priority, list]) => {
                self.edit(|s, _, _| s.priority(priority, s.find_list(list)?))
            }
            ("priority", [priority, list, part]) => {
                let part = match self.part(part) {
                    Ok(part) => part,
                    Err(e) => return Some(Err(e)),
                };
                self.edit(|s, _, _| s.own_priority(priority, s.find_list(list)?, &part))
            }
            ("fader", [curve, list, part @ ..]) if part.len() < 2 => {
                let part = match self.part(part.first().unwrap_or(&"dimmer")) {
                    Ok(part) => part,
                    Err(e) => return Some(Err(e)),
                };
                let curve = curve.to_lowercase();
                self.edit(|s, _, _| s.fader(&curve, s.find_list(list)?, &part))
            }
            ("fadein", [time]) => self.edit(|s, _, _| s.fade_in(time, s.list)),
            ("fadein", [time, list]) => self.edit(|s, _, _| s.fade_in(time, s.find_list(list)?)),
            ("curves", []) => Ok(self.state.curve_lines()),
            ("curve", [name, "off"]) => {
                let name = name.to_lowercase();
                self.edit(|s, _, _| s.delete_curve(&name))
            }
            ("curve", [name, points @ ..]) if !points.is_empty() => {
                let name = name.to_lowercase();
                match curve(&name, points) {
                    Err(e) => Err(e),
                    Ok(shape) => self.edit(|s, _, _| {
                        s.show.curves.insert(name.clone(), shape.clone());
                        Ok(format!("curve {name} has {} points", shape.0.len()))
                    }),
                }
            }
            ("masters", []) => Ok(self.master_lines()),
            ("submaster", [_, ..]) => self.edit(|s, _, _| {
                let id = s.show.masters.make(rest)?;
                let m = s.show.masters.get(&id).ok_or("the master is gone")?;
                let (about, what) = (&m.about, m.holds.what());
                Ok(format!(
                    "master {} {} holds {what}",
                    about.exact(),
                    about.name
                ))
            }),
            ("holds", [which, what @ ..]) if !what.is_empty() => {
                let (does, parts) = match self.holding(what) {
                    Ok(new) => new,
                    Err(e) => return Some(Err(e)),
                };
                self.edit(|s, _, _| s.holds(which, does, parts))
            }
            ("under", [which, over]) => self.edit(|s, _, _| s.under(which, over)),
            ("scope", [which, "all"]) => self.edit(|s, _, _| {
                let m = s.master(which)?;
                m.holds.over = None;
                Ok(format!("master {} is over all", m.about.name))
            }),
            ("scope", [which, way @ ("add" | "remove"), kind, _, ..]) => {
                match self.scope(kind, &args[3..].join(" ")) {
                    Ok(scope) => self.edit(|s, _, _| s.scope(which, *way == "add", scope)),
                    Err(e) => Err(e),
                }
            }
            ("exempt", [from @ ("grand" | "blackout"), "none"]) => self.edit(|s, _, _| {
                s.exempt(from).clear();
                Ok(format!("{} is over all", exempt_from(from)))
            }),
            ("exempt", [from @ ("grand" | "blackout"), way @ ("add" | "remove"), kind, _, ..]) => {
                match self.scope(kind, &args[3..].join(" ")) {
                    Ok(scope) if scope.iter().any(|s| matches!(s, Scope::List(_))) => {
                        Err("it is for units, groups and tags".into())
                    }
                    Ok(scope) => self.edit(|s, _, _| {
                        put(s.exempt(from), *way == "add", scope)?;
                        let all = s.exempt(from).clone();
                        let which = s.scope_text(&all);
                        Ok(match all.is_empty() {
                            true => format!("{} is over all", exempt_from(from)),
                            false => format!("{} leaves {which} alone", exempt_from(from)),
                        })
                    }),
                    Err(e) => Err(e),
                }
            }
            ("features", []) => Ok(self.state.feature_lines()),
            ("feature", [name, "off"]) => {
                let name = name.to_lowercase();
                self.edit(|s, _, _| s.delete_feature(&name))
            }
            ("feature", [name, attributes @ ..]) if !attributes.is_empty() => {
                let name = name.to_lowercase();
                match self.check_feature(&name, attributes) {
                    Ok(has) => self.edit(|s, _, _| s.feature(&name, has.clone())),
                    Err(e) => Err(e),
                }
            }
            ("release", [time]) => self.edit(|s, _, _| s.release(time, s.list)),
            ("release", [time, list]) => self.edit(|s, _, _| s.release(time, s.find_list(list)?)),
            ("time", [number, "delay", time]) => {
                let default = self.fade;
                self.edit(|s, _, _| s.cue_delay(number, time, default))
            }
            ("time", [number, times @ ..])
                if (1..=3).contains(&times.len())
                    && times[0].starts_with(|c: char| !c.is_alphabetic()) =>
            {
                self.edit(|s, _, _| s.time(number, times))
            }
            ("time", [number, what, times @ ..]) if (1..=3).contains(&times.len()) => {
                if let Some(has) = self.state.show.features.get(*what).cloned() {
                    let each = |s: &mut State, a: &str| s.own_time(number, a, times);
                    return Some(self.edit(|s, _, _| for_each(s, what, &has, each)));
                }
                if let Err(e) = self.check_part(what) {
                    return Some(Err(e));
                }
                self.edit(|s, _, _| s.own_time(number, what, times))
            }
            ("shift", [number, words @ ..]) if !words.is_empty() => {
                let own = words[0].starts_with(char::is_alphabetic) && words[0] != "off";
                let (what, words) = match own {
                    true => (words[0], &words[1..]),
                    false => (cues::ALL, words),
                };
                if let Some(has) = self.state.show.features.get(what).cloned() {
                    return Some(self.edit(|s, selection, units| {
                        let each =
                            |s: &mut State, a: &str| s.shift(number, a, words, selection, units);
                        for_each(s, what, &has, each)
                    }));
                }
                let part = match what {
                    cues::ALL => Ok(()),
                    what => self.check_part(what),
                };
                if let Err(e) = part {
                    return Some(Err(e));
                }
                self.edit(|s, selection, units| s.shift(number, what, words, selection, units))
            }
            ("tracking", [on @ ("on" | "off"), list @ ..]) if list.len() < 2 => {
                self.edit(|s, _, _| {
                    let list = list.first().map(|l| s.find_list(l)).transpose()?;
                    Ok(s.tracking(*on == "on", list.unwrap_or(s.list)))
                })
            }
            ("block" | "unblock", [number, words @ ..]) => {
                self.block(word == "block", number, words)
            }
            ("cuepart", [number, part, words @ ..]) if !words.is_empty() => {
                self.cue_part(number, part, words)
            }
            ("assert", [number, on @ ("on" | "off")]) => {
                self.edit(|s, _, _| s.assert(number, *on == "on"))
            }
            ("mib", [number, on @ ("on" | "off")]) => {
                self.edit(|s, _, _| s.mib(number, *on == "on"))
            }
            ("name", [number, ..]) => {
                let name = rest.trim_start().strip_prefix(number).unwrap_or("").trim();
                self.edit(|s, _, _| s.name(number, name))
            }
            ("tempo", [number, bpm]) => self.edit(|s, _, _| s.tempo(number, bpm)),
            ("follow", [number, time]) => self.edit(|s, _, _| s.follow(number, time)),
            ("speedmaster", [number, "name", ..]) => {
                let name = rest.trim_start().strip_prefix(number).unwrap_or("").trim();
                let name = name.strip_prefix("name").unwrap_or("").trim();
                self.edit(|s, _, _| s.name_speed(number, name))
            }
            ("speedmaster", [number, "sync", source]) => {
                self.edit(|s, _, _| s.sync_speed(number, source))
            }
            ("hang", [number, time]) => self.edit(|s, _, _| s.hang(number, time)),
            (
                "in" | "wave" | "ramp" | "step" | "chase" | "circle" | "speed" | "beats" | "spread"
                | "steps" | "smooth" | "stop" | "offset" | "programmer" | "store" | "fadein"
                | "fader" | "curve" | "curves" | "feature" | "features" | "priority" | "mix"
                | "mixes" | "release" | "tracking" | "block" | "unblock" | "assert" | "time"
                | "shift" | "mib" | "follow" | "hang" | "group" | "preset" | "use" | "delete"
                | "renumber" | "colour" | "note" | "tag" | "history" | "insert" | "macro"
                | "macros" | "record" | "submaster" | "holds" | "scope" | "under" | "exempt"
                | "masters" | "add" | "cut" | "run" | "key" | "keys" | "untag" | "uses" | "deleted"
                | "restore" | "update" | "family" | "families" | "cuepart" | "place" | "turn"
                | "target" | "variable" | "speedmaster" | "effects" | "effect" | "copy" | "random"
                | "snapshot" | "capture" | "song" | "calendar" | "outside" | "timecode"
                | "timeline" | "map" | "midi" | "sound" | "user" | "users",
                _,
            ) => Err(actions::wrong_use(word)),
            // A lamp type with an attribute of this name keeps its lines.
            ("home", attribute)
                if attribute.len() <= 1 && (args.is_empty() || !self.sets(word)) =>
            {
                self.home(running, attribute.first().copied())
            }
            ("sneak", time) if time.len() <= 1 && (args.is_empty() || !self.sets(word)) => {
                self.sneak(time.first().copied())
            }
            ("home" | "sneak", _) if !self.sets(word) => Err(actions::wrong_use(word)),
            // A unit could have an attribute with this name.
            ("size", _) if !self.sets(word) => Err(actions::wrong_use(word)),
            _ if self.sets(word)
                && effects::split(word)
                    .is_none_or(|_| self.attributes.iter().any(|a| a == word)) =>
            {
                let units = self.having(word, false);
                if units.is_empty() && !self.selection.is_empty() {
                    return Some(Err(format!("the selected units have no {word}")));
                }
                let real = |t: &Target| self.kinds.profile(&t.unit)?.physical(&t.name(word));
                let real: Vec<_> = units.iter().map(real).collect();
                self.edit(|s, _, _| s.set(&units, word, &args, &real))
            }
            _ => return None,
        };
        Some(result)
    }

    /// `effect N`: put a library effect on the selected units, for what it has
    /// and they can fade. A step effect goes on those that are in its steps,
    /// and without a selection on all of those.
    fn apply_effect(&mut self, running: &Running, which: &str) -> Result<String, String> {
        let id = self.state.show.effects.find(which)?;
        let object = self.state.show.effects.get(&id);
        let object = object.ok_or("the effect is gone")?;
        let number = object.holds.engine_number();
        let called = format!("effect {} {}", object.about.number, object.about.name);
        let (library, left_out) = self.library();
        if left_out.contains(&id) {
            let why = too_many_levels();
            return Err(format!("{why}, so {called} is not played"));
        }
        let effect = library.get(&number).ok_or("the effect is gone")?;
        let places = self.places(effect, &called)?;
        self.edit(|s, _, _| {
            s.put_library(running, &places, number);
            let targets = places.iter().map(|(t, _)| t);
            Ok(format!("{called} on {}", amount(targets)))
        })
    }

    /// Those of the selection that the effect goes on, in their order, each with
    /// the keys that it gets.
    fn places(
        &self,
        effect: &library::Effect,
        called: &str,
    ) -> Result<Vec<(Target, Vec<Key>)>, String> {
        let ids = match &effect.kind {
            library::Kind::Step(steps) => self.stepping(steps),
            _ => self.selection.clone(),
        };
        let step = matches!(effect.kind, library::Kind::Step(_));
        if self.selection.is_empty() && !step {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let attributes = attributes_of(effect);
        let mut seen = BTreeSet::new();
        // The keys of each that gets something, which has a place in the order.
        let mut places: Vec<(Target, Vec<Key>)> = Vec::new();
        for id in &ids {
            let Some(target) = self.kinds.target(id) else {
                continue;
            };
            let mut keys = Vec::new();
            for attribute in &attributes {
                let (plain, only) = cells::plain(attribute);
                let found: Vec<Target> = match only {
                    // What is for one cell goes only there.
                    Some(cell) if target.cell.is_none_or(|c| c == cell) => {
                        let unit = target.unit.clone();
                        let cell = Some(cell);
                        vec![Target { unit, cell }]
                    }
                    Some(_) => Vec::new(),
                    None => self.kinds.having(std::slice::from_ref(id), &plain),
                };
                let found = found
                    .iter()
                    .filter(|t| self.fades(t, &plain) && self.gets(effect, t, &plain));
                let keys_of = found.map(|t| t.key(&plain));
                keys.extend(keys_of.filter(|k| seen.insert(k.clone())));
            }
            if !keys.is_empty() {
                places.push((target, keys));
            }
        }
        if places.is_empty() {
            return Err(match ids.is_empty() {
                true => format!("none of the selected units is in the steps of {called}"),
                false => format!("the selected units have nothing that {called} moves"),
            });
        }
        Ok(places)
    }

    /// Those of the named attributes that lamps can move, or `dimmer`.
    fn moved(&self, names: &[&str]) -> Result<Vec<String>, String> {
        let names = match names {
            [] => &["dimmer"],
            names => names,
        };
        if names.len() > library::MAX_LEVELS {
            return Err(format!("it moves 1 to {} attributes", library::MAX_LEVELS));
        }
        let mut found: Vec<String> = Vec::new();
        for &name in names {
            if !(self.is_attribute(name) && self.moveable(name)) {
                return Err(format!("no lamp has a {name} that an effect can move"));
            }
            if !found.iter().any(|f| f == name) {
                found.push(name.to_string());
            }
        }
        Ok(found)
    }

    /// `effect N add ATTRIBUTE` and `effect N remove ATTRIBUTE`: the channels
    /// of a random effect. There are at most [`library::MAX_LEVELS`], which the
    /// check of the save sees to, and at least one.
    fn change_channels(
        &mut self,
        which: &str,
        what: &str,
        attribute: &str,
    ) -> Result<String, String> {
        let id = self.state.show.effects.find(which)?;
        let object = self.state.show.effects.get(&id);
        let object = object.ok_or("the effect is gone")?;
        let called = format!("effect {} {}", object.about.number, object.about.name);
        let number = object.about.number.to_string();
        let mut effect = object.holds.json();
        let kind = kind_of(&effect);
        let Some(channels) = effect["kind"]["Random"].as_object_mut() else {
            return Err(format!(
                "{called} is of the kind {kind}. {what} is for the kind random"
            ));
        };
        let has = channels.contains_key(attribute);
        if what == "add" {
            if has {
                return Err(format!("{called} has {attribute} already"));
            }
            self.moved(&[attribute])?;
            channels.insert(attribute.into(), json!(new_channel(0, u16::MAX)));
        } else {
            if !has {
                return Err(format!("{called} has no channel {attribute}"));
            }
            if channels.len() == 1 {
                return Err("a random effect has at least one channel".into());
            }
            channels.remove(attribute);
        }
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| {
            s.save_changed(&number, &effect, &kinds)?;
            Ok(format!("{called}: {what} {attribute}"))
        })
    }

    /// `effect N new KIND [ATTRIBUTE ...]`
    fn new_effect(
        &mut self,
        which: &str,
        kind: &str,
        attributes: &[&str],
    ) -> Result<String, String> {
        if self.state.show.effects.find(which).is_ok() {
            return Err(format!("there is an effect {which} already"));
        }
        let takes = !matches!(kind, "focus" | "colour");
        if !takes && !attributes.is_empty() {
            return Err(format!("a {kind} effect takes no attributes"));
        }
        let attributes = match takes {
            true => self.moved(attributes)?,
            false => Vec::new(),
        };
        let mut units = Vec::new();
        if kind == "step" {
            units.clone_from(&self.selection);
            units.retain(|id| {
                let here = std::slice::from_ref(id);
                attributes.iter().any(|a| {
                    let found = self.kinds.having(here, a);
                    found.iter().any(|t| self.fades(t, a))
                })
            });
            if units.is_empty() {
                return Err("select the units for the steps first, for example f 1 thru 8".into());
            }
            if units.len() > library::MAX_STEPS {
                let most = library::MAX_STEPS;
                return Err(format!(
                    "a step effect has at most {most} steps, one for each unit"
                ));
            }
        }
        let effect = json!(made_effect(kind, &attributes, &units)?);
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| {
            // The usual name can be that of one with another number by now.
            let name = s.free_name(&format!("Effect {which}"));
            let id = s.save_effect(&format!("{which} {name}"), &effect, &kinds)?;
            let about = &s.show.effects.get(&id).ok_or("the effect is gone")?.about;
            Ok(format!(
                "{kind} effect {} {} made",
                about.exact(),
                about.name
            ))
        })
    }

    /// `effect N action K ...` and `effect N step K ...`, where `words` are all
    /// after `action` or `step`, which is `part`.
    fn change_parts(&mut self, which: &str, part: &str, words: &[&str]) -> Result<String, String> {
        let id = self.state.show.effects.find(which)?;
        let object = self.state.show.effects.get(&id);
        let object = object.ok_or("the effect is gone")?;
        let called = format!("effect {} {}", object.about.number, object.about.name);
        let number = object.about.number.to_string();
        let mut effect = object.holds.json();
        let (kind, most) = match part {
            "action" => ("absolute", library::MAX_ACTIONS),
            _ => ("step", library::MAX_STEPS),
        };
        let found = kind_of(&effect);
        if found != kind {
            return Err(format!(
                "{called} is of the kind {found}. {part} is for the kind {kind}"
            ));
        }
        let (first, last, rest) = which_parts(words, part, most)?;
        let (from, count) = (first - 1, last - first + 1);
        let len = parts_of(&mut effect, part)?.len();
        let inserts = rest == ["insert"];
        // New ones can also go after the last one.
        let fits = match inserts {
            true => first <= len + 1,
            false => last <= len,
        };
        if !fits {
            return Err(format!("{called} has {len} {part}s"));
        }
        // Where each action or step goes, if they get other places.
        let mut moved: Option<Box<dyn Fn(usize) -> Vec<usize>>> = None;
        match (part, rest) {
            (_, ["insert"]) => {
                if len + count > most {
                    return Err(format!("{called} can have {most} {part}s"));
                }
                in_real_time(&mut effect, part)?;
                let parts = parts_of(&mut effect, part)?;
                // It goes round, so the last one is before the first.
                let source = (from + len - 1) % len.max(1);
                let before = parts.get(source);
                let new = before.ok_or("the effect is gone")?.clone();
                moved = Some(Box::new(move |i| {
                    let mut to = vec![if i < from { i } else { i + count }];
                    if i == source {
                        to.extend(from..from + count);
                    }
                    to
                }));
                parts.splice(from..from, vec![new; count]);
                fit_cycle(&mut effect, part)?;
            }
            (_, ["delete"]) => {
                in_real_time(&mut effect, part)?;
                parts_of(&mut effect, part)?.drain(from..last);
                moved = Some(Box::new(move |i| match i {
                    i if i < from => vec![i],
                    i if i < last => Vec::new(),
                    i => vec![i - count],
                }));
                // If too few are left, the engine says how many there must be.
                fit_cycle(&mut effect, part)?;
            }
            ("action", [time @ ("time" | "dwell" | "step"), value])
            | ("step", [time @ ("step" | "in" | "dwell" | "decay"), value]) => {
                let name = match *time {
                    "time" => "fade_us",
                    "dwell" => "dwell_us",
                    "step" => "step_us",
                    "in" => "in_us",
                    _ => "decay_us",
                };
                let us = seconds(value)?;
                in_real_time(&mut effect, part)?;
                for one in &mut parts_of(&mut effect, part)?[from..last] {
                    one[name] = json!(us);
                }
                fit_cycle(&mut effect, part)?;
            }
            ("action", ["take"]) => {
                let taken = self.taken()?;
                for one in &mut parts_of(&mut effect, part)?[from..last] {
                    for (attribute, units) in &taken {
                        let old = one["levels"].get(attribute);
                        let level = self.taken_into(old, attribute, units)?;
                        one["levels"][attribute] = json!(level);
                    }
                }
            }
            ("step", ["units"]) => {
                let ids = self.selection.iter();
                let ids: Vec<&String> = ids.filter(|id| self.kinds.target(id).is_some()).collect();
                if ids.is_empty() {
                    return Err("select units first, for example f 1 thru 12".into());
                }
                if ids.len() < count {
                    return Err(format!("select at least {count} units, one for each step"));
                }
                let steps = &mut parts_of(&mut effect, part)?[from..last];
                // Dealt in turn, so with 12 units 1 and 7 are in the first of 6.
                for (i, step) in steps.iter_mut().enumerate() {
                    let own = ids.iter().skip(i).step_by(count);
                    step["units"] = json!(own.collect::<BTreeSet<_>>());
                }
            }
            ("action", [_, ..]) | ("step", ["on" | "off", _, ..]) => {
                let (field, rest) = match part {
                    "action" => ("levels", rest),
                    _ => (rest[0], &rest[1..]),
                };
                let given = self.part_levels(rest, count)?;
                let parts = &mut parts_of(&mut effect, part)?[from..last];
                for (one, levels) in parts.iter_mut().zip(given) {
                    for (attribute, level) in levels {
                        one[field][attribute] = level;
                    }
                }
            }
            _ => return Err(actions::wrong_use("effect")),
        }
        let kinds = self.kinds.clone();
        let said = format!("{called}: {part} {}", words.join(" "));
        self.edit(|s, _, _| {
            s.save_changed(&number, &effect, &kinds)?;
            if let Some(to) = moved {
                s.show.deleted.move_levels(&id, to);
            }
            Ok(said)
        })
    }

    /// `ATTRIBUTE LEVEL` or `preset PRESET` for `count` actions or states: what
    /// each of them gets, by attribute.
    fn part_levels(
        &self,
        words: &[&str],
        count: usize,
    ) -> Result<Vec<BTreeMap<String, serde_json::Value>>, String> {
        let one = |attribute: &str, level: library::Level| {
            BTreeMap::from([(attribute.to_string(), json!(level))])
        };
        match words {
            ["preset", which @ ..] if !which.is_empty() => {
                let ids = self.presets_named(which)?;
                let ranged = which.contains(&"thru")
                    && self.state.show.presets.find(&which.join(" ")).is_err();
                if count == 1 && ranged {
                    return Err("thru spreads over several, as in action 1 thru 4".into());
                }
                let each = ids.iter().take(count).map(|id| self.preset_levels(id));
                let each: Vec<_> = each.collect::<Result<_, _>>()?;
                Ok(each.iter().cycle().take(count).cloned().collect())
            }
            [attribute, "background", by @ ..] => {
                let attribute = self.moved(&[attribute])?.remove(0);
                let level = background(by)?;
                Ok(vec![one(&attribute, level); count])
            }
            [attribute, value @ ..] if !value.is_empty() => {
                let attribute = self.moved(&[attribute])?.remove(0);
                if count == 1 && value.contains(&"thru") {
                    return Err("thru spreads over several, as in action 1 thru 4".into());
                }
                let mut units = vec![BTreeMap::new(); count];
                // Degrees and kelvin can be another value on each type.
                for t in self.kinds.having(&self.kinds.order, &attribute) {
                    if !self.fades(&t, &attribute) {
                        continue;
                    }
                    let profile = self.kinds.profile(&t.unit);
                    let physical = profile.and_then(|p| p.physical(&t.name(&attribute)));
                    let found = levels(&attribute, value, &vec![physical; count])?;
                    for (units, value) in units.iter_mut().zip(found) {
                        units.insert(cells::id(&t.unit, t.cell), value);
                    }
                }
                let each = units.into_iter();
                Ok(each.map(|u| one(&attribute, level_of(u))).collect())
            }
            _ => Err(actions::wrong_use("effect")),
        }
    }

    /// The preset that these words name, or else those from one number thru
    /// another, in that order.
    fn presets_named(&self, words: &[&str]) -> Result<Vec<String>, String> {
        let presets = &self.state.show.presets;
        let error = match presets.find(&words.join(" ")) {
            Ok(id) => return Ok(vec![id]),
            Err(error) => error,
        };
        let [first, "thru", last] = words else {
            return Err(error);
        };
        let (Ok(first), Ok(last)) = (presets.parse_number(first), presets.parse_number(last))
        else {
            return Err(error);
        };
        let range = first.min(last)..=first.max(last);
        let all = presets.iter().map(|(id, o)| (o.about.exact(), id.clone()));
        let mut found: Vec<_> = all.filter(|(n, _)| range.contains(n)).collect();
        found.sort();
        if first > last {
            found.reverse();
        }
        match found.is_empty() {
            true => Err(format!("no preset from {first} thru {last}")),
            false => Ok(found.into_iter().map(|(_, id)| id).collect()),
        }
    }

    /// The preset as a level for each attribute that it has and lamps can move.
    fn preset_levels(&self, id: &str) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let show = &self.state.show;
        let object = show.presets.get(id).ok_or("the preset is gone")?;
        let mut names: BTreeSet<&String> = object.holds.keys().collect();
        if let Some(layers) = show.preset_shared(id) {
            let shared = layers.types.values().chain(layers.families.values());
            let shared = shared.chain([&layers.universal]);
            names.extend(shared.flat_map(Shared::keys));
        }
        let plain = names.into_iter().filter(|n| effects::split(n).is_none());
        let plain: BTreeSet<String> = plain.map(|n| cells::plain(n).0.to_string()).collect();
        let moved = plain.into_iter().filter(|a| self.moved(&[a]).is_ok());
        let level = json!({ "Preset": id });
        let found: BTreeMap<_, _> = moved.map(|a| (a, level.clone())).collect();
        match found.is_empty() {
            true => {
                let name = &object.about.name;
                Err(format!("preset {name} has nothing that an effect can move"))
            }
            false => Ok(found),
        }
    }

    /// The values of the programmer, by attribute and then by unit or cell.
    fn taken(&self) -> Result<BTreeMap<String, BTreeMap<String, u16>>, String> {
        let mut found: BTreeMap<String, BTreeMap<String, u16>> = BTreeMap::new();
        for ((unit, name), entry) in self.state.own() {
            if effects::split(name).is_some() {
                continue;
            }
            let (attribute, cell) = cells::plain(name);
            let unit = unit.clone();
            let target = Target { unit, cell };
            if self.fades(&target, &attribute) {
                let units = found.entry(attribute.to_string()).or_default();
                units.insert(cells::id(&target.unit, cell), entry.value);
            }
        }
        if found.is_empty() {
            return Err("the programmer has no values that an effect can move".into());
        }
        Ok(found)
    }

    /// The level of an action after `take`: what was taken, and for the units
    /// that have none of that, what the level was before.
    fn taken_into(
        &self,
        old: Option<&serde_json::Value>,
        attribute: &str,
        taken: &BTreeMap<String, u16>,
    ) -> Result<library::Level, String> {
        use library::Level;
        let Some(old) = old else {
            return Ok(level_of(taken.clone()));
        };
        let old = match old.get("Preset").and_then(serde_json::Value::as_str) {
            Some(id) => {
                let show = &self.state.show;
                let sources = Sources::new(&self.kinds, &show.families, &show.variables);
                preset_level(show, &sources, id, attribute)
            }
            None => Level::deserialize(old).map_err(|e| e.to_string())?,
        };
        let has = self.kinds.having(&self.kinds.order, attribute);
        let has = has.iter().filter(|t| self.fades(t, attribute));
        // A cell goes with its unit.
        let others: Vec<String> = has
            .filter(|t| !taken.contains_key(&t.unit))
            .map(|t| cells::id(&t.unit, t.cell))
            .filter(|id| !taken.contains_key(id))
            .collect();
        Ok(match old {
            Level::Value(value) => {
                let mut units: BTreeMap<_, _> = others.into_iter().map(|id| (id, value)).collect();
                units.extend(taken.clone());
                level_of(units)
            }
            Level::Units(old) => {
                let mut units = (*old).clone();
                units.retain(|id, _| {
                    let unit = cells::from_id(id).map_or(id.as_str(), |(unit, _)| unit);
                    !taken.contains_key(id) && !taken.contains_key(unit)
                });
                match units.is_empty() {
                    true => level_of(taken.clone()),
                    false => {
                        units.extend(taken.clone());
                        Level::Units(Arc::new(units))
                    }
                }
            }
            _ if others.is_empty() => level_of(taken.clone()),
            _ => {
                return Err(format!(
                    "{attribute} is background there, which cannot be kept for only some units. \
                     Set it on all units with {attribute}, or give the action a level first"
                ))
            }
        })
    }

    /// `random ATTRIBUTE LOW HIGH`
    fn random_effect(
        &mut self,
        running: &Running,
        attribute: &str,
        low: &str,
        high: &str,
    ) -> Result<String, String> {
        let attribute = self.moved(&[attribute])?.remove(0);
        let part = |word| part_of_100(word).map(|p| level(p.into()));
        let (low, high) = (part(low)?, part(high)?);
        if low > high {
            return Err("low is not above high".into());
        }
        let channels = BTreeMap::from([(attribute, new_channel(low, high))]);
        let effect = new_effect(library::Kind::Random(channels), NEW_CYCLE_US);
        let places = self.places(&effect, "a random effect")?;
        let (effect, kinds) = (json!(effect), self.kinds.clone());
        self.edit(|s, _, _| {
            let number = s.free_effect();
            let name = s.free_name(&format!("Effect {number}"));
            let id = s.save_effect(&format!("{number} {name}"), &effect, &kinds)?;
            let object = s.show.effects.get(&id).ok_or("the effect is gone")?;
            let called = format!("effect {} {}", object.about.number, object.about.name);
            let engine = object.holds.engine_number();
            s.put_library(running, &places, engine);
            let targets = places.iter().map(|(t, _)| t);
            Ok(format!("{called} made and put on {}", amount(targets)))
        })
    }

    /// Whether the effect has something for this attribute of this unit, as the
    /// engine reads it.
    fn gets(&self, effect: &library::Effect, target: &Target, attribute: &str) -> bool {
        let unit = target.unit.as_str();
        let cell = target.cell.map(|c| cells::id(unit, Some(c)));
        let name = target.name(attribute);
        let has = |levels: &BTreeMap<String, library::Level>| {
            let level = levels.get(&name).or_else(|| levels.get(attribute));
            level.is_some_and(|level| match level {
                library::Level::Units(units) => {
                    units.contains_key(unit) || cell.as_ref().is_some_and(|c| units.contains_key(c))
                }
                _ => true,
            })
        };
        match &effect.kind {
            library::Kind::Absolute(actions) => actions.iter().any(|a| has(&a.levels)),
            library::Kind::Step(steps) => steps
                .steps
                .iter()
                .filter(|s| {
                    s.units
                        .iter()
                        .any(|u| u == unit || Some(u) == cell.as_ref())
                })
                .any(|s| has(&s.on) || has(&s.off)),
            library::Kind::Relative(relative) => match &relative.moves {
                library::Moves::Linear(of) => of.contains_key(&name) || of.contains_key(attribute),
                library::Moves::Focus { .. } => matches!(attribute, "pan" | "tilt"),
                // A colour is worked out from all three.
                library::Moves::Colour { .. } => {
                    let all = ["cyan", "magenta", "yellow"];
                    all.contains(&attribute)
                        && all.iter().all(|a| {
                            let key = (target.unit.clone(), target.name(a));
                            self.kinds.takes(&key)
                        })
                }
            },
            library::Kind::Random(channels) => {
                channels.contains_key(&name) || channels.contains_key(attribute)
            }
        }
    }

    /// The units and cells of the selection that are in the steps, in its order,
    /// or all of those without a selection.
    fn stepping(&self, steps: &library::Steps) -> Vec<String> {
        let inside: BTreeSet<&str> = steps
            .steps
            .iter()
            .flat_map(|s| s.units.iter().map(String::as_str))
            .collect();
        let all = match self.selection.is_empty() {
            true => &self.kinds.order,
            false => &self.selection,
        };
        let mut found = Vec::new();
        for id in all {
            let Some(target) = self.kinds.target(id) else {
                continue;
            };
            // A cell is also in the steps of its unit.
            if inside.contains(id.as_str()) || inside.contains(target.unit.as_str()) {
                found.push(id.clone());
            } else if target.cell.is_none() {
                let cells = self.cells(&target.unit).iter();
                let cells = cells.map(|&c| cells::id(&target.unit, Some(c)));
                found.extend(cells.filter(|c| inside.contains(c.as_str())));
            }
        }
        found
    }

    fn effect(
        &mut self,
        running: &Running,
        word: &str,
        attributes: &[&str],
        to: &str,
    ) -> Result<String, String> {
        let units = self.effect_units(attributes, false)?;
        let to = vec![level(percent(to)?)];
        let goals = vec![to; units.len()];
        self.edit(|s, _, _| s.effect(running, &units, word, attributes, &goals, 0))
    }

    /// `follow ATTR PERCENT NAME`: go towards this value as far as the variable
    /// says. On pan and tilt it is a movement from where the lamp points.
    fn follow_variable(
        &mut self,
        running: &Running,
        attribute: &str,
        words: &[&str],
    ) -> Result<String, String> {
        let attributes = [attribute];
        let units = self.effect_units(&attributes, false)?;
        let position = effects::is_position(attribute);
        // `10 deg` is one value. Elsewhere `deg` or `k` can begin a name.
        let words = match position {
            true => join_units(words),
            false => words.iter().map(|w| w.to_string()).collect(),
        };
        let (value, name) = match words.split_first() {
            Some((value, name)) if !name.is_empty() => (value, name.join(" ")),
            _ => return Err(actions::wrong_use("follow")),
        };
        let variable = self.variable(&name)?;
        let goals = if position {
            let real = |t: &Target| self.kinds.profile(&t.unit)?.physical(&t.name(attribute));
            let real: Vec<Option<Physical>> = units.iter().map(real).collect();
            let parts = amounts(attribute, &[value.as_str()], &real)?;
            parts
                .into_iter()
                .map(|p| vec![effects::offset_by(p)])
                .collect()
        } else {
            vec![vec![level(percent(value)?)]; units.len()]
        };
        self.edit(|s, _, _| s.effect(running, &units, "follow", &attributes, &goals, variable))
    }

    /// `size by NAME` and `speed by NAME`, or `off` for no variable, and
    /// `follow by NAME`.
    fn by_variable(
        &mut self,
        running: &Running,
        word: &str,
        only: Option<&str>,
        name: &str,
    ) -> Result<String, String> {
        let variable = match name {
            // A follow cannot go without one.
            "off" if word != "follow" => 0,
            name => self.variable(name)?,
        };
        let units = self.selected();
        self.edit(|s, _, _| s.by_variable(running, &units, word, only, variable))
    }

    /// The number of a variable of the show, by its number or name.
    fn variable(&self, which: &str) -> Result<u16, String> {
        let found = self.state.show.variables.find(which);
        found.ok_or_else(|| format!("no variable {which}"))
    }

    /// `steps ATTR P1 P2 ...`: go through these values in turn. On pan and tilt
    /// each is a movement from where the lamp points.
    fn steps(
        &mut self,
        running: &Running,
        attribute: &str,
        values: &[&str],
    ) -> Result<String, String> {
        let attributes = [attribute];
        let units = self.effect_units(&attributes, true)?;
        // `10 deg` is one value.
        let values = join_units(values);
        if !(2..=effects::MAX_STEPS).contains(&values.len()) {
            return Err(format!(
                "steps takes from 2 to {} values, for example steps dimmer 100 0",
                effects::MAX_STEPS
            ));
        }
        let mut goals = vec![Vec::with_capacity(values.len()); units.len()];
        if effects::is_position(attribute) {
            let real = |t: &Target| self.kinds.profile(&t.unit)?.physical(&t.name(attribute));
            let real: Vec<Option<Physical>> = units.iter().map(real).collect();
            for value in &values {
                // Degrees are another part of the range on each type.
                let parts = amounts(attribute, &[value.as_str()], &real)?;
                for (goals, part) in goals.iter_mut().zip(parts) {
                    goals.push(effects::offset_by(part));
                }
            }
        } else {
            for value in &values {
                let value = level(percent(value)?);
                goals.iter_mut().for_each(|goals| goals.push(value));
            }
        }
        self.edit(|s, _, _| s.effect(running, &units, "steps", &attributes, &goals, 0))
    }

    /// The selected units and cells that can have an effect on all of these.
    /// Steps can also run on what snaps.
    fn effect_units(&self, attributes: &[&str], steps: bool) -> Result<Vec<Target>, String> {
        let mut units = match attributes.first() {
            Some(a) => self.having(a, !steps),
            None => Vec::new(),
        };
        for a in attributes {
            if !steps {
                units.retain(|t| self.fades(t, a));
            }
            let moves = |p: &Profile, cell| {
                let how = p.transition(&cells::of(a, cell));
                how == Some(Transition::Fade) || steps && how == Some(Transition::Snap)
            };
            let mut types = self.types.values();
            let possible =
                types.any(|p| moves(p, None) || p.cells().iter().any(|&c| moves(p, Some(c))));
            if !possible || (units.is_empty() && !self.selection.is_empty()) {
                return Err(format!("{a} cannot have an effect on the selected units"));
            }
        }
        Ok(units)
    }

    /// `in 2 dimmer 50 for 1 thru 4`: change a cue without the programmer. With
    /// `by -10` it changes what the cue has. `in 2 thru 4` changes all cues from
    /// `number` to `last`.
    fn edit_in(
        &mut self,
        number: &str,
        last: Option<&str>,
        attribute: &str,
        words: &[&str],
    ) -> Result<String, String> {
        if !self.sets(attribute) || effects::split(attribute).is_some() {
            return Err(format!("no unit has {attribute}"));
        }
        // With `by`, how far it goes can also be told after the units.
        let (late, words) = match words {
            ["by", ..] => goes(words),
            words => (Goes::Usual, words),
        };
        let (words, ids) = match words.iter().position(|w| *w == "for") {
            Some(at) => (&words[..at], self.find_units(&words[at + 1..].join(" "))?),
            None => (words, self.selection.clone()),
        };
        let (mut goes, words) = goes(words);
        if !matches!(late, Goes::Usual) {
            if !matches!(goes, Goes::Usual) {
                return Err("say only once how far it goes on".into());
            }
            goes = late;
        }
        if last.is_some() && matches!(goes, Goes::To(_)) {
            return Err("to CUE is for one cue. After thru comes the last cue to change".into());
        }
        if words.is_empty() {
            return Err("which value? For example in 2 dimmer 50 only".into());
        }
        if ids.is_empty() {
            return Err("which units? Select some, or put for and the units at the end".into());
        }
        let units = self.kinds.having(&ids, attribute);
        if units.is_empty() {
            return Err(format!("those units have no {attribute}"));
        }
        let real = |t: &Target| self.kinds.profile(&t.unit)?.physical(&t.name(attribute));
        let real: Vec<Option<Physical>> = units.iter().map(real).collect();
        if let ["by", by @ ..] = words {
            let each = amounts(attribute, by, &real)?;
            return self.change_cue_by(number, last, attribute, &by.join(" "), units, each, goes);
        }
        let what = match words {
            ["off"] => Say::Nothing,
            ["release"] => Say::Release,
            words => Say::Values(levels(attribute, words, &real)?),
        };
        let keys: Vec<Key> = units.iter().map(|t| t.key(attribute)).collect();
        let words = words.join(" ");
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| {
            let (done, goes) = match last {
                None => s.edit_in(number, &keys, what, goes)?,
                Some(last) => s.edit_range(number, last, &keys, what, goes, &kinds)?,
            };
            let (cue, says, leaves, lets) = match last {
                None => (format!("cue {number}"), "says", "leaves", "lets"),
                Some(last) => (format!("cues {number} to {last}"), "say", "leave", "let"),
            };
            Ok(match (done, words.as_str()) {
                (false, _) => format!("{cue} {says} nothing about {attribute} there already"),
                (true, "off") => format!(
                    "{cue} {leaves} {attribute} as before on {}{goes}",
                    amount(&units)
                ),
                (true, "release") => {
                    format!("{cue} {lets} go of {attribute} on {}{goes}", amount(&units))
                }
                (true, words) => {
                    format!("{attribute} {words} on {} in {cue}{goes}", amount(&units))
                }
            })
        })
    }

    /// `in 2 dimmer by -10`. What a cue has released stays released.
    #[allow(clippy::too_many_arguments)]
    fn change_cue_by(
        &mut self,
        number: &str,
        last: Option<&str>,
        attribute: &str,
        amount_words: &str,
        units: Vec<Target>,
        each: Vec<f64>,
        goes: Goes,
    ) -> Result<String, String> {
        let ids = self.state.span(number, last.unwrap_or(number))?;
        let list = self.state.show.lists.get(&self.state.list);
        let cues = &list.ok_or("the list is gone")?.cues;
        let keys: Vec<Key> = units.iter().map(|t| t.key(attribute)).collect();
        // Those that have a value in one of the cues, or are not released there.
        let mut there = vec![false; keys.len()];
        for (id, spoken) in ids.iter().zip(spoken_of(cues, &ids, &keys)) {
            let held = cues.held(id, &keys).map_err(text)?;
            for ((there, held), spoken) in there.iter_mut().zip(held).zip(spoken) {
                *there |= held.is_some() || !spoken;
            }
        }
        let mut changed = Vec::new();
        let mut keys_left = Vec::new();
        let mut by = Vec::new();
        for (((unit, key), there), part) in units.into_iter().zip(keys).zip(there).zip(each) {
            if !there {
                continue;
            }
            let default = self.kinds.profile(&unit.unit);
            let default = default.and_then(|p| p.default(&unit.name(attribute)));
            let default = u16::try_from(default.unwrap_or(0)).unwrap_or(u16::MAX);
            by.push((part, default));
            keys_left.push(key);
            changed.push(unit);
        }
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| {
            let (_, goes) = match last {
                None => s.edit_in(number, &keys_left, Say::By(by), goes)?,
                Some(last) => s.edit_range(number, last, &keys_left, Say::By(by), goes, &kinds)?,
            };
            let (cue, lets) = match last {
                None => (format!("cue {number}"), "lets"),
                Some(last) => (format!("cues {number} to {last}"), "let"),
            };
            Ok(match changed.is_empty() {
                true => format!("{cue} {lets} go of {attribute} there, so nothing changes"),
                false => format!(
                    "{attribute} by {amount_words} on {} in {cue}{goes}",
                    amount(&changed)
                ),
            })
        })
    }

    /// `block` or `unblock`, for the cue as a whole, or for `[PART] [for UNITS]`.
    fn block(&mut self, on: bool, number: &str, words: &[&str]) -> Result<String, String> {
        if words.is_empty() {
            let kinds = self.kinds.clone();
            return self.edit(|s, _, _| s.block_all(on, number, &kinds));
        }
        let (part, ids) = match words {
            ["for", units @ ..] => (None, Some(units)),
            [part] => (Some(*part), None),
            [part, "for", units @ ..] => (Some(*part), Some(units)),
            _ => return Err(actions::wrong_use(if on { "block" } else { "unblock" })),
        };
        let which = self.picked(part, ids)?;
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| s.block(on, number, which, &kinds))
    }

    /// Whether a value is one of `PART` for `UNITS`. Without either it is any.
    fn picked(
        &self,
        part: Option<&str>,
        units: Option<&[&str]>,
    ) -> Result<impl Fn(&Key) -> bool, String> {
        let part = match part.filter(|p| *p != "all") {
            Some(part) => Some(self.part(part)?),
            None => None,
        };
        let ids = units.map(|units| self.find_units(&units.join(" ")));
        let ids = ids.transpose()?;
        if ids.as_ref().is_some_and(Vec::is_empty) {
            return Err("which units? Put them after for".into());
        }
        let ids: Option<BTreeSet<String>> = ids.map(|ids| ids.into_iter().collect());
        let has = part.as_ref().and_then(|p| self.state.show.features.get(p));
        let has = has.cloned();
        Ok(move |(unit, name): &Key| {
            let attribute = effects::split(name).map_or(name.as_str(), |(a, _)| a);
            let (plain, cell) = cells::plain(attribute);
            let is_part = part.as_ref().is_none_or(|part| match &has {
                Some(has) => has.contains(&plain),
                None => plain == *part || cues::group_of(&plain) == part,
            });
            let is_unit = ids.as_ref().is_none_or(|ids| {
                ids.contains(unit) || cell.is_some() && ids.contains(&cells::id(unit, cell))
            });
            is_part && is_unit
        })
    }

    /// `cuepart CUE N [PART] for UNITS`, `time UP [DOWN [DELAY]]` or `off`.
    fn cue_part(&mut self, number: &str, part: &str, words: &[&str]) -> Result<String, String> {
        let n = part
            .parse()
            .ok()
            .filter(|n| (1..=cues::MAX_PART).contains(n));
        let n = n.ok_or_else(|| text(cues::Error::InvalidPart))?;
        let (part, units) = match words {
            ["for", units @ ..] => (None, units),
            [part, "for", units @ ..] => (Some(*part), units),
            ["off"] => return self.edit(|s, _, _| s.remove_part(number, n)),
            ["time", times @ ..] if (1..=3).contains(&times.len()) => {
                return self.edit(|s, _, _| s.part_time(number, n, times));
            }
            _ => return Err(actions::wrong_use("cuepart")),
        };
        let which = self.picked(part, Some(units))?;
        let fade = self.fade;
        self.edit(|s, _, _| s.put_in_part(number, n, fade, which))
    }

    /// The selected units and cells that have the attribute, with what it is in the
    /// real world.
    fn targets(&self, attribute: &str) -> Result<(Vec<Target>, Vec<Option<Physical>>), String> {
        if !self.sets(attribute) || effects::split(attribute).is_some() {
            return Err(format!("no unit has {attribute}"));
        }
        if self.selection.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let units = self.having(attribute, false);
        if units.is_empty() {
            return Err(format!("the selected units have no {attribute}"));
        }
        let real = |t: &Target| self.kinds.profile(&t.unit)?.physical(&t.name(attribute));
        let physical = units.iter().map(real).collect();
        Ok((units, physical))
    }

    /// Copy fixed programmer entries (including links) into the current hand.
    /// No implicit delete, activation, ownership change or recipe flattening.
    fn merge_hand(&mut self, from: u64) -> Result<String, String> {
        let to = self.hand();
        if from == to {
            return Err("choose another programmer to merge from".into());
        }
        let src = self
            .state
            .hands
            .0
            .get(&from)
            .ok_or("no source programmer")?;
        let dst = self
            .state
            .hands
            .0
            .get(&to)
            .ok_or("no destination programmer")?;
        if src.user != dst.user {
            return Err("merge requires two programmers of the same operator".into());
        }
        if self
            .delegations
            .active
            .values()
            .any(|r| r.hand == from || r.hand == to)
        {
            return Err("finish or cancel assignments before merging these programmers".into());
        }
        let values = src.values.clone();
        let recipes = src.recipes.clone();
        let count = values.len();
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| {
            let hand = s.hands.0.get_mut(&to).ok_or("destination gone")?;
            let dynamic = !recipes.is_empty() || !hand.recipes.is_empty();
            Arc::make_mut(&mut hand.values).extend(
                values
                    .iter()
                    .map(|(key, entry)| (key.clone(), entry.clone())),
            );
            if dynamic {
                s.merge_recipes(to, &recipes, &values, &kinds)?;
                s.rebuild_recipes(&kinds)?;
            }
            Ok(format!(
                "merged {count} values from programmer {from} into {to}"
            ))
        })
    }

    fn hand_command(&mut self, args: &[&str]) -> Result<String, String> {
        if self.desk_hand.is_some() {
            return self.own_hand_command(args);
        }
        match args {
            [word @ ("on" | "pause" | "only"), which @ ..] if !which.is_empty() => {
                let (number, us) = hand_and_time(&self.state.hands, which)?;
                let reply = self.edit(|s, _, _| Ok(s.hand_on(word, number)))?;
                self.hands_us = Some(us);
                Ok(reply)
            }
            ["new", name @ ..] => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.new_hand(&name, None))
            }
            ["merge", which @ ..] if !which.is_empty() => {
                let from = find_hand(&self.state.hands, &which.join(" "))?;
                self.merge_hand(from)
            }
            ["copy", from, name @ ..] => {
                let from = find_hand(&self.state.hands, from)?;
                let name = name.join(" ");
                self.edit(|s, _, _| s.new_hand(&name, Some(from)))
            }
            ["priority", which @ .., priority] if !which.is_empty() => {
                let number = find_hand(&self.state.hands, &which.join(" "))?;
                let priority = priority.parse().ok().filter(|p| PRIORITIES.contains(p));
                let priority = priority.ok_or("a priority is a number from 1 to 9, 5 is normal")?;
                self.edit(|s, _, _| {
                    let hand = s.hands.0.get_mut(&number).ok_or("it is gone")?;
                    hand.priority = priority;
                    Ok(format!(
                        "{} has priority {priority}",
                        call_hand(number, hand)
                    ))
                })
            }
            ["delete", which @ ..] if !which.is_empty() => {
                let number = find_hand(&self.state.hands, &which.join(" "))?;
                self.edit(|s, _, _| Ok(s.delete_hand(number)))
            }
            ["on" | "pause" | "only" | "copy" | "merge" | "priority" | "delete", ..] => {
                Err(actions::wrong_use("programmer"))
            }
            _ => self.edit(|s, _, _| s.choose_hand(args)),
        }
    }

    /// Network operators can create named programmers and select or turn on/off
    /// only those that they own. Never resolve a name in another operator's seat.
    fn own_hand_command(&mut self, args: &[&str]) -> Result<String, String> {
        let owner = users::programmer_name(&self.made.who);
        let refused = || {
            "over the network you work in your own programmers only; use programmer new NAME, programmer NUMBER, or programmer on/pause NUMBER".to_string()
        };
        let owns = |h: &Hand| h.user.as_ref().is_some_and(|u| users::same_name(u, &owner));
        let find = |words: &[&str]| {
            let word = words.join(" ");
            if let Ok(number) = word.parse::<u64>() {
                self.state
                    .hands
                    .0
                    .get(&number)
                    .filter(|h| owns(h))
                    .map(|_| number)
            } else {
                let name = objects::plain(&word);
                let mut named = self.state.hands.0.iter().filter(|(_, h)| {
                    owns(h) && h.name.as_ref().is_some_and(|n| objects::plain(n) == name)
                });
                let first = named.next().map(|(n, _)| *n);
                if named.next().is_some() {
                    None
                } else {
                    first
                }
            }
        };
        match args {
            ["new", name @ ..] => {
                let name = name.join(" ");
                self.edit(|s, _, _| s.new_owned_hand(&owner, &name))
            }
            ["merge", which @ ..] if !which.is_empty() => {
                let from = find(which).ok_or_else(refused)?;
                self.merge_hand(from)
            }
            [word @ ("on" | "pause"), which @ ..] if !which.is_empty() => {
                let (number, us) = if let Some(number) = find(which) {
                    (number, 0)
                } else if let [which @ .., time] = which {
                    (find(which).ok_or_else(refused)?, seconds(time)?)
                } else {
                    return Err(refused());
                };
                let reply = self.edit(|s, _, _| Ok(s.hand_on(word, number)))?;
                self.hands_us = Some(us);
                Ok(reply)
            }
            [number, name @ ..] if !name.is_empty() && number.parse::<u64>().is_ok() => {
                let number = find(&[*number]).ok_or_else(refused)?;
                let name = name.join(" ");
                check_name(&name)?;
                self.edit(|s, _, _| {
                    let hand = s.work_in(number);
                    hand.name = Some(name);
                    Ok(format!("work in {}", call_hand(number, hand)))
                })
            }
            [number] => {
                let number = find(&[*number]).ok_or_else(refused)?;
                self.edit(|s, _, _| {
                    let hand = s.work_in(number);
                    Ok(format!(
                        "work in {}{}",
                        call_hand(number, hand),
                        if hand.on { "" } else { ", which is paused" }
                    ))
                })
            }
            _ => Err(refused()),
        }
    }

    fn hand_lines(&self) -> String {
        let line = |(n, h): (&u64, &Hand)| {
            let mut out = call_hand(*n, h) + if h.on { ": on" } else { ": paused" };
            if h.priority != NORMAL {
                out += &format!(", priority {}", h.priority);
            }
            out += &match h.values.is_empty() {
                true => ", empty".to_string(),
                false => format!(", {}", count(h.values.keys())),
            };
            if *n == self.state.hand {
                out += ", worked in";
            }
            out
        };
        let lines: Vec<String> = self.state.hands.0.iter().map(line).collect();
        lines.join("\n")
    }

    /// Lay something on top of the value, wherever that goes.
    fn offset(&mut self, attribute: &str, amount: &[&str]) -> Result<String, String> {
        let (units, physical) = self.targets(attribute)?;
        let each = amounts(attribute, amount, &physical)?;
        let levels = each.into_iter().map(effects::offset_by).collect();
        let name = Param::Offset.of(attribute);
        let many = crate::editor::amount(&units);
        let amount = amount.join(" ");
        self.edit(|s, _, _| {
            s.put_all(&name, &units, levels);
            Ok(format!("offset {attribute} {amount} on {many}"))
        })
    }

    /// Change values once, from what `now` says they are.
    pub fn change_by(
        &mut self,
        attribute: &str,
        amount: &[&str],
        now: impl Fn(&Target) -> Option<u16>,
    ) -> Result<String, String> {
        let (units, physical) = self.targets(attribute)?;
        let each = amounts(attribute, amount, &physical)?;
        let full = f64::from(u16::MAX);
        let level = |(t, by): (&Target, f64)| {
            let level = f64::from(now(t).unwrap_or(0)) + by * full;
            level.round().clamp(0.0, full) as u16
        };
        let levels = units.iter().zip(each).map(level).collect();
        let many = crate::editor::amount(&units);
        let amount = amount.join(" ");
        self.edit(|s, _, _| {
            s.put_all(attribute, &units, levels);
            Ok(format!("{attribute} by {amount} on {many}"))
        })
    }

    /// What is laid on top of the attribute on the first selected unit, and whether
    /// others have something else. The whole range is 65535.
    pub fn offset_on(&self, running: &Running, attribute: &str) -> Option<(i32, bool)> {
        let units = self.having(attribute, false);
        let get = |t: &Target| {
            let name = t.name(attribute);
            let value = self.state.param(running, &t.unit, &name, Param::Offset);
            effects::offset_of(value.unwrap_or(NO_OFFSET))
        };
        let first = get(units.first()?);
        Some((first, units.iter().any(|t| get(t) != first)))
    }

    /// `home [ATTRIBUTE]`: set the selected units by hand to the defaults of
    /// their profile. An effect there is stopped, as it would move them away.
    fn home(&mut self, running: &Running, only: Option<&str>) -> Result<String, String> {
        let mut keys = self.capture_keys()?;
        if let Some(only) = only {
            keys.retain(|(_, name)| cells::plain(name).0 == only);
            if keys.is_empty() {
                return Err(format!("the selected units have no {only}"));
            }
        }
        let default = |(unit, name): Key| {
            let value = self.kinds.profile(&unit)?.default(&name)?;
            Some(((unit, name), u16::try_from(value).ok()?))
        };
        let values: Vec<(Key, u16)> = keys.into_iter().filter_map(default).collect();
        let many = amount(&self.selected());
        let what = only.map(|only| format!("{only} of ")).unwrap_or_default();
        self.edit(|s, _, _| {
            for ((unit, attribute), value) in values {
                s.end_on(running, &unit, &attribute);
                s.enter((unit, attribute), value);
            }
            Ok(format!("{what}{many} home"))
        })
    }

    /// `sneak [SECONDS]`: let go of all that is set by hand on the selected units
    /// and cells. The light fades to what is under it.
    fn sneak(&mut self, time: Option<&str>) -> Result<String, String> {
        let us = time.map_or(Ok(SNEAK_US), seconds)?;
        let chosen = self.selected();
        if chosen.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let its = |(unit, name): &Key| {
            let (_, cell) = cells::plain(name);
            let of = |t: &Target| &t.unit == unit && t.cell.is_none_or(|c| cell == Some(c));
            chosen.iter().any(of)
        };
        let many = amount(&chosen);
        let before = self.revision;
        let reply = self.edit(|s, _, _| {
            if !s.own().keys().any(its) {
                return Ok(format!("nothing is set by hand on {many}"));
            }
            s.own_mut().retain(|key, _| !its(key));
            Ok(format!("{many} sneaking in {} s", us as f64 / 1e6))
        })?;
        // Without a change it would be the time of the next one.
        if self.revision != before {
            self.hands_us = Some(us);
        }
        Ok(reply)
    }

    /// Every value that the selected units and cells have, for `capture`.
    pub fn capture_keys(&self) -> Result<Vec<Key>, String> {
        let mut keys = BTreeSet::new();
        for Target { unit, cell } in self.selected() {
            let Some(profile) = self.kinds.profile(&unit) else {
                continue;
            };
            // A cell has only its own, a unit also those of its cells.
            let its = |name: &&str| {
                cell.is_none_or(|c| cells::split(name).is_some_and(|(_, of)| of == c))
            };
            let names = profile.names().filter(its);
            let all = names.map(|name| (unit.clone(), name.to_string()));
            keys.extend(all.filter(|key| self.kinds.takes(key)));
        }
        if keys.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        Ok(keys.into_iter().collect())
    }

    /// Set these values by hand, as one undo step.
    pub fn capture(&mut self, values: BTreeMap<Key, u16>) -> Result<String, String> {
        let many = amount(&self.selected());
        self.edit(|s, _, _| {
            for (key, value) in values {
                match s.own().get(&key) {
                    // It stays as it is, with the preset that it is from.
                    Some(entry) if entry.value == value => drop(s.touched.insert(key)),
                    _ => s.enter(key, value),
                }
            }
            Ok(format!("captured {many}"))
        })
    }

    fn selected(&self) -> Vec<Target> {
        let ids = self.selection.iter();
        ids.filter_map(|id| self.kinds.target(id)).collect()
    }

    /// Select the cells of the selected units one by one. Units without cells
    /// stay selected.
    fn select_cells(&mut self) -> Result<String, String> {
        let mut out: Vec<String> = Vec::new();
        for t in self.selected() {
            let all = self.cells(&t.unit);
            let ids = match t.cell {
                None if !all.is_empty() => {
                    let ids = all.iter().map(|&c| cells::id(&t.unit, Some(c)));
                    ids.collect()
                }
                cell => vec![cells::id(&t.unit, cell)],
            };
            for id in ids {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        if out.iter().all(|id| self.units.values().any(|u| u == id)) {
            return Err("the selected units have no cells".into());
        }
        self.choose(out, None);
        self.applied = None;
        Ok(format!("{} selected", amount(&self.selected())))
    }

    /// `sort x`, `sort y` or `sort z`: put the selection in the order of where
    /// the units hang, those without a place last. A cell hangs where its unit
    /// does. Equal places keep their order.
    fn sort(&mut self, axis: &str, down: bool) -> Result<String, String> {
        if self.selection.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let along = |id: &String| {
            let place = self.state.show.place(&self.kinds.target(id)?.unit)?;
            Some(match axis {
                "x" => place.x,
                "y" => place.y,
                _ => place.z,
            })
        };
        let mut sorted = self.selection.clone();
        // This sort keeps the order of what is equal, also with down.
        sorted.sort_by(|a, b| match (along(a), along(b)) {
            (Some(a), Some(b)) if down => b.total_cmp(&a),
            (Some(a), Some(b)) => a.total_cmp(&b),
            (a, b) => b.is_some().cmp(&a.is_some()),
        });
        self.selection = sorted;
        self.reference = None;
        let down = if down { " down" } else { "" };
        let many = amount(&self.selected());
        Ok(format!("{many} sorted by {axis}{down}"))
    }

    /// `spread` along an axis or from a point.
    fn spread_by(
        &mut self,
        running: &Running,
        only: Option<&str>,
        number: &str,
        by: By,
    ) -> Result<String, String> {
        let units = self.selected();
        // Over all selected units, so that pan and tilt of one stay together.
        let parts = self.by_place(&units, by)?;
        let said = match by {
            By::Along(axis) => format!(" along {axis}"),
            By::From([x, y, z]) => format!(" from {x} {y} {z}"),
        };
        let by = Some((&parts, said.as_str()));
        self.edit(|s, _, _| s.adjust(running, &units, "spread", only, number, by))
    }

    /// The part of a spread for each of these units by where it hangs. A cell
    /// hangs where its unit does. All must have a place.
    fn by_place(&self, units: &[Target], by: By) -> Result<BTreeMap<String, f64>, String> {
        let mut at = Vec::new();
        let mut without: Vec<String> = Vec::new();
        let mut seen = BTreeSet::new();
        for Target { unit, .. } in units {
            if !seen.insert(unit) {
                continue;
            }
            let Some(place) = self.state.show.place(unit) else {
                without.push(self.number(unit).unwrap_or_default());
                continue;
            };
            let value = match by {
                By::Along("x") => place.x,
                By::Along("y") => place.y,
                By::Along(_) => place.z,
                By::From([x, y, z]) => {
                    let [x, y, z] = [place.x - x, place.y - y, place.z - z];
                    (x * x + y * y + z * z).sqrt()
                }
            };
            at.push((unit.clone(), value));
        }
        match &without[..] {
            [] => Ok(parts(at)),
            [n] => Err(format!(
                "unit {n} has no place. Say first where it hangs, for example place {n} 0 0 6"
            )),
            [n, ..] => Err(format!(
                "units {} have no place. Say first where they hang, for example place {n} 0 0 6",
                without.join(", ")
            )),
        }
    }

    /// The effect that runs on this attribute of the first selected unit. If
    /// that is a `follow` and another selected unit has another effect, it is
    /// the first of those, so it is `follow` only if all of them are.
    pub fn effect_on(&self, running: &Running, attribute: &str) -> Option<Effect> {
        let units = &self.having(attribute, false);
        let value = |t: &Target, p| self.state.param(running, &t.unit, &t.name(attribute), p);
        // A library effect that is deleted moves nothing.
        let gone = |t: &Target| {
            value(t, Param::Form) == Some(Form::Library.code())
                && self
                    .library_effect(value(t, Param::Effect).unwrap_or(0))
                    .is_none()
        };
        let runs = |t: &Target| value(t, Param::Amount).is_some_and(|a| a > 0) && !gone(t);
        let follows = |t: &Target| value(t, Param::Form) == Some(Form::Follow.code());
        let first = units.first().filter(|t| runs(t))?;
        let cycling = || units.iter().find(|t| runs(t) && !follows(t));
        let of = match follows(first) {
            true => cycling().unwrap_or(first),
            false => first,
        };
        let get = |p| value(of, p);
        let part = |p| f64::from(get(p).unwrap_or(0)) * 100.0 / 65535.0;
        let amount = get(Param::Amount)?;
        let position = effects::is_position(attribute);
        let half = u16::MAX / 2 + 1;
        let form = Form::from_code(get(Param::Form).unwrap_or(0));
        let cycles = form != Form::Follow;
        // Of those that `size by` and `speed by` would change, or `follow`.
        let by = |p| {
            let alike = |t: &&Target| runs(t) && follows(t) != cycles;
            let mut all = units.iter().filter(alike);
            let own = get(p).unwrap_or(0);
            all.all(|t| value(t, p).unwrap_or(0) == own).then_some(own)
        };
        // The effect of the library that a unit plays.
        let made = |t: &Target| {
            (value(t, Param::Form) == Some(Form::Library.code()))
                .then(|| self.stored_effect(value(t, Param::Effect).unwrap_or(0)))
                .flatten()
        };
        // The master that the effect of the library goes by, if it has beats.
        let its = |t: &Target| match cycle_in(made(t)?, &t.name(attribute)) {
            library::Cycle::Beats { master, .. } => Some(master),
            library::Cycle::Time(_) => None,
        };
        let paced = |t: &&Target| {
            runs(t)
                && !follows(t)
                && (value(t, Param::Beats).is_some_and(|b| b > 0) || its(t).is_some())
        };
        let mut masters = units.iter().filter(paced);
        // None is that of the effect, or number 1.
        let on = |t: &Target| {
            let own = value(t, Param::Master).filter(|&m| m > 0);
            own.or_else(|| its(t)).unwrap_or(0).max(1)
        };
        let master = masters.next().map(|first| {
            let first = on(first);
            match masters.all(|t| on(t) == first) {
                true => first,
                false => 0,
            }
        });
        let library = (form == Form::Library).then(|| {
            let found = self.library_effect(get(Param::Effect).unwrap_or(0));
            found.map_or_else(String::new, |(_, about)| about.name.clone())
        });
        let own = library.is_none();
        let on_beat = get(Param::Beats).is_some_and(|b| b > 0)
            || made(of).is_some_and(|e| in_beats(e, &of.name(attribute)));
        let rate = (!own && !on_beat).then(|| f64::from(get(Param::Speed).unwrap_or(0)) / 100.0);
        Some(Effect {
            library,
            rate,
            master,
            of: of.clone(),
            name: match form {
                Form::Sine | Form::Cosine => "wave",
                Form::Ramp => "ramp",
                Form::Step if get(Param::Width) == Some(half) => "step",
                Form::Step => "chase",
                Form::Steps => "steps",
                Form::Follow => "follow",
                Form::Library => "library",
            },
            to: match (position, form) {
                // The movement, not the size.
                (true, Form::Follow) => {
                    let to = get(Param::To).unwrap_or(NO_OFFSET);
                    f64::from(effects::offset_of(to)) * 100.0 / 65535.0
                }
                // The size.
                (true, _) | (false, Form::Library) => f64::from(amount) * 100.0 / 65535.0,
                (false, _) => part(Param::To),
            },
            // The speed of a library effect is a rate.
            bpm: (cycles && own).then(|| f64::from(get(Param::Speed).unwrap_or(0)) / SPEED_UNIT),
            beats: get(Param::Beats)
                .filter(|&b| b > 0 && cycles)
                .map(|b| f64::from(b) / 100.0),
            spread: (cycles && own)
                .then(|| self.spread_of(running, attribute, units))
                .flatten(),
            size_by: by(Param::Sizeby),
            speed_by: by(Param::Speedby),
        })
    }

    fn stored_effect(&self, number: u16) -> Option<&library::Effect> {
        let mut all = self.state.show.effects.iter();
        let found = all.find(|(_, e)| e.holds.engine_number() == number);
        found.map(|(_, e)| e.holds.effect())
    }

    /// Resolve the same selective and shared layers as use, without changing
    /// the programmer. A preset can legitimately hit only part of a selection.
    pub(crate) fn pool_info(&self, id: &str, preset: &Preset) -> (BTreeSet<&'static str>, bool) {
        let show = &self.state.show;
        let sources = Sources::new(&self.kinds, &show.families, &show.variables);
        let layers = show.preset_shared(id);
        let taking = sources.of(preset, layers);
        let mut names: BTreeSet<_> = preset.keys().collect();
        if let Some(layers) = layers {
            for shared in layers
                .types
                .values()
                .chain(layers.families.values())
                .chain([&layers.universal])
            {
                names.extend(shared.keys());
            }
        }
        let groups = names
            .iter()
            .map(|name| {
                let plain = effects::split(name).map_or(name.as_str(), |(a, _)| a);
                cues::group_of(&cells::plain(plain).0)
            })
            .collect();
        let fits = names.iter().any(|name| {
            self.kinds
                .having(&self.selection, name)
                .iter()
                .any(|t| taking.value(&t.key(name)).is_some())
        });
        (groups, fits)
    }

    /// The selection-only library light cannot describe effects on other fixtures.
    pub(crate) fn pool_effects(
        &self,
        running: &Running,
    ) -> BTreeMap<u16, BTreeSet<(String, String, u16)>> {
        let mut found = BTreeMap::<u16, BTreeSet<_>>::new();
        if self.state.show.effects.is_empty() {
            return found;
        }
        for (unit, key) in running.keys().chain(self.state.own().keys()) {
            let Some((name, Param::Effect)) = effects::split(key) else {
                continue;
            };
            if self.state.plays_library(running, unit, name) {
                let param = |p| self.state.param(running, unit, name, p).unwrap_or_default();
                if let Some(number) = self.number(unit) {
                    found.entry(param(Param::Effect)).or_default().insert((
                        number,
                        cells::plain(name).0.to_string(),
                        param(Param::Speed),
                    ));
                }
            }
        }
        found
    }

    /// See [`LibraryOn`].
    pub fn library_on(&self, running: &Running) -> LibraryOn {
        let mut found = LibraryOn::default();
        if self.state.show.effects.is_empty() {
            return found;
        }
        let mut all: Option<BTreeSet<u16>> = None;
        let mut on_beat = false;
        for id in &self.selection {
            let mut here = BTreeSet::new();
            for attribute in &self.attributes {
                for t in self.kinds.having(std::slice::from_ref(id), attribute) {
                    let (unit, name) = t.key(attribute);
                    let get = |p| self.state.param(running, &unit, &name, p).unwrap_or(0);
                    if !self.state.plays_library(running, &unit, &name) {
                        continue;
                    }
                    let Some(effect) = self.stored_effect(get(Param::Effect)) else {
                        continue;
                    };
                    here.insert(get(Param::Effect));
                    on_beat |= get(Param::Beats) > 0 || in_beats(effect, &name);
                    let size = f64::from(get(Param::Amount)) * 100.0 / 65535.0;
                    let rate = f64::from(get(Param::Speed)) / 100.0;
                    found.first.get_or_insert((size, Some(rate)));
                }
            }
            match &mut all {
                Some(all) => all.retain(|n| here.contains(n)),
                None => all = Some(here),
            }
        }
        found.all = all.unwrap_or_default();
        if let (true, Some((_, rate))) = (on_beat, &mut found.first) {
            *rate = None;
        }
        found
    }

    /// The id and names of the library effect with this engine number.
    pub(crate) fn library_effect(&self, number: u16) -> Option<(&String, &About)> {
        let mut all = self.state.show.effects.iter();
        let found = all.find(|(_, e)| e.holds.engine_number() == number);
        found.map(|(id, e)| (id, &e.about))
    }

    /// The percent that these are spread by, told from where each starts: as
    /// plain `spread` does it, else along x, y or z. A spread from a point
    /// that is not like one of those cannot be told.
    fn spread_of(&self, running: &Running, attribute: &str, units: &[Target]) -> Option<f64> {
        let get = |t: &Target, p| {
            let name = t.name(attribute);
            self.state.param(running, &t.unit, &name, p)
        };
        let on: Vec<(&Target, u16)> = units
            .iter()
            .filter(|t| get(t, Param::Amount).is_some_and(|a| a > 0))
            .map(|t| (t, get(t, Param::Phase).unwrap_or(0)))
            .collect();
        let n = on.len();
        if n < 2 {
            return Some(0.0);
        }
        // Phases are rounded, and so is what is worked out from one of them.
        let near = |a: u16, b: u16, by: usize| {
            let apart = a.wrapping_sub(b);
            usize::from(apart.min(apart.wrapping_neg())) <= by
        };
        let turn = |i: usize| f64::from(on[i].1) / 65536.0;
        let plain = (turn(0) - turn(1)).rem_euclid(1.0) * n as f64 * 100.0;
        let fits = |(i, &(_, at)): (usize, &(&Target, u16))| near(at, phase(i, n, plain), i + 1);
        if on.iter().enumerate().all(fits) {
            return Some(plain);
        }
        let selected = self.selected();
        let mut found: Option<f64> = None;
        for axis in ["x", "y", "z"] {
            // All selected units, as the spread itself takes them.
            let Ok(parts) = self.by_place(&selected, By::Along(axis)) else {
                continue;
            };
            let part = |t: &Target| parts.get(&t.unit).copied().unwrap_or(0.0);
            // The one furthest behind tells it best.
            let &(last, at) = on.iter().max_by(|a, b| part(a.0).total_cmp(&part(b.0)))?;
            let far = part(last);
            if far == 0.0 {
                continue;
            }
            let behind = f64::from(at.wrapping_neg()) / 65536.0;
            // The smallest that fits, as whole cycles more look the same.
            let percent = (0..=10)
                .map(|cycles| (behind + f64::from(cycles)) / far * 100.0)
                .map(|p| (p * 100.0).round() / 100.0)
                .take_while(|&p| p <= 1000.0)
                .find(|p| {
                    on.iter()
                        .all(|&(t, at)| near(at, starts(p / 100.0 * part(t)), 2))
                });
            let Some(percent) = percent else {
                continue;
            };
            // Two axes that say different things do not tell.
            if found.is_some_and(|other| (other - percent).abs() > 0.05) {
                return None;
            }
            found = Some(percent);
        }
        found
    }

    /// Apply a change to a copy, and keep it with an undo step if it worked.
    fn edit(
        &mut self,
        change: impl FnOnce(&mut State, &[String], &[String]) -> Result<String, String>,
    ) -> Result<String, String> {
        let mut new = self.state.clone();
        let units: Vec<String> = self.units.values().cloned().collect();
        let reply = change(&mut new, &self.selection, &units)?;
        // The state is a copy, and the caller takes what it needs of it.
        if self.scratch {
            self.state = new;
            return Ok(reply);
        }
        if let Some(group) = &self.reference {
            let same_recipes = new.hands.0.get(&new.hand).map(|h| &h.recipes)
                == self.state.hands.0.get(&self.state.hand).map(|h| &h.recipes);
            if !new.touched.is_empty() && new.hand == self.state.hand && same_recipes {
                new.capture_reference(group, &self.state, &self.kinds, &self.made.what)?;
            }
        }

        let undoing = self.made.takes.is_some();
        let removed = new.show.patch == self.state.show.patch
            && new.forget_removed_recipes(&self.state, &self.kinds, undoing)?;

        // Undo can bring back references, or values of one, as they were cached
        // before a preset or a group changed.
        let relinked = undoing && new.relinked(&self.state);

        // A fixed value written into a cue must take priority now, not only the
        // next time a group happens to be remapped.
        if (removed
            || relinked
            || new.show.lists != self.state.show.lists
            || new.show.places != self.state.show.places)
            && new.show.patch == self.state.show.patch
        {
            new.rebuild_recipes(&self.kinds)?;
        }

        // The first that a user sets after their show was opened shows.
        if self.desk_hand.is_some() {
            new.wake(&self.state);
        }
        let mut things = Vec::new();
        if new != self.state {
            self.check_calendar(&self.state.show, &new.show)?;
            self.check_sources(&self.state.show, &new.show)?;
            if let Err(what) = self.check_limits(&self.state, &new) {
                return Err(self.deny(&what));
            }
            // Programmers are moved often, and have no locks.
            if new.show != self.state.show {
                things = locks::changed(&self.state.show, &new.show);
                self.free(&things, &new.show)?;
            }
        }
        self.check_delegations(&self.state, &new)?;
        self.touched.append(&mut new.touched);
        if new != self.state || self.keep_empty {
            self.settle_others();
            let change = HandChange::between(&self.state, &new);
            let place = self.place();
            let old = std::mem::replace(&mut self.state, new);
            self.move_hand_place(old.hand, place);
            if old.show.patch != self.state.show.patch {
                self.patched();
            }
            let changed = old.show != self.state.show;
            let who = Person::of(&self.made);
            if !self.in_calendar {
                self.locks.take(&who, things, &self.state.show);
            }
            let what = self.made.what.clone();
            let returned = self.on_behalf.is_some();
            let mut made = self.on_behalf.take().unwrap_or(self.made.clone());
            made.at = history::now();
            made.shorten();
            // From the time, so that one that is forgotten is not given again.
            made.id = made.at.max(self.last_id.saturating_add(1));
            // Each call of a program is a step of its own, or its task.
            made.movement = self.gesture.filter(|g| g >> 62 != 1);
            let gesture = self.gesture;
            // A designer can return the values of two users in one movement.
            let same = |p: &&mut Past| {
                p.open && gesture.is_some() && p.gesture == gesture && same_person(&p.made, &made)
            };
            match self.undo.last_mut().filter(same) {
                Some(past) => {
                    let begun = past.show;
                    if past.made.what != what {
                        past.made.also(&what);
                    }
                    past.show |= changed;
                    past.change.then(change);
                    match self.log.0.last_mut() {
                        Some(last) if begun => *last = past.made.clone(),
                        _ if changed => self.log.put(past.made.clone()),
                        _ => {}
                    }
                }
                None => {
                    if changed {
                        self.log.put(made.clone());
                    }
                    self.last_id = made.id;
                    self.steps += 1;
                    self.undo.push(Past {
                        state: Arc::new(old),
                        made,
                        show: changed,
                        change,
                        by: None,
                        num: self.steps,
                        gesture: self.gesture,
                        open: true,
                        returned,
                    });
                }
            }
            self.forget_oldest();
            self.redo.clear();
            self.newer.clear();
            self.revision += 1;
        }
        if let Some(group) = &self.reference {
            if let Some(g) = self.state.show.groups.get(group) {
                self.selection.clone_from(&g.holds);
            }
        }
        Ok(reply)
    }

    /// At most [`MAX_UNDO`] steps of work are kept. All pieces of a movement
    /// that others interrupt are one, and a step that takes others back is no
    /// work of its own, so neither pushes anything out. There is also a limit on
    /// all of them.
    fn forget_oldest(&mut self) {
        loop {
            let older = self.older.iter().map(|s| &s.made);
            let all = older.chain(self.undo.iter().map(|p| &p.made));
            let mut movements = BTreeSet::new();
            let work =
                all.filter(|m| m.takes.is_none() && m.movement.is_none_or(|g| movements.insert(g)));
            let work = work.count();
            if work <= MAX_UNDO && self.older.len() + self.undo.len() <= MAX_PIECES {
                return;
            }
            match self.older.is_empty() {
                true => drop(self.undo.remove(0)),
                false => drop(self.older.remove(0)),
            }
        }
    }

    /// `patch 25 thru 30 TYPE 4.1`. Without a type, units that exist move.
    fn repatch(&mut self, args: &[&str]) -> Result<String, String> {
        let usage = "for example patch 25 thru 30 generic-rgb 4.1, where 4 is the universe";
        let (from, to, rest) = range(args)?;
        let place = |word: &&str| -> Option<(u64, u64)> {
            let (universe, address) = word.split_once('.')?;
            Some((universe.parse().ok()?, address.parse().ok()?))
        };
        let (kind, at) = match rest {
            [first, ..] if place(first).is_some() => (None, rest),
            [kind, at @ ..] if !at.is_empty() => (Some(self.kind(kind)?), at),
            _ => return Err(usage.into()),
        };
        let first: Option<Vec<_>> = at.iter().map(place).collect();
        let first = first.ok_or(usage)?;
        let mut units = self.patch().clone();
        // Each part of the next unit comes after the same part of this one.
        let mut next = first.clone();
        let mut last = first.clone();
        for number in from..=to {
            let old = units.get(&number);
            let kind = kind.clone().or(old.map(|u| u.kind.clone()));
            let kind = kind.ok_or(format!("unit {number} is new, so give a type. {usage}"))?;
            let profile = self.types.get(&kind).ok_or("the type is gone")?;
            let parts = profile.parts();
            if parts.len() != first.len() {
                return Err(match parts.len() {
                    1 => format!("{kind} has one start address, so give only one"),
                    n => format!(
                        "{kind} has {n} start addresses, with {}. Give all of them, for example patch {from} {kind} 4.1 5.1",
                        profile.size()
                    ),
                });
            }
            for ((universe, address), channels) in next.iter_mut().zip(parts) {
                if number > from && *address > lumora_engine::patch::UNIVERSE_SIZE + 1 - channels {
                    (*universe, *address) = (universe.saturating_add(1), 1);
                }
            }
            let fixture = old.map(|u| u.fixture.clone()).unwrap_or_else(|| {
                let mut id = format!("unit-{number}");
                while units.values().any(|u| u.fixture == id) {
                    id.push('x');
                }
                id
            });
            last.clone_from(&next);
            for ((_, address), channels) in next.iter_mut().zip(parts) {
                *address = address.saturating_add(*channels);
            }
            let unit = Unit {
                fixture,
                kind,
                universe: last[0].0,
                address: last[0].1,
                more: last[1..].to_vec(),
            };
            units.insert(number, unit);
        }
        let gone = self.set_patch(units)?;
        let what = match kind {
            Some(kind) => format!(" as {kind}"),
            None => " again".into(),
        };
        let place = match from == to {
            true => format!("unit {from} is patched{what} at {}", places(first)),
            false => format!(
                "units {from} to {to} are patched{what} from {}, the last one at {}",
                places(first),
                places(last)
            ),
        };
        Ok(place + &gone)
    }

    fn unpatch(&mut self, args: &[&str]) -> Result<String, String> {
        let (from, to, rest) = range(args)?;
        if !rest.is_empty() {
            return Err("for example unpatch 25 thru 30".into());
        }
        let mut units = self.patch().clone();
        let before = units.len();
        units.retain(|n, _| !(from..=to).contains(n));
        let count = before - units.len();
        if count == 0 {
            return Err("there are no such units".into());
        }
        let gone = self.set_patch(units)?;
        Ok(format!("{count} units removed{gone}"))
    }

    /// `place UNITS X Y Z` says where units hang, and `turn UNITS RX RY RZ` how
    /// they are turned. Each of the three can be `FIRST thru LAST`.
    fn hang_up(&mut self, word: &str, args: &[&str]) -> Result<String, String> {
        let turn = word == "turn";
        let most = if turn {
            show::FULL_TURN
        } else {
            show::FARTHEST_M
        };
        // From the end, as the units can be numbers too.
        let mut rest = args;
        let mut spreads = [(0.0, 0.0); 3];
        for spread in spreads.iter_mut().rev() {
            let (before, first, last) = match rest {
                [before @ .., first, "thru", last] => (before, first, last),
                [before @ .., one] => (before, one, one),
                [] => return Err(actions::wrong_use(word)),
            };
            *spread = (between(first, -most, most)?, between(last, -most, most)?);
            rest = before;
        }
        let Some(before) = rest.last() else {
            return Err(actions::wrong_use(word));
        };
        // Such as `1 thru 4, 6 0 6`: one of the three was forgotten.
        if before.ends_with([',', '+']) {
            return Err(format!(
                "the units end in {before}, so a unit or one of the three numbers is missing"
            ));
        }
        let ids = self.whole_units(rest, PLACE_EXAMPLE)?;
        let end = ids.len() - 1;
        let steps = end.max(1) as f64;
        let mut places = Vec::new();
        for (i, id) in ids.into_iter().enumerate() {
            let [x, y, z] = spreads.map(|(a, b)| match i > 0 && i == end {
                // Exactly, so that rounding cannot put it past what is allowed.
                true => b,
                false => a + (b - a) * i as f64 / steps,
            });
            let old = self.state.show.place(&id);
            let place = if turn {
                let Some(old) = old else {
                    let n = self.number(&id).unwrap_or_default();
                    return Err(format!(
                        "unit {n} has no place. Say first where it hangs, for example place {n} 0 0 6"
                    ));
                };
                show::Place {
                    rx: x,
                    ry: y,
                    rz: z,
                    ..old
                }
            } else {
                show::Place {
                    x,
                    y,
                    z,
                    ..old.unwrap_or_default()
                }
            };
            places.push((id, place));
        }
        let done = if turn { "turned" } else { "placed" };
        let reply = format!("{} units {done}", places.len());
        self.edit(|s, _, _| {
            for (id, place) in places {
                s.show.set_place(&id, Some(place))?;
            }
            Ok(reply)
        })
    }

    /// Hang each unit whose number is in an MVR file where the file says, as one
    /// undo step. Gives what was done, and notes about what was not. A number
    /// that is in the file more than once says nothing about its unit.
    pub fn places_from(
        &mut self,
        fixtures: &[mvr::Fixture],
    ) -> Result<(String, Vec<String>), String> {
        let mut numbers: BTreeMap<u32, Vec<show::Place>> = BTreeMap::new();
        let mut nameless = Vec::new();
        for fixture in fixtures {
            match fixture.number {
                Some(n) => numbers.entry(n).or_default().push(fixture.place),
                None => nameless.push(fixture.name.as_str()),
            }
        }
        let (mut places, mut unpatched, mut twice) = (Vec::new(), Vec::new(), Vec::new());
        for (number, found) in numbers {
            match (&found[..], self.units.get(&u64::from(number))) {
                ([place], Some(id)) => places.push((id.clone(), *place)),
                ([_], None) => unpatched.push(number),
                _ => twice.push(number),
            }
        }
        let reply = match places.len() {
            0 => "No unit got a place".to_string(),
            1 => "1 unit got a place".to_string(),
            n => format!("{n} units got a place"),
        };
        let mut notes = Vec::new();
        if fixtures.is_empty() {
            notes.push("The file has no fixtures".to_string());
        }
        if !unpatched.is_empty() {
            notes.push(format!("Not patched: {}", number_list(&unpatched)));
        }
        if !twice.is_empty() {
            let twice = number_list(&twice);
            notes.push(format!("In the file more than once, so not used: {twice}"));
        }
        if !nameless.is_empty() {
            notes.push(format!("Without a number: {}", name_list(&nameless)));
        }
        let before = self.revision;
        let reply = self.edit(|s, _, _| {
            for (id, place) in places {
                s.show.set_place(&id, Some(place))?;
            }
            Ok(reply)
        })?;
        // Not a command, so it is not recorded. But it is a new step, after
        // which what Undo took back cannot come again.
        if let Some(recording) = self.recording.as_mut().filter(|_| self.revision != before) {
            recording.forget_undone();
        }
        Ok((reply, notes))
    }

    /// `place UNITS off`
    fn unhang(&mut self, words: &[&str]) -> Result<String, String> {
        let ids = self.whole_units(words, PLACE_EXAMPLE)?;
        self.edit(|s, _, _| {
            for id in &ids {
                s.show.set_place(id, None)?;
            }
            Ok(format!("{} units have no place now", ids.len()))
        })
    }

    /// The ids of the units that these words stand for, in their order. A cell
    /// hangs where its unit does.
    fn whole_units(&self, words: &[&str], example: &str) -> Result<Vec<String>, String> {
        let found = self.find_units(&words.join(" "))?;
        let mut seen = BTreeSet::new();
        let units = found.iter().filter_map(|id| self.kinds.target(id));
        let units: Vec<String> = units
            .map(|t| t.unit)
            .filter(|unit| seen.insert(unit.clone()))
            .collect();
        match units.is_empty() {
            true => Err(format!("which units? For example {example}")),
            false => Ok(units),
        }
    }

    /// `aim UNITS at X Y Z` puts the pan and tilt in the programmer that point
    /// each unit at this point, and `aim UNITS at target NAME` at the point that
    /// the target has now. Of the ways to do that, it takes the one nearest to
    /// what `now` says the unit is doing.
    pub fn aim_at(
        &mut self,
        rest: &str,
        now: impl Fn(&Key) -> Option<u16>,
    ) -> Result<String, String> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let (words, at) = match at_target(&self.state.show.targets, &args) {
            Some(found) => {
                let (words, id) = found?;
                let kept = self.state.show.targets.get(&id);
                (words, Ok(kept.ok_or("the target is gone")?.holds))
            }
            None => match &args[..] {
                [words @ .., "at", x, y, z] if !words.is_empty() => (words, Err([*x, *y, *z])),
                _ => return Err(actions::wrong_use("aim")),
            },
        };
        // Such as `1 thru 4, at 0 0 0`: a unit was forgotten.
        if let Some(before) = words.last().filter(|w| w.ends_with([',', '+'])) {
            return Err(format!("the units end in {before}, so a unit is missing"));
        }
        let target = match at {
            Ok(kept) => [kept.x, kept.y, kept.z],
            Err(words) => point(words)?,
        };
        let ids = self.whole_units(words, "aim 1 thru 4 at 0 2 0")?;
        let mut values: Vec<(Key, u16)> = Vec::new();
        let mut aimed = 0;
        // The numbers of the units that are left, by why.
        let mut left: [(Vec<String>, &str, &str); 3] = [
            (Vec::new(), "has no place", "have no place"),
            (
                Vec::new(),
                "has no pan and tilt in degrees",
                "have no pan and tilt in degrees",
            ),
            (Vec::new(), "cannot reach it", "cannot reach it"),
        ];
        for unit in ids {
            let number = self.number(&unit).unwrap_or_default();
            let profile = self.kinds.profile(&unit);
            let axis = |name: &str| {
                let profile = profile?;
                let travel = Travel::new(profile.physical(name)?)?;
                let key = (unit.clone(), name.to_string());
                let angle = travel.angle(now(&key)?);
                Some((key, travel, angle))
            };
            let (Some(pan), Some(tilt)) = (axis("pan"), axis("tilt")) else {
                left[1].0.push(number);
                continue;
            };
            let Some(place) = self.state.show.place(&unit) else {
                left[0].0.push(number);
                continue;
            };
            let lamp = Lamp {
                position: [place.x, place.y, place.z],
                rx: place.rx,
                ry: place.ry,
                rz: place.rz,
            };
            let current = Angles {
                pan: pan.2,
                tilt: tilt.2,
            };
            let levels = aim(&lamp, target, current, pan.1, tilt.1)
                .and_then(|a| Some((pan.1.level(a.pan)?, tilt.1.level(a.tilt)?)));
            let Some(levels) = levels else {
                left[2].0.push(number);
                continue;
            };
            values.extend([(pan.0, levels.0), (tilt.0, levels.1)]);
            aimed += 1;
        }
        let mut reply = match aimed {
            1 => "1 unit aimed".to_string(),
            n => format!("{n} units aimed"),
        };
        let left = left
            .iter()
            .filter_map(|(numbers, one, many)| match &numbers[..] {
                [] => None,
                [number] => Some(format!("unit {number} {one}")),
                numbers => Some(format!("units {} {many}", numbers.join(", "))),
            });
        let left: Vec<String> = left.collect();
        if !left.is_empty() {
            reply += &format!(". Left unchanged: {}", left.join("; "));
        }
        self.edit(|s, _, _| {
            for (key, value) in values {
                s.enter(key, value);
            }
            Ok(reply)
        })
    }

    /// `select floor X Y RADIUS` selects the units whose beam meets the floor
    /// within RADIUS metres of the point, in unit order. `now` is what is sent;
    /// what it does not have is at the default of the type.
    pub fn select_floor(
        &mut self,
        rest: &str,
        now: impl Fn(&str, &str) -> Option<u16>,
    ) -> Result<String, String> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let ["floor", x, y, radius] = args[..] else {
            return Err(actions::wrong_use("select"));
        };
        let [x, y, _] = point([x, y, "0"])?;
        let radius = decimal(radius, show::FARTHEST_M)?;
        let within = |unit: &&String| {
            let spot = self.floor_spot(unit, &now);
            spot.is_some_and(|[a, b, _]| (a - x).hypot(b - y) <= radius)
        };
        let found = self.units.values().filter(within);
        let found = found.cloned().collect();
        self.choose(found, None);
        self.applied = None;
        Ok(match self.selection.is_empty() {
            true => "no units selected".into(),
            false => format!("{} selected", amount(&self.selected())),
        })
    }

    /// Where the beam of a unit comes down on the floor. `None` if it has no
    /// place, it is not known where it points, or the beam does not go down.
    fn floor_spot(&self, unit: &str, now: impl Fn(&str, &str) -> Option<u16>) -> Option<[f64; 3]> {
        let (lamp, angles) = self.pose(unit, now)?;
        // From under the floor, a beam could only meet it going up.
        if lamp.position[2] < 0.0 {
            return None;
        }
        floor(&lamp, angles?)
    }

    /// The way the beam of a unit goes, for the control page. A unit without pan
    /// and tilt in degrees has the direction of the lamp itself. `None` if it has
    /// no place. Rounded, without -0, so that it only changes when the beam does.
    pub fn beam(&self, unit: &str, now: impl Fn(&str, &str) -> Option<u16>) -> Option<[f64; 3]> {
        let (lamp, angles) = self.pose(unit, now)?;
        let beam = direction(&lamp, angles.unwrap_or_default())?;
        Some(beam.map(|v| (v * 1e4).round() / 1e4 + 0.0))
    }

    /// How a unit hangs, and its pan and tilt by `now`, at the default of the
    /// type where `now` has nothing. `None` if it has no place. The angles are
    /// `None` if it has pan or tilt that is not in degrees.
    fn pose(
        &self,
        unit: &str,
        now: impl Fn(&str, &str) -> Option<u16>,
    ) -> Option<(Lamp, Option<Angles>)> {
        let place = self.state.show.place(unit)?;
        let profile = self.kinds.profile(unit)?;
        // A unit that cannot turn this way is in the middle.
        let angle = |axis: &str| {
            // The start is looked at first, as this is asked for every unit of
            // each state and `plain` makes a new string.
            let is_axis = |name: &str| name.starts_with(axis) && cells::plain(name).0 == axis;
            if !profile.names().any(is_axis) {
                return Some(0.0);
            }
            let travel = Travel::new(profile.physical(axis)?)?;
            let default = || u16::try_from(profile.default(axis)?).ok();
            Some(travel.angle(now(unit, axis).or_else(default)?))
        };
        let angles = angle("pan")
            .zip(angle("tilt"))
            .map(|(pan, tilt)| Angles { pan, tilt });
        let lamp = Lamp {
            position: [place.x, place.y, place.z],
            rx: place.rx,
            ry: place.ry,
            rz: place.rz,
        };
        Some((lamp, angles))
    }

    /// `output 1 thru 4 artnet 10.0.0.5`
    fn output(&mut self, args: &[&str]) -> Result<String, String> {
        let words: Vec<String> = args.iter().map(|w| w.to_lowercase()).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        // For all, a number for the first one is that of universe 1.
        let (which, rest) = match words[..] {
            ["all", ..] => (None, &words[1..]),
            _ => {
                let (from, to, rest) = range(&words).map_err(|e| e.replace("unit", "universe"))?;
                if to > rig::MAX_UNIVERSE {
                    return Err(format!("universes go from 1 to {}", rig::MAX_UNIVERSE));
                }
                (Some(from as i64..=to as i64), rest)
            }
        };
        let from = which.as_ref().map_or(1, |w| *w.start());
        let mut outputs = self.state.show.outputs.clone();
        match (rest, which) {
            (["default"], None) => outputs = Routes::default(),
            (["default"], Some(which)) => outputs.own.retain(|u, _| !which.contains(u)),
            (["add", words @ ..], which) => {
                let route = route(words, from)?;
                match which {
                    None => {
                        outputs.all.push(route);
                        outputs.own.values_mut().for_each(|own| own.push(route));
                    }
                    Some(which) => {
                        for universe in which {
                            let mut own = outputs.of(universe).to_vec();
                            own.push(route);
                            outputs.own.insert(universe, own);
                        }
                    }
                }
            }
            (words, which) => {
                let to = match words {
                    ["off"] => vec![],
                    words => vec![route(words, from)?],
                };
                match which {
                    None => {
                        outputs.all = to;
                        outputs.own.clear();
                    }
                    Some(which) => outputs.own.extend(which.map(|u| (u, to.clone()))),
                }
            }
        }
        check_outputs(&outputs, self.patch())?;
        self.edit(|s, _, _| {
            s.show.outputs = outputs.clone();
            Ok(String::new())
        })?;
        Ok(self.output_list())
    }

    /// Where the universes go, one line for those that go together.
    pub fn output_list(&self) -> String {
        let outputs = &self.state.show.outputs;
        let line = |(from, to, places): (i64, i64, Vec<String>)| {
            let which = match from == to {
                true => format!("universe {from}"),
                false => format!("universes {from} to {to}"),
            };
            let places = match places.is_empty() {
                true => "not sent".into(),
                false => places.join(" and "),
            };
            format!("{which}: {places}")
        };
        let lines = outputs.describe(&universes(self.patch())).into_iter();
        let lines: Vec<String> = lines.map(line).collect();
        match lines.is_empty() {
            true => "no universes yet, patch some units first".into(),
            false => lines.join("\n"),
        }
    }

    /// Change the patch and forget what it has no place for.
    fn set_patch(&mut self, units: Units) -> Result<String, String> {
        rig::check(&units, &self.types)?;
        check_outputs(&self.state.show.outputs, &units)?;
        let kinds = Kinds::new(&units, &self.types);
        let ids: BTreeSet<&String> = units.values().map(|u| &u.fixture).collect();
        let removed: Vec<String> = self
            .units
            .values()
            .filter(|id| !ids.contains(id))
            .cloned()
            .collect();
        self.edit(|s, _, _| {
            let fits = |key: &Key| kinds.takes(key);
            for hand in s.hands.0.values_mut() {
                s.show.fit(hand, fits);
            }
            let lists = s.show.lists.values_mut();
            let gone: usize = lists.map(|l| l.cues.retain(fits)).sum();
            s.show.remove_units(&removed);
            s.show.patch = Some(units.clone());
            s.follow_layers(&kinds, &s.show.families.clone());
            s.rebuild_recipes(&kinds)?;
            Ok(match gone {
                0 => String::new(),
                n => format!(". {n} values are gone from the cues, undo brings them back"),
            })
        })
    }

    fn is_attribute(&self, what: &str) -> bool {
        effects::split(what).is_none()
            && cells::split(what).is_none()
            && self.types.values().any(|p| rig::reaches(p, what))
    }

    /// Whether a part of a cue can have times of its own by this name.
    fn check_part(&self, what: &str) -> Result<(), String> {
        let known = self.is_attribute(what);
        match known || GROUPS.contains(&what) {
            true => Ok(()),
            false => Err(format!(
                "no {what} in the lamps. Use {} or an attribute",
                GROUPS.join(", ")
            )),
        }
    }

    /// What a master does and to which parts.
    fn holding(&self, words: &[&str]) -> Result<(Does, Option<BTreeSet<String>>), String> {
        let (does, words) = match words {
            ["effects", rest @ ..] => (Does::Effects, rest),
            ["speed", rest @ ..] => (Does::Speed, rest),
            ["lists"] => return Ok((Does::Lists, None)),
            ["rate"] => return Ok((Does::Rate, None)),
            ["lists" | "rate", ..] => return Err("lists and rate take nothing after them".into()),
            words => (Does::Values, words),
        };
        if words.is_empty() || words == ["all"] {
            return Ok((does, None));
        }
        let parts = words.iter().map(|w| self.part(w));
        Ok((does, Some(parts.collect::<Result<_, _>>()?)))
    }

    /// Units, a group, a tag or a cue list, for a master.
    fn scope(&mut self, kind: &str, which: &str) -> Result<BTreeSet<Scope>, String> {
        let one = |scope| Ok(BTreeSet::from([scope]));
        match kind {
            "group" => one(Scope::Group(self.state.show.groups.find(which)?)),
            "list" => one(Scope::List(self.state.find_list(which)?)),
            "tag" => one(Scope::Tag(objects::tag_name(which)?)),
            "unit" => {
                let kept = self.selection.clone();
                let done = self.select(which);
                let units = std::mem::replace(&mut self.selection, kept);
                done?;
                Ok(units.into_iter().map(Scope::Unit).collect())
            }
            _ => Err("it takes unit, group, tag or list".into()),
        }
    }

    fn master_lines(&self) -> String {
        let show = &self.state.show;
        let line = |(id, m): (&String, &objects::Object<Hold>)| {
            let mut out = format!("{} {}: {}", m.about.number, m.about.name, m.holds.what());
            if let Some(over) = &m.holds.over {
                out += &format!(", for {}", self.state.scope_text(over));
            }
            let over = m.holds.under.as_ref().filter(|o| *o != id);
            if let Some(over) = over.and_then(|o| show.masters.get(o)) {
                out += &format!(", under {}", over.about.name);
            }
            out
        };
        let mut lines: Vec<String> = show.masters.iter().map(line).collect();
        for (from, all) in [
            ("grand", &show.exempt.grand),
            ("blackout", &show.exempt.blackout),
        ] {
            if !all.is_empty() {
                let which = self.state.scope_text(all);
                lines.push(format!("{} leaves {which} alone", exempt_from(from)));
            }
        }
        match lines.is_empty() {
            true => "no masters but the grand master. Make one with submaster NAME".into(),
            false => lines.join("\n"),
        }
    }

    /// An attribute, or a group of them.
    fn part(&self, word: &str) -> Result<String, String> {
        let part = word.to_lowercase();
        if !self.state.show.features.contains_key(&part) {
            self.check_part(&part)?;
        }
        Ok(part)
    }

    /// The attributes for a feature group, if it can be called that.
    fn check_feature(&self, name: &str, words: &[&str]) -> Result<BTreeSet<String>, String> {
        check_word(name)?;
        if self.check_part(name).is_ok() {
            return Err(format!("{name} is the name of something else"));
        }
        let mut has = BTreeSet::new();
        for word in words {
            let word = word.to_lowercase();
            if !self.is_attribute(&word) {
                return Err(format!("no attribute {word}, see attributes"));
            }
            has.insert(word);
        }
        Ok(has)
    }

    /// The name of a type. `generic-` may be left out.
    fn kind(&self, word: &str) -> Result<String, String> {
        let word = word.to_lowercase();
        let known = |name: &String| self.types.contains_key(name);
        let names = [word.clone(), format!("generic-{word}")];
        names
            .into_iter()
            .find(known)
            .ok_or_else(|| format!("no type {word}. These exist:\n{}", self.type_list()))
    }

    fn type_list(&self) -> String {
        let line = |(name, p): (&String, &Profile)| format!("{name}: {}, {}", p.label(), p.size());
        self.types.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    /// The family of a type, by its name. See [`families::of`].
    pub fn family(&self, kind: &str) -> Option<&str> {
        families::of(&self.state.show.families, kind, self.types.get(kind))
    }

    /// The family of a unit, by id.
    pub fn family_of(&self, unit: &str) -> Option<&str> {
        self.family(self.kinds.of.get(unit)?)
    }

    /// `family TYPE NAME` or `family TYPE off`. Both can have spaces, so the type
    /// is as many of the first words as name one.
    fn set_family(&mut self, args: &[&str]) -> Result<String, String> {
        let said = &self.state.show.families;
        let named = |end: usize| {
            let word = args[..end].join(" ");
            if self.types.contains_key(&word) {
                return Some((end, word));
            }
            // One that the show says something about can be gone by now.
            let gone = || Some(word.to_lowercase()).filter(|w| said.contains_key(w));
            let found = self.kind(&word).ok().or_else(gone);
            found.map(|kind| (end, kind))
        };
        let found = (1..args.len()).rev().find_map(named);
        let Some((end, kind)) = found else {
            return Err(self.kind(args[0]).err().unwrap_or_else(|| {
                format!("give a family or off after the type {}", args.join(" "))
            }));
        };
        let family = match &args[end..] {
            [word] if word.eq_ignore_ascii_case("off") => None,
            words => Some(families::name(said, &kind, &words.join(" "))?),
        };
        let kinds = self.kinds.clone();
        self.edit(|s, _, _| {
            let before = s.show.families.clone();
            s.show.families.insert(kind.clone(), family.clone());
            s.follow_layers(&kinds, &before);
            s.rebuild_recipes(&kinds)?;
            Ok(match &family {
                Some(family) => format!("{kind} is in family {family}"),
                None => format!("{kind} is in no family"),
            })
        })
    }

    /// Also those that are not among the types now, so that nothing is hidden.
    fn family_lines(&self) -> String {
        let said = self.state.show.families.keys();
        let names: BTreeSet<&String> = self.types.keys().chain(said).collect();
        let line = |name: &String| {
            let family = self.family(name)?;
            let gone = match self.types.contains_key(name) {
                true => "",
                false => " (no such type now)",
            };
            Some(format!("{name}: {family}{gone}"))
        };
        let lines: Vec<String> = names.into_iter().filter_map(line).collect();
        match lines.is_empty() {
            true => "no type is in a family, see types and family TYPE NAME".into(),
            false => lines.join("\n"),
        }
    }

    fn patch_list(&self) -> String {
        let line = |(n, u): (&u64, &Unit)| format!("unit {n}: {} {}", places(u.starts()), u.kind);
        let lines: Vec<String> = self.patch().iter().map(line).collect();
        if lines.is_empty() {
            return "no units, for example patch 1 thru 4 generic-rgb 1.1".into();
        }
        lines.join("\n")
    }

    /// Undo, or redo, the step on top. Gives what that was.
    fn go(&mut self, back: bool) -> Result<String, String> {
        let here = (self.state.hand, self.state.list);
        let (from, old) = match back {
            true => (&mut self.undo, &mut self.older),
            false => (&mut self.redo, &mut self.newer),
        };
        let past = match (from.pop(), old.last()) {
            (Some(past), _) => past,
            (None, Some(step)) => {
                let (show, list) = step.go(&self.state.show, back)?;
                let patch = show.patch.as_ref().unwrap_or(&self.rig);
                rig::check(patch, &self.types)?;
                let kinds = Kinds::new(patch, &self.types);
                // Values set by hand are of this run, and stay as far as they fit.
                let mut hands = self.state.hands.clone();
                for hand in hands.0.values_mut() {
                    show.fit(hand, |key| kinds.takes(key));
                }
                let made = step.made.clone();
                old.pop();
                Past {
                    state: Arc::new(State {
                        taken: self.state.taken.clone(),
                        show,
                        list,
                        hands,
                        hand: self.state.hand,
                        touched: BTreeSet::new(),
                    }),
                    made,
                    show: true,
                    change: HandChange::default(),
                    by: None,
                    num: 0,
                    gesture: None,
                    open: false,
                    returned: false,
                }
            }
            (None, None) if back => return Err("nothing to undo".into()),
            (None, None) => return Err("nothing to redo".into()),
        };
        self.close();
        let place = self.place();
        let state = std::mem::replace(&mut self.state, Arc::unwrap_or_clone(past.state));
        self.state.show.variables.keep_made(&state.show.variables);
        self.state.show.keep_engine_numbers(&state.show);
        self.state.show.keep_speed_tempos(&state.show);
        // What a user on the network did moves nobody else to their programmer
        // or their list.
        // Nor does the return of a designer's values, which was made where the
        // designer was.
        if past.made.user || past.returned {
            if self.state.show.lists.contains_key(&here.1) {
                self.state.list = here.1;
            }
            // A user who takes back their own stays in theirs.
            match self.desk_hand {
                Some(_) => {
                    let owner = users::programmer_name(&self.made.who);
                    self.state.hand = self.state.hand_of(&owner, here.0, true)?.0;
                }
                None => self.state.desk_in(here.0),
            }
        }
        self.move_hand_place(state.hand, place);
        let what = past.made.what.clone();
        if past.show {
            let word = if back { "undo" } else { "redo" };
            let mut made = self.made.clone();
            made.at = history::now();
            made.what = format!("{word}: {what}");
            self.log.put(made);
        }
        self.moved = vec![past.num];
        let by = back.then(|| self.made.clone());
        let to = if back { &mut self.redo } else { &mut self.undo };
        to.push(Past {
            state: Arc::new(state),
            by,
            ..past
        });
        self.revision += 1;
        self.steps = if back { self.steps - 1 } else { self.steps + 1 };
        self.patched();
        Ok(what)
    }

    /// Undo, or redo, what the one who asks did last. With `all`, what anybody
    /// did last, which only the person at the computer can ask for. While only
    /// one has made changes, that is the same.
    fn back(&mut self, back: bool, all: bool) -> Result<String, String> {
        let who = Person::of(&self.made);
        self.locks.answering = matches!(who, Person::Desk);
        let done = self.back_locked(&who, back, all);
        self.locks.answering = false;
        if done.is_ok() {
            self.applied = None;
        }
        done
    }

    fn back_locked(&mut self, who: &Person, back: bool, all: bool) -> Result<String, String> {
        let locked = self.locks.others(who);
        let kept = self.sources_kept_from().is_some();
        if !locked
            && !kept
            && !self.keep_outputs
            && self.limits.is_none()
            && self.delegations.active.is_empty()
        {
            let before = self.state.show.clone();
            let done = self.back_to(back, all);
            if done.is_ok() && self.state.show != before {
                let things = locks::changed(&before, &self.state.show);
                if !self.in_calendar {
                    self.locks.take(who, things, &self.state.show);
                }
            }
            return done;
        }
        let backup = self.backup();
        // What the steps inside take is given back if all of it is refused.
        let held = self.locks.held.clone();
        let done = self.back_to(back, all);
        if done.is_ok() {
            // Not all of it goes by [`Editor::edit`].
            if let Err(e) = self.check_delegations(&backup.state, &self.state) {
                self.restore_backup(backup);
                self.locks.held = held;
                return Err(e);
            }
            if let Err(what) = self.check_limits(&backup.state, &self.state) {
                self.restore_backup(backup);
                self.locks.held = held;
                return Err(self.deny(&what));
            }
            if let Err(e) = self.check_calendar(&backup.state.show, &self.state.show) {
                self.restore_backup(backup);
                self.locks.held = held;
                return Err(e);
            }
            if let Err(e) = self.check_sources(&backup.state.show, &self.state.show) {
                self.restore_backup(backup);
                self.locks.held = held;
                return Err(e);
            }
            if self.keep_outputs && self.state.show.outputs != backup.state.show.outputs {
                self.restore_backup(backup);
                self.locks.held = held;
                return Err("only the user can choose where the light is sent".into());
            }
            let things = locks::changed(&backup.state.show, &self.state.show);
            // Those of the one who asks are theirs already.
            let locks = &self.locks;
            let mut blocked = things.iter().filter_map(|t| locks.in_the_way(who, t));
            if let Some((thing, by)) = blocked.next() {
                let e = has(&by, &thing.call(&[&backup.state.show, &self.state.show]));
                self.restore_backup(backup);
                self.locks.held = held;
                return Err(self.locked(e));
            }
            if !self.in_calendar {
                self.locks.take(who, things, &self.state.show);
            }
        }
        done
    }

    /// Refuse a change of what another has.
    fn free(&mut self, things: &[Thing], after: &Show) -> Result<(), String> {
        let who = Person::of(&self.made);
        self.locks.expire();
        let locks = &self.locks;
        let found = things.iter().find_map(|t| locks.in_the_way(&who, t));
        match found {
            Some((thing, by)) => {
                let e = has(&by, &thing.call(&[&self.state.show, after]));
                Err(self.locked(e))
            }
            None => Ok(()),
        }
    }

    /// What a lock has refused, so that a trial stops all, as for the limits.
    fn locked(&mut self, what: String) -> String {
        (self.denied, self.blocked) = (true, true);
        what
    }

    /// The thing that these words are about.
    fn thing(&self, words: &[&str]) -> Result<Option<Thing>, String> {
        let show = &self.state.show;
        let cue = |number: &str, list: u64| {
            let found = show.lists.get(&list).ok_or("the list is gone")?;
            let id = found.cues.find_number(number).map_err(text)?;
            let id = id.ok_or_else(|| format!("there is no cue {number}"))?;
            Ok::<_, String>(Thing::Cue(list, id))
        };
        let name = |rest: &[&str]| rest.join(" ");
        Ok(Some(match words {
            ["cue", number] => cue(number, self.state.list)?,
            ["cue", number, list] => cue(number, self.state.find_list(list)?)?,
            ["list", list] => Thing::List(self.state.find_list(list)?),
            ["group", rest @ ..] if !rest.is_empty() => {
                Thing::Group(show.groups.find(&name(rest))?)
            }
            ["preset", rest @ ..] if !rest.is_empty() => {
                Thing::Preset(show.presets.find(&name(rest))?)
            }
            ["palette", family, rest @ ..] if !rest.is_empty() => {
                let family = crate::palettes::Family::parse(family)?;
                Thing::Preset(
                    show.palettes
                        .pool(family)
                        .ok_or("palette pool empty")?
                        .find(&name(rest))?,
                )
            }
            ["effect", rest @ ..] if !rest.is_empty() => {
                Thing::Effect(show.effects.find(&name(rest))?)
            }
            ["macro", rest @ ..] if !rest.is_empty() => {
                Thing::Macro(show.macros.find(&name(rest))?)
            }
            ["snapshot", rest @ ..] if !rest.is_empty() => {
                Thing::Snapshot(show.snapshots.find(&name(rest))?)
            }
            _ => return Ok(None),
        }))
    }

    /// Whether all of it is within the limits, if there are some. They can
    /// keep from others only what they may change all of.
    fn may_keep(&self, thing: &Thing) -> bool {
        let show = &self.state.show;
        let Some(bound) = self.bound(show) else {
            return true;
        };
        let listed = |id| bound.lists.as_ref().is_none_or(|all| all.contains(id));
        match thing {
            Thing::Cue(list, id) => show.lists.get(list).is_some_and(|l| {
                let changes = l.cues.changes(id);
                listed(list) && changes.is_ok_and(|c| c.keys().all(|k| bound.allows(k)))
            }),
            Thing::List(list) => show
                .lists
                .get(list)
                .is_some_and(|l| listed(list) && bound.all_of(&l.cues)),
            Thing::Preset(id) => {
                show.presets
                    .get(id)
                    .is_some_and(|p| bound.all_of_preset(&p.holds, show.preset_shared.get(id)))
                    || show.palettes.get(id).is_some_and(|p| {
                        bound.all_of_preset(&p.holds.values, Some(&p.holds.layers))
                    })
            }
            Thing::Group(_) | Thing::Effect(_) | Thing::Macro(_) | Thing::Snapshot(_) => false,
        }
    }

    /// `lock THING` and `unlock THING`
    fn lock(&mut self, words: &[&str], on: bool) -> Result<String, String> {
        let word = if on { "lock" } else { "unlock" };
        let thing = self.thing(words)?;
        let thing = thing.ok_or_else(|| actions::wrong_use(word))?;
        let call = thing.call(&[&self.state.show]);
        let who = Person::of(&self.made);
        self.locks.expire();
        if on {
            if !self.may_keep(&thing) {
                return Err(self.deny(&call));
            }
            let mut blocked = self.locks.in_the_way(&who, &thing);
            if let Thing::List(list) = thing {
                blocked = blocked.or_else(|| self.locks.cue_of_another(&who, list));
            }
            if let Some((thing, by)) = blocked {
                let e = has(&by, &thing.call(&[&self.state.show]));
                return Err(self.locked(e));
            }
            self.locks.keep(&who, thing);
            return Ok(format!("{call} is locked"));
        }
        let holder = self.locks.held.get(&thing).map(|h| h.by.clone());
        // Also a cue in a list that another has.
        let blocked = self.locks.in_the_way(&who, &thing);
        match blocked {
            // The person at the computer can open what others have.
            Some((at, by)) if at != thing || !matches!(who, Person::Desk) => {
                let e = has(&by, &at.call(&[&self.state.show]));
                Err(self.locked(e))
            }
            _ => {
                self.locks.held.remove(&thing);
                Ok(match holder {
                    Some(_) => format!("{call} is unlocked"),
                    None => format!("nobody has {call}"),
                })
            }
        }
    }

    fn back_to(&mut self, back: bool, all: bool) -> Result<String, String> {
        let mut asker = self.asker();
        self.moved.clear();
        if all && !asker.desk() {
            return Err("only the person at the computer can undo all".into());
        }
        if self.alone(&asker) {
            return self.go(back);
        }
        asker.all = all;
        match back {
            true => self.undo_own(&asker),
            false => self.redo_own(&asker),
        }
    }

    fn asker(&self) -> Asker {
        Asker {
            made: self.made.clone(),
            all: false,
        }
    }

    /// All steps as if each Undo that Redo can still bring back was a step of
    /// its own, the oldest first.
    fn timeline(&self) -> Vec<Made> {
        let older = self.older.iter().map(|s| s.made.clone());
        let here = self.undo.iter().map(|p| p.made.clone());
        let mut all: Vec<Made> = older.chain(here).collect();
        let redo = self.redo.iter().rev();
        let redo = redo.map(|p| (&p.made, p.by.as_ref().unwrap_or(&p.made)));
        let newer = self.newer.iter().rev().map(|s| (&s.made, &s.made));
        let undone: Vec<_> = redo.chain(newer).collect();
        all.extend(undone.iter().map(|(made, _)| (*made).clone()));
        all.extend(undone.iter().rev().map(|(made, by)| {
            let mut undo = (*by).clone();
            undo.what = format!("undo: {}", made.what);
            (undo.id, undo.takes) = (0, Some(made.id));
            (undo.takes_too, undo.movement) = (Vec::new(), None);
            undo
        }));
        all
    }

    /// Whether nobody else has made any change, so that Undo and Redo are those
    /// of one stack. The person at the computer can also be alone with what one
    /// user did.
    fn alone(&self, asker: &Asker) -> bool {
        let all = self.timeline();
        let mut mades = all.iter();
        if mades.clone().all(|m| asker.owns(m)) {
            return true;
        }
        let first = mades.next();
        asker.desk() && first.is_some_and(|first| mades.all(|m| same_person(first, m)))
    }

    /// The steps that an Undo of this one takes back, the latest first: the
    /// last that they did, with all the pieces of its movement. Others may have
    /// made steps between the pieces, but they have not.
    fn own_done(&self, asker: &Asker) -> Vec<Made> {
        let all = self.timeline();
        let taken = taken(all.iter());
        let mut mine = all
            .iter()
            .rev()
            .filter(|m| m.takes.is_none() && !taken.contains(&m.id) && asker.owns(m));
        let Some(first) = mine.next() else {
            return Vec::new();
        };
        let mut found = vec![first.clone()];
        if first.movement.is_some() && !asker.all {
            let same = mine.take_while(|m| m.movement == first.movement);
            found.extend(same.cloned());
        }
        found
    }

    /// The step that a Redo of this one brings back: its id and what it was.
    fn own_undone(&self, asker: &Asker) -> Option<(u64, String)> {
        let all = self.timeline();
        let taken = taken(all.iter());
        let by_id: BTreeMap<u64, &Made> = all.iter().map(|m| (m.id, m)).collect();
        for made in all.iter().rev() {
            let Some(of) = made.takes else {
                // What they did since is in the way of what they undid before.
                if asker.owns(made) && !taken.contains(&made.id) {
                    break;
                }
                continue;
            };
            let Some(of) = by_id.get(&of) else {
                continue;
            };
            if of.takes.is_some() || taken.contains(&made.id) || !asker.owns(made) {
                continue;
            }
            // Also a new step of theirs after it that is undone by now.
            let mut since = all.iter().rev().take_while(|m| *m != made);
            if since.any(|m| m.takes.is_none() && made.id > 0 && m.id > made.id && asker.owns(m)) {
                break;
            }
            let what = made.what.strip_prefix("undo: ").unwrap_or(&made.what);
            return Some((of.id, what.to_string()));
        }
        None
    }

    /// Why there is nothing for this one, with whose step it is that they might
    /// have meant.
    fn none_of_yours(&self, asker: &Asker, word: &str) -> String {
        let all = self.timeline();
        let other = all.iter().rev().find(|m| !asker.owns(m));
        let why = match (other, asker.desk()) {
            (None, _) => return format!("nothing to {word}"),
            (Some(_), false) if asker.program() => {
                format!("only the user can {word} that, you can only {word} what you did yourself")
            }
            (Some(_), false) => format!("you can only {word} what you did yourself"),
            (Some(_), true) => {
                format!("you have nothing to {word}. undo all takes back the latest step of anyone")
            }
        };
        // A Redo is often of what another took back.
        let mine = |id| all.iter().any(|m| m.id == id && asker.owns(m));
        let took = all.iter().rev();
        let mut took = took.filter(|m| word == "redo" && !asker.owns(m));
        let other = took.find(|m| m.takes.is_some_and(mine)).or(other);
        match other {
            Some(made) => format!("{why}. {} did \"{}\"", who(made), made.what),
            None => why,
        }
    }

    fn undo_own(&mut self, asker: &Asker) -> Result<String, String> {
        let found = self.own_done(asker);
        let Some(first) = found.first() else {
            return Err(self.none_of_yours(asker, "undo"));
        };
        let top = self.undo.last().map(|p| &p.made);
        let top = top.or(self.older.last().map(|s| &s.made));
        if found.len() == 1 && top.is_some_and(|top| top.id == first.id) {
            return self.go(true);
        }
        let backup = self.backup();
        self.settle();
        let ids: Vec<u64> = found.iter().map(|m| m.id).collect();
        let moved = self.counts_of(&ids);
        let called = format!("undo: {}", first.what);
        if let Err(e) = self.retake(asker, &ids, called) {
            self.restore_backup(backup);
            return Err(refusal(asker, "undo", e));
        }
        self.moved = moved;
        Ok(first.what.clone())
    }

    fn redo_own(&mut self, asker: &Asker) -> Result<String, String> {
        let top = self.redo.last().map(|p| p.by.as_ref().unwrap_or(&p.made));
        let top = top.or(self.newer.last().map(|s| &s.made));
        if top.is_some_and(|by| asker.owns(by)) {
            return self.go(false);
        }
        let Some((of, what)) = self.own_undone(asker) else {
            return Err(self.none_of_yours(asker, "redo"));
        };
        let backup = self.backup();
        self.settle();
        let all = self.older.iter().map(|s| &s.made);
        let all: Vec<&Made> = all.chain(self.undo.iter().map(|p| &p.made)).collect();
        let taken = taken(all.iter().copied());
        let mut undos = all.iter().rev();
        let undo = undos.find(|m| m.takes == Some(of) && !taken.contains(&m.id));
        let pieces: Vec<u64> = undo.map_or_else(Vec::new, |m| m.taken().collect());
        let undo = undo.map(|m| m.id);
        let moved = self.counts_of(&pieces);
        let retaken = match undo {
            Some(undo) => self
                .retake(asker, &[undo], format!("redo: {what}"))
                .map(|()| undo),
            None => Err(Refused::new("there is no such step")),
        };
        match retaken {
            Ok(undo) => self.drop_pair(undo),
            Err(e) => {
                self.restore_backup(backup);
                return Err(refusal(asker, "redo", e));
            }
        }
        self.moved = moved;
        Ok(what)
    }

    /// The counts of the steps with these ids, see [`Past::num`].
    fn counts_of(&self, ids: &[u64]) -> Vec<u64> {
        let found = self.undo.iter().filter(|p| ids.contains(&p.made.id));
        found.map(|p| p.num).collect()
    }

    /// An Undo and the Redo right after it leave things as they were, so both
    /// can go. `undo` is the id of the Undo.
    fn drop_pair(&mut self, undo: u64) {
        let [.., first, last] = &self.undo[..] else {
            return;
        };
        if first.made.id == undo && last.made.takes == Some(undo) {
            self.undo.truncate(self.undo.len() - 2);
        }
    }

    /// Movements of the one who asks now end here. For `undo all`, all do.
    fn close(&mut self) {
        let asker = &self.made;
        let desk = !asker.user;
        for past in &mut self.undo {
            if desk || same_person(&past.made, asker) {
                past.open = false;
            }
        }
    }

    /// Before a step of one, make steps of what others can still redo, so that
    /// it is not lost for them.
    fn settle_others(&mut self) {
        let other = |by: &Made| !same_person(by, &self.made);
        let redo = self.redo.iter();
        let mut redo = redo.map(|p| p.by.as_ref().unwrap_or(&p.made));
        if redo.any(other) || self.newer.iter().any(|s| other(&s.made)) {
            self.settle();
        }
    }

    /// Turn each Undo that Redo can bring back into a step, after the step that
    /// it undid. The show and the programmers stay as they are.
    fn settle(&mut self) {
        // Each step with the state after it.
        let mut at = Arc::new(self.state.clone());
        let mut passed: Vec<(Arc<State>, Past)> = Vec::new();
        while let Some(past) = self.redo.pop() {
            let after = past.state.clone();
            passed.push((std::mem::replace(&mut at, after), past));
        }
        while let Some(step) = self.newer.pop() {
            let Ok((show, list)) = step.go(&at.show, false) else {
                self.newer.clear();
                break;
            };
            let after = Arc::new(State {
                show,
                list,
                ..(*at).clone()
            });
            let past = Past {
                state: after.clone(),
                made: step.made.clone(),
                show: true,
                change: HandChange::default(),
                by: None,
                num: 0,
                gesture: None,
                open: false,
                returned: false,
            };
            passed.push((std::mem::replace(&mut at, after), past));
        }
        if passed.is_empty() {
            return;
        }
        let mut undos = Vec::new();
        for (before, past) in passed {
            let mut made = past.by.clone().unwrap_or_else(|| past.made.clone());
            made.what = format!("undo: {}", past.made.what);
            made.shorten();
            made.at = history::now();
            made.takes = Some(past.made.id);
            (made.takes_too, made.movement) = (Vec::new(), None);
            undos.push(Past {
                state: past.state.clone(),
                made,
                show: past.show,
                change: past.change.reversed(),
                by: None,
                num: 0,
                gesture: None,
                open: false,
                returned: false,
            });
            self.steps = self.steps.max(past.num);
            self.undo.push(Past {
                state: before,
                by: None,
                ..past
            });
        }
        while let Some(mut undo) = undos.pop() {
            undo.made.id = undo.made.at.max(self.last_id.saturating_add(1));
            self.last_id = undo.made.id;
            self.steps += 1;
            undo.num = self.steps;
            self.undo.push(undo);
        }
    }

    fn backup(&self) -> Backup {
        Backup {
            state: self.state.clone(),
            delegations: self.delegations.clone(),
            places: self.places.clone(),
            selection: self.selection.clone(),
            reference: self.reference.clone(),
            before: self.before.clone(),
            walk: self.walk.clone(),
            applied: self.applied.clone(),
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            older: self.older.clone(),
            newer: self.newer.clone(),
            log: self.log.clone(),
            steps: self.steps,
            last_id: self.last_id,
            revision: self.revision,
            moved: self.moved.clone(),
        }
    }

    fn restore_backup(&mut self, b: Backup) {
        (self.state, self.undo, self.redo) = (b.state, b.undo, b.redo);
        (self.older, self.newer, self.log) = (b.older, b.newer, b.log);
        (self.steps, self.last_id, self.revision) = (b.steps, b.last_id, b.revision);
        self.moved = b.moved;
        self.places = b.places;
        self.delegations = b.delegations;
        self.patched();
        self.selection = b.selection;
        self.reference = b.reference;
        self.before = b.before;
        self.walk = b.walk;
        self.applied = b.applied;
    }

    /// The movement of the step that Undo, or `undo all`, would take back now.
    pub fn undo_gesture(&self, all: bool) -> Option<u64> {
        let mut asker = self.asker();
        if all && !asker.desk() {
            return None;
        }
        let top = self.undo.last();
        if self.alone(&asker) {
            return top.and_then(|p| p.gesture);
        }
        asker.all = all;
        let first = self.own_done(&asker).into_iter().next()?;
        let past = self.undo.iter().find(|p| p.made.id == first.id);
        past.and_then(|p| p.gesture)
    }

    /// Take back steps as one step of its own, as far as they are of the one
    /// who asks: the parts of the show, and what they did to their programmer.
    /// `ids` are the latest first. Nothing is changed if a later step of
    /// another is in the way of one of them.
    fn retake(&mut self, asker: &Asker, ids: &[u64], what: String) -> Result<(), Refused> {
        let ids: BTreeSet<u64> = ids.iter().copied().collect();
        let pieces = self.undo.iter().enumerate();
        let pieces: Vec<(usize, &Past)> =
            pieces.filter(|(_, p)| ids.contains(&p.made.id)).collect();
        let older = pieces.len() < ids.len();
        let change = Net::of(&pieces);
        let had_show = older || pieces.iter().any(|(_, p)| p.show);
        let person = pieces.first().map(|(_, p)| p.made.clone());

        // What was done after the first of them, and not taken back since.
        let from = match older {
            true => 0,
            false => pieces.first().map_or(0, |(at, _)| at + 1),
        };
        let later = self.undo.iter().enumerate().skip(from);
        let later: Vec<(usize, &Past)> = later.collect();
        let taken = taken(later.iter().map(|(_, p)| &p.made));
        let there: BTreeSet<u64> = later.iter().map(|(_, p)| p.made.id).collect();
        let later: Vec<(usize, &Past)> = later
            .into_iter()
            .filter(|(_, p)| !ids.contains(&p.made.id) && !taken.contains(&p.made.id))
            .filter(|(_, p)| p.made.takes.is_none() || !p.made.taken().all(|t| there.contains(&t)))
            .collect();
        // Without a step that is known to be in the way, the latest of another.
        let latest = later.iter().rev().find(|(_, p)| !asker.owns(&p.made));
        let latest = latest.map(|(_, p)| Box::new(p.made.clone()));
        let blamed = |mut e: Refused| {
            if e.by.is_none() && latest.is_some() {
                e.by.clone_from(&latest);
                e.why = format!("and {}", e.why);
            }
            e
        };
        // The latest step of another that did this.
        let other = |did: &dyn Fn(usize, &HandChange) -> bool, why: &str| {
            let mut found = later.iter().rev().filter(|(_, p)| !asker.owns(&p.made));
            found
                .find(|(at, p)| did(*at, &p.change))
                .map(|(_, p)| Refused {
                    by: Some(Box::new(p.made.clone())),
                    why: why.to_string(),
                })
        };

        // Values of this run are of pieces of this run. Those of the show are
        // looked at with the values that are in the show.
        let in_show: BTreeSet<u64> = ids
            .iter()
            .copied()
            .filter(|id| {
                let past = self.undo.iter().find(|p| p.made.id == *id);
                past.is_none_or(|p| p.show)
            })
            .collect();
        let show = match (!in_show.is_empty()).then(|| self.show_without(&in_show)) {
            None => None,
            Some(Ok(show)) => Some(show),
            // Such as one that changed only what Undo does not look at.
            Some(Err(e)) if !change.hands.is_empty() && e.why.ends_with(NOT_IN_SHOW) => None,
            Some(Err(e)) => return Err(blamed(e)),
        };

        let mut hands = self.state.hands.clone();
        for (&number, net) in &change.hands {
            let (was, is) = (&net.was, &net.is);
            let theirs = |h: &Option<Hand>| h.as_ref().is_some_and(|h| asker.owns_hand(h));
            let own = theirs(was) || theirs(is);
            // Of others only what the step was for, as with `programmer give`.
            if !own && had_show {
                continue;
            }
            let whose = match own {
                true => "your programmer",
                false => "that programmer",
            };
            let why = format!("which changed {whose} too");
            let since = || blamed(Refused::new(format!("{whose} has changed since")));
            let in_way =
                || other(&|_, c| c.hands.contains_key(&number), &why).unwrap_or_else(since);
            // Between two of these that set a value, another did.
            for (key, value) in &net.values {
                let between = |at, c: &HandChange| {
                    value.first < at && at < value.last && c.changed_value(number, key)
                };
                if let Some(e) = other(&between, &why) {
                    return Err(e);
                }
            }
            let Some(now) = hands.0.get(&number).cloned() else {
                match (was, is) {
                    // It deleted the programmer.
                    (Some(was), None) => drop(hands.0.insert(number, was.clone())),
                    (None, _) => {}
                    _ => return Err(in_way()),
                }
                continue;
            };
            if was.is_some() && is.is_none() {
                return Err(in_way());
            }
            let mut new = now.clone();
            for (key, value) in &net.values {
                let (old, set) = (value.was.as_ref(), value.is.as_ref());
                if old == set {
                    continue;
                }
                let here = now.values.get(key);
                if here != set {
                    let after =
                        |at, c: &HandChange| at > value.last && c.changed_value(number, key);
                    if let Some(e) = other(&after, &why) {
                        return Err(e);
                    }
                    if here != old {
                        return Err(since());
                    }
                }
                let values = Arc::make_mut(&mut new.values);
                match old {
                    Some(old) => drop(values.insert(key.clone(), old.clone())),
                    None => drop(values.remove(key)),
                }
            }
            if let (Some(was), Some(is)) = (was, is) {
                if was.name != is.name && now.name == is.name {
                    new.name.clone_from(&was.name);
                }
                if was.priority != is.priority && now.priority == is.priority {
                    new.priority = was.priority;
                }
                if was.on != is.on && now.on == is.on {
                    (new.on, new.asleep) = (was.on, was.asleep);
                }
                // The references go back with the values that are theirs.
                for id in is.recipes.difference(&was.recipes) {
                    new.recipes.remove(id);
                }
                // Also what the group has had of them since, as for a member
                // that was added.
                let added = |e: &Entry| {
                    let source = e.preset.as_ref();
                    source.is_some_and(|p| is.recipes.contains(p) && !was.recipes.contains(p))
                };
                if new.values.values().any(added) {
                    Arc::make_mut(&mut new.values).retain(|_, e| !added(e));
                }
                let gone = was.recipes.difference(&is.recipes);
                new.recipes.extend(gone.cloned());
            }
            // One that the step made goes, if nothing else is in it.
            match was.is_none() && new.values.is_empty() && number != self.state.hand {
                true => drop(hands.0.remove(&number)),
                false => drop(hands.0.insert(number, new)),
            }
        }

        if let Some(show) = &show {
            let kinds = Kinds::new(show.patch.as_ref().unwrap_or(&self.rig), &self.types);
            for (number, hand) in &mut hands.0 {
                let had = hand.values.clone();
                show.fit(hand, |key| kinds.takes(key));
                if asker.owns_hand(hand) {
                    continue;
                }
                // Values that another set on what would go.
                for key in had.keys().filter(|key| !hand.values.contains_key(*key)) {
                    let why = "which set values that would be lost";
                    if let Some(e) = other(&|_, c| c.changed_value(*number, key), why) {
                        return Err(e);
                    }
                }
            }
        }

        // Where others work stays as it is.
        let here = person.is_some_and(|p| same_person(&p, &self.made));
        let list = change.list.filter(|l| here && self.state.list == l.1);
        let hand = change.hand.filter(|h| here && self.state.hand == h.1);
        let (list, hand) = (list.map(|l| l.0), hand.map(|h| h.0));
        let mine = std::mem::replace(&mut self.made.what, what);
        let mut latest_first = ids.iter().rev().copied();
        self.made.takes = latest_first.next();
        self.made.takes_too = latest_first.collect();
        let gesture = self.gesture.take();
        self.keep_empty = true;
        self.close();
        let owner = self
            .made
            .user
            .then(|| users::programmer_name(&self.made.who));
        let edited = self.edit(|s, _, _| {
            s.hands = hands;
            if let Some(show) = show {
                s.show = show;
            }
            if let Some(list) = list {
                s.list = list;
            }
            if !s.show.lists.contains_key(&s.list) {
                s.list = MAIN;
            }
            let back = hand.filter(|n| s.hands.0.contains_key(n));
            let gone = !s.hands.0.contains_key(&s.hand);
            if let Some(number) = back.or(gone.then_some(s.hand)) {
                if let Some(owner) = &owner {
                    s.hand = s.hand_of(owner, number, true)?.0;
                } else {
                    s.desk_in(number);
                }
            }
            Ok(String::new())
        });
        (self.made.what, self.made.takes, self.gesture) = (mine, None, gesture);
        self.made.takes_too.clear();
        self.keep_empty = false;
        edited.map(drop).map_err(Refused::new)
    }

    /// The show without the steps with these ids, with what Undo does not
    /// change as it is now.
    fn show_without(&self, ids: &BTreeSet<u64>) -> Result<Show, Refused> {
        let here = self.undo.iter().rev().filter(|p| p.show);
        let here = here.map(|p| Source::State(&p.state.show, &p.made));
        let older = self.older.iter().rev().map(|s| Source::Kept(s));
        let rig = serde_json::from_str(&rig::dumps(&self.rig)).unwrap_or_default();
        let load = |text: &str| {
            let mut show = Show::loads(text)?;
            self.upgrade(&mut show)?;
            let patch = show.patch.as_ref().unwrap_or(&self.rig);
            check_show(&show, patch, &self.types)?;
            Ok(show)
        };
        let now = &self.state.show;
        let mut show = history::take_back(now, &rig, ids, here.chain(older), load)?;
        show.variables.keep_made(&now.variables);
        show.keep_engine_numbers(now);
        show.tempo = now.tempo;
        show.keep_speed_tempos(now);
        Ok(show)
    }

    /// The steps that are done, each of which can be asked to be taken back,
    /// the oldest first.
    pub fn done_steps(&self) -> Vec<Made> {
        let older = self.older.iter().map(|s| &s.made);
        let here = self.undo.iter().filter(|p| p.show).map(|p| &p.made);
        older.chain(here).cloned().collect()
    }

    /// Take back one step, also when others came after it: each part of the
    /// show that it changed gets the value from before. `id` is [`Made::id`].
    /// This is a step of its own, which can be taken back in the same way.
    ///
    /// Refused, with nothing changed, if a later step has changed one of those
    /// parts or needs what would go. What is set by hand is not taken back.
    pub fn take_back(&mut self, id: u64) -> Result<String, Refused> {
        let done = self.done_steps();
        let Some(of) = done.iter().find(|m| m.id == id) else {
            let undone = self.redo.iter().map(|p| &p.made);
            let mut undone = undone.chain(self.newer.iter().map(|s| &s.made));
            return Err(Refused::new(match undone.any(|m| m.id == id) {
                true => "that step is undone already",
                false => "there is no such step",
            }));
        };
        let show = self.show_without(&BTreeSet::from([id]))?;
        let kinds = Kinds::new(show.patch.as_ref().unwrap_or(&self.rig), &self.types);
        let what = format!("take back: {}", of.what);
        let mine = std::mem::replace(&mut self.made.what, what.clone());
        self.made.takes = Some(id);
        // It is a step alone, also in the middle of a movement.
        let gesture = self.gesture.take();
        self.undo.iter_mut().for_each(|p| p.open = false);
        let edited = self.edit(|s, _, _| {
            for hand in s.hands.0.values_mut() {
                show.fit(hand, |key| kinds.takes(key));
            }
            s.show = show;
            if !s.show.lists.contains_key(&s.list) {
                s.list = MAIN;
            }
            Ok(what)
        });
        (self.made.what, self.made.takes, self.gesture) = (mine, None, gesture);
        if edited.is_ok() {
            self.applied = None;
        }
        edited.map_err(Refused::new)
    }

    /// Who makes the changes from now on.
    pub fn set_who(&mut self, who: &str) {
        self.made.who = who.to_string();
    }

    /// Where they do it.
    pub fn set_from(&mut self, from: &str) {
        self.made.from = from.to_string();
    }

    /// Whether a user on the network makes the changes from now on.
    pub fn set_user(&mut self, user: bool) {
        self.made.user = user;
    }

    /// The command that is done now.
    pub fn set_what(&mut self, what: &str) {
        self.made.what = what.split_whitespace().collect::<Vec<_>>().join(" ");
    }

    /// What Undo and Redo of the one who asks would do.
    pub fn next(&self) -> (Option<String>, Option<String>) {
        let asker = self.asker();
        if self.alone(&asker) {
            let owned = |what: Option<&str>| what.map(str::to_string);
            return (
                owned(newest(&self.undo, &self.older)),
                owned(newest(&self.redo, &self.newer)),
            );
        }
        let undo = self.own_done(&asker).into_iter().next().map(|m| m.what);
        let top = self.redo.last().map(|p| (p.by.as_ref(), &p.made));
        let top = top.or(self.newer.last().map(|s| (None, &s.made)));
        let top = top.filter(|(by, made)| asker.owns(by.unwrap_or(made)));
        let redo = match top {
            Some((_, made)) => Some(made.what.clone()),
            None => self.own_undone(&asker).map(|u| u.1),
        };
        (undo, redo)
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    fn log_lines(&self) -> String {
        let now = std::time::SystemTime::now();
        let line = |m: &Made| {
            let by: Vec<&str> = [&*m.who, &*m.from]
                .into_iter()
                .filter(|w| !w.is_empty())
                .collect();
            format!(
                "{}: {} ({})",
                earlier::ago(m.at, now),
                m.what,
                by.join(", ")
            )
        };
        let last = self.log.0.iter().rev().take(MAX_LINES);
        let lines: Vec<String> = last.map(line).collect();
        match lines.is_empty() {
            true => "nothing was changed yet".into(),
            false => lines.join("\n"),
        }
    }

    /// Go on with the steps of an earlier run. `false` if the show was never like
    /// it is now, and then only the list of changes is taken.
    pub fn remember(&mut self, history: History) -> bool {
        let place = history.around(&history::print_of(&self.state.show));
        self.last_id = self.last_id.max(history.last_id());
        self.log = history.log;
        self.revision += 1;
        let Some((older, newer)) = place else {
            return false;
        };
        (self.older, self.newer) = (older, newer);
        true
    }

    pub fn history(&self) -> Snapshot {
        let made = |p: &Past| p.show.then(|| p.made.clone());
        let before = self.undo.iter().map(|p| p.state.clone());
        let after = self.redo.iter().rev().map(|p| p.state.clone());
        let now = Arc::new(self.state.clone());
        Snapshot {
            older: self.older.clone(),
            states: before.chain([now]).chain(after).collect(),
            made: self
                .undo
                .iter()
                .chain(self.redo.iter().rev())
                .map(made)
                .collect(),
            now: self.undo.len(),
            newer: self.newer.clone(),
            log: self.log.clone(),
        }
    }

    pub fn reference_group(&self) -> Option<&str> {
        self.reference.as_deref()
    }

    fn select_reference(&mut self, word: &str) -> Result<String, String> {
        let id = self.state.show.groups.find(word)?;
        let group = self.state.show.groups.get(&id).ok_or("the group is gone")?;
        let name = group.about.name.clone();
        let selection = group.holds.clone();
        if selection.is_empty() {
            return Err("cannot program an empty group".into());
        }
        self.choose(selection, Some(id));
        Ok(format!("group {name} selected by reference"))
    }

    /// Select these, and keep what was selected for `select last`.
    fn choose(&mut self, selection: Vec<String>, reference: Option<String>) {
        let changes = self.selection != selection || self.reference != reference;
        if changes && !self.selection.is_empty() {
            let selection = std::mem::take(&mut self.selection);
            self.before = Some((selection, self.reference.take()));
        }
        self.selection = selection;
        self.reference = reference;
        self.walk = None;
    }

    /// `select last`: the selection before this one.
    pub fn select_last(&mut self) -> Result<String, String> {
        let none = "there is no selection before this one";
        let (mut selection, reference) = self.before.clone().ok_or(none)?;
        // A group by reference has what it holds now.
        let group = reference.as_ref();
        let group = group.and_then(|id| self.state.show.groups.get(id));
        let reference = group.and(reference.clone());
        if let Some(group) = group {
            selection.clone_from(&group.holds);
        }
        selection.retain(|id| self.kinds.target(id).is_some());
        if selection.is_empty() {
            return Err(none.into());
        }
        self.choose(selection, reference);
        self.applied = None;
        Ok(format!("{} selected", amount(&self.selected())))
    }

    /// `select active`: the units whose dimmer is over 0, in unit order. `now`
    /// is as for [`Editor::select_floor`].
    pub fn select_active(&mut self, now: impl Fn(&str, &str) -> Option<u16>) -> String {
        let lit = |unit: &&String| {
            let Some(profile) = self.kinds.profile(unit) else {
                return false;
            };
            let mut dimmers = profile.names().filter(|n| cells::plain(n).0 == "dimmer");
            dimmers.any(|name| {
                let default = || profile.default(name).and_then(|v| u16::try_from(v).ok());
                now(unit, name).or_else(default).is_some_and(|v| v > 0)
            })
        };
        let found = self.units.values().filter(lit).cloned().collect();
        self.choose(found, None);
        self.applied = None;
        match self.selection.is_empty() {
            true => "no units selected".into(),
            false => format!("{} selected", amount(&self.selected())),
        }
    }

    /// `f next` and `f last` with more than one unit selected, or again after
    /// that: one of them at a time. `None` if there is nothing to step through.
    fn step_selection(&mut self, reverse: bool) -> Option<String> {
        let walk = self.walk.take().filter(|w| w.is_at(&self.selection));
        let (all, at) = match walk {
            Some(walk) => (walk.all, Some(walk.at)),
            None if self.selection.len() > 1 => {
                ((self.selection.clone(), self.reference.clone()), None)
            }
            None => return None,
        };
        let count = all.0.len();
        let back = if reverse { count - 1 } else { 1 };
        let first = if reverse { count - 1 } else { 0 };
        let mut at = at.map_or(first, |at| (at + back) % count);
        // Past those that are no longer patched.
        for _ in 0..count {
            if self.kinds.target(&all.0[at]).is_some() {
                break;
            }
            at = (at + back) % count;
        }
        self.kinds.target(&all.0[at])?;
        self.choose(vec![all.0[at].clone()], None);
        self.walk = Some(Walk { all, at });
        self.applied = None;
        Some(format!("{} selected", amount(&self.selected())))
    }

    /// `select all of them`: all that `next` and `last` step through.
    pub fn select_walked(&mut self) -> Result<String, String> {
        let none = "you are not stepping through a selection";
        let walk = self.walk.clone().filter(|w| w.is_at(&self.selection));
        let (mut selection, reference) = walk.ok_or(none)?.all;
        let group = reference.as_ref();
        let group = group.and_then(|id| self.state.show.groups.get(id));
        let reference = group.and(reference.clone());
        if let Some(group) = group {
            selection.clone_from(&group.holds);
        }
        selection.retain(|id| self.kinds.target(id).is_some());
        self.choose(selection, reference);
        self.applied = None;
        Ok(format!("{} selected", amount(&self.selected())))
    }

    /// What `highlight` and `remdim` lay over the output, for all who have one
    /// of them on: each with their limits and what they have selected.
    pub(crate) fn laid(&self, all: &[(Option<Limits>, &Shows)]) -> Vec<(String, String, u16)> {
        let show = &self.state.show;
        let all: Vec<_> = all
            .iter()
            .map(|(limits, light)| {
                let bound = limits.as_ref().map(|l| Bound::of(l, show));
                let theirs = |t: &Target| {
                    let units = bound.as_ref().and_then(|b| b.units.as_ref());
                    let id = cells::id(&t.unit, t.cell);
                    units.is_none_or(|u| u.contains(&t.unit) || u.contains(&id))
                };
                let chosen = light.chosen.iter();
                let chosen = chosen.filter_map(|id| self.kinds.target(id));
                let chosen: Vec<Target> = chosen.filter(theirs).collect();
                (bound, chosen, *light)
            })
            .collect();
        let spared: BTreeSet<(&str, Option<u64>)> = all
            .iter()
            .flat_map(|(_, chosen, _)| chosen)
            .map(|t| (t.unit.as_str(), t.cell))
            .collect();
        let mut laid = BTreeMap::new();
        let mut put = |bound: &Option<Bound>, unit: &str, name: &str, value: u16| {
            let key = (unit.to_string(), name.to_string());
            if self.kinds.takes(&key) && bound.as_ref().is_none_or(|b| b.allows(&key)) {
                laid.insert(key, value);
            }
        };
        // Nothing selected leaves all as it is, and not all dark.
        for (bound, _, _) in all.iter().filter(|(_, c, l)| l.rem && !c.is_empty()) {
            for unit in self.patch().values().map(|u| u.fixture.as_str()) {
                let Some(profile) = self.kinds.profile(unit) else {
                    continue;
                };
                for name in profile.names() {
                    let (base, cell) = cells::plain(name);
                    let kept = spared.contains(&(unit, None))
                        || cell.is_some() && spared.contains(&(unit, cell))
                        || cell.is_none()
                            && spared.range((unit, None)..).next().map(|s| s.0) == Some(unit);
                    if base == "dimmer" && !kept {
                        put(bound, unit, name, 0);
                    }
                }
            }
        }
        for (bound, chosen, _) in all.iter().filter(|(_, _, l)| l.high) {
            for Target { unit, cell } in chosen {
                let Some(profile) = self.kinds.profile(unit) else {
                    continue;
                };
                // Of a cell its own, and what the whole unit lets it through with.
                let its = |name: &str| {
                    let (base, of) = cells::plain(name);
                    cell.is_none() || of == *cell || of.is_none() && opens(&base)
                };
                for name in profile.names().filter(|n| its(n)) {
                    let (base, of) = cells::plain(name);
                    let has = |wanted: &str| {
                        profile.names().any(|n| {
                            let (other, at) = cells::plain(n);
                            at == of && other == wanted
                        })
                    };
                    let white = WHITES.iter().any(|w| has(w))
                        || MIXES.iter().any(|all| all.iter().all(|c| has(c)));
                    let default = profile.default(name).and_then(|v| u16::try_from(v).ok());
                    if let Some(value) = highlighted(&base, white, default) {
                        put(bound, unit, name, value);
                    }
                }
            }
        }
        let laid = laid.into_iter();
        laid.map(|((u, a), v)| (u, a, v)).collect()
    }

    fn select(&mut self, rest: &str) -> Result<String, String> {
        let words: Vec<_> = rest.split_whitespace().collect();
        if let ["next" | "last"] = words[..] {
            if let Some(said) = self.step_selection(words[0] == "last") {
                return Ok(said);
            }
        }
        let selection = match words.as_slice() {
            ["next" | "last"] => {
                let reverse = words[0] == "last";
                let all: Vec<_> = self.units.values().cloned().collect();
                if all.is_empty() {
                    return Err("no patched units".into());
                }
                let at = self
                    .selection
                    .first()
                    .and_then(|id| all.iter().position(|u| u == id));
                let at = at.map_or(if reverse { all.len() - 1 } else { 0 }, |i| {
                    if reverse {
                        (i + all.len() - 1) % all.len()
                    } else {
                        (i + 1) % all.len()
                    }
                });
                vec![all[at].clone()]
            }
            _ if words.iter().any(|w| matches!(*w, "minus" | "plus")) => {
                let mut selected = Vec::new();
                let mut remove = false;
                let mut from = 0;
                for (i, word) in words
                    .iter()
                    .copied()
                    .enumerate()
                    .chain(std::iter::once((words.len(), "plus")))
                {
                    if !matches!(word, "minus" | "plus") {
                        continue;
                    }
                    if from == i {
                        return Err(format!("wrong use of {word}"));
                    }
                    let found = self.find_units(&words[from..i].join(" "))?;
                    if remove {
                        selected.retain(|id| !found.contains(id));
                    } else {
                        for id in found {
                            if !selected.contains(&id) {
                                selected.push(id);
                            }
                        }
                    }
                    remove = word == "minus";
                    from = i + 1;
                }
                selected
            }
            _ => self.find_units(rest)?,
        };
        self.choose(selection, None);
        Ok(match self.selection.is_empty() {
            true => "no units selected".into(),
            false => format!("{} selected", amount(&self.selected())),
        })
    }

    /// The units and cells that these words stand for, in the order they are given.
    fn find_units(&self, rest: &str) -> Result<Vec<String>, String> {
        let spaced = rest.replace([',', '+'], " ").replace('-', " thru ");
        let words: Vec<&str> = spaced.split_whitespace().collect();
        if words == ["none"] {
            return Ok(Vec::new());
        }
        // A unit, or a unit and a cell.
        let number = |w: &str| -> Result<(u64, Option<u64>), String> {
            let wrong = || format!("{w} is not a unit number, a cell such as 25.1, or a group");
            let (unit, cell) = match w.split_once('.') {
                None => (w, None),
                Some((unit, cell)) => (unit, Some(cell.parse().map_err(|_| wrong())?)),
            };
            Ok((unit.parse().map_err(|_| wrong())?, cell))
        };
        let mut found: Vec<String> = Vec::new();
        if words == ["all"] {
            found.extend(self.units.values().cloned());
        } else {
            let mut rest = words.as_slice();
            while let [first, tail @ ..] = rest {
                if let Some((group, tail)) = self.group_in(rest)? {
                    // The show may come from a rig with other units.
                    let known = |id: &&String| self.kinds.target(id).is_some();
                    found.extend(group.iter().filter(known).cloned());
                    rest = tail;
                    continue;
                }
                let from = number(first)?;
                rest = tail;
                if let ["thru", tail @ ..] = rest {
                    let (last, tail) = tail.split_first().ok_or("thru needs a unit after it")?;
                    let to = number(last)?;
                    rest = tail;
                    if from.1.is_some() != to.1.is_some() {
                        return Err("give a cell at both ends, for example 25.1 thru 25.4".into());
                    }
                    let (low, high) = (from.min(to), from.max(to));
                    // Numbers without a unit are skipped inside a range.
                    let range = self.units.range(low.0..=high.0);
                    let mut ids: Vec<String> = Vec::new();
                    for (&n, id) in range {
                        if low.1.is_none() {
                            ids.push(id.clone());
                            continue;
                        }
                        let cells = self.cells(id).iter().map(|&c| Some(c));
                        let cells = cells.filter(|&c| (low..=high).contains(&(n, c)));
                        ids.extend(cells.map(|c| cells::id(id, c)));
                    }
                    if ids.is_empty() {
                        let what = if low.1.is_some() { "cells" } else { "units" };
                        return Err(format!("no {what} from {first} to {last}"));
                    }
                    if from > to {
                        ids.reverse();
                    }
                    found.extend(ids);
                } else {
                    let id = self.units.get(&from.0);
                    let id = cells::id(id.ok_or(format!("no unit {}", from.0))?, from.1);
                    if self.kinds.target(&id).is_none() {
                        return Err(format!("unit {} has no such cell", from.0));
                    }
                    found.push(id);
                }
            }
        }
        if found.is_empty() {
            return Err("which units? For example f 1 thru 12, or f all".into());
        }
        let mut seen = BTreeSet::new();
        found.retain(|id| seen.insert(id.clone()));
        Ok(found)
    }

    /// The units of the group that these words begin with, and the words after it.
    #[allow(clippy::type_complexity)]
    fn group_in<'a, 'b>(
        &self,
        words: &'a [&'b str],
    ) -> Result<Option<(&[String], &'a [&'b str])>, String> {
        let groups = &self.state.show.groups;
        let found = group_at(groups, words)?;
        Ok(found.and_then(|(id, rest)| Some((groups.get(&id)?.holds.as_slice(), rest))))
    }

    /// `25` for a unit and `25.3` for a cell.
    pub fn number(&self, id: &str) -> Option<String> {
        number_of(&self.units, &self.kinds, id)
    }

    /// A copy of the patch for work outside the thread that plays.
    pub(crate) fn rig_copy(&self) -> RigCopy {
        RigCopy {
            units: self.units.clone(),
            kinds: self.kinds.clone(),
        }
    }

    fn groups(&self) -> String {
        let line = |(_, group): (_, &objects::Object<Vec<String>>)| {
            let numbers = group.holds.iter().filter_map(|id| self.number(id));
            let numbers: Vec<String> = numbers.collect();
            let about = &group.about;
            format!("{} {}: {}", about.exact(), about.name, numbers.join(" "))
        };
        let lines: Vec<String> = self.state.show.groups.iter().map(line).collect();
        if lines.is_empty() {
            return "no groups".into();
        }
        lines.join("\n")
    }

    fn effects(&self) -> String {
        let all = self.state.show.effects.iter();
        let lines: Vec<String> = all
            .map(|(_, e)| format!("{} {}", e.about.number, e.about.name))
            .collect();
        match lines.is_empty() {
            true => "no effects".into(),
            false => lines.join("\n"),
        }
    }

    fn presets(&self) -> String {
        let line = |(id, preset): (&String, &objects::Object<show::Preset>)| {
            let shared = self.state.show.preset_shared(id).into_iter();
            let shared = shared.flat_map(Layers::all_names);
            let attributes: BTreeSet<&String> = preset.holds.keys().chain(shared).collect();
            let attributes: Vec<&str> = attributes.into_iter().map(String::as_str).collect();
            let about = &preset.about;
            format!("{} {}: {}", about.exact(), about.name, attributes.join(" "))
        };
        let lines: Vec<String> = self.state.show.presets.iter().map(line).collect();
        if lines.is_empty() {
            return "no presets".into();
        }
        lines.join("\n")
    }

    /// What the last `store` or `update` wrote, until the engine is told.
    pub fn stored(&self) -> Option<&Stored> {
        self.stored.as_ref()
    }

    /// The last `store`, if this is the first time it is asked for.
    pub fn take_stored(&mut self) -> Option<Stored> {
        self.stored.take()
    }

    /// Which list is worked with, for people.
    pub fn list_name(&self) -> String {
        list_name(&self.state.show.lists[&self.state.list])
    }

    fn list_lines(&self) -> String {
        let line = |(n, list): (&u64, &List)| {
            let here = if *n == self.state.list {
                ", chosen"
            } else {
                ""
            };
            let mut priority = match list.priority {
                NORMAL => String::new(),
                p => format!(", priority {p}"),
            };
            for (part, p) in &list.priorities {
                priority += &format!(", priority {p} for {part}");
            }
            let mix = match &list.mix {
                Mix::Latest => String::new(),
                mix => format!(", mixes as {}", mix.word()),
            };
            let only = if list.cue_only { ", cue only" } else { "" };
            let mut fade = list.fade_us.map_or(String::new(), |us| {
                format!(", fade in {} s", us as f64 / 1e6)
            });
            for (part, curve) in &list.faders {
                fade += &format!(", {part} by {curve} on the fader");
            }
            let release = list.release_us.map_or(String::new(), |us| {
                format!(", release in {} s", us as f64 / 1e6)
            });
            format!(
                "{}: {} cues{priority}{mix}{only}{fade}{release}{here}",
                list_name(list),
                list.cues.order().len()
            )
        };
        let lines = self.state.show.ordered().into_iter().map(line);
        lines.collect::<Vec<_>>().join("\n")
    }

    fn cue_lines(&self) -> String {
        let cues = self.cues();
        let s = |us: i64| us as f64 / 1e6;
        let times = |t: &FadeSettings| {
            let (up, down, delay) = (s(t.up_us), s(t.down_us), s(t.delay_us));
            format!("up {up} s, down {down} s, delay {delay} s")
        };
        let mut out: Vec<String> = Vec::new();
        for id in cues.order() {
            let mut line = format!("cue {}", cues.number(&id).unwrap_or(&id));
            if let Ok(Some(name)) = cues.name(&id) {
                line += &format!(" {name}");
            }
            line += &format!(
                ": {}",
                cues.changes(&id).map_or(String::new(), |c| count(c.keys()))
            );
            if let Ok(Some(t)) = cues.timing(&id) {
                line += &format!(", {}", times(&t));
            }
            for (what, t) in cues.own_times(&id).into_iter().flatten() {
                line += &format!(", {what} {}", times(t));
            }
            for (n, part) in cues.parts(&id).into_iter().flatten() {
                let many = count(part.keys.iter());
                line += &format!(", part {n} with {many} {}", times(&part.time));
            }
            for (what, shift) in cues.shifts(&id).into_iter().flatten() {
                let what = match what.as_str() {
                    cues::ALL => "",
                    what => &format!("{what} "),
                };
                line += &format!(", {what}{}", shifted(shift));
            }
            if cues.is_block(&id) == Ok(true) {
                line += ", blocked";
            }
            if cues.asserts(&id) == Ok(true) {
                line += ", asserts";
            }
            if cues.mib(&id) == Ok(true) {
                line += ", move in black";
            }
            if let Ok(Some(us)) = cues.follow_us(&id) {
                line += &format!(", next cue after {} s", s(us));
            }
            if let Ok(Some(us)) = cues.hang_us(&id) {
                let when = if us < 0 { "before" } else { "after" };
                let long = s(us.abs());
                line += &format!(", next cue {long} s {when} the fades are complete");
            }
            if let Ok(Some(tempo)) = cues.tempo(&id) {
                line += &format!(", {} BPM", f64::from(tempo) / SPEED_UNIT);
            }
            out.push(line);
        }
        if out.is_empty() {
            return "no cues".into();
        }
        out.join("\n")
    }
}

/// `shifted 3 s over 12 units from the middle`
fn shifted(shift: &Shift) -> String {
    let from = match shift.from {
        Direction::Start => "",
        Direction::Reverse => " in reverse",
        Direction::Middle => " from the middle",
        Direction::Ends => " from the ends",
    };
    let seconds = shift.us as f64 / 1e6;
    format!("shifted {seconds} s over {} units{from}", shift.units.len())
}

/// `list 2 Effects`
/// Put more into what a master is over, or take it out.
fn put(over: &mut BTreeSet<Scope>, add: bool, scope: BTreeSet<Scope>) -> Result<(), String> {
    if add {
        over.extend(scope);
        return Ok(());
    }
    let before = over.len();
    over.retain(|s| !scope.contains(s));
    match over.len() < before {
        true => Ok(()),
        false => Err("that is not in it".into()),
    }
}

fn exempt_from(what: &str) -> &'static str {
    match what {
        "grand" => "the grand master",
        _ => "blackout",
    }
}

/// `snapshot NAME off` and `snapshot NAME save` must not be read as the use of a
/// snapshot with such a name, or the other way round.
fn check_snapshot_name(name: &str) -> Result<(), String> {
    let name = name.trim().to_lowercase();
    let last = name.split_whitespace().next_back();
    match last {
        Some(last @ ("save" | "off")) => {
            Err(format!("the name of a snapshot cannot end in {last}"))
        }
        _ => Ok(()),
    }
}

/// What a cue has, set there or before: the value and where it comes from.
type Look = BTreeMap<Key, (u16, Option<String>)>;

/// The most cues that one `copy cue` takes.
const MOST_COPIED: usize = 500;

/// Cues times choices of groups that `copy cue` tries. With more, it does not
/// check what later changes of groups would do.
const MOST_TRIED: usize = 4_000;

/// The most cues that the reply of `copy cue` names.
const MOST_NAMED: usize = 10;

fn look_of(cues: &CueList, state: &cues::State) -> Look {
    let held = state.iter().map(|(key, (value, from))| {
        let link = cues.link_in(from, key);
        (key.clone(), (*value, link))
    });
    held.collect()
}

/// [`look_of`] every cue.
fn looks(cues: &CueList) -> Result<BTreeMap<String, Look>, String> {
    let mut state = cues::State::new();
    let mut all = BTreeMap::new();
    for id in cues.order() {
        state = cues.step(&state, &id).map_err(text)?;
        all.insert(id, look_of(cues, &state));
    }
    Ok(all)
}

/// The same value from the same source. A copy of a group reference is the same.
fn same_value(
    recipes: &crate::recipes::Recipes,
    a: Option<&(u16, Option<String>)>,
    b: Option<&(u16, Option<String>)>,
) -> bool {
    let rule = |link: &Option<String>| link.as_ref().and_then(|l| recipes.rules.get(l));
    match (a, b) {
        (Some((a, x)), Some((b, y))) => {
            a == b && (x == y || rule(x).is_some() && rule(x) == rule(y))
        }
        (a, b) => a == b,
    }
}

fn same_look(recipes: &crate::recipes::Recipes, a: &Look, b: &Look) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(key, value)| same_value(recipes, Some(value), b.get(key)))
}

pub fn list_name(list: &List) -> String {
    let number = list.number;
    match &list.name {
        Some(name) => format!("list {number} {name}"),
        None => format!("list {number}"),
    }
}

pub(crate) fn call_cue(list: &List, id: &str) -> String {
    let number = list.cues.number(id).unwrap_or(id);
    match list.cues.name(id) {
        Ok(Some(name)) => format!("cue {number} {name}"),
        _ => format!("cue {number}"),
    }
}

pub(crate) fn call_list(list: &List) -> String {
    match &list.name {
        Some(name) => format!("list {} {name}", list.number),
        None => format!("list {}", list.number),
    }
}

fn list_number(word: &str) -> Result<u64, String> {
    let number = word.parse().ok().filter(|n| (1..=MAX_LIST).contains(n));
    number.ok_or_else(|| format!("lists have numbers from 1 to {MAX_LIST}"))
}

pub(crate) fn check_name(name: &str) -> Result<(), String> {
    match name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        true => Err(format!("a name has at most {MAX_NAME} characters")),
        false => Ok(()),
    }
}

/// `[SECONDS]` after the programmer that is meant, which can be a name.
fn hand_and_time(hands: &Hands, words: &[&str]) -> Result<(u64, i64), String> {
    if let Ok(number) = find_hand(hands, &words.join(" ")) {
        return Ok((number, 0));
    }
    match words {
        [which @ .., time] if !which.is_empty() => {
            Ok((find_hand(hands, &which.join(" "))?, seconds(time)?))
        }
        _ => find_hand(hands, &words.join(" ")).map(|n| (n, 0)),
    }
}

fn find_hand(hands: &Hands, word: &str) -> Result<u64, String> {
    let found = match word.parse() {
        Ok(number) => Some(number).filter(|n| hands.0.contains_key(n)),
        Err(_) => {
            let wanted = objects::plain(word);
            let named = |h: &Hand| h.name.as_ref().is_some_and(|n| objects::plain(n) == wanted);
            // Of two with the name, that of the person at the computer.
            let all = hands.0.iter().filter(|(_, h)| named(h));
            all.min_by_key(|(n, h)| (h.user.is_some(), **n))
                .map(|(n, _)| *n)
        }
    };
    found.ok_or_else(|| format!("no programmer {word}. programmer new makes one"))
}

/// A group or cue list, as far as a limit of a user needs it.
struct Limited<I> {
    id: I,
    number: u64,
    name: Option<String>,
    called: String,
}

/// The ids of a limit, and what they are called. `None` is no limit.
type HeldIds<I> = (Option<Vec<I>>, Option<String>);

fn held<I: Clone + PartialEq>(
    kind: &str,
    all: &[Limited<I>],
    items: &str,
) -> Result<HeldIds<I>, String> {
    let Some(found) = find_limited(kind, all, items)? else {
        return Ok((None, None));
    };
    let ids = found.iter().map(|f| f.id.clone()).collect();
    let called: Vec<&str> = found.iter().map(|f| f.called.as_str()).collect();
    Ok((Some(ids), Some(called.join(", "))))
}

/// The groups or lists that `items` says, by number or name, with commas
/// between them. Numbers can also have only spaces between them. `None` is
/// `all`. Nothing is guessed: what can mean two things is refused.
fn find_limited<'a, I: PartialEq>(
    kind: &str,
    all: &'a [Limited<I>],
    items: &str,
) -> Result<Option<Vec<&'a Limited<I>>>, String> {
    let items: Vec<&str> = items.split(',').map(str::trim).collect();
    if items.iter().any(|i| objects::plain(i).is_empty()) {
        return Err(format!("put one {kind} before and after each comma"));
    }
    let called = |l: &Limited<I>, text: &str| {
        let name = l.name.as_deref().map(objects::plain);
        name.is_some_and(|n| n == objects::plain(text))
    };
    if items.iter().any(|i| objects::plain(i) == "all") {
        if let Some(named) = all.iter().find(|l| called(l, "all")) {
            let number = named.number;
            return Err(format!(
                "{kind} {number} is called all. Say {number} for it, or give it another name to use all"
            ));
        }
        return match items.len() {
            1 => Ok(None),
            _ => Err("all stands alone".into()),
        };
    }
    // A name with a comma in it would be read as more than one.
    let comma = |l: &&Limited<I>| l.name.as_ref().is_some_and(|n| n.contains([',', '+']));
    for one in all.iter().filter(comma) {
        for from in 0..items.len() {
            if (from + 2..=items.len()).any(|to| called(one, &items[from..to].join(" "))) {
                let number = one.number;
                return Err(format!(
                    "{kind} {number} has a comma or + in its name, so say {number} for it"
                ));
            }
        }
    }
    let mut found: Vec<&Limited<I>> = Vec::new();
    for item in items {
        let digits = |w: &str| w.bytes().all(|b| b.is_ascii_digit());
        // Unless something is called all of it.
        let numbers = item.split_whitespace().all(digits) && !all.iter().any(|l| called(l, item));
        let words: Vec<&str> = match numbers {
            true => item.split_whitespace().collect(),
            false => vec![item],
        };
        for word in words {
            let number = word.parse::<u64>().ok();
            let fits = |l: &&Limited<I>| Some(l.number) == number || called(l, word);
            let mut fitting = all.iter().filter(fits);
            let one = fitting.next().ok_or_else(|| format!("no {kind} {word}"))?;
            if let Some(other) = fitting.next() {
                return Err(format!(
                    "{word} can be {} or {}. Say a number that only one of them has",
                    one.called, other.called
                ));
            }
            if !found.iter().any(|f| f.id == one.id) {
                found.push(one);
            }
        }
    }
    Ok(Some(found))
}

/// The families of attributes that `items` says, or `None` for `all`.
fn limit_families(items: &str) -> Result<Option<Vec<String>>, String> {
    let words: Vec<String> = items
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.len() == 1 && words[0] == "all" {
        return Ok(None);
    }
    let known = cues::GROUPS.join(", ");
    if words.is_empty() {
        return Err(format!("give families of attributes: {known}, or all"));
    }
    if let Some(word) = words.iter().find(|w| !cues::GROUPS.contains(&w.as_str())) {
        return Err(format!(
            "no family of attributes {word}. There are {known}, and all stands alone"
        ));
    }
    let all = cues::GROUPS
        .iter()
        .filter(|g| words.iter().any(|w| w == *g));
    Ok(Some(all.map(|g| g.to_string()).collect()))
}

/// Which programmer and which user the words after `programmer give` mean. Both
/// can have spaces. A number first is the programmer, and all after it the
/// user. Else they must be clear: where more than one place to part them fits,
/// none is taken.
fn giving(
    hands: &Hands,
    own: Option<u64>,
    words: &[&str],
    users: &[String],
) -> Result<(u64, String), String> {
    let number = words[0].parse::<u64>().is_ok();
    let last = if number { 1 } else { words.len() - 1 };
    let mut found = Vec::new();
    let mut unknown = None;
    for at in 1..=last {
        let which = words[..at].join(" ");
        // A number is the programmer with it, also for a user of that name.
        let own = own.filter(|n| {
            let name = hands.0.get(n).and_then(|h| h.name.as_deref());
            which.parse::<u64>().is_err()
                && name.map(objects::plain) == Some(objects::plain(&which))
        });
        let Some(from) = own.or_else(|| find_hand(hands, &which).ok()) else {
            continue;
        };
        let rest = words[at..].join(" ");
        let same = |name: &&String| {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            users::same_name(&name, &rest)
        };
        let before = found.len();
        found.extend(users.iter().filter(same).map(|u| (from, u.clone())));
        if found.len() == before {
            unknown = Some(rest);
        }
    }
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(match unknown {
            Some(user) => format!("there is no user {user}. users lists them"),
            None => format!(
                "no programmer {}. programmers lists them",
                words[..last].join(" ")
            ),
        }),
        _ => Err(format!(
            "{} can be read in more than one way. Use the number of the programmer",
            words.join(" ")
        )),
    }
}

pub fn call_hand(number: u64, hand: &Hand) -> String {
    let name = hand.name.as_ref().map(|n| format!(" {n}"));
    format!("programmer {number}{}", name.unwrap_or_default())
}

impl State {
    /// The values of the programmer that is worked in. A user on the network
    /// who has none yet has no values.
    fn own(&self) -> &Values {
        static NONE: Values = Values::new();
        self.hands.0.get(&self.hand).map_or(&NONE, |h| &h.values)
    }

    /// Put the person at the computer in the programmer with this number, or
    /// in a new one if that is now of a user on the network.
    fn desk_in(&mut self, number: u64) {
        let users = self.hands.0.get(&number).is_some_and(|h| h.user.is_some());
        self.hand = if users { self.hands.free() } else { number };
        let since = self.hands.next_since();
        let hand = self.hands.0.entry(self.hand);
        hand.or_insert_with(|| Hand::new(since));
    }

    /// Turn on the programmer that is worked in, if it is paused only because
    /// its show was opened and a command has now given it another value. Not
    /// for one that sets what it had, or changes where a value is from.
    fn wake(&mut self, before: &State) {
        let (old, new) = (before.own(), self.own());
        let value = |of: &Values, key| of.get(key).map(|e| e.value);
        let mut set = self.touched.iter();
        let set = set.any(|k| new.contains_key(k) && value(old, k) != value(new, k));
        let since = self.hands.next_since();
        if let Some(hand) = self.hands.0.get_mut(&self.hand) {
            if set && hand.asleep {
                (hand.on, hand.asleep, hand.since) = (true, false, since);
            }
        }
    }

    fn own_mut(&mut self) -> &mut Values {
        let since = self.hands.next_since();
        let hand = self.hands.0.entry(self.hand);
        Arc::make_mut(&mut hand.or_insert_with(|| Hand::new(since)).values)
    }

    /// Work in this one. One that was empty and without a name goes.
    fn work_in(&mut self, number: u64) -> &mut Hand {
        let since = self.hands.next_since();
        self.hand = number;
        self.hands.0.retain(|n, h| *n == number || h.matters());
        let hand = self.hands.0.entry(number);
        hand.or_insert_with(|| Hand::new(since))
    }

    /// `programmer 2`, `programmer 2 Blue` or `programmer Blue`.
    fn choose_hand(&mut self, words: &[&str]) -> Result<String, String> {
        let (number, name) = match words {
            [first, name @ ..] if first.parse::<u64>().is_ok() => {
                let number = first.parse().ok().filter(|n| (1..=MAX_NUMBER).contains(n));
                let number =
                    number.ok_or(format!("programmers have numbers from 1 to {MAX_NUMBER}"))?;
                (number, name.join(" "))
            }
            _ => (find_hand(&self.hands, &words.join(" "))?, String::new()),
        };
        check_name(&name)?;
        // It would be shared, and what one clears the other would lose.
        if let Some(hand) = self.hands.0.get(&number) {
            if let Some(user) = &hand.user {
                return Err(format!(
                    "{} is that of {user}, who works in it over the network. programmer copy {number} makes one like it",
                    call_hand(number, hand)
                ));
            }
        }
        let hand = self.work_in(number);
        if !name.is_empty() {
            hand.name = Some(name);
        }
        let paused = if hand.on { "" } else { ", which is paused" };
        Ok(format!("work in {}{paused}", call_hand(number, hand)))
    }

    /// A new programmer with a free number, with what `like` holds.
    fn new_hand(&mut self, name: &str, like: Option<u64>) -> Result<String, String> {
        check_name(name)?;
        let since = self.hands.next_since();
        let mut hand = match like {
            Some(number) => self.hands.0[&number].clone(),
            None => Hand::new(since),
        };
        hand.name = Some(name.to_string()).filter(|n| !n.is_empty());
        hand.since = since;
        (hand.user, hand.asleep) = (None, false);
        // One that is empty now makes room.
        let old = self.hand;
        self.hands.0.retain(|n, h| h.matters() || Some(*n) == like);
        let number = self.hands.free();
        if number > MAX_NUMBER {
            return Err(format!("there are {MAX_NUMBER} programmers"));
        }
        let what = call_hand(number, &hand);
        self.hands.0.insert(number, hand);
        self.work_in(number);
        Ok(match like {
            Some(from) => format!("{what} is a copy of programmer {from}"),
            None if old == number => format!("work in {what}"),
            None => format!("work in {what}, which is new"),
        })
    }

    fn new_owned_hand(&mut self, owner: &str, name: &str) -> Result<String, String> {
        check_name(name)?;
        let number = self.hands.free();
        if number > MAX_NUMBER {
            return Err(format!("there are {MAX_NUMBER} programmers"));
        }
        let name = if name.trim().is_empty() {
            format!("Programmer {number}")
        } else {
            name.to_string()
        };
        if users::same_name(&name, owner) {
            return Err("choose a name other than the account's default programmer".into());
        }
        let mut hand = Hand::new(self.hands.next_since());
        hand.name = Some(name);
        hand.user = Some(owner.to_string());
        let reply = format!("work in {}, which is new", call_hand(number, &hand));
        self.hands.0.insert(number, hand);
        self.work_in(number);
        Ok(reply)
    }

    fn hand_on(&mut self, word: &str, number: u64) -> String {
        let since = self.hands.next_since();
        for (n, hand) in &mut self.hands.0 {
            let on = match (*n == number, word) {
                (true, _) => word != "pause",
                (false, "only") => false,
                (false, _) => hand.on,
            };
            if on && (!hand.on || (*n == number && word == "on")) {
                hand.since = since;
            }
            hand.on = on;
            // Now somebody has said how it is.
            if *n == number || word == "only" {
                hand.asleep = false;
            }
        }
        let users = self.hands.0.get(&number).is_some_and(|h| h.user.is_some());
        if word == "only" && !users {
            self.work_in(number);
        }
        let what = call_hand(number, &self.hands.0[&number]);
        match word {
            "pause" => format!("{what} is paused, and keeps its values"),
            "only" => format!("only {what} is on"),
            _ => format!("{what} is on"),
        }
    }

    /// The programmer of this user, and whether it was made now. See
    /// [`Editor::hand_of`].
    fn hand_of(&mut self, user: &str, preferred: u64, make: bool) -> Result<(u64, bool), String> {
        let theirs = |h: &Hand| {
            let owner = h.user.as_ref();
            owner.is_some_and(|n| users::same_name(n, user))
        };
        if self.hands.0.get(&preferred).is_some_and(theirs) {
            return Ok((preferred, false));
        }
        if let Some((number, _)) = self.hands.0.iter().find(|(_, h)| theirs(h)) {
            return Ok((*number, false));
        }
        if !make {
            return Ok((0, false));
        }
        let number = self.hands.free();
        if number > MAX_NUMBER {
            return Err(format!(
                "there are {MAX_NUMBER} programmers, so there is none for {user}"
            ));
        }
        let mut hand = Hand::new(self.hands.next_since());
        hand.name = Some(users::programmer_name(user));
        hand.user = Some(user.to_string());
        self.hands.0.insert(number, hand);
        Ok((number, true))
    }

    /// Put the values of `from` in the programmer of this user, in place of
    /// what it had. Whether it is on stays as it is.
    fn give_hand(&mut self, from: u64, user: &str) -> Result<String, String> {
        let gone = "it is gone";
        let source = self.hands.0.get(&from).ok_or(gone)?;
        let (source, values) = (call_hand(from, source), source.values.clone());
        // As [`Runner::as_user`] names it.
        let (to, _) = self.hand_of(&users::programmer_name(user), 0, true)?;
        let hand = self.hands.0.get_mut(&to).ok_or(gone)?;
        hand.values = values;
        let what = call_hand(to, hand);
        let mut reply = format!("{what} of {user} has a copy of the values of {source}");
        if !hand.on {
            reply += &format!(". {what} is paused, so no lamp shows it");
        }
        Ok(reply)
    }

    fn delete_hand(&mut self, number: u64) -> String {
        let gone = self.hands.0.remove(&number);
        let what = gone.map_or(String::new(), |h| call_hand(number, &h));
        if number == self.hand {
            let free = |(_, h): &(u64, &Hand)| h.user.is_none();
            let on = self.hands.active().into_iter().rev().find(free);
            let first = || {
                let mut all = self.hands.0.iter().map(|(n, h)| (*n, h));
                all.find(free)
            };
            let next = on.or_else(first).map(|(n, _)| n);
            let next = next.unwrap_or_else(|| self.hands.free());
            self.work_in(next);
        }
        format!("{what} deleted")
    }

    fn master(&mut self, which: &str) -> Result<&mut objects::Object<Hold>, String> {
        let id = self.show.masters.find(which)?;
        let m = self.show.masters.get_mut(&id);
        m.ok_or_else(|| "the master is gone".into())
    }

    fn holds(
        &mut self,
        which: &str,
        does: Does,
        parts: Option<BTreeSet<String>>,
    ) -> Result<String, String> {
        let id = self.show.masters.find(which)?;
        let m = self.master(which)?;
        let old = m.holds.does;
        (m.holds.does, m.holds.parts) = (does, parts);
        let mut hold = std::mem::take(&mut m.holds);
        let mut reply = format!("master {} holds {}", m.about.name, hold.what());
        // It was for units and is now for cue lists, or the other way.
        if hold
            .over
            .as_ref()
            .is_some_and(|o| !o.iter().all(|s| hold.takes(s)))
        {
            hold.over = None;
            reply += ". It is over all now";
        }
        if old.is_pace() != does.is_pace() {
            let mut cut = hold.under.take().is_some();
            for other in self.show.masters.all_mut() {
                if other.holds.under.as_ref() == Some(&id) {
                    other.holds.under = None;
                    cut = true;
                }
            }
            if cut {
                reply += ". It has no other master over or under it any more";
            }
        }
        self.master(which)?.holds = hold;
        Ok(reply)
    }

    fn under(&mut self, which: &str, over: &str) -> Result<String, String> {
        let id = self.show.masters.find(which)?;
        if over == "off" {
            let m = self.master(which)?;
            m.holds.under = None;
            return Ok(format!("master {} is under no other", m.about.name));
        }
        let top = self.show.masters.find(over)?;
        let mut next = Some(top.clone());
        // What is above it now, up to the end. There are no rings in a show, but a file
        // can have been changed by hand.
        for _ in 0..=self.show.masters.len() {
            if next.as_ref() == Some(&id) {
                return Err("a master cannot be under itself".into());
            }
            let above = next.and_then(|n| self.show.masters.get(&n)?.holds.under.clone());
            next = above;
        }
        let object = self.show.masters.get(&top).ok_or("the master is gone")?;
        let (does, name) = (object.holds.does, object.about.name.clone());
        let m = self.master(which)?;
        if does.is_pace() != m.holds.does.is_pace() {
            return Err("masters for speed and rate can only be under each other".into());
        }
        m.holds.under = Some(top);
        Ok(format!("master {} is under {name}", m.about.name))
    }

    fn scope(&mut self, which: &str, add: bool, scope: BTreeSet<Scope>) -> Result<String, String> {
        let m = self.master(which)?;
        if !scope.iter().all(|s| m.holds.takes(s)) {
            return Err(match m.holds.does.is_for_lists() {
                true => "this master is for cue lists. It takes list and tag".into(),
                false => "this master is for units. It takes unit, group and tag".into(),
            });
        }
        let name = m.about.name.clone();
        put(m.holds.over.get_or_insert_default(), add, scope)?;
        // Over nothing it would do nothing.
        m.holds.over.take_if(|over| over.is_empty());
        let over = m.holds.over.clone();
        Ok(match over {
            Some(over) => format!("master {name} is over {}", self.scope_text(&over)),
            None => format!("master {name} is over all"),
        })
    }

    fn exempt(&mut self, from: &str) -> &mut BTreeSet<Scope> {
        match from {
            "grand" => &mut self.show.exempt.grand,
            _ => &mut self.show.exempt.blackout,
        }
    }

    fn scope_text(&self, over: &BTreeSet<Scope>) -> String {
        let units = over.iter().filter(|s| matches!(s, Scope::Unit(_))).count();
        let units = match units {
            0 => None,
            1 => Some("1 unit".to_string()),
            n => Some(format!("{n} units")),
        };
        let rest = over.iter().filter(|s| !matches!(s, Scope::Unit(_)));
        let rest = rest.map(|s| self.show.call_scope(s));
        units.into_iter().chain(rest).collect::<Vec<_>>().join(", ")
    }

    /// By id.
    fn the_list(&mut self, id: u64) -> &mut List {
        let lists = &mut self.show.lists;
        lists.entry(id).or_insert_with(|| List::new(id))
    }

    fn cues(&mut self) -> &mut CueList {
        &mut self.the_list(self.list).cues
    }

    fn priority(&mut self, word: &str, number: u64) -> Result<String, String> {
        let priority = word.parse().ok().filter(|p| PRIORITIES.contains(p));
        let list = self.the_list(number);
        list.priority = priority.ok_or("priority goes from 1 to 9, and 5 is normal")?;
        Ok(format!("{} has priority {word}", list_name(list)))
    }

    /// For an attribute or a group of them alone.
    fn own_priority(&mut self, word: &str, number: u64, part: &str) -> Result<String, String> {
        let priority = match word {
            "off" => None,
            word => {
                let priority = word.parse().ok().filter(|p| PRIORITIES.contains(p));
                Some(
                    priority
                        .ok_or("priority goes from 1 to 9, and 5 is normal. off takes it away")?,
                )
            }
        };
        let list = self.the_list(number);
        let name = list_name(list);
        Ok(match priority {
            Some(p) => {
                list.priorities.insert(part.to_string(), p);
                format!("{part} in {name} has priority {p}")
            }
            None if list.priorities.remove(part).is_none() => {
                return Err(format!("{part} in {name} has no priority of its own"))
            }
            None => format!("{part} in {name} has the priority of the list"),
        })
    }

    fn feature(&mut self, name: &str, attributes: BTreeSet<String>) -> Result<String, String> {
        for (other, has) in self.show.features.iter().filter(|(n, _)| *n != name) {
            if let Some(a) = attributes.iter().find(|a| has.contains(*a)) {
                return Err(format!("{a} is in feature group {other} already"));
            }
        }
        let list = attributes.iter().cloned().collect::<Vec<_>>().join(", ");
        self.show.features.insert(name.to_string(), attributes);
        Ok(format!("feature group {name} has {list}"))
    }

    fn delete_feature(&mut self, name: &str) -> Result<String, String> {
        let gone = self.show.features.remove(name);
        gone.ok_or_else(|| format!("no feature group {name}"))?;
        for list in self.show.lists.values_mut() {
            list.priorities.remove(name);
            list.faders.remove(name);
        }
        for m in self.show.masters.all_mut() {
            if let Some(parts) = &mut m.holds.parts {
                parts.remove(name);
            }
        }
        Ok(format!("feature group {name} deleted"))
    }

    fn feature_lines(&self) -> String {
        let line = |(name, has): (&String, &BTreeSet<String>)| {
            let has: Vec<&str> = has.iter().map(String::as_str).collect();
            format!("{name}: {}", has.join(", "))
        };
        let lines: Vec<String> = self.show.features.iter().map(line).collect();
        match lines.is_empty() {
            true => "no feature groups yet, for example feature gobos gobo_wheel_1".into(),
            false => lines.join("\n"),
        }
    }

    fn mix(&mut self, mix: Mix, number: u64) -> Result<String, String> {
        let list = self.the_list(number);
        list.mix = mix;
        let name = list_name(list);
        Ok(format!(
            "the dimmers of {name} {}",
            match &list.mix {
                Mix::Own(f) => return Ok(format!("the dimmers of {name} mix as {}", f.name())),
                Mix::Latest => "win if they are the latest",
                Mix::Highest => "win where they are the highest",
                Mix::Lowest => "win where they are the lowest",
                Mix::Add => "are added to those of other lists",
                Mix::Subtract => "are taken from those of other lists",
                Mix::Multiply => "scale those of other lists",
            }
        ))
    }

    fn fade_in(&mut self, word: &str, number: u64) -> Result<String, String> {
        let time = match word {
            "off" => None,
            time => Some(seconds(time)?),
        };
        let list = self.the_list(number);
        list.fade_us = time;
        let name = list_name(list);
        Ok(match time {
            None => format!("{name} fades in as its cues say"),
            Some(_) => format!("{name} fades in for {word} s when it starts"),
        })
    }

    /// What the fader of a list does to a part of the values.
    fn fader(&mut self, curve: &str, number: u64, part: &str) -> Result<String, String> {
        if curve != "off" && self.show.curve(curve).is_none() {
            return Err(format!("no curve {curve}, see curves"));
        }
        let list = self.the_list(number);
        let name = list_name(list);
        if curve != "off" {
            list.faders.insert(part.to_string(), curve.to_string());
            return Ok(format!("the fader of {name} moves {part} by {curve}"));
        }
        if list.faders.remove(part).is_none() {
            return Err(format!("the fader of {name} has no curve for {part}"));
        }
        Ok(match part {
            "dimmer" => format!("the fader of {name} moves {part} as usual"),
            _ => format!("the fader of {name} does not move {part}"),
        })
    }

    fn delete_curve(&mut self, name: &str) -> Result<String, String> {
        let gone = self.show.curves.remove(name);
        gone.ok_or_else(|| format!("no curve {name} of your own"))?;
        let faders = self.show.lists.values_mut();
        for used in faders.flat_map(|l| l.faders.values_mut()) {
            if used == name {
                *used = CURVES[0].into();
            }
        }
        Ok(format!("curve {name} deleted, linear is in its place"))
    }

    fn curve_lines(&self) -> String {
        let line = |(name, shape): (&String, &Shape)| {
            let point = |(x, y): &(u16, u16)| format!("{} {}", whole(*x), whole(*y));
            let points: Vec<String> = shape.0.iter().map(point).collect();
            format!("{name}: {}", points.join(", "))
        };
        let own = self.show.curves.iter().map(line);
        let ready = format!("always there: {}", CURVES.join(", "));
        std::iter::once(ready)
            .chain(own)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn release(&mut self, word: &str, number: u64) -> Result<String, String> {
        let time = match word {
            "off" => None,
            time => Some(seconds(time)?),
        };
        let list = self.the_list(number);
        list.release_us = time;
        let name = list_name(list);
        Ok(match time {
            None => format!("{name} has no time of its own for release"),
            Some(_) => format!("{name} fades out in {word} s after a release"),
        })
    }

    /// The id for a number or a name.
    fn find_list(&self, word: &str) -> Result<u64, String> {
        let found = match word.parse() {
            Ok(number) => self.show.list(number),
            Err(_) => {
                let wanted = objects::plain(word);
                let named = |l: &List| l.name.as_ref().is_some_and(|n| objects::plain(n) == wanted);
                let mut lists = self.show.ordered().into_iter();
                lists.find(|(_, l)| named(l)).map(|(id, _)| *id)
            }
        };
        found.ok_or_else(|| format!("no list {word}. Make one with list NUMBER NAME"))
    }

    /// Name a list and work with it. A new number makes a new list.
    fn name_list(&mut self, number: &str, name: &str) -> Result<String, String> {
        let number = list_number(number)?;
        check_name(name)?;
        let id = match self.show.list(number) {
            Some(id) => id,
            None => self.show.add_list(number),
        };
        self.list = id;
        let list = self.the_list(id);
        list.name = Some(name.to_string());
        Ok(list_name(list))
    }

    /// An effect value as it is now, from the programmer or the cues.
    fn param(&self, running: &Running, unit: &str, attribute: &str, p: Param) -> Option<u16> {
        let key = (unit.to_string(), p.of(attribute));
        let own = self.own().get(&key).map(|e| e.value);
        own.or_else(|| running.get(&key).copied())
    }

    fn put(&mut self, unit: &str, attribute: &str, p: Param, value: u16) {
        self.enter((unit.to_string(), p.of(attribute)), value);
    }

    fn enter(&mut self, key: Key, value: u16) {
        let entry = Entry {
            value,
            preset: None,
        };
        self.touched.insert(key.clone());
        self.own_mut().insert(key, entry);
    }

    /// Whether a library effect runs there.
    fn plays_library(&self, running: &Running, unit: &str, attribute: &str) -> bool {
        let get = |p| self.param(running, unit, attribute, p).unwrap_or(0);
        get(Param::Amount) > 0 && get(Param::Form) == Form::Library.code()
    }

    /// Put the library effect with this engine number on these, which are in
    /// their order. It takes the place of another effect, and goes in its own
    /// time. If it already runs on all of them, they keep its size, rate and
    /// variables.
    fn put_library(&mut self, running: &Running, places: &[(Target, Vec<Key>)], number: u16) {
        let count = u16::try_from(places.len()).unwrap_or(u16::MAX);
        let same = |s: &State, (unit, name): &Key| {
            s.plays_library(running, unit, name)
                && s.param(running, unit, name, Param::Effect) == Some(number)
        };
        let keep = places
            .iter()
            .all(|(_, keys)| keys.iter().all(|k| same(self, k)));
        for (place, (_, keys)) in places.iter().enumerate() {
            let place = u16::try_from(place).unwrap_or(u16::MAX);
            for (unit, name) in keys {
                let old = |p| self.param(running, unit, name, p).filter(|_| keep);
                let size = old(Param::Amount).unwrap_or(u16::MAX);
                let rate = old(Param::Speed).unwrap_or(RATE_AS_MADE);
                let by = [Param::Sizeby, Param::Speedby].map(|p| {
                    let was = self.param(running, unit, name, p).is_some();
                    let none = (was || self.show.variables.any_made()).then_some(0);
                    (p, old(p).or(none))
                });
                // Where a phaser was going is of no use now.
                let goals = (0..effects::MAX_STEPS).map(step_param);
                for p in goals.chain([Param::Width]) {
                    self.own_mut().remove(&(unit.clone(), p.of(name)));
                }
                for (p, value) in [
                    (Param::Effect, number),
                    (Param::Form, Form::Library.code()),
                    (Param::Amount, size),
                    (Param::Speed, rate),
                    (Param::Phase, place),
                    (Param::Steps, count),
                    // 0 is what the effect itself says.
                    (Param::Beats, 0),
                    (Param::Master, 0),
                ] {
                    self.put(unit, name, p, value);
                }
                for (p, value) in by {
                    if let Some(value) = value {
                        self.put(unit, name, p, value);
                    }
                }
            }
        }
    }

    /// The library effects that the units run.
    fn library_effects(
        &self,
        running: &Running,
        units: &[Target],
    ) -> Result<BTreeMap<String, Vec<Target>>, String> {
        let none = || "the selected units have no library effect".to_string();
        let mut found = self.effects(running, units, None).map_err(|_| none())?;
        found.retain(|attribute, units| {
            units.retain(|t| {
                let (unit, name) = t.key(attribute);
                self.plays_library(running, &unit, &name)
            });
            !units.is_empty()
        });
        match found.is_empty() {
            true => Err(none()),
            false => Ok(found),
        }
    }

    /// `effect off`
    fn effect_off(&mut self, running: &Running, units: &[Target]) -> Result<String, String> {
        let found = self.library_effects(running, units)?;
        Ok(self.end(running, &found))
    }

    /// `effect size PERCENT` and `effect rate PERCENT`
    fn set_library(
        &mut self,
        running: &Running,
        units: &[Target],
        what: &str,
        number: &str,
        library: &library::Library,
    ) -> Result<String, String> {
        let number = number.strip_suffix('%').unwrap_or(number);
        let (param, value) = match what {
            "size" => {
                let size = level(percent(number)?);
                if size == 0 {
                    return Err("a size is above 0. effect off ends the effects".into());
                }
                (Param::Amount, size)
            }
            _ => {
                let rate = decimal(number, MAX_RATE)?;
                (Param::Speed, (rate * 100.0).round() as u16)
            }
        };
        let found = self.library_effects(running, units)?;
        let on_beats = |attribute: &str, target: &Target| {
            let (unit, name) = target.key(attribute);
            let get = |p| self.param(running, &unit, &name, p).unwrap_or(0);
            let made = library.get(&get(Param::Effect));
            get(Param::Beats) > 0 || made.is_some_and(|e| in_beats(e, &name))
        };
        if param == Param::Speed
            && found
                .iter()
                .any(|(a, units)| units.iter().any(|t| on_beats(a, t)))
        {
            return Err("an effect here goes by beats, so a rate does not count. beats NUMBER says how long a cycle takes, and effect NUMBER puts it on again with its own time".into());
        }
        for (attribute, units) in &found {
            for target in units {
                let (unit, attribute) = &target.key(attribute);
                self.put(unit, attribute, param, value);
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        Ok(format!("{what} {number}% on {}", names.join(" and ")))
    }

    /// Start an effect or change what it does. If it already runs on all the
    /// units, it keeps its speed, spread and variables, but the variable that a
    /// `follow` goes by is only its own. `goals` has for each unit where the
    /// effect goes: one value, or one for each step. `variable` is the one for
    /// `follow`, else 0.
    fn effect(
        &mut self,
        running: &Running,
        units: &[Target],
        word: &str,
        attributes: &[&str],
        goals: &[Vec<u16>],
        variable: u16,
    ) -> Result<String, String> {
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let half = u16::MAX / 2 + 1;
        let all: Vec<Key> = units
            .iter()
            .flat_map(|t| attributes.iter().map(move |a| t.key(a)))
            .collect();
        let on = |s: &State, (u, a): &Key| s.param(running, u, a, Param::Amount).unwrap_or(0) > 0;
        // Nothing is kept of a library effect: its speed is a rate and its phase
        // a place.
        let own = |s: &State, k: &Key| on(s, k) && !s.plays_library(running, &k.0, &k.1);
        let keep = all.iter().all(|k| own(self, k));
        let first = all.iter().find(|k| own(self, k));
        // The variable of a speed goes with the speed.
        let speedby = first.and_then(|(u, a)| self.param(running, u, a, Param::Speedby));
        let speed = first.and_then(|(u, a)| self.param(running, u, a, Param::Speed));
        let speed = speed.unwrap_or((NEW_SPEED * SPEED_UNIT) as u16);
        // What the reply says, from the first unit.
        let mut said = speed;
        for (i, (target, goals)) in units.iter().zip(goals).enumerate() {
            for &a in attributes {
                let (unit, name) = &target.key(a);
                let replaces = self.plays_library(running, unit, name);
                if self.param(running, unit, name, Param::Effect).is_some() {
                    self.put(unit, name, Param::Effect, 0);
                }
                let stepped = self.has_steps(running, unit, name);
                let followed =
                    self.param(running, unit, name, Param::Form) == Some(Form::Follow.code());
                let form = match word {
                    "ramp" => Form::Ramp,
                    "step" | "chase" => Form::Step,
                    "steps" => Form::Steps,
                    "follow" => Form::Follow,
                    "circle" if a == "pan" => Form::Cosine,
                    _ => Form::Sine,
                };
                // Steps and follow of pan and tilt are movements, written as
                // they are.
                if effects::is_position(a) && !matches!(form, Form::Steps | Form::Follow) {
                    self.put(unit, name, Param::Amount, goals[0]);
                } else {
                    self.put(unit, name, Param::Amount, u16::MAX);
                    for (n, &goal) in goals.iter().enumerate() {
                        self.put(unit, name, step_param(n), goal);
                    }
                }
                self.put(unit, name, Param::Form, form.code());
                match word {
                    "step" => self.put(unit, name, Param::Width, half),
                    "steps" => {
                        // It jumps, also after a chase or a step.
                        self.put(unit, name, Param::Width, 0);
                        self.put(unit, name, Param::Steps, goals.len() as u16);
                        for n in goals.len()..effects::MAX_STEPS {
                            let key = (unit.clone(), step_param(n).of(name));
                            self.own_mut().remove(&key);
                        }
                    }
                    // One unit at a time. Rounded up, so there is no gap.
                    "chase" => {
                        let width = 65536_usize.div_ceil(units.len().max(2));
                        let width = u16::try_from(width).unwrap_or(half);
                        self.put(unit, name, Param::Width, width);
                    }
                    _ => {}
                }
                let old = |s: &State, p| s.param(running, unit, name, p).filter(|_| keep);
                // Steps of pan and tilt run together, so one that starts takes
                // the time of the other.
                let other = match a {
                    "pan" => Some("tilt"),
                    "tilt" => Some("pan"),
                    _ => None,
                };
                let other = other.filter(|_| form == Form::Steps);
                let mate = other.map(|o| target.key(o).1);
                // Unless both run already and keep what they have.
                let mate = mate.filter(|o| !(keep && stepped) && self.has_steps(running, unit, o));
                let mates = |s: &State, p| s.param(running, unit, mate.as_deref()?, p);
                let phase = mates(self, Param::Phase)
                    .or_else(|| old(self, Param::Phase))
                    .unwrap_or(phase(i, units.len(), 100.0));
                let speed = mates(self, Param::Speed)
                    .or_else(|| old(self, Param::Speed))
                    .unwrap_or(speed);
                let beats = match mate {
                    // Without beats on the other, those from before must go.
                    Some(_) => mates(self, Param::Beats)
                        .or_else(|| self.param(running, unit, name, Param::Beats).map(|_| 0)),
                    None => old(self, Param::Beats),
                };
                // Beats count on a speed master, which must be the same too.
                let master = match mate {
                    Some(_) => mates(self, Param::Master)
                        .or_else(|| self.param(running, unit, name, Param::Master).map(|_| 0)),
                    None => old(self, Param::Master),
                };
                // The beats of a library effect must go too.
                let gone = |p| {
                    let was = replaces && self.param(running, unit, name, p).is_some();
                    was.then_some(0)
                };
                let beats = beats.or_else(|| gone(Param::Beats));
                if let Some(master) = master.or_else(|| gone(Param::Master)) {
                    self.put(unit, name, Param::Master, master);
                }
                self.put(unit, name, Param::Phase, phase);
                self.put(unit, name, Param::Speed, speed);
                if let Some(beats) = beats {
                    self.put(unit, name, Param::Beats, beats);
                }
                let sizeby = match form {
                    Form::Follow => Some(variable),
                    _ => old(self, Param::Sizeby).filter(|_| !followed),
                };
                // It goes with the speed: that of the mate, the own one, or
                // the one that all are given. Follow has no cycle.
                let speedby = match form {
                    Form::Follow => None,
                    _ if mate.is_some() => mates(self, Param::Speedby),
                    _ if keep => old(self, Param::Speedby),
                    _ => speedby,
                };
                for (p, value) in [(Param::Sizeby, sizeby), (Param::Speedby, speedby)] {
                    // One from before must go, also one that only a cue before
                    // this has, which tracks into the cue that gets the effect.
                    let none = || {
                        let was = self.param(running, unit, name, p).is_some();
                        (was || self.show.variables.any_made()).then_some(0)
                    };
                    let value = value.or_else(none);
                    if let Some(value) = value {
                        self.put(unit, name, p, value);
                    }
                }
                if i == 0 {
                    said = speed;
                }
            }
        }
        let how = match word {
            "follow" => format!("by variable {variable}"),
            _ => format!("{} BPM", f64::from(said) / SPEED_UNIT),
        };
        Ok(format!(
            "{word} on {} of {}, {how}",
            attributes.join(" and "),
            amount(units)
        ))
    }

    /// Set what the size or the speed of running effects goes by, 0 for nothing.
    fn by_variable(
        &mut self,
        running: &Running,
        units: &[Target],
        word: &str,
        only: Option<&str>,
        variable: u16,
    ) -> Result<String, String> {
        let param = match word {
            "speed" => Param::Speedby,
            _ => Param::Sizeby,
        };
        let follow = word == "follow";
        let mut found = self.effects(running, units, only)?;
        // The variable of a follow is what it goes by, and it has no speed. Only
        // `follow by` changes that one.
        found.retain(|attribute, units| {
            units.retain(|t| {
                let (unit, name) = t.key(attribute);
                let form = self.param(running, &unit, &name, Param::Form);
                (form == Some(Form::Follow.code())) == follow
            });
            !units.is_empty()
        });
        if found.is_empty() {
            return Err(match follow {
                true => "the selected units have no follow".into(),
                false => "the selected units have no such effect, apart from follow".into(),
            });
        }
        for (attribute, units) in &found {
            for target in units {
                let (unit, attribute) = &target.key(attribute);
                self.put(unit, attribute, param, variable);
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        let by = match variable {
            0 => "no variable".to_string(),
            n => format!("variable {n}"),
        };
        Ok(format!("{word} by {by} on {}", names.join(" and ")))
    }

    fn has_steps(&self, running: &Running, unit: &str, attribute: &str) -> bool {
        let get = |p| self.param(running, unit, attribute, p).unwrap_or(0);
        get(Param::Amount) > 0 && Form::from_code(get(Param::Form)) == Form::Steps
    }

    /// The part of each step that is spent gliding there from the one before.
    fn smooth(
        &mut self,
        running: &Running,
        units: &[Target],
        only: Option<&str>,
        number: &str,
        kinds: &Kinds,
    ) -> Result<String, String> {
        let part = percent(number)?;
        let mut found = self.effects(running, units, only)?;
        // What snaps always jumps.
        found.retain(|attribute, units| {
            units.retain(|t| {
                let (unit, name) = t.key(attribute);
                !kinds.snaps(&unit, &name) && self.has_steps(running, &unit, &name)
            });
            !units.is_empty()
        });
        if found.is_empty() {
            return Err("the selected units have no such steps".into());
        }
        for (attribute, units) in &found {
            for target in units {
                let (unit, attribute) = &target.key(attribute);
                self.put(unit, attribute, Param::Width, level(part));
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        Ok(format!("smooth {part}% on {}", names.join(" and ")))
    }

    /// The units and cells that have each effect, in the order they are selected.
    fn effects(
        &self,
        running: &Running,
        units: &[Target],
        only: Option<&str>,
    ) -> Result<BTreeMap<String, Vec<Target>>, String> {
        let mut out: BTreeMap<String, Vec<Target>> = BTreeMap::new();
        for Target { unit, cell } in units {
            let own = self.own().keys().chain(running.keys());
            let names = own.filter(|(u, _)| u == unit).filter_map(|(_, name)| {
                let (attribute, p) = effects::split(name)?;
                (p == Param::Amount).then(|| cells::plain(attribute))
            });
            // A whole unit has the effects of its cells.
            let names = names.filter(|(_, c)| cell.is_none() || c == cell);
            for (a, cell) in names.collect::<BTreeSet<_>>() {
                let unit = unit.clone();
                let target = Target { unit, cell };
                let name = target.name(&a);
                let on = self.param(running, &target.unit, &name, Param::Amount);
                if on.unwrap_or(0) > 0 && only.is_none_or(|o| o == a || o == name) {
                    let found = out.entry(a).or_default();
                    if !found.contains(&target) {
                        found.push(target);
                    }
                }
            }
        }
        if out.is_empty() {
            return Err("the selected units have no such effect".into());
        }
        Ok(out)
    }

    fn adjust(
        &mut self,
        running: &Running,
        units: &[Target],
        word: &str,
        only: Option<&str>,
        number: &str,
        by: Option<(&BTreeMap<String, f64>, &str)>,
    ) -> Result<String, String> {
        let (min, max) = match word {
            "speed" => (0.1, MAX_SPEED),
            // At the fastest tempo, one beat is the fastest speed.
            "beats" => (1.0, 64.0),
            _ => (0.0, 1000.0),
        };
        let n = decimal(number, max)?;
        if n < min {
            return Err(format!("{word} goes from {min} to {max}"));
        }
        let value = (n * SPEED_UNIT).round() as u16;
        let mut found = self.effects(running, units, only)?;
        let library = |s: &State, attribute: &str, t: &Target| {
            let (unit, name) = t.key(attribute);
            s.plays_library(running, &unit, &name)
        };
        let any = found
            .iter()
            .any(|(a, units)| units.iter().any(|t| library(self, a, t)));
        if any && word == "spread" {
            return Err(
                "spread is not for a library effect. Its Grouping and Trail say how units follow each other"
                    .into(),
            );
        }
        if any && word == "speed" {
            found.retain(|attribute, units| {
                units.retain(|t| !library(self, attribute, t));
                !units.is_empty()
            });
            if found.is_empty() {
                return Err("a library effect has a rate, set it with effect rate PERCENT".into());
            }
        }
        for (attribute, units) in &found {
            for (i, target) in units.iter().enumerate() {
                let part = by.map(|(parts, _)| parts[&target.unit]);
                let (unit, attribute) = &target.key(attribute);
                match word {
                    "beats" => self.put(unit, attribute, Param::Beats, value),
                    "speed" => {
                        self.put(unit, attribute, Param::Speed, value);
                        if self.param(running, unit, attribute, Param::Beats).is_some() {
                            self.put(unit, attribute, Param::Beats, 0);
                        }
                    }
                    _ => {
                        let value = match part {
                            Some(part) => starts(n / 100.0 * part),
                            None => phase(i, units.len(), n),
                        };
                        self.put(unit, attribute, Param::Phase, value);
                    }
                }
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        let unit = match word {
            "speed" => " BPM",
            "beats" => "",
            _ => "%",
        };
        let by = by.map_or("", |(_, said)| said);
        Ok(format!("{word} {n}{unit} on {}{by}", names.join(" and ")))
    }

    /// Let the running effects follow a speed master.
    fn on_master(
        &mut self,
        running: &Running,
        units: &[Target],
        only: Option<&str>,
        master: u16,
    ) -> Result<(), String> {
        for (attribute, units) in &self.effects(running, units, only)? {
            for target in units {
                let (unit, attribute) = &target.key(attribute);
                self.put(unit, attribute, Param::Master, master);
            }
        }
        Ok(())
    }

    /// Let the effects that go by beats follow another speed master. Each
    /// keeps its beats, and the others are left as they are.
    fn move_paced(
        &mut self,
        running: &Running,
        units: &[Target],
        only: Option<&str>,
        master: u16,
        library: &library::Library,
    ) -> Result<String, String> {
        let mut moved = BTreeSet::new();
        for (attribute, units) in &self.effects(running, units, only)? {
            for target in units {
                let (unit, name) = &target.key(attribute);
                let get = |p| self.param(running, unit, name, p).unwrap_or(0);
                let made = self.plays_library(running, unit, name)
                    && library
                        .get(&get(Param::Effect))
                        .is_some_and(|e| in_beats(e, name));
                if (get(Param::Beats) > 0 || made) && get(Param::Form) != Form::Follow.code() {
                    self.put(unit, name, Param::Master, master);
                    moved.insert(attribute.clone());
                }
            }
        }
        if moved.is_empty() {
            return Err("the selected units have no effect that goes by beats".into());
        }
        let names = Vec::from_iter(moved).join(" and ");
        Ok(format!("{names} following speed master {master}"))
    }

    fn name_speed(&mut self, number: &str, name: &str) -> Result<String, String> {
        let number = speed_number(number)?;
        check_name(name)?;
        let mut speed = self.show.speed(number);
        speed.name = Some(name.to_string()).filter(|n| !n.is_empty());
        self.show.set_speed(number, speed);
        Ok(match name {
            "" => format!("speed master {number} has no name"),
            name => format!("speed master {number} is named {name}"),
        })
    }

    fn sync_speed(&mut self, number: &str, source: &str) -> Result<String, String> {
        let number = speed_number(number)?;
        let source = tempo_source(source).ok_or_else(|| actions::wrong_use("speedmaster"))?;
        let mut speed = self.show.speed(number);
        speed.source = source;
        self.show.set_speed(number, speed);
        Ok(format!("speed master {number} follows {source}"))
    }

    /// End effects. One that is only in the programmer is taken out of it.
    fn stop(
        &mut self,
        running: &Running,
        units: &[Target],
        only: Option<&str>,
    ) -> Result<String, String> {
        let found = self.effects(running, units, only)?;
        Ok(self.end(running, &found))
    }

    fn end(&mut self, running: &Running, found: &BTreeMap<String, Vec<Target>>) -> String {
        for (attribute, units) in found {
            for target in units {
                let (unit, attribute) = &target.key(attribute);
                self.end_on(running, unit, attribute);
            }
        }
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        format!("stopped {}", names.join(" and "))
    }

    /// Stop the effect on one attribute of one unit.
    fn end_on(&mut self, running: &Running, unit: &str, attribute: &str) {
        let of = |(u, name): &Key| {
            let part = effects::split(name);
            u == unit && part.is_some_and(|(a, p)| a == attribute && p != Param::Offset)
        };
        if self.own().keys().any(of) {
            self.own_mut().retain(|key, _| !of(key));
        }
        // The cues can have variables, which a later effect must not get.
        for p in [Param::Amount, Param::Sizeby, Param::Speedby] {
            let key = (unit.to_string(), p.of(attribute));
            if running.get(&key).is_some_and(|&v| v > 0) {
                self.put(unit, attribute, p, 0);
            }
        }
    }

    /// Take away offsets. One that is only in the programmer is taken out of it.
    fn no_offset(
        &mut self,
        running: &Running,
        units: &[Target],
        only: Option<&str>,
    ) -> Result<String, String> {
        let on = running.iter().filter(|(_, v)| **v != NO_OFFSET);
        let all = self.own().keys().chain(on.map(|(k, _)| k));
        let found: BTreeSet<Key> = all
            .filter(|(unit, name)| {
                let Some((attribute, Param::Offset)) = effects::split(name) else {
                    return false;
                };
                let (plain, cell) = match cells::split(attribute) {
                    Some((plain, cell)) => (plain, Some(cell)),
                    None => (attribute, None),
                };
                only.is_none_or(|o| o == plain || o == attribute)
                    && units
                        .iter()
                        .any(|t| t.unit == *unit && (t.cell.is_none() || t.cell == cell))
            })
            .cloned()
            .collect();
        if found.is_empty() {
            return Err("the selected units have no such offset".into());
        }
        let mut names = BTreeSet::new();
        for key in found {
            names.extend(effects::split(&cells::plain(&key.1).0).map(|(a, _)| a.to_string()));
            match running.get(&key).is_some_and(|v| *v != NO_OFFSET) {
                true => self.enter(key, NO_OFFSET),
                false => drop(self.own_mut().remove(&key)),
            }
        }
        let names: Vec<String> = names.into_iter().collect();
        Ok(format!("no offset on {}", names.join(" and ")))
    }

    /// Put these values in the programmer.
    fn put_all(&mut self, attribute: &str, units: &[Target], levels: Vec<u16>) {
        for (target, value) in units.iter().zip(levels) {
            self.enter(target.key(attribute), value);
        }
    }

    /// `physical` is what the attribute is in the real world, on each of the units.
    fn set(
        &mut self,
        units: &[Target],
        attribute: &str,
        args: &[&str],
        physical: &[Option<Physical>],
    ) -> Result<String, String> {
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let levels = levels(attribute, args, physical)?;
        self.put_all(attribute, units, levels);
        Ok(format!(
            "{attribute} {} on {}",
            args.join(" "),
            amount(units)
        ))
    }

    /// The ordered supported keys of one attribute on a dynamic group.
    fn recipe_keys(
        show: &Show,
        kinds: &Kinds,
        rule: &crate::recipes::Rule,
    ) -> Result<Vec<Key>, String> {
        let group = show.groups.get(&rule.group).ok_or("recipe group is gone")?;
        let cell = cells::plain(&rule.attribute).1;
        let mut seen = BTreeSet::new();
        Ok(group
            .holds
            .iter()
            .filter_map(|id| kinds.target(id))
            .filter(|t| t.cell.is_none_or(|c| Some(c) == cell))
            .map(|t| (t.unit, rule.attribute.clone()))
            .filter(|k| kinds.takes(k) && seen.insert(k.clone()))
            .collect())
    }

    fn recipe_spatial_parts(
        show: &Show,
        kinds: &Kinds,
        rule: &crate::recipes::Rule,
    ) -> Result<Option<BTreeMap<String, f64>>, String> {
        use crate::recipes::{Spatial, Value};
        let Value::SpatialSpread { by, .. } = &rule.value else {
            return Ok(None);
        };
        let group = show.groups.get(&rule.group).ok_or("recipe group is gone")?;
        let from = match by {
            Spatial::From(raw) => {
                let mut point = [0.0; 3];
                for (i, s) in raw.iter().enumerate() {
                    point[i] = s
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && v.abs() <= 1000.0)
                        .ok_or("invalid group effect centre")?;
                }
                Some(point)
            }
            _ => None,
        };
        let mut seen = BTreeSet::new();
        let mut at = Vec::new();
        for unit in group
            .holds
            .iter()
            .filter_map(|id| kinds.target(id))
            .map(|t| t.unit)
        {
            if !seen.insert(unit.clone()) {
                continue;
            }
            let p = show
                .place(&unit)
                .ok_or_else(|| format!("group spatial effect needs a place for {unit}"))?;
            let value = match by {
                Spatial::X => p.x,
                Spatial::Y => p.y,
                Spatial::Z => p.z,
                Spatial::From(_) => {
                    let [x, y, z] = from.ok_or("effect centre is missing")?;
                    ((p.x - x).powi(2) + (p.y - y).powi(2) + (p.z - z).powi(2)).sqrt()
                }
            };
            at.push((unit, value));
        }
        Ok(Some(parts(at)))
    }

    fn resolved_recipe(show: &Show, kinds: &Kinds, id: &str) -> Result<Values, String> {
        use crate::recipes::Value;
        let rule = show.group_recipes.rules.get(id).ok_or("recipe is gone")?;
        let keys = Self::recipe_keys(show, kinds, rule)?;
        let spatial = Self::recipe_spatial_parts(show, kinds, rule)?;
        let sources = Sources::new(kinds, &show.families, &show.variables);
        let mut values = Values::new();
        for (index, key) in keys.iter().enumerate() {
            let value = match &rule.value {
                Value::Linked(source) => {
                    let taking = if let Some(p) = show.palettes.get(source) {
                        sources.of(&p.holds.values, Some(&p.holds.layers))
                    } else if let Some(p) = show.presets.get(source) {
                        sources.of(&p.holds, show.preset_shared(source))
                    } else {
                        return Err("group recipe value source is gone".into());
                    };
                    taking.value(key)
                }
                Value::SpatialSpread { spread, .. } => spatial
                    .as_ref()
                    .and_then(|p| p.get(&key.0))
                    .map(|part| starts(f64::from(*spread) / 100_000.0 * part)),
                constant => constant.level(index, keys.len()),
            }
            .ok_or_else(|| {
                let missing = format!("group recipe {id} has no {} value for {}", key.1, key.0);
                if let Value::Linked(source) = &rule.value {
                    if let Some((family, _, palette)) =
                        show.palettes.iter().find(|(_, palette_id, _)| *palette_id == source)
                    {
                        let guidance = if per_unit(&key.1) {
                            "Store the new members' fixture-specific values in this palette before remapping"
                        } else {
                            "Store compatible values for the new members, or explicitly store a shared layer (global, family or universal) before remapping"
                        };
                        return format!(
                            "{missing}: {} palette {}. {guidance}",
                            family.word(),
                            palette.about.exact()
                        );
                    }
                    if let Some(preset) = show.presets.get(source) {
                        return format!(
                            "{missing}: preset {}. Store compatible values for the new members before remapping",
                            preset.about.exact()
                        );
                    }
                }
                missing
            })?;
            values.insert(
                key.clone(),
                Entry {
                    value,
                    preset: Some(id.into()),
                },
            );
        }
        Ok(values)
    }

    /// Whether a programmer's references, or what is cached of them, changed
    /// since `before`, so that they must be compiled again.
    fn relinked(&self, before: &State) -> bool {
        let rules = &self.show.group_recipes.rules;
        self.hands.0.iter().any(|(number, hand)| {
            let old = before.hands.0.get(number);
            if old.map(|o| &o.recipes) != Some(&hand.recipes) {
                return old.is_some() || !hand.recipes.is_empty();
            }
            !hand.recipes.is_empty()
                && old.is_some_and(|old| {
                    old.values != hand.values
                        && hand.values.iter().any(|(key, entry)| {
                            let source = entry.preset.as_ref();
                            source.is_some_and(|id| rules.contains_key(id))
                                && old.values.get(key) != Some(entry)
                        })
                })
        })
    }

    /// A group recipe whose values were taken out of the programmer, as by stop,
    /// goes too. Whether anything was taken out of one. It is refused if only a
    /// part of the group would lose it, as the recipe would bring it back.
    fn forget_removed_recipes(
        &mut self,
        before: &State,
        kinds: &Kinds,
        undoing: bool,
    ) -> Result<bool, String> {
        let mut any = false;
        for (number, hand) in &mut self.hands.0 {
            let Some(old) = before.hands.0.get(number) else {
                continue;
            };
            // Where Undo changes the references themselves, they say what
            // there is.
            if old.values == hand.values || undoing && old.recipes != hand.recipes {
                continue;
            }
            let mut gone = Vec::new();
            for id in &hand.recipes {
                let Some(rule) = self.show.group_recipes.rules.get(id) else {
                    continue;
                };
                let keys = Self::recipe_keys(&self.show, kinds, rule)?;
                let removed: Vec<&Key> = keys
                    .iter()
                    .filter(|k| old.values.contains_key(*k) && !hand.values.contains_key(*k))
                    .collect();
                if removed.is_empty() {
                    continue;
                }
                any = true;
                let source = Some(id.as_str());
                let held = |k: &Key| hand.values.get(k).and_then(|e| e.preset.as_deref()) == source;
                if !keys.iter().any(held) {
                    gone.push(id.clone());
                    continue;
                }
                // An effect that is off there may keep its other settings.
                let off = |(unit, name): &&Key| {
                    effects::split(name).is_some_and(|(of, _)| {
                        let amount = (unit.clone(), Param::Amount.of(of));
                        hand.values.get(&amount).is_some_and(|e| e.value == 0)
                    })
                };
                if !removed.iter().all(off) {
                    return Err("this would take a value from only a part of a group reference; select the whole group".into());
                }
            }
            for id in gone {
                hand.recipes.remove(&id);
            }
        }
        Ok(any)
    }

    /// Cues that were deleted before the newest value won come back with the
    /// light they had, as [`upgrade_recipe_cache`] does for a show.
    fn keep_earlier_light(
        &mut self,
        at: u64,
        cues: &[String],
        kinds: &Kinds,
    ) -> Result<(), String> {
        let mut hidden = Vec::new();
        self.clone().compile_recipes(kinds, Some(&mut hidden))?;
        for (list, cue, key, value, preset) in hidden {
            if list != at || !cues.contains(&cue) {
                continue;
            }
            let list = &mut self.show.lists.get_mut(&at).ok_or("the list is gone")?.cues;
            list.set_value(&cue, &key.0, &key.1, i64::from(value), false)
                .map_err(text)?;
            if let Some(preset) = preset {
                list.link(&cue, &key.0, &key.1, &preset).map_err(text)?;
            }
        }
        Ok(())
    }

    /// The values that the group references stored in a cue are for.
    fn referenced_keys(
        &self,
        data: &crate::recipes::CueRecipes,
        kinds: &Kinds,
    ) -> Result<BTreeSet<Key>, String> {
        let mut keys = BTreeSet::new();
        for id in &data.ids {
            let rule = self
                .show
                .group_recipes
                .rules
                .get(id)
                .ok_or("recipe is gone")?;
            keys.extend(Self::recipe_keys(&self.show, kinds, rule)?);
        }
        Ok(keys)
    }

    /// The one rule that gives all of a group these values.
    fn group_value(
        &self,
        rule: &crate::recipes::Rule,
        keys: &[Key],
        entries: &[Entry],
        touched: &BTreeSet<Key>,
        kinds: &Kinds,
        command: &str,
    ) -> Result<crate::recipes::Value, String> {
        use crate::recipes::Value;
        let first = &entries[0];
        let linked = first.preset.as_ref().filter(|source| {
            self.show.presets.get(source).is_some() || self.show.palettes.get(source).is_some()
        });
        // Effect distribution uses cycle phase and library place/count, not
        // the endpoint of a fan that happened to be in the old selection.
        let effect_rule = effects::split(&rule.attribute).and_then(|(attribute, param)| {
            let form = self
                .own()
                .get(&(keys[0].0.clone(), Param::Form.of(attribute)))
                .map(|e| e.value);
            let made = touched.contains(&(keys[0].0.clone(), Param::Form.of(attribute)));
            let words: Vec<_> = command
                .split_whitespace()
                .map(str::to_ascii_lowercase)
                .collect();
            let spread = words
                .iter()
                .position(|w| w == "spread")
                .and_then(|i| words.get(i + 1..))
                .and_then(|rest| {
                    use crate::recipes::Spatial;
                    let by = rest.iter().position(|w| w == "along" || w == "from");
                    let n = by.map_or_else(
                        || rest.last(),
                        |at| at.checked_sub(1).and_then(|i| rest.get(i)),
                    )?;
                    let percent = n
                        .parse::<f64>()
                        .ok()
                        .filter(|n| (0.0..=1000.0).contains(n))?;
                    let spread = (percent * 1000.0).round() as u32;
                    if let Some(at) = by {
                        let space = match rest.get(at..)? {
                            [way, axis] if way == "along" => match axis.as_str() {
                                "x" => Spatial::X,
                                "y" => Spatial::Y,
                                "z" => Spatial::Z,
                                _ => return None,
                            },
                            [way, x, y, z] if way == "from" => {
                                Spatial::From([x.clone(), y.clone(), z.clone()])
                            }
                            _ => return None,
                        };
                        Some(Value::SpatialSpread { spread, by: space })
                    } else {
                        Some(Value::Spread(spread))
                    }
                });
            match (param, form) {
                (Param::Phase, Some(f)) if f == Form::Library.code() => Some(Value::LibraryIndex),
                (Param::Steps, Some(f)) if f == Form::Library.code() => Some(Value::LibraryCount),
                (Param::Phase, _) if spread.is_some() => spread,
                (Param::Phase, _) if made => Some(Value::Spread(100000)),
                (Param::Width, _) if words.iter().any(|w| w == "chase") => Some(Value::ChaseWidth),
                _ => None,
            }
        });
        let verified = effect_rule.filter(|value| {
            let spatial = if matches!(value, Value::SpatialSpread { .. }) {
                let candidate = crate::recipes::Rule {
                    value: value.clone(),
                    ..rule.clone()
                };
                Self::recipe_spatial_parts(&self.show, kinds, &candidate)
                    .ok()
                    .flatten()
            } else {
                None
            };
            entries.iter().enumerate().all(|(i, e)| {
                let resolved = match value {
                    Value::SpatialSpread { spread, .. } => spatial
                        .as_ref()
                        .and_then(|p| p.get(&keys[i].0))
                        .map(|part| starts(f64::from(*spread) / 100_000.0 * part)),
                    _ => value.level(i, entries.len()),
                };
                e.preset.is_none() && resolved.is_some_and(|v| v.abs_diff(e.value) <= 1)
            })
        });
        if effects::split(&rule.attribute).is_some_and(|(_, p)| p == Param::Phase)
            && verified.is_none()
            && !entries.iter().all(|e| e.value == first.value)
        {
            return Err("unsupported effect phase distribution in a group recipe; use a fixed selection or ordinary spread".into());
        }
        Ok(if let Some(value) = verified {
            value
        } else if let Some(source) =
            linked.filter(|source| entries.iter().all(|e| e.preset.as_ref() == Some(*source)))
        {
            Value::Linked(source.clone())
        } else if entries
            .iter()
            .all(|e| e.preset.is_none() && e.value == first.value)
        {
            Value::Constant(first.value)
        } else if entries.iter().all(|e| e.preset.is_none()) {
            let fan = Value::Fan {
                first: first.value,
                last: entries.last().unwrap().value,
            };
            if !entries.iter().enumerate().all(|(i, e)| {
                fan.level(i, entries.len())
                    .is_some_and(|v| v.abs_diff(e.value) <= 1)
            }) {
                return Err("heterogeneous group values are not a constant or linear fan; use fixed selection".into());
            }
            fan
        } else {
            return Err(
                "group recipe requires one link, constant or linear fan for the attribute".into(),
            );
        })
    }

    /// Make references again of what a designer gave all of a group alike, for
    /// the groups that the assignment has references to. Say what is kept.
    fn return_references(
        &mut self,
        request: &crate::delegation::Request,
        draft: &Values,
        kinds: &Kinds,
    ) -> Result<String, String> {
        use crate::recipes::{Rule, Value};
        let given: BTreeSet<&Key> = draft
            .keys()
            .filter(|k| !request.removed.contains(*k))
            .collect();
        let attributes: BTreeSet<&String> = given.iter().map(|k| &k.1).collect();
        let number = request.hand;
        let hand = self.hands.0.get(&number).ok_or("origin programmer gone")?;
        let old = hand.recipes.clone();
        // The one that was selected by reference is the newest.
        let mut groups = Vec::new();
        for id in &old {
            let rule = self.show.group_recipes.rules.get(id);
            let rule = rule.ok_or("recipe is gone")?;
            if request.groups.contains_key(&rule.group) && attributes.contains(&rule.attribute) {
                groups.push((rule.group.clone(), rule.attribute.clone()));
            }
        }
        if let Some(group) = &request.reference {
            for &attribute in &attributes {
                let one = (group.clone(), attribute.clone());
                groups.retain(|g| *g != one);
                groups.push(one);
            }
        }
        let mut made = BTreeSet::new();
        let mut kept = BTreeMap::<String, Vec<String>>::new();
        let mut referenced = BTreeSet::<Key>::new();
        for (group, attribute) in groups {
            let mut rule = Rule {
                group: group.clone(),
                attribute,
                value: Value::Constant(0),
            };
            let keys = Self::recipe_keys(&self.show, kinds, &rule)?;
            if keys.is_empty() || !keys.iter().all(|k| given.contains(k)) {
                continue;
            }
            let own = &self.hands.0[&number].values;
            let entries: Vec<Entry> = keys.iter().filter_map(|k| own.get(k).cloned()).collect();
            let entries: Vec<Entry> = entries
                .into_iter()
                .map(|mut e| {
                    let rules = &self.show.group_recipes.rules;
                    if e.preset.as_ref().is_some_and(|p| rules.contains_key(p)) {
                        e.preset = None;
                    }
                    e
                })
                .collect();
            if entries.len() != keys.len() {
                continue;
            }
            // A spread is known by the command that made it.
            let touched: BTreeSet<Key> = given.iter().map(|&k| k.clone()).collect();
            let was = std::mem::replace(&mut self.hand, number);
            let mut found = None;
            let commands = request.effects.iter().rev().map(String::as_str);
            for command in commands.chain([""]) {
                let value = self.group_value(&rule, &keys, &entries, &touched, kinds, command);
                let Ok(value) = value else { continue };
                let plain = matches!(
                    value,
                    Value::Constant(_) | Value::Fan { .. } | Value::Linked(_)
                );
                if found.is_none() || !plain {
                    found = Some(value);
                }
                if !plain {
                    break;
                }
            }
            self.hand = was;
            let Some(value) = found else { continue };
            rule.value = value;
            let name = self.show.groups.get(&group).ok_or("recipe group is gone")?;
            let name = name.about.exact().to_string();
            kept.entry(rule.attribute.clone()).or_default().push(name);
            let id = self.show.group_recipes.add(rule);
            let hand = self.hands.0.get_mut(&number).ok_or("programmer is gone")?;
            hand.recipes.insert(id.clone());
            made.insert(id.clone());
            let own = Arc::make_mut(&mut hand.values);
            for (key, mut entry) in keys.into_iter().zip(entries) {
                entry.preset = Some(id.clone());
                referenced.insert(key.clone());
                own.insert(key, entry);
            }
        }
        // A reference that all of the group now has something else than goes.
        for id in old {
            let rule = &self.show.group_recipes.rules[&id];
            let keys = Self::recipe_keys(&self.show, kinds, rule)?;
            let all = !keys.is_empty() && keys.iter().all(|k| given.contains(k));
            if !made.contains(&id) && all {
                let hand = self.hands.0.get_mut(&number).ok_or("programmer is gone")?;
                hand.recipes.remove(&id);
            }
        }
        if request.groups.is_empty() {
            return Ok(String::new());
        }
        let mut said: Vec<String> = kept
            .iter()
            .map(|(attribute, groups)| {
                let groups = groups.join(" and ");
                format!("{attribute} stays a reference to group {groups}")
            })
            .collect();
        let fixed: BTreeSet<&str> = given
            .iter()
            .filter(|k| !referenced.contains(**k))
            .map(|k| k.1.as_str())
            .collect();
        if !fixed.is_empty() {
            let fixed: Vec<&str> = fixed.into_iter().collect();
            said.push(format!("fixed values for {}", fixed.join(", ")));
        }
        Ok(said.join("; "))
    }

    /// The references of a programmer whose values were copied into `to`. They
    /// win over its own, as the values do.
    fn merge_recipes(
        &mut self,
        to: u64,
        from: &BTreeSet<String>,
        values: &Values,
        kinds: &Kinds,
    ) -> Result<(), String> {
        let rules = &self.show.group_recipes;
        let keys = |id: &String| {
            let rule = rules.rules.get(id).ok_or("recipe is gone")?;
            Self::recipe_keys(&self.show, kinds, rule)
        };
        let mut covered = Vec::new();
        for id in from {
            covered.push((id, keys(id)?));
        }
        // Its own reference goes where all of the group got something else.
        let hand = self.hands.0.get(&to).ok_or("destination gone")?;
        let mut held = hand.recipes.clone();
        let mut newer = false;
        for id in &hand.recipes {
            if from.contains(id) {
                continue;
            }
            let own = keys(id)?;
            if !own.is_empty() && own.iter().all(|k| values.contains_key(k))
                || from.iter().any(|new| rules.same_target(id, new))
            {
                held.remove(id);
                continue;
            }
            newer |= covered
                .iter()
                .any(|(new, keys)| *new < id && keys.iter().any(|k| own.contains(k)));
        }
        // A reference that was made later would be above, so make these later.
        let mut renamed = BTreeMap::new();
        for id in from {
            let new = match newer {
                true => {
                    let rule = self.show.group_recipes.rules[id].clone();
                    self.show.group_recipes.add(rule)
                }
                false => id.clone(),
            };
            held.insert(new.clone());
            renamed.insert(id.clone(), new);
        }
        let hand = self.hands.0.get_mut(&to).ok_or("destination gone")?;
        hand.recipes = held;
        let own = Arc::make_mut(&mut hand.values);
        for key in values.keys() {
            if let Some(source) = own.get_mut(key).and_then(|e| e.preset.as_mut()) {
                if let Some(new) = renamed.get(source) {
                    source.clone_from(new);
                }
            }
        }
        Ok(())
    }

    /// Convert a just-completed edit in reference selection into group intent.
    /// A fixed entry keeps priority; the recipe is also kept independently,
    /// even if every current member is explicitly overridden.
    fn capture_reference(
        &mut self,
        group: &str,
        before: &State,
        kinds: &Kinds,
        command: &str,
    ) -> Result<(), String> {
        use crate::recipes::{Rule, Value};
        let attributes: BTreeSet<_> = self
            .touched
            .iter()
            .filter(|k| self.own().contains_key(*k))
            .map(|k| k.1.clone())
            .collect();
        if attributes.is_empty() {
            return Ok(());
        }
        for attribute in attributes {
            let mut rule = Rule {
                group: group.into(),
                attribute,
                value: Value::Constant(0),
            };
            let keys = Self::recipe_keys(&self.show, kinds, &rule)?;
            let entries: Vec<_> = keys
                .iter()
                .filter(|k| self.touched.contains(*k))
                .filter_map(|k| self.own().get(k).cloned())
                .collect();
            if entries.is_empty() {
                continue;
            }
            if entries.len() != keys.len() {
                return Err("group reference requires values for all compatible members; use fixed selection for a partial edit".into());
            }
            rule.value = self.group_value(&rule, &keys, &entries, &self.touched, kinds, command)?;
            let id = self.show.group_recipes.add(rule);
            let hand = self
                .hands
                .0
                .get_mut(&self.hand)
                .ok_or("programmer is gone")?;
            hand.recipes
                .retain(|a| !self.show.group_recipes.same_target(a, &id));
            hand.recipes.insert(id.clone());
            let own = Arc::make_mut(&mut hand.values);
            for (key, mut entry) in keys.into_iter().zip(entries) {
                let old = before
                    .hands
                    .0
                    .get(&self.hand)
                    .and_then(|h| h.values.get(&key));
                if let Some(old) = old.filter(|e| {
                    e.preset
                        .as_ref()
                        .is_none_or(|p| !self.show.group_recipes.rules.contains_key(p))
                }) {
                    own.insert(key, old.clone());
                } else {
                    entry.preset = Some(id.clone());
                    own.insert(key, entry);
                }
            }
        }
        Ok(())
    }

    fn rebuild_preset_recipes(&mut self, kinds: &Kinds) -> Result<(), String> {
        let mut pending = self.show.group_recipes.presets.clone();
        while !pending.is_empty() {
            let next = pending
                .iter()
                .find(|(_, rules)| {
                    rules.keys().all(|id| {
                        !matches!(&self.show.group_recipes.rules[id].value,
                    crate::recipes::Value::Linked(source) if pending.contains_key(source))
                    })
                })
                .map(|(id, _)| id.clone())
                .ok_or("cycle between group-recipe presets")?;
            let mut rules = pending.remove(&next).ok_or("recipe preset is gone")?;
            let resolved: BTreeMap<String, Values> = rules
                .keys()
                .map(|id| Ok((id.clone(), Self::resolved_recipe(&self.show, kinds, id)?)))
                .collect::<Result<_, String>>()?;
            let preset = &mut self
                .show
                .presets
                .get_mut(&next)
                .ok_or("recipe preset is gone")?
                .holds;
            for keys in rules.values_mut() {
                for (unit, attr) in std::mem::take(keys) {
                    if let Some(Level::Each(each)) = preset.get_mut(&attr) {
                        each.remove(&unit);
                    }
                }
            }
            let mut cache = BTreeMap::new();
            for (id, entries) in resolved {
                for (key, entry) in entries {
                    if own_value(preset, &key).is_none() {
                        cache.insert(key, (id.clone(), entry.value));
                    }
                }
            }
            for ((unit, attr), (id, value)) in cache {
                if matches!(preset.get(&attr), Some(Level::All(_))) {
                    return Err("group recipe cannot overwrite a legacy common preset value".into());
                }
                put_own(preset, &unit, attr.clone(), value);
                rules
                    .get_mut(&id)
                    .ok_or("recipe is gone")?
                    .insert((unit, attr));
            }
            preset.retain(|_, level| !matches!(level, Level::Each(each) if each.is_empty()));
            self.show.group_recipes.presets.insert(next.clone(), rules);
            self.follow_preset(&next, kinds);
        }
        Ok(())
    }

    /// Rebuild the fixture cache only on an authored change, not per frame.
    /// The newest value wins: a reference stored in a cue is above fixed values
    /// from earlier cues, and a fixed value in the same or a later cue is above
    /// the reference.
    fn rebuild_recipes(&mut self, kinds: &Kinds) -> Result<(), String> {
        self.compile_recipes(kinds, None)
    }

    /// With `earlier`, compile as earlier versions did, where any tracked fixed
    /// value stayed above a reference, and say where that hid a stored one.
    fn compile_recipes(
        &mut self,
        kinds: &Kinds,
        mut earlier: Option<&mut Vec<Hidden>>,
    ) -> Result<(), String> {
        if self.show.group_recipes.is_empty() {
            return Ok(());
        }
        self.rebuild_preset_recipes(kinds)?;
        let rules = &self.show.group_recipes;
        let mut used = BTreeSet::new();
        for hand in self.hands.0.values() {
            used.extend(hand.recipes.iter().cloned());
        }
        for cues in rules.cues.values() {
            for ids in cues.values() {
                used.extend(ids.iter().cloned());
            }
        }
        for cues in rules.shields.values() {
            for shields in cues.values() {
                for (id, shield) in shields {
                    used.insert(id.clone());
                    used.extend(shield.restore.iter().cloned());
                }
            }
        }
        for list in self.show.lists.values() {
            used.extend(
                list.cues
                    .linked_presets()
                    .into_iter()
                    .filter(|id| rules.rules.contains_key(id)),
            );
        }
        let resolved: BTreeMap<String, Values> = used
            .into_iter()
            .map(|id| {
                let values = Self::resolved_recipe(&self.show, kinds, &id)?;
                Ok((id, values))
            })
            .collect::<Result<_, String>>()?;
        for hand in self.hands.0.values_mut() {
            if hand.recipes.is_empty() {
                continue;
            }
            let values = Arc::make_mut(&mut hand.values);
            values.retain(|_, entry| {
                entry
                    .preset
                    .as_ref()
                    .is_none_or(|id| !rules.rules.contains_key(id))
            });
            for id in &hand.recipes {
                if let Some(entries) = resolved.get(id) {
                    for (key, entry) in entries {
                        if values.get(key).is_none_or(|e| {
                            e.preset
                                .as_ref()
                                .is_some_and(|s| rules.rules.contains_key(s))
                        }) {
                            values.insert(key.clone(), entry.clone());
                        }
                    }
                }
            }
        }
        let mut releases = Vec::new();
        for (&at, list) in &mut self.show.lists {
            let order = list.cues.order();
            // What goes on from the first `done` cues.
            let (mut tracked, mut done) = (cues::State::new(), 0);
            // Logical tracking includes the contributions that are currently
            // hidden by another group. The fixture cache alone cannot recover
            // those values when a group stops or is remapped.
            let mut active = Vec::<String>::new();
            let mut rank = BTreeMap::<String, usize>::new();
            let mut serial = 0usize;
            for (position, cue) in order.iter().cloned().enumerate() {
                let block = list.cues.is_block(&cue).map_err(text)?;
                if block {
                    active.clear();
                }
                let authored = rules.cues.get(&at).and_then(|c| c.get(&cue));
                let shields = rules.shields.get(&at).and_then(|cs| cs.get(&cue));
                if let Some(shields) = shields {
                    // Remove the previous generated release entries, not an
                    // operator's subsequent fixed value at the same key.
                    for shield in shields.values() {
                        for key in &shield.releases {
                            if list.cues.changes(&cue).map_err(text)?.get(key) == Some(&None) {
                                if list
                                    .cues
                                    .parts(&cue)
                                    .map_err(text)?
                                    .values()
                                    .any(|p| p.keys.contains(key))
                                {
                                    return Err(
                                        "group shield has fixture-specific cue timing".into()
                                    );
                                }
                                list.cues.unset(&cue, key).map_err(text)?;
                            }
                        }
                    }
                }
                let changes = list.cues.changes(&cue).map_err(text)?;
                let generated: BTreeMap<Key, String> = changes
                    .keys()
                    .filter_map(|key| {
                        let source = list.cues.link_in(&cue, key)?;
                        rules
                            .rules
                            .contains_key(&source)
                            .then(|| (key.clone(), source))
                    })
                    .collect();
                if authored.is_none() && generated.is_empty() && shields.is_none() {
                    continue;
                }
                let mut ids = authored.cloned().unwrap_or_default();
                if shields.is_none() {
                    // Older fixture operations (block/hold/restore) can carry
                    // a group link without an explicit recipe assignment.
                    // An already active rule is not a new group write.
                    for id in generated.values() {
                        if !active.contains(id) && !ids.iter().any(|a| rules.same_target(a, id)) {
                            ids.insert(id.clone());
                        }
                    }
                }
                let mut affected: BTreeSet<Key> = generated.keys().cloned().collect();
                if let Some(shields) = shields {
                    for (id, shield) in shields {
                        for old in active.iter().filter(|a| rules.same_target(a, id)) {
                            affected.extend(resolved[old].keys().cloned());
                        }
                        affected.extend(resolved[id].keys().cloned());
                        active.retain(|a| !rules.same_target(a, id));
                        if let Some(restore) = &shield.restore {
                            active.push(restore.clone());
                            affected.extend(resolved[restore].keys().cloned());
                        }
                    }
                    // Restore the old priority, rather than promoting the
                    // restored rule above a group that was set more recently.
                    active.sort_by_key(|id| rank.get(id).copied().unwrap_or(0));
                }
                for id in &rules.ordered_ids(at, &cue, &ids) {
                    for old in active.iter().filter(|a| rules.same_target(a, id)) {
                        affected.extend(resolved[old].keys().cloned());
                    }
                    active.retain(|a| !rules.same_target(a, id));
                    serial += 1;
                    rank.insert(id.clone(), serial);
                    active.push(id.clone());
                    affected.extend(resolved[id].keys().cloned());
                }
                // The cues before are not changed any more.
                for before in &order[done..position] {
                    tracked = list.cues.step(&tracked, before).map_err(text)?;
                }
                done = position;
                let prior = &tracked;
                let mut winners = Values::new();
                for id in &active {
                    for (key, entry) in &resolved[id] {
                        if !affected.contains(key) {
                            continue;
                        }
                        if changes.contains_key(key) && !generated.contains_key(key) {
                            continue;
                        }
                        // What this cue itself says is newer than what
                        // tracks into it.
                        let stated = earlier.is_none()
                            && (authored.is_some_and(|a| a.contains(id))
                                || shields.is_none() && generated.contains_key(key));
                        let fixed = prior.get(key).filter(|(_, source)| {
                            list.cues
                                .link_in(source, key)
                                .is_none_or(|s| !rules.rules.contains_key(&s))
                        });
                        let overridden = !block && !stated && fixed.is_some();
                        if !overridden {
                            winners.insert(key.clone(), entry.clone());
                        } else if authored.is_some_and(|a| a.contains(id))
                            && !changes.contains_key(key)
                        {
                            if let (Some(hidden), Some((value, source))) =
                                (earlier.as_deref_mut(), fixed)
                            {
                                let preset = list.cues.link_in(source, key);
                                hidden.push((at, cue.clone(), key.clone(), *value, preset));
                            }
                        }
                    }
                }
                // At the boundary after a group store for some cues only, a
                // fixed value from before that store comes back. It is written
                // once, as an ordinary fixed value of this cue.
                let mut holds = BTreeMap::<Key, (u16, Option<String>)>::new();
                if let (None, Some(shields)) = (&earlier, shields) {
                    for id in shields.keys() {
                        let start = order[..position].iter().rposition(|c| {
                            rules
                                .cues
                                .get(&at)
                                .and_then(|cs| cs.get(c))
                                .is_some_and(|ids| ids.iter().any(|a| rules.same_target(a, id)))
                        });
                        let Some(start) = start.filter(|&s| s > 0) else {
                            continue;
                        };
                        let before = list.cues.state_at(&order[start - 1]).map_err(text)?;
                        for key in &affected {
                            let ends = prior.get(key).is_some_and(|(_, source)| {
                                list.cues
                                    .link_in(source, key)
                                    .is_some_and(|s| rules.same_target(&s, id))
                            });
                            let own = changes.contains_key(key) && !generated.contains_key(key);
                            let Some((value, source)) = before.get(key).filter(|_| ends && !own)
                            else {
                                continue;
                            };
                            let preset = list.cues.link_in(source, key);
                            if preset.as_ref().is_some_and(|s| rules.rules.contains_key(s)) {
                                continue;
                            }
                            winners.remove(key);
                            holds.insert(key.clone(), (*value, preset));
                        }
                    }
                }
                // Cache only changes at this cue, plus its explicitly authored
                // values and any stored block/part. A fallback to an unchanged
                // earlier winner is tracking, not another authored write.
                let desired: Values = winners
                    .iter()
                    .filter(|(key, entry)| {
                        block
                            || entry.preset.as_ref().is_some_and(|id| ids.contains(id))
                            || shields.is_none() && generated.contains_key(*key)
                            || prior.get(*key).is_none_or(|(v, source)| {
                                *v != entry.value || list.cues.link_in(source, key) != entry.preset
                            })
                    })
                    .map(|(key, entry)| (key.clone(), entry.clone()))
                    .collect();
                let mut release_keys = BTreeMap::<String, BTreeSet<Key>>::new();
                if let Some(shields) = shields {
                    for id in shields.keys() {
                        let mut keys = BTreeSet::new();
                        for key in &affected {
                            if winners.contains_key(key)
                                || holds.contains_key(key)
                                || changes.contains_key(key) && !generated.contains_key(key)
                            {
                                continue;
                            }
                            if prior.get(key).is_some_and(|(_, source)| {
                                list.cues
                                    .link_in(source, key)
                                    .is_some_and(|s| rules.same_target(&s, id))
                            }) {
                                keys.insert(key.clone());
                            }
                        }
                        release_keys.insert(id.clone(), keys);
                    }
                }
                let parts = list.cues.parts(&cue).map_err(text)?;
                let timing = rules.parts.get(&at).and_then(|cs| cs.get(&cue));
                let logical_part = |id: &str| timing.and_then(|m| m.get(id)).copied();
                if generated.iter().any(|(key, id)| {
                    !desired.contains_key(key)
                        && parts
                            .iter()
                            .any(|(n, p)| p.keys.contains(key) && logical_part(id) != Some(*n))
                }) {
                    return Err("group remap would move a fixture-specific cue part; move those values to ordinary cue timing first".into());
                }
                for key in generated.keys().filter(|k| !desired.contains_key(*k)) {
                    list.cues.unset(&cue, key).map_err(text)?;
                }
                for (key, entry) in desired {
                    let source = entry
                        .preset
                        .as_deref()
                        .ok_or("group recipe link is missing")?;
                    list.cues
                        .set_value(&cue, &key.0, &key.1, i64::from(entry.value), false)
                        .map_err(text)?;
                    list.cues.link(&cue, &key.0, &key.1, source).map_err(text)?;
                    if let Some(part) = logical_part(source) {
                        list.cues
                            .put_in_part(&cue, i64::from(part), &[key])
                            .map_err(text)?;
                    }
                }
                for (id, keys) in release_keys {
                    for key in &keys {
                        list.cues.release(&cue, &key.0, &key.1).map_err(text)?;
                    }
                    releases.push((at, cue.clone(), id, keys));
                }
                for (key, (value, preset)) in holds {
                    list.cues
                        .set_value(&cue, &key.0, &key.1, i64::from(value), false)
                        .map_err(text)?;
                    if let Some(preset) = preset {
                        list.cues
                            .link(&cue, &key.0, &key.1, &preset)
                            .map_err(text)?;
                    }
                }
            }
        }
        for (at, cue, id, keys) in releases {
            if let Some(shield) = self
                .show
                .group_recipes
                .shields
                .get_mut(&at)
                .and_then(|cs| cs.get_mut(&cue))
                .and_then(|s| s.get_mut(&id))
            {
                shield.releases = keys;
            }
        }
        Ok(())
    }

    /// Convert only explicitly stored, unambiguous fixture data. The current
    /// light across the entire list must be identical after compilation.
    fn convert_group_reference(
        &mut self,
        cue: &str,
        group: &str,
        family: Option<crate::palettes::Family>,
        kinds: &Kinds,
    ) -> Result<String, String> {
        use crate::recipes::{Rule, Value};
        let at = self.list;
        let cue = self.cue(cue)?;
        let group = self.show.groups.find(group)?;
        let members = &self.show.groups.get(&group).ok_or("group gone")?.holds;
        if members.is_empty() {
            return Err("cannot convert an empty group".into());
        }
        let list = &self.show.lists[&at].cues;
        if list.is_block(&cue).map_err(text)? {
            return Err("convert a non-block cue first".into());
        }
        let values = |list: &CueList| -> Result<Vec<BTreeMap<Key, u16>>, String> {
            list.order()
                .iter()
                .map(|id| {
                    list.state_at(id)
                        .map(|state| state.into_iter().map(|(key, (v, _))| (key, v)).collect())
                        .map_err(text)
                })
                .collect()
        };
        let before = values(list)?;
        let changes = list.changes(&cue).map_err(text)?;
        let attributes: BTreeSet<_> = changes
            .iter()
            .filter(|((unit, attr), value)| {
                value.is_some()
                    && family.is_none_or(|f| f.matches(attr))
                    && members.iter().filter_map(|m| kinds.target(m)).any(|m| {
                        m.unit == *unit && m.cell.is_none_or(|c| cells::plain(attr).1 == Some(c))
                    })
            })
            .map(|((_, attr), _)| attr.clone())
            .collect();
        if attributes.is_empty() {
            return Err("the cue has no stored values for this group and family".into());
        }
        let mut authored = Vec::new();
        for attr in attributes {
            if effects::split(&attr).is_some() {
                return Err("use a new group-reference effect rather than converting fixture-specific effect parameters".into());
            }
            let mut rule = Rule {
                group: group.clone(),
                attribute: attr,
                value: Value::Constant(0),
            };
            let keys = Self::recipe_keys(&self.show, kinds, &rule)?;
            if keys.is_empty() {
                continue;
            }
            let parts = list.parts(&cue).map_err(text)?;
            if keys
                .iter()
                .any(|key| parts.values().any(|part| part.keys.contains(key)))
            {
                return Err(
                    "group conversion would change fixture-specific cue part timing".into(),
                );
            }
            let entries: Vec<_> = keys
                .iter()
                .map(|key| {
                    let value = changes.get(key).copied().flatten().ok_or(
                        "every compatible member must have a stored value for the chosen attribute",
                    )?;
                    let link = list.link_in(&cue, key);
                    if link
                        .as_ref()
                        .is_some_and(|id| self.show.group_recipes.rules.contains_key(id))
                    {
                        return Err("the cue contains an existing group reference".to_string());
                    }
                    Ok((value, link))
                })
                .collect::<Result<_, String>>()?;
            let first = &entries[0];
            rule.value = if let Some(id) = &first.1 {
                if !entries.iter().all(|(_, link)| link.as_ref() == Some(id)) {
                    return Err(
                        "mixed value sources cannot be converted without changing intent".into(),
                    );
                }
                Value::Linked(id.clone())
            } else if entries
                .iter()
                .all(|(value, link)| link.is_none() && *value == first.0)
            {
                Value::Constant(first.0)
            } else if entries.iter().all(|(_, link)| link.is_none()) {
                let fan = Value::Fan {
                    first: first.0,
                    last: entries.last().unwrap().0,
                };
                if !entries
                    .iter()
                    .enumerate()
                    .all(|(i, (v, _))| fan.level(i, entries.len()) == Some(*v))
                {
                    return Err("values are not an exact constant or linear fan".into());
                }
                fan
            } else {
                return Err("mixed absolute and linked values cannot be converted".into());
            };
            authored.push((rule, keys));
        }
        let mut ids = BTreeSet::new();
        let mut n = 0;
        for (rule, keys) in authored {
            let id = self.show.group_recipes.add(rule);
            for (unit, attr) in keys {
                self.show
                    .lists
                    .get_mut(&at)
                    .ok_or("list gone")?
                    .cues
                    .link(&cue, &unit, &attr, &id)
                    .map_err(text)?;
                n += 1;
            }
            ids.insert(id);
        }
        if ids.is_empty() {
            return Err("no group reference can be made from these values".into());
        }
        self.show.group_recipes.assign(at, &cue, &ids);
        self.rebuild_recipes(kinds)?;
        if values(&self.show.lists[&at].cues)? != before {
            return Err(
                "conversion would change cue output or tracking; left as fixed fixture data".into(),
            );
        }
        Ok(format!(
            "{n} fixed values converted to {} group rules; all cue values unchanged",
            ids.len()
        ))
    }

    fn group(&mut self, text: &str, units: &[String], kinds: &Kinds) -> Result<String, String> {
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let id = self.show.groups.make(text)?;
        let group = self.show.groups.get_mut(&id).ok_or("the group is gone")?;
        group.holds = units.to_vec();
        let name = group.about.name.clone();
        self.rebuild_recipes(kinds)?;
        let targets: Vec<Target> = units.iter().filter_map(|id| kinds.target(id)).collect();
        Ok(format!("group {name} has {}", amount(&targets)))
    }

    /// `target NAME X Y Z`
    fn target(&mut self, text: &str, to: show::Point) -> Result<String, String> {
        let id = self.show.set_target(text, to)?;
        let kept = self.show.targets.get(&id).ok_or("the target is gone")?;
        let show::Point { x, y, z } = kept.holds;
        Ok(format!("target {} is at {x} {y} {z}", kept.about.name))
    }

    /// Create or change a preset from the values that do not already come from
    /// a preset. They are then linked to it, so a cue stored from the
    /// programmer follows later changes. `as TYPE` after the name says which
    /// layer they go into, and without it the one of the last save does.
    fn preset(&mut self, text: &str, kinds: &Kinds) -> Result<String, String> {
        let own = self.own().clone();
        let new = own.iter().filter(|(_, e)| e.preset.is_none());
        let new: BTreeMap<Key, u16> = new.map(|(k, e)| (k.clone(), e.value)).collect();
        if new.is_empty() {
            return Err("no new values in the programmer, set some first".into());
        }
        let (text, said) = name_and_type(text, &self.show.presets)?;
        let id = self.show.presets.make(&text)?;
        if self.show.group_recipes.presets.contains_key(&id) {
            return Err("use Store Preset to edit a preset with group recipes".into());
        }
        let to = said.unwrap_or_else(|| saved_as(&self.show, &id));
        let layers = self.show.preset_shared(&id);
        let before_layers = layers.is_none();
        let mut layers = layers.cloned().unwrap_or_default();
        let object = self.show.presets.get_mut(&id).ok_or("the preset is gone")?;
        let preset = &mut object.holds;
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        // One value on all cells is a value for the unit, which other types of
        // units can use too.
        let whole = whole_units(kinds, &new).into_iter();
        let whole = whole.map(|(key, value)| {
            let at = sources.saved_at(&key, to);
            (key, (value, at))
        });
        let whole = whole.collect();
        save_layered(preset, &mut layers, &whole, before_layers, &sources);
        let name = object.about.name.clone();
        self.show.set_preset_shared(&id, Some(layers))?;
        self.show.set_preset_type(&id, to)?;
        self.link_own(new.keys(), &id);
        for key in new.keys() {
            crate::palettes::link(&mut self.show.palette_links, &id, key, None);
        }
        let changed = self.follow_preset(&id, kinds);
        self.rebuild_recipes(kinds)?;
        Ok(format!(
            "preset {name} saved, {changed} values changed in cues"
        ))
    }

    fn selected_values(
        &self,
        selection: &[String],
        kinds: &Kinds,
        family: Option<crate::palettes::Family>,
    ) -> Values {
        let chosen: Vec<_> = selection.iter().filter_map(|s| kinds.target(s)).collect();
        self.own()
            .iter()
            .filter(|(key, _)| {
                let (unit, attribute) = key;
                let (_, cell) = cells::plain(attribute);
                chosen.iter().any(|target| {
                    &target.unit == unit && target.cell.is_none_or(|c| cell == Some(c))
                }) && family.is_none_or(|f| f.matches(attribute))
            })
            .map(|(key, entry)| (key.clone(), entry.clone()))
            .collect()
    }

    fn store_palette(
        &mut self,
        family: crate::palettes::Family,
        text: &str,
        selection: &[String],
        kinds: &Kinds,
    ) -> Result<String, String> {
        let selected: Values = self
            .selected_values(selection, kinds, Some(family))
            .into_iter()
            .filter(|(k, _)| family.allows(&k.1))
            .collect();
        let dynamic: BTreeSet<String> = selected
            .values()
            .filter_map(|e| e.preset.as_ref())
            .filter(|id| self.show.group_recipes.rules.contains_key(*id))
            .cloned()
            .collect();
        let new: BTreeMap<Key, u16> = selected.iter().map(|(k, e)| (k.clone(), e.value)).collect();
        if new.is_empty() {
            return Err("select fixtures and set values in the palette family first".into());
        }
        let pool = self.show.palettes.pool_mut(family);
        let (text, said) = name_and_type(text, pool)?;
        let id = pool.make(&text)?;
        let object = pool.get_mut(&id).ok_or("the palette is gone")?;
        let p = &mut object.holds;
        let to = said.unwrap_or(p.recorded_as);
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        let whole = whole_units(kinds, &new)
            .into_iter()
            .map(|(k, v)| {
                let at = sources.saved_at(&k, to);
                (k, (v, at))
            })
            .collect();
        save_layered(&mut p.values, &mut p.layers, &whole, false, &sources);
        p.recorded_as = to;
        let mode = p.mode;
        let name = object.about.name.clone();
        // A palette contains values, not group rules. When storing from a
        // dynamic programmer in Reference mode, create a new logical link for
        // the complete group; do not convert selected members to fixed entries.
        // Partial/overlapping/overridden groups cannot be relinked unambiguously.
        if mode == crate::palettes::ApplyMode::Reference {
            for old in &dynamic {
                let rule = self
                    .show
                    .group_recipes
                    .rules
                    .get(old)
                    .ok_or("group recipe gone")?
                    .clone();
                let keys = Self::recipe_keys(&self.show, kinds, &rule)?;
                if keys.is_empty()
                    || keys.iter().any(|key| {
                        selected.get(key).and_then(|e| e.preset.as_deref()) != Some(old.as_str())
                    })
                {
                    return Err("select the whole dynamic group without overrides to relink a Reference palette; use an Absolute palette for a snapshot of selected values".into());
                }
                let candidate = crate::recipes::Rule {
                    value: crate::recipes::Value::Linked(id.clone()),
                    ..rule
                };
                let replacement = self.show.group_recipes.add(candidate);
                let resolved = Self::resolved_recipe(&self.show, kinds, &replacement)?;
                if keys
                    .iter()
                    .any(|k| resolved.get(k).map(|e| e.value) != new.get(k).copied())
                {
                    return Err("the palette would change the dynamic programmer; store compatible values or use Absolute mode".into());
                }
                let hand = self.hands.0.get_mut(&self.hand).ok_or("programmer gone")?;
                hand.recipes.remove(old);
                hand.recipes.insert(replacement);
            }
        }
        let own = self.own_mut();
        for key in new.keys() {
            if let Some(entry) = own.get_mut(key) {
                if entry.preset.as_ref().is_some_and(|p| dynamic.contains(p)) {
                    // The recipe compiler will replace the old group cache.
                    continue;
                }
                entry.preset = (mode == crate::palettes::ApplyMode::Reference).then(|| id.clone());
            }
        }
        let changed = self.follow_palette(&id, kinds)?;
        Ok(format!(
            "{} palette {name} stored, {changed} values changed in cues",
            family.word()
        ))
    }

    /// Keep recipes required by the current show and recoverable trash, but
    /// don't let a discarded programmer operation pin a palette/group forever.
    fn retained_recipe_ids(&self) -> BTreeSet<String> {
        let mut ids = self.show.group_recipes.authored_ids();
        for hand in self.hands.0.values() {
            ids.extend(hand.recipes.iter().cloned());
        }
        for list in self.show.lists.values() {
            ids.extend(
                list.cues
                    .linked_presets()
                    .into_iter()
                    .filter(|id| self.show.group_recipes.rules.contains_key(id)),
            );
        }
        for thrown in self.show.deleted.iter() {
            ids.extend(thrown.alone.group_recipes.authored_ids());
        }
        ids
    }

    fn prune_recipe_orphans(&mut self) {
        let ids = self.retained_recipe_ids();
        self.show
            .group_recipes
            .rules
            .retain(|id, _| ids.contains(id));
    }

    fn palette_users(&self, id: &str) -> Vec<String> {
        let mut used = Vec::new();
        for (number, hand) in &self.hands.0 {
            if hand
                .values
                .values()
                .any(|e| e.preset.as_deref() == Some(id))
            {
                used.push(format!("programmer {number}"));
            }
        }
        for (preset, units) in &self.show.palette_links {
            if units.values().any(|attrs| attrs.values().any(|p| p == id)) {
                used.push(format!("preset {preset}"));
            }
        }
        for list in self.show.lists.values() {
            for cue in list.cues.order() {
                if list
                    .cues
                    .linked(&cue, id)
                    .is_ok_and(|keys| !keys.is_empty())
                {
                    used.push(self.call_cue(list, &cue));
                }
            }
        }
        let retained = self.retained_recipe_ids();
        for (key, rule) in &self.show.group_recipes.rules {
            if retained.contains(key)
                && matches!(&rule.value, crate::recipes::Value::Linked(source) if source == id)
            {
                used.push(format!("group recipe {key}"));
            }
        }
        used
    }

    fn palette_mode(
        &mut self,
        family: crate::palettes::Family,
        word: &str,
        mode: crate::palettes::ApplyMode,
    ) -> Result<String, String> {
        let pool = self.show.palettes.pool_mut(family);
        let id = pool.find(word)?;
        let object = pool.get_mut(&id).ok_or("the palette is gone")?;
        object.holds.mode = mode;
        Ok(format!(
            "{} palette {} apply mode: {mode:?}",
            family.word(),
            object.about.exact()
        ))
    }

    fn store_preset_subset(
        &mut self,
        text: &str,
        selection: &[String],
        kinds: &Kinds,
        family: Option<crate::palettes::Family>,
    ) -> Result<String, String> {
        let new = self.selected_values(selection, kinds, family);
        if new.is_empty() {
            return Err("no selected programmer values to store".into());
        }
        let mut assigned = BTreeSet::new();
        let chosen: Vec<_> = selection.iter().filter_map(|s| kinds.target(s)).collect();
        let selected = |key: &Key| {
            let cell = cells::plain(&key.1).1;
            chosen
                .iter()
                .any(|t| t.unit == key.0 && t.cell.is_none_or(|c| cell == Some(c)))
        };
        for rule_id in &self.hands.0[&self.hand].recipes {
            let rule = &self.show.group_recipes.rules[rule_id];
            if family.is_some_and(|f| !f.matches(&rule.attribute)) {
                continue;
            }
            let keys = Self::recipe_keys(&self.show, kinds, rule)?;
            if keys.iter().any(selected) {
                if !keys.iter().all(selected) {
                    return Err(
                        "select all members of the group recipe to store it in a preset".into(),
                    );
                }
                assigned.insert(rule_id.clone());
            }
        }
        let (text, said) = name_and_type(text, &self.show.presets)?;
        let id = self.show.presets.make(&text)?;
        let to = said.unwrap_or_else(|| saved_as(&self.show, &id));
        let mut generated = self
            .show
            .group_recipes
            .presets
            .get(&id)
            .cloned()
            .unwrap_or_default();
        // A recall of this preset is an alias of its original authored rule,
        // not a new rule that depends recursively on the preset being stored.
        let mut aliases = BTreeMap::new();
        for recalled in assigned.clone() {
            if matches!(&self.show.group_recipes.rules[&recalled].value,
                crate::recipes::Value::Linked(source) if source == &id)
            {
                let original = generated
                    .keys()
                    .find(|old| self.show.group_recipes.same_target(old, &recalled))
                    .cloned()
                    .ok_or("recalled group rule has no original in this preset")?;
                assigned.remove(&recalled);
                assigned.insert(original.clone());
                aliases.insert(recalled, original);
            }
        }
        // Replacing a group removes its old generated cache; explicit entries stay.
        let replaced: Vec<_> = generated
            .keys()
            .filter(|old| {
                assigned
                    .iter()
                    .any(|new| self.show.group_recipes.same_target(old, new))
            })
            .cloned()
            .collect();
        if let Some(object) = self.show.presets.get_mut(&id) {
            for old in replaced {
                if let Some(keys) = generated.remove(&old) {
                    for (unit, attr) in keys {
                        if let Some(Level::Each(each)) = object.holds.get_mut(&attr) {
                            each.remove(&unit);
                        }
                    }
                }
            }
        }
        for keys in generated.values_mut() {
            keys.retain(|key| !new.contains_key(key));
        }
        for rule in &assigned {
            generated.entry(rule.clone()).or_default();
        }
        let dynamic_attributes: BTreeSet<_> = generated
            .keys()
            .map(|r| self.show.group_recipes.rules[r].attribute.clone())
            .collect();
        let old_layers = self.show.preset_shared(&id);
        let before = old_layers.is_none();
        let mut layers = old_layers.cloned().unwrap_or_default();
        let mut values = BTreeMap::new();
        let mut links = Vec::new();
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        for (key, entry) in &new {
            let link = entry.preset.as_ref().and_then(|source| {
                if self.show.palettes.get(source).is_some() {
                    Some(source.clone())
                } else {
                    self.show
                        .palette_links
                        .get(source)?
                        .get(&key.0)?
                        .get(&key.1)
                        .cloned()
                }
            });
            // An attributed palette link belongs to this fixture and attribute.
            // Never promote it to a shared layer with another fixture's value.
            let recipe = entry
                .preset
                .as_ref()
                .and_then(|r| aliases.get(r).or_else(|| assigned.contains(r).then_some(r)));
            if let Some(rule) = recipe {
                generated
                    .entry(rule.clone())
                    .or_default()
                    .insert(key.clone());
            }
            let at = if link.is_some() || dynamic_attributes.contains(&key.1) {
                At::Own
            } else {
                sources.saved_at(key, to)
            };
            values.insert(key.clone(), (entry.value, at));
            links.push((key.clone(), link));
        }
        let object = self.show.presets.get_mut(&id).ok_or("the preset is gone")?;
        // Do not collapse linked cells into a whole-fixture entry.
        save_layered(&mut object.holds, &mut layers, &values, before, &sources);
        let name = object.about.name.clone();
        self.show.set_preset_shared(&id, Some(layers))?;
        self.show.set_preset_type(&id, to)?;
        for (key, link) in links {
            crate::palettes::link(&mut self.show.palette_links, &id, &key, link);
        }
        if !generated.is_empty() {
            self.show
                .group_recipes
                .presets
                .insert(id.clone(), generated);
        }
        self.link_own(
            new.iter()
                .filter(|(_, e)| {
                    e.preset
                        .as_ref()
                        .is_none_or(|r| !assigned.contains(r) && !aliases.contains_key(r))
                })
                .map(|(key, _)| key),
            &id,
        );
        let changed = self.follow_preset(&id, kinds);
        self.rebuild_recipes(kinds)?;
        Ok(format!(
            "preset {name} stored, {changed} values changed in cues"
        ))
    }

    fn follow_palette(&mut self, id: &str, kinds: &Kinds) -> Result<usize, String> {
        let object = self.show.palettes.get(id).ok_or("the palette is gone")?;
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        let taking = sources.of(&object.holds.values, Some(&object.holds.layers));
        let mut dependent = BTreeMap::<String, BTreeMap<Key, u16>>::new();
        for (preset, units) in &self.show.palette_links {
            for (unit, attrs) in units {
                for (attribute, source) in attrs {
                    if source != id {
                        continue;
                    }
                    let key = (unit.clone(), attribute.clone());
                    let value = taking
                        .value(&key)
                        .ok_or("palette edit would remove a linked preset value")?;
                    dependent
                        .entry(preset.clone())
                        .or_default()
                        .insert(key, value);
                }
            }
        }
        let linked = |e: &Entry| e.preset.as_deref() == Some(id);
        for hand in self.hands.0.values_mut() {
            if hand.values.values().any(linked) {
                for (key, e) in Arc::make_mut(&mut hand.values) {
                    if linked(e) {
                        e.value = taking
                            .value(key)
                            .ok_or("palette edit would remove a programmer value")?;
                    }
                }
            }
        }
        let mut changed = 0;
        for list in self.show.lists.values_mut() {
            for cue in list.cues.order() {
                if list
                    .cues
                    .linked(&cue, id)
                    .map_err(text)?
                    .iter()
                    .any(|k| taking.value(k).is_none())
                {
                    return Err("palette edit would remove a linked cue value".into());
                }
            }
            changed += list.cues.update_links(id, |k| taking.value(k));
        }
        for (preset, values) in dependent {
            let obj = self
                .show
                .presets
                .get_mut(&preset)
                .ok_or("linked preset is gone")?;
            for ((unit, attribute), value) in values {
                put_own(&mut obj.holds, &unit, attribute, value);
            }
            changed += self.follow_preset(&preset, kinds);
        }
        self.rebuild_recipes(kinds)?;
        Ok(changed)
    }

    /// Say that these values of the programmer come from this preset.
    fn link_own<'a>(&mut self, keys: impl Iterator<Item = &'a Key>, id: &str) {
        let values = self.own_mut();
        for key in keys {
            if let Some(entry) = values.get_mut(key) {
                entry.preset = Some(id.to_string());
            }
        }
    }

    /// Give what comes from a preset or palette its values, in all programmers
    /// and cue lists. Returns how many values changed in cues.
    fn follow_preset(&mut self, id: &str, kinds: &Kinds) -> usize {
        self.follow_since(id, kinds, None)
    }

    /// [`State::follow_preset`], but with `was` only for what it gives another
    /// value than `was` did. The rest keep theirs. Cues lose the link of what
    /// is left alone, so the caller links that again.
    fn follow_since(&mut self, id: &str, kinds: &Kinds, was: Option<&Taking>) -> usize {
        let preset = self.show.presets.get(id);
        let preset = preset.map(|p| (&p.holds, self.show.preset_shared.get(id)));
        let palette = || self.show.palettes.get(id);
        let from = preset.or_else(|| palette().map(|p| (&p.holds.values, Some(&p.holds.layers))));
        let Some((values, layers)) = from else {
            return 0;
        };
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        let taking = sources.of(values, layers);
        let new = |key: &Key| {
            let value = taking.value(key);
            value.filter(|&v| was.is_none_or(|was| was.value(key) != Some(v)))
        };
        let linked = |e: &Entry| e.preset.as_deref() == Some(id);
        for hand in self.hands.0.values_mut() {
            if hand.values.values().any(linked) {
                for (key, entry) in Arc::make_mut(&mut hand.values) {
                    if linked(entry) {
                        entry.value = new(key).unwrap_or(entry.value);
                    }
                }
            }
        }
        let lists = self.show.lists.values_mut();
        lists.map(|l| l.cues.update_links(id, new)).sum()
    }

    /// Give presets that use a palette, programmers and cues what presets and
    /// palettes have now that a unit can have another type or family. A value
    /// that is not given any more stays, and so does its link, so that opening
    /// the show changes nothing.
    ///
    /// A preset without layers can take from another unit, so a move in the
    /// patch can change what it gives. It is only followed where the families,
    /// which were `before`, or its palettes change that.
    fn follow_layers(&mut self, kinds: &Kinds, before: &Families) {
        let old = self.show.presets.iter();
        let old = old.filter(|(id, _)| !self.show.preset_shared.contains_key(*id));
        let old: BTreeMap<String, Preset> =
            old.map(|(id, p)| (id.clone(), p.holds.clone())).collect();
        // First the presets, as what uses them takes their values from them.
        self.take_from_palettes(kinds);
        let palettes = self.show.palettes.iter().map(|(_, id, _)| id);
        let presets = self.show.presets.iter().map(|(id, _)| id);
        let ids: Vec<String> = presets.chain(palettes).cloned().collect();
        for id in ids {
            let mut linked = Vec::new();
            for (&at, list) in &self.show.lists {
                for cue in list.cues.order() {
                    let keys = list.cues.linked(&cue, &id).unwrap_or_default();
                    linked.extend(keys.into_iter().map(|k| (at, cue.clone(), k)));
                }
            }
            match old.get(&id) {
                Some(preset) => {
                    let sources = Sources::new(kinds, before, &self.show.variables);
                    self.follow_since(&id, kinds, Some(&sources.of(preset, None)));
                }
                None => {
                    self.follow_preset(&id, kinds);
                }
            }
            // Those that got no new value lost their link.
            for (at, cue, (unit, attribute)) in linked {
                if let Some(list) = self.show.lists.get_mut(&at) {
                    // It was linked just now, so it can be again.
                    let _ = list.cues.link(&cue, &unit, &attribute, &id);
                }
            }
        }
    }

    /// Give each preset the values that its palettes have for its units now.
    fn take_from_palettes(&mut self, kinds: &Kinds) {
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        for (preset, units) in &self.show.palette_links {
            let Some(object) = self.show.presets.get_mut(preset) else {
                continue;
            };
            for (unit, attributes) in units {
                for (attribute, palette) in attributes {
                    let Some(palette) = self.show.palettes.get(palette) else {
                        continue;
                    };
                    let taking = sources.of(&palette.holds.values, Some(&palette.holds.layers));
                    let key = (unit.clone(), attribute.clone());
                    if let Some(value) = taking.value(&key) {
                        put_own(&mut object.holds, unit, key.1, value);
                    }
                }
            }
        }
    }

    /// Put a preset in the programmer for the selected units.
    fn recall(
        &mut self,
        word: &str,
        units: &[String],
        kinds: &Kinds,
        part: Option<&str>,
    ) -> Result<String, String> {
        self.recall_from(word, units, kinds, part, None)
    }

    fn recall_from(
        &mut self,
        word: &str,
        units: &[String],
        kinds: &Kinds,
        part: Option<&str>,
        family: Option<crate::palettes::Family>,
    ) -> Result<String, String> {
        let (from, name, preset, layers, linked) = if let Some(family) = family {
            let pool = self
                .show
                .palettes
                .pool(family)
                .ok_or("that palette pool is empty")?;
            let id = pool.find(word)?;
            let object = pool.get(&id).ok_or("the palette is gone")?;
            (
                id,
                &object.about.name,
                &object.holds.values,
                Some(&object.holds.layers),
                object.holds.mode == crate::palettes::ApplyMode::Reference,
            )
        } else {
            let id = self.show.presets.find(word)?;
            let object = self.show.presets.get(&id).ok_or("the preset is gone")?;
            let layers = self.show.preset_shared(&id);
            (id, &object.about.name, &object.holds, layers, true)
        };
        if units.is_empty() {
            return Err("select units first, for example f 1 thru 12".into());
        }
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        let taking = sources.of(preset, layers);
        let mut hit = 0;
        let mut new = Values::new();
        // The keys that each of the selected ones got.
        let mut given: Vec<Vec<Key>> = Vec::new();
        let targets: Vec<Target> = units.iter().filter_map(|id| kinds.target(id)).collect();
        for (id, target) in units.iter().zip(&targets) {
            let mut any = false;
            let mut got = Vec::new();
            let kind = kinds.of.get(&target.unit).map(String::as_str);
            let names = taking.names(kind).flat_map(|name| {
                // With an effect go its variables, also if the preset has none.
                let of = match effects::split(name) {
                    Some((of, Param::Form)) => Some(of),
                    _ => None,
                };
                let more = of.map(|of| [Param::Sizeby.of(of), Param::Speedby.of(of)]);
                std::iter::once(name.clone()).chain(more.into_iter().flatten())
            });
            for attribute in names {
                let plain = effects::split(&attribute).map_or(attribute.as_str(), |(a, _)| a);
                let plain = cells::plain(plain).0;
                if part.is_some_and(|part| cues::group_of(&plain) != part) {
                    continue;
                }
                let attribute = &attribute;
                // Values for a cell go only there, the others where they fit.
                let keys: Vec<Key> = match cells::plain(attribute) {
                    (_, Some(c)) => {
                        let here = target.cell.is_none_or(|t| t == c);
                        let key = (target.unit.clone(), attribute.clone());
                        [key]
                            .into_iter()
                            .filter(|k| here && kinds.takes(k))
                            .collect()
                    }
                    _ => {
                        let having = kinds.having(std::slice::from_ref(id), attribute);
                        having.iter().map(|t| t.key(attribute)).collect()
                    }
                };
                for key in keys {
                    if let Some(value) = taking.value(&key) {
                        let preset = linked.then(|| from.clone());
                        got.push(key.clone());
                        new.insert(key, Entry { value, preset });
                        any = true;
                    }
                }
            }
            hit += usize::from(any);
            given.push(got);
        }
        let recipes = self
            .show
            .group_recipes
            .presets
            .get(&from)
            .cloned()
            .unwrap_or_default();
        let mut assigned = Vec::new();
        for (id, cached) in recipes {
            let rule = &self.show.group_recipes.rules[&id];
            let plain = effects::split(&rule.attribute).map_or(rule.attribute.as_str(), |(a, _)| a);
            if part.is_some_and(|part| cues::group_of(&cells::plain(plain).0) != part) {
                continue;
            }
            let keys = Self::recipe_keys(&self.show, kinds, rule)?;
            let chosen = |key: &Key| {
                targets.iter().any(|t| {
                    t.unit == key.0 && t.cell.is_none_or(|c| cells::plain(&key.1).1 == Some(c))
                })
            };
            if !keys.iter().any(chosen) {
                continue;
            }
            if !keys.iter().all(chosen) {
                return Err("select all members of the group recipe to recall this preset".into());
            }
            for key in cached {
                new.remove(&key);
            }
            assigned.push(crate::recipes::Rule {
                group: rule.group.clone(),
                attribute: rule.attribute.clone(),
                value: crate::recipes::Value::Linked(from.clone()),
            });
        }
        if hit == 0 {
            return Err(format!("{name} has no values for the selected units"));
        }
        let reply = format!("{name} on {hit} of {}", amount(&targets));
        place_again(&mut new, &given, preset);
        self.touched.extend(new.keys().cloned());
        self.own_mut().extend(new);
        if !assigned.is_empty() {
            for rule in assigned {
                let id = self.show.group_recipes.add(rule);
                let hand = self
                    .hands
                    .0
                    .get_mut(&self.hand)
                    .ok_or("programmer is gone")?;
                hand.recipes
                    .retain(|old| !self.show.group_recipes.same_target(old, &id));
                hand.recipes.insert(id);
            }
            self.rebuild_recipes(kinds)?;
        }
        Ok(reply)
    }

    /// The cue engine's delete/restore logic works on the actual authored
    /// fixed values. Do not let a generated fixture cache become a fixed
    /// tracking shield when moving or bringing back a dynamic cue.
    fn strip_recipe_cache(
        cues: &mut CueList,
        recipes: &crate::recipes::Recipes,
        at: u64,
    ) -> Result<(), String> {
        for cue in cues.order() {
            let data = recipes.cue_data(at, &cue);
            let mut keys: BTreeSet<Key> = cues
                .changes(&cue)
                .map_err(text)?
                .keys()
                .filter(|key| {
                    cues.link_in(&cue, key)
                        .is_some_and(|id| recipes.rules.contains_key(&id))
                })
                .cloned()
                .collect();
            if !keys.is_empty() && data.ids.is_empty() && data.shields.is_empty() {
                return Err("cue has a legacy partial group block; use a whole group block or remove that block before moving cues".into());
            }
            for shield in data.shields.values() {
                keys.extend(
                    shield
                        .releases
                        .iter()
                        .filter(|key| cues.changes(&cue).is_ok_and(|c| c.get(*key) == Some(&None)))
                        .cloned(),
                );
            }
            if cues.parts(&cue).map_err(text)?.iter().any(|(part, p)| {
                p.keys.iter().any(|key| {
                    keys.contains(key)
                        && cues
                            .link_in(&cue, key)
                            .and_then(|id| data.parts.get(&id).copied())
                            != Some(*part)
                })
            }) {
                return Err("cue has fixture-specific group timing; remove that timing or use a whole group part before moving cues".into());
            }
            for key in keys {
                cues.unset(&cue, &key).map_err(text)?;
            }
        }
        Ok(())
    }

    fn delete(&mut self, what: &str, word: &str, kinds: &Kinds) -> Result<String, String> {
        match what {
            "cue" => {
                let id = self.cue(word)?;
                let at = self.list;
                let next_id = self.show.lists[&at].cues.after(&id);
                let mut selected = vec![id.clone()];
                selected.extend(next_id.iter().cloned());
                let dynamic = self.show.group_recipes.cues.contains_key(&at) || self.show.group_recipes.shields.contains_key(&at);
                let mut alone = Show::default();
                // What the next cue's references are for stays theirs.
                let mut referenced = BTreeSet::new();
                if let Some(next) = next_id.as_ref().filter(|_| dynamic) {
                    referenced = self.referenced_keys(&self.show.group_recipes.cue_data(at, next), kinds)?;
                }
                if dynamic {
                    alone.group_recipes = self.show.group_recipes.only_cues(at, &selected);
                    let rules = &self.show.group_recipes;
                    Self::strip_recipe_cache(&mut self.show.lists.get_mut(&at).ok_or("list gone")?.cues, rules, at)?;
                    if let Some(next) = &next_id {
                        let after = self.show.lists[&at].cues.is_block(next).map_err(text)?;
                        let combined = rules.merge_cue_data(rules.cue_data(at, &id), rules.cue_data(at, next), after);
                        self.show.group_recipes.set_cue_data(at, next, combined);
                    }
                    self.show.group_recipes.set_cue_data(at, &id, crate::recipes::CueRecipes::default());
                }
                let list = self.the_list(at);
                let next = next_id.as_deref().map(|n| list.cues.only(n)).transpose().map_err(text)?;
                let mut kept = List::new(at);
                kept.cues = list.cues.only(&id).map_err(text)?;
                list.cues.delete_cue(&id).map_err(text)?;
                if let (Some(next_id), Some(before)) = (&next_id, &next) {
                    let had = before.changes(next_id).map_err(text)?;
                    for key in referenced.iter().filter(|k| !had.contains_key(*k)) {
                        list.cues.unset(next_id, key).map_err(text)?;
                    }
                }
                if let Some(marks) = list.cue_marks.remove(&id) { kept.cue_marks.insert(id.clone(), marks); }
                list.gone.insert(id.clone());
                alone.lists.insert(at, kept);
                self.show.deleted.put(What::Cue(at, id, next), alone)?;
                Ok(format!("cue {word} deleted, the other cues look the same"))
            }
            "list" => {
                let id = self.find_list(word)?;
                if id == MAIN {
                    let name = list_name(&self.show.lists[&id]);
                    return Err(format!("{name} is always there. Its cues can be deleted"));
                }
                let mut gone = self.show.lists.remove(&id).ok_or("the list is gone")?;
                let mut alone = Show::default();
                if self.show.group_recipes.cues.contains_key(&id) || self.show.group_recipes.shields.contains_key(&id) {
                    let order = gone.cues.order();
                    alone.group_recipes = self.show.group_recipes.only_cues(id, &order);
                    Self::strip_recipe_cache(&mut gone.cues, &self.show.group_recipes, id)?;
                    for cue in order { self.show.group_recipes.set_cue_data(id, &cue, crate::recipes::CueRecipes::default()); }
                }
                self.show.lists_gone.insert(id);
                if self.list == id { self.list = MAIN; }
                let number = gone.number;
                alone.main().number = self.show.lists[&MAIN].number;
                alone.lists.insert(id, gone);
                self.show.deleted.put(What::List(id), alone)?;
                Ok(format!("list {number} deleted"))
            }
            "group" => {
                self.prune_recipe_orphans();
                let id = self.show.groups.find(word)?;
                if self.show.group_recipes.rules.values().any(|r| r.group == id) { return Err("group is used by a reference recipe; keep the group and change its members".into()); }
                let alone = Show {
                    groups: self.show.groups.only(&id),
                    ..Show::default()
                };
                let gone = self.show.groups.remove(&id).ok_or("the group is gone")?;
                self.show.deleted.put(What::Group(id), alone)?;
                Ok(format!("group {} deleted", gone.about.name))
            }
            "timeline" => {
                let id = self.show.timelines.find(word)?;
                let name = self.show.delete_timeline(&id)?;
                Ok(format!("timeline {name} deleted"))
            }
            "calendar" => {
                let id = self.show.calendar.find(word)?;
                let name = self.show.delete_calendar_entry(&id)?;
                Ok(format!("calendar entry {name} deleted"))
            }
            "target" => {
                let id = self.show.targets.find(word)?;
                let name = self.show.delete_target(&id)?;
                Ok(format!("target {name} deleted"))
            }
            "master" => {
                let id = self.show.masters.find(word)?;
                let alone = Show {
                    masters: self.show.masters.only(&id),
                    ..Show::default()
                };
                let gone = self.show.masters.remove(&id).ok_or("the master is gone")?;
                self.show.deleted.put(What::Master(id), alone)?;
                Ok(format!("master {} deleted", gone.about.name))
            }
            "macro" => {
                let id = self.show.macros.find(word)?;
                let alone = Show {
                    macros: self.show.macros.only(&id),
                    ..Show::default()
                };
                let gone = self.show.macros.remove(&id).ok_or("the macro is gone")?;
                self.show.deleted.put(What::Macro(id), alone)?;
                Ok(format!("macro {} deleted", gone.about.name))
            }
            "effect" => {
                let id = self.show.effects.find(word)?;
                let name = self.show.delete_effect(&id)?;
                Ok(format!("effect {name} deleted"))
            }
            "preset" => {
                self.prune_recipe_orphans();
                let id = self.show.presets.find(word)?;
                if self.show.group_recipes.rules.values().any(|r| matches!(&r.value, crate::recipes::Value::Linked(source) if source == &id)) { return Err("preset is used as the value source of a group recipe".into()); }
                // Effects keep the values too, as they are now, which takes its layers.
                // Where there is no room for them, the levels are left empty.
                let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
                let left_out = expand(&self.show, kinds).1;
                let mut order: Vec<_> = self.show.effects.iter().collect();
                // Those that are played come first.
                order.sort_by_key(|(effect, _)| left_out.contains(effect));
                let mut levels: usize = order.iter().map(|(_, o)| o.holds.unit_levels()).sum();
                let mut kept = Vec::new();
                let mut left = Vec::new();
                let mut emptied = Vec::new();
                for (effect, object) in order {
                    let mut stored = object.holds.clone();
                    let mut changed = stored.let_go(&id, |name| {
                        preset_level(&self.show, &sources, &id, name)
                    });
                    if changed.is_empty() {
                        continue;
                    }
                    let before = object.holds.unit_levels();
                    if levels - before + stored.unit_levels() > library::MAX_UNIT_LEVELS {
                        stored = object.holds.clone();
                        changed = stored.let_go(&id, |_| library::Level::Units(Arc::default()));
                        let about = &object.about;
                        emptied.push(format!("effect {} {}", about.exact(), about.name));
                    }
                    levels = levels - before + stored.unit_levels();
                    kept.push((effect.clone(), stored));
                    left.extend(changed.into_iter().map(|(at, l)| (effect.clone(), at, l)));
                }
                for (effect, stored) in kept {
                    let object = self.show.effects.get_mut(&effect);
                    object.ok_or("the effect is gone")?.holds = stored;
                }
                self.show.check_effects()?;
                let mut alone = Show {
                    presets: self.show.presets.only(&id),
                    ..Show::default()
                };
                alone.set_preset_type(&id, self.show.preset_type(&id))?;
                self.show.set_preset_type(&id, PresetType::ColourFamily)?;
                alone.set_preset_shared(&id, self.show.preset_shared(&id).cloned())?;
                if self.show.group_recipes.presets.contains_key(&id) {
                    alone.group_recipes = self.show.group_recipes.only_preset(&id);
                    self.show.group_recipes.presets.remove(&id);
                }
                if let Some(links) = self.show.palette_links.remove(&id) { alone.palette_links.insert(id.clone(), links); }
                self.show.set_preset_shared(&id, None)?;
                let gone = self.show.presets.remove(&id).ok_or("the preset is gone")?;
                let mut used = Vec::new();
                for (at, list) in &self.show.lists {
                    for cue in list.cues.order() {
                        let keys = list.cues.linked(&cue, &id).map_err(text)?;
                        if !keys.is_empty() {
                            used.push((*at, cue, keys));
                        }
                    }
                }
                self.show.deleted.put(What::Preset(id.clone(), used, left), alone)?;
                for list in self.show.lists.values_mut() {
                    list.cues.update_links(&id, |_| None);
                }
                for hand in self.hands.0.values_mut() {
                    self.show.fit(hand, |_| true);
                }
                let mut reply = format!(
                    "preset {} deleted, cues keep their values",
                    gone.about.name
                );
                if !emptied.is_empty() {
                    let all = emptied.join(", ");
                    reply += &format!(". {}, so {all} got no values from it", too_many_levels());
                }
                Ok(reply)
            }
            _ => Err(
                "delete cue NUMBER, delete list NUMBER, delete group NAME, delete preset NAME or delete macro NAME. A number works for all"
                    .into(),
            ),
        }
    }

    /// Without a name it is called by its number.
    /// Keep the things in a command by their id. A cue without a list is of
    /// the one that is worked with now.
    fn keep_ids(&self, line: &str) -> Result<Line, String> {
        if let Some(commands) = crate::words::translate_beside(line, &self.taken)? {
            if let [command] = commands.as_slice() {
                return self.keep_ids_plain(command);
            }
            // Keep the compound operator grammar intact, but retain references
            // to groups, presets and effects by their stable IDs.
            let words: Vec<_> = line.split_whitespace().collect();
            // Names of other desks as ours, so that `CP 3` keeps its palette.
            let words = crate::words::renamed(&words);
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let mut pieces = Vec::new();
            let mut at = 0;
            while at < words.len() {
                let keyword = words[at].to_ascii_lowercase();
                let next = words
                    .get(at + 1)
                    .filter(|n| objects::Number::parse(n).is_ok());
                let family = crate::palettes::Family::parse(&keyword).ok();
                if keyword == "palette"
                    || family.is_some()
                        && words
                            .get(at + 1)
                            .is_some_and(|s| s.eq_ignore_ascii_case("palette"))
                {
                    let family = if keyword == "palette" {
                        crate::palettes::Family::parse(
                            words.get(at + 1).ok_or("palette family missing")?,
                        )?
                    } else {
                        family.unwrap()
                    };
                    let number = words.get(at + 2).ok_or("palette number missing")?;
                    let pool = self
                        .show
                        .palettes
                        .pool(family)
                        .ok_or("that palette pool is empty")?;
                    pieces.push(Piece::Text(format!("Palette {}", family.word())));
                    pieces.push(Piece::Palette(pool.find(number)?));
                    at += 3;
                    continue;
                }
                let reference = match (keyword.as_str(), next) {
                    ("group", Some(n)) => Some(Piece::Group(self.show.groups.find(n)?)),
                    ("color" | "position" | "beam", Some(n)) => {
                        let f = family.unwrap();
                        let pool = self
                            .show
                            .palettes
                            .pool(f)
                            .ok_or("that palette pool is empty")?;
                        Some(Piece::Palette(pool.find(n)?))
                    }
                    ("preset", Some(n)) => Some(Piece::Preset(self.show.presets.find(n)?)),
                    ("effect", Some(n)) => Some(Piece::Effect(self.show.effects.find(n)?)),
                    _ => None,
                };
                if let Some(reference) = reference {
                    if keyword != "group" {
                        pieces.push(Piece::Text(words[at].into()));
                    }
                    pieces.push(reference);
                    at += 2;
                } else {
                    pieces.push(Piece::Text(words[at].into()));
                    at += 1;
                }
            }
            return Ok(pieces);
        }
        self.keep_ids_plain(line)
    }

    fn keep_ids_plain(&self, line: &str) -> Result<Line, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let show = &self.show;
        let say = |words: &[&str]| Piece::Text(words.join(" "));
        let list = |word: &str| self.find_list(word).map(Piece::List);
        Ok(match &words[..] {
            [w @ ("g" | "b" | "r"), at] if *at != "all" => vec![say(&[w]), list(at)?],
            [w @ ("priority" | "fader"), much, at, part] => {
                vec![say(&[w, much]), list(at)?, say(&[part])]
            }
            [w @ ("level" | "priority" | "mix" | "tracking" | "fadein" | "fader" | "release"), much, at] =>
            {
                vec![say(&[w, much]), list(at)?]
            }
            ["c", number, at @ ..] if at.len() < 2 => {
                let at = at.first().map_or(Ok(self.list), |at| self.find_list(at))?;
                let found = show.lists[&at].cues.find_number(number).map_err(text)?;
                let id = found.ok_or_else(|| format!("no cue {number}"))?;
                vec![say(&["c"]), Piece::Cue(at, id)]
            }
            ["list", rest @ ..] if rest.len() == 1 || self.find_list(&rest.join(" ")).is_ok() => {
                vec![say(&["list"]), list(&rest.join(" "))?]
            }
            ["palette-use", family, number] => {
                let f = crate::palettes::Family::parse(family)?;
                let pool = show.palettes.pool(f).ok_or("that palette pool is empty")?;
                vec![
                    say(&["palette-use", family]),
                    Piece::Palette(pool.find(number)?),
                ]
            }
            ["f-reference", number] => {
                vec![Piece::Group(show.groups.find(number)?), say(&["Reference"])]
            }
            ["use-part", part, number] => vec![
                say(&["use-part", part]),
                Piece::Preset(show.presets.find(number)?),
            ],
            ["use", rest @ ..] if !rest.is_empty() => {
                vec![
                    say(&["use"]),
                    Piece::Preset(show.presets.find(&rest.join(" "))?),
                ]
            }
            ["effect", "off" | "size" | "rate", ..] => vec![say(&words)],
            ["effect", which, "new", _, ..] if is_number(which) => vec![say(&words)],
            ["effect", which, "set" | "shape" | "add" | "remove", rest @ ..]
                if is_number(which) && !rest.is_empty() =>
            {
                vec![
                    say(&["effect"]),
                    Piece::Effect(show.effects.find(which)?),
                    say(&words[2..]),
                ]
            }
            ["effect", which, "action" | "step", k, rest @ ..]
                if is_number(which) && is_number(k) && !rest.is_empty() =>
            {
                let effect = Piece::Effect(show.effects.find(which)?);
                let mut pieces = vec![say(&["effect"]), effect];
                // One preset keeps its identity too. A range goes by numbers.
                let at = words.iter().position(|w| *w == "preset");
                let preset = at.and_then(|at| {
                    let id = show.presets.find(&words[at + 1..].join(" ")).ok()?;
                    Some((at, id))
                });
                match preset {
                    Some((at, id)) => {
                        pieces.extend([say(&words[2..=at]), Piece::Preset(id)]);
                    }
                    None => pieces.push(say(&words[2..])),
                }
                pieces
            }
            ["effect", rest @ ..] if !rest.is_empty() => {
                vec![
                    say(&["effect"]),
                    Piece::Effect(show.effects.find(&rest.join(" "))?),
                ]
            }
            ["run", rest @ ..] if !rest.is_empty() => {
                vec![
                    say(&["run"]),
                    Piece::Macro(show.macros.find(&rest.join(" "))?),
                ]
            }
            ["snapshot", rest @ ..] if !rest.is_empty() => {
                let rest = rest.join(" ");
                let id = |which: &str| show.snapshots.find(which).map(Piece::Snapshot);
                match actions::snapshot_change(&rest) {
                    // It names what is to be, not what is there.
                    Some((_, "save")) => vec![say(&words)],
                    Some((which, off)) => vec![say(&["snapshot"]), id(which)?, say(&[off])],
                    None => vec![say(&["snapshot"]), id(&rest)?],
                }
            }
            ["f", "group", number] => vec![say(&["f"]), Piece::Group(show.groups.find(number)?)],
            ["aim", rest @ ..] => self.keep_aim(rest)?.unwrap_or_else(|| vec![say(&words)]),
            ["f", rest @ ..]
                if rest.first().is_some_and(|w| w.parse::<f64>().is_err())
                    && show.groups.find(&rest.join(" ")).is_ok() =>
            {
                vec![
                    say(&["f"]),
                    Piece::Group(show.groups.find(&rest.join(" "))?),
                ]
            }
            _ => vec![say(&words)],
        })
    }

    /// `aim` with its groups and its target by their ids. `None` if it has
    /// neither, so that it is kept as it is written.
    fn keep_aim(&self, words: &[&str]) -> Result<Option<Line>, String> {
        let show = &self.show;
        let (units, end, target) = match at_target(&show.targets, words) {
            Some(found) => {
                let (units, id) = found?;
                (units, "at target".to_string(), Some(id))
            }
            None => match words {
                [units @ .., "at", x, y, z] => (units, format!("at {x} {y} {z}"), None),
                _ => return Ok(None),
            },
        };
        let written = units.join(" ");
        // As `f` reads them. What ends in a comma is refused when it is done.
        let spaced = written.replace([',', '+'], " ").replace('-', " thru ");
        let spaced: Vec<&str> = spaced.split_whitespace().collect();
        let mut line = Vec::new();
        let mut text = vec!["aim"];
        let mut rest = spaced.as_slice();
        while let [first, tail @ ..] = rest {
            if let Some((id, tail)) = group_at(&show.groups, rest)? {
                if !text.is_empty() {
                    line.push(Piece::Text(text.join(" ")));
                    text.clear();
                }
                line.push(Piece::Group(id));
                rest = tail;
            } else {
                text.push(first);
                rest = tail;
            }
        }
        if line.is_empty() || written.ends_with([',', '+']) {
            let start = || Piece::Text(format!("aim {written} {end}"));
            return Ok(target.map(|id| vec![start(), Piece::Target(id)]));
        }
        text.push(&end);
        line.push(Piece::Text(text.join(" ")));
        line.extend(target.map(Piece::Target));
        Ok(Some(line))
    }

    /// The command with the numbers of today.
    fn command_of(&self, line: &Line) -> Result<String, String> {
        let command = self.command_kept(line)?;
        // Also in a show file edited by hand.
        match actions::is_switch(&command) {
            true => Err(SWITCH_LATER.into()),
            false => Ok(command),
        }
    }

    fn command_kept(&self, line: &Line) -> Result<String, String> {
        let show = &self.show;
        let word = |piece: &Piece| {
            Some(match piece {
                Piece::Text(text) => text.clone(),
                Piece::List(id) => show.lists.get(id)?.number.to_string(),
                Piece::Cue(at, id) => {
                    let list = show.lists.get(at)?;
                    format!("{} {}", list.cues.number(id).ok()?, list.number)
                }
                Piece::Group(id) => format!("group {}", show.groups.get(id)?.about.number),
                Piece::Preset(id) => show.presets.get(id)?.about.exact().to_string(),
                Piece::Palette(id) => show.palettes.get(id)?.about.exact().to_string(),
                Piece::Target(id) => show.targets.get(id)?.about.number.to_string(),
                Piece::Effect(id) => show.effects.get(id)?.about.number.to_string(),
                Piece::Macro(id) => show.macros.get(id)?.about.number.to_string(),
                Piece::Snapshot(id) => show.snapshots.get(id)?.about.number.to_string(),
            })
        };
        let mut words = Vec::new();
        let mut at = 0;
        while at < line.len() {
            if let (Piece::Text(family), Some(Piece::Preset(id))) = (&line[at], line.get(at + 1)) {
                if matches!(
                    family.to_ascii_lowercase().as_str(),
                    "color" | "position" | "beam"
                ) {
                    let preset = show.presets.get(id).ok_or("what it is for was deleted")?;
                    words.push(format!("Preset {} {family}", preset.about.exact()));
                    at += 2;
                    continue;
                }
            }
            words.push(word(&line[at]).ok_or("what it is for was deleted")?);
            at += 1;
        }
        Ok(words.join(" "))
    }

    /// What a command does, in words.
    fn key_does(&self, line: &Line) -> String {
        let show = &self.show;
        let of = |kind: &str, a: &About| format!("{kind} {} {}", a.exact(), a.name);
        let thing = |piece: &Piece| match piece {
            Piece::Text(_) => None,
            Piece::List(id) => show.lists.get(id).map(call_list),
            Piece::Cue(at, id) => {
                let list = show.lists.get(at).filter(|l| l.cues.number(id).is_ok());
                list.map(|l| self.call_cue(l, id))
            }
            Piece::Group(id) => show.groups.get(id).map(|g| of("group", &g.about)),
            Piece::Preset(id) => show.presets.get(id).map(|p| of("preset", &p.about)),
            Piece::Palette(id) => show.palettes.get(id).map(|p| of("palette", &p.about)),
            Piece::Target(id) => show.targets.get(id).map(|t| of("target", &t.about)),
            Piece::Macro(id) => show.macros.get(id).map(|m| of("macro", &m.about)),
            Piece::Snapshot(id) => show.snapshots.get(id).map(|s| of("snapshot", &s.about)),
            Piece::Effect(id) => show.effects.get(id).map(|e| of("effect", &e.about)),
        };
        let Ok(command) = self.command_of(line) else {
            return "what it is for was deleted".into();
        };
        let things: Vec<String> = line.iter().filter_map(thing).collect();
        if let Some(long) = command.strip_prefix("wait ") {
            return format!("Wait: {long}");
        }
        let name = actions::name_of(&command).unwrap_or(actions::SET);
        // All of an aim, as its things alone do not say which units go where.
        let aim = matches!(&line[..], [Piece::Text(t), ..] if t == "aim" || t.starts_with("aim "));
        if aim && !things.is_empty() {
            let word = |piece: &Piece| match piece {
                Piece::Text(text) => Some(text.clone()),
                // The text before it has the word `target`.
                Piece::Target(id) => {
                    let about = &show.targets.get(id)?.about;
                    Some(format!("{} {}", about.exact(), about.name))
                }
                other => thing(other),
            };
            let all = line.iter().filter_map(word).collect::<Vec<_>>().join(" ");
            return format!("{name}: {}", all.strip_prefix("aim ").unwrap_or(&all));
        }
        match things.is_empty() {
            true if actions::ACTIONS.iter().any(|a| a.start() == command) => name.to_string(),
            true => format!("{name}: {command}"),
            false => format!("{name}: {}", things.join(", ")),
        }
    }

    fn save_macro(&mut self, text: &str, lines: Vec<Line>) -> Result<String, String> {
        let steps = lines.len();
        if steps > MAX_STEPS {
            return Err(format!("a macro has at most {MAX_STEPS} steps"));
        }
        let id = self.show.macros.make(text)?;
        let object = self.show.macros.get_mut(&id).ok_or("the macro is gone")?;
        object.holds = lines;
        let About { number, name, .. } = &object.about;
        Ok(format!("macro {number} {name} has {steps} steps"))
    }

    fn save_snapshot(&mut self, text: &str, on: Vec<Playing>) -> Result<String, String> {
        // A list can stay at a cue that was deleted while it was on.
        let gone = |p: &&Playing| {
            let list = self.show.lists.get(&p.list);
            list.is_none_or(|l| l.cues.number(&p.cue).is_err())
        };
        if let Some(playing) = on.iter().find(gone) {
            let list = self.show.lists.get(&playing.list);
            let list = list.map_or("a list".into(), call_list);
            return Err(format!(
                "{list} is at a cue that was deleted. Start another cue in it, or release it"
            ));
        }
        snapshots::check(&on)?;
        let id = self.show.snapshots.make(text)?;
        let object = self.show.snapshots.get_mut(&id);
        let object = object.ok_or("the snapshot is gone")?;
        check_snapshot_name(&object.about.name)?;
        let lists = match on.len() {
            1 => "1 cue list".into(),
            n => format!("{n} cue lists"),
        };
        object.holds = on;
        let About { number, name, .. } = &object.about;
        Ok(format!("snapshot {number} {name} has {lists}"))
    }

    fn remove_snapshot(&mut self, which: &str) -> Result<String, String> {
        let id = self.show.snapshots.find(which)?;
        let gone = self.show.snapshots.remove(&id);
        let gone = gone.ok_or("the snapshot is gone")?;
        let About { number, name, .. } = gone.about;
        let found = self.on_keys(|p| *p == Piece::Snapshot(id.clone()));
        Ok(format!("snapshot {number} {name} removed{found}"))
    }

    fn snapshot_for_use(&self, which: &str) -> Result<(String, Vec<Playing>), String> {
        let id = self.show.snapshots.find(which)?;
        let object = self.show.snapshots.get(&id);
        let object = object.ok_or("the snapshot is gone")?;
        let About { number, name, .. } = &object.about;
        let called = format!("snapshot {number} {name}");
        for playing in &object.holds {
            let gone = match self.show.lists.get(&playing.list) {
                None => self.gone_list(playing.list),
                Some(list) if list.cues.number(&playing.cue).is_err() => {
                    self.gone_cue(playing.list, list, &playing.cue)
                }
                Some(_) => continue,
            };
            return Err(format!("{called} needs {gone}. Nothing was changed"));
        }
        Ok((called, object.holds.clone()))
    }

    /// What to call a list that is not there any more.
    fn gone_list(&self, id: u64) -> String {
        let kept = self.show.deleted.iter().find_map(|t| match t.what {
            What::List(list) if list == id => t.alone.lists.get(&id),
            _ => None,
        });
        match kept {
            Some(list) => format!("{}, which was deleted", call_list(list)),
            None => "a cue list that is gone".into(),
        }
    }

    /// The same for a cue of a list that is there.
    fn gone_cue(&self, at: u64, list: &List, id: &str) -> String {
        let kept = self.show.deleted.iter().find_map(|t| match &t.what {
            What::Cue(of, cue, _) if *of == at && cue == id => t.alone.lists.get(&at),
            _ => None,
        });
        let list = call_list(list);
        match kept {
            Some(kept) => format!("{} of {list}, which was deleted", call_cue(kept, id)),
            None => format!("a cue of {list} that is gone"),
        }
    }

    /// Before the step `before`, or last.
    fn add_step(
        &mut self,
        which: &str,
        before: Option<&str>,
        line: &str,
    ) -> Result<String, String> {
        let kept = self.keep_ids(line)?;
        if !keys::fits(&kept) {
            return Err("the command is too long".into());
        }
        let does = self.key_does(&kept);
        let id = self.show.macros.find(which)?;
        let object = self.show.macros.get_mut(&id).ok_or("the macro is gone")?;
        if object.holds.len() == MAX_STEPS {
            return Err(format!("a macro has at most {MAX_STEPS} steps"));
        }
        let name = &object.about.name;
        let last = object.holds.len() + 1;
        let step = match before {
            None => last,
            Some(n) => {
                let step = n.parse().ok().filter(|n| (1..last).contains(n));
                step.ok_or_else(|| format!("{name} has no step {n}"))?
            }
        };
        object.holds.insert(step - 1, kept);
        Ok(format!("step {step} of {name}: {does}"))
    }

    fn cut_step(&mut self, which: &str, step: &str) -> Result<String, String> {
        let id = self.show.macros.find(which)?;
        let object = self.show.macros.get_mut(&id).ok_or("the macro is gone")?;
        let name = object.about.name.clone();
        let at = step.parse::<usize>().ok();
        let at = at.filter(|n| (1..=object.holds.len()).contains(n));
        let at = at.ok_or_else(|| format!("{name} has no step {step}"))?;
        let gone = object.holds.remove(at - 1);
        Ok(format!("no longer in {name}: {}", self.key_does(&gone)))
    }

    fn macro_lines(&self) -> String {
        let mut lines = Vec::new();
        for (_, m) in self.show.macros.iter() {
            lines.push(format!("{} {}", m.about.number, m.about.name));
            for (i, line) in m.holds.iter().enumerate() {
                let what = match self.command_of(line) {
                    Ok(command) => format!("{command} ({})", self.key_does(line)),
                    Err(e) => e,
                };
                lines.push(format!("  {}. {what}", i + 1));
            }
        }
        match lines.is_empty() {
            true => "no macros".into(),
            false => lines.join("\n"),
        }
    }

    fn set_key(&mut self, key: &str, line: &str) -> Result<String, String> {
        // Old shows may still have F12. Let their binding be removed.
        let key = if key.eq_ignore_ascii_case("F12") && line == "off" {
            "F12".to_string()
        } else {
            keys::name(key)?
        };
        let old = self.show.keys.0.get(&key).cloned();
        let was = old.map(|old| self.key_does(&old));
        if line == "off" {
            let was = was.ok_or_else(|| format!("{key} does nothing"))?;
            self.show.keys.0.remove(&key);
            return Ok(format!("{key} does nothing now. It was: {was}"));
        }
        let line = self.keep_ids(line)?;
        let does = self.key_does(&line);
        self.show.keys.0.insert(key.clone(), line);
        self.show.keys.check()?;
        Ok(match was.filter(|was| *was != does) {
            Some(was) => format!("{key} is for: {does}. It was for: {was}"),
            None => format!("{key} is for: {does}"),
        })
    }

    fn key_lines(&self) -> String {
        let keys = self.show.keys.0.iter();
        let line = |(key, line): (&String, &Line)| match self.command_of(line) {
            Ok(command) => format!("{key}: {command} ({})", self.key_does(line)),
            Err(e) => format!("{key}: {e}"),
        };
        let lines: Vec<String> = keys.map(line).collect();
        match lines.is_empty() {
            true => "no key does anything".into(),
            false => lines.join("\n"),
        }
    }

    fn map_variable(&mut self, input: &str, which: &str) -> Result<String, String> {
        let found = self.show.variables.find(which);
        let number = found.ok_or_else(|| format!("no variable {which}"))?;
        if self.show.variables.calculation(number).is_some() {
            return Err(format!(
                "variable {which} is calculated, so it cannot be set by hand"
            ));
        }
        self.map(input, Control::Fader(Fader::Variable(number)))
    }

    /// Without a name it is the grand master.
    fn map_master(&mut self, input: &str, which: &str) -> Result<String, String> {
        let fader = match which {
            "" => Fader::Master,
            which => Fader::Named(self.show.masters.find(which)?),
        };
        self.map(input, Control::Fader(fader))
    }

    fn map_level(&mut self, input: &str, list: &str) -> Result<String, String> {
        let list = self.find_list(list)?;
        self.map(input, Control::Fader(Fader::List(list)))
    }

    /// What it does when let go stays, if it is a button already.
    fn map_press(&mut self, input: &str, line: &str) -> Result<String, String> {
        let press = self.keep_ids(line)?;
        let release = match self.show.controls.0.get(input) {
            Some(Control::Button { release, .. }) => release.clone(),
            _ => None,
        };
        self.map(input, Control::Button { press, release })
    }

    fn map_release(&mut self, input: &str, line: &str) -> Result<String, String> {
        check_input(input)?;
        let Some(Control::Button { press, .. }) = self.show.controls.0.get(input) else {
            return Err(format!(
                "{input} is not a button yet. Use map {input} do COMMAND first"
            ));
        };
        let press = press.clone();
        let release = Some(self.keep_ids(line)?);
        self.map(input, Control::Button { press, release })
    }

    fn map(&mut self, input: &str, control: Control) -> Result<String, String> {
        check_input(input)?;
        let does = self.control_does(&control);
        let old = self.show.controls.0.insert(input.to_string(), control);
        self.show.controls.check()?;
        let was = old.map(|old| self.control_does(&old));
        Ok(match was.filter(|was| *was != does) {
            Some(was) => format!("{input} is for: {does}. It was for: {was}"),
            None => format!("{input} is for: {does}"),
        })
    }

    fn use_midi(&mut self, name: &str, on: bool) -> Result<String, String> {
        let changed = match on {
            true => self.show.midi.insert(name.to_string()),
            false => self.show.midi.remove(name),
        };
        check_midi(&self.show.midi)?;
        Ok(match (on, changed) {
            (true, true) => format!("MIDI input {name} is used"),
            (true, false) => format!("MIDI input {name} is used already"),
            (false, true) => format!("MIDI input {name} is not used any more"),
            (false, false) => format!("MIDI input {name} is not used"),
        })
    }

    /// `midi clock NAME` and `midi clock off`.
    fn use_clock(&mut self, name: Option<String>) -> Result<String, String> {
        if let Some(name) = name {
            check_midi(&BTreeSet::from([name.clone()]))?;
            let reply = format!("the MIDI clock is from {name}");
            self.show.midi_clock = Some(name);
            return Ok(reply);
        }
        if self.show.midi_clock.take().is_some() {
            return Ok("no MIDI input is used for the clock".into());
        }
        // Else an input named clock could not be left off.
        match self.show.midi.contains("clock") {
            true => self.use_midi("clock", false),
            false => Ok("no MIDI input was used for the clock".into()),
        }
    }

    /// `sound input NAME` and `sound input off`.
    fn use_sound(&mut self, name: Option<String>) -> Result<String, String> {
        if let Some(name) = name {
            check_sound_input(&name)?;
            let reply = format!("the beat of the sound is from {name}");
            self.show.sound_input = Some(name);
            return Ok(reply);
        }
        Ok(match self.show.sound_input.take() {
            Some(_) => "no sound input is used".into(),
            None => "no sound input was used".into(),
        })
    }

    /// `sound follow VARIABLE all|low|high [GAIN]` and `sound follow off`.
    fn follow_sound(&mut self, follow: Option<(&str, Band, u8)>) -> Result<String, String> {
        let Some((which, band, gain)) = follow else {
            return Ok(match self.show.sound_follow.take() {
                Some(_) => "the sound is followed no more".into(),
                None => "the sound was not followed".into(),
            });
        };
        let found = self.show.variables.find(which);
        let variable = found.ok_or_else(|| format!("no variable {which}"))?;
        if let Some(text) = self.show.variables.calculation(variable) {
            return Err(format!(
                "variable {variable} is calculated as {text}, so it cannot be set"
            ));
        }
        self.show.sound_follow = Some(Follow {
            variable,
            band,
            gain,
        });
        let mut reply = format!("the level of the sound goes to variable {variable}");
        if self.show.sound_input.is_none() {
            reply += ". No sound input is chosen, so it is at 0";
        }
        Ok(reply)
    }

    /// Refuse to remove or calculate the variable that follows the sound.
    fn not_followed(&self, number: u16) -> Result<(), String> {
        match self.show.sound_follow {
            Some(f) if f.variable == number => Err(format!(
                "the sound is followed into variable {number}: sound follow off ends that"
            )),
            _ => Ok(()),
        }
    }

    fn unmap(&mut self, input: &str) -> Result<String, String> {
        check_input(input)?;
        let old = self.show.controls.0.remove(input);
        let old = old.ok_or_else(|| format!("{input} does nothing"))?;
        let was = self.control_does(&old);
        Ok(format!("{input} does nothing now. It was: {was}"))
    }

    /// What a control does, in words.
    fn control_does(&self, control: &Control) -> String {
        let show = &self.show;
        let gone = || "what it is for was deleted".to_string();
        match control {
            Control::Fader(Fader::Variable(n)) => {
                let found = show.variables.iter().find(|(of, _)| of == n);
                found.map_or_else(gone, |(n, name)| format!("variable {n} {name}"))
            }
            Control::Fader(Fader::Master) => "the grand master".into(),
            Control::Fader(Fader::Named(id)) => {
                let found = show.masters.get(id).map(|m| &m.about);
                found.map_or_else(gone, |a| format!("master {} {}", a.exact(), a.name))
            }
            Control::Fader(Fader::List(id)) => {
                let found = show.lists.get(id);
                found.map_or_else(gone, |l| format!("the level of {}", call_list(l)))
            }
            Control::Button { press, release } => {
                let does = self.key_does(press);
                match release {
                    Some(line) => format!("{does}. When let go: {}", self.key_does(line)),
                    None => does,
                }
            }
        }
    }

    /// The calendar entry with this number.
    fn entry(&mut self, which: &str) -> Result<&mut Object<calendar::Entry>, String> {
        let id = self.show.calendar.find(which)?;
        let entry = self.show.calendar.get_mut(&id);
        entry.ok_or_else(|| "the entry is gone".into())
    }

    /// A new entry for `NAME` or `NUMBER NAME`. It never changes one that is
    /// there.
    /// `timeline add [FREE] NAME [rate RATE]`
    fn add_timeline(&mut self, words: &[&str]) -> Result<String, String> {
        let (words, rate) = match words {
            [name @ .., "rate", rate] => {
                let rate = Rate::named(rate).ok_or_else(|| format!("{rate} is not a rate"))?;
                (name, rate)
            }
            name => (name, Rate::Fps30),
        };
        let text = words.join(" ");
        let (number, name) = match words {
            [first, rest @ ..] if is_number(first) => (Some(*first), rest.join(" ")),
            _ => (None, text.clone()),
        };
        if name.is_empty() {
            return Err("the timeline needs a name".into());
        }
        for taken in number.into_iter().chain([name.as_str()]) {
            if let Ok(id) = self.show.timelines.find(taken) {
                let about = &self
                    .show
                    .timelines
                    .get(&id)
                    .ok_or("the timeline is gone")?
                    .about;
                return Err(format!(
                    "timeline {} is called {} already",
                    about.exact(),
                    about.name
                ));
            }
        }
        let id = self.show.set_timeline(&text, Timeline::new(rate))?;
        let about = &self
            .show
            .timelines
            .get(&id)
            .ok_or("the timeline is gone")?
            .about;
        Ok(format!(
            "timeline {} {} added, at rate {}",
            about.number,
            about.name,
            rate.name()
        ))
    }

    /// Change the timeline with this number or name, and check it.
    fn change_timeline(
        &mut self,
        which: &str,
        change: impl FnOnce(&mut Timeline) -> Result<String, String>,
    ) -> Result<String, String> {
        let id = self.show.timelines.find(which)?;
        let found = self.show.timelines.get_mut(&id);
        let found = found.ok_or("the timeline is gone")?;
        let said = change(&mut found.holds)?;
        found.holds.sort();
        found.holds.check()?;
        let about = &found.about;
        Ok(format!("timeline {} {}: {said}", about.exact(), about.name))
    }

    /// `timeline NUMBER at TIME do COMMAND`
    fn add_event(&mut self, which: &str, time: &str, command: Line) -> Result<String, String> {
        let does = self.key_does(&command);
        self.change_timeline(which, |t| {
            let at = Timecode::parse(t.rate, time)?.frame();
            t.events.push(timeline::Event { at, command });
            Ok(format!("at {time}: {does}"))
        })
    }

    /// `timeline NUMBER event EVENT [at TIME] do COMMAND`
    fn change_event(
        &mut self,
        which: &str,
        event: &str,
        time: Option<&str>,
        command: Line,
    ) -> Result<String, String> {
        let does = self.key_does(&command);
        self.change_timeline(which, |t| {
            let at = event.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            let found = at.and_then(|at| t.events.get_mut(at));
            let found = found.ok_or_else(|| format!("there is no event {event}"))?;
            found.command = command;
            let Some(time) = time else {
                return Ok(format!("event {event} now does {does}"));
            };
            found.at = Timecode::parse(t.rate, time)?.frame();
            Ok(format!("event {event} is now at {time} and does {does}"))
        })
    }

    /// `timeline NUMBER marker MARKER off`, `at TIME` and `name NAME`.
    fn change_marker(
        &mut self,
        which: &str,
        marker: &str,
        words: &[&str],
    ) -> Result<String, String> {
        self.change_timeline(which, |t| {
            let at = marker.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            let at = at.filter(|at| *at < t.markers.len());
            let at = at.ok_or_else(|| format!("there is no marker {marker}"))?;
            match words {
                ["off"] => {
                    t.markers.remove(at);
                    Ok(format!("marker {marker} removed"))
                }
                ["at", time] => {
                    t.markers[at].at = Timecode::parse(t.rate, time)?.frame();
                    Ok(format!("marker {marker} is now at {time}"))
                }
                ["name", name @ ..] if !name.is_empty() => {
                    t.markers[at].name = name.join(" ");
                    Ok(format!("marker {marker} is now called {}", name.join(" ")))
                }
                _ => Err(actions::wrong_use("timeline")),
            }
        })
    }

    fn add_entry(&mut self, text: &str, entry: calendar::Entry) -> Result<String, String> {
        let (first, rest) = text.split_once(' ').unwrap_or((text, ""));
        let (number, name) = match first.parse::<u64>() {
            Ok(_) => (Some(first), rest),
            Err(_) => (None, text),
        };
        if name.is_empty() {
            return Err("the entry needs a name".into());
        }
        for taken in number.into_iter().chain([name]) {
            if let Ok(id) = self.show.calendar.find(taken) {
                let about = &self
                    .show
                    .calendar
                    .get(&id)
                    .ok_or("the entry is gone")?
                    .about;
                return Err(format!(
                    "calendar entry {} is called {} already",
                    about.exact(),
                    about.name
                ));
            }
        }
        let id = self.show.set_calendar_entry(text, entry)?;
        let entry = self.show.calendar.get(&id).ok_or("the entry is gone")?;
        let number = entry.about.number;
        Ok(format!("calendar entry {}", self.calendar_line(number)))
    }

    /// Without a word about a missed time, that of before is kept.
    fn time_entry(
        &mut self,
        which: &str,
        timing: calendar::Timing,
        missed: Option<calendar::Missed>,
    ) -> Result<String, String> {
        let entry = self.entry(which)?;
        entry.holds.when = timing;
        entry.holds.missed = missed.unwrap_or(entry.holds.missed);
        let number = entry.about.number;
        Ok(format!("calendar entry {}", self.calendar_line(number)))
    }

    fn place_calendar(&mut self, to: Option<sun::Place>) -> Result<String, String> {
        self.show.set_calendar_place(to)?;
        Ok(match self.show.calendar_place() {
            Some(at) => format!(
                "the place of the calendar is {} {}",
                at.latitude, at.longitude
            ),
            None => "the calendar has no place".into(),
        })
    }

    /// The entry with this number, as `calendar` lists it.
    fn calendar_line(&self, number: u64) -> String {
        let mut entries = self.show.calendar.iter();
        let found = entries.find(|(_, e)| e.about.number == number);
        found.map_or_else(String::new, |(_, entry)| {
            let holds = &entry.holds;
            let does = self.command_of(&holds.command);
            format!(
                "{number} {}{}: {} do {}",
                entry.about.name,
                if holds.on { "" } else { " (off)" },
                calendar::timing_words(&holds.when, holds.missed),
                does.unwrap_or_else(|e| format!("({e})"))
            )
        })
    }

    fn calendar_lines(&self) -> String {
        let switch = if self.show.calendar_off { "off" } else { "on" };
        let mut lines = vec![match self.show.calendar_place() {
            Some(at) => format!(
                "the calendar is {switch}. Its place is {} {}",
                at.latitude, at.longitude
            ),
            None => format!("the calendar is {switch}. It has no place for sunrise and sunset"),
        }];
        let entries = self.show.calendar.iter();
        lines.extend(entries.map(|(_, e)| self.calendar_line(e.about.number)));
        if self.show.calendar.is_empty() {
            lines.push("no entries".into());
        }
        lines.join("\n")
    }

    /// Where the song with this number is. The first is 1.
    fn song_at(&self, number: &str) -> Result<usize, String> {
        let at = number.parse::<usize>().ok();
        let at = at.filter(|n| (1..=self.show.songs.len()).contains(n));
        let at = at.ok_or_else(|| format!("there is no song {number}"))?;
        Ok(at - 1)
    }

    fn add_song(&mut self, name: &str) -> Result<String, String> {
        self.show.songs.push(Song {
            name: name.into(),
            command: None,
        });
        songs::check(&self.show.songs)?;
        Ok(format!("song {} is {name}", self.show.songs.len()))
    }

    fn name_song(&mut self, number: &str, name: &str) -> Result<String, String> {
        let at = self.song_at(number)?;
        self.show.songs[at].name = name.into();
        songs::check(&self.show.songs)?;
        Ok(format!("song {} is now called {name}", at + 1))
    }

    fn set_song(&mut self, number: &str, line: &str) -> Result<String, String> {
        let at = self.song_at(number)?;
        let kept = self.keep_ids(line)?;
        if !keys::fits(&kept) {
            return Err("the command is too long".into());
        }
        let does = self.key_does(&kept);
        let old = self.show.songs[at].command.replace(kept);
        let was = old.map(|old| self.key_does(&old));
        let name = &self.show.songs[at].name;
        let reply = format!("song {} {name} does: {does}", at + 1);
        Ok(match was.filter(|was| *was != does) {
            Some(was) => format!("{reply}. It did: {was}"),
            None => reply,
        })
    }

    fn move_song(&mut self, number: &str, to: &str) -> Result<String, String> {
        let (at, to) = (self.song_at(number)?, self.song_at(to)?);
        let song = self.show.songs.remove(at);
        let reply = format!("{} is now song {}", song.name, to + 1);
        self.show.songs.insert(to, song);
        Ok(reply)
    }

    fn remove_song(&mut self, number: &str) -> Result<String, String> {
        let at = self.song_at(number)?;
        let gone = self.show.songs.remove(at);
        Ok(format!(
            "song {} {} is no longer in the setlist",
            at + 1,
            gone.name
        ))
    }

    /// Which keys, macros, songs, calendar entries, timelines and inputs are for this, to put after an answer.
    fn on_keys(&self, is: impl Fn(&Piece) -> bool) -> String {
        let keys = self.show.keys.0.iter();
        let keys = keys.filter(|(_, line)| line.iter().any(&is));
        let keys: Vec<&str> = keys.map(|(key, _)| key.as_str()).collect();
        let macros = self.show.macros.iter();
        let macros = macros.filter(|(_, m)| m.holds.iter().flatten().any(&is));
        let macros: Vec<&str> = macros.map(|(_, m)| m.about.name.as_str()).collect();
        let mut found = String::new();
        if !keys.is_empty() {
            found += &format!(". On the key {}", keys.join(", "));
        }
        if !macros.is_empty() {
            found += &format!(". In the macro {}", macros.join(", "));
        }
        let songs = self.show.songs.iter();
        let songs = songs.filter(|s| s.command.iter().flatten().any(&is));
        let songs: Vec<&str> = songs.map(|s| s.name.as_str()).collect();
        if !songs.is_empty() {
            found += &format!(". In the song {}", songs.join(", "));
        }
        let entries = self.show.calendar.iter();
        let entries = entries.filter(|(_, e)| e.holds.command.iter().any(&is));
        let entries: Vec<&str> = entries.map(|(_, e)| e.about.name.as_str()).collect();
        if !entries.is_empty() {
            found += &format!(". In the calendar entry {}", entries.join(", "));
        }
        let timelines = self.show.timelines.iter();
        let timelines = timelines.filter(|(_, t)| {
            let mut pieces = t.holds.events.iter().flat_map(|e| &e.command);
            pieces.any(&is)
        });
        let timelines: Vec<&str> = timelines.map(|(_, t)| t.about.name.as_str()).collect();
        if !timelines.is_empty() {
            found += &format!(". In the timeline {}", timelines.join(", "));
        }
        let controls = self.show.controls.0.iter();
        let controls = controls.filter(|(_, control)| match control {
            Control::Button { press, release } => {
                let mut pieces = press.iter().chain(release.iter().flatten());
                pieces.any(&is)
            }
            Control::Fader(_) => false,
        });
        let inputs: Vec<&str> = controls.map(|(input, _)| input.as_str()).collect();
        if !inputs.is_empty() {
            found += &format!(". On the input {}", inputs.join(", "));
        }
        found
    }

    /// What was deleted, newest first, with what to ask for it by.
    fn thrown(&self) -> Vec<(u64, String)> {
        let call = |t: &Thrown| {
            let of = |kind: &str, a: Option<&About>| {
                a.map_or(String::new(), |a| {
                    format!("{kind} {} {}", a.exact(), a.name)
                })
            };
            match &t.what {
                What::Group(id) => of("group", t.alone.groups.get(id).map(|o| &o.about)),
                What::Palette(id) => t
                    .alone
                    .palettes
                    .iter()
                    .find(|(_, key, _)| *key == id)
                    .map_or_else(String::new, |(f, _, o)| {
                        of(&format!("{} palette", f.word()), Some(&o.about))
                    }),
                What::Preset(id, ..) => of("preset", t.alone.presets.get(id).map(|o| &o.about)),
                What::Master(id) => of("master", t.alone.masters.get(id).map(|o| &o.about)),
                What::Macro(id) => of("macro", t.alone.macros.get(id).map(|o| &o.about)),
                What::Target(id) => of("target", t.alone.targets.get(id).map(|o| &o.about)),
                What::Calendar(id) => {
                    of("calendar entry", t.alone.calendar.get(id).map(|o| &o.about))
                }
                What::Timeline(id) => of("timeline", t.alone.timelines.get(id).map(|o| &o.about)),
                What::Effect(id) => of("effect", t.alone.effects.get(id).map(|o| &o.about)),
                What::List(id) => t.alone.lists.get(id).map_or(String::new(), call_list),
                What::Cue(list, id, _) => {
                    let kept = t.alone.lists.get(list);
                    let cue = kept.map_or(String::new(), |l| call_cue(l, id));
                    match self.show.lists.get(list) {
                        Some(_) if self.show.lists.len() == 1 => cue,
                        Some(list) => format!("{cue} in {}", call_list(list)),
                        None => format!("{cue} in a deleted list"),
                    }
                }
            }
        };
        let all = self.show.deleted.iter();
        all.map(|t| (t.number, call(t))).collect()
    }

    fn deleted(&self) -> String {
        let all = self.thrown();
        let lines: Vec<String> = all.iter().map(|(n, what)| format!("{n}: {what}")).collect();
        match lines.is_empty() {
            true => "nothing was deleted".into(),
            false => lines.join("\n"),
        }
    }

    /// Make cues that were away fit the units and presets of today.
    fn refresh(&self, cues: &mut CueList, kinds: &Kinds) -> Result<(), String> {
        cues.retain(|key| kinds.takes(key));
        let mut away = BTreeSet::new();
        for id in cues.order() {
            let shifts = cues.shifts(&id).map_err(text)?.values();
            away.extend(shifts.flat_map(|s| s.units.iter().cloned()));
        }
        away.retain(|unit| kinds.target(unit).is_none());
        cues.forget_units(&away.into_iter().collect::<Vec<_>>());
        let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
        for id in cues.linked_presets() {
            if self.show.group_recipes.rules.contains_key(&id) {
                let values = Self::resolved_recipe(&self.show, kinds, &id)?;
                for cue in cues.order() {
                    for key in cues.linked(&cue, &id).map_err(text)? {
                        if !values.contains_key(&key) {
                            cues.unset(&cue, &key).map_err(text)?;
                        }
                    }
                }
                cues.update_links(&id, |key| values.get(key).map(|e| e.value));
            } else {
                let preset = self.show.presets.get(&id);
                let shared = self.show.preset_shared.get(&id);
                let taking = preset.map(|p| sources.of(&p.holds, shared)).or_else(|| {
                    self.show
                        .palettes
                        .get(&id)
                        .map(|p| sources.of(&p.holds.values, Some(&p.holds.layers)))
                });
                cues.update_links(&id, |key| taking.as_ref()?.value(key));
            }
        }
        Ok(())
    }

    /// Bring back something that was deleted, with the id that it had.
    fn restore(&mut self, which: Option<&str>, kinds: &Kinds) -> Result<String, String> {
        let mut all = self.show.deleted.iter();
        let thrown = match which {
            None => all.next().ok_or("nothing was deleted")?,
            Some(word) => all
                .find(|t| word.parse() == Ok(t.number))
                .ok_or_else(|| format!("nothing deleted has number {word}. See deleted"))?,
        };
        let thrown = thrown.clone();
        drop(all);
        let alone = &thrown.alone;
        let lost = "it is no longer whole";
        let what = match &thrown.what {
            What::Group(id) => {
                let mut group = alone.groups.get(id).ok_or(lost)?.clone();
                let had = !group.holds.is_empty();
                group.holds.retain(|unit| kinds.target(unit).is_some());
                if had && group.holds.is_empty() {
                    let name = group.about.name;
                    return Err(format!("the units of group {name} are not in the patch"));
                }
                self.show.groups.put(id, group)?;
                let about = &self.show.groups.get(id).ok_or(lost)?.about;
                format!("group {} {}", about.exact(), about.name)
            }
            What::Palette(id) => {
                let (family, _, object) = alone
                    .palettes
                    .iter()
                    .find(|(_, key, _)| *key == id)
                    .ok_or(lost)?;
                let mut palette = object.clone();
                for (attribute, level) in &mut palette.holds.values {
                    if let Level::Each(each) = level {
                        each.retain(|unit, _| kinds.takes(&(unit.clone(), attribute.clone())));
                    }
                }
                palette
                    .holds
                    .values
                    .retain(|_, v| !matches!(v, Level::Each(each) if each.is_empty()));
                let pool = self.show.palettes.pool_mut(family);
                pool.put(id, palette)?;
                let about = &pool.get(id).ok_or(lost)?.about;
                format!("{} palette {} {}", family.word(), about.exact(), about.name)
            }
            What::Preset(id, used, left) => {
                let mut preset = alone.presets.get(id).ok_or(lost)?.clone();
                for level in preset.holds.values_mut() {
                    if let Level::Each(each) = level {
                        each.retain(|unit, _| kinds.target(unit).is_some());
                    }
                }
                let holds = preset.holds.clone();
                self.show.presets.put(id, preset)?;
                self.show.set_preset_type(id, alone.preset_type(id))?;
                self.show
                    .set_preset_shared(id, alone.preset_shared(id).cloned())?;
                if let Some(rules) = alone.group_recipes.presets.get(id) {
                    let mut rules = rules.clone();
                    for keys in rules.values_mut() {
                        keys.retain(|key| kinds.takes(key));
                    }
                    self.show.group_recipes.presets.insert(id.clone(), rules);
                }
                if let Some(links) = alone.palette_links.get(id) {
                    let mut links = links.clone();
                    for (unit, attrs) in &mut links {
                        attrs.retain(|attr, _| kinds.takes(&(unit.clone(), attr.clone())));
                    }
                    links.retain(|_, attrs| !attrs.is_empty());
                    if links
                        .values()
                        .flat_map(|attrs| attrs.values())
                        .any(|p| self.show.palettes.get(p).is_none())
                    {
                        return Err("a palette of this preset was deleted; restore it first".into());
                    }
                    self.show.palette_links.insert(id.clone(), links);
                }
                let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
                let taking = sources.of(&holds, self.show.preset_shared.get(id));
                // The cues that still have its values use it again.
                for (at, cue, keys) in used {
                    let Some(list) = self.show.lists.get_mut(at) else {
                        continue;
                    };
                    for key in keys {
                        let value = taking.value(key);
                        let now = list.cues.changes(cue).ok().and_then(|c| c.get(key));
                        let other = list.cues.is_linked(cue, key);
                        if value.is_some() && now == Some(&value) && !other {
                            list.cues.link(cue, &key.0, &key.1, id).map_err(text)?;
                        }
                    }
                }
                // So do the effects whose levels are still as they were left.
                for (effect, at, was) in left {
                    if let Some(object) = self.show.effects.get_mut(effect) {
                        object.holds.take_again(id, at, was);
                    }
                }
                // Resolve restored palette links against today's values, not the
                // cached colours at the moment of deletion.
                let palettes: BTreeSet<_> = self
                    .show
                    .palette_links
                    .get(id)
                    .into_iter()
                    .flat_map(|units| units.values().flat_map(|attrs| attrs.values().cloned()))
                    .collect();
                for palette in palettes {
                    self.follow_palette(&palette, kinds)?;
                }
                self.rebuild_recipes(kinds)?;
                let about = &self.show.presets.get(id).ok_or(lost)?.about;
                format!("preset {} {}", about.exact(), about.name)
            }
            What::Effect(id) => {
                let mut kept = alone.effects.get(id).ok_or(lost)?.clone();
                let gone = |p: &String| self.show.presets.get(p).is_none();
                let missing = kept.holds.presets().any(gone);
                if missing {
                    let name = kept.about.name;
                    return Err(format!(
                        "a preset of effect {name} is deleted. Bring that back first"
                    ));
                }
                kept.holds.retain_units(|unit| kinds.target(unit).is_some());
                self.show.effects.put(id, kept)?;
                self.show.check_effects()?;
                let about = &self.show.effects.get(id).ok_or(lost)?.about;
                format!("effect {} {}", about.exact(), about.name)
            }
            What::Master(id) => {
                let kept = alone.masters.get(id).ok_or(lost)?.clone();
                self.show.masters.put(id, kept)?;
                let about = &self.show.masters.get(id).ok_or(lost)?.about;
                format!("master {} {}", about.exact(), about.name)
            }
            What::Macro(id) => {
                let kept = alone.macros.get(id).ok_or(lost)?.clone();
                self.show.macros.put(id, kept)?;
                let about = &self.show.macros.get(id).ok_or(lost)?.about;
                format!("macro {} {}", about.exact(), about.name)
            }
            What::Target(id) => {
                let kept = alone.targets.get(id).ok_or(lost)?.clone();
                self.show.targets.put(id, kept)?;
                let about = &self.show.targets.get(id).ok_or(lost)?.about;
                format!("target {} {}", about.exact(), about.name)
            }
            What::Calendar(id) => {
                let kept = alone.calendar.get(id).ok_or(lost)?.clone();
                if self.show.calendar.len() >= calendar::MAX_ENTRIES {
                    return Err(calendar::too_many());
                }
                self.show.calendar.put(id, kept)?;
                let about = &self.show.calendar.get(id).ok_or(lost)?.about;
                format!("calendar entry {} {}", about.exact(), about.name)
            }
            What::Timeline(id) => {
                let kept = alone.timelines.get(id).ok_or(lost)?.clone();
                if self.show.timelines.len() >= timeline::MAX_TIMELINES {
                    return Err(timeline::too_many());
                }
                self.show.timelines.put(id, kept)?;
                let about = &self.show.timelines.get(id).ok_or(lost)?.about;
                format!("timeline {} {}", about.exact(), about.name)
            }
            What::List(id) => {
                let mut list = alone.lists.get(id).ok_or(lost)?.clone();
                if self.show.lists.contains_key(id) {
                    return Err(format!("{} is here already", list_name(&list)));
                }
                self.refresh(&mut list.cues, kinds)?;
                if self.show.list(list.number).is_some() {
                    let free = (1..=MAX_LIST).find(|n| self.show.list(*n).is_none());
                    list.number = free.ok_or("there is no free number for it")?;
                }
                self.show.lists_gone.remove(id);
                let name = call_list(&list);
                let order = list.cues.order();
                for cue in list.cues.order() {
                    self.show.group_recipes.set_cue_data(
                        *id,
                        &cue,
                        alone.group_recipes.cue_data(*id, &cue),
                    );
                }
                self.show.lists.insert(*id, list);
                if !alone.group_recipes.newest {
                    self.keep_earlier_light(*id, &order, kinds)?;
                }
                name
            }
            What::Cue(at, id, next) => {
                let kept = alone.lists.get(at).ok_or(lost)?;
                let mut cue = kept.cues.clone();
                self.refresh(&mut cue, kinds)?;
                let mut next = next.clone();
                if let Some(next) = &mut next {
                    self.refresh(next, kinds)?;
                }
                let dynamic = !alone.group_recipes.is_empty();
                let next_id = next.as_ref().and_then(|n| n.order().into_iter().next());
                let mut referenced = BTreeSet::new();
                if let Some(next_id) = next_id.as_ref().filter(|_| dynamic) {
                    referenced =
                        self.referenced_keys(&alone.group_recipes.cue_data(*at, next_id), kinds)?;
                }
                if dynamic {
                    let rules = &self.show.group_recipes;
                    let original = alone.group_recipes.cue_data(*at, id);
                    if let Some(next_id) = &next_id {
                        let before = alone.group_recipes.cue_data(*at, next_id);
                        let block = next
                            .as_ref()
                            .is_some_and(|n| n.is_block(next_id).unwrap_or(false));
                        let expected =
                            rules.merge_cue_data(original.clone(), before.clone(), block);
                        if !expected.same_authored(&rules.cue_data(*at, next_id)) {
                            return Err("the next cue's group recipes changed since deletion; restore or undo those changes first".into());
                        }
                    }
                    let list = self
                        .show
                        .lists
                        .get_mut(at)
                        .ok_or("its cue list is deleted. Bring that back first")?;
                    Self::strip_recipe_cache(&mut list.cues, rules, *at)?;
                    self.show.group_recipes.set_cue_data(*at, id, original);
                    if let Some(next_id) = &next_id {
                        self.show.group_recipes.set_cue_data(
                            *at,
                            next_id,
                            alone.group_recipes.cue_data(*at, next_id),
                        );
                    }
                }
                let list = self.show.lists.get_mut(at);
                let list = list.ok_or("its cue list is deleted. Bring that back first")?;
                let number = cue.number(id).map_err(text)?.to_string();
                let taken = |n: &str| list.cues.find_number(n).map(|found| found.is_some());
                if taken(&number).map_err(text)? {
                    let dot = if number.contains('.') { "" } else { "." };
                    let near = |n| format!("{number}{dot}{n}");
                    let free = (1..100).map(near).find(|n| taken(n) == Ok(false));
                    let free = free.ok_or("there is no free number for it")?;
                    cue.renumber(id, &free).map_err(text)?;
                }
                // Delete left these out of the next cue, see there. Put them in
                // for a moment, so that it is seen as not changed since.
                if let (Some(next_id), Some(before)) = (&next_id, &next) {
                    let had = before.changes(next_id).map_err(text)?;
                    let left: Vec<_> = cue
                        .changes(id)
                        .map_err(text)?
                        .iter()
                        .filter(|(k, _)| referenced.contains(*k) && !had.contains_key(*k))
                        .map(|(k, v)| (k.clone(), *v, cue.link_in(id, k)))
                        .collect();
                    for ((unit, name), value, link) in left {
                        let key = (unit.clone(), name.clone());
                        let here = list.cues.changes(next_id);
                        if here.map_or(true, |c| c.contains_key(&key)) {
                            continue;
                        }
                        let Some(value) = value else {
                            list.cues.release(next_id, &unit, &name).map_err(text)?;
                            continue;
                        };
                        list.cues
                            .set_value(next_id, &unit, &name, i64::from(value), false)
                            .map_err(text)?;
                        if let Some(link) = link {
                            list.cues.link(next_id, &unit, &name, &link).map_err(text)?;
                        }
                    }
                }
                list.cues.bring_back(&cue, next.as_ref()).map_err(text)?;
                if dynamic && list.cues.after(id) != next_id {
                    return Err("the cue order changed since deletion; restore the original adjacent cue first".into());
                }
                if let Some(marks) = kept.cue_marks.get(id) {
                    list.cue_marks.insert(id.clone(), marks.clone());
                }
                list.gone.remove(id);
                if !alone.group_recipes.newest {
                    let cues: Vec<String> = std::iter::once(id.clone()).chain(next_id).collect();
                    self.keep_earlier_light(*at, &cues, kinds)?;
                }
                self.list = *at;
                self.call_cue(&self.show.lists[at], id)
            }
        };
        self.show.deleted.remove(thrown.number);
        Ok(format!("{what} is back"))
    }

    /// Its level is not part of the show, so the runner sets that.
    fn make_variable(&mut self, name: &str) -> Result<String, String> {
        let number = self.show.variables.make(name)?;
        Ok(format!("variable {number} is made"))
    }

    fn calculate_variable(&mut self, name: &str, expression: &str) -> Result<String, String> {
        if let Some(number) = self.show.variables.find(name) {
            self.not_followed(number)?;
        }
        let number = self.show.variables.calculate(name, expression)?;
        let text = self.show.variables.calculation(number).unwrap_or_default();
        Ok(format!("variable {number} is calculated as {text}"))
    }

    fn remove_variable(&mut self, which: &str) -> Result<String, String> {
        let number = self.show.variables.find(which);
        let number = number.ok_or_else(|| format!("no variable {which}"))?;
        self.not_followed(number)?;
        let name = self.show.variables.remove(number)?;
        Ok(format!("variable {number} {name} is removed"))
    }

    fn rename_list(&mut self, which: &str, name: &str) -> Result<String, String> {
        check_name(name)?;
        let id = self.find_list(which)?;
        let list = self.the_list(id);
        list.name = Some(name.to_string()).filter(|n| !n.is_empty());
        Ok(match &list.name {
            Some(name) => format!("list {} is named {name}", list.number),
            None => format!("list {} has no name", list.number),
        })
    }

    /// The number for one more effect.
    fn free_effect(&self) -> u64 {
        let all = self.show.effects.iter();
        all.map(|(_, o)| o.about.number).max().unwrap_or(0) + 1
    }

    /// `name`, or if an effect has it, `name` with a number that none has.
    fn free_name(&self, name: &str) -> String {
        let mut found = name.to_string();
        let mut n = 2;
        while self.show.effects.find(&found).is_ok() {
            let end = format!(" {n}");
            let start: String = name.chars().take(MAX_NAME - end.len()).collect();
            found = start.trim_end().to_string() + &end;
            n += 1;
        }
        found
    }

    /// See [`Editor::set_effect`].
    fn save_effect(
        &mut self,
        text: &str,
        effect: &serde_json::Value,
        kinds: &Kinds,
    ) -> Result<String, String> {
        let before = expand(&self.show, kinds).1;
        let id = self.show.set_effect(text, effect)?;
        let after = expand(&self.show, kinds).1;
        if after.iter().any(|e| *e == id || !before.contains(e)) {
            return Err(format!(
                "{}, and this goes over it with the values of its presets",
                too_many_levels()
            ));
        }
        Ok(id)
    }

    /// `effect N set PROPERTY VALUE`
    fn change_effect(
        &mut self,
        which: &str,
        words: &[&str],
        kinds: &Kinds,
    ) -> Result<String, String> {
        let id = self.show.effects.find(which)?;
        let object = self.show.effects.get(&id).ok_or("the effect is gone")?;
        let called = format!("effect {} {}", object.about.number, object.about.name);
        let number = object.about.number.to_string();
        let mut effect = object.holds.json();
        change_effect(&mut effect, words)?;
        self.save_changed(&number, &effect, kinds)?;
        Ok(format!("{called}: {}", words.join(" ")))
    }

    /// `effect N shape X,Y ...`: a relative effect gets a shape of its own.
    fn shape_effect(
        &mut self,
        which: &str,
        points: &[&str],
        kinds: &Kinds,
    ) -> Result<String, String> {
        let id = self.show.effects.find(which)?;
        let object = self.show.effects.get(&id).ok_or("the effect is gone")?;
        let called = format!("effect {} {}", object.about.number, object.about.name);
        let number = object.about.number.to_string();
        let mut effect = object.holds.json();
        if effect["kind"].get("Relative").is_none() {
            let kind = kind_of(&effect);
            let a = if kind == "absolute" { "an" } else { "a" };
            return Err(format!("{a} {kind} effect has no shape"));
        }
        effect["kind"]["Relative"]["shape"] = json!(own_shape(points)?);
        self.save_changed(&number, &effect, kinds)?;
        Ok(format!("{called}: a shape of {} points", points.len()))
    }

    /// [`State::save_effect`] for one that is there, by its number.
    fn save_changed(
        &mut self,
        number: &str,
        effect: &serde_json::Value,
        kinds: &Kinds,
    ) -> Result<(), String> {
        // What the engine says names its own number for the effect.
        let own = |e: String| match e
            .strip_prefix("library effect ")
            .and_then(|e| e.split_once(": "))
        {
            Some((_, why)) => why.to_string(),
            None => e,
        };
        self.save_effect(number, effect, kinds).map_err(own)?;
        Ok(())
    }

    /// `copy effect WHICH [FREE]`, where `words` are all after `effect`. A name
    /// that ends in a number goes before a name and a number.
    fn copy_effect(&mut self, words: &[&str], kinds: &Kinds) -> Result<String, String> {
        let all = words.join(" ");
        let (which, to) = match words {
            [name @ .., to] if !name.is_empty() && is_number(to) => {
                match self.show.effects.find(&all) {
                    Ok(_) => (all, None),
                    Err(_) => (name.join(" "), Some(*to)),
                }
            }
            _ => (all, None),
        };
        let id = self.show.effects.find(&which)?;
        let object = self.show.effects.get(&id).ok_or("the effect is gone")?;
        let (about, effect) = (object.about.clone(), object.holds.json());
        let number = match to {
            Some(to) if self.show.effects.find(to).is_ok() => {
                return Err(format!("there is an effect {to} already"))
            }
            Some(to) => to.to_string(),
            None => self.free_effect().to_string(),
        };
        let name = self.free_name(&about.name);
        let new = self.save_effect(&format!("{number} {name}"), &effect, kinds)?;
        *self.show.effects.marks(&new)? = about.marks;
        Ok(format!(
            "effect {} {} copied to effect {number} {name}",
            about.number, about.name
        ))
    }

    fn rename_object(&mut self, kind: &str, which: &str, name: &str) -> Result<String, String> {
        let show = &mut self.show;
        match kind {
            "master" => show.masters.rename(&show.masters.find(which)?, name)?,
            "macro" => show.macros.rename(&show.macros.find(which)?, name)?,
            "snapshot" => {
                check_snapshot_name(name)?;
                show.snapshots.rename(&show.snapshots.find(which)?, name)?
            }
            "group" => show.groups.rename(&show.groups.find(which)?, name)?,
            "target" => show.targets.rename(&show.targets.find(which)?, name)?,
            "effect" => show.effects.rename(&show.effects.find(which)?, name)?,
            _ => show.presets.rename(&show.presets.find(which)?, name)?,
        }
        Ok(format!("{kind} {which} is now called {name}"))
    }

    fn renumber_object(&mut self, kind: &str, old: &str, new: &str) -> Result<String, String> {
        let show = &mut self.show;
        match kind {
            "master" => show.masters.renumber(&show.masters.find(old)?, new)?,
            "macro" => show.macros.renumber(&show.macros.find(old)?, new)?,
            "snapshot" => show.snapshots.renumber(&show.snapshots.find(old)?, new)?,
            "group" => show.groups.renumber(&show.groups.find(old)?, new)?,
            "target" => show.targets.renumber(&show.targets.find(old)?, new)?,
            "effect" => show.effects.renumber(&show.effects.find(old)?, new)?,
            "list" => {
                let id = self.find_list(old)?;
                let number = list_number(new)?;
                if let Some(other) = self.show.list(number).filter(|other| *other != id) {
                    let other = list_name(&self.show.lists[&other]);
                    return Err(format!("there is a {other} already"));
                }
                self.the_list(id).number = number;
            }
            _ => show.presets.renumber(&show.presets.find(old)?, new)?,
        }
        Ok(format!("{kind} {old} is now {kind} {new}"))
    }

    /// Change what is put on a thing. `kind` is `group`, `preset`, `list` or `cue`.
    fn mark(
        &mut self,
        kind: &str,
        which: &str,
        change: impl FnOnce(&mut Marks) -> Result<(), String>,
    ) -> Result<(), String> {
        let show = &mut self.show;
        match kind {
            "master" => change(show.masters.marks(&show.masters.find(which)?)?),
            "macro" => change(show.macros.marks(&show.macros.find(which)?)?),
            "group" => change(show.groups.marks(&show.groups.find(which)?)?),
            "target" => change(show.targets.marks(&show.targets.find(which)?)?),
            "effect" => change(show.effects.marks(&show.effects.find(which)?)?),
            "preset" => change(show.presets.marks(&show.presets.find(which)?)?),
            "list" => {
                let id = self.find_list(which)?;
                change(&mut self.the_list(id).marks)
            }
            _ => {
                let id = self.cue(which)?;
                let all = &mut self.the_list(self.list).cue_marks;
                change(all.entry(id).or_default())?;
                all.retain(|_, marks| !marks.is_empty());
                Ok(())
            }
        }
    }

    fn note(&mut self, kind: &str, which: &str) -> Result<String, String> {
        let mut note = String::new();
        self.mark(kind, which, |marks| {
            note.clone_from(&marks.note);
            Ok(())
        })?;
        Ok(match note.is_empty() {
            true => format!("{kind} {which} has no note"),
            false => note,
        })
    }

    fn set_note(&mut self, kind: &str, which: &str, text: &str) -> Result<String, String> {
        let text = if text == "off" { "" } else { text };
        self.mark(kind, which, |marks| marks.set_note(text))?;
        Ok(match text {
            "" => format!("{kind} {which} has no note"),
            _ => format!("note on {kind} {which}"),
        })
    }

    /// Put tags on or take them off, with commas between them.
    fn tag(&mut self, kind: &str, which: &str, tags: &str, on: bool) -> Result<String, String> {
        let mut names = Vec::new();
        for tag in tags.split(',') {
            let name = objects::tag_name(tag)?;
            // Written as it is in the rest of the show.
            let marks = self.marked().into_iter().flat_map(|(_, marks)| &marks.tags);
            let known = marks.into_iter().find(|t| objects::same_tag(t, &name));
            names.push(known.cloned().unwrap_or(name));
        }
        self.mark(kind, which, |marks| {
            for name in &names {
                if on {
                    marks.tag(name)?;
                } else if !marks.untag(name) {
                    return Err(format!("{kind} {which} has no tag {name}"));
                }
            }
            Ok(())
        })?;
        let what = if on {
            "is tagged"
        } else {
            "is no longer tagged"
        };
        Ok(format!("{kind} {which} {what} {}", names.join(", ")))
    }

    /// All that can be marked, with what to call it.
    fn marked(&self) -> Vec<(String, &Marks)> {
        let mut all = Vec::new();
        let call = |kind: &str, a: &About| format!("{kind} {} {}", a.exact(), a.name);
        for (_, o) in self.show.groups.iter() {
            all.push((call("group", &o.about), &o.about.marks));
        }
        for (_, o) in self.show.targets.iter() {
            all.push((call("target", &o.about), &o.about.marks));
        }
        for (_, o) in self.show.presets.iter() {
            all.push((call("preset", &o.about), &o.about.marks));
        }
        for (f, _, o) in self.show.palettes.iter() {
            all.push((
                call(&format!("{} palette", f.word()), &o.about),
                &o.about.marks,
            ));
        }
        for (_, o) in self.show.effects.iter() {
            all.push((call("effect", &o.about), &o.about.marks));
        }
        for (_, o) in self.show.macros.iter() {
            all.push((call("macro", &o.about), &o.about.marks));
        }
        for (_, o) in self.show.masters.iter() {
            all.push((call("master", &o.about), &o.about.marks));
        }
        for (_, list) in self.show.ordered() {
            for id in list.cues.order() {
                if let Some(marks) = list.cue_marks.get(&id) {
                    all.push((self.call_cue(list, &id), marks));
                }
            }
            all.push((call_list(list), &list.marks));
        }
        all
    }

    fn call_cue(&self, list: &List, id: &str) -> String {
        let mut cue = call_cue(list, id);
        if self.show.lists.len() > 1 {
            cue += &format!(" in {}", call_list(list));
        }
        cue
    }

    /// The cues that a preset is in, or the presets in a cue.
    fn uses(&self, kind: &str, which: &str) -> Result<String, String> {
        let show = &self.show;
        let of = |a: &About| format!("{} {}", a.exact(), a.name);
        if kind == "macro" {
            let id = show.macros.find(which)?;
            let found = self.on_keys(|p| *p == Piece::Macro(id.clone()));
            return Ok(match found.strip_prefix(". ") {
                None => format!("macro {which} is on no key and in no other macro"),
                Some(found) => found.to_string(),
            });
        }
        if kind == "group" {
            let id = show.groups.find(which)?;
            let group = show.groups.get(&id);
            let name = group.map_or(which.to_string(), |g| of(&g.about));
            let recipes: BTreeSet<_> = show
                .group_recipes
                .rules
                .iter()
                .filter(|(_, rule)| rule.group == id)
                .map(|(id, _)| id)
                .collect();
            let count = show
                .group_recipes
                .cues
                .values()
                .flat_map(|c| c.values())
                .filter(|ids| ids.iter().any(|id| recipes.contains(id)))
                .count();
            let presets = show
                .group_recipes
                .presets
                .values()
                .filter(|rules| rules.keys().any(|id| recipes.contains(id)))
                .count();
            return Ok(format!("group {name}: {count} authored reference cues, {presets} reference presets; fixed fixture data does not follow the group{}", self.on_keys(|p| *p == Piece::Group(id.clone()))));
        }
        if kind == "cue" {
            let list = show.lists.get(&self.list).ok_or("the list is gone")?;
            let id = list.cues.find_number(which).map_err(text)?;
            let id = id.ok_or_else(|| format!("no cue {which}"))?;
            let presets = list.cues.presets_in(&id).map_err(text)?;
            let presets = show
                .presets
                .iter()
                .filter(|(p, _)| presets.contains(p.as_str()));
            let presets: Vec<String> = presets.map(|(_, p)| of(&p.about)).collect();
            let keys = self.on_keys(|p| *p == Piece::Cue(self.list, id.clone()));
            return Ok(match presets.is_empty() {
                true => format!("no presets in cue {which}"),
                false => format!("cue {which} has preset {}", presets.join(", ")),
            } + &keys);
        }
        if kind == "effect" {
            return self.uses_effect(which);
        }
        let id = show.presets.find(which)?;
        let name = show
            .presets
            .get(&id)
            .map_or(String::new(), |p| of(&p.about));
        let mut cues = Vec::new();
        for (_, list) in show.ordered() {
            for cue in list.cues.order() {
                if list
                    .cues
                    .presets_in(&cue)
                    .map_err(text)?
                    .contains(id.as_str())
                {
                    cues.push(self.call_cue(list, &cue));
                }
            }
        }
        Ok(match cues.is_empty() {
            true => format!("no cue uses preset {name}"),
            false => format!("preset {name} is in {}", cues.join(", ")),
        } + &self.on_keys(|p| *p == Piece::Preset(id.clone())))
    }

    /// What has which tag, for one tag or all.
    fn tags(&self, only: &str) -> Result<String, String> {
        let mut found: BTreeMap<String, (&str, Vec<String>)> = BTreeMap::new();
        for (name, marks) in self.marked() {
            for tag in &marks.tags {
                if only.is_empty() || objects::same_tag(tag, only) {
                    let with = found.entry(tag.to_lowercase()).or_insert((tag, Vec::new()));
                    with.1.push(name.clone());
                }
            }
        }
        let lines = found.values();
        let lines = lines.map(|(tag, with)| format!("{tag}: {}", with.join(", ")));
        let lines: Vec<String> = lines.collect();
        match (lines.is_empty(), only) {
            (false, _) => Ok(lines.join("\n")),
            (true, "") => Ok("no tags. Put one on with, for example, tag cue 1 TAG".into()),
            (true, only) => Err(format!("nothing has the tag {only}")),
        }
    }

    fn colour_object(&mut self, kind: &str, which: &str, to: &str) -> Result<String, String> {
        let colour = objects::colour(to)?;
        self.mark(kind, which, |marks| {
            marks.colour = colour;
            Ok(())
        })?;
        Ok(match to {
            "off" => format!("{kind} {which} has no colour"),
            to => format!("{kind} {which} has colour {to}"),
        })
    }

    fn renumber(&mut self, old: &str, new: &str) -> Result<String, String> {
        let id = self.cue(old)?;
        self.cues().renumber(&id, new).map_err(text)?;
        Ok(format!("cue {old} is now cue {new}"))
    }

    /// `copy cue CUE [thru CUE] FREE` or `... to FREE [LIST]`. Each copy looks as
    /// its original does, also in what that has from cues before it, and the
    /// cues that were there look as before. Where a later change of a group
    /// could make one of them differ, the reply says so.
    fn copy_cues(
        &mut self,
        words: &[&str],
        units: &[String],
        kinds: &Kinds,
    ) -> Result<String, String> {
        const USAGE: &str = "copy cue CUE [thru CUE] FREE, or to FREE LIST for another list";
        let (first, rest) = words.split_first().ok_or(USAGE)?;
        let (last, rest) = match rest {
            ["thru", last, rest @ ..] => (*last, rest),
            _ => (*first, rest),
        };
        let (free, list) = match rest {
            ["to", free, list @ ..] => (*free, list.join(" ")),
            [free] => (*free, String::new()),
            _ => return Err(USAGE.into()),
        };
        let from = self.list;
        let at = match list.as_str() {
            "" => from,
            word => self.find_list(word)?,
        };
        let plain = self.clone();
        let source = self.the_list(from).clone();
        let order = source.cues.order();
        let place = |number: &str| {
            let id = self.cue(number)?;
            order.iter().position(|c| *c == id).ok_or("cue gone".into())
        };
        let (start, end): (usize, usize) = match (place(first), place(last)) {
            (Ok(start), Ok(end)) if start <= end => (start, end),
            (Ok(_), Ok(_)) => return Err(format!("cue {last} is before cue {first}")),
            (Err::<_, String>(e), _) | (_, Err(e)) => return Err(e),
        };
        if end - start >= MOST_COPIED {
            return Err(format!(
                "copy at most {MOST_COPIED} cues at a time, these are {}",
                end - start + 1
            ));
        }
        let lowest = source.cues.number(&order[start]).map_err(text)?;
        let mut copies = Vec::new();
        for id in &order[start..=end] {
            let number = source.cues.number(id).map_err(text)?;
            let number = match id == &order[start] {
                true => free.to_string(),
                false => cues::number_from(number, lowest, free)
                    .ok_or_else(|| format!("{free} is not a cue number"))?,
            };
            let there = &self.the_list(at).cues;
            if there.find_number(&number).map_err(text)?.is_some() {
                return Err(format!("cue {number} is there already"));
            }
            copies.push((id.clone(), number));
        }

        let rules = &self.show.group_recipes;
        let dynamic = [from, at]
            .iter()
            .any(|l| rules.cues.contains_key(l) || rules.shields.contains_key(l));
        let originals = self.the_list(at).cues.order();
        let mut wants = looks(&self.the_list(at).cues)?;
        let mut source_looks = looks(&source.cues)?;
        let mut made = BTreeMap::new();
        for (id, number) in &copies {
            let mut own = source.cues.only(id).map_err(text)?;
            if dynamic {
                Self::strip_recipe_cache(&mut own, &plain.show.group_recipes, from)?;
            }
            let list = self.the_list(at);
            let mut new = format!("cue-{number}");
            while list.cues.number(&new).is_ok() || list.gone.contains(&new) {
                new.push('x');
            }
            list.cues.add_copy(&own, id, &new, number).map_err(text)?;
            if let Some(marks) = source.cue_marks.get(id) {
                list.cue_marks.insert(new.clone(), marks.clone());
            }
            let want = source_looks.remove(id).ok_or("cue gone")?;
            wants.insert(new.clone(), want);
            made.insert(new, id.clone());
        }
        if dynamic {
            self.copy_references(&plain, from, at, &made)?;
        }
        self.settle(at, &wants, kinds)?;

        // Group references can reach further than a cue. Rather say so than
        // change the light.
        let after = looks(&self.the_list(at).cues)?;
        let rules = &self.show.group_recipes;
        for (cue, want) in &wants {
            if !after.get(cue).is_some_and(|is| same_look(rules, is, want)) {
                let number = self.show.lists[&at].cues.number(cue).map_err(text)?;
                return Err(format!(
                    "the copy would change what cue {number} looks like, because of its group references"
                ));
            }
        }
        let mut note = String::new();
        if dynamic {
            // Only cues after a copy can be moved by one.
            let order = self.show.lists[&at].cues.order();
            let first_copy = order.iter().position(|c| made.contains_key(c));
            let later: Vec<&String> = order[first_copy.unwrap_or(0)..]
                .iter()
                .filter(|c| originals.contains(c))
                .collect();
            if !later.is_empty() {
                note = self.check_later_groups(&plain, at, &later, units, kinds)?;
            }
        }

        let what = match copies.as_slice() {
            [(_, number)] => format!("cue {first} copied to cue {number}"),
            _ => format!(
                "cues {first} thru {last} copied to cues {free} thru {}",
                copies[copies.len() - 1].1
            ),
        };
        Ok(match at == from {
            true => format!("{what}{note}"),
            false => format!("{what} of {}{note}", list_name(&self.show.lists[&at])),
        })
    }

    /// Give the copies in `made`, new cue to original, the group references
    /// that are active in their originals, and let the cues after them keep
    /// those that they had. A reference that the list has already is copied, so
    /// that the one there keeps its place among the others.
    fn copy_references(
        &mut self,
        plain: &State,
        from: u64,
        at: u64,
        made: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let active = |list: u64| {
            let cues = plain.show.lists.get(&list).map(|l| &l.cues);
            let order = cues.map(CueList::order).unwrap_or_default();
            let mut each = BTreeMap::<String, Vec<String>>::new();
            let block = |c: &str| cues.is_some_and(|l| l.is_block(c).unwrap_or(false));
            plain
                .show
                .group_recipes
                .visit_active(list, &order, block, |cue, all| {
                    each.insert(cue.to_string(), all.to_vec());
                });
            each
        };
        let (mut originals, sources) = (active(at), active(from));
        let in_list: BTreeSet<String> = originals.values().flatten().cloned().collect();
        let mut fresh = BTreeMap::<String, String>::new();
        let cues = &self.show.lists[&at].cues;
        let rules = &mut self.show.group_recipes;
        let of = |all: &[String], rules: &crate::recipes::Recipes, rule: &str| {
            all.iter().find(|r| rules.same_target(r, rule)).cloned()
        };
        // What is active now, and at the last cue that was there already.
        let mut now = Vec::<String>::new();
        let mut after_copy = false;
        for cue in cues.order() {
            let block = cues.is_block(&cue).map_err(text)?;
            let Some(id) = made.get(&cue) else {
                let was = originals.remove(&cue).unwrap_or_default();
                if after_copy && !block {
                    let data = rules.cue_data(at, &cue);
                    for rule in now.iter().chain(&was) {
                        let (old, new) = (of(&was, rules, rule), of(&now, rules, rule));
                        let mut said = data.ids.iter().chain(data.shields.keys());
                        if old != new && !said.any(|r| rules.same_target(r, rule)) {
                            rules.shield(at, &cue, rule, old);
                        }
                    }
                }
                now = was;
                after_copy = false;
                continue;
            };
            let original = plain.show.group_recipes.cue_data(from, id);
            let there = sources.get(id).map(Vec::as_slice).unwrap_or_default();
            let mut ids = Vec::new();
            let mut result = Vec::new();
            let mut parts = BTreeMap::new();
            for rule in there {
                if !block && !original.ids.contains(rule) && now.contains(rule) {
                    result.push(rule.clone());
                    continue;
                }
                let used = match in_list.contains(rule) {
                    true => fresh
                        .entry(rule.clone())
                        .or_insert_with(|| rules.add(rules.rules[rule].clone()))
                        .clone(),
                    false => rule.clone(),
                };
                if let Some(part) = original.parts.get(rule) {
                    parts.insert(used.clone(), *part);
                }
                ids.push(used.clone());
                result.push(used);
            }
            let shields = now
                .iter()
                .filter(|r| !block && of(there, rules, r).is_none())
                .map(|r| {
                    let shield = crate::recipes::Shield {
                        restore: None,
                        releases: BTreeSet::new(),
                    };
                    (r.clone(), shield)
                })
                .collect();
            let data = crate::recipes::CueRecipes {
                ids: ids.iter().cloned().collect(),
                order: ids,
                shields,
                parts,
            };
            rules.set_cue_data(at, &cue, data);
            now = result;
            after_copy = true;
        }
        Ok(())
    }

    /// Change what the cues themselves say until each has what `wants` has for
    /// it. One pass goes through the list once.
    fn settle(
        &mut self,
        at: u64,
        wants: &BTreeMap<String, Look>,
        kinds: &Kinds,
    ) -> Result<(), String> {
        // A group reference that is given to a cue can need one more pass.
        for _ in 0..3 {
            self.rebuild_recipes(kinds)?;
            let rules = &self.show.group_recipes;
            let cues = &mut self.show.lists.get_mut(&at).ok_or("list gone")?.cues;
            let mut state = cues::State::new();
            let mut changed = false;
            let mut assign = Vec::new();
            for cue in cues.order() {
                let mut next = cues.step(&state, &cue).map_err(text)?;
                let want = wants.get(&cue).ok_or("cue gone")?;
                let now = look_of(cues, &next);
                if !same_look(rules, &now, want) {
                    changed = true;
                    let mut ids = BTreeSet::new();
                    let keys: BTreeSet<&Key> = now.keys().chain(want.keys()).collect();
                    for key in keys {
                        if same_value(rules, now.get(key), want.get(key)) {
                            continue;
                        }
                        let (unit, name) = key;
                        match want.get(key) {
                            None => cues.release(&cue, unit, name).map_err(text)?,
                            Some((_, Some(link))) if rules.rules.contains_key(link) => {
                                cues.unset(&cue, key).map_err(text)?;
                                ids.insert(link.clone());
                            }
                            Some((value, link)) => {
                                cues.set_value(&cue, unit, name, i64::from(*value), false)
                                    .map_err(text)?;
                                if let Some(link) = link {
                                    cues.link(&cue, unit, name, link).map_err(text)?;
                                }
                            }
                        }
                    }
                    assign.push((cue.clone(), ids));
                    next = cues.step(&state, &cue).map_err(text)?;
                }
                state = next;
            }
            if !changed {
                break;
            }
            for (cue, ids) in assign {
                self.show.group_recipes.assign(at, &cue, &ids);
            }
        }
        Ok(())
    }

    /// What to add to the reply of a copy, after which a later change of who is
    /// in the groups could make `later` cues look otherwise than without it.
    /// What a lamp shows depends only on the groups it is in, so each choice of
    /// groups is tried with all lamps.
    fn check_later_groups(
        &self,
        plain: &State,
        at: u64,
        later: &[&String],
        units: &[String],
        kinds: &Kinds,
    ) -> Result<String, String> {
        // Only this list, so that a try is quick.
        let alone = |state: &State| {
            let mut state = state.clone();
            state.show.lists.retain(|id, _| *id == at);
            state.show.group_recipes.cues.retain(|id, _| *id == at);
            state.show.group_recipes.shields.retain(|id, _| *id == at);
            for hand in state.hands.0.values_mut() {
                hand.recipes.clear();
            }
            state
        };
        let (without, with) = (alone(plain), alone(self));
        let rules = &with.show.group_recipes;
        let mut groups = BTreeMap::<String, Vec<String>>::new();
        for id in rules.authored_ids() {
            if let Some(rule) = rules.rules.get(&id) {
                groups.entry(rule.group.clone()).or_default().push(id);
            }
        }
        if groups.is_empty() {
            return Ok(String::new());
        }
        let tries = 1_usize
            .checked_shl(groups.len() as u32)
            .unwrap_or(usize::MAX);
        let size = with.show.lists[&at].cues.order().len();
        if tries.saturating_mul(size) > MOST_TRIED {
            return Ok(format!(
                ". Not checked whether the cues after it keep their look when groups change later: {} groups in {size} cues are too many",
                groups.len()
            ));
        }
        // The lamps that each group can have: a reference to a preset or a
        // palette cannot take one that has no value there.
        let mut all: BTreeSet<String> = units.iter().cloned().collect();
        for group in groups.keys() {
            if let Some(group) = with.show.groups.get(group) {
                all.extend(group.holds.iter().cloned());
            }
        }
        let mut can = BTreeMap::<&String, Vec<String>>::new();
        let mut probe = with.show.clone();
        for (group, ids) in &groups {
            for lamp in &all {
                let held = probe.groups.get_mut(group).ok_or("recipe group is gone")?;
                held.holds = std::iter::once(lamp.clone()).collect();
                let fits = |id: &String| Self::resolved_recipe(&probe, kinds, id).is_ok();
                if ids.iter().all(fits) {
                    can.entry(group).or_default().push(lamp.clone());
                }
            }
        }
        let mut differ = BTreeSet::new();
        for choice in 0..tries {
            let (mut before, mut after) = (without.clone(), with.clone());
            for state in [&mut before, &mut after] {
                for (bit, group) in groups.keys().enumerate() {
                    let lamps = match choice & (1 << bit) {
                        0 => &[][..],
                        _ => can.get(group).map(Vec::as_slice).unwrap_or_default(),
                    };
                    if let Some(held) = state.show.groups.get_mut(group) {
                        held.holds = lamps.to_vec();
                    }
                }
            }
            // What cannot be changed without the copy cannot happen.
            if before.rebuild_recipes(kinds).is_err() {
                continue;
            }
            if after.rebuild_recipes(kinds).is_err() {
                differ.extend(later.iter().copied());
                break;
            }
            let old = looks(&before.show.lists[&at].cues)?;
            let new = looks(&after.show.lists[&at].cues)?;
            for cue in later {
                let same = |is: &Look| {
                    let old = old.get(*cue);
                    old.is_some_and(|old| same_look(&after.show.group_recipes, is, old))
                };
                if !new.get(*cue).is_some_and(same) {
                    differ.insert(*cue);
                }
            }
            if differ.len() == later.len() {
                break;
            }
        }
        if differ.is_empty() {
            return Ok(String::new());
        }
        // In the order of the list.
        let cues = &self.show.lists[&at].cues;
        let numbers = later.iter().filter(|c| differ.contains(*c));
        let numbers: Vec<&str> = numbers
            .map(|c| cues.number(c).map_err(text))
            .collect::<Result<_, _>>()?;
        let named = match numbers.as_slice() {
            [one] => format!("cue {one}"),
            [some @ .., last] if some.len() < MOST_NAMED => {
                format!("cues {} and {last}", some.join(", "))
            }
            all => format!(
                "cues {} and {} more",
                all[..MOST_NAMED].join(", "),
                all.len() - MOST_NAMED
            ),
        };
        Ok(format!(
            ". After a later change of the groups, {named} may look otherwise than without the copy"
        ))
    }

    fn cue(&self, number: &str) -> Result<String, String> {
        let cues = &self.show.lists[&self.list].cues;
        let id = cues.find_number(number).map_err(text)?;
        id.ok_or_else(|| format!("no cue {number}"))
    }

    fn store(&mut self, number: &str, goes: Goes, kinds: &Kinds) -> Result<String, String> {
        if self.own().is_empty() {
            return Err("the programmer is empty, set some values first".into());
        }
        let recipes = self.hands.0[&self.hand].recipes.clone();
        let found = self.cues().find_number(number).map_err(text)?;
        let what = if found.is_some() { "updated" } else { "stored" };
        let id = match found {
            Some(id) => id,
            None => {
                // An old cue may have this id after a renumber, or have had it.
                let mut id = format!("cue-{number}");
                let list = self.the_list(self.list);
                while list.cues.number(&id).is_ok() || list.gone.contains(&id) {
                    id.push('x');
                }
                self.cues().add_cue(&id, number, &[]).map_err(text)?;
                id
            }
        };
        let own = self.hands.0[&self.hand].values.clone();
        let keys: Vec<Key> = own.keys().cloned().collect();
        // Ordinary fixture data keeps the existing tracking shield. A dynamic
        // group needs a second, logical shield at the very same boundary.
        let fixed: Vec<_> = own
            .iter()
            .filter(|(_, e)| e.preset.as_ref().is_none_or(|id| !recipes.contains(id)))
            .map(|(key, _)| key.clone())
            .collect();
        let stop = self.stops(&id, goes, &fixed)?;
        if let Some((boundary, _)) = &stop {
            let at = self.list;
            let order = self.cues().order();
            let end = order
                .iter()
                .position(|c| c == boundary)
                .ok_or("tracking boundary gone")?;
            let start = order.iter().position(|c| c == &id).ok_or("cue gone")?;
            // A whole block already stops tracking. If one occurs between
            // the stored cue and the planned restore, that restore is not needed.
            let stopped_by_block = order[start + 1..=end]
                .iter()
                .any(|c| self.show.lists[&at].cues.is_block(c).unwrap_or(false));
            for rule in &recipes {
                if stopped_by_block {
                    break;
                }
                let r = &self.show.group_recipes;
                if r.cues
                    .get(&at)
                    .and_then(|cs| cs.get(boundary))
                    .is_some_and(|ids| ids.iter().any(|id| r.same_target(id, rule)))
                {
                    continue;
                }
                if r.shields
                    .get(&at)
                    .and_then(|cs| cs.get(boundary))
                    .is_some_and(|ids| ids.keys().any(|id| r.same_target(id, rule)))
                {
                    continue;
                }
                let restore = r.active_at(at, &order[..=end], rule, |c| {
                    self.show.lists[&at].cues.is_block(c).unwrap_or(false)
                });
                self.show.group_recipes.shield(at, boundary, rule, restore);
            }
        }
        let list = self.show.lists.get_mut(&self.list);
        let cues = &mut list.ok_or("the list is gone")?.cues;
        for ((unit, attribute), entry) in &*own {
            cues.set_value(&id, unit, attribute, i64::from(entry.value), false)
                .map_err(text)?;
            if let Some(preset) = &entry.preset {
                cues.link(&id, unit, attribute, preset).map_err(text)?;
            }
        }
        self.show.group_recipes.assign(self.list, &id, &recipes);
        if let Some((after, held)) = stop {
            self.cues().hold(&after, &fixed, held).map_err(text)?;
        }
        if !recipes.is_empty() {
            self.rebuild_recipes(kinds)?;
        }
        let far = self.reaches(&id, &keys, None)?;
        Ok(format!(
            "cue {number} {what} with {}{far}. The programmer {}",
            count(own.keys()),
            match self.hands.0[&self.hand].on {
                true => "still has them, clear empties it",
                false => "is paused",
            }
        ))
    }

    /// The current cue of the chosen list and its number, for `update`.
    fn current_in<'a>(&self, current: Option<&'a str>) -> Result<(&'a str, String), String> {
        let list = self.show.lists.get(&self.list);
        let list = list.ok_or("the list is gone")?;
        let Some(current) = current else {
            return Err(format!(
                "{} is not running, so there is no cue to update. Start a cue first",
                list_name(list)
            ));
        };
        let Ok(number) = list.cues.number(current) else {
            return Err("the current cue was deleted, so start another cue first".into());
        };
        Ok((current, number.to_string()))
    }

    /// Write each value of the programmer whose value in the current cue comes
    /// from a preset into that preset. Returns what to say, and what was written.
    /// The cues in which a library effect runs, and the presets that have it.
    fn uses_effect(&self, which: &str) -> Result<String, String> {
        let show = &self.show;
        let id = show.effects.find(which)?;
        let object = show.effects.get(&id).ok_or("the effect is gone")?;
        let number = object.holds.engine_number();
        let library = Form::Library.code();
        // The attribute of a value that says which library effect it is.
        let of = |name: &str| {
            let (attribute, param) = effects::split(name)?;
            (param == Param::Effect).then(|| attribute.to_string())
        };
        let mut found = Vec::new();
        for (_, list) in show.ordered() {
            for cue in list.cues.order() {
                let state = list.cues.state_at(&cue).map_err(text)?;
                let runs = state.iter().any(|((unit, name), (value, _))| {
                    let Some(attribute) = of(name).filter(|_| *value == number) else {
                        return false;
                    };
                    let has = |p: Param| {
                        let key = (unit.clone(), p.of(&attribute));
                        state.get(&key).map_or(0, |(v, _)| *v)
                    };
                    has(Param::Form) == library && has(Param::Amount) > 0
                });
                if runs {
                    found.push(self.call_cue(list, &cue));
                }
            }
        }
        for (preset, object) in show.presets.iter() {
            let values = &object.holds;
            let own = values.iter().any(|(name, level)| {
                let Some(form) = of(name).map(|a| Param::Form.of(&a)) else {
                    return false;
                };
                let fits = |unit: &str| {
                    let form = values.get(&form).and_then(|f| f.get(unit));
                    form.is_none_or(|v| v == library)
                };
                match level {
                    Level::All(v) => *v == number,
                    Level::Each(all) => all.iter().any(|(u, v)| *v == number && fits(u)),
                }
            });
            let shared = show.preset_shared(preset).is_some_and(|layers| {
                let narrow = layers.types.values().chain(layers.families.values());
                narrow.chain([&layers.universal]).any(|values| {
                    values.iter().any(|(name, v)| {
                        let form = of(name).map(|a| Param::Form.of(&a));
                        *v == number
                            && form.is_some_and(|f| values.get(&f).is_none_or(|&v| v == library))
                    })
                })
            });
            if own || shared {
                let about = &object.about;
                found.push(format!("preset {} {}", about.exact(), about.name));
            }
        }
        let called = format!("effect {} {}", object.about.number, object.about.name);
        Ok(match found.is_empty() {
            true => format!("no cue or preset has {called}"),
            false => format!("{called} is in {}", found.join(", ")),
        } + &self.on_keys(|p| *p == Piece::Effect(id.clone())))
    }

    fn update_presets(
        &mut self,
        current: Option<&str>,
        kinds: &Kinds,
        units: &[String],
    ) -> Result<(String, BTreeSet<Key>), String> {
        let own = self.own().clone();
        if own.is_empty() {
            return Err("the programmer is empty, set some values first".into());
        }
        let (current, number) = self.current_in(current)?;
        let cues = &self.show.lists[&self.list].cues;
        let state = cues.state_at(current).map_err(text)?;
        // What is new, by preset.
        let mut new: BTreeMap<String, BTreeMap<Key, u16>> = BTreeMap::new();
        let (mut without, mut other, mut same) = (Vec::new(), Vec::new(), Vec::new());
        for (key, entry) in &own {
            let there = state.get(key);
            // A recalled effect says that it goes by no variable, which is the
            // same as a cue that says nothing about one.
            let variable = matches!(
                effects::split(&key.1),
                Some((_, Param::Sizeby | Param::Speedby))
            );
            if variable && entry.value == 0 && there.is_none_or(|(value, _)| *value == 0) {
                continue;
            }
            let preset = there.and_then(|(_, from)| cues.link_in(from, key));
            match (preset, &entry.preset) {
                (None, _) => without.push(key.clone()),
                (Some(there), None) => {
                    let new = new.entry(there).or_default();
                    new.insert(key.clone(), entry.value);
                }
                (Some(there), Some(own)) if there == *own => same.push(key.clone()),
                _ => other.push(key.clone()),
            }
        }
        let mut left = String::new();
        for (keys, why) in [
            (without, format!("without a preset in cue {number}")),
            (other, format!("from another preset than in cue {number}")),
            (same, "from their preset already".into()),
        ] {
            if !keys.is_empty() {
                left += &format!(". Left as they are, {why}: {}", tally(&keys));
            }
        }
        if new.is_empty() {
            return Err(format!(
                "there is nothing to write into a preset, so nothing is updated{left}"
            ));
        }
        let mut names = Vec::new();
        let mut written = BTreeSet::new();
        let mut changed = 0;
        for (id, values) in new {
            if let Some(object) = self.show.palettes.get_mut(&id) {
                let name = object.about.name.clone();
                let p = &mut object.holds;
                let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
                let from = values
                    .iter()
                    .map(|(key, &value)| {
                        let at = sources.taken_from(&p.values, &p.layers, key);
                        (key.clone(), (value, at))
                    })
                    .collect();
                let from = whole_units(kinds, &from);
                save_layered(&mut p.values, &mut p.layers, &from, false, &sources);
                names.push(name);
                self.link_own(values.keys(), &id);
                changed += self.follow_palette(&id, kinds)?;
                written.extend(values.into_keys());
                continue;
            }
            if self.show.group_recipes.rules.contains_key(&id) {
                return Err("this cue value is a group recipe; use Store Preset or Store Palette for its linked source, or Update to change the cue's group rule".into());
            }
            if self.show.group_recipes.presets.contains_key(&id) {
                return Err("use Store Preset to edit group recipes".into());
            }
            for key in values.keys() {
                if self
                    .show
                    .palette_links
                    .get(&id)
                    .and_then(|u| u.get(&key.0))
                    .is_some_and(|attrs| attrs.contains_key(&key.1))
                {
                    return Err("this preset value comes from a palette; store/update the palette or store an explicit preset subset to override it".into());
                }
            }
            let object = self.show.presets.get_mut(&id).ok_or("the preset is gone")?;
            let preset = &mut object.holds;
            let layers = self.show.preset_shared.get(&id).cloned();
            // What the programmer has from this preset and is not written keeps
            // its value, also where the current cue has it from elsewhere. Other
            // programmers follow the preset, as the cues do.
            let own = self.hands.0[&self.hand].values.iter();
            let own = own.filter(|(_, e)| e.preset.as_ref() == Some(&id));
            let held = own.filter_map(|(k, _)| Some((k.clone(), preset_value(preset, k)?)));
            let held: BTreeMap<Key, u16> = held.collect();
            let name = object.about.name.clone();
            match layers {
                // Into the layer that each value comes from.
                Some(mut layers) => {
                    let sources = Sources::new(kinds, &self.show.families, &self.show.variables);
                    let from = values.iter().map(|(key, &value)| {
                        let at = sources.taken_from(preset, &layers, key);
                        (key.clone(), (value, at))
                    });
                    let from = whole_units(kinds, &from.collect());
                    save_layered(preset, &mut layers, &from, false, &sources);
                    self.show.set_preset_shared(&id, Some(layers))?;
                }
                None => take_into(preset, &values, &held, kinds, units),
            }
            names.push(name);
            self.link_own(values.keys(), &id);
            changed += self.follow_preset(&id, kinds);
            written.extend(values.into_keys());
        }
        let names = match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => {
                format!("presets {} and {last}", rest.join(", "))
            }
            _ => format!("preset {}", names.concat()),
        };
        let keys: Vec<Key> = written.iter().cloned().collect();
        let after = match self.hands.0[&self.hand].on {
            true => ". The programmer still has all, clear empties it",
            false => ". The programmer is paused",
        };
        let reply = format!(
            "{names} updated with {}, {} changed in cues{left}{after}",
            tally(&keys),
            self::values(changed)
        );
        Ok((reply, written))
    }

    /// Write each value of the programmer into the cue that `current` has it
    /// from. Returns what to say, and what was written.
    fn update(&mut self, current: Option<&str>) -> Result<(String, BTreeSet<Key>), String> {
        let own = self.hands.0[&self.hand].values.clone();
        if own.is_empty() {
            return Err("the programmer is empty, set some values first".into());
        }
        let (current, number) = self.current_in(current)?;
        let cues = &self.show.lists[&self.list].cues;
        let state = cues.state_at(current).map_err(text)?;
        let order = cues.order();
        let at = |id: &str| order.iter().position(|o| o == id);
        let now = at(current).ok_or("the current cue is gone")?;
        // The cue that a value goes into, if the current cue has it.
        let from = |key: &Key| -> Option<String> {
            if let Some((_, from)) = state.get(key) {
                return Some(from.clone());
            }
            // A setting that an effect did not have yet goes where the effect is,
            // unless a cue since then has let go of it.
            let (attribute, param) = effects::split(&key.1)?;
            if matches!(param, Param::Amount | Param::Offset) {
                return None;
            }
            let amount = (key.0.clone(), Param::Amount.of(attribute));
            let (_, from) = state.get(&amount)?;
            let mut since = order[at(from)? + 1..=now].iter();
            let released = since.any(|id| cues.changes(id).is_ok_and(|c| c.contains_key(key)));
            (!released).then(|| from.clone())
        };
        let found = own.iter().filter_map(|(k, e)| Some((from(k)?, k, e)));
        let found: Vec<(String, &Key, &Entry)> = found.collect();
        let recipes = &self.hands.0[&self.hand].recipes;
        let mut assignments = BTreeMap::<String, BTreeSet<String>>::new();
        for rule in recipes {
            let targets: Vec<_> = own
                .iter()
                .filter(|(_, entry)| entry.preset.as_ref() == Some(rule))
                .collect();
            let destinations: BTreeSet<_> =
                targets.iter().filter_map(|(key, _)| from(key)).collect();
            if targets.is_empty()
                || destinations.len() != 1
                || targets.iter().any(|(key, _)| from(key).is_none())
                || self.show.lists[&self.list].cue_only
            {
                return Err("group Update needs one unambiguous source cue with tracking on; use Store Cue to choose a cue and tracking scope explicitly".into());
            }
            assignments
                .entry(destinations.into_iter().next().unwrap())
                .or_default()
                .insert(rule.clone());
        }
        let keys: Vec<Key> = found.iter().map(|(_, k, _)| (*k).clone()).collect();
        let written: BTreeSet<Key> = keys.iter().cloned().collect();
        let left: Vec<Key> = own
            .keys()
            .filter(|k| !written.contains(*k))
            .cloned()
            .collect();
        if keys.is_empty() {
            return Err(format!(
                "no cue up to cue {number} has what is in the programmer ({}), so nothing is updated. store {number} puts it in that cue",
                tally(&left)
            ));
        }
        let into: BTreeSet<usize> = found.iter().filter_map(|(id, ..)| at(id)).collect();
        let into = into.into_iter().map(|i| cues.number(&order[i]));
        let into = into.collect::<Result<Vec<_>, _>>().map_err(text)?;
        let into = match into.split_last() {
            Some((last, rest)) if !rest.is_empty() => {
                format!("cues {} and {last}", rest.join(", "))
            }
            _ => format!("cue {}", into.concat()),
        };
        // In a list with tracking off, the cues after the current one stay.
        let stop = self.stops(current, Goes::Usual, &keys)?;
        let cues = self.cues();
        for (id, (unit, attribute), entry) in found {
            cues.set_value(&id, unit, attribute, i64::from(entry.value), false)
                .map_err(text)?;
            if let Some(preset) = &entry.preset {
                cues.link(&id, unit, attribute, preset).map_err(text)?;
            }
        }
        if let Some((after, held)) = stop {
            cues.hold(&after, &keys, held).map_err(text)?;
        }
        for (cue, rules) in assignments {
            self.show.group_recipes.assign(self.list, &cue, &rules);
        }
        let mut reply = format!("{into} updated with {}", tally(&keys));
        if !left.is_empty() {
            reply += &format!(
                ". No cue up to cue {number} has the rest ({}), which stays only in the programmer",
                tally(&left)
            );
        }
        reply += match self.hands.0[&self.hand].on {
            true => ". The programmer still has all, clear empties it",
            false => ". The programmer is paused",
        };
        Ok((reply, written))
    }

    /// Where a change of these in a cue is to stop. For before the change.
    fn stops(&mut self, id: &str, goes: Goes, keys: &[Key]) -> Result<Stop, String> {
        let only = self.the_list(self.list).cue_only;
        let last = match goes {
            Goes::On => return Ok(None),
            Goes::Usual if !only => return Ok(None),
            Goes::Usual | Goes::Only => id.to_string(),
            Goes::To(number) => {
                let last = self.cue(number)?;
                let order = self.cues().order();
                let at = |id: &str| order.iter().position(|o| o == id);
                if at(&last) < at(id) {
                    return Err(format!("cue {number} is before that cue"));
                }
                last
            }
        };
        let cues = self.cues();
        let Some(after) = cues.after(&last) else {
            return Ok(None);
        };
        let held = cues.held(&after, keys).map_err(text)?;
        Ok(Some((after, held)))
    }

    /// Stop a change there, and say how far it goes on.
    fn reaches(&mut self, id: &str, keys: &[Key], stop: Stop) -> Result<String, String> {
        let cues = self.cues();
        if let Some((after, held)) = stop {
            cues.hold(&after, keys, held).map_err(text)?;
        }
        let last = cues.reach(id, keys).map_err(text)?;
        let is_end = cues.order().last() == Some(&last);
        Ok(match (last == id, is_end) {
            (true, _) => String::new(),
            (_, true) => ". It goes on to the end of the list".into(),
            _ => format!(". It goes on to cue {}", cues.number(&last).map_err(text)?),
        })
    }

    fn tracking(&mut self, on: bool, number: u64) -> String {
        let list = self.the_list(number);
        list.cue_only = !on;
        let name = list_name(list);
        match on {
            true => format!("changes in a cue of {name} go on to the cues after it"),
            false => format!("changes in a cue of {name} are for that cue only"),
        }
    }

    fn assert(&mut self, number: &str, on: bool) -> Result<String, String> {
        let id = self.cue(number)?;
        self.cues().set_assert(&id, on).map_err(text)?;
        Ok(match on {
            true => format!("cue {number} starts all it has as if it set it itself"),
            false => format!("cue {number} starts only what it sets itself"),
        })
    }

    /// The fixed values that a cue has for what its own references are for.
    /// Unblock keeps them, also when they are the same as before: without
    /// them the reference, which is newer than the cues before, would win.
    fn above_references(
        &self,
        id: &str,
        kinds: &Kinds,
    ) -> Result<Vec<(Key, u16, Option<String>)>, String> {
        let data = self.show.group_recipes.cue_data(self.list, id);
        let cues = &self.show.lists[&self.list].cues;
        let changes = cues.changes(id).map_err(text)?;
        let mut kept = Vec::new();
        for key in self.referenced_keys(&data, kinds)? {
            let link = cues.link_in(id, &key);
            let rule = link
                .as_ref()
                .is_some_and(|l| self.show.group_recipes.rules.contains_key(l));
            if let Some(&Some(value)) = changes.get(&key).filter(|_| !rule) {
                kept.push((key, value, link));
            }
        }
        Ok(kept)
    }

    fn block_all(&mut self, on: bool, number: &str, kinds: &Kinds) -> Result<String, String> {
        let id = self.cue(number)?;
        let at = self.list;
        let cues = &self.show.lists[&at].cues;
        let order = cues.order();
        let pos = order.iter().position(|c| c == &id).ok_or("cue gone")?;
        let already = cues.is_block(&id).map_err(text)?;
        let active = |order: &[String]| {
            self.show
                .group_recipes
                .active_rules(at, order, |c| cues.is_block(c).unwrap_or(false))
        };
        if on {
            if !already {
                let active = active(&order[..=pos]);
                if !active.is_empty() {
                    let data = crate::recipes::CueRecipes {
                        ids: active.iter().cloned().collect(),
                        order: active,
                        shields: BTreeMap::new(),
                        parts: self.show.group_recipes.cue_data(at, &id).parts,
                    };
                    self.show.group_recipes.set_cue_data(at, &id, data);
                }
            }
            self.cues().make_block(&id).map_err(text)?;
            return Ok(format!(
                "cue {number} is blocked, so changes before it stop there"
            ));
        }
        if already {
            let previous = active(&order[..pos]);
            let mut data = self.show.group_recipes.cue_data(at, &id);
            let block_ids = data.ids.clone();
            data.ids.retain(|r| !previous.contains(r));
            data.order.retain(|r| data.ids.contains(r));
            data.parts.retain(|r, _| data.ids.contains(r));
            for before in previous {
                if !block_ids
                    .iter()
                    .any(|r| self.show.group_recipes.same_target(r, &before))
                {
                    data.shields.insert(
                        before,
                        crate::recipes::Shield {
                            restore: None,
                            releases: BTreeSet::new(),
                        },
                    );
                }
            }
            self.show.group_recipes.set_cue_data(at, &id, data);
        }
        let kept = match already {
            true => self.above_references(&id, kinds)?,
            false => Vec::new(),
        };
        self.cues().end_block(&id).map_err(text)?;
        for ((unit, name), value, link) in kept {
            let cues = self.cues();
            cues.set_value(&id, &unit, &name, i64::from(value), false)
                .map_err(text)?;
            if let Some(link) = link {
                cues.link(&id, &unit, &name, &link).map_err(text)?;
            }
        }
        Ok(format!("cue {number} is not blocked"))
    }

    fn block(
        &mut self,
        on: bool,
        number: &str,
        which: impl Fn(&Key) -> bool,
        kinds: &Kinds,
    ) -> Result<String, String> {
        let id = self.cue(number)?;
        let kept: BTreeSet<Key> = match on {
            true => BTreeSet::new(),
            false => self
                .above_references(&id, kinds)?
                .into_iter()
                .map(|(key, ..)| key)
                .collect(),
        };
        let cues = self.cues();
        if cues.is_block(&id).map_err(text)? {
            let help = if on {
                ""
            } else {
                ". unblock it as a whole first"
            };
            return Err(format!("cue {number} is blocked as a whole{help}"));
        }
        if !on {
            let which = |key: &Key| which(key) && !kept.contains(key);
            return match cues.unblock(&id, which).map_err(text)? {
                0 => Ok(format!(
                    "cue {number} has nothing that is the same before it"
                )),
                n => Ok(format!("cue {number} leaves {} as before", values(n))),
            };
        }
        let state = cues.state_at(&id).map_err(text)?;
        let keys: Vec<Key> = state.into_keys().filter(which).collect();
        match cues.block(&id, &keys).map_err(text)? {
            0 if keys.is_empty() => Err(format!("cue {number} has nothing of that")),
            0 => Ok(format!("cue {number} sets all of that already")),
            n => Ok(format!(
                "cue {number} sets {} itself, so changes before it stop there",
                values(n)
            )),
        }
    }

    /// Whether anything is another now, and how far that goes on.
    fn edit_in(
        &mut self,
        number: &str,
        keys: &[Key],
        what: Say,
        goes: Goes,
    ) -> Result<(bool, String), String> {
        let id = self.cue(number)?;
        let stop = self.stops(&id, goes, keys)?;
        let cues = self.cues();
        let mut done = true;
        match what {
            Say::Nothing => {
                done = false;
                for key in keys {
                    done |= cues.unset(&id, key).map_err(text)?;
                }
            }
            Say::Release => {
                for (unit, name) in keys {
                    cues.release(&id, unit, name).map_err(text)?;
                }
            }
            Say::Values(levels) => {
                for ((unit, name), v) in keys.iter().zip(levels) {
                    let v = i64::from(v);
                    cues.set_value(&id, unit, name, v, false).map_err(text)?;
                }
            }
            Say::By(by) => {
                let held = cues.held(&id, keys).map_err(text)?;
                for (((unit, name), held), (part, default)) in keys.iter().zip(held).zip(by) {
                    let (old, preset) = held.unwrap_or((default, None));
                    let new = added(old, part);
                    let v = i64::from(new);
                    cues.set_value(&id, unit, name, v, false).map_err(text)?;
                    // A value that is the same still comes from its preset.
                    if let Some(preset) = preset.filter(|_| new == old) {
                        cues.link(&id, unit, name, &preset).map_err(text)?;
                    }
                }
            }
        }
        Ok((done, self.reaches(&id, keys, stop)?))
    }

    /// The cues from `first` to `last`, in order.
    fn span(&self, first: &str, last: &str) -> Result<Vec<String>, String> {
        let (from, to) = (self.cue(first)?, self.cue(last)?);
        let list = self.show.lists.get(&self.list);
        let mut order = list.ok_or("the list is gone")?.cues.order();
        let at = |id: &str| order.iter().position(|o| o == id);
        match (at(&from), at(&to)) {
            (Some(from), Some(to)) if from <= to => Ok(order.drain(from..=to).collect()),
            _ => Err(format!("cue {last} is before cue {first}")),
        }
    }

    /// [`State::edit_in`] for all cues from `first` to `last`.
    fn edit_range(
        &mut self,
        first: &str,
        last: &str,
        keys: &[Key],
        what: Say,
        goes: Goes,
        kinds: &Kinds,
    ) -> Result<(bool, String), String> {
        let ids = self.span(first, last)?;
        let (Some((first, rest)), Some(end)) = (ids.split_first(), ids.last()) else {
            return Err("no cues there".into());
        };
        let stop = self.stops(end, goes, keys)?;
        // A cue with its own reference has to say a later value itself, as
        // what only tracks into it would be older than the reference.
        let mut referenced = BTreeMap::new();
        for id in rest {
            let data = self.show.group_recipes.cue_data(self.list, id);
            referenced.insert(id.clone(), self.referenced_keys(&data, kinds)?);
        }
        let cues = self.cues();
        let mut done = true;
        match what {
            Say::Nothing => {
                done = false;
                for id in &ids {
                    for key in keys {
                        done |= cues.unset(id, key).map_err(text)?;
                    }
                }
            }
            Say::Release => {
                for (unit, name) in keys {
                    cues.release(first, unit, name).map_err(text)?;
                }
                for id in rest {
                    for key in keys {
                        cues.unset(id, key).map_err(text)?;
                        if referenced[id].contains(key) {
                            cues.release(id, &key.0, &key.1).map_err(text)?;
                        }
                    }
                }
            }
            Say::Values(levels) => {
                for ((unit, name), v) in keys.iter().zip(&levels) {
                    let v = i64::from(*v);
                    cues.set_value(first, unit, name, v, false).map_err(text)?;
                }
                let held: Vec<cues::Held> = levels.iter().map(|&v| Some((v, None))).collect();
                for id in rest {
                    for key in keys {
                        cues.unset(id, key).map_err(text)?;
                    }
                    // Nothing goes on into a block, so it sets the value itself.
                    cues.hold(id, keys, held.clone()).map_err(text)?;
                    for ((unit, name), v) in keys.iter().zip(&levels) {
                        if referenced[id].contains(&(unit.clone(), name.clone())) {
                            let v = i64::from(*v);
                            cues.set_value(id, unit, name, v, false).map_err(text)?;
                        }
                    }
                }
            }
            Say::By(by) => {
                // All are read before the first is changed.
                let mut new = Vec::new();
                for (id, spoken) in ids.iter().zip(spoken_of(cues, &ids, keys)) {
                    let held = cues.held(id, keys).map_err(text)?;
                    let each = spoken.into_iter().zip(held).zip(&by);
                    let each = each.map(|((spoken, held), &(part, default))| match held {
                        Some((old, preset)) => {
                            let new = added(old, part);
                            // A value that is the same still comes from its preset.
                            Some((new, preset.filter(|_| new == old)))
                        }
                        None if spoken => None,
                        None => Some((added(default, part), None)),
                    });
                    new.push(each.collect::<Vec<cues::Held>>());
                }
                for (id, held) in ids.iter().zip(new) {
                    cues.hold(id, keys, held).map_err(text)?;
                }
            }
        }
        Ok((done, self.reaches(end, keys, stop)?))
    }

    /// Put what the cue sets of `which` in a part. A new part has the time of
    /// the cue, or without one `fade`.
    fn put_in_part(
        &mut self,
        number: &str,
        part: u8,
        fade: FadeSettings,
        which: impl Fn(&Key) -> bool,
    ) -> Result<String, String> {
        let id = self.cue(number)?;
        let at = self.list;
        let mut data = self.show.group_recipes.cue_data(at, &id);
        let cues = self.cues();
        let changes = cues.changes(&id).map_err(text)?;
        let keys: Vec<Key> = changes.keys().filter(|k| which(k)).cloned().collect();
        if keys.is_empty() {
            return Err(format!("cue {number} sets nothing of that for those units"));
        }
        for rule in &data.ids {
            let members: Vec<_> = changes
                .keys()
                .filter(|k| cues.link_in(&id, k).as_deref() == Some(rule))
                .collect();
            if !members.is_empty() && members.iter().all(|k| which(k)) {
                data.parts.insert(rule.clone(), part);
            } else if members.iter().any(|k| which(k)) {
                data.parts.remove(rule);
            }
        }
        let n = i64::from(part);
        if !cues.parts(&id).map_err(text)?.contains_key(&part) {
            let time = cues.timing(&id).map_err(text)?.unwrap_or(fade);
            cues.set_part_time(&id, n, time).map_err(text)?;
        }
        cues.put_in_part(&id, n, &keys).map_err(text)?;
        self.show.group_recipes.set_cue_data(at, &id, data);
        let many = count(keys.iter());
        Ok(format!("part {part} of cue {number} has got {many}"))
    }

    fn part_time(&mut self, number: &str, part: u8, times: &[&str]) -> Result<String, String> {
        let id = self.cue(number)?;
        let cues = self.cues();
        let old = cues.parts(&id).map_err(text)?.get(&part).map(|p| p.time);
        let old = old.ok_or_else(|| no_part(number, part))?;
        let new = timing(times, Some(old))?;
        let n = i64::from(part);
        cues.set_part_time(&id, n, new).map_err(text)?;
        Ok(format!("time set for part {part} of cue {number}"))
    }

    fn remove_part(&mut self, number: &str, part: u8) -> Result<String, String> {
        let id = self.cue(number)?;
        let cues = self.cues();
        if !cues.remove_part(&id, i64::from(part)).map_err(text)? {
            return Err(no_part(number, part));
        }
        let mut data = self.show.group_recipes.cue_data(self.list, &id);
        data.parts.retain(|_, n| *n != part);
        self.show.group_recipes.set_cue_data(self.list, &id, data);
        Ok(format!("part {part} of cue {number} is gone"))
    }

    /// Give what a cue of the chosen list sets of `which` the proposed times,
    /// as a part of the cue.
    fn time_given(
        &mut self,
        time: &crate::delegation::CueTime,
        fade: FadeSettings,
        which: impl Fn(&Key) -> bool,
    ) -> Result<String, String> {
        let gone = "the cue of the proposed times is deleted; cancel the assignment";
        let list = self.show.lists.get(&self.list).ok_or(gone)?;
        let cues = &list.cues;
        let id = &time.cue;
        let number = cues.number(id).map_err(|_| gone)?.to_string();
        let changes = cues.changes(id).map_err(text)?;
        let given: BTreeSet<Key> = changes.keys().filter(|k| which(k)).cloned().collect();
        if given.is_empty() {
            return Err(format!("cue {number} sets nothing of what was given"));
        }
        // Each value keeps its curve, and without a proposed one its delay, so
        // those that differ in these go in parts of their own.
        let parts = cues.parts(id).map_err(text)?;
        let own = cues.own_times(id).map_err(text)?;
        let whole = cues.timing(id).map_err(text)?.unwrap_or(fade);
        let mut groups: Vec<(FadeSettings, BTreeSet<Key>)> = Vec::new();
        for key in given {
            let part = parts.values().find(|p| p.keys.contains(&key));
            let old = part.map_or_else(|| cues::time_of(own, &key.1, whole), |p| p.time);
            let new = FadeSettings {
                up_us: time.up_us,
                down_us: time.down_us,
                delay_us: time.delay_us.unwrap_or(old.delay_us),
                curve: old.curve,
            };
            match groups.iter_mut().find(|(t, _)| *t == new) {
                Some((_, keys)) => {
                    keys.insert(key);
                }
                None => groups.push((new, BTreeSet::from([key]))),
            }
        }
        let mut used = Vec::new();
        for (new, keys) in groups {
            // A part with just these is used again.
            let parts = self.cues().parts(id).map_err(text)?;
            let same = parts.iter().find(|(_, p)| p.keys == keys).map(|(n, _)| *n);
            let part = same
                .or_else(|| (1..=cues::MAX_PART).find(|n| !parts.contains_key(n)))
                .ok_or_else(|| format!("cue {number} has no free part"))?;
            self.put_in_part(&number, part, fade, |k| keys.contains(k))?;
            let cues = self.cues();
            cues.set_part_time(id, i64::from(part), new).map_err(text)?;
            used.push(part.to_string());
        }
        let parts = if used.len() == 1 { "part" } else { "parts" };
        let used = used.join(" and ");
        Ok(format!("time set for {parts} {used} of cue {number}"))
    }

    fn time(&mut self, number: &str, times: &[&str]) -> Result<String, String> {
        let id = self.cue(number)?;
        let old = self.cues().timing(&id).map_err(text)?;
        let timing = timing(times, old)?;
        self.cues().set_timing(&id, Some(timing)).map_err(text)?;
        Ok(format!("time set for cue {number}"))
    }

    fn cue_delay(
        &mut self,
        number: &str,
        time: &str,
        default: FadeSettings,
    ) -> Result<String, String> {
        let id = self.cue(number)?;
        let mut timing = self.cues().timing(&id).map_err(text)?.unwrap_or(default);
        timing.delay_us = seconds(time)?;
        self.cues().set_timing(&id, Some(timing)).map_err(text)?;
        Ok(format!("delay set for cue {number}"))
    }

    /// For `what` alone: an attribute, or one of the [`GROUPS`].
    fn own_time(&mut self, number: &str, what: &str, times: &[&str]) -> Result<String, String> {
        let id = self.cue(number)?;
        let cues = self.cues();
        let old = cues.own_times(&id).map_err(text)?.get(what).copied();
        let new = match times {
            ["off"] if old.is_none() => {
                return Err(format!("cue {number} has no own time for {what}"))
            }
            ["off"] => None,
            times => Some(timing(times, old)?),
        };
        cues.set_own_time(&id, what, new).map_err(text)?;
        Ok(match new {
            Some(_) => format!("time set for {what} in cue {number}"),
            None => format!("{what} follows the time of cue {number}"),
        })
    }

    /// `SECONDS [ORDER]` or `off`, for the selected units, or without any those it
    /// had, or else all.
    fn shift(
        &mut self,
        number: &str,
        what: &str,
        words: &[&str],
        selection: &[String],
        all: &[String],
    ) -> Result<String, String> {
        let id = self.cue(number)?;
        let cues = self.cues();
        let old = cues.shifts(&id).map_err(text)?.get(what);
        let (us, from) = match words {
            ["off"] => {
                old.ok_or(format!("cue {number} has no such shift"))?;
                cues.set_shift(&id, what, None).map_err(text)?;
                return Ok(format!("the shift is gone from cue {number}"));
            }
            [us] => (us, old.map_or(Direction::Start, |s| s.from)),
            [us, from] => {
                let from = Direction::named(from);
                (
                    us,
                    from.ok_or("the order is start, reverse, middle or ends")?,
                )
            }
            _ => return Err("for example shift 2 3, or shift 2 position 3 middle".into()),
        };
        let us = seconds(us)?;
        let units = match (selection, old) {
            ([], Some(old)) => old.units.clone(),
            ([], None) => all.to_vec(),
            _ => selection.to_vec(),
        };
        if units.len() < 2 {
            return Err("select at least two units, in the order they are to start".into());
        }
        let shift = Shift { from, units, us };
        let reply = format!("cue {number} is {}", shifted(&shift));
        cues.set_shift(&id, what, Some(shift)).map_err(text)?;
        Ok(reply)
    }

    fn mib(&mut self, number: &str, on: bool) -> Result<String, String> {
        let (ids, which) = match number {
            "all" => (self.cues().order(), "all cues".to_string()),
            number => (vec![self.cue(number)?], format!("cue {number}")),
        };
        for id in &ids {
            self.cues().set_mib(id, on).map_err(text)?;
        }
        Ok(match on {
            true => format!("lamps that are dark get ready for {which}"),
            false => format!("lamps do not get ready for {which}"),
        })
    }

    fn name(&mut self, number: &str, name: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        check_name(name)?;
        let name = Some(name).filter(|n| !n.is_empty());
        self.cues().set_name(&id, name).map_err(text)?;
        Ok(match name {
            Some(name) => format!("cue {number} is named {name}"),
            None => format!("cue {number} has no name"),
        })
    }

    fn tempo(&mut self, number: &str, bpm: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        let tempo = match bpm {
            "off" => None,
            bpm => Some(tempo(bpm)?),
        };
        let cues = self.cues();
        cues.set_tempo(&id, tempo.map(i64::from)).map_err(text)?;
        Ok(match tempo {
            Some(t) => format!(
                "cue {number} sets the tempo to {} BPM",
                f64::from(t) / SPEED_UNIT
            ),
            None => format!("cue {number} leaves the tempo as it is"),
        })
    }

    fn follow(&mut self, number: &str, time: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        let follow = match time {
            "off" => None,
            t => Some(seconds(t)?),
        };
        let had_hang = self.cues().hang_us(&id).map_err(text)?.is_some();
        self.cues().set_follow(&id, follow).map_err(text)?;
        Ok(match follow.is_some() && had_hang {
            true => format!("follow set for cue {number}, in place of its hang"),
            false => format!("follow set for cue {number}"),
        })
    }

    /// Like [`State::follow`], but from the end of the fades, and it can be
    /// negative.
    fn hang(&mut self, number: &str, time: &str) -> Result<String, String> {
        let id = self.cue(number)?;
        let hang = match time {
            "off" => None,
            t => Some((between(t, -86_400.0, 86_400.0)? * 1e6).round() as i64),
        };
        let had_follow = self.cues().follow_us(&id).map_err(text)?.is_some();
        self.cues().set_hang(&id, hang).map_err(text)?;
        Ok(match hang.is_some() && had_follow {
            true => format!("hang set for cue {number}, in place of its follow"),
            false => format!("hang set for cue {number}"),
        })
    }
}

/// Do the same for each attribute in a feature group. Those that it does not fit, such
/// as one that has nothing to take away, stay as they are.
fn for_each(
    s: &mut State,
    name: &str,
    attributes: &BTreeSet<String>,
    each: impl Fn(&mut State, &str) -> Result<String, String>,
) -> Result<String, String> {
    let mut said = Err(format!("feature group {name} is empty"));
    for a in attributes {
        let now = each(s, a).map(|text| text.replacen(a.as_str(), name, 1));
        if said.is_err() {
            said = now;
        }
    }
    said
}
