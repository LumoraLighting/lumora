"use strict";

const featureNames = { dimmer: "Dimmer", position: "Position", colour: "Colour", beam: "Beam" };
// The `status` of a value, the most telling first.
const featureStates = { hand: "By hand", up: "Up", down: "Down", unchanged: "Unchanged" };
const featureMarks = { hand: "•", up: "↑", down: "↓", unchanged: "=" };

function featureTable(body) {
  const box = make("div", "features-table");
  const tools = make("div", "feature-tools");
  const viewport = make("div", "feature-scroll");
  const table = make("table"), head = make("thead"), rows = make("tbody");
  table.ariaLabel = "Fixtures";
  table.append(head, rows);
  viewport.append(table);
  const note = make("span", "none", "Reading fixtures…");
  note.role = "status";
  box.append(tools, note, viewport);
  body.append(box);
  let scope = "All", grouped = true, detailed = false, data;
  let visible = [], anchor = null, drag = null, context = "", lastHeader = "";
  const expanded = new Set(), cache = new Map(), filters = new Map();
  for (const name of ["All", "On", "Selected", "Group equal", "Presets", "Values"]) {
    const b = button(name, () => {
      if (name === "Group equal") grouped = !grouped;
      else if (name === "Values" || name === "Presets") detailed = name === "Values";
      else scope = name;
      anchor = null;
      render();
    });
    tools.append(b);
    filters.set(name, b);
  }
  for (const [status, text] of Object.entries(featureStates)) tools.append(make("span", "feature-" + status, featureMarks[status] + " " + text));

  const keyOf = members => JSON.stringify(members.map(r => r.id));
  const namesKey = ids => JSON.stringify([...ids].sort());
  const nameOf = source => source && [source.number, source.name].filter(Boolean).join(" ");
  // What one fixture has in each column.
  function cellsFor(row, columns) {
    return columns.map(([family, attr], i) => {
      const group = row.features[family];
      const values = group?.values;
      if (!values || (attr && !values[attr])) return null;
      const entries = attr ? [[attr, values[attr]]] : Object.entries(values);
      // The square is in the first column of the colour.
      const colour = columns[i - 1]?.[0] !== family && group.colour;
      return {family, colour, source: !attr && group.source || null, entries: entries.map(([name, v]) => {
        const label = family === "colour" ? ({cyan:"C", magenta:"M", yellow:"Y"})[name] : null;
        const prefix = attr || family === "position" || family === "dimmer" ? "" : label || title(name) + " ";
        // Another speed or shape of an effect changes a value and leaves its level.
        const words = v.status === "down" && name === "dimmer" ? "Dimmer down"
          : v.status === "unchanged" && v.changed ? "Unchanged level, changed by the cue" : featureStates[v.status];
        return {name, prefix, status: v.status, words, source: v.source, text: valueText(v.value, v.physical),
          at: showing === "real" && v.physical ? realOf(v.physical, v.value) : v.value};
      })};
    });
  }

  // Fixtures show the same if they are of one preset, though the values of it
  // may differ, as pan and tilt do, or else if they have the same values.
  const sameAs = cells => cells.map(c => c && [c.source?.id, c.colour,
    c.entries.map(e => [e.name, e.status, e.words, c.source ? null : e.prefix + e.text])]);

  // The cells of a row for these fixtures: from the lowest to the highest.
  const merged = views => views[0].map((first, i) => first && {
    source: nameOf(first.source), colour: first.colour,
    parts: first.entries.map((e, k) => {
      const all = views.map(v => v[i].entries[k]).sort((a, b) => a.at - b.at);
      const [low, high] = [all[0].text, all.at(-1).text];
      // Named only if all have the value from it.
      const from = all.every(x => x.source?.id === e.source?.id) ? nameOf(e.source) : null;
      return [e.prefix + (low === high ? low : low + " to " + high), e.status, e.words, from];
    }),
  });

  function cell(view) {
    const td = make("td");
    if (!view) return td;
    const {source, parts, colour} = view;
    // One value needs nothing inside the cell, which counts with 200 rows of them.
    if (!source && !colour && parts.length === 1) {
      const [value, status, words, from] = parts[0];
      td.className = "feature-" + status;
      td.textContent = featureMarks[status] + " " + value;
      td.ariaLabel = value + ", " + words;
      td.title = from ? td.ariaLabel + " from " + from : td.ariaLabel;
      return td;
    }
    if (colour) {
      const chip = make("i");
      chip.style.backgroundColor = "rgb(" + colour.join(" ") + ")";
      td.append(chip);
    }
    const labels = [];
    const telling = Object.keys(featureStates).find(s => parts.some(p => p[1] === s));
    if (source) td.append(make("strong", "feature-" + telling, source), " ");
    for (const [i, [value, status, words, from]] of parts.entries()) {
      if (i) td.append(" / ");
      const mark = !i || parts[i-1][1] !== status ? featureMarks[status] + " " : "";
      const span = make("span", source ? "feature-quiet" : "feature-" + status, mark + value);
      span.ariaLabel = value + ", " + words;
      td.append(span);
      labels.push(!source && from ? span.ariaLabel + " from " + from : span.ariaLabel);
    }
    td.title = [source, ...labels].filter(Boolean).join(" · ");
    return td;
  }

  // As wide as the longest of each column, counted in figures, so that the rows
  // need not be laid out to line up.
  function widths(columns, lines) {
    const first = Math.min(40, Math.max(12, ...lines.map(l => l.text.length + 8)));
    const rest = columns.map(([f, a], i) => Math.max((a ? title(a) : featureNames[f]).length + 2,
      ...lines.map(l => {
        const view = l.cells[i];
        return view ? view.parts.reduce((n, p) => n + p[0].length + 4, (view.source?.length ?? 0) + (view.colour ? 3 : 0) + 1) : 0;
      })));
    table.style.setProperty("--columns", [first + "ch", ...rest.map(n => `minmax(${n}ch, ${n}fr)`)].join(" "));
    table.style.setProperty("--wide", rest.reduce((n, w) => n + w, first) + "ch");
  }

  function render() {
    if (!data || drag) return;
    const all = data.rows || [];
    // A cell without a dimmer of its own has that of its fixture.
    const dimmers = new Map(all.map(r => [r.number, r.features.dimmer?.values.dimmer?.value]));
    const lit = r => (dimmers.get(r.number) ?? dimmers.get(r.number.split(".")[0]) ?? 0) > 0;
    // The selection of the desk, which is ahead of the sheet after a press.
    const chosen = new Set(state.selection.map(String));
    const selected = r => chosen.has(r.number) || chosen.has(r.number.split(".")[0]);
    const counts = { All: all.length, On: all.filter(lit).length, Selected: all.filter(selected).length };
    for (const [name, b] of filters) {
      if (name in counts) setText(b, name + " " + counts[name]);
      b.ariaPressed = String([scope, detailed ? "Values" : "Presets", grouped && "Group equal"].includes(name));
    }
    const columns = Object.keys(featureNames).flatMap(family => {
      if (!detailed) return [[family, null]];
      const attrs = new Set(all.flatMap(r => Object.keys(r.features[family]?.values || {})));
      return [...attrs].map(name => [family, name]);
    });
    const header = JSON.stringify(columns);
    if (header !== lastHeader) {
      const tr = make("tr");
      tr.append(make("th", "", "Fixtures"), ...columns.map(([f, a]) => make("th", "", a ? title(a) : featureNames[f])));
      head.replaceChildren(tr);
      lastHeader = header;
    }
    const shown = all.filter(r => scope === "All" || (scope === "On" ? lit(r) : selected(r)));
    const display = new Map(shown.map(r => [r, cellsFor(r, columns)]));
    const groups = compactFixtures(shown, r => grouped ? sameAs(display.get(r)) : r.id);
    // Of two groups with the same fixtures the first.
    const names = new Map([...data.groups ?? []].reverse().map(g => [namesKey(g.members), g.name]));
    const lines = [];
    for (const {members, label} of groups) {
      const id = keyOf(members);
      const open = members.length > 1 && expanded.has(id);
      lines.push({members, id, label:label.replaceAll(" Thru ", "–").replaceAll(" + ", ", "), open});
      if (open) for (const r of members) lines.push({members:[r], id:keyOf([r]), label:r.number, child:true});
    }
    visible = lines;
    for (const line of lines) {
      const name = names.get(namesKey(line.members.map(m => m.id)));
      line.text = name ? line.label + " " + name : line.label;
      line.cells = merged(line.members.map(m => display.get(m)));
    }
    widths(columns, lines);
    note.hidden = !!lines.length;
    if (!note.hidden) setText(note, data.error || "No matching fixtures");
    const keep = new Set();
    lines.forEach(({members, id, label, text, cells, open, child}, i) => {
      keep.add(id);
      const signature = JSON.stringify([text, label, open, child, cells]);
      let item = cache.get(id);
      if (!item) {
        const tr = make("tr"), td = make("td"), select = make("button");
        select.className = "feature-select";
        td.append(select);
        tr.append(td);
        item = {tr, td, select};
        cache.set(id, item);
      }
      const {tr, td, select} = item;
      if (signature !== item.signature) {
        item.signature = signature;
        tr.classList.toggle("feature-child", !!child);
        if (members.length > 1) {
          if (!item.toggle) {
            item.toggle = button("", () => {
              if (expanded.has(id)) expanded.delete(id); else expanded.add(id);
              render();
            }, "feature-expand");
            td.prepend(item.toggle);
          }
          setText(item.toggle, open ? "▾" : "▸");
          item.toggle.ariaExpanded = String(open);
          item.toggle.ariaLabel = (open ? "Collapse " : "Expand ") + label;
        }
        setText(select, text);
        select.ariaLabel = "Select " + text;
        select.title = text;
        while (tr.lastChild !== td) tr.lastChild.remove();
        tr.append(...cells.map(cell));
      }
      const n = members.filter(selected).length;
      select.ariaPressed = n === members.length ? "true" : n ? "mixed" : "false";
      tr.classList.toggle("feature-all", n === members.length);
      tr.classList.toggle("feature-some", n > 0 && n < members.length);
      tr.dataset.at = i;
      if (rows.children[i] !== tr) rows.insertBefore(tr, rows.children[i] || null);
    });
    for (const [id, item] of cache) if (!keep.has(id)) { item.tr.remove(); cache.delete(id); }
    for (const id of expanded) if (!keep.has(id)) expanded.delete(id);
  }

  function choose(start, end, add) {
    if (!visible[end] || !visible[start] || context !== identity()) return;
    const numbers = new Set(add ? state.selection : []);
    for (const line of visible.slice(Math.min(start,end), Math.max(start,end)+1))
      for (const r of line.members) numbers.add(r.number.includes(".") ? r.number : Number(r.number));
    const {id} = visible[end];
    choosing(() => [...numbers]);
    render();
    const b = cache.get(id)?.select;
    b?.focus({preventScroll:true});
    b?.scrollIntoView({block:"nearest",inline:"nearest"});
  }
  const index = target => Number(target?.closest("tr[data-at]")?.dataset.at);
  function from(i, shift) {
    const at = visible.findIndex(r => r.id === anchor);
    if (shift && at >= 0) return at;
    anchor = visible[i].id;
    return i;
  }
  rows.addEventListener("pointerdown", e => {
    if (e.button || e.target.closest(".feature-expand") || !Number.isInteger(index(e.target))) return;
    e.preventDefault();
    const i = index(e.target);
    drag = {id:e.pointerId, start:from(i,e.shiftKey), end:i, add:e.ctrlKey || e.metaKey};
    rows.setPointerCapture(e.pointerId);
  });
  rows.addEventListener("pointermove", e => {
    if (drag?.id !== e.pointerId) return;
    const target = document.elementFromPoint(e.clientX,e.clientY);
    const i = index(target);
    if (rows.contains(target) && visible[i]) drag.end = i;
  });
  function drop() {
    const {start,end,add} = drag;
    drag = null;
    choose(start,end,add);
    render();
  }
  rows.addEventListener("pointerup", e => { if (drag?.id === e.pointerId) drop(); });
  // On a Mac, Ctrl and a click asks for a menu, and the button may not come up.
  rows.addEventListener("contextmenu", e => {
    if (!e.ctrlKey) return;
    e.preventDefault();
    if (drag) drop();
  });
  rows.addEventListener("lostpointercapture", () => { if (drag) {drag = null; render();} });
  rows.addEventListener("click", e => {
    if (e.detail || !e.target.closest(".feature-select")) return;
    const i = index(e.target);
    choose(from(i,e.shiftKey), i, e.ctrlKey || e.metaKey);
  });
  rows.addEventListener("keydown", e => {
    if (!["ArrowDown","ArrowUp"].includes(e.key)) return;
    e.preventDefault();
    e.stopPropagation();
    const i = index(e.target), next = i + (e.key === "ArrowDown" ? 1 : -1);
    if (visible[next]) choose(from(e.shiftKey ? i : next,e.shiftKey),next,e.ctrlKey || e.metaKey);
  });
  const identity = () => JSON.stringify([state.opened,state.edits,state.programmers.find(p => p.chosen)?.number]);
  const draw = sheetPoll(() => "sheet/features", () => [identity(),state.selection], answer => {
    if (!answer) {
      if (context && context !== identity()) {
        drag = anchor = null;
        expanded.clear();
      } else if (context) render(); // Only the selection is another.
      return;
    }
    context = identity();
    data = answer;
    render();
  }, 250);
  return {draw};
}
