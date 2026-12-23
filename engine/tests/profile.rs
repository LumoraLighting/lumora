//! Runs `vectors/profile.json`, generated from `lumora/profile.py`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use lumora_engine::patch::Patch;
use lumora_engine::profile::{
    render_frames, Attribute, Error, Frame, Profile, Renderer, Transition, Values, FRAME_SIZE,
};
use serde_json::Value;

fn load() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("vectors")
        .join("profile.json");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn check<T: PartialEq + std::fmt::Debug>(
    case: &Value,
    got: Result<T, String>,
    want: impl Fn(&Value) -> T,
) {
    match (case.get("ok"), got) {
        (Some(w), Ok(g)) => assert_eq!(want(w), g, "{case}"),
        (None, Err(_)) => assert_eq!(case["error"], true, "{case}"),
        (w, g) => panic!("mismatch for {case}: want {w:?}, got {g:?}"),
    }
}

fn string(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}

#[test]
fn loads() {
    let v = load();
    for c in v["loads"].as_array().unwrap() {
        let got = Profile::loads(c["input"].as_str().unwrap())
            .map(|p| p.dumps())
            .map_err(|e| e.to_string());
        check(c, got, string);
    }
}

#[test]
fn roundtrip_is_stable() {
    let v = load();
    for c in v["loads"].as_array().unwrap() {
        if let Some(ok) = c.get("ok") {
            let text = ok.as_str().unwrap();
            assert_eq!(Profile::loads(text).unwrap().dumps(), text);
        }
    }
}

#[test]
fn constructor() {
    let v = load();
    for c in v["new"].as_array().unwrap() {
        let got = (|| {
            // Non-integer vector arguments (bool, float, negative) must be rejected.
            let channels = c["channels"].as_u64().ok_or("channels")?;
            let mut rows = Vec::new();
            for r in c["rows"].as_array().unwrap() {
                let fine = match &r[2] {
                    Value::Null => None,
                    f => Some(f.as_u64().ok_or("fine")?),
                };
                rows.push(Attribute {
                    name: string(&r[0]),
                    coarse: r[1].as_u64().ok_or("coarse")?,
                    fine,
                    default: r[3].as_u64().ok_or("default")?,
                    transition: match r.get(4) {
                        None => Transition::Fade,
                        Some(t) => t
                            .as_str()
                            .unwrap()
                            .parse()
                            .map_err(|e: Error| e.to_string())?,
                    },
                });
            }
            Profile::new("Acme", "Synth", "Mode A", channels, &rows)
                .map(|p| p.dumps())
                .map_err(|e| e.to_string())
        })()
        .map_err(|e: String| e);
        let got = got.map_err(|e| e.to_string());
        check(c, got, string);
    }
}

fn hex(frame: &Frame) -> String {
    frame.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn render() {
    let v = load();
    for c in v["render"].as_array().unwrap() {
        let got = (|| {
            let mut patch = Patch::new();
            for a in c["patch"].as_array().unwrap() {
                patch
                    .add_part(
                        a[0].as_str().unwrap(),
                        a.get(4).map_or(1, |part| part.as_u64().unwrap()),
                        a[1].as_u64().unwrap(),
                        a[2].as_u64().unwrap(),
                        a[3].as_u64().unwrap(),
                    )
                    .map_err(|e| e.to_string())?;
            }
            let mut profiles = BTreeMap::new();
            for (f, t) in c["profiles"].as_object().unwrap() {
                let p = Profile::loads(t.as_str().unwrap()).map_err(|e| e.to_string())?;
                profiles.insert(f.clone(), p);
            }
            let mut values = Values::new();
            for r in c["values"].as_array().unwrap() {
                let n = r[2].as_u64().ok_or("value is not a non-negative integer")?;
                values
                    .entry(string(&r[0]))
                    .or_default()
                    .insert(string(&r[1]), n);
            }
            let frames = render_frames(&patch, &profiles, &values).map_err(|e| e.to_string())?;
            Ok(frames
                .iter()
                .map(|(u, f)| (u.to_string(), hex(f)))
                .collect::<BTreeMap<_, _>>())
        })();
        check(c, got, |w| {
            w.as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), string(v)))
                .collect()
        });
    }
}

fn setup() -> (Patch, BTreeMap<String, Profile>) {
    let rows = [
        ("dim", 1, Some(5), 0),
        ("pan", 2, Some(4), 0x8000),
        ("shutter", 3, None, 0x1200),
    ]
    .map(|(n, c, f, d)| Attribute {
        name: n.to_string(),
        coarse: c,
        fine: f,
        default: d,
        transition: Transition::Fade,
    });
    let p = Profile::new("Acme", "Synth", "Mode A", 6, &rows).unwrap();
    let mut patch = Patch::new();
    patch.add("f1", 1, 10, 6).unwrap();
    patch.add("f2", 2, 1, 6).unwrap();
    let profiles = BTreeMap::from([("f1".to_string(), p.clone()), ("f2".to_string(), p)]);
    (patch, profiles)
}

fn vals(rows: &[(&str, &str, u64)]) -> Values {
    let mut v = Values::new();
    for &(f, a, n) in rows {
        v.entry(f.to_string()).or_default().insert(a.to_string(), n);
    }
    v
}

#[test]
fn render_into_reuses_buffers_and_is_atomic() {
    let (patch, profiles) = setup();
    let r = Renderer::new(&patch, &profiles).unwrap();
    assert_eq!(r.universes(), &[1, 2]);
    let mut frames = [[0xEE; FRAME_SIZE]; 2];
    r.render_into(&vals(&[("f1", "dim", 0xABCD)]), &mut frames)
        .unwrap();
    assert_eq!(&frames[0][9..15], &[0xAB, 0x80, 0x12, 0, 0xCD, 0][..]);
    assert_eq!(frames[0][0], 0);
    // Second render fully overwrites stale data.
    r.render_into(&Values::new(), &mut frames).unwrap();
    assert_eq!(&frames[0][9..15], &[0, 0x80, 0x12, 0, 0, 0][..]);
    // A rejected render leaves buffers untouched.
    let before = frames;
    for bad in [
        vals(&[("f1", "dim", 1), ("f1", "dim2", 1)]),
        vals(&[("f1", "dim", 65536)]),
        vals(&[("f1", "dim", u64::MAX)]),
        vals(&[("nope", "dim", 1)]),
    ] {
        assert!(r.render_into(&bad, &mut frames).is_err());
        assert_eq!(frames, before);
    }
    let mut short = [[0; FRAME_SIZE]; 1];
    assert_eq!(
        r.render_into(&Values::new(), &mut short),
        Err(Error::BufferSize)
    );
}

#[test]
fn extreme_input_returns_errors() {
    assert!(Profile::new("a", "b", "c", u64::MAX, &[]).is_err());
    let row = Attribute {
        name: "x".into(),
        coarse: u64::MAX,
        fine: Some(u64::MAX),
        default: u64::MAX,
        transition: Transition::Fade,
    };
    assert!(Profile::new("a", "b", "c", 4, &[row]).is_err());
    assert!(Profile::loads(&"[".repeat(100_000)).is_err());
    assert!(Profile::loads(
        "{\"manufacturer\":\"a\",\"model\":\"b\",\"mode\":\"c\",\"channels\":99999999999999999999,\"attributes\":[]}"
    )
    .is_err());
}
