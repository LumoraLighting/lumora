//! The engine as a program: a [`Stage`] at a fixed rate, controlled by a desk
//! and by the plugins that the desk lets in.
//!
//! Messages are read and written in threads of their own. Between two frames
//! the main loop only does what they say, so neither a slow client nor one that
//! goes away can hold up the light. All plugins together get a [`SHARE`] of
//! that time, and the desk goes before them.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, VecDeque};
use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::output;
use crate::stage::Stage;
use crate::wire::{
    decode, encode, Address, Answer, Config, Do, Hello, Plugin, Plugins, Request, Rights, Welcome,
    PLUGINS_FROM, VERSION,
};

/// Longer than any [`Hello`].
const MAX_HELLO: u64 = 4096;
/// A connection must say who it is within this time.
const HELLO_TIME: Duration = Duration::from_secs(2);
/// An engine that no client has found by then ends.
const ALONE: Duration = Duration::from_secs(10);

/// The longest request of a plugin.
const MAX_LINE: u64 = 256 * 1024;
const MAX_PLUGINS: usize = 16;
/// Plugins get one part in this many of the time.
const SHARE: u32 = 4;
/// Nothing for a plugin is begun this close to a frame.
const CLEAR: Duration = Duration::from_millis(3);

type Result_<T> = Result<T, String>;
type Reply = Sender<Result_<Answer>>;

enum Event {
    /// From the desk, or the plugin with this number and name.
    Request(Option<(u64, String)>, Request, Reply),
    /// The desk has gone.
    Gone,
    /// The plugin with this number has gone.
    Left(u64),
}

fn random() -> [u8; 16] {
    let random = || u128::from(RandomState::new().build_hasher().finish());
    (random() << 64 | random()).to_be_bytes()
}

fn key() -> String {
    random().iter().map(|b| format!("{b:02x}")).collect()
}

/// A random version 4 UUID, new for each run.
fn cid() -> [u8; 16] {
    let mut out = random();
    out[6] = out[6] & 0x0F | 0x40;
    out[8] = out[8] & 0x3F | 0x80;
    out
}

/// Run with the [`Config`] on standard input. The first line of output is
/// `{"Ok": Address}`, or `{"Err": "why"}` if it cannot start.
pub fn main() -> ExitCode {
    let mut line = String::new();
    let config = match io::stdin().lock().read_line(&mut line) {
        Ok(_) => decode::<Config>(&line),
        Err(e) => Err(e.to_string()),
    };
    // Its reader goes away before this does, so nothing else is ever printed.
    let say = |first: Result_<Address>| {
        let line = encode(&first).unwrap_or_default();
        let _ = writeln!(io::stdout(), "{line}");
    };
    match config.and_then(Engine::open) {
        Ok(engine) => {
            say(Ok(engine.address.clone()));
            engine.run();
            ExitCode::SUCCESS
        }
        Err(e) => {
            say(Err(e));
            ExitCode::FAILURE
        }
    }
}

struct Engine {
    config: Config,
    stage: Stage,
    listener: TcpListener,
    address: Address,
}

impl Engine {
    fn open(config: Config) -> Result_<Engine> {
        if !(1..=44).contains(&config.rate) {
            return Err("the rate goes from 1 to 44".into());
        }
        let mut stage = Stage::new()?;
        if let Some(send) = &config.send {
            // There are no units yet, but it must have a universe to begin with.
            let mut to = output::Config::new(send.interface, vec![1], cid());
            if let Some(unicast) = send.to {
                to.destination = output::Destination::Unicast(unicast);
            }
            let output = output::Output::new(to).map_err(|e| e.to_string())?;
            stage.attach(output)?;
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let address = Address {
            port: listener.local_addr().map_err(|e| e.to_string())?.port(),
            key: key(),
            pid: std::process::id(),
        };
        if let Some(file) = &config.file {
            write_address(file, &address).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        Ok(Engine {
            config,
            stage,
            listener,
            address,
        })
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
        let (tx, rx) = mpsc::channel();
        let door = Arc::new(Door {
            address: self.address.clone(),
            welcome: self.config.clone(),
            taken: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
            plugins: Mutex::default(),
            ids: AtomicU64::new(0),
        });
        let listener = self.listener.try_clone();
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

        let start = Instant::now();
        let now_us = || i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX);
        let period = Duration::from_secs(1) / self.config.rate;
        let mut next = start;
        let mut alone = true;
        // Plugins wait here for time. Each has at most one request.
        let mut waiting: VecDeque<((u64, String), Request, Reply)> = VecDeque::new();
        let share = period / SHARE;
        // Whoever takes too long pays with the time of the next frames.
        let mut used = Duration::ZERO;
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
                                Request::Do(what) => self.stage.act(what, now_us()),
                                Request::Set { values, gone } => {
                                    self.stage.set(id, &name, values, gone)
                                }
                                Request::Plugins(_) => Err("only the desk may do that".into()),
                            };
                            let _ = reply.send(answer);
                            used += begin.elapsed();
                        }
                        continue;
                    }
                }
            };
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
                        Request::Ask(ask) => self.stage.ask(&ask, now_us()),
                        Request::Do(what) => {
                            let load = matches!(&what, Do::Edit(e) if e.whole);
                            let answer = self.stage.act(what, now_us());
                            if load && answer.is_ok() {
                                door.loaded.store(true, Ordering::SeqCst);
                            }
                            answer
                        }
                        // The door has taken care of these.
                        Request::Set { .. } | Request::Plugins(_) => Err("not here".into()),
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
                // Nobody could find it again, and it has nothing to keep up.
                Ok(Event::Gone) if self.config.file.is_none() => return,
                Ok(Event::Gone) => {}
                Err(RecvTimeoutError::Timeout) => {
                    // Clients see what is wrong.
                    let _ = self.stage.tick(now_us());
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

/// Who has a key.
enum Who {
    Desk,
    /// Its number, for [`Stage::set`].
    Plugin(u64, Plugin),
}

struct Admitted {
    id: u64,
    key: String,
    plugin: Plugin,
    /// While it is connected.
    stream: Option<TcpStream>,
}

/// Lets in one desk at a time, and the plugins that it has admitted.
struct Door {
    address: Address,
    welcome: Config,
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

    fn who(&self, key: &str) -> Option<Who> {
        if key == self.address.key {
            return Some(Who::Desk);
        }
        let plugins = self.plugins();
        let found = plugins.values().find(|p| p.key == key)?;
        Some(Who::Plugin(found.id, found.plugin.clone()))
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
                    Some(p) if p.id == id && p.stream.is_none() => p.stream = Some(copy),
                    _ => return refuse("a plugin with this key is already connected"),
                }
                self.plugin(&stream, lines, events, id, &plugin);
                // First, so that its values are gone when it can come back.
                let _ = events.send(Event::Left(id));
                match self.plugins().get_mut(&plugin.name) {
                    Some(p) if p.id == id => p.stream = None,
                    _ => {}
                }
            }
        }
    }

    fn welcome(&self, plugin: Option<Plugin>) -> Result_<Welcome> {
        let show = match plugin {
            None => self.welcome.show.clone(),
            Some(_) => String::new(),
        };
        Ok(Welcome {
            show,
            send: self.welcome.send.clone(),
            loaded: self.loaded.load(Ordering::SeqCst),
            plugin,
        })
    }

    fn desk(&self, stream: &TcpStream, lines: BufReader<&TcpStream>, events: &Sender<Event>) {
        if say(stream, &self.welcome(None)).is_err() {
            return;
        }
        for line in lines.lines() {
            let Ok(line) = line else { return };
            let answer = decode(&line).and_then(|request| match request {
                Request::Plugins(what) => self.manage(what),
                Request::Set { .. } => Err("only plugins set values like that".into()),
                request => ask(events, None, request),
            });
            if say(stream, &answer).is_err() {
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
        if say(stream, &self.welcome(Some(plugin.clone()))).is_err() {
            return;
        }
        loop {
            let mut line = Vec::new();
            match lines.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
                Ok(n) if n > 0 => {}
                _ => return,
            }
            if line.last() != Some(&b'\n') {
                return refuse_line(stream);
            }
            let request = decode(&String::from_utf8_lossy(&line));
            let answer = request.and_then(|request| {
                allow(plugin.may, &request)?;
                ask(events, Some((id, plugin.name.clone())), request)
            });
            if say(stream, &answer).is_err() {
                return;
            }
        }
    }

    fn manage(&self, what: Plugins) -> Result_<Answer> {
        let mut plugins = self.plugins();
        // Its own thread sees that the connection has ended, and does the rest.
        let put_out = |old: Admitted| {
            if let Some(stream) = old.stream {
                let _ = stream.shutdown(Shutdown::Both);
            }
        };
        match what {
            Plugins::List => {
                let all = plugins.values();
                let all = all.map(|p| (p.plugin.clone(), p.stream.is_some()));
                Ok(Answer::Plugins(all.collect()))
            }
            Plugins::Dismiss(name) => {
                let old = plugins.remove(&name);
                put_out(old.ok_or_else(|| format!("no plugin {name}"))?);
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
                    id: self.ids.fetch_add(1, Ordering::SeqCst),
                    key: address.key.clone(),
                    plugin: plugin.clone(),
                    stream: None,
                };
                plugins
                    .insert(plugin.name, new)
                    .into_iter()
                    .for_each(put_out);
                Ok(Answer::Address(address))
            }
        }
    }
}

fn allow(may: Rights, request: &Request) -> Result_<()> {
    let (allowed, right) = match request {
        Request::Ask(_) => return Ok(()),
        Request::Set { .. } => (may.values, "values"),
        Request::Do(Do::Blackout(_) | Do::Master(_)) => (may.master, "master"),
        Request::Do(Do::Edit(_) | Do::Stop) | Request::Plugins(_) => {
            return Err("only the desk may do that".into())
        }
        Request::Do(_) => (may.play, "play"),
    };
    let missing = || format!("this plugin may not do that, it needs the right {right}");
    allowed.then_some(()).ok_or_else(missing)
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

fn refuse_line(stream: &TcpStream) {
    let why = format!("a request has at most {MAX_LINE} bytes and ends with a new line");
    let _ = say(stream, &Result_::<Answer>::Err(why));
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
