"use strict";

function cueTable(body, o) {
  const box = make("div","cue-grid"), bar = make("div","cue-tools");
  const scroll = make("div","cue-scroll"), table = make("table");
  const fields = ["Cue","Name","Up","Down","Delay","Follow","Mark","Changes","Note"];
  const head = table.createTHead().insertRow(), rows = table.createTBody();
  for (const label of fields) head.append(make("th","",label));
  scroll.append(table);
  box.append(bar,scroll);
  body.append(box);
  const list = () => theList(o);
  const cues = () => cuesOf(list());
  const edit = line => send(inList(o,[line]),newGesture());
  const free = () => Math.floor(Math.max(0,...cues().map(c => Number(c.number))))+1;
  let chosen, target, live, next, key;
  const undo = button("Undo",()=>run("undo"));
  const del = button("",()=>edit("delete cue "+target.number));
  const copy = button("",()=>edit("copy cue "+target.number+" "+free()));
  const update = button("",()=>edit("store "+live.number));
  const store = button("Store new",()=>edit("store "+free()));
  const jump = button("",()=>run("c "+target.number+" "+list().number));
  const back = button("Back",()=>run("b "+list().number));
  const go = button("",()=>run("g "+list().number),"go");
  bar.append(undo,del,copy,update,store,jump,back,go);
  function lock(c) {
    const n = list().number;
    const held = state.locks.find(l => l.open === "unlock list "+n || l.open === "unlock cue "+c?.number+" "+n);
    return held ? "Locked by "+held.by : "";
  }
  function tools() {
    live = cues().find(c=>c.current);
    next = cues().find(c=>c.next);
    target = cues().find(c=>c.id === chosen) || next || live || cues()[0];
    for (const [b,label,c] of [[del,"Delete",target],[copy,"Copy",target],[update,"Update",live],[jump,"Go to",target],[go,"Go",next]]) {
      setText(b,label+(c ? " "+c.number : ""));
      b.title = b === go || b === jump ? "" : lock(c);
      b.disabled = !c || !!b.title || (b === update && !state.programmer);
    }
    undo.disabled = !state.undo;
    store.title = lock(null);
    store.disabled = !!store.title || !state.programmer;
  }
  const times = c => c.time || [state.default_time,state.default_time,0];
  function start(td,c) {
    const i = td.cellIndex, n = c.number;
    if (i === 7 || lock(c) || td.firstElementChild) return;
    if (i === 6) return edit("mib "+n+(c.mib ? " off" : " on"));
    const input = make("input");
    input.value = td.textContent;
    const old = input.value;
    input.ariaLabel = fields[i]+" for cue "+n;
    td.replaceChildren(input);
    input.focus();
    input.select();
    input.onkeydown = e => {
      e.stopPropagation();
      if (e.key === "Escape") input.value = old;
      if (["Enter","Escape","Tab"].includes(e.key)) {
        e.preventDefault();
        td.focus();
        if (e.key === "Tab") walk(td,e.shiftKey ? -1 : 1);
      }
    };
    input.onblur = () => {
      const value = input.value.trim();
      td.textContent = old;
      if (value === old || lock(c) || !cues().some(x=>x.id === c.id && x.number === n)) return;
      const t = times(c).slice();
      if (i >= 2 && i <= 4) t[i-2] = value || "0";
      const command = ["renumber cue "+n+" "+value, "name "+n+" "+value,
        ...Array(3).fill("time "+n+" "+t.join(" ")), "follow "+n+" "+(value || "off"),
        "", "", "note cue "+n+" "+(value || "off")][i];
      edit(command);
    };
  }
  function walk(td,delta) {
    const index = td.parentNode.sectionRowIndex*fields.length+td.cellIndex+delta;
    rows.rows[Math.floor(index/fields.length)]?.cells[index%fields.length]?.focus();
  }
  rows.addEventListener("focusin", e => {
    const td = e.target.closest("td");
    if (!td) return;
    chosen = td.parentNode.dataset.id;
    cueChoices.set(list().id,{show:state.opened,id:chosen,table});
    tools();
    rows.querySelector('[tabindex="0"]')?.setAttribute("tabindex","-1");
    td.tabIndex = 0;
  });
  rows.onclick = e => {
    if (e.target.tagName !== "TD") return;
    const td = e.target;
    td.focus();
    start(td,cues()[td.parentNode.sectionRowIndex]);
  };
  rows.onkeydown = e => {
    const delta = {ArrowLeft:-1,ArrowRight:1,ArrowDown:fields.length,ArrowUp:-fields.length}[e.key];
    if (!delta && !["Enter","F2"].includes(e.key)) return;
    e.preventDefault();
    e.stopPropagation();
    if (delta) walk(e.target,delta);
    else start(e.target,cues()[e.target.parentNode.sectionRowIndex]);
  };
  return {draw() {
    tools();
    const version = JSON.stringify([list().number,state.edits,state.default_time,state.locks,cues().length,live?.id,next?.id]);
    if (version === key) return;
    key = version;
    const existing = new Map(Array.from(rows.rows,r=>[r.dataset.id,r]));
    const active = document.activeElement;
    for (const [index,c] of cues().entries()) {
      const tr = existing.get(c.id) || make("tr");
      existing.delete(c.id);
      tr.dataset.id = c.id;
      if (rows.rows[index] !== tr) rows.insertBefore(tr,rows.rows[index] || null);
      tr.classList.toggle("on-stage",c.current);
      tr.classList.toggle("next-cue",c.next);
      tr.title = lock(c);
      const values = [c.number,c.name,...times(c),c.follow,c.mib ? "Mark" : "",c.changed_units,c.note];
      values.forEach((value,i)=>{
        const td = tr.cells[i] || tr.insertCell();
        if (!td.firstElementChild) setText(td,String(value ?? ""));
        td.tabIndex = td === active || (!rows.contains(active) && i === 0 && c === target) ? 0 : -1;
        td.ariaReadOnly = String(i === 7 || !!tr.title);
        td.ariaLabel = [fields[i],value,!i && c.current ? "on stage" : "",!i && c.next ? "next" : "",tr.title].filter(v=>v !== "" && v != null).join(" ");
      });
    }
    for (const row of existing.values()) row.remove();
  }};
}

// Selections are local to the page and list, never a playback command.
const cueChoices = new Map();
function cuePathFor(o,body,inside = false) {
  const list = theList(o), choice = cueChoices.get(list.id);
  const selected = choice?.table.isConnected && choice.show === state.opened
    ? cuesOf(list).find(c => c.id === choice.id) : null;
  const cue = selected || cuesOf(list).find(c => c.next);
  const heading = body.parentElement?.querySelector("h2");
  const label = cue ? "cue "+cueWords(cue) : "the cue";
  if (heading) setText(heading, inside ? "Inside "+label : "What "+label+" changes");
  return cue ? "sheet/features/"+list.number+"/"+cue.number : "";
}

function insideCue(body,o) {
  return featureTable(body,o,()=>cuePathFor(o,body,true));
}

function cueChanges(body,o) {
  const scroll = make("div","feature-scroll cue-comparison"), table = make("table");
  const head = table.createTHead().insertRow(), rows = table.createTBody();
  for (const name of ["Fixtures","Feature","Now","Then"]) head.append(make("th","",name));
  const note = make("p","none");
  scroll.append(table,note);
  body.append(scroll);
  const open = new Set();
  let active, data;
  function render() {
    rows.replaceChildren();
    for (const [family,name] of Object.entries(featureNames)) {
      const changed = (data?.rows || []).filter(r=>r.features[family]?.changed);
      const describe = row => {
        const f = row.features[family];
        const text = field => Object.entries(f.values).map(([attr,v]) =>
          (family === "dimmer" ? "" : title(attr)+" ")+valueText(v[field],v.physical)).join(" / ");
        return [text("before"),f.source ? [f.source.number,f.source.name].filter(Boolean).join(" ") : text("value")];
      };
      for (const {row,members,label} of compactFixtures(changed,describe)) {
        const key = family+":"+label;
        function line(fixtures,caption,child) {
          const tr = rows.insertRow(), first = tr.insertCell();
          if (!child && fixtures.length > 1) {
            const toggle = button(open.has(key) ? "▾" : "▸",()=>{
              if (!open.delete(key)) open.add(key);
              render();
              [...rows.querySelectorAll("button")].find(b=>b.ariaLabel===toggle.ariaLabel)?.focus();
            });
            toggle.ariaLabel = "Expand "+name+" "+label;
            toggle.ariaExpanded = String(open.has(key));
            first.append(toggle);
          }
          const choose = () => choosing(()=>fixtures.map(r=>r.number.includes(".") ? r.number : Number(r.number)));
          const select = button(caption.replaceAll(" Thru ","–").replaceAll(" + ",", "),choose);
          first.append(select);
          for (const value of [name,...describe(row)]) tr.insertCell().textContent = value;
          tr.onclick = e => {if (!e.target.closest("button")) choose();};
        }
        line(members,label,false);
        if (members.length > 1 && open.has(key)) for (const r of members) line([r],r.number,true);
      }
    }
    note.hidden = !!rows.rows.length;
    setText(note,!active ? "No cue selected" : data?.error || (data ? "No changes" : "Reading cue…"));
  }
  const poll = sheetPoll(()=>active,()=>[state.opened,state.edits],answer=>{
    data = answer;
    render();
  });
  return {draw(){
    const path = cuePathFor(o,body);
    if (active !== path) {
      active = path;
      open.clear();
      if (!path) {data = null;render();}
    }
    if (path) poll();
  }};
}
