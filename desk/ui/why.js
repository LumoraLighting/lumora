"use strict";
// Why a unit looks as it does: what sets each value, what that covers, and what is
// sent in the end. The words come from desk/src/why.rs.

const LONG = 500; // ms to hold a unit down
const AGAIN = 300; // ms between questions while it is open

let whyBox = null;
let whyUnit = null;
let whyAll = false; // also what nothing sets

/** `press` for a short press, and the answer for a long one or the other button. */
function asksWhy(e, number, press) {
  let timer = null;
  let asked = false;
  const stop = () => clearTimeout(timer);
  const open = () => { stop(); asked = true; askWhy(number); };
  e.addEventListener("pointerdown", (event) => {
    asked = false;
    stop();
    if (event.button !== 0) return;
    const { clientX: x, clientY: y } = event;
    timer = setTimeout(open, LONG);
    // One that moves the canvas is no long press.
    const over = new AbortController();
    const end = () => { over.abort(); stop(); };
    addEventListener("pointermove", (m) => { if (Math.hypot(m.clientX - x, m.clientY - y) > 8) end(); }, { signal: over.signal });
    for (const name of ["pointerup", "pointercancel", "blur"]) addEventListener(name, end, { signal: over.signal });
  });
  e.addEventListener("contextmenu", (event) => { event.preventDefault(); if (!asked) open(); });
  e.addEventListener("click", (event) => {
    if (asked && event.detail) { asked = false; return; }
    press(event);
    if (whyBox) askWhy(number);
  });
}

function closeWhy() {
  whyBox?.remove();
  whyBox = null;
}

function askWhy(number) {
  if (number === undefined) return;
  whyUnit = number;
  if (whyBox) return whyBox.ask();
  const box = whyBox = make("aside");
  box.id = "why";
  box.tabIndex = -1;
  const name = make("h2");
  const close = button("Close", closeWhy);
  const top = make("header");
  top.append(name, close);
  const about = make("p");
  const rows = make("ul");
  const all = Object.assign(make("input"), { type: "checkbox", checked: whyAll });
  const label = make("label");
  label.append(all, "Also what nothing sets");
  box.append(top, about, rows, label);
  box.addEventListener("keydown", (event) => { if (event.key === "Escape") { event.stopPropagation(); closeWhy(); } });

  const percentOf = (v) => `${(v / FULL) * 100}%`;
  const upper = (text) => text[0].toUpperCase() + text.slice(1);
  const fill = filled(rows, ({ attribute, physical, sources, then, output, channels }) => {
    const level = (v) => valueText(v, physical);
    const row = make("li");
    const head = make("h3", "", title(attribute.replace(/\.(\d+)$/, " of cell $1")));
    head.append(make("b", "", level(output)));
    row.append(head);
    const stack = make("ol");
    sources.forEach(({ from, text, value, cover }, i) => {
      // What lies under one that covers all has no say.
      const hidden = sources.slice(0, i).some((s) => s.cover === FULL);
      const e = make("li", `${from}${hidden ? " under" : ""}`);
      e.style.setProperty("--level", value === null ? "0%" : percentOf(value));
      e.append(make("span", "", upper(text)), make("b", "", value === null ? "" : level(value)));
      if (hidden) e.title = "Covered by what is over it";
      else if (cover < FULL) e.title = `Covers ${percent((cover / FULL) * 100)} of what is under it`;
      stack.append(e);
    });
    if (!sources.length) stack.append(make("li", "rest", "Nothing sets it, so it is as the lamp starts"));
    row.append(stack);
    for (const text of then) row.append(make("p", "", upper(text)));
    if (channels.length) row.append(make("p", "dmx", "DMX " + channels.map(([u, at, v]) => `${u}.${at} = ${v}`).join("  ")));
    return row;
  });
  let last = null;
  const draw = () => {
    if (!last) return;
    const order = [...MAIN, ...POSITION];
    const at = ({ attribute }) => { const i = order.indexOf(attribute); return i < 0 ? order.length : i; };
    const shown = last.attributes.filter((a) => whyAll || a.sources.length || a.output !== a.default);
    fill(shown.sort((a, b) => at(a) - at(b)));
    const kind = state?.units.find((u) => u.number === unitOf(last.unit));
    setText(name, `Unit ${last.unit}`);
    const sent = last.sending ? "The DMX values are those sent last." : "The DMX values are only calculated, as this is a dry run.";
    setText(about, `${kind ? `${typeLabel(kind.type)}. ` : ""}${shown.length ? `What wins is at the top. ${sent}` : "Nothing sets anything on it."}`);
  };
  all.addEventListener("change", () => { whyAll = all.checked; draw(); });
  let timer = null;
  let count = 0;
  box.ask = async () => {
    clearTimeout(timer);
    // The bar is higher in a narrow window.
    box.style.top = `${$("tabs").getBoundingClientRect().bottom + 10}px`;
    const mine = ++count;
    const current = () => whyBox === box && count === mine;
    try {
      const answer = await (await fetch(`why/${whyUnit}`)).json();
      if (!current()) return;
      if (answer.error) { // It was taken out of the patch.
        last = null;
        fill([]);
        setText(name, `Unit ${whyUnit}`);
        setText(about, `${upper(answer.error)}.`);
      } else {
        last = answer;
        draw();
      }
    } catch { /* The page says already that Lumora is not answering. */ }
    if (current()) timer = setTimeout(box.ask, AGAIN);
  };
  document.body.append(box);
  box.focus({ preventScroll: true });
  box.ask();
}
