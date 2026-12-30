//! Every action in the list can be done as it says. Nothing is sent.

use lumora_desk::actions::{help, is_blank, known, ACTIONS};
use lumora_desk::apps::Right;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{Order, Users};
use lumora_engine::formula::Formula;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const BAR: &str = include_str!("../../profiles/generic-bar-12-rgb.json");

/// A show with something of each kind.
fn show() -> Runner {
    let load = |text| Profile::loads(text).unwrap();
    let types = Types::from([
        ("unit".to_string(), load(PROFILE)),
        ("bar-12-rgb".to_string(), load(BAR)),
    ]);
    let rig = Rig::of_one_type(PATCH, FIXTURES, "unit", types).unwrap();
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    let way = Formula::new("blends/screen", "Screen", "max(under, own)").unwrap();
    r.set_mixes(vec![way.into()]);
    for line in [
        // Two of each, and tagged, so that 2 is always there.
        "f 1 2",
        "group Front",
        "group Back",
        "cyan 100",
        "preset Warm",
        "target Front 0 0 0",
        "target store 1 0 0",
        "tag target 2 slow, blue",
        "clear",
        "f 1 2",
        "cyan 50",
        "preset Cold",
        "store 1",
        "store 2",
        "store 3",
        "clear",
        "undo",
        "delete cue 3",
        "list 2 Song",
        "song add Opening",
        "song add Finale",
        "f 1 2",
        "use 1",
        "store 1",
        "store 2",
        "store 3",
        "time 2 colour 4",
        "priority 8 2 colour",
        "feature store iris",
        "curve store 0 0 100 50",
        "variable store 40",
        "fader linear 2 dimmer",
        "fader linear 2 colour",
        "shift 2 3",
        "in 2 dimmer 50 for 1 2",
        "cuepart 2 2 for 1 2",
        "tag cue 2 slow, blue",
        "tag list 2 slow, blue",
        "tag group 2 slow, blue",
        "tag preset 2 slow, blue",
        "tag cue 1 store",
        "submaster Front",
        "submaster 2 Back",
        "tag master 2 slow, blue",
        "submaster 3 Lists",
        "holds 3 lists",
        "scope 2 add unit 2",
        "scope 2 add group 2",
        "scope 2 add tag 2",
        "scope 3 add list 2",
        "exempt grand add unit 2",
        "exempt grand add group 2",
        "exempt grand add tag 2",
        "exempt blackout add unit 2",
        "exempt blackout add group 2",
        "exempt blackout add tag 2",
        "record",
        "f 1",
        "cyan 30",
        "macro Blue",
        "record",
        "f 2",
        "macro Two",
        "tag macro 2 slow, blue",
        "calendar add 2 Two at 18:00 daily do g",
        "outside store do g",
        "timeline add 2 Two",
        "timeline 2 at 00:00:01:00 do g",
        "timeline 2 marker at 00:00:01:00 Top",
        "snapshot 2 Two save",
        "record",
        "f 1",
        "g",
        "g",
        "f 1 2",
        "wave dimmer 100",
        // For smooth, which is only for steps.
        "steps dimmer 100 0",
        "offset dimmer 10",
        "programmer 2 Blue",
        "cyan 100",
        "programmer 1",
    ] {
        r.command(line, 0).unwrap_or_else(|e| panic!("{line}: {e}"));
    }
    let effect = serde_json::json!({
        "cycle": { "Time": 1_000_000 },
        "seed": "New",
        "kind": { "Relative": {
            "shape": { "points": [{ "x": -10000, "y": 0 }, { "x": 10000, "y": 10000 }] },
            "moves": { "Linear": { "dimmer": 100 } },
        } },
    });
    for name in ["Ramp", "Other"] {
        r.set_effect(name, &effect, 0).unwrap();
    }
    r.command("tag effect 2 slow, blue", 0).unwrap();
    r
}

/// Something that fits a word in capitals.
fn fill(form: &str, blank: &str) -> &'static str {
    match blank {
        "BOOK" if form.starts_with("gel save ") => "Mine",
        "NUMBER" if form.starts_with("gel save ") => "1",
        "BOOK" if form.starts_with("gel import ") => "Mine",
        "NUMBER" if form.starts_with("gel import ") => "1",
        "FILE" if form.starts_with("gel import ") => {
            concat!(env!("CARGO_TARGET_TMPDIR"), "/actions-import-gel.csv")
        }
        "FILE" if form.starts_with("emitter ") => {
            concat!(env!("CARGO_TARGET_TMPDIR"), "/actions-import-emitter.csv")
        }
        "ATTRIBUTE" if form.starts_with("emitter ") => "red",
        "TYPE" if form.starts_with("emitter ") => "bar-12-rgb",
        "measured|manufacturer|estimated" => "measured",
        "BOOK" => "Examples",
        "PERCENT" if form.starts_with("gel ") => "30",
        "NUMBER" if form.starts_with("gel ") => "EX1",
        "LIST" | "CUE" | "PRESET" | "NUMBER" | "OLD" | "MACRO" | "SNAPSHOT" | "UNIT" => "2",
        "MASTER" if form.contains(" list LIST") => "3",
        "MASTER" | "WHICH" => "2",
        "OTHER" => "1",
        "PARTS" => "dimmer colour",
        "PERCENT" => "50",
        "EXPRESSION" => "2 * 20",
        "UNITS" if form.contains("TYPE") => "31 thru 32",
        "UNITS" => "1 thru 2",
        "X" | "Y" | "Z" | "RX" | "RY" | "RZ" => "2",
        "ATTRIBUTE" if form.contains("DEGREES") => "pan",
        "ATTRIBUTE" if form.contains("KELVIN") => "cto",
        "RADIUS" => "2",
        "DEGREES" => "45deg",
        "KELVIN" => "4000K",
        "AMOUNT" => "-10",
        "PROGRAMMER" => "2",
        "USER" => "Kim",
        "GROUP" => "2",
        "FAMILY" => "colour",
        "MODE" => "absolute",
        "TO" => "9.1",
        "PRIORITY" => "7",
        "ATTRIBUTE" => "dimmer",
        "CURVE" => "smooth",
        "POINTS" if form.contains(" shape ") => "-100,0 0,100 100,0",
        "POINTS" => "0 0 50 20 100 100",
        "ATTRIBUTES" => "dimmer zoom",
        "PART" => "colour",
        "BPM" => "100",
        "SECONDS" if form.starts_with("timecode ") => "5",
        "UP" | "DOWN" | "DELAY" | "SECONDS" => "1.5",
        "LEVEL" => "7",
        "NAME" | "TEXT" | "TAG" | "WORD" | "VARIABLE" => "store",
        "GAIN" => "12",
        "TAGS" => "slow, blue",
        "FREE" => "8",
        "COLOUR" => "3",
        "DELETED" => "1",
        "TYPE" => "bar-12-rgb",
        "ADDRESS" => "9.1",
        "UNIVERSES" => "1",
        "UNIVERSE" => "5",
        "IP" | "CARD" => "127.0.0.1",
        "FILE" if form.starts_with("outside ") => "events.ics",
        "FILE" => "shows/x.json",
        "VERSION" => "1",
        "STEP" => "1",
        "WAY" => "blends/screen",
        "KEY" => "T",
        "WHEN" => "sunset -30m daily",
        "TIME" => "00:00:10:00",
        "EVENT" | "MARKER" => "1",
        "COUNT" => "2",
        "TRACK" => "2",
        "RATE" => "25",
        "OFFSET" => "00:00:10:00",
        "LATITUDE" => "55",
        "LONGITUDE" => "12",
        "INPUT" => "cc:1:1",
        "COMMAND" => "g 2",
        "PLUGIN" | "APP" => "mine",
        "PORT" => "9000",
        "URL" => "https://calendar.invalid/made-up.ics",
        other => panic!("nothing for {other} in {form}"),
    }
}

/// All ways to write it: with and without what can be left out, and with each
/// of the words to choose from.
fn ways(form: &str) -> Vec<String> {
    if let Some(open) = form.find('[') {
        let mut deep = 0;
        let close = form[open..].char_indices().find(|(_, c)| {
            deep += i32::from(*c == '[') - i32::from(*c == ']');
            deep == 0
        });
        let close = open + close.unwrap().0;
        let (before, after) = (&form[..open], &form[close + 1..]);
        let without = format!("{}{after}", before.trim_end());
        let with = format!("{before}{}{after}", &form[open + 1..close]);
        return [ways(&without), ways(&with)].concat();
    }
    let mut all = vec![String::new()];
    for word in form.split(' ') {
        let words: Vec<&str> = word.split('|').collect();
        all = all
            .iter()
            .flat_map(|start| words.iter().map(move |w| format!("{start} {w}")))
            .collect();
    }
    all.iter().map(|w| w.trim().to_string()).collect()
}

#[test]
fn every_action_can_be_done_as_it_says() {
    for action in ACTIONS {
        for way in ways(action.form) {
            let words = way.split(' ').map(|w| match is_blank(w) {
                true => fill(action.form, w),
                false => w,
            });
            let line = words.collect::<Vec<_>>().join(" ");
            let mut r = show();
            if action.word().starts_with("group-reference-") {
                // Both fixtures have the same direct stored value in a simple
                // cue, without timing parts or an earlier fixed override.
                for setup in ["list 12 Convert", "clear", "f 1 2", "cyan 50", "store 2"] {
                    r.command(setup, 0).unwrap();
                }
            }
            if action.word().starts_with("palette-") {
                for setup in [
                    "clear",
                    "f 1 2",
                    "cyan 80",
                    "Store Palette Color 2",
                    "palette-tag Color 2 slow, blue",
                    "clear",
                    "f 1 2",
                    "cyan 50",
                ] {
                    r.command(setup, 0).unwrap();
                }
            }
            if line == "cells" {
                for line in ["patch 31 bar-12-rgb 9.1", "f 31"] {
                    r.command(line, 0).unwrap();
                }
            }
            // It brings back what was stepped through.
            if action.form == "select all of them" {
                for line in ["f 1 2", "f next"] {
                    r.command(line, 0).unwrap();
                }
            }
            // A gel is for lamps that mix colours, and needs a book.
            if action.word() == "gel" {
                for line in ["patch 31 bar-12-rgb 9.1", "f 31"] {
                    r.command(line, 0).unwrap();
                }
                let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("actions-gel");
                std::fs::create_dir_all(home.join("colour/books")).unwrap();
                let book = include_str!("../../gels/examples.json");
                std::fs::write(home.join("colour/books/examples.json"), book).unwrap();
                r.follow_colours(Some(&home.join("show.json")));
                // The fader is for a filter that is applied.
                if action.form.contains(" blend ") {
                    r.command("gel Examples EX1", 0).unwrap();
                }
            }
            // An import needs files, and a show with no data of that yet.
            if line.starts_with("gel import") || action.word() == "emitter" {
                let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
                let home = tmp.join("actions-import");
                let _ = std::fs::remove_dir_all(&home);
                for (file, column) in [("gel", "transmission (0-1)"), ("emitter", "power (W/nm)")] {
                    let text = format!("wavelength (nm),{column}\n400,0.5\n700,1\n");
                    let path = tmp.join(format!("actions-import-{file}.csv"));
                    std::fs::write(path, text).unwrap();
                }
                r.follow_colours(Some(&home.join("show.json")));
            }
            // The Gels part needs a book with what is named.
            if action.word() == "gels" {
                let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("actions-gels");
                std::fs::create_dir_all(home.join("colour/books")).unwrap();
                let last = line.split(' ').next_back().unwrap();
                let book = serde_json::json!({"revision": 1, "name": last, "filters": [
                    {"number": last, "name": "made up", "source": "made up for a test"},
                ]});
                std::fs::write(home.join("colour/books/one.json"), book.to_string()).unwrap();
                r.follow_colours(Some(&home.join("show.json")));
            }
            // A link is kept beside the users, by the id of the show.
            if line.starts_with("outside link") {
                let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("actions-link");
                r.set_users(lumora_desk::users::Users::open(&home).0);
                r.set_id("actions");
            }
            // A unit is turned where it hangs, and a spread by place needs it too.
            let by_place = action.form.contains(" along ") || action.form.contains(" from X");
            if action.word() == "turn" || action.word() == "spread" && by_place {
                r.command("place 1 thru 2 0 0 6", 0).unwrap();
            }
            // Only a follow that runs can go by another variable.
            if action.form == "follow [ATTRIBUTE] by NAME" {
                let name = line.split(' ').next_back().unwrap();
                r.command(&format!("follow dimmer 50 {name}"), 0).unwrap();
            }
            // Only a library effect that is on the units can be changed.
            if ["effect size PERCENT", "effect rate PERCENT", "effect off"].contains(&action.form) {
                r.command("effect 2", 0).unwrap();
            }
            // Some things are only in one kind of effect, so 2 is made that.
            let form = action.form;
            let parts = form.starts_with("effect NUMBER action");
            let kind = if parts {
                Some("absolute dimmer")
            } else if form.starts_with("effect NUMBER step")
                || form.contains("set build")
                || form.contains("set negative")
            {
                Some("step dimmer")
            } else if form.starts_with("effect NUMBER add") {
                Some("random pan")
            } else if form.contains("set ATTRIBUTE") || form.starts_with("effect NUMBER remove") {
                Some("random dimmer pan")
            } else if form.contains("set shape circle") {
                Some("focus")
            } else {
                None
            };
            if let Some(kind) = kind {
                r.command("delete effect 2", 0).unwrap();
                r.command(&format!("effect 2 new {kind}"), 0).unwrap();
            }
            // One of three can lose one.
            if parts {
                r.command("effect 2 action 1 insert", 0).unwrap();
            }
            // take is for what is set by hand.
            if form.ends_with("take") {
                r.command("dimmer 50", 0).unwrap();
            }
            // Only one that goes by beats follows a speed master.
            if form.ends_with("set master NUMBER") {
                r.command("effect 2 set beats 4", 0).unwrap();
            }
            if form.ends_with("set ATTRIBUTE master NUMBER") {
                r.command("effect 2 set dimmer beats 4", 0).unwrap();
            }
            // And one can only be made new if none has the name.
            if action.form == "variable NAME new" {
                let name = line.split(' ').nth(1).unwrap();
                r.command(&format!("variable {name} off"), 0).unwrap();
            }
            // It gives to a user that there is.
            if action.form.starts_with("programmer give") {
                let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("actions-give");
                std::fs::create_dir_all(&home).unwrap();
                let (users, _) = Users::open(&home);
                // It can be there from the last run.
                let _ = users.order(Order::Add("Kim".into(), Right::Change));
                r.set_users(users);
            }
            // Only a user that there is can be limited.
            if action.form.starts_with("user NAME ") {
                let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("actions-limit");
                std::fs::create_dir_all(&home).unwrap();
                let (users, _) = Users::open(&home);
                // It can be there from the last run.
                let _ = users.order(Order::Add("store".into(), Right::Change));
                r.set_users(users);
            }
            // These ask about a show that is not saved.
            if ["open", "new", "earlier", "q"].contains(&action.word()) {
                r.saved();
            }
            if line == "record" {
                r.command("record off", 0).unwrap();
            }
            // Only a recording that runs can end.
            if action.form == "timeline NUMBER record off" {
                r.command("timeline 2 record", 0).unwrap();
            }
            // A master that has the name which is filled in.
            if action.form == "map INPUT master [NAME]" {
                r.command("name master 2 store", 0).unwrap();
            }
            // Only a button can be let go, and only what is there taken away.
            if ["map INPUT let go COMMAND", "map INPUT off"].contains(&action.form) {
                r.command("map cc:1:1 do g", 0).unwrap();
            }
            // Nothing is before the first song.
            if line == "song back" {
                r.command("song go 2", 0).unwrap();
            }
            if line == "redo" {
                r.command("undo", 0).unwrap();
            }
            if let Err(e) = r.command(&line, 0) {
                panic!("{}: {line}: {e}", action.form);
            }
        }
    }
}

#[test]
fn what_is_not_in_the_list_is_refused() {
    let mut r = show();
    for word in ["fly", "backwards", "STORE"] {
        assert!(!known(word));
        let e = r.command(word, 0).unwrap_err();
        assert_eq!(
            e,
            format!("unknown command {word}. help shows what there is")
        );
    }
    // First, so that nothing can stand in the way. They must be here as well.
    assert!(known("blackout") && known("master"));
    // What units can do is not in the list by name.
    assert!(r.command("cyan 20", 0).is_ok());
}

#[test]
fn the_help_is_made_of_the_list() {
    let mut r = show();
    let Ok(Reply::Text(all)) = r.command("help", 0) else {
        panic!("no help");
    };
    assert!(ACTIONS.iter().all(|a| all.contains(a.form)));
    let one = help("store").unwrap();
    assert_eq!(
        one,
        "  store CUE: Store a cue\n  \
         store CUE only: Store a cue, and leave those after it as they are\n  \
         store CUE to CUE: Store a cue, and let it go on to another at most\n  \
         it takes the values set by hand. only, track or to CUE at the end says how far the change goes on"
    );
    assert!(help("fly").is_err());
    let e = r.command("store", 0).unwrap_err();
    assert_eq!(e, format!("wrong use of store\n{one}"));
}

#[test]
fn the_page_knows_what_to_fill_in() {
    let find = |form: &str| ACTIONS.iter().find(|a| a.form == form).unwrap();
    let a = find("time CUE UP [DOWN [DELAY]]");
    assert_eq!((a.start(), a.asks()), ("time", true));
    let a = find("name cue|list|group|preset|macro|master NUMBER NAME");
    assert_eq!((a.start(), a.asks()), ("name", true));
    let a = find("g [LIST]");
    assert_eq!((a.start(), a.asks()), ("g", false));
    let a = find("ATTRIBUTE PERCENT");
    assert_eq!((a.start(), a.asks()), ("", true));
    let a = find("f all");
    assert_eq!((a.start(), a.asks()), ("f all", false));
}
