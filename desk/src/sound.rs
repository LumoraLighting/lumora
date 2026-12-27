//! Sound inputs of this computer: which there are, opening those that are
//! wanted, and giving what they hear to who reads [`Samples`]. macOS and
//! Windows have it, through `cpal`. Elsewhere there is none.
//!
//! An input is wanted for the beat and by each LTC source of the timecode
//! tracks, and each device is opened only once. A name can end in `channel N`,
//! counted from 1, to take that one channel: `Interface channel 2`. Without it
//! the beat takes all channels mixed to one, and LTC takes channel 1. A device
//! whose own name ends so is found by that name.
//!
//! What touches `cpal` is behind [`Backend`], so that the rest works with a
//! made-up one.
//!
//! # A full buffer
//!
//! The callback of an input never waits, takes no lock and allocates nothing:
//! it writes into a buffer of fixed size, and what does not fit is dropped.
//! [`Block::first`] counts what was dropped too, so a gap shows it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::ltc::Decoder;
use crate::timecode::Timecode;

/// How often it looks for inputs.
pub const LOOK: Duration = Duration::from_secs(2);
/// The most samples that wait to be read: 2.7 seconds at 48 kHz.
pub const MAX_SAMPLES: usize = 1 << 17;
/// The most blocks that wait to be read, however short they are.
pub const MAX_BLOCKS: usize = 1024;
/// The most channels of an input that are used.
pub const MAX_CHANNELS: u16 = 64;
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

/// Samples of one channel, or of all mixed to one, as they were heard.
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
    /// The channels of each frame that are kept.
    channels: usize,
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
    fn new(stream: u64, rate: u32, channels: usize) -> Ring {
        Ring {
            stream,
            rate,
            channels,
            base: Instant::now(),
            samples: (0..MAX_SAMPLES * channels)
                .map(|_| AtomicU32::new(0))
                .collect(),
            heads: (0..MAX_BLOCKS).map(|_| Head::default()).collect(),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            taken: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
        }
    }

    /// The next block, its samples being all channels in turn.
    fn pop(&self) -> Option<Block> {
        let read = self.read.load(Ordering::Relaxed);
        if read == self.written.load(Ordering::Acquire) {
            return None;
        }
        let head = &self.heads[read % MAX_BLOCKS];
        let len = head.len.load(Ordering::Relaxed);
        let taken = self.taken.load(Ordering::Relaxed);
        let samples = (0..len)
            .flat_map(|i| {
                let at = taken.wrapping_add(i) % MAX_SAMPLES * self.channels;
                &self.samples[at..at + self.channels]
            })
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
            Data::F32(all) => self.put(all, at, finite),
            Data::I16(all) => self.put(all, at, |v| f64::from(v) / 32768.0),
            Data::U16(all) => self.put(all, at, |v| (f64::from(v) - 32768.0) / 32768.0),
            Data::I32(all) => self.put(all, at, |v| f64::from(v) / 2_147_483_648.0),
        }
    }

    fn put<T: Copy>(&mut self, all: &[T], at: Instant, level: impl Fn(T) -> f64) {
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
            let start = self.put.wrapping_add(i) % MAX_SAMPLES * ring.channels;
            let slots = &ring.samples[start..start + ring.channels];
            for (slot, &v) in slots.iter().zip(frame) {
                slot.store((level(v) as f32).to_bits(), Ordering::Relaxed);
            }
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

/// Who takes what of an open input: the beat if `ltc` is `None`, else the LTC
/// source with that name. Without a `channel`, all are mixed.
#[derive(Debug, Clone)]
struct Tap {
    ltc: Option<String>,
    channel: Option<u16>,
}

/// The buffers of the open inputs, and who takes what of each.
type Current = Arc<Mutex<Vec<(Arc<Ring>, Vec<Tap>)>>>;

/// The device and the channel that a name means, `listed` being the labels of
/// the devices: see the top of this file.
pub fn resolve<'a>(name: &'a str, listed: &[&str]) -> (&'a str, Option<u16>) {
    let parts = || {
        let (device, number) = name.rsplit_once(" channel ")?;
        let number = number.parse().ok()?;
        let fits = !device.is_empty() && (1..=MAX_CHANNELS).contains(&number);
        fits.then_some((device, Some(number)))
    };
    match listed.contains(&name) {
        true => (name, None),
        false => parts().unwrap_or((name, None)),
    }
}

/// Where what is heard is read.
pub struct Samples {
    current: Current,
    /// What was read and not yet given.
    waiting: VecDeque<(Option<String>, Block)>,
    /// The input that is read next.
    turn: usize,
}

impl Samples {
    fn new(current: Current) -> Samples {
        Samples {
            current,
            waiting: VecDeque::new(),
            turn: 0,
        }
    }

    /// The next block that waits, and whose it is: the beat's if `None`, else
    /// that of the LTC source with this name. Nothing wakes who reads, as the
    /// callback must not: ask again after a while. What was not read of an
    /// input is gone when it is closed.
    pub fn recv(&mut self) -> Option<(Option<String>, Block)> {
        if self.waiting.is_empty() {
            let current = lock(&self.current);
            let count = current.len();
            let mut empty = 0;
            while self.waiting.is_empty() && empty < count {
                self.turn %= count;
                let (ring, taps) = &current[self.turn];
                self.turn += 1;
                let Some(all) = ring.pop() else {
                    empty += 1;
                    continue;
                };
                empty = 0;
                for tap in taps {
                    let frames = all.samples.chunks_exact(ring.channels);
                    let samples = match tap.channel.map(usize::from) {
                        Some(n) if n > ring.channels => continue,
                        Some(n) => frames.map(|f| f[n - 1]).collect(),
                        None => frames
                            .map(|f| f.iter().map(|&v| f64::from(v)).sum::<f64>())
                            .map(|sum| (sum / ring.channels as f64) as f32)
                            .collect(),
                    };
                    let block = Block {
                        stream: all.stream,
                        rate: all.rate,
                        first: all.first,
                        at: all.at,
                        samples,
                    };
                    self.waiting.push_back((tap.ltc.clone(), block));
                }
            }
        }
        self.waiting.pop_front()
    }

    /// Like [`Samples::recv`], for one who knows whose it is.
    pub fn try_recv(&mut self) -> Option<Block> {
        self.recv().map(|(_, block)| block)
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
    /// How many channels it has, if it is open, else 0.
    pub channels: u16,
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
    /// How many inputs had this name. When that changes, this may be on
    /// another device than the label says.
    twins: usize,
    format: Format,
    ring: Arc<Ring>,
    /// It has not been seen running at a look after the one that opened it.
    young: bool,
    _connection: C,
}

/// How it has gone with opening one that is wanted.
#[derive(Debug, Clone, Default)]
struct Trouble {
    /// Why it is not open though it is there.
    failed: Option<String>,
    /// How many times in a row it stopped while young, and the looks that are
    /// still to pass before it is opened again.
    stops: u32,
    wait: u32,
}

/// The inputs, and those that are open.
pub struct Hub<B: Backend> {
    backend: B,
    /// The labels of those that there are.
    listed: Vec<String>,
    /// The name of the one for the beat, and those of the LTC sources.
    wanted: Option<String>,
    timecode: BTreeSet<String>,
    /// Both by label.
    open: BTreeMap<String, Open<B::Connection>>,
    trouble: BTreeMap<String, Trouble>,
    /// Why nothing could be listed.
    problem: Option<String>,
    /// The channels of those that were asked, see [`Hub::channels`].
    counted: BTreeMap<String, u16>,
    current: Current,
    streams: u64,
}

impl<B: Backend> Hub<B> {
    /// Nothing is looked at before [`Hub::scan`].
    pub fn new(backend: B) -> (Hub<B>, Samples) {
        let current = Current::default();
        let samples = Samples::new(current.clone());
        (Hub::with(backend, current), samples)
    }

    fn with(backend: B, current: Current) -> Hub<B> {
        Hub {
            backend,
            listed: Vec::new(),
            wanted: None,
            timecode: BTreeSet::new(),
            open: BTreeMap::new(),
            trouble: BTreeMap::new(),
            problem: None,
            counted: BTreeMap::new(),
            current,
            streams: 0,
        }
    }

    /// Which to open for the beat, by [`Input::label`], with a channel or
    /// without. It is done at the next scan.
    pub fn set_wanted(&mut self, wanted: Option<String>) {
        if self.wanted != wanted {
            self.trouble.clear();
        }
        self.wanted = wanted;
    }

    /// The same for the names of the LTC sources.
    pub fn set_timecode(&mut self, names: BTreeSet<String>) {
        self.timecode = names;
    }

    /// Why there are no inputs, such as that there is no sound.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Who takes what, by the label of the device.
    fn taps(&self) -> BTreeMap<String, Vec<Tap>> {
        let listed: Vec<&str> = self.listed.iter().map(String::as_str).collect();
        let mut all: BTreeMap<String, Vec<Tap>> = BTreeMap::new();
        let mut add = |name: &str, ltc: bool| {
            let (device, channel) = resolve(name, &listed);
            all.entry(device.to_string()).or_default().push(Tap {
                ltc: ltc.then(|| name.to_string()),
                channel: channel.or(ltc.then_some(1)),
            });
        };
        if let Some(name) = &self.wanted {
            add(name, false);
        }
        for name in &self.timecode {
            add(name, true);
        }
        all
    }

    /// Look for inputs, open the wanted ones that are there, and close those
    /// that are not wanted, are gone, have stopped or have changed their
    /// format. One that stops again and again right after it is opened is
    /// opened less often, down to once in [`MAX_WAIT`] looks more.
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
        let taps = self.taps();
        let there: Vec<(&String, usize, usize)> = taps
            .keys()
            .filter_map(|label| {
                let at = self.listed.iter().position(|l| l == label)?;
                let name = clean(&names[at]);
                let twins = names.iter().filter(|n| clean(n) == name).count();
                Some((label, at, twins))
            })
            .collect();
        let found = |label: &String| there.iter().find(|t| t.0 == label);
        self.trouble.retain(|label, _| found(label).is_some());
        // All are closed before another is opened.
        for (label, mut open) in std::mem::take(&mut self.open) {
            let failed = open.ring.failed.load(Ordering::SeqCst);
            let keep = found(&label).is_some_and(|&(_, at, twins)| {
                open.twins == twins
                    && !failed
                    // One that cannot be asked now is kept.
                    && self.backend.format(at).map_or(true, |f| f == open.format)
            });
            let trouble = self.trouble.entry(label.clone()).or_default();
            if keep {
                open.young = false;
                trouble.stops = 0;
                self.open.insert(label, open);
            } else if open.young && failed {
                // The first two times it is opened again at once.
                trouble.stops = trouble.stops.saturating_add(1);
                trouble.wait = (1 << trouble.stops.saturating_sub(2).min(4)) - 1;
            }
        }
        self.publish(&taps);
        for &(label, at, twins) in &there {
            if self.open.contains_key(label) {
                continue;
            }
            let trouble = self.trouble.entry(label.clone()).or_default();
            trouble.failed = None;
            if trouble.wait > 0 {
                trouble.wait -= 1;
                trouble.failed = Some("it stops as soon as it is opened".into());
                continue;
            }
            match self.open_at(at, twins) {
                Ok(open) => {
                    self.open.insert(label.clone(), open);
                }
                Err(e) => self.trouble.entry(label.clone()).or_default().failed = Some(e),
            }
        }
        self.publish(&taps);
    }

    /// Let [`Samples`] read what is open now.
    fn publish(&self, taps: &BTreeMap<String, Vec<Tap>>) {
        let all = self.open.iter().filter_map(|(label, open)| {
            let taps = taps.get(label)?;
            Some((open.ring.clone(), taps.clone()))
        });
        *lock(&self.current) = all.collect();
    }

    fn open_at(&mut self, at: usize, twins: usize) -> Result<Open<B::Connection>, String> {
        let format = self.backend.format(at)?;
        if format.rate == 0 || format.channels == 0 {
            return Err("it has no usable format".into());
        }
        self.streams += 1;
        let kept = format.channels.min(MAX_CHANNELS);
        let ring = Arc::new(Ring::new(self.streams, format.rate, kept.into()));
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
        Ok(Open {
            twins,
            format,
            ring,
            young: true,
            _connection: connection,
        })
    }

    /// How many channels each input that there is has, by label, where the
    /// system tells. None is opened for it, and each that is not open is asked
    /// only until it has told, so that one that runs is not disturbed. To be
    /// called after a [`Hub::scan`].
    pub fn channels(&mut self) -> BTreeMap<String, u16> {
        let listed = &self.listed;
        self.counted.retain(|label, _| listed.contains(label));
        for (at, label) in self.listed.iter().enumerate() {
            let channels = match self.open.get(label) {
                Some(open) => Some(open.format.channels),
                None if self.counted.contains_key(label) => None,
                None => self.backend.format(at).ok().map(|f| f.channels),
            };
            if let Some(channels) = channels.filter(|&n| n > 0) {
                self.counted
                    .insert(label.clone(), channels.min(MAX_CHANNELS));
            }
        }
        self.counted.clone()
    }

    /// The inputs that there are, and the wanted ones that are not there, by
    /// label. None when there is a [`Hub::problem`].
    pub fn inputs(&self) -> Vec<Input> {
        if self.problem.is_some() {
            return Vec::new();
        }
        let input = |label: &String| {
            let (state, channels) = match self.open.get(label) {
                Some(open) => (State::Open, open.format.channels),
                None => match self.trouble.get(label).and_then(|t| t.failed.clone()) {
                    Some(e) => (State::Failed(e), 0),
                    None => (State::Closed, 0),
                },
            };
            Input {
                label: label.clone(),
                state,
                channels,
            }
        };
        let mut all: Vec<Input> = self.listed.iter().map(input).collect();
        for wanted in self.taps().into_keys() {
            if !self.listed.contains(&wanted) {
                all.push(Input {
                    label: wanted,
                    state: State::Missing,
                    channels: 0,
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

/// What a [`Watcher`] is told.
enum Order {
    Beat(Option<String>),
    Timecode(BTreeSet<String>),
}

/// A thread that scans again and again, until this is dropped.
pub struct Watcher {
    view: Arc<Mutex<View>>,
    channels: Arc<Mutex<BTreeMap<String, u16>>>,
    orders: Option<Sender<Order>>,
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
        let samples = Samples::new(current.clone());
        let view: Arc<Mutex<View>> = Arc::default();
        let (order, orders) = mpsc::channel();
        let told = view.clone();
        let channels: Arc<Mutex<BTreeMap<String, u16>>> = Arc::default();
        let counted = channels.clone();
        let watch = move || {
            let mut hub: Option<Hub<B>> = None;
            let mut wanted = None;
            let mut timecode = BTreeSet::new();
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
                        hub.set_timecode(timecode.clone());
                        hub.scan();
                        *lock(&counted) = hub.channels();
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
                    Ok(order) => {
                        match order {
                            Order::Beat(new) => wanted = new,
                            Order::Timecode(new) => timecode = new,
                        }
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
            channels,
            orders: Some(order),
            thread: Some(thread),
        };
        Ok((watcher, samples))
    }

    /// See [`Hub::set_wanted`]. It is done at once.
    pub fn set_wanted(&self, wanted: Option<String>) {
        self.order(Order::Beat(wanted));
    }

    /// See [`Hub::set_timecode`]. It is done at once.
    pub fn set_timecode(&self, names: BTreeSet<String>) {
        self.order(Order::Timecode(names));
    }

    fn order(&self, order: Order) {
        if let Some(orders) = &self.orders {
            let _ = orders.send(order);
        }
    }

    /// See [`Hub::channels`], as at the last scan.
    pub fn channels(&self) -> BTreeMap<String, u16> {
        lock(&self.channels).clone()
    }

    /// The inputs as they were at the last scan.
    pub fn view(&self) -> View {
        lock(&self.view).clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // The thread ends when nothing can tell it anything.
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How many seconds of a signal without a frame are not LTC. A decoder needs
/// up to two to give its first.
const NOT_LTC_S: u64 = 3;

/// Reads the LTC of one source, for as long as its samples follow each other.
pub struct LtcReader {
    stream: u64,
    rate: u32,
    /// The sample that comes next, and the first one.
    next: u64,
    from: u64,
    decoder: Decoder,
    /// How many samples up to now are zeros, and are without a frame.
    zeros: u64,
    unread: u64,
}

impl LtcReader {
    /// For what goes on from `block`.
    pub fn new(block: &Block) -> LtcReader {
        LtcReader {
            stream: block.stream,
            rate: block.rate,
            next: block.first,
            from: block.first,
            decoder: Decoder::new(block.rate),
            zeros: 0,
            unread: 0,
        }
    }

    /// Whether `block` goes on where the last one ended.
    pub fn goes_on(&self, block: &Block) -> bool {
        (self.stream, self.rate, self.next) == (block.stream, block.rate, block.first)
    }

    /// Take in a block. Returns each position, and when it was heard, in
    /// microseconds from [`Block::at`], which can be before it. That is where
    /// the frame with these numbers began.
    pub fn hear(&mut self, block: &Block) -> Vec<(Timecode, i64)> {
        self.next += block.samples.len() as u64;
        for &v in &block.samples {
            self.zeros = if v == 0.0 { self.zeros + 1 } else { 0 };
        }
        self.unread += block.samples.len() as u64;
        let mut found = Vec::new();
        let (from, first, rate) = (self.from, block.first, f64::from(self.rate));
        let (next, unread) = (self.next, &mut self.unread);
        self.decoder.push(&block.samples, |position| {
            let end = from + position.end;
            *unread = next.saturating_sub(end);
            let (num, den) = position.time.rate().per_second();
            // Backwards, a frame ends where it began.
            let length = match position.backwards {
                true => 0.0,
                false => f64::from(den) / f64::from(num),
            };
            let after = (end as i64 - first as i64) as f64 / rate - length;
            found.push((position.time, (after * 1e6).round() as i64));
        });
        // Frames that stand still have no rate if it never ran, but are LTC.
        let good = self.from + self.decoder.good_until();
        self.unread = self.unread.min(self.next.saturating_sub(good));
        found
    }

    /// Whether only zeros have come for long.
    pub fn silent(&self) -> bool {
        self.zeros >= ZEROS_S * u64::from(self.rate)
    }

    /// Whether a signal has come for long with no LTC in it.
    pub fn not_ltc(&self) -> bool {
        let rate = u64::from(self.rate);
        self.unread >= NOT_LTC_S * rate && self.zeros < rate
    }
}

/// How many seconds of nothing but zeros are said to be a problem.
pub const ZEROS_S: u64 = 5;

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
