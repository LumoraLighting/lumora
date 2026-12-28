//! The package for Bitfocus Companion that users install, with a stand-in for
//! Companion. Frames go to a socket on this computer only.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

mod common;
use common::{Desk, Stage, DIMMER};

const SHOW: &str =
    "f all\ndimmer 100\nstore 1\ndimmer 40\nstore 2.5\nname 2.5 First verse\nclear\nsave\n";
const PLUGIN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../plugins/companion");

struct Companion {
    child: Child,
    stdin: Option<ChildStdin>,
    messages: Receiver<Value>,
}

impl Drop for Companion {
    fn drop(&mut self) {
        // The module ends when this does.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Companion {
    fn open(stage: &Stage) -> Companion {
        let unpacked = Command::new("tar")
            .args(["-xzf", &format!("{PLUGIN}/lumora.tgz"), "-C"])
            .arg(&stage.home)
            .status();
        assert!(unpacked.unwrap().success());
        let mut child = Command::new("node")
            .arg(format!("{PLUGIN}/test.js"))
            .arg(stage.home.join("pkg"))
            .env("LUMORA_HOME", &stage.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, messages) = channel();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&line).unwrap());
            }
        });
        Companion {
            stdin: child.stdin.take(),
            child,
            messages,
        }
    }

    fn say(&mut self, name: &str, payload: Value) {
        let message = json!({ "name": name, "payload": payload });
        writeln!(self.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn act(&mut self, action: &str, options: Value) {
        let action = json!({ "id": "a", "controlId": "c", "actionId": action, "options": options });
        self.say("executeAction", json!({ "action": action }));
    }

    fn until(&self, fits: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while let Ok(m) = self.messages.recv_timeout(end - Instant::now()) {
            if fits(&m) {
                return m;
            }
            seen.push(m.to_string());
        }
        panic!("not in {seen:#?}");
    }

    fn status(&self, status: &str) {
        self.until(|m| m["name"] == "set-status" && m["payload"]["status"] == status);
    }

    fn variable(&self, id: &str, value: Value) {
        self.until(|m| {
            let values = m["payload"]["newValues"].as_array();
            values.is_some_and(|v| v.iter().any(|v| v["id"] == id && v["value"] == value))
        });
    }

    fn feedback(&self, id: &str, value: bool) {
        self.until(|m| {
            let values = m["payload"]["values"].as_array();
            values.is_some_and(|v| v.iter().any(|v| v["id"] == id && v["value"] == value))
        });
    }
}

#[test]
fn companion_runs_the_show() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: this test needs Node.js");
        return;
    }
    let stage = Stage::new("companion");
    // Companion may be there before Lumora.
    let mut companion = Companion::open(&stage);
    companion.status("connection_failure");
    let feedbacks: serde_json::Map<String, Value> = [
        ("away", json!({})),
        ("cue", json!({ "cue": "2.50" })),
        ("paused", json!({})),
        ("blackout", json!({})),
        ("master", json!({ "percent": 50 })),
    ]
    .into_iter()
    .map(|(id, options)| {
        let feedback = json!({ "id": id, "controlId": "c", "feedbackId": id, "options": options });
        (id.to_string(), feedback)
    })
    .collect();
    companion.say("updateFeedbacks", json!({ "feedbacks": feedbacks }));
    companion.feedback("away", true);

    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("plugin companion on\n");
    desk.until("companion is on");
    let presets = companion.until(|m| {
        let cue = |p: &Value| p["id"] == "cue_2.5";
        m["name"] == "setPresetDefinitions"
            && m["payload"]["presets"].as_array().unwrap().iter().any(cue)
    });
    assert!(presets.to_string().contains("$(lumora:name_2_5)"));
    // The distributed, bundled module must expose all Step 12 buttons.
    for word in ["Palette", "Reference", "Mode", "Absolute"] {
        let id = format!("program_word_{word}");
        assert!(
            presets["payload"]["presets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == id),
            "the packaged Companion module lacks {word}"
        );
    }
    companion.status("ok");
    companion.variable("next", json!("1"));
    companion.act("go", json!({}));
    companion.variable("next_name", json!("First verse"));
    stage.wait_for(DIMMER, 255);
    companion.act("goto", json!({ "cue": " 2.50" }));
    companion.feedback("cue", true);
    stage.wait_for(DIMMER, 102);
    companion.act("goto", json!({ "cue": "9" }));
    companion.until(|m| m.to_string().contains("There is no cue 9"));
    companion.act("back", json!({}));
    stage.wait_for(DIMMER, 255);

    companion.act("pause", json!({}));
    companion.feedback("paused", true);
    companion.act("pause", json!({}));
    companion.feedback("paused", false);
    companion.act("tap", json!({}));
    std::thread::sleep(Duration::from_millis(400));
    companion.act("tap", json!({}));
    companion.until(|m| {
        let values = m["payload"]["newValues"].as_array();
        let tapped = |v: &Value| v["id"] == "bpm" && v["value"].as_u64().is_some_and(|n| n > 125);
        values.is_some_and(|v| v.iter().any(tapped))
    });
    companion.act("blackout", json!({ "to": "toggle" }));
    companion.feedback("blackout", true);
    stage.wait_for(DIMMER, 0);
    companion.act("blackout", json!({ "to": "off" }));
    companion.feedback("blackout", false);

    companion.act("master", json!({ "percent": 50 }));
    companion.feedback("master", true);
    stage.wait_for(DIMMER, 128);
    // Quick turns of a dial all count.
    for _ in 0..10 {
        companion.act("master_by", json!({ "by": -2 }));
    }
    companion.variable("master", json!(30));
    stage.wait_for(DIMMER, 76);
    companion.act("master_by", json!({ "by": 100 }));
    stage.wait_for(DIMMER, 255);
    companion.act("release", json!({}));
    stage.wait_for(DIMMER, 0);

    // Another cue list, with buttons of its own.
    desk.say("list 2 Hall light\nf 1\ndimmer 20\nstore 1\nclear\nsave\n");
    companion.until(|m| {
        let level = |p: &Value| p["id"] == "level_2" && p["category"] == "Hall light";
        m["name"] == "setPresetDefinitions"
            && m["payload"]["presets"]
                .as_array()
                .unwrap()
                .iter()
                .any(level)
    });
    let list =
        json!({ "id": "l", "controlId": "c", "feedbackId": "list", "options": { "list": 2 } });
    companion.say("updateFeedbacks", json!({ "feedbacks": { "l": list } }));
    companion.feedback("l", false);
    companion.act("go", json!({ "list": 1 }));
    stage.wait_for(DIMMER, 255);
    companion.act("go", json!({ "list": 2 }));
    companion.feedback("l", true);
    stage.wait_for(DIMMER, 51);
    for _ in 0..10 {
        companion.act("level_by", json!({ "list": 2, "by": -5 }));
    }
    stage.wait_for(DIMMER, 25);
    companion.act("level", json!({ "list": 2, "percent": 100 }));
    companion.act("goto", json!({ "cue": "2.5", "list": 2 }));
    companion.until(|m| m.to_string().contains("There is no cue 2.5"));
    companion.act("release", json!({ "list": 2 }));
    stage.wait_for(DIMMER, 255);
    companion.act("go", json!({ "list": 7 }));
    companion.until(|m| m.to_string().contains("There is no cue list 7"));
    // A button from before there were lists.
    companion.act("release", json!({}));
    stage.wait_for(DIMMER, 0);

    // Lumora quits and comes back, and the buttons work again by themselves.
    let file = stage.home.join("plugins/companion.json");
    assert!(file.exists());
    desk.say("q!\n");
    companion.feedback("away", true);
    assert!(desk.child.wait().unwrap().success());
    assert!(!file.exists());
    let mut desk = Desk::open(stage.send("a.json"));
    companion.variable("next", json!("1"));
    companion.act("go", json!({}));
    stage.wait_for(DIMMER, 255);

    // They go on when the desk is killed, and the next desk knows them.
    desk.child.kill().unwrap();
    drop(desk);
    companion.act("goto", json!({ "cue": "2.5" }));
    stage.wait_for(DIMMER, 102);
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("still running");
    companion.act("back", json!({}));
    stage.wait_for(DIMMER, 255);
    desk.say("plugin companion off\n");
    desk.until("companion is off");
    companion.status("connection_failure");
    assert!(!file.exists());

    drop(companion.stdin.take());
    assert!(companion.child.wait().unwrap().success());
}

#[test]
fn companion_programs_with_a_key() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: this test needs Node.js");
        return;
    }
    assert!(Command::new("node")
        .arg(format!("{PLUGIN}/test.js"))
        .arg("--programming")
        .status()
        .unwrap()
        .success());
}
