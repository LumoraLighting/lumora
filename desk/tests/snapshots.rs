//! Snapshots in the show file, and saving and using them. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Show;
use lumora_desk::snapshots::{Playing, MAX_LISTS};
use serde_json::{json, Value};

fn playing(list: u64, cue: &str, level: u16) -> Playing {
    Playing {
        list,
        cue: cue.into(),
        level,
    }
}

/// A show file with one snapshot that has these lists.
fn file(lists: Value) -> String {
    json!({ "snapshots": { "snapshot-1": lists } }).to_string()
}

fn error(lists: Value) -> String {
    Show::loads(&file(lists)).unwrap_err()
}

fn entry(list: u64) -> Value {
    json!({ "list": list, "cue": "c1", "level": 1 })
}

#[test]
fn two_snapshots_are_saved_and_loaded() {
    let mut show = Show::default();
    let first = show.snapshots.make("Opening").unwrap();
    let second = show.snapshots.make("7 Finale").unwrap();
    let lists = vec![playing(1, "c1", 65535), playing(3, "c2", 0)];
    show.snapshots.get_mut(&first).unwrap().holds = lists.clone();
    show.snapshots.get_mut(&second).unwrap().holds = vec![playing(2, "c9", 32768)];

    let text = show.dumps();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded, show);
    assert_eq!(loaded.dumps(), text);
    let all: Vec<_> = loaded.snapshots.iter().collect();
    let about: Vec<_> = all
        .iter()
        .map(|(_, s)| (s.about.number, s.about.name.as_str()))
        .collect();
    assert_eq!(about, [(1, "Opening"), (7, "Finale")]);
    assert_eq!(all[0].1.holds, lists);
    assert_eq!(all[1].1.holds, [playing(2, "c9", 32768)]);
}

#[test]
fn a_renumbered_list_is_still_the_same_list() {
    let mut show = Show::default();
    let front = show.add_list(2);
    show.lists.get_mut(&front).unwrap().name = Some("Front".into());
    let id = show.snapshots.make("Opening").unwrap();
    show.snapshots.get_mut(&id).unwrap().holds = vec![playing(front, "c1", 65535)];

    let mut loaded = Show::loads(&show.dumps()).unwrap();
    loaded.lists.get_mut(&front).unwrap().number = 9;
    let other = loaded.add_list(2);
    assert_ne!(other, front);

    let again = Show::loads(&loaded.dumps()).unwrap();
    let entry = &again.snapshots.get(&id).unwrap().holds[0];
    let list = &again.lists[&entry.list];
    assert_eq!((list.name.as_deref(), list.number), (Some("Front"), 9));
}

#[test]
fn a_show_without_snapshots_is_as_before() {
    let show = Show::loads("{}").unwrap();
    assert!(show.snapshots.is_empty());
    let text = show.dumps();
    assert!(!text.contains("snapshot"), "{text}");
    assert_eq!(Show::loads(&text).unwrap(), show);
}

#[test]
fn a_snapshot_has_at_most_500_lists() {
    let lists = |n: usize| Value::Array((1..=n as u64).map(entry).collect());
    assert!(Show::loads(&file(lists(MAX_LISTS))).is_ok());
    assert_eq!(MAX_LISTS, 500);
    assert!(error(lists(MAX_LISTS + 1)).contains("at most 500"));
}

#[test]
fn wrong_snapshots_are_not_loaded() {
    for level in [json!(-1), json!(65536), json!(0.5), json!("1"), json!(null)] {
        let wrong = error(json!([{ "list": 1, "cue": "c1", "level": level }]));
        assert!(wrong.starts_with("snapshots: "), "{level}: {wrong}");
    }
    assert!(error(json!([entry(2), entry(2)])).contains("twice"));
    assert!(error(json!([entry(0)])).contains("from 1"));
    assert!(error(json!([{ "list": 1, "cue": "", "level": 1 }])).contains("no cue"));
    for wrong in [
        json!([{ "list": 1, "cue": "c1" }]),
        json!([{ "list": 1, "cue": "c1", "level": 1, "more": 1 }]),
        json!({}),
    ] {
        assert!(error(wrong).starts_with("snapshots: "));
    }
    let alone = json!({ "objects": { "snapshots": {
        "about": { "snapshot-1": { "number": 1, "name": "Gone" } } } } });
    assert!(Show::loads(&alone.to_string()).is_err());
}

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn open(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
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

/// The dimmers of units 1 and 2.
fn dimmers(r: &mut Runner, t: i64) -> (u8, u8) {
    r.tick(t).unwrap();
    // Each unit takes 54 addresses.
    (r.frames()[0][52], r.frames()[0][54 + 52])
}

/// The cue and level of each list, in their order.
fn lists(r: &Runner) -> Vec<(Value, Value)> {
    let view = r.view(1000 * S).unwrap();
    let all = view["lists"].as_array().unwrap().iter();
    all.map(|l| (l["cue"].clone(), l["level"].clone()))
        .collect()
}

fn at(cue: &str, level: f64) -> (Value, Value) {
    (json!(cue), json!(level))
}

fn off(level: f64) -> (Value, Value) {
    (Value::Null, json!(level))
}

/// List 1 has unit 1 at 100 % and 40 %, list 2 has unit 2 at 20 %, and list 3
/// has it at 80 %.
fn three() -> Runner {
    let mut r = open("[]");
    run(
        &mut r,
        0,
        &[
            "f 1",
            "dimmer 100",
            "store 1",
            "dimmer 40",
            "store 2",
            "clear",
            "f 2",
            "list 2 Crowd",
            "dimmer 20",
            "store 1",
            "clear",
            "list 3 Back",
            "dimmer 80",
            "store 1",
            "clear",
            "f none",
            "list 1",
        ],
    );
    r
}

#[test]
fn going_back_gives_the_same_light() {
    let mut r = three();
    run(&mut r, 0, &["g 1", "g 2", "level 50 2"]);
    assert_eq!(dimmers(&mut r, 10 * S), (255, 25));
    let reply = run(&mut r, 10 * S, &["snapshot Opening save"]);
    assert_eq!(reply, "snapshot 1 Opening has 2 cue lists");

    run(&mut r, 10 * S, &["c 2 1", "r 2", "level 100 2", "g 3"]);
    assert_eq!(dimmers(&mut r, 20 * S), (102, 204));
    let reply = run(&mut r, 20 * S, &["snapshot opening"]);
    assert!(reply.starts_with("snapshot 1 Opening. "), "{reply}");
    assert_eq!(dimmers(&mut r, 30 * S), (255, 25));
    // List 3 was not in it, so it is released.
    assert_eq!(lists(&r), [at("1", 100.0), at("1", 50.0), off(100.0)]);

    // With nothing on, and by number.
    run(&mut r, 30 * S, &["r all"]);
    assert_eq!(dimmers(&mut r, 40 * S), (0, 0));
    run(&mut r, 40 * S, &["snapshot 1"]);
    assert_eq!(dimmers(&mut r, 50 * S), (255, 25));
}

#[test]
fn a_list_that_is_in_its_cue_does_not_start_over() {
    let mut r = three();
    run(&mut r, 0, &["time 2 10", "g 1", "snapshot One save", "g 1"]);
    run(&mut r, 20 * S, &["snapshot Two save", "c 1 1"]);
    // Cue 2 fades for 10 s, and is half way.
    run(&mut r, 30 * S, &["snapshot Two"]);
    let half = dimmers(&mut r, 35 * S).0;
    assert!((150..=205).contains(&half), "{half}");
    run(&mut r, 35 * S, &["snapshot Two"]);
    assert_eq!(dimmers(&mut r, 35 * S).0, half);
    assert_eq!(dimmers(&mut r, 40 * S).0, 102);
}

#[test]
fn a_paused_desk_stays_paused_if_no_cue_is_started() {
    let mut r = three();
    run(&mut r, 0, &["g 1", "snapshot One save", "p"]);
    let reply = run(&mut r, 0, &["level 50", "snapshot One"]);
    assert!(reply.contains(", paused"), "{reply}");
    assert_eq!(lists(&r)[0], at("1", 100.0));
}

#[test]
fn what_is_set_by_hand_and_the_masters_are_not_touched() {
    let mut r = three();
    run(&mut r, 0, &["g 1", "snapshot One save", "r all"]);
    run(&mut r, 0, &["f 2", "dimmer 100", "master 50", "tempo 90"]);
    run(&mut r, 0, &["variable size 30", "snapshot One"]);
    assert_eq!(dimmers(&mut r, 10 * S), (128, 128));
    let view = r.view(10 * S).unwrap();
    assert_eq!(view["programmer"], 1);
    assert!(run(&mut r, 10 * S, &["s"]).contains("master at 50%"));
}

#[test]
fn a_snapshot_whose_list_or_cue_is_gone_changes_nothing() {
    for (delete, names) in [
        ("delete list 2", "list 2 Crowd, which was deleted"),
        ("delete cue 1", "cue 1 of list 2 Crowd, which was deleted"),
    ] {
        let mut r = three();
        run(
            &mut r,
            0,
            &["g 1", "g 2", "level 50 2", "snapshot One save"],
        );
        run(&mut r, 0, &["r all", "c 2 1", "g 3", "list 2", delete]);
        let before = (lists(&r), dimmers(&mut r, 10 * S));
        let e = r.command("snapshot One", 10 * S).unwrap_err();
        assert_eq!(
            e,
            format!("snapshot 1 One needs {names}. Nothing was changed")
        );
        assert_eq!((lists(&r), dimmers(&mut r, 20 * S)), before);
        // It can be used again when what was deleted is back.
        run(&mut r, 20 * S, &["restore", "snapshot One"]);
    }
}

#[test]
fn saving_is_one_undo_step_and_off_removes() {
    let mut r = three();
    run(&mut r, 0, &["g 1", "snapshot 4 Opening save"]);
    let first = r.snapshot().snapshots;
    run(&mut r, 0, &["g 2", "snapshot 4 save"]);
    assert_ne!(r.snapshot().snapshots, first);
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.snapshot().snapshots, first);
    run(&mut r, 0, &["undo"]);
    assert!(r.snapshot().snapshots.is_empty());
    run(&mut r, 0, &["redo"]);
    assert_eq!(r.snapshot().snapshots, first);
    // Undo of a save does not touch what plays.
    assert_eq!(lists(&r)[1], at("1", 100.0));

    let reply = run(&mut r, 0, &["snapshot Opening off"]);
    assert_eq!(reply, "snapshot 4 Opening removed");
    assert!(r
        .command("snapshot 4", 0)
        .unwrap_err()
        .contains("no snapshot"));
    assert!(r.command("snapshot 4 off", 0).is_err());
    run(&mut r, 0, &["undo"]);
    assert_eq!(r.snapshot().snapshots, first);
}

#[test]
fn a_name_cannot_be_read_as_a_command() {
    let mut r = three();
    run(&mut r, 0, &["snapshot Lights save"]);
    let before = r.snapshot().snapshots;
    for line in [
        "snapshot All off save",
        "snapshot 2 Night save save",
        "name snapshot 1 All off",
        "snapshot off save",
        "snapshot 5 save save",
        "snapshot 5 Off save",
        "name snapshot 1 save",
        "name snapshot 1 off",
    ] {
        let e = r.command(line, 0).unwrap_err();
        assert!(e.contains("cannot end in"), "{line}: {e}");
    }
    assert_eq!(r.snapshot().snapshots, before);
}

#[test]
fn a_key_and_a_macro_keep_the_snapshot_when_it_gets_another_number() {
    let mut r = three();
    run(&mut r, 0, &["g 1", "snapshot One save"]);
    run(&mut r, 0, &["record", "snapshot 1", "macro Back"]);
    run(&mut r, 0, &["key F5 snapshot one", "key F6 snapshot 1 off"]);
    run(
        &mut r,
        0,
        &["renumber snapshot 1 8", "name snapshot 8 First", "r all"],
    );
    let keys = run(&mut r, 0, &["keys"]);
    let f5 = "F5: snapshot 8 (Go to a snapshot: snapshot 8 First)";
    let f6 = "F6: snapshot 8 off (Remove a snapshot: snapshot 8 First)";
    assert!(keys.contains(f5) && keys.contains(f6), "{keys}");

    let mut r = open(&r.snapshot().dumps());
    run(&mut r, 0, &["run Back"]);
    assert_eq!(lists(&r)[0], at("1", 100.0));
    let reply = run(&mut r, 0, &["snapshot First off"]);
    assert_eq!(
        reply,
        "snapshot 8 First removed. On the key F5, F6. In the macro Back"
    );
}

#[test]
fn a_cue_with_a_tempo_leaves_the_speeds() {
    let mut r = three();
    run(&mut r, 0, &["tempo 1 150", "g 1", "snapshot One save"]);
    run(&mut r, 0, &["r all", "tempo 90", "speedmaster 2 60"]);
    run(&mut r, S, &["snapshot One"]);
    let tempos = |r: &Runner| {
        let all = r.look(S).unwrap().speed_masters;
        (all[0].tempo, all[1].tempo)
    };
    assert_eq!(lists(&r)[0], at("1", 100.0));
    assert_eq!(tempos(&r), (9000, 6000));
    // The cue does set it when it is started in another way.
    run(&mut r, S, &["c 1 1"]);
    assert_eq!(tempos(&r), (15000, 6000));
}

#[test]
fn the_state_lists_the_snapshots_by_id_number_and_name() {
    let mut r = three();
    assert_eq!(r.view(0).unwrap()["snapshots"], json!([]));
    run(&mut r, 0, &["g 1", "snapshot Opening save"]);
    run(&mut r, 0, &["r all", "g 2", "snapshot Finale save"]);

    let show = r.snapshot();
    let id = |name: &str| {
        show.snapshots
            .iter()
            .find(|(_, s)| s.about.name == name)
            .map(|(id, _)| id.clone())
            .unwrap()
    };
    let (opening, finale) = (id("Opening"), id("Finale"));
    let state = r.view(0).unwrap();
    assert_eq!(
        state["snapshots"],
        json!([
            { "id": opening, "number": 1, "name": "Opening" },
            { "id": finale, "number": 2, "name": "Finale" },
        ])
    );

    run(&mut r, 0, &["snapshot Opening off"]);
    let state = r.view(0).unwrap();
    assert_eq!(
        state["snapshots"],
        json!([{ "id": finale, "number": 2, "name": "Finale" }])
    );
}
