//! Types from GDTF files. The files are made here.

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};

use lumora_desk::colour;
use lumora_desk::colour_library::{store_lamp, Library};
use lumora_desk::gdtf::{colour_data, description, modes, Colour, Imported};
use lumora_desk::spectra::{Quality, MAX_POINTS};
use lumora_engine::profile::{Profile, Transition};
use serde_json::Value;

fn channel(offset: &str, more: &str, attribute: &str, functions: &str) -> String {
    let functions = match functions {
        "" => format!(r#"<ChannelFunction Attribute="{attribute}" Default="0/1"/>"#),
        f => f.to_string(),
    };
    let geometry = match more.contains("Geometry=") {
        true => "",
        false => r#"Geometry="Body""#,
    };
    format!(
        r#"<DMXChannel Offset="{offset}" {geometry} {more}><LogicalChannel Attribute="{attribute}">{functions}</LogicalChannel></DMXChannel>"#
    )
}

fn file(geometries: &str, channels: &[String]) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><GDTF DataVersion="1.2">
        <FixtureType Name="Spot &amp; Wash" Manufacturer="Æ Lys"><Geometries>{geometries}</Geometries>
        <DMXModes><DMXMode Name="Mode 1" Geometry="Body"><DMXChannels>{}</DMXChannels></DMXMode>
        </DMXModes></FixtureType></GDTF>"#,
        channels.concat()
    )
}

const BODY: &str = r#"<Geometry Name="Body"/>"#;

fn made(text: &str) -> Imported {
    modes(text).unwrap().remove(0).1.unwrap()
}

/// Name, coarse, fine and default.
fn rows(profile: &Profile) -> Vec<(String, u64, Option<u64>, u64)> {
    let mut rows: Vec<_> = profile
        .attributes()
        .into_iter()
        .map(|a| (a.name, a.coarse, a.fine, a.default))
        .collect();
    rows.sort_by_key(|r| r.1);
    rows
}

fn names(profile: &Profile) -> String {
    let names: Vec<String> = rows(profile).into_iter().map(|r| r.0).collect();
    names.join(" ")
}

#[test]
fn a_moving_head_gets_the_names_of_the_others() {
    let shutter = r#"<ChannelFunction Attribute="Shutter1" Name="Closed" Default="0/1"/>
        <ChannelFunction Attribute="Shutter1Strobe" Name="Strobe" DMXFrom="10/1"/>
        <ChannelFunction Attribute="Shutter1" Name="Open" DMXFrom="200/1"/>"#;
    let pan = r#"<ChannelFunction Attribute="Pan" Name="Pan 1" Default="0/1"/>
        <ChannelFunction Attribute="Pan" Name="Pan 2" Default="32768/2"/>"#;
    let m = made(&file(
        BODY,
        &[
            channel("1,2", r#"InitialFunction="Body_Pan.Pan.Pan 2""#, "Pan", pan),
            channel("3,4", "", "Tilt", r#"<ChannelFunction Default="128/1"/>"#),
            channel("5", "", "Control1", ""),
            channel("6", "", "Color1", ""),
            channel("7", "", "ColorSub_C", ""),
            channel("8", "", "ColorSub_M", ""),
            channel("9", "", "ColorSub_Y", ""),
            channel("10", "", "Gobo1", ""),
            channel(
                "11,12",
                "",
                "Gobo1Pos",
                r#"<ChannelFunction Default="128/1s"/>"#,
            ),
            channel("13", "", "Prism1", ""),
            channel("14", "", "Shutter1", shutter),
            // Older files have the default here. The third byte is too fine.
            channel(
                "15,16,17",
                r#"Default="255/1""#,
                "Dimmer",
                "<ChannelFunction/>",
            ),
            channel("None", "", "ColorAdd_R", ""),
            channel("18", "", "Time", ""),
            channel("20", "", "Zoom", r#"<ChannelFunction Default="300/1"/>"#),
        ],
    ));
    assert_eq!(m.name, "lys-spot-wash-mode-1");
    assert_eq!(m.profile.channels(), 20);
    let row = |n: &str, c, f, d| (n.to_string(), c, f, d);
    assert_eq!(
        rows(&m.profile),
        [
            row("pan", 1, Some(2), 0x8000),
            row("tilt", 3, Some(4), 0x8080),
            row("control_1", 5, None, 0),
            row("colour_wheel_1", 6, None, 0),
            row("cyan", 7, None, 0),
            row("magenta", 8, None, 0),
            row("yellow", 9, None, 0),
            row("gobo_wheel", 10, None, 0),
            row("gobo_rotation", 11, Some(12), 0x8000),
            row("prism_1", 13, None, 0),
            // Closed would leave the lamp dark.
            row("shutter", 14, None, 200 << 8),
            row("dimmer", 15, Some(16), 0),
            row("time_value", 18, None, 0),
            row("zoom", 20, None, 0xFF00),
        ]
    );
    let how = |a: &str| m.profile.transition(a).unwrap();
    assert_eq!(how("control_1"), Transition::Locked);
    assert_eq!(how("colour_wheel_1"), Transition::Snap);
    assert_eq!(how("shutter"), Transition::Snap);
    assert_eq!(how("cyan"), Transition::Fade);
    assert_eq!(how("gobo_rotation"), Transition::Fade);
    assert_eq!(m.notes, ["Locked at the default for safety: control_1"]);
    assert!(!m.profile.dumps().contains("inverted"));
    // What is written can be read again.
    assert_eq!(Profile::loads(&m.profile.dumps()).unwrap(), m.profile);
}

#[test]
fn coloured_light_without_a_dimmer_gets_one() {
    let all = ["R", "G", "B", "W", "RY", "UV"];
    let list: Vec<String> = all
        .iter()
        .enumerate()
        .map(|(i, c)| channel(&(i + 1).to_string(), "", &format!("ColorAdd_{c}"), ""))
        .collect();
    let m = made(&file(BODY, &list));
    assert_eq!(names(&m.profile), "cyan magenta yellow white amber uv");
    assert_eq!(m.profile.default("dimmer"), Some(0));
    let text = m.profile.dumps();
    assert!(text.contains(r#""inverted":["cyan","magenta","yellow"]"#));
    // Without all three there is nothing to mix.
    let m = made(&file(BODY, &list[..2]));
    assert_eq!(names(&m.profile), "red green");
    // Both kinds of mixing in one lamp keep apart.
    let both = [
        list[0].clone(),
        list[1].clone(),
        list[2].clone(),
        channel("4", "", "ColorSub_C", ""),
    ];
    assert_eq!(
        names(&made(&file(BODY, &both)).profile),
        "red green blue cyan"
    );
    let m = made(&file(BODY, &[channel("1", "", "Fog1", "")]));
    assert!(m.notes[0].contains("no dimmer"));
}

/// Four cells of three channels, the last one shared with the third.
fn bar(first: &str) -> String {
    let cell = |n: u32, at: &str| {
        format!(
            r#"<GeometryReference Name="C{n}" Geometry="Cell"><Break DMXBreak="1" DMXOffset="{at}"/></GeometryReference>"#
        )
    };
    format!(
        r#"<Geometry Name="Cell"><Beam Name="Lens"/></Geometry><Geometry Name="Body"><Axis Name="A">{}{}{}{}</Axis></Geometry>{first}"#,
        cell(1, "2"),
        cell(2, "5"),
        cell(3, "1.8"),
        cell(4, "8")
    )
}

#[test]
fn cells_are_numbered() {
    let own = r#"DMXBreak="Overwrite" Geometry="Lens""#;
    let cells = [
        channel("1", own, "ColorAdd_R", ""),
        channel("2", own, "ColorAdd_G", ""),
        channel("3", own, "ColorAdd_B", ""),
    ];
    let mut with_dimmer = cells.to_vec();
    with_dimmer.push(channel("1", "", "Dimmer", ""));
    let m = made(&file(&bar(""), &with_dimmer));
    assert_eq!(m.profile.channels(), 10);
    assert_eq!(
        names(&m.profile),
        "dimmer cyan.1 magenta.1 yellow.1 cyan.2 magenta.2 yellow.2 cyan.3 magenta.3 yellow.3"
    );
    assert_eq!(m.profile.cells(), [1, 2, 3]);
    assert!(m.notes[0].contains("3 cells"), "{:?}", m.notes);
    assert_eq!(m.profile.default("dimmer.2"), Some(0xFFFF));
    // Without a dimmer channel, there is one for the bar and one for each cell.
    let m = made(&file(&bar(""), &cells));
    let v: Value = serde_json::from_str(&m.profile.dumps()).unwrap();
    assert_eq!(v["dimmed"].as_array().unwrap().len(), 9);
    assert_eq!(v["inverted"].as_array().unwrap().len(), 9);
    assert_eq!(m.profile.default("dimmer"), Some(0));
    assert_eq!(m.profile.default("dimmer.3"), Some(0xFFFF));
    // Dimmers in the cells get one above them, and are open themselves.
    let m = made(&file(&bar(""), &[channel("1", own, "Dimmer", "")]));
    assert_eq!(names(&m.profile), "dimmer.1 dimmer.2 dimmer.3");
    assert_eq!(m.profile.default("dimmer.2"), Some(0xFFFF));
    assert_eq!(m.profile.default("dimmer"), Some(0));
}

#[test]
fn parts_with_the_same_attributes_are_cells() {
    // Without references, as in many files. The heads share a yoke.
    let heads = r#"<Geometry Name="Body"><Axis Name="Yoke">
        <Axis Name="Left"><Beam Name="L"/></Axis><Axis Name="Right"><Beam Name="R"/></Axis>
        </Axis></Geometry>"#;
    let at = |g: &str| format!(r#"Geometry="{g}""#);
    let list = [
        channel("1", &at("Yoke"), "Pan", ""),
        channel("2", &at("Right"), "Tilt", ""),
        channel("3", &at("R"), "Dimmer", ""),
        channel("4", &at("Left"), "Tilt", ""),
        channel("5", &at("L"), "Dimmer", ""),
        channel("6", &at("L"), "Zoom", ""),
        channel("7", &at("Body"), "Control1", ""),
        channel("8", &at("L"), "Control1", ""),
    ];
    let m = made(&file(heads, &list));
    assert_eq!(
        names(&m.profile),
        "pan tilt.1 dimmer.1 tilt.2 dimmer.2 zoom control_1_1 control_1_2"
    );
    // Twice in one place is not a cell.
    let twice = [channel("1", "", "Zoom", ""), channel("2", "", "Zoom", "")];
    assert_eq!(names(&made(&file(BODY, &twice)).profile), "zoom_1 zoom_2");
}

#[test]
fn what_cannot_be_used_is_told() {
    let problem = |text: &str| modes(text).unwrap().remove(0).1.unwrap_err();
    let two = [
        channel("1", "", "Dimmer", ""),
        channel("1", r#"DMXBreak="2""#, "Color1", ""),
    ];
    assert_eq!(made(&file(BODY, &two)).profile.parts(), [1, 1]);
    assert!(problem(&file(BODY, &[channel("513", "", "Dimmer", "")])).contains("room for 512"));
    assert!(problem(&file(BODY, &[channel("0", "", "Dimmer", "")])).contains("offset"));
    assert!(problem(&file(BODY, &[])).contains("no DMX channels"));
    let clash = [channel("1", "", "Dimmer", ""), channel("1", "", "Zoom", "")];
    assert!(problem(&file(BODY, &clash)).contains("used twice"));
    // Geometry that contains itself.
    let round = r#"<Geometry Name="Body"><GeometryReference Geometry="Body"/></Geometry>"#;
    assert!(problem(&file(round, &two[..1])).contains("too large"));
    let away = [
        two[0].clone(),
        channel("2", r#"Geometry="Gone""#, "Zoom", ""),
    ];
    let m = made(&file(BODY, &away));
    assert!(m.notes[0].contains("Zoom"), "{:?}", m.notes);
    let mixed = r#"<ChannelFunction Attribute="Dimmer"/><ChannelFunction Attribute="Shutter1Strobe" DMXFrom="200/1"/>"#;
    let m = made(&file(BODY, &[channel("1", "", "Dimmer", mixed)]));
    assert!(m.notes[0].contains("other functions"));

    for bad in [
        "",
        "<GDTF/>",
        "<GDTF><FixtureType/></GDTF>",
        "<a",
        "<GDTF><FixtureType><DMXModes/></FixtureType></GDTF>",
    ] {
        assert!(modes(bad).is_err(), "{bad}");
    }
    // Entities can make a small file enormous, so they are not allowed.
    let bomb = r#"<!DOCTYPE a [<!ENTITY b "bbbb">]><GDTF>&b;</GDTF>"#;
    assert!(modes(bomb).is_err());
    for bad in [&b""[..], b"PK", b"hello", &zipped("other.xml", "x")] {
        assert!(description(bad).unwrap_err().contains("not a GDTF file"));
    }
    let text = file(BODY, &two);
    assert_eq!(
        description(&zipped("Description.xml", &text)).unwrap(),
        text
    );
}

fn zipped(name: &str, text: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(name, options).unwrap();
    zip.write_all(text.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

fn post(address: &str, origin: &str, path: &str, body: &[u8]) -> (String, Value) {
    let mut s = TcpStream::connect(address).unwrap();
    let length = body.len();
    write!(s, "POST {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: {origin}\r\nContent-Length: {length}\r\n\r\n").unwrap();
    s.write_all(body).unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().to_string();
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

#[test]
fn import_patch_and_open_again() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gdtf import");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let ltx = dir.join("robe-iforte-ltx-mode-1.json");
    std::fs::copy(root.join("profiles/robe-iforte-ltx-mode-1.json"), &ltx).unwrap();
    // Read at the start, before there is any lamp data.
    std::fs::create_dir_all(dir.join("colour/books")).unwrap();
    let book = include_str!("../../gels/examples.json");
    std::fs::write(dir.join("colour/books/examples.json"), book).unwrap();
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_lumora-play"))
            .env(
                "LUMORA_HOME",
                concat!(env!("CARGO_TARGET_TMPDIR"), "/no-plugins"),
            )
            .current_dir(&root)
            .args(["--rig", "rigs/iforte-ltx-24", "--ui", "0", "--profile"])
            .arg(&ltx)
            .arg("--cues")
            .arg(dir.join("show.json"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut child = start();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let address = loop {
        let line = lines.next().unwrap().unwrap();
        if let Some((_, rest)) = line.split_once("http://") {
            break rest.trim_end_matches('/').to_string();
        }
    };
    let own = format!("http://{address}");
    let post = |path: &str, body: &[u8]| post(&address, &own, path, body);

    // Larger than a command may be.
    let long = format!("<!--{}-->", "x".repeat(300_000));
    let text = file(BODY, &[channel("1", "", "Dimmer", "")]) + &long;
    let one = zipped("description.xml", &text);
    let two = zipped(
        "description.xml",
        &file(BODY, &[channel("2", "", "Dimmer", "")]),
    );
    // The answer arrives although nobody reads the file.
    let large = vec![0; 3_000_000];
    for _ in 0..50 {
        let answer = self::post(&address, "http://evil.example", "/gdtf", &large);
        assert_eq!(answer.0, "403");
    }
    assert_eq!(post("/gdtf?mode=x", &one).0, "400");
    let (_, list) = post("/gdtf", &one);
    assert_eq!(list["modes"][0]["channels"], 1);
    assert!(post("/gdtf?mode=1", &one).1["error"].is_string());
    assert!(post("/gdtf", b"no").1["error"].is_string());
    assert!(!dir.join("imported").exists());

    let import = |file: &[u8]| {
        post("/gdtf?mode=0", file).1["type"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = import(&one);
    assert_eq!(first, "lys-spot-wash-mode-1");
    assert_eq!(import(&one), first);
    // The same name with other channels is another type.
    let second = import(&two);
    assert_eq!(second, format!("{first}-2"));
    // Emitter data goes beside the show, and what is there stays.
    let all: String = [("R", 620), ("G", 530), ("B", 460)]
        .map(|(name, peak)| emitter(name, FULL, peak))
        .concat();
    let lit = zipped("description.xml", &lit(&all));
    let notes = |file: &[u8]| post("/gdtf?mode=0", file).1["notes"].to_string();
    assert!(notes(&lit).contains("is stored in"));
    let stored = dir.join("colour/lamps/lys-spot-wash-mode-1-3.json");
    let written = std::fs::read(&stored).unwrap();
    assert!(notes(&lit).contains("stored already"));
    let other = zipped("description.xml", &self::lit(&emitter("R", FULL, 640)));
    assert!(notes(&other).contains("which is kept"));
    assert_eq!(std::fs::read(&stored).unwrap(), written);
    assert_eq!(
        std::fs::read_dir(stored.parent().unwrap()).unwrap().count(),
        1
    );
    assert_eq!(Library::read(&dir.join("colour")).lamps().count(), 1);

    // gel goes by what the import has stored, without a restart.
    let body =
        format!(r#"{{"lines":["patch 31 {first}-3 10.1","f 31","gel check Examples EX1"]}}"#);
    let (_, reply) = post("/command", body.as_bytes());
    let said = reply.to_string();
    assert!(
        said.contains("1 selected, 0 estimated, 0 skipped"),
        "{said}"
    );

    let body = format!(r#"{{"lines":["patch 30 {second} 9.1","save"]}}"#);
    let (_, reply) = post("/command", body.as_bytes());
    assert!(reply["error"].is_null(), "{reply}");
    drop(child.stdin.take());
    child.wait().unwrap();

    // The type is there at the next start.
    let mut child = start();
    child.stdin.take().unwrap().write_all(b"patch\n").unwrap();
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert!(out.contains(&format!("unit 30: 9.1 {second}")), "{out}");
}

#[test]
fn real_units_come_along() {
    let f = |a: &str, more: &str| {
        let ends = format!(r#"<ChannelFunction Attribute="{a}" {more}/>"#);
        made(&file(BODY, &[channel("1,2", "", a, &ends)])).profile
    };
    let of = |a: &str, name: &str, from: &str, to: &str| {
        let profile = f(a, &format!(r#"PhysicalFrom="{from}" PhysicalTo="{to}""#));
        let found = profile.physical(name);
        found.map(|p| (p.ends(), p.unit().name()))
    };
    let pan = of("Pan", "pan", "-270.000000", "270.000000");
    assert_eq!(pan, Some(((-270.0, 270.0), "deg")));
    let zoom = of("Zoom", "zoom", "52", "3.5");
    assert_eq!(zoom, Some(((52.0, 3.5), "deg")));
    let warm = of("CTO", "cto", "6700", "3000");
    assert_eq!(warm, Some(((6700.0, 3000.0), "K")));
    // Not filled in, or not an angle.
    assert_eq!(of("Pan", "pan", "0", "1"), None);
    assert_eq!(of("CTO", "cto", "0", "1"), None);
    assert_eq!(of("Dimmer", "dimmer", "0", "100"), None);
    assert_eq!(f("Pan", "").physical("pan"), None);
    // Only a part of the channel.
    let real = r#"PhysicalFrom="-270" PhysicalTo="270""#;
    let part = f("Pan", &format!(r#"DMXFrom="10/1" {real}"#));
    assert_eq!(part.physical("pan"), None);
    let sets = format!(
        r#"<ChannelFunction Attribute="Zoom" PhysicalFrom="5" PhysicalTo="50"/><ChannelFunction Attribute="Zoom" DMXFrom="9/2" {real}/>"#
    );
    let two = made(&file(BODY, &[channel("1,2", "", "Zoom", &sets)])).profile;
    assert_eq!(two.physical("zoom"), None);
}

/// What a measurement at full has in the made-up files.
const FULL: &str = r#"Physical="100" LuminousIntensity="50""#;

/// An emitter with a made-up triangle around `peak` nm.
fn emitter(name: &str, measurement: &str, peak: u32) -> String {
    let points: String = [(peak - 20, 0.0), (peak, 2.0), (peak + 20, 0.0)]
        .iter()
        .map(|(w, e)| format!(r#"<MeasurementPoint WaveLength="{w}" Energy="{e}"/>"#))
        .collect();
    format!(r#"<Emitter Name="{name}"><Measurement {measurement}>{points}</Measurement></Emitter>"#)
}

/// Red, green and blue, each with the emitter of its letter.
fn lit(emitters: &str) -> String {
    let channels: Vec<String> = ["R", "G", "B"]
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let a = format!("ColorAdd_{c}");
            let f = format!(r#"<ChannelFunction Attribute="{a}" Emitter="{c}"/>"#);
            channel(&(i + 1).to_string(), "", &a, &f)
        })
        .collect();
    let physical = format!(
        r#"<PhysicalDescriptions><Emitters>{emitters}</Emitters></PhysicalDescriptions>
        <Revisions><Revision Date="2020-03-04T05:06:07"/></Revisions><Geometries>"#
    );
    file(BODY, &channels).replace("<Geometries>", &physical)
}

fn coloured(text: &str) -> Colour {
    colour_data(text, &made(text))
}

/// The candela of a curve in W/sr/nm.
fn candela(spectrum: &[(f64, f64)]) -> f64 {
    683.0 * colour::xyz(&colour::resample(spectrum)).y
}

#[test]
fn a_file_with_full_emitter_data() {
    // The energies of the file are all up to 2, the candela differ.
    let weak = r#"Physical="100" LuminousIntensity="10""#;
    // A measurement at half is not the one that counts.
    let red = emitter("R", FULL, 620).replace(
        "<Measurement ",
        r#"<Measurement Physical="50" LuminousIntensity="1"/><Measurement "#,
    );
    let all = red + &emitter("G", FULL, 530) + &emitter("B", weak, 460);
    let found = coloured(&lit(&all));
    assert_eq!(found.notes, Vec::<String>::new());
    let data = found.data.unwrap();
    assert_eq!(
        (data.manufacturer(), data.model()),
        ("Æ Lys", "Spot & Wash")
    );
    let names: Vec<&str> = data.emitters().iter().map(|e| &*e.attribute).collect();
    // The names of the channels, which are the inks.
    assert_eq!(names, ["cyan", "magenta", "yellow"]);
    for (e, wanted) in data.emitters().iter().zip([50.0, 50.0, 10.0]) {
        assert_eq!(e.quality, Quality::Manufacturer);
        assert_eq!(e.source, "GDTF file of Æ Lys Spot & Wash");
        assert_eq!(e.date, "2020-03-04");
        assert!((candela(&e.spectrum) - wanted).abs() < 1e-9);
    }
    // Curves are not each scaled to their own peak.
    let peak = |i: usize| data.emitters()[i].spectrum[1].1;
    assert!(peak(0) != peak(1) && peak(1) != peak(2));

    // It is read by the library, and a file of a person is not touched.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gdtf colour");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("lamps")).unwrap();
    let own = folder.join("lamps/lamp.json");
    std::fs::write(&own, "not finished").unwrap();
    let file = store_lamp(&folder, "lamp", &data).unwrap().unwrap();
    assert_eq!(file, folder.join("lamps/lamp-2.json"));
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "not finished");
    let library = Library::read(&folder);
    assert_eq!(library.lamp_for(&made(&lit(&all)).profile), Some(&data));
}

#[test]
fn a_file_with_partial_emitter_data() {
    let no_output = emitter("G", r#"Physical="100""#, 530);
    let no_curve = format!(r#"<Emitter Name="B"><Measurement {FULL}/></Emitter>"#);
    let found = coloured(&lit(&(emitter("R", FULL, 620) + &no_output + &no_curve)));
    let data = found.data.unwrap();
    assert_eq!(data.emitters().len(), 1);
    assert_eq!(data.emitters()[0].attribute, "cyan");
    assert_eq!(
        found.notes,
        [
            "No emitter data is stored for yellow: the curve (MeasurementPoint) is missing",
            "No emitter data is stored for magenta: the relative output (LuminousIntensity) is missing",
        ]
    );
    // What cannot be used is told, and nothing is stored of it.
    let problem = |red: &str| {
        let found = coloured(&lit(red));
        assert_eq!(found.data, None);
        found.notes.join("\n")
    };
    let half = r#"Physical="50" LuminousIntensity="5""#;
    assert!(problem(&emitter("R", half, 620)).contains("no measurement at 100 %"));
    assert!(problem(&emitter("R", FULL, 900)).contains("outside"));
    // Ultraviolet has next to no candela.
    assert!(problem(&emitter("R", FULL, 385)).contains("visible"));
    let many: String = (0..=MAX_POINTS)
        .map(|i| {
            let w = 400.0 + i as f64 * 0.1;
            format!(r#"<MeasurementPoint WaveLength="{w}" Energy="1"/>"#)
        })
        .collect();
    let many = format!(r#"<Emitter Name="R"><Measurement {FULL}>{many}</Measurement></Emitter>"#);
    assert!(problem(&many).contains("more than 1000 points"));
}

#[test]
fn a_file_without_emitter_data() {
    let text = lit("");
    let found = coloured(&text);
    assert_eq!(found.data, None);
    assert_eq!(
        found.notes,
        ["No emitter data is stored for cyan, magenta, yellow: the file has no emitter measurements"]
    );
    // The type is the same as with them.
    let with = made(&lit(&emitter("R", FULL, 620)));
    assert_eq!(with.profile, made(&text).profile);
    assert_eq!(with.notes, made(&text).notes);
    // Nothing gives light here, so there is nothing to tell.
    let found = coloured(&file(BODY, &[channel("1", "", "Dimmer", "")]));
    assert_eq!((found.data, found.notes.len()), (None, 0));
}

/// A bar of `count` cells with red, green and blue. `red` is the emitter of the
/// red channel in each cell.
fn lit_bar(count: u32, red: impl Fn(u32) -> &'static str) -> String {
    let geometries: String = (1..=count)
        .map(|n| format!(r#"<Beam Name="C{n}"/>"#))
        .collect();
    let channels: Vec<String> = (1..=count)
        .flat_map(|n| {
            let letters = [("R", red(n)), ("G", "G"), ("B", "B")];
            letters.into_iter().enumerate().map(move |(i, (c, e))| {
                let a = format!("ColorAdd_{c}");
                let f = format!(r#"<ChannelFunction Attribute="{a}" Emitter="{e}"/>"#);
                let at = ((n - 1) * 3 + i as u32 + 1).to_string();
                channel(&at, &format!(r#"Geometry="C{n}""#), &a, &f)
            })
        })
        .collect();
    let emitters: String = [("R", 620), ("G", 530), ("B", 460)]
        .map(|(n, peak)| emitter(n, FULL, peak))
        .concat();
    let physical = format!(
        r#"<PhysicalDescriptions><Emitters>{emitters}</Emitters></PhysicalDescriptions><Geometries>"#
    );
    let body = format!(r#"<Geometry Name="Body">{geometries}</Geometry>"#);
    file(&body, &channels).replace("<Geometries>", &physical)
}

#[test]
fn the_cells_of_a_bar_share_their_emitters() {
    let names = |found: &Colour| -> Vec<String> {
        let data = found.data.as_ref().unwrap();
        data.emitters()
            .iter()
            .map(|e| e.attribute.clone())
            .collect()
    };
    let text = lit_bar(12, |_| "R");
    assert_eq!(made(&text).profile.cells().len(), 12);
    let found = coloured(&text);
    assert_eq!(found.notes, Vec::<String>::new());
    assert_eq!(names(&found), ["cyan", "magenta", "yellow"]);
    // One cell with another emitter: there is no one answer for red.
    let found = coloured(&lit_bar(12, |n| if n == 7 { "G" } else { "R" }));
    assert_eq!(names(&found), ["magenta", "yellow"]);
    assert_eq!(
        found.notes,
        ["No emitter data is stored for cyan: its cells do not use the same emitter"]
    );
}

#[test]
fn many_emitter_names_and_narrow_lines() {
    // Only whether a channel names none, one or several is kept.
    let many: String = (0..2000)
        .map(|i| format!(r#"<ChannelFunction Attribute="ColorAdd_R" Emitter="E{i}"/>"#))
        .collect();
    let text = file(BODY, &[channel("1", "", "ColorAdd_R", &many)]);
    let m = made(&text);
    assert_eq!(m.emitters[0].1.len(), 2);
    let notes = colour_data(&lit(&emitter("R", FULL, 620)), &m).notes;
    assert!(notes[0].contains("more than one emitter"), "{notes:?}");
    // A line between two steps of the colour sums, and one on a step.
    for peak in [622, 620] {
        let line: String = [(peak - 1, 0), (peak, 1), (peak + 1, 0)]
            .map(|(w, e)| format!(r#"<MeasurementPoint WaveLength="{w}" Energy="{e}"/>"#))
            .concat();
        let line =
            format!(r#"<Emitter Name="R"><Measurement {FULL}>{line}</Measurement></Emitter>"#);
        let found = coloured(&lit(&line));
        assert_eq!(found.data, None);
        assert!(found.notes.join(" ").contains("too narrow"));
    }
}

#[test]
fn cell_positions_follow_the_dmx_order_and_survive_saving() {
    let own = r#"DMXBreak="Overwrite" Geometry="Lens""#;
    let channels = [channel("1", own, "ColorAdd_R", "")];
    let plain = made(&file(&bar(""), &channels)).profile;
    assert_eq!(plain.cell_position(1), None);
    assert!(!plain.dumps().contains("cell_um"));
    let position = |x: f64, y: f64| format!("{{1,0,0,{x}}}{{0,1,0,{y}}}{{0,0,1,0}}{{0,0,0,1}}");
    let mut strip = bar("");
    for n in 1..=4 {
        let label = format!(r#"Name="C{n}""#);
        strip = strip.replace(
            &label,
            &format!(r#"{label} Position="{}""#, position(n as f64 / 10., 0.)),
        );
    }
    let profile = made(&file(&strip, &channels)).profile;
    assert_eq!(names(&plain), names(&profile));
    assert_eq!(profile.cell_position(2), Some([0.2, 0., 0.]));
    assert_eq!(Profile::loads(&profile.dumps()).unwrap(), profile);
    let matrix = strip
        .replace(&position(0.3, 0.), &position(0.1, 0.2))
        .replace(
            r#"<Axis Name="A">"#,
            r#"<Axis Name="A" Position="{0,-1,0,1}{1,0,0,2}{0,0,1,3}{0,0,0,1}">"#,
        )
        .replace(
            r#"<Beam Name="Lens"/>"#,
            &format!(r#"<Beam Name="Lens" Position="{}"/>"#, position(0.01, 0.)),
        );
    let grid = made(&file(&matrix, &channels)).profile;
    assert_eq!(grid.cell_position(1), Some([1., 2.11, 3.]));
    assert_eq!(grid.cell_position(3), Some([0.8, 2.11, 3.]));
    let target = matrix.replace(
        r#"<Geometry Name="Cell">"#,
        &format!(r#"<Geometry Name="Cell" Position="{}">"#, position(5., 0.)),
    );
    assert_eq!(made(&file(&target, &channels)).profile, grid);
    let split = [
        channel("1", own, "ColorAdd_R", ""),
        channel("2", r#"DMXBreak="Overwrite" Geometry="Cell""#, "Dimmer", ""),
    ];
    assert_eq!(
        made(&file(&target, &split)).profile.cell_position(1),
        grid.cell_position(1)
    );
    for x in [0., 2.] {
        let root = bar("").replace(
            r#"<Geometry Name="Body">"#,
            &format!(r#"<Geometry Name="Body" Position="{}">"#, position(x, 0.)),
        );
        assert_eq!(made(&file(&root, &channels)).profile, plain);
    }
    let broken = matrix.replace(&position(0.1, 0.2), "bad");
    assert_eq!(
        made(&file(&broken, &channels)).profile.cell_position(3),
        None
    );
}
