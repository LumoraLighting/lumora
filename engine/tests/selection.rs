//! Runs the shared selection vectors in `vectors/selection.json`, generated
//! by `tools/vectors_selection.py` from `lumora/selection.py`.

use std::fs;
use std::path::Path;

use lumora_engine::selection::{Error, NamedGroups, Selection, MAX_GROUPS};
use serde_json::{json, Value};

fn load() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("vectors")
        .join("selection.json");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// Compare a Rust result with the vector's `ok` value or `error` flag.
fn check(case: &Value, got: Result<Value, Error>) {
    match (case.get("ok"), got) {
        (Some(want), Ok(got)) => assert_eq!(want, &got, "{case}"),
        (None, Err(_)) => assert_eq!(case["error"], true, "{case}"),
        (want, got) => panic!("mismatch for {case}: want {want:?}, got {got:?}"),
    }
}

// Non-string / non-integer vector arguments must be rejected, like Python.
fn strings(v: &Value) -> Result<Vec<&str>, Error> {
    v.as_array()
        .ok_or(Error::EmptyId)?
        .iter()
        .map(|i| i.as_str().ok_or(Error::EmptyId))
        .collect()
}

fn int(v: &Value) -> Result<i64, Error> {
    v.as_i64().ok_or(Error::InvalidInt("argument", 0))
}

#[test]
fn derived_selections() {
    let v = load();
    for c in v["selection"].as_array().unwrap() {
        let sel = Selection::new(strings(&c["ids"]).unwrap()).unwrap();
        let args = c["args"].as_array().unwrap();
        let got = match c["call"].as_str().unwrap() {
            "reverse" => Ok(json!(sel.reverse().ids())),
            "every_nth" => int(&args[0])
                .and_then(|n| Ok((n, int(&args[1])?)))
                .and_then(|(n, o)| sel.every_nth(n, o))
                .map(|s| json!(s.ids())),
            "blocks" => int(&args[0]).and_then(|n| sel.blocks(n)).map(|b| json!(b)),
            "groups" => int(&args[0]).and_then(|n| sel.groups(n)).map(|g| json!(g)),
            "wings" => {
                let (l, c, r) = sel.wings();
                Ok(json!([l, c, r]))
            }
            other => panic!("unknown call {other}"),
        };
        check(c, got);
    }
}

#[test]
fn construct() {
    let v = load();
    for c in v["construct"].as_array().unwrap() {
        let got = strings(&c["ids"])
            .and_then(Selection::new)
            .map(|s| json!(s.ids()));
        check(c, got);
    }
}

#[test]
fn add_remove_scenarios() {
    let v = load();
    for c in v["ops"].as_array().unwrap() {
        let mut sel = Selection::default();
        let mut failed = Vec::new();
        for (i, op) in c["ops"].as_array().unwrap().iter().enumerate() {
            let before = sel.clone();
            let result = match (op[0].as_str().unwrap(), op[1].as_str()) {
                (_, None) => Err(Error::EmptyId),
                ("add", Some(id)) => sel.add(id),
                ("remove", Some(id)) => sel.remove(id),
                (other, _) => panic!("unknown op {other}"),
            };
            if result.is_err() {
                failed.push(i);
                assert_eq!(sel, before, "failed op changed state: {op}");
            }
        }
        assert_eq!(json!(failed), c["failed"], "{c}");
        assert_eq!(json!(sel.ids()), c["ids"], "{c}");
        assert_eq!(json!(sel.len()), c["len"], "{c}");
    }
}

#[test]
fn group_scenarios() {
    let v = load();
    for c in v["group_ops"].as_array().unwrap() {
        let mut groups = NamedGroups::new();
        let (mut failed, mut gets) = (Vec::new(), Vec::new());
        for (i, op) in c["ops"].as_array().unwrap().iter().enumerate() {
            let before = groups.clone();
            let name = op[1].as_str().ok_or(Error::EmptyName);
            let result = match op[0].as_str().unwrap() {
                "set" => name.and_then(|n| strings(&op[2]).and_then(|ids| groups.set(n, ids))),
                "get" => name.and_then(|n| {
                    groups.get(n).map(|ids| {
                        gets.push(json!([i, ids]));
                    })
                }),
                "remove" => name.and_then(|n| groups.remove(n)),
                other => panic!("unknown op {other}"),
            };
            if result.is_err() {
                failed.push(i);
                assert_eq!(groups, before, "failed op changed state: {op}");
            }
        }
        assert_eq!(json!(failed), c["failed"], "{c}");
        assert_eq!(Value::Array(gets), c["gets"], "{c}");
        assert_eq!(json!(groups.names()), c["names"], "{c}");
        assert_eq!(json!(groups.dumps()), c["dumps"], "{c}");
    }
}

#[test]
fn group_loads() {
    let v = load();
    for c in v["group_loads"].as_array().unwrap() {
        let got = NamedGroups::loads(c["input"].as_str().unwrap()).map(|g| json!(g.dumps()));
        check(c, got);
        if let Some(ok) = c.get("ok") {
            let text = ok.as_str().unwrap();
            assert_eq!(NamedGroups::loads(text).unwrap().dumps(), text);
        }
    }
}

#[test]
fn extreme_input_returns_errors() {
    let sel = Selection::new(["a", "b", "c"]).unwrap();
    assert!(sel.every_nth(i64::MAX, 0).unwrap().ids() == ["a"]);
    assert!(sel.every_nth(1, i64::MAX).unwrap().is_empty());
    assert!(sel.every_nth(i64::MIN, 0).is_err());
    assert!(sel.every_nth(1, i64::MIN).is_err());
    assert_eq!(sel.blocks(i64::MAX).unwrap().len(), 1);
    assert!(sel.blocks(i64::MIN).is_err());
    assert_eq!(sel.groups(i64::MAX), Err(Error::TooManyGroups));
    assert_eq!(sel.groups(MAX_GROUPS).unwrap().len(), MAX_GROUPS as usize);
    assert!(sel.groups(0).is_err());
    assert!(NamedGroups::loads(&"[".repeat(100_000)).is_err());
    assert!(NamedGroups::loads(&format!("{{\"a\":{}", "[".repeat(100_000))).is_err());
}
