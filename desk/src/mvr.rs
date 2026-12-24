//! Reads the fixtures of an MVR file (DIN SPEC 15801).
//!
//! Only `GeneralSceneDescription.xml` is read. A matrix there is written as
//! `{u}{v}{w}{o}`: where the x, y and z axes of the object point and where it
//! is, in millimetres with z up, all within the object that it is inside of.
//! Scale is left out of the turn of a fixture. A fixture that is mirrored,
//! flat or skewed has no turn, so the file is refused.

use std::collections::BTreeSet;
use std::io::{Cursor, Read};

use roxmltree::{Document, Node, ParsingOptions};

use crate::show::{Place, FARTHEST_M};
use lumora_engine::patch::UNIVERSE_SIZE;

/// The limits for files that are broken or made to do harm, as for GDTF.
const MAX_XML: u64 = 64 * 1024 * 1024;
const MAX_NODES: u32 = 4_000_000;
const MAX_FIXTURES: usize = 4096;
const MAX_DEPTH: usize = 32;
/// The XML parser takes a time that grows with the square of these, so they are
/// counted first. An MVR element has a few attributes and next to no namespaces.
const MAX_ATTRIBUTES: usize = 128;
const MAX_NAMESPACES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    /// `FixtureID` if it is a number from 1, or else `UnitNumber`.
    pub number: Option<u32>,
    pub name: String,
    /// In the order of the file.
    pub addresses: Vec<Address>,
    /// The name of the GDTF file of its type.
    pub gdtf: Option<String>,
    /// The name of its DMX mode there.
    pub mode: Option<String>,
    pub place: Place,
}

/// Where one DMX break of a fixture starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    /// The number of the break in the file.
    pub dmx_break: u32,
    /// From 1.
    pub universe: u32,
    /// From 1 to 512.
    pub channel: u16,
}

/// Every fixture in the layers of the file, in the order of the file.
pub fn read(file: &[u8]) -> Result<Vec<Fixture>, String> {
    let text = description(file)?;
    count_attributes(&text)?;
    let options = ParsingOptions {
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(&text, options)
        .map_err(|e| format!("the scene cannot be read: {e}"))?;
    let root = document.root_element();
    if root.tag_name().name() != "GeneralSceneDescription" {
        return Err("the file has no scene description".into());
    }
    let layers = child(root, "Scene").and_then(|s| child(s, "Layers"));
    let layers = layers.ok_or("the file has no layers")?;
    let mut out = Vec::new();
    for layer in layers.children().filter(|n| n.tag_name().name() == "Layer") {
        walk(layer, &Matrix::IDENTITY, 1, &mut out)?;
    }
    Ok(out)
}

/// The text of `GeneralSceneDescription.xml`.
fn description(file: &[u8]) -> Result<String, String> {
    let bad = |e: zip::result::ZipError| format!("this is not an MVR file: {e}");
    let mut archive = zip::ZipArchive::new(Cursor::new(file)).map_err(bad)?;
    let is_description = |i: &usize| {
        let name = archive.name_for_index(*i).and_then(Result::ok);
        name.is_some_and(|n| n.eq_ignore_ascii_case("GeneralSceneDescription.xml"))
    };
    let index = (0..archive.len())
        .find(is_description)
        .ok_or("this is not an MVR file: it has no GeneralSceneDescription.xml")?;
    let mut text = Vec::new();
    let found = archive.by_index(index).map_err(bad)?;
    found
        .take(MAX_XML + 1)
        .read_to_end(&mut text)
        .map_err(|e| format!("the file is damaged: {e}"))?;
    if text.len() as u64 > MAX_XML {
        return Err("the scene in the file is too large".into());
    }
    let text = String::from_utf8(text).map_err(|_| "the scene is not UTF-8 text")?;
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// Refuses an element with very many attributes, and a file that declares very
/// many namespaces, without parsing it. What is not well formed is left to the
/// parser.
fn count_attributes(xml: &str) -> Result<(), String> {
    let mut rest = xml;
    let mut namespaces = 0;
    while let Some((_, after)) = rest.split_once('<') {
        // In these, `<`, `=` and quotes are only text.
        let skip = [("!--", "-->"), ("![CDATA[", "]]>"), ("?", "?>")];
        if let Some((start, end)) = skip.iter().find(|(start, _)| after.starts_with(start)) {
            let found = after[start.len()..].split_once(end);
            rest = found.map_or("", |(_, next)| next);
            continue;
        }
        let mut quote = None;
        let mut attributes = 0;
        rest = "";
        for (i, byte) in after.bytes().enumerate() {
            match (quote, byte) {
                (Some(q), _) if q == byte => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(byte),
                (None, b'>') => {
                    rest = &after[i + 1..];
                    break;
                }
                (None, b'=') => {
                    attributes += 1;
                    if attributes > MAX_ATTRIBUTES {
                        return Err("an element in the scene has too many attributes".into());
                    }
                    let before = after[..i].trim_ascii_end();
                    let name = before.rsplit(|c: char| c.is_ascii_whitespace()).next();
                    if name.is_some_and(|n| n == "xmlns" || n.starts_with("xmlns:")) {
                        namespaces += 1;
                        if namespaces > MAX_NAMESPACES {
                            return Err("the scene has too many namespaces".into());
                        }
                    }
                }
                (None, _) => {}
            }
        }
    }
    Ok(())
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.tag_name().name() == name)
}

/// All the text of an element. A comment in it cuts it in parts.
fn text(node: Node) -> String {
    let parts = node.children().filter(Node::is_text);
    let whole: String = parts.filter_map(|n| n.text()).collect();
    whole.trim().to_string()
}

/// The text of a child, if there is any.
fn word(node: Node, name: &str) -> Option<String> {
    Some(text(child(node, name)?)).filter(|t| !t.is_empty())
}

/// Takes a layer or an object in one, and all that is inside of it.
fn walk(node: Node, outer: &Matrix, depth: usize, out: &mut Vec<Fixture>) -> Result<(), String> {
    let name = node.attribute("name").unwrap_or("").trim();
    let at = match child(node, "Matrix") {
        None => *outer,
        Some(own) => {
            let own = Matrix::parse(&text(own))
                .ok_or_else(|| format!("the matrix of \"{name}\" cannot be read"))?;
            outer.of(&own)
        }
    };
    if node.tag_name().name() == "Fixture" {
        if out.len() >= MAX_FIXTURES {
            return Err("the file has too many fixtures".into());
        }
        let made = fixture(node, name, &at).map_err(|e| format!("fixture \"{name}\": {e}"))?;
        out.push(made);
    }
    let Some(list) = child(node, "ChildList") else {
        return Ok(());
    };
    for inner in list.children().filter(Node::is_element) {
        if depth >= MAX_DEPTH {
            return Err("the scene is nested too deeply".into());
        }
        walk(inner, &at, depth + 1, out)?;
    }
    Ok(())
}

fn fixture(node: Node, name: &str, at: &Matrix) -> Result<Fixture, String> {
    // Digits only: "A12" and "1.5" are names and not numbers. 0 is none.
    let number = |tag: &str| {
        let text = word(node, tag)?;
        let digits = text.bytes().all(|b| b.is_ascii_digit());
        text.parse::<u32>().ok().filter(|n| digits && *n > 0)
    };
    let mut addresses = Vec::new();
    let mut breaks = BTreeSet::new();
    let list = child(node, "Addresses");
    for entry in list.iter().flat_map(Node::children) {
        if entry.tag_name().name() != "Address" {
            continue;
        }
        let dmx_break = entry.attribute("break").unwrap_or("0").trim();
        let dmx_break = dmx_break
            .parse()
            .map_err(|_| format!("\"{dmx_break}\" is not a DMX break"))?;
        if !breaks.insert(dmx_break) {
            return Err(format!("DMX break {dmx_break} has two addresses"));
        }
        let text = text(entry);
        let found = address(&text).ok_or_else(|| format!("\"{text}\" is not a DMX address"))?;
        if let Some((universe, channel)) = found {
            addresses.push(Address {
                dmx_break,
                universe,
                channel,
            });
        }
    }
    Ok(Fixture {
        number: number("FixtureID").or_else(|| number("UnitNumber")),
        name: name.to_string(),
        addresses,
        gdtf: word(node, "GDTFSpec"),
        mode: word(node, "GDTFMode"),
        place: at.place()?,
    })
}

/// The universe and channel of an absolute address or of `universe.channel`.
/// `Some(None)` for 0, which is no address.
fn address(text: &str) -> Option<Option<(u32, u16)>> {
    let size = u32::try_from(UNIVERSE_SIZE).ok()?;
    let (universe, channel) = match text.split_once('.') {
        Some((universe, channel)) => {
            let channel = channel.parse().ok().filter(|c| (1..=size).contains(c))?;
            (universe.parse().ok().filter(|u| *u > 0)?, channel)
        }
        None => match text.parse::<u32>().ok()?.checked_sub(1) {
            None => return Some(None),
            Some(before) => (before / size + 1, before % size + 1),
        },
    };
    Some(Some((universe, u16::try_from(channel).ok()?)))
}

/// A turn and a move: a point `p` inside goes to `axes * p + origin`.
#[derive(Clone, Copy)]
struct Matrix {
    /// Where the x, y and z axes go.
    axes: [[f64; 3]; 3],
    origin: [f64; 3],
}

/// How far from square two axes may be. Written with three decimals they are
/// up to 0.0018 from it.
const SKEW: f64 = 2e-3;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Matrix {
    const IDENTITY: Matrix = Matrix {
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        origin: [0.0; 3],
    };

    /// `{u1,u2,u3}{v1,v2,v3}{w1,w2,w3}{o1,o2,o3}`
    fn parse(text: &str) -> Option<Matrix> {
        let mut rest = text.trim();
        let mut rows = [[0.0; 3]; 4];
        for row in &mut rows {
            let (inside, after) = rest.strip_prefix('{')?.split_once('}')?;
            let mut numbers = inside.split(',');
            for value in row {
                let number: f64 = numbers.next()?.trim().parse().ok()?;
                *value = Some(number).filter(|n| n.is_finite())?;
            }
            if numbers.next().is_some() {
                return None;
            }
            rest = after.trim_start();
        }
        let [u, v, w, origin] = rows;
        rest.is_empty().then_some(Matrix {
            axes: [u, v, w],
            origin,
        })
    }

    /// The vector `p` turned and scaled, but not moved.
    fn turned(&self, p: [f64; 3]) -> [f64; 3] {
        let [u, v, w] = self.axes;
        [0, 1, 2].map(|i| u[i] * p[0] + v[i] * p[1] + w[i] * p[2])
    }

    /// `inner`, which is inside of this, seen from outside.
    fn of(&self, inner: &Matrix) -> Matrix {
        let moved = self.turned(inner.origin);
        Matrix {
            axes: inner.axes.map(|axis| self.turned(axis)),
            origin: [0, 1, 2].map(|i| moved[i] + self.origin[i]),
        }
    }

    /// The place in metres, with the angles of R = Rz * Ry * Rx.
    fn place(&self) -> Result<Place, String> {
        let [x, y, z] = self.origin.map(|mm| mm / 1000.0);
        for metres in [x, y, z] {
            // Also refuses what is not a number.
            if !(-FARTHEST_M..=FARTHEST_M).contains(&metres) {
                return Err(format!(
                    "it is more than {FARTHEST_M} metres from the middle"
                ));
            }
        }
        let lengths = self.axes.map(|a| a[0].hypot(a[1]).hypot(a[2]));
        if !lengths.iter().all(|l| l.is_finite() && *l > 1e-9) {
            return Err("its matrix is flat or too large".into());
        }
        let [u, v, w] = [0, 1, 2].map(|i| self.axes[i].map(|c| c / lengths[i]));
        if [dot(u, v), dot(u, w), dot(v, w)]
            .iter()
            .any(|d| d.abs() > SKEW)
        {
            return Err("its matrix is skewed".into());
        }
        // u x v is w if the axes are right handed.
        let cross = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        if dot(cross, w) < 0.0 {
            return Err("its matrix is mirrored".into());
        }
        // u, v and w are the columns of R.
        let level = u[0].hypot(u[1]);
        let ry = (-u[2]).atan2(level);
        // Straight up or down, rx and rz turn about the same line: all in rz.
        let rx = if level > 1e-5 { v[2].atan2(w[2]) } else { 0.0 };
        let (sx, cx) = rx.sin_cos();
        let rz = (w[0] * sx - v[0] * cx).atan2(v[1] * cx - w[1] * sx);
        Ok(Place {
            x: rounded(x, 1e6),
            y: rounded(y, 1e6),
            z: rounded(z, 1e6),
            rx: degrees(rx),
            ry: degrees(ry),
            rz: degrees(rz),
        })
    }
}

/// To a whole number of parts, and never -0.
fn rounded(value: f64, parts: f64) -> f64 {
    (value * parts).round() / parts + 0.0
}

/// An angle from over -180 to 180.
fn degrees(radians: f64) -> f64 {
    match rounded(radians.to_degrees(), 1e4) {
        d if d <= -180.0 => d + 360.0,
        d => d,
    }
}
