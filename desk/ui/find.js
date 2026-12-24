"use strict";
// One field that finds everything: what the desk can do, what is in the show,
// the pages and the menus. A command can be written in it too.

let actions = [];
fetch("actions").then((r) => r.json()).then((all) => { actions = all; }).catch(() => {
  // It still finds what is in the show.
});

const FOUND = 40; // rows at most

/** Everything that is not an action: what it is called, what it is, what a press does, and how. */
function thingsToFind() {
  const does = (line) => ({ line, act: () => send([line], null, "typed") });
  const marks = (o) => `${o.tags.join(" ")} ${o.note}`;
  const several = state.lists.length > 1;
  return [
    ...state.groups.map((o) => ({ name: o.name, is: `Group ${o.number}`, verb: "Select", colour: o.colour, also: marks(o), ...does(`f group ${o.number}`) })),
    ...state.presets.map((o) => ({ name: o.name, is: `Preset ${o.number}`, verb: "Use", colour: o.colour, also: marks(o), ...does(`use ${o.number}`) })),
    ...state.macros.map((o) => ({ name: o.name, is: `Macro ${o.number}`, verb: "Run", colour: o.colour, also: marks(o), ...does(`run ${o.number}`) })),
    ...state.lists.flatMap((l) => [
      ...(several ? [{ name: listName(l), is: `Cue list ${l.shown}`, verb: "Work with it", colour: l.colour, also: marks(l), ...does(`list ${l.number}`) }] : []),
      ...cuesOf(l).map((c) => ({ name: c.name || `Cue ${c.number}`, is: `Cue ${c.number}${several ? ` in ${listName(l)}` : ""}`, verb: "Start", colour: c.colour, also: marks(c), ...does(`c ${c.number} ${l.number}`) })),
    ]),
    ...state.lists.flatMap((l) => [["Go", "g"], ["Back", "b"], ["Release", "r"]].map(([name, word]) => ({ name: `${name} in ${listName(l)}`, is: `Cue list ${l.shown}`, verb: "Do it", colour: l.colour, ...does(`${word} ${l.number}`) }))),
    ...state.units.map((u) => ({ name: `Unit ${u.number}`, is: state.types.find((t) => t.name === u.type)?.label ?? u.type, verb: "Select", ...does(`f ${u.number}`) })),
    ...pages.flatMap((q) => [
      { name: q.name, is: "Page", verb: "Go there", act: () => go(q) },
      ...q.areas.map((a) => ({ name: a.name, is: `Area on ${q.name}`, verb: "Go there", colour: a.colour, act: () => go(q, a) })),
    ]),
    ...Object.keys(menus).map((name) => ({ name, is: "Menu", verb: "Open", act: () => document.querySelector(`[data-menu="${name}"]`).click() })),
    ...state.deleted.map(([number, what]) => ({ name: what[0].toUpperCase() + what.slice(1), is: "Deleted", verb: "Bring back", act: () => send([`restore ${number}`], null, "typed") })),
  ];
}

/** How well `o` fits the words, the lowest first, or null. */
function fits(o, words) {
  const name = o.name.toLowerCase();
  const all = `${name} ${o.is} ${o.also ?? ""}`.toLowerCase();
  if (!words.every((w) => all.includes(w))) return null;
  const whole = words.join(" ");
  if (name === whole || o.is.toLowerCase() === whole) return 0;
  if (name.startsWith(whole)) return 1;
  const starts = (text) => words.every((w) => text.split(/[\s:]+/).some((part) => part.startsWith(w)));
  return starts(name) ? 2 : starts(all) ? 3 : 4;
}

/** With `take`, what is chosen is not done but given to that as a command. */
function find(from, take = null, wanted = "A name, a number, a tag, or what you want to do") {
  const line = field("Find", { placeholder: wanted, spellcheck: false, autocapitalize: "off" });
  const rows = make("ul");
  rows.id = "found";
  rows.role = "listbox";
  Object.assign(line, { role: "combobox", ariaExpanded: true });
  line.setAttribute("aria-controls", "found");
  let found = [];
  let at = 0;
  const point = (n) => {
    at = n;
    [...rows.children].forEach((row, i) => { row.ariaSelected = i === at; });
    const row = rows.children[at];
    line.setAttribute("aria-activedescendant", row?.id ?? "");
    row?.scrollIntoView({ block: "nearest" });
  };
  const look = () => {
    const text = line.value.trim();
    const words = text.toLowerCase().split(/\s+/).filter(Boolean);
    const first = text.split(/\s+/)[0];
    const command = words.length > 1 && (actions.some((a) => a.start.split(" ")[0] === first) || state.attributes.some((a) => a.name === first));
    const put = (a) => () => { line.value = `${a.start} `.trimStart(); line.focus(); look(); };
    const does = actions.map((a) => ({
      name: a.name, is: a.form, verb: a.asks ? "Fill in" : a.tells ? "Show" : "Do it", stays: a.asks || a.tells, line: a.asks ? null : a.start,
      act: a.asks ? put(a) : () => send([a.start], null, "typed"),
      of: command && a.start.split(" ")[0] === first,
    }));
    const scored = words.length ? [...thingsToFind().filter((o) => !take || o.line), ...does].map((o) => [fits(o, words) ?? (o.of ? 5 : null), o]).filter(([n]) => n !== null) : [];
    scored.sort((a, b) => a[0] - b[0]);
    found = scored.map(([, o]) => o);
    // As it is written, unless something is called that.
    if (command) found.splice(scored[0]?.[0] < 2 ? 1 : 0, 0, { name: text, is: "Command", verb: "Do it", stays: true, line: text, act: () => { send([text], null, "typed"); line.select(); } });
    found = found.slice(0, FOUND);
    rows.replaceChildren(...found.map((o, i) => {
      const row = make("li");
      row.id = `found-${i}`;
      row.role = "option";
      const keys = make("i");
      if (o.line && !take) {
        keys.append(...keyFor(o.line).map((key) => make("kbd", "", key)));
        const b = button("Set key", (event) => {
          event.stopPropagation();
          askForKey(b, o.line, () => line.focus());
        });
        b.title = "Press it, and then a key on the keyboard";
        b.tabIndex = -1;
        keys.append(b);
      }
      row.append(make("b", "", o.name), make("span", "", o.is), keys, make("em", "", take && o.line ? "Add" : o.verb));
      marked(row, o.colour ?? null);
      row.addEventListener("click", () => choose(o));
      return row;
    }));
    none.hidden = found.length > 0;
    setText(none, words.length ? "Nothing is called that." : "Groups, presets, cues, units, pages, menus and everything Lumora can do. Commands work here too, such as store 5.");
    point(0);
  };
  const choose = (o) => {
    if (take && o.line) { closeAll(); return take(o.line); }
    if (!o.stays) closeAll();
    o.act();
  };
  const none = make("p");
  line.addEventListener("input", look);
  line.addEventListener("keydown", (event) => {
    const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
    if (step && found.length) {
      event.preventDefault();
      point((at + step + found.length) % found.length);
    }
    if (event.key === "Enter" && found[at]) choose(found[at]);
  });
  openMenu(from, "find", [line, rows, none]);
  if (!line.isConnected) return;
  look();
  line.focus();
}

const findButton = signed("find", "Find", () => { if (state && pages) find(findButton); });
findButton.id = "find";
findButton.title = "Find anything (Ctrl or ⌘ and K)";
findButton.ariaExpanded = false;
$("menus").after(findButton);
document.addEventListener("keydown", (event) => {
  if (event.key.toLowerCase() !== "k" || !(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
  event.preventDefault();
  findButton.click();
});
