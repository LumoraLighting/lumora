//! The colour data of one lamp type in one mode: a spectrum for each emitter,
//! with where it comes from and how good it is. Read from and written to JSON.
//!
//! The powers of all emitters of a lamp type are on one scale, so that they can
//! be compared and added. A [`LampData`] is always complete and cannot be
//! changed, so data that is estimated stays estimated.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The revision of the JSON form that is written and read.
pub const REVISION: u32 = 1;
/// The wavelengths that a spectrum may have, in nm.
pub const SHORTEST: f64 = 360.0;
pub const LONGEST: f64 = 830.0;
pub const MAX_EMITTERS: usize = 32;
/// Enough for every 0.5 nm from the shortest to the longest.
pub const MAX_POINTS: usize = 1000;
/// Characters in a manufacturer, model, mode or source.
pub const MAX_TEXT: usize = 200;
/// Characters in an attribute name.
pub const MAX_ATTRIBUTE: usize = 60;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Measured,
    Manufacturer,
    Estimated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emitter {
    /// The name of the attribute in the profile that drives it.
    pub attribute: String,
    /// Where the data comes from.
    pub source: String,
    /// When the data was made, as YYYY-MM-DD.
    pub date: String,
    pub quality: Quality,
    /// Pairs of wavelength in nm and power at full, by rising wavelength.
    pub spectrum: Vec<(f64, f64)>,
}

/// What the powers of a spectrum are in. All emitters of a lamp type share it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    #[serde(rename = "W/sr/nm")]
    WattsPerSrNm,
    #[serde(rename = "W/nm")]
    WattsPerNm,
    /// On one scale of their own, such as that of one set of measurements.
    #[serde(rename = "relative")]
    Relative,
}

impl Unit {
    pub const ALL: [Unit; 3] = [Unit::WattsPerSrNm, Unit::WattsPerNm, Unit::Relative];

    pub fn word(self) -> &'static str {
        match self {
            Unit::WattsPerSrNm => "W/sr/nm",
            Unit::WattsPerNm => "W/nm",
            Unit::Relative => "relative",
        }
    }
}

/// Not `Deserialize`: [`LampData::read`] is the way in, with its checks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LampData {
    revision: u32,
    manufacturer: String,
    model: String,
    mode: String,
    /// Not there in data from before units were stated.
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<Unit>,
    emitters: Vec<Emitter>,
}

/// The JSON form, before it is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    revision: u32,
    manufacturer: String,
    model: String,
    mode: String,
    #[serde(default)]
    unit: Option<Unit>,
    emitters: Vec<Emitter>,
}

/// Read first, so that a newer file is not refused for what is new in it.
#[derive(Deserialize)]
struct Head {
    revision: u32,
}

impl LampData {
    /// Refuses data that is incomplete or too large, with the reason.
    pub fn new(
        manufacturer: String,
        model: String,
        mode: String,
        emitters: Vec<Emitter>,
    ) -> Result<Self, String> {
        let data = LampData {
            revision: REVISION,
            manufacturer,
            model,
            mode,
            unit: None,
            emitters,
        };
        data.check()?;
        Ok(data)
    }

    pub fn read(file: &[u8]) -> Result<Self, String> {
        if file.len() > MAX_BYTES {
            return Err(format!("the file is larger than {MAX_BYTES} bytes"));
        }
        let bad = |e: serde_json::Error| format!("the emitter data cannot be read: {e}");
        let Head { revision } = serde_json::from_slice(file).map_err(bad)?;
        if revision != REVISION {
            return Err(format!(
                "the emitter data has revision {revision}, only {REVISION} can be read"
            ));
        }
        let read: File = serde_json::from_slice(file).map_err(bad)?;
        debug_assert_eq!(read.revision, revision);
        let data = Self::new(read.manufacturer, read.model, read.mode, read.emitters)?;
        Ok(data.with_unit(read.unit))
    }

    pub fn with_unit(mut self, unit: Option<Unit>) -> Self {
        self.unit = unit;
        self
    }

    pub fn unit(&self) -> Option<Unit> {
        self.unit
    }

    pub fn write(&self) -> String {
        serde_json::to_string(self).expect("text and finite numbers can be written")
    }

    pub fn manufacturer(&self) -> &str {
        &self.manufacturer
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    pub fn emitters(&self) -> &[Emitter] {
        &self.emitters
    }

    fn check(&self) -> Result<(), String> {
        text("the manufacturer", &self.manufacturer, MAX_TEXT)?;
        text("the model", &self.model, MAX_TEXT)?;
        text("the mode", &self.mode, MAX_TEXT)?;
        if self.emitters.is_empty() {
            return Err("there are no emitters".into());
        }
        if self.emitters.len() > MAX_EMITTERS {
            return Err(format!("there are more than {MAX_EMITTERS} emitters"));
        }
        let mut names = BTreeSet::new();
        for emitter in &self.emitters {
            let name = &emitter.attribute;
            text("an attribute name", name, MAX_ATTRIBUTE)?;
            if !names.insert(name) {
                return Err(format!("{name} is there twice"));
            }
            emitter.check().map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }
}

impl Emitter {
    pub(crate) fn check(&self) -> Result<(), String> {
        text("the source", &self.source, MAX_TEXT)?;
        if !is_date(&self.date) {
            return Err("the date is not a day written as YYYY-MM-DD".into());
        }
        let points = &self.spectrum;
        if points.len() < 2 {
            return Err("the spectrum has fewer than two points".into());
        }
        if points.len() > MAX_POINTS {
            return Err(format!("the spectrum has more than {MAX_POINTS} points"));
        }
        if points.iter().any(|(w, p)| !w.is_finite() || !p.is_finite()) {
            return Err("the spectrum has a number that is not finite".into());
        }
        if points
            .iter()
            .any(|(w, _)| !(SHORTEST..=LONGEST).contains(w))
        {
            return Err(format!(
                "a wavelength is outside {SHORTEST} to {LONGEST} nm"
            ));
        }
        if points.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err("the wavelengths do not rise".into());
        }
        if points.iter().any(|&(_, p)| p < 0.0) {
            return Err("a power is below zero".into());
        }
        if points.iter().all(|&(_, p)| p == 0.0) {
            return Err("there is no relative output: every power is zero".into());
        }
        Ok(())
    }
}

fn text(what: &str, value: &str, most: usize) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{what} is missing"));
    }
    if value.chars().count() > most {
        return Err(format!("{what} is longer than {most} characters"));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{what} has a control character"));
    }
    Ok(())
}

pub(crate) fn is_date(date: &str) -> bool {
    let shaped = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !shaped {
        return false;
    }
    let number = |from, to| date[from..to].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    (1..=days).contains(&day)
}
