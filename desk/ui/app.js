"use strict";
// The first control page. What it has in common with the canvas is in common.js.

let chosen = null; // cue number the edit fields show
const faders = new Map();
const tiles = new Map();

function say(text, error) {
  $("reply").textContent = text;
  $("reply").classList.toggle("error", error);
}

// -- units ----------------------------------------------------------------

function drawUnits(units) {
  const numbers = units.map((u) => u.number).join();
  if (numbers !== drawnUnits) {
    // In order of number, wherever a new one belongs.
    drawnUnits = numbers;
    tiles.clear();
    $("units").replaceChildren();
  }
  units.forEach((unit) => {
    if (!tiles.has(unit.number)) {
      tiles.set(unit.number, tile(unit.number));
      $("units").append(tiles.get(unit.number).e);
    }
    drawTile(tiles.get(unit.number), unit);
  });
}
let drawnUnits = "";
const drawBars = cellBars({ box: $("cells"), all: $("all-cells"), bars: $("bars") });
const drawEffects = effectsPanel({
  form: $("new-effect"), on: $("effect-on"), toRow: $("effect-to-row"), toName: $("effect-to-name"), to: $("effect-to"),
  colourRow: $("effect-colour-row"), colour: $("effect-colour"), running: $("running"),
});
const drawRows = listRows($("lists"));

// -- values ---------------------------------------------------------------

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

const theList = () => state.lists.find((l) => l.chosen);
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
  $("installed-plugins").hidden = !s.installed.length;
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
  drawRows(s.lists);
  $("lists").hidden = s.lists.length < 2;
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
