"use strict";
// Writes vectors/beat.json: what desk/ui/beats.js hears in made-up sound, which
// desk/tests/beat.rs builds again from the same formula. Run it with
// `node tools/beat_vectors.js` after a change of beats.js.

const fs = require("fs");
const path = require("path");
require("../desk/ui/beats.js");

/** The samples, as whole numbers from -32768 to 32767. Keep it as in beat.rs:
 *  only whole numbers, so that both make the same. */
function sound(rate, kind, parts) {
  let seed = 2463534242;
  const random = () => {
    seed = (seed ^ (seed << 13)) >>> 0;
    seed = (seed ^ (seed >>> 17)) >>> 0;
    seed = (seed ^ (seed << 5)) >>> 0;
    return (seed % 32768) - 16384;
  };
  const out = [];
  const click = Math.trunc(rate / 10);
  const wave = Math.trunc(rate / 80); // a low tone of 80 Hz
  // A part is its tempo and seconds, and then by what it is divided, by what
  // every other click is, by what each click is, and by what the noise under it is.
  for (const [bpm, seconds, div = 1, weak = 1, soft = 1, bed = 256] of parts) {
    for (let i = 0; i < seconds * rate; i++) {
      const noise = random();
      let v = 0;
      if (kind === "noise") v = noise;
      if (kind !== "noise" && kind !== "silence") {
        // Samples since the last beat. The first is a quarter of a second in.
        const since = Math.trunc(((i * bpm + rate * 60 - Math.trunc(rate / 4) * bpm) % (rate * 60)) / bpm);
        const tone = Math.trunc((Math.abs((since % wave) * 4 - wave * 2) - wave) * 16384 / wave);
        let hit = since < click ? Math.trunc((tone + Math.trunc(noise / 2)) * (click - since) / click) : 0;
        hit = Math.trunc(hit / soft);
        const other = Math.trunc((i * bpm + rate * 60 - Math.trunc(rate / 4) * bpm) / (rate * 60)) % 2;
        if (!other) hit = Math.trunc(hit / weak);
        v = Math.trunc((hit + Math.trunc(noise / bed)) / div);
      }
      out.push(v);
    }
  }
  return out;
}

const CASES = [
  [44100, "beats", [[75, 14]]],
  [48000, "beats", [[96, 14]]],
  [44100, "beats", [[120, 14]]],
  [48000, "beats", [[140, 14]]],
  [44100, "beats", [[174, 14]]],
  [44100, "noise", [[0, 14]]],
  [48000, "silence", [[0, 14]]],
  [48000, "beats", [[100, 14], [132, 16]]],
  // Each of these is heard otherwise if a rule of beats.js is left out.
  [44100, "quiet", [[120, 14, 400]]], // too quiet to hear
  [44100, "quiet", [[120, 10], [120, 8, 200]]], // much quieter than before
  [44100, "quiet", [[120, 12, 1, 1, 6, 1]]], // nothing stands out of the noise
  [44100, "limit", [[68, 14]]],
  [44100, "limit", [[72, 14]]], // and not twice as fast
  [44100, "limit", [[178, 14]]], // twice as fast as what fits first
  [44100, "limit", [[184, 14]]],
];

const cases = CASES.map(([rate, kind, parts]) => {
  const whole = sound(rate, kind, parts);
  const frames = globalThis.beats.frames(rate);
  const tracker = globalThis.beats.tracker(frames.rate);
  const every = Math.round(frames.rate / 4);
  const estimates = [];
  frames.push(Float32Array.from(whole, (v) => v / 32768)).forEach((frame, i) => {
    tracker.add(frame);
    if ((i + 1) % every) return;
    const found = tracker.estimate();
    estimates.push(found && [found.tempo, found.beat]);
  });
  // The sum shows that the test made the same sound.
  const sum = whole.reduce((a, v, i) => a + v * ((i % 7) + 1), 0);
  return { rate, kind, parts, sum, estimates };
});

const scaled = [];
for (const factor of [0.5, 1, 2])
  for (const last of [null, 9.1, 9.6, 10.0])
    scaled.push([factor, last, globalThis.beats.scaled({ tempo: 120, beat: 10.1 }, factor, last)]);

const lines = (list) => list.map((v) => JSON.stringify(v)).join(",\n");
fs.writeFileSync(
  path.join(__dirname, "../vectors/beat.json"),
  `{"cases":[\n${lines(cases)}\n],\n"scaled":[\n${lines(scaled)}\n]}\n`,
);
