//! The MIDI clock of one input, as the tempo source `midi`. It does the sums of
//! `ui/midi.js`, with the times at which the messages came.
//!
//! [`Clock::hear`] takes each message about time, and [`Clock::take`] gives
//! where the source is, about four times a second, for
//! [`crate::runner::Runner::clock_sync`].

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::midi::Message;

/// From one [`Reading`] to the next.
const EVERY: Duration = Duration::from_millis(240);
/// Clocks in a beat.
const CLOCKS: usize = 24;
/// The times of the last two beats.
const KEPT: usize = 2 * CLOCKS + 1;

/// Where the clock is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Beats per minute, which can be more or less than a speed master takes.
    pub tempo: f64,
    /// The place in beats of the latest clock.
    pub beat: f64,
    /// 4 once the bar is known, else 1.
    pub within: u8,
    /// When the latest clock was, by the line through the times.
    pub at: Instant,
}

/// What came from the input.
pub struct Clock {
    /// The input that it is for.
    of: Option<String>,
    /// Of the last clocks.
    times: VecDeque<Instant>,
    /// The place of the next clock, in clocks.
    next: u64,
    /// The place of the latest one, or nothing before one that counts.
    at: Option<u64>,
    within: u8,
    playing: bool,
    /// When the last reading was made.
    made: Option<Instant>,
    /// The one that was not taken yet.
    ready: Option<Reading>,
}

impl Default for Clock {
    fn default() -> Clock {
        Clock {
            of: None,
            times: VecDeque::new(),
            next: 0,
            at: None,
            within: 1,
            playing: true,
            made: None,
            ready: None,
        }
    }
}

impl Clock {
    /// The input whose clock it is.
    pub fn input(&self) -> Option<&str> {
        self.of.as_deref()
    }

    /// Read the clock of this input. What came from another one is forgotten.
    pub fn follow(&mut self, input: Option<&str>) {
        if self.input() != input {
            *self = Clock {
                of: input.map(String::from),
                ..Clock::default()
            };
        }
    }

    /// Forget what came, as the input is gone.
    pub fn forget(&mut self) {
        let of = self.of.take();
        *self = Clock {
            of,
            ..Clock::default()
        };
    }

    /// Whether a reading waits.
    pub fn is_ready(&self) -> bool {
        self.ready.is_some()
    }

    /// The latest reading, once.
    pub fn take(&mut self) -> Option<Reading> {
        self.ready.take()
    }

    /// Take a message that came at `time`. One that is not about time is left.
    pub fn hear(&mut self, message: Message, time: Instant) {
        match message {
            // These say where the next clock is.
            Message::Start => {
                self.next = 0;
                self.within = 4;
                self.playing = true;
                self.moved();
            }
            // It does not tell where in the bar it was.
            Message::Continue => {
                self.playing = true;
                self.moved();
            }
            // In sixteenths, of six clocks each.
            Message::SongPosition(sixteenths) => {
                self.next = 6 * u64::from(sixteenths);
                self.within = 4;
                self.moved();
            }
            Message::Stop => {
                self.playing = false;
                self.at = None;
                self.ready = None;
            }
            Message::Clock => self.tick(time),
            _ => {}
        }
    }

    /// The place is another one now.
    fn moved(&mut self) {
        self.at = None;
        self.made = None;
        self.ready = None;
    }

    fn tick(&mut self, time: Instant) {
        // After a pause the old times say nothing.
        if let (Some(&first), Some(&last)) = (self.times.front(), self.times.back()) {
            let pause = match self.times.len() {
                1 => Duration::from_millis(500),
                n => (4 * last.saturating_duration_since(first) / (n - 1) as u32)
                    .max(Duration::from_millis(150)),
            };
            if time.saturating_duration_since(last) > pause {
                self.times.clear();
            }
        }
        self.times.push_back(time);
        if self.times.len() > KEPT {
            self.times.pop_front();
        }
        // While stopped, clocks only tell the tempo.
        if !self.playing {
            return;
        }
        let at = self.next;
        self.at = Some(at);
        self.next += 1;
        let lately = |made: Instant| time.saturating_duration_since(made) < EVERY;
        if self.made.is_some_and(lately) || self.times.len() <= CLOCKS {
            return;
        }
        let Some(&first) = self.times.front() else {
            return;
        };
        // In milliseconds from the first.
        let times: Vec<f64> = self
            .times
            .iter()
            .map(|t| t.saturating_duration_since(first).as_secs_f64() * 1000.0)
            .collect();
        let (each, latest) = fit(&times);
        // All at once, as when they were held up on the way.
        if each <= 0.0 {
            return;
        }
        self.made = Some(time);
        self.ready = Some(Reading {
            tempo: 60_000.0 / (CLOCKS as f64 * each),
            beat: at as f64 / CLOCKS as f64,
            within: self.within,
            at: first + Duration::from_secs_f64(latest.max(0.0) / 1000.0),
        });
    }
}

fn median(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    let half = all.len() / 2;
    match all.len() % 2 {
        1 => all[half],
        _ => (all[half - 1] + all[half]) / 2.0,
    }
}

/// How long a clock takes and when the latest one was, by the line through the
/// times. Late ones are found by medians and left out, so that they do not
/// show. The line through the others is the closest one to them.
fn fit(times: &[f64]) -> (f64, f64) {
    let mut slopes = Vec::new();
    for (i, early) in times.iter().enumerate() {
        for (apart, late) in times.iter().enumerate().skip(i + 1) {
            slopes.push((late - early) / (apart - i) as f64);
        }
    }
    let rough = median(slopes);
    let along = |(i, t): (usize, &f64)| t - i as f64 * rough;
    let start = median(times.iter().enumerate().map(along).collect());
    let off: Vec<f64> = times
        .iter()
        .enumerate()
        .map(|point| (along(point) - start).abs())
        .collect();
    // Some ms of jitter is usual.
    let most = (4.0 * median(off.clone())).max(4.0);
    let kept: Vec<(f64, f64)> = times
        .iter()
        .enumerate()
        .zip(&off)
        .filter(|(_, &off)| off <= most)
        .map(|((i, &t), _)| (i as f64, t))
        .collect();
    let count = kept.len() as f64;
    let x = kept.iter().map(|p| p.0).sum::<f64>() / count;
    let y = kept.iter().map(|p| p.1).sum::<f64>() / count;
    let over: f64 = kept.iter().map(|p| (p.0 - x) * (p.1 - y)).sum();
    let under: f64 = kept.iter().map(|p| (p.0 - x).powi(2)).sum();
    let each = over / under;
    (each, y + ((times.len() - 1) as f64 - x) * each)
}
