//! LTC: timecode as sound, the 80 bit frame of SMPTE 12M in biphase mark.
//!
//! A [`Decoder`] takes the samples of one channel in blocks of any size and
//! gives a [`Position`] for each whole frame it is sure of. It uses no memory
//! beyond itself, so it may run on an audio thread.
//!
//! The signal turns over at the start of every bit, and once more in the middle
//! of a one, so polarity does not matter. A frame ends in a sync word which
//! reads differently backwards, so the direction is known too.
//!
//! Better nothing than a wrong position, so a frame counts only when it follows
//! straight on from the one before it, by its numbers and by the samples. The
//! first frame after a break is therefore never given. A generator that stands
//! still sends the same frame again and again, which follows too.
//!
//! The rate: drop frame says so in a flag. Otherwise 24, 25 and 30 are told
//! apart by the last frame number before a new second, so nothing is given
//! until one second has turned over. It is remembered over a break of less than
//! a second if the frames are still as long, to within 3 %. The length of a
//! frame, measured over six or more, then tells 29.97 from 30, and 23.976 from
//! 24. Away from normal speed it cannot, and 30 or 24 is given; the numbers are
//! the same either way.

use crate::timecode::{Rate, Timecode};

/// The sync word, the bit that arrives first being the highest.
const SYNC: u16 = 0x3FFD;
/// The sync word as it arrives from a tape running backwards.
const BACK: u16 = SYNC.reverse_bits();

/// The smallest change of level taken for a turn of the signal.
const FLOOR: f32 = 0.004;

/// One frame that was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// The numbers in the frame.
    pub time: Timecode,
    /// The sample at which the last bit of the frame was complete, counted from
    /// the first one the decoder was ever given.
    pub end: u64,
    /// The frame was played backwards.
    pub backwards: bool,
}

/// The numbers of a frame, before the rate is known.
#[derive(Debug, Clone, Copy)]
struct Digits {
    hours: u8,
    minutes: u8,
    seconds: u8,
    frames: u8,
    drop: bool,
}

impl Digits {
    /// From the 64 bits before the sync word, bit 0 of the frame lowest.
    fn read(bits: u64) -> Option<Digits> {
        let field = |at: u32, width: u32| ((bits >> at) & ((1 << width) - 1)) as u8;
        let number = |units: u32, tens: u32, width: u32, limit: u8| {
            let unit = field(units, 4);
            let value = field(tens, width) * 10 + unit;
            (unit < 10 && value < limit).then_some(value)
        };
        let digits = Digits {
            frames: number(0, 8, 2, 30)?,
            seconds: number(16, 24, 3, 60)?,
            minutes: number(32, 40, 3, 60)?,
            hours: number(48, 56, 2, 24)?,
            drop: field(10, 1) == 1,
        };
        (!digits.drop || digits.frames >= digits.first()).then_some(digits)
    }

    /// The first frame number of this second.
    fn first(self) -> u8 {
        if self.drop && self.seconds == 0 && !self.minutes.is_multiple_of(10) {
            2
        } else {
            0
        }
    }

    fn second_of_day(self) -> u32 {
        (u32::from(self.hours) * 60 + u32::from(self.minutes)) * 60 + u32::from(self.seconds)
    }

    /// Whether `next` is the frame after this one. The inner value is the
    /// frames in a second, when the step into a new second shows it.
    fn followed_by(self, next: Digits) -> Option<Option<u8>> {
        if self.drop != next.drop {
            return None;
        }
        let (here, there) = (self.second_of_day(), next.second_of_day());
        if there == here {
            return (next.frames == self.frames + 1).then_some(None);
        }
        let count = self.frames + 1;
        let turned = there == (here + 1) % 86_400
            && next.frames == next.first()
            && matches!(count, 24 | 25 | 30)
            && (!self.drop || count == 30);
        turned.then_some(Some(count))
    }
}

/// The last valid frame.
#[derive(Debug, Clone, Copy)]
struct Last {
    digits: Digits,
    /// Where it ended, in samples.
    end: f64,
    /// How long it was, in samples.
    length: f64,
    backwards: bool,
}

/// Reads LTC from one channel.
#[derive(Debug, Clone)]
pub struct Decoder {
    sample_rate: f64,
    /// Samples taken so far.
    taken: u64,

    // The comparator.
    high: bool,
    previous: f32,
    /// The furthest the signal has gone since it last turned.
    peak: f32,
    /// The same for the half before.
    other: f32,
    /// How far it swings, fading while it does not turn.
    swing: f32,
    fade: f32,

    // The bit clock. Times are in samples.
    turned: f64,
    /// The length of a bit, or zero.
    bit: f64,
    /// The first half of a one, when waiting for the second.
    half: Option<f64>,
    /// The last 80 bits, the newest lowest.
    word: u128,
    bits: u32,

    // The frames.
    last: Option<Last>,
    /// Where the last frame ended that followed the one before it, or was the
    /// same again.
    good: f64,
    /// Frames in a second, once seen.
    count: Option<u8>,
    /// Where the run of following frames began, and how many came after.
    run: (f64, u32),
    /// Whether the frames are 1001/1000 long, as 29.97 and 23.976 are.
    slow: Option<bool>,
}

impl Decoder {
    /// For samples at `sample_rate` a second, 44 100 to 192 000.
    pub fn new(sample_rate: u32) -> Decoder {
        let sample_rate = f64::from(sample_rate.max(1));
        Decoder {
            sample_rate,
            taken: 0,
            high: false,
            previous: 0.0,
            peak: 0.0,
            other: 0.0,
            swing: 0.0,
            fade: (1.0 - 20.0 / sample_rate).max(0.0) as f32,
            turned: 0.0,
            bit: 0.0,
            half: None,
            word: 0,
            bits: 0,
            last: None,
            good: 0.0,
            count: None,
            run: (0.0, 0),
            slow: None,
        }
    }

    /// The sample at which the last frame ended that followed the one before
    /// it or was the same again, or 0. Such a frame is LTC even when nothing
    /// is given for it, as the rate is not known yet.
    pub fn good_until(&self) -> u64 {
        self.good.max(0.0).ceil() as u64
    }

    /// Takes the next samples, full scale being -1 to 1, and calls `found` for
    /// each frame that ends in them.
    pub fn push(&mut self, samples: &[f32], mut found: impl FnMut(Position)) {
        for &sample in samples {
            let x = if sample.is_finite() {
                sample.clamp(-2.0, 2.0)
            } else {
                0.0
            };
            // Which way is further from here.
            let sign = if self.high { 1.0 } else { -1.0 };
            let gap = (0.45 * self.swing).max(FLOOR);
            let back = sign * (self.peak - x);
            self.swing *= self.fade;
            if back > gap {
                // Where between the two samples the line was crossed.
                let before = sign * (self.peak - self.previous);
                let part = ((gap - before) / (back - before)).clamp(0.0, 1.0);
                let at = self.taken as f64 - 1.0 + f64::from(part);
                self.swing *= 0.9;
                self.other = self.peak;
                self.peak = x;
                self.high = !self.high;
                let interval = at - self.turned;
                self.turned = at;
                if let Some(position) = self.interval(interval, at) {
                    found(position);
                }
            } else if back < 0.0 {
                self.peak = x;
                // Only as it grows, so that an old swing can still fade.
                self.swing = self.swing.max((x - self.other).abs());
            }
            self.previous = x;
            self.taken += 1;
        }
    }

    /// The signal turned at `at`, `length` after it last did.
    fn interval(&mut self, length: f64, at: f64) -> Option<Position> {
        // A zero at a tenth of 24 frames a second is 5.2 ms.
        if length > self.sample_rate * 0.008 {
            self.bit = 0.0;
            self.lose();
        } else if length > 1.5 * self.bit {
            self.bit = length;
            self.lose();
        } else if length < 0.3 * self.bit {
            self.bit = 2.0 * length;
            self.lose();
        } else if length < 0.75 * self.bit {
            match self.half.take() {
                Some(first) => return self.take(true, first + length, at),
                None => self.half = Some(length),
            }
        } else if self.half.is_some() {
            self.bit = length;
            self.lose();
        } else {
            return self.take(false, length, at);
        }
        None
    }

    fn lose(&mut self) {
        self.half = None;
        self.bits = 0;
    }

    fn take(&mut self, one: bool, length: f64, at: f64) -> Option<Position> {
        self.bit += 0.25 * (length - self.bit);
        self.word = (self.word << 1) | u128::from(one);
        self.bits = (self.bits + 1).min(80);
        if self.bits < 80 {
            return None;
        }
        let (bits, backwards) = if self.word as u16 == SYNC {
            // Bit 0 arrived first, so it is the highest.
            (((self.word >> 16) as u64).reverse_bits(), false)
        } else if (self.word >> 64) as u16 == BACK {
            (self.word as u64, true)
        } else {
            return None;
        };
        self.bits = 0;
        self.frame(Digits::read(bits)?, at, backwards)
    }

    fn frame(&mut self, digits: Digits, end: f64, backwards: bool) -> Option<Position> {
        let length = 80.0 * self.bit;
        let last = self.last.replace(Last {
            digits,
            end,
            length,
            backwards,
        });
        let last = last?;
        let since = end - last.end;
        let step = (last.backwards == backwards && (since / length - 1.0).abs() < 0.1)
            .then(|| {
                let numbers = |d: Digits| (d.second_of_day(), d.frames, d.drop);
                if numbers(digits) == numbers(last.digits) {
                    Some(None)
                } else if backwards {
                    digits.followed_by(last.digits)
                } else {
                    last.digits.followed_by(digits)
                }
            })
            .flatten();
        let Some(turned) = step else {
            // A break. What was known holds only if little else has changed.
            if since > self.sample_rate + length || (length / last.length - 1.0).abs() > 0.03 {
                self.count = None;
                self.slow = None;
            }
            self.run = (end, 0);
            return None;
        };

        self.good = end;

        // Start measuring afresh when the speed moves, and now and then.
        let (start, frames) = self.run;
        let mean = (last.end - start) / f64::from(frames.max(1));
        let steady = (since - mean).abs() < 2.0 + 0.001 * mean;
        self.run = match frames {
            0 => (last.end, 1),
            1..=127 if steady => (start, frames + 1),
            _ if steady => (last.end, 1),
            // Not measured: a sample may have been lost or doubled in it.
            _ => (end, 0),
        };

        if turned.is_some() {
            if self.count != turned {
                self.slow = None;
            }
            self.count = turned;
        }
        if digits.drop {
            self.count = Some(30);
        }
        if self.count.is_some_and(|count| digits.frames >= count) {
            self.count = None;
            self.slow = None;
        }
        self.measure();

        let rate = self.rate(digits.drop)?;
        // `Digits::read` has refused all that `new` would, so this does not
        // fail, and so does not allocate its message.
        let time = Timecode::new(
            rate,
            digits.hours,
            digits.minutes,
            digits.seconds,
            digits.frames,
        )
        .ok()?;
        Some(Position {
            time,
            end: end.max(0.0).ceil() as u64,
            backwards,
        })
    }

    /// Tells the whole rates from those 1000/1001 of them, once the run is
    /// long enough that a sample or two cannot. Until then the last answer
    /// holds.
    fn measure(&mut self) {
        let (start, frames) = self.run;
        let (Some(count), Some(last)) = (self.count, self.last) else {
            return;
        };
        if frames >= 6 {
            let a_second = self.sample_rate * f64::from(frames) / (last.end - start);
            // 1000/1001 of the whole rate is 0.999.
            let part = a_second / f64::from(count);
            self.slow = Some(part > 0.9975 && part < 0.9995);
        }
    }

    fn rate(&self, drop: bool) -> Option<Rate> {
        if drop {
            return Some(Rate::Fps29_97Drop);
        }
        match (self.count?, self.slow) {
            (25, _) => Some(Rate::Fps25),
            (24, Some(true)) => Some(Rate::Fps23_976),
            (24, Some(false)) => Some(Rate::Fps24),
            (30, Some(true)) => Some(Rate::Fps29_97),
            (30, Some(false)) => Some(Rate::Fps30),
            _ => None,
        }
    }
}
