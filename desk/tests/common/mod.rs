//! A desk and its engine as two programs, sending to this test only.
// Not every test needs all of it.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

pub const PLAY: &str = env!("CARGO_BIN_EXE_lumora-play");
/// Where the dimmer of unit 1 is in a packet for universe 1.
pub const DIMMER: usize = 126 + 52;
/// A UDP port to listen on, which is bound only later. It is below those that
/// the system hands out by itself (from 32768 on Linux), or another test could
/// be given it first, and it would be taken.
pub fn udp_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        // Each gets another, and another run of the tests starts elsewhere.
        let n = std::process::id().wrapping_mul(101);
        let n = n.wrapping_add(NEXT.fetch_add(1, Ordering::SeqCst));
        let port = 20000 + (n % 12000) as u16;
        if UdpSocket::bind(("0.0.0.0", port)).is_ok() {
            return port;
        }
    }
}

pub struct Stage {
    pub home: PathBuf,
    pub rx: UdpSocket,
}

pub struct Desk {
    pub child: Child,
    pub lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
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
    pub fn new(name: &str) -> Stage {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Stage { home, rx }
    }

    pub fn play(&self, show: &str, more: &[&str]) -> Command {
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

    pub fn send(&self, show: &str) -> Command {
        let to = self.rx.local_addr().unwrap().to_string();
        self.play(
            show,
            &["--send", "--interface", "127.0.0.1", "--unicast", &to],
        )
    }

    pub fn stop_engine(&self) -> String {
        let mut c = Command::new(PLAY);
        c.arg("--stop-engine").env("LUMORA_HOME", &self.home);
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    }

    /// The next frame for universe 1 and whether it ends the stream.
    pub fn packet(&self) -> (Vec<u8>, bool) {
        let mut buffer = [0; 1024];
        loop {
            let n = self.rx.recv(&mut buffer).expect("the light stopped");
            if buffer[114] == 1 {
                return (buffer[..n].to_vec(), buffer[112] & 0x40 != 0);
            }
        }
    }

    #[track_caller]
    pub fn wait_for(&self, slot: usize, value: u8) {
        self.wait_until(slot, |v| v == value);
    }

    #[track_caller]
    pub fn wait_until(&self, slot: usize, fits: impl Fn(u8) -> bool) {
        // What is on stage now, not what is left from before.
        self.drain();
        let start = Instant::now();
        loop {
            let v = self.packet().0[slot];
            if fits(v) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "still at {v}");
        }
    }

    /// Throw away what has already arrived.
    pub fn drain(&self) {
        self.rx.set_nonblocking(true).unwrap();
        while self.rx.recv(&mut [0; 1024]).is_ok() {}
        self.rx.set_nonblocking(false).unwrap();
    }
}

impl Desk {
    pub fn open(mut c: Command) -> Desk {
        let mut child = c.spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Desk { child, lines }
    }

    pub fn say(&mut self, text: &str) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(text.as_bytes()).unwrap();
    }

    pub fn until(&mut self, wanted: &str) -> String {
        let mut out = String::new();
        while !out.contains(wanted) {
            let line = self.lines.next();
            let line = line.unwrap_or_else(|| {
                let why = self.errors();
                panic!("no {wanted} in {out}it ended and said: {why}")
            });
            out += &(line.unwrap() + "\n");
        }
        out
    }
    /// What it said was wrong, once it has ended.
    fn errors(&mut self) -> String {
        let Some(mut errors) = self.child.stderr.take() else {
            return String::new();
        };
        // An engine that goes on can hold it open, so do not wait for ever.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(&mut errors).lines().map_while(Result::ok) {
                let _ = tx.send(line + "\n");
            }
        });
        std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(1)).ok()).collect()
    }
}
