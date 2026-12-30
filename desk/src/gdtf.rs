//! Makes profiles from GDTF files (DIN SPEC 15800), one for each DMX mode.
//!
//! Only `description.xml` is read: channels, defaults and how attributes change.
//! Attributes get the names that the other profiles use, so colours, presets and
//! effects work on them. What a profile cannot hold is told in `notes`.
//!
//! Emitter measurements (`PhysicalDescriptions`, `Emitters`) become colour data
//! with [`colour_data`]. A channel function names its emitter. The curve is the
//! `MeasurementPoint`s of the measurement at 100 %, and `LuminousIntensity`, in
//! candela, says how strong it is. Each curve is scaled so that it gives that
//! many candela, so all are in W/sr/nm, however the energies in the file are
//! scaled. An emitter without both is not stored, and nothing is made up. The
//! cells of an attribute share one entry, named without the cell.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::time::{SystemTime, UNIX_EPOCH};

use roxmltree::{Document, Node, ParsingOptions};

use crate::actions;
use crate::colour;
use crate::spectra::{self, Emitter, LampData, Quality};
use lumora_engine::cells;
use lumora_engine::patch::UNIVERSE_SIZE;
use lumora_engine::profile::{Attribute, Physical, Profile, Transition, Unit, DIMMER};

/// Limits for files that are broken or made to do harm.
const MAX_XML: u64 = 64 * 1024 * 1024;
const MAX_NODES: u32 = 4_000_000;
const MAX_INSTANCES: usize = 4096;
const MAX_DEPTH: usize = 32;
/// The part of the energy of a curve that the eye must see, as weighed by ȳ.
/// With less, its candela says next to nothing about its strength.
const LEAST_SEEN: f64 = 1e-3;
/// How far the energy of a curve on the grid of the colour sums may be from
/// that of the curve, as a part of it.
const MOST_WRONG: f64 = 0.05;

/// Not commands now, but they were kept free from the start.
const RESERVED: [&str; 3] = ["back", "go", "x"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// A name for the type, made of the manufacturer, model and mode.
    pub name: String,
    pub profile: Profile,
    /// What the user should know about it.
    pub notes: Vec<String>,
    /// The attributes that give light of their own, each with the emitters that
    /// the file names for it.
    pub emitters: Vec<(String, BTreeSet<String>)>,
}

/// What a file says about the light of one mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Colour {
    /// The emitters that the file has all the data for.
    pub data: Option<LampData>,
    /// What is missing.
    pub notes: Vec<String>,
}

/// The name of a mode, and the type made of it or why it cannot be used.
pub type Mode = (String, Result<Imported, String>);

/// The text of `description.xml`.
pub fn description(file: &[u8]) -> Result<String, String> {
    let bad = |e: zip::result::ZipError| format!("this is not a GDTF file: {e}");
    let mut archive = zip::ZipArchive::new(Cursor::new(file)).map_err(bad)?;
    let is_description = |i: &usize| {
        let name = archive.name_for_index(*i).and_then(Result::ok);
        name.is_some_and(|n| n.eq_ignore_ascii_case("description.xml"))
    };
    let index = (0..archive.len())
        .find(is_description)
        .ok_or("this is not a GDTF file: it has no description.xml")?;
    let mut text = Vec::new();
    let read = archive.by_index(index).map_err(bad)?;
    read.take(MAX_XML + 1)
        .read_to_end(&mut text)
        .map_err(|e| format!("the file is damaged: {e}"))?;
    if text.len() as u64 > MAX_XML {
        return Err("the description in the file is too large".into());
    }
    let text = String::from_utf8(text).map_err(|_| "the description is not UTF-8 text")?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    children(node, name).next()
}

fn children<'a, 'i: 'a, 'n>(
    node: Node<'a, 'i>,
    name: &'n str,
) -> impl Iterator<Item = Node<'a, 'i>> + use<'a, 'i, 'n> {
    node.children().filter(move |n| n.tag_name().name() == name)
}

fn parse(description: &str) -> Result<Document<'_>, String> {
    let options = ParsingOptions {
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(description, options)
        .map_err(|e| format!("the description cannot be read: {e}"))
}

/// Every mode of the fixture.
pub fn modes(description: &str) -> Result<Vec<Mode>, String> {
    let document = parse(description)?;
    let fixture = child(document.root_element(), "FixtureType");
    let fixture = fixture.ok_or("the file has no fixture type")?;
    let word = |names: &[&str], other: &str| {
        let mut found = names.iter().filter_map(|n| fixture.attribute(*n));
        let found = found.find(|v| !v.trim().is_empty());
        found.unwrap_or(other).trim().to_string()
    };
    let manufacturer = word(&["Manufacturer"], "Unknown");
    let model = word(&["Name", "LongName", "ShortName"], "Fixture");
    let geometries: Vec<Node> = child(fixture, "Geometries")
        .map(|g| g.children().filter(Node::is_element).collect())
        .unwrap_or_default();
    let list = child(fixture, "DMXModes").ok_or("the file has no DMX modes")?;
    let out: Vec<_> = children(list, "DMXMode")
        .enumerate()
        .map(|(i, mode)| {
            let name = mode.attribute("Name").unwrap_or("").trim();
            let name = match name {
                "" => format!("Mode {}", i + 1),
                name => name.to_string(),
            };
            let made = import(&manufacturer, &model, &name, mode, &geometries);
            (name, made)
        })
        .collect();
    if out.is_empty() {
        return Err("the file has no DMX modes".into());
    }
    Ok(out)
}

/// A place where the channels of a geometry are used. A cell of an LED bar is a
/// reference to a geometry, with an offset for each DMX break.
struct Place {
    centre: Option<[i64; 3]>,
    geometry: String,
    /// Numbers of the geometries that it is inside of, and its own.
    path: Vec<usize>,
    /// The number of the reference that it comes from.
    reference: Option<usize>,
    breaks: Option<Vec<(u64, u64)>>,
}

/// The outer places of the one that is walked to.
#[derive(Clone, Default)]
struct Outer {
    transform: Transform,
    path: Vec<usize>,
    reference: Option<usize>,
    breaks: Option<Vec<(u64, u64)>>,
}

#[derive(Clone, Default)]
enum Transform {
    #[default]
    Missing,
    Invalid,
    Matrix([[f64; 4]; 4]),
}

impl Transform {
    fn append(&mut self, node: Node) {
        let Some(text) = node.attribute("Position") else {
            return;
        };
        let Some(own) = Self::parse(text) else {
            *self = Self::Invalid;
            return;
        };
        *self = match self {
            Self::Missing => Self::Matrix(own),
            Self::Invalid => Self::Invalid,
            Self::Matrix(parent) => Self::Matrix(std::array::from_fn(|r| {
                std::array::from_fn(|c| (0..4).map(|k| parent[r][k] * own[k][c]).sum())
            })),
        }
    }

    fn parse(text: &str) -> Option<[[f64; 4]; 4]> {
        let mut rows = [[0.; 4]; 4];
        let mut rest = text.trim();
        for row in &mut rows {
            let (values, tail) = rest.strip_prefix('{')?.split_once('}')?;
            let mut cells = values.split(',');
            for cell in row {
                let v = cells.next()?.trim().parse::<f64>().ok()?;
                if !v.is_finite() {
                    return None;
                }
                *cell = v;
            }
            if cells.next().is_some() {
                return None;
            }
            rest = tail.trim();
        }
        (rest.is_empty() && rows[3] == [0., 0., 0., 1.]).then_some(rows)
    }

    fn centre(&self) -> Option<[i64; 3]> {
        let Self::Matrix(m) = self else { return None };
        let p = [m[0][3], m[1][3], m[2][3]];
        p.iter()
            .all(|x| x.abs() <= 1000.)
            .then(|| p.map(|x| (x * 1e6).round() as i64))
    }
}

fn walk(node: Node, all: &[Node], outer: &Outer, out: &mut Vec<Place>) -> Result<(), String> {
    if outer.path.len() > MAX_DEPTH || out.len() > MAX_INSTANCES {
        return Err("its geometry is too large".into());
    }
    let mut inner = outer.clone();
    inner.transform.append(node);
    // Not the number of a place inside, because this one comes first.
    inner.path.push(out.len());
    let mut node = node;
    if node.tag_name().name() == "GeometryReference" {
        let wanted = node.attribute("Geometry").unwrap_or("");
        let Some(target) = all.iter().find(|g| g.attribute("Name") == Some(wanted)) else {
            return Ok(());
        };
        let own = children(node, "Break").map(|b| {
            let number = b.attribute("DMXBreak").and_then(|n| n.trim().parse().ok());
            let number = number.unwrap_or(1);
            let offset = address(b.attribute("DMXOffset").unwrap_or("1"));
            // A reference inside a reference starts where the outer one is.
            let outer = outer.breaks.iter().flatten().find(|(n, _)| *n == number);
            (number, offset + outer.map_or(0, |(_, o)| *o))
        });
        inner.breaks = Some(own.collect());
        inner.reference = Some(out.len());
        // The reference places the instance root. Children keep their local transforms.
        node = *target;
    }
    out.push(Place {
        centre: inner.transform.centre(),
        geometry: node.attribute("Name").unwrap_or("").to_string(),
        path: inner.path.clone(),
        reference: inner.reference,
        breaks: inner.breaks.clone(),
    });
    let geometry = |n: &Node| n.is_element() && n.tag_name().name() != "Break";
    for child in node.children().filter(geometry) {
        walk(child, all, &inner, out)?;
    }
    Ok(())
}

/// Channels before a DMX address, which is a number or `universe.address`.
fn address(text: &str) -> u64 {
    let number = |t: &str| t.trim().parse::<u32>().map_or(1, u64::from).max(1) - 1;
    match text.split_once('.') {
        Some((universe, address)) => number(universe) * UNIVERSE_SIZE + number(address),
        None => number(text),
    }
}

/// A DMX value such as `128/1` as the 16 bits a profile has, on a channel of
/// `bytes` bytes. A single byte goes in the upper half.
fn level(text: &str, bytes: usize) -> Option<u64> {
    let (value, size) = text.trim().split_once('/').unwrap_or((text.trim(), "1"));
    let shift = size.ends_with('s');
    let size: usize = size.trim_end_matches('s').parse().ok()?;
    if !(1..=4).contains(&size) {
        return None;
    }
    let value = value.parse::<u64>().ok()?.min((1 << (8 * size)) - 1);
    let source: Vec<u64> = (0..size).rev().map(|i| value >> (8 * i) & 0xFF).collect();
    // A longer channel repeats the bytes, or gets zeros when they are shifted.
    let byte = |i: usize| match i {
        _ if i >= bytes => 0,
        _ if i < size => source[i],
        _ if shift => 0,
        _ => source[i % size],
    };
    Some(byte(0) << 8 | byte(1))
}

/// The number in names like `Gobo2Pos`.
fn numbered(name: &str) -> (String, u64) {
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    let plain = name.chars().filter(|c| !c.is_ascii_digit()).collect();
    (plain, digits.parse().unwrap_or(1))
}

/// Lumora's name for a GDTF attribute.
fn attribute_name(gdtf: &str, inks: bool) -> String {
    let (plain, n) = numbered(gdtf);
    // The first one of its kind usually has no number.
    let count = |name: &str| match n {
        1 => name.to_string(),
        n => format!("{name}_{n}"),
    };
    let ink = |ink: &str, light: &str| if inks { ink } else { light }.to_string();
    let name = match plain.as_str() {
        "ColorSub_C" => "cyan".into(),
        "ColorSub_M" => "magenta".into(),
        "ColorSub_Y" => "yellow".into(),
        "ColorAdd_R" | "ColorRGB_Red" => ink("cyan", "red"),
        "ColorAdd_G" | "ColorRGB_Green" => ink("magenta", "green"),
        "ColorAdd_B" | "ColorRGB_Blue" => ink("yellow", "blue"),
        "ColorAdd_C" => "cyan_led".into(),
        "ColorAdd_M" => "magenta_led".into(),
        "ColorAdd_Y" => "yellow_led".into(),
        "ColorAdd_RY" => "amber".into(),
        "ColorAdd_GY" => "lime".into(),
        "ColorAdd_GC" => "blue_green".into(),
        "ColorAdd_BC" => "light_blue".into(),
        "ColorAdd_BM" => "purple".into(),
        "ColorAdd_RM" => "pink".into(),
        "ColorAdd_W" => "white".into(),
        "ColorAdd_WW" => "warm_white".into(),
        "ColorAdd_CW" => "cool_white".into(),
        "ColorAdd_UV" => "uv".into(),
        "Color" => format!("colour_wheel_{n}"),
        "Gobo" => count("gobo_wheel"),
        "GoboPos" => count("gobo_rotation"),
        "Prism" => format!("prism_{n}"),
        "PrismPos" => format!("prism_{n}_rotation"),
        "AnimationWheel" => count("effect_wheel_animation"),
        "Focus" => count("focus"),
        "Frost" => count("frost"),
        "Shutter" => count("shutter"),
        "BladeA" => format!("blade_{n}"),
        "BladeB" => format!("blade_{n}_b"),
        "BladeRot" => format!("blade_{n}_swivel"),
        "ShaperRot" => "framing_rotation".into(),
        "PositionMSpeed" => "pan_tilt_speed".into(),
        "LEDFrequency" => "led_frequency".into(),
        _ => snake(gdtf),
    };
    // An attribute with the name of a command could not be set.
    let taken = actions::known(&name) || RESERVED.contains(&name.as_str());
    if name.is_empty() || taken {
        return format!("{name}_value");
    }
    name
}

/// `IrisPulseOpen` as `iris_pulse_open`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    let mut before = ' ';
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            before = '_';
            continue;
        }
        let new = c.is_ascii_uppercase() && !before.is_ascii_uppercase()
            || c.is_ascii_digit() != before.is_ascii_digit()
            || before == '_';
        if new && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
        before = c;
    }
    out.replace("color", "colour")
}

/// Whether the channel goes smoothly from one value to another. Wheels, modes
/// and speeds do not: in between is something else.
fn fades(plain: &str) -> bool {
    let smooth = [
        "Dimmer",
        "Pan",
        "Tilt",
        "CTO",
        "CTC",
        "CTB",
        "Tint",
        "Zoom",
        "Focus",
        "Iris",
        "Frost",
        "ShaperRot",
        "BladeA",
        "BladeB",
        "BladeRot",
        "BladeSoftA",
        "BladeSoftB",
        "GoboPos",
        "PrismPos",
        "AnimationWheelPos",
        "BeamShaper",
        "BeamShaperPos",
        "Blower",
        "Fan",
        "Fog",
        "Haze",
    ];
    let families = [
        "ColorAdd_",
        "ColorSub_",
        "ColorRGB_",
        "HSB_",
        "CIE_",
        "XYZ_",
        "Rot_",
        "Scale_",
        "Video",
    ];
    let smooth = smooth.contains(&plain) || families.iter().any(|f| plain.starts_with(f));
    smooth && !["ColorRGB_Quality", "HSB_Quality"].contains(&plain)
}

/// Channels that can reset or switch off the fixture, or do nothing.
fn locked(plain: &str) -> bool {
    let names = [
        "Control",
        "Function",
        "LampControl",
        "LampPowerMode",
        "NoFeature",
        "Dummy",
        "",
    ];
    names.contains(&plain) || plain.ends_with("Reset")
}

/// Light of its own colour, which a dimmer must scale.
fn emits(gdtf: &str) -> bool {
    let light = ["ColorRGB_Red", "ColorRGB_Green", "ColorRGB_Blue"];
    gdtf.starts_with("ColorAdd_") || light.contains(&gdtf)
}

/// Values and names of the functions and sets of a channel, in order.
fn steps(channel: Node, bytes: usize) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for function in channel
        .descendants()
        .filter(|n| n.tag_name().name() == "ChannelFunction")
    {
        let from = |n: Node| level(n.attribute("DMXFrom").unwrap_or("0/1"), bytes).unwrap_or(0);
        let name = |n: Node| n.attribute("Name").unwrap_or("").to_lowercase();
        out.push((from(function), name(function)));
        out.extend(children(function, "ChannelSet").map(|s| (from(s), name(s))));
    }
    out.sort_by_key(|s| s.0);
    out
}

/// The default from the function that is active from the start.
fn default_of(channel: Node, logical: Node, bytes: usize) -> u64 {
    let functions = || {
        let all = channel.descendants();
        all.filter(|n| n.tag_name().name() == "ChannelFunction")
    };
    let wanted = channel.attribute("InitialFunction").unwrap_or("");
    let wanted = wanted.rsplit('.').next().unwrap_or("");
    let initial = functions().find(|f| !wanted.is_empty() && f.attribute("Name") == Some(wanted));
    let first = child(logical, "ChannelFunction");
    // Files before version 1.1 have it on the channel.
    let from = [initial, first, Some(channel)].into_iter().flatten();
    let mut found = from.filter_map(|n| level(n.attribute("Default")?, bytes));
    found.next().unwrap_or(0)
}

/// What the ends of the channel are in the real world, if one function has all of it.
fn physical_of(channel: Node, plain: &str) -> Option<Physical> {
    let unit = match plain {
        "Pan" | "Tilt" | "Zoom" => Unit::Degrees,
        "CTO" | "CTC" | "CTB" => Unit::Kelvin,
        _ => return None,
    };
    let all = channel.descendants();
    let mut functions = all.filter(|n| n.tag_name().name() == "ChannelFunction");
    let (only, more) = (functions.next()?, functions.next());
    let start = level(only.attribute("DMXFrom").unwrap_or("0/1"), 1);
    // Sets with values of their own need not follow a straight line.
    let bent = children(only, "ChannelSet").any(|s| s.has_attribute("PhysicalFrom"));
    if more.is_some() || start != Some(0) || bent {
        return None;
    }
    let end = |name| only.attribute(name)?.trim().parse::<f64>().ok();
    let (from, to) = (end("PhysicalFrom")?, end("PhysicalTo")?);
    // Many files have 0 to 1 where nobody filled it in.
    let likely = match unit {
        Unit::Degrees => (from - to).abs() > 1.0,
        Unit::Kelvin => from.min(to) >= 1000.0,
    };
    likely.then(|| Physical::new(from, to, unit).ok())?
}

/// The first logical channel and its GDTF attribute.
fn logical_of<'a, 'i>(channel: Node<'a, 'i>) -> Option<(Node<'a, 'i>, &'a str)> {
    let logical = child(channel, "LogicalChannel")?;
    let function = child(logical, "ChannelFunction");
    let name = logical.attribute("Attribute");
    let name = name.or(function.and_then(|f| f.attribute("Attribute")));
    let name = name.unwrap_or("NoFeature");
    Some((logical, name.rsplit('.').next().unwrap_or(name)))
}

struct Channel<'a> {
    gdtf: &'a str,
    base: String,
    path: Vec<usize>,
    reference: Option<usize>,
    /// The start address that the offsets count from.
    part: u64,
    offsets: Vec<u64>,
    default: u64,
    transition: Transition,
    physical: Option<Physical>,
    emitters: [Option<&'a str>; 2],
}

/// The emitters that the functions of a channel name: none, one, or the first
/// two of several, which is all that matters. A file can name very many, and a
/// channel can have very many copies.
fn emitters_of<'a>(channel: Node<'a, '_>) -> [Option<&'a str>; 2] {
    let functions = channel
        .descendants()
        .filter(|n| n.tag_name().name() == "ChannelFunction");
    let named = functions.filter_map(|f| f.attribute("Emitter"));
    let named = named.map(|e| e.rsplit('.').next().unwrap_or(e).trim());
    let mut named = named.filter(|e| !e.is_empty());
    let first = named.next();
    [first, named.find(|&e| Some(e) != first)]
}

/// A copy of a name that is short enough to keep for every mode. A longer one
/// is cut, and is then of no emitter in the file.
fn kept(name: &str) -> String {
    name.chars().take(spectra::MAX_TEXT + 1).collect()
}

/// The number of the cell that each channel belongs to, in DMX order. `None` is
/// for the whole fixture.
///
/// Each reference to a geometry is a cell. So are different geometries that have
/// the same attribute, where the parts of the fixture split up.
fn cells_of(channels: &[Channel]) -> Vec<Option<u64>> {
    let free = |c: &&Channel| c.transition != Transition::Locked;
    let count = |c: &Channel, inside: bool| {
        let same = |o: &&Channel| o.base == c.base && (!inside || o.reference == c.reference);
        channels.iter().filter(free).filter(same).count()
    };
    let repeats = |c: &Channel| free(&c) && count(c, false) > 1;
    let loose = |c: &Channel| c.reference.is_none() && repeats(c) && count(c, true) > 1;
    let paths: Vec<&[usize]> = channels
        .iter()
        .filter(|c| loose(c))
        .map(|c| &*c.path)
        .collect();
    let shared = paths.first().map_or(0, |first| {
        let same = |depth: &usize| paths.iter().all(|p| p.get(*depth) == first.get(*depth));
        (0..first.len()).take_while(same).count()
    });
    let part = |c: &Channel| match c.reference {
        Some(r) if repeats(c) => Some(r),
        None if loose(c) => c.path.get(shared).copied(),
        _ => None,
    };
    let mut order: Vec<usize> = Vec::new();
    for part in channels.iter().filter_map(part) {
        if !order.contains(&part) {
            order.push(part);
        }
    }
    let number = |part| order.iter().position(|&o| o == part).map(|i| i as u64 + 1);
    channels.iter().map(|c| part(c).and_then(number)).collect()
}

fn import(
    manufacturer: &str,
    model: &str,
    mode_name: &str,
    mode: Node,
    geometries: &[Node],
) -> Result<Imported, String> {
    let mut notes = Vec::new();
    let nodes: Vec<Node> = child(mode, "DMXChannels")
        .map(|c| children(c, "DMXChannel").collect())
        .unwrap_or_default();
    let mut places = Vec::new();
    let root = mode.attribute("Geometry").unwrap_or("");
    let root = geometries
        .iter()
        .find(|g| g.attribute("Name") == Some(root));
    match root.or(geometries.first().filter(|_| geometries.len() == 1)) {
        Some(root) => walk(*root, geometries, &Outer::default(), &mut places)?,
        None => {
            // Without a geometry, every channel is there once.
            let names: BTreeSet<&str> = nodes
                .iter()
                .filter_map(|n| n.attribute("Geometry"))
                .collect();
            places.extend(names.into_iter().enumerate().map(|(i, n)| Place {
                geometry: n.to_string(),
                centre: None,
                path: vec![i],
                reference: None,
                breaks: None,
            }));
        }
    }
    // Red, green and blue become the inks that the other fixtures have.
    let used: BTreeSet<&str> = nodes
        .iter()
        .filter_map(|n| Some(logical_of(*n)?.1))
        .collect();
    let has = |all: [&str; 3]| all.iter().all(|a| used.contains(a));
    let light = has(["ColorAdd_R", "ColorAdd_G", "ColorAdd_B"])
        || has(["ColorRGB_Red", "ColorRGB_Green", "ColorRGB_Blue"]);
    let inks = light && !used.iter().any(|a| a.starts_with("ColorSub_"));

    let mut channels: Vec<Channel> = Vec::new();
    let mut unplaced = BTreeSet::new();
    for node in &nodes {
        let offsets = node.attribute("Offset").unwrap_or("None").trim();
        if offsets.is_empty() || offsets.eq_ignore_ascii_case("none") {
            continue; // A virtual channel, made by the console.
        }
        let offsets: Option<Vec<u64>> = offsets
            .split(',')
            .map(|o| {
                o.trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&o| o > 0)
                    .map(u64::from)
            })
            .collect();
        let offsets = offsets.ok_or("a channel has an offset that is not a number")?;
        let Some((logical, gdtf)) = logical_of(*node) else {
            return Err("a channel has no function".into());
        };
        let (plain, _) = numbered(gdtf);
        let bytes = offsets.len();
        let mut default = default_of(*node, logical, bytes);
        let snap = logical.attribute("Snap").unwrap_or("No");
        let snap = ["yes", "on"].contains(&snap.to_lowercase().as_str());
        let transition = match () {
            _ if locked(&plain) => Transition::Locked,
            _ if fades(&plain) && !snap => Transition::Fade,
            _ => Transition::Snap,
        };
        let steps = steps(*node, bytes);
        if plain == "Shutter" {
            let at = steps
                .iter()
                .rfind(|(from, name)| *from <= default && !name.is_empty());
            let open = steps
                .iter()
                .find(|(_, n)| n.contains("open") && !n.contains("puls"));
            match (at, open) {
                (Some((_, name)), Some((from, _))) if name.contains("clos") => default = *from,
                (Some((_, name)), _) if name.contains("open") => {}
                _ => notes.push("The file does not say if the shutter is open at its default. Check it on the lamp".to_string()),
            }
        }
        if plain == "Dimmer" {
            let mut other = node.descendants().filter_map(|f| f.attribute("Attribute"));
            if other.any(|a| numbered(a.rsplit('.').next().unwrap_or(a)).0 != "Dimmer") {
                notes.push("The dimmer channel also has other functions, so some percentages may do something else than dim".into());
            }
        }
        // Dark until a value is set, then white, like the other profiles.
        if plain == "Dimmer" || emits(gdtf) {
            default = 0;
        }
        let named = emitters_of(*node);
        let geometry = node.attribute("Geometry").unwrap_or("");
        let number = node.attribute("DMXBreak").unwrap_or("1").trim();
        let mut found = false;
        for place in places.iter().filter(|p| p.geometry == geometry) {
            found = true;
            let list = place.breaks.as_deref().unwrap_or_default();
            let (own, before) = if number.eq_ignore_ascii_case("overwrite") {
                *list.last().unwrap_or(&(1, 0))
            } else {
                let n = number.parse().map_err(|_| "a DMX break is not a number")?;
                (n, list.iter().find(|b| b.0 == n).map_or(0, |b| b.1))
            };
            let channel = Channel {
                gdtf,
                base: attribute_name(gdtf, inks),
                path: place.path.clone(),
                reference: place.reference,
                part: own,
                offsets: offsets.iter().map(|o| o + before).collect(),
                default,
                transition,
                physical: physical_of(*node, &plain),
                emitters: named,
            };
            // Cells may share their channels.
            let same = |c: &Channel| {
                c.gdtf == gdtf && c.part == channel.part && c.offsets == channel.offsets
            };
            if !channels.iter().any(same) {
                channels.push(channel);
            }
        }
        if !found {
            unplaced.insert(gdtf);
        }
    }
    if !unplaced.is_empty() {
        let names: Vec<&str> = unplaced.into_iter().collect();
        notes.push(format!(
            "Not imported, the file does not say where they are: {}",
            names.join(", ")
        ));
    }
    // Channels at each start address. The offsets go on from one to the next.
    let mut parts: BTreeMap<u64, u64> = BTreeMap::new();
    for c in &channels {
        let size = parts.entry(c.part).or_default();
        *size = c.offsets.iter().copied().fold(*size, u64::max);
    }
    if parts.is_empty() {
        return Err("it has no DMX channels".into());
    }
    if let Some(size) = parts.values().find(|s| **s > UNIVERSE_SIZE) {
        return Err(format!("it has {size} channels, and there is room for 512"));
    }
    for c in &mut channels {
        let before: u64 = parts.range(..c.part).map(|(_, size)| size).sum();
        c.offsets.iter_mut().for_each(|o| *o += before);
    }
    let parts: Vec<u64> = parts.into_values().collect();

    // One of a kind keeps its name, also if the rest of it is in cells. What is
    // left in the same place is numbered in DMX order.
    channels.sort_by_key(|c| c.offsets[0]);
    let cell = cells_of(&channels);
    // Prefer the deepest channel geometry on a single branch (e.g. the
    // beam below a dimmer). Divergent branches must agree on their centre.
    let mut paths: BTreeMap<u64, Vec<&[usize]>> = BTreeMap::new();
    for (channel, id) in channels.iter().zip(&cell) {
        if let Some(id) = id {
            paths.entry(*id).or_default().push(&channel.path);
        }
    }
    let mut centres = BTreeMap::new();
    for (id, mut branches) in paths {
        branches.sort_unstable();
        let mut leaves = branches
            .iter()
            .enumerate()
            .filter(|(i, path)| {
                !branches
                    .get(i + 1)
                    .is_some_and(|next| next.starts_with(path))
            })
            .map(|(_, path)| path.last().and_then(|i| places[*i].centre));
        if let Some(Some(point)) = leaves.next() {
            if leaves.all(|p| p == Some(point)) {
                centres.insert(id, point);
            }
        }
    }
    // A common origin alone tells us nothing about the layout.
    if centres.len() > 1 && centres.values().all(|p| Some(p) == centres.values().next()) {
        centres.clear();
    }
    let mut names: Vec<String> = Vec::new();
    let mut many = BTreeSet::new();
    let bases: BTreeSet<&str> = channels.iter().map(|c| c.base.as_str()).collect();
    for (i, c) in channels.iter().enumerate() {
        let twins =
            (0..channels.len()).filter(|&k| channels[k].base == c.base && cell[k] == cell[i]);
        let twins: Vec<usize> = twins.collect();
        let mut base = c.base.clone();
        if twins.len() > 1 {
            many.insert(c.base.as_str());
            let mut n = 1 + twins.iter().filter(|&&k| k < i).count();
            base = format!("{}_{n}", c.base);
            while bases.contains(base.as_str()) || names.contains(&cells::of(&base, cell[i])) {
                n += 1;
                base = format!("{}_{n}", c.base);
            }
        }
        names.push(cells::of(&base, cell[i]));
    }
    if let Some(count) = cell.iter().flatten().max() {
        notes.push(format!(
            "It has {count} cells. A unit sets all of them, and 25.1 is the first cell of unit 25"
        ));
    }
    if !many.is_empty() {
        let list: Vec<&str> = many.iter().copied().collect();
        notes.push(format!(
            "There is more than one of {}. They are numbered, and each is set by itself",
            list.join(", ")
        ));
    }

    // Every cell has a dimmer, and there is one for all of them.
    let whole = names.iter().any(|n| n == DIMMER);
    let mut dimmed = Vec::new();
    for ((c, name), cell) in channels.iter_mut().zip(&names).zip(&cell) {
        if c.base == DIMMER && name != DIMMER {
            c.default = 0xFFFF;
            if !whole {
                dimmed.push(name.clone());
            }
        } else if emits(c.gdtf) {
            let own = cells::of(DIMMER, *cell);
            let made = cell.is_some() && !names.contains(&own);
            let alone = cell.is_none() && !whole;
            if made || alone {
                dimmed.push(name.clone());
            }
        }
    }
    if !whole && dimmed.is_empty() {
        notes.push("It has no dimmer. The master and Blackout do not work on it".into());
    }
    let inverted: Vec<String> = channels
        .iter()
        .zip(&names)
        .filter(|(c, _)| inks && emits(c.gdtf) && ["cyan", "magenta", "yellow"].contains(&&*c.base))
        .map(|(_, n)| n.clone())
        .collect();
    let mut shut: Vec<&str> = Vec::new();
    let mut attributes = Vec::new();
    let mut physical = BTreeMap::new();
    for (c, name) in channels.iter().zip(&names) {
        if c.transition == Transition::Locked {
            shut.push(name);
        }
        if let Some(real) = c.physical {
            physical.insert(name.clone(), real);
        }
        attributes.push(Attribute {
            name: name.clone(),
            coarse: c.offsets[0],
            fine: c.offsets.get(1).copied(),
            default: c.default,
            transition: c.transition,
        });
    }
    if !shut.is_empty() {
        notes.push(format!(
            "Locked at the default for safety: {}",
            shut.join(", ")
        ));
    }
    notes.dedup();
    let profile = Profile::in_parts(manufacturer, model, mode_name, &parts, &attributes)
        .and_then(|p| p.with_mixing(&inverted, &dimmed))
        .and_then(|p| p.with_physical(physical))
        .and_then(|p| p.with_cell_um(centres))
        .map_err(|e| e.to_string())?;
    if parts.len() > 1 {
        let (count, size) = (parts.len(), profile.size());
        notes.push(format!(
            "It has {count} start addresses, with {size}. Give all of them when you patch it"
        ));
    }
    // A lamp of one colour may have its emitter on the dimmer.
    let mixes = channels.iter().any(|c| emits(c.gdtf));
    let emitters = channels
        .iter()
        .zip(&names)
        .filter(|(c, _)| emits(c.gdtf) || (!mixes && c.base == DIMMER && c.emitters[0].is_some()))
        .map(|(c, name)| {
            let named = c.emitters.iter().flatten().map(|e| kept(e)).collect();
            (name.clone(), named)
        })
        .collect();
    Ok(Imported {
        name: type_name(&[manufacturer, model, mode_name]),
        profile,
        notes,
        emitters,
    })
}

/// A number that is written in a file.
fn decimal(node: Node, name: &str) -> Option<f64> {
    let number = node.attribute(name)?.trim().parse::<f64>().ok()?;
    number.is_finite().then_some(number)
}

/// The curve of an emitter in W/sr/nm, or what is missing for it.
fn spectrum_of(emitter: Node) -> Result<Vec<(f64, f64)>, String> {
    let all: Vec<Node> = children(emitter, "Measurement").collect();
    let full = match all[..] {
        [] => return Err("it has no measurement, so no curve and no relative output".into()),
        [only] if !only.has_attribute("Physical") => only,
        _ => *all
            .iter()
            .find(|m| decimal(**m, "Physical").is_some_and(|p| (p - 100.0).abs() < 1e-6))
            .ok_or("it has no measurement at 100 %")?,
    };
    let intensity = decimal(full, "LuminousIntensity").filter(|i| *i > 0.0);
    let mut nodes = children(full, "MeasurementPoint").peekable();
    let curve = nodes.peek().is_some();
    let intensity = match (curve, intensity) {
        (true, Some(intensity)) => intensity,
        (true, None) => return Err("the relative output (LuminousIntensity) is missing".into()),
        (false, Some(_)) => return Err("the curve (MeasurementPoint) is missing".into()),
        (false, None) => return Err("the curve and the relative output are missing".into()),
    };
    let mut points = Vec::new();
    for node in nodes {
        if points.len() == spectra::MAX_POINTS {
            return Err(format!(
                "its curve has more than {} points",
                spectra::MAX_POINTS
            ));
        }
        let point = decimal(node, "WaveLength").zip(decimal(node, "Energy"));
        points.push(point.ok_or("its curve has a point that cannot be read")?);
    }
    // The rules of the lamp data, with stand-ins for all but the spectrum.
    let mut checked = Emitter {
        attribute: "curve".into(),
        source: "GDTF".into(),
        date: "2000-01-01".into(),
        quality: Quality::Manufacturer,
        spectrum: points,
    };
    let unusable = |e| format!("its curve cannot be used, {e}");
    checked.check().map_err(unusable)?;
    let grid = colour::resample(&checked.spectrum);
    let seen = colour::xyz(&grid).y;
    let energy: f64 = grid.iter().sum::<f64>() * colour::STEP;
    let lines = energy_between(&checked.spectrum);
    // A curve that goes on past the range has half a step at its ends.
    let ends = (grid[0] + grid[colour::COUNT - 1]) * colour::STEP / 2.0;
    if (energy - ends - lines).abs() > lines * MOST_WRONG
        && (energy - lines).abs() > lines * MOST_WRONG
    {
        return Err("its curve is too narrow for the colour sums, which look every 5 nm".into());
    }
    if !(seen > 0.0 && seen >= energy * LEAST_SEEN) {
        return Err(
            "too little of its light is visible for candela to give its relative output".into(),
        );
    }
    let scale = intensity / (683.0 * seen);
    checked.spectrum.iter_mut().for_each(|p| p.1 *= scale);
    checked.check().map_err(unusable)?;
    Ok(checked.spectrum)
}

/// The energy under the straight lines of a curve, in the range of the colour
/// sums.
fn energy_between(points: &[(f64, f64)]) -> f64 {
    let (first, last) = (colour::FIRST, colour::wavelength(colour::COUNT - 1));
    let part = |pair: &[(f64, f64)]| {
        let ((from, low), (to, high)) = (pair[0], pair[1]);
        let at = |w: f64| low + (high - low) * (w - from) / (to - from);
        let (a, b) = (from.max(first), to.min(last));
        match a < b {
            true => (at(a) + at(b)) / 2.0 * (b - a),
            false => 0.0,
        }
    };
    points.windows(2).map(part).sum()
}

/// The day of the newest revision of the file, or else of today.
fn date_of(fixture: Node) -> String {
    let revisions = child(fixture, "Revisions").into_iter();
    let dates = revisions.flat_map(|r| children(r, "Revision"));
    let days = dates.filter_map(|r| r.attribute("Date")?.get(..10));
    let newest = days.filter(|d| spectra::is_date(d)).max();
    newest.map_or_else(today, str::to_string)
}

/// Today in UTC as YYYY-MM-DD.
pub(crate) fn today() -> String {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let mut days = since.map_or(0, |d| d.as_secs() / 86_400);
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!("{year:04}-{month:02}-{:02}", days + 1)
}

/// The colour data that the file has for an imported mode of it.
pub fn colour_data(description: &str, made: &Imported) -> Colour {
    let mut out = Colour {
        data: None,
        notes: Vec::new(),
    };
    if made.emitters.is_empty() {
        return out;
    }
    if let Err(e) = fill(description, made, &mut out) {
        out.notes.push(format!("No emitter data is stored: {e}"));
    }
    out
}

fn fill(description: &str, made: &Imported, out: &mut Colour) -> Result<(), String> {
    let document = parse(description)?;
    let fixture = child(document.root_element(), "FixtureType");
    let fixture = fixture.ok_or("the file has no fixture type")?;
    let list = child(fixture, "PhysicalDescriptions").and_then(|p| child(p, "Emitters"));
    let mut known = BTreeMap::new();
    for node in list.into_iter().flat_map(|l| children(l, "Emitter")) {
        known
            .entry(node.attribute("Name").unwrap_or(""))
            .or_insert(node);
    }
    // The form of the profile has the names that the library looks for.
    let form: serde_json::Value =
        serde_json::from_str(&made.profile.dumps()).map_err(|e| e.to_string())?;
    let field = |name: &str| form[name].as_str().unwrap_or("").to_string();
    let (manufacturer, model, mode) = (field("manufacturer"), field("model"), field("mode"));
    let id = fixture.attribute("FixtureTypeID").unwrap_or("").trim();
    let id = match id {
        "" => String::new(),
        id => format!(", FixtureTypeID {id}"),
    };
    let source: String = format!("GDTF file of {manufacturer} {model}{id}")
        .chars()
        .filter(|c| !c.is_control())
        .take(spectra::MAX_TEXT)
        .collect();
    let date = date_of(fixture);

    // Each emitter of the file is worked out once.
    let mut curves = BTreeMap::new();
    let mut missing: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut found = Vec::new();
    // The cells of an attribute are one emitter, under the name without a cell.
    let mut attributes: Vec<(&str, Option<&BTreeSet<String>>)> = Vec::new();
    let mut at = BTreeMap::new();
    for (name, named) in &made.emitters {
        let attribute = cells::split(name).map_or(&**name, |(a, _)| a);
        let i = *at.entry(attribute).or_insert_with(|| {
            attributes.push((attribute, Some(named)));
            attributes.len() - 1
        });
        if attributes[i].1 != Some(named) {
            attributes[i].1 = None;
        }
    }
    for (attribute, names) in attributes {
        let Some(names) = names else {
            let why = "its cells do not use the same emitter".to_string();
            missing.entry(why).or_default().push(attribute);
            continue;
        };
        let mut names = names.iter();
        let curve = match (names.next(), names.next()) {
            _ if known.is_empty() => Err("the file has no emitter measurements".to_string()),
            (None, _) => Err("the file does not say which emitter it drives".into()),
            (Some(_), Some(_)) => Err("the file names more than one emitter for it".into()),
            (Some(name), None) => curves
                .entry(name)
                .or_insert_with(|| match known.get(name.as_str()) {
                    Some(node) => spectrum_of(*node),
                    None => Err("the file does not have the emitter that it names".into()),
                })
                .clone(),
        };
        match curve {
            Ok(spectrum) => found.push((attribute, spectrum)),
            Err(why) => missing.entry(why).or_default().push(attribute),
        }
    }
    for (why, attributes) in missing {
        let attributes = attributes.join(", ");
        out.notes
            .push(format!("No emitter data is stored for {attributes}: {why}"));
    }
    if found.is_empty() {
        return Ok(());
    }
    if found.len() > spectra::MAX_EMITTERS {
        let most = spectra::MAX_EMITTERS;
        return Err(format!("there are more than {most} emitters in this mode"));
    }
    let emitters = found.into_iter().map(|(attribute, spectrum)| Emitter {
        attribute: attribute.to_string(),
        source: source.clone(),
        date: date.clone(),
        quality: Quality::Manufacturer,
        spectrum,
    });
    let data = LampData::new(manufacturer, model, mode, emitters.collect())?
        .with_unit(Some(spectra::Unit::WattsPerSrNm));
    if data.write().len() > spectra::MAX_BYTES {
        return Err("it is too large".into());
    }
    out.data = Some(data);
    Ok(())
}

/// Usable in a file name and as one word in a command.
fn type_name(parts: &[&str]) -> String {
    let mut out = String::new();
    for c in parts.join("-").chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 80 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "imported" } else { out }.to_string()
}
