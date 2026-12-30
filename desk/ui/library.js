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

// -- drawings -----------------------------------------------------------------
// The same sums as engine/src/library.rs and engine/src/effects.rs, so that a
// drawing shows what the engine does. A change there has to be made here too.

const ONE = 10000; // 1 of a shape
/** The ready-made shapes, as `effect N set shape` names them. */
const readyShape = (() => {
  const of = (smooth, points) => ({ smooth, points: points.map(([x, y]) => ({ x: Math.round(x * ONE), y: Math.round(y * ONE) })) });
  const turn = (at) => of(true, Array.from({ length: 16 }, (_, i) => at(i / 16, (i / 16) * 2 * Math.PI)));
  return {
    linear: {
      sine: turn((part, a) => [2 * part - 1, Math.sin(a)]),
      triangle: of(false, [[-1, 0], [-0.5, 1], [0.5, -1]]),
      square: of(false, [[-1, 1], [0, 1], [0, -1], [1, -1]]),
      "saw up": of(false, [[-1, -1], [1, 1]]),
      "saw down": of(false, [[-1, 1], [1, -1]]),
    },
    around: {
      circle: turn((_, a) => [Math.sin(a), Math.cos(a)]),
      "figure-eight": turn((_, a) => [Math.sin(a), Math.sin(2 * a)]),
      square: of(false, [[-1, 1], [1, 1], [1, -1], [-1, -1]]),
      line: of(false, [[-1, 0], [1, 0]]),
    },
  };
})();
const sameShape = (a, b) => a.smooth === b.smooth && a.points.length === b.points.length
  && a.points.every((p, i) => p.x === b.points[i].x && p.y === b.points[i].y);

function hermite(t, from, out, to, into) {
  const t2 = t * t, t3 = t2 * t;
  return (2 * t3 - 3 * t2 + 1) * from + (t3 - 2 * t2 + t) * out + (-2 * t3 + 3 * t2) * to + (t3 - t2) * into;
}
const inOne = (v) => Math.min(1, Math.max(-1, v));
/** x and y after this part of the cycle, with the same time between points. */
function shapeAround({ points, smooth }, part) {
  const n = points.length;
  const along = part * n;
  const i = Math.floor(along) % n;
  const t = along - Math.floor(along);
  const [a, b, c, d] = [i + n - 1, i, i + 1, i + 2].map((k) => points[k % n]);
  return ["x", "y"].map((of) => {
    const [before, from, to, after] = [a, b, c, d].map((p) => p[of] / ONE);
    if (!smooth) return from + (to - from) * t;
    return inOne(hermite(t, from, (to - before) / 2, to, (after - from) / 2));
  });
}
/** y after this part of the cycle, with x as the time. */
function shapeOver({ points, smooth }, part, end) {
  const n = points.length;
  const x = end ? 1 : 2 * part - 1;
  const passed = points.filter((p) => p.x / ONE < x || (!end && p.x / ONE === x)).length;
  const at = (k) => [points[k % n].x / ONE + 2 * Math.floor(k / n) - 2, points[k % n].y / ONE];
  const from = passed + n - 1;
  const a = at(from), b = at(from + 1);
  const h = b[0] - a[0];
  const t = h > 0 ? (x - a[0]) / h : 0;
  if (!smooth) return a[1] + (b[1] - a[1]) * t;
  const slope = (k) => {
    const before = at(k - 1), here = at(k), after = at(k + 1);
    const left = here[0] - before[0], right = after[0] - here[0];
    if (left > 1e-12 && right > 1e-12) return (after[1] - before[1]) / (left + right);
    if (right > 1e-12) return (after[1] - here[1]) / right;
    return left > 1e-12 ? (here[1] - before[1]) / left : 0;
  };
  return inOne(hermite(t, a[1], slope(from) * h, b[1], slope(from + 1) * h));
}

const u64 = (n) => BigInt.asUintN(64, n);
function mix(x) {
  x = u64(x + 0x9e3779b97f4a7c15n);
  x = u64((x ^ (x >> 30n)) * 0xbf58476d1ce4e5b9n);
  x = u64((x ^ (x >> 27n)) * 0x94d049bb133111ebn);
  return x ^ (x >> 31n);
}
const drawn = (seed, turn, place, purpose) =>
  Number(mix(mix(mix(mix(BigInt(seed)) ^ BigInt(turn)) ^ BigInt(place)) ^ BigInt(purpose)) >> 11n) / 2 ** 53;
/** Where `place` of `n` is in the random order of this turn. */
function randomPlace(seed, turn, place, n) {
  const key = mix(mix(u64(~BigInt(seed))) ^ BigInt(turn));
  const all = BigInt(n);
  let at = BigInt(place) % all;
  for (let round = 0n; round < 64n; round++) {
    const d = mix(key ^ round);
    const partner = (((d * all) >> 64n) + all - at) % all;
    if (mix(d ^ ((1n << 32n) | (at > partner ? at : partner))) >> 63n) at = partner;
  }
  return Number(at);
}

/**
 * The level of a channel of a random effect for a group, as a function of the
 * cycles since the start. null when a run of `cycles` is over. `base` is what is
 * under the effect.
 */
function channelLevel(c, name, seed, group, base = 32768, cycles = Infinity) {
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(name)) hash = Math.imul(hash ^ byte, 0x01000193) >>> 0;
  const kept = new Map();
  const draw = (turn, what) => {
    const key = `${turn} ${what}`;
    if (!kept.has(key)) kept.set(key, drawn(seed, turn, group, (Math.imul(hash, 8) + what) >>> 0));
    return kept.get(key);
  };
  const [RATE, DELAY, LOW, HIGH, RATIO] = [0, 1, 2, 3, 4];
  const part = (percent) => percent / 100;
  let rate = 1;
  if (!c.cycle.Beats) {
    const by = part(c.speed_variance) * (2 * draw(0, RATE) - 1);
    rate = by < 0 ? 1 / (1 - by) : 1 + by;
  }
  const delay = (k) => (part(c.phase_variance) * draw(k, DELAY)) / 2;
  const lowOf = (k) => c.low + part(c.low_variance) * draw(k, LOW) * (c.high - c.low);
  const value = (v) => Math.min(65535, Math.max(0, (c.moves ? base : 0) + v));
  return (turns) => {
    const at = turns * rate - c.phase / 360 + 1e-9;
    const whole = Math.floor(at);
    const found = at >= 0 ? (at - whole < delay(whole) ? whole - 1 : whole) : -1;
    if (found < 0) return value(lowOf(0));
    const k = Math.min(found, cycles - 1);
    const last = k + 1 >= cycles;
    const into = at - (k + delay(k));
    if (last && into >= 1) return null;
    const length = last ? 1 : Math.min(1, 1 + delay(k + 1) - delay(k));
    const gone = 100 * Math.min(1, into / length);
    const from = lowOf(k), to = lowOf(k + 1);
    const top = c.high - part(c.high_variance) * draw(k, HIGH) * (c.high - Math.max(from, to));
    const vary = part(c.ratio_variance) * (2 * draw(k, RATIO) - 1);
    const down = c.attack + Math.max(0, Math.min(c.ratio * (1 + vary), 100 - c.attack - c.decay));
    if (gone < c.attack) return value(from + ((top - from) * gone) / c.attack);
    if (gone < down) return value(top);
    if (gone < down + c.decay) return value(top + ((to - top) * (gone - down)) / c.decay);
    return value(to);
  };
}

/** How many groups `places` lamps make, and that of the lamp at `place`. */
function groupOf(grouping, place, places) {
  const groups = grouping === "Spread" ? places : Math.min(places, grouping.Of);
  return [groups, place % groups];
}
/** How far through the shape the lamp at `place` is when a cycle starts, once all of them run. */
function lampAlong(effect, place, places) {
  const [groups, group] = groupOf(effect.grouping, place, places);
  const seed = effect.seed === "New" ? 1 : effect.seed.Number;
  const position = effect.order === "Reverse" ? groups - 1 - group
    : effect.order === "Random" ? randomPlace(seed, 0, group, groups) : group;
  // With solo, those that wait stay where the shape ends.
  if (effect.trail === "Solo") return position === 0 ? [0, false] : [1, true];
  const behind = effect.trail === "Even" ? position / groups : (position * effect.trail.Percent) / 100;
  const here = 1e-9 - behind;
  return [here - Math.floor(here), false];
}

function drawing(tag, more = {}, text) {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(more)) e.setAttribute(name, value);
  if (text !== undefined) e.textContent = text;
  return e;
}
const path = (points) => points.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)} ${y.toFixed(1)}`).join("");

const DRAWN_LAMPS = 4;
/** The shape, which way it goes and where the first lamps are in it. */
function drawShape(svg, effect, places) {
  const { shape, moves } = effect.kind.Relative;
  const linear = Boolean(moves.Linear);
  const [width, height] = linear ? [320, 150] : [240, 240];
  svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
  svg.setAttribute("class", `picture ${linear ? "over" : "around"}`);
  // Of pan and tilt, or hue and saturation, the longer one fills the drawing.
  const [sx, sy] = linear ? [1, 1] : Object.values(Object.values(moves)[0]);
  const most = Math.max(sx, sy) || 1;
  const at = (part, end) => {
    if (linear) return [16 + part * (width - 32), height / 2 - shapeOver(shape, part, end) * (height / 2 - 18)];
    const [x, y] = shapeAround(shape, part);
    return [width / 2 + (x * sx * 100) / most, height / 2 - (y * sy * 100) / most];
  };
  svg.replaceChildren(
    drawing("path", { class: "axis", d: path([[8, height / 2], [width - 8, height / 2]]) }),
    drawing("path", { class: "axis", d: path([[linear ? 16 : width / 2, 8], [linear ? 16 : width / 2, height - 8]]) }),
    drawing("path", { class: "course", d: path(Array.from({ length: 401 }, (_, i) => at(i / 400))) }),
  );
  for (const part of [0.13, 0.38, 0.63, 0.88]) {
    const [x, y] = at(part), [nx, ny] = at(part + 0.004);
    if (x === nx && y === ny) continue;
    const turn = (Math.atan2(ny - y, nx - x) * 180) / Math.PI;
    svg.append(drawing("path", { class: "arrow", d: "M7 0L-5 -6L-5 6Z", transform: `translate(${x} ${y}) rotate(${turn})` }));
  }
  // Lamps at one place share a dot.
  const dots = new Map();
  for (let place = 0; place < Math.min(places, DRAWN_LAMPS); place++) {
    const [x, y] = at(...lampAlong(effect, place, places));
    const key = `${x.toFixed(0)} ${y.toFixed(0)}`;
    if (!dots.has(key)) dots.set(key, { x, y, lamps: [] });
    dots.get(key).lamps.push(place + 1);
  }
  for (const { x, y, lamps } of dots.values()) {
    svg.append(
      drawing("circle", { class: "lamp", cx: x, cy: y, r: 9 }),
      drawing("text", { x, y, class: "lamps" }, lamps.join(",")),
    );
  }
}

// -- a shape of one's own -------------------------------------------------------

/** How far the point `p` is from the straight line from `a` to `b`. */
function awayFrom(p, a, b) {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const along = dx || dy ? Math.min(1, Math.max(0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy))) : 0;
  return Math.hypot(p[0] - a[0] - along * dx, p[1] - a[1] - along * dy);
}
/**
 * At most `most` points of the line, those first that change its form the most,
 * and none that is less than `by` from where it goes anyway. The first and the
 * last one stay.
 */
function simpler(line, most, by) {
  if (line.length < 3) return line;
  // The point between `from` and `to` that is farthest from the straight line.
  const stretch = (from, to) => {
    let [far, at] = [0, 0];
    for (let i = from + 1; i < to; i++) {
      const d = awayFrom(line[i], line[from], line[to]);
      if (d > far) [far, at] = [d, i];
    }
    return { from, to, far, at };
  };
  const kept = new Set([0, line.length - 1]);
  const stretches = [stretch(0, line.length - 1)];
  while (kept.size < most) {
    let k = 0;
    for (let i = 1; i < stretches.length; i++) if (stretches[i].far > stretches[k].far) k = i;
    const { from, to, far, at } = stretches[k];
    if (far <= by) break;
    kept.add(at);
    stretches[k] = stretch(from, at);
    stretches.push(stretch(at, to));
  }
  return line.filter((_, i) => kept.has(i));
}
const MOST_POINTS = 64;
// A stroke that gets longer than the first is thinned to the second.
const [MOST_DRAWN, THINNED_DRAWN] = [1000, 500];
/** Whether a stroke is wide or high enough to be a shape, and not a tap. */
const isLine = (line) => [0, 1].some((c) => {
  const all = line.map((p) => p[c]);
  return all.length > 1 && Math.max(...all) - Math.min(...all) >= 0.1;
});
/**
 * A drawn line as the points of a shape, with x and y from -1 to 1. In a linear
 * shape x is the time. Around, the engine takes the same time from each point to
 * the next, so a long stretch gets more of them.
 */
function shapePoints(line, linear) {
  const most = linear ? MOST_POINTS : MOST_POINTS / 2;
  let kept = simpler(line, most, 0.02);
  if (linear) return kept;
  // The shape closes by itself, so an end at the start is not one more point.
  const apart = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
  if (kept.length > 2 && apart(kept[0], kept[kept.length - 1]) < 0.15) kept = kept.slice(0, -1);
  const next = (i) => kept[(i + 1) % kept.length];
  const step = kept.reduce((all, p, i) => all + apart(p, next(i)), 0) / (MOST_POINTS - kept.length);
  return kept.flatMap((a, i) => {
    const b = next(i);
    const parts = Math.max(1, Math.floor(apart(a, b) / step));
    return Array.from({ length: parts }, (_, k) => [0, 1].map((c) => a[c] + ((b[c] - a[c]) * k) / parts));
  });
}

/**
 * Lets a new shape be drawn in `svg`, in place of the one that is shown there.
 * `tell` gets the words for the command, and `over` is called when the drawing
 * is left, so that the shape is shown again.
 */
function shapePad(svg, note, tell, over) {
  let line = null; // what is drawn, or null while the shape is shown
  let pen = null; // the pointer that draws
  let linear = false;
  // How large the picture is, and how long 1 is in it, as `drawShape` has it.
  const frame = () => (linear ? { size: [320, 150], one: [144, 57] } : { size: [240, 240], one: [100, 100] });
  const place = ([x, y]) => {
    const { size, one } = frame();
    return [size[0] / 2 + x * one[0], size[1] / 2 - y * one[1]];
  };
  const show = () => {
    const [width, height] = frame().size;
    const upright = linear ? 16 : width / 2;
    svg.replaceChildren(
      drawing("path", { class: "axis", d: path([[8, height / 2], [width - 8, height / 2]]) }),
      drawing("path", { class: "axis", d: path([[upright, 8], [upright, height - 8]]) }),
      drawing("path", { class: "course", d: path(line.map(place)) }),
    );
    apply.disabled = pen !== null || !isLine(line);
  };
  const stop = () => {
    line = pen = null;
    svg.classList.remove("sketch");
    start.hidden = false;
    apply.hidden = cancel.hidden = true;
  };
  const leave = () => { stop(); over(); };
  const start = button("Draw", () => {
    line = [];
    pen = null;
    start.hidden = true;
    apply.hidden = cancel.hidden = false;
    svg.setAttribute("viewBox", `0 0 ${frame().size.join(" ")}`);
    svg.setAttribute("class", `picture sketch ${linear ? "over" : "around"}`);
    svg.setAttribute("aria-label", "Draw the shape here");
    setText(note, linear
      ? "Draw one line from left to right, which is one cycle."
      : "Draw one line. The effect goes along it and back to where it started.");
    show();
  });
  const apply = button("Apply", () => {
    const percent = (v) => Math.round(v * 10000) / 100;
    const points = shapePoints(line, linear);
    tell(`shape ${points.map(([x, y]) => `${percent(x)},${percent(y)}`).join(" ")}`);
    leave();
  });
  const cancel = button("Cancel", leave);
  const row = make("div", "row");
  row.append(start, apply, cancel);
  stop();

  const add = (event) => {
    const box = svg.getBoundingClientRect();
    const { size, one } = frame();
    const within = (v) => Math.min(1, Math.max(-1, v));
    let x = within((((event.clientX - box.left) / box.width) * size[0] - size[0] / 2) / one[0]);
    const y = within((size[1] / 2 - ((event.clientY - box.top) / box.height) * size[1]) / one[1]);
    const last = line[line.length - 1];
    if (last && linear) x = Math.max(x, last[0]);
    if (!last || Math.hypot(x - last[0], y - last[1]) > 0.005) line.push([x, y]);
    if (line.length > MOST_DRAWN) line = simpler(line, THINNED_DRAWN, 0);
  };
  svg.addEventListener("pointerdown", (event) => {
    if (!line || pen !== null || event.button !== 0) return;
    event.preventDefault();
    pen = event.pointerId;
    svg.setPointerCapture(pen);
    line = [];
    add(event);
    show();
  });
  svg.addEventListener("pointermove", (event) => {
    if (event.pointerId !== pen) return;
    add(event);
    show();
  });
  for (const end of ["pointerup", "pointercancel"]) svg.addEventListener(end, (event) => {
    if (event.pointerId !== pen) return;
    pen = null;
    // A stroke that the browser took over is not what was meant.
    if (end === "pointercancel") line = [];
    else add(event);
    // A press that hardly moved is no line.
    if (!isLine(line)) line = [];
    show();
  });
  return {
    row,
    stop,
    busy: () => line !== null,
    /** Which shapes are drawn. Another sort ends a drawing. */
    sort: (linearNow) => {
      if (line && linearNow !== linear) stop();
      linear = linearNow;
    },
  };
}

const DRAWN_CYCLES = 4;
const RANDOM_LAMPS = 3;
/** A few cycles of the first lamps for one channel, from the start. */
function drawChannel(svg, effect, name, channel) {
  const [width, height] = [320, 90];
  svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
  const x = (t) => (t / DRAWN_CYCLES) * width;
  const y = (v) => height - 4 - (v / 65535) * (height - 8);
  svg.replaceChildren(...Array.from({ length: DRAWN_CYCLES - 1 }, (_, i) =>
    drawing("path", { class: "axis", d: path([[x(i + 1), 0], [x(i + 1), height]]) })));
  const run = effect.run;
  const cycles = run.Cycles ?? Infinity;
  // A run for a time ends for all at once. With beats the tempo says when.
  const ends = run.Time && channel.cycle.Time ? run.Time / channel.cycle.Time : Infinity;
  const seed = effect.seed === "New" ? 1 : effect.seed.Number;
  for (let place = 0; place < RANDOM_LAMPS; place++) {
    // As with at least as many lamps as there are groups.
    const group = effect.grouping === "Spread" ? place : place % effect.grouping.Of;
    const level = channelLevel(channel, name, seed, group, 32768, cycles);
    const points = [];
    for (let i = 0; i <= 640; i++) {
      const t = (i / 640) * DRAWN_CYCLES;
      const v = t < ends ? level(t) : null;
      if (v === null) break;
      points.push([x(t), y(v)]);
    }
    if (points.length) svg.append(drawing("path", { class: `trace lamp${place + 1}`, d: path(points) }));
  }
}

/** The columns of the channels, by the names of `effect N set ATTRIBUTE ...`. */
const CHANNEL_COLUMNS = [
  ["speed", "Speed, BPM"], ["beats", "Beats"], ["master", "Master"],
  ["phase", "Phase, deg"], ["phase variance", "Phase var, %"],
  ["speed variance", "Speed var, %"],
  ["low", "Low, %"], ["low variance", "Low var, %"],
  ["high", "High, %"], ["high variance", "High var, %"],
  ["ratio", "Ratio, %"], ["ratio variance", "Ratio var, %"],
  ["attack", "Attack, %"], ["decay", "Decay, %"],
];
function channelText(c, property) {
  const short = (n) => String(Number(n.toFixed(2)));
  if (property === "speed") return c.cycle.Time ? short(60e6 / c.cycle.Time) : "";
  if (property === "beats") return c.cycle.Beats ? short(c.cycle.Beats.beats / 100) : "";
  if (property === "master") return c.cycle.Beats ? String(c.cycle.Beats.master) : "";
  if (property === "low" || property === "high") return String(Number(((c[property] / 65535) * 100).toFixed(1)));
  return String(c[property.replace(" ", "_")]);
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

  // -- a relative effect: its shape and scales, and a drawing of them --
  const relative = make("div", "relative");
  // A ready shape also ends a drawing.
  const shapeChoice = choice("Shape", [], (v) => {
    set(`shape ${v}`);
    redraw();
  });
  const fillShapes = filled(shapeChoice, ([value, text]) => new Option(text, value));
  const shaped = make("div", "general");
  const scales = new Map(); // name of a scale to its field
  const figure = drawing("svg", { role: "img" });
  const figureNote = make("p", "none");
  const redraw = () => {
    pad.stop();
    drawnAs = "";
    drawRelative(o.effect, false);
  };
  const pad = shapePad(figure, figureNote, (words) => tell(`effect ${o.number} ${words}`), redraw);
  relative.append(shaped, pad.row, figure, figureNote);
  let drawnAs = ""; // what the drawings were made from
  const drawRelative = (effect, fresh) => {
    const { shape, moves } = effect.kind.Relative;
    const [kind, of] = Object.entries(moves)[0];
    const ready = readyShape[kind === "Linear" ? "linear" : "around"];
    const is = Object.keys(ready).find((name) => sameShape(ready[name], shape)) ?? "";
    const options = Object.keys(ready).map((name) => [name, title(name.replace("-", " "))]);
    if (fillShapes(is ? options : [["", "Own points"], ...options])) delete shapeChoice.dataset.has;
    holds(shapeChoice, is, fresh);
    const names = Object.keys(of);
    if (fresh || [...scales.keys()].join() !== names.join()) {
      scales.clear();
      for (const key of names) scales.set(key, entry(`${title(key)} scale, %`, (v) => set(`scale ${key} ${v}`)));
      shaped.replaceChildren(shapeChoice.row, ...[...scales.values()].map((f) => f.row));
    }
    for (const [key, field] of scales) holds(field, String(Number(((of[key] / 65535) * 100).toFixed(1))), fresh);
    pad.sort(kind === "Linear");
    // What is being drawn stays until it is applied or left.
    if (pad.busy()) return;
    const places = state.selection.length > 1 ? state.selection.length : 8;
    const key = JSON.stringify([effect, places]);
    if (key === drawnAs) return;
    drawnAs = key;
    drawShape(figure, effect, places);
    const what = { Linear: "Left to right is one cycle, up and down the movement.", Focus: "Across is pan, up is tilt.", Colour: "Across is hue, up is saturation." }[kind];
    // With an order that changes, the first cycle starts them one by one, so no
    // one moment looks like this.
    const changes = effect.order === "Bounce" || effect.order === "Random";
    const unknown = effect.order === "Random" && effect.seed === "New" ? " Each start has another order, so this is only an example." : "";
    const moment = changes
      ? "placed to show only their order and spacing in the first cycle, not one moment. The order changes from cycle to cycle."
      : "when a cycle starts.";
    const label = `${what} Arrows show the direction. Numbers are the first lamps of ${places}${state.selection.length > 1 ? " selected" : ""}, ${moment}${unknown}`;
    setText(figureNote, label);
    figure.setAttribute("aria-label", `${title(is || "own")} shape. ${label}`);
  };

  // -- a random effect: a row for each channel, and a drawing of each --
  const random = make("div", "random");
  const table = make("table");
  const headRow = table.createTHead().insertRow();
  headRow.append(...["Channel", ...CHANNEL_COLUMNS.map(([, text]) => text), ""].map((text) => make("th", "", text)));
  const body = table.createTBody();
  const scroll = make("div", "channels");
  scroll.append(table);
  const channelRows = new Map(); // attribute to its row
  const newChannel = (name) => {
    const tr = make("tr");
    tr.append(make("th", "", title(name)));
    const tellChannel = (words) => tell(`effect ${o.number} ${words}`);
    const fields = CHANNEL_COLUMNS.map(([property, text]) => {
      const keep = (v) => tellChannel(`set ${name} ${property} ${v}`);
      const f = property === "master" ? choice(text, [], keep)
        : entry(text, keep, { size: 4, inputMode: property === "low" || property === "high" ? "text" : "decimal" });
      f.ariaLabel = `${title(name)} ${text}`;
      const td = make("td");
      td.append(f);
      tr.append(td);
      return { f, property, fill: property === "master" ? filled(f, ([value, words]) => new Option(words, value)) : null };
    });
    const remove = button("Remove", () => tellChannel(`remove ${name}`));
    remove.ariaLabel = `Remove the channel ${name}`;
    const td = make("td");
    td.append(remove);
    tr.append(td);
    const picture = make("figure");
    const svg = drawing("svg", { role: "img", class: "picture cycles" });
    picture.append(make("figcaption", "", title(name)), svg);
    return { tr, fields, remove, picture, svg, key: "", fresh: true };
  };
  const adding = make("div", "row adding");
  const more = choice("Attribute", []);
  more.ariaLabel = "Attribute of the new channel";
  const fillMore = filled(more, (a) => new Option(title(a), a));
  const addChannel = button("Add channel", () => tell(`effect ${o.number} add ${more.value}`));
  const another = button("Another random", () => {
    const was = o.effect.seed.Number;
    let next = was;
    while (next === was) next = 1 + Math.floor(Math.random() * 9999);
    set(`seed ${next}`);
  });
  adding.append(more.row, addChannel, another);
  const pictures = make("div", "pictures");
  const legend = make("p", "none legend");
  for (let n = 1; n <= RANDOM_LAMPS; n++) legend.append(make("span", `key lamp${n}`, `Lamp ${n}`));
  const randomNote = make("p", "none");
  random.append(scroll, adding, legend, pictures, randomNote);
  /** Rows come and go, but those that stay are not moved, so fields keep focus. */
  const drawRandom = (effect, fresh) => {
    const channels = effect.kind.Random;
    for (const [name, row] of channelRows) {
      if (!fresh && name in channels) continue;
      row.tr.remove();
      row.picture.remove();
      channelRows.delete(name);
    }
    const names = Object.keys(channels);
    names.forEach((name, i) => {
      if (channelRows.has(name)) return;
      const row = newChannel(name);
      channelRows.set(name, row);
      const after = names.slice(i + 1).find((n) => channelRows.has(n));
      body.insertBefore(row.tr, after ? channelRows.get(after).tr : null);
      pictures.insertBefore(row.picture, after ? channelRows.get(after).picture : null);
    });
    const masters = [["", "none"], ...state.speed_masters.map((m) => [String(m.number), m.name === null ? String(m.number) : `${m.number} ${m.name}`])];
    for (const [name, row] of channelRows) {
      const c = channels[name];
      for (const { f, property, fill } of row.fields) {
        if (fill?.(masters)) delete f.dataset.has;
        if (fill) f.disabled = !c.cycle.Beats;
        holds(f, channelText(c, property), row.fresh);
      }
      row.fresh = false;
      row.remove.disabled = names.length < 2;
      const key = JSON.stringify([c, effect.seed, effect.grouping, effect.run]);
      if (key === row.key) continue;
      row.key = key;
      drawChannel(row.svg, effect, name, c);
      row.svg.setAttribute("aria-label", `${title(name)}: ${DRAWN_CYCLES} cycles of ${RANDOM_LAMPS} lamps`);
    }
    const rest = state.attributes.filter((a) => a.moveable && !(a.name in channels)).map((a) => a.name);
    const was = more.value;
    if (fillMore(rest) && rest.includes(was)) more.value = was;
    addChannel.disabled = !rest.length;
    another.disabled = effect.seed === "New";
    const moving = Object.values(channels).some((c) => c.moves) ? " A channel that moves from what is under the effect is drawn around 50%." : "";
    const alike = effect.grouping !== "Spread" && effect.grouping.Of < RANDOM_LAMPS ? " Lamps of one group move alike, so their lines cover each other." : "";
    setText(randomNote, effect.seed === "New"
      ? `Only an example: each start takes a new random number. Choose "Same number" to see what will play.${alike}${moving}`
      : `The first ${DRAWN_CYCLES} cycles of each channel from the start, at a rate of 100%, with the random numbers of the engine.${alike}${moving}`);
  };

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
  e.append(top, general, relative, random, note, chart, tools);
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
    if (fresh) {
      pad.stop();
      drawnAs = "";
    }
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
    const isRandom = kind === "Random";
    for (const f of [time, beats, master, order]) f.row.hidden = isRandom;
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
    trail.row.hidden = kind === "Step" || isRandom;
    trailPercent.row.hidden = trail.row.hidden || typeof effect.trail === "string";
    holds(trail, typeof effect.trail === "string" ? effect.trail.toLowerCase() : "percent", fresh);
    holds(trailPercent, typeof effect.trail === "string" ? "" : String(effect.trail.Percent), fresh);
    build.row.hidden = negative.row.hidden = kind !== "Step";
    if (kind === "Step" && (fresh || settled())) [build.box.checked, negative.box.checked] = [of.build, of.negative];

    relative.hidden = kind !== "Relative";
    random.hidden = !isRandom;
    if (kind === "Relative") drawRelative(effect, fresh);
    // Fresh also drops the rows of another effect.
    if (isRandom || fresh) drawRandom(isRandom ? effect : { ...effect, kind: { Random: {} } }, fresh);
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
  const close = () => { o = null; drawnAs = ""; pad.stop(); };
  return { e, draw, close };
}

// -- the gel search, and the tools of a lighting designer ----------------------

const gelWords = (f) => `${f.number} ${f.name}`;

/** Book, search, order and swatches of the gel books, as this user has them.
 *  Choosing changes no light. All that comes from the books is set as text. */
function gelSearch() {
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
  let books;
  let listed;
  const draw = () => {
    const { gels } = state;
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
    const now = JSON.stringify([gels.book, gels.filters]);
    if (now !== listed) {
      listed = now;
      const all = gels.filters.map((f) => {
        const b = button("", () => run(`gels choose ${f.number}`));
        b.value = f.number;
        b.title = f.colour ? gelWords(f) : `${gelWords(f)}: no curve`;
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
  };
  return { top, swatches, draw };
}

// What goes in a command from a field must be one of these, and nothing else.
const A_VALUE = /^-?\d+(\.\d+)?(deg|k)?$/i;
const AN_AMOUNT = /^\d+(\.\d+)?$/;
const FAMILY_TOOLS = { color: "Colour", position: "Position", beam: "Beam", intensity: "Dimmer" };

/** The tools of one pending assignment, as the state gives them in `tools`: the
 *  gels for colour, the values of its attributes, effects and cue times. All
 *  they send is a preview, and Lumora decides what each user may do. */
function designerTools() {
  const e = make("div", "designer-tools");
  let r = null;
  const tell = (words) => { if (r?.tools) run(`delegate ${words}`); };
  const section = (name, ...inside) => {
    const s = make("section");
    s.ariaLabel = name;
    s.append(make("h3", "", name), ...inside);
    return s;
  };
  const amount = (input, what, shape = AN_AMOUNT) => {
    const text = input.value.trim();
    if (shape.test(text)) return text;
    say(`Give ${what} as a number.`, true);
    return null;
  };

  // -- gels, and the fader between most light and best match --
  const search = gelSearch();
  const chosen = make("p");
  chosen.role = "status";
  const gel = () => state.gels.chosen;
  const apply = button("Apply gel", () => {
    if (!gel()) return;
    tell(`gel ${r.id} ${gel().book} ${gel().number}`);
    fader.set(50);
  });
  const fader = slider("Brightest–Best match", "designer blend", { min: 0, max: 100, step: 1 },
    (n) => (r?.tools && gel() ? [`delegate blend ${r.id} ${n} ${gel().book} ${gel().number}`] : null),
    (n) => (n === 0 ? "Brightest" : n === 100 ? "Best match" : `${n}%`));
  const gelAct = make("div", "row");
  gelAct.append(apply, fader.e);
  const gels = section("Gels", search.top, search.swatches, chosen, gelAct,
    make("p", "about", "The fader does nothing for lamps with cyan, magenta and yellow flags."));

  // -- the values of the assigned attributes --
  const list = make("div", "designer-values");
  const values = section("Values", list);
  let rows = new Map(); // by attribute
  const rowOf = (name) => {
    const row = make("div", "designer-value");
    const f = slider(title(name), `designer ${name}`, { min: 0, max: 100, step: 0.1 },
      (v) => (r?.tools ? [`delegate set ${r.id} ${name} ${v}`] : null), (v) => `${Number(v.toFixed(1))}%`);
    const typed = field(`${title(name)} value`, { size: 8, placeholder: "50, 45deg" });
    const set = button("Set", () => {
      const value = amount(typed, "the value", A_VALUE);
      if (value === null) return;
      tell(`set ${r.id} ${name} ${value}`);
      typed.value = "";
    });
    set.ariaLabel = `Set ${title(name)}`;
    typed.addEventListener("keydown", (event) => { if (event.key === "Enter") set.click(); });
    row.append(f.e, typed, set);
    return { e: row, f };
  };

  // -- effects --
  const kind = make("select");
  kind.ariaLabel = "Effect";
  const on = make("select");
  on.ariaLabel = "Effect attribute";
  const size = field("Effect size, %", { size: 6, inputMode: "decimal" });
  const start = button("Start effect", () => {
    const n = amount(size, "the size");
    if (n === null) return;
    tell(`effect ${r.id} ${kind.value}${kind.value === "circle" ? "" : ` ${on.value}`} ${n}`);
  });
  const rate = field("Speed, BPM", { size: 6, inputMode: "decimal" });
  const setRate = button("Set speed", () => {
    const n = amount(rate, "the speed");
    if (n !== null) tell(`effect ${r.id} speed ${n}`);
  });
  const spread = field("Spread, %", { size: 6, inputMode: "decimal" });
  const setSpread = button("Set spread", () => {
    const n = amount(spread, "the spread");
    if (n !== null) tell(`effect ${r.id} spread ${n}`);
  });
  const stop = button("Stop effects", () => tell(`effect ${r.id} stop`));
  const startRow = make("div", "row");
  startRow.append(kind, on, size, start);
  const paceRow = make("div", "row");
  paceRow.append(rate, setRate, spread, setSpread, stop);
  const effects = section("Effects", startRow, paceRow);

  // -- cue times --
  const cue = make("select");
  cue.ariaLabel = "Cue for the times";
  const [up, down, delay] = ["Up, s", "Down, s", "Delay, s"].map((text) => field(text, { size: 6, inputMode: "decimal" }));
  const propose = button("Propose times", () => {
    if (!cue.value) return say("Choose a cue.", true);
    const first = amount(up, "the up time");
    if (first === null) return;
    const words = [first];
    if (down.value.trim() || delay.value.trim()) {
      const second = down.value.trim() ? amount(down, "the down time") : first;
      if (second === null) return;
      words.push(second);
    }
    if (delay.value.trim()) {
      const third = amount(delay, "the delay");
      if (third === null) return;
      words.push(third);
    }
    tell(`time ${r.id} ${cue.value} ${words.join(" ")}`);
  });
  const proposed = make("p", "about");
  const timeRow = make("div", "row");
  timeRow.append(cue, up, down, delay, propose);
  const times = section("Times", timeRow, proposed);

  e.append(gels, values, effects, times);
  let built = "";
  let cuesFor = ""; // the assignment that the cue was chosen for
  const fillCues = filled(cue, (n) => new Option(`Cue ${n}`, n));
  /** `request` is the chosen assignment, or nothing. */
  const draw = (request) => {
    r = request?.tools ? request : null;
    e.hidden = !r;
    if (!r) return;
    const now = JSON.stringify([r.id, r.family, r.attributes]);
    if (now !== built) {
      built = now;
      rows = new Map(r.attributes.map((name) => [name, rowOf(name)]));
      list.replaceChildren(...[...rows.values()].map((row) => row.e));
      setText(values.firstChild, FAMILY_TOOLS[r.family] ?? "Values");
      values.ariaLabel = values.firstChild.textContent;
      const kinds = ["wave", "ramp", "step", "chase"];
      if (["pan", "tilt"].every((a) => r.attributes.includes(a))) kinds.push("circle");
      kind.replaceChildren(...kinds.map((k) => new Option(title(k), k)));
      on.replaceChildren(...r.attributes.map((a) => new Option(title(a), a)));
      on.hidden = false;
      for (const input of [size, rate, spread, up, down, delay]) input.value = "";
      fader.set(50);
    }
    on.hidden = kind.value === "circle";
    gels.hidden = !r.tools.includes("gel");
    if (!gels.hidden) {
      search.draw();
      const is = gel();
      setText(chosen, is ? `Chosen: ${gelWords(is)}, from ${is.book}` : "No filter is chosen.");
      apply.disabled = fader.input.disabled = !is;
    }
    // Not older than what was sent.
    if (settled()) {
      for (const [name, row] of rows) {
        const level = r.values[name];
        row.f.set(level === null ? 0 : (level / FULL) * 100, level === null ? "–" : undefined);
      }
    }
    // The chosen cue stays when the cues change, and is cleared if it is gone.
    const was = cue.value;
    const same = cuesFor === r.id;
    cuesFor = r.id;
    if (fillCues(r.cues) || !same) cue.value = !same ? r.cues[0] ?? "" : r.cues.includes(was) ? was : "";
    setText(proposed, r.time
      ? `Proposed for cue ${r.time.cue ?? "(deleted)"}: up ${r.time.up} s, down ${r.time.down} s${r.time.delay == null ? "" : `, delay ${r.time.delay} s`}. The one who asked takes it with Done.`
      : "No cue changes until the one who asked takes the times with Done.");
  };
  kind.addEventListener("change", () => { on.hidden = kind.value === "circle"; });
  return { e, draw };
}
