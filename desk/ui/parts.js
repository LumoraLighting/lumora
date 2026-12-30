"use strict";
// What can be put on the canvas. Each part has a name and says in a few words
// what it is. `make` fills the element it gets, for the part `o` of the page, and
// returns how it shows a new state (`draw`) and, if it moves by itself, each
// frame (`frame`). `list` is for parts that belong to one cue list.

// -- controls that several parts use ----------------------------------------

/** Follow a pointer on `e`. `move` gets the place in it, 0 to 1 from the top left,
 *  and the gesture, which makes one undo step of it all. */
function dragging(e, move) {
  let gesture = null;
  let until = 0;
  const at = (event) => {
    const box = e.getBoundingClientRect();
    const part = (v) => Math.min(1, Math.max(0, v));
    until = performance.now() + 400;
    move(part((event.clientX - box.left) / box.width), part((event.clientY - box.top) / box.height), gesture);
  };
  e.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || gesture !== null) return;
    e.setPointerCapture(event.pointerId);
    gesture = newGesture();
    at(event);
  });
  e.addEventListener("pointermove", (event) => { if (gesture !== null && e.hasPointerCapture(event.pointerId)) at(event); });
  for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) e.addEventListener(end, () => { gesture = null; });
  return {
    // Do not pull it out of the hand.
    free: () => gesture === null && performance.now() > until,
    keep: () => { until = performance.now() + 400; },
  };
}

/** A fader from `least` to `most`. `lines` turns its position into commands, or
 *  into what `deliver` sends instead. */
function upright(name, key, most, lines, show = percent, by = 1, least = 0, deliver = send) {
  const e = make("div", "fader");
  const track = make("div", "track");
  const fill = make("i");
  const out = make("span");
  track.append(fill, out);
  e.append(track, make("b", "", name));
  Object.assign(track, { tabIndex: 0, role: "slider", ariaLabel: name, ariaOrientation: "vertical", ariaValueMin: least, ariaValueMax: most });
  let now = 0;
  let refusal = ""; // why it cannot be moved, if it cannot
  const place = (value, text = show(value)) => {
    now = value;
    // From zero, which can be in the middle.
    const part = (v) => (Math.min(most, Math.max(least, v)) - least) / (most - least);
    const height = `${Math.abs(part(value) - part(0)) * 100}%`;
    if (fill.style.height !== height) fill.style.height = height;
    if (least < 0) {
      fill.style.bottom = `${Math.min(part(value), part(0)) * 100}%`;
      fill.classList.toggle("down", value < 0);
    }
    if (out.textContent !== text) out.textContent = text;
    track.ariaValueNow = Math.round(value);
    track.ariaValueText = text;
  };
  const put = (value, gesture) => {
    if (refusal) return say(refusal, true);
    place(value);
    deliver(lines(value), gesture, key);
  };
  const step = most > 100 ? 1 : Math.min(0.1, by / 10);
  const round = (v) => Number((Math.round(v / step) * step).toFixed(step < 0.1 ? 3 : 1));
  const hand = dragging(track, (_, y, gesture) => put(round(least + (1 - y) * (most - least)), gesture));
  let keys = null; // holding a key down is one gesture
  track.addEventListener("keydown", (event) => {
    const up = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }[event.key];
    if (!up) return;
    event.preventDefault();
    keys ??= newGesture();
    hand.keep();
    put(Math.min(most, Math.max(least, now + up * (event.shiftKey ? 10 : 1) * by)), keys);
  });
  track.addEventListener("keyup", () => { keys = null; });
  return {
    e,
    free: hand.free,
    set(value, { text, held = false, off = false, fixed = "" } = {}) {
      refusal = off ? "Select units first." : fixed;
      track.ariaReadOnly = Boolean(fixed);
      e.classList.toggle("held", held);
      e.classList.toggle("off", off);
      if (hand.free()) place(value, off ? "" : text);
    },
  };
}

/** What a master can do, by what `holds` takes. */
const HOLDS = {
  dimmer: "Dimmers", colour: "Colour", position: "Position", beam: "Beam", all: "All values",
  effects: "Size of effects", speed: "Speed of effects", lists: "Level of cue lists", rate: "Speed of cues",
};

/** All masters beside each other, and under them what the chosen one is over. */
function masters(body) {
  const GRAND = "grand";
  let chosen = null; // an id, or the grand master
  const box = make("div", "racked");
  const rack = make("div", "faders rack");
  const faders = new Map();
  const one = (id) => state.masters.find((m) => m.id === id);
  const fillRack = filled(rack, ([id, name, least, most]) => {
    const f = upright(name, `master ${id}`, most, (v) => [id === GRAND ? `master ${v}` : `master ${one(id).number} ${v}`], percent, 1, least);
    const b = button(name, () => { chosen = chosen === id ? null : id; draw(); }, "choose");
    b.title = `What ${name} is over`;
    f.e.querySelector("b").replaceWith(b);
    f.name = b;
    faders.set(id, f);
    return f.e;
  });

  const row = (text, ...what) => {
    const e = make("div", "over");
    e.append(make("span", "", text), ...what);
    return e;
  };
  /** Chips for what is in it, and a list to add from. `command` goes before `add` and `remove`. */
  const over = (text, command) => {
    const chips = make("div", "chips");
    const add = make("select");
    add.ariaLabel = `${text}: add`;
    const fill = filled(chips, ([name, gone]) => {
      if (!gone) return make("span", "", name);
      const b = button(name, () => run(`${command()} remove ${gone}`));
      b.title = `Take ${name} away`;
      b.append(symbol("away"));
      return b;
    });
    const fillAdd = filled(add, ([value, name]) => new Option(name, value));
    add.addEventListener("change", () => {
      const what = add.value;
      add.value = "";
      add.blur();
      if (what !== "selected") return run(`${command()} add ${what}`);
      if (!state.selection.length) return say("Select units first.", true);
      run(`${command()} add unit ${state.selection.join(" ")}`);
    });
    return {
      e: row(text, chips, add),
      draw(all, nothing, lists) {
        const units = (all ?? []).filter((o) => o.kind === "unit").map((o) => o.which);
        const rest = (all ?? []).filter((o) => o.kind !== "unit");
        fill([
          ...(units.length ? [[units.length === 1 ? `unit ${units[0]}` : `${units.length} units`, `unit ${units.join(" ")}`]] : []),
          ...rest.map((o) => [o.name, `${o.kind} ${o.which}`]),
          ...(all?.length ? [] : [[nothing, null]]),
        ]);
        const things = lists ? state.lists : state.groups;
        const tags = new Map(things.flatMap((o) => o.tags).map((t) => [t.toLowerCase(), t]));
        const there = new Set(rest.map((o) => `${o.kind} ${o.which}`.toLowerCase()));
        if (document.activeElement === add) return;
        fillAdd([
          ["", "Add"],
          ...(lists ? [] : [["selected", "Selected units"]]),
          ...things.map((o) => (lists ? [`list ${o.number}`, listName(o)] : [`group ${o.number}`, `Group ${o.name}`])),
          ...[...tags.values()].map((t) => [`tag ${t}`, `Tag ${t}`]),
        ].filter(([value]) => !there.has(value.toLowerCase())));
        add.value = "";
      },
    };
  };

  const setup = make("div", "master-setup");
  const name = field("Name", { ariaLabel: "Name of the master", maxLength: 60 });
  name.addEventListener("keydown", (event) => { if (event.key === "Enter") name.blur(); });
  name.addEventListener("change", () => { if (name.value.trim()) run(`name master ${one(chosen).number} ${name.value.trim()}`); });
  const remove = button("Delete", () => { run(`delete master ${one(chosen).number}`); chosen = null; });
  const holds = make("select");
  holds.ariaLabel = "Holds back";
  const fillHolds = filled(holds, ([value, text]) => new Option(text, value));
  holds.addEventListener("change", () => { run(`holds ${one(chosen).number} ${holds.value}`); holds.blur(); });
  const under = make("select");
  under.ariaLabel = "Under";
  const fillUnder = filled(under, ([value, text]) => new Option(text, value));
  under.addEventListener("change", () => { run(`under ${one(chosen).number} ${under.value}`); under.blur(); });
  const top = make("div", "row");
  top.append(name, remove);
  const scope = over("Is over", () => `scope ${one(chosen).number}`);
  const free = over("Leaves alone", () => "exempt grand");
  const lit = over("Blackout leaves alone", () => "exempt blackout");
  const what = row("Holds back", holds);
  const above = row("Under", under);
  setup.append(top, what, scope.e, above, free.e, lit.e);

  const form = make("form", "row");
  const fresh = field("Name of a master", { maxLength: 60 });
  form.append(fresh, make("button", "", "New master"));
  let made = null; // the name of one that was just made, to choose it
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = fresh.value.trim();
    if (!text) return say("Give the master a name first.", true);
    if (state.masters.some((m) => m.name.toLowerCase() === text.toLowerCase())) return say(`${text} is there already.`, true);
    made = text;
    run(`submaster ${text}`);
    fresh.value = "";
  });
  box.append(rack, setup, form);
  body.append(box);

  /** What `holds` would take for what it does now. */
  const doing = (m) => {
    const parts = m.parts?.join(" ") ?? "";
    return m.does === "values" ? parts || "all" : `${m.does} ${parts}`.trim();
  };
  const pace = (m) => m.does === "speed" || m.does === "rate";
  const below = (m, id) => {
    for (let n = 0, at = m; at && n <= state.masters.length; n++) {
      if (at.id === id) return true;
      at = state.masters.find((o) => o.number === at.under);
    }
    return false;
  };
  function draw() {
    const now = made && state.masters.find((m) => m.name === made);
    if (now) [chosen, made] = [now.id, null];
    if (chosen !== GRAND && !one(chosen)) chosen = null;
    fillRack([[GRAND, "Grand", 0, 100], ...state.masters.map((m) => [m.id, m.name, m.least, m.most])]);
    for (const [id, f] of faders) {
      const level = id === GRAND ? state.master : one(id)?.level;
      if (level === undefined) { faders.delete(id); continue; }
      f.set(level, { held: level !== 100 });
      f.name.ariaPressed = id === chosen;
    }
    setup.hidden = !chosen;
    if (!chosen) return;
    const m = one(chosen);
    for (const e of [top, what, scope.e, above]) e.hidden = !m;
    for (const e of [free.e, lit.e]) e.hidden = !!m;
    if (!m) {
      free.draw(state.exempt.grand, "Nothing");
      lit.draw(state.exempt.blackout, "Nothing");
      return;
    }
    if (document.activeElement !== name) name.value = m.name;
    const lists = m.does === "lists" || m.does === "rate";
    scope.draw(m.over, lists ? "All cue lists" : "All units", lists);
    const own = doing(m);
    if (document.activeElement !== holds) {
      const ways = { ...HOLDS, ...Object.fromEntries(Object.keys(state.features).map((f) => [f, title(f)])) };
      ways[own] ??= title(own.replaceAll(" ", ", "));
      fillHolds(Object.entries(ways));
      holds.value = own;
    }
    if (document.activeElement !== under) {
      const others = state.masters.filter((o) => pace(o) === pace(m) && !below(o, m.id));
      fillUnder([["off", "No other master"], ...others.map((o) => [String(o.number), o.name])]);
      under.value = m.under ?? "off";
    }
  }
  return { draw };
}

/** The name of a fader. Press it to type a value, or with `offset` an offset. */
function typedName(name, snap, physical, offset = false) {
  const b = button(title(name), () => {
    const input = field(`${title(name)} value`, { placeholder: "" });
    let open = true; // taking the field away blurs it too
    const back = () => { if (open) { open = false; input.replaceWith(b); } };
    input.addEventListener("blur", back);
    input.addEventListener("keydown", (event) => {
      event.stopPropagation();
      if (event.key !== "Enter" && event.key !== "Escape") return;
      event.preventDefault(); // or it presses the button that comes back
      let text = input.value.trim();
      back();
      b.focus();
      if (event.key === "Escape" || !text) return;
      // A plain number is in the unit that is shown.
      if (/^[-+\d.,]+(\s+thru\s+[-+\d.,]+)?$/i.test(text)) {
        if (offset ? false : snap || showing === "dmx") text = `dmx ${text}`;
        else if (showing === "real" && physical) text += physical.unit;
      }
      send([`${offset ? "offset " : ""}${name} ${text}`], null, "typed");
    });
    b.replaceWith(input);
    input.focus();
  }, "name");
  if (offset) b.title = `Type an offset, such as ${physical ? (physical.unit === "K" ? "-500K" : "-20deg") : "-20"} or off`;
  else b.title = physical ? `Type a value, such as ${physical.unit === "K" ? "4000K" : "20deg"} or 50%` : "Type a value";
  return b;
}

/** A field to set two things at once, with a dot where they are. */
function pad(kind, name, key, lines) {
  const e = make("div", `pad ${kind}`);
  const dot = make("i");
  e.append(dot);
  Object.assign(e, { role: "img", ariaLabel: name });
  const place = (x, y) => Object.assign(dot.style, { left: `${x * 100}%`, top: `${y * 100}%` });
  const hand = dragging(e, (x, y, gesture) => {
    if (!state?.selection.length) return say("Select units first.", true);
    place(x, y);
    send(lines(x, y), gesture, key);
  });
  return { e, set: (x, y) => { if (hand.free()) place(x, y); } };
}

const button = (text, action, name = "") => {
  const b = make("button", name, text);
  b.type = "button";
  b.addEventListener("click", action);
  return b;
};
const signed = (name, text, action) => {
  const b = button("", action);
  b.append(symbol(name), document.createTextNode(text));
  return b;
};
/** Counts when the finger lands, not when it lifts. */
const beatButton = (text, line) => {
  const b = button(text, (event) => { if (event.detail === 0) run(line); });
  b.addEventListener("pointerdown", (event) => { if (event.button === 0) run(line); });
  return b;
};
const field = (label, more = {}) => Object.assign(make("input"), { autocomplete: "off", ariaLabel: label, placeholder: label, ...more });
const setText = (e, text) => { if (e.textContent !== text) e.textContent = text; };

const attribute = (name) => state.attributes.find((a) => a.name === name && a.available);
const levelOf = (name) => (attribute(name)?.value ?? 0) / FULL;

// -- cue lists ----------------------------------------------------------------

const theList = (o) => state.lists.find((l) => l.id === (o.list ?? 1));
// Those of the list that is worked with have a place of their own in the state.
const cuesOf = (l) => l.cues ?? state.cues;
const SHIFTED = { start: "", reverse: " in reverse", middle: " from the middle", ends: " from the ends" };
/** What a cue has besides its own fade. */
function cueExtras(c) {
  const of = (name) => name.replaceAll("_", " ");
  return [
    ...Object.entries(c.times).map(([name, own]) => `${of(name)} ${duration(...own)}`),
    ...Object.entries(c.shifts).map(([name, { time, from, units }]) =>
      `${name === "all" ? "" : `${of(name)} `}shifted ${seconds(time)} over ${units.length} units${SHIFTED[from]}`),
    ...(c.mib ? ["move in black"] : []),
    ...(c.block ? ["blocked"] : []),
    ...(c.assert ? ["asserts"] : []),
    ...(c.follow !== null ? [`next cue at ${seconds(c.follow)}`] : []),
    ...(c.hang !== null ? [c.hang < 0 ? `next cue ${seconds(-c.hang)} before the fades` : `next cue ${seconds(c.hang)} after the fades`] : []),
    ...(c.tempo !== null ? [`${c.tempo} BPM`] : []),
  ].join(", ");
}
/** Lines that edit a cue list. An edit is for the list that is worked with. */
const inList = (o, lines) => (theList(o).chosen ? lines : [`list ${theList(o).number}`, ...lines]);
const cueWords = (c) => `${c.number}${c.name ? ` ${c.name}` : ""}`;

const tagsIn = (text) => text.split(",").map((t) => t.trim()).filter(Boolean);
/** Scroll `box` as little as it takes to see `e` in it. */
const inSight = (box, e) => {
  const [from, to] = [e.offsetTop, e.offsetTop + e.offsetHeight];
  box.scrollTop = Math.min(from, Math.max(box.scrollTop, to - box.clientHeight));
};
/** What is put on a thing, to show when it is pointed at. */
const marksOn = (o) => [o.note, o.tags.length ? `Tags: ${o.tags.join(", ")}` : ""].filter(Boolean).join("\n");

/** The types of a preset, as `preset NAME as TYPE` says them, and as people read them. */
const PRESET_TYPES = [["selective", "Selective"], ["global", "Global"], ["family", "Colour family"], ["universal", "Universal"]];
const typeName = (type) => PRESET_TYPES.find(([value]) => value === type)?.[1] ?? type;
/**
 * A choice of the type a preset is saved as. Its first choice adds nothing, so the
 * type stays as it is.
 */
function typeChoice(object = "preset", initial = "Colour family") {
  const e = make("select", "type");
  e.ariaLabel = `Type of ${object} when it is saved`;
  e.title = e.ariaLabel;
  e.append(new Option(`As it is (new: ${initial})`, ""), ...PRESET_TYPES.map(([value, text]) => new Option(text, value)));
  return e;
}

// Where things are used. Of the canvas only what is known here: buttons in other
// programs, such as Companion, are not.
const MOST = 12;
const some = (all) => (all.length > MOST ? `${all.slice(0, MOST).join(", ")} and ${all.length - MOST} more` : all.join(", "));
/** Whether a cue is remembered in what was set in a plugin. `id` null is any cue of the list. */
const holdsCue = (value, list, id) => value !== null && typeof value === "object"
  && ((value.list === list && (id === null ? typeof value.id === "string" : value.id === id))
    || Object.values(value).some((v) => holdsCue(v, list, id)));
/** The parts on the canvas, and plugins, that are for a list or one of its cues. */
function placesOf(list, id = null) {
  const found = [];
  for (const q of pages) {
    q.parts.forEach((p, i) => {
      const kind = partOf(p);
      const chosen = (kind.choose ?? []).some((c) => (c.type === "list" && p.own?.[c.id] === list)
        || (c.type === "fader" && p.own?.[c.id]?.list === list));
      const pressed = piecesOf(p).some((piece) => (id === null && piece.list === list) || (piece.cue?.[0] === list && (id === null || piece.cue[1] === id)));
      if (pressed || holdsCue(p.own ?? {}, list, id) || (id === null && ((kind.list && (p.list ?? 1) === list) || chosen)))
        found.push([`${q.name}: ${p.own?.words || (p.type === "button" && p.text) || kind.name}`, q.id, i]);
    });
  }
  for (const [name, { settings }] of Object.entries(state.parts))
    if (holdsCue(settings ?? {}, list, id)) found.push([`Settings of the plugin ${name}`]);
  return found;
}
/** The buttons that are for a preset or a group. */
function buttonsOf(kind, id) {
  const found = pages.flatMap((q) => q.parts.flatMap((p, i) =>
    (piecesOf(p).some((piece) => piece[kind] === id) ? [[`${q.name}: ${p.text || partOf(p).name}`, q.id, i]] : [])));
  return found.length ? [found] : [];
}
/** A line with the keys that are for this, as in ["cue", [1, "cue-2"]]. */
const keysOf = (kind, id) => {
  const keys = state.keys.filter((k) => k.for.some((piece) => JSON.stringify(piece[kind]) === JSON.stringify(id)));
  const has = ([pieces]) => pieces.some((piece) => JSON.stringify(piece[kind]) === JSON.stringify(id));
  const macros = state.macros.filter((m) => m.steps.some(has));
  return [
    ...(keys.length ? [`Key: ${keys.map((k) => k.key).join(", ")}`] : []),
    ...(macros.length ? [`In the macro ${some(macros.map((m) => m.name))}`] : []),
  ];
};
/** What to say about where `o` is used, and the places on the canvas. */
const usesOf = {
  macro(o) {
    const steps = o.steps.map(([, , does], i) => [[`${i + 1}. ${does}`], ["Remove", { run: `cut ${o.number} ${i + 1}` }]]);
    const where = keysOf("macro", o.id);
    return [...steps, ...(where.length ? [where.join("\n")] : []), ...buttonsOf("macro", o.id)];
  },
  preset(o) {
    const several = state.lists.length > 1;
    const cues = state.lists.flatMap((l) => cuesOf(l).filter((c) => c.presets.includes(o.id))
      .map((c) => cueWords(c) + (several ? ` in ${listName(l)}` : "")));
    return [[`Type: ${typeName(o.type)}`, cues.length ? `Used in cue ${some(cues)}` : "No cue uses it", ...keysOf("preset", o.id)].join("\n"), ...buttonsOf("preset", o.id)];
  },
  group: (o) => [["Cues have the units themselves, so they do not change with the group", ...keysOf("group", o.id)].join("\n"), ...buttonsOf("group", o.id)],
  cue(o, list) {
    const presets = state.presets.filter((p) => o.presets.includes(p.id)).map((p) => p.name);
    const places = placesOf(list, o.id);
    return [[...keysOf("cue", [list, o.id]), ...(presets.length ? [`Presets in it: ${some(presets)}`] : []), places.length ? "Used here:" : "No button is for this cue"].join("\n"), ...(places.length ? [places] : [])];
  },
  list(o) {
    const places = placesOf(o.id);
    return [[...keysOf("list", o.id), places.length ? "Used here:" : "Nothing on the canvas is for this list"].join("\n"), ...(places.length ? [places] : [])];
  },
};

/**
 * The fields for one object: its number, name, colour, tags and note. `renew` gives the lines
 * that put something else in it, for the button `again`. Its name can be empty
 * if it is `plain`, and `within` makes lines ready for sending. `list` gives the
 * id of the list that a cue is in.
 */
function changer({ word, again, renew, done, plain = false, within = (lines) => lines, list, pick = null }) {
  const e = make("form", "change");
  let chosen = null;
  let loaded = { id: null, values: [] }; // what was put in the fields
  const tell = (lines) => send(within(lines), newGesture());
  const number = field("Number", { ariaLabel: `Number of the ${word}`, inputMode: "decimal", size: 4 });
  const called = field("Name", { ariaLabel: `Name of the ${word}`, maxLength: 60 });
  const tags = field("Tags, with commas", { ariaLabel: `Tags of the ${word}` });
  const note = Object.assign(make("textarea"), { rows: 2, maxLength: 1000, ariaLabel: `Note on the ${word}`, placeholder: "Note" });
  const colours = make("div", "row");
  const marks = [null, ...Array.from({ length: MARKS }, (_, i) => i + 1)].map((n) => {
    const b = button("", () => tell([`colour ${word} ${chosen.number} ${n ?? "off"}`]));
    b.className = "mark";
    b.ariaLabel = b.title = n ? `Colour ${n}` : "No colour";
    marked(b, n);
    colours.append(b);
    return [n, b];
  });
  const buttons = make("div", "row");
  const fresh = button(again, () => tell(renew(chosen.number)));
  const remove = button("Delete", () => tell([`delete ${word} ${chosen.number}`]));
  buttons.append(...(pick ? [pick] : []), ...(renew ? [fresh] : []), remove);
  // Beside the colours, where it is in sight in a small part too.
  const top = make("div", "row top");
  top.append(colours, button("Done", done));
  const names = make("div", "row");
  names.append(number, called);
  const hint = make("p", "none", `Press the ${word} you want to change.`);
  const uses = make("div", "uses");
  const place = ([text, on, i]) => {
    if (!on) return make("span", "", text);
    if (on.run) {
      const b = button(text, () => ask(on.run));
      b.title = "Take this step out of the macro";
      return b;
    }
    const b = button(text, () => { const to = pages.find((q) => q.id === on); go(to, to.parts[i]); });
    b.title = "Show it";
    return b;
  };
  const fillUses = filled(uses, (use) => {
    if (typeof use === "string") return make("p", "", use);
    const row = make("div");
    row.append(...use.map(place));
    return row;
  });
  // Before the step that is chosen, or last.
  const before = make("select");
  before.ariaLabel = "Where to wait";
  const fillBefore = filled(before, ([value, text]) => new Option(text, value));
  const wait = word === "macro" ? waitForm((long) => ask(before.value ? `insert ${chosen.number} ${before.value} wait ${long}` : `add ${chosen.number} wait ${long}`)) : null;
  wait?.lastChild.before(before);
  if (wait) wait.hidden = true;
  e.append(hint, names, top, uses, tags, note, buttons);
  const lines = () => {
    const [to, text] = [number.value.trim().replace(",", "."), called.value.trim()];
    if (!chosen) return [];
    const now = `${word} ${chosen.number}`;
    const had = chosen.tags;
    const wanted = tagsIn(tags.value);
    const without = (all, others) => all.filter((t) => !others.some((o) => o.toLowerCase() === t.toLowerCase()));
    const [on, off] = [without(wanted, had), without(had, wanted)];
    const put = note.value.trim();
    const marking = [
      ...(off.length ? [`untag ${now} ${off.join(", ")}`] : []),
      ...(on.length ? [`tag ${now} ${on.join(", ")}`] : []),
      ...(put !== chosen.note ? [`note ${now} ${put || "off"}`] : []),
    ];
    if (!to || (!text && !plain)) return marking;
    return [
      ...marking,
      ...(text !== (chosen.name ?? "") ? [`name ${word} ${chosen.number} ${text}`] : []),
      ...(to !== String(chosen.number) ? [`renumber ${word} ${chosen.number} ${to}`] : []),
    ];
  };
  // A field is kept when it is left, so nothing has to be saved.
  const keep = () => { const all = lines(); if (all.length) tell(all); };
  e.addEventListener("submit", (event) => { event.preventDefault(); document.activeElement.blur(); });
  const fields = [number, called, tags, note];
  for (const f of fields) f.addEventListener("change", keep);
  /** `o` is what is changed now, if anything. `fixed` cannot be deleted. */
  const draw = (o, { fixed = false } = {}) => {
    chosen = o;
    hint.hidden = o !== null;
    names.hidden = colours.hidden = tags.hidden = note.hidden = uses.hidden = fresh.hidden = remove.hidden = !o;
    if (pick) pick.hidden = !o;
    if (wait) wait.hidden = !o;
    if (!o) { loaded = { id: null, values: [] }; return; }
    remove.disabled = fixed;
    if (wait) {
      const was = before.value;
      fillBefore([["", "after the last step"], ...o.steps.map((_, i) => [String(i + 1), `before step ${i + 1}`])]);
      if (loaded.id === o.id && Number(was) <= o.steps.length) before.value = was;
    }
    fillUses(usesOf[word](o, list?.()));
    for (const [n, b] of marks) b.setAttribute("aria-pressed", n === o.colour);
    const other = loaded.id !== o.id;
    // Another preset is chosen, so its type is not the one that was chosen before.
    if (pick && other) pick.value = "";
    loaded.id = o.id;
    [String(o.number), o.name ?? "", o.tags.join(", "), o.note].forEach((value, i) => {
      // What is being typed stays, whatever else is changed.
      if (!other && (value === loaded.values[i] || document.activeElement === fields[i])) return;
      loaded.values[i] = fields[i].value = value;
    });
  };
  return { e, draw, fresh, wait };
}

/** How long a macro waits. `add` gets it as text, such as `4 beats`. */
function waitForm(add) {
  const form = make("form", "row wait");
  const number = field("Wait", { ariaLabel: "How long to wait", inputMode: "decimal", size: 4, value: "2" });
  const unit = make("select");
  unit.ariaLabel = "Seconds or beats";
  for (const [value, text] of [["s", "seconds"], ["beats", "beats"]]) unit.append(new Option(text, value));
  form.append(number, unit, make("button", "", "Add a wait"));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const n = number.value.trim().replace(",", ".");
    if (!(Number(n) > 0)) return say("Say how long to wait, for example 2.", true);
    add(`${Number(n)} ${unit.value}`);
  });
  return form;
}

/**
 * Groups or presets as buttons, and a field to make another one. `first` are
 * buttons that are always there, `use` is the line for a number. While they are
 * edited, a press chooses one to change instead.
 */
// Each family is an independent pool. Numbers stay text, including decimals.
function palettePool(family, title) {
  return {
    name: title, about: "Apply or store attribute palettes; edit their reference mode", group: LIGHT, size: [320, 320],
    make(body) {
      const box = make("div", "many");
      const tiles = make("div", "tiles"), form = make("form", "typed"), number = field("Number / name", {maxLength: 60});
      const type = typeChoice(`${family} palette`, "Selective");
      if (family === "position") type.title += " — Pan and tilt always remain fixture-specific";
      const detail = make("div", "row");
      const edit = button("Edit", () => { editing = !editing; selected = null; draw(); });
      let editing = false, selected = null;
      const save = make("button", "", "Store");
      form.append(number, type, save, edit);
      form.addEventListener("submit", e => {
        e.preventDefault();
        if (!number.value.trim()) return;
        run(`Store Palette ${family} ${number.value.trim()}${type.value ? ` as ${type.value}` : ""}`);
        type.value = "";
      });
      const drawTiles = filled(tiles, p => {
        const b = button(`${p.number} ${p.name} · ${p.apply_mode}`, () => {
          if (editing) { selected = p.id; number.value = String(p.number); type.value = ""; drawDetail(); }
          else run(`Palette ${family} ${p.number}`);
        });
        if (p.id === selected) b.setAttribute("aria-pressed", "true");
        b.title = [`Last store: ${typeName(p.type)}`, marksOn(p)].filter(Boolean).join("\n");
        marked(b, p.colour);
        return b;
      });
      function pool() { return (state?.palettes || []).filter(p => p.family === family); }
      function drawDetail() {
        detail.replaceChildren();
        const p = editing && pool().find(p => p.id === selected);
        detail.hidden = !p;
        if (!p) return;
        const n = p.number;
        const text = field("New name / number", {maxLength: 60});
        detail.append(
          button(p.apply_mode === "reference" ? "Apply: Reference" : "Apply: Absolute", () => run(`Palette ${family} ${n} Mode ${p.apply_mode === "reference" ? "Absolute" : "Reference"}`)),
          text,
          button("Name", () => { if (text.value.trim()) run(`palette-name ${family} ${n} ${text.value.trim()}`); }),
          button("Move", () => { if (text.value.trim()) run(`palette-move ${family} ${n} ${text.value.trim()}`); }),
          button("Copy", () => { if (text.value.trim()) run(`palette-copy ${family} ${n} ${text.value.trim()}`); }),
          button("Uses", () => run(`palette-uses ${family} ${n}`)),
          button("Delete unused", () => run(`palette-delete ${family} ${n}`))
        );
      }
      box.append(tiles, form, detail);
      body.append(box);
      function draw() {
        drawTiles(pool());
        edit.setAttribute("aria-pressed", String(editing));
        // Preserve the text input while typing in the edit form.
        if (!detail.contains(document.activeElement) || document.activeElement.tagName !== "INPUT") drawDetail();
      }
      return {draw};
    }
  };
}

function objects(body, { word, first = [], use, again, none, types = false }) {
  const box = make("div", "many");
  const tiles = make("div", "tiles");
  const form = make("form");
  const name = field(`New ${word}`, { maxLength: 60 });
  // Presets are saved as a type. Each save has its own choice, which goes back to
  // "as it is" once it is used. Only a type that is chosen is sent, as ` as TYPE`.
  const as = (choice) => (choice?.value ? ` as ${choice.value}` : "");
  const pick = types ? typeChoice() : null;
  const pickAgain = types ? typeChoice() : null;
  const edit = button("Edit", () => { editing = !editing; chosen = null; draw(all); });
  form.append(name, ...(pick ? [pick] : []), make("button", "", "Save"), edit);
  if (pick) form.classList.add("typed");
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!name.value.trim()) return say(`Give the ${word} a name first.`, true);
    run(`${word === "preset" || word === "group" ? "Store " + word : word} ${name.value.trim()}${as(pick)}`);
    name.value = "";
    if (pick) pick.value = "";
  });

  const change = changer({
    word, again, pick: pickAgain,
    renew: (n) => {
      const saveWord = word === "group" || word === "preset" ? `Store ${word}` : word;
      const line = `${saveWord} ${n}${as(pickAgain)}`;
      if (pickAgain) pickAgain.value = "";
      return [line];
    },
    done: () => { editing = false; chosen = null; if (pickAgain) pickAgain.value = ""; draw(all); },
  });
  // Those with one tag, for this part only and until Lumora is opened again.
  const filter = make("div", "row tags");
  let only = null;
  const fillTags = filled(filter, ([tag, on]) => {
    const b = button(tag, () => { only = on ? null : tag; draw(all); });
    b.ariaPressed = on;
    return b;
  });
  box.append(filter, tiles, form, change.e);
  // A form cannot be in another.
  if (change.wait) box.append(change.wait);
  body.append(box);

  let editing = false;
  let chosen = null; // the object that is being changed
  let all = [];
  const fill = filled(tiles, ([own, id, n, text, colour, on, about]) => {
    if (own === null) return make("p", "none", none);
    if (own) return button(text, () => run(own));
    const b = button("", () => {
      if (!editing) return run(use(n));
      chosen = all.find((o) => o.id === id);
      draw(all);
      inSight(tiles, tiles.children[all.indexOf(chosen)]);
    });
    b.append(make("small", "", n), text);
    b.title = about;
    const long = text.split(" ").some((part) => part.length > 9);
    b.className = `object${long ? " long" : ""}${on ? " on" : ""}`;
    marked(b, colour);
    return b;
  });
  const draw = (now) => {
    all = now;
    chosen = all.find((o) => o.id === chosen?.id) ?? null;
    if (!all.length) editing = false;
    const tags = [...new Map(all.flatMap((o) => o.tags).map((t) => [t.toLowerCase(), t])).values()].sort();
    if (!tags.includes(only)) only = null;
    fillTags(tags.map((t) => [t, t === only]));
    filter.hidden = editing || !tags.length;
    const own = editing ? [] : first.map(([text, line]) => [line, null, null, text]);
    const shown = editing || only === null ? all : all.filter((o) => o.tags.includes(only));
    const those = shown.map((o) => [false, o.id, o.number, o.name, o.colour, o === chosen, marksOn(o)]);
    fill([...own, ...those, ...(own.length || those.length ? [] : [[null]])]);
    form.hidden = editing;
    edit.hidden = !all.length;
    change.e.hidden = !editing;
    change.draw(chosen);
  };
  return draw;
}

// -- the setlist ---------------------------------------------------------------

// Songs have numbers only, and a number can be another song by the time it is
// used. So a song is followed by its name and its command, which is kept by id,
// and its number is looked up when the state tells all that was sent before.
const songJobs = [];
let songClock = null;
const SONG_WAIT = 10000; // ms before what could not be sent is given up
/** What waits is not done late: it is given up if something is not sent or
 *  contact is lost, and `dropped` is told so. */
function songTurn(job, dropped = null) {
  songJobs.push({ job, dropped, failures, since: performance.now() });
  if (songClock === null) songPump();
}
function songPump() {
  songClock = null;
  const late = performance.now() - songJobs[0]?.since > SONG_WAIT;
  const lost = songJobs.filter((j) => late || j.failures !== failures);
  if (lost.length) {
    songJobs.splice(0, songJobs.length, ...songJobs.filter((j) => !lost.includes(j)));
    for (const j of lost) j.dropped?.();
    // One without `dropped` was still to be sent.
    if (lost.some((j) => !j.dropped)) say("Lumora is not answering. The setlist was not changed.", true);
  }
  if (songJobs.length && settled()) songJobs.shift().job();
  // A job can queue another one, which starts the clock.
  if (songJobs.length && songClock === null) songClock = setTimeout(songPump, 30);
}
const songCommand = (s) => JSON.stringify(s.command?.[0] ?? null);
function songRef(at) {
  const s = state.songs[at];
  return { at, name: s.name, line: songCommand(s), unique: state.songs.filter((o) => o.name === s.name).length === 1 };
}
/** Where the song of `ref` is now, or -1 if it cannot be told. */
function songAt(ref) {
  const songs = state.songs;
  const is = (i, name) => songs[i]?.name === name && songCommand(songs[i]) === ref.line;
  const all = songs.map((_, i) => i);
  const nearest = (found) => found.sort((a, b) => Math.abs(a - ref.at) - Math.abs(b - ref.at))[0] ?? -1;
  let i = is(ref.at, ref.name) ? ref.at : -1;
  // A new name that was refused.
  if (i < 0 && ref.was !== undefined && is(ref.at, ref.was)) [i, ref.name] = [ref.at, ref.was];
  // Its command was just changed, so it is where it was, whatever else has its name.
  if (i < 0 && ref.loose && songs[ref.at]?.name === ref.name) i = ref.at;
  if (i < 0) i = nearest(all.filter((n) => is(n, ref.name)));
  if (i < 0 && ref.unique) {
    const named = all.filter((n) => songs[n].name === ref.name);
    if (named.length === 1) i = named[0];
  }
  if (i >= 0) Object.assign(ref, songRef(i), { loose: false, was: undefined });
  return i;
}

/** The songs in order, with the current one marked. While they are edited, a
 *  press chooses one to change instead of going to it. */
function setlist(body) {
  const box = make("div", "setlist");
  const play = make("div", "setlist-play");
  // At once, unless it has to wait behind a change of the setlist.
  const step = (line) => (songJobs.length ? songTurn(() => run(line)) : run(line));
  play.append(button("Back", () => step("song back")), button("Next", () => step("song next")));
  const scroll = make("div", "setlist-scroll");
  const rows = make("ol", "setlist-songs");
  const none = make("p", "none", "No songs yet. Write the name of one below and add it.");
  scroll.append(none, rows);

  const change = make("form", "setlist-change");
  const name = field("Name", { ariaLabel: "Name of the song", maxLength: 60 });
  const command = field("Command, such as c 5", { ariaLabel: "What the song does", spellcheck: false, autocapitalize: "off" });
  const does = make("p", "setlist-does");
  const up = button("Up", () => move(-1));
  const down = button("Down", () => move(1));
  const remove = button("Remove", () => {
    change_((n) => `song ${n} off`);
    chosen = null;
    draw();
  });
  const done = button("Done", () => turn(false));
  const tools = make("div", "setlist-tools");
  tools.append(up, down, remove, done);
  change.append(name, command, does, tools);

  const form = make("form", "setlist-add");
  const fresh = field("Name of a new song", { maxLength: 60 });
  const edit = button("Edit", () => turn(true));
  form.append(fresh, make("button", "", "Add"), edit);
  box.append(play, scroll, change, form);
  body.append(box);

  let editing = false;
  let chosen = null; // the song that is being changed, followed as by `songAt`
  let loaded = {}; // what was put in the fields
  let current = null; // the song that was last scrolled to
  const oneLine = (text) => text.replace(/\s+/g, " ").trim();

  /** Send `line` for the chosen song with the number it has then. */
  function change_(line, after = () => {}) {
    const ref = chosen;
    songTurn(() => {
      const at = songAt(ref);
      if (at < 0) return say(`The setlist has changed. ${ref.name} was not changed.`, true);
      ask(line(at + 1));
      after(ref, at);
    });
  }
  function move(by) {
    const ref = chosen;
    songTurn(() => {
      const at = songAt(ref);
      if (at < 0) return say(`The setlist has changed. ${ref.name} was not moved.`, true);
      const to = at + by;
      if (to < 0 || to >= state.songs.length) return;
      ask(`song ${at + 1} move ${to + 1}`);
      ref.at = to;
    });
  }
  /** A field was left with something new in it. */
  function keep(input, line, after) {
    const typed = input.value;
    const before = loaded[input.ariaLabel];
    loaded[input.ariaLabel] = typed;
    const ref = chosen;
    let sent = false;
    change_(line, (r, at) => { sent = true; after(r, at); });
    // What was refused stays in the field, to be put right.
    songTurn(() => {
      if (chosen !== ref || input.value !== typed) return;
      const now = sent && songAt(ref) >= 0 ? shownIn(input, state.songs[ref.at]) : before;
      if (now === before && typed !== before) loaded[input.ariaLabel] = before;
    }, () => {
      if (chosen === ref && input.value === typed) loaded[input.ariaLabel] = before;
    });
  }
  const shownIn = (input, s) => (input === name ? s.name : (s.command?.[1] ?? ""));
  name.addEventListener("change", () => {
    const text = oneLine(name.value);
    if (!chosen) return;
    if (!text) {
      name.value = loaded[name.ariaLabel];
      return say("A song needs a name.", true);
    }
    name.value = text;
    keep(name, (n) => `song ${n} name ${text}`, (ref) => Object.assign(ref, { was: ref.name, name: text }));
  });
  command.addEventListener("change", () => {
    const text = oneLine(command.value);
    if (!chosen) return;
    if (!text) {
      command.value = loaded[command.ariaLabel];
      return say("A command cannot be emptied. Remove the song and add it again.", true);
    }
    command.value = text;
    keep(command, (n) => `song ${n} do ${text}`, (ref) => { ref.loose = true; });
  });
  change.addEventListener("submit", (event) => { event.preventDefault(); document.activeElement.blur(); });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = oneLine(fresh.value);
    if (!text) return say("Give the song a name first.", true);
    add(text);
  });
  const adding = new Set(); // names that are on their way
  /** The name stays in the field until the song is there. */
  function add(text) {
    if (adding.has(text)) return;
    adding.add(text);
    const count = () => state.songs.filter((s) => s.name === text).length;
    const over = () => adding.delete(text);
    songTurn(() => {
      const before = count();
      ask(`song add ${text}`);
      songTurn(() => {
        over();
        if (count() > before && oneLine(fresh.value) === text) fresh.value = "";
      }, over);
    }, () => {
      over();
      say("Lumora is not answering. The song was not added.", true);
    });
  }

  function turn(on) {
    editing = on;
    chosen = null;
    draw();
  }
  function choose(ref) {
    chosen = ref;
    loaded = {};
    name.value = command.value = "";
    draw();
  }
  /** Buttons stay where they are, so that none vanishes under a finger. */
  function row() {
    const li = make("li");
    const b = button("", () => {
      // The one that is shown now. The row can show another when its turn comes.
      const ref = { ...li.ref };
      if (editing) return choose(ref);
      songTurn(() => {
        const at = songAt(ref);
        if (at < 0) return say(`The setlist has changed. ${ref.name} was not started.`, true);
        run(`song go ${at + 1}`);
      });
    });
    b.append(make("small"), make("b"), make("span"));
    li.append(b);
    return li;
  }

  function draw() {
    const songs = state.songs ?? [];
    if (!songs.length) editing = false;
    // Only a state that has all that was sent says where the chosen song is.
    const known = chosen && settled() && !songJobs.length;
    let gone = false;
    if (known && songAt(chosen) < 0) {
      // What is typed is not thrown away under the hands.
      const typing = [name, command].some((f) => document.activeElement === f || f.value !== (loaded[f.ariaLabel] ?? ""));
      if (typing) gone = true;
      else chosen = null;
    }
    while (rows.children.length > songs.length) rows.lastChild.remove();
    while (rows.children.length < songs.length) rows.append(row());
    songs.forEach((s, i) => {
      const li = rows.children[i];
      li.ref = songRef(i);
      const b = li.firstChild;
      const [number, called, about] = b.children;
      setText(number, String(i + 1));
      setText(called, s.name);
      setText(about, s.command?.[2] ?? "");
      if (state.song === i + 1) b.setAttribute("aria-current", "true");
      else b.removeAttribute("aria-current");
      if (editing) b.setAttribute("aria-pressed", Boolean(chosen) && chosen.at === i);
      else b.removeAttribute("aria-pressed");
    });
    none.hidden = songs.length > 0;
    if (state.song !== current) {
      current = state.song;
      const li = rows.children[current - 1];
      if (li) inSight(scroll, li);
    }
    play.hidden = editing;
    edit.hidden = editing || !songs.length;
    change.hidden = !editing;
    const s = chosen && !gone ? songs[chosen.at] : null;
    name.hidden = command.hidden = up.hidden = down.hidden = remove.hidden = !chosen;
    if (!chosen) return setText(does, "Press the song you want to change.");
    up.disabled = down.disabled = remove.disabled = gone;
    if (gone) return setText(does, "This song is no longer in the setlist.");
    if (!s || !(known || loaded[name.ariaLabel] === undefined)) return;
    up.disabled = chosen.at === 0;
    down.disabled = chosen.at === songs.length - 1;
    setText(does, s.command ? s.command[2] : "Does nothing yet.");
    for (const input of [name, command]) {
      const value = shownIn(input, s);
      // What is being typed stays, whatever else is changed.
      if (input.value !== (loaded[input.ariaLabel] ?? "")) continue;
      if (input.value !== value) input.value = value;
      loaded[input.ariaLabel] = value;
    }
  }
  return { draw };
}

// -- the calendar -----------------------------------------------------------------

/** The entries of the calendar, with a form to add and change one. An entry is
 *  followed by its id, and its number is looked up when the state tells all
 *  that was sent before, so that nothing is sent to another one. */
function calendarPart(body) {
  const box = make("div", "calendar");
  const head = make("div", "calendar-head");
  const all = button("", () => {
    const to = state.calendar.on ? "off" : "on";
    turn(() => ask(`calendar ${to}`));
  });
  const about = make("p", "calendar-about");
  head.append(all, about);
  const none = make("p", "none", "No entries yet.");
  const rows = make("ol", "calendar-entries");

  const form = make("form", "calendar-form");
  const title = make("b");
  const name = field("Name", { ariaLabel: "Name of the entry", maxLength: 60 });
  const when = field("When, such as 18:00 daily", { ariaLabel: "When", spellcheck: false, autocapitalize: "off" });
  when.title = "TIME, sunrise or sunset [OFFSET], then once DATE, daily, weekdays DAY,DAY, weekly DAY, monthly 1-31 or yearly MM-DD, and until DATE if it ends";
  const command = field("Command, such as master 40", { ariaLabel: "What the entry does", spellcheck: false, autocapitalize: "off" });
  const missed = make("select");
  missed.ariaLabel = "A time that was missed";
  missed.append(new Option("A missed time is left out", "skip"), new Option("A missed time is caught up", "catch up"));
  const save = make("button");
  const remove = button("Remove", () => send_((e) => [`delete calendar ${e.number}`]));
  const back = button("New entry", () => choose(null));
  const tools = make("div", "calendar-tools");
  tools.append(save, remove, back);
  form.append(title, name, when, command, missed, tools);
  const outside = outsideCalendar();
  box.append(head, none, rows, form, ...outside.elements);
  body.append(box);

  const fields = [name, when, command, missed];
  const EMPTY = ["", "", "", "skip"];
  let chosen = null; // { opened, id, name } of the entry that is in the form
  let loaded = EMPTY; // what was put in the fields
  const may = () => !state.you || state.you.role === "change";
  const valuesOf = (e) => [e.name, e.when, e.command[1] ?? "", e.catch_up ? "catch up" : "skip"];
  const find = (ref) => (state.opened === ref.opened ? state.calendar.entries.find((e) => e.id === ref.id) : undefined);
  const turn = (job) => songTurn(job, () => say("Lumora is not answering. The calendar was not changed.", true));

  /** Send what `lines` gives for the entry of `ref` as it is then. */
  function send_(lines, after = () => {}, ref = chosen) {
    turn(() => {
      const e = find(ref);
      if (!e) return say(`The calendar has changed. ${ref.name} was not changed.`, true);
      ask(...lines(e));
      after();
    });
  }
  function choose(e) {
    chosen = e && { opened: state.opened, id: e.id, name: e.name };
    loaded = e ? valuesOf(e) : EMPTY;
    fields.forEach((f, i) => { f.value = loaded[i]; });
    draw();
  }

  // Why the words would be refused, or read as others than those meant.
  const wrongName = (text) => {
    if (!text) return "Give the entry a name.";
    // A number that is first is that of the entry.
    return /^[0-9]/.test(text) ? "A name cannot start with a number." : null;
  };
  const wrongTime = (time) => {
    if (!time) return "Say when, such as 18:00 daily.";
    return /(^| )(at|do)( |$)/.test(time) ? "When is only the time and the days, such as 18:00 daily." : null;
  };
  const wrongDoes = (does) => (does ? null : "Say what the entry does, such as master 40.");

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!may()) return;
    const [text, does] = [name, command].map((f) => oneLine(f.value));
    const time = oneLine(when.value).replace(/^at /, "");
    const how = missed.value;
    const now = [text, time, does, how];
    if (chosen) {
      const before = [...loaded];
      const changed = now.map((v, i) => v !== before[i]);
      if (!changed.some(Boolean)) return;
      // Only what was changed is checked and sent.
      const why = (changed[0] && wrongName(text)) || (changed[1] && wrongTime(time)) || (changed[2] && wrongDoes(does));
      if (why) return say(why, true);
      const ref = chosen;
      send_((e) => [
        // All the words after `name` are the name, so it can have any.
        ...(changed[0] ? [`calendar ${e.number} name ${text}`] : []),
        ...(changed[1] || changed[3] ? [`calendar ${e.number} at ${time} ${how}`] : []),
        ...(changed[2] ? [`calendar ${e.number} do ${does}`] : []),
      ], () => turn(() => {
        const e = find(ref);
        if (chosen !== ref || !e) return;
        ref.name = e.name;
        // What was taken is shown as it is kept. What was refused stays, to be put right.
        const kept = valuesOf(e);
        fields.forEach((f, i) => {
          if (changed[i] && kept[i] === before[i]) return;
          f.value = kept[i];
          loaded = loaded.with(i, kept[i]);
        });
      }));
      return;
    }
    // In `add`, `at WHEN do` is looked for also inside the name.
    const inside = /(^| )at( .*)? do( |$)/.test(text) && "A new name cannot have the word \"at\" with \"do\" after it. Add it under another name, then change the name.";
    const why = wrongName(text) || inside || wrongTime(time) || wrongDoes(does);
    if (why) return say(why, true);
    const sent = fields.map((f) => f.value);
    turn(() => {
      const opened = state.opened;
      const before = new Set(state.calendar.entries.map((e) => e.id));
      ask(`calendar add ${text} at ${time} ${how} do ${does}`);
      // The words stay in the fields until the entry is there.
      turn(() => {
        const made = state.opened === opened && state.calendar.entries.some((e) => !before.has(e.id) && e.name === text);
        if (made && !chosen && fields.every((f, i) => f.value === sent[i])) choose(null);
      });
    });
  });

  const shown = new Map(); // the row of each entry, by id
  function row(id) {
    const li = make("li");
    const pick = button("", () => { if (may()) choose(li.entry); });
    pick.className = "calendar-pick";
    pick.append(make("b"), make("span"), make("span"), make("small"), make("small"));
    const on = button("", () => {
      // The one of this row, as it is shown now.
      const to = li.entry.on ? "off" : "on";
      send_((e) => [`calendar ${e.number} ${to}`], undefined, { opened: state.opened, id, name: li.entry.name });
    });
    li.append(pick, on);
    return li;
  }

  function draw() {
    const calendar = state.calendar;
    if (!calendar) return;
    const { entries } = calendar;
    const mine = may();
    setText(all, calendar.on ? "Calendar on" : "Calendar off");
    all.setAttribute("aria-pressed", calendar.on);
    all.disabled = !mine;
    setText(about, [
      calendar.runs ? "" : "This computer does not send the light now, so it runs nothing.",
      calendar.place ? `Sun times are for ${calendar.place.join(" ")}.` : "No place for sunrise and sunset. Type calendar place LATITUDE LONGITUDE.",
    ].filter(Boolean).join(" "));
    none.hidden = entries.length > 0;
    for (const [id, li] of shown) {
      if (entries.some((e) => e.id === id)) continue;
      li.remove();
      shown.delete(id);
    }
    entries.forEach((e, i) => {
      if (!shown.has(e.id)) shown.set(e.id, row(e.id));
      const li = shown.get(e.id);
      li.entry = e;
      // Only what is out of place moves, so that the keys stay where they are.
      if (rows.children[i] !== li) rows.insertBefore(li, rows.children[i] ?? null);
      const [pick, on] = li.children;
      const [called, time, does, next, last] = pick.children;
      setText(called, `${e.number} ${e.name}`);
      setText(time, `At ${e.when}${e.catch_up ? ", catch up" : ""}`);
      setText(does, e.command[2]);
      setText(next, !calendar.on || !e.on ? "Switched off" : e.next ? `Next ${e.next}` : e.next_known ? "No next time" : "");
      setText(last, e.last ? `${e.last.failed ? "Failed" : "Ran"} ${e.last.at}: ${e.last.said}` : "");
      last.hidden = !e.last;
      last.classList.toggle("failed", Boolean(e.last?.failed));
      pick.setAttribute("aria-disabled", !mine);
      pick.setAttribute("aria-current", mine && chosen?.id === e.id);
      setText(on, e.on ? "On" : "Off");
      on.ariaLabel = `${e.name} is ${e.on ? "on" : "off"}`;
      on.setAttribute("aria-pressed", e.on);
      on.disabled = !mine;
    });

    form.hidden = !mine;
    let gone = false;
    // Only a state that has all that was sent says whether the entry is there.
    if (chosen && settled() && !songJobs.length) {
      const e = find(chosen);
      if (e) {
        const values = valuesOf(e);
        // What is being typed stays, whatever else is changed.
        fields.forEach((f, i) => {
          if (f.value !== loaded[i] || document.activeElement === f) return;
          f.value = values[i];
          loaded = loaded.with(i, values[i]);
        });
        chosen.name = e.name;
      } else if (fields.some((f, i) => f.value !== loaded[i])) gone = true;
      else return choose(null);
    }
    setText(title, !chosen ? "New entry" : gone ? `${chosen.name} is no longer in the calendar` : `Change ${chosen.name}`);
    setText(save, chosen ? "Save" : "Add");
    save.disabled = gone;
    remove.hidden = back.hidden = !chosen;
    remove.disabled = gone;
  }
  return { draw: () => { draw(); if (state.calendar) outside.draw(); } };
}

// -- timelines ----------------------------------------------------------------

// -- the timecode tracks ------------------------------------------------------

/** The state of a track, with a shape of its own, so that it is told apart
 *  without colour too. */
const TRACK_STATES = { none: "– No timecode", locked: "● Locked", "running on": "◌ Running on", stopped: "■ Stopped", lost: "✕ Lost" };
/** So long do the digits go on without news from Lumora, in ms. */
const DIGITS_ON = 1000;

/** The frame `frame` of a day as timecode, at the rate that `at` tells. */
function timecodeText(at, frame) {
  const { numbers, drop } = at;
  const day = 24 * 3600 * numbers - (drop ? 24 * 54 * 2 : 0);
  let n = ((frame % day) + day) % day;
  if (drop) {
    // Two numbers are left out each minute, but not each tenth.
    const ten = 17982;
    const left = n % ten;
    n += 18 * Math.floor(n / ten) + (left > 1 ? 2 * Math.floor((left - 2) / 1798) : 0);
  }
  const two = (v) => String(v).padStart(2, "0");
  const s = Math.floor(n / numbers);
  return `${two(Math.floor(s / 3600))}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}${drop ? ";" : ":"}${two(n % numbers)}`;
}

/** The source of a track in words. A name of a device is only ever text. */
function sourceText(source) {
  if (!source) return "No source";
  if (source.kind === "mtc") return `MIDI timecode from ${source.input}`;
  if (source.kind === "ltc") return `LTC from ${source.input}, channel ${source.channel}`;
  if (!source.card) return "Art-Net with no network card";
  return `Art-Net on ${source.card}, stream ${source.stream}${source.from ? ` from ${source.from}` : ""}`;
}

/** The ten timecode tracks, where each is and which timelines follow it. At the
 *  computer itself, a form under them chooses the source and the settings of the
 *  one that is pressed. Lumora itself refuses that from anyone else. */
function timecodePart(body) {
  const box = make("div", "timecode");
  const problems = make("p", "timecode-problems");
  problems.role = "status";
  const list = make("ol", "timecode-tracks");
  const note = make("p", "none", "Sources are chosen at the computer that Lumora runs on.");

  const form = make("form", "timecode-form");
  const title = make("b");
  const labelled = (words, input) => {
    const label = make("label");
    input.ariaLabel = words;
    label.append(make("span", "", words), input);
    return label;
  };
  const kind = make("select");
  const channel = Object.assign(make("input"), { type: "number", min: 1, max: 64, value: 1 });
  const card = make("select");
  const address = field("Address of the card", { maxLength: 15, spellcheck: false });
  const stream = Object.assign(make("input"), { type: "number", min: 0, max: 255, value: 0 });
  const from = field("Any sender", { maxLength: 15, spellcheck: false });
  const channelRow = labelled("Channel", channel);
  const cardRow = labelled("Network card", card);
  const addressRow = labelled("Card address", address);
  const streamRow = labelled("Stream", stream);
  const fromRow = labelled("Only from", from);
  const heard = make("p", "timecode-heard");
  const choose = make("button", "", "Set source");
  choose.type = "button";
  const rate = make("select");
  rate.append(new Option("As received", "received"), ...["23.976", "24", "25", "29.97", "29.97df", "30"].map((r) => new Option(r, r)));
  const offset = field("None, or such as -00:00:10:00", { maxLength: 12, spellcheck: false });
  const loss = make("select");
  loss.append(new Option("Stop", "stop"), new Option("Run on", "run"));
  const seconds = Object.assign(make("input"), { type: "number", min: 1, max: 3600, value: 5 });
  const secondsRow = labelled("Seconds to run on", seconds);
  const save = make("button", "", "Save settings");
  const sources = make("fieldset");
  sources.append(make("legend", "", "Source"), labelled("Take timecode from", kind), channelRow, cardRow, addressRow, streamRow, fromRow, heard, choose);
  const settings = make("fieldset");
  settings.append(make("legend", "", "Settings"), labelled("Rate", rate), labelled("Offset", offset), labelled("When timecode is lost", loss), secondsRow, save);
  form.append(title, sources, settings);
  box.append(problems, list, note, form);
  body.append(box);

  let chosen = null; // { opened, number } of the track in the form
  let loaded = ""; // what of that track is in the fields
  let listed = ""; // the sources that are offered
  const tracks = () => state.timecode.tracks;
  const track = () => tracks()[chosen.number - 1];
  const turn = (job) => songTurn(job, () => say("Lumora is not answering. The track was not changed.", true));

  const rows = [];
  for (let number = 1; number <= 10; number++) {
    const li = make("li");
    const pick = button("", () => {
      if (state.you) return;
      chosen = { opened: state.opened, number };
      loaded = "";
      // What was picked for another track is not for this one.
      kind.value = "";
      draw();
      form.scrollIntoView({ block: "nearest" });
    });
    const name = make("b");
    const status = make("span", "timecode-state");
    const digits = make("span", "timecode-digits");
    const about = make("small");
    const follows = make("small");
    pick.append(name, status, digits, about, follows);
    li.append(pick);
    list.append(li);
    rows.push({ li, pick, name, status, digits, about, follows, key: "", since: 0, shown: null });
  }

  /** The value of the chosen option as what it stands for. */
  const picked = () => JSON.parse(kind.value || "null");
  const valueOf = (source) => JSON.stringify(!source ? null : source.kind === "artnet" ? ["artnet"] : [source.kind, source.input]);

  function offers(source) {
    const [was, wasCard] = [kind.value, card.value];
    const [what, input] = JSON.parse(was || "null") ?? [];
    // What the track has and what is picked stay, also while they are not there.
    const names = (all, of) => {
      const there = all.filter((i) => !i.missing).map((i) => [i.name, i.name]);
      for (const name of [source?.kind === of && source.input, what === of && input]) {
        if (name && !there.some(([n]) => n === name)) there.push([name, `${name} (missing)`]);
      }
      return there;
    };
    const midi = names(state.midi.inputs, "mtc");
    const sound = names(state.sound.inputs, "ltc");
    const channels = state.timecode.channels ?? {};
    const cards = (state.timecode.cards ?? []).map((c) => [c.address, `${c.name}: ${c.address}`]);
    if (wasCard && !cards.some(([a]) => a === wasCard)) cards.push([wasCard, `${wasCard} (missing)`]);
    const all = JSON.stringify([midi, sound, sound.map(([n]) => channels[n]), cards]);
    if (all === listed) return;
    listed = all;
    const group = (label, options) => {
      const g = Object.assign(make("optgroup"), { label });
      g.append(...options);
      return g;
    };
    const counted = (n) => (channels[n] ? `, ${channels[n]} channel${channels[n] > 1 ? "s" : ""}` : "");
    kind.replaceChildren(
      new Option("No timecode", "null"),
      group("MIDI inputs", midi.map(([n, text]) => new Option(text, JSON.stringify(["mtc", n])))),
      group("Sound inputs (LTC)", sound.map(([n, text]) => new Option(`${text}${counted(n)}`, JSON.stringify(["ltc", n])))),
      group("Network", [new Option("Art-Net", JSON.stringify(["artnet"]))]),
    );
    card.replaceChildren(...cards.map(([value, text]) => new Option(text, value)), new Option("Another address", ""));
    kind.value = was;
    card.value = wasCard;
  }

  /** Show what the chosen kind of source needs. */
  function shape() {
    const [what, input] = picked() ?? [];
    channelRow.hidden = what !== "ltc";
    cardRow.hidden = streamRow.hidden = fromRow.hidden = what !== "artnet";
    addressRow.hidden = what !== "artnet" || card.value !== "";
    const channels = what === "ltc" && state.timecode.channels?.[input];
    channel.max = channels || 64;
    secondsRow.hidden = loss.value !== "run";
    // The level of what the track reads now.
    const now = track();
    const its = what === "ltc" && now.source?.kind === "ltc" && now.source.input === input && now.source.channel === Number(channel.value);
    heard.hidden = what !== "ltc";
    setText(heard, [
      channels ? `${channels} channel${channels > 1 ? "s" : ""}.` : "",
      !its ? "The level is shown once the track takes this channel." : now.level === null ? "Nothing is heard." : `Level ${now.level} dB.`,
    ].filter(Boolean).join(" "));
  }

  function load() {
    const t = track();
    const key = JSON.stringify([chosen, t.source, t.rate, t.offset, t.run_on]);
    if (key === loaded || !settled() || songJobs.length) return;
    // What is being typed stays.
    if (loaded && form.contains(document.activeElement) && document.activeElement !== choose && document.activeElement !== save) return;
    loaded = key;
    const s = t.source;
    offers(s);
    kind.value = valueOf(s);
    channel.value = s?.channel ?? 1;
    const known = state.timecode.cards?.some((c) => c.address === s?.card);
    card.value = s?.card ? (known ? s.card : "") : state.timecode.cards?.[0]?.address ?? "";
    address.value = s?.card && !known ? s.card : "";
    stream.value = s?.stream ?? 0;
    from.value = s?.from ?? "";
    rate.value = t.rate ?? "received";
    offset.value = t.offset ?? "";
    loss.value = t.run_on ? "run" : "stop";
    seconds.value = t.run_on ?? 5;
  }

  const send_ = (...words) => {
    const { opened, number } = chosen;
    turn(() => {
      if (state.opened !== opened) return say("Another show was opened. Nothing was sent.", true);
      ask(...words.map((w) => `timecode ${number} ${w}`));
    });
  };

  // Enter in a field of the source sets the source, not the settings.
  for (const e of [channel, address, stream, from]) {
    e.addEventListener("keydown", (event) => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      choose.click();
    });
  }

  choose.addEventListener("click", () => {
    // Only "No timecode" takes the source away, never a list with none picked.
    if (!kind.value) return say("Choose where to take timecode from.", true);
    const [what, input] = picked() ?? [];
    if (!what) return send_("source off");
    if (what === "mtc") return send_(`source mtc ${input}`);
    if (what === "ltc") {
      // A name can itself end like a channel, so that of channel 1 is left as it is.
      const n = Number(channel.value);
      if (!Number.isInteger(n) || n < 1) return say("Say which channel, from 1.", true);
      return send_(`source ltc ${input}${n > 1 ? ` channel ${n}` : ""}`);
    }
    const at = (card.value || address.value).trim();
    const sender = from.value.trim();
    if (!/^[0-9.]+$/.test(at) || (sender && !/^[0-9.]+$/.test(sender))) return say("Say the address as numbers, such as 10.0.0.2.", true);
    send_(`source artnet ${at} stream ${Number(stream.value) || 0}${sender ? ` from ${sender}` : ""}`);
  });

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const t = track();
    const lines = [];
    if (rate.value !== (t.rate ?? "received")) lines.push(`rate ${rate.value}`);
    const by = offset.value.trim();
    if (by !== (t.offset ?? "")) {
      if (by && !/^-?[0-9:;]+$/.test(by)) return say("Say the offset as timecode, such as -00:00:10:00.", true);
      lines.push(`offset ${by || "off"}`);
    }
    const on = loss.value === "run" ? Number(seconds.value) : null;
    if (on !== t.run_on) lines.push(on === null ? "loss stop" : `loss run ${on}`);
    if (lines.length) send_(...lines);
  });
  for (const e of [kind, card, loss, channel]) e.addEventListener("input", () => shape());

  function paint(row, now) {
    const t = tracks()[row.number];
    const at = t.position;
    let text = "--:--:--:--";
    if (at) {
      const [num, den] = at.per_second;
      const gone = Math.min(DIGITS_ON, Math.max(0, now - row.since)) / 1000;
      let frame = at.frame + t.speed * Math.floor((gone * num) / den);
      // News can be a frame or two behind where the digits got to: they wait.
      const ahead = row.shown === null ? 0 : (row.shown - frame) * t.speed;
      if (ahead > 0 && ahead <= 3) frame = row.shown;
      row.shown = frame;
      text = timecodeText(at, frame);
    }
    setText(row.digits, text);
  }

  function draw() {
    if (!state.timecode) return;
    if (chosen && (chosen.opened !== state.opened || state.you)) chosen = null;
    const wrong = state.timecode.problems.join(". ");
    setText(problems, wrong);
    problems.hidden = !wrong;
    note.hidden = !state.you;
    const now = performance.now();
    tracks().forEach((t, i) => {
      const row = rows[i];
      row.number = i;
      const key = JSON.stringify([t.position, t.speed]);
      if (key !== row.key) {
        if (!t.position || t.speed === 0) row.shown = null;
        row.key = key;
        row.since = now;
      }
      row.li.dataset.state = t.state;
      setText(row.name, `${t.number}${t.name ? ` ${t.name}` : ""}`);
      setText(row.status, TRACK_STATES[t.state]);
      setText(row.about, [
        sourceText(t.source),
        t.rate ? `rate ${t.rate}` : t.position ? `rate ${t.position.rate} as received` : "rate as received",
        t.wrong_rate ? `the source is at ${t.wrong_rate}, which is not followed` : "",
        t.offset ? `offset ${t.offset}` : "",
        t.run_on ? `runs on ${t.run_on} s` : "",
        t.level !== null ? `level ${t.level} dB` : "",
      ].filter(Boolean).join(", "));
      const following = state.timelines.filter((l) => l.source === `track ${t.number}`).map((l) => `${l.number} ${l.name}`);
      setText(row.follows, following.length ? `Followed by timeline ${following.join(", ")}` : "");
      row.follows.hidden = !following.length;
      row.pick.setAttribute("aria-current", chosen?.number === t.number);
      paint(row, now);
    });
    form.hidden = !chosen;
    if (!chosen) return;
    setText(title, `Track ${chosen.number}`);
    offers(track().source);
    load();
    shape();
  }
  const frame = (now) => {
    if (state.timecode) for (const row of rows) if (tracks()[row.number]?.speed) paint(row, now);
  };
  return { draw, frame };
}

/** One timeline: where it is, buttons that play it, and its events and markers
 *  in one list with a form. The state says what timelines there are and where
 *  they are. What one holds is fetched only after an edit. An event or marker is
 *  followed by its time and what it is, and its number is looked up when what
 *  was fetched has all that was sent before. All words that are sent are one
 *  command: a time has no spaces, and the command or name is last in it. */
function timelinePart(body) {
  const box = make("div", "timeline");
  const which = make("select");
  which.ariaLabel = "Timeline";
  const none = make("p", "none", "No timelines yet. Type timeline add NAME to make one.");
  const position = make("b", "timeline-position");
  const about = make("p", "timeline-about");
  const transport = (word, text) => button(text, () => turn(() => command_(word)));
  const start = transport("start", "Play");
  const pause = transport("pause", "Pause");
  const stop = transport("stop", "Stop");
  const record = button("Record", () => turn(() => command_(playing()?.recording == null ? "record" : "record off")));
  const source = make("select");
  source.ariaLabel = "Where the time comes from";
  source.addEventListener("change", () => {
    const value = source.value;
    turn(() => command_(`source ${value}`));
    source.blur();
  });
  let offered = "";
  const keys = make("div", "timeline-keys");
  keys.append(start, pause, stop, record);
  const rows = make("ol", "timeline-rows");
  const empty = make("p", "none", "No events or markers yet.");

  const form = make("form", "timeline-form");
  const title = make("b");
  const kind = make("select");
  kind.ariaLabel = "What to add";
  kind.append(new Option("Event", "event"), new Option("Marker", "marker"));
  const time = field("Time, such as 00:01:30:00", { ariaLabel: "Time", spellcheck: false, maxLength: 16 });
  const here = button("Now", () => { time.value = playing()?.at ?? "00:00:00:00"; });
  here.title = "Put in where the timeline is";
  const when = make("div", "timeline-when");
  when.append(time, here);
  const text = field("", { spellcheck: false, autocapitalize: "off" });
  const save = make("button");
  const go = button("Go there", () => send_((item, n) => [`timeline ${n} go ${item.at}`]));
  const remove = button("Remove", () => send_((item, n) => [`timeline ${n} ${item.kind === "event" ? "event" : "marker"} ${item.number} off`]));
  const back = button("New", () => choose(null));
  const tools = make("div", "timeline-tools");
  tools.append(save, go, remove, back);
  form.append(title, kind, when, text, tools);
  box.append(which, none, position, about, source, keys, empty, rows, form);
  body.append(box);

  let id = null; // of the timeline that is shown
  let held = null; // { key, id, items } of what was fetched
  let fetching = false;
  let again = 0; // not before this, after a fetch that failed
  let chosen = null; // { opened, id, kind, at, what, number } of what is in the form
  let loaded = ["", ""]; // what was put in the fields
  const fields = [time, text];
  const oneLine = (words) => words.replace(/\s+/g, " ").trim();
  const may = () => !state.you || state.you.role === "change";
  const mayPlay = () => !state.you || state.you.role !== "look";
  const timeline = () => state.timelines.find((t) => t.id === id);
  const playing = () => state.transport[id];
  const keyNow = () => `${state.opened} ${state.edits} ${id}`;
  const turn = (job) => songTurn(job, () => say("Lumora is not answering. The timeline was not changed.", true));
  const command_ = (word) => {
    const t = timeline();
    if (t) ask(`timeline ${t.number} ${word}`);
  };
  const same = (a, b) => a.kind === b.kind && a.at === b.at && a.what === b.what;
  // The one at the same place first, as there can be two that are alike.
  const find = (ref) => (held?.id === ref.id
    ? held.items.find((i) => same(i, ref) && i.number === ref.number) ?? held.items.find((i) => same(i, ref))
    : undefined);

  async function load() {
    const key = keyNow();
    const asked = id;
    if (fetching || !asked || held?.key === key || performance.now() < again) return;
    fetching = true;
    try {
      const news = await (await fetch(`timeline/${encodeURIComponent(asked)}`, { signal: AbortSignal.timeout(3000) })).json();
      if (news.error) throw new Error(news.error);
      const events = news.events.map((e, i) => ({
        kind: "event", number: i + 1, frame: e.frame, at: e.at,
        what: e.command[1] ?? "", words: e.command[2], key: JSON.stringify(e.command[0]),
      }));
      const markers = news.markers.map((m, i) => ({ kind: "marker", number: i + 1, frame: m.frame, at: m.at, what: m.name, words: m.name }));
      // Stable, so that a marker is before the events of its time.
      const items = [...markers, ...events].sort((a, b) => a.frame - b.frame);
      if (asked === id) held = { key, id: asked, items };
      paint();
    } catch (e) {
      again = performance.now() + 1000;
      console.warn(e);
    }
    fetching = false;
  }

  /** Send what `lines` gives for what is chosen, as it is numbered then. */
  function send_(lines, after = () => {}) {
    const ref = chosen;
    const since = performance.now();
    const job = () => {
      const t = state.opened === ref.opened && state.timelines.find((x) => x.id === ref.id);
      if (t && id === ref.id && held?.key !== keyNow() && performance.now() - since < SONG_WAIT) {
        load();
        return turn(job);
      }
      const item = t && held?.key === keyNow() && find(ref);
      if (!item) return say("The timeline has changed. Nothing was sent.", true);
      ask(...lines(item, t.number));
      after();
    };
    turn(job);
  }

  function choose(item) {
    chosen = item && { opened: state.opened, id, kind: item.kind, at: item.at, what: item.what, number: item.number };
    loaded = item ? [item.at, item.what] : ["", ""];
    fields.forEach((f, i) => { f.value = loaded[i]; });
    if (item) kind.value = item.kind;
    paint();
    draw();
  }

  const wrongTime = (at) => (/^[0-9:;.]+$/.test(at) ? null : "Say when, such as 00:01:30:00.");
  const wrongText = (words, marker) => {
    if (!words) return marker ? "Give the marker a name." : "Say what the event does, such as go 1.";
    return marker && words.length > 60 ? "A marker's name has at most 60 characters." : null;
  };

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!may()) return;
    const [at, words] = fields.map((f) => oneLine(f.value));
    const marker = (chosen?.kind ?? kind.value) === "marker";
    if (chosen) {
      const changed = [at !== loaded[0], words !== loaded[1]];
      if (!changed.some(Boolean)) return;
      const why = (changed[0] && wrongTime(at)) || (changed[1] && wrongText(words, marker));
      if (why) return say(why, true);
      const ref = chosen;
      const word = marker ? "marker" : "event";
      send_((item, n) => {
        const one = `timeline ${n} ${word} ${item.number}`;
        // An event in one command: the first ends a recording, after which the
        // number can be another's.
        if (!marker && changed[0] && changed[1]) return [`${one} at ${at} do ${words}`];
        return [
          // The time last, as it can give it another number.
          ...(changed[1] ? [`${one} ${marker ? "name" : "do"} ${words}`] : []),
          ...(changed[0] ? [`${one} at ${at}`] : []),
        ];
      }, () => {
        // It is followed as what it is now. A change that was refused leaves it
        // as it was, and what was typed stays.
        const since = performance.now();
        const wait = () => {
          if (held?.key !== keyNow() && performance.now() - since < SONG_WAIT) return load(), turn(wait);
          if (chosen !== ref || held?.key !== keyNow() || find(ref)) return;
          const what = changed[1] ? words : ref.what;
          choose(held.items.find((i) => i.kind === ref.kind && i.at === at && i.what === what) ?? null);
        };
        turn(wait);
      });
      return;
    }
    const why = wrongTime(at) || wrongText(words, marker);
    if (why) return say(why, true);
    const t = timeline();
    if (!t) return;
    const sent = fields.map((f) => f.value);
    const count = () => timeline()?.[marker ? "markers" : "events"] ?? 0;
    turn(() => {
      const before = count();
      ask(marker ? `timeline ${t.number} marker at ${at} ${words}` : `timeline ${t.number} at ${at} do ${words}`);
      // The words stay in the fields until it is there.
      turn(() => {
        if (count() > before && !chosen && fields.every((f, i) => f.value === sent[i])) choose(null);
      });
    });
  });

  which.addEventListener("change", () => { id = which.value; held = null; choose(null); });
  kind.addEventListener("change", () => draw());

  // Rows stay, and only what differs is written, as there can be 1000 events.
  const shown = [];
  function row() {
    const li = make("li");
    const pick = button("", () => { if (may()) choose(li.item); });
    pick.append(make("span"), make("small"), make("span"));
    li.append(pick);
    return li;
  }
  function paint() {
    const items = held?.id === id ? held.items : [];
    while (shown.length > items.length) shown.pop().remove();
    while (shown.length < items.length) {
      shown.push(row());
      rows.append(shown.at(-1));
    }
    const at = chosen && find(chosen);
    items.forEach((item, i) => {
      const li = shown[i];
      li.item = item;
      li.className = item.kind;
      const [pick] = li.children;
      const [time_, called, words] = pick.children;
      setText(time_, item.at);
      setText(called, `${item.kind === "event" ? "Event" : "Marker"} ${item.number}`);
      setText(words, item.words);
      pick.setAttribute("aria-current", item === at);
    });
  }

  function draw() {
    const all = state.timelines;
    if (!all) return;
    if (!all.some((t) => t.id === id)) {
      id = all[0]?.id ?? null;
      held = null;
      if (chosen) return choose(null);
      paint();
    }
    const options = JSON.stringify(all.map((t) => [t.id, t.number, t.name]));
    if (which.shown !== options) {
      which.shown = options;
      which.replaceChildren(...all.map((t) => new Option(`${t.number} ${t.name}`, t.id)));
    }
    if (id) which.value = id;
    none.hidden = all.length > 0;
    for (const e of [which, position, about, source, keys, rows, form]) e.hidden = !id;
    empty.hidden = !id || held?.id !== id || held.items.length > 0;
    if (!id) return;
    const t = timeline();
    const p = playing();
    const tracks = state.timecode.tracks.map((x) => [String(x.number), `Timecode track ${x.number}${x.name ? ` ${x.name}` : ""}`]);
    const all_ = JSON.stringify(tracks);
    if (offered !== all_) {
      offered = all_;
      source.replaceChildren(new Option("Lumora's clock", "clock"), ...tracks.map(([value, text]) => new Option(text, value)));
    }
    if (document.activeElement !== source && settled()) source.value = t.source === "clock" ? "clock" : t.source.slice("track ".length);
    source.disabled = !may();
    setText(position, p?.at ?? "00:00:00:00");
    setText(about, [
      !p ? "Stopped" : p.state === "paused" ? "Paused" : "Playing",
      p?.recording != null ? `recording ${p.recording} events` : "",
      p?.waits ? "waiting for timecode" : "",
      t.source === "clock" ? "on Lumora's clock" : `from timecode ${t.source}`,
      `rate ${t.rate}`,
      t.source !== "clock" ? `offset ${t.offset}` : "",
    ].filter(Boolean).join(", "));
    start.setAttribute("aria-pressed", p?.state === "playing");
    pause.setAttribute("aria-pressed", p?.state === "paused");
    record.setAttribute("aria-pressed", p?.recording != null);
    start.disabled = pause.disabled = stop.disabled = !mayPlay();
    record.disabled = !may();
    load();

    form.hidden = !may();
    let gone = false;
    // Only what has all that was sent says whether it is there.
    if (chosen && settled() && !songJobs.length && held?.key === keyNow()) {
      const item = find(chosen);
      if (item) chosen.number = item.number;
      else if (fields.some((f, i) => f.value !== loaded[i])) gone = true;
      else return choose(null);
    }
    const marker = (chosen?.kind ?? kind.value) === "marker";
    const label = marker ? "Name of the marker" : "Command, such as go 1";
    text.placeholder = text.ariaLabel = label;
    setText(title, !chosen ? "New" : gone ? "It is no longer in the timeline" : `Change ${chosen.kind} ${chosen.number}`);
    setText(save, chosen ? "Save" : "Add");
    kind.hidden = Boolean(chosen);
    save.disabled = gone;
    go.hidden = remove.hidden = back.hidden = !chosen;
    remove.disabled = gone;
    go.disabled = gone || t.source !== "clock";
  }
  return { draw };
}

/** What comes next, and the outside calendar: its file or link, and the names
 *  of its events with their commands. All text of it comes from outside, and is
 *  set as text only. Only the page at the computer has a file and a link to
 *  choose. The link is in a password field, which is emptied as it is sent, and
 *  it goes in a request of its own, never in a command. */
function outsideCalendar() {
  const next = make("ol", "calendar-next");
  const noNext = make("p", "none");
  const source = make("p");
  const reading = make("p", "calendar-about");
  const problem = make("p", "calendar-problem");

  const post = async (asked) => {
    const response = await fetch("outside", { method: "POST", body: JSON.stringify(asked) });
    if (!response.ok) throw new Error(response.status);
    const result = await response.json();
    if (result.error) say(result.error, true);
    else if (result.reply) tell(result.reply);
    return result;
  };
  const lost = () => say("Lumora is not answering. The outside calendar may not have changed.", true);

  const files = make("div", "calendar-files");
  const choose = button("Choose an .ics file", async () => {
    try {
      const found = await post({ files: null });
      if (found.error) return;
      const offered = found.files.map((file) => button(file, () => {
        ask(`outside file ${file}`);
        files.replaceChildren();
      }));
      const where = found.folder ? `Put one in ${found.folder}, the folder of the show.` : "Save the show first.";
      files.replaceChildren(...(offered.length ? offered : [make("p", "none", `No .ics file beside the show. ${where}`)]));
    } catch {
      lost();
    }
  });
  const link = field("Link that starts with https://", { type: "password", ariaLabel: "Link to a calendar", autocomplete: "off", spellcheck: false });
  const use = make("button", "", "Use link");
  const linked = make("form", "calendar-link");
  linked.append(link, use);
  linked.addEventListener("submit", async (event) => {
    event.preventDefault();
    const given = link.value.trim();
    link.value = "";
    if (!given) return say("Give the link first.", true);
    try {
      await post({ link: given });
    } catch {
      lost();
    }
  });
  const takeAway = button("Take it away", () => {
    if (state.calendar.outside.link) post({ link: null }).catch(lost);
    else ask("outside file off");
  });
  const here = make("div", "calendar-source");
  here.append(choose, files, linked, takeAway);

  const names = make("ol", "calendar-names");
  const more = make("p", "calendar-about");
  const form = make("form", "calendar-form");
  const title = make("b");
  const command = field("Command, such as master 40", { ariaLabel: "What events with this name do", spellcheck: false, autocapitalize: "off" });
  const missed = make("select");
  missed.ariaLabel = "An event that was missed";
  missed.append(new Option("A missed event is left out", "skip"), new Option("A missed event is caught up", "catch up"));
  const save = make("button", "", "Save");
  const nothing = button("Do nothing", () => {
    ask(`outside ${chosen.word} off`);
    pick(null);
  });
  const cancel = button("Cancel", () => pick(null));
  const tools = make("div", "calendar-tools");
  tools.append(save, nothing, cancel);
  form.append(title, command, missed, tools);
  let chosen = null; // { opened, word, name } of the name that is in the form

  function pick(n) {
    chosen = n && { opened: state.opened, word: n.word, name: n.name };
    command.value = n?.command?.[1] ?? "";
    missed.value = n?.catch_up ? "catch up" : "skip";
    form.hidden = !n;
    if (n) {
      setText(title, `Events named ${n.name}`);
      nothing.hidden = !n.command;
      command.focus();
    }
  }
  form.hidden = true;
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const does = oneLine(command.value);
    if (!does) return say("Say what the events do, such as master 40.", true);
    ask(`outside ${chosen.word} ${missed.value} do ${does}`);
    pick(null);
  });

  const nextRow = (n) => {
    const li = make("li");
    li.append(
      make("small", "", `${n.when}, ${n.from === "Lumora" ? "from Lumora" : "from the outside calendar"}`),
      make("b", "", n.name),
      make("span", "", n.command ?? "Does nothing"),
    );
    return li;
  };
  const nameRow = (n) => {
    const li = make("li");
    const what = make("div");
    what.append(
      make("b", "", n.name),
      make("span", "", n.command ? `${n.command[2]}${n.catch_up ? ", catch up" : ""}` : "Does nothing"),
      make("small", "", n.next ? `Next ${n.next}` : "Not coming in the next 3 months"),
    );
    li.append(what);
    if (n.may && n.word) {
      const set = button(n.command ? "Change" : "Choose a command", () => pick(n));
      set.ariaLabel = `${n.command ? "Change the command of" : "Choose a command for"} ${n.name}`;
      li.append(set);
    } else if (n.may) li.append(make("small", "", "This name cannot be written in a command."));
    return li;
  };
  const fillNext = filled(next, nextRow);
  const fillNames = filled(names, nameRow);

  function draw() {
    const { on, outside, coming } = state.calendar;
    const may = !state.you || state.you.role === "change";
    fillNext(coming);
    noNext.hidden = coming.length > 0;
    setText(noNext, on ? "Nothing is coming." : "The calendar is off.");
    const has = Boolean(outside.file) || outside.link;
    setText(source, outside.file ? `File ${outside.file}` : outside.link ? "A link is set." : "No file or link.");
    setText(reading, !has ? "" : outside.read ? `Read ${outside.read}. The copy is ${outside.age} old.` : "Not read yet.");
    reading.hidden = !has;
    setText(problem, outside.problem ?? "");
    problem.hidden = !outside.problem;
    // Only at the computer itself.
    here.hidden = Boolean(state.you);
    takeAway.hidden = !has;
    fillNames(outside.names.map((n) => ({ ...n, may })));
    setText(more, outside.more ? `And ${outside.more} more names.` : "");
    more.hidden = !outside.more;
    if (chosen && (chosen.opened !== state.opened || !may)) pick(null);
  }

  const elements = [
    make("b", "", "What comes next"), noNext, next,
    make("b", "", "Outside calendar"), source, reading, problem, here, names, more, form,
  ];
  return { elements, draw };
}

// -- MIDI and OSC -----------------------------------------------------------------

// The names of MIDI inputs and the paths of OSC come from outside. They are shown
// as text only, and what is sent is one line.
const INPUT = /^(?:(?:cc|note):[0-9]+:[0-9]+|osc:\/[!-~]+)$/;
const inputWords = (input) => {
  const [kind, ...rest] = input.split(":");
  return kind === "osc" ? `OSC ${rest.join(":")}` : `${rest.join(":")} (${kind === "cc" ? "control change" : "note"})`;
};
const oneLine = (text) => text.replace(/\s+/g, " ").trim();
/** Whether `midi clock NAME` means this input. A name that ends in "on" or "off"
 *  is read as switching an input. */
const canClock = (name) => !/(^| )(on|off)$/.test(name);

/** Make `box` have one element for each of `all`, by `keyOf`. Those that are
 *  there stay the same, so that a press is for what was shown. */
function keyed(box, made, all, keyOf, create, fill) {
  const keys = new Set(all.map(keyOf));
  for (const [key, e] of made) {
    if (keys.has(key)) continue;
    e.remove();
    made.delete(key);
  }
  all.forEach((one, i) => {
    const key = keyOf(one);
    if (!made.has(key)) {
      made.set(key, create());
      box.insertBefore(made.get(key), box.children[i] ?? null);
    }
    fill(made.get(key), one);
  });
}

/** MIDI inputs, the map of MIDI and OSC, and whether OSC is listened for. It only
 *  shows and chooses, as Lumora does the rest. */
function controls(body) {
  const box = make("div", "controls");
  const head = (text) => make("h3", "controls-head", text);
  const note = (text = "") => make("p", "controls-note", text);
  const lost = () => say("Lumora is not answering. Nothing was changed.", true);
  const mapping = (input) => JSON.stringify(state.controls.find((c) => c.input === input) ?? null);

  // MIDI inputs
  const inputs = make("ul", "controls-list");
  const inputRows = new Map();
  const problem = note();
  problem.classList.add("controls-warn");
  const noInputs = note("No MIDI inputs. Connect one.");
  function inputRow() {
    const li = make("li", "controls-row");
    const flip = button("", () => {
      const { name, used } = li.shown;
      // `midi clock off` means the clock, also for an input of that name.
      if (used && name === "clock" && state.midi.clock !== null) return say("Choose no MIDI clock in Speed masters first.", true);
      ask(`midi ${name} ${used ? "off" : "on"}`);
    }, "controls-switch");
    li.append(make("span", "controls-name"), flip);
    return li;
  }
  function fillInput(li, i) {
    li.shown = i;
    const [name, flip] = li.children;
    const wrong = i.missing ? "missing" : (i.problem ?? "");
    setText(name, wrong ? `${i.name} (${wrong})` : i.name);
    setText(flip, i.used ? "On" : "Off");
    flip.ariaPressed = i.used;
    flip.ariaLabel = `Use ${i.name}`;
  }

  // Learning
  const last = make("div", "controls-last");
  const offer = (input) => {
    held = input;
    what.value = command.value = "";
    draw();
    if (input) inSight(learn, form);
  };
  const heardRow = () => {
    const row = make("div", "controls-heard");
    const text = make("span", "controls-name");
    const label = make("small");
    const big = make("b", "controls-input");
    text.append(label, big);
    const use = button("Map", () => offer(row.input));
    row.append(text, use);
    return { row, use, label, big };
  };
  const midiLast = heardRow();
  const oscLast = heardRow();
  last.append(midiLast.row, oscLast.row);
  const learnNote = note("To map a control, move it, or send OSC.");

  const form = make("form", "controls-form");
  const title = make("p", "controls-title");
  const now = note();
  const what = make("select");
  what.ariaLabel = "What it does";
  const command = field("Command, such as go", { ariaLabel: "Command of the button", spellcheck: false, autocapitalize: "off" });
  const cancel = button("Cancel", () => offer(null));
  const tools = make("div", "controls-tools");
  tools.append(make("button", "", "Map"), cancel);
  form.append(title, now, what, command, tools);
  what.addEventListener("change", () => draw());

  let held = null; // the input that the form is for
  let heardMidi = null;
  let heardOsc = null;
  let opened = null;
  let listed = null;
  let sending = false;
  // While something is chosen or typed, the form stays for the same input.
  const touched = () => held !== null && (what.value !== "" || command.value !== "" || form.contains(document.activeElement));

  /** The command for what is chosen, with the numbers that things have now, or
   *  null if that is gone. */
  function lineFor(input, chosen, typed) {
    const [kind, id] = chosen.split(/:(.*)/s);
    if (kind === "do") return typed && `map ${input} do ${typed}`;
    if (kind === "grand") return `map ${input} master`;
    const all = { master: state.masters, level: state.lists, variable: state.variables }[kind];
    const one = all?.find((o) => String(kind === "variable" ? o.number : o.id) === id);
    return one ? `map ${input} ${kind} ${one.number}` : null;
  }
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const input = held;
    const [chosen, raw] = [what.value, command.value];
    const typed = oneLine(raw);
    if (!input || !INPUT.test(input) || sending) return;
    if (!chosen) return say("Choose what it does first.", true);
    if (chosen === "do" && !typed) return say("Type a command first.", true);
    const before = mapping(input);
    const show = state.opened;
    sending = true;
    const over = () => { sending = false; };
    const dropped = () => { over(); lost(); };
    songTurn(() => {
      const line = lineFor(input, chosen, typed);
      if (state.opened !== show || mapping(input) !== before || !line) {
        over();
        return say(`The map has changed. ${inputWords(input)} was not mapped.`, true);
      }
      ask(line);
      songTurn(() => {
        over();
        // What was refused stays in the form, to be put right.
        if (mapping(input) !== before && held === input && what.value === chosen && command.value === raw) offer(null);
      }, over);
    }, dropped);
  });

  // The map
  const mapped = make("ul", "controls-list");
  const mappedRows = new Map();
  const noMap = note("Nothing is mapped yet.");
  function mappedRow() {
    const li = make("li", "controls-row");
    const text = make("span", "controls-name");
    text.append(make("b"), make("span"));
    const change = button("Change", () => offer(li.shown.input));
    const remove = button("Remove", () => {
      const { input } = li.shown;
      const before = JSON.stringify(li.shown);
      const show = state.opened;
      if (!INPUT.test(input)) return;
      songTurn(() => {
        if (state.opened !== show || mapping(input) !== before) return say(`The map has changed. ${inputWords(input)} was not removed.`, true);
        ask(`map ${input} off`);
      }, lost);
    });
    li.append(text, change, remove);
    return li;
  }
  function fillMapped(li, c) {
    li.shown = c;
    const [text, change, remove] = li.children;
    setText(text.firstChild, inputWords(c.input));
    setText(text.lastChild, c.does);
    change.ariaLabel = `Change ${inputWords(c.input)}`;
    remove.ariaLabel = `Remove ${inputWords(c.input)}`;
  }

  // OSC
  const osc = make("div", "controls-osc");
  const oscState = note();
  const port = field("Port", { ariaLabel: "OSC port", inputMode: "numeric", value: "9000" });
  const portNow = () => {
    const n = Number(port.value.trim());
    if (Number.isInteger(n) && n > 0 && n < 65536) return n;
    say("A port is a number from 1 to 65535.", true);
    return null;
  };
  const here = button("This computer", () => {
    const n = portNow();
    asked = null;
    if (n !== null) ask(`osc on ${n}`);
    draw();
  });
  let asked = null; // the port that the warning is about
  const network = button("Network", () => { asked = portNow(); draw(); });
  const off = button("Off", () => { asked = null; ask("osc off"); draw(); });
  const warning = make("div", "controls-warning");
  const warns = make("p", "controls-note controls-warn");
  const yes = button("Turn on for the network", () => {
    if (asked !== null) ask(`osc on ${asked} network`);
    asked = null;
    draw();
  });
  const no = button("Cancel", () => { asked = null; draw(); });
  const confirm = make("div", "controls-tools");
  confirm.append(yes, no);
  warning.append(warns, confirm);
  port.addEventListener("input", () => { asked = null; draw(); });
  const oscTools = make("div", "controls-tools");
  oscTools.append(port, here, network, off);
  osc.append(oscState, oscTools, warning);

  // Learning has a space of its own under the rest, so that a form that opens by
  // itself moves no button from under a finger.
  const scroll = make("div", "controls-scroll");
  scroll.append(
    note("Lumora reads MIDI and OSC itself. This page only shows and chooses, and need not be open for them to work."),
    head("MIDI inputs"), problem, noInputs, inputs,
    head("Mapped"), noMap, mapped,
    head("OSC"), osc,
  );
  const learn = make("div", "controls-learn");
  learn.append(head("Learn"), last, learnNote, form);
  box.append(scroll, learn);
  body.append(box);

  function drawForm() {
    const midi = state.midi.moved;
    const path = state.osc?.unmapped;
    const oscInput = path ? `osc:${path}` : null;
    const moved = midi?.input ?? null;
    // At first, and for another show, what moved before is only noted.
    if (state.opened !== opened) {
      opened = state.opened;
      held = null;
      what.value = command.value = "";
    } else {
      // What moved since the last look is offered.
      for (const [input, before] of [[oscInput, heardOsc], [moved, heardMidi]]) {
        if (input !== null && input !== before && !touched()) held = input;
      }
    }
    [heardMidi, heardOsc] = [moved, oscInput];

    const show = (parts, input, label) => {
      // Its place is kept while there is nothing, so that the form does not move.
      parts.row.hidden = !input;
      if (!input) return;
      parts.row.input = input;
      setText(parts.label, label);
      setText(parts.big, inputWords(input));
      parts.use.ariaLabel = `Map ${inputWords(input)}`;
    };
    show(midiLast, moved, midi ? `Last moved, on ${midi.from}` : "");
    show(oscLast, oscInput, state.controls.some((c) => c.input === oscInput) ? "Last OSC that was not mapped, mapped since" : "Last OSC that was not mapped");

    form.hidden = !held;
    learnNote.hidden = Boolean(held);
    if (!held) return;
    setText(title, `Map ${inputWords(held)}`);
    const is = state.controls.find((c) => c.input === held);
    setText(now, is ? `It is for: ${is.does}. Mapping replaces that.` : "It does nothing yet.");
    const options = [
      ["", "Choose what it does"],
      ["grand", "Fader: grand master"],
      ...state.masters.map((m) => [`master:${m.id}`, `Fader: master ${m.number} ${m.name}`]),
      ...state.lists.map((l) => [`level:${l.id}`, `Fader: level of list ${l.number} ${listName(l)}`]),
      ...state.variables.filter((v) => !v.calculated).map((v) => [`variable:${v.number}`, `Fader: variable ${v.name}`]),
      ["do", "Button: a command"],
    ];
    const text = JSON.stringify(options);
    if (text !== listed && document.activeElement !== what) {
      listed = text;
      const was = what.value;
      what.replaceChildren(...options.map(([value, words]) => new Option(words, value)));
      what.value = options.some(([value]) => value === was) ? was : "";
    }
    command.hidden = what.value !== "do";
  }

  function draw() {
    const { midi } = state;
    setText(problem, midi.problem ?? "");
    problem.hidden = !midi.problem;
    noInputs.hidden = midi.inputs.length > 0 || Boolean(midi.problem);
    keyed(inputs, inputRows, midi.inputs, (i) => i.name, inputRow, fillInput);
    drawForm();
    noMap.hidden = state.controls.length > 0;
    keyed(mapped, mappedRows, state.controls, (c) => c.input, mappedRow, fillMapped);
    const on = state.osc?.on;
    setText(oscState, on ? `OSC is on, port ${on.port}, ${on.network ? "for the whole network, with no password" : "for this computer only"}.` : "OSC is off.");
    off.disabled = !on;
    warning.hidden = asked === null;
    setText(warns, `OSC has no password. Anyone on the network can then work what is mapped, on port ${asked}.`);
  }
  return { draw };
}

const NEW_EFFECTS = ["step", "absolute", "linear", "focus", "colour", "random"];
/** The kind of a library effect, as `effect N new KIND` names it. */
const effectKind = ({ kind }) => {
  const [name, of] = Object.entries(kind)[0];
  return title((name === "Relative" ? Object.keys(of.moves)[0] : name).toLowerCase());
};

/** The effects of the library as buttons, and what is done with them. */
function effectLibrary(body) {
  const box = make("div", "many library");
  const tiles = make("div", "tiles");
  const controls = make("div", "of-library");
  const sliders = librarySliders();
  const off = button("Off", () => ask("effect off"));
  off.title = "End the library effects on the selection";
  let editing = false; // a press on an effect opens its editor
  let opened = null; // the id of the effect in the editor
  let show = null; // which opening of a show that id is of
  const shut = () => { opened = null; editing = false; edit.ariaPressed = false; };
  const edit = button("Edit", () => { editing = !editing; edit.ariaPressed = editing; });
  edit.ariaPressed = false;
  edit.title = "Then press the effect to change";
  const editor = effectEditor(() => { shut(); draw(); });
  const ends = make("div", "row");
  ends.append(off, edit);
  controls.append(sliders.size.e, sliders.rate.e, ends);
  const add = make("div", "row new");
  add.setAttribute("role", "group");
  add.setAttribute("aria-label", "New effect");
  let made = 0; // the number that was asked for last
  add.append(make("span", "", "New"), ...NEW_EFFECTS.map((kind) => {
    const b = button(title(kind), () => {
      const used = new Set(state.effects.map((o) => Number(o.number)));
      let n = 1;
      // The state may not tell yet of the one that was just asked for.
      while (used.has(n) || (!settled() && n <= made)) n++;
      made = n;
      ask(`effect ${n} new ${kind}`);
    });
    b.setAttribute("aria-label", `New ${kind} effect`);
    return b;
  }));
  box.append(tiles, controls, add);
  body.append(box, editor.e);
  const fill = filled(tiles, ([number, name, colour, kind, on, leftOut, about]) => {
    if (number === null) return make("p", "none", "No effects yet. Make one with New.");
    const b = button("", () => {
      if (!editing) return ask(`effect ${number}`);
      opened = state.effects.find((o) => Number(o.number) === Number(number))?.id ?? null;
      show = state.opened;
      draw();
    });
    b.append(make("small", "", number), make("span", "", name), make("small", "kind", leftOut ? `${kind}, not played` : kind));
    b.title = about;
    b.className = `object${on ? " on" : ""}`;
    b.ariaPressed = on;
    marked(b, colour);
    return b;
  });
  const draw = () => {
    // Another show can have another effect with the same id.
    const now = show === state.opened ? state.effects.find((o) => o.id === opened) : undefined;
    if (opened !== null && !now) shut();
    if (!now) editor.close();
    box.hidden = Boolean(now);
    editor.e.hidden = !now;
    if (now) return editor.draw(now);
    const all = state.effects.map((o) => [o.number, o.name, o.colour, effectKind(o.effect), Boolean(o.on), Boolean(o.left_out), marksOn(o)]);
    fill(all.length ? all : [[null]]);
    sliders.draw(state.library_on);
    off.disabled = !state.library_on;
    edit.disabled = !state.effects.length;
  };
  return { draw };
}

// Values that can have a time of their own. Single attributes can get one with a
// command, and then have a row as well.
const OWN = ["dimmer", "position", "colour", "beam"];

/** The fields for one cue. They keep what is typed until it is saved. */
function cueTimes(body, o) {
  const form = make("form", "times");
  const which = make("select");
  which.ariaLabel = "Cue";
  const input = (text, more = {}) => {
    const e = make("label", "", text);
    const i = Object.assign(make("input"), { autocomplete: "off", inputMode: "decimal", ...more });
    e.append(i);
    return Object.assign(i, { row: e });
  };
  const name = input("Name", { inputMode: "text", maxLength: 60 });
  const [up, down, delay] = ["Up", "Down", "Delay"].map((text) => input(text));
  const shift = input("Shift", { placeholder: "off" });
  shift.row.title = "The selected units start one after another, in the order you selected them. The last one starts this much after the first";
  const follow = input("Next cue after", { placeholder: "off" });
  // A negative hang must be typeable: a phone's decimal keypad has no minus sign.
  const hang = input("Hang", { placeholder: "off", inputMode: "text" });
  hang.row.title = "Seconds from the end of this cue's fades to the next cue's start. Negative: the next cue starts this long before the fades end";
  const tempo = input("BPM at start", { placeholder: "off" });
  const from = make("select");
  for (const [value, text] of [["start", "first to last"], ["reverse", "last to first"], ["middle", "from the middle"], ["ends", "from the ends"]]) from.add(new Option(text, value));
  const fromRow = make("label", "", "Order of shift");
  fromRow.append(from);
  const mib = Object.assign(make("input"), { type: "checkbox" });
  const mibRow = make("label", "check");
  mibRow.append(mib, "Move in black");
  mibRow.title = "Lamps that are dark before this cue get ready for it";
  const check = (text, about) => {
    const box = Object.assign(make("input"), { type: "checkbox" });
    const row = make("label", "check");
    row.append(box, text);
    row.title = about;
    return { box, row };
  };
  const block = check("Block", "Nothing goes on into this cue. It sets all it has itself, so changes in the cues before stop here");
  const assert = check("Assert", "What goes on into this cue starts as if the cue set it: with its times, and over other lists");
  const checks = make("div", "row");
  checks.append(mibRow, block.row, assert.row);
  const table = make("table");
  // The parts of the cue: values that have a time together.
  const partTable = make("table");
  const partHead = make("tr");
  partHead.append(...["Part", "Up", "Down", "Delay", "Values", ""].map((t) => make("th", "", t)));
  partHead.children[4].title = "How many values are in the part. It does not say which units they are of";
  partTable.append(partHead);
  const partNote = make("p", "none", "A part's time goes before the Own times above.");
  const into = make("select");
  into.ariaLabel = "Which part";
  const put = button("Put the selected units in a part", () => {
    const c = cue();
    if (!c) return;
    if (!state.selection.length) return say("Select units first.", true);
    let n = Number(into.value);
    // A new part gets the lowest number that is free.
    if (!n) for (n = 1; c.parts.some((p) => p.number === n); n++);
    send(inList(o, [`cuepart ${number} ${n} for ${state.selection.join(" ")}`]), newGesture(), "typed");
  });
  const putRow = make("div", "row");
  putRow.append(into, put);
  const partBox = make("div", "cue-parts");
  partBox.append(partTable, partNote, putRow);
  const save = make("button", "", "Save");
  const reshift = button("Shift the selected units instead", () => {
    const c = cue();
    if (c) send(inList(o, shiftLines(c, true)), newGesture());
  });
  const buttons = make("div", "row");
  buttons.append(save, reshift);
  const pick = make("label", "", "Cue");
  pick.append(which);
  form.append(pick, name.row, up.row, down.row, delay.row, shift.row, fromRow, follow.row, hang.row, tempo.row, checks, table, partBox, buttons);
  const none = make("p", "none", "No cues yet.");
  body.append(none, form);

  let number = null; // of the cue in the fields
  let loaded = null; // the cue as it was put there
  let typedIn = false;
  let loadedOwn = ""; // what the fields outside the parts showed when they were filled in
  let loadedFollow = ""; // what the follow and hang fields showed when they were filled in
  let loadedHang = "";
  let rows = new Map();
  const partRows = new Map(); // by the number of the part
  const cues = () => cuesOf(theList(o));
  const cue = () => cues().find((c) => c.number === number);
  const times = (c) => c.time ?? [state.default_time, state.default_time, 0];
  const text = (e) => e.value.trim().replace(",", ".");
  const order = (c) => Object.values(c.shifts)[0]?.from ?? "start";

  const own = () => JSON.stringify([...form.elements].filter((e) => e !== which && e !== into && !partTable.contains(e))
    .map((e) => (e.type === "checkbox" ? e.checked : e.value)));
  const typedInRow = (r) => r.fields.some((f, i) => text(f) !== r.shown[i]);

  // A row keeps what was typed in it, also when the rest of the part changes.
  const partRow = (n) => {
    const row = make("tr");
    const fields = ["up", "down", "delay"].map((what) => Object.assign(make("input"), { inputMode: "decimal", autocomplete: "off", ariaLabel: `Part ${n} ${what}` }));
    const values = make("td");
    const remove = button("Remove", () => send(inList(o, [`cuepart ${number} ${n} off`]), newGesture(), "typed"));
    remove.ariaLabel = `Remove part ${n}`;
    row.append(make("th", "", n), ...[...fields, remove].map((f) => { const cell = make("td"); cell.append(f); return cell; }));
    row.insertBefore(values, row.lastChild);
    return { row, fields, values, shown: ["", "", ""] };
  };
  const drawParts = (c) => {
    const lost = [];
    for (const [n, r] of partRows)
      if (!c.parts.some((p) => p.number === n)) {
        if (typedInRow(r)) lost.push(n);
        r.row.remove();
        partRows.delete(n);
      }
    if (lost.length) {
      say(lost.map((n) => `Part ${n} was removed, so what you typed for it was not saved.`).join(" "), true);
      // With nothing else typed, the form follows the cue again.
      if (own() === loadedOwn && ![...partRows.values()].some(typedInRow)) typedIn = false;
    }
    c.parts.forEach((p, at) => {
      if (!partRows.has(p.number)) partRows.set(p.number, partRow(p.number));
      const r = partRows.get(p.number);
      // After the heading. A row that is in its place is not moved, so it keeps the focus.
      if (partTable.children[at + 1] !== r.row) partTable.insertBefore(r.row, partTable.children[at + 1] ?? null);
      setText(r.values, String(p.values));
      p.time.map(String).forEach((value, i) => {
        if (value === r.shown[i]) return;
        if (!typedIn || r.fields[i].value === r.shown[i]) r.fields[i].value = value;
        r.shown[i] = value;
      });
    });
    partTable.hidden = partNote.hidden = into.hidden = !c.parts.length;
    const chosen = c.parts.some((p) => String(p.number) === into.value) ? into.value : "";
    fillInto([["", "A new part"], ...c.parts.map((p) => [String(p.number), `Part ${p.number}`])]);
    into.value = chosen;
  };
  const fillInto = filled(into, ([value, words]) => new Option(words, value));

  // Only what was changed in a field is sent. The command takes all three times,
  // so the others are sent as the part has them now.
  const partLines = (c) => {
    const lines = [];
    for (const [n, r] of partRows) {
      const typed = r.fields.map(text);
      const changed = typed.map((t, i) => t !== r.shown[i]);
      if (!changed.includes(true)) continue;
      const old = c.parts.find((p) => p.number === n)?.time.map(String) ?? r.shown;
      const [up, down, delay] = typed.map((t, i) => (changed[i] ? t : old[i]));
      // As for the cue: an empty down is as up if that was given.
      lines.push(`cuepart ${number} ${n} time ${up || old[0]} ${down || (changed[0] && up) || old[1]} ${delay || "0"}`);
    }
    return lines;
  };

  const load = (c) => {
    typedIn = false;
    for (const r of partRows.values()) r.row.remove();
    partRows.clear();
    name.value = c.name ?? "";
    [up.value, down.value, delay.value] = times(c);
    shift.value = c.shifts.all?.time ?? "";
    from.value = order(c);
    follow.value = c.follow ?? "";
    hang.value = c.hang ?? "";
    loadedFollow = follow.value;
    loadedHang = hang.value;
    tempo.value = c.tempo ?? "";
    mib.checked = c.mib;
    block.box.checked = c.block;
    assert.box.checked = c.assert;
    const head = make("tr");
    head.append(...["Own times", "Up", "Down", "Delay", "Shift"].map((t) => make("th", "", t)));
    rows = new Map();
    const has = Object.keys({ ...c.times, ...c.shifts }).filter((part) => part !== "all");
    table.replaceChildren(head, ...[...new Set([...OWN, ...has])].map((part) => {
      const row = make("tr");
      const own = [...(c.times[part] ?? ["", "", ""]), c.shifts[part]?.time ?? ""];
      const fields = own.map((value, i) => Object.assign(make("input"), { value, inputMode: "decimal", autocomplete: "off", ariaLabel: `${title(part)} ${["up", "down", "delay", "shift"][i]}` }));
      row.append(make("th", "", title(part)), ...fields.map((f) => { const cell = make("td"); cell.append(f); return cell; }));
      rows.set(part, fields);
      return row;
    }));
    loadedOwn = own();
  };

  // Only what was changed is sent.
  const timeLines = (c) => {
    const lines = [];
    const old = times(c).map(String);
    const all = [text(up) || old[0], text(down) || text(up) || old[1], text(delay) || "0"];
    if (all.join() !== old.join()) lines.push(`time ${number} ${all.join(" ")}`);
    for (const [part, fields] of rows) {
      const own = fields.slice(0, 3).map(text);
      const before = c.times[part];
      if (own.every((t) => !t)) {
        if (before) lines.push(`time ${number} ${part} off`);
        continue;
      }
      // What is left out is as in the cue, but down is as up if that is given.
      const now = [own[0] || all[0], own[1] || own[0] || all[1], own[2] || all[2]];
      if (now.join() !== before?.join()) lines.push(`time ${number} ${part} ${now.join(" ")}`);
    }
    return lines;
  };
  // `again` is for shifts that only get other units.
  const shiftLines = (c, again = false) => {
    const lines = [];
    // Shifts can have different orders. They keep them unless another is chosen.
    const turned = from.value !== order(c);
    for (const [part, f] of [["all", shift], ...[...rows].map(([part, fields]) => [part, fields[3]])]) {
      const old = c.shifts[part];
      const words = `shift ${number}${part === "all" ? "" : ` ${part}`}`;
      const time = text(f);
      if (!time && old) lines.push(`${words} off`);
      if (time && (again || time !== String(old?.time) || turned)) lines.push(`${words} ${time}${turned || !old ? ` ${from.value}` : ""}`);
    }
    return lines;
  };
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const c = cue();
    if (!c) return;
    const lines = [];
    if (name.value.trim() !== (c.name ?? "")) lines.push(`name ${number} ${name.value.trim()}`);
    lines.push(...timeLines(c), ...shiftLines(c));
    if (mib.checked !== c.mib) lines.push(`mib ${number} ${mib.checked ? "on" : "off"}`);
    if (block.box.checked !== c.block) lines.push(`${block.box.checked ? "block" : "unblock"} ${number}`);
    if (assert.box.checked !== c.assert) lines.push(`assert ${number} ${assert.box.checked ? "on" : "off"}`);
    // A follow and a hang replace each other, so only one of them can be set in a Save.
    // Offs go first: a set takes the other away, and an off after it would not undo it.
    // Only a field that the person changed, against what it showed when it was filled in.
    const changed = [["follow", follow, loadedFollow], ["hang", hang, loadedHang]].filter(([, f, shown]) => text(f) !== shown);
    const set = changed.filter(([, f]) => text(f));
    // A set takes the other one away, so one set is sent alone, and a refused one leaves the other.
    if (set.length === 2) return say("A cue has a follow or a hang, not both. Nothing was saved. Set one, and clear the other.", true);
    if (set.length === 1) lines.push(`${set[0][0]} ${number} ${text(set[0][1])}`);
    else lines.push(...changed.map(([word]) => `${word} ${number} off`));
    for (const [word, f, old] of [["tempo", tempo, c.tempo]])
      if ((text(f) || "off") !== String(old ?? "off")) lines.push(`${word} ${number} ${text(f) || "off"}`);
    // Last, so that a refused time of a part stops nothing else.
    lines.push(...partLines(c));
    if (!lines.length) return say("Nothing was changed.", false, "typed");
    send(inList(o, lines), newGesture());
    typedIn = false;
  });
  // Choosing a cue or a part is not typing in the cue.
  form.addEventListener("input", (event) => { if (event.target !== which && event.target !== into) typedIn = true; });
  which.addEventListener("change", () => { number = which.value; loaded = null; typedIn = false; into.value = ""; draw(); });

  const fill = filled(which, ([value, words]) => new Option(words, value));
  const draw = () => {
    const all = cues();
    none.hidden = all.length > 0;
    form.hidden = !all.length;
    if (!all.length) return;
    if (!cue()) {
      // To begin with, and when it was deleted: the one on stage, or the first.
      number = (all.find((c) => c.current) ?? all[0]).number;
      loaded = null;
      typedIn = false;
      into.value = "";
    }
    fill(all.map((c) => [c.number, cueWords(c)]));
    if (which.value !== number) which.value = number;
    const c = cue();
    // The parts are drawn by themselves, so that a new one shows in a form that was typed in.
    const { current, next, parts: _, ...now } = c;
    const words = JSON.stringify(now);
    if (words !== loaded && !typedIn) {
      loaded = words;
      load(c);
    }
    drawParts(c);
    const same = ({ units }) => units.join() === state.selection.join();
    const shifts = Object.values(c.shifts);
    reshift.hidden = state.selection.length < 2 || shifts.every(same);
  };
  return { draw };
}

// -- where units hang -----------------------------------------------------------

/** What each number of a place is called, and the furthest it goes from 0. */
const PLACE_FIELDS = [["x", "X", 1000], ["y", "Y", 1000], ["z", "Z", 1000], ["rx", "RX", 360], ["ry", "RY", 360], ["rz", "RZ", 360]];
const PLACE_COMMANDS = [["place", PLACE_FIELDS.slice(0, 3)], ["turn", PLACE_FIELDS.slice(3)]];
const NO_PLACE = { x: 0, y: 0, z: 0, rx: 0, ry: 0, rz: 0 };
// Lumora takes only so much at once.
const PLACE_LINES = 100;

/**
 * Sends the lines of one Save as one undo step, and says whether all of them were
 * done. `send` does not tell that, and a Save has to know it.
 */
async function savePlaces(lines) {
  const gesture = newGesture();
  let done = true;
  for (let from = 0; from < lines.length; from += PLACE_LINES) {
    try {
      const body = JSON.stringify({ lines: lines.slice(from, from + PLACE_LINES), gesture });
      const response = await fetch("command", { method: "POST", body });
      if (!response.ok) throw new Error(response.status);
      const result = await response.json();
      say(result.error || result.reply || "", Boolean(result.error));
      done &&= !result.error;
    } catch {
      say("Not sent. Lumora is not answering.", true);
      return false;
    }
  }
  return done;
}

// How large a unit is in the plan, in the pixels of the part. Dots get smaller
// when they are close, but not smaller than can be pressed.
const PLAN_DOT = 28;
const PLAN_SMALL = 16;
// The plan shows at least so many metres, so one unit or one line of them fits too.
const PLAN_LEAST = 4;
// Units this close in X and Y, in metres, hang above each other.
const PLAN_STACK = 0.1;
// A pointer that moves less than this on the screen is a press and not a drag.
const PLAN_SLOP = 6;

/** Looks up what is near a point, among points filed in squares of `side`. */
function planNear(side) {
  const squares = new Map();
  const cell = (v) => Math.floor(v / side);
  return {
    add(x, y, what) {
      const key = `${cell(x)},${cell(y)}`;
      if (!squares.has(key)) squares.set(key, []);
      squares.get(key).push(what);
    },
    /** All within `side` of the point, and some a little further. */
    around(x, y) {
      const found = [];
      for (let i = -1; i <= 1; i++)
        for (let j = -1; j <= 1; j++) found.push(...(squares.get(`${cell(x) + i},${cell(y) + j}`) ?? []));
      return found;
    },
  };
}

/** Where the units go in a plan of `w` by `h`: X to the right and Y upwards, with
 *  the same scale. `at` is the true place of each, in the order of `units`, and
 *  `spot` is where its dot is drawn. They differ only for units that hang above
 *  each other, which are spread around their place. */
function planSpots(units, w, h) {
  const range = (key) => {
    let [low, high] = [Infinity, -Infinity];
    for (const u of units) [low, high] = [Math.min(low, u.place[key]), Math.max(high, u.place[key])];
    return [(low + high) / 2, Math.max(high - low, PLAN_LEAST)];
  };
  const [[x, wide], [y, deep]] = [range("x"), range("y")];
  const edge = PLAN_DOT / 2 + 3;
  const top = edge + 14; // the word Upstage is above them
  const scale = Math.max(0, Math.min((w - 2 * edge) / wide, (h - top - edge) / deep));
  const at = units.map((u) => [w / 2 + (u.place.x - x) * scale, (top + h - edge) / 2 - (u.place.y - y) * scale]);

  const stacks = [];
  const filed = planNear(PLAN_STACK);
  units.forEach(({ place }, i) => {
    let stack = filed.around(place.x, place.y).find((s) => Math.hypot(s.x - place.x, s.y - place.y) <= PLAN_STACK);
    if (!stack) {
      stack = { x: place.x, y: place.y, of: [] };
      stacks.push(stack);
      filed.add(place.x, place.y, stack);
    }
    stack.of.push(i);
  });

  // As large as the two closest places allow. It stops at the smallest, so that
  // only a few places are ever near each other.
  let size = PLAN_DOT;
  const seen = planNear(PLAN_DOT);
  for (const { of: [i] } of stacks) {
    const [a, b] = at[i];
    for (const [c, d] of seen.around(a, b)) size = Math.min(size, Math.hypot(a - c, b - d));
    if (size <= PLAN_SMALL) break;
    seen.add(a, b, at[i]);
  }
  size = Math.max(PLAN_SMALL, size);

  const spot = [...at];
  for (const { of } of stacks) {
    if (of.length < 2) continue;
    const across = Math.ceil(Math.sqrt(of.length));
    const down = Math.ceil(of.length / across);
    const step = Math.min(size * 0.75, (w - size) / Math.max(across - 1, 1), (h - size) / Math.max(down - 1, 1));
    // The whole stack stays inside the plan.
    const first = (middle, n, least, most) => Math.max(least, Math.min(middle - ((n - 1) * step) / 2, most - (n - 1) * step));
    const left = first(at[of[0]][0], across, size / 2, w - size / 2);
    const upper = first(at[of[0]][1], down, size / 2, h - size / 2);
    of.forEach((i, n) => { spot[i] = [left + (n % across) * step, upper + Math.floor(n / across) * step]; });
  }
  return { at, spot, size };
}

/** The colour of a unit as `drawTile` has it. A unit with cells shows them side
 *  by side, and one without light is dark. */
function planColour(u) {
  const dark = "var(--dark)";
  if (!u.cells.length) {
    const dimmer = (u.levels.dimmer ?? 0) / FULL;
    return dimmer > 0 ? colourOf(u.levels, 0.15 + 0.85 * dimmer) : dark;
  }
  const part = 100 / u.cells.length;
  return `linear-gradient(90deg, ${u.cells.map((c, i) => `${cellColour(u, c) || dark} ${i * part}% ${(i + 1) * part}%`).join(", ")})`;
}

/** The placed units from above. A press on one selects it as in Units, and a drag
 *  from an empty place adds those inside it, by number. */
function planView() {
  const e = make("div", "plan");
  const box = make("div", "plan-box");
  const band = make("i", "plan-band");
  band.hidden = true;
  box.append(make("span", "plan-up", "Upstage"), band);
  const unplaced = make("p", "places-about");
  e.append(box, unplaced);

  const dots = new Map();
  let numbers = "";
  let laid = "";
  let hand = null; // the pointer that is down on the plan

  const there = () => new Set(state.units.map((u) => u.number));
  /** Of dots that overlap, a press takes the one whose centre is nearest. */
  const nearest = (event, number) => {
    if (!event.detail) return number; // from the keyboard
    const [x, y] = within(event);
    const units = there();
    let [best, least] = [number, Infinity];
    for (const [n, { spot: [a, b] }] of dots) {
      const far = Math.hypot(a - x, b - y);
      if (far < least && units.has(n)) [best, least] = [n, far];
    }
    return best;
  };

  const dot = (number) => {
    const b = button("", (event) => {
      const meant = nearest(event, number);
      // Another client may have unpatched it while it was held.
      if (!there().has(meant)) return;
      pick(meant, event.shiftKey);
      if (whyBox) askWhy(meant);
    }, "plan-unit");
    const label = make("b", "", number);
    b.append(label);
    b.ariaLabel = `Unit ${number}`;
    return { e: b, at: [0, 0], spot: [0, 0], shown: null };
  };

  function draw() {
    const units = state.units.filter((u) => u.place);
    const loose = state.units.length - units.length;
    unplaced.hidden = !loose && units.length > 0;
    setText(unplaced, !units.length ? "No unit has a place yet, so there is no plan. Select units and type X, Y and Z."
      : `${loose === 1 ? "1 unit has" : `${loose} units have`} no place, and ${loose === 1 ? "is" : "are"} not in the plan.`);
    box.hidden = !units.length && !hand;
    // While a pointer is down nothing moves away from under it.
    if (!hand) {
      const now = units.map((u) => u.number).join();
      if (now !== numbers) {
        numbers = now;
        laid = "";
        for (const d of dots.values()) d.e.remove();
        dots.clear();
        for (const u of units) dots.set(u.number, dot(u.number));
        box.append(...[...dots.values()].map((d) => d.e));
      }
      const [w, h] = [box.clientWidth, box.clientHeight];
      const key = JSON.stringify([w, h, units.map((u) => [u.place.x, u.place.y])]);
      if (w && h && units.length && key !== laid) {
        laid = key;
        const { at, spot, size } = planSpots(units, w, h);
        box.style.setProperty("--dot", `${size}px`);
        units.forEach((u, i) => {
          const d = dots.get(u.number);
          [d.at, d.spot] = [at[i], spot[i]];
          Object.assign(d.e.style, { left: `${spot[i][0]}px`, top: `${spot[i][1]}px` });
        });
      }
    }
    for (const u of units) {
      const d = dots.get(u.number);
      // A unit without news is the same object as last time.
      if (!d || d.shown === u) continue;
      d.shown = u;
      d.e.style.background = planColour(u);
      d.e.classList.toggle("wheel", (u.levels.colour_wheel_1 ?? 0) > 0 || (u.levels.colour_wheel_2 ?? 0) > 0);
      d.e.setAttribute("aria-pressed", u.selected ? "true" : u.cells.some((c) => c.selected) ? "mixed" : "false");
      d.e.title = `Unit ${u.number}, ${typeLabel(u.type)}, ${Math.round(((u.levels.dimmer ?? 0) / FULL) * 100)}%, ${Number(u.place.z.toFixed(3))} m up`;
    }
  }

  /** Where a pointer is in the plan, in its own pixels, at any zoom. */
  const within = (event) => {
    const r = box.getBoundingClientRect();
    const zoomed = r.width / box.offsetWidth || 1;
    const hold = (v, most) => Math.min(most, Math.max(0, v));
    return [hold((event.clientX - r.left) / zoomed, box.clientWidth), hold((event.clientY - r.top) / zoomed, box.clientHeight)];
  };
  const corners = (a, b) => [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[0], b[0]), Math.max(a[1], b[1])];

  function choose([left, top, right, bottom]) {
    // By the true place. A unit may have been unpatched while the box was drawn.
    const [units, chosen] = [there(), new Set(state.selection)];
    const caught = [...dots].filter(([, { at: [x, y] }]) => x >= left && x <= right && y >= top && y <= bottom)
      .map(([n]) => n).filter((n) => units.has(n) && !chosen.has(n)).sort((a, b) => a - b);
    // The whole unit takes the place of its cells, as with a press.
    if (caught.length) choosing((now) => [...now.filter((s) => !caught.includes(unitOf(s))), ...caught]);
  }

  box.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    // A second finger is no wish to select.
    if (hand && hand.id !== event.pointerId) {
      hand.spoilt = true;
      band.hidden = true;
      return;
    }
    hand?.over.abort();
    const mine = hand = {
      id: event.pointerId, over: new AbortController(), empty: !event.target.closest("button"),
      from: within(event), x: event.clientX, y: event.clientY, far: false, spoilt: false,
    };
    const move = (m) => {
      if (m.pointerId !== mine.id || !mine.empty || mine.spoilt) return;
      mine.far ||= Math.hypot(m.clientX - mine.x, m.clientY - mine.y) >= PLAN_SLOP;
      if (!mine.far) return;
      const [left, top, right, bottom] = corners(mine.from, within(m));
      band.hidden = false;
      Object.assign(band.style, { left: `${left}px`, top: `${top}px`, width: `${right - left}px`, height: `${bottom - top}px` });
    };
    const end = (m) => {
      if (m.type !== "blur" && m.pointerId !== mine.id) return;
      mine.over.abort();
      hand = null;
      band.hidden = true;
      if (m.type === "pointerup" && mine.far && !mine.spoilt && box.isConnected) choose(corners(mine.from, within(m)));
    };
    const { signal } = mine.over;
    addEventListener("pointermove", move, { signal });
    for (const name of ["pointerup", "pointercancel", "blur"]) addEventListener(name, end, { signal });
  });
  // A long press with a finger is not a wish for a menu.
  box.addEventListener("contextmenu", (event) => event.preventDefault());

  return { e, draw };
}

/** A plan of all that is placed, the places of the selected units, and fields that
 *  keep what is typed until it is saved. */
function placesPart(body) {
  const form = make("form", "places");
  const about = make("p", "places-about", "Metres: X to the right, Y upstage, Z up. Angles in degrees. A field takes a number, or FIRST thru LAST over the units in their order.");
  const none = make("p", "none", "Select units to see where they hang.");
  const table = make("table");
  const head = make("tr");
  head.append(...["Unit", ...PLACE_FIELDS.map(([, name]) => name)].map((t) => make("th", "", t)));
  const rows = make("tbody");
  table.append(head, rows);
  const list = make("div", "list");
  list.append(table);
  /** The field follows the state again. */
  const release = (f) => { f.edited = false; f.input.value = f.shown; };
  const fields = PLACE_FIELDS.map(([key, name]) => {
    const label = make("label", "", name);
    // Not a number pad: it has no minus sign, and no letters for thru.
    const input = Object.assign(make("input"), { autocomplete: "off", inputMode: "text", spellcheck: false });
    label.append(input);
    // `edited` from the first key, also while the text is what the field showed.
    const f = { key, label, input, shown: "", edited: false };
    input.addEventListener("input", () => { f.edited = true; });
    // Left empty it changes nothing, so it shows again what there is.
    input.addEventListener("blur", () => { if (!input.value.trim()) release(f); });
    return f;
  });
  const inputs = make("div", "fields");
  inputs.append(...fields.map((f) => f.label));
  const stale = make("div", "stale");
  stale.setAttribute("role", "alert");
  const staleText = make("p");
  const here = button("Use it for the units selected now", () => { bound = chosen(); draw(); });
  const discard = button("Discard what I typed", () => { fields.forEach(release); draw(); });
  const choice = make("div", "row");
  choice.append(here, discard);
  stale.append(staleText, choice);
  const save = make("button", "", "Save");
  form.append(list, inputs, stale, save);
  const plan = planView();
  body.append(plan.e, about, none, form);

  let bound = []; // the units that the fields are for
  let saving = false;

  /** The numbers of the selected units, in the order of the selection. A cell stands for its unit. */
  const chosen = () => [...new Set(state.selection.map(unitOf))];
  const text = (f) => f.input.value.trim().replaceAll(",", ".").replace(/\s+thru\s+/i, " thru ");
  const typed = (f) => f.edited && f.input.value.trim() !== "";
  const unitList = (numbers) => `${numbers.length === 1 ? "unit" : "units"} ${some(numbers)}`;
  const found = (numbers) => {
    const all = new Map(state.units.map((u) => [u.number, u]));
    return numbers.map((n) => all.get(n)).filter(Boolean);
  };
  const number = (v) => String(Number(v.toFixed(3)));
  // What all of them have, or undefined if they differ.
  const common = (units, key) => {
    const all = units.map((u) => u.place?.[key]);
    return all.every((v) => v === all[0]) ? all[0] : undefined;
  };

  /** The first and last number that a field says, or nothing if it is not right. */
  const spread = (words, most) => {
    const parts = words.split(" thru ");
    const right = (t) => /^[+-]?(\d+(\.\d*)?|\.\d+)$/.test(t) && Math.abs(Number(t)) <= most;
    if (parts.length > 2 || !parts.every(right)) return null;
    return [Number(parts[0]), Number(parts.at(-1))];
  };

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (saving) return;
    const units = found(bound);
    // The selection may have changed since the part was drawn.
    if (bound.join() !== chosen().join() || units.length !== bound.length) {
      draw();
      return say("The selection has changed. Nothing was saved.", true);
    }
    const changed = fields.filter(typed);
    if (!units.length || !changed.length) return say("Nothing was changed.", false, "typed");
    const spreads = new Map();
    for (const f of changed) {
      const [, name, most] = PLACE_FIELDS.find(([key]) => key === f.key);
      const two = spread(text(f), most);
      if (!two) return say(`${name}: ${f.input.value.trim()} is not a number from -${most} to ${most}, or FIRST thru LAST.`, true);
      spreads.set(f.key, two);
    }
    // A unit gets a place only with all of X, Y and Z, as nothing is known that they could keep.
    const loose = units.find((u) => !u.place);
    if (loose && !["x", "y", "z"].every((key) => spreads.has(key)))
      return say(`Unit ${loose.number} has no place yet. Type X, Y and Z. Nothing was saved.`, true);
    const last = units.length - 1;
    // As Lumora spreads it: the last one gets exactly what was typed.
    const at = ([a, b], i) => (i > 0 && i === last ? b : a + ((b - a) * i) / Math.max(last, 1));
    const value = (u, i, key) => (spreads.has(key) ? at(spreads.get(key), i) : (u.place ?? NO_PLACE)[key]);
    const lines = [];
    for (const [word, three] of PLACE_COMMANDS) {
      const keys = three.map(([key]) => key);
      if (!keys.some((key) => spreads.has(key))) continue;
      // One line for all, if what was not typed is the same for all of them.
      const words = keys.map((key) => {
        const f = changed.find((q) => q.key === key);
        if (f) return text(f);
        const all = units.map((u) => (u.place ?? NO_PLACE)[key]);
        return all.every((v) => v === all[0]) ? String(all[0]) : null;
      });
      if (!words.includes(null)) lines.push(`${word} ${bound.join(" ")} ${words.join(" ")}`);
      // Otherwise one for each, so that each keeps its own.
      else units.forEach((u, i) => lines.push(`${word} ${u.number} ${keys.map((key) => value(u, i, key)).join(" ")}`));
    }
    const sent = changed.map((f) => [f, f.input.value]);
    saving = save.disabled = true;
    const done = await savePlaces(lines);
    saving = false;
    // After a refusal the text stays. So does what was typed while this was on its way.
    if (!done) return;
    for (const [f, words] of sent) {
      if (f.input.value !== words) continue;
      // What was saved, until the next state says what there is.
      const [a, b] = spreads.get(f.key);
      f.shown = a === b || units.length === 1 ? number(a) : "";
      release(f);
    }
  });

  const fill = filled(rows, ([n, ...values]) => {
    const row = make("tr");
    row.append(make("th", "", n), ...values.map((v) => make("td", "", v)));
    return row;
  });
  function draw() {
    plan.draw();
    const now = chosen();
    // Fields that were typed in stay with the units they were typed for.
    const dirty = fields.some((f) => f.edited);
    if (!dirty) bound = now;
    const units = found(bound);
    const moved = dirty && (bound.join() !== now.join() || units.length !== bound.length);
    none.hidden = units.length > 0 || dirty;
    form.hidden = !units.length && !dirty;
    fill(units.map((u) => [u.number, ...PLACE_FIELDS.map(([key]) => (u.place ? number(u.place[key]) : "none"))]));
    for (const f of fields) {
      const all = common(units, f.key);
      const shown = all === undefined ? "" : number(all);
      // What was typed stays, whatever else is changed.
      if (!f.edited && f.input.value !== shown) f.input.value = shown;
      f.shown = shown;
      const differ = units.some((u) => u.place?.[f.key] !== units[0].place?.[f.key]);
      f.input.placeholder = differ ? "mixed" : "none";
    }
    stale.hidden = !moved;
    here.hidden = !now.length;
    setText(staleText, `What you typed is for ${unitList(bound)}. ${now.length ? `Selected now: ${unitList(now)}.` : "Nothing is selected now."}`);
    save.disabled = moved || saving;
    setText(save, units.length ? `Save for ${units.length === 1 ? `unit ${units[0].number}` : `${units.length} units`}` : "Save");
  }
  return { draw, fit: plan.draw };
}

/** Send the text of a chosen CSV file. Only its name goes with it, never a
 *  path. What is there is only replaced after a yes. */
async function sendCsv(file, target) {
  // As large as the desk reads.
  if (file.size > 1024 * 1024) return say("The file is larger than 1 MiB.", true);
  try {
    const text = await file.text();
    const post = async (replace) => {
      const body = JSON.stringify({ target, file: file.name, text, replace });
      const response = await fetch("colour", { method: "POST", body });
      if (!response.ok) throw new Error(response.status);
      return response.json();
    };
    let result = await post(false);
    if (result.ask) {
      if (!confirm(result.ask)) return say("Nothing was changed.");
      result = await post(true);
    }
    say(result.error || result.reply || "", Boolean(result.error));
  } catch {
    say("The file was not imported. Choose it again.", true);
  }
}

/** A form that opens, with its fields and a button that chooses a file.
 *  `target` says where the file goes, or nothing if something is missing. */
function csvImport(fields, target, missing) {
  const box = make("details", "csv");
  const file = make("input");
  Object.assign(file, { type: "file", accept: ".csv,text/csv", hidden: true });
  let asked = null; // where to, when the file was asked for
  const choose = button("Choose a CSV file", () => {
    asked = JSON.stringify(target());
    if (target()) file.click(); else say(missing, true);
  });
  file.addEventListener("change", async () => {
    const [chosen] = file.files;
    const to = target();
    file.value = ""; // so that the same file can be chosen again
    if (!chosen) return;
    // The form may have changed while the file was chosen.
    if (!to || JSON.stringify(to) !== asked) return say("The form changed, so nothing was sent. Choose the file again.", true);
    await sendCsv(chosen, to);
  });
  const row = make("div", "row");
  row.append(...fields, choose, file);
  box.append(make("summary", "", "Import your own"), row);
  return box;
}

/** The gel books: search, sort and swatches, and for the chosen filter what it
 *  does to the selection, Apply and the fader. Lumora keeps what each user looks
 *  at and chooses, so all of it is shown from the state. Choosing changes no
 *  light. All that comes from the books is set as text. */
function gelsPart(body) {
  const box = make("div", "gels");
  const book = make("select");
  book.ariaLabel = "Gel book";
  book.addEventListener("change", () => { run(`gels book ${book.value}`); book.blur(); });
  const find = field("Search number or name", { type: "search", maxLength: 200 });
  // A newer text takes the place of one that still waits to be sent.
  find.addEventListener("input", () => send([`gels find ${find.value}`], 0, "gels find"));
  const sorts = [["number", "Number"], ["hue", "Hue"], ["name", "Name"]].map(([value, text]) => {
    const b = button(text, () => run(`gels sort ${value}`));
    b.value = value;
    return b;
  });
  const top = make("div", "row");
  top.append(book, find, ...sorts);
  const swatches = make("div", "swatches");
  const chosen = make("p");
  chosen.role = "status";
  const rest = make("p", "about");
  const about = make("p", "about", "Choosing changes no light. Screen colours are a guide: a clear filter in 3200 K light is shown as white.");
  const score = make("p");
  const gain = make("p");
  const why = make("p", "why");
  let line = null; // the command that applies the chosen filter
  const apply = button("Apply", () => { if (line) run(line); });
  const blend = slider("Brightest–Spectral", "gel blend", { min: 0, max: 100, step: 1 }, (n) => [`gel blend ${n}`],
    (n) => (n === 0 ? "Brightest" : n === 100 ? "Spectral" : `${n}%`));
  const act = make("div", "act");
  act.append(apply, blend.e);
  const match = make("div");
  match.append(score, gain, why, act);
  const foot = make("div");
  const into = field("Your own book", { maxLength: 200 });
  const number = field("Number", { maxLength: 20 });
  const called = field("Name, if you like", { maxLength: 200 });
  const bring = csvImport([into, number, called], () => {
    const [b, n] = [into.value.trim(), number.value.trim()];
    return b && n ? { gel: { book: b, number: n, name: called.value.trim() || null } } : null;
  }, "Give a book and a number first.");
  foot.append(rest, chosen, match, about, bring);
  box.append(top, swatches, foot);
  body.append(box);
  const words = (f) => `${f.number} ${f.name}`;
  let books;
  let listed;
  const draw = () => {
    const { gels } = state;
    bring.hidden = Boolean(state.you); // only at the computer
    const text = JSON.stringify(gels.books);
    if (text !== books) {
      books = text;
      book.replaceChildren(...gels.books.map((name) => new Option(name, name)));
    }
    // Not while it is used, or older than what was sent.
    if (settled()) {
      if (document.activeElement !== book) book.value = gels.book ?? "";
      if (document.activeElement !== find) find.value = gels.find;
      for (const b of sorts) b.ariaPressed = b.value === gels.sort;
    }
    const more = gels.found > gels.filters.length;
    rest.hidden = !more;
    setText(rest, more ? `The first ${gels.filters.length} of ${gels.found} filters are shown. Search to find the others.` : "");
    const now = JSON.stringify([gels.book, gels.filters]);
    if (now !== listed) {
      listed = now;
      const all = gels.filters.map((f) => {
        const b = button("", () => run(`gels choose ${f.number}`));
        b.value = f.number;
        b.title = f.colour ? words(f) : `${words(f)}: no curve`;
        const patch = make("i", f.colour ? "" : "unknown");
        if (f.colour) patch.style.background = f.colour;
        b.append(patch, make("b", "", f.number), make("span", "", f.name));
        return b;
      });
      const none = !gels.books.length ? "No gel books. Put them in the folder colour/books beside the show." : "No filter has that number or name.";
      swatches.replaceChildren(...(all.length ? all : [make("p", "none", none)]));
    }
    const { chosen: is } = gels;
    for (const b of swatches.querySelectorAll("button")) b.ariaPressed = is?.book === gels.book && is.number === b.value;
    setText(chosen, is ? `Chosen: ${words(is)}, from ${is.book}` : "No filter is chosen.");
    const m = gels.match;
    match.hidden = !m;
    line = null;
    if (!m) return;
    const reach = m.reached === null ? "" : m.reached ? ". The colour can be reached" : ". The colour cannot be reached by all: they go as near as they can";
    setText(score, `Lowest score ${m.score ?? "N/A"}${m.estimate ? " (estimate)" : ""}. ${m.selected} selected, ${m.estimated} estimated, ${m.skipped} skipped${m.guessed && m.score !== null ? `, ${m.guessed} with flags: score N/A` : ""}${m.saved ? `, ${m.saved} with the saved mix` : ""}${reach}`);
    gain.hidden = !m.gain.length;
    setText(gain, `Would gain from data: ${m.gain.join(", ")}`);
    // A user who may only look, or only play, sees the values.
    const may = !state.you || state.you.role === "change";
    const reason = !may ? "You may not change values, so you cannot apply." : m.why ?? gels.fader_why;
    why.hidden = !reason;
    setText(why, reason ?? "");
    if (may) line = m.apply;
    apply.disabled = !line;
    const off = !may || gels.fader === null;
    blend.input.disabled = off;
    blend.e.classList.toggle("off", off);
    // Not older than what was sent.
    if (settled()) blend.set(gels.fader ?? 50, off ? "" : undefined);
  };
  return { draw };
}

/** What the emitters and inks look like on a screen, only as a mark. */
const EMITTERS = {
  red: "#ff2a1f", green: "#19d84a", blue: "#2b55ff", white: "#f4f6ff", warm_white: "#ffd59a", cool_white: "#dce9ff",
  amber: "#ffae00", lime: "#c3f23c", light_blue: "#2fa8ff", cyan_led: "#00d5e0", blue_green: "#00d9a8", purple: "#8a2be2",
  pink: "#ff6fae", magenta_led: "#e93ae0", yellow_led: "#ffe11f", uv: "#5b21b6", cyan: "#00bcd4", magenta: "#e5309a", yellow: "#ffd600",
};
const PRIMARY = { cyan: "red", magenta: "green", yellow: "blue" };

/** A row for each colour attribute of the selection, with its value as it is
 *  in `attributes`, a fader and a number field. Where a lamp gives red, green
 *  and blue, the row shows that light, and sets the other way round what Lumora
 *  stores as cyan, magenta and yellow. Only a move or an entry sends. */
function rawPart(body) {
  const box = make("div", "raw");
  const none = make("p", "about");
  const list = make("div", "raw-rows");
  const kind = make("select");
  kind.ariaLabel = "Lamp type";
  const emitter = field("Emitter, such as red", { maxLength: 60 });
  const quality = make("select");
  quality.ariaLabel = "How good the data is";
  quality.append(...["measured", "manufacturer", "estimated"].map((q) => new Option(title(q), q)));
  const bring = csvImport([kind, emitter, quality], () => {
    const attribute = emitter.value.trim();
    return kind.value && attribute ? { emitter: { kind: kind.value, attribute, quality: quality.value } } : null;
  }, "Select a lamp and give an emitter first.");
  box.append(none, list, bring);
  let kinds = "";
  let held = ""; // the lamp type, once the form is used
  for (const used of ["click", "input", "change"]) {
    bring.lastElementChild.addEventListener(used, () => { held = kind.value || held; });
  }
  body.append(box);
  let rows = new Map(); // by attribute
  let built = "";
  const rowOf = ({ name, way, light }, snap) => {
    const percentages = !snap;
    const most = percentages ? 100 : 255;
    // The level is what is taken away from the light.
    const turned = way === "light";
    const label = title(turned ? name.replace(/^(cyan|magenta|yellow)/, (ink) => PRIMARY[ink]) : name);
    const full = way === "ink" ? `${label} ink` : way === "both" ? `${label} ink (LED: ${PRIMARY[name.split("_")[0]]} is 100% less this)` : label;
    const stored = (v) => (turned ? most - v : v);
    const line = (v) => (percentages ? `${name} ${Number(stored(v).toFixed(2))}` : `${name} dmx ${Math.round(stored(v))}`);
    const e = make("div", "raw-row");
    const chip = make("i", light ? "" : "unknown");
    if (light) chip.style.background = EMITTERS[light] ?? "";
    const f = slider(full, `raw ${name}`, { min: 0, max: most, step: percentages ? 0.1 : 1 }, (v) => [line(v)],
      (v) => (percentages ? percent(v) : `dmx ${Math.round(v)}`));
    const number = make("input");
    Object.assign(number, { type: "number", min: 0, max: most, step: "any", ariaLabel: `${full}, ${percentages ? "percent" : "DMX"}` });
    const row = { e, f, number, turned, shown: "" };
    let typed = null; // the selection that was there when typing began
    number.addEventListener("input", () => { typed ??= String(state.selection); });
    number.addEventListener("change", () => {
      const of = typed ?? String(state.selection);
      typed = null;
      // Typed for other units, or in a row that has gone.
      if (!number.isConnected || rows.get(name) !== row || of !== String(state.selection)) {
        number.value = row.shown;
        return;
      }
      const v = Number(number.value);
      if (number.value === "" || !(v >= 0 && v <= most)) return say(`Give a number from 0 to ${most}.`, true);
      send([line(v)]);
    });
    number.addEventListener("keydown", (event) => { if (event.key === "Enter") number.blur(); });
    const lack = make("small");
    e.append(chip, f.e, number, lack);
    return Object.assign(row, { lack });
  };
  const draw = () => {
    const { raw } = state;
    bring.hidden = Boolean(state.you); // only at the computer
    // The types of the selected units.
    const numbers = new Set(state.selection.map((s) => String(s).split(".")[0]));
    const types = [...new Set(state.units.filter((u) => numbers.has(String(u.number))).map((u) => u.type))];
    if (JSON.stringify(types) !== kinds) {
      kinds = JSON.stringify(types);
      kind.replaceChildren(...types.map((t) => new Option(typeLabel(t), t)));
      // Nothing is chosen if it is gone, so nothing is sent for another.
      if (held) kind.value = held;
    }
    const found = raw.map((r) => [r, attribute(r.name)]).filter(([, a]) => a);
    const now = JSON.stringify(found.map(([r, a]) => [r.name, r.way, r.light, a.snap]));
    if (now !== built) {
      built = now;
      rows = new Map(found.map(([r, a]) => [r.name, rowOf(r, a.snap)]));
      list.replaceChildren(...[...rows.values()].map((row) => row.e));
    }
    none.hidden = found.length > 0;
    setText(none, state.selection.length ? "The selected lamps have no colour attributes." : "Select units first.");
    // A user who may only look, or only play, sees the values.
    const may = !state.you || state.you.role === "change";
    for (const [r, a] of found) {
      const row = rows.get(r.name);
      const lacking = r.have < r.of;
      row.e.classList.toggle("lack", lacking);
      setText(row.lack, lacking ? `${r.of - r.have} of ${r.of} lamps lack it` : "");
      const level = a.snap ? a.value >> 8 : (a.value / FULL) * 100;
      const value = row.turned ? (a.snap ? 255 : 100) - level : level;
      row.f.input.disabled = row.number.disabled = !may;
      row.f.e.classList.toggle("held", a.programmer);
      // Not older than what was sent.
      if (!settled()) continue;
      row.f.set(value, a.mixed ? "mixed" : undefined);
      row.shown = a.mixed ? "" : String(Number(value.toFixed(a.snap ? 0 : 1)));
      if (document.activeElement === row.number) continue;
      row.number.value = row.shown;
      row.number.placeholder = a.mixed ? "mixed" : "";
    }
  };
  return { draw };
}

const LIGHT = "Lights and values";
const CUES = "Cues";
const WAY = "Find your way";

/** The sound input, where Lumora hears it itself. `draw` shows the one that is
 *  chosen, and in `note` what is wrong with it or whether sound is heard. */
function soundInput() {
  const input = make("select");
  input.ariaLabel = "Sound input";
  input.addEventListener("change", () => {
    // Each option is the input that it shows, and "" is none.
    ask(`sound input ${input.value || "off"}`);
    input.blur();
  });
  const note = make("p");
  note.role = "status";
  let listed;
  const draw = (more = "") => {
    const { sound } = state;
    // Not while it is open, or older than what was sent.
    if (document.activeElement !== input && settled()) {
      const text = JSON.stringify(sound.inputs.map((i) => [i.name, i.missing]));
      if (text !== listed) {
        listed = text;
        input.replaceChildren(new Option("No sound input", ""), ...sound.inputs.map((i) =>
          new Option(i.missing ? `${i.name} (missing)` : i.name, i.name)));
      }
      if (input.value !== (sound.input ?? "")) input.value = sound.input ?? "";
    }
    const chosen = sound.inputs.find((i) => i.name === sound.input);
    const wrong = sound.problem
      ?? (chosen?.missing ? `${chosen.name} is missing.` : chosen?.problem ? `${chosen.name}: ${chosen.problem}` : null);
    const is = sound.input === null
      ? (sound.inputs.length ? "" : "No sound inputs. Connect one.")
      : `${sound.heard ? "Sound is heard" : "No sound is heard"} from ${sound.input}.`;
    // What Lumora says is wrong has no full stop of its own.
    const first = wrong && !wrong.endsWith(".") ? `${wrong}.` : wrong ?? is;
    setText(note, [first, more].filter(Boolean).join(" "));
    note.classList.toggle("error", Boolean(wrong));
    note.hidden = !note.textContent;
  };
  return { input, note, draw };
}

/** "Follow the music" where Lumora hears the sound itself. The show keeps which
 *  variable follows, so all of it is shown from the state. */
function deskMusic(chosen) {
  const e = make("div", "sound-desk");
  const input = soundInput();
  let target = null; // the variable that a change of the band or gain is for
  const send = (number) => ask(`sound follow ${number} ${band.value} ${range.value}`);
  const follow = button("Follow the music", () => send(chosen()));
  const stop = button("Stop following", () => ask("sound follow off"));
  const band = make("select");
  band.ariaLabel = "Which sound to follow";
  band.append(new Option("All sound", "all"), new Option("Low sound", "low"), new Option("High sound", "high"));
  band.addEventListener("change", () => { if (target !== null) send(target); band.blur(); });
  const gain = make("label", "fader slide");
  const range = Object.assign(make("input"), { type: "range", min: 0, max: 40, step: 1, value: 12 });
  const out = make("output", "", "+12 dB");
  gain.append(make("span", "", "Gain"), range, out);
  let dragged = false;
  range.addEventListener("pointerdown", () => { dragged = true; });
  for (const type of ["pointerup", "pointercancel", "blur"]) range.addEventListener(type, () => { dragged = false; });
  range.addEventListener("input", () => setText(out, `+${range.value} dB`));
  range.addEventListener("change", () => { dragged = false; if (target !== null) send(target); });
  const row = make("div", "row sound-row");
  row.append(follow, stop, band);
  e.append(input.input, row, gain, input.note);
  const draw = () => {
    const followed = state.sound.follow;
    const picked = chosen();
    const one = state.variables.find((v) => v.number === followed?.variable);
    // What is chosen for another variable stays until it is followed.
    const its = followed !== null && (picked === null || picked === followed.variable);
    target = its ? followed.variable : null;
    if (its && settled()) {
      if (document.activeElement !== band) band.value = followed.band;
      if (!dragged) {
        range.value = followed.gain;
        setText(out, `+${followed.gain} dB`);
      }
    }
    // One that is calculated cannot be set. The buttons stay where they are.
    const fixed = state.variables.some((v) => v.number === picked && v.calculated);
    follow.disabled = picked === null || picked === followed?.variable || fixed;
    stop.disabled = followed === null;
    input.draw(followed === null ? ""
      : `${one?.name ?? `Variable ${followed.variable}`} follows the music${state.sound.input === null ? " once an input is chosen" : ""}.`);
  };
  return { e, draw };
}

/** What "Follow the music" needs, for the chosen variable and the one that is
 *  followed. Where Lumora hears the sound itself, it is `deskMusic`. Else `frame`
 *  shows what music.js does, which is the same in every copy. */
function musicControls(chosen) {
  const e = make("div", "music");
  const desk = deskMusic(chosen);
  const follow = button("Follow the music", () => music.start(chosen()));
  const stop = button("Stop following", () => music.stop());
  const band = make("select");
  band.ariaLabel = "Which sound to follow";
  band.append(new Option("All sound", "all"), new Option("Low sound", "low"), new Option("High sound", "high"));
  band.addEventListener("change", () => music.choose(band.value));
  const gain = make("label", "fader slide");
  const range = Object.assign(make("input"), { type: "range", min: 0, max: 40, step: 1 });
  const out = make("output");
  gain.append(make("span", "", "Gain"), range, out);
  range.addEventListener("input", () => { music.gain = Number(range.value); });
  const level = make("div", "level");
  level.role = "meter";
  level.ariaLabel = "Level of the sound";
  Object.assign(level, { ariaValueMin: 0, ariaValueMax: 100 });
  const bar = make("i");
  level.append(bar);
  const row = make("div", "row");
  row.append(follow, stop, band);
  const note = make("p");
  note.role = "status";
  e.append(row, gain, level, note, desk.e);
  const frame = () => {
    desk.e.hidden = !state.sound.own;
    if (state.sound.own) {
      row.hidden = gain.hidden = level.hidden = note.hidden = true;
      e.hidden = false;
      return desk.draw();
    }
    const followed = music.number();
    const picked = chosen();
    const open = picked !== null || followed !== null;
    row.hidden = gain.hidden = !open;
    // One that is calculated cannot be set.
    const fixed = state.variables.some((v) => v.number === picked && v.calculated);
    follow.hidden = picked === null || picked === followed || fixed;
    stop.hidden = followed === null;
    level.hidden = !music.listening();
    if (band.value !== music.band) band.value = music.band;
    if (Number(range.value) !== music.gain) range.value = music.gain;
    setText(out, `+${music.gain} dB`);
    const now = Math.round(music.level());
    bar.style.width = `${now}%`;
    level.ariaValueNow = now;
    setText(note, music.note || (music.listening() ? `${music.name()} follows the music.` : ""));
    note.classList.toggle("error", music.error);
    note.hidden = !note.textContent;
    e.hidden = !open && note.hidden;
  };
  return { e, frame };
}

/** A fader for each variable. Press a name to remove that variable. */
function variables(body) {
  const box = make("div", "racked");
  const rack = make("div", "faders rack");
  const faders = new Map(); // by number
  let chosen = null;

  const about = make("span");
  const remove = button("Delete", async () => {
    const gone = chosen;
    chosen = null;
    draw();
    // While it is there, so that it can be set to 0.
    if (music.number() === gone) await music.stop();
    // Lumora refuses it for the one that it follows the sound into.
    if (state.sound.own && state.sound.follow?.variable === gone) ask("sound follow off");
    ask(`variable ${gone} off`);
  });
  const picked = make("div", "row picked");
  picked.append(about, remove);

  const form = make("form", "row");
  const fresh = field("Name of a variable", { maxLength: 60 });
  form.append(fresh, make("button", "", "New variable"));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = fresh.value.trim().replace(/\s+/g, " ");
    if (!text) return say("Give the variable a name first.", true);
    // Lumora says if the name is taken. No variable that is there is changed.
    ask(`variable ${text} new`);
    fresh.value = "";
  });
  const sound = musicControls(() => chosen);
  box.append(rack, picked, sound.e, form);
  body.append(box);

  const faderOf = (number) => {
    const f = upright("", `variable ${number}`, 100, (v) => v, percent, 1, 0, (level, gesture) => sendLevel(number, level, gesture));
    f.name = button("", () => { chosen = chosen === number ? null : number; draw(); }, "choose");
    f.e.querySelector("b").replaceWith(f.name);
    return f;
  };
  function draw() {
    const all = state.variables;
    for (const [number, f] of faders) {
      if (all.some((v) => v.number === number)) continue;
      f.e.remove();
      faders.delete(number);
    }
    all.forEach((v, i) => {
      if (!faders.has(v.number)) {
        const f = faderOf(v.number);
        faders.set(v.number, f);
        // Those that are there do not move, as one may be under a finger.
        rack.insertBefore(f.e, rack.children[i] ?? null);
      }
      const f = faders.get(v.number);
      setText(f.name, v.name);
      f.name.ariaPressed = v.number === chosen;
      f.e.querySelector(".track").ariaLabel = v.name;
      // Not an older level than the one that was sent last. It is null if the
      // engine played before Lumora was started, and does not say what it has.
      const fixed = v.calculated ? `${v.name} is calculated as ${v.calculated}.` : "";
      if (settled()) f.set(v.level ?? 0, { text: v.level === null ? "–" : undefined, held: v.level !== null && v.level !== 100, fixed });
    });
    const one = all.find((v) => v.number === chosen);
    if (!one) chosen = null;
    remove.hidden = !one;
    setText(about, one ? (one.calculated ? `${one.name} = ${one.calculated}` : one.name) : all.length ? "Press a name to remove the variable or follow the music." : "No variables yet.");
    sound.frame();
  }
  return { draw, frame: sound.frame };
}

/** The MIDI clock. Where Lumora reads MIDI itself, it is a choice among its
 *  inputs. Else it is "MIDI clock" of the browser and its input, and `frame` shows
 *  what midi.js does, which is the same in every copy. */
function clockControls() {
  const e = make("div", "clock");
  const on = button("MIDI clock", () => midiClock.start());
  const off = button("Stop MIDI clock", () => midiClock.stop());
  const input = make("select");
  input.ariaLabel = "MIDI input";
  input.addEventListener("change", () => { midiClock.choose(input.value); input.blur(); });
  const own = make("select");
  own.ariaLabel = "MIDI clock";
  own.addEventListener("change", () => {
    // Each option is the input that it shows, and "" is none.
    const name = own.value;
    if (name === "") ask("midi clock off");
    else if (canClock(name)) ask(`midi clock ${name}`);
    own.blur();
  });
  const row = make("div", "row");
  row.append(on, off, input, own);
  const note = make("p");
  note.role = "status";
  e.append(row, note);
  let listed;
  const drawOwn = () => {
    const { midi } = state;
    // Not while it is open, or older than what was sent.
    if (document.activeElement !== own && settled()) {
      const text = JSON.stringify(midi.inputs.map((i) => [i.name, i.missing]));
      if (text !== listed) {
        listed = text;
        own.replaceChildren(new Option("No MIDI clock", ""), ...midi.inputs.map((i) => {
          const option = new Option(i.missing ? `${i.name} (missing)` : i.name, i.name);
          if (!canClock(i.name)) {
            option.disabled = true;
            option.text += " (a name ending in on or off cannot give the clock)";
          }
          return option;
        }));
      }
      if (own.value !== (midi.clock ?? "")) own.value = midi.clock ?? "";
    }
    const chosen = midi.inputs.find((i) => i.name === midi.clock);
    const wrong = midi.problem ?? (chosen?.missing ? `${chosen.name} is missing.` : chosen?.problem);
    setText(note, wrong ?? (midi.clock === null ? "" : `Speed masters that are set to MIDI follow ${midi.clock}.`));
    note.classList.toggle("error", Boolean(wrong));
  };
  const drawBrowser = () => {
    on.hidden = midiClock.on();
    off.hidden = !midiClock.on();
    const all = midiClock.inputs();
    input.hidden = !all.length;
    const text = JSON.stringify(all.map((i) => [i.id, i.name]));
    if (text !== listed) {
      listed = text;
      input.replaceChildren(new Option("Choose the input", ""), ...all.map((i) => new Option(i.name ?? i.id, i.id)));
      input.options[0].disabled = true;
    }
    if (input.value !== midiClock.chosen()) input.value = midiClock.chosen();
    setText(note, midiClock.words());
    note.classList.toggle("error", midiClock.error);
  };
  const frame = () => {
    own.hidden = !state.midi.own;
    if (state.midi.own) {
      on.hidden = off.hidden = input.hidden = true;
      drawOwn();
    } else drawBrowser();
    note.hidden = !note.textContent;
  };
  frame();
  return { e, frame };
}

/** "Beat of the sound", with "Half" and "Double". Where Lumora hears the sound
 *  itself, it is a choice of input, and `half`, `normal` or `double` of which one
 *  is on. Else `frame` shows what music.js does, which is the same in every copy. */
function soundControls() {
  const e = make("div", "music");
  const on = button("Beat of the sound", () => soundBeat.start());
  const off = button("Stop beat of the sound", () => soundBeat.stop());
  const half = button("Half", () => soundBeat.correct(0.5));
  half.title = "Half the tempo, when it hears it twice as fast as it is";
  const double = button("Double", () => soundBeat.correct(2));
  double.title = "Twice the tempo, when it hears it half as fast as it is";
  const row = make("div", "row");
  row.append(on, off, half, double);
  const note = make("p");
  note.role = "status";
  const input = soundInput();
  const steps = [["half", "Half"], ["normal", "Normal"], ["double", "Double"]].map(([value, text]) => {
    const step = button(text, () => ask(`sound beat ${value}`), "sound-step");
    step.value = value;
    return step;
  });
  steps[0].title = half.title;
  steps[1].title = "The tempo as it is heard";
  steps[2].title = double.title;
  const own = make("div", "row sound-row");
  own.append(input.input, ...steps);
  e.append(row, note, own, input.note);
  const drawOwn = () => {
    const { sound, speed_masters: all } = state;
    if (settled()) for (const step of steps) step.ariaPressed = step.value === sound.beat;
    for (const step of steps) step.disabled = sound.input === null;
    input.draw(sound.input === null || all.some((m) => m.source === "sound") ? "" : "No speed master has Sound as its source.");
  };
  const frame = () => {
    own.hidden = !state.sound.own;
    if (state.sound.own) {
      row.hidden = note.hidden = true;
      return drawOwn();
    }
    row.hidden = false;
    input.note.hidden = true;
    on.hidden = soundBeat.on();
    off.hidden = half.hidden = double.hidden = !soundBeat.on();
    half.disabled = soundBeat.factor() <= 0.5;
    double.disabled = soundBeat.factor() >= 2;
    setText(note, soundBeat.words());
    note.classList.toggle("error", soundBeat.error);
    note.hidden = !note.textContent;
  };
  frame();
  return { e, frame };
}

/** A row for each speed master, or for those that are chosen. */
function speedMasters(body, o) {
  const box = make("div", "speeds");
  body.append(box);
  const clock = clockControls();
  const sound = soundControls();
  box.append(clock.e, sound.e);
  const rows = Array.from({ length: 10 }, (_, i) => {
    const n = i + 1;
    const set = (what) => `speedmaster ${n} ${what}`;
    const e = make("div", "speed");
    e.setAttribute("role", "group");
    e.setAttribute("aria-label", `Speed master ${n}`);
    const name = make("span", "name");
    const light = make("i", "light");
    const lost = make("span", "lost", "Lost");
    const bpm = field(`Tempo of speed master ${n}`, { inputMode: "decimal", placeholder: "BPM" });
    bpm.addEventListener("change", () => { if (bpm.value.trim()) run(set(bpm.value.trim())); });
    bpm.addEventListener("keydown", (event) => { if (event.key === "Enter") bpm.blur(); });
    const tap = beatButton("Tap", set("tap"));
    const one = beatButton("One", set("one"));
    one.title = "Press on the first beat of the bar";
    const source = make("select");
    source.setAttribute("aria-label", `Source of speed master ${n}`);
    for (const [value, text] of [["hand", "Hand"], ["midi", "MIDI"], ["link", "Link"], ["sound", "Sound"]]) source.add(new Option(text, value));
    source.addEventListener("change", () => { run(set(`sync ${source.value}`)); source.blur(); });
    // On a line of their own where the part is narrow.
    const keys = make("div", "keys");
    keys.append(tap, one, source);
    e.append(make("b", "", n), name, light, bpm, keys, lost);
    box.append(e);
    return { n, e, name, light, lost, bpm, tap, source };
  });
  return {
    draw() {
      const chosen = rows.filter((r) => o.own?.[`master${r.n}`]);
      for (const row of rows) {
        row.e.hidden = chosen.length > 0 && !chosen.includes(row);
        const m = state.speed_masters[row.n - 1];
        setText(row.name, m.name ?? "");
        row.lost.hidden = !m.lost;
        const followed = m.source !== "hand";
        row.bpm.disabled = row.tap.disabled = followed;
        // Not what is being typed or chosen, or older than what was sent.
        if (followed || (document.activeElement !== row.bpm && settled())) row.bpm.value = Number(m.tempo.toFixed(2));
        if (document.activeElement !== row.source && settled()) row.source.value = m.source;
      }
    },
    // Between two states the beats go on by themselves.
    frame(now) {
      clock.frame();
      sound.frame();
      for (const row of rows) {
        const m = state.speed_masters[row.n - 1];
        const at = m.beat + (state.paused ? 0 : ((now - heard) / 60000) * m.tempo);
        row.light.classList.toggle("on", at - Math.floor(at) < 0.25);
      }
    },
  };
}

/** What a Fader part is for, as it is now. `what` is what was chosen: `list` or
 *  `master` by id, `master: "grand"` for the one over all, or `variable` by number.
 *  Nothing if it is gone. */
function faderThing({ list, master, variable }) {
  if (list !== undefined) {
    const l = state.lists.find((q) => q.id === list);
    return l && {
      name: listName(l), key: `level ${list}`, level: l.level, held: l.level < 100,
      lines: (v) => [`level ${v} ${l.number}`],
    };
  }
  if (variable !== undefined) {
    const v = state.variables.find((q) => q.number === variable);
    return v && {
      name: v.name, key: `variable ${variable}`, level: v.level ?? 0, held: v.level !== null && v.level !== 100,
      text: v.level === null ? "–" : undefined,
      fixed: v.calculated ? `${v.name} is calculated as ${v.calculated}.` : "",
      lines: (level) => level,
      deliver: (level, gesture) => sendLevel(variable, level, gesture),
    };
  }
  if (master === "grand") {
    return { name: "Master", key: "master grand", level: state.master, held: state.master < 100, lines: (v) => [`master ${v}`] };
  }
  const m = state.masters.find((q) => q.id === master);
  return m && {
    name: m.name, key: `master ${master}`, level: m.level, held: m.level !== 100, least: m.least, most: m.most,
    lines: (v) => [`master ${m.number} ${v}`],
  };
}

function oneFader(body, o) {
  let f = null;
  let range = null; // what a master does can change, and with it how far it goes
  return {
    draw() {
      const { name, key, level, held, text, fixed, least = 0, most = 100 } = faderThing(o.own.what);
      const fresh = range !== `${least} ${most}`;
      if (fresh) {
        range = `${least} ${most}`;
        // Asked again at each move, as numbers can change under the hand.
        const now = () => faderThing(o.own.what);
        f = upright(name, key, most, (v) => now()?.lines(v), percent, 1, least, (lines, gesture, sendKey) => {
          if (lines !== undefined) (now().deliver ?? send)(lines, gesture, sendKey);
        });
        body.replaceChildren(f.e);
      }
      setText(f.e.querySelector("b"), name);
      f.e.querySelector(".track").ariaLabel = name;
      // As in Variables, not an older level than the one that was sent last.
      if (fresh || o.own.what.variable === undefined || settled()) f.set(level, { held, text, fixed });
    },
  };
}

// -- users ----------------------------------------------------------------------

const USERS_EVERY = 3000; // ms between asking for all users, at the computer
const FAMILIES = ["dimmer", "position", "colour", "beam"]; // of attributes
// The user who is being added, and then their key, until Done. Only here in
// memory, so that the link is not lost when the canvas is built anew.
let newUser = null; // { name, key }, the key null until it has come

/** Who is there, and a programmer for them. At the computer, which has no key,
 *  also all users, to add and remove them. */
function usersPart(body) {
  const manage = !userKey;
  const box = make("div", "users-part");
  const top = make("label", "users-give");
  const which = make("select");
  which.ariaLabel = "Programmer to give";
  top.append(make("span", "", "Programmer to give"), which);
  const fillWhich = filled(which, ([value, text]) => new Option(text, value));
  let picked = null; // its number, "" when the one that was picked is gone
  which.addEventListener("change", () => { picked = which.value; which.blur(); });
  const scroll = make("div", "users-scroll");
  const rows = make("ul", "users-list");
  const none = make("p", "users-note");
  scroll.append(rows, none);
  const foot = make("div", "users-foot");
  // What somebody else has, in a place of its own, so that it moves no user.
  const heldBox = make("div", "users-held");
  const heldRows = make("ul", "users-list");
  heldBox.append(make("h3", "", "Others have"), heldRows);
  heldBox.hidden = true;
  // The limits of one user are chosen here, in place of the lists.
  const editor = make("form", "users-limits");
  editor.hidden = true;
  box.append(top, scroll, heldBox, editor, foot);
  body.append(box);

  // What can be in a limit, as the show has it now.
  const choices = () => [
    ["units", "Groups", state.groups.map((g) => [g.id, g.number, `${g.number} ${g.name}`])],
    ["attributes", "Attributes", FAMILIES.map((f) => [f, f, title(f)])],
    ["lists", "Cue lists", state.lists.map((l) => [l.id, l.number, `${l.number} ${listName(l)}`])],
  ];
  const limitsOf = (called) => state.limits?.find((l) => l.name === called);
  const limitText = (called) => !state.limits ? "Limits unknown: the users cannot be read" : choices().map(([part, label, all]) => {
    const limit = limitsOf(called)?.[part];
    if (!limit) return `${label}: all`;
    const here = all.filter(([id]) => limit.includes(id)).map(([,, text]) => text);
    const gone = limit.length - here.length;
    return `${label}: ${here.join(", ") || "nothing"}${gone ? ` (${gone} not in this show)` : ""}`;
  }).join(". ");

  let editing = null; // the user and what was shown when Limit was pressed
  const closeLimits = () => {
    editing = null;
    editor.hidden = true;
    editor.replaceChildren();
    scroll.hidden = false;
    heldBox.hidden = !heldRows.children.length;
  };
  const openLimits = (called) => {
    const shown = choices();
    const parts = shown.map(([part, label, all]) => {
      const limit = limitsOf(called)?.[part] ?? null;
      const set = make("fieldset");
      const tick = (text, on) => {
        const line = make("label");
        const input = Object.assign(make("input"), { type: "checkbox", checked: on });
        line.append(input, make("span", "", text));
        set.append(line);
        return input;
      };
      set.append(make("legend", "", label));
      const gone = limit?.filter((id) => !all.some(([other]) => other === id)).length;
      const note = make("p", "users-note", `${gone} in this limit ${gone === 1 ? "is" : "are"} not in this show. Saving a change to ${label.toLowerCase()} drops ${gone === 1 ? "it" : "them"}.`);
      if (gone) set.append(note);
      const every = tick("All", !limit);
      const boxes = all.map(([id, number, text]) => [number, tick(text, !limit || limit.includes(id))]);
      every.addEventListener("change", () => boxes.forEach(([, b]) => { b.checked = every.checked; }));
      for (const [, b] of boxes) b.addEventListener("change", () => { every.checked &&= b.checked; });
      // What was there, to send only what is changed here.
      const items = () => (every.checked ? "all" : boxes.filter(([, b]) => b.checked).map(([n]) => n).join(", "));
      return { part, label, set, note, items, was: items() };
    });
    const save = make("button", "", "Save limits");
    const outcome = make("p", "users-note");
    outcome.setAttribute("role", "status");
    editing = { name: called, parts, shown: JSON.stringify(shown), save, outcome };
    const answers = make("div", "row");
    answers.append(save, button("Close", closeLimits));
    editor.replaceChildren(make("h3", "", `Limits of ${called}`), ...parts.map((p) => p.set), outcome, answers);
    keep();
    editor.hidden = false;
    scroll.hidden = heldBox.hidden = true;
  };
  editor.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (!editing || editing.save.disabled) return;
    const opened = editing;
    const { name, parts, shown, save, outcome } = opened;
    if (JSON.stringify(choices()) !== shown) {
      openLimits(name);
      return say("The groups or cue lists have changed. Choose again.", true);
    }
    const changed = parts.filter((p) => p.items() !== p.was);
    const none = changed.find((p) => !p.items());
    if (none) return say(`A limit cannot be to nothing. Tick at least one of ${none.label.toLowerCase()}, or All.`, true);
    // In quotes, as a name can have the words of a command in it, unless
    // another user is called just that.
    const quoted = `"${name}"`;
    const said = all?.some((u) => u.name.toLowerCase() === quoted.toLowerCase()) ? name : quoted;
    // One command for each, so some can be saved and others not. The choices
    // stay until all are.
    save.disabled = true;
    setText(outcome, "");
    const saved = [];
    let failed = "";
    for (const p of changed) {
      const items = p.items();
      try {
        const result = await order(`user ${said} ${p.part} ${items}`);
        if (result.error) failed = result.error;
        else {
          tell(result.reply);
          saved.push(p.label);
          p.was = items;
          p.note.remove();
        }
      } catch {
        failed = "Lumora is not answering.";
      }
      if (failed) break;
    }
    save.disabled = false;
    if (!failed) {
      if (editing === opened) closeLimits();
      return;
    }
    const rest = changed.slice(saved.length).map((p) => p.label);
    const text = `${saved.length ? `Saved: ${saved.join(", ")}.` : "Nothing was saved."} Not saved: ${rest.join(", ")}. ${failed}`;
    setText(outcome, text);
    say(text, true);
  });

  // Like the rows of users, those of what is held do not move under the pointer.
  const heldMade = new Map();
  const drawHeld = () => {
    const keys = new Set();
    for (const { called, by, open } of state.locks) {
      const key = JSON.stringify([called, by, open]);
      keys.add(key);
      let entry = heldMade.get(key);
      if (!entry) {
        const e = make("li", "users-row");
        const who = make("div", "users-who");
        who.append(make("b", "", called), make("small", "", `${by} has it`));
        e.append(who);
        entry = { e };
        if (manage) {
          entry.open = button("Open", async (event) => {
            if (event.detail > 1) return;
            try {
              const result = await order(open);
              if (result.error) say(result.error, true);
              else tell(result.reply);
            } catch {
              notSent();
            }
          });
          entry.open.ariaLabel = `Open ${called}, which ${by} has`;
          e.append(entry.open);
        }
        heldRows.append(e);
        heldMade.set(key, entry);
      }
      if (entry.open) entry.open.disabled = false;
    }
    const still = heldRows.matches(":hover") || heldRows.contains(document.activeElement);
    for (const [key, entry] of heldMade) {
      if (keys.has(key)) continue;
      if (!still) {
        entry.e.remove();
        heldMade.delete(key);
      } else if (entry.open) entry.open.disabled = true;
    }
    heldBox.hidden = Boolean(editing) || !heldRows.children.length;
  };

  let all = null; // at the computer, all users, from the reply to `users`
  let problem = "";
  let asking = false;
  let askedAt = -Infinity;
  const order = async (line) => {
    const response = await fetch("command", { method: "POST", body: JSON.stringify({ lines: [line] }) });
    return response.json();
  };
  const notSent = () => say("Not sent. Lumora is not answering.", true);
  // The state only has those who are there. The reply to `users` has no keys.
  const lookUp = async () => {
    asking = true;
    askedAt = performance.now();
    try {
      const result = await order("users");
      problem = result.error ?? "";
      if (!result.error) {
        all = result.reply.split("\n").flatMap((line) => {
          // The limits can follow.
          const found = /^(.*?): may (look|play|change)(?=$|; (?:units|attributes|lists): )/.exec(line);
          return found ? [{ name: found[1], role: found[2] }] : [];
        });
      }
    } catch {
      // The page says by itself that there is no contact.
    }
    asking = false;
    if (box.isConnected) draw();
  };

  // A removal is asked about away from the rows, so that they stay where they are.
  const confirm = make("div", "users-confirm");
  const question = make("p");
  let removing = null; // as it was shown when Remove was pressed
  const keep = () => { removing = null; confirm.hidden = true; };
  const yes = button("", async (event) => {
    // The second click of a double click on Remove is not a yes.
    if (event.detail > 1 || !removing) return;
    const { name } = removing;
    keep();
    try {
      const result = await order(`user remove ${name}`);
      if (result.error) say(result.error, true);
      else {
        tell(result.reply);
        if (newUser?.name === name) done();
      }
    } catch {
      notSent();
    }
    askedAt = -Infinity;
  });
  const answers = make("div", "row");
  answers.append(yes, button("Keep", keep));
  confirm.append(question, answers);
  confirm.hidden = true;

  // The link of a new user, which has their key.
  const fresh = make("div", "users-fresh");
  fresh.hidden = true;
  let told = null; // the new user whose link is in it
  const clear = () => {
    for (const input of fresh.querySelectorAll("input")) input.value = "";
    fresh.replaceChildren();
    fresh.hidden = true;
    told = null;
  };
  const done = () => {
    newUser = null;
    clear();
  };
  const tellLink = () => {
    const { name, key } = newUser;
    const link = `http://${state.network ?? "ADDRESS:PORT"}/#key=${key}`;
    const input = Object.assign(make("input"), { value: link, readOnly: true, ariaLabel: "Link of the new user", spellcheck: false, autocomplete: "off" });
    input.addEventListener("focus", () => input.select());
    const copy = button("Copy", async () => {
      try {
        await navigator.clipboard.writeText(input.value);
        setText(copy, "Copied");
      } catch {
        input.focus(); // It is selected now, to be copied by hand.
      }
    });
    const answers = make("div", "row");
    answers.append(copy, button("Done", done));
    const how = state.network ? "" : " Put the address and port of --network in place of ADDRESS:PORT.";
    fresh.replaceChildren(make("h3", "", `Link for ${name}`), make("p", "", `It is shown only now. Whoever has it can come in as them.${how}`), input, answers);
    told = newUser;
    fresh.hidden = false;
    fresh.scrollIntoView({ block: "nearest" });
  };

  const form = make("form", "users-form");
  const name = field("Name of a new user", { maxLength: 64, spellcheck: false });
  const role = rightOf("What the new user may do", "look");
  const add = make("button", "", "Add user");
  form.append(name, role, add);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const called = name.value.trim();
    if (!called) return say("Give the user a name first.", true);
    if (newUser) return say(newUser.key ? `Take the link for ${newUser.name} first, then press Done.` : `${newUser.name} is being added.`, true);
    const adding = { name: called, key: null };
    newUser = adding;
    add.disabled = true;
    try {
      // The reply has the key, so it is not said.
      const result = await order(`user add ${called} ${role.value}`);
      if (result.error || !result.key) say(result.error || "No key came.", true);
      else {
        if (name.value.trim() === called) name.value = "";
        adding.key = result.key;
        tell(`${called} is added.`);
      }
    } catch {
      notSent();
    }
    // The part may have been built anew by now; that one shows the link.
    if (!adding.key) newUser = null;
    askedAt = -Infinity;
    if (box.isConnected) draw();
  });
  const network = make("p", "users-note", "Lumora is not on a network, so nobody can come in. Start it with --ui PORT --network ADDRESS, where ADDRESS is that of this computer on the network.");
  if (manage) foot.append(confirm, fresh, form, network);

  // A row for each name. New ones come last, and one who is gone stays while
  // the pointer or the focus is on the list, so that no row moves under them.
  const made = new Map();
  const rowOf = (called) => {
    if (made.has(called)) return made.get(called);
    const e = make("li", "users-row");
    const who = make("div", "users-who");
    const about = make("small");
    const limits = make("span", "users-may");
    who.append(make("b", "", called), about, limits);
    const entry = { e, about, limits, role: null };
    entry.give = button("Give", () => {
      if (!which.value) return say("Choose the programmer to give first.", true);
      ask(`programmer give ${which.value} ${called}`);
    });
    entry.give.ariaLabel = `Give the programmer to ${called}`;
    entry.remove = button("Remove", () => {
      removing = { name: called, role: entry.role };
      question.textContent = `Remove ${called}? Their link stops working.`;
      yes.textContent = `Remove ${called}`;
      confirm.hidden = false;
      confirm.scrollIntoView({ block: "nearest" });
    });
    entry.remove.ariaLabel = `Remove ${called}`;
    entry.limit = button("Limit", () => openLimits(called));
    entry.limit.ariaLabel = `Limit what ${called} may use`;
    e.append(who, entry.give, entry.limit, entry.remove);
    rows.append(e);
    made.set(called, entry);
    return entry;
  };

  function draw() {
    if (manage && !asking && performance.now() - askedAt > USERS_EVERY) lookUp();
    const gives = manage || state.you?.role === "change";
    top.hidden = !gives;
    if (gives && document.activeElement !== which) {
      const numbers = state.programmers.map((p) => String(p.number));
      picked ??= String(state.programmers.find((p) => p.chosen)?.number ?? "") || null;
      if (picked && !numbers.includes(picked)) picked = "";
      fillWhich([["", "Choose"], ...state.programmers.map((p) => [String(p.number), `${p.number} ${p.name ?? ""}`.trim()])]);
      which.value = picked ?? "";
    }
    const there = new Map(state.users.map((u) => [u.name, u]));
    const listed = manage ? all ?? [] : state.users;
    const names = new Set(listed.map((u) => u.name));
    for (const { name: called, role: may } of listed) {
      const entry = rowOf(called);
      const here = there.get(called);
      const own = state.you?.name === called;
      entry.role = may;
      const where = !here ? "not here" : here.programmer === null ? "here" : `here, programmer ${here.programmer}`;
      setText(entry.about, `${own ? "you, " : ""}may ${may}, ${where}`);
      entry.give.hidden = !gives;
      entry.give.classList.toggle("users-own", own);
      entry.give.disabled = false;
      entry.remove.hidden = entry.limit.hidden = !manage;
      entry.remove.disabled = false;
      entry.limit.disabled = !state.limits;
      // A user is told only their own limits.
      setText(entry.limits, manage || own ? `${own ? "You may use. " : ""}${limitText(called)}` : "");
    }
    const held = rows.matches(":hover") || rows.contains(document.activeElement);
    for (const [called, entry] of made) {
      if (names.has(called)) continue;
      if (held) {
        setText(entry.about, manage ? "removed" : "not here");
        entry.give.disabled = entry.limit.disabled = entry.remove.disabled = true;
      } else {
        entry.e.remove();
        made.delete(called);
      }
    }
    if (editing && (!state.limits || !listed.some((u) => u.name === editing.name))) closeLimits();
    drawHeld();
    if (removing && !listed.some((u) => u.name === removing.name && u.role === removing.role)) keep();
    setText(none, problem || (made.size ? "" : manage ? (all ? "No users yet." : "") : "Nobody is there on the network."));
    none.hidden = !none.textContent;
    network.hidden = Boolean(state.network);
    add.disabled = newUser !== null && !newUser.key;
    if (manage && newUser?.key) {
      if (told !== newUser) tellLink();
    } else if (told) clear();
  }
  return { draw };
}

const parts = {
  keyboard: {
    name: "Keyboard", about: "Build operator commands, with a second layer and Please", group: LIGHT, size: [720, 340],
    make: programKeyboard,
  },
  units: {
    name: "Units", about: "Every lamp, with its light. Select here", group: LIGHT, size: [760, 320],
    make(body, o) {
      const box = make("div", "units");
      const ask = button("Why?", () => askWhy(state.selection[0] ?? state.units[0]?.number));
      ask.className = "ask";
      ask.title = "Why a unit looks as it does. You can also hold a unit down";
      body.append(box);
      body.parentElement.append(ask); // Beside the name, as the body has no room for it.
      const tiles = new Map();
      let numbers = null;
      let types = null;
      const draw = () => {
        const { units } = state;
        const now = units.map((u) => u.number).join();
        if (now !== numbers) {
          numbers = now;
          tiles.clear();
          for (const u of units) tiles.set(u.number, tile(u.number));
          box.replaceChildren(...[...tiles.values()].map((t) => t.e));
          if (!units.length) box.append(button("Patch the first units", () => document.querySelector("[data-menu=Patch]").click()));
          fit();
        }
        for (const u of units) {
          const t = tiles.get(u.number);
          // A unit without news is the same object as last time.
          if (t.shown === u && types === state.types) continue;
          t.shown = u;
          drawTile(t, u);
        }
        types = state.types;
      };
      // As many in a row as makes them the largest.
      const fit = () => {
        const n = Math.max(1, tiles.size);
        const [w, h] = [o.w - 20, o.h - 40];
        let best = [0, 1];
        for (let across = 1; across <= n; across++) {
          const size = Math.min(w / across, (h / Math.ceil(n / across)) * 1.15);
          if (size > best[0]) best = [size, across];
        }
        box.style.gridTemplateColumns = `repeat(${best[1]}, minmax(0, 1fr))`;
        box.style.fontSize = `${Math.min(16, Math.max(3, best[0] / 5.5))}px`;
      };
      return { draw, fit };
    },
  },

  faders: {
    name: "Faders", about: "Values for what is selected", group: LIGHT, size: [420, 300],
    make(body) {
      const box = make("div", "faders");
      body.append(box);
      let faders = new Map();
      const order = [...MAIN, ...POSITION];
      const place = (a) => (order.includes(a.name) ? order.indexOf(a.name) : order.length);
      const fill = filled(box, ([name, snap, physical]) => {
        const real = showing === "real" && physical;
        const level = (v) => (v / 100) * FULL;
        // The keys go one degree or 50 kelvin at a time.
        const by = real ? ((physical.unit === "K" ? 50 : 1) / Math.abs(physical.to - physical.from)) * 100 : 1;
        const f = snap
          ? upright(title(name), name, 255, (v) => [`${name} dmx ${v}`], (v) => `dmx ${v}`)
          : upright(title(name), name, 100, (v) => [`${name} ${real ? nice(physical, level(v)) + physical.unit : v}`],
            (v) => valueText(level(v), physical, 0), by);
        f.e.querySelector("b").replaceWith(typedName(name, snap, physical));
        f.over = make("em");
        f.e.firstChild.append(f.over);
        faders.set(name, f);
        return f.e;
      });
      let last = "";
      return {
        draw() {
          const all = state.attributes.filter((a) => a.available).sort((a, b) => place(a) - place(b));
          const names = all.map((a) => [a.name, a.snap, a.physical, showing]);
          if (JSON.stringify(names) !== last) {
            last = JSON.stringify(names);
            faders = new Map();
            fill(names);
          }
          const off = !state.selection.length;
          for (const a of all) {
            const over = faders.get(a.name).over;
            setText(over, off || !a.offset ? "" : a.offset_mixed ? "offset" : offsetText(a.offset, a.physical));
            over.title = "An offset lies on top";
            faders.get(a.name).set(a.snap ? a.value >> 8 : (a.value / FULL) * 100, { off, held: a.programmer, text: a.mixed ? "mixed" : undefined });
          }
        },
      };
    },
  },

  offsets: {
    name: "Offsets", about: "What lies on top of the values of what is selected", group: LIGHT, size: [420, 300],
    make(body) {
      const MOST = 50; // percent of the range, up and down
      const whole = make("div", "offsets");
      const box = make("div", "faders");
      const none = button("Take all away", () => run("offset off"));
      whole.append(box, none);
      body.append(whole);
      let faders = new Map();
      const order = [...MAIN, ...POSITION];
      const place = (a) => (order.includes(a.name) ? order.indexOf(a.name) : order.length);
      const fill = filled(box, ([name, physical]) => {
        const real = showing === "real" && physical;
        const by = (v) => (v / 100) * FULL;
        // One that is nearly nothing is nothing.
        const near = (v) => (Math.abs(v) < 0.5 ? 0 : v);
        const step = real ? ((physical.unit === "K" ? 50 : 1) / Math.abs(physical.to - physical.from)) * 100 : 1;
        const f = upright(title(name), `offset ${name}`, MOST,
          (v) => [`offset ${name} ${real ? realBy(physical, by(near(v))) + physical.unit : near(v)}`],
          (v) => offsetText(by(near(v)), physical), Math.max(step, 0.5), -MOST);
        f.e.querySelector("b").replaceWith(typedName(name, false, physical, true));
        faders.set(name, f);
        return f.e;
      });
      let last = "";
      return {
        draw() {
          // Wheels have positions, and nothing between them.
          const all = state.attributes.filter((a) => a.available && !a.snap).sort((a, b) => place(a) - place(b));
          const names = all.map((a) => [a.name, a.physical, showing]);
          if (JSON.stringify(names) !== last) {
            last = JSON.stringify(names);
            faders = new Map();
            fill(names);
          }
          const off = !state.selection.length;
          none.disabled = off || !state.attributes.some((a) => a.available && (a.offset || a.offset_mixed));
          for (const a of all)
            faders.get(a.name).set(((a.offset ?? 0) / FULL) * 100, { off, held: a.offset_held, text: a.offset_mixed ? "mixed" : offsetText(a.offset ?? 0, a.physical) });
        },
      };
    },
  },

  position: {
    name: "Position", about: "Pan and tilt in one field", group: LIGHT, size: [300, 300],
    make(body) {
      const p = pad("position", "Pan and tilt", "pad", (x, y) => [`pan ${(x * 100).toFixed(2)}`, `tilt ${((1 - y) * 100).toFixed(2)}`]);
      body.append(p.e);
      const at = make("span");
      p.e.append(at);
      return { draw() {
        const off = !state.selection.length || !POSITION.some(attribute);
        p.e.classList.toggle("off", off);
        const told = (a) => `${title(a.name)} ${a.mixed ? "mixed" : valueText(a.value, a.physical)}`;
        setText(at, off ? "" : POSITION.map(attribute).filter(Boolean).map(told).join(", "));
        p.set(levelOf("pan"), 1 - levelOf("tilt"));
      } };
    },
  },

  colour: {
    name: "Colour", about: "Mix a colour. White is at the bottom", group: LIGHT, size: [300, 300],
    make(body) {
      // From red round to red, and from full colour down to white.
      const rgb = (x, y) => [5, 3, 1].map((n) => 1 - (1 - y) * Math.max(0, Math.min(1, Math.min((n + x * 6) % 6, 4 - ((n + x * 6) % 6)))));
      const p = pad("colour", "Colour", "colour", (x, y) => rgb(x, y).map((v, i) => `${COLOUR[i]} ${((1 - v) * 100).toFixed(1)}`));
      body.append(p.e);
      return { draw() {
        p.e.classList.toggle("off", !state.selection.length || !COLOUR.every(attribute));
        const [r, g, b] = COLOUR.map((c) => 1 - levelOf(c));
        const [most, least] = [Math.max(r, g, b), Math.min(r, g, b)];
        const range = most - least;
        // White has every hue: the dot stays in the middle.
        const hue = !range ? 3 : most === r ? ((g - b) / range + 6) % 6 : most === g ? (b - r) / range + 2 : (r - g) / range + 4;
        p.set(hue / 6, most ? 1 - range / most : 1);
      } };
    },
  },

  effects: {
    name: "Effects", about: "Waves, chases and circles on what is selected", group: LIGHT, size: [760, 280],
    make(body) {
      const form = make("form", "new-effect");
      const on = make("select");
      on.ariaLabel = "What the effect moves";
      const [toRow, toName, to] = [make("label"), make("span"), make("input")];
      Object.assign(to, { inputMode: "decimal", autocomplete: "off", size: 3 });
      toRow.append(toName, to, "%");
      const [colourRow, colour] = [make("label", "", "to "), make("input")];
      Object.assign(colour, { type: "color", value: "#0040ff" });
      colourRow.append(colour);
      form.append(on, toRow, colourRow, ...["Wave", "Chase", "Step", "Ramp", "Steps"].map((text) => Object.assign(make("button", "", text), { value: text.toLowerCase() })));
      const [followRow, followBy] = [make("span", "follows"), make("select")];
      followBy.ariaLabel = "Variable to follow";
      followRow.append(followBy, Object.assign(make("button", "", "Follow"), { value: "follow" }));
      form.append(followRow);
      const running = make("div", "running");
      const none = make("p", "none");
      body.append(form, none, running);
      const draw = effectsPanel({ form, on, toRow, toName, to, colourRow, colour, followRow, followBy, running });
      return { draw() {
        draw(state.attributes, state.selection.length > 0, state.variables);
        none.hidden = state.attributes.some((a) => a.effect);
        setText(none, state.selection.length ? "No effect is running on these units." : "Select units to start an effect.");
      } };
    },
  },

  nodes: {
    name: "Nodes", about: "The running effects of the selection as boxes joined by lines", group: LIGHT, size: [760, 300],
    make: (body) => nodesPart(body),
  },

  library: {
    name: "Effect library", about: "The effects of the show as buttons, with size and rate", group: LIGHT, size: [380, 360],
    make: effectLibrary,
  },

  cells: {
    name: "Cells", about: "Single cells of LED bars", group: LIGHT, size: [600, 260],
    make(body) {
      const box = make("div", "cells");
      const all = button("Select cells one by one");
      all.title = "Then effects and thru go from cell to cell";
      const bars = make("div", "bars");
      box.append(all, bars);
      const none = make("p", "none", "Select units that have cells, such as LED bars.");
      body.append(none, box);
      const draw = cellBars({ box, all, bars });
      return { draw() { draw(state.units); none.hidden = !box.hidden; } };
    },
  },

  places: {
    name: "Places", about: "The units from above. Select there, and say where they hang and how they are turned", group: LIGHT, size: [460, 460],
    make: placesPart,
  },

  space: {
    name: "3D", about: "The lamps and their beams in the room. Turn it, and press a lamp to select it", group: LIGHT, size: [560, 440],
    make: (body, o) => spacePart(body, o),
  },

  paletteIntensity: palettePool("intensity", "Intensity Palettes"),
  palettePosition: palettePool("position", "Position Palettes"),
  paletteColor: palettePool("color", "Color Palettes"),
  paletteBeam: palettePool("beam", "Beam Palettes"),

  presets: {
    name: "Presets", about: "Colours, positions and looks as buttons", group: LIGHT, size: [300, 260],
    make(body) {
      const draw = objects(body, {
        word: "preset", use: (n) => `use ${n}`, again: "Save the values here",
        none: "No presets yet. Set some values, and save them here.", types: true,
      });
      return { draw: () => draw(state.presets) };
    },
  },

  macros: {
    name: "Macros", about: "Record what you do, and do it all again with one press", group: LIGHT, size: [300, 200],
    make(body) {
      const first = [];
      const draw = objects(body, {
        word: "macro", first, use: (n) => `run ${n}`, again: "Save the recording here",
        none: "Do what the macro should do. Then give it a name and save it.",
      });
      return {
        draw() {
          first.splice(0, 1, ...(state.recording ? [] : [["Record", "record"]]));
          draw(state.macros);
        },
      };
    },
  },

  snapshots: {
    name: "Snapshots", about: "What is on, saved to go back to with one press", group: LIGHT, size: [300, 200],
    make(body) {
      const box = make("div", "many");
      const tiles = make("div", "tiles");
      const form = make("form");
      const name = field("New snapshot", { maxLength: 60 });
      form.append(name, make("button", "", "Save"));
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const text = name.value.trim();
        if (!text) return say("Give the snapshot a name first.", true);
        // A name that starts with a number is read as the number of a snapshot.
        if (/^\d/.test(text)) return say("The name cannot start with a number.", true);
        run(`snapshot ${text} save`);
        name.value = "";
      });
      box.append(tiles, form);
      body.append(box);
      const fill = filled(tiles, (s) => {
        if (s === null) return make("p", "none", "No snapshots yet. Set what should be on, then save it here.");
        const b = button("", () => run(`snapshot ${s.number}`));
        b.append(make("small", "", s.number), s.name);
        b.title = s.name;
        const long = s.name.split(" ").some((part) => part.length > 9);
        b.className = `object${long ? " long" : ""}`;
        return b;
      });
      return { draw: () => fill((state.snapshots ?? []).length ? state.snapshots : [null]) };
    },
  },

  groups: {
    name: "Groups", about: "Select many at once", group: LIGHT, size: [300, 200],
    make(body) {
      let reference = false;
      const mode = button("Fixed selection", () => { reference = !reference; mode.textContent = reference ? "Reference selection" : "Fixed selection"; mode.setAttribute("aria-pressed", String(reference)); });
      body.append(mode);
      const draw = objects(body, {
        word: "group", first: [["All", "f all"], ["None", "f none"]], use: (n) => reference ? `Group ${n} Reference` : `f group ${n}`,
        again: "Save the selection here",
      });
      return { draw: () => draw(state.groups) };
    },
  },

  gels: {
    name: "Gels", about: "Find a filter in the gel books", group: LIGHT, size: [420, 500],
    make: gelsPart,
  },

  raw: {
    name: "Raw", about: "Each emitter and colour value of what is selected", group: LIGHT, size: [420, 320],
    make: rawPart,
  },

  matrix: {
    name: "Colour matrix", about: "Give a group a colour with one press", group: LIGHT, size: [360, 260],
    make(body) {
      const box = make("div", "matrix");
      const none = make("p", "none");
      body.append(none, box);
      const fill = filled(box, ([kind, text, mark, group, preset, levels]) => {
        if (kind === "matrix-corner") return make("span", "matrix-corner");
        if (kind !== "press") {
          const e = make("span", kind, text);
          e.title = text;
          marked(e, mark);
          return e;
        }
        // Both in one request: the preset is not used if the group cannot be
        // selected, and nothing else comes between them.
        const b = button(levels ? "" : text, () => run(`f group ${group}`, `use ${preset}`));
        b.title = b.ariaLabel = `${mark}: ${text}`;
        if (levels) b.style.background = colourOf(levels);
        return b;
      });
      return { draw() {
        const groups = state.groups;
        const presets = state.presets.filter((p) => p.sets_colour);
        const missing = [
          ...(groups.length ? [] : ["a group in Groups"]),
          ...(presets.length ? [] : ["a preset with a colour in Presets"]),
        ];
        setText(none, missing.length ? `Make ${missing.join(" and ")}.` : "");
        none.hidden = !missing.length;
        box.hidden = !none.hidden;
        if (box.hidden) return;
        box.style.setProperty("--columns", presets.length);
        fill([
          ["matrix-corner"],
          ...presets.map((p) => ["column", p.name, p.colour]),
          ...groups.flatMap((g) => [
            ["row-name", g.name, g.colour],
            ...presets.map((p) => ["press", p.name, g.name, g.number, p.number, p.shows]),
          ]),
        ]);
      } };
    },
  },

  programmer: {
    name: "Set by hand", about: "Clear the values, undo and redo", group: LIGHT, size: [300, 110],
    make(body) {
      const box = make("div", "tiles");
      const heading = body.parentElement?.querySelector("h2");
      const clear = button("Clear", () => run("clear"));
      const back = signed("undo", "Undo", () => run("undo"));
      const again = signed("redo", "Redo", () => run("redo"));
      box.append(clear, back, again);
      body.append(box);
      return { draw() {
        const now = state.programmers.find((p) => p.chosen);
        const one = state.programmers.length === 1 && now?.on && !now.name;
        if (heading) setText(heading, !now || one ? "Set by hand" : `Set by hand in ${[now.number, now.name].filter(Boolean).join(" ")}${now.on ? "" : ", paused"}`);
        clear.disabled = !state.programmer || (state.you && state.you.role !== "change");
        for (const [b, what] of [[back, state.undo], [again, state.redo]]) {
          b.disabled = !what || (state.you && state.you.role !== "change");
          b.title = what ?? "";
        }
        setText(clear, state.programmer ? `Clear ${state.programmer} value${state.programmer === 1 ? "" : "s"}` : "Clear");
      } };
    },
  },

  programmers: {
    name: "Programmers", about: "Independent editing contexts and live programmer mix", group: LIGHT, size: [420, 330],
    make(body) {
      const rows = make("ul", "lists hands");
      const form = make("form", "hand");
      const name = field("Name", { maxLength: 60 });
      const priority = make("select");
      for (let n = 9; n >= 1; n--) priority.add(new Option({ 9: "9 highest", 5: "5 normal", 1: "1 lowest" }[n] ?? n, n));
      const seconds = field("Fade in seconds", { inputMode: "decimal", size: 4, placeholder: "0" });
      const labelled = (text, input) => { const l = make("label"); l.append(make("span", "", text), input); return l; };
      const chosen = () => state.programmers.find((p) => p.chosen);
      seconds.value = localStorage.getItem("lumora-hand-fade") ?? "";
      const time = () => seconds.value.trim().replace(",", ".") || "0";
      seconds.addEventListener("change", () => localStorage.setItem("lumora-hand-fade", seconds.value.trim()));
      const buttons = make("div", "row");
      const gone = button("Delete", () => run(`programmer delete ${chosen().number}`));
      const fresh = button("New", () => run("programmer new"));
      const copy = button("Copy", () => run(`programmer copy ${chosen().number}`));
      buttons.append(fresh, copy, gone);
      const setName = () => { const text = name.value.trim(); if (text && text !== chosen().name) run(`programmer ${chosen().number} ${text}`); };
      const own = make("div", "row");
      own.append(labelled("Name", name), labelled("Priority", priority));
      buttons.append(labelled("Fade in seconds", seconds));
      form.append(own, buttons);
      form.addEventListener("submit", (event) => { event.preventDefault(); document.activeElement.blur(); });
      name.addEventListener("change", setName);
      priority.addEventListener("change", () => { run(`programmer priority ${chosen().number} ${priority.value}`); priority.blur(); });
      const box = make("div", "many");
      const scroll = make("div", "scroll");
      scroll.append(rows);
      box.append(scroll, form);
      body.append(box);
      const fill = filled(rows, ([number, called, on, chosen, priority, values, user, editing, wins, mine, remote, may]) => {
        const row = make("li", on ? "live" : "");
        const about = [user ?? "Desk", editing && "editing", `${values || "no"} value${values === 1 ? "" : "s"}`, `${wins} win in mix`, priority !== 5 && `priority ${priority}`].filter(Boolean).join(", ");
        const choose = button("", () => run(`programmer ${number}`), "choose");
        choose.append(make("small", "", number), called ?? "", make("span", "", about));
        choose.ariaPressed = chosen;
        choose.title = "Work in this one without changing the mix";
        choose.disabled = !may || !mine;
        const turn = button(on ? "On" : "Paused", () => run(`programmer ${on ? "pause" : "on"} ${number} ${time()}`), "turn");
        turn.ariaPressed = on;
        turn.ariaLabel = `Programmer ${number} is ${on ? "on" : "paused"}`;
        turn.disabled = !may || (remote && !mine);
        const only = button("Only this", () => run(`programmer only ${number} ${time()}`));
        only.title = "Pause the others and work in this one";
        only.hidden = remote;
        row.append(choose, turn, only);
        return row;
      });
      return { draw() {
        const remote = Boolean(state.you), may = !remote || state.you.role === "change";
        fill(state.programmers.map((p) => [p.number, p.name, p.on, p.chosen, p.priority, p.values, p.user, p.editing, p.mix_wins, p.mine, remote, may]));
        const now = chosen();
        if (document.activeElement !== name) name.value = now?.name ?? "";
        if (document.activeElement !== priority) priority.value = now?.priority ?? 5;
        name.disabled = !may || !now;
        priority.disabled = !may || remote || !now;
        fresh.disabled = !may;
        copy.hidden = gone.hidden = remote;
        copy.disabled = !now;
        gone.disabled = !now || (state.programmers.length === 1 && !now.values && !now.name);
      } };
    },
  },

  cues: {
    name: "Cues", about: "The cues of one list. Press one to go to it, or Edit to change it", group: CUES, size: [340, 320], list: true,
    make(body, o) {
      const all = make("ol", "cues");
      const none = make("p", "none", "No cues yet.");
      let editing = false;
      let chosen = null; // id of the cue that is being changed
      const turn = (on) => { editing = on; chosen = null; draw(); };
      const edit = button("Edit", () => turn(true), "edit");
      const change = changer({
        word: "cue", plain: true, within: (lines) => inList(o, lines),
        again: "Store the values here", renew: (n) => [`store ${n}`], done: () => turn(false), list: () => o.list ?? 1,
      });
      const box = make("div", "many");
      const scroll = make("div", "scroll");
      scroll.append(all, none);
      box.append(scroll, edit, change.e);
      body.append(box);
      const fill = filled(all, ([id, number, name, time, extras, colour, tags, note]) => {
        const row = make("li");
        const b = button("", () => {
          if (!editing) return run(`c ${number} ${theList(o).number}`);
          chosen = id;
          draw();
          // The fields have made the list smaller.
          inSight(scroll, all.children[cuesOf(theList(o)).findIndex((c) => c.id === id)]);
        });
        marked(b, colour);
        const about = make("div", "", name ?? "");
        if (extras) about.append(make("small", "", extras));
        if (tags) about.append(make("small", "", tags));
        if (note) about.append(make("small", "note", note));
        b.append(make("b", "", number), about, make("span", "", time));
        row.append(b);
        return row;
      });
      let current = null;
      const draw = () => {
        const cues = cuesOf(theList(o));
        if (!cues.length) editing = false;
        const on = editing ? cues.find((c) => c.id === chosen) ?? null : null;
        edit.hidden = editing || !cues.length;
        change.e.hidden = !editing;
        change.draw(on);
        change.fresh.disabled = !state.programmer;
        const time = (c) => duration(...(c.time ?? [state.default_time, state.default_time, 0]));
        if (fill(cues.map((c) => [c.id, c.number, c.name, time(c), cueExtras(c), c.colour, c.tags.join(", "), c.note]))) current = null;
        none.hidden = cues.length > 0;
        cues.forEach((c, i) => {
          const b = all.children[i].firstChild;
          b.classList.toggle("now", c.current);
          b.classList.toggle("next", c.next);
          b.classList.toggle("on", c === on);
          if (!c.current || current === c.number) return;
          // Bring the new cue into sight, with one before and one after.
          current = c.number;
          const row = all.children[i];
          const least = row.offsetTop + row.offsetHeight * 2 - scroll.clientHeight;
          scroll.scrollTop = Math.min(Math.max(scroll.scrollTop, least), Math.max(0, row.offsetTop - row.offsetHeight));
        });
      };
      return { draw };
    },
  },

  designer: {
    name: "Lighting designer", about: "Follow programmers and assigned live edits", group: LIGHT, size: [900, 520],
    make: designerSheet,
  },

  fixture_sheet: {
    name: "Fixture sheet", about: "Live fixture values and programmer data, with compact ranges", group: LIGHT, size: [800, 420],
    make: fixtureSheet,
  },

  group_sheet: {
    name: "Group sheet", about: "Authored group references in the programmer and a cue list", group: CUES, size: [800, 420], list: true,
    make: groupSheet,
  },

  track: {
    name: "Track sheet", about: "What every cue of a list does to each unit. Press a value to change it in the cue", group: CUES, size: [760, 420], list: true,
    make: trackSheet,
  },

  go: {
    name: "Go", about: "Go, back, pause and release for one list. Make it as big as you like", group: CUES, size: [420, 150], list: true,
    make(body, o) {
      const box = make("div", "playback");
      const order = (word) => () => run(`${word} ${theList(o).number}`);
      const go = button("", order("g"), "go");
      const next = make("small");
      go.append("Go", next);
      const back = button("Back", order("b"));
      const pause = button("Pause", () => run("p"));
      pause.title = "Pauses every cue list";
      const release = button("Release", order("r"));
      box.append(go, back, pause, release);
      body.append(box);
      return { draw() {
        const l = theList(o);
        const c = cuesOf(l).find((q) => q.next);
        const wait = l.follow_left !== null ? ` in ${l.follow_left.toFixed(1)} s` : "";
        setText(next, c ? cueWords(c) + wait : l.empty ? "No cues yet" : "End of the list");
        go.disabled = !l.can_go;
        back.disabled = release.disabled = !l.active;
        setText(pause, state.paused ? "Resume" : "Pause");
        pause.classList.toggle("on", state.paused);
      } };
    },
  },

  fader: {
    name: "Fader", about: "One fader for a cue list, a master or a variable", group: CUES, size: [100, 300],
    choose: [{ id: "what", type: "fader", name: "Fader for", empty: "Choose what it moves" }],
    why(o) {
      const what = o.own?.what;
      if (!what) return "Press Edit to choose what it moves.";
      if (faderThing(what)) return null;
      const kind = what.list !== undefined ? "cue list" : what.variable !== undefined ? "variable" : "master";
      return `This ${kind} is gone. Press Edit to choose another.`;
    },
    make: oneFader,
  },

  level: {
    name: "Level", about: "How bright one list is", group: CUES, size: [100, 300], list: true,
    make(body, o) {
      const f = upright("Level", `level ${o.list}`, 100, (v) => [`level ${v} ${theList(o).number}`]);
      body.append(f.e);
      return { draw() { const l = theList(o); f.set(l.level, { held: l.level < 100 }); } };
    },
  },

  store: {
    name: "Store", about: "Store what is set by hand as a cue", group: CUES, size: [340, 140], list: true,
    make(body, o) {
      const form = make("form", "store");
      const number = field("Cue", { inputMode: "decimal" });
      const name = field("Name", { maxLength: 60 });
      const store = make("button");
      const remove = button("Delete", () => {
        const c = called();
        if (c) send(inList(o, [`delete cue ${c.number}`]), newGesture());
        number.value = "";
      });
      const only = Object.assign(make("input"), { type: "checkbox" });
      const onlyRow = make("label", "check");
      onlyRow.append(only, "Cue only");
      onlyRow.title = "The cues after it stay as they are";
      let turned = false; // or else it is as the list has it
      only.addEventListener("change", () => { turned = true; });
      const row = make("div");
      row.append(store, onlyRow, remove);
      form.append(number, name, row);
      body.append(form);
      const cues = () => cuesOf(theList(o));
      // Without a number it is a new cue after the others, never one that is there.
      const free = () => String(Math.floor(Math.max(0, ...cues().map((c) => Number(c.number)))) + 1);
      const wanted = () => number.value.trim().replace(",", ".") || free();
      const called = () => cues().find((c) => Number(c.number) === Number(wanted()));
      const draw = () => {
        const old = called();
        number.placeholder = free();
        name.placeholder = old?.name ?? "Name";
        setText(store, `${old ? "Update" : "Store"} cue ${wanted()}`);
        store.disabled = !state.programmer;
        remove.disabled = !old;
        if (!turned) only.checked = theList(o).cue_only;
      };
      number.addEventListener("input", draw);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const lines = [`store ${wanted()}${turned ? (only.checked ? " only" : " track") : ""}`];
        turned = false;
        if (name.value.trim()) lines.push(`name ${wanted()} ${name.value.trim()}`);
        send(inList(o, lines), newGesture());
        number.value = name.value = "";
      });
      return { draw };
    },
  },

  times: {
    name: "Cue times", about: "Fade, delay, shift, follow, hang, name and parts of a cue", group: CUES, size: [500, 480], list: true,
    make: cueTimes,
  },

  lists: {
    name: "Cue lists", about: "All cue lists. Make them, and press Edit to change or delete one", group: CUES, size: [360, 600],
    make(body) {
      const rows = make("ul", "lists");
      const form = make("form", "new-list");
      const name = field("Name of a list", { maxLength: 60 });
      const label = make("label");
      const labelText = make("span");
      const priority = make("select");
      for (let n = 9; n >= 1; n--) priority.add(new Option({ 9: "9 highest", 5: "5 normal", 1: "1 lowest" }[n] ?? n, n));
      label.append(labelText, priority);
      // A setting for a part of the values: which part, and what it has.
      const partly = (text, about, first, has, choices, command) => {
        const e = make("div", "partly");
        e.title = about;
        const part = make("select");
        part.ariaLabel = text;
        const to = make("select");
        e.append(make("span", "", text), part, to);
        const fill = (select, options) => {
          const now = options.map(([value, called]) => `${value} ${called}`).join();
          if (document.activeElement === select || select.dataset.has === now) return;
          const was = select.value;
          select.dataset.has = now;
          select.replaceChildren(...options.map(([value, called]) => new Option(called, value)));
          if (options.some(([value]) => value === was)) select.value = was;
        };
        const show = () => {
          const l = chosen();
          const names = [...new Set([...first, ...Object.keys(state.features), ...Object.keys(l[has])])];
          fill(part, names.map((n) => [n, title(n)]));
          fill(to, choices(part.value));
          to.ariaLabel = `${text} ${title(part.value)} in ${listName(l)}`;
          if (document.activeElement !== to) to.value = l[has][part.value] ?? "off";
        };
        part.addEventListener("change", () => { part.blur(); show(); });
        to.addEventListener("change", () => {
          const l = chosen();
          const value = to.value;
          to.blur();
          if (value !== "off" || l[has][part.value]) run(`${command} ${value} ${l.number} ${part.value}`);
        });
        return { e, draw: show };
      };
      const own = partly("Other priority for", "Let some of the values have another priority than the rest of the list", OWN, "priorities",
        () => [["off", "as the list"], ...[9, 8, 7, 6, 5, 4, 3, 2, 1].map((n) => [String(n), n])], "priority");
      const moves = partly("Fader moves", "What the level does to each part of the values, and by which curve", OWN, "faders",
        (part) => [["off", part === "dimmer" ? "As usual" : "Not at all"], ...state.curves.map((c) => [c.name, title(c.name)])], "fader");
      const into = make("label");
      const intoText = make("span");
      const intoSeconds = field("Seconds to fade in", { inputMode: "decimal", size: 5, placeholder: "as cue" });
      into.title = "How long its light fades in when it starts. Empty is as the first cue says";
      into.append(intoText, intoSeconds);
      const how = make("label");
      const howText = make("span");
      const mix = make("select");
      const fillMix = filled(mix, ([word, about]) => new Option(about, word));
      /** Those that are always there, those of plugins, and the one of `l` if its plugin is off or has changed it. */
      const ways = (l) => {
        const own = l.mix_own;
        const same = own && state.mixes.some((m) => m.id === l.mix && m.formula === own.formula);
        return [
          ...Object.entries(MIXES),
          ...(own && !same ? [["as it is", `${own.name}, as saved`]] : []),
          ...state.mixes.map((m) => [m.id, m.name]),
        ];
      };
      how.title = "How its dimmers go together with those of other lists";
      how.append(howText, mix);
      mix.addEventListener("change", () => { run(`mix ${mix.value} ${chosen().number}`); mix.blur(); });
      const cueOnly = Object.assign(make("input"), { type: "checkbox" });
      const onlyRow = make("label", "check");
      const onlyText = make("span");
      onlyRow.append(onlyText, cueOnly);
      onlyRow.title = "Changes in a cue leave the cues after it as they are";
      cueOnly.addEventListener("change", () => run(`tracking ${cueOnly.checked ? "off" : "on"} ${chosen().number}`));
      const fade = make("label");
      const fadeText = make("span");
      const seconds = field("Seconds", { inputMode: "decimal", size: 5 });
      fade.title = "How long its light fades out when it is released. Empty is as cues without a time";
      fade.append(fadeText, seconds);
      let shown = null; // the list and time in the field
      let intoFor = null; // the same for fading in
      const chosen = () => state.lists.find((l) => l.chosen);
      const add = make("button", "", "New list");
      let editing = false;
      const turn = (on) => { editing = on; draw(); };
      const edit = button("Edit", () => turn(true));
      const change = changer({ word: "list", plain: true, done: () => turn(false) });
      form.append(name, add, edit, label, own.e, how, onlyRow, moves.e, into, fade);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        if (!name.value.trim()) return say("Give the cue list a name first.", true);
        run(`list ${Math.max(...state.lists.map((l) => l.number)) + 1} ${name.value.trim()}`);
        name.value = "";
      });
      priority.addEventListener("change", () => { run(`priority ${priority.value} ${chosen().number}`); priority.blur(); });
      // Enter would make a new list.
      seconds.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); seconds.blur(); } });
      intoSeconds.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); intoSeconds.blur(); } });
      intoSeconds.addEventListener("change", () => {
        run(`fadein ${intoSeconds.value.trim().replace(",", ".") || "off"} ${(intoFor ?? chosen()).number}`);
        intoFor = null;
      });
      seconds.addEventListener("change", () => {
        run(`release ${seconds.value.trim().replace(",", ".") || "off"} ${shown.number}`);
        shown = null;
      });
      const box = make("div", "many");
      const scroll = make("div", "scroll");
      scroll.append(rows);
      box.append(scroll, change.e, form);
      body.append(box);
      const drawRows = listRows(rows);
      const draw = () => {
        drawRows(state.lists);
        const l = chosen();
        // The one that is worked with is the one to change.
        change.e.hidden = !editing;
        name.hidden = add.hidden = edit.hidden = editing;
        change.draw(l, { fixed: l.id === 1 });
        setText(labelText, `Priority of ${listName(l)}`);
        if (document.activeElement !== priority) priority.value = l.priority;
        own.draw();
        moves.draw();
        if (document.activeElement !== intoSeconds || !intoFor) {
          intoFor = { number: l.number };
          setText(intoText, `Fade in of ${listName(l)}, seconds`);
          intoSeconds.value = l.fade_in ?? "";
        }
        setText(howText, `Dimmers of ${listName(l)}`);
        setText(onlyText, `Cue only in ${listName(l)}`);
        cueOnly.checked = l.cue_only;
        if (document.activeElement !== mix) {
          const all = ways(l);
          fillMix(all);
          mix.value = all.some(([word]) => word === "as it is") ? "as it is" : l.mix;
        }
        // What is being typed is for the list that it was begun for.
        if (document.activeElement === seconds && shown) return;
        shown = { number: l.number };
        setText(fadeText, `Fade out of ${listName(l)}, seconds`);
        seconds.placeholder = state.default_time;
        seconds.value = l.release ?? "";
      };
      return { draw };
    },
  },

  setlist: {
    name: "Setlist", about: "The songs in order. Press one to go to it, or go back and forth", group: CUES, size: [340, 420],
    make: setlist,
  },

  calendar: {
    name: "Calendar", about: "What runs at a time of day or by the sun: what comes next, what ran, and a form to change it", group: CUES, size: [440, 640],
    make: calendarPart,
  },

  timecode: {
    name: "Timecode", about: "The ten timecode tracks: their time, rate, source and whether it is there, and which timelines follow them. At the computer, choose the sources", group: CUES, size: [460, 720],
    make: timecodePart,
  },

  timeline: {
    name: "Timeline", about: "A timeline: where it is, play, pause, stop and record, and its events and markers, with a form to change them", group: CUES, size: [460, 640],
    make: timelinePart,
  },

  controls: {
    name: "Controls", about: "MIDI inputs and OSC: which are used, and what each control does. Move one to map it", group: CUES, size: [420, 720],
    make: controls,
  },

  masters: {
    name: "Masters", about: "Faders that hold back light, colour, effects, cue lists or tempo. Press a name to say what it is over", group: CUES, size: [440, 480],
    make: masters,
  },

  variables: {
    name: "Variables", about: "Faders with names, which effects can go by and which can follow the music", group: CUES, size: [440, 440],
    make: variables,
  },

  curves: {
    name: "Fader curves", about: "Draw how a fader goes from down to up. Choose the curve for a list in Cue lists", group: CUES, size: [360, 400],
    make(body) {
      const which = make("select");
      which.ariaLabel = "Curve";
      const name = field("Name of a new curve", { maxLength: 30 });
      const add = make("button", "", "New curve");
      const gone = button("Delete", () => run(`curve ${which.value} off`));
      const hint = make("p", "none");
      const well = make("div", "curve");
      const drawing = svg("svg", { viewBox: "0 0 100 100", preserveAspectRatio: "none" });
      const line = svg("polyline", {});
      drawing.append(line);
      well.append(drawing);
      const form = make("form", "row");
      form.append(name, add);
      const top = make("div", "row");
      top.append(which, gone);
      const box = make("div", "curves");
      box.append(top, well, hint, form);
      body.append(box);

      let points = [];
      let held = null; // number of the point under the finger
      let last = {}; // the last one that was pressed, and when
      let wanted = null; // a new one, chosen when it is there
      const now = () => state.curves.find((c) => c.name === which.value) ?? state.curves[0];
      const round = (v) => Math.round(v * 10) / 10;
      const save = () => run(`curve ${which.value} ${points.map(([x, y]) => `${round(x)} ${round(y)}`).join(" ")}`);
      const drawPoints = () => {
        const all = [[0, points[0][1]], ...points, [100, points.at(-1)[1]]];
        line.setAttribute("points", all.map(([x, y]) => `${x},${100 - y}`).join(" "));
        const own = now().own;
        const dots = own ? points : [];
        while (well.querySelectorAll("button").length > dots.length) well.querySelector("button:last-of-type").remove();
        dots.forEach(([x, y], i) => {
          let dot = well.querySelectorAll("button")[i];
          if (!dot) {
            dot = make("button");
            dot.type = "button";
            dot.addEventListener("keydown", (event) => key(event, i));
            well.append(dot);
          }
          Object.assign(dot.style, { left: `${x}%`, top: `${100 - y}%` });
          dot.ariaLabel = `Point ${i + 1}, fader at ${percent(x)} gives ${percent(y)}`;
        });
      };
      // A point stays between those beside it.
      const move = (i, x, y) => {
        const low = i ? points[i - 1][0] + 0.5 : 0;
        const high = i < points.length - 1 ? points[i + 1][0] - 0.5 : 100;
        points[i] = [Math.min(high, Math.max(low, x)), Math.min(100, Math.max(0, y))];
        drawPoints();
        setText(hint, `Fader at ${percent(points[i][0])} gives ${percent(points[i][1])}`);
      };
      const drop = (i) => {
        if (points.length < 3) return say("A curve has at least two points.", true);
        points.splice(i, 1);
        drawPoints();
        save();
      };
      const key = (event, i) => {
        const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[event.key];
        if (event.key === "Delete" || event.key === "Backspace") { event.preventDefault(); return drop(i); }
        if (!step) return;
        event.preventDefault();
        event.stopPropagation();
        move(i, points[i][0] + step[0], points[i][1] + step[1]);
        save();
      };
      const at = (event) => {
        const r = well.getBoundingClientRect();
        return [((event.clientX - r.left) / r.width) * 100, 100 - ((event.clientY - r.top) / r.height) * 100];
      };
      well.addEventListener("pointerdown", (event) => {
        if (event.button !== 0 || !now().own) return;
        event.stopPropagation();
        const dot = event.target.closest("button");
        held = dot ? [...well.querySelectorAll("button")].indexOf(dot) : null;
        // The well has the pointer, so a double click does not tell which point.
        const twice = held !== null && held === last.i && event.timeStamp - last.at < 400;
        last = { i: held, at: event.timeStamp };
        if (twice) {
          const i = held;
          held = null;
          last = {};
          return drop(i);
        }
        if (held === null) {
          if (points.length >= 20) return say("A curve has at most 20 points.", true);
          const [x, y] = at(event);
          const next = points.findIndex((p) => p[0] > x);
          held = next < 0 ? points.length : next;
          points.splice(held, 0, [x, y]);
          move(held, x, y);
        }
        well.setPointerCapture(event.pointerId);
      });
      well.addEventListener("pointermove", (event) => { if (held !== null) move(held, ...at(event)); });
      const lift = () => { if (held !== null) { held = null; save(); } };
      well.addEventListener("pointerup", lift);
      well.addEventListener("pointercancel", () => { held = null; draw(); });
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const word = name.value.trim().toLowerCase().replace(/\s+/g, "_");
        if (!word) return say("Give the curve a name first.", true);
        if (state.curves.some((c) => c.name === word)) return say(`${title(word)} is there already.`, true);
        wanted = word;
        run(`curve ${word} 0 0 50 50 100 100`);
        name.value = "";
      });
      which.addEventListener("change", () => { which.blur(); draw(); });
      const draw = () => {
        if (held !== null) return;
        const names = state.curves.map((c) => c.name);
        if (document.activeElement !== which && which.dataset.has !== names.join()) {
          const was = which.value;
          which.dataset.has = names.join();
          which.replaceChildren(...names.map((n) => new Option(title(n), n)));
          if (names.includes(was)) which.value = was;
        }
        if (names.includes(wanted)) { which.value = wanted; wanted = null; }
        const c = now();
        points = c.points.map((p) => [...p]);
        gone.disabled = !c.own;
        well.classList.toggle("own", c.own);
        setText(hint, c.own ? "Drag a point. Press next to it for a new one, twice on it to remove it." : "This one is always there. Make a new curve to draw your own.");
        drawPoints();
      };
      return { draw };
    },
  },

  features: {
    name: "Feature groups", about: "Parts of the values with a name, such as all gobos. A cue list can give each its own priority", group: CUES, size: [360, 330],
    make(body) {
      const rows = make("ul", "features");
      const none = make("p", "none", "No feature groups yet. Give one a name and press what is in it.");
      const form = make("form", "feature");
      const name = field("Name", { maxLength: 30 });
      const picks = make("div", "picks");
      const save = make("button", "", "Save");
      let picked = new Set();
      let changing = null; // the name of the one in the form
      const start = (at) => {
        changing = at;
        name.value = at ? title(at) : "";
        picked = new Set(at ? state.features[at] : []);
        draw();
      };
      const stop = button("Cancel", () => start(null));
      const gone = button("Delete", () => { run(`feature ${changing} off`); start(null); });
      const row = make("div", "row");
      row.append(name, save, stop, gone);
      form.append(row);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const word = changing ?? name.value.trim().toLowerCase().replace(/\s+/g, "_");
        if (!word) return say("Give the feature group a name first.", true);
        if (!picked.size) return say("Press what is in the feature group first.", true);
        if (!changing && state.features[word]) return say(`${title(word)} is there already. Press it to change it.`, true);
        run(`feature ${word} ${[...picked].join(" ")}`);
        start(null);
      });
      const scroll = make("div", "scroll");
      scroll.append(none, rows, picks);
      const box = make("div", "many");
      box.append(scroll, form);
      body.append(box);
      const fillRows = filled(rows, ([at, has, now]) => {
        const li = make("li");
        const b = button("", () => start(at), "choose");
        b.append(title(at), make("span", "", has.map(title).join(", ")));
        b.ariaPressed = now;
        li.append(b);
        return li;
      });
      const fillPicks = filled(picks, ([at, on]) => {
        const b = button(title(at), () => { picked[on ? "delete" : "add"](at); draw(); });
        b.ariaPressed = on;
        return b;
      });
      const draw = () => {
        const all = Object.entries(state.features);
        if (changing && !state.features[changing]) return start(null);
        none.hidden = all.length > 0;
        fillRows(all.map(([at, has]) => [at, has, at === changing]));
        // An attribute is in one of them at most.
        const taken = new Set(all.filter(([at]) => at !== changing).flatMap(([, has]) => has));
        const free = state.attributes.map((a) => a.name).filter((a) => !taken.has(a));
        for (const a of picked) if (!free.includes(a)) free.push(a);
        // What it has so far comes first.
        const has = new Set(state.features[changing]);
        free.sort((a, b) => has.has(b) - has.has(a));
        fillPicks(free.map((a) => [a, picked.has(a)]));
        name.disabled = !!changing;
        stop.hidden = gone.hidden = !changing;
      };
      return { draw };
    },
  },

  tempo: {
    name: "Tempo", about: "Tap the beat for effects", group: CUES, size: [300, 110],
    make(body) {
      const box = make("div", "beat");
      const tap = beatButton("Tap", "tap");
      const one = beatButton("Beat 1", "one");
      one.title = "Press on the first beat of the bar";
      const bpm = field("Beats per minute", { inputMode: "decimal", placeholder: "" });
      bpm.addEventListener("change", () => run(`tempo ${bpm.value.trim()}`));
      bpm.addEventListener("keydown", (event) => { if (event.key === "Enter") bpm.blur(); });
      const label = make("label", "", "BPM");
      label.prepend(bpm);
      box.append(tap, one, label);
      body.append(box);
      return {
        draw() { if (document.activeElement !== bpm) bpm.value = Number(state.tempo.toFixed(1)); },
        // Between two states the beat goes on by itself.
        frame(now) {
          const at = state.beat + (state.paused ? 0 : ((now - heard) / 60000) * state.tempo);
          tap.classList.toggle("on", at - Math.floor(at) < 0.25);
          one.classList.toggle("on", at - Math.floor(at) < 0.25 && Math.floor(at) % 4 === 0);
        },
      };
    },
  },

  speeds: {
    name: "Speed masters", about: "The tempo and beat of each speed master, and where it has them from", group: CUES, size: [560, 440],
    // With none of these on, all are shown.
    choose: Array.from({ length: 10 }, (_, i) => ({ id: `master${i + 1}`, type: "switch", name: `Only ${i + 1}` })),
    make: speedMasters,
  },

  jump: {
    name: "Jump button", about: "Leads to a page or an area", group: WAY, size: [220, 90], bare: true,
    make(body, o) {
      const b = button("", () => jump(o.to), "jump");
      const t = target(o.to);
      if (t?.area) b.style.setProperty("--mark", mark(t.area.colour));
      b.append(make("span", "", o.text || t?.name || "Choose where to"));
      if (t?.area) b.append(make("small", "", t.page.name));
      body.append(b);
      return {};
    },
  },

  text: {
    name: "Text", about: "A note for yourself or the crew", group: WAY, size: [260, 80], bare: true,
    make(body, o) { body.append(make("p", "text", o.text || "Press Edit to write here")); return {}; },
  },


  users: {
    name: "Users", about: "Who is there, and give them a programmer. At this computer also add and remove them", group: WAY, size: [380, 420],
    make: usersPart,
  },

  backups: {
    name: "Backups", about: "How many backups follow, and when one is lost", group: WAY, size: [320, 60], bare: true,
    make(body) {
      const text = make("p", "text");
      body.append(text);
      return {
        draw() {
          const at = state.backups;
          const count = at && `${at.follow} backup${at.follow === 1 ? "" : "s"} follow${at.follow === 1 ? "s" : ""}`;
          const ready = state.backup_ready ? ` ${state.backup_ready}.` : "";
          const backups = !at ? "No backups can follow. Start Lumora with --offer." : at.lost ? `A backup is lost. ${count}.${ready}` : `${count}.${ready}`;
          // main take is typed in the terminal, so there is no button for it.
          setText(text, state.main_waits ? `${state.main_waits}. ${backups}` : backups);
          const warn = Boolean(state.main_waits) || Boolean(at?.lost) || Boolean(state.backup_ready?.includes("NOT"));
          for (const name of ["controls-note", "controls-warn"]) text.classList.toggle(name, warn);
        },
      };
    },
  },

  networks: {
    name: "Networks", about: "Each network that is sent on, and what is wrong with it", group: WAY, size: [420, 110], bare: true,
    make(body) {
      const rows = make("div");
      const note = make("p", "text");
      // Off and on are typed at the computer, so there is no button for them.
      const seen = button("Seen", () => ask("networks"));
      body.append(rows, note, seen);
      const filledRows = filled(rows, ({ text, warn }) => {
        const row = make("p", "text", text);
        if (warn) for (const name of ["controls-note", "controls-warn"]) row.classList.add(name);
        return row;
      });
      return {
        draw() {
          const at = state.networks;
          filledRows((at?.list ?? []).map((n) => {
            const sends = n.off ? "OFF, turned off here" : !n.works ? "DOES NOT WORK" : n.sends ? "sends" : "sends nothing now";
            const problem = n.problem ? `last problem: ${n.problem}` : "no problem";
            const heard = n.heard === null ? "" : n.heard ? ". The backup is heard on it" : ". No backup is heard on it";
            return { text: `Network ${n.number}, ${n.address}: ${sends}, ${problem}${heard}`, warn: n.off || !n.works };
          }));
          setText(note, !at ? "Nothing is sent." : at.list.length < 2 ? "" : `network 1 off or network 2 off tries the other one alone. ${at.note}.`);
          seen.hidden = !at?.unseen || Boolean(state.you);
        },
      };
    },
  },

  command: {
    name: "Command line", about: "For those who like to type", group: WAY, size: [420, 40], bare: true,
    make(body) {
      const line = field("Command", { className: "command", placeholder: "f 1 thru 12", spellcheck: false, autocapitalize: "off" });
      line.addEventListener("keydown", (event) => {
        const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
        if (step && typed.length) {
          event.preventDefault();
          typedAt = Math.min(typed.length, Math.max(0, typedAt + step));
          line.value = typed[typedAt] ?? "";
        }
        // Unlike in the terminal, an empty line is not Go.
        if (event.key !== "Enter" || !line.value.trim()) return;
        const text = line.value.trim();
        if (typed[typed.length - 1] !== text) typed.push(text);
        typedAt = typed.length;
        line.value = "";
        send([text], null, "typed");
      });
      body.append(line);
      return {};
    },
  },
};
const typed = [];
let typedAt = 0;

// -- parts of plugins ------------------------------------------------------------
// Such a part is a page in a frame that can reach nothing but this script, see
// part.js. Lumora itself checks what its plugin may do. The type of a part is
// "plugin:NAME/ID", so a Lumora that does not know it keeps it.

const PLUGINS = "Plugins";
const pluginType = (p, part) => `plugin:${p.name}/${part.id}`;

/** All that are installed, as in `parts`. */
const pluginParts = () => state.installed.flatMap((p) => (p.parts ?? []).map((part) => [pluginType(p, part), { ...pluginPart(pluginType(p, part)), about: part.about || `From ${p.name}` }]));

function pluginPart(type) {
  const [, plugin, id] = /^plugin:([^/]+)\/(.+)$/.exec(type) ?? [];
  if (!plugin) return null;
  const now = () => state.installed.find((p) => p.name === plugin);
  const part = now()?.parts?.find((q) => q.id === id);
  return {
    name: part?.name ?? plugin,
    group: PLUGINS,
    size: part?.size,
    bare: part?.bare,
    choose: part?.choose,
    why() {
      const p = now();
      if (!p) return `The plugin ${plugin} is not installed.`;
      if (!p.on) return `The plugin ${plugin} is off. Turn it on under Plugins.`;
      if (p.state === "stopped") return `The plugin ${plugin} has stopped. Plugins says why.`;
      return p.parts?.some((q) => q.id === id) ? null : `The plugin ${plugin} does not have this part any more.`;
    },
    make: (body, o) => pluginFrame(body, plugin, id, part.name, o.own ?? {}),
  };
}

const frames = new Map(); // the window of each, to what is behind it
addEventListener("message", (event) => {
  // Who it is follows from the window, whatever it says.
  if (event.data?.lumora === 1) frames.get(event.source)?.(event.data);
});

function pluginFrame(body, plugin, id, name, own) {
  const e = Object.assign(make("iframe", "frame"), { title: name, src: `part/${plugin}/${id}` });
  e.sandbox = "allow-scripts allow-forms";
  body.append(e);
  for (const w of frames.keys()) if (w.closed) frames.delete(w);
  let ready = false;
  let wantsUnits = false;
  let wantsCues = false;
  let wantsTimelines = false;
  let wantsGeometry = false;
  let geometry = null;
  let geometryUnits = null;
  let told = "";
  let units = null;
  let cues = null;
  let turn = state.installed.find((q) => q.name === plugin)?.turn;
  const give = (now) => e.contentWindow?.postMessage({ lumora: 1, now }, "*");
  const draw = () => {
    const p = state.installed.find((q) => q.name === plugin);
    if (p.turn !== turn) {
      // It was turned on again, and may be another version.
      turn = p.turn;
      ready = false;
      e.src = `part/${plugin}/${id}`;
    }
    if (!ready) return;
    const now = {
      plugin: { name: plugin, may: p.may, running: p.state === "running" },
      own, settings: {}, shows: null, ...state.parts[plugin],
      ...Object.fromEntries(["master", "blackout", "freeze", "tempo", "beat", "paused", "sending"].map((key) => [key, state[key]])),
      lists: state.lists.map(({ id: at, number, name: called, colour, note, tags, active, cue, cue_name, level, can_go, chosen: with_, follow_left }) => ({ number: at, shown: number, name: called, colour, note, tags, active, cue, cue_name, level, can_go, chosen: with_, follow_left })),
    };
    if (wantsTimelines) {
      now.timelines = state.timelines;
      now.transport = state.transport;
      now.opened = state.opened;
    }
    if (wantsCues) {
      const all = state.lists.flatMap((l) => cuesOf(l).map((c) => ({ list: l.id, id: c.id, number: c.number, name: c.name, colour: c.colour, note: c.note, tags: c.tags, current: c.current, next: c.next })));
      const text = JSON.stringify(all);
      // Together with the lists, so that they never tell different things.
      if (text !== cues) now.cues = all;
      cues = text;
    }
    const { cues: fresh, ...rest } = now;
    const text = JSON.stringify(rest);
    if (text !== told || fresh) give(now);
    told = text;
    if (wantsGeometry && geometryUnits !== state.units) {
      geometryUnits = state.units;
      const placed = state.units.filter(u => u.place).map(({ id, number, place, selected, cells }) => {
        const centres = (cells || []).filter(c => c.centre).map(c => [c.number, ...c.centre]);
        return { id, number, place, selected, ...(centres.length ? { centres } : {}) };
      });
      const encoded = JSON.stringify(placed);
      if (encoded !== geometry) give({ geometry: placed });
      geometry = encoded;
    }
    if (!wantsUnits || units === state.units) return;
    units = state.units;
    give({ units: units.map(({ number, selected, levels }) => ({ number, selected, levels })) });
  };
  frames.set(e.contentWindow, (message) => {
    if (message.hello) {
      ready = true;
      wantsUnits ||= message.units === true;
      wantsCues ||= message.cues === true;
      wantsTimelines ||= message.timelines === true;
      wantsGeometry ||= message.geometry === true;
      geometry = geometryUnits = null;
      told = "";
      units = cues = null;
      draw();
    }
    // Nothing on the canvas does anything while it is edited.
    if (body.inert) return;
    if (message.set && typeof message.set === "object") wish(plugin, { set: message.set });
    // It was pressed, and needs no keys. So they are for the canvas again.
    if (message.back && document.activeElement === e) { e.blur(); window.focus(); }
    if (message.do !== undefined) wish(plugin, { do: message.do });
  });
  return { draw };
}

// What plugins want, one request at a time for each. A setting that changes
// faster than that only goes with its latest value.
const wishes = new Map();
const MOST_WISHES = 20;
async function wish(plugin, what) {
  if (!wishes.has(plugin)) wishes.set(plugin, { waiting: [], busy: false });
  const mine = wishes.get(plugin);
  const last = mine.waiting.at(-1);
  if (what.set && last?.set && last.do === undefined) Object.assign(last.set, what.set);
  else if (mine.waiting.length < MOST_WISHES) mine.waiting.push(what);
  else say(`${plugin} wants too much at once. Some of it was left out.`, true);
  if (mine.busy) return;
  mine.busy = true;
  while (mine.waiting.length) {
    let error;
    try {
      const response = await fetch("part", { method: "POST", body: JSON.stringify({ plugin, ...mine.waiting.shift() }) });
      error = response.ok ? (await response.json()).error : `${plugin}: Lumora did not understand its part.`;
    } catch {
      mine.waiting.length = 0;
      error = "Not sent. Lumora is not answering.";
    }
    if (error) say(error, true);
  }
  mine.busy = false;
}
