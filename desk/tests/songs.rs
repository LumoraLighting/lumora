//! The setlist in the show file.

use lumora_desk::actions::{self, Kind, ACTIONS};
use lumora_desk::apps::{needs, Right};
use lumora_desk::keys::Piece;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::songs::{Song, MAX_NAME, MAX_SONGS};
use serde_json::{json, Value};

fn song(name: &str, command: Option<Vec<Piece>>) -> Song {
    Song {
        name: name.into(),
        command,
    }
}

fn file(songs: Value) -> String {
    json!({ "songs": songs }).to_string()
}

fn error(songs: Value) -> String {
    Show::loads(&file(songs)).unwrap_err()
}

#[test]
fn a_setlist_is_saved_and_loaded_in_order() {
    let mut show = Show::default();
    show.songs = vec![
        song("Opening", Some(vec![Piece::Text("tap".into())])),
        song("99 Ballons", None),
        song("Opening", None),
    ];
    let text = show.dumps();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded, show);
    assert_eq!(loaded.dumps(), text);
}

#[test]
fn a_show_without_songs_is_as_before() {
    let show = Show::loads("{}").unwrap();
    assert!(show.songs.is_empty());
    let text = show.dumps();
    assert!(!text.contains("songs"), "{text}");
    assert_eq!(Show::loads(&text).unwrap(), show);
    assert_eq!(Show::loads(&file(json!([]))).unwrap(), show);
}

#[test]
fn a_command_for_what_was_deleted_stays_and_the_show_opens() {
    let gone = vec![
        Piece::Text("go".into()),
        Piece::List(9),
        Piece::Macro("macro-9".into()),
        Piece::Snapshot("snapshot-9".into()),
    ];
    let mut show = Show::default();
    show.songs = vec![song("Finale", Some(gone.clone()))];
    let loaded = Show::loads(&show.dumps()).unwrap();
    assert_eq!(loaded.songs[0].command, Some(gone));
}

#[test]
fn a_setlist_has_at_most_200_songs() {
    assert_eq!(MAX_SONGS, 200);
    let songs = |n: usize| Value::Array(vec![json!({ "name": "a" }); n]);
    assert!(Show::loads(&file(songs(MAX_SONGS))).is_ok());
    assert!(error(songs(MAX_SONGS + 1)).contains("at most 200"));
}

#[test]
fn a_name_has_at_most_60_letters() {
    assert_eq!(MAX_NAME, 60);
    let named = |name: String| json!([{ "name": name }]);
    // Letters, not bytes.
    assert!(Show::loads(&file(named("å".repeat(MAX_NAME)))).is_ok());
    for name in [
        "å".repeat(MAX_NAME + 1),
        "".into(),
        "  ".into(),
        "a\n".into(),
    ] {
        assert!(error(named(name.clone())).contains("name"), "{name:?}");
    }
}

#[test]
fn wrong_songs_are_not_loaded() {
    let long = "a".repeat(201);
    for command in [
        json!([]),
        json!([{ "text": "" }]),
        json!([{ "text": long }]),
        json!([{ "text": "a\u{7}" }]),
        Value::Array(vec![json!({ "text": "a" }); 201]),
        json!([{ "nothing": "a" }]),
        json!("go"),
    ] {
        let message = error(json!([{ "name": "a", "command": command }]));
        assert!(message.starts_with("songs: "), "{message}");
    }
    for songs in [
        json!({}),
        json!(null),
        json!(["a"]),
        json!([{}]),
        json!([{ "name": 1 }]),
        json!([{ "name": "a", "extra": 1 }]),
    ] {
        let message = error(songs);
        assert!(message.starts_with("songs: "), "{message}");
    }
}

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn desk(lines: &[&str]) -> Runner {
    let mut r = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in lines {
        say(&mut r, line);
    }
    r
}

fn songs(r: &Runner) -> Vec<Song> {
    r.snapshot().songs.clone()
}

fn names(r: &Runner) -> Vec<String> {
    songs(r).into_iter().map(|s| s.name).collect()
}

#[test]
fn songs_are_added_named_moved_and_taken_out() {
    let mut r = desk(&[]);
    assert_eq!(say(&mut r, "song add Opening"), "song 1 is Opening");
    say(&mut r, "song add  do it   off");
    say(&mut r, "song add move 2 name");
    assert_eq!(names(&r), ["Opening", "do it off", "move 2 name"]);
    assert_eq!(
        say(&mut r, "song 2 name name do move off"),
        "song 2 is now called name do move off"
    );
    assert_eq!(names(&r), ["Opening", "name do move off", "move 2 name"]);
    assert_eq!(say(&mut r, "song 1 move 3"), "Opening is now song 3");
    assert_eq!(names(&r), ["name do move off", "move 2 name", "Opening"]);
    say(&mut r, "song 3 move 1");
    assert_eq!(names(&r), ["Opening", "name do move off", "move 2 name"]);
    assert_eq!(
        say(&mut r, "song 2 off"),
        "song 2 name do move off is no longer in the setlist"
    );
    assert_eq!(names(&r), ["Opening", "move 2 name"]);
    assert_eq!(
        say(&mut r, "song 1 do g"),
        "song 1 Opening does: Go: start the next cue"
    );
    assert_eq!(songs(&r)[0].command, Some(vec![Piece::Text("g".into())]));
    assert_eq!(songs(&r)[1].command, None);
}

#[test]
fn a_command_goes_on_working_when_its_target_is_renamed() {
    let mut r = desk(&[
        "f 1",
        "cyan 100",
        "preset Warm",
        "clear",
        "song add Opening",
        "song 1 do use warm",
    ]);
    let kept = songs(&r)[0].command.clone().unwrap();
    assert!(matches!(&kept[..], [_, Piece::Preset(_)]), "{kept:?}");
    say(&mut r, "renumber preset 1 4");
    say(&mut r, "name preset 4 Hot");
    assert_eq!(songs(&r)[0].command, Some(kept));
    assert_eq!(
        say(&mut r, "song 1 do g"),
        "song 1 Opening does: Go: start the next cue. It did: Use a preset: preset 4 Hot"
    );
    say(&mut r, "song 1 do use 4");
    let reply = say(&mut r, "uses preset Hot");
    assert!(reply.contains("In the song Opening"), "{reply}");
}

#[test]
fn each_change_of_the_setlist_is_one_undo_step() {
    let mut r = desk(&["song add One", "song add Two"]);
    for line in [
        "song add Three",
        "song 1 name First",
        "song 1 do g",
        "song 1 move 2",
        "song 2 off",
    ] {
        let before = songs(&r);
        say(&mut r, line);
        let after = songs(&r);
        assert_ne!(after, before, "{line}");
        say(&mut r, "undo");
        assert_eq!(songs(&r), before, "{line}");
        say(&mut r, "redo");
        assert_eq!(songs(&r), after, "{line}");
    }
    let forms: Vec<_> = ACTIONS.iter().filter(|a| a.word() == "song").collect();
    assert_eq!(forms.len(), 5);
    assert!(forms.iter().all(|a| a.kind == Kind::Things));
    for (line, name) in [
        ("song add do off", "Add a song to the setlist"),
        ("song 1 name off", "Give a song another name"),
        ("song 1 do snapshot 1 off", "Set what a song does"),
        ("song 1 move 2", "Move a song in the setlist"),
        ("song 1 off", "Take a song out of the setlist"),
    ] {
        assert_eq!(actions::name_of(line), Some(name), "{line}");
    }
}

#[test]
fn what_cannot_be_done_with_the_setlist_is_refused() {
    let mut r = desk(&["song add One", "song add Two"]);
    let long = format!("song add {}", "a".repeat(MAX_NAME + 1));
    let rename = format!("song 1 name {}", "a".repeat(MAX_NAME + 1));
    let before = songs(&r);
    for line in [
        "song",
        "song add",
        "song 1",
        "song 1 name",
        "song 1 do",
        "song 1 move",
        "song 0 off",
        "song 3 off",
        "song one off",
        "song 3 name a",
        "song 3 do g",
        "song 3 move 1",
        "song 1 move 0",
        "song 1 move 3",
        "song 1 do song 2 off",
        "song 1 do song add a",
        "song 1 do fly",
        "song 1 do off",
        "song 1 do help",
        "song 1 do key F5 g",
        "song 1 do wait 2",
        "song 1 do use 7",
        &long,
        &rename,
    ] {
        assert!(r.command(line, 0).is_err(), "{line}");
        assert_eq!(songs(&r), before, "{line}");
    }
    assert_eq!(
        r.command("song 1 do song 2 off", 0).unwrap_err(),
        "what a song does cannot start with song"
    );
    for n in before.len()..MAX_SONGS {
        say(&mut r, &format!("song add {n}"));
    }
    let e = r.command("song add more", 0).unwrap_err();
    assert!(e.contains("at most 200"), "{e}");
    assert_eq!(songs(&r).len(), MAX_SONGS);
}

#[test]
fn a_macro_cannot_change_the_setlist() {
    let mut r = desk(&[
        "song add One",
        "record",
        "f 1",
        "song add Two",
        "song 1 do g",
        "macro First",
    ]);
    let steps: Vec<usize> = r
        .snapshot()
        .macros
        .iter()
        .map(|(_, m)| m.holds.len())
        .collect();
    assert_eq!(steps, [1]);
    for line in ["add First song 1 off", "insert First 1 song 1 do g"] {
        assert!(r.command(line, 0).is_err(), "{line}");
    }
}

#[test]
fn a_program_cannot_put_in_a_song_what_it_may_not_do() {
    for line in [
        "song 1 do save",
        "song 1 do open x.json",
        "song 1 do output 1 sacn",
        "song 1 do app mine change",
        "key F5 song 1 do save",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
    // Also the right to change, whatever the command in it needs.
    assert_eq!(needs("song 1 do g"), Ok(Right::Change));
    // A name is not a command.
    assert_eq!(needs("song add do save"), Ok(Right::Change));
    assert_eq!(needs("song 1 name do save"), Ok(Right::Change));
}
