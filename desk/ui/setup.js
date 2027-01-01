"use strict";
// What is in the menus for the patch, the outputs and the installed plugins.

// Suggest the next free unit and address until something else is typed.
const touched = { "patch-unit": false, "patch-at": false };
for (const id of Object.keys(touched)) $(id).addEventListener("input", () => { touched[id] = $(id).value.trim() !== ""; });

const RIGHTS = { play: "run cues and tempo", values: "set values", master: "use master and blackout" };
const STATES = { off: "Off", starting: "Starting", waiting: "Waiting for its program", ready: "On", running: "Running", stopped: "Stopped" };

function drawInstalled(plugins) {
  list("installed", plugins, (p) => {
    const row = make("li");
    // One that has stopped can be tried again, or turned off.
    const button = (text, word) => {
      const b = make("button", "", text);
      b.type = "button";
      b.setAttribute("aria-label", `${text} ${p.name}`);
      b.addEventListener("click", () => ask(`plugin ${p.name} ${word}`));
      return b;
    };
    const buttons = make("div", "row");
    if (p.may && (!p.on || p.state === "stopped")) buttons.append(button(p.on ? "Turn on again" : "Turn on", "on"));
    if (p.on) buttons.append(button("Turn off", "off"));
    else if (p.own) buttons.append(button("Remove", "remove"));
    const may = p.may?.map((r) => RIGHTS[r]).join(", ") || "only look";
    const about = make("div");
    about.append(make("p", "", p.about ?? ""));
    if (p.may) about.append(make("p", "may", `It may ${may}.`));
    if (p.parts?.length) about.append(make("p", "may", `For the canvas: ${p.parts.map((part) => part.name).join(", ")}.`));
    if (p.mixes?.length) about.append(make("p", "may", `Ways to mix cue lists: ${p.mixes.join(", ")}.`));
    if (p.why) about.append(make("p", "why", `${p.why[0].toUpperCase()}${p.why.slice(1)}`));
    row.append(make("b", "", p.name), make("span", p.state, STATES[p.state]), about, buttons);
    return row;
  });
}

function drawOutputs({ outputs, only_to: only }) {
  list("output-list", outputs, ([from, to, places]) => {
    const row = make("li");
    const where = make("div");
    for (const place of places) where.append(make("p", "", place));
    if (!places.length) where.append(make("p", "off", "Not sent"));
    row.append(make("b", "", from === to ? `Universe ${from}` : `Universes ${from} to ${to}`), where);
    return row;
  });
  $("output-note").hidden = !only && outputs.length > 0;
  $("output-note").textContent = only
    ? `For now everything goes to ${only} only, because Lumora was started with --unicast.`
    : "There are no universes yet. Patch some units first.";
}

function drawPatch({ types, units }) {
  const type = importedType ?? $("patch-type").value;
  list("patch-type", types, (t) => {
    const o = make("option", "", `${t.label} (${t.channels} ch)`);
    o.value = t.name;
    return o;
  });
  // A new list forgets what was chosen. One that was just imported is next.
  if (types.some((t) => t.name === type)) {
    $("patch-type").value = type;
    importedType = null;
  }
  const starts = (u) => [[u.universe, u.address], ...u.more];
  list("patched", units.map((u) => [u.number, starts(u).map((at) => at.join(".")).join(" + "), u.type]), ([number, at, type]) => {
    const row = make("li");
    row.append(make("b", "", number), make("span", "", at), make("span", "", typeLabel(type)));
    return row;
  });
  $("patch-note").textContent = units.length
    ? "To change a unit, enter its number with the new type and address."
    : "There are no units yet. Choose a type and patch some to begin.";
  const placed = units.filter((u) => u.place).length;
  $("mvr-save-note").textContent = `In the file: the ${placed} of ${units.length} units that have a place. It has no GDTF files in it, only their names, so another program needs its own file for each type.`;
  $("unpatch").disabled = !units.some((u) => u.selected);
  const parts = (name) => types.find((t) => t.name === name)?.parts ?? [1];
  const suggest = (id, value) => { if (!touched[id] && document.activeElement !== $(id)) $(id).value = value; };
  suggest("patch-unit", Math.max(0, ...units.map((u) => u.number)) + 1);
  // After the last channel in use, or in the next universe if it is too long. If
  // the type has more start addresses, each part of the units comes after the
  // part before it.
  let [universe, address] = [1, 1];
  for (const u of units) {
    starts(u).forEach(([own, at], i) => {
      const next = at + parts(u.type)[i];
      if (own > universe || (own === universe && next > address)) [universe, address] = [own, next];
    });
  }
  const chosen = parts($("patch-type").value);
  const count = Math.min(512, Math.max(1, Math.floor(Number($("patch-count").value)) || 1));
  const free = chosen.map((channels) => {
    let first;
    for (let i = 0; i < count; i++) {
      if (address + channels - 1 > 512) [universe, address] = [universe + 1, 1];
      first ??= `${universe}.${address}`;
      address += channels;
    }
    return first;
  });
  const several = chosen.length > 1;
  $("patch-at-name").textContent = several
    ? `${chosen.length} start addresses, for ${chosen.join(" and ")} channels`
    : "Universe and address";
  $("patch-at").classList.toggle("several", several);
  suggest("patch-at", free.join(" "));
}

for (const id of ["patch-type", "patch-count"]) $(id).addEventListener("input", () => {
  // Another type may have another number of start addresses.
  if (id === "patch-type") touched["patch-at"] = false;
  if (state) drawPatch(state);
});

let importedType = null;

async function sendFile(path, body = $("gdtf-file").files[0]) {
  try {
    const response = await fetch(path, { method: "POST", body });
    if (response.status === 413) return { error: "The file is too large." };
    if (!response.ok) throw new Error(response.status);
    return await response.json();
  } catch {
    return { error: "The file was not read. Choose it again." };
  }
}

function importResult(text, notes = [], error = false, into = "import-result") {
  const about = make("ul");
  about.append(...notes.map((n) => make("li", "", `${n}.`)));
  $(into).replaceChildren(text, ...(notes.length ? [about] : []));
  $(into).classList.toggle("error", error);
}

$("gdtf-file").addEventListener("change", async () => {
  const button = $("import").querySelector("button");
  button.disabled = $("gdtf-modes").hidden = true;
  const file = $("gdtf-file").files[0];
  if (!file) return importResult("");
  importResult("Reading the file.");
  const result = await sendFile("gdtf");
  if (file !== $("gdtf-file").files[0]) return; // Another one was chosen.
  if (result.error) return importResult(result.error, [], true);
  $("gdtf-mode").replaceChildren(...result.modes.map((mode, i) => {
    const o = make("option", "", `${mode.name} (${mode.problem ?? `${mode.channels} ch`})`);
    o.value = i;
    o.disabled = Boolean(mode.problem);
    return o;
  }));
  const usable = result.modes.findIndex((m) => !m.problem);
  $("gdtf-modes").hidden = false;
  if (usable < 0) return importResult("Lumora cannot use any of the modes in this file. The list says why.", [], true);
  $("gdtf-mode").value = usable;
  button.disabled = false;
  importResult("");
});

submit("import", async () => {
  const button = $("import").querySelector("button");
  button.disabled = true;
  const result = await sendFile(`gdtf?mode=${$("gdtf-mode").value}`);
  button.disabled = false;
  if (result.error) return importResult(result.error, [], true);
  importedType = result.type;
  importResult(`Imported ${result.label}, ${result.channels} channels. It is chosen above, ready to patch.`, result.notes);
});

// Choosing a file is enough, as Undo takes the places back.
$("mvr-file").addEventListener("change", async () => {
  const input = $("mvr-file");
  const file = input.files[0];
  if (!file) return;
  input.disabled = true;
  importResult("Reading the file.", [], false, "mvr-result");
  const result = await sendFile("mvr", file);
  // So that the same file can be chosen again.
  input.value = "";
  input.disabled = false;
  if (result.error) return importResult(result.error, [], true, "mvr-result");
  importResult(`${result.reply}.`, result.notes, false, "mvr-result");
});

// Fetched here and not by the link itself, to say why if there is no file.
$("mvr-save").addEventListener("click", async (event) => {
  event.preventDefault();
  importResult("", [], false, "mvr-result");
  try {
    const response = await fetch("mvr");
    if (!response.ok) return importResult((await response.json()).error, [], true, "mvr-result");
    const link = make("a");
    link.href = URL.createObjectURL(await response.blob());
    link.download = $("mvr-save").download;
    link.click();
    // Not at once, as the browser may still be reading it.
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
  } catch {
    importResult("The file was not saved. Try again.", [], true, "mvr-result");
  }
});

// -- installing a plugin --------------------------------------------------

function offerPlugin(error, ...lines) {
  $("plugin-offer").replaceChildren(...lines);
  $("plugin-offer").classList.toggle("error", error);
}

$("plugin-file").addEventListener("change", async () => {
  const input = $("plugin-file");
  const file = input.files[0];
  if (!file) return offerPlugin(false);
  offerPlugin(false, "Reading the file.");
  // What is installed is what was looked at, also if the file changes meanwhile.
  const bytes = await file.arrayBuffer().catch(() => null);
  const path = `plugin?name=${encodeURIComponent(file.name.replace(/\.zip$/i, "").replace(/[^a-z0-9_-]+/gi, "-"))}`;
  const found = bytes ? await sendFile(path, bytes) : { error: "The file was not read. Choose it again." };
  if (file !== input.files[0]) return; // Another one was chosen.
  // So that the same file can be chosen again.
  const done = () => { input.value = ""; };
  if (found.error) {
    done();
    return offerPlugin(true, found.error);
  }
  const { name, what, there } = found;
  const p = (text) => make("p", "", text);
  const lines = [make("b", "", name), p(what.about), p(`It may ${what.may.map((r) => RIGHTS[r]).join(", ") || "only look"}.`)];
  if (what.parts.length) lines.push(p(`For the canvas: ${what.parts.join(", ")}.`));
  if (what.mixes.length) lines.push(p(`Ways to mix cue lists: ${what.mixes.join(", ")}.`));
  if (what.run.length) lines.push(p(`It runs a program: ${what.run.join(" ")}. A program can do anything on this computer, so install it only if you trust whoever made it.`));
  else lines.push(p(what.parts.length || what.mixes.length ? "It has no program." : "Another program connects to it, such as the app of a device."));
  if (there.before) {
    const had = there.before.may;
    const more = had && what.may.filter((r) => !had.includes(r)).map((r) => RIGHTS[r]);
    if (more?.length) lines.push(p(`New is that it may ${more.join(", ")}.`));
    lines.push(p(`It takes the place of the ${name} that is installed. The files of that one are kept.${there.on ? " What it sets is gone for a moment." : ""}`));
  }
  const yes = make("button", "", there.before ? "Replace and turn on" : "Install and turn on");
  const no = make("button", "", "Cancel");
  const buttons = make("div", "row");
  buttons.append(yes, no);
  no.addEventListener("click", () => { done(); offerPlugin(false); });
  yes.addEventListener("click", async () => {
    yes.disabled = no.disabled = true;
    const result = await sendFile(`${path}&install`, bytes);
    done();
    offerPlugin(Boolean(result.error), result.error ?? result.reply);
  });
  offerPlugin(false, ...lines, buttons);
});

// 1, 2, 3, 7 becomes "1-3" and "7".
function runs(numbers) {
  const out = [];
  for (const n of [...numbers].sort((a, b) => a - b)) {
    const last = out[out.length - 1];
    if (last && last[1] === n - 1) last[1] = n;
    else out.push([n, n]);
  }
  return out.map(([a, b]) => `${a}-${b}`);
}

submit("new-units", () => {
  const first = Number($("patch-unit").value);
  const count = Number($("patch-count").value);
  if (!Number.isInteger(first) || !Number.isInteger(count) || first < 1 || count < 1)
    return say("First unit and how many must be whole numbers from 1.", true);
  ask(`patch ${first}-${first + count - 1} ${$("patch-type").value} ${$("patch-at").value.trim()}`);
  touched["patch-unit"] = touched["patch-at"] = false;
  document.activeElement?.blur();
});
click("unpatch", () => {
  // All at once is one step for Undo.
  const numbers = state.units.filter((u) => u.selected).map((u) => u.number);
  send(runs(numbers).map((r) => `unpatch ${r}`), newGesture(), "typed");
});
const outputHow = () => {
  const single = $("output-how").value !== "multicast";
  $("output-address").parentElement.hidden = !single;
};
$("output-how").addEventListener("change", outputHow);
// A reloaded page may still have the old choice.
outputHow();
const outputWhich = () => $("output-which").value.trim() || "all";
function sendTo(add) {
  const how = $("output-how").value;
  const address = $("output-address").value.trim();
  if (how !== "multicast" && !address) return say("Give the address of the receiver first, for example 10.0.0.5.", true);
  const words = how === "multicast" ? ["sacn"] : [how, address];
  ask(["output", outputWhich(), ...add, ...words, $("output-first").value.trim()].join(" ").trim());
}
submit("output-to", () => sendTo([]));
click("output-add", () => sendTo(["add"]));
click("output-off", () => ask(`output ${outputWhich()} off`));

// Output changes always have a separate preview and confirmation. Revoke
// the preview if the desk changes or the selected card disappears.
(() => {
  const button = $("output-status"), sheet = $("output-sheet");
  const first = $("output-first-card"), second = $("output-second-card");
  const review = $("output-review"), confirm = $("output-confirm");
  const note = $("output-reason");
  let signature, revision = 0, pending = false, blocked = false;
  function message(text, problem = false) {
    note.textContent = text;
    note.classList.toggle("problem", problem);
    $("output-mac").hidden = !problem || !navigator.platform.includes("Mac");
  }
  function reset() {
    revision++;
    confirm.hidden = true;
    review.hidden = false;
    const cards = state.timecode?.cards ?? [];
    const choices = [first.value, second.value].filter(Boolean);
    let problem = "";
    if (!state.sending) {
      if (!cards.length) problem = "No active IPv4 card. Connect a network card and try again.";
      else if (choices.some(ip => !cards.some(c => c.address === ip))) problem = "The selected card is no longer available. Choose another card.";
      else if (!state.outputs?.some(row => row[2].length)) problem = "No output destinations. Patch lamps and choose where their universes go.";
      else if (!first.value) problem = "Choose the first network card.";
      else if (first.value === second.value) problem = "Choose two different cards.";
    }
    message(problem, !!problem);
    blocked = !!problem;
    review.disabled = blocked || pending;
  }
  function populate() {
    const cards = state.timecode?.cards ?? [];
    for (const select of [first, second]) {
      const current = select.value || (select === first && !select.options.length ? state.suggestedCard : "") || "";
      select.replaceChildren(new Option(select === first ? "Choose a card" : "None", ""));
      for (const card of cards) select.add(new Option(card.name + " · " + card.address, card.address));
      if (current && !cards.some(c => c.address === current)) select.add(new Option(current + " · unavailable", current));
      select.value = current;
      select.disabled = state.sending;
    }
    const rows = $("output-routes");
    rows.replaceChildren();
    for (const [from, to, routes] of state.outputs ?? []) {
      const row = rows.insertRow();
      row.insertCell().textContent = from === to ? from : from + "–" + to;
      row.insertCell().textContent = routes.join(", ") || "Not sent";
    }
    review.textContent = state.sending ? "Review stop" : "Review output";
    confirm.textContent = state.sending ? "Stop sending" : "Start sending";
    reset();
  }
  function open() {
    populate();
    sheet.showModal();
    (state.sending ? review : first).focus();
  }
  function refresh() {
    if (!state) return;
    button.disabled = false;
    const ips = state.networks?.list.filter(n => n.sends).map(n => n.address) ?? [];
    const label = state.sending ? ("Sending " + ips.join(", ")).trim() : "Not sending";
    if (button.textContent !== label) button.textContent = label;
    button.classList.toggle("live", state.sending);
    if (location.hash === "#output" && !sheet.open) {
      history.replaceState(null, "", location.pathname);
      open();
    }
    const next = JSON.stringify([state.opened, state.sending, state.timecode?.cards, state.outputs, ips]);
    if (next !== signature && sheet.open) populate();
    signature = next;
  }
  async function change(line) {
    if (pending) return;
    pending = review.disabled = confirm.disabled = true;
    const before = revision;
    try {
      const response = await fetch("/command", {method:"POST", body:JSON.stringify({lines:[line]})});
      if (!response.ok) throw Error("The desk refused this output request.");
      const result = await response.json();
      if (line === "yes" && !result.error) return sheet.close();
      if (before !== revision) return;
      if (result.error) throw Error(result.error);
      message(result.reply);
      review.hidden = true;
      confirm.hidden = false;
      confirm.focus();
    } catch (e) {
      if (before === revision) {
        reset();
        message(e.message, true);
      }
    } finally {
      pending = confirm.disabled = false;
      review.disabled = blocked;
    }
  }
  button.onclick = open;
  $("output-close").onclick = () => sheet.close();
  sheet.onclose = () => revision++;
  sheet.onkeydown = event => event.stopPropagation();
  first.onchange = second.onchange = reset;
  $("output-choice").onsubmit = event => {
    event.preventDefault();
    if (!review.disabled && !review.hidden) change(state.sending ? "send off" : ["send",first.value,second.value].filter(Boolean).join(" "));
  };
  confirm.onclick = () => change("yes");
  setInterval(refresh, 300);
})();

// A release is a link for the operator. Opening it is always their choice.
(() => {
  const notice = make("a");
  notice.hidden = true;
  notice.rel = "noreferrer";
  notice.target = "_blank";
  $("output-status").before(notice);
  setInterval(() => {
    const tag = state?.updates?.latest;
    notice.hidden = !tag;
    if (tag && notice.textContent !== "Lumora " + tag) {
      notice.textContent = "Lumora " + tag;
      notice.title = "A newer version is available";
      notice.href = "https://github.com/LumoraLighting/lumora/releases/tag/" + encodeURIComponent(tag);
    }
  }, 3000);
})();
