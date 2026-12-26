//! `gel BOOK NUMBER` on a desk, down to what is sent.

use std::path::PathBuf;

use lumora_desk::apps::{needs, order as app, Apps, Right, Want};
use lumora_desk::runner::{Reply, Runner, GELS_SHOWN};
use lumora_desk::spectra::{Emitter, LampData, Quality};
use lumora_desk::users::{order, Users};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};
use serde_json::json;

/// Made up: a head with a wheel, a light that no estimate knows, and `cto`.
fn head() -> String {
    let names = [
        "dimmer",
        "pan",
        "colour_wheel_1",
        "cyan",
        "magenta",
        "yellow",
        "yellow_led",
        "cto",
    ];
    let attributes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name": name, "coarse": i + 1, "default": 0}))
        .collect();
    json!({
        "manufacturer": "Test", "model": "Head", "mode": "m", "channels": 8,
        "inverted": ["cyan", "magenta", "yellow"], "attributes": attributes,
    })
    .to_string()
}

/// Made up: two RGB cells, one of white alone, and a white beside them all,
/// with zoom and focus.
fn parts() -> String {
    let names = [
        "cyan.1",
        "magenta.1",
        "yellow.1",
        "cyan.2",
        "magenta.2",
        "yellow.2",
        "white.3",
        "white",
        "zoom",
        "focus",
    ];
    let attributes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name": name, "coarse": i + 1, "default": 0}))
        .collect();
    let inverted = &names[..6];
    json!({
        "manufacturer": "Test", "model": "Parts", "mode": "m", "channels": 10,
        "inverted": inverted, "attributes": attributes,
    })
    .to_string()
}

/// Made up data that also names zoom and focus, which are no emitters.
fn parts_data() -> String {
    let emitter = |attribute: &str, at: f64| Emitter {
        attribute: attribute.into(),
        source: "made up for a test".into(),
        date: "2026-01-01".into(),
        quality: Quality::Measured,
        spectrum: vec![(at - 30.0, 0.0), (at, 1.0), (at + 30.0, 0.0)],
    };
    let emitters = vec![
        emitter("cyan", 630.0),
        emitter("magenta", 525.0),
        emitter("yellow", 460.0),
        emitter("white", 560.0),
        emitter("zoom", 630.0),
        emitter("focus", 460.0),
    ];
    let data = LampData::new("Test".into(), "Parts".into(), "m".into(), emitters);
    data.unwrap().write()
}

/// Made up spectra for the whole of the generic RGBW, only for this test.
fn measured() -> String {
    let emitter = |attribute: &str, at: f64, width: f64| Emitter {
        attribute: attribute.into(),
        source: "made up for a test".into(),
        date: "2026-01-01".into(),
        quality: Quality::Measured,
        spectrum: (0..81)
            .map(|i| {
                let nm = 380.0 + 5.0 * f64::from(i);
                (nm, (-((nm - at) / width).powi(2)).exp())
            })
            .collect(),
    };
    let emitters = vec![
        emitter("cyan", 630.0, 15.0),
        emitter("magenta", 525.0, 25.0),
        emitter("yellow", 460.0, 15.0),
        emitter("white", 560.0, 90.0),
    ];
    let data = LampData::new(
        "Generic".into(),
        "RGBW".into(),
        "red, green, blue, white".into(),
        emitters,
    );
    data.unwrap().write()
}

/// A folder with the example book and the data above.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("colour/books")).unwrap();
    std::fs::create_dir_all(dir.join("colour/lamps")).unwrap();
    let book = include_str!("../../gels/examples.json");
    std::fs::write(dir.join("colour/books/examples.json"), book).unwrap();
    std::fs::write(dir.join("colour/lamps/rgbw.json"), measured()).unwrap();
    std::fs::write(dir.join("colour/lamps/parts.json"), parts_data()).unwrap();
    dir
}

/// 1 head at channel 1, 2 RGBW at 11, 3 dimmer at 21, 4 RGB at 31, 5 bar at
/// 41, 6 with inks at 101 and 7 with parts at 201.
fn desk(name: &str) -> Runner {
    let load = |text: &str| Profile::loads(text).unwrap();
    let types: Types = [
        ("head", head()),
        (
            "rgbw",
            include_str!("../../profiles/generic-rgbw.json").into(),
        ),
        (
            "dim",
            include_str!("../../profiles/generic-dimmer.json").into(),
        ),
        (
            "rgb",
            include_str!("../../profiles/generic-rgb.json").into(),
        ),
        (
            "bar",
            include_str!("../../profiles/generic-bar-8-rgb.json").into(),
        ),
        (
            "inks",
            include_str!("../../profiles/robe-iforte-ltx-mode-1.json").into(),
        ),
        ("parts", parts()),
    ]
    .into_iter()
    .map(|(name, text)| (name.to_string(), load(&text)))
    .collect();
    let rig = Rig {
        units: Units::new(),
        types,
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    let show = folder(name).join("show.json");
    assert!(r.follow_colours(Some(&show)).is_empty());
    for line in [
        "patch 1 head 1.1",
        "patch 2 rgbw 1.11",
        "patch 3 dim 1.21",
        "patch 4 rgb 1.31",
        "patch 5 bar 1.41",
        "patch 6 inks 1.101",
        "patch 7 parts 1.201",
    ] {
        say(&mut r, line);
    }
    r
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(t)) => t,
        other => panic!("{line}: {other:?}"),
    }
}

fn fail(r: &mut Runner, line: &str) -> String {
    r.command(line, 0).unwrap_err()
}

fn dmx(r: &mut Runner) -> Vec<u8> {
    r.tick(1_000_000).unwrap();
    r.frames()[0].to_vec()
}

#[test]
fn each_type_gets_its_mix_and_nothing_else_changes() {
    let mut r = desk("mix");
    for line in [
        "f 1",
        "pan 30",
        "colour_wheel_1 40",
        "cto 20",
        "yellow_led 80",
        "f 1 thru 3 6",
        "dimmer 70",
    ] {
        say(&mut r, line);
    }
    let before = dmx(&mut r);

    let check = say(&mut r, "gel check Examples EX1");
    assert_eq!(dmx(&mut r), before);
    let reply = say(&mut r, "gel examples ex1");
    assert_eq!(reply, check);
    assert!(reply.contains("lowest score "), "{reply}");
    assert!(
        reply.ends_with(" (estimate). 4 selected, 1 estimated, 2 skipped"),
        "{reply}"
    );

    let after = dmx(&mut r);
    // Dimmer, pan, wheel and cto of the head.
    for channel in [0, 1, 2, 7] {
        assert_eq!(after[channel], before[channel], "channel {channel}");
    }
    // Red light is high on both, which the profiles call inverted cyan.
    for [red, green, blue] in [[3, 4, 5], [10, 11, 12]] {
        // The RGBW has a virtual dimmer, at 70.
        assert!(after[red] > 150, "{after:?}");
        assert!(after[green] < 60 && after[blue] < 60, "{after:?}");
    }
    // What no data covers does not stay on.
    assert!(before[6] > 200);
    assert_eq!(after[6], 0);
    // The dimmer and the lamp with inks.
    assert_eq!(after[20], before[20]);
    assert_eq!(after[100..], before[100..]);

    say(&mut r, "undo");
    assert_eq!(dmx(&mut r), before);
}

#[test]
fn only_an_estimate_is_called_one() {
    let mut r = desk("estimate");
    say(&mut r, "f 2");
    let reply = say(&mut r, "gel Examples EX2");
    assert!(!reply.contains("(estimate)"), "{reply}");
    assert!(
        reply.ends_with("1 selected, 0 estimated, 0 skipped"),
        "{reply}"
    );
    say(&mut r, "f 4");
    let reply = say(&mut r, "gel Examples EX1");
    assert!(reply.contains("(estimate)"), "{reply}");
    // The virtual dimmer is not touched, so it is still down.
    assert_eq!(dmx(&mut r)[30..33], [0, 0, 0]);
    say(&mut r, "dimmer 100");
    let sent = dmx(&mut r);
    assert!(sent[30] > 200 && sent[31] < 60 && sent[32] < 60, "{sent:?}");
}

#[test]
fn every_cell_or_the_selected_ones() {
    let mut r = desk("cells");
    say(&mut r, "f 5");
    say(&mut r, "dimmer 100");
    say(&mut r, "gel Examples EX1");
    let sent = dmx(&mut r);
    for cell in sent[40..64].chunks(3) {
        assert!(cell[0] > 200 && cell[2] < 60, "{sent:?}");
    }
    say(&mut r, "f 5.2");
    say(&mut r, "gel Examples EX3");
    let now = dmx(&mut r);
    assert!(now[45] > now[43], "{now:?}");
    assert_eq!(now[40..43], sent[40..43]);
    assert_eq!(now[46..64], sent[46..64]);
    // A whole unit and one of its cells are one lamp.
    say(&mut r, "f 5 5.2");
    let reply = say(&mut r, "gel Examples EX1");
    assert!(
        reply.ends_with("1 selected, 1 estimated, 0 skipped"),
        "{reply}"
    );
}

#[test]
fn nothing_happens_when_it_cannot() {
    let mut r = desk("cannot");
    assert!(fail(&mut r, "gel Examples EX1").contains("select units first"));
    say(&mut r, "f 3 6");
    let before = (dmx(&mut r), r.show());
    for line in ["gel Examples EX1", "gel check Examples EX1"] {
        assert!(fail(&mut r, line).contains("can mix colours"), "{line}");
    }
    say(&mut r, "f 4");
    for (line, why) in [
        ("gel Examples EX5", "has no curve"),
        ("gel Examples 99", "no filter 99"),
        ("gel Other one EX1", "no gel book Other one"),
        ("gel Examples", "wrong use of gel"),
        ("gel", "wrong use of gel"),
    ] {
        let error = fail(&mut r, line);
        assert!(error.contains(why), "{line}: {error}");
    }
    assert_eq!((dmx(&mut r), r.show()), before);
}

#[test]
fn a_limit_holds_for_it() {
    let mut r = desk("limits");
    for line in ["f 4", "group 1 Theirs", "f none"] {
        say(&mut r, line);
    }
    let home = folder("limits-users");
    let users = Users::open(&home).0;
    users
        .order(order("add Kim change").unwrap().unwrap())
        .unwrap();
    r.set_users(Users::open(&home).0);
    match r.command("user Kim units Theirs", 0) {
        Ok(Reply::Users(o)) => Users::open(&home).0.order(o).unwrap(),
        other => panic!("{other:?}"),
    };
    let work = |r: &mut Runner, lines: &[&str]| {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        r.work_as("Kim", "127.0.0.1", Right::Change, None, &lines)
    };
    let before = dmx(&mut r);
    let error = work(&mut r, &["f 2 4", "gel Examples EX1"]).unwrap_err();
    assert!(error.contains("your limits"), "{error}");
    assert_eq!(dmx(&mut r), before);
    work(&mut r, &["f 2 4", "gel check Examples EX1"]).unwrap();
    assert_eq!(dmx(&mut r), before);
    work(&mut r, &["f 4", "dimmer 100", "gel Examples EX1"]).unwrap();
    assert!(dmx(&mut r)[30] > 200);
}

#[test]
fn parts_with_other_emitters_are_mixed_apart() {
    let mut r = desk("parts");
    for line in ["f 7", "white 100", "zoom 40", "focus 60"] {
        say(&mut r, line);
    }
    let before = dmx(&mut r);
    let reply = say(&mut r, "gel Examples EX3");
    let white = "2 parts are set dark, as they cannot mix colours";
    assert!(reply.ends_with(white), "{reply}");
    assert!(
        reply.contains("1 selected, 0 estimated, 0 skipped"),
        "{reply}"
    );
    let sent = dmx(&mut r);
    // Both RGB cells are blue, and the whites do not shine with them.
    for cell in sent[200..206].chunks(3) {
        assert!(cell[2] > 200 && cell[2] > cell[0], "{sent:?}");
    }
    assert_eq!(sent[206..208], [0, 0]);
    // Data names them, but they are no emitters.
    assert_eq!(sent[208..210], before[208..210]);
    // A white cell alone cannot mix, so nothing happens to it.
    say(&mut r, "undo");
    say(&mut r, "f 7.3");
    assert!(fail(&mut r, "gel Examples EX3").contains("can mix colours"));
    assert_eq!(dmx(&mut r), before);
}

#[test]
fn check_needs_only_look() {
    let right = |line: &str| needs(line).unwrap();
    assert_eq!(right("gel check Examples EX1"), Right::Look);
    assert_eq!(right("gel check Other book EX1"), Right::Look);
    assert_eq!(right("gel Examples EX1"), Right::Change);
    // A book with the name check.
    assert_eq!(right("gel check EX1"), Right::Change);

    let mut r = desk("look");
    let lines = ["gel check Examples EX1".to_string()];
    // It is let through, and a program that only looks has nothing selected.
    let error = r.work_as("Ann", "127.0.0.1", Right::Look, None, &lines);
    assert!(error.unwrap_err().contains("select units first"));
}

/// The books of this test: the example, and a made up one with a clear filter,
/// a name that is markup and one without a curve.
fn books(name: &str) -> Runner {
    let mut r = desk(name);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}"));
    let filter = |number: &str, name: &str, curve: serde_json::Value| {
        let mut one = json!({"number": number, "name": name, "source": "made up for a test"});
        if !curve.is_null() {
            one["curve"] = curve;
        }
        one
    };
    let book = json!({"revision": 1, "name": "More <b>", "filters": [
        filter("10", "Clear", json!([[380, 1.0], [780, 1.0]])),
        filter("9", "<i>No curve</i>", json!(null)),
    ]});
    std::fs::write(dir.join("colour/books/more.json"), book.to_string()).unwrap();
    r.reread_colours();
    r
}

fn told(r: &Runner) -> serde_json::Value {
    r.view(0).unwrap()["gels"].clone()
}

fn numbers(gels: &serde_json::Value) -> Vec<&str> {
    let all = gels["filters"].as_array().unwrap().iter();
    all.map(|f| f["number"].as_str().unwrap()).collect()
}

#[test]
fn the_page_is_told_the_books_and_swatches() {
    let mut r = books("told");
    let gels = told(&r);
    assert_eq!(gels["books"], json!(["Examples", "More <b>"]));
    assert_eq!(gels["book"], "Examples");
    assert_eq!(
        (&gels["find"], &gels["sort"]),
        (&json!(""), &json!("number"))
    );
    assert_eq!(gels["chosen"], json!(null));
    assert_eq!(numbers(&gels), ["EX1", "EX2", "EX3", "EX4", "EX5"]);
    // No curves are sent.
    assert_eq!(
        gels["filters"][4],
        json!({"number": "EX5", "name": "Example without a curve", "colour": null})
    );
    let first = gels["filters"][0].as_object().unwrap();
    assert_eq!(
        first.keys().collect::<Vec<_>>(),
        ["colour", "name", "number"]
    );
    // Half of the light in 3200 K is a grey on the screen, not orange.
    let grey = gels["filters"][3]["colour"].as_str().unwrap();
    for at in [1, 3, 5] {
        let part = u8::from_str_radix(&grey[at..at + 2], 16).unwrap();
        assert!(part.abs_diff(188) <= 1, "{grey}");
    }

    say(&mut r, "gels sort hue");
    assert_eq!(numbers(&told(&r)), ["EX1", "EX2", "EX3", "EX4", "EX5"]);
    say(&mut r, "gels sort name");
    assert_eq!(numbers(&told(&r)), ["EX3", "EX2", "EX4", "EX1", "EX5"]);
    say(&mut r, "gels find  GRE ");
    let gels = told(&r);
    assert_eq!(
        (&gels["find"], numbers(&gels)),
        (&json!("GRE"), vec!["EX2", "EX4"])
    );
    say(&mut r, "gels find");
    assert_eq!(numbers(&told(&r)).len(), 5);

    say(&mut r, "gels book more <B>");
    say(&mut r, "gels sort number");
    let gels = told(&r);
    assert_eq!(gels["book"], "More <b>");
    assert_eq!(
        gels["filters"],
        json!([
            {"number": "9", "name": "<i>No curve</i>", "colour": null},
            {"number": "10", "name": "Clear", "colour": "#ffffff"},
        ])
    );
}

#[test]
fn choosing_changes_no_light_and_nothing_in_the_show() {
    let mut r = books("choose");
    for line in ["f 1 thru 7", "dimmer 70"] {
        say(&mut r, line);
    }
    let state = |r: &mut Runner| {
        let mut view = r.view(0).unwrap();
        view.as_object_mut().unwrap().remove("gels");
        (dmx(r), r.show(), view)
    };
    let before = state(&mut r);
    let reply = say(&mut r, "gels choose ex2");
    assert_eq!(reply, "EX2 Example green is chosen. No light changes");
    assert_eq!(state(&mut r), before);
    let chosen = told(&r)["chosen"].clone();
    assert_eq!(
        (&chosen["book"], &chosen["number"], &chosen["name"]),
        (&json!("Examples"), &json!("EX2"), &json!("Example green"))
    );
    // It stays when it is searched away or another book is looked at.
    say(&mut r, "gels find blue");
    say(&mut r, "gels book More <b>");
    assert_eq!(told(&r)["chosen"], chosen);
    assert_eq!(state(&mut r), before);
    // Undo takes back the dimmer, not the choice.
    say(&mut r, "undo");
    assert_eq!(told(&r)["chosen"], chosen);

    for (line, why) in [
        ("gels choose EX1", "has no filter EX1"),
        ("gels book Other", "no gel book Other"),
        ("gels sort size", "wrong use of gels"),
        ("gels choose", "wrong use of gels"),
        ("gels", "wrong use of gels"),
    ] {
        let error = fail(&mut r, line);
        assert!(error.contains(why), "{line}: {error}");
    }
}

#[test]
fn each_user_has_their_own_choice() {
    let mut r = books("own");
    say(&mut r, "gels choose EX1");
    let theirs =
        |r: &mut Runner, name: &str| r.as_user(name, "127.0.0.1", false, |r| told(r)).unwrap();
    assert_eq!(theirs(&mut r, "Kim")["chosen"], json!(null));
    // To only look is enough.
    assert_eq!(needs("gels choose EX3").unwrap(), Right::Look);
    for (name, line) in [("Kim", "gels choose EX3"), ("Ann", "gels sort name")] {
        let lines = [line.to_string()];
        r.work_as(name, "127.0.0.1", Right::Look, None, &lines)
            .unwrap();
    }
    assert_eq!(theirs(&mut r, "Kim")["chosen"]["number"], "EX3");
    assert_eq!(theirs(&mut r, "Kim")["sort"], "number");
    assert_eq!(theirs(&mut r, "Ann")["sort"], "name");
    assert_eq!(told(&r)["chosen"]["number"], "EX1");
    assert_eq!(told(&r)["sort"], "number");
    r.forget_user("Kim");
    assert_eq!(theirs(&mut r, "Kim")["chosen"], json!(null));
}

#[test]
fn a_program_sees_its_own_choice() {
    let mut r = books("program");
    say(&mut r, "gels choose EX1");
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gels-desk-program-apps");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut apps = Apps::open(&home).0;
    let (_, key) = apps.order(app("Ai look").unwrap().unwrap()).unwrap();
    let key = key.unwrap();
    let ask = |apps: &mut Apps, r: &mut Runner, want| apps.answer(&key, want, r, None).unwrap();
    let look = || Want::Look("/gels".into());
    assert_eq!(ask(&mut apps, &mut r, look())["chosen"], json!(null));
    let lines = vec!["gels choose EX3".to_string()];
    ask(&mut apps, &mut r, Want::Run { lines, task: None });
    assert_eq!(ask(&mut apps, &mut r, look())["chosen"]["number"], "EX3");
    assert_eq!(told(&r)["chosen"]["number"], "EX1");
    // Removed, and let in again under the name, it starts anew.
    r.forget_program("ai");
    assert_eq!(ask(&mut apps, &mut r, look())["chosen"], json!(null));
}

#[test]
fn a_large_book_is_told_in_part_and_anew_when_read_again() {
    let mut r = books("large");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gels-desk-large");
    let write = |name: &str| {
        let filters: Vec<_> = (1..=GELS_SHOWN + 50)
            .map(|i| json!({"number": i.to_string(), "name": name, "source": "made up"}))
            .collect();
        let book = json!({"revision": 1, "name": "Aa", "filters": filters});
        std::fs::write(dir.join("colour/books/large.json"), book.to_string()).unwrap();
    };
    write("made up");
    r.reread_colours();
    let gels = told(&r);
    assert_eq!(numbers(&gels).len(), GELS_SHOWN);
    assert_eq!(gels["found"], GELS_SHOWN + 50);
    // The others are found by search, and can be chosen.
    say(&mut r, "gels find 25");
    assert!(numbers(&told(&r)).contains(&"250"));
    say(&mut r, "gels find");
    say(&mut r, "gels choose 250");
    assert_eq!(told(&r)["chosen"]["number"], "250");

    write("other");
    assert_eq!(told(&r)["filters"][0]["name"], "made up");
    r.reread_colours();
    assert_eq!(told(&r)["filters"][0]["name"], "other");
}
