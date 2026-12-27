//! Art-Net timecode in, over the loopback on a port that each test picks.

use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

use lumora_desk::artnet_time::{read, Listener, MOST_PACKETS, MOST_POSITIONS, MOST_WAITING};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::timecode::{Rate, Timecode};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn desk(lines: &[&str]) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in lines {
        say(&mut r, line);
    }
    r
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        Ok(_) => panic!("{line}: not a text"),
        Err(e) => panic!("{line}: {e}"),
    }
}

/// The line of `timecode` for one track.
fn line(r: &mut Runner, number: usize) -> String {
    let text = say(r, "timecode");
    text.lines().nth(number - 1).unwrap().to_string()
}

/// A port that is free now.
fn port() -> u16 {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.local_addr().unwrap().port()
}

fn listener() -> (Listener, u16) {
    let port = port();
    (Listener::new(port, || {}), port)
}

fn packet(stream: u8, at: [u8; 4], kind: u8) -> Vec<u8> {
    let mut data = b"Art-Net\0".to_vec();
    let [h, m, s, f] = at;
    data.extend([0x00, 0x97, 0, 14, 0, stream, f, s, m, h, kind]);
    data
}

/// A sender with this address on the loopback.
fn sender(from: u8) -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, from), 0)).unwrap();
    socket.set_broadcast(true).unwrap();
    socket
}

fn to(port: u16) -> (Ipv4Addr, u16) {
    (Ipv4Addr::LOCALHOST, port)
}

/// Follow for this long, and give back all that was newly wrong.
fn follow(r: &mut Runner, l: &mut Listener, time: Duration) -> Vec<String> {
    let end = Instant::now() + time;
    let mut wrong = Vec::new();
    loop {
        wrong.extend(r.follow_artnet(l));
        if Instant::now() >= end {
            return wrong;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Send frames 0 to 11 of `second`, each at its time, from each of these.
fn play(
    r: &mut Runner,
    l: &mut Listener,
    senders: &[(&UdpSocket, u8, u8)],
    target: (Ipv4Addr, u16),
    kind: u8,
) -> Vec<String> {
    let per_second = [24, 25, 30, 30][usize::from(kind)];
    let mut wrong = r.follow_artnet(l);
    let start = Instant::now();
    for frame in 0..12u8 {
        let due = start + Duration::from_secs(1) * u32::from(frame) / per_second;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        for &(socket, stream, hour) in senders {
            let data = packet(stream, [hour, 2, 3, frame], kind);
            socket.send_to(&data, target).unwrap();
        }
        wrong.extend(r.follow_artnet(l));
    }
    wrong.extend(follow(r, l, Duration::from_millis(20)));
    wrong
}

#[test]
fn each_type_is_its_rate() {
    let kinds = [
        (0, "24", ':'),
        (1, "25", ':'),
        (2, "29.97df", ';'),
        (3, "30", ':'),
    ];
    for (kind, rate, sep) in kinds {
        let (mut l, port) = listener();
        let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
        let wrong = play(&mut r, &mut l, &[(&sender(1), 0, 1)], to(port), kind);
        assert_eq!(wrong, Vec::<String>::new());
        let text = line(&mut r, 1);
        assert!(text.contains(". locked at 01:02:03"), "{rate}: {text}");
        let (_, at) = read(&packet(0, [1, 2, 3, 4], kind)).unwrap();
        assert_eq!(at.rate(), Rate::named(rate).unwrap());
        assert_eq!(at.to_string(), format!("01:02:03{sep}04"));
    }
}

#[test]
fn what_is_broadcast_on_the_card_is_heard() {
    // Only Linux takes all of 127.0.0.0/8 for the loopback like this.
    if !cfg!(target_os = "linux") {
        return;
    }
    let (mut l, port) = listener();
    let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
    let all = (Ipv4Addr::new(127, 255, 255, 255), port);
    play(&mut r, &mut l, &[(&sender(1), 0, 1)], all, 1);
    let text = line(&mut r, 1);
    assert!(text.contains(". locked at 01:02:03"), "{text}");
}

#[test]
fn two_streams_go_to_two_tracks_and_a_sender_can_be_named() {
    let (mut l, port) = listener();
    let mut r = desk(&[
        "timecode 1 source artnet 127.0.0.1 stream 1",
        "timecode 2 source artnet 127.0.0.1 stream 2 from 127.0.0.3",
    ]);
    let (a, b, c) = (sender(2), sender(3), sender(4));
    // The one of `c` is not for track 2, and stream 7 is for none.
    let all = [(&a, 1, 1), (&c, 2, 9), (&b, 2, 2), (&a, 7, 7)];
    let wrong = play(&mut r, &mut l, &all, to(port), 1);
    assert_eq!(wrong, Vec::<String>::new());
    let one = line(&mut r, 1);
    assert!(one.contains("source artnet 127.0.0.1 stream 1, "), "{one}");
    assert!(one.contains(". locked at 01:02:03"), "{one}");
    let two = line(&mut r, 2);
    assert!(two.contains("stream 2 from 127.0.0.3, "), "{two}");
    assert!(two.contains(". locked at 02:02:03"), "{two}");
}

#[test]
fn of_two_senders_the_first_is_kept_until_it_is_quiet() {
    let (mut l, port) = listener();
    let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
    let (a, b) = (sender(2), sender(3));
    let wrong = play(&mut r, &mut l, &[(&a, 0, 1), (&b, 0, 2)], to(port), 1);
    let said = "Art-Net timecode stream 0 on 127.0.0.1 comes from two senders: 127.0.0.2 is followed and 127.0.0.3 is not";
    assert_eq!(wrong, [said]);
    assert!(say(&mut r, "timecode").ends_with(said));
    let text = line(&mut r, 1);
    assert!(text.contains(" at 01:02:03"), "{text}");

    follow(&mut r, &mut l, Duration::from_millis(1100));
    assert!(!say(&mut r, "timecode").contains("two senders"));
    let wrong = play(&mut r, &mut l, &[(&b, 0, 2)], to(port), 1);
    assert_eq!(wrong, Vec::<String>::new());
    let text = line(&mut r, 1);
    assert!(text.contains(" at 02:02:03"), "{text}");
}

#[test]
fn what_is_wrong_is_left_out() {
    let good = packet(0, [1, 2, 3, 4], 1);
    assert!(read(&good).is_some());
    for length in 0..good.len() {
        assert!(read(&good[..length]).is_none(), "{length}");
    }
    let change = |at: usize, to: u8| {
        let mut data = good.clone();
        data[at] = to;
        data
    };
    let mut bad = vec![
        change(0, b'a'),
        change(7, 1),
        // ArtDmx.
        change(9, 0x50),
        change(11, 13),
        change(14, 25),
        change(15, 60),
        change(16, 60),
        change(17, 24),
        change(18, 4),
        // A number that drop frame leaves out.
        packet(0, [1, 1, 0, 0], 2),
    ];
    // Random bytes, also behind a good start.
    let mut seed = 1u64;
    let mut byte = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as u8
    };
    for n in 0..2000 {
        let length = usize::from(byte()) % 40;
        let mut data: Vec<u8> = (0..length).map(|_| byte()).collect();
        if n % 2 == 0 {
            data.splice(0..0, good[..10].iter().copied());
            // Never a version and a type that are both right.
            if data.len() > 18 {
                data[18] |= 4;
            }
        }
        bad.push(data);
    }
    let (mut l, port) = listener();
    let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
    r.follow_artnet(&mut l);
    let socket = sender(1);
    for (n, data) in bad.iter().enumerate() {
        assert!(read(data).is_none(), "{data:?}");
        socket.send_to(data, to(port)).unwrap();
        if n % 100 == 0 {
            follow(&mut r, &mut l, Duration::from_millis(5));
        }
    }
    follow(&mut r, &mut l, Duration::from_millis(50));
    assert!(line(&mut r, 1).ends_with("when lost stop. none"));
    // And it still reads.
    play(&mut r, &mut l, &[(&socket, 0, 1)], to(port), 1);
    assert!(line(&mut r, 1).contains(". locked at 01:02:03"));
}

#[test]
fn a_flood_leaves_little_to_do() {
    let (mut l, port) = listener();
    let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
    r.follow_artnet(&mut l);
    let socket = sender(1);
    let start = Instant::now();
    for n in 0..50_000u32 {
        let data = packet(0, [1, 2, 3, (n % 25) as u8], 1);
        // The system may refuse some, which is as good.
        let _ = socket.send_to(&data, to(port));
    }
    std::thread::sleep(Duration::from_millis(200));
    let seconds = start.elapsed().as_secs() as usize + 1;
    let waiting = l.take().len();
    assert!(waiting > 0);
    assert!(
        waiting <= MOST_WAITING.min(seconds * MOST_POSITIONS as usize),
        "{waiting}"
    );
}

#[test]
fn what_waited_through_a_flood_pause_is_thrown_away() {
    let (mut l, port) = listener();
    let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
    r.follow_artnet(&mut l);
    let socket = sender(1);
    let send = |hour: u8| {
        let data = packet(0, [hour, 0, 0, 0], 1);
        socket.send_to(&data, to(port)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
    };
    // In bursts that the socket holds, until more than are read in a second.
    for n in 0..2 * MOST_PACKETS {
        socket.send_to(b"x", to(port)).unwrap();
        if n % 100 == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    l.take();
    send(9);
    assert!(l.take().is_empty(), "not paused");
    std::thread::sleep(Duration::from_millis(1200));
    assert!(l.take().is_empty(), "old timecode was taken as new");
    send(5);
    assert_eq!(l.take().len(), 1);
}

#[test]
fn two_addresses_of_one_card_are_both_heard() {
    // Only Linux has all of 127.0.0.0/8 on the loopback.
    if !cfg!(target_os = "linux") {
        return;
    }
    let (mut l, port) = listener();
    let mut r = desk(&[
        "timecode 1 source artnet 127.0.0.1",
        "timecode 2 source artnet 127.0.0.2 stream 2",
    ]);
    let (a, b) = (sender(3), sender(4));
    let wrong = play(&mut r, &mut l, &[(&a, 0, 1), (&b, 2, 2)], to(port), 1);
    assert_eq!(wrong, Vec::<String>::new());
    assert!(line(&mut r, 1).contains(". locked at 01:02:03"));
    assert!(line(&mut r, 2).contains(". locked at 02:02:03"));
    // The other goes on when one is taken away.
    say(&mut r, "timecode 1 source off");
    let wrong = play(&mut r, &mut l, &[(&b, 2, 5)], to(port), 1);
    assert_eq!(wrong, Vec::<String>::new());
    assert!(line(&mut r, 2).contains(" at 05:02:03"));
}

#[test]
fn a_port_that_is_taken_is_said_and_tried_again() {
    let port = port();
    let taken = UdpSocket::bind(to(port)).unwrap();
    let mut l = Listener::new(port, || {});
    let mut r = desk(&["timecode 1 source artnet 127.0.0.1"]);
    let wrong = follow(&mut r, &mut l, Duration::from_millis(50));
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    let said = format!("Art-Net timecode on 127.0.0.1: port {port} is taken by another program");
    assert!(wrong[0].starts_with(&said), "{wrong:?}");
    assert!(say(&mut r, "timecode").contains(&said));
    drop(taken);
    follow(&mut r, &mut l, Duration::from_millis(1100));
    assert!(!say(&mut r, "timecode").contains(&said));
    assert!(UdpSocket::bind(to(port)).is_err());
}

#[test]
fn nothing_listens_unless_a_track_uses_it() {
    let (mut l, port) = listener();
    let free = || UdpSocket::bind(to(port)).is_ok();
    let mut r = desk(&[]);
    r.follow_artnet(&mut l);
    assert!(free());
    say(&mut r, "timecode 1 source artnet 127.0.0.1");
    r.follow_artnet(&mut l);
    assert!(!free());
    say(&mut r, "timecode 1 source off");
    r.follow_artnet(&mut l);
    assert!(free());
    // As older shows have it.
    say(&mut r, "timecode 1 source artnet");
    let wrong = r.follow_artnet(&mut l);
    assert!(wrong[0].contains("names no network card"), "{wrong:?}");
    assert!(free());
}

#[test]
fn the_show_keeps_the_source() {
    let old = r#"{"timecode":{"1":{"source":"artnet"}}}"#;
    let show = Show::loads(old).unwrap();
    assert!(show.dumps().contains(r#""source":"artnet""#));
    let mut r = desk(&["timecode 1 source artnet 10.0.0.2 stream 3 from 10.0.0.5"]);
    let show = Show::loads(&r.show()).unwrap();
    assert_eq!(show.timecode.sources().len(), 1);
    assert!(say(&mut r, "timecode").contains("artnet 10.0.0.2 stream 3 from 10.0.0.5"));
    for wrong in [
        "eth0",
        "0.0.0.0",
        "255.255.255.255",
        "10.0.0.2 stream 256",
        "10.0.0.2 from 224.0.0.1",
        "10.0.0.2 from 10.0.0.5 stream 1",
    ] {
        let line = format!("timecode 1 source artnet {wrong}");
        assert!(r.command(&line, 0).is_err(), "{line}");
    }
    let at = Timecode::new(Rate::Fps25, 0, 0, 0, 0).unwrap();
    assert_eq!(read(&packet(0, [0; 4], 1)), Some((0, at)));
}
