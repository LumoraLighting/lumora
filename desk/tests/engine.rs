//! The desk and the engine as two programs. Frames go to a socket on this
//! computer only.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const PLAY: &str = env!("CARGO_BIN_EXE_lumora-play");
/// Where the dimmer and cyan of unit 1 are in a packet for universe 1.
const DIMMER: usize = 126 + 52;
const CYAN: usize = 126 + 13;

struct Stage {
    home: PathBuf,
    rx: UdpSocket,
}

struct Desk {
    child: Child,
    lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        // Nothing may go on sending after a test, also if it failed.
        let _ = self.stop_engine();
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Stage {
    fn new(name: &str) -> Stage {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Stage { home, rx }
    }

    fn file(&self) -> PathBuf {
        self.home.join("engine.json")
    }

    fn play(&self, show: &str, more: &[&str]) -> Command {
        let mut c = Command::new(PLAY);
        c.current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
            .env("LUMORA_HOME", &self.home)
            .args(["--rig", "rigs/iforte-ltx-24", "--fade", "0"])
            .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
            .arg("--cues")
            .arg(self.home.join(show))
            .args(more)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn send(&self, show: &str) -> Command {
        let to = self.rx.local_addr().unwrap().to_string();
        self.play(
            show,
            &["--send", "--interface", "127.0.0.1", "--unicast", &to],
        )
    }

    fn stop_engine(&self) -> String {
        let mut c = Command::new(PLAY);
        c.arg("--stop-engine").env("LUMORA_HOME", &self.home);
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    }

    /// The next frame for universe 1 and whether it ends the stream.
    fn packet(&self) -> (Vec<u8>, bool) {
        let mut buffer = [0; 1024];
        loop {
            let n = self.rx.recv(&mut buffer).expect("the light stopped");
            if buffer[114] == 1 {
                return (buffer[..n].to_vec(), buffer[112] & 0x40 != 0);
            }
        }
    }

    fn wait_for(&self, slot: usize, value: u8) {
        let start = Instant::now();
        while self.packet().0[slot] != value {
            assert!(start.elapsed() < Duration::from_secs(10));
        }
    }

    /// Throw away what has already arrived.
    fn drain(&self) {
        self.rx.set_nonblocking(true).unwrap();
        while self.rx.recv(&mut [0; 1024]).is_ok() {}
        self.rx.set_nonblocking(false).unwrap();
    }
}

impl Desk {
    fn open(mut c: Command) -> Desk {
        let mut child = c.spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Desk { child, lines }
    }

    fn say(&mut self, text: &str) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(text.as_bytes()).unwrap();
    }

    fn until(&mut self, wanted: &str) -> String {
        let mut out = String::new();
        while !out.contains(wanted) {
            let line = self.lines.next();
            let line = line.unwrap_or_else(|| panic!("no {wanted} in {out}"));
            out += &(line.unwrap() + "\n");
        }
        out
    }
}

const SHOW: &str = "f all\ndimmer 100\nstore 1\ncyan 100\nstore 2\nclear\nfollow 1 1.5\nsave\n";

#[test]
fn the_light_goes_on_without_the_desk() {
    let stage = Stage::new("a killed desk");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    assert!(!stage.packet().1);
    desk.say("tempo 90\nf 2\ndimmer 40\nc 1\n");
    stage.wait_for(DIMMER, 255);
    desk.child.kill().unwrap();
    drop(desk);
    stage.drain();

    // No pause in the frames, and the next cue starts by itself.
    let (mut last, mut worst) = (Instant::now(), Duration::ZERO);
    let start = last;
    let mut numbers = Vec::new();
    while start.elapsed() < Duration::from_secs(3) {
        let (packet, ended) = stage.packet();
        assert!(!ended);
        assert_eq!(packet[DIMMER], 255);
        numbers.push(packet[111]);
        worst = worst.max(last.elapsed());
        last = Instant::now();
    }
    assert_eq!(stage.packet().0[CYAN], 255);
    assert!(numbers.windows(2).all(|w| w[1] == w[0].wrapping_add(1)));
    assert!(worst < Duration::from_millis(500), "{worst:?}");

    // A new desk takes over: same look, tempo and values that are not cleared.
    let mut desk = Desk::open(stage.send("a.json"));
    let out = desk.until("cue 2");
    assert!(out.contains("still running"), "{out}");
    assert!(out.contains("programmer: 1 values"), "{out}");
    desk.say("tempo 90\nundo\n");
    desk.until("nothing to undo");
    let before = stage.packet().0;
    assert_eq!((before[DIMMER], before[CYAN]), (255, 255));
    assert_eq!(before[DIMMER + 54], 102);
    desk.say("clear\nf 1\ndimmer 0\n");
    stage.wait_for(DIMMER, 0);
    assert_eq!(stage.packet().0[DIMMER + 54], 255);

    // q ends both.
    desk.say("save\nq\n");
    while !stage.packet().1 {}
    assert!(desk.child.wait().unwrap().success());
    assert!(!stage.file().exists());
}

#[test]
fn an_engine_that_was_left_is_found_and_stopped() {
    let stage = Stage::new("a left engine");
    assert!(stage.stop_engine().contains("No engine"));
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("c 1\n");
    stage.wait_for(DIMMER, 255);

    // One desk at a time.
    let second = stage.send("a.json").output().unwrap();
    assert!(!second.status.success());
    let why = String::from_utf8(second.stderr).unwrap();
    assert!(why.contains("already open"), "{why}");
    drop(desk);

    // Another show does not take it, and a dry run does not touch it.
    let other = stage.send("b.json").output().unwrap();
    assert!(!other.status.success());
    let why = String::from_utf8(other.stderr).unwrap();
    assert!(
        why.contains("a.json") && why.contains("--stop-engine"),
        "{why}"
    );
    let mut dry = Desk::open(stage.play("b.json", &[]));
    dry.say("blackout\n");
    assert!(dry.until("BLACKOUT").contains("still be sending"));
    drop(dry);
    stage.drain();
    let (packet, ended) = stage.packet();
    assert!(!ended && packet[DIMMER] == 255);

    // Whoever does not have the key gets nothing, and nothing happens.
    use std::os::unix::fs::PermissionsExt;
    let mode = stage.file().metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let address = std::fs::read_to_string(stage.file()).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let port = address["port"].as_u64().unwrap() as u16;
    for words in [
        "{\"lumora\":1,\"key\":\"\",\"stop\":true}\n",
        "GET / HTTP/1.1\r\n\r\n",
    ] {
        let mut stranger = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stranger.write_all(words.as_bytes()).unwrap();
        let mut answer = Vec::new();
        let _ = stranger.read_to_end(&mut answer);
        assert!(answer.is_empty());
    }
    stage.drain();
    assert!(!stage.packet().1);

    assert!(stage.stop_engine().contains("has stopped"));
    while !stage.packet().1 {}
    assert!(!stage.file().exists());
}

#[test]
fn work_is_safe_when_the_engine_is_lost() {
    let stage = Stage::new("a lost engine");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("c 1\n");
    stage.wait_for(DIMMER, 255);
    let address = std::fs::read_to_string(stage.file()).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let killed = Command::new("kill")
        .args(["-9", &address["pid"].to_string()])
        .status();
    assert!(killed.unwrap().success());
    desk.until("the engine has stopped");
    desk.say("name 1 Later\nsave\nq\n");
    desk.until("saved");
    assert!(desk.child.wait().unwrap().success());
    let show = std::fs::read_to_string(stage.home.join("a.json")).unwrap();
    assert!(show.contains("Later"));

    // The address that was left behind is in nobody's way.
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("c 1\n");
    stage.wait_for(DIMMER, 255);
    desk.say("q\n");
    while !stage.packet().1 {}
}
