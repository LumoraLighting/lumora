"use strict";
// The two parts of Lumora that use the microphone.
//
// "Follow the music": the level of what the microphone hears goes to a variable.
// The sound stays in this browser and nothing of it is kept; only a number from
// 0 to 100 goes to Lumora. A window follows into one variable at a time, and
// goes on while its parts are drawn again or another page of the canvas is open.
//
// "Beat of the sound": the tempo and beat that beats.js hears go to Lumora as
// the tempo source "sound". Each of the two has the microphone for itself, so
// that they can run at once, and to stop one leaves the other as it is.
//
// The same file is the code that runs where the sound is, and the code that
// finds the beat beside the thread that draws the page. Both say what they have
// about every 10 or 250 ms, so that no timer of the page is needed, which a
// browser slows down in a hidden tab.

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
  // How much the sound rises, by beats.js, which is loaded before this is used.
  // It goes straight to where the beat is found.
  registerProcessor("lumora-onsets", class extends AudioWorkletProcessor {
    constructor() {
      super();
      this.frames = globalThis.beats.frames(sampleRate);
      this.count = 0; // samples given to it
      this.to = null;
      this.port.onmessage = (event) => { this.to = event.data; };
    }
    process(inputs) {
      const channels = inputs[0];
      const samples = new Float32Array(channels[0]?.length ?? 128);
      for (const channel of channels) for (let i = 0; i < samples.length; i++) samples[i] += channel[i] / channels.length;
      const before = this.count;
      this.count += samples.length;
      // `time` is that of the context, at the end of the frame.
      for (const frame of this.frames.push(samples))
        this.to?.postMessage({ ...frame, time: (currentFrame + frame.end - before) / sampleRate });
      return true;
    }
  });
} else if (typeof importScripts === "function") {
  // Where the beat is found, about 4 times a second.
  importScripts("beats.js");
  onmessage = ({ data: { from, rate } }) => {
    const tracker = globalThis.beats.tracker(rate);
    let count = 0;
    from.onmessage = ({ data }) => {
      tracker.add(data);
      if (++count % Math.round(rate / 4)) return;
      const found = tracker.estimate();
      // The beat as a time of the context too.
      postMessage({ time: data.time, found: found && { tempo: found.tempo, beat: data.time - found.beat } });
    };
  };
} else {
/** What both do with a microphone. `f` gets `context`, `stream`, `source` and
 *  `node`. */
const microphone = (() => {
  const REFUSED = {
    NotAllowedError: "The browser did not allow the microphone. Allow it for this page in the browser's settings, then press again.",
    SecurityError: "The browser did not allow the microphone. Allow it for this page in the browser's settings, then press again.",
    NotFoundError: "No microphone was found.",
    NotReadableError: "The microphone could not be opened. Another program may be using it.",
  };

  /** Let go of the microphone. */
  function release(f) {
    for (const track of f.stream?.getTracks() ?? []) track.stop();
    if (f.context) {
      f.context.onstatechange = null;
      f.context.close().catch(() => {});
    }
  }

  /** Open the microphone, and make the node `name` of these modules. `false` if
   *  it is not `wanted` any more, or has been lost. `lost` is told why. */
  async function open(f, wanted, modules, name, lost) {
    const gone = (why) => { if (wanted()) lost(why); };
    // Made while the press still counts, or it may stay silent.
    f.context = new AudioContext();
    // As the music is, without what a browser does for speech.
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
    });
    // It was stopped while the browser asked.
    if (!wanted()) return stream.getTracks().forEach((track) => track.stop()), false;
    f.stream = stream;
    for (const track of stream.getAudioTracks())
      track.addEventListener("ended", () => gone("The microphone was lost."));
    for (const module of modules) await f.context.audioWorklet.addModule(module);
    await f.context.resume();
    if (!wanted()) return false;
    f.source = f.context.createMediaStreamSource(stream);
    f.node = new AudioWorkletNode(f.context, name);
    const silent = () => gone("The sound from the microphone stopped.");
    f.node.onprocessorerror = silent;
    f.context.onstatechange = () => { if (f.context.state !== "running") silent(); };
    if (f.context.state !== "running") return silent(), false;
    return true;
  }

  return {
    open,
    release,
    /** Why this page cannot have a microphone, or `null`. */
    cannot() {
      if (window.isSecureContext && navigator.mediaDevices?.getUserMedia && typeof AudioWorkletNode === "function") return null;
      return window.isSecureContext
        ? "This browser cannot listen to a microphone."
        : "A browser gives the microphone only to a secure page. Open Lumora on this computer as http://127.0.0.1 or http://localhost.";
    },
    /** What to say when `open` threw `e`. */
    failed: (e) => REFUSED[e.name] ?? `The microphone could not be used: ${e.message}`,
  };
})();

globalThis.music = (() => {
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

  /** Stop following. `why` is what the part says first. Without `zero` the
   *  variable is left alone. */
  async function stop(why = "Stopped.", { zero = true, error = false } = {}) {
    const f = now;
    if (!f) return;
    const mine = ++turn;
    now = null;
    const started = Boolean(f.stream);
    microphone.release(f);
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
    else if (variables.some((v) => v.number === f.number && v.calculated))
      stop(`${f.name} is calculated now, so following has stopped.`, { zero: false, error: true });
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

  async function start(number) {
    const variable = state.variables.find((v) => v.number === number);
    if (!variable) return;
    stop();
    turn++;
    const no = microphone.cannot();
    if (no) return tell(no, true);
    const f = { number, name: variable.name, opened: state.opened, level: 0, top: 0, sent: 0, looked: 0, busy: null };
    now = f;
    tell("Waiting for the microphone.");
    try {
      const lost = (why) => stop(why, { error: true });
      if (!(await microphone.open(f, () => now === f, ["music.js"], "lumora-level", lost))) return;
      f.node.port.onmessage = (event) => hear(f, event.data);
      // It runs only if it leads somewhere. It puts out silence.
      f.node.connect(f.context.destination);
      wire();
      tell("");
      mark();
      others?.postMessage({ number, opened: f.opened });
    } catch (e) {
      if (now !== f) return;
      now = null;
      microphone.release(f);
      mark();
      tell(microphone.failed(e), true);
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
    microphone.release(now);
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

globalThis.soundBeat = (() => {
  const STALE = 500; // ms without a state from the page, after which it is asked for here
  const OLD = 1000; // ms after which what was found says nothing any more

  let now = null; // what listens, or is about to
  const others = typeof BroadcastChannel === "function" ? new BroadcastChannel("lumora-beat") : null;
  const self = { note: "", error: false };

  const tell = (note, error = false) => {
    self.note = note;
    self.error = error;
  };
  function mark() {
    const b = $("hearing");
    b.hidden = !now?.stream;
    if (now?.stream) b.textContent = "Beat of the sound. Stop";
  }

  function release(c) {
    c.worker?.terminate();
    microphone.release(c);
  }

  /** Stop listening. `why` is what the part says. */
  function stop(why = "Stopped.", error = false) {
    const c = now;
    if (!c) return;
    now = null;
    release(c);
    mark();
    tell(why, error);
    if (error) say(why, true);
  }

  // Another show has its own speed masters, which may follow sound for another reason.
  function watch(c, opened) {
    if (now === c && opened !== c.opened) stop("The show was changed, so listening for the beat has stopped.", true);
  }

  /** In a hidden tab the page asks for the state only now and then. */
  async function look(c) {
    c.looked = performance.now();
    try {
      const news = await (await fetch(`state?since=${known}`, { signal: AbortSignal.timeout(2000) })).json();
      const opened = (news.whole ?? news.set)?.opened;
      if (opened !== undefined) watch(c, opened);
    } catch {
      // Sending tells that Lumora is not answering.
    }
  }

  async function send(c) {
    c.busy = true;
    if (performance.now() - Math.max(heard, c.looked) > STALE) await look(c);
    // A stop or a quiet part may have come meanwhile.
    if (now === c && c.found) {
      const { tempo, beat, time } = c.found;
      // The age of the sound: since it was heard here, and on its way in, if the
      // browser says how long that takes.
      const latency = c.stream.getAudioTracks()[0]?.getSettings().latency ?? 0;
      const ago = Math.round(Math.max(0, c.context.currentTime - time + latency) * 1e6);
      const place = ((time - beat) * tempo) / 60;
      if (tempo < 20 || tempo > 300) tell("Lumora takes a tempo of 20 to 300 BPM.", true);
      // Older than a second is of no use.
      else if (ago <= 1e6) {
        let failed = null;
        try {
          const response = await fetch("sync", {
            method: "POST",
            body: JSON.stringify({ source: "sound", tempo: Math.round(tempo * 100) / 100, beat: place - Math.floor(place), within: 1, ago_us: ago, opened: c.opened }),
            signal: AbortSignal.timeout(2000),
          });
          failed = response.ok ? (await response.json()).error : `Lumora answered ${response.status}`;
        } catch {
          failed = "Lumora is not answering";
        }
        // Lumora refused it, as this page did not know of the other show yet.
        if (failed === "another show is open") watch(c, null);
        // A quiet part or a press may have come meanwhile, after which this
        // says nothing any more.
        else if (now === c && c.found) tell(failed ? `Not sent: ${failed}. Still trying.` : "", Boolean(failed));
      }
    }
    c.busy = false;
  }

  function hear(c, { time, found }) {
    if (now !== c) return;
    watch(c, state.opened);
    if (now !== c) return;
    c.heard = performance.now();
    // Not sure: nothing is sent, and the speed master goes on as it was.
    if (!found) {
      c.found = null;
      return tell("");
    }
    const scaled = beats.scaled(found, c.factor, c.last);
    c.last = scaled.beat;
    c.found = { ...scaled, time };
    if (!c.busy) send(c);
  }

  async function start() {
    if (now) return;
    const no = microphone.cannot();
    if (no || typeof Worker !== "function") return tell(no ?? "This browser cannot find a beat.", true);
    const c = { opened: state.opened, factor: 1, last: null, found: null, heard: 0, looked: 0, busy: false };
    now = c;
    tell("Waiting for the microphone.");
    const lost = (why) => stop(why, true);
    try {
      if (!(await microphone.open(c, () => now === c, ["beats.js", "music.js"], "lumora-onsets", lost))) return;
      c.worker = new Worker("music.js");
      c.worker.onerror = () => { if (now === c) lost("The beat could not be looked for."); };
      c.worker.onmessage = ({ data }) => hear(c, data);
      const { port1, port2 } = new MessageChannel();
      const rate = c.context.sampleRate / Math.round(c.context.sampleRate / 100);
      c.worker.postMessage({ from: port2, rate }, [port2]);
      c.node.port.postMessage(port1, [port1]);
      // It runs only if it leads somewhere. It puts out silence.
      c.source.connect(c.node).connect(c.context.destination);
      tell("");
      mark();
      others?.postMessage("listening");
    } catch (e) {
      if (now !== c) return;
      now = null;
      release(c);
      mark();
      tell(microphone.failed(e), true);
      say(self.note, true);
    }
  }

  // Two windows must not both send the beat. The one that began last goes on.
  others?.addEventListener("message", () => {
    if (now?.stream) stop("Another window listens for the beat now.");
  });
  addEventListener("pagehide", () => stop("Stopped, as the page was left."));
  $("hearing").addEventListener("click", () => stop());

  /** What the part says. */
  function words() {
    if (self.note || !now?.stream) return self.note;
    if (!now.found || performance.now() - now.heard > OLD) return "Listening.";
    const times = { 0.5: ", half of what it hears", 1: "", 2: ", twice what it hears" }[now.factor];
    const unused = state.speed_masters.some((m) => m.source === "sound") ? "" : " No speed master has Sound as its source.";
    return `${now.found.tempo.toFixed(1)} BPM${times}.${unused}`;
  }

  return Object.assign(self, {
    start,
    stop,
    words,
    /** "Half" with 0.5 and "Double" with 2. */
    correct(by) {
      if (!now) return;
      now.factor = Math.min(2, Math.max(0.5, now.factor * by));
      now.last = now.found = null;
      tell("");
    },
    factor: () => now?.factor ?? 1,
    on: () => Boolean(now),
  });
})();
}
