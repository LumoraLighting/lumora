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
const part = (wanted) => Math.round((Math.min(100, Math.max(0, wanted)) / 100) * FULL);
/** Cue 1.0 is cue 1. */
const sameCue = (a, b) => String(a).trim() !== "" && Number(a) === Number(b);
const nameId = (number) => `name_${number.replace(".", "_")}`;
/** The list that every show has. Buttons from before there were more are for it. */
const MAIN = 1;
const PROGRAM_WORDS = ["Fixture", "Group", "Thru", "Plus", "Minus", "Next", "Last", "At", "Intensity", "Full", "Out", "Color", "Position", "Beam", "Preset", "Effect", "Store", "Cue", "Fade", "Delay", "Only", "Track", "Update", "Clear", "Undo", "Palette", "Reference", "Mode", "Absolute"];
const DIGITS = [..."0123456789."];

const listName = ({ number, shown, name }) => name || `List ${shown ?? number}`;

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
    this.ready = this.say({ lumora: 3, key });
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
    this.lists = [{ number: MAIN, name: null, cues: [] }];
    this.look = null;
    /** Changes of the master and of levels that Lumora has not answered yet. */
    this.turning = {};
    this.programLine = "";
    this.programReply = "";
    this.programQueue = Promise.resolve();
    this.timecode = [];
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
      { type: "textinput", id: "desk", width: 6, label: "Desk API address (optional)", default: "http://127.0.0.1:7070" },
      { type: "textinput", id: "deskKeyFile", width: 12, label: "Desk API key file (optional; key itself is not displayed)", default: "" },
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
        // Do not wait on the desk API from the engine playback loop.
        if (!this.readingTimecode) {
          this.readingTimecode = this.readTimecode().finally(() => { this.readingTimecode = null; });
        }
        const { Lists: lists } = await this.engine.say({ Ask: "Lists" });
        if (JSON.stringify(lists) !== JSON.stringify(this.lists)) {
          this.lists = lists;
          this.define();
        }
      }
      const { Look: look } = await this.engine.say({ Ask: "Look" });
      // Quick turns of a dial go on from the last one, not from an old answer.
      if (this.turning.master) look.master = this.look.master;
      for (const list of look.lists) if (this.turning[list.number]) list.level = this.now(list.number).level;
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

  /** How a list goes, if there is one with this number. */
  now(list) {
    return this.look?.lists.find((l) => l.number === Number(list ?? MAIN));
  }

  /** An order for one list. */
  async play({ list }, what) {
    if (this.look && !this.now(list)) throw new Error(`There is no cue list ${list}`);
    await this.run({ List: [Number(list ?? MAIN), what] });
  }

  /** Several of these can be on their way at once. */
  async turn(id, order) {
    this.turning[id] = (this.turning[id] ?? 0) + 1;
    try {
      await order();
    } finally {
      this.turning[id]--;
    }
  }

  async setMaster(wanted) {
    if (!this.look) throw new Error("Lumora is not there");
    this.look.master = part(wanted);
    await this.turn("master", () => this.run({ Master: this.look.master }));
  }

  async setLevel(options, wanted) {
    const now = this.now(options.list);
    if (now) now.level = part(wanted(percent(now.level)));
    await this.turn(Number(options.list), () => this.play(options, { Level: now?.level ?? FULL }));
  }

  /** A command buffer local to this Companion instance. */
  typeProgram(token) {
    if (!PROGRAM_WORDS.includes(token) && !DIGITS.includes(token)) return;
    const join = DIGITS.includes(token) && /[0-9.]$/.test(this.programLine);
    const line = this.programLine + (join || !this.programLine ? "" : " ") + token;
    if (line.length <= 2048) this.programLine = line;
    this.show();
  }

  deskKey() {
    const file = this.config?.deskKeyFile;
    return file ? fs.readFileSync(String(file).replace(/^~(?=$|[/\\])/, os.homedir()), "utf8").trim() : "";
  }

  async readTimecode() {
    try {
      const key = this.deskKey();
      if (!key) { this.timecode = []; return; }
      const url = new URL("/api/look/timecode", this.config?.desk || "http://127.0.0.1:7070");
      if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) return;
      const response = await fetch(url, { headers: { Authorization: `Bearer ${key}` }, signal: AbortSignal.timeout(PATIENCE), redirect: "error" });
      if (!response.ok) throw new Error("Timecode unavailable");
      this.timecode = (await response.json()).tracks ?? [];
    } catch { this.timecode = []; }
    if (!this.ended) this.show();
  }

  sendProgram(line) {
    const run = async () => {
      try {
        const key = this.deskKey();
        if (!key) throw new Error("Set a Desk API key in Companion");
        const url = new URL("/api/run", this.config?.desk || "http://127.0.0.1:7070");
        if (!["http:", "https:"].includes(url.protocol) || url.username || url.password)
          throw new Error("Invalid Desk API address");
        const response = await fetch(url, {
          method: "POST",
          headers: { Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
          body: JSON.stringify({ lines: [line] }),
          signal: AbortSignal.timeout(PATIENCE),
          redirect: "error",
        });
        if (!response.ok) throw new Error(`Desk API: HTTP ${response.status}`);
        const result = await response.json();
        this.programReply = result.error || (result.done ?? []).map((done) => done.reply ?? "").join("\n");
      } catch {
        // Never log a request, headers or a credential.
        this.programReply = !this.config?.deskKeyFile ? "Set a Desk API key file in Companion" : "Desk API request failed";
      }
      this.show();
    };
    this.programQueue = this.programQueue.then(run, run);
    return this.programQueue;
  }

  enterProgram() {
    const line = this.programLine;
    if (!line) return;
    this.programLine = "";
    this.show();
    return this.sendProgram(line);
  }

  // ---- What Companion offers ----

  define() {
    const main = this.lists.find((l) => l.number === MAIN)?.cues ?? [];
    const others = this.lists.filter((l) => l.number !== MAIN);
    this.setVariableDefinitions([
      { variableId: "cue", name: "Cue on stage: number" },
      { variableId: "cue_name", name: "Cue on stage: name" },
      { variableId: "next", name: "Next cue: number" },
      { variableId: "next_name", name: "Next cue: name" },
      { variableId: "bpm", name: "Tempo in beats per minute" },
      { variableId: "master", name: "Master in percent" },
      { variableId: "program_line", name: "Programming command line" },
      { variableId: "program_reply", name: "Last programming answer" },
      ...Array.from({ length: 10 }, (_, i) => [
        { variableId: `tc_${i + 1}_frame`, name: `Timecode track ${i + 1}: frame` },
        { variableId: `tc_${i + 1}_state`, name: `Timecode track ${i + 1}: state` },
      ]).flat(),
      ...main.map(({ number }) => ({ variableId: nameId(number), name: `Name of cue ${number}` })),
      ...this.lists.map((l) => ({ variableId: `level_${l.number}`, name: `${listName(l)}: level in percent` })),
      ...others.flatMap((l) => [
        { variableId: `list_${l.number}`, name: `${listName(l)}: name` },
        { variableId: `cue_${l.number}`, name: `${listName(l)}: number of the cue on stage` },
        { variableId: `cue_name_${l.number}`, name: `${listName(l)}: name of the cue on stage` },
        { variableId: `next_${l.number}`, name: `${listName(l)}: number of the next cue` },
        { variableId: `next_name_${l.number}`, name: `${listName(l)}: name of the next cue` },
        ...l.cues.map(({ number }) => ({
          variableId: `list_${l.number}_${nameId(number)}`,
          name: `${listName(l)}: name of cue ${number}`,
        })),
      ]),
    ]);
    // The same number may be a cue in several lists.
    const called = new Map();
    for (const { number, name } of this.lists.flatMap((l) => l.cues))
      called.set(number, [...(called.get(number) ?? []), ...(name ? [name] : [])]);
    const cue = {
      type: "dropdown",
      id: "cue",
      label: "Cue",
      choices: [...called].map(([number, names]) => ({ id: number, label: `${number} ${names.join(" / ")}`.trim() })),
      default: main[0]?.number ?? "1",
      allowCustom: true,
      tooltip: "Choose a cue, or type its number",
    };
    const list = {
      type: "dropdown",
      id: "list",
      label: "Cue list",
      choices: this.lists.map((l) => ({ id: l.number, label: l.name ? `${l.shown ?? l.number} ${l.name}` : listName(l) })),
      default: MAIN,
    };
    const number = (id, label, min, max, value) => ({ type: "number", id, label, min, max, default: value });
    const action = (name, callback, options = []) => ({ name, options, callback: ({ options }) => callback(options) });
    this.setActionDefinitions({
      program_word: action("Programming word", ({ word }) => this.typeProgram(word), [
        { type: "dropdown", id: "word", label: "Word", choices: PROGRAM_WORDS.map((word) => ({ id: word, label: word })), default: "Fixture" },
      ]),
      program_digit: action("Programming digit", ({ digit }) => this.typeProgram(digit), [
        { type: "dropdown", id: "digit", label: "Digit", choices: DIGITS.map((digit) => ({ id: digit, label: digit })), default: "1" },
      ]),
      program_enter: action("Please / Enter", () => this.enterProgram()),
      program_backspace: action("Backspace", () => { this.programLine = this.programLine.slice(0, -1).trimEnd(); this.show(); }),
      program_escape: action("Cancel typed command", () => { this.programLine = ""; this.show(); }),
      program_clear: action("Clear programmer", () => this.sendProgram("Clear")),
      program_undo: action("Undo programming", () => this.sendProgram("Undo")),
      program_line: action("Send programming command", ({ line }) => this.sendProgram(line), [
        { type: "textinput", id: "line", label: "Command", default: "Fixture 1 At Full" },
      ]),
      go: action("Go", (options) => this.play(options, "Go"), [list]),
      back: action("Back", (options) => this.play(options, "Back"), [list]),
      goto: action(
        "Go to a cue",
        (options) => {
          const cues = this.lists.find((l) => l.number === Number(options.list ?? MAIN))?.cues ?? [];
          const found = cues.find((c) => sameCue(options.cue, c.number));
          if (!found) throw new Error(`There is no cue ${options.cue}`);
          return this.play(options, { Goto: found.id });
        },
        [cue, list],
      ),
      pause: action("Pause, or go on", () => this.run("Pause")),
      release: action("Release", (options) => this.play(options, "Release"), [list]),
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
      level: action("Set the level of a cue list", (options) => this.setLevel(options, () => Number(options.percent)), [
        list,
        number("percent", "Percent", 0, 100, 100),
      ]),
      level_by: action(
        "Turn a cue list up or down",
        (options) => this.setLevel(options, (now) => now + Number(options.by)),
        [list, number("by", "Percent, below 0 for down", -100, 100, 2)],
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
        (options) => {
          const { cue: at } = this.place(options.list);
          return !!at && sameCue(options.cue, at.number);
        },
        [cue, list],
      ),
      list: feedback("The cue list is on stage", GO, (options) => this.now(options.list)?.current != null, [list]),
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
    for (let i = 1; i <= 10; i++)
      all[`tc_${i}`] = preset("Timecode", `Track ${i}`, `TC ${i} $(lumora:tc_${i}_state)\nFrame $(lumora:tc_${i}_frame)`, []);
    for (const word of PROGRAM_WORDS)
      all[`program_word_${word}`] = preset("Programming", word, word, down("program_word", { word }));
    for (const digit of DIGITS)
      all[`program_digit_${digit}`] = preset("Programming", digit, digit, down("program_digit", { digit }));
    for (const [id, label] of [["enter", "Please"], ["backspace", "Backspace"], ["escape", "Cancel"], ["clear", "Clear now"], ["undo", "Undo now"]])
      all[`program_${id}`] = preset("Programming", label, label, down(`program_${id}`));
    all.program_display = preset("Programming", "Command and answer", "$(lumora:program_line)\n$(lumora:program_reply)", []);
    for (const value of [100, 75, 50, 25]) {
      const at = { feedbackId: "master", options: { percent: value }, style: STANDBY };
      const press = down("master", { percent: value });
      // Full is how it should be, so that is not a thing to warn about.
      all[`master_${value}`] = preset("Master", `Master ${value}%`, `Master\n${value}%`, press, value < 100 ? [at] : []);
    }

    for (const l of this.lists) {
      const list = l.number;
      const first = list === MAIN;
      const id = first ? "" : `_${list}`;
      const cuesIn = first ? "Cues" : listName(l);
      const title = first ? listName(l) : `$(lumora:list_${list})`;
      const on = { feedbackId: "list", options: { list }, style: GO };
      if (!first) {
        all[`go${id}`] = preset(cuesIn, "Go", `${title}\nGO $(lumora:next_${list})`, down("go", { list }), [on]);
        all[`back${id}`] = preset(cuesIn, "Back", `${title}\nBack`, down("back", { list }));
        all[`release${id}`] = preset(cuesIn, "Release", `${title}\nRelease`, down("release", { list }));
      }
      {
        all[`level_${list}`] = preset(
          first ? "Run" : cuesIn,
          "Level dial: turn to dim the list, press for full",
          `${title}\n$(lumora:level_${list})%`,
          down("level", { list, percent: 100 }),
          [on],
          {
            options: { rotaryActions: true },
            step: {
              rotate_left: down("level_by", { list, by: -2 }),
              rotate_right: down("level_by", { list, by: 2 }),
            },
          },
        );
      }
      for (const { number, name } of l.cues) {
        const options = { cue: number, list };
        const text = `${number}\n$(lumora:${first ? "" : `list_${list}_`}${nameId(number)})`;
        const live = { feedbackId: "cue", options, style: GO };
        const label = name ? `Cue ${number} ${name}` : `Cue ${number}`;
        all[`cue${id}_${number}`] = preset(cuesIn, label, text, down("goto", options), [live]);
      }
    }
    return all;
  }

  /** The cue of a list that is on stage, and the one after it. */
  place(list) {
    const number = Number(list ?? MAIN);
    const cues = this.lists.find((l) => l.number === number)?.cues ?? [];
    const now = this.now(number);
    const at = cues.findIndex((c) => now?.current != null && c.id === now.current);
    // After a cue that was deleted on stage, nobody here knows the next one.
    const next = !now || (now.current != null && at < 0) ? undefined : cues[at + 1];
    return { cue: cues[at], next };
  }

  /** Tell Companion what Lumora does now, if it is something new. */
  show() {
    const { look } = this;
    const values = {
      program_line: this.programLine,
      program_reply: this.programReply,
      bpm: look ? Math.round(look.tempo / 100) : "",
      master: look ? percent(look.master) : "",
    };
    for (let i = 1; i <= 10; i++) {
      const track = this.timecode.find((t) => t.number === i);
      values[`tc_${i}_frame`] = track?.position?.frame ?? "";
      values[`tc_${i}_state`] = track?.state ?? "";
    }
    for (const l of this.lists) {
      const first = l.number === MAIN;
      const id = first ? "" : `_${l.number}`;
      const { cue, next } = this.place(l.number);
      values[`cue${id}`] = cue?.number ?? "";
      values[`cue_name${id}`] = cue?.name ?? "";
      values[`next${id}`] = next?.number ?? "";
      values[`next_name${id}`] = next?.name ?? "";
      values[`level_${l.number}`] = look ? percent(this.now(l.number)?.level ?? FULL) : "";
      if (!first) values[`list_${l.number}`] = listName(l);
      for (const { number, name } of l.cues) values[`${first ? "" : `list_${l.number}_`}${nameId(number)}`] = name ?? "";
    }
    const current = look?.lists.map((l) => l.current);
    const state = JSON.stringify([values, !!look, current, look?.paused, look?.blackout]);
    if (state === this.shown) return;
    this.shown = state;
    this.setVariableValues(values);
    this.checkFeedbacks();
  }
}

runEntrypoint(Lumora, []);
