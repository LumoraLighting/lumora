//! Exercise real resource discovery without changing the test process's cwd or home.
use lumora_desk::{folders::Folders, gdtf};
use std::fs;
use std::io::Write;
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
    fs::copy(env!("CARGO_BIN_EXE_lumora-play"), &exe).unwrap();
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
    for _ in 0..2 {
        let mut desk = Command::new(&exe)
            .current_dir(&other)
            .env("LUMORA_HOME", &home)
            .arg("--cues")
            .arg(tmp.join("empty.json"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        desk.stdin
            .take()
            .unwrap()
            .write_all(b"types\nq!\n")
            .unwrap();
        let result = desk.wait_with_output().unwrap();
        assert!(result.status.success());
        let reply = String::from_utf8_lossy(&result.stdout);
        assert!(
            reply.contains("house-2") && reply.contains("Generic"),
            "{reply}"
        );
        assert!(home.join("colour/books/examples.json").is_file());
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
