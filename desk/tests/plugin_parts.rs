//! Parts that plugins have on the canvas. Frames go to a socket on this computer
//! only.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

mod common;
use common::{Desk, Stage, DIMMER};

/// Sets the dimmer of unit 1 to what its part says, and shows it that.
const PROGRAM: &str = r#"
import json, os, socket, time
address = json.loads(os.environ["LUMORA_ENGINE"])
c = socket.create_connection(("127.0.0.1", address["port"]))
lines = c.makefile()
def say(m):
    c.sendall((json.dumps(m) + "\n").encode())
    return json.loads(lines.readline())
say({"lumora": 9, "key": address["key"]})
print(say({"Show": "x" * 70000}), flush=True)
while True:
    level = say({"Ask": "Settings"})["Ok"]["Settings"].get("level", 0)
    say({"Set": {"values": [["iforte-ltx-01", "dimmer", level * 256]]}})
    say({"Show": {"level": level}})
    time.sleep(0.02)
"#;

const PARTS: &str = r#"{
    "level": {"name": "Level", "about": "How bright", "page": "level.html", "size": [200, 100]},
    "link": {"name": "Link", "page": "link.html", "size": [200, 100]}
}"#;

struct Page {
    host: String,
}

impl Page {
    fn open(desk: &mut Desk) -> Page {
        let out = desk.until("Control page: http://");
        let host = out.split("Control page: http://").nth(1).unwrap();
        let host = host.split('/').next().unwrap().to_string();
        Page { host }
    }

    fn ask(&self, request: &str) -> String {
        let mut s = TcpStream::connect(&self.host).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn get(&self, path: &str) -> String {
        self.ask(&format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n",
            self.host
        ))
    }

    fn wish_from(&self, origin: &str, body: Value) -> String {
        let body = body.to_string();
        self.ask(&format!(
            "POST /part HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n{body}",
            self.host,
            body.len()
        ))
    }

    fn wish(&self, body: Value) -> String {
        self.wish_from(&format!("http://{}", self.host), body)
    }

    fn state(&self) -> Value {
        let reply = self.get("/state");
        serde_json::from_str(reply.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    fn wait_for(&self, fits: impl Fn(&Value) -> bool) {
        let start = Instant::now();
        while !fits(&self.state()) {
            assert!(start.elapsed() < Duration::from_secs(10), "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn install(stage: &Stage, parts: &str) {
    let folder = stage.home.join("plugins/lit");
    std::fs::create_dir_all(&folder).unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write(
        "plugin.json",
        &format!(r#"{{"run":["python3","p.py"],"may":["values"],"parts":{parts}}}"#),
    );
    write("p.py", PROGRAM);
    write("level.html", "<p>my page</p>");
    std::fs::write(stage.home.join("secret.html"), "secret").unwrap();
    let link = folder.join("link.html");
    if !link.exists() {
        std::os::unix::fs::symlink(stage.home.join("secret.html"), link).unwrap();
    }
}

fn open(stage: &Stage) -> (Desk, Page) {
    let mut c = stage.send("a.json");
    c.args(["--ui", "0"]);
    let mut desk = Desk::open(c);
    let page = Page::open(&mut desk);
    (desk, page)
}

#[test]
fn a_part_and_its_program_reach_each_other() {
    let stage = Stage::new("part");
    install(&stage, PARTS);
    let (mut desk, page) = open(&stage);
    // Nothing of a plugin that is off is shown or listened to.
    assert!(page.get("/part/lit/level").contains(" 404 "));
    assert!(page
        .wish(json!({"plugin": "lit", "set": {"level": 1}}))
        .contains("is off"));
    assert_eq!(page.state()["parts"], json!({}));
    desk.say("plugin lit on\n");
    desk.until("lit is on");

    let html = page.get("/part/lit/level");
    assert!(html.ends_with("<p>my page</p>"), "{html}");
    assert!(html.contains("sandbox allow-scripts allow-forms; default-src 'none'"));
    assert!(html.contains(&format!("frame-ancestors http://{}", page.host)));
    for other in ["link", "none", "../lit/level", "level.html"] {
        assert!(page.get(&format!("/part/lit/{other}")).contains(" 404 "));
    }

    let wish = |level: Value| page.wish(json!({"plugin": "lit", "set": {"level": level}}));
    assert!(wish(json!(0x40)).ends_with("{}"));
    stage.wait_for(DIMMER, 0x40);
    page.wait_for(|s| {
        s["parts"]["lit"] == json!({"settings": {"level": 64}, "shows": {"level": 64}})
    });
    let log = std::fs::read_to_string(stage.home.join("plugins/lit.log")).unwrap();
    assert!(log.contains("at most 65536 bytes"), "{log}");

    // It has the rights of its plugin, and it is asked for by the canvas only.
    for (act, why) in [
        (json!("Go"), "needs the right play"),
        (json!({"Master": 0}), "needs the right master"),
        (json!("Stop"), "only the desk"),
        (json!("Dance"), "unknown variant"),
    ] {
        let reply = page.wish(json!({"plugin": "lit", "do": act}));
        assert!(reply.contains(why), "{reply}");
    }
    let body = json!({"plugin": "lit", "set": {"level": 9}});
    for origin in ["null", "http://example.com"] {
        assert!(page.wish_from(origin, body.clone()).contains(" 403 "));
    }
    assert!(page
        .wish(json!({"plugin": "none", "set": {"a": 1}}))
        .contains("is off"));
    assert!(page.wish(json!({"set": {"a": 1}})).contains(" 400 "));
    assert!(wish(json!("x".repeat(9_000))).contains("longer than"));
    assert_eq!(
        page.state()["parts"]["lit"]["settings"],
        json!({"level": 64})
    );

    // Session-local keys are visible to the plugin but never saved/restored.
    assert!(page
        .wish(json!({"plugin": "lit", "set": {"_session_test": 42}}))
        .ends_with("{}"));
    assert_eq!(
        page.state()["parts"]["lit"]["settings"]["_session_test"],
        42
    );

    // They are kept when the desk is lost, and saved in the show. Undo is for light.
    desk.say("f 2\ndimmer 10\n");
    desk.until("dimmer 10");
    desk.say("undo\nsave\n");
    desk.until("saved");
    assert!(wish(json!(0x50)).ends_with("{}"));
    stage.wait_for(DIMMER, 0x50);
    std::thread::sleep(Duration::from_millis(2500));
    desk.child.kill().unwrap();
    drop(desk);
    let (mut desk, page) = open(&stage);
    page.wait_for(|s| s["parts"]["lit"]["settings"] == json!({"level": 0x50}));
    stage.wait_for(DIMMER, 0x50);
    // One that is null goes.
    page.wish(json!({"plugin": "lit", "set": {"level": null}}));
    stage.wait_for(DIMMER, 0);
    desk.say("q!\n");
    assert!(desk.child.wait().unwrap().success());

    // What was saved is there from the start.
    let show = std::fs::read_to_string(stage.home.join("a.json")).unwrap();
    assert!(show.contains(r#""plugins":{"lit":{"level":64}}"#), "{show}");
    let (mut desk, _) = open(&stage);
    stage.wait_for(DIMMER, 0x40);
    desk.say("q!\n");
    assert!(desk.child.wait().unwrap().success());
}

#[test]
fn parts_that_do_not_fit_are_refused() {
    let stage = Stage::new("part bad");
    let part = |id: &str, name: &str, page: &str, size: &str| {
        format!(r#"{{"{id}":{{"name":"{name}","page":"{page}","size":{size}}}}}"#)
    };
    for (parts, why) in [
        (part("A b", "A", "a.html", "[100,100]"), "needs an id"),
        (part("a", " ", "a.html", "[100,100]"), "needs a name"),
        (part("a", "A", "../a.html", "[100,100]"), "must be an .html"),
        (part("a", "A", "/a.html", "[100,100]"), "must be an .html"),
        (part("a", "A", "a.txt", "[100,100]"), "must be an .html"),
        (part("a", "A", "a.html", "[100,9]"), "from 40 to 2000"),
        ("[]".into(), "parts: "),
        (
            part(
                "a",
                "A",
                "a.html",
                r#"[99,99],"choose":[{"id":"x","type":"file","name":"X"}]"#,
            ),
            "unknown variant",
        ),
        (
            part(
                "a",
                "A",
                "a.html",
                r#"[99,99],"choose":[{"id":"x","type":"cue","name":" "}]"#,
            ),
            "choose of the part",
        ),
        (
            part(
                "a",
                "A",
                "a.html",
                r#"[99,99],"choose":[{"id":"x","type":"cue","name":"X"},{"id":"x","type":"text","name":"Y"}]"#,
            ),
            "choose of the part",
        ),
    ] {
        install(&stage, &parts);
        let mut desk = Desk::open(stage.play("a.json", &[]));
        desk.say("plugin lit on\nplugins\n");
        let out = desk.until("turn an installed one");
        assert!(
            out.contains(why) && out.contains("lit: off"),
            "{why}: {out}"
        );
        desk.say("q!\n");
        desk.child.wait().unwrap();
    }
}
