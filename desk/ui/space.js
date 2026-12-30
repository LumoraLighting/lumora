"use strict";
// The part "3D": the floor, the placed lamps with their beams, and the targets,
// drawn on a canvas. X is to the right, Y upstage and Z up, in metres.

// Which way the camera looks: `yaw` turns it about Z and `pitch` tips it down.
// From the front it is where the audience is, from the side at the right and
// looking to the left, so upstage is on the right. From above upstage is up.
const SPACE_VIEWS = [["Front", 0, 0], ["Side", -Math.PI / 2, 0], ["Top", 0, Math.PI / 2]];
const SPACE_FIRST = [-0.45, 0.45];
// The lowest the camera goes, a little under the floor.
const SPACE_LOW = -0.15;
// A pointer that moves less than this on the screen is a press and not a drag.
const SPACE_SLOP = 6;
// How near to the middle of a lamp a press must be, in pixels.
const SPACE_REACH = 16;
// Lamps drawn closer than this to each other are on the same spot.
const SPACE_SAME = 4;
// The view is of at least so many metres, so one lamp has floor around it.
const SPACE_LEAST = 4;
// No beam is drawn longer than this, in metres, also one that comes down far away.
const SPACE_FAR = 60;
// With more lamps than this they are drawn smaller and simpler, and only the
// selected ones have their number.
const SPACE_MANY = 150;
const [SPACE_OUT, SPACE_IN] = [0.2, 20];
// The picture of a programmer is asked for this long after the last answer, or
// this many times as long as that answer took, whichever is longer, so that a
// big rig is not kept busy with pictures. It is not shown any more when the next
// one is this late. In milliseconds.
const SPACE_EVERY = 250;
const SPACE_SHARE = 5;
const SPACE_OLD = 2000;

/** What is shown. Everything comes from here: the units, with `place`, `beam`,
 *  `levels`, `cells` and `selected` as the state has them, and the targets.
 *  With the `picture` of a programmer, the light and the beams are those of the
 *  picture, and a unit that it does not have, or all with `null`, is dark. */
function spaceFeed(picture) {
  if (picture === undefined) return { units: state.units, targets: state.targets };
  const dark = { dimmer: 0 };
  const of = new Map(picture?.units.map((u) => [u.number, u]));
  const units = state.units.map((u) => {
    const then = of.get(u.number);
    const cells = u.cells.map((c) => ({ ...c, levels: then?.cells.find((d) => d.number === c.number)?.levels ?? dark }));
    return { ...u, levels: then?.levels ?? dark, beam: then?.beam, cells };
  });
  return { units, targets: state.targets };
}

const spaceHand = (p) => [p.number, p.name].filter(Boolean).join(" ");

/** The colour of the light of a unit, and how much there is from 0 to 1, by the
 *  same rules as the plan has. One with cells has one beam, with what its cells
 *  give together. */
function spaceLight(u) {
  if (!u.cells.length) return { colour: colourOf(u.levels), level: (u.levels.dimmer ?? 0) / FULL };
  const sum = [0, 0, 0];
  let all = 0;
  for (const cell of u.cells) {
    const level = ((u.levels.dimmer ?? FULL) / FULL) * ((cell.levels.dimmer ?? FULL) / FULL);
    colourOf(cell.levels).match(/\d+/g).forEach((v, i) => { sum[i] += v * level; });
    all += level;
  }
  return { colour: `rgb(${sum.map((v) => Math.round(v / (all || 1))).join(" ")})`, level: all / u.cells.length };
}

const spaceAdd = (a, b, far = 1) => [a[0] + b[0] * far, a[1] + b[1] * far, a[2] + b[2] * far];
const spaceDot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const spaceCross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];

/** How far a beam goes from `from` in the direction `way`: to the floor, or
 *  `miss` metres if it does not come down on it. */
const spaceLength = (from, way, miss) => (from[2] >= 0 && way[2] < -1e-3 ? Math.min(SPACE_FAR, from[2] / -way[2]) : miss);

/** The lamps and targets to draw, with the ends of the beams. */
function spaceScene({ units, targets }) {
  const placed = units.filter((u) => u.place);
  const many = placed.length > SPACE_MANY;
  const lamps = placed.map((u) => ({
    number: u.number,
    at: [u.place.x, u.place.y, u.place.z],
    beam: u.beam ?? null,
    zoom: "zoom" in u.levels ? u.levels.zoom / FULL : null,
    wheel: (u.levels.colour_wheel_1 ?? 0) > 0 || (u.levels.colour_wheel_2 ?? 0) > 0,
    selected: u.selected ? "true" : u.cells.some((c) => c.selected) ? "mixed" : "false",
    ...spaceLight(u),
  }));
  const marks = targets.map((t) => ({ at: [t.x, t.y, t.z], name: t.name || `Target ${t.number}`, colour: t.colour }));

  // What the view is fitted to. The view moves only when these move, not with
  // the beams, which may move all the time.
  const points = [...lamps.flatMap(({ at }) => [at, [at[0], at[1], 0]]), ...marks.map((t) => t.at)];
  if (!points.length) points.push([0, 0, 0]);
  const low = [0, 1, 2].map((i) => points.reduce((v, p) => Math.min(v, p[i]), Infinity));
  const high = [0, 1, 2].map((i) => points.reduce((v, p) => Math.max(v, p[i]), -Infinity));
  const middle = low.map((v, i) => (v + high[i]) / 2);
  const size = Math.max(SPACE_LEAST, high[0] - low[0], high[1] - low[1], high[2] - low[2]);
  for (const i of [0, 1]) {
    if (high[i] - low[i] >= SPACE_LEAST) continue;
    for (const by of [-SPACE_LEAST / 2, SPACE_LEAST / 2]) points.push(middle.map((v, k) => (k === i ? v + by : v)));
  }

  // The beam as a cone. Its width follows zoom, and is only a sketch of it, as
  // the state does not say the angle.
  const miss = Math.min(20, Math.max(SPACE_LEAST, size));
  const round = many ? 8 : 20;
  for (const lamp of lamps) {
    if (!lamp.beam) continue;
    const way = lamp.beam;
    const far = spaceLength(lamp.at, way, miss);
    lamp.end = spaceAdd(lamp.at, way, far);
    if (lamp.level <= 0) continue;
    const half = ((lamp.zoom === null ? 8 : 2 + 14 * lamp.zoom) * Math.PI) / 180;
    let one = spaceCross(way, Math.abs(way[2]) < 0.99 ? [0, 0, 1] : [1, 0, 0]);
    const long = Math.hypot(...one);
    one = one.map((v) => v / long);
    const two = spaceCross(way, one);
    lamp.rim = Array.from({ length: round }, (_, i) => {
      const a = (i / round) * 2 * Math.PI;
      const edge = [0, 1, 2].map((k) => way[k] * Math.cos(half) + (one[k] * Math.cos(a) + two[k] * Math.sin(a)) * Math.sin(half));
      return spaceAdd(lamp.at, edge, spaceLength(lamp.at, edge, far / Math.cos(half)));
    });
    // A beam that comes down leaves a spot on the floor.
    lamp.spot = lamp.rim.every((p) => Math.abs(p[2]) < 1e-6);
  }

  // The floor covers the rig and the middle of the stage, in squares of a metre
  // or more.
  const floor = [0, 1].map((i) => [Math.floor(Math.min(low[i], 0)) - 1, Math.ceil(Math.max(high[i], 0)) + 1]);
  const step = Math.max(1, Math.ceil(Math.max(...floor.map(([a, b]) => b - a)) / 40));

  // Where the light comes to when the view is fitted is taken in too, unless it
  // is so far out that the rig would get small.
  const lit = lamps.flatMap((l) => l.rim ?? []).filter((p) => p.every((v, i) => Math.abs(v - middle[i]) <= size));

  return { lamps, marks, points, lit, middle, floor, step, many, key: JSON.stringify([lamps.map((l) => l.at), marks.map((t) => t.at)]) };
}

/** The corners around all of `points`, which are [x, y]. */
function spaceHull(points) {
  const sorted = [...points].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const turns = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const half = (all) => {
    const out = [];
    for (const p of all) {
      while (out.length > 1 && turns(out.at(-2), out.at(-1), p) <= 0) out.pop();
      out.push(p);
    }
    out.pop();
    return out;
  };
  return [...half(sorted), ...half(sorted.reverse())];
}

/** The camera for a canvas of `w` by `h`. `frame` is what it was fitted to and
 *  from where, so that turning and zooming do not move the lamps otherwise. */
function spaceCamera({ yaw, pitch, zoom, shift }, frame, w, h) {
  const axes = (a, b) => {
    const to = [Math.sin(a) * Math.cos(b), Math.cos(a) * Math.cos(b), -Math.sin(b)];
    const right = [Math.cos(a), -Math.sin(a), 0];
    return [right, spaceCross(right, to), to];
  };
  const focal = 1.8 * Math.max(w, h);
  const [halfW, halfH] = [Math.max(20, w / 2 - 26), Math.max(20, h / 2 - 22)];
  // Far enough away to see all of it, from where it was fitted.
  const fitted = axes(...frame.from);
  let away = SPACE_LEAST;
  for (const p of frame.points) {
    const q = spaceAdd(p, frame.middle, -1);
    const [x, y, z] = fitted.map((a) => spaceDot(a, q));
    away = Math.max(away, (Math.abs(x) * focal) / halfW - z, (Math.abs(y) * focal) / halfH - z, 1 - z);
  }
  const seen = axes(yaw, pitch);
  const near = away * 0.05;
  /** Where a point is as the camera sees it: right, up and away. */
  const eye = (p) => {
    const q = spaceAdd(p, frame.middle, -1);
    return [spaceDot(seen[0], q), spaceDot(seen[1], q), away + spaceDot(seen[2], q)];
  };
  /** On the canvas, for one that is in front of the camera. */
  const flat = ([x, y, d]) => [w / 2 + shift[0] + (x * focal * zoom) / d, h / 2 + shift[1] - (y * focal * zoom) / d];
  // Where the line from `a` to `b`, one on each side, goes through the nearest
  // that the camera sees.
  const cut = (a, b) => a.map((v, i) => v + ((b[i] - v) * (near - a[2])) / (b[2] - a[2]));
  return {
    /** The place and distance, or nothing if it is behind the camera. */
    at(p) {
      const q = eye(p);
      return q[2] < near ? null : [...flat(q), q[2]];
    },
    /** The corners, on the canvas, of what is in front of the camera of a shape. */
    shape(points) {
      const all = points.map(eye);
      return all.flatMap((p, i) => {
        const q = all[(i + 1) % all.length];
        const kept = p[2] < near ? [] : [p];
        if (p[2] < near !== q[2] < near) kept.push(cut(p, q));
        return kept;
      }).map(flat);
    },
    /** Adds the line from `a` to `b` to the path, as far as it is in front. */
    line(g, a, b) {
      let [p, q] = [eye(a), eye(b)];
      if (p[2] < near && q[2] < near) return;
      if (p[2] < near) p = cut(p, q);
      if (q[2] < near) q = cut(q, p);
      g.moveTo(...flat(p));
      g.lineTo(...flat(q));
    },
  };
}

/** Draw the scene, and say where each lamp came to be, for presses. */
function spacePaint(g, scene, camera) {
  const style = getComputedStyle(g.canvas);
  const theme = (name) => style.getPropertyValue(name).trim();
  const [text, muted, line, dots, dark, font] = ["--text", "--muted", "--line", "--dots", "--dark", "--font"].map(theme);
  const stroke = (colour, width, alpha = 1) => {
    Object.assign(g, { strokeStyle: colour, lineWidth: width, globalAlpha: alpha });
    g.stroke();
  };
  const fill = (colour, alpha = 1) => {
    Object.assign(g, { fillStyle: colour, globalAlpha: alpha });
    g.fill();
  };
  const path = (points) => {
    g.beginPath();
    points.forEach((p, i) => (i ? g.lineTo(p[0], p[1]) : g.moveTo(p[0], p[1])));
    g.closePath();
  };
  const circle = ([x, y], r) => {
    g.beginPath();
    g.arc(x, y, r, 0, 2 * Math.PI);
  };
  const words = (word, x, y, colour, align = "center") => {
    Object.assign(g, { fillStyle: colour, globalAlpha: 1, textAlign: align, textBaseline: "middle" });
    g.fillText(word, x, y);
  };
  g.font = `${style.getPropertyValue("--size")} ${font}`;

  // The floor, with the lines through the middle of the stage a little stronger.
  const { floor: [[left, right], [front, back]], step } = scene;
  const lines = (from, to, draw) => {
    for (let v = Math.ceil(from / step) * step; v <= to; v += step) draw(v);
  };
  g.beginPath();
  lines(left, right, (x) => camera.line(g, [x, front, 0], [x, back, 0]));
  lines(front, back, (y) => camera.line(g, [left, y, 0], [right, y, 0]));
  stroke(dots, 1);
  g.beginPath();
  camera.line(g, [0, front, 0], [0, back, 0]);
  camera.line(g, [left, 0, 0], [right, 0, 0]);
  stroke(line, 1.5);
  for (const [word, y] of [["Upstage", back + 0.4 * step], ["Audience", front - 0.4 * step]]) {
    const p = camera.at([scene.middle[0], y, 0]);
    if (p) words(word, p[0], p[1], muted);
  }

  // Light adds up where beams cross.
  // With many lamps only where they come to the floor and the lines are drawn,
  // as hundreds of cones hide each other and are slow.
  g.globalCompositeOperation = "lighter";
  const weak = scene.many ? 0.5 : 1;
  for (const lamp of scene.lamps) {
    if (!lamp.rim) continue;
    const rim = camera.shape(lamp.rim);
    if (!scene.many) {
      // The sides too, so that no edge of the cone is lost where it is cut.
      path(spaceHull([...rim, ...lamp.rim.flatMap((p) => camera.shape([lamp.at, p]))]));
      fill(lamp.colour, 0.04 + 0.22 * lamp.level);
    }
    if (!lamp.spot) continue;
    path(rim);
    fill(lamp.colour, (0.08 + 0.42 * lamp.level) * weak);
  }
  for (const lamp of scene.lamps) {
    if (!lamp.end) continue;
    g.beginPath();
    camera.line(g, lamp.at, lamp.end);
    // A dark lamp shows faintly where it points.
    if (lamp.level > 0) stroke(lamp.colour, 1.5, 0.3 + 0.7 * lamp.level);
    else {
      g.setLineDash([4, 4]);
      stroke(muted, 1, scene.many ? 0.2 : 0.4);
      g.setLineDash([]);
    }
  }
  g.globalCompositeOperation = "source-over";

  for (const target of scene.marks) {
    const p = camera.at(target.at);
    if (!p) continue;
    const colour = target.colour ? theme(`--mark-${((target.colour - 1) % MARKS) + 1}`) : text;
    // Where it is over the floor.
    g.beginPath();
    camera.line(g, target.at, [target.at[0], target.at[1], 0]);
    stroke(colour, 1, 0.5);
    g.beginPath();
    g.moveTo(p[0] - 6, p[1] - 6);
    g.lineTo(p[0] + 6, p[1] + 6);
    g.moveTo(p[0] + 6, p[1] - 6);
    g.lineTo(p[0] - 6, p[1] + 6);
    stroke(colour, 2);
    words(target.name, p[0], p[1] - 14, colour);
  }

  // The farthest first, so that the nearest is on top.
  const spots = scene.lamps.map((lamp) => ({ lamp, p: camera.at(lamp.at) })).filter((s) => s.p);
  spots.sort((a, b) => b.p[2] - a.p[2]);
  const r = scene.many ? 4 : 7;
  for (const { lamp, p } of spots) {
    circle(p, r);
    fill(dark);
    if (lamp.level > 0) fill(lamp.colour, 0.15 + 0.85 * lamp.level);
    if (lamp.wheel) g.setLineDash([3, 2]);
    stroke(lamp.wheel ? text : muted, 1.5);
    g.setLineDash([]);
    if (lamp.selected !== "false") {
      circle(p, r + 3);
      if (lamp.selected === "mixed") g.setLineDash([3, 3]);
      stroke(text, 2.5);
      g.setLineDash([]);
    }
  }
  for (const { lamp, p } of spots)
    if (!scene.many || lamp.selected !== "false") words(String(lamp.number), p[0] + r + 5, p[1] - r - 2, text, "left");
  g.globalAlpha = 1;
  return spots.map(({ lamp, p: [x, y, d] }) => ({ number: lamp.number, x, y, d }));
}

/** How each copy of the part is looked at, by its page and which of the 3D parts
 *  on it it is. So it stays when the layout is taken from Lumora or by Undo,
 *  which makes new objects of all of it. */
const spaceViews = new Map();

/** That this is not the live output, on the picture itself. */
function spaceWarn(g, words, w, h) {
  const style = getComputedStyle(g.canvas);
  const [text, font] = ["--text", "--font"].map((name) => style.getPropertyValue(name).trim());
  Object.assign(g, { strokeStyle: text, fillStyle: text, lineWidth: 2, globalAlpha: 1, font: `${style.getPropertyValue("--size")} ${font}`, textAlign: "left", textBaseline: "top" });
  g.setLineDash([8, 6]);
  g.strokeRect(3, 3, w - 6, h - 6);
  g.setLineDash([]);
  g.fillText(words, 10, 10, w - 20);
}

function spacePart(body, o) {
  const on = pageOf(o); // not the open one, if it is pinned
  const key = `${on.id} ${on.parts.filter((q) => q.type === o.type).indexOf(o)}`;
  // `hand` is the programmer that is shown, or nothing for the light now.
  // `busy` while a picture is on its way, and `next` is when to ask again. They
  // are here so that a part that is made anew does not ask twice at once.
  if (!spaceViews.has(key)) spaceViews.set(key, { yaw: SPACE_FIRST[0], pitch: SPACE_FIRST[1], zoom: 1, shift: [0, 0], from: SPACE_FIRST, frame: null, hand: null, busy: false, next: 0 });
  const look = spaceViews.get(key);
  const whole = make("div", "space");
  const chooser = make("select");
  chooser.ariaLabel = "Which light is shown";
  const choices = filled(chooser, ([value, text]) => Object.assign(make("option", "", text), { value }));
  const warning = make("p", "places-about");
  warning.role = "status";
  const tools = make("div", "row");
  const box = make("div", "space-box");
  const canvas = make("canvas");
  const label = "The lamps and their beams in 3D. Drag to turn, and press a lamp to select it";
  box.append(canvas);
  const about = make("p", "places-about");
  const buttons = SPACE_VIEWS.map(([name, yaw, pitch]) => {
    const b = button(name, () => {
      Object.assign(look, { yaw, pitch, zoom: 1, shift: [0, 0], from: [yaw, pitch] });
      changed();
    });
    b.title = `See it from the ${name.toLowerCase()}, all of it`;
    tools.append(b);
    return { b, yaw, pitch };
  });
  whole.append(chooser, warning, tools, box, about);
  body.append(whole);

  let seen = false; // on the screen
  let feed = []; // what the scene was made of
  let scene = null;
  let spots = []; // where the lamps were drawn
  let drawn = ""; // the size and sharpness of what is on the canvas
  let dirty = true;
  const pointers = new Map();
  // Of the programmer that is shown.
  let picture = null; // what came last, while it is not too old
  let failed = ""; // why there is none
  let gone = ""; // why it is the light now again
  let round = 0; // goes up with each choice, so that late answers do not count

  /** Show the light of `hand`, or the light now. */
  function choose(hand) {
    look.hand = hand;
    // One that is on its way is still waited for.
    [picture, failed, look.next] = [null, "", 0];
    round += 1;
  }
  function lose() {
    gone = `Programmer ${spaceHand(look.hand)} is gone or has another name. This is the light now.`;
    choose(null);
  }
  chooser.addEventListener("change", () => {
    const p = state.programmers.find((p) => String(p.number) === chooser.value);
    gone = "";
    choose(p ? { number: p.number, name: p.name, opened: state.opened } : null);
    draw();
  });

  /** The choices, and in words what is shown. Also while the canvas is not in sight. */
  function tell() {
    const worked = state.programmers.find((p) => p.chosen);
    const each = (p) => [String(p.number), `Programmer ${spaceHand(p)}${p.on ? "" : ", paused"}${p.chosen ? ", worked in" : ""}`];
    choices([["", "The light now"], ...state.programmers.map(each)]);
    chooser.value = look.hand ? String(look.hand.number) : "";
    // Nothing is shown in place of a picture that is not there.
    canvas.style.visibility = look.hand && !picture ? "hidden" : "";
    canvas.ariaLabel = look.hand ? `Not the live output. ${label}` : label;
    let words = gone;
    if (look.hand) {
      const name = spaceHand(look.hand);
      words = !picture ? `Not the live output. ${failed || `Waiting for programmer ${name}.`}`
        : [`Not the live output: programmer ${name} over the light now.`,
          picture.effects ? "Its effects are not run." : "",
          picture.still ? "A running effect is left out where this programmer changes what it moves." : "",
          picture.wait > 1000 ? `Lumora is slow, so this is asked for only every ${Math.round(picture.wait / 1000)} s.` : "",
          state.blackout ? "Blackout is on." : "",
          worked && worked.number !== look.hand.number ? `A press selects for programmer ${spaceHand(worked)}, which is worked in, not for this one.` : ""].filter(Boolean).join(" ");
    }
    warning.hidden = !words;
    setText(warning, words);
  }

  async function ask() {
    const [mine, sent] = [round, performance.now()];
    look.busy = true;
    // How long to leave Lumora alone, by how long it took, also to fail.
    const pause = () => Math.max(SPACE_EVERY, SPACE_SHARE * (performance.now() - sent));
    let wait;
    try {
      const response = await fetch(`programmer/${look.hand.number}`, { signal: AbortSignal.timeout(SPACE_OLD) });
      if (!response.ok) throw new Error(response.status);
      const news = await response.json();
      wait = pause();
      // One for an earlier choice does not count.
      if (mine === round) {
        if (news.error) throw new Error(news.error);
        if (news.name !== look.hand.name) lose();
        else {
          const text = JSON.stringify(news);
          if (picture?.text !== text) picture = { ...news, text };
          Object.assign(picture, { wait, until: performance.now() + wait + SPACE_OLD });
          failed = "";
        }
      }
    } catch (e) {
      wait ??= pause();
      if (mine === round) {
        picture = null;
        failed = `No picture of programmer ${spaceHand(look.hand)}: Lumora did not give one.`;
        console.warn(e);
      }
    }
    look.busy = false;
    // After another choice, ask for that at once.
    if (mine === round) look.next = performance.now() + wait;
    draw();
  }

  function changed() {
    dirty = true;
    for (const { b, yaw, pitch } of buttons) b.ariaPressed = look.yaw === yaw && look.pitch === pitch;
  }
  changed();

  /** A state has come, or the canvas is in sight again. Nothing is done while it is not. */
  function draw() {
    if (look.hand) {
      const now = state.programmers.find((p) => p.number === look.hand.number);
      // Also another show, which has programmers with the same numbers.
      if (!now || now.name !== look.hand.name || state.opened !== look.hand.opened) lose();
    }
    tell();
    if (!seen) return;
    const from = [state.units, state.targets, look.hand, picture];
    if (from.every((v, i) => v === feed[i])) return;
    feed = from;
    const now = spaceFeed(look.hand ? picture : undefined);
    scene = spaceScene(now);
    const placed = scene.lamps.length;
    const loose = now.units.length - placed;
    box.hidden = !placed && !scene.marks.length && !pointers.size;
    about.hidden = !loose && placed > 0;
    setText(about, !placed ? "No unit has a place yet. Select units and type X, Y and Z in Places."
      : `${loose === 1 ? "1 unit has" : `${loose} units have`} no place, and ${loose === 1 ? "is" : "are"} not shown.`);
    dirty = true;
  }

  /** Each frame of the screen. It paints only when there is something new, and
   *  asks for the picture of a programmer only while it is in sight. */
  function paint() {
    if (look.hand) {
      const now = performance.now();
      if (picture && now > picture.until) {
        picture = null;
        draw();
      }
      // `draw` can have gone back to the light now.
      if (look.hand && seen && !look.busy && now >= look.next) ask();
    }
    if (!seen || !scene) return;
    const [w, h] = [canvas.clientWidth, canvas.clientHeight];
    if (!w || !h) return;
    // As many dots as the screen has there, at any zoom of the desk.
    const sharp = Math.min((devicePixelRatio || 1) * view.z, 4096 / Math.max(w, h));
    const size = `${w} ${h} ${sharp}`;
    if (!dirty && size === drawn) return;
    // While a pointer is down the view does not move to fit a changed rig.
    if (!look.frame || (!pointers.size && look.frame.key !== scene.key) || look.frame.from !== look.from)
      look.frame = { key: scene.key, points: [...scene.points, ...scene.lit], middle: scene.middle, from: look.from };
    if (size !== drawn) [canvas.width, canvas.height] = [Math.max(1, Math.round(w * sharp)), Math.max(1, Math.round(h * sharp))];
    drawn = size;
    dirty = false;
    const g = canvas.getContext("2d");
    g.setTransform(canvas.width / w, 0, 0, canvas.height / h, 0, 0);
    g.clearRect(0, 0, w, h);
    spots = spacePaint(g, scene, spaceCamera(look, look.frame, w, h));
    if (look.hand) spaceWarn(g, `Not live: programmer ${spaceHand(look.hand)}`, w, h);
  }

  new IntersectionObserver((all) => {
    seen = all.at(-1).isIntersecting;
    if (seen && state) draw();
  }).observe(whole);
  new ResizeObserver(() => { dirty = true; }).observe(canvas);

  /** Where a pointer is on the canvas, in its own pixels, and how much the desk is zoomed. */
  const within = (event) => {
    const r = canvas.getBoundingClientRect();
    const zoomed = r.width / canvas.offsetWidth || 1;
    return [(event.clientX - r.left) / zoomed, (event.clientY - r.top) / zoomed, zoomed];
  };
  /** The lamp at a press: the one with the nearest middle, or the one in front
   *  of those that are drawn on the same spot as it. */
  const lampAt = (event) => {
    const [x, y, zoomed] = within(event);
    const reach = Math.max(SPACE_REACH, SPACE_REACH / zoomed);
    const far = (s) => Math.hypot(s.x - x, s.y - y);
    const near = spots.filter((s) => far(s) <= reach).sort((a, b) => far(a) - far(b));
    const same = near.filter((s) => Math.hypot(s.x - near[0].x, s.y - near[0].y) < SPACE_SAME);
    return same.sort((a, b) => a.d - b.d)[0]?.number ?? null;
  };
  /** Closer by `by`, so that what is at `x`, `y` stays there. */
  const closer = (by, x, y) => {
    const zoom = Math.min(SPACE_IN, Math.max(SPACE_OUT, look.zoom * by));
    const k = zoom / look.zoom;
    const [cx, cy] = [canvas.clientWidth / 2, canvas.clientHeight / 2];
    look.shift = [x - cx - (x - cx - look.shift[0]) * k, y - cy - (y - cy - look.shift[1]) * k];
    look.zoom = zoom;
    changed();
  };

  let press = null; // the lamp under the first finger, while it may still be a press
  canvas.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || pointers.size > 1) return;
    canvas.setPointerCapture(event.pointerId);
    // A second finger is no wish to select.
    press = pointers.size ? null : { number: lampAt(event), x: event.clientX, y: event.clientY };
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY, far: false });
  });
  canvas.addEventListener("pointermove", (event) => {
    const mine = pointers.get(event.pointerId);
    if (!mine) return;
    if (!mine.far && Math.hypot(event.clientX - mine.x, event.clientY - mine.y) < SPACE_SLOP) return;
    const [dx, dy] = [event.clientX - mine.x, event.clientY - mine.y];
    const other = [...pointers].find(([id]) => id !== event.pointerId)?.[1];
    if (other) {
      const [x, y] = within({ clientX: (event.clientX + other.x) / 2, clientY: (event.clientY + other.y) / 2 });
      const apart = (px, py) => Math.hypot(px - other.x, py - other.y) || 1;
      closer(apart(event.clientX, event.clientY) / apart(mine.x, mine.y), x, y);
    } else {
      // What is nearest follows the pointer.
      look.yaw += dx / 150;
      look.pitch = Math.min(Math.PI / 2, Math.max(SPACE_LOW, look.pitch + dy / 150));
      changed();
    }
    press = null;
    Object.assign(mine, { x: event.clientX, y: event.clientY, far: true });
  });
  canvas.addEventListener("pointerup", (event) => {
    if (!pointers.has(event.pointerId) || !press) return;
    const { number, x, y } = press;
    press = null;
    if (number === null || Math.hypot(event.clientX - x, event.clientY - y) >= SPACE_SLOP) return;
    // Another client may have unpatched it while it was held.
    if (!state.units.some((u) => u.number === number && u.place)) return;
    pick(number, event.shiftKey);
    if (whyBox) askWhy(number);
  });
  for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) canvas.addEventListener(end, (event) => {
    if (end !== "pointerup" && pointers.has(event.pointerId)) press = null;
    // The rig may have changed while it was held.
    if (pointers.delete(event.pointerId)) dirty = true;
  });
  // The wheel, and a pinch on a trackpad, are for this view and not for the desk.
  canvas.addEventListener("wheel", (event) => {
    event.preventDefault();
    event.stopPropagation();
    const delta = event.deltaY * (event.deltaMode === 1 ? 16 : 1);
    const [x, y] = within(event);
    closer(Math.exp(-delta / (event.ctrlKey || event.metaKey ? 100 : 400)), x, y);
  }, { passive: false });
  // A long press with a finger is not a wish for a menu.
  canvas.addEventListener("contextmenu", (event) => event.preventDefault());

  return { draw, frame: paint };
}
