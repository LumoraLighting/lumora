//! Fixtures from MVR files. The files are made here.

use std::io::{Cursor, Write};

use lumora_desk::mvr::{read, Address, Fixture};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::show::Place;

const NAME: &str = "GeneralSceneDescription.xml";
const IDENTITY: &str = "{1,0,0}{0,1,0}{0,0,1}{0,0,0}";

fn zipped(name: &str, data: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(name, options).unwrap();
    zip.write_all(data).unwrap();
    zip.finish().unwrap().into_inner()
}

fn scene(layers: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><GeneralSceneDescription verMajor="1" verMinor="6">
        <Scene><Layers>{layers}</Layers></Scene></GeneralSceneDescription>"#
    )
}

fn mvr(layers: &str) -> Vec<u8> {
    zipped(NAME, scene(layers).as_bytes())
}

fn node(kind: &str, name: &str, inside: &str) -> String {
    format!(r#"<{kind} name="{name}">{inside}</{kind}>"#)
}

fn list(inside: &str) -> String {
    format!("<ChildList>{inside}</ChildList>")
}

fn matrix(text: &str) -> String {
    format!("<Matrix>{text}</Matrix>")
}

/// A layer with these objects.
fn layer(inside: &str) -> String {
    node("Layer", "Layer", &list(inside))
}

/// A file with one fixture that has this inside of it.
fn one(inside: &str) -> Result<Fixture, String> {
    let mut all = read(&mvr(&layer(&node("Fixture", "Spot", inside))))?;
    assert_eq!(all.len(), 1);
    Ok(all.remove(0))
}

fn placed(text: &str) -> Place {
    one(&matrix(text)).unwrap().place
}

fn refused(text: &str) -> String {
    one(&matrix(text)).unwrap_err()
}

fn place(at: [f64; 3], turn: [f64; 3]) -> Place {
    let ([x, y, z], [rx, ry, rz]) = (at, turn);
    Place {
        x,
        y,
        z,
        rx,
        ry,
        rz,
    }
}

type Turn = [[f64; 3]; 3];

/// The columns of Rz * Ry * Rx, made by turning the axes one step at a time.
fn axes(rx: f64, ry: f64, rz: f64) -> Turn {
    // Turns the part of `v` in the plane from axis `a` to axis `b`.
    let turn = |v: &mut [f64; 3], a: usize, b: usize, degrees: f64| {
        let (s, c) = degrees.to_radians().sin_cos();
        (v[a], v[b]) = (c * v[a] - s * v[b], s * v[a] + c * v[b]);
    };
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|mut v| {
        turn(&mut v, 1, 2, rx);
        turn(&mut v, 2, 0, ry);
        turn(&mut v, 0, 1, rz);
        v
    })
}

/// As programs write it, with six decimals.
fn written(axes: Turn) -> String {
    let row = |r: [f64; 3]| format!("{{{:.6},{:.6},{:.6}}}", r[0], r[1], r[2]);
    let axes: String = axes.into_iter().map(row).collect();
    axes + "{0,0,0}"
}

#[test]
fn a_fixture_has_all_that_the_file_says() {
    let got = one(r#"<Matrix>{1,0,0}{0,1,0}{0,0,1}{1500,-2000.5,6000}</Matrix>
        <GDTFSpec>Robe@Spot.gdtf</GDTFSpec><GDTFMode>Mode 1</GDTFMode>
        <FixtureID>101</FixtureID><UnitNumber>7</UnitNumber>
        <Addresses><Address break="0">45</Address><Address break="1">513</Address>
        <Address break="2">3.512</Address><Address break="3">1024</Address>
        <Address break="4">0</Address><Network geometry="x"/></Addresses>"#)
    .unwrap();
    let at = |dmx_break, universe, channel| Address {
        dmx_break,
        universe,
        channel,
    };
    let want = Fixture {
        number: Some(101),
        name: "Spot".into(),
        addresses: vec![at(0, 1, 45), at(1, 2, 1), at(2, 3, 512), at(3, 2, 512)],
        gdtf: Some("Robe@Spot.gdtf".into()),
        mode: Some("Mode 1".into()),
        place: place([1.5, -2.0005, 6.0], [0.0; 3]),
    };
    assert_eq!(got, want);
}

#[test]
fn a_fixture_without_number_or_matrix() {
    let number = |inside: &str| one(inside).unwrap().number;
    let got = one("").unwrap();
    assert_eq!(got.number, None);
    assert_eq!(got.addresses, []);
    assert_eq!((got.gdtf, got.mode), (None, None));
    assert_eq!(got.place, Place::default());
    assert_eq!(number("<UnitNumber>7</UnitNumber>"), Some(7));
    assert_eq!(number("<FixtureID/><UnitNumber>7</UnitNumber>"), Some(7));
    // Not a number, so the unit number counts.
    for id in ["", "A12", "1.5", "+5", "-3", "0", "99999999999"] {
        let id = format!("<FixtureID>{id}</FixtureID>");
        assert_eq!(number(&id), None, "{id}");
        let both = format!("{id}<UnitNumber>7</UnitNumber>");
        assert_eq!(number(&both), Some(7), "{id}");
    }
    assert_eq!(number("<UnitNumber>0</UnitNumber>"), None);
}

#[test]
fn turns_about_each_axis() {
    let turned = |turn| place([0.0; 3], turn);
    // x goes to y: a quarter turn about z.
    let got = placed("{0,1,0}{-1,0,0}{0,0,1}{0,0,0}");
    assert_eq!(got, turned([0.0, 0.0, 90.0]));
    // y goes to z: about x.
    let got = placed("{1,0,0}{0,0,1}{0,-1,0}{0,0,0}");
    assert_eq!(got, turned([90.0, 0.0, 0.0]));
    // z goes to x: about y.
    let got = placed("{0,0,-1}{0,1,0}{1,0,0}{0,0,0}");
    assert_eq!(got, turned([0.0, 90.0, 0.0]));
    for angle in [-135.0, -90.0, -30.0, 45.0, 89.0, 180.0] {
        assert_eq!(
            placed(&written(axes(angle, 0.0, 0.0))),
            turned([angle, 0.0, 0.0])
        );
        assert_eq!(
            placed(&written(axes(0.0, 0.0, angle))),
            turned([0.0, 0.0, angle])
        );
    }
    let got = placed(&written(axes(0.0, -40.0, 0.0)));
    assert_eq!(got, turned([0.0, -40.0, 0.0]));
    // -180 and -0 read as other turns than they are.
    let got = placed("{1,-0.0,0}{-0.0,-1,-0.0}{0,0,-1}{-0.0,0,-0.0}");
    assert_eq!(
        format!("{got:?}"),
        format!("{:?}", turned([180.0, 0.0, 0.0]))
    );
    let got = placed("{1,0,0}{0,0.000000001,1}{0,-1,0.000000001}{0,0,0}");
    assert_eq!(got.rx, 90.0);
}

/// Whether the angles of a place give these axes again.
fn same_turn(got: Place, want: Turn) {
    let made = axes(got.rx, got.ry, got.rz);
    let all = made.iter().flatten().zip(want.iter().flatten());
    for (a, b) in all {
        assert!((a - b).abs() < 1e-5, "{got:?}: {made:?} {want:?}");
    }
}

#[test]
fn turns_about_all_axes_and_straight_up_or_down() {
    for rx in [-170.0, -45.0, 0.0, 30.0, 100.0] {
        for ry in [-90.0, -89.999, -60.0, 0.0, 20.0, 89.999, 90.0, 120.0] {
            for rz in [-120.0, 0.0, 15.0, 90.0] {
                let want = axes(rx, ry, rz);
                same_turn(placed(&written(want)), want);
            }
        }
    }
    let got = placed(&written(axes(30.0, 90.0, 50.0)));
    assert_eq!(got, place([0.0; 3], [0.0, 90.0, 20.0]));
    let got = placed(&written(axes(30.0, -90.0, 50.0)));
    assert_eq!(got, place([0.0; 3], [0.0, -90.0, 80.0]));
}

#[test]
fn the_groups_and_layers_around_count() {
    // A truss a quarter turned about z, in a group, on a raised layer.
    let spot = node(
        "Fixture",
        "Spot",
        &(matrix("{1,0,0}{0,0,1}{0,-1,0}{1000,0,0}")
            // A fixture on a fixture.
            + &list(&node(
                "Fixture",
                "Cell",
                &matrix("{1,0,0}{0,1,0}{0,0,1}{0,200,0}"),
            ))),
    );
    let truss = node(
        "Truss",
        "Truss",
        &(matrix("{0,1,0}{-1,0,0}{0,0,1}{0,3000,0}") + &list(&spot)),
    );
    let group = node(
        "GroupObject",
        "Group",
        &(matrix("{1,0,0}{0,1,0}{0,0,1}{2000,0,500}") + &list(&truss)),
    );
    let raised = node(
        "Layer",
        "Raised",
        &(matrix("{1,0,0}{0,1,0}{0,0,1}{0,0,4000}") + &list(&group)),
    );
    // The next layer and object start from nothing again.
    let other = layer(&node("Fixture", "Floor", ""));
    let all = read(&mvr(&(raised + &other))).unwrap();
    let got: Vec<_> = all.iter().map(|f| (f.name.as_str(), f.place)).collect();
    let turned = [90.0, 0.0, 90.0];
    let want = [
        ("Spot", place([2.0, 4.0, 4.5], turned)),
        // Its y axis points up.
        ("Cell", place([2.0, 4.0, 4.7], turned)),
        ("Floor", Place::default()),
    ];
    assert_eq!(got, want);
}

#[test]
fn scale_is_left_out_but_mirrors_are_refused() {
    let got = placed("{0,2,0}{-3,0,0}{0,0,0.5}{1000,0,0}");
    assert_eq!(got, place([1.0, 0.0, 0.0], [0.0, 0.0, 90.0]));
    // The scale of a group moves what is inside.
    let spot = node(
        "Fixture",
        "Spot",
        &matrix("{1,0,0}{0,1,0}{0,0,1}{1000,0,0}"),
    );
    let group = node(
        "GroupObject",
        "Group",
        &(matrix("{2,0,0}{0,2,0}{0,0,2}{0,0,0}") + &list(&spot)),
    );
    let all = read(&mvr(&layer(&group))).unwrap();
    assert_eq!(all[0].place, place([2.0, 0.0, 0.0], [0.0; 3]));

    assert!(refused("{-1,0,0}{0,1,0}{0,0,1}{0,0,0}").contains("mirrored"));
    assert!(refused("{0,0,0}{0,0,0}{0,0,0}{0,0,0}").contains("flat"));
    assert!(refused("{1,0,0}{0,1,0}{0,0,0}{0,0,0}").contains("flat"));
    assert!(refused("{1,0,0}{1,1,0}{0,0,1}{0,0,0}").contains("skewed"));
    assert!(refused("{1,0,0}{1,0,0}{0,0,1}{0,0,0}").contains("skewed"));
}

#[test]
fn places_beyond_the_limits_are_refused() {
    let at = |o: &str| format!("{{1,0,0}}{{0,1,0}}{{0,0,1}}{{{o}}}");
    let got = placed(&at("1000000,-1000000,0"));
    assert_eq!((got.x, got.y), (1000.0, -1000.0));
    let error = refused(&at("0,0,1000001"));
    assert!(
        error.contains("Spot") && error.contains("1000 metres"),
        "{error}"
    );
    // Each is near enough, but not the two together.
    let spot = node("Fixture", "Spot", &matrix(&at("600000,0,0")));
    let group = node(
        "GroupObject",
        "Group",
        &(matrix(&at("600000,0,0")) + &list(&spot)),
    );
    assert!(read(&mvr(&layer(&group))).is_err());
    // Numbers that stop being numbers when they are put together.
    let huge = "{1e300,0,0}{0,1e300,0}{0,0,1e300}{0,0,0}";
    let spot = node("Fixture", "Spot", &matrix(huge));
    let group = node("GroupObject", "Group", &(matrix(huge) + &list(&spot)));
    assert!(read(&mvr(&layer(&group))).is_err());
}

#[test]
fn broken_files_are_refused_with_a_reason() {
    let error = |file: &[u8]| read(file).unwrap_err();
    for bad in [&b""[..], b"PK", b"hello", &zipped("other.xml", b"x")] {
        assert!(error(bad).contains("not an MVR file"));
    }
    let good = mvr("");
    assert!(error(&good[..good.len() / 2]).contains("not an MVR file"));
    let inner = |data: &[u8]| error(&zipped(NAME, data));
    assert!(inner(b"<GeneralSceneDescription>").contains("cannot be read"));
    assert!(inner(b"<GDTF/>").contains("no scene description"));
    assert!(inner(b"<GeneralSceneDescription/>").contains("no layers"));
    assert!(inner(&[0xff, 0xfe]).contains("UTF-8"));
    // Entities can make a small file enormous, so they are not allowed.
    let bomb = br#"<!DOCTYPE a [<!ENTITY b "bbbb">]><GeneralSceneDescription>&b;</GeneralSceneDescription>"#;
    assert!(inner(bomb).contains("cannot be read"));

    for bad in [
        "",
        "1,0,0",
        "{1,0,0}{0,1,0}{0,0,1}",
        "{1,0,0}{0,1,0}{0,0,1}{0,0}",
        "{1,0,0}{0,1,0}{0,0,1}{0,0,0,0}",
        "{1,0,0}{0,1,0}{0,0,1}{0,0,0}{0,0,0}",
        "{1,0,0}{0,1,0}{0,0,1}{0,0,x}",
        "{1,0,0}{0,1,0}{0,0,1}{0,0,NaN}",
        "{inf,0,0}{0,1,0}{0,0,1}{0,0,0}",
    ] {
        assert!(refused(bad).contains("matrix"), "{bad}");
    }
    let spaced = format!(" {} ", IDENTITY.replace('}', "} \n").replace(',', " , "));
    assert_eq!(placed(&spaced), Place::default());

    let address = |more: &str, text: &str| {
        one(&format!(
            "<Addresses><Address {more}>{text}</Address></Addresses>"
        ))
    };
    for bad in ["", "x", "-1", "1.0", "1.513", "0.1", "1.2.3", "4294967296"] {
        let error = address("", bad).unwrap_err();
        assert!(error.contains("DMX address"), "{bad}: {error}");
    }
    assert!(address(r#"break="x""#, "1")
        .unwrap_err()
        .contains("DMX break"));
    let two = "<Addresses><Address>1</Address><Address break=\"0\">9</Address></Addresses>";
    assert!(one(two).unwrap_err().contains("two addresses"));
}

#[test]
fn files_made_to_do_harm_are_refused() {
    let large = zipped(NAME, &vec![b' '; 64 * 1024 * 1024 + 1]);
    assert!(large.len() < 1_000_000);
    assert!(read(&large).unwrap_err().contains("too large"));

    // The layer is the first of the levels.
    let nested = |levels: usize| {
        let mut inside = node("Fixture", "Spot", "");
        for _ in 2..levels {
            inside = node("GroupObject", "Group", &list(&inside));
        }
        read(&mvr(&layer(&inside)))
    };
    assert_eq!(nested(32).unwrap().len(), 1);
    assert!(nested(33).unwrap_err().contains("too deeply"));
    let deep = "<a>".repeat(200_000) + &"</a>".repeat(200_000);
    assert_eq!(read(&mvr(&deep)).unwrap(), []);
    let deep = layer(&("<a><ChildList>".repeat(100_000) + &"</ChildList></a>".repeat(100_000)));
    assert!(read(&mvr(&deep)).unwrap_err().contains("too deeply"));

    let many = |n: usize| read(&mvr(&layer(&"<Fixture/>".repeat(n))));
    assert_eq!(many(4096).unwrap().len(), 4096);
    assert!(many(4097).unwrap_err().contains("too many fixtures"));
}

#[test]
fn many_attributes_are_refused_before_parsing() {
    let many = |n: usize| (0..n).map(|i| format!(" a{i}='>'")).collect::<String>();
    let with = |inside: &str| read(&mvr(&layer(inside)));
    let spot = |n| format!("<Fixture{}/>", many(n));
    assert_eq!(with(&spot(128)).unwrap().len(), 1);
    let error = with(&spot(129)).unwrap_err();
    assert!(error.contains("too many attributes"), "{error}");
    // This would take minutes to parse.
    let slow = format!("<a{}/>", many(60_000)).repeat(10);
    assert!(with(&slow).unwrap_err().contains("too many attributes"));
    // Not attributes: in values, comments, CDATA and instructions.
    // A value cannot hold `<` itself, but it can hold `>` and `=`.
    let signs = "= > ".repeat(500);
    let harmless = format!(
        r#"<Fixture name="{signs}'" b='{signs}"'><!-- ' " <x {signs} -> --><![CDATA[" <x {signs} ]>]]>
        <?note " <x {signs} > ?><FixtureID>1</FixtureID></Fixture>"#
    );
    assert_eq!(with(&harmless).unwrap()[0].number, Some(1));

    let spaces = |n: usize| {
        let inside: String = (0..n).map(|i| format!("<a xmlns:n{i} = 'u'/>")).collect();
        with(&inside)
    };
    assert_eq!(spaces(128).unwrap(), []);
    assert!(spaces(129).unwrap_err().contains("too many namespaces"));
}

#[test]
fn comments_do_not_hide_values() {
    let got = one("<FixtureID><!--c-->1<!--c-->2</FixtureID>
        <GDTFSpec><!--c-->a.gdtf</GDTFSpec><GDTFMode>Mode<!--c--> 1</GDTFMode>
        <Matrix><!--c-->{1,0,0}{0,1,0}<!--c-->{0,0,1}{1000,0,0}</Matrix>
        <Addresses><Address><!--c-->4<!--c-->5</Address></Addresses>")
    .unwrap();
    assert_eq!(got.number, Some(12));
    assert_eq!(got.gdtf.as_deref(), Some("a.gdtf"));
    assert_eq!(got.mode.as_deref(), Some("Mode 1"));
    assert_eq!(got.place, place([1.0, 0.0, 0.0], [0.0; 3]));
    assert_eq!(got.addresses[0].channel, 45);
}

#[test]
fn three_decimals_are_enough() {
    let short = |a: Turn| {
        let row = |r: [f64; 3]| format!("{{{:.3},{:.3},{:.3}}}", r[0], r[1], r[2]);
        let axes: String = a.into_iter().map(row).collect();
        axes + "{0,0,0}"
    };
    // Also close to straight up and down, where the decimals say the least.
    let tilts = [
        -90.0, -89.97, -71.0, -33.0, 0.0, 12.0, 58.0, 89.9, 89.97, 90.0,
    ];
    for rx in (-180..180).step_by(23) {
        for ry in tilts {
            for rz in (-180..180).step_by(19) {
                let want = axes(rx.into(), ry, rz.into());
                let got = placed(&short(want));
                let made = axes(got.rx, got.ry, got.rz);
                for (a, b) in made.iter().flatten().zip(want.iter().flatten()) {
                    assert!((a - b).abs() < 3e-3, "{rx} {ry} {rz}: {got:?}");
                }
            }
        }
    }
    assert!(refused("{1,0,0}{0.01,1,0}{0,0,1}{0,0,0}").contains("skewed"));
    assert!(refused("{0.707,0.707,0}{0.707,-0.707,0}{0,0,1}{0,0,0}").contains("mirrored"));
    assert!(refused("{0.707,0.707,0}{0.000,0.000,0}{0,0,1}{0,0,0}").contains("flat"));
}

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

/// A desk with units 1 to 24, none of which has a place.
fn desk() -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap()
}

/// A fixture with this number, as many metres along x as said.
fn numbered(name: &str, number: &str, x: i32) -> String {
    let at = matrix(&format!("{{1,0,0}}{{0,1,0}}{{0,0,1}}{{{x}000,0,6000}}"));
    node(
        "Fixture",
        name,
        &format!("{at}<FixtureID>{number}</FixtureID>"),
    )
}

/// What the desk says when it gets this file: the reply and the notes.
fn get_places(r: &mut Runner, fixtures: &str) -> (String, Vec<String>) {
    let fixtures = read(&mvr(&layer(fixtures))).unwrap();
    let got = r.places_from_mvr(&fixtures, 0).unwrap();
    let notes = got["notes"].as_array().unwrap().iter();
    let notes = notes.map(|n| n.as_str().unwrap().to_string()).collect();
    (got["reply"].as_str().unwrap().to_string(), notes)
}

fn text(r: &mut Runner, line: &str) -> Result<String, String> {
    match r.command(line, 0)? {
        Reply::Text(t) => Ok(t),
        _ => panic!("{line}"),
    }
}

fn x_of(r: &Runner, unit: usize) -> Option<f64> {
    r.view(0).unwrap()["units"][unit - 1]["place"]["x"].as_f64()
}

#[test]
fn units_get_the_places_of_their_numbers_in_one_undo_step() {
    let mut r = desk();
    text(&mut r, "place 3 9 9 9").unwrap();
    let before = r.snapshot();
    let file = [
        numbered("A", "1", 1),
        numbered("B", "2", 2),
        numbered("C", "3", 3),
    ]
    .concat();
    let (reply, notes) = get_places(&mut r, &file);
    assert_eq!(reply, "3 units got a place");
    assert_eq!(notes, [""; 0]);
    let got = [1, 2, 3, 4].map(|n| x_of(&r, n));
    assert_eq!(got, [Some(1.0), Some(2.0), Some(3.0), None]);
    assert_eq!(r.snapshot().patch, before.patch);
    assert!(!r.is_saved());

    assert_eq!(
        text(&mut r, "undo").unwrap(),
        "undone: places from an MVR file"
    );
    assert_eq!(r.snapshot(), before);
    text(&mut r, "redo").unwrap();
    assert_eq!(x_of(&r, 3), Some(3.0));
}

#[test]
fn unknown_repeated_and_missing_numbers_are_named() {
    let mut r = desk();
    let file = [
        numbered("A", "1", 1),
        numbered("Twice", "2", 2),
        numbered("Again", "2", 5),
        numbered("Away", "100", 1),
        numbered("Away", "101", 1),
        numbered("Away", "102", 1),
        numbered("Away", "200", 1),
        numbered("Far", "300", 1),
        numbered("Far", "300", 2),
        node("Fixture", "Haze", ""),
        node("Fixture", "", ""),
    ]
    .concat();
    let (reply, notes) = get_places(&mut r, &file);
    assert_eq!(reply, "1 unit got a place");
    assert_eq!(
        notes,
        [
            "Not patched: 100-102, 200",
            "In the file more than once, so not used: 2, 300",
            "Without a number: Haze, (no name)",
        ]
    );
    assert_eq!((x_of(&r, 1), x_of(&r, 2)), (Some(1.0), None));
}

#[test]
fn a_file_that_fits_no_unit_makes_no_undo_step() {
    let mut r = desk();
    text(&mut r, "place 1 7 0 0").unwrap();
    let (reply, notes) = get_places(&mut r, &numbered("A", "100", 1));
    assert_eq!(reply, "No unit got a place");
    assert_eq!(notes, ["Not patched: 100"]);
    let (_, notes) = get_places(&mut r, "");
    assert_eq!(notes, ["The file has no fixtures"]);
    // Nor does one that says what the show says already.
    let same = node(
        "Fixture",
        "A",
        &(matrix("{1,0,0}{0,1,0}{0,0,1}{7000,0,0}") + "<FixtureID>1</FixtureID>"),
    );
    assert_eq!(get_places(&mut r, &same).0, "1 unit got a place");
    assert!(text(&mut r, "undo").unwrap().contains("place 1 7 0 0"));
}

#[test]
fn a_long_reply_stays_short() {
    let mut r = desk();
    // Every other number, so that none of them run together.
    let unknown = (0..2000).map(|i| numbered("A", &(100 + 2 * i).to_string(), 0));
    let long = "x".repeat(100);
    let nameless = (0..2000).map(|_| node("Fixture", &long, ""));
    let (_, notes) = get_places(&mut r, &unknown.chain(nameless).collect::<String>());
    assert!(notes[0].starts_with("Not patched: 100, 102, "));
    assert!(notes[0].ends_with(", 138 and 1980 more"), "{}", notes[0]);
    assert!(notes[1].ends_with("... and 1990 more"), "{}", notes[1]);
    assert!(notes.iter().all(|n| n.len() < 600));
}

#[test]
fn places_end_what_a_recording_could_redo() {
    let mut r = desk();
    for line in ["record", "f 1", "dimmer 50", "undo"] {
        text(&mut r, line).unwrap();
    }
    get_places(&mut r, &numbered("A", "1", 1));
    for line in ["undo", "redo", "macro 1 probe"] {
        text(&mut r, line).unwrap();
    }
    let kept = r.snapshot().dumps();
    assert!(kept.contains("\"probe\""), "{kept}");
    assert!(!kept.contains("dimmer 50"), "{kept}");

    // A file that changes nothing is no step, so Redo still can.
    for line in ["record", "f 1", "dimmer 50", "undo"] {
        text(&mut r, line).unwrap();
    }
    get_places(&mut r, &numbered("A", "100", 1));
    for line in ["redo", "macro 2 again"] {
        text(&mut r, line).unwrap();
    }
    assert!(r.snapshot().dumps().contains("dimmer 50"));
}
