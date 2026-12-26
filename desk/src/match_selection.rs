//! `gel BOOK NUMBER`: the values that bring the selected lamps to a gel filter.
//!
//! Each lamp type gets its own mix, halfway between the brightest and the most
//! like the filter (see [`crate::mix`]), from the data of the library or else
//! an estimate (see [`crate::typical`]). The levels of the data are light: for
//! an attribute that the profile lists as inverted, such as the cyan that is
//! red light, the value is the complement.
//!
//! An attribute that gives light and is not in the data is set dark, so that
//! nothing from before shines with the filter. A lamp that cannot mix colours,
//! also one with inks, gets nothing at all.

use std::collections::{BTreeMap, BTreeSet};

use lumora_engine::cells;
use lumora_engine::cues;
use lumora_engine::playback::Key;
use lumora_engine::profile::Profile;
use lumora_engine::rig;

use crate::colour::{self, Grid};
use crate::colour_library::{self, Library};
use crate::gels::Filter;
use crate::mix;
use crate::spectra::{Emitter, LampData};
use crate::typical::{colour_data, ColourData};

/// Attributes that are light of their own, by their names without cell and
/// number. Cyan, magenta and yellow are too when they are inverted.
const LIGHTS: [&str; 16] = [
    "red",
    "green",
    "blue",
    "white",
    "warm_white",
    "cool_white",
    "amber",
    "lime",
    "light_blue",
    "cyan_led",
    "blue_green",
    "purple",
    "pink",
    "magenta_led",
    "yellow_led",
    "uv",
];

/// What a filter does to the selected lamps.
#[derive(Debug, Clone, PartialEq)]
pub struct Matched {
    /// For the programmer.
    pub values: BTreeMap<Key, u16>,
    /// The lowest score of the mixes, 0 to 100.
    pub score: f64,
    /// Lamps that are selected, also with only some of their cells.
    pub selected: usize,
    /// Of those that get values, the ones that go by an estimate.
    pub estimated: usize,
    /// Lamps that get nothing.
    pub skipped: usize,
}

/// The mix of one type, by attribute without its cell.
struct Levels {
    levels: BTreeMap<String, f64>,
    score: f64,
    estimate: bool,
}

/// Match `filter` on the selected units and cells. `profile` is that of a
/// unit. An error if the filter cannot be applied or no lamp can mix colours.
pub fn match_selection<'a>(
    library: &Library,
    filter: &Filter,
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
        score: 100.0,
        selected: units.len(),
        estimated: 0,
        skipped: 0,
    };
    // Each type is mixed once for the emitters that are selected.
    let mut mixed: BTreeMap<(*const Profile, BTreeSet<String>), Option<Levels>> = BTreeMap::new();
    for (unit, cells_of) in units {
        let Some(profile) = profile(unit) else {
            matched.skipped += 1;
            continue;
        };
        let selected = |name: &str| {
            let cell = cells::split(name).map(|(_, cell)| cell);
            cells_of.contains(&None) || cell.is_some() && cells_of.contains(&cell)
        };
        let names = profile.names();
        let there: Vec<&str> = names
            .filter(|name| selected(name) && rig::takes(profile, name))
            .collect();
        let plain_names = there.iter().map(|name| plain(name).to_string()).collect();
        let levels = mixed
            .entry((std::ptr::from_ref(profile), plain_names))
            .or_insert_with_key(|(_, names)| levels(library, profile, names, &target));
        let Some(levels) = levels else {
            matched.skipped += 1;
            continue;
        };
        let inverted = inverted(profile);
        for name in there {
            let plain = plain(name);
            let light = match levels.levels.get(plain) {
                Some(&level) => level,
                None if gives_light(plain, inverted.contains(name)) => 0.0,
                None => continue,
            };
            let value = (light.clamp(0.0, 1.0) * f64::from(u16::MAX)).round() as u16;
            let value = match inverted.contains(name) {
                true => u16::MAX - value,
                false => value,
            };
            matched
                .values
                .insert((unit.to_string(), name.to_string()), value);
        }
        matched.score = matched.score.min(levels.score);
        matched.estimated += usize::from(levels.estimate);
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
) -> Option<Levels> {
    let data = colour_data(library, profile)?;
    let estimate = matches!(data, ColourData::Estimate(_));
    let data = data.data();
    // The data of a library can name more than the lamp has, or has selected.
    let mut emitters: BTreeMap<&str, Emitter> = BTreeMap::new();
    for emitter in data.emitters() {
        let name = plain(&emitter.attribute);
        if names.contains(name) && can_be_emitter(name) {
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
    let found = mix::mix(&lamp, target, mix::HYBRID).ok()?;
    let attributes = lamp.emitters().iter().map(|e| e.attribute.clone());
    Some(Levels {
        levels: attributes.zip(found.levels).collect(),
        score: found.score,
        estimate,
    })
}

/// The attributes that a profile lists as inverted, with their cells.
fn inverted(profile: &Profile) -> BTreeSet<String> {
    let form = colour_library::form(profile);
    let list = form.as_ref().and_then(|f| f["inverted"].as_array());
    let names = list.into_iter().flatten();
    names
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect()
}

/// Never a dimmer, pan, tilt, a wheel or a correction, whatever data says.
fn can_be_emitter(name: &str) -> bool {
    cues::group_of(name) != "dimmer"
        && cues::group_of(name) != "position"
        && !name.contains("wheel")
        && !matches!(
            kind(name),
            "cto" | "ctb" | "ctc" | "tint" | "green_correction"
        )
}

fn gives_light(name: &str, inverted: bool) -> bool {
    let kind = kind(name);
    LIGHTS.contains(&kind)
        || kind.starts_with("colour_add_")
        || kind.starts_with("colour_rgb_")
        || inverted && matches!(kind, "cyan" | "magenta" | "yellow")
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
