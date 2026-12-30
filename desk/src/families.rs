//! Families of lamps: types that are near enough to be programmed alike, under
//! one name such as `Robe T`.
//!
//! What the show says about a type goes before the table here. A type that
//! neither knows has no family. Nothing is guessed from names or attributes
//! that look alike.

use std::collections::BTreeMap;

use lumora_engine::profile::Profile;
use serde_json::Value;

const MAX_NAME: usize = 60;

/// What the show says, by the name of the type. `None` is that it belongs to no
/// family, also if the table knows one for it.
pub type Families = BTreeMap<String, Option<String>>;

/// A family that is known from the start.
struct Known {
    family: &'static str,
    /// The ways in which the manufacturer is written.
    manufacturer: &'static [&'static str],
    /// The model has one of these as a whole word.
    words: &'static [&'static str],
}

const KNOWN: &[Known] = &[Known {
    family: "Robe T",
    manufacturer: &["Robe", "Robe Lighting", "Robe Lighting s.r.o."],
    words: &["T1", "T2"],
}];

/// The family of a type that is called `name` in the show and in commands.
pub fn of<'a>(said: &'a Families, name: &str, profile: Option<&Profile>) -> Option<&'a str> {
    match said.get(name) {
        Some(family) => family.as_deref(),
        None => profile.and_then(from_start),
    }
}

/// The family that the table has for it.
fn from_start(profile: &Profile) -> Option<&'static str> {
    // A profile only tells these two apart in its file form.
    let file: Value = serde_json::from_str(&profile.dumps()).ok()?;
    let manufacturer = file["manufacturer"].as_str()?;
    let model = file["model"].as_str()?;
    let fits = |k: &&Known| {
        let mut words = model.split(|c: char| !c.is_alphanumeric());
        let mut ways = k.manufacturer.iter();
        ways.any(|own| manufacturer.eq_ignore_ascii_case(own))
            && words.any(|w| k.words.iter().any(|own| w.eq_ignore_ascii_case(own)))
    };
    KNOWN.iter().find(fits).map(|k| k.family)
}

/// The name as it is kept: with single spaces, and as it is written already if
/// only capitals differ, so that there are not two that look the same.
pub fn name(said: &Families, kind: &str, text: &str) -> Result<String, String> {
    let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !fits(&name) {
        return Err(format!(
            "a family has a name of 1 to {MAX_NAME} characters, and not off"
        ));
    }
    let table = KNOWN.iter().map(|k| k.family);
    let others = said.iter().filter(|(of, _)| *of != kind);
    let mut all = table.chain(others.filter_map(|(_, family)| family.as_deref()));
    let same = all.find(|f| f.to_lowercase() == name.to_lowercase());
    Ok(same.map_or(name.clone(), str::to_string))
}

/// Whether it can be the name of a family.
pub fn fits(name: &str) -> bool {
    let length = name.chars().count();
    (1..=MAX_NAME).contains(&length)
        && !name.chars().any(char::is_control)
        && !name.eq_ignore_ascii_case("off")
}

/// The feature table excludes housekeeping channels that the engine
/// deliberately includes in its catch-all Beam timing group.
pub(crate) fn feature(name: &str) -> Option<&'static str> {
    // How fast something moves is not a value of its group.
    if ["pan_tilt_speed", "colour_time", "beam_time"].contains(&name) {
        return None;
    }
    let group = lumora_engine::cues::group_of(name);
    if group == "beam"
        && ![
            "zoom", "edge", "focus", "iris", "gobo", "prism", "strobe", "shutter", "frost",
        ]
        .iter()
        .any(|part| name.split('_').any(|word| word == *part))
    {
        return None;
    }
    Some(group)
}

pub(crate) fn feature_source(
    show: &crate::show::Show,
    key: &lumora_engine::playback::Key,
    link: &str,
) -> Option<Value> {
    let source = crate::track::source(show, key, link);
    let source = if source["kind"] == "group" {
        &source["linked"]
    } else {
        &source
    };
    let id = source["id"].as_str()?;
    let name = show.presets.get(id).map(|p| &p.about.name).or_else(|| {
        show.palettes
            .iter()
            .find(|(_, k, _)| k.as_str() == id)
            .map(|(_, _, p)| &p.about.name)
    })?;
    Some(serde_json::json!({"id":id,"kind":source["kind"],"number":source["number"],"name":name}))
}

/// Same subtractive mix and CTO preview as colourOf in common.js.
pub(crate) fn screen_colour(values: &serde_json::Map<String, Value>) -> [u8; 3] {
    let level = |name: &str| {
        values
            .get(name)
            .and_then(|v| v["value"].as_f64())
            .unwrap_or_default()
            / 65535.
    };
    let cmy = ["cyan", "magenta", "yellow"];
    let inks = cmy.iter().any(|n| values.contains_key(*n));
    // White LEDs alone are dark until they are turned up.
    let mixes = inks || !values.contains_key("white");
    std::array::from_fn(|i| {
        let warm = [0., 0.28, 0.58][i] * level("cto");
        let base = if mixes {
            (1. - level(cmy[i])) * (1. - warm)
        } else {
            0.
        };
        ((base + level("white")).min(1.) * 255.).round() as u8
    })
}
