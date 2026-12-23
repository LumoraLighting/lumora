"use strict";
// What both pages use. They hold no show data of their own. They ask for the
// state ten times a second and send the same text commands as the terminal
// takes. Each page has its own `draw` for a new state, and `say` for a reply
// to what was sent with a key.

const $ = (id) => document.getElementById(id);
const FULL = 65535;
const MAIN = ["dimmer", "cyan", "magenta", "yellow", "white", "cto", "zoom"];
const POSITION = ["pan", "tilt"];
const COLOUR = ["cyan", "magenta", "yellow"];

let state = null;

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
    const { lines, gesture, key } = waiting.shift();
    try {
      const response = await fetch("command", {
        method: "POST",
        body: JSON.stringify({ lines, gesture }),
      });
      if (!response.ok) throw new Error(response.status);
      const result = await response.json();
      say(result.error || result.reply || "", Boolean(result.error), key);
    } catch {
      waiting.length = 0;
      say("Not sent. Lumora is not answering.", true);
    }
  }
  sending = false;
}

const run = (...lines) => send(lines);
const newGesture = () => Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);

let known = 0; // number of the state that is shown
let heard = 0; // when it came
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
  e.addEventListener("click", (event) => pick(number, event.shiftKey));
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
