//! Other programs and AI that are let in. Nothing is sent.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use lumora_desk::apps::{needs, order, Apps, Order, Right};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::web::{serve, Call};
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn home(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn tell(apps: &mut Apps, words: &str) -> (String, Option<String>) {
    apps.order(order(words).unwrap().unwrap()).unwrap()
}

struct Desk {
    port: u16,
    both: &'static Mutex<(Apps, Runner)>,
}

impl Desk {
    fn new(name: &str) -> Desk {
        let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
        r.set_who("Kim");
        let both: &'static _ = Box::leak(Box::new(Mutex::new((Apps::open(&home(name)).0, r))));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        serve(listener, |call| {
            let (apps, r) = &mut *both.lock().unwrap();
            match call {
                Call::App { key, want } => apps.answer(&key, want, r, None),
                _ => Err("no".into()),
            }
        })
        .unwrap();
        Desk { port, both }
    }

    fn let_in(&self, name: &str, may: &str) -> String {
        tell(&mut self.both.lock().unwrap().0, &format!("{name} {may}"))
            .1
            .unwrap()
    }

    fn say(&self, line: &str) -> String {
        match self.both.lock().unwrap().1.command(line, 0) {
            Ok(Reply::Text(text)) => text,
            other => panic!("{line}: {other:?}"),
        }
    }

    /// The status and the body.
    fn ask(&self, what: &str, key: &str, more: &str, body: &str) -> (u16, Value) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let (port, n) = (self.port, body.len());
        let head = format!("{what} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\n{more}Content-Length: {n}\r\n\r\n{body}");
        stream.write_all(head.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let status = answer.split(' ').nth(1).unwrap().parse().unwrap();
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    fn run(&self, key: &str, lines: &[&str], task: &str) -> Value {
        let body = json!({ "lines": lines, "task": task }).to_string();
        self.ask("POST /api/run", key, "", &body).1
    }

    fn mcp(&self, key: &str, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        let (status, answer) = self.ask("POST /mcp", key, "", &body.to_string());
        assert_eq!((status, &answer["id"]), (200, &json!(7)));
        answer
    }

    fn tool(&self, key: &str, name: &str, with: Value) -> (bool, String) {
        let answer = self.mcp(
            key,
            "tools/call",
            json!({ "name": name, "arguments": with }),
        );
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap().to_string();
        (result["isError"] == true, text)
    }
}

#[test]
fn each_command_needs_a_right() {
    for (line, right) in [
        ("lists", Right::Look),
        ("help store", Right::Look),
        ("uses cue 1", Right::Look),
        ("patch", Right::Look),
        ("output", Right::Look),
        ("", Right::Play),
        ("g 2", Right::Play),
        ("run 1", Right::Play),
        ("blackout on", Right::Play),
        ("freeze off", Right::Play),
        ("store 1", Right::Change),
        ("cyan 20", Right::Change),
        ("nonsense", Right::Change),
        ("patch 1 4.1", Right::Change),
        ("undo", Right::Change),
        ("add 1 g", Right::Change),
        ("key F5 off", Right::Change),
    ] {
        assert_eq!(needs(line), Ok(right), "{line}");
    }
    for line in [
        "save",
        "save x.json",
        "open! x",
        "earlier 1 x",
        "q!",
        "plugin x values",
        "app x change",
        "output all artnet 10.0.0.5",
        " output  all sacn",
        "key F5 save x",
        "add 1 output 1 sacn",
        "insert 1 1 add 1 q!",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
}

#[test]
fn only_those_that_were_let_in() {
    let desk = Desk::new("apps let in");
    let key = desk.let_in("tool", "look");
    let me = |key: &str| desk.ask("GET /api/me", key, "", "");
    assert_eq!(me(&key), (200, json!({ "name": "tool", "may": "look" })));
    for wrong in ["", "x", &key[1..], &key.to_uppercase().replace('A', "B")] {
        assert_eq!(me(wrong).0, 401, "{wrong}");
        assert_eq!(desk.ask("POST /mcp", wrong, "", "{}").0, 401);
        assert_eq!(desk.ask("POST /api/run", wrong, "", "{}").0, 401);
        assert_eq!(desk.ask("GET /api/look", wrong, "", "").0, 401);
        assert_eq!(desk.ask("GET /api/actions", wrong, "", "").0, 401);
    }
    // A page from elsewhere, also with the key.
    let evil = "Origin: http://evil.example\r\n";
    assert_eq!(desk.ask("GET /api/me", &key, evil, "").0, 403);
    assert_eq!(desk.ask("POST /mcp", &key, evil, "{}").0, 403);
    // The key does not open the way of the control page.
    assert_eq!(desk.ask("POST /command", &key, "", "{}").0, 403);

    let say = |words: &str| tell(&mut desk.both.lock().unwrap().0, words);
    let new = say("tool key").1.unwrap();
    assert_eq!((me(&key).0, me(&new).0), (401, 200));
    say("all off");
    assert_eq!(me(&new).0, 401);
    say("all on");
    assert_eq!(say("tool play").1, None);
    assert_eq!(me(&new).1["may"], "play");

    // It is known after a restart, and only its user can read the keys.
    let file = home_of("apps let in").join("apps.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let (apps, wrong) = Apps::open(file.parent().unwrap());
    assert_eq!(wrong, None);
    let view = json!({ "on": true, "all": [{ "name": "tool", "may": "play" }] });
    assert_eq!(apps.view(), view);
    say("tool remove");
    assert_eq!(me(&new).0, 401);

    std::fs::write(&file, "{").unwrap();
    assert!(Apps::open(file.parent().unwrap()).1.is_some());
    assert_eq!(
        order("Tool look"),
        Some(Ok(Order::Let("tool".into(), Right::Look)))
    );
    assert!(order("a/b look").unwrap().is_err());
    assert_eq!(order("tool everything"), None);
}

fn home_of(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

#[test]
fn a_program_works_beside_the_user() {
    let desk = Desk::new("apps work");
    let key = desk.let_in("tool", "change");
    desk.say("f 5");
    let done = desk.run(&key, &["f 1 thru 4", "dimmer 80", "store 3"], "front");
    assert_eq!(done["error"], Value::Null, "{done}");
    assert_eq!(done["done"].as_array().unwrap().len(), 3);
    // It goes on with its own selection, and the user with theirs.
    desk.run(
        &key,
        &["cyan 10", "store 3", "name 3 Front", "clear"],
        "front",
    );
    let look = |path: &str| desk.ask(&format!("GET /api/look{path}"), &key, "", "").1;
    assert_eq!(look("/selection"), json!([5]));
    // Who is on the page is for the page alone.
    assert!(look("/users")["error"].is_string());
    assert_eq!(look("/cues/0/name"), "Front");
    assert_eq!(look("/show/cues/0/number"), "3");
    assert!(look("/nothing")["error"]
        .as_str()
        .unwrap()
        .contains("/nothing"));
    let last = look("/changes");
    assert_eq!(
        (&last["who"], &last["from"]),
        (&json!("Kim"), &json!("app tool"))
    );

    // One press takes back the whole task.
    desk.run(&key, &["f 1", "dimmer 5", "store 9"], "another");
    desk.say("undo");
    assert_eq!(look("/cues").as_array().unwrap().len(), 1);
    desk.say("undo");
    assert_eq!(look("/cues"), json!([]));

    // It stops at the first that fails.
    let done = desk.run(&key, &["f 1", "cyan much", "store 1"], "");
    assert_eq!(done["done"].as_array().unwrap().len(), 1);
    assert!(done["error"]
        .as_str()
        .unwrap()
        .starts_with("command 2 (cyan much): "));
    // And does nothing if one is not for it.
    let done = desk.run(&key, &["store 1", "save x.json"], "");
    assert_eq!(done["done"], json!([]));
    assert!(done["error"].as_str().unwrap().contains("only the user"));
    let body = json!({ "lines": ["x\u{0}"] }).to_string();
    assert_eq!(desk.ask("POST /api/run", &key, "", &body).0, 400);
    let many = vec!["lists"; 501];
    assert!(desk.run(&key, &many, "")["error"]
        .as_str()
        .unwrap()
        .contains("500"));
}

#[test]
fn those_who_may_less_do_less() {
    let desk = Desk::new("apps rights");
    for line in ["f 1", "dimmer 100", "store 1", "store 2", "clear"] {
        desk.say(line);
    }
    let (look, play) = (desk.let_in("eye", "look"), desk.let_in("remote", "play"));
    let error = |key: &str, line: &str| desk.run(key, &[line], "")["error"].clone();
    assert_eq!(error(&look, "lists"), Value::Null);
    assert!(error(&look, "g")
        .as_str()
        .unwrap()
        .contains("eye may only look"));
    assert_eq!(error(&play, "c 2"), Value::Null);
    assert!(error(&play, "store 3")
        .as_str()
        .unwrap()
        .contains("right to change"));
    // The list has what each can use.
    let count = |key: &str| {
        let all = desk.ask("GET /api/actions", key, "", "").1;
        all.as_array().unwrap().len()
    };
    let all = count(&desk.let_in("ai", "change"));
    assert!(count(&look) < count(&play) && count(&play) < all);
}

#[test]
fn ai_comes_over_mcp() {
    let desk = Desk::new("apps mcp");
    let key = desk.let_in("ai", "change");
    let hello = desk.mcp(
        &key,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    );
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    let newer = desk.mcp(
        &key,
        "initialize",
        json!({ "protocolVersion": "2099-01-01" }),
    );
    assert_eq!(newer["result"]["protocolVersion"], "2025-11-25");
    // It wants no answer.
    let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(desk.ask("POST /mcp", &key, "", note).0, 202);
    assert_eq!(desk.ask("GET /mcp", &key, "", "").0, 405);
    assert_eq!(desk.ask("POST /mcp", &key, "", "[]").0, 400);
    assert_eq!(desk.mcp(&key, "ping", json!({}))["result"], json!({}));
    assert_eq!(
        desk.mcp(&key, "prompts/list", json!({}))["error"]["code"],
        -32601
    );
    let wrong = desk.mcp(&key, "tools/call", json!({ "name": "fly" }));
    assert_eq!(wrong["error"]["code"], -32602);

    let tools = desk.mcp(&key, "tools/list", json!({}));
    let names = tools["result"]["tools"].as_array().unwrap().iter();
    let names: Vec<&str> = names.map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["actions", "look", "run"]);
    let (_, found) = desk.tool(&key, "actions", json!({ "find": "store" }));
    assert!(
        found.contains("store CUE: Store a cue (it takes"),
        "{found}"
    );
    assert!(!found.contains("blackout"));

    let work = json!({ "commands": ["f 1 thru 24", "dimmer 80", "store 1"], "task": "wash" });
    assert!(!desk.tool(&key, "run", work).0);
    let (wrong, text) = desk.tool(&key, "run", json!({ "commands": ["store"] }));
    assert!(wrong && text.contains("wrong use of store"), "{text}");
    // Not more than an AI can take in, but always where to go on.
    let (_, all) = desk.tool(&key, "look", json!({}));
    assert!(all.len() < 12_000, "{}", all.len());
    let all: Value = serde_json::from_str(&all).unwrap();
    assert_eq!(all["programmer"], 24);
    assert!(
        all["units"].as_str().unwrap().contains("a list of 24"),
        "{}",
        all["units"]
    );
    let (_, cue) = desk.tool(&key, "look", json!({ "path": "/cues/0" }));
    assert!(cue.contains("\"number\":\"1\""), "{cue}");
}
