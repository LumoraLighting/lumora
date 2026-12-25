//! Units with several start addresses.

use std::collections::BTreeMap;

use lumora_desk::canvas::Page;
use lumora_desk::gdtf::modes;
use lumora_desk::runner::{Reply, Runner};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};
use serde_json::json;

const APART: &str = include_str!("../../profiles/generic-rgb-separate-dimmer.json");
const RGB: &str = include_str!("../../profiles/generic-rgb.json");

fn types() -> Types {
    let load = |t: &str| Profile::loads(t).unwrap();
    BTreeMap::from([
        ("generic-apart".to_string(), load(APART)),
        ("generic-rgb".to_string(), load(RGB)),
    ])
}

fn open(show: &str) -> Result<Runner, String> {
    let units = Units::new();
    let types = types();
    Runner::open(Rig { units, types }, show, 0)
}

fn run(r: &mut Runner, lines: &[&str]) -> String {
    run_at(r, 0, lines)
}

fn run_at(r: &mut Runner, t: i64, lines: &[&str]) -> String {
    let mut last = String::new();
    for line in lines {
        match r.command(line, t) {
            Ok(Reply::Text(text)) => last = text,
            other => panic!("{line}: {other:?}"),
        }
    }
    r.tick(t).unwrap();
    last
}

/// The channels that are not 0, by universe and address.
fn lit(r: &Runner) -> Vec<(i64, usize, u8)> {
    let frames = r.universes().iter().copied().zip(r.frames());
    let on = frames.flat_map(|(u, f)| {
        let on = f.iter().enumerate().filter(|(_, &b)| b > 0);
        on.map(move |(i, &b)| (u, i + 1, b)).collect::<Vec<_>>()
    });
    on.collect()
}

#[test]
fn every_part_is_where_it_is_patched() {
    let mut r = open("[]").unwrap();
    let said = run(&mut r, &["patch 1 thru 3 apart 1.506 3.512"]);
    assert_eq!(
        said,
        "units 1 to 3 are patched as generic-apart from 1.506 and 3.512, the last one at 2.1 and 4.2. Universes: [1, 2, 3, 4]"
    );
    assert_eq!(
        run(&mut r, &["patch"]),
        "unit 1: 1.506 and 3.512 generic-apart\nunit 2: 1.509 and 4.1 generic-apart\nunit 3: 2.1 and 4.2 generic-apart"
    );
    assert!(run(&mut r, &["types"]).contains("3 and 1 channels"));
    run(
        &mut r,
        &["f 1 + 3", "dimmer 100", "cyan 100", "f 3", "yellow 100"],
    );
    let white = [
        (1, 507),
        (1, 508),
        (1, 509),
        (1, 510),
        (1, 511),
        (2, 2),
        (3, 512),
        (4, 2),
    ];
    assert_eq!(lit(&r), white.map(|(u, a)| (u, a, 255)));

    // Cues stay when a unit moves, and blackout reaches the dimmer.
    run(&mut r, &["store 1", "clear", "c 1"]);
    // After the fade.
    let t = 10_000_000;
    r.tick(t).unwrap();
    let said = run_at(&mut r, t, &["patch 1 9.1 9.4"]);
    assert!(
        said.starts_with("unit 1 is patched again at 9.1 and 9.4"),
        "{said}"
    );
    let at_nine: Vec<_> = lit(&r).into_iter().filter(|c| c.0 == 9).collect();
    assert_eq!(at_nine, [(9, 2, 255), (9, 3, 255), (9, 4, 255)]);
    run_at(&mut r, t, &["blackout"]);
    assert!(lit(&r).iter().all(|c| c.0 != 9 || c.1 != 4));

    // The show keeps the addresses, and undo knows them.
    let again = open(&r.show()).unwrap();
    let units = again.view(0).unwrap()["units"].clone();
    assert_eq!(
        (&units[0]["address"], &units[0]["more"]),
        (&json!(1), &json!([[9, 4]]))
    );
    run_at(&mut r, t, &["undo"]);
    let units = r.view(t).unwrap()["units"].clone();
    assert_eq!(units[0]["more"], json!([[3, 512]]));
    // Another type with one address.
    run_at(&mut r, t, &["patch 1 rgb 9.1"]);
    assert_eq!(r.view(t).unwrap()["units"][0]["more"], json!([]));
    assert!(!r.show().contains("null"));
}

#[test]
fn addresses_that_do_not_fit_are_refused() {
    let mut r = open("[]").unwrap();
    run(&mut r, &["patch 1 thru 2 apart 1.1 2.1", "patch 3 rgb 3.1"]);
    let before = r.show();
    for (line, why) in [
        (
            "patch 4 apart 4.1",
            "2 start addresses, with 3 and 1 channels",
        ),
        ("patch 4 apart 4.1 5.1 6.1", "2 start addresses"),
        ("patch 1 4.1", "2 start addresses"),
        ("patch 4 rgb 4.1 5.1", "one start address"),
        ("patch 3 4.1 5.1", "one start address"),
        ("patch 1 thru 3 5.1 6.1", "one start address"),
        (
            "patch 4 apart 4.1 4.3",
            "the parts of unit 4 overlap at 4.3",
        ),
        ("patch 4 apart 4.1 2.2", "units 2 and 4 overlap at 2.2"),
        ("patch 4 thru 5 apart 4.1 4.4", "overlap"),
        (
            "patch 4 apart 4.1 4.513",
            "does not fit at 4.513, it has 1 channels there",
        ),
        ("patch 4 apart 4.1 0.1", "universes go from 1"),
        ("patch 4 apart 4.1 x", "for example"),
        ("patch 4 apart", "for example"),
        (
            "patch 4 thru 5 apart 4.1 18446744073709551615.512",
            "universes",
        ),
    ] {
        let error = r.command(line, 0).expect_err(line);
        assert!(error.contains(why), "{line}: {error}");
        assert_eq!(r.show(), before, "{line}");
    }

    let show = |more: &str| {
        format!(
            r#"{{"patch":[{{"unit":1,"fixture":"a","type":"generic-apart","universe":1,"address":1{more}}}]}}"#
        )
    };
    assert!(open(&show(r#","more":[{"universe":1,"address":4}]"#)).is_ok());
    for bad in [
        "",
        r#","more":[]"#,
        r#","more":null"#,
        r#","more":[[1,4]]"#,
        r#","more":[{"universe":1}]"#,
        r#","more":[{"universe":1,"address":3}]"#,
        r#","more":[{"universe":1,"address":4,"x":1}]"#,
        r#","more":[{"universe":1,"address":4},{"universe":1,"address":5}]"#,
        r#","mode":[{"universe":1,"address":4}]"#,
    ] {
        assert!(open(&show(bad)).is_err(), "{bad}");
    }
}

#[test]
fn a_rig_folder_can_have_parts() {
    let row = |u, a, c, part| json!({ "fixture": "a", "universe": u, "address": a, "channels": c, "part": part });
    let fixtures = r#"{"a":7}"#;
    let rig = |rows: serde_json::Value| {
        Rig::of_one_type(&rows.to_string(), fixtures, "generic-apart", types())
    };
    let good = rig(json!([row(5, 1, 1, 2), row(1, 1, 3, 1)]));
    let good = good.map(|r| r.units[&7].starts().collect::<Vec<_>>());
    assert_eq!(good, Ok(vec![(1, 1), (5, 1)]));
    assert!(rig(json!([row(1, 1, 3, 1)])).is_err());
    assert!(rig(json!([row(1, 1, 3, 1), row(5, 1, 1, 3)])).is_err());
    assert!(rig(json!([row(1, 1, 1, 1), row(5, 1, 3, 2)])).is_err());
}

#[test]
fn a_gdtf_file_says_what_is_at_each_address() {
    let channel = |dmx_break: &str, offset: &str, geometry: &str, attribute: &str| {
        format!(
            r#"<DMXChannel DMXBreak="{dmx_break}" Offset="{offset}" Geometry="{geometry}"><LogicalChannel Attribute="{attribute}"><ChannelFunction Attribute="{attribute}" Default="0/1"/></LogicalChannel></DMXChannel>"#
        )
    };
    let file = |channels: String| {
        format!(
            r#"<GDTF><FixtureType Name="Two" Manufacturer="A"><Geometries><Geometry Name="Body">
            <GeometryReference Geometry="Cell"><Break DMXBreak="1" DMXOffset="3"/><Break DMXBreak="4" DMXOffset="1"/></GeometryReference>
            <GeometryReference Geometry="Cell"><Break DMXBreak="1" DMXOffset="6"/><Break DMXBreak="4" DMXOffset="2"/></GeometryReference>
            </Geometry><Geometry Name="Cell"/></Geometries>
            <DMXModes><DMXMode Name="M" Geometry="Body"><DMXChannels>{channels}</DMXChannels></DMXMode></DMXModes></FixtureType></GDTF>"#
        )
    };
    let import = |channels: String| modes(&file(channels)).unwrap().remove(0).1;
    // The addresses go by number, not by the order in the file.
    let made = import(
        channel("4", "1", "Cell", "Dimmer")
            + &channel("1", "1,2", "Body", "Tilt")
            + &channel("1", "1", "Cell", "ColorAdd_R")
            + &channel("1", "2", "Cell", "ColorAdd_G")
            + &channel("1", "3", "Cell", "ColorAdd_B"),
    )
    .unwrap();
    assert_eq!(made.profile.parts(), [8, 2]);
    let at = |name: &str| {
        let all = made.profile.attributes();
        let a = all.into_iter().find(|a| a.name == name).expect(name);
        (a.coarse, a.fine)
    };
    assert_eq!(at("tilt"), (1, Some(2)));
    assert_eq!((at("cyan.1"), at("yellow.2")), ((3, None), (8, None)));
    assert_eq!((at("dimmer.1"), at("dimmer.2")), ((9, None), (10, None)));
    let note = "It has 2 start addresses, with 8 and 2 channels";
    assert!(
        made.notes.iter().any(|n| n.starts_with(note)),
        "{:?}",
        made.notes
    );
    assert_eq!(Profile::loads(&made.profile.dumps()).unwrap(), made.profile);

    // The same offset at two addresses is two channels. Each has room for 512.
    let two =
        |offset: &str| channel("1", offset, "Body", "Zoom") + &channel("2", offset, "Body", "Zoom");
    let made = import(two("512")).unwrap();
    assert_eq!(
        (made.profile.parts(), made.profile.channels()),
        (&[512, 512][..], 1024)
    );
    assert!(made.profile.has("zoom_1") && made.profile.has("zoom_2"));
    assert!(import(two("513")).unwrap_err().contains("room for 512"));
}

/// Parts of the canvas, not of a unit.
fn pages(part: serde_json::Value) -> Vec<Page> {
    serde_json::from_value(json!([{ "id": "a", "name": "Show", "parts": [part] }])).unwrap()
}

#[test]
fn a_pinned_part_is_kept_in_the_show() {
    let part = json!({ "type": "go", "x": 0, "y": 0, "w": 100, "h": 100, "pinned": true });
    let count = |r: &Runner| r.view(0).unwrap()["pages"]["count"].as_u64().unwrap();
    let kept = |r: &Runner| r.view(0).unwrap()["pages"]["pages"][0]["parts"][0]["pinned"].clone();
    let mut r = open("[]").unwrap();
    r.set_pages(count(&r), pages(part)).unwrap();
    // Undo of a change to the light leaves it.
    run(&mut r, &["patch 1 rgb 1.1", "undo"]);
    let mut again = open(&r.show()).unwrap();
    assert_eq!(kept(&again), json!(true));
    // Changes that were not saved have it too.
    again.set_pages(count(&again), Vec::new()).unwrap();
    again.recover(&r.show(), 0).unwrap();
    assert_eq!(kept(&again), json!(true));
}

#[test]
fn a_part_without_the_field_is_not_pinned() {
    for field in ["", r#","pinned":false"#] {
        let show = format!(
            r#"{{"patch":[],"pages":[{{"id":"a","name":"Show","parts":[{{"type":"go","x":0,"y":0,"w":100,"h":100{field}}}]}}]}}"#
        );
        let r = open(&show).unwrap();
        let part = r.view(0).unwrap()["pages"]["pages"][0]["parts"][0].clone();
        assert_eq!(part["type"], "go");
        assert!(part.get("pinned").is_none());
        assert!(!r.show().contains("pinned"));
    }
}
