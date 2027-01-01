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

// A compact tracking column represents an exact set of underlying columns.
// Group by whole fixture, not individual attributes: one different displayed
// attribute separates a fixture's entire bundle. Include the full history
// (including hidden cues) so downstream tracking boundaries stay unambiguous.
function compactTrackColumns(sheet, states, sources, compact, expanded = new Set()) {
  const fixtures = new Map(), result = [];
  for (const [i, col] of sheet.units.entries()) {
    if (col.kind === "group") {
      result.push({ ...col, label: `G ${col.number}`, indices: [i] });
      continue;
    }
    const key = col.id;
    if (!fixtures.has(key)) fixtures.set(key, {number:col.number, id:key, type:col.type, columns:[]});
    fixtures.get(key).columns.push(i);
  }
  const key = f => [f.type, f.columns.map(i => {
    const col = sheet.units[i];
    return [col.attribute,col.physical,col.editable,states.map(row => {
      const v = row[i];
      return v ? [v[0],v[1], Boolean(v[2] || v[3]), sources ? v[3] ?? v[2] : null] : null;
    })];
  })];
  const groups = compact ? compactFixtures([...fixtures.values()], key)
    : [...fixtures.values()].map(row => ({row, members:[row], label:row.number}));
  for (const group of groups) {
    const bundle = JSON.stringify(group.members.map(m => m.id));
    const open = expanded.has(bundle);
    const add = (members, label, expandable) => {
      members[0].columns.forEach((i,k) => result.push({
        ...sheet.units[i], label,
        indices:members.map(m => m.columns[k]),
        bundle:expandable ? bundle : null,
        expanded:open,
      }));
    };
    add(group.members, group.label, group.members.length > 1);
    if (open && group.members.length > 1) {
      // Expanded columns replace the aggregate edit targets, not duplicate them.
      result.splice(result.length - group.row.columns.length, group.row.columns.length);
      for (const f of group.members) {
        add([f], f.number, true);
      }
    }
  }
  return result;
}
function trackEditTarget(columns, from, to, sheet) {
  const selected = columns.slice(Math.min(from,to), Math.max(from,to)+1);
  if (!selected.length || selected.some(c => !c.editable || c.kind !== "fixture" || c.attribute !== selected[0].attribute)) return null;
  const indices = [...new Set(selected.flatMap(c => c.indices))].sort((a,b)=>a-b);
  return {attribute:selected[0].attribute, indices, numbers:indices.map(i=>sheet.units[i].number)};
}

if (typeof module !== "undefined" && module.exports)
  module.exports = { trackedRows, visibleTrackRows, fixtureRange, compactFixtures, sheetSourceText, compactTrackColumns, trackEditTarget };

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
  let version = "", lastUnit;
  const draw = () => {
    const next = JSON.stringify([path(), context()]);
    if (next !== key) { key = next; answer = null; shown = ""; since = -Infinity; render(null); }
    if (!busy && performance.now() - since >= period) {
      busy = true; since = performance.now();
      const request = key;
      fetch(path()).then(r => r.json()).then(data => {
        // Too many sheets wait to be made: keep the one there is.
        if (answer && data.error === "Lumora is busy") return;
        if (key === request && JSON.stringify([path(), context()]) === request) {
          answer = data;
          version = JSON.stringify(data);
          draw();
        }
      }).catch(() => {}).finally(() => { busy = false; });
    }
    // State ticks between fetches need no traversal of hundreds of rows.
    if (answer && (shown !== version || lastUnit !== showing)) {
      shown = version;
      lastUnit = showing;
      render(answer);
    }
  };
  return draw;
}
function fixtureSheet(body) {
  const scope = sheetSelect("Fixture scope", [["all", "All fixtures"], ["selected", "Selected fixtures"]]);
  const family = sheetSelect("Attribute family", [["all", "All attributes"], ["dimmer", "Intensity"], ["position", "Position"], ["colour", "Color"], ["beam", "Beam"]]);
  const compact = sheetToggle("Compact", true), sources = sheetToggle("Sources");
  const controls = make("div", "row");
  let page = 0;
  const prev = button("‹", () => { page = Math.max(0,page-1); draw(); });
  const next = button("›", () => { page++; draw(); });
  prev.ariaLabel="Previous fixture rows"; next.ariaLabel="Next fixture rows";
  controls.append(scope, family, compact.e, sources.e,prev,next);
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
    const value = cell.value == null ? "–" : valueText(cell.value, cell.physical);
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
    prev.disabled=page===0; next.disabled=!data?.more;
    const cols = data?.attributes?.filter(a => family.value === "all" || a.family === family.value) ?? [];
    const key = r => [r.type, cols.map(a => {
      const c=r.values[a.name];
      return [describe(c),c?.physical,c?.value,c?.programmer,sources.input.checked?[c?.sources,c?.programmer_source]:null];
    })];
    const groups = compact.input.checked ? compactFixtures(data?.rows ?? [], key) :
      (data?.rows ?? []).map(row => ({row, members: [row], label: row.number}));
    const view = JSON.stringify([cols, groups.map(g => [g.label, g.members.map(r => [r.id, r.selected]), key(g.row)]), [...expanded], data?.more, data?.programmer, data?.error,page,state.edits,state.opened]);
    if (signature === view) return;
    signature = view;
    setText(info, data?.error ?? (data ? `Programmer ${data.programmer} · ${data.rows.length} of ${data.total} rows · ${groups.length} shown · page ${page+1}${data.more ? " · more rows" : ""}` : "Loading fixtures…"));
    const focused = document.activeElement?.dataset?.sheetKey;
    const revision = state.edits, opened = state.opened;
    const head = make("thead"), hr = make("tr");
    hr.append(make("th", "", "Fixture"), make("th", "", "Type"), ...cols.map(a => make("th", "", title(a.name))));
    head.append(hr);
    const rows = make("tbody");
    const line = (r, members, label, expansion = null) => {
      const tr = make("tr");
      const td = make("td", "fixture-name");
      const id = JSON.stringify(members.map(r => r.id));
      const select = button(label, () => {
        if(state.opened!==opened || state.edits!==revision) return say("The fixture sheet is refreshing. Choose again.",true);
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
  const poll = sheetPoll(() => `sheet/fixtures/${scope.value}/${sources.input.checked ? "sources" : "values"}/${page}`,
    () => [state.opened, state.edits, state.programmers.find(p => p.chosen)?.number, state.selection], render);
  let context = "";
  const draw=()=>{
    const now=JSON.stringify([state.opened,state.programmers.find(p=>p.chosen)?.number,scope.value==="selected"?state.selection:null]);
    if(now!==context){context=now;page=0;expanded.clear();}
    poll();
  };
  for (const input of [scope, sources.input]) input.addEventListener("change", () => {page=0;expanded.clear();draw();});
  for (const input of [family, compact.input]) input.addEventListener("change", () => render(current));
  return { draw };
}
function groupIntent(r) {
  const v = r.intent;
  if (v == null) return "Release";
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
  let page=0;
  const prev=button("‹",()=>{page=Math.max(0,page-1);draw();});
  const next=button("›",()=>{page++;draw();});
  prev.ariaLabel="Previous group rules";next.ariaLabel="Next group rules";
  const controls=make("div","row");controls.append(scope,prev,next);
  const info = make("small");
  const scroll = make("div", "scroll fixture-sheet-grid");
  const table = make("table"); scroll.append(table);
  const box = make("div", "fixture-sheets"); box.append(controls, info, scroll); body.append(box);
  let current = null, signature = "";
  const expandedGroups = new Set();
  const render = data => {
    current = data;
    prev.disabled=page===0;next.disabled=!data?.more;
    const rows = (data?.rows ?? []).filter(r => scope.value === "all" || (scope.value === "hand") === (r.cue === null));
    const key = JSON.stringify([rows, data?.more, data?.programmer, data?.error, showing,[...expandedGroups],page,state.edits,state.opened]);
    if (key === signature) return;
    signature = key;
    setText(info, data?.error ?? (data ? `Programmer ${data.programmer} · ${rows.length} rules on page ${page+1} · ${data.total} total${data.more ? " · more rules" : ""}` : "Loading group references…"));
    const head = make("thead"), hr = make("tr");
    hr.append(...["Where","Group","Members","Attribute","Intent","Resolved members"].map(n => make("th","",n))); head.append(hr);
    const list = make("tbody");
    const revision=state.edits,opened=state.opened;
    for (const r of rows) {
      const tr = make("tr");
      const group = make("td");
      group.append(button(`Group ${r.group} ${r.name}`, () => {
        if(state.opened!==opened || state.edits!==revision) return say("The group sheet is refreshing. Choose again.",true);
        run(`Group ${r.group} Reference`);
      }));
      const members = fixtureRange(r.members);
      const member = make("td");
      const expanded=expandedGroups.has(r.group_id);
      const toggle=button(expanded?"−":"+",()=>{
        if(expanded) expandedGroups.delete(r.group_id);else expandedGroups.add(r.group_id);
        render(current);
      });
      toggle.ariaLabel=`${expanded?"Collapse":"Expand"} members of Group ${r.group}`;
      toggle.setAttribute("aria-expanded",String(expanded));
      if(r.members.length>1) member.append(toggle);
      member.append(expanded?r.members.join(" + "):members||"No members");
      member.title = members;
      const status = make("td");
      for(const [label, numbers] of [["Group",r.covered],["Fixed override",r.fixed],["Other group",r.overlap],["No value / unsupported",r.missing]]) {
        if(numbers?.length) status.append(make("div","",`${label}: ${fixtureRange(numbers)}`));
      }
      tr.append(make("td", "", r.cue === null ? "Programmer" : `Cue ${r.cue}${r.shield ? " · shield" : ""}`), group, member,
        make("td", "", title(r.attribute)), make("td", "", groupIntent(r)),status);
      list.append(tr);
    }
    table.replaceChildren(head, list);
  };
  scope.addEventListener("change", () => render(current));
  const poll=sheetPoll(()=>`sheet/groups/${theList(o).id}/${page}`,()=>[state.opened,state.edits,state.programmers.find(p=>p.chosen)?.number],render);
  let context="";
  const draw=()=>{
    const now=JSON.stringify([state.opened,theList(o).id,state.programmers.find(p=>p.chosen)?.number]);
    if(context!==now){context=now;page=0;expandedGroups.clear();}
    poll();
  };
  return {draw};
}

// A designer follows a set of operator identities, without changing their
// selections or merging programmers. Named viewing groups are per browser.
function designerSheet(body) {
  const box = make("div", "many fixture-sheets designer");
  const controls = make("div", "row");
  const owners = make("select");
  owners.multiple = true; owners.size = 3; owners.ariaLabel = "Operators to follow";
  const groups = make("select"); groups.ariaLabel = "Programming group";
  const name = field("Programming group name", {maxLength:60});
  let remembered = {};
  try { remembered = JSON.parse(localStorage.getItem("lumora-designer-groups") || "{}"); } catch {}
  if (!remembered || typeof remembered !== "object" || Array.isArray(remembered)) remembered = {};
  const safeGroups = () => Object.entries(remembered).filter(([n,v])=>n && Array.isArray(v) && v.every(x=>typeof x==="string"));
  const save = button("Save group", () => {
    const n=name.value.trim(); if (!n) return say("Name the programming group.",true);
    remembered=Object.fromEntries([...safeGroups().filter(([key])=>key!==n),[n,picked()]]);
    localStorage.setItem("lumora-designer-groups",JSON.stringify(remembered));
    groupOptions(); groups.value=n;
  });
  const groupOptions = () => groups.replaceChildren(new Option("Custom / all",""), ...safeGroups().map(([n])=>new Option(n,n)));
  groupOptions();
  const compact = sheetToggle("Compact designer",true);
  const family = sheetSelect("Designer attribute family", [["all","All"],["intensity","Intensity"],["position","Position"],["color","Color"],["beam","Beam"]]);
  let page=0, snapshot=null, lastOwners="", requestSignature="", chosenRequest="", shownGroup=null;
  const prev=button("‹",()=>{page=Math.max(0,page-1);draw();}), next=button("›",()=>{page++;draw();});
  prev.ariaLabel="Previous designer rows";next.ariaLabel="Next designer rows";
  const picked=()=>[...owners.selectedOptions].map(o=>o.value);
  const follow=()=> shownGroup ?? picked();
  const summary=make("div","row"), count=make("small");
  controls.append(owners,groups,name,save,family,compact.e,prev,next);
  const assignment=make("div","designer-assignment"), assignList=make("select");assignList.ariaLabel="Designer assignment";
  const done=button("Done",()=>{if(chosenRequest) run(`delegate done ${chosenRequest}`);},"finish done");
  const cancel=button("Cancel",()=>{if(chosenRequest) run(`delegate cancel ${chosenRequest}`);},"finish");
  const finish=make("div","designer-finish");finish.append(done,cancel);
  const outcome=make("small");
  const another=button("Open next assignment",()=>{
    const next=(state.delegations??[]).find(actionable)?.id;
    if(next){chosenRequest=next;requestSignature="";renderAssignments();}
  },"finish");
  const tools=designerTools();
  const askFamily=sheetSelect("Delegate family",[["color","Color"],["position","Position"],["intensity","Intensity"],["beam","Beam"]]);
  const recipient=field("Designer account",{placeholder:"Designer (blank: sole Look user)"});
  const request=button("Delegate selected",()=>run(`delegate request ${askFamily.value}${recipient.value.trim()?" to "+recipient.value.trim():""}`));
  const grant=make("div","row");grant.append(askFamily,recipient,request);
  assignment.append(assignList,finish,outcome,another,tools.e);
  const scroll=make("div","scroll fixture-sheet-grid");
  const table=make("table");scroll.append(table);
  box.append(assignment,grant,controls,summary,count,scroll);body.append(box);
  const ownerOf=p=>p.owner===null?"Desk":p.owner;
  // Who may do what is Lumora's answer: `tools`, `may_done` and `may_cancel`.
  const actionable=r=>r.may_edit||r.may_done;
  // Only the first assignment opens by itself. After that the shown one stays,
  // also when it is over, so that no tap or drag lands on another.
  let opened=false;
  const renderAssignments=()=>{
    const requests=state.delegations??[];
    const key=JSON.stringify(requests.map(r=>[r.id,r.family,r.programmer,r.designer,r.status,r.edited,r.time,r.may_edit,r.may_done]));
    if(requestSignature!==key){
      requestSignature=key;
      assignList.replaceChildren(new Option("Choose assignment",""),...requests.map(r=>new Option(`${r.family} · P${r.programmer} → ${r.designer} · ${r.status} (${r.edited} edits)${r.time?` · ${r.time.list_name??"deleted list"} cue ${r.time.cue??"deleted"} time ${r.time.up}/${r.time.down}${r.time.delay==null?"":` delay ${r.time.delay}`}`:""}`,r.id)));
      if(!requests.some(r=>r.id===chosenRequest)) chosenRequest="";
      if(!opened){
        chosenRequest=requests.find(actionable)?.id??"";
        opened=Boolean(chosenRequest);
      }
      assignList.value=chosenRequest;
    }
    const r=requests.find(r=>r.id===chosenRequest);
    tools.draw(r);
    // Disabled rather than gone, so that nothing moves up under a finger.
    finish.hidden=!opened;
    another.hidden=r?.status==="pending"||!requests.some(actionable);
    done.disabled=!r?.may_done;cancel.disabled=!r?.may_cancel;
    setText(outcome,!r?"":r.status==="pending"
      ?(r.time&&!r.may_done&&r.may_edit?"Proposed cue times wait for the Done of the one who asked.":"")
      :`This assignment is ${r.status}. ${r.report??""}`);
    grant.hidden=Boolean(state.you&&state.you.role!=="change");
    request.disabled=!state.selection?.length;
  };
  assignList.addEventListener("change",()=>{chosenRequest=assignList.value;opened=true;renderAssignments();});
  const render=data=>{
    snapshot=data;
    if(!data){table.replaceChildren();setText(count,"Loading designer view…");return;}
    const people=[...new Set(data.programmers.map(ownerOf))].sort();
    const key=JSON.stringify(people);
    if(key!==lastOwners){
      const old=picked();lastOwners=key;
      owners.replaceChildren(...people.map(p=>new Option(p,p,false,old.includes(p))));
      if(shownGroup) for(const opt of owners.options)opt.selected=shownGroup.includes(opt.value);
    }
    const filter=follow();
    const hands=data.programmers.filter(p=>!filter.length||filter.includes(ownerOf(p)));
    const ids=new Set(hands.map(p=>p.number));
    const handMap=new Map(data.programmers.map(p=>[p.number,p]));
    summary.replaceChildren(...hands.map(p=>make("span","",`${ownerOf(p)} P${p.number} ${p.name??""} · ${p.on?"On":"Paused"} · ${p.values} values · Fixtures ${p.selection.length?fixtureRange(p.selection):"–"} · List ${p.list??"–"} Cue ${p.cue??"–"}${p.timing?.follow_left_us!=null?` · Follow in ${Math.max(0,p.timing.follow_left_us/1e6).toFixed(1)}s`:""}`)));
    const wanted=({intensity:"dimmer",color:"colour"})[family.value]??family.value;
    const rows=data.rows.filter(r=>r.sources.some(s=>ids.has(s.programmer))&&(wanted==="all"||r.family===wanted));
    const mapped=[];
    const byKey=new Map();
    for(const row of rows){
      const identity=JSON.stringify([row.attribute,row.output,row.sources,row.winner,row.passed]);
      if(compact.input.checked&&byKey.has(identity)){byKey.get(identity).fixtures.push(row.fixture);continue;}
      const item={...row,fixtures:[row.fixture]};mapped.push(item);byKey.set(identity,item);
    }
    const head=make("thead"), hr=make("tr");for(const label of ["Fixture","Attribute","Programmers (values / source)","Mix winner","Output"])hr.append(make("th","",label));head.append(hr);
    const detail=make("tbody");
    for(const r of mapped){
      const tr=make("tr"), source=make("td","");
      for(const s of r.sources){
        const p=handMap.get(s.programmer);
        source.append(make("small","sheet-source",`${p?ownerOf(p):""} P${s.programmer}: ${valueText(s.value,null)}${s.label?" · "+s.label:""}${s.preview?" · Preview":""}${s.on?"":" · Paused"}`));
      }
      tr.append(make("td","",fixtureRange(r.fixtures)),make("td","",title(r.attribute)),source,make("td","",r.passed?"Cue took value":r.winner==null?"–":`P${r.winner}`),make("td","",r.output==null?"–":valueText(r.output,null)));
      detail.append(tr);
    }
    table.replaceChildren(head,detail);
    setText(count,`${data.rows.length} of ${data.total} attributes · ${mapped.length} shown · Page ${page+1}${data.more?" · more":""}`);
    prev.disabled=page===0;next.disabled=!data.more;
  };
  groups.addEventListener("change",()=>{shownGroup=groups.value?(remembered[groups.value]??[]):null;for(const opt of owners.options)opt.selected=Boolean(shownGroup?.includes(opt.value));render(snapshot);});
  owners.addEventListener("change",()=>{shownGroup=null;groups.value="";render(snapshot);});
  family.addEventListener("change",()=>render(snapshot));compact.input.addEventListener("change",()=>render(snapshot));
  const poll=sheetPoll(()=>`sheet/designer/${page}`,()=>[state.opened,state.edits],render,500);
  const draw=()=>{poll();renderAssignments();};
  return {draw};
}
