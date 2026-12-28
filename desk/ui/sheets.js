"use strict";
// Shared sheet display model. No commands, network or mutations of show data.
// Track over the entire cue list, even if some rows are filtered out.
function trackedRows(sheet) {
  let now = sheet.units.map(() => null);
  return sheet.cues.map(c => {
    now = now.map(v => v && v[0] !== null && !c.block ? [v[0], false, v[2], v[3]] : null);
    const sources = new Map(c.sources ?? []);
    for (const [i, v, preset] of c.set) now[i] = [v, true, preset, sources.get(i) ?? null];
    return now;
  });
}

// Compare effective values, not the fact that a cue happens to store a value.
// An explicit release of an already unowned attribute does not change it.
function visibleTrackRows(sheet, states, mode, sources) {
  const identity = v => {
    if (!v || v[0] === null) return null;
    return sources ? [v[0], v[3] ?? v[2]] : v[0];
  };
  return sheet.cues.flatMap((c, r) => {
    if (mode === "stored") return c.set.length || c.block ? [r] : [];
    if (mode === "changes") {
      const previous = states[r - 1] ?? [];
      return states[r].some((v, i) => JSON.stringify(identity(v)) !== JSON.stringify(identity(previous[i]))) ? [r] : [];
    }
    return [r];
  });
}

// A compact row's keys are exact strings, not decimal numbers: cells 1.1 and
// 1.10 are different. Only consecutive *whole fixture* IDs become ranges.
function fixtureRange(numbers) {
  const result = [];
  let start, end;
  const flush = () => {
    if (start !== undefined) result.push(start === end ? start : `${start} Thru ${end}`);
    start = end = undefined;
  };
  for (const n of numbers.map(String)) {
    if (!/^\d+$/.test(n)) { flush(); result.push(n); continue; }
    if (end !== undefined && BigInt(n) === BigInt(end) + 1n) end = n;
    else { flush(); start = end = n; }
  }
  flush();
  return result.join(" + ");
}

// Compare only the displayed cells plus an explicit compatibility key (type/
// physical unit if required); keep first appearance and original row ordering.
function compactFixtures(rows, key) {
  const groups = new Map();
  for (const r of rows) {
    const k = JSON.stringify(key(r));
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(r);
  }
  return [...groups.values()].map(members => ({
    row: members[0], members,
    label: fixtureRange(members.map(r => r.number)),
  }));
}
function sheetSourceText(s) {
  return s ? [s.label, sheetSourceText(s.linked)].filter(Boolean).join(" → ") : "";
}

if (typeof module !== "undefined" && module.exports)
  module.exports = { trackedRows, visibleTrackRows, fixtureRange, compactFixtures, sheetSourceText };

// A sheet is a read-only view. A selection action uses the exact printed
// fixture numbers, never silently stores cue data.
function sheetToggle(label, checked = false) {
  const input = make("input");
  input.type = "checkbox"; input.checked = checked;
  input.ariaLabel = label;
  const e = make("label", "row");
  e.append(input, label);
  return { input, e };
}
function sheetSelect(label, choices) {
  const e = make("select");
  e.ariaLabel = label;
  e.append(...choices.map(([value, name]) => new Option(name, value)));
  return e;
}
// Discard responses from an earlier show, programmer or selection. Limit
// polling separately from the other views, since source inspection costs more.
function sheetPoll(path, context, render, period = 750) {
  let key = "", busy = false, since = -Infinity, answer = null, shown = "";
  const draw = () => {
    const next = JSON.stringify([path(), context()]);
    if (next !== key) { key = next; answer = null; shown = ""; since = -Infinity; render(null); }
    if (!busy && performance.now() - since >= period) {
      busy = true; since = performance.now();
      const request = key;
      fetch(path()).then(r => r.json()).then(data => {
        if (key === request && JSON.stringify([path(), context()]) === request) {
          answer = data;
          draw();
        }
      }).catch(() => {}).finally(() => { busy = false; });
    }
    const display = JSON.stringify([answer, showing]);
    if (answer && shown !== display) { shown = display; render(answer); }
  };
  return draw;
}
function fixtureSheet(body) {
  const scope = sheetSelect("Fixture scope", [["all", "All fixtures"], ["selected", "Selected fixtures"]]);
  const family = sheetSelect("Attribute family", [["all", "All attributes"], ["dimmer", "Intensity"], ["position", "Position"], ["colour", "Color"], ["beam", "Beam"]]);
  const compact = sheetToggle("Compact", true), sources = sheetToggle("Sources");
  const controls = make("div", "row");
  controls.append(scope, family, compact.e, sources.e);
  const info = make("small");
  const scroll = make("div", "scroll fixture-sheet-grid");
  const table = make("table");
  scroll.append(table);
  const box = make("div", "fixture-sheets");
  box.append(controls, info, scroll);
  body.append(box);
  const expanded = new Set();
  let current = null, signature = "";
  const describe = cell => {
    if (!cell) return ["–", "", ""];
    const value = valueText(cell.value, cell.physical);
    const hand = cell.programmer == null ? "" : `P: ${valueText(cell.programmer, cell.physical)}`;
    const src = sources.input.checked ? [
      ...(cell.sources ?? []).map(s => s.text),
      ...(cell.then ?? []),
      sheetSourceText(cell.programmer_source),
    ].filter(Boolean).join(" · ") : "";
    return [value, hand, src];
  };
  const render = data => {
    current = data;
    const cols = data?.attributes?.filter(a => family.value === "all" || a.family === family.value) ?? [];
    const key = r => [r.type, cols.map(a => describe(r.values[a.name]))];
    const groups = compact.input.checked ? compactFixtures(data?.rows ?? [], key) :
      (data?.rows ?? []).map(row => ({row, members: [row], label: row.number}));
    const view = JSON.stringify([cols, groups.map(g => [g.label, g.members.map(r => [r.id, r.selected]), key(g.row)]), [...expanded], data?.more, data?.programmer, data?.error]);
    if (signature === view) return;
    signature = view;
    setText(info, data?.error ?? (data ? `Programmer ${data.programmer} · ${data.rows.length} rows · ${groups.length} shown${data.more ? ` · ${data.more} more rows not loaded` : ""}` : "Loading fixtures…"));
    const focused = document.activeElement?.dataset?.sheetKey;
    const head = make("thead"), hr = make("tr");
    hr.append(make("th", "", "Fixture"), make("th", "", "Type"), ...cols.map(a => make("th", "", title(a.name))));
    head.append(hr);
    const rows = make("tbody");
    const line = (r, members, label, expansion = null) => {
      const tr = make("tr");
      const td = make("td", "fixture-name");
      const id = JSON.stringify(members.map(r => r.id));
      const select = button(label, () => {
        const numbers = members.map(r => r.number);
        if (numbers.length) run(`Fixture ${numbers.join(" ")}`);
      });
      select.dataset.sheetKey = "select" + id;
      select.title = `Select fixtures ${label}`;
      select.setAttribute("aria-pressed", String(members.every(m => m.selected)));
      if (expansion !== null) {
        const toggle = button(expansion ? "−" : "+", () => {
          if (expanded.has(id)) expanded.delete(id); else expanded.add(id);
          render(current);
        });
        toggle.dataset.sheetKey = "expand" + id;
        toggle.ariaLabel = `${expansion ? "Collapse" : "Expand"} ${label}`;
        toggle.setAttribute("aria-expanded", String(expansion));
        td.append(toggle);
      }
      td.append(select);
      tr.append(td, make("td", "", r.type));
      for (const a of cols) {
        const [v, hand, source] = describe(r.values[a.name]);
        const cell = make("td", "fixture-value", v);
        if (hand) cell.append(make("small", "fixture-hand", hand));
        if (source) { cell.append(make("small", "sheet-source", source)); cell.title = source; }
        tr.append(cell);
      }
      return tr;
    };
    for (const g of groups) {
      const id = JSON.stringify(g.members.map(r => r.id));
      const open = expanded.has(id);
      rows.append(line(g.row, g.members, g.label, g.members.length > 1 ? open : null));
      if (open && g.members.length > 1) for (const row of g.members) rows.append(line(row, [row], row.number));
    }
    table.replaceChildren(head, rows);
    if (focused) [...rows.querySelectorAll("button")].find(b => b.dataset.sheetKey === focused)?.focus({preventScroll:true});
  };
  const draw = sheetPoll(() => `sheet/fixtures/${scope.value}/${sources.input.checked ? "sources" : "values"}`,
    () => [state.opened, state.programmers.find(p => p.chosen)?.number, state.selection], render);
  for (const input of [scope, sources.input]) input.addEventListener("change", draw);
  for (const input of [family, compact.input]) input.addEventListener("change", () => render(current));
  return { draw };
}
function groupIntent(r) {
  const v = r.intent;
  if (typeof v === "string") return v.replaceAll("_", " ");
  if (v.constant !== undefined) return r.attribute.includes(".") ? String(v.constant) : valueText(v.constant, null);
  if (v.fan) return `${valueText(v.fan.first, null)} → ${valueText(v.fan.last, null)}`;
  if (v.linked) return sheetSourceText(r.source?.linked) || "Linked value";
  if (v.spread !== undefined) return `Spread ${v.spread / 1000}%`;
  if (v.spatial_spread) return `Spatial spread ${v.spatial_spread.spread / 1000}%`;
  return JSON.stringify(v);
}
function groupSheet(body, o) {
  const scope = sheetSelect("Group recipe scope", [["all","Programmer and cues"],["hand","Programmer"],["cues","Stored cues"]]);
  const info = make("small");
  const scroll = make("div", "scroll fixture-sheet-grid");
  const table = make("table"); scroll.append(table);
  const box = make("div", "fixture-sheets"); box.append(scope, info, scroll); body.append(box);
  let current = null, signature = "";
  const render = data => {
    current = data;
    const rows = (data?.rows ?? []).filter(r => scope.value === "all" || (scope.value === "hand") === (r.cue === null));
    const key = JSON.stringify([rows, data?.more, data?.programmer, data?.error, showing]);
    if (key === signature) return;
    signature = key;
    setText(info, data?.error ?? (data ? `Programmer ${data.programmer} · ${rows.length} authored rules${data.more ? ` · ${data.more} more rules not loaded` : ""}` : "Loading group references…"));
    const head = make("thead"), hr = make("tr");
    hr.append(...["Where","Group","Members","Attribute","Intent"].map(n => make("th","",n))); head.append(hr);
    const list = make("tbody");
    for (const r of rows) {
      const tr = make("tr");
      const group = make("td");
      group.append(button(`Group ${r.group} ${r.name}`, () => run(`Group ${r.group} Reference`)));
      const members = fixtureRange(r.members);
      const member = make("td", "", members || "No members");
      member.title = members;
      tr.append(make("td", "", r.cue === null ? "Programmer" : `Cue ${r.cue}${r.shield ? " · shield" : ""}`), group, member,
        make("td", "", title(r.attribute)), make("td", "", groupIntent(r)));
      list.append(tr);
    }
    table.replaceChildren(head, list);
  };
  scope.addEventListener("change", () => render(current));
  return { draw: sheetPoll(() => `sheet/groups/${theList(o).id}`, () => [state.opened, state.programmers.find(p => p.chosen)?.number], render) };
}
