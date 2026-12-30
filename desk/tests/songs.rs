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
    assert_eq!(forms.len(), 8);
    let of = |kind| forms.iter().filter(|a| a.kind == kind).count();
    assert_eq!((of(Kind::Things), of(Kind::Play)), (5, 3));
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
        "song 1 do offf",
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

/// The current song, as the state has it.
fn current(r: &Runner) -> Value {
    r.view(0).unwrap()["song"].clone()
}

fn master(r: &Runner) -> Value {
    r.view(0).unwrap()["master"].clone()
}

/// Songs with a snapshot, a macro and nothing to do.
fn set() -> Runner {
    desk(&[
        "f 1",
        "dimmer 80",
        "store 1",
        "store 2",
        "clear",
        "g",
        "snapshot One save",
        "r",
        "record",
        "master 40",
        "macro Low",
        "master 100",
        "song add Snap",
        "song 1 do snapshot One",
        "song add Run",
        "song 2 do run Low",
        "song add Talk",
    ])
}

/// A desk with a show file that was edited by hand.
fn by_hand(show: &Value) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, &show.to_string(), 0).unwrap()
}

#[test]
fn next_back_and_go_make_a_song_current_and_run_it() {
    let mut r = set();
    assert_eq!(current(&r), json!(null));
    let reply = say(&mut r, "song next");
    assert!(reply.starts_with("song 1 Snap. snapshot 1 One"), "{reply}");
    assert_eq!(current(&r), 1);
    assert_eq!(r.view(0).unwrap()["lists"][0]["cue"], "1");
    assert!(say(&mut r, "song next").starts_with("song 2 Run. "));
    assert_eq!((current(&r), master(&r)), (json!(2), json!(40.0)));
    assert_eq!(say(&mut r, "song next"), "song 3 Talk");
    assert_eq!(current(&r), 3);
    say(&mut r, "master 100");
    say(&mut r, "song back");
    assert_eq!((current(&r), master(&r)), (json!(2), json!(40.0)));
    say(&mut r, "r");
    say(&mut r, "song go 1");
    assert_eq!(current(&r), 1);
    assert_eq!(r.view(0).unwrap()["lists"][0]["cue"], "1");
}

#[test]
fn past_either_end_is_refused_and_nothing_changes() {
    let mut r = desk(&[]);
    for line in ["song next", "song back", "song go 1"] {
        assert!(r.command(line, 0).is_err(), "{line}");
    }
    let mut r = set();
    assert!(r.command("song back", 0).is_err());
    assert_eq!(current(&r), json!(null));
    for line in [
        "song go 0",
        "song go 4",
        "song go x",
        "song go",
        "song next 2",
    ] {
        assert!(r.command(line, 0).is_err(), "{line}");
        assert_eq!(current(&r), json!(null), "{line}");
    }
    say(&mut r, "song go 3");
    assert!(r.command("song next", 0).is_err());
    assert_eq!(current(&r), 3);
    say(&mut r, "song go 1");
    let show = r.show();
    assert!(r.command("song back", 0).is_err());
    assert_eq!((current(&r), r.show()), (json!(1), show));
}

#[test]
fn the_current_song_stays_if_the_command_fails() {
    let mut r = set();
    say(&mut r, "song go 1");
    say(&mut r, "delete macro Low");
    let e = r.command("song next", 0).unwrap_err();
    assert!(e.starts_with("song 2 Run: "), "{e}");
    assert_eq!(current(&r), 1);
    // One that fails only when it is done.
    say(&mut r, "song 2 do f 99");
    assert!(r.command("song go 2", 0).is_err());
    assert_eq!(current(&r), 1);
}

#[test]
fn the_state_has_the_songs_and_the_current_one_which_is_not_saved() {
    let mut r = set();
    r.saved();
    say(&mut r, "song go 3");
    assert!(r.is_saved());
    assert!(!r.show().contains("\"song\""));
    let view = r.view(0).unwrap();
    assert_eq!(view["song"], 3);
    assert_eq!(view["songs"][0]["name"], "Snap");
    assert_eq!(view["songs"][0]["command"][1], "snapshot 1");
    assert_eq!(view["songs"][2], json!({ "name": "Talk", "command": null }));
    assert_eq!(
        current(&by_hand(&serde_json::from_str(&r.show()).unwrap())),
        json!(null)
    );
}

#[test]
fn the_current_song_is_the_same_after_the_setlist_changes() {
    let mut r = desk(&["song add A", "song add B", "song add C", "song go 2"]);
    for (line, now) in [
        ("song 2 name Bee", json!(2)),
        ("song 2 do g", json!(2)),
        ("song 2 move 3", json!(3)),
        ("undo", json!(2)),
        ("redo", json!(3)),
        ("song 1 off", json!(2)),
        ("undo", json!(3)),
        ("song 1 move 3", json!(2)),
        ("song add D", json!(2)),
        // Now C Bee A D. Without Bee, what was after it is next.
        ("song 2 off", json!(1)),
        ("undo", json!(1)),
        ("song 1 off", json!(null)),
    ] {
        say(&mut r, line);
        assert_eq!(current(&r), now, "{line}: {:?}", names(&r));
    }
    let mut r = desk(&["song add A", "song add B", "song go 1", "song 1 off"]);
    assert_eq!(current(&r), json!(null));
    assert_eq!(say(&mut r, "song next"), "song 1 B");
}

#[test]
fn what_a_song_does_is_done_as_a_key_does_it() {
    let mut r = desk(&[
        "f 1",
        "cyan 100",
        "preset Warm",
        "clear",
        "f 1",
        "song add Warm",
        "song 1 do use Warm",
        "record",
        "song go 1",
        "macro Kept",
    ]);
    let view = r.view(0).unwrap();
    assert_eq!(view["programmer"], 1);
    assert_eq!(view["macros"][0]["steps"][0][1], "use 1");
    assert_eq!(view["macros"][0]["steps"].as_array().unwrap().len(), 1);
    say(&mut r, "undo");
    say(&mut r, "undo");
    assert_eq!(r.view(0).unwrap()["programmer"], 0);
    say(&mut r, "key F5 song next");
}

#[test]
fn a_show_edited_by_hand_cannot_make_a_song_do_what_it_may_not() {
    let mut r = set();
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    for text in [
        "song next",
        "song go 1",
        "song add More",
        "save x.json",
        "open! x.json",
        "output 1 sacn",
        "app mine change",
    ] {
        let mut show = show.clone();
        show["songs"][0]["command"] = json!([{ "text": text }]);
        let mut r = by_hand(&show);
        assert!(r.command("song next", 0).is_err(), "{text}");
        assert_eq!(current(&r), json!(null), "{text}");
        assert_eq!(songs(&r).len(), 3, "{text}");
    }
    // Through a macro.
    say(&mut r, "song 1 do run Low");
    let mut show: Value = serde_json::from_str(&r.show()).unwrap();
    show["macros"]["macro-1"] = json!([[{ "text": "song next" }]]);
    let mut r = by_hand(&show);
    let e = r.command("song next", 0).unwrap_err();
    assert!(e.contains("a macro cannot do this"), "{e}");
    assert_eq!(current(&r), json!(null));
}

#[test]
fn a_program_that_may_play_gets_no_more_from_a_song() {
    for line in ["song next", "song back", "song go 2"] {
        assert_eq!(needs(line), Ok(Right::Play), "{line}");
    }
    let mut r = desk(&["song add Go", "song 1 do blackout on", "song add Edit"]);
    say(&mut r, "song 2 do delete cue 1");
    let lines = ["song next", "song next"].map(String::from);
    let may = |line: &str| match needs(line)? {
        Right::Change => Err("not allowed".to_string()),
        _ => Ok(()),
    };
    let done = r.work_for("tool", &mut None, 1, &lines, may);
    assert_eq!(done["done"].as_array().unwrap().len(), 1, "{done}");
    assert_eq!(done["error"], "command 2 (song next): not allowed");
    assert_eq!(current(&r), 1);
}

#[test]
fn a_current_song_that_is_taken_out_is_not_taken_for_an_equal_one() {
    for songs in [["A", "B", "A"], ["A", "A", "B"]] {
        let add = songs.map(|name| format!("song add {name}"));
        let mut r = desk(&add.each_ref().map(String::as_str));
        say(&mut r, "song go 1");
        for line in ["song 1 off", "undo", "redo"] {
            say(&mut r, line);
            // Undo does not bring the current song back.
            assert_eq!(current(&r), json!(null), "{songs:?} {line}");
        }
        assert_eq!(say(&mut r, "song next"), format!("song 1 {}", songs[1]));
    }
    let mut r = desk(&["song add A", "song add B", "song add A", "song go 3"]);
    say(&mut r, "song 3 off");
    assert_eq!(current(&r), 2);
    say(&mut r, "undo");
    assert_eq!(current(&r), 2);
}

#[test]
fn a_step_with_spaces_around_it_cannot_make_a_macro_run_itself() {
    let mut r = set();
    say(&mut r, "song 1 do run Low");
    let show: Value = serde_json::from_str(&r.show()).unwrap();
    for (text, why) in [
        (" song go 1", "a macro cannot do this"),
        ("  song next ", "a macro cannot do this"),
        (" run 1", "runs itself"),
        ("run  1 ", "runs itself"),
    ] {
        let mut show = show.clone();
        show["macros"]["macro-1"] = json!([[{ "text": text }]]);
        let mut r = by_hand(&show);
        for line in ["song go 1", "run Low"] {
            let e = r.command(line, 0).unwrap_err();
            assert!(e.contains(why), "{text:?} {line}: {e}");
        }
        assert_eq!(current(&r), json!(null), "{text:?}");
    }
}
