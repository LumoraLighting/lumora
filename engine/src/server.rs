//! The engine as a program: a [`Stage`] at a fixed rate, controlled by a desk
//! and by the plugins that the desk lets in.
//!
//! Messages are read and written in threads of their own. Between two frames
//! the main loop only does what they say, so neither a slow client nor one that
//! goes away can hold up the light. All plugins together get a [`SHARE`] of
//! that time, and the desk goes before them.
//!
//! It is the worker of a [`crate::guard`], which it tells what it does, so that
//! another one can go on after a crash. A thread of its own writes that.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::awake::Moment;
use crate::guard::{Held, Start, CONFIG, HELD, PARTS};
use crate::news::{Board, Snapshot};
use crate::offer::{self, Offering, Unheard};
use crate::output;
use crate::stage::{Live, Loaded, Stage, Transfer};
use crate::wire::{
    decode, encode, persistent_settings, Address, Answer, Ask, Check, Config, Do, Edit, Follow,
    Given, Hello, Line, Network, Networks, Offer, Plugin, Plugins, Request, Rights, SetBatch,
    Settings, Standby, Welcome, PLUGINS_FROM, VERSION,
};

/// Longer than any [`Hello`].
const MAX_HELLO: u64 = 4096;
/// A connection must say who it is within this time.
const HELLO_TIME: Duration = Duration::from_secs(2);
/// An engine that no client has found by then ends.
const ALONE: Duration = Duration::from_secs(10);

/// The longest request of a plugin.
const MAX_LINE: u64 = 256 * 1024;
/// Larger frames are staged outside the time-critical engine loop. This is a
/// hard per-connection cap, not a real-time throughput guarantee.
const MAX_BATCH_ROWS: usize = 32_768;
const MAX_BATCH_BYTES: usize = 2 * 1024 * 1024;
const BATCH_TIME: Duration = Duration::from_secs(2);
/// The longest [`Request::Show`].
const MAX_SHOW: usize = 64 * 1024;
const MAX_PLUGINS: usize = 16;
/// Plugins get one part in this many of the time.
const SHARE: u32 = 4;
/// Nothing for a plugin is begun this close to a frame.
const CLEAR: Duration = Duration::from_millis(3);

/// How long an engine that offers its state listens for a backup before it
/// sends.
const LISTEN: Duration = Duration::from_secs(5);
/// One that has not run for longer than this listens again.
const STALL: Duration = Duration::from_secs(2);
/// For a backup to give its state. Less than a client waits for an answer.
const GIVE: Duration = Duration::from_secs(3);

/// A wait, which tests can make another one in builds with debug assertions.
fn wait_of(name: &str, usual: Duration) -> Duration {
    let set = std::env::var(name).ok().filter(|_| cfg!(debug_assertions));
    set.and_then(|ms| ms.parse().ok())
        .map_or(usual, Duration::from_millis)
}

/// How often the guard hears that all is well.
const ALIVE: Duration = Duration::from_millis(250);
/// Changes go to the guard at most this often.
const KEEP_US: i64 = 100_000;
/// How often backups get what is sent, to compare with.
const CHECK_US: i64 = 1_000_000;
/// Effects drift from where they were kept while their speed fades.
const EFFECTS_US: i64 = 5_000_000;

type Result_<T> = Result<T, String>;
type Reply = Sender<Result_<Answer>>;

enum Event {
    /// From the desk, or the plugin with this number and name.
    Request(Option<(u64, String)>, Request, Reply),
    /// [`Request::MainTake`], with what the backup gave.
    MainTake(bool, Result_<Given>, Reply),
    /// The desk has gone.
    Gone,
    /// The plugin with this number has gone.
    Left(u64),
}

fn random() -> [u8; 16] {
    let random = || u128::from(RandomState::new().build_hasher().finish());
    (random() << 64 | random()).to_be_bytes()
}

pub(crate) fn key() -> String {
    random().iter().map(|b| format!("{b:02x}")).collect()
}

/// A random version 4 UUID, new for each run.
pub(crate) fn cid() -> [u8; 16] {
    let mut out = random();
    out[6] = out[6] & 0x0F | 0x40;
    out[8] = out[8] & 0x3F | 0x80;
    out
}

/// One line for the guard. When that is gone, the light goes out soon anyway.
fn tell(kind: u8, message: &impl serde::Serialize) {
    if let Ok(text) = encode(message) {
        tell_text(kind, &text);
    }
}

fn tell_text(kind: u8, text: &str) {
    let mut line = Vec::with_capacity(text.len() + 2);
    line.push(kind);
    line.extend(text.as_bytes());
    line.push(b'\n');
    let mut out = io::stdout().lock();
    let _ = out.write_all(&line).and_then(|_| out.flush());
}

type Begin = (Start, Option<Edit>, Option<Live>, Vec<Kept>, Option<String>);

/// Whether an engine that starts so holds back what it would send: one that
/// offers its state does at its start, after it has not run for a while, and
/// for as long as the one before it did.
fn gate_of(start: &Start) -> Held {
    let config = &start.config;
    if config.backup || config.offer.is_none() || config.send.is_none() {
        return Held::No;
    }
    let stall = wait_of("LUMORA_STALL_MS", STALL).as_micros();
    match &start.resume {
        None => Held::Listens,
        Some(r) if r.held != Held::No => r.held,
        Some(r) if u128::try_from(r.silent_us).unwrap_or(0) > stall => Held::Listens,
        Some(_) => Held::No,
    }
}

/// What [`crate::guard`] gives on standard input. A part that cannot be read is
/// left out: the light goes before it.
fn begin() -> Result_<Begin> {
    let mut input = io::stdin().lock();
    let mut line = || {
        let mut line = String::new();
        input.read_line(&mut line).map_err(|e| e.to_string())?;
        Ok::<String, String>(line)
    };
    let start = decode(&line()?)?;
    let parts = [line()?, line()?, line()?, line()?];
    Ok((
        start,
        decode(&parts[0]).ok(),
        decode(&parts[1]).ok(),
        decode(&parts[2]).unwrap_or_default(),
        decode(&parts[3]).ok(),
    ))
}

/// Be the worker of a [`crate::guard`].
pub fn main() -> ExitCode {
    let started = begin().and_then(|(start, show, live, plugins, show_file)| {
        let file = start.config.file.clone();
        let old = start.resume.is_some();
        let mut engine = Engine::open(start)?;
        engine.plugins = plugins;
        engine.show_file = show_file;
        engine.resume(show, live);
        // Last, so that whoever finds it can use it.
        if let Some(file) = file {
            let there = read_address(&file).as_ref() == Some(&engine.address);
            let written = match old {
                true if there => Ok(()),
                true => crate::client::write(&file, &engine.address),
                false => write_address(&file, &engine.address)
                    .map_err(|e| format!("{}: {e}", file.display())),
            };
            written?;
        }
        Ok(engine)
    });
    match started {
        Ok(engine) => {
            tell(b'a', &engine.address.port);
            engine.run();
            ExitCode::SUCCESS
        }
        Err(e) => {
            tell_text(b'e', &e.replace('\n', " "));
            ExitCode::FAILURE
        }
    }
}

/// A plugin that is let in, for the next worker.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Kept {
    id: u64,
    key: String,
    plugin: Plugin,
    #[serde(default)]
    settings: Settings,
}

struct Engine {
    cid: [u8; 16],
    output_lock: Option<std::fs::File>,
    keep_output: Option<PathBuf>,
    output_sequence: u32,
    config: Config,
    stage: Stage,
    listener: TcpListener,
    address: Address,
    /// Its time at the start.
    from_us: i64,
    /// Whether it goes on for another one.
    old: bool,
    /// Whether it has a show.
    loaded: bool,
    plugins: Vec<Kept>,
    /// Where backups are let in, if they are, and the listener for them.
    offer: Option<(Offer, Option<TcpListener>)>,
    /// And that for [`crate::wire::Config::second_offer`].
    second_offer: Option<(SocketAddr, Option<TcpListener>)>,
    /// The show file of the desk, for backups.
    show_file: Option<String>,
    /// The output of a backup until it has a state to send.
    held: Option<output::Output>,
    /// The show of the main computer, for a backup.
    main_show: Option<Edit>,
    /// The clock of this engine less that of the main computer, as of the last
    /// state that was taken over.
    main_offset_us: Option<i64>,
    /// Whether it holds back what it sends, and why.
    gate: Held,
    /// When it has listened for long enough.
    until: Instant,
    standby: Standby,
}

/// Serialize page activation with another desk starting a persistent sender.
/// The lock has no contents, and is automatically released on process exit.
pub fn claim_output(home: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("output.lock"))
        .map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|_| "Another Lumora is already sending. Stop it first.".to_string())?;
    Ok(lock)
}

fn output_home() -> Result_<PathBuf> {
    std::env::var_os("LUMORA_HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "No Lumora home for switching output".to_string())
}

impl Engine {
    fn open(start: Start) -> Result_<Engine> {
        let gate = gate_of(&start);
        let config = start.config;
        if !(1..=44).contains(&config.rate) {
            return Err("the rate goes from 1 to 44".into());
        }
        let mut stage = Stage::new()?;
        let mut held = None;
        if let Some(send) = &config.send {
            // There are no units yet, but it must have a universe to begin with.
            let mut to = output::Config::new(send.interface, vec![1], start.cid);
            if let Some(unicast) = send.to {
                to.destination = output::Destination::Unicast(unicast);
            }
            to.second = send.second;
            to.priority = send.priority.into();
            to.sequence = start.resume.as_ref().map_or(0, |r| r.sequence);
            to.sacn_only = config.backup;
            let output = output::Output::new(to).map_err(|e| e.to_string())?;
            match config.backup || gate != Held::No {
                true => held = Some(output),
                false => stage.attach(output)?,
            }
        }
        let bind = |port| TcpListener::bind((Ipv4Addr::LOCALHOST, port));
        // The same port again, so that everybody finds it.
        let old = start.resume.as_ref().map(|r| r.port);
        let listener = (0..20).find_map(|n| {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            bind(old?).ok()
        });
        let listener = listener.map_or_else(|| bind(0), Ok);
        let listener = listener.map_err(|e| e.to_string())?;
        // One that goes on for another does so without backups rather than
        // not at all, and tries again later.
        // Backups get in if one of two addresses can be had. The other is tried
        // again later.
        let first = config.offer.as_ref().map(|o| offer::listen(o.address));
        let second = config.second_offer.filter(|_| first.is_some());
        let second = second.map(|address| (address, offer::listen(address)));
        if let Some(Err(e)) = &first {
            if start.resume.is_none() && !matches!(second, Some((_, Ok(_)))) {
                return Err(e.clone());
            }
        }
        let offer = config.offer.clone().zip(first.map(Result::ok));
        let second_offer = second.map(|(address, listener)| (address, listener.ok()));
        let address = Address {
            port: listener.local_addr().map_err(|e| e.to_string())?.port(),
            key: start.key,
            pid: start.pid,
        };
        Ok(Engine {
            cid: start.cid,
            output_lock: None,
            keep_output: None,
            output_sequence: 0,
            config,
            stage,
            listener,
            address,
            from_us: start.resume.as_ref().map_or(0, |r| r.now_us),
            old: start.resume.is_some(),
            loaded: false,
            plugins: Vec::new(),
            offer,
            second_offer,
            show_file: None,
            held,
            main_show: None,
            main_offset_us: None,
            gate,
            until: Instant::now(),
            standby: match gate {
                Held::No => Standby::Sends,
                Held::Listens => Standby::Listens,
                Held::Waits => Standby::WaitsAlone,
            },
        })
    }

    /// As far as it can: with half of it there is still an engine that can be
    /// told what to do.
    fn resume(&mut self, show: Option<Edit>, live: Option<Live>) {
        let Some(show) = show else { return };
        let done = self.stage.act(Do::Edit(Box::new(show)), 0);
        self.loaded = done.is_ok();
        // A backup keeps the name of what it follows.
        if let Some(show) = self.stage.show().filter(|_| !self.config.backup) {
            self.config.show = show.to_string();
        }
        if let Some(live) = live.filter(|_| self.loaded) {
            self.from_us = self.from_us.max(live.last_us());
            // Without it, a backup waits for the desk and sends nothing.
            if self.stage.resume(live).is_ok() && self.gate == Held::No {
                let _ = self.send_held(self.from_us);
            }
        }
    }

    /// Begin to send, if that has waited for a state. Not before a frame of it
    /// could be made, so that a backup never takes over with a black one.
    fn send_held(&mut self, now_us: i64) -> Result_<()> {
        if self.held.is_none() {
            return Ok(());
        }
        self.stage.tick(now_us)?;
        let Some(output) = self.held.take() else {
            return Ok(());
        };
        self.stage.try_attach(output).map_err(|(output, why)| {
            // For the next time.
            self.held = Some(*output);
            why
        })
    }

    /// See [`Request::TakeOver`].
    fn take_over(
        &mut self,
        show: Option<Box<Edit>>,
        live: &str,
        main_us: i64,
        now_us: i64,
    ) -> Result_<Answer> {
        let new = show.map(|s| *s);
        let show = new.as_ref().or(self.main_show.as_ref());
        let offset_us = now_us.checked_sub(main_us).ok_or("the clock is wrong")?;
        let transfer = Transfer {
            show: show.ok_or("there is no show yet")?.clone(),
            live: decode(live)?,
            offset_us,
        };
        self.stage.take_over(transfer, now_us)?;
        self.main_offset_us = Some(offset_us);
        self.main_show = new.or(self.main_show.take());
        self.send_held(now_us)?;
        Ok(Answer::Done)
    }

    /// Whether this is an engine that listens before it sends.
    fn gated(&self) -> bool {
        !self.config.backup && self.config.offer.is_some() && self.config.send.is_some()
    }

    fn set_gate(&mut self, gate: Held) {
        self.gate = gate;
        tell(HELD, &gate);
    }

    /// Hold back and listen, as it may be that a backup has the light now.
    fn hold(&mut self, offering: &Offering) {
        if self.held.is_none() {
            self.held = self.stage.detach();
        }
        offering.listens(true);
        offering.start_over();
        if self.gate != Held::Waits {
            self.standby = Standby::Listens;
            self.until = Instant::now() + wait_of("LUMORA_LISTEN_MS", LISTEN);
            self.set_gate(Held::Listens);
        }
    }

    fn open_gate(&mut self, how: Standby, offering: &Offering) {
        self.standby = how;
        offering.listens(false);
        self.set_gate(Held::No);
    }

    /// Between frames: decide what the backup that is there means.
    fn listen(&mut self, offering: &Offering) {
        let (taken, light) = match self.gate {
            Held::No => return,
            _ => (offering.taken(), offering.light()),
        };
        let waits = match (taken, light, offering.unheard()) {
            (true, ..) => Standby::WaitsTaken,
            (_, Some(true), _) => Standby::Waits,
            (.., Some(Unheard::Key)) => Standby::WaitsKey,
            (.., Some(Unheard::Version)) => Standby::WaitsVersion,
            (_, Some(false), None) => Standby::WaitsBeside,
            (_, None, None) => Standby::WaitsAlone,
        };
        match (self.gate, waits) {
            (Held::Waits, _) => self.standby = waits,
            (
                _,
                Standby::Waits | Standby::WaitsTaken | Standby::WaitsKey | Standby::WaitsVersion,
            ) => {
                self.standby = waits;
                self.set_gate(Held::Waits);
            }
            (_, Standby::WaitsBeside) => self.open_gate(Standby::NotTheirs, offering),
            _ if Instant::now() >= self.until => self.open_gate(Standby::NoneHeard, offering),
            _ => {}
        }
    }

    /// See [`Request::MainTake`]. One that fails leaves it waiting.
    fn main_take(
        &mut self,
        anyway: bool,
        given: Result_<Given>,
        offering: &Offering,
        now_us: i64,
    ) -> Result_<Answer> {
        match self.gate {
            Held::No => {
                return Err("this computer does not wait, so there is nothing to take".into())
            }
            Held::Listens => return Err("still listening for a backup, try again".into()),
            Held::Waits => {}
        }
        let taken = given.and_then(|given| {
            let live: Live = decode(&given.live)?;
            let differs = self.stage.differs(&given.show, &live);
            if !differs.is_empty() && !anyway {
                let differs = differs.join(", ");
                return Err(format!(
                    "the show here is not that of the backup: {differs} differ, so the light can change"
                ));
            }
            let transfer = Transfer {
                show: *given.show,
                live,
                offset_us: given.offset_us,
            };
            self.stage.take_over(transfer, now_us)
        });
        let answer = match taken {
            Ok(()) => Answer::Done,
            Err(why) if anyway => Answer::Alone(why),
            Err(why) => {
                return Err(format!(
                    "{why}. main take anyway takes over all the same, and sends what is here if the backup gives nothing"
                ))
            }
        };
        self.send_held(now_us)?;
        self.open_gate(Standby::Taken, offering);
        Ok(answer)
    }

    /// See [`Request::Give`].
    fn give(&self, main_us: i64, now_us: i64) -> Result_<Answer> {
        // An engine that was started again has its state from the guard.
        let state = self.main_show.is_some() || self.old && self.loaded;
        if self.held.is_some() || self.config.send.is_none() || !state {
            return Err("this backup does not send a state".into());
        }
        Ok(Answer::Given(Box::new(Given {
            show: Box::new(self.stage.loaded().edit()),
            live: encode(&self.stage.keep())?,
            offset_us: main_us.checked_sub(now_us).ok_or("the clock is wrong")?,
        })))
    }

    /// See [`Request::Check`]. The moment is moved by the same difference of
    /// the clocks as the state was, so how well that is known does not matter.
    fn check(&self, main: &Check) -> Result_<Answer> {
        let offset = self.main_offset_us.ok_or("there is no state yet")?;
        let at = main.at_us.checked_add(offset).ok_or("the clock is wrong")?;
        let (compared, differ) = main.compare(&self.stage.levels_at(at)?);
        Ok(Answer::Checked { compared, differ })
    }

    /// See [`Request::Take`]. One that fails changes nothing.
    fn take(&mut self, file: Option<PathBuf>, door: &Door) -> Result_<Answer> {
        if !door.loaded.load(Ordering::SeqCst) || self.held.is_some() {
            return Err("there is no state to take over yet".into());
        }
        let mut config = self.config.clone();
        config.backup = false;
        config.file = None;
        if let Some(send) = &mut config.send {
            // It is one under that of the main computer.
            send.priority = send.priority.saturating_add(1);
            let file = file.ok_or("an engine that sends needs a file")?;
            write_address(&file, &self.address).map_err(|e| {
                format!("an engine may already be sending on this computer, --stop-engine ends it: {}: {e}", file.display())
            })?;
            if let Err(e) = self.stage.lead(send.priority) {
                let _ = std::fs::remove_file(&file);
                return Err(e);
            }
            config.file = Some(file);
        }
        // Before the old file goes, so that a crash now leaves it findable.
        tell(CONFIG, &config);
        self.forget();
        door.backup.store(false, Ordering::SeqCst);
        *door.send() = config.send.clone();
        self.config = config;
        Ok(Answer::Done)
    }

    fn change_output(&mut self, send: Option<crate::wire::Send>, door: &Door) -> Result_<Answer> {
        if self.config.file.is_some() || self.config.backup || self.config.offer.is_some() {
            return Err("Use the existing controls for a terminal sender or backup".into());
        }
        if let Some(target) = &send {
            if self.stage.output().is_some() {
                return Err("Stop sending before choosing another card".into());
            }
            let home = output_home()?;
            let lock = claim_output(&home)?;
            if home
                .join("engine.json")
                .try_exists()
                .map_err(|e| e.to_string())?
            {
                return Err("Another Lumora may be sending. Check --stop-engine first.".into());
            }
            let cards = crate::card::addresses();
            for ip in std::iter::once(target.interface).chain(target.second.map(|s| s.interface)) {
                if !(cards.iter().any(|(_, a)| *a == ip)
                    || (cfg!(target_os = "linux")
                        && ip.is_loopback()
                        && crate::card::device_number(ip).is_ok()))
                {
                    return Err(format!("Network card {ip} is unavailable"));
                }
            }
            let mut cfg = output::Config::new(target.interface, vec![1], self.cid);
            cfg.priority = target.priority.into();
            cfg.sequence = self.output_sequence;
            cfg.second = target.second;
            if let Some(to) = target.to {
                cfg.destination = output::Destination::Unicast(to);
            }
            self.stage
                .attach(output::Output::new(cfg).map_err(|e| e.to_string())?)?;
            self.output_lock = Some(lock);
        } else {
            if let Some(mut out) = self.stage.detach() {
                out.stop();
                self.output_sequence = out.sequence();
            }
            self.output_lock = None;
        }
        *door.send() = send.clone();
        self.config.send = send;
        Ok(Answer::Done)
    }

    fn keep_output(&mut self) -> Result_<Answer> {
        if self.output_lock.is_some() {
            let path = output_home()?.join("keep-output");
            // Only a stop signal, never an address or credential.
            if path.try_exists().map_err(|e| e.to_string())? {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
            std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
            self.keep_output = Some(path);
        }
        Ok(Answer::Done)
    }

    /// See [`Ask::Networks`].
    fn networks(&self, offering: Option<&Offering>) -> Networks {
        let Some(send) = &self.config.send else {
            return Networks::default();
        };
        let output = self.stage.output().or(self.held.as_ref());
        let states = output.map(output::Output::networks).unwrap_or_default();
        let cards: Vec<Ipv4Addr> = std::iter::once(send.interface)
            .chain(send.second.map(|s| s.interface))
            .collect();
        // Which card an address that is offered belongs to: the first is for
        // the first card and the second for the second, unless their addresses
        // say otherwise.
        let mut heard = vec![None; cards.len()];
        if let Some(offering) = offering {
            let offered = [Some(offering.address()), offering.second_address()];
            let there = offering.heard();
            for (k, at) in offered.into_iter().enumerate() {
                let Some(at) = at else { continue };
                let is = |n: usize| cards.get(n).is_some_and(|&c| at.ip() == IpAddr::V4(c));
                let n = if is(1 - k) && !is(k) { 1 - k } else { k };
                let n = n.min(cards.len() - 1);
                heard[n] = Some(heard[n] == Some(true) || there[k]);
            }
        }
        let list = cards.iter().zip(states).zip(heard);
        let list = list.map(|((&address, state), heard)| Network {
            address,
            off: state.off,
            works: state.works,
            problem: state.problem,
            failures: state.failures,
            heard,
        });
        Networks {
            sending: self.stage.output().is_some_and(output::Output::is_enabled),
            list: list.collect(),
            restored: output.and_then(|o| o.restored()).map(String::from),
        }
    }

    /// Whether what goes only as Art-Net is sent as that, which a backup does
    /// not do.
    fn artnet_alone(&self) -> bool {
        self.config.send.as_ref().is_some_and(|s| s.to.is_none())
    }

    /// Nobody can find it any more.
    fn forget(&self) {
        if let Some(file) = &self.config.file {
            if read_address(file).as_ref() == Some(&self.address) {
                let _ = std::fs::remove_file(file);
            }
        }
    }

    fn run(mut self) {
        let start = Instant::now();
        let from_us = self.from_us;
        let now_us = move || {
            let since = i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX);
            from_us.saturating_add(since)
        };
        let offering = self.offer.take().and_then(|(offer, listener)| {
            // Only a key that is too short, which the desk does not make.
            let priority = self.config.send.as_ref().map(|s| s.priority);
            let mut offering = Offering::start_sending(&offer, listener, priority, now_us).ok()?;
            if let Some((address, listener)) = self.second_offer.take() {
                offering.also_at(address, listener);
            }
            Some(offering)
        });
        match &offering {
            Some(offering) if self.gate != Held::No => {
                offering.listens(true);
                self.until = Instant::now() + wait_of("LUMORA_LISTEN_MS", LISTEN);
                tell(HELD, &self.gate);
            }
            // Nobody could be heard.
            None => self.gate = Held::No,
            _ => {}
        }
        if let Some(offering) = &offering {
            // Without a show there is nothing that a backup could take over.
            if self.loaded && self.gate == Held::No {
                offering.publish(Some(self.stage.loaded()), self.stage.keep());
            }
            if let Some(file) = self.show_file.take().and_then(|f| encode(&f).ok()) {
                offering.file(&file);
            }
        }
        let (tx, rx) = mpsc::channel();
        let door = Arc::new(Door {
            address: self.address.clone(),
            show: Mutex::new(self.config.show.clone()),
            send: Mutex::new(self.config.send.clone()),
            backup: AtomicBool::new(self.config.backup),
            board: Arc::default(),
            offered: offering
                .as_ref()
                .and(self.config.offer.clone())
                .map(|offer| Offer {
                    address: offering.as_ref().map_or(offer.address, Offering::address),
                    ..offer
                }),
            second_offered: offering.as_ref().and_then(Offering::second_address),
            offering,
            standby: Mutex::new(self.standby),
            taken: AtomicBool::new(false),
            loaded: AtomicBool::new(self.loaded),
            ids: AtomicU64::new(self.plugins.iter().map(|p| p.id + 1).max().unwrap_or(0)),
            plugins: Mutex::new(
                std::mem::take(&mut self.plugins)
                    .into_iter()
                    .map(|mut kept| {
                        kept.settings = persistent_settings(&kept.settings);
                        let name = kept.plugin.name.clone();
                        let (stream, shows) = (None, None);
                        let admitted = Admitted {
                            kept,
                            stream,
                            shows,
                        };
                        (name, admitted)
                    })
                    .collect(),
            ),
        });
        // The guard holds the other end of the input for as long as it is there.
        std::thread::spawn({
            let tx = tx.clone();
            move || {
                let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
                let _ = ask(&tx, None, Request::Do(Do::Stop));
                let _ = tx.send(Event::Gone);
            }
        });
        let guard = Guard::new();
        let listener = self.listener.try_clone();
        let stop_tx = tx.clone();
        std::thread::spawn({
            let door = door.clone();
            move || loop {
                let Ok(listener) = &listener else { return };
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                let (door, tx) = (door.clone(), tx.clone());
                std::thread::spawn(move || door.answer(stream, &tx));
            }
        });

        let mut kept = (0, 0);
        let mut kept_us = from_us;
        let mut checked_us = from_us;
        // The last that was put on the board, and the count of changes then.
        let mut shown: Option<(u64, Snapshot)> = None;
        let period = Duration::from_secs(1) / self.config.rate;
        let mut next = start;
        // One that goes on for another has no desk to wait for.
        let mut alone = !self.old || self.config.file.is_none();
        // Plugins wait here for time. Each has at most one request.
        let mut waiting: VecDeque<((u64, String), Request, Reply)> = VecDeque::new();
        let share = period / SHARE;
        // Whoever takes too long pays with the time of the next frames.
        let mut used = Duration::ZERO;
        let stall = wait_of("LUMORA_STALL_MS", STALL);
        let mut ran = Moment::now();
        loop {
            // A frame that is due goes first, however many events are waiting.
            let left = next.saturating_duration_since(Instant::now());
            let event = if left.is_zero() {
                Err(RecvTimeoutError::Timeout)
            } else if waiting.is_empty() || used >= share || left < CLEAR {
                rx.recv_timeout(left)
            } else {
                match rx.try_recv() {
                    Ok(event) => Ok(event),
                    Err(TryRecvError::Disconnected) => Err(RecvTimeoutError::Disconnected),
                    Err(TryRecvError::Empty) => {
                        if let Some(((id, name), request, reply)) = waiting.pop_front() {
                            let begin = Instant::now();
                            let answer = match request {
                                Request::Ask(ask) => self.stage.ask(&ask, now_us()),
                                Request::Do(what) => self.stage.act_from(Some(id), what, now_us()),
                                Request::Set { values, gone } => {
                                    self.stage.set(id, &name, values, gone)
                                }
                                Request::SetBatch(SetBatch::Register(keys, epoch)) => {
                                    self.stage.register_pixels(id, keys, epoch)
                                }
                                Request::SetBatch(SetBatch::Apply(frame)) => {
                                    self.stage.apply_pixels(id, &name, &frame)
                                }
                                Request::SetBatch(_)
                                | Request::Plugins(_)
                                | Request::ShowFile(_)
                                | Request::Playing(_)
                                | Request::Show(_)
                                | Request::Follow(_)
                                | Request::Take { .. }
                                | Request::TakeOver { .. }
                                | Request::Check(_)
                                | Request::Give { .. }
                                | Request::MainTake { .. }
                                | Request::Output(_)
                                | Request::KeepOutput
                                | Request::Network { .. } => Err("not here".into()),
                            };
                            let _ = reply.send(answer);
                            used += begin.elapsed();
                        }
                        continue;
                    }
                }
            };
            // Here, after the wait and before a frame, so that not one old frame
            // goes out after a sleep.
            // The new moment first: a sleep between two readings in the other
            // order would never be seen.
            let woke = Moment::now();
            let gap = ran.elapsed();
            ran = woke;
            // A sleep from here on is after the look at it, so what is sent
            // looks again.
            let awake = self.gated().then_some((ran, stall));
            self.stage.only_while_awake(awake);
            let offering = door.offering.as_ref();
            if let Some(offering) = offering.filter(|_| gap > stall && self.gated()) {
                self.hold(offering);
                *door.standby() = self.standby;
                // All of it goes to the backups again.
                kept = (0, 0);
            }
            match event {
                Ok(Event::Request(Some(plugin), request, reply)) => {
                    waiting.push_back((plugin, request, reply));
                }
                Ok(Event::Left(id)) => {
                    // Its values can be set again, as they were before it came.
                    let _ = self.stage.leave(id);
                }
                Ok(Event::Request(None, request, reply)) => {
                    alone = false;
                    let last = request == Request::Do(Do::Stop);
                    let answer = match request {
                        Request::Ask(Ask::Networks) => {
                            Ok(Answer::Networks(self.networks(door.offering.as_ref())))
                        }
                        Request::Output(send) => self.change_output(send, &door),
                        Request::KeepOutput => self.keep_output(),
                        Request::Network { network, on } => {
                            let done = self.stage.switch_network(network.into(), on);
                            done.map(|()| Answer::Done)
                        }
                        Request::Ask(ask) => self.stage.ask(&ask, now_us()),
                        Request::Do(what) => {
                            let load = matches!(&what, Do::Edit(e) if e.whole);
                            let named = matches!(&what, Do::Edit(e) if e.show.is_some());
                            let answer = self.stage.act(what, now_us());
                            if let Some(show) = self.stage.show().filter(|_| named) {
                                *door.name() = show.to_string();
                            }
                            if load && answer.is_ok() {
                                door.loaded.store(true, Ordering::SeqCst);
                            }
                            answer
                        }
                        Request::TakeOver {
                            show,
                            live,
                            main_us,
                        } => {
                            let answer = self.take_over(show, &live, main_us, now_us());
                            if answer.is_ok() {
                                door.loaded.store(true, Ordering::SeqCst);
                            }
                            answer
                        }
                        Request::Take { file } => self.take(file, &door),
                        Request::Check(main) => self.check(&main),
                        Request::Give { main_us } => self.give(main_us, now_us()),
                        // The door has taken care of these.
                        Request::MainTake { .. }
                        | Request::SetBatch(_)
                        | Request::Set { .. }
                        | Request::Plugins(_)
                        | Request::ShowFile(_)
                        | Request::Playing(_)
                        | Request::Show(_)
                        | Request::Follow(_) => Err("not here".into()),
                    };
                    if last {
                        // Before the answer, so that a new engine can start
                        // as soon as the client has it.
                        self.forget();
                    }
                    let _ = reply.send(answer);
                    if last {
                        break;
                    }
                }
                Ok(Event::MainTake(anyway, given, reply)) => {
                    let answer = match &door.offering {
                        Some(offering) => self.main_take(anyway, given, offering, now_us()),
                        None => Err("it offers nothing to backups".into()),
                    };
                    if answer.is_ok() {
                        *door.standby() = self.standby;
                        door.loaded.store(true, Ordering::SeqCst);
                        kept = (0, 0);
                    }
                    let _ = reply.send(answer);
                }
                Ok(Event::Gone) if self.keep_output.is_some() => {
                    let path = self.keep_output.take().unwrap();
                    let tx = stop_tx.clone();
                    // Never poll the filesystem in the rendering loop.
                    std::thread::spawn(move || {
                        while path.try_exists().unwrap_or(true) {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        let _ = ask(&tx, None, Request::Do(Do::Stop));
                    });
                }
                // Nobody could find it again, and it has nothing to keep up.
                Ok(Event::Gone) if self.config.file.is_none() => return,
                // Who turned a network off is not there to turn it on.
                Ok(Event::Gone) => {
                    self.stage.networks_on();
                    // Nor to end a highlight.
                    let _ = self.stage.act(Do::Over(Vec::new()), now_us());
                }
                Err(RecvTimeoutError::Timeout) => {
                    // Clients see what is wrong.
                    let now = now_us();
                    if let Some(offering) = &door.offering {
                        let held = self.gate;
                        self.listen(offering);
                        // All of it, now that they may have it.
                        if held != Held::No && self.gate == Held::No {
                            kept = (0, 0);
                        }
                        *door.standby() = self.standby;
                    }
                    // Again, if it could not begin when it was let.
                    if self.gate == Held::No && !self.config.backup && self.held.is_some() {
                        let _ = self.send_held(now);
                    }
                    let _ = self.stage.tick(now);
                    // A card that is missing is said also while nothing is sent.
                    if let Some(held) = &mut self.held {
                        self.stage.note_cards(held);
                    }
                    guard.alive(now, self.stage.sequence());
                    let changes = self.stage.changes();
                    if door.board.is_followed() {
                        if let Ok(new) = self.stage.snapshot(now, shown.as_ref()) {
                            door.board.put(new.clone());
                            shown = Some((changes.0, new));
                        }
                    }
                    let since = now - kept_us;
                    if changes != kept && since >= KEEP_US
                        || since >= EFFECTS_US && self.stage.has_effects()
                    {
                        let show = (changes.0 != kept.0).then(|| self.stage.loaded());
                        let live = self.stage.keep();
                        let open = self.gate == Held::No;
                        if let Some(offering) = door.offering.as_ref().filter(|_| open) {
                            offering.publish(show.clone(), live.clone());
                        }
                        guard.keep(show, live);
                        (kept, kept_us) = (changes, now);
                    }
                    // Only of a frame of the state that backups have got: after
                    // a change, not before that is on its way to them.
                    let open = self.gate == Held::No;
                    if let Some(offering) = door.offering.as_ref().filter(|_| open) {
                        let loaded = door.loaded.load(Ordering::SeqCst);
                        if loaded && changes == kept && now - checked_us >= CHECK_US {
                            // A frame that could not be rendered is an old one.
                            if let Some(units) = self.stage.levels(self.artnet_alone(), now) {
                                offering.check(Check { at_us: now, units });
                                checked_us = now;
                            }
                        }
                    }
                    if alone && start.elapsed() > ALONE {
                        let _ = self.stage.stop();
                        break;
                    }
                    used = used.saturating_sub(share);
                    next += period;
                    let now = Instant::now();
                    if next < now {
                        // After a stall, carry on from now instead of catching up.
                        next = now + period;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.forget();
        // Let the answer to the last request get out.
        let end = Instant::now() + Duration::from_secs(1);
        while let Ok(event) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            if matches!(event, Event::Gone) {
                break;
            }
        }
    }
}

/// Tells the guard, without holding up the light.
struct Guard {
    /// Time and sequence number.
    alive: Arc<(AtomicI64, AtomicU32)>,
    keep: Sender<(Option<Loaded>, Live)>,
}

impl Guard {
    fn new() -> Guard {
        let alive = Arc::new((AtomicI64::new(-1), AtomicU32::new(0)));
        std::thread::spawn({
            let alive = alive.clone();
            move || {
                let mut last = -1;
                loop {
                    let now = alive.0.load(Ordering::SeqCst);
                    // Without new frames, silence tells the guard.
                    if now != last {
                        tell(b'b', &(now, alive.1.load(Ordering::SeqCst)));
                        last = now;
                    }
                    std::thread::sleep(ALIVE);
                }
            }
        });
        let (keep, kept) = mpsc::channel::<(Option<Loaded>, Live)>();
        std::thread::spawn(move || {
            while let Ok((mut show, mut live)) = kept.recv() {
                // Only the latest matters.
                for (newer, now) in kept.try_iter() {
                    show = newer.or(show);
                    live = now;
                }
                if let Some(show) = show {
                    tell(PARTS[0], &show.edit());
                }
                tell(PARTS[1], &live);
            }
        });
        Guard { alive, keep }
    }

    fn alive(&self, now_us: i64, sequence: u32) {
        self.alive.1.store(sequence, Ordering::SeqCst);
        self.alive.0.store(now_us, Ordering::SeqCst);
    }

    fn keep(&self, show: Option<Loaded>, live: Live) {
        let _ = self.keep.send((show, live));
    }
}

/// Who has a key.
enum Who {
    Desk,
    /// Its number, for [`Stage::set`].
    Plugin(u64, Plugin),
}

struct Admitted {
    kept: Kept,
    /// While it is connected.
    stream: Option<TcpStream>,
    /// For its parts, while it is connected.
    shows: Option<Value>,
}

/// Lets in one desk at a time, and the plugins that it has admitted.
struct Door {
    address: Address,
    /// Which one it is now.
    show: Mutex<String>,
    send: Mutex<Option<crate::wire::Send>>,
    /// See [`Config::backup`].
    backup: AtomicBool,
    board: Arc<Board>,
    offering: Option<Offering>,
    /// What the desk is told about it.
    offered: Option<Offer>,
    second_offered: Option<SocketAddr>,
    standby: Mutex<Standby>,
    taken: AtomicBool,
    loaded: AtomicBool,
    plugins: Mutex<BTreeMap<String, Admitted>>,
    ids: AtomicU64,
}

impl Door {
    /// No thread panics while it has them, and the light matters more anyway.
    fn plugins(&self) -> MutexGuard<'_, BTreeMap<String, Admitted>> {
        self.plugins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn name(&self) -> MutexGuard<'_, String> {
        self.show.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self) -> MutexGuard<'_, Option<crate::wire::Send>> {
        self.send.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn standby(&self) -> MutexGuard<'_, Standby> {
        self.standby.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn who(&self, key: &str) -> Option<Who> {
        if key == self.address.key {
            return Some(Who::Desk);
        }
        let plugins = self.plugins();
        let found = plugins.values().find(|p| p.kept.key == key)?;
        Some(Who::Plugin(found.kept.id, found.kept.plugin.clone()))
    }

    fn answer(&self, stream: TcpStream, events: &Sender<Event>) {
        let mut lines = BufReader::new(&stream);
        let Ok(hello) = greeting(&stream, &mut lines) else {
            return;
        };
        // Whoever does not know a key learns nothing.
        let Some(who) = self.who(&hello.key) else {
            return;
        };
        let refuse = |why: &str| {
            let _ = say(&stream, &Result_::<Welcome>::Err(why.to_string()));
        };
        if hello.stop {
            if !matches!(who, Who::Desk) {
                return refuse("a plugin may not stop the engine");
            }
            let answer = ask(events, None, Request::Do(Do::Stop));
            let _ = say(&stream, &answer.map(|_| ()));
            let _ = events.send(Event::Gone);
            return;
        }
        let oldest = match who {
            Who::Desk => VERSION,
            _ => PLUGINS_FROM,
        };
        if !(oldest..=VERSION).contains(&hello.lumora) {
            return refuse("it is from another version of Lumora");
        }
        match who {
            Who::Desk => {
                if self.taken.swap(true, Ordering::SeqCst) {
                    return refuse("it is in use, Lumora is already open");
                }
                self.desk(&stream, lines, events);
                self.taken.store(false, Ordering::SeqCst);
                let _ = events.send(Event::Gone);
            }
            Who::Plugin(id, plugin) => {
                // This one is shut down when the desk puts the plugin out.
                let Ok(copy) = stream.try_clone() else { return };
                match self.plugins().get_mut(&plugin.name) {
                    Some(p) if p.kept.id == id && p.stream.is_none() => p.stream = Some(copy),
                    _ => return refuse("a plugin with this key is already connected"),
                }
                self.plugin(&stream, lines, events, id, &plugin);
                // First, so that its values are gone when it can come back.
                let _ = events.send(Event::Left(id));
                match self.plugins().get_mut(&plugin.name) {
                    Some(p) if p.kept.id == id => (p.stream, p.shows) = (None, None),
                    _ => {}
                }
            }
        }
    }

    fn welcome(&self, plugin: Option<Plugin>) -> Result_<Welcome> {
        let show = match plugin {
            None => self.name().clone(),
            Some(_) => String::new(),
        };
        Ok(Welcome {
            offer: self.offered.clone().filter(|_| plugin.is_none()),
            second_offer: self.second_offered.filter(|_| plugin.is_none()),
            not_listening: self
                .offering
                .as_ref()
                .filter(|_| plugin.is_none())
                .map(Offering::not_listening)
                .unwrap_or_default(),
            show,
            send: self.send().clone(),
            loaded: self.loaded.load(Ordering::SeqCst),
            plugin,
        })
    }

    fn desk(&self, stream: &TcpStream, lines: BufReader<&TcpStream>, events: &Sender<Event>) {
        let Some(voice) = Voice::greet(stream, &self.board, &self.welcome(None)) else {
            return;
        };
        for line in lines.lines() {
            let Ok(line) = line else { return };
            let request = decode(&line);
            if let Ok(Request::Follow(what)) = request {
                if voice.follow(what).is_err() {
                    return;
                }
                continue;
            }
            let backup = self.backup.load(Ordering::SeqCst);
            let request = request.and_then(|r| desk_may(backup, &r).map(|()| r));
            let answer = request.and_then(|request| match request {
                Request::Plugins(what) => self.manage(what),
                Request::ShowFile(text) => self.show_file(&text),
                Request::Playing(text) => self.playing(&text),
                Request::Set { .. }
                | Request::SetBatch(_)
                | Request::Show(_)
                | Request::Ask(Ask::Settings) => Err("only plugins do that".into()),
                Request::Ask(Ask::Backups) => match &self.offering {
                    Some(offering) => Ok(Answer::Backups {
                        follow: offering.backups(),
                        ready: offering.readiness(),
                        main: *self.standby(),
                    }),
                    None => Err("it offers nothing to backups".into()),
                },
                // The backup is asked here, so that the light is not held up.
                Request::MainTake { anyway } => self.main_take(anyway, events),
                request => ask(events, None, request),
            });
            if voice.answer(answer).is_err() {
                return;
            }
        }
    }

    fn plugin(
        &self,
        stream: &TcpStream,
        mut lines: BufReader<&TcpStream>,
        events: &Sender<Event>,
        id: u64,
        plugin: &Plugin,
    ) {
        let welcome = self.welcome(Some(plugin.clone()));
        let Some(voice) = Voice::greet(stream, &self.board, &welcome) else {
            return;
        };
        let mut batch = BatchState::default();
        let mut binary = false;
        loop {
            let mut line = Vec::new();
            // Only incomplete batches and declared bodies expire. An idle
            // plugin may hold a static look indefinitely between records.
            let deadline = batch.pending.as_ref().map(|p| p.deadline);
            match plugin_line(stream, &mut lines, &mut line, deadline) {
                Ok(n) if n > 0 => {}
                _ => return,
            }
            if line.last() != Some(&b'\n') {
                let why =
                    format!("a request has at most {MAX_LINE} bytes and ends with a new line");
                let _ = voice.answer(Err(why));
                return;
            }
            let request = decode(&String::from_utf8_lossy(&line));
            if let Ok(Request::SetBatch(
                step @ (SetBatch::PixelMap { .. } | SetBatch::PixelFrame { .. }),
            )) = &request
            {
                if !plugin.may.values || batch.pending.is_some() {
                    return;
                }
                let Ok((step, active)) = pixel_body(stream, &mut lines, step, binary) else {
                    return;
                };
                let answer = ask(
                    events,
                    Some((id, plugin.name.clone())),
                    Request::SetBatch(step),
                );
                if answer.is_err() || voice.answer(answer).is_err() {
                    return;
                }
                binary = active;
                continue;
            }
            if binary
                && matches!(
                    request,
                    Err(_) | Ok(Request::Set { .. } | Request::SetBatch(_))
                )
            {
                return;
            }
            if batch.pending.is_some() && !matches!(&request, Ok(Request::SetBatch(_))) {
                batch.pending = None;
                if voice
                    .answer(Err("non-batch request discarded the pending batch".into()))
                    .is_err()
                {
                    return;
                }
                continue;
            }
            if let Ok(Request::Follow(what)) = request {
                if voice.follow(what).is_err() {
                    return;
                }
                continue;
            }
            let answer = request.and_then(|request| {
                allow(plugin.may, &request)?;
                let request = match request {
                    Request::SetBatch(step) => {
                        match batch.step(step, line.len(), Instant::now())? {
                            Some(commit) => commit,
                            None => return Ok(Answer::Done),
                        }
                    }
                    Request::Ask(Ask::Settings) => return self.settings(id, &plugin.name),
                    Request::Show(_) if line.len() > MAX_SHOW => {
                        return Err(format!("a part can get at most {MAX_SHOW} bytes"));
                    }
                    Request::Show(what) => return self.show(id, &plugin.name, what),
                    request => request,
                };
                ask(events, Some((id, plugin.name.clone())), request)
            });
            if voice.answer(answer).is_err() {
                return;
            }
        }
    }

    fn main_take(&self, anyway: bool, events: &Sender<Event>) -> Result_<Answer> {
        let offering = self
            .offering
            .as_ref()
            .ok_or("it offers nothing to backups")?;
        let standby = *self.standby();
        let given = match standby {
            Standby::Waits => offering.fetch(GIVE),
            Standby::WaitsTaken => Err("another computer has taken over".into()),
            Standby::WaitsKey => Err("the backup that is there is not let in".into()),
            Standby::WaitsVersion => Err("the backup is of another version of Lumora".into()),
            _ => Err("no backup that has the light is heard".into()),
        };
        let (reply, answer) = mpsc::channel();
        let gone = "the engine has stopped";
        let event = Event::MainTake(anyway, given, reply);
        events.send(event).map_err(|_| gone)?;
        answer.recv().map_err(|_| gone)?
    }

    // The light has nothing to do with these, so the main loop is not asked.

    fn show_file(&self, text: &str) -> Result_<Answer> {
        let offering = self
            .offering
            .as_ref()
            .ok_or("it offers nothing to backups")?;
        let json = encode(&text)?;
        // For the next worker.
        tell_text(PARTS[3], &json);
        offering.file(&json);
        Ok(Answer::Done)
    }

    /// The desk says it again to a worker that has started anew.
    fn playing(&self, text: &str) -> Result_<Answer> {
        let offering = self
            .offering
            .as_ref()
            .ok_or("it offers nothing to backups")?;
        offering.playing(&encode(&text)?);
        Ok(Answer::Done)
    }

    fn settings(&self, id: u64, name: &str) -> Result_<Answer> {
        let plugins = self.plugins();
        let mine = plugins.get(name).filter(|p| p.kept.id == id);
        let settings = &mine.ok_or("the plugin is out")?.kept.settings;
        Ok(Answer::Settings(settings.clone()))
    }

    fn show(&self, id: u64, name: &str, what: Value) -> Result_<Answer> {
        let mut plugins = self.plugins();
        let mine = plugins.get_mut(name).filter(|p| p.kept.id == id);
        mine.ok_or("the plugin is out")?.shows = Some(what);
        Ok(Answer::Done)
    }

    fn manage(&self, what: Plugins) -> Result_<Answer> {
        let mut plugins = self.plugins();
        // Before the answer, so that a key that was given out holds.
        let keep = |plugins: &BTreeMap<String, Admitted>| {
            tell(
                PARTS[2],
                &plugins
                    .values()
                    .map(|p| {
                        let mut kept = p.kept.clone();
                        kept.settings = persistent_settings(&kept.settings);
                        kept
                    })
                    .collect::<Vec<_>>(),
            );
        };
        // Its own thread sees that the connection has ended, and does the rest.
        let put_out = |old: Admitted| {
            if let Some(stream) = old.stream {
                let _ = stream.shutdown(Shutdown::Both);
            }
        };
        match what {
            Plugins::List => {
                let all = plugins.values();
                let all = all.map(|p| (p.kept.plugin.clone(), p.stream.is_some()));
                Ok(Answer::Plugins(all.collect()))
            }
            Plugins::Settings(name, settings) => {
                let plugin = plugins.get_mut(&name);
                let kept = &mut plugin.ok_or_else(|| format!("no plugin {name}"))?.kept;
                let changed = persistent_settings(&kept.settings) != persistent_settings(&settings);
                kept.settings = settings;
                if changed {
                    keep(&plugins);
                }
                Ok(Answer::Done)
            }
            Plugins::Shows => {
                let shows =
                    |(name, p): (&String, &Admitted)| Some((name.clone(), p.shows.clone()?));
                Ok(Answer::Shows(plugins.iter().filter_map(shows).collect()))
            }
            Plugins::Dismiss(name) => {
                let old = plugins.remove(&name);
                put_out(old.ok_or_else(|| format!("no plugin {name}"))?);
                keep(&plugins);
                Ok(Answer::Done)
            }
            Plugins::Admit(plugin) => {
                if !plugins.contains_key(&plugin.name) && plugins.len() >= MAX_PLUGINS {
                    return Err(format!("there can be {MAX_PLUGINS} plugins"));
                }
                let address = Address {
                    key: key(),
                    ..self.address.clone()
                };
                let new = Admitted {
                    kept: Kept {
                        id: self.ids.fetch_add(1, Ordering::SeqCst),
                        key: address.key.clone(),
                        plugin: plugin.clone(),
                        settings: Settings::new(),
                    },
                    stream: None,
                    shows: None,
                };
                plugins
                    .insert(plugin.name, new)
                    .into_iter()
                    .for_each(put_out);
                keep(&plugins);
                Ok(Answer::Address(address))
            }
        }
    }
}

/// What is said to one client: answers, and news from a thread of its own.
struct Voice {
    /// Held for as long as it takes to write a line.
    stream: Arc<Mutex<TcpStream>>,
    /// Counts what was followed. A thread ends when it is no longer its turn.
    turn: Arc<AtomicU64>,
    board: Arc<Board>,
}

impl Voice {
    fn greet(stream: &TcpStream, board: &Arc<Board>, welcome: &Result_<Welcome>) -> Option<Voice> {
        let mut hello = serde_json::to_value(welcome).ok()?;
        if welcome
            .as_ref()
            .is_ok_and(|w| w.plugin.as_ref().is_some_and(|p| p.may.values))
        {
            hello["Ok"]["pixelwire"] = Value::from("LPX1");
        }
        say(stream, &hello).ok()?;
        Some(Voice {
            stream: Arc::new(Mutex::new(stream.try_clone().ok()?)),
            turn: Arc::default(),
            board: board.clone(),
        })
    }

    fn answer(&self, answer: Result_<Answer>) -> io::Result<()> {
        let answer = answer.map_or_else(Line::Err, Line::Ok);
        say_in_turn(&self.stream, &answer, || true)
    }

    /// Answer, and then send the news.
    fn follow(&self, what: Follow) -> io::Result<()> {
        let mine = self.turn.fetch_add(1, Ordering::SeqCst) + 1;
        self.answer(Ok(Answer::Done))?;
        if what.topics.is_empty() {
            return Ok(());
        }
        let (stream, turn) = (self.stream.clone(), self.turn.clone());
        let board = self.board.clone();
        std::thread::spawn(move || {
            let is_on = || turn.load(Ordering::SeqCst) == mine;
            board.follow(&what, is_on, |news| {
                say_in_turn(&stream, &Line::News(news), is_on).is_ok()
            });
        });
        Ok(())
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.turn.fetch_add(1, Ordering::SeqCst);
    }
}

/// Say it if `is_on` still says yes when nobody else speaks.
fn say_in_turn(stream: &Mutex<TcpStream>, line: &Line, is_on: impl Fn() -> bool) -> io::Result<()> {
    let line = encode(line).map_err(io::Error::other)? + "\n";
    let mut stream = stream.lock().unwrap_or_else(PoisonError::into_inner);
    match is_on() {
        true => stream.write_all(line.as_bytes()),
        false => Ok(()),
    }
}

/// What the desk may ask for. That of a backup changes the light only by
/// [`Request::TakeOver`], and only that one has it.
fn desk_may(backup: bool, request: &Request) -> Result_<()> {
    let may = match request {
        Request::TakeOver { .. }
        | Request::Check(_)
        | Request::Take { .. }
        | Request::Give { .. } => backup,
        Request::Ask(_) | Request::Follow(_) | Request::Do(Do::Stop) => true,
        _ => !backup,
    };
    let why = match backup {
        true => "a backup takes no commands that change the light",
        false => "only a backup takes over",
    };
    may.then_some(()).ok_or_else(|| why.into())
}

/// Whether a plugin with these rights may ask for this.
pub fn allow(may: Rights, request: &Request) -> Result_<()> {
    let (allowed, right) = match request {
        Request::Ask(Ask::Show | Ask::Backups | Ask::Networks) => {
            return Err("only the desk may do that".into())
        }
        Request::Ask(_) | Request::Follow(_) | Request::Show(_) => return Ok(()),
        Request::Set { .. } | Request::SetBatch(_) => (may.values, "values"),
        Request::Do(Do::Blackout(_) | Do::Master(_) | Do::Submaster(..)) => (may.master, "master"),
        Request::Do(Do::Edit(_) | Do::Over(_) | Do::Stop)
        | Request::Plugins(_)
        | Request::ShowFile(_)
        | Request::Playing(_)
        | Request::Take { .. }
        | Request::TakeOver { .. }
        | Request::Check(_)
        | Request::Give { .. }
        | Request::MainTake { .. }
        | Request::Output(_)
        | Request::KeepOutput
        | Request::Network { .. } => return Err("only the desk may do that".into()),
        Request::Do(_) => (may.play, "play"),
    };
    let missing = || format!("this plugin may not do that, it needs the right {right}");
    allowed.then_some(()).ok_or_else(missing)
}

fn pixel_body(
    stream: &TcpStream,
    lines: &mut BufReader<&TcpStream>,
    step: &SetBatch,
    active: bool,
) -> io::Result<(SetBatch, bool)> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let len = match step {
        SetBatch::PixelMap { bytes, .. } if !active && *bytes <= MAX_BATCH_BYTES => *bytes,
        SetBatch::PixelFrame { bytes }
            if active
                && (crate::pixelwire::HEADER..=crate::pixelwire::MAX_FRAME).contains(bytes) =>
        {
            *bytes
        }
        _ => return Err(invalid()),
    };
    let deadline = Instant::now() + BATCH_TIME;
    let mut body = vec![0; len];
    let mut at = 0;
    while at < len {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(invalid());
        }
        stream.set_read_timeout(Some(left))?;
        let got = lines.read(&mut body[at..])?;
        if got == 0 {
            return Err(invalid());
        }
        at += got;
    }
    if let SetBatch::PixelMap { epoch, .. } = step {
        let keys = serde_json::from_slice(&body).map_err(|_| invalid())?;
        Ok((SetBatch::Register(keys, *epoch), true))
    } else {
        let active = body[4] != 3;
        Ok((SetBatch::Apply(body), active))
    }
}

/// Read one bounded line, with an absolute deadline during a pending batch.
/// A read timeout/EOF closes the plugin connection and releases its old values.
fn plugin_line(
    stream: &TcpStream,
    lines: &mut BufReader<&TcpStream>,
    line: &mut Vec<u8>,
    deadline: Option<Instant>,
) -> io::Result<usize> {
    let Some(deadline) = deadline else {
        stream.set_read_timeout(None)?;
        return lines.take(MAX_LINE).read_until(b'\n', line);
    };
    while line.len() < MAX_LINE as usize {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Set batch expired"));
        }
        stream.set_read_timeout(Some(left))?;
        let available = lines.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let available = &available[..available.len().min(MAX_LINE as usize - line.len())];
        let newline = available.iter().position(|&b| b == b'\n');
        let count = newline.map_or(available.len(), |at| at + 1);
        line.extend_from_slice(&available[..count]);
        lines.consume(count);
        if newline.is_some() {
            break;
        }
    }
    Ok(line.len())
}

/// A malformed chunk, unexpected id, expired deadline, count mismatch or
/// duplicate key consumes the pending frame, rather than retaining half of it.
#[derive(Default)]
struct BatchState {
    pending: Option<PendingBatch>,
    last_id: Option<u64>,
}

struct PendingBatch {
    id: u64,
    deadline: Instant,
    sequence: u32,
    expected_values: usize,
    expected_gone: usize,
    bytes: usize,
    keys: BTreeSet<(String, String)>,
    values: Vec<(String, String, u16)>,
    gone: Vec<(String, String)>,
}

impl BatchState {
    fn step(&mut self, step: SetBatch, bytes: usize, now: Instant) -> Result_<Option<Request>> {
        let pending = self.pending.take();
        if pending.as_ref().is_some_and(|p| now >= p.deadline) {
            return Err("Set batch expired".into());
        }
        match step {
            SetBatch::Begin { id, values, gone } => {
                if pending.is_some() {
                    return Err("a Set batch is already pending".into());
                }
                if self.last_id.is_some_and(|last| id <= last) {
                    return Err("Set batch id must increase".into());
                }
                let total = values
                    .checked_add(gone)
                    .ok_or("Set batch row count overflow")?;
                if total == 0 || total > MAX_BATCH_ROWS || bytes > MAX_BATCH_BYTES {
                    return Err("Set batch exceeds bound or is empty".into());
                }
                self.last_id = Some(id);
                self.pending = Some(PendingBatch {
                    id,
                    deadline: now + BATCH_TIME,
                    sequence: 0,
                    expected_values: values,
                    expected_gone: gone,
                    bytes,
                    keys: BTreeSet::new(),
                    values: Vec::new(),
                    gone: Vec::new(),
                });
            }
            SetBatch::Chunk {
                id,
                sequence,
                values,
                gone,
            } => {
                let mut p = pending.ok_or("no Set batch pending")?;
                p.bytes = p
                    .bytes
                    .checked_add(bytes)
                    .ok_or("Set batch byte count overflow")?;
                if id != p.id
                    || sequence != p.sequence
                    || (values.is_empty() && gone.is_empty())
                    || p.bytes > MAX_BATCH_BYTES
                    || values.len() > p.expected_values - p.values.len()
                    || gone.len() > p.expected_gone - p.gone.len()
                {
                    return Err("invalid or oversized Set batch chunk".into());
                }
                for key in values
                    .iter()
                    .map(|(u, a, _)| (u.clone(), a.clone()))
                    .chain(gone.iter().cloned())
                {
                    if !p.keys.insert(key) {
                        return Err("duplicate Set batch key".into());
                    }
                }
                p.values.extend(values);
                p.gone.extend(gone);
                p.sequence = p
                    .sequence
                    .checked_add(1)
                    .ok_or("Set batch sequence overflow")?;
                self.pending = Some(p);
            }
            SetBatch::Commit { id } => {
                let p = pending.ok_or("no Set batch pending")?;
                if id != p.id
                    || p.values.len() != p.expected_values
                    || p.gone.len() != p.expected_gone
                    || p.bytes
                        .checked_add(bytes)
                        .is_none_or(|n| n > MAX_BATCH_BYTES)
                {
                    return Err("incomplete or oversized Set batch".into());
                }
                return Ok(Some(Request::Set {
                    values: p.values,
                    gone: p.gone,
                }));
            }
            SetBatch::PixelMap { .. }
            | SetBatch::PixelFrame { .. }
            | SetBatch::Register(..)
            | SetBatch::Apply(_) => return Err("not a JSON batch".into()),
            SetBatch::Abort { id } => {
                if pending.is_none_or(|p| p.id != id) {
                    return Err("no matching Set batch pending".into());
                }
            }
        }
        Ok(None)
    }
}

fn ask(events: &Sender<Event>, from: Option<(u64, String)>, request: Request) -> Result_<Answer> {
    let (reply, answer) = mpsc::channel();
    let gone = "the engine has stopped";
    let event = Event::Request(from, request, reply);
    events.send(event).map_err(|_| gone)?;
    answer.recv().map_err(|_| gone)?
}

fn say(mut stream: &TcpStream, message: &impl serde::Serialize) -> io::Result<()> {
    let line = encode(message).map_err(io::Error::other)? + "\n";
    stream.write_all(line.as_bytes())
}

fn greeting(stream: &TcpStream, lines: &mut BufReader<&TcpStream>) -> Result_<Hello> {
    let failed = |e: io::Error| e.to_string();
    stream.set_read_timeout(Some(HELLO_TIME)).map_err(failed)?;
    stream.set_nodelay(true).map_err(failed)?;
    let mut line = String::new();
    let read = lines.take(MAX_HELLO).read_line(&mut line);
    read.map_err(failed)?;
    let hello = decode(&line)?;
    stream.set_read_timeout(None).map_err(failed)?;
    Ok(hello)
}

/// For this user only. Never over the address of another engine.
pub(crate) fn write_address(file: &Path, address: &Address) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let text = encode(address).map_err(io::Error::other)?;
    options.open(file)?.write_all(text.as_bytes())
}

pub(crate) fn read_address(file: &Path) -> Option<Address> {
    decode(&std::fs::read_to_string(file).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_ordered_set_batch_becomes_one_set() {
        let now = Instant::now();
        let mut batch = BatchState::default();
        let begin = |id| SetBatch::Begin {
            id,
            values: 2,
            gone: 1,
        };
        let row = |id, sequence, name: &str| SetBatch::Chunk {
            id,
            sequence,
            values: vec![(name.into(), "red".into(), 123)],
            gone: vec![],
        };
        let gone = SetBatch::Chunk {
            id: 4,
            sequence: 2,
            values: vec![],
            gone: vec![("old".into(), "red".into())],
        };
        assert_eq!(batch.step(begin(1), 100, now).unwrap(), None);
        assert_eq!(batch.step(row(1, 0, "a"), 100, now).unwrap(), None);
        assert!(batch.step(SetBatch::Commit { id: 1 }, 100, now).is_err());
        assert!(batch.pending.is_none());
        assert!(batch.step(begin(1), 100, now).is_err()); // replay
        assert_eq!(batch.step(begin(2), 100, now).unwrap(), None);
        assert!(batch.step(row(2, 1, "a"), 100, now).is_err()); // missing shard
        assert_eq!(batch.step(begin(3), 100, now).unwrap(), None);
        assert_eq!(batch.step(row(3, 0, "a"), 100, now).unwrap(), None);
        assert!(batch.step(row(3, 1, "a"), 100, now).is_err()); // duplicate
        assert_eq!(batch.step(begin(4), 100, now).unwrap(), None);
        assert_eq!(batch.step(row(4, 0, "a"), 100, now).unwrap(), None);
        assert_eq!(batch.step(row(4, 1, "b"), 100, now).unwrap(), None);
        assert_eq!(batch.step(gone, 100, now).unwrap(), None);
        let committed = batch.step(SetBatch::Commit { id: 4 }, 100, now).unwrap();
        assert_eq!(
            committed,
            Some(Request::Set {
                values: vec![
                    ("a".into(), "red".into(), 123),
                    ("b".into(), "red".into(), 123)
                ],
                gone: vec![("old".into(), "red".into())],
            })
        );
        assert!(batch.step(SetBatch::Commit { id: 4 }, 100, now).is_err());
        assert_eq!(batch.step(begin(5), 100, now).unwrap(), None);
        assert_eq!(
            batch.step(SetBatch::Abort { id: 5 }, 100, now).unwrap(),
            None
        );
        assert!(batch.pending.is_none());
    }

    #[test]
    fn set_batches_are_bounded_expire_and_need_values_rights() {
        let now = Instant::now();
        let mut batch = BatchState::default();
        let begin = SetBatch::Begin {
            id: 1,
            values: 1,
            gone: 0,
        };
        assert!(allow(Rights::default(), &Request::SetBatch(begin.clone())).is_err());
        assert!(allow(
            Rights {
                values: true,
                ..Rights::default()
            },
            &Request::SetBatch(begin.clone())
        )
        .is_ok());
        assert!(batch
            .step(
                SetBatch::Begin {
                    id: 0,
                    values: MAX_BATCH_ROWS,
                    gone: 1
                },
                20,
                now
            )
            .is_err());
        assert_eq!(batch.step(begin, 100, now).unwrap(), None);
        assert!(batch
            .step(SetBatch::Commit { id: 1 }, 10, now + BATCH_TIME)
            .is_err());
        assert!(batch.pending.is_none());
        let next = SetBatch::Begin {
            id: 2,
            values: 1,
            gone: 0,
        };
        assert_eq!(batch.step(next, 100, now).unwrap(), None);
        assert!(batch
            .step(
                SetBatch::Chunk {
                    id: 2,
                    sequence: 0,
                    values: vec![("a".into(), "red".into(), 1)],
                    gone: vec![]
                },
                MAX_BATCH_BYTES,
                now
            )
            .is_err());
        assert!(batch.pending.is_none());
    }

    /// What [`pixel_body`] makes of these pieces, sent one by one.
    fn body(step: SetBatch, active: bool, pieces: Vec<Vec<u8>>) -> io::Result<(SetBatch, bool)> {
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut to = TcpStream::connect(door.local_addr().unwrap()).unwrap();
        let (from, _) = door.accept().unwrap();
        let sender = std::thread::spawn(move || {
            for piece in pieces {
                // The reader may have refused and gone.
                let _ = to.write_all(&piece);
                std::thread::sleep(Duration::from_millis(30));
            }
        });
        let answer = pixel_body(&from, &mut BufReader::new(&from), &step, active);
        drop(from);
        sender.join().unwrap();
        answer
    }

    #[test]
    fn a_pixel_body_has_bounded_size_and_time_and_may_come_in_pieces() {
        let map = |bytes| SetBatch::PixelMap {
            bytes,
            epoch: [1; 16],
        };
        // A list of keys, padded to the size.
        let keys = |len: usize| {
            let mut all = br#"[["a","b"]]"#.to_vec();
            all.resize(len, b' ');
            vec![all]
        };
        assert!(body(map(MAX_BATCH_BYTES), false, keys(MAX_BATCH_BYTES)).is_ok());
        let over = MAX_BATCH_BYTES + 1;
        assert!(body(map(over), false, keys(over)).is_err());

        let frame = |bytes| SetBatch::PixelFrame { bytes };
        let (least, most) = (crate::pixelwire::HEADER, crate::pixelwire::MAX_FRAME);
        for (len, taken) in [
            (least - 1, false),
            (least, true),
            (most, true),
            (most + 1, false),
        ] {
            let answer = body(frame(len), true, vec![vec![1; len]]);
            assert_eq!(answer.is_ok(), taken, "{len}");
        }
        let pieces = vec![vec![1; 10], vec![1; least - 10]];
        assert_eq!(
            body(frame(least), true, pieces).unwrap().0,
            SetBatch::Apply(vec![1; least])
        );
        // The sender ends before the body does: no waiting for the deadline.
        let start = Instant::now();
        assert!(body(frame(least), true, vec![vec![1; 10]]).is_err());
        assert!(start.elapsed() < BATCH_TIME / 2);
    }

    #[test]
    fn plugins_cannot_change_output() {
        for request in [Request::Output(None), Request::KeepOutput] {
            assert!(allow(Rights::default(), &request).is_err());
        }
    }

    #[test]
    fn a_backup_takes_no_command_that_changes_the_light() {
        let take = Request::TakeOver {
            show: None,
            live: String::new(),
            main_us: 0,
        };
        for request in [Request::Ask(Ask::Look), Request::Do(Do::Stop)] {
            assert!(desk_may(true, &request).is_ok(), "{request:?}");
        }
        for request in [
            Request::Output(None),
            Request::KeepOutput,
            Request::Do(Do::Go),
            Request::Do(Do::Blackout(Some(true))),
            Request::Do(Do::Master(0)),
            Request::Do(Do::Edit(Box::default())),
            Request::Set {
                values: Vec::new(),
                gone: Vec::new(),
            },
            Request::Plugins(Plugins::List),
            Request::ShowFile(String::new()),
            Request::Show(Value::Null),
        ] {
            assert!(desk_may(true, &request).is_err(), "{request:?}");
            assert!(desk_may(false, &request).is_ok(), "{request:?}");
        }
        let check = Request::Check(Check {
            at_us: 0,
            units: Vec::new(),
        });
        assert!(desk_may(true, &check).is_ok());
        assert!(desk_may(false, &check).is_err());
        assert!(desk_may(true, &take).is_ok());
        assert!(desk_may(false, &take).is_err());
        let all = Rights {
            play: true,
            values: true,
            master: true,
        };
        assert!(allow(all, &take).is_err());
    }
}
