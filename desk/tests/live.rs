//! Master, blackout and autosave. Nothing is sent.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lumora_desk::autosave::{find, path_for, set_aside, Found, Writer};
use lumora_desk::earlier;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn load(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn run(r: &mut Runner, t: i64, lines: &[&str]) -> String {
    let mut last = String::new();
    for line in lines {
        match r.command(line, t) {
            Ok(Reply::Text(text)) => last = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    last
}

/// Channel `c` of unit 1.
fn out(r: &mut Runner, t: i64, c: usize) -> u8 {
    r.tick(t).unwrap();
    r.frames()[0][c - 1]
}
const CYAN: usize = 14;
const DIMMER: usize = 53;

#[test]
fn master_and_blackout_dim_everything_and_change_nothing() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f all", "dimmer 100", "cyan 100", "store 1", "clear", "c 1"],
    );
    let show = r.show();
    assert_eq!(run(&mut r, 0, &["master 50"]), "master at 50%");
    assert_eq!((out(&mut r, 0, DIMMER), out(&mut r, 0, CYAN)), (128, 255));
    // The programmer and effects are dimmed too.
    run(&mut r, 0, &["f 1", "dimmer 40"]);
    assert_eq!(out(&mut r, 0, DIMMER), 51);
    run(&mut r, 0, &["step dimmer 100"]);
    assert_eq!(out(&mut r, 0, DIMMER), 128);
    run(&mut r, 0, &["blackout"]);
    for frame in r.frames() {
        assert_eq!(frame.len(), 512);
    }
    r.tick(0).unwrap();
    for n in 0..24 {
        assert_eq!(r.frames()[n / 9][n % 9 * 54 + 52..][..2], [0, 0]);
    }
    let v = r.view(0).unwrap();
    assert_eq!((&v["blackout"], &v["master"]), (&true.into(), &50.0.into()));
    assert_eq!(v["units"][3]["levels"]["dimmer"], 0);
    // The faders still show the value itself.
    let all = v["attributes"].as_array().unwrap();
    let dimmer = all.iter().find(|a| a["name"] == "dimmer").unwrap();
    assert_eq!(dimmer["value"], 26214);
    assert!(run(&mut r, 0, &["s"]).contains("BLACKOUT"));
    // The show goes on in the dark, and comes back where it is.
    run(
        &mut r,
        S,
        &["clear", "blackout on", "blackout off", "master 100%"],
    );
    assert_eq!(out(&mut r, S, DIMMER), 255);
    assert_eq!(r.show(), show);
    // It works while paused, and also when the clock is wrong.
    run(&mut r, 5 * S, &["p", "blackout"]);
    assert_eq!(out(&mut r, 5 * S, DIMMER), 0);
    assert!(r.command("g", 0).is_err());
    assert_eq!(run(&mut r, 0, &["blackout"]), "full light");
    assert_eq!(out(&mut r, 6 * S, DIMMER), 255);
    for bad in [
        "master",
        "master 101",
        "master -1",
        "master x",
        "master NaN",
        "blackout 1",
        "blackout x",
    ] {
        assert!(r.command(bad, 6 * S).is_err(), "{bad}");
    }
    assert_eq!(out(&mut r, 6 * S, DIMMER), 255);
}

/// The show without the programmers, which undo leaves as they are.
fn content(show: &str) -> serde_json::Value {
    let mut show: serde_json::Value = serde_json::from_str(show).unwrap();
    if let Some(all) = show.as_object_mut() {
        all.remove("programmers");
    }
    show
}

#[test]
fn recovered_changes_are_one_undo_step() {
    let mut r = load("[]");
    run(&mut r, 0, &["f 1", "dimmer 100", "store 1", "tempo 99"]);
    let changed = r.show();
    let mut r = load("[]");
    let before = r.revision();
    r.recover(&changed, 0).unwrap();
    assert_ne!(r.revision(), before);
    assert!(!r.is_saved());
    assert_eq!(content(&r.show()), content(&changed));
    run(&mut r, 0, &["undo"]);
    assert!(r.is_saved());
    assert!(r.recover("{", 0).is_err());
    assert!(r.is_saved());
}

fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn autosave_files() {
    let dir = folder("autosave files");
    let show = dir.join("a.json");
    assert_eq!(find(&show).unwrap(), Found::Nothing);
    let (tx, problems) = std::sync::mpsc::channel();
    let w = Writer::new(move |p| tx.send(p).unwrap());
    // The show does not need to exist yet, nor its folder.
    let deep = dir.join("new/b.json");
    w.write(&deep, || "1".into());
    w.write(&show, || "2".into());
    w.write(&show, || "3".into());
    w.remove(&dir.join("none.json"));
    // A folder in the way is reported once.
    std::fs::create_dir(path_for(&dir.join("c.json"))).unwrap();
    w.write(&dir.join("c.json"), || "4".into());
    w.write(&dir.join("c.json"), || "5".into());
    w.finish();
    assert_eq!(problems.iter().count(), 1);
    assert_eq!(find(&deep).unwrap(), Found::Changes("1".into()));
    assert_eq!(find(&show).unwrap(), Found::Changes("3".into()));
    std::fs::write(&show, "x").unwrap();
    let file = std::fs::File::options().append(true).open(&show).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(9))
        .unwrap();
    assert_eq!(find(&show).unwrap(), Found::Older);
    // Moved aside, never over an earlier one.
    let first = set_aside(&path_for(&show)).unwrap();
    std::fs::write(path_for(&show), "6").unwrap();
    let second = set_aside(&path_for(&show)).unwrap();
    assert_ne!(first, second);
    assert_eq!(std::fs::read_to_string(first).unwrap(), "3");
    assert_eq!(find(&show).unwrap(), Found::Nothing);
}

struct Program {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
}

impl Program {
    fn open(show: &Path) -> Program {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lumora-play"))
            .env(
                "LUMORA_HOME",
                concat!(env!("CARGO_TARGET_TMPDIR"), "/no-plugins"),
            )
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
            .args(["--rig", "rigs/iforte-ltx-24", "--fade", "0"])
            .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
            .arg("--cues")
            .arg(show)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Program {
            child,
            stdin,
            lines,
        }
    }

    fn say(&mut self, text: &str) {
        self.stdin
            .as_mut()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    /// Everything up to and including the line with `wanted`.
    fn until(&mut self, wanted: &str) -> String {
        let mut out = String::new();
        loop {
            let line = self
                .lines
                .next()
                .unwrap_or_else(|| panic!("no {wanted} in {out}"));
            out += &(line.unwrap() + "\n");
            if out.contains(wanted) {
                return out;
            }
        }
    }

    fn end(mut self) -> String {
        drop(self.stdin.take());
        let out: Vec<String> = self.lines.by_ref().map(|l| l.unwrap()).collect();
        assert!(self.child.wait().unwrap().success());
        out.join("\n")
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_for(what: impl Fn() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_crash_loses_nothing() {
    let dir = folder("a crash");
    let show = dir.join("a.json");
    let kept = path_for(&show);
    let mut p = Program::open(&show);
    p.say("f 1\ndimmer 100\nstore 1\nsave\nstore 2\n");
    p.until("cue 2 stored");
    let saved = std::fs::read_to_string(&show).unwrap();
    wait_for(|| kept.exists());
    p.child.kill().unwrap();
    drop(p);
    assert_eq!(std::fs::read_to_string(&show).unwrap(), saved);

    // The next start has the changes. Undo gives them up, redo is still there.
    let mut p = Program::open(&show);
    p.say("list\n");
    let out = p.until("cue 2");
    assert!(out.contains("RECOVERED"), "{out}");
    p.say("undo\nlist\n");
    p.until("cue 1");
    wait_for(|| !kept.exists());
    p.say("redo\n");
    p.until("done again");
    wait_for(|| kept.exists());
    p.say("save\n");
    p.until("saved");
    wait_for(|| !kept.exists());
    assert!(!p.end().contains("not saved"));
    assert_ne!(std::fs::read_to_string(&show).unwrap(), saved);

    // The end of input keeps the changes at once; q! does not want them.
    let mut p = Program::open(&show);
    p.say("name 1 x\n");
    assert!(p.end().contains("come back the next time"));
    assert!(kept.exists());
    let mut p = Program::open(&show);
    p.say("q\nq!\n");
    let out = p.end();
    assert!(
        out.contains("RECOVERED") && out.contains("error: the show is not saved"),
        "{out}"
    );
    assert!(!kept.exists());

    // Changes that do not fit are put aside and the show still opens.
    for bad in ["{", r#"{"cues":[],"new":1}"#] {
        std::fs::write(&kept, bad).unwrap();
        let mut p = Program::open(&show);
        p.say("list\n");
        assert!(p.until("cue 2").contains("are not used"));
        assert!(!kept.exists());
    }
    assert!(dir.join("a.json.autosave.old2").exists());
}

#[test]
fn another_show_is_opened_without_a_restart() {
    let dir = folder("other shows");
    let [a, b, c] = ["a.json", "b one.json", "c.json"].map(|n| dir.join(n));
    let mut p = Program::open(&a);
    p.say("f 1\ndimmer 100\nstore 1\nsave\n");
    p.until("saved");
    // An empty one with the same lamps, which is there at once.
    p.say(&format!("new with lamps {}\n", b.display()));
    p.until("with the same lamps");
    let empty = Show::loads(&std::fs::read_to_string(&b).unwrap()).unwrap();
    assert_eq!(empty.patch.unwrap().len(), 24);
    assert!(empty.lists[&1].cues.order().is_empty());
    p.say("f 2\ndimmer 50\nstore 7\n");
    p.until("cue 7 stored");
    wait_for(|| path_for(&b).exists());
    // Nothing is lost, unless the user says so.
    p.say(&format!("open {}\n", a.display()));
    p.until("error: the show is not saved. Use save, or open!");
    p.say(&format!("new {}\n", c.display()));
    p.until("error: the show is not saved. Use save, or new!");
    assert!(!c.exists());
    p.say(&format!("open! {}\nlist\n", a.display()));
    p.until("cue 1");
    wait_for(|| !path_for(&b).exists());
    // Undo stays in the show, and has its steps from before.
    p.say("undo\nundo\nredo\n");
    let out = p.until("done again: store 1");
    assert!(out.contains("nothing to undo"), "{out}");
    // Changes to the open show can be thrown away by opening it again.
    p.say("name 1 wrong\n");
    wait_for(|| path_for(&a).exists());
    p.say(&format!("open! {}\nq\n", a.display()));
    p.until("opened");
    assert!(p.child.wait().unwrap().success());
    assert!(!path_for(&a).exists());

    // What was not saved after a crash comes back here too.
    let changed = std::fs::read_to_string(&a).unwrap();
    std::fs::write(path_for(&b), &changed).unwrap();
    let mut p = Program::open(&a);
    p.say(&format!("open {}\n", b.display()));
    p.until("RECOVERED");
    p.say("save\n");
    p.until("saved");
    // One that cannot be opened leaves the open one alone.
    std::fs::write(&c, "{").unwrap();
    let none = dir.join("none.json");
    for wrong in [
        format!("open {}", c.display()),
        format!("open {}", none.display()),
        format!("open {}", dir.display()),
        format!("new {}", c.display()),
        "open".to_string(),
        "new".to_string(),
    ] {
        p.say(&format!("{wrong}\n"));
        p.until("error: ");
    }
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "{");
    assert!(!none.exists());
    p.say("list\n");
    p.until("cue 1");
    assert!(!p.end().contains("not saved"));
}

#[test]
fn versions_before_a_save_are_kept() {
    let dir = folder("versions");
    let show = dir.join("a.json");
    let write = |text: &str| {
        earlier::keep(&show, text).unwrap();
        std::fs::write(&show, text).unwrap();
    };
    write("0");
    assert!(earlier::list(&show).unwrap().is_empty());
    // The same again is not another version.
    write("0");
    assert!(earlier::list(&show).unwrap().is_empty());
    let own = dir.join("a.json.earlier/notes.json");
    write("1");
    std::fs::write(&own, "mine").unwrap();
    for n in 2..=30 {
        write(&n.to_string());
    }
    let found = earlier::list(&show).unwrap();
    assert_eq!(found.len(), 20);
    assert!(found.windows(2).all(|w| w[0] > w[1]));
    let text = |v: u64| std::fs::read_to_string(earlier::path(&show, v)).unwrap();
    assert_eq!(
        (text(found[0]), text(found[19])),
        ("29".into(), "10".into())
    );
    // The oldest that was offered is there after one more save.
    write("31");
    assert_eq!(text(found[19]), "10");
    write("32");
    assert!(!earlier::path(&show, found[19]).exists());
    assert_eq!(std::fs::read_to_string(own).unwrap(), "mine");
    let now = UNIX_EPOCH + Duration::from_secs(200_000);
    assert_eq!(earlier::ago(199_990_000, now), "less than a minute ago");
    assert_eq!(earlier::ago(199_900_000, now), "1 minute ago");
    assert_eq!(earlier::ago(1, now), "2 days ago");
}

#[test]
fn an_earlier_version_opens_as_a_copy() {
    let dir = folder("an earlier version");
    let (show, copy) = (dir.join("a.json"), dir.join("copy.json"));
    let mut p = Program::open(&show);
    p.say("earlier\n");
    p.until("no earlier versions");
    p.say("f 1\ndimmer 100\nstore 1\nstore 2\nsave\n");
    p.until("saved");
    let first = std::fs::read_to_string(&show).unwrap();
    p.say("delete cue 2\nsave\n");
    p.until("saved");
    p.say("earlier\n");
    p.until("1: saved less than a minute ago");
    let now = std::fs::read_to_string(&show).unwrap();
    // Not over another show, and not away from work that is not saved.
    p.say(&format!("earlier 1 {}\n", show.display()));
    p.until("already exists");
    for wrong in ["earlier 1", "earlier x y", "earlier 0 y", "earlier 7 y"] {
        p.say(&format!("{wrong}\n"));
        p.until("error: ");
    }
    p.say(&format!("name 1 x\nearlier 1 {}\n", copy.display()));
    p.until("error: the show is not saved. Use save, or earlier!");
    assert!(!copy.exists());
    p.say(&format!("earlier! 1 {}\nlist\n", copy.display()));
    p.until("cue 2");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), first);
    assert_eq!(std::fs::read_to_string(&show).unwrap(), now);
    // The show is saved also when the version before cannot be kept.
    std::fs::write(dir.join("copy.json.earlier"), "in the way").unwrap();
    p.say("name 1 y\nsave\n");
    assert!(p.until("was not kept").contains("saved"));
    assert_ne!(std::fs::read_to_string(&copy).unwrap(), first);
    assert!(!p.end().contains("not saved"));
}

#[test]
fn undo_goes_on_in_a_show_that_was_saved_and_closed() {
    let dir = folder("undo later");
    let (a, b) = (dir.join("a.json"), dir.join("b.json"));
    let mut p = Program::open(&a);
    p.say("f 1\ndimmer 100\nstore 1\nname 1 House\nsave\nq\n");
    p.until("saved");
    p.end();
    let mut p = Program::open(&a);
    p.say("undo\n");
    p.until("undone: name 1 House");
    // Each show has its own, also without a restart.
    p.say(&format!("new! with lamps {}\nundo\n", b.display()));
    p.until("nothing to undo");
    p.say(&format!(
        "open! {}\nredo\nundo\nundo\nhistory\n",
        a.display()
    ));
    let out = p.until("undone: store 1");
    assert!(!out.contains("cannot go back"), "{out}");
    p.until("undo: store 1");
    p.say("q!\n");
    p.end();

    // The show was changed by something else.
    std::fs::copy(&b, &a).unwrap();
    let mut p = Program::open(&a);
    p.say("undo\n");
    let out = p.until("nothing to undo");
    assert!(out.contains("Undo cannot go back to before now"), "{out}");
    assert!(dir.join("a.json.history.old1").exists());
}

#[test]
fn a_cue_takes_what_it_sets_unless_freeze_is_on() {
    let mut r = load("[]");
    run(
        &mut r,
        0,
        &["f 1", "dimmer 40", "store 1", "dimmer 80", "store 2"],
    );
    run(&mut r, 0, &["dimmer 60", "store 3", "clear"]);
    run(
        &mut r,
        0,
        &["time 1 0", "time 2 0", "time 3 0", "g", "dimmer 100"],
    );
    assert_eq!(out(&mut r, 0, DIMMER), 255);
    let held = |r: &Runner| {
        let view = r.view(0).unwrap();
        let unit = view["units"][0]["programmer"].as_bool().unwrap();
        (view["passed"].as_u64().unwrap(), unit)
    };
    assert_eq!(held(&r), (0, true));
    run(&mut r, 0, &["g"]);
    assert_eq!(out(&mut r, 0, DIMMER), 204);
    assert_eq!(held(&r), (1, false));
    assert!(run(&mut r, 0, &["s"]).contains("cues have taken 1 values"));
    let why = run(&mut r, 0, &["why 1 dimmer"]);
    assert!(
        why.contains("cue 2") && why.contains("over set by hand (100%)"),
        "{why}"
    );
    // The same value again takes it back, and a change counts from what is seen.
    run(&mut r, 0, &["dimmer 100"]);
    assert_eq!((out(&mut r, 0, DIMMER), held(&r)), (255, (0, true)));
    run(&mut r, 0, &["c 2", "dimmer by -10"]);
    assert_eq!(out(&mut r, 0, DIMMER), 179);
    // With freeze it stays.
    let on = run(&mut r, 0, &["freeze", "c 3"]);
    assert!(on.contains("cue 3"), "{on}");
    let on = run(&mut r, 0, &["freeze on"]);
    assert_eq!(on, "freeze is on, no cue takes what is set by hand");
    assert_eq!((out(&mut r, 0, DIMMER), held(&r)), (179, (0, true)));
    run(&mut r, 0, &["c 1", "c 2"]);
    assert_eq!(out(&mut r, 0, DIMMER), 179);
    assert_eq!(r.view(0).unwrap()["freeze"], true);
    assert!(run(&mut r, 0, &["s"]).contains("freeze is on"));
    run(&mut r, 0, &["freeze off"]);
    assert_eq!(out(&mut r, 0, DIMMER), 204);
    run(&mut r, 0, &["r"]);
    // It does not come back when the cue lets go, only when it is set again. It can
    // still be stored.
    assert_eq!(out(&mut r, 100 * S, DIMMER), 0);
    let stored = run(&mut r, 100 * S, &["store 4"]);
    assert!(stored.contains("stored with 1 values"), "{stored}");
    assert_eq!(out(&mut r, 100 * S, DIMMER), 0);
    run(&mut r, 100 * S, &["dimmer 70"]);
    assert_eq!(out(&mut r, 100 * S, DIMMER), 179);
    for bad in ["freeze x", "freeze on 2", "freeze off 2"] {
        assert!(r.command(bad, 100 * S).is_err(), "{bad}");
    }
}

/// All that is sent at `t`.
fn sent(r: &mut Runner, t: i64) -> Vec<Vec<u8>> {
    r.tick(t).unwrap();
    r.frames().iter().map(|f| f.to_vec()).collect()
}

/// A show with cue 1 on stage, and nothing set by hand.
fn on_stage() -> Runner {
    let mut r = load("[]");
    let cue = [
        "f all",
        "dimmer 80",
        "cyan 40",
        "pan 30",
        "submaster Lights",
        "store 1",
        "clear",
        "g",
    ];
    run(&mut r, 0, &cue);
    r
}

#[test]
fn capture_catches_what_the_lamps_do() {
    let mut r = on_stage();
    let cue = sent(&mut r, 0);
    // Neither the grand master nor another one goes into the values.
    run(&mut r, 0, &["master 50", "master Lights 60", "f all"]);
    let dimmed = sent(&mut r, 0);
    assert_ne!(dimmed, cue);
    assert_eq!(run(&mut r, 0, &["capture"]), "captured 24 units");
    assert_eq!(sent(&mut r, 0), dimmed);
    // Nothing is released, and the look stays when the list is.
    assert!(run(&mut r, 0, &["s"]).contains("cue 1"));
    run(&mut r, 0, &["r"]);
    assert_eq!(sent(&mut r, 0), dimmed);
    run(&mut r, 0, &["master 100", "master Lights 100"]);
    assert_eq!(sent(&mut r, 0), cue);
    // One undo step.
    assert_eq!(run(&mut r, 0, &["undo"]), "undone: capture");
    let dark = sent(&mut r, 0);
    assert_ne!(dark, cue);
    run(&mut r, 0, &["redo"]);
    assert_eq!(sent(&mut r, 0), cue);
    // It stores as what is set by hand does.
    run(&mut r, 0, &["store 2", "preset Caught", "clear"]);
    assert_eq!(sent(&mut r, 0), dark);
    run(&mut r, 0, &["c 2"]);
    assert_eq!(sent(&mut r, 0), cue);
}

#[test]
fn capture_takes_a_fade_where_it_is() {
    let mut r = load("[]");
    let cue = ["f 1", "dimmer 100", "store 1", "clear", "time 1 4", "g"];
    run(&mut r, 0, &cue);
    let half = out(&mut r, 2 * S, DIMMER);
    assert!(half > 0 && half < 255);
    run(&mut r, 2 * S, &["p", "capture"]);
    assert_eq!(out(&mut r, 2 * S, DIMMER), half);
    run(&mut r, 2 * S, &["p"]);
    assert_eq!(out(&mut r, 9 * S, DIMMER), half);
}

#[test]
fn capture_takes_what_a_cue_has_taken_and_leaves_what_is_paused() {
    let mut r = load("[]");
    let cue = ["f 1", "dimmer 100", "store 1", "clear", "dimmer 20", "g"];
    run(&mut r, 0, &cue);
    assert_eq!(out(&mut r, 0, DIMMER), 255);
    run(&mut r, 0, &["capture", "r"]);
    assert_eq!(out(&mut r, 0, DIMMER), 255);
    // What is paused shows nothing, before and after.
    run(&mut r, 0, &["programmer pause 1", "capture"]);
    assert_eq!(out(&mut r, 0, DIMMER), 0);
}

#[test]
fn capture_takes_each_cell() {
    let bar = include_str!("../../profiles/generic-bar-8-rgb.json");
    let bar = Profile::loads(bar).unwrap();
    let rig = Rig {
        units: Units::new(),
        types: Types::from([("bar".to_string(), bar)]),
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    let cue = [
        "patch 1 bar 1.1",
        "f 1",
        "dimmer 100",
        "cyan 10 thru 80",
        "store 1",
        "clear",
        "g",
    ];
    run(&mut r, 0, &cue);
    let cue = sent(&mut r, 0);
    // One cell, then the whole unit.
    run(&mut r, 0, &["f 1.3", "capture", "r"]);
    // The dimmer is of the whole unit, so a cell does not have it.
    assert_eq!(sent(&mut r, 0)[0][6..9], [0, 0, 0]);
    run(&mut r, 0, &["f 1", "dimmer 100"]);
    let one = sent(&mut r, 0);
    assert_eq!(one[0][6..9], cue[0][6..9]);
    assert_ne!(one, cue);
    run(&mut r, 0, &["g", "f 1", "capture", "r"]);
    assert_eq!(sent(&mut r, 0), cue);
}

#[test]
fn capture_needs_a_selection() {
    let mut r = on_stage();
    let before = (r.revision(), r.show(), sent(&mut r, 0));
    run(&mut r, 0, &["f none"]);
    let e = r.command("capture", 0).unwrap_err();
    assert_eq!(e, "select units first, for example f 1 thru 12");
    assert_eq!((r.revision(), r.show(), sent(&mut r, 0)), before);
    run(&mut r, 0, &["f 1"]);
    assert!(r.command("capture 1", 0).is_err());
}

#[test]
fn capture_keeps_the_preset_of_a_value() {
    let mut r = load("[]");
    let lines = [
        "f 1",
        "dimmer 40",
        "preset Low",
        "clear",
        "use Low",
        "capture",
        "store 1",
        "clear",
        "dimmer 80",
        "preset Low",
        "clear",
        "g",
    ];
    run(&mut r, 0, &lines);
    assert_eq!(out(&mut r, 0, DIMMER), 204);
}

#[test]
fn colour_presets_are_marked_in_the_state() {
    let mut r = load("[]");
    let lines = [
        "f 1 thru 2",
        "cyan 100",
        "preset Deep cyan",
        "clear",
        "f 1",
        "dimmer 50",
        "preset Half",
        "clear",
        "f 1",
        "cyan 100",
        "f 2",
        "magenta 100",
        "f 1 thru 2",
        "preset Two colours as selective",
        "clear",
        "f 1",
        "yellow 100",
        "preset Sun as global",
        "clear",
        "f 1",
        "yellow 100",
        "preset Sun too as universal",
        "clear",
        "f 1",
        "magenta 100",
        "preset Rose as family",
        "colour preset 1 3",
    ];
    run(&mut r, 0, &lines);
    let view = r.view(0).unwrap();
    let preset = |name: &str| {
        let all = view["presets"].as_array().unwrap();
        all.iter().find(|p| p["name"] == name).unwrap().clone()
    };
    let cyan = preset("Deep cyan");
    assert_eq!(cyan["sets_colour"], true);
    assert_eq!(cyan["shows"]["cyan"], 65535);
    // The mark of the user stays what it was.
    assert_eq!(cyan["colour"], 3);
    assert!(preset("Half")["sets_colour"].is_null());
    let two = preset("Two colours");
    assert_eq!(two["sets_colour"], true);
    assert!(two["shows"].is_null(), "{two}");
    for (name, attribute) in [
        ("Sun", "yellow"),
        ("Sun too", "yellow"),
        ("Rose", "magenta"),
    ] {
        let one = preset(name);
        assert_eq!(one["sets_colour"], true, "{one}");
        assert_eq!(one["shows"][attribute], 65535, "{one}");
    }
}

/// What the state says of the only preset that is made with `lines`.
fn preset_of(profile: &str, lines: &[&str]) -> serde_json::Value {
    let rig = Rig {
        units: Units::new(),
        types: [("lamp".to_string(), Profile::loads(profile).unwrap())].into(),
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    run(&mut r, 0, &["patch 1 lamp 1.1", "patch 2 lamp 2.1"]);
    run(&mut r, 0, lines);
    run(&mut r, 0, &["preset Look"]);
    r.view(0).unwrap()["presets"][0].clone()
}

#[test]
fn a_preset_is_drawn_only_if_it_makes_one_colour() {
    let bar = include_str!("../../profiles/generic-bar-8-rgb.json");
    let rgbw = include_str!("../../profiles/generic-rgbw.json");
    // Cells that set different attributes are not one colour.
    let lines = ["f 1.1", "cyan 100", "f 1.2", "magenta 100"];
    let cells = preset_of(bar, &lines);
    assert_eq!(cells["sets_colour"], true);
    assert!(cells["shows"].is_null(), "{cells}");
    let same = preset_of(bar, &["f 1.1 1.2 2.3", "cyan 100"]);
    assert_eq!(same["shows"]["cyan"], 65535, "{same}");
    // White alone at 0 would be drawn black.
    let dark = preset_of(rgbw, &["f 1", "white 0"]);
    assert_eq!(dark["sets_colour"], true);
    assert!(dark["shows"].is_null(), "{dark}");
    // An attribute at 0 is the same as one that is not there.
    let lines = ["f 1 2", "cyan 100", "f 2", "magenta 0"];
    let equal = preset_of(rgbw, &lines);
    assert_eq!(equal["shows"]["cyan"], 65535, "{equal}");
    assert_eq!(equal["shows"]["magenta"], 0, "{equal}");
}
