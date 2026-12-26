//! The desk and the engine as two programs. Frames go to a socket on this
//! computer only.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::process::Command;
use std::time::{Duration, Instant};

use lumora_engine::client::Backup;
use lumora_engine::wire::Offered;

mod common;
use common::{Desk, Stage, DIMMER};

const CYAN: usize = 126 + 13;

const SHOW: &str = "f all\ndimmer 100\nstore 1\ncyan 100\nstore 2\nclear\nfollow 1 1.5\nsave\n";

#[test]
fn the_light_goes_on_without_the_desk() {
    let stage = Stage::new("a killed desk");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    assert!(!stage.packet().1);
    desk.say("tempo 90\nfreeze on\nf 2\ndimmer 40\nc 1\n");
    desk.until("cue 1, next cue");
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
    assert!(
        out.contains("freeze is on") && out.contains("programmer: 1 values"),
        "{out}"
    );
    // Undo goes on too, and leaves the light and the values alone.
    desk.say("tempo 90\nundo\nredo\n");
    desk.until("done again: ");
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
    assert!(!stage.home.join("engine.json").exists());
}

#[test]
fn an_engine_that_was_left_is_found_and_stopped() {
    let stage = Stage::new("a left engine");
    assert!(stage.stop_engine().contains("No engine"));
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("c 1\n");
    desk.until("cue 1, next cue");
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
    assert!(!ended, "the engine stopped");
    assert_eq!(packet[DIMMER], 255);

    // Whoever does not have the key gets nothing, and nothing happens.
    use std::os::unix::fs::PermissionsExt;
    let mode = stage
        .home
        .join("engine.json")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let address = std::fs::read_to_string(stage.home.join("engine.json")).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let port = address["port"].as_u64().unwrap() as u16;
    for words in [
        "{\"lumora\":2,\"key\":\"\",\"stop\":true}\n",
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
    assert!(!stage.home.join("engine.json").exists());
}

#[test]
fn programmers_go_on_when_a_new_desk_takes_over() {
    let stage = Stage::new("programmers go on");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("f 1\ndimmer 100\nprogrammer copy 1 Low\ndimmer 40\nprogrammer only 2\nsave\n");
    desk.until("saved");
    stage.wait_for(DIMMER, 102);
    desk.child.kill().unwrap();
    drop(desk);

    // They are on as they were, and not once more in a new one.
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("still running");
    desk.say("programmers\n");
    let out = desk.until("programmer 2 Low");
    assert!(out.contains("programmer 1: paused, 1 values"), "{out}");
    assert!(
        out.contains("programmer 2 Low: on, 1 values, worked in"),
        "{out}"
    );
    stage.drain();
    assert_eq!(stage.packet().0[DIMMER], 102);
    desk.say("programmer only 1\n");
    stage.wait_for(DIMMER, 255);
    desk.say("q\n");
    while !stage.packet().1 {}
}

#[test]
fn work_is_safe_when_the_engine_is_lost() {
    let stage = Stage::new("a lost engine");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("c 1\n");
    desk.until("cue 1, next cue");
    stage.wait_for(DIMMER, 255);
    let address = std::fs::read_to_string(stage.home.join("engine.json")).unwrap();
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

    // That was all of it, so nothing starts again.
    stage.drain();
    stage
        .rx
        .set_read_timeout(Some(Duration::from_millis(1500)))
        .unwrap();
    while stage.rx.recv(&mut [0; 1024]).is_ok() {}

    // The address that was left behind is in nobody's way.
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("c 1\n");
    stage.wait_for(DIMMER, 255);
    desk.say("q\n");
    while !stage.packet().1 {}
}

/// The process that plays, which the one in engine.json has started.
fn worker(stage: &Stage) -> u32 {
    let address = std::fs::read_to_string(stage.home.join("engine.json")).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let mut find = Command::new("pgrep");
    let found = find.args(["-P", &address["pid"].to_string()]).output();
    let found = String::from_utf8(found.unwrap().stdout).unwrap();
    found.trim().parse().unwrap()
}

fn signal(pid: u32, how: &str) {
    let done = Command::new("kill").args([how, &pid.to_string()]).status();
    assert!(done.unwrap().success());
}

/// What a backup is told until a line fits.
fn told(backup: &mut Backup, fits: impl Fn(&Offered) -> bool) {
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(10), "not told");
        let line = backup.next(Duration::from_secs(2)).unwrap();
        if line.is_some_and(|line| fits(&line)) {
            return;
        }
    }
}

#[test]
fn backups_follow_also_after_a_crash_of_the_engine() {
    let stage = Stage::new("an offering engine");
    // Free a moment ago.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = free.local_addr().unwrap();
    drop(free);
    let mut c = stage.send("a.json");
    c.args(["--offer", &at.to_string()]);
    let mut desk = Desk::open(c);
    let out = desk.until("It is not encrypted");
    let key = out.split("with the key ").nth(1).unwrap();
    let key = key.split_whitespace().next().unwrap().to_string();
    assert_eq!(key.len(), 32);
    let address = std::fs::read_to_string(stage.home.join("engine.json")).unwrap();
    assert!(!address.contains(&key));

    let mut backup = Backup::connect(at, &key).unwrap();
    told(&mut backup, |l| matches!(l, Offered::State { .. }));
    desk.say("f all\ndimmer 100\nstore 1\nclear\nc 1\n");
    let stored = |l: &Offered| matches!(l, Offered::File(text) if text.contains("65535"));
    told(&mut backup, stored);
    stage.wait_for(DIMMER, 255);

    signal(worker(&stage), "-9");
    desk.until("was started again");
    let mut backup = Backup::connect(at, &key).unwrap();
    told(&mut backup, |l| matches!(l, Offered::State { .. }));
    told(&mut backup, stored);

    desk.say("q!\n");
    while !stage.packet().1 {}
}

/// Send a signal to the worker, and find the pause where another process went on with the frames, and the packets
/// around it. Their numbers do not follow each other there.
fn gap(stage: &Stage, worker: u32, how: &str) -> (Duration, Vec<u8>, Vec<u8>) {
    stage.drain();
    let mut before = stage.packet().0;
    signal(worker, how);
    let start = Instant::now();
    let mut last = start;
    while start.elapsed() < Duration::from_secs(8) {
        let (packet, ended) = stage.packet();
        assert!(!ended, "the stream was ended");
        if packet[111] != before[111].wrapping_add(1) {
            return (last.elapsed(), before, packet);
        }
        last = Instant::now();
        before = packet;
    }
    panic!("nothing went on");
}

#[test]
fn a_crashed_engine_goes_on_where_it_was() {
    let stage = Stage::new("a crashed engine");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("f all\ndimmer 100\nstore 1\ncyan 100\nstore 2\nclear\ntime 2 10\nfollow 2 11\n");
    desk.say("f 3\ndimmer 0\nstore 3\nclear\nmaster 50\nc 1\nc 2\nf 2\ndimmer 40\nsave\n");
    desk.until("saved");
    stage.wait_until(CYAN, |v| v > 25);
    let old = worker(&stage);
    let (pause, before, after) = gap(&stage, old, "-9");
    // Well within the 2.5 seconds that receivers wait.
    println!("light back after {pause:?}");
    assert!(pause < Duration::from_millis(1500), "{pause:?}");
    // Nothing jumps, and the fade has gone on in the meantime.
    assert_eq!((before[DIMMER], after[DIMMER]), (128, 128));
    assert_eq!((before[DIMMER + 54], after[DIMMER + 54]), (51, 51));
    let faded = i64::from(after[CYAN]) - i64::from(before[CYAN]);
    let expected = pause.as_millis() as i64 * 255 / 10_000;
    assert!(
        (faded - expected).abs() <= 6,
        "{faded} {expected} {pause:?}"
    );
    // Receivers take it for the same source, and the number as a later one.
    assert_eq!(before[22..38], after[22..38]);
    let ahead = after[111].wrapping_sub(before[111]);
    assert!((1..128).contains(&ahead), "{ahead}");

    // The desk finds it again, and works as before.
    desk.until("was started again");
    assert_ne!(worker(&stage), old);
    desk.say("clear\ns\n");
    let out = desk.until("cue 2");
    assert!(out.contains("master at 50"), "{out}");
    stage.wait_for(DIMMER + 54, 128);

    // One that hangs is replaced too, also without a desk. The next cue comes
    // when it should.
    drop(desk);
    let (pause, _, after) = gap(&stage, worker(&stage), "-STOP");
    assert!(pause > Duration::from_secs(2), "{pause:?}");
    assert_eq!(after[DIMMER], 128);
    stage.wait_for(DIMMER + 2 * 54, 0);

    let mut desk = Desk::open(stage.send("a.json"));
    let out = desk.until("cue 3");
    assert!(out.contains("still running"), "{out}");
    // It is gone for good when it is told so right after a crash.
    signal(worker(&stage), "-9");
    desk.say("q!\n");
    while !stage.packet().1 {}
    assert!(desk.child.wait().unwrap().success());
    assert!(!stage.home.join("engine.json").exists());
}

#[test]
fn an_engine_that_always_crashes_is_given_up() {
    let stage = Stage::new("a hopeless engine");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("c 1\n");
    stage.wait_for(DIMMER, 255);
    let file = stage.home.join("engine.json");
    let start = Instant::now();
    while file.exists() {
        assert!(start.elapsed() < Duration::from_secs(20));
        let _ = std::panic::catch_unwind(|| signal(worker(&stage), "-9"));
        std::thread::sleep(Duration::from_millis(200));
    }
    desk.until("the engine has stopped");
    desk.say("q!\n");
    assert!(desk.child.wait().unwrap().success());
}

#[test]
fn a_show_says_where_its_universes_go() {
    let stage = Stage::new("outputs");
    let node = UdpSocket::bind("127.0.0.1:0").unwrap();
    node.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let to = node.local_addr().unwrap();
    let sacn = stage.rx.local_addr().unwrap();
    let start = || stage.play("a.json", &["--send", "--interface", "127.0.0.1"]);
    // Before the first start, so that nothing is ever multicast here.
    let show = |outputs: &str| format!(r#"{{"cues":[],"groups":{{}},"presets":{{}},{outputs}}}"#);
    let off = show(r#""outputs":{"all":[]}"#);
    std::fs::write(stage.home.join("a.json"), off).unwrap();
    let mut desk = Desk::open(start());
    let out = desk.until("not sent");
    assert!(out.contains("universes 1 to 3: not sent"), "{out}");
    let say = format!("output 1 artnet {to} 17\noutput 1 add sacn {sacn}\nf 1\ndimmer 100\n");
    desk.say(&say);
    desk.until(&format!(
        "Art-Net to {to}, universe 17 there and sACN to {sacn}"
    ));
    stage.wait_for(DIMMER, 255);
    let wait = |level: u8| loop {
        let mut p = [0; 700];
        let n = node.recv(&mut p).expect("the light stopped");
        assert_eq!((n, &p[..8], p[14], p[15]), (530, &b"Art-Net\0"[..], 17, 0));
        if p[18 + 52] == level {
            break;
        }
    };
    wait(255);

    // Two that would meet, and one without an address, change nothing.
    desk.say(&format!("output 2 artnet {to} 17\noutput 2 artnet\n"));
    desk.until("universes 1 and 2 would both go to");
    desk.until("needs the address");

    // The next engine and a new desk know it too.
    let worker = worker(&stage);
    signal(worker, "-9");
    desk.until("was started again");
    desk.say("dimmer 20\nsave\n");
    wait(51);
    desk.say("q\n");
    assert!(desk.child.wait().unwrap().success());
    let mut desk = Desk::open(start());
    desk.until(&format!("universe 1: Art-Net to {to}"));
    desk.say("q!\n");
}

#[test]
fn the_priority_is_on_every_frame_of_the_engine() {
    let stage = Stage::new("priority");
    let to = stage.rx.local_addr().unwrap();
    let start = |more: &[&str]| {
        let mut args = vec!["--send", "--interface", "127.0.0.1"];
        args.extend(more);
        stage.play("a.json", &args)
    };
    for wrong in ["201", "-1", "high"] {
        let out = start(&["--priority", wrong]).output().unwrap();
        assert!(!out.status.success(), "{wrong}");
        let why = String::from_utf8(out.stderr).unwrap();
        assert!(why.contains("invalid value for --priority"), "{why}");
    }
    // Nothing is sent before the show says where, so nothing is ever multicast.
    let off = r#"{"cues":[],"groups":{},"presets":{},"outputs":{"all":[]}}"#;
    std::fs::write(stage.home.join("a.json"), off).unwrap();
    let mut desk = Desk::open(start(&["--priority", "150"]));
    desk.until("sACN priority 150");
    desk.say(&format!("output 1 sacn {to}\n"));
    assert_eq!(stage.packet().0[108], 150);

    // The next engine has it too.
    signal(worker(&stage), "-9");
    desk.until("was started again");
    stage.drain();
    assert_eq!(stage.packet().0[108], 150);
    // The next desk gets where to send from the autosave, which is written
    // after the light has changed. Not before it is there is this one killed.
    let autosave = stage.home.join("a.json.autosave");
    let start_of_wait = Instant::now();
    while !std::fs::read_to_string(&autosave).is_ok_and(|a| a.contains(&to.to_string())) {
        assert!(
            start_of_wait.elapsed() < Duration::from_secs(10),
            "no autosave"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(desk);

    // A desk that asks for another one is told that the engine keeps its own.
    let mut desk = Desk::open(start(&[]));
    let out = desk.until("Then start again");
    assert!(out.contains("sACN priority 150"), "{out}");
    assert!(out.contains("sACN priority 100"), "{out}");
    stage.drain();
    assert_eq!(stage.packet().0[108], 150);
    desk.say("q!\n");
    loop {
        let (packet, ended) = stage.packet();
        assert_eq!(packet[108], 150);
        if ended {
            break;
        }
    }
    assert!(desk.child.wait().unwrap().success());
}

#[test]
fn another_show_goes_on_with_the_same_engine() {
    let stage = Stage::new("another show");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("f all\ndimmer 100\nstore 1\nclear\nrelease 1.5\nsave\ng\ntempo 120\n");
    // Until it has done all of that, the light can be from the value set by hand.
    desk.until("tempo 120 BPM");
    stage.wait_for(DIMMER, 255);
    let b = stage.home.join("b.json");
    stage.drain();
    let mut last = stage.packet().0[111];
    desk.say(&format!("new with lamps {}\n", b.display()));
    // It fades out, with no frame missing and no jump.
    let (mut before, mut between) = (255, 0);
    let start = Instant::now();
    while before > 0 {
        let (packet, ended) = stage.packet();
        assert!(!ended && start.elapsed() < Duration::from_secs(10));
        assert_eq!(packet[111], last.wrapping_add(1));
        last = packet[111];
        let now = packet[DIMMER];
        assert!(now <= before && before - now < 60, "{before} {now}");
        between += u32::from(now > 0 && now < 255);
        before = now;
    }
    assert!(between > 20, "{between}");
    desk.say("f all\ndimmer 40\nstore 1\nclear\nsave\ng\ntempo 120\n");
    desk.until("tempo 120 BPM");
    stage.wait_for(DIMMER, 102);

    // The engine knows which show it has, also when it has crashed. What was done
    // within the last 0.1 s may be lost.
    std::thread::sleep(Duration::from_secs(1));
    signal(worker(&stage), "-KILL");
    desk.until("started again");
    stage.wait_for(DIMMER, 102);
    desk.child.kill().unwrap();
    drop(desk);
    let old = stage.send("a.json").output().unwrap();
    assert!(!old.status.success());
    let why = String::from_utf8(old.stderr).unwrap();
    assert!(why.contains("b.json"), "{why}");
    let mut desk = Desk::open(stage.send("b.json"));
    desk.until("still running");

    // And when it is saved under another name.
    let c = stage.home.join("c.json");
    desk.say(&format!("save {}\n", c.display()));
    desk.until("saved");
    desk.child.kill().unwrap();
    drop(desk);
    let mut desk = Desk::open(stage.send("c.json"));
    desk.until("still running");
    assert_eq!(stage.packet().0[DIMMER], 102);
    desk.say("q\n");
    while !stage.packet().1 {}
}
