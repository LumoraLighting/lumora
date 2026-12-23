"use strict";
// The page holds no show data of its own. It asks for the state ten times a
// second and sends the same text commands as the terminal takes.

const $ = (id) => document.getElementById(id);
const FULL = 65535;
const MAIN = ["dimmer", "cyan", "magenta", "yellow", "white", "cto", "zoom"];
const POSITION = ["pan", "tilt"];
const COLOUR = ["cyan", "magenta", "yellow"];

let state = null;
let chosen = null; // cue number the edit fields show
const drawn = {}; // what was last put in lists that are only rebuilt on a change
const faders = new Map();
const tiles = new Map();

function make(tag, name, text) {
  const e = document.createElement(tag);
  if (name) e.className = name;
  if (text !== undefined) e.textContent = text;
  return e;
}

const submit = (id, action) => $(id).addEventListener("submit", (event) => {
  event.preventDefault();
  action();
});

// -- talking to Lumora ----------------------------------------------------

// One request at a time keeps the order. While one is on its way, a new value
// from the same movement replaces the one that waits.
const waiting = [];
let sending = false;

function send(lines, gesture = null, key = null) {
  const last = waiting[waiting.length - 1];
  if (key && last && last.key === key && last.gesture === gesture) last.lines = lines;
  else waiting.push({ lines, gesture, key });
  pump();
}

async function pump() {
  if (sending) return;
  sending = true;
  while (waiting.length) {
    const { lines, gesture } = waiting.shift();
    try {
      const response = await fetch("command", {
        method: "POST",
        body: JSON.stringify({ lines, gesture }),
      });
      if (!response.ok) throw new Error(response.status);
      const result = await response.json();
      say(result.error || result.reply || "", Boolean(result.error));
    } catch {
      waiting.length = 0;
      say("Not sent. Lumora is not answering.", true);
    }
  }
  sending = false;
}

function say(text, error) {
  $("reply").textContent = text;
  $("reply").classList.toggle("error", error);
}

const run = (...lines) => send(lines);
const newGesture = () => Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);

let known = 0; // number of the state that is shown
async function poll() {
  try {
    // Only what has changed comes, unless Lumora does not know what is here.
    const response = await fetch(`state?since=${known}`, { signal: AbortSignal.timeout(3000) });
    const news = await response.json();
    if (news.error) throw new Error(news.error);
    if (news.whole) state = news.whole;
    else {
      state = { ...state, ...news.set };
      if (Object.keys(news.units).length) state.units = Object.assign([...state.units], news.units);
    }
    known = news.count;
    heard = performance.now();
    draw();
    alertText(state.problem ? `Output problem: ${state.problem}` : "");
  } catch (e) {
    // The engine goes on without the desk.
    alertText("No contact with Lumora. What you see may be out of date. If it has stopped in the terminal, start it again with the same show.");
    console.warn(e);
  }
  setTimeout(poll, 100);
}

function alertText(text) {
  if ($("alert").textContent !== text) $("alert").textContent = text;
  $("alert").hidden = !text;
}

// -- units ----------------------------------------------------------------

const svg = (tag, attributes) => {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attributes)) e.setAttribute(k, v);
  return e;
};

function tile(number) {
  const e = make("button", "unit");
  const art = svg("svg", { viewBox: "0 0 100 78", "aria-hidden": "true" });
  const beam = svg("polygon", {});
  const pool = svg("ellipse", {});
  const lens = svg("circle", { class: "lens", cx: 50, cy: 12, r: 7 });
  const grid = svg("g", {});
  art.append(beam, pool, lens, grid);
  const label = make("span", "label");
  const level = make("span", "level");
  label.append(make("b", "", number), level);
  e.append(art, label);
  e.addEventListener("click", (event) => pick(number, event.shiftKey));
  $("units").append(e);
  return { e, beam, pool, lens, level, grid, cells: [] };
}

function drawUnits(units) {
  const numbers = units.map((u) => u.number).join();
  if (numbers !== drawnUnits) {
    // In order of number, wherever a new one belongs.
    drawnUnits = numbers;
    tiles.clear();
    $("units").replaceChildren();
  }
  units.forEach(drawUnit);
}
let drawnUnits = "";

function drawUnit(unit) {
  const number = unit.number;
  if (!tiles.has(number)) tiles.set(number, tile(number));
  const t = tiles.get(number);
  const v = (name, other = 0) => (unit.levels[name] ?? other) / FULL;
  const colour = colourOf(unit.levels);
  // The beam lands where the dot is on the pan and tilt pad.
  const x = 14 + 72 * v("pan", FULL / 2);
  const y = 68 - 32 * v("tilt", FULL / 2);
  const r = 5 + 14 * v("zoom", FULL / 2);
  const dimmer = v("dimmer");
  const light = dimmer > 0 ? 0.15 + 0.85 * dimmer : 0;
  t.beam.setAttribute("points", `47,14 53,14 ${x + r},${y} ${x - r},${y}`);
  t.beam.style.fill = t.pool.style.fill = colour;
  t.beam.style.opacity = light * 0.4;
  t.pool.setAttribute("cx", x);
  t.pool.setAttribute("cy", y);
  t.pool.setAttribute("rx", r);
  t.pool.setAttribute("ry", r * 0.4);
  t.pool.style.opacity = light;
  t.lens.style.fill = dimmer > 0 ? colour : "";
  const wheel = v("colour_wheel_1") > 0 || v("colour_wheel_2") > 0;
  t.lens.classList.toggle("wheel", wheel);
  t.e.title = `${typeLabel(unit.type)}${wheel ? ". A colour wheel is in use. Its colour is not shown." : ""}`;
  t.level.textContent = `${Math.round(dimmer * 100)}%`;
  t.e.classList.toggle("held", unit.programmer);
  const some = unit.cells.some((c) => c.selected);
  t.e.setAttribute("aria-pressed", unit.selected ? "true" : some ? "mixed" : "false");
  drawCells(t, unit);
}

// Colour mixing on a white source, with the warm filter on top. `light` dims it
// for cells, which are drawn without a beam.
function colourOf(levels, light = 1) {
  const v = (name) => (levels[name] ?? 0) / FULL;
  const warm = [0, 0.28, 0.58];
  const inked = COLOUR.some((c) => c in levels);
  const rgb = COLOUR.map((c, i) => {
    // White LEDs alone are dark until they are turned up.
    const mixed = inked || !("white" in levels) ? (1 - v(c)) * (1 - warm[i] * v("cto")) : 0;
    return Math.round(255 * light * Math.min(1, mixed + v("white")));
  });
  return `rgb(${rgb.join(" ")})`;
}

const cellColour = (unit, cell) => {
  const light = ((unit.levels.dimmer ?? FULL) / FULL) * ((cell.levels.dimmer ?? FULL) / FULL);
  return light > 0 ? colourOf(cell.levels, 0.15 + 0.85 * light) : "#060b1b";
};

// A unit with cells is drawn as its cells, up to 16 in a row.
function drawCells(t, unit) {
  const n = unit.cells.length;
  for (const e of [t.beam, t.pool, t.lens]) e.style.display = n ? "none" : "";
  if (t.cells.length !== n) {
    const across = Math.min(n, 16);
    const rows = Math.ceil(n / across) || 1;
    const [w, h] = [92 / across, Math.min(60 / rows, 40)];
    t.cells = unit.cells.map((_, i) => svg("rect", {
      class: "cell",
      x: 4 + w * (i % across) + 0.5,
      y: 40 - (h * rows) / 2 + h * Math.floor(i / across) + 0.5,
      width: w - 1,
      height: h - 1,
    }));
    t.grid.replaceChildren(...t.cells);
  }
  unit.cells.forEach((cell, i) => {
    t.cells[i].style.fill = cellColour(unit, cell);
    t.cells[i].classList.toggle("on", cell.selected);
  });
}

// Buttons for the cells of the units that are selected.
function drawBars(units) {
  const shown = units.filter((u) => u.cells.length && (u.selected || u.cells.some((c) => c.selected)));
  $("cells").hidden = !shown.length;
  $("all-cells").disabled = !shown.some((u) => u.selected);
  list("bars", shown.map((u) => [u.number, ...u.cells.map((c) => c.number)]), ([number, ...cells]) => {
    const row = make("div", "bar");
    row.setAttribute("role", "group");
    row.setAttribute("aria-label", `Unit ${number}`);
    const whole = make("button", "whole", number);
    whole.title = "The whole unit";
    whole.addEventListener("click", () => choosing((now) => [...now.filter((s) => unitOf(s) !== number), number]));
    row.append(whole, ...cells.map((c) => {
      const b = make("button", "cell", c);
      b.setAttribute("aria-label", `Cell ${number}.${c}`);
      b.addEventListener("click", (event) => pickCell(number, c, event.shiftKey));
      return b;
    }));
    return row;
  });
  shown.forEach((unit, i) => {
    const [whole, ...cells] = $("bars").children[i].children;
    whole.setAttribute("aria-pressed", unit.selected);
    unit.cells.forEach((cell, k) => {
      cells[k].style.setProperty("--light", cellColour(unit, cell));
      cells[k].classList.toggle("held", cell.programmer);
      cells[k].setAttribute("aria-pressed", unit.selected || cell.selected);
    });
  });
}

const unitOf = (selected) => Number(String(selected).split(".")[0]);

function choosing(change) {
  // Two quick clicks must both count, before the next state arrives.
  state.selection = change([...state.selection]);
  run(state.selection.length ? `f ${state.selection.join(" ")}` : "f none");
}

let lastCell = null;
function pickCell(number, cell, range) {
  const name = `${number}.${cell}`;
  const unit = state.units.find((u) => u.number === number);
  let picked = [name];
  if (range && lastCell?.number === number) {
    const [a, b] = [lastCell.cell, cell].sort((x, y) => x - y);
    const between = unit.cells.map((c) => c.number).filter((c) => c >= a && c <= b);
    picked = between.map((c) => `${number}.${c}`);
  }
  lastCell = { number, cell };
  choosing((now) => {
    // From the whole unit, the first click chooses just that cell.
    const others = now.filter((s) => s !== number);
    if (!range && others.includes(name)) return others.filter((s) => s !== name);
    return [...others, ...picked.filter((p) => !others.includes(p))];
  });
}

const typeLabel = (name) => state.types.find((t) => t.name === name)?.label ?? name;

let lastPicked = null;
function pick(number, range) {
  if (!state) return;
  // The whole unit takes the place of its cells.
  const same = (s) => s !== number && unitOf(s) === number;
  let now = state.selection.filter((s) => !same(s));
  if (range && lastPicked !== null) {
    const [a, b] = [Math.min(number, lastPicked), Math.max(number, lastPicked)];
    const between = state.units.map((u) => u.number).filter((n) => n >= a && n <= b);
    now = now.filter((s) => typeof s === "number" || !between.includes(unitOf(s)));
    now = now.concat(between.filter((n) => !now.includes(n)));
  } else if (now.includes(number)) now = now.filter((n) => n !== number);
  else now.push(number);
  lastPicked = number;
  choosing(() => now);
}

// -- values ---------------------------------------------------------------

const title = (name) => {
  const words = name.replaceAll("_", " ");
  return name === "cto" ? "CTO" : words[0].toUpperCase() + words.slice(1);
};

// A fader. `lines` turns its position into commands and `show` into text.
function slider(name, key, range, lines, show) {
  const e = make("label", "fader");
  const input = make("input");
  const out = make("output");
  Object.assign(input, { type: "range", ...range });
  e.append(make("span", "", name), input, out);
  const f = { e, input, out, gesture: null, until: 0 };
  input.addEventListener("input", () => {
    f.gesture ??= newGesture();
    f.until = performance.now() + 400;
    out.textContent = show(Number(input.value));
    send(lines(Number(input.value)), f.gesture, key);
  });
  // A drag that ends where it began gives no change event.
  for (const end of ["change", "pointerup", "pointercancel", "blur"])
    input.addEventListener(end, () => { f.gesture = null; });
  // Do not pull the handle out of the hand.
  f.free = () => f.gesture === null && performance.now() >= f.until;
  f.set = (value, text) => {
    if (!f.free()) return;
    input.value = value;
    out.textContent = text ?? show(value);
  };
  return f;
}

const percent = (v) => `${Math.round(v)}%`;

// Stepped attributes, such as wheels, are set as the DMX value in the chart
// from the maker. The others are in percent.
function fader({ name, snap }) {
  const f = snap
    ? slider(title(name), name, { min: 0, max: 255, step: 1 }, (v) => [`${name} dmx ${v}`], (v) => `dmx ${v}`)
    : slider(title(name), name, { min: 0, max: 100, step: 0.1 }, (v) => [`${name} ${v}`], percent);
  const place = POSITION.includes(name) ? "position-faders" : MAIN.includes(name) ? "main-faders" : "more-faders";
  $(place).append(f.e);
  if (name === "dimmer") $(place).append($("colour-row"));
  return f;
}

function drawFader(attribute, enabled) {
  const { name, snap, value, mixed, programmer, available } = attribute;
  if (faders.has(name) && faders.get(name).snap !== snap) {
    // Another type has a wheel where the last one had a fader.
    if (name === "dimmer") $("light").prepend($("colour-row"));
    faders.get(name).e.remove();
    faders.delete(name);
  }
  if (!faders.has(name)) faders.set(name, Object.assign(fader(attribute), { snap }));
  const f = faders.get(name);
  f.e.hidden = !available;
  f.input.disabled = !enabled;
  f.e.classList.toggle("held", programmer);
  const shown = snap ? value >> 8 : (value / FULL) * 100;
  f.set(shown, !enabled ? "" : mixed ? "mixed" : undefined);
}

// -- effects --------------------------------------------------------------

const inks = (hex) => COLOUR.map((name, i) =>
  [name, ((1 - parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16) / 255) * 100).toFixed(1)]);
const hexOf = (level) => "#" + COLOUR
  .map((c) => Math.round(255 * (1 - level(c))).toString(16).padStart(2, "0")).join("");

// Pan with tilt, and the three inks, are handled as one effect.
const TOGETHER = { circle: ["Circle", POSITION], colour: ["Colour", COLOUR] };

function drawEffectChoice(attributes) {
  const moves = attributes.filter((a) => a.moves && a.available).map((a) => a.name);
  if (drawn.moves === moves.join()) return;
  drawn.moves = moves.join();
  const before = $("effect-on").value;
  $("effect-on").replaceChildren();
  const has = (names) => names.every((n) => moves.includes(n));
  const first = ["dimmer", "colour", "circle", "pan", "tilt"];
  const rest = moves.filter((n) => !first.includes(n));
  for (const name of [...first, ...rest]) {
    const group = TOGETHER[name];
    if (group ? !has(group[1]) : !moves.includes(name)) continue;
    const o = make("option", "", group ? group[0] : title(name));
    o.value = name;
    $("effect-on").append(o);
  }
  const kept = [...$("effect-on").options].some((o) => o.value === before);
  if (kept) $("effect-on").value = before;
  else chooseEffect();
}

function chooseEffect() {
  const on = $("effect-on").value;
  const position = on === "circle" || POSITION.includes(on);
  $("effect-to-row").hidden = on === "colour";
  $("effect-colour-row").hidden = on !== "colour";
  $("effect-to-name").textContent = position ? "size" : "to";
  $("effect-to").value = position ? 20 : 0;
  for (const b of $("new-effect").querySelectorAll("button")) b.hidden = on === "circle" && b.value !== "wave";
  $("new-effect").querySelector("[value=wave]").textContent = on === "circle" ? "Start" : "Wave";
}

function effectLines(shape, on, to) {
  if (on === "circle") return [`circle ${to}`];
  if (on === "colour") return inks(to).map(([name, v]) => `${shape} ${name} ${v}`);
  return [`${shape} ${on} ${to}`];
}

// The speed fader covers 0.5 to 300 BPM in even steps for the ear.
const toBpm = (v) => {
  const bpm = 0.5 * 600 ** (v / 1000);
  return bpm < 10 ? Number(bpm.toFixed(1)) : Math.round(bpm);
};
const fromBpm = (bpm) => (1000 * Math.log(Math.max(bpm, 0.5) / 0.5)) / Math.log(600);

function addPace(row, beats) {
  const o = make("option", "", `Every ${beats === 1 ? "beat" : `${beats} beats`}`);
  o.value = beats;
  row.pace.append(o);
}

const effectRows = new Map();
function effectRow(on, attributes) {
  const position = on === "circle" || POSITION.includes(on);
  const row = { shape: "wave", e: make("div", "effect") };
  row.name = make("span");
  if (on === "colour") {
    const label = make("label", "", "To ");
    const input = make("input");
    input.type = "color";
    row.until = 0;
    row.gesture = null;
    input.addEventListener("input", () => {
      row.gesture ??= newGesture();
      row.until = performance.now() + 400;
      send(effectLines(row.shape, on, input.value), row.gesture, "effect colour");
    });
    for (const end of ["change", "blur"]) input.addEventListener(end, () => { row.gesture = null; });
    label.append(input);
    row.to = {
      e: label,
      set: (hex) => {
        if (row.gesture === null && performance.now() > row.until && input.value !== hex) input.value = hex;
      },
    };
  } else {
    row.to = slider(position ? "Size" : "To", `effect ${on}`, { min: position ? 1 : 0, max: 100, step: 0.5 },
      (v) => effectLines(row.shape, on, v), percent);
  }
  const each = (word, v) => attributes.map((a) => `${word} ${a} ${v}`);
  row.speed = slider("Speed", `speed ${on}`, { min: 0, max: 1000, step: 1 },
    (v) => each("speed", toBpm(v)), (v) => `${toBpm(v)} BPM`);
  row.pace = make("select");
  row.pace.setAttribute("aria-label", "Follow the tempo");
  const own = make("option", "", "Own speed");
  own.value = 0;
  row.pace.append(own);
  for (const n of [1, 2, 4, 8, 16, 32]) addPace(row, n);
  row.pace.addEventListener("change", () => {
    const beats = Number(row.pace.value);
    send(beats ? each("beats", beats) : each("speed", toBpm(Number(row.speed.input.value))));
  });
  row.spread = slider("Spread", `spread ${on}`, { min: 0, max: 400, step: 5 }, (v) => each("spread", v), percent);
  const stop = make("button", "", "Stop");
  stop.addEventListener("click", () => run(...attributes.map((a) => `stop ${a}`)));
  row.e.append(row.name, row.to.e, row.pace, row.speed.e, row.spread.e, stop);
  $("running").append(row.e);
  return row;
}

function drawEffects(attributes, enabled) {
  drawEffectChoice(attributes);
  for (const e of $("new-effect").elements) e.disabled = !enabled;
  const found = new Map(attributes.filter((a) => a.effect).map((a) => [a.name, a.effect]));
  const shown = new Map();
  for (const [on, [, names]] of Object.entries(TOGETHER)) {
    if (!names.every((n) => found.has(n))) continue;
    shown.set(on, names);
  }
  for (const name of found.keys())
    if (![...shown.values()].some((names) => names.includes(name))) shown.set(name, [name]);
  for (const [on, row] of effectRows) row.e.hidden = !shown.has(on);
  for (const [on, names] of shown) {
    if (!effectRows.has(on)) effectRows.set(on, effectRow(on, names));
    const row = effectRows.get(on);
    const effect = found.get(names[0]);
    row.shape = effect.name;
    row.name.textContent = on === "circle" ? "Circle" : `${TOGETHER[on]?.[0] ?? title(on)} ${effect.name}`;
    row.to.set(on === "colour" ? hexOf((c) => found.get(c).to / 100) : effect.to);
    const pace = effect.beats ?? 0;
    if (![...row.pace.options].some((o) => Number(o.value) === pace)) addPace(row, pace);
    if (document.activeElement !== row.pace || row.paceShown !== pace) row.pace.value = pace;
    row.paceShown = pace;
    row.speed.input.disabled = pace > 0;
    row.speed.set(fromBpm(effect.bpm), pace ? "tempo" : `${Number(effect.bpm.toFixed(1))} BPM`);
    row.spread.set(effect.spread);
  }
}

$("effect-on").addEventListener("change", chooseEffect);
$("new-effect").addEventListener("submit", (event) => {
  event.preventDefault();
  const on = $("effect-on").value;
  const to = on === "colour" ? $("effect-colour").value : $("effect-to").value.trim();
  run(...effectLines(event.submitter?.value ?? "wave", on, to));
});

let padGesture = null;
let padUntil = 0;
function movePad(event) {
  const box = $("pad").getBoundingClientRect();
  const part = (v) => Math.min(1, Math.max(0, v));
  const pan = part((event.clientX - box.left) / box.width);
  const tilt = part(1 - (event.clientY - box.top) / box.height);
  placeDot(pan, tilt);
  padUntil = performance.now() + 400;
  send([`pan ${(pan * 100).toFixed(2)}`, `tilt ${(tilt * 100).toFixed(2)}`], padGesture, "pad");
}
function placeDot(pan, tilt) {
  $("dot").style.left = `${pan * 100}%`;
  $("dot").style.top = `${(1 - tilt) * 100}%`;
}
$("pad").addEventListener("pointerdown", (event) => {
  if (!state?.selection.length || event.button !== 0) return;
  $("pad").setPointerCapture(event.pointerId);
  padGesture = newGesture();
  movePad(event);
});
$("pad").addEventListener("pointermove", (event) => { if (padGesture !== null) movePad(event); });
for (const end of ["pointerup", "pointercancel"]) $("pad").addEventListener(end, () => { padGesture = null; });

let colourGesture = null;
let colourUntil = 0;
$("colour").addEventListener("input", (event) => {
  colourGesture ??= newGesture();
  colourUntil = performance.now() + 400;
  send(inks(event.target.value).map((ink) => ink.join(" ")), colourGesture, "colour");
});
for (const end of ["change", "blur"]) $("colour").addEventListener(end, () => { colourGesture = null; });

// -- lists ----------------------------------------------------------------

// Rebuild a list only when it changed, so buttons do not vanish under a click.
function list(id, data, build) {
  const text = JSON.stringify(data);
  if (drawn[id] === text) return;
  drawn[id] = text;
  const focused = [...$(id).children].findIndex((c) => c.contains(document.activeElement));
  $(id).replaceChildren(...data.map(build));
  if (focused >= 0) {
    const c = $(id).children[focused];
    (c?.matches("button") ? c : c?.querySelector("button"))?.focus();
  }
}

const NORMAL = 5;
const listName = (l) => l.name ?? `List ${l.number}`;
const theList = () => state.lists.find((l) => l.chosen);
const listRows = new Map();

// Rows stay, because a level may be under a finger.
function drawLists(lists) {
  $("lists").hidden = lists.length < 2;
  for (const [n, row] of listRows)
    if (!lists.some((l) => l.number === n)) {
      row.e.remove();
      listRows.delete(n);
    }
  lists.forEach((l, i) => {
    let row = listRows.get(l.number);
    if (!row) {
      row = listRow(l.number);
      listRows.set(l.number, row);
      $("lists").insertBefore(row.e, $("lists").children[i] ?? null);
    }
    row.draw(l);
  });
}

function listRow(n) {
  const e = make("li");
  const choose = make("button", "choose");
  const name = make("b");
  const cue = make("span");
  choose.append(name, cue);
  choose.addEventListener("click", () => run(`list ${n}`));
  const go = make("button", "go", "Go");
  go.addEventListener("click", () => run(`g ${n}`));
  const release = make("button", "", "Release");
  release.addEventListener("click", () => run(`r ${n}`));
  const level = slider("Level", `level ${n}`, { min: 0, max: 100, step: 0.5 }, (v) => [`level ${v} ${n}`], percent);
  e.append(choose, go, release, level.e);
  const draw = (l) => {
    const called = listName(l);
    let now = l.active ? `Cue ${l.cue ?? "deleted"}${l.cue_name ? ` ${l.cue_name}` : ""}` : l.empty ? "No cues yet" : "Off";
    if (l.priority !== NORMAL) now += `, priority ${l.priority}`;
    if (l.follow_left !== null) now += `, next in ${l.follow_left.toFixed(1)} s`;
    if (name.textContent !== called) {
      name.textContent = called;
      go.setAttribute("aria-label", `Go in ${called}`);
      release.setAttribute("aria-label", `Release ${called}`);
      level.input.setAttribute("aria-label", `Level of ${called}`);
    }
    if (cue.textContent !== now) cue.textContent = now;
    choose.setAttribute("aria-pressed", l.chosen);
    e.classList.toggle("live", l.active);
    go.disabled = !l.can_go;
    release.disabled = !l.active;
    level.set(l.level);
    level.e.classList.toggle("held", l.level < 100);
  };
  return { e, draw };
}

const seconds = (n) => `${Number(n.toFixed(2))} s`;

const duration = (up, down, delay) =>
  (up === down ? seconds(up) : `${seconds(up)} up, ${seconds(down)} down`) + (delay ? ` after ${seconds(delay)}` : "");

// Times for a part of the values in a cue. Single attributes can get one with a
// command, and then have a row as well.
const PARTS = ["dimmer", "position", "colour", "beam"];
function drawOwnTimes(cue) {
  const has = Object.keys({ ...cue.times, ...cue.shifts }).filter((name) => name !== "all");
  const names = new Set([...PARTS, ...has]);
  $("own-times").replaceChildren(...[...names].map((name) => {
    const row = make("tr");
    row.dataset.name = name;
    const head = make("th", "", title(name));
    head.scope = "row";
    row.append(head);
    ["up", "down", "delay", "shift"].forEach((what, i) => {
      const input = make("input");
      input.inputMode = "decimal";
      input.autocomplete = "off";
      input.setAttribute("aria-label", `${title(name)} ${what}`);
      input.value = (what === "shift" ? cue.shifts[name]?.time : cue.times[name]?.[i]) ?? "";
      const cell = make("td");
      cell.append(input);
      row.append(cell);
    });
    return row;
  }));
  if (has.length) $("own").open = true;
}

// What the rows say, for the ones that differ from the cue.
function ownTimeLines(cue) {
  const lines = [];
  for (const row of $("own-times").children) {
    const { name } = row.dataset;
    const old = cue.times[name];
    let [up, down, delay] = [...row.querySelectorAll("input")].slice(0, 3).map((input) => input.value.trim());
    if (!up && !down && !delay) {
      if (old) lines.push(`time ${number()} ${name} off`);
      continue;
    }
    // One that is left out is as in the cue, but down is as up if that is given.
    down ||= up || $("down").value.trim() || String(cue.time?.[1] ?? state.default_time);
    up ||= $("up").value.trim() || String(cue.time?.[0] ?? state.default_time);
    delay ||= $("delay").value.trim() || "0";
    if (`${up} ${down} ${delay}` !== old?.join(" ")) lines.push(`time ${number()} ${name} ${up} ${down} ${delay}`);
  }
  return lines;
}

const sameUnits = (a, b) => a.length === b.length && a.every((unit, i) => String(unit) === String(b[i]));

const shiftOrder = (cue) => Object.values(cue.shifts)[0]?.from ?? "start";

// "again" is for shifts that only get other units.
function shiftLines(cue, again = false) {
  const lines = [];
  // Shifts can have different orders. They keep them unless another is chosen.
  const from = $("shift-from").value;
  const turned = from !== shiftOrder(cue);
  const fields = [["all", $("shift")], ...[...$("own-times").children].map((row) => [row.dataset.name, [...row.querySelectorAll("input")][3]])];
  for (const [name, input] of fields) {
    const old = cue.shifts[name];
    const time = input.value.trim();
    const words = `shift ${number()}${name === "all" ? "" : ` ${name}`}`;
    if (!time && old) lines.push(`${words} off`);
    if (time && (again || time !== String(old?.time) || turned)) lines.push(`${words} ${time}${turned || !old ? ` ${from}` : ""}`);
  }
  return lines;
}

const SHIFTED = { start: "", reverse: " in reverse", middle: " from the middle", ends: " from the ends" };

function cueRow(cue) {
  const row = make("li");
  const b = make("button", cue.current ? "current" : cue.next ? "next" : "");
  const [up, down, delay] = cue.time ?? [state.default_time, state.default_time, 0];
  let time = duration(up, down, delay);
  for (const [name, own] of Object.entries(cue.times)) time += `, ${name.replaceAll("_", " ")} ${duration(...own)}`;
  for (const [name, { time: late, from, units }] of Object.entries(cue.shifts))
    time += `, ${name === "all" ? "" : `${name.replaceAll("_", " ")} `}shifted ${seconds(late)} over ${units.length} units${SHIFTED[from]}`;
  if (cue.mib) time += ", move in black";
  if (cue.follow !== null) time += `, next cue at ${seconds(cue.follow)}`;
  const about = make("div");
  if (cue.name) about.append(make("span", "name", cue.name));
  if (cue.tempo !== null) time += `, ${cue.tempo} BPM`;
  about.append(make("span", "time", time));
  b.append(make("b", "", cue.number), about,
    make("span", "mark", cue.current ? "Live" : cue.next ? "Next" : ""));
  b.setAttribute("aria-pressed", cue.number === chosen);
  b.addEventListener("click", () => choose(cue));
  row.append(b);
  return row;
}

function choose(cue) {
  chosen = cue.number;
  $("cue-number").value = cue.number;
  const [up, down, delay] = cue.time ?? [state.default_time, state.default_time, 0];
  $("up").value = up;
  $("down").value = down;
  $("delay").value = delay;
  $("shift").value = cue.shifts.all?.time ?? "";
  $("shift-from").value = shiftOrder(cue);
  $("mib").checked = cue.mib;
  drawOwnTimes(cue);
  $("follow").value = cue.follow ?? "";
  $("cue-tempo").value = cue.tempo ?? "";
  $("cue-name").value = cue.name ?? "";
  draw();
}

// "1" and "1.0" are the same cue.
const cueCalled = (number) =>
  state?.cues.find((c) => number !== "" && Number(c.number) === Number(number));

// -- patch ----------------------------------------------------------------

// Suggest the next free unit and address until something else is typed.
const typed = { "patch-unit": false, "patch-at": false };
for (const id of Object.keys(typed)) $(id).addEventListener("input", () => { typed[id] = $(id).value.trim() !== ""; });

const RIGHTS = { play: "run cues and tempo", values: "set values", master: "use master and blackout" };
const STATES = { off: "Off", starting: "Starting", waiting: "Waiting for its program", running: "Running", stopped: "Stopped" };

function drawInstalled(plugins) {
  $("installed-plugins").hidden = !plugins.length;
  list("installed", plugins, (p) => {
    const row = make("li");
    // One that has stopped can be tried again, or turned off.
    const button = (text, word) => {
      const b = make("button", "", text);
      b.type = "button";
      b.setAttribute("aria-label", `${text} ${p.name}`);
      b.addEventListener("click", () => run(`plugin ${p.name} ${word}`));
      return b;
    };
    const buttons = make("div", "row");
    if (p.may && (!p.on || p.state === "stopped")) buttons.append(button(p.on ? "Turn on again" : "Turn on", "on"));
    if (p.on) buttons.append(button("Turn off", "off"));
    const may = p.may?.map((r) => RIGHTS[r]).join(", ") || "only look";
    const about = make("div");
    about.append(make("p", "", p.about ?? ""));
    if (p.may) about.append(make("p", "may", `It may ${may}.`));
    if (p.why) about.append(make("p", "why", `${p.why[0].toUpperCase()}${p.why.slice(1)}`));
    row.append(make("b", "", p.name), make("span", p.state, STATES[p.state]), about, buttons);
    return row;
  });
}

function drawOutputs({ outputs, only_to: only }) {
  list("output-list", outputs, ([from, to, places]) => {
    const row = make("li");
    const where = make("div");
    for (const place of places) where.append(make("p", "", place));
    if (!places.length) where.append(make("p", "off", "Not sent"));
    row.append(make("b", "", from === to ? `Universe ${from}` : `Universes ${from} to ${to}`), where);
    return row;
  });
  $("output-note").hidden = !only && outputs.length > 0;
  $("output-note").textContent = only
    ? `For now everything goes to ${only} only, because Lumora was started with --unicast.`
    : "There are no universes yet. Patch some units first.";
}

function drawPatch({ types, units }) {
  const type = importedType ?? $("patch-type").value;
  list("patch-type", types, (t) => {
    const o = make("option", "", `${t.label} (${t.channels} ch)`);
    o.value = t.name;
    return o;
  });
  // A new list forgets what was chosen. One that was just imported is next.
  if (types.some((t) => t.name === type)) {
    $("patch-type").value = type;
    importedType = null;
  }
  const starts = (u) => [[u.universe, u.address], ...u.more];
  list("patched", units.map((u) => [u.number, starts(u).map((at) => at.join(".")).join(" + "), u.type]), ([number, at, type]) => {
    const row = make("li");
    row.append(make("b", "", number), make("span", "", at), make("span", "", typeLabel(type)));
    return row;
  });
  $("patch-note").textContent = units.length
    ? "To change a unit, enter its number with the new type and address."
    : "There are no units yet. Choose a type and patch some to begin.";
  if (!units.length && !drawn.empty) $("patch").open = true;
  drawn.empty = !units.length;
  $("unpatch").disabled = !units.some((u) => u.selected);
  const parts = (name) => types.find((t) => t.name === name)?.parts ?? [1];
  const suggest = (id, value) => { if (!typed[id] && document.activeElement !== $(id)) $(id).value = value; };
  suggest("patch-unit", Math.max(0, ...units.map((u) => u.number)) + 1);
  // After the last channel in use, or in the next universe if it is too long. If
  // the type has more start addresses, each part of the units comes after the
  // part before it.
  let [universe, address] = [1, 1];
  for (const u of units) {
    starts(u).forEach(([own, at], i) => {
      const next = at + parts(u.type)[i];
      if (own > universe || (own === universe && next > address)) [universe, address] = [own, next];
    });
  }
  const chosen = parts($("patch-type").value);
  const count = Math.min(512, Math.max(1, Math.floor(Number($("patch-count").value)) || 1));
  const free = chosen.map((channels) => {
    let first;
    for (let i = 0; i < count; i++) {
      if (address + channels - 1 > 512) [universe, address] = [universe + 1, 1];
      first ??= `${universe}.${address}`;
      address += channels;
    }
    return first;
  });
  const several = chosen.length > 1;
  $("patch-at-name").textContent = several
    ? `${chosen.length} start addresses, for ${chosen.join(" and ")} channels`
    : "Universe and address";
  $("patch-at").classList.toggle("several", several);
  suggest("patch-at", free.join(" "));
}

for (const id of ["patch-type", "patch-count"]) $(id).addEventListener("input", () => {
  // Another type may have another number of start addresses.
  if (id === "patch-type") typed["patch-at"] = false;
  if (state) drawPatch(state);
});

let importedType = null;

async function sendFile(path) {
  try {
    const response = await fetch(path, { method: "POST", body: $("gdtf-file").files[0] });
    if (response.status === 413) return { error: "The file is too large." };
    if (!response.ok) throw new Error(response.status);
    return await response.json();
  } catch {
    return { error: "The file was not read. Choose it again." };
  }
}

function importResult(text, notes = [], error = false) {
  const about = make("ul");
  about.append(...notes.map((n) => make("li", "", `${n}.`)));
  $("import-result").replaceChildren(text, ...(notes.length ? [about] : []));
  $("import-result").classList.toggle("error", error);
}

$("gdtf-file").addEventListener("change", async () => {
  const button = $("import").querySelector("button");
  button.disabled = $("gdtf-modes").hidden = true;
  const file = $("gdtf-file").files[0];
  if (!file) return importResult("");
  importResult("Reading the file.");
  const result = await sendFile("gdtf");
  if (file !== $("gdtf-file").files[0]) return; // Another one was chosen.
  if (result.error) return importResult(result.error, [], true);
  $("gdtf-mode").replaceChildren(...result.modes.map((mode, i) => {
    const o = make("option", "", `${mode.name} (${mode.problem ?? `${mode.channels} ch`})`);
    o.value = i;
    o.disabled = Boolean(mode.problem);
    return o;
  }));
  const usable = result.modes.findIndex((m) => !m.problem);
  $("gdtf-modes").hidden = false;
  if (usable < 0) return importResult("Lumora cannot use any of the modes in this file. The list says why.", [], true);
  $("gdtf-mode").value = usable;
  button.disabled = false;
  importResult("");
});

submit("import", async () => {
  const button = $("import").querySelector("button");
  button.disabled = true;
  const result = await sendFile(`gdtf?mode=${$("gdtf-mode").value}`);
  button.disabled = false;
  if (result.error) return importResult(result.error, [], true);
  importedType = result.type;
  importResult(`Imported ${result.label}, ${result.channels} channels. It is chosen above, ready to patch.`, result.notes);
});

// 1, 2, 3, 7 becomes "1-3" and "7".
function runs(numbers) {
  const out = [];
  for (const n of [...numbers].sort((a, b) => a - b)) {
    const last = out[out.length - 1];
    if (last && last[1] === n - 1) last[1] = n;
    else out.push([n, n]);
  }
  return out.map(([a, b]) => `${a}-${b}`);
}

// -- drawing --------------------------------------------------------------

function draw() {
  const s = state;
  $("file").textContent = `${s.file ?? "Example show"}${s.saved ? "" : ", not saved"}`;
  $("output").textContent = s.sending ? "Sending to lights" : "Dry run, nothing is sent";
  $("output").classList.toggle("sending", s.sending);
  drawUnits(s.units);
  drawBars(s.units);
  drawPatch(s);
  drawInstalled(s.installed);
  drawOutputs(s);
  const plugins = s.plugins.map(([name, n]) => `${name} sets ${n} value${n === 1 ? "" : "s"}`);
  $("plugins").textContent = plugins.join(", ");
  $("plugins").hidden = !plugins.length;
  $("plugins").title = "Plugins override the cues. To put one out: plugin NAME off";
  master.set(s.master);
  master.e.classList.toggle("held", s.master < 100);
  $("blackout").textContent = s.blackout ? "Blackout is on" : "Blackout";
  $("blackout").setAttribute("aria-pressed", s.blackout);

  const enabled = s.selection.length > 0;
  $("values").classList.toggle("off", !enabled);
  const cells = s.selection.filter((n) => typeof n === "string").length;
  const count = (n, what) => (n ? [`${n} ${what}${n === 1 ? "" : "s"}`] : []);
  const chosenUnits = [...count(s.selection.length - cells, "unit"), ...count(cells, "cell")].join(" and ");
  $("values-title").textContent = enabled ? `Values for ${chosenUnits}` : "Select units to set values";
  const has = (name) => s.attributes.some((a) => a.name === name && a.available);
  $("position").hidden = !POSITION.some(has);
  $("values").classList.toggle("no-position", $("position").hidden);
  $("colour-row").hidden = !COLOUR.every(has);
  for (const [name, f] of faders) if (!has(name)) f.e.hidden = true;
  const place = (a) => (MAIN.includes(a.name) ? MAIN.indexOf(a.name) : MAIN.length);
  [...s.attributes].sort((a, b) => place(a) - place(b)).forEach((a) => drawFader(a, enabled));
  const level = (name) => (s.attributes.find((a) => a.name === name)?.value ?? 0) / FULL;
  if (padGesture === null && performance.now() > padUntil) placeDot(level("pan"), level("tilt"));
  drawEffects(s.attributes, enabled);
  $("colour").disabled = !enabled;
  if (colourGesture === null && performance.now() > colourUntil) {
    const colour = hexOf(level);
    if ($("colour").value !== colour) $("colour").value = colour;
  }
  $("values").classList.toggle("busy", s.programmer > 0);
  $("programmer").textContent = s.programmer ? "Your values override the cues" : "";
  $("clear").disabled = !s.programmer;

  list("groups", s.groups, (g) => {
    const b = make("button", "", g.name);
    b.title = `Units ${g.units.join(" ")}`;
    b.addEventListener("click", () => run(`f ${g.name}`));
    return b;
  });
  list("presets", s.presets, (name) => {
    const b = make("button", "", name);
    b.addEventListener("click", () => run(`use ${name}`));
    return b;
  });
  drawLists(s.lists);
  const here = theList();
  const several = s.lists.length > 1;
  $("cues-title").textContent = several ? `Cues in ${listName(here)}` : "Cues";
  $("delete-list").disabled = here.number === 1;
  $("priority-name").textContent = `Priority of ${listName(here)}`;
  if (document.activeElement !== $("priority")) $("priority").value = here.priority;
  if (drawn.list !== here.number) {
    // The cue that was chosen is one of another list.
    if (drawn.list !== undefined) {
      chosen = null;
      $("cue-name").value = "";
    }
    drawn.list = here.number;
  }
  list("cues", s.cues, cueRow);
  for (const [i, row] of [...$("cues").children].entries())
    row.firstChild.setAttribute("aria-pressed", s.cues[i].number === chosen);
  $("no-cues").hidden = s.cues.length > 0;

  const live = s.cues.find((c) => c.current);
  let status = live ? `Cue ${live.number}${live.name ? ` ${live.name}` : ""}` : "No cue is live";
  if (s.paused) status += " is paused";
  else if (s.fading) status += live ? " is fading" : ", fading out";
  else if (live) status += " is live";
  if (s.follow_left !== null) status += `, next cue in ${s.follow_left.toFixed(1)} s`;
  $("status").textContent = status;
  $("go").disabled = !here.can_go;
  $("back").disabled = !live;
  $("release").disabled = !live;
  if (document.activeElement !== $("bpm")) $("bpm").value = Number(s.tempo.toFixed(1));
  $("pause").textContent = s.paused ? "Resume" : "Pause";
  $("pause").classList.toggle("on", s.paused);

  // A cue that was just stored is the chosen one; one that is gone is not.
  const called = cueCalled($("cue-number").value);
  if (chosen === null && called) return choose(called);
  if (!called) chosen = null;
  const known = Boolean(called);
  const shifts = Object.values(called?.shifts ?? {});
  $("reshift").hidden = s.selection.length < 2 || shifts.every(({ units }) => sameUnits(units, s.selection));
  $("store").textContent = known ? "Update" : "Store";
  $("store").disabled = !s.programmer;
  $("goto").disabled = $("delete").disabled = $("times").disabled = !known;
}

const master = slider("Master", "master", { min: 0, max: 100, step: 0.5 }, (v) => [`master ${v}`], percent);
$("master").append(master.e);

// -- buttons --------------------------------------------------------------

const click = (id, action) => $(id).addEventListener("click", action);
// Says what is wanted, so two presses in a hurry cannot cancel each other.
click("blackout", () => {
  if (!state) return run("blackout on");
  run(state.blackout ? "blackout off" : "blackout on");
});
// They name the list that is shown, so they are never for another one.
const here = (word) => run(state ? `${word} ${theList().number}` : word);
click("go", () => here("g"));
click("back", () => here("b"));
click("pause", () => run("p"));
click("release", () => here("r"));
click("undo", () => run("undo"));
click("redo", () => run("redo"));
click("clear", () => run("clear"));
click("all", () => run("f all"));
click("none", () => run("f none"));
click("all-cells", () => run("cells"));
click("save", () => {
  if (state?.file) return run("save");
  $("line").value = "save shows/my-show.json";
  $("line").focus();
  say("Choose a file name and press Enter.", false);
});
const number = () => $("cue-number").value.trim();
const cueName = () => $("cue-name").value.trim();
// Enter in a field below the number saves that field. Only Store records values.
// A browser does not submit a form while its button, Store, is disabled.
$("edit-cue").addEventListener("keydown", (event) => {
  const field = event.target.matches("input") && event.target !== $("cue-number");
  if (event.key !== "Enter" || !field || !cueCalled(number())) return;
  event.preventDefault();
  if (!event.repeat) saveCue();
});
submit("edit-cue", () => {
  if ($("store").disabled) return;
  const lines = [`store ${number()}`];
  if (cueName() !== (cueCalled(number())?.name ?? "")) lines.push(`name ${number()} ${cueName()}`);
  send(lines, newGesture());
});
click("goto", () => here(`c ${number()}`));
click("delete", () => run(`delete cue ${number()}`));
// Only what was changed is sent, and it is one step for Undo.
function saveCue() {
  const cue = cueCalled(number());
  if (!cue) return;
  const [up0, down0, delay0] = (cue.time ?? [state.default_time, state.default_time, 0]).map(String);
  const value = (id, other) => $(id).value.trim() || other;
  const up = value("up", up0);
  const down = value("down", up);
  const delay = value("delay", "0");
  const follow = value("follow", "off");
  const lines = [];
  if (cueName() !== (cue.name ?? "")) lines.push(`name ${number()} ${cueName()}`);
  if (up !== up0 || down !== down0 || delay !== delay0) lines.push(`time ${number()} ${up} ${down} ${delay}`);
  lines.push(...ownTimeLines(cue), ...shiftLines(cue));
  if ($("mib").checked !== cue.mib) lines.push(`mib ${number()} ${cue.mib ? "off" : "on"}`);
  if (follow !== String(cue.follow ?? "off")) lines.push(`follow ${number()} ${follow}`);
  const tempo = value("cue-tempo", "off");
  if (tempo !== String(cue.tempo ?? "off")) lines.push(`tempo ${number()} ${tempo}`);
  if (!lines.length) return say("Nothing was changed.", false);
  send(lines, newGesture());
}
click("set-times", saveCue);
click("reshift", () => {
  const cue = cueCalled(number());
  if (cue) send(shiftLines(cue, true), newGesture());
});

// The tap counts when the finger lands, not when it lifts. A click without a
// pointer comes from the keyboard.
$("tap").addEventListener("pointerdown", (event) => { if (event.button === 0) run("tap"); });
click("tap", (event) => { if (event.detail === 0) run("tap"); });
$("one").addEventListener("pointerdown", (event) => { if (event.button === 0) run("one"); });
click("one", (event) => { if (event.detail === 0) run("one"); });
document.addEventListener("keydown", (event) => {
  if (event.key.toLowerCase() !== "t" || event.repeat || event.metaKey || event.ctrlKey || event.altKey) return;
  if (event.target.matches("input:not([type=range]), select")) return;
  run(event.shiftKey ? "one" : "tap");
});
$("bpm").addEventListener("change", () => run(`tempo ${$("bpm").value.trim()}`));
$("bpm").addEventListener("keydown", (event) => { if (event.key === "Enter") $("bpm").blur(); });
let heard = 0;
function beat() {
  // Between two states the beat goes on by itself, so it does not stutter.
  if (state) {
    const minutes = state.paused ? 0 : (performance.now() - heard) / 60000;
    const at = state.beat + minutes * state.tempo;
    $("tap").classList.toggle("beat", at - Math.floor(at) < 0.25);
    const now = ((Math.floor(at) % 4) + 4) % 4;
    [...$("bar").children].forEach((dot, i) => dot.classList.toggle("on", i === now));
  }
  requestAnimationFrame(beat);
}
beat();

$("cue-number").addEventListener("input", () => {
  const cue = cueCalled(number());
  if (!cue) {
    // The name belongs to the cue that was shown.
    if (chosen !== null) $("cue-name").value = "";
    chosen = null;
  }
  else {
    const typed = $("cue-number").value;
    choose(cue);
    $("cue-number").value = typed;
  }
  if (state) draw();
});
function named(form, input, word) {
  submit(form, () => {
    const name = $(input).value.trim();
    if (!name) return say(`Give the ${word} a name first.`, true);
    run(`${word} ${name}`);
    $(input).value = "";
  });
}
submit("new-units", () => {
  const first = Number($("patch-unit").value);
  const count = Number($("patch-count").value);
  if (!Number.isInteger(first) || !Number.isInteger(count) || first < 1 || count < 1)
    return say("First unit and how many must be whole numbers from 1.", true);
  run(`patch ${first}-${first + count - 1} ${$("patch-type").value} ${$("patch-at").value.trim()}`);
  typed["patch-unit"] = typed["patch-at"] = false;
  document.activeElement?.blur();
});
click("unpatch", () => {
  // All at once is one step for Undo.
  const numbers = state.units.filter((u) => u.selected).map((u) => u.number);
  send(runs(numbers).map((r) => `unpatch ${r}`), newGesture());
});
const outputHow = () => {
  const single = $("output-how").value !== "multicast";
  $("output-address").parentElement.hidden = !single;
};
$("output-how").addEventListener("change", outputHow);
// A reloaded page may still have the old choice.
outputHow();
const outputWhich = () => $("output-which").value.trim() || "all";
function sendTo(add) {
  const how = $("output-how").value;
  const address = $("output-address").value.trim();
  if (how !== "multicast" && !address) return say("Give the address of the receiver first, for example 10.0.0.5.", true);
  const words = how === "multicast" ? ["sacn"] : [how, address];
  run(["output", outputWhich(), ...add, ...words, $("output-first").value.trim()].join(" ").trim());
}
submit("output-to", () => sendTo([]));
click("output-add", () => sendTo(["add"]));
click("output-off", () => run(`output ${outputWhich()} off`));
const listField = () => $("list-name").value.trim();
function nameList(n) {
  if (!listField()) return say("Give the cue list a name first.", true);
  run(`list ${n} ${listField()}`);
  $("list-name").value = "";
}
submit("new-list", () => nameList(Math.max(...state.lists.map((l) => l.number)) + 1));
click("rename-list", () => nameList(theList().number));
$("priority").addEventListener("change", () => {
  run(`priority ${$("priority").value} ${theList().number}`);
  $("priority").blur();
});
click("delete-list", () => run(`delete list ${theList().number}`));
named("new-group", "group-name", "group");
named("new-preset", "preset-name", "preset");

const history = [];
let at = 0;
submit("command", () => {
  const line = $("line").value.trim();
  // Unlike in the terminal, an empty line is not Go: one Enter too many must
  // not start a cue.
  if (!line) return;
  if (history[history.length - 1] !== line) history.push(line);
  at = history.length;
  $("line").value = "";
  run(line);
});
$("line").addEventListener("keydown", (event) => {
  const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
  if (!step || !history.length) return;
  event.preventDefault();
  at = Math.min(history.length, Math.max(0, at + step));
  $("line").value = history[at] ?? "";
});

poll();
