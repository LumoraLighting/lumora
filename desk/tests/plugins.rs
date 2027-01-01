//! Programs beside the desk. Frames go to a socket on this computer only.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lumora_engine::client::Client;
use lumora_engine::wire::{Answer, Ask, Do, Edit, Follow, News, Plugins, Request, SetBatch, Topic};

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

/// This test uses the dry engine (no physical/synthetic network DMX output).
#[test]
fn staged_plugin_values_appear_only_at_complete_commit() {
    let stage = Stage::new("batch set dry");
    let mut desk = Desk::open(stage.play("a.json", &[]));
    desk.say(SHOW);
    // Plugin commands are ordered after SHOW. A manual cue has no scheduled
    // "next cue" text, so never wait for that unbounded stdout marker.
    desk.say("plugin observer\nplugin batch values\n");
    let join_ready = |name| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::join(&file(&stage, name)) {
                Ok(client) => break client,
                Err(why) => {
                    assert!(Instant::now() < deadline, "plugin {name} not ready: {why}");
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    };
    let observer = join_ready("observer");
    let setter = join_ready("batch");
    let begin = |id, values, gone| Request::SetBatch(SetBatch::Begin { id, values, gone });
    let chunk = |id, sequence, fixture: &str, value| {
        Request::SetBatch(SetBatch::Chunk {
            id,
            sequence,
            values: vec![(fixture.into(), "dimmer".into(), value)],
            gone: vec![],
        })
    };
    let commit = |id| Request::SetBatch(SetBatch::Commit { id });
    let read = || {
        let Answer::Values { plain, .. } = observer.request(&Request::Ask(Ask::Values)).unwrap()
        else {
            panic!("no values")
        };
        (
            plain.get("iforte-ltx-01", "dimmer"),
            plain.get("iforte-ltx-02", "dimmer"),
        )
    };
    let before = read();
    assert_eq!(before, (Some(65535), Some(65535)), "cue 1 was not loaded");
    assert!(observer.request(&begin(1, 2, 0)).is_err());
    setter.request(&begin(1, 2, 0)).unwrap();
    setter
        .request(&chunk(1, 0, "iforte-ltx-01", 10000))
        .unwrap();
    assert_eq!(read(), before);
    assert!(setter.request(&commit(1)).is_err());
    assert_eq!(read(), before);
    setter.request(&begin(2, 2, 0)).unwrap();
    setter
        .request(&chunk(2, 0, "iforte-ltx-01", 10000))
        .unwrap();
    setter.request(&chunk(2, 1, "not-patched", 20000)).unwrap();
    assert!(setter.request(&commit(2)).is_err());
    assert_eq!(read(), before);
    setter.request(&begin(3, 2, 0)).unwrap();
    setter
        .request(&chunk(3, 0, "iforte-ltx-01", 10000))
        .unwrap();
    setter
        .request(&chunk(3, 1, "iforte-ltx-02", 20000))
        .unwrap();
    assert_eq!(read(), before);
    setter.request(&commit(3)).unwrap();
    assert_eq!(read(), (Some(10000), Some(20000)));
    // A batch can release all keys at one commit as well.
    setter.request(&begin(4, 0, 2)).unwrap();
    setter
        .request(&Request::SetBatch(SetBatch::Chunk {
            id: 4,
            sequence: 0,
            values: vec![],
            gone: vec![
                ("iforte-ltx-01".into(), "dimmer".into()),
                ("iforte-ltx-02".into(), "dimmer".into()),
            ],
        }))
        .unwrap();
    assert_eq!(read(), (Some(10000), Some(20000)));
    setter.request(&commit(4)).unwrap();
    assert_eq!(read(), before);
    // Disconnect before commit cannot introduce a partial new frame, and the
    // normal connection teardown releases previously accepted plugin values.
    setter.request(&dim(30000)).unwrap();
    assert_eq!(read(), (Some(30000), before.1));
    setter.request(&begin(5, 2, 0)).unwrap();
    setter
        .request(&chunk(5, 0, "iforte-ltx-02", 40000))
        .unwrap();
    assert_eq!(read(), (Some(30000), before.1));
    drop(setter);
    let deadline = Instant::now() + Duration::from_secs(3);
    while read() != before {
        assert!(Instant::now() < deadline, "plugin values not released");
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(observer);
    desk.say("q!\n");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = desk.child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < deadline, "dry desk did not quit");
        std::thread::sleep(Duration::from_millis(20));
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
            (Request::Do(Do::Submaster("master-1".into(), 0)), 3),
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

#[test]
fn plugins_can_follow_what_goes_on() {
    let stage = Stage::new("following");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    stage.wait_for(DIMMER, 255);
    let one = join(&stage, &mut desk, "one", "play");
    let two = join(&stage, &mut desk, "two", "");
    let follow = |client: &Client, topics: &[Topic]| {
        let topics = topics.to_vec();
        let what = Follow {
            topics,
            every_ms: 0,
        };
        let answer = client.request(&Request::Follow(what));
        assert_eq!(answer, Ok(Answer::Done));
    };
    let wait = Duration::from_secs(3);
    let next = |client: &Client| client.news(wait).unwrap().expect("no news");
    use Topic::{Lists, Look, Rig, Values};
    follow(&one, &[Look, Values, Rig, Lists]);
    let News::Look(look) = next(&one) else {
        panic!()
    };
    assert_eq!(look.current.as_deref(), Some("cue-1"));
    let News::Values { whole, set, .. } = next(&one) else {
        panic!()
    };
    assert!(whole);
    assert_eq!(set["iforte-ltx-24"]["dimmer"], 65535);
    assert!(matches!(next(&one), News::Rig(units) if units.len() == 24));
    assert!(matches!(next(&one), News::Lists(lists) if lists[0].cues.len() == 2));
    // Nothing happens, and the beat is no news.
    assert_eq!(one.news(Duration::from_millis(700)), Ok(None));

    // Answers and news do not get mixed up.
    follow(&two, &[Values]);
    assert!(matches!(next(&two), News::Values { whole: true, .. }));
    for _ in 0..50 {
        assert!(matches!(
            one.request(&Request::Ask(Ask::Look)),
            Ok(Answer::Look(_))
        ));
    }
    one.request(&Request::Do(Do::Goto("cue-2".into()))).unwrap();
    for client in [&one, &two] {
        loop {
            match next(client) {
                News::Look(look) => assert_eq!(look.current.as_deref(), Some("cue-2")),
                News::Values { whole, set, .. } => {
                    assert!(!whole);
                    assert_eq!(set["iforte-ltx-01"]["dimmer"], 0);
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
    }

    // Only the last one counts, and nothing at all ends it.
    follow(&one, &[Lists]);
    while !matches!(next(&one), News::Lists(_)) {}
    desk.say("name 1 Open\n");
    let News::Lists(lists) = next(&one) else {
        panic!()
    };
    assert_eq!(lists[0].cues[0].name.as_deref(), Some("Open"));
    follow(&one, &[]);
    desk.say("name 1 Shut\nc 1\n");
    stage.wait_for(DIMMER, 255);
    assert_eq!(one.news(Duration::from_millis(300)), Ok(None));

    // One that never reads does not hold up the others or the light.
    let address = std::fs::read_to_string(file(&stage, "one")).unwrap();
    drop(one);
    let address: serde_json::Value = serde_json::from_str(&address).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let port = address["port"].as_u64().unwrap() as u16;
    let mut deaf = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let hello = format!(
        "{{\"lumora\":2,\"key\":{}}}\n{{\"Follow\":{{\"topics\":[\"Values\"]}}}}\n",
        address["key"]
    );
    deaf.write_all(hello.as_bytes()).unwrap();
    desk.say("f all\nwave cyan 100\nspeed 120\n");
    let start = Instant::now();
    let mut news = 0;
    while start.elapsed() < Duration::from_secs(2) {
        next(&two);
        news += 1;
    }
    assert!((60..=85).contains(&news), "{news}");
    // The engine is gone at once, and its followers know.
    desk.say("q!\n");
    let start = Instant::now();
    while two.news(wait).is_ok() {}
    assert!(start.elapsed() < Duration::from_secs(3));
    assert!(two.is_lost());
}

#[test]
fn turned_bar_and_moved_matrix_in_metres() {
    use lumora_desk::{runner::cell_world, show::Place};
    let mut at = Place {
        x: 1.,
        y: 2.,
        z: 3.,
        rz: 90.,
        ..Place::default()
    };
    assert_eq!(cell_world(at, [0.25, 0., 0.]), [1., 2.25, 3.]);
    assert_eq!(cell_world(at, [0.25, 0.5, 0.]), [0.5, 2.25, 3.]);
    at.x = 4.;
    at.rx = 90.;
    assert_eq!(cell_world(at, [0., 0.5, 0.]), [4., 2., 3.5]);
}

#[test]
fn indexed_values_survive_idle_and_patch_then_release_on_same_socket() {
    use lumora_engine::pixelwire::Dictionary;
    use serde_json::{json, Value};
    let stage = Stage::new("indexed patch dry");
    let mut desk = Desk::open(stage.play("a.json", &[]));
    desk.say("plugin pixels values\n");
    desk.until("can connect");
    let address: Value =
        serde_json::from_slice(&std::fs::read(file(&stage, "pixels")).unwrap()).unwrap();
    let socket =
        TcpStream::connect(("127.0.0.1", address["port"].as_u64().unwrap() as u16)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut exchange = |header: Value, body: &[u8]| {
        writeln!(reader.get_mut(), "{header}").unwrap();
        reader.get_mut().write_all(body).unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["Ok"].clone()
    };
    let welcome = exchange(json!({"lumora":40,"key":address["key"]}), &[]);
    assert_eq!(welcome["pixelwire"], "LPX1");
    let keys = vec![("iforte-ltx-01".to_string(), "dimmer".to_string())];
    let map = serde_json::to_vec(&keys).unwrap();
    let epoch = [2u8; 16];
    assert_eq!(
        exchange(
            json!({"SetBatch":{"PixelMap":{"bytes":map.len(),"epoch":epoch}}}),
            &map
        ),
        "Done"
    );
    let dict = Dictionary::new(keys).unwrap();
    let mut send = |sequence: u64, kind: u8, payload: &[u8]| {
        let mut frame = b"LPX1".to_vec();
        frame.push(kind);
        frame.extend(epoch);
        frame.extend(dict.digest());
        frame.extend(sequence.to_be_bytes());
        frame.extend(payload);
        assert_eq!(
            exchange(
                json!({"SetBatch":{"PixelFrame":{"bytes":frame.len()}}}),
                &frame
            ),
            "Done"
        );
    };
    send(1, 1, &[0, 1, 0, 0, 0xff, 0xff]);
    std::thread::sleep(Duration::from_millis(2500));
    desk.say("patch 1 20.1\n");
    let observer = join(&stage, &mut desk, "reader", "");
    let read = || {
        let Answer::Values { plain, .. } = observer.request(&Request::Ask(Ask::Values)).unwrap()
        else {
            panic!()
        };
        plain.get("iforte-ltx-01", "dimmer")
    };
    assert_eq!(read(), Some(65535));
    // A delta names its slot; the release after it shows the stream goes on.
    send(2, 2, &[0, 1, 0, 0, 0, 0, 0x12, 0x34]);
    assert_eq!(read(), Some(0x1234));
    desk.say("unpatch 3\n");
    let _after = join(&stage, &mut desk, "after", "");
    send(3, 3, &[0; 4]);
    assert_ne!(read(), Some(0x1234));
    assert!(exchange(json!({"Ask":"Look"}), &[]).is_object());
    // Disarm, then rearm: a new map and frame on the same connection.
    let epoch = [3u8; 16];
    assert_eq!(
        exchange(
            json!({"SetBatch":{"PixelMap":{"bytes":map.len(),"epoch":epoch}}}),
            &map
        ),
        "Done"
    );
    let mut frame = b"LPX1\x01".to_vec();
    frame.extend(epoch);
    frame.extend(dict.digest());
    frame.extend(1u64.to_be_bytes());
    frame.extend([0, 1, 0, 0, 0x43, 0x21]);
    assert_eq!(
        exchange(
            json!({"SetBatch":{"PixelFrame":{"bytes":frame.len()}}}),
            &frame
        ),
        "Done"
    );
    assert_eq!(read(), Some(0x4321));
}

#[test]
fn a_plugin_without_values_cannot_send_pixels() {
    use lumora_engine::pixelwire::Dictionary;
    use serde_json::{json, Value};
    let stage = Stage::new("indexed rights dry");
    let mut desk = Desk::open(stage.play("a.json", &[]));
    let observer = join(&stage, &mut desk, "reader", "");
    desk.say("plugin looks\n");
    desk.until("can connect");
    let read = || {
        let Answer::Values { plain, .. } = observer.request(&Request::Ask(Ask::Values)).unwrap()
        else {
            panic!()
        };
        plain.get("iforte-ltx-01", "dimmer")
    };
    let before = read();
    assert_ne!(before, Some(0x4321));
    let address: Value =
        serde_json::from_slice(&std::fs::read(file(&stage, "looks")).unwrap()).unwrap();
    let socket =
        TcpStream::connect(("127.0.0.1", address["port"].as_u64().unwrap() as u16)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    writeln!(
        reader.get_mut(),
        "{}",
        json!({"lumora":44,"key":address["key"]})
    )
    .unwrap();
    // 44 is the wire version that brought LPX1; the engine must take it.
    let mut welcome = String::new();
    reader.read_line(&mut welcome).unwrap();
    let welcome: Value = serde_json::from_str(&welcome).unwrap();
    assert!(welcome["Ok"].is_object());
    assert!(welcome["Ok"]["pixelwire"].is_null());

    let keys = vec![("iforte-ltx-01".to_string(), "dimmer".to_string())];
    let map = serde_json::to_vec(&keys).unwrap();
    let epoch = [2u8; 16];
    let mut frame = b"LPX1\x01".to_vec();
    frame.extend(epoch);
    frame.extend(Dictionary::new(keys).unwrap().digest());
    frame.extend(1u64.to_be_bytes());
    frame.extend([0, 1, 0, 0, 0x43, 0x21]);
    for (header, body) in [
        (
            json!({"SetBatch":{"PixelMap":{"bytes":map.len(),"epoch":epoch}}}),
            &map,
        ),
        (
            json!({"SetBatch":{"PixelFrame":{"bytes":frame.len()}}}),
            &frame,
        ),
    ] {
        // The engine may have closed the connection already.
        let _ = writeln!(reader.get_mut(), "{header}");
        let _ = reader.get_mut().write_all(body);
        let mut answer = String::new();
        let _ = reader.read_line(&mut answer);
        assert!(!answer.contains("Done"), "{answer}");
    }
    assert_eq!(read(), before);
}

#[test]
fn a_bad_pixel_stream_is_cut_and_lets_go() {
    use lumora_engine::pixelwire::Dictionary;
    use serde_json::{json, Value};
    let stage = Stage::new("indexed bad dry");
    let mut desk = Desk::open(stage.play("a.json", &[]));
    let observer = join(&stage, &mut desk, "reader", "");
    let read = || {
        let Answer::Values { plain, .. } = observer.request(&Request::Ask(Ask::Values)).unwrap()
        else {
            panic!()
        };
        plain.get("iforte-ltx-01", "dimmer")
    };
    let before = read();
    assert_ne!(before, Some(0x4321));

    let keys = vec![("iforte-ltx-01".to_string(), "dimmer".to_string())];
    let epoch = [2u8; 16];
    let map_of = |keys: &[(String, String)]| {
        let body = serde_json::to_vec(keys).unwrap();
        let header = json!({"SetBatch":{"PixelMap":{"bytes":body.len(),"epoch":epoch}}});
        [format!("{header}\n").into_bytes(), body].concat()
    };
    let frame_of = |digest: [u8; 32], seq: u64| {
        let mut body = b"LPX1\x01".to_vec();
        body.extend(epoch);
        body.extend(digest);
        body.extend(seq.to_be_bytes());
        body.extend([0, 1, 0, 0, 0x43, 0x21]);
        let header = json!({"SetBatch":{"PixelFrame":{"bytes":body.len()}}});
        [format!("{header}\n").into_bytes(), body].concat()
    };
    let digest = *Dictionary::new(keys.clone()).unwrap().digest();
    let line = |value: Value| format!("{value}\n").into_bytes();
    let begin = line(json!({"SetBatch":{"Begin":{"id":1,"values":1,"gone":0}}}));
    let unknown = vec![("not-patched".to_string(), "dimmer".to_string())];

    // Whether a map and frame went before, and what then ends the stream.
    let cases: [(&str, bool, Vec<u8>); 6] = [
        ("rejected map", false, map_of(&unknown)),
        ("rejected frame", true, frame_of([0; 32], 2)),
        ("broken line", true, b"nonsense\n".to_vec()),
        (
            "JSON set",
            true,
            line(json!({"Set":{"values":[],"gone":[]}})),
        ),
        ("JSON batch", true, begin.clone()),
        // The first of the two answers is that of Begin.
        ("map in a batch", false, [begin, map_of(&keys)].concat()),
    ];
    for (i, (what, mapped, bad)) in cases.into_iter().enumerate() {
        let name = format!("p{i}");
        desk.say(&format!("plugin {name} values\n"));
        desk.until("can connect");
        let address: Value =
            serde_json::from_slice(&std::fs::read(file(&stage, &name)).unwrap()).unwrap();
        let socket =
            TcpStream::connect(("127.0.0.1", address["port"].as_u64().unwrap() as u16)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(socket);
        let answer = |reader: &mut BufReader<TcpStream>| {
            let mut got = String::new();
            // A reset is also an end.
            let _ = reader.read_line(&mut got);
            got
        };
        let hello = line(json!({"lumora":40,"key":address["key"]}));
        reader.get_mut().write_all(&hello).unwrap();
        assert!(answer(&mut reader).contains("LPX1"));
        if mapped {
            for good in [map_of(&keys), frame_of(digest, 1)] {
                reader.get_mut().write_all(&good).unwrap();
                assert!(answer(&mut reader).contains("Done"), "{what}");
            }
            assert_eq!(read(), Some(0x4321), "{what}");
        }
        reader.get_mut().write_all(&bad).unwrap();
        if what == "map in a batch" {
            assert!(answer(&mut reader).contains("Done"), "{what}");
        }
        assert_eq!(answer(&mut reader), "", "{what}");
        let deadline = Instant::now() + Duration::from_secs(3);
        while read() != before {
            assert!(Instant::now() < deadline, "{what}: values not released");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Exercise the real Python sending loop and Rust stream reader in cargo test.
#[test]
fn python_pixels_use_the_negotiated_stream_and_release_on_failure() {
    let stage = Stage::new("python indexed dry");
    let mut desk = Desk::open(stage.play("a.json", &[]));
    for name in ["mainloop", "observer", "cut", "mixed", "lost"] {
        desk.say(&format!("plugin {name} values\n"));
        desk.until("can connect");
    }
    let status=Command::new("python3")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"),"/.."))
        .args(["-c", "import runpy,sys; runpy.run_path('tests/test_pixelwire.py')['dry_stream'](sys.argv[1])"])
        .arg(stage.home.join("plugins"))
        .status().unwrap();
    assert!(status.success());
}

#[test]
fn isolated_python_and_runtime_precedence() {
    use lumora_desk::folders::Folders;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("Lumora Python {}", std::process::id()));
    let exe = root.join("Contents/MacOS/lumora-play");
    let resources = root.join("Contents/Resources");
    let bin = resources.join("runtime/python/bin");
    let system = root.join("system");
    let plugin = root.join("plugin folder");
    for folder in [&bin, &system, &plugin] {
        fs::create_dir_all(folder).unwrap();
    }
    let folders = Folders::at(&exe, &root, root.clone());
    let args = vec!["test file.py".into(), "a b".into()];
    let launch = || {
        folders
            .python(&args)
            .current_dir(&plugin)
            .env("PATH", &system)
            .output()
    };
    assert_eq!(launch().unwrap_err().kind(), std::io::ErrorKind::NotFound);
    for (folder, label) in [(&system, "system"), (&bin, "bundled")] {
        let fake = folder.join("python3");
        fs::write(&fake, format!("#!/bin/sh\necho {label} \"$1\" \"$2\"\n")).unwrap();
        fs::set_permissions(fake, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            launch().unwrap().stdout,
            format!("{label} -I -B\n").as_bytes()
        );
    }
    fs::write(root.join("json.py"), "raise RuntimeError('untrusted')").unwrap();
    fs::write(plugin.join("helper.py"), "value=42").unwrap();
    fs::write(plugin.join("test file.py"),"import json,helper,sys; assert helper.value==42 and sys.argv[1:]==['a b']; assert sys.flags.isolated and sys.dont_write_bytecode").unwrap();
    let terminal = Folders::at(&root.join("bin/desk"), &root, root.clone());
    let out = terminal
        .python(&args)
        .current_dir(&plugin)
        .env("PYTHONPATH", &root)
        .env("PYTHONHOME", &root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!plugin.join("__pycache__").exists());
    fs::remove_dir_all(root).unwrap();
}
