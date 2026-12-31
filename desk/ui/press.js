"use strict";
// A button on the canvas that does what was chosen for it. The commands are kept
// in the page of the show, in pieces with ids, and the state has what each of them
// is now. See Part::lines in desk/src/canvas.rs.

const WAYS = {
  press: ["Press", "When it is pressed"],
  let_go: ["Let go", "When it is let go. With Press, it can be on only while it is held down"],
  double: ["Twice", "When it is pressed twice. Press then waits a moment, to see if there comes another"],
  hold: ["Hold", "When it is held down for half a second. Press then waits until it is let go"],
  shift: ["With Shift", "In place of all the others, when it is pressed with Shift on the keyboard"],
};
const HOLD = 500;
const TWICE = 300;

const piecesOf = (o) => (o.type === "button" ? Object.keys(WAYS).flatMap((way) => (o.own?.[way] ?? []).flat()) : []);

const fresh = new Map(); // what was chosen here, until the state has it
/** The command now, or null if what it is for is gone, and what it does. */
function doing(kept) {
  const key = JSON.stringify(kept);
  const [, line, does] = state.buttons.find(([k]) => JSON.stringify(k) === key) ?? fresh.get(key) ?? [kept, null, "Not ready yet"];
  return { line, does: does[0].toUpperCase() + does.slice(1) };
}

function doAll(lines = []) {
  const all = lines.map(doing);
  const ready = all.map((d) => d.line).filter(Boolean);
  // What several change is taken back with one Undo.
  if (ready.length) send(ready, ready.length > 1 ? newGesture() : null, ready.some(tells) ? "typed" : null);
  const gone = all.find((d) => d.line === null);
  if (gone) say(`${gone.does}.`, true);
}

/** Tell a press, two, and a long one from each other on `b`. Each does one of them. */
function pressed(b, own) {
  let down = false;
  let settled = false; // whether it is known which it was
  let after = false; // whether letting go does something
  let timer = null;
  let second = null; // waits for another press
  let over = null; // listens for the end of this press
  const has = (way) => own[way]?.length > 0;
  const settle = (way) => { settled = true; doAll(own[way]); };
  const start = (shift) => {
    if (down) return;
    down = after = true;
    settled = false;
    b.classList.add("down");
    if (shift && has("shift")) { after = false; return settle("shift"); }
    if (second !== null) {
      clearTimeout(second);
      second = null;
      return settle("double");
    }
    if (has("hold")) timer = setTimeout(settle, HOLD, "hold");
    else if (has("double")) timer = setTimeout(settle, TWICE, "press");
    else settle("press");
  };
  const end = () => {
    if (!down) return;
    down = false;
    over?.abort(); // or it would end the next press
    clearTimeout(timer);
    b.classList.remove("down");
    if (settled) { if (after) doAll(own.let_go); return; }
    const both = () => { second = null; doAll(own.press); doAll(own.let_go); };
    if (has("double")) second = setTimeout(both, TWICE);
    else both();
  };
  b.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || down) return;
    start(event.shiftKey);
    // Wherever it is let go, and also if the button is no longer there.
    over = new AbortController();
    const up = (e) => { if (e.type === "blur" || e.pointerId === event.pointerId) end(); };
    for (const name of ["pointerup", "pointercancel", "blur"]) addEventListener(name, up, { signal: over.signal });
  });
  // A long press with a finger is not a wish for a menu.
  b.addEventListener("contextmenu", (event) => { if (down) event.preventDefault(); });
  b.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || !["Enter", " "].includes(event.key)) return;
    event.preventDefault();
    if (event.repeat || down) return;
    start(event.shiftKey);
    // As with the pointer: the button can be gone when the key comes up.
    over = new AbortController();
    const up = (e) => { if (e.type === "blur" || e.key === event.key) end(); };
    for (const name of ["keyup", "blur"]) addEventListener(name, up, { signal: over.signal });
  });
  // The window ends the press. A key from an earlier one must not.
  b.addEventListener("keyup", (event) => { if (["Enter", " "].includes(event.key)) event.preventDefault(); });
  b.addEventListener("blur", end);
  // From a program that reads the screen, there is only this.
  b.addEventListener("click", (event) => { if (event.detail === 0 && !down) { start(false); end(); } });
}

/** Whether one of the cues that a press starts is on. */
const isOn = (lines = []) => lines.some(([word, piece]) => {
  const list = state.lists.find((l) => l.id === (piece?.cue?.[0] ?? piece?.list));
  if (!list?.active) return false;
  return piece.cue ? cuesOf(list).some((c) => c.id === piece.cue[1] && c.current) : word.text === "g";
});

parts.button = {
  name: "Button", about: "Does what you choose, when it is pressed, held or let go", group: WAY, size: [220, 90], bare: true,
  make(body, o) {
    const own = o.own ?? {};
    const b = make("button", "jump act");
    b.type = "button";
    const name = make("span");
    const about = make("small");
    if (own.colour) b.style.setProperty("--mark", mark(own.colour));
    b.append(name, about);
    pressed(b, own);
    body.append(b);
    return {
      draw() {
        const way = Object.keys(WAYS).find((w) => own[w]?.length);
        const all = (own[way] ?? []).map(doing);
        const does = all.map((d) => d.does).join(", ");
        setText(name, o.text || does || "Press Edit to choose what it does");
        b.classList.toggle("unset", !o.text && !does);
        setText(about, o.text ? does : "");
        const gone = Object.keys(WAYS).flatMap((w) => own[w] ?? []).some((kept) => doing(kept).line === null);
        about.classList.toggle("gone", gone);
        b.title = Object.entries(WAYS).filter(([w]) => own[w]?.length)
          .map(([w, [called]]) => `${called}: ${own[w].map((kept) => doing(kept).does).join(", ")}`).join("\n");
        b.classList.toggle("live", isOn(own.press));
      },
    };
  },
};

let wayShown = "press";
/** What the button does in each way, to change it. `put` keeps the commands of one. */
function waysOf(o, put) {
  const e = make("div", "ways");
  const own = o.own ?? {};
  const choose = make("div");
  const rest = make("ul");
  const about = make("p");
  const add = button("Add an action", () => {
    closeAll();
    find(findButton, async (line) => {
      try {
        const response = await fetch("action", { method: "POST", body: JSON.stringify({ lines: [line] }) });
        const kept = await response.json();
        if (kept.error) return say(kept.error[0].toUpperCase() + kept.error.slice(1), true);
        if (!pageOf(o)) return say("The button was changed meanwhile. Try again.", true);
        fresh.set(JSON.stringify(kept[0]), kept);
        put(wayShown, [...(o.own?.[wayShown] ?? []), kept[0]]);
      } catch {
        say("Not kept. Lumora is not answering.", true);
      }
    }, "What the button should do");
  });
  const draw = () => {
    choose.replaceChildren(...Object.entries(WAYS).map(([way, [name]]) => {
      const n = own[way]?.length ?? 0;
      const b = button(n ? `${name} (${n})` : name, () => { wayShown = way; draw(); placeTools(); });
      b.ariaPressed = way === wayShown;
      return b;
    }));
    const lines = own[wayShown] ?? [];
    rest.replaceChildren(...lines.map((kept, i) => {
      const row = make("li");
      const { does, line } = doing(kept);
      const gone = button("Remove", () => put(wayShown, lines.filter((_, k) => k !== i)));
      gone.ariaLabel = `Remove: ${does}`;
      row.append(make("span", line === null ? "gone" : "", does), gone);
      if (line) row.title = line;
      return row;
    }));
    setText(about, `${WAYS[wayShown][1]}.`);
  };
  draw();
  const bottom = make("div");
  bottom.append(add);
  e.append(choose, about, rest, bottom);
  return e;
}
