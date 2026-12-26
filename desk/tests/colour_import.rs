//! `gel import` and `emitter import`: your own CSV files, and then `gel` on
//! what they brought. All curves and lamps here are made up.

use std::path::{Path, PathBuf};

use lumora_desk::apps::needs;
use lumora_desk::colour_import::{Imported, Target, Upload};
use lumora_desk::colour_library::Library;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::spectra::{Quality, Unit};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};
use serde_json::json;

/// Made up: red, green and blue as inverted inks, and a white.
fn lamp() -> Profile {
    let attributes: Vec<_> = ["cyan", "magenta", "yellow", "white"]
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name": name, "coarse": i + 1, "default": 0}))
        .collect();
    let text = json!({
        "manufacturer": "Test", "model": "Own Lamp", "mode": "m", "channels": 4,
        "inverted": ["cyan", "magenta", "yellow"], "attributes": attributes,
    });
    Profile::loads(&text.to_string()).unwrap()
}

fn open(dir: &Path) -> Runner {
    let types: Types = [("own-lamp".to_string(), lamp())].into_iter().collect();
    let rig = Rig {
        units: Units::new(),
        types,
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    assert!(r.follow_colours(Some(&dir.join("show.json"))).is_empty());
    r
}

/// A made up peak, with the value column that is given.
fn curve(header: &str, at: f64) -> String {
    let mut text = format!("wavelength (nm),{header}\n");
    for i in 0..41 {
        let nm = 380.0 + 10.0 * f64::from(i);
        let value = (-((nm - at) / 30.0).powi(2)).exp();
        text += &format!("{nm},{value}\n");
    }
    text
}

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("colour-import {name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, at) in [("red", 630.0), ("green", 530.0), ("blue", 460.0)] {
        let text = curve("power (W/nm)", at);
        std::fs::write(dir.join(format!("{file}.csv")), text).unwrap();
    }
    std::fs::write(dir.join("white.csv"), curve("power (W/nm)", 560.0)).unwrap();
    std::fs::write(dir.join("other.csv"), curve("power (relative)", 560.0)).unwrap();
    std::fs::write(dir.join("bare.csv"), curve("power", 560.0)).unwrap();
    std::fs::write(
        dir.join("broken.csv"),
        curve("power (W/nm)", 560.0) + "800,x\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("my red filter.csv"),
        curve("transmission (0-1)", 640.0),
    )
    .unwrap();
    dir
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

/// Every file of the colour folder with what is in it.
fn all(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for kind in ["books", "lamps"] {
        let Ok(entries) = std::fs::read_dir(dir.join("colour").join(kind)) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            found.push((path, text));
        }
    }
    found.sort();
    found
}

#[test]
fn a_filter_and_a_lamp_from_csv() {
    let dir = folder("all");
    let mut r = open(&dir);
    let file = |name: &str| format!("\"{}\"", dir.join(name).display());
    let emitter = |attribute: &str, name: &str| {
        format!(
            "emitter import own-lamp {attribute} {} measured",
            file(name)
        )
    };

    let before = say(&mut r, "emitter own-lamp");
    assert!(
        before.contains("without data: red, green, white, blue"),
        "{before}"
    );
    for colour in ["red", "green", "blue", "white"] {
        say(&mut r, &emitter(colour, &format!("{colour}.csv")));
    }
    let told = say(&mut r, "emitter \"own-lamp\"");
    assert!(told.contains("unit: W/nm"), "{told}");
    assert!(
        told.contains("red: measured, from the file red.csv, "),
        "{told}"
    );
    assert!(told.ends_with("no emitter lacks data"), "{told}");

    let reply = say(
        &mut r,
        &format!(
            "gel import \"My Book\" 1 {} Deep red",
            file("my red filter.csv")
        ),
    );
    assert!(reply.starts_with("imported 1 in My Book"), "{reply}");
    say(&mut r, "patch 1 own-lamp 1.1");
    say(&mut r, "f 1");
    let applied = say(&mut r, "gel My Book 1");
    assert!(!applied.contains("(estimate)"), "{applied}");

    // What must change nothing.
    let kept = all(&dir);
    let second = fail(&mut r, &emitter("white", "other.csv"));
    assert!(second.contains("same unit"), "{second}");
    for name in ["broken.csv", "bare.csv", "missing.csv"] {
        fail(&mut r, &emitter("white", name));
        fail(&mut r, &format!("gel import \"My Book\" 2 {}", file(name)));
    }
    fail(&mut r, &emitter("amber", "red.csv"));
    let asked = fail(&mut r, &emitter("red", "green.csv"));
    assert!(asked.contains("Replace it?"), "{asked}");
    let again = format!("gel import \"My Book\" 1 {}", file("my red filter.csv"));
    assert!(fail(&mut r, &again).contains("Replace its curve?"));
    assert_eq!(all(&dir), kept);

    let replace = emitter("red", "green.csv").replacen("import", "import!", 1);
    say(&mut r, &replace);
    assert!(say(&mut r, "emitter own-lamp").contains("red: measured, from the file green.csv"));

    // After a restart it is all there.
    drop(r);
    let library = Library::read(&dir.join("colour"));
    assert!(library.problems().is_empty(), "{:?}", library.problems());
    assert!(library.book("my book").unwrap().own());
    let data = library.lamp("Test", "Own Lamp", "m").unwrap();
    assert_eq!(data.unit(), Some(Unit::WattsPerNm));
    assert_eq!(data.emitters().len(), 4);
    // Nothing was scaled.
    let white = data.emitters().iter().find(|e| e.attribute == "white");
    assert_eq!(white.unwrap().spectrum[18], (560.0, 1.0));
    let mut r = open(&dir);
    assert!(say(&mut r, "emitter own-lamp").contains("unit: W/nm"));
}

#[test]
fn only_the_person_at_the_computer() {
    let dir = folder("who");
    let mut r = open(&dir);
    let file = dir.join("red.csv").display().to_string();
    let lines = [
        format!("emitter import own-lamp red \"{file}\" measured"),
        format!("gel import Mine 1 \"{file}\""),
    ];
    let upload = Upload {
        target: Target::Emitter {
            kind: "own-lamp".into(),
            attribute: "red".into(),
            quality: Quality::Estimated,
        },
        file: "../red.csv".into(),
        text: curve("power (relative)", 630.0),
        replace: false,
    };
    for line in &lines {
        assert!(needs(line).unwrap_err().contains("person at the computer"));
        assert!(needs(&format!("key a {line}")).is_err());
        for from in ["app Helper", "plugin thing", "input midi"] {
            r.set_from(from);
            assert!(fail(&mut r, line).contains("person at the computer"));
            assert!(r.import_upload(&upload).is_err());
        }
        // No browser names a file.
        r.set_from("page");
        assert!(fail(&mut r, line).contains("use the button"));
        r.set_from("terminal");
        let user = r.as_user("Kim", "10.0.0.2", true, |r| {
            (r.command(line, 0), r.import_upload(&upload))
        });
        let (typed, chosen) = user.unwrap();
        assert!(typed.is_err() && chosen.is_err());
    }
    assert!(all(&dir).is_empty());
    assert!(needs("emitter own-lamp").is_ok());

    r.set_from("page");
    let done = r.import_upload(&upload).unwrap();
    assert!(matches!(done, Imported::Done(_)), "{done:?}");
    assert!(matches!(r.import_upload(&upload), Ok(Imported::Ask(_))));
    assert!(say(&mut r, "emitter own-lamp").contains("from the file red.csv"));
}

#[test]
fn a_file_that_cannot_be_read_stops_writing() {
    let dir = folder("unread");
    let mut r = open(&dir);
    let file = |name: &str| format!("\"{}\"", dir.join(name).display());
    let gel = format!("gel import Mine 1 {}", file("my red filter.csv"));
    let emitter = format!("emitter import own-lamp red {} measured", file("red.csv"));
    for (kind, line) in [("books", &gel), ("lamps", &emitter)] {
        let broken = dir.join("colour").join(kind).join("mine.json");
        std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
        std::fs::write(&broken, "{ half").unwrap();
        let kept = all(&dir);
        let mut lines = vec![line.clone(), line.replacen("import", "import!", 1)];
        if kind == "books" {
            say(&mut r, "patch 1 own-lamp 1.1");
            say(&mut r, "f 1");
            say(&mut r, "cyan 50");
            lines.push("gel save Mine 1".into());
        }
        for line in &lines {
            let refused = fail(&mut r, line);
            assert!(refused.contains("mine.json cannot be read"), "{refused}");
        }
        assert_eq!(all(&dir), kept);
        std::fs::remove_file(broken).unwrap();
        say(&mut r, line);
    }
}

#[test]
fn a_filter_without_a_curve_is_only_replaced_if_asked() {
    let dir = folder("no curve");
    let books = dir.join("colour/books");
    std::fs::create_dir_all(&books).unwrap();
    let book = json!({"revision": 1, "name": "Mine", "own": true, "filters": [
        {"number": "1", "name": "Kept", "source": "made up for a test"},
    ]});
    std::fs::write(books.join("mine.json"), book.to_string()).unwrap();
    let mut r = open(&dir);
    let file = dir.join("my red filter.csv").display().to_string();
    let kept = all(&dir);
    let asked = fail(&mut r, &format!("gel import Mine 1 \"{file}\" Other"));
    assert!(asked.contains("It has no curve"), "{asked}");
    assert_eq!(all(&dir), kept);
    say(&mut r, &format!("gel import! Mine 1 \"{file}\""));
    let library = Library::read(&dir.join("colour"));
    let filter = &library.book("Mine").unwrap().filters()[0];
    assert_eq!(filter.name(), "Kept");
    assert!(filter.curve().is_some());
}
