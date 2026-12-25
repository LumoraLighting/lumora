//! Sound inputs of this computer: which there are, opening the one that is
//! wanted, and giving what it hears to who reads [`Samples`]. The channels of
//! it are mixed to one. macOS and Windows have it, through `cpal`. Elsewhere
//! there is none.
//!
//! What touches `cpal` is behind [`Backend`], so that the rest works with a
//! made-up one.
//!
//! # A full buffer
//!
//! The callback of an input never waits, takes no lock and allocates nothing:
//! it writes into a buffer of fixed size, and what does not fit is dropped.
//! [`Block::first`] counts what was dropped too, so a gap shows it.

use std::collections::BTreeSet;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// How often it looks for inputs.
pub const LOOK: Duration = Duration::from_secs(2);
/// The most samples that wait to be read: 2.7 seconds at 48 kHz.
pub const MAX_SAMPLES: usize = 1 << 17;
/// The most blocks that wait to be read, however short they are.
pub const MAX_BLOCKS: usize = 1024;
/// The most inputs that are listed.
pub const MAX_INPUTS: usize = 64;
/// The most characters of the name of a device that are used.
pub const MAX_NAME: usize = 100;
/// The most looks that pass without opening one that keeps stopping.
pub const MAX_WAIT: u32 = 15;

/// What an input gives: the samples of its channels in turn.
#[derive(Debug, Clone, Copy)]
pub enum Data<'a> {
    F32(&'a [f32]),
    I16(&'a [i16]),
    U16(&'a [u16]),
    I32(&'a [i32]),
}

/// Samples of one channel, as they were heard.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Another number each time an input is opened: what came before does not
    /// go on in this.
    pub stream: u64,
    /// Samples a second.
    pub rate: u32,
    /// How many samples of this stream came before the first of these, those
    /// that were dropped too.
    pub first: u64,
    /// When the first of these was heard, as near as the system says.
    pub at: Instant,
    /// From -1 to 1, but a float input can go beyond. All are finite.
    pub samples: Vec<f32>,
}

#[derive(Default)]
struct Head {
    first: AtomicU64,
    /// Nanoseconds from [`Ring::base`], which can be negative.
    at: AtomicU64,
    len: AtomicUsize,
}

/// The buffer of one open input, with one that writes and one that reads. The
/// counts only go up, and wrap.
struct Ring {
    stream: u64,
    rate: u32,
    base: Instant,
    samples: Box<[AtomicU32]>,
    heads: Box<[Head]>,
    /// Blocks written, which the writer alone changes.
    written: AtomicUsize,
    /// Blocks and samples read, which the reader alone changes.
    read: AtomicUsize,
    taken: AtomicUsize,
    /// The stream says that it has stopped.
    failed: AtomicBool,
}

impl Ring {
    fn new(stream: u64, rate: u32) -> Ring {
        Ring {
            stream,
            rate,
            base: Instant::now(),
            samples: (0..MAX_SAMPLES).map(|_| AtomicU32::new(0)).collect(),
            heads: (0..MAX_BLOCKS).map(|_| Head::default()).collect(),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            taken: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
        }
    }

    fn pop(&self) -> Option<Block> {
        let read = self.read.load(Ordering::Relaxed);
        if read == self.written.load(Ordering::Acquire) {
            return None;
        }
        let head = &self.heads[read % MAX_BLOCKS];
        let len = head.len.load(Ordering::Relaxed);
        let taken = self.taken.load(Ordering::Relaxed);
        let samples = (0..len)
            .map(|i| &self.samples[taken.wrapping_add(i) % MAX_SAMPLES])
            .map(|sample| f32::from_bits(sample.load(Ordering::Relaxed)))
            .collect();
        let nanos = head.at.load(Ordering::Relaxed) as i64;
        let from_base = Duration::from_nanos(nanos.unsigned_abs());
        let block = Block {
            stream: self.stream,
            rate: self.rate,
            first: head.first.load(Ordering::Relaxed),
            at: match nanos < 0 {
                true => self.base - from_base,
                false => self.base + from_base,
            },
            samples,
        };
        self.taken.store(taken.wrapping_add(len), Ordering::Release);
        self.read.store(read.wrapping_add(1), Ordering::Release);
        Some(block)
    }
}

/// What the callback of an input writes with.
struct Writer {
    ring: Arc<Ring>,
    channels: usize,
    /// Samples written, and samples that came.
    put: usize,
    came: u64,
}

impl Writer {
    fn came(&mut self, data: Data<'_>, at: Instant) {
        // A sample that is not a finite number counts as silence.
        let finite = |v: f32| if v.is_finite() { f64::from(v) } else { 0.0 };
        match data {
            Data::F32(all) => self.mix(all, at, finite),
            Data::I16(all) => self.mix(all, at, |v| f64::from(v) / 32768.0),
            Data::U16(all) => self.mix(all, at, |v| (f64::from(v) - 32768.0) / 32768.0),
            Data::I32(all) => self.mix(all, at, |v| f64::from(v) / 2_147_483_648.0),
        }
    }

    fn mix<T: Copy>(&mut self, all: &[T], at: Instant, level: impl Fn(T) -> f64) {
        let frames = all.chunks_exact(self.channels);
        let count = frames.len();
        let first = self.came;
        self.came += count as u64;
        let ring = &*self.ring;
        let written = ring.written.load(Ordering::Relaxed);
        if written.wrapping_sub(ring.read.load(Ordering::Acquire)) >= MAX_BLOCKS {
            return;
        }
        let waiting = self.put.wrapping_sub(ring.taken.load(Ordering::Acquire));
        let fit = count.min(MAX_SAMPLES - waiting);
        if fit == 0 {
            return;
        }
        for (i, frame) in frames.take(fit).enumerate() {
            let sum: f64 = frame.iter().map(|&v| level(v)).sum();
            let mono = (sum / self.channels as f64) as f32;
            let slot = &ring.samples[self.put.wrapping_add(i) % MAX_SAMPLES];
            slot.store(mono.to_bits(), Ordering::Relaxed);
        }
        self.put = self.put.wrapping_add(fit);
        let nanos = match at.checked_duration_since(ring.base) {
            Some(after) => after.as_nanos() as i64,
            None => -(ring.base.duration_since(at).as_nanos() as i64),
        };
        let head = &ring.heads[written % MAX_BLOCKS];
        head.first.store(first, Ordering::Relaxed);
        head.at.store(nanos as u64, Ordering::Relaxed);
        head.len.store(fit, Ordering::Relaxed);
        ring.written
            .store(written.wrapping_add(1), Ordering::Release);
    }
}

/// The buffer of the input that was opened last.
type Current = Arc<Mutex<Option<Arc<Ring>>>>;

/// Where what is heard is read.
pub struct Samples {
    current: Current,
}

impl Samples {
    /// The next block that waits. Nothing wakes who reads, as the callback
    /// must not: ask again after a while. What was not read of an input is
    /// gone when another is opened.
    pub fn try_recv(&mut self) -> Option<Block> {
        let ring = lock(&self.current).clone();
        ring?.pop()
    }
}

/// What the samples of an input are like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Samples a second of each channel.
    pub rate: u32,
    pub channels: u16,
}

/// What is called with what an open input hears, and when the first of it was
/// heard. It never waits and allocates nothing.
pub type Came = Box<dyn FnMut(Data<'_>, Instant) + Send>;
/// What is called when an open input stops by itself.
pub type Failed = Box<dyn FnMut() + Send>;

/// The sound inputs of a system.
pub trait Backend {
    /// An open input, which is closed when this is dropped. It need not be
    /// [`Send`]: it stays on the thread that opened it.
    type Connection;

    /// The names of the inputs that there are now, which can be anything, or
    /// why there are none.
    fn list(&mut self) -> Result<Vec<String>, String>;

    /// What the input at `at` in what [`Backend::list`] gave last gives now.
    fn format(&mut self, at: usize) -> Result<Format, String>;

    /// Open the input at `at`, with what [`Backend::format`] said.
    fn open(
        &mut self,
        at: usize,
        format: Format,
        came: Came,
        failed: Failed,
    ) -> Result<Self::Connection, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not plugged in.
    Missing,
    /// There, and not wanted.
    Closed,
    Open,
    /// Wanted, but it could not be opened. It is tried again.
    Failed(String),
}

/// An input as it is told to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// What it is wanted by: the name, with a number if others have the same
    /// name. The system tells those apart only by their order.
    pub label: String,
    pub state: State,
}

/// The name without control characters and those that change the direction of
/// text, on one line and not too long.
fn clean(name: &str) -> String {
    let shown = name.chars().filter(|&c| {
        !matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    });
    let spaced: String = shown
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = words.chars().take(MAX_NAME).collect();
    match cut.trim_end() {
        "" => "Sound input".into(),
        name => name.into(),
    }
}

/// A label for each name, all different, and none `off`, which `sound input
/// off` takes for no input.
fn labels(names: &[String]) -> Vec<String> {
    let mut taken = BTreeSet::from(["off".to_string()]);
    names
        .iter()
        .map(|name| {
            let name = clean(name);
            let mut label = name.clone();
            let mut number = 1;
            while !taken.insert(label.clone()) {
                number += 1;
                label = format!("{name} ({number})");
            }
            label
        })
        .collect()
}

struct Open<C> {
    label: String,
    /// How many inputs had this name. When that changes, this may be on
    /// another device than the label says.
    twins: usize,
    format: Format,
    ring: Arc<Ring>,
    /// It has not been seen running at a look after the one that opened it.
    young: bool,
    _connection: C,
}

/// The inputs, and the one that is open.
pub struct Hub<B: Backend> {
    backend: B,
    /// The labels of those that there are.
    listed: Vec<String>,
    /// The label of the one to open.
    wanted: Option<String>,
    open: Option<Open<B::Connection>>,
    /// Why the wanted one is not open though it is there.
    failed: Option<String>,
    /// Why nothing could be listed.
    problem: Option<String>,
    current: Current,
    streams: u64,
    /// How many times in a row the wanted one stopped while young, and the
    /// looks that are still to pass before it is opened again.
    stops: u32,
    wait: u32,
}

impl<B: Backend> Hub<B> {
    /// Nothing is looked at before [`Hub::scan`].
    pub fn new(backend: B) -> (Hub<B>, Samples) {
        let current = Current::default();
        let samples = Samples {
            current: current.clone(),
        };
        (Hub::with(backend, current), samples)
    }

    fn with(backend: B, current: Current) -> Hub<B> {
        Hub {
            backend,
            listed: Vec::new(),
            wanted: None,
            open: None,
            failed: None,
            problem: None,
            current,
            streams: 0,
            stops: 0,
            wait: 0,
        }
    }

    /// Which to open, by [`Input::label`]. It is done at the next scan.
    pub fn set_wanted(&mut self, wanted: Option<String>) {
        if self.wanted != wanted {
            (self.stops, self.wait) = (0, 0);
        }
        self.wanted = wanted;
    }

    /// Why there are no inputs, such as that there is no sound.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Look for inputs, open the wanted one if it is there, and close one that
    /// is not wanted, is gone, has stopped or has changed its format. One
    /// that stops again and again right after it is opened is opened less
    /// often, down to once in [`MAX_WAIT`] looks more.
    pub fn scan(&mut self) {
        let names = match self.backend.list() {
            Ok(names) => {
                self.problem = None;
                names
            }
            Err(e) => {
                self.problem = Some(e);
                Vec::new()
            }
        };
        let names = &names[..names.len().min(MAX_INPUTS)];
        self.listed = labels(names);
        let wanted = self.wanted.as_ref();
        let at = wanted.and_then(|w| self.listed.iter().position(|l| l == w));
        let twins = at.map_or(0, |at| {
            let name = clean(&names[at]);
            names.iter().filter(|n| clean(n) == name).count()
        });
        let keep = match (&self.open, at) {
            (Some(open), Some(at)) => {
                Some(&open.label) == self.wanted.as_ref()
                    && open.twins == twins
                    && !open.ring.failed.load(Ordering::SeqCst)
                    // One that cannot be asked now is kept.
                    && self.backend.format(at).map_or(true, |f| f == open.format)
            }
            _ => false,
        };
        if keep {
            if let Some(open) = &mut self.open {
                open.young = false;
                self.stops = 0;
            }
            return;
        }
        let stopped = |o: &Open<_>| o.young && o.ring.failed.load(Ordering::SeqCst);
        if self.open.as_ref().is_some_and(stopped) {
            // The first two times it is opened again at once.
            self.stops = self.stops.saturating_add(1);
            self.wait = (1 << self.stops.saturating_sub(2).min(4)) - 1;
        }
        // Closed before another is opened.
        self.open = None;
        self.failed = None;
        let Some(at) = at else {
            (self.stops, self.wait) = (0, 0);
            return;
        };
        if self.wait > 0 {
            self.wait -= 1;
            self.failed = Some("it stops as soon as it is opened".into());
            return;
        }
        match self.open_at(at, twins) {
            Ok(open) => self.open = Some(open),
            Err(e) => self.failed = Some(e),
        }
    }

    fn open_at(&mut self, at: usize, twins: usize) -> Result<Open<B::Connection>, String> {
        let format = self.backend.format(at)?;
        if format.rate == 0 || format.channels == 0 {
            return Err("it has no usable format".into());
        }
        self.streams += 1;
        let ring = Arc::new(Ring::new(self.streams, format.rate));
        let mut writer = Writer {
            ring: ring.clone(),
            channels: format.channels.into(),
            put: 0,
            came: 0,
        };
        let came = Box::new(move |data: Data<'_>, at| writer.came(data, at));
        let stopped = ring.clone();
        let failed = Box::new(move || stopped.failed.store(true, Ordering::SeqCst));
        let connection = self.backend.open(at, format, came, failed)?;
        *lock(&self.current) = Some(ring.clone());
        Ok(Open {
            label: self.listed[at].clone(),
            twins,
            format,
            ring,
            young: true,
            _connection: connection,
        })
    }

    /// The inputs that there are, and the wanted one if it is not there, by
    /// label. None when there is a [`Hub::problem`].
    pub fn inputs(&self) -> Vec<Input> {
        if self.problem.is_some() {
            return Vec::new();
        }
        let state = |label: &String| {
            if self.open.as_ref().is_some_and(|o| o.label == *label) {
                return State::Open;
            }
            match &self.failed {
                Some(e) if Some(label) == self.wanted.as_ref() => State::Failed(e.clone()),
                _ => State::Closed,
            }
        };
        let mut all: Vec<Input> = self
            .listed
            .iter()
            .map(|label| Input {
                label: label.clone(),
                state: state(label),
            })
            .collect();
        if let Some(wanted) = &self.wanted {
            if !self.listed.contains(wanted) {
                all.push(Input {
                    label: wanted.clone(),
                    state: State::Missing,
                });
            }
        }
        all.sort_by(|a, b| a.label.cmp(&b.label));
        all
    }
}

/// What [`Watcher::view`] tells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub inputs: Vec<Input>,
    /// See [`Hub::problem`].
    pub problem: Option<String>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A thread that scans again and again, until this is dropped.
pub struct Watcher {
    view: Arc<Mutex<View>>,
    wanted: Option<Sender<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// It looks every `every`, which is [`LOOK`] but in tests. `backend` is
    /// made on the thread, which is the only one to use it.
    ///
    /// A panic of the system, which `cpal` has when a device goes away at the
    /// wrong moment, closes all. At the next look it goes on with a new
    /// backend.
    pub fn start<B: Backend>(
        every: Duration,
        mut backend: impl FnMut() -> B + Send + 'static,
    ) -> Result<(Watcher, Samples), String> {
        let current = Current::default();
        let samples = Samples {
            current: current.clone(),
        };
        let view: Arc<Mutex<View>> = Arc::default();
        let (order, orders) = mpsc::channel();
        let told = view.clone();
        let watch = move || {
            let mut hub: Option<Hub<B>> = None;
            let mut wanted = None;
            // Kept here, so that a new hub does not use a number again.
            let mut streams = 0;
            let mut due = Instant::now();
            loop {
                if Instant::now() >= due {
                    let looked = panic::catch_unwind(AssertUnwindSafe(|| {
                        let hub = hub.get_or_insert_with(|| {
                            let mut new = Hub::with(backend(), current.clone());
                            new.streams = streams;
                            new
                        });
                        hub.set_wanted(wanted.clone());
                        hub.scan();
                        View {
                            inputs: hub.inputs(),
                            problem: hub.problem().map(String::from),
                        }
                    }));
                    streams = hub.as_ref().map_or(streams, |hub| hub.streams);
                    let view = looked.unwrap_or_else(|_| {
                        // Closing can panic too.
                        let _ = panic::catch_unwind(AssertUnwindSafe(|| drop(hub.take())));
                        View {
                            inputs: Vec::new(),
                            problem: Some("sound failed, and is tried again".into()),
                        }
                    });
                    due = Instant::now() + every;
                    *lock(&told) = view;
                }
                match orders.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    Ok(new) => {
                        wanted = new;
                        due = Instant::now();
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        };
        let thread = std::thread::Builder::new().name("sound".into());
        let thread = thread.spawn(watch).map_err(|e| format!("sound: {e}"))?;
        let watcher = Watcher {
            view,
            wanted: Some(order),
            thread: Some(thread),
        };
        Ok((watcher, samples))
    }

    /// See [`Hub::set_wanted`]. It is done at once.
    pub fn set_wanted(&self, wanted: Option<String>) {
        if let Some(orders) = &self.wanted {
            let _ = orders.send(wanted);
        }
    }

    /// The inputs as they were at the last scan.
    pub fn view(&self) -> View {
        lock(&self.view).clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // The thread ends when nothing can tell it anything.
        self.wanted = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Which sound the level of is followed, as on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    All,
    Low,
    High,
}

/// The gain of a level when none is said, and the most, both in dB, as on the
/// page.
pub const GAIN: u8 = 12;
pub const MAX_GAIN: u8 = 40;
/// The samples that one level is of.
const LEVEL_SAMPLES: u32 = 512;
/// Milliseconds from one level to the next, so at most 30 a second.
const LEVEL_EVERY: u64 = 34;

/// The variable that the level of the sound goes to, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Follow {
    pub variable: u16,
    pub band: Band,
    /// In dB.
    pub gain: u8,
}

/// The filter of a `BiquadFilterNode` of Web Audio, with the Q of 1 that it
/// has when none is said, which for these two is in dB.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn new(band: Band, rate: u32) -> Option<Biquad> {
        let (frequency, low): (f64, bool) = match band {
            Band::All => return None,
            Band::Low => (200.0, true),
            Band::High => (2000.0, false),
        };
        let nyquist = f64::from(rate) / 2.0;
        let w = std::f64::consts::PI * (frequency / nyquist).min(1.0);
        let alpha = w.sin() / (2.0 * 10f64.powf(1.0 / 20.0));
        let cos = w.cos();
        let b = match low {
            // At the top or over it, all goes through or nothing does.
            true if frequency >= nyquist => return None,
            false if frequency >= nyquist => [0.0; 3],
            true => [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
            false => [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
        };
        let a0 = 1.0 + alpha;
        Some(Biquad {
            b: b.map(|b| b / a0),
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        })
    }

    fn step(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// Finds the level of a sound, as `desk/ui/music.js` does.
pub struct Follower {
    follow: Follow,
    stream: u64,
    rate: u32,
    /// The sample that comes next.
    next: u64,
    filter: Option<Biquad>,
    /// Of the squares of the samples of the level that is being found.
    sum: f64,
    count: u32,
    /// The highest level since one was given, in percent.
    top: f64,
    /// Samples since one was given.
    since: u64,
}

impl Follower {
    /// For what goes on from `block`.
    pub fn new(follow: Follow, block: &Block) -> Follower {
        Follower {
            follow,
            stream: block.stream,
            rate: block.rate,
            next: block.first,
            filter: Biquad::new(follow.band, block.rate),
            sum: 0.0,
            count: 0,
            top: 0.0,
            // The first is given at once.
            since: u64::from(block.rate),
        }
    }

    /// Whether `block` goes on where the last one ended, followed as `follow`.
    pub fn goes_on(&self, follow: Follow, block: &Block) -> bool {
        (self.follow, self.stream, self.rate, self.next)
            == (follow, block.stream, block.rate, block.first)
    }

    /// Take in a block. Returns the level for the variable, 65535 being
    /// 100 %, if it is time for one: the last one, if for more than one.
    pub fn hear(&mut self, block: &Block) -> Option<u16> {
        self.next += block.samples.len() as u64;
        let gain = 10f64.powf(f64::from(self.follow.gain) / 20.0);
        let mut given = None;
        for &v in &block.samples {
            let v = if v.is_finite() { f64::from(v) } else { 0.0 };
            let v = self.filter.as_mut().map_or(v, |f| f.step(v));
            self.sum += v * v;
            self.count += 1;
            self.since += 1;
            if self.count < LEVEL_SAMPLES {
                continue;
            }
            let rms = (self.sum / f64::from(self.count)).sqrt();
            (self.sum, self.count) = (0.0, 0);
            let level = ((rms * gain * 1000.0).round() / 10.0).min(100.0);
            self.top = self.top.max(level);
            if self.since * 1000 >= LEVEL_EVERY * u64::from(self.rate) {
                given = Some((self.top * 655.35).round() as u16);
                (self.top, self.since) = (0.0, 0);
            }
        }
        given
    }
}

pub use system::Computer;

#[cfg(any(target_os = "macos", windows))]
mod system {
    use std::time::{Duration, Instant};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{BufferSize, SampleFormat, SampleRate, SizedSample, StreamConfig};

    use super::{Backend, Came, Data, Failed, Format};

    /// The sound inputs of this computer.
    ///
    /// Without the permission to use the microphone, macOS may refuse to open
    /// an input, or give silence.
    #[derive(Default)]
    pub struct Computer {
        /// Those of the last list.
        devices: Vec<cpal::Device>,
    }

    impl Computer {
        fn device(&self, at: usize) -> Result<&cpal::Device, String> {
            self.devices.get(at).ok_or_else(|| "it is gone".into())
        }
    }

    impl Backend for Computer {
        type Connection = cpal::Stream;

        fn list(&mut self) -> Result<Vec<String>, String> {
            self.devices.clear();
            let devices = cpal::default_host()
                .input_devices()
                .map_err(|e| format!("sound cannot be used: {e}"))?;
            let mut names = Vec::new();
            for device in devices {
                // One that went away just now has no name.
                if let Ok(name) = device.name() {
                    names.push(name);
                    self.devices.push(device);
                }
            }
            Ok(names)
        }

        fn format(&mut self, at: usize) -> Result<Format, String> {
            let config = self
                .device(at)?
                .default_input_config()
                .map_err(|e| format!("it cannot be used: {e}"))?;
            Ok(Format {
                rate: config.sample_rate().0,
                channels: config.channels(),
            })
        }

        fn open(
            &mut self,
            at: usize,
            format: Format,
            came: Came,
            failed: Failed,
        ) -> Result<cpal::Stream, String> {
            let device = self.device(at)?;
            let sample = device
                .default_input_config()
                .map_err(|e| format!("it cannot be used: {e}"))?
                .sample_format();
            let config = StreamConfig {
                channels: format.channels,
                sample_rate: SampleRate(format.rate),
                buffer_size: BufferSize::Default,
            };
            let stream = match sample {
                SampleFormat::F32 => build::<f32>(device, &config, came, failed),
                SampleFormat::I16 => build::<i16>(device, &config, came, failed),
                SampleFormat::U16 => build::<u16>(device, &config, came, failed),
                SampleFormat::I32 => build::<i32>(device, &config, came, failed),
                other => return Err(format!("its samples are {other}, which is not read")),
            };
            // Dropping the stream closes it, also when it cannot be started.
            let stream = stream.map_err(|e| format!("it cannot be opened: {e}"))?;
            stream
                .play()
                .map_err(|e| format!("it cannot be started: {e}"))?;
            Ok(stream)
        }
    }

    /// The samples that are read.
    trait Sample: SizedSample + 'static {
        fn data(samples: &[Self]) -> Data<'_>;
    }

    macro_rules! sample {
        ($($type:ty => $data:ident),*) => {$(
            impl Sample for $type {
                fn data(samples: &[Self]) -> Data<'_> {
                    Data::$data(samples)
                }
            }
        )*};
    }

    sample!(f32 => F32, i16 => I16, u16 => U16, i32 => I32);

    fn build<T: Sample>(
        device: &cpal::Device,
        config: &StreamConfig,
        mut came: Came,
        mut failed: Failed,
    ) -> Result<cpal::Stream, cpal::BuildStreamError> {
        device.build_input_stream(
            config,
            move |samples: &[T], info: &cpal::InputCallbackInfo| {
                let time = info.timestamp();
                let late = time.callback.duration_since(&time.capture);
                let late = late.unwrap_or_default().min(Duration::from_secs(1));
                let now = Instant::now();
                came(T::data(samples), now.checked_sub(late).unwrap_or(now));
            },
            move |_| failed(),
            None,
        )
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use super::{Backend, Came, Failed, Format};

    const NONE: &str = "there is no sound input on this system: Lumora has it on macOS and Windows";

    /// This system has no sound inputs.
    #[derive(Default)]
    pub struct Computer;

    impl Backend for Computer {
        type Connection = ();

        fn list(&mut self) -> Result<Vec<String>, String> {
            Err(NONE.into())
        }

        fn format(&mut self, _: usize) -> Result<Format, String> {
            Err(NONE.into())
        }

        fn open(&mut self, _: usize, _: Format, _: Came, _: Failed) -> Result<(), String> {
            Err(NONE.into())
        }
    }
}
