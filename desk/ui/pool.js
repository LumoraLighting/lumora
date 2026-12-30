"use strict";

function poolTable(body) {
  const filter = make("input"), grid = make("div","pool-table");
  filter.type = "search";
  filter.placeholder = filter.ariaLabel = "Find group or preset";
  body.append(filter,grid);
  const buttons = new Map(), sections = new Map();
  for (const name of ["Groups","Dimmer","Position","Colour","Beam","Several"]) {
    const row = make("section"), items = make("div");
    row.append(make("strong","",name),items);
    grid.append(row);
    sections.set(name,items);
  }
  let last, linked = new Set();
  const poll = sheetPoll(()=>"sheet/features",()=>[state.opened,state.edits,state.selection],data=>{
    const selected = data?.rows?.filter(r=>r.selected) || [];
    const ids = row => Object.values(row.features).flatMap(f=>Object.values(f.values).map(v=>v.source?.id).filter(Boolean));
    linked = new Set(selected.length ? ids(selected[0]) : []);
    for (const row of selected) {
      const current = new Set(ids(row));
      for (const id of linked) if (!current.has(id)) linked.delete(id);
    }
  });
  function draw() {
    poll();
    const search = filter.value.trim().toLowerCase();
    const key = JSON.stringify([search,state.groups,state.presets,state.selection,[...linked]]);
    if (last === key) return;
    last = key;
    const keep = new Set();
    for (const items of sections.values()) items.parentNode.hidden = true;
    const matches = new Set(state.selection.map(String));
    for (const obj of [...state.groups,...state.presets]) {
      const group = !!obj.units;
      const label = [obj.number,obj.name].filter(Boolean).join(" ");
      if (!label.toLowerCase().includes(search)) continue;
      const type = group ? "group" : "preset";
      const section = group ? "Groups" : obj.features.length === 1 ? featureNames[obj.features[0]] : "Several";
      const items = sections.get(section);
      items.parentNode.hidden = false;
      const key = type+obj.id;
      keep.add(key);
      let b = buttons.get(key);
      if (!b) {
        b = button("",e=>{
          const item = b.item;
          if (e.shiftKey) {
            if (confirm("Update "+type+" "+item.number+" "+(item.name || "")+"?"))
              send(["Store "+type+" "+item.number],newGesture());
          } else if (group || item.fits) run((group ? "f group " : "use ")+item.number);
          else say("This preset does not fit the selection.",true);
        });
        buttons.set(key,b);
      }
      b.item = obj;
      if (b.parentNode !== items) items.append(b);
      b.ariaPressed = String(group ? obj.units.length === matches.size && obj.units.every(n=>matches.has(String(n))) : linked.has(obj.id));
      b.classList.toggle("unavailable",!group && !obj.fits);
      b.title = !group && !obj.fits ? "Does not fit selection. Shift-click to update" : "Shift-click to update";
      b.ariaLabel = label+(!group && !obj.fits ? ", does not fit selection" : "");
      b.textContent = label;
      if (obj.shows) {
        const square = make("i");
        square.style.background = colourOf(obj.shows);
        b.append(square);
      }
    }
    for (const [k,b] of buttons) if (!keep.has(k)) {b.remove(); buttons.delete(k);}
  }
  filter.oninput = draw;
  return {draw};
}

function poolSummary(body,effects) {
  const table = make("table","pool-summary");
  body.append(table);
  const head = table.createTHead().insertRow();
  for (const word of effects ? ["Effect","On","Fixtures","Speed"] : ["List","Name","Cue","Priority","Level"]) head.append(make("th","",word));
  const rows = table.createTBody();
  const fill = filled(rows,values=>{
    const row = make("tr");
    for (const v of values) {
      const cell = row.insertCell();
      cell.title = cell.textContent = String(v);
    }
    return row;
  });
  return {draw(){
    if (!effects) return fill(state.lists.map(l=>[l.number,l.name || "",l.active ? [l.cue,l.cue_name].filter(Boolean).join(" ") : "Released",l.priority,l.level+"%"]));
    fill(state.effects.filter(e=>e.playing).map(e=>{
      const unique = i => [...new Set(e.playing.map(v=>v[i]))];
      const cycle = e.effect.cycle;
      const speed = cycle.Beats ? "Speed "+cycle.Beats.master : unique(2).map(rate=>Math.round(6000*rate/cycle.Time)).join(", ")+" per min";
      const units = unique(0).sort((a,b)=>Number(a)-Number(b));
      return [e.number+" "+e.name,unique(1).map(title).join(", "),fixtureRange(units),speed];
    }));
  }};
}
