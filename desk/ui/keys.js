"use strict";
// Keys of the keyboard that do something. What they do is in the show, see
// desk/src/keys.rs, and comes with the state as commands that are ready to send.

const NAMES = {
  " ": "Space", ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right", "+": "Plus",
};
const PAD = { Add: "NumPlus", Subtract: "NumMinus", Multiply: "NumTimes", Divide: "NumDivide", Decimal: "NumPoint", Enter: "NumEnter" };
const ONLY_WITH = ["Shift", "Control", "Alt", "Meta", "AltGraph", "CapsLock", "Dead", "Process", "Unidentified"];

/** The name of the key that was pressed, or null if it is only half of one. */
function keyName(event) {
  if (ONLY_WITH.includes(event.key)) return null;
  const [, pad] = /^Numpad(.+)$/.exec(event.code) ?? [];
  const [, plain] = /^(?:Key|Digit)(.)$/.exec(event.code) ?? [];
  // The letter that is on it, and not what it writes with Shift or Alt.
  const letter = /^\p{L}$/u.test(event.key) && !event.altKey;
  const key = pad ? PAD[pad] ?? `Num${pad}` : letter ? event.key.toUpperCase() : plain ?? NAMES[event.key] ?? event.key;
  const shift = event.shiftKey ? "Shift+" : "";
  return `${event.metaKey ? "Cmd+" : ""}${event.ctrlKey ? "Ctrl+" : ""}${event.altKey ? "Alt+" : ""}${shift}${key}`;
}

/** Whether the answer is what it is done for. */
const tells = (line) => actions.some((a) => a.tells && a.start === line);
const keyFor = (line) => state.keys.filter((k) => k.line === line).map((k) => k.key);

let catching = null; // takes the next key, or null if none is wanted
/** Ask for a key on `b`, and give it `line`. */
function askForKey(b, line, done = () => {}) {
  catching?.(null);
  const words = b.textContent;
  setText(b, "Press a key");
  b.classList.add("asking");
  catching = (key) => {
    catching = null;
    setText(b, words);
    b.classList.remove("asking");
    if (key) send([`key ${key} ${line}`], null, "typed");
    done();
  };
}

const MOVES = ["Enter", "NumEnter", "Space", "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown", "Delete", "Backspace"];
/** An arrow in the table of the Fixtures part moves there, and in the Values
 *  part it changes a value. It never runs what the show has on it, such as Go. */
const tableArrow = (target, key) => target instanceof Element && target.closest(".feature-scroll, .values-part") !== null
  && /^(\w+\+)*(Up|Down|Left|Right)$/.test(key);
/** Whether what has the focus needs this key for itself. */
function wanted(target, key) {
  if (!(target instanceof Element)) return false;
  const writes = target.matches("textarea, select, input:not([type=range], [type=checkbox], [type=color], [type=file])");
  if (tableArrow(target, key)) return true;
  // A button of Values that Tab went to is pressed, and nothing else.
  if (target.matches(".values-part button") && /(Space|Enter)$/.test(key) && tabbed) return true;
  if (writes) return !/^(\w+\+)*F\d+$/.test(key);
  const plain = key.replace(/^(\w+\+)+/, "");
  if (!MOVES.includes(plain)) return false;
  // While the canvas is edited they move what is chosen.
  return document.querySelector(".editing") !== null || target.closest(".menu, #picker, #tools, [role=slider], input") !== null;
}

let down = null; // a key that did something, until it is let go
document.addEventListener("keydown", (event) => {
  if (catching) {
    event.preventDefault();
    event.stopImmediatePropagation();
    const key = keyName(event);
    if (key) catching(event.key === "Escape" ? null : key);
    return;
  }
  if (!state) return;
  if (programPhysical(event)) {
    event.preventDefault();
    event.stopImmediatePropagation();
    down = event.code;
    return;
  }
  const key = keyName(event);
  const does = key && state.keys.find((k) => k.key === key);
  if (!does || wanted(event.target, key)) return;
  event.preventDefault();
  down = event.code;
  if (event.repeat) return;
  if (does.line === null) return say(`${key}: ${does.does}.`, true);
  send([does.line], null, tells(does.line) ? "typed" : null);
}, true);
// A button that has the focus is pressed when Space is let go.
document.addEventListener("keyup", (event) => {
  if (event.code === down) event.preventDefault();
  down = null;
}, true);
addEventListener("pointerdown", () => catching?.(null), true);
addEventListener("blur", () => catching?.(null));

/** The keys, for a menu. */
let keyList = null;
let drawKeys = () => {};
function keysThatDo() {
  const box = make("div", "shows keys");
  const rows = make("ul");
  const fill = filled(rows, ({ key, line, does }) => {
    const row = make("li");
    const gone = button("Remove", () => run(`key ${key} off`));
    gone.ariaLabel = `Remove the key ${key}`;
    row.append(make("kbd", "", key), make("span", line === null ? "gone" : "", does[0].toUpperCase() + does.slice(1)), gone);
    if (line !== null) row.title = line;
    return row;
  });
  box.append(layoutChoice(), make("h3", "", "Keys"), rows, make("p", "", "To give a key something to do, look it up with Find and press Set key. The keys are saved in the show."));
  drawKeys = () => fill(state.keys);
  keyList = box;
  if (state) drawKeys();
  return box;
}
