//! Snapshots in the show file.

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
