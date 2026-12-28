"use strict";
// The track sheet: a row for each cue of a list and a column for each unit, for one
// attribute. Lumora tells what each cue sets, see desk/src/track.rs. What goes on from
// the cues before, and how far a change would go, is found here. A range of cues and a
// range of units can be chosen at once. Offsets and effect values that the list sets are
// only shown.

const ROW = 30; // px, as in canvas.css
const FRESH = 250; // ms between questions while something changes
const NOT_HERE = "Offsets and effects are not changed here";
const FORMS = ["Sine", "Ramp", "Step", "Cosine"]; // by code, see engine/src/effects.rs
/** How the parts of an effect that are not a level are told. */
const PART_WORDS = {
  form: (v) => FORMS[v] ?? FORMS[0],
  speed: (v) => `${v / 100} BPM`,
  beats: (v) => (v ? `${v / 100} ${v === 100 ? "beat" : "beats"}` : "no beat"),
  phase: (v) => `${Number(((v / 65536) * 100).toFixed(0))}%`,
  width: (v) => `${Number(((v / 65536) * 100).toFixed(0))}%`,
  // As `offset_of` there.
  offset: (v, physical) => offsetText((v - 32768) * 2, physical),
};

function trackSheet(body, o) {
  const which = make("select");
  which.ariaLabel = "What is shown";
  which.title = "Which values are shown";
  const whose = make("span");
  const family = sheetSelect("Tracking attribute family", [["all", "All attributes"], ["dimmer", "Intensity"], ["position", "Position"], ["colour", "Color"], ["beam", "Beam"]]);
  const filter = make("select");
  filter.ariaLabel = "Tracking cue filter";
  filter.append(new Option("All cues", "all"), new Option("Changes only", "changes"), new Option("Stored only", "stored"));
  const sources = make("input");
  sources.type = "checkbox";
  sources.ariaLabel = "Show sources";
  const sourceLabel = make("label", "row");
  sourceLabel.append(sources, " Sources");
  const top = make("div", "row");
  top.append(family, which, filter, sourceLabel, whose);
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
  const TYPE = "Percent, 45deg, 4000K or dmx 128. 20 thru 80 spreads over the units";
  value.title = TYPE;
  const set = make("button", "", "Set");
  const off = button("As before", () => change("off"));
  off.title = "The cue says nothing about it, so it goes on as in the cue before";
  const release = button("Release", () => change("release"));
  release.title = "This cue lets go of it";
  const block = button("Block", () => {
    if (!fresh()) return say("The sheet has changed; choose again after it refreshes.", true);
    if (sheet.only_shown) return say(NOT_HERE, true);
    send(inList(o, [`${block.dataset.word} ${sheet.cues[span()[0]].number} ${name} for ${chosenUnits()}`]), newGesture());
  });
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
  let also = []; // offsets and effect values that the list sets
  let states = []; // for each cue and unit: [value, is it set there, preset, source], or null
  let visible = []; // full cue indices, not a renumbered tracking list
  let generation = 0;
  let picked = null; // { cue: id, last: id, from, to }: from cue to last, and columns
  let shown = "";
  let far = ""; // "" is as the list has it, or only, track, or the id of a cue

  const l = () => theList(o);
  const rowOf = (id) => sheet?.cues.findIndex((c) => c.id === id) ?? -1;
  /** The first and the last chosen row, or null when a cue at an end is gone. */
  const span = () => {
    const ends = [rowOf(picked?.cue), rowOf(picked?.last)];
    return ends.includes(-1) ? null : ends.sort((a, b) => a - b);
  };
  const columns = () => [Math.min(picked.from, picked.to), Math.max(picked.from, picked.to)];
  const isIn = (i) => { const [from, to] = columns(); return i >= from && i <= to; };

  const follow = () => {
    states = trackedRows(sheet);
    visible = visibleTrackRows(sheet, states, filter.value, sources.checked);
    generation++;
  };
  const filterChanged = () => {
    picked = null;
    far = "";
    scroll.scrollTop = 0;
    if (sheet) follow();
    draw();
  };
  filter.addEventListener("change", filterChanged);
  sources.addEventListener("change", filterChanged);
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
  const words = (v, i) => {
    if (v === null) return "–";
    const { physical } = sheet.units[i];
    const told = sheet.only_shown && PART_WORDS[name.slice(name.lastIndexOf(".") + 1)];
    return (told ? told(v, physical) : valueText(v, physical, 0)).replace("dmx ", "");
  };
  const paint = () => {
    if (!sheet) return;
    const [upper, lower] = span() ?? [-1, -1];
    const lasts = upper < 0 || sheet.only_shown ? [] : sheet.units.map((_, i) => (isIn(i) ? Math.min(end(lower), reach(lower, i)) : -1));
    // Only what is in sight, as a show can have many cues.
    const first = Math.max(0, Math.floor(scroll.scrollTop / ROW) - 4);
    const last = Math.min(visible.length, first + Math.ceil(scroll.clientHeight / ROW) + 8);
    const now = l().cue;
    const all = JSON.stringify([first, last, picked, now, showing, far, l().cue_only, name, generation]);
    scroll.classList.toggle("show-sources", sources.checked);
    if (all === shown) return;
    shown = all;
    scroll.style.setProperty("--units", sheet.units.length);
    head.replaceChildren(make("span", "cue", "Cue"), ...sheet.units.map((u) => make("span", "", u.number)));
    rows.style.height = `${visible.length * ROW}px`;
    rows.replaceChildren(...visible.slice(first, last).map((r, k) => {
      const row = states[r];
      const c = sheet.cues[r];
      const e = make("div", `line${c.number === now ? " live" : ""}${c.block ? " block" : ""}`);
      e.style.top = `${(first + k) * ROW}px`;
      const called = make("button", "cue", cueWords(c));
      called.type = "button";
      called.title = `${c.block ? "Blocked, so nothing goes on into it. " : ""}Choose all units in this cue`;
      called.dataset.at = r;
      e.append(called, ...row.map((state, i) => {
        const chosen = r >= upper && r <= lower && isIn(i);
        const b = make("button", [state?.[1] ? "set" : "", (state?.[2] || state?.[3]) ? "preset" : "", chosen ? "on" : "", r > lower && r <= lasts[i] ? "reached" : ""].join(" "), state ? words(state[0], i) : "");
        const source = sheetSourceText(state?.[3]) || (state?.[2] ? `Preset ${state[2]}` : "");
        if (sources.checked && source) b.append(make("small", "sheet-source", source));
        b.type = "button";
        b.dataset.at = `${r} ${i}`;
        b.tabIndex = -1;
        b.ariaLabel = `Cue ${c.number}, unit ${sheet.units[i].number}, ${state ? words(state[0], i) : "nothing"}`;
        if (source) b.title = source;
        if (state) b.ariaLabel += `, ${state[1] ? "stored" : "tracked"}${source ? ", " + source : ""}`;
        return b;
      }));
      return e;
    }));
    form.hidden = upper < 0;
    if (upper < 0) return;
    const several = lower > upper;
    const [from, to] = columns();
    const units = from === to ? `unit ${sheet.units[from].number}` : `units ${sheet.units[from].number} to ${sheet.units[to].number}`;
    const cues = several ? `Cues ${cueWords(sheet.cues[upper])} to ${cueWords(sheet.cues[lower])}` : `Cue ${cueWords(sheet.cues[upper])}`;
    const only = sheet.only_shown;
    setText(about, `${cues}, ${units}${only ? `. ${NOT_HERE}` : ""}`);
    // The field keeps the focus, so that the arrows and Escape still work.
    value.readOnly = only;
    value.placeholder = only ? "–" : "50";
    value.title = only ? NOT_HERE : TYPE;
    if (only) value.value = "";
    goes.hidden = only;
    set.disabled = release.disabled = only;
    if (only) {
      off.disabled = block.disabled = true;
      block.dataset.word = "block";
      setText(block, "Block");
      block.title = NOT_HERE;
      return;
    }
    drawGoes(upper, lower, from, to);
    const chosen_ = states.slice(upper, lower + 1).flatMap((row) => row.slice(from, to + 1));
    off.disabled = !chosen_.some((s) => s?.[1]);
    if (several) {
      block.dataset.word = "block";
      setText(block, "Block");
      block.title = "Block and Unblock are for one cue";
      block.disabled = true;
      return;
    }
    // What goes on into the cue can be blocked. Without any, what is the same as
    // before can go on again.
    const before = upper > 0 ? states[upper - 1].slice(from, to + 1) : [];
    const same = (s, i) => s?.[1] && (s[0] === null ? !before[i] || before[i][0] === null : before[i] && before[i][0] === s[0] && before[i][2] === s[2] && JSON.stringify(before[i][3]) === JSON.stringify(s[3]));
    const open = chosen_.some((s) => s && !s[1]);
    block.dataset.word = open || !chosen_.some(same) ? "block" : "unblock";
    setText(block, open || !chosen_.some(same) ? "Block" : "Unblock");
    block.title = open || !chosen_.some(same) ? "Let this cue set it itself, so that changes in the cues before stop here" : "Let it go on from the cue before. The light is the same";
    block.disabled = sheet.cues[upper].block || !(open || chosen_.some(same));
  };

  let offered = "";
  const drawGoes = (upper, lower, from, to) => {
    // One can only go on to a cue that is after it, and only from one cue.
    const several = lower > upper;
    const later = several ? [] : sheet.cues.slice(lower + 1);
    if (far && far !== "only" && far !== "track" && !later.some((c) => c.id === far)) far = "";
    const till = Math.max(...sheet.units.slice(from, to + 1).map((_, i) => reach(lower, from + i)));
    const these = several ? "these cues" : "this cue";
    const track = till === lower ? `Stops after ${these}` : `Goes on to ${till === states.length - 1 ? "the end of the list" : `cue ${sheet.cues[till].number}`}`;
    const between = several ? [] : sheet.cues.slice(lower + 1, till);
    const all = [["track", track], ["only", several ? "These cues only" : "This cue only"], ...between.map((c) => [c.id, `Goes on to cue ${c.number}`])];
    const key = JSON.stringify(all);
    if (key !== offered) {
      offered = key;
      goes.replaceChildren(...all.map(([v, t]) => new Option(t, v)));
    }
    if (!all.some(([v]) => v === far)) far = "";
    goes.value = far || (l().cue_only ? "only" : "track");
  };
  goes.addEventListener("change", () => { far = goes.value; paint(); value.focus({ preventScroll: true }); });

  /** Choose the cues from row `anchor` to row `r`, and show row `r`. */
  const choose = (r, from, to = from, anchor = r) => {
    if (!sheet?.cues[r] || !sheet.units[from] || !sheet.units[to]) return;
    const at = visible.indexOf(r);
    const anchorAt = visible.indexOf(anchor);
    if (at < 0 || anchorAt < 0) return;
    if (Math.abs(at - anchorAt) !== Math.abs(r - anchor)) {
      say("This range includes hidden cues. Choose All cues before editing the whole range.", true);
      return;
    }
    const [cue, last] = [sheet.cues[anchor].id, sheet.cues[r].id];
    if ((cue !== last || picked?.cue !== cue || picked.last !== last) && far !== "only" && far !== "track") far = "";
    picked = { cue, last, from, to };
    form.hidden = false;
    paint();
    scroll.scrollTop = Math.min(at * ROW, Math.max(scroll.scrollTop, (at + 2) * ROW - scroll.clientHeight));
    const wide = head.children[to + 1];
    const start = head.firstChild.offsetWidth;
    scroll.scrollLeft = Math.min(wide.offsetLeft - start, Math.max(scroll.scrollLeft, wide.offsetLeft + wide.offsetWidth - scroll.clientWidth));
    paint();
    value.focus({ preventScroll: true });
    value.select();
  };
  const change = (to) => {
    const chosen = span();
    if (!chosen) return;
    if (!fresh()) return say("The sheet has changed; choose again after it refreshes.", true);
    if (sheet.only_shown) return say(NOT_HERE, true);
    const [first, end_] = chosen.map((r) => sheet.cues[r].number);
    const cues = chosen[0] === chosen[1] ? first : `${first} thru ${end_}`;
    const last = sheet.cues.find((c) => c.id === far);
    const till = last ? ` to ${last.number}` : far ? ` ${far}` : "";
    ask(...inList(o, [`in ${cues} ${name} ${to}${till} for ${chosenUnits()}`]));
  };
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (sheet?.only_shown) return say(NOT_HERE, true);
    if (!value.value.trim()) return say("Write a value first, such as 50.", true);
    change(value.value.trim());
    value.select();
  });
  // Up and down go through the cues. Sideways is for the text, unless there is none.
  value.addEventListener("keydown", (event) => {
    const by = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ...(value.value ? {} : { ArrowLeft: [0, -1], ArrowRight: [0, 1] }) }[event.key];
    if (event.key === "Escape") { picked = null; value.blur(); paint(); }
    if (!by || !span()) return;
    event.preventDefault();
    // As with units, a step from a range goes on from the end that was chosen last.
    if (by[0]) choose(visible[visible.indexOf(rowOf(picked.last)) + by[0]], picked.from, picked.to);
    else choose(rowOf(picked.last), picked.to + by[1], picked.to + by[1], rowOf(picked.cue));
  });

  const cellAt = (event) => document.elementFromPoint(event.clientX, event.clientY)?.closest?.("[data-at]");
  /** A click on a cell, or on the name of a cue without `i`. With Shift it goes from
   * what is chosen to there. */
  const press = (r, i, shift) => {
    const more = shift && span();
    const anchor = more ? rowOf(picked.cue) : r;
    if (i === undefined) choose(r, 0, sheet.units.length - 1, anchor);
    else choose(r, more ? picked.from : i, i, anchor);
  };
  let drag = null; // where the mouse went down, and whether it was on a name
  rows.addEventListener("pointerdown", (event) => {
    const e = event.button === 0 && event.target.closest("[data-at]");
    if (!e) return;
    const [r, i] = e.dataset.at.split(" ").map(Number);
    event.preventDefault(); // The focus goes to the field.
    drag = event.pointerType === "mouse" ? { x: event.clientX, y: event.clientY, name: i === undefined, moved: false } : null;
    press(r, i, event.shiftKey);
  });
  rows.addEventListener("click", (event) => {
    // With the keyboard, as there is no pointerdown.
    if (event.detail === 0 && event.target.matches(".cue")) press(Number(event.target.dataset.at), undefined, event.shiftKey);
  });
  rows.addEventListener("pointermove", (event) => {
    if (!drag || !(event.buttons & 1)) { drag = null; return; }
    // The sheet may have scrolled under a click, so a shaking hand is not a drag.
    drag.moved ||= Math.hypot(event.clientX - drag.x, event.clientY - drag.y) > 4;
    const e = drag.moved && cellAt(event);
    if (!e || !rows.contains(e) || !span()) return;
    const [r, i] = e.dataset.at.split(" ").map(Number);
    const to = drag.name ? picked.to : i ?? picked.to;
    if (r !== rowOf(picked.last) || to !== picked.to) choose(r, picked.from, to, rowOf(picked.cue));
  });
  scroll.addEventListener("scroll", paint);
  /** Show another attribute. Nothing of the one before stays to be pressed. */
  const look = (other) => {
    name = other;
    picked = sheet = null;
    asked = shown = "";
    form.hidden = true;
    rows.replaceChildren();
  };
  which.addEventListener("change", () => { look(which.value); draw(); which.blur(); });
  family.addEventListener("change", () => { draw(); family.blur(); });

  let asked = ""; // what the sheet is of
  let context = "";
  let busy = false;
  let since = 0;
  const contextNow = () => JSON.stringify([state.opened, l().id, name, state.selection, state.programmers.find(p => p.chosen)?.number]);
  const fresh = () => sheet && span() && asked === JSON.stringify([contextNow(), state.edits]);
  const get = async (key) => {
    busy = true;
    since = performance.now();
    const of = name, list = l().id, opened = state.opened, requestedContext = context;
    try {
      const answer = await (await fetch(`track/${list}/${name}`)).json();
      // Another attribute may have been chosen since.
      if (!answer.error && of === name && list === l().id && opened === state.opened && requestedContext === context && key === JSON.stringify([contextNow(), state.edits])) {
        also = answer.also;
        // The same units stay chosen when columns come and go.
        const old = picked && [picked.from, picked.to].map((i) => sheet?.units[i]?.id ?? sheet?.units[i]?.number);
        sheet = answer;
        if (old) {
          const [from, to] = old.map((n) => sheet.units.findIndex((u) => (u.id ?? u.number) === n));
          picked = from < 0 || to < 0 ? null : { ...picked, from, to };
        }
        asked = key;
        follow();
        // A selected row can stop matching a filter after an edit.
        if (picked && (!span() || !visible.includes(rowOf(picked.cue)) || !visible.includes(rowOf(picked.last))
            || Math.abs(visible.indexOf(rowOf(picked.cue)) - visible.indexOf(rowOf(picked.last))) !== Math.abs(rowOf(picked.cue) - rowOf(picked.last)))) picked = null;
      }
    } catch { /* The page says already that Lumora is not answering. */ }
    busy = false;
    draw();
  };
  const fill = filled(which, (a) => new Option(title(a), a));
  const draw = () => {
    const names = state.attributes.filter(a => family.value === "all" || a.family === family.value).map(a => a.name);
    const all = [...names, ...also.filter(a => family.value === "all" || names.includes(a.split(".")[0]))];
    // When the list no longer sets an offset or effect value, back to what it is of.
    const [of] = name.split(".");
    if (all.length && !all.includes(name)) look(all.includes(of) ? of : all[0]);
    which.disabled = !all.length;
    if (!all.length) { head.hidden = rows.hidden = form.hidden = true; none.hidden = false; setText(none, "No attributes in this family."); return; }
    fill(all);
    if (which.value !== name) which.value = name;
    const nextContext = contextNow();
    if (context !== nextContext) {
      context = nextContext;
      picked = sheet = null;
      form.hidden = true;
      head.replaceChildren(); rows.replaceChildren();
      asked = shown = "";
    }
    const key = JSON.stringify([nextContext, state.edits]);
    if (key !== asked && !busy && performance.now() - since > FRESH) get(key);
    if (!sheet) return;
    const chosen = state.selection.length > 0;
    setText(whose, `${chosen ? "Selected fixtures" : "Fixtures in list"} · ${visible.length}/${sheet.cues.length} cues${sheet.more ? ` · first ${sheet.units.length} fixtures` : ""}`);
    none.hidden = sheet.cues.length > 0 && sheet.units.length > 0 && visible.length > 0;
    setText(none, !sheet.cues.length ? "No cues yet." : sheet.units.length && !visible.length ? "No cues match this filter." : chosen ? `What is selected has no ${title(name).toLowerCase()}.` : `No cue sets ${title(name).toLowerCase()}. Select units to see ${sheet.only_shown ? "it" : "and set it"}.`);
    head.hidden = rows.hidden = !none.hidden;
    if (!none.hidden) { picked = null; form.hidden = true; }
    paint();
  };
  return { draw, fit: paint };
}
