//! The timecode tracks: what the show says about each of them, and where each
//! one is while a source gives it positions.
//!
//! A source (MTC, LTC from a sound input, Art-Net) only has to say what it
//! read and when, with [`Running::feed`], or [`Runner::timecode_in`] on the
//! desk: the [`Source`] it is, a [`Timecode`] at its own rate, and the time in
//! microseconds on the runner's clock. Which tracks use it, locking and loss
//! are all here. [`Tracks::sources`] says which sources to open.
//!
//! [`Runner::timecode_in`]: crate::runner::Runner::timecode_in

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::timecode::{Rate, Timecode};

/// How many timecode tracks a show has. They are numbered from 1.
pub const MAX_TRACKS: u8 = 10;
/// The longest that a track can run on without timecode.
pub const MAX_RUN_ON: u32 = 3600;

/// After so long without a position that fits, timecode is lost.
const LOSS_US: i64 = 300_000;
/// How far a position can be from where it was expected and still fit.
const TOLERANCE_US: i64 = 100_000;
/// Positions in a row that fit, to lock.
const LOCK: u32 = 4;
/// Positions that fit each other, to take a jump as a seek.
const SEEK: u32 = 3;

/// Where a track gets its timecode from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Source {
    /// MIDI timecode from the MIDI input with this name.
    Mtc(String),
    /// LTC from the sound input with this name.
    Ltc(String),
    /// Art-Net timecode with no network card named, as older shows have it.
    /// Nothing listens for it.
    Artnet,
    /// Art-Net timecode from a network card, see [`crate::artnet_time`].
    #[serde(rename = "artnet_in")]
    ArtnetIn(ArtnetIn),
}

/// Which Art-Net timecode a track takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtnetIn {
    /// The IPv4 address of the network card to listen on.
    pub card: Ipv4Addr,
    pub stream: u8,
    /// Only from this address. Without one, from any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Ipv4Addr>,
}

/// `CARD [stream NUMBER] [from ADDRESS]`
fn artnet_in(words: &[&str]) -> Result<ArtnetIn, String> {
    let address = |text: &str| {
        let parsed = text.parse::<Ipv4Addr>();
        parsed.map_err(|_| format!("{text} is not an IPv4 address"))
    };
    let [card, rest @ ..] = words else {
        return Err(crate::actions::wrong_use("timecode"));
    };
    let mut rest = rest;
    let mut of = ArtnetIn {
        card: address(card)?,
        stream: 0,
        from: None,
    };
    if let ["stream", number, after @ ..] = rest {
        let stream = number.parse();
        of.stream = stream.map_err(|_| format!("a stream is 0 to 255, not {number}"))?;
        rest = after;
    }
    if let ["from", sender, after @ ..] = rest {
        of.from = Some(address(sender)?);
        rest = after;
    }
    match rest.is_empty() {
        true => Ok(of),
        false => Err(crate::actions::wrong_use("timecode")),
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Mtc(name) => write!(f, "mtc {name}"),
            Source::Ltc(name) => write!(f, "ltc {name}"),
            Source::Artnet => f.write_str("artnet"),
            Source::ArtnetIn(of) => {
                write!(f, "artnet {}", of.card)?;
                if of.stream != 0 {
                    write!(f, " stream {}", of.stream)?;
                }
                of.from.map_or(Ok(()), |from| write!(f, " from {from}"))
            }
        }
    }
}

/// What the show says about one track. Only what is set is written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Track {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// [`Rate::name`]. Without one, the rate is as received.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Added to the position of the source, as `[-]HH:MM:SS:FF`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<String>,
    /// Seconds to run on for when timecode is lost. Without them, stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_on: Option<u32>,
}

impl Track {
    pub fn rate(&self) -> Option<Rate> {
        self.rate.as_deref().and_then(Rate::named)
    }

    /// The offset in frames at `rate`.
    fn offset_frames(&self, rate: Rate) -> i64 {
        let Some(text) = &self.offset else { return 0 };
        let (sign, text) = match text.strip_prefix('-') {
            Some(rest) => (-1, rest),
            None => (1, text.as_str()),
        };
        let mut parts = text.split([':', ';']).map(|p| p.parse().unwrap_or(0));
        let [h, m, s, f]: [i64; 4] = std::array::from_fn(|_| parts.next().unwrap_or(0));
        let minutes = 60 * h + m;
        let mut frames = (minutes * 60 + s) * i64::from(rate.numbers()) + f;
        if rate.drops() {
            frames -= 2 * (minutes - minutes / 10);
        }
        sign * frames.max(0)
    }

    /// Refuse what cannot be, also in a show file.
    pub fn check(&self) -> Result<(), String> {
        if let Some(name) = &self.name {
            crate::editor::check_name(name)?;
        }
        match &self.source {
            Some(Source::Mtc(name)) => {
                crate::controls::check_midi(&BTreeSet::from([name.clone()]))?
            }
            Some(Source::Ltc(name)) => crate::show::check_sound_input(name)?,
            Some(Source::ArtnetIn(of)) => {
                let one =
                    |a: Ipv4Addr| !(a.is_unspecified() || a.is_multicast() || a.is_broadcast());
                if let Some(a) = [Some(of.card), of.from]
                    .into_iter()
                    .flatten()
                    .find(|&a| !one(a))
                {
                    return Err(format!("{a} is not the address of one computer or card"));
                }
            }
            _ => {}
        }
        if let Some(rate) = &self.rate {
            Rate::named(rate).ok_or_else(|| no_rate(rate))?;
        }
        if let Some(offset) = &self.offset {
            // As received, any number that some rate has.
            check_offset(self.rate().unwrap_or(Rate::Fps30), offset)?;
        }
        match self.run_on {
            Some(s) if !(1..=MAX_RUN_ON).contains(&s) => Err(format!(
                "a track runs on for 1 to {MAX_RUN_ON} seconds, not {s}"
            )),
            _ => Ok(()),
        }
    }
}

fn no_rate(text: &str) -> String {
    let rates = Rate::ALL.map(Rate::name).join(", ");
    format!("{text} is not a rate. The rates are {rates} and received")
}

/// The offset as it is kept, if it is one at this rate.
fn check_offset(rate: Rate, text: &str) -> Result<String, String> {
    let kept = text.replace(';', ":");
    let (sign, numbers) = match kept.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", kept.as_str()),
    };
    let mut at_rate = numbers.to_string();
    // Only a colon, so that other text is never cut in the middle.
    if rate.drops() && at_rate.len() == 11 && at_rate.as_bytes()[8] == b':' {
        at_rate.replace_range(8..9, ";");
    }
    Timecode::parse(rate, &at_rate)?;
    Ok(format!("{sign}{numbers}"))
}

/// What the show says about the tracks, for those that it says something about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tracks(BTreeMap<u8, Track>);

impl Tracks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Track `number`, which is as at the start if nothing is set.
    pub fn get(&self, number: u8) -> Track {
        self.0.get(&number).cloned().unwrap_or_default()
    }

    /// The sources that some track uses.
    pub fn sources(&self) -> BTreeSet<Source> {
        self.0.values().filter_map(|t| t.source.clone()).collect()
    }

    /// Whether some track has another source in `other`.
    pub fn sources_differ(&self, other: &Tracks) -> bool {
        (1..=MAX_TRACKS).any(|n| self.get(n).source != other.get(n).source)
    }

    pub fn check(&self) -> Result<(), String> {
        for (&number, track) in &self.0 {
            if !(1..=MAX_TRACKS).contains(&number) {
                return Err(no_track(&number.to_string()));
            }
            track.check().map_err(|e| format!("{number}: {e}"))?;
        }
        Ok(())
    }

    /// `timecode NUMBER` with these words after it. Returns what to answer.
    pub fn change(&mut self, which: &str, words: &[&str]) -> Result<String, String> {
        let number = which.parse().ok();
        let number = number.filter(|n| (1..=MAX_TRACKS).contains(n));
        let number: u8 = number.ok_or_else(|| no_track(which))?;
        let mut track = self.get(number);
        match words {
            ["name", name @ ..] => {
                track.name = (!name.is_empty()).then(|| name.join(" "));
            }
            ["source", "off"] => track.source = None,
            ["source", "artnet"] => track.source = Some(Source::Artnet),
            ["source", "artnet", rest @ ..] => {
                track.source = Some(Source::ArtnetIn(artnet_in(rest)?));
            }
            ["source", "mtc", name @ ..] if !name.is_empty() => {
                track.source = Some(Source::Mtc(name.join(" ")));
            }
            ["source", "ltc", name @ ..] if !name.is_empty() => {
                track.source = Some(Source::Ltc(name.join(" ")));
            }
            ["rate", "received"] => track.rate = None,
            ["rate", rate] => track.rate = Some(rate.to_string()),
            ["offset", "off"] => track.offset = None,
            ["offset", offset] => {
                let rate = track.rate().unwrap_or(Rate::Fps30);
                track.offset = Some(check_offset(rate, offset)?);
            }
            ["loss", "stop"] => track.run_on = None,
            ["loss", "run", seconds] => {
                let seconds = seconds.parse();
                let seconds = seconds.map_err(|_| "say a whole number of seconds")?;
                track.run_on = Some(seconds);
            }
            _ => return Err(crate::actions::wrong_use("timecode")),
        }
        track.check()?;
        let reply = format!("timecode track {}", line(number, &track, None));
        match track == Track::default() {
            true => self.0.remove(&number),
            false => self.0.insert(number, track),
        };
        Ok(reply)
    }

    /// The ten tracks, a line each.
    pub fn lines(&self, status: &[Status]) -> String {
        let all = (1..=MAX_TRACKS).map(|n| {
            let status = status.iter().find(|s| s.number == n);
            line(n, &self.get(n), status)
        });
        all.collect::<Vec<_>>().join("\n")
    }
}

fn no_track(which: &str) -> String {
    format!("there is no timecode track {which}. They are 1 to {MAX_TRACKS}")
}

fn line(number: u8, track: &Track, status: Option<&Status>) -> String {
    let name = track.name.as_ref().map(|n| format!(" {n}"));
    let source = track.source.as_ref().map(Source::to_string);
    let loss = match track.run_on {
        Some(s) => format!("run on for {s} s"),
        None => "stop".into(),
    };
    let mut line = format!(
        "{number}{}: source {}, rate {}, offset {}, when lost {loss}",
        name.unwrap_or_default(),
        source.as_deref().unwrap_or("off"),
        track.rate.as_deref().unwrap_or("as received"),
        track.offset.as_deref().unwrap_or("off"),
    );
    if let Some(status) = status {
        line += &format!(". {}", status.state.name());
        if let Some(at) = status.position {
            line += &format!(" at {at}");
        }
        if let Some(rate) = status.wrong_rate {
            line += &format!(". The source is at {}, which is not followed", rate.name());
        }
    }
    line
}

/// How a track is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No source, or not locked to it yet.
    None,
    /// Following the source.
    Locked,
    /// Timecode is lost and the track goes on by itself.
    RunningOn,
    /// The source stands still at one position.
    Stopped,
    /// Timecode is lost and the track is held.
    Lost,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::None => "none",
            State::Locked => "locked",
            State::RunningOn => "running on",
            State::Stopped => "stopped",
            State::Lost => "lost",
        }
    }
}

/// Where a track is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub number: u8,
    pub state: State,
    /// With the offset. Nothing until it has locked.
    pub position: Option<Timecode>,
    /// The rate of a source that is not followed, as the track has another.
    pub wrong_rate: Option<Rate>,
    /// Which way the position moves by itself now: 1, -1, or 0 if it stands.
    pub speed: i8,
}

/// The length of a day of timecode at this rate.
fn day_us(rate: Rate) -> i64 {
    let (num, den) = rate.per_second();
    i64::from(rate.day()) * i64::from(den) * 1_000_000 / i64::from(num)
}

/// The shortest way from `from` to `to`, around midnight if that is it.
fn way(from: i64, to: i64, day: i64) -> i64 {
    (to - from + day / 2).rem_euclid(day) - day / 2
}

/// Positions that fit each other.
#[derive(Debug, Clone, Copy)]
struct Run {
    /// The smoothed position at `at`.
    pos: i64,
    at: i64,
    /// 1 forwards, -1 backwards, 0 standing still, `None` not known yet.
    dir: Option<i64>,
    count: u32,
    /// The position last read, and since when it has been that.
    read: (i64, i64),
    /// The first position, and its time.
    start: (i64, i64),
}

impl Run {
    fn new(pos: i64, at: i64) -> Run {
        Run {
            pos,
            at,
            dir: None,
            count: 1,
            read: (pos, at),
            start: (pos, at),
        }
    }

    fn speed(&self) -> i64 {
        self.dir.unwrap_or(0)
    }

    /// Take in a position, if it fits.
    fn take(&mut self, p: i64, t: i64, day: i64) -> bool {
        let dt = t - self.at;
        if dt < 0 {
            return false;
        }
        // A repeat after a gap has to fit like any other position.
        if p == self.read.0 && t - self.read.1 > TOLERANCE_US && dt <= LOSS_US / 2 {
            (self.dir, self.pos) = (Some(0), p);
        } else {
            let delta = way(self.pos, p, day);
            match self.dir {
                Some(0) | None => {
                    if delta != 0 {
                        let dir = delta.signum();
                        let allowed = match self.dir {
                            // It starts again from where it stood.
                            Some(_) => delta.abs(),
                            None => dt,
                        };
                        if (delta.abs() - allowed).abs() > TOLERANCE_US
                            || (self.dir == Some(0) && delta.abs() > TOLERANCE_US)
                        {
                            return false;
                        }
                        self.dir = Some(dir);
                        self.pos = p;
                    }
                }
                Some(dir) => {
                    let expected = self.pos + dir * dt;
                    let error = way(expected, p, day);
                    if error.abs() > TOLERANCE_US {
                        return false;
                    }
                    let weight = i64::from(self.count.min(7)) + 1;
                    self.pos = (expected + error / weight).rem_euclid(day);
                }
            }
        }
        if p != self.read.0 {
            self.read = (p, t);
        }
        self.at = t;
        self.count = self.count.saturating_add(1);
        true
    }

    /// Whether it has moved about as far as time has, and not at twice the
    /// speed or half of it. `frame` is the length of one.
    fn steady(&self, frame: i64, day: i64) -> bool {
        let elapsed = self.at - self.start.1;
        let moved = way(self.start.0, self.read.0, day) * self.speed();
        self.speed() == 0 || (moved - elapsed).abs() <= elapsed / 2 + frame / 2
    }
}

#[derive(Debug, Clone, Default)]
struct Follower {
    /// What the rest is for: the source and rate of the track.
    set: (Option<Source>, Option<Rate>),
    /// The loss setting, as it was when timecode was last there.
    run_on: Option<u32>,
    /// The rate of the positions.
    rate: Option<Rate>,
    run: Option<Run>,
    locked: bool,
    /// Positions that do not fit `run`, or are at another rate, which may be
    /// where the source is now.
    next: Option<(Rate, Run)>,
    /// The rate and time of the last position at a rate that is not followed.
    wrong: Option<(Rate, i64)>,
}

impl Follower {
    /// Forget all if the track has another source or rate now. The loss
    /// setting is taken only while timecode is not lost.
    fn follow(&mut self, track: &Track, t: i64) {
        let set = (track.source.clone(), track.rate());
        if self.set != set {
            *self = Follower {
                set,
                ..Follower::default()
            };
        }
        if self.run.is_none_or(|run| t - run.at <= LOSS_US) {
            self.run_on = track.run_on;
        }
    }

    /// Whether the run still says where the track is.
    fn alive(run: &Run, t: i64, run_on: Option<u32>) -> bool {
        let age = t - run.at;
        let on = run_on.map_or(0, |s| i64::from(s) * 1_000_000);
        age <= LOSS_US || (run.speed() != 0 && age <= on)
    }

    fn feed(&mut self, track: &Track, position: Timecode, t: i64) {
        let rate = position.rate();
        if track.rate().is_some_and(|set| set != rate) {
            self.wrong = Some((rate, t));
            return;
        }
        self.wrong = None;
        self.take(rate, position.micros(), t);
        // It is back, so the setting of now counts again.
        if self.run.is_some_and(|run| run.at == t) {
            self.run_on = track.run_on;
        }
    }

    fn take(&mut self, rate: Rate, p: i64, t: i64) {
        let day = day_us(rate);
        let (num, den) = rate.per_second();
        let frame = i64::from(den) * 1_000_000 / i64::from(num);
        if !self.locked {
            let same = self.rate == Some(rate);
            if let Some(run) = &mut self.run {
                if same && t - run.at <= LOSS_US && run.take(p, t, day) {
                    if run.count >= LOCK {
                        self.locked = run.steady(frame, day);
                        if !self.locked {
                            *run = Run::new(p, t);
                        }
                    }
                    return;
                }
            }
            (self.run, self.rate) = (Some(Run::new(p, t)), Some(rate));
            return;
        }
        let Some(run) = &mut self.run else { return };
        let same = self.rate == Some(rate);
        let alive = Follower::alive(run, t, self.run_on);
        if same && alive && run.take(p, t, day) {
            self.next = None;
            return;
        }
        // After a loss, or at another rate, it has to lock again.
        let needed = if same && alive { SEEK } else { LOCK };
        if let Some((of, next)) = &mut self.next {
            if *of == rate && t - next.at <= LOSS_US && next.take(p, t, day) {
                if next.count >= needed {
                    if next.steady(frame, day) {
                        (self.run, self.rate) = (Some(*next), Some(rate));
                    }
                    self.next = None;
                }
                return;
            }
        }
        self.next = Some((rate, Run::new(p, t)));
    }

    /// The source says that it went to `position`: stand there, without
    /// locking to it first.
    fn locate(&mut self, track: &Track, position: Timecode, t: i64) {
        let rate = position.rate();
        if track.rate().is_some_and(|set| set != rate) {
            self.wrong = Some((rate, t));
            return;
        }
        let mut run = Run::new(position.micros(), t);
        run.dir = Some(0);
        (self.run, self.rate, self.locked) = (Some(run), Some(rate), true);
        (self.next, self.wrong, self.run_on) = (None, None, track.run_on);
    }

    fn status(&self, number: u8, track: &Track, t: i64) -> Status {
        let wrong = self.wrong.filter(|&(_, at)| t - at <= LOSS_US);
        let mut status = Status {
            number,
            state: State::None,
            position: None,
            wrong_rate: wrong.map(|(rate, _)| rate),
            speed: 0,
        };
        let (Some(run), Some(rate), true) = (&self.run, self.rate, self.locked) else {
            return status;
        };
        let age = (t - run.at).max(0);
        let on = self.run_on.map_or(0, |s| i64::from(s) * 1_000_000);
        let (state, gone) = if age <= LOSS_US {
            match run.speed() {
                0 => (State::Stopped, 0),
                _ => (State::Locked, age),
            }
        } else if Follower::alive(run, t, self.run_on) {
            (State::RunningOn, age)
        } else {
            // Held where it got to: at the end of the run on, or else where
            // it was when the loss was seen.
            (State::Lost, on.max(LOSS_US))
        };
        let (num, den) = rate.per_second();
        let offset =
            i128::from(track.offset_frames(rate)) * i128::from(den) * 1_000_000 / i128::from(num);
        // A millisecond more, so that rounding does not show the frame before.
        let at = run.pos + run.speed() * gone + offset as i64 + 1000;
        status.state = state;
        if matches!(state, State::Locked | State::RunningOn) {
            status.speed = run.speed() as i8;
        }
        status.position = Some(Timecode::from_micros(rate, at.rem_euclid(day_us(rate))));
        status
    }
}

/// Where the tracks are now. It is not saved.
#[derive(Debug, Clone, Default)]
pub struct Running([Follower; MAX_TRACKS as usize]);

impl Running {
    /// `source` read `position` at `now_us`. Every track with that source
    /// takes it.
    pub fn feed(&mut self, tracks: &Tracks, source: &Source, position: Timecode, now_us: i64) {
        for (number, follower) in (1..).zip(&mut self.0) {
            let track = tracks.get(number);
            follower.follow(&track, now_us);
            if track.source.as_ref() == Some(source) {
                follower.feed(&track, position, now_us);
            }
        }
    }

    /// `source` went to `position` at `now_us`, such as by an MTC full frame.
    pub fn locate(&mut self, tracks: &Tracks, source: &Source, position: Timecode, now_us: i64) {
        for (number, follower) in (1..).zip(&mut self.0) {
            let track = tracks.get(number);
            follower.follow(&track, now_us);
            if track.source.as_ref() == Some(source) {
                follower.locate(&track, position, now_us);
            }
        }
    }

    /// The ten tracks at `now_us`.
    pub fn status(&mut self, tracks: &Tracks, now_us: i64) -> Vec<Status> {
        let all = (1..).zip(&mut self.0).map(|(number, follower)| {
            let track = tracks.get(number);
            follower.follow(&track, now_us);
            follower.status(number, &track, now_us)
        });
        all.collect()
    }
}
