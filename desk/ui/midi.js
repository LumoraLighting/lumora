"use strict";
// "MIDI clock": the clock of a MIDI input goes to Lumora as the tempo source
// "midi". Only the clock is read, with start, continue, stop and song position,
// and no notes. A window reads one input at a time, and goes on while its parts
// are drawn again or another page of the canvas is open.
//
// What is sent is sent as messages come, so that no timer of the page is needed,
// which a browser slows down in a hidden tab.

globalThis.midiClock = (() => {
  const EVERY = 240; // ms from one sending to the next, so about 4 a second
  const STALE = 500; // ms without a state from the page, after which it is asked for here
  const CLOCKS = 24; // in a beat
  const KEPT = 2 * CLOCKS + 1; // the times of the last two beats

  let now = null; // what is read, or about to be
  let last = null; // the id of the input that was chosen last
  const others = typeof BroadcastChannel === "function" ? new BroadcastChannel("lumora-midi") : null;
  const self = { note: "", error: false };

  const tell = (note, error = false) => {
    self.note = note;
    self.error = error;
  };
  function mark() {
    const b = $("clocking");
    b.hidden = !now?.input;
    if (now?.input) b.textContent = `MIDI clock: ${now.input.name}. Stop`;
  }

  /** Forget what came from the input. */
  const fresh = () => ({
    times: [], // of the last clocks
    next: 0, // the place of the next clock, in clocks
    at: null, // the place of the latest one, or null before one that counts
    within: 1, // 4 once the bar is known
    playing: true,
    tempo: null,
    sent: 0,
  });

  function close(c) {
    if (!c.input) return;
    c.input.onmidimessage = null;
    c.input.close?.().catch(() => {});
  }

  /** Stop reading. `why` is what the part says. */
  function stop(why = "Stopped.", error = false) {
    const c = now;
    if (!c) return;
    now = null;
    if (c.access) c.access.onstatechange = null;
    close(c);
    mark();
    tell(why, error);
    if (error) say(why, true);
  }

  // Another show has its own speed masters, which may follow MIDI for another reason.
  function watch(c, opened) {
    if (now === c && opened !== c.opened) stop("The show was changed, so the MIDI clock has stopped.", true);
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

  const median = (all) => {
    all.sort((a, b) => a - b);
    const half = all.length >> 1;
    return all.length % 2 ? all[half] : (all[half - 1] + all[half]) / 2;
  };

  /** How long a clock takes and when the latest one was, by the line through
   *  the times. Late ones are found by medians and left out, so that they do
   *  not show. The line through the others is the closest one to them. */
  function fit(times) {
    const slopes = [];
    for (let i = 0; i < times.length; i++)
      for (let j = i + 1; j < times.length; j++) slopes.push((times[j] - times[i]) / (j - i));
    const rough = median(slopes);
    const start = median(times.map((t, i) => t - i * rough));
    const off = times.map((t, i) => Math.abs(t - start - i * rough));
    // Some ms of jitter is usual.
    const most = Math.max(4, 4 * median([...off]));
    const kept = times.map((t, i) => [i, t]).filter(([i]) => off[i] <= most);
    const mean = (k) => kept.reduce((sum, point) => sum + point[k], 0) / kept.length;
    const [x, y] = [mean(0), mean(1)];
    let over = 0;
    let under = 0;
    for (const [i, t] of kept) {
      over += (i - x) * (t - y);
      under += (i - x) ** 2;
    }
    const each = over / under;
    return { each, latest: y + (times.length - 1 - x) * each };
  }

  async function send(c) {
    c.busy = true;
    if (performance.now() - Math.max(heard, c.looked) > STALE) await look(c);
    const r = c.read;
    // A stop, another input or no clock may have come meanwhile.
    if (now === c && r.playing && r.at !== null && r.times.length > CLOCKS) {
      const { each, latest } = fit(r.times);
      const tempo = 60000 / (CLOCKS * each);
      const ago = Math.max(0, Math.round((performance.now() - latest) * 1000));
      // Jitter can put a clock at either end a little outside.
      const fits = tempo >= 19.5 && tempo <= 303;
      const sent = Math.min(300, Math.max(20, tempo));
      r.tempo = fits ? sent : tempo;
      if (!fits) tell("Lumora takes a clock of 20 to 300 BPM.", true);
      // Older than a second is of no use.
      else if (ago <= 1e6) {
        let failed = null;
        try {
          const response = await fetch("sync", {
            method: "POST",
            body: JSON.stringify({ source: "midi", tempo: Math.round(sent * 100) / 100, beat: r.at / CLOCKS, within: r.within, ago_us: ago, opened: c.opened }),
            signal: AbortSignal.timeout(2000),
          });
          failed = response.ok ? (await response.json()).error : `Lumora answered ${response.status}`;
        } catch {
          failed = "Lumora is not answering";
        }
        // Lumora refused it, as this page did not know of the other show yet.
        if (failed === "another show is open") watch(c, null);
        else if (now === c) tell(failed ? `Not sent: ${failed}. Still trying.` : "", Boolean(failed));
      }
    }
    c.busy = false;
  }

  function hear(c, event) {
    if (now !== c) return;
    watch(c, state.opened);
    if (now !== c) return;
    const r = c.read;
    const [kind, low, high] = event.data;
    // Start, continue and song position say where the next clock is.
    if (kind === 0xfa || kind === 0xfb || kind === 0xf2) {
      if (kind === 0xfa) r.next = 0;
      // A song position counts in sixteenths, of six clocks each.
      if (kind === 0xf2) r.next = 6 * (low + 128 * high);
      // Continue alone does not tell where in the bar it was.
      if (kind !== 0xfb) r.within = 4;
      if (kind !== 0xf2) r.playing = true;
      r.at = null;
      r.sent = 0;
    } else if (kind === 0xfc) {
      r.playing = false;
      r.at = null;
      tell("");
    } else if (kind === 0xf8) {
      const time = event.timeStamp;
      const { times } = r;
      const n = times.length;
      // After a pause the old times say nothing.
      const pause = n > 1 ? Math.max(150, (4 * (times[n - 1] - times[0])) / (n - 1)) : 500;
      if (n && time - times[n - 1] > pause) times.length = 0;
      times.push(time);
      if (times.length > KEPT) times.shift();
      r.heard = performance.now();
      // While stopped, clocks only tell the tempo.
      if (!r.playing) return;
      r.at = r.next++;
      if (c.busy || r.heard - r.sent < EVERY || times.length <= CLOCKS) return;
      r.sent = r.heard;
      send(c);
    }
  }

  const inputs = () => [...(now?.access?.inputs.values() ?? [])].filter((i) => i.state !== "disconnected");

  /** Read the input with this id. */
  async function choose(id) {
    const c = now;
    const input = inputs().find((i) => i.id === id);
    if (!c || !input || input === c.input) return;
    close(c);
    c.input = input;
    c.read = fresh();
    last = id;
    tell("");
    mark();
    input.onmidimessage = (event) => { if (c.input === input) hear(c, event); };
    others?.postMessage("reading");
    try {
      await input.open?.();
    } catch (e) {
      if (now === c && c.input === input) stop(`The MIDI input could not be opened: ${e.message}`, true);
    }
  }

  function changed(c, port) {
    if (now !== c) return;
    if (c.input && port?.id === c.input.id && port.state === "disconnected")
      return stop(`The MIDI input ${c.input.name} was lost.`, true);
    if (!c.input && inputs().length === 1) choose(inputs()[0].id);
  }

  const REFUSED = "The browser did not allow MIDI. Allow it for this page in the browser's settings, then press again.";

  async function start() {
    if (now) return;
    if (!window.isSecureContext || !navigator.requestMIDIAccess) {
      tell(window.isSecureContext
        ? "This browser has no MIDI. Chrome has it."
        : "A browser gives MIDI only to a secure page. Open Lumora on this computer as http://127.0.0.1 or http://localhost, in Chrome.", true);
      return;
    }
    const c = { access: null, input: null, read: fresh(), opened: state.opened, looked: 0, busy: false };
    now = c;
    tell("Waiting for MIDI.");
    try {
      const access = await navigator.requestMIDIAccess();
      // It was stopped while the browser asked.
      if (now !== c) return;
      c.access = access;
      access.onstatechange = (event) => changed(c, event.port);
      tell("");
      const all = inputs();
      // With more than one, the person chooses.
      const one = all.length === 1 ? all[0] : all.find((i) => i.id === last);
      if (one) await choose(one.id);
    } catch (e) {
      if (now !== c) return;
      now = null;
      tell(["NotAllowedError", "SecurityError"].includes(e.name) ? REFUSED : `MIDI could not be used: ${e.message}`, true);
      say(self.note, true);
    }
  }

  // Two windows must not both send the clock. The one that began last goes on.
  others?.addEventListener("message", () => {
    if (now?.input) stop("Another window sends the MIDI clock now.");
  });
  addEventListener("pagehide", () => stop("Stopped, as the page was left."));
  $("clocking").addEventListener("click", () => stop());

  /** What the part says. */
  function words() {
    if (self.note || !now?.access) return self.note;
    if (!now.input) return inputs().length ? "Choose the input that has the clock." : "No MIDI input was found. Connect one.";
    const r = now.read;
    if (!r.playing) return "The clock was stopped. Start or continue there to go on.";
    if (!r.heard || performance.now() - r.heard > 1000) return `No clock is coming from ${now.input.name}.`;
    if (r.tempo === null) return "Listening to the clock.";
    return `${r.tempo.toFixed(1)} BPM from ${now.input.name}.`;
  }

  return Object.assign(self, {
    start,
    stop,
    choose,
    words,
    inputs,
    on: () => Boolean(now),
    chosen: () => now?.input?.id ?? "",
  });
})();
