//! The setlist in the show file.

use lumora_desk::keys::Piece;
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
