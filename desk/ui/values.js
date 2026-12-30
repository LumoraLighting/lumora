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
  control.addEventListener("pointerdown", e => {
    if (e.button || drag) return;
    control.focus({preventScroll:true});
    control.setPointerCapture(e.pointerId);
    drag = {x:e.clientX, gesture:newGesture(), spare:0};
  });
  control.addEventListener("pointermove", e => {
    if (!drag || !control.hasPointerCapture(e.pointerId)) return;
    const distance = e.clientX - drag.x;
    drag.x = e.clientX;
    drag.spare += distance / (current.snap ? 8 : 2);
    const steps = Math.trunc(drag.spare);
    drag.spare -= steps;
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
    for (const a of attributes) {
      const item = valueControl(a);
      controls.set(a.name,item);
      block.append(item.control);
    }
    block.style.setProperty("--count", attributes.length);
    blocks.set(family,{source,release});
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
      const {source,release} = blocks.get(family);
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
