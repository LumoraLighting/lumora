//! Offers the state of an engine to backups on other computers.
//!
//! A backup connects and shows that it has the key, see [`BackupHello`]. From
//! then on it only gets lines, each an [`Offered`], and nothing that it sends is
//! read, except as a sign that one that sends is still there and whether it is
//! ready, which is shown and has no other effect. The one exception is what it
//! says of the light: at the start whether it has it, which can make an engine
//! that has not sent for a while wait, and its state when such an engine asks
//! for it, see [`Offered::Give`]. The key itself never crosses the network: each side answers a number
//! of the other one with an HMAC-SHA256 that only one with the key can make.
//! Nothing is encrypted.
//!
//! The engine only hands over what has changed. Everything else happens in
//! threads of this module: one turns the state into text, and each backup has
//! one of its own, which always sends the latest and skips what it missed.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::stage::{Live, Loaded};
use crate::wire::{
    decode, encode, BackupHello, BackupProof, Check, Given, MainChallenge, MainProof, Offer,
    Readiness, Twin, OLD, VERSION,
};

/// The longest line before a backup has shown that it has the key.
pub(crate) const MAX_PROOF_LINE: usize = 256;
/// All that comes before that must be done within this time.
const PROVE: Duration = Duration::from_secs(2);
/// Connections that have not shown it yet, in all and from one address. When
/// there are that many in all, one more puts out the oldest, so that silent ones
/// cannot keep backups out. One from an address that has its share is refused.
const MAX_PENDING: usize = 8;
const MAX_PENDING_FROM: usize = 2;
/// The wait after one is put out or refused. A flood gets no more of this
/// computer than this, and a new one has some time before it is the oldest.
const AFTER_FULL: Duration = Duration::from_millis(5);
/// A backup that sends and has been silent for this long may be hung or
/// switched off, and loses its place to another.
const SILENT: Duration = Duration::from_secs(5);
/// One more backup puts out the one that has been there longest.
pub const MAX_BACKUPS: usize = 4;
/// How often the clock is sent, so that there is at least one line a second.
const CLOCK: Duration = Duration::from_millis(400);
/// A backup that takes nothing for this long is put out.
const STALL: Duration = Duration::from_secs(2);
/// And one that takes longer than this for one line.
const LINE_TIME: Duration = Duration::from_secs(20);
/// The longest state that is read from a backup.
const MAX_GIVEN: usize = 32 * 1024 * 1024;
/// How long a computer that says that it has taken over counts as there.
const TAKEN_HEARD: Duration = Duration::from_secs(3);

/// Whether backups can be let in at this address: one of this computer, and not
/// all of them or a group.
pub fn can_offer_at(address: IpAddr) -> bool {
    let address = address.to_canonical();
    let everyone = matches!(address, IpAddr::V4(a) if a.is_broadcast());
    !(address.is_unspecified() || address.is_multicast() || everyone)
}

/// Listen for backups.
pub fn listen(address: SocketAddr) -> Result<TcpListener, String> {
    if !can_offer_at(address.ip()) {
        return Err(format!(
            "{address} is not one address of this computer to offer the state on"
        ));
    }
    TcpListener::bind(address).map_err(|e| format!("cannot offer the state on {address}: {e}"))
}

/// The latest of each, as text, and how often it has changed.
#[derive(Default)]
struct Latest {
    /// The show and the live state are changed together, so that they always
    /// fit each other.
    show: (u64, Arc<str>),
    live: (u64, Arc<str>),
    file: (u64, Arc<str>),
    playing: (u64, Arc<str>),
    /// Of the latest live state, and empty when there is a newer one.
    check: (u64, Arc<str>),
    /// How often a backup was asked for its state, and on which connections the
    /// last time.
    give: (u64, Vec<u64>),
    /// How often a state was put here. Unlike the counts above it never starts
    /// again, see [`Offered::Seq`].
    seq: u64,
}

/// The counts in [`Latest`] of what one backup has got.
#[derive(Default, Clone, Copy)]
struct Got {
    show: u64,
    live: u64,
    file: u64,
    playing: u64,
    check: u64,
    give: u64,
}

/// What goes to the thread that makes text.
enum Publish {
    State(Option<Loaded>, Box<Live>),
    Check(Check),
}

struct Shared {
    key: String,
    /// See [`MainProof::run`].
    run: String,
    /// On how many addresses backups are let in.
    networks: AtomicUsize,
    /// Of what the engine sends, if it does.
    priority: Option<u8>,
    clock: Box<dyn Fn() -> i64 + std::marker::Send + Sync>,
    latest: Mutex<Latest>,
    new: Condvar,
    /// Those that have not shown the key yet, the one that came first in front.
    pending: Mutex<VecDeque<Pending>>,
    /// The backups, the one that came first in front.
    backups: Mutex<VecDeque<Follows>>,
    closed: AtomicBool,
    /// Whether this engine holds back and listens.
    listens: AtomicBool,
    /// When a computer that has taken over was last heard.
    taken: Mutex<Option<Instant>>,
    /// When one that may have the light and is not let in was last heard, and
    /// why it is not.
    unheard: Mutex<Option<(Instant, Unheard)>>,
}

/// Why a backup that may have the light is not heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unheard {
    /// It does not have the key, or another backup has its place.
    Key,
    Version,
}

/// A backup that has been let in.
struct Follows {
    id: u64,
    stream: TcpStream,
    /// [`BackupHello::sends`]
    sends: Option<String>,
    /// [`BackupProof::light`]
    light: bool,
    /// Whether it came to the first address that is offered, 0, or the second.
    network: usize,
    /// [`BackupHello::twin`]
    twin: Option<Twin>,
    heard: Arc<Mutex<Heard>>,
}

/// When a backup was last heard, and what it said of itself.
struct Heard {
    at: Instant,
    ready: Option<Readiness>,
    /// Where its state goes, once it has been asked for.
    wanted: Option<Sender<String>>,
    /// The number of that question.
    question: u64,
}

const ONE_SENDS: &str = "another backup that sends is following it, and two would send at the same priority. Quit that one first, or follow without --send";

/// A connection that has not shown the key yet.
struct Pending {
    id: u64,
    from: IpAddr,
    stream: TcpStream,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Follows {
    /// What is the same on all connections of one backup, if that is known.
    fn who(&self) -> Option<&str> {
        let twin = self.twin.as_ref().map(|t| t.id.as_str());
        self.sends.as_deref().or(twin)
    }

    /// Whether it may still be there.
    fn there(&self) -> bool {
        self.sends.is_none() || lock(&self.heard).at.elapsed() < SILENT
    }
}

/// What an engine offers. It ends when this is dropped.
pub struct Offering {
    shared: Arc<Shared>,
    states: Sender<Publish>,
    address: SocketAddr,
    /// That on a second network.
    second: Option<SocketAddr>,
    /// Whether somebody listens on each.
    bound: Vec<(SocketAddr, Arc<AtomicBool>)>,
}

impl Offering {
    /// `listener` is from [`listen`]. Without one, it keeps trying to get one.
    /// `clock` reads the clock of the engine.
    pub fn start(
        offer: &Offer,
        listener: Option<TcpListener>,
        clock: impl Fn() -> i64 + std::marker::Send + Sync + 'static,
    ) -> Result<Offering, String> {
        Offering::start_sending(offer, listener, None, clock)
    }

    /// As [`Offering::start`], for an engine that sends with this sACN
    /// `priority`, so that a backup can go under it.
    pub fn start_sending(
        offer: &Offer,
        listener: Option<TcpListener>,
        priority: Option<u8>,
        clock: impl Fn() -> i64 + std::marker::Send + Sync + 'static,
    ) -> Result<Offering, String> {
        if offer.key.len() < 32 {
            return Err("the key for backups is too short".into());
        }
        let address = listener.as_ref().and_then(|l| l.local_addr().ok());
        let address = address.unwrap_or(offer.address);
        let shared = Arc::new(Shared {
            key: offer.key.clone(),
            run: nonce()?,
            networks: AtomicUsize::new(1),
            priority,
            clock: Box::new(clock),
            latest: Mutex::default(),
            new: Condvar::new(),
            pending: Mutex::default(),
            backups: Mutex::default(),
            closed: AtomicBool::new(false),
            listens: AtomicBool::new(false),
            taken: Mutex::default(),
            unheard: Mutex::default(),
        });
        let (states, rx) = mpsc::channel::<Publish>();
        std::thread::spawn({
            let shared = shared.clone();
            move || {
                while let Ok(first) = rx.recv() {
                    // Only the latest matters, and a check only after its state.
                    let (mut state, mut check) = (None, None);
                    for next in std::iter::once(first).chain(rx.try_iter()) {
                        match next {
                            Publish::State(show, live) => {
                                let old = state.and_then(|(show, _)| show);
                                (state, check) = (Some((show.or(old), live)), None);
                            }
                            Publish::Check(new) => check = Some(new),
                        }
                    }
                    if let Some((show, live)) = state {
                        shared.put(show, &live);
                    }
                    if let Some(check) = check {
                        shared.put_check(&check);
                    }
                }
            }
        });
        let bound = Arc::new(AtomicBool::new(listener.is_some()));
        std::thread::spawn({
            let (shared, bound) = (shared.clone(), bound.clone());
            move || accept(&shared, listener, address, &bound, 0)
        });
        Ok(Offering {
            shared,
            states,
            address,
            second: None,
            bound: vec![(address, bound)],
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Let backups in on `address` of a second network too, with the same key.
    /// `listener` is as in [`Offering::start`].
    pub fn also_at(&mut self, address: SocketAddr, listener: Option<TcpListener>) {
        let bound = listener.as_ref().and_then(|l| l.local_addr().ok());
        let address = bound.unwrap_or(address);
        self.second = Some(address);
        self.shared.networks.store(2, Ordering::SeqCst);
        let bound = Arc::new(AtomicBool::new(listener.is_some()));
        self.bound.push((address, bound.clone()));
        let shared = self.shared.clone();
        std::thread::spawn(move || accept(&shared, listener, address, &bound, 1));
    }

    pub fn second_address(&self) -> Option<SocketAddr> {
        self.second
    }

    /// The addresses where nobody listens yet.
    pub fn not_listening(&self) -> Vec<SocketAddr> {
        let off = self.bound.iter().filter(|(_, b)| !b.load(Ordering::SeqCst));
        off.map(|(address, _)| *address).collect()
    }

    /// How many backups there are. One that sends and has been silent for some
    /// seconds is taken to be lost, also while its connection is there. The two
    /// connections of one backup are one.
    pub fn backups(&self) -> usize {
        let backups = lock(&self.shared.backups);
        let there: Vec<_> = backups.iter().filter(|b| b.there()).collect();
        let again = |(n, b): &(usize, &&Follows)| {
            b.who().is_some() && there[..*n].iter().any(|a| a.who() == b.who())
        };
        there.iter().enumerate().filter(|b| !again(b)).count()
    }

    /// Whether a backup is there on the first address, and on the second.
    pub fn heard(&self) -> [bool; 2] {
        let backups = lock(&self.shared.backups);
        let on = |n| backups.iter().any(|b| b.network == n && b.there());
        [on(0), on(1)]
    }

    /// How the backup that sends is, if there is one: what it last said, or
    /// that this is old. Of two connections the one that was heard last counts.
    pub fn readiness(&self) -> Option<Readiness> {
        let backups = lock(&self.shared.backups);
        let sends = backups.iter().filter(|b| b.sends.is_some());
        let heard = sends.map(|b| {
            let heard = lock(&b.heard);
            (heard.at, heard.ready)
        });
        // One that has said something goes before one that has just come.
        let (at, ready) =
            heard.max_by_key(|&(at, ready)| (at.elapsed() < OLD && ready.is_some(), at))?;
        Some(match at.elapsed() < OLD {
            true => ready.unwrap_or(Readiness::Waiting),
            false => Readiness::Old,
        })
    }

    /// Whether backups are told that this engine holds back and listens.
    pub(crate) fn listens(&self, on: bool) {
        self.shared.listens.store(on, Ordering::SeqCst);
    }

    /// Put out all backups and forget what was published, so that they come
    /// again and say anew whether they have the light. Nothing goes to them
    /// before the next [`Offering::publish`] with a show.
    pub(crate) fn start_over(&self) {
        let mut latest = lock(&self.shared.latest);
        (latest.show, latest.live, latest.check) = Default::default();
        drop(latest);
        let mut backups = lock(&self.shared.backups);
        for backup in backups.drain(..) {
            let _ = backup.stream.shutdown(Shutdown::Both);
        }
        *lock(&self.shared.taken) = None;
        *lock(&self.shared.unheard) = None;
    }

    /// Why one that may have the light was not heard lately, if one was not.
    pub(crate) fn unheard(&self) -> Option<Unheard> {
        let unheard = *lock(&self.shared.unheard);
        unheard.and_then(|(at, why)| (at.elapsed() < TAKEN_HEARD).then_some(why))
    }

    /// Whether the backup that sends and is there has the light. `None` without
    /// one. It has it if it said so on any of its connections.
    pub(crate) fn light(&self) -> Option<bool> {
        let backups = lock(&self.shared.backups);
        let sends = backups.iter().filter(|b| b.sends.is_some() && b.there());
        sends.map(|b| b.light).reduce(|a, b| a || b)
    }

    /// Whether a computer that has taken over was heard lately.
    pub(crate) fn taken(&self) -> bool {
        lock(&self.shared.taken).is_some_and(|at| at.elapsed() < TAKEN_HEARD)
    }

    /// Ask the backup that has the light for its state. It is not checked here.
    pub(crate) fn fetch(&self, wait: Duration) -> Result<Given, String> {
        let (tx, rx) = mpsc::channel();
        // All its connections, as one of them may be dead. The first answer
        // counts.
        let asked: Vec<(u64, Arc<Mutex<Heard>>)> = {
            let backups = lock(&self.shared.backups);
            let live = || backups.iter().filter(|b| b.sends.is_some() && b.there());
            if !live().any(|b| b.light) {
                return Err("no backup that has the light is heard".into());
            }
            live().map(|b| (b.id, b.heard.clone())).collect()
        };
        let mut latest = lock(&self.shared.latest);
        let question = latest.give.0 + 1;
        // Before it is asked, so that no answer comes too early.
        for (_, heard) in &asked {
            let mut heard = lock(heard);
            (heard.wanted, heard.question) = (Some(tx.clone()), question);
        }
        drop(tx);
        latest.give = (question, asked.iter().map(|(id, _)| *id).collect());
        drop(latest);
        self.shared.new.notify_all();
        let line = rx.recv_timeout(wait);
        for (_, heard) in &asked {
            lock(heard).wanted = None;
        }
        let line = line.map_err(|_| "the backup did not give its state")?;
        let answer: Result<Given, String> = decode(&line)?;
        answer.map_err(|why| {
            // Words of another computer, on a terminal.
            let why: String = why.chars().filter(|c| !c.is_control()).take(200).collect();
            format!("the backup cannot give its state: {why}")
        })
    }

    /// What is sent at a moment of the state that was published last.
    pub fn check(&self, check: Check) {
        let _ = self.states.send(Publish::Check(check));
    }

    /// The state of one moment, with the show if that has changed. It only
    /// hands it over, so it is quick.
    pub fn publish(&self, show: Option<Loaded>, live: Live) {
        let _ = self.states.send(Publish::State(show, Box::new(live)));
    }

    /// The show file of the desk, as a JSON string.
    pub fn file(&self, json: &str) {
        let mut latest = lock(&self.shared.latest);
        latest.file = (latest.file.0 + 1, json.into());
        drop(latest);
        self.shared.new.notify_all();
    }

    /// Which timelines the desk plays, as a JSON string.
    pub fn playing(&self, json: &str) {
        let mut latest = lock(&self.shared.latest);
        latest.playing = (latest.playing.0 + 1, json.into());
        drop(latest);
        self.shared.new.notify_all();
    }
}

impl Drop for Offering {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        for backup in lock(&self.shared.backups).iter() {
            let _ = backup.stream.shutdown(Shutdown::Both);
        }
        self.shared.new.notify_all();
        // Wakes the threads that wait for the next one.
        for address in [Some(self.address), self.second].into_iter().flatten() {
            let _ = TcpStream::connect_timeout(&address, Duration::from_millis(200));
        }
    }
}

impl Shared {
    fn note(&self, why: Unheard) {
        *lock(&self.unheard) = Some((Instant::now(), why));
    }

    fn put(&self, show: Option<Loaded>, live: &Live) {
        let show = match show.map(|s| encode(&s.edit())) {
            Some(Ok(text)) => Some(text),
            // Without it, the live state would not fit.
            Some(Err(_)) => return,
            None => None,
        };
        let Ok(live) = encode(live) else { return };
        let mut latest = lock(&self.latest);
        if let Some(show) = show {
            latest.show = (latest.show.0 + 1, show.into());
        }
        latest.live = (latest.live.0 + 1, live.into());
        latest.seq += 1;
        latest.check.1 = "".into();
        drop(latest);
        self.new.notify_all();
    }

    fn put_check(&self, check: &Check) {
        let Ok(check) = encode(check) else { return };
        let mut latest = lock(&self.latest);
        latest.check = (latest.check.0 + 1, check.into());
        drop(latest);
        self.new.notify_all();
    }

    /// Send all that is new to one backup until that fails.
    fn serve(&self, stream: &TcpStream, id: u64, twin: bool) -> io::Result<()> {
        // Not what was asked of an earlier one.
        let mut got = Got {
            give: lock(&self.latest).give.0,
            ..Got::default()
        };
        let mut clock: Option<Instant> = None;
        while !self.closed.load(Ordering::SeqCst) {
            if clock.is_none_or(|at| at.elapsed() >= CLOCK) {
                clock = Some(Instant::now());
                let line = format!("{{\"Clock\":{}}}\n", (self.clock)());
                send(stream, &[&line])?;
            }
            let wait = CLOCK.saturating_sub(clock.map_or(CLOCK, |at| at.elapsed()));
            let latest = lock(&self.latest);
            let waited = self.new.wait_timeout_while(latest, wait, |l| {
                // Nothing before the first state, also not the show file.
                let new = l.show.0 > got.show
                    || l.live.0 > got.live
                    || l.file.0 > got.file
                    || l.playing.0 > got.playing
                    || l.check.0 > got.check;
                let asked = l.give.0 > got.give && l.give.1.contains(&id);
                !(l.show.0 > 0 && new || asked) && !self.closed.load(Ordering::SeqCst)
            });
            let latest = waited.unwrap_or_else(PoisonError::into_inner).0;
            let show = (latest.show.0 > got.show).then(|| latest.show.1.clone());
            let live = (latest.show.0 > 0 && latest.live.0 > got.live).then(|| latest.live.clone());
            let file = (latest.show.0 > 0 && latest.file.0 > got.file).then(|| latest.file.clone());
            let playing = (latest.show.0 > 0 && latest.playing.0 > got.playing)
                .then(|| latest.playing.clone());
            // With the state that it is of, or after it.
            let check =
                (latest.show.0 > 0 && latest.check.0 > got.check).then(|| latest.check.clone());
            got.show = latest.show.0;
            let asked = latest.give.0 > got.give && latest.give.1.contains(&id);
            let seq = latest.seq;
            let question = latest.give.0;
            got.give = question;
            drop(latest);
            // Before a line, for one that has two connections.
            let count = |n: u64| match twin {
                true => send(stream, &[&format!("{{\"Seq\":{n}}}\n")]),
                false => Ok(()),
            };
            if asked {
                count(question)?;
                send(stream, &["\"Give\"\n"])?;
            }
            if live.is_some() {
                count(seq)?;
            }
            match (show, live) {
                (Some(show), Some((count, live))) => {
                    got.live = count;
                    let parts = ["{\"State\":{\"show\":", &show, ",\"live\":", &live, "}}\n"];
                    send(stream, &parts)?;
                }
                (None, Some((count, live))) => {
                    got.live = count;
                    send(stream, &["{\"Live\":", &live, "}\n"])?;
                }
                _ => {}
            }
            if let Some((n, check)) = check {
                got.check = n;
                if !check.is_empty() {
                    count(seq)?;
                    send(stream, &["{\"Check\":", &check, "}\n"])?;
                }
            }
            if let Some((n, file)) = file {
                got.file = n;
                count(n)?;
                send(stream, &["{\"File\":", &file, "}\n"])?;
            }
            if let Some((n, playing)) = playing {
                got.playing = n;
                count(n)?;
                send(stream, &["{\"Playing\":", &playing, "}\n"])?;
            }
        }
        Ok(())
    }
}

/// One line, in parts.
fn send(mut stream: &TcpStream, parts: &[&str]) -> io::Result<()> {
    let start = Instant::now();
    for part in parts {
        let mut rest = part.as_bytes();
        while !rest.is_empty() {
            if start.elapsed() > LINE_TIME {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match stream.write(rest)? {
                0 => return Err(io::ErrorKind::WriteZero.into()),
                n => rest = &rest[n..],
            }
        }
    }
    Ok(())
}

fn accept(
    shared: &Arc<Shared>,
    mut listener: Option<TcpListener>,
    address: SocketAddr,
    bound: &AtomicBool,
    network: usize,
) {
    let mut id = 0;
    while !shared.closed.load(Ordering::SeqCst) {
        let Some(open) = &listener else {
            listener = listen(address).ok();
            bound.store(listener.is_some(), Ordering::SeqCst);
            if listener.is_none() {
                std::thread::sleep(Duration::from_secs(1));
            }
            continue;
        };
        let Ok((stream, from)) = open.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if shared.closed.load(Ordering::SeqCst) {
            return;
        }
        let from = from.ip();
        let Ok(copy) = stream.try_clone() else {
            continue;
        };
        id += 1;
        let mut full = false;
        {
            let mut pending = lock(&shared.pending);
            if pending.iter().filter(|p| p.from == from).count() >= MAX_PENDING_FROM {
                drop(pending);
                std::thread::sleep(AFTER_FULL);
                continue;
            }
            if pending.len() >= MAX_PENDING {
                if let Some(oldest) = pending.pop_front() {
                    let _ = oldest.stream.shutdown(Shutdown::Both);
                    full = true;
                }
            }
            pending.push_back(Pending {
                id,
                from,
                stream: copy,
            });
        }
        let worker = shared.clone();
        let spawned =
            std::thread::Builder::new().spawn(move || backup(&worker, stream, id, network));
        if spawned.is_err() {
            release(shared, id);
        }
        if full {
            std::thread::sleep(AFTER_FULL);
        }
    }
}

/// It is not pending any more. `false` if it has been put out before.
fn release(shared: &Shared, id: u64) -> bool {
    let mut pending = lock(&shared.pending);
    let at = pending.iter().position(|p| p.id == id);
    at.map(|at| pending.remove(at)).is_some()
}

fn backup(shared: &Shared, stream: TcpStream, id: u64, network: usize) {
    let proven = prove(shared, &stream);
    // One that was put out must not put out a backup.
    let there = release(shared, id);
    let Ok((hello, main, said)) = proven else {
        return;
    };
    if !there || stream.set_write_timeout(Some(STALL)).is_err() {
        return;
    }
    let Ok(copy) = stream.try_clone() else { return };
    let sends = hello.sends.is_some();
    let heard = Arc::new(Mutex::new(Heard {
        at: Instant::now(),
        ready: None,
        wanted: None,
        question: 0,
    }));
    let twin = hello.twin.is_some();
    let refused = match said.taken {
        true => {
            *lock(&shared.taken) = Some(Instant::now());
            Some("this computer has taken over")
        }
        false => {
            let follows = Follows {
                id,
                stream: copy,
                sends: hello.sends,
                light: sends && said.light,
                network,
                twin: hello.twin,
                heard: heard.clone(),
            };
            let refused = let_in(shared, follows).err();
            if refused.is_some() && sends && said.light {
                shared.note(Unheard::Key);
            }
            refused
        }
    };
    let proof = MainProof {
        proof: proof_of(&shared.key, "main", &hello.nonce, &main),
        priority: shared.priority,
        refused: refused.map(String::from),
        listens: shared.listens.load(Ordering::SeqCst),
        // Not with a refusal, which would make the line too long.
        run: (twin && refused.is_none()).then(|| shared.run.clone()),
    };
    let told = refused.is_none();
    let written = encode(&proof).map(|line| (&stream).write_all((line + "\n").as_bytes()));
    if told && matches!(written, Ok(Ok(()))) {
        if let Some(from) = stream.try_clone().ok().filter(|_| sends) {
            // It ends with the connection.
            let _ = std::thread::Builder::new().spawn(move || hear(&from, &heard, twin));
        }
        let _ = shared.serve(&stream, id, twin);
    }
    let _ = stream.shutdown(Shutdown::Both);
    lock(&shared.backups).retain(|other| other.id != id);
}

/// Note when something comes from a backup that sends, and the last of what it
/// says of itself. All else in it is nothing but a sign that it is there, but
/// for a line with its state once that has been asked for. A `twin` says which
/// question it answers, so that a late answer is not taken for a new one.
fn hear(mut from: &TcpStream, heard: &Mutex<Heard>, twin: bool) {
    if from.set_read_timeout(None).is_err() {
        return;
    }
    let mut buffer = [0; 4096];
    let mut line = Vec::new();
    while let Ok(n @ 1..) = from.read(&mut buffer) {
        let mut heard = lock(heard);
        heard.at = Instant::now();
        if heard.wanted.is_none() && !twin {
            line.clear();
            let ready = buffer[..n]
                .iter()
                .rev()
                .find_map(|&b| Readiness::from_code(b));
            heard.ready = ready.or(heard.ready);
            continue;
        }
        for &byte in &buffer[..n] {
            if byte != b'\n' {
                if line.len() >= MAX_GIVEN {
                    let _ = from.shutdown(Shutdown::Both);
                    return;
                }
                line.push(byte);
                continue;
            }
            let whole = std::mem::take(&mut line);
            let tagged = whole.first() == Some(&b'#');
            if tagged || whole.first() == Some(&b'{') {
                let text = String::from_utf8(whole).ok();
                let text = text.and_then(|text| match twin {
                    false => Some(text),
                    true => {
                        let (number, answer) = text.strip_prefix('#')?.split_once(' ')?;
                        (number.parse() == Ok(heard.question)).then(|| answer.to_string())
                    }
                });
                if let Some(text) = text {
                    if let Some(to) = heard.wanted.take() {
                        let _ = to.send(text);
                    }
                }
            } else {
                let ready = whole.first().and_then(|&b| Readiness::from_code(b));
                heard.ready = ready.or(heard.ready);
            }
        }
    }
}

/// Add it to the backups, unless it sends and another one does.
fn let_in(shared: &Shared, new: Follows) -> Result<(), &'static str> {
    let mut backups = lock(&shared.backups);
    if let Some(who) = &new.sends {
        let there = |b: &Follows| {
            b.sends.as_ref().is_some_and(|other| other != who)
                && lock(&b.heard).at.elapsed() < SILENT
        };
        if backups.iter().any(there) {
            return Err(ONE_SENDS);
        }
    }
    // The same one again, or one that sends and has fallen silent. The other
    // connection of the same one stays.
    let path = |b: &Follows| b.twin.as_ref().map(|t| t.path);
    backups.retain(|b| {
        let same = b.who().is_some() && b.who() == new.who();
        let other_path = path(b).zip(path(&new)).is_some_and(|(a, b)| a != b);
        let another_sender = new.sends.is_some() && b.sends.is_some() && b.sends != new.sends;
        let old = same && !other_path && b.sends.is_some() == new.sends.is_some() || another_sender;
        if old {
            let _ = b.stream.shutdown(Shutdown::Both);
        }
        !old
    });
    // One that lost the network may not be found out for a long time. The one
    // that sends stays, so that no second one can get its place.
    while backups.len() >= MAX_BACKUPS * shared.networks.load(Ordering::SeqCst) {
        let oldest = backups.iter().position(|b| b.sends.is_none());
        let Some(old) = oldest.and_then(|at| backups.remove(at)) else {
            break;
        };
        let _ = old.stream.shutdown(Shutdown::Both);
    }
    backups.push_back(new);
    Ok(())
}

/// Let the one that connected show that it has the key. Returns what it said
/// the number that it has answered, for the proof of this side, and its proof.
fn prove(
    shared: &Shared,
    mut stream: &TcpStream,
) -> Result<(BackupHello, String, BackupProof), String> {
    let failed = |e: io::Error| e.to_string();
    let until = Instant::now() + PROVE;
    stream.set_nodelay(true).map_err(failed)?;
    stream.set_write_timeout(Some(PROVE)).map_err(failed)?;
    // With room for what a backup that sends says of itself.
    let hello: BackupHello = decode(&short_line(stream, until)?)?;
    let main = nonce()?;
    let challenge = MainChallenge {
        lumora: VERSION,
        nonce: main.clone(),
    };
    let challenge = encode(&challenge)? + "\n";
    stream.write_all(challenge.as_bytes()).map_err(failed)?;
    if hello.lumora != VERSION || hello.nonce.len() != main.len() {
        // It ends here, so it cannot say whether it has the light.
        if hello.sends.is_some() {
            shared.note(Unheard::Version);
        }
        return Err("it is from another version of Lumora".into());
    }
    let proof: BackupProof = decode(&short_line(stream, until)?)?;
    if !same(
        &proof.proof,
        &proof_of(&shared.key, "backup", &hello.nonce, &main),
    ) {
        // What it says cannot be trusted, but the light is more than that.
        if proof.light || proof.taken {
            shared.note(Unheard::Key);
        }
        return Err("wrong key".into());
    }
    Ok((hello, main, proof))
}

/// A line of at most [`MAX_PROOF_LINE`] bytes that is there before `until`.
/// Nothing after it is read.
pub(crate) fn short_line(mut stream: &TcpStream, until: Instant) -> Result<String, String> {
    let mut line = Vec::new();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || line.len() >= MAX_PROOF_LINE {
            return Err("no answer in time, or too long a one".into());
        }
        stream
            .set_read_timeout(Some(left))
            .map_err(|e| e.to_string())?;
        let mut byte = [0];
        match stream.read(&mut byte) {
            Ok(0) => return Err("it hung up".into()),
            Ok(_) if byte[0] == b'\n' => return String::from_utf8(line).map_err(|e| e.to_string()),
            Ok(_) => line.push(byte[0]),
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A number that is used once, from the secure source of the system.
pub(crate) fn nonce() -> Result<String, String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("the system gives no random number: {e}"))?;
    Ok(hex(&bytes))
}

/// What `side` answers to show that it has the key. Both nonces are of the same
/// length, so they cannot run into each other.
pub(crate) fn proof_of(key: &str, side: &str, backup: &str, main: &str) -> String {
    let message = format!("lumora {side} {backup} {main}");
    hex(&hmac(key.as_bytes(), message.as_bytes()))
}

/// Without ending early, so that the time tells nothing.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let differ = a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && std::hint::black_box(differ) == 0
}

/// HMAC with SHA-256, RFC 2104.
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0; 64];
    match key.len() > block.len() {
        true => block[..32].copy_from_slice(&sha256(key)),
        false => block[..key.len()].copy_from_slice(key),
    }
    let mut inner: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    inner.extend(message);
    let mut outer: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();
    outer.extend(sha256(&inner));
    sha256(&outer)
}

/// FIPS 180-4.
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend((data.len() as u64 * 8).to_be_bytes());
    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for (&k, &w) in K.iter().zip(&w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choose)
                .wrapping_add(k)
                .wrapping_add(w);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let most = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(most);
            (h, g, f, e) = (g, f, e, d.wrapping_add(t1));
            (d, c, b, a) = (c, b, a, t1.wrapping_add(t2));
        }
        for (all, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *all = all.wrapping_add(new);
        }
    }
    let mut out = [0; 32];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *bytes = word.to_be_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_give_the_published_values() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(hex(&sha256(b"abc")), abc);
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(hex(&sha256(b"")), empty);
        // Two blocks.
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        let two = "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";
        assert_eq!(hex(&sha256(long)), two);
        // RFC 4231, cases 2 and 6.
        let short = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";
        assert_eq!(hex(&hmac(b"Jefe", b"what do ya want for nothing?")), short);
        let long = "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54";
        let message = b"Test Using Larger Than Block-Size Key - Hash Key First";
        assert_eq!(hex(&hmac(&[0xaa; 131], message)), long);
    }

    #[test]
    fn only_the_whole_key_is_the_same() {
        assert!(same("abcd", "abcd"));
        for other in ["", "abc", "abcde", "abce", "xbcd"] {
            assert!(!same("abcd", other), "{other}");
        }
    }

    #[test]
    fn a_late_answer_is_not_taken_for_a_new_one_and_a_lost_one_is_not_waited_for() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut to = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let from = listener.accept().unwrap().0;
        let (tx, rx) = mpsc::channel();
        // The answer to the first question never comes, and that to the second
        // only after the third.
        let heard = Mutex::new(Heard {
            at: Instant::now(),
            ready: None,
            wanted: Some(tx),
            question: 3,
        });
        to.write_all(b"#2 {old}\n1\n#3 {new}\n").unwrap();
        drop(to);
        hear(&from, &heard, true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["{new}"]);
        assert_eq!(lock(&heard).ready, Readiness::from_code(b'1'));
    }
}
