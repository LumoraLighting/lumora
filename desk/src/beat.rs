//! The tempo and beat of a sound. It does the sums of `ui/beats.js`, with the
//! same constants and limits, so that both hear the same.
//!
//! [`Frames::push`] takes samples in pieces of any length and gives a
//! [`Frame`] for each 10 ms of them. [`Tracker::add`] takes the frames, and
//! [`Tracker::estimate`] says what the last 8 seconds of them sound like, about
//! four times a second in `ui/music.js`. No sound is kept.

use std::collections::VecDeque;
use std::f64::consts::PI;

const SLOW: f64 = 70.0; // BPM
const FAST: f64 = 180.0;
const KEPT: f64 = 8.0; // seconds that the tempo is found in
const LEAST: f64 = 4.0; // seconds before anything is said
const LOW: f64 = 150.0; // Hz, up to which the sound is low
const QUIET: f64 = 0.002; // of full level, under which there is nothing to hear
const RECENT: usize = 10; // frames that a rise has to go beyond
const SHARP: f64 = 0.2; // of the usual height, what the strongest rises must reach
const SURE: f64 = 0.4; // how alike the rises must be from one beat to the next
/// Estimates in a row that must say the same.
const AGREE: usize = 12;
/// Where an onset shows in the frames, before the time of the frame's end.
const EARLY: f64 = 0.0065; // seconds
/// The sample rates that give frames, and the frame rates that are tracked.
/// Others give nothing, so that memory stays bounded.
const SAMPLE_RATES: std::ops::RangeInclusive<u32> = 100..=1_000_000;
const FRAME_RATES: std::ops::RangeInclusive<f64> = 50.0..=200.0;

/// What 10 ms of the sound were like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// How much the low sound rose.
    pub low: f64,
    /// How much all of it rose.
    pub all: f64,
    /// How loud it is.
    pub level: f64,
    /// The samples up to the end of the frame.
    pub end: u64,
}

/// Makes frames of samples.
pub struct Frames {
    hop: u32,
    rate: f64,
    k: f64,
    /// The low pass.
    one: f64,
    two: f64,
    /// Energies of the frame so far.
    low: f64,
    all: f64,
    count: u32,
    end: u64,
    /// Energies of the frame before.
    before: Option<(f64, f64)>,
    /// Heights of the last frames, low and all.
    recent: [VecDeque<f64>; 2],
}

impl Frames {
    /// A sample rate below 100 Hz or above 1 MHz gives no frames.
    pub fn new(sample_rate: u32) -> Frames {
        let usable = SAMPLE_RATES.contains(&sample_rate);
        let sample_rate = f64::from(sample_rate);
        let hop = if usable {
            (sample_rate / 100.0).round()
        } else {
            0.0
        };
        Frames {
            hop: hop as u32,
            rate: if usable { sample_rate / hop } else { 0.0 },
            k: 1.0 - ((-2.0 * PI * LOW) / sample_rate).exp(),
            one: 0.0,
            two: 0.0,
            low: 0.0,
            all: 0.0,
            count: 0,
            end: 0,
            before: None,
            recent: Default::default(),
        }
    }

    /// Frames a second.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// The frames that are complete with these samples. A sample that is not a
    /// finite number counts as silence.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        if self.hop == 0 {
            return out;
        }
        for &v in samples {
            let v = if v.is_finite() { f64::from(v) } else { 0.0 };
            self.one += self.k * (v - self.one);
            self.two += self.k * (self.one - self.two);
            self.low += self.two * self.two;
            self.all += v * v;
            self.end += 1;
            self.count += 1;
            if self.count >= self.hop {
                out.push(self.frame());
            }
        }
        out
    }

    fn frame(&mut self) -> Frame {
        let (low, all) = (self.low, self.all);
        let before = self.before.unwrap_or((low, all));
        let span = f64::from(2 * self.hop);
        // Over two frames, so that noise and a low tone waver less.
        let loud = [low + before.0, all + before.1].map(|e| (e / span).sqrt());
        let mut rise = [0.0; 2];
        for i in 0..2 {
            let high = loud[i].sqrt();
            let recent = &mut self.recent[i];
            // Over the highest of a while, so that a held tone is no rise.
            if let Some(top) = recent.iter().copied().reduce(f64::max) {
                rise[i] = (high - top).max(0.0);
            }
            recent.push_back(high);
            if recent.len() > RECENT {
                recent.pop_front();
            }
        }
        self.before = Some((low, all));
        (self.low, self.all, self.count) = (0.0, 0.0, 0);
        Frame {
            low: rise[0],
            all: rise[1],
            level: loud[1],
            end: self.end,
        }
    }
}

/// A tempo and where its beats are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// Beats per minute.
    pub tempo: f64,
    /// Seconds before the end of the last frame at which a beat was. After
    /// [`scaled`], a time in the sense that it was given.
    pub beat: f64,
}

/// The value between two places.
fn between(values: &[f64], at: f64) -> f64 {
    let i = at.floor();
    let part = at - i;
    let i = i as usize;
    values[i] * (1.0 - part) + values.get(i + 1).copied().unwrap_or(0.0) * part
}

/// How alike `env` is to itself so many frames later, from 1 down.
fn alike(env: &[f64], most: usize) -> Vec<f64> {
    let n = env.len();
    let mean = env.iter().sum::<f64>() / n as f64;
    let x: Vec<f64> = env.iter().map(|v| v - mean).collect();
    let mut r = vec![0.0; most + 2];
    for (lag, r) in r.iter_mut().enumerate().take(n) {
        let sum: f64 = x[lag..].iter().zip(&x).map(|(a, b)| a * b).sum();
        *r = sum / (n - lag) as f64;
    }
    let whole = if r[0] == 0.0 { 1.0 } else { r[0] };
    r.iter().map(|v| v / whole).collect()
}

/// Takes frames and says what they sound like.
pub struct Tracker {
    rate: f64,
    size: usize,
    kept: VecDeque<Frame>,
    /// The tempos of the last estimates.
    said: VecDeque<f64>,
    /// The tempo that was last sure.
    held: Option<f64>,
}

impl Tracker {
    /// For `rate` frames a second, which is [`Frames::rate`].
    pub fn new(rate: f64) -> Tracker {
        Tracker {
            rate,
            size: if FRAME_RATES.contains(&rate) {
                (KEPT * rate).round() as usize
            } else {
                0
            },
            kept: VecDeque::new(),
            said: VecDeque::new(),
            held: None,
        }
    }

    pub fn add(&mut self, frame: Frame) {
        self.kept.push_back(frame);
        if self.kept.len() > self.size {
            self.kept.pop_front();
        }
    }

    /// Nothing while it is not sure.
    pub fn estimate(&mut self) -> Option<Estimate> {
        let n = self.kept.len();
        if self.size == 0 || (n as f64) < LEAST * self.rate {
            return None;
        }
        let raw: Vec<f64> = self.kept.iter().map(|f| f.low + f.all).collect();
        let env: Vec<f64> = (0..n)
            .map(|i| {
                let at = |j: isize| {
                    let j = i.checked_add_signed(j);
                    j.and_then(|j| raw.get(j)).copied().unwrap_or(0.0)
                };
                (at(-2) + 2.0 * at(-1) + 3.0 * at(0) + 2.0 * at(1) + at(2)) / 9.0
            })
            .collect();
        let near = (1.5 * self.rate).round() as usize;
        let late = n.saturating_sub(near);
        // What the strongest rises reach, of which there are a few in each beat.
        let mut sorted = raw.clone();
        sorted.sort_by(|a, b| b.total_cmp(a));
        let strong = sorted[n / 100];
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let usual = self.kept.iter().map(|f| f.level.sqrt()).sum::<f64>() / n as f64;
        let level = self.kept.iter().skip(late).map(|f| f.level).sum::<f64>() / (n - late) as f64;
        // Nothing, nothing that stands out, or much less than before: a quiet part.
        let quiet =
            strong < SHARP * usual || level < QUIET || mean(&env[late..]) < 0.35 * mean(&env);
        let found = if quiet { None } else { Some(self.rough(&env)) };
        let Some((bpm, _)) = found.filter(|&(_, fit)| fit >= SURE) else {
            self.said.clear();
            return None;
        };
        let (tempo, back) = self.fine(&env, bpm);
        self.said.push_back(tempo);
        if self.said.len() > AGREE {
            self.said.pop_front();
        }
        let mut order: Vec<f64> = self.said.iter().copied().collect();
        order.sort_by(f64::total_cmp);
        let middle = order[order.len() / 2];
        if order.len() < AGREE || order.iter().any(|t| (t / middle - 1.0).abs() > 0.025) {
            return None;
        }
        self.held = Some(tempo);
        let period = 60.0 / tempo;
        let beat = (((back / self.rate + EARLY) % period) + period) % period;
        Some(Estimate { tempo, beat })
    }

    /// The tempo to about 1 BPM, and how sure it is.
    fn rough(&self, env: &[f64]) -> (f64, f64) {
        let longest = ((4.0 * 60.0 * self.rate) / SLOW).ceil() as usize;
        let r = alike(env, longest.min(env.len() - 2));
        // Over one to four beats, as far as there is enough to compare with.
        let fits = |bpm: f64| {
            let (mut sum, mut count) = (0.0, 0);
            for beat in 1..=4 {
                let lag = (f64::from(beat) * 60.0 * self.rate) / bpm;
                if lag > env.len() as f64 * 0.6 {
                    break;
                }
                sum += between(&r, lag);
                count += 1;
            }
            if count > 0 {
                sum / f64::from(count)
            } else {
                0.0
            }
        };
        let held = |bpm: f64| self.held.is_some_and(|h| (bpm / h - 1.0).abs() < 0.04);
        let (mut bpm, mut fit, mut score) = (SLOW, 0.0, f64::NEG_INFINITY);
        for step in 0..=((FAST - SLOW) * 2.0) as u32 {
            let tempo = SLOW + f64::from(step) * 0.5;
            let how = fits(tempo);
            // Of two that fit alike, the one nearer to what music mostly has, or
            // to what was heard before.
            let mut worth = how * (-0.5 * (tempo / 125.0).log2().powi(2)).exp();
            if held(tempo) {
                worth *= 1.2;
            }
            if worth > score {
                (bpm, fit, score) = (tempo, how, worth);
            }
        }
        // Twice as fast, if the rises in between are about as strong.
        let twice = 2.0 * bpm;
        if twice <= FAST && !held(bpm) {
            let how = fits(twice);
            if how > 0.7 * fit {
                return (twice, how);
            }
        }
        (bpm, fit)
    }

    /// The tempo near `bpm` and the place of the beat that meet the most rises.
    /// The place is in frames before the last one.
    fn fine(&self, env: &[f64], bpm: f64) -> (f64, f64) {
        let last = (env.len() - 1) as f64;
        let (mut tempo, mut place, mut score) = (bpm, 0.0, f64::NEG_INFINITY);
        for step in -20..=20 {
            let near = bpm + f64::from(step) / 10.0;
            let beat = (60.0 * self.rate) / near;
            let mut back = 0.0;
            while back < beat {
                let (mut sum, mut weights) = (0.0, 0.0);
                let mut at = last - back;
                while at >= 0.0 {
                    // The newest count the most, as the tempo may move.
                    let weight = 0.4 + (0.6 * at) / last;
                    sum += weight * between(env, at);
                    weights += weight;
                    at -= beat;
                }
                if sum / weights > score {
                    (tempo, place, score) = (near, back, sum / weights);
                }
                back += 0.5;
            }
        }
        (tempo, place)
    }
}

/// What "Half" and "Double" make of an estimate: `factor` is 0.5, 1 or 2, and
/// `beat` a time, here and in what comes back. At half the tempo every other
/// beat counts, so the one that goes on from `last` is taken.
pub fn scaled(found: Estimate, factor: f64, last: Option<f64>) -> Estimate {
    let Estimate { tempo, mut beat } = found;
    let to = tempo * factor;
    let period = 60.0 / to;
    if let Some(last) = last.filter(|_| factor < 1.0) {
        // The one of the two that is nearer to a whole number of beats from it.
        let off = |t: f64| {
            let beats = (t - last) / period;
            (beats - beats.round()).abs()
        };
        let other = beat - 60.0 / tempo;
        if off(other) < off(beat) {
            beat = other;
        }
    }
    Estimate { tempo: to, beat }
}
