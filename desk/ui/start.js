"use strict";
const byId = id => document.getElementById(id);
const dialog = document.querySelector("dialog");
let pending;
let currentFolder;

function fail(message) {
  byId("error").textContent = message;
}

async function request(data) {
  byId("recover").hidden = true;
  fail("");
  try {
    const response = await fetch("/start", {
      method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify(data)
    });
    if (!response.ok) throw Error(response.status === 413 ? "The file is too large." : "Cannot reach the desk.");
    const result = await response.json();
    if (result.earlier) {
      const button = byId("recover");
      button.hidden = false;
      button.onclick = () => request({action: "recover", file: data.file});
      button.focus();
    }
    if (result.error) return fail(result.error);
    if (result.opened) return location.assign("/canvas");
    currentFolder = result.folder;
    byId("folder").value = currentFolder;
    const table = byId("shows");
    table.replaceChildren();
    byId("empty").hidden = result.shows.length > 0;
    for (const show of result.shows) {
      const row = table.insertRow();
      const button = document.createElement("button");
      button.textContent = show.name;
      button.onclick = () => request({action: "open", file: show.file});
      row.insertCell().append(button);
      row.insertCell().textContent = show.date ? new Date(show.date * 1000).toLocaleString() : "Unknown";
      row.insertCell().textContent = show.folder;
      row.insertCell().textContent = show.unsaved ? "Unsaved changes" : "";
    }
  } catch (e) { fail(e.message); }
}

byId("create").onsubmit = event => {
  event.preventDefault();
  request({action: "new", name: byId("name").value});
};
byId("location").onsubmit = event => {
  event.preventDefault();
  request({action: "folder", folder: byId("folder").value});
};
function offer(file) {
  if (!file || dialog.open) return;
  if (!currentFolder) return fail("Choose a show folder first.");
  pending = file;
  byId("question").textContent = "Copy " + file.name + " into " + currentFolder + " and open it? Existing files will be kept.";
  dialog.returnValue = "";
  dialog.showModal();
}
dialog.onclose = async () => {
  const file = pending;
  pending = null;
  if (dialog.returnValue !== "copy") return;
  try { await request({action: "copy", name: file.name, text: await file.text()}); }
  catch (e) { fail(e.message); }
};
byId("open").onclick = byId("drop").onclick = () => byId("file").click();
byId("file").onchange = event => {
  offer(event.target.files[0]);
  event.target.value = "";
};
window.ondragover = event => {
  event.preventDefault();
  byId("drop").classList.add("over");
};
window.ondragleave = () => byId("drop").classList.remove("over");
window.ondrop = event => {
  event.preventDefault();
  byId("drop").classList.remove("over");
  offer(event.dataTransfer.files[0]);
};
async function output() {
  const label = byId("output");
  try {
    const state = await (await fetch("/state")).json();
    if (typeof state.sending !== "boolean") throw Error();
    const cards = state.networks?.list.filter(n => n.sends).map(n => n.address) ?? [];
    const link = label.querySelector("a") || document.createElement("a");
    link.href = "/canvas#output";
    link.textContent = state.sending ? "Sending " + cards.join(", ") : "Not sending · No light is being sent";
    if (!link.isConnected) label.replaceChildren(link);
    label.classList.toggle("live", state.sending);
  } catch { label.textContent = "Output unknown"; }
}
output();
setInterval(output, 3000);
request({action: "list"});
