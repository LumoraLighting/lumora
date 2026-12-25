//! Users and their roles. Nothing is sent.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use lumora_desk::apps::{self, needs, Apps, Right, Want};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Order, Users};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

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
    let lines = ["users", "user add Eve change", "user remove Kim"];
    let mut r = runner();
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
