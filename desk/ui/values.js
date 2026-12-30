"use strict";

// Keep the relative spacing by stopping the entire selection at either end.
// Relative commands must stay ordered: dropping an intermediate delta changes
// the result. A single gesture joins them in the desk's undo history.
function valueControl(attribute) {
  const name = attribute.name;
  const control = make("div", "strip-value");
  control.tabIndex = 0;
  control.role = "slider";
  control.ariaLabel = title(name);
  control.ariaValueMin = "0";
  control.ariaValueMax = attribute.snap ? "255" : "100";
  const label = make("strong"), rail = make("div", "value-rail"), fill = make("i"), readout = make("b");
  rail.append(fill);
  control.append(label, rail, readout);
  let current = attribute, lo = 0, hi = 0, drag = null, keys = null, pending = false;
  function paint() {
    const {snap, physical} = current;
    const unit = snap ? "slot" : showing === "dmx" ? "DMX" : physical && showing === "real" ? (physical.unit === "deg" ? "°" : physical.unit) : "%";
    const text = level => snap ? (current.slots?.[level >> 8]?.name || "Slot " + (level >> 8)) : valueText(level, physical);
    const range = text(lo) === text(hi) ? text(lo) : text(lo) + " to " + text(hi);
    setText(label, title(name) + " " + unit);
    setText(readout, range);
    control.title = control.ariaValueText = range;
    control.ariaValueNow = String(snap ? lo >> 8 : lo * 100 / FULL);
    fill.style.left = (lo === hi ? 0 : lo * 100 / FULL) + "%";
    fill.style.width = ((lo === hi ? hi : hi - lo) * 100 / FULL) + "%";
  }
  function change(delta, gesture) {
    const limit = current.snap ? 256 : 1;
    const steps = Math.max(-Math.floor(lo / limit), Math.min(Math.floor((FULL - hi) / limit), Math.round(delta / limit)));
    if (!steps || !state.selection.length) return;
    const by = steps * limit;
    lo += by;
    hi += by;
    pending = true;
    paint();
    send([name + " by " + (100 * by / FULL).toFixed(8)], gesture);
  }
  function increment(fine) {
    if (current.snap) return 256;
    const p = current.physical;
    let step = FULL / 100;
    if (showing === "real" && p && p.from !== p.to) step = FULL * (p.unit === "K" ? 50 : 1) / Math.abs(p.to - p.from);
    if (showing === "dmx") step = 256;
    return fine ? step / 10 : step;
  }
  function edit() {
    const input = make("input");
    input.ariaLabel = "Set " + title(name);
    input.placeholder = "40, +10, 0 thru 100";
    readout.replaceWith(input);
    input.focus();
    input.onblur = () => input.replaceWith(readout);
    input.onpointerdown = e => e.stopPropagation();
    input.oninput = () => input.setCustomValidity("");
    input.onkeydown = e => {
      e.stopPropagation();
      if (e.key === "Escape") return control.focus();
      if (e.key !== "Enter") return;
      e.preventDefault();
      const raw = input.value.trim().toLowerCase();
      const words = raw.split(/\s+thru\s+/);
      const valid = s => /^[+-]?(?:\d+(?:[.,]\d+)?|[.,]\d+)\s*(?:%|°|deg|degrees|k|kelvin)?$/.test(s);
      if (raw !== "full" && (words.length > 2 || !words.every(valid))) {
        input.setCustomValidity("Enter a value, +10, or a range such as 0 thru 100");
        input.reportValidity();
        return;
      }
      const relative = words.length === 1 && /^[+-]/.test(raw) && !/[a-z°]/.test(raw);
      if (relative) change(Number.parseFloat(raw.replace(",", "."))*FULL/100, newGesture());
      else send([name + " " + (raw === "full" ? "100" : raw)], newGesture());
      control.focus();
    };
  }
  control.addEventListener("pointerup", e => {
    if (drag?.figure && !drag.moved) edit();
  });
  control.addEventListener("pointerdown", e => {
    if (e.button || drag) return;
    control.focus({preventScroll:true});
    control.setPointerCapture(e.pointerId);
    drag = {figure:e.target === readout, x:e.clientX, gesture:newGesture(), spare:0};
  });
  control.addEventListener("pointermove", e => {
    if (!drag || !control.hasPointerCapture(e.pointerId)) return;
    const distance = e.clientX - drag.x;
    drag.x = e.clientX;
    drag.spare += distance / (current.snap ? 8 : 2);
    const steps = Math.trunc(drag.spare);
    drag.spare -= steps;
    if (steps) drag.moved = true;
    if (steps) change((current.snap ? Math.sign(steps) : steps) * increment(e.shiftKey), drag.gesture);
  });
  control.addEventListener("lostpointercapture", () => {drag = null;});
  control.addEventListener("wheel", e => {
    if (!e.deltaY || e.ctrlKey) return;
    e.preventDefault();
    e.stopPropagation();
    change(-Math.sign(e.deltaY) * increment(e.shiftKey), newGesture());
  }, {passive:false});
  control.addEventListener("keydown", e => {
    if (e.key === "Enter") { e.preventDefault(); edit(); return; }
    const direction = {ArrowLeft:-1, ArrowDown:-1, ArrowRight:1, ArrowUp:1}[e.key];
    if (!direction) return;
    e.preventDefault();
    e.stopPropagation();
    keys ??= newGesture();
    change(direction * increment(e.shiftKey), keys);
  });
  for (const event of ["keyup","blur"]) control.addEventListener(event, () => {keys = null;});
  return {control, update(a, status) {
    current = a;
    control.dataset.status = a.programmer ? "hand" : status || "unchanged";
    if (drag || keys !== null || (pending && !settled())) return;
    pending = false;
    [lo, hi] = a.range || [a.value, a.value];
    paint();
  }};
}

function valueStrip(body) {
  const box = make("div", "value-strip"), empty = make("p", "none", "Select fixtures to change values.");
  body.append(empty,box);
  const blocks = new Map(), controls = new Map();
  const families = new Map();
  let shape = "", selected = [];
  const poll = sheetPoll(() => "sheet/features", () => [state.opened,state.edits,state.selection], answer => {
    selected = answer?.rows?.filter(r => r.selected) || [];
    if (!answer?.rows) return;
    families.clear();
    for (const row of answer.rows) {
      for (const [family, feature] of Object.entries(row.features)) {
        for (const attr of Object.keys(feature?.values || {})) families.set(attr, family);
      }
    }
  }, 350);
  function build(family, attributes) {
    const block = make("section", "strip-block"), header = make("div", "strip-heading");
    const name = featureNames[family] || "More";
    const source = make("span");
    const sendGroup = action => send(attributes.map(a => action + " " + a.name), newGesture());
    const home = button("Home", () => sendGroup("home"));
    const release = button("Release", () => sendGroup("sneak only"));
    home.ariaLabel = "Home " + name;
    release.ariaLabel = "Release " + name;
    header.append(make("strong","",name),source,home,release);
    block.append(header);
    const pad = stripField(family,attributes);
    if (pad) block.append(pad.field);
    for (const a of attributes) {
      const item = valueControl(a);
      controls.set(a.name,item);
      block.append(item.control);
    }
    block.style.setProperty("--count", attributes.length + Number(!!pad));
    blocks.set(family,{source,release,pad});
    box.append(block);
  }
  const order = ["dimmer","pan","tilt","cyan","magenta","yellow","cto","zoom","edge","iris","gobo","strobe"];
  const rank = a => order.includes(a.name) ? order.indexOf(a.name) : order.length;
  return {draw() {
    const active = state.selection.length > 0;
    empty.hidden = active;
    box.hidden = !active;
    if (!active) return;
    poll();
    const groups = new Map([...Object.keys(featureNames),"more"].map(name => [name,[]]));
    for (const a of state.attributes) if (a.available) groups.get(families.get(a.name) || "more").push(a);
    for (const attrs of groups.values()) attrs.sort((a,b) => rank(a)-rank(b));
    const key = JSON.stringify([state.opened,state.selection,Array.from(groups, ([family,attrs]) => [family,attrs.map(a=>[a.name,a.snap])])]);
    if (shape !== key) {
      shape = key;
      box.replaceChildren();
      blocks.clear();
      controls.clear();
      for (const [family,attrs] of groups) if (attrs.length) build(family,attrs);
    }
    for (const [family,attrs] of groups) {
      if (!attrs.length) continue;
      const {source,release,pad} = blocks.get(family);
      pad?.draw(selected);
      release.disabled = !attrs.some(a => a.programmer);
      const features = selected.map(r => r.features[family]).filter(Boolean);
      const first = features[0]?.source;
      const common = first && features.every(f => f.source?.id === first.id);
      setText(source, common ? [first.number,first.name].join(" ") : "");
      source.title = source.textContent;
      for (const a of attrs) controls.get(a.name).update(a, features[0]?.values[a.name]?.status);
    }
  }};
}

// The same CMY hue and saturation axes as the standalone Colour part.
function stripField(family, attrs) {
  const position = family === "position";
  const names = position ? POSITION : COLOUR;
  if ((!position && family !== "colour") || !names.every(n => attrs.some(a => a.name === n))) return null;
  const field = make("div", "pad " + family);
  field.title = position ? "Drag to move pan and tilt together" : "Hue and saturation";
  let drag;
  function move(e) {
    if (!drag || drag.id !== e.pointerId) return;
    const rect = field.getBoundingClientRect();
    const clamp = n => Math.max(0, Math.min(1, n));
    const x = clamp((e.clientX - rect.left) / rect.width);
    const y = clamp((e.clientY - rect.top) / rect.height);
    if (!position) {
      const lines = [5,3,1].map((n,i) => {
        const k = (n + 6*x) % 6;
        return COLOUR[i] + " " + (100*(1-y)*clamp(Math.min(k,4-k))).toFixed(4);
      });
      send(lines, drag.gesture, "strip-colour");
      return;
    }
    const lines = [];
    for (const [i,name] of POSITION.entries()) {
      const [lo,hi] = drag.bounds[i];
      const by = Math.round(FULL * (i ? drag.y-y : x-drag.x));
      const target = Math.max(-lo, Math.min(FULL-hi, by));
      const delta = target - drag.applied[i];
      if (delta) lines.push(name + " by " + (100*delta/FULL).toFixed(8));
      drag.applied[i] = target;
    }
    if (lines.length) send(lines, drag.gesture);
  }
  field.onpointerdown = e => {
    if (drag || e.button) return;
    field.setPointerCapture(e.pointerId);
    const rect = field.getBoundingClientRect();
    drag = {id:e.pointerId, gesture:newGesture(), applied:[0,0],
      x:(e.clientX-rect.left)/rect.width, y:(e.clientY-rect.top)/rect.height,
      bounds:names.map(n => state.attributes.find(a => a.name === n).range)};
    if (!position) move(e);
  };
  field.onpointermove = move;
  field.onlostpointercapture = () => {drag = null;};
  return {field, draw(rows) {
    let count = 0;
    for (const row of rows) {
      const values = row.features[family]?.values;
      if (!names.every(n => values?.[n])) continue;
      const levels = names.map(n => values[n].value / FULL);
      let [x,y] = [levels[0],1-levels[1]];
      if (!position) {
        const [r,g,b] = levels.map(v => 1-v);
        const max = Math.max(r,g,b), span = max-Math.min(r,g,b);
        x = (!span ? 3 : max === r ? ((g-b)/span+6)%6 : max === g ? (b-r)/span+2 : (r-g)/span+4)/6;
        y = max ? 1-span/max : 1;
      }
      const mark = field.children[count++] || field.appendChild(make("i"));
      mark.style.left = (100*x) + "%";
      mark.style.top = (100*y) + "%";
    }
    while (field.children.length > count) field.lastChild.remove();
  }};
}
