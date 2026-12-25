//! The track sheet: what each cue of a list sets for one attribute. What goes on
//! from the cues before is left to the page, so that a long list stays small.
//! Offsets and the values of effects can be seen in the same way, see
//! [`effects::split`].

use std::collections::BTreeSet;

use lumora_engine::cells;
use lumora_engine::cues::{CueList, Key};
use lumora_engine::effects::{self, Param};
use serde_json::{json, Value};

use crate::editor::{Editor, Target};
use crate::why::physical;

/// More would not be read, and make the page slow.
pub const MOST: usize = 200;

/// Units in the order of their numbers. Those that are selected, or without any
/// those that the list sets.
fn columns(editor: &Editor, cues: &CueList, attribute: &str) -> Vec<(String, Target)> {
    let selection: BTreeSet<&String> = editor.selection().iter().collect();
    let mut all: BTreeSet<Target> = editor.having(attribute, false).into_iter().collect();
    for id in cues.order() {
        let Ok(changes) = cues.changes(&id) else {
            continue;
        };
        for (unit, name) in changes.keys() {
            let (plain, cell) = cells::plain(name);
            // Also the cells of a unit that is selected.
            if plain == attribute && (selection.is_empty() || selection.contains(unit)) {
                let unit = unit.clone();
                all.insert(Target { unit, cell });
            }
        }
    }
    let mut found: Vec<((u64, Option<u64>), Target)> = Vec::new();
    for (number, unit) in editor.units() {
        let first = Target {
            unit: unit.clone(),
            cell: None,
        };
        let own = all.range(first..).take_while(|t| t.unit == *unit);
        found.extend(own.map(|t| ((*number, t.cell), t.clone())));
    }
    let name = |((number, cell), t): ((u64, Option<u64>), Target)| match cell {
        None => (number.to_string(), t),
        Some(cell) => (format!("{number}.{cell}"), t),
    };
    found.into_iter().map(name).collect()
}

/// The offsets and effect values that the list sets, such as `dimmer.amount`.
/// Those of cells are under the same name.
fn besides(cues: &CueList) -> BTreeSet<String> {
    let changes = cues
        .order()
        .into_iter()
        .filter_map(|id| cues.changes(&id).ok());
    let names = changes.flat_map(|c| {
        let names = c.keys().map(|(_, name)| cells::plain(name).0);
        names.collect::<Vec<_>>()
    });
    names.filter(|n| effects::split(n).is_some()).collect()
}

pub fn view(editor: &Editor, list: u64, attribute: &str) -> Result<Value, String> {
    let show = editor.show();
    let cues = &show.lists.get(&list).ok_or("the list is gone")?.cues;
    let mut columns = columns(editor, cues, attribute);
    let more = columns.len().saturating_sub(MOST);
    columns.truncate(MOST);
    let keys: Vec<Key> = columns.iter().map(|(_, t)| t.key(attribute)).collect();
    let preset = |cue: &str, key: &Key| {
        let id = cues.link_in(cue, key)?;
        Some(show.presets.get(&id)?.about.name.clone())
    };
    let row = |cue: &String| -> Option<Value> {
        let changes = cues.changes(cue).ok()?;
        let set = keys.iter().enumerate().filter_map(|(i, key)| {
            let value = changes.get(key)?;
            Some(json!([i, value, preset(cue, key)]))
        });
        Some(json!({
            "id": cue,
            "number": cues.number(cue).ok()?,
            "name": cues.name(cue).ok()?,
            "block": cues.is_block(cue).ok()?,
            "set": set.collect::<Vec<_>>(),
        }))
    };
    let part = effects::split(attribute);
    // An offset and where an effect goes are in the same terms as the attribute.
    let measured = match part {
        Some((of, p)) if p == Param::Offset || p.is_goal() => of,
        _ => attribute,
    };
    let unit = |(number, t): &(String, Target)| {
        let real = editor.profile(&t.unit);
        let real = real.and_then(|p| p.physical(&t.name(measured)));
        json!({ "number": number, "physical": real.map(physical) })
    };
    Ok(json!({
        "units": columns.iter().map(unit).collect::<Vec<_>>(),
        "more": more,
        "also": besides(cues),
        "only_shown": part.is_some(),
        "cues": cues.order().iter().filter_map(row).collect::<Vec<_>>(),
    }))
}
