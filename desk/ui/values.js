"use strict";

// The Values part: a block for each feature group of the selection. A change is
// sent as `ATTRIBUTE by PERCENT`, which keeps what differs, and is stopped here
// when the first fixture reaches an end of the range.

// Changes that wait for the one before them are added up into one, so that a
// long drag never stands in the way of what is pressed after it, such as Go.
function sendBy(name, levels, gesture) {
  const key = "value " + name;
  const last = waiting[waiting.length - 1];
  if (last?.key === key && last.gesture === gesture) levels += last.levels;
  send([name + " by " + (100 * levels / FULL).toFixed(8)], gesture, key);
  const now = waiting[waiting.length - 1];
  if (now?.key === key) now.levels = levels;
}

function valueControl(attribute, held) {
  const name = attribute.name;
  const control = make("div", "strip-value");
  control.tabIndex = 0;
  control.role = "slider";
  control.ariaLabel = title(name);
  control.ariaValueMin = "0";
  const label = make("strong"), mark = make("small"), words = make("span"), rail = make("div", "value-rail"), fill = make("i"), readout = make("b");
  label.append(words, " ", mark);
  rail.append(fill);
  control.append(label, rail, readout);
  // `owed` is what rounding left over, so that many small steps add up.
  let current = attribute, lo = 0, hi = 0, drag = null, keys = null, pending = false, owed = 0, status = null;
  let turned = 0, wheel = null, wheeled = 0;
  const real = () => showing === "real" && current.physical;
  const number = level => current.snap || showing === "dmx" ? level >> 8
    : real() ? nice(current.physical, level) : Number((level * 100 / FULL).toFixed(1));
  function paint() {
    const unit = current.snap || showing === "dmx" ? "DMX" : real() ? (current.physical.unit === "deg" ? "°" : current.physical.unit) : "%";
    const [a, b] = [number(lo), number(hi)].sort((x, y) => x - y);
    const range = a === b ? String(a) : a + " to " + b;
    setText(words, title(name) + " " + unit);
    setText(mark, status ? featureMarks[status] : "");
    setText(readout, range);
    control.dataset.status = status || "";
    control.ariaValueMax = current.snap ? "255" : "100";
    control.ariaValueNow = String(current.snap ? lo >> 8 : lo * 100 / FULL);
    control.ariaValueText = [range + " " + unit, featureStates[status]].filter(Boolean).join(", ");
    control.title = title(name) + " " + control.ariaValueText;
    fill.style.left = (lo === hi ? 0 : lo * 100 / FULL) + "%";
    fill.style.width = ((lo === hi ? hi : hi - lo) * 100 / FULL) + "%";
  }
  // What is here is of an older answer while something else is on its way.
  const fresh = () => pending || settled();
  function change(delta, gesture) {
    if (!fresh() || !state.selection.length) return;
    const step = current.snap ? 256 : 1;
    owed += delta;
    const wanted = Math.round(owed / step);
    const steps = Math.max(-Math.floor(lo / step), Math.min(Math.floor((FULL - hi) / step), wanted));
    owed = steps === wanted ? owed - steps * step : 0;
    if (!steps) return;
    const by = steps * step;
    lo += by;
    hi += by;
    pending = true;
    paint();
    sendBy(name, by, gesture);
  }
  function increment(fine) {
    if (current.snap) return 256;
    const p = current.physical;
    let by = FULL / 100;
    if (real() && p.from !== p.to) by = FULL * (p.unit === "K" ? 50 : 1) / Math.abs(p.to - p.from);
    if (showing === "dmx") by = 256;
    return fine ? by / 10 : by;
  }
  control.addEventListener("pointerdown", e => {
    if (e.button || drag) return;
    control.focus({preventScroll:true});
    control.setPointerCapture(e.pointerId);
    drag = {id:e.pointerId, x:e.clientX, gesture:newGesture(), spare:0};
    held(true);
  });
  control.addEventListener("pointermove", e => {
    if (drag?.id !== e.pointerId || !fresh()) return;
    drag.spare += (e.clientX - drag.x) / (current.snap ? 8 : 2);
    drag.x = e.clientX;
    const steps = Math.trunc(drag.spare);
    drag.spare -= steps;
    if (steps) change(steps * increment(e.shiftKey), drag.gesture);
  });
  control.addEventListener("lostpointercapture", () => {drag = null; held(false);});
  control.addEventListener("wheel", e => {
    // With Shift many browsers turn the wheel sideways. Without it, a swipe that
    // is mostly sideways scrolls the strip, also if it goes a little up or down.
    if (!e.shiftKey && Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
    const delta = (e.deltaY || e.deltaX) * (e.deltaMode ? 33 : 1);
    if (!delta || e.ctrlKey) return;
    e.preventDefault();
    e.stopPropagation();
    // A notch of a wheel is one step, a touchpad needs as far.
    turned += Math.max(-40, Math.min(40, delta));
    if (Math.abs(turned) < 40) return;
    const direction = -Math.sign(turned);
    turned = 0;
    // What is turned in one go is one undo step.
    if (performance.now() - wheeled > 600) wheel = newGesture();
    wheeled = performance.now();
    change(direction * increment(e.shiftKey), wheel);
  }, {passive:false});
  control.addEventListener("keydown", e => {
    const direction = {ArrowLeft:-1, ArrowDown:-1, ArrowRight:1, ArrowUp:1}[e.key];
    if (!direction || e.ctrlKey || e.metaKey || e.altKey) return;
    e.preventDefault();
    e.stopPropagation();
    // A key that was held while the selection changed goes on to nothing.
    if (e.repeat && keys === null) return;
    keys ??= newGesture();
    change(direction * increment(e.shiftKey), keys);
  });
  for (const event of ["keyup","blur"]) control.addEventListener(event, () => {keys = null;});
  return {control,
    update(a, now) {
      current = a;
      status = a.programmer ? "hand" : now;
      // While it is held, and until the desk has done what was sent, what is here is ahead.
      if (!drag && keys === null && (!pending || settled())) {
        pending = false;
        [lo, hi] = a.range || [a.value, a.value];
      }
      paint();
    },
    // Something else changes the values now.
    reset() {pending = false; owed = 0;},
  };
}

function valueStrip(body) {
  // Keys in here are never those of the show, see keys.js.
  const root = make("div", "values-part"), box = make("div", "value-strip");
  const empty = make("p", "none", "Select fixtures to change values.");
  root.tabIndex = -1;
  root.append(empty, box);
  body.append(root);
  const blocks = new Map(), controls = new Map();
  let shape = "", rows = [], opened, edits = 0, dragging = false;
  const poll = sheetPoll(() => "sheet/features", () => [state.opened, state.selection, edits], answer => {
    if (answer?.rows) rows = answer.rows;
  }, 500);
  function build(family, attributes) {
    const block = make("section", "strip-block"), header = make("div", "strip-heading");
    const name = featureNames[family] || "More";
    const source = make("span");
    const sendGroup = action => {
      for (const a of attributes) controls.get(a.name).reset();
      // One line, so that Go waits for one edit and not for each value.
      send([action + " only " + attributes.map(a => a.name).join(" ")], newGesture());
    };
    const home = button("Home", () => sendGroup("home"));
    const release = button("Release", () => sendGroup("sneak"));
    home.ariaLabel = "Home " + name;
    release.ariaLabel = "Release " + name;
    // For the keys of a desk layout, see keyboard.js.
    home.dataset.keys = release.dataset.keys = "Enter";
    block.ariaLabel = name;
    header.append(make("strong","",name), source, home, release);
    block.append(header);
    for (const a of attributes) {
      const item = valueControl(a, now => { dragging = now; });
      controls.set(a.name, item);
      block.append(item.control);
    }
    block.style.setProperty("--count", attributes.length);
    blocks.set(family, source);
    box.append(block);
  }
  const order = ["dimmer","pan","tilt","red","green","blue","white","cyan","magenta","yellow","cto","zoom","edge","iris","gobo","strobe"];
  const rank = a => order.includes(a.name) ? order.indexOf(a.name) : order.length;
  return {draw() {
    const active = state.selection.length > 0;
    const groups = new Map([...Object.keys(featureNames), "more"].map(name => [name, []]));
    if (active) for (const a of state.attributes) if (a.available) groups.get(a.feature || "more").push(a);
    for (const attrs of groups.values()) attrs.sort((a,b) => rank(a) - rank(b));
    const key = JSON.stringify([state.opened, state.programmers.find(p => p.chosen)?.number, state.selection,
      Array.from(groups, ([family,attrs]) => [family, attrs.map(a => [a.name,a.snap])])]);
    if (shape !== key) {
      // The focus stays in the part, so that the arrows never reach the show.
      const held = root.contains(document.activeElement) ? document.activeElement.ariaLabel : undefined;
      const scrolled = box.scrollLeft;
      shape = key;
      // What still waits to be sent was for another selection or show.
      while (waiting.at(-1)?.key?.startsWith("value ")) waiting.pop();
      dragging = false;
      box.replaceChildren();
      blocks.clear();
      controls.clear();
      for (const [family,attrs] of groups) if (attrs.length) build(family,attrs);
      empty.hidden = active;
      box.hidden = !active;
      box.scrollLeft = scrolled;
      if (held !== undefined) {
        const again = [...box.querySelectorAll("[aria-label]")].find(e => e.matches("button, [role=slider]") && e.ariaLabel === held);
        (again || root).focus({preventScroll:true});
      }
    }
    if (!active) return;
    if (opened !== state.opened) { opened = state.opened; rows = []; }
    // A drag edits all the time. The names can wait until it is over.
    if (!dragging) edits = state.edits;
    poll();
    const chosen = new Set(state.selection.map(String));
    const selected = rows.filter(r => chosen.has(r.number) || chosen.has(r.number.split(".")[0]));
    for (const [family,attrs] of groups) {
      if (!attrs.length) continue;
      const features = selected.map(r => r.features[family]).filter(Boolean);
      const first = features[0]?.source;
      const common = first && features.every(f => f.source?.id === first.id);
      const source = blocks.get(family);
      setText(source, common ? [first.number, first.name].filter(Boolean).join(" ") : "");
      source.title = source.textContent;
      for (const a of attrs) {
        const all = new Set(features.map(f => f.values[a.name]?.status));
        controls.get(a.name).update(a, Object.keys(featureStates).find(s => all.has(s)) || null);
      }
    }
  }};
}
