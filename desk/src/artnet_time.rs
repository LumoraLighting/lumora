//! Art-Net timecode in: ArtTimeCode packets on UDP port [`PORT`], from the
//! network cards that timecode tracks name. Nothing is sent, and nothing
//! listens while no track uses it.
//!
//! A card is named by its IPv4 address, see
//! [`lumora_engine::card::listen`] for how only that card is heard. Each card
//! has a thread of its own, which leaves out all that is not timecode that some
//! track wants, so that other traffic does not get to the desk. While two send
//! what a track wants, the first is followed until it is [`QUIET`].
//!
//! Lumora's own Art-Net output does not get in the way: it sends *to* port
//! 6454 from a port that the system picks, and ArtDmx is left out here.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lumora_engine::artnet::ARTNET_ID;
use lumora_engine::card::{self, Tie};

use crate::timecode::{Rate, Timecode};
use crate::tracks::ArtnetIn;

/// The port of Art-Net.
pub const PORT: u16 = 6454;
/// The length of ArtTimeCode. A longer one is read too.
const LENGTH: usize = 19;
/// After so long without a packet, another sender is taken.
pub const QUIET: Duration = Duration::from_secs(1);
/// Positions in a second that a track takes. Timecode has at most 30.
pub const MOST_POSITIONS: u32 = 100;
/// Positions that wait for the desk. The oldest goes first.
pub const MOST_WAITING: usize = 256;
/// Packets of any kind that are read from a card in a second. After so many,
/// the rest of the second is left out.
pub const MOST_PACKETS: u32 = 20_000;
/// How often a card is looked at, and one that failed is tried again.
const RETRY: Duration = Duration::from_secs(1);
/// How soon a thread sees that it is to end.
const NOTICE: Duration = Duration::from_millis(100);

/// The stream and position of an ArtTimeCode packet. `None` for every other
/// packet and for one that is wrong.
pub fn read(data: &[u8]) -> Option<(u8, Timecode)> {
    if data.len() < LENGTH || &data[..8] != ARTNET_ID {
        return None;
    }
    // The opcode 0x9700, low byte first, and protocol version 14 or later.
    if data[8..10] != [0x00, 0x97] || u16::from_be_bytes([data[10], data[11]]) < 14 {
        return None;
    }
    let rate = match data[18] {
        0 => Rate::Fps24,
        1 => Rate::Fps25,
        2 => Rate::Fps29_97Drop,
        3 => Rate::Fps30,
        _ => return None,
    };
    let at = Timecode::new(rate, data[17], data[16], data[15], data[14]).ok()?;
    Some((data[13], at))
}

/// A position that a track is to take.
#[derive(Debug, Clone, Copy)]
pub struct Heard {
    /// The source of the tracks that take it.
    pub of: ArtnetIn,
    pub position: Timecode,
    /// When it came.
    pub at: Instant,
}

/// Who is followed for one source.
#[derive(Default)]
struct Following {
    sender: Option<(Ipv4Addr, Instant)>,
    /// Another one that sends too.
    other: Option<(Ipv4Addr, Instant)>,
    /// The start of this second, and what was taken in it.
    second: Option<(Instant, u32)>,
}

#[derive(Default)]
struct Shared {
    wanted: BTreeMap<ArtnetIn, Following>,
    waiting: VecDeque<Heard>,
}

impl Shared {
    /// Take in a packet from `from` by `card`. Says whether it is the first
    /// that waits.
    fn take(&mut self, card: Ipv4Addr, from: Ipv4Addr, data: &[u8], at: Instant) -> bool {
        let Some((stream, position)) = read(data) else {
            return false;
        };
        let was_empty = self.waiting.is_empty();
        for (&of, following) in &mut self.wanted {
            if of.card != card || of.stream != stream || of.from.is_some_and(|f| f != from) {
                continue;
            }
            let quiet = |last: Instant| at.saturating_duration_since(last) > QUIET;
            if following.other.is_some_and(|(_, last)| quiet(last)) {
                following.other = None;
            }
            match following.sender {
                Some((first, last)) if first != from && !quiet(last) => {
                    let other = following.other.get_or_insert((from, at));
                    if other.0 == from {
                        other.1 = at;
                    }
                    continue;
                }
                Some((first, _)) if first != from => following.other = None,
                _ => {}
            }
            following.sender = Some((from, at));
            let second = following.second.get_or_insert((at, 0));
            if at.saturating_duration_since(second.0) >= Duration::from_secs(1) {
                *second = (at, 0);
            }
            if second.1 >= MOST_POSITIONS {
                continue;
            }
            second.1 += 1;
            if self.waiting.len() >= MOST_WAITING {
                self.waiting.pop_front();
            }
            self.waiting.push_back(Heard { of, position, at });
        }
        was_empty && !self.waiting.is_empty()
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// A thread that reads the socket of a card. Both are gone when this is
/// dropped.
struct Listening {
    tie: Tie,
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

fn receive(
    card: Ipv4Addr,
    socket: &UdpSocket,
    shared: &Mutex<Shared>,
    stop: &AtomicBool,
    wake: &Wake,
) {
    // Room for any Art-Net packet, as Windows fails on one that is cut.
    let mut data = [0; 2048];
    let (mut second, mut packets) = (Instant::now(), 0);
    while !stop.load(Ordering::SeqCst) {
        let got = socket.recv_from(&mut data);
        let at = Instant::now();
        if at.duration_since(second) >= Duration::from_secs(1) {
            (second, packets) = (at, 0);
        }
        match got {
            Ok((length, SocketAddr::V4(from))) => {
                if lock(shared).take(card, *from.ip(), &data[..length], at) {
                    wake();
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
            // Not as fast as it can, if it goes on.
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
        packets += 1;
        if packets >= MOST_PACKETS {
            let end = second + Duration::from_secs(1);
            while Instant::now() < end && !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

enum Card {
    Open(Listening),
    Failed(String),
}

/// Listens for the sources that it is told. It is off when made.
pub struct Listener {
    port: u16,
    shared: Arc<Mutex<Shared>>,
    cards: BTreeMap<Ipv4Addr, Card>,
    looked: Instant,
    wake: Wake,
}

impl Listener {
    /// `port` is [`PORT`], but for tests. `wake` is called from another thread
    /// when something waits and nothing did.
    pub fn new(port: u16, wake: impl Fn() + Send + Sync + 'static) -> Listener {
        Listener {
            port,
            shared: Arc::default(),
            cards: BTreeMap::new(),
            looked: Instant::now(),
            wake: Arc::new(wake),
        }
    }

    /// Listen for these, and for no other. To be called now and then, as a
    /// card that failed is tried again here.
    pub fn set_wanted(&mut self, wanted: &BTreeSet<ArtnetIn>) {
        {
            let mut shared = lock(&self.shared);
            shared.wanted.retain(|of, _| wanted.contains(of));
            shared.waiting.retain(|heard| wanted.contains(&heard.of));
            for &of in wanted {
                shared.wanted.entry(of).or_default();
            }
        }
        let cards: BTreeSet<Ipv4Addr> = wanted.iter().map(|of| of.card).collect();
        self.cards.retain(|card, _| cards.contains(card));
        let again = self.looked.elapsed() >= RETRY;
        if again {
            self.looked = Instant::now();
        }
        for card in cards {
            match self.cards.get(&card) {
                None => {}
                Some(Card::Failed(_)) if again => {}
                Some(Card::Open(on)) if again => match on.tie.still_there() {
                    Ok(()) => continue,
                    // Closed first, so that the port is free.
                    Err(_) => drop(self.cards.remove(&card)),
                },
                Some(_) => continue,
            }
            let opened = match self.open(card) {
                Ok(on) => Card::Open(on),
                Err(e) => Card::Failed(e),
            };
            self.cards.insert(card, opened);
        }
    }

    fn open(&self, card: Ipv4Addr) -> Result<Listening, String> {
        let port = self.port;
        let failed = |e: std::io::Error| match e.kind() {
            ErrorKind::AddrInUse => format!("port {port} is taken by another program ({e})"),
            _ => e.to_string(),
        };
        let (socket, tie) = card::listen(card, port).map_err(failed)?;
        socket.set_read_timeout(Some(NOTICE)).map_err(failed)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, shared, wake) = (stop.clone(), self.shared.clone(), self.wake.clone());
        let thread = std::thread::Builder::new().name("artnet timecode".into());
        let thread = thread.spawn(move || receive(card, &socket, &shared, &stopped, &wake));
        Ok(Listening {
            tie,
            stop,
            thread: Some(thread.map_err(failed)?),
        })
    }

    /// The positions that wait, in the order that they came.
    pub fn take(&mut self) -> Vec<Heard> {
        lock(&self.shared).waiting.drain(..).collect()
    }

    /// What is wrong now: cards that cannot be heard, and second senders.
    pub fn wrong(&self) -> BTreeSet<String> {
        let mut wrong = BTreeSet::new();
        for (card, state) in &self.cards {
            if let Card::Failed(e) = state {
                wrong.insert(format!("Art-Net timecode on {card}: {e}"));
            }
        }
        let shared = lock(&self.shared);
        for (of, following) in &shared.wanted {
            let other = following.other.filter(|(_, last)| last.elapsed() <= QUIET);
            if let (Some((first, _)), Some((other, _))) = (following.sender, other) {
                wrong.insert(format!(
                    "Art-Net timecode stream {} on {} comes from two senders: {first} is followed and {other} is not",
                    of.stream, of.card
                ));
            }
        }
        wrong
    }
}
