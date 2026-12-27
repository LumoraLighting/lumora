//! MIDI inputs of this computer: which there are, opening those that are
//! wanted, and giving what they send to a channel. Nothing is ever sent to
//! them. macOS and Windows have it, through `midir`. Elsewhere there is none.
//!
//! Timecode is read here, by the [`crate::mtc::Decoder`] of each input, so
//! that only positions are queued. They have places of their own, so that
//! however much comes, controls lose none of theirs.
//!
//! What touches `midir` is behind [`Backend`], so that the rest works with a
//! made-up one.
//!
//! # A full queue
//!
//! The callback of an input never waits: when the queue is full, what comes is
//! dropped. A release must not be, or a button would stay pressed. So a press
//! (a note on, or a control change to 64 or more) is taken only together with a
//! place for its release, kept until the release has been read. A press
//! without such a place is dropped, and then there is nothing to let go. When
//! an input is closed or gone, [`What::LetGo`] comes for what it still held.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{msc, mtc};

/// How often it looks for inputs.
pub const LOOK: Duration = Duration::from_secs(2);
/// The most messages that wait, besides the releases that have a place.
pub const MAX_QUEUE: usize = 1024;
/// The most presses with a release that has not been read.
pub const MAX_HELD: usize = 2048;
/// The most positions of timecode that wait, of all inputs.
pub const MAX_TIMES: usize = 512;
/// The most positions of timecode of one input that wait.
pub const MAX_TIMES_EACH: usize = 16;
/// The most inputs that are known, those that are missing too.
pub const MAX_INPUTS: usize = 64;
/// The most characters of the name of a device that are used.
pub const MAX_NAME: usize = 100;

/// A message that is taken. Channels are 1 to 16, as in
/// [`crate::controls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    NoteOn {
        channel: u8,
        note: u8,
        /// From 1: a note on with 0 is a note off.
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
    },
    ControlChange {
        channel: u8,
        number: u8,
        value: u8,
    },
    /// 24 to a quarter note.
    Clock,
    Start,
    Continue,
    Stop,
    /// In sixteenth notes from the start.
    SongPosition(u16),
}

impl Message {
    /// The input that it is for, as [`crate::controls::check_input`] takes it.
    /// Nothing for what is about time.
    pub fn input(&self) -> Option<String> {
        match *self {
            Message::NoteOn { channel, note, .. } | Message::NoteOff { channel, note } => {
                Some(format!("note:{channel}:{note}"))
            }
            Message::ControlChange {
                channel, number, ..
            } => Some(format!("cc:{channel}:{number}")),
            _ => None,
        }
    }

    /// Which note or control it is, from 0, and whether it presses it.
    fn key(&self) -> Option<(usize, bool)> {
        let (kind, channel, number, down) = match *self {
            Message::NoteOn { channel, note, .. } => (0, channel, note, true),
            Message::NoteOff { channel, note } => (0, channel, note, false),
            Message::ControlChange {
                channel,
                number,
                value,
            } => (1, channel, number, value >= 64),
            _ => return None,
        };
        let bit = (kind * 16 + usize::from(channel - 1)) * 128 + usize::from(number);
        Some((bit, down))
    }

    /// What lets go of the note or control with this [`Message::key`].
    fn release(bit: usize) -> Message {
        let channel = (bit / 128 % 16) as u8 + 1;
        let number = (bit % 128) as u8;
        match bit < 16 * 128 {
            true => Message::NoteOff {
                channel,
                note: number,
            },
            false => Message::ControlChange {
                channel,
                number,
                value: 0,
            },
        }
    }
}

/// The message in these bytes, which must be one whole message, or nothing
/// when it is not one that is taken.
pub fn read(bytes: &[u8]) -> Option<Message> {
    let (&status, data) = bytes.split_first()?;
    if data.iter().any(|&b| b >= 0x80) {
        return None;
    }
    let channel = (status & 0x0f) + 1;
    Some(match (status, data) {
        (0x80..=0x8f, &[note, _]) | (0x90..=0x9f, &[note, 0]) => Message::NoteOff { channel, note },
        (0x90..=0x9f, &[note, velocity]) => Message::NoteOn {
            channel,
            note,
            velocity,
        },
        (0xb0..=0xbf, &[number, value]) => Message::ControlChange {
            channel,
            number,
            value,
        },
        (0xf2, &[low, high]) => Message::SongPosition(u16::from(high) << 7 | u16::from(low)),
        (0xf8, []) => Message::Clock,
        (0xfa, []) => Message::Start,
        (0xfb, []) => Message::Continue,
        (0xfc, []) => Message::Stop,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// The input sent it.
    Sent(Message),
    /// The input was closed or is gone while it held this: let go of it if it
    /// is a button. It is not a move of a fader, which stays where it is.
    LetGo(Message),
    /// The input sent timecode.
    Timecode(mtc::Heard),
    /// A lighting MIDI Show Control command.
    ShowControl(msc::Heard),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The [`Input::label`] of the input.
    pub input: Arc<str>,
    /// When it came.
    pub at: Instant,
    pub what: What,
}

/// How full the queue is.
#[derive(Default)]
struct Counts {
    queued: AtomicUsize,
    held: AtomicUsize,
    times: AtomicUsize,
    show_control: AtomicUsize,
    dropped: AtomicU64,
}

/// Take a place, if there is one.
fn take_place(count: &AtomicUsize, most: usize) -> bool {
    let mut taken = count.load(Ordering::SeqCst);
    while taken < most {
        match count.compare_exchange(taken, taken + 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(now) => taken = now,
        }
    }
    false
}

/// Which place in the queue one has.
enum Place {
    Message,
    ShowControl,
    /// The one that was kept for a release.
    Release,
    /// One for timecode, and one of those of its input, counted here.
    Time(Arc<AtomicUsize>),
}

struct Queued {
    event: Event,
    place: Place,
}

/// The end of the queue that is read.
pub struct Events {
    queue: Receiver<Queued>,
    counts: Arc<Counts>,
}

impl Events {
    fn taken(&self, queued: Queued) -> Event {
        let count = match &queued.place {
            Place::Message => &self.counts.queued,
            Place::ShowControl => &self.counts.show_control,
            Place::Release => &self.counts.held,
            Place::Time(input) => {
                input.fetch_sub(1, Ordering::SeqCst);
                &self.counts.times
            }
        };
        count.fetch_sub(1, Ordering::SeqCst);
        queued.event
    }

    /// The next one that waits.
    pub fn try_recv(&self) -> Option<Event> {
        self.queue.try_recv().ok().map(|queued| self.taken(queued))
    }

    /// The next one, waiting at most this long.
    pub fn recv_timeout(&self, wait: Duration) -> Option<Event> {
        let next = self.queue.recv_timeout(wait).ok();
        next.map(|queued| self.taken(queued))
    }

    /// How many messages were dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.counts.dropped.load(Ordering::SeqCst)
    }
}

/// One bit for each note and control of each channel.
type Bits = [AtomicU64; 2 * 16 * 128 / 64];

/// What the callback of one open input shares with [`Hub`].
struct Link {
    label: Arc<str>,
    queue: SyncSender<Queued>,
    counts: Arc<Counts>,
    /// What has a place kept for its release.
    held: Bits,
    mtc: Mutex<mtc::Decoder>,
    /// How many of its positions of timecode wait.
    times: Arc<AtomicUsize>,
    /// Locked while a message is taken and while all is let go, so that no
    /// press can follow. Nothing waits while it has it.
    closed: Mutex<bool>,
}

impl Link {
    fn mark(&self, bit: usize) {
        self.held[bit / 64].fetch_or(1 << (bit % 64), Ordering::SeqCst);
    }

    fn marked(&self, bit: usize) -> bool {
        self.held[bit / 64].load(Ordering::SeqCst) & 1 << (bit % 64) != 0
    }

    /// Whether it was marked, which it is not after this.
    fn unmark(&self, bit: usize) -> bool {
        let mask = 1 << (bit % 64);
        self.held[bit / 64].fetch_and(!mask, Ordering::SeqCst) & mask != 0
    }

    fn send(&self, at: Instant, what: What, place: Place) {
        let input = self.label.clone();
        let event = Event { input, at, what };
        // There is room, as a place was taken. It fails only when nothing
        // reads any more.
        let _ = self.queue.try_send(Queued { event, place });
    }

    /// Take what came. It waits only if the input is being closed, and then
    /// only while what it held is put in the queue.
    fn came(&self, bytes: &[u8]) {
        let at = Instant::now();
        let closed = lock(&self.closed);
        if *closed {
            return;
        }
        if let Some(heard) = msc::read(bytes) {
            if take_place(&self.counts.show_control, 32) {
                self.send(at, What::ShowControl(heard), Place::ShowControl);
            } else {
                self.counts.dropped.fetch_add(1, Ordering::SeqCst);
            }
            return;
        }
        if matches!(bytes.first(), Some(0xf0 | 0xf1)) {
            return self.timecode(bytes, at);
        }
        let Some(message) = read(bytes) else {
            return;
        };
        let key = message.key();
        if let Some((bit, false)) = key {
            if self.unmark(bit) {
                return self.send(at, What::Sent(message), Place::Release);
            }
        }
        let dropped = || {
            self.counts.dropped.fetch_add(1, Ordering::SeqCst);
        };
        if !take_place(&self.counts.queued, MAX_QUEUE) {
            return dropped();
        }
        if let Some((bit, true)) = key {
            if !self.marked(bit) {
                if !take_place(&self.counts.held, MAX_HELD) {
                    self.counts.queued.fetch_sub(1, Ordering::SeqCst);
                    return dropped();
                }
                self.mark(bit);
            }
        }
        self.send(at, What::Sent(message), Place::Message);
    }

    fn timecode(&self, bytes: &[u8], at: Instant) {
        let Some((heard, at)) = lock(&self.mtc).hear(bytes, at) else {
            return;
        };
        let full = !take_place(&self.times, MAX_TIMES_EACH);
        if full || !take_place(&self.counts.times, MAX_TIMES) {
            if !full {
                self.times.fetch_sub(1, Ordering::SeqCst);
            }
            self.counts.dropped.fetch_add(1, Ordering::SeqCst);
            return;
        }
        let place = Place::Time(self.times.clone());
        self.send(at, What::Timecode(heard), place);
    }

    /// Take no more, and let go of all that is held.
    fn let_go(&self) {
        let mut closed = lock(&self.closed);
        *closed = true;
        let at = Instant::now();
        for bit in 0..self.held.len() * 64 {
            if self.unmark(bit) {
                self.send(at, What::LetGo(Message::release(bit)), Place::Release);
            }
        }
    }
}

/// An input as the system lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    /// What the system knows it by. It may change when it is plugged in again.
    pub id: String,
    /// What the device calls itself, which can be anything.
    pub name: String,
}

/// What is called with each message of an open input.
pub type Came = Box<dyn FnMut(&[u8]) + Send>;

/// The MIDI of a system.
pub trait Backend {
    /// An open input, which is closed when this is dropped.
    type Connection;

    /// The inputs that there are now, or why there are none.
    fn list(&mut self) -> Result<Vec<Port>, String>;

    /// Open the input at `at` in what [`Backend::list`] gave last, and call
    /// `came` with each message.
    fn open(&mut self, at: usize, came: Came) -> Result<Self::Connection, String>;

    /// Close an open input. `gone` says that the last list did not have it,
    /// so that nothing more can come from it.
    fn close(&mut self, connection: Self::Connection, gone: bool) {
        let _ = gone;
        drop(connection);
    }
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
    /// What it is wanted by: the name, with the number if that is not 1.
    pub label: String,
    /// The name of the device, without what cannot be shown.
    pub name: String,
    /// From 1, which tells those with the same name apart.
    pub number: usize,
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
        "" => "MIDI input".into(),
        name => name.into(),
    }
}

fn label(name: &str, number: usize) -> String {
    match number {
        1 => name.into(),
        _ => format!("{name} ({number})"),
    }
}

struct Open<C> {
    id: String,
    link: Arc<Link>,
    /// Closed before the link lets go.
    connection: Option<C>,
}

impl<C> Drop for Open<C> {
    fn drop(&mut self) {
        self.connection = None;
        self.link.let_go();
    }
}

struct Slot<C> {
    name: String,
    number: usize,
    /// As the system had it last.
    id: String,
    /// Where it is in the last list.
    at: Option<usize>,
    failed: Option<String>,
    open: Option<Open<C>>,
}

/// The inputs, those that were seen and are gone too.
pub struct Hub<B: Backend> {
    backend: B,
    slots: Vec<Slot<B::Connection>>,
    /// The labels of those to open.
    wanted: BTreeSet<String>,
    /// Why nothing could be listed.
    problem: Option<String>,
    queue: SyncSender<Queued>,
    counts: Arc<Counts>,
}

impl<B: Backend> Hub<B> {
    /// Nothing is looked at before [`Hub::scan`].
    pub fn new(backend: B) -> (Hub<B>, Events) {
        let (queue, events) = channel();
        (Hub::with(backend, queue, events.counts.clone()), events)
    }

    fn with(backend: B, queue: SyncSender<Queued>, counts: Arc<Counts>) -> Hub<B> {
        Hub {
            backend,
            slots: Vec::new(),
            wanted: BTreeSet::new(),
            problem: None,
            queue,
            counts,
        }
    }

    /// Which to open, by [`Input::label`]. It is done at the next scan.
    pub fn set_wanted(&mut self, wanted: BTreeSet<String>) {
        self.wanted = wanted;
    }

    /// Why there are no inputs, such as that there is no MIDI.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Look for inputs, open those that are wanted and there, and close the
    /// others.
    pub fn scan(&mut self) {
        let mut listed = false;
        let ports = match self.backend.list() {
            Ok(ports) => {
                listed = true;
                self.problem = None;
                ports
            }
            Err(e) => {
                self.problem = Some(e);
                Vec::new()
            }
        };
        self.place(&ports);
        for slot in &mut self.slots {
            let label: Arc<str> = label(&slot.name, slot.number).into();
            let want = slot.at.filter(|_| self.wanted.contains(&*label));
            // Closed also when it is another one to the system now.
            if want.is_none() || slot.open.as_ref().is_some_and(|o| o.id != slot.id) {
                if let Some(mut open) = slot.open.take() {
                    let gone = listed && ports.iter().all(|port| port.id != open.id);
                    if let Some(connection) = open.connection.take() {
                        self.backend.close(connection, gone);
                    }
                }
                slot.failed = None;
            }
            let Some(at) = want.filter(|_| slot.open.is_none()) else {
                continue;
            };
            let link = Arc::new(Link {
                label,
                queue: self.queue.clone(),
                counts: self.counts.clone(),
                held: std::array::from_fn(|_| AtomicU64::new(0)),
                closed: Mutex::new(false),
                mtc: Mutex::default(),
                times: Arc::default(),
            });
            let callback = link.clone();
            let came = Box::new(move |bytes: &[u8]| callback.came(bytes));
            let mut open = Open {
                id: slot.id.clone(),
                link,
                connection: None,
            };
            // Dropping `open` lets go of what came before it failed.
            match self.backend.open(at, came) {
                Ok(connection) => {
                    open.connection = Some(connection);
                    slot.open = Some(open);
                    slot.failed = None;
                }
                Err(e) => slot.failed = Some(e),
            }
        }
    }

    /// Find which slot each port is. First one with the same id and name, then
    /// one with the same name and the lowest number, else a new one.
    fn place(&mut self, ports: &[Port]) {
        let names: Vec<String> = ports.iter().map(|p| clean(&p.name)).collect();
        for slot in &mut self.slots {
            slot.at = None;
        }
        self.slots.sort_by_key(|slot| slot.number);
        let mut placed = vec![false; ports.len()];
        for same_id in [true, false] {
            for (at, port) in ports.iter().enumerate() {
                if placed[at] {
                    continue;
                }
                let found = self.slots.iter_mut().find(|slot| {
                    slot.at.is_none() && slot.name == names[at] && (!same_id || slot.id == port.id)
                });
                if let Some(slot) = found {
                    slot.at = Some(at);
                    slot.id.clone_from(&port.id);
                    placed[at] = true;
                }
            }
        }
        for (at, port) in ports.iter().enumerate() {
            if placed[at] || !self.make_room() {
                continue;
            }
            let name = names[at].clone();
            let taken = |number: &usize| {
                let new = label(&name, *number);
                let mut all = self.slots.iter();
                all.any(|s| label(&s.name, s.number) == new)
            };
            let mut number = 1;
            while taken(&number) {
                number += 1;
            }
            self.slots.push(Slot {
                name,
                number,
                id: port.id.clone(),
                at: Some(at),
                failed: None,
                open: None,
            });
        }
    }

    /// Whether there is room for one more, forgetting a missing one that is
    /// not wanted if need be.
    fn make_room(&mut self) -> bool {
        if self.slots.len() < MAX_INPUTS {
            return true;
        }
        let gone = self
            .slots
            .iter()
            .position(|s| s.at.is_none() && !self.wanted.contains(&label(&s.name, s.number)));
        gone.map(|at| self.slots.remove(at)).is_some()
    }

    /// The inputs that there are or were, and those that are wanted and were
    /// never seen, by label. None when there is a [`Hub::problem`].
    pub fn inputs(&self) -> Vec<Input> {
        if self.problem.is_some() {
            return Vec::new();
        }
        let mut all: Vec<Input> = self
            .slots
            .iter()
            .map(|slot| Input {
                label: label(&slot.name, slot.number),
                name: slot.name.clone(),
                number: slot.number,
                state: match (&slot.at, &slot.open, &slot.failed) {
                    (None, ..) => State::Missing,
                    (_, Some(_), _) => State::Open,
                    (_, _, Some(e)) => State::Failed(e.clone()),
                    _ => State::Closed,
                },
            })
            .collect();
        for wanted in &self.wanted {
            if all.iter().all(|input| input.label != *wanted) {
                all.push(Input {
                    label: wanted.clone(),
                    name: wanted.clone(),
                    number: 1,
                    state: State::Missing,
                });
            }
        }
        all.sort_by(|a, b| a.label.cmp(&b.label));
        all
    }
}

fn channel() -> (SyncSender<Queued>, Events) {
    // Never full: each message in it has a place in one of the three counts.
    let (sender, queue) = mpsc::sync_channel(MAX_QUEUE + MAX_HELD + MAX_TIMES + 32);
    let counts = Arc::default();
    (sender, Events { queue, counts })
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
    wanted: Option<Sender<BTreeSet<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// It looks every `every`, which is [`LOOK`] but in tests. `backend` is
    /// made on the thread, which is the only one to use it.
    pub fn start<B: Backend>(
        every: Duration,
        backend: impl FnOnce() -> B + Send + 'static,
    ) -> Result<(Watcher, Events), String> {
        let (queue, events) = channel();
        let counts = events.counts.clone();
        let view: Arc<Mutex<View>> = Arc::default();
        let (wanted, orders) = mpsc::channel();
        let told = view.clone();
        let watch = move || {
            let mut hub = Hub::with(backend(), queue, counts);
            let mut due = Instant::now();
            loop {
                if Instant::now() >= due {
                    hub.scan();
                    due = Instant::now() + every;
                    *lock(&told) = View {
                        inputs: hub.inputs(),
                        problem: hub.problem().map(String::from),
                    };
                }
                match orders.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    Ok(wanted) => {
                        hub.set_wanted(wanted);
                        due = Instant::now();
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        };
        let thread = std::thread::Builder::new().name("midi".into());
        let thread = thread.spawn(watch).map_err(|e| format!("midi: {e}"))?;
        let watcher = Watcher {
            view,
            wanted: Some(wanted),
            thread: Some(thread),
        };
        Ok((watcher, events))
    }

    /// See [`Hub::set_wanted`]. It is done at once.
    pub fn set_wanted(&self, wanted: BTreeSet<String>) {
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

pub use system::Computer;

#[cfg(any(target_os = "macos", windows))]
mod system {
    use midir::{Ignore, MidiInput, MidiInputConnection, MidiInputPort};

    use super::{Backend, Came, Port};

    /// What the system calls this program.
    const CLIENT: &str = "Lumora";

    fn client() -> Result<MidiInput, String> {
        MidiInput::new(CLIENT).map_err(|e| format!("MIDI cannot be used: {e}"))
    }

    /// The MIDI of this computer.
    ///
    /// On macOS each [`MidiInput`] is a CoreMIDI client, which `coremidi`
    /// never disposes of. So they are used again where that can be done.
    #[derive(Default)]
    pub struct Computer {
        /// Kept for listing, as a new one for each look would pile up.
        lister: Option<MidiInput>,
        /// Those that are not in use.
        spare: Vec<MidiInput>,
        ports: Vec<MidiInputPort>,
    }

    impl Backend for Computer {
        type Connection = MidiInputConnection<()>;

        fn list(&mut self) -> Result<Vec<Port>, String> {
            self.ports.clear();
            if self.lister.is_none() {
                self.lister = Some(client()?);
            }
            // CoreMIDI learns of what is plugged in or taken out only while
            // the run loop of the thread that made the first client runs.
            #[cfg(target_os = "macos")]
            {
                use core_foundation::base::TCFType;
                use core_foundation::runloop::CFRunLoop;
                use core_foundation::string::CFString;
                let mode = CFString::from_static_string("kCFRunLoopDefaultMode");
                let turn = std::time::Duration::from_millis(10);
                CFRunLoop::run_in_mode(mode.as_concrete_TypeRef(), turn, false);
            }
            let Some(lister) = &self.lister else {
                return Ok(Vec::new());
            };
            let mut listed = Vec::new();
            for port in lister.ports() {
                // One that went away just now has no name.
                let Ok(name) = lister.port_name(&port) else {
                    continue;
                };
                listed.push(Port {
                    id: port.id(),
                    name,
                });
                self.ports.push(port);
            }
            Ok(listed)
        }

        fn open(&mut self, at: usize, mut came: Came) -> Result<Self::Connection, String> {
            let port = self.ports.get(at).ok_or("it is gone")?;
            let mut midi = match self.spare.pop() {
                Some(midi) => midi,
                None => client()?,
            };
            // Not used, and it comes often. SysEx is let through for the full
            // frames of timecode; all other is dropped, see `mtc.rs`.
            midi.ignore(Ignore::ActiveSense);
            midi.connect(port, CLIENT, move |_, bytes, ()| came(bytes), ())
                .map_err(|e| {
                    let why = format!("it cannot be opened: {e}");
                    // For the next try, which is at the next look.
                    self.spare.push(e.into_inner());
                    why
                })
        }

        fn close(&mut self, connection: Self::Connection, gone: bool) {
            // `close` gives the client back. On macOS `midir` 0.10 lets go of
            // its lock there before the port is disposed of, and a message
            // that comes in between panics. So one that is still there is
            // dropped, which leaves its client behind: that happens only
            // when it is no longer wanted.
            if gone || cfg!(not(target_os = "macos")) {
                self.spare.push(connection.close().0);
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    use super::{Backend, Came, Port};

    const NONE: &str = "there is no MIDI on this system: Lumora has it on macOS and Windows";

    /// This system has no MIDI.
    #[derive(Default)]
    pub struct Computer;

    impl Backend for Computer {
        type Connection = ();

        fn list(&mut self) -> Result<Vec<Port>, String> {
            Err(NONE.into())
        }

        fn open(&mut self, _: usize, _: Came) -> Result<(), String> {
            Err(NONE.into())
        }
    }
}
