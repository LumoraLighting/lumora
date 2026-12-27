// Plays Bitfocus Companion: starts the module that is in the folder given, and
// runs its actions. Called by desk/tests/companion.rs, with the home of Lumora
// in LUMORA_HOME. Reads what to do as lines of JSON, and prints what the module
// tells Companion.
"use strict";

if (process.argv[2] === "--programming") {
  require("./programming-test.js");
  return;
}

const path = require("node:path");
const readline = require("node:readline");
const { fork } = require("node:child_process");

const folder = path.resolve(process.argv[2]);
const child = fork(path.join(folder, "main.js"), {
  env: {
    ...process.env,
    MODULE_MANIFEST: path.join(folder, "companion", "manifest.json"),
    CONNECTION_ID: "test",
    VERIFICATION_TOKEN: "test",
  },
  stdio: ["ignore", "ignore", "inherit", "ipc"],
});
child.on("exit", () => process.exit());

let id = 0;
let destroying;
const call = (name, payload) =>
  child.send({ direction: "call", name, payload: JSON.stringify(payload), callbackId: ++id });

const config = { folder: process.env.LUMORA_HOME };
child.on("message", (message) => {
  const payload = message.payload ? JSON.parse(message.payload) : null;
  if (message.direction === "response") {
    console.log(JSON.stringify({ name: "done", ok: message.success, payload }));
    // Companion ends the program of a module that has cleaned up.
    if (message.callbackId === destroying) child.kill();
    return;
  }
  if (message.callbackId) child.send({ ...message, direction: "response", success: true, payload: "{}" });
  if (message.name === "register") {
    call("init", { label: "lumora", isFirstInit: false, config, lastUpgradeIndex: -1, feedbacks: {}, actions: {} });
  }
  console.log(JSON.stringify({ name: message.name, payload }));
});

readline
  .createInterface({ input: process.stdin })
  .on("line", (line) => {
    const { name, payload } = JSON.parse(line);
    call(name, payload);
  })
  .on("close", () => {
    destroying = id + 1;
    call("destroy", {});
  });
