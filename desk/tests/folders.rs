//! Exercise real resource discovery without changing the test process's cwd or home.
use lumora_desk::{folders::Folders, gdtf};
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DIM: &str = include_str!("../../profiles/generic-dimmer.json");
const RGB: &str = include_str!("../../profiles/generic-rgb.json");

fn root(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("folders {} {name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn install_program(exe: &Path) {
    if exe.exists() {
        return;
    }
    let built = env!("CARGO_BIN_EXE_lumora-play");
    // A concurrent fork can inherit an open writer during copy on Linux,
    // leaving the binary temporarily unexecutable. Both paths are in target.
    #[cfg(target_os = "linux")]
    fs::hard_link(built, exe).unwrap();
    #[cfg(not(target_os = "linux"))]
    fs::copy(built, exe).unwrap();
}

#[test]
fn legacy_imports_and_explicit_profiles_still_work() {
    let tmp = root("legacy");
    let profiles = tmp.join("profiles");
    let home = tmp.join("Hjem Ærø");
    fs::create_dir_all(profiles.join("imported")).unwrap();
    fs::create_dir_all(home.join("profiles")).unwrap();
    let explicit = profiles.join("Head.json");
    fs::write(&explicit, DIM).unwrap();
    fs::write(profiles.join("imported/older.json"), DIM).unwrap();
    fs::write(home.join("profiles/head.json"), RGB).unwrap();
    let folders = Folders::at(&tmp.join("bin/lumora-play"), &tmp, home);
    let mut notes = Vec::new();
    let types = folders
        .profiles(None)
        .load(|line| notes.push(line))
        .unwrap();
    assert_eq!(types["head"].channels(), 3);
    assert_eq!(types["older"].channels(), 1);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("Hjem Ærø"));
    let types = folders.profiles(Some(&explicit)).load(|_| {}).unwrap();
    assert_eq!(types["head"].channels(), 1);
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn imported_type_survives_restart_with_read_only_resources() {
    let tmp = root("restart");
    let home = tmp.join("Lys på Øen");
    let bundle = tmp.join("Lumora.app/Contents");
    let resources = bundle.join("Resources");
    let other = tmp.join("another folder");
    let exe = bundle
        .join("MacOS")
        .join(format!("lumora-play{}", std::env::consts::EXE_SUFFIX));
    for dir in [
        exe.parent().unwrap(),
        &resources.join("profiles"),
        &resources.join("gels"),
        &other,
    ] {
        fs::create_dir_all(dir).unwrap();
    }
    install_program(&exe);
    fs::write(resources.join("profiles/house.json"), DIM).unwrap();
    fs::write(
        resources.join("gels/examples.json"),
        include_str!("../../gels/examples.json"),
    )
    .unwrap();
    #[cfg(unix)]
    for dir in [
        &resources,
        &resources.join("profiles"),
        &resources.join("gels"),
    ] {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
    }
    let folders = Folders::at(&exe, &other, home.clone());
    assert_eq!(
        folders.plugins(),
        [resources.join("plugins"), home.join("plugins")]
    );
    let xml = r#"<GDTF DataVersion="1.2"><FixtureType Manufacturer="Lys" Name="Spot"><Geometries><Geometry Name="Body"/></Geometries><DMXModes><DMXMode Name="Normal" Geometry="Body"><DMXChannels><DMXChannel Offset="1" Geometry="Body"><LogicalChannel Attribute="Dimmer"><ChannelFunction Attribute="Dimmer" Default="0/1"/></LogicalChannel></DMXChannel></DMXChannels></DMXMode></DMXModes></FixtureType></GDTF>"#;
    let mut made = gdtf::modes(xml).unwrap().remove(0).1.unwrap();
    made.name = "house".into();
    let profiles = folders.profiles(None);
    let imported = profiles.store(&made).unwrap();
    assert_eq!(imported, "house-2");
    assert_eq!(profiles.store(&made).unwrap(), imported);
    assert!(home.join("profiles/house-2.json").is_file());
    for pass in 0..2 {
        let mut desk = Command::new(&exe)
            .current_dir(&other)
            .env("LUMORA_HOME", &home)
            .args(["--ui", "0", "--cues"])
            .arg(tmp.join("empty.json"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(desk.stdout.take().unwrap());
        let mut reply = String::new();
        let address = loop {
            let mut line = String::new();
            assert!(output.read_line(&mut line).unwrap() > 0, "{reply}");
            reply.push_str(&line);
            if let Some(address) = line.strip_prefix("Control page: http://") {
                break address.trim().trim_end_matches('/').to_owned();
            }
        };
        if pass == 0 {
            let imported = upload(&address);
            assert!(home.join(format!("profiles/{imported}.json")).is_file());
            assert!(home.join(format!("colour/lamps/{imported}.json")).is_file());
            assert!(!tmp.join("colour").exists());
        }
        desk.stdin
            .take()
            .unwrap()
            .write_all(b"types\npatch 31 lys-spot-normal 10.1\nf 31\ngel check Examples EX1\nq!\n")
            .unwrap();
        output.read_to_string(&mut reply).unwrap();
        assert!(desk.wait().unwrap().success());
        assert!(reply.contains("lys-spot-normal"), "{reply}");
        assert!(!reply.contains("error:"), "{reply}");
        assert!(
            reply.contains("house-2") && reply.contains("Generic"),
            "{reply}"
        );
        assert!(!home.join("colour/books/examples.json").is_file());
    }
    assert_eq!(
        fs::read_to_string(resources.join("profiles/house.json")).unwrap(),
        DIM
    );
    assert_eq!(fs::read_dir(resources.join("profiles")).unwrap().count(), 1);
    assert!(!other.join("profiles").exists());
    #[cfg(unix)]
    for dir in [
        &resources,
        &resources.join("profiles"),
        &resources.join("gels"),
    ] {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::remove_dir_all(tmp).unwrap();
}

/// Import through the same route as the desk, including the emitter data.
fn upload(address: &str) -> String {
    let mut emitters = String::new();
    let mut channels = String::new();
    for (i, (colour, peak)) in [("R", 620), ("G", 530), ("B", 460)].iter().enumerate() {
        let points = [(peak - 20, 0), (*peak, 2), (peak + 20, 0)]
            .into_iter()
            .map(|(nm, energy)| {
                format!(r#"<MeasurementPoint WaveLength="{nm}" Energy="{energy}"/>"#)
            })
            .collect::<String>();
        emitters.push_str(&format!(r#"<Emitter Name="{colour}"><Measurement Physical="100" LuminousIntensity="50">{points}</Measurement></Emitter>"#));
        channels.push_str(&format!(r#"<DMXChannel Offset="{}" Geometry="Body"><LogicalChannel Attribute="ColorAdd_{colour}"><ChannelFunction Attribute="ColorAdd_{colour}" Emitter="{colour}"/></LogicalChannel></DMXChannel>"#,i+1));
    }
    let xml = format!(
        r#"<GDTF DataVersion="1.2"><FixtureType Manufacturer="Lys" Name="Spot"><PhysicalDescriptions><Emitters>{emitters}</Emitters></PhysicalDescriptions><Geometries><Geometry Name="Body"/></Geometries><DMXModes><DMXMode Name="Normal" Geometry="Body"><DMXChannels>{channels}</DMXChannels></DMXMode></DMXModes></FixtureType></GDTF>"#
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("description.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    write!(stream,"POST /gdtf?mode=0 HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nContent-Length: {}\r\n\r\n",bytes.len()).unwrap();
    stream.write_all(&bytes).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let result: serde_json::Value =
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(result["type"], "lys-spot-normal", "{result}");
    result["type"].as_str().unwrap().to_string()
}

#[test]
fn missing_supplied_profiles_are_reported() {
    let dir = root("missing");
    let mut notes = Vec::new();
    let folders = Folders::at(&dir.join("bin/desk"), &dir, dir.join("home"));
    folders
        .profiles(None)
        .load(|line| notes.push(line))
        .unwrap();
    assert!(notes
        .iter()
        .any(|line| line.contains("profiles") && line.contains("not found")));
    fs::remove_dir_all(dir).unwrap();
}

fn run_bundle(case: &str, commands: &str, setup: impl FnOnce(&Path, &Path, &Path)) -> String {
    let tmp = root(case);
    let home = tmp.join("home");
    let resources = tmp.join("Contents/Resources");
    let exe = tmp
        .join("Contents/MacOS")
        .join(format!("lumora-play{}", std::env::consts::EXE_SUFFIX));
    let other = tmp.join("other");
    for dir in [
        exe.parent().unwrap(),
        &resources.join("profiles"),
        &resources.join("gels"),
        &other,
    ] {
        fs::create_dir_all(dir).unwrap();
    }
    install_program(&exe);
    fs::write(resources.join("profiles/generic-rgb.json"), RGB).unwrap();
    fs::write(
        resources.join("gels/examples.json"),
        include_str!("../../gels/examples.json"),
    )
    .unwrap();
    setup(&tmp, &home, &resources);
    let mut child = Command::new(exe)
        .current_dir(other)
        .env("LUMORA_HOME", home)
        .arg("--cues")
        .arg(tmp.join("show.json"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        "patch 31 generic-rgb 10.1\nf 31\n{commands}\nq!"
    )
    .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn show_library_keeps_supplied_books() {
    let out = run_bundle("beside", "gel check Examples EX1", |tmp, _, _| {
        fs::create_dir_all(tmp.join("colour")).unwrap()
    });
    assert!(out.contains("EX1 Example red"), "{out}");
}

#[test]
fn user_book_wins_by_name() {
    let out = run_bundle("mine", "gel check Examples MINE", |_, home, _| {
        fs::create_dir_all(home.join("colour/books")).unwrap();
        fs::write(
            home.join("colour/books/mine.json"),
            include_str!("../../gels/examples.json").replace("EX1", "MINE"),
        )
        .unwrap();
    });
    assert!(
        out.contains("MINE Example red") && out.contains("gel book Examples already"),
        "{out}"
    );
}

#[test]
fn app_update_replaces_supplied_book() {
    run_bundle("update", "gel check Examples EX1", |_, _, _| {});
    let out = run_bundle("update", "gel check Examples NEW1", |_, _, res| {
        fs::write(
            res.join("gels/examples.json"),
            include_str!("../../gels/examples.json").replace("EX1", "NEW1"),
        )
        .unwrap();
    });
    assert!(out.contains("NEW1 Example red"), "{out}");
}

#[test]
fn program_lists_bundled_plugin() {
    let out = run_bundle("plugin", "plugins", |_, _, res| {
        let dir = res.join("plugins/fixture");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("plugin.json"),
            r#"{"about":"Bundled fixture.","run":["python3","p.py"],"may":["values"]}"#,
        )
        .unwrap();
    });
    assert!(out.contains("fixture: off"), "{out}");
}

#[test]
fn supplied_books_cannot_be_shadowed_by_save_or_import() {
    for (case, beside) in [("protected-home", false), ("protected-show", true)] {
        let commands = concat!(
            "gel save Examples 1\n",
            "gel import Examples 9 t.csv Nine\n",
            "gel import Examples EX1 t.csv\n",
            "gel import! Examples EX1 t.csv\n",
            "gel check Examples EX1"
        );
        let out = run_bundle(case, commands, |tmp, _, _| {
            if beside {
                fs::create_dir_all(tmp.join("colour")).unwrap();
            }
            let mut curve = String::from("wavelength (nm),transmission (0-1)\n");
            for nm in (380..=780).step_by(5) {
                curve.push_str(&format!("{nm},0.5\n"));
            }
            fs::write(tmp.join("other/t.csv"), curve).unwrap();
        });
        assert_eq!(out.matches("not one of your own books").count(), 4, "{out}");
        assert!(out.contains("EX1 Example red"), "{out}");
        let again = run_bundle(case, "gel check Examples EX1", |_, _, _| {});
        assert!(again.contains("EX1 Example red"), "{again}");
    }
}
