// Fake desk and Companion host. No network, lighting or external services.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const vm = require("node:vm");
const { test } = require("node:test");

test("Companion programming, feedback and layouts", async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "lumora-companion-"));
  const file = path.join(temp, "key");
  fs.writeFileSync(file, "fake-key", { mode: 0o600 });
  const requests = [];
  let Module;
  class Base {
    setVariableDefinitions(v) { this.variables = v; }
    setVariableValues(v) { this.values = v; }
    setActionDefinitions(a) { this.actions = a; }
    setPresetDefinitions(p) { this.layouts = p; }
    setFeedbackDefinitions() {}
    checkFeedbacks() {}
  }
  const base = { InstanceBase: Base, InstanceStatus: {}, combineRgb: () => 0,
    runEntrypoint: (instance) => { Module = instance; } };
  const fetch = async (url, options) => {
    assert.equal(options.headers.Authorization, "Bearer fake-key");
    requests.push({ path: url.pathname, body: options.body });
    return { ok: true, json: async () => url.pathname === "/api/look/timecode"
      ? { tracks: [{ number: 1, position: { frame: 100 }, state: "locked" }] }
      : { done: [{ reply: "stored" }], error: null } };
  };
  try {
    vm.runInNewContext(fs.readFileSync(path.join(__dirname, "module/main.js"), "utf8"), {
      require: (name) => name === "@companion-module/base" ? base : require(name),
      fetch, URL, AbortSignal, setTimeout,
    });
    const instance = new Module();
    instance.follow = async () => {};
    await instance.init({ desk: "http://127.0.0.1:7070", deskKeyFile: file });
    const action = (id, options = {}) => instance.actions[id].callback({ options });
    for (const [id, options] of [
      ["program_word", { word: "Fixture" }], ["program_digit", { digit: "1" }],
      ["program_word", { word: "At" }], ["program_word", { word: "Full" }],
    ]) await action(id, options);
    assert.equal(instance.values.program_line, "Fixture 1 At Full");
    await action("program_enter");
    assert.equal(JSON.parse(requests[0].body).lines[0], "Fixture 1 At Full");
    assert.equal(instance.values.program_reply, "stored");
    await action("program_clear");
    await action("program_undo");
    await action("program_line", { line: "Store Cue 15 Fade 3" });
    assert.equal(JSON.parse(requests[3].body).lines[0], "Store Cue 15 Fade 3");
    // Step 12: the operator words must be available as real Companion
    // presets, not just free text in a command action. Digits stay exact text.
    for (const word of ["Palette", "Reference", "Mode", "Absolute"]) {
      assert.ok(instance.actions.program_word.options[0].choices.some(c => c.id === word), word);
      assert.ok(instance.layouts[`program_word_${word}`], word);
    }
    const type = async tokens => {
      for (const token of tokens)
        await action(/^[0-9.]$/.test(token) ? "program_digit" : "program_word",
          /^[0-9.]$/.test(token) ? { digit: token } : { word: token });
      await action("program_enter");
    };
    await type(["Palette", "Beam", "8", "0", "Mode", "Absolute"]);
    assert.equal(JSON.parse(requests[4].body).lines[0], "Palette Beam 80 Mode Absolute");
    await type(["Group", "2", "0", "1", "Reference"]);
    assert.equal(JSON.parse(requests[5].body).lines[0], "Group 201 Reference");
    await type(["Store", "Preset", "2", "0", "0", ".", "1", "Color"]);
    assert.equal(JSON.parse(requests[6].body).lines[0], "Store Preset 200.1 Color");
    await instance.readTimecode();
    assert.equal(instance.values.tc_1_frame, 100);
    assert.equal(instance.values.tc_1_state, "locked");
    assert.ok(instance.actions.master_by && instance.actions.level_by);
    for (const preset of Object.values(instance.layouts))
      for (const step of preset.steps)
        for (const actions of Object.values(step))
          for (const action of actions) assert.ok(instance.actions[action.actionId]);
    instance.config = {};
    await action("program_line", { line: "Clear" });
    assert.match(instance.values.program_reply, /key file/);
    assert.equal(requests.length, 8);
  } finally { fs.rmSync(temp, { recursive: true, force: true }); }
});
