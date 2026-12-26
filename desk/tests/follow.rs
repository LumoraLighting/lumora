//! A main computer and its backup, as two sets of programs on this computer.
//! The backup connects through this test, which can cut and freeze the line.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lumora_engine::offer::{self, Offering};
use lumora_engine::stage::Stage as Engine;
use lumora_engine::wire::{Do, Offer};

mod common;
use common::{Desk, Stage, DIMMER, PLAY};

const SHOW: &str = "f all\ndimmer 100\nstore 1\ncyan 100\ndimmer 40\nstore 2\nclear\nsave\n";
const CYAN: usize = 126 + 13;

/// The line between the two, on this computer.
struct Line {
    at: SocketAddr,
    frozen: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Line {
    fn to(main: SocketAddr) -> Line {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = Line {
            at: listener.local_addr().unwrap(),
            frozen: Arc::default(),
            open: Arc::default(),
        };
        let (frozen, open) = (line.frozen.clone(), line.open.clone());
        // These threads end with the test.
        std::thread::spawn(move || {
            for from in listener.incoming().flatten() {
                let Ok(to) = TcpStream::connect(main) else {
                    continue;
                };
                let copy = |mut a: TcpStream, mut b: TcpStream, frozen: Arc<AtomicBool>| {
                    std::thread::spawn(move || {
                        let mut buffer = [0; 4096];
                        while let Ok(n @ 1..) = a.read(&mut buffer) {
                            while frozen.load(Ordering::SeqCst) {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            if b.write_all(&buffer[..n]).is_err() {
                                break;
                            }
                        }
                        let _ = b.shutdown(Shutdown::Both);
                    });
                };
                let two = || (from.try_clone().unwrap(), to.try_clone().unwrap());
                open.lock().unwrap().extend([two().0, two().1]);
                copy(two().0, two().1, frozen.clone());
                copy(to, from, frozen.clone());
            }
        });
        line
    }

    /// Nothing more comes through, and nothing says that.
    fn freeze(&self, on: bool) {
        self.frozen.store(on, Ordering::SeqCst);
    }
}

const BACKUP_ENGINE: &str = "backup-engine.json";

fn stop(home: &Path, which: &str) -> String {
    let mut c = Command::new(PLAY);
    c.arg(which).env("LUMORA_HOME", home);
    String::from_utf8(c.output().unwrap().stdout).unwrap()
}

/// The engine of a backup goes on without its program, so it is ended also
/// after a test that failed.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        stop(&self.0, "--stop-backup");
    }
}

/// The backup program. Its lines are read so that no test waits for ever.
struct Backup {
    child: Child,
    lines: Receiver<String>,
}

impl Backup {
    fn command(stage: &Stage, at: SocketAddr, key: &str) -> Command {
        let to = stage.rx.local_addr().unwrap().to_string();
        let mut c = Command::new(PLAY);
        c.env("LUMORA_HOME", &stage.home)
            .args(["--backup", &at.to_string(), "--key", key])
            .args(["--send", "--interface", "127.0.0.1", "--unicast", &to]);
        c
    }

    fn open(stage: &Stage, at: SocketAddr, key: &str) -> Backup {
        Backup::start(Backup::command(stage, at, key))
    }

    fn start(mut c: Command) -> Backup {
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Backup { child, lines }
    }

    fn say(&mut self, text: &str) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(text.as_bytes()).unwrap();
    }

    /// It ends by itself and fails. Returns what it said was wrong.
    #[track_caller]
    fn fails(mut self) -> String {
        let start = Instant::now();
        while self.child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "goes on");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!self.child.wait().unwrap().success());
        let mut said = String::new();
        let mut errors = self.child.stderr.take().unwrap();
        errors.read_to_string(&mut said).unwrap();
        said
    }

    #[track_caller]
    fn until(&mut self, wanted: &str) -> String {
        let mut out = String::new();
        while !out.contains(wanted) {
            let line = self.lines.recv_timeout(Duration::from_secs(10));
            out += &line.unwrap_or_else(|_| panic!("no {wanted} in {out}"));
            out += "\n";
        }
        out
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A main computer that offers its state, and the key for it.
fn main_computer(stage: &Stage, priority: &str) -> (Desk, SocketAddr, String) {
    // Free a moment ago.
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = free.local_addr().unwrap();
    drop(free);
    let mut c = stage.send("a.json");
    c.args(["--offer", &at.to_string(), "--priority", priority]);
    let mut desk = Desk::open(c);
    let out = desk.until("It is not encrypted");
    let key = out.split("with the key ").nth(1).unwrap();
    let key = key.split_whitespace().next().unwrap().to_string();
    (desk, at, key)
}

/// The frames of all universes, once each, and whether any ends its stream.
fn frames(stage: &Stage) -> Vec<Vec<u8>> {
    stage.drain();
    let mut all = std::collections::BTreeMap::new();
    let mut buffer = [0; 1024];
    loop {
        let n = stage.rx.recv(&mut buffer).expect("the light stopped");
        assert_eq!(buffer[112] & 0x40, 0, "a stream ended");
        let universe = u16::from_be_bytes([buffer[113], buffer[114]]);
        if all.insert(universe, buffer[..n].to_vec()).is_some() {
            return all.into_values().collect();
        }
    }
}

/// The DMX values, without what differs between two senders.
fn values(packets: &[Vec<u8>]) -> Vec<Vec<u8>> {
    packets.iter().map(|p| p[113..].to_vec()).collect()
}

#[track_caller]
fn same_light(main: &Stage, backup: &Stage) {
    let start = Instant::now();
    while values(&frames(main)) != values(&frames(backup)) {
        assert!(start.elapsed() < Duration::from_secs(5), "not the same");
    }
}

fn worker(stage: &Stage, file: &str) -> u32 {
    let address = std::fs::read_to_string(stage.home.join(file)).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let mut find = Command::new("pgrep");
    let found = find.args(["-P", &address["pid"].to_string()]).output();
    let found = String::from_utf8(found.unwrap().stdout).unwrap();
    found.trim().parse().unwrap()
}

#[test]
fn a_backup_follows_goes_on_and_follows_again() {
    let main = Stage::new("followed main");
    let spare = Stage::new("following backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    desk.say("c 1\n");
    main.wait_for(DIMMER, 255);

    // Nothing is sent before the first state has come, and then it is whole.
    let line = Line::to(at);
    line.freeze(true);
    let mut backup = Backup::open(&spare, line.at, &key);
    backup.until("Nothing is sent before");
    spare
        .rx
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    assert!(spare.rx.recv(&mut [0; 1024]).is_err());
    spare
        .rx
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    line.freeze(false);
    let out = backup.until("FOLLOWING");
    assert!(out.contains("sACN priority 99"), "{out}");
    assert!(!out.contains(&key), "{out}");
    assert_eq!(spare.packet().0[DIMMER], 255);
    same_light(&main, &spare);

    // The same source name, another source, and one priority lower.
    let (theirs, ours) = (main.packet().0, spare.packet().0);
    assert_eq!((theirs[108], ours[108]), (100, 99));
    assert_eq!(theirs[44..108], ours[44..108]);
    assert_ne!(theirs[22..38], ours[22..38]);

    // It takes no command.
    backup.say("blackout\ngo\n\nclear\n");
    backup.until("takes no commands");
    same_light(&main, &spare);

    desk.say("c 2\n");
    main.wait_for(CYAN, 255);
    spare.wait_for(CYAN, 255);
    same_light(&main, &spare);

    // A copy of the show, in a file of its own.
    let copy = spare.home.join("backup/show-1.json");
    let start = Instant::now();
    while !std::fs::read_to_string(&copy).is_ok_and(|t| t.contains("65535")) {
        assert!(start.elapsed() < Duration::from_secs(5), "no copy");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!spare.home.join("a.json").exists());

    // The line says nothing for three seconds.
    let cut = Instant::now();
    line.freeze(true);
    backup.until("THE MAIN COMPUTER IS GONE: nothing has come for three seconds");
    assert!(cut.elapsed() >= Duration::from_millis(2500));
    assert_eq!(frames(&spare)[0][CYAN], 255);
    desk.say("c 1\n");
    main.wait_until(CYAN, |v| v == 0);
    assert_eq!(spare.packet().0[CYAN], 255);
    line.freeze(false);
    backup.until("FOLLOWING");
    same_light(&main, &spare);

    // The engine of the main computer crashes, and is started again.
    let killed = Command::new("kill")
        .args(["-9", &worker(&main, "engine.json").to_string()])
        .status();
    assert!(killed.unwrap().success());
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.until("FOLLOWING");
    desk.until("was started again");
    desk.say("c 2\n");
    spare.wait_for(CYAN, 255);
    same_light(&main, &spare);

    // The main computer stops. The light goes on.
    let last = values(&frames(&spare));
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    for _ in 0..5 {
        assert_eq!(values(&frames(&spare)), last);
    }
    // Its own engine crashes, and then the program around it.
    let kill = |pid: u32| {
        let done = Command::new("kill").args(["-9", &pid.to_string()]).status();
        assert!(done.unwrap().success());
    };
    kill(worker(&spare, BACKUP_ENGINE));
    backup.until("The engine had stopped and was started again");
    assert_eq!(values(&frames(&spare)), last);
    assert_eq!(spare.packet().0[108], 99);
    drop(backup);
    assert_eq!(values(&frames(&spare)), last);
    // Other settings, or none, are not taken for those of the engine.
    let at = line.at.to_string();
    let mut other = Backup::command(&spare, line.at, &key);
    other.args(["--rate", "20"]);
    let mut dry = Command::new(PLAY);
    dry.env("LUMORA_HOME", &spare.home)
        .args(["--backup", &at, "--key", &key]);
    for command in [other, dry] {
        let why = Backup::start(command).fails();
        assert!(
            why.contains("still sending") && why.contains("--stop-backup"),
            "{why}"
        );
    }
    assert_eq!(values(&frames(&spare)), last);
    let mut backup = Backup::open(&spare, line.at, &key);
    backup.until("still running, and goes on sending the last state");
    assert_eq!(values(&frames(&spare)), last);

    backup.say("s\nq\n");
    backup.until("goes on by itself");
    backup.until("The backup has stopped");
    while !spare.packet().1 {}
    assert!(backup.child.wait().unwrap().success());
    assert!(!spare.home.join(BACKUP_ENGINE).exists());
}

#[test]
fn a_backup_that_cannot_follow_says_why_and_sends_nothing() {
    let main = Stage::new("refusing main");
    let spare = Stage::new("refused backup");
    let (mut desk, at, key) = main_computer(&main, "0");
    desk.say(SHOW);

    let wrong = "0123456789abcdef0123456789abcdef";
    for (key, why) in [(wrong, "did not accept the key"), (&key, "priority 0")] {
        let said = Backup::open(&spare, at, key).fails();
        assert!(said.contains(why), "{said}");
    }
    spare.rx.set_nonblocking(true).unwrap();
    assert!(spare.rx.recv(&mut [0; 1024]).is_err());

    // Nothing that could change the light is an option.
    for more in [
        ["--cues", "x.json"],
        ["--ui", "7070"],
        ["--priority", "200"],
    ] {
        let out = Command::new(PLAY)
            .args(["--backup", "127.0.0.1:9", "--key", wrong])
            .args(more)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let why = String::from_utf8(out.stderr).unwrap();
        assert!(why.contains("cannot be used with --backup"), "{why}");
    }
    desk.say("q\n");
}

/// Main computer and backup with one home, as on one computer. A second backup
/// that sends is not let in, and input that ends does not end the light.
#[test]
fn one_computer_and_one_sending_backup() {
    let main = Stage::new("one computer");
    let other = Stage::new("second backup");
    let _cleanup = (Cleanup(main.home.clone()), Cleanup(other.home.clone()));
    let spare = Stage {
        home: main.home.clone(),
        rx: std::net::UdpSocket::bind("127.0.0.1:0").unwrap(),
    };
    spare
        .rx
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    // It has no home of its own to stop an engine in.
    let spare = std::mem::ManuallyDrop::new(spare);
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    desk.say("c 1\n");
    main.wait_for(DIMMER, 255);

    let mut backup = Backup::open(&spare, at, &key);
    let out = backup.until("FOLLOWING");
    assert!(out.contains("plugins hold"), "{out}");
    assert!(main.home.join("engine.json").exists());
    assert!(main.home.join(BACKUP_ENGINE).exists());
    same_light(&main, &spare);

    let why = Backup::open(&other, at, &key).fails();
    assert!(why.contains("another backup that sends"), "{why}");
    other.rx.set_nonblocking(true).unwrap();
    assert!(other.rx.recv(&mut [0; 1024]).is_err());

    // Without input it goes on.
    drop(backup.child.stdin.take());
    backup.until("No more input");
    desk.say("c 2\n");
    spare.wait_for(CYAN, 255);
    assert!(backup.child.try_wait().unwrap().is_none());
    // Another start does not tell how to end the light of the one that runs.
    let why = Backup::open(&spare, at, &key).fails();
    assert!(why.contains("already running"), "{why}");
    assert!(!why.contains("--stop"), "{why}");
    drop(backup);
    frames(&spare);

    // Each engine is ended by itself.
    assert!(stop(&main.home, "--stop-backup").contains("has stopped"));
    while !spare.packet().1 {}
    frames(&main);
    desk.say("q\n");
}

/// A state that the engine refuses is not said to be followed.
#[test]
fn a_state_that_is_not_taken_over_is_not_followed() {
    let spare = Stage::new("refused state");
    let key = "0123456789abcdef0123456789abcdef";
    let address = SocketAddr::from(([127, 0, 0, 1], 0));
    let listener = offer::listen(address).unwrap();
    let offer = Offer {
        address,
        key: key.into(),
    };
    // A last command at the end of time, on a clock that is behind: moved to
    // another clock it is past the end.
    let main = Offering::start(&offer, Some(listener), || -10_000_000).unwrap();
    let mut engine = Engine::new().unwrap();
    engine.act(Do::Pause, i64::MAX - 10).unwrap();
    main.publish(Some(engine.loaded()), engine.keep());

    let mut c = Command::new(PLAY);
    c.env("LUMORA_HOME", &spare.home)
        .args(["--backup", &main.address().to_string(), "--key", key]);
    let mut backup = Backup::start(c);
    let out = backup.until("NOT FOLLOWING");
    assert!(!out.contains("FOLLOWING the main"), "{out}");
    backup.say("s\n");
    let out = backup.until("NOT FOLLOWING");
    assert!(!out.contains("Following the main"), "{out}");
    backup.say("q\n");
    backup.until("The backup has stopped");
}

/// A sending backup that hangs does not keep its place, and one whose engine is
/// ended says that nothing is sent and gives the place up.
#[test]
fn the_place_of_a_silent_or_ended_backup_is_free() {
    let main = Stage::new("main of two");
    let first = Stage::new("hung backup");
    let second = Stage::new("replacing backup");
    let _cleanup = (Cleanup(first.home.clone()), Cleanup(second.home.clone()));
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    desk.say("c 1\n");
    main.wait_for(DIMMER, 255);

    let line = Line::to(at);
    let mut hung = Backup::open(&first, line.at, &key);
    hung.until("FOLLOWING");
    line.freeze(true);
    let silent = Instant::now();
    hung.until("GONE");
    let why = Backup::open(&second, at, &key).fails();
    assert!(why.contains("another backup that sends"), "{why}");
    std::thread::sleep(Duration::from_millis(5500).saturating_sub(silent.elapsed()));
    let mut new = Backup::open(&second, at, &key);
    new.until("FOLLOWING");

    // Back again, it finds its place taken and stops sending.
    // Room for what ends the stream.
    first.drain();
    line.freeze(false);
    hung.until("NOTHING IS SENT by this backup");
    while !first.packet().1 {}
    frames(&second);

    // Its engine is ended while it runs.
    assert!(stop(&second.home, "--stop-backup").contains("has stopped"));
    new.until("NOTHING IS SENT");
    let why = new.fails();
    assert!(why.contains("NOTHING IS SENT"), "{why}");
    hung.until("FOLLOWING");
    same_light(&main, &first);
    hung.say("q\n");
    hung.until("The backup has stopped");
    desk.say("q\n");
}
