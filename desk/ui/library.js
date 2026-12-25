"use strict";
// The editor of one effect of the library, opened from the part "Effect library".
// It only sends commands (`effect N set`, `action` and `step`), so an effect that
// runs shows each change at once. Fields are made once and then only filled, so
// that what is being typed stays when news comes.

const NEW_BEATS = 4;
const inSeconds = (us) => String(Number((us / 1e6).toFixed(3)));
/** From the start of an action or a step to that of the next one. */
const partLasts = (p) => p.step_us ?? p.fade_us + p.dwell_us;
/** Rows as ranges, since a command takes `K` or `K thru M`. */
const ranges = (rows) => rows.reduce((all, k) => {
  const last = all[all.length - 1];
  if (last && last[1] === k - 1) last[1] = k;
  else all.push([k, k]);
  return all;
}, []);
const rangeWords = ([first, last]) => (first === last ? `${first}` : `${first} thru ${last}`);

function levelText(attribute, level) {
  const physical = state.attributes.find((a) => a.name === attribute)?.physical;
  if (level === "Background") return "background";
  if ("Value" in level) return valueText(level.Value, physical);
  if ("Plus" in level) return `background +${valueText(level.Plus)}`;
  if ("Minus" in level) return `background -${valueText(level.Minus)}`;
  if ("Preset" in level) {
    const preset = state.presets.find((p) => p.id === level.Preset);
    return preset ? `preset ${preset.number} ${preset.name}` : "a preset that is gone";
  }
  const all = Object.values(level.Units);
  return `${valueText(Math.min(...all), physical)} to ${valueText(Math.max(...all), physical)}`;
}
const levelsText = (levels) => Object.entries(levels).map(([a, l]) => `${a} ${levelText(a, l)}`).join(", ") || "none";

/**
 * Fill a field from the state. Not while it is being typed in, and not before
 * the state tells what came of what was sent. `fresh` fills it anyway, as it
 * is about something else now.
 */
function holds(input, value, fresh) {
  if (!fresh && (document.activeElement === input || !settled() || input.dataset.has === value)) return;
  input.value = input.dataset.has = value;
}

/** A field or a choice with its name. `keep` gets what was put in it. */
function labelled(text, e, keep) {
  const row = make("label", "", text);
  e.ariaLabel = text;
  row.append(e);
  if (keep) e.addEventListener("change", () => {
    // Filled again from the state, also if the desk says no.
    delete e.dataset.has;
    const value = e.value.trim();
    if (value !== "") keep(value);
  });
  return Object.assign(e, { row });
}
const entry = (text, keep, more = {}) =>
  labelled(text, Object.assign(make("input"), { autocomplete: "off", inputMode: "decimal", size: 6, ...more }), keep);
function choice(text, options, keep) {
  const e = make("select");
  for (const [value, words] of options) e.append(new Option(words, value));
  return labelled(text, e, keep);
}

/** `done` closes the editor. */
function effectEditor(done) {
  const e = make("div", "editor");
  let o = null; // the effect that is edited
  let chosen = new Set(); // rows, from 1
  const tell = (...lines) => send(lines, newGesture(), "typed");
  const set = (words) => tell(`effect ${o.number} set ${words}`);

  const top = make("div", "row top");
  const heading = make("strong");
  top.append(heading, button("Done", done));

  const general = make("div", "general");
  const name = entry("Name", (v) => tell(`name effect ${o.number} ${v}`), { inputMode: "text", maxLength: 60, size: 14 });
  const time = entry("Cycle time, s", (v) => set(`time ${v}`));
  const beats = entry("Beats", (v) => set(`beats ${v}`));
  beats.title = `The cycle goes by time or by the beats of a speed master. Fill in the one you want, for example ${NEW_BEATS} beats`;
  const master = choice("Speed master", [], (v) => set(`master ${v}`));
  const fillMasters = filled(master, ([value, text]) => new Option(text, value));
  const order = choice("Order", ["forward", "reverse", "bounce", "random"].map((v) => [v, title(v)]), (v) => set(`order ${v}`));
  const run = choice("Runs", [["on", "Until stopped"], ["time", "For seconds"], ["cycles", "For cycles"]],
    (v) => set(`run ${v === "on" ? "on" : v === "time" ? "10" : "1 cycles"}`));
  const howLong = entry("How long", (v) => set(run.value === "cycles" ? `run ${v} cycles` : `run ${v}`));
  const seed = choice("Random", [["number", "Same number"], ["new", "New each time"]],
    (v) => set(`seed ${v === "new" ? "new" : 1}`));
  const seedNumber = entry("Number", (v) => set(`seed ${v}`), { inputMode: "numeric" });
  seedNumber.ariaLabel = "Random number";
  const grouping = choice("Grouping", [["spread", "Spread"], ["of", "In groups"]],
    (v) => set(`grouping ${v === "of" ? 2 : "spread"}`));
  const groups = entry("Groups", (v) => set(`grouping ${v}`), { inputMode: "numeric" });
  const trail = choice("Trail", [["even", "Even"], ["solo", "Solo"], ["percent", "Percent"]],
    (v) => set(`trail ${v === "percent" ? 10 : v}`));
  const trailPercent = entry("Trail, %", (v) => set(`trail ${v}`));
  general.append(...[name, time, beats, master, order, run, howLong, seed, seedNumber, grouping, groups, trail, trailPercent].map((f) => f.row));
  const check = (text, word) => {
    const box = Object.assign(make("input"), { type: "checkbox" });
    const row = make("label", "check");
    row.append(box, text);
    box.addEventListener("change", () => set(`${word} ${box.checked ? "on" : "off"}`));
    general.append(row);
    return { box, row };
  };
  const build = check("Build", "build");
  build.row.title = "Units stay on until the end of the cycle";
  const negative = check("Negative", "negative");
  negative.row.title = "The on-state and the off-state change places";

  // -- the chart of steps or actions, and what is done with the chosen rows --
  const chart = make("div", "chart");
  const head = make("div", "line head");
  const lines = make("div", "lines");
  chart.append(head, lines);
  let part = null; // "step" or "action"
  let rows = [];
  const note = make("p", "none");

  const picked = () => [...chosen].sort((a, b) => a - b);
  /** One command for each range of the chosen rows, all in one go. */
  const onChosen = (words) => {
    if (!chosen.size) return say(`Choose ${part}s first.`, true);
    tell(...ranges(picked()).map((r) => `effect ${o.number} ${part} ${rangeWords(r)} ${words}`));
  };
  /** For what is dealt out over the rows, so it cannot go in pieces. */
  const onOneRange = (words) => {
    if (ranges(picked()).length > 1) return say(`Choose ${part}s that are next to each other for this.`, true);
    onChosen(words);
  };

  const tools = make("div", "tools");
  const counted = make("p", "none");
  const times = make("div", "general");
  const timeFields = (of) => of.map(([text, word, key]) => {
    const f = entry(text, (v) => onChosen(`${word} ${v}`), { placeholder: "" });
    return { f, key };
  });
  const TIMES = {
    step: timeFields([["Step time, s", "step", "step_us"], ["In time, s", "in", "in_us"], ["Dwell, s", "dwell", "dwell_us"], ["Decay, s", "decay", "decay_us"]]),
    action: timeFields([["Time, s", "time", "fade_us"], ["Dwell, s", "dwell", "dwell_us"], ["Step time, s", "step", "step_us"]]),
  };
  const levels = make("form", "general");
  const state_ = choice("State", [["on", "On-state"], ["off", "Off-state"]]);
  const attribute = choice("Attribute", []);
  const fillAttributes = filled(attribute, (a) => new Option(title(a), a));
  const level = entry("Level", null, { inputMode: "text", placeholder: "50, background", size: 12 });
  const levelWords = () => (part === "step" ? `${state_.value} ` : "");
  levels.append(state_.row, attribute.row, level.row, make("button", "", "Set level"));
  levels.addEventListener("submit", (event) => {
    event.preventDefault();
    const value = level.value.trim();
    if (!value) return say("Type a level, for example 50 or background.", true);
    const words = `${levelWords()}${attribute.value} ${value}`;
    if (/\bthru\b/.test(value)) onOneRange(words);
    else onChosen(words);
  });
  const preset = choice("Preset", [], (v) => {
    onChosen(`${levelWords()}preset ${v}`);
    preset.value = "";
  });
  const fillPresets = filled(preset, ([value, text]) => new Option(text, value));
  levels.append(preset.row);
  // A bare number is percent, also where the chart shows degrees or kelvin.
  const unitHint = make("p", "none");
  const showHint = () => {
    const physical = state.attributes.find((a) => a.name === attribute.value)?.physical;
    const example = showing === "real" && physical ? (physical.unit === "K" ? "3200k" : "270deg") : null;
    level.placeholder = example ?? "50, background";
    unitHint.hidden = !example;
    setText(unitHint, example ? `Write ${physical.unit === "K" ? "kelvin" : "degrees"} with the unit, as ${example}. A bare number is percent.` : "");
  };
  attribute.addEventListener("change", showHint);
  const buttons = make("div", "row");
  const units = button("Use the selected units", () => onOneRange("units"));
  units.title = "Deal the selected units out over the chosen steps";
  const all = button("All", () => { chosen = new Set(rows.map((_, i) => i + 1)); choose(); });
  const none = button("None", () => { chosen.clear(); choose(); });
  // From the last range to the first, so that the numbers of those before stay.
  const change = (what) => {
    if (!chosen.size) return say(`Choose ${part}s first.`, true);
    tell(...ranges(picked()).reverse().map((r) => `effect ${o.number} ${part} ${rangeWords(r)} ${what}`));
    chosen.clear();
    choose();
  };
  const insert = button("Insert before", () => change("insert"));
  insert.title = "New ones before each range of chosen rows, as many as are in it";
  const add = button("Add at the end", () => tell(`effect ${o.number} ${part} ${rows.length + 1} insert`));
  const remove = button("Delete", () => change("delete"));
  buttons.append(all, none, insert, add, remove, units);
  tools.append(counted, buttons, times, levels, unitHint);
  e.append(top, general, note, chart, tools);
  // A field that goes away with text in it still tells of the change. By then
  // there is no effect to change, so it must not get to the field's listener.
  e.addEventListener("change", (event) => { if (!o) event.stopPropagation(); }, true);

  const parts = () => (part === "step" ? o.effect.kind.Step.steps : o.effect.kind.Absolute);
  /** How long each part of a time is. With beats they are shares of the cycle. */
  const scale = () => {
    const sum = parts().reduce((all, p) => all + partLasts(p), 0);
    return o.effect.cycle.Time && sum ? o.effect.cycle.Time / sum : 1;
  };
  /** The fields for the chosen rows show what all of them have. */
  const showChosen = (fresh) => {
    if (!part) return;
    const these = picked().map((k) => parts()[k - 1]);
    const by = scale();
    for (const { f, key } of TIMES[part]) {
      const found = new Set(these.map((p) => (p[key] === null ? "" : inSeconds(p[key] * by))));
      holds(f, found.size === 1 ? [...found][0] : "", fresh);
      f.placeholder = found.size > 1 ? "differ" : "";
    }
    setText(counted, chosen.size ? `${chosen.size} of ${rows.length} chosen` : `Choose ${part}s to change them.`);
  };
  /** Another choice of rows. */
  const choose = () => {
    rows.forEach((r, i) => {
      r.box.checked = chosen.has(i + 1);
      r.e.classList.toggle("picked", r.box.checked);
    });
    showChosen(true);
  };

  const COLUMNS = {
    step: ["Units", "Step", "In", "Dwell", "Decay", "On-state", "Off-state"],
    action: ["Time", "Dwell", "Step time", "Levels"],
  };
  const newRow = () => {
    const line = make("label", "line");
    const box = Object.assign(make("input"), { type: "checkbox" });
    const number = make("b");
    const first = make("span", "which");
    first.append(box, number);
    const cells = COLUMNS[part].map((text) => {
      const c = make("span");
      c.dataset.name = text;
      return c;
    });
    line.append(first, ...cells);
    lines.append(line);
    const k = rows.length + 1;
    setText(number, String(k));
    box.ariaLabel = `${title(part)} ${k}`;
    box.addEventListener("change", () => {
      if (box.checked) chosen.add(k);
      else chosen.delete(k);
      choose();
    });
    rows.push({ e: line, box, cells });
  };

  const drawRows = () => {
    const all = parts();
    while (rows.length > all.length) rows.pop().e.remove();
    while (rows.length < all.length) newRow();
    for (const k of chosen) if (k > all.length) chosen.delete(k);
    const by = scale();
    const t = (us) => `${inSeconds(us * by)} s`;
    all.forEach((p, i) => {
      const texts = part === "step"
        ? [o.step_units[i].join(", ") || "none", t(p.step_us), t(p.in_us), t(p.dwell_us), t(p.decay_us), levelsText(p.on), levelsText(p.off)]
        : [t(p.fade_us), t(p.dwell_us), p.step_us === null ? `(${t(partLasts(p))})` : t(p.step_us), levelsText(p.levels)];
      texts.forEach((text, c) => setText(rows[i].cells[c], text));
      rows[i].box.checked = chosen.has(i + 1);
      rows[i].e.classList.toggle("picked", chosen.has(i + 1));
    });
  };

  const draw = (now) => {
    const { effect } = now;
    const [kind, of] = Object.entries(effect.kind)[0];
    // Another kind has other rows and fields.
    const fresh = o?.id !== now.id || Object.keys(o.effect.kind)[0] !== kind;
    o = now;
    setText(heading, `${o.number}: ${effectKind(effect)} effect`);
    if (fresh) {
      chosen = new Set();
      part = { Step: "step", Absolute: "action" }[kind] ?? null;
      chart.className = `chart ${part}`;
      lines.replaceChildren();
      rows = [];
      head.replaceChildren(...(part ? ["", ...COLUMNS[part]] : []).map((text) => make("span", "", text)));
      for (const f of part ? TIMES[part] : []) delete f.f.dataset.has;
      times.replaceChildren(...(part ? TIMES[part].map((f) => f.f.row) : []));
      level.value = "";
    }
    holds(name, o.name, fresh);
    // Each attribute of a random effect has a cycle of its own, and no order.
    const random = kind === "Random";
    for (const f of [time, beats, master, order]) f.row.hidden = random;
    const inBeats = effect.cycle.Beats;
    holds(time, inBeats ? "" : inSeconds(effect.cycle.Time), fresh);
    holds(beats, inBeats ? String(inBeats.beats / 100) : "", fresh);
    if (fillMasters([["", "none"], ...state.speed_masters.map((m) => [String(m.number), m.name === null ? String(m.number) : `${m.number} ${m.name}`])])) delete master.dataset.has;
    master.disabled = !inBeats;
    holds(master, inBeats ? String(inBeats.master) : "", fresh);
    holds(order, effect.order.toLowerCase(), fresh);
    const runs = effect.run;
    holds(run, runs === "On" ? "on" : "Time" in runs ? "time" : "cycles", fresh);
    howLong.row.hidden = runs === "On";
    holds(howLong, runs === "On" ? "" : "Time" in runs ? inSeconds(runs.Time) : String(runs.Cycles), fresh);
    holds(seed, effect.seed === "New" ? "new" : "number", fresh);
    seedNumber.row.hidden = effect.seed === "New";
    holds(seedNumber, effect.seed === "New" ? "" : String(effect.seed.Number), fresh);
    grouping.row.hidden = kind === "Step";
    groups.row.hidden = kind === "Step" || effect.grouping === "Spread";
    holds(grouping, effect.grouping === "Spread" ? "spread" : "of", fresh);
    holds(groups, effect.grouping === "Spread" ? "" : String(effect.grouping.Of), fresh);
    trail.row.hidden = kind === "Step" || random;
    trailPercent.row.hidden = trail.row.hidden || typeof effect.trail === "string";
    holds(trail, typeof effect.trail === "string" ? effect.trail.toLowerCase() : "percent", fresh);
    holds(trailPercent, typeof effect.trail === "string" ? "" : String(effect.trail.Percent), fresh);
    build.row.hidden = negative.row.hidden = kind !== "Step";
    if (kind === "Step" && (fresh || settled())) [build.box.checked, negative.box.checked] = [of.build, of.negative];

    chart.hidden = tools.hidden = !part;
    note.hidden = !(part && effect.cycle.Beats);
    setText(note, "With beats, the times are shares of the cycle.");
    if (!part) return;
    state_.row.hidden = units.hidden = part !== "step";
    drawRows();
    // Those of the effect first.
    const own = parts().flatMap((p) => Object.keys(part === "step" ? { ...p.on, ...p.off } : p.levels));
    const was = attribute.value;
    if (fillAttributes([...new Set([...own, ...state.attributes.map((a) => a.name)])]) && was) attribute.value = was;
    showHint();
    fillPresets([["", "Choose"], ...state.presets.map((p) => [String(p.number), `${p.number} ${p.name}`])]);
    showChosen(fresh);
  };
  /** The next effect starts afresh, also if it is the same one. */
  const close = () => { o = null; };
  return { e, draw, close };
}
