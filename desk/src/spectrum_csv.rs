//! Curves from CSV: an emitter spectrum for [`crate::spectra`], or a filter
//! transmission for [`crate::gels`].
//!
//! The first line that is not empty is the header, with two columns separated
//! by a comma or a semicolon. Case and space around a column do not matter.
//!
//! ```text
//! wavelength (nm),power                 an emitter spectrum
//! wavelength (nm),power (W/sr/nm)       the same with its unit, which may also
//!                                       be (W/nm) or (relative)
//! wavelength (nm),transmission (0-1)    a filter transmission
//! wavelength (nm),transmission (%)      the same in percent
//! ```
//!
//! With a semicolon the numbers may have a decimal point or a decimal comma,
//! but not both in one file. With a comma they have a decimal point.
//!
//! Nothing is normalised, sorted or thinned. Powers are kept as they are, so
//! that the emitters of one lamp stay on the scale that their files share. A
//! file that cannot be taken whole is refused, with the reason.

use crate::{gels, spectra};

/// The largest file that is read.
pub const MAX_BYTES: usize = 1024 * 1024;
/// The most rows below the header. A curve may hold fewer points than this,
/// see [`spectra::MAX_POINTS`] and [`gels::MAX_POINTS`].
pub const MAX_ROWS: usize = 2000;

/// The unit of a spectrum and its points.
pub type Curve = (Option<spectra::Unit>, Vec<(f64, f64)>);

/// Pairs of wavelength in nm and power, as [`spectra::Emitter::spectrum`].
pub fn read_spectrum(file: &[u8]) -> Result<Vec<(f64, f64)>, String> {
    Ok(read_emitter(file)?.1)
}

/// As [`read_spectrum`], with the unit if the header states one.
pub fn read_emitter(file: &[u8]) -> Result<Curve, String> {
    let table = Table::read(file)?;
    let wrong = || {
        format!(
            "the second column is \"{}\", for a spectrum it must be \"power\", \
             \"power (W/sr/nm)\", \"power (W/nm)\" or \"power (relative)\"",
            short(&table.value)
        )
    };
    let stated = table.value.strip_prefix("power").ok_or_else(wrong)?.trim();
    let unit = match stated {
        "" => None,
        stated => {
            let same = |u: &spectra::Unit| stated == format!("({})", u.word().to_lowercase());
            Some(
                spectra::Unit::ALL
                    .into_iter()
                    .find(same)
                    .ok_or_else(wrong)?,
            )
        }
    };
    let points = table.points(spectra::MAX_POINTS, |_| Ok(()))?;
    // The rules of the lamp data, with stand-ins for all but the spectrum.
    let emitter = spectra::Emitter {
        attribute: "curve".into(),
        source: "CSV".into(),
        date: "2000-01-01".into(),
        quality: spectra::Quality::Estimated,
        spectrum: points.clone(),
    };
    let stand_in = || "CSV".to_string();
    spectra::LampData::new(stand_in(), stand_in(), stand_in(), vec![emitter])
        .map_err(|e| e.trim_start_matches("curve: ").to_string())?;
    Ok((unit, points))
}

/// Pairs of wavelength in nm and transmission from 0 to 1, as
/// [`gels::Filter::new`] takes them.
pub fn read_transmission(file: &[u8]) -> Result<Vec<(f64, f64)>, String> {
    let table = Table::read(file)?;
    let full = match table.value.as_str() {
        "transmission (0-1)" | "transmission (0–1)" => 1.0,
        "transmission (%)" => 100.0,
        other => {
            return Err(format!(
                "the second column is \"{}\", for a filter it must be \
                 \"transmission (0-1)\" or \"transmission (%)\"",
                short(other)
            ))
        }
    };
    let mut points = table.points(gels::MAX_POINTS, |value| {
        if (0.0..=full).contains(&value) {
            Ok(())
        } else {
            Err(format!("the transmission is outside 0 to {full}"))
        }
    })?;
    for point in &mut points {
        point.1 /= full;
    }
    // The rules of the gel books, with stand-ins for all but the curve.
    let stand_in = || "CSV".to_string();
    gels::Filter::new(stand_in(), stand_in(), stand_in(), Some(points.clone()))?;
    Ok(points)
}

/// The file, split at its header.
struct Table<'a> {
    separator: char,
    /// The header of the second column, in lower case.
    value: String,
    /// The rows that are not empty, each with its line number in the file.
    rows: Vec<(usize, &'a str)>,
}

impl<'a> Table<'a> {
    fn read(file: &'a [u8]) -> Result<Self, String> {
        if file.len() > MAX_BYTES {
            return Err(format!("the file is larger than {MAX_BYTES} bytes"));
        }
        let text = std::str::from_utf8(file).map_err(|_| "the file is not UTF-8 text")?;
        // Spreadsheets often begin UTF-8 with a byte order mark.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines = text
            .lines()
            .enumerate()
            .map(|(i, line)| (i + 1, line))
            .filter(|(_, line)| !line.trim().is_empty());
        let (_, header) = lines.next().ok_or("the file is empty")?;
        let separator = if header.contains(';') { ';' } else { ',' };
        let (wavelength, value) = two(header, separator)
            .ok_or("the header does not have two columns, for wavelength and value")?;
        check_wavelength(&wavelength.to_lowercase())?;
        let rows: Vec<_> = lines.collect();
        if rows.len() > MAX_ROWS {
            return Err(format!("the file has more than {MAX_ROWS} rows"));
        }
        Ok(Table {
            separator,
            value: value.to_lowercase(),
            rows,
        })
    }

    /// All rows as numbers. `check` sees each value as it is in the file.
    fn points(
        &self,
        most: usize,
        check: impl Fn(f64) -> Result<(), String>,
    ) -> Result<Vec<(f64, f64)>, String> {
        if self.rows.len() > most {
            return Err(format!(
                "the file has {} rows, a curve can have at most {most} points. \
                 Nothing is left out for you: export it with a wider step",
                self.rows.len()
            ));
        }
        let (mut point, mut comma) = (false, false);
        let mut points = Vec::with_capacity(self.rows.len());
        for &(line, row) in &self.rows {
            let bad = |why: String| format!("line {line}: {why}");
            let (w, v) =
                two(row, self.separator).ok_or_else(|| bad("there are not two columns".into()))?;
            let mut number = |field: &str| {
                point |= field.contains('.');
                comma |= field.contains(',');
                field
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| bad(format!("\"{}\" is not a number", short(field))))
            };
            let pair = (number(w)?, number(v)?);
            // One of them may be there to group thousands.
            if point && comma {
                return Err(bad("both decimal points and commas are used".into()));
            }
            check(pair.1).map_err(bad)?;
            points.push(pair);
        }
        Ok(points)
    }
}

/// The two fields of a line, without space or quotes around them.
fn two(line: &str, separator: char) -> Option<(&str, &str)> {
    let (first, second) = line.split_once(separator)?;
    if second.contains(separator) {
        return None;
    }
    Some((unquoted(first), unquoted(second)))
}

fn unquoted(field: &str) -> &str {
    let field = field.trim();
    field
        .strip_prefix('"')
        .and_then(|f| f.strip_suffix('"'))
        .map_or(field, str::trim)
}

/// The header of the first column, in lower case.
fn check_wavelength(header: &str) -> Result<(), String> {
    let rest = header
        .strip_prefix("wavelength")
        .ok_or("the first column must be \"wavelength (nm)\"")?
        .trim();
    match rest {
        "(nm)" => Ok(()),
        "" => Err("the unit of the wavelength is missing, write \"wavelength (nm)\"".into()),
        unit => Err(format!(
            "the unit of the wavelength \"{}\" is unknown, only \"(nm)\" can be read",
            short(unit)
        )),
    }
}

/// So that a refusal stays short, whatever the file holds.
fn short(text: &str) -> String {
    text.chars().take(20).collect()
}
