"use strict";
// What the rest is built on. The page holds no show data of its own. It asks for
// the state ten times a second and sends the same text commands as the terminal
// takes. canvas.js has `draw` for a new state, and `say` for a reply to what was
// sent with a key.

const $ = (id) => document.getElementById(id);
const FULL = 65535;
const MAIN = ["dimmer", "cyan", "magenta", "yellow", "white", "cto", "zoom"];
const POSITION = ["pan", "tilt"];
const COLOUR = ["cyan", "magenta", "yellow"];

let state = null;

// -- the key of a user ------------------------------------------------------

// Over the network, the link to the page ends in #key=KEY. What is after # is
// not sent to the server. The page takes the key from there and from the
// address bar, keeps it for this tab, and sends it with all that it asks. This
// comes before the other scripts, so that theirs ask with it too.
const given = new URLSearchParams(location.hash.slice(1)).get("key");
if (given) {
  sessionStorage.setItem("lumora-key", given);
  history.replaceState(null, "", location.pathname + location.search);
}
const userKey = sessionStorage.getItem("lumora-key");
if (userKey) {
  const plain = window.fetch.bind(window);
  window.fetch = (url, options = {}) => plain(url, { ...options, headers: { ...options.headers, Authorization: `Bearer ${userKey}` } });
}
// Another link in the same tab loads nothing by itself.
window.addEventListener("hashchange", () => {
  if (location.hash.startsWith("#key=")) location.reload();
});

// -- units ------------------------------------------------------------------

// How values are shown. That is for each screen.
const SHOWS = "lumora-shows";
const SHOWN = { real: "Degrees and kelvin where the lamp tells them", percent: "Percent", dmx: "DMX values" };
let showing = localStorage.getItem(SHOWS);
if (!Object.hasOwn(SHOWN, showing)) showing = "real";

/** `physical` is what a value is in the real world: from, to and unit. */
const realOf = (physical, level) => physical.from + ((physical.to - physical.from) * level) / FULL;
const FINE = { deg: 0.1, K: 10 };
/** The nearest that is nice to read, inside the range. */
function nice(physical, level) {
  const { from, to, unit } = physical;
  const v = Number((Math.round(realOf(physical, level) / FINE[unit]) * FINE[unit]).toFixed(1));
  return Math.min(Math.max(from, to), Math.max(Math.min(from, to), v));
}
const signedText = (n) => (n > 0 ? `+${n}` : `${n}`);
/** An offset in real units: `by` is a part of 65535. */
const realBy = ({ from, to, unit }, by) => Number((Math.round((((to - from) * by) / FULL) / FINE[unit]) * FINE[unit]).toFixed(1)) + 0;
/** An offset in words. */
function offsetText(by, physical) {
  if (showing === "dmx") return `dmx ${signedText(Math.round(by / 256))}`;
  if (showing === "real" && physical) return `${signedText(realBy(physical, by))}${physical.unit === "K" ? " K" : "°"}`;
  return `${signedText(Number(((by / FULL) * 100).toFixed(1)) + 0)}%`;
}
/** A value from 0 to 65535 in words. */
function valueText(level, physical, digits = 1) {
  if (showing === "dmx") return `dmx ${level >> 8}`;
  if (showing === "real" && physical) return `${nice(physical, level)}${physical.unit === "K" ? " K" : "°"}`;
  return `${Number(((level / FULL) * 100).toFixed(digits))}%`;
}

function make(tag, name, text) {
  const e = document.createElement(tag);
  if (name) e.className = name;
  if (text !== undefined) e.textContent = text;
  return e;
}

// -- talking to Lumora ----------------------------------------------------

// One request at a time keeps the order. While one is on its way, a new value
// from the same movement replaces the one that waits.
const waiting = [];
let sending = false;
let answeredAt = 0; // when the last command was answered
let failures = 0; // of commands that were not sent and states that did not come
let stateAsked = 0; // when the state that is shown was asked for
/** Whether the state tells what has come of all that was sent. */
const settled = () => !sending && !waiting.length && stateAsked > answeredAt;

function send(lines, gesture = null, key = null) {
  const last = waiting[waiting.length - 1];
  if (key && gesture !== null && last && last.key === key && last.gesture === gesture) last.lines = lines;
  else waiting.push({ lines, gesture, key });
  pump();
}

/** The level of a variable, which is not a command. It takes its turn with them,
 *  and while it waits, a newer one of the same movement takes its place. */
function sendLevel(variable, level, gesture) {
  const key = `variable ${variable}`;
  const body = { variable, level };
  const last = waiting[waiting.length - 1];
  if (last && last.key === key && last.gesture === gesture) last.body = body;
  else waiting.push({ url: "variable", body, gesture, key });
  pump();
}

async function pump() {
  if (sending) return;
  sending = true;
  while (waiting.length) {
    const { url = "command", body, lines, gesture, key } = waiting.shift();
    try {
      const response = await fetch(url, {
        method: "POST",
        body: JSON.stringify(body ?? { lines, gesture }),
      });
      if (!response.ok) throw new Error(response.status);
      const result = await response.json();
      // A level that is set says nothing.
      if (!body || result.error) say(result.error || result.reply || "", Boolean(result.error), key);
    } catch {
      waiting.length = 0;
      failures++;
      say("Not sent. Lumora is not answering.", true);
    }
    answeredAt = performance.now();
  }
  sending = false;
}

const run = (...lines) => send(lines);
/** Like `run`, for what is worth an answer in words. */
const ask = (...lines) => send(lines, null, "typed");
const newGesture = () => Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);

let known = 0; // number of the state that is shown
let heard = 0; // when it came
async function poll() {
  try {
    // Only what has changed comes, unless Lumora does not know what is here.
    const asked = performance.now();
    const response = await fetch(`state?since=${known}`, { signal: AbortSignal.timeout(3000) });
    if (response.status === 401) {
      alertText("Lumora does not know this key. Open the link with the key of a user, which ends in #key= and the key.");
      return setTimeout(poll, 1000);
    }
    const news = await response.json();
    if (news.error) throw new Error(news.error);
    if (news.whole) state = news.whole;
    else {
      state = { ...state, ...news.set };
      if (Object.keys(news.units).length) state.units = Object.assign([...state.units], news.units);
    }
    known = news.count;
    stateAsked = asked;
    heard = performance.now();
    draw();
    alertText(state.problem ? `Output problem: ${state.problem}` : "");
  } catch (e) {
    // The engine goes on without the desk.
    failures++;
    alertText("No contact with Lumora. What you see may be out of date. If it has stopped in the terminal, start it again with the same show.");
    console.warn(e);
  }
  setTimeout(poll, 100);
}

function alertText(text) {
  if ($("alert").textContent !== text) $("alert").textContent = text;
  $("alert").hidden = !text;
}

// -- elements ---------------------------------------------------------------

const submit = (id, action) => $(id).addEventListener("submit", (event) => {
  event.preventDefault();
  action();
});

const click = (id, action) => $(id).addEventListener("click", action);

/** Rebuild what is in `e` only when it changed, so that buttons do not vanish
 *  under a finger. */
function filled(e, build) {
  let shown;
  return (data) => {
    const text = JSON.stringify(data);
    if (text === shown) return false;
    shown = text;
    const focused = [...e.children].findIndex((c) => c.contains(document.activeElement));
    e.replaceChildren(...data.map(build));
    if (focused >= 0) {
      const c = e.children[focused];
      (c?.matches("button") ? c : c?.querySelector("button"))?.focus();
    }
    return true;
  };
}
const fills = {};
const list = (id, data, build) => (fills[id] ??= filled($(id), build))(data);

// A fader. `lines` turns its position into commands and `show` into text.
function slider(name, key, range, lines, show) {
  const e = make("label", "fader slide");
  const input = make("input");
  const out = make("output");
  Object.assign(input, { type: "range", ...range });
  e.append(make("span", "", name), input, out);
  const f = { e, input, out, gesture: null, until: 0 };
  input.addEventListener("input", () => {
    f.gesture ??= newGesture();
    f.until = performance.now() + 400;
    out.textContent = show(Number(input.value));
    // No lines: what goes with the value is not filled in.
    const made = lines(Number(input.value));
    if (made) send(made, f.gesture, key);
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

// -- light ------------------------------------------------------------------

const svg = (tag, attributes) => {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attributes)) e.setAttribute(k, v);
  return e;
};

/** A unit as a button. `drawTile` shows its light on it. */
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
  asksWhy(e, number, (event) => pick(number, event.shiftKey));
  return { e, beam, pool, lens, level, grid, cells: [] };
}

function drawTile(t, unit) {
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
  return light > 0 ? colourOf(cell.levels, 0.15 + 0.85 * light) : ""; // As the style sheet has it.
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

const unitOf = (selected) => Number(String(selected).split(".")[0]);

function choosing(change) {
  // Two quick clicks must both count, before the next state arrives.
  state.selection = change([...state.selection]);
  run(state.selection.length ? `f ${state.selection.join(" ")}` : "f none");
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

/** Buttons for the cells of the units that are selected, in `e.bars`. */
function cellBars(e) {
  const fill = filled(e.bars, ([number, ...cells]) => {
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
  const draw = (units) => {
    const shown = units.filter((u) => u.cells.length && (u.selected || u.cells.some((c) => c.selected)));
    e.box.hidden = !shown.length;
    e.all.disabled = !shown.some((u) => u.selected);
    fill(shown.map((u) => [u.number, ...u.cells.map((c) => c.number)]));
    shown.forEach((unit, i) => {
      const [whole, ...cells] = e.bars.children[i].children;
      whole.setAttribute("aria-pressed", unit.selected);
      unit.cells.forEach((cell, k) => {
        cells[k].style.setProperty("--light", cellColour(unit, cell));
        cells[k].classList.toggle("held", cell.programmer);
        cells[k].setAttribute("aria-pressed", unit.selected || cell.selected);
      });
    });
  };
  e.all.addEventListener("click", () => run("cells"));
  return draw;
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

// -- words ------------------------------------------------------------------

const title = (name) => {
  const words = name.replaceAll("_", " ");
  return name === "cto" ? "CTO" : words[0].toUpperCase() + words.slice(1);
};

const percent = (v) => `${Math.round(v)}%`;

const inks = (hex) => COLOUR.map((name, i) =>
  [name, ((1 - parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16) / 255) * 100).toFixed(1)]);
const hexOf = (level) => "#" + COLOUR
  .map((c) => Math.round(255 * (1 - level(c))).toString(16).padStart(2, "0")).join("");

const listName = (l) => l.name ?? `List ${l.number}`;
const seconds = (n) => `${Number(n.toFixed(2))} s`;

const duration = (up, down, delay) =>
  (up === down ? seconds(up) : `${seconds(up)} up, ${seconds(down)} down`) + (delay ? ` after ${seconds(delay)}` : "");

// -- effects ----------------------------------------------------------------

// Pan with tilt, and the three inks, are handled as one effect.
const TOGETHER = { circle: ["Circle", POSITION], colour: ["Colour", COLOUR], position: ["Pan and tilt", POSITION] };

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

/** The commands that start steps from the panel: two, to be changed in the row. */
function firstSteps(on, to) {
  if (on === "position") return [`steps pan -${to} ${to}`, "steps tilt 0 0"];
  return [`steps ${on} 100 ${to}`];
}

// As many digits as it takes to send a value back as it is.
const exact = (v) => (typeof v === "number" ? Number(v.toFixed(3)) : v);

const NUMBER = /^([+-]?(?:\d+(?:[.,]\d*)?|[.,]\d+))(%|°|deg|degrees)?$/i;
/** Whether Lumora takes this as a step. All are looked at before any is sent,
 *  so that no line of a change fails after another. */
function isStep(value, position, mostDeg) {
  if (typeof value === "number") return true;
  const [, digits, unit = "%"] = NUMBER.exec(value) ?? [];
  if (digits === undefined) return false;
  const n = Number(digits.replace(",", "."));
  if (unit === "%") return position ? Math.abs(n) <= 100 : n >= 0 && n <= 100;
  return position && mostDeg !== null && Math.abs(n) <= mostDeg;
}

const stepText = (v) => String(typeof v === "number" ? Number(v.toFixed(1)) : v);

/** The steps of a running effect: a field for each value, and Smooth. `values`
 *  and `smooth` are what was last sent or heard, by attribute. */
function stepList(on, attributes) {
  const list = { values: null, smooth: {}, mostDeg: {}, selection: "", snaps: new Set() };
  // The list is only for the units it was read from.
  const current = () => list.values !== null && String(state.selection) === list.selection;
  const smooths = () => attributes.filter((a) => !list.snaps.has(a));
  // `steps` makes them jump, so Smooth goes with it.
  const resend = () => send([
    ...attributes.flatMap((a) => [
      `steps ${a} ${list.values[a].map(exact).join(" ")}`,
      ...(!list.snaps.has(a) && list.smooth[a] > 0 ? [`smooth ${a} ${exact(list.smooth[a])}`] : []),
    ]),
  ], newGesture());
  const smooth = slider("Smooth", `smooth ${on}`, { min: 0, max: 100, step: 1 }, (v) => smooths().map((a) => {
    list.smooth[a] = v;
    return `smooth ${a} ${v}`;
  }), percent);
  const box = make("div", "steps");
  const rows = make("ol");
  const add = make("button", "", "Add step");
  add.type = "button";
  add.addEventListener("click", () => {
    if (!current() || count() >= state.max_steps) return;
    for (const a of attributes) list.values[a].push(list.values[a].at(-1));
    paint();
    resend();
  });
  const differs = make("p", "differs",
    "The selected units differ. Shown is the first. A change here gives all of them this list and its Smooth.");
  box.append(differs, rows, add);
  const count = () => list.values[attributes[0]].length;

  function stepRow(i) {
    const e = make("li");
    e.append(make("span", "", `Step ${i + 1}`));
    const inputs = attributes.map((a) => {
      const label = make("label", "", attributes.length > 1 ? title(a) : "");
      const input = make("input");
      Object.assign(input, { inputMode: "decimal", autocomplete: "off", size: 6 });
      input.setAttribute("aria-label", `Step ${i + 1} of ${title(a)}`);
      input.addEventListener("change", () => {
        // Typed for other units, or in a list that has gone.
        if (!current() || i >= count()) return list.values && paint(true);
        // `10 deg` is one value.
        const value = input.value.replace(/\s/g, "");
        if (value === stepText(list.values[a][i])) return;
        if (!isStep(value, POSITION.includes(a), list.mostDeg[a])) {
          if (value) say(`${input.value} is not a value for ${a}. Nothing was sent.`, true);
          return paint(true);
        }
        list.values[a][i] = value;
        resend();
      });
      label.append(input, "%");
      e.append(label);
      return input;
    });
    const remove = make("button", "", "Remove");
    remove.type = "button";
    remove.setAttribute("aria-label", `Remove step ${i + 1}`);
    remove.addEventListener("click", () => {
      if (!current() || count() <= 2) return;
      for (const a of attributes) list.values[a].splice(i, 1);
      paint(true);
      resend();
    });
    e.append(remove);
    return { e, inputs, remove };
  }

  const shown = [];
  /** `moved` if steps have changed places, so a focused field must follow. */
  function paint(moved = false) {
    while (shown.length > count()) shown.pop().e.remove();
    while (shown.length < count()) {
      shown.push(stepRow(shown.length));
      rows.append(shown.at(-1).e);
    }
    shown.forEach((row, i) => {
      attributes.forEach((a, k) => {
        const input = row.inputs[k];
        const v = list.values[a][i];
        const text = stepText(v);
        // Not while it is typed in.
        if ((moved || document.activeElement !== input) && input.value !== text) input.value = text;
      });
      row.remove.disabled = count() <= 2;
    });
    add.disabled = count() >= state.max_steps;
  }

  list.draw = (found) => {
    // What was sent is newer than a state that was asked for before.
    let moved = false;
    if (list.values === null || settled()) {
      // What was typed for another selection is dropped.
      moved = list.values === null || list.selection !== String(state.selection);
      list.selection = String(state.selection);
      for (const a of attributes) list.mostDeg[a] = found.get(a).most_deg;
      list.values = Object.fromEntries(attributes.map((a) => [a, [...found.get(a).steps]]));
      for (const a of attributes) list.smooth[a] = found.get(a).smooth;
    }
    list.snaps = new Set(state.attributes.filter((a) => a.snap).map((a) => a.name));
    smooth.e.hidden = !smooths().length;
    const smoothDiffers = smooths().some((a) => found.get(a).smooth_differs);
    if (!smooth.e.hidden) smooth.set(Math.round(list.smooth[smooths()[0]]), smoothDiffers ? "differs" : undefined);
    differs.hidden = !smoothDiffers && !attributes.some((a) => found.get(a).differs);
    paint(moved);
  };
  list.smoothSlider = smooth;
  list.box = box;
  return list;
}

/** Whether every selected unit has a place. A cell hangs where its unit does. */
function allPlaced() {
  const placed = new Set(state.units.filter((u) => u.place !== null).map((u) => String(u.number)));
  return state.selection.length > 0 && state.selection.every((s) => placed.has(String(s).split(".")[0]));
}

/** Whether Lumora takes this as an x, y or z of a point. */
const isMetres = (word) => /^[+-]?(\d+([.,]\d*)?|[.,]\d+)$/.test(word) && Math.abs(Number(word.replace(",", "."))) <= 1000;

/** What was chosen, typed and last sent for a spread, by the row it is in. It
 *  is the same in every panel. */
const spreadChoices = new Map();

/** What a spread goes by: the order of the selection, or where the units hang.
 *  The state does not tell what was chosen, so it is kept here, for one
 *  selection and one effect of one show. `apply` is called with the percent and
 *  what comes after it when something is chosen or typed. */
function spreadBy(on, apply) {
  const e = make("div", "by-place");
  const choose = make("select");
  choose.setAttribute("aria-label", "Spread by");
  const choices = [["", "By selection"], ["along x", "Along X"], ["along y", "Along Y"], ["along z", "Along Z"], ["from", "From a point"]];
  for (const [value, text] of choices) choose.append(Object.assign(make("option", "", text), { value }));
  const point = make("span", "point");
  const fields = ["X", "Y", "Z"].map((axis) => {
    const label = make("label", "", axis);
    const input = make("input");
    // The decimal keyboard of a phone has no minus.
    Object.assign(input, { inputMode: "text", autocomplete: "off", size: 5 });
    input.setAttribute("aria-label", `${axis} of the point, in metres`);
    label.append(input);
    point.append(label);
    return input;
  });
  point.append("m");
  e.append(choose, point);
  let effect = null; // that the row shows now
  let madeFor = null; // what the controls show is for this
  const now = () => `${state.opened} ${state.selection} ${effect}`;
  const kept = () => {
    let found = spreadChoices.get(on);
    if (found?.for !== now()) spreadChoices.set(on, found = { for: now(), choice: "", point: ["", "", ""], percent: null });
    return found;
  };
  /** Show what was chosen and typed, here or in another panel. */
  const sync = () => {
    const found = kept();
    madeFor = found.for;
    if (choose.value !== found.choice) choose.value = found.choice;
    point.hidden = found.choice !== "from";
    fields.forEach((input, i) => { if (input.value !== found.point[i]) input.value = found.point[i]; });
    return found;
  };
  const commit = () => {
    // Chosen or typed for other units.
    if (madeFor !== now()) return void sync();
    // Not an error: the point is still being typed.
    const words = sync().point.map((w) => w.trim());
    if (choose.value === "from" && words.includes("") && words.every((w) => w === "" || isMetres(w))) return;
    const after = by.words();
    if (after !== null && by.percent !== null) apply(by.percent, after);
  };
  choose.addEventListener("change", () => {
    if (madeFor === now()) kept().choice = choose.value;
    commit();
  });
  fields.forEach((input, i) => {
    input.addEventListener("input", () => { if (madeFor === now()) kept().point[i] = input.value; });
    input.addEventListener("change", commit);
  });
  const by = {
    e,
    /** That the effect has, or that was last sent. `null` if neither is known,
     *  and then only the fader sends. */
    get percent() { return kept().percent; },
    set percent(v) { kept().percent = v; },
    draw(name) {
      effect = name;
      e.hidden = !allPlaced();
      if (e.hidden) by.forget();
      else sync();
    },
    forget() {
      if (spreadChoices.get(on)?.for === madeFor) spreadChoices.delete(on);
      madeFor = null;
    },
    /** What comes after the percent, or `null` if nothing can be sent. */
    words() {
      // The selection may have changed since the row was drawn.
      const found = sync();
      if (found.choice !== "from") return found.choice && ` ${found.choice}`;
      const words = found.point.map((w) => w.trim());
      if (words.every(isMetres)) return ` from ${words.join(" ")}`;
      say("X, Y and Z must each be a number from -1000 to 1000. Nothing was sent.", true);
      return null;
    },
  };
  return by;
}

/** Size and rate of the library effects. The commands are for all of them on the
 *  selection, not for one. */
function librarySliders() {
  const size = slider("Size", "library size", { min: 1, max: 100, step: 1 }, (v) => [`effect size ${v}`], percent);
  const rate = slider("Rate", "library rate", { min: 0, max: 400, step: 5 }, (v) => [`effect rate ${v}`], percent);
  size.input.setAttribute("aria-label", "Size of library effects");
  rate.input.setAttribute("aria-label", "Rate of library effects");
  size.e.title = rate.e.title = "Of all library effects on the selection";
  /** `now` has the size and rate in percent, or is `null` if none runs. The
   *  rate is `null` on the beat, where it does not count. */
  const draw = (now) => {
    size.input.disabled = !now;
    rate.input.disabled = (now?.rate ?? null) === null;
    size.set(now?.size ?? 100, now ? undefined : "–");
    rate.set(now?.rate ?? 100, !now ? "–" : now.rate === null ? "on beats" : undefined);
  };
  return { size, rate, draw };
}

/** Starting effects, and a row for each that runs. `e` has the elements. Without
 *  `e.form` none are started. `e.lay(row, stop)` puts the controls of a row in
 *  `row.e` its own way, and then sets `row.form` and `row.boxes`. */
function effectsPanel(e) {
  let shownMoves = null;
  function drawEffectChoice(attributes) {
    const moves = attributes.filter((a) => a.moves && a.available).map((a) => a.name);
    if (shownMoves === moves.join()) return;
    shownMoves = moves.join();
    const before = e.on.value;
    e.on.replaceChildren();
    const has = (names) => names.every((n) => moves.includes(n));
    const first = ["dimmer", "colour", "circle", "position", "pan", "tilt"];
    const rest = moves.filter((n) => !first.includes(n));
    for (const name of [...first, ...rest]) {
      const group = TOGETHER[name];
      if (group ? !has(group[1]) : !moves.includes(name)) continue;
      const o = make("option", "", group ? group[0] : title(name));
      o.value = name;
      e.on.append(o);
    }
    const kept = [...e.on.options].some((o) => o.value === before);
    if (kept) e.on.value = before;
    else chooseEffect();
  }

  function chooseEffect() {
    const on = e.on.value;
    const position = ["circle", "position", ...POSITION].includes(on);
    e.toRow.hidden = on === "colour";
    e.colourRow.hidden = on !== "colour";
    e.toName.textContent = position ? "size" : "to";
    e.to.value = position ? 20 : 0;
    for (const b of e.form.querySelectorAll("button")) {
      // Pan and tilt step together, and a colour has no steps here.
      if (b.value === "follow") b.hidden = ["circle", "position"].includes(on);
      else if (b.value === "steps") b.hidden = ["circle", "colour", ...POSITION].includes(on);
      else b.hidden = on === "position" || (on === "circle" && b.value !== "wave");
    }
    e.form.querySelector("[value=wave]").textContent = on === "circle" ? "Start" : "Wave";
  }

  // A list of the variables. What is chosen stays when the list is made anew.
  function variableChoice(select, variables, first) {
    const all = [...first, ...variables.map((v) => [String(v.number), v.name])];
    const text = JSON.stringify(all);
    if (select.shown === text) return;
    select.shown = text;
    const before = select.value;
    select.replaceChildren(...all.map(([value, name]) => new Option(name, value)));
    if (all.some(([value]) => value === before)) select.value = before;
  }

  // "Size by", "Speed by" or "Follow" of a row. `lines` gets the number, or off.
  function byChoice(label, lines) {
    const e = make("label", "", label);
    const select = make("select");
    select.setAttribute("aria-label", label);
    e.append(select);
    select.addEventListener("change", () => {
      send(lines(select.value), newGesture());
      select.blur();
    });
    /** `by` is the number, 0 for none, or null if the units differ. */
    const draw = (by, variables, off) => {
      // Not while it is open, or before what was chosen has come back.
      if (document.activeElement === select || !settled()) return;
      const value = by === null ? "mixed" : by ? String(by) : "off";
      const more = [];
      if (by === null) more.push(["mixed", "Mixed"]);
      if (off) more.push(["off", "Nothing"]);
      // One that was removed counts as 100 %.
      if (by && !variables.some((v) => v.number === by)) more.push([value, "Removed variable"]);
      variableChoice(select, variables, more);
      select.value = value;
    };
    return { e, draw };
  }

  function addPace(row, beats) {
    const o = make("option", "", `Every ${beats === 1 ? "beat" : `${beats} beats`}`);
    o.value = beats;
    row.pace.append(o);
  }

  const effectRows = new Map();
  function effectRow(on, attributes, stepped) {
    const position = on === "circle" || POSITION.includes(on);
    const row = { shape: "wave", e: make("div", "effect") };
    row.name = make("span");
    if (stepped) {
      row.steps = stepList(on, attributes);
      row.to = row.steps.smoothSlider;
    } else if (on === "colour") {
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
    const master = make("label", "", "Speed master");
    row.master = make("select");
    row.master.setAttribute("aria-label", "Speed master");
    master.append(row.master);
    row.master.addEventListener("change", () => {
      // One with its own speed is refused, which would stop the lines after it.
      const paced = attributes.filter((a) => state.attributes.some((s) => s.name === a && (s.effect?.master ?? null) !== null));
      send(paced.map((a) => `beats ${a} keep on ${row.master.value}`), newGesture());
      row.master.blur();
    });
    /** `on` is the number, 0 if the units differ, or null if none goes by beats. */
    row.drawMaster = (on) => {
      master.hidden = on === null;
      // Not while it is open, or before what was chosen has come back.
      if (on === null || document.activeElement === row.master || !settled()) return;
      const all = state.speed_masters.map((m) => [String(m.number), m.name === null ? String(m.number) : `${m.number} ${m.name}`]);
      if (on === 0) all.unshift(["0", "Mixed"]);
      variableChoice(row.master, [], all);
      row.master.value = on;
    };
    // A line for each attribute, so that pan and tilt are spread alike.
    const spreadLines = (v, after) => each("spread", `${exact(v)}${after}`);
    row.by = spreadBy(on, (v, after) => send(spreadLines(v, after)));
    row.spread = slider("Spread", `spread ${on}`, { min: 0, max: 400, step: 5 }, (v) => {
      const after = row.by.words();
      if (after === null) return null;
      row.by.percent = v;
      return spreadLines(v, after);
    }, percent);
    // Not the middle, where a range begins.
    row.spread.input.value = 0;
    const stop = make("button", "", "Stop");
    stop.addEventListener("click", () => run(...attributes.map((a) => `stop ${a}`)));
    row.sizeBy = byChoice("Size by", (n) => each("size", `by ${n}`));
    row.speedBy = byChoice("Speed by", (n) => each("speed", `by ${n}`));
    row.follow = byChoice("Follow", (n) => each("follow", `by ${n}`));
    const varied = make("div", "varied");
    varied.append(master, row.sizeBy.e, row.speedBy.e, row.follow.e);
    row.library = librarySliders();
    row.ofLibrary = make("div", "of-library");
    row.ofLibrary.append(row.library.size.e, row.library.rate.e);
    if (e.lay) e.lay(row, stop);
    else {
      row.e.append(row.name, row.to.e, row.pace, row.speed.e, row.spread.e, stop, row.by.e, varied, row.ofLibrary);
      if (stepped) row.e.append(row.steps.box);
    }
    e.running.append(row.e);
    return row;
  }

  const draw = (attributes, enabled, variables) => {
    if (e.form) {
      drawEffectChoice(attributes);
      variableChoice(e.followBy, variables, []);
      e.followRow.hidden = !variables.length || e.form.querySelector("[value=follow]").hidden;
      for (const f of e.form.elements) f.disabled = !enabled;
    }
    const found = new Map(attributes.filter((a) => a.effect).map((a) => [a.name, a.effect]));
    const stepped = (n) => found.get(n)?.name === "steps";
    const shown = new Map();
    // Steps of pan and tilt are one list if they have as many of them.
    if (POSITION.every(stepped) && found.get("pan").steps.length === found.get("tilt").steps.length)
      shown.set("position", POSITION);
    for (const on of ["circle", "colour"]) {
      const names = TOGETHER[on][1];
      if (names.every((n) => found.has(n) && !stepped(n) && found.get(n).name !== "follow")) shown.set(on, names);
    }
    for (const name of found.keys())
      if (![...shown.values()].some((names) => names.includes(name))) shown.set(name, [name]);
    // A list of steps looks different from other effects.
    const keys = new Map([...shown].map(([on, names]) => [stepped(names[0]) ? `${on} steps` : on, [on, names]]));
    for (const [key, row] of effectRows) {
      row.e.hidden = !keys.has(key);
      if (row.e.hidden && row.steps) row.steps.values = null;
      if (row.e.hidden) row.by.forget();
    }
    for (const [key, [on, names]] of keys) {
      if (!effectRows.has(key)) effectRows.set(key, effectRow(on, names, stepped(names[0])));
      const row = effectRows.get(key);
      const effect = found.get(names[0]);
      row.shape = effect.name;
      row.name.textContent = on === "circle" ? "Circle" : `${TOGETHER[on]?.[0] ?? title(on)} ${effect.name}`;
      if (row.steps) row.steps.draw(found);
      else if (effect.name !== "library") row.to.set(on === "colour" ? hexOf((c) => found.get(c).to / 100) : effect.to);
      const pace = effect.beats ?? 0;
      if (![...row.pace.options].some((o) => Number(o.value) === pace)) addPace(row, pace);
      if (document.activeElement !== row.pace || row.paceShown !== pace) row.pace.value = pace;
      row.paceShown = pace;
      // Follow has no cycle, and its value needs the name of its variable.
      const follow = effect.name === "follow";
      // A library effect has a name, and is changed with `effect`.
      const library = effect.name === "library";
      if (library) row.name.textContent = `${TOGETHER[on]?.[0] ?? title(on)} ${effect.library}`;
      for (const e of [row.to.e, row.pace, row.speed.e, row.spread.e, row.by.e]) e.hidden = follow || library;
      row.follow.e.hidden = !follow;
      row.ofLibrary.hidden = !library;
      // In boxes, the attribute and what moves it are said apart.
      if (row.boxes) {
        row.name.textContent = TOGETHER[on]?.[0] ?? title(on);
        setText(row.form, library ? effect.library : title(effect.name));
        row.library.size.e.hidden = row.library.rate.e.hidden = !library;
        row.boxes.spread.hidden = follow || library;
        row.boxes.size.hidden = follow;
      }
      // `to` is the size of a library effect.
      // `effect rate` is refused if any of them is on the beat.
      if (library) row.library.draw({ size: effect.to, rate: state.library_on?.rate === null ? null : effect.rate });
      // A row can have several attributes, which can differ.
      const same = (key) => (names.every((n) => found.get(n)[key] === effect[key]) ? effect[key] : null);
      const masters = new Set(names.map((n) => found.get(n).master).filter((m) => m !== null));
      row.drawMaster(follow || !masters.size ? null : masters.size === 1 ? [...masters][0] : 0);
      if (follow) row.follow.draw(same("size_by"), variables, false);
      for (const [choice, by] of [[row.sizeBy, same("size_by")], [row.speedBy, same("speed_by")]]) {
        choice.e.hidden = follow || (!variables.length && by === 0);
        if (!follow) choice.draw(by, variables, true);
      }
      row.speed.input.disabled = pace > 0;
      if (!follow && !library) row.speed.set(fromBpm(effect.bpm), pace ? "tempo" : `${Number(effect.bpm.toFixed(1))} BPM`);
      if (follow || library) { row.by.forget(); continue; }
      row.by.draw(effect.name);
      // null is a spread that cannot be told, such as one from a point.
      // The fader stays where it is then.
      if (effect.spread === null) row.spread.set(row.by.percent ?? row.spread.input.value, "–");
      else {
        if (row.spread.free() && settled()) row.by.percent = effect.spread;
        row.spread.set(effect.spread);
      }
    }
  };

  /** Drop all rows, and what was typed or chosen in them. */
  draw.reset = () => {
    for (const row of effectRows.values()) {
      row.by.forget();
      if (row.steps) row.steps.values = null;
      row.e.remove();
    }
    effectRows.clear();
  };

  e.on?.addEventListener("change", chooseEffect);
  e.form?.addEventListener("submit", (event) => {
    event.preventDefault();
    const on = e.on.value;
    const to = on === "colour" ? e.colour.value : e.to.value.trim();
    // Enter presses the first button, also when it is hidden.
    const shape = on === "position" ? "steps" : event.submitter?.value ?? "wave";
    if (shape === "follow") run(...effectLines(shape, on, to).map((line) => `${line} ${e.followBy.value}`));
    else run(...(shape === "steps" ? firstSteps(on, to) : effectLines(shape, on, to)));
  });
  return draw;
}

// -- cue lists --------------------------------------------------------------

const NORMAL = 5;
/** How the dimmers of a list go together with those of others. */
const MIXES = { latest: "Latest wins", highest: "Highest wins", lowest: "Lowest wins", add: "Added", subtract: "Taken away", multiply: "Scales others" };
/** A row for each cue list in `e`. Rows stay, because a level may be under a
 *  finger. */
function listRows(e) {
  const rows = new Map();
  return (lists) => {
    for (const [n, row] of rows)
      if (!lists.some((l) => l.id === n)) {
        row.e.remove();
        rows.delete(n);
      }
    lists.forEach((l, i) => {
      let row = rows.get(l.id);
      if (!row) {
        row = listRow(l.id);
        rows.set(l.id, row);
      }
      // Another number may have moved it.
      if (e.children[i] !== row.e) e.insertBefore(row.e, e.children[i] ?? null);
      row.draw(l);
    });
  };
}

function listRow(id) {
  let n; // its number
  const e = make("li");
  const choose = make("button", "choose");
  const name = make("b");
  const cue = make("span");
  const number = make("small");
  const note = make("span", "note");
  choose.append(number, name, cue, note);
  choose.addEventListener("click", () => run(`list ${n}`));
  const go = make("button", "go", "Go");
  go.addEventListener("click", () => run(`g ${n}`));
  const release = make("button", "", "Release");
  release.addEventListener("click", () => run(`r ${n}`));
  const level = slider("Level", `level ${id}`, { min: 0, max: 100, step: 0.5 }, (v) => [`level ${v} ${n}`], percent);
  e.append(choose, go, release, level.e);
  const draw = (l) => {
    n = l.number;
    const called = listName(l);
    let now = l.active ? `Cue ${l.cue ?? "deleted"}${l.cue_name ? ` ${l.cue_name}` : ""}` : l.empty ? "No cues yet" : "Off";
    if (l.priority !== NORMAL) now += `, priority ${l.priority}`;
    for (const [part, p] of Object.entries(l.priorities)) now += `, ${title(part)} priority ${p}`;
    if (l.mix !== "latest") now += `, ${(l.mix_own?.name ?? MIXES[l.mix]).toLowerCase()}`;
    if (l.follow_left !== null) now += `, next in ${l.follow_left.toFixed(1)} s`;
    if (name.textContent !== called) {
      name.textContent = called;
      go.setAttribute("aria-label", `Go in ${called}`);
      release.setAttribute("aria-label", `Release ${called}`);
      level.input.setAttribute("aria-label", `Level of ${called}`);
    }
    setText(number, String(n));
    number.hidden = l.name === null;
    if (cue.textContent !== now) cue.textContent = now;
    setText(note, [l.tags.join(", "), l.note].filter(Boolean).join("\n"));
    choose.setAttribute("aria-pressed", l.chosen);
    marked(choose, l.colour);
    e.classList.toggle("live", l.active);
    go.disabled = !l.can_go;
    release.disabled = !l.active;
    level.set(l.level);
    level.e.classList.toggle("held", l.level < 100);
  };
  return { e, draw };
}
