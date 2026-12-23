"use strict";
// For the page of a part that a plugin has on the canvas. Lumora puts this, the
// colours of theme.css and the looks of base.css in the page by itself.
//
//   lumora.on((now) => { ... })     called at once and when something changes
//   lumora.set({ speed: 4 })        change settings of the plugin. null removes one
//   lumora.do("Go")                 do something, if the plugin may
//
// `now` has:
//   settings   what was set, by all parts of the plugin and on all screens. It is
//              saved in the show, and the program of the plugin asks for it with
//              {"Ask": "Settings"}
//   shows      what the program last gave with {"Show": ...}, or null
//   plugin     { name, may, running }
//   master, blackout, tempo, beat, paused, sending
//   lists      [{ number, name, active, cue, cue_name, level, can_go, chosen }]
//   units      [{ number, selected, levels }], only after lumora.on(..., { units: true })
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
  addEventListener("message", (event) => {
    if (event.source !== parent || event.data?.lumora !== 1) return;
    now = { ...now, ...event.data.now };
    heard();
  });
  return {
    on(listener, { units = false } = {}) {
      listeners.push(listener);
      tell({ hello: true, units });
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
  };
})();
