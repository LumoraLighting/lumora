//! Plugins from .zip files. Frames go to a socket on this computer only.
#![cfg(unix)]

use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use lumora_desk::package::Package;
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

mod common;
use common::{Desk, Stage, DIMMER};

const LOOK: &str = r#"{"about":"Looks.","may":[]}"#;

fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        let mode = if name.ends_with(".sh") { 0o755 } else { 0o600 };
        let options = SimpleFileOptions::default().unix_permissions(mode);
        zip.start_file(*name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn problem(file: &[u8]) -> String {
    match Package::open(file, "called") {
        Ok(p) => panic!("{} was taken", p.name),
        Err(e) => e,
    }
}

fn text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

#[test]
fn a_file_becomes_a_folder() {
    let stage = Stage::new("unpack");
    let file = zipped(&[
        ("__MACOSX/My Look/._plugin.json", "x"),
        ("My Look/.DS_Store", "x"),
        ("My Look/plugin.json", LOOK),
        ("My Look/run.sh", "echo"),
        ("My Look/sub/plugin.json", "inside"),
        ("beside.txt", "x"),
    ]);
    let mut package = Package::open(&file, "called").unwrap();
    assert_eq!(package.name, "my-look");
    let to = stage.home.join("out");
    package.unpack(&to).unwrap();
    let mut names: Vec<_> = std::fs::read_dir(&to)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["plugin.json", "run.sh", "sub"]);
    assert_eq!(text(&to.join("sub/plugin.json")), "inside");
    let mode = |f: &str| to.join(f).metadata().unwrap().permissions().mode() & 0o111;
    assert_ne!(mode("run.sh"), 0);
    assert_eq!(mode("plugin.json"), 0);
    // Never over something that is there.
    assert!(package.unpack(&to).is_err());

    // Without a folder around it, the file has the name.
    let file = zipped(&[("plugin.json", LOOK), ("other/plugin.json", "x")]);
    assert_eq!(Package::open(&file, "called").unwrap().name, "called");
    assert!(Package::open(&file, "").is_err());
}

#[test]
fn bad_files_are_refused() {
    assert!(problem(b"").contains("not a .zip"));
    assert!(problem(b"PK\x03\x04 and more").contains("not a .zip"));
    assert!(problem(&zipped(&[("a/b/plugin.json", LOOK)])).contains("no plugin.json"));
    assert!(problem(&zipped(&[("a/plugin.json", "{")])).contains("cannot be used"));
    let newer = r#"{"may":[],"wants":1}"#;
    assert!(problem(&zipped(&[("a/plugin.json", newer)])).contains("newer Lumora"));
    let two = [("a/plugin.json", LOOK), ("b/plugin.json", LOOK)];
    assert!(problem(&zipped(&two)).contains("several"));
    let part = r#"{"may":[],"parts":{"p":{"name":"P","page":"p.html","size":[99,99]}}}"#;
    assert!(problem(&zipped(&[("a/plugin.json", part)])).contains("p.html"));
    let mix = |id: &str, formula: &str| {
        let way =
            format!(r#"{{"may":[],"mixes":{{"{id}":{{"name":"M","formula":"{formula}"}}}}}}"#);
        zipped(&[("a/plugin.json", &way)])
    };
    assert!(Package::open(&mix("m", "under * own"), "called").is_ok());
    assert!(problem(&mix("m", "under *")).contains("the mix m: something is missing"));
    assert!(problem(&mix("M M", "own")).contains("needs an id"));
    for bad in [
        "../out",
        "a/../../out",
        "/etc/out",
        "a//out",
        "a\\out",
        "C:/out",
        "a/./out",
        "a/out.",
        "a/\u{7}",
    ] {
        let e = problem(&zipped(&[("a/plugin.json", LOOK), (bad, "x")]));
        assert!(e.contains("because of the name"), "{bad} {e}");
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    zip.start_file("a/plugin.json", options).unwrap();
    zip.write_all(LOOK.as_bytes()).unwrap();
    zip.add_symlink("a/link", "/etc", options).unwrap();
    let e = problem(&zip.finish().unwrap().into_inner());
    assert!(e.contains("is a link"), "{e}");

    // One that says it is damaged halfway leaves an error, not a panic.
    let long = "0123456789".repeat(999);
    let good = zipped(&[("a/plugin.json", LOOK), ("a/long.txt", &long)]);
    let stage = Stage::new("damaged");
    for i in 0..good.len() {
        let mut file = good.clone();
        file[i] ^= 0x55;
        if let Ok(mut p) = Package::open(&file, "called") {
            let to = stage.home.join(i.to_string());
            let _ = p.unpack(&to);
        }
        let _ = Package::open(&good[..i], "called");
    }
    let only = |f: std::fs::DirEntry| f.file_name().to_string_lossy().parse::<usize>().is_ok();
    assert!(std::fs::read_dir(&stage.home).unwrap().flatten().all(only));
}

/// Holds the dimmer of unit 1 at LEVEL.
const PROGRAM: &str = r#"
import json, os, socket
address = json.loads(os.environ["LUMORA_ENGINE"])
c = socket.create_connection(("127.0.0.1", address["port"]))
lines = c.makefile()
def say(m):
    c.sendall((json.dumps(m) + "\n").encode())
    return json.loads(lines.readline())
say({"lumora": 9, "key": address["key"]})
say({"Set": {"values": [["iforte-ltx-01", "dimmer", LEVEL * 257]]}})
lines.readline()
"#;

fn holds(level: u8) -> Vec<u8> {
    let about = r#"{"about":"Holds.","run":["python3","p.py"],"may":["values"]}"#;
    let program = PROGRAM.replace("LEVEL", &level.to_string());
    zipped(&[("hold/plugin.json", about), ("hold/p.py", &program)])
}

struct Page(String);

impl Page {
    fn open(desk: &mut Desk) -> Page {
        let out = desk.until("Control page: http://");
        let host = out.split("Control page: http://").nth(1).unwrap();
        Page(host.split('/').next().unwrap().to_string())
    }

    fn send(&self, origin: &str, path: &str, body: &[u8]) -> String {
        let mut s = TcpStream::connect(&self.0).unwrap();
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Length: {}\r\n\r\n",
            self.0,
            body.len()
        );
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn post(&self, path: &str, body: &[u8]) -> Value {
        let out = self.send(&format!("http://{}", self.0), path, body);
        serde_json::from_str(out.split_once("\r\n\r\n").unwrap().1).expect(&out)
    }

    fn run(&self, line: &str) -> Value {
        self.post(
            "/command",
            json!({ "lines": [line] }).to_string().as_bytes(),
        )
    }
}

#[test]
fn a_plugin_is_installed_replaced_and_removed() {
    let stage = Stage::new("install");
    let mut c = stage.send("a.json");
    c.args(["--ui", "0"]);
    let mut desk = Desk::open(c);
    let page = Page::open(&mut desk);
    let own = stage.home.join("plugins");

    // Looking changes nothing.
    let found = page.post("/plugin?name=x", &holds(200));
    assert_eq!(found["name"], "hold");
    assert_eq!(found["what"]["run"], json!(["python3", "p.py"]));
    assert_eq!(found["what"]["may"], json!(["values"]));
    assert_eq!(found["there"], json!({ "before": null, "on": false }));
    assert!(!own.join("hold").exists());
    // Nor does a page from elsewhere, or a part of a plugin.
    for origin in ["http://example.com", "null"] {
        let out = page.send(origin, "/plugin?name=x&install", &holds(200));
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
    }
    assert!(!own.join("hold").exists());

    let done = page.post("/plugin?name=x&install", &holds(200));
    assert!(
        done["reply"].as_str().unwrap().contains("hold is on"),
        "{done}"
    );
    stage.wait_for(DIMMER, 200);

    // Another version takes its place, and the first is kept.
    let found = page.post("/plugin?name=x", &holds(90));
    assert_eq!(found["there"]["on"], true);
    assert_eq!(found["there"]["before"]["may"], json!(["values"]));
    let done = page.post("/plugin?name=x&install", &holds(90));
    assert!(
        done["reply"].as_str().unwrap().contains("hold.old1"),
        "{done}"
    );
    stage.wait_for(DIMMER, 90);
    assert!(text(&own.join("hold.old1/p.py")).contains("200 * 257"));
    assert!(text(&own.join("hold/p.py")).contains("90 * 257"));

    // Those that come with Lumora stay as they are.
    let file = zipped(&[("breathe/plugin.json", LOOK)]);
    for path in ["/plugin?name=x", "/plugin?name=x&install"] {
        let e = page.post(path, &file);
        assert!(
            e["error"].as_str().unwrap().contains("comes with Lumora"),
            "{e}"
        );
    }
    let e = page.run("plugin breathe remove");
    assert!(
        e["error"].as_str().unwrap().contains("comes with Lumora"),
        "{e}"
    );
    // One that cannot start says so, and is there to turn on later.
    let file = zipped(&[(
        "lame/plugin.json",
        r#"{"run":["no-such-program"],"may":[]}"#,
    )]);
    let e = page.post("/plugin?name=x&install", &file);
    assert!(
        e["error"]
            .as_str()
            .unwrap()
            .contains("installed, but not on"),
        "{e}"
    );
    assert!(own.join("lame/plugin.json").exists());

    let done = page.run("plugin hold remove");
    assert!(
        done["reply"].as_str().unwrap().contains("hold.old2"),
        "{done}"
    );
    stage.wait_for(DIMMER, 0);
    assert!(!own.join("hold").exists());
    assert!(text(&own.join("hold.old2/p.py")).contains("90 * 257"));
    assert!(page.run("plugin hold on")["error"].is_string());
    // Nothing half done is left.
    let left = std::fs::read_dir(&own).unwrap().flatten();
    assert!(!left
        .into_iter()
        .any(|f| f.path().extension().is_some_and(|e| e == "new")));
    desk.say("q!\n");
    let _ = desk.child.wait();
}
