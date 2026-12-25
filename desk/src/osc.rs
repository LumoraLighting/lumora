//! OSC 1.0 messages, one in each datagram: reading them, and listening for them
//! when the user has said so. Nothing is ever sent back.

use std::collections::{BTreeMap, VecDeque};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::controls::check_input;

/// The most bytes in a datagram: what fits in one Ethernet frame over IPv4.
pub const MAX_DATAGRAM: usize = 1472;

/// The path and the value of the message in one datagram, or nothing when it is
/// not a message that is taken.
///
/// - The path is one that `osc:` takes as an input, see [`crate::controls`].
/// - The value is that of the first argument, which is of type `f`, `i`, `T` or
///   `F`, and is kept in 0 to 1: a number outside it, an infinity too, becomes
///   the nearest end. NaN is refused. There is no value without arguments.
/// - Further arguments are not used, but the message has to be whole: each of
///   them is all there, and nothing follows the last.
/// - The type tag string is needed, also without arguments, so that a message
///   that was cut short is not taken for one without them.
/// - Each string and blob is filled with zero bytes to a multiple of four.
/// - Bundles are not taken.
pub fn read(data: &[u8]) -> Option<(&str, Option<f32>)> {
    if data.len() > MAX_DATAGRAM {
        return None;
    }
    let (path, rest) = string(data)?;
    let path = std::str::from_utf8(path).ok()?;
    check_input(&format!("osc:{path}")).ok()?;
    let (tags, mut rest) = string(rest)?;
    let tags = tags.strip_prefix(b",")?;
    let value = match tags.first() {
        None => None,
        Some(b'f') => {
            let number = f32::from_be_bytes(*rest.first_chunk()?);
            if number.is_nan() {
                return None;
            }
            Some(number.clamp(0.0, 1.0))
        }
        Some(b'i') => Some(i32::from_be_bytes(*rest.first_chunk()?).clamp(0, 1) as f32),
        Some(b'T') => Some(1.0),
        Some(b'F') => Some(0.0),
        Some(_) => return None,
    };
    // How deep in arrays.
    let mut depth = 0_usize;
    for tag in tags {
        rest = match tag {
            b'T' | b'F' | b'N' | b'I' => rest,
            b'i' | b'f' | b'c' | b'r' | b'm' => rest.get(4..)?,
            b'h' | b't' | b'd' => rest.get(8..)?,
            b's' | b'S' => string(rest)?.1,
            b'b' => blob(rest)?,
            b'[' => {
                depth += 1;
                rest
            }
            b']' => {
                depth = depth.checked_sub(1)?;
                rest
            }
            _ => return None,
        };
    }
    (depth == 0 && rest.is_empty()).then_some((path, value))
}

/// The string at the start, without its end, and what follows it.
fn string(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let length = data.iter().position(|&b| b == 0)?;
    // At least one zero byte ends it.
    let rest = padded(data, length, length + 1)?;
    Some((&data[..length], rest))
}

/// What follows the blob at the start: its length and then its bytes.
fn blob(data: &[u8]) -> Option<&[u8]> {
    let length = i32::from_be_bytes(*data.first_chunk()?);
    let length = usize::try_from(length).ok()?;
    let data = &data[4..];
    if length > data.len() {
        return None;
    }
    padded(data, length, length)
}

/// What follows `used` bytes, of which those after `length` are zeros, and
/// more zeros up to a multiple of four.
fn padded(data: &[u8], length: usize, used: usize) -> Option<&[u8]> {
    let end = used.next_multiple_of(4);
    let zeros = data.get(length..end)?.iter().all(|&b| b == 0);
    zeros.then(|| &data[end..])
}

/// The most paths with a message that waits.
pub const MAX_QUEUE: usize = 256;
/// The most values that are done in a second.
pub const PER_SECOND: u32 = 200;
/// So the time between two.
const GAP: Duration = Duration::from_micros(1_000_000 / PER_SECOND as u64);
/// How soon the thread that listens notices that it is to stop.
const NOTICE: Duration = Duration::from_millis(20);

/// What the user wants of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Tell,
    /// With `network` on all addresses, else for this computer only.
    On {
        port: u16,
        network: bool,
    },
    Off,
}

/// The words after `osc`.
pub fn order(words: &str) -> Option<Order> {
    let on = |port: &str, network| {
        let port = port.parse().ok().filter(|&port| port > 0)?;
        Some(Order::On { port, network })
    };
    match words.split_whitespace().collect::<Vec<_>>()[..] {
        [] => Some(Order::Tell),
        ["off"] => Some(Order::Off),
        ["on", port] => on(port, false),
        ["on", port, "network"] => on(port, true),
        _ => None,
    }
}

/// What waits of one path.
struct Waiting {
    input: String,
    /// What a button goes to in turn: at most three values, each on the other
    /// side of 0.5 from the one before. So a press and a release that came are
    /// both done, and it ends where the last message left it.
    steps: Vec<f32>,
    /// The last value that a message had, which is all that a fader needs.
    level: Option<f32>,
}

/// The messages that wait to be done. There is one place for each path, so a
/// flood of one takes no room from others.
#[derive(Default)]
pub struct Queue {
    waiting: VecDeque<Waiting>,
    /// The inputs that the show maps, and which of them are faders.
    inputs: BTreeMap<String, bool>,
    /// The last path that came and was not mapped.
    unmapped: Option<String>,
    /// When the last value was taken.
    taken: Option<Instant>,
}

impl Queue {
    /// Say what the show maps, see [`crate::runner::Runner::osc_inputs`].
    pub fn set_inputs(&mut self, inputs: BTreeMap<String, bool>) {
        self.inputs = inputs;
    }

    pub fn unmapped(&self) -> Option<&str> {
        self.unmapped.as_deref()
    }

    /// How many paths wait.
    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Forget what waits, but not that a button was let go, so that none stays
    /// down.
    pub fn clear(&mut self) {
        self.waiting.retain_mut(|waiting| {
            let release = waiting.steps.iter().rev().find(|&&v| v < 0.5).copied();
            waiting.steps = release.into_iter().collect();
            waiting.level = None;
            release.is_some()
        });
    }

    /// Keep a message, as [`read`] gives it. One without a value presses and
    /// lets go, and is not kept for a fader, which it says nothing to.
    pub fn push(&mut self, path: &str, value: Option<f32>) {
        let input = format!("osc:{path}");
        let fader = self.inputs.get(&input).copied();
        let mapped = fader.is_some();
        if !mapped {
            self.unmapped = Some(path.to_string());
        }
        // Each would be thrown away at once, and the next would wake again.
        if fader == Some(true) && value.is_none() {
            return;
        }
        let values = match value {
            Some(value) => vec![value],
            None => vec![1.0, 0.0],
        };
        let at = match self.waiting.iter().position(|w| w.input == input) {
            Some(at) => at,
            None => {
                let full = self.waiting.len() >= MAX_QUEUE;
                if full && !(mapped && self.make_room(&values)) {
                    return;
                }
                self.waiting.push_back(Waiting {
                    input,
                    steps: Vec::new(),
                    level: None,
                });
                self.waiting.len() - 1
            }
        };
        let waiting = &mut self.waiting[at];
        waiting.level = value.or(waiting.level);
        for value in values {
            match waiting.steps.last_mut() {
                Some(last) if (*last >= 0.5) == (value >= 0.5) => *last = value,
                _ => waiting.steps.push(value),
            }
            if waiting.steps.len() > 3 {
                waiting.steps.drain(1..3);
            }
        }
    }

    /// Take out what matters less than a mapped path with these values: a path
    /// that is not mapped, or else, for a release, one that only presses, so
    /// that nothing stays down.
    fn make_room(&mut self, values: &[f32]) -> bool {
        let mut all = self.waiting.iter();
        let unmapped = all.position(|w| !self.inputs.contains_key(&w.input));
        let presses = || {
            let release = values.iter().any(|&v| v < 0.5);
            let mut all = self.waiting.iter();
            release.then(|| all.position(|w| w.steps.iter().all(|&v| v >= 0.5)))?
        };
        let gone = unmapped.or_else(presses);
        gone.and_then(|at| self.waiting.remove(at)).is_some()
    }

    /// When the next value can be taken, if one waits.
    pub fn due(&self, now: Instant) -> Option<Instant> {
        let due = self.taken.map_or(now, |taken| taken + GAP);
        (!self.waiting.is_empty()).then_some(due)
    }

    /// The input and the value to do now, if it is time for one. Mapped paths
    /// go first, so that others cannot hold them up.
    pub fn take(&mut self, now: Instant) -> Option<(String, f32)> {
        if self.due(now)? > now {
            return None;
        }
        loop {
            let mut all = self.waiting.iter();
            let mapped = all.position(|w| self.inputs.contains_key(&w.input));
            let mut next = self.waiting.remove(mapped.unwrap_or(0))?;
            let value = match self.inputs.get(&next.input) {
                // One without a value says nothing to a fader.
                Some(true) => match next.level {
                    Some(level) => level,
                    None => continue,
                },
                _ => {
                    let value = next.steps.remove(0);
                    if !next.steps.is_empty() {
                        self.waiting.push_back(Waiting {
                            input: next.input.clone(),
                            ..next
                        });
                    }
                    value
                }
            };
            self.taken = Some(now);
            return Some((next.input, value));
        }
    }
}

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A socket and the thread that reads it. Both are gone when this is dropped.
struct Listening {
    port: u16,
    network: bool,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The port is free when the thread has ended.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Listening {
    fn start(
        port: u16,
        network: bool,
        queue: Arc<Mutex<Queue>>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Listening, String> {
        let address = match network {
            true => Ipv4Addr::UNSPECIFIED,
            false => Ipv4Addr::LOCALHOST,
        };
        let failed = |e| format!("osc on {port}: {e}");
        let socket = UdpSocket::bind((address, port)).map_err(failed)?;
        socket.set_read_timeout(Some(NOTICE)).map_err(failed)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let receive = move || {
            // One more, so that one that is too long is seen to be.
            let mut data = [0; MAX_DATAGRAM + 1];
            while !stopped.load(Ordering::SeqCst) {
                match socket.recv(&mut data) {
                    Ok(length) => {
                        let Some((path, value)) = read(&data[..length]) else {
                            continue;
                        };
                        let mut queue = lock(&queue);
                        let was_empty = queue.is_empty();
                        queue.push(path, value);
                        if was_empty && !queue.is_empty() {
                            wake();
                        }
                    }
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    // Not as fast as it can, if it goes on.
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        };
        let thread = std::thread::Builder::new().name("osc".into());
        let thread = thread.spawn(receive).map_err(failed)?;
        Ok(Listening {
            port,
            network,
            stop,
            thread: Some(thread),
        })
    }

    fn tell(&self) -> String {
        match self.network {
            true => format!(
                "OSC listens on port {} on all addresses, so anyone on the network can send",
                self.port
            ),
            false => format!(
                "OSC listens on 127.0.0.1 port {}, for this computer only",
                self.port
            ),
        }
    }
}

/// Listens for OSC when told to. It is off when made, and no show keeps it.
pub struct Listener {
    queue: Arc<Mutex<Queue>>,
    on: Option<Listening>,
    /// Whether a socket was closed since [`Listener::take_closed`].
    closed: bool,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Listener {
    /// `wake` is called from another thread when something waits and nothing
    /// did.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Listener {
        Listener {
            queue: Arc::default(),
            on: None,
            closed: false,
            wake: Arc::new(wake),
        }
    }

    /// Do what the user wants, with `inputs` as for [`Queue::set_inputs`]. If
    /// it cannot listen as asked, it goes on as before.
    pub fn order(
        &mut self,
        order: Order,
        inputs: BTreeMap<String, bool>,
    ) -> Result<String, String> {
        self.set_inputs(inputs);
        match order {
            Order::Tell => {}
            Order::Off => self.close(),
            Order::On { port, network } => self.listen(port, network)?,
        }
        Ok(match &self.on {
            Some(on) => on.tell(),
            None => "OSC is off".into(),
        })
    }

    fn listen(&mut self, port: u16, network: bool) -> Result<(), String> {
        let (queue, wake) = (self.queue.clone(), self.wake.clone());
        let start = move |network| Listening::start(port, network, queue.clone(), wake.clone());
        let before = self.on.as_ref().map(|on| (on.port, on.network));
        match before {
            Some(same) if same == (port, network) => {}
            // The port has to be let go first.
            Some((old, was)) if old == port => {
                self.close();
                match start(network) {
                    Ok(on) => self.on = Some(on),
                    Err(e) => {
                        self.on = start(was).ok();
                        return Err(e);
                    }
                }
            }
            _ => {
                let on = start(network)?;
                self.close();
                self.on = Some(on);
            }
        }
        Ok(())
    }

    /// Stop listening, if it does, and forget what waits.
    fn close(&mut self) {
        if self.on.take().is_some() {
            self.closed = true;
            self.clear();
        }
    }

    /// Whether it has stopped listening somewhere since this was last asked. A
    /// release may then never come, see [`crate::runner::Runner::let_go_osc`].
    pub fn take_closed(&mut self) -> bool {
        std::mem::take(&mut self.closed)
    }

    /// See [`Queue::set_inputs`].
    pub fn set_inputs(&self, inputs: BTreeMap<String, bool>) {
        lock(&self.queue).set_inputs(inputs);
    }

    /// See [`Queue::clear`], as when another show is opened.
    pub fn clear(&self) {
        lock(&self.queue).clear();
    }

    /// See [`Queue::due`].
    pub fn due(&self) -> Option<Instant> {
        lock(&self.queue).due(Instant::now())
    }

    /// See [`Queue::take`].
    pub fn take(&self) -> Option<(String, f32)> {
        lock(&self.queue).take(Instant::now())
    }

    /// For the state of the page.
    pub fn view(&self) -> Value {
        let on = self.on.as_ref();
        json!({
            "on": on.map(|on| json!({ "port": on.port, "network": on.network })),
            "unmapped": lock(&self.queue).unmapped(),
        })
    }
}
