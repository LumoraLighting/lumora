//! The LTC decoder, on LTC made here.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::TAU;

use lumora_desk::ltc::{Decoder, Position};
use lumora_desk::timecode::{Rate, Timecode};

thread_local!(static ALLOCATIONS: Cell<usize> = const { Cell::new(0) });

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        System.dealloc(pointer, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const SAMPLE_RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
const RATES: [Rate; 6] = Rate::ALL;

/// The 80 bits of a frame, with user bits that are not all zero.
fn bits(time: Timecode) -> [bool; 80] {
    let [h, m, s, f] = time.parts();
    let mut out = [false; 80];
    let mut put = |at: usize, width: usize, value: u8| {
        for i in 0..width {
            out[at + i] = value >> i & 1 == 1;
        }
    };
    for (at, value, width) in [(0, f, 2), (16, s, 3), (32, m, 3), (48, h, 2)] {
        put(at, 4, value % 10);
        put(at + 8, width, value / 10);
        put(at + 4, 4, value.wrapping_mul(7) & 15);
    }
    put(10, 1, u8::from(time.rate().drops()));
    for (i, bit) in "0011111111111101".bytes().enumerate() {
        out[64 + i] = bit == b'1';
    }
    out
}

struct Signal {
    samples: Vec<f32>,
    /// Each frame, and the sample at which it ends.
    frames: Vec<(Timecode, f64)>,
}

/// `count` frames from `first` at `speed` times normal, each sample being the
/// mean of the square wave over its time. Some zero bits lead in and out.
fn signal(first: Timecode, count: usize, sample_rate: u32, speed: f64, level: f32) -> Signal {
    let (num, den) = first.rate().per_second();
    let bit = f64::from(sample_rate) * f64::from(den) / f64::from(num) / 80.0 / speed;
    let mut all = vec![false; 16];
    let mut frames = Vec::new();
    for i in 0..count {
        let time = first.offset(i as i64);
        all.extend(bits(time));
        frames.push((time, all.len() as f64 * bit));
    }
    all.extend([false; 3]);

    // Where the wave turns over.
    let mut turns = Vec::new();
    for (i, &one) in all.iter().enumerate() {
        turns.push(i as f64 * bit);
        if one {
            turns.push((i as f64 + 0.5) * bit);
        }
    }
    let length = (all.len() as f64 * bit) as usize;
    let mut samples = Vec::with_capacity(length);
    let (mut next, mut value) = (0, -1.0_f64);
    for n in 0..length {
        let (mut from, mut sum) = (n as f64, 0.0);
        while next < turns.len() && turns[next] < n as f64 + 1.0 {
            sum += value * (turns[next] - from);
            from = turns[next];
            value = -value;
            next += 1;
        }
        sum += value * (n as f64 + 1.0 - from);
        samples.push(sum as f32 * level);
    }
    Signal { samples, frames }
}

fn read(samples: &[f32], sample_rate: u32) -> Vec<Position> {
    let mut decoder = Decoder::new(sample_rate);
    let mut found = Vec::with_capacity(1000);
    decoder.push(samples, |p| found.push(p));
    found
}

/// A start shortly before a new second and a new minute.
fn start(rate: Rate) -> Timecode {
    let last = rate.numbers() as u8 - 1;
    Timecode::new(rate, 1, 0, 59, last).unwrap().offset(-5)
}

/// Every position is a frame that was there, where it ended.
fn check_right(found: &[Position], signal: &Signal, what: &str) {
    for p in found {
        let right = signal
            .frames
            .iter()
            .any(|&(time, end)| time.parts() == p.time.parts() && (p.end as f64 - end).abs() < 4.0);
        assert!(right, "{what}: wrong {} at {}", p.time, p.end);
    }
}

/// Every frame from the one after the new second, or from the second frame for
/// drop frame, which needs no new second.
fn check_all(found: &[Position], signal: &Signal, what: &str) {
    check_right(found, signal, what);
    let from = if signal.frames[0].0.rate().drops() {
        1
    } else {
        6
    };
    let got: Vec<_> = found.iter().map(|p| p.time.parts()).collect();
    let want: Vec<_> = signal.frames[from..].iter().map(|f| f.0.parts()).collect();
    assert_eq!(got, want, "{what}");
}

#[test]
fn every_rate_at_every_sample_rate() {
    for rate in RATES {
        for sample_rate in SAMPLE_RATES {
            for polarity in [0.5, -0.5] {
                let made = signal(start(rate), 30, sample_rate, 1.0, polarity);
                let found = read(&made.samples, sample_rate);
                let what = format!("{} at {sample_rate}", rate.name());
                check_all(&found, &made, &what);
                assert!(found.iter().all(|p| !p.backwards));
                assert!(found.iter().all(|p| p.time.rate() == rate), "{what}");
            }
        }
    }
}

#[test]
fn backwards_slow_and_fast() {
    for rate in RATES {
        for sample_rate in [44_100, 48_000, 192_000] {
            for speed in [0.1, 0.25, 0.8, 1.0, 1.7, 3.0, 4.0] {
                let what = format!("{} at {sample_rate} speed {speed}", rate.name());
                let mut made = signal(start(rate), 30, sample_rate, speed, 0.5);
                check_all(&read(&made.samples, sample_rate), &made, &what);

                made.samples.reverse();
                let length = made.samples.len() as f64;
                let bit = made.frames[0].1 / 96.0;
                made.frames.reverse();
                for frame in &mut made.frames {
                    frame.1 = length - (frame.1 - 80.0 * bit);
                }
                let found = read(&made.samples, sample_rate);
                check_right(&found, &made, &what);
                assert!(found.iter().all(|p| p.backwards), "{what}");
                // 30 frames, the new second is between the 6th and the 5th.
                let least = if rate.drops() { 29 } else { 6 };
                assert_eq!(found.len(), least, "{what} backwards");
            }
        }
    }
}

/// A repeatable noise, -1 to 1.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / 8_388_608.0 - 1.0
    }
}

#[test]
fn noise_hum_offset_low_and_clipped() {
    for rate in RATES {
        for sample_rate in [44_100, 96_000, 192_000] {
            let mut noise = Noise(1);
            let check = |what: &str, level: f32, change: &mut dyn FnMut(f64, f32) -> f32| {
                let mut made = signal(start(rate), 30, sample_rate, 1.0, level);
                for (n, x) in made.samples.iter_mut().enumerate() {
                    *x = change(n as f64 / f64::from(sample_rate), *x);
                }
                let what = format!("{what}, {} at {sample_rate}", rate.name());
                let found = read(&made.samples, sample_rate);
                check_all(&found, &made, &what);
                assert!(found.iter().all(|p| p.time.rate() == rate), "{what}");
            };
            check("noise", 0.5, &mut |_, x| x + 0.08 * noise.next());
            check("low noise", 0.01, &mut |_, x| x + 0.001 * noise.next());
            check("-40 dB", 0.01, &mut |_, x| x);
            check("full", 1.0, &mut |_, x| x);
            check("clipped", 4.0, &mut |_, x| x.clamp(-1.0, 1.0));
            check("offset", 0.2, &mut |_, x| x + 0.6);
            check("hum", 0.3, &mut |t, x| {
                x + 0.2 * (TAU * 50.0 * t).sin() as f32
            });
            check("mains", 0.3, &mut |t, x| {
                x + 0.2 * (TAU * 60.0 * t).sin() as f32
            });
        }
    }
}

#[test]
fn a_dropout_loses_frames_and_nothing_else() {
    for rate in [Rate::Fps25, Rate::Fps29_97Drop] {
        let mut made = signal(start(rate), 60, 48_000, 1.0, 0.5);
        let (from, to) = (made.frames[20].1 as usize, made.frames[24].1 as usize);
        made.samples[from + 300..to - 200].fill(0.0);
        let found = read(&made.samples, 48_000);
        check_right(&found, &made, "dropout");
        // The rate is remembered: only the hole and one frame more are lost.
        let after = found.iter().filter(|p| p.end as usize > from + 100).count();
        assert_eq!(after, 60 - 26, "{}", rate.name());
    }
}

#[test]
fn damage_never_gives_a_wrong_position() {
    let mut noise = Noise(7);
    for round in 0..300 {
        let rate = RATES[round % RATES.len()];
        let sample_rate = SAMPLE_RATES[round / 6 % SAMPLE_RATES.len()];
        let mut made = signal(start(rate), 40, sample_rate, 1.0, 0.3);
        let loud = (round % 10) as f32 * 0.05;
        for x in &mut made.samples {
            *x += loud * noise.next();
        }
        for _ in 0..round % 40 {
            let at = (noise.next().abs() * (made.samples.len() - 200) as f32) as usize;
            let long = 1 + (noise.next().abs() * 100.0) as usize;
            let value = noise.next() * 0.5;
            made.samples[at..at + long].fill(value);
        }
        check_right(&read(&made.samples, sample_rate), &made, "damage");
    }
}

#[test]
fn another_rate_after_a_break_is_not_taken_for_the_old_one() {
    let mut samples = signal(start(Rate::Fps30), 30, 48_000, 1.0, 0.5).samples;
    samples.extend(vec![0.0; 4800]);
    let offset = samples.len() as u64;
    samples.extend(signal(start(Rate::Fps25), 30, 48_000, 1.0, 0.5).samples);
    let found = read(&samples, 48_000);
    let later: Vec<_> = found.iter().filter(|p| p.end > offset).collect();
    assert_eq!(later.len(), 24);
    assert!(later.iter().all(|p| p.time.rate() == Rate::Fps25));
}

#[test]
fn silence_noise_and_music_give_nothing() {
    for sample_rate in SAMPLE_RATES {
        let seconds = sample_rate as usize * 5;
        let mut noise = Noise(3);
        assert_eq!(read(&vec![0.0; seconds], sample_rate), []);
        assert_eq!(read(&vec![0.7; seconds], sample_rate), []);
        for level in [0.001, 0.1, 1.0] {
            let white: Vec<f32> = (0..seconds).map(|_| level * noise.next()).collect();
            assert_eq!(read(&white, sample_rate), []);
        }
        // Chords, a beat and a hiss, and the same as square waves.
        let music: Vec<f32> = (0..seconds)
            .map(|n| {
                let t = n as f64 / f64::from(sample_rate);
                let chord: f64 = [110.0, 277.2, 329.6, 1318.5]
                    .iter()
                    .map(|f| (TAU * f * t).sin() * 0.15)
                    .sum();
                let kick = (TAU * 55.0 * t).sin() * (-(t * 2.0).fract() * 12.0).exp();
                (chord + kick * 0.4) as f32 + 0.02 * noise.next()
            })
            .collect();
        assert_eq!(read(&music, sample_rate), []);
        let square: Vec<f32> = music.iter().map(|x| x.signum() * 0.5).collect();
        assert_eq!(read(&square, sample_rate), []);
    }
}

#[test]
fn blocks_of_any_size_bad_samples_and_no_allocation() {
    let made = signal(start(Rate::Fps29_97Drop), 40, 48_000, 1.0, 0.5);
    let whole = read(&made.samples, 48_000);
    assert_eq!(whole.len(), 39);

    let mut decoder = Decoder::new(48_000);
    let mut found = Vec::with_capacity(100);
    let mut noise = Noise(5);
    let before = ALLOCATIONS.with(Cell::get);
    let mut rest = &made.samples[..];
    while !rest.is_empty() {
        let size = (noise.next().abs() * 700.0) as usize;
        let (block, left) = rest.split_at(size.min(rest.len()));
        decoder.push(block, |p| found.push(p));
        rest = left;
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
    assert_eq!(found, whole);

    let bad = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ];
    decoder.push(&bad.repeat(1000), |p| panic!("{p:?}"));
    // And it reads again afterwards.
    let mut again = 0;
    decoder.push(&made.samples, |_| again += 1);
    assert!(again >= 37, "{again}");
}

#[test]
fn dropped_and_inserted_samples_do_not_change_the_rate() {
    for rate in RATES {
        for sample_rate in [44_100, 48_000, 192_000] {
            let made = signal(start(rate), 300, sample_rate, 1.0, 0.5);
            let frame = (made.frames[1].1 - made.frames[0].1) as usize;
            for slip in [-40_isize, -5, -1, 1, 5, 40] {
                // Early, around the new second, and about each new run.
                for at in [1, 5, 7, 20, 128, 129, 131, 257] {
                    let mut samples = made.samples.clone();
                    let here = made.frames[at].1 as usize + frame / 2;
                    let count = slip.unsigned_abs();
                    if slip < 0 {
                        samples.drain(here..here + count);
                    } else {
                        let copy = vec![samples[here]; count];
                        samples.splice(here..here, copy);
                    }
                    let what = format!(
                        "{} at {sample_rate}, {slip} in frame {}",
                        rate.name(),
                        at + 1
                    );
                    let found = read(&samples, sample_rate);
                    for p in &found {
                        assert_eq!(p.time.rate(), rate, "{what}: {}", p.time);
                        assert!(
                            made.frames.iter().any(|f| f.0 == p.time),
                            "{what}: {}",
                            p.time
                        );
                    }
                    assert!(found.len() > 260, "{what}: {}", found.len());
                }
            }
        }
    }
}
