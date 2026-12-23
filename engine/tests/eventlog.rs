//! Event log vectors from `vectors/eventlog.json` (generated from
//! `lumora/eventlog.py`) plus failure-handling tests. Files live in the
//! system temp directory; nothing touches the network.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lumora_engine::eventlog::{Event, EventLog};
use serde_json::{json, Number, Value};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lumora-eventlog-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn log(&self) -> PathBuf {
        self.0.join("log.jsonl")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn vectors() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("vectors")
        .join("eventlog.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn reducer(mut state: Vec<Value>, ev: &Event) -> Vec<Value> {
    state.push(json!([ev.etype, ev.payload]));
    state
}

/// A timestamp argument; anything but a JSON number is invalid (as in Python).
fn ts(v: &Value) -> Option<Number> {
    match v {
        Value::Number(n) => Some(n.clone()),
        _ => None,
    }
}

/// Run one vector op; `None` means the call was rejected.
fn run_op(log: &mut EventLog, op: &Value) -> Option<u64> {
    match op[0].as_str().unwrap() {
        "append" => {
            let etype = op[1].as_str()?;
            log.append(etype, op[2].clone(), ts(&op[3])?).ok()
        }
        "undo" => log.undo(ts(&op[1])?).ok(),
        "redo" => log.redo(ts(&op[1])?).ok(),
        other => panic!("unknown op {other}"),
    }
}

fn active_values(log: &EventLog) -> Value {
    Value::Array(log.active_events().iter().map(Event::to_value).collect())
}

fn check_snapshot(log: &EventLog, path: &Path, want: &Value, what: &Value) {
    if let Some(file) = want.get("file") {
        let got = fs::read_to_string(path).unwrap();
        assert_eq!(file.as_str().unwrap(), got, "{what}");
    }
    assert_eq!(want["len"], json!(log.len()), "{what}");
    // Python keeps a stored `"v":1.0` or `"v":true` as written; Rust
    // normalises it to 1 (the quirk is accepted, not preserved).
    let mut want_active = want["active"].clone();
    for ev in want_active.as_array_mut().unwrap() {
        ev["v"] = json!(1);
    }
    assert_eq!(want_active, active_values(log), "{what}");
    assert_eq!(
        want["state"],
        Value::Array(log.state(reducer, &Vec::new())),
        "{what}"
    );
    assert_eq!(want["can_undo"], json!(log.can_undo()), "{what}");
    assert_eq!(want["can_redo"], json!(log.can_redo()), "{what}");
}

#[test]
fn ops_write_identical_files() {
    let v = vectors();
    for c in v["ops"].as_array().unwrap() {
        let dir = TempDir::new();
        let mut log = EventLog::open(dir.log()).unwrap();
        let got: Vec<Value> = c["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| run_op(&mut log, op).map_or(Value::Null, Value::from))
            .collect();
        assert_eq!(c["results"], Value::Array(got), "{c}");
        if !dir.log().exists() {
            fs::write(dir.log(), b"").unwrap();
        }
        check_snapshot(&log, &dir.log(), c, c);
        // The file Rust wrote opens again with the same state.
        let again = EventLog::open(dir.log()).unwrap();
        check_snapshot(&again, &dir.log(), c, c);
    }
}

#[test]
fn files_from_python_open_and_continue() {
    let v = vectors();
    for c in v["loads"].as_array().unwrap() {
        let dir = TempDir::new();
        fs::write(dir.log(), c["input"].as_str().unwrap()).unwrap();
        match (EventLog::open(dir.log()), c.get("ok")) {
            (Ok(mut log), Some(ok)) => {
                check_snapshot(&log, &dir.log(), ok, c);
                assert_eq!(
                    ok["ignored_tail"],
                    log.ignored_tail().map_or(Value::Null, Value::from),
                    "{c}"
                );
                let then = &ok["then"];
                let next = run_op(&mut log, &v["then"]);
                match then.get("error") {
                    Some(_) => assert!(next.is_none(), "{c}"),
                    None => {
                        assert_eq!(then["seq"], json!(next), "{c}");
                        check_snapshot(&log, &dir.log(), then, c);
                        assert!(log.ignored_tail().is_none());
                    }
                }
            }
            (Err(_), None) => assert_eq!(c["error"], true, "{c}"),
            (got, want) => panic!("mismatch for {c}: want {want:?}, got {got:?}"),
        }
        if c.get("error").is_some() {
            // A corrupt file is left untouched.
            assert_eq!(fs::read_to_string(dir.log()).unwrap(), c["input"]);
        }
    }
}

#[test]
fn incomplete_tail_is_ignored_reported_then_dropped() {
    let dir = TempDir::new();
    let mut log = EventLog::open(dir.log()).unwrap();
    log.append("add", json!("a"), Number::from(0)).unwrap();
    let good = fs::read(dir.log()).unwrap();
    let mut crashed = good.clone();
    crashed.extend_from_slice(b"{\"payload\":\"b\",\"se");
    fs::write(dir.log(), &crashed).unwrap();
    let mut log = EventLog::open(dir.log()).unwrap();
    assert_eq!(log.ignored_tail(), Some("{\"payload\":\"b\",\"se"));
    assert_eq!(fs::read(dir.log()).unwrap(), crashed);
    log.append("add", json!("c"), Number::from(1)).unwrap();
    assert!(log.ignored_tail().is_none());
    let reopened = EventLog::open(dir.log()).unwrap();
    assert!(reopened.ignored_tail().is_none());
    assert_eq!(reopened.len(), 2);
    assert_eq!(
        fs::read(dir.log())
            .unwrap()
            .iter()
            .filter(|b| **b == b'\n')
            .count(),
        2
    );
}

#[test]
fn invalid_utf8_is_an_error_not_a_panic() {
    let dir = TempDir::new();
    fs::write(dir.log(), b"\xff\xfe\n").unwrap();
    assert!(EventLog::open(dir.log()).is_err());
    // An invalid-UTF-8 incomplete tail is only reported.
    fs::write(dir.log(), b"\xff\xfe").unwrap();
    let log = EventLog::open(dir.log()).unwrap();
    assert!(log.ignored_tail().is_some());
}

#[test]
fn unopenable_path_is_an_error() {
    let dir = TempDir::new();
    // A directory is not a log.
    assert!(EventLog::open(&dir.0).is_err());
}

#[test]
fn failed_write_changes_nothing_and_log_recovers() {
    let dir = TempDir::new();
    let mut log = EventLog::open(dir.log()).unwrap();
    log.append("add", json!(1), Number::from(0)).unwrap();
    let good = fs::read(dir.log()).unwrap();
    // Make the append fail: a directory now stands where the file was.
    fs::remove_file(dir.log()).unwrap();
    fs::create_dir(dir.log()).unwrap();
    assert!(log.append("add", json!(2), Number::from(1)).is_err());
    assert!(log.undo(Number::from(2)).is_err());
    assert_eq!(log.len(), 1);
    assert_eq!(log.state(reducer, &Vec::new()), vec![json!(["add", 1])]);
    assert!(log.can_undo() && !log.can_redo());
    // Restore the file; the rejected events never reappear.
    fs::remove_dir(dir.log()).unwrap();
    fs::write(dir.log(), &good).unwrap();
    assert_eq!(log.append("add", json!(3), Number::from(3)).unwrap(), 2);
    let reopened = EventLog::open(dir.log()).unwrap();
    assert_eq!(
        reopened.state(reducer, &Vec::new()),
        vec![json!(["add", 1]), json!(["add", 3])]
    );
}

#[test]
fn leftover_bytes_from_a_failed_write_are_removed() {
    let dir = TempDir::new();
    let mut log = EventLog::open(dir.log()).unwrap();
    log.append("add", json!(1), Number::from(0)).unwrap();
    let good = fs::read(dir.log()).unwrap();
    // Simulate a write that failed and could not be truncated away: the
    // handle is marked dirty by the failed attempt, then junk is left behind.
    fs::remove_file(dir.log()).unwrap();
    fs::create_dir(dir.log()).unwrap();
    assert!(log.append("add", json!(2), Number::from(1)).is_err());
    fs::remove_dir(dir.log()).unwrap();
    let mut junk = good.clone();
    junk.extend_from_slice(b"{\"half\":");
    fs::write(dir.log(), &junk).unwrap();
    log.append("add", json!(3), Number::from(2)).unwrap();
    let reopened = EventLog::open(dir.log()).unwrap();
    assert_eq!(reopened.len(), 2);
    assert!(reopened.ignored_tail().is_none());
}

#[test]
fn rejected_input_leaves_state_unchanged() {
    let dir = TempDir::new();
    let mut log = EventLog::open(dir.log()).unwrap();
    assert!(log.undo(Number::from(0)).is_err());
    assert!(log.redo(Number::from(0)).is_err());
    for bad in ["", "undo", "redo"] {
        assert!(log.append(bad, Value::Null, Number::from(0)).is_err());
    }
    assert!(Number::from_f64(f64::NAN).is_none());
    assert!(Number::from_f64(f64::INFINITY).is_none());
    // Payloads nested deeper than the reader accepts are refused up front.
    let mut deep = Value::Null;
    for _ in 0..1000 {
        deep = Value::Array(vec![deep]);
    }
    assert!(log.append("add", deep.clone(), Number::from(0)).is_err());
    assert_eq!(log.len(), 0);
    assert!(!dir.log().exists() || fs::read(dir.log()).unwrap().is_empty());
}

#[test]
fn floats_survive_reopening_exactly() {
    let path = std::env::temp_dir().join(format!("lumora-floats-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut floats = Vec::new();
    while floats.len() < 5000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        floats.extend(Some(f64::from_bits(x)).filter(|f| f.is_finite()));
    }
    let payload = serde_json::json!(floats);
    let mut log = EventLog::open(&path).unwrap();
    log.append("add", payload, 0.into()).unwrap();
    let events = EventLog::open(&path).unwrap().active_events();
    std::fs::remove_file(&path).unwrap();
    for (i, f) in floats.iter().enumerate() {
        let got = events[0].payload[i].as_f64().unwrap();
        assert_eq!(got.to_bits(), f.to_bits(), "{f:e}");
    }
}

#[test]
fn accepted_nesting_can_always_be_reopened() {
    let path = std::env::temp_dir().join(format!("lumora-depth-{}", std::process::id()));
    let mut accepted = 0;
    for depth in 120..132 {
        for leaf in [serde_json::json!(null), serde_json::json!([])] {
            let _ = std::fs::remove_file(&path);
            let mut payload = leaf;
            for _ in 0..depth {
                payload = serde_json::json!([payload]);
            }
            let mut log = EventLog::open(&path).unwrap();
            let written = log.append("add", payload, 0.into()).is_ok();
            assert_eq!(EventLog::open(&path).unwrap().len(), usize::from(written));
            accepted += usize::from(written);
        }
    }
    let _ = std::fs::remove_file(&path);
    // 126 arrays inside the event object is the deepest readable payload.
    assert_eq!(accepted, 7 + 6);
}
