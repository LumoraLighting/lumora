//! Emitter data of lamp types. All data here is made up.

use lumora_desk::spectra::*;
use serde_json::{json, Value};

fn emitter(attribute: &str) -> Emitter {
    Emitter {
        attribute: attribute.into(),
        source: "made up for a test".into(),
        date: "2024-02-29".into(),
        quality: Quality::Estimated,
        spectrum: vec![(400.0, 0.0), (500.5, 2.0), (600.0, 0.25)],
    }
}

fn made(emitters: Vec<Emitter>) -> Result<LampData, String> {
    LampData::new("Test Maker".into(), "Box".into(), "Mode 1".into(), emitters)
}

/// A file with one thing changed in it, and why it is refused.
fn refused(change: impl FnOnce(&mut Value)) -> String {
    let data = made(vec![emitter("one"), emitter("two")]).unwrap();
    let mut file: Value = serde_json::from_str(&data.write()).unwrap();
    change(&mut file);
    LampData::read(file.to_string().as_bytes()).unwrap_err()
}

fn says(reason: String, part: &str) {
    assert!(reason.contains(part), "{reason:?} does not say {part:?}");
}

#[test]
fn reads_a_file_and_writes_it_again() {
    let file = json!({
        "revision": 1, "manufacturer": "Test Maker", "model": "Box", "mode": "Mode 1",
        "emitters": [
            {"attribute": "one", "source": "bench", "date": "2025-01-31",
             "quality": "measured", "spectrum": [[360, 0], [830, 1.5]]},
            {"attribute": "two", "source": "sheet", "date": "2000-02-29",
             "quality": "manufacturer", "spectrum": [[450, 0.1], [451, 0]]},
            {"attribute": "three", "source": "guess", "date": "2025-12-01",
             "quality": "estimated", "spectrum": [[500, 3], [510, 2]]},
        ],
    });
    let data = LampData::read(file.to_string().as_bytes()).unwrap();
    assert_eq!(data.manufacturer(), "Test Maker");
    assert_eq!((data.model(), data.mode()), ("Box", "Mode 1"));
    let [one, two, three] = data.emitters() else {
        panic!("three emitters");
    };
    assert_eq!(one.attribute, "one");
    assert_eq!((&*one.source, &*one.date), ("bench", "2025-01-31"));
    assert_eq!(one.spectrum, [(360.0, 0.0), (830.0, 1.5)]);
    assert_eq!(
        [one.quality, two.quality, three.quality],
        [Quality::Measured, Quality::Manufacturer, Quality::Estimated]
    );
    let written = data.write();
    let value: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(value["revision"], 1);
    assert_eq!(value["emitters"][2]["quality"], "estimated");
    assert_eq!(LampData::read(written.as_bytes()).unwrap(), data);
}

#[test]
fn refuses_a_file_that_is_not_complete() {
    for field in ["revision", "manufacturer", "model", "mode", "emitters"] {
        let reason = refused(|f| {
            f.as_object_mut().unwrap().remove(field);
        });
        says(reason, field);
    }
    for field in ["attribute", "source", "date", "quality", "spectrum"] {
        let reason = refused(|f| {
            f["emitters"][0].as_object_mut().unwrap().remove(field);
        });
        says(reason, field);
    }
    says(refused(|f| f["revision"] = json!(2)), "revision 2");
    says(
        refused(|f| {
            f["revision"] = json!(2);
            f["new"] = json!(true);
        }),
        "revision 2",
    );
    says(refused(|f| f["new"] = json!(true)), "unknown field");
    says(refused(|f| f["emitters"][0]["new"] = json!(1)), "unknown");
    says(
        refused(|f| f["emitters"][0]["quality"] = json!("good")),
        "good",
    );
    says(refused(|f| f["emitters"] = json!([])), "no emitters");
    says(refused(|f| f["manufacturer"] = json!(" ")), "manufacturer");
    says(refused(|f| f["model"] = json!("")), "model");
    says(refused(|f| f["mode"] = json!("a\nb")), "control character");
    says(
        refused(|f| f["emitters"][1]["attribute"] = json!("one")),
        "twice",
    );
    says(
        refused(|f| f["emitters"][0]["source"] = json!("")),
        "source",
    );
    // A point without a power.
    says(
        refused(|f| f["emitters"][0]["spectrum"] = json!([[400], [500, 1]])),
        "cannot be read",
    );
    says(LampData::read(b"not JSON").unwrap_err(), "cannot be read");
    let huge = br#"{"revision":1,"manufacturer":"a","model":"b","mode":"c","emitters":[
        {"attribute":"d","source":"e","date":"2025-01-01","quality":"measured",
        "spectrum":[[400,1e999],[500,1]]}]}"#;
    says(LampData::read(huge).unwrap_err(), "out of range");
}

#[test]
fn refuses_a_spectrum_that_cannot_be_used() {
    let cases: [(&[(f64, f64)], &str); 11] = [
        (&[], "fewer than two"),
        (&[(400.0, 1.0)], "fewer than two"),
        (&[(500.0, 1.0), (400.0, 1.0)], "do not rise"),
        (&[(400.0, 1.0), (400.0, 1.0)], "do not rise"),
        (&[(359.9, 1.0), (400.0, 1.0)], "outside 360 to 830"),
        (&[(400.0, 1.0), (830.1, 1.0)], "outside 360 to 830"),
        (&[(f64::NAN, 1.0), (500.0, 1.0)], "not finite"),
        (&[(400.0, f64::INFINITY), (500.0, 1.0)], "not finite"),
        (&[(400.0, f64::NAN), (500.0, 1.0)], "not finite"),
        (&[(400.0, -0.1), (500.0, 1.0)], "below zero"),
        (&[(400.0, 0.0), (500.0, 0.0)], "no relative output"),
    ];
    for (spectrum, part) in cases {
        let mut bad = emitter("one");
        bad.spectrum = spectrum.to_vec();
        let reason = made(vec![bad]).unwrap_err();
        assert!(reason.starts_with("one: "), "{reason}");
        says(reason, part);
    }
}

#[test]
fn refuses_a_date_that_is_no_day() {
    for date in [
        "",
        "2025-1-01",
        "2025/01/01",
        "01-01-2025",
        "2025-13-01",
        "2025-00-10",
        "2025-04-31",
        "2025-02-29",
        "1900-02-29",
        "2025-01-00",
        "+025-01-01",
        "2025-01-é",
    ] {
        let mut bad = emitter("one");
        bad.date = date.into();
        says(made(vec![bad]).unwrap_err(), "date");
    }
}

#[test]
fn keeps_to_the_limits() {
    let long = |n| "é".repeat(n);
    let mut largest = Vec::new();
    for i in 0..MAX_EMITTERS {
        let mut e = emitter(&format!("{i:0>MAX_ATTRIBUTE$}"));
        e.source = long(MAX_TEXT);
        e.spectrum = (0..MAX_POINTS)
            .map(|p| (360.0 + p as f64 * 0.47, 1.0 / 3.0))
            .collect();
        largest.push(e);
    }
    let data = made(largest.clone()).unwrap();
    // What is accepted can always be read again.
    assert_eq!(LampData::read(data.write().as_bytes()).unwrap(), data);

    let mut more = largest.clone();
    more.push(emitter("one more"));
    says(made(more).unwrap_err(), "more than 32 emitters");

    let mut points = emitter("one");
    points.spectrum = (0..=MAX_POINTS)
        .map(|p| (360.0 + p as f64 * 0.4, 1.0))
        .collect();
    says(made(vec![points]).unwrap_err(), "more than 1000 points");

    let mut source = emitter("one");
    source.source = long(MAX_TEXT + 1);
    says(made(vec![source]).unwrap_err(), "longer than 200");
    let name = emitter(&long(MAX_ATTRIBUTE + 1));
    says(made(vec![name]).unwrap_err(), "longer than 60");
    for field in ["manufacturer", "model", "mode"] {
        says(refused(|f| f[field] = json!(long(MAX_TEXT + 1))), field);
    }

    let mut file = data.write().into_bytes();
    file.resize(MAX_BYTES, b' ');
    assert!(LampData::read(&file).is_ok());
    file.push(b' ');
    says(LampData::read(&file).unwrap_err(), "larger than");
}

/// Does not compile if `LampData` can be deserialized past the checks of `read`:
/// then both traits fit and `_` cannot be told.
#[test]
fn can_only_be_read_with_the_checks() {
    trait OnlyChecked<A> {
        fn holds() {}
    }
    struct Deserializable;
    impl<T> OnlyChecked<()> for T {}
    impl<T: serde::de::DeserializeOwned> OnlyChecked<Deserializable> for T {}
    <LampData as OnlyChecked<_>>::holds();
}
