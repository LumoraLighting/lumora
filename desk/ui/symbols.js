"use strict";
// Every symbol of the canvas, drawn with lines in a square of 24. To change one,
// change its path here. Colour, size and thickness are in theme.css.
const SYMBOLS = {
  blackout: "M8 14a5.5 5.5 0 1 1 8 0c-1 1-1.5 2-1.5 3h-5c0-1-.5-2-1.5-3zM10 20.5h4M4 4l16 16",
  freeze: "M12 3v18M4.2 7.5l15.6 9M4.2 16.5l15.6-9M9.5 4.5L12 7l2.5-2.5M9.5 19.5L12 17l2.5 2.5",
  undo: "M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3",
  redo: "M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3",
  away: "M6 6l12 12M18 6L6 18",
  closer: "M12 5v14M5 12h14",
  farther: "M5 12h14",
  all: "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5",
  find: "M15.5 15.5L21 21M4 10.5a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0-13 0",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  remove: "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13",
};

function symbol(name) {
  const e = svg("svg", { viewBox: "0 0 24 24", class: "symbol", "aria-hidden": "true" });
  e.append(svg("path", { d: SYMBOLS[name] }));
  return e;
}
