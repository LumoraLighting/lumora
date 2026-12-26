//! Typical emitters: an estimate of the colour data of a lamp type that has
//! none, or not for all of its emitters, from the names of its attributes.
//!
//! The curves are made up. The numbers are round, generic values chosen for
//! this table, not data of any maker or lamp. An estimate is made anew each
//! time it is asked for and is never written to a file.
//!
//! In a profile `cyan`, `magenta` and `yellow` listed as `inverted` are red,
//! green and blue light (see [`lumora_engine::profile`]). Not inverted they are
//! inks: such a lamp mixes by taking light away, and they are no emitters here.
//! What `gel` guesses for them is from [`flags`].

use std::collections::{BTreeMap, BTreeSet};

use lumora_engine::cells;
use lumora_engine::profile::Profile;

use crate::colour::{self, Grid};
use crate::colour_library::{self, Library};
use crate::spectra::{Emitter, LampData, Quality};

/// The source of an estimated emitter.
pub const SOURCE: &str = "Lumora estimate from the name of the attribute";
/// When the table was made.
const DATE: &str = "2026-12-26";

/// A bell-shaped part of a curve.
struct Peak {
    /// The wavelength of the most power, in nm.
    at: f64,
    /// The width at half of that power, in nm.
    width: f64,
    /// The part of the output of the emitter.
    part: f64,
}

struct Typical {
    /// The attribute as `gdtf.rs` names it.
    name: &'static str,
    /// Radiant power at full, with blue as 1.
    output: f64,
    peaks: &'static [Peak],
}

const fn peak(at: f64, width: f64, part: f64) -> Peak {
    Peak { at, width, part }
}

const fn typical(name: &'static str, output: f64, peaks: &'static [Peak]) -> Typical {
    Typical {
        name,
        output,
        peaks,
    }
}

#[rustfmt::skip]
const TABLE: [Typical; 15] = [
    // Deep enough to look red, short enough to still be seen well.
    typical("red", 0.7, &[peak(630.0, 20.0, 1.0)]),
    // Green LEDs are broad and the weakest for the power they take.
    typical("green", 0.5, &[peak(525.0, 35.0, 1.0)]),
    // The most efficient colour, so the measure for the others.
    typical("blue", 1.0, &[peak(460.0, 25.0, 1.0)]),
    // A blue chip with a phosphor: the more phosphor, the warmer.
    typical("white", 1.2, &[peak(450.0, 25.0, 0.22), peak(570.0, 130.0, 0.78)]),
    typical("warm_white", 1.1, &[peak(450.0, 25.0, 0.10), peak(600.0, 130.0, 0.90)]),
    typical("cool_white", 1.3, &[peak(450.0, 25.0, 0.30), peak(560.0, 130.0, 0.70)]),
    // Between red and yellow, narrow and weak.
    typical("amber", 0.3, &[peak(595.0, 20.0, 1.0)]),
    // A phosphor over a blue chip that lets little blue out: broad and strong.
    typical("lime", 1.0, &[peak(560.0, 100.0, 1.0)]),
    // The three between blue and green, from the blue side to the green.
    typical("light_blue", 0.8, &[peak(475.0, 25.0, 1.0)]),
    typical("cyan_led", 0.7, &[peak(495.0, 30.0, 1.0)]),
    typical("blue_green", 0.6, &[peak(510.0, 35.0, 1.0)]),
    // Violet, at the short end of what is seen well.
    typical("purple", 0.7, &[peak(420.0, 20.0, 1.0)]),
    // No single wavelength looks like these two: blue with red, pink mostly red.
    typical("pink", 0.8, &[peak(450.0, 25.0, 0.25), peak(620.0, 80.0, 0.75)]),
    typical("magenta_led", 0.8, &[peak(450.0, 25.0, 0.50), peak(630.0, 20.0, 0.50)]),
    // All of it below the colour grid, so no mix uses it to reach a colour.
    typical("uv", 0.6, &[peak(365.0, 10.0, 1.0)]),
];

/// Whether this is the name of an emitter in the table, without cell and number.
pub(crate) fn knows(name: &str) -> bool {
    TABLE.iter().any(|typical| typical.name == name)
}

/// The colour data of a lamp type and which it is.
#[derive(Debug, Clone, PartialEq)]
pub enum ColourData<'a> {
    /// From the library, with every emitter that has a known name.
    Complete(&'a LampData),
    /// Made now. Every emitter in it has the quality estimated, also those
    /// with a spectrum from the library.
    Estimate(LampData),
}

impl ColourData<'_> {
    pub fn data(&self) -> &LampData {
        match self {
            ColourData::Complete(data) => data,
            ColourData::Estimate(data) => data,
        }
    }
}

/// The colour data to use for the lamp type of `profile`: the data of the
/// library if it is complete, else an estimate, else nothing. Inks are left
/// out. Nothing for a lamp without data and without a known name.
pub fn colour_data<'a>(library: &'a Library, profile: &Profile) -> Option<ColourData<'a>> {
    let form = colour_library::form(profile)?;
    let inverted: BTreeSet<&str> = form["inverted"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str())
        .collect();
    // By attribute without its cell.
    let mut emitters: BTreeMap<&str, &Typical> = BTreeMap::new();
    for full in profile.names() {
        let name = plain(full);
        let light = match (kind(name), inverted.contains(full)) {
            ("cyan", true) => "red",
            ("magenta", true) => "green",
            ("yellow", true) => "blue",
            ("cyan" | "magenta" | "yellow", false) => continue,
            (other, _) => other,
        };
        if let Some(typical) = TABLE.iter().find(|t| t.name == light) {
            emitters.insert(name, typical);
        }
    }
    let known = library.lamp_for(profile);
    let measured: BTreeMap<&str, &Emitter> = known
        .into_iter()
        .flat_map(LampData::emitters)
        .map(|e| (plain(&e.attribute), e))
        .collect();
    if let Some(data) = known {
        if emitters.keys().all(|name| measured.contains_key(name)) {
            return Some(ColourData::Complete(data));
        }
    }
    if emitters.is_empty() {
        return None;
    }

    // The estimates get the scale of the spectra that are there, told by those
    // with a known name, or else by all of them as if their output were 1.
    let (mut power, mut output) = (0.0, 0.0);
    for (name, typical) in &emitters {
        if let Some(emitter) = measured.get(name) {
            power += area(&emitter.spectrum);
            output += typical.output;
        }
    }
    if output == 0.0 {
        power = measured.values().map(|e| area(&e.spectrum)).sum();
        output = measured.len() as f64;
    }
    let scale = if power > 0.0 { power / output } else { 1.0 };

    let mut all: BTreeMap<&str, Emitter> = emitters
        .iter()
        .map(|(&name, typical)| (name, estimate(name, typical, scale)))
        .collect();
    // What the library has goes first, also for a name that is not in the table.
    for (name, emitter) in measured {
        if profile.names().any(|full| plain(full) == name) {
            let mut kept = emitter.clone();
            kept.attribute = name.to_string();
            kept.quality = Quality::Estimated;
            all.insert(name, kept);
        }
    }
    let text = |field: &str| Some(form.get(field)?.as_str()?.to_string());
    let data = LampData::new(
        text("manufacturer")?,
        text("model")?,
        text("mode")?,
        all.into_values().collect(),
    );
    data.ok().map(ColourData::Estimate)
}

/// What the cyan, magenta and yellow flag each take away of the light when it
/// is all in, 0 to 1. Made up and round: the visible light is cut at 500 and
/// 590 nm, with soft edges. Yellow takes what is below the first, magenta what
/// is between them and cyan what is above the second, so that together they
/// take everything once.
pub(crate) fn flags() -> [Grid; 3] {
    // From 0 to 1 around `at`.
    let edge = |nm: f64, at: f64| 1.0 / (1.0 + ((at - nm) / 5.0).exp());
    let each = |index: usize| {
        let nm = colour::wavelength(index);
        let (low, high) = (edge(nm, 500.0), edge(nm, 590.0));
        [high, low - high, 1.0 - low]
    };
    std::array::from_fn(|flag| std::array::from_fn(|index| each(index)[flag]))
}

/// The name without its cell: all cells have the same emitter.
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

/// The power of a spectrum, summed over its wavelengths.
fn area(points: &[(f64, f64)]) -> f64 {
    let pairs = points.windows(2);
    pairs
        .map(|p| (p[1].0 - p[0].0) * (p[0].1 + p[1].1) / 2.0)
        .sum()
}

fn estimate(attribute: &str, typical: &Typical, scale: f64) -> Emitter {
    // Every 5 nm of the colour grid, or every 2 nm below it for UV.
    let below = typical.peaks.iter().all(|p| p.at < 380.0);
    let (first, step, count) = if below { (360, 2, 10) } else { (380, 5, 81) };
    let spectrum = (0..count)
        .map(|i| {
            let nm = f64::from(first + step * i);
            let power: f64 = typical
                .peaks
                .iter()
                .map(|p| {
                    let t = (nm - p.at) / p.width;
                    // The area of a bell of height 1 and this width.
                    let area = p.width * (std::f64::consts::PI / (4.0 * 2f64.ln())).sqrt();
                    p.part * (-4.0 * 2f64.ln() * t * t).exp() / area
                })
                .sum();
            (nm, scale * typical.output * power)
        })
        .collect();
    Emitter {
        attribute: attribute.to_string(),
        source: SOURCE.to_string(),
        date: DATE.to_string(),
        quality: Quality::Estimated,
        spectrum,
    }
}
