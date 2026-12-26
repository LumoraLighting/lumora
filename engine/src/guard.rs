//! Keeps the engine alive.
//!
//! What a desk starts is this: a small program that starts the engine itself,
//! the worker, and holds the latest state that the worker has told it. If the
//! worker crashes, or shows no sign of life for [`HANG`], another one goes on
//! from there, at the same address and with the same sACN source. This program
//! only passes lines on and never looks into the state, so that little can go
//! wrong in it. When it ends, the worker ends the streams and itself.
//!
//! The worker gets a [`Start`] on its standard input, and after it one line for
//! each of the [`PARTS`]. It answers with lines that begin with one letter:
//! `a` the port, once it can be reached, or `e` why it cannot start; `b` that it
//! is alive, with its time and sequence number; a new state of a part; `c` a
//! new [`Config`], when a backup has taken over; or `h` whether it holds back
//! what it sends, so that the next one does too.

use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::awake::Moment;
use crate::server::{cid, key, read_address};
use crate::wire::{decode, encode, Address, Config};

/// The argument that makes the program a worker.
pub const WORKER: &str = "--worker";

/// The show, what goes on in it, the plugins that are let in, and the show file
/// of the desk for backups.
pub const PARTS: [u8; 4] = *b"slpf";
/// A new [`Config`] for the workers that come.
pub const CONFIG: u8 = b'c';
/// Whether the worker holds back what it sends, see [`Held`], for the workers
/// that come.
pub const HELD: u8 = b'h';

/// Why an engine that offers its state holds back what it sends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Held {
    #[default]
    No,
    /// It listens for a backup that has the light.
    Listens,
    /// Until the person at this computer says `main take`.
    Waits,
}

/// Receivers wait 2.5 seconds for the next frame, so this is long enough to be
/// sure and short enough to matter.
const HANG: Duration = Duration::from_secs(3);
/// For a worker to get ready, with a large show.
const READY: Duration = Duration::from_secs(20);
/// One that fails sooner than this may do so because of its state.
const STEADY: Duration = Duration::from_secs(5);
/// After so many of those in a row, start without what went on in the show.
const FORGET: u32 = 3;
const GIVE_UP: u32 = 6;

/// Further than a worker can have come since it last told its number, but still
/// an increase for receivers.
const SKIP: u32 = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub config: Config,
    pub key: String,
    /// The process that the desk knows: this one.
    pub pid: u32,
    /// So that receivers see the same source.
    pub cid: [u8; 16],
    /// Only for one that goes on for another.
    pub resume: Option<Resume>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    pub port: u16,
    pub now_us: i64,
    pub sequence: u32,
    /// How long the last one had not been heard.
    pub silent_us: i64,
    pub held: Held,
}

/// What the last worker told.
#[derive(Default)]
struct Kept {
    parts: [Vec<u8>; PARTS.len()],
    /// How workers are started from now on, if that has changed: a backup that
    /// has taken over must not come back as a backup.
    config: Option<Config>,
    /// When it was told, and its time and sequence number.
    alive: Option<(Moment, i64, u32)>,
    held: Held,
}

impl Kept {
    fn take(&mut self, line: Vec<u8>) {
        let Some((kind, text)) = line.split_first() else {
            return;
        };
        if let Some(i) = PARTS.iter().position(|p| p == kind) {
            self.parts[i] = text.to_vec();
        } else if *kind == CONFIG {
            let config = std::str::from_utf8(text).ok().and_then(|t| decode(t).ok());
            self.config = config.or(self.config.take());
        } else if *kind == HELD {
            let held = std::str::from_utf8(text).ok().and_then(|t| decode(t).ok());
            self.held = held.unwrap_or(self.held);
        } else if *kind == b'b' {
            let alive = std::str::from_utf8(text).ok().and_then(|t| decode(t).ok());
            self.alive = alive.map(|(now, n)| (Moment::now(), now, n));
        }
    }

    fn resume(&self, port: u16) -> Resume {
        let (now_us, sequence) = self.alive.map_or((0, 0), |(at, now, n)| {
            let since = i64::try_from(at.elapsed().as_micros()).unwrap_or(0);
            (now.saturating_add(since), n.wrapping_add(SKIP))
        });
        let silent = |(at, ..): (Moment, i64, u32)| at.elapsed().as_micros();
        let silent_us = self.alive.map(silent);
        Resume {
            port,
            now_us,
            sequence,
            silent_us: silent_us.map_or(i64::MAX, |us| i64::try_from(us).unwrap_or(i64::MAX)),
            held: self.held,
        }
    }
}

struct Worker {
    child: Child,
    /// It ends when this is closed.
    _stdin: ChildStdin,
    lines: Receiver<Vec<u8>>,
}

impl Worker {
    fn launch(program: &PathBuf, start: &Start, kept: &Kept) -> io::Result<Worker> {
        let mut child = Command::new(program)
            .args(std::env::args_os().skip(1))
            .arg(WORKER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let (mut stdin, stdout) = pipes.ok_or_else(|| io::Error::other("no pipes"))?;
        let mut text = encode(start).map_err(io::Error::other)?.into_bytes();
        for part in &kept.parts {
            text.push(b'\n');
            text.extend(part);
        }
        text.push(b'\n');
        // One that dies over it is found out by its silence.
        let _ = stdin.write_all(&text);
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                // Half a line is from one that died while writing it.
                match stdout.read_until(b'\n', &mut line) {
                    Ok(_) if line.pop() == Some(b'\n') => {
                        if tx.send(line).is_err() {
                            return;
                        }
                    }
                    _ => return,
                }
            }
        });
        Ok(Worker {
            child,
            _stdin: stdin,
            lines,
        })
    }

    /// The port, once it can be reached.
    fn ready(&self) -> Result<u16, String> {
        let line = self.lines.recv_timeout(READY);
        let line = line.map_err(|_| "it ended or did not answer")?;
        let line = String::from_utf8_lossy(&line);
        match line.split_at_checked(1) {
            Some(("a", port)) => decode(port),
            Some(("e", why)) => Err(why.to_string()),
            _ => Err("it gave an answer that does not fit".into()),
        }
    }

    /// Returns when it has ended or hangs.
    fn follow(&self, kept: &mut Kept) {
        loop {
            match self.lines.recv_timeout(HANG) {
                Ok(line) => kept.take(line),
                Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => return,
            }
        }
    }

    /// Whether it ended because it should. One that has not ended yet is given
    /// a moment, and then killed.
    fn end(mut self) -> bool {
        let until = Instant::now() + Duration::from_millis(100);
        loop {
            match self.child.try_wait() {
                Ok(Some(how)) => return how.success(),
                Ok(None) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return false;
                }
            }
        }
    }
}

/// Run with the [`Config`] on standard input. The first line of output is
/// `{"Ok": Address}`, or `{"Err": "why"}` if it cannot start.
pub fn main() -> ExitCode {
    // Its reader goes away before this does, so nothing else is ever printed.
    let say = |first: Result<Address, String>| {
        let line = encode(&first).unwrap_or_default();
        let _ = writeln!(io::stdout(), "{line}");
    };
    let mut line = String::new();
    let config = match io::stdin().lock().read_line(&mut line) {
        Ok(_) => decode::<Config>(&line),
        Err(e) => Err(e.to_string()),
    };
    // Now, because the file may be replaced by an update later.
    let program = std::env::current_exe().map_err(|e| e.to_string());
    let (config, program) = match config.and_then(|c| Ok((c, program?))) {
        Ok(both) => both,
        Err(e) => {
            say(Err(e));
            return ExitCode::FAILURE;
        }
    };
    let mut start = Start {
        config,
        key: key(),
        pid: std::process::id(),
        cid: cid(),
        resume: None,
    };
    let mut kept = Kept::default();
    // How many in a row have ended soon after they began.
    let mut short = 0;
    loop {
        let began = Instant::now();
        let worker = Worker::launch(&program, &start, &kept).map_err(|e| e.to_string());
        let ready = worker.and_then(|worker| match worker.ready() {
            Ok(port) => Ok((worker, port)),
            Err(e) => {
                worker.end();
                Err(e)
            }
        });
        match ready {
            Ok((worker, port)) => {
                if start.resume.is_none() {
                    say(Ok(Address {
                        port,
                        key: start.key.clone(),
                        pid: start.pid,
                    }));
                }
                worker.follow(&mut kept);
                if let Some(config) = kept.config.take() {
                    start.config = config;
                }
                if worker.end() {
                    return ExitCode::SUCCESS;
                }
                start.resume = Some(kept.resume(port));
            }
            Err(e) => match &start.resume {
                None => {
                    say(Err(e));
                    return ExitCode::FAILURE;
                }
                Some(old) => start.resume = Some(kept.resume(old.port)),
            },
        }
        short = match began.elapsed() < STEADY {
            true => short + 1,
            false => 1,
        };
        if short >= GIVE_UP {
            break;
        }
        if short >= FORGET {
            // Dark, but there is an engine that can be told what to do.
            kept.parts[1].clear();
        }
        std::thread::sleep(Duration::from_millis(50) * (short - 1));
    }
    if let Some(file) = &start.config.file {
        if read_address(file).is_some_and(|a| a.key == start.key) {
            let _ = std::fs::remove_file(file);
        }
    }
    ExitCode::FAILURE
}
