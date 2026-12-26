//! Gel books: named lists of colour filters, each with a number, a name, a
//! transmission curve if one is known, and where it comes from. Read from and
//! written to JSON.
//!
//! A [`Book`] and its filters are always checked and cannot be changed. A
//! filter without a curve can be listed, but there is nothing to match it by.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The revision of the JSON form that is written and read.
pub const REVISION: u32 = 1;
/// The wavelengths that a curve may have, in nm.
pub const SHORTEST: f64 = 360.0;
pub const LONGEST: f64 = 830.0;
pub const MAX_FILTERS: usize = 1000;
/// Enough for every 0.5 nm from the shortest to the longest.
pub const MAX_POINTS: usize = 1000;
/// Characters in the name of a book or a filter, or in a source.
pub const MAX_TEXT: usize = 200;
/// Characters in the number of a filter.
pub const MAX_NUMBER: usize = 20;
/// Saved mixes of one filter, one for each lamp type.
pub const MAX_SAVED: usize = 64;
/// Colour channels in one saved mix.
pub const MAX_CHANNELS: usize = 1024;
/// Of a book as a file, both read and written.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Not `Deserialize`: [`Filter::new`] and [`Book::read`] are the ways in.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Filter {
    number: String,
    name: String,
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    curve: Option<Vec<(f64, f64)>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    saved: Vec<Saved>,
}

/// The colour channels of one lamp type in one mode, as `gel save` kept them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub manufacturer: String,
    pub model: String,
    pub mode: String,
    /// Where the fader of `gel blend` was, from 0 to 100.
    pub fader: f64,
    /// By attribute, also of a cell. For an attribute that the profile lists as
    /// inverted this is the complement of the value, so it is light.
    pub levels: BTreeMap<String, u16>,
}

impl Saved {
    /// Whether this is for that lamp type and mode, without regard to case or
    /// to space around them.
    pub fn is(&self, manufacturer: &str, model: &str, mode: &str) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        same(&self.manufacturer, manufacturer) && same(&self.model, model) && same(&self.mode, mode)
    }

    fn check(&self) -> Result<(), String> {
        text("the manufacturer", &self.manufacturer, MAX_TEXT)?;
        text("the model", &self.model, MAX_TEXT)?;
        text("the mode", &self.mode, MAX_TEXT)?;
        if !(0.0..=100.0).contains(&self.fader) {
            return Err("the fader is outside 0 to 100".into());
        }
        if self.levels.is_empty() || self.levels.len() > MAX_CHANNELS {
            return Err(format!("a saved mix has 1 to {MAX_CHANNELS} channels"));
        }
        self.levels
            .keys()
            .try_for_each(|name| text("the name of a channel", name, MAX_TEXT))
    }
}

/// Not `Deserialize`: [`Book::read`] is the way in, with its checks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Book {
    revision: u32,
    name: String,
    /// One of your own, which `gel save` writes. No other is ever written.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    own: bool,
    filters: Vec<Filter>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Digits count as numbers, so 9 is before 10.
    Number,
    /// From red through green and blue to magenta, by a rough estimate. Then
    /// the filters with no hue, and last those without a curve.
    Hue,
    /// Without regard to case.
    Name,
}

/// The JSON form, before it is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    revision: u32,
    name: String,
    #[serde(default)]
    own: bool,
    filters: Vec<FileFilter>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFilter {
    number: String,
    name: String,
    source: String,
    curve: Option<Vec<(f64, f64)>>,
    #[serde(default)]
    saved: Vec<Saved>,
}

/// Read first, so that a newer file is not refused for what is new in it.
#[derive(Deserialize)]
struct Head {
    revision: u32,
}

impl Filter {
    /// A curve is pairs of wavelength in nm and transmission from 0 to 1, by
    /// rising wavelength.
    pub fn new(
        number: String,
        name: String,
        source: String,
        curve: Option<Vec<(f64, f64)>>,
    ) -> Result<Self, String> {
        text("the number", &number, MAX_NUMBER)?;
        // Else " 10" could stand beside "10".
        if number.trim() != number {
            return Err("the number has space around it".into());
        }
        text("the name", &name, MAX_TEXT)?;
        text("the source", &source, MAX_TEXT)?;
        if let Some(points) = &curve {
            check_curve(points)?;
        }
        Ok(Filter {
            number,
            name,
            source,
            curve,
            saved: Vec::new(),
        })
    }

    /// With these saved mixes, at most one for each lamp type.
    fn with_saved(mut self, saved: Vec<Saved>) -> Result<Self, String> {
        if saved.len() > MAX_SAVED {
            return Err(format!("there are more than {MAX_SAVED} saved mixes"));
        }
        for (i, mix) in saved.iter().enumerate() {
            mix.check()?;
            if saved[..i]
                .iter()
                .any(|m| m.is(&mix.manufacturer, &mix.model, &mix.mode))
            {
                return Err("a lamp type has two saved mixes".into());
            }
        }
        self.saved = saved;
        Ok(self)
    }

    pub fn saved(&self) -> &[Saved] {
        &self.saved
    }

    pub fn number(&self) -> &str {
        &self.number
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn curve(&self) -> Option<&[(f64, f64)]> {
        self.curve.as_deref()
    }

    /// A rough hue in degrees, only to sort by: red is 0, green 120, blue 240.
    /// It takes the averages of the curve in three bands as red, green and
    /// blue, and is no colorimetry. `None` without a curve, or if the three
    /// are about equal.
    fn hue(&self) -> Option<f64> {
        let points = self.curve()?;
        let band = |from: u32| {
            let sum: f64 = (0..20).map(|i| at(points, f64::from(from + 5 * i))).sum();
            sum / 20.0
        };
        let (blue, green, red) = (band(400), band(500), band(600));
        let most = red.max(green).max(blue);
        let spread = most - red.min(green).min(blue);
        if spread < 0.01 {
            return None;
        }
        let sixth = if most == red {
            ((green - blue) / spread).rem_euclid(6.0)
        } else if most == green {
            (blue - red) / spread + 2.0
        } else {
            (red - green) / spread + 4.0
        };
        Some(60.0 * sixth)
    }
}

impl Book {
    /// Refuses a book that is incomplete or too large, with the reason.
    pub fn new(name: String, filters: Vec<Filter>) -> Result<Self, String> {
        Self::build(name, false, filters)
    }

    fn build(name: String, own: bool, filters: Vec<Filter>) -> Result<Self, String> {
        text("the name of the book", &name, MAX_TEXT)?;
        if filters.is_empty() {
            return Err("there are no filters".into());
        }
        if filters.len() > MAX_FILTERS {
            return Err(format!("there are more than {MAX_FILTERS} filters"));
        }
        let mut numbers = BTreeSet::new();
        for filter in &filters {
            if !numbers.insert(filter.number.to_lowercase()) {
                return Err(format!("the number {} is there twice", filter.number));
            }
        }
        if !own && filters.iter().any(|f| !f.saved.is_empty()) {
            return Err("only a book of your own has saved mixes".into());
        }
        let book = Book {
            revision: REVISION,
            name,
            own,
            filters,
        };
        // So that what is written can be read again.
        if book.write().len() > MAX_BYTES {
            return Err(format!("the book is larger than {MAX_BYTES} bytes"));
        }
        Ok(book)
    }

    pub fn read(file: &[u8]) -> Result<Self, String> {
        if file.len() > MAX_BYTES {
            return Err(format!("the file is larger than {MAX_BYTES} bytes"));
        }
        let bad = |e: serde_json::Error| format!("the gel book cannot be read: {e}");
        let Head { revision } = serde_json::from_slice(file).map_err(bad)?;
        if revision != REVISION {
            return Err(format!(
                "the gel book has revision {revision}, only {REVISION} can be read"
            ));
        }
        let read: File = serde_json::from_slice(file).map_err(bad)?;
        debug_assert_eq!(read.revision, revision);
        let filters = read
            .filters
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                Filter::new(f.number, f.name, f.source, f.curve)
                    .and_then(|filter| filter.with_saved(f.saved))
                    .map_err(|e| format!("filter {}: {e}", i + 1))
            })
            .collect::<Result<_, _>>()?;
        Self::build(read.name, read.own, filters)
    }

    /// Whether this is one of your own.
    pub fn own(&self) -> bool {
        self.own
    }

    /// A book of your own, `old` or a new one called `name`, with `mixes` kept
    /// in the filter `number`. In a mix for the same lamp type that is there,
    /// their channels take the place of those of the same name, the others are
    /// kept, as of cells that were not selected, and all go with the new fader.
    /// A filter that is not there is added, without a curve. `called` renames
    /// it.
    pub fn saving(
        old: Option<&Book>,
        name: &str,
        number: &str,
        called: Option<&str>,
        mixes: &[Saved],
    ) -> Result<Self, String> {
        if old.is_some_and(|book| !book.own) {
            return Err(format!(
                "{name} is not one of your own books, so it is not written"
            ));
        }
        let name = old.map_or(name, |book| &book.name).to_string();
        let mut filters = old.map_or_else(Vec::new, |book| book.filters.clone());
        let lower = number.to_lowercase();
        let at = filters
            .iter()
            .position(|f| f.number.to_lowercase() == lower);
        let there = at.map(|i| &filters[i]);
        let mut saved = there.map_or_else(Vec::new, |f| f.saved.clone());
        for new in mixes {
            let same = |old: &Saved| old.is(&new.manufacturer, &new.model, &new.mode);
            match saved.iter().position(same) {
                Some(i) => {
                    let mut levels = std::mem::take(&mut saved[i].levels);
                    levels.extend(new.levels.clone());
                    saved[i] = Saved {
                        levels,
                        ..new.clone()
                    };
                }
                None => saved.push(new.clone()),
            }
        }
        let filter = Filter::new(
            there.map_or(number, |f| &f.number).to_string(),
            called
                .or(there.map(|f| f.name.as_str()))
                .map_or_else(|| format!("saved {number}"), str::to_string),
            there.map_or("saved at the desk", |f| &f.source).to_string(),
            there.and_then(|f| f.curve.clone()),
        )?
        .with_saved(saved)?;
        match at {
            Some(i) => filters[i] = filter,
            None => filters.push(filter),
        }
        Self::build(name, true, filters)
    }

    /// The book of your own that is there, or a new one, with the curve of
    /// this filter. Its saved mixes are kept, and its name if `called` is
    /// `None`; a new filter is then called `or`.
    pub fn importing(
        old: Option<&Book>,
        name: &str,
        number: &str,
        called: Option<&str>,
        or: &str,
        source: &str,
        curve: Vec<(f64, f64)>,
    ) -> Result<Self, String> {
        if old.is_some_and(|book| !book.own) {
            return Err(format!(
                "{name} is not one of your own books, so it is not written"
            ));
        }
        let name = old.map_or(name, |book| &book.name).to_string();
        let mut filters = old.map_or_else(Vec::new, |book| book.filters.clone());
        let lower = number.to_lowercase();
        let at = filters
            .iter()
            .position(|f| f.number.to_lowercase() == lower);
        let there = at.map(|i| &filters[i]);
        let filter = Filter::new(
            there.map_or(number, |f| &f.number).to_string(),
            called
                .or(there.map(|f| f.name.as_str()))
                .unwrap_or(or)
                .to_string(),
            source.to_string(),
            Some(curve),
        )?
        .with_saved(there.map_or_else(Vec::new, |f| f.saved.clone()))?;
        match at {
            Some(i) => filters[i] = filter,
            None => filters.push(filter),
        }
        Self::build(name, true, filters)
    }

    pub fn write(&self) -> String {
        serde_json::to_string(self).expect("text and finite numbers can be written")
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// In the order of the file.
    pub fn filters(&self) -> &[Filter] {
        &self.filters
    }

    /// The filters with `query` in their number or name, without regard to case
    /// or to space around it, in the order of the book. All for an empty query.
    pub fn search(&self, query: &str) -> Vec<&Filter> {
        let query = query.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        self.filters
            .iter()
            .filter(|f| has(&f.number) || has(&f.name))
            .collect()
    }

    /// All filters. Those that are equal in `order` are sorted by number.
    pub fn sorted(&self, order: Order) -> Vec<&Filter> {
        let mut filters: Vec<&Filter> = self.filters.iter().collect();
        filters.sort_by(|a, b| {
            let first = match order {
                Order::Number => Ordering::Equal,
                Order::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                Order::Hue => {
                    // With a hue, then with no hue, then without a curve.
                    let key = |f: &Filter| match f.hue() {
                        Some(hue) => (0, hue),
                        None => (1 + u8::from(f.curve.is_none()), 0.0),
                    };
                    let (a, b) = (key(a), key(b));
                    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
                }
            };
            first.then_with(|| by_number(&a.number, &b.number))
        });
        filters
    }
}

/// The transmission at a wavelength, on straight lines between the points and
/// level beyond the ends. The curve has been checked.
fn at(points: &[(f64, f64)], wavelength: f64) -> f64 {
    let next = points.partition_point(|&(w, _)| w < wavelength);
    if next == 0 {
        return points[0].1;
    }
    let (w0, t0) = points[next - 1];
    match points.get(next) {
        Some(&(w1, t1)) => t0 + (t1 - t0) * (wavelength - w0) / (w1 - w0),
        None => t0,
    }
}

/// Runs of digits are compared by their value, the rest without regard to case.
fn by_number(a: &str, b: &str) -> Ordering {
    fn parts(text: &str) -> Vec<(bool, usize, String)> {
        let mut parts: Vec<(bool, String)> = Vec::new();
        for c in text.to_lowercase().chars() {
            let digit = c.is_ascii_digit();
            match parts.last_mut() {
                Some((same, part)) if *same == digit => part.push(c),
                _ => parts.push((digit, c.into())),
            }
        }
        // Digits come first. A longer number without leading zeros is larger.
        parts
            .into_iter()
            .map(|(digit, part)| {
                if digit {
                    let value = part.trim_start_matches('0').to_string();
                    (false, value.len(), value)
                } else {
                    (true, 0, part)
                }
            })
            .collect()
    }
    parts(a).cmp(&parts(b)).then_with(|| a.cmp(b))
}

fn check_curve(points: &[(f64, f64)]) -> Result<(), String> {
    if points.len() < 2 {
        return Err("the curve has fewer than two points".into());
    }
    if points.len() > MAX_POINTS {
        return Err(format!("the curve has more than {MAX_POINTS} points"));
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
    if points.iter().any(|(_, t)| !(0.0..=1.0).contains(t)) {
        return Err("a transmission is outside 0 to 1".into());
    }
    Ok(())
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
