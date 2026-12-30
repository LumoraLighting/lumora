//! Programming cues from text commands. Nothing is sent.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use lumora_desk::actions::ACTIONS;
use lumora_desk::apps::{needs, Right};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Units};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn empty() -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap()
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

/// Channel `c` (1..54) of unit `n` (1..24) at time `t`.
fn channel(r: &mut Runner, t: i64, n: usize, c: usize) -> u8 {
    r.tick(t).unwrap();
    r.frames()[(n - 1) / 9][(n - 1) % 9 * 54 + c - 1]
}

/// Units with an open dimmer.
fn lit(r: &mut Runner, t: i64) -> Vec<usize> {
    (1..=24).filter(|&n| channel(r, t, n, 53) > 0).collect()
}

#[test]
fn selections() {
    for (line, want) in [
        ("f 3", vec![3]),
        ("f 1 thru 4", vec![1, 2, 3, 4]),
        ("f 1-3, 9 + 24", vec![1, 2, 3, 9, 24]),
        ("f 4 thru 2 3", vec![2, 3, 4]),
        ("f 23 thru 99999999999", vec![23, 24]),
        ("f all", (1..=24).collect()),
    ] {
        let mut r = empty();
        run(&mut r, 0, &[line, "dimmer 100"]);
        assert_eq!(lit(&mut r, 0), want, "{line}");
    }
}

#[test]
fn values_show_at_once() {
    let mut r = empty();
    run(&mut r, 0, &["f 1 thru 3", "dimmer 50", "pan 0 thru 100"]);
    assert_eq!(channel(&mut r, 0, 1, 53), 0x80);
    assert_eq!([1, 2, 3].map(|n| channel(&mut r, 0, n, 1)), [0, 0x80, 255]);
    // A range that runs backwards spreads from its first unit.
    run(&mut r, 0, &["f 3 thru 1", "tilt 0 thru 100"]);
    assert_eq!([1, 2, 3].map(|n| channel(&mut r, 0, n, 3)), [255, 0x80, 0]);
    run(&mut r, 0, &["f 1", "colour_wheel_1 dmx 43", "zoom 12,5%"]);
    assert_eq!(channel(&mut r, 0, 1, 10), 43);
    assert_eq!(channel(&mut r, 0, 1, 39), 0x20);
    run(&mut r, 0, &["clear"]);
    assert!(lit(&mut r, 0).is_empty());
    assert_eq!(channel(&mut r, 0, 1, 39), 0x80);
}

#[test]
fn bad_input_changes_nothing() {
    let mut r = empty();
    assert!(r.command("dimmer 50", 0).is_err());
    run(&mut r, 0, &["f 1", "dimmer 50", "store 1"]);
    let before = r.show();
    for bad in [
        "f",
        "f 25",
        "f 0",
        "f x",
        "f 1 thru",
        "f thru 3",
        "f 30 thru 40",
        "f 1 99",
        "dimmer",
        "dimmer 101",
        "dimmer -1",
        "dimmer NaN",
        "dimmer inf",
        "dimmer x",
        "dimmer 1 2",
        "dimmer 1 thru",
        "dimmer dmx 256",
        "dimmer dmx -1",
        "special_functions 50",
        "max_light_intensity dmx 91",
        "nothing 5",
        "store",
        "store x",
        "store 1 2",
        "time 1",
        "time 9 1",
        "time 1 x",
        "time 1 90000",
        "time 1 1 1 1 1",
        "time 1 colour",
        "time 1 colour x",
        "time 1 colour 1 1 1 1",
        "time 1 colour off",
        "time 1 nothing 1",
        "time 1 cyan.2 1",
        "time 1 pan.speed 1",
        "time 9 colour 1",
        "follow 1",
        "follow 1 x",
        "follow 9 1",
        "redo",
        "undo 2",
        "clear 1",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.show(), before);
    // The selection and the programmer are also as they were.
    assert_eq!(lit(&mut r, 0), [1]);
    assert_eq!(channel(&mut r, 0, 1, 53), 0x80);
    run(&mut r, 0, &["dimmer 100"]);
    assert_eq!(lit(&mut r, 0), [1]);
}

#[test]
fn build_and_play_a_show() {
    let mut r = empty();
    assert!(r.command("", 0).is_err());
    run(&mut r, 0, &["f all", "dimmer 100", "store 1", "clear"]);
    run(&mut r, 0, &["f 1 thru 12", "cyan 100", "store 2", "clear"]);
    run(&mut r, 0, &["time 2 2 3 1", "follow 1 5"]);
    let list = run(&mut r, 0, &["list"]);
    assert_eq!(
        list,
        "cue 1: 24 values, next cue after 5 s\ncue 2: 12 values, up 2 s, down 3 s, delay 1 s"
    );
    run(&mut r, 0, &[""]);
    assert_eq!(lit(&mut r, 0).len(), 24);
    assert_eq!(channel(&mut r, 5 * S, 1, 14), 0);
    assert_eq!(channel(&mut r, 7 * S, 1, 14), 0x80);
    assert_eq!(channel(&mut r, 8 * S, 12, 14), 255);
    assert_eq!(channel(&mut r, 8 * S, 13, 14), 0);
    // Only the times that are given change.
    run(&mut r, 8 * S, &["time 2 4", "follow 1 off"]);
    let list = run(&mut r, 8 * S, &["list"]);
    assert!(list.ends_with("up 4 s, down 4 s, delay 1 s"), "{list}");
    assert!(!list.contains("next"), "{list}");
    // The show plays the same after a reload.
    let mut again = Runner::load(PATCH, FIXTURES, PROFILE, &r.show(), 0).unwrap();
    run(&mut again, 0, &["c 2"]);
    assert_eq!(channel(&mut again, 9 * S, 12, 14), 255);
}

#[test]
fn parts_of_a_cue_have_own_times() {
    let mut r = empty();
    run(&mut r, 0, &["f all", "dimmer 100", "store 1", "clear", ""]);
    run(&mut r, 0, &["f all", "cyan 100", "magenta 100", "pan 100"]);
    run(&mut r, 0, &["store 2", "clear", "time 2 4"]);
    run(
        &mut r,
        0,
        &[
            "time 2 colour 2",
            "time 2 magenta 8 8 2",
            "time 2 position 5 6 1",
        ],
    );
    let list = run(&mut r, 0, &["list"]);
    assert!(
        list.ends_with(
            "up 4 s, down 4 s, delay 0 s, colour up 2 s, down 2 s, delay 0 s, \
             magenta up 8 s, down 8 s, delay 2 s, position up 5 s, down 6 s, delay 1 s"
        ),
        "{list}"
    );
    let times = r.view(0).unwrap()["cues"][1]["times"].clone();
    assert_eq!(times["position"], serde_json::json!([5.0, 6.0, 1.0]));
    let play = |r: &mut Runner| {
        run(r, 0, &["c 2"]);
        // Cyan, magenta and pan halfway, each at its own time.
        assert_eq!(channel(r, S, 1, 14), 0x80);
        assert_eq!(channel(r, 2 * S, 1, 14), 255);
        assert_eq!(channel(r, 2 * S, 1, 15), 0);
        assert_eq!(channel(r, 6 * S, 1, 15), 0x80);
        assert_eq!(channel(r, 6 * S, 1, 1), 255);
    };
    let mut again = Runner::load(PATCH, FIXTURES, PROFILE, &r.show(), 0).unwrap();
    play(&mut r);
    play(&mut again);
    // Without its own time, magenta is a colour like the others.
    run(&mut again, 9 * S, &["time 2 magenta off", "c 1", "c 2"]);
    assert_eq!(channel(&mut again, 11 * S, 1, 15), 255);
    run(&mut again, 11 * S, &["undo"]);
    assert!(again.show().contains("magenta\":{"), "{}", again.show());
}

#[test]
fn updating_the_current_cue_keeps_the_look_after_clear() {
    let mut r = empty();
    run(&mut r, 0, &["f all", "dimmer 100", "store 1", "clear", ""]);
    // "1.0" is cue 1.
    let reply = run(&mut r, S, &["f 1", "dimmer 20", "store 1.0"]);
    assert!(reply.starts_with("cue 1.0 updated"), "{reply}");
    run(&mut r, S, &["clear"]);
    assert_eq!(channel(&mut r, S, 1, 53), 51);
    assert_eq!(channel(&mut r, S, 2, 53), 255);
    // Undo the clear, then the store.
    run(&mut r, S, &["undo", "undo", "undo"]);
    assert_eq!(channel(&mut r, S, 1, 53), 255);
}

#[test]
fn an_edit_does_not_disturb_a_fade_a_pause_or_follow() {
    let build = || {
        let mut r = empty();
        run(&mut r, 0, &["f all", "dimmer 100", "store 1", "clear"]);
        run(&mut r, 0, &["f 1", "cyan 100", "store 2", "clear"]);
        run(&mut r, 0, &["time 1 4", "follow 1 6", ""]);
        r
    };
    let (mut edited, mut plain) = (build(), build());
    run(&mut edited, S, &["f 5", "magenta 100", "store 1", "clear"]);
    assert_eq!(channel(&mut edited, S, 5, 15), 255);
    for t in [S, 2 * S, 6 * S - 1, 6 * S] {
        assert_eq!(
            channel(&mut edited, t, 1, 53),
            channel(&mut plain, t, 1, 53)
        );
        assert_eq!(edited.cue(), plain.cue());
    }
    assert_eq!(edited.cue().as_deref(), Some("2"));

    let mut r = build();
    run(
        &mut r,
        2 * S,
        &["p", "f 5", "magenta 100", "store 1", "clear"],
    );
    assert_eq!(channel(&mut r, 50 * S, 5, 15), 255);
    assert_eq!(channel(&mut r, 50 * S, 1, 53), 0x80);
    run(&mut r, 50 * S, &["p"]);
    assert_eq!(channel(&mut r, 52 * S, 1, 53), 255);
}

#[test]
fn undoing_the_current_cue_keeps_its_look() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f all", "dimmer 100", "store 1", "follow 1 3", "c 1"],
    );
    run(&mut r, S, &["undo", "undo"]);
    assert_eq!(run(&mut r, S, &["list"]), "no cues");
    run(&mut r, S, &["clear"]);
    assert_eq!(lit(&mut r, 9 * S).len(), 24);
    assert!(r.command("", 9 * S).is_err());
    run(&mut r, 9 * S, &["s", "r"]);
    assert!(lit(&mut r, 9 * S).is_empty());
    assert!(r.command("redo", 9 * S).is_err());
}

#[test]
fn quit_asks_about_unsaved_cues() {
    let mut r = empty();
    assert_eq!(r.command("q", 0), Ok(Reply::Quit));
    run(&mut r, 0, &["f 1", "dimmer 50"]);
    assert_eq!(r.command("q", 0), Ok(Reply::Quit));
    run(&mut r, 0, &["store 1"]);
    assert!(r.command("q", 0).is_err());
    assert_eq!(r.command("q!", 0), Ok(Reply::Quit));
    assert_eq!(r.command("save", 0), Ok(Reply::Save(None)));
    let file = Ok(Reply::Save(Some("my show.json".into())));
    assert_eq!(r.command("save my show.json", 0), file);
    r.saved();
    assert_eq!(r.command("q", 0), Ok(Reply::Quit));
    run(&mut r, 0, &["undo"]);
    assert!(r.command("q", 0).is_err());
}

/// Run the program with these arguments and commands. Always a dry run.
fn play(args: &[&str], input: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lumora-play"))
        .env(
            "LUMORA_HOME",
            concat!(env!("CARGO_TARGET_TMPDIR"), "/no-plugins"),
        )
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .args(["--rig", "rigs/iforte-ltx-24"])
        .args(["--profile", "profiles/robe-iforte-ltx-mode-1.json"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let done = child.wait_with_output().unwrap();
    assert!(done.status.success());
    String::from_utf8(done.stdout).unwrap()
}

#[test]
fn program_saves_and_opens_shows() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("saved shows");
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("a.json");
    let a = file.to_str().unwrap();
    let demo = include_str!("../../rigs/iforte-ltx-24/cues.json");

    let out = play(&["--cues", a], "f 1\ndimmer 50\nstore 1\nsave\nq\n");
    assert!(out.contains("New show") && out.contains("saved "), "{out}");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        Show::loads(&saved).unwrap().lists[&1].cues.order(),
        ["cue-1"]
    );
    // The show and its undo steps.
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

    let out = play(&["--cues", a], "list\nf 2\ndimmer 50\nstore 2\n");
    assert!(out.contains("cue 1: 1 values"), "{out}");
    assert!(out.contains("was not saved"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);

    // The demo has no file of its own, and another show is not overwritten.
    let out = play(&[], &format!("time 1 9\nsave\nsave {a}\nq!\n"));
    assert!(out.contains("give a file name"), "{out}");
    assert!(out.contains("already exists"), "{out}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
    let on_disk = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rigs/iforte-ltx-24/cues.json"
    );
    assert_eq!(std::fs::read_to_string(on_disk).unwrap(), demo);
}

#[test]
fn groups_select_units_in_order() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 3 thru 1", "group Left", "f 9", "group right"],
    );
    assert_eq!(run(&mut r, 0, &["groups"]), "1 Left: 3 2 1\n2 right: 9");
    run(&mut r, 0, &["f left 5 RIGHT", "dimmer 100"]);
    assert_eq!(lit(&mut r, 0), [1, 2, 3, 5, 9]);
    run(&mut r, 0, &["clear", "f left", "pan 0 thru 100"]);
    assert_eq!([1, 2, 3].map(|n| channel(&mut r, 0, n, 1)), [255, 0x80, 0]);
    run(&mut r, 0, &["delete group left"]);
    let before = r.show();
    for bad in [
        "f left",
        "delete group left",
        "group",
        "Store Group 0",
        "group 5x",
        "group all",
        "group None",
        "group thru",
        "group 1-4 x",
        "group 100000 x",
        "Store Preset 0",
        "use 9",
        "name group 2",
        "name group 9 x",
        "renumber group 2 x",
        "colour group 2 0",
        "colour group 2 red",
        "f group 9",
        "preset",
        "use",
        "use nothing",
        "delete",
        "delete cue",
        "delete cue 9",
        "delete preset x",
        "delete unit 1",
        "renumber 1",
        "renumber 1 2",
        "groups 1",
    ] {
        assert!(r.command(bad, 0).is_err(), "{bad}");
    }
    assert_eq!(r.show(), before);
    assert!(empty().command("group a", 0).is_err());
}

#[test]
fn changing_a_preset_changes_the_cues_that_use_it() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "cyan 100", "preset blue", "clear"]);
    // A colour made on one unit works on all.
    run(
        &mut r,
        0,
        &["f 1 thru 12", "use blue", "dimmer 100", "store 1", "clear"],
    );
    run(&mut r, 0, &["f 20", "cyan 100", "store 1", "clear", "c 1"]);
    assert_eq!(channel(&mut r, 0, 12, 14), 255);
    // Changed on one unit, while the others still hold the old preset.
    run(
        &mut r,
        0,
        &["f 1 thru 12", "use blue", "f 1", "cyan 20", "magenta 40"],
    );
    let reply = run(&mut r, 0, &["preset blue"]);
    assert_eq!(reply, "preset blue saved, 12 values changed in cues");
    assert_eq!(channel(&mut r, 0, 12, 14), 51);
    run(&mut r, 0, &["clear"]);
    assert_eq!([1, 12].map(|n| channel(&mut r, 0, n, 14)), [51, 51]);
    // Unit 20 has the value but not the preset, and dimmers are untouched.
    assert_eq!(channel(&mut r, 0, 20, 14), 255);
    assert_eq!(channel(&mut r, 0, 12, 53), 255);
    // Undo takes back the preset and the cues together.
    run(&mut r, 0, &["undo", "undo", "clear"]);
    assert_eq!(channel(&mut r, 0, 12, 14), 255);
    // The link survives saving.
    let mut again = Runner::load(PATCH, FIXTURES, PROFILE, &r.show(), 0).unwrap();
    assert!(again.is_saved());
    assert_eq!(again.show(), r.show());
    run(
        &mut again,
        0,
        &["c 1", "f 5", "cyan 40", "preset blue", "clear"],
    );
    assert_eq!(channel(&mut again, 0, 12, 14), 102);
    // Without the preset the cues keep their look.
    run(&mut again, 0, &["delete preset blue"]);
    assert_eq!(channel(&mut again, 0, 12, 14), 102);
    assert_eq!(run(&mut again, 0, &["uses cue 1"]), "no presets in cue 1");
    // How a cue points to one. What was deleted is in the file too.
    assert!(!again.show().contains("\"preset\":"));
}

#[test]
fn position_presets_belong_to_each_unit() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 1 thru 3", "pan 50", "tilt 0 thru 100", "preset centre"],
    );
    run(&mut r, 0, &["store 1", "clear", "c 1"]);
    // Only unit 2 moves, although all had the same pan.
    run(&mut r, 0, &["f 2", "pan 100", "preset centre", "clear"]);
    assert_eq!(
        [1, 2, 3].map(|n| channel(&mut r, 0, n, 1)),
        [0x80, 255, 0x80]
    );
    assert_eq!([1, 2, 3].map(|n| channel(&mut r, 0, n, 3)), [0, 0x80, 255]);
    // It says nothing about other units.
    assert!(r.command("f 4", 0).is_ok());
    assert!(r.command("use centre", 0).is_err());
    assert_eq!(
        run(&mut r, 0, &["f 3 4", "use centre"]),
        "centre on 1 of 2 units"
    );
    // Values that come from one preset do not go into the next.
    run(&mut r, 0, &["cyan 100", "preset blue"]);
    assert_eq!(
        run(&mut r, 0, &["presets"]),
        "1 centre: pan tilt\n2 blue: cyan"
    );
}

#[test]
fn a_common_value_can_be_split_between_units() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "cyan 100", "preset mix as selective"]);
    run(&mut r, 0, &["clear"]);
    let mut r = before_layers(r);
    run(
        &mut r,
        0,
        &[
            "f 1 thru 2",
            "cyan 0 thru 40",
            "preset mix as selective",
            "clear",
        ],
    );
    run(&mut r, 0, &["f all", "use mix"]);
    assert_eq!([1, 2, 3].map(|n| channel(&mut r, 0, n, 14)), [0, 102, 255]);
}

#[test]
fn deleting_and_renumbering_cues_keeps_the_other_looks() {
    let mut r = empty();
    run(&mut r, 0, &["f all", "dimmer 100", "store 1", "clear"]);
    run(&mut r, 0, &["f 1", "cyan 100", "store 2", "clear"]);
    run(&mut r, 0, &["f 1", "magenta 100", "store 3", "clear"]);
    run(&mut r, 0, &["delete cue 2", "c 3"]);
    assert_eq!(channel(&mut r, 0, 1, 14), 255);
    assert_eq!(channel(&mut r, 0, 1, 15), 255);
    assert!(r.command("renumber 3 1.0", 0).is_err());
    run(&mut r, 0, &["renumber 3 0.5"]);
    assert_eq!(r.cue().as_deref(), Some("0.5"));
    assert!(run(&mut r, 0, &["list"]).starts_with("cue 0.5: 2 values"));
}

#[test]
fn damaged_shows_are_rejected() {
    let load = |show: &str| Runner::load(PATCH, FIXTURES, PROFILE, show, 0).err();
    assert_eq!(load("{}"), None);
    // The preset wins over a value edited by hand.
    let show = r#"{"cues":[{"id":"a","number":"1","block":false,"changes":[
        {"fixture":"iforte-ltx-01","attribute":"cyan","value":1,"preset":"blue"}]}],
        "presets":{"blue":{"cyan":65535}}}"#;
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap();
    run(&mut r, 0, &["c 1"]);
    assert_eq!(channel(&mut r, 0, 1, 14), 255);
    for bad in [
        &show.replace("\"blue\":{", "\"red\":{"),
        &show.replace("65535", "65536"),
        &show.replace("65535", "-1"),
        &show.replace("65535", "{\"iforte-ltx-01\":1.5}"),
        &show.replace("{\"cyan\":65535}", "1"),
        &show.replace("\"presets\"", "\"palettes\""),
        r#"{"presets":{"x":{"special_functions":65535}}}"#,
        r#"{"presets":[]}"#,
        r#"{"groups":{"a":[1]}}"#,
        r#"{"cues":5}"#,
        "{",
        "5",
    ] {
        assert!(load(bad).is_some(), "{bad}");
    }
}

#[test]
fn outputs_are_part_of_the_show() {
    let mut r = empty();
    let out = run(&mut r, 0, &["output"]);
    assert_eq!(out, "universes 1 to 3: sACN multicast");
    // Nothing is said about it in a show that does not need it.
    assert!(!r.show().contains("outputs"));
    let out = run(
        &mut r,
        0,
        &[
            "output 1 thru 2 artnet 10.0.0.5",
            "output 2 add sacn",
            "output 3 sacn 10.0.0.6:7000 101",
            "output 8-9 off",
        ],
    );
    let want = "\
universe 1: Art-Net to 10.0.0.5, universe 0 there
universe 2: Art-Net to 10.0.0.5, universe 1 there and sACN multicast
universe 3: sACN to 10.0.0.6:7000, universe 101 there
universes 8 to 9: not sent";
    assert_eq!(out, want);
    let show = r.show();
    let again = Show::loads(&show).unwrap();
    assert_eq!(again.dumps(), show);

    for (line, why) in [
        ("output 3 artnet", "needs the address"),
        ("output 3 artnet 10.0.0", "not an address"),
        ("output 3 artnet 255.255.255.255", "one receiver"),
        ("output 3 sacn 239.255.0.1", "one receiver"),
        ("output 3 artnet 10.0.0.5 0", "universes 1 and 3"),
        ("output 1 add artnet 10.0.0.5", "already"),
        ("output 1 artnet 10.0.0.5 32768", "0 to 32767"),
        ("output 3 sacn 0", "1 to 63999"),
        ("output 0 off", "not a universe number"),
        ("output 1 to 10.0.0.5", "how and where"),
        ("output 1", "how and where"),
        ("output all", "how and where"),
    ] {
        let e = r.command(line, 0).unwrap_err();
        assert!(e.contains(why), "{line}: {e}");
    }
    assert_eq!(r.show(), show);

    // All means all of them, and one can go back to follow the rest.
    let out = run(
        &mut r,
        0,
        &["output all artnet 10.0.0.7 16", "output 2 off"],
    );
    assert!(out.starts_with("universe 1: Art-Net to 10.0.0.7, universe 16 there\nuniverse 2: not"));
    let out = run(&mut r, 0, &["output 2 default"]);
    assert_eq!(
        out,
        "universes 1 to 3: Art-Net to 10.0.0.7, universes 16 to 18 there"
    );
    run(&mut r, 0, &["undo", "undo", "undo"]);
    assert_eq!(r.show(), show);
    run(&mut r, 0, &["output all default"]);
    assert!(!r.show().contains("outputs"));

    // A patch that would let two universes meet is refused.
    run(&mut r, 0, &["output 1 sacn 30"]);
    let e = r.command("patch 24 30.1", 0).unwrap_err();
    assert!(e.contains("universes 1 and 30"), "{e}");
    let bad = r#"{"cues":[],"groups":{},"presets":{},"outputs":{"all":[],"new":1}}"#;
    assert!(Show::loads(bad).unwrap_err().contains("outputs"));
}

#[test]
fn shifts_and_moving_in_black_are_set_with_commands() {
    let mut r = empty();
    let show = ["f 3 1 2", "dimmer 100", "store 1", "clear", "f 3 1 2"];
    run(&mut r, 0, &show);
    let out = run(&mut r, 0, &["shift 1 3"]);
    assert_eq!(out, "cue 1 is shifted 3 s over 3 units");
    let set = [
        "f none",
        "shift 1 4 middle",
        "f 5 thru 8",
        "shift 1 position 2 reverse",
        "mib 1 on",
    ];
    run(&mut r, 0, &set);
    let list = run(&mut r, 0, &["list"]);
    let want = ", shifted 4 s over 3 units from the middle, position shifted 2 s over 4 units in reverse, move in black";
    assert!(list.contains(want), "{list}");
    let cue = &r.view(0).unwrap()["cues"][0];
    assert_eq!(cue["shifts"]["position"]["units"][3], 8);
    assert_eq!(cue["mib"], true);
    let text = r.show();
    assert_eq!(Show::loads(&text).unwrap().dumps(), text);
    for (line, why) in [
        ("shift 1 3 sideways", "the order is"),
        ("shift 1 smell 3", "no smell"),
        ("shift 9 3", "no cue 9"),
        ("shift 1 beam off", "no such shift"),
        ("shift 1", "wrong use"),
        ("shift 1 -3", ""),
        ("mib 9 on", "no cue 9"),
    ] {
        let e = r.command(line, 0).unwrap_err();
        assert!(e.contains(why), "{line}: {e}");
    }
    run(&mut r, 0, &["f 1"]);
    let e = r.command("shift 1 3", 0).unwrap_err();
    assert!(e.contains("at least two"), "{e}");
    assert_eq!(r.show(), text);
    // Units that are gone are gone from here too.
    run(&mut r, 0, &["unpatch 5-7"]);
    assert!(run(&mut r, 0, &["list"]).contains("position shifted 2 s over 1 units"));
    run(
        &mut r,
        0,
        &["shift 1 off", "shift 1 position off", "mib all off"],
    );
    let list = run(&mut r, 0, &["list"]);
    assert!(!list.contains("shifted") && !list.contains("black"));
}

/// Unit 1 with a dimmer from cue 1 and a pan from cue 3, on cue 3.
fn on_cue_3() -> Runner {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "dimmer 50", "store 1", "clear"]);
    run(&mut r, 0, &["f 2", "dimmer 50", "store 2", "clear"]);
    run(&mut r, 0, &["f 1", "pan 20", "store 3", "clear"]);
    run(&mut r, 0, &["c 3"]);
    r
}

/// The number of each cue that sets the attribute of unit 1 in list 1, what it
/// sets in percent, and the preset that it has it from.
fn set_in(r: &Runner, attribute: &str) -> Vec<(String, i64, Option<String>)> {
    let sheet = r.track(1, attribute).unwrap();
    let units = sheet["units"].as_array().unwrap();
    let column = units.iter().position(|u| u["number"] == "1");
    let mut found = Vec::new();
    for cue in sheet["cues"].as_array().unwrap() {
        for set in cue["set"].as_array().unwrap() {
            if set[0].as_u64() == column.map(|c| c as u64) {
                let percent = set[1].as_f64().map_or(-1, |v| (v / 655.35).round() as i64);
                let number = cue["number"].as_str().unwrap().to_string();
                found.push((number, percent, set[2].as_str().map(str::to_string)));
            }
        }
    }
    found
}

fn plain(all: &[(&str, i64)]) -> Vec<(String, i64, Option<String>)> {
    let own = |&(cue, v): &(&str, i64)| (cue.to_string(), v, None);
    all.iter().map(own).collect()
}

#[test]
fn update_writes_into_the_cues_that_the_light_comes_from() {
    let mut r = on_cue_3();
    run(&mut r, 0, &["f 1", "dimmer 100", "pan 80", "tilt 70"]);
    let before = r.show();
    let out = run(&mut r, 0, &["update"]);
    assert_eq!(
        out,
        "cues 1 and 3 updated with 2 values. No cue up to cue 3 has the rest (1 value), which stays only in the programmer. The programmer still has all, clear empties it"
    );
    assert_eq!(set_in(&r, "dimmer"), plain(&[("1", 100)]));
    assert_eq!(set_in(&r, "pan"), plain(&[("3", 80)]));
    assert_eq!(set_in(&r, "tilt"), plain(&[]));
    // The programmer is as it was, and the cues show the same without it.
    assert_eq!(channel(&mut r, 0, 1, 3), 0xb3);
    run(&mut r, 0, &["clear"]);
    assert_eq!(channel(&mut r, 0, 1, 53), 255);
    assert_eq!(channel(&mut r, 0, 1, 1), 0xcc);
    assert_eq!(channel(&mut r, 0, 1, 3), 0x80);
    // One step brings both back.
    run(&mut r, 0, &["undo", "undo"]);
    assert_eq!(set_in(&r, "dimmer"), plain(&[("1", 50)]));
    assert_eq!(set_in(&r, "pan"), plain(&[("3", 20)]));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&r.show()).unwrap()["lists"],
        serde_json::from_str::<serde_json::Value>(&before).unwrap()["lists"]
    );
}

#[test]
fn update_is_refused_without_a_current_cue_or_something_to_write() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "dimmer 50", "store 1", "clear"]);
    let refused = |r: &mut Runner, why: &str| {
        let before = r.show();
        let e = r.command("update", 0).unwrap_err();
        assert!(e.contains(why), "{e}");
        assert_eq!(r.show(), before);
    };
    refused(&mut r, "the programmer is empty");
    run(&mut r, 0, &["f 1", "dimmer 100"]);
    refused(&mut r, "is not running");
    run(&mut r, 0, &["g", "r"]);
    refused(&mut r, "is not running");
    // Another list is running, but not the one that is chosen.
    run(&mut r, 0, &["g", "list 2 Accent"]);
    refused(&mut r, "Accent is not running");
    run(&mut r, 0, &["list 1", "clear", "f 1", "tilt 70"]);
    refused(&mut r, "no cue up to cue 1 has");
    run(&mut r, 0, &["clear", "dimmer 100", "delete cue 1"]);
    refused(&mut r, "the current cue was deleted");
    for bad in ["update 1", "update preset 1"] {
        assert!(
            r.command(bad, 0).unwrap_err().contains("wrong use"),
            "{bad}"
        );
    }
}

#[test]
fn update_keeps_the_link_of_the_programmer_alone() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "dimmer 40", "preset 1 Low", "clear"]);
    run(&mut r, 0, &["f 1", "use 1", "store 1", "clear"]);
    run(&mut r, 0, &["g", "f 1", "dimmer 60", "update"]);
    assert_eq!(set_in(&r, "dimmer"), plain(&[("1", 60)]));
    run(&mut r, 0, &["use 1", "update"]);
    let low = Some("Low".to_string());
    assert_eq!(set_in(&r, "dimmer"), [("1".to_string(), 40, low)]);
}

#[test]
fn update_does_not_go_past_a_release_or_a_block() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 1", "dimmer 50", "pan 20", "store 1", "clear"],
    );
    run(&mut r, 0, &["f 2", "dimmer 50", "store 2", "clear"]);
    run(&mut r, 0, &["in 2 dimmer release for 1", "c 2"]);
    run(&mut r, 0, &["f 1", "dimmer 100", "pan 80"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(
        out.starts_with("cue 1 updated with 1 value. No cue up to cue 2"),
        "{out}"
    );
    assert_eq!(set_in(&r, "dimmer")[0].1, 50);
    assert_eq!(set_in(&r, "pan"), plain(&[("1", 80)]));
    // A block has nothing from before it, only what it sets itself.
    run(&mut r, 0, &["block 2", "dimmer 100", "pan 60", "update"]);
    assert_eq!(set_in(&r, "pan"), plain(&[("1", 80), ("2", 60)]));
    run(&mut r, 0, &["clear", "in 2 pan off for 1", "f 1", "pan 30"]);
    let e = r.command("update", 0).unwrap_err();
    assert!(e.contains("no cue up to cue 2"), "{e}");
}

#[test]
fn update_leaves_the_cues_after_as_they_are_with_tracking_off() {
    for (tracking, later) in [("tracking off", vec![("4", 50)]), ("tracking on", vec![])] {
        let mut r = on_cue_3();
        run(&mut r, 0, &["f 2", "dimmer 20", "store 4", "clear"]);
        run(&mut r, 0, &[tracking, "f 1", "dimmer 100", "update"]);
        let mut want = vec![("1", 100)];
        want.extend(later);
        assert_eq!(set_in(&r, "dimmer"), plain(&want), "{tracking}");
    }
}

#[test]
fn update_takes_the_values_of_a_paused_programmer() {
    let mut r = on_cue_3();
    run(&mut r, 0, &["f 1", "dimmer 100", "programmer pause 1"]);
    assert_eq!(channel(&mut r, 0, 1, 53), 0x80);
    let out = run(&mut r, 0, &["update"]);
    assert!(out.ends_with("The programmer is paused"), "{out}");
    assert_eq!(channel(&mut r, 0, 1, 53), 255);
}

#[test]
fn update_writes_offsets_and_effects() {
    let mut r = empty();
    run(&mut r, 0, &["f 1 thru 4", "dimmer 50", "offset pan 10"]);
    run(&mut r, 0, &["wave dimmer 100", "store 1", "clear"]);
    run(&mut r, 0, &["f 5", "dimmer 50", "store 2", "clear", "c 2"]);
    run(&mut r, 0, &["f 1 thru 4", "speed 60", "offset pan 20"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(out.starts_with("cue 1 updated with "), "{out}");
    assert!(!out.contains("rest"), "{out}");
    // A chase has a width, which the wave of cue 1 did not have.
    run(&mut r, 0, &["clear", "chase dimmer 100"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(out.starts_with("cue 1 updated with "), "{out}");
    assert!(!out.contains("rest"), "{out}");
    assert_eq!(set_in(&r, "dimmer.width").len(), 1);
    assert_eq!(set_in(&r, "dimmer.speed")[0].0, "1");
    // An offset that no cue has stays in the programmer.
    run(&mut r, 0, &["clear", "offset tilt 20"]);
    let e = r.command("update", 0).unwrap_err();
    assert!(e.contains("(4 values)"), "{e}");
}

#[test]
fn update_writes_the_values_of_cells() {
    let bar = include_str!("../../profiles/generic-bar-8-rgb.json");
    let bar = Profile::loads(bar).unwrap();
    let rig = Rig {
        units: Units::new(),
        types: [("bar".to_string(), bar)].into(),
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    run(&mut r, 0, &["patch 1 bar 1.1", "f 1", "dimmer 100"]);
    run(&mut r, 0, &["f 1.1 1.2", "cyan 50", "store 1", "clear"]);
    run(&mut r, 0, &["g", "f 1.2 1.3", "cyan 100"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(
        out.starts_with("cue 1 updated with 1 value. No cue up to cue 1 has the rest (1 value)"),
        "{out}"
    );
    run(&mut r, 0, &["clear"]);
    r.tick(0).unwrap();
    let frame = &r.frames()[0];
    assert_eq!([frame[0], frame[3], frame[6]], [0x7f, 0, 255]);
}

#[test]
fn update_needs_the_same_right_as_store() {
    let of = |word| ACTIONS.iter().find(|a| a.word() == word).unwrap().kind;
    assert!(of("update") == of("store"));
}

#[test]
fn update_says_what_gets_ready_from_a_later_cue() {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 1", "dimmer 50", "pan 10", "store 1", "clear"],
    );
    run(&mut r, 0, &["f 1", "dimmer 0", "store 2", "clear"]);
    run(
        &mut r,
        0,
        &["f 1", "dimmer 100", "pan 90", "store 3", "clear"],
    );
    run(&mut r, 0, &["mib 3 on", "c 2"]);
    run(&mut r, 0, &["f 1", "pan 40"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(out.starts_with("cue 1 updated with 1 value"), "{out}");
    let ahead =
        "pan of unit 1 is now getting ready from cue 3, so the light does not show what cue 2 has";
    assert!(out.contains(ahead), "{out}");
    run(&mut r, 0, &["clear"]);
    // Getting ready takes a moment.
    assert_eq!(channel(&mut r, 10 * S, 1, 1), 0xe6);
    // Without moving in black there is nothing to say.
    run(&mut r, 10 * S, &["mib 3 off", "c 2", "f 1", "pan 30"]);
    let out = run(&mut r, 10 * S, &["update"]);
    assert!(!out.contains("getting ready"), "{out}");
}

#[test]
fn update_leaves_a_setting_that_an_effect_has_let_go_of() {
    let mut r = empty();
    run(&mut r, 0, &["f 1 thru 4", "dimmer 50", "wave dimmer 100"]);
    run(
        &mut r,
        0,
        &["store 1", "clear", "f 5", "dimmer 50", "store 3"],
    );
    // Cue 3 lets go of the width, as the wave of cue 1 had none.
    run(&mut r, 0, &["clear", "f 1 thru 4", "step dimmer 100"]);
    run(&mut r, 0, &["store 2 only", "clear", "c 3"]);
    let width = set_in(&r, "dimmer.width");
    assert_eq!(width, plain(&[("2", 50), ("3", -1)]));
    run(&mut r, 0, &["f 1 thru 4", "chase dimmer 100"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(out.contains("has the rest (settings of effects)"), "{out}");
    assert_eq!(set_in(&r, "dimmer.width"), width);
}

/// Unit 1 in cue 1 of the first list and of list 2, which was started last.
fn two_lists() -> Runner {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "dimmer 50", "store 1", "clear"]);
    run(&mut r, 0, &["list 2 Accent", "f 1", "dimmer 20", "store 1"]);
    run(
        &mut r,
        0,
        &["clear", "list 1", "g", "g 2", "f 1", "dimmer 80"],
    );
    r
}

#[test]
fn update_keeps_the_light_at_clear_over_another_list() {
    let mut r = two_lists();
    run(&mut r, 0, &["update", "clear"]);
    assert_eq!(channel(&mut r, 0, 1, 53), 0xcc);
}

#[test]
fn update_says_that_a_list_with_a_higher_priority_goes_first() {
    let mut r = two_lists();
    run(&mut r, 0, &["priority 8 2"]);
    let out = run(&mut r, 0, &["update"]);
    assert!(out.contains("Accent has a higher priority"), "{out}");
}

/// Make the presets as they were before layers, where one value that all saved
/// units had was for all units.
fn before_layers(r: Runner) -> Runner {
    let mut file = saved(&r);
    file.as_object_mut().unwrap().remove("preset_shared");
    file.as_object_mut().unwrap().remove("preset_types");
    for preset in file["presets"].as_object_mut().unwrap().values_mut() {
        for level in preset.as_object_mut().unwrap().values_mut() {
            let mut each = level.as_object().unwrap().values();
            let first = each.next().unwrap().clone();
            if each.all(|v| *v == first) {
                *level = first;
            }
        }
    }
    let show = file.to_string();
    Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).unwrap()
}

/// Units 1 to 3 have dimmer from preset Low at 40, in cues 1, 2 and 3 of the
/// first list. Cue 3 is current and tracks the others.
fn on_a_preset() -> Runner {
    let mut r = empty();
    run(
        &mut r,
        0,
        &["f 1", "dimmer 40", "preset 1 Low as selective"],
    );
    run(&mut r, 0, &["clear"]);
    let mut r = before_layers(r);
    for cue in 1..=3 {
        let unit = format!("f {cue}");
        let store = format!("store {cue}");
        run(&mut r, 0, &[&unit, "use 1", &store, "clear"]);
    }
    run(&mut r, 0, &["c 3"]);
    r
}

/// The dimmers of units 1 to 4.
fn dimmers(r: &mut Runner) -> [u8; 4] {
    [1, 2, 3, 4].map(|n| channel(r, 0, n, 53))
}

fn saved(r: &Runner) -> serde_json::Value {
    serde_json::from_str(&r.show()).unwrap()
}

#[test]
fn update_preset_changes_all_cues_that_use_it() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 1", "dimmer 60", "pan 20"]);
    let before = saved(&r);
    let out = run(&mut r, 0, &["update preset"]);
    assert_eq!(
        out,
        "preset Low updated with 1 value, 3 values changed in cues. Left as they are, without a preset in cue 3: 1 value. The programmer still has all, clear empties it"
    );
    let low = |cue: &str| (cue.to_string(), 60, Some("Low".to_string()));
    assert_eq!(set_in(&r, "dimmer"), [low("1")]);
    assert_eq!(set_in(&r, "pan"), plain(&[]));
    run(&mut r, 0, &["clear"]);
    assert_eq!(dimmers(&mut r), [0x99, 0x99, 0x99, 0]);
    assert_eq!(channel(&mut r, 0, 1, 1), 0x80);
    // One step brings the preset and the cues back.
    run(&mut r, 0, &["undo", "undo"]);
    let after = saved(&r);
    for part in ["presets", "cues", "lists"] {
        assert_eq!(after[part], before[part], "{part}");
    }
    run(&mut r, 0, &["clear"]);
    assert_eq!(dimmers(&mut r), [0x66, 0x66, 0x66, 0]);
}

#[test]
fn update_preset_keeps_a_value_for_each_unit_if_two_differ() {
    for lines in [
        // Two new values.
        &["f 1", "dimmer 60", "f 2", "dimmer 80"][..],
        // One new value, and one that the programmer has from the preset.
        &["f 1 2", "use 1", "f 1", "dimmer 60"][..],
    ] {
        let mut r = on_a_preset();
        run(&mut r, 0, lines);
        run(&mut r, 0, &["update preset", "clear"]);
        let two = if lines.contains(&"use 1") { 0x66 } else { 0xcc };
        assert_eq!(dimmers(&mut r), [0x99, two, 0x66, 0], "{lines:?}");
        // A unit that was not made with it still has the old value.
        run(&mut r, 0, &["f 4", "use 1"]);
        assert_eq!(channel(&mut r, 0, 4, 53), 0x66);
    }
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 1 2", "dimmer 60", "update preset", "clear"]);
    run(&mut r, 0, &["f 4", "use 1"]);
    assert_eq!(channel(&mut r, 0, 4, 53), 0x99);
}

#[test]
fn update_preset_leaves_values_from_another_preset() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 4", "dimmer 80", "preset 2 High", "clear"]);
    run(&mut r, 0, &["f 1", "use 2"]);
    let before = r.show();
    let e = r.command("update preset", 0).unwrap_err();
    assert!(
        e.contains("from another preset than in cue 3: 1 value"),
        "{e}"
    );
    assert_eq!(r.show(), before);
    run(&mut r, 0, &["f 2", "dimmer 60"]);
    let out = run(&mut r, 0, &["update preset"]);
    assert!(out.starts_with("preset Low updated with 1 value"), "{out}");
    assert!(out.contains("another preset than in cue 3"), "{out}");
    run(&mut r, 0, &["clear"]);
    // Unit 1 follows Low, which has one value for all, and High is as it was.
    assert_eq!(dimmers(&mut r), [0x99, 0x99, 0x99, 0]);
    run(&mut r, 0, &["f 4", "use 2"]);
    assert_eq!(channel(&mut r, 0, 4, 53), 0xcc);
}

#[test]
fn update_preset_writes_several_presets_and_other_lists_follow() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 4", "pan 20", "preset 2 Side", "store 3"]);
    run(&mut r, 0, &["clear", "list 2 Accent", "f 5", "use 1"]);
    run(&mut r, 0, &["store 1", "clear", "list 1"]);
    run(&mut r, 0, &["f 1", "dimmer 60", "f 4", "pan 80"]);
    let out = run(&mut r, 0, &["update preset"]);
    assert!(
        out.starts_with("presets Low and Side updated with 2 values, 5 values changed in cues."),
        "{out}"
    );
    run(&mut r, 0, &["clear", "r all", "c 1 2"]);
    assert_eq!(channel(&mut r, 0, 5, 53), 0x99);
}

#[test]
fn update_preset_is_refused_without_a_cue_or_something_to_write() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "dimmer 40", "preset 1 Low", "clear"]);
    run(&mut r, 0, &["f 1", "use 1", "store 1", "clear"]);
    let refused = |r: &mut Runner, why: &str| {
        let before = r.show();
        let e = r.command("update preset", 0).unwrap_err();
        assert!(e.contains(why), "{e}");
        assert_eq!(r.show(), before);
    };
    refused(&mut r, "the programmer is empty");
    run(&mut r, 0, &["f 1", "dimmer 60"]);
    refused(&mut r, "is not running");
    run(&mut r, 0, &["g", "clear", "f 1", "use 1"]);
    refused(&mut r, "from their preset already: 1 value");
    run(&mut r, 0, &["clear", "f 2", "dimmer 60"]);
    refused(&mut r, "without a preset in cue 1: 1 value");
    // A released value comes from no preset.
    run(
        &mut r,
        0,
        &["clear", "f 2", "dimmer 10", "store 2", "clear"],
    );
    run(&mut r, 0, &["in 2 dimmer release for 1", "c 2", "f 1"]);
    run(&mut r, 0, &["dimmer 60"]);
    refused(&mut r, "without a preset in cue 2: 1 value");
    run(&mut r, 0, &["delete cue 2"]);
    refused(&mut r, "the current cue was deleted");
    let bad = r.command("update preset 1", 0).unwrap_err();
    assert!(bad.contains("wrong use"), "{bad}");
}

#[test]
fn update_preset_takes_a_paused_programmer_and_keeps_the_link() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 1", "dimmer 60", "programmer pause 1"]);
    let out = run(&mut r, 0, &["update preset"]);
    assert!(out.ends_with("The programmer is paused"), "{out}");
    assert_eq!(dimmers(&mut r), [0x99, 0x99, 0x99, 0]);
    // It comes from the preset now.
    let e = r.command("update preset", 0).unwrap_err();
    assert!(e.contains("from their preset already"), "{e}");
}

#[test]
fn update_preset_keeps_the_light_at_clear_over_another_list() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["list 2 Accent", "f 1", "dimmer 20", "store 1"]);
    run(&mut r, 0, &["clear", "list 1", "g 2", "f 1"]);
    run(&mut r, 0, &["dimmer 80", "update preset", "clear"]);
    assert_eq!(channel(&mut r, 0, 1, 53), 0xcc);
}

#[test]
fn update_preset_writes_offsets() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "offset pan 10", "preset 1 Off"]);
    run(
        &mut r,
        0,
        &["store 1", "clear", "c 1", "f 1", "offset pan 20"],
    );
    let out = run(&mut r, 0, &["update preset"]);
    assert!(out.starts_with("preset Off updated with "), "{out}");
    assert!(!out.contains("Left"), "{out}");
}

#[test]
fn update_preset_writes_the_values_of_cells() {
    let bar = include_str!("../../profiles/generic-bar-8-rgb.json");
    let bar = Profile::loads(bar).unwrap();
    let rig = Rig {
        units: Units::new(),
        types: [("bar".to_string(), bar)].into(),
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    run(&mut r, 0, &["patch 1 bar 1.1", "patch 2 bar 1.101"]);
    run(&mut r, 0, &["f 1 2", "dimmer 100", "store 1", "clear"]);
    run(&mut r, 0, &["f 1", "cyan 50", "preset 1 Pale as selective"]);
    run(&mut r, 0, &["clear"]);
    // As a preset from before layers, with one value for all units.
    let mut show = saved(&r);
    show.as_object_mut().unwrap().remove("preset_shared");
    show.as_object_mut().unwrap().remove("preset_types");
    let cyan = &mut show["presets"]["preset-1"]["cyan"];
    *cyan = cyan.as_object().unwrap().values().next().unwrap().clone();
    let bar = include_str!("../../profiles/generic-bar-8-rgb.json");
    let rig = Rig {
        units: Units::new(),
        types: [("bar".to_string(), Profile::loads(bar).unwrap())].into(),
    };
    let mut r = Runner::open(rig, &show.to_string(), 0).unwrap();
    run(&mut r, 0, &["f 1 2", "use 1", "store 1", "clear", "c 1"]);
    let cyan = |r: &mut Runner| {
        r.tick(0).unwrap();
        let frame = &r.frames()[0];
        [frame[0], frame[3], frame[100], frame[103]]
    };
    let before = cyan(&mut r);
    // One cell changes that cell of that unit alone.
    run(&mut r, 0, &["f 1.2", "cyan 100", "update preset", "clear"]);
    assert_eq!(cyan(&mut r), [before[0], 0, before[2], before[3]]);
    // All cells of a unit are one value for the unit.
    run(&mut r, 0, &["undo", "undo", "f 1", "cyan 100"]);
    run(&mut r, 0, &["update preset", "clear"]);
    assert_eq!(cyan(&mut r), [0, 0, 0, 0]);
}

#[test]
fn update_preset_needs_the_same_right_as_preset() {
    assert_eq!(needs("update preset"), needs("preset 1 Low"));
    assert_eq!(needs("update preset"), Ok(Right::Change));
}

#[test]
fn update_preset_keeps_a_linked_value_that_the_cue_has_without_the_preset() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 4", "use 1", "f 1", "dimmer 60"]);
    assert_eq!(dimmers(&mut r)[3], 0x66);
    let out = run(&mut r, 0, &["update preset"]);
    assert!(out.contains("without a preset in cue 3: 1 value"), "{out}");
    assert_eq!(dimmers(&mut r), [0x99, 0x66, 0x66, 0x66]);
    run(&mut r, 0, &["clear", "f 4", "use 1"]);
    assert_eq!(channel(&mut r, 0, 4, 53), 0x66);
}

#[test]
fn update_preset_keeps_a_linked_value_that_the_cue_has_from_another_preset() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 2", "dimmer 80", "preset 2 High", "store 3"]);
    run(&mut r, 0, &["clear", "f 2", "use 1", "f 1", "dimmer 60"]);
    let out = run(&mut r, 0, &["update preset"]);
    assert!(
        out.contains("another preset than in cue 3: 1 value"),
        "{out}"
    );
    assert_eq!(dimmers(&mut r), [0x99, 0x66, 0x66, 0]);
    // The cue still has the other preset.
    run(&mut r, 0, &["clear"]);
    assert_eq!(dimmers(&mut r), [0x99, 0xcc, 0x66, 0]);
}

#[test]
fn update_preset_moves_other_programmers_along() {
    let mut r = on_a_preset();
    run(&mut r, 0, &["f 1 4", "use 1", "programmer new"]);
    run(&mut r, 0, &["f 1", "dimmer 60", "update preset"]);
    assert_eq!(dimmers(&mut r), [0x99, 0x99, 0x99, 0x99]);
    // The first programmer still has both from the preset.
    run(&mut r, 0, &["clear", "programmer 1"]);
    assert_eq!(dimmers(&mut r), [0x99, 0x99, 0x99, 0x99]);
    let e = r.command("update preset", 0).unwrap_err();
    assert!(e.contains("from their preset already: 1 value"), "{e}");
}

#[test]
fn strip_spreads_in_selection_order_as_one_edit() {
    let mut r = empty();
    run(&mut r, 0, &["f 1", "dimmer 40 thru 80"]);
    assert_eq!(channel(&mut r, 0, 1, 53), 102);
    run(&mut r, 0, &["f 2 thru 1", "pan -270deg thru 270deg"]);
    assert_eq!([1, 2].map(|n| channel(&mut r, 0, n, 1)), [255, 0]);
    run(&mut r, 0, &["undo"]);
    assert_eq!([1, 2].map(|n| channel(&mut r, 0, n, 1)), [128, 128]);
    run(&mut r, 0, &["f 6 thru 1", "dimmer 0 thru 100"]);
    assert_eq!(
        [6, 5, 4, 3, 2, 1].map(|n| channel(&mut r, 0, n, 53)),
        [0, 51, 102, 153, 204, 255]
    );
}
