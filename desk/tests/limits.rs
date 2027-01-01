//! What a user with limits may change. Nothing is sent.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use lumora_desk::actions::{Kind, ACTIONS};
use lumora_desk::apps::Right;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::users::{order, Users};
use lumora_engine::wire::{TempoSource, Timing};
use serde_json::{json, Map, Value};

/// A small head with all that the commands here name, so that the many runs of
/// them are quick.
const PROFILE: &str = r#"{"manufacturer": "Test", "model": "head", "mode": "test", "channels": 7,
  "inverted": ["cyan", "magenta", "yellow"],
  "attributes": [
    {"name": "pan", "coarse": 1, "fine": null, "default": 32768,
     "physical": {"from": -270, "to": 270, "unit": "deg"}},
    {"name": "tilt", "coarse": 2, "fine": null, "default": 32768,
     "physical": {"from": -135, "to": 135, "unit": "deg"}},
    {"name": "dimmer", "coarse": 3, "fine": null, "default": 0},
    {"name": "cyan", "coarse": 4, "fine": null, "default": 0},
    {"name": "magenta", "coarse": 5, "fine": null, "default": 0},
    {"name": "yellow", "coarse": 6, "fine": null, "default": 0},
    {"name": "cto", "coarse": 7, "fine": null, "default": 0,
     "physical": {"from": 6700, "to": 3000, "unit": "K"}}
  ]}"#;
/// Units 1 to 9: theirs, others and one that nothing has set.
const UNITS: u64 = 9;

fn load() -> Runner {
    load_show("[]")
}

fn load_show(show: &str) -> Runner {
    let id = |n| format!("iforte-ltx-{n:02}");
    let patch: Vec<Value> = (1..=UNITS)
        .map(|n| json!({"fixture": id(n), "universe": 1, "address": 7 * n - 6, "channels": 7}))
        .collect();
    let fixtures: Map<String, Value> = (1..=UNITS).map(|n| (id(n), json!(n))).collect();
    let (patch, fixtures) = (json!(patch).to_string(), json!(fixtures).to_string());
    let mut r = Runner::load(&patch, &fixtures, PROFILE, show, 0).unwrap();
    assert!(r.follow_colours(Some(&book().join("show.json"))).is_empty());
    r
}

/// A folder with the example gel book, written once for all tests.
fn book() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let dir = home("gels");
        std::fs::create_dir_all(dir.join("colour/books")).unwrap();
        let book = include_str!("../../gels/examples.json");
        std::fs::write(dir.join("colour/books/examples.json"), book).unwrap();
        dir
    })
}

/// In each of the three tests of every command.
const THREADS: usize = 4;

/// When the output is looked at, so that effects are somewhere in a cycle.
const LATER: i64 = 50_300_000;

/// What the person at the computer has made.
const SETUP: &[&str] = &[
    "f 1 thru 4",
    "dimmer 10",
    "group 1 Front",
    "f 5 thru 8",
    "group 2 Back",
    "clear",
    "f 1 thru 8",
    "dimmer 40",
    "cyan 20",
    "pan 55",
    "preset 1 Wide",
    "store 1",
    "dimmer 60",
    "store 2",
    "clear",
    "f 1 thru 4",
    "pan 60",
    "preset 2 Own as selective",
    "clear",
    "list 2 Side",
    "f 5 thru 8",
    "dimmer 70",
    "cyan 30",
    "store 1",
    "dimmer 80",
    "store 2",
    "clear",
    "list 3 Mine",
    "f 1 thru 4",
    "dimmer 30",
    "cyan 40",
    "store 1",
    "dimmer 35",
    "store 2",
    "clear",
    "list 1",
    "effect 1 new step dimmer",
    "variable side 50",
    "submaster 1 Back",
    "feature look cyan magenta",
    "curve soft 0 0 50 20 100 100",
    "target mid 0 0 0",
    "record",
    "f 1 thru 8",
    "dimmer 90",
    "macro 1 Whole",
    "record",
    "f 1",
    "cyan 70",
    "macro 2 Small",
    "record",
    "f 1",
    "cyan 71",
    "wait 1",
    "f 5",
    "cyan 72",
    "macro 3 Later",
    "clear",
    "g 1",
    "g 2",
    "g 3",
    "snapshot 1 Now save",
    "c 2 2",
    "snapshot 2 Other save",
    "c 1 2",
    "song add One",
    "song add Two",
    "song 1 do c 2 2",
    "song 2 do run Whole",
    "calendar add Doors at 18:00 daily do g",
    "timeline add Set",
    "timeline 1 at 00:00:01:00 do g",
    "timeline 1 marker at 00:00:01:00 Top",
    "f 5 thru 8",
    "dimmer 22",
];

/// A line for each form of the kinds that change something.
const LINES: &[(&str, &[&str])] = &[
    (
        "backup take [anyway]",
        &["backup take", "backup take anyway"],
    ),
    (
        "send CARD [CARD]",
        &["send 127.0.0.1", "send 127.0.0.1 127.0.0.1"],
    ),
    ("send off", &["send off"]),
    ("yes", &["yes"]),
    ("main take [anyway]", &["main take", "main take anyway"]),
    (
        "network 1|2 on|off",
        &["network 1 off", "network 2 off", "network 1 on"],
    ),
    ("g [LIST]", &["g", "g 1", "g 2", "g 3", ""]),
    ("b [LIST]", &["b", "b 2", "b 3"]),
    ("c CUE [LIST]", &["c 2", "c 2 2", "c 2 3"]),
    ("p", &["p"]),
    ("r [LIST]", &["r", "r 2", "r 3"]),
    ("r all", &["r all"]),
    (
        "level PERCENT [LIST]",
        &["level 10", "level 10 2", "level 10 3"],
    ),
    ("run MACRO", &["run Whole", "run Small", "run Later"]),
    ("song go NUMBER", &["song go 1", "song go 2"]),
    ("song next", &["song next"]),
    ("song back", &["song back"]),
    ("halt [MACRO]", &["halt"]),
    ("snapshot SNAPSHOT", &["snapshot 1", "snapshot 2"]),
    ("master PERCENT", &["master 10"]),
    ("master MASTER PERCENT", &["master Back 10"]),
    ("blackout [on|off]", &["blackout on", "blackout"]),
    ("freeze [on|off]", &["freeze on"]),
    ("ATTRIBUTE PERCENT", &["dimmer 77", "cyan 77", "pan 77"]),
    ("ATTRIBUTE PERCENT thru PERCENT", &["dimmer 1 thru 99"]),
    ("ATTRIBUTE DEGREES", &["pan 45deg"]),
    ("ATTRIBUTE KELVIN", &["cto 4000K"]),
    ("ATTRIBUTE dmx NUMBER", &["dimmer dmx 200"]),
    ("ATTRIBUTE by AMOUNT", &["dimmer by 10", "cyan by 10"]),
    ("offset ATTRIBUTE AMOUNT", &["offset dimmer 10"]),
    ("offset [ATTRIBUTE] off", &["offset off"]),
    ("clear", &["clear"]),
    ("home [ATTRIBUTE]", &["home", "home dimmer", "home cyan"]),
    ("sneak [SECONDS]", &["sneak", "sneak 1"]),
    (
        "highlight [on|off]",
        &["highlight", "highlight on", "highlight off"],
    ),
    ("remdim [on|off]", &["remdim", "remdim on", "remdim off"]),
    ("select all of them", &["select all of them"]),
    ("gel BOOK NUMBER", &["gel Examples EX1", "gel Examples EX3"]),
    ("gel check BOOK NUMBER", &["gel check Examples EX1"]),
    ("gel blend PERCENT", &["gel blend 30"]),
    ("capture", &["capture"]),
    ("aim UNITS at X Y Z", &["aim 1 at 0 0 0", "aim 5 at 0 0 0"]),
    ("aim UNITS at target NAME", &["aim 5 at target mid"]),
    (
        "programmer NUMBER [NAME]",
        &["programmer 1", "programmer 1 Mine"],
    ),
    ("programmer new [NAME]", &["programmer new X"]),
    ("programmer copy PROGRAMMER [NAME]", &["programmer copy 1"]),
    (
        "programmer merge PROGRAMMER",
        &["programmer merge 1", "programmer merge Kim"],
    ),
    (
        "programmer give PROGRAMMER USER",
        &["programmer give 1 Kim", "programmer give 1 Ann"],
    ),
    (
        "programmer only PROGRAMMER [SECONDS]",
        &["programmer only 1"],
    ),
    (
        "programmer on|pause PROGRAMMER [SECONDS]",
        &["programmer pause 1", "programmer pause Kim"],
    ),
    (
        "programmer priority PROGRAMMER PRIORITY",
        &["programmer priority 1 9"],
    ),
    ("programmer delete PROGRAMMER", &["programmer delete 1"]),
    ("undo", &["undo"]),
    ("undo all", &["undo all"]),
    ("redo", &["redo"]),
    ("group-save NUMBER", &["Store Group 1", "Store Group 9"]),
    ("preset-save NUMBER", &["Store Preset 2", "Store Preset 9"]),
    ("preset-save-part FAMILY NUMBER", &["Store Preset 2 Color"]),
    ("palette-save FAMILY NUMBER", &["Store Palette Color 9"]),
    ("palette-use FAMILY NUMBER", &["Color 9"]),
    (
        "palette-mode FAMILY NUMBER MODE",
        &["Palette Color 9 Mode Absolute"],
    ),
    (
        "palette-name FAMILY NUMBER NAME",
        &["palette-name color 9 Green"],
    ),
    (
        "palette-colour FAMILY NUMBER COLOUR",
        &["palette-colour color 9 3"],
    ),
    (
        "palette-note FAMILY NUMBER TEXT",
        &["palette-note color 9 tour"],
    ),
    (
        "palette-tag FAMILY NUMBER TAGS",
        &["palette-tag color 9 tour"],
    ),
    (
        "palette-untag FAMILY NUMBER TAGS",
        &["palette-untag color 9 tour"],
    ),
    (
        "palette-move FAMILY NUMBER TO",
        &["palette-move color 9 10.1"],
    ),
    (
        "palette-copy FAMILY NUMBER TO",
        &["palette-copy color 9 10.1"],
    ),
    ("palette-delete FAMILY NUMBER", &["palette-delete color 9"]),
    (
        "group-reference-convert CUE GROUP [FAMILY]",
        &[
            "group-reference-convert 1 1 dimmer",
            "group-reference-convert 1 2 colour",
        ],
    ),
    ("preset-copy NUMBER TO", &["preset-copy 2 9.1"]),
    (
        "use-part colour PRESET",
        &[
            "Preset 1 Color",
            "Preset 2 Color",
            "Preset 2 Position",
            "Preset 2 Beam",
        ],
    ),
    ("group [NUMBER] NAME", &["group 1 Front", "group 9 New"]),
    (
        "preset [NUMBER] NAME [as selective|global|family|universal]",
        &[
            "preset 1 Wide",
            "preset 2 Own as selective",
            "preset 9 New",
            "preset 9 New as universal",
        ],
    ),
    ("use PRESET", &["use 1", "use 2"]),
    (
        "wave ATTRIBUTE PERCENT",
        &["wave dimmer 80", "wave cyan 80"],
    ),
    ("chase ATTRIBUTE PERCENT", &["chase dimmer 80"]),
    ("step ATTRIBUTE PERCENT", &["step dimmer 80"]),
    ("ramp ATTRIBUTE PERCENT", &["ramp dimmer 80"]),
    ("circle PERCENT", &["circle 20"]),
    ("steps ATTRIBUTE PERCENT PERCENT", &["steps cyan 0 100"]),
    ("smooth [ATTRIBUTE] PERCENT", &["smooth 50"]),
    ("speed [ATTRIBUTE] BPM", &["speed 60"]),
    ("speed [ATTRIBUTE] by NAME|off", &["speed by side"]),
    ("size [ATTRIBUTE] by NAME|off", &["size by side"]),
    ("follow ATTRIBUTE PERCENT NAME", &["follow dimmer 80 side"]),
    ("follow [ATTRIBUTE] by NAME", &["follow by side"]),
    (
        "beats [ATTRIBUTE] NUMBER [on NUMBER]",
        &["beats 4", "beats 4 on 2"],
    ),
    ("spread [ATTRIBUTE] PERCENT", &["spread 50"]),
    (
        "spread [ATTRIBUTE] PERCENT along x|y|z",
        &["spread 50 along x"],
    ),
    (
        "spread [ATTRIBUTE] PERCENT from X Y Z",
        &["spread 50 from 0 0 0"],
    ),
    ("stop [ATTRIBUTE]", &["stop"]),
    ("effect NUMBER", &["effect 1"]),
    ("effect size PERCENT", &["effect size 50"]),
    ("effect rate PERCENT", &["effect rate 50"]),
    ("effect off", &["effect off"]),
    (
        "effect FREE new step|absolute|linear|random [ATTRIBUTES]",
        &["effect 9 new step dimmer"],
    ),
    ("effect FREE new focus|colour", &["effect 9 new colour"]),
    ("effect NUMBER set time SECONDS", &["effect 1 set time 3"]),
    ("effect NUMBER set beats NUMBER", &["effect 1 set beats 3"]),
    (
        "effect NUMBER set master NUMBER",
        &["effect 1 set master 2"],
    ),
    (
        "effect NUMBER set order forward|reverse|bounce|random",
        &["effect 1 set order reverse"],
    ),
    ("effect NUMBER set run on|SECONDS", &["effect 1 set run 3"]),
    (
        "effect NUMBER set run NUMBER cycles",
        &["effect 1 set run 3 cycles"],
    ),
    (
        "effect NUMBER set seed NUMBER|new",
        &["effect 1 set seed 3"],
    ),
    (
        "effect NUMBER set grouping spread|NUMBER",
        &["effect 1 set grouping 2"],
    ),
    (
        "effect NUMBER set trail even|PERCENT|solo",
        &["effect 1 set trail solo"],
    ),
    (
        "effect NUMBER set shape sine|triangle|square|saw-up|saw-down",
        &["effect 1 set shape sine"],
    ),
    (
        "effect NUMBER set shape circle|figure-eight|square|line",
        &["effect 1 set shape line"],
    ),
    ("effect NUMBER shape POINTS", &["effect 1 shape 0 0 50 100"]),
    (
        "effect NUMBER set scale PERCENT",
        &["effect 1 set scale 50"],
    ),
    (
        "effect NUMBER set scale ATTRIBUTE PERCENT",
        &["effect 1 set scale dimmer 50"],
    ),
    ("effect NUMBER add ATTRIBUTE", &["effect 1 add cyan"]),
    (
        "effect NUMBER remove ATTRIBUTE",
        &["effect 1 remove dimmer"],
    ),
    ("effect NUMBER set build on|off", &["effect 1 set build on"]),
    (
        "effect NUMBER set negative on|off",
        &["effect 1 set negative on"],
    ),
    (
        "effect NUMBER set ATTRIBUTE speed BPM",
        &["effect 1 set dimmer speed 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE speed variance PERCENT",
        &["effect 1 set dimmer speed variance 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE beats NUMBER",
        &["effect 1 set dimmer beats 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE master NUMBER",
        &["effect 1 set dimmer master 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE phase DEGREES",
        &["effect 1 set dimmer phase 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE phase variance PERCENT",
        &["effect 1 set dimmer phase variance 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE low PERCENT",
        &["effect 1 set dimmer low 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE low variance PERCENT",
        &["effect 1 set dimmer low variance 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE high PERCENT",
        &["effect 1 set dimmer high 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE high variance PERCENT",
        &["effect 1 set dimmer high variance 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE ratio PERCENT",
        &["effect 1 set dimmer ratio 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE ratio variance PERCENT",
        &["effect 1 set dimmer ratio variance 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE attack PERCENT",
        &["effect 1 set dimmer attack 3"],
    ),
    (
        "effect NUMBER set ATTRIBUTE decay PERCENT",
        &["effect 1 set dimmer decay 3"],
    ),
    (
        "effect NUMBER action NUMBER ATTRIBUTE PERCENT",
        &["effect 1 action 1 dimmer 3"],
    ),
    (
        "effect NUMBER action NUMBER ATTRIBUTE background [AMOUNT]",
        &["effect 1 action 1 dimmer background"],
    ),
    (
        "effect NUMBER action NUMBER preset PRESET",
        &["effect 1 action 1 preset 1"],
    ),
    (
        "effect NUMBER action NUMBER time|dwell|step SECONDS",
        &["effect 1 action 1 time 3"],
    ),
    (
        "effect NUMBER action NUMBER take",
        &["effect 1 action 1 take"],
    ),
    (
        "effect NUMBER action NUMBER insert",
        &["effect 1 action 1 insert"],
    ),
    (
        "effect NUMBER action NUMBER delete",
        &["effect 1 action 1 delete"],
    ),
    (
        "effect NUMBER step NUMBER units",
        &["effect 1 step 1 units"],
    ),
    (
        "effect NUMBER step NUMBER on|off ATTRIBUTE PERCENT",
        &["effect 1 step 1 on dimmer 3"],
    ),
    (
        "effect NUMBER step NUMBER on|off ATTRIBUTE background [AMOUNT]",
        &["effect 1 step 1 on dimmer background"],
    ),
    (
        "effect NUMBER step NUMBER on|off preset PRESET",
        &["effect 1 step 1 on preset 2"],
    ),
    (
        "effect NUMBER step NUMBER step|in|dwell|decay SECONDS",
        &["effect 1 step 1 in 3"],
    ),
    (
        "effect NUMBER step NUMBER insert",
        &["effect 1 step 1 insert"],
    ),
    (
        "effect NUMBER step NUMBER delete",
        &["effect 1 step 1 delete"],
    ),
    ("random ATTRIBUTE PERCENT PERCENT", &["random dimmer 0 100"]),
    (
        "variable NAME PERCENT",
        &["variable side 3", "variable new 3"],
    ),
    ("variable NAME new", &["variable other new"]),
    ("variable NAME = EXPRESSION", &["variable other = side + 1"]),
    ("variable NAME off", &["variable side off"]),
    ("tap", &["tap"]),
    ("one", &["one"]),
    ("tempo BPM", &["tempo 60"]),
    ("speedmaster NUMBER BPM", &["speedmaster 1 60"]),
    ("speedmaster NUMBER tap", &["speedmaster 1 tap"]),
    ("speedmaster NUMBER one", &["speedmaster 1 one"]),
    ("speedmaster NUMBER name [NAME]", &["speedmaster 2 name X"]),
    (
        "speedmaster NUMBER sync hand|midi|link|sound",
        &["speedmaster 2 sync link"],
    ),
    ("store CUE", &["store 1", "store 3", "store 0.5"]),
    ("update", &["update"]),
    ("update preset", &["update preset"]),
    ("store CUE only", &["store 1 only", "store 1.5 only"]),
    ("store CUE to CUE", &["store 1 to 2"]),
    (
        "tracking on|off [LIST]",
        &["tracking off", "tracking off 2"],
    ),
    ("block CUE", &["block 2", "block all"]),
    ("block CUE PART [for UNITS]", &["block 2 dimmer for 5"]),
    ("unblock CUE [PART] [for UNITS]", &["unblock 2"]),
    ("assert CUE on|off", &["assert 2 on"]),
    (
        "in CUE [thru CUE] ATTRIBUTE PERCENT [for UNITS]",
        &[
            "in 1 dimmer 3",
            "in 1 thru 2 dimmer 3 for 5",
            "in 1 dimmer 3 for 1",
        ],
    ),
    (
        "in CUE [thru CUE] ATTRIBUTE by AMOUNT [for UNITS]",
        &["in 1 dimmer by 3"],
    ),
    (
        "in CUE [thru CUE] ATTRIBUTE off [for UNITS]",
        &["in 2 dimmer off"],
    ),
    (
        "in CUE [thru CUE] ATTRIBUTE release [for UNITS]",
        &["in 2 dimmer release"],
    ),
    ("list LIST", &["list 2", "list 3"]),
    (
        "list NUMBER NAME",
        &["list 2 Theirs", "list 3 Ours", "list 9 New"],
    ),
    (
        "time CUE delay SECONDS",
        &["Cue 1 Delay 3", "Store Cue 1 Fade 2 Delay 1"],
    ),
    ("time CUE UP [DOWN [DELAY]]", &["time 1 3"]),
    ("time CUE PART UP|off", &["time 1 dimmer 3"]),
    (
        "cuepart CUE NUMBER [ATTRIBUTE] for UNITS",
        &["cuepart 1 1 for 1", "cuepart 1 1 for 5"],
    ),
    (
        "cuepart CUE NUMBER time UP [DOWN [DELAY]]",
        &["cuepart 1 1 time 3"],
    ),
    ("cuepart CUE NUMBER off", &["cuepart 1 1 off"]),
    ("follow CUE SECONDS|off", &["follow 1 3"]),
    ("hang CUE SECONDS|off", &["hang 1 3"]),
    ("shift CUE SECONDS [reverse|middle|ends]", &["shift 1 3"]),
    ("shift CUE off", &["shift 1 off"]),
    ("mib CUE on|off", &["mib 2 on"]),
    ("mib all on|off", &["mib all on"]),
    ("tempo CUE BPM|off", &["tempo 1 60"]),
    ("priority LEVEL [LIST]", &["priority 9", "priority 9 2"]),
    ("priority LEVEL|off LIST PART", &["priority 9 1 dimmer"]),
    ("feature NAME ATTRIBUTES", &["feature other yellow"]),
    ("feature NAME off", &["feature look off"]),
    (
        "mix latest|highest|lowest|add|subtract|multiply [LIST]",
        &["mix add", "mix add 2"],
    ),
    ("mix WAY [LIST]", &["mix highest 2"]),
    ("fadein SECONDS|off [LIST]", &["fadein 3", "fadein 3 2"]),
    (
        "fader CURVE|off LIST [PART]",
        &["fader soft 2", "fader soft 1"],
    ),
    ("curve NAME POINTS", &["curve soft 0 0 100 50"]),
    ("curve NAME off", &["curve soft off"]),
    ("release SECONDS|off [LIST]", &["release 3", "release 3 2"]),
    ("submaster [NUMBER] NAME", &["submaster 2 More"]),
    ("holds MASTER PARTS|all", &["holds Back all"]),
    (
        "holds MASTER effects|speed [PARTS]",
        &["holds Back effects"],
    ),
    ("holds MASTER lists|rate", &["holds Back lists"]),
    (
        "scope MASTER add|remove unit|group|tag WHICH",
        &["scope Back add group Back"],
    ),
    (
        "scope MASTER add|remove list LIST",
        &["scope Back add list 2"],
    ),
    ("scope MASTER all", &["scope Back all"]),
    ("under MASTER OTHER|off", &["under Back off"]),
    (
        "exempt grand|blackout add|remove unit|group|tag WHICH",
        &["exempt grand add group Back"],
    ),
    ("exempt grand|blackout none", &["exempt blackout none"]),
    ("name CUE [NAME]", &["name 1 Hello"]),
    (
        "name cue|list|group|preset|macro|master NUMBER NAME",
        &[
            "name cue 1 A",
            "name list 2 A",
            "name group 1 A",
            "name preset 1 A",
            "name preset 2 A",
            "name macro 1 A",
            "name master 1 A",
        ],
    ),
    ("renumber CUE FREE", &["renumber 1 3"]),
    (
        "copy cue CUE [thru CUE] FREE",
        &["copy cue 1 9", "copy cue 1 thru 2 9"],
    ),
    (
        "copy cue CUE [thru CUE] to FREE [LIST]",
        &["copy cue 1 to 9", "copy cue 1 to 9 2"],
    ),
    (
        "renumber cue|list|group|preset|macro|master NUMBER FREE",
        &[
            "renumber cue 1 3",
            "renumber list 2 9",
            "renumber group 1 9",
            "renumber preset 1 9",
            "renumber macro 1 9",
            "renumber master 1 9",
        ],
    ),
    (
        "colour cue|list|group|preset|macro|master NUMBER COLOUR|off",
        &[
            "colour cue 1 2",
            "colour list 2 2",
            "colour group 1 2",
            "colour preset 1 2",
            "colour macro 1 2",
            "colour master 1 2",
        ],
    ),
    (
        "note cue|list|group|preset|macro|master NUMBER [TEXT|off]",
        &[
            "note cue 1 x",
            "note list 2 x",
            "note group 1 x",
            "note preset 1 x",
            "note macro 1 x",
            "note master 1 x",
        ],
    ),
    (
        "tag cue|list|group|preset|macro|master NUMBER TAGS",
        &[
            "tag cue 1 x",
            "tag list 2 x",
            "tag group 1 x",
            "tag preset 1 x",
            "tag macro 1 x",
            "tag master 1 x",
        ],
    ),
    (
        "untag cue|list|group|preset|macro|master NUMBER TAGS",
        &["untag cue 1 x", "untag group 1 x"],
    ),
    (
        "delete cue|list|group|preset|macro|master OLD",
        &[
            "delete cue 2",
            "delete list 2",
            "delete list 3",
            "delete group 1",
            "delete preset 1",
            "delete preset 2",
            "delete macro 1",
            "delete master 1",
        ],
    ),
    (
        "target NAME X Y Z",
        &["target mid 1 1 1", "target new 1 1 1"],
    ),
    ("name target NUMBER NAME", &["name target 1 x"]),
    ("renumber target NUMBER FREE", &["renumber target 1 9"]),
    ("colour target NUMBER COLOUR|off", &["colour target 1 2"]),
    ("tag target NUMBER TAGS", &["tag target 1 x"]),
    ("untag target NUMBER TAGS", &["untag target 1 x"]),
    ("delete target OLD", &["delete target 1"]),
    ("name effect NUMBER NAME", &["name effect 1 x"]),
    ("renumber effect NUMBER FREE", &["renumber effect 1 9"]),
    ("colour effect NUMBER COLOUR|off", &["colour effect 1 2"]),
    ("note effect NUMBER [TEXT|off]", &["note effect 1 x"]),
    ("tag effect NUMBER TAGS", &["tag effect 1 x"]),
    ("untag effect NUMBER TAGS", &["untag effect 1 x"]),
    ("copy effect NUMBER [FREE]", &["copy effect 1"]),
    ("delete effect OLD", &["delete effect 1"]),
    ("restore [DELETED]", &["restore"]),
    ("song add NAME", &["song add Three"]),
    ("song NUMBER name NAME", &["song 1 name X"]),
    ("song NUMBER do COMMAND", &["song 1 do r all"]),
    ("song NUMBER move NUMBER", &["song 1 move 2"]),
    ("song NUMBER off", &["song 1 off"]),
    (
        "calendar add [FREE] NAME at WHEN do COMMAND",
        &["calendar add New at 18:00 daily do g"],
    ),
    ("calendar NUMBER at WHEN", &["calendar 1 at sunset daily"]),
    ("calendar NUMBER do COMMAND", &["calendar 1 do r all"]),
    ("calendar NUMBER name NAME", &["calendar 1 name X"]),
    ("calendar NUMBER on|off", &["calendar 1 off"]),
    ("calendar on|off", &["calendar off"]),
    ("calendar place LATITUDE LONGITUDE", &["calendar place 1 1"]),
    ("calendar place off", &["calendar place off"]),
    ("delete calendar OLD", &["delete calendar 1"]),
    (
        "timeline add [FREE] NAME [rate RATE]",
        &["timeline add New rate 25"],
    ),
    (
        "timeline NUMBER at TIME do COMMAND",
        &["timeline 1 at 00:00:02:00 do r all"],
    ),
    (
        "timeline NUMBER event EVENT off",
        &["timeline 1 event 1 off"],
    ),
    (
        "timeline NUMBER event EVENT at TIME",
        &["timeline 1 event 1 at 00:00:03:00"],
    ),
    (
        "timeline NUMBER event EVENT do COMMAND",
        &["timeline 1 event 1 do r all"],
    ),
    (
        "timeline NUMBER event EVENT at TIME do COMMAND",
        &["timeline 1 event 1 at 00:00:03:00 do r all"],
    ),
    (
        "timeline NUMBER marker at TIME NAME",
        &["timeline 1 marker at 00:00:02:00 Two"],
    ),
    (
        "timeline NUMBER marker MARKER off",
        &["timeline 1 marker 1 off"],
    ),
    (
        "timeline NUMBER marker MARKER at TIME",
        &["timeline 1 marker 1 at 00:00:03:00"],
    ),
    (
        "timeline NUMBER marker MARKER name NAME",
        &["timeline 1 marker 1 name X"],
    ),
    (
        "timeline NUMBER quantize COUNT frames|seconds|beats",
        &["timeline 1 quantize 2 seconds"],
    ),
    ("timeline NUMBER record", &["timeline 1 record"]),
    ("timeline NUMBER record off", &["timeline 1 record off"]),
    (
        "timeline NUMBER source clock|TRACK",
        &["timeline 1 source 2"],
    ),
    (
        "timeline NUMBER offset OFFSET|off",
        &["timeline 1 offset 00:00:01:00"],
    ),
    ("timeline NUMBER name NAME", &["timeline 1 name X"]),
    ("delete timeline OLD", &["delete timeline 1"]),
    ("timeline NUMBER start", &["timeline 1 start"]),
    ("timeline NUMBER pause", &["timeline 1 pause"]),
    ("timeline NUMBER stop", &["timeline 1 stop"]),
    ("timeline NUMBER go TIME", &["timeline 1 go 00:00:05:00"]),
    (
        "outside file FILE|off",
        &["outside file events.ics", "outside file off"],
    ),
    (
        "outside link URL|off",
        &[
            "outside link https://calendar.invalid/x.ics",
            "outside link off",
        ],
    ),
    ("outside NAME [skip] do COMMAND", &["outside Doors do g"]),
    (
        "outside NAME catch up do COMMAND",
        &["outside Doors catch up do g"],
    ),
    ("outside NAME off", &["outside Doors off"]),
    ("timecode NUMBER name [NAME]", &["timecode 1 name X"]),
    (
        "timecode NUMBER source mtc NAME",
        &["timecode 1 source mtc x"],
    ),
    (
        "timecode NUMBER source ltc NAME",
        &["timecode 1 source ltc x"],
    ),
    (
        "timecode NUMBER source artnet CARD",
        &["timecode 1 source artnet 10.0.0.2"],
    ),
    ("timecode NUMBER source off", &["timecode 1 source off"]),
    (
        "timecode NUMBER rate RATE|received",
        &["timecode 1 rate 25"],
    ),
    (
        "timecode NUMBER offset OFFSET|off",
        &["timecode 1 offset 00:00:01:00"],
    ),
    ("timecode NUMBER loss stop", &["timecode 1 loss stop"]),
    (
        "timecode NUMBER loss run SECONDS",
        &["timecode 1 loss run 5"],
    ),
    ("record", &["record"]),
    ("record off", &["record off"]),
    ("macro [NUMBER] NAME", &["macro 9 New"]),
    ("add MACRO COMMAND", &["add Small blackout"]),
    ("insert MACRO STEP COMMAND", &["insert Small 1 blackout"]),
    ("wait NUMBER [s|beats]", &["wait 1"]),
    ("cut MACRO STEP", &["cut Small 1"]),
    (
        "snapshot [NUMBER] NAME save",
        &["snapshot 1 Now save", "snapshot 9 New save"],
    ),
    ("snapshot SNAPSHOT off", &["snapshot 1 off"]),
    ("name snapshot NUMBER NAME", &["name snapshot 1 x"]),
    ("renumber snapshot NUMBER FREE", &["renumber snapshot 1 9"]),
    ("key KEY COMMAND", &["key A blackout"]),
    ("key KEY off", &["key T off"]),
    ("map INPUT variable NAME", &["map cc:1:1 variable side"]),
    ("map INPUT master [NAME]", &["map cc:1:1 master"]),
    ("map INPUT level LIST", &["map cc:1:1 level 2"]),
    ("map INPUT do COMMAND", &["map cc:1:1 do blackout"]),
    ("map INPUT let go COMMAND", &["map cc:1:1 let go blackout"]),
    ("map INPUT off", &["map cc:1:1 off"]),
    ("midi NAME on", &["midi x on"]),
    ("midi NAME off", &["midi x off"]),
    ("midi clock NAME", &["midi clock x"]),
    ("midi clock off", &["midi clock off"]),
    ("sound input NAME", &["sound input x"]),
    ("sound input off", &["sound input off"]),
    (
        "sound follow VARIABLE all|low|high [GAIN]",
        &["sound follow side all"],
    ),
    ("sound follow off", &["sound follow off"]),
    ("sound beat half|double|normal", &["sound beat half"]),
    ("patch UNITS TYPE ADDRESS", &["patch 30 unit 5.1"]),
    ("patch UNITS ADDRESS", &["patch 1 5.1"]),
    ("unpatch UNITS", &["unpatch 9"]),
    ("place UNITS X Y Z", &["place 1 1 1 1"]),
    ("place UNITS off", &["place 1 off"]),
    ("turn UNITS RX RY RZ", &["turn 1 1 1 1"]),
    ("family TYPE NAME", &["family unit X"]),
    ("family TYPE off", &["family unit off"]),
    ("output UNIVERSES sacn", &["output 1 sacn"]),
    (
        "output UNIVERSES sacn|artnet IP [UNIVERSE]",
        &["output 1 artnet 127.0.0.1"],
    ),
    (
        "output UNIVERSES add sacn|artnet IP [UNIVERSE]",
        &["output 1 add artnet 127.0.0.1"],
    ),
    ("output UNIVERSES off|default", &["output 1 off"]),
    // They change nothing in the show. A user with limits can lock only what
    // they may change all of, see `limits_hold_for_locks`, and unlocks only
    // their own.
    ("lock cue CUE [LIST]", &["lock cue 1", "lock cue 1 2"]),
    ("lock list LIST", &["lock list 2", "lock list 3"]),
    (
        "lock group|preset|effect|macro|snapshot NUMBER",
        &["lock group 1", "lock preset 1", "lock macro 1"],
    ),
    ("unlock cue CUE [LIST]", &["unlock cue 1"]),
    ("unlock list LIST", &["unlock list 2"]),
    (
        "unlock group|preset|effect|macro|snapshot NUMBER",
        &["unlock preset 1"],
    ),
];

/// Lamps, families and lists of each user. `None` is all.
#[derive(Clone, Copy)]
struct Who {
    name: &'static str,
    units: Option<u64>,
    family: Option<&'static str>,
    list: Option<&'static str>,
}

const KIM: Who = Who {
    name: "Kim",
    units: Some(4),
    family: None,
    list: None,
};
const LEE: Who = Who {
    name: "Lee",
    units: None,
    family: Some("colour"),
    list: None,
};
const MAX: Who = Who {
    name: "Max",
    units: None,
    family: None,
    list: Some("3"),
};

impl Who {
    fn may(&self, unit: &str, attribute: &str) -> bool {
        let number: u64 = unit.rsplit('-').next().unwrap().parse().unwrap();
        let base = attribute.split('.').next().unwrap();
        let colour = ["cyan", "magenta", "yellow", "cto", "green_correction"];
        let colour = colour.contains(&base) || base.contains("colour");
        self.units.is_none_or(|most| number <= most) && (self.family.is_none() || colour)
    }
}

fn home(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("limits-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn run(r: &mut Runner, line: &str) -> Reply {
    r.command(line, 0).unwrap_or_else(|e| panic!("{line}: {e}"))
}

struct Desk {
    r: Runner,
    home: PathBuf,
}

impl Desk {
    /// With users `Kim`, `Lee`, `Max` and `Ann`, none of them limited yet.
    fn new(name: &str) -> Desk {
        let home = home(name);
        let users = Users::open(&home).0;
        for who in ["Kim", "Lee", "Max", "Ann"] {
            let words = format!("add {who} change");
            users.order(order(&words).unwrap().unwrap()).unwrap();
        }
        Desk::set_up(home)
    }

    /// The same show again, without running all of [`SETUP`], with the same
    /// users and their limits. Its lists play as they did, and the programmer
    /// of the computer is on.
    fn again(&mut self, show: &str) {
        let mut r = load_show(show);
        r.set_users(Users::open(&self.home).0);
        for line in ["g 1", "g 2", "g 3", "programmer on 1"] {
            run(&mut r, line);
        }
        self.r = r;
    }

    /// What the computer has made, with the users that are in `home`.
    fn set_up(home: PathBuf) -> Desk {
        let mut r = load();
        r.set_users(Users::open(&home).0);
        for line in SETUP {
            run(&mut r, line);
        }
        // Past the time in which what was just made is still the computer's.
        r.set_clock(|| Instant::now() + Duration::from_secs(60));
        Desk { r, home }
    }

    fn user(&mut self, words: &str) {
        match run(&mut self.r, &format!("user {words}")) {
            Reply::Users(order) => Users::open(&self.home).0.order(order).unwrap(),
            other => panic!("{words}: {other:?}"),
        };
    }

    fn limited(name: &str) -> Desk {
        let mut desk = Desk::new(name);
        desk.user("Kim units Front");
        desk.user("Lee attributes colour");
        desk.user("Max lists 3");
        desk
    }

    fn work(&mut self, who: &str, lines: &[&str]) -> Result<String, String> {
        let lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        self.r
            .work_as(who, "127.0.0.1", Right::Change, None, &lines)
    }

    fn show(&self) -> Value {
        serde_json::from_str(&self.r.show()).unwrap()
    }

    /// What goes out, as `unit attribute value`, of what `keep` says.
    fn output(&self, keep: impl Fn(&str, &str) -> bool) -> Vec<(String, String, u64)> {
        let mut found = Vec::new();
        // One of theirs, two of others and one that nothing has set.
        for number in [1, 5, 8, 9] {
            let why = self.r.why(&number.to_string(), LATER).unwrap();
            let unit = format!("iforte-ltx-{number:02}");
            for a in why["attributes"].as_array().unwrap() {
                let name = a["attribute"].as_str().unwrap();
                if keep(&unit, name) {
                    let value = a["output"].as_u64().unwrap();
                    found.push((unit.clone(), name.to_string(), value));
                }
            }
        }
        found
    }

    /// All that the user may not change, in the show and on stage.
    fn outside(&self, who: Who) -> Value {
        let mut show = self.show();
        outside_show(&mut show, who);
        let view = self.r.view(LATER).unwrap();
        let lists: Vec<Value> = view["lists"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| {
                let number = l["number"].as_u64().unwrap();
                match who.list {
                    Some(mine) => number.to_string() != mine,
                    // Without a limit on lists, those with only their lamps.
                    None => number != 3 || who.units.is_none(),
                }
            })
            // A new one with nothing in it is nobody's loss.
            .filter(|l| l["number"] != 9 || l["active"] != false)
            .map(|l| json!([l["number"], l["active"], l["cue"], l["level"]]))
            .collect();
        let rest = [
            "blackout",
            "freeze",
            "master",
            "masters",
            "paused",
            "speed_masters",
            "variables",
            "keys",
            "controls",
            "pages",
        ];
        let rest: Vec<&Value> = rest.iter().map(|key| &view[*key]).collect();
        let speeds = |v: &Value| {
            let all = v.as_array().into_iter().flatten();
            json!(all
                .map(|s| json!([s["tempo"], s["source"], s["name"]]))
                .collect::<Vec<_>>())
        };
        json!({
            "show": show,
            "output": self.output(|unit, a| !who.may(unit, a)),
            "lists": lists,
            "rest": [rest[0], rest[1], rest[2], rest[3], rest[4], speeds(rest[5]), rest[6], rest[7], rest[8]],
        })
    }
}

/// Keep of a show only what the user may not change.
fn outside_show(show: &mut Value, who: Who) {
    let all = show.as_object_mut().unwrap();
    all.remove("deleted");
    // Palette metadata is editable only if all of its values and layers are
    // inside the operator's scope (unlike a fixed cue with mixed ownership).
    if let Some(pools) = all.get_mut("palettes").and_then(Value::as_object_mut) {
        for pool in pools.values_mut() {
            let mine: Vec<_> = pool["holds"]
                .as_object()
                .unwrap()
                .iter()
                .filter(|(_, p)| {
                    let own = p["values"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .all(|(attr, level)| {
                            level.as_object().map_or_else(
                                || who.units.is_none() && who.may("x-1", attr),
                                |levels| levels.keys().all(|u| who.may(u, attr)),
                            )
                        });
                    let shared = p["layers"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .all(|(name, layer)| {
                            let maps: Vec<&Value> = if name == "universal" {
                                vec![layer]
                            } else {
                                layer.as_object().unwrap().values().collect()
                            };
                            maps.into_iter().all(|attrs| {
                                attrs
                                    .as_object()
                                    .unwrap()
                                    .keys()
                                    .all(|a| who.units.is_none() && who.may("x-1", a))
                            })
                        });
                    own && shared
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in mine {
                pool["holds"].as_object_mut().unwrap().remove(&id);
                pool["register"]["about"]
                    .as_object_mut()
                    .unwrap()
                    .remove(&id);
            }
            pool["register"].as_object_mut().unwrap().remove("made");
        }
        pools.retain(|_, p| !p["holds"].as_object().unwrap().is_empty());
        if pools.is_empty() {
            all.remove("palettes");
        }
    }
    if let Some(links) = all.get_mut("palette_links").and_then(Value::as_object_mut) {
        for units in links.values_mut() {
            let units = units.as_object_mut().unwrap();
            for (unit, attrs) in units.iter_mut() {
                attrs
                    .as_object_mut()
                    .unwrap()
                    .retain(|attr, _| !who.may(unit, attr));
            }
            units.retain(|_, attrs| !attrs.as_object().unwrap().is_empty());
        }
        links.retain(|_, units| !units.as_object().unwrap().is_empty());
        if links.is_empty() {
            all.remove("palette_links");
        }
    }
    let groups = all.get("groups").cloned().unwrap_or_default();
    if let Some(recipes) = all.get_mut("group_recipes").and_then(Value::as_object_mut) {
        let mine: std::collections::BTreeSet<_> = recipes["rules"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, r)| {
                let members = groups[r["group"].as_str().unwrap()].as_array().unwrap();
                !members.is_empty()
                    && members.iter().all(|unit| {
                        who.may(unit.as_str().unwrap(), r["attribute"].as_str().unwrap())
                    })
            })
            .map(|(id, _)| id.clone())
            .collect();
        recipes
            .get_mut("rules")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .retain(|id, _| !mine.contains(id));
        for field in ["cues", "order"] {
            if let Some(cues) = recipes.get_mut(field).and_then(Value::as_object_mut) {
                for (list, entries) in cues.iter_mut() {
                    if who.list.is_none_or(|id| id == list) {
                        for ids in entries.as_object_mut().unwrap().values_mut() {
                            ids.as_array_mut()
                                .unwrap()
                                .retain(|id| !mine.contains(id.as_str().unwrap()));
                        }
                        entries
                            .as_object_mut()
                            .unwrap()
                            .retain(|_, ids| !ids.as_array().unwrap().is_empty());
                    }
                }
                cues.retain(|_, v| !v.as_object().unwrap().is_empty());
            }
        }
        if recipes
            .get("order")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
        {
            recipes.remove("order");
        }
        if let Some(parts) = recipes.get_mut("parts").and_then(Value::as_object_mut) {
            for (list, entries) in parts.iter_mut() {
                if who.list.is_none_or(|id| id == list) {
                    for ids in entries.as_object_mut().unwrap().values_mut() {
                        ids.as_object_mut()
                            .unwrap()
                            .retain(|id, _| !mine.contains(id));
                    }
                    entries
                        .as_object_mut()
                        .unwrap()
                        .retain(|_, ids| !ids.as_object().unwrap().is_empty());
                }
            }
            parts.retain(|_, v| !v.as_object().unwrap().is_empty());
            if parts.is_empty() {
                recipes.remove("parts");
            }
        }
        if let Some(shields) = recipes.get_mut("shields").and_then(Value::as_object_mut) {
            for (list, entries) in shields.iter_mut() {
                if who.list.is_none_or(|id| id == list) {
                    for ids in entries.as_object_mut().unwrap().values_mut() {
                        ids.as_object_mut().unwrap().retain(|id, shield| {
                            !mine.contains(id)
                                || shield["restore"]
                                    .as_str()
                                    .is_some_and(|id| !mine.contains(id))
                        });
                    }
                    entries
                        .as_object_mut()
                        .unwrap()
                        .retain(|_, ids| !ids.as_object().unwrap().is_empty());
                }
            }
            shields.retain(|_, v| !v.as_object().unwrap().is_empty());
        }
        if let Some(presets) = recipes.get_mut("presets").and_then(Value::as_object_mut) {
            for rules in presets.values_mut() {
                rules
                    .as_object_mut()
                    .unwrap()
                    .retain(|id, _| !mine.contains(id));
            }
            presets.retain(|_, v| !v.as_object().unwrap().is_empty());
        }
        recipes.remove("made");
        if recipes
            .values()
            .all(|v| v.as_object().is_some_and(Map::is_empty))
        {
            all.remove("group_recipes");
        }
    }
    let cues = |cues: &mut Value| {
        let cues = cues.as_array_mut().unwrap();
        for cue in cues.iter_mut() {
            let changes = cue["changes"].as_array_mut().unwrap();
            changes.retain(|c| {
                !who.may(
                    c["fixture"].as_str().unwrap(),
                    c["attribute"].as_str().unwrap(),
                )
            });
        }
        cues.retain(|c| !c["changes"].as_array().unwrap().is_empty());
    };
    // With a limit on lists alone, the cues of their lists are theirs.
    if let Some(mine) = who.list {
        all["lists"].as_object_mut().unwrap().remove(mine);
    } else {
        cues(&mut all["cues"]);
        if let Some(lists) = all.get_mut("lists").and_then(Value::as_object_mut) {
            for list in lists.values_mut() {
                cues(&mut list["cues"]);
                if list["cues"].as_array().unwrap().is_empty() {
                    *list = Value::Null;
                }
            }
            lists.retain(|_, list| !list.is_null());
        }
    }
    if let Some(hands) = all.get_mut("programmers").and_then(Value::as_object_mut) {
        for hand in hands.values_mut() {
            let values = hand["values"].as_array_mut().unwrap();
            values.retain(|v| !who.may(v[0].as_str().unwrap(), v[1].as_str().unwrap()));
            // When they were turned on only says which wins, as seen on stage.
            hand.as_object_mut().unwrap().remove("since");
        }
        hands.retain(|_, hand| !hand["values"].as_array().unwrap().is_empty());
    }
    // All lamps and attributes are theirs, so all presets are.
    if who.list.is_some() {
        all.remove("presets");
        all.remove("preset_shared");
        if let Some(objects) = all.get_mut("objects") {
            objects.as_object_mut().unwrap().remove("presets");
        }
    }
    // Presets that hold only what is theirs.
    let mut gone = Vec::new();
    if who.list.is_none() {
        // Shared values are for every unit of a kind, so for others too.
        let mut shared = Vec::new();
        if let Some(presets) = all.get_mut("preset_shared").and_then(Value::as_object_mut) {
            for (id, layers) in presets.iter_mut() {
                if who.units.is_none() {
                    for (name, layer) in layers.as_object_mut().unwrap() {
                        let maps: Vec<&mut Value> = match name.as_str() {
                            "universal" => vec![layer],
                            _ => layer.as_object_mut().unwrap().values_mut().collect(),
                        };
                        for map in maps {
                            let map = map.as_object_mut().unwrap();
                            map.retain(|a, _| !who.may("x-1", a));
                        }
                    }
                }
                let empty = |v: &Value| {
                    v.as_object().is_some_and(|o| {
                        o.values().all(|m| m.as_object().is_some_and(Map::is_empty))
                    })
                };
                if !layers.as_object().unwrap().values().all(empty) {
                    shared.push(id.clone());
                }
            }
            presets.retain(|id, _| shared.contains(id));
        }
        if let Some(presets) = all.get_mut("presets").and_then(Value::as_object_mut) {
            for (id, preset) in presets.iter_mut() {
                let attributes: &mut Map<String, Value> = preset.as_object_mut().unwrap();
                for (attribute, level) in attributes.iter_mut() {
                    if let Some(each) = level.as_object_mut() {
                        each.retain(|unit, _| !who.may(unit, attribute));
                    }
                }
                attributes.retain(|_, level| level.as_object().is_none_or(|e| !e.is_empty()));
                if attributes.is_empty() && !shared.contains(id) {
                    gone.push(id.clone());
                }
            }
            presets.retain(|id, _| !gone.contains(id));
        }
        // A new one that holds only what is theirs can be of any kind.
        let ids: Vec<String> = match all.get("presets").and_then(Value::as_object) {
            Some(presets) => presets.keys().cloned().collect(),
            None => Vec::new(),
        };
        if let Some(kinds) = all.get_mut("preset_types").and_then(Value::as_object_mut) {
            kinds.retain(|id, _| ids.contains(id));
        }
        all.retain(|key, v| {
            key != "preset_types" && key != "preset_shared"
                || v.as_object().is_none_or(|o| !o.is_empty())
        });
    } else {
        all.remove("preset_types");
    }
    if let Some(objects) = all.get_mut("objects") {
        // A list with only their lamps is theirs to delete.
        objects.as_object_mut().unwrap().remove("lists_gone");
        if let Some(presets) = objects.get_mut("presets") {
            presets.as_object_mut().unwrap().remove("made");
            let about = presets["about"].as_object_mut().unwrap();
            about.retain(|id, _| !gone.contains(id));
        }
    }
}

/// The show without the empty programmer that a user gets when they come.
fn whole(desk: &Desk) -> Value {
    let mut show = desk.show();
    if let Some(hands) = show.get_mut("programmers").and_then(Value::as_object_mut) {
        hands.retain(|_, h| !h["values"].as_array().unwrap().is_empty());
        // Of the programmer that is worked in, it goes by the empty one too.
        for hand in hands.values_mut() {
            hand.as_object_mut().unwrap().remove("since");
        }
    }
    show
}

#[test]
fn every_command_that_changes_something_is_tried() {
    let changes = |kind| {
        matches!(
            kind,
            Kind::Play | Kind::Values | Kind::Effects | Kind::Cues | Kind::Things | Kind::Rig
        )
    };
    for action in ACTIONS.iter().filter(|a| changes(a.kind)) {
        assert!(
            LINES.iter().any(|(form, _)| *form == action.form),
            "add a line for `{}` to LINES, and see that a limit holds for it",
            action.form
        );
    }
    for (form, _) in LINES {
        assert!(ACTIONS.iter().any(|a| a.form == *form), "{form}");
    }
}

/// Each line, with what comes before it in the same call: lamps of others
/// selected, their own after they have set something, and then in their list.
/// The lines are shared out, as there are many.
fn every_command(who: Who, part: &str) {
    let done: usize = thread::scope(|scope| {
        let all: Vec<_> = (0..THREADS)
            .map(|first| scope.spawn(move || some_commands(who, part, first)))
            .collect();
        all.into_iter().map(|t| t.join().unwrap()).sum()
    });
    // Much of it is within the limits, and was done.
    assert!(done > 60, "{done}");
}

/// Every `THREADS`th of the lines, from `first`. How many of them were done.
fn some_commands(who: Who, part: &str, first: usize) -> usize {
    let starts: [&[&str]; 3] = [
        &["f 1 thru 8"],
        &["f 1 thru 4", "cyan 90"],
        &["f 1 thru 4", "cyan 90", "list 3"],
    ];
    let mut base = Desk::limited(&format!("{part}-{first}"));
    // All runs start from it, loaded anew.
    let show = base.r.show();
    base.again(&show);
    let outside = base.outside(who);
    let before = whole(&base);
    let output = base.output(|_, _| true);
    let mut done = 0;
    let lines = LINES
        .iter()
        .flat_map(|(form, lines)| lines.iter().map(move |line| (*form, *line)));
    for (form, line) in lines.skip(first).step_by(THREADS) {
        let plays = ACTIONS
            .iter()
            .any(|a| a.form == form && a.kind == Kind::Play);
        for start in starts {
            let mut all = start.to_vec();
            all.push(line);
            let result = base.work(who.name, &all);
            // The whole view takes long, and only what plays and what was
            // done can have moved something that is not in the show.
            if result.is_err() && !plays && whole(&base) == before {
                assert_eq!(base.output(|_, _| true), output, "{all:?}");
                continue;
            }
            let now = base.outside(who);
            for (key, was) in outside.as_object().unwrap() {
                let who = who.name;
                if key == "show" {
                    for (part, was) in was.as_object().unwrap() {
                        assert_eq!(&now[key][part], was, "{part}: {who} {all:?}: {result:?}");
                    }
                }
                assert_eq!(&now[key], was, "{key}: {who} {all:?}: {result:?}");
            }
            if result.is_ok() {
                done += 1;
            } else if whole(&base) == before {
                assert_eq!(base.output(|_, _| true), output, "{all:?}");
                continue;
            }
            // A new one only when something was done.
            base.again(&show);
        }
    }
    done
}

#[test]
fn a_limit_on_units_holds_for_every_command() {
    every_command(KIM, "units");
}

#[test]
fn a_limit_on_attributes_holds_for_every_command() {
    every_command(LEE, "attributes");
}

#[test]
fn a_limit_on_lists_holds_for_every_command() {
    every_command(MAX, "lists");
}

#[test]
fn what_is_within_the_limits_is_done() {
    let mut desk = Desk::limited("within");
    for lines in [
        &["f 1 thru 4", "dimmer 80", "cyan 10", "wave dimmer 90"][..],
        &["clear"],
        &["f 1 thru 4", "pan 10", "store 3"],
        &["list 3", "f 1", "cyan 100", "store 3", "g", "level 50", "r"],
        &["f 1", "dimmer 3", "preset 2 Own as selective"],
        &["f 1", "use 2"],
        &["f 1 thru 4", "gel Examples EX1"],
        &["gel blend 30"],
        &["undo"],
        &["redo"],
        &["run Small"],
        // Selecting others is allowed.
        &["f 1 thru 24"],
    ] {
        desk.work("Kim", lines)
            .unwrap_or_else(|e| panic!("{lines:?}: {e}"));
    }
    for lines in [
        &["f 1 thru 8", "cyan 80", "wave cyan 90"][..],
        &["f 1 thru 8", "gel Examples EX2"],
        &["clear"],
    ] {
        desk.work("Lee", lines)
            .unwrap_or_else(|e| panic!("{lines:?}: {e}"));
    }
    for lines in [
        &["g 3"][..],
        &["g 3"],
        &["b 3"],
        &["level 30 3"],
        &["list 3", "f 1", "dimmer 1", "store 2"],
        &["r 3"],
    ] {
        desk.work("Max", lines)
            .unwrap_or_else(|e| panic!("{lines:?}: {e}"));
    }
}

/// The request is refused, and nothing at all is done.
#[track_caller]
fn refused(desk: &mut Desk, who: &str, lines: &[&str]) -> String {
    let (show, output) = (whole(desk), desk.output(|_, _| true));
    let error = desk.work(who, lines).expect_err(&format!("{lines:?}"));
    assert!(error.contains("your limits"), "{lines:?}: {error}");
    let now = whole(desk);
    let extra = |key: &String| key != "programmers" && !show.as_object().unwrap().contains_key(key);
    assert!(
        !now.as_object().unwrap().keys().any(extra),
        "{lines:?}: {error}"
    );
    for (key, was) in show.as_object().unwrap() {
        // A new programmer with nothing in it is left out, also if it is the first.
        let empty = |v: &Value| v.is_null() || v.as_object().is_some_and(Map::is_empty);
        assert!(
            empty(was) && empty(&now[key]) || now[key] == *was,
            "{lines:?}: {key}: {error}"
        );
    }
    assert_eq!(desk.output(|_, _| true), output, "{lines:?}: {error}");
    error
}

#[test]
fn a_refused_request_does_nothing_and_says_what() {
    let mut desk = Desk::limited("refused");
    let error = refused(
        &mut desk,
        "Kim",
        &["f 1", "dimmer 5", "f 5", "dimmer 5", "f 2"],
    );
    assert_eq!(
        error,
        "command 4 (dimmer 5): your limits do not let you change dimmer of unit 5. Nothing was done"
    );
    refused(&mut desk, "Kim", &["f 1", "dimmer 5", "blackout on"]);
    refused(&mut desk, "Kim", &["patch 30 unit 5.1"]);
    // Which computer has the light, also after a line of theirs.
    for who in ["Kim", "Lee", "Max"] {
        for take in [
            "main take",
            "main take anyway",
            "backup take",
            "backup take anyway",
        ] {
            refused(&mut desk, who, &["f 1", "cyan 5", take]);
        }
    }
    refused(&mut desk, "Lee", &["f 1", "cyan 5", "dimmer 5"]);
    refused(&mut desk, "Max", &["g 3", "g 1"]);
    // Also what is as it was, as it would go over the cue.
    refused(&mut desk, "Kim", &["f 5", "dimmer 70"]);
}

#[test]
fn a_user_cannot_widen_their_own_limit() {
    let mut desk = Desk::limited("widen");
    for lines in [
        &["f 1 thru 8", "group 1 Front"][..],
        &["delete group 1"],
        &["delete group 2"],
        &["f 5", "group 7 More"],
        &["renumber group 2 9"],
    ] {
        refused(&mut desk, "Kim", lines);
    }
    refused(&mut desk, "Max", &["list 4 New"]);
    refused(&mut desk, "Max", &["delete list 3"]);
    for words in ["user Kim units all", "user remove Kim"] {
        assert!(desk.work("Kim", &[words]).is_err());
    }
}

#[test]
fn macros_songs_and_snapshots_are_all_or_nothing() {
    let mut desk = Desk::limited("macros");
    refused(&mut desk, "Kim", &["run Whole"]);
    // The part before the wait is theirs, the part after it is not.
    refused(&mut desk, "Kim", &["run Later"]);
    refused(&mut desk, "Kim", &["song go 2"]);
    refused(&mut desk, "Kim", &["song go 1"]);
    refused(&mut desk, "Kim", &["snapshot 2"]);
    refused(&mut desk, "Max", &["snapshot 2"]);
    assert!(desk.r.due().is_none());
    desk.work("Lee", &["run Later"]).unwrap();
}

#[test]
fn a_macro_that_waits_goes_by_the_limits_of_then() {
    let mut desk = Desk::new("waits");
    desk.work("Kim", &["run Later"]).unwrap();
    desk.user("Kim units Front");
    let before = desk.output(|unit, _| unit == "iforte-ltx-05");
    let wrong = desk.r.go_on(Instant::now() + Duration::from_secs(5), 0);
    assert!(wrong[0].contains("your limits"), "{wrong:?}");
    assert_eq!(desk.output(|unit, _| unit == "iforte-ltx-05"), before);
    assert!(desk.r.due().is_none());
}

#[test]
fn a_macro_of_a_user_who_is_removed_elsewhere_stops() {
    let mut desk = Desk::new("removed");
    desk.work("Kim", &["run Later"]).unwrap();
    let users = Users::open(&desk.home).0;
    for who in ["Kim", "Lee", "Max", "Ann"] {
        users
            .order(order(&format!("remove {who}")).unwrap().unwrap())
            .unwrap();
    }
    let before = desk.output(|_, _| true);
    let wrong = desk.r.go_on(Instant::now() + Duration::from_secs(5), 0);
    assert!(wrong[0].contains("no user any more"), "{wrong:?}");
    assert_eq!(desk.output(|_, _| true), before);
}

#[test]
fn presets_and_programmers_of_others_are_not_a_way_round() {
    let mut desk = Desk::limited("round");
    // A value for all units is also for those of others.
    refused(&mut desk, "Kim", &["f 1", "dimmer 3", "preset 1 Wide"]);
    refused(&mut desk, "Kim", &["delete preset 1"]);
    refused(&mut desk, "Kim", &["programmer give 1 Kim"]);
    refused(&mut desk, "Kim", &["programmer give 1 Ann"]);
    refused(&mut desk, "Lee", &["programmer give 1 Lee"]);
    desk.work("Kim", &["f 1", "dimmer 3", "programmer give Kim Ann"])
        .unwrap();
}

#[test]
fn undo_and_redo_go_by_the_limits() {
    let mut desk = Desk::new("undo");
    desk.work("Kim", &["f 5", "dimmer 3", "store 1"]).unwrap();
    desk.user("Kim units Front");
    refused(&mut desk, "Kim", &["undo"]);
    refused(&mut desk, "Kim", &["f 1", "dimmer 3", "undo", "undo"]);

    let mut desk = Desk::new("redo");
    desk.work("Kim", &["f 5", "dimmer 3"]).unwrap();
    desk.work("Kim", &["undo"]).unwrap();
    desk.user("Kim units Front");
    refused(&mut desk, "Kim", &["redo"]);

    // Also when only they have made steps.
    let mut desk = Desk::new("alone");
    let users = Users::open(&desk.home).0;
    let mut r = load();
    r.set_users(users);
    desk.r = r;
    desk.work("Kim", &["f 5", "dimmer 3"]).unwrap();
    let words = "add Kim2 change";
    let users = Users::open(&desk.home).0;
    users.order(order(words).unwrap().unwrap()).unwrap();
    match run(&mut desk.r, "user Kim attributes colour") {
        Reply::Users(order) => users.order(order).unwrap(),
        other => panic!("{other:?}"),
    };
    refused(&mut desk, "Kim", &["undo"]);
}

#[test]
fn the_page_cannot_set_variables_tempo_or_buttons() {
    let mut desk = Desk::limited("page");
    let at = |desk: &mut Desk, who: &str| {
        desk.r.as_user(who, "127.0.0.1", false, |r| {
            let variable = r.set_variable(1, 0, 0);
            let sync = r.sync(
                Timing {
                    source: TempoSource::Link,
                    tempo: 6000,
                    beat: 0.0,
                    within: 1,
                    ago_us: 0,
                },
                0,
            );
            let known = r.view(0).unwrap()["pages"]["count"].as_u64().unwrap();
            let page =
                serde_json::from_value(json!({ "id": "p1", "name": "New", "parts": [] })).unwrap();
            let pages = r.set_pages_as(Right::Change, known, vec![page]);
            (variable, sync, pages)
        })
    };
    for who in ["Kim", "Lee", "Max"] {
        let (variable, sync, pages) = at(&mut desk, who).unwrap();
        for error in [variable.err(), sync.err(), pages.err()] {
            let error = error.expect(who);
            assert!(error.contains("your limits"), "{error}");
        }
    }
    let (variable, sync, pages) = at(&mut desk, "Ann").unwrap();
    assert!(variable.is_ok() && sync.is_ok() && pages.is_ok());
}

#[test]
fn the_computer_and_users_without_limits_are_as_before() {
    let mut desk = Desk::limited("others");
    for line in ["f 5", "dimmer 3", "run Whole", "blackout on", "undo"] {
        run(&mut desk.r, line);
    }
    desk.work(
        "Ann",
        &["f 5", "dimmer 4", "run Whole", "blackout off", "g 1"],
    )
    .unwrap();
}

#[test]
fn a_cue_of_theirs_does_not_break_a_chain_of_others() {
    let mut desk = Desk::limited("chain");
    desk.work("Kim", &["f 1", "dimmer 3", "store 1.5"]).unwrap();
    // It is Kim's for a while, see `locks.rs`.
    run(&mut desk.r, "unlock cue 1.5");
    run(&mut desk.r, "delete cue 1.5");
    run(&mut desk.r, "follow 1 3");
    refused(&mut desk, "Kim", &["f 1", "dimmer 3", "store 1.5"]);
}

#[test]
fn what_cannot_be_tried_is_refused_before_the_first_line() {
    let mut desk = Desk::limited("untried");
    let playing = |desk: &Desk| desk.r.view(0).unwrap()["lists"].clone();
    let before = playing(&desk);
    for lines in [
        &["list 3", "c 2", "f 1", "pan 70", "update preset"][..],
        &["list 3", "c 2", "f 1", "pan 70", "update"],
        &["g 3", "f 1", "capture"],
        &["g 3", "f 1", "pan by 10"],
        &["g 3", "f 1", "aim 1 at 0 0 0"],
        &["g 3", "f 1", "wave dimmer 50"],
        &["g 3", "f 1", "stop"],
        &["list 3", "g", "snapshot 1 Now save"],
        &["g 3", "snapshot 1"],
        &["f 1", "dimmer 3", "select floor 0 0 100"],
        &["list 3", "f 1", "dimmer 3", "store 2", "capture"],
    ] {
        let error = refused(&mut desk, "Kim", lines);
        assert!(error.contains("request of its own"), "{error}");
        assert_eq!(playing(&desk), before, "{lines:?}");
    }
    // Each in a request of its own.
    for lines in [&["list 3", "c 2"][..], &["f 1", "cyan 70"], &["update"]] {
        desk.work("Kim", lines)
            .unwrap_or_else(|e| panic!("{lines:?}: {e}"));
    }
}

#[test]
fn a_new_list_does_not_hide_a_later_refusal() {
    let mut desk = Desk::limited("new-list");
    for lines in [
        &[
            "list 9 New",
            "f 1",
            "dimmer 3",
            "store 1",
            "f 5",
            "dimmer 3",
        ][..],
        &["list 9 New", "g", "why 1", "f 5", "dimmer 3"],
    ] {
        refused(&mut desk, "Kim", lines);
    }
    desk.work("Kim", &["list 9 New", "f 1", "dimmer 3", "store 1", "g"])
        .unwrap();
}

#[test]
fn a_preset_of_only_their_lamps_is_theirs_to_make_and_delete() {
    let mut desk = Desk::limited("presets");
    let presets = |desk: &Desk| desk.r.view(0).unwrap()["presets"].as_array().unwrap().len();
    let had = presets(&desk);
    let make = ["f 1 2", "dimmer 3", "pan 10", "preset 9 Mine as selective"];
    desk.work("Kim", &make).unwrap();
    assert_eq!(presets(&desk), had + 1);
    desk.work("Kim", &["delete preset 9"]).unwrap();
    assert_eq!(presets(&desk), had);
    // Also one that the computer made of their lamps.
    desk.work("Kim", &["delete preset 2"]).unwrap();
    // Not with lamps of others in it, nor values for every unit.
    refused(&mut desk, "Kim", &["delete preset 1"]);
    run(&mut desk.r, "clear");
    for line in ["f 5", "pan 10", "preset 8 Theirs as selective"] {
        run(&mut desk.r, line);
    }
    refused(&mut desk, "Kim", &["delete preset 8"]);
    refused(&mut desk, "Kim", &["f 1", "cyan 3", "preset 7 Broad"]);
}

#[test]
fn a_start_or_release_would_end_the_pause_of_all() {
    let mut desk = Desk::limited("pause");
    run(&mut desk.r, "p");
    for who in ["Kim", "Max"] {
        for line in ["g 3", "b 3", "r 3", "c 2 3"] {
            refused(&mut desk, who, &[line]);
        }
    }
    assert_eq!(desk.r.view(0).unwrap()["paused"], true);
    desk.work("Max", &["level 50 3"]).unwrap();
}

#[test]
fn the_limits_hold_in_another_show() {
    let mut desk = Desk::limited("another");
    let next = load();
    desk.r.change_show(next, "next", 0).unwrap();
    refused(&mut desk, "Kim", &["f 1", "dimmer 3"]);
}

#[test]
fn a_group_that_is_not_in_the_show_gives_nothing() {
    let mut desk = Desk::limited("gone");
    run(&mut desk.r, "delete group 1");
    refused(&mut desk, "Kim", &["f 1", "dimmer 3"]);
}

#[test]
fn limits_hold_for_locks() {
    let mut desk = Desk::limited("locks");
    // Cue 1 of list 1 and preset 1 have lamps of others, and a group, a macro
    // and a snapshot nothing that a limit is about.
    for line in [
        "lock cue 1",
        "lock list 1",
        "lock preset 1",
        "lock group 1",
        "lock macro 1",
        "lock snapshot 1",
    ] {
        refused(&mut desk, "Kim", &[line]);
    }
    desk.work("Kim", &["lock preset 2"]).unwrap();
    refused(&mut desk, "Max", &["lock list 2"]);
    desk.work("Max", &["lock list 3"]).unwrap();
}

#[test]
fn palettes_and_group_recipes_respect_authored_scope() {
    let mut desk = Desk::limited("recipe-scope");
    assert!(desk
        .work(
            "Kim",
            &["clear", "f 1 thru 4", "cyan 30", "Store Palette Color 12"]
        )
        .is_ok());
    desk.work("Kim", &["palette-note color 12 Own colour", "clear"])
        .unwrap();
    run(&mut desk.r, "clear");
    run(&mut desk.r, "f 5 thru 8");
    run(&mut desk.r, "cyan 30");
    run(&mut desk.r, "Store Palette Color 14");
    refused(&mut desk, "Kim", &["palette-note color 14 Not mine"]);
    let before = desk.r.show();
    assert!(desk
        .work("Kim", &["f 5 thru 8", "Color 12", "Store Palette Color 13"])
        .is_err());
    assert_eq!(desk.r.show(), before);
    assert!(desk
        .work(
            "Kim",
            &["clear", "Group 1 Reference At 75", "list 3", "Store Cue 7"]
        )
        .is_ok());
    let before = desk.r.show();
    assert!(desk
        .work("Kim", &["Group 2 Reference At 60", "Store Cue 8"])
        .is_err());
    assert_eq!(desk.r.show(), before);
    assert!(desk.work("Lee", &["Group 1 Reference At 40"]).is_err());
    assert!(desk
        .work(
            "Max",
            &["clear", "Group 1 Reference At 50", "list 2", "Store Cue 8"]
        )
        .is_err());
}

#[test]
fn output_requires_unrestricted_change_rights() {
    let mut r = load();
    for right in [Right::Look, Right::Play] {
        assert!(r.allow_output(right).is_err());
    }
    assert!(r.allow_output(Right::Change).is_ok());
    let mut desk = Desk::limited("output");
    assert!(desk
        .r
        .as_user("Kim", "127.0.0.1", false, |r| r.allow_output(Right::Change))
        .unwrap()
        .is_err());
}
