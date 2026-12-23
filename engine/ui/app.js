"use strict";
// The page holds no show data of its own. It asks for the state ten times a
// second and sends the same text commands as the terminal takes.

const $ = (id) => document.getElementById(id);
const FULL = 65535;
const MAIN = ["dimmer", "cyan", "magenta", "yellow", "cto", "zoom"];
const POSITION = ["pan", "tilt"];

let state = null;
let chosen = null; // cue number the edit fields show
const faders = new Map();
const tiles = new Map();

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

async function poll() {
  try {
    const response = await fetch("state", { signal: AbortSignal.timeout(3000) });
    const next = await response.json();
    if (next.error) throw new Error(next.error);
    state = next;
    draw();
    alertText(state.problem ? `Output problem: ${state.problem}` : "");
  } catch (e) {
    // The lights keep their look as long as Lumora itself runs.
    alertText("No contact with Lumora. What you see may be out of date. Check that it still runs in the terminal.");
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
  art.append(beam, pool, lens);
  const label = make("span", "label");
  const level = make("span", "level");
  label.append(make("b", "", number), level);
  e.append(art, label);
  e.addEventListener("click", (event) => pick(number, event.shiftKey));
  $("units").append(e);
  return { e, beam, pool, lens, level };
}

function drawUnit(unit) {
  const number = unit.number;
  if (!tiles.has(number)) tiles.set(number, tile(number));
  const t = tiles.get(number);
  const v = (name, other = 0) => (unit.levels[name] ?? other) / FULL;
  // Colour mixing on a white source, with the warm filter on top.
  const warm = [0, 0.28, 0.58];
  const rgb = ["cyan", "magenta", "yellow"].map((c, i) =>
    Math.round(255 * (1 - v(c)) * (1 - warm[i] * v("cto"))));
  const colour = `rgb(${rgb.join(" ")})`;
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
  t.e.title = wheel ? "A colour wheel is in use. Its colour is not shown." : "";
  t.level.textContent = `${Math.round(dimmer * 100)}%`;
  t.e.classList.toggle("held", unit.programmer);
  t.e.setAttribute("aria-pressed", unit.selected);
}

let lastPicked = null;
function pick(number, range) {
  if (!state) return;
  let now = [...state.selection];
  if (range && lastPicked !== null) {
    const [a, b] = [Math.min(number, lastPicked), Math.max(number, lastPicked)];
    const between = state.units.map((u) => u.number).filter((n) => n >= a && n <= b);
    now = now.concat(between.filter((n) => !now.includes(n)));
  } else if (now.includes(number)) now = now.filter((n) => n !== number);
  else now.push(number);
  lastPicked = number;
  // Two quick clicks must both count, before the next state arrives.
  state.selection = now;
  run(now.length ? `f ${now.join(" ")}` : "f none");
}

// -- values ---------------------------------------------------------------

const title = (name) => {
  const words = name.replaceAll("_", " ");
  return name === "cto" ? "CTO" : words[0].toUpperCase() + words.slice(1);
};

// Stepped attributes, such as wheels, are set as the DMX value in the chart
// from the maker. The others are in percent.
function fader(attribute) {
  const { name, snap } = attribute;
  const e = make("label", "fader");
  const input = make("input");
  const out = make("output");
  Object.assign(input, { type: "range", min: 0, max: snap ? 255 : 100, step: snap ? 1 : 0.1 });
  e.append(make("span", "", title(name)), input, out);
  const f = { e, input, out, gesture: null, until: 0 };
  input.addEventListener("input", () => {
    f.gesture ??= newGesture();
    f.until = performance.now() + 400;
    out.textContent = snap ? `dmx ${input.value}` : `${Math.round(input.value)}%`;
    send([`${name} ${snap ? "dmx " : ""}${input.value}`], f.gesture, name);
  });
  // A drag that ends where it began gives no change event.
  for (const end of ["change", "pointerup", "pointercancel", "blur"])
    input.addEventListener(end, () => { f.gesture = null; });
  const place = POSITION.includes(name) ? "position-faders" : MAIN.includes(name) ? "main-faders" : "more-faders";
  $(place).append(e);
  if (name === "dimmer") $(place).append($("colour-row"));
  return f;
}

function drawFader(attribute, enabled) {
  const { name, snap, value, mixed, programmer } = attribute;
  if (!faders.has(name)) faders.set(name, fader(attribute));
  const f = faders.get(name);
  f.input.disabled = !enabled;
  f.e.classList.toggle("held", programmer);
  // Do not pull the handle out of the hand.
  if (f.gesture !== null || performance.now() < f.until) return;
  const shown = snap ? value >> 8 : (value / FULL) * 100;
  f.input.value = shown;
  f.out.textContent = !enabled ? "" : mixed ? "mixed" : snap ? `dmx ${shown}` : `${Math.round(shown)}%`;
}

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
  const lines = ["cyan", "magenta", "yellow"].map((name, i) => {
    const part = parseInt(event.target.value.slice(1 + 2 * i, 3 + 2 * i), 16) / 255;
    return `${name} ${((1 - part) * 100).toFixed(1)}`;
  });
  send(lines, colourGesture, "colour");
});
for (const end of ["change", "blur"]) $("colour").addEventListener(end, () => { colourGesture = null; });

// -- lists ----------------------------------------------------------------

// Rebuild a list only when it changed, so buttons do not vanish under a click.
const drawn = {};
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

const seconds = (n) => `${Number(n.toFixed(2))} s`;

function cueRow(cue) {
  const row = make("li");
  const b = make("button", cue.current ? "current" : cue.next ? "next" : "");
  const [up, down, delay] = cue.time ?? [state.default_time, state.default_time, 0];
  let time = up === down ? seconds(up) : `${seconds(up)} up, ${seconds(down)} down`;
  if (delay) time += `, after ${seconds(delay)}`;
  if (cue.follow !== null) time += `, next cue at ${seconds(cue.follow)}`;
  b.append(make("b", "", cue.number), make("span", "", time),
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
  $("follow").value = cue.follow ?? "";
  draw();
}

// "1" and "1.0" are the same cue.
const cueCalled = (number) =>
  state?.cues.find((c) => number !== "" && Number(c.number) === Number(number));

// -- drawing --------------------------------------------------------------

function draw() {
  const s = state;
  $("file").textContent = `${s.file ?? "Example show"}${s.saved ? "" : ", not saved"}`;
  $("output").textContent = s.sending ? "Sending to lights" : "Dry run, nothing is sent";
  $("output").classList.toggle("sending", s.sending);
  s.units.forEach(drawUnit);

  const enabled = s.selection.length > 0;
  $("values").classList.toggle("off", !enabled);
  const count = s.selection.length;
  $("values-title").textContent = !enabled ? "Select units to set values" : `Values for ${count} ${count === 1 ? "unit" : "units"}`;
  const place = (a) => (MAIN.includes(a.name) ? MAIN.indexOf(a.name) : MAIN.length);
  [...s.attributes].sort((a, b) => place(a) - place(b)).forEach((a) => drawFader(a, enabled));
  const level = (name) => (s.attributes.find((a) => a.name === name)?.value ?? 0) / FULL;
  if (padGesture === null && performance.now() > padUntil) placeDot(level("pan"), level("tilt"));
  $("colour").disabled = !enabled;
  if (colourGesture === null && performance.now() > colourUntil) {
    const colour = "#" + ["cyan", "magenta", "yellow"]
      .map((c) => Math.round(255 * (1 - level(c))).toString(16).padStart(2, "0")).join("");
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
  list("cues", s.cues, cueRow);
  for (const [i, row] of [...$("cues").children].entries())
    row.firstChild.setAttribute("aria-pressed", s.cues[i].number === chosen);
  $("no-cues").hidden = s.cues.length > 0;

  const live = s.cues.find((c) => c.current);
  let status = live ? `Cue ${live.number}` : "No cue is live";
  if (s.paused) status += " is paused";
  else if (s.fading) status += live ? " is fading" : ", fading out";
  else if (live) status += " is live";
  if (s.follow_left !== null) status += `, next cue in ${s.follow_left.toFixed(1)} s`;
  $("status").textContent = status;
  $("go").disabled = !s.cues.some((c) => c.next);
  $("back").disabled = !live;
  $("release").disabled = !live;
  $("pause").textContent = s.paused ? "Resume" : "Pause";
  $("pause").classList.toggle("on", s.paused);

  const known = Boolean(cueCalled($("cue-number").value));
  $("store").textContent = known ? "Update" : "Store";
  $("store").disabled = !s.programmer;
  $("goto").disabled = $("delete").disabled = $("times").disabled = !known;
}

// -- buttons --------------------------------------------------------------

const click = (id, action) => $(id).addEventListener("click", action);
const submit = (id, action) => $(id).addEventListener("submit", (event) => {
  event.preventDefault();
  action();
});
click("go", () => run("g"));
click("back", () => run("b"));
click("pause", () => run("p"));
click("release", () => run("r"));
click("undo", () => run("undo"));
click("redo", () => run("redo"));
click("clear", () => run("clear"));
click("all", () => run("f all"));
click("none", () => run("f none"));
click("save", () => {
  if (state?.file) return run("save");
  $("line").value = "save shows/my-show.json";
  $("line").focus();
  say("Choose a file name and press Enter.", false);
});
const number = () => $("cue-number").value.trim();
submit("edit-cue", () => { if (!$("store").disabled) run(`store ${number()}`); });
click("goto", () => run(`c ${number()}`));
click("delete", () => run(`delete cue ${number()}`));
click("set-times", () => {
  const value = (id, other) => $(id).value.trim() || other;
  const up = value("up", String(state.default_time));
  run(`time ${number()} ${up} ${value("down", up)} ${value("delay", "0")}`,
    `follow ${number()} ${value("follow", "off")}`);
});
$("cue-number").addEventListener("input", () => {
  const cue = cueCalled(number());
  if (!cue) chosen = null;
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
