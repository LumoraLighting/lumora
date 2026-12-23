//! Programs beside the desk. Frames go to a socket on this computer only.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lumora_engine::client::Client;
use lumora_engine::wire::{Answer, Ask, Do, Edit, Plugins, Request};

mod common;
use common::{Desk, Stage, DIMMER};

const SHOW: &str = "f all\ndimmer 100\nstore 1\ndimmer 0\nstore 2\nclear\nname 2 Dark\nsave\nc 1\n";

/// Let a plugin in from the desk, and connect as that plugin.
fn join(stage: &Stage, desk: &mut Desk, name: &str, may: &str) -> Client {
    desk.say(&format!("plugin {name} {may}\n"));
    desk.until("can connect");
    Client::join(&file(stage, name)).unwrap()
}

fn file(stage: &Stage, name: &str) -> std::path::PathBuf {
    stage.home.join("plugins").join(format!("{name}.json"))
}

fn dim(v: u16) -> Request {
    Request::Set {
        values: vec![("iforte-ltx-01".into(), "dimmer".into(), v)],
        gone: vec![],
    }
}

#[test]
fn plugins_do_only_what_they_may() {
    let stage = Stage::new("rights");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    stage.wait_for(DIMMER, 255);
    let looks = join(&stage, &mut desk, "looks", "");
    let plays = join(&stage, &mut desk, "plays", "play");
    let sets = join(&stage, &mut desk, "sets", "values");
    let darkens = join(&stage, &mut desk, "darkens", "master");
    let everyone = [&looks, &plays, &sets, &darkens];

    for (i, client) in everyone.into_iter().enumerate() {
        assert_eq!(client.welcome.show, "");
        let may = [
            (Request::Do(Do::Goto("cue-1".into())), 1),
            (Request::Do(Do::Tempo(12_000)), 1),
            (dim(65535), 2),
            (Request::Do(Do::Master(65535)), 3),
            (Request::Do(Do::Blackout(Some(false))), 3),
            (Request::Do(Do::Edit(Box::default())), 9),
            (
                Request::Do(Do::Edit(Box::new(Edit {
                    whole: true,
                    ..Edit::default()
                }))),
                9,
            ),
            (Request::Do(Do::Stop), 9),
            (Request::Plugins(Plugins::List), 9),
        ];
        for (request, who) in may {
            let answer = client.request(&request);
            let refused = answer
                .as_ref()
                .is_err_and(|e| e.contains("may ") || e.contains("only the desk"));
            assert_eq!(refused, i != who, "{i} {request:?} {answer:?}");
        }
        let Ok(Answer::Rig(units)) = client.request(&Request::Ask(Ask::Rig)) else {
            panic!()
        };
        assert_eq!(units.len(), 24);
        assert!(units[0].attributes.iter().any(|a| a == "dimmer"));
        assert!(!units[0].attributes.iter().any(|a| a == "special_functions"));
        let Ok(Answer::Cues(cues)) = client.request(&Request::Ask(Ask::Cues)) else {
            panic!()
        };
        assert_eq!(cues[1].name.as_deref(), Some("Dark"));
    }

    // A key is for one connection, and not for ending the engine.
    let again = Client::join(&file(&stage, "sets"));
    assert!(again.is_err_and(|e| e.contains("already connected")));
    assert!(Client::stop(&file(&stage, "sets")).is_err());

    // Master from a plugin is seen on the desk.
    darkens.request(&Request::Do(Do::Blackout(None))).unwrap();
    stage.wait_for(DIMMER, 0);
    desk.say("s\nblackout off\nplugins\n");
    assert!(desk.until("full light").contains("BLACKOUT"));
    let out = desk.until("sets: may look values, connected");
    assert!(out.contains("looks: may look, connected"), "{out}");
}

#[test]
fn what_a_plugin_sets_goes_with_it() {
    let stage = Stage::new("leaving");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    let midi = join(&stage, &mut desk, "midi", "values");
    midi.request(&dim(0x4000)).unwrap();
    stage.wait_for(DIMMER, 0x40);
    desk.say("s\nf 1\ndimmer 60\n");
    desk.until("plugin midi: 1 values");
    // The desk wins until clear.
    stage.wait_for(DIMMER, 153);
    midi.request(&dim(0x5000)).unwrap();
    desk.say("clear\n");
    stage.wait_for(DIMMER, 0x50);

    // It crashes, and it can come back with the same key.
    drop(midi);
    stage.wait_for(DIMMER, 255);
    let midi = Client::join(&file(&stage, "midi")).unwrap();
    midi.request(&dim(0x6000)).unwrap();
    stage.wait_for(DIMMER, 0x60);

    // Also when the engine has crashed, with the same file as before.
    let address = std::fs::read_to_string(stage.home.join("engine.json")).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let pid = address["pid"].to_string();
    let killed = Command::new("pkill").args(["-9", "-P", &pid]).status();
    assert!(killed.unwrap().success());
    stage.wait_for(DIMMER, 255);
    assert!(midi.request(&dim(0x6000)).is_err());
    let midi = Client::join(&file(&stage, "midi")).unwrap();
    midi.request(&dim(0x6000)).unwrap();
    stage.wait_for(DIMMER, 0x60);
    desk.until("was started again");

    // Not when the desk has put it out.
    desk.say("plugin midi off\n");
    desk.until("is out");
    stage.wait_for(DIMMER, 255);
    assert!(midi.request(&dim(0)).is_err());
    assert!(!file(&stage, "midi").exists());

    // It goes on without a desk, and the next desk still knows it.
    let midi = join(&stage, &mut desk, "midi", "values");
    desk.child.kill().unwrap();
    drop(desk);
    midi.request(&dim(0x7000)).unwrap();
    stage.wait_for(DIMMER, 0x70);
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("still running");
    desk.say("plugins\n");
    desk.until("midi: may look values, connected");
    midi.request(&dim(0x7100)).unwrap();
    stage.wait_for(DIMMER, 0x71);
}

#[test]
fn greedy_and_broken_plugins_do_not_hold_up_the_light() {
    let stage = Stage::new("greedy");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    let greedy: Vec<Client> = (0..6)
        .map(|i| join(&stage, &mut desk, &format!("greedy{i}"), "play values"))
        .collect();
    // One that promises a line and never ends it is cut off.
    desk.say("plugin endless\n");
    desk.until("can connect");
    let address = std::fs::read_to_string(file(&stage, "endless")).unwrap();
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    let mut endless =
        TcpStream::connect(("127.0.0.1", address["port"].as_u64().unwrap() as u16)).unwrap();
    let hello = serde_json::json!({ "lumora": 2, "key": address["key"] });
    endless.write_all(format!("{hello}\n").as_bytes()).unwrap();
    let _ = endless.write_all(&vec![b'x'; 1 << 20]);
    let answers = BufReader::new(endless).lines().map_while(Result::ok);
    assert!(answers.count() <= 2);

    let end = Instant::now() + Duration::from_secs(3);
    let work = greedy.into_iter().map(|client| {
        std::thread::spawn(move || {
            let mut n = 0;
            while Instant::now() < end {
                client.request(&Request::Ask(Ask::Values)).unwrap();
                client.request(&dim(n)).unwrap();
                n += 1;
            }
            n
        })
    });
    let work: Vec<_> = work.collect();
    stage.drain();
    let (mut last, mut worst, mut frames) = (Instant::now(), Duration::ZERO, 0);
    let start = last;
    while start.elapsed() < Duration::from_millis(2500) {
        stage.packet();
        frames += 1;
        worst = worst.max(last.elapsed());
        last = Instant::now();
        if frames == 40 {
            // The desk is still answered at once.
            desk.say("tempo 77\n");
            desk.until("77 BPM");
            assert!(last.elapsed() < Duration::from_millis(500));
        }
    }
    let counts: Vec<u16> = work.into_iter().map(|w| w.join().unwrap()).collect();
    assert!(frames > 85, "{frames} frames");
    assert!(worst < Duration::from_millis(500), "{worst:?}");
    assert!(counts.iter().all(|&n| n > 0), "{counts:?}");
    eprintln!("{frames} frames, worst {worst:?}, requests {counts:?}");
}

#[test]
fn the_example_works() {
    let stage = Stage::new("example");
    let example = || {
        let mut c = Command::new("python3");
        c.arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../plugins/breathe/breathe.py"
        ));
        c.env("LUMORA_HOME", &stage.home);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    };
    let early = example().output().unwrap();
    assert!(String::from_utf8(early.stderr)
        .unwrap()
        .contains("plugin breathe values"));
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("plugin breathe values\n");
    desk.until("can connect");
    let mut plugin = example().spawn().unwrap();
    let mut first = String::new();
    BufReader::new(plugin.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(first.contains("24 dimmers"), "{first}");
    stage.wait_until(DIMMER, |v| v < 100);
    plugin.kill().unwrap();
    plugin.wait().unwrap();
    stage.wait_for(DIMMER, 255);
}
