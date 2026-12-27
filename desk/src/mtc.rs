//! MIDI timecode: quarter frame and full frame messages, read as positions.
//! Each open input has its own [`Decoder`], so that several can send at once.
//!
//! Eight quarter frames carry one [`Timecode`] and take two frames of time.
//! The timecode is that of the moment of piece 0, both forwards (0 to 7) and
//! backwards (7 to 0). So forwards the position is two frames further on a
//! quarter frame after piece 7, and backwards it is exact at piece 0. A
//! position comes only of eight pieces in a row.
//!
//! MTC has four rates: 24, 25, 29.97 drop frame and 30. Who runs at 23.976
//! sends 24, and at 29.97 without drop frame sends 30.
//!
//! A full frame is the one SysEx message that is taken: ten bytes, no more.

use std::time::{Duration, Instant};

use crate::timecode::{Rate, Timecode};

/// Quarter frames further apart than this do not belong together.
const GAP: Duration = Duration::from_millis(100);

/// What an input said about where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    pub position: Timecode,
    /// A full frame: it went here, and does not say that it runs.
    pub locate: bool,
}

/// What is known of the quarter frames of one input.
#[derive(Debug, Default)]
pub struct Decoder {
    /// The piece before, and when it came.
    last: Option<(u8, Instant)>,
    backwards: bool,
    /// Pieces in a row in one direction, at most 8.
    streak: u8,
    pieces: [u8; 8],
}

/// The timecode of the hour byte, which has the rate too, and the others.
fn timecode(hours: u8, minutes: u8, seconds: u8, frames: u8) -> Option<Timecode> {
    let rate = match hours >> 5 {
        0 => Rate::Fps24,
        1 => Rate::Fps25,
        2 => Rate::Fps29_97Drop,
        3 => Rate::Fps30,
        _ => return None,
    };
    Timecode::new(rate, hours & 0x1f, minutes, seconds, frames).ok()
}

impl Decoder {
    /// Take one whole message that came at `at`. Gives what it completes, and
    /// the time at which that was so. All other messages give nothing.
    pub fn hear(&mut self, bytes: &[u8], at: Instant) -> Option<(Heard, Instant)> {
        match *bytes {
            [0xf1, data] if data < 0x80 => self.quarter(data >> 4, data & 0x0f, at),
            [0xf0, 0x7f, device, 0x01, 0x01, h, m, s, f, 0xf7]
                if [device, h, m, s, f].iter().all(|&b| b < 0x80) =>
            {
                let position = timecode(h, m, s, f)?;
                // Quarter frames from before say nothing about what follows.
                *self = Decoder::default();
                let locate = true;
                Some((Heard { position, locate }, at))
            }
            _ => None,
        }
    }

    fn quarter(&mut self, piece: u8, value: u8, at: Instant) -> Option<(Heard, Instant)> {
        let last = self.last.replace((piece, at));
        let near = last.filter(|&(_, then)| at.saturating_duration_since(then) <= GAP);
        let step = near.map(|(before, _)| (piece + 8 - before) % 8);
        self.streak = match step {
            Some(step @ (1 | 7)) => {
                let backwards = step == 7;
                let same = self.streak < 2 || self.backwards == backwards;
                self.backwards = backwards;
                match same {
                    true => (self.streak + 1).min(8),
                    false => 2,
                }
            }
            _ => 1,
        };
        self.pieces[usize::from(piece)] = value;
        let end = if self.backwards { 0 } else { 7 };
        if self.streak < 8 || piece != end {
            return None;
        }
        let p = self.pieces;
        let two = |low: usize| p[low] | p[low + 1] << 4;
        let read = timecode(two(6), two(4), two(2), two(0))?;
        let (position, at) = if self.backwards {
            (read, at)
        } else {
            let (num, den) = read.rate().per_second();
            let quarter = u64::from(den) * 1_000_000 / (4 * u64::from(num));
            (read.offset(2), at + Duration::from_micros(quarter))
        };
        let locate = false;
        Some((Heard { position, locate }, at))
    }
}
