//! `gel BOOK NUMBER`: the values that bring the selected lamps to a gel filter.
//!
//! Each lamp type gets its own mix, between the brightest and the most like the
//! filter as the fader says (see [`crate::mix`]), from the data of the library or else
//! an estimate (see [`crate::typical`]). The levels of the data are light: for
//! an attribute that the profile lists as inverted, such as the cyan that is
//! red light, the value is the complement.
//!
//! Cells, and what is on the whole unit, are mixed by the emitters they have:
//! those with the same ones together. What cannot mix colours, fewer than two
//! coloured emitters, is set dark, and so is an attribute that gives light and
//! is not in the data: nothing from before shines with the filter. A lamp of
//! which nothing can mix gets nothing at all.
//!
//! A lamp with cyan, magenta and yellow flags (inks, so not inverted) and no
//! emitters that can mix is guessed: see [`guess`]. It is an estimate without a
//! score, as its spectrum is not known, and the fader does not move it. Its
//! whites are what shines through the flags and stay as they are. A lamp whose
//! emitters can mix uses them, and its flags stay as they are. Wheels and CTO
//! are never moved.
//!
//! Data sets only what has the name of an emitter.

use std::collections::{BTreeMap, BTreeSet};

use lumora_engine::cells;
use lumora_engine::playback::Key;
use lumora_engine::profile::Profile;
use lumora_engine::rig;

use crate::colour::{self, Grid, Xyz};
use crate::colour_library::{self, Library};
use crate::gels::Filter;
use crate::mix;
use crate::spectra::{Emitter, LampData};
use crate::typical::{self, colour_data, ColourData};

/// What a filter does to the selected lamps.
#[derive(Debug, Clone, PartialEq)]
pub struct Matched {
    /// For the programmer.
    pub values: BTreeMap<Key, u16>,
    /// The lowest score of the mixes, 0 to 100. None if there is none with a
    /// score.
    pub score: Option<f64>,
    /// Lamps that are selected, also with only some of their cells.
    pub selected: usize,
    /// Of those that get values, the ones that go by an estimate.
    pub estimated: usize,
    /// The ids of the units whose emitters are estimated, so that data of
    /// their type would make them better. Not those guessed from flags.
    pub estimates: Vec<String>,
    /// Of the estimated ones, those guessed from flags, which have no score.
    pub guessed: usize,
    /// Whether every mix with a score has the colour of the filter.
    pub reached: bool,
    /// Lamps that get nothing.
    pub skipped: usize,
    /// Cells, or whole units beside their cells, that are set dark in the
    /// lamps that get values, as they cannot mix colours.
    pub dark: usize,
}

/// The mix of one type, by attribute without its cell.
struct Levels {
    levels: BTreeMap<String, f64>,
    score: f64,
    estimate: bool,
    reached: bool,
}

/// Match `filter` on the selected units and cells at `fader`, from
/// [`mix::BRIGHTEST`] to [`mix::SPECTRAL`]. `profile` is that of a
/// unit. An error if the filter cannot be applied or no lamp can mix colours.
pub fn match_selection<'a>(
    library: &Library,
    filter: &Filter,
    fader: f64,
    selected: impl IntoIterator<Item = (&'a str, Option<u64>)>,
    profile: impl Fn(&str) -> Option<&'a Profile>,
) -> Result<Matched, String> {
    let number = filter.number();
    let curve = filter
        .curve()
        .ok_or_else(|| format!("filter {number} has no curve, so it cannot be applied"))?;
    let target = colour::filtered(&colour::resample(curve));
    if colour::xyz(&target).uv().is_none() {
        return Err(format!("filter {number} lets no visible light through"));
    }

    // The cells that are selected of each unit, `None` for all of it.
    let mut units: BTreeMap<&str, BTreeSet<Option<u64>>> = BTreeMap::new();
    for (unit, cell) in selected {
        units.entry(unit).or_default().insert(cell);
    }
    let mut matched = Matched {
        values: BTreeMap::new(),
        score: None,
        selected: units.len(),
        estimated: 0,
        estimates: Vec::new(),
        guessed: 0,
        reached: true,
        skipped: 0,
        dark: 0,
    };
    // Each type is mixed once for each set of emitters.
    let mut mixed: BTreeMap<(*const Profile, BTreeSet<String>), Option<Levels>> = BTreeMap::new();
    // The same for every lamp with flags, so found once.
    let mut guessed: Option<[f64; 3]> = None;
    // Which types are guessed, each asked once.
    let mut flagged: BTreeMap<*const Profile, bool> = BTreeMap::new();
    for (unit, cells_of) in units {
        let Some(profile) = profile(unit) else {
            matched.skipped += 1;
            continue;
        };
        let selected = |name: &str| {
            let cell = cells::split(name).map(|(_, cell)| cell);
            cells_of.contains(&None) || cell.is_some() && cells_of.contains(&cell)
        };
        let inverted = inverted(profile);
        let flags = *flagged
            .entry(std::ptr::from_ref(profile))
            .or_insert_with(|| by_flags(library, profile));
        // The lights of each cell, and those of the whole unit as `None`.
        let mut places: BTreeMap<Option<u64>, Vec<&str>> = BTreeMap::new();
        for name in profile.names() {
            let turned = inverted.contains(name);
            let light = match flags {
                // Whites are the source behind the flags.
                true => {
                    is_ink(name, turned)
                        || gives_light(plain(name), turned) && !is_white(plain(name))
                }
                false => gives_light(plain(name), turned),
            };
            if light && selected(name) && rig::takes(profile, name) {
                let cell = cells::split(name).map(|(_, cell)| cell);
                places.entry(cell).or_default().push(name);
            }
        }
        let mut values = Vec::new();
        let mut dark = 0;
        let mut mixes = false;
        let mut estimate = false;
        let mut data_helps = false;
        let mut by_guess = false;
        for names in places.into_values() {
            let ink = |name: &str| ink_of(name, inverted.contains(name));
            if flags && (0..3).all(|flag| names.iter().any(|n| ink(n) == Some(flag))) {
                let levels = *guessed.get_or_insert_with(|| guess(&target));
                mixes = true;
                estimate = true;
                by_guess = true;
                for name in names {
                    let value = match ink(name) {
                        Some(flag) => (levels[flag] * f64::from(u16::MAX)).round() as u16,
                        None if inverted.contains(name) => u16::MAX,
                        None => 0,
                    };
                    values.push(((unit.to_string(), name.to_string()), value));
                }
                continue;
            }
            let emitters = names
                .iter()
                .filter(|name| is_emitter(plain(name), inverted.contains(**name)))
                .map(|name| plain(name).to_string())
                .collect();
            let found = mixed
                .entry((std::ptr::from_ref(profile), emitters))
                .or_insert_with_key(|(_, emitters)| {
                    levels(library, profile, emitters, &target, fader)
                });
            match found {
                Some(found) => {
                    mixes = true;
                    estimate |= found.estimate;
                    data_helps |= found.estimate;
                    let lowest = matched.score.map_or(found.score, |s| s.min(found.score));
                    matched.score = Some(lowest);
                    matched.reached &= found.reached;
                }
                None => dark += 1,
            }
            for name in names {
                let level = found.as_ref().and_then(|f| f.levels.get(plain(name)));
                let light = level.copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let value = (light * f64::from(u16::MAX)).round() as u16;
                let value = match inverted.contains(name) {
                    true => u16::MAX - value,
                    false => value,
                };
                values.push(((unit.to_string(), name.to_string()), value));
            }
        }
        if !mixes {
            matched.skipped += 1;
            continue;
        }
        matched.values.extend(values);
        matched.dark += dark;
        matched.estimated += usize::from(estimate);
        matched.guessed += usize::from(by_guess);
        if data_helps {
            matched.estimates.push(unit.to_string());
        }
    }
    if matched.skipped == matched.selected {
        return Err("none of the selected units can mix colours".into());
    }
    Ok(matched)
}

/// The mix of a type over those of its emitters that are in `names`. `None` if
/// they cannot mix colours.
fn levels(
    library: &Library,
    profile: &Profile,
    names: &BTreeSet<String>,
    target: &Grid,
    fader: f64,
) -> Option<Levels> {
    let (lamp, estimate) = mixable(library, profile, names)?;
    let found = mix::mix(&lamp, target, fader).ok()?;
    let attributes = lamp.emitters().iter().map(|e| e.attribute.clone());
    Some(Levels {
        levels: attributes.zip(found.levels).collect(),
        score: found.score,
        estimate,
        reached: found.reached,
    })
}

/// The data of those emitters of a type that are in `names`, and whether it is
/// an estimate. `None` if they cannot mix colours.
fn mixable(
    library: &Library,
    profile: &Profile,
    names: &BTreeSet<String>,
) -> Option<(LampData, bool)> {
    let data = colour_data(library, profile)?;
    let estimate = matches!(data, ColourData::Estimate(_));
    let data = data.data();
    // The data of a library can name more than is here.
    let mut emitters: BTreeMap<&str, Emitter> = BTreeMap::new();
    for emitter in data.emitters() {
        let name = plain(&emitter.attribute);
        if names.contains(name) {
            emitters.entry(name).or_insert_with(|| Emitter {
                attribute: name.to_string(),
                ..emitter.clone()
            });
        }
    }
    // Whites alone go from warm to cold at most, and UV gives no colour.
    let coloured = emitters
        .keys()
        .filter(|name| !matches!(kind(name), "white" | "warm_white" | "cool_white" | "uv"));
    if coloured.count() < 2 {
        return None;
    }
    let lamp = LampData::new(
        data.manufacturer().to_string(),
        data.model().to_string(),
        data.mode().to_string(),
        emitters.into_values().collect(),
    )
    .ok()?;
    Some((lamp, estimate))
}

/// Whether a type is guessed from its flags: it has all three, and its
/// emitters, if any, cannot mix colours.
pub(crate) fn by_flags(library: &Library, profile: &Profile) -> bool {
    let inverted = inverted(profile);
    let mut inks = [false; 3];
    let mut emitters = BTreeSet::new();
    for name in profile.names().filter(|name| rig::takes(profile, name)) {
        let turned = inverted.contains(name);
        if let Some(flag) = ink_of(name, turned) {
            inks[flag] = true;
        } else if is_emitter(plain(name), turned) {
            emitters.insert(plain(name).to_string());
        }
    }
    inks == [true; 3] && mixable(library, profile, &emitters).is_none()
}

/// The colour temperature taken for the source of a lamp with flags, in kelvin.
const FLAG_SOURCE_KELVIN: f64 = 6500.0;

/// The cyan, magenta and yellow flags, 0 open to 1 all in, for `target`, the
/// filter in the 3200 K reference.
///
/// The light is a 6500 K source, and each flag takes away its part of it (see
/// [`typical::flags`]). The two have another white, so each colour is taken
/// relative to the white of its own source: X, Y and Z of the target are
/// divided by those of the reference and multiplied by those of the source.
/// A clear filter is then the source with the flags open. The colour is the
/// nearest in u′v′, with one flag open as that leaves the most light. All are
/// open if that is already as near as counts.
fn guess(target: &Grid) -> [f64; 3] {
    let flags = typical::flags();
    let source = colour::black_body(FLAG_SOURCE_KELVIN);
    // The light with each flag all in or out. It is linear in each level.
    let corners: [Xyz; 8] = std::array::from_fn(|corner| {
        colour::xyz(&std::array::from_fn(|i| {
            let through = (0..3).filter(|flag| corner & (1 << flag) != 0);
            through.fold(source[i], |light, flag| light * (1.0 - flags[flag][i]))
        }))
    });
    let (white, reference) = (corners[0], colour::xyz(&colour::reference()));
    let wanted = colour::xyz(target);
    let aim = Xyz {
        x: wanted.x / reference.x * white.x,
        y: wanted.y / reference.y * white.y,
        z: wanted.z / reference.z * white.z,
    };
    let Some((u, v)) = aim.uv() else {
        return [0.0; 3];
    };
    let distance = |levels: [f64; 3]| {
        let mut light = Xyz {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        for (corner, xyz) in corners.iter().enumerate() {
            let weight: f64 = (0..3)
                .map(|flag| match corner & (1 << flag) != 0 {
                    true => levels[flag],
                    false => 1.0 - levels[flag],
                })
                .product();
            light.x += weight * xyz.x;
            light.y += weight * xyz.y;
            light.z += weight * xyz.z;
        }
        light
            .uv()
            .map_or(f64::INFINITY, |at| (at.0 - u).hypot(at.1 - v))
    };
    let open = [0.0; 3];
    if distance(open) <= mix::REACHED {
        return open;
    }
    let mut best = (distance(open), open, [0, 1]);
    for pair in [[0, 1], [0, 2], [1, 2]] {
        for a in 0..=100 {
            for b in 0..=100 {
                let mut levels = open;
                levels[pair[0]] = f64::from(a) / 100.0;
                levels[pair[1]] = f64::from(b) / 100.0;
                let off = distance(levels);
                if off < best.0 {
                    best = (off, levels, pair);
                }
            }
        }
    }
    let mut step = 0.01;
    for _ in 0..10 {
        step /= 2.0;
        let (_, from, pair) = best;
        for a in -2..=2 {
            for b in -2..=2 {
                let mut levels = from;
                levels[pair[0]] = (from[pair[0]] + f64::from(a) * step).clamp(0.0, 1.0);
                levels[pair[1]] = (from[pair[1]] + f64::from(b) * step).clamp(0.0, 1.0);
                let off = distance(levels);
                if off < best.0 {
                    best = (off, levels, pair);
                }
            }
        }
    }
    best.1
}

/// The attributes that a profile lists as inverted, with their cells.
pub(crate) fn inverted(profile: &Profile) -> BTreeSet<String> {
    let form = colour_library::form(profile);
    let list = form.as_ref().and_then(|f| f["inverted"].as_array());
    let names = list.into_iter().flatten();
    names
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect()
}

/// Manufacturer, model and mode of a profile.
pub(crate) fn type_of(profile: &Profile) -> Option<[String; 3]> {
    let form = colour_library::form(profile)?;
    let field = |name: &str| Some(form.get(name)?.as_str()?.to_string());
    Some([field("manufacturer")?, field("model")?, field("mode")?])
}

/// Cyan, magenta or yellow that is ink, not light.
pub(crate) fn is_ink(name: &str, inverted: bool) -> bool {
    ink_of(name, inverted).is_some()
}

/// Which flag an ink is, as in [`typical::flags`].
fn ink_of(name: &str, inverted: bool) -> Option<usize> {
    let flag = ["cyan", "magenta", "yellow"]
        .iter()
        .position(|ink| *ink == kind(plain(name)));
    flag.filter(|_| !inverted)
}

fn is_white(name: &str) -> bool {
    matches!(kind(name), "white" | "warm_white" | "cool_white")
}

/// What gives a lamp its colour in the selected cells: emitters, other lights,
/// and inks. No wheels and no colour temperature.
pub(crate) fn colour_channels<'a>(
    profile: &'a Profile,
    cells_of: &BTreeSet<Option<u64>>,
    inverted: &BTreeSet<String>,
) -> Vec<&'a str> {
    let names = profile.names().filter(|name| {
        let turned = inverted.contains(*name);
        let cell = cells::split(name).map(|(_, cell)| cell);
        let selected = cells_of.contains(&None) || cell.is_some() && cells_of.contains(&cell);
        let colour = gives_light(plain(name), turned) || is_ink(name, turned);
        colour && selected && rig::takes(profile, name)
    });
    names.collect()
}

/// The allow list: the names of emitters that [`typical`] knows, also cyan,
/// magenta and yellow when they are inverted, and `yellow_led`.
fn is_emitter(name: &str, inverted: bool) -> bool {
    let kind = kind(name);
    typical::knows(kind)
        || kind == "yellow_led"
        || inverted && matches!(kind, "cyan" | "magenta" | "yellow")
}

/// An emitter, or a colour of a GDTF file that has no name here, which data
/// does not set and which is made dark.
fn gives_light(name: &str, inverted: bool) -> bool {
    is_emitter(name, inverted) || name.starts_with("colour_add_") || name.starts_with("colour_rgb_")
}

/// The name without its cell.
fn plain(name: &str) -> &str {
    cells::split(name).map_or(name, |(attribute, _)| attribute)
}

/// The name without the number of a second one of its kind, as in `white_2`.
fn kind(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((kind, n)) if n.parse::<u32>().is_ok() => kind,
        _ => name,
    }
}
