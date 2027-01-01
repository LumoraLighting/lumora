//! The page on the network. Only loopback addresses are used, where 127.0.0.1
//! also stands for the address on the network. Nothing is sent.

use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use lumora_desk::apps::Right;
use lumora_desk::runner::Runner;
use lumora_desk::users::{order, Users};
use lumora_desk::web::{can_serve_at, serve_all_at, Call};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn tell(home: &Path, words: &str) -> Option<String> {
    let (users, _) = Users::open(home);
    users.order(order(words).unwrap().unwrap()).unwrap().1
}

struct Program {
    child: Child,
    home: PathBuf,
    /// The ports of the page at this computer and on the network.
    local: u16,
    network: u16,
    /// The keys of a user of each role.
    look: String,
    play: String,
    change: String,
    /// Kept while it runs.
    said: Lines<BufReader<ChildStdout>>,
    told: String,
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn program(name: &str) -> Program {
    program_with(name, &[])
}

fn program_with(name: &str, more: &[&str]) -> Program {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("web-{name}"));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let key = |role| tell(&home, &format!("add {role} {role}")).unwrap();
    let (look, play, change) = (key("look"), key("play"), key("change"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_lumora-play"))
        .env("LUMORA_HOME", &home)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .args(["--rig", "rigs/iforte-ltx-24", "--ui", "0"])
        .args(["--network", "127.0.0.1"])
        .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
        .args(more)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut told = String::new();
    let mut port = |start: &str| loop {
        let line = said.next().unwrap().unwrap();
        told += &line;
        if let Some(rest) = line.strip_prefix(start) {
            return rest.split('/').next().unwrap().parse().unwrap();
        }
    };
    let local = port("Control page: http://127.0.0.1:");
    let network = port("For users on the network: http://127.0.0.1:");
    assert!(told.contains("not encrypted"), "{told}");
    Program {
        child,
        home,
        local,
        network,
        look,
        play,
        change,
        said,
        told,
    }
}

/// The status and the body.
fn send(port: u16, request: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let out = String::from_utf8_lossy(&out);
    let status = out.split(' ').nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1;
    (status, body.to_string())
}

/// As the page asks. Without a body it is a `GET`.
fn request(port: u16, key: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let host = format!("127.0.0.1:{port}");
    let key = match key {
        "" => String::new(),
        key => format!("Authorization: Bearer {key}\r\n"),
    };
    let text = match body {
        None => format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{key}\r\n"),
        Some(body) => format!(
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n{key}\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    };
    send(port, &text)
}

fn answer(port: u16, key: &str, path: &str, body: Option<&str>) -> Value {
    let (status, text) = request(port, key, path, body);
    assert_eq!(status, 200, "{path}: {text}");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}: {text}"))
}

impl Program {
    fn state(&self) -> Value {
        answer(self.local, "", "/state", None)
    }

    fn get(&self, key: &str, path: &str) -> (u16, String) {
        request(self.network, key, path, None)
    }

    /// Commands from the network. The error, if there is one.
    fn run(&self, key: &str, lines: &[&str]) -> Option<String> {
        let body = json!({ "lines": lines }).to_string();
        let reply = answer(self.network, key, "/command", Some(&body));
        reply["error"].as_str().map(str::to_string)
    }

    /// Commands from the page at this computer, which can do all.
    fn here(&self, lines: &[&str]) {
        let body = json!({ "lines": lines }).to_string();
        let reply = answer(self.local, "", "/command", Some(&body));
        assert_eq!(reply["error"], Value::Null, "{lines:?}: {reply}");
    }
}

const GETS: [&str; 10] = [
    "/state",
    "/state?since=0",
    "/actions",
    "/changes",
    "/why/1",
    "/track/1/dimmer",
    "/programmer/1",
    "/mvr",
    "/shows",
    "/api/me",
];
const POSTS: [&str; 11] = [
    "/command",
    "/action",
    "/pages",
    "/variable",
    "/sync",
    "/part",
    "/mvr",
    "/gdtf",
    "/plugin?name=a.zip",
    "/api/run",
    "/mcp",
];

#[test]
fn a_key_is_needed_for_all_but_the_files_of_the_page() {
    let p = program("key");
    for key in [&p.look, &p.play, &p.change] {
        assert!(p.get(key, "/state").1.contains("\"units\""));
    }
    let wrong = "0".repeat(64);
    let longer = format!("{}0", p.change);
    let empty = r#"{"lines":["f 1"]}"#;
    for key in ["", &wrong, &longer, &p.change[1..]] {
        for path in GETS.into_iter().chain(["/", "/nothing"]) {
            let (status, body) = p.get(key, path);
            match path {
                "/" => assert_eq!(status, 200),
                _ => assert_eq!((status, &*body), (401, "401 Unauthorized"), "{path}"),
            }
        }
        for path in POSTS {
            let (status, _) = request(p.network, key, path, Some(empty));
            assert_eq!(status, 401, "{path}");
        }
    }
    // The key is not taken from the address.
    assert_eq!(p.get("", &format!("/state#key={}", p.change)).0, 401);
    assert_eq!(p.get("", &format!("/state?key={}", p.change)).0, 401);
    assert_eq!(p.state()["selection"], json!([]));
    for path in ["/common.js", "/canvas.js", "/theme.css"] {
        assert_eq!(p.get("", path).0, 200, "{path}");
    }

    // Gone at once, also for one that had asked before.
    tell(&p.home, "remove change");
    assert_eq!(p.get(&p.change, "/state").0, 401);
    assert_eq!(
        request(p.network, &p.change, "/command", Some(empty)).0,
        401
    );
    assert_eq!(p.get(&p.play, "/state").0, 200);
    assert_eq!(p.state()["selection"], json!([]));
}

#[test]
fn host_and_origin_are_checked_against_the_address() {
    let p = program("host");
    let port = p.network;
    let key = &p.change;
    let ask = |host: &str, more: &str| {
        let text = format!(
            "GET /state HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {key}\r\n{more}\r\n"
        );
        send(port, &text).0
    };
    let own = format!("127.0.0.1:{port}");
    assert_eq!(ask(&own, ""), 200);
    assert_eq!(ask(&own, &format!("Origin: http://{own}\r\n")), 200);
    assert_eq!(ask(&own, "Origin: http://evil.test\r\n"), 403);
    for host in [
        "evil.test",
        &format!("localhost:{port}"),
        &format!("127.0.0.1:{}", p.local),
        "127.0.0.1",
    ] {
        assert_eq!(ask(host, ""), 403, "{host}");
    }
    let body = r#"{"lines":["f 1"]}"#;
    for origin in ["", "Origin: http://evil.test\r\n"] {
        let text = format!(
            "POST /command HTTP/1.1\r\nHost: {own}\r\n{origin}Authorization: Bearer {key}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(send(port, &text).0, 403);
    }
    assert_eq!(p.state()["selection"], json!([]));
}

#[test]
fn each_role_does_no_more_than_it_may() {
    let mut p = program("roles");
    p.here(&["f 1", "dimmer 100", "store 1", "clear", "f none"]);
    p.here(&["output all artnet 127.0.0.1"]);
    let outputs = p.state()["outputs"].clone();
    let (look, play, change) = (p.look.clone(), p.play.clone(), p.change.clone());

    // Reading. Files and shows are for none of them, nor are other programs.
    for key in [&look, &play, &change] {
        for path in ["/actions", "/changes", "/why/1", "/programmer/1", "/mvr"] {
            assert_eq!(p.get(key, path).0, 200, "{path}");
        }
        assert!(p
            .get(key, "/shows")
            .1
            .contains("only the user at the computer"));
        assert_eq!(p.get(key, "/api/me").0, 403);
        assert_eq!(p.get(key, "/nothing").0, 403);
        for path in ["/part", "/mvr", "/gdtf", "/plugin?name=a.zip"] {
            let (status, body) = request(p.network, key, path, Some("{}"));
            assert_eq!(status, 200);
            assert!(body.contains("only the user at the computer"), "{body}");
        }
        for path in ["/api/run", "/mcp"] {
            assert_eq!(request(p.network, key, path, Some("{}")).0, 403, "{path}");
        }
        let (status, body) = p.get(key, "/part/any/thing");
        assert_eq!(status, 200);
        assert!(body.contains("not shown over the network"), "{body}");
    }
    let pages = json!({ "known": p.state()["pages"]["count"], "pages": [] }).to_string();
    for key in [&look, &play] {
        let level = r#"{"variable":1,"level":1}"#;
        let heard = r#"{"source":"midi","tempo":120,"beat":0,"within":4,"ago_us":0}"#;
        let line = r#"{"lines":["g"]}"#;
        for (path, body) in [
            ("/variable", level),
            ("/sync", heard),
            ("/action", line),
            ("/pages", &pages),
        ] {
            let reply = answer(p.network, key, path, Some(body));
            let error = reply["error"].as_str().unwrap();
            assert!(
                error.starts_with("this needs the right to change"),
                "{path}"
            );
        }
    }
    assert!(answer(p.network, &change, "/action", Some(r#"{"lines":["g"]}"#))[0].is_array());

    // Commands.
    let before = p.state();
    for line in ["", "g", "f 1", "store 2", "run 1", "master 50", "undo"] {
        let error = p.run(&look, &[line]).expect(line);
        assert!(error.contains("may only look"), "{error}");
    }
    assert_eq!(p.run(&look, &["why 1"]), None);
    assert_eq!(p.state()["edits"], before["edits"]);
    assert_eq!(p.state()["master"], before["master"]);

    assert_eq!(p.run(&play, &["g", "master 50"]), None);
    assert_eq!(p.state()["master"], 50.0);
    for line in ["f 1", "store 2", "dimmer 10", "undo", "record", "key T g"] {
        let error = p.run(&play, &[line]).expect(line);
        assert!(error.contains("may only play"), "{line}: {error}");
    }
    // Nothing is done if something cannot be.
    assert!(p.run(&play, &["master 10", "f 1"]).is_some());
    assert_eq!(p.state()["master"], 50.0);

    assert_eq!(p.run(&change, &["f 2", "dimmer 10", "store 2"]), None);
    for key in [&play, &change] {
        for line in [
            "save x.json",
            "open! x.json",
            "new! x.json",
            "earlier",
            "output all sacn",
            "output 1 off",
            "midi x on",
            "midi clock x",
            "sound input x",
            "sound follow 1 all",
            "osc on 9000",
            "app eve change",
            "app all off",
            "apps",
            "plugin x on",
            "plugins",
            "user add eve change",
            "user remove look",
            "users",
            "q!",
            "add 1 output all sacn",
            "key T user add eve change",
            "song 1 do open! x.json",
            "map cc:1:1 do output 1 off",
            "map cc:1:1 let go user add eve change",
        ] {
            assert!(p.run(key, &[line]).is_some(), "{line}");
        }
    }
    assert_eq!(p.state()["outputs"], outputs);
    assert_eq!(Users::open(&p.home).0.by_key(&look).unwrap().1, Right::Look);

    // A song and a macro do no more than the role.
    p.here(&["song add One", "song 1 do store 3"]);
    let error = p.run(&play, &["song go 1"]).unwrap();
    assert!(error.contains("right to change"), "{error}");
    p.here(&["record", "f 3", "macro Pick"]);
    assert_eq!(p.run(&play, &["run 1"]), None);
    assert!(p.run(&look, &["run 1"]).is_some());

    // Undo does not move where the light is sent: a user takes back only their
    // own, not what the computer chose after it.
    p.here(&["output all artnet 127.0.0.2"]);
    let sent = p.state()["outputs"].clone();
    for line in ["undo", "redo"] {
        assert_eq!(p.run(&change, &[line]), None, "{line}");
        assert_eq!(p.state()["outputs"], sent);
    }
    // Nor do they bring back what the computer took back.
    p.here(&["undo all", "undo all"]);
    let before = p.state();
    assert_ne!(before["outputs"], sent);
    let history = answer(p.local, "", "/changes", None);
    let error = p.run(&change, &["redo"]).unwrap();
    assert!(error.contains("you did yourself"), "{error}");
    assert_eq!(p.state()["outputs"], before["outputs"]);
    // Nothing was done and then taken back.
    assert_eq!(p.state()["edits"], before["edits"]);
    assert_eq!(answer(p.local, "", "/changes", None), history);
    assert_eq!(p.run(&change, &["f 1", "dimmer 3", "undo"]), None);
    // And what was said in the history says who.
    let changes = answer(p.local, "", "/changes", None).to_string();
    assert!(changes.contains(r#""who":"change""#), "{changes}");
    assert!(changes.contains(r#""from":"127.0.0.1""#), "{changes}");

    // No key was said.
    drop(p.child.stdin.take());
    for line in p.said.by_ref() {
        p.told += &line.unwrap();
    }
    for key in [&look, &play, &change] {
        assert!(!p.told.contains(key.as_str()));
    }
}

#[test]
fn a_button_cannot_be_given_more_than_the_role() {
    let p = program("buttons");
    let button = |x: i32, text: &str, line: &str| {
        json!({ "type": "button", "x": x, "y": 0, "w": 100, "h": 100, "text": text,
                "own": { "press": [[{ "text": line }]] } })
    };
    let save = |port: u16, key: &str, parts: Vec<Value>| {
        let known = p.state()["pages"]["count"].clone();
        let pages = json!([{ "id": "a", "name": "A", "parts": parts }]);
        let body = json!({ "known": known, "pages": pages }).to_string();
        answer(port, key, "/pages", Some(&body))["error"]
            .as_str()
            .map(str::to_string)
    };
    let own = button(0, "Open", "open! x.json");
    assert_eq!(save(p.local, "", vec![own.clone()]), None);
    let no = |parts| {
        let error = save(p.network, &p.change, parts).unwrap();
        assert!(error.contains("only the user"), "{error}");
    };
    for line in ["user add eve change", "output 1 off", "key T save x"] {
        no(vec![own.clone(), button(200, "Go", line)]);
    }
    // Not one like the user's under another name, nor one more of it.
    no(vec![button(0, "Go", "open! x.json")]);
    no(vec![own.clone(), button(200, "Open", "open! x.json")]);
    // The user's can be moved, and others made.
    let moved = button(200, "Open", "open! x.json");
    let go = button(0, "Go", "g");
    assert_eq!(save(p.network, &p.change, vec![moved, go]), None);
}

#[test]
fn what_waits_in_a_macro_is_no_more_than_for_an_input() {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in ["record", "f 1", "macro One"] {
        r.command(line, 0).unwrap();
    }
    // As a show file that was edited by hand can have it.
    for (step, wait) in [("output all sacn", false), ("user add eve change", true)] {
        let mut show: Value = serde_json::from_str(&r.show()).unwrap();
        let steps = show["macros"].to_string();
        let mut new = vec![json!([{ "text": step }])];
        if wait {
            new.insert(0, json!([{ "text": "wait 0.01" }]));
        }
        let steps = steps.replace(r#"[[{"text":"f 1"}]]"#, &json!(new).to_string());
        assert_ne!(steps, show["macros"].to_string(), "{}", show["macros"]);
        show["macros"] = serde_json::from_str(&steps).unwrap();
        let mut edited = Runner::load(PATCH, FIXTURES, PROFILE, &show.to_string(), 0).unwrap();
        let done = edited.work_as("Kim", "192.168.1.20", Right::Play, None, &["run 1".into()]);
        let wrong = match wait {
            false => vec![done.unwrap_err()],
            true => {
                done.unwrap();
                edited.go_on(Instant::now() + Duration::from_secs(1), 0)
            }
        };
        assert!(wrong[0].contains("cannot do this"), "{wrong:?}");
    }
}

/// The reply of a command from the network, or nothing if there were too many
/// connections and it was closed.
fn try_run(port: u16, key: &str, lines: &[&str]) -> Option<String> {
    let body = json!({ "lines": lines }).to_string();
    let host = format!("127.0.0.1:{port}");
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let text = format!(
        "POST /command HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
         Authorization: Bearer {key}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(text.as_bytes()).ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    let out = String::from_utf8_lossy(&out);
    Some(out.split_once("\r\n\r\n")?.1.to_string())
}

#[test]
fn a_flood_of_commands_leaves_the_page_at_this_computer_answering() {
    let p = program("flood");
    let many = vec!["why 1"; 101];
    let error = p.run(&p.look, &many).unwrap();
    assert!(error.contains("at most 100"), "{error}");

    let stop = AtomicBool::new(false);
    let replies = AtomicUsize::new(0);
    /// Stops the others also when an assertion fails, as the scope waits for
    /// them.
    struct Stop<'a>(&'a AtomicBool);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    std::thread::scope(|scope| {
        let _stop = Stop(&stop);
        for _ in 0..40 {
            scope.spawn(|| {
                // Short, so that each is soon done also on a busy machine.
                // How long the page here can wait is in the test below.
                let mut lines = vec!["why 1"; 9];
                lines.push("master 10");
                while !stop.load(Ordering::SeqCst) {
                    if let Some(reply) = try_run(p.network, &p.play, &lines) {
                        // Done or busy, and never left in the main loop.
                        assert!(!reply.contains("not answering"), "{reply}");
                        replies.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) || replies.load(Ordering::SeqCst) == 0 {
            assert!(started.elapsed() < Duration::from_secs(60), "no reply");
            p.here(&["master 77"]);
            assert!(p.state()["units"].is_array());
        }
    });
    // All have their answer, so nothing comes after this.
    p.here(&["master 77"]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(p.state()["master"], 77.0);
}

/// The page at this computer waits for no more than what of the network is in
/// the main loop, so this counts that. The test is the main loop here, and holds
/// the first request: how fast the machine is makes no difference.
#[test]
fn the_network_has_one_request_at_a_time_in_the_main_loop() {
    const OTHERS: usize = 8;
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("web-turn");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let key = tell(&home, "add Kim play").unwrap();
    let users = Users::open(&home).0;
    let local = TcpListener::bind("127.0.0.1:0").unwrap();
    let network = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = local.local_addr().unwrap().port();
    let port = network.local_addr().unwrap().port();

    /// How many requests of the network have come, and whether they may go on.
    type Gate = Arc<(AtomicUsize, AtomicBool)>;
    let gate = Gate::default();
    let inner = gate.clone();
    let handle = move |call| {
        if let Call::User { .. } = call {
            inner.0.fetch_add(1, Ordering::SeqCst);
            while !inner.1.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(json!({ "reply": "done" }))
    };
    serve_all_at(local, Some((network, users)), Instant::now, handle).unwrap();

    /// Lets them go on, also when an assertion fails.
    struct Open(Gate);
    impl Drop for Open {
        fn drop(&mut self) {
            self.0 .1.store(true, Ordering::SeqCst);
        }
    }
    let wait_for = |done: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let (arrived, refused) = (&gate.0, AtomicUsize::new(0));
    std::thread::scope(|scope| {
        let open = Open(gate.clone());
        let first = scope.spawn(|| try_run(port, &key, &["g"]));
        wait_for(&|| arrived.load(Ordering::SeqCst) == 1);
        for _ in 0..OTHERS {
            scope.spawn(|| {
                let reply = try_run(port, &key, &["g"]).unwrap_or_default();
                if reply.contains("Lumora is busy") {
                    refused.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
        // Each of the others is refused, or has come to the main loop too.
        wait_for(&|| refused.load(Ordering::SeqCst) + arrived.load(Ordering::SeqCst) > OTHERS);
        assert_eq!(arrived.load(Ordering::SeqCst), 1);
        // The page here needs no turn.
        let body = r#"{"lines":["g"]}"#;
        assert_eq!(answer(here, "", "/command", Some(body))["reply"], "done");
        assert_eq!(answer(here, "", "/state", None)["reply"], "done");
        drop(open);
        assert!(first.join().unwrap().unwrap().contains("done"));
    });
    // Those that were refused do not come later, and the next one has its turn.
    assert!(try_run(port, &key, &["g"]).unwrap().contains("done"));
    assert_eq!(arrived.load(Ordering::SeqCst), 2);
}

#[test]
fn an_origin_given_twice_is_refused() {
    let p = program("origin");
    for (port, path) in [(p.network, "/state"), (p.local, "/api/me")] {
        let text = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\n\
             Origin: http://evil.test\r\nOrigin: http://127.0.0.1:{port}\r\n\r\n",
            p.change
        );
        assert_eq!(send(port, &text).0, 403, "{path}");
    }
}

#[test]
fn the_network_cannot_keep_the_page_at_this_computer_waiting() {
    let p = program("many");
    let idle: Vec<_> = (0..50)
        .map(|_| TcpStream::connect(("127.0.0.1", p.network)).unwrap())
        .collect();
    let started = Instant::now();
    assert!(p.state()["units"].is_array());
    assert!(started.elapsed() < Duration::from_secs(2));
    // Those that say nothing are soon gone, though they stay open.
    std::thread::sleep(Duration::from_millis(3500));
    assert_eq!(p.get(&p.look, "/state").0, 200);
    drop(idle);
}

#[test]
fn only_one_address_can_be_served() {
    for (address, can) in [
        ("192.168.1.5", true),
        ("127.0.0.2", true),
        ("fe80::1", true),
        ("0.0.0.0", false),
        ("::", false),
        ("::ffff:0.0.0.0", false),
        ("224.0.0.1", false),
        ("239.255.0.1", false),
        ("ff02::1", false),
        ("255.255.255.255", false),
    ] {
        assert_eq!(
            can_serve_at(address.parse::<IpAddr>().unwrap()),
            can,
            "{address}"
        );
    }
    for args in [
        &["--ui", "0", "--network", "0.0.0.0"][..],
        &["--network", "127.0.0.1"],
    ] {
        let done = Command::new(env!("CARGO_BIN_EXE_lumora-play"))
            .args(["--cues", "none.json"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!done.status.success(), "{args:?}");
    }
}

/// The users that a state lists.
fn who(port: u16, key: &str) -> Value {
    answer(port, key, "/state", None)["users"].clone()
}

#[test]
fn a_user_appears_and_goes_by_the_clock() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("web-here");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let kim = tell(&home, "add Kim play").unwrap();
    let bo = tell(&home, "add Bo look").unwrap();

    let listen = || std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (local, network) = (listen(), listen());
    let port = local.local_addr().unwrap().port();
    let net = network.local_addr().unwrap().port();
    // The clock that the test sets, in milliseconds.
    let passed = Arc::new(AtomicU64::new(0));
    let asked = Arc::new(AtomicUsize::new(0));
    let broken = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let now = {
        let passed = passed.clone();
        move || start + Duration::from_millis(passed.load(Ordering::SeqCst))
    };
    let handle = {
        let (asked, broken) = (asked.clone(), broken.clone());
        move |_: Call| {
            asked.fetch_add(1, Ordering::SeqCst);
            match broken.load(Ordering::SeqCst) {
                true => Err("broken".to_string()),
                false => Ok(json!({ "programmers": [
                    { "number": 1, "name": "Kim", "user": null },
                    { "number": 2, "name": "Kim 2", "user": "Kim" },
                ] })),
            }
        }
    };
    let users = Users::open(&home).0;
    serve_all_at(local, Some((network, users)), now, handle).unwrap();
    let pass = |ms| passed.fetch_add(ms, Ordering::SeqCst);
    let since =
        |port, key: &str, known: &Value| answer(port, key, &format!("/state?since={known}"), None);

    let desk = since(port, "", &json!(0));
    assert_eq!(desk["whole"]["users"], json!([]));
    // Neither a wrong key, nor what is refused, nor a state that cannot be had.
    assert_eq!(request(net, &"0".repeat(64), "/state", None).0, 401);
    assert!(answer(net, &kim, "/shows", None)["error"].is_string());
    broken.store(true, Ordering::SeqCst);
    assert_eq!(answer(net, &kim, "/state", None)["error"], "broken");
    assert_eq!(answer(net, &kim, "/state?since=0", None)["error"], "broken");
    broken.store(false, Ordering::SeqCst);
    assert_eq!(who(port, ""), json!([]));

    let first = since(net, &kim, &json!(0));
    let kim_here = json!({ "name": "Kim", "role": "play", "programmer": 2 });
    assert_eq!(first["whole"]["users"], json!([kim_here]));
    let desk = since(port, "", &desk["count"]);
    assert_eq!(desk["set"]["users"], json!([kim_here]));

    // Bo has no programmer. Kim's page sees that he came.
    let bo_here = json!({ "name": "Bo", "role": "look", "programmer": null });
    assert_eq!(who(net, &bo), json!([bo_here, kim_here]));
    let second = since(net, &kim, &first["count"]);
    assert_eq!(second["set"]["users"], json!([bo_here, kim_here]));

    // An answer from a state that was kept counts as asking too.
    let mut count = second["count"].clone();
    let cached = (0..100).any(|_| {
        pass(6_000);
        let before = asked.load(Ordering::SeqCst);
        count = since(net, &kim, &count)["count"].clone();
        count = since(net, &kim, &count)["count"].clone();
        asked.load(Ordering::SeqCst) < before + 2
    });
    assert!(cached);
    // Bo has not asked for ten seconds or more by now.
    pass(4_000);
    assert_eq!(who(port, ""), json!([kim_here]));
    pass(5_999);
    assert_eq!(who(port, ""), json!([kim_here]));
    let desk = since(port, "", &json!(0));
    assert_eq!(desk["whole"]["users"], json!([kim_here]));
    pass(1);
    let desk = since(port, "", &desk["count"]);
    assert_eq!(desk["set"]["users"], json!([]));

    // One who is removed goes at once, also from a state that was kept.
    assert_eq!(who(net, &bo), json!([bo_here]));
    let desk = since(port, "", &desk["count"]);
    assert_eq!(desk["set"]["users"], json!([bo_here]));
    tell(&home, "remove Bo");
    let desk = since(port, "", &desk["count"]);
    assert_eq!(desk["set"]["users"], json!([]));
}

#[test]
fn the_state_says_who_is_here_and_in_which_programmer() {
    let p = program("who");
    assert_eq!(p.state()["users"], json!([]));
    let here = |name: &str, programmer: Value| json!({ "name": name, "role": name, "programmer": programmer });
    let joined = json!([here("change", Value::Null)]);
    assert_eq!(who(p.network, &p.change), joined);
    assert_eq!(p.run(&p.change, &["f 1"]), None);
    let state = p.state();
    let programmers = state["programmers"].as_array().unwrap();
    let theirs = programmers.iter().find(|h| h["user"] == "change").unwrap();
    let number = theirs["number"].clone();
    assert_eq!(state["users"], json!([here("change", number)]));
    let text = state["users"].to_string();
    assert!(
        !text.contains(&p.change) && !text.contains("127.0.0.1"),
        "{text}"
    );
    // Commands alone are not a page that asks.
    assert_eq!(p.run(&p.play, &["why 1"]), None);
    assert_eq!(p.state()["users"].as_array().unwrap().len(), 1);
    p.here(&["user remove change"]);
    assert_eq!(p.state()["users"], json!([]));
}

#[test]
fn the_page_learns_the_network_address_and_who_asks_but_no_keys() {
    let p = program("page");
    let address = format!("127.0.0.1:{}", p.network);
    let state = p.state();
    assert_eq!(state["network"], json!(address));
    assert_eq!(state["you"], Value::Null);
    for (role, key) in [("look", &p.look), ("play", &p.play), ("change", &p.change)] {
        let state = answer(p.network, key, "/state", None);
        assert_eq!(state["you"], json!({ "name": role, "role": role }));
        assert_eq!(state["network"], json!(address));
    }

    // What the part for users sends from the page at this computer.
    let ask = |line: &str| {
        let body = json!({ "lines": [line] }).to_string();
        answer(p.local, "", "/command", Some(&body))
    };
    let added = ask("user add Anna Maria change");
    let key = added["key"].as_str().unwrap().to_string();
    assert_eq!(
        answer(p.network, &key, "/state", None)["you"]["name"],
        "Anna Maria"
    );
    let listed = ask("users");
    assert_eq!(listed["key"], Value::Null);
    let lines = listed["reply"].as_str().unwrap();
    assert!(
        lines.lines().any(|l| l == "Anna Maria: may change"),
        "{lines}"
    );
    p.here(&["f 1", "dimmer 10"]);
    assert_eq!(ask("programmer give 1 Anna Maria")["error"], Value::Null);
    let said = [
        lines.to_string(),
        p.state().to_string(),
        answer(p.local, "", "/changes", None).to_string(),
    ];
    for text in said {
        assert!(!text.contains(&key), "{text}");
    }
}

/// The limits and the locks in a state.
fn limits_and_locks(state: &Value) -> (Value, Value) {
    (state["limits"].clone(), state["locks"].clone())
}

#[test]
fn the_state_has_the_limits_and_what_others_have() {
    let p = program("limits");
    let users = |key: &str| answer(p.network, key, "/state", None);
    p.here(&["f 1", "group 1 Front, left", "dimmer 50", "store 1"]);
    assert_eq!(limits_and_locks(&p.state()).0, json!([]));
    p.here(&[r#"user "change" units 1"#]);
    p.here(&[r#"user "change" attributes dimmer"#]);
    p.here(&[r#"user "play" lists 1"#]);

    // At this computer the limits of all, and for a user only their own.
    let state = p.state();
    let group = state["groups"][0]["id"].clone();
    let list = state["lists"][0]["id"].clone();
    let change =
        json!({ "name": "change", "units": [group], "attributes": ["dimmer"], "lists": null });
    let play = json!({ "name": "play", "units": null, "attributes": null, "lists": [list] });
    assert_eq!(state["limits"], json!([play, change]));
    assert_eq!(users(&p.change)["limits"], json!([change]));
    assert_eq!(users(&p.play)["limits"], json!([play]));
    assert_eq!(users(&p.look)["limits"], json!([]));

    // What was just stored is the desk's, which only others are told.
    p.here(&["lock list 1"]);
    assert_eq!(p.state()["locks"], json!([]));
    let held = users(&p.change)["locks"].clone();
    let by = "the person at the computer";
    let has = |all: &Value| {
        all.as_array()
            .unwrap()
            .iter()
            .any(|h| h["by"] == by && h["open"] == "unlock list 1")
    };
    assert!(has(&held), "{held}");

    // Refused commands from the network change nothing.
    let before = (p.state(), users(&p.change));
    for line in [
        "user change units all",
        r#"user "play" lists all"#,
        "unlock list 1",
    ] {
        assert!(p.run(&p.change, &[line]).is_some(), "{line}");
    }
    // Of a request with a part that is not allowed, nothing is done.
    assert!(p
        .run(&p.change, &["f 1", "dimmer 80", "record 2 1"])
        .is_some());
    let after = (p.state(), users(&p.change));
    for part in ["limits", "locks", "lists", "groups"] {
        assert_eq!(after.0[part], before.0[part], "{part}");
        assert_eq!(after.1[part], before.1[part], "{part}");
    }

    // What a user has is marked with their name, and is opened here.
    p.here(&["unlock list 1", "unlock group 1", "user change units all"]);
    p.here(&["user change attributes all"]);
    assert_eq!(p.run(&p.change, &["lock group 1"]).as_deref(), None);
    let held = p.state()["locks"].clone();
    let theirs = held
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["by"] == "change")
        .unwrap()
        .clone();
    assert_eq!(theirs["open"], "unlock group 1");
    let own = users(&p.change)["locks"].clone();
    assert!(
        own.as_array().unwrap().iter().all(|h| h["by"] != "change"),
        "{own}"
    );
    p.here(&[theirs["open"].as_str().unwrap()]);
    let held = p.state()["locks"].clone();
    assert!(
        held.as_array().unwrap().iter().all(|h| h["by"] != "change"),
        "{held}"
    );

    // Other programs get neither.
    let added = answer(
        p.local,
        "",
        "/command",
        Some(r#"{"lines":["app tool look"]}"#),
    );
    let key = added["key"].as_str().unwrap();
    let look = answer(p.local, key, "/api/look", None).to_string();
    assert!(
        !look.contains("\"limits\"") && !look.contains("\"locks\""),
        "{look}"
    );

    // Unknown limits are not none.
    std::fs::write(p.home.join("users.json"), "damaged").unwrap();
    assert_eq!(p.state()["limits"], Value::Null);
}

/// A made-up show with 200 groups of twelve units, and 500 cues that each
/// refer to two of them.
fn big_show() -> String {
    let unit = |i: usize| format!("iforte-ltx-{:02}", i % 24 + 1);
    let mut groups = serde_json::Map::new();
    let mut about = serde_json::Map::new();
    for g in 1..=200 {
        let holds: Vec<_> = (g..g + 12).map(unit).collect();
        groups.insert(format!("group-{g}"), json!(holds));
        let named = json!({ "name": format!("Group {g}"), "number": g });
        about.insert(format!("group-{g}"), named);
    }
    let mut cues = Vec::new();
    let mut rules = serde_json::Map::new();
    let mut at = serde_json::Map::new();
    for c in 1..=500 {
        let mut changes = Vec::new();
        let mut ids = Vec::new();
        for (half, attribute) in ["dimmer", "pan"].into_iter().enumerate() {
            let id = format!("recipe-{:020}", c * 2 - 1 + half);
            let g = (c + half * 100) % 200 + 1;
            let value = c * 100;
            let rule = json!({ "attribute": attribute, "group": format!("group-{g}"),
                "value": { "constant": value } });
            rules.insert(id.clone(), rule);
            for fixture in (g..g + 12).map(unit) {
                changes.push(json!({ "attribute": attribute, "fixture": fixture,
                    "preset": id, "value": value }));
            }
            ids.push(id);
        }
        let order = |c: &Value| (c["fixture"].to_string(), c["attribute"].to_string());
        changes.sort_by_key(order);
        cues.push(json!({ "block": false, "changes": changes,
            "id": format!("cue-{c}"), "number": c.to_string() }));
        at.insert(format!("cue-{c}"), json!(ids));
    }
    json!({
        "cues": cues,
        "groups": groups,
        "presets": {},
        "objects": { "groups": { "about": about } },
        "group_recipes": { "cues": { "1": at }, "made": 1000, "presets": {},
            "rules": rules, "shields": {} },
    })
    .to_string()
}

#[test]
fn sheets_asked_all_the_time_do_not_hold_up_a_command() {
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("web-big-show.json");
    std::fs::write(&file, big_show()).unwrap();
    let p = program_with("sheets", &["--cues", file.to_str().unwrap()]);
    let port = p.local;
    let sheet = move || answer(port, "", "/sheet/groups/1/4", None);
    assert_eq!(
        answer(port, "", "/sheet/features/1/500", None)["cue"],
        "500"
    );
    let (status, data) = p.get(&p.look, "/sheet/features");
    assert_eq!(status, 200);
    assert!(data.contains("\"features\""));
    // A user on the network has a selection of their own.
    p.here(&["f 1"]);
    let selected = |text: &str| {
        let page: Value = serde_json::from_str(text).unwrap();
        page["rows"][0]["selected"].clone()
    };
    let (_, here) = request(port, "", "/sheet/features", None);
    assert_eq!(selected(&here), true);
    assert_eq!(selected(&p.get(&p.look, "/sheet/features").1), false);
    let started = Instant::now();
    assert_eq!(sheet()["total"], 1000);
    let one_sheet = started.elapsed();
    // Also for a user on the network, whose turn does not wait for it.
    let (status, text) = p.get(&p.look, "/sheet/groups/1");
    assert_eq!(status, 200, "{text}");
    assert!(text.contains("\"total\":1000"), "{text}");

    // The group sheet and the feature sheets one after the other, as they are
    // made one at a time: the slow group sheet would let few others through.
    let groups = [("/sheet/groups/1/4", "\"total\":1000")];
    let features = [
        ("/sheet/features/1/500", "\"cue\":\"500\""),
        ("/sheet/features", "\"features\""),
        ("/sheet/features", "\"features\""),
    ];
    for asked in [&groups[..], &features[..]] {
        let stop = AtomicBool::new(false);
        // Each sheet that was answered, so that none is only refused.
        let sheets: Vec<_> = asked.iter().map(|_| AtomicUsize::new(0)).collect();
        let mut times = Vec::new();
        /// Stops the others also when an assertion fails.
        struct Stop<'a>(&'a AtomicBool);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        std::thread::scope(|scope| {
            let _stop = Stop(&stop);
            // Two or more ask, so that one is always waiting.
            for (&(path, part), sheets) in asked.iter().chain(asked).zip(sheets.iter().cycle()) {
                let stop = &stop;
                scope.spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let (_, got) = request(port, "", path, None);
                        if got.contains(part) {
                            sheets.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
            p.here(&["f 1"]);
            let started = Instant::now();
            let few = || sheets.iter().any(|n| n.load(Ordering::SeqCst) < 5);
            while times.len() < 40 || few() {
                assert!(started.elapsed() < Duration::from_secs(60), "no sheets");
                // It changes the programmer, so the next sheet needs a new copy.
                p.here(&[&format!("dimmer {}", times.len() % 90 + 1)]);
                // At different places in the making of a sheet.
                std::thread::sleep(Duration::from_millis(7 + times.len() as u64 % 40));
                // GO. It is quick by itself, so this is mostly the waiting.
                let asked = Instant::now();
                p.here(&["g"]);
                times.push(asked.elapsed());
            }
        });
        times.sort();
        let (median, most) = (times[times.len() / 2], times[times.len() - 1]);
        let late = times[times.len() * 3 / 4];
        println!(
            "one sheet {one_sheet:?}, GO: median {median:?}, 3/4 within {late:?}, most {most:?}"
        );
        // Not all of them, as a busy machine can hold up any one.
        assert!(late < Duration::from_millis(50), "{asked:?}: {times:?}");
    }
}
