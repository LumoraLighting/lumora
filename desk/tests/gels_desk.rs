//! `gel BOOK NUMBER` and `gel blend PERCENT` on a desk, down to what is sent.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lumora_desk::apps::{needs, order as app, Apps, Right, Want};
use lumora_desk::gels::Book;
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

/// Made up: more emitters than a colour needs, so that the fader matters.
fn many() -> String {
    let names = ["red", "green", "blue", "amber", "white", "lime"];
    let attributes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name": name, "coarse": i + 1, "default": 0}))
        .collect();
    json!({
        "manufacturer": "Test", "model": "Many", "mode": "m", "channels": 6,
        "attributes": attributes,
    })
    .to_string()
}

/// Made up spectra for it, only for this test.
fn many_data() -> String {
    let emitters = [
        ("red", 630.0, 15.0),
        ("green", 525.0, 25.0),
        ("blue", 460.0, 15.0),
        ("amber", 595.0, 15.0),
        ("white", 560.0, 90.0),
        ("lime", 565.0, 40.0),
    ]
    .map(|(attribute, at, width): (&str, f64, f64)| Emitter {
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
    });
    let data = LampData::new("Test".into(), "Many".into(), "m".into(), emitters.into());
    data.unwrap().write()
}

/// Made up: a lamp with flags, a wheel and `cto`.
fn cmy() -> String {
    let names = [
        "dimmer",
        "cyan",
        "magenta",
        "yellow",
        "colour_wheel_1",
        "cto",
    ];
    let attributes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name": name, "coarse": i + 1, "default": 0}))
        .collect();
    json!({
        "manufacturer": "Test", "model": "Flags", "mode": "m", "channels": 6,
        "attributes": attributes,
    })
    .to_string()
}

/// Made up: flags and three emitters.
fn both() -> String {
    let names = ["cyan", "magenta", "yellow", "red", "green", "blue"];
    let attributes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name": name, "coarse": i + 1, "default": 0}))
        .collect();
    json!({
        "manufacturer": "Test", "model": "Both", "mode": "m", "channels": 6,
        "attributes": attributes,
    })
    .to_string()
}

/// A folder with the example book and the data above.
/// Made up: red that jumps, stored as cyan the other way round.
fn snapping() -> String {
    json!({
        "manufacturer": "Test", "model": "Snap", "mode": "m", "channels": 1,
        "inverted": ["cyan"],
        "attributes": [{"name": "cyan", "coarse": 1, "default": 0, "transition": "snap"}],
    })
    .to_string()
}

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("colour/books")).unwrap();
    std::fs::create_dir_all(dir.join("colour/lamps")).unwrap();
    let book = include_str!("../../gels/examples.json");
    std::fs::write(dir.join("colour/books/examples.json"), book).unwrap();
    std::fs::write(dir.join("colour/lamps/rgbw.json"), measured()).unwrap();
    std::fs::write(dir.join("colour/lamps/parts.json"), parts_data()).unwrap();
    std::fs::write(dir.join("colour/lamps/many.json"), many_data()).unwrap();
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
        ("many", many()),
        ("snap", snapping()),
        ("cmy", cmy()),
        ("both", both()),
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
        reply.ends_with(
            " (estimate). 4 selected, 2 estimated, 1 skipped. 1 guessed from flags, score N/A"
        ),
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
    // The dimmer, and all of the lamp with inks but its flags.
    assert_eq!(after[20], before[20]);
    let moved: Vec<usize> = (100..200).filter(|&i| after[i] != before[i]).collect();
    assert_eq!(moved, [114, 115], "magenta and yellow");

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
    say(&mut r, "f 3");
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
    work(&mut r, &["gel blend 80"]).unwrap();
    // Their limits change between gel and blend.
    say(&mut r, "f 2");
    say(&mut r, "gel Examples EX1");
    let before = dmx(&mut r);
    let lines = ["f 2", "gel blend 80"];
    assert!(work(&mut r, &lines).is_err());
    assert_eq!(dmx(&mut r), before);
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

#[test]
fn blend_moves_the_applied_filter() {
    let mut r = desk("blend");
    say(&mut r, "patch 8 many 1.301");
    say(&mut r, "f 8");
    assert!(fail(&mut r, "gel blend 30").contains("use gel"));
    let applied = say(&mut r, "gel Examples EX2");
    let hybrid = dmx(&mut r);
    say(&mut r, "gel blend 0");
    let brightest = dmx(&mut r);
    say(&mut r, "gel blend 100");
    let like = dmx(&mut r);
    assert_ne!(brightest, like);
    assert_eq!(say(&mut r, "gel blend 50"), applied);
    assert_eq!(dmx(&mut r), hybrid);
    for line in [
        "gel blend 101",
        "gel blend -1",
        "gel blend nan",
        "gel blend x",
    ] {
        assert!(fail(&mut r, line).contains("from 0 to 100"), "{line}");
    }
    assert!(fail(&mut r, "gel blend").contains("wrong use of gel"));
    assert_eq!(dmx(&mut r), hybrid);
}

#[test]
fn blend_is_refused_when_it_is_not_what_gel_was_used_on() {
    let mut r = desk("blend-stale");
    say(&mut r, "patch 8 many 1.301");
    let refused = |r: &mut Runner, between: &[&str]| {
        say(r, "f 8");
        say(r, "gel Examples EX2");
        say(r, "gel blend 30");
        for line in between {
            say(r, line);
        }
        let before = dmx(r);
        let error = fail(r, "gel blend 80");
        assert!(error.contains("gel"), "{between:?}: {error}");
        assert_eq!(dmx(r), before, "{between:?}");
    };
    // A new selection, also of the same lamp.
    refused(&mut r, &["f 8"]);
    refused(&mut r, &["f 4"]);
    refused(&mut r, &["f none"]);
    refused(&mut r, &["undo"]);
    refused(&mut r, &["undo", "redo"]);
    refused(&mut r, &["clear"]);
    refused(&mut r, &["clear", "undo"]);
    refused(&mut r, &["red 10"]);
    refused(&mut r, &["patch 8 many 1.321"]);
    // Also one of a unit that is not selected.
    refused(&mut r, &["patch 3 dim 1.341"]);
    // What leaves the selection and the values does not stop it.
    say(&mut r, "f 8");
    say(&mut r, "gel Examples EX2");
    say(&mut r, "f 1");
    say(&mut r, "f 8");
    assert!(fail(&mut r, "gel blend 80").contains("use gel"));
    say(&mut r, "gel Examples EX2");
    say(&mut r, "gel check Examples EX3");
    say(&mut r, "gel blend 80");
}

#[test]
fn a_drag_is_one_undo_step() {
    let mut r = desk("blend-drag");
    say(&mut r, "patch 8 many 1.301");
    say(&mut r, "patch 9 many 1.311");
    say(&mut r, "f 8");
    let start = dmx(&mut r);
    say(&mut r, "gel Examples EX2");
    let applied = dmx(&mut r);
    let lines = |line: &str| [line.to_string()];
    let drag = |r: &mut Runner, line: &str| {
        r.work_as("Ann", "127.0.0.1", Right::Change, Some(7), &lines(line))
    };
    let own = |r: &mut Runner, line: &str| {
        r.work_as("Ann", "127.0.0.1", Right::Change, None, &lines(line))
    };
    // Another user has nothing applied, also with the same lamp.
    own(&mut r, "f 8").unwrap();
    let error = drag(&mut r, "gel blend 10").unwrap_err();
    assert!(error.contains("use gel"), "{error}");
    // Theirs is kept from one call to the next, on a lamp of their own.
    own(&mut r, "f 9").unwrap();
    own(&mut r, "gel Examples EX2").unwrap();
    let theirs = dmx(&mut r);
    for line in ["gel blend 0", "gel blend 80", "gel blend 100"] {
        drag(&mut r, line).unwrap();
    }
    assert_ne!(dmx(&mut r), theirs);
    own(&mut r, "undo").unwrap();
    assert_eq!(dmx(&mut r), theirs);
    // A new selection in the middle of a drag.
    own(&mut r, "gel Examples EX2").unwrap();
    drag(&mut r, "gel blend 70").unwrap();
    own(&mut r, "f 9").unwrap();
    let before = dmx(&mut r);
    assert!(drag(&mut r, "gel blend 90").is_err());
    assert_eq!(dmx(&mut r), before);
    // And the one at the computer still has their own.
    own(&mut r, "clear").unwrap();
    assert_eq!(dmx(&mut r), applied);
    say(&mut r, "gel blend 90");
    assert_ne!(dmx(&mut r), applied);
    say(&mut r, "undo");
    assert_eq!(dmx(&mut r), applied);
    say(&mut r, "undo");
    assert_ne!(dmx(&mut r), applied);
    assert_eq!(dmx(&mut r)[300..306], start[300..306]);
}

#[test]
fn blend_is_forgotten_with_another_show() {
    let mut r = desk("blend-show");
    let lines = |line: &str| [line.to_string()];
    let may = |_: &str| Ok(());
    let mut place = None;
    let both = ["f 2".to_string(), "gel Examples EX1".to_string()];
    r.work_for("app", &mut place, 1 << 62, &both, may);
    let done = r.work_for("app", &mut place, 1 << 62, &lines("gel blend 20"), may);
    assert!(done["error"].is_null(), "{done}");
    // As when another show is opened, while the program keeps its place.
    let mut other = desk("blend-show-2");
    let done = other.work_for("app", &mut place, 1 << 62, &lines("gel blend 20"), may);
    assert!(
        done["error"].as_str().unwrap().contains("use gel"),
        "{done}"
    );
}

/// A desk with a lamp of many emitters as unit 8, on which the fader matters.
fn desk_with_many(name: &str) -> Runner {
    let mut r = desk(name);
    say(&mut r, "patch 8 many 1.301");
    say(&mut r, "f 8");
    r
}

/// Run a macro of `steps`, which wait once, do `meanwhile`, and let it go on.
/// What went wrong then.
fn waiting_macro(r: &mut Runner, steps: &[&str], meanwhile: &[&str]) -> Vec<String> {
    // Its first step, which selects nothing.
    for line in ["record", "tempo 60", "macro Fade"] {
        say(r, line);
    }
    for step in steps {
        say(r, &format!("add 1 {step}"));
    }
    let start = Instant::now();
    say(r, "run 1");
    for line in meanwhile {
        say(r, line);
    }
    r.go_on(start + Duration::from_secs(2), 0)
}

#[test]
fn a_macro_that_waited_moves_only_its_own_filter() {
    // Its own, also while the user selects something else.
    let mut r = desk_with_many("blend-macro");
    let steps = ["gel Examples EX2", "wait 1", "gel blend 100"];
    assert_eq!(waiting_macro(&mut r, &steps, &["f 2"]), [""; 0]);
    let done = dmx(&mut r);
    say(&mut r, "f 8");
    say(&mut r, "gel Examples EX2");
    say(&mut r, "gel blend 100");
    assert_eq!(dmx(&mut r), done);

    // A later gel there is not overwritten.
    for (name, later) in [("same", "gel Examples EX2"), ("other", "gel Examples EX4")] {
        let mut r = desk_with_many(&format!("blend-macro-{name}"));
        let wrong = waiting_macro(&mut r, &steps, &[later]);
        assert!(wrong[0].contains("applied itself"), "{wrong:?}");
        let mut alone = desk_with_many(&format!("blend-macro-{name}-alone"));
        say(&mut alone, later);
        assert_eq!(dmx(&mut r), dmx(&mut alone));
        say(&mut r, "gel blend 0");
    }

    // Nor does it move one that was there before it.
    let mut r = desk_with_many("blend-macro-before");
    say(&mut r, "gel Examples EX2");
    let before = dmx(&mut r);
    let wrong = waiting_macro(&mut r, &["wait 1", "gel blend 100"], &[]);
    assert!(wrong[0].contains("applied itself"), "{wrong:?}");
    assert_eq!(dmx(&mut r), before);
}

#[test]
fn blend_does_not_go_over_a_cue() {
    let mut r = desk_with_many("blend-cue");
    for line in ["red 40", "store 1", "clear", "gel Examples EX2", "g"] {
        say(&mut r, line);
    }
    let cue = dmx(&mut r);
    let error = fail(&mut r, "gel blend 100");
    assert!(error.contains("a cue has taken"), "{error}");
    assert_eq!(dmx(&mut r), cue);
    say(&mut r, "gel Examples EX2");
    say(&mut r, "gel blend 100");

    // A cue of other lamps takes nothing.
    let mut r = desk_with_many("blend-cue-other");
    for line in ["f 2", "dimmer 40", "store 1", "clear", "f 8"] {
        say(&mut r, line);
    }
    for line in ["gel Examples EX2", "g", "gel blend 100"] {
        say(&mut r, line);
    }
}

#[test]
fn a_recorded_drag_is_one_step() {
    let mut r = desk_with_many("blend-record");
    say(&mut r, "record");
    say(&mut r, "gel Examples EX2");
    for percent in [10, 40, 70] {
        r.command_in(Some(7), &format!("gel blend {percent}"), 0)
            .unwrap();
    }
    say(&mut r, "macro Fade");
    let listed = say(&mut r, "macros");
    assert!(listed.contains("gel blend 70"), "{listed}");
    assert!(!listed.contains("gel blend 10"), "{listed}");
    assert!(!listed.contains("gel blend 40"), "{listed}");
}

#[test]
fn a_book_can_be_named_blend() {
    let mut r = desk_with_many("blend-book");
    let home = folder("blend-book-named");
    let book = include_str!("../../gels/examples.json");
    let named = book.replacen("\"Examples\"", "\"blend\"", 1);
    assert_ne!(named, book);
    std::fs::write(home.join("colour/books/blend.json"), named).unwrap();
    assert!(r.follow_colours(Some(&home.join("show.json"))).is_empty());
    assert!(say(&mut r, "gel check blend EX2").contains("from blend"));
    assert!(say(&mut r, "gel blend EX2").contains("from blend"));
    let hybrid = dmx(&mut r);
    say(&mut r, "gel blend 100");
    assert_ne!(dmx(&mut r), hybrid);
}

#[test]
fn the_gels_part_leaves_the_applied_filter_to_blend() {
    let mut r = desk_with_many("blend-and-part");
    say(&mut r, "gel Examples EX2");
    let applied = dmx(&mut r);
    say(&mut r, "gels choose EX1");
    say(&mut r, "gels sort hue");
    assert_eq!(dmx(&mut r), applied);
    say(&mut r, "gel blend 100");
    assert_ne!(dmx(&mut r), applied);
}

/// What the page gets for the chosen filter, and where its fader is.
fn match_and_fader(r: &Runner) -> (serde_json::Value, serde_json::Value) {
    let gels = told(r);
    (gels["match"].clone(), gels["fader"].clone())
}

/// The lowest score that the reply of `gel` says.
fn scored(reply: &str) -> u64 {
    let after = reply.split("lowest score ").nth(1).unwrap();
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap()
}

#[test]
fn the_page_is_told_what_the_chosen_filter_does() {
    let mut r = desk_with_many("part-match");
    say(&mut r, "f 1 thru 3 6");
    say(&mut r, "dimmer 70");
    let before = (dmx(&mut r), r.show());

    assert_eq!(match_and_fader(&r), (json!(null), json!(null)));
    say(&mut r, "gels choose EX1");
    let (found, fader) = match_and_fader(&r);
    assert_eq!(fader, json!(null));
    let check = say(&mut r, "gel check Examples EX1");
    assert_eq!(found["score"], scored(&check));
    assert_eq!(found["estimate"], true);
    let counts = (&found["selected"], &found["estimated"], &found["skipped"]);
    assert_eq!(counts, (&json!(4), &json!(2), &json!(1)));
    assert_eq!(found["gain"], json!(["head"]));
    assert!(found["reached"].is_boolean(), "{found}");
    assert_eq!(found["apply"], "gel Examples EX1");
    assert_eq!(found["why"], json!(null));
    // Looking changes nothing.
    assert_eq!((dmx(&mut r), r.show()), before);
    assert!(fail(&mut r, "gel blend 30").contains("use gel"));

    say(&mut r, found["apply"].as_str().unwrap());
    assert_eq!(match_and_fader(&r), (found.clone(), json!(50.0)));
    say(&mut r, "gel blend 80");
    assert_eq!(match_and_fader(&r), (found.clone(), json!(80.0)));
    // The fader is only for the filter that was applied.
    say(&mut r, "gels choose EX2");
    assert_eq!(match_and_fader(&r).1, json!(null));
    say(&mut r, "gels choose EX1");
    assert_eq!(match_and_fader(&r).1, json!(80.0));

    // A new selection, also of the same units.
    say(&mut r, "f 1 thru 3 6");
    assert_eq!(match_and_fader(&r), (found.clone(), json!(null)));
    say(&mut r, "f 2");
    let (other, fader) = match_and_fader(&r);
    assert_eq!(fader, json!(null));
    let counts = (&other["selected"], &other["estimated"], &other["skipped"]);
    assert_eq!(counts, (&json!(1), &json!(0), &json!(0)));
    assert_eq!(
        (&other["estimate"], &other["gain"]),
        (&json!(false), &json!([]))
    );

    // None can be judged.
    say(&mut r, "f 3");
    let none = match_and_fader(&r).0;
    assert_eq!(
        (&none["score"], &none["apply"]),
        (&json!(null), &json!(null))
    );
    assert_eq!(
        (&none["selected"], &none["skipped"]),
        (&json!(1), &json!(1))
    );
    assert!(none["why"].as_str().unwrap().contains("can mix colours"));
    say(&mut r, "f none");
    let none = match_and_fader(&r).0;
    assert_eq!(
        (&none["score"], &none["selected"]),
        (&json!(null), &json!(0))
    );
    assert_eq!(none["why"], "select units first");
    say(&mut r, "f 2");
    say(&mut r, "gels choose EX5");
    let none = match_and_fader(&r).0;
    assert_eq!(none["score"], json!(null));
    assert!(none["why"].as_str().unwrap().contains("no curve"));

    // The patch and the library count too.
    say(&mut r, "gels choose EX1");
    assert_eq!(match_and_fader(&r).0["estimated"], 0);
    say(&mut r, "unpatch 2");
    say(&mut r, "patch 2 rgb 1.11");
    say(&mut r, "f 2");
    assert_eq!(match_and_fader(&r).0["gain"], json!(["rgb"]));
}

#[test]
fn each_sees_the_match_of_their_own_selection() {
    let mut r = desk("part-own");
    say(&mut r, "f 2 4");
    say(&mut r, "gels choose EX1");
    let lines = ["gels choose EX1".to_string()];
    r.work_as("Kim", "127.0.0.1", Right::Look, None, &lines)
        .unwrap();
    let theirs = r.as_user("Kim", "127.0.0.1", false, |r| match_and_fader(r));
    let (theirs, fader) = theirs.unwrap();
    assert_eq!(
        (&theirs["selected"], &theirs["score"]),
        (&json!(0), &json!(null))
    );
    assert_eq!(fader, json!(null));
    assert_eq!(match_and_fader(&r).0["selected"], 2);
}

#[test]
fn apply_never_says_another_command() {
    let mut r = desk_with_many("part-names");
    let home = folder("part-names-books");
    let book = include_str!("../../gels/examples.json");
    for (file, name) in [("check", "check these"), ("blend", "blend")] {
        let named = book.replacen("\"Examples\"", &format!("\"{name}\""), 1);
        std::fs::write(home.join(format!("colour/books/{file}.json")), named).unwrap();
    }
    let spaced = book
        .replacen("\"Examples\"", "\"Spaced\"", 1)
        .replacen("\"EX1\"", "\"EX 1\"", 1);
    std::fs::write(home.join("colour/books/spaced.json"), spaced).unwrap();
    assert!(r.follow_colours(Some(&home.join("show.json"))).is_empty());
    say(&mut r, "f 8");

    for (name, line) in [
        ("check these", "gel Check these EX2"),
        ("blend", "gel blend EX2"),
    ] {
        say(&mut r, &format!("gels book {name}"));
        say(&mut r, "gels choose EX2");
        assert_eq!(match_and_fader(&r).0["apply"], line);
        assert!(say(&mut r, line).contains(&format!("from {name}")));
        assert_eq!(match_and_fader(&r).1, json!(50.0), "{name}");
    }
    say(&mut r, "gels book Spaced");
    say(&mut r, "gels choose EX 1");
    let found = match_and_fader(&r).0;
    assert_eq!(found["apply"], json!(null));
    assert!(found["why"].as_str().unwrap().contains("space"), "{found}");

    // `gel blend 40` would be a filter here, so the fader stays off.
    let numbered = book
        .replacen("\"Examples\"", "\"blend\"", 1)
        .replacen("\"EX3\"", "\"40\"", 1);
    std::fs::write(home.join("colour/books/blend.json"), numbered).unwrap();
    r.reread_colours();
    say(&mut r, "gels book Spaced");
    say(&mut r, "gels choose EX2");
    say(&mut r, "gel Spaced EX2");
    assert_eq!(match_and_fader(&r).1, json!(null));
    assert!(told(&r)["fader_why"].as_str().unwrap().contains("blend"));
}

#[test]
fn a_filter_that_was_read_anew_is_not_blended() {
    let book = include_str!("../../gels/examples.json");
    let renamed = book.replacen("\"Example green\"", "\"Other green\"", 1);
    let mut recurved: serde_json::Value = serde_json::from_str(book).unwrap();
    recurved["filters"][1]["curve"] = json!([[380, 0.5], [780, 0.5]]);
    for (name, changed) in [("name", renamed), ("curve", recurved.to_string())] {
        let name = format!("reread-{name}");
        let mut r = desk_with_many(&name);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}"));
        say(&mut r, "gels choose EX2");
        say(&mut r, "gel Examples EX2");
        r.reread_colours();
        assert_eq!(match_and_fader(&r).1, json!(50.0), "{name}");
        std::fs::write(dir.join("colour/books/examples.json"), changed).unwrap();
        r.reread_colours();
        let before = dmx(&mut r);
        assert_eq!(match_and_fader(&r).1, json!(null), "{name}");
        assert!(fail(&mut r, "gel blend 80").contains("changed in the library"));
        assert_eq!(dmx(&mut r), before);
        say(&mut r, "gel Examples EX2");
        assert_eq!(match_and_fader(&r).1, json!(50.0), "{name}");
    }
}

#[test]
fn a_book_name_with_space_before_it_is_applied_not_checked() {
    let mut r = desk_with_many("part-spaces");
    let home = folder("part-spaces-books");
    let book = include_str!("../../gels/examples.json");
    for (file, name) in [("check", " check Examples "), ("plain", " Plain")] {
        let named = book.replacen("\"Examples\"", &format!("\"{name}\""), 1);
        std::fs::write(home.join(format!("colour/books/{file}.json")), named).unwrap();
    }
    assert!(r.follow_colours(Some(&home.join("show.json"))).is_empty());
    say(&mut r, "f 8");
    for (name, line) in [
        (" check Examples ", "gel Check Examples EX2"),
        (" Plain", "gel Plain EX2"),
    ] {
        say(&mut r, &format!("gels book {name}"));
        say(&mut r, "gels choose EX2");
        assert_eq!(told(&r)["chosen"]["book"], name);
        assert_eq!(match_and_fader(&r).0["apply"], line);
        assert!(say(&mut r, line).contains(&format!("from {name}")));
        assert_eq!(match_and_fader(&r).1, json!(50.0), "{name}");
    }
}

/// What the Raw part shows of an attribute: its row, and its value as the page
/// has it from `attributes`, in percent.
fn raw_row(r: &Runner, name: &str) -> Option<(serde_json::Value, f64, bool, bool)> {
    let view = r.view(0).unwrap();
    let find = |list: &str| {
        let all = view[list].as_array().unwrap().iter();
        all.into_iter().find(|a| a["name"] == name).cloned()
    };
    let row = find("raw")?;
    let a = find("attributes").unwrap();
    let percent = a["value"].as_f64().unwrap() / 655.35;
    let flag = |f: &str| a[f].as_bool().unwrap();
    let value = (percent * 10.0).round() / 10.0;
    Some((row, value, flag("programmer"), flag("mixed")))
}

#[test]
fn raw_shows_each_value_and_changes_nothing() {
    let mut r = desk("raw-values");
    assert_eq!(r.view(0).unwrap()["raw"], json!([]));
    say(&mut r, "f 2");
    let value = |r: &Runner, name: &str| {
        let (_, value, programmer, _) = raw_row(r, name).unwrap();
        (value, programmer)
    };

    // From the default.
    assert_eq!(value(&r, "cyan"), (0.0, false));
    assert_eq!(value(&r, "white"), (0.0, false));

    // From the programmer.
    say(&mut r, "cyan 30");
    say(&mut r, "white 40");
    assert_eq!(value(&r, "cyan"), (30.0, true));
    assert_eq!(value(&r, "white"), (40.0, true));

    // From playback.
    for line in ["store 1", "clear", "g", "f 2"] {
        say(&mut r, line);
    }
    assert_eq!(value(&r, "cyan"), (30.0, false));
    assert_eq!(value(&r, "white"), (40.0, false));
    assert_eq!(value(&r, "magenta"), (0.0, false));

    // Opening it, which is to look, changes nothing.
    let before = (dmx(&mut r), r.show(), r.view(0).unwrap());
    let rows = before.2["raw"].as_array().unwrap();
    let names: Vec<_> = rows.iter().map(|a| a["name"].clone()).collect();
    assert_eq!(names, ["cyan", "magenta", "yellow", "white"]);
    assert_eq!((dmx(&mut r), r.show(), r.view(0).unwrap()), before);
}

#[test]
fn raw_tells_light_from_ink_and_who_lacks_what() {
    let mut r = desk("raw-ways");
    let row = |r: &Runner, name: &str| raw_row(r, name).unwrap().0;
    let told = |name, way, light, have, of| json!({"name": name, "way": way, "light": light, "have": have, "of": of});

    // An RGB lamp stores red as cyan the other way round: what the page sends
    // for 100% red light is cyan 0, and the channel is then full.
    say(&mut r, "f 2");
    assert_eq!(row(&r, "cyan"), told("cyan", "light", "red", 1, 1));
    assert_eq!(row(&r, "white"), told("white", "level", "white", 1, 1));
    assert!(raw_row(&r, "dimmer").is_none());
    say(&mut r, "dimmer 100");
    say(&mut r, "cyan 0");
    assert_eq!(dmx(&mut r)[10], 255);
    say(&mut r, "cyan 100");
    assert_eq!(dmx(&mut r)[10], 0);

    say(&mut r, "f 6");
    assert_eq!(row(&r, "cyan"), told("cyan", "ink", "cyan", 1, 1));
    assert_eq!(row(&r, "cto")["light"], json!(null));

    // A dimmer lacks them all, and the inks lack white.
    say(&mut r, "f 2 3 6");
    assert_eq!(row(&r, "cyan"), told("cyan", "both", "cyan", 2, 3));
    assert_eq!(row(&r, "white"), told("white", "level", "white", 1, 3));
    say(&mut r, "f 3");
    assert_eq!(r.view(0).unwrap()["raw"], json!([]));

    // Cells are one row, which is mixed where they differ.
    say(&mut r, "f 5");
    say(&mut r, "cyan 0");
    assert_eq!(row(&r, "cyan"), told("cyan", "light", "red", 1, 1));
    assert!(!raw_row(&r, "cyan").unwrap().3);
    say(&mut r, "f 5.1");
    say(&mut r, "cyan 50");
    say(&mut r, "f 5");
    assert!(raw_row(&r, "cyan").unwrap().3);

    // Another patch under the same selection.
    say(&mut r, "f 2");
    assert_eq!(row(&r, "cyan")["way"], "light");
    say(&mut r, "unpatch 2");
    say(&mut r, "patch 2 inks 1.301");
    say(&mut r, "f 2");
    assert_eq!(row(&r, "cyan")["way"], "ink");
}

#[test]
fn each_sees_the_raw_values_of_their_own_selection() {
    let mut r = desk("raw-own");
    say(&mut r, "f 2");
    let theirs = r.as_user("Kim", "127.0.0.1", false, |r| r.view(0).unwrap());
    assert_eq!(theirs.unwrap()["raw"], json!([]));
    assert_eq!(r.view(0).unwrap()["raw"].as_array().unwrap().len(), 4);
}

#[test]
fn raw_tells_that_a_snapping_colour_is_light() {
    let mut r = desk("raw-snap");
    say(&mut r, "patch 8 snap 1.401");
    say(&mut r, "f 8");
    let view = r.view(0).unwrap();
    assert_eq!(view["raw"][0]["way"], "light");
    let all = view["attributes"].as_array().unwrap();
    let cyan = all.iter().find(|a| a["name"] == "cyan").unwrap();
    assert_eq!(cyan["snap"], true);
    // What the page sends for DMX 200 of red light.
    say(&mut r, "cyan dmx 55");
    assert_eq!(dmx(&mut r)[400], 200);
}

/// Another run of the desk on the same folder, as after a restart.
fn again(name: &str) -> Runner {
    let kept = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}/colour"));
    let books: Vec<_> = std::fs::read_dir(kept.join("books"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| (p.file_name().unwrap().to_owned(), std::fs::read(p).unwrap()))
        .collect();
    // The desk starts from an empty folder, so the books are put back.
    let mut r = desk(name);
    for (file, bytes) in books {
        std::fs::write(kept.join("books").join(file), bytes).unwrap();
    }
    r.reread_colours();
    r
}

fn books_of(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}/colour/books"))
}

#[test]
fn a_saved_colour_comes_back_and_other_types_keep_theirs() {
    let mut r = desk("save");
    for line in ["f 2", "cyan 10", "magenta 20", "yellow 30", "white 40"] {
        say(&mut r, line);
    }
    let reply = say(&mut r, "gel save My colours 1 Warm straw");
    assert!(
        reply.starts_with("saved 1 in My colours: 1 type, lamps: 1"),
        "{reply}"
    );
    assert!(reply.contains("set by hand"), "{reply}");
    let file = books_of("save").join("own-my-colours.json");
    assert!(file.is_file(), "{reply}");
    // Another type is added, and the first stays. Its inks are inverted.
    for line in ["f 1", "cyan 70", "magenta 5", "yellow 15", "yellow_led 25"] {
        say(&mut r, line);
    }
    say(&mut r, "gel save my COLOURS 1");
    for line in ["f 5", "cyan 60", "magenta 0", "yellow 0"] {
        say(&mut r, line);
    }
    say(&mut r, "f 5.2");
    say(&mut r, "yellow 90");
    say(&mut r, "f 5");
    say(&mut r, "gel save My colours 1");
    say(&mut r, "f 1 2 5");
    say(&mut r, "dimmer 100");
    let want = dmx(&mut r);

    let mut r = again("save");
    say(&mut r, "f 1 2 5");
    say(&mut r, "dimmer 100");
    let reply = say(&mut r, "gel my colours 1");
    assert!(
        reply.contains("Warm straw from My colours: no score"),
        "{reply}"
    );
    assert!(reply.ends_with("3 with the saved mix"), "{reply}");
    assert_eq!(dmx(&mut r), want);

    // No curve: a type without a saved mix is skipped.
    say(&mut r, "f 2 4");
    let reply = say(&mut r, "gel My colours 1");
    assert!(reply.contains("1 skipped"), "{reply}");
    assert!(reply.ends_with("only saved types can be set"), "{reply}");
    say(&mut r, "f 4");
    assert!(fail(&mut r, "gel check My colours 1").contains("has no curve"));
    // And there is no calculated mix to move to.
    say(&mut r, "f 2");
    say(&mut r, "gel My colours 1");
    assert!(fail(&mut r, "gel blend 80").contains("has no curve"));
    let examples = std::fs::read_to_string(books_of("save").join("examples.json")).unwrap();
    assert_eq!(examples, include_str!("../../gels/examples.json"));
}

#[test]
fn moving_the_fader_goes_back_to_the_calculated_mix() {
    let mut r = desk("fader");
    // A book of your own with a curve.
    let own = include_str!("../../gels/examples.json");
    let mut book: serde_json::Value = serde_json::from_str(own).unwrap();
    book["name"] = json!("Mine");
    book["own"] = json!(true);
    let number = "9";
    book["filters"][0]["number"] = json!(number);
    std::fs::write(books_of("fader").join("by-hand.json"), book.to_string()).unwrap();
    r.reread_colours();
    for line in ["f 2", "gel Mine 9", "gel blend 70", "cyan 11", "magenta 22"] {
        say(&mut r, line);
    }
    let reply = say(&mut r, "gel save Mine 9");
    assert!(reply.contains("fader at 70"), "{reply}");
    // The file that the book was in, and no new one.
    assert!(!books_of("fader").join("own-mine.json").exists());
    say(&mut r, "dimmer 100");
    let want = dmx(&mut r);
    say(&mut r, "f 2");
    let reply = say(&mut r, "gel Mine 9");
    assert!(reply.ends_with("1 with the saved mix"), "{reply}");
    assert_eq!(dmx(&mut r), want);
    let reply = say(&mut r, "gel blend 20");
    assert!(reply.contains("with the calculated mix"), "{reply}");
    assert!(reply.contains("lowest score"), "{reply}");
    assert_ne!(dmx(&mut r), want);
    say(&mut r, "gel blend 70");
    assert_eq!(dmx(&mut r), want);
}

#[test]
fn what_cannot_be_saved_is_refused() {
    let mut r = desk("refused");
    let books = books_of("refused");
    assert!(fail(&mut r, "gel save Mine 1").contains("select units first"));
    say(&mut r, "f 3");
    assert!(fail(&mut r, "gel save Mine 1").contains("colour channels"));
    say(&mut r, "f 2");
    for (line, why) in [
        ("gel save Examples 1", "not one of your own"),
        ("gel save Mine one", "starts with a digit"),
        ("gel save 1 2", "starts with a digit"),
        ("gel save Mine 123456789012345678901", "longer than"),
        ("key F5 gel save Mine 1", "cannot"),
        ("add 1 gel save Mine 1", "cannot"),
    ] {
        let result = r.command(line, 0);
        let error = result.expect_err(line);
        assert!(error.contains(why) || why == "cannot", "{line}: {error}");
    }
    // Two lamps of one type that differ.
    for line in ["patch 8 rgbw 1.301", "f 2", "cyan 10", "f 8", "cyan 20"] {
        say(&mut r, line);
    }
    say(&mut r, "f 2 8");
    let error = fail(&mut r, "gel save Mine 1");
    assert!(error.contains("different values of cyan"), "{error}");
    assert_eq!(std::fs::read_dir(&books).unwrap().count(), 1);

    // Not for a user on the network or another program.
    say(&mut r, "f 2");
    let lines = ["f 2".to_string(), "gel save Mine 1".to_string()];
    assert!(r
        .work_as("Kim", "127.0.0.1", Right::Change, None, &lines)
        .is_err());
    assert!(needs("gel save Mine 1").is_err());
    // Nor for a plugin, an input or a macro.
    for from in ["plugin mine", "input cc:1:1"] {
        r.set_from(from);
        assert!(fail(&mut r, "gel save Mine 1").contains("only the person"));
    }
    r.set_from("page");
    assert!(r.command("add 1 gel save Mine 1", 0).is_err());
    // Saved mixes are only read in a book of your own.
    let mix = json!({"manufacturer": "a", "model": "b", "mode": "c", "fader": 50,
        "levels": {"red": 1}});
    let filter = json!({"number": "1", "name": "n", "source": "s", "saved": [mix]});
    let book = json!({"revision": 1, "name": "Theirs", "filters": [filter]});
    let error = Book::read(book.to_string().as_bytes()).unwrap_err();
    assert!(error.contains("your own"), "{error}");
    assert_eq!(needs("gel Mine 1"), Ok(Right::Change));
    assert_eq!(std::fs::read_dir(&books).unwrap().count(), 1);

    // A name cannot lead elsewhere, and no file that is there is taken.
    let there = books.join("own-etc-x.json");
    std::fs::write(&there, "not a book").unwrap();
    assert!(fail(&mut r, "gel save ../../etc/x 1").contains("cannot be read"));
    let other = json!({"revision": 1, "name": "Other", "filters": [
        {"number": "1", "name": "n", "source": "made up for a test"}]})
    .to_string();
    std::fs::write(&there, &other).unwrap();
    say(&mut r, "gel save ../../etc/x 1");
    assert_eq!(std::fs::read_to_string(&there).unwrap(), other);
    assert!(books.join("own-etc-x-2.json").is_file());
}

#[cfg(unix)]
#[test]
fn a_book_is_not_written_through_a_link() {
    let mut r = desk("link");
    say(&mut r, "f 2");
    let books = books_of("link");
    let aside = books.parent().unwrap().join("aside");
    std::fs::rename(&books, &aside).unwrap();
    std::os::unix::fs::symlink(&aside, &books).unwrap();
    assert!(fail(&mut r, "gel save Mine 1").contains("is a link"));
    assert_eq!(std::fs::read_dir(&aside).unwrap().count(), 1);
}

#[test]
fn saving_some_cells_keeps_the_others() {
    let mut r = desk("merge");
    for line in ["f 5", "cyan 60", "magenta 0", "yellow 0", "gel save Mine 1"] {
        say(&mut r, line);
    }
    for line in ["f 5.2", "yellow 90"] {
        say(&mut r, line);
    }
    let reply = say(&mut r, "gel save Mine 1");
    assert!(!reply.contains("are kept"), "{reply}");
    say(&mut r, "f 5");
    say(&mut r, "dimmer 100");
    let want = dmx(&mut r);
    for line in ["cyan 0", "yellow 0", "gel Mine 1"] {
        say(&mut r, line);
    }
    assert_eq!(dmx(&mut r), want);

    // At another position, which the kept cells then go with.
    for line in ["f 5.2", "gel Examples EX1", "gel blend 80"] {
        say(&mut r, line);
    }
    let reply = say(&mut r, "gel save Mine 1");
    let said = "saved before at fader 50 are kept and now go with fader 80";
    assert!(reply.contains(said), "{reply}");
}

#[test]
fn blend_says_what_a_filter_without_a_curve_leaves() {
    let mut r = desk("left");
    for line in ["f 2", "cyan 10", "gel save Mine 1"] {
        say(&mut r, line);
    }
    // Another type, saved with the fader elsewhere.
    for line in [
        "f 5",
        "gel Examples EX1",
        "gel blend 80",
        "gel save Mine 1",
        "f 2 5",
        "gel Mine 1",
    ] {
        say(&mut r, line);
    }
    say(&mut r, "dimmer 100");
    let before = dmx(&mut r);
    let reply = say(&mut r, "gel blend 80");
    assert!(reply.contains("1 left as they are"), "{reply}");
    assert!(!reply.contains("with the calculated mix"), "{reply}");
    assert!(!reply.contains("only saved types"), "{reply}");
    assert_eq!(dmx(&mut r), before);
}

/// Cyan, magenta and yellow of the lamp with flags at channel 301, after `gel`.
fn flags_for(r: &mut Runner, filter: &str) -> [u8; 3] {
    say(r, &format!("gel {filter}"));
    let sent = dmx(r);
    [sent[301], sent[302], sent[303]]
}

/// Lamp 8 with flags, and a made up book with more filters.
fn desk_with_flags(name: &str) -> Runner {
    let mut r = desk(name);
    let filter = |number: &str, curve: serde_json::Value| {
        json!({"number": number, "name": number, "source": "made up for a test",
            "curve": curve})
    };
    let book = json!({"revision": 1, "name": "Flags", "filters": [
        filter("amber", json!([[380, 0.0], [500, 0.05], [560, 0.7], [600, 0.9], [780, 0.9]])),
        filter("pale", json!([[380, 0.9], [560, 0.9], [620, 0.7], [780, 0.7]])),
        filter("clear", json!([[380, 1.0], [780, 1.0]])),
        filter("nearly", json!([[400, 0.9], [700, 0.9]])),
    ]});
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gels-desk-{name}"));
    std::fs::write(dir.join("colour/books/flags.json"), book.to_string()).unwrap();
    r.reread_colours();
    say(&mut r, "patch 8 cmy 1.301");
    say(&mut r, "f 8");
    r
}

#[test]
fn flags_are_guessed_for_each_filter() {
    let mut r = desk_with_flags("flags");
    for line in ["dimmer 100", "colour_wheel_1 40", "cto 20"] {
        say(&mut r, line);
    }
    let before = dmx(&mut r);

    let [cyan, magenta, yellow] = flags_for(&mut r, "Examples EX1");
    assert!(cyan < 20 && magenta > 200 && yellow > 200, "red");
    let [cyan, magenta, yellow] = flags_for(&mut r, "Examples EX3");
    assert!(cyan > 150 && yellow < 20 && magenta < cyan, "blue");
    let [cyan, magenta, yellow] = flags_for(&mut r, "Flags amber");
    assert!(cyan < 20 && yellow > 150, "amber");
    assert!(magenta > 20 && magenta < yellow, "amber: {magenta}");
    let pale = flags_for(&mut r, "Flags pale");
    assert!(
        pale[0] > 0 && pale.iter().all(|&flag| flag < 128),
        "{pale:?}"
    );
    for clear in ["Flags clear", "Flags nearly"] {
        assert_eq!(flags_for(&mut r, clear), [0, 0, 0], "{clear}");
    }
    // The same again, and the wheel and the CTO have not moved.
    let red = flags_for(&mut r, "Examples EX1");
    assert_eq!(flags_for(&mut r, "Examples EX1"), red);
    let sent = dmx(&mut r);
    assert_eq!(sent[300], before[300]);
    assert_eq!(sent[304..306], before[304..306]);
}

#[test]
fn a_guess_is_marked_and_has_no_score_or_fader() {
    let mut r = desk_with_flags("flags-mark");
    let reply = say(&mut r, "gel Examples EX1");
    assert_eq!(
        reply,
        "EX1 Example red from Examples: score N/A (estimate). 1 selected, 1 estimated, 0 skipped"
    );
    say(&mut r, "gels choose EX1");
    let (found, fader) = match_and_fader(&r);
    assert_eq!(
        (&found["score"], &found["estimate"], &found["guessed"]),
        (&json!(null), &json!(true), &json!(1))
    );
    // No data would help, and nothing is claimed of what can be reached.
    assert_eq!(
        (&found["gain"], &found["reached"]),
        (&json!([]), &json!(null))
    );
    assert_eq!(fader, json!(null));
    assert!(told(&r)["fader_why"].as_str().unwrap().contains("flags"));
    let before = dmx(&mut r);
    let reply = say(&mut r, "gel blend 90");
    assert!(reply.contains("fader does nothing"), "{reply}");
    assert_eq!(dmx(&mut r), before);

    // With a lamp of emitters the score is its own, and the fader moves it.
    say(&mut r, "f 2");
    let alone = scored(&say(&mut r, "gel Examples EX1"));
    say(&mut r, "f 2 8");
    let reply = say(&mut r, "gel Examples EX1");
    assert_eq!(scored(&reply), alone);
    assert!(
        reply.ends_with("2 selected, 1 estimated, 0 skipped. 1 guessed from flags, score N/A"),
        "{reply}"
    );
    let (found, fader) = match_and_fader(&r);
    assert_eq!(
        (&found["score"], &found["guessed"], fader),
        (&json!(alone), &json!(1), json!(50.0))
    );
    assert!(told(&r)["fader_why"].as_str().unwrap().contains("flags"));
}

#[test]
fn emitters_go_before_flags_and_a_saved_colour_before_the_guess() {
    let mut r = desk_with_flags("flags-before");
    say(&mut r, "patch 9 both 1.401");
    say(&mut r, "f 9");
    say(&mut r, "cyan 30");
    let flags = dmx(&mut r)[400..403].to_vec();
    let reply = say(&mut r, "gel Examples EX1");
    assert!(reply.contains("lowest score "), "{reply}");
    let sent = dmx(&mut r);
    assert_eq!(sent[400..403], flags);
    assert!(sent[403] > 200 && sent[405] < 60, "{sent:?}");

    for line in [
        "f 8",
        "cyan 10",
        "magenta 20",
        "yellow 30",
        "gel save Mine 1",
    ] {
        say(&mut r, line);
    }
    let want = dmx(&mut r)[301..304].to_vec();
    say(&mut r, "cyan 80");
    say(&mut r, "gel Mine 1");
    assert_eq!(dmx(&mut r)[301..304], want);
    // The fader does not move it from the saved colour.
    say(&mut r, "gel blend 90");
    assert_eq!(dmx(&mut r)[301..304], want);
}

#[test]
fn the_fader_is_said_to_do_nothing_for_a_saved_colour_on_flags() {
    let mut r = desk_with_flags("flags-fixed");
    for line in ["cyan 10", "magenta 20", "yellow 30", "gel save Mine 1"] {
        say(&mut r, line);
    }
    // The saved filter gets a curve, so that other lamps can be calculated.
    let dir = books_of("flags-fixed");
    let file = dir.join("own-mine.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut book: serde_json::Value = serde_json::from_str(&text).unwrap();
    book["filters"][0]["curve"] = json!([[380, 0.1], [600, 0.9], [780, 0.9]]);
    std::fs::write(&file, book.to_string()).unwrap();
    r.reread_colours();
    for line in ["gels book Mine", "gels choose 1", "gel Mine 1"] {
        say(&mut r, line);
    }
    let (found, fader) = match_and_fader(&r);
    assert_eq!(
        (&found["saved"], &found["fixed"], &found["guessed"], fader),
        (&json!(1), &json!(1), &json!(0), json!(null))
    );
    assert!(told(&r)["fader_why"].as_str().unwrap().contains("flags"));
    let reply = say(&mut r, "gel blend 90");
    assert!(reply.contains("fader does nothing"), "{reply}");

    // With a lamp that the fader moves, it is on and still says so.
    say(&mut r, "f 2 8");
    say(&mut r, "gel Mine 1");
    let (found, fader) = match_and_fader(&r);
    assert_eq!((&found["fixed"], fader), (&json!(1), json!(50.0)));
    assert!(told(&r)["fader_why"].as_str().unwrap().contains("flags"));
    let reply = say(&mut r, "gel blend 90");
    assert!(reply.contains("fader does nothing"), "{reply}");
}
