"use strict";

const featureNames = { dimmer: "Dimmer", position: "Position", colour: "Colour", beam: "Beam" };
const featureStates = { hand: "By hand", up: "Changed", down: "Dimmer down", unchanged: "Unchanged" };
const featureMarks = { hand: "•", up: "↑", down: "↓", unchanged: "=" };

function featureTable(body, o, cuePath = null) {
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
  if (cuePath) scope = "Everything";
  for (const name of cuePath ? ["Everything","Changes"] : ["All", "On", "Selected", "Group equal", "Presets", "Values"]) {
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
  function cellsFor(row, columns) {
    return columns.map(([family, attr]) => {
      const group = row.features[family];
      const values = group?.values;
      if (!values || (attr && !values[attr])) return null;
      const entries = attr ? [[attr, values[attr]]] : Object.entries(values);
      const source = !attr && nameOf(group.source);
      const parts = entries.map(([name, v]) => {
        const label = family === "colour" ? ({cyan:"C", magenta:"M", yellow:"Y"})[name] : null;
        const prefix = attr || family === "position" || family === "dimmer" ? "" : label || title(name) + " ";
        return [prefix + valueText(v.value, v.physical), v.status];
      });
      return {source, parts, colour: !attr && group.colour};
    });
  }

  function cell(view) {
    const td = make("td");
    if (!view) return td;
    const {source, parts, colour} = view;
    if (colour) {
      const chip = make("i");
      chip.style.backgroundColor = "rgb(" + colour.join(" ") + ")";
      td.append(chip);
    }
    const labels = [];
    if (source) td.append(make("strong", "feature-" + parts[0][1], source), " ");
    for (const [i, [value, status]] of parts.entries()) {
      if (i) td.append(" / ");
      const mark = !i || parts[i-1][1] !== status ? featureMarks[status] + " " : "";
      const span = make("span", source ? "feature-quiet" : "feature-" + status, mark + value);
      span.ariaLabel = value + ", " + featureStates[status];
      td.append(span);
      labels.push(span.ariaLabel);
    }
    td.title = [source, ...labels].filter(Boolean).join(" · ");
    return td;
  }

  function render() {
    if (!data || drag) return;
    const all = data.rows || [];
    const lit = r => (r.features.dimmer?.values.dimmer?.value ?? 0) > 0;
    const counts = { All: all.length, On: all.filter(lit).length, Selected: all.filter(r => r.selected).length };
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
    const shown = cuePath ? all.filter(r => scope === "Everything" || Object.values(r.features).some(f => f.changed)) : all.filter(r => scope === "All" || (scope === "On" ? lit(r) : r.selected));
    const display = new Map(shown.map(r => [r, cellsFor(r, columns)]));
    const groups = compactFixtures(shown, r => grouped ? display.get(r) : r.id);
    const names = new Map(data.groups?.map(g => [namesKey(g.members), g.name]));
    const lines = [];
    for (const {row, members, label} of groups) {
      const id = keyOf(members);
      const open = members.length > 1 && expanded.has(id);
      lines.push({row, members, id, label:label.replaceAll(" Thru ", "–").replaceAll(" + ", ", "), open});
      if (open) for (const r of members) lines.push({row:r, members:[r], id:keyOf([r]), label:r.number, child:true});
    }
    visible = lines;
    note.hidden = !!lines.length;
    if (!note.hidden) setText(note, data.error || "No matching fixtures");
    const keep = new Set();
    lines.forEach(({row, members, id, label, open, child}, i) => {
      keep.add(id);
      const name = names.get(namesKey(members.map(m => m.id)));
      const cells = display.get(row);
      const signature = JSON.stringify([name, label, open, child, cells]);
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
        tr.classList.toggle("child", !!child);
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
        setText(select, name ? label + " " + name : label);
        select.ariaLabel = "Select " + select.textContent;
        while (tr.lastChild !== td) tr.lastChild.remove();
        tr.append(...cells.map(cell));
      }
      const n = members.filter(m => m.selected).length;
      select.ariaPressed = n === members.length ? "true" : n ? "mixed" : "false";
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
    choosing(() => [...numbers]);
    const b = cache.get(visible[end].id).select;
    b.focus({preventScroll:true});
    b.scrollIntoView({block:"nearest",inline:"nearest"});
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
  rows.addEventListener("pointerup", e => {
    if (drag?.id !== e.pointerId) return;
    const {start,end,add} = drag;
    drag = null;
    choose(start,end,add);
    render();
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
  const identity = () => JSON.stringify([cuePath?.(),state.opened,state.edits,state.programmers.find(p => p.chosen)?.number]);
  const poll = sheetPoll(cuePath || (() => "sheet/features"), () => [identity(),state.selection], answer => {
    if (!answer) {
      if (context && context !== identity()) {
        drag = anchor = null;
        expanded.clear();
        if (cuePath) {data = {rows:[]};render();}
      }
      return;
    }
    context = identity();
    data = answer;
    render();
  }, 250);
  return {draw() {
    if (!cuePath || cuePath()) return poll();
    if (context !== "empty") {
      context = "empty";
      data = {rows:[],error:"No cue selected"};
      render();
    }
  }};
}
