//! sACN encoder against `vectors/sacn.json` (from `tools/vectors_sacn.py`).

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::path::Path;
use std::time::{Duration, Instant};

use lumora_engine::output::{Config, Destination, Error, Output, Second};
use lumora_engine::route::{Protocol, Route, Routes};
use lumora_engine::sacn::{
    encode_data_packet, encode_data_packet_into, multicast_address, PACKET_SIZE,
};
use serde_json::Value;

fn load() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vectors/sacn.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Run a vector input; non-integer or non-string values are rejected,
/// as Python rejects them.
fn run(v: &Value, c: &Value, out: Option<&mut [u8]>) -> Result<Vec<u8>, ()> {
    let data = hex(v["data"][c["data"].as_str().unwrap()].as_str().unwrap());
    let cid = c["cid"].as_str().map(hex).ok_or(())?;
    let name = c["name"].as_str().ok_or(())?;
    let int = |k: &str| c[k].as_i64().ok_or(());
    let (u, p, s, o) = (
        int("universe")?,
        int("priority")?,
        int("sequence")?,
        int("options")?,
    );
    match out {
        None => encode_data_packet(u, &data, &cid, name, p, s, o).map_err(|_| ()),
        Some(buf) => {
            encode_data_packet_into(buf, u, &data, &cid, name, p, s, o).map_err(|_| ())?;
            Ok(buf.to_vec())
        }
    }
}

#[test]
fn packets_match_python() {
    let v = load();
    for case in v["packets"].as_array().unwrap() {
        let input = &case["input"];
        let mut buf = [0u8; PACKET_SIZE];
        let got = run(&v, input, None);
        let got_into = run(&v, input, Some(&mut buf));
        assert_eq!(got, got_into, "{case}");
        match case.get("ok") {
            Some(want) => assert_eq!(to_hex(&got.expect("ok")), want.as_str().unwrap(), "{case}"),
            None => assert!(got.is_err(), "{case}"),
        }
    }
}

#[test]
fn multicast_matches_python() {
    for case in load()["multicast"].as_array().unwrap() {
        let got = case["universe"]
            .as_i64()
            .ok_or(())
            .and_then(|u| multicast_address(u).map_err(|_| ()));
        match case.get("ok") {
            Some(want) => assert_eq!(got.unwrap(), want.as_str().unwrap(), "{case}"),
            None => assert!(got.is_err(), "{case}"),
        }
    }
}

#[test]
fn bad_buffer_and_untouched_on_error() {
    let data = [0u8; 512];
    let cid = [0u8; 16];
    for len in [0, 637, 639] {
        let mut buf = vec![0xAAu8; len];
        assert!(encode_data_packet_into(&mut buf, 1, &data, &cid, "x", 100, 0, 0).is_err());
        assert!(buf.iter().all(|b| *b == 0xAA));
    }
    let mut buf = [0xAAu8; PACKET_SIZE];
    assert!(encode_data_packet_into(&mut buf, 0, &data, &cid, "x", 100, 0, 0).is_err());
    assert!(buf.iter().all(|b| *b == 0xAA));
    // A reused buffer is fully overwritten, including the name padding.
    encode_data_packet_into(&mut buf, 1, &data, &cid, "longer name", 100, 0, 0).unwrap();
    encode_data_packet_into(&mut buf, 1, &data, &cid, "a", 100, 0, 0).unwrap();
    assert_eq!(
        &buf[..],
        &encode_data_packet(1, &data, &cid, "a", 100, 0, 0).unwrap()[..]
    );
}

#[test]
fn extreme_values_return_errors() {
    let data = [0u8; 512];
    let cid = [0u8; 16];
    for u in [i64::MIN, i64::MAX, 65537] {
        assert!(encode_data_packet(u, &data, &cid, "", 100, 0, 0).is_err());
        assert!(multicast_address(u).is_err());
    }
    assert!(encode_data_packet(1, &data, &cid, "", i64::MAX, 0, 0).is_err());
    assert!(encode_data_packet(1, &data, &cid, "", 100, i64::MIN, 0).is_err());
}

/// The priority is byte 108 of a data packet.
#[test]
fn every_sent_frame_has_the_priority_of_the_output() {
    let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
    rx.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let SocketAddr::V4(to) = rx.local_addr().unwrap() else {
        unreachable!()
    };
    let routes = |shift| Routes {
        all: vec![Route {
            shift,
            ..Route::sacn(Some(to))
        }],
        own: BTreeMap::new(),
    };
    let priority = || {
        let mut packet = [0; PACKET_SIZE];
        assert_eq!(rx.recv(&mut packet).unwrap(), PACKET_SIZE);
        (packet[108], packet[112] != 0)
    };
    for wanted in [0, 200] {
        let mut config = Config::new(Ipv4Addr::LOCALHOST, vec![1], [7; 16]);
        config.priority = i64::from(wanted);
        let mut output = Output::new(config).unwrap();
        output.set(&[1], &routes(0)).unwrap();
        output.enable();
        output.send(1, &[0; 512]).unwrap();
        assert_eq!(priority(), (wanted, false));
        // Another route ends the stream to the old place.
        output.set(&[1], &routes(1)).unwrap();
        for _ in 0..3 {
            assert_eq!(priority(), (wanted, true));
        }
        output.send(1, &[0; 512]).unwrap();
        assert_eq!(priority(), (wanted, false));
        assert!(output.stop().is_empty());
        for _ in 0..3 {
            assert_eq!(priority(), (wanted, true));
        }
    }
}

// Two networks, which here are two addresses of the loopback. Each card has a
// receiver of its own, which also sees from where a packet comes.

const FIRST: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 1);
const SECOND: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
/// No computer has an address of TEST-NET-1.
const NOWHERE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

struct Receiver {
    socket: UdpSocket,
    at: SocketAddrV4,
    /// The card that everything here must come from.
    from: Ipv4Addr,
}

impl Receiver {
    fn new(address: Ipv4Addr) -> Receiver {
        let socket = UdpSocket::bind((address, 0)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let SocketAddr::V4(at) = socket.local_addr().unwrap() else {
            unreachable!()
        };
        Receiver {
            socket,
            at,
            from: address,
        }
    }

    fn receive(&self) -> Vec<u8> {
        let mut packet = [0; 1024];
        let (n, from) = self.socket.recv_from(&mut packet).unwrap();
        assert_eq!(from.ip(), self.from);
        packet[..n].to_vec()
    }

    /// Nothing more is there, or comes in a moment.
    fn silent(&self) {
        self.socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        assert!(self.socket.recv(&mut [0; 1024]).is_err());
        self.socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
    }
}

fn pair() -> (Receiver, Receiver) {
    (Receiver::new(FIRST), Receiver::new(SECOND))
}

fn both_ways(a: &Receiver, b: &Receiver) -> Routes {
    let mut route = Route::sacn(Some(a.at));
    route.second = Some(b.at);
    Routes {
        all: vec![route],
        own: BTreeMap::new(),
    }
}

fn two_cards(interface: Ipv4Addr, second: Ipv4Addr) -> Config {
    let mut config = Config::new(interface, vec![1], [7; 16]);
    config.second = Some(Second {
        interface: second,
        to: None,
    });
    config
}

fn sending(config: Config, universes: &[i64], routes: &Routes) -> Output {
    let mut output = Output::new(config).unwrap();
    output.set(universes, routes).unwrap();
    output.enable();
    output
}

/// Universe, sequence, whether the stream ends.
fn told(p: &[u8]) -> (u8, u8, bool) {
    assert_eq!(p.len(), PACKET_SIZE);
    (p[114], p[111], p[112] == 0x40)
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn both_networks_get_the_same_packets_and_the_end_of_the_streams() {
    let (a, b) = pair();
    let mut config = two_cards(FIRST, SECOND);
    config.priority = 150;
    config.sequence = 254;
    let mut output = sending(config, &[1, 2], &both_ways(&a, &b));
    for (frame, sequence) in [254, 255, 0, 1].into_iter().enumerate() {
        let data = [frame as u8; 512];
        assert!(output.send_all(&[(1, &data), (2, &data)]).is_empty());
        for universe in [1, 2] {
            let packet = a.receive();
            assert_eq!(packet, b.receive());
            assert_eq!(told(&packet), (universe, sequence, false));
            // The same source.
            assert_eq!((&packet[22..38], packet[108]), (&[7; 16][..], 150));
        }
    }
    assert_eq!(output.trouble(), None);
    assert!(output.stop().is_empty());
    for universe in [1, 2] {
        for sequence in [2, 3, 4] {
            let packet = a.receive();
            assert_eq!(packet, b.receive());
            assert_eq!(told(&packet), (universe, sequence, true));
        }
    }
    a.silent();
    b.silent();
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn a_card_that_is_taken_away_is_named_and_the_other_goes_on_without_a_gap() {
    for gone in [0, 1] {
        let (a, b) = pair();
        let mut output = sending(two_cards(FIRST, SECOND), &[1], &both_ways(&a, &b));
        let cards = [&a, &b];
        let (lost, other) = (cards[gone], cards[1 - gone]);
        let mut sequence = 0_u8;
        let mut frame = |output: &mut Output| {
            output.send(1, &[sequence; 512]).unwrap();
            let packet = other.receive();
            assert_eq!(told(&packet), (1, sequence, false));
            sequence = sequence.wrapping_add(1);
            packet
        };
        assert_eq!(frame(&mut output), lost.receive());

        output.pull(gone, true);
        for _ in 0..50 {
            frame(&mut output);
        }
        lost.silent();
        let why = output.trouble().unwrap();
        let named = ["127.0.0.1 (--interface)", "127.0.0.2 (--second)"];
        assert!(
            why.contains(&format!("{} IS MISSING", named[gone])),
            "{why}"
        );
        assert!(!why.contains(named[1 - gone]), "{why}");
        assert_eq!(output.lone_trouble(), Some((gone as u8, why)));

        // Put back, it is found again, and goes on with the numbers of the other.
        output.pull(gone, false);
        lost.socket.set_nonblocking(true).unwrap();
        let start = Instant::now();
        let mut sent = BTreeMap::new();
        let back = loop {
            assert!(start.elapsed() < Duration::from_secs(30), "not found again");
            let packet = frame(&mut output);
            sent.insert(packet[111], packet);
            let mut packet = [0; PACKET_SIZE];
            if lost.socket.recv(&mut packet).is_ok() {
                break packet;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(back[..], sent[&back[111]][..]);
        while output.trouble().is_some() {
            assert!(start.elapsed() < Duration::from_secs(30), "still said");
            frame(&mut output);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn with_one_card_missing_at_the_start_the_other_sends() {
    for gone in [0, 1] {
        let rx = Receiver::new(if gone == 0 { SECOND } else { FIRST });
        let mut cards = [FIRST, SECOND];
        cards[gone] = NOWHERE;
        let config = two_cards(cards[0], cards[1]);
        let routes = Routes {
            all: vec![Route::sacn(Some(rx.at))],
            own: BTreeMap::new(),
        };
        let mut output = sending(config, &[1], &routes);
        let why = output.trouble().unwrap();
        assert!(
            why.contains("192.0.2.1") && why.contains("IS MISSING"),
            "{why}"
        );
        output.send(1, &[5; 512]).unwrap();
        assert_eq!(told(&rx.receive()), (1, 0, false));
        assert!(output.stop().is_empty());
        for sequence in 1..=3 {
            assert_eq!(told(&rx.receive()), (1, sequence, true));
        }
    }
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn without_any_card_or_with_the_same_one_twice_it_is_refused() {
    let other = Ipv4Addr::new(203, 0, 113, 2);
    let neither = Output::new(two_cards(NOWHERE, other)).map(|_| ());
    let why = neither.unwrap_err().to_string();
    assert!(
        why.contains("192.0.2.1") && why.contains("203.0.113.2"),
        "{why}"
    );
    for second in [FIRST, Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST] {
        let done = Output::new(two_cards(FIRST, second));
        assert!(matches!(done, Err(Error::Second)), "{second}");
    }
    // A second receiver is only for --unicast.
    let mut config = two_cards(FIRST, SECOND);
    config.second.as_mut().unwrap().to = Some("127.0.0.2:9".parse().unwrap());
    assert!(matches!(
        Output::new(config),
        Err(Error::InvalidDestination)
    ));
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn unicast_and_art_net_have_a_second_address() {
    let (a, b) = pair();
    let mut config = two_cards(FIRST, SECOND);
    config.destination = Destination::Unicast(a.at);
    config.second.as_mut().unwrap().to = Some(b.at);
    let mut output = sending(config, &[1], &Routes::default());
    output.send(1, &[3; 512]).unwrap();
    assert_eq!(a.receive(), b.receive());

    let (c, d) = pair();
    let mut route = Route::artnet(c.at);
    route.second = Some(d.at);
    let routes = Routes {
        all: vec![route],
        own: BTreeMap::new(),
    };
    let mut output = sending(two_cards(FIRST, SECOND), &[1], &routes);
    assert_eq!(output.targets(1)[0].protocol, Protocol::Artnet);
    for _ in 0..3 {
        output.send(1, &[4; 512]).unwrap();
        let packet = c.receive();
        assert_eq!((&packet[..8], packet[18]), (&b"Art-Net\0"[..], 4));
        assert_eq!(packet, d.receive());
    }
    // Art-Net has no end.
    assert!(output.stop().is_empty());
    c.silent();
    d.silent();
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn a_new_second_address_ends_the_stream_only_there() {
    let (a, b) = pair();
    let new = Receiver::new(SECOND);
    let mut output = sending(two_cards(FIRST, SECOND), &[1], &both_ways(&a, &b));
    output.send(1, &[1; 512]).unwrap();
    assert_eq!(a.receive(), b.receive());
    output.set(&[1], &both_ways(&a, &new)).unwrap();
    for sequence in 1..=3 {
        assert_eq!(told(&b.receive()), (1, sequence, true));
    }
    output.send(1, &[2; 512]).unwrap();
    let packet = a.receive();
    assert_eq!(told(&packet), (1, 4, false));
    assert_eq!(packet, new.receive());
    a.silent();
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn what_is_held_back_goes_by_neither_card() {
    let (a, b) = pair();
    let mut config = two_cards(FIRST, SECOND);
    config.sacn_only = true;
    let mut routes = both_ways(&a, &b);
    let mut art = Route::artnet(a.at);
    art.second = Some(b.at);
    routes.all.push(art);
    let mut output = Output::new(config).unwrap();
    output.set(&[1], &routes).unwrap();
    assert!(matches!(output.send(1, &[0; 512]), Err(Error::NotEnabled)));
    a.silent();
    b.silent();
    assert_eq!(output.targets(1).len(), 1);
    // Also a backup that takes over sends the same on both.
    output.enable();
    output.lead(101, &routes).unwrap();
    output.send(1, &[0; 512]).unwrap();
    for rx in [&a, &b] {
        let mut got = [rx.receive(), rx.receive()];
        got.sort_by_key(Vec::len);
        assert_eq!((got[0].len(), got[1][108]), (530, 101));
    }
}

/// An older Lumora refuses a show with a second address, as it does not know it.
#[test]
fn routes_without_a_second_address_are_written_as_before() {
    let routes = Routes::default();
    let text = serde_json::to_string(&routes).unwrap();
    assert!(!text.contains("second"), "{text}");
    assert_eq!(serde_json::from_str::<Routes>(&text).unwrap(), routes);
    let (a, b) = pair();
    let routes = both_ways(&a, &b);
    let text = serde_json::to_string(&routes).unwrap();
    assert_eq!(serde_json::from_str::<Routes>(&text).unwrap(), routes);
    let multicast = Route {
        second: Some(b.at),
        ..Route::sacn(None)
    };
    assert!(multicast.target(1).is_err());
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn a_card_that_is_off_is_on_again_when_the_other_one_fails() {
    let (a, b) = (Receiver::new(FIRST), Receiver::new(SECOND));
    let mut config = two_cards(FIRST, SECOND);
    config.destination = Destination::Unicast(a.at);
    config.second = config.second.map(|s| Second {
        to: Some(b.at),
        ..s
    });
    let mut output = Output::new(config).unwrap();
    output.enable();
    output.switch(0, false).unwrap();
    assert!(output.switch(1, false).is_err());
    output.send(1, &[1; 512]).unwrap();
    assert_eq!(told(&b.receive()), (1, 0, false));
    a.silent();

    output.pull(1, true);
    let start = Instant::now();
    while output.networks()[0].off {
        assert!(start.elapsed() < Duration::from_secs(30), "still off");
        output.send(1, &[2; 512]).unwrap();
        output.watch();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(output
        .restored()
        .unwrap()
        .starts_with("NETWORK 1 IS ON AGAIN"));
    assert_eq!(output.networks()[1].failures, 1);
    output.send(1, &[3; 512]).unwrap();
    assert!(!told(&a.receive()).2);
    // Nor can it be turned off again while the other is gone.
    assert!(output.switch(0, false).is_err());
}

#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
)]
fn a_receiver_that_cannot_be_reached_is_not_a_card_that_fails() {
    // Nothing gets from the loopback to there.
    let away = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 1), 5568);
    let (a, b) = pair();
    let mut routes = both_ways(&a, &b);
    let mut lost = Route::sacn(Some(away));
    lost.second = Some(away);
    routes.all.push(lost);
    let mut output = sending(two_cards(FIRST, SECOND), &[1], &routes);
    let send = |output: &mut Output| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            let _ = output.send(1, &[0; 512]);
            output.watch();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    send(&mut output);
    for card in output.networks() {
        assert!(card.works && card.failures == 0, "{card:?}");
        assert!(card.problem.unwrap().contains("cannot send"));
    }
    output.switch(0, false).unwrap();
    output.switch(0, true).unwrap();

    // A card that gets nothing out does fail.
    let mut only = Route::sacn(Some(a.at));
    only.second = Some(away);
    routes.all = vec![only];
    output.set(&[1], &routes).unwrap();
    send(&mut output);
    let cards = output.networks();
    assert!(cards[0].works && !cards[1].works, "{cards:?}");
    assert!(output.switch(0, false).is_err());
}
