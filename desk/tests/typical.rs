use std::fs;
use std::path::PathBuf;

use lumora_desk::colour;
use lumora_desk::colour_library::Library;
use lumora_desk::mix::{self, BRIGHTEST, SPECTRAL};
use lumora_desk::spectra::{Emitter, LampData, Quality};
use lumora_desk::typical::{colour_data, ColourData, SOURCE};
use lumora_engine::profile::{Attribute, Profile, Transition};

const RGB: [&str; 3] = ["cyan", "magenta", "yellow"];

/// A lamp with these attributes, of which `inverted` are light and not ink.
fn profile(names: &[&str], inverted: &[&str]) -> Profile {
    let attributes: Vec<Attribute> = names
        .iter()
        .zip(1..)
        .map(|(name, coarse)| Attribute {
            name: name.to_string(),
            coarse,
            fine: None,
            default: 0,
            transition: Transition::Fade,
        })
        .collect();
    let inverted: Vec<String> = inverted.iter().map(|n| n.to_string()).collect();
    Profile::new("Acme", "Wash", "mode", 64, &attributes)
        .unwrap()
        .with_mixing(&inverted, &[])
        .unwrap()
}

fn estimate(profile: &Profile) -> LampData {
    match colour_data(&Library::default(), profile) {
        Some(ColourData::Estimate(data)) => data,
        other => panic!("not an estimate: {other:?}"),
    }
}

fn names(data: &LampData) -> Vec<&str> {
    let all = data.emitters().iter();
    all.map(|e| e.attribute.as_str()).collect()
}

fn emitter<'a>(data: &'a LampData, name: &str) -> &'a Emitter {
    let mut all = data.emitters().iter();
    all.find(|e| e.attribute == name).unwrap()
}

fn xy(data: &LampData, name: &str) -> (f64, f64) {
    let spectrum = colour::resample(&emitter(data, name).spectrum);
    colour::xyz(&spectrum).xy().unwrap()
}

/// Red, green and blue, by the names that drive them.
fn check_primaries(data: &LampData, [red, green, blue]: [&str; 3]) {
    let (x, y) = xy(data, red);
    assert!(x > 0.66 && y < 0.34, "red {x} {y}");
    let (x, y) = xy(data, green);
    assert!(x < 0.25 && y > 0.65, "green {x} {y}");
    let (x, y) = xy(data, blue);
    assert!(x < 0.17 && y < 0.09, "blue {x} {y}");
}

fn check_white(data: &LampData, name: &str) -> f64 {
    let (x, y) = xy(data, name);
    assert!((0.28..0.48).contains(&x), "{name} {x} {y}");
    assert!((0.29..0.43).contains(&y), "{name} {x} {y}");
    x
}

#[test]
fn rgb_rgbw_and_rgbal() {
    let rgb = estimate(&profile(&["dimmer", "cyan", "magenta", "yellow"], &RGB));
    assert_eq!(names(&rgb), RGB);
    check_primaries(&rgb, RGB);
    for e in rgb.emitters() {
        assert_eq!((e.quality, e.source.as_str()), (Quality::Estimated, SOURCE));
    }

    let rgbw = estimate(&profile(&["cyan", "magenta", "yellow", "white"], &RGB));
    assert_eq!(rgbw.emitters().len(), 4);
    check_primaries(&rgbw, RGB);
    check_white(&rgbw, "white");

    // Names that are not inverted inks, as some imports give them.
    let plain = ["red", "green", "blue"];
    let rgbal = estimate(&profile(&["red", "green", "blue", "amber", "lime"], &[]));
    assert_eq!(rgbal.emitters().len(), 5);
    check_primaries(&rgbal, plain);
    let (x, y) = xy(&rgbal, "amber");
    assert!(x > 0.55 && y > 0.38, "amber {x} {y}");
    let (x, y) = xy(&rgbal, "lime");
    assert!(x > 0.35 && y > 0.52, "lime {x} {y}");

    let whites = estimate(&profile(&["warm_white", "white", "cool_white"], &[]));
    let warm = check_white(&whites, "warm_white");
    let neutral = check_white(&whites, "white");
    let cool = check_white(&whites, "cool_white");
    assert!(warm > neutral && neutral > cool);
}

#[test]
fn every_name_has_a_curve_and_uv_reaches_no_colour() {
    let all = [
        "red",
        "green",
        "blue",
        "white",
        "warm_white",
        "cool_white",
        "amber",
        "lime",
        "cyan_led",
        "blue_green",
        "light_blue",
        "purple",
        "pink",
        "magenta_led",
        "uv",
    ];
    let data = estimate(&profile(&all, &[]));
    assert_eq!(data.emitters().len(), all.len());
    let target = colour::resample(&[(380.0, 1.0), (420.0, 1.0), (421.0, 0.0)]);
    for fader in [BRIGHTEST, SPECTRAL] {
        let found = mix::mix(&data, &target, fader).unwrap();
        let uv = names(&data).iter().position(|&n| n == "uv").unwrap();
        assert_eq!(found.levels[uv], 0.0);
    }
}

#[test]
fn cells_twins_unknown_names_and_inks() {
    let cells = profile(
        &[
            "cyan.1",
            "magenta.1",
            "yellow.1",
            "cyan.2",
            "white_1",
            "white_2",
            "sparkle",
            "colour_wheel_1",
        ],
        &["cyan.1", "magenta.1", "yellow.1", "cyan.2"],
    );
    let data = estimate(&cells);
    assert_eq!(
        names(&data),
        ["cyan", "magenta", "white_1", "white_2", "yellow"]
    );
    assert!(cells.has("sparkle"));

    let library = Library::default();
    for none in [
        profile(&["dimmer", "cyan", "magenta", "yellow"], &[]),
        profile(&["dimmer", "sparkle", "colour_wheel_1"], &[]),
    ] {
        assert_eq!(colour_data(&library, &none), None);
    }
    // Inks are no emitters, the others are.
    let both = profile(&["cyan", "magenta", "yellow", "red", "white"], &[]);
    assert_eq!(names(&estimate(&both)), ["red", "white"]);
}

/// Made up, only for this test.
fn measured(attribute: &str) -> Emitter {
    Emitter {
        attribute: attribute.into(),
        source: "a test".into(),
        date: "2026-01-01".into(),
        quality: Quality::Measured,
        spectrum: vec![(610.0, 0.0), (620.0, 50.0), (630.0, 0.0)],
    }
}

fn folder(name: &str, emitters: Vec<Emitter>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumora-typical-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("lamps")).unwrap();
    let data = LampData::new("Acme".into(), "Wash".into(), "mode".into(), emitters).unwrap();
    fs::write(dir.join("lamps/wash.json"), data.write()).unwrap();
    dir
}

#[test]
fn measured_data_goes_first_and_nothing_is_written() {
    let lamp = profile(
        &["cyan.1", "magenta.1", "yellow.1"],
        &["cyan.1", "magenta.1", "yellow.1"],
    );

    let dir = folder("all", RGB.map(measured).to_vec());
    let library = Library::read(&dir);
    let found = colour_data(&library, &lamp).unwrap();
    assert!(matches!(found, ColourData::Complete(_)));
    assert_eq!(found.data().emitters()[0].quality, Quality::Measured);
    fs::remove_dir_all(dir).unwrap();

    let dir = folder("some", vec![measured("cyan")]);
    let file = dir.join("lamps/wash.json");
    let before = fs::read(&file).unwrap();
    let library = Library::read(&dir);
    let Some(ColourData::Estimate(data)) = colour_data(&library, &lamp) else {
        panic!("one measured emitter of three is an estimate");
    };
    assert!(data
        .emitters()
        .iter()
        .all(|e| e.quality == Quality::Estimated));
    let red = emitter(&data, "cyan");
    assert_eq!(red.spectrum, measured("cyan").spectrum);
    assert_eq!(red.source, "a test");
    // On the scale of the measured one: blue has 1 / 0.7 of the power of red.
    let blue: f64 = emitter(&data, "yellow")
        .spectrum
        .iter()
        .map(|p| p.1 * 5.0)
        .sum();
    assert!((blue - 500.0 / 0.7).abs() < 5.0, "{blue}");

    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(fs::read_dir(dir.join("lamps")).unwrap().count(), 1);
    assert_eq!(library.lamp_for(&lamp).unwrap().emitters().len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_generic_profile_files_are_red_green_and_blue() {
    for (file, all) in [
        (include_str!("../../profiles/generic-rgb.json"), &RGB[..]),
        (
            include_str!("../../profiles/generic-rgbw.json"),
            &["cyan", "magenta", "white", "yellow"][..],
        ),
    ] {
        let data = estimate(&Profile::loads(file).unwrap());
        assert_eq!(names(&data), all);
        check_primaries(&data, RGB);
    }
}

#[test]
fn a_uv_spectrum_that_is_seen_is_never_raised() {
    // Like a measured UV LED: much of it is above 380 nm.
    let seen = |attribute: &str| Emitter {
        spectrum: vec![(370.0, 0.0), (395.0, 100.0), (430.0, 0.0)],
        ..measured(attribute)
    };
    let target = colour::resample(&seen("uv").spectrum);
    let lamp = |names: &[&str]| {
        let mut emitters: Vec<Emitter> = names.iter().map(|n| seen(n)).collect();
        emitters.push(measured("red"));
        LampData::new("Acme".into(), "Wash".into(), "mode".into(), emitters).unwrap()
    };
    for fader in [BRIGHTEST, SPECTRAL] {
        let found = mix::mix(&lamp(&["uv", "uv_2"]), &target, fader).unwrap();
        assert_eq!(found.levels[..2], [0.0, 0.0]);
        assert_eq!(found.levels.len(), 3);
        // The same curve by another name is used.
        let other = mix::mix(&lamp(&["purple"]), &target, fader).unwrap();
        assert!(other.levels[0] > 0.0);
    }
    let only = LampData::new(
        "Acme".into(),
        "Wash".into(),
        "mode".into(),
        vec![seen("uv")],
    );
    assert!(mix::mix(&only.unwrap(), &target, SPECTRAL).is_err());
}
