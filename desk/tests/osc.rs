//! Reading OSC messages from datagrams, and listening for them. The datagrams
//! go to 127.0.0.1, and Lumora does a dry run.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use lumora_desk::apps::needs;
use lumora_desk::controls::{check_input, MAX_PATH};
use lumora_desk::osc::{order, read, Order, Queue, MAX_DATAGRAM, MAX_QUEUE};

#[cfg(unix)]
mod common;

/// A string as OSC has it: ended and filled with zeros.
fn string(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize((bytes.len() + 4) / 4 * 4, 0);
    bytes
}

fn message(path: &str, tags: &str, arguments: &[u8]) -> Vec<u8> {
    [&string(path)[..], &string(tags), arguments].concat()
}

fn float(number: f32) -> Option<Option<f32>> {
    let data = message("/a", ",f", &number.to_be_bytes());
    read(&data).map(|(_, value)| value)
}

fn int(number: i32) -> Option<Option<f32>> {
    let data = message("/a", ",i", &number.to_be_bytes());
    read(&data).map(|(_, value)| value)
}

#[test]
fn each_type_is_read() {
    assert_eq!(read(b"/go\0,\0\0\0"), Some(("/go", None)));
    assert_eq!(
        read(b"/fader/1\0\0\0\0,f\0\0\x3f\0\0\0"),
        Some(("/fader/1", Some(0.5)))
    );
    assert_eq!(read(b"/a\0\0,i\0\0\0\0\0\x01"), Some(("/a", Some(1.0))));
    assert_eq!(read(b"/a\0\0,T\0\0"), Some(("/a", Some(1.0))));
    assert_eq!(read(b"/a\0\0,F\0\0"), Some(("/a", Some(0.0))));
}

#[test]
fn a_value_is_kept_in_0_to_1() {
    for (number, kept) in [
        (0.0, 0.0),
        (0.25, 0.25),
        (1.0, 1.0),
        (1.5, 1.0),
        (-2.0, 0.0),
        (f32::MAX, 1.0),
        (f32::INFINITY, 1.0),
        (f32::NEG_INFINITY, 0.0),
    ] {
        assert_eq!(float(number), Some(Some(kept)), "{number}");
    }
    for (number, kept) in [(0, 0.0), (1, 1.0), (127, 1.0), (-1, 0.0)] {
        assert_eq!(int(number), Some(Some(kept)), "{number}");
    }
    assert_eq!(int(i32::MAX), Some(Some(1.0)));
    assert_eq!(int(i32::MIN), Some(Some(0.0)));
}

#[test]
fn what_is_not_a_number_is_refused() {
    assert_eq!(float(f32::NAN), None);
    assert_eq!(float(-f32::NAN), None);
    assert_eq!(float(f32::from_bits(0x7f80_0001)), None);
}

#[test]
fn the_path_is_one_that_can_be_mapped() {
    let longest = format!("/{}", "a".repeat(MAX_PATH - 1));
    let data = message(&longest, ",", &[]);
    assert_eq!(read(&data), Some((longest.as_str(), None)));
    let long = format!("{longest}a");
    for path in ["", "/", "a", "/a b", "/a\n", "/å", &long] {
        assert_eq!(read(&message(path, ",", &[])), None, "{path:?}");
    }
    assert_eq!(read(b"/\xff\0\0,\0\0\0"), None);
}

/// One message with each type that can follow the first argument.
fn every_type() -> Vec<u8> {
    let arguments = [
        &[0; 4][..],               // f
        &[0; 4],                   // i
        &string("text"),           // s
        &[0, 0, 0, 1, 9, 0, 0, 0], // b
        &[0; 8],                   // h
        &[0; 8],                   // t
        &[0; 8],                   // d
        &string(""),               // S
        &[0; 12],                  // c r m
    ]
    .concat();
    message(
        "/a",
        ",fisbhtdScrmTFNI[i]",
        &[&arguments[..], &[0; 4]].concat(),
    )
}

#[test]
fn further_arguments_are_not_used() {
    assert_eq!(read(&every_type()), Some(("/a", Some(0.0))));
    let two = message("/a", ",Tf", &f32::NAN.to_be_bytes());
    assert_eq!(read(&two), Some(("/a", Some(1.0))));
}

#[test]
fn truncated_data_gives_nothing() {
    let whole = [
        message("/fader/1", ",f", &0.5_f32.to_be_bytes()),
        message("/go", ",", &[]),
        every_type(),
    ];
    for data in whole {
        assert!(read(&data).is_some());
        for length in 0..data.len() {
            assert_eq!(read(&data[..length]), None, "{:?}", &data[..length]);
        }
    }
}

#[test]
fn malformed_data_gives_nothing() {
    let cases: [&[u8]; 12] = [
        // No type tag string.
        b"/a\0\0",
        // It does not start with a comma.
        b"/a\0\0f\0\0\0\0\0\0\0",
        // Padding that is not zeros.
        b"/a\0x,\0\0\0",
        b"/a\0\0,\0\0x",
        b"/a\0\0,Ts\0a\0\0x",
        b"/a\0\0,Tb\0\0\0\0\x01\x09\0\0x",
        // Bytes after the last argument.
        b"/a\0\0,\0\0\0\0\0\0\0",
        // A first argument of another type.
        b"/a\0\0,s\0\0a\0\0\0",
        // An unknown type after the first.
        b"/a\0\0,Tq\0",
        // Arrays that are not closed or not opened.
        b"/a\0\0,T[\0",
        b"/a\0\0,T]\0",
        // A blob with a negative length.
        b"/a\0\0,Tb\0\xff\xff\xff\xff",
    ];
    for data in cases {
        assert_eq!(read(data), None, "{data:?}");
    }
    // With zeros there, the string and the blob are taken.
    for data in [
        &b"/a\0\0,Ts\0a\0\0\0"[..],
        b"/a\0\0,Tb\0\0\0\0\x01\x09\0\0\0",
    ] {
        assert_eq!(read(data), Some(("/a", Some(1.0))), "{data:?}");
    }
    let huge = message("/a", ",Tb", &i32::MAX.to_be_bytes());
    assert_eq!(read(&huge), None);
}

#[test]
fn oversized_data_gives_nothing() {
    // The path and the tags take 8 bytes and the length of the blob 4.
    let sized = |length: usize| {
        let mut blob = (length as i32).to_be_bytes().to_vec();
        blob.resize(4 + length, 1);
        message("/a", ",Tb", &blob)
    };
    let most = sized(MAX_DATAGRAM - 12);
    assert_eq!(most.len(), MAX_DATAGRAM);
    assert_eq!(read(&most), Some(("/a", Some(1.0))));
    let more = sized(MAX_DATAGRAM - 8);
    assert_eq!(more.len(), MAX_DATAGRAM + 4);
    assert_eq!(read(&more), None);
}

#[test]
fn a_bundle_gives_nothing() {
    let inner = message("/a", ",T", &[]);
    let size = (inner.len() as i32).to_be_bytes();
    let bundle = [&string("#bundle")[..], &[0; 8], &size, &inner].concat();
    assert_eq!(read(&bundle), None);
}

#[test]
fn random_bytes_never_panic() {
    // Xorshift, so that a failure comes again.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    // Mostly what messages are made of, to get far into them.
    let some = b"\0\0\0\0\0\0/,#abfisTFNI[]htd\x01\x04\x3f\x7f\x80\xff";
    let valid = every_type();
    let mut taken = 0;
    for round in 0..200_000 {
        let mut data = match round % 4 {
            0 => (0..random(64)).map(|_| random(256) as u8).collect(),
            1 => (0..random(64)).map(|_| some[random(some.len())]).collect(),
            2 => {
                let mut data = string("/a");
                data.push(b',');
                data.extend((0..random(32)).map(|_| some[random(some.len())]));
                data
            }
            _ => valid.clone(),
        };
        if round % 4 == 3 {
            for _ in 0..1 + random(3) {
                let at = random(data.len());
                data[at] = some[random(some.len())];
            }
        }
        if let Some((path, value)) = read(&data) {
            taken += 1;
            assert_eq!(check_input(&format!("osc:{path}")), Ok(()));
            assert!(value.is_none_or(|v| (0.0..=1.0).contains(&v)));
        }
    }
    assert!(taken > 1000, "{taken}");
}

#[test]
fn an_order_is_written_like_this() {
    let on = |port, network| Some(Order::On { port, network });
    assert_eq!(order(""), Some(Order::Tell));
    assert_eq!(order("off"), Some(Order::Off));
    assert_eq!(order("on 9000"), on(9000, false));
    assert_eq!(order("on 65535 network"), on(65535, true));
    for wrong in [
        "on",
        "on 0",
        "on 65536",
        "on x",
        "on 9000 all",
        "off 1",
        "9000",
    ] {
        assert_eq!(order(wrong), None, "{wrong}");
    }
}

#[test]
fn only_the_user_can_order_it() {
    for line in [
        "osc",
        "osc on 9000",
        "osc on 9000 network",
        "osc off",
        "map cc:1:1 do osc off",
        "key F5 osc on 9000",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
}

/// `/button` is a button and `/fader` a fader.
fn queue() -> Queue {
    let mut queue = Queue::default();
    queue.set_inputs(BTreeMap::from([
        ("osc:/button".to_string(), false),
        ("osc:/fader".to_string(), true),
    ]));
    queue
}

/// Take all, as fast as is allowed, with the time when each was taken.
fn drain(queue: &mut Queue) -> Vec<(Instant, String, f32)> {
    let mut now = Instant::now();
    let mut all = Vec::new();
    while let Some(due) = queue.due(now) {
        now = now.max(due);
        if let Some((input, value)) = queue.take(now) {
            all.push((now, input, value));
        }
    }
    all
}

fn values(queue: &mut Queue, of: &str) -> Vec<f32> {
    let all = drain(queue).into_iter();
    all.filter(|(_, input, _)| input == of)
        .map(|(_, _, value)| value)
        .collect()
}

#[test]
fn only_the_latest_value_of_a_fader_waits() {
    let mut queue = queue();
    for value in [0.1, 0.9, 0.2, 0.7, 0.3] {
        queue.push("/fader", Some(value));
    }
    assert_eq!(queue.len(), 1);
    assert_eq!(values(&mut queue, "osc:/fader"), [0.3]);
    // One without a value says nothing to it.
    queue.push("/fader", None);
    assert!(values(&mut queue, "osc:/fader").is_empty());
    queue.push("/fader", Some(0.6));
    queue.push("/fader", None);
    assert_eq!(values(&mut queue, "osc:/fader"), [0.6]);
}

/// Else a flood of them would wake the desk for each one.
#[test]
fn a_message_without_a_value_does_not_wait_for_a_fader() {
    let mut queue = queue();
    for _ in 0..1000 {
        queue.push("/fader", None);
        assert!(queue.is_empty());
    }
}

#[test]
fn a_flood_keeps_the_press_and_the_release_of_a_button() {
    let mut queue = queue();
    for (sent, done) in [
        (&[1.0, 0.0][..], &[1.0, 0.0][..]),
        (&[1.0, 0.0, 1.0, 0.0, 1.0, 0.0], &[1.0, 0.0]),
        (&[1.0, 0.0, 1.0, 0.0, 1.0], &[1.0, 0.0, 1.0]),
        (&[0.0, 1.0, 0.0, 1.0], &[0.0, 1.0]),
        (&[0.6, 0.7, 0.8], &[0.8]),
    ] {
        for &value in sent {
            queue.push("/button", Some(value));
        }
        assert_eq!(values(&mut queue, "osc:/button"), done, "{sent:?}");
    }
    for _ in 0..1000 {
        queue.push("/button", None);
    }
    assert_eq!(values(&mut queue, "osc:/button"), [1.0, 0.0]);
}

#[test]
fn clearing_keeps_that_a_button_was_let_go() {
    let mut queue = queue();
    queue.push("/fader", Some(0.0));
    queue.push("/button", Some(0.0));
    queue.push("/button", Some(1.0));
    queue.push("/pressed", Some(1.0));
    queue.clear();
    assert_eq!(queue.len(), 2);
    let done = drain(&mut queue).into_iter();
    let done: Vec<_> = done.map(|(_, input, value)| (input, value)).collect();
    assert_eq!(done, [("osc:/button".to_string(), 0.0)]);
}

#[test]
fn the_queue_is_bounded_and_mapped_paths_get_through() {
    let mut queue = queue();
    let start = Instant::now();
    queue.push("/button", Some(1.0));
    assert_eq!(queue.take(start), Some(("osc:/button".into(), 1.0)));
    for i in 0..10_000 {
        queue.push(&format!("/noise/{i}"), Some(1.0));
    }
    assert_eq!(queue.len(), MAX_QUEUE);
    assert_eq!(queue.unmapped(), Some("/noise/9999"));
    // They take the place of others, and go first.
    queue.push("/button", Some(0.0));
    queue.push("/fader", Some(0.5));
    assert_eq!(queue.len(), MAX_QUEUE);
    assert_eq!(queue.unmapped(), Some("/noise/9999"));
    let done = drain(&mut queue);
    assert_eq!(done.len(), MAX_QUEUE);
    assert_eq!(done[0].1, "osc:/button");
    assert_eq!(done[0].2, 0.0);
    assert_eq!(done[1].1, "osc:/fader");
}

#[test]
fn a_release_finds_room_among_mapped_paths() {
    let mut queue = Queue::default();
    let path = |i| format!("/{i}");
    let all = (0..=MAX_QUEUE).map(|i| (format!("osc:/{i}"), false));
    queue.set_inputs(all.collect());
    for i in 0..MAX_QUEUE {
        queue.push(&path(i), Some(1.0));
    }
    queue.push(&path(MAX_QUEUE), Some(0.0));
    assert_eq!(queue.len(), MAX_QUEUE);
    let last = format!("osc:/{MAX_QUEUE}");
    assert_eq!(values(&mut queue, &last), [0.0]);
}

#[test]
fn at_most_200_a_second_are_done() {
    let mut queue = Queue::default();
    for i in 0..MAX_QUEUE {
        queue.push(&format!("/{i}"), Some(1.0));
    }
    let start = Instant::now();
    assert!(queue.take(start).is_some());
    // Not another at once.
    assert_eq!(queue.take(start), None);
    assert_eq!(queue.take(start + Duration::from_millis(4)), None);
    let done = drain(&mut queue);
    let first = done[0].0;
    let second = done.iter().filter(|d| d.0 < first + Duration::from_secs(1));
    assert_eq!(second.count(), 200);
}

/// With the whole program, which a test can only do where the others can.
#[cfg(unix)]
mod listening {
    use std::io::{Read, Write};
    use std::net::{TcpStream, UdpSocket};
    use std::time::{Duration, Instant};

    use serde_json::{json, Value};

    use super::common::{Desk, Stage};
    use super::{message, string};

    /// A port that nothing has now.
    fn free() -> u16 {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.local_addr().unwrap().port()
    }

    fn nothing_listens(port: u16) -> bool {
        UdpSocket::bind(("127.0.0.1", port)).is_ok()
    }

    struct Dry {
        desk: Desk,
        page: u16,
        osc: u16,
        from: UdpSocket,
    }

    impl Dry {
        fn open(stage: &Stage) -> Dry {
            let mut desk = Desk::open(stage.play("a.json", &["--ui", "0"]));
            let out = desk.until("Control page: http://127.0.0.1:");
            assert!(out.contains("nothing is sent"), "{out}");
            let at = out.split("Control page: http://127.0.0.1:").nth(1);
            let page = at.unwrap().split('/').next().unwrap().parse().unwrap();
            // Before the port is chosen, so that it cannot get that one.
            let from = UdpSocket::bind("127.0.0.1:0").unwrap();
            Dry {
                desk,
                page,
                osc: free(),
                from,
            }
        }

        /// Say a command and wait for its reply.
        fn say(&mut self, line: &str, reply: &str) -> String {
            self.desk.say(&format!("{line}\n"));
            self.desk.until(reply)
        }

        fn on(&mut self) {
            let line = format!("osc on {}", self.osc);
            self.say(&line, "for this computer only");
        }

        fn send(&self, path: &str, value: Option<f32>) {
            let data = match value {
                Some(value) => message(path, ",f", &value.to_be_bytes()),
                None => [string(path), string(",")].concat(),
            };
            self.from.send_to(&data, ("127.0.0.1", self.osc)).unwrap();
        }

        fn http(&self, request: &str) -> Value {
            let mut stream = TcpStream::connect(("127.0.0.1", self.page)).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
        }

        fn state(&self) -> Value {
            let page = self.page;
            self.http(&format!(
                "GET /state HTTP/1.1\r\nHost: 127.0.0.1:{page}\r\n\r\n"
            ))
        }

        #[track_caller]
        fn wait_for(&self, what: &str, value: Value) {
            let start = Instant::now();
            loop {
                let found = self.state().pointer(what).cloned().unwrap_or_default();
                if found == value {
                    return;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "{what} is {found}, not {value}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        fn quit(mut self) {
            self.desk.say("q!\n");
            assert!(self.desk.child.wait().unwrap().success());
        }
    }

    const MAP: [&str; 3] = [
        "map osc:/master master",
        "map osc:/dark do blackout on",
        "map osc:/dark let go blackout off",
    ];

    fn mapped(dry: &mut Dry) {
        for line in MAP {
            dry.desk.say(&format!("{line}\n"));
        }
        dry.say("osc", "OSC is off");
    }

    #[test]
    fn a_fader_and_a_button_work_only_while_it_listens() {
        let stage = Stage::new("osc works");
        let mut dry = Dry::open(&stage);
        mapped(&mut dry);
        // Off at the start.
        assert_eq!(dry.state()["osc"], json!({ "on": null, "unmapped": null }));
        assert!(nothing_listens(dry.osc));
        dry.send("/master", Some(0.1));

        dry.on();
        assert!(!nothing_listens(dry.osc));
        let on = json!({ "port": dry.osc, "network": false });
        assert_eq!(dry.state()["osc"]["on"], on);
        assert_eq!(dry.state()["master"], json!(100.0));
        dry.send("/master", Some(0.5));
        dry.wait_for("/master", json!(50.0));
        dry.send("/dark", Some(1.0));
        dry.wait_for("/blackout", json!(true));
        dry.send("/dark", Some(0.0));
        dry.wait_for("/blackout", json!(false));
        // One without a value presses and lets go.
        dry.desk.say("map osc:/go do blackout on\n");
        // So that it is mapped before the message comes.
        dry.say("osc", "for this computer only");
        dry.send("/go", None);
        dry.wait_for("/blackout", json!(true));
        dry.send("/learn/me", Some(1.0));
        dry.wait_for("/osc/unmapped", json!("/learn/me"));

        dry.say("osc off", "OSC is off");
        assert!(nothing_listens(dry.osc));
        assert_eq!(dry.state()["osc"]["on"], Value::Null);
        dry.send("/master", Some(0.1));
        // On again, and nothing of that is left.
        dry.on();
        dry.send("/learn/more", Some(1.0));
        dry.wait_for("/osc/unmapped", json!("/learn/more"));
        assert_eq!(dry.state()["master"], json!(50.0));
        // It stays on when another show is made.
        let new = stage.home.join("b.json");
        dry.say(&format!("new! {}", new.display()), "new show");
        assert!(!nothing_listens(dry.osc));
        let port = dry.osc;
        dry.quit();
        assert!(nothing_listens(port));

        // And it is off at the next start.
        let dry = Dry::open(&stage);
        assert_eq!(dry.state()["osc"]["on"], Value::Null);
        assert!(nothing_listens(port));
        dry.quit();
    }

    #[test]
    fn a_port_in_use_is_said_and_nothing_changes() {
        let stage = Stage::new("osc in use");
        let mut dry = Dry::open(&stage);
        let taken = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let line = format!("osc on {port}");
        dry.say(&line, &format!("error: osc on {port}: "));
        assert_eq!(dry.state()["osc"]["on"], Value::Null);
        dry.on();
        dry.say(&line, &format!("error: osc on {port}: "));
        assert_eq!(dry.state()["osc"]["on"]["port"], json!(dry.osc));
        assert!(!nothing_listens(dry.osc));
        dry.quit();
    }

    #[test]
    fn an_app_a_macro_and_an_input_cannot_turn_it_on() {
        let stage = Stage::new("osc apps");
        let mut dry = Dry::open(&stage);
        let out = dry.say("app claude change", "Its key is ");
        let key = out.split("Its key is ").nth(1).unwrap();
        let key: String = key.chars().take_while(char::is_ascii_hexdigit).collect();
        let line = format!("osc on {}", dry.osc);
        let page = dry.page;
        for line in [line.as_str(), "osc", "osc off"] {
            let body = json!({ "lines": [line] }).to_string();
            let done = dry.http(&format!(
                "POST /api/run HTTP/1.1\r\nHost: 127.0.0.1:{page}\r\nAuthorization: Bearer {key}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ));
            assert_eq!(done["done"], json!([]), "{done}");
            let error = done["error"].as_str().unwrap();
            assert!(error.contains("only the user"), "{error}");
        }
        dry.say(&format!("map cc:1:1 do {line}"), "error: ");
        dry.say("record", "");
        dry.say("blackout off", "");
        dry.say("macro Quiet", "");
        dry.say(&format!("add 1 {line}"), "error: ");
        // A song keeps it, as it keeps any command, but does not do it.
        dry.say(
            &format!("song add One\nsong 1 do {line}"),
            "song 1 One does",
        );
        dry.say("song go 1", "a song cannot do anything with");
        dry.say("osc", "OSC is off");
        assert!(nothing_listens(dry.osc));
        dry.quit();
    }

    #[test]
    fn what_is_held_is_let_go_when_it_stops_listening_there() {
        let stage = Stage::new("osc let go");
        let mut dry = Dry::open(&stage);
        mapped(&mut dry);
        dry.on();
        // A fader that is up stays where it is.
        dry.send("/master", Some(0.8));
        dry.wait_for("/master", json!(80.0));
        dry.send("/dark", Some(1.0));
        dry.wait_for("/blackout", json!(true));
        dry.say("osc off", "OSC is off");
        dry.wait_for("/blackout", json!(false));
        assert_eq!(dry.state()["master"], json!(80.0));
        // It can be pressed again, and another port lets go too.
        dry.on();
        dry.send("/dark", Some(1.0));
        dry.wait_for("/blackout", json!(true));
        let before = dry.osc;
        dry.osc = free();
        dry.on();
        dry.wait_for("/blackout", json!(false));
        assert!(nothing_listens(before));
        dry.send("/dark", Some(1.0));
        dry.wait_for("/blackout", json!(true));
        // The same again changes nothing.
        dry.on();
        assert_eq!(dry.state()["blackout"], json!(true));
        dry.quit();
    }

    #[test]
    fn a_flood_ends_at_the_last_value() {
        let stage = Stage::new("osc flood");
        let mut dry = Dry::open(&stage);
        mapped(&mut dry);
        dry.on();
        dry.send("/dark", Some(1.0));
        dry.wait_for("/blackout", json!(true));
        // Far more than 200 a second, but in small lots, as a computer drops
        // what comes faster than it is read.
        for i in 0..2000 {
            dry.send("/master", Some((i % 100) as f32 / 100.0));
            dry.send(&format!("/noise/{i}"), Some(1.0));
            if i == 1000 {
                dry.send("/dark", Some(0.0));
            }
            if i % 20 == 19 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        dry.send("/master", Some(0.25));
        dry.wait_for("/master", json!(25.0));
        dry.wait_for("/blackout", json!(false));
        // The desk still answers, also to what is typed.
        dry.say("osc off", "OSC is off");
        dry.quit();
    }
}
