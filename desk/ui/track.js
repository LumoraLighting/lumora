"use strict";
// The track sheet: a row for each cue of a list and a column for each unit, for one
// attribute. Lumora tells what each cue sets, see desk/src/track.rs. What goes on from
// the cues before, and how far a change would go, is found here.

const ROW = 30; // px, as in canvas.css
const FRESH = 250; // ms between questions while something changes

function trackSheet(body, o) {
  const which = make("select");
  which.ariaLabel = "What is shown";
  which.title = "Which values are shown";
  const whose = make("span");
  const top = make("div", "row");
  top.append(which, whose);
  const scroll = make("div", "scroll sheet");
  const head = make("div", "line head");
  const rows = make("div", "rows");
  const none = make("p", "none");
  scroll.append(head, rows, none);
  const form = make("form");
  const about = make("p");
  const goes = make("select");
  goes.ariaLabel = "How far a change goes on";
  goes.title = "How far a change goes on. A cue that sets the same itself always stops it";
  const value = field("Value", { size: 8, placeholder: "50" });
  value.title = "Percent, 45deg, 4000K or dmx 128. 20 thru 80 spreads over the units";
  const set = make("button", "", "Set");
  const off = button("As before", () => change("off"));
  off.title = "The cue says nothing about it, so it goes on as in the cue before";
  const release = button("Release", () => change("release"));
  release.title = "This cue lets go of it";
  const block = button("Block", () => send(inList(o, [`${block.dataset.word} ${sheet.cues[at()].number} ${name} for ${chosenUnits()}`]), newGesture()));
  const row = make("div", "row");
  row.append(value, set, off, release, block);
  const what = make("div", "about");
  what.append(about, goes);
  form.append(what, row);
  const box = make("div", "many track");
  box.append(top, scroll, form);
  body.append(box);

  let name = "dimmer";
  let sheet = null; // what Lumora told
  let states = []; // for each cue and unit: [value, is it set there, preset], or null
  let picked = null; // { cue: id, from, to } with columns
  let shown = "";
  let far = ""; // "" is as the list has it, or only, track, or the id of a cue

  const l = () => theList(o);
  const at = () => sheet?.cues.findIndex((c) => c.id === picked?.cue) ?? -1;
  const columns = () => [Math.min(picked.from, picked.to), Math.max(picked.from, picked.to)];
  const isIn = (i) => { const [from, to] = columns(); return i >= from && i <= to; };

  const follow = () => {
    let now = sheet.units.map(() => null);
    states = sheet.cues.map((c) => {
      now = now.map((v) => (v && v[0] !== null && !c.block ? [v[0], false, v[2]] : null));
      for (const [i, v, preset] of c.set) now[i] = [v, true, preset];
      return now;
    });
  };
  /** The last row that has what row `from` has in column `i`. */
  const reach = (from, i) => {
    let last = from;
    while (last + 1 < states.length && !sheet.cues[last + 1].block && !states[last + 1][i]?.[1]) last++;
    return last;
  };

  /** The last row that a change in row `cue` goes on to. */
  const end = (cue) => {
    const to = far || (l().cue_only ? "only" : "track");
    if (to === "only") return cue;
    if (to === "track") return states.length - 1;
    return Math.max(cue, sheet.cues.findIndex((c) => c.id === to));
  };
  const chosenUnits = () => {
    const [from, to] = columns();
    return sheet.units.slice(from, to + 1).map((u) => u.number).join(" ");
  };
  const words = (v, i) => (v === null ? "–" : valueText(v, sheet.units[i].physical, 0).replace("dmx ", ""));
  const paint = () => {
    if (!sheet) return;
    const cue = at();
    const lasts = cue < 0 ? [] : sheet.units.map((_, i) => (isIn(i) ? Math.min(end(cue), reach(cue, i)) : -1));
    // Only what is in sight, as a show can have many cues.
    const first = Math.max(0, Math.floor(scroll.scrollTop / ROW) - 4);
    const last = Math.min(states.length, first + Math.ceil(scroll.clientHeight / ROW) + 8);
    const now = l().cue;
    const all = JSON.stringify([first, last, picked, now, showing, far, l().cue_only, sheet]);
    if (all === shown) return;
    shown = all;
    scroll.style.setProperty("--units", sheet.units.length);
    head.replaceChildren(make("span", "cue", "Cue"), ...sheet.units.map((u) => make("span", "", u.number)));
    rows.style.height = `${states.length * ROW}px`;
    rows.replaceChildren(...states.slice(first, last).map((row, k) => {
      const r = first + k;
      const c = sheet.cues[r];
      const e = make("div", `line${c.number === now ? " live" : ""}${c.block ? " block" : ""}`);
      e.style.top = `${r * ROW}px`;
      const called = make("button", "cue", cueWords(c));
      called.type = "button";
      called.title = `${c.block ? "Blocked, so nothing goes on into it. " : ""}Choose all units in this cue`;
      called.dataset.at = r;
      e.append(called, ...row.map((state, i) => {
        const chosen = r === cue && isIn(i);
        const b = make("button", [state?.[1] ? "set" : "", state?.[2] ? "preset" : "", chosen ? "on" : "", r > cue && r <= lasts[i] ? "reached" : ""].join(" "), state ? words(state[0], i) : "");
        b.type = "button";
        b.dataset.at = `${r} ${i}`;
        b.tabIndex = -1;
        b.ariaLabel = `Cue ${c.number}, unit ${sheet.units[i].number}, ${state ? words(state[0], i) : "nothing"}`;
        if (state?.[2]) b.title = `From the preset ${state[2]}`;
        return b;
      }));
      return e;
    }));
    form.hidden = cue < 0;
    if (cue < 0) return;
    const [from, to] = columns();
    const units = from === to ? `unit ${sheet.units[from].number}` : `units ${sheet.units[from].number} to ${sheet.units[to].number}`;
    setText(about, `Cue ${cueWords(sheet.cues[cue])}, ${units}`);
    drawGoes(cue, from, to);
    const chosen_ = states[cue].slice(from, to + 1);
    off.disabled = !chosen_.some((s) => s?.[1]);
    // What goes on into the cue can be blocked. Without any, what is the same as
    // before can go on again.
    const before = cue > 0 ? states[cue - 1].slice(from, to + 1) : [];
    const same = (s, i) => s?.[1] && (s[0] === null ? !before[i] || before[i][0] === null : before[i] && before[i][0] === s[0] && before[i][2] === s[2]);
    const open = chosen_.some((s) => s && !s[1]);
    block.dataset.word = open || !chosen_.some(same) ? "block" : "unblock";
    setText(block, open || !chosen_.some(same) ? "Block" : "Unblock");
    block.title = open || !chosen_.some(same) ? "Let this cue set it itself, so that changes in the cues before stop here" : "Let it go on from the cue before. The light is the same";
    block.disabled = sheet.cues[cue].block || !(open || chosen_.some(same));
  };

  let offered = "";
  const drawGoes = (cue, from, to) => {
    // One can only go on to a cue that is after it.
    const later = sheet.cues.slice(cue + 1);
    if (far && far !== "only" && far !== "track" && !later.some((c) => c.id === far)) far = "";
    const till = Math.max(...sheet.units.slice(from, to + 1).map((_, i) => reach(cue, from + i)));
    const track = till === cue ? "Stops after this cue" : `Goes on to ${till === states.length - 1 ? "the end of the list" : `cue ${sheet.cues[till].number}`}`;
    const all = [["track", track], ["only", "This cue only"], ...sheet.cues.slice(cue + 1, till).map((c) => [c.id, `Goes on to cue ${c.number}`])];
    const key = JSON.stringify(all);
    if (key !== offered) {
      offered = key;
      goes.replaceChildren(...all.map(([v, t]) => new Option(t, v)));
    }
    if (!all.some(([v]) => v === far)) far = "";
    goes.value = far || (l().cue_only ? "only" : "track");
  };
  goes.addEventListener("change", () => { far = goes.value; paint(); value.focus({ preventScroll: true }); });

  const choose = (r, from, to = from) => {
    if (!sheet.cues[r] || !sheet.units[from]) return;
    if (picked?.cue !== sheet.cues[r].id && far !== "only" && far !== "track") far = "";
    picked = { cue: sheet.cues[r].id, from, to };
    form.hidden = false;
    paint();
    scroll.scrollTop = Math.min(r * ROW, Math.max(scroll.scrollTop, (r + 2) * ROW - scroll.clientHeight));
    const wide = head.children[to + 1];
    const start = head.firstChild.offsetWidth;
    scroll.scrollLeft = Math.min(wide.offsetLeft - start, Math.max(scroll.scrollLeft, wide.offsetLeft + wide.offsetWidth - scroll.clientWidth));
    paint();
    value.focus({ preventScroll: true });
    value.select();
  };
  const change = (to) => {
    const cue = at();
    if (cue < 0) return;
    const last = sheet.cues.find((c) => c.id === far);
    const till = last ? ` to ${last.number}` : far ? ` ${far}` : "";
    ask(...inList(o, [`in ${sheet.cues[cue].number} ${name} ${to}${till} for ${chosenUnits()}`]));
  };
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!value.value.trim()) return say("Write a value first, such as 50.", true);
    change(value.value.trim());
    value.select();
  });
  // Up and down go through the cues. Sideways is for the text, unless there is none.
  value.addEventListener("keydown", (event) => {
    const by = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ...(value.value ? {} : { ArrowLeft: [0, -1], ArrowRight: [0, 1] }) }[event.key];
    if (event.key === "Escape") { picked = null; value.blur(); paint(); }
    if (!by || at() < 0) return;
    event.preventDefault();
    if (by[0]) choose(at() + by[0], picked.from, picked.to);
    else choose(at(), picked.to + by[1]);
  });

  const cellAt = (event) => document.elementFromPoint(event.clientX, event.clientY)?.closest?.("[data-at]");
  let dragging = false;
  rows.addEventListener("pointerdown", (event) => {
    const e = event.button === 0 && event.target.closest("[data-at]");
    if (!e) return;
    const [r, i] = e.dataset.at.split(" ").map(Number);
    event.preventDefault(); // The focus goes to the field.
    if (i === undefined) return choose(r, 0, sheet.units.length - 1);
    if (event.shiftKey && r === at()) return choose(r, picked.from, i);
    dragging = event.pointerType === "mouse";
    choose(r, i);
  });
  rows.addEventListener("click", (event) => {
    // With the keyboard, as there is no pointerdown.
    if (event.detail === 0 && event.target.matches(".cue")) choose(Number(event.target.dataset.at), 0, sheet.units.length - 1);
  });
  rows.addEventListener("pointermove", (event) => {
    if (!dragging || !(event.buttons & 1)) { dragging = false; return; }
    const e = cellAt(event);
    if (!e || !rows.contains(e)) return;
    const [r, i] = e.dataset.at.split(" ").map(Number);
    if (r === at() && i !== undefined && i !== picked.to) choose(r, picked.from, i);
  });
  scroll.addEventListener("scroll", paint);
  which.addEventListener("change", () => { name = which.value; picked = null; sheet = null; draw(); which.blur(); });

  let asked = ""; // what the sheet is of
  let busy = false;
  let since = 0;
  const get = async (key) => {
    busy = true;
    since = performance.now();
    try {
      const answer = await (await fetch(`track/${l().id}/${name}`)).json();
      if (!answer.error) {
        // The same units stay chosen when columns come and go.
        const old = picked && [picked.from, picked.to].map((i) => sheet?.units[i]?.number);
        sheet = answer;
        if (old) {
          const [from, to] = old.map((n) => sheet.units.findIndex((u) => u.number === n));
          picked = from < 0 || to < 0 ? null : { ...picked, from, to };
        }
        asked = key;
        follow();
      }
    } catch { /* The page says already that Lumora is not answering. */ }
    busy = false;
    draw();
  };
  const fill = filled(which, (a) => new Option(title(a), a));
  const draw = () => {
    const all = state.attributes.map((a) => a.name);
    if (all.length && !all.includes(name)) [name] = all;
    fill(all);
    if (which.value !== name) which.value = name;
    const key = JSON.stringify([l().id, name, state.edits, state.selection]);
    if (key !== asked && !busy && performance.now() - since > FRESH) get(key);
    if (!sheet) return;
    const chosen = state.selection.length > 0;
    setText(whose, `${chosen ? "What is selected" : "All that the list sets"}${sheet.more ? `, the first ${sheet.units.length}` : ""}`);
    none.hidden = sheet.cues.length > 0 && sheet.units.length > 0;
    setText(none, !sheet.cues.length ? "No cues yet." : chosen ? `What is selected has no ${title(name).toLowerCase()}.` : `No cue sets ${title(name).toLowerCase()}. Select units to see and set it.`);
    head.hidden = rows.hidden = !none.hidden;
    if (!none.hidden) { picked = null; form.hidden = true; }
    paint();
  };
  return { draw, fit: paint };
}
