"use strict";
// "Follow the music": the level of what the microphone hears goes to a variable.
// The sound stays in this browser and nothing of it is kept; only a number from
// 0 to 100 goes to Lumora. A window follows into one variable at a time, and
// goes on while its parts are drawn again or another page of the canvas is open.
//
// The same file is the code that runs where the sound is. It tells the level
// about every 10 ms, so that no timer of the page is needed, which a browser
// slows down in a hidden tab.

if (typeof registerProcessor === "function") {
  registerProcessor("lumora-level", class extends AudioWorkletProcessor {
    constructor() {
      super();
      this.sum = 0;
      this.count = 0;
    }
    process(inputs) {
      const channels = inputs[0];
      const length = channels[0]?.length ?? 128;
      for (const samples of channels) for (const v of samples) this.sum += (v * v) / channels.length;
      this.count += length;
      if (this.count >= 512) {
        this.port.postMessage(Math.sqrt(this.sum / this.count));
        this.sum = this.count = 0;
      }
      return true;
    }
  });
} else globalThis.music = (() => {
  const EVERY = 34; // ms from one level to the next, so at most 30 a second
  const STALE = 500; // ms without a state from the page, after which it is asked for here
  const BANDS = { all: null, low: ["lowpass", 200], high: ["highpass", 2000] };

  let now = null; // what is followed, or about to be
  let turn = 0; // counts each start and stop
  const owing = new Set(); // those whose variable may not be at 0 yet
  const others = typeof BroadcastChannel === "function" ? new BroadcastChannel("lumora-music") : null;
  const self = { band: "all", gain: 12, note: "", error: false };

  const tell = (note, error = false) => {
    self.note = note;
    self.error = error;
  };
  function mark() {
    const b = $("following");
    b.hidden = !now?.stream;
    if (now?.stream) b.textContent = `Following the music: ${now.name}. Stop`;
  }

  /** `null`, or why the level was not set. */
  async function post(f, level, keepalive = false) {
    try {
      const response = await fetch("variable", {
        method: "POST",
        // Lumora refuses it if this is not that variable any more.
        body: JSON.stringify({ variable: f.number, level, name: f.name, opened: f.opened }),
        keepalive,
        signal: AbortSignal.timeout(2000),
      });
      if (!response.ok) return `Lumora answered ${response.status}`;
      return (await response.json()).error ?? null;
    } catch {
      return "Lumora is not answering";
    }
  }

  /** Let go of the microphone. */
  function release(f) {
    for (const track of f.stream?.getTracks() ?? []) track.stop();
    if (f.context) {
      f.context.onstatechange = null;
      f.context.close().catch(() => {});
    }
  }

  /** Stop following. `why` is what the part says first. Without `zero` the
   *  variable is left alone. */
  async function stop(why = "Stopped.", { zero = true, error = false } = {}) {
    const f = now;
    if (!f) return;
    const mine = ++turn;
    now = null;
    const started = Boolean(f.stream);
    release(f);
    mark();
    if (error) say(why, true);
    if (!started || !zero) return tell(why, error);
    owing.add(f);
    tell(`${why} Setting ${f.name} to 0.`, error);
    // After the level that is on its way, so that it does not come later.
    await f.busy;
    let failed = null;
    for (let i = 0; i < 3 && owing.has(f); i++) {
      failed = await post(f, 0);
      if (!failed || failed.startsWith("no variable")) break;
    }
    owing.delete(f);
    // Then it is not there to be set.
    const gone = failed?.startsWith("no variable");
    const words = gone ? `${why} ${f.name} is not there any more, so it was not set.`
      : failed ? `${why} ${f.name} could not be set to 0: ${failed}.` : `${why} ${f.name} is at 0.`;
    if (failed) say(words, true);
    // What was pressed since has its own words.
    if (turn === mine) tell(words, error || Boolean(failed));
  }

  /** Whether the variable that is followed is still the one that was chosen. */
  function watch(f, { opened, variables }) {
    // Another show has its own variables, and they are left alone.
    if (opened !== f.opened) stop("The show was changed, so following has stopped.", { zero: false, error: true });
    else if (!variables.some((v) => v.number === f.number && v.name === f.name))
      stop(`${f.name} was removed, so following has stopped.`, { zero: false, error: true });
  }

  /** In a hidden tab the page asks for the state only now and then. */
  async function look(f) {
    f.looked = performance.now();
    try {
      const news = await (await fetch(`state?since=${known}`, { signal: AbortSignal.timeout(2000) })).json();
      const told = news.whole ?? news.set;
      if (now === f && told) watch(f, { ...state, ...told });
    } catch {
      // Sending tells that Lumora is not answering.
    }
  }

  function hear(f, rms) {
    if (now !== f) return;
    f.level = Math.min(100, Math.round(rms * 10 ** (self.gain / 20) * 1000) / 10);
    f.top = Math.max(f.top, f.level);
    watch(f, state);
    if (now !== f) return;
    const time = performance.now();
    if (time - Math.max(heard, f.looked) > STALE) look(f);
    if (f.busy || time - f.sent < EVERY) return;
    const level = f.top;
    f.top = 0;
    f.sent = time;
    f.busy = post(f, level).then(async (failed) => {
      const gone = failed?.startsWith("no variable");
      // It may be that another show is open, which has its own words.
      if (gone && now === f) await look(f);
      f.busy = null;
      if (now !== f) return;
      if (gone) stop(`${f.name} was removed, so following has stopped.`, { zero: false, error: true });
      else if (failed) tell(`Not sent: ${failed}. Still trying.`, true);
      else if (self.error) tell("");
    });
  }

  /** Put the filter that is chosen between the microphone and the level. */
  function wire() {
    const f = now;
    if (!f?.node) return;
    f.source.disconnect();
    f.filter?.disconnect();
    f.filter = null;
    const band = BANDS[self.band];
    if (!band) return void f.source.connect(f.node);
    f.filter = new BiquadFilterNode(f.context, { type: band[0], frequency: band[1] });
    f.source.connect(f.filter).connect(f.node);
  }

  const REFUSED = {
    NotAllowedError: "The browser did not allow the microphone. Allow it for this page in the browser's settings, then press again.",
    SecurityError: "The browser did not allow the microphone. Allow it for this page in the browser's settings, then press again.",
    NotFoundError: "No microphone was found.",
    NotReadableError: "The microphone could not be opened. Another program may be using it.",
  };

  async function start(number) {
    const variable = state.variables.find((v) => v.number === number);
    if (!variable) return;
    stop();
    turn++;
    if (!window.isSecureContext || !navigator.mediaDevices?.getUserMedia || typeof AudioWorkletNode !== "function") {
      tell(window.isSecureContext
        ? "This browser cannot listen to a microphone."
        : "A browser gives the microphone only to a secure page. Open Lumora on this computer as http://127.0.0.1 or http://localhost.", true);
      return;
    }
    const f = { number, name: variable.name, opened: state.opened, level: 0, top: 0, sent: 0, looked: 0, busy: null };
    now = f;
    tell("Waiting for the microphone.");
    try {
      // Made while the press still counts, or it may stay silent.
      f.context = new AudioContext();
      // As the music is, without what a browser does for speech.
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
      });
      // It was stopped while the browser asked.
      if (now !== f) return void stream.getTracks().forEach((track) => track.stop());
      f.stream = stream;
      for (const track of stream.getAudioTracks())
        track.addEventListener("ended", () => { if (now === f) stop("The microphone was lost.", { error: true }); });
      await f.context.audioWorklet.addModule("music.js");
      await f.context.resume();
      if (now !== f) return;
      f.source = f.context.createMediaStreamSource(stream);
      f.node = new AudioWorkletNode(f.context, "lumora-level");
      f.node.port.onmessage = (event) => hear(f, event.data);
      const lost = () => { if (now === f) stop("The sound from the microphone stopped.", { error: true }); };
      f.node.onprocessorerror = lost;
      f.context.onstatechange = () => { if (f.context.state !== "running") lost(); };
      if (f.context.state !== "running") return lost();
      // It runs only if it leads somewhere. It puts out silence.
      f.node.connect(f.context.destination);
      wire();
      tell("");
      mark();
      others?.postMessage({ number, opened: f.opened });
    } catch (e) {
      if (now !== f) return;
      now = null;
      release(f);
      mark();
      tell(REFUSED[e.name] ?? `The microphone could not be used: ${e.message}`, true);
      say(self.note, true);
    }
  }

  // Two windows must not send to one variable. The one that began last goes on.
  others?.addEventListener("message", ({ data }) => {
    if (now?.stream && now.number === data.number && now.opened === data.opened)
      stop(`Another window follows the music into ${now.name} now.`, { zero: false });
  });

  // The page is closed, or left. Nothing can be waited for.
  addEventListener("pagehide", () => {
    if (now?.stream) owing.add(now);
    for (const f of owing) post(f, 0, true);
    owing.clear();
    if (!now) return;
    release(now);
    now = null;
    mark();
    tell("Stopped, as the page was left.");
  });
  $("following").addEventListener("click", () => stop());

  return Object.assign(self, {
    start,
    stop,
    choose(band) {
      self.band = band;
      wire();
    },
    /** The number of the variable that is followed, or `null`. */
    number: () => now?.number ?? null,
    listening: () => Boolean(now?.stream),
    level: () => (now?.stream ? now.level : 0),
    name: () => now?.name ?? "",
  });
})();
