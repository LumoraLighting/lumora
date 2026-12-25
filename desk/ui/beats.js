"use strict";
// The tempo and beat of a sound, for "Beat of the sound". These are functions
// without any part of a browser: they are given samples and tell numbers.
//
// First, about 100 times a second, how much the sound rises in its low and in
// all its frequencies. Then, from the last 8 seconds of that, the tempo from 70
// to 180 BPM that fits best, and where its beats are. It finds beats, not bars.

globalThis.beats = (() => {
  const SLOW = 70; // BPM
  const FAST = 180;
  const KEPT = 8; // seconds that the tempo is found in
  const LEAST = 4; // seconds before anything is said
  const LOW = 150; // Hz, up to which the sound is low
  const QUIET = 0.002; // of full level, under which there is nothing to hear
  const RECENT = 10; // frames that a rise has to go beyond
  const SHARP = 0.2; // of the usual height, what the strongest rises must reach
  const SURE = 0.4; // how alike the rises must be from one beat to the next
  // Estimates in a row that must say the same. At 4 a second the first and the
  // last are 3 seconds apart, so that chance in one stretch does not do.
  const AGREE = 12;
  // Where an onset shows in the frames, before the time of the frame's end.
  const EARLY = 0.0065; // seconds

  /** Takes samples in pieces of any length, and gives a frame for each 10 ms of
   *  them: `low` and `all` are how much the sound rose, `level` is how loud it
   *  is, and `end` counts the samples up to the end of the frame. */
  function frames(sampleRate) {
    const hop = Math.round(sampleRate / 100);
    const k = 1 - Math.exp((-2 * Math.PI * LOW) / sampleRate);
    let [one, two] = [0, 0]; // the low pass
    let [low, all, count, end] = [0, 0, 0, 0];
    let before = null; // energies of the frame before
    const recent = [[], []]; // heights of the last frames, low and all
    return {
      rate: sampleRate / hop,
      push(samples) {
        const out = [];
        for (const v of samples) {
          one += k * (v - one);
          two += k * (one - two);
          low += two * two;
          all += v * v;
          end++;
          if (++count < hop) continue;
          const b = before ?? { low, all };
          // Over two frames, so that noise and a low tone waver less.
          const loud = [low + b.low, all + b.all].map((e) => Math.sqrt(e / (2 * hop)));
          const high = loud.map(Math.sqrt);
          // Over the highest of a while, so that a held tone, whose frames
          // waver in step with it, is no rise.
          const rise = high.map((h, i) => (recent[i].length ? Math.max(0, h - Math.max(...recent[i])) : 0));
          high.forEach((h, i) => {
            recent[i].push(h);
            if (recent[i].length > RECENT) recent[i].shift();
          });
          out.push({ low: rise[0], all: rise[1], level: loud[1], end });
          before = { low, all };
          low = all = count = 0;
        }
        return out;
      },
    };
  }

  /** The value between two places. */
  function between(values, at) {
    const i = Math.floor(at);
    const part = at - i;
    return values[i] * (1 - part) + (values[i + 1] ?? 0) * part;
  }

  /** How alike `env` is to itself so many frames later, from 1 down. */
  function alike(env, most) {
    const n = env.length;
    const mean = env.reduce((a, b) => a + b, 0) / n;
    const x = env.map((v) => v - mean);
    const r = new Float64Array(most + 2);
    for (let lag = 0; lag < r.length && lag < n; lag++) {
      let sum = 0;
      for (let i = lag; i < n; i++) sum += x[i] * x[i - lag];
      r[lag] = sum / (n - lag);
    }
    const whole = r[0] || 1;
    return r.map((v) => v / whole);
  }

  /** Takes frames, `rate` of them a second, and says what they sound like. */
  function tracker(rate) {
    const size = Math.round(KEPT * rate);
    let kept = [];
    let said = []; // the tempos of the last estimates
    let held = null; // the tempo that was last sure

    /** The tempo to about 1 BPM, and how sure it is. */
    function rough(env) {
      const r = alike(env, Math.min(env.length - 2, Math.ceil((4 * 60 * rate) / SLOW)));
      // Over one to four beats, as far as there is enough to compare with.
      const fits = (bpm) => {
        let [sum, count] = [0, 0];
        for (let beat = 1; beat <= 4; beat++) {
          const lag = (beat * 60 * rate) / bpm;
          if (lag > env.length * 0.6) break;
          sum += between(r, lag);
          count++;
        }
        return count ? sum / count : 0;
      };
      let best = null;
      for (let bpm = SLOW; bpm <= FAST; bpm += 0.5) {
        const fit = fits(bpm);
        // Of two that fit alike, the one nearer to what music mostly has, or to
        // what was heard before.
        let score = fit * Math.exp(-0.5 * Math.log2(bpm / 125) ** 2);
        if (held && Math.abs(bpm / held - 1) < 0.04) score *= 1.2;
        if (!best || score > best.score) best = { bpm, fit, score };
      }
      // Twice as fast, if the rises in between are about as strong.
      const twice = 2 * best.bpm;
      if (twice <= FAST && !(held && Math.abs(best.bpm / held - 1) < 0.04)) {
        const fit = fits(twice);
        if (fit > 0.7 * best.fit) best = { bpm: twice, fit };
      }
      return best;
    }

    /** The tempo near `bpm` and the place of the beat that meet the most rises.
     *  The place is in frames before the last one. */
    function fine(env, bpm) {
      const last = env.length - 1;
      let best = null;
      for (let step = -20; step <= 20; step++) {
        const tempo = bpm + step / 10;
        const beat = (60 * rate) / tempo;
        for (let back = 0; back < beat; back += 0.5) {
          let [sum, weights] = [0, 0];
          for (let at = last - back; at >= 0; at -= beat) {
            // The newest count the most, as the tempo may move.
            const weight = 0.4 + (0.6 * at) / last;
            sum += weight * between(env, at);
            weights += weight;
          }
          const score = sum / weights;
          if (!best || score > best.score) best = { tempo, back, score };
        }
      }
      return best;
    }

    return {
      add(frame) {
        kept.push(frame);
        if (kept.length > size) kept.shift();
      },
      /** `null` while it is not sure. Else `tempo` in BPM and `beat`, how many
       *  seconds before the end of the last frame a beat was. */
      estimate() {
        const n = kept.length;
        if (n < LEAST * rate) return null;
        const raw = kept.map((f) => f.low + f.all);
        const env = raw.map((_, i) => {
          const at = (j) => raw[i + j] ?? 0;
          return (at(-2) + 2 * at(-1) + 3 * at(0) + 2 * at(1) + at(2)) / 9;
        });
        const mean = (from, key) => from.reduce((sum, v) => sum + key(v), 0) / from.length;
        const near = Math.round(1.5 * rate);
        // What the strongest rises reach, of which there are a few in each beat.
        const strong = [...raw].sort((a, b) => b - a)[Math.floor(n / 100)];
        // Nothing, nothing that stands out, or much less than before: a quiet part.
        const quiet =
          strong < SHARP * mean(kept, (f) => Math.sqrt(f.level)) ||
          mean(kept.slice(-near), (f) => f.level) < QUIET ||
          mean(env.slice(-near), (v) => v) < 0.35 * mean(env, (v) => v);
        const found = quiet ? null : rough(env);
        if (!found || found.fit < SURE) {
          said = [];
          return null;
        }
        const { tempo, back } = fine(env, found.bpm);
        said.push(tempo);
        if (said.length > AGREE) said.shift();
        const middle = [...said].sort((a, b) => a - b)[said.length >> 1];
        if (said.length < AGREE || said.some((t) => Math.abs(t / middle - 1) > 0.025)) return null;
        held = tempo;
        const period = 60 / tempo;
        const beat = (((back / rate + EARLY) % period) + period) % period;
        return { tempo, beat };
      },
    };
  }

  /** What "Half" and "Double" make of an estimate: `factor` is 0.5, 1 or 2, and
   *  `beat` a time, here and in what comes back. At half the tempo every other
   *  beat counts, so the one that goes on from `last` is taken. */
  function scaled({ tempo, beat }, factor, last) {
    const to = tempo * factor;
    const period = 60 / to;
    if (factor < 1 && last !== null) {
      // The one of the two that is nearer to a whole number of beats from it.
      const off = (t) => Math.abs((t - last) / period - Math.round((t - last) / period));
      const other = beat - 60 / tempo;
      if (off(other) < off(beat)) beat = other;
    }
    return { tempo: to, beat };
  }

  return { frames, tracker, scaled };
})();
