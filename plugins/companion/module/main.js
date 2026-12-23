// Lumora in Bitfocus Companion. Companion starts this with its own Node.js.
//
// Lumora writes how to reach its engine in plugins/companion.json in its folder,
// ~/.lumora, while the plugin is turned on there. engine/src/wire.rs in Lumora
// describes the messages.
"use strict";

const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { InstanceBase, InstanceStatus, combineRgb, runEntrypoint } = require("@companion-module/base");

const FULL = 65535;
/** How often to look at what Lumora does, and to try again without it. */
const LOOK = 100;
const AGAIN = 1000;
const PATIENCE = 5000;
const FOLDER = "~/.lumora";

const INK = combineRgb(227, 233, 251);
const GROUND = combineRgb(36, 50, 92);
const GO = { bgcolor: combineRgb(79, 195, 138), color: combineRgb(6, 37, 26) };
const STANDBY = { bgcolor: combineRgb(240, 181, 72), color: combineRgb(44, 29, 0) };
const AWAY = { bgcolor: combineRgb(14, 23, 48), color: combineRgb(110, 122, 160) };

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const percent = (master) => Math.round((master / FULL) * 100);
/** Cue 1.0 is cue 1. */
const sameCue = (a, b) => String(a).trim() !== "" && Number(a) === Number(b);
const nameId = (number) => `name_${number.replace(".", "_")}`;

/** One connection to the engine. Every request gets one answer, in order. */
class Engine {
  constructor({ port, key }) {
    this.waiting = [];
    this.socket = net.connect(port, "127.0.0.1");
    this.socket.setNoDelay(true);
    this.socket.setEncoding("utf8");
    this.socket.setTimeout(PATIENCE, () => this.close());
    let text = "";
    this.socket.on("data", (more) => {
      const lines = (text + more).split("\n");
      text = lines.pop();
      lines.forEach((line) => this.answer(line));
    });
    this.socket.on("error", () => {});
    this.socket.on("close", () => this.close());
    this.ready = this.say({ lumora: 2, key });
  }

  answer(line) {
    const next = this.waiting.shift();
    try {
      const answer = JSON.parse(line);
      if ("Ok" in answer) next.resolve(answer.Ok);
      else next.reject(new Error(answer.Err));
    } catch (e) {
      next?.reject(e);
      this.close();
    }
  }

  say(message) {
    return new Promise((resolve, reject) => {
      if (this.socket.destroyed) return reject(new Error("Lumora is not there"));
      this.waiting.push({ resolve, reject });
      this.socket.write(`${JSON.stringify(message)}\n`);
    });
  }

  close() {
    this.socket.destroy();
    for (const { reject } of this.waiting.splice(0)) reject(new Error("Lumora has gone"));
  }
}

class Lumora extends InstanceBase {
  async init(config) {
    this.config = config;
    this.cues = [];
    this.look = null;
    /** Changes of the master that Lumora has not answered yet. */
    this.turning = 0;
    this.define();
    this.show();
    this.following = this.follow();
  }

  async configUpdated(config) {
    this.config = config;
    // Come back with the new folder.
    this.engine?.close();
  }

  async destroy() {
    this.ended = true;
    this.engine?.close();
    await this.following;
  }

  getConfigFields() {
    return [
      {
        type: "static-text",
        id: "info",
        width: 12,
        label: "Lumora",
        value: "Lumora must run on this computer, with the plugin companion turned on under Plugins.",
      },
      { type: "textinput", id: "folder", width: 6, label: "Folder of Lumora", default: FOLDER },
    ];
  }

  address() {
    const folder = String(this.config?.folder || FOLDER).replace(/^~(?=$|[/\\])/, os.homedir());
    try {
      return JSON.parse(fs.readFileSync(path.join(folder, "plugins", "companion.json"), "utf8"));
    } catch (e) {
      const off = "Open Lumora, and turn on the plugin companion there";
      throw new Error(e.code === "ENOENT" ? off : `Cannot read the address of Lumora: ${e.message}`);
    }
  }

  /** Stay with the engine for as long as this module runs. */
  async follow() {
    this.updateStatus(InstanceStatus.Connecting);
    let told;
    while (!this.ended) {
      let problem;
      try {
        this.engine = new Engine(this.address());
        await this.engine.ready;
        await this.watch();
      } catch (e) {
        problem = e.message;
      }
      const connected = !!this.look;
      this.engine?.close();
      this.engine = null;
      this.look = null;
      if (this.ended) return;
      // Once is enough for the same problem.
      if (connected || problem !== told) this.updateStatus(InstanceStatus.ConnectionFailure, problem);
      told = problem;
      this.show();
      await wait(AGAIN);
    }
  }

  async watch() {
    for (let n = 0; ; n++) {
      if (n % 10 === 0) {
        const { Cues: cues } = await this.engine.say({ Ask: "Cues" });
        if (JSON.stringify(cues) !== JSON.stringify(this.cues)) {
          this.cues = cues;
          this.define();
        }
      }
      const { Look: look } = await this.engine.say({ Ask: "Look" });
      // Quick turns of a dial go on from the last one, not from an old answer.
      if (this.turning) look.master = this.look.master;
      this.look = look;
      if (n === 0) this.updateStatus(InstanceStatus.Ok);
      this.show();
      await wait(LOOK);
    }
  }

  async run(what) {
    if (!this.look) throw new Error("Lumora is not there");
    await this.engine.say({ Do: what });
  }

  async setMaster(wanted) {
    if (!this.look) throw new Error("Lumora is not there");
    this.look.master = Math.round((Math.min(100, Math.max(0, wanted)) / 100) * FULL);
    this.turning++;
    try {
      await this.run({ Master: this.look.master });
    } finally {
      this.turning--;
    }
  }

  // ---- What Companion offers ----

  define() {
    this.setVariableDefinitions([
      { variableId: "cue", name: "Cue on stage: number" },
      { variableId: "cue_name", name: "Cue on stage: name" },
      { variableId: "next", name: "Next cue: number" },
      { variableId: "next_name", name: "Next cue: name" },
      { variableId: "bpm", name: "Tempo in beats per minute" },
      { variableId: "master", name: "Master in percent" },
      ...this.cues.map(({ number }) => ({ variableId: nameId(number), name: `Name of cue ${number}` })),
    ]);
    const cue = {
      type: "dropdown",
      id: "cue",
      label: "Cue",
      choices: this.cues.map(({ number, name }) => ({ id: number, label: name ? `${number} ${name}` : number })),
      default: this.cues[0]?.number ?? "1",
      allowCustom: true,
      tooltip: "Choose a cue, or type its number",
    };
    const number = (id, label, min, max, value) => ({ type: "number", id, label, min, max, default: value });
    const action = (name, callback, options = []) => ({ name, options, callback: ({ options }) => callback(options) });
    this.setActionDefinitions({
      go: action("Go", () => this.run("Go")),
      back: action("Back", () => this.run("Back")),
      goto: action(
        "Go to a cue",
        (options) => {
          const found = this.cues.find((c) => sameCue(options.cue, c.number));
          if (!found) throw new Error(`There is no cue ${options.cue}`);
          return this.run({ Goto: found.id });
        },
        [cue],
      ),
      pause: action("Pause, or go on", () => this.run("Pause")),
      release: action("Release", () => this.run("Release")),
      tap: action("Tap the tempo", () => this.run("Tap")),
      blackout: action(
        "Blackout",
        ({ to }) => this.run({ Blackout: { on: true, off: false }[to] ?? null }),
        [
          {
            type: "dropdown",
            id: "to",
            label: "Blackout",
            choices: [
              { id: "toggle", label: "On or off" },
              { id: "on", label: "On" },
              { id: "off", label: "Off" },
            ],
            default: "toggle",
          },
        ],
      ),
      master: action("Set the master", ({ percent }) => this.setMaster(Number(percent)), [
        number("percent", "Percent", 0, 100, 100),
      ]),
      master_by: action(
        "Turn the master up or down",
        ({ by }) => this.setMaster(percent(this.look?.master ?? 0) + Number(by)),
        [number("by", "Percent, below 0 for down", -100, 100, 2)],
      ),
    });
    const feedback = (name, defaultStyle, callback, options = []) => ({
      type: "boolean",
      name,
      defaultStyle,
      options,
      callback: ({ options }) => callback(options),
    });
    this.setFeedbackDefinitions({
      cue: feedback(
        "The cue is on stage",
        GO,
        (options) => this.cues.some((c) => c.id === this.look?.current && sameCue(options.cue, c.number)),
        [cue],
      ),
      paused: feedback("Paused", STANDBY, () => !!this.look?.paused),
      blackout: feedback("Blackout is on", STANDBY, () => !!this.look?.blackout),
      master: feedback(
        "The master is at",
        STANDBY,
        (options) => !!this.look && percent(this.look.master) === Number(options.percent),
        [number("percent", "Percent", 0, 100, 50)],
      ),
      away: feedback("No connection to Lumora", AWAY, () => !this.look),
    });
    this.setPresetDefinitions(this.presets());
  }

  presets() {
    const down = (actionId, options = {}) => [{ actionId, options }];
    const preset = (category, name, text, press, feedbacks = [], more = {}) => ({
      type: "button",
      category,
      name,
      style: { text, size: "auto", color: INK, bgcolor: GROUND, ...more.style },
      options: more.options,
      steps: [{ down: press, up: [], ...more.step }],
      feedbacks: [...feedbacks, { feedbackId: "away", options: {}, style: AWAY }],
    });
    const blackout = { feedbackId: "blackout", options: {}, style: STANDBY };
    const all = {
      go: preset("Run", "Go", "GO\n$(lumora:next) $(lumora:next_name)", down("go"), [], { style: GO }),
      back: preset("Run", "Back", "Back", down("back")),
      pause: preset("Run", "Pause", "Pause", down("pause"), [{ feedbackId: "paused", options: {}, style: STANDBY }]),
      release: preset("Run", "Release", "Release", down("release")),
      tap: preset("Run", "Tap", "Tap\n$(lumora:bpm)", down("tap")),
      blackout: preset("Master", "Blackout", "Black\nout", down("blackout", { to: "toggle" }), [blackout]),
      dial: preset(
        "Master",
        "Master dial: turn to dim, press for blackout",
        "Master\n$(lumora:master)%",
        down("blackout", { to: "toggle" }),
        [blackout],
        {
          options: { rotaryActions: true },
          step: { rotate_left: down("master_by", { by: -2 }), rotate_right: down("master_by", { by: 2 }) },
        },
      ),
    };
    for (const value of [100, 75, 50, 25]) {
      const at = { feedbackId: "master", options: { percent: value }, style: STANDBY };
      const press = down("master", { percent: value });
      // Full is how it should be, so that is not a thing to warn about.
      all[`master_${value}`] = preset("Master", `Master ${value}%`, `Master\n${value}%`, press, value < 100 ? [at] : []);
    }
    for (const { number, name } of this.cues) {
      const options = { cue: number };
      const text = `${number}\n$(lumora:${nameId(number)})`;
      const on = { feedbackId: "cue", options, style: GO };
      all[`cue_${number}`] = preset("Cues", name ? `Cue ${number} ${name}` : `Cue ${number}`, text, down("goto", options), [on]);
    }
    return all;
  }

  /** Tell Companion what Lumora does now, if it is something new. */
  show() {
    const { look, cues } = this;
    const at = cues.findIndex((c) => look?.current != null && c.id === look.current);
    // After a cue that was deleted on stage, nobody here knows the next one.
    const next = !look || (look.current != null && at < 0) ? undefined : cues[at + 1];
    const values = {
      cue: cues[at]?.number ?? "",
      cue_name: cues[at]?.name ?? "",
      next: next?.number ?? "",
      next_name: next?.name ?? "",
      bpm: look ? Math.round(look.tempo / 100) : "",
      master: look ? percent(look.master) : "",
      ...Object.fromEntries(cues.map(({ number, name }) => [nameId(number), name ?? ""])),
    };
    const state = JSON.stringify([values, !!look, look?.current, look?.paused, look?.blackout]);
    if (state === this.shown) return;
    this.shown = state;
    this.setVariableValues(values);
    this.checkFeedbacks();
  }
}

runEntrypoint(Lumora, []);
