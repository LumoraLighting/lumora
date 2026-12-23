//! `Runner` and the `lumora-play` program. Sends to 127.0.0.1 only.

use std::io::Write;
use std::net::{Ipv4Addr, UdpSocket};
use std::process::{Command, Output as Finished, Stdio};
use std::time::Duration;

use lumora_engine::output::{Config, Destination, Output};
use lumora_engine::runner::{Reply, Runner};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const CUES: &str = include_str!("../../rigs/iforte-ltx-24/cues.json");
const S: i64 = 1_000_000;

fn runner() -> Runner {
    Runner::load(PATCH, PROFILE, CUES, 2 * S).unwrap()
}

/// Channel `c` (1..54) of the first unit, at time `t`.
fn channel(r: &mut Runner, t: i64, c: usize) -> u8 {
    r.tick(t).unwrap();
    r.frames()[0][c - 1]
}

fn receiver() -> (UdpSocket, String) {
    let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let addr = s.local_addr().unwrap().to_string();
    (s, addr)
}

fn receive(s: &UdpSocket) -> Vec<u8> {
    let mut buf = [0; 1024];
    let n = s.recv(&mut buf).unwrap();
    buf[..n].to_vec()
}

#[test]
fn commands_run_the_demo_cues() {
    let mut r = runner();
    assert_eq!(r.universes(), [1, 2, 3]);
    assert_eq!(channel(&mut r, 0, 53), 0);
    r.command("", 0).unwrap();
    assert_eq!(channel(&mut r, S, 53), 0x80);
    assert_eq!(channel(&mut r, 2 * S, 53), 255);
    r.command("g", 2 * S).unwrap();
    assert_eq!(channel(&mut r, 4 * S, 14), 255);
    // Pause holds; the same command resumes.
    r.command("b", 4 * S).unwrap();
    r.command("p", 5 * S).unwrap();
    let held = channel(&mut r, 5 * S, 14);
    assert_eq!(channel(&mut r, 50 * S, 14), held);
    r.command("p", 50 * S).unwrap();
    assert_eq!(channel(&mut r, 51 * S, 14), 0);
    // Unit 1 pans 45 degrees below centre in cue 3.
    r.command("c 3", 51 * S).unwrap();
    assert_eq!(channel(&mut r, 53 * S, 1), 0x6A);
    r.command("r", 53 * S).unwrap();
    assert_eq!(channel(&mut r, 55 * S, 53), 0);
    assert_eq!(channel(&mut r, 55 * S, 1), 128);
    assert_eq!(r.command("q", 55 * S), Ok(Reply::Quit));
}

#[test]
fn bad_commands_change_nothing() {
    let mut r = runner();
    for bad in ["x", "go", "c", "c 9", "g 2", "b"] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    let Ok(Reply::Text(status)) = r.command("s", 0) else {
        panic!()
    };
    assert!(status.starts_with("no cue"), "{status}");
}

#[test]
fn a_cue_that_cannot_play_is_found_when_loading() {
    let locked = CUES.replace("\"cyan\", \"value\"", "\"special_functions\", \"value\"");
    let error = Runner::load(PATCH, PROFILE, &locked, 0).err().unwrap();
    assert_eq!(error, "cue 2: attribute is locked");
    assert!(Runner::load(PATCH, PROFILE, "[]", 0).is_err());
    assert!(Runner::load("[]", PROFILE, CUES, 0).is_err());
}

#[test]
fn ticks_send_every_universe_and_stop_ends_the_streams() {
    let (rx, addr) = receiver();
    let mut r = runner();
    let mut config = Config::new(Ipv4Addr::LOCALHOST, r.universes(), [1; 16]);
    config.destination = Destination::Unicast(addr.parse().unwrap());
    let mut output = Output::new(config).unwrap();
    output.enable();
    r.attach(output);
    r.command("", 0).unwrap();
    r.tick(2 * S).unwrap();
    for universe in 1..=3 {
        let p = receive(&rx);
        assert_eq!((p[114], p[112]), (universe, 0));
        assert_eq!(p[126..], r.frames()[usize::from(universe) - 1]);
    }
    r.stop().unwrap();
    for _ in 0..9 {
        assert_eq!(receive(&rx)[112], 0x40);
    }
}

fn play(extra: &[&str]) -> Command {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let mut c = Command::new(env!("CARGO_BIN_EXE_lumora-play"));
    c.current_dir(root)
        .args(["--rig", "rigs/iforte-ltx-24"])
        .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
        .args(["--fade", "0"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn finish(mut c: Command, input: &str) -> Finished {
    let mut child = c.spawn().unwrap();
    // The program may already have ended because of its arguments.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

#[test]
fn program_sends_only_with_send() {
    let (rx, addr) = receiver();
    rx.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    // An interface alone is still a dry run.
    let done = finish(
        play(&["--interface", "127.0.0.1", "--unicast", &addr]),
        "\ns\nq\n",
    );
    let text = String::from_utf8(done.stdout).unwrap();
    assert!(done.status.success());
    assert!(text.starts_with("Dry run"), "{text}");
    assert!(
        text.contains("cue 1 | iforte-ltx-01: dimmer 100%"),
        "{text}"
    );
    assert!(rx.recv(&mut [0; 1024]).is_err());

    let refused: [&[&str]; 4] = [
        &["--send"],
        &["--send", "--interface", "0.0.0.0"],
        &["--rate", "45"],
        &["--fast"],
    ];
    for args in refused {
        assert!(!finish(play(args), "").status.success(), "{args:?}");
    }
}

#[test]
fn program_sends_until_quit() {
    let (rx, addr) = receiver();
    let mut child = play(&["--send", "--interface", "127.0.0.1", "--unicast", &addr])
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // Frames start at once, with the dimmer closed.
    assert_eq!(receive(&rx)[126 + 52], 0);
    stdin.write_all(b"\n").unwrap();
    while receive(&rx)[126 + 52] != 255 {}
    stdin.write_all(b"q\n").unwrap();
    let mut ended = 0;
    while ended < 9 {
        if receive(&rx)[112] == 0x40 {
            ended += 1;
        }
    }
    assert!(child.wait().unwrap().success());
}
