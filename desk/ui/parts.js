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

/** A fader from 0 to `most`. `lines` turns its position into commands. */
function upright(name, key, most, lines, show = percent) {
  const e = make("div", "fader");
  const track = make("div", "track");
  const fill = make("i");
  const out = make("span");
  track.append(fill, out);
  e.append(track, make("b", "", name));
  Object.assign(track, { tabIndex: 0, role: "slider", ariaLabel: name, ariaOrientation: "vertical", ariaValueMin: 0, ariaValueMax: most });
  let now = 0;
  let allowed = true;
  const place = (value, text = show(value)) => {
    now = value;
    const height = `${(value / most) * 100}%`;
    if (fill.style.height !== height) fill.style.height = height;
    if (out.textContent !== text) out.textContent = text;
    track.ariaValueNow = Math.round(value);
    track.ariaValueText = text;
  };
  const put = (value, gesture) => {
    if (!allowed) return say("Select units first.", true);
    place(value);
    send(lines(value), gesture, key);
  };
  const step = most > 100 ? 1 : 0.1;
  const round = (v) => Number((Math.round(v / step) * step).toFixed(1));
  const hand = dragging(track, (_, y, gesture) => put(round((1 - y) * most), gesture));
  let keys = null; // holding a key down is one gesture
  track.addEventListener("keydown", (event) => {
    const up = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }[event.key];
    if (!up) return;
    event.preventDefault();
    keys ??= newGesture();
    hand.keep();
    put(Math.min(most, Math.max(0, now + up * (event.shiftKey ? 10 : 1))), keys);
  });
  track.addEventListener("keyup", () => { keys = null; });
  return {
    e,
    free: hand.free,
    set(value, { text, held = false, off = false } = {}) {
      allowed = !off;
      e.classList.toggle("held", held);
      e.classList.toggle("off", off);
      if (hand.free()) place(value, off ? "" : text);
    },
  };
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

/** Rebuild what is in `e` only when it changed, so that buttons do not vanish
 *  under a finger. */
function filled(e, build) {
  let shown;
  return (data) => {
    const text = JSON.stringify(data);
    if (text === shown) return false;
    shown = text;
    e.replaceChildren(...data.map(build));
    return true;
  };
}

const button = (text, action, name = "") => {
  const b = make("button", name, text);
  b.type = "button";
  b.addEventListener("click", action);
  return b;
};
const signed = (name, text, action) => {
  const b = button("", action);
  b.append(symbol(name), text);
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

const theList = (o) => state.lists.find((l) => l.number === (o.list ?? 1));
// Those of the list that is worked with have a place of their own in the state.
const cuesOf = (l) => l.cues ?? state.cues;
const cueWords = (c) => `${c.number}${c.name ? ` ${c.name}` : ""}`;

/** Buttons with names, and a field to make another one. */
function named(body, word, first, lines, empty) {
  const box = make("div", "many");
  const all = make("div", "tiles");
  const form = make("form");
  const name = field(`New ${word}`, { maxLength: 60 });
  form.append(name, make("button", "", "Save"));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!name.value.trim()) return say(`Give the ${word} a name first.`, true);
    run(`${word} ${name.value.trim()}`);
    name.value = "";
  });
  box.append(all, form);
  body.append(box);
  const fill = filled(all, (n) => {
    if (n === null) return make("p", "none", empty);
    const own = first.find(([text]) => text === n);
    return button(own ? own[0] : n, () => run(own ? own[1] : lines(n)));
  });
  return (names) => fill([...first.map(([text]) => text), ...names, ...(first.length || names.length ? [] : [null])]);
}

const LIGHT = "Lights and values";
const CUES = "Cues";
const WAY = "Find your way";

const parts = {
  units: {
    name: "Units", about: "Every lamp, with its light. Select here", group: LIGHT, size: [760, 320],
    make(body, o) {
      const box = make("div", "units");
      body.append(box);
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
          if (!units.length) box.append(make("p", "none", "No units yet. Patch some first."));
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
      const fill = filled(box, ([name, snap]) => {
        const f = snap
          ? upright(title(name), name, 255, (v) => [`${name} dmx ${v}`], (v) => `dmx ${v}`)
          : upright(title(name), name, 100, (v) => [`${name} ${v}`]);
        faders.set(name, f);
        return f.e;
      });
      let last = "";
      return {
        draw() {
          const all = state.attributes.filter((a) => a.available).sort((a, b) => place(a) - place(b));
          const names = all.map((a) => [a.name, a.snap]);
          if (JSON.stringify(names) !== last) {
            last = JSON.stringify(names);
            faders = new Map();
            fill(names);
          }
          const off = !state.selection.length;
          for (const a of all)
            faders.get(a.name).set(a.snap ? a.value >> 8 : (a.value / FULL) * 100, { off, held: a.programmer, text: a.mixed ? "mixed" : undefined });
        },
      };
    },
  },

  position: {
    name: "Position", about: "Pan and tilt in one field", group: LIGHT, size: [300, 300],
    make(body) {
      const p = pad("position", "Pan and tilt", "pad", (x, y) => [`pan ${(x * 100).toFixed(2)}`, `tilt ${((1 - y) * 100).toFixed(2)}`]);
      body.append(p.e);
      return { draw() {
        p.e.classList.toggle("off", !state.selection.length || !POSITION.some(attribute));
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

  presets: {
    name: "Presets", about: "Colours, positions and looks as buttons", group: LIGHT, size: [300, 260],
    make(body) {
      const draw = named(body, "preset", [], (n) => `use ${n}`, "No presets yet. Set some values, and save them here.");
      return { draw: () => draw(state.presets) };
    },
  },

  groups: {
    name: "Groups", about: "Select many at once", group: LIGHT, size: [300, 200],
    make(body) {
      const draw = named(body, "group", [["All", "f all"], ["None", "f none"]], (n) => `f ${n}`);
      return { draw: () => draw(state.groups.map((g) => g.name)) };
    },
  },

  programmer: {
    name: "Set by hand", about: "Clear the values, undo and redo", group: LIGHT, size: [300, 110],
    make(body) {
      const box = make("div", "tiles");
      const clear = button("Clear", () => run("clear"));
      box.append(clear, signed("undo", "Undo", () => run("undo")), signed("redo", "Redo", () => run("redo")));
      body.append(box);
      return { draw() {
        clear.disabled = !state.programmer;
        setText(clear, state.programmer ? `Clear ${state.programmer} value${state.programmer === 1 ? "" : "s"}` : "Clear");
      } };
    },
  },

  cues: {
    name: "Cues", about: "The cues of one list. Press one to go to it", group: CUES, size: [340, 320], list: true,
    make(body, o) {
      const all = make("ol", "cues");
      const none = make("p", "none", "No cues yet.");
      body.append(all, none);
      const fill = filled(all, ([number, name, time]) => {
        const row = make("li");
        const b = button("", () => run(`c ${number} ${o.list}`));
        b.append(make("b", "", number), make("div", "", name ?? ""), make("span", "", time));
        row.append(b);
        return row;
      });
      let current = null;
      return { draw() {
        const cues = cuesOf(theList(o));
        const time = (c) => duration(...(c.time ?? [state.default_time, state.default_time, 0]));
        if (fill(cues.map((c) => [c.number, c.name, time(c)]))) current = null;
        none.hidden = cues.length > 0;
        cues.forEach((c, i) => {
          const b = all.children[i].firstChild;
          b.classList.toggle("now", c.current);
          b.classList.toggle("next", c.next);
          if (!c.current || current === c.number) return;
          // Bring the new cue into sight, with one before and one after.
          current = c.number;
          const row = all.children[i];
          const least = row.offsetTop + row.offsetHeight * 2 - body.clientHeight + 16;
          body.scrollTop = Math.min(Math.max(body.scrollTop, least), Math.max(0, row.offsetTop - row.offsetHeight));
        });
      } };
    },
  },

  go: {
    name: "Go", about: "Go, back, pause and release for one list. Make it as big as you like", group: CUES, size: [420, 150], list: true,
    make(body, o) {
      const box = make("div", "playback");
      const order = (word) => () => run(`${word} ${o.list}`);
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

  level: {
    name: "Level", about: "How bright one list is", group: CUES, size: [100, 300], list: true,
    make(body, o) {
      const f = upright("Level", `level ${o.list}`, 100, (v) => [`level ${v} ${o.list}`]);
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
        // The list first, because an edit is for the list that is worked with.
        const c = called();
        if (c) send([`list ${o.list}`, `delete cue ${c.number}`], newGesture());
        number.value = "";
      });
      const row = make("div");
      row.append(store, remove);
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
      };
      number.addEventListener("input", draw);
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const lines = [`list ${o.list}`, `store ${wanted()}`];
        if (name.value.trim()) lines.push(`name ${wanted()} ${name.value.trim()}`);
        send(lines, newGesture());
        number.value = name.value = "";
      });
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
