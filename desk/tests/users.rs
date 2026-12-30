//! Users and their roles. Nothing is sent, but to the test itself.

mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use common::{Desk, Stage};
use lumora_desk::apps::{self, needs, Apps, Right, Want};
use lumora_desk::canvas::Page;
use lumora_desk::editor::Editor;
use lumora_desk::history::Packer;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::users::{order, Order, Users};
use lumora_desk::web::{self, Call};
use lumora_engine::client::Client;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types};
use serde_json::{json, Value};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

/// People who take their time: what one has changed is not theirs any more
/// when the next asks, see `locks.rs`.
fn unhurried(r: &mut Runner) {
    let passed = AtomicU64::new(0);
    let start = Instant::now();
    r.set_clock(move || start + Duration::from_secs(60 * passed.fetch_add(1, Ordering::Relaxed)));
}

fn home(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("users-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn tell(users: &Users, words: &str) -> Result<(String, Option<String>), String> {
    users.order(order(words).unwrap()?)
}

fn runner() -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap()
}

#[test]
fn users_are_added_listed_and_removed() {
    let home = home("add");
    let (users, wrong) = Users::open(&home);
    assert_eq!(wrong, None);
    assert!(tell(&users, "add Kim Berg play")
        .unwrap()
        .0
        .starts_with("Kim Berg may play. Their key is "));
    let kim = tell(&users, "remove kim berg").map(|_| ());
    assert_eq!(kim, Ok(()));

    let kim = tell(&users, "add Kim play").unwrap().1.unwrap();
    let bo = tell(&users, "add Bo change").unwrap().1.unwrap();
    assert_eq!(kim.len(), 64);
    assert!(kim.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(kim, bo);
    let e = tell(&users, "add KIM look").unwrap_err();
    assert_eq!(e, "there is a user Kim already");

    let list = tell(&users, "add Åse look").and_then(|_| users.order(Order::List));
    let list = list.unwrap().0;
    assert_eq!(list, "Kim: may play\nBo: may change\nÅse: may look");
    assert!(tell(&users, "add åSE look").is_err());

    // Kept for the next start, and only the owner can read it.
    let file = home.join("users.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&kim) && text.contains(&bo));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let (again, wrong) = Users::open(&home);
    assert_eq!(wrong, None);
    assert_eq!(again.by_key(&kim), Some(("Kim".into(), Right::Play)));
    assert_eq!(again.by_key(&bo), Some(("Bo".into(), Right::Change)));
    for no in ["", &kim[1..], &"0".repeat(64)] {
        assert_eq!(again.by_key(no), None);
    }

    // Also for one that was open before.
    tell(&users, "remove KIM").unwrap();
    assert_eq!(again.by_key(&kim), None);
    assert_eq!(users.by_key(&kim), None);
    assert!(tell(&users, "remove Kim").is_err());
    let new = tell(&users, "add Kim play").unwrap().1.unwrap();
    assert_ne!(new, kim);
    assert_eq!(users.by_key(&kim), None);
}

#[test]
fn a_name_is_one_line() {
    for name in ["a\tb", "a\nb", "a\u{7}", "a\u{2028}b", &"x".repeat(65)] {
        let words = format!("add {name} look");
        assert!(order(&words).unwrap().is_err(), "{name:?}");
    }
    for words in ["", "add", "add Kim", "add Kim admin", "remove", "Kim look"] {
        assert_eq!(order(words), None, "{words}");
    }
}

#[test]
fn a_damaged_file_is_left_as_it_is() {
    let home = home("damaged");
    std::fs::create_dir_all(&home).unwrap();
    let file = home.join("users.json");
    let key = "a".repeat(64);
    let twice = format!(
        r#"[{{"name":"Kim","role":"look","key":"{key}"}},{{"name":"kim","role":"look","key":"{key}"}}]"#
    );
    let short = r#"[{"name":"Kim","role":"look","key":""}]"#;
    let wrong_role = format!(r#"[{{"name":"Kim","role":"{key}","key":"{key}"}}]"#);
    let one_key = format!(
        r#"[{{"name":"Kim","role":"look","key":"{key}"}},{{"name":"Bo","role":"play","key":"{key}"}}]"#
    );
    // Name and key the wrong way round.
    let swapped = format!(r#"[{{"name":"{key}","role":"look","key":"Kim"}}]"#);
    for text in ["", "[{", &twice, &one_key, short, &wrong_role, &swapped] {
        std::fs::write(&file, text).unwrap();
        let (users, wrong) = Users::open(&home);
        let wrong = wrong.expect(text);
        assert!(wrong.contains("users.json"), "{wrong}");
        assert!(!wrong.contains(&key), "{wrong}");
        assert!(!wrong.contains("Kim") && !wrong.contains("Bo"), "{wrong}");
        if text == one_key {
            assert!(
                wrong.ends_with(": users 1 and 2 have the same key"),
                "{wrong}"
            );
        }
        for words in ["add Bo look", "remove Kim"] {
            assert_eq!(tell(&users, words).unwrap_err(), wrong);
        }
        assert_eq!(users.order(Order::List).unwrap_err(), wrong);
        assert_eq!(users.by_key(&key), None);
        assert_eq!(users.by_key(""), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn only_the_user_at_the_computer_can() {
    let lines = [
        "users",
        "user add Eve change",
        "user remove Kim",
        "user Kim units all",
        "user Kim attributes colour",
        "user Kim lists 1",
    ];
    let mut r = runner();
    let (users, _) = Users::open(&home("apps-users"));
    tell(&users, "add Kim play").unwrap();
    r.set_users(users);
    let (mut apps, _) = Apps::open(&home("apps"));
    let key = apps
        .order(apps::order("eve change").unwrap().unwrap())
        .unwrap()
        .1
        .unwrap();
    for line in lines {
        // Also kept for later.
        for line in [
            line.to_string(),
            format!("add 1 {line}"),
            format!("key T {line}"),
            format!("song 1 do {line}"),
            format!("map cc:1:1 do {line}"),
        ] {
            assert!(needs(&line).is_err(), "{line}");
            let want = Want::Run {
                lines: vec![line.clone()],
                task: None,
            };
            let answer = apps.answer(&key, want, &mut r, None).unwrap();
            assert!(answer["error"].is_string(), "{line}: {answer}");
        }
        assert!(r.command(&format!("map cc:1:1 do {line}"), 0).is_err());
    }
    r.command("record", 0).unwrap();
    for line in lines {
        assert!(matches!(r.command(line, 0), Ok(Reply::Users(_))), "{line}");
    }
    // None of them is in the macro, so there is nothing to keep.
    assert!(r.command("macro Users", 0).is_err());
    r.command("f 1", 0).unwrap();
    r.command("macro Other", 0).unwrap();
    for line in lines {
        assert!(
            r.command(&format!("add Other {line}"), 0).is_err(),
            "{line}"
        );
    }
    assert!(!r.show().contains("Eve"));
}

#[test]
fn the_key_is_only_in_the_reply_and_the_file() {
    let home = home("program");
    let rig = home.join("rig");
    std::fs::create_dir_all(&rig).unwrap();
    std::fs::write(rig.join("patch.json"), PATCH).unwrap();
    std::fs::write(rig.join("fixtures.json"), FIXTURES).unwrap();
    std::fs::write(rig.join("cues.json"), "[]").unwrap();
    let show = home.join("show.json");
    let mut child = Command::new(env!("CARGO_BIN_EXE_lumora-play"))
        .env("LUMORA_HOME", &home)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .arg("--rig")
        .arg(&rig)
        .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = format!(
        "record\nuser add Kim play\nusers\nf 1\nmacro One\nstore 1\nsave {}\nq\n",
        show.display()
    );
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let done = child.wait_with_output().unwrap();
    let text = String::from_utf8(done.stdout).unwrap();
    assert!(text.contains("\nKim: may play\n"), "{text}");
    let key = text.split("Their key is ").nth(1).unwrap();
    let key = key.lines().next().unwrap();
    assert_eq!(
        Users::open(&home).0.by_key(key),
        Some(("Kim".into(), Right::Play))
    );
    assert!(show.exists(), "{text}");
    // Also the history of the show, next to it.
    for entry in std::fs::read_dir(&home).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() && !path.ends_with("users.json") {
            let kept = std::fs::read(&path).unwrap();
            let kept = String::from_utf8_lossy(&kept);
            assert!(!kept.contains(key), "{}", path.display());
        }
    }
}

/// The address that a user of the tests comes from: Kim and Bo do not share one.
fn at(name: &str) -> &'static str {
    match name.eq_ignore_ascii_case("kim") {
        true => "192.168.1.20",
        false => "192.168.1.21",
    }
}

fn run(r: &mut Runner, name: &str, lines: &[&str]) -> Result<String, String> {
    let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    r.work_as(name, at(name), Right::Change, None, &lines)
}

fn state(r: &mut Runner, name: &str) -> Value {
    r.as_user(name, at(name), false, |r| r.view(0))
        .unwrap()
        .unwrap()
}

/// The dimmer of units 1 to 3 as it is sent, in percent.
fn output(r: &Runner) -> [u64; 3] {
    let view = r.view(0).unwrap();
    [0, 1, 2]
        .map(|i| (view["units"][i]["levels"]["dimmer"].as_u64().unwrap() * 100 + 32767) / 65535)
}

/// The names of the programmers, and how many values each has.
fn programmers(view: &Value) -> Vec<(String, u64, bool)> {
    let all = view["programmers"].as_array().unwrap().iter();
    let one = |p: &Value| {
        let name = p["name"].as_str().unwrap_or_default().to_string();
        (name, p["values"].as_u64().unwrap(), p["chosen"] == true)
    };
    all.map(one).collect()
}

#[test]
fn each_user_has_a_selection_and_a_programmer() {
    let mut r = runner();
    r.command("f 1", 0).unwrap();
    r.command("dimmer 10", 0).unwrap();
    // To look makes no programmer, and leaves the show as saved.
    r.saved();
    assert_eq!(state(&mut r, "Kim")["selection"], json!([]));
    r.work_as("Eve", at("Eve"), Right::Look, None, &["why 1".into()])
        .unwrap();
    assert!(r.is_saved());
    assert_eq!(programmers(&r.view(0).unwrap()).len(), 1);

    run(&mut r, "Kim", &["f 2"]).unwrap();
    run(&mut r, "Bo", &["f 3"]).unwrap();
    // Without a selection of their own, this would go to the last one.
    run(&mut r, "Kim", &["dimmer 20"]).unwrap();
    run(&mut r, "Bo", &["dimmer 30"]).unwrap();
    r.command("dimmer 40", 0).unwrap();
    assert_eq!(output(&r), [40, 20, 30]);

    let desk = r.view(0).unwrap();
    assert_eq!(desk["selection"], json!([1]));
    assert_eq!(desk["programmer"], 1);
    let all = |chosen: usize| {
        let names = ["", "Kim", "Bo"].iter().enumerate();
        let one = |(i, n): (usize, &&str)| (n.to_string(), 1, i == chosen);
        names.map(one).collect::<Vec<_>>()
    };
    assert_eq!(programmers(&desk), all(0));
    for (name, unit, at) in [("Kim", 2, 1), ("Bo", 3, 2)] {
        let view = state(&mut r, name);
        assert_eq!(view["selection"], json!([unit]), "{name}");
        assert_eq!(view["programmer"], 1);
        assert_eq!(programmers(&view), all(at));
    }

    // Where two set the same, the one at the computer wins, whoever was last.
    run(&mut r, "Kim", &["f 1", "dimmer 90"]).unwrap();
    assert_eq!(output(&r)[0], 40);
    run(&mut r, "Kim", &["clear", "f 2", "dimmer 20"]).unwrap();

    // No other programmer, by number or name, and the own one stays theirs.
    for line in [
        "programmer 1",
        "programmer 3",
        "programmer Bo",
        "programmer 3 Blue",
        "programmer copy 1",
        "programmer pause 1",
        "programmer on Bo",
        "programmer only 2",
        "programmer delete 3",
        "programmer priority 2 9",
    ] {
        let e = run(&mut r, "Kim", &[line]).unwrap_err();
        assert!(e.contains("your own programmer"), "{line}: {e}");
    }
    assert_eq!(output(&r), [40, 20, 30]);

    // Turned off at the computer, and the user says so.
    r.command("programmer pause Kim", 0).unwrap();
    let reply = run(&mut r, "Kim", &["dimmer 25"]).unwrap();
    assert!(reply.contains("is paused"), "{reply}");
    assert_eq!(output(&r), [40, 0, 30]);
    run(&mut r, "Kim", &["programmer on Kim"]).unwrap();
    assert_eq!(output(&r), [40, 25, 30]);
    // Removed there, they get a new one, with their selection.
    r.command("programmer delete Kim", 0).unwrap();
    assert_eq!(state(&mut r, "Kim")["programmer"], 0);
    run(&mut r, "Kim", &["dimmer 35"]).unwrap();
    assert_eq!(output(&r), [40, 35, 30]);
}

#[test]
fn a_user_takes_back_only_their_own() {
    let mut r = runner();
    r.command("f 1", 0).unwrap();
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    r.command("dimmer 10", 0).unwrap();
    // What the computer did later is not in the way of Kim.
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [10, 0, 0]);
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(output(&r), [10, 20, 0]);
    r.command("undo", 0).unwrap();
    // The one at the computer has nothing more of their own.
    let before = r.show();
    let e = r.command("undo", 0).unwrap_err();
    assert!(e.contains("undo all"), "{e}");
    assert_eq!(r.show(), before);
    // They take back what a user did with all, and stay where they are.
    r.command("undo all", 0).unwrap();
    assert_eq!(output(&r), [0, 0, 0]);
    r.command("redo", 0).unwrap();
    assert_eq!(output(&r), [0, 20, 0]);
    r.command("dimmer 10", 0).unwrap();
    assert_eq!(output(&r), [10, 20, 0]);

    run(&mut r, "Kim", &["dimmer 30"]).unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [10, 20, 0]);
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(output(&r), [10, 30, 0]);
}

#[test]
fn a_macro_of_a_user_goes_on_as_theirs() {
    let mut r = runner();
    // What one records has nothing of what another does.
    run(&mut r, "Kim", &["record", "f 2", "dimmer 20"]).unwrap();
    r.command("f 1", 0).unwrap();
    r.command("dimmer 10", 0).unwrap();
    assert_eq!(r.view(0).unwrap()["recording"], Value::Null);
    run(&mut r, "Kim", &["wait 0.01", "dimmer 50", "macro Kims"]).unwrap();
    run(&mut r, "Bo", &["f 3", "clear"]).unwrap();
    run(&mut r, "Kim", &["clear", "run Kims"]).unwrap();
    r.command("f 3", 0).unwrap();
    assert_eq!(
        r.go_on(Instant::now() + Duration::from_secs(1), 0),
        Vec::<String>::new()
    );
    assert_eq!(output(&r), [10, 50, 0]);
    assert_eq!(r.view(0).unwrap()["selection"], json!([3]));

    // One who is removed has no macro that goes on, and no selection.
    run(&mut r, "Kim", &["clear", "run Kims"]).unwrap();
    r.forget_user("kim");
    let later = Instant::now() + Duration::from_secs(1);
    assert_eq!(r.go_on(later, 0), Vec::<String>::new());
    assert_eq!(output(&r), [10, 20, 0]);
    assert_eq!(state(&mut r, "Kim")["selection"], json!([]));
}

#[test]
fn a_long_name_still_names_a_programmer() {
    let mut r = runner();
    let names = ["a", "b"].map(|end| "x".repeat(63) + end);
    for name in &names {
        run(&mut r, name, &["f 1", "dimmer 20"]).unwrap();
    }
    let all = programmers(&r.view(0).unwrap());
    assert_eq!(all.len(), 3);
    assert!(all[1].0.chars().count() <= 60 && all[1].0 != all[2].0);
    // It is one that a show file may have.
    Runner::load(PATCH, FIXTURES, PROFILE, &r.show(), 0).unwrap();
}

/// What is asked over one connection, without the headers of the answer.
fn get(port: u16, key: &str, path: &str) -> Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let key = match key {
        "" => String::new(),
        key => format!("Authorization: Bearer {key}\r\n"),
    };
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{key}\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    serde_json::from_str(out.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
fn no_user_gets_the_state_of_another() {
    let home = home("states");
    let (users, _) = Users::open(&home);
    let kim = tell(&users, "add Kim play").unwrap().1.unwrap();
    let bo = tell(&users, "add Bo play").unwrap().1.unwrap();
    let listen = || TcpListener::bind("127.0.0.1:0").unwrap();
    let (local, network) = (listen(), listen());
    let ports = [&local, &network].map(|l| l.local_addr().unwrap().port());
    web::serve_all(local, Some((network, users)), |call| {
        Ok(match call {
            Call::User { name, .. } => json!({ "who": name }),
            _ => json!({ "who": "desk" }),
        })
    })
    .unwrap();
    let asked = [(ports[0], ""), (ports[1], &kim), (ports[1], &bo)];
    let names = ["desk", "Kim", "Bo"];
    let mut counts = Vec::new();
    // At once, so that the states are still fresh.
    for ((port, key), name) in asked.iter().zip(names) {
        let state = get(*port, key, "/state?since=0");
        assert_eq!(state["whole"]["who"], name);
        counts.push(state["count"].as_u64().unwrap());
    }
    // Also with the number of the state of another.
    for ((port, key), name) in asked.iter().zip(names) {
        for count in &counts {
            let state = get(*port, key, &format!("/state?since={count}"));
            let new = state["whole"]["who"].as_str();
            assert!(new.is_none_or(|who| who == name), "{state}");
            assert!(state["set"]["who"].is_null(), "{state}");
        }
    }
}

/// The dimmer of units 1 to 3 in this programmer.
fn held(r: &Runner, number: u64) -> [Option<u64>; 3] {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    let values = show["programmers"][number.to_string()]["values"].clone();
    let values = values.as_array().cloned().unwrap_or_default();
    let mut out = [None; 3];
    for (place, row) in out.iter_mut().zip(&values) {
        *place = row[2].as_u64().map(|v| (v * 100 + 32767) / 65535);
    }
    out
}

fn reopened(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

#[test]
fn a_programmer_of_the_computer_is_never_a_users() {
    let mut r = runner();
    for line in ["programmer 1 Anna", "f 1", "dimmer 40"] {
        r.command(line, 0).unwrap();
    }
    run(&mut r, "anna", &["f 2", "dimmer 20", "clear", "dimmer 30"]).unwrap();
    assert_eq!(output(&r), [40, 30, 0]);
    // Her name means hers to her, and the other to the one at the computer.
    run(&mut r, "anna", &["programmer pause anna"]).unwrap();
    assert_eq!(output(&r), [40, 0, 0]);
    run(&mut r, "anna", &["programmer on anna"]).unwrap();
    r.command("programmer pause anna", 0).unwrap();
    assert_eq!(output(&r), [0, 30, 0]);
    r.command("programmer on 1", 0).unwrap();

    // Nobody at the computer is put in hers.
    let e = r.command("programmer 2", 0).err().unwrap();
    assert!(e.contains("over the network"), "{e}");
    r.command("programmer only 2", 0).unwrap();
    r.command("programmer on 1", 0).unwrap();
    r.command("programmer delete 1", 0).unwrap();
    let view = r.view(0).unwrap();
    let chosen = programmers(&view).iter().position(|p| p.2);
    assert_eq!(view["programmers"][chosen.unwrap()]["name"], Value::Null);
    // A copy is of the one who made it.
    r.command("programmer copy 2 Mine", 0).unwrap();
    run(&mut r, "anna", &["clear"]).unwrap();
    assert_eq!(output(&r), [0, 30, 0]);

    // Whose it is, is kept in the show.
    let mut again = reopened(&r.show());
    run(&mut again, "Anna", &["f 3", "dimmer 10"]).unwrap();
    assert_eq!(programmers(&again.view(0).unwrap()).len(), 3);
}

#[test]
fn a_restart_never_puts_the_computer_in_a_users_programmer() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    // As an engine that goes on still holds what the show has.
    let row = &show["programmers"]["2"]["values"][0];
    let text = |i: usize| row[i].as_str().unwrap().to_string();
    let value = u16::try_from(row[2].as_u64().unwrap()).unwrap();
    let profile = Profile::loads(PROFILE).unwrap();
    let types = Types::from([("unit".to_string(), profile)]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut editor = Editor::new(rig, Show::loads(&r.show()).unwrap());
    editor.hold([((text(0), text(1)), value)].into_iter().collect());
    assert_ne!(editor.hand(), 2);
    assert_eq!(editor.hands().0[&editor.hand()].user, None);
    // And theirs goes on as it was.
    assert!(editor.hands().0[&2].on);
}

#[test]
fn a_refused_undo_leaves_a_movement_as_one_step() {
    let mut r = runner();
    r.command("f 1", 0).unwrap();
    r.command_in(Some(5), "dimmer 10", 0).unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap_err();
    r.command_in(Some(5), "dimmer 20", 0).unwrap();
    r.command("undo", 0).unwrap();
    assert_eq!(output(&r), [0, 0, 0]);
}

#[test]
fn a_user_halts_only_their_own_macros() {
    let mut r = runner();
    for line in ["record", "wait 9", "f 1", "macro Slow"] {
        r.command(line, 0).unwrap();
    }
    r.command("run Slow", 0).unwrap();
    for name in ["Kim", "Bo"] {
        run(&mut r, name, &["run Slow"]).unwrap();
    }
    let waiting = |r: &Runner| r.view(0).unwrap()["waiting"].as_array().unwrap().len();
    assert_eq!(waiting(&r), 3);
    for line in ["halt", "halt Slow"] {
        run(&mut r, "Kim", &[line]).unwrap();
        assert_eq!(waiting(&r), 2);
    }
    r.command("halt", 0).unwrap();
    assert_eq!(waiting(&r), 0);
}

#[test]
fn what_a_user_sets_shows_after_the_show_is_opened() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 30"]).unwrap();
    let mut r = reopened(&r.show());
    assert_eq!(output(&r), [0, 0, 0]);
    // Selecting changes no light.
    run(&mut r, "Kim", &["f 2"]).unwrap();
    assert_eq!(output(&r), [0, 0, 0]);
    let reply = run(&mut r, "Kim", &["dimmer 22"]).unwrap();
    assert!(!reply.contains("paused"), "{reply}");
    assert_eq!(output(&r), [0, 22, 0]);
    // One that was paused on purpose stays so.
    r.command("programmer pause Bo", 0).unwrap();
    let reply = run(&mut r, "Bo", &["f 3", "dimmer 35"]).unwrap();
    assert!(reply.contains("paused"), "{reply}");
    run(&mut r, "Kim", &["programmer pause Kim", "dimmer 25"]).unwrap();
    assert_eq!(output(&r), [0, 0, 0]);
    assert_eq!(held(&r, 2)[0], Some(25));
}

#[test]
fn a_user_who_only_selects_leaves_the_show_saved() {
    let mut r = runner();
    r.saved();
    run(&mut r, "Kim", &["f 2"]).unwrap();
    assert!(r.is_saved());
    run(&mut r, "Kim", &["dimmer 20"]).unwrap();
    assert!(!r.is_saved());
    run(&mut r, "Kim", &["clear"]).unwrap();
    assert!(r.is_saved());
}

#[test]
fn a_pause_on_purpose_stays_when_the_show_is_opened_again() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 30"]).unwrap();
    run(&mut r, "Eve", &["f 1", "dimmer 10"]).unwrap();
    r.command("programmer pause Kim", 0).unwrap();
    run(&mut r, "Bo", &["programmer pause Bo"]).unwrap();
    // Also after it was opened and saved once with nothing done.
    let mut r = reopened(&reopened(&r.show()).show());
    for (name, lines) in [("Kim", ["f 2", "dimmer 25"]), ("Bo", ["f 3", "dimmer 35"])] {
        let reply = run(&mut r, name, &lines).unwrap();
        assert!(reply.contains("paused"), "{reply}");
    }
    assert_eq!(output(&r), [0, 0, 0]);
    // One that was on wakes, however often it was opened.
    run(&mut r, "Eve", &["f 1", "dimmer 15"]).unwrap();
    assert_eq!(output(&r), [15, 0, 0]);
}

#[test]
fn only_a_new_value_wakes_a_users_programmer() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2", "dimmer 20", "preset Low"]).unwrap();
    let mut r = reopened(&r.show());
    let reply = run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    assert!(reply.contains("paused"), "{reply}");
    run(&mut r, "Kim", &["delete preset Low"]).unwrap();
    assert_eq!(output(&r), [0, 0, 0]);
    run(&mut r, "Kim", &["dimmer 21"]).unwrap();
    assert_eq!(output(&r), [0, 21, 0]);
}

/// Who and where each change of the history says it was made, oldest first.
fn made_by(r: &Runner) -> Vec<(String, String, String)> {
    let all = r.changes();
    let one = |v: &Value| {
        let get = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        (get("who"), get("from"), get("what"))
    };
    all.as_array().unwrap().iter().rev().map(one).collect()
}

#[test]
fn the_history_names_each_user_and_the_desk() {
    let mut r = runner();
    unhurried(&mut r);
    r.set_who("Anna");
    r.set_from("terminal");
    r.command("f 1", 0).unwrap();
    r.command("dimmer 10", 0).unwrap();
    r.command("store 1", 0).unwrap();
    run(&mut r, "Kim", &["f 2", "dimmer 20", "store 2"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 30", "store 3"]).unwrap();
    // The desk is named again after the users.
    r.set_from("page");
    r.command("name 1 House", 0).unwrap();
    // A user's command that fails is named, and then the desk is as before.
    run(&mut r, "Bo", &["name 9 None"]).unwrap_err();
    r.command("name 2 Hall", 0).unwrap();
    // A macro of a user that goes on after its wait is still theirs.
    run(
        &mut r,
        "Kim",
        &[
            "record",
            "f 4",
            "dimmer 60",
            "wait 0.01",
            "store 4",
            "macro Kims",
        ],
    )
    .unwrap();
    run(&mut r, "Kim", &["clear", "run Kims"]).unwrap();
    assert_eq!(
        r.go_on(Instant::now() + Duration::from_secs(1), 0),
        Vec::<String>::new()
    );
    r.command("name 3 Yard", 0).unwrap();
    let wanted = [
        ("Anna", "terminal", "store 1"),
        ("Kim", "192.168.1.20", "store 2"),
        ("Bo", "192.168.1.21", "store 3"),
        ("Anna", "page", "name 1 House"),
        ("Anna", "page", "name 2 Hall"),
        ("Kim", "192.168.1.20", "store 4"),
        ("Kim", "192.168.1.20", "macro Kims"),
        ("Anna", "page", "name 3 Yard"),
    ];
    let wanted = wanted.map(|(who, from, what)| (who.into(), from.into(), what.into()));
    assert_eq!(made_by(&r), wanted);
}

/// A runner that knows these users, who may change.
fn with_users(name: &str, names: &[&str]) -> (Runner, Users) {
    let home = home(name);
    std::fs::create_dir_all(&home).unwrap();
    let (users, _) = Users::open(&home);
    for name in names {
        tell(&users, &format!("add {name} change")).unwrap();
    }
    let mut r = runner();
    r.set_users(Users::open(&home).0);
    (r, users)
}

fn say(r: &mut Runner, line: &str) -> Result<String, String> {
    match r.command(line, 0)? {
        Reply::Text(text) => Ok(text),
        _ => panic!("{line}"),
    }
}

/// The values in the programmer that is this user's, as the show keeps them:
/// unit, attribute, value and preset.
fn of_user(r: &Runner, name: &str) -> Value {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    let mut all = show["programmers"].as_object().unwrap().values();
    let theirs = all.find(|h| h["user"] == name);
    theirs.map_or(Value::Null, |h| h["values"].clone())
}

fn of_number(r: &Runner, number: u64) -> Value {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    show["programmers"][number.to_string()]["values"].clone()
}

#[test]
fn a_programmer_is_given_to_a_user() {
    let (mut r, _) = with_users("give", &["Kim", "Bo"]);
    for line in ["f 1", "dimmer 40", "preset Low", "use Low", "f 3", "pan 20"] {
        r.command(line, 0).unwrap();
    }
    let source = of_number(&r, 1);
    assert!(source[0][3].is_string(), "{source}");

    // Kim has none yet, and gets one.
    assert_eq!(of_user(&r, "Kim"), Value::Null);
    let reply = say(&mut r, "programmer give 1 kim").unwrap();
    assert_eq!(
        reply,
        "programmer 2 Kim of Kim has a copy of the values of programmer 1"
    );
    assert_eq!(of_user(&r, "Kim"), source);
    assert_eq!(of_number(&r, 1), source);
    // The one at the computer stays in theirs.
    assert!(programmers(&r.view(0).unwrap())[0].2);
    // It is one undo step, which takes away the programmer too.
    r.command("undo", 0).unwrap();
    assert_eq!(of_user(&r, "Kim"), Value::Null);
    assert_eq!(of_number(&r, 1), source);
    r.command("redo", 0).unwrap();
    assert_eq!(of_user(&r, "Kim"), source);

    // What Kim had is replaced, not added to.
    run(&mut r, "Kim", &["clear", "f 2", "dimmer 70"]).unwrap();
    let had = of_user(&r, "Kim");
    say(&mut r, "programmer give 1 Kim").unwrap();
    assert_eq!(of_user(&r, "Kim"), source);
    r.command("undo", 0).unwrap();
    assert_eq!(of_user(&r, "Kim"), had);

    // A user who may change gives too, from any programmer.
    run(&mut r, "Bo", &["programmer give Kim Bo"]).unwrap();
    assert_eq!(of_user(&r, "Bo"), had);
    assert_eq!(of_user(&r, "Kim"), had);
}

#[test]
fn a_paused_programmer_stays_paused_when_given_to() {
    let (mut r, _) = with_users("give-paused", &["Kim"]);
    run(&mut r, "Kim", &["f 2", "dimmer 70", "programmer pause Kim"]).unwrap();
    r.command("f 1", 0).unwrap();
    r.command("dimmer 40", 0).unwrap();
    let reply = say(&mut r, "programmer give 1 Kim").unwrap();
    assert!(reply.ends_with("is paused, so no lamp shows it"), "{reply}");
    assert_eq!(of_user(&r, "Kim"), of_number(&r, 1));
    r.command("programmer pause 1", 0).unwrap();
    assert_eq!(output(&r), [0, 0, 0]);
    run(&mut r, "Kim", &["programmer on Kim"]).unwrap();
    assert_eq!(output(&r), [40, 0, 0]);
}

#[test]
fn a_user_takes_back_only_what_they_gave() {
    let (mut r, _) = with_users("give-undo", &["Kim", "Bo"]);
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    let had = of_user(&r, "Kim");
    r.command("f 1", 0).unwrap();
    r.command("dimmer 40", 0).unwrap();
    say(&mut r, "programmer give 1 Kim").unwrap();
    // Not Kim's to take back, though it is in Kim's programmer.
    let e = run(&mut r, "Kim", &["undo"]).unwrap_err();
    assert!(e.contains("you did yourself"), "{e}");
    r.command("undo", 0).unwrap();
    run(&mut r, "Bo", &["programmer give 1 Kim"]).unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap_err();
    run(&mut r, "Bo", &["undo"]).unwrap();
    assert_eq!(of_user(&r, "Kim"), had);
}

#[test]
fn a_programmer_is_given_only_to_a_user_there_is() {
    let (mut r, users) = with_users("give-names", &["Kim Berg", "7", "Berg", "Wash Kim"]);
    r.command("f 1", 0).unwrap();
    r.command("dimmer 40", 0).unwrap();
    let before = r.show();
    for (line, wrong) in [
        ("programmer give 1 Eve", "there is no user Eve."),
        ("programmer give 9 Berg", "no programmer 9."),
        ("programmer give Nothing Berg", "no programmer Nothing."),
    ] {
        let e = say(&mut r, line).unwrap_err();
        assert!(e.starts_with(wrong), "{line}: {e}");
    }
    assert!(say(&mut r, "programmer give 1").is_err());
    assert_eq!(r.show(), before);

    // A name with spaces, and a user whose name is a number.
    say(&mut r, "programmer give 1 kim berg").unwrap();
    assert_eq!(of_user(&r, "Kim Berg"), of_number(&r, 1));
    say(&mut r, "programmer give 1 7").unwrap();
    assert_eq!(of_user(&r, "7"), of_number(&r, 1));
    r.command("programmer 1 Front Wash", 0).unwrap();
    say(&mut r, "programmer give Front Wash Berg").unwrap();
    assert_eq!(of_user(&r, "Berg"), of_number(&r, 1));

    // Front Wash and Kim, or Front and Wash Kim: the number says which.
    r.command("programmer new Front", 0).unwrap();
    tell(&users, "add Kim change").unwrap();
    let before = r.show();
    let e = say(&mut r, "programmer give Front Wash Kim").unwrap_err();
    assert!(e.contains("more than one way"), "{e}");
    assert_eq!(r.show(), before);
    say(&mut r, "programmer give 1 Wash Kim").unwrap();
    assert_eq!(of_user(&r, "Wash Kim"), of_number(&r, 1));

    // One who is removed gets none, though their programmer is there.
    tell(&users, "remove Berg").unwrap();
    let e = say(&mut r, "programmer give 1 Berg").unwrap_err();
    assert!(e.starts_with("there is no user Berg."), "{e}");
}

#[test]
fn a_programmer_is_given_only_by_the_desk_and_who_may_change() {
    let (mut r, _) = with_users("give-may", &["Kim", "Bo"]);
    r.command("f 1", 0).unwrap();
    r.command("dimmer 40", 0).unwrap();
    let give = "programmer give 1 Kim";
    for right in [Right::Look, Right::Play] {
        let e = r
            .work_as("Bo", at("Bo"), right, None, &[give.into()])
            .unwrap_err();
        assert!(e.contains("right to change"), "{e}");
    }
    assert_eq!(needs(give), Ok(Right::Change));

    // Also a program that may change.
    let (mut apps, _) = Apps::open(&home("give-apps"));
    let order = apps::order("eve change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    let want = Want::Run {
        lines: vec![give.into()],
        task: None,
    };
    let answer = apps.answer(&key, want, &mut r, None).unwrap();
    let e = answer["error"].as_str().unwrap();
    assert!(e.contains("cannot give a programmer"), "{e}");

    // It is not kept for later, by anybody.
    r.command("song add One", 0).unwrap();
    for line in [
        format!("key T {give}"),
        format!("song 1 do {give}"),
        format!("map cc:1:1 do {give}"),
        format!("map cc:1:1 let go {give}"),
    ] {
        assert!(r.command(&line, 0).is_err(), "{line}");
        assert!(run(&mut r, "Bo", &[&line]).is_err(), "{line}");
    }
    r.command("record", 0).unwrap();
    r.command(give, 0).unwrap();
    // It is not in the macro, so there is nothing to keep.
    assert!(r.command("macro Give", 0).is_err());
    r.command("record off", 0).unwrap();
    r.command("record", 0).unwrap();
    r.command("f 2", 0).unwrap();
    r.command("macro Other", 0).unwrap();
    assert!(r.command(&format!("add Other {give}"), 0).is_err());

    // Also in a show file that was edited by hand.
    r.command("song 1 do g", 0).unwrap();
    let mut show: Value = serde_json::from_str(&r.show()).unwrap();
    show["songs"][0]["command"] = json!([{ "text": give }]);
    show["macros"]["macro-1"] = json!([[{ "text": give }]]);
    let mut again = reopened(&show.to_string());
    again.set_users(Users::open(&home("give-may-again")).0);
    for line in ["song go 1", "run Other"] {
        let e = say(&mut again, line).unwrap_err();
        assert!(e.contains("cannot"), "{line}: {e}");
    }
    assert_eq!(of_user(&again, "Kim"), of_user(&r, "Kim"));
}

#[test]
fn a_button_cannot_give_a_programmer() {
    let (mut r, _) = with_users("give-button", &["Kim", "Bo"]);
    let pages = |line: Value| -> Vec<Page> {
        serde_json::from_value(json!([{ "id": "p", "name": "Show", "parts": [
            { "type": "button", "x": 0, "y": 0, "w": 200, "h": 90, "own": { "press": [line] } },
        ] }]))
        .unwrap()
    };
    let whole = json!([{ "text": "programmer give 1 Kim" }]);
    let parted = json!([{ "text": "programmer" }, { "text": "give 1 Kim" }]);
    let count = r.view(0).unwrap()["pages"]["count"].as_u64().unwrap();
    for line in [&whole, &parted] {
        let e = r.set_pages(count, pages(line.clone())).unwrap_err();
        assert!(e.contains("cannot be kept"), "{e}");
        let e = r
            .as_user("Bo", at("Bo"), true, |r| {
                r.set_pages_as(Right::Change, count, pages(line.clone()))
            })
            .unwrap()
            .unwrap_err();
        assert!(e.contains("cannot be kept"), "{e}");
    }
    assert!(r.action("programmer give 1 Kim").is_err());

    // Also not from a show file edited by hand.
    r.set_pages(count, pages(json!([{ "text": "g" }]))).unwrap();
    let mut show: Value = serde_json::from_str(&r.snapshot().dumps()).unwrap();
    show["pages"][0]["parts"][0]["own"]["press"] = json!([whole]);
    let e = Runner::load(PATCH, FIXTURES, PROFILE, &show.to_string(), 0)
        .err()
        .unwrap();
    assert!(e.contains("cannot be kept"), "{e}");
}

#[test]
fn a_number_is_a_programmer_also_for_a_user_of_that_name() {
    let (mut r, _) = with_users("give-seven", &["7", "Kim"]);
    for line in ["programmer 7", "f 1", "dimmer 60"] {
        r.command(line, 0).unwrap();
    }
    run(&mut r, "7", &["f 2", "dimmer 20", "programmer give 7 Kim"]).unwrap();
    assert_eq!(of_user(&r, "Kim"), of_number(&r, 7));
}

#[test]
fn a_user_who_takes_back_stays_in_their_programmer() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    for lines in [
        ["dimmer 30", "undo", "dimmer 50"].as_slice(),
        &["undo", "redo", "dimmer 50"],
    ] {
        run(&mut r, "Kim", lines).unwrap();
        assert_eq!(output(&r), [0, 50, 0], "{lines:?}");
        assert_eq!(programmers(&r.view(0).unwrap()).len(), 2, "{lines:?}");
        assert_eq!(of_user(&r, "Kim").as_array().unwrap().len(), 1);
    }
}

/// The number and name of each cue of the first list.
fn cues(r: &Runner) -> Vec<(String, String)> {
    let view = r.view(0).unwrap();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let one = |c: &Value| (text(&c["number"]), text(&c["name"]));
    view["cues"].as_array().unwrap().iter().map(one).collect()
}

fn numbers(r: &Runner) -> Vec<String> {
    cues(r).into_iter().map(|c| c.0).collect()
}

/// What the buttons Undo and Redo say to the computer, or to a user.
fn buttons(r: &mut Runner, user: Option<&str>) -> (Value, Value) {
    let view = match user {
        Some(name) => state(r, name),
        None => r.view(0).unwrap(),
    };
    (view["undo"].clone(), view["redo"].clone())
}

/// The computer, Kim and Bo each set a lamp and store a cue with it.
fn three() -> Runner {
    let mut r = runner();
    for line in ["f 1", "dimmer 10", "store 1"] {
        r.command(line, 0).unwrap();
    }
    run(&mut r, "Kim", &["f 2", "dimmer 20", "store 2"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 30", "store 3"]).unwrap();
    r
}

#[test]
fn each_takes_back_their_own_while_others_work_on_other_things() {
    let mut r = three();
    assert_eq!(
        buttons(&mut r, Some("Kim")),
        (json!("store 2"), Value::Null)
    );
    assert_eq!(buttons(&mut r, None).0, "store 1");

    let reply = run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(reply, "undone: store 2");
    assert_eq!(numbers(&r), ["1", "3"]);
    assert_eq!(
        buttons(&mut r, Some("Kim")),
        (json!("dimmer 20"), json!("store 2"))
    );
    // Nothing to bring back for the others.
    assert_eq!(buttons(&mut r, Some("Bo")), (json!("store 3"), Value::Null));

    // Also what was set by hand, in their own programmer alone.
    let (bo, desk) = (of_user(&r, "Bo"), of_number(&r, 1));
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [10, 0, 30]);
    assert_eq!((of_user(&r, "Bo"), of_number(&r, 1)), (bo.clone(), desk));
    assert!(programmers(&r.view(0).unwrap())[0].2);
    assert_eq!(state(&mut r, "Kim")["programmer"], 0);
    assert_eq!(state(&mut r, "Kim")["selection"], json!([2]));

    r.command("undo", 0).unwrap();
    assert_eq!(numbers(&r), ["3"]);
    r.command("undo", 0).unwrap();
    assert_eq!(output(&r), [0, 0, 30]);
    assert_eq!(of_user(&r, "Bo"), bo);
    run(&mut r, "Bo", &["undo"]).unwrap();
    assert!(numbers(&r).is_empty());

    // Each brings back theirs, in the order they took them back.
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(output(&r), [0, 20, 30]);
    let reply = run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(reply, "done again: store 2");
    assert_eq!(numbers(&r), ["2"]);
    r.command("redo", 0).unwrap();
    r.command("redo", 0).unwrap();
    run(&mut r, "Bo", &["redo"]).unwrap();
    assert_eq!(numbers(&r), ["1", "2", "3"]);
    assert_eq!(output(&r), [10, 20, 30]);
    let e = run(&mut r, "Kim", &["redo"]).unwrap_err();
    assert!(e.contains("redo"), "{e}");
    // And once more.
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(numbers(&r), ["1", "3"]);
}

#[test]
fn a_step_of_another_on_the_same_thing_is_in_the_way() {
    let mut r = three();
    unhurried(&mut r);
    run(&mut r, "Kim", &["name 1 Kims"]).unwrap();
    run(&mut r, "Bo", &["name 1 Bos"]).unwrap();
    let before = r.show();
    let e = run(&mut r, "Kim", &["undo"]).unwrap_err();
    assert!(e.contains("Bo did \"name 1 Bos\" later"), "{e}");
    assert!(e.contains("cue 1"), "{e}");
    assert_eq!(r.show(), before);
    assert_eq!(buttons(&mut r, Some("Kim")).0, "name 1 Kims");
    run(&mut r, "Bo", &["undo"]).unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(cues(&r)[0].1, "");

    // Redo is refused in the same way.
    r.command("name 1 House", 0).unwrap();
    let before = r.show();
    let e = run(&mut r, "Kim", &["redo"]).unwrap_err();
    assert!(e.contains("name 1 House"), "{e}");
    assert_eq!(r.show(), before);
}

#[test]
fn what_another_gave_is_in_the_way() {
    let (mut r, _) = with_users("undo-give", &["Kim", "Bo"]);
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 30"]).unwrap();
    run(&mut r, "Bo", &["programmer give Bo Kim"]).unwrap();
    let before = r.show();
    let e = run(&mut r, "Kim", &["undo"]).unwrap_err();
    assert!(e.contains("Bo did \"programmer give Bo Kim\" later"), "{e}");
    assert_eq!(r.show(), before);
    // The one who gave takes it back.
    run(&mut r, "Bo", &["undo"]).unwrap();
    assert_eq!(output(&r), [0, 20, 30]);
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [0, 0, 30]);
}

#[test]
fn only_the_computer_can_undo_all() {
    let mut r = three();
    unhurried(&mut r);
    let before = r.show();
    for line in ["undo all", " undo  all "] {
        let e = run(&mut r, "Kim", &[line]).unwrap_err();
        assert!(e.contains("only the person at the computer"), "{e}");
    }
    let (mut apps, _) = Apps::open(&home("undo-all-apps"));
    let order = apps::order("eve change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    for (line, wrong) in [
        ("undo all", "only the person at the computer"),
        // A program takes back only its own.
        ("undo", "you did yourself"),
    ] {
        let want = Want::Run {
            lines: vec![line.into()],
            task: None,
        };
        let answer = apps.answer(&key, want, &mut r, None).unwrap();
        let e = answer["error"].as_str().unwrap();
        assert!(e.contains(wrong), "{e}");
    }
    assert_eq!(r.show(), before);

    let reply = say(&mut r, "undo all").unwrap();
    assert_eq!(reply, "undone: store 3");
    assert_eq!(numbers(&r), ["1", "2"]);
    r.command("redo", 0).unwrap();
    assert_eq!(numbers(&r), ["1", "2", "3"]);
}

#[test]
fn a_movement_is_one_undo_also_when_another_works_during_it() {
    let mut r = runner();
    let drag = |r: &mut Runner, level: &str| {
        let lines = [format!("dimmer {level}")];
        r.work_as("Kim", at("Kim"), Right::Change, Some(7), &lines)
            .unwrap();
    };
    run(&mut r, "Kim", &["f 2"]).unwrap();
    drag(&mut r, "20");
    run(&mut r, "Bo", &["f 3", "dimmer 30"]).unwrap();
    drag(&mut r, "40");
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [0, 0, 30]);
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(output(&r), [0, 40, 30]);
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [0, 0, 30]);
}

#[test]
fn a_redo_stays_when_another_makes_a_change() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2", "dimmer 20", "undo"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 30"]).unwrap();
    assert_eq!(
        buttons(&mut r, Some("Kim")),
        (Value::Null, json!("dimmer 20"))
    );
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(output(&r), [0, 20, 30]);
    // Not after a new step of their own.
    run(&mut r, "Kim", &["undo", "dimmer 50"]).unwrap();
    run(&mut r, "Bo", &["dimmer 35"]).unwrap();
    run(&mut r, "Kim", &["redo"]).unwrap_err();
    assert_eq!(output(&r), [0, 50, 35]);
}

/// One message of a drag by a user, or by the computer without a name.
fn drag(r: &mut Runner, name: &str, gesture: u64, line: &str) {
    match name {
        "" => drop(r.command_in(Some(gesture), line, 0).unwrap()),
        name => drop(
            r.work_as(name, at(name), Right::Change, Some(gesture), &[line.into()])
                .unwrap(),
        ),
    }
}

#[test]
fn two_who_drag_at_once_make_one_step_each() {
    let mut r = three();
    unhurried(&mut r);
    for i in 0..150 {
        drag(&mut r, "Kim", 1, &format!("name 2 Kim{i}"));
        drag(&mut r, "Bo", 2, &format!("name 3 Bo{i}"));
    }
    let names = |r: &Runner| cues(r).into_iter().map(|c| c.1).collect::<Vec<_>>();
    assert_eq!(names(&r), ["", "Kim149", "Bo149"]);
    // The steps follow each other, so that they are there after a restart.
    let mut next = reopened(&r.show());
    let file = Packer::default().pack(r.history());
    assert_eq!(next.remember(&file), Ok(true));
    assert_eq!(next.done_steps(), r.done_steps());
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(names(&r), ["", "", "Bo149"]);
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!(names(&r), ["", "Kim149", "Bo149"]);
    run(&mut r, "Bo", &["undo"]).unwrap();
    assert_eq!(names(&r), ["", "Kim149", ""]);
    run(&mut r, "Kim", &["undo", "undo", "undo"]).unwrap();
    run(&mut r, "Bo", &["undo", "undo"]).unwrap();
    assert_eq!(numbers(&r), ["1"]);
    assert_eq!(output(&r), [10, 0, 0]);

    // When both move the same thing, neither can take the whole of theirs
    // back, so nothing is changed.
    let mut r = three();
    unhurried(&mut r);
    for i in 0..150 {
        drag(&mut r, "Kim", 1, &format!("name 1 Kim{i}"));
        drag(&mut r, "Bo", 2, &format!("name 1 Bo{i}"));
    }
    let before = r.show();
    for (name, other) in [("Kim", "Bo"), ("Bo", "Kim")] {
        let e = run(&mut r, name, &["undo"]).unwrap_err();
        assert!(e.contains(&format!("{other} did \"name 1 {other}")), "{e}");
        assert!(e.contains("cue 1"), "{e}");
        assert_eq!(r.show(), before);
    }
    // The computer takes it back piece by piece.
    r.command("undo all", 0).unwrap();
    assert_eq!(cues(&r)[0].1, "Kim149");

    // And for what is set by hand.
    let mut r = three();
    unhurried(&mut r);
    for i in 0..150 {
        drag(&mut r, "Kim", 1, &format!("dimmer {}", i % 90));
        drag(&mut r, "", 2, &format!("dimmer {}", i % 80));
    }
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(output(&r), [69, 20, 30]);
    r.command("undo", 0).unwrap();
    assert_eq!(output(&r), [10, 20, 30]);
}

#[test]
fn every_redo_is_still_there_after_another_makes_a_change() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 2"]).unwrap();
    for i in 0..180 {
        run(&mut r, "Kim", &[&format!("dimmer {}", 1 + i % 50)]).unwrap();
    }
    for _ in 0..180 {
        run(&mut r, "Kim", &["undo"]).unwrap();
    }
    run(&mut r, "Bo", &["f 3", "dimmer 30"]).unwrap();
    for i in 0..180 {
        let done = run(&mut r, "Kim", &["redo"]);
        assert!(done.is_ok(), "{i}: {done:?}");
    }
    assert_eq!(output(&r), [0, 30, 30]);
    // And all of them can be taken back once more.
    for i in 0..180 {
        let done = run(&mut r, "Kim", &["undo"]);
        assert!(done.is_ok(), "{i}: {done:?}");
    }
    assert_eq!(output(&r), [0, 0, 30]);
}

#[test]
fn undo_all_stops_the_macro_of_the_step_that_it_takes_back() {
    let mut r = runner();
    for line in [
        "record",
        "f 1",
        "dimmer 50",
        "wait 9",
        "clear",
        "macro Slow",
    ] {
        r.command(line, 0).unwrap();
    }
    r.command("clear", 0).unwrap();
    run(&mut r, "Kim", &["f 2", "dimmer 20"]).unwrap();
    r.command("run Slow", 0).unwrap();
    // Taken back from under the step of the macro.
    run(&mut r, "Kim", &["undo"]).unwrap();
    let waiting = |r: &Runner| r.view(0).unwrap()["waiting"].as_array().unwrap().len();
    assert_eq!(waiting(&r), 1);
    let reply = say(&mut r, "undo all").unwrap();
    assert_eq!(reply, "undone: run Slow");
    assert_eq!(waiting(&r), 0);
}

#[test]
fn a_program_that_takes_back_never_changes_where_light_is_sent() {
    // Only a show file that was edited by hand has a macro that does this.
    let mut r = runner();
    for line in ["record", "f 1", "macro Out"] {
        r.command(line, 0).unwrap();
    }
    let mut show: Value = serde_json::from_str(&r.show()).unwrap();
    show["macros"]["macro-1"] = json!([[{ "text": "output all artnet 127.0.0.2" }]]);
    let mut r = reopened(&show.to_string());
    r.command("f 2", 0).unwrap();
    let (mut apps, _) = Apps::open(&home("output-apps"));
    let order = apps::order("eve change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    let mut ask = |r: &mut Runner, line: &str| {
        let want = Want::Run {
            lines: vec![line.into()],
            task: None,
        };
        let answer = apps.answer(&key, want, r, None).unwrap();
        answer["error"].as_str().unwrap_or_default().to_string()
    };
    let outputs = |r: &Runner| r.view(0).unwrap()["outputs"].clone();
    let before = outputs(&r);
    assert_eq!(ask(&mut r, "run Out"), "");
    let moved = outputs(&r);
    assert_ne!(moved, before);
    let e = ask(&mut r, "undo");
    assert!(e.contains("where the light is sent"), "{e}");
    assert_eq!(outputs(&r), moved);
}

#[test]
fn a_refused_redo_says_whose_step_and_what() {
    let mut r = three();
    unhurried(&mut r);
    // The computer takes back what Kim did: it is not for Kim to bring back.
    for _ in 0..3 {
        r.command("undo all", 0).unwrap();
    }
    let e = run(&mut r, "Kim", &["redo"]).unwrap_err();
    assert!(e.contains("did \"undo: store 2\""), "{e}");

    // What another did since is in the way.
    let mut r = three();
    unhurried(&mut r);
    run(&mut r, "Kim", &["name 2 Kims", "undo"]).unwrap();
    run(&mut r, "Bo", &["delete cue 2"]).unwrap();
    let before = r.show();
    let e = run(&mut r, "Kim", &["redo"]).unwrap_err();
    assert!(e.contains("Bo did \"delete cue 2\" later"), "{e}");
    assert_eq!(r.show(), before);
}

/// Kim drags while Bo works, and both make steps of show and of values.
fn drag_with_group() -> Runner {
    let mut r = runner();
    run(&mut r, "Bo", &["f 2", "dimmer 20", "store 1"]).unwrap();
    for line in ["f 1", "dimmer 30", "group 1 G"] {
        drag(&mut r, "Kim", 1, line);
    }
    run(&mut r, "Bo", &["dimmer 40"]).unwrap();
    drag(&mut r, "Kim", 1, "dimmer 50");
    r
}

/// The same show and history, after a restart.
fn restarted(r: &Runner) -> Runner {
    let mut next = reopened(&r.show());
    let file = Packer::default().pack(r.history());
    assert_eq!(next.remember(&file), Ok(true));
    next.set_users(Users::open(&home("restarted")).0);
    next
}

#[test]
fn the_history_of_an_interrupted_drag_is_kept() {
    let mut r = drag_with_group();
    let groups = |r: &Runner| r.view(0).unwrap()["groups"].as_array().unwrap().len();
    assert_eq!(groups(&r), 1);
    let mut next = restarted(&r);
    assert_eq!(next.done_steps(), r.done_steps());
    run(&mut next, "Kim", &["undo"]).unwrap();
    assert_eq!(groups(&next), 0);
    assert_eq!(numbers(&next), ["1"]);

    // All of the drag is one step, also what was set by hand.
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(groups(&r), 0);
    assert_eq!(output(&r), [0, 40, 0]);
    let next = restarted(&r);
    assert_eq!(next.done_steps(), r.done_steps());
    run(&mut r, "Kim", &["redo"]).unwrap();
    assert_eq!((groups(&r), output(&r)), (1, [50, 40, 0]));
    restarted(&r);

    // Also with the steps that a program makes for one task.
    let mut r = runner();
    let (mut apps, _) = Apps::open(&home("task-apps"));
    let order = apps::order("eve change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    let mut ask = |r: &mut Runner, lines: &[&str]| {
        let want = Want::Run {
            lines: lines.iter().map(|l| l.to_string()).collect(),
            task: Some("front".into()),
        };
        let answer = apps.answer(&key, want, r, None).unwrap();
        assert!(answer["error"].is_null(), "{answer}");
    };
    ask(&mut r, &["f 1", "dimmer 30", "group 1 G"]);
    run(&mut r, "Bo", &["f 2", "dimmer 40", "store 1"]).unwrap();
    ask(&mut r, &["group 2 H"]);
    assert_eq!(restarted(&r).done_steps(), r.done_steps());
}

#[test]
fn an_undo_of_an_interrupted_drag_never_takes_the_work_of_another() {
    let mut r = three();
    unhurried(&mut r);
    drag(&mut r, "Kim", 7, "name 1 KimA");
    run(&mut r, "Bo", &["tempo 1 90"]).unwrap();
    drag(&mut r, "Kim", 7, "name 1 KimB");
    let before = r.show();
    let e = run(&mut r, "Kim", &["undo"]).unwrap_err();
    assert!(e.contains("Bo did \"tempo 1 90\" later"), "{e}");
    assert!(e.contains("cue 1"), "{e}");
    assert_eq!(r.show(), before);
    // Nor does Bo take the later name of Kim.
    let e = run(&mut r, "Bo", &["undo"]).unwrap_err();
    assert!(e.contains("Kim did \"name 1 KimB\" later"), "{e}");
    assert_eq!(r.show(), before);
    // Step by step, the computer can.
    r.command("undo all", 0).unwrap();
    run(&mut r, "Bo", &["undo"]).unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(cues(&r)[0].1, "");
}

#[test]
fn a_long_interrupted_drag_pushes_no_earlier_step_out() {
    let mut r = three();
    for i in 0..300 {
        drag(&mut r, "Kim", 1, &format!("name 2 Kim{i}"));
        drag(&mut r, "Bo", 2, &format!("name 3 Bo{i}"));
    }
    r.command("undo", 0).unwrap();
    assert_eq!(numbers(&r), ["2", "3"]);
}

/// A runner with the users Kim and Bo, and where their file is.
fn limited(name: &str) -> (Runner, PathBuf) {
    let home = home(name);
    let (users, _) = Users::open(&home);
    tell(&users, "add Kim play").unwrap();
    tell(&users, "add Bo change").unwrap();
    let mut r = runner();
    r.set_users(Users::open(&home).0);
    (r, home)
}

/// Do a command as the program does, with what it asks of the users.
fn typed(r: &mut Runner, home: &Path, line: &str) -> Result<String, String> {
    match r.command(line, 0)? {
        Reply::Users(order) => Users::open(home).0.order(order).map(|done| done.0),
        Reply::Text(text) => Ok(text),
        _ => panic!("{line}"),
    }
}

fn typed_all(r: &mut Runner, home: &Path, lines: &[&str]) {
    for line in lines {
        typed(r, home, line).unwrap_or_else(|e| panic!("{line}: {e}"));
    }
}

fn kim(r: &mut Runner, home: &Path) -> String {
    let users = typed(r, home, "users").unwrap();
    users.lines().next().unwrap().to_string()
}

const SHOW: [&str; 4] = ["f 1", "group Front", "group Back wash", "list 2 Song"];

#[test]
fn a_user_is_limited_and_all_takes_it_away() {
    let (mut r, home) = limited("limits");
    typed_all(&mut r, &home, &SHOW);
    let said = typed(&mut r, &home, "user kim units front, 2").unwrap();
    assert_eq!(
        said,
        "Kim is limited to units: group 1 Front, group 2 Back wash"
    );
    typed_all(&mut r, &home, &["user Kim attributes colour, dimmer"]);
    typed_all(&mut r, &home, &["user Kim lists Song, 1"]);
    assert_eq!(
        kim(&mut r, &home),
        "Kim: may play; units: group 1 Front, group 2 Back wash; \
         attributes: dimmer, colour; lists: list 2 Song, list 1"
    );
    for (line, left) in [
        ("user Kim units all", "; attributes: dimmer, colour; lists:"),
        ("user Kim attributes all", "Kim: may play; lists:"),
        ("user Kim lists all", "Kim: may play"),
    ] {
        typed_all(&mut r, &home, &[line]);
        assert!(kim(&mut r, &home).contains(left), "{line}");
    }
    assert_eq!(kim(&mut r, &home), "Kim: may play");
    for line in [
        "user Kim units",
        "user Kim units Nothing",
        "user Kim units Front Back wash",
        "user Kim units Front,",
        "user Kim units all, Front",
        "user Kim attributes gobo",
        "user Kim attributes dimmer all",
        "user Kim lists 7",
        "user Eve lists 1",
    ] {
        assert!(typed(&mut r, &home, line).is_err(), "{line}");
    }
    assert_eq!(kim(&mut r, &home), "Kim: may play");
}

#[test]
fn a_limit_follows_its_group_and_leaves_the_show_alone() {
    let (mut r, home) = limited("follows");
    typed_all(&mut r, &home, &SHOW);
    r.saved();
    let show = r.show();
    typed_all(
        &mut r,
        &home,
        &["user Kim units Front", "user Kim lists 2", "users"],
    );
    assert!(r.is_saved());
    assert_eq!(r.show(), show);
    // The last step is still the one from before.
    typed_all(&mut r, &home, &["undo"]);
    assert!(!r.show().contains("Song"));
    typed_all(&mut r, &home, &["redo"]);

    typed_all(&mut r, &home, &["name group 1 Stage", "name list 2 Encore"]);
    let renamed = "Kim: may play; units: group 1 Stage; lists: list 2 Encore";
    assert_eq!(kim(&mut r, &home), renamed);

    // The same show, saved and opened again.
    let mut again = reopened(&r.show());
    again.set_users(Users::open(&home).0);
    assert_eq!(kim(&mut again, &home), renamed);

    let gone = "Kim: may play; units: nothing (1 not in this show); \
                lists: nothing (1 not in this show)";
    typed_all(&mut r, &home, &["delete group 1", "delete list 2"]);
    assert_eq!(kim(&mut r, &home), gone);
    typed_all(&mut r, &home, &["group New", "list 3 Other"]);
    assert_eq!(kim(&mut r, &home), gone);
}

#[test]
fn another_show_gives_what_has_the_id_there_or_nothing() {
    let (mut r, home) = limited("another");
    typed_all(&mut r, &home, &SHOW);
    typed_all(&mut r, &home, &["user Kim units Front", "user Kim lists 2"]);

    // Without those ids there is nothing, not everything.
    let mut empty = runner();
    empty.set_users(Users::open(&home).0);
    assert_eq!(
        kim(&mut empty, &home),
        "Kim: may play; units: nothing (1 not in this show); \
         lists: nothing (1 not in this show)"
    );
    // With them, it is what has them there, and no more.
    let mut other = runner();
    other.set_users(Users::open(&home).0);
    typed_all(
        &mut other,
        &home,
        &["f 2", "group Rear", "group Side", "list 2 Dance"],
    );
    assert_eq!(
        kim(&mut other, &home),
        "Kim: may play; units: group 1 Rear; lists: list 2 Dance"
    );
}

#[test]
fn a_limit_is_never_guessed() {
    let (mut r, home) = limited("unclear");
    typed_all(&mut r, &home, &SHOW);
    for name in ["Kim units", "add Bo", "remove Kim"] {
        typed_all(&mut r, &home, &[&format!("user add {name} look")]);
    }
    for line in ["user Kim units units Front", "user add Bo units change"] {
        let e = typed(&mut r, &home, line).unwrap_err();
        assert!(e.contains("double quotes"), "{line}: {e}");
    }
    // Only one meaning, as there is no user "Kim lists 2" to take away.
    let done = typed(&mut r, &home, "user remove Kim lists 2").unwrap();
    assert_eq!(done, "remove Kim is limited to lists: list 2 Song");
    typed_all(&mut r, &home, &["user \"add Bo\" units Front"]);
    assert!(typed(&mut r, &home, "users")
        .unwrap()
        .contains("add Bo: may look; units: group 1 Front"));
    // Two lists with one name, and a name with a comma in it.
    typed_all(&mut r, &home, &["list 3 song", "group Front, Back wash"]);
    for line in ["user Kim lists Song", "user Kim units Front, Back wash"] {
        assert!(typed(&mut r, &home, line).is_err(), "{line}");
    }
    typed_all(&mut r, &home, &["user Kim units 3", "user Kim lists 3"]);
    // A list that is called all.
    typed_all(&mut r, &home, &["name list 3 all"]);
    let e = typed(&mut r, &home, "user Kim lists all").unwrap_err();
    assert!(e.starts_with("list 3 is called all"), "{e}");
}

#[test]
fn older_files_of_users_open() {
    let home = home("older");
    std::fs::create_dir_all(&home).unwrap();
    let file = home.join("users.json");
    let key = "a".repeat(64);
    let old = format!(r#"[{{"name":"Kim","role":"play","key":"{key}"}}]"#);
    std::fs::write(&file, &old).unwrap();
    let (users, wrong) = Users::open(&home);
    assert_eq!(wrong, None);
    assert_eq!(users.order(Order::List).unwrap().0, "Kim: may play");
    // Without limits, nothing more is written.
    tell(&users, "add Bo look").unwrap();
    let new = std::fs::read_to_string(&file).unwrap();
    assert!(!new.contains("units") && !new.contains("lists"), "{new}");

    // An empty limit is nothing, and one that cannot be is refused.
    let with = |limit: &str| old.replace("}]", &format!(",{limit}}}]"));
    std::fs::write(&file, with(r#""units":[],"attributes":[]"#)).unwrap();
    assert_eq!(
        users.order(Order::List).unwrap().0,
        "Kim: may play; units: nothing; attributes: nothing"
    );
    for limit in [
        format!(r#""attributes":["{key}"]"#),
        format!(r#""lists":["{key}"]"#),
    ] {
        std::fs::write(&file, with(&limit)).unwrap();
        let e = users.order(Order::List).unwrap_err();
        assert!(e.contains("users.json") && !e.contains(&key), "{e}");
    }
}

#[test]
fn compound_operator_line_respects_unit_limits_and_rolls_back() {
    let (mut r, home) = limited("operator_words");
    typed_all(&mut r, &home, &SHOW);
    typed_all(&mut r, &home, &["user Bo units Front"]);
    run(&mut r, "Bo", &["Fixture 1 At 20"]).unwrap();
    let before = state(&mut r, "Bo");
    assert!(run(&mut r, "Bo", &["Fixture 1 Plus 2 At 90"]).is_err());
    let after = state(&mut r, "Bo");
    assert_eq!(before["selection"], after["selection"]);
    assert_eq!(before["units"], after["units"]);
}

#[test]
fn network_operator_switches_ten_named_programmers_independently() {
    let mut r = runner();
    run(&mut r, "Kim", &["f 1", "dimmer 10"]).unwrap();
    run(&mut r, "Bo", &["f 3", "dimmer 35"]).unwrap();
    let mut hands = vec![];
    for i in 1..=10 {
        let name = format!("programmer new Look {i}");
        let unit = if i % 2 == 0 { "f 2" } else { "f 1" };
        let value = format!("dimmer {}", i * 5);
        run(&mut r, "Kim", &[&name, unit, &value]).unwrap();
        let view = state(&mut r, "Kim");
        let chosen = view["programmers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["chosen"] == true)
            .unwrap();
        hands.push(chosen["number"].as_u64().unwrap());
        assert_eq!(chosen["user"], "Kim");
    }
    let before = output(&r);
    for (i, n) in hands.iter().enumerate() {
        run(&mut r, "Kim", &[&format!("programmer {n}")]).unwrap();
        let view = state(&mut r, "Kim");
        assert_eq!(view["selection"], json!([if i % 2 == 0 { 1 } else { 2 }]));
        assert_eq!(
            view["programmers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|h| h["chosen"] == true)
                .unwrap()["number"],
            *n
        );
        assert_eq!(output(&r), before);
        let observer = state(&mut r, "Eve");
        let all = observer["programmers"].as_array().unwrap();
        assert!(all.iter().all(|h| h["mine"] == false));
        assert_eq!(
            all.iter()
                .filter(|h| h["user"] == "Kim" && h["editing"] == true)
                .count(),
            1
        );
        assert!(all
            .iter()
            .any(|h| h["number"] == *n && h["editing"] == true));
        assert_eq!(
            all.iter()
                .map(|h| h["mix_wins"].as_u64().unwrap())
                .sum::<u64>(),
            3
        );
        assert_eq!(state(&mut r, "Bo")["selection"], json!([3]));
    }
    let n = hands[0];
    assert!(run(&mut r, "Bo", &[&format!("programmer {n}")]).is_err());
    assert!(run(&mut r, "Bo", &[&format!("programmer pause {n}")]).is_err());
    assert!(r
        .work_as(
            "Eve",
            at("Eve"),
            Right::Look,
            None,
            &["programmer new Forbidden".into()]
        )
        .is_err());
    assert_eq!(output(&r), before);
    run(&mut r, "Kim", &[&format!("programmer {n}"), "clear"]).unwrap();
    assert_eq!(state(&mut r, "Kim")["programmer"], 0);
    assert_eq!(state(&mut r, "Bo")["programmer"], 1);
    // All named programmers and ownership persist even if empty; editing context is session-local.
    let mut next = reopened(&r.show());
    let view = state(&mut next, "Kim");
    assert_eq!(
        view["programmers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["user"] == "Kim")
            .count(),
        11
    );
}

#[test]
fn a_waiting_macro_never_resumes_in_a_different_programmer() {
    let mut r = runner();
    run(
        &mut r,
        "Kim",
        &["record", "f 1", "wait 0.01", "dimmer 90", "macro Waited"],
    )
    .unwrap();
    run(
        &mut r,
        "Kim",
        &[
            "clear",
            "run Waited",
            "programmer new Other",
            "f 2",
            "dimmer 30",
        ],
    )
    .unwrap();
    let before = output(&r);
    let errors = r.go_on(Instant::now() + Duration::from_secs(1), 0);
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].contains("editing programmer changed"),
        "{errors:?}"
    );
    assert_eq!(output(&r), before);
}

#[test]
fn designer_returns_color_to_origin_while_operator_edits_position() {
    let (mut r, users) = with_users("designer-handover", &["Kim", "Bo"]);
    tell(&users, "add Designer look").unwrap();
    unhurried(&mut r);
    run(
        &mut r,
        "Kim",
        &[
            "Fixture 1 Thru 2",
            "Store Group 201",
            "cyan 20",
            "dimmer 30",
        ],
    )
    .unwrap();
    let chosen = |view: &Value| {
        view["programmers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["chosen"] == true)
            .unwrap()["number"]
            .as_u64()
            .unwrap()
    };
    let origin = chosen(&state(&mut r, "Kim"));
    run(&mut r, "Kim", &["Group 201 Color Delegate Please"]).unwrap();
    let view = state(&mut r, "Kim");
    let id = view["delegations"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(view["delegations"][0]["programmer"], origin);
    assert_eq!(view["delegations"][0]["designer"], "Designer");
    run(
        &mut r,
        "Kim",
        &["programmer new Position", "Fixture 1", "pan 20"],
    )
    .unwrap();
    let position = chosen(&state(&mut r, "Kim"));
    assert_ne!(origin, position);
    run(&mut r, "Bo", &["Fixture 3", "dimmer 40"]).unwrap();
    tell(&users, "add Eve look").unwrap();
    let look = |r: &mut Runner, user: &str, cmd: String| {
        r.work_as(user, at(user), Right::Look, None, &[cmd])
    };
    let show_before = r.show();
    let position_before = of_number(&r, position);
    let origin_before = of_number(&r, origin);
    assert!(look(&mut r, "Eve", format!("delegate set {id} cyan 90")).is_err());
    assert!(look(&mut r, "Eve", format!("delegate done {id}")).is_err());
    assert!(look(&mut r, "Designer", format!("delegate set {id} dimmer 90")).is_err());
    assert!(look(&mut r, "Designer", "cyan 80".into()).is_err());
    assert!(run(&mut r, "Kim", &["cyan 50"]).is_err());
    assert_eq!(r.show(), show_before);
    look(&mut r, "Designer", format!("delegate set {id} cyan 70")).unwrap();
    assert_eq!(r.show(), show_before, "preview is not stored");
    let sheet = r
        .as_user("Designer", at("Designer"), false, |r| {
            r.designer_sheet(0, 0)
        })
        .unwrap()
        .unwrap();
    let row = sheet["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["fixture"] == "1" && row["attribute"] == "cyan")
        .unwrap();
    assert_eq!(row["winner"], origin);
    assert_eq!(row["sources"][0]["preview"], true);
    assert_eq!(row["output"], 45875);
    assert!(sheet["programmers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["number"] == position && p["selection"] == json!(["1"])));
    let levels_before = r.view(0).unwrap()["units"].clone();
    look(&mut r, "Designer", format!("delegate done {id}")).unwrap();
    assert_ne!(of_number(&r, origin), origin_before);
    assert_eq!(of_number(&r, position), position_before);
    assert_eq!(chosen(&state(&mut r, "Kim")), position);
    assert_eq!(
        r.view(0).unwrap()["units"],
        levels_before,
        "handover must not change output"
    );
    assert_eq!(state(&mut r, "Kim")["delegations"][0]["status"], "returned");
    assert!(of_user(&r, "Designer").is_null());
    run(
        &mut r,
        "Kim",
        &[&format!("programmer {origin}"), "Store Palette Color 202"],
    )
    .unwrap();
    let saved: Value = serde_json::from_str(&r.show()).unwrap();
    assert_eq!(saved["palettes"].as_object().unwrap().len(), 1);
    assert_eq!(output(&r), [30, 30, 40]);

    // Multiple non-overlapping scopes may be previewed; cancellation doesn't touch the others.
    run(
        &mut r,
        "Kim",
        &["Group 201 Color Delegate To Designer Please"],
    )
    .unwrap();
    let color_id = state(&mut r, "Kim")["delegations"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &mut r,
        "Bo",
        &["Fixture 3 Intensity Delegate To Designer Please"],
    )
    .unwrap();
    let pending = state(&mut r, "Bo")["delegations"]
        .as_array()
        .unwrap()
        .clone();
    let dim_id = pending
        .iter()
        .find(|r| r["owner"] == "Bo" && r["status"] == "pending")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    look(
        &mut r,
        "Designer",
        format!("delegate set {color_id} cyan 90"),
    )
    .unwrap();
    look(
        &mut r,
        "Designer",
        format!("delegate set {dim_id} dimmer 80"),
    )
    .unwrap();
    assert_eq!(output(&r), [30, 30, 80]);
    run(&mut r, "Bo", &[&format!("delegate cancel {dim_id}")]).unwrap();
    assert_eq!(output(&r), [30, 30, 40]);
    look(&mut r, "Designer", format!("delegate cancel {color_id}")).unwrap();
    assert_eq!(of_number(&r, position), position_before);
    assert_eq!(r.view(0).unwrap()["units"], levels_before);

    run(
        &mut r,
        "Kim",
        &["Group 201 Color Delegate To Designer Please"],
    )
    .unwrap();
    let pending = state(&mut r, "Kim")["delegations"]
        .as_array()
        .unwrap()
        .clone();
    let id = pending.iter().find(|r| r["status"] == "pending").unwrap()["id"]
        .as_str()
        .unwrap();
    tell(&users, "remove Designer").unwrap();
    tell(&users, "add Designer look").unwrap();
    assert!(look(&mut r, "Designer", format!("delegate set {id} cyan 80")).is_err());
    assert!(look(&mut r, "Designer", format!("delegate done {id}")).is_err());
    assert!(look(&mut r, "Designer", format!("delegate cancel {id}")).is_err());
    run(&mut r, "Kim", &[&format!("delegate cancel {id}")]).unwrap();
}

#[test]
fn operator_merges_only_owned_fixed_programmers_without_deleting_source() {
    let (mut r, _) = with_users("merge-owned", &["Kim", "Bo"]);
    unhurried(&mut r);
    run(
        &mut r,
        "Kim",
        &[
            "Fixture 1",
            "dimmer 35",
            "programmer new Other",
            "Fixture 2",
            "dimmer 70",
        ],
    )
    .unwrap();
    let v = state(&mut r, "Kim");
    let hands = v["programmers"].as_array().unwrap();
    let source = hands
        .iter()
        .find(|h| h["user"] == "Kim" && h["chosen"] == false)
        .unwrap()["number"]
        .as_u64()
        .unwrap();
    let dest = hands.iter().find(|h| h["chosen"] == true).unwrap()["number"]
        .as_u64()
        .unwrap();
    let before = of_number(&r, source);
    run(&mut r, "Kim", &[&format!("programmer merge {source}")]).unwrap();
    assert_eq!(of_number(&r, source), before);
    assert_eq!(of_number(&r, dest).as_array().unwrap().len(), 2);
    assert_eq!(output(&r), [35, 70, 0]);
    run(&mut r, "Bo", &["Fixture 3", "dimmer 75"]).unwrap();
    assert!(run(&mut r, "Bo", &[&format!("programmer merge {source}")]).is_err());
    assert_eq!(output(&r), [35, 70, 75]);
}

/// Kim has cyan 10 on fixture 1 and has delegated colour, and cue 1 has cyan 50.
fn delegated_over_cue(name: &str) -> (Runner, String) {
    let (mut r, users) = with_users(name, &["Kim", "Bo"]);
    tell(&users, "add Designer look").unwrap();
    unhurried(&mut r);
    run(
        &mut r,
        "Bo",
        &["Fixture 1", "cyan 50", "Store Cue 1", "clear"],
    )
    .unwrap();
    run(&mut r, "Kim", &["Fixture 1", "cyan 10"]).unwrap();
    run(
        &mut r,
        "Kim",
        &["Fixture 1 Color Delegate To Designer Please"],
    )
    .unwrap();
    let id = state(&mut r, "Kim")["delegations"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    (r, id)
}

fn design(r: &mut Runner, line: &str) {
    let lines = [line.to_string()];
    r.work_as("Designer", at("Designer"), Right::Look, None, &lines)
        .unwrap();
}

fn cyan(r: &Runner) -> u64 {
    let view = r.view(0).unwrap();
    (view["units"][0]["levels"]["cyan"].as_u64().unwrap() * 100 + 32767) / 65535
}

fn go(r: &mut Runner) {
    run(r, "Bo", &["g"]).unwrap();
}

fn cancel(r: &mut Runner, by: &str, id: &str) {
    let line = format!("delegate cancel {id}");
    match by {
        "designer" => design(r, &line),
        "operator" => drop(run(r, "Kim", &[&line]).unwrap()),
        _ => drop(r.command(&line, 3_600_000_000).unwrap()),
    }
}

#[test]
fn cancelled_preview_does_not_bring_an_old_value_over_a_cue() {
    for by in ["designer", "operator", "desk"] {
        // A cue takes the preview.
        let (mut r, id) = delegated_over_cue(&format!("cancel-taken-{by}"));
        design(&mut r, &format!("delegate set {id} cyan 90"));
        assert_eq!(cyan(&r), 90);
        go(&mut r);
        assert_eq!(cyan(&r), 50);
        cancel(&mut r, by, &id);
        assert_eq!(cyan(&r), 50, "{by}");
        // The value is the operator's still, and new when it is given again.
        run(&mut r, "Kim", &["cyan 10"]).unwrap();
        assert_eq!(cyan(&r), 10, "{by}");

        // A cue had it before the preview.
        let (mut r, id) = delegated_over_cue(&format!("cancel-had-{by}"));
        go(&mut r);
        design(&mut r, &format!("delegate set {id} cyan 90"));
        assert_eq!(cyan(&r), 90);
        cancel(&mut r, by, &id);
        assert_eq!(cyan(&r), 50, "{by}");

        // A cue takes one preview, and another follows.
        let (mut r, id) = delegated_over_cue(&format!("cancel-again-{by}"));
        design(&mut r, &format!("delegate set {id} cyan 90"));
        go(&mut r);
        design(&mut r, &format!("delegate set {id} cyan 80"));
        assert_eq!(cyan(&r), 80);
        // Nobody else can set it by hand meanwhile.
        assert!(run(&mut r, "Kim", &["cyan 30"]).is_err());
        cancel(&mut r, by, &id);
        assert_eq!(cyan(&r), 50, "{by}");

        // No cue takes it.
        let (mut r, id) = delegated_over_cue(&format!("cancel-free-{by}"));
        design(&mut r, &format!("delegate set {id} cyan 90"));
        cancel(&mut r, by, &id);
        assert_eq!(cyan(&r), 10, "{by}");
        go(&mut r);
        assert_eq!(cyan(&r), 50, "{by}");
    }
}

#[test]
fn returned_values_go_over_a_cue_that_took_the_preview() {
    let (mut r, id) = delegated_over_cue("done-taken");
    design(&mut r, &format!("delegate set {id} cyan 90"));
    go(&mut r);
    assert_eq!(cyan(&r), 50);
    design(&mut r, &format!("delegate done {id}"));
    assert_eq!(cyan(&r), 90);
}

/// The values in each programmer of the show, by number.
fn all_values(r: &Runner) -> Vec<(String, Value)> {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    let all = show["programmers"].as_object().unwrap().iter();
    all.map(|(n, h)| (n.clone(), h["values"].clone())).collect()
}

/// A desk on the engine that goes on, with these users.
fn joined(stage: &Stage, show: &str, users: &str) -> Runner {
    let mut r = reopened(show);
    r.set_users(Users::open(&home(users)).0);
    let client = Client::find(&stage.home.join("engine.json")).unwrap();
    r.connect(client.expect("an engine that goes on")).unwrap();
    r
}

#[test]
fn a_restart_during_a_preview_keeps_each_programmer_and_no_preview() {
    let stage = Stage::new("engine of a preview");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("save\n");
    desk.until("saved");
    desk.child.kill().unwrap();
    drop(desk);

    let (mut r, users) = with_users("restart-preview", &["Kim", "Bo"]);
    tell(&users, "add Designer look").unwrap();
    unhurried(&mut r);
    let client = Client::find(&stage.home.join("engine.json")).unwrap();
    r.connect(client.unwrap()).unwrap();
    run(
        &mut r,
        "Bo",
        &["Fixture 1", "magenta 60", "Store Cue 1", "clear"],
    )
    .unwrap();
    run(&mut r, "Bo", &["Fixture 3", "dimmer 40"]).unwrap();
    run(
        &mut r,
        "Kim",
        &["Fixture 1", "cyan 10", "magenta 5", "dimmer 30"],
    )
    .unwrap();
    // The cue has had magenta since before the preview.
    run(&mut r, "Bo", &["g"]).unwrap();
    run(
        &mut r,
        "Kim",
        &["Fixture 1 Color Delegate To Designer Please"],
    )
    .unwrap();
    let id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
    let id = id.as_str().unwrap();
    let before = all_values(&r);
    let levels = r.view(0).unwrap()["units"].clone();
    for line in ["cyan 90", "magenta 20", "yellow 50"] {
        design(&mut r, &format!("delegate set {id} {line}"));
    }
    effect(&mut r, id, "wave yellow 100").unwrap();
    assert_ne!(r.view(0).unwrap()["units"], levels);
    let show = r.show();
    drop(r);

    let r = joined(&stage, &show, "restart-preview");
    assert_eq!(all_values(&r), before);
    assert_eq!(r.view(0).unwrap()["units"], levels);
}

#[test]
fn a_restart_takes_the_newest_value_into_the_programmer_that_had_it() {
    let stage = Stage::new("engine of newer values");
    let mut desk = Desk::open(stage.send("a.json"));
    desk.say("save\n");
    desk.until("saved");
    desk.child.kill().unwrap();
    drop(desk);

    let (mut r, _) = with_users("restart-newest", &["Kim", "Bo"]);
    unhurried(&mut r);
    let client = Client::find(&stage.home.join("engine.json")).unwrap();
    r.connect(client.unwrap()).unwrap();
    run(&mut r, "Kim", &["Fixture 1", "dimmer 30", "pan 20"]).unwrap();
    run(&mut r, "Bo", &["Fixture 3", "dimmer 40"]).unwrap();
    let saved = r.show();
    // Changed after the show was last kept.
    run(&mut r, "Kim", &["dimmer 50"]).unwrap();
    let newest = all_values(&r);
    drop(r);

    let r = joined(&stage, &saved, "restart-newest");
    assert_eq!(all_values(&r), newest);
    assert_eq!(output(&r), [50, 0, 40]);
}

#[test]
fn one_undo_of_the_owner_takes_back_what_was_returned() {
    // Also when another user has set something after the values were returned.
    for (owner, after) in [
        ("Kim", false),
        ("Kim", true),
        ("desk", false),
        ("desk", true),
    ] {
        let name = format!("undo-returned-{owner}-{after}");
        let (mut r, users) = with_users(&name, &["Kim", "Bo"]);
        tell(&users, "add Designer look").unwrap();
        unhurried(&mut r);
        let act = |r: &mut Runner, lines: &[&str]| {
            for line in lines {
                match owner {
                    "desk" => drop(r.command(line, 3_600_000_000).unwrap()),
                    _ => drop(run(r, owner, &[line]).unwrap()),
                }
            }
        };
        let view = |r: &mut Runner| match owner {
            "desk" => r.view(0).unwrap(),
            _ => state(r, owner),
        };
        run(&mut r, "Bo", &["Fixture 3", "dimmer 40"]).unwrap();
        act(&mut r, &["Fixture 1", "cyan 10", "dimmer 30"]);
        act(&mut r, &["Fixture 1 Color Delegate To Designer Please"]);
        let delegation = view(&mut r)["delegations"][0].clone();
        let id = delegation["id"].as_str().unwrap();
        let origin = delegation["programmer"].as_u64().unwrap().to_string();
        // The owner goes on in another programmer.
        act(&mut r, &["programmer new Position", "Fixture 2", "pan 20"]);
        design(&mut r, &format!("delegate set {id} cyan 90"));
        let before = all_values(&r);
        design(&mut r, &format!("delegate done {id}"));
        assert_ne!(all_values(&r), before);
        if after {
            run(&mut r, "Bo", &["dimmer 45"]).unwrap();
        }
        let mut expected = all_values(&r);
        let returned = before.iter().find(|(n, _)| *n == origin).unwrap();
        for hand in expected.iter_mut().filter(|(n, _)| *n == origin) {
            hand.clone_from(returned);
        }
        let there = view(&mut r);
        act(&mut r, &["undo"]);
        assert_eq!(all_values(&r), expected, "{name}");
        assert_eq!(cyan(&r), 10, "{name}");
        let now = view(&mut r);
        assert_eq!(programmers(&now), programmers(&there), "{name}");
        assert_eq!(now["selection"], there["selection"], "{name}");
    }
}

#[test]
fn an_overridden_programmer_stays_on_after_a_restart() {
    for preview in [false, true] {
        let stage = Stage::new(&format!("engine of an override {preview}"));
        let mut desk = Desk::open(stage.send("a.json"));
        desk.say("save\n");
        desk.until("saved");
        desk.child.kill().unwrap();
        drop(desk);

        let name = format!("restart-override-{preview}");
        let (mut r, users) = with_users(&name, &["Kim", "Bo"]);
        tell(&users, "add Designer look").unwrap();
        unhurried(&mut r);
        let client = Client::find(&stage.home.join("engine.json")).unwrap();
        r.connect(client.unwrap()).unwrap();
        run(&mut r, "Kim", &["Fixture 1", "dimmer 30"]).unwrap();
        run(&mut r, "Bo", &["Fixture 1", "dimmer 50"]).unwrap();
        let before = all_values(&r);
        if preview {
            run(
                &mut r,
                "Bo",
                &["Fixture 1 Intensity Delegate To Designer Please"],
            )
            .unwrap();
            let id = state(&mut r, "Bo")["delegations"][0]["id"].clone();
            let id = id.as_str().unwrap();
            design(&mut r, &format!("delegate set {id} dimmer 80"));
            assert_eq!(output(&r)[0], 80);
        }
        let show = r.show();
        drop(r);

        let mut r = joined(&stage, &show, &name);
        // The users are those of the other runner.
        r.set_users(Users::open(&home(&format!("{name}-again"))).0);
        assert_eq!(all_values(&r), before, "{preview}");
        assert_eq!(output(&r)[0], 50, "{preview}");
        run(&mut r, "Bo", &["clear"]).unwrap();
        assert_eq!(output(&r)[0], 30, "{preview}");
    }
}

#[test]
fn returns_to_two_users_in_one_movement_are_two_undo_steps() {
    let (mut r, users) = with_users("two-returns", &["Kim", "Bo"]);
    tell(&users, "add Designer look").unwrap();
    unhurried(&mut r);
    let mut ids = Vec::new();
    for (owner, unit) in [("Kim", "Fixture 1"), ("Bo", "Fixture 2")] {
        run(&mut r, owner, &[unit, "cyan 10"]).unwrap();
        let delegate = format!("{unit} Color Delegate To Designer Please");
        run(&mut r, owner, &[&delegate]).unwrap();
        let all = state(&mut r, owner)["delegations"].clone();
        let all = all.as_array().unwrap().iter();
        let mut new = all.map(|d| d["id"].as_str().unwrap().to_string());
        let id = new.find(|id| !ids.contains(id)).unwrap();
        ids.push(id);
    }
    let before = all_values(&r);
    for id in &ids {
        design(&mut r, &format!("delegate set {id} cyan 90"));
    }
    for id in &ids {
        let line = [format!("delegate done {id}")];
        r.work_as("Designer", at("Designer"), Right::Look, Some(1), &line)
            .unwrap();
    }
    assert_ne!(all_values(&r), before);
    for owner in ["Bo", "Kim"] {
        run(&mut r, owner, &["undo"]).unwrap();
    }
    assert_eq!(all_values(&r), before);
}

/// Cyan of fixture 1 in percent, at eight moments of a second. Each call is a
/// later second, as an effect moves only as time does.
fn wave_of(r: &mut Runner) -> Vec<u64> {
    static SECOND: AtomicU64 = AtomicU64::new(3600);
    let second = SECOND.fetch_add(1, Ordering::Relaxed) as i64;
    let at = |k: i64| {
        let now = second * 1_000_000 + k * 125_000 + 10_000;
        r.tick(now).unwrap();
        let view = r.view(now).unwrap();
        (view["units"][0]["levels"]["cyan"].as_u64().unwrap() * 100 + 32767) / 65535
    };
    (0..8).map(at).collect()
}

fn effect(r: &mut Runner, id: &str, words: &str) -> Result<String, String> {
    let lines = [format!("delegate effect {id} {words}")];
    r.work_as("Designer", at("Designer"), Right::Look, None, &lines)
}

fn moves(samples: &[u64]) -> bool {
    samples.iter().any(|v| *v != samples[0])
}

#[test]
fn a_designer_makes_changes_and_stops_effects_until_done() {
    let (mut r, id) = delegated_over_cue("effects");
    let before = all_values(&r);
    let show: Value = serde_json::from_str(&r.show()).unwrap();

    effect(&mut r, &id, "wave cyan 100").unwrap();
    effect(&mut r, &id, "speed 60").unwrap();
    let wave = wave_of(&mut r);
    assert!(moves(&wave), "{wave:?}");
    // A preview is in no programmer yet.
    assert_eq!(all_values(&r), before);

    effect(&mut r, &id, "steps cyan 100 0").unwrap();
    let steps = wave_of(&mut r);
    assert!(moves(&steps) && steps.iter().all(|v| [0, 100].contains(v)));
    effect(&mut r, &id, "speed 120").unwrap();
    let faster = wave_of(&mut r);
    assert_eq!(faster[..4], faster[4..]);
    assert_ne!(faster, steps);

    effect(&mut r, &id, "stop").unwrap();
    assert_eq!(wave_of(&mut r), [10; 8]);
    assert!(effect(&mut r, &id, "speed 60").is_err());

    // Only what is assigned, and nothing of the library.
    for words in [
        "wave dimmer 100",
        "circle 50",
        "steps dimmer 100 0",
        "random cyan 0 100",
        "effect 1 new linear cyan",
    ] {
        assert!(effect(&mut r, &id, words).is_err(), "{words}");
    }
    let now: Value = serde_json::from_str(&r.show()).unwrap();
    assert_eq!(now["effects"], show["effects"]);
    assert_eq!(all_values(&r), before);
    // Nor can the operator, meanwhile.
    assert!(run(&mut r, "Kim", &["wave cyan 50"]).is_err());

    // Done gives it back, and the light goes on as it was.
    effect(&mut r, &id, "wave cyan 100").unwrap();
    effect(&mut r, &id, "speed 60").unwrap();
    let preview = wave_of(&mut r);
    assert!(moves(&preview));
    design(&mut r, &format!("delegate done {id}"));
    assert_eq!(wave_of(&mut r), preview);
    assert_ne!(all_values(&r), before);
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(all_values(&r), before);
    assert_eq!(wave_of(&mut r), [10; 8]);
}

/// [`delegated_over_cue`], with a wave of Kim's on cyan since before.
fn delegated_wave(name: &str) -> (Runner, String) {
    let (mut r, id) = delegated_over_cue(name);
    run(&mut r, "Kim", &[&format!("delegate cancel {id}")]).unwrap();
    run(&mut r, "Kim", &["wave cyan 100", "speed 60"]).unwrap();
    let delegate = "Fixture 1 Color Delegate To Designer Please";
    run(&mut r, "Kim", &[delegate]).unwrap();
    let id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
    (r, id.as_str().unwrap().to_string())
}

#[test]
fn a_designer_stops_an_effect_of_the_operator_without_a_jump() {
    for done in [false, true] {
        let (mut r, id) = delegated_wave(&format!("effect-stop-{done}"));
        let before = all_values(&r);
        let wave = wave_of(&mut r);
        assert!(moves(&wave));
        effect(&mut r, &id, "stop").unwrap();
        let stopped = wave_of(&mut r);
        assert_eq!(stopped, [10; 8]);
        if done {
            design(&mut r, &format!("delegate done {id}"));
            assert_eq!(wave_of(&mut r), stopped);
            // As `stop` of the operator, which takes the effect out.
            let left = serde_json::to_string(&all_values(&r)).unwrap();
            assert!(!left.contains("cyan."), "{left}");
            run(&mut r, "Kim", &["undo"]).unwrap();
        } else {
            design(&mut r, &format!("delegate cancel {id}"));
        }
        assert_eq!(all_values(&r), before);
        assert_eq!(wave_of(&mut r), wave);
    }
}

/// Cue 2 with steps on cyan between 60 and 40, made after [`delegated_over_cue`],
/// and colour delegated again.
fn add_effect_cue(r: &mut Runner, id: &str) {
    run(r, "Kim", &[&format!("delegate cancel {id}"), "clear"]).unwrap();
    let cue = ["Fixture 1", "cyan 50", "steps cyan 60 40", "speed 60"];
    run(r, "Bo", &cue).unwrap();
    run(r, "Bo", &["Store Cue 2", "clear"]).unwrap();
    run(r, "Kim", &["Fixture 1", "cyan 10"]).unwrap();
    let delegate = "Fixture 1 Color Delegate To Designer Please";
    run(r, "Kim", &[delegate]).unwrap();
}

#[test]
fn a_cancelled_effect_leaves_the_light_to_a_cue() {
    // A cue of levels, and one with an effect of its own.
    for with_effect in [false, true] {
        let (mut r, id) = delegated_over_cue(&format!("effect-cue-{with_effect}"));
        if with_effect {
            add_effect_cue(&mut r, &id);
        }
        let id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
        let id = id.as_str().unwrap();
        effect(&mut r, id, "wave cyan 100").unwrap();
        effect(&mut r, id, "speed 60").unwrap();
        go(&mut r);
        if with_effect {
            go(&mut r);
        }
        design(&mut r, &format!("delegate cancel {id}"));
        let left = wave_of(&mut r);
        match with_effect {
            true => assert!(
                moves(&left) && left.iter().all(|v| [40, 60].contains(v)),
                "{left:?}"
            ),
            false => assert_eq!(left, [50; 8]),
        }
    }
}

#[test]
fn done_after_a_stop_of_a_preview_leaves_the_effect_of_a_cue() {
    // The stop is of a preview alone, or of a wave of Kim's. Then the effect of
    // the cue is left alone, or changed.
    for (own, adjust) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut r, id) = delegated_over_cue(&format!("effect-done-{own}-{adjust}"));
        add_effect_cue(&mut r, &id);
        let mut id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
        if own {
            let cancel = format!("delegate cancel {}", id.as_str().unwrap());
            run(&mut r, "Kim", &[&cancel, "wave cyan 100", "speed 60"]).unwrap();
            let delegate = "Fixture 1 Color Delegate To Designer Please";
            run(&mut r, "Kim", &[delegate]).unwrap();
            id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
        }
        let id = id.as_str().unwrap();
        if !own {
            effect(&mut r, id, "wave cyan 100").unwrap();
        }
        effect(&mut r, id, "stop").unwrap();
        go(&mut r);
        go(&mut r);
        if adjust {
            effect(&mut r, id, "speed 120").unwrap();
        }
        let left = wave_of(&mut r);
        assert!(moves(&left), "{own} {adjust} {left:?}");
        design(&mut r, &format!("delegate done {id}"));
        assert_eq!(wave_of(&mut r), left, "{own} {adjust}");
    }
}

#[test]
fn a_designer_puts_a_library_effect_on_what_was_given() {
    let (mut r, id) = delegated_over_cue("effect-library");
    run(&mut r, "Bo", &["effect 1 new linear cyan"]).unwrap();
    let before = all_values(&r);
    effect(&mut r, &id, "effect 1").unwrap();
    assert!(moves(&wave_of(&mut r)));
    effect(&mut r, &id, "effect size 50").unwrap();
    effect(&mut r, &id, "effect off").unwrap();
    assert_eq!(wave_of(&mut r), [10; 8]);
    effect(&mut r, &id, "effect 1").unwrap();
    assert!(moves(&wave_of(&mut r)));
    design(&mut r, &format!("delegate cancel {id}"));
    assert_eq!(wave_of(&mut r), [10; 8]);
    assert_eq!(all_values(&r), before);
}

/// The times of the parts of cue 1: up, down and delay in seconds, and how many
/// values each part has.
fn parts_of_cue_1(r: &Runner) -> Vec<(f64, f64, f64, usize)> {
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    let parts = show["cues"][0]["parts"].as_object();
    let seconds = |v: &Value| v.as_f64().unwrap() / 1e6;
    let one = |p: &Value| {
        let time = &p["time"];
        let keys = p["keys"].as_array().unwrap().len();
        let (up, down) = (seconds(&time["up_us"]), seconds(&time["down_us"]));
        (up, down, seconds(&time["delay_us"]), keys)
    };
    parts
        .into_iter()
        .flat_map(|p| p.values())
        .map(one)
        .collect()
}

fn propose(r: &mut Runner, id: &str, words: &str) -> Result<String, String> {
    let lines = [format!("delegate time {id} {words}")];
    r.work_as("Designer", at("Designer"), Right::Look, None, &lines)
}

#[test]
fn a_designer_proposes_cue_times_that_the_owner_takes() {
    let (mut r, id) = delegated_over_cue("time");
    // Cue 2 sets a dimmer as well, which is not given.
    run(&mut r, "Kim", &[&format!("delegate cancel {id}"), "clear"]).unwrap();
    let cue = ["Fixture 1", "cyan 30", "dimmer 40", "Store Cue 2", "clear"];
    run(&mut r, "Bo", &cue).unwrap();
    run(&mut r, "Kim", &["Fixture 1", "cyan 10"]).unwrap();
    let delegate = "Fixture 1 Color Delegate To Designer Please";
    run(&mut r, "Kim", &[delegate]).unwrap();
    let id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
    let id = id.as_str().unwrap();
    let before = r.show();

    for words in ["9 2", "2", "2 x", "2 1 2 3 4"] {
        assert!(propose(&mut r, id, words).is_err(), "{words}");
    }
    assert!(run(&mut r, "Kim", &[&format!("delegate time {id} 2 3")]).is_err());
    propose(&mut r, id, "2 3 4 1").unwrap();
    assert_eq!(r.show(), before);
    let seen = state(&mut r, "Kim")["delegations"][0].clone();
    let time = json!({"list": 1, "list_name": "list 1", "cue": "2", "up": 3.0, "down": 4.0,
        "delay": 1.0});
    assert_eq!(seen["time"], time);
    assert_eq!(seen["may_done"], true);
    // The designer cannot put it in the cue.
    let done = [format!("delegate done {id}")];
    let by_designer = r.work_as("Designer", at("Designer"), Right::Look, None, &done);
    assert!(by_designer.is_err());
    assert_eq!(r.show(), before);

    run(&mut r, "Kim", &[&done[0]]).unwrap();
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    let part = &show["cues"][1]["parts"]["1"];
    let time = json!({"curve": "linear", "delay_us": 1_000_000, "down_us": 4_000_000,
        "up_us": 3_000_000});
    assert_eq!(part["time"], time);
    assert_eq!(part["keys"].as_array().unwrap().len(), 1);
    assert_eq!(part["keys"][0]["attribute"], "cyan");
    // One undo of the owner takes it all back.
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(r.show(), before);
}

#[test]
fn proposed_cue_times_hold_to_locks_deleted_cues_and_cancel() {
    let (mut r, id) = delegated_over_cue("time-locked");
    // From here on a lock stays, and what was only changed is free.
    let now = Instant::now() + Duration::from_secs(86_400);
    r.set_clock(move || now);
    let before = r.show();
    let done = format!("delegate done {id}");

    run(&mut r, "Bo", &["lock cue 1"]).unwrap();
    assert!(propose(&mut r, &id, "1 2").is_err());
    run(&mut r, "Bo", &["unlock cue 1"]).unwrap();
    propose(&mut r, &id, "1 2").unwrap();
    run(&mut r, "Bo", &["lock cue 1"]).unwrap();
    let refused = run(&mut r, "Kim", &[&done]).unwrap_err();
    assert!(refused.contains("Bo"), "{refused}");
    assert_eq!(parts_of_cue_1(&r), []);
    assert_eq!(state(&mut r, "Kim")["delegations"][0]["status"], "pending");
    run(&mut r, "Bo", &["unlock cue 1"]).unwrap();

    // Cancel leaves the cue as it was.
    run(&mut r, "Kim", &[&format!("delegate cancel {id}")]).unwrap();
    assert!(run(&mut r, "Kim", &[&done]).is_err());
    assert_eq!(parts_of_cue_1(&r), []);
    assert_eq!(r.show(), before);

    let delegate = "Fixture 1 Color Delegate To Designer Please";
    run(&mut r, "Kim", &[delegate]).unwrap();
    let id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
    let id = id.as_str().unwrap();
    propose(&mut r, id, "1 2").unwrap();
    // A new number is the same cue.
    run(&mut r, "Bo", &["renumber cue 1 5"]).unwrap();
    assert_eq!(state(&mut r, "Kim")["delegations"][0]["time"]["cue"], "5");
    run(&mut r, "Bo", &["delete cue 5"]).unwrap();
    let after = r.show();
    let done = format!("delegate done {id}");
    let refused = run(&mut r, "Kim", &[&done]).unwrap_err();
    assert!(refused.contains("deleted"), "{refused}");
    assert_eq!(r.show(), after);
    run(&mut r, "Kim", &[&format!("delegate cancel {id}")]).unwrap();
    assert_eq!(r.show(), after);
}

#[test]
fn proposed_cue_times_keep_the_delay_that_each_value_has() {
    for delay in [None, Some(1.0)] {
        let (mut r, id) = delegated_over_cue(&format!("time-parts-{}", delay.is_some()));
        run(&mut r, "Kim", &[&format!("delegate cancel {id}"), "clear"]).unwrap();
        // In cue 1 magenta is in a part and yellow has a time of its own.
        let cue = [
            "Fixture 1",
            "magenta 20",
            "yellow 30",
            "Store Cue 1",
            "clear",
        ];
        run(&mut r, "Bo", &cue).unwrap();
        let times = ["cuepart 1 1 magenta for 1", "cuepart 1 1 time 2 2 5"];
        run(&mut r, "Bo", &times).unwrap();
        run(&mut r, "Bo", &["time 1 yellow 1 1 3"]).unwrap();
        run(&mut r, "Kim", &["Fixture 1", "cyan 10"]).unwrap();
        let delegate = "Fixture 1 Color Delegate To Designer Please";
        run(&mut r, "Kim", &[delegate]).unwrap();
        let id = state(&mut r, "Kim")["delegations"][0]["id"].clone();
        let id = id.as_str().unwrap();
        let before = r.show();
        let words = delay.map_or("1 7".to_string(), |d| format!("1 7 7 {d}"));
        propose(&mut r, id, &words).unwrap();
        run(&mut r, "Kim", &[&format!("delegate done {id}")]).unwrap();
        let mut parts = parts_of_cue_1(&r);
        parts.retain(|p| p.3 > 0);
        parts.sort_by(|a, b| a.2.total_cmp(&b.2));
        match delay {
            None => assert_eq!(
                parts,
                [(7.0, 7.0, 0.0, 1), (7.0, 7.0, 3.0, 1), (7.0, 7.0, 5.0, 1)]
            ),
            Some(d) => assert_eq!(parts, [(7.0, 7.0, d, 3)]),
        }
        run(&mut r, "Kim", &["undo"]).unwrap();
        assert_eq!(r.show(), before);
    }
}

/// Kim has these, and delegates what the last line says. The id and the
/// programmer of the assignment.
fn given_by_kim(name: &str, lines: &[&str]) -> (Runner, String, u64) {
    let (mut r, users) = with_users(name, &["Kim", "Bo"]);
    tell(&users, "add Designer look").unwrap();
    unhurried(&mut r);
    run(&mut r, "Kim", lines).unwrap();
    let delegation = state(&mut r, "Kim")["delegations"][0].clone();
    let id = delegation["id"].as_str().unwrap().to_string();
    let number = delegation["programmer"].as_u64().unwrap();
    (r, id, number)
}

/// The value and the source of an attribute on a unit in a programmer.
fn in_hand(r: &Runner, number: u64, unit: u64, attribute: &str) -> Option<(u64, String)> {
    let fixtures: Value = serde_json::from_str(FIXTURES).unwrap();
    let mut units = fixtures.as_object().unwrap().iter();
    let unit = units.find(|(_, n)| **n == unit).unwrap().0;
    let values = of_number(r, number);
    let mut all = values.as_array().unwrap().iter();
    let entry = all.find(|v| v[0] == *unit && v[1] == attribute)?;
    let source = entry[3].as_str().unwrap_or_default();
    Some((entry[2].as_u64().unwrap(), source.to_string()))
}

fn by_reference(r: &Runner, number: u64, unit: u64, attribute: &str) -> bool {
    in_hand(r, number, unit, attribute).is_some_and(|(_, s)| s.starts_with("recipe-"))
}

/// The show opens again as it is.
fn opens_again(r: &Runner) {
    Show::loads(&r.show()).unwrap();
    assert_eq!(all_values(&reopened(&r.show())), all_values(r));
}

#[test]
fn what_a_designer_returns_keeps_the_references_of_whole_groups() {
    // The programmer holds a reference for 1 to 3, and a fixed value on 4.
    let (mut r, id, number) = given_by_kim(
        "delegate-both",
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Group 201 Reference",
            "cyan 20",
            "Fixture 4",
            "magenta 30",
            "Fixture 1 Thru 4 Color Delegate To Designer Please",
        ],
    );
    let before = all_values(&r);
    design(&mut r, &format!("delegate set {id} cyan 70"));
    design(&mut r, &format!("delegate set {id} magenta 40"));
    assert_eq!(all_values(&r), before, "a preview changes nothing");
    let reply = effect(&mut r, &id, "wave yellow 100").and_then(|_| {
        let line = [format!("delegate done {id}")];
        r.work_as("Designer", at("Designer"), Right::Look, None, &line)
    });
    let reply = reply.unwrap();
    assert!(
        reply.contains("cyan stays a reference to group 201"),
        "{reply}"
    );
    assert!(reply.contains("fixed values for cyan"), "{reply}");
    assert!(reply.contains("magenta"), "{reply}");
    assert_eq!(
        state(&mut r, "Kim")["delegations"][0]["report"].as_str(),
        reply.split_once("returned. ").map(|(_, said)| said)
    );
    for unit in 1..=3 {
        assert!(by_reference(&r, number, unit, "cyan"), "{unit}");
        assert!(!by_reference(&r, number, unit, "magenta"), "{unit}");
    }
    assert!(!by_reference(&r, number, 4, "cyan"));
    assert_eq!(in_hand(&r, number, 4, "cyan"), Some((45875, String::new())));
    opens_again(&r);

    // The reference follows the group, and the fixed values do not.
    run(&mut r, "Kim", &["Fixture 2 Thru 5", "Store Group 201"]).unwrap();
    assert_eq!(in_hand(&r, number, 5, "cyan").map(|v| v.0), Some(45875));
    assert!(by_reference(&r, number, 5, "cyan"));
    assert!(!by_reference(&r, number, 1, "cyan"));
    assert_eq!(in_hand(&r, number, 5, "magenta"), None);
    opens_again(&r);
}

#[test]
fn a_selection_by_reference_returns_references_in_one_undo_step() {
    let (mut r, id, number) = given_by_kim(
        "delegate-reference",
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Group 201 Reference Color Delegate To Designer Please",
        ],
    );
    run(
        &mut r,
        "Kim",
        &["programmer new Other", "Fixture 9", "pan 20"],
    )
    .unwrap();
    let before = all_values(&r);
    design(&mut r, &format!("delegate set {id} cyan 70"));
    effect(&mut r, &id, "wave magenta 100").unwrap();
    effect(&mut r, &id, "spread 50").unwrap();
    design(&mut r, &format!("delegate done {id}"));
    for unit in 1..=3 {
        assert!(by_reference(&r, number, unit, "cyan"), "{unit}");
        assert!(by_reference(&r, number, unit, "magenta.phase"), "{unit}");
    }
    assert_ne!(
        in_hand(&r, number, 1, "magenta.phase").unwrap().0,
        in_hand(&r, number, 2, "magenta.phase").unwrap().0
    );
    opens_again(&r);
    run(&mut r, "Bo", &["Fixture 8", "dimmer 45"]).unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert_eq!(in_hand(&r, number, 1, "cyan"), None);
    let kims = |all: Vec<(String, Value)>| {
        let mine = all.into_iter().filter(|(n, _)| *n == number.to_string());
        mine.collect::<Vec<_>>()
    };
    assert_eq!(kims(all_values(&r)), kims(before));
    opens_again(&r);
}

#[test]
fn a_changed_group_refuses_done_and_keeps_the_draft() {
    let (mut r, id, number) = given_by_kim(
        "delegate-changed",
        &[
            "Fixture 8",
            "Store Group 202",
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Group 201 Reference",
            "cyan 20",
            "Group 201 Reference Color Delegate To Designer Please",
        ],
    );
    design(&mut r, &format!("delegate set {id} cyan 70"));
    // A group that the assignment has nothing of stays as it was.
    assert!(run(&mut r, "Kim", &["Fixture 7", "Store Group 202"]).is_err());
    run(&mut r, "Kim", &["Fixture 2 Thru 4", "Store Group 201"]).unwrap();
    let before = all_values(&r);
    let line = [format!("delegate done {id}")];
    let done = |r: &mut Runner| r.work_as("Designer", at("Designer"), Right::Look, None, &line);
    let why = done(&mut r).unwrap_err();
    assert!(why.contains("group 201 has changed"), "{why}");
    assert_eq!(all_values(&r), before);
    let pending = state(&mut r, "Kim")["delegations"][0].clone();
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["edited"], 3);
    opens_again(&r);
    run(&mut r, "Kim", &["Fixture 1 Thru 3", "Store Group 201"]).unwrap();
    done(&mut r).unwrap();
    assert_eq!(in_hand(&r, number, 1, "cyan").map(|v| v.0), Some(45875));
    assert!(by_reference(&r, number, 1, "cyan"));
    opens_again(&r);
}

#[test]
fn programmers_with_group_references_are_merged_and_the_source_wins() {
    let (mut r, _) = with_users("merge-references", &["Kim"]);
    unhurried(&mut r);
    let chosen = |r: &mut Runner| {
        let view = state(r, "Kim");
        let mut all = view["programmers"].as_array().unwrap().iter();
        let one = all.find(|h| h["chosen"] == true).unwrap();
        one["number"].as_u64().unwrap()
    };
    run(
        &mut r,
        "Kim",
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Fixture 3 Thru 4",
            "Store Group 202",
            "programmer new Source",
            "Group 201 Reference",
            "cyan 20",
        ],
    )
    .unwrap();
    let source = chosen(&mut r);
    // Made later than the reference of the source, and partly on the same.
    run(
        &mut r,
        "Kim",
        &[
            "programmer new Into",
            "Group 202 Reference",
            "cyan 60",
            "Fixture 1",
            "cyan 90",
        ],
    )
    .unwrap();
    let into = chosen(&mut r);
    let kept = of_number(&r, source);
    run(&mut r, "Kim", &[&format!("programmer merge {source}")]).unwrap();
    assert_eq!(of_number(&r, source), kept);
    for unit in 1..=3 {
        assert_eq!(
            in_hand(&r, into, unit, "cyan").map(|v| v.0),
            Some(13107),
            "{unit}"
        );
        assert!(by_reference(&r, into, unit, "cyan"), "{unit}");
    }
    assert_eq!(in_hand(&r, into, 4, "cyan").map(|v| v.0), Some(39321));
    assert!(by_reference(&r, into, 4, "cyan"));
    opens_again(&r);
}

#[test]
fn a_designer_stops_an_effect_that_is_a_reference() {
    let (mut r, id, number) = given_by_kim(
        "delegate-stop-reference",
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Group 201 Reference",
            "wave cyan 100",
            "Group 201 Reference Color Delegate To Designer Please",
        ],
    );
    let waves = |r: &Runner| {
        let values = of_number(r, number);
        let mut all = values.as_array().unwrap().iter();
        all.any(|v| v[1].as_str().unwrap().starts_with("cyan."))
    };
    assert!(waves(&r));
    effect(&mut r, &id, "stop cyan").unwrap();
    design(&mut r, &format!("delegate done {id}"));
    assert!(!waves(&r));
    opens_again(&r);
}

/// The percentage that a programmer has for the dimmer of a unit.
fn dimmed(r: &Runner, number: u64, unit: u64) -> Option<u64> {
    in_hand(r, number, unit, "dimmer").map(|(v, _)| (v * 100 + 32767) / 65535)
}

fn chosen_by_kim(r: &mut Runner) -> u64 {
    let view = state(r, "Kim");
    let mut all = view["programmers"].as_array().unwrap().iter();
    let one = all.find(|h| h["chosen"] == true).unwrap();
    one["number"].as_u64().unwrap()
}

#[test]
fn undo_of_a_merge_brings_a_reference_back_with_the_preset_of_now() {
    let (mut r, _) = with_users("undo-merge-reference", &["Kim", "Bo"]);
    unhurried(&mut r);
    run(
        &mut r,
        "Kim",
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "dimmer 80",
            "Store Preset 200.1",
            "clear",
            "programmer new Source",
            "Fixture 1 Thru 3",
            "dimmer 10",
        ],
    )
    .unwrap();
    let source = chosen_by_kim(&mut r);
    run(
        &mut r,
        "Kim",
        &["programmer new Into", "Group 201 Reference", "Preset 200.1"],
    )
    .unwrap();
    let into = chosen_by_kim(&mut r);
    run(&mut r, "Kim", &[&format!("programmer merge {source}")]).unwrap();
    assert!(!by_reference(&r, into, 1, "dimmer"));
    run(
        &mut r,
        "Bo",
        &["Fixture 1 Thru 3", "dimmer 40", "Store Preset 200.1"],
    )
    .unwrap();
    run(&mut r, "Kim", &["undo"]).unwrap();
    assert!(by_reference(&r, into, 1, "dimmer"));
    assert_eq!(dimmed(&r, into, 1), Some(40));
    opens_again(&r);
}

#[test]
fn undo_of_done_brings_a_reference_back_with_the_group_of_now() {
    let (mut r, id, number) = given_by_kim(
        "undo-done-group",
        &[
            "Fixture 1 Thru 3",
            "Store Group 201",
            "Group 201 Reference",
            "dimmer 20",
            "Group 201 Reference Intensity Delegate To Designer Please",
        ],
    );
    design(&mut r, &format!("delegate set {id} dimmer 70"));
    design(&mut r, &format!("delegate done {id}"));
    run(&mut r, "Bo", &["Fixture 1 Thru 4", "Store Group 201"]).unwrap();
    assert_eq!(dimmed(&r, number, 4), Some(70));
    run(&mut r, "Kim", &["undo"]).unwrap();
    for unit in 1..=4 {
        assert_eq!(dimmed(&r, number, unit), Some(20), "{unit}");
        assert!(by_reference(&r, number, unit, "dimmer"), "{unit}");
    }
    opens_again(&r);
}

#[test]
fn a_reference_on_a_group_with_nothing_patched_is_kept() {
    let (mut r, id, number) = given_by_kim(
        "keep-empty-reference",
        &[
            "Fixture 9",
            "Store Group 202",
            "Group 202 Reference",
            "cyan 20",
            "unpatch 9 thru 9",
            "Fixture 1 Color Delegate To Designer Please",
        ],
    );
    let recipes = |r: &Runner| {
        let show: Value = serde_json::from_str(&r.show()).unwrap();
        show["programmers"][number.to_string()]["recipes"].clone()
    };
    let kept = recipes(&r);
    assert_eq!(kept.as_array().map(Vec::len), Some(1));
    design(&mut r, &format!("delegate set {id} cyan 70"));
    design(&mut r, &format!("delegate done {id}"));
    assert_eq!(recipes(&r), kept);
    run(
        &mut r,
        "Kim",
        &["programmer new Source", "Fixture 2", "cyan 10"],
    )
    .unwrap();
    let source = chosen_by_kim(&mut r);
    run(
        &mut r,
        "Kim",
        &[
            &format!("programmer {number}"),
            &format!("programmer merge {source}"),
        ],
    )
    .unwrap();
    assert_eq!(recipes(&r), kept);
    opens_again(&r);
}
