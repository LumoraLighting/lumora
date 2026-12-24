//! Plugins that Lumora starts itself. Frames go to a socket on this computer
//! only.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

mod common;
use common::{Desk, Stage, DIMMER};

const SHOW: &str = "f all\ndimmer 100\nstore 1\nclear\nsave\nc 1\n";

/// Sets the dimmer of unit 1 and then waits until the connection ends. Says in
/// the file `runs` that it was started.
const SETS: &str = r#"
import json, os, socket
open("runs", "a").write(f"{os.getpid()}\n")
address = json.loads(os.environ["LUMORA_ENGINE"])
c = socket.create_connection(("127.0.0.1", address["port"]))
lines = c.makefile()
def say(m):
    c.sendall((json.dumps(m) + "\n").encode())
    return lines.readline()
say({"lumora": 2, "key": address["key"]})
say({"Set": {"values": [["iforte-ltx-01", "dimmer", 0x4000]]}})
"#;

/// Install a plugin in the home of Lumora.
fn install(stage: &Stage, name: &str, may: &str, program: &str) -> PathBuf {
    let folder = stage.home.join("plugins").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = format!(r#"{{"about":"A test.","run":["python3","p.py"],"may":[{may}]}}"#);
    std::fs::write(folder.join("plugin.json"), manifest).unwrap();
    std::fs::write(folder.join("p.py"), program).unwrap();
    folder
}

/// Process ids, one for each start.
fn runs(folder: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(folder.join("runs")).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

fn lives(pid: &str) -> bool {
    let out = Command::new("ps").args(["-o", "stat=", "-p", pid]).output();
    let out = String::from_utf8(out.unwrap().stdout).unwrap();
    !out.trim().is_empty() && !out.contains('Z')
}

fn wait_for(what: impl Fn() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited too long");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn quit(mut desk: Desk) {
    desk.say("q!\n");
    assert!(desk.child.wait().unwrap().success());
}

#[test]
fn a_plugin_that_is_on_starts_with_lumora() {
    let stage = Stage::new("host on");
    let sets = install(
        &stage,
        "sets",
        r#""values""#,
        &format!("{SETS}lines.readline()\n"),
    );
    // It is only listed until it is turned on.
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    stage.wait_for(DIMMER, 255);
    desk.say("plugins\n");
    let out = desk.until("sets: off, may look values. A test.");
    assert!(out.contains("breathe: off"), "{out}");
    assert!(runs(&sets).is_empty());
    desk.say("plugin nothing on\nplugin sets on\n");
    let out = desk.until("sets is on");
    assert!(out.contains("no plugin nothing is installed"), "{out}");
    stage.wait_for(DIMMER, 0x40);
    desk.say("plugin sets on\nplugin sets play\n");
    desk.until("already on");
    desk.until("Turn it off first");
    quit(desk);
    let first = runs(&sets);
    assert!(first.len() == 1 && !lives(&first[0]));

    // It starts by itself, and goes on when the desk is killed.
    let mut desk = Desk::open(stage.send("a.json"));
    stage.wait_for(DIMMER, 0x40);
    desk.say("c 1\n");
    desk.until("cue 1");
    desk.child.kill().unwrap();
    drop(desk);
    stage.drain();
    assert_eq!(stage.packet().0[DIMMER], 0x40);
    // The next desk does not start another one, but it can end this one.
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("still running");
    std::thread::sleep(Duration::from_millis(500));
    desk.say("plugins\n");
    desk.until("sets: running");
    let all = runs(&sets);
    assert_eq!(all.len(), 2);
    assert!(lives(&all[1]));
    desk.say("plugin sets off\n");
    desk.until("sets is off");
    stage.wait_for(DIMMER, 255);
    wait_for(|| !lives(&all[1]));
    quit(desk);

    // Off is remembered too.
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("c 1\n");
    stage.wait_for(DIMMER, 255);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(runs(&sets).len(), 2);
    quit(desk);
}

#[test]
fn plugins_that_misbehave_are_ended_or_given_up() {
    let stage = Stage::new("host bad");
    let stays = install(
        &stage,
        "stays",
        r#""values""#,
        &format!("{SETS}import time\ntime.sleep(99)\n"),
    );
    let fails = install(
        &stage,
        "fails",
        "",
        "open('runs','a').write('1\\n')\nraise SystemExit('no such port')\n",
    );
    install(&stage, "ends", "", "print('bye')\n");
    let broken = install(&stage, "broken", r#""everything""#, "");
    std::fs::write(
        stage.home.join("plugins/ends/plugin.json"),
        r#"{"run":["python3","p.py"],"may":[]}"#,
    )
    .unwrap();
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say(SHOW);
    desk.say("plugin broken on\nplugin stays on\nplugin ends on\nplugin fails on\n");
    desk.until("may takes play");
    desk.until("ends has stopped: its program has ended");
    desk.until("fails has stopped: it fails: no such port");
    assert_eq!(runs(&fails).len(), 3);
    assert!(runs(&broken).is_empty());
    // It can be tried again.
    desk.say("plugin fails on\n");
    wait_for(|| runs(&fails).len() == 4);
    // One that does not end by itself is ended, when turned off or by q.
    desk.say("plugin stays off\n");
    wait_for(|| !lives(&runs(&stays)[0]));
    desk.say("plugin stays on\n");
    wait_for(|| runs(&stays).len() == 2);
    quit(desk);
    assert!(!lives(&runs(&stays)[1]));

    // Nothing starts that is not what the user turned on.
    install(&stage, "stays", r#""values","master""#, SETS);
    std::fs::remove_dir_all(&fails).unwrap();
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("Enter or g");
    desk.say("plugins\n");
    let out = desk.until("turn an installed one");
    assert!(
        out.contains("fails: stopped (it is not installed any more)"),
        "{out}"
    );
    assert!(
        out.contains("it wants other rights now: look values master"),
        "{out}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(runs(&stays).len(), 2);
    quit(desk);

    // A list that cannot be read is said, and not written over.
    let list = stage.home.join("plugins.json");
    std::fs::write(&list, "{").unwrap();
    let mut desk = Desk::open(stage.send("a.json"));
    desk.until("No plugins are started");
    desk.say("plugin ends on\n");
    desk.until("only until you quit");
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "{");
}

/// `blends` comes with Lumora, and has no program.
#[test]
fn a_way_to_mix_stays_when_its_plugin_is_off() {
    let stage = Stage::new("host mixes");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("f all\ndimmer 50\nstore 1\nlist 2 Song\nf all\ndimmer 50\nstore 1\nclear\n");
    desk.say("mix blends/screen 2\n");
    desk.until("must be on");
    desk.say("plugin blends on\n");
    desk.until("blends is on");
    desk.say("plugins\nmixes\nmix blends/screen 2\n");
    desk.until("blends: ready");
    desk.until("mix as Screen");
    desk.say("c 1\nlist 1\nc 1\n");
    stage.wait_for(DIMMER, 192);
    desk.say("plugin blends off\n");
    desk.until("blends is off");
    desk.say("save\n");
    desk.until("saved");
    std::thread::sleep(Duration::from_millis(200));
    stage.drain();
    assert_eq!(stage.packet().0[DIMMER], 192);
    quit(desk);
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("list 1\nc 1\nlist 2\nc 1\n");
    stage.wait_for(DIMMER, 192);
    quit(desk);
}
