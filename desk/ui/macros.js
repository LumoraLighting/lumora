"use strict";
// While a macro is recorded, a button in the bar says so and leads to its steps.
// See desk/src/macros.rs for what is recorded.

const recordingButton = button("", () => openRecording());
recordingButton.id = "recording";
recordingButton.hidden = true;
recordingButton.ariaExpanded = false;
$("file").before(recordingButton);

// And one for those that wait, as they go on by themselves.
const haltButton = button("", () => run("halt"));
haltButton.id = "halt";
haltButton.hidden = true;
$("file").before(haltButton);
let wrongs = null;
function drawWaiting() {
  const all = state.waiting;
  haltButton.hidden = !all.length;
  if (all.length) {
    const named = all.map((w) => w.name.split(" ").slice(2).join(" "));
    setText(haltButton, all.length > 1 ? `Stop ${all.length} macros` : `Stop ${named[0]}, ${all[0].at} of ${all[0].steps}`);
    haltButton.title = all.map((w) => `${w.name} waits at step ${w.at} of ${w.steps}`).join("\n");
  }
  const [count, text] = state.wrong;
  if (wrongs !== null && count > wrongs) say(text, true);
  wrongs = count;
}

const counted = (n) => `${n} step${n === 1 ? "" : "s"}`;
let fillRecorded = null;
function openRecording() {
  const rows = make("ol");
  const none = make("p", "", "Do what the macro should do. Each thing that you do is a step.");
  const form = make("form");
  const name = field("Name of the macro", { maxLength: 60 });
  const save = make("button", "", "Save macro");
  const drop = button("Stop without saving", () => { closeAll(); run("record off"); });
  form.append(name, save, drop);
  const wait = waitForm((long) => ask(`wait ${long}`));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (!name.value.trim()) return say("Give the macro a name first.", true);
    closeAll();
    ask(`macro ${name.value.trim()}`);
  });
  const fill = filled(rows, ([, line, does]) => {
    const row = make("li", "", does[0].toUpperCase() + does.slice(1));
    if (line) row.title = line;
    return row;
  });
  fillRecorded = () => {
    none.hidden = state.recording.length > 0;
    save.disabled = !state.recording.length;
    // The newest stays in sight.
    if (fill(state.recording)) rows.scrollTop = rows.scrollHeight;
  };
  openMenu(recordingButton, "recorded", [none, rows, wait, form]);
  if (!rows.isConnected) return;
  fillRecorded();
  name.focus();
}

function drawRecording() {
  const on = state.recording !== null;
  if (!on && recordingButton.ariaExpanded === "true") closeAll();
  recordingButton.hidden = !on;
  if (!on) return;
  setText(recordingButton, `Recording, ${counted(state.recording.length)}`);
  if (recordingButton.ariaExpanded === "true") fillRecorded();
}
