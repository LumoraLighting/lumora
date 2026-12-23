//! The engine as a program: a [`Stage`] at a fixed rate, and one client at a
//! time that controls it.
//!
//! Messages are read and written in threads of their own. Between two frames
//! the main loop only does what they say, so neither a slow client nor one that
//! goes away can hold up the light.

use std::collections::hash_map::RandomState;
use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::output;
use crate::stage::Stage;
use crate::wire::{decode, encode, Address, Answer, Config, Do, Hello, Request, Welcome, VERSION};

/// Longer than any [`Hello`].
const MAX_HELLO: u64 = 4096;
/// A connection must say who it is within this time.
const HELLO_TIME: Duration = Duration::from_secs(2);
/// An engine that no client has found by then ends.
const ALONE: Duration = Duration::from_secs(10);

type Result_<T> = Result<T, String>;

enum Event {
    Request(Request, Sender<Result_<Answer>>),
    /// The client has gone.
    Gone,
}

fn random() -> [u8; 16] {
    let random = || u128::from(RandomState::new().build_hasher().finish());
    (random() << 64 | random()).to_be_bytes()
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
            key: random().iter().map(|b| format!("{b:02x}")).collect(),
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
            key: self.address.key.clone(),
            welcome: self.config.clone(),
            taken: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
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
        loop {
            // A frame that is due goes first, however many events are waiting.
            let left = next.saturating_duration_since(Instant::now());
            let event = if left.is_zero() {
                Err(RecvTimeoutError::Timeout)
            } else {
                rx.recv_timeout(left)
            };
            match event {
                Ok(Event::Request(request, reply)) => {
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

/// Lets one client in at a time.
struct Door {
    key: String,
    welcome: Config,
    taken: AtomicBool,
    loaded: AtomicBool,
}

impl Door {
    fn answer(&self, stream: TcpStream, events: &Sender<Event>) {
        let mut lines = BufReader::new(&stream);
        let Ok(hello) = greeting(&stream, &mut lines) else {
            return;
        };
        let mut out = &stream;
        let mut say = |line: Result_<String>| -> io::Result<()> {
            let mut line = line.map_err(io::Error::other)?;
            line.push('\n');
            out.write_all(line.as_bytes())
        };
        // Whoever does not know the key learns nothing.
        if hello.key != self.key {
            return;
        }
        let ask = |request| {
            let (reply, answer) = mpsc::channel();
            let gone = |_| "the engine has stopped".to_string();
            events
                .send(Event::Request(request, reply))
                .map_err(|_| gone(()))?;
            answer.recv().map_err(|_| gone(()))?
        };
        if hello.stop {
            let answer: Result_<Answer> = ask(Request::Do(Do::Stop));
            let _ = say(encode(&answer.map(|_| ())));
            let _ = events.send(Event::Gone);
            return;
        }
        let refuse = |why: &str| encode(&Result_::<Welcome>::Err(why.to_string()));
        if hello.lumora != VERSION {
            let _ = say(refuse("it is from another version of Lumora"));
            return;
        }
        if self.taken.swap(true, Ordering::SeqCst) {
            let _ = say(refuse("it is in use, Lumora is already open"));
            return;
        }
        let welcome = Welcome {
            show: self.welcome.show.clone(),
            send: self.welcome.send.clone(),
            loaded: self.loaded.load(Ordering::SeqCst),
        };
        if say(encode(&Result_::Ok(welcome))).is_ok() {
            let mut lines = lines.lines();
            while let Some(Ok(line)) = lines.next() {
                let answer = decode(&line).and_then(ask);
                if say(encode(&answer)).is_err() {
                    break;
                }
            }
        }
        self.taken.store(false, Ordering::SeqCst);
        let _ = events.send(Event::Gone);
    }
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
fn write_address(file: &Path, address: &Address) -> io::Result<()> {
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
