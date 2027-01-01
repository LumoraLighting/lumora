//! The control page: its state, undo of drags, and the server. Loopback only,
//! and nothing is sent to lights.

use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdout, Command, Stdio};

use lumora_desk::apps::Right;
use lumora_desk::canvas::Page;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Users};
use lumora_desk::web::{serve, Call};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Units};
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn empty() -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, "[]", 2 * S).unwrap()
}

fn run(r: &mut Runner, t: i64, lines: &[&str]) {
    for line in lines {
        let result = r.command(line, t);
        assert!(
            matches!(result, Ok(Reply::Text(_))),
            "{line}: {:?}",
            result.err()
        );
    }
}

fn attribute(view: &Value, name: &str) -> Value {
    let all = view["attributes"].as_array().unwrap();
    all.iter().find(|a| a["name"] == name).unwrap().clone()
}

#[test]
fn view_shows_what_is_sent() {
    let mut r = empty();
    let v = r.view(0).unwrap();
    assert_eq!(v["units"].as_array().unwrap().len(), 24);
    assert_eq!(v["units"][0]["levels"]["pan"], 32768);
    assert_eq!(v["active"], false);
    assert_eq!(v["saved"], true);
    assert_eq!(v["sending"], false);

    run(
        &mut r,
        0,
        &["f 2 1", "dimmer 0 thru 100", "group pair", "store 1"],
    );
    run(&mut r, 0, &["time 1 2 4 0", "follow 1 9"]);
    let v = r.view(0).unwrap();
    assert_eq!(v["selection"], json!([2, 1]));
    assert_eq!(
        v["groups"],
        json!([{"id": "group-1", "number": 1, "name": "pair", "colour": null, "note": "", "tags": [], "units": [2, 1]}])
    );
    let dimmer = attribute(&v, "dimmer");
    assert_eq!(
        (&dimmer["value"], &dimmer["mixed"]),
        (&json!(0), &json!(true))
    );
    assert_eq!(dimmer["programmer"], true);
    assert_eq!(attribute(&v, "colour_wheel_1")["snap"], true);
    assert_eq!(attribute(&v, "cyan")["programmer"], false);
    assert_eq!(v["units"][0]["levels"]["dimmer"], 65535);
    assert_eq!(v["saved"], false);
    let cue = json!({"id": "cue-1", "number": "1", "name": null, "colour": null, "note": "", "tags": [], "presets": [], "current": false, "next": true,
                     "time": [2.0, 4.0, 0.0], "times": {}, "follow": 9.0, "hang": null, "tempo": null,
                     "shifts": {}, "parts": [], "mib": false, "block": false, "assert": false});
    assert_eq!(v["cues"], json!([cue]));

    // During a fade the levels match the frames.
    run(&mut r, 0, &["clear", "g"]);
    r.tick(S).unwrap();
    let v = r.view(S).unwrap();
    let level = v["units"][0]["levels"]["dimmer"].as_u64().unwrap();
    assert_eq!(level >> 8, u64::from(r.frames()[0][52]));
    assert_eq!(
        (&v["fading"], &v["cues"][0]["current"]),
        (&json!(true), &json!(true))
    );
}

fn pages(json: Value) -> Vec<Page> {
    serde_json::from_value(json).unwrap()
}

fn one_page(name: &str) -> Value {
    json!([{
        "id": "a", "name": name,
        "areas": [{"id": "b", "name": "Drums", "colour": 2, "x": -10, "y": 0, "w": 900, "h": 500}],
        "parts": [
            {"type": "go", "x": 10, "y": 20, "w": 300, "h": 100, "list": 2},
            {"type": "from a plugin", "x": 0, "y": 0, "w": 10, "h": 10, "to": "b", "text": "é",
             "own": {"cue": {"list": 1, "id": "cue-1"}, "words": "Blinder"}},
        ],
    }])
}

#[test]
fn pages_belong_to_the_show_but_not_to_its_undo() {
    let mut r = empty();
    let before = r.show();
    assert!(!before.contains("pages"));
    let count = |r: &Runner| r.view(0).unwrap()["pages"]["count"].as_u64().unwrap();
    let first = count(&r);
    let revision = r.revision();
    run(&mut r, 0, &["f 1", "dimmer 50", "group one"]);
    r.set_pages(first, pages(one_page("Show"))).unwrap();
    assert!(r.revision() > revision && !r.is_saved());
    let v = r.view(0).unwrap();
    assert_eq!(v["pages"]["pages"], one_page("Show"));
    // Another screen that did not know about it.
    assert!(r
        .set_pages(first, Vec::new())
        .unwrap_err()
        .contains("another screen"));

    run(&mut r, 0, &["undo", "undo"]);
    assert_eq!(r.view(0).unwrap()["pages"]["pages"], one_page("Show"));
    r.saved();
    assert!(r.is_saved());
    let show = r.show();
    r.set_pages(count(&r), pages(one_page("Other"))).unwrap();
    assert!(!r.is_saved());
    let other = r.show();

    // Opened again, and with changes that were not saved.
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, &show, 2 * S).unwrap();
    assert!(r.is_saved());
    assert_eq!(r.show(), show);
    let old = count(&r);
    r.recover(&other, 0).unwrap();
    assert!(count(&r) > old && !r.is_saved());
    assert_eq!(r.view(0).unwrap()["pages"]["pages"], one_page("Other"));
}

#[test]
fn pages_that_do_not_fit_are_refused() {
    let wrong = |change: &dyn Fn(&mut Value)| {
        let mut p = one_page("Show");
        change(&mut p);
        let show = format!("{{\"cues\":[],\"pages\":{p}}}");
        Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).err()
    };
    assert_eq!(wrong(&|_| ()), None);
    let far = wrong(&|p| p[0]["parts"][0]["x"] = json!(100_001)).unwrap();
    assert!(far.contains("too far away"), "{far}");
    assert!(wrong(&|p| p[0]["parts"][0]["w"] = json!(0)).is_some());
    assert!(wrong(&|p| p[0]["name"] = json!(" ")).is_some());
    assert!(wrong(&|p| p[0]["areas"][0]["id"] = json!("a")).is_some());
    let long = json!({"words": "x".repeat(2_000)});
    assert!(wrong(&|p| p[0]["parts"][0]["own"] = long.clone()).is_some());
    // From a newer version. Dropping it would lose it at the next save.
    assert!(wrong(&|p| p[0]["parts"][0]["new"] = json!(1)).is_some());
}

#[test]
fn each_list_has_its_cues() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 50",
            "store 1",
            "list 2 Hits",
            "store 7",
            "g 2",
        ],
    );
    let v = r.view(0).unwrap();
    assert_eq!(v["lists"][0]["cues"][0]["number"], "1");
    assert_eq!(v["lists"][0]["cues"][0]["next"], true);
    // Those of the list that is worked with are in `cues`.
    assert_eq!(v["lists"][1]["cues"], Value::Null);
    assert_eq!(
        (&v["cues"][0]["number"], &v["cues"][0]["current"]),
        (&json!("7"), &json!(true))
    );
}

#[test]
fn one_drag_is_one_undo_step() {
    let mut r = empty();
    let drag = |r: &mut Runner, gesture, line: &str| {
        r.command_in(gesture, line, 0).unwrap();
    };
    let dimmer = |r: &Runner| attribute(&r.view(0).unwrap(), "dimmer")["value"].clone();
    run(&mut r, 0, &["f 1", "dimmer 100"]);
    for line in ["dimmer 80", "pan 10", "dimmer 60", "dimmer 40"] {
        drag(&mut r, Some(1), line);
    }
    drag(&mut r, Some(2), "dimmer 0");
    run(&mut r, 0, &["undo"]);
    assert_eq!(dimmer(&r), 26214);
    // The same drag going on after an undo is a new step.
    drag(&mut r, Some(1), "dimmer 20");
    run(&mut r, 0, &["undo"]);
    assert_eq!(dimmer(&r), 26214);
    run(&mut r, 0, &["undo"]);
    assert_eq!(dimmer(&r), 65535);
    run(&mut r, 0, &["redo"]);
    assert_eq!(dimmer(&r), 26214);
    // Edits outside a drag are always separate.
    run(&mut r, 0, &["dimmer 1", "dimmer 2", "undo"]);
    assert_eq!(dimmer(&r), 655);
    run(&mut r, 0, &["f none"]);
    assert!(r.command("dimmer 5", 0).is_err());
    assert!(r.command("group none", 0).is_err());
}

fn ask(port: u16, request: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

fn get(port: u16, path: &str) -> String {
    ask(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    )
}

fn post(port: u16, body: &str) -> String {
    let n = body.len();
    let host = format!("127.0.0.1:{port}");
    ask(
        port,
        &format!("POST /command HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: {n}\r\n\r\n{body}"),
    )
}

#[test]
fn server_answers_its_own_page_only() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    serve(listener, |call| match call {
        Call::State => Ok(json!({"n": 1})),
        Call::Features(target) => Ok(json!({"target":target})),
        Call::FixtureSheet(selected, sources) => Ok(json!([selected, sources])),
        Call::GroupSheet(list) => Ok(json!([list])),
        Call::DesignerSheet(page) => Ok(json!([page])),
        Call::GroupSheetPage(list, page) => Ok(json!([list, page])),
        Call::FixtureSheetPage(selected, sources, page) => Ok(json!([selected, sources, page])),
        Call::TrackMatrix(list, scope, selector, kind, page) => {
            Ok(json!([list, scope, selector, kind, page]))
        }
        Call::Command { lines, gesture } if lines != ["bad"] => Ok(json!([lines, gesture])),
        Call::Pages { known, pages } => Ok(json!([known, pages[0].name])),
        Call::Mvr { file } => Ok(json!(file.len())),
        Call::Variable {
            number,
            level,
            name: None,
            opened: None,
        } => Ok(json!([number, level])),
        Call::Variable {
            number,
            level,
            name,
            opened,
        } => Ok(json!([number, level, name, opened])),
        Call::Sync { at, opened: None } => Ok(json!([
            at.source.to_string(),
            at.tempo,
            at.beat,
            at.within,
            at.ago_us
        ])),
        Call::Sync { opened, .. } => Ok(json!(["opened", opened])),
        _ => Err("no".into()),
    })
    .unwrap();
    for (path, want) in [
        ("/", "<title>Lumora</title>"),
        ("/canvas.js", "text/javascript"),
        ("/music.js", "text/javascript"),
        ("/beats.js", "text/javascript"),
        ("/canvas.css", "text/css"),
        ("/app.js", "404"),
        ("/setup.js", "function drawPatch"),
        ("/canvas", "<title>Lumora</title>"),
        ("/theme.css", "text/css"),
        ("/symbols.js", "text/javascript"),
        ("/sheets.js", "text/javascript"),
        ("/fixtures.js", "text/javascript"),
        ("/sheet/fixtures/selected/sources", "[true,true]"),
        ("/sheet/fixtures/all/values", "[false,false]"),
        ("/sheet/features", r#"{"target":null}"#),
        ("/sheet/features/1/2.5", r#"{"target":[1,"2.5"]}"#),
        ("/sheet/features/1", "404"),
        ("/sheet/features/1/2/3", "404"),
        ("/sheet/features/1/", "404"),
        ("/sheet/fixtures/invalid/values", "404"),
        ("/sheet/groups/2", "[2]"),
        ("/sheet/groups/2/1", "[2,1]"),
        ("/sheet/fixtures/all/sources/2", "[false,true,2]"),
        (
            "/sheet/track/1/selected/family-colour/both/2",
            "[1,\"selected\",\"family-colour\",\"both\",2]",
        ),
        ("/state", "{\"n\":1}"),
        ("/nothing", "404"),
        ("/../Cargo.toml", "404"),
    ] {
        assert!(get(port, path).contains(want), "{path}");
    }
    assert!(get(port, "/").contains("frame-ancestors 'none'"));
    let reply = post(port, r#"{"lines":["f 1","é"],"gesture":7}"#);
    assert!(reply.ends_with("\r\n\r\n[[\"f 1\",\"é\"],7]"), "{reply}");
    assert!(post(port, r#"{"lines":["bad"]}"#).ends_with("{\"error\":\"no\"}"));
    for bad in [
        "",
        "[]",
        "{",
        r#"{"lines":[1]}"#,
        r#"{"lines":["a\nb"]}"#,
        r#"{"lines":[],"gesture":-1}"#,
    ] {
        assert!(post(port, bad).starts_with("HTTP/1.1 400"), "{bad}");
    }

    let host = format!("127.0.0.1:{port}");
    let to_pages = |origin: &str, body: &str| {
        let n = body.len();
        ask(
            port,
            &format!("POST /pages HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{origin}\r\nContent-Length: {n}\r\n\r\n{body}"),
        )
    };
    let body = json!({"known": 5, "pages": one_page("Show")}).to_string();
    assert!(to_pages(&host, &body).ends_with("[5,\"Show\"]"));
    assert!(to_pages("example.com", &body).contains(" 403 "));
    assert!(to_pages(&host, r#"{"known":5,"pages":[1]}"#).contains(" 400 "));

    // The level of a variable, only from the own page.
    let to_variable = |origin: &str, body: &str| {
        let n = body.len();
        ask(
            port,
            &format!("POST /variable HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{origin}\r\nContent-Length: {n}\r\n\r\n{body}"),
        )
    };
    let level = r#"{"variable":3,"level":100}"#;
    assert!(to_variable(&host, level).ends_with("[3,65535]"));
    let of = r#"{"variable":3,"level":100,"name":"size","opened":7}"#;
    assert!(to_variable(&host, of).ends_with(r#"[3,65535,"size",7]"#));
    assert!(to_variable("example.com", level).contains(" 403 "));
    for bad in [
        "{}",
        r#"{"variable":3,"level":101}"#,
        r#"{"variable":3,"level":-1}"#,
        r#"{"variable":"3","level":1}"#,
    ] {
        assert!(to_variable(&host, bad).contains(" 400 "), "{bad}");
    }

    // Where a tempo source is, only from the own page.
    let to_sync = |origin: &str, body: &str| {
        let n = body.len();
        ask(
            port,
            &format!("POST /sync HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{origin}\r\nContent-Length: {n}\r\n\r\n{body}"),
        )
    };
    let heard =
        json!({"source": "midi", "tempo": 127.5, "beat": 2.25, "within": 4, "ago_us": 1000000});
    let reply = to_sync(&host, &heard.to_string());
    assert!(
        reply.ends_with(r#"["midi",12750,2.25,4,1000000]"#),
        "{reply}"
    );
    assert!(to_sync("example.com", &heard.to_string()).contains(" 403 "));
    let mut of = heard.clone();
    of["opened"] = json!(7);
    assert!(to_sync(&host, &of.to_string()).ends_with(r#"["opened",7]"#));
    let with = |key: &str, value: Value| {
        let mut body = heard.clone();
        body[key] = value;
        body.to_string()
    };
    let without = |key: &str| {
        let mut body = heard.clone();
        body.as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let mut bad = vec![
        String::new(),
        "{}".into(),
        "{".into(),
        r#"["midi",127.5,2.25,4,0]"#.into(),
        // Too large for a number, so not finite.
        heard.to_string().replace("127.5", "1e999"),
        heard.to_string().replace("2.25", "1e999"),
        heard.to_string().replace("127.5", "NaN"),
    ];
    for (key, value) in [
        ("source", json!("hand")),
        ("source", json!("wind")),
        ("source", json!("Midi")),
        ("source", json!(1)),
        ("tempo", json!(19.99)),
        ("tempo", json!(300.01)),
        ("tempo", json!("120")),
        ("tempo", Value::Null),
        ("beat", json!("1")),
        ("beat", Value::Null),
        ("within", json!(0)),
        ("within", json!(2)),
        ("within", json!(4.0)),
        ("ago_us", json!(-1)),
        ("ago_us", json!(1.5)),
        ("ago_us", json!(1000001)),
        // It is for all that follow the source, not for one.
        ("master", json!(1)),
    ] {
        bad.push(with(key, value));
    }
    bad.extend(["source", "tempo", "beat", "within", "ago_us"].map(without));
    for bad in bad {
        assert!(to_sync(&host, &bad).contains(" 400 "), "{bad}");
    }
    assert!(to_sync(&host, &" ".repeat(20_000)).contains(" 413 "));

    // A file can be much larger than a command, but not without end.
    let to_mvr = |origin: &str, length: usize, body: &str| {
        ask(
            port,
            &format!("POST /mvr HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{origin}\r\nContent-Length: {length}\r\n\r\n{body}"),
        )
    };
    let large = "x".repeat(1_000_000);
    assert!(to_mvr(&host, large.len(), &large).ends_with("\r\n\r\n1000000"));
    assert!(to_mvr("example.com", 1, "x").contains(" 403 "));
    assert!(to_mvr(&host, 128 * 1024 * 1024 + 1, "").contains(" 413 "));

    let own = format!("127.0.0.1:{port}");
    let command = |host: &str, more: &str| {
        ask(
            port,
            &format!("POST /command HTTP/1.1\r\nHost: {host}\r\n{more}\r\n\r\n"),
        )
    };
    for (host, more, want) in [
        // Another site, a page without an origin, and a renamed host.
        (own.as_str(), "Origin: http://example.com", "403"),
        (&own, "Origin: null", "403"),
        (&own, "Content-Length: 0", "403"),
        ("example.com", "Origin: http://example.com", "403"),
        (&own, &format!("Host: {own}\r\nOrigin: http://{own}"), "403"),
        (&own, &format!("Origin: http://{own}"), "411"),
        (
            &own,
            &format!("Origin: http://{own}\r\nContent-Length: 99999"),
            "413",
        ),
        (
            &own,
            &format!("Origin: http://{own}\r\nContent-Length: -1"),
            "411",
        ),
    ] {
        let reply = command(host, more);
        assert!(
            reply.starts_with(&format!("HTTP/1.1 {want}")),
            "{more}: {reply}"
        );
    }
    assert!(ask(port, "GET /state HTTP/1.1\r\nHost: evil.test\r\n\r\n").contains(" 403 "));
    assert!(ask(port, "rubbish\r\n\r\n").contains(" 403 "));

    let public = TcpListener::bind("0.0.0.0:0").unwrap();
    assert!(serve(public, |_| Ok(Value::Null)).is_err());
}

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program with its page, the port of the page, and what the program says,
/// which has to be kept while it runs.
fn program_with_page() -> (Program, u16, Lines<BufReader<ChildStdout>>) {
    let mut program = Program(
        Command::new(env!("CARGO_BIN_EXE_lumora-play"))
            .env(
                "LUMORA_HOME",
                concat!(env!("CARGO_TARGET_TMPDIR"), "/no-plugins"),
            )
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
            .args(["--rig", "rigs/iforte-ltx-24", "--ui", "0"])
            .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(program.0.stdout.take().unwrap()).lines();
    let port = loop {
        let line = lines.next().unwrap().unwrap();
        if let Some(rest) = line.strip_prefix("Control page: http://127.0.0.1:") {
            break rest.trim_end_matches('/').parse().unwrap();
        }
    };
    (program, port, lines)
}

fn state(port: u16) -> Value {
    let reply = get(port, "/state");
    serde_json::from_str(reply.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
fn program_with_page_plays_while_it_is_asked() {
    let (mut program, port, _lines) = program_with_page();
    let state = || state(port);
    assert_eq!(state()["file"], Value::Null);
    let reply = post(port, r#"{"lines":["f 1","dimmer 100","nope","dimmer 0"]}"#);
    assert!(reply.contains("unknown command"), "{reply}");
    // Lines before the failed one were run, those after it were not.
    assert_eq!(state()["units"][0]["levels"]["dimmer"], 65535);
    assert!(post(port, r#"{"lines":["q!"]}"#).contains("quit in the terminal"));
    assert!(post(port, r#"{"lines":["save"]}"#).contains("give a file name"));
    // Commands typed in the terminal show on the page.
    let mut stdin = program.0.stdin.take().unwrap();
    stdin.write_all(b"f 3\nclear\n").unwrap();
    while state()["selection"] != json!([3]) {}
    // The end of input still ends the program, though the page is open.
    drop(stdin);
    assert!(program.0.wait().unwrap().success());
}

/// An MVR file with a fixture for each of these numbers, 6 metres up.
fn mvr(numbers: &[u32]) -> Vec<u8> {
    let fixtures: String = numbers
        .iter()
        .map(|n| {
            format!(
                r#"<Fixture name="Spot {n}"><Matrix>{{1,0,0}}{{0,1,0}}{{0,0,1}}{{0,0,6000}}</Matrix><FixtureID>{n}</FixtureID></Fixture>"#
            )
        })
        .collect();
    let scene = format!(
        r#"<GeneralSceneDescription><Scene><Layers><Layer><ChildList>{fixtures}</ChildList></Layer></Layers></Scene></GeneralSceneDescription>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("GeneralSceneDescription.xml", options)
        .unwrap();
    zip.write_all(scene.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

/// Send a file as the page does, and give the answer.
fn upload(port: u16, path: &str, file: &[u8]) -> Value {
    let host = format!("127.0.0.1:{port}");
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: {}\r\n\r\n",
        file.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(file).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    serde_json::from_str(out.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
fn an_mvr_file_gives_the_units_their_places() {
    let (_program, port, _lines) = program_with_page();
    let patched = state(port)["patch"].clone();
    let error = upload(port, "/mvr", b"no");
    assert!(
        error["error"].as_str().unwrap().contains("not an MVR file"),
        "{error}"
    );
    let got = upload(port, "/mvr", &mvr(&[1, 2, 99]));
    assert_eq!(
        got,
        json!({"reply": "2 units got a place", "notes": ["Not patched: 99"]})
    );
    // What the page is given shows it at once.
    let after = state(port);
    assert_eq!(after["units"][0]["place"]["z"], 6.0);
    assert_eq!(after["units"][2]["place"], Value::Null);
    assert_eq!(after["patch"], patched);
    assert_eq!(after["saved"], false);
    let undone = post(port, r#"{"lines":["undo"]}"#);
    assert!(
        undone.contains("undone: places from an MVR file"),
        "{undone}"
    );
    assert_eq!(state(port)["units"][0]["place"], Value::Null);
}

#[test]
fn pages_get_only_what_has_changed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let looks = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let count = looks.clone();
    let level = std::sync::atomic::AtomicU64::new(0);
    use std::sync::atomic::Ordering::SeqCst;
    serve(listener, move |call| match call {
        Call::State => {
            count.fetch_add(1, SeqCst);
            let units = [json!({"dimmer": 1}), json!({"dimmer": level.load(SeqCst)})];
            Ok(json!({"cue": 1, "master": level.load(SeqCst), "units": units}))
        }
        _ => Ok(json!(level.fetch_add(1, SeqCst))),
    })
    .unwrap();
    let since = |n: u64| -> Value {
        let reply = get(port, &format!("/state?since={n}"));
        serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap()).unwrap()
    };
    let first = since(0);
    assert_eq!(first["whole"]["units"][1]["dimmer"], 0);
    let n = first["count"].as_u64().unwrap();
    assert_eq!(since(n), json!({"count": n, "set": {}, "units": {}}));
    // A command shows at once.
    post(port, r#"{"lines":[]}"#);
    let want = json!({"count": n + 1, "set": {"master": 1}, "units": {"1": {"dimmer": 1}}});
    assert_eq!(since(n), want);
    assert!(since(12)["whole"].is_object());
    // Many pages, but few looks at the show.
    let before = looks.load(SeqCst);
    let start = std::time::Instant::now();
    for _ in 0..40 {
        since(n);
    }
    let most = start.elapsed().as_millis() as u64 / 40 + 1;
    assert!(looks.load(SeqCst) - before <= most);
    assert!(get(port, "/state?since=x").contains(" 400 "));
}

#[test]
fn operator_keyboard_is_served_and_registered() {
    let html = include_str!("../ui/canvas.html");
    assert!(html.contains("keyboard.js"));
    assert!(html.contains("program-keys"));
    assert!(include_str!("../ui/parts.js").contains("make: programKeyboard"));
    assert!(include_str!("../src/web.rs").contains("/keyboard.js"));
}

#[test]
fn palette_pools_and_reference_selection_are_exposed_to_the_desk_ui() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "Fixture 1 Thru 2",
            "Store Group 201",
            "At 40",
            "cyan 25",
            "pan 30",
            "zoom 80",
            "Store Palette Intensity 200.1 as universal",
            "Store Palette Color 200.1",
            "Store Palette Position 200.1",
            "Store Palette Beam 200.1",
            "Palette Beam 200.1 Mode Absolute",
            "clear",
            "Group 201 Reference",
            "Intensity Palette 200.1",
            "Color 200.1",
            "Position 200.1",
            "Beam 200.1",
            "Store Preset 200.1",
        ],
    );
    let v = r.view(0).unwrap();
    let palettes = v["palettes"].as_array().unwrap();
    assert_eq!(palettes.len(), 4);
    for p in palettes {
        assert_eq!(p["number"], "200.1");
        assert_eq!(
            p["type"],
            if p["family"] == "intensity" {
                "universal"
            } else {
                "selective"
            }
        );
        assert_eq!(
            p["apply_mode"],
            if p["family"] == "beam" {
                "absolute"
            } else {
                "reference"
            }
        );
    }
    assert_eq!(v["presets"][0]["number"], "200.1");
    assert_eq!(v["selection"], json!([1, 2]));
    assert_eq!(v["reference_group"], v["groups"][0]["id"]);
    run(&mut r, 0, &["Fixture 1"]);
    assert!(r.view(0).unwrap()["reference_group"].is_null());
}

#[test]
fn palette_pools_play_remapped_cue_with_fixed_fixture() {
    let mut r = empty();
    run(
        &mut r,
        2 * S,
        &[
            "Fixture 1 Thru 4 At 80",
            "Store Group 201",
            "cyan 25",
            "pan 30",
            "zoom 80",
            "Store Palette Intensity 12 as universal",
            "Store Palette Position 12 as selective",
            "Store Palette Color 12 as universal",
            "Store Palette Beam 12 as universal",
            "Palette Beam 12 Mode Absolute",
            "clear",
            "Group 201 Reference",
            "Intensity Palette 12",
            "Color 12",
            "Position 12",
            "Beam 12",
            "Store Preset 200.1",
            "Fixture 8 At 50",
            "Store Cue 1 Fade 3",
            "clear",
            "Fixture 5 Thru 7",
            "pan 40",
            "Store Palette Position 12",
            "clear",
            "Fixture 5 Thru 7",
            "Store Group 201",
            "clear",
            "g",
        ],
    );
    r.tick(6 * S).unwrap();
    let v = r.view(6 * S).unwrap();
    assert_eq!(v["sending"], false);
    assert_eq!(v["groups"][0]["units"], json!([5, 6, 7]));
    assert_eq!(v["cues"][0]["time"], json!([3.0, 3.0, 0.0]));
    assert_eq!(v["units"][0]["levels"]["dimmer"], 0);
    for unit in &v["units"].as_array().unwrap()[4..7] {
        assert_eq!(unit["levels"]["dimmer"], 52428);
        assert_eq!(unit["levels"]["cyan"], 16384);
        assert_eq!(unit["levels"]["pan"], 26214);
        assert_eq!(unit["levels"]["zoom"], 52428);
    }
    assert_eq!(v["units"][7]["levels"]["dimmer"], 32768);
}

#[test]
fn a_designer_is_given_the_tools_of_their_own_assignment() {
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-designer");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("colour/books")).unwrap();
    let book = include_str!("../../gels/examples.json");
    std::fs::write(home.join("colour/books/examples.json"), book).unwrap();
    let (users, _) = Users::open(&home);
    for words in ["add Kim change", "add Dee look", "add Lee look"] {
        users.order(order(words).unwrap().unwrap()).unwrap();
    }
    let mut r = empty();
    assert!(r.follow_colours(Some(&home.join("show.json"))).is_empty());
    r.set_users(users);
    let tell = |r: &mut Runner, user: &str, right, line: &str| {
        r.work_as(user, "192.168.1.20", right, None, &[line.to_string()])
    };
    let given = |r: &mut Runner, user: &str| {
        let view = r.as_user(user, "192.168.1.20", false, |r| r.view(0));
        view.unwrap().unwrap()["delegations"].clone()
    };
    for line in [
        "Fixture 1",
        "cyan 10",
        "Store Cue 2",
        "Store Cue 1",
        "Fixture 1 Thru 2 Color Delegate To Dee Please",
    ] {
        tell(&mut r, "Kim", Right::Change, line).unwrap();
    }
    let dee = given(&mut r, "Dee")[0].clone();
    assert_eq!(dee["tools"], json!(["gel", "color", "effects", "times"]));
    assert_eq!(dee["cues"], json!(["1", "2"]));
    // Fixture 2 has no value in the programmer, so the two are not alike.
    assert_eq!(dee["values"]["cyan"], Value::Null);
    // Others see that there is an assignment, but get no tools for it.
    for other in ["Kim", "Lee"] {
        let it = given(&mut r, other)[0].clone();
        assert_eq!(it["id"], dee["id"], "{other}");
        for field in ["tools", "values", "cues"] {
            assert!(it.get(field).is_none(), "{other}: {field}");
        }
    }
    assert!(r.view(0).unwrap()["delegations"][0].get("tools").is_none());

    let id = dee["id"].as_str().unwrap();
    tell(
        &mut r,
        "Dee",
        Right::Look,
        &format!("delegate set {id} cyan 40"),
    )
    .unwrap();
    assert_eq!(given(&mut r, "Dee")[0]["values"]["cyan"], 26214);
    // The fader of the gels, only for the one who has the assignment.
    let blend = format!("delegate blend {id} 100 Examples EX1");
    assert!(tell(&mut r, "Lee", Right::Look, &blend).is_err());
    tell(&mut r, "Dee", Right::Look, &blend).unwrap();
    for wrong in ["101", "-1", "much"] {
        let line = format!("delegate blend {id} {wrong} Examples EX1");
        let e = tell(&mut r, "Dee", Right::Look, &line).unwrap_err();
        assert!(e.contains("from 0 to 100"), "{e}");
    }

    tell(&mut r, "Dee", Right::Look, &format!("delegate done {id}")).unwrap();
    let dee = given(&mut r, "Dee")[0].clone();
    assert_eq!(dee["status"], "returned");
    assert!(dee.get("tools").is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_fader_of_a_designer_changes_what_is_previewed() {
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-designer-fader");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("colour/books")).unwrap();
    let book = include_str!("../../gels/examples.json");
    std::fs::write(home.join("colour/books/examples.json"), book).unwrap();
    let (users, _) = Users::open(&home);
    for words in ["add Kim change", "add Dee look"] {
        users.order(order(words).unwrap().unwrap()).unwrap();
    }
    // Emitters that mix, as the fader does nothing for flags.
    let profile = include_str!("../../profiles/generic-rgbw.json");
    let rig = Rig {
        units: Units::new(),
        types: [("rgbw".to_string(), Profile::loads(profile).unwrap())]
            .into_iter()
            .collect(),
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    assert!(r.follow_colours(Some(&home.join("show.json"))).is_empty());
    r.set_users(users);
    run(&mut r, 0, &["patch 1 rgbw 1.1"]);
    let tell = |r: &mut Runner, user: &str, right, line: &str| {
        let lines = [line.to_string()];
        r.work_as(user, "192.168.1.20", right, None, &lines)
            .unwrap();
    };
    for line in ["Fixture 1", "Fixture 1 Color Delegate To Dee Please"] {
        tell(&mut r, "Kim", Right::Change, line);
    }
    let given = |r: &mut Runner| {
        let view = r.as_user("Dee", "192.168.1.20", false, |r| r.view(0));
        view.unwrap().unwrap()["delegations"][0].clone()
    };
    let id = given(&mut r)["id"].as_str().unwrap().to_string();
    let mut at = |percent: u8| {
        let line = format!("delegate blend {id} {percent} Examples EX3");
        tell(&mut r, "Dee", Right::Look, &line);
        given(&mut r)["values"].clone()
    };
    let (brightest, best) = (at(0), at(100));
    assert_ne!(brightest, best);
    assert_eq!(at(0), brightest);
    std::fs::remove_dir_all(home).unwrap();
}

fn features(r: &Runner, target: Option<&str>) -> Value {
    r.feature_sheet_job(target.map(|n| (1, n.to_string())), 0)
        .unwrap()()
    .unwrap()
}

#[test]
fn features_report_links_manual_overrides_and_tracked_cues() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 50",
            "Store Palette Intensity 1",
            "clear",
            "f 1",
            "pan 20",
            "tilt 40",
            "Store Preset 2",
            "name preset 2 Singer",
            "clear",
            "f 1",
            "pan 70",
            "Store Preset 3",
            "clear",
            "f 1",
            "Intensity Palette 1",
            "Preset 2",
        ],
    );
    let view = features(&r, None);
    let groups = &view["rows"][0]["features"];
    assert_eq!(groups["dimmer"]["source"]["kind"], "palette");
    assert_eq!(groups["position"]["source"]["number"], "2");
    assert_eq!(groups["position"]["values"]["tilt"]["status"], "hand");
    assert_eq!(groups["dimmer"]["source"]["number"], "1");
    assert!(groups["dimmer"]["source"]["id"].is_string());
    assert!(groups["dimmer"]["source"]["name"].is_string());
    let source = &groups["position"]["source"];
    assert_eq!(source["kind"], "preset");
    assert_eq!(source["name"], "Singer");
    assert!(source["id"].is_string());
    assert_eq!(groups["dimmer"]["values"]["dimmer"]["value"], 32768);
    run(
        &mut r,
        0,
        &[
            "Store Cue 1",
            "clear",
            "f 1",
            "dimmer 25",
            "Store Cue 2",
            "clear",
        ],
    );
    run(&mut r, 0, &["f 1", "dimmer 25", "Store Cue 3", "clear"]);
    let same = features(&r, Some("3"));
    assert!(same["rows"][0]["features"]
        .as_object()
        .unwrap()
        .values()
        .all(|feature| feature["changed"] == false
            && feature["values"]
                .as_object()
                .unwrap()
                .values()
                .all(|value| value["status"] == "unchanged")));
    let cue = features(&r, Some("2"));
    let groups = &cue["rows"][0]["features"];
    assert_eq!(groups["dimmer"]["values"]["dimmer"]["status"], "down");
    assert_eq!(groups["position"]["values"]["pan"]["status"], "unchanged");
    assert_eq!(groups["position"]["source"]["number"], "2");
    run(&mut r, 0, &["f 1", "Preset 2", "pan 50"]);
    let mixed = features(&r, None);
    let pos = &mixed["rows"][0]["features"]["position"];
    assert!(pos["source"].is_null());
    assert_eq!(pos["values"]["pan"]["status"], "hand");
    assert!(pos["values"]["pan"]["source"].is_null());
    assert_eq!(pos["values"]["tilt"]["source"]["number"], "2");
    run(&mut r, 0, &["Preset 3"]);
    let mixed = features(&r, None);
    let pos = &mixed["rows"][0]["features"]["position"];
    assert!(pos["source"].is_null());
    assert_eq!(pos["values"]["pan"]["source"]["number"], "3");
    assert_eq!(pos["values"]["tilt"]["source"]["number"], "2");
}

#[test]
fn features_name_the_fixture_and_say_where_each_value_went() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1 thru 3",
            "group Everyone",
            "f 1 thru 2",
            "group Pair",
            "clear",
            "f 1",
            "dimmer 20",
            "pan 40",
            "Store Cue 1",
            "clear",
            "f 1",
            "dimmer 80",
            "pan 10",
            "cyan 100",
            "Store Cue 2",
            "clear",
            "f 2",
        ],
    );
    let page = features(&r, Some("2"));
    let row = &page["rows"][0];
    assert_eq!(row["number"], "1");
    assert_eq!(row["type"], "unit");
    assert_eq!(row["group"], "Pair"); // The narrowest of its two.
    assert_eq!(row["selected"], false);
    assert_eq!(page["rows"][1]["selected"], true);
    assert_eq!(page["rows"][2]["group"], "Everyone");
    assert!(page["rows"][3]["group"].is_null());
    let groups = &row["features"];
    assert_eq!(groups["dimmer"]["values"]["dimmer"]["status"], "up");
    assert_eq!(groups["position"]["values"]["pan"]["status"], "down");
    assert_eq!(groups["position"]["values"]["tilt"]["status"], "unchanged");
    assert_eq!(groups["position"]["changed"], true);
    assert_eq!(groups["beam"]["changed"], false);
    assert_eq!(groups["colour"]["colour"], json!([0, 255, 255]));
    assert!(groups["dimmer"]["colour"].is_null());
    let has = |family: &str, name: &str| groups[family]["values"].get(name).is_some();
    for name in [
        "zoom",
        "focus",
        "iris",
        "gobo_wheel",
        "prism_1",
        "shutter",
        "blade_1",
        "blade_1_swivel",
        "framing_rotation",
        "effect_wheel_1",
        "effect_wheel_animation",
    ] {
        assert!(has("beam", name), "{name}");
    }
    // What is in none of the four is left out.
    for (family, name) in [
        ("position", "pan_tilt_speed"),
        ("colour", "colour_time"),
        ("beam", "beam_time"),
        ("beam", "special_functions"),
        ("beam", "effects_speed"),
        ("beam", "led_frequency"),
        ("beam", "max_light_intensity"),
    ] {
        assert!(!has(family, name), "{name}");
    }
    // The live sheet has what is on the output, not what a cue holds.
    run(&mut r, 0, &["clear", "f 1", "dimmer 30"]);
    let live = features(&r, None);
    let dimmer = &live["rows"][0]["features"]["dimmer"]["values"]["dimmer"];
    assert_eq!(dimmer["value"], 19661);
}

#[test]
fn features_keep_cell_addresses_and_user_limits() {
    use lumora_desk::users::{order, Users};
    let bar = include_str!("../../profiles/generic-bar-12-rgb.json");
    let cells = Runner::load(
        r#"[{"fixture":"bar","universe":1,"address":1,"channels":36}]"#,
        r#"{"bar":1}"#,
        bar,
        "[]",
        0,
    )
    .unwrap();
    let page = features(&cells, None);
    assert_eq!(page["rows"].as_array().unwrap().len(), 13); // Virtual master and twelve RGB cells.
    assert_eq!(page["rows"][2]["number"], "1.2");
    assert_eq!(
        page["rows"][2]["features"]["colour"]["colour"],
        json!([255, 255, 255])
    );
    let mut cells = cells;
    run(&mut cells, 0, &["f 1.2", "cyan 100", "group One"]);
    let page = features(&cells, None);
    let (first, second) = (&page["rows"][1], &page["rows"][2]);
    assert_eq!(first["selected"], false);
    assert_eq!(second["selected"], true);
    assert_eq!(second["group"], "One");
    assert!(first["group"].is_null());
    let colour = |row: &Value| row["features"]["colour"]["colour"].clone();
    assert_eq!(colour(first), json!([255, 255, 255]));
    assert_eq!(colour(second), json!([0, 255, 255]));
    assert_eq!(
        second["features"]["colour"]["values"]["cyan"]["status"],
        "hand"
    );
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("feature-limits");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let users = Users::open(&home).0;
    users
        .order(order("add Kim change").unwrap().unwrap())
        .unwrap();
    let mut r = empty();
    r.set_users(Users::open(&home).0);
    run(&mut r, 0, &["f 2", "group Front"]);
    for cmd in ["user Kim units Front", "user Kim attributes colour"] {
        let Reply::Users(change) = r.command(cmd, 0).unwrap() else {
            panic!()
        };
        users.order(change).unwrap();
    }
    let job = r
        .as_user("Kim", "local", true, |r| r.feature_sheet_job(None, 0))
        .unwrap()
        .unwrap();
    let page = job().unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert_eq!(page["rows"][0]["number"], "2");
    assert_eq!(page["rows"][0]["features"].as_object().unwrap().len(), 1);
    assert!(page["rows"][0]["features"]["colour"].is_object());
    // A group with a fixture that is left out is not told.
    run(&mut r, 0, &["f 1 thru 2", "group Both"]);
    let job = r
        .as_user("Kim", "local", true, |r| r.feature_sheet_job(None, 0))
        .unwrap()
        .unwrap();
    let groups = job().unwrap()["groups"].clone();
    assert_eq!(groups.as_array().unwrap().len(), 1);
    assert_eq!(groups[0]["name"], "Front");
    // Nor a cue of a list that is not theirs.
    run(
        &mut r,
        0,
        &["f 1", "dimmer 50", "Store Cue 1", "clear", "list 2 Other"],
    );
    let Reply::Users(change) = r.command("user Kim lists 2", 0).unwrap() else {
        panic!()
    };
    users.order(change).unwrap();
    let refused = r
        .as_user("Kim", "local", true, |r| {
            r.feature_sheet_job(Some((1, "1".into())), 0).map(|_| ())
        })
        .unwrap();
    assert_eq!(refused.unwrap_err(), "cue list outside user limits");
}

fn luminance(name: &str) -> f64 {
    let css = include_str!("../ui/theme.css");
    let prefix = format!("--{name}: #");
    let hex = css
        .lines()
        .find_map(|line| line.trim().strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("missing {name}"));
    let channel = |i| {
        let v = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4)
}

/// That `ink` can be read on `paper`, two colours of theme.css.
fn readable(ink: &str, paper: &str) {
    let a = luminance(ink);
    let b = luminance(paper);
    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
    assert!(ratio >= 4.5, "{ink} on {paper}: {ratio}");
}

#[test]
fn canvas_theme_has_readable_text() {
    for ink in ["text", "muted", "held", "up", "down", "unchanged", "next"] {
        for paper in [
            "ground", "well", "panel", "heading", "button", "line", "live", "dark",
        ] {
            readable(ink, paper);
        }
    }
    for (ink, paper) in [
        ("on-go", "go"),
        ("on-held", "held"),
        ("on-next", "next"),
        ("go", "panel"),
    ] {
        readable(ink, paper);
    }
}

const BASE: &str = include_str!("../ui/base.css");
const CANVAS: &str = include_str!("../ui/canvas.css");
/// The pages of parts that plugins have, which get theme.css and base.css.
const PLUGIN_PAGES: [&str; 7] = [
    include_str!("../../plugins/breathe/breath.html"),
    include_str!("../../plugins/cues/buttons.html"),
    include_str!("../../plugins/cues/cue.html"),
    include_str!("../../plugins/cues/now.html"),
    include_str!("../../plugins/pixelmap/map.html"),
    include_str!("../../plugins/pixelmap/nodes.html"),
    include_str!("../../plugins/reference-media/media.html"),
];

/// The style sheet, and that in the plugin pages.
fn styles() -> impl Iterator<Item = &'static str> {
    let pages = PLUGIN_PAGES.iter().map(|page| {
        let (_, rest) = page.split_once("<style>").unwrap();
        rest.split_once("</style>").unwrap().0
    });
    [BASE, CANVAS].into_iter().chain(pages)
}

/// The selector and what it declares, of each rule. Of `@media` the rules inside.
fn rules(css: &str) -> Vec<(String, Vec<(&str, &str)>)> {
    let mut bare = String::new();
    let mut rest = css;
    while let Some((before, comment)) = rest.split_once("/*") {
        bare.push_str(before);
        rest = comment.split_once("*/").unwrap().1;
    }
    bare.push_str(rest);
    let bare: &'static str = bare.leak();
    bare.split('}')
        .filter_map(|block| {
            let (selector, body) = block.rsplit_once('{')?;
            let selector = selector.rsplit('{').next().unwrap().trim();
            let declared = body
                .split(';')
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.trim(), value.trim()))
                .collect();
            Some((selector.to_string(), declared))
        })
        .collect()
}

#[test]
fn canvas_colours_are_put_together_readably() {
    // What is bright, so that the ink of the ground around it cannot be read on it.
    const BRIGHT: [&str; 5] = ["chosen", "next", "go", "held", "text"];
    // These have no words, or keep the ink of `.go`, which is checked below.
    const NO_INK: [&str; 8] = [
        ".corner",
        ".pad i",
        ".speed .light.on",
        ".music .level i",
        ".curve button",
        ".go:active",
        "#dot",
        ".playline",
    ];
    let name = |value: &'static str| {
        let word = value.strip_prefix("var(--")?.split(')').next()?;
        Some(if word == "chosen" { "next" } else { word })
    };
    for css in styles() {
        for (selector, declared) in rules(css) {
            let of = |wanted: &[&str]| {
                let found = declared.iter().rev().find(|(n, _)| wanted.contains(n));
                found.and_then(|(_, value)| name(value))
            };
            let paper = of(&["background", "background-color"]);
            let Some(paper) = paper else { continue };
            match of(&["color"]) {
                Some(ink) => readable(ink, paper),
                None => assert!(
                    !BRIGHT.contains(&paper)
                        || NO_INK.contains(&selector.as_str())
                        || selector.ends_with("-thumb"),
                    "{selector}: words on {paper} without an ink of their own"
                ),
            }
        }
    }
    readable("on-go", "text");
    for (selector, declared) in rules(CANVAS) {
        let off = selector.contains(".off") || selector.contains(".lack");
        let drawn = selector.contains(" i") || selector.contains("input[type=range]");
        assert!(
            !off || drawn || declared.iter().all(|(name, _)| *name != "opacity"),
            "{selector}: words that are off must stay readable"
        );
    }
    // What is inside a selected or hovered row does not keep its own quiet ink,
    // and by hand stays marked on a selected unit.
    for rule in [
        ".find li[aria-selected=true] :is(span, em) { color: inherit; }",
                ":is(.cues .on, .object.on, .choose[aria-pressed=true], .sheet .on, .sheet .reached) :is(span, small, .note, .level) { color: inherit; }",
        ".unit.held[aria-pressed=true] .level { padding: 0 2px; background: var(--held); color: var(--on-held); }",
        ".act:is(.live, .down) small { color: inherit; }",
    ] {
        assert!(CANVAS.contains(rule), "{rule}");
    }
}

#[test]
fn canvas_and_plugin_parts_have_the_look() {
    // Colours that stand for light are not part of the look and stay in the
    // scripts: those of the emitters and the first one of the colour field in
    // parts.js, what is mixed from the values on the output, and the white
    // letters that pixelmap makes into a picture for the lamps.
    for css in styles() {
        for (selector, declared) in rules(css) {
            for (name, value) in declared {
                let words: Vec<&str> = value
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '#' && c != '-')
                    .collect();
                let hex = words.iter().any(|w| {
                    w.strip_prefix('#')
                        .is_some_and(|w| w.chars().all(|c| c.is_ascii_hexdigit()))
                });
                assert!(
                    !hex && !value.contains("rgb(")
                        && !value.contains("hsl(")
                        && !words.contains(&"white")
                        && !words.contains(&"black"),
                    "{selector}: {name}: {value}"
                );
                if name.ends_with("radius") {
                    // A circle is a shape and not a corner.
                    assert!(
                        value == "50%"
                            || value
                                .split_whitespace()
                                .all(|w| w == "0" || w == "2px" || w.starts_with("var(--round")),
                        "{selector}: {name}: {value}"
                    );
                }
            }
        }
    }
    for page in PLUGIN_PAGES {
        for script in [
            "Style=\"#",
            "Style = \"#",
            "\"stroke\",\"#",
            "background=\"#",
        ] {
            assert!(
                page.matches(script).count() == page.matches(&format!("{script}fff\"")).count(),
                "a colour in a script: {script}"
            );
        }
    }
    // Dense is the rows of theme.css and Roomy larger ones. The choice is kept
    // in the browser and told to the plugin parts, and the track sheet counts
    // with the height of a row.
    let canvas = include_str!("../ui/canvas.js");
    for part in [
        "localStorage.getItem(rowKey)",
        "localStorage.setItem(rowKey",
        "querySelectorAll(\"iframe.frame\").forEach(sendRows)",
    ] {
        assert!(canvas.contains(part), "{part}");
    }
    assert!(include_str!("../ui/part.js").contains("dataset.rows = event.data.rows"));
    assert!(include_str!("../ui/track.js").contains("getPropertyValue(\"--press\")"));
}

const THEME: &str = include_str!("../ui/theme.css");

/// What the last rule with just this selector gives for `name`.
fn declared(css: &'static str, selector: &str, name: &str) -> &'static str {
    rules(css)
        .into_iter()
        .filter(|(s, _)| s == selector)
        .flat_map(|(_, declared)| declared)
        .filter(|(n, _)| *n == name)
        .map(|(_, value)| value)
        .next_back()
        .unwrap_or_else(|| panic!("{selector} has no {name}"))
}

#[test]
fn canvas_look_is_as_specified() {
    for (name, value) in [
        ("ground", "#0b0c0e"),
        ("panel", "#16181b"),
        ("heading", "#212429"),
        ("button", "#2f3338"),
        ("line", "#34373d"),
        ("text", "#f1f2f3"),
        ("muted", "#b9bdc4"),
        ("next", "#f2c230"),
        ("chosen", "var(--next)"),
        ("on-next", "#2c1d00"),
        ("go", "#3fae6b"),
        ("held", "#ff8a7f"),
        ("up", "#74b9ff"),
        ("down", "#62d58d"),
        ("unchanged", "#d9a3d4"),
        ("round", "2px"),
        ("round-panel", "var(--round)"),
        ("size", "13px"),
        ("press", "22px"),
        ("heading-height", "24px"),
        (
            "font",
            "\"Avenir Next Condensed\", Bahnschrift, \"Arial Narrow\", \
             \"Liberation Sans Narrow\", system-ui, sans-serif",
        ),
    ] {
        assert_eq!(
            declared(THEME, ":root", &format!("--{name}")),
            value,
            "{name}"
        );
    }
    assert_eq!(
        declared(THEME, ":root[data-rows=\"roomy\"]", "--press"),
        "36px"
    );
    // And that the values are what the page is made with.
    for (css, selector, name, value) in [
        (
            BASE,
            ":root",
            "font",
            "var(--weight) var(--size)/1.2 var(--font)",
        ),
        (BASE, ":root", "font-variant-numeric", "tabular-nums"),
        (BASE, "body", "color", "var(--text)"),
        (
            BASE,
            "button, input, select, textarea",
            "background",
            "var(--button)",
        ),
        (
            BASE,
            "button, input, select, textarea",
            "border",
            "1px solid var(--line)",
        ),
        (
            BASE,
            "button, input, select, textarea",
            "border-radius",
            "var(--round)",
        ),
        (
            BASE,
            "button, input, select, textarea",
            "min-height",
            "var(--press)",
        ),
        (
            BASE,
            "button[aria-pressed=true], button[aria-pressed=true]:disabled",
            "background",
            "var(--chosen)",
        ),
        (
            BASE,
            "button[aria-pressed=true], button[aria-pressed=true]:disabled",
            "color",
            "var(--on-next)",
        ),
        (CANVAS, "body", "background", "var(--ground)"),
        (CANVAS, ".part", "background", "var(--panel)"),
        (CANVAS, ".part", "border-radius", "var(--round-panel)"),
        (CANVAS, ".part > h2", "background", "var(--heading)"),
        (CANVAS, ".part > h2", "height", "var(--heading-height)"),
        (CANVAS, ".part > h2", "line-height", "var(--heading-height)"),
        (CANVAS, ".part > h2", "white-space", "nowrap"),
        (CANVAS, ".sheet .line", "height", "var(--press)"),
        (CANVAS, ".sheet .line", "background", "var(--heading)"),
        (CANVAS, ".go", "background", "var(--go)"),
        (CANVAS, ".fader.held span", "color", "var(--held)"),
        (
            CANVAS,
            ".find li[aria-selected=true]",
            "background",
            "var(--chosen)",
        ),
        (CANVAS, ".find li:hover", "background", "var(--button)"),
        (
            BASE,
            "button.held[aria-pressed=true]:not(.unit)",
            "background",
            "var(--held)",
        ),
        (
            BASE,
            "button[aria-pressed=true]:disabled",
            "outline",
            "1px dashed var(--on-next)",
        ),
        (
            CANVAS,
            ".bar [aria-pressed=true]",
            "background",
            "var(--chosen)",
        ),
        (
            CANVAS,
            ".plan-unit[aria-pressed=true] b",
            "background",
            "var(--chosen)",
        ),
        (
            CANVAS,
            ".unit[aria-pressed=true] .label",
            "background",
            "var(--chosen)",
        ),
        (CANVAS, ".cues button", "background", "var(--heading)"),
        (CANVAS, ".find li", "background", "var(--heading)"),
        (CANVAS, ".sheet .cue", "background", "var(--heading)"),
        (
            CANVAS,
            ".fixture-sheet-grid td",
            "background",
            "var(--heading)",
        ),
        (
            CANVAS,
            ".setlist-songs button",
            "background",
            "var(--heading)",
        ),
        (CANVAS, ".calendar-pick", "background", "var(--heading)"),
        (
            CANVAS,
            ".editor .chart .picked",
            "background",
            "var(--chosen)",
        ),
        (CANVAS, ".editor .chart .picked", "color", "var(--on-next)"),
    ] {
        assert_eq!(declared(css, selector, name), value, "{selector}: {name}");
    }
}

/// Rows are 19 to 24 px. These have two lines and may be higher, as may the
/// rows of the timecode tracks, which have a clock: a cue list with its fader
/// in Cue lists, and the header of Cue times. step12-browser.cjs measures the
/// rows of one line, and forces what is selected on all parts.
#[test]
fn canvas_selected_is_yellow() {
    // On, held or on stage, which have colours of their own, and the colour of
    // a mark, which is the button itself.
    const OTHER: [&str; 6] = ["go", "held", "live", "heading", "dark", "mark"];
    for (selector, declared) in rules(CANVAS).into_iter().chain(rules(BASE)) {
        let selects = [
            "[aria-pressed=true]",
            "[aria-selected=true]",
            "[aria-current=\"true\"]",
            "[aria-current]",
            ".picked",
        ];
        if !selects.iter().any(|s| selector.contains(s)) || selector.contains(".row.picked") {
            continue;
        }
        for (name, value) in declared {
            if name == "background" || name == "background-color" {
                let paper = value.strip_prefix("var(--").unwrap_or(value);
                let paper = paper.split([',', ')']).next().unwrap();
                assert!(
                    paper == "chosen" || OTHER.contains(&paper),
                    "{selector}: {value} where what is selected is yellow"
                );
            }
        }
    }
    // The rule that all pressed buttons get is not taken back for these.
    for part in [".tags", ".picks", ".gels", ".designer"] {
        for (selector, declared) in rules(CANVAS) {
            assert!(
                !selector.contains(part)
                    || !selector.contains("aria-pressed=true")
                    || declared.iter().all(|(_, v)| !v.contains("--text")),
                "{selector}"
            );
        }
    }
}

/// A live loopback receiver only. Verify every route before requesting output.
#[test]
#[ignore = "requires Playwright and Chromium"]
fn output_sheet_dry_run() {
    let (_program, port, _lines) = program_with_page();
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let to = receiver.local_addr().unwrap().to_string();
    let request = json!({"lines":[format!("output all sacn {to}")]}).to_string();
    let reply = post(port, &request);
    assert!(reply.contains(&to), "{reply}");
    let state = state(port);
    let rows = state["outputs"].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        assert_eq!(row[2], json!([format!("sACN to {to}")]));
    }
    let script = r#"
const {chromium}=require('playwright');
const assert=require('node:assert/strict');
(async()=>{
 const browser=await chromium.launch({executablePath:process.env.CHROME_PATH});
 try {
  const page=await browser.newPage({viewport:{width:1440,height:900}});
  page.setDefaultTimeout(7500);
  const url=process.env.DESK_URL;
  const sending=async()=> (await (await page.request.get(url+'state')).json()).sending;
  assert.equal(await sending(),false);
  await page.goto(url+'canvas');
  const status=page.locator('#output-status'), first=page.locator('#output-first-card');
  const review=page.locator('#output-review'), confirm=page.locator('#output-confirm');
  for(const keyboard of [false,true]){
    const activate=async button=>{
      await button.waitFor();
      if(keyboard)await button.press('Enter'); else await button.click();
    };
    await activate(status);
    if(!keyboard)await first.selectOption('127.0.0.1');
    assert.equal(await first.inputValue(),'127.0.0.1');
    await activate(review);
    await confirm.waitFor();
    assert.equal(await sending(),false);
    await activate(confirm);
    await page.getByText('Sending 127.0.0.1',{exact:true}).waitFor();
    assert.equal(await sending(),true);
    await activate(status);
    await activate(review);
    await activate(confirm);
    await page.getByRole('button',{name:'Not sending',exact:true}).waitFor();
    assert.equal(await sending(),false);
  }
  await status.press('Enter');
  // Simulate an option that outlived its card without disabling any real device.
  await first.evaluate(select=>{
    select.add(new Option('Gone','192.0.2.83',true,true));
    select.dispatchEvent(new Event('change'));
  });
  await page.getByText(/no longer available/).waitFor();
  assert(await review.isDisabled());
 }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
"#;
    assert!(Command::new("node")
        .env("DESK_URL", format!("http://127.0.0.1:{port}/"))
        .args(["-e", script])
        .status()
        .unwrap()
        .success());
    receiver
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let (_, source) = receiver.recv_from(&mut [0; 1024]).unwrap();
    assert!(source.ip().is_loopback());
}

const LATER: i64 = 100_000_000;

/// What the live sheet says of one value of the first fixture, when all fades
/// are done.
fn now(r: &Runner, family: &str, name: &str, at: i64) -> Value {
    let page = r.feature_sheet_job(None, at).unwrap()().unwrap();
    page["rows"][0]["features"][family]["values"][name].clone()
}

#[test]
fn features_take_source_and_status_from_what_wins() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "pan 20",
            "Store Preset 1",
            "clear",
            "f 1",
            "pan 80",
            "Store Preset 2",
            "clear",
            "f 1",
            "Preset 1",
            "Store Cue 1",
            "clear",
            "list 2 Two",
            "f 1",
            "Preset 2",
            "Store Cue 1",
            "clear",
        ],
    );
    run(&mut r, 1_000_000, &["g 1"]);
    run(&mut r, 2_000_000, &["g 2", "list 1"]);
    let said = |r: &Runner, at| {
        let pan = now(r, "position", "pan", at);
        let number = pan["source"]["number"].clone();
        (pan["value"].clone(), number, pan["status"].clone())
    };
    let second = (json!(52428), json!("2"), json!("up"));
    let first = (json!(13107), json!("1"), json!("down"));
    // The list that was started last wins, though the other one is selected.
    assert_eq!(said(&r, LATER), second);
    let view = r.feature_sheet_job(None, LATER).unwrap()().unwrap();
    assert_eq!(view["list"], 1);
    // A higher priority wins over it.
    run(&mut r, LATER, &["priority 6 1"]);
    assert_eq!(said(&r, 2 * LATER), first);
    run(&mut r, 2 * LATER, &["priority 5 1", "r 1", "list 2"]);
    assert_eq!(said(&r, 3 * LATER), second);
    let view = r.feature_sheet_job(None, 3 * LATER).unwrap()().unwrap();
    assert_eq!(view["list"], 2);
    // Another programmer that wins is by hand, with its own preset.
    run(
        &mut r,
        3 * LATER,
        &["programmer 2", "f 1", "Preset 1", "programmer 1"],
    );
    let other = (json!(13107), json!("1"), json!("hand"));
    assert_eq!(said(&r, 4 * LATER), other);
    // Paused, it says nothing.
    run(&mut r, 4 * LATER, &["programmer pause 2"]);
    assert_eq!(said(&r, 5 * LATER), second);
    // One's own that is paused neither.
    run(&mut r, 5 * LATER, &["f 1", "pan 30"]);
    assert_eq!(said(&r, 6 * LATER).2, "hand");
    run(&mut r, 6 * LATER, &["programmer pause 1"]);
    assert_eq!(said(&r, 7 * LATER), second);
    // Nor what a cue has taken from the programmer.
    run(
        &mut r,
        7 * LATER,
        &[
            "programmer on 1",
            "clear",
            "f 1",
            "pan 60",
            "Store Cue 2",
            "pan 30",
        ],
    );
    assert_eq!(said(&r, 8 * LATER).2, "hand");
    run(&mut r, 8 * LATER, &["g 2"]);
    let taken = said(&r, 9 * LATER);
    assert_eq!((taken.0, taken.2), (json!(39321), json!("down")));
}

#[test]
fn features_do_not_name_a_preset_the_lamp_is_not_at() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 80",
            "Store Preset 1",
            "clear",
            "f 1",
            "Preset 1",
            "Store Cue 1",
            "clear",
            "g 1",
        ],
    );
    let dimmer = now(&r, "dimmer", "dimmer", LATER);
    assert_eq!(dimmer["source"]["number"], "1");
    run(&mut r, LATER, &["master 50"]);
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert!(dimmer["source"].is_null());
    assert_eq!(dimmer["status"], "up");
}

#[test]
fn features_count_offsets() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "pan 50",
            "Store Preset 1",
            "clear",
            "f 1",
            "Preset 1",
            "Store Cue 1",
            "clear",
            "f 1",
            "offset pan 30",
        ],
    );
    let by_hand = now(&r, "position", "pan", LATER);
    assert_eq!(by_hand["status"], "hand");
    assert!(by_hand["source"].is_null());
    run(&mut r, LATER, &["Store Cue 2", "clear"]);
    let page = features(&r, Some("2"));
    let position = &page["rows"][0]["features"]["position"];
    let pan = &position["values"]["pan"];
    assert_eq!(position["changed"], true);
    assert_eq!(pan["changed"], true);
    assert_eq!(pan["status"], "up");
    assert_eq!(pan["before"], 32768);
    assert!(pan["value"].as_u64().unwrap() > 50000);
    assert!(pan["source"].is_null());
    run(&mut r, 2 * LATER, &["g 1"]);
    run(&mut r, 3 * LATER, &["g 1"]);
    let live = now(&r, "position", "pan", 4 * LATER);
    assert_eq!(live["value"], pan["value"]);
    assert_eq!(live["before"], 32768);
    assert_eq!(live["changed"], true);
    assert_eq!(live["status"], "up");
    assert!(live["source"].is_null());
}

#[test]
fn features_show_a_cue_that_only_moves_the_blades_and_whole_groups() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1 thru 2",
            "group Pair",
            "clear",
            "f 1",
            "blade_1 50",
            "Store Cue 1",
            "clear",
        ],
    );
    let page = features(&r, Some("1"));
    assert_eq!(page["list"], 1);
    assert_eq!(page["rows"][0]["features"]["beam"]["changed"], true);
    let group = &page["groups"][0];
    assert_eq!(group["name"], "Pair");
    let members = [&page["rows"][0]["id"], &page["rows"][1]["id"]];
    assert_eq!(group["members"], json!(members));
}

/// Preset 1 has the dimmer at 80 %, preset 2 at 20 %, and cue 1 uses preset 1.
fn two_dimmers() -> Runner {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 80",
            "Store Preset 1",
            "clear",
            "f 1",
            "dimmer 20",
            "Store Preset 2",
            "clear",
            "f 1",
            "Preset 1",
            "Store Cue 1",
            "clear",
        ],
    );
    r
}

#[test]
fn features_say_by_hand_whatever_the_number_of_the_programmer() {
    let mut r = two_dimmers();
    run(
        &mut r,
        0,
        &["programmer priority 1 3", "g 1", "f 1", "Preset 2"],
    );
    let dimmer = now(&r, "dimmer", "dimmer", LATER);
    assert_eq!(dimmer["value"], 13107);
    assert_eq!(dimmer["status"], "hand");
    assert_eq!(dimmer["source"]["number"], "2");
    // A list with a higher priority goes over what is set by hand.
    run(&mut r, LATER, &["priority 6 1", "f 1", "Preset 2"]);
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["value"], 52428);
    assert_eq!(dimmer["status"], "up");
    assert_eq!(dimmer["source"]["number"], "1");
}

#[test]
fn features_name_the_list_that_wins_highest_and_add_mixing() {
    let mut r = two_dimmers();
    run(
        &mut r,
        0,
        &[
            "list 2 Two",
            "f 1",
            "dimmer 30",
            "Store Cue 1",
            "clear",
            "f 1",
            "dimmer 20",
            "Store Cue 2",
            "clear",
            "mix highest 2",
            "priority 6 2",
            "g 1",
            "g 2",
        ],
    );
    run(&mut r, LATER, &["g 2", "list 1"]);
    // List 2 is over list 1, but what it has is lower and changes nothing.
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["value"], 52428);
    assert_eq!(dimmer["status"], "up");
    assert_eq!(dimmer["source"]["number"], "1");
    // Added up, the lamp is at neither, and the list on top says which way.
    run(&mut r, 2 * LATER, &["mix add 2"]);
    let dimmer = now(&r, "dimmer", "dimmer", 3 * LATER);
    assert_eq!(dimmer["value"], 65535);
    assert_eq!(dimmer["status"], "down");
    assert_eq!(dimmer["before"], 19661);
    assert!(dimmer["source"].is_null());
}

#[test]
fn features_have_a_status_during_a_fade_and_a_release() {
    let mut r = two_dimmers();
    run(
        &mut r,
        0,
        &[
            "list 2 Two",
            "f 1",
            "dimmer 90",
            "Store Cue 1",
            "clear",
            "time 1 10",
            "release 10",
            "g 1",
        ],
    );
    run(&mut r, LATER, &["g 2"]);
    let dimmer = now(&r, "dimmer", "dimmer", LATER + 5_000_000);
    assert_eq!(dimmer["status"], "up");
    assert!(dimmer["source"].is_null());
    // A list that is released has no cue on stage, so no cue changes it.
    run(&mut r, 2 * LATER, &["r 1", "r 2"]);
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER + 5_000_000);
    assert!(dimmer["value"].as_u64().unwrap() > 0, "{dimmer}");
    assert_eq!(dimmer["status"], "unchanged");
    let dimmer = now(&r, "dimmer", "dimmer", 3 * LATER);
    assert_eq!(dimmer["status"], "unchanged");
}

#[test]
fn features_count_effects() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 1", "dimmer 100", "Store Cue 1", "clear", "g 1"],
    );
    run(&mut r, LATER, &["f 1", "wave dimmer 0"]);
    for at in [2 * LATER, 2 * LATER + 250_000, 2 * LATER + 500_000] {
        assert_eq!(now(&r, "dimmer", "dimmer", at)["status"], "hand");
    }
    run(&mut r, 3 * LATER, &["Store Cue 2", "clear"]);
    let starts = features(&r, Some("2"));
    let dimmer = &starts["rows"][0]["features"]["dimmer"];
    assert_eq!(dimmer["changed"], true);
    assert_eq!(dimmer["values"]["dimmer"]["status"], "up");
    run(&mut r, 4 * LATER, &["g 1"]);
    let live = now(&r, "dimmer", "dimmer", 5 * LATER);
    assert_eq!(live["changed"], true);
    assert_eq!(live["status"], "up");
    // A cue that stops it.
    run(
        &mut r,
        5 * LATER,
        &["f 1", "stop dimmer", "dimmer 100", "Store Cue 3", "clear"],
    );
    let stops = features(&r, Some("3"));
    let dimmer = &stops["rows"][0]["features"]["dimmer"];
    assert_eq!(dimmer["changed"], true);
    assert_eq!(dimmer["values"]["dimmer"]["status"], "down");
}

#[test]
fn features_mix_the_screen_colour_and_count_cells_with_their_unit() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "cto 100"]);
    let page = features(&r, None);
    assert_eq!(
        page["rows"][0]["features"]["colour"]["colour"],
        json!([255, 184, 107])
    );
    let white = r#"{"manufacturer":"Test","model":"White","mode":"w","channels":1,
        "attributes":[{"name":"white","coarse":1,"fine":null,"default":0}]}"#;
    let mut white = Runner::load(
        r#"[{"fixture":"a","universe":1,"address":1,"channels":1}]"#,
        r#"{"a":1}"#,
        white,
        "[]",
        0,
    )
    .unwrap();
    let colour = |r: &Runner| features(r, None)["rows"][0]["features"]["colour"]["colour"].clone();
    assert_eq!(colour(&white), json!([0, 0, 0]));
    run(&mut white, 0, &["f 1", "white 100"]);
    assert_eq!(colour(&white), json!([255, 255, 255]));
    let bar = include_str!("../../profiles/generic-bar-12-rgb.json");
    let mut bar = Runner::load(
        r#"[{"fixture":"bar","universe":1,"address":1,"channels":36}]"#,
        r#"{"bar":1}"#,
        bar,
        "[]",
        0,
    )
    .unwrap();
    run(&mut bar, 0, &["f 1", "group Bar"]);
    for row in features(&bar, None)["rows"].as_array().unwrap() {
        assert_eq!(row["group"], "Bar", "{}", row["number"]);
        assert_eq!(row["selected"], true, "{}", row["number"]);
    }
}

/// Cue 1 is on stage with the dimmer of fixture 1 swinging from 100 % to 0.
fn waving() -> Runner {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 100",
            "wave dimmer 0",
            "speed 60",
            "Store Cue 1",
            "clear",
            "g 1",
        ],
    );
    r
}

#[test]
fn features_say_by_hand_for_an_effect_that_is_changed_or_stopped() {
    let status = |r: &Runner, at| now(r, "dimmer", "dimmer", at)["status"].clone();
    for line in ["speed 6", "stop dimmer"] {
        let mut r = waving();
        assert_eq!(status(&r, LATER), "up");
        run(&mut r, LATER, &["f 1", line]);
        assert_eq!(status(&r, 2 * LATER), "hand", "{line}");
    }
    // With no effect left, a stop by hand changes nothing.
    let mut r = waving();
    run(&mut r, LATER, &["f 1", "stop dimmer", "r 1"]);
    assert_eq!(status(&r, 2 * LATER), "unchanged");
}

/// The status and "changed" of the dimmer on the sheet of a cue.
fn cue_says(r: &Runner, cue: &str, family: &str, name: &str) -> (String, bool) {
    let page = features(r, Some(cue));
    let value = &page["rows"][0]["features"][family]["values"][name];
    let status = value["status"].as_str().unwrap().to_string();
    (status, value["changed"].as_bool().unwrap())
}

#[test]
fn features_tell_the_size_of_an_effect_from_its_speed_and_shape() {
    let mut r = waving();
    for (cue, lines) in [
        ("2", ["speed 30", "speed 30"]),
        ("3", ["speed 200", "speed 200"]),
        ("4", ["wave dimmer 90", "speed 200"]),
        ("5", ["wave dimmer 10", "speed 200"]),
        ("6", ["ramp dimmer 10", "speed 200"]),
    ] {
        let store = format!("Store Cue {cue}");
        run(&mut r, 0, &["clear", "f 1", "dimmer 100", "wave dimmer 0"]);
        run(&mut r, 0, &[lines[0], lines[1], &store]);
    }
    let said = |cue| cue_says(&r, cue, "dimmer", "dimmer");
    let is = |status: &str| (status.to_string(), true);
    assert_eq!(said("2"), is("unchanged")); // Slower.
    assert_eq!(said("3"), is("unchanged")); // Faster.
    assert_eq!(said("4"), is("down")); // A smaller swing.
    assert_eq!(said("5"), is("up")); // A bigger one.
    assert_eq!(said("6"), is("unchanged")); // Another shape.
}

#[test]
fn features_size_effects_on_pan_from_the_value_underneath() {
    let mut r = empty();
    for (cue, line) in [
        ("1", "steps pan 0 10"),
        ("2", "steps pan 0 30"),
        ("3", "circle 20"),
        ("4", "circle 40"),
    ] {
        let store = format!("Store Cue {cue}");
        run(&mut r, 0, &["clear", "f 1", "pan 80", line, &store]);
    }
    let said = |cue| cue_says(&r, cue, "position", "pan").0;
    assert_eq!(said("2"), "up");
    assert_eq!(said("4"), "up");
}

#[test]
fn features_say_unchanged_where_nothing_holds_and_down_where_a_cue_lets_go() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 1", "dimmer 100", "Store Cue 1", "Store Cue 2", "clear"],
    );
    run(&mut r, 0, &["f 1", "in 2 dimmer release", "g 1"]);
    let page = r.feature_sheet_job(None, LATER).unwrap()().unwrap();
    let values = page["rows"][0]["features"].as_object().unwrap().values();
    for value in values.flat_map(|f| f["values"].as_object().unwrap().values()) {
        assert!(value["status"].is_string(), "{value}");
    }
    assert_eq!(now(&r, "position", "tilt", LATER)["status"], "unchanged");
    run(&mut r, LATER, &["g 1"]);
    assert_eq!(cue_says(&r, "2", "dimmer", "dimmer").0, "down");
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["status"], "down");
    assert_eq!(dimmer["changed"], true);
}

#[test]
fn features_name_no_preset_while_something_moves_the_lamp() {
    let none = |value: Value| assert!(value["source"].is_null(), "{value}");
    let full = || {
        let mut r = empty();
        let lines = ["f 1", "dimmer 100", "Store Preset 1", "clear", "f 1"];
        run(&mut r, 0, &lines);
        run(&mut r, 0, &["Preset 1"]);
        r
    };
    // By hand, then held down by the master.
    let mut r = full();
    assert_eq!(now(&r, "dimmer", "dimmer", 0)["source"]["number"], "1");
    run(&mut r, 0, &["master 50"]);
    none(now(&r, "dimmer", "dimmer", LATER));
    // Over a cue, an effect with no swing is at the value, and so is an offset
    // at the end of the range, but neither is the preset alone.
    for line in ["wave dimmer 100", "offset dimmer 30"] {
        let mut r = full();
        run(&mut r, 0, &["Store Cue 1", "clear", "g 1"]);
        assert_eq!(now(&r, "dimmer", "dimmer", LATER)["source"]["number"], "1");
        run(&mut r, LATER, &["f 1", line]);
        let moved = now(&r, "dimmer", "dimmer", LATER);
        assert_eq!(moved["value"], 65535, "{line}");
        none(moved);
        run(&mut r, LATER, &["Store Cue 2"]);
        let page = features(&r, Some("2"));
        none(page["rows"][0]["features"]["dimmer"]["values"]["dimmer"].clone());
    }
}

#[test]
fn features_take_a_change_of_effect_from_the_list_that_runs_it() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 100",
            "Store Cue 1",
            "Store Cue 2",
            "clear",
            "list 2 Two",
            "f 1",
            "wave dimmer 0",
            "Store Cue 1",
            "clear",
            "list 1",
            "g 1",
            "g 1",
        ],
    );
    run(&mut r, LATER, &["g 2"]);
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["status"], "up", "{dimmer}");
    assert_eq!(dimmer["changed"], true);
}

#[test]
fn features_leave_out_a_list_that_is_faded_down_and_changes_nothing() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 0",
            "Store Cue 1",
            "clear",
            "list 2 Two",
            "f 1",
            "dimmer 50",
            "Store Cue 1",
            "clear",
            "g 1",
            "level 0 2",
        ],
    );
    run(&mut r, LATER, &["g 2"]);
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["value"], 0);
    // List 1 is dark there, as before its cue. List 2 would say up.
    assert_eq!(dimmer["status"], "unchanged", "{dimmer}");
}

#[test]
fn features_follow_a_value_by_hand_that_fades_out() {
    let status = |r: &Runner, at| now(r, "position", "pan", at)["status"].clone();
    let mut r = empty();
    run(&mut r, 0, &["f 1", "pan 80"]);
    run(&mut r, LATER, &["sneak 10"]);
    // Nothing is under it, so it is the programmer that moves the lamp.
    assert_eq!(status(&r, LATER + 5_000_000), "hand");
    assert_eq!(status(&r, 2 * LATER), "unchanged");
    // A cue under it takes over at once.
    let mut r = empty();
    let lines = ["f 1", "pan 60", "Store Cue 1", "clear", "g 1"];
    run(&mut r, 0, &lines);
    run(&mut r, LATER, &["f 1", "pan 80"]);
    run(&mut r, 2 * LATER, &["sneak 10"]);
    assert_eq!(status(&r, 2 * LATER + 5_000_000), "up");
}

#[test]
fn features_say_by_hand_for_an_offset_that_is_taken_away() {
    let mut r = empty();
    let lines = ["f 1", "pan 50", "offset pan 30", "Store Cue 1", "clear"];
    run(&mut r, 0, &lines);
    run(&mut r, 0, &["g 1", "f 1", "offset pan off"]);
    let pan = now(&r, "position", "pan", LATER);
    assert_eq!(pan["value"], 32768, "{pan}");
    assert_eq!(pan["status"], "hand");
    // With no offset under it, none by hand changes nothing.
    run(&mut r, LATER, &["r 1"]);
    assert_eq!(now(&r, "position", "pan", 2 * LATER)["status"], "unchanged");
}

#[test]
fn features_refuse_a_list_or_cue_that_is_not_there() {
    let mut r = empty();
    let lines = ["list 2 Two", "f 1", "dimmer 50", "Store Cue 3", "clear"];
    run(&mut r, 0, &lines);
    let page = |list, cue: &str| r.feature_sheet_job(Some((list, cue.into())), 0)?();
    let value = &page(2, "3").unwrap()["rows"][0]["features"]["dimmer"]["values"]["dimmer"];
    assert_eq!(value["value"], 32768);
    assert_eq!(page(9, "3").unwrap_err(), "the list is gone");
    assert_eq!(page(2, "4").unwrap_err(), "no such cue");
}

#[test]
fn features_name_the_preset_behind_a_group_reference() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1 thru 3",
            "Store Group 201",
            "family unit spots",
            "At 80",
            "Store Preset 5 as family",
            "clear",
            "Group 201 Reference",
            "Preset 5",
        ],
    );
    let dimmer = now(&r, "dimmer", "dimmer", LATER);
    assert_eq!(dimmer["source"]["number"], "5", "{dimmer}");
    assert_eq!(dimmer["source"]["kind"], "preset");
}

#[test]
fn features_mix_the_screen_colour_of_inks_beside_white() {
    let rgbw = include_str!("../../profiles/generic-rgbw.json");
    let r = Runner::load(
        r#"[{"fixture":"a","universe":1,"address":1,"channels":4}]"#,
        r#"{"a":1}"#,
        rgbw,
        "[]",
        0,
    )
    .unwrap();
    let colour = &features(&r, None)["rows"][0]["features"]["colour"]["colour"];
    assert_eq!(*colour, json!([255, 255, 255]));
}

#[test]
fn features_name_no_preset_of_the_owner_over_a_designers_preview() {
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("feature-designer");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let (users, _) = Users::open(&home);
    for words in ["add Kim change", "add Dee look"] {
        users.order(order(words).unwrap().unwrap()).unwrap();
    }
    let mut r = empty();
    r.set_users(users);
    let tell = |r: &mut Runner, user: &str, right, line: &str| {
        let lines = [line.to_string()];
        r.work_as(user, "192.168.1.20", right, None, &lines)
            .unwrap();
    };
    for line in [
        "f 1",
        "cyan 50",
        "Store Preset 1",
        "clear",
        "f 1",
        "Preset 1",
        "Fixture 1 Color Delegate To Dee Please",
    ] {
        tell(&mut r, "Kim", Right::Change, line);
    }
    let view = r.as_user("Dee", "192.168.1.20", false, |r| r.view(0));
    let view = view.unwrap().unwrap();
    let id = view["delegations"][0]["id"].as_str().unwrap();
    let line = format!("delegate set {id} cyan 90");
    tell(&mut r, "Dee", Right::Look, &line);
    let cyan = now(&r, "colour", "cyan", LATER);
    assert_eq!(cyan["value"], 58982, "{cyan}");
    assert!(cyan["source"].is_null(), "{cyan}");
}

#[test]
fn features_name_the_first_of_two_groups_of_the_same_size() {
    let mut r = empty();
    run(&mut r, 0, &["f 1 thru 2", "group First", "group Second"]);
    assert_eq!(features(&r, None)["rows"][0]["group"], "First");
}

#[test]
fn features_keep_the_effect_of_a_cell_from_its_unit() {
    let cells = r#"{"manufacturer":"Test","model":"Cells","mode":"c","channels":2,
        "attributes":[{"name":"dimmer","coarse":1,"fine":null,"default":0},
        {"name":"dimmer.1","coarse":2,"fine":null,"default":0}]}"#;
    let mut r = Runner::load(
        r#"[{"fixture":"a","universe":1,"address":1,"channels":2}]"#,
        r#"{"a":1}"#,
        cells,
        "[]",
        0,
    )
    .unwrap();
    run(&mut r, 0, &["f 1.1", "wave dimmer 100", "Store Cue 1"]);
    let page = features(&r, Some("1"));
    let changed = |row: usize| page["rows"][row]["features"]["dimmer"]["changed"].clone();
    assert_eq!((changed(0), changed(1)), (json!(false), json!(true)));
}

#[test]
fn features_do_not_count_what_does_not_run_or_show() {
    let mut r = empty();
    let lines = ["f 1", "dimmer 100", "Store Cue 1", "clear"];
    run(&mut r, 0, &lines);
    // A stop for an effect of another list is stored, though this list runs none.
    run(
        &mut r,
        0,
        &["list 2 Two", "f 1", "wave dimmer 0", "Store Cue 1"],
    );
    run(&mut r, 0, &["clear", "g 2", "list 1", "f 1", "stop dimmer"]);
    run(&mut r, LATER, &["Store Cue 2", "clear"]);
    assert!(!cue_says(&r, "2", "dimmer", "dimmer").1);
    // An offset at the end of the range is no part of the effect.
    for (cue, offset) in [("3", "offset dimmer 10"), ("4", "offset dimmer 20")] {
        let store = format!("Store Cue {cue}");
        let lines = [
            "f 1",
            "dimmer 100",
            "wave dimmer 0",
            offset,
            &store,
            "clear",
        ];
        run(&mut r, LATER, &lines);
    }
    assert!(!cue_says(&r, "4", "dimmer", "dimmer").1);
}

#[test]
fn features_say_which_cue_the_change_is_of() {
    let mut r = empty();
    // List 1 holds pan and lets tilt be; list 2 has both and moves only tilt.
    run(
        &mut r,
        0,
        &[
            "f 1",
            "pan 20",
            "Store Cue 1",
            "Store Cue 2",
            "clear",
            "list 2 Two",
            "f 1",
            "pan 40",
            "Store Cue 1",
            "Store Cue 2",
            "clear",
            "g 1",
            "g 2",
        ],
    );
    run(&mut r, LATER, &["g 1", "g 2", "list 1"]);
    let pan = now(&r, "position", "pan", 2 * LATER);
    // List 2 wins, and what is before is its own, though list 1 is on stage.
    assert_eq!(pan["before"], 26214, "{pan}");
    assert_eq!(pan["status"], "unchanged");
    // By hand over a cue, what is before is that of the cue on stage.
    let mut r = empty();
    let lines = ["f 1", "pan 20", "Store Cue 1", "clear", "f 1", "pan 40"];
    run(&mut r, 0, &lines);
    run(&mut r, 0, &["Store Cue 2", "clear", "g 1"]);
    run(&mut r, LATER, &["g 1", "f 1", "pan 60"]);
    let pan = now(&r, "position", "pan", 2 * LATER);
    assert_eq!(pan["status"], "hand");
    assert_eq!(
        (&pan["before"], &pan["changed"]),
        (&json!(13107), &json!(true))
    );
}

#[test]
fn features_count_the_offset_of_another_list_and_the_level_before_an_effect() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 20",
            "pan 50",
            "Store Cue 1",
            "clear",
            "f 1",
            "dimmer 60",
            "Store Cue 2",
            "clear",
            "list 2 Two",
            "f 1",
            "wave dimmer 100",
            "Store Cue 1",
            "clear",
            "f 1",
            "offset pan 30",
            "wave dimmer 0",
            "Store Cue 2",
            "clear",
            "g 1",
            "g 2",
        ],
    );
    run(&mut r, LATER, &["g 1", "g 2", "list 1"]);
    let pan = now(&r, "position", "pan", 2 * LATER);
    assert_eq!(pan["status"], "up", "{pan}");
    // Both changed: the list of the level says what it was before.
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["status"], "up", "{dimmer}");
    assert_eq!(dimmer["before"], 13107);
}

#[test]
fn features_find_the_list_that_let_a_value_go() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &[
            "f 1",
            "pan 20",
            "Store Cue 1",
            "clear",
            "list 2 Two",
            "f 1",
            "dimmer 100",
            "Store Cue 1",
            "Store Cue 2",
            "clear",
            "f 1",
            "in 2 dimmer release",
            "g 1",
            "g 2",
        ],
    );
    run(&mut r, LATER, &["g 2", "list 1"]);
    // List 1 is on stage and has nothing to do with it.
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(dimmer["status"], "down", "{dimmer}");
    assert_eq!(dimmer["changed"], true);
}

/// A show with this many lists of 150 cues, each with ten values on each of the
/// 24 lamps.
fn large_lists(lists: usize) -> Runner {
    let attributes = [
        "dimmer", "pan", "tilt", "cyan", "magenta", "yellow", "cto", "zoom", "focus", "iris",
    ];
    let cues: Vec<Value> = (1..=150)
        .map(|c| {
            let changes: Vec<Value> = (1..=24)
                .flat_map(|unit| {
                    let fixture = format!("iforte-ltx-{unit:02}");
                    attributes
                        .iter()
                        .map(move |a| json!({"fixture": fixture, "attribute": a, "value": c * 100}))
                })
                .collect();
            json!({"block": false, "changes": changes,
                "id": format!("cue-{c}"), "number": c.to_string()})
        })
        .collect();
    let others: serde_json::Map<String, Value> = (2..=lists)
        .map(|n| (n.to_string(), json!({ "cues": cues })))
        .collect();
    let show = json!({"cues": cues, "groups": {}, "presets": {}, "lists": others});
    Runner::load(PATCH, FIXTURES, PROFILE, &show.to_string(), 0).unwrap()
}

#[test]
fn features_leave_the_playing_thread_free_with_many_large_lists() {
    let mut r = large_lists(12);
    let mut at = 0;
    // One list playing, and then all of them.
    for playing in [1, 12] {
        for list in 1..=playing {
            at += LATER;
            run(&mut r, at, &[&format!("g {list}")]);
        }
        let mut taken: Vec<_> = (0..8)
            .map(|n| {
                at += LATER;
                // A change, so that nothing can be kept from before.
                run(&mut r, at, &["f 1", &format!("dimmer {}", n + 1), "g 1"]);
                let asked = std::time::Instant::now();
                let job = r.feature_sheet_job(None, at).unwrap();
                let taken = asked.elapsed();
                let started = std::time::Instant::now();
                assert_eq!(job().unwrap()["rows"].as_array().unwrap().len(), 24);
                println!(
                    "{playing} playing: {taken:?}, made in {:?}",
                    started.elapsed()
                );
                taken
            })
            .collect();
        taken.sort();
        // Not all of them, as a busy machine can hold up any one.
        assert!(taken[5] < std::time::Duration::from_millis(50), "{taken:?}");
    }
}

/// Two lists with two cues each, of the dimmer of fixture 1. `None` lets go.
fn two_lists(mix: &str, one: [u8; 2], two: [Option<u8>; 2]) -> Runner {
    let mut r = empty();
    let set = |v: u8| format!("dimmer {v}");
    for (list, cues) in [(1, one.map(Some)), (2, two)] {
        run(&mut r, 0, &["clear", &format!("list {list} L{list}")]);
        for (n, value) in (1..).zip(cues) {
            let store = format!("Store Cue {n}");
            let value = value.map_or_else(|| set(1), set);
            run(&mut r, 0, &["f 1", &value, &store, "clear"]);
        }
        if cues[1].is_none() {
            run(&mut r, 0, &["f 1", "in 2 dimmer release"]);
        }
    }
    run(&mut r, 0, &["clear", "list 1", &format!("mix {mix} 2")]);
    r
}

/// The dimmer of fixture 1, in percent, and its status, after these.
fn after(r: &mut Runner, gos: &[&str], start: i64) -> (i64, String) {
    let mut at = start;
    for go in gos {
        at += LATER;
        run(r, at, &[go]);
    }
    let dimmer = now(r, "dimmer", "dimmer", at + LATER);
    let level = (dimmer["value"].as_f64().unwrap() / 655.35).round() as i64;
    (level, dimmer["status"].as_str().unwrap().to_string())
}

#[test]
fn features_go_the_way_of_the_latest_go_where_lists_add_up() {
    let is = |level, status: &str| (level, status.to_string());
    for gos in [["g 1", "g 2", "g 2", "g 1"], ["g 2", "g 1", "g 2", "g 1"]] {
        let mut r = two_lists("add", [10, 50], [Some(40), Some(30)]);
        assert_eq!(after(&mut r, &gos, 0), is(80, "up"), "{gos:?}");
    }
    let mut r = two_lists("add", [10, 50], [Some(40), Some(30)]);
    assert_eq!(
        after(&mut r, &["g 2", "g 1", "g 1", "g 2"], 0),
        is(80, "down")
    );
    // All at one time, the last command says.
    let mut r = two_lists("add", [10, 50], [Some(40), Some(30)]);
    run(&mut r, 0, &["g 1", "g 2", "g 2", "g 1"]);
    assert_eq!(now(&r, "dimmer", "dimmer", LATER)["status"], "up");
    // To nothing, and let go, is down though another list went up before.
    for two in [Some(0), None] {
        let mut r = two_lists("add", [10, 50], [Some(40), two]);
        let gos = ["g 1", "g 2", "g 1", "g 2"];
        assert_eq!(after(&mut r, &gos, 0), is(50, "down"), "{two:?}");
    }
    // A GO that changes nothing does not bring back an old direction.
    let mut r = two_lists("add", [10, 50], [Some(40), Some(40)]);
    let gos = ["g 1", "g 2", "g 1", "g 2"];
    assert_eq!(after(&mut r, &gos, 0), is(90, "unchanged"));
}

#[test]
fn features_go_the_way_the_lamp_went_with_highest_and_subtract() {
    let is = |level, status: &str| (level, status.to_string());
    // The higher list drops under the other one.
    let mut r = two_lists("highest", [30, 50], [Some(80), Some(20)]);
    let gos = ["g 1", "g 2", "g 1", "g 2"];
    assert_eq!(after(&mut r, &gos, 0), is(50, "down"));
    // The one under drops, and the higher one is left.
    let mut r = two_lists("highest", [50, 10], [Some(30), Some(30)]);
    assert_eq!(after(&mut r, &["g 1", "g 2", "g 1"], 0), is(30, "down"));
    // More taken away is down, and less is up.
    let mut r = two_lists("subtract", [80, 80], [Some(10), Some(40)]);
    assert_eq!(after(&mut r, &["g 1", "g 2", "g 2"], 0), is(40, "down"));
    let mut r = two_lists("subtract", [80, 80], [Some(40), Some(10)]);
    assert_eq!(after(&mut r, &["g 1", "g 2", "g 2"], 0), is(70, "up"));
    let mut r = two_lists("subtract", [80, 80], [Some(40), None]);
    assert_eq!(after(&mut r, &["g 1", "g 2", "g 2"], 0), is(80, "up"));
    // Also when it only begins to subtract after its cue.
    let mut r = two_lists("latest", [80, 80], [Some(10), Some(40)]);
    after(&mut r, &["g 1", "g 2", "g 2"], 0);
    assert_eq!(
        after(&mut r, &["mix subtract 2"], 4 * LATER),
        is(40, "down")
    );
}

#[test]
fn features_go_the_way_the_lamp_went_when_the_list_on_top_lets_go() {
    let is = |level, status: &str| (level, status.to_string());
    let gos = ["g 1", "g 2", "g 2"];
    // Back to a higher one, and to a lower one.
    for (under, then) in [(80, is(80, "up")), (10, is(10, "down"))] {
        let mut r = two_lists("latest", [under, under], [Some(30), None]);
        assert_eq!(after(&mut r, &gos, 0), then);
    }
    // One that lets go under another changes nothing that is seen.
    let mut r = two_lists("latest", [80, 80], [Some(30), None]);
    assert_eq!(after(&mut r, &["g 2", "g 1", "g 2"], 0), is(80, "up"));
}

#[test]
fn features_take_the_offset_or_the_value_that_was_changed_last() {
    let status = |r: &Runner, at| now(r, "position", "pan", at)["status"].clone();
    let show = || {
        let mut r = empty();
        let lines = ["f 1", "pan 20", "Store Cue 1", "clear"];
        run(&mut r, 0, &lines);
        run(&mut r, 0, &["f 1", "pan 60", "Store Cue 2", "clear"]);
        for (list, offsets) in [(2, [30, 10]), (3, [5, 5])] {
            run(&mut r, 0, &[&format!("list {list} L{list}")]);
            for (cue, offset) in (1..).zip(offsets) {
                let (offset, store) = (format!("offset pan {offset}"), format!("Store Cue {cue}"));
                run(&mut r, 0, &["f 1", &offset, &store, "clear"]);
            }
        }
        run(&mut r, 0, &["list 1"]);
        r
    };
    // The value went up, and then the offset down.
    let mut r = show();
    run(&mut r, LATER, &["g 1", "g 2"]);
    run(&mut r, 2 * LATER, &["g 1"]);
    run(&mut r, 3 * LATER, &["g 2"]);
    assert_eq!(status(&r, 4 * LATER), "down");
    // The other way round.
    let mut r = show();
    run(&mut r, LATER, &["g 1", "g 2"]);
    run(&mut r, 2 * LATER, &["g 2"]);
    run(&mut r, 3 * LATER, &["g 1"]);
    assert_eq!(status(&r, 4 * LATER), "up");
    // Of two lists with an offset, the one that was started last.
    let mut r = show();
    run(&mut r, LATER, &["g 1", "g 2", "g 3"]);
    run(&mut r, 2 * LATER, &["g 3"]);
    run(&mut r, 3 * LATER, &["g 2"]);
    assert_eq!(status(&r, 4 * LATER), "down");
}

#[test]
fn features_give_a_row_to_a_fixture_with_nothing_in_the_groups() {
    let fan = r#"{"manufacturer":"Test","model":"Fan","mode":"f","channels":1,
        "attributes":[{"name":"fan","coarse":1,"fine":null,"default":0}]}"#;
    let mut r = Runner::load(
        r#"[{"fixture":"a","universe":1,"address":1,"channels":1}]"#,
        r#"{"a":7}"#,
        fan,
        "[]",
        0,
    )
    .unwrap();
    run(&mut r, 0, &["f 7"]);
    let row = features(&r, None)["rows"][0].clone();
    assert_eq!(
        (&row["number"], &row["selected"]),
        (&json!("7"), &json!(true))
    );
    assert_eq!(row["features"], json!({}));
}

#[test]
fn features_say_down_where_a_cue_lets_a_level_go_and_its_effect_goes_on() {
    let mut r = empty();
    // List 1 has nothing to do with the dimmer.
    run(
        &mut r,
        0,
        &["f 1", "pan 20", "Store Cue 1", "clear", "list 2 Two"],
    );
    let lines = ["f 1", "dimmer 100", "wave dimmer 50"];
    run(&mut r, 0, &lines);
    run(&mut r, 0, &["Store Cue 1", "Store Cue 2", "clear", "f 1"]);
    run(&mut r, 0, &["in 2 dimmer release", "g 1", "g 2"]);
    run(&mut r, LATER, &["g 2"]);
    let cue = r.feature_sheet_job(Some((2, "2".into())), 0).unwrap()().unwrap();
    let dimmer = &cue["rows"][0]["features"]["dimmer"]["values"]["dimmer"];
    assert_eq!(dimmer["status"], "down");
    run(&mut r, LATER, &["list 1"]);
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    let said = (&dimmer["status"], &dimmer["changed"]);
    assert_eq!(said, (&json!("down"), &json!(true)));
}

#[test]
fn features_keep_to_the_list_that_has_a_value_where_another_let_it_go() {
    let mut r = two_lists("latest", [80, 80], [Some(30), None]);
    after(&mut r, &["g 2", "g 1", "g 2"], 0);
    let dimmer = now(&r, "dimmer", "dimmer", 5 * LATER);
    // List 1 holds it, and what was there before is its own.
    assert_eq!(dimmer["before"], 0);
    after(&mut r, &["g 1"], 5 * LATER);
    let dimmer = now(&r, "dimmer", "dimmer", 8 * LATER);
    assert_eq!(
        (&dimmer["before"], &dimmer["changed"]),
        (&json!(52428), &json!(false))
    );
}

#[test]
fn features_say_down_where_a_cue_lets_an_effect_go_and_leaves_the_level() {
    // A show from a file can let go of the values of an effect alone.
    let cue = |number: &str, values: [Value; 2]| {
        let changes: Vec<Value> = ["dimmer.amount", "dimmer.to"]
            .iter()
            .zip(values)
            .map(|(a, v)| json!({"fixture": "iforte-ltx-01", "attribute": a, "value": v}))
            .collect();
        json!({"block": false, "changes": changes, "id": format!("cue-{number}"),
            "number": number})
    };
    let cues = json!([
        cue("1", [json!(65535), json!(65535)]),
        cue("2", [Value::Null, Value::Null])
    ]);
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, &cues.to_string(), 0).unwrap();
    run(&mut r, 0, &["g 1"]);
    run(&mut r, LATER, &["g 1"]);
    assert_eq!(cue_says(&r, "2", "dimmer", "dimmer"), ("down".into(), true));
    let dimmer = now(&r, "dimmer", "dimmer", 2 * LATER);
    assert_eq!(
        (&dimmer["status"], &dimmer["changed"]),
        (&json!("down"), &json!(true))
    );
}

#[test]
fn features_name_the_group_with_the_lowest_number_of_two_of_a_size() {
    let mut r = empty();
    // Made in the other order.
    run(&mut r, 0, &["f 1", "Store Group 10", "Store Group 2"]);
    assert_eq!(features(&r, None)["rows"][0]["group"], "Group 2");
}
