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
use crate::show::Show;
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

/// A label and stable identity for an authored link, not a second value
/// resolver. The compiled value still comes from CueList. Follow indirect
/// palette links using the particular fixture/attribute key.
pub fn source(show: &Show, key: &Key, id: &str) -> Value {
    fn at(show: &Show, key: &Key, id: &str, depth: u8) -> Value {
        if depth == 0 {
            return json!({"kind": "unknown", "id": id, "label": "Unknown link"});
        }
        if let Some(p) = show.presets.get(id) {
            let linked = show
                .palette_links
                .get(id)
                .and_then(|u| u.get(&key.0))
                .and_then(|a| a.get(&key.1))
                .map(|p| at(show, key, p, depth - 1));
            return json!({
                "kind": "preset", "id": id, "number": p.about.exact().to_string(),
                "label": format!("Preset {} {}", p.about.exact(), p.about.name),
                "linked": linked,
            });
        }
        if let Some((family, _, p)) = show.palettes.iter().find(|(_, k, _)| k.as_str() == id) {
            return json!({
                "kind": "palette", "id": id, "family": family.word(),
                "number": p.about.exact().to_string(),
                "label": format!("{} palette {} {}", family.word(), p.about.exact(), p.about.name),
            });
        }
        if let Some(rule) = show.group_recipes.rules.get(id) {
            let group = show.groups.get(&rule.group);
            let linked = match &rule.value {
                crate::recipes::Value::Linked(p) => Some(at(show, key, p, depth - 1)),
                _ => None,
            };
            return json!({
                "kind": "group", "id": rule.group, "recipe": id,
                "label": group.map_or_else(|| "Missing group".into(), |g|
                    format!("Group {} {} (reference)", g.about.exact(), g.about.name)),
                "intent": rule.value, "linked": linked,
            });
        }
        json!({"kind": "unknown", "id": id, "label": "Unknown link"})
    }
    at(show, key, id, 4)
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
        let sources = keys.iter().enumerate().filter_map(|(i, key)| {
            let id = cues.link_in(cue, key)?;
            Some(json!([i, source(show, key, &id)]))
        });
        Some(json!({
            "id": cue,
            "number": cues.number(cue).ok()?,
            "name": cues.name(cue).ok()?,
            "block": cues.is_block(cue).ok()?,
            "set": set.collect::<Vec<_>>(),
            "sources": sources.collect::<Vec<_>>(),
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
        json!({ "number": number, "id": cells::id(&t.unit, t.cell), "physical": real.map(physical) })
    };
    Ok(json!({
        "units": columns.iter().map(unit).collect::<Vec<_>>(),
        "more": more,
        "also": besides(cues),
        "only_shown": part.is_some(),
        "cues": cues.order().iter().filter_map(row).collect::<Vec<_>>(),
    }))
}

/// Matrix columns are bounded and paged, but every cue is visited. A page is
/// an explicit edit boundary. Logical group columns are inspection only:
/// their recipe intent is not a resolved fixture level.
#[derive(Clone, Debug)]
enum Column {
    Fixture(String, Target, String, String),
    Group(String, String),
}

pub fn matrix(
    editor: &Editor,
    list: u64,
    scope: &str,
    selector: &str,
    kind: &str,
    page: usize,
) -> Result<Value, String> {
    use lumora_engine::{cues::group_of, profile::DIMMER, rig};
    use std::collections::BTreeMap;
    let show = editor.show();
    let cues = &show.lists.get(&list).ok_or("the list is gone")?.cues;
    let recipes = &show.group_recipes;
    let order = cues.order();
    let selection: BTreeSet<&str> = editor.selection().iter().map(String::as_str).collect();
    let selected = match scope {
        "selected" => true,
        "auto" => !selection.is_empty(),
        "list" | "all" => false,
        _ => return Err("unknown fixture scope".into()),
    };
    if !matches!(kind, "fixtures" | "groups" | "both") {
        return Err("unknown tracking column kind".into());
    }
    let family = selector.strip_prefix("family-");
    if family.is_some_and(|f| !matches!(f, "all" | "dimmer" | "position" | "colour" | "beam")) {
        return Err("unknown attribute family".into());
    }
    let wanted = |name: &str| match family {
        Some(f) => f == "all" || group_of(effects::split(name).map_or(name, |(a, _)| a)) == f,
        None => selector == name,
    };
    let includes = |unit: &str, cell: Option<u64>| {
        !selected || selection.contains(unit) || selection.contains(cells::id(unit, cell).as_str())
    };
    let mut keys = BTreeSet::<Key>::new();
    let mut names: BTreeSet<String> = editor.attributes().iter().cloned().collect();
    let mut group_targets = BTreeSet::<(String, String)>::new();
    for cue in &order {
        for (unit, name) in cues.changes(cue).map_err(|e| e.to_string())?.keys() {
            let (plain, cell) = cells::plain(name);
            names.insert(plain.clone());
            if wanted(&plain) && includes(unit, cell) {
                keys.insert((unit.clone(), name.clone()));
            }
        }
        let data = recipes.cue_data(list, cue);
        for id in data
            .ids
            .iter()
            .chain(data.shields.keys())
            .chain(data.shields.values().filter_map(|s| s.restore.as_ref()))
        {
            if let Some(rule) = recipes.rules.get(id) {
                names.insert(rule.attribute.clone());
                if wanted(&rule.attribute) {
                    let included = !selected
                        || show.groups.get(&rule.group).is_some_and(|g| {
                            g.holds.iter().any(|id| {
                                let (unit, cell) = cells::from_id(id)
                                    .map_or((id.as_str(), None), |(u, c)| (u, Some(c)));
                                includes(unit, cell)
                                    || (cell.is_none()
                                        && editor
                                            .cells(unit)
                                            .iter()
                                            .any(|&c| includes(unit, Some(c))))
                            })
                        });
                    if included {
                        group_targets.insert((rule.group.clone(), rule.attribute.clone()));
                    }
                }
            }
        }
    }
    if kind != "groups" && (selected || scope == "all") {
        for unit in editor.units().values() {
            let Some(profile) = editor.profile(unit) else {
                continue;
            };
            for name in names.iter().filter(|n| wanted(n)) {
                let whole = rig::takes(profile, name);
                // A fixture-level attribute is not repeated on its cells.
                for cell in
                    std::iter::once(None).chain(editor.cells(unit).iter().copied().map(Some))
                {
                    if !includes(unit, cell) || (cell.is_some() && whole) {
                        continue;
                    }
                    let actual = cells::of(name, cell);
                    if rig::takes(profile, &actual) {
                        keys.insert((unit.clone(), actual));
                    }
                }
            }
        }
    }
    // The dimmer of a cell is not that of its lamp. It has no column of its
    // own above, unless the list sets it, so also give it one where the
    // programmer of the one who reads has another level than for the lamp.
    if let Some(hand) = editor.hands().0.get(&editor.hand()) {
        if kind != "groups" && wanted(DIMMER) {
            for (key @ (unit, name), entry) in hand.values.iter() {
                let (plain, cell) = cells::plain(name);
                let lamp = (unit.clone(), DIMMER.to_string());
                let listed = selected
                    || scope == "all"
                    || keys
                        .range((unit.clone(), String::new())..)
                        .next()
                        .is_some_and(|k| k.0 == *unit);
                if plain == DIMMER
                    && cell.is_some()
                    && listed
                    && includes(unit, cell)
                    && editor.profile(unit).is_some_and(|p| rig::takes(p, name))
                    && hand.values.get(&lamp).map(|e| e.value) != Some(entry.value)
                {
                    keys.insert(key.clone());
                }
            }
        }
    }
    let numbers: BTreeMap<_, _> = editor
        .units()
        .iter()
        .map(|(n, id)| (id.as_str(), *n))
        .collect();
    let mut fixtures: Vec<_> = keys
        .into_iter()
        .filter_map(|(unit, actual)| {
            let n = *numbers.get(unit.as_str())?;
            let (attribute, cell) = cells::plain(&actual);
            let called = cell.map_or_else(|| n.to_string(), |c| format!("{n}.{c}"));
            let kind = editor.patch().get(&n)?.kind.clone();
            Some((
                (n, cell, attribute.clone()),
                Column::Fixture(called, Target { unit, cell }, attribute, kind),
            ))
        })
        .collect();
    fixtures.sort_by(|a, b| a.0.cmp(&b.0));
    let mut groups: Vec<_> = group_targets
        .into_iter()
        .filter_map(|(id, attribute)| {
            let g = show.groups.get(&id)?;
            Some((
                (g.about.number, attribute.clone()),
                Column::Group(id, attribute),
            ))
        })
        .collect();
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    let mut columns = Vec::new();
    if kind != "fixtures" {
        columns.extend(groups.into_iter().map(|(_, c)| c));
    }
    if kind != "groups" {
        columns.extend(fixtures.into_iter().map(|(_, c)| c));
    }
    let total = columns.len();
    let start = page.checked_mul(MOST).ok_or("page too large")?;
    let columns: Vec<_> = columns.into_iter().skip(start).take(MOST).collect();
    let mut fixture_keys = BTreeMap::new();
    let mut group_keys = BTreeMap::new();
    let units: Vec<_> = columns
        .iter()
        .enumerate()
        .map(|(i, col)| match col {
            Column::Fixture(number, t, attribute, kind) => {
                fixture_keys.insert(t.key(attribute), i);
                let part = effects::split(attribute);
                let measured = match part {
                    Some((of, p)) if p == Param::Offset || p.is_goal() => of,
                    _ => attribute,
                };
                let physical = editor
                    .profile(&t.unit)
                    .and_then(|p| p.physical(&t.name(measured)))
                    .map(physical);
                json!({"kind":"fixture","number":number,"id":cells::id(&t.unit,t.cell),
                "attribute":attribute,"type":kind,"physical":physical,"editable":part.is_none()})
            }
            Column::Group(id, attribute) => {
                group_keys.insert((id.clone(), attribute.clone()), i);
                let g = &show.groups.get(id).expect("known group").about;
                json!({"kind":"group","number":g.number.to_string(),"id":id,"name":g.name,
                "attribute":attribute,"editable":false})
            }
        })
        .collect();
    let mut logical = BTreeMap::<String, Vec<(usize, Option<String>)>>::new();
    let mut previous = BTreeMap::<usize, String>::new();
    if !group_keys.is_empty() {
        recipes.visit_active(
            list,
            &order,
            |cue| cues.is_block(cue).unwrap_or(false),
            |cue, active| {
                let data = recipes.cue_data(list, cue);
                let mut now = BTreeMap::new();
                for id in active {
                    if let Some(r) = recipes.rules.get(id) {
                        if let Some(&i) = group_keys.get(&(r.group.clone(), r.attribute.clone())) {
                            now.insert(i, id.clone());
                        }
                    }
                }
                let mut touched = BTreeSet::new();
                for id in data.ids.iter().chain(data.shields.keys()) {
                    if let Some(r) = recipes.rules.get(id) {
                        if let Some(&i) = group_keys.get(&(r.group.clone(), r.attribute.clone())) {
                            touched.insert(i);
                        }
                    }
                }
                let block = cues.is_block(cue).unwrap_or(false);
                let mut entries = Vec::new();
                for (&i, id) in &now {
                    if block || touched.contains(&i) || previous.get(&i) != Some(id) {
                        entries.push((i, Some(id.clone())));
                    }
                }
                for i in previous
                    .keys()
                    .chain(touched.iter())
                    .copied()
                    .collect::<BTreeSet<_>>()
                {
                    if !now.contains_key(&i) && (!block || touched.contains(&i)) {
                        entries.push((i, None));
                    }
                }
                logical.insert(cue.into(), entries);
                previous = now;
            },
        );
    }
    let rows = order
        .iter()
        .filter_map(|cue| {
            let changes = cues.changes(cue).ok()?;
            let mut set = Vec::new();
            let mut sources = Vec::new();
            for (key, value) in changes {
                let Some(&i) = fixture_keys.get(key) else {
                    continue;
                };
                let link = cues.link_in(cue, key);
                let preset = link
                    .as_ref()
                    .and_then(|id| show.presets.get(id))
                    .map(|p| &p.about.name);
                set.push(json!([i, value, preset]));
                if let Some(id) = link {
                    sources.push(json!([i, source(show, key, &id)]));
                }
            }
            for (i, id) in logical.remove(cue).unwrap_or_default() {
                let rule = id.as_ref().and_then(|id| recipes.rules.get(id));
                set.push(json!([i, rule.map(|r| &r.value), null]));
                if let (Some(id), Some(rule)) = (id, rule) {
                    sources.push(json!([
                        i,
                        source(show, &(String::new(), rule.attribute.clone()), &id)
                    ]));
                }
            }
            let timing = cues.timing(cue).ok().flatten().map(
                |t| json!({"fade_in_us":t.up_us,"fade_out_us":t.down_us,"delay_us":t.delay_us}),
            );
            Some(
                json!({"id":cue,"number":cues.number(cue).ok()?,"name":cues.name(cue).ok()?,
            "block":cues.is_block(cue).ok()?,"set":set,"sources":sources,"timing":timing}),
            )
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"units":units,"cues":rows,"also":names.into_iter().filter(|n| effects::split(n).is_some()).collect::<Vec<_>>(),
        "total":total,"page":page,"page_size":MOST,"more":total.saturating_sub(start.saturating_add(MOST))}),
    )
}
