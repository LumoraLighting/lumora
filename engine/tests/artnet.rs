//! Art-Net encoder against `vectors/artnet.json` (from `tools/vectors_artnet.py`).

use std::fs;
use std::path::Path;

use lumora_engine::artnet::{
    encode_artdmx, encode_artdmx_into, universe_to_port_address, PACKET_LENGTH,
};
use serde_json::Value;

fn load() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vectors/artnet.json");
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

#[test]
fn packets_match_python() {
    let v = load();
    for case in v["packets"].as_array().unwrap() {
        let c = &case["input"];
        let data = hex(v["data"][c["data"].as_str().unwrap()].as_str().unwrap());
        let ints = (
            c["port"].as_i64(),
            c["sequence"].as_i64(),
            c["physical"].as_i64(),
        );
        let (got, got_into) = match ints {
            (Some(p), Some(s), Some(ph)) => {
                let mut buf = [0u8; PACKET_LENGTH];
                let into = encode_artdmx_into(&mut buf, &data, p, s, ph).map(|_| buf.to_vec());
                (encode_artdmx(&data, p, s, ph), into)
            }
            _ => continue_as_error(case),
        };
        assert_eq!(got, got_into, "{case}");
        match case.get("ok") {
            Some(want) => assert_eq!(to_hex(&got.unwrap()), want.as_str().unwrap(), "{case}"),
            None => assert!(got.is_err(), "{case}"),
        }
    }
}

/// Non-integer inputs cannot be expressed in Rust; Python must reject them.
fn continue_as_error(
    case: &Value,
) -> (
    Result<Vec<u8>, lumora_engine::artnet::Error>,
    Result<Vec<u8>, lumora_engine::artnet::Error>,
) {
    assert!(case.get("ok").is_none(), "{case}");
    (
        Err(lumora_engine::artnet::Error::PortAddress),
        Err(lumora_engine::artnet::Error::PortAddress),
    )
}

#[test]
fn ports_match_python() {
    for case in load()["ports"].as_array().unwrap() {
        let got = match (case["universe"].as_i64(), case["offset"].as_i64()) {
            (Some(u), Some(o)) => universe_to_port_address(u, o).ok(),
            _ => None,
        };
        match case.get("ok") {
            Some(want) => assert_eq!(got.map(u64::from), want.as_u64(), "{case}"),
            None => assert!(got.is_none(), "{case}"),
        }
    }
}

#[test]
fn bad_buffer_and_untouched_on_error() {
    let data = [0u8; 512];
    for len in [0, 529, 531] {
        let mut buf = vec![0xAAu8; len];
        assert!(encode_artdmx_into(&mut buf, &data, 0, 0, 0).is_err());
        assert!(buf.iter().all(|b| *b == 0xAA));
    }
    let mut buf = [0xAAu8; PACKET_LENGTH];
    assert!(encode_artdmx_into(&mut buf, &data, 0x8000, 0, 0).is_err());
    assert!(buf.iter().all(|b| *b == 0xAA));
}

#[test]
fn extreme_values_return_errors() {
    let data = [0u8; 512];
    for x in [i64::MIN, i64::MAX] {
        assert!(encode_artdmx(&data, x, 0, 0).is_err());
        assert!(encode_artdmx(&data, 0, x, 0).is_err());
        assert!(encode_artdmx(&data, 0, 0, x).is_err());
        assert!(universe_to_port_address(x, 1).is_err());
        assert!(universe_to_port_address(1, x).is_err());
    }
    assert!(universe_to_port_address(i64::MIN, 1).is_err());
}
