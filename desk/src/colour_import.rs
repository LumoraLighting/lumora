//! Your own CSV files into the colour library of the show: the transmission of a
//! filter into a gel book of your own, and the spectrum of an emitter into the
//! data of its lamp type. See [`crate::spectrum_csv`] for the files. Who may do
//! this is for [`crate::runner::Runner`] to say.
//!
//! What is there is only replaced if that is asked for, see [`Imported::Ask`].
//! Nothing is scaled: all curves of one lamp type have the same unit.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use lumora_engine::cells;
use lumora_engine::cues::group_of;
use lumora_engine::profile::Profile;
use lumora_engine::rig::Types;
use serde::Deserialize;

use crate::colour_library::{self, Library};
use crate::gels::Book;
use crate::match_selection::{inverted, type_of};
use crate::spectra::{self, Emitter, LampData, Quality, Unit};
use crate::{gdtf, spectrum_csv, typical};

/// The largest request of the page. The file in it has its own limit,
/// [`spectrum_csv::MAX_BYTES`], and takes more room as JSON.
pub const MAX_UPLOAD: usize = 2 * spectrum_csv::MAX_BYTES + 16 * 1024;

/// Where a curve goes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Target {
    Gel {
        book: String,
        number: String,
        #[serde(default)]
        name: Option<String>,
    },
    Emitter {
        /// The lamp type, as `patch` names it.
        kind: String,
        attribute: String,
        quality: Quality,
    },
}

/// What the page sends: the name and the text of the chosen file, never a path.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    pub target: Target,
    pub file: String,
    pub text: String,
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Imported {
    Done(String),
    /// Something is there, so nothing was changed. The question to ask before
    /// it is replaced.
    Ask(String),
}

/// The words of a command, where `"two words"` is one.
fn words(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted
                .split_once('"')
                .filter(|(_, after)| after.is_empty() || after.starts_with(char::is_whitespace))
                .ok_or("a double quote is not closed, or has no space after it")?,
            None => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        words.push(word.to_string());
        rest = after.trim_start();
    }
    Ok(words)
}

/// What a typed `gel import` or `emitter import` asks for: where to, the path of
/// the file, and whether to replace.
pub fn typed(line: &str) -> Result<(Target, String, bool), String> {
    let words = words(line)?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words[..] {
        ["gel", how, book, number, path, ref name @ ..] => {
            let name = name.join(" ");
            let target = Target::Gel {
                book: book.to_string(),
                number: number.to_string(),
                name: (!name.is_empty()).then_some(name),
            };
            Ok((target, path.to_string(), how == "import!"))
        }
        ["emitter", how, kind, attribute, path, quality] => {
            let quality = match quality {
                "measured" => Quality::Measured,
                "manufacturer" => Quality::Manufacturer,
                "estimated" => Quality::Estimated,
                _ => return Err("say measured, manufacturer or estimated after the file".into()),
            };
            let target = Target::Emitter {
                kind: kind.to_string(),
                attribute: attribute.to_string(),
                quality,
            };
            Ok((target, path.to_string(), how == "import!"))
        }
        _ => Err(crate::actions::wrong_use(words.first().unwrap_or(&""))),
    }
}

/// The name and bytes of a regular file on this computer, at most one more byte
/// than is read as CSV.
pub fn read(path: &str) -> Result<(String, Vec<u8>), String> {
    let failed = |e: std::io::Error| format!("{path}: {e}");
    // Before it is opened, as a pipe would wait.
    if !std::fs::metadata(path).map_err(failed)?.is_file() {
        return Err(format!("{path} is not a file"));
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut limited = file.take(spectrum_csv::MAX_BYTES as u64 + 1);
    limited.read_to_end(&mut bytes).map_err(failed)?;
    let name = Path::new(path).file_name().unwrap_or_default();
    Ok((name.to_string_lossy().into_owned(), bytes))
}

/// Put the curve in `bytes` into the library. A file that cannot be taken whole
/// changes nothing. The library is to be read again after it.
pub fn import(
    library: &Library,
    types: &Types,
    target: &Target,
    file: &str,
    bytes: &[u8],
    replace: bool,
) -> Result<Imported, String> {
    let folder = library.folder();
    let folder = folder.ok_or("there is no show, so there is no colour folder beside it")?;
    // Only the name, also if a path was sent.
    let file = file.rsplit(['/', '\\']).next().unwrap_or_default();
    let file: String = file.chars().filter(|c| !c.is_control()).collect();
    match target {
        Target::Gel { book, number, name } => {
            let curve =
                spectrum_csv::read_transmission(bytes).map_err(|e| format!("{file}: {e}"))?;
            gel(
                folder,
                book.trim(),
                number,
                name.as_deref(),
                &file,
                curve,
                replace,
            )
        }
        Target::Emitter {
            kind,
            attribute,
            quality,
        } => {
            let (unit, spectrum) =
                spectrum_csv::read_emitter(bytes).map_err(|e| format!("{file}: {e}"))?;
            let unit = unit.ok_or_else(|| {
                format!("{file}: the unit of the power is not stated. Write \"power (W/sr/nm)\", \"power (W/nm)\" or \"power (relative)\" in the header")
            })?;
            let lamp = Lamp::find(types, kind)?;
            let attribute = lamp.emitter(attribute)?;
            let emitter = Emitter {
                attribute,
                source: source(&format!("the file {file}")),
                date: gdtf::today(),
                quality: *quality,
                spectrum,
            };
            lamp.store(folder, emitter, unit, replace)
        }
    }
}

fn source(text: &str) -> String {
    text.chars().take(spectra::MAX_TEXT).collect()
}

fn gel(
    folder: &Path,
    book: &str,
    number: &str,
    name: Option<&str>,
    file: &str,
    curve: Vec<(f64, f64)>,
    replace: bool,
) -> Result<Imported, String> {
    // `gel BOOK NUMBER` takes the last word as the number.
    if number.contains(char::is_whitespace) {
        return Err("the number of a filter cannot have a space".into());
    }
    let stem = Path::new(file).file_stem().unwrap_or_default();
    let stem = source(&stem.to_string_lossy());
    let from = source(&format!("the file {file}, imported {}", gdtf::today()));
    let mut question = None;
    let mut said = String::new();
    let written = colour_library::store_gel(folder, book, |old| {
        let there = old.and_then(|b| {
            let mut all = b.filters().iter();
            all.find(|f| f.number().to_lowercase() == number.to_lowercase())
        });
        let called = name.map(str::trim).filter(|n| !n.is_empty());
        let new = Book::importing(old, book, number, called, &stem, &from, curve)?;
        let in_book = new.name();
        if let Some(filter) = there {
            if !replace {
                let what = match filter.curve() {
                    Some(_) => "Replace its curve?",
                    None => "It has no curve. Add this one and replace its source?",
                };
                let asked = format!(
                    "{in_book} has a filter {} already, {}, from {}. {what}",
                    filter.number(),
                    filter.name(),
                    filter.source()
                );
                question = Some(asked.clone());
                return Err(asked);
            }
        }
        said = format!("imported {number} in {in_book} from {file}");
        let saved = there.map_or(0, |f| f.saved().len());
        if saved > 0 {
            said += &format!(
                ". Its saved mixes are kept and still go first for their {saved} lamp types"
            );
        }
        Ok(new)
    });
    match (written, question) {
        (_, Some(question)) => Ok(Imported::Ask(question)),
        (Ok(path), None) => Ok(Imported::Done(format!("{said}, to {}", path.display()))),
        (Err(e), None) => Err(e),
    }
}

/// A lamp type and its emitters.
struct Lamp<'a> {
    name: &'a str,
    manufacturer: String,
    model: String,
    mode: String,
    /// By attribute without its cell, the colour of light if that is not said
    /// by the attribute: red, green or blue for inverted cyan, magenta, yellow.
    emitters: BTreeMap<String, Option<&'static str>>,
}

impl<'a> Lamp<'a> {
    fn find(types: &'a Types, name: &str) -> Result<Self, String> {
        let exact = types.get_key_value(name);
        let close = || {
            types
                .iter()
                .find(|(n, _)| n.to_lowercase() == name.to_lowercase())
        };
        let (name, profile): (&String, &Profile) = exact.or_else(close).ok_or_else(|| {
            format!("there is no lamp type {name}. A type is named as patch names it")
        })?;
        let [manufacturer, model, mode] = type_of(profile)
            .ok_or_else(|| format!("{name} has no manufacturer, model and mode"))?;
        let inverted = inverted(profile);
        let mut emitters = BTreeMap::new();
        for full in profile.names() {
            let plain = cells::split(full).map_or(full, |(attribute, _)| attribute);
            let kind = match plain.rsplit_once('_') {
                Some((kind, n)) if n.parse::<u32>().is_ok() => kind,
                _ => plain,
            };
            let light = match (kind, inverted.contains(full)) {
                ("cyan", true) => Some("red"),
                ("magenta", true) => Some("green"),
                ("yellow", true) => Some("blue"),
                // Inks take light away.
                ("cyan" | "magenta" | "yellow", false) => continue,
                _ => None,
            };
            let other =
                group_of(kind) == "colour" && !kind.contains("colour") && !kind.starts_with("ct");
            if light.is_some() || typical::knows(kind) || other {
                // The second of a kind is `red_2` also for `cyan_2`.
                emitters.insert(plain.to_string(), light);
            }
        }
        Ok(Lamp {
            name,
            manufacturer,
            model,
            mode,
            emitters,
        })
    }

    /// What an attribute is called in commands and replies.
    fn called(&self, attribute: &str) -> String {
        match self.emitters.get(attribute).copied().flatten() {
            Some(light) => format!("{}{}", light, number_of(attribute)),
            None => attribute.to_string(),
        }
    }

    /// The attribute that `said` names.
    fn emitter(&self, said: &str) -> Result<String, String> {
        let said = said.to_lowercase();
        if self.emitters.contains_key(&said) {
            return Ok(said);
        }
        let found = self.emitters.keys().find(|a| self.called(a) == said);
        found.cloned().ok_or_else(|| {
            let all: Vec<_> = self.emitters.keys().map(|a| self.called(a)).collect();
            match all.is_empty() {
                true => format!("{} has no emitters", self.name),
                false => format!(
                    "{} has no emitter {said}: it has {}",
                    self.name,
                    all.join(", ")
                ),
            }
        })
    }

    fn store(
        &self,
        folder: &Path,
        emitter: Emitter,
        unit: Unit,
        replace: bool,
    ) -> Result<Imported, String> {
        let called = self.called(&emitter.attribute);
        let attribute = emitter.attribute.clone();
        let name = self.name;
        let mut question = None;
        let change = |old: Option<&LampData>| {
            let mut emitters = old.map_or_else(Vec::new, |d| d.emitters().to_vec());
            let at = emitters.iter().position(|e| e.attribute == attribute);
            let there = at.map(|i| emitters.remove(i));
            // With nothing left beside it there is nothing to compare with.
            if let Some(old) = old.filter(|_| !emitters.is_empty()) {
                match old.unit() {
                    Some(other) if other == unit => {}
                    Some(other) => {
                        return Err(format!(
                            "the data of {name} is in {}, this file in {}. All emitters of one lamp type must have the same unit",
                            other.word(),
                            unit.word()
                        ))
                    }
                    None => {
                        return Err(format!(
                            "the data of {name} in colour/lamps does not state its unit, so this cannot be compared with it. If you know it, write \"unit\":\"{}\" into that file, or move the file away",
                            unit.word()
                        ))
                    }
                }
            }
            if let Some(there) = there.as_ref().filter(|_| !replace) {
                let asked = format!(
                    "{name} has data for {called} already, {} from {}, {}. Replace it?",
                    quality(there.quality),
                    there.source,
                    there.date
                );
                question = Some(asked.clone());
                return Err(asked);
            }
            emitters.insert(at.unwrap_or(emitters.len()), emitter);
            let data = LampData::new(
                self.manufacturer.clone(),
                self.model.clone(),
                self.mode.clone(),
                emitters,
            )?;
            Ok(data.with_unit(Some(unit)))
        };
        let written = colour_library::store_emitters(
            folder,
            &self.manufacturer,
            &self.model,
            &self.mode,
            change,
        );
        match (written, question) {
            (_, Some(question)) => Ok(Imported::Ask(question)),
            (Ok(path), None) => Ok(Imported::Done(format!(
                "imported {called} of {name} in {}, to {}",
                unit.word(),
                path.display()
            ))),
            (Err(e), None) => Err(e),
        }
    }
}

/// `_2` of `cyan_2`, or nothing.
fn number_of(attribute: &str) -> &str {
    match attribute.rfind('_') {
        Some(at) if attribute[at + 1..].parse::<u32>().is_ok() => &attribute[at..],
        _ => "",
    }
}

fn quality(quality: Quality) -> &'static str {
    match quality {
        Quality::Measured => "measured",
        Quality::Manufacturer => "manufacturer",
        Quality::Estimated => "estimated",
    }
}

/// `emitter TYPE`: which emitters have data, how good it is, and which lack it.
pub fn tell(library: &Library, types: &Types, words_: &str) -> Result<String, String> {
    let name = match &words(words_)?[..] {
        [] => return Err(crate::actions::wrong_use("emitter")),
        // Also a name with spaces that is not quoted.
        all => all.join(" "),
    };
    let lamp = Lamp::find(types, &name)?;
    let data = library.lamp(&lamp.manufacturer, &lamp.model, &lamp.mode);
    let mut out = format!(
        "{} ({} {}, {}), unit: {}",
        lamp.name,
        lamp.manufacturer,
        lamp.model,
        lamp.mode,
        data.and_then(LampData::unit)
            .map_or("not stated", Unit::word)
    );
    let mut missing = Vec::new();
    for attribute in lamp.emitters.keys() {
        let mut all = data.into_iter().flat_map(LampData::emitters);
        match all.find(|e| &e.attribute == attribute) {
            Some(e) => {
                out += &format!(
                    "\n  {}: {}, from {}, {}",
                    lamp.called(attribute),
                    quality(e.quality),
                    e.source,
                    e.date
                )
            }
            None => missing.push(lamp.called(attribute)),
        }
    }
    out += &match (lamp.emitters.is_empty(), missing.is_empty()) {
        (true, _) => "\nit has no emitters".to_string(),
        (false, true) => "\nno emitter lacks data".to_string(),
        (false, false) => format!(
            "\nwithout data: {}. gel estimates these",
            missing.join(", ")
        ),
    };
    Ok(out)
}
