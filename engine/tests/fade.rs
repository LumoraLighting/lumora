//! Fade vectors from `vectors/fade.json` (generated from `lumora/fade.py`).

use std::fs;
use std::path::Path;

use lumora_engine::fade::{fade_value, Curve, Fade};
use serde_json::Value;

fn load() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("vectors")
        .join("fade.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Integer argument; bool, float, string and null are rejected like Python.
fn int(v: &Value) -> Option<i64> {
    v.as_i64()
}

fn curve(v: &Value) -> Option<Curve> {
    v.as_str()?.parse().ok()
}

fn ints(a: &[Value]) -> Option<Vec<i64>> {
    a.iter().map(int).collect()
}

fn run_value(a: &[Value]) -> Option<u16> {
    let n = ints(&a[..6])?;
    fade_value(n[0], n[1], n[2], n[3], n[4], n[5], curve(&a[6])?).ok()
}

fn expect<T: PartialEq + std::fmt::Debug>(
    case: &Value,
    got: Option<T>,
    want: impl Fn(&Value) -> T,
) {
    match (case.get("ok"), got) {
        (Some(w), Some(g)) => assert_eq!(want(w), g, "{case}"),
        (None, None) => assert_eq!(case["error"], true, "{case}"),
        (w, g) => panic!("mismatch for {case}: want {w:?}, got {g:?}"),
    }
}

#[test]
fn values() {
    let v = load();
    for c in v["values"].as_array().unwrap() {
        let got = run_value(c["args"].as_array().unwrap());
        expect(c, got, |w| w.as_u64().unwrap() as u16);
    }
}

fn run_fade(spec: &[Value]) -> Option<Fade> {
    let n = ints(&spec[..6])?;
    Fade::new(n[0], n[1], n[2], n[3], n[4], n[5], curve(&spec[6])?).ok()
}

#[test]
fn fades() {
    let v = load();
    for c in v["fades"].as_array().unwrap() {
        let got = run_fade(c["fade"].as_array().unwrap()).map(|f| {
            c["times"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| f.value_at(t.as_i64().unwrap()))
                .collect::<Vec<_>>()
        });
        expect(c, got, |w| {
            w.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_u64().unwrap() as u16)
                .collect()
        });
    }
}

#[test]
fn retargets() {
    let v = load();
    for c in v["retargets"].as_array().unwrap() {
        let rt = c["retarget"].as_array().unwrap();
        let got = run_fade(c["fade"].as_array().unwrap()).and_then(|f| {
            let n = ints(&rt[..5])?;
            let g = f
                .retarget(n[0], n[1], n[2], n[3], n[4], curve(&rt[5])?)
                .ok()?;
            Some(
                c["times"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| g.value_at(n[0].checked_add(t.as_i64().unwrap()).unwrap()))
                    .collect::<Vec<_>>(),
            )
        });
        expect(c, got, |w| {
            w.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_u64().unwrap() as u16)
                .collect()
        });
    }
}

#[test]
fn extreme_times_do_not_overflow_or_panic() {
    let m = i64::MAX;
    for c in [
        Curve::Linear,
        Curve::EaseIn,
        Curve::EaseOut,
        Curve::EaseInOut,
        Curve::Snap,
    ] {
        for e in [i64::MIN, -1, 0, 1, m / 2, m - 1, m] {
            for (s, t) in [(0, 65535), (65535, 0)] {
                assert!(fade_value(s, t, e, 0, m, m, c).is_ok());
                assert!(fade_value(s, t, e, m, m, m, c).is_ok());
            }
        }
    }
    let f = Fade::new(0, 65535, i64::MIN, 0, 10, 10, Curve::Linear).unwrap();
    assert_eq!(f.value_at(i64::MAX), 65535);
    // Rounds half up: 65535 * (m-1)/m is within half a step of the end.
    assert_eq!(
        fade_value(0, 65535, m - 1, 0, m, m, Curve::Linear).unwrap(),
        65535
    );
    assert_eq!(
        fade_value(0, 65535, m / 2, 0, m, m, Curve::Linear).unwrap(),
        32767
    );
}

#[test]
fn invalid_input_is_an_error() {
    assert!(fade_value(-1, 0, 0, 0, 0, 0, Curve::Linear).is_err());
    assert!(fade_value(0, 65536, 0, 0, 0, 0, Curve::Linear).is_err());
    assert!(fade_value(0, 1, 0, -1, 0, 0, Curve::Linear).is_err());
    assert!("bounce".parse::<Curve>().is_err());
}
