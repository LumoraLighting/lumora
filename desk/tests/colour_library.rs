use std::fs;
use std::path::{Path, PathBuf};

use lumora_desk::colour_library::{Library, MAX_BOOKS};
use lumora_desk::gels::{self, Book};
use lumora_desk::spectra::{Emitter, LampData, Quality};
use lumora_engine::profile::Profile;

const EXAMPLES: &str = include_str!("../../gels/examples.json");

/// An empty folder of its own for one test, with `colour/books` and `lamps`.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumora-colour-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("colour/books")).unwrap();
    fs::create_dir_all(dir.join("colour/lamps")).unwrap();
    dir
}

/// Made up, only for this test.
fn lamp(mode: &str, source: &str) -> String {
    let emitter = Emitter {
        attribute: "red".into(),
        source: source.into(),
        date: "2026-01-01".into(),
        quality: Quality::Estimated,
        spectrum: vec![(600.0, 1.0), (650.0, 0.5)],
    };
    LampData::new("Acme".into(), "Wash".into(), mode.into(), vec![emitter])
        .unwrap()
        .write()
}

fn read(show_folder: &Path) -> Library {
    Library::read(&Library::beside(&show_folder.join("show.json")))
}

fn named(library: &Library, file: &str) -> bool {
    library.problems().iter().any(|p| p.contains(file))
}

#[test]
fn loads_names_what_is_broken_and_keeps_the_first_of_two() {
    let dir = folder("load");
    let colour = dir.join("colour");
    let other = EXAMPLES.replace("\"Examples\"", "\" examples \"");
    fs::write(colour.join("books/b.json"), other).unwrap();
    fs::write(colour.join("books/a.json"), EXAMPLES).unwrap();
    fs::write(colour.join("books/broken.json"), "{").unwrap();
    fs::write(colour.join("books/notes.txt"), "not read").unwrap();
    fs::write(colour.join("books/.hidden.json"), "not read").unwrap();
    fs::write(colour.join("lamps/1.json"), lamp("8 channel", "first")).unwrap();
    fs::write(colour.join("lamps/2.json"), lamp("8 Channel", "second")).unwrap();
    fs::write(colour.join("lamps/3.json"), lamp("16 channel", "third")).unwrap();
    fs::write(colour.join("lamps/broken.json"), "[]").unwrap();
    fs::write(colour.join("lost.json"), EXAMPLES).unwrap();

    let library = read(&dir);
    assert_eq!(library.books().count(), 1);
    let book = library.book("EXAMPLES").unwrap();
    assert_eq!(book, &Book::read(EXAMPLES.as_bytes()).unwrap());
    assert_eq!(library.lamps().count(), 2);
    let problems = library.problems();
    assert_eq!(problems.len(), 5, "{problems:?}");
    for file in ["lost.json", "b.json", "broken.json", "2.json"] {
        assert!(named(&library, file), "{file}: {problems:?}");
    }

    // By manufacturer, model and mode, all three.
    let source = |l: &LampData| l.emitters()[0].source.clone();
    let found = library.lamp("ACME", " wash", "8 channel").unwrap();
    assert_eq!(source(found), "first");
    assert!(library.lamp("Other", "Wash", "8 channel").is_none());
    assert!(library.lamp("Acme", "Spot", "8 channel").is_none());
    assert!(library.lamp("Acme", "Wash", "4 channel").is_none());
    let profile = |mode| Profile::new("Acme", "Wash", mode, 1, &[]).unwrap();
    let found = library.lamp_for(&profile("16 channel")).unwrap();
    assert_eq!(source(found), "third");
    assert!(library.lamp_for(&profile("4 channel")).is_none());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_folder_is_empty_and_follows_the_show() {
    let dir = folder("follow");
    fs::write(dir.join("colour/books/a.json"), EXAMPLES).unwrap();
    let mut library = Library::default();
    assert!(!library.follow(None));
    assert!(library.follow(Some(&dir.join("show.json"))));
    assert_eq!(library.books().count(), 1);
    // Not read again for another show in the same folder.
    assert!(!library.follow(Some(&dir.join("other.json"))));
    assert!(library.follow(Some(&dir.join("none/show.json"))));
    assert_eq!(library.books().count(), 0);
    assert!(library.problems().is_empty());
    assert_eq!(Library::beside(Path::new("show.json")), Path::new("colour"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn too_large_and_too_many_are_left_out() {
    let dir = folder("limits");
    let books = dir.join("colour/books");
    // Sparse, so that nothing large is written.
    let large = fs::File::create(books.join("00.json")).unwrap();
    large.set_len(gels::MAX_BYTES as u64 + 1).unwrap();
    for n in 1..=MAX_BOOKS {
        let text = EXAMPLES.replace("\"Examples\"", &format!("\"Book {n}\""));
        fs::write(books.join(format!("{n:02}.json")), text).unwrap();
    }
    let library = read(&dir);
    assert_eq!(library.books().count(), MAX_BOOKS - 1);
    assert!(named(&library, "00.json"));
    assert!(named(&library, &format!("{MAX_BOOKS}.json")));
    assert_eq!(library.problems().len(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn links_and_pipes_are_not_read() {
    use std::os::unix::fs::symlink;

    let dir = folder("links");
    let books = dir.join("colour/books");
    fs::write(dir.join("outside.json"), EXAMPLES).unwrap();
    symlink(dir.join("outside.json"), books.join("link.json")).unwrap();
    let pipe = books.join("pipe.json");
    let made = std::process::Command::new("mkfifo").arg(pipe).status();
    assert!(made.unwrap().success());
    fs::create_dir(books.join("folder.json")).unwrap();
    let library = read(&dir);
    assert_eq!(library.books().count(), 0);
    for file in ["link.json", "pipe.json", "folder.json"] {
        assert!(named(&library, file), "{file}");
    }

    // Nor the folder itself, if it is a link.
    let linked = dir.join("linked");
    fs::create_dir(&linked).unwrap();
    symlink(dir.join("colour"), linked.join("colour")).unwrap();
    let library = read(&linked);
    assert_eq!(library.problems().len(), 1);
    assert!(named(&library, "is a link"));
    fs::remove_dir_all(dir).unwrap();
}
