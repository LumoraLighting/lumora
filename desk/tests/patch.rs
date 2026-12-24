//! Units of several types, and a patch that changes during a show.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::time::Duration;

use lumora_desk::runner::{Reply, Runner};
use lumora_engine::output::{Config, Destination, Output};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const LTX: &str = "robe-iforte-ltx-mode-1";

/// Every profile in the repository.
fn types() -> Types {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../profiles");
    let mut out = BTreeMap::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let file = file.unwrap().path();
        let name = file.file_stem().unwrap().to_str().unwrap().to_string();
        let profile = Profile::loads(&std::fs::read_to_string(&file).unwrap());
        out.insert(name, profile.unwrap());
    }
    out
}

fn open(show: &str) -> Result<Runner, String> {
    let rig = Rig::of_one_type(PATCH, FIXTURES, LTX, types()).unwrap();
    Runner::open(rig, show, 0)
}

fn empty() -> Runner {
    let units = Units::new();
    let types = types();
    Runner::open(Rig { units, types }, "[]", 0).unwrap()
}

fn run(r: &mut Runner, lines: &[&str]) -> String {
    let mut last = String::new();
    for line in lines {
        match r.command(line, 0) {
            Ok(Reply::Text(text)) => last = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    r.tick(0).unwrap();
    last
}

fn fails(r: &mut Runner, line: &str) -> String {
    let before = r.show();
    let error = r.command(line, 0).expect_err(line);
    assert_eq!(r.show(), before, "{line}");
    error
}

/// `n` channels from address `a` in the frame of the universe with this index.
fn at(r: &Runner, universe: usize, a: usize, n: usize) -> Vec<u8> {
    r.frames()[universe][a - 1..a - 1 + n].to_vec()
}

#[test]
fn one_colour_on_every_type() {
    let mut r = empty();
    assert!(r.frames().is_empty());
    r.tick(0).unwrap();
    run(
        &mut r,
        &[
            "patch 1 generic-dimmer 1.1",
            "patch 2 rgb 1.2",
            "patch 3 RGBW 1.5",
            "patch 4 dimmer-rgb 1.9",
            "patch 5 dimmer-rgbw 1.13",
            &format!("patch 6 {LTX} 1.18"),
            "f all",
        ],
    );
    // Dark until there is a dimmer value.
    assert_eq!(at(&r, 0, 1, 17)[..8], [0; 8]);
    // Orange. The dimmer has no colour and is left alone.
    let reply = run(&mut r, &["dimmer 100", "magenta 50", "yellow 100"]);
    assert_eq!(reply, "yellow 100 on 5 units");
    assert_eq!(at(&r, 0, 1, 1), [255]);
    assert_eq!(at(&r, 0, 2, 3), [255, 127, 0]);
    assert_eq!(at(&r, 0, 5, 4), [255, 127, 0, 0]);
    assert_eq!(at(&r, 0, 9, 4), [255, 255, 127, 0]);
    assert_eq!(at(&r, 0, 13, 5), [255, 255, 127, 0, 0]);
    assert_eq!(at(&r, 0, 18 + 13, 3), [0, 128, 255]);
    // The master and blackout reach all of them.
    run(&mut r, &["master 50"]);
    assert_eq!(at(&r, 0, 1, 5), [128, 128, 63, 0, 128]);
    run(&mut r, &["blackout"]);
    assert_eq!(at(&r, 0, 1, 10), [0, 0, 0, 0, 0, 0, 0, 0, 0, 255]);
    run(&mut r, &["blackout", "master 100"]);
    // A value that is spread, only over those that have it.
    run(&mut r, &["f 1 thru 5", "white 0 thru 100"]);
    assert_eq!((at(&r, 0, 8, 1)[0], at(&r, 0, 17, 1)[0]), (0, 255));

    // A preset goes on what can take it, and effects too.
    run(&mut r, &["preset warm", "clear", "f all", "use warm"]);
    assert_eq!(at(&r, 0, 2, 3), [255, 127, 0]);
    assert!(run(&mut r, &["chase dimmer 0"]).contains("of 6 units"));
    assert!(run(&mut r, &["wave cyan 100"]).contains("of 5 units"));
    assert!(run(&mut r, &["circle 20"]).contains("of 1 units"));
    run(&mut r, &["f 1"]);
    assert!(fails(&mut r, "cyan 50").contains("have no cyan"));
    assert!(fails(&mut r, "wave cyan 50").contains("cannot have an effect"));
    assert!(fails(&mut r, "circle 50").contains("cannot have an effect"));
    let v = r.view(0).unwrap();
    let all = v["attributes"].as_array().unwrap();
    let cyan = all.iter().find(|a| a["name"] == "cyan").unwrap();
    assert_eq!(cyan["available"], false);

    // The show can be opened without the rig it was made on. What is set by hand
    // would wait in a programmer that is paused.
    run(&mut r, &["clear"]);
    let show = r.show();
    let again = Runner::open(
        Rig {
            units: Units::new(),
            types: types(),
        },
        &show,
        0,
    )
    .unwrap();
    assert_eq!(again.show(), show);
    let rig = Rig {
        units: Units::new(),
        types: Types::new(),
    };
    assert!(Runner::open(rig, &show, 0)
        .err()
        .unwrap()
        .contains("no type"));
}

#[test]
fn units_continue_in_the_next_universe() {
    let mut r = empty();
    let reply = run(&mut r, &["patch 1-24 robe-iforte-ltx-mode-1 1.1"]);
    assert!(reply.contains("the last one at 3.271"), "{reply}");
    assert!(reply.contains("[1, 2, 3]"), "{reply}");
    let v = r.view(0).unwrap();
    let theirs = open("[]").unwrap().view(0).unwrap();
    for (a, b) in v["units"]
        .as_array()
        .unwrap()
        .iter()
        .zip(theirs["units"].as_array().unwrap())
    {
        assert_eq!(
            (&a["universe"], &a["address"]),
            (&b["universe"], &b["address"])
        );
    }
}

#[test]
fn wrong_patches_change_nothing() {
    let mut r = open("[]").unwrap();
    assert!(!r.show().contains("patch"));
    for (line, why) in [
        ("patch 25 rgb 1.486", "units 9 and 25 overlap at 1.486"),
        ("patch 25 rgb 1.511", "does not fit"),
        ("patch 25 rgb 0.1", "universes go from"),
        ("patch 25 rgb 64000.1", "universes go from"),
        ("patch 25 rgb 4.0", "does not fit"),
        ("patch 25 rgb 4.99999999999999999999", "for example"),
        ("patch 25 rgb 4.18446744073709551615", "does not fit"),
        (
            "patch 25 thru 26 rgb 4.18446744073709551615",
            "does not fit",
        ),
        ("patch 25 rgb 4", "for example"),
        ("patch 25 rgb", "for example"),
        ("patch 25 4.1", "is new"),
        ("patch 25 laser 4.1", "generic-rgbw"),
        ("patch 0 rgb 4.1", "not a unit number"),
        ("patch 30 thru 25 rgb 4.1", "lowest unit first"),
        ("patch 1000 thru 9000 rgb 4.1", "at most"),
        ("patch rgb", "not a unit number"),
        ("unpatch 25", "no such units"),
        ("unpatch 1 2", "for example"),
    ] {
        let error = fails(&mut r, line);
        assert!(error.contains(why), "{line}: {error}");
    }
    assert!(r.is_saved());
    // Files with a wrong patch do not open.
    let row = r#"{"unit":1,"fixture":"a","type":"generic-rgb","universe":1,"address":1}"#;
    let show = |rows: &str| open(&format!(r#"{{"cues":[],"patch":[{rows}]}}"#));
    assert_eq!(show(row).unwrap().universes(), [1]);
    assert!(show("").unwrap().universes().is_empty());
    for bad in [
        format!("{row},{row}"),
        format!("{row},{}", row.replace("\"unit\":1", "\"unit\":2")),
        row.replace("\"unit\":1", "\"unit\":0"),
        row.replace("\"address\":1", "\"address\":511"),
        row.replace("generic-rgb", "nope"),
        row.replace("\"a\"", "\"a\",\"new\":1"),
        "1".into(),
    ] {
        assert!(show(&bad).is_err(), "{bad}");
    }
}

#[test]
fn the_patch_changes_while_a_cue_plays() {
    let mut r = open("[]").unwrap();
    run(
        &mut r,
        &[
            "f 1 thru 4",
            "group four",
            "dimmer 100",
            "cyan 100",
            "pan 10 thru 90",
            "preset look as universal",
            "wave zoom 20",
            "store 1",
            "clear",
            "f 1",
            "group one",
            "dimmer 50",
            "store 2",
            "clear",
            "c 1",
        ],
    );
    let (show, frames) = (r.show(), r.frames().to_vec());
    assert_eq!(at(&r, 0, 53, 1), [255]);

    // Another address: everything else stays.
    run(&mut r, &["patch 1 5.100"]);
    assert_eq!(r.universes(), [1, 2, 3, 5]);
    assert_eq!((at(&r, 0, 53, 1), at(&r, 3, 152, 1)), (vec![0], vec![255]));

    // Another type keeps what it can do, and undo brings the rest back.
    let reply = run(&mut r, &["patch 1 rgb 5.100"]);
    assert!(reply.contains("values are gone from the cues"), "{reply}");
    assert_eq!(at(&r, 3, 100, 3), [0, 255, 255]);
    run(&mut r, &["f 1", "use look", "clear"]);
    // Opening the show again gives the same picture.
    let mut again = open(&r.show()).unwrap();
    run(&mut again, &["c 1"]);
    assert_eq!(again.frames(), r.frames());

    let reply = run(&mut r, &["unpatch 1 thru 2"]);
    assert!(reply.starts_with("2 units removed"), "{reply}");
    let v = r.view(0).unwrap();
    assert_eq!(v["units"].as_array().unwrap().len(), 22);
    assert_eq!(v["selection"].as_array().unwrap().len(), 0);
    assert_eq!(v["groups"].as_array().unwrap().len(), 1);
    assert_eq!(v["groups"][0]["units"], serde_json::json!([3, 4]));
    assert!(!r.show().contains("ltx-01") && !r.show().contains("ltx-02"));
    // A new unit with an old number has nothing from before.
    run(&mut r, &["patch 1 rgb 5.1"]);
    assert_eq!(at(&r, 3, 1, 3), [0, 0, 0]);

    // More undo than needed: the selection is not a step.
    run(&mut r, &["undo", "undo"]);
    while r.show() != show {
        run(&mut r, &["undo"]);
    }
    assert_eq!(r.frames(), frames);
    run(&mut r, &["redo"]);
    assert_eq!(r.universes(), [1, 2, 3, 5]);
    run(&mut r, &["unpatch 1-24"]);
    assert!(r.frames().is_empty());
    run(&mut r, &["s", "g", "undo"]);
    assert_eq!(r.universes(), [1, 2, 3, 5]);
}

#[test]
fn a_fade_out_ends_on_the_new_type() {
    let mut r = open("[]").unwrap();
    run(
        &mut r,
        &["f 1", "zoom 100", "dimmer 100", "store 1", "clear", "c 1"],
    );
    let mut slow = Runner::open(
        Rig::of_one_type(PATCH, FIXTURES, LTX, types()).unwrap(),
        &r.show(),
        4_000_000,
    )
    .unwrap();
    slow.command("c 1", 0).unwrap();
    slow.command("r", 5_000_000).unwrap();
    slow.command("patch 1 rgb 1.1", 6_000_000).unwrap();
    slow.tick(7_000_000).unwrap();
    let mid = slow.frames()[0][0];
    assert!((100..160).contains(&mid), "{mid}");
    slow.tick(10_000_000).unwrap();
    assert_eq!(slow.frames()[0][..3], [0, 0, 0]);
    let s = slow.view(10_000_000).unwrap();
    assert_eq!(s["fading"], false);
}

#[test]
fn output_follows_the_patch() {
    let rx = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    rx.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let SocketAddr::V4(to) = rx.local_addr().unwrap() else {
        unreachable!()
    };
    let mut config = Config::new(Ipv4Addr::LOCALHOST, vec![1], [7; 16]);
    config.destination = Destination::Unicast(to);
    let mut output = Output::new(config).unwrap();
    output.enable();
    let mut r = empty();
    r.attach(output).unwrap();
    let receive = || {
        let mut b = [0; 700];
        rx.recv(&mut b).unwrap();
        // Universe, options and the first channel.
        (u16::from_be_bytes([b[113], b[114]]), b[112], b[126])
    };
    // Universe 1 was never in use here, so it is ended at once.
    assert_eq!([receive(), receive(), receive()].map(|p| p.1), [0x40; 3]);
    run(&mut r, &["patch 1 dimmer 7.1", "f 1", "dimmer 100"]);
    let mut last = receive();
    while last.2 == 0 {
        last = receive();
    }
    assert_eq!(last, (7, 0, 255));
    run(&mut r, &["patch 1 8.1"]);
    assert_eq!(
        [receive(), receive(), receive()].map(|p| (p.0, p.1)),
        [(7, 0x40); 3]
    );
    assert_eq!(receive(), (8, 0, 255));
}
