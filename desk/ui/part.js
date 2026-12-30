"use strict";
// For the page of a part that a plugin has on the canvas. Lumora puts this, the
// colours of theme.css and the looks of base.css in the page by itself.
//
//   lumora.on((now) => { ... })     called at once and when something changes
//   lumora.set({ speed: 4 })        change settings of the plugin. null removes one
//   lumora.do("Go")                 do something, if the plugin may
//   lumora.start(cue)               start one of the cues below, if it may play
//
// `now` has:
//   settings   what was set, by all parts of the plugin and on all screens. It is
//              saved in the show, and the program of the plugin asks for it with
//              {"Ask": "Settings"}
//   own        what was chosen for this copy of the part, while the canvas is edited:
//              by the ids in `choose` of plugin.json, and only what was chosen. A cue
//              is { list, id }, a list its number, a text a string, a switch true,
//              and a colour n is var(--mark-n)
//   shows      what the program last gave with {"Show": ...}, or null
//   plugin     { name, may, running }
//   master, blackout, freeze, tempo, beat, paused, sending
//   lists      [{ number, shown, name, colour, note, tags, active, cue, cue_name, level,
//                can_go, chosen, follow_left }]. `number` is for orders and never changes.
//                `shown` is the number that people see. follow_left is in seconds,
//                null if no cue comes by itself
//   cues       [{ list, id, number, name, colour, note, tags, current, next }], of all lists
//              and in order, only after lumora.on(..., { cues: true }). To remember a cue in the
//              settings, keep its list and id: { list, id } is enough for lumora.start
//   units      [{ number, selected, levels }], only after lumora.on(..., { units: true })
//   geometry   [{ id, number, place, selected }], only after lumora.on(..., { geometry: true }),
//              stable fixture IDs and existing show/MVR coordinates in metres (no light values).
//   timelines, transport, opened: read-only timeline summaries and exact frame/seconds
//              for active timelines, only after lumora.on(..., { timelines: true }).
//
// `lumora.do` takes what `Do` in engine/src/wire.rs has, such as "Go", "Tap",
// {"List": [2, "Go"]}, {"Master": 65535} or {"Blackout": true}.
//
// The page is on its own: it cannot load anything, and nothing it does reaches
// the rest of Lumora but through these. A script in it can be written in the page.

const lumora = (() => {
  const listeners = [];
  const mine = new Map(); // settings on their way: name to value and time
  let now = null;

  const tell = (message) => parent.postMessage({ lumora: 1, ...message }, "*");
  const heard = () => {
    if (!now) return;
    // What was set just now is not in the news yet, and must not jump back.
    const settings = { ...now.settings };
    for (const [name, { value, until }] of mine) {
      if (performance.now() > until) mine.delete(name);
      else if (value === null) delete settings[name];
      else settings[name] = value;
    }
    for (const listener of listeners) listener({ ...now, settings });
  };
  // After a press, the keys of the keyboard are for the canvas, unless something is written here.
  addEventListener("click", (event) => {
    if (!event.target.closest?.("input, select, textarea, [contenteditable]")) tell({ back: true });
  });
  addEventListener("message", (event) => {
    if (event.source !== parent || event.data?.lumora !== 1) return;
    if (event.data.rows === "dense" || event.data.rows === "roomy") {
      document.documentElement.dataset.rows = event.data.rows;
      return;
    }
    now = { ...now, ...event.data.now };
    heard();
  });
  return {
    on(listener, { units = false, cues = false, timelines = false, geometry = false } = {}) {
      listeners.push(listener);
      tell({ hello: true, units, cues, timelines, geometry });
      heard();
    },
    set(settings) {
      const until = performance.now() + 600;
      for (const [name, value] of Object.entries(settings)) mine.set(name, { value, until });
      tell({ set: settings });
      // Once more after that, in case Lumora did not take it.
      setTimeout(heard, 650);
    },
    do(what) { tell({ do: what }); },
    start({ list, id }) { tell({ do: { List: [list, { Goto: id }] } }); },
  };
})();
