//! Fixtures with several cells, such as LED bars.
//!
//! The attributes of cell 3 are called `cyan.3`, `dimmer.3` and so on, and are
//! values of the fixture like all others: `dimmer.3.speed` is the speed of an
//! effect on one. Cues, fades and effects need no knowledge of cells. The editor
//! uses it to let `cyan` mean all cells of a unit.

use crate::effects;

/// `cyan.3` is `cyan` of cell 3.
pub fn split(name: &str) -> Option<(&str, u64)> {
    let (attribute, cell) = name.rsplit_once('.')?;
    let digits = cell.bytes().all(|b| b.is_ascii_digit()) && !cell.starts_with('0');
    let cell = cell.parse().ok().filter(|_| digits)?;
    (!attribute.is_empty()).then_some((attribute, cell))
}

/// The name without its cell, also for values of effects.
pub fn plain(name: &str) -> (String, Option<u64>) {
    if let Some((attribute, cell)) = split(name) {
        return (attribute.to_string(), Some(cell));
    }
    if let Some((attribute, param)) = effects::split(name) {
        if let Some((attribute, cell)) = split(attribute) {
            return (param.of(attribute), Some(cell));
        }
    }
    (name.to_string(), None)
}

/// The name in this cell, or the same name without one.
pub fn of(name: &str, cell: Option<u64>) -> String {
    match (cell, effects::split(name)) {
        (None, _) => name.to_string(),
        (Some(c), None) => format!("{name}.{c}"),
        (Some(c), Some((attribute, param))) => param.of(&format!("{attribute}.{c}")),
    }
}

/// The id that selections and groups use for a cell.
pub fn id(unit: &str, cell: Option<u64>) -> String {
    match cell {
        None => unit.to_string(),
        Some(c) => format!("{unit}#{c}"),
    }
}

/// The unit and cell of an id that is not a unit itself.
pub fn from_id(id: &str) -> Option<(&str, u64)> {
    let (unit, cell) = id.rsplit_once('#')?;
    Some((unit, cell.parse().ok()?))
}
