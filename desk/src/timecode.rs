//! Timecode: hours, minutes, seconds and frames, at the frame rates of LTC,
//! MTC and Art-Net. Everything is whole numbers, so nothing drifts.
//!
//! A [`Timecode`] is one frame of a day, counted from `00:00:00:00`. A day is
//! 24 hours as the numbers count them, which is not always 24 hours of time:
//! at 23.976 and 29.97 it lasts 86 486.4 s, and at 29.97 drop frame
//! 86 399.9136 s.
//!
//! Midnight wraps: the frame after the last one of the day is `00:00:00:00`.
//! That is so for times and offsets too, so a negative offset from the start of
//! the day, or a time before it, lands at the end of the day.
//!
//! Drop frame leaves out the numbers, not the pictures: frames 00 and 01 of
//! each minute, except every tenth minute. Those numbers are refused.
//!
//! The text is `01:00:00:00`, or `01:00:00;00` for drop frame. It does not say
//! the rate, so a show file keeps [`Rate::name`] beside it. An offset is the
//! same text with `-` in front of it when it goes back.
//!
//! Times are in microseconds from `00:00:00:00`, as the runner counts.

const HOURS: u32 = 24;
const MICROS: i128 = 1_000_000;

/// How many frames go in a second, and how they are numbered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// 24000/1001 frames a second.
    Fps23_976,
    Fps24,
    Fps25,
    /// 30000/1001 frames a second, with all the numbers.
    Fps29_97,
    /// 30000/1001 frames a second, drop frame.
    Fps29_97Drop,
    Fps30,
}

impl Rate {
    pub const ALL: [Rate; 6] = [
        Rate::Fps23_976,
        Rate::Fps24,
        Rate::Fps25,
        Rate::Fps29_97,
        Rate::Fps29_97Drop,
        Rate::Fps30,
    ];

    /// `23.976`, `24`, `25`, `29.97`, `29.97df` or `30`.
    pub fn name(self) -> &'static str {
        match self {
            Rate::Fps23_976 => "23.976",
            Rate::Fps24 => "24",
            Rate::Fps25 => "25",
            Rate::Fps29_97 => "29.97",
            Rate::Fps29_97Drop => "29.97df",
            Rate::Fps30 => "30",
        }
    }

    /// The rate with this [`Rate::name`].
    pub fn named(name: &str) -> Option<Rate> {
        Rate::ALL.into_iter().find(|rate| rate.name() == name)
    }

    /// Frame numbers in a second, before any are dropped.
    pub fn numbers(self) -> u32 {
        match self {
            Rate::Fps23_976 | Rate::Fps24 => 24,
            Rate::Fps25 => 25,
            Rate::Fps29_97 | Rate::Fps29_97Drop | Rate::Fps30 => 30,
        }
    }

    /// Frames a second, as a fraction.
    pub fn per_second(self) -> (u32, u32) {
        match self {
            Rate::Fps23_976 => (24_000, 1001),
            Rate::Fps29_97 | Rate::Fps29_97Drop => (30_000, 1001),
            _ => (self.numbers(), 1),
        }
    }

    pub fn drops(self) -> bool {
        self == Rate::Fps29_97Drop
    }

    /// Frames from `00:00:00:00` to the next midnight.
    pub fn day(self) -> u32 {
        let all = HOURS * 3600 * self.numbers();
        if self.drops() {
            // Two numbers in 54 minutes of each hour.
            all - HOURS * 54 * 2
        } else {
            all
        }
    }

    fn separator(self) -> char {
        if self.drops() {
            ';'
        } else {
            ':'
        }
    }
}

/// One frame of a day at one rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timecode {
    rate: Rate,
    /// Less than `rate.day()`.
    frame: u32,
}

impl Timecode {
    /// The frame with these numbers, if there is one.
    pub fn new(
        rate: Rate,
        hours: u8,
        minutes: u8,
        seconds: u8,
        frames: u8,
    ) -> Result<Timecode, String> {
        let [h, m, s, f] = [hours, minutes, seconds, frames].map(u32::from);
        let refuse = |why: &str| {
            let sep = rate.separator();
            Err(format!(
                "no timecode {h:02}:{m:02}:{s:02}{sep}{f:02} at {}: {why}",
                rate.name()
            ))
        };
        if h >= HOURS {
            return refuse("hours end at 23");
        }
        if m >= 60 || s >= 60 {
            return refuse("minutes and seconds end at 59");
        }
        if f >= rate.numbers() {
            return refuse("there are not that many frames in a second");
        }
        let minute = 60 * h + m;
        let mut frame = (minute * 60 + s) * rate.numbers() + f;
        if rate.drops() {
            if s == 0 && f < 2 && m % 10 != 0 {
                return refuse("drop frame leaves this number out");
            }
            frame -= 2 * (minute - minute / 10);
        }
        Ok(Timecode { rate, frame })
    }

    /// Frame `frame` counted from `00:00:00:00`, around midnight as often as
    /// it takes, in either direction.
    pub fn from_frame(rate: Rate, frame: i64) -> Timecode {
        let frame = frame.rem_euclid(i64::from(rate.day())) as u32;
        Timecode { rate, frame }
    }

    /// The frame that is showing `micros` after `00:00:00:00`.
    pub fn from_micros(rate: Rate, micros: i64) -> Timecode {
        let (num, den) = rate.per_second();
        let frame = (i128::from(micros) * i128::from(num)).div_euclid(i128::from(den) * MICROS);
        Timecode::from_frame(rate, frame.rem_euclid(i128::from(rate.day())) as i64)
    }

    /// The first whole microsecond at which this frame is showing, so
    /// [`Timecode::from_micros`] gives the frame back.
    pub fn micros(self) -> i64 {
        let (num, den) = self.rate.per_second();
        let parts = i64::from(self.frame) * i64::from(den) * MICROS as i64;
        (parts + i64::from(num) - 1) / i64::from(num)
    }

    pub fn rate(self) -> Rate {
        self.rate
    }

    /// Counted from `00:00:00:00`, without the dropped numbers.
    pub fn frame(self) -> u32 {
        self.frame
    }

    /// Hours, minutes, seconds and frames.
    pub fn parts(self) -> [u8; 4] {
        let mut n = self.frame;
        if self.rate.drops() {
            // Ten minutes have 17 982 frames: 1800, then nine times 1798.
            let (tens, rest) = (n / 17_982, n % 17_982);
            n += 18 * tens;
            if rest >= 1800 {
                n += 2 * ((rest - 2) / 1798);
            }
        }
        let numbers = self.rate.numbers();
        let seconds = n / numbers;
        [seconds / 3600, seconds / 60 % 60, seconds % 60, n % numbers].map(|part| part as u8)
    }

    /// The frame `frames` later, or earlier when negative, around midnight.
    pub fn offset(self, frames: i64) -> Timecode {
        let day = i64::from(self.rate.day());
        Timecode::from_frame(self.rate, i64::from(self.frame) + frames % day)
    }

    /// Frames forward from `earlier` to here, over midnight if need be.
    /// Nothing when the rates differ.
    pub fn frames_since(self, earlier: Timecode) -> Option<u32> {
        let day = self.rate.day();
        (self.rate == earlier.rate).then(|| (self.frame + day - earlier.frame) % day)
    }

    /// Reads the text of [`Timecode`]'s `Display`: two digits each, and `;`
    /// before the frames for drop frame only.
    pub fn parse(rate: Rate, text: &str) -> Result<Timecode, String> {
        let sep = rate.separator();
        let wrong = || {
            format!(
                "{text:?} is not timecode at {}, which is HH:MM:SS{sep}FF",
                rate.name()
            )
        };
        let bytes = text.as_bytes();
        let shaped = bytes.len() == 11
            && bytes.iter().enumerate().all(|(i, &b)| match i {
                2 | 5 => b == b':',
                8 => b == sep as u8,
                _ => b.is_ascii_digit(),
            });
        if !shaped {
            return Err(wrong());
        }
        let two = |at: usize| (bytes[at] - b'0') * 10 + (bytes[at + 1] - b'0');
        Timecode::new(rate, two(0), two(3), two(6), two(9))
    }
}

impl std::fmt::Display for Timecode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [h, m, s, frames] = self.parts();
        let sep = self.rate.separator();
        write!(f, "{h:02}:{m:02}:{s:02}{sep}{frames:02}")
    }
}

/// The frames of an offset such as `00:00:10:00` or `-00:00:10:00`. The
/// numbers are those of a timecode, so the same ones are refused.
pub fn parse_offset(rate: Rate, text: &str) -> Result<i64, String> {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text),
    };
    Ok(sign * i64::from(Timecode::parse(rate, rest)?.frame))
}

/// The text of an offset. Whole days in it are left out.
pub fn offset_text(rate: Rate, frames: i64) -> String {
    let frames = frames % i64::from(rate.day());
    let sign = if frames < 0 { "-" } else { "" };
    format!("{sign}{}", Timecode::from_frame(rate, frames.abs()))
}
