//! What the keys of the keyboard do. Nothing is sent.

use lumora_desk::runner::{Reply, Runner};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn open(show: &str) -> Result<Runner, String> {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0)
}

fn say(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn error(r: &mut Runner, line: &str) -> String {
    r.command(line, 0).unwrap_err()
}

fn show() -> Runner {
    let mut r = open("[]").unwrap();
    for line in [
        "f 1",
        "group Front",
        "cyan 100",
        "preset Warm",
        "store 1",
        "store 2",
        "name 2 Night",
        "clear",
        "list 2 Song",
        "f 1",
        "use 1",
        "store 1",
        "clear",
        "list 1",
    ] {
        say(&mut r, line);
    }
    r
}

/// The command of a key now.
fn line(r: &Runner, key: &str) -> Option<String> {
    let view = r.view(0).unwrap();
    let keys = view["keys"].as_array().unwrap();
    let found = keys.iter().find(|k| k["key"] == key).unwrap();
    found["line"].as_str().map(str::to_string)
}

#[test]
fn keys_go_on_working_with_other_numbers_and_names() {
    let mut r = show();
    let reply = say(&mut r, "key f5 c 2");
    assert_eq!(reply, "F5 is for: Start a cue: cue 2 Night in list 1");
    say(&mut r, "key F6 g song");
    say(&mut r, "key F7 use warm");
    say(&mut r, "key shift+a f Front");
    say(&mut r, "key F8 cyan 20");
    for line in [
        "renumber cue 2 7",
        "renumber list 1 9",
        "renumber list 2 1",
        "renumber preset 1 4",
        "renumber group 1 3",
        "name group 3 Back",
    ] {
        say(&mut r, line);
    }
    let mut r = open(&r.snapshot().dumps()).unwrap();
    for (key, is) in [
        ("F5", "c 7 9"),
        ("F6", "g 1"),
        ("F7", "use 4"),
        ("Shift+A", "f group 3"),
        ("F8", "cyan 20"),
        ("T", "tap"),
    ] {
        assert_eq!(line(&r, key).as_deref(), Some(is));
    }
    for key in ["F5", "F6", "Shift+A", "F7", "F8"] {
        let line = line(&r, key).unwrap();
        say(&mut r, &line);
    }
    assert!(say(&mut r, "uses preset 4").ends_with(". On the key F7"));
    assert!(say(&mut r, "keys").contains("F5: c 7 9 (Start a cue: cue 7 Night in list 9)"));
}

#[test]
fn a_key_for_what_was_deleted_works_again_when_it_is_back() {
    let mut r = show();
    say(&mut r, "key F5 c 2");
    say(&mut r, "delete cue 2");
    assert_eq!(line(&r, "F5"), None);
    assert!(say(&mut r, "keys").contains("F5: what it is for was deleted"));
    let mut r = open(&r.snapshot().dumps()).unwrap();
    say(&mut r, "restore");
    assert_eq!(line(&r, "F5").as_deref(), Some("c 2 1"));
}

#[test]
fn keys_can_be_changed_and_taken_away() {
    let mut r = show();
    let before = r.snapshot().dumps();
    assert!(!before.contains("\"keys\""), "older versions can read it");
    assert_eq!(
        say(&mut r, "key t g"),
        "T is for: Go: start the next cue. It was for: Tap the tempo"
    );
    say(&mut r, "undo");
    assert_eq!(r.snapshot().dumps(), before);
    say(&mut r, "key T off");
    say(&mut r, "key Shift+T off");
    let mut r = open(&r.snapshot().dumps()).unwrap();
    assert_eq!(say(&mut r, "keys"), "no key does anything");
    for (line, why) in [
        ("key F5 fly", "there is no action"),
        ("key F5 key F6 g", "there is no action"),
        ("key F5 off", "does nothing"),
        ("key F5 g 7", "no list 7"),
        ("key F5 c 9", "no cue 9"),
        ("key Escape g", "not a key"),
        ("key Cmd+K g", "is used by"),
        ("key F5", "wrong use"),
    ] {
        assert!(error(&mut r, line).contains(why), "{line}");
    }
    let bad = r#"{"cues":[],"groups":{},"presets":{},"keys":{"f5":[{"text":"g"}]}}"#;
    assert!(open(bad).is_err());
}

#[test]
fn a_new_show_has_the_keys_that_mean_something_there() {
    let mut r = show();
    for line in ["key F5 c 2", "key F6 f front", "key F7 g"] {
        say(&mut r, line);
    }
    let keys = |lamps| r.blank(lamps).keys.0.into_keys().collect::<Vec<_>>();
    assert_eq!(keys(false), ["F7", "Shift+T", "T"]);
    assert_eq!(keys(true), ["F6", "F7", "Shift+T", "T"]);
}

#[test]
fn program_key_switch_is_reserved() {
    assert!(lumora_desk::keys::name("F12").is_err());
    let mut r = show();
    assert!(error(&mut r, "key F12 tap").contains("used"));
}

/// The layouts of the Keyboard part and the program keys.
fn layouts() -> serde_json::Map<String, serde_json::Value> {
    let script = include_str!("../ui/keyboard.js");
    let (_, from) = script.split_once("// layouts: begin").unwrap();
    let (block, _) = from.split_once("// layouts: end").unwrap();
    let json = block.trim().strip_prefix("const LAYOUTS = ").unwrap();
    serde_json::from_str(json.strip_suffix(';').unwrap()).unwrap()
}

/// The entries of a layout: the key, what is on it and the word.
fn entries(layout: &serde_json::Value) -> Vec<Vec<&str>> {
    let rows = ["main", "more"].map(|part| layout[part].as_array().unwrap());
    let all = rows
        .into_iter()
        .flatten()
        .flat_map(|row| row.as_array().unwrap());
    all.map(|e| {
        let parts = e.as_array().unwrap();
        parts.iter().map(|p| p.as_str().unwrap()).collect()
    })
    .collect()
}

/// A line with each word of a layout.
const LINES: [(&str, &str); 56] = [
    ("Copy To", "Copy Cue 1 To 5"),
    ("run", "run 1"),
    ("master", "master 1 50"),
    ("block", "block 1"),
    ("delete", "delete cue 2"),
    ("stop", "stop"),
    ("capture", "capture"),
    ("Clear", "clear"),
    ("Fixture", "Fixture 1"),
    ("Chan", "Chan 1"),
    ("Channel", "Channel 1"),
    ("Group", "Group 1 At 50"),
    ("Thru", "Fixture 1 Thru 2"),
    ("Plus", "Fixture 1 Plus 2"),
    ("Minus", "Fixture 1 Thru 2 Minus 2"),
    ("Next", "Next"),
    ("Last", "Last"),
    ("Previous", "Previous"),
    ("At", "At 50"),
    ("Intensity", "Intensity 50"),
    ("Color", "Color 1"),
    ("Position", "Position 1"),
    ("Beam", "Beam 1"),
    ("Preset", "Preset 1"),
    ("Effect", "Effect 1"),
    ("Store", "Store Cue 5"),
    ("Record", "Record Cue 5"),
    ("Cue", "Cue 1 Fade 2"),
    ("Update", "Update"),
    ("Fade", "Cue 1 Fade 2"),
    ("Delay", "Cue 1 Delay 2"),
    ("Undo", "Undo"),
    ("Oops", "Oops"),
    ("Highlight", "Highlight"),
    ("Remdim", "Remdim"),
    ("Sneak", "Sneak"),
    ("Home", "Home"),
    ("Copy", "Copy Cue 1 To 5"),
    ("To", "Copy Cue 1 To 5"),
    ("Full", "Full"),
    ("Out", "Out"),
    ("Track", "Store Cue 5 Track"),
    ("Only", "Store Cue 5 Only"),
    ("All", "Fixture All"),
    ("None", "Fixture None"),
    ("Select Last", "Select Last"),
    ("Select Active", "Select Active"),
    ("Select All Of Them", "Select All Of Them"),
    ("IP", "IP 1"),
    ("FP", "FP 1"),
    ("CP", "CP 1"),
    ("BP", "BP 1"),
    ("+%", "+%"),
    ("-%", "-%"),
    ("Cue Only", "Record Cue 5 Cue Only"),
    ("Go To Cue", "Go To Cue 1"),
];
const MORE_LINES: [(&str, &str); 9] = [
    ("Go", "Go"),
    ("Go+", "Go+"),
    ("Go-", "Go-"),
    ("Back", "Back"),
    ("Goto", "Goto 1"),
    ("Pause", "Pause"),
    ("Off", "Off"),
    ("Palette", "Store Palette Color 1"),
    ("Reference", "Group 1 Reference"),
];
/// `Mode Absolute` comes after a palette.
const MODE: &str = "Palette Color 1 Mode Absolute";

/// What ETC lists in "Eos Windows and macOS Keyboard Shortcuts", in the column
/// for Windows, for what Lumora has: the key and the word, with the name in the
/// list behind.
const EOS: [(&str, &str); 42] = [
    ("G", "Group"),                // Group
    ("T", "Thru"),                 // Thru
    ("=", "Plus"),                 // + (Plus)
    ("-", "Minus"),                // - (Minus)
    ("PageUp", "Last"),            // Last
    ("PageDown", "Next"),          // Next
    ("C", "Copy To"),              // Copy To
    ("A", "At"),                   // At
    ("F", "Full"),                 // Full
    ("O", "Out"),                  // Out
    ("H", "Remdim"),               // Rem Dim
    ("\\", "Highlight"),           // Highlight
    ("N", "Sneak"),                // Sneak
    ("Home", "Home"),              // Home
    ("Space", "Go"),               // Go
    ("Q", "Cue"),                  // Cue
    ("X", "Cue Only"),             // Cue Only / Track
    ("R", "Record"),               // Record
    ("U", "Update"),               // Update
    ("I", "Fade"),                 // Time
    ("D", "Delay"),                // Delay
    ("Backspace", "Clear"),        // Clear
    ("Shift+Backspace", "Escape"), // Clear Command Line
    ("M", "run"),                  // Macro
    ("S", "master"),               // Submaster
    ("B", "block"),                // Block
    ("Delete", "delete"),          // Delete
    ("Ctrl+X", "Undo"),            // Undo
    ("Alt+L", "Select Last"),      // Select Last, Control+L in the list
    ("Ctrl+A", "Select Active"),   // Select Active
    ("Shift+=", "+%"),             // +% (Plus Percent)
    ("Shift+-", "-%"),             // -% (Minus Percent)
    ("Alt+I", "IP"),               // Intensity Palette
    ("Alt+F", "FP"),               // Focus Palette
    ("Alt+C", "CP"),               // Color Palette
    ("Alt+B", "BP"),               // Beam Palette
    ("Alt+P", "Preset"),           // Preset
    ("Alt+E", "Effect"),           // Effect
    ("Ctrl+G", "Go To Cue"),       // Go To Cue
    ("Ctrl+Space", "Back"),        // Stop / Back
    ("Alt+Shift+E", "stop"),       // Stop Effect
    ("Ctrl+Alt+P", "capture"),     // Capture
];
/// The browser has Control+L for itself.
const EOS_KEPT: (&str, &str) = ("Alt+L", "Ctrl+L");
/// Recall From, Trace, Mark, Label, Part, Fader Page, Fan, About, Shift, Patch,
/// Filter, the slash and Workspace: what these do is not done by a key here.
const EOS_IDLE: [&str; 14] = [
    "E", "J", "K", "L", "P", "V", "W", "Y", "Z", ";", "'", "/", "[", "]",
];

#[test]
fn the_eos_layout_has_the_keys_of_the_manual() {
    let layouts = layouts();
    let eos = &layouts["eos"];
    let found: std::collections::BTreeSet<_> = entries(eos)
        .iter()
        .map(|e| (e[0], e[e.len() - 1]))
        .collect();
    assert_eq!(found, EOS.into_iter().collect());
    assert_eq!(eos["kept"], serde_json::json!({ EOS_KEPT.0: EOS_KEPT.1 }));
    assert_eq!(eos["idle"], serde_json::json!(EOS_IDLE));
    assert_eq!(eos["also"], serde_json::json!({ "@": "At", "*": "At" }));
    // A number alone is a channel.
    assert_eq!(eos["numbers"], "Chan");
}

/// So that each of the lines has what it works on.
const READY: [&str; 19] = [
    "g",
    "g",
    "f all",
    "dimmer 50",
    "cyan 30",
    "pan 30",
    "zoom 80",
    "store 3",
    "Store Palette Intensity 1",
    "Store Palette Color 1",
    "Store Palette Position 1",
    "Store Palette Beam 1",
    "effect 1 new focus",
    "effect 1",
    "record",
    "dimmer 50",
    "macro 1 Test",
    "submaster House",
    "next",
];

#[test]
fn each_layout_names_words_that_exist_and_has_no_key_twice() {
    let layouts = layouts();
    assert_eq!(layouts.keys().collect::<Vec<_>>(), ["eos", "lumora", "ma3"]);
    for (name, layout) in &layouts {
        let mut keys = std::collections::BTreeSet::new();
        for entry in entries(layout) {
            let (key, word) = (entry[0], entry[entry.len() - 1]);
            assert!(keys.insert(key), "{name}: {key} twice");
            // It takes the line away, and sends none.
            if word == "Escape" {
                continue;
            }
            let line = match word {
                "Mode" | "Absolute" => MODE,
                _ => {
                    let mut all = LINES.iter().chain(&MORE_LINES);
                    let found = all.find(|(w, _)| *w == word);
                    found.unwrap_or_else(|| panic!("{name}: no word {word}")).1
                }
            };
            // The line has the word in it, and the desk does it.
            let has = |line: &str| {
                let words: Vec<&str> = line.split(' ').collect();
                let word: Vec<&str> = word.split(' ').collect();
                words
                    .windows(word.len())
                    .any(|w| w.iter().zip(&word).all(|(a, b)| a.eq_ignore_ascii_case(b)))
            };
            // `Copy To` is one key of Eos for two words.
            let there = match word {
                "Copy To" => line.starts_with("Copy ") && line.contains(" To "),
                _ => has(line),
            };
            assert!(there, "{name}: {line} is without {word}");
            let mut r = show();
            for before in READY {
                say(&mut r, before);
            }
            if let Err(e) = r.command(line, 0) {
                panic!("{name}: {line}: {e}");
            }
        }
        for key in layout["kept"].as_object().into_iter().flatten() {
            assert!(keys.contains(&**key.0), "{name}: {}", key.0);
        }
    }
}

#[test]
fn the_state_tells_whether_highlight_and_remdim_are_on() {
    let mut r = show();
    for (line, high, rem) in [
        ("Highlight", true, false),
        ("Remdim", true, true),
        ("highlight off", false, true),
    ] {
        say(&mut r, line);
        let view = r.view(0).unwrap();
        assert_eq!(
            (view["highlight"] == true, view["remdim"] == true),
            (high, rem)
        );
    }
}
