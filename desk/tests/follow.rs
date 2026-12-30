//! A main computer and its backup, as two sets of programs on this computer.
//! The backup connects through this test, which can cut and freeze the line.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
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
/// Where unit 1 is in a packet for universe 1.
const UNIT_1: std::ops::Range<usize> = 126..126 + 54;

/// The line between the two, on this computer.
struct Line {
    at: SocketAddr,
    frozen: Arc<AtomicBool>,
    /// How late what the main computer sends arrives, in milliseconds.
    late: Arc<AtomicU64>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Line {
    fn to(main: SocketAddr) -> Line {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = Line {
            at: listener.local_addr().unwrap(),
            frozen: Arc::default(),
            late: Arc::default(),
            open: Arc::default(),
        };
        let (frozen, open) = (line.frozen.clone(), line.open.clone());
        let late = line.late.clone();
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
                // Late, and in the same order.
                let (tx, rx) = mpsc::channel::<(Instant, Vec<u8>)>();
                let (late, mut to) = (late.clone(), to);
                let from = from;
                let (mut back, frozen) = (from.try_clone().unwrap(), frozen.clone());
                std::thread::spawn(move || {
                    let mut buffer = [0; 4096];
                    while let Ok(n @ 1..) = to.read(&mut buffer) {
                        let wait = Duration::from_millis(late.load(Ordering::SeqCst));
                        if tx
                            .send((Instant::now() + wait, buffer[..n].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
                std::thread::spawn(move || {
                    for (due, bytes) in rx {
                        std::thread::sleep(due.saturating_duration_since(Instant::now()));
                        while frozen.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        if back.write_all(&bytes).is_err() {
                            break;
                        }
                    }
                    let _ = from.shutdown(Shutdown::Both);
                });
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
    main_with(stage, priority, &[])
}

fn main_with(stage: &Stage, priority: &str, more: &[&str]) -> (Desk, SocketAddr, String) {
    main_at(stage, free(), priority, more)
}

fn main_at(
    stage: &Stage,
    at: SocketAddr,
    priority: &str,
    more: &[&str],
) -> (Desk, SocketAddr, String) {
    let mut c = stage.send("a.json");
    // No backup is there at the start, so it need not listen for long.
    c.env("LUMORA_LISTEN_MS", "200");
    c.args(["--offer", &at.to_string(), "--priority", priority])
        .args(more);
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

/// Wait until the copy of the show has `marker`, which was done last.
#[track_caller]
fn copied(backup: &Stage, marker: &str) -> PathBuf {
    let copy = backup.home.join("backup/show-1.json");
    let start = Instant::now();
    while !std::fs::read_to_string(&copy).is_ok_and(|t| t.contains(marker)) {
        assert!(start.elapsed() < Duration::from_secs(10), "no copy");
        std::thread::sleep(Duration::from_millis(20));
    }
    copy
}

/// All packets that come, from now until it is ended.
struct Recorder {
    packets: Arc<Mutex<Vec<Vec<u8>>>>,
    done: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl Recorder {
    fn start(stage: &Stage) -> Recorder {
        stage.drain();
        let rx = stage.rx.try_clone().unwrap();
        let packets: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let done: Arc<AtomicBool> = Arc::default();
        let (all, end) = (packets.clone(), done.clone());
        let thread = std::thread::spawn(move || {
            let mut buffer = [0; 1024];
            while !end.load(Ordering::SeqCst) {
                // The socket has a timeout, so this ends.
                let Ok(n) = rx.recv(&mut buffer) else { break };
                all.lock().unwrap().push(buffer[..n].to_vec());
            }
        });
        Recorder {
            packets,
            done,
            thread,
        }
    }

    /// Wait for this many more with this priority.
    #[track_caller]
    fn wait(&self, priority: u8, count: usize) {
        let start = Instant::now();
        let from = self.packets.lock().unwrap().len();
        let found = || {
            let packets = self.packets.lock().unwrap();
            packets[from..]
                .iter()
                .filter(|p| p[108] == priority)
                .count()
        };
        while found() < count {
            assert!(start.elapsed() < Duration::from_secs(10), "no {priority}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn end(self) -> Vec<Vec<u8>> {
        self.done.store(true, Ordering::SeqCst);
        self.thread.join().unwrap();
        std::mem::take(&mut self.packets.lock().unwrap())
    }
}

/// What a receiver saw across a take: one source that never stopped, first
/// under the main computer and then with its priority, and nothing moved but
/// what was on its way.
fn went_on(packets: &[Vec<u8>]) {
    let mut universes = std::collections::BTreeMap::<u8, Vec<&Vec<u8>>>::new();
    for p in packets {
        universes.entry(p[114]).or_default().push(p);
    }
    for (universe, all) in universes {
        for two in all.windows(2) {
            let (a, b) = (two[0], two[1]);
            assert_eq!(b[112] & 0x40, 0, "a stream ended");
            assert_eq!(a[22..38], b[22..38], "another source");
            assert_eq!(a[111].wrapping_add(1), b[111], "not in step");
            assert!(a[108] <= b[108], "the priority went back");
        }
        assert_eq!((all[0][108], all[all.len() - 1][108]), (99, 100));
        // Only unit 1 fades. All else stands still.
        let moves = |at: usize| universe == 1 && UNIT_1.contains(&at);
        for p in &all {
            for at in (126..p.len()).filter(|&at| !moves(at)) {
                assert_eq!(p[at], all[0][at], "universe {universe} slot {at}");
            }
        }
        if universe == 1 {
            let last = all[all.len() - 1];
            assert!(all[0][DIMMER] > last[DIMMER] && all[0][CYAN] < last[CYAN]);
            // The fade goes on where it was.
            for two in all.windows(2) {
                let step = |at: usize| i16::from(two[1][at]) - i16::from(two[0][at]);
                assert!((-3..=0).contains(&step(DIMMER)), "{}", step(DIMMER));
                assert!((0..=3).contains(&step(CYAN)), "{}", step(CYAN));
            }
        }
    }
}

#[test]
fn backup_take_starts_the_timelines_that_the_main_computer_played() {
    let main = Stage::new("timelines main");
    let spare = Stage::new("timelines backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    for name in ["Played", "Stood", "Wall"] {
        desk.say(&format!("timeline add {name}\n"));
    }
    desk.say("timeline 1 source 1\ntimeline 2 source 1\n");
    desk.say("timeline 2 start\ntimeline 1 start\ntimeline 3 start\ntimeline 2 stop\n");
    desk.until("timeline 2 Stood is stopped");
    desk.say("save\n");
    copied(&spare, "Wall");
    // Time for the last of it to reach the backup.
    std::thread::sleep(Duration::from_millis(500));
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.say("backup take\n");
    let out = backup.until("Enter or g");
    let out = out + &backup.until("PLAYED ON LUMORA'S CLOCK");
    assert!(out.contains("timeline 1 Played goes on"), "{out}");
    assert!(out.contains("timeline 3 Wall PLAYED"), "{out}");
    assert!(!out.contains("Stood"), "{out}");
    backup.say("timeline\n");
    let out = backup.until("3 Wall: rate");
    assert!(
        out.contains("track 1, offset 00:00:00:00, playing"),
        "{out}"
    );
}

#[test]
fn what_an_earlier_run_of_the_main_computer_played_is_forgotten() {
    let main = Stage::new("timelines rerun main");
    let spare = Stage::new("timelines rerun backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    desk.say("timeline add Played\ntimeline 1 source 1\ntimeline 1 start\nsave\n");
    copied(&spare, "Played");
    std::thread::sleep(Duration::from_millis(500));
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    drop(desk);
    // Started again, it waits, so what it plays does not count.
    let mut c = main.send("a.json");
    c.args(["--offer", &at.to_string()])
        .env("LUMORA_LISTEN_MS", EVER);
    let mut desk = Backup::start(c);
    desk.until("THE BACKUP HAS THE LIGHT");
    backup.until("THE MAIN COMPUTER IS BACK AND SENDS NOTHING");
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.say("backup take\n");
    let out = backup.until("NONE IS STARTED");
    assert!(!out.contains("goes on from"), "{out}");
}

#[test]
fn backup_take_goes_on_from_what_is_on_stage() {
    let main = Stage::new("taken main");
    let spare = Stage::new("taking backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    let line = Line::to(at);
    line.freeze(true);
    let mut backup = Backup::open(&spare, line.at, &key);
    backup.until("Nothing is sent before");
    // Without a state there is nothing to take over.
    backup.say("backup take\n");
    backup.until("NOT TAKEN OVER: no state");
    line.freeze(false);
    backup.until("FOLLOWING");

    // Cue 2 moves only unit 1, slowly, so all else must stand still.
    desk.say("f all\ndimmer 100\nstore 1\nf 1\ncyan 100\ndimmer 40\nstore 2\nclear\n");
    desk.say("time 2 60 60\nf all\ngroup 7 odd\nsubmaster band\n");
    desk.say("effect 2 new absolute dimmer\nc 1\nf 2\nmagenta 50\nmaster 90\n");
    // And more of what a show has, none of which is to be taken for a change.
    desk.say("speedmaster 2 90\nf 3\ndimmer 30\npreset low\nstore 3\nclear\n");
    desk.say("list 2 second\nf 4\ndimmer 70\neffect 2\nstore 1\npriority 7\nmix highest\n");
    desk.say("fader linear 2\nc 1 2\nclear\nlist 1\nf 2\nmagenta 50\n");
    desk.say("name cue 2 final\nsave\n");
    copied(&spare, "final");
    desk.say("r 2\nc 1\n");
    main.wait_until(CYAN, |v| v == 0);
    desk.say("c 2\n");
    main.wait_until(CYAN, |v| v > 0);
    spare.wait_until(CYAN, |v| v > 0);

    let seen = Recorder::start(&spare);
    seen.wait(99, 10);
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.say("s\nbackup take\n");
    backup.until("The main computer is NOT there");
    let out = backup.until("TAKEN OVER. This is an ordinary desk");
    assert!(out.contains("must be stopped"), "{out}");
    assert!(!out.contains("WARNING"), "{out}");
    let out = backup.until("Enter or g");
    assert!(out.contains("sACN priority 100"), "{out}");
    seen.wait(100, 40);
    went_on(&seen.end());
    assert!(spare.home.join("engine.json").exists());
    assert!(!spare.home.join(BACKUP_ENGINE).exists());

    // It is an ordinary desk now.
    backup.say("backup take\n");
    backup.until("this is not a backup");
    backup.say("master 100\nc 1\n");
    spare.wait_for(DIMMER, 255);
    spare.wait_for(CYAN, 0);
    let now = values(&frames(&spare));

    // An engine that crashes does not come back as a backup.
    let killed = Command::new("kill")
        .args(["-9", &worker(&spare, "engine.json").to_string()])
        .status();
    assert!(killed.unwrap().success());
    backup.until("was started again");
    assert_eq!(values(&frames(&spare)), now);
    assert_eq!(spare.packet().0[108], 100);
    backup.say("c 2\n");
    spare.wait_until(CYAN, |v| v > 0);
    backup.say("q!\n");
    while !spare.packet().1 {}
    assert!(backup.child.wait().unwrap().success());
    assert!(!spare.home.join("engine.json").exists());
}

/// What the control page of this computer is told about backups.
fn page_backups(port: u16) -> serde_json::Value {
    page(port)["backups"].clone()
}

fn page(port: u16) -> serde_json::Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let ask = format!("GET /state HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    s.write_all(ask.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1;
    serde_json::from_str(body).unwrap()
}

#[test]
fn a_take_warns_if_the_main_is_heard_and_each_sees_the_other() {
    use serde_json::json;
    let main = Stage::new("heard main");
    let spare = Stage::new("warned backup");
    let dry = Stage::new("dry backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_with(&main, "100", &["--ui", "0"]);
    let out = desk.until("Control page: http://127.0.0.1:");
    let port = out.rsplit("127.0.0.1:").next().unwrap();
    let port: u16 = port.trim().trim_end_matches('/').parse().unwrap();
    assert_eq!(page_backups(port), json!({ "follow": 0, "lost": false }));
    desk.say(SHOW);
    desk.say("c 1\nname cue 2 final\nsave\n");

    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    desk.until("Backups that follow: 1");
    copied(&spare, "final");
    // A dry run takes over as one.
    let mut c = Command::new(PLAY);
    c.env("LUMORA_HOME", &dry.home)
        .args(["--backup", &at.to_string(), "--key", &key]);
    let mut looking = Backup::start(c);
    looking.until("FOLLOWING");
    desk.until("Backups that follow: 2");
    assert_eq!(page_backups(port), json!({ "follow": 2, "lost": false }));
    copied(&dry, "final");
    looking.say("backup take\n");
    let out = looking.until("Dry run: nothing is sent");
    assert!(out.contains("TAKEN OVER"), "{out}");
    desk.until("A BACKUP IS LOST. Backups that follow: 1");
    assert_eq!(page_backups(port), json!({ "follow": 1, "lost": true }));
    looking.say("q!\n");

    backup.say("s\nbackup take\n");
    backup.until("The main computer is there");
    let out = backup.until("TAKEN OVER");
    assert!(
        out.contains("WARNING: THE MAIN COMPUTER IS STILL HEARD"),
        "{out}"
    );
    desk.until("A BACKUP IS LOST. Backups that follow: 0");
    assert_eq!(page_backups(port), json!({ "follow": 0, "lost": true }));
    spare.drain();
    let start = Instant::now();
    while spare.packet().0[108] != 100 {
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    // Only the computer of a backup can.
    desk.say("backup take\n");
    desk.until("this is not a backup");
    backup.say("q!\n");
    while !spare.packet().1 {}
    desk.say("q\n");
}

#[test]
fn a_take_that_fails_leaves_the_backup_following() {
    let main = Stage::new("main beside");
    let _cleanup = Cleanup(main.home.clone());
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
    desk.say("c 1\nname cue 2 final\nsave\n");
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    copied(&spare, "final");

    backup.say("backup take\n");
    let out = backup.until("This stays a backup");
    assert!(out.contains("still sends on this computer"), "{out}");
    assert_eq!(spare.packet().0[108], 99);
    desk.say("c 2\n");
    spare.wait_for(CYAN, 255);
    same_light(&main, &spare);
    backup.say("s\nq\n");
    backup.until("Following the main computer");
    backup.until("The backup has stopped");
    desk.say("q\n");
}

/// Also after the backup program was started again without the main computer.
#[test]
fn a_copy_that_is_not_what_is_on_stage_is_taken_only_anyway() {
    let main = Stage::new("main with a change");
    let spare = Stage::new("backup with another copy");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    desk.say("c 1\nname cue 2 final\nsave\n");
    main.wait_for(DIMMER, 255);
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    let copy = copied(&spare, "final");
    spare.wait_for(DIMMER, 255);
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    drop(backup);
    let text = std::fs::read_to_string(&copy).unwrap();
    std::fs::write(&copy, text.replace("final", "older")).unwrap();
    let now = values(&frames(&spare));

    let mut backup = Backup::open(&spare, at, &key);
    backup.until("goes on sending the last state");
    backup.say("backup take\n");
    let out = backup.until("This stays a backup");
    assert!(out.contains("the cue lists differ"), "{out}");
    assert_eq!(values(&frames(&spare)), now);
    assert_eq!(spare.packet().0[108], 99);
    backup.say("backup take anyway\n");
    backup.until("Enter or g");
    spare.drain();
    let start = Instant::now();
    while spare.packet().0[108] != 100 {
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(values(&frames(&spare)), now);

    // As on a backup, only q ends what is sent, not the end of the input.
    drop(backup.child.stdin.take());
    backup.until("No more input. The desk goes on");
    for _ in 0..10 {
        assert_eq!(values(&frames(&spare)), now);
    }
    assert!(backup.child.try_wait().unwrap().is_none());
    drop(backup);
    assert_eq!(values(&frames(&spare)), now);
    assert!(spare.stop_engine().contains("has stopped"));
    while !spare.packet().1 {}
}

#[test]
fn art_net_is_sent_once_the_backup_has_taken_over() {
    let main = Stage::new("main with art-net");
    let spare = Stage::new("backup with art-net");
    let _cleanup = Cleanup(spare.home.clone());
    let node = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    let sacn = spare.rx.local_addr().unwrap();
    let artnet = node.local_addr().unwrap();
    desk.say(&format!(
        "output all sacn {sacn}\noutput 1 add artnet {artnet}\nname cue 2 final\nsave\n"
    ));
    let mut c = Command::new(PLAY);
    c.env("LUMORA_HOME", &spare.home)
        .args(["--backup", &at.to_string(), "--key", &key])
        .args(["--send", "--interface", "127.0.0.1"]);
    let mut backup = Backup::start(c);
    backup.until("FOLLOWING");
    copied(&spare, "final");
    spare.wait_until(DIMMER, |_| true);
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    node.set_nonblocking(true).unwrap();
    assert!(node.recv(&mut [0; 1024]).is_err());

    backup.say("backup take\n");
    backup.until("Enter or g");
    node.set_nonblocking(false).unwrap();
    node.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut packet = [0; 1024];
    node.recv(&mut packet).unwrap();
    assert_eq!(&packet[..8], b"Art-Net\0");
    backup.say("q!\n");
    while !spare.packet().1 {}
}

#[test]
fn a_main_that_refuses_the_backup_is_said_to_be_there() {
    let main = Stage::new("main with a new key");
    let spare = Stage::new("backup with the old key");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    assert!(desk.child.wait().unwrap().success());
    // The key stays from start to start unless its file is deleted.
    std::fs::remove_file(main.home.join("offer-key")).unwrap();
    let (mut desk, _, _) = main_at(&main, at, "100", &[]);
    backup.until("did not accept the key");
    backup.say("s\n");
    let out = backup.until("goes on by itself from the last state");
    assert!(out.contains("IS THERE, BUT REFUSES"), "{out}");
    assert!(!out.contains("GONE") && !out.contains("NOT there"), "{out}");
    backup.say("q\n");
    backup.until("The backup has stopped");
    desk.say("q\n");
}

#[test]
fn an_old_main_that_comes_back_after_a_take_is_told_of() {
    let main = Stage::new("main that comes back");
    let spare = Stage::new("backup that took over");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    desk.say("c 1\nname cue 2 final\nsave\n");
    let line = Line::to(at);
    let mut backup = Backup::open(&spare, line.at, &key);
    backup.until("FOLLOWING");
    copied(&spare, "final");
    line.freeze(true);
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.say("backup take\n");
    let out = backup.until("Enter or g");
    assert!(!out.contains("STILL HEARD"), "{out}");
    line.freeze(false);
    backup.until("THE OLD MAIN COMPUTER IS HEARD");
    // Nothing is taken from it, and the desk goes on.
    backup.say("s\nq!\n");
    while !spare.packet().1 {}
    desk.say("q\n");
}

/// Passes on what the main computer says, and while `on` with a master that is
/// nearly down, so that the backup gets another state than the main has.
fn dimming(main: SocketAddr) -> (SocketAddr, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let on: Arc<AtomicBool> = Arc::default();
    let dim = on.clone();
    // These threads end with the test.
    std::thread::spawn(move || {
        for from in listener.incoming().flatten() {
            let Ok(to) = TcpStream::connect(main) else {
                continue;
            };
            let (mut up, mut said) = (from.try_clone().unwrap(), to.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut up, &mut said);
                let _ = said.shutdown(Shutdown::Both);
            });
            let (dim, mut down) = (dim.clone(), from);
            std::thread::spawn(move || {
                for line in BufReader::new(to).lines().map_while(Result::ok) {
                    let line = match dim.load(Ordering::SeqCst) {
                        true => line.replace("\"master\":65535", "\"master\":1000"),
                        false => line,
                    };
                    if writeln!(down, "{line}").is_err() {
                        break;
                    }
                }
                let _ = down.shutdown(Shutdown::Both);
            });
        }
    });
    (at, on)
}

/// Wait for the control page of the main computer to say this of its backup.
#[track_caller]
fn page_says(port: u16, wanted: &str) {
    let start = Instant::now();
    loop {
        let said = page(port)["backup_ready"].clone();
        if said == wanted {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "still {said}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn both_say_whether_the_backup_is_in_step() {
    const READY: &str = "BACKUP READY";
    const DIFFERS: &str = "BACKUP NOT READY: what the backup sends differs from the main computer";
    const OLD: &str = "BACKUP NOT READY: the state of the backup is more than three seconds old";
    let main = Stage::new("main in step");
    let spare = Stage::new("backup in step");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_with(&main, "100", &["--ui", "0"]);
    let out = desk.until("Control page: http://127.0.0.1:");
    let port = out.rsplit("127.0.0.1:").next().unwrap();
    let port: u16 = port.trim().trim_end_matches('/').parse().unwrap();
    desk.say(SHOW);
    desk.say("c 1\n");
    main.wait_for(DIMMER, 255);
    assert_eq!(page(port)["backup_ready"], serde_json::Value::Null);

    let line = Line::to(at);
    let (through, dim) = dimming(line.at);
    let mut backup = Backup::open(&spare, through, &key);
    backup.until(READY);
    page_says(port, READY);
    desk.until(READY);

    // The backup gets another state.
    dim.store(true, Ordering::SeqCst);
    desk.say("c 2\n");
    backup.until(DIFFERS);
    page_says(port, DIFFERS);
    desk.until(DIFFERS);
    // The main computer sends as before.
    main.wait_for(CYAN, 255);
    assert_eq!(main.packet().0[DIMMER], 102);
    backup.say("s\n");
    backup.until(DIFFERS);

    dim.store(false, Ordering::SeqCst);
    desk.say("c 1\n");
    backup.until(READY);
    page_says(port, READY);
    desk.until(READY);
    same_light(&main, &spare);

    // Nothing comes through, in either direction.
    line.freeze(true);
    page_says(port, OLD);
    desk.until(OLD);
    backup.until("BACKUP NOT READY");
    line.freeze(false);
    backup.until(READY);
    page_says(port, READY);

    // After a new connection it is not ready before something has matched.
    dim.store(true, Ordering::SeqCst);
    line.freeze(true);
    backup.until("THE MAIN COMPUTER IS GONE");
    line.freeze(false);
    let out = backup.until(DIFFERS);
    assert!(!out.contains(READY), "{out}");
    backup.say("q\n");
    backup.until("The backup has stopped");
    desk.say("q\n");
}

/// Its packets go to the broadcast address of loopback, which the system
/// refuses, so nothing is sent at all.
#[test]
fn a_backup_that_cannot_send_is_not_ready() {
    const CANNOT: &str = "BACKUP NOT READY: the backup cannot send";
    let main = Stage::new("main of a mute backup");
    let spare = Stage::new("mute backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_with(&main, "100", &["--ui", "0"]);
    let out = desk.until("Control page: http://127.0.0.1:");
    let port = out.rsplit("127.0.0.1:").next().unwrap();
    let port: u16 = port.trim().trim_end_matches('/').parse().unwrap();
    desk.say(SHOW);
    desk.say("c 1\n");
    let mut c = Command::new(PLAY);
    c.env("LUMORA_HOME", &spare.home)
        .args(["--backup", &at.to_string(), "--key", &key])
        .args(["--send", "--interface", "127.0.0.1"])
        .args(["--unicast", "127.255.255.255:9"]);
    let mut backup = Backup::start(c);
    backup.until(CANNOT);
    page_says(port, CANNOT);
    desk.until(CANNOT);
    backup.say("s\n");
    backup.until(CANNOT);
    backup.say("q\n");
    backup.until("The backup has stopped");
    desk.say("q\n");
}

/// Longer than any test waits, so that only what a backup says ends it.
const EVER: &str = "600000";

/// An address for a program to offer on, which is bound only later. Its port is
/// below those that the system hands out by itself (from 32768 on Linux), or
/// another test could be given it first, and the program would not start.
fn free() -> SocketAddr {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        // Each gets another, and another run of the tests starts elsewhere.
        let n = std::process::id().wrapping_mul(101);
        let n = n.wrapping_add(NEXT.fetch_add(1, Ordering::SeqCst));
        let at = SocketAddr::from(([127, 0, 0, 1], 20000 + (n % 12000) as u16));
        if TcpListener::bind(at).is_ok() {
            return at;
        }
    }
}

/// A main computer that offers its state, run as [`Backup`] is, so that no
/// wait for what it says is for ever. Returns it and its key.
fn start_main(stage: &Stage, at: SocketAddr, envs: &[(&str, &str)]) -> (Backup, String) {
    let mut c = stage.send("a.json");
    c.args(["--offer", &at.to_string()])
        .envs(envs.iter().copied());
    let mut main = Backup::start(c);
    let out = main.until("It is not encrypted");
    let key = out.split("with the key ").nth(1).unwrap();
    let key = key.split_whitespace().next().unwrap().to_string();
    (main, key)
}

fn quit(mut main: Backup) {
    main.say("q\n");
    let start = Instant::now();
    while main.child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "goes on");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A backup that sends to where the main computer does, so that one receiver
/// sees both.
fn backup_beside(main: &Stage, spare: &Stage, at: SocketAddr, key: &str) -> Backup {
    let mut c = Backup::command(main, at, key);
    c.env("LUMORA_HOME", &spare.home);
    Backup::start(c)
}

/// Wait for a frame of universe 1 with this priority that fits.
#[track_caller]
fn wait_from(stage: &Stage, priority: u8, fits: impl Fn(&[u8]) -> bool) {
    stage.drain();
    let start = Instant::now();
    loop {
        let (p, ends) = stage.packet();
        if !ends && p[108] == priority && fits(&p) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no such frame");
    }
}

/// Only the backup sends, for long enough to be sure.
#[track_caller]
fn only_the_backup_sends(stage: &Stage) {
    let seen = Recorder::start(stage);
    seen.wait(99, 40);
    let packets = seen.end();
    assert!(
        packets.iter().all(|p| p[108] == 99),
        "the main computer sends"
    );
}

#[test]
fn a_main_that_is_started_again_waits_and_main_take_goes_on() {
    let main = Stage::new("main started again");
    let spare = Stage::new("backup with the light");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_LISTEN_MS", "200")]);
    desk.until("NO BACKUP WAS HEARD. SENDING");
    let mut backup = backup_beside(&main, &spare, at, &key);
    backup.until("FOLLOWING");
    desk.say("f all\ndimmer 100\nstore 1\nf 1\ncyan 100\ndimmer 40\nstore 2\nclear\n");
    desk.say("time 2 20 20\nname cue 2 final\nsave\n");
    copied(&spare, "final");
    desk.say("c 1\n");
    wait_from(&main, 99, |p| p[DIMMER] == 255);
    desk.say("c 2\n");
    wait_from(&main, 99, |p| p[DIMMER] < 235);
    quit(desk);
    backup.until("THE MAIN COMPUTER IS GONE");

    // With the same key, and it listens for as long as it takes to be told.
    let mut c = main.send("a.json");
    c.args(["--offer", &at.to_string()])
        .env("LUMORA_LISTEN_MS", EVER);
    let mut desk = Backup::start(c);
    let out = desk.until("It is not encrypted");
    assert!(out.contains(&key), "another key");
    assert!(
        out.contains("NOTHING IS SENT from this computer yet"),
        "{out}"
    );
    assert!(!out.contains("SENDING"), "{out}");
    desk.until("THIS COMPUTER SENDS NOTHING: THE BACKUP HAS THE LIGHT");
    backup.until("THE MAIN COMPUTER IS BACK AND SENDS NOTHING");
    only_the_backup_sends(&main);
    // Only the person at the main computer can.
    backup.say("main take\n");
    backup.until("takes no commands");

    // An engine that crashes while it waits goes on waiting.
    let killed = Command::new("kill")
        .args(["-9", &worker(&main, "engine.json").to_string()])
        .status();
    assert!(killed.unwrap().success());
    desk.until("was started again");
    desk.until("THE BACKUP HAS THE LIGHT");
    only_the_backup_sends(&main);

    // A desk that is started again does not say that anything is sent.
    drop(desk);
    let (mut desk, _) = start_main(&main, at, &[]);
    let out = desk.until("THE BACKUP HAS THE LIGHT");
    assert!(!out.contains("SENDING"), "{out}");
    only_the_backup_sends(&main);

    let seen = Recorder::start(&main);
    seen.wait(99, 10);
    desk.say("main take\n");
    desk.until("TAKEN BACK from the backup");
    backup.until("FOLLOWING the main computer");
    seen.wait(100, 40);
    seen.wait(99, 40);
    let packets = seen.end();
    let ones: Vec<_> = packets.iter().filter(|p| p[114] == 1).collect();
    assert!(ones.iter().all(|p| p[112] & 0x40 == 0), "a stream ended");
    for two in ones.windows(2) {
        let step = |at: usize| i16::from(two[1][at]) - i16::from(two[0][at]);
        // The fade goes on. The two are a moment apart at most.
        assert!((-3..=1).contains(&step(DIMMER)), "{}", step(DIMMER));
        assert!((-1..=3).contains(&step(CYAN)), "{}", step(CYAN));
        for at in (126..two[0].len()).filter(|at| !UNIT_1.contains(at)) {
            assert_eq!(two[1][at], ones[0][at], "slot {at}");
        }
    }
    let (first, last) = (ones[0], ones[ones.len() - 1]);
    assert!(last[DIMMER] < first[DIMMER] && last[DIMMER] > 102);

    // The backup follows.
    desk.say("c 1\n");
    wait_from(&main, 100, |p| p[DIMMER] == 255 && p[CYAN] == 0);
    wait_from(&main, 99, |p| p[DIMMER] == 255 && p[CYAN] == 0);
    desk.say("main take\n");
    desk.until("does not wait");
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn with_another_show_or_without_the_backup_main_take_needs_anyway() {
    let main = Stage::new("main with another show");
    let spare = Stage::new("backup that goes away");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_LISTEN_MS", "200")]);
    let mut backup = backup_beside(&main, &spare, at, &key);
    backup.until("FOLLOWING");
    desk.say(SHOW);
    desk.say("c 1\nname cue 2 final\nsave\n");
    copied(&spare, "final");
    wait_from(&main, 99, |p| p[DIMMER] == 255);
    quit(desk);
    backup.until("THE MAIN COMPUTER IS GONE");
    let show = main.home.join("a.json");
    let text = std::fs::read_to_string(&show).unwrap();
    std::fs::write(&show, text.replace("final", "older")).unwrap();

    let (mut desk, _) = start_main(&main, at, &[("LUMORA_LISTEN_MS", EVER)]);
    desk.until("THE BACKUP HAS THE LIGHT");
    desk.say("main take\n");
    let out = desk.until("main take anyway");
    assert!(out.contains("the cue lists differ"), "{out}");
    only_the_backup_sends(&main);

    // The backup dies while the main computer waits.
    drop(backup);
    assert!(stop(&spare.home, "--stop-backup").contains("has stopped"));
    desk.until("THE BACKUP THAT HAD THE LIGHT IS NOT HEARD");
    desk.say("main take\n");
    let out = desk.until("main take anyway takes over");
    assert!(
        out.contains("no backup that has the light is heard"),
        "{out}"
    );
    main.drain();
    main.rx.set_nonblocking(true).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(main.rx.recv(&mut [0; 1024]).is_err(), "something is sent");
    main.rx.set_nonblocking(false).unwrap();
    desk.say("main take anyway\n");
    desk.until("NOTHING WAS TAKEN FROM THE BACKUP");
    desk.say("c 1\n");
    wait_from(&main, 100, |p| p[DIMMER] == 255);
    quit(desk);
}

#[test]
fn a_main_waits_only_for_a_backup_that_has_the_light() {
    let main = Stage::new("main alone");
    let spare = Stage::new("backup at the same start");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_LISTEN_MS", "200")]);
    let out = desk.until("NO BACKUP WAS HEARD. SENDING");
    assert!(out.contains("backup computer, CHECK IT NOW"), "{out}");
    desk.say(SHOW);
    desk.say("c 1\n");
    wait_from(&main, 100, |p| p[DIMMER] == 255);
    desk.say("main take\n");
    desk.until("does not wait");
    quit(desk);

    // Both start at once: the backup has nothing yet.
    let mut backup = backup_beside(&main, &spare, at, &key);
    backup.until("Nothing is sent before");
    let (mut desk, _) = start_main(&main, at, &[("LUMORA_LISTEN_MS", EVER)]);
    desk.until("does not have the light. SENDING");
    backup.until("FOLLOWING");
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);

    // Without --offer nothing is listened for.
    let mut c = main.send("a.json");
    c.env("LUMORA_LISTEN_MS", EVER);
    let mut desk = Backup::start(c);
    desk.say("c 1\n");
    wait_from(&main, 100, |p| p[DIMMER] == 255);
    quit(desk);
}

#[test]
fn a_lost_connection_does_not_make_a_running_main_wait() {
    let main = Stage::new("main that stays");
    let spare = Stage::new("backup that was cut off");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_LISTEN_MS", "200")]);
    desk.say(SHOW);
    desk.say("c 1\n");
    let line = Line::to(at);
    let mut backup = backup_beside(&main, &spare, line.at, &key);
    backup.until("FOLLOWING");
    line.freeze(true);
    backup.until("THE MAIN COMPUTER IS GONE");
    let seen = Recorder::start(&main);
    line.freeze(false);
    let out = backup.until("FOLLOWING");
    assert!(!out.contains("SENDS NOTHING"), "{out}");
    seen.wait(100, 40);
    let mains = seen.end();
    assert!(mains.iter().all(|p| p[112] & 0x40 == 0));
    desk.say("c 2\n");
    wait_from(&main, 100, |p| p[CYAN] == 255);
    wait_from(&main, 99, |p| p[CYAN] == 255);
    desk.say("main take\n");
    let out = desk.until("does not wait");
    assert!(!out.contains("SENDS NOTHING"), "{out}");
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn an_engine_that_has_not_run_for_a_while_listens_again() {
    let main = Stage::new("main that slept");
    let spare = Stage::new("backup of a sleeper");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    // It listens for as long as usual, as the backup has to come again.
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_STALL_MS", "1000")]);
    desk.say(SHOW);
    desk.say("c 1\n");
    desk.until("NO BACKUP WAS HEARD. SENDING");
    let mut backup = backup_beside(&main, &spare, at, &key);
    backup.until("FOLLOWING");
    wait_from(&main, 99, |p| p[DIMMER] == 255);

    // As while the computer sleeps, but not so long that the engine is taken
    // to hang.
    let engine = worker(&main, "engine.json").to_string();
    let signal = |which: &str| {
        let done = Command::new("kill").args([which, &engine]).status();
        assert!(done.unwrap().success());
    };
    signal("-STOP");
    std::thread::sleep(Duration::from_millis(1500));
    // From before it goes on, so that not one frame of it is missed.
    let seen = Recorder::start(&main);
    signal("-CONT");
    let said = desk.until("THE BACKUP HAS THE LIGHT");
    seen.wait(99, 40);
    let all = seen.end();
    // Of each frame that should not be: where it was among all, its priority,
    // number, universe, options and the start of its source.
    let late: Vec<_> = (all.iter().enumerate())
        .filter(|(_, p)| p[108] != 99)
        .map(|(n, p)| (n, p[108], p[111], p[114], p[112], &p[22..26]))
        .collect();
    assert!(
        late.is_empty(),
        "a frame after the sleep: {late:?} of {}, the first from {:?}, and the main said {said}",
        all.len(),
        &all[0][22..26]
    );
    desk.say("main take\n");
    desk.until("TAKEN BACK from the backup");
    backup.until("FOLLOWING");
    wait_from(&main, 100, |p| p[DIMMER] == 255);
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn a_main_waits_for_a_computer_that_has_taken_over() {
    let main = Stage::new("main that was replaced");
    let spare = Stage::new("backup that is the desk");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_LISTEN_MS", "200")]);
    let mut backup = backup_beside(&main, &spare, at, &key);
    backup.until("FOLLOWING");
    desk.say(SHOW);
    desk.say("c 1\nname cue 2 final\nsave\n");
    copied(&spare, "final");
    wait_from(&main, 99, |p| p[DIMMER] == 255);
    quit(desk);
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.say("backup take\n");
    backup.until("Enter or g");
    // The desk that took over is started again, on the engine that goes on.
    drop(backup);
    let record = spare.home.join("engine.taken");
    assert!(record.exists());
    let mut c = main.send("unused.json");
    c.env("LUMORA_HOME", &spare.home);
    c.arg("--cues").arg(spare.home.join("backup/show-1.json"));
    let mut backup = Backup::start(c);
    backup.until("The engine was still running");

    let (mut desk, _) = start_main(&main, at, &[("LUMORA_LISTEN_MS", EVER)]);
    desk.until("another computer has done backup take");
    backup.until("THE OLD MAIN COMPUTER IS HEARD");
    let seen = Recorder::start(&main);
    seen.wait(100, 40);
    let packets = seen.end();
    let first = &packets[0][22..38];
    assert!(packets.iter().all(|p| &p[22..38] == first), "two send");
    quit(desk);
    // With its engine, what was to be told goes.
    backup.say("q!\n");
    let start = Instant::now();
    while record.exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "still there");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The backup is there, but cannot prove that it is the one, so it cannot be
/// known whether it holds the light.
#[test]
fn a_main_waits_for_a_backup_with_another_key() {
    let main = Stage::new("main with a lost key");
    let spare = Stage::new("backup with the lost key");
    let _cleanup = Cleanup(spare.home.clone());
    let at = free();
    let (mut desk, key) = start_main(&main, at, &[("LUMORA_LISTEN_MS", "200")]);
    let mut backup = backup_beside(&main, &spare, at, &key);
    backup.until("FOLLOWING");
    desk.say(SHOW);
    desk.say("c 1\n");
    wait_from(&main, 99, |p| p[DIMMER] == 255);
    quit(desk);
    backup.until("THE MAIN COMPUTER IS GONE");
    std::fs::remove_file(main.home.join("offer-key")).unwrap();

    let (mut desk, new) = start_main(&main, at, &[("LUMORA_LISTEN_MS", EVER)]);
    assert_ne!(new, key);
    desk.until("is not let in, as it has another key");
    only_the_backup_sends(&main);
    desk.say("main take\n");
    desk.until("main take anyway takes over");
    only_the_backup_sends(&main);
    desk.say("main take anyway\n");
    desk.until("CHECK THE BACKUP COMPUTER");
    wait_from(&main, 100, |_| true);
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn a_main_waits_for_a_backup_of_another_version() {
    let main = Stage::new("main of a newer version");
    let at = free();
    let (mut desk, _) = start_main(&main, at, &[("LUMORA_LISTEN_MS", EVER)]);
    // As a backup from before says hello, and hangs up on the answer.
    let mut old = TcpStream::connect(at).unwrap();
    old.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let nonce = "0".repeat(32);
    let hello = format!("{{\"lumora\":35,\"nonce\":\"{nonce}\",\"sends\":\"old\"}}\n");
    old.write_all(hello.as_bytes()).unwrap();
    let mut answer = String::new();
    BufReader::new(&old).read_line(&mut answer).unwrap();
    drop(old);
    desk.until("another version of Lumora is there");
    // It goes on waiting when that one has gone.
    desk.until("IS NOT HEARD");
    main.rx.set_nonblocking(true).unwrap();
    assert!(main.rx.recv(&mut [0; 1024]).is_err(), "something is sent");
    main.rx.set_nonblocking(false).unwrap();
    desk.say("main take anyway\n");
    desk.until("CHECK THE BACKUP COMPUTER");
    wait_from(&main, 100, |_| true);
    quit(desk);
}

/// No computer has an address of TEST-NET-3.
const NO_CARD: &str = "203.0.113.1";

#[test]
fn a_missing_card_is_said_also_while_nothing_is_sent() {
    let main = Stage::new("main that listens with a card missing");
    let mut c = main.send("a.json");
    c.env("LUMORA_LISTEN_MS", "600000");
    c.args(["--offer", &free().to_string(), "--second", NO_CARD]);
    // Not as a `Desk`, which would wait for ever for what is not said.
    let mut desk = Backup::start(c);
    desk.until("NOTHING IS SENT");
    desk.until("203.0.113.1 (--second) IS MISSING");
    main.rx.set_nonblocking(true).unwrap();
    assert!(main.rx.recv(&mut [0; 1024]).is_err());
    desk.say("q\n");
}

#[test]
fn a_backup_with_one_bad_card_is_ready_and_says_which() {
    let main = Stage::new("main of a backup with one card");
    let spare = Stage::new("backup with one card");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say(SHOW);
    let mut c = Backup::command(&spare, at, &key);
    c.args(["--second", NO_CARD]);
    let mut backup = Backup::start(c);
    let out = backup.until("BACKUP READY, but its second network card (--second) has trouble");
    assert!(out.contains("203.0.113.1 (--second) IS MISSING"), "{out}");
    assert!(!out.contains("cannot send"), "{out}");
    desk.until("BACKUP READY, but its second network card");
    backup.say("q\n");
    backup.until("The backup has stopped");
    desk.say("q\n");
}

/// A main computer on two networks, which here are two lines to two addresses.
fn on_two_networks(stage: &Stage, envs: &str) -> (Backup, [SocketAddr; 2], String) {
    let at = [free(), free()];
    let mut c = stage.send("a.json");
    c.args(["--offer", &at[0].to_string(), "--offer", &at[1].to_string()])
        .args(["--fade", "0"])
        .env("LUMORA_LISTEN_MS", envs);
    let mut main = Backup::start(c);
    let out = main.until("It is not encrypted");
    assert!(out.contains(&format!("And at {}", at[1])), "{out}");
    let key = out.split("with the key ").nth(1).unwrap();
    let key = key.split_whitespace().next().unwrap().to_string();
    (main, at, key)
}

#[test]
fn on_two_networks_the_main_is_gone_only_when_both_are_quiet() {
    let main = Stage::new("main on two networks");
    let spare = Stage::new("backup on two networks");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = on_two_networks(&main, "200");
    desk.say(SHOW);
    desk.say("c 1\n");
    let lines = [Line::to(at[0]), Line::to(at[1])];
    let mut c = Backup::command(&spare, lines[0].at, &key);
    c.args(["--backup", &lines[1].at.to_string()]);
    let mut backup = Backup::start(c);
    let mut out = backup.until("FOLLOWING");
    if !out.contains(" too") {
        out += &backup.until(" too");
    }
    assert!(!out.contains("another backup"), "{out}");
    // Both connections are one backup.
    desk.until("Backups that follow: 1");
    desk.until("BACKUP READY");
    same_light(&main, &spare);

    // What comes late on one network does not undo what is newer.
    lines[1].late.store(1500, Ordering::SeqCst);
    desk.say("c 2\n");
    spare.wait_for(CYAN, 255);
    desk.say("c 1\n");
    spare.wait_until(CYAN, |v| v == 0);
    let until = Instant::now() + Duration::from_millis(2000);
    while Instant::now() < until {
        assert_eq!(frames(&spare)[0][CYAN], 0, "an older state came back");
    }
    lines[1].late.store(0, Ordering::SeqCst);

    // One network goes, and then the other.
    for (first, second) in [(0, 1), (1, 0)] {
        lines[first].freeze(true);
        let out = backup.until("still heard on the other network");
        assert!(!out.contains("IS GONE"), "{out}");
        desk.say("c 2\n");
        spare.wait_for(CYAN, 255);
        desk.say("c 1\n");
        spare.wait_until(CYAN, |v| v == 0);
        let cut = Instant::now();
        lines[second].freeze(true);
        backup.until("THE MAIN COMPUTER IS GONE: nothing has come for three seconds");
        assert!(cut.elapsed() >= Duration::from_millis(2500));
        desk.say("c 2\n");
        main.wait_for(CYAN, 255);
        assert_eq!(spare.packet().0[CYAN], 0);
        // It follows again on either one.
        lines[first].freeze(false);
        backup.until("FOLLOWING");
        spare.wait_for(CYAN, 255);
        desk.say("c 1\n");
        spare.wait_until(CYAN, |v| v == 0);
        lines[second].freeze(false);
        backup.until(" too");
    }
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn main_take_works_over_the_second_network() {
    let main = Stage::new("main taking over one network");
    let spare = Stage::new("backup giving over one network");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = on_two_networks(&main, "200");
    let lines = [Line::to(at[0]), Line::to(at[1])];
    let mut c = Backup::command(&main, lines[0].at, &key);
    c.env("LUMORA_HOME", &spare.home)
        .args(["--backup", &lines[1].at.to_string()]);
    let mut backup = Backup::start(c);
    backup.until("FOLLOWING");
    desk.say(SHOW);
    desk.say("c 1\nname cue 2 final\nsave\n");
    copied(&spare, "final");
    wait_from(&main, 99, |p| p[DIMMER] == 255);
    quit(desk);
    backup.until("THE MAIN COMPUTER IS GONE");

    // The first network is gone when the main computer is back.
    lines[0].freeze(true);
    let mut c = main.send("a.json");
    c.args(["--offer", &at[0].to_string(), "--offer", &at[1].to_string()])
        .env("LUMORA_LISTEN_MS", EVER);
    let mut desk = Backup::start(c);
    desk.until("THE BACKUP HAS THE LIGHT");
    backup.until("THE MAIN COMPUTER IS BACK AND SENDS NOTHING");
    desk.say("main take\n");
    desk.until("TAKEN BACK from the backup");
    backup.until("FOLLOWING the main computer");
    wait_from(&main, 100, |p| p[DIMMER] == 255);
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn a_main_that_waits_is_not_followed_over_a_link_that_is_silent() {
    let main = Stage::new("main that slept on two networks");
    let spare = Stage::new("backup with a silent link");
    let _cleanup = Cleanup(spare.home.clone());
    let at = [free(), free()];
    let mut c = main.send("a.json");
    c.args(["--offer", &at[0].to_string(), "--offer", &at[1].to_string()])
        .env("LUMORA_STALL_MS", "500");
    let mut desk = Backup::start(c);
    let out = desk.until("It is not encrypted");
    let key = out.split("with the key ").nth(1).unwrap();
    let key = key.split_whitespace().next().unwrap().to_string();
    desk.say(SHOW);
    desk.say("c 1\n");
    desk.until("NO BACKUP WAS HEARD. SENDING");
    let lines = [Line::to(at[0]), Line::to(at[1])];
    let mut c = Backup::command(&main, lines[0].at, &key);
    c.env("LUMORA_HOME", &spare.home)
        .args(["--backup", &lines[1].at.to_string()]);
    let mut backup = Backup::start(c);
    backup.until(" too");
    wait_from(&main, 99, |p| p[DIMMER] == 255);

    // Open, and nothing comes through. Then the main computer sleeps.
    lines[0].freeze(true);
    let engine = worker(&main, "engine.json").to_string();
    let signal = |which: &str| {
        let done = Command::new("kill").args([which, &engine]).status();
        assert!(done.unwrap().success());
    };
    signal("-STOP");
    std::thread::sleep(Duration::from_millis(800));
    signal("-CONT");
    desk.until("THE BACKUP HAS THE LIGHT");
    backup.until("SENDS NOTHING");
    backup.say("s\n");
    let out = backup.until("This backup has the light until");
    assert!(!out.contains("Following the main computer"), "{out}");
    desk.say("main take\n");
    desk.until("TAKEN BACK from the backup");
    backup.until("FOLLOWING");
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(desk);
}

#[test]
fn an_offer_address_that_cannot_be_had_does_not_stop_the_main() {
    for taken in [0, 1] {
        let main = Stage::new("main with one address");
        let holder = TcpListener::bind("127.0.0.1:0").unwrap();
        let held = holder.local_addr().unwrap();
        let mut at = [free(), free()];
        at[taken] = held;
        let mut c = main.send("a.json");
        c.args(["--offer", &at[0].to_string(), "--offer", &at[1].to_string()])
            .env("LUMORA_LISTEN_MS", "200");
        let mut desk = Backup::start(c);
        let out = desk.until("It is not encrypted");
        assert!(
            out.contains(&format!("NOT LISTENING for backups at {held}")),
            "{out}"
        );
        assert!(!out.contains(&format!("at {held} with")), "{out}");
        assert!(!out.contains(&format!("And at {held}")), "{out}");
        let key = out.split("with the key ").nth(1).unwrap();
        let key = key.split_whitespace().next().unwrap().to_string();
        let other = at[1 - taken];
        lumora_engine::client::Backup::connect(other, &key).unwrap();
        // It is tried again.
        drop(holder);
        let start = Instant::now();
        while let Err(why) = lumora_engine::client::Backup::connect(held, &key) {
            assert!(start.elapsed() < Duration::from_secs(10), "{why}");
            std::thread::sleep(Duration::from_millis(100));
        }
        quit(desk);
    }
}

#[test]
fn a_network_address_that_cannot_be_had_does_not_stop_the_desk() {
    let main = Stage::new("desk without its network");
    let mut c = main.send("a.json");
    // An address for examples, which no computer has.
    c.args(["--ui", "0", "--network", "203.0.113.1"]);
    let mut desk = Backup::start(c);
    desk.until("NOT SERVED to users on the network at 203.0.113.1");
    desk.until("Control page");
    desk.say("c 1\n");
    quit(desk);
}

#[test]
fn another_computer_with_the_key_does_not_take_the_place_of_the_main() {
    let main = Stage::new("main that is followed");
    let other = Stage::new("old main that comes back");
    let spare = Stage::new("backup of one of two");
    let _cleanup = Cleanup(spare.home.clone());
    let at = [free(), free()];
    let (mut desk, key) = start_main(&main, at[0], &[("LUMORA_LISTEN_MS", "200")]);
    desk.say(SHOW);
    desk.say("c 1\n");
    let mut c = Backup::command(&spare, at[0], &key);
    c.args(["--backup", &at[1].to_string()]);
    let mut backup = Backup::start(c);
    backup.until("FOLLOWING");
    spare.wait_for(DIMMER, 255);

    std::fs::create_dir_all(&other.home).unwrap();
    std::fs::copy(main.home.join("offer-key"), other.home.join("offer-key")).unwrap();
    let (old, same) = start_main(&other, at[1], &[("LUMORA_LISTEN_MS", "200")]);
    assert_eq!(same, key);
    let out = backup.until("is NOT the main computer");
    // It comes again every half second, and the main computer stays.
    std::thread::sleep(Duration::from_millis(1500));
    desk.say("c 2\n");
    spare.wait_for(CYAN, 255);
    backup.say("s\n");
    let out = out + &backup.until("Following the main computer");
    assert!(!out.contains("IS GONE"), "{out}");
    assert!(!out.contains("REFUSES"), "{out}");
    assert_eq!(spare.packet().0[CYAN], 255);
    backup.say("q\n");
    backup.until("The backup has stopped");
    quit(old);
    quit(desk);
}

/// A main computer that sends on two networks, each to a receiver of its own.
fn main_on_two_cards(stage: &Stage, other: &UdpSocket, more: &[&str]) -> Backup {
    let to = stage.rx.local_addr().unwrap();
    let to = format!("{to},{}", other.local_addr().unwrap());
    let mut args = vec!["--send", "--interface", "127.0.0.1"];
    args.extend(["--second", "127.0.0.2", "--unicast", &to]);
    args.extend(more);
    let mut main = Backup::start(stage.play("a.json", &args));
    main.until("q: quit");
    main
}

/// The next packets, none of which ends a stream.
#[track_caller]
fn goes_on(rx: &UdpSocket) {
    let mut buffer = [0; 1024];
    for _ in 0..10 {
        rx.recv(&mut buffer).expect("nothing comes on this network");
        assert_eq!(buffer[112] & 0x40, 0, "a stream ended");
    }
}

/// Nothing comes on `quiet`, for as long as some frames take on `busy`.
#[track_caller]
fn only(busy: &UdpSocket, quiet: &UdpSocket) {
    let drain = |rx: &UdpSocket| {
        rx.set_nonblocking(true).unwrap();
        let mut buffer = [0; 1024];
        let mut count = 0;
        while rx.recv(&mut buffer).is_ok() {
            assert_eq!(buffer[112] & 0x40, 0, "a stream ended");
            count += 1;
        }
        rx.set_nonblocking(false).unwrap();
        count
    };
    // What was on its way has come by then.
    drain(busy);
    goes_on(busy);
    drain(quiet);
    goes_on(busy);
    goes_on(busy);
    assert_eq!(drain(quiet), 0, "it still sends");
}

/// What `networks` says of network `number`.
#[track_caller]
fn network_line(main: &mut Backup, number: u8) -> String {
    main.say("networks\n");
    let start = format!("network {number} (--");
    // All of it, so that nothing is left for the next wait.
    let out = main.until("tries the other one alone");
    out.lines()
        .find(|l| l.contains(&start))
        .unwrap()
        .to_string()
}

#[test]
fn a_network_is_turned_off_and_on_to_try_the_other() {
    let stage = Stage::new("two networks off and on");
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let port = free().port();
    let mut main = main_on_two_cards(&stage, &other, &["--ui", &port.to_string()]);
    goes_on(&stage.rx);
    goes_on(&other);
    let one = network_line(&mut main, 1);
    assert!(one.contains("127.0.0.1: sends, no problem"), "{one}");
    let two = network_line(&mut main, 2);
    assert!(two.contains("127.0.0.2: sends, no problem"), "{two}");

    for (off, busy, quiet) in [(1, &other, &stage.rx), (2, &stage.rx, &other)] {
        main.say(&format!("network {off} off\n"));
        let out = main.until("unplug one");
        assert!(out.contains(&format!("NETWORK {off} IS OFF")), "{out}");
        assert!(out.contains("This tries Lumora, not the cables"), "{out}");
        only(busy, quiet);
        let line = network_line(&mut main, off);
        assert!(line.contains("OFF, turned off here"), "{line}");
        // Loud on the page.
        let said = page(port)["problem"].to_string();
        assert!(said.contains(&format!("NETWORK {off} IS OFF")), "{said}");
        // Never both.
        let second = 3 - off;
        main.say(&format!("network {second} off\n"));
        main.until(&format!(
            "network {second} stays on, as network {off} is off"
        ));
        goes_on(busy);
        main.say(&format!("network {off} on\n"));
        main.until(&format!("Network {off} is on"));
        goes_on(quiet);
        assert!(page(port)["networks"]["alarm"].is_null());
    }

    // On again after the engine has crashed.
    main.say("network 1 off\n");
    main.until("NETWORK 1 IS OFF");
    only(&other, &stage.rx);
    let engine = worker(&stage, "engine.json").to_string();
    assert!(Command::new("kill")
        .args(["-9", &engine])
        .status()
        .unwrap()
        .success());
    main.until("was started again");
    goes_on(&stage.rx);
    let one = network_line(&mut main, 1);
    assert!(one.contains(": sends"), "{one}");

    // And after Lumora, also if its engine went on.
    main.say("network 1 off\n");
    main.until("NETWORK 1 IS OFF");
    only(&other, &stage.rx);
    drop(main);
    stage.drain();
    goes_on(&stage.rx);
    let mut main = main_on_two_cards(&stage, &other, &[]);
    let one = network_line(&mut main, 1);
    assert!(one.contains(": sends"), "{one}");
    quit(main);
}

/// Give commands as the page at the computer does.
fn send_lines(port: u16, lines: &[&str]) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let body = serde_json::json!({ "lines": lines }).to_string();
    let length = body.len();
    let ask = format!("POST /command HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Length: {length}\r\n\r\n{body}");
    s.write_all(ask.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    assert!(out.contains("\"reply\""), "{out}");
}

#[test]
fn a_network_stays_on_while_the_other_is_gone() {
    let stage = Stage::new("the other network gone");
    let port = free().port().to_string();
    let mut c = stage.send("a.json");
    c.args(["--second", NO_CARD, "--ui", &port]);
    let mut main = Backup::start(c);
    let port = port.parse().unwrap();
    main.until("NETWORK 2 HAS FAILED");
    let failed = |page: serde_json::Value| page["problem"].to_string().contains("HAS FAILED");
    assert!(failed(page(port)));
    main.say("network 1 off\n");
    main.until("network 1 stays on, as network 2 does not work");
    goes_on(&stage.rx);
    // Listed in a reply that is not the one shown, it is not seen.
    send_lines(port, &["networks", "s"]);
    assert!(failed(page(port)));
    send_lines(port, &["networks"]);
    assert!(page(port)["networks"]["alarm"].is_null());
    let two = network_line(&mut main, 2);
    assert!(two.contains("DOES NOT WORK, last problem: "), "{two}");
    // Seen, and still wrong.
    let now = page(port);
    assert!(now["networks"]["alarm"].is_null(), "{now}");
    assert!(now["problem"].to_string().contains("IS MISSING"), "{now}");
    quit(main);

    let stage = Stage::new("only one network");
    let mut main = Backup::start(stage.send("a.json"));
    main.say("network 1 off\n");
    main.until("there is only one network, so it stays on");
    goes_on(&stage.rx);
    quit(main);
}

#[test]
fn a_user_and_a_program_cannot_turn_a_network_off() {
    use lumora_desk::apps::{needs, Right};
    use lumora_desk::runner::Runner;
    use lumora_engine::profile::Profile;
    use lumora_engine::rig::{Rig, Types};

    let profile = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
    let types = Types::from([("unit".to_string(), Profile::loads(profile).unwrap())]);
    let patch = include_str!("../../rigs/iforte-ltx-24/patch.json");
    let fixtures = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
    let rig = Rig::of_one_type(patch, fixtures, "unit", types).unwrap();
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    for line in ["network 1 off", "network 2 off", "network 1 on"] {
        let lines = [line.to_string()];
        let user = r.work_as("Kim", "a phone", Right::Change, None, &lines);
        let may = |line: &str| needs(line).map(drop);
        let program = r.work_for("mine", &mut None, 1, &lines, may);
        for refused in [format!("{user:?}"), format!("{program:?}")] {
            assert!(
                refused.contains("only the person at the computer"),
                "{refused}"
            );
        }
        // Nor can it be kept for later, for a key or a macro.
        for later in [format!("key T {line}"), format!("map cc:1:1 do {line}")] {
            let e = r.command(&later, 0).unwrap_err();
            assert!(e.contains("never kept for later"), "{e}");
        }
    }
}

#[test]
fn backup_take_catches_up_what_was_due_since_the_main_computer_was_heard() {
    let main = Stage::new("gap main");
    let spare = Stage::new("gap backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");

    // Due after the main computer is gone, and before the take.
    let due = jiff::Timestamp::now() + jiff::SignedDuration::from_secs(6);
    let local = jiff::tz::TimeZone::system().to_datetime(due);
    desk.say(&format!(
        "calendar add Gap at {:02}:{:02}:{:02} once {} catch up do master 40\nsave\n",
        local.hour(),
        local.minute(),
        local.second(),
        local.date()
    ));
    copied(&spare, "Gap");
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    assert!(jiff::Timestamp::now() < due, "too slow to tell");
    while jiff::Timestamp::now() < due + jiff::SignedDuration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(100));
    }
    backup.say("backup take\n");
    backup.until("calendar entry 1 Gap: master at 40%");
}

#[test]
fn backup_take_keeps_remapped_group_recipe_and_can_remap_again() {
    // Loopback only, using the existing isolated test receivers.
    let main = Stage::new("group recipe main");
    let spare = Stage::new("group recipe backup");
    let _cleanup = Cleanup(spare.home.clone());
    let (mut desk, at, key) = main_computer(&main, "100");
    desk.say("Fixture 1\nStore Group 201\nGroup 201 Reference At 100\nStore Cue 1\nclear\nc 1\n");
    main.wait_for(DIMMER, 255);
    let mut backup = Backup::open(&spare, at, &key);
    backup.until("FOLLOWING");
    same_light(&main, &spare);
    desk.say("Fixture 2\nStore Group 201\nclear\nsave\n");
    main.wait_for(DIMMER, 0);
    spare.wait_for(DIMMER, 0);
    same_light(&main, &spare);
    copied(&spare, "group_recipes");
    desk.say("q\n");
    backup.until("THE MAIN COMPUTER IS GONE");
    backup.say("backup take\n");
    backup.until("Enter or g");
    // A real reference, not a snapshot of fixture 2, is present after take.
    backup.say("Fixture 1\nStore Group 201\nclear\n");
    spare.wait_for(DIMMER, 255);
    backup.say("q\n");
}
