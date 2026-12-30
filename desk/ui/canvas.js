"use strict";
// The canvas: pages without edges, on which parts can be put anywhere. The pages
// are saved with the show. What a part shows and does is in parts.js.

// Until something is changed, a show has these.
const FIRST = (() => {
  const part = (type, x, y, w, h, more) => ({ type, x, y, w, h, ...more });
  const area = (id, name, colour, x, y, w, h) => ({ id, name, colour, x, y, w, h });
  const main = { list: 1 };
  return [
    { id: "show", name: "Show", areas: [area("run", "Run the show", 3, 0, 0, 1240, 660), area("busk", "Busking", 1, 1360, 0, 1240, 660)], parts: [
      part("go", 30, 30, 560, 300, main), part("cues", 610, 30, 360, 300, main), part("level", 990, 30, 100, 300, main), part("tempo", 1110, 30, 100, 300),
      part("units", 30, 350, 940, 280), part("jump", 990, 350, 220, 85, { to: "busk" }), part("jump", 990, 447, 220, 85, { to: "values" }), part("jump", 990, 545, 220, 85, { to: "program" }),
      part("groups", 1390, 30, 330, 290), part("presets", 1390, 340, 330, 290), part("faders", 1740, 30, 510, 290), part("colour", 1740, 340, 250, 290), part("position", 2010, 340, 240, 290),
      part("programmer", 2270, 30, 300, 110), part("tempo", 2270, 160, 300, 110), part("jump", 2270, 360, 300, 80, { to: "effects" }), part("jump", 2270, 455, 300, 80, { to: "run" }), part("jump", 2270, 550, 300, 80, { to: "back", text: "Back" })] },
    { id: "program", name: "Program", areas: [area("select", "Select", 2, 0, 0, 900, 640), area("values", "Set values", 6, 1000, 0, 900, 640), area("cues", "Cues", 4, 0, 760, 900, 460), area("effects", "Effects", 1, 1000, 760, 900, 460), area("times", "Times and lists", 5, 0, 1360, 900, 540), area("cells", "Cells of LED bars", 3, 1000, 1360, 900, 540)], parts: [
      part("units", 30, 30, 840, 390), part("groups", 30, 440, 560, 170), part("jump", 610, 440, 260, 80, { to: "values" }), part("jump", 610, 530, 260, 80, { to: "cues" }),
      part("faders", 1030, 30, 460, 340), part("position", 1510, 30, 360, 340), part("colour", 1030, 390, 220, 220), part("presets", 1270, 390, 220, 220), part("programmer", 1510, 390, 360, 100), part("jump", 1510, 510, 170, 100, { to: "select" }), part("jump", 1700, 510, 170, 100, { to: "cues" }),
      part("effects", 1030, 790, 840, 280), part("jump", 1030, 1090, 260, 100, { to: "select" }), part("jump", 1310, 1090, 260, 100, { to: "values" }), part("tempo", 1590, 1090, 280, 100),
      part("times", 30, 1390, 500, 480, main), part("lists", 550, 1390, 320, 410), part("jump", 550, 1820, 320, 50, { to: "cues" }),
      part("cells", 1030, 1390, 840, 480),
      part("cues", 30, 790, 420, 400, main), part("store", 470, 790, 400, 140, main), part("go", 470, 950, 400, 120, main), part("command", 470, 1090, 400, 40), part("jump", 470, 1145, 190, 45, { to: "select" }), part("jump", 680, 1145, 190, 45, { to: "times" })] },
  ];
})();
const MARKS = 6; // in theme.css
const STEP = 10; // things are put on every tenth place
const [LEAST_W, LEAST_H] = [60, 40];
const FAR = 100000;
const [LEAST_ZOOM, MOST_ZOOM] = [0.1, 3];

const mark = (colour) => `var(--mark-${((colour - 1) % MARKS) + 1})`;
/** Marked with a colour, if it has one. */
function marked(e, colour) {
  e.classList.toggle("marked", Boolean(colour));
  if (colour) e.style.setProperty("--mark", mark(colour));
  else e.style.removeProperty("--mark");
}
const newId = () => Math.random().toString(36).slice(2, 12);
const copy = (value) => JSON.parse(JSON.stringify(value));

let pages = null;
let page = null;
let editing = false;
let chosen = null; // the part or area that is being changed
let shown = []; // of the parts on this page: what `make` gave
const kept = new Map(); // of the pinned parts: what was drawn, for the next page
const elements = new Map(); // of what is on this page
const view = { x: 0, y: 0, z: 1 };

// -- words from Lumora ----------------------------------------------------------

let quiet = 0;
function say(text, error, key) {
  // What a button did shows on the stage. Only an answer to typing is worth words.
  if (!text || (!error && key !== "typed" && key !== "here")) return;
  $("hint").textContent = $("hint").title = text;
  $("hint").classList.toggle("error", error);
  // An open menu covers the hint, so it has the answer too.
  for (const old of document.querySelectorAll(".menu .reply")) old.remove();
  const reply = make("p", `reply${error ? " error" : ""}`, text);
  document.querySelector(".menu:not(.master):not([hidden])")?.append(reply);
  clearTimeout(quiet);
  quiet = setTimeout(() => { $("hint").textContent = ""; reply.remove(); }, 9000);
}
const tell = (text) => say(text, false, "here");

// -- the pages, here and in the show ----------------------------------------------

let count = 0; // of the pages that are here
let unsaved = false;
let saving = false;
let holding = false; // something is being dragged
let history = [];

// A pinned part belongs to one page and is on all of them.
const pinned = () => pages.flatMap((q) => q.parts.filter((o) => o.pinned));
const pageOf = (o) => pages.find((q) => q.parts.includes(o));
/** What is on the page `on`, the pinned last so that they are on top on every page. */
const onPage = (on) => [...on.areas, ...on.parts.filter((o) => !o.pinned), ...pinned()];
/** All of a part but its place, in words that do not change with the order. */
const looks = (o) => JSON.stringify({ ...o, x: 0, y: 0 }, (_, v) =>
  (v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort()) : v));
/** Pinned parts that are as before stay the same objects in `next`, so that what
 *  is drawn for them stays, with a finger on it too. */
function keepPinned(next) {
  for (const q of next) {
    const old = pages?.find((p) => p.id === q.id)?.parts.filter((o) => o.pinned) ?? [];
    q.parts = q.parts.map((o) => {
      if (!o.pinned) return o;
      const like = old.filter((p) => looks(p) === looks(o));
      const same = like.find((p) => p.x === o.x && p.y === o.y) ?? like[0];
      if (!same) return o;
      old.splice(old.indexOf(same), 1);
      return Object.assign(same, { x: o.x, y: o.y });
    });
  }
  return next;
}

/** Take over pages that are newer than those here. */
function takePages() {
  if (saving || unsaved || holding || state.pages.count <= count) return;
  const first = pages === null;
  const now = copy(state.pages.pages.length ? state.pages.pages : FIRST);
  count = state.pages.count;
  history = [];
  if (JSON.stringify(now) === JSON.stringify(pages)) return;
  pages = keepPinned(now);
  const moved = !pages.some((q) => q.id === page?.id); // another show
  page = pages.find((q) => q.id === page?.id) ?? pages[0];
  chosen = null;
  show();
  if (first || moved) stand(page, page.areas[0]);
}

async function savePages() {
  unsaved = true;
  if (saving) return;
  saving = true;
  while (unsaved) {
    unsaved = false;
    let error;
    try {
      const response = await fetch("pages", { method: "POST", body: JSON.stringify({ known: count, pages }) });
      const result = response.ok ? await response.json() : { error: "Lumora did not take the change." };
      ({ error } = result);
      if (!error) ({ count } = result);
    } catch {
      error = "The change was not kept. Lumora is not answering.";
    }
    if (error) {
      // Go back to what Lumora has.
      unsaved = false;
      count = 0;
      say(error[0].toUpperCase() + error.slice(1), true);
    }
  }
  saving = false;
}

/** Change something on the pages, as one step for Undo. */
function change(action) {
  history.push(JSON.stringify(pages));
  if (history.length > 200) history.shift();
  action();
  savePages();
}

function undoCanvas() {
  if (!history.length) return;
  pages = keepPinned(JSON.parse(history.pop()));
  page = pages.find((q) => q.id === page.id) ?? pages[0];
  chosen = null;
  savePages();
  show();
}

function target(id) {
  if (id === "back") return { name: "Back" };
  for (const q of pages) {
    if (q.id === id) return { page: q, name: q.name };
    const area = q.areas.find((a) => a.id === id);
    if (area) return { page: q, area, name: area.name };
  }
  return null;
}

// -- looking around -----------------------------------------------------------------

function look() {
  const dots = 40 * view.z * (view.z < 0.5 ? 2 : 1);
  $("world").style.transform = `translate(${view.x}px, ${view.y}px) scale(${view.z})`;
  $("world").style.setProperty("--z", view.z);
  $("view").style.backgroundSize = `${dots}px ${dots}px`;
  $("view").style.backgroundPosition = `${view.x - dots / 2}px ${view.y - dots / 2}px`;
  placeTools();
}

const NAME = 44; // the height that the name above an area takes
/** The view that shows all of these. */
function fit(all) {
  const { clientWidth: w, clientHeight: h } = $("view");
  const above = (o) => o.y - ("colour" in o ? NAME : 0);
  const [x, y] = [Math.min(...all.map((o) => o.x)), Math.min(...all.map(above))];
  const [right, bottom] = [Math.max(...all.map((o) => o.x + o.w)), Math.max(...all.map((o) => o.y + o.h))];
  const edge = 14;
  const z = Math.max(LEAST_ZOOM, Math.min(2, (w - 2 * edge) / (right - x), (h - 2 * edge) / (bottom - y)));
  return { z, x: (w - (x + right) * z) / 2, y: (h - (y + bottom) * z) / 2 };
}
const EMPTY = { x: 40, y: 60, z: 1 }; // the view of a page with nothing on it
function everything(on) {
  const all = onPage(on);
  return all.length ? fit(all) : EMPTY;
}

let flight = 0;
const calm = matchMedia("(prefers-reduced-motion: reduce)");
/** Go there in one movement, so that it is easy to see where it is. */
function fly(to) {
  cancelAnimationFrame(flight);
  const from = { ...view };
  const start = performance.now();
  const time = calm.matches ? 0 : 260;
  const [cx, cy] = [$("view").clientWidth / 2, $("view").clientHeight / 2];
  const middle = (v) => [(cx - v.x) / v.z, (cy - v.y) / v.z];
  const [a, b] = [middle(from), middle(to)];
  const step = (now) => {
    const part = time ? Math.min(1, Math.max(0, (now - start) / time)) : 1;
    const e = 1 - (1 - part) ** 3;
    view.z = from.z * (to.z / from.z) ** e;
    view.x = cx - (a[0] + (b[0] - a[0]) * e) * view.z;
    view.y = cy - (a[1] + (b[1] - a[1]) * e) * view.z;
    look();
    if (part < 1) flight = requestAnimationFrame(step);
  };
  step(start);
}
/** Be there at once. */
function stand(on, area) {
  cancelAnimationFrame(flight);
  // With nothing of its own it opens as an empty page, whatever is pinned.
  const bare = !on.areas.length && !on.parts.length;
  Object.assign(view, area ? fit([area]) : bare ? { ...EMPTY } : everything(on));
  look();
}

const places = []; // to go back to
function go(to, area) {
  places.push({ page: page.id, view: { ...view } });
  if (places.length > 50) places.shift();
  if (to === page) return fly(area ? fit([area]) : everything(page));
  page = to;
  chosen = null;
  show();
  stand(page, area);
}
function goBack() {
  const last = places.pop();
  const to = last && pages.find((q) => q.id === last.page);
  if (!to) return tell("This is where you began.");
  if (to === page) return fly(last.view);
  page = to;
  chosen = null;
  show();
  Object.assign(view, last.view);
  look();
}
function jump(id) {
  const to = target(id);
  if (id === "back") goBack();
  else if (to) go(to.page, to.area);
  else say("Press Edit and choose where this button leads.", true);
}

function zoom(by, x = $("view").clientWidth / 2, y = $("view").clientHeight / 2) {
  cancelAnimationFrame(flight);
  const z = Math.min(MOST_ZOOM, Math.max(LEAST_ZOOM, view.z * by));
  view.x = x - ((x - view.x) * z) / view.z;
  view.y = y - ((y - view.y) * z) / view.z;
  view.z = z;
  look();
}

// The canvas can be held still during a show. That is for each screen.
const STILL = "lumora-still";
let still = localStorage.getItem(STILL) === "yes";
const held = () => still && !editing;

$("view").addEventListener("wheel", (event) => {
  const pinch = event.ctrlKey || event.metaKey;
  // A list under the pointer scrolls by itself.
  for (let e = event.target; e !== $("view") && !pinch; e = e.parentElement)
    if (getComputedStyle(e).overflowY === "auto" && (e.scrollHeight > e.clientHeight + 1 || (event.deltaX && e.scrollWidth > e.clientWidth + 1))) return;
  event.preventDefault();
  if (held()) return;
  const box = $("view").getBoundingClientRect();
  if (pinch) return zoom(Math.exp(-event.deltaY / 200), event.clientX - box.left, event.clientY - box.top);
  cancelAnimationFrame(flight);
  view.x -= event.deltaX;
  view.y -= event.deltaY;
  look();
}, { passive: false });

const fingers = new Map();
let slid = false;
$("view").addEventListener("pointerdown", (event) => {
  if (event.target !== $("view") && event.target !== $("world")) return;
  if (event.button === 2) return;
  closeAll();
  if (!fingers.size) slid = false;
  fingers.set(event.pointerId, [event.clientX, event.clientY]);
  $("view").setPointerCapture(event.pointerId);
});
$("view").addEventListener("pointermove", (event) => {
  const old = fingers.get(event.pointerId);
  if (!old) return;
  const now = [event.clientX, event.clientY];
  if (!slid && Math.hypot(now[0] - old[0], now[1] - old[1]) < 5) return;
  slid = true;
  fingers.set(event.pointerId, now);
  if (held()) return;
  cancelAnimationFrame(flight);
  $("view").classList.add("panning");
  const other = [...fingers].find(([id]) => id !== event.pointerId)?.[1];
  if (other) {
    const box = $("view").getBoundingClientRect();
    const apart = (p) => Math.hypot(p[0] - other[0], p[1] - other[1]) || 1;
    zoom(apart(now) / apart(old), (now[0] + other[0]) / 2 - box.left, (now[1] + other[1]) / 2 - box.top);
  }
  view.x += (now[0] - old[0]) / fingers.size;
  view.y += (now[1] - old[1]) / fingers.size;
  look();
});
for (const end of ["pointerup", "pointercancel"]) $("view").addEventListener(end, (event) => {
  if (!fingers.delete(event.pointerId)) return;
  if (!fingers.size) $("view").classList.remove("panning");
  if (slid || fingers.size || end === "pointercancel" || !editing) return;
  if (chosen) choose(null);
  else openPicker(event);
});
// What gets the focus from the keyboard must be in sight.
$("world").addEventListener("focusin", (event) => {
  if (!event.target.matches(":focus-visible")) return;
  const [e, box] = [event.target.getBoundingClientRect(), $("view").getBoundingClientRect()];
  if (e.left >= box.left && e.top >= box.top && e.right <= box.right && e.bottom <= box.bottom) return;
  view.x += (box.left + box.right - e.left - e.right) / 2;
  view.y += (box.top + box.bottom - e.top - e.bottom) / 2;
  look();
});

// -- the page -------------------------------------------------------------------------

const partOf = (o) => parts[o.type] ?? pluginPart(o.type) ?? { name: o.type };
function partTitle(o) {
  const { name, list } = partOf(o);
  if (!list) return name;
  const l = state.lists.find((q) => q.id === o.list);
  return `${name}: ${l ? listName(l) : "no list"}`;
}
const lay = (e, o) => Object.assign(e.style, { left: `${o.x}px`, top: `${o.y}px`, width: `${o.w}px`, height: `${o.h}px` });

function areaElement(o) {
  const e = make("section", "area");
  e.style.setProperty("--mark", mark(o.colour));
  const name = make("h2", "", o.name);
  e.append(name, make("i"), make("i"), make("i"), make("i"));
  return [e, name];
}

function partElement(o) {
  const kind = partOf(o);
  const e = make("section", kind.bare ? "part bare" : "part");
  const body = make("div", "body");
  const name = make("h2");
  if (!kind.bare) e.append(name);
  e.append(body);
  body.inert = editing;
  const gone = make("p", "none");
  let made = null;
  const entry = {
    o,
    draw() {
      const text = partTitle(o);
      const label = o.pinned ? `${text}, pinned` : text;
      if (e.ariaLabel !== label) {
        e.ariaLabel = label;
        setText(name, text);
      }
      // Its list can be deleted, and come back with Undo.
      const why = kind.why ? kind.why(o) : !kind.make ? "This part is not in this version of Lumora." : kind.list && !theList(o) ? "This cue list is gone. Press Edit to choose another." : null;
      if (why) {
        setText(gone, why);
        if (!gone.isConnected) body.replaceChildren(gone);
        made = null;
        return;
      }
      if (!made) {
        body.replaceChildren();
        made = kind.make(body, o);
      }
      made.draw?.();
    },
    frame: (now) => made?.frame?.(now),
    fit: () => made?.fit?.(),
  };
  e.classList.toggle("pinned", Boolean(o.pinned));
  return [e, e, entry];
}

/** What a part was made from. A pinned one is made anew only if this changes. */
function madeFrom(o) {
  const to = o.type === "jump" ? target(o.to) : null;
  const { name, bare } = partOf(o);
  return JSON.stringify([looks(o), editing, name, bare, to?.name, to?.page?.name, to?.area?.colour]);
}

/** Build the page that is open. */
function show() {
  document.body.classList.toggle("editing", editing);
  document.body.classList.toggle("still", still);
  $("edit").ariaPressed = editing;
  $("edit").textContent = editing ? "Done" : "Edit";
  $("pages").replaceChildren(...pages.map((q) => {
    const b = button(q.name, () => go(q));
    if (q === page) b.ariaCurrent = "page";
    return b;
  }));
  $("page-tools").hidden = !editing;
  $("page-name").value = page.name;
  $("remove-page").disabled = pages.length < 2;
  shown = [];
  elements.clear();
  const before = new Map(kept);
  kept.clear();
  const all = onPage(page).map((o) => {
    const from = isArea(o) ? null : madeFrom(o);
    const old = before.get(o);
    const [e, grip, entry] = old && old.from === from ? old.made : isArea(o) ? areaElement(o) : partElement(o);
    lay(e, o);
    elements.set(o, e);
    if (entry) shown.push(entry);
    if (editing && old?.made[0] !== e) movable(e, o, grip);
    if (o.pinned) kept.set(o, { from, made: [e, grip, entry] });
    return e;
  });
  // What stays is not taken out, or it would lose the finger, the focus and, in a
  // frame, its page.
  const world = $("world");
  for (const e of [...world.children]) if (!all.includes(e)) e.remove();
  let next = world.firstChild;
  for (const e of all) {
    if (e === next) next = next.nextSibling;
    else world.insertBefore(e, next);
  }
  choose(chosen);
  draw();
}

function choose(o) {
  chosen = o;
  for (const [q, e] of elements) e.classList.toggle("chosen", q === o);
  $("undo-canvas").hidden = !editing || !history.length;
  buildTools();
}

// -- changing the page ------------------------------------------------------------------

const near = (v) => Math.round(v / STEP) * STEP;
const within = (v, least, most) => Math.min(most, Math.max(least, v));
const isArea = (o) => page.areas.includes(o);
const inside = (a) => page.parts.filter((o) => o.x >= a.x && o.y >= a.y && o.x + o.w <= a.x + a.w && o.y + o.h <= a.y + a.h);

/** Move by `dx` and `dy` from where it was, or make it that much larger. What is in
 *  an area goes with it. */
function shift(was, dx, dy, larger) {
  const o = was[0].o;
  if (larger) {
    o.w = within(near(was[0].w + dx), LEAST_W, FAR);
    o.h = within(near(was[0].h + dy), LEAST_H, FAR);
  } else for (const q of was) {
    q.o.x = within(q.x + near(was[0].x + dx) - was[0].x, -FAR, FAR);
    q.o.y = within(q.y + near(was[0].y + dy) - was[0].y, -FAR, FAR);
  }
  for (const q of was) lay(elements.get(q.o), q.o);
  if (larger) shown.find((s) => s.o === o)?.fit();
  placeTools();
}
const before = (o) => [o, ...(isArea(o) ? inside(o) : [])].map((q) => ({ o: q, x: q.x, y: q.y, w: q.w, h: q.h }));

function movable(e, o, grip) {
  const corner = make("div", "corner");
  e.append(corner);
  grip.tabIndex = 0;
  const start = (event) => {
    if (event.button !== 0 || holding) return;
    event.stopPropagation();
    closeAll();
    choose(o);
    const on = event.currentTarget;
    const larger = event.target === corner;
    const old = JSON.stringify(pages);
    const was = before(o);
    let moved = false;
    holding = true;
    on.setPointerCapture(event.pointerId);
    const move = (m) => {
      const [dx, dy] = [m.clientX - event.clientX, m.clientY - event.clientY];
      if (!moved && Math.hypot(dx, dy) < 4) return;
      moved = true;
      shift(was, dx / view.z, dy / view.z, larger);
    };
    const end = () => {
      holding = false;
      on.removeEventListener("pointermove", move);
      for (const name of ["pointerup", "pointercancel"]) on.removeEventListener(name, end);
      if (!moved || JSON.stringify(pages) === old) return;
      history.push(old);
      $("undo-canvas").hidden = false;
      savePages();
    };
    on.addEventListener("pointermove", move);
    for (const name of ["pointerup", "pointercancel"]) on.addEventListener(name, end);
  };
  grip.addEventListener("pointerdown", start);
  if (grip !== e) corner.addEventListener("pointerdown", start);
  grip.addEventListener("focus", () => { if (chosen !== o) choose(o); });
  grip.addEventListener("keydown", (event) => {
    if (event.key === "Delete" || event.key === "Backspace") return remove(o);
    const by = { ArrowLeft: [-STEP, 0], ArrowRight: [STEP, 0], ArrowUp: [0, -STEP], ArrowDown: [0, STEP] }[event.key];
    if (!by) return;
    event.preventDefault();
    change(() => shift(before(o), ...by, event.shiftKey));
    $("undo-canvas").hidden = false;
  });
}

function remove(o) {
  change(() => {
    for (const q of pages) q.parts = q.parts.filter((p) => p !== o);
    page.areas = page.areas.filter((q) => q !== o);
  });
  chosen = null;
  show();
  tell(o.pinned ? "Removed from all pages. Undo brings it back." : "Removed. Undo brings it back.");
}

/** Put a part on all pages, or back on its own only. */
function pin(o) {
  change(() => { o.pinned = o.pinned ? undefined : true; });
  const on = pageOf(o);
  if (on !== page) chosen = null;
  show();
  if (o.pinned) tell(`On all pages now. It goes if the page ${on.name} is removed.`);
  else if (on !== page) tell(`It is now only on the page ${on.name}.`);
}

function add(o, area = false) {
  change(() => (area ? page.areas : page.parts).push(o));
  chosen = o;
  show();
}

/** What can be changed about the chosen one, just above it. */
function buildTools() {
  $("tools")?.remove();
  const o = chosen;
  if (!editing || !o) return;
  const box = make("div");
  box.id = "tools";
  const set = (action) => { change(action); show(); };
  let ways = null; // when a button does what
  const text = (value, label, action) => {
    const input = field(label, { value });
    input.addEventListener("change", () => set(() => action(input.value.trim())));
    box.append(input);
  };
  const colours = (now, action) => {
    for (let n = 1; n <= MARKS; n++) {
      const b = button("", () => set(() => action(n)), "mark");
      b.style.setProperty("--mark", mark(n));
      b.ariaLabel = `Colour ${n}`;
      b.ariaPressed = now === n;
      box.append(b);
    }
  };
  const choice = (label, all, now, action) => {
    const select = make("select");
    select.ariaLabel = label;
    for (const [value, name] of all) select.add(new Option(name, value, false, String(value) === String(now)));
    select.addEventListener("change", () => set(() => action(select.value)));
    box.append(select);
  };
  if (isArea(o)) {
    text(o.name, "Name of the area", (name) => { o.name = name.slice(0, 60) || o.name; });
    colours(o.colour, (n) => { o.colour = n; });
  } else {
    if (partOf(o).list) {
      const lists = state.lists.map((l) => [l.id, listName(l)]);
      if (!theList(o)) lists.unshift([o.list, "Choose a cue list"]);
      choice("Cue list", lists, o.list, (n) => { o.list = Number(n); });
    }
    if (o.type === "jump") {
      const to = pages.flatMap((q) => [[q.id, q.name], ...q.areas.map((a) => [a.id, `${q.name}: ${a.name}`])]);
      choice("Leads to", [["", "Leads to"], ["back", "Where I was before"], ...to], target(o.to) ? o.to : "", (id) => { o.to = id || undefined; });
    }
    if (["jump", "text", "button"].includes(o.type)) text(o.text ?? "", o.type === "text" ? "Text" : "Own words", (words) => { o.text = words || undefined; });
    for (const { id, type, name, empty } of partOf(o).choose ?? []) {
      const now = o.own?.[id];
      // A copy has the same object until one of them changes.
      const own = (value) => {
        const { [id]: _, ...rest } = o.own ?? {};
        o.own = value === undefined ? rest : { ...rest, [id]: value };
      };
      if (type === "text") text(now ?? "", name, (words) => own(words || undefined));
      // The one that it has goes when it is pressed again.
      else if (type === "colour") colours(now, (n) => own(n === now ? undefined : n));
      else if (type === "switch") {
        const b = button(name, () => set(() => own(now ? undefined : true)));
        b.ariaPressed = Boolean(now);
        box.append(b);
      }
      else if (type === "fader") {
        const all = [
          [{ master: "grand" }, "Master"],
          ...state.lists.map((l) => [{ list: l.id }, `Cue list: ${listName(l)}`]),
          ...state.masters.map((m) => [{ master: m.id }, `Named master: ${m.name}`]),
          ...state.variables.map((v) => [{ variable: v.number }, `Variable: ${v.name}`]),
        ].map(([what, words]) => [JSON.stringify(what), words]);
        const value = now === undefined ? "" : JSON.stringify(now);
        choice(name, [["", empty], ...all], value, (v) => own(v ? JSON.parse(v) : undefined));
      }
      else {
        const all = type === "list" ? state.lists.map((l) => [l.id, listName(l)])
          : state.lists.flatMap((l) => cuesOf(l).map((c) => [JSON.stringify({ list: l.id, id: c.id }), `${state.lists.length > 1 ? `${listName(l)}: ` : ""}${cueWords(c)}`]));
        const value = now === undefined ? "" : JSON.stringify(type === "list" ? now : { list: now.list, id: now.id });
        choice(name, [["", empty ?? (type === "list" ? "Choose a cue list" : "Choose a cue")], ...all], value, (v) => own(v ? JSON.parse(v) : undefined));
      }
    }
    if (o.type === "button") {
      const own = (more) => { o.own = { ...o.own, ...more }; };
      colours(o.own?.colour, (n) => own({ colour: o.own?.colour === n ? undefined : n }));
      ways = waysOf(o, (way, lines) => set(() => own({ [way]: lines.length ? lines : undefined })));
    }
    const all = button("On all pages", () => pin(o));
    all.ariaPressed = Boolean(o.pinned);
    all.title = `It belongs to the page ${pageOf(o).name}`;
    box.append(all);
    const another = signed("copy", "", () => add({ ...o, x: o.x + 2 * STEP, y: o.y + 2 * STEP }));
    another.title = another.ariaLabel = "Copy";
    box.append(another);
  }
  const gone = signed("remove", "", () => remove(o));
  gone.title = gone.ariaLabel = "Remove";
  box.append(gone);
  if (ways) box.append(ways);
  $("view").append(box);
  placeTools();
}

function placeTools() {
  const box = $("tools");
  if (!box || !chosen) return;
  const { clientWidth: w, clientHeight: h } = $("view");
  const [left, top] = [view.x + chosen.x * view.z, view.y + chosen.y * view.z];
  // Above a part. An area has its name there, so just inside it.
  let y = isArea(chosen) ? top + 14 : top - box.offsetHeight - 10;
  if (y < 6) y = Math.min(top + chosen.h * view.z + 18, h - box.offsetHeight - 6);
  box.style.left = `${within(left + (isArea(chosen) ? 14 : 0), 6, Math.max(6, w - box.offsetWidth - 6))}px`;
  box.style.top = `${within(y, 6, Math.max(6, h - box.offsetHeight - 6))}px`;
}

/** Choose what to put at the place that was pressed. */
function openPicker(event) {
  const edge = $("view").getBoundingClientRect();
  const [sx, sy] = [event.clientX - edge.left, event.clientY - edge.top];
  const [x, y] = [near((sx - view.x) / view.z), near((sy - view.y) / view.z)].map((v) => within(v, -FAR, FAR));
  const box = make("div");
  box.id = "picker";
  const search = field("Search");
  const found = make("div");
  box.append(search, found);
  const kinds = [[null, { name: "Area", about: "A place with a name that buttons lead to", group: WAY }], ...Object.entries(parts), ...pluginParts()];
  const put = (type, kind) => {
    box.remove();
    if (!type) {
      const colour = (page.areas.length % MARKS) + 1;
      return add({ id: newId(), name: `Area ${page.areas.length + 1}`, colour, x, y, w: 900, h: 560 }, true);
    }
    const [w, h] = kind.size;
    add({ type, x, y, w, h, ...(kind.list && { list: state.lists.find((l) => l.chosen).id }) });
  };
  const list = () => {
    const word = search.value.trim().toLowerCase();
    const has = (text) => text.toLowerCase().includes(word);
    // A word in what it is about only counts if no name has it.
    const names = kinds.filter(([, k]) => has(k.name));
    // Enter takes the first one, so that is the one with just this name.
    const exact = ([, k]) => k.name.toLowerCase() === word;
    names.sort((a, b) => exact(b) - exact(a));
    const all = names.length ? names : kinds.filter(([, k]) => has(k.about));
    found.replaceChildren(...[...new Set(all.map(([, k]) => k.group))].flatMap((group) => {
      const rows = make("ul");
      for (const [type, kind] of all.filter(([, k]) => k.group === group)) {
        const row = make("li");
        const b = button(kind.name, () => put(type, kind));
        b.append(make("span", "", kind.about));
        row.append(b);
        rows.append(row);
      }
      return [make("h3", "", group), rows];
    }));
    if (!all.length) found.append(make("p", "none", "Nothing has that name."));
  };
  search.addEventListener("input", list);
  search.addEventListener("keydown", (e) => { if (e.key === "Enter") found.querySelector("button")?.click(); });
  list();
  $("view").append(box);
  box.style.left = `${within(sx, 6, Math.max(6, edge.width - box.offsetWidth - 6))}px`;
  box.style.top = `${within(sy, 6, Math.max(6, edge.height - box.offsetHeight - 6))}px`;
  search.focus();
}

$("edit").addEventListener("click", () => {
  if (!pages) return;
  closeAll();
  editing = !editing;
  chosen = null;
  show();
  if (editing) tell("Press an empty place to add something. Drag to move.");
});
$("undo-canvas").addEventListener("click", undoCanvas);
const MOST_PAGES = 100; // as in canvas.rs
const BUSKING = ["groups", "matrix", "effects", "speeds", "masters", "tempo", "fader"];
const APART = 20;
/** A page to busk from, with its parts in a row. */
function buskingPage() {
  const taken = new Set(pages.map((q) => q.name.toLowerCase()));
  let name = "Busking";
  for (let n = 2; taken.has(name.toLowerCase()); n++) name = `Busking ${n}`;
  let x = APART;
  const row = BUSKING.map((type) => {
    const [w, h] = parts[type].size;
    const part = { type, x, y: APART, w, h, ...(type === "fader" && { own: { what: { master: "grand" } } }) };
    x += w + APART;
    return part;
  });
  // Pinned parts are on this page too, so the row goes below those in its way.
  const tall = Math.max(...row.map((o) => o.h));
  let y = APART;
  for (const o of pinned().sort((a, b) => a.y - b.y))
    if (o.x < x && o.x + o.w > APART && o.y < y + tall && o.y + o.h > y) y = Math.ceil((o.y + o.h + APART) / STEP) * STEP;
  for (const o of row) o.y = y;
  return { id: newId(), name, areas: [], parts: row };
}
function addPage(make) {
  if (pages.length >= MOST_PAGES) return say(`There can be ${MOST_PAGES} pages.`, true);
  const added = make();
  change(() => pages.push(added));
  go(added);
  $("page-name").select();
}
$("new-page").addEventListener("click", () => addPage(() => ({ id: newId(), name: `Page ${pages.length + 1}`, areas: [], parts: [] })));
$("new-busking").addEventListener("click", () => addPage(buskingPage));
$("page-tools").addEventListener("submit", (event) => { event.preventDefault(); $("page-name").blur(); });
$("page-name").addEventListener("change", () => {
  const name = $("page-name").value.trim();
  if (name && name !== page.name) change(() => { page.name = name; });
  show();
});
function removePage(id) {
  const i = pages.findIndex((q) => q.id === id);
  if (i < 0 || pages.length < 2) return;
  const open = pages[i] === page;
  change(() => pages.splice(i, 1));
  if (open) page = pages[Math.max(0, i - 1)];
  chosen = null;
  show();
  if (open) stand(page, page.areas[0]);
  tell("The page was removed. Undo brings it back.");
}
$("remove-page").addEventListener("click", () => {
  closeAll();
  const { id, name } = page;
  const n = page.parts.filter((o) => o.pinned).length;
  if (!n) return removePage(id);
  // What is lost here is also lost from the other pages, so ask first.
  const ask = make("div", "menu ask-remove");
  const what = n === 1 ? "1 pinned part, which is shown on all pages, is" : `${n} pinned parts, which are shown on all pages, are`;
  const row = make("div", "row");
  row.append(button("Remove page", () => { closeAll(); removePage(id); }), button("Cancel", closeAll));
  ask.append(make("h3", "", `Remove the page ${name}?`), make("p", "", `${what} removed with it.`), row);
  $("tabs").append(ask);
  row.lastChild.focus();
});

// -- the top ------------------------------------------------------------------------------

function closeAll() {
  for (const e of document.querySelectorAll(".menu")) {
    if ("stays" in e.dataset) e.hidden = true;
    else e.remove();
  }
  $("picker")?.remove();
  for (const b of document.querySelectorAll("#bar [aria-expanded=true], #menus [aria-expanded=true]")) b.ariaExpanded = false;
}
/** `content` is an element that stays on the page, or what to put in a new one. */
function openMenu(from, name, content) {
  const open = from.ariaExpanded === "true";
  closeAll();
  if (open) return;
  from.ariaExpanded = true;
  let e = content;
  if (Array.isArray(content)) {
    e = make("div", `menu ${name}`);
    e.append(...content);
    $("bar").append(e);
  } else {
    e.hidden = false;
    if (state) drawMenus();
  }
  e.style.left = `${within(from.getBoundingClientRect().left, 10, Math.max(10, innerWidth - e.offsetWidth - 10))}px`;
}

/** What can be opened, and a form for a new one. */
async function listShows(e) {
  let there;
  try {
    there = await (await fetch("shows")).json();
    if (there.error) throw new Error(there.error);
  } catch {
    return e.replaceChildren(make("p", "", "The shows could not be listed. Open the menu again."));
  }
  const others = there.shows.filter((s) => !s.open);
  const rows = make("ul");
  for (const s of others) {
    const row = make("li");
    const b = button(s.name, () => leave(e, `Open ${s.name}`, `open! ${s.file}`));
    const when = new Date(s.changed * 1000).toLocaleString([], { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
    b.append(make("span", "", `Saved ${when}`));
    b.title = s.file;
    row.append(b);
    rows.append(row);
  }
  const form = make("form");
  const name = field("Name of a new show", { spellcheck: false, size: 24 });
  const label = make("label");
  const lamps = Object.assign(make("input"), { type: "checkbox", checked: true });
  label.append(lamps, "With the lamps and groups from this show");
  form.append(name, make("button", "", "New show"), label);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const word = name.value.trim().replace(/\.json$/i, "");
    if (!word) return say("Give the new show a name first.", true);
    if (/[\\/:*?"<>|]/.test(word) || word.startsWith(".")) return say("A name cannot begin with a dot or have any of \\ / : * ? \" < > | in it.", true);
    if (there.shows.some((s) => s.name.toLowerCase() === word.toLowerCase())) return say(`There is already a show with the name ${word}.`, true);
    leave(e, `Make ${word}`, `new! ${lamps.checked ? "with lamps " : ""}${there.folder}/${word}.json`);
  });
  e.replaceChildren(
    make("h3", "", "Open"),
    others.length ? rows : make("p", "", `There are no other shows in ${there.folder}.`),
    make("h3", "", "New"), form,
    ...earlierShows(e, there),
  );
}

/** The versions before the last times the show was saved. They open as copies. */
function earlierShows(e, there) {
  if (!there.earlier.length) return [];
  const show = there.shows.find((s) => s.open)?.name ?? "this show";
  const box = make("details");
  const rows = make("ul");
  for (const version of there.earlier) {
    const at = new Date(version);
    const two = (n) => String(n).padStart(2, "0");
    const day = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
    const called = `${show} ${day} ${two(at.getHours())}.${two(at.getMinutes())}`;
    const taken = (name) => there.shows.some((s) => s.name.toLowerCase() === name.toLowerCase());
    let name = called;
    for (let n = 2; taken(name); n++) name = `${called} (${n})`;
    const when = at.toLocaleString([], { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", second: "2-digit" });
    const row = make("li");
    const b = button(when, () => leave(e, `Open the version from ${when}`, `earlier! ${version} ${there.folder}/${name}.json`));
    b.title = `Opens as ${name}`;
    row.append(b);
    rows.append(row);
  }
  box.append(make("summary", "", `Earlier versions of ${show}`), make("p", "", "Lumora keeps the last 20. One opens as a copy, so the show stays as it is."), rows);
  return [box];
}

/** Go over to another show with `line`. First ask, if something would be lost. */
function leave(e, what, line) {
  const go = (...lines) => { send([...lines, line], null, "typed"); closeAll(); };
  const lit = state.lists.some((l) => l.active);
  if (state.saved && !lit) return go();
  const lines = [];
  if (!state.saved) lines.push(state.file
    ? "This show has changes that are not saved."
    : "This show is not saved. To keep it, cancel and save it under a name first.");
  if (lit) lines.push("The light that is on fades out, and the stage is dark until you press Go in the other show.");
  const row = make("div", "row");
  if (!state.saved && state.file) row.append(button(`Save, then ${what[0].toLowerCase()}${what.slice(1)}`, () => go("save")));
  row.append(button(state.saved ? what : `${what} without saving`, () => go()), button("Cancel", () => listShows(e)));
  e.replaceChildren(make("h3", "", what), ...lines.map((text) => make("p", "", text)), row);
  row.querySelector("button").focus();
}

/** What was deleted from the show. It comes back with the buttons that it had. */
let bin = null;
let drawDeleted = () => {};
function deletedThings() {
  const box = make("details", "shows");
  const title = make("summary");
  const rows = make("ul");
  const fill = filled(rows, ([number, what]) => {
    const row = make("li");
    const b = button(what[0].toUpperCase() + what.slice(1), () => run(`restore ${number}`));
    b.append(make("span", "", "Bring back"));
    row.append(b);
    return row;
  });
  box.append(title, make("p", "", "Lumora keeps the last 50 groups, presets, cues and cue lists that were deleted. What was removed from the canvas comes back with Undo there."), rows);
  drawDeleted = () => {
    box.hidden = !state.deleted.length;
    setText(title, `Deleted (${state.deleted.length})`);
    fill(state.deleted);
  };
  return box;
}

/** Who changed what and when, also before the last start. */
let changed = null;
let drawChanged = () => {};
function changesMade() {
  const box = make("details", "shows");
  const title = make("summary", "", "Changes");
  const back = signed("undo", "", () => run("undo"));
  const again = signed("redo", "", () => run("redo"));
  const row = make("div", "row");
  row.append(back, again);
  const rows = make("ul", "changes");
  let seen = null;
  const list = async () => {
    const now = JSON.stringify(state.changes ?? null);
    if (!box.open || now === seen) return;
    seen = now;
    let all;
    try {
      all = await (await fetch("changes")).json();
      if (all.error) throw new Error(all.error);
    } catch {
      seen = null;
      return rows.replaceChildren(make("li", "", "The changes could not be listed. Open the menu again."));
    }
    let day = "";
    const lines = [];
    for (const c of all) {
      const at = new Date(c.at);
      const its = at.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" });
      if (its !== day) lines.push(make("li", "day", day = its));
      const li = make("li");
      const by = [c.who, c.from].filter(Boolean).join(", ");
      li.append(make("time", "", at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })), make("b", "", c.what), make("span", "", by));
      lines.push(li);
    }
    rows.replaceChildren(...lines.length ? lines : [make("li", "", "Nothing was changed yet.")]);
  };
  const say = (b, word, what) => {
    b.disabled = !what;
    setText(b.lastChild, what ? `${word} ${what}` : word);
    b.title = what ?? "";
  };
  box.addEventListener("toggle", list);
  box.append(title, make("p", "", "Undo goes on where you left off, also after the show was saved and Lumora was closed. The canvas has its own."), row, rows);
  drawChanged = () => {
    say(back, "Undo", state.undo);
    say(again, "Redo", state.redo);
    list();
  };
  return changed = box;
}

const menus = {
  File() {
    const form = make("form");
    const name = field("File name", { value: state?.file ?? "shows/my-show.json", spellcheck: false, size: 30 });
    form.append(name, make("button", "", "Save"));
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      const file = name.value.trim();
      if (!file) return say("Give the show a file name first.", true);
      send([file === state?.file ? "save" : `save ${file}`], null, "typed");
      closeAll();
    });
    const save = form.querySelector("button");
    const draw = () => setText(save, name.value.trim() === state?.file ? "Save" : "Save as");
    name.addEventListener("input", draw);
    draw();
    const found = make("div", "shows");
    listShows(found);
    bin = deletedThings();
    const made = changesMade();
    if (state) { drawDeleted(); drawChanged(); }
    return [form, make("p", "", "The pages of the canvas are saved in the show too."), found, made, bin];
  },
  Patch: () => $("patch"),
  Network: () => $("network"),
  Plugins: () => $("installed-plugins"),
  Settings() {
    const label = make("label");
    const box = Object.assign(make("input"), { type: "checkbox", checked: still });
    box.addEventListener("change", () => {
      still = box.checked;
      localStorage.setItem(STILL, still ? "yes" : "no");
      document.body.classList.toggle("still", still);
    });
    label.append(box, "Hold the canvas still on this screen");
    const units = make("label", "units", "Show values as ");
    const choice = make("select");
    for (const [name, text] of Object.entries(SHOWN)) choice.append(Object.assign(make("option", "", text), { value: name }));
    choice.value = showing;
    choice.addEventListener("change", () => {
      showing = choice.value;
      localStorage.setItem(SHOWS, showing);
      if (state) draw();
    });
    units.append(choice);
    return [units, label, make("p", "", "Then a hand that slips cannot move it. Jump buttons, pages and the zoom buttons still do."), keysThatDo(), otherPrograms()];
  },
};
for (const [name, content] of Object.entries(menus)) {
  const b = button(name, () => openMenu(b, "", content()));
  b.dataset.menu = name;
  b.ariaExpanded = false;
  $("menus").append(b);
}

$("freeze").append(symbol("freeze"));
$("freeze").addEventListener("click", () => run(state?.freeze ? "freeze off" : "freeze on"));
$("blackout").append(symbol("blackout"));
// Says what is wanted, so two presses in a hurry cannot cancel each other.
$("blackout").addEventListener("click", () => run(state?.blackout ? "blackout off" : "blackout on"));

parts.command.make($("desk-entry"));
$("desk-entry").firstChild.id = "desk-input";
$("output-state").onclick = () => openMenu($("output-state"),"",$("network"));
let grandGesture;
$("grand").oninput = e => {
  grandGesture ??= newGesture();
  send(masterLines(Number(e.target.value)),grandGesture,"master");
};
$("grand").onchange = () => {grandGesture = null;};
let masterFader = null;
function drawMaster(level) {
  if (document.activeElement !== $("grand")) $("grand").value = level;
  $("ring").setAttribute("stroke-dasharray", `${level} 100`);
  $("master").querySelector("b").textContent = Math.round(level);
  $("master").ariaLabel = `Master, ${Math.round(level)} percent`;
  $("master").classList.toggle("low", level < 100);
}
const masterLines = (v) => { drawMaster(v); return [`master ${v}`]; };
const turn = { gesture: null, moved: false, until: 0 };
$("master").addEventListener("pointerdown", (event) => {
  if (event.button !== 0 || !state) return;
  $("master").setPointerCapture(event.pointerId);
  Object.assign(turn, { gesture: newGesture(), moved: false, y: event.clientY, from: state.master });
});
$("master").addEventListener("pointermove", (event) => {
  if (turn.gesture === null) return;
  if (Math.abs(event.clientY - turn.y) > 4) turn.moved = true;
  if (!turn.moved) return;
  turn.until = performance.now() + 400;
  send(masterLines(within(Math.round(turn.from + (turn.y - event.clientY) / 2), 0, 100)), turn.gesture, "master");
});
for (const end of ["pointerup", "pointercancel"]) $("master").addEventListener(end, () => { turn.gesture = null; });
$("master").addEventListener("click", (event) => {
  // The end of a drag is not a press. One from the keyboard is.
  if (event.detail !== 0 && turn.moved) return;
  masterFader = upright("Master", "master", 100, masterLines);
  openMenu($("master"), "master", [masterFader.e, button("Full", () => run("master 100"))]);
  draw();
});

$("zoom").append(
  Object.assign(signed("farther", "", () => zoom(0.8)), { ariaLabel: "Zoom out", title: "Zoom out" }),
  signed("all", "See all", () => fly(everything(page))),
  Object.assign(signed("closer", "", () => zoom(1.25)), { ariaLabel: "Zoom in", title: "Zoom in" }),
);

document.addEventListener("pointerdown", (event) => {
  if (!event.target.closest(".menu, #picker, #bar, #menus")) closeAll();
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") closeAll();
});
// A page of a plugin has the press for itself, but a menu must close all the same.
addEventListener("blur", () => { if (document.activeElement?.matches("iframe")) closeAll(); });
addEventListener("resize", () => { if (pages) look(); });

// -- drawing --------------------------------------------------------------------------------

/** Cues have come over what was set by hand. */
const taken = () => (state.passed ? `, cues have taken ${state.passed} value${state.passed === 1 ? "" : "s"} from you` : "");

/** What is set now is not seen on the lamps. */
function blind() {
  const at = state.programmers.find((p) => p.chosen);
  return at && !at.on ? `, programmer ${at.number} is paused` : "";
}

function draw() {
  takePages();
  const stage = state.lists.find(l=>l.chosen);
  const position = state.timecode?.tracks.find(t=>t.position)?.position;
  setText($("stage-now"), "On stage " + (stage?.active ? [stage.cue,stage.cue_name].filter(Boolean).join(" ") : "–"));
  $("stage-now").title = $("stage-now").textContent;
  setText($("manual-count"), "By hand " + state.programmer);
  setText($("desk-tempo"), "Tempo " + Math.round(state.tempo));
  setText($("desk-time"), "Timecode " + (position ? timecodeText(position,position.frame) : "no signal"));
  setText($("output-state"), state.sending ? "Output: sending" : "Output: dry run");
  const fault = [state.problem,...(state.timecode?.problems || []),...state.installed.filter(p=>p.error).map(p=>p.error)].filter(Boolean).join(". ");
  $("desk-fault").hidden = !fault;
  $("desk-fault").title = fault;
  setText($("desk-fault"), fault ? "Fault: "+fault : "");
  const sent = state.sending ? "sending to lights" : "nothing is sent, dry run";
  // They lie over the cues, so it must be easy to see why the light is not as stored.
  const over = state.plugins.map(([name, n]) => `, ${name} sets ${n} value${n === 1 ? "" : "s"}`).join("");
  $("file").title = `${state.file ?? "Example show"}${over}`;
  setText($("file"), `${state.file?.split(/[\\/]/).pop() ?? "Example show"}, ${state.saved ? "" : "not saved, "}${sent}${state.freeze ? ", freeze is on" : ""}${taken()}${over}${blind()}`);
  $("menus").firstElementChild.title = $("file").textContent;
  $("freeze").ariaPressed = state.freeze;
  $("blackout").ariaPressed = state.blackout;
  if (turn.gesture === null && performance.now() > turn.until) {
    if (!masterFader?.e.isConnected || masterFader.free()) drawMaster(state.master);
    masterFader?.set(state.master, { held: state.master < 100 });
  }
  if (bin?.isConnected) drawDeleted();
  if (changed?.isConnected) drawChanged();
  if (keyList?.isConnected) drawKeys();
  if (appsBox?.isConnected) drawApps();
  drawRecording();
  drawWaiting();
  drawMenus();
  for (const part of shown) part.draw();
}
/** Those that are open. */
function drawMenus() {
  if (!$("patch").hidden) drawPatch(state);
  if (!$("installed-plugins").hidden) {
    drawInstalled(state.installed);
    $("no-plugins").hidden = state.installed.length > 0;
  }
  if ($("network").hidden) return;
  drawOutputs(state);
  setText($("sending"), state.sending ? "Lumora is sending." : "Nothing is sent. Lumora was started without --send, so this is a dry run.");
}
function frame(now) {
  if (state && pages) for (const part of shown) part.frame(now);
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);
poll();
