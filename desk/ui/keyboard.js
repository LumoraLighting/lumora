"use strict";
// One command buffer per page, shared by the virtual and physical keys.
// Only Please (Enter) sends a line; it never sends an empty line (which is Go).
let programKeys = false;
let programShift = false;
let programLine = "";
const programRows = [
  [["F", "Fixture"], ["G", "Group"], ["T", "Thru"], ["P", "Plus"], ["M", "Minus"], ["N", "Next"], ["L", "Last"]],
  [["A", "At"], ["I", "Intensity"], ["O", "Color"], ["J", "Position"], ["B", "Beam"], ["R", "Preset"], ["E", "Effect"]],
  [["S", "Store"], ["C", "Cue"], ["U", "Update"], ["D", "Fade"], ["Y", "Delay"], ["X", "Clear"], ["Z", "Undo"]],
];
const programMore = [
  [["F", "Full"], ["O", "Out"], ["T", "Track"], ["C", "Only"], ["N", "All"], ["L", "None"]],
  [["P", "Palette"], ["R", "Reference"], ["M", "Mode"], ["A", "Absolute"]],
];
const programDisplays = () => document.querySelectorAll(".program-keyboard");
const programSwitch = () => ["F12", "F11", "F10", "F9", "F8"].find(key => !state?.keys?.some(k => k.key === key));
function drawProgramKeys() {
  const toggle = $("program-keys");
  toggle.textContent = programKeys ? "Program keys: On" : "Program keys: Off";
  toggle.setAttribute("aria-pressed", String(programKeys));
  toggle.title = programSwitch() ? `${programSwitch()} switches programming keys` : "Click to switch programming keys";
  for (const box of programDisplays()) {
    const selected = state?.groups?.find(g => g.id === state?.reference_group);
    box.querySelector("output").textContent = programLine || (selected ? `Reference: Group ${selected.number} ${selected.name}` : " ");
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
function programKey(word) {
  if (word === "Please") {
    const line = programLine.trim();
    if (line) ask(line);
    programLine = "";
  } else if (word === "Backspace") {
    programLine = programLine.trimEnd().replace(/\S+$/, "").trimEnd();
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
function programPhysical(event) {
  if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return false;
  const target = event.target;
  const typing = target instanceof Element && target.matches("input, textarea, select, [contenteditable=true]");
  if (event.key === programSwitch() && !typing) {
    if (!event.repeat) toggleProgramKeys();
    return true;
  }
  if (!programKeys || typing || document.querySelector(".editing")) return false;
  const key = event.key;
  const special = { Enter: "Please", Backspace: "Backspace", Escape: "Escape", "+": "Plus", "-": "Minus" };
  const layer = event.shiftKey ? programMore.flat() : programRows.flat();
  const word = special[key] || (/^[0-9.]$/.test(key) ? key : layer.find(([k]) => k === key.toUpperCase())?.[1]);
  if (!word) return false;
  if (!event.repeat || word === "Backspace") programKey(word);
  return true;
}
function programKeyboard(body) {
  const box = make("div", "program-keyboard");
  const display = make("output");
  display.setAttribute("aria-label", "Command line");
  display.setAttribute("aria-live", "polite");
  const layer = (rows, kind) => {
    const keys = make("div", kind);
    for (const row of rows) {
      const rowBox = make("div", "program-row");
      for (const [key, word] of row) {
        const b = button(word, () => programKey(word));
        b.title = `${kind === "program-more" ? "Shift+" : ""}${key}`;
        rowBox.append(b);
      }
      keys.append(rowBox);
    }
    return keys;
  };
  const shift = button("Shift", () => { programShift = !programShift; drawProgramKeys(); }, "program-shift");
  const numbers = make("div", "program-row");
  for (const n of "1234567890.") numbers.append(button(n, () => programKey(n)));
  const control = make("div", "program-row");
  control.append(shift, button("Backspace", () => programKey("Backspace")),
    button("Escape", () => programKey("Escape")), button("Please", () => programKey("Please"), "program-please"));
  box.append(display, layer(programRows, "program-main"), layer(programMore, "program-more"), numbers, control);
  body.append(box);
  drawProgramKeys();
  return { draw: drawProgramKeys };
}
$("program-keys").addEventListener("click", toggleProgramKeys);
drawProgramKeys();
