"use strict";
// One command buffer per page, shared by the virtual and physical keys.
// Only Please (Enter) sends a line; it never sends an empty line (which is Go).
let programKeys = false;
let programShift = false;
let programLine = "";
// The keys of each layout: the key of the computer keyboard, what is on the key,
// and the word that goes into the line if that is another. desk/tests/keys.rs
// reads it, so it is JSON. Those of Eos are what ETC lists for a computer
// keyboard with Windows: `kept` has what the browser has for itself, `also` other
// characters for a word, `idle` the keys for what Lumora does not have, which do
// nothing, and `numbers` the word before a line that begins with a number.
// layouts: begin
const LAYOUTS = {
  "lumora": { "name": "Lumora", "enter": "Please",
    "main": [
      [["F", "Fixture"], ["G", "Group"], ["T", "Thru"], ["P", "Plus"], ["M", "Minus"], ["N", "Next"], ["L", "Last"]],
      [["A", "At"], ["I", "Intensity"], ["O", "Color"], ["J", "Position"], ["B", "Beam"], ["R", "Preset"], ["E", "Effect"]],
      [["S", "Store"], ["C", "Cue"], ["U", "Update"], ["D", "Fade"], ["Y", "Delay"], ["X", "Clear"], ["Z", "Undo"]],
      [["H", "Highlight"], ["K", "Rem Dim", "Remdim"], ["V", "Sneak"], ["Q", "Copy"], ["W", "To"]]
    ],
    "more": [
      [["Shift+F", "Full"], ["Shift+O", "Out"], ["Shift+T", "Track"], ["Shift+C", "Only"], ["Shift+N", "All"], ["Shift+L", "None"]],
      [["Shift+P", "Palette"], ["Shift+R", "Reference"], ["Shift+M", "Mode"], ["Shift+A", "Absolute"]],
      [["Shift+H", "Home"], ["Shift+S", "Select Last"], ["Shift+V", "Select Active"], ["Shift+E", "Select All", "Select All Of Them"]]
    ]
  },
  "eos": { "name": "Eos", "enter": "Enter", "numbers": "Chan", "kept": {"Alt+L": "Ctrl+L"},
    "also": {"@": "At", "*": "At"}, "idle": ["E", "J", "K", "L", "P", "V", "W", "Y", "Z", ";", "'", "/", "[", "]"],
    "main": [
      [["G", "Group"], ["T", "Thru"], ["=", "+", "Plus"], ["-", "−", "Minus"], ["PageUp", "Last"], ["PageDown", "Next"], ["C", "Copy To"]],
      [["A", "At"], ["F", "Full"], ["O", "Out"], ["H", "Rem Dim", "Remdim"], ["\\", "Highlight"], ["N", "Sneak"], ["Home", "Home"], ["Space", "Go"]],
      [["Q", "Cue"], ["X", "Cue Only"], ["R", "Record"], ["U", "Update"], ["I", "Time", "Fade"], ["D", "Delay"], ["Backspace", "Clear"], ["Shift+Backspace", "Clear Line", "Escape"]],
      [["M", "Macro", "run"], ["S", "Submaster", "master"], ["B", "Block", "block"], ["Delete", "Delete", "delete"], ["Ctrl+X", "Undo"], ["Alt+L", "Select Last"], ["Ctrl+A", "Select Active"]]
    ],
    "more": [
      [["Shift+=", "+%"], ["Shift+-", "-%"], ["Alt+I", "Intensity Palette", "IP"], ["Alt+F", "Focus Palette", "FP"], ["Alt+C", "Color Palette", "CP"], ["Alt+B", "Beam Palette", "BP"]],
      [["Alt+P", "Preset"], ["Alt+E", "Effect"], ["Ctrl+G", "Go To Cue"], ["Ctrl+Space", "Stop / Back", "Back"], ["Alt+Shift+E", "Stop Effect", "stop"], ["Ctrl+Alt+P", "Capture", "capture"]]
    ]
  },
  "ma3": { "name": "MA3", "enter": "Please",
    "main": [
      [["F", "Fixture"], ["C", "Channel"], ["G", "Group"], ["T", "Thru"], ["Plus", "+", "Plus"], ["-", "−", "Minus"], ["N", "Next"], ["P", "Prev", "Previous"]],
      [["A", "At"], ["L", "Full"], ["S", "Store"], ["Q", "Cue"], ["U", "Update"], ["Z", "Oops"], ["X", "Clear"], ["O", "Off"]],
      [["I", "Color"], ["J", "Position"], ["B", "Beam"], ["R", "Preset"], ["E", "Effect"], ["W", "Time", "Fade"], ["D", "Delay"], ["H", "Highlt", "Highlight"]]
    ],
    "more": [
      [["Shift+G", "Go+"], ["Shift+B", "Go-"], ["Shift+P", "Pause"], ["Shift+T", "Goto"], ["Shift+C", "Copy"], ["Shift+K", "To"]],
      [["Shift+H", "Home"], ["Shift+N", "Sneak"], ["Shift+M", "Rem Dim", "Remdim"], ["Shift+U", "Cue Only"], ["Shift+R", "Track"]],
      [["Shift+S", "Select Last"], ["Shift+V", "Select Active"], ["Shift+E", "Select All", "Select All Of Them"], ["Shift+A", "All"], ["Shift+L", "None"]]
    ]
  }
};
// layouts: end
// Each user has their own, in their browser.
const layoutStore = () => `lumora-layout:${state?.you?.name ?? ""}`;
function layoutName() {
  const name = localStorage.getItem(layoutStore());
  return Object.hasOwn(LAYOUTS, name ?? "") ? name : "lumora";
}
function chooseLayout(name) {
  localStorage.setItem(layoutStore(), name);
  drawProgramKeys();
}
/** A list to choose a layout from. */
function layoutChoice() {
  const label = make("label", "program-layout", "Key layout ");
  const choice = make("select");
  for (const [value, { name }] of Object.entries(LAYOUTS)) choice.append(Object.assign(make("option", "", name), { value }));
  choice.value = layoutName();
  choice.addEventListener("change", () => {
    chooseLayout(choice.value);
    choice.blur(); // or it would have the keys of the keyboard
  });
  label.append(choice);
  return label;
}
const layoutKeys = () => [...LAYOUTS[layoutName()].main, ...LAYOUTS[layoutName()].more].flat();
const LAMPS = [["highlight", "Highlight"], ["remdim", "Rem Dim"], ["blackout", "Blackout"], ["freeze", "Freeze"]];
const programDisplays = () => document.querySelectorAll(".program-keyboard");
const programSwitch = () => ["F12", "F11", "F10", "F9", "F8"].find(key => !state?.keys?.some(k => k.key === key));
function drawProgramKeys() {
  const toggle = $("program-keys");
  toggle.textContent = programKeys ? "Program keys: On" : "Program keys: Off";
  toggle.setAttribute("aria-pressed", String(programKeys));
  toggle.title = programSwitch() ? `${programSwitch()} switches programming keys` : "Click to switch programming keys";
  const name = layoutName();
  for (const box of programDisplays()) {
    if (box.dataset.layout !== name) fillLayout(box, name);
    box.querySelector("select").value = name;
    for (const [field, text] of LAMPS) {
      const lamp = box.querySelector(`[data-lamp=${field}]`);
      const on = Boolean(state?.[field]);
      lamp.classList.toggle("on", on);
      setText(lamp, `${text} ${on ? "on" : "off"}`);
    }
    for (const b of box.querySelectorAll("[data-word=Highlight], [data-word=Remdim]")) {
      b.setAttribute("aria-pressed", String(Boolean(state?.[b.dataset.word.toLowerCase()])));
    }
    const selected = state?.groups?.find(g => g.id === state?.reference_group);
    const output = box.querySelector("output");
    setText(output, programLine || (selected ? `Reference: Group ${selected.number} ${selected.name}` : " "));
    output.scrollTop = output.scrollHeight;
    const shifted = box.querySelector(".program-shift");
    shifted.setAttribute("aria-pressed", String(programShift));
    box.querySelector(".program-main").hidden = programShift;
    box.querySelector(".program-more").hidden = !programShift;
  }
}
function toggleProgramKeys() {
  programKeys = !programKeys;
  drawProgramKeys();
}
let clearWaits = null; // the keys pressed while Clear waits for the selection
const dropWord = () => { programLine = programLine.trimEnd().replace(/\S+$/, "").trimEnd(); };
/** Clear takes away the last word; then the selection, and then the values. */
function programClear() {
  if (programLine) return dropWord();
  // The selection that counts is that after all that was sent, so wait for a
  // state that was asked for after this.
  clearWaits = [];
  const since = performance.now();
  const failed = failures;
  const decide = () => {
    // Without contact nothing is cleared later by itself.
    if (failures !== failed) return clearFailed();
    if (!settled() || stateAsked <= since) return void setTimeout(decide, 20);
    const next = clearWaits;
    clearWaits = null;
    ask(state.selection.length ? "f none" : "clear");
    next.forEach(programKey);
  };
  decide();
}
/** Of the keys pressed while Clear waited, put on the line those before the
 *  first that would send it or goes by the selection. The rest is dropped: what
 *  is on both sides of such a key must not be read as one line. */
function clearFailed() {
  const typed = clearWaits;
  clearWaits = null;
  let dropped;
  for (const word of typed) {
    // With nothing on the line, Clear is for the selection.
    if (word === "Please" || TOGGLES.includes(word) || (word === "Clear" && !programLine)) {
      dropped = word;
      break;
    }
    programKey(word);
  }
  const names = { Please: LAYOUTS[layoutName()].enter, Remdim: "Rem Dim" };
  const rest = dropped ? ` What was typed from ${names[dropped] ?? dropped} on is dropped.` : "";
  say(`Clear was not done, as Lumora did not answer.${rest}`, true);
}
// What goes by neither the line nor the selection, Go and Back of Eos, is sent
// when pressed, also while Clear waits. All else waits for its turn.
const AT_ONCE = ["Go", "Back"];
// These are sent too, and leave the line, but go by the selection.
const TOGGLES = ["Highlight", "Remdim"];
// Units on a line, which can be followed by what to do with them.
const UNITS = "(?:Chan|Group)(?: (?:[0-9.]+|Thru|Plus|Minus|Group))+";
// Commands of the desk that are written in small letters, and what follows them.
const SMALL = /^(run|master|block|delete|stop|capture)\b/;
/** What a line of the keyboard sends, or null if it may not be sent. */
function linesFor(typed) {
  const { numbers } = LAYOUTS[layoutName()];
  let line = numbers && /^[0-9]/.test(typed) ? `${numbers} ${typed}` : typed;
  if (numbers) {
    // As Eos has it: the units or the cue first, and then what to do with them.
    const [, chosen, then] = new RegExp(`^(${UNITS}) (Sneak(?: [0-9.]+)?|Home|stop|capture)$`).exec(line) ?? [];
    if (chosen) return [chosen, then.toLowerCase()]; // the second only if the first is done
    line = line.replace(/^Cue ([0-9.]+) block$/, "block $1");
  }
  if (/^master\b/.test(line)) {
    // Without a number and a level it would be the grand master.
    const [, which, level, end] = /^master ([0-9.]+) (?:At ([0-9.]+)|(Full|Out))$/.exec(line) ?? [];
    return which ? [`master ${which} ${level ?? (end === "Full" ? 100 : 0)}`] : null;
  }
  return [SMALL.test(line) ? line.toLowerCase() : line];
}
/** Send a key that needs no Please. The line stays, except where Eos has the
 *  units first and then what to do with them, such as `1 Highlight`. */
function atOnce(word) {
  const { numbers } = LAYOUTS[layoutName()];
  const line = numbers && /^[0-9]/.test(programLine) ? `${numbers} ${programLine}` : programLine;
  if (numbers && (word === "Highlight" || word === "Remdim") && new RegExp(`^${UNITS}$`).test(line) && /[0-9]$/.test(line)) {
    programLine = "";
    ask(line, word); // the second only if the first is done
  } else ask(word);
}
function programKey(word) {
  if (clearWaits && !AT_ONCE.includes(word)) return void clearWaits.push(word);
  // One key of Eos for both words of a copy.
  if (word === "Copy To") word = /\bCopy\b/.test(programLine) ? "To" : "Copy";
  if (word === "Clear") {
    programClear();
  } else if (AT_ONCE.includes(word) || TOGGLES.includes(word)) {
    atOnce(word);
  } else if (word === "Please") {
    const line = programLine.trim();
    const lines = line ? linesFor(line) : [];
    if (!lines) return say("A submaster takes its number, and At with a level, Full or Out.", true);
    if (lines.length) ask(...lines);
    programLine = "";
  } else if (word === "Backspace") {
    dropWord();
  } else if (word === "Escape") {
    programLine = "";
  } else if (/^[0-9.]$/.test(word)) {
    if (programLine.length < 190) {
      programLine += /[0-9.]$/.test(programLine) || !programLine ? word : ` ${word}`;
    }
  } else if (programLine.length + word.length < 190) {
    programLine += (programLine ? " " : "") + word;
  }
  drawProgramKeys();
}
// Whether the focus was moved with the keyboard, and not by the pointer.
let tabbed = false;
addEventListener("keydown", (event) => { if (event.key === "Tab") tabbed = true; }, true);
addEventListener("pointerdown", () => { tabbed = false; }, true);
/** Whether what has the focus uses this key itself. What is written in is left
 *  alone already, and a fader has only the arrows, which are not used here. */
function usedBy(target, key) {
  if (!(target instanceof HTMLElement)) return false;
  // A button that was clicked keeps the focus, but Space is not meant for it.
  if (key === "Space") return tabbed && target.matches("button, summary, a[href], [role=button]");
  return tableArrow(target, key) || (target.dataset.keys?.split(" ").includes(key) ?? false);
}
function programPhysical(event) {
  if (event.metaKey || event.isComposing) return false;
  const target = event.target;
  const typing = target instanceof Element && target.matches("input, textarea, select, [contenteditable=true]");
  if (event.key === programSwitch() && !event.altKey && !event.ctrlKey && !typing) {
    if (!event.repeat) toggleProgramKeys();
    return true;
  }
  if (!programKeys || typing || document.querySelector(".editing")) return false;
  const key = event.key;
  const special = { Enter: "Please", Backspace: "Backspace", Escape: "Escape", "+": "Plus", "-": "Minus" };
  const name = programName(event);
  if (!name || usedBy(target, name)) return false;
  const { idle = [], also = {} } = LAYOUTS[layoutName()];
  if (idle.includes(name)) return true;
  const [, label, other] = layoutKeys().find(([k]) => k === name) ?? [];
  let word = other ?? label;
  if (!word && !event.ctrlKey && !event.altKey) {
    word = also[key] ?? special[key] ?? (/^[0-9.]$/.test(key) ? key : undefined);
  }
  if (!word) return false;
  if (!event.repeat || word === "Backspace") programKey(word);
  return true;
}
/** As `keyName`, but a sign is known by what it writes. */
function programName(event) {
  const { key, code, shiftKey, ctrlKey, altKey } = event;
  // Some keyboards need AltGr for it.
  if (key === "\\") return key;
  // macOS makes Option with some letters, such as E and I, a dead key.
  if (key === "Dead" && altKey && /^Key[A-Z]$/.test(code)) {
    return keyName({ key: code.slice(3), code, ctrlKey, altKey, shiftKey });
  }
  if (shiftKey && !ctrlKey && !altKey) {
    if (code === "Equal" && (key === "+" || key === "=")) return "Shift+=";
    if (code === "Minus" && (key === "_" || key === "-")) return "Shift+-";
  }
  return keyName(event);
}
function fillLayout(box, name) {
  const { main, more, enter, kept = {} } = LAYOUTS[name];
  box.dataset.layout = name;
  for (const [kind, rows] of [["program-main", main], ["program-more", more]]) {
    box.querySelector(`.${kind}`).replaceChildren(...rows.map((row) => {
      const rowBox = make("div", "program-row");
      for (const [key, label, word = label] of row) {
        const b = button("", () => programKey(word));
        b.dataset.word = word;
        b.append(make("span", "", label), make("kbd", "", key === "Plus" ? "+" : key));
        b.title = kept[key] ? `${key}, as the browser or the system keeps ${kept[key]}` : key;
        rowBox.append(b);
      }
      return rowBox;
    }));
  }
  setText(box.querySelector(".program-please"), enter);
  setText(box.querySelector(".program-kept"), Object.entries(kept)
    .map(([used, theirs]) => `${used} in place of ${theirs}`).join(", "));
}
function programKeyboard(body) {
  const box = make("div", "program-keyboard");
  const display = make("output");
  display.setAttribute("aria-label", "Command line");
  display.setAttribute("aria-live", "polite");
  const top = make("div", "program-top");
  top.append(layoutChoice());
  for (const [field] of LAMPS) {
    const lamp = make("span", "program-lamp");
    lamp.dataset.lamp = field;
    top.append(lamp);
  }
  const shift = button("Shift", () => { programShift = !programShift; drawProgramKeys(); }, "program-shift");
  const numbers = make("div", "program-row");
  for (const n of "1234567890.") numbers.append(button(n, () => programKey(n)));
  const control = make("div", "program-row");
  control.append(shift, button("Backspace", () => programKey("Backspace")),
    button("Escape", () => programKey("Escape")), button("Please", () => programKey("Please"), "program-please"));
  top.append(make("span", "program-kept"));
  box.append(top, display, make("div", "program-main"), make("div", "program-more"), numbers, control);
  fillLayout(box, layoutName());
  body.append(box);
  drawProgramKeys();
  return { draw: drawProgramKeys };
}
$("program-keys").addEventListener("click", toggleProgramKeys);
drawProgramKeys();
