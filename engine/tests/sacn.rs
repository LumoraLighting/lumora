//! sACN encoder against `vectors/sacn.json` (from `tools/vectors_sacn.py`).

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::time::Duration;

use lumora_engine::output::{Config, Output};
use lumora_engine::route::{Route, Routes};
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
