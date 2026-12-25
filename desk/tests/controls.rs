//! What MIDI and OSC inputs do, in the show file.

use lumora_desk::controls::{check_input, Control, Controls, Fader, MAX_CONTROLS, MAX_PATH};
use lumora_desk::keys::Piece;
use lumora_desk::show::Show;
use serde_json::{json, Value};

fn file(controls: Value) -> String {
    json!({ "controls": controls }).to_string()
}

fn error(controls: Value) -> String {
    Show::loads(&file(controls)).unwrap_err()
}

fn saved(controls: &[(&str, Control)]) -> Show {
    let mut show = Show::default();
    let all = controls.iter().map(|(i, c)| (i.to_string(), c.clone()));
    show.controls = Controls(all.collect());
    let text = show.dumps();
    let loaded = Show::loads(&text).unwrap();
    assert_eq!(loaded, show);
    assert_eq!(loaded.dumps(), text);
    loaded
}

#[test]
fn each_kind_is_saved_and_loaded() {
    let line = |text: &str| vec![Piece::Text(text.into())];
    let button = |press, release| Control::Button { press, release };
    saved(&[
        ("cc:1:0", Control::Fader(Fader::Variable(1))),
        ("cc:1:1", Control::Fader(Fader::Variable(64))),
        ("cc:16:127", Control::Fader(Fader::Master)),
        ("note:1:0", Control::Fader(Fader::Named("master-1".into()))),
        ("osc:/fader/1", Control::Fader(Fader::List(3))),
        ("note:10:36", button(line("tap"), None)),
        ("osc:/go", button(vec![Piece::List(2)], Some(line("off")))),
    ]);
}

#[test]
fn the_file_is_written_like_this() {
    let written = json!({
        "cc:1:7": { "fader": "master" },
        "cc:1:8": { "fader": { "variable": 2 } },
        "cc:1:9": { "fader": { "named": "master-1" } },
        "cc:1:10": { "fader": { "list": 4 } },
        "note:1:1": { "button": { "press": [{ "text": "go" }] } },
        "note:1:2": { "button": {
            "press": [{ "macro": "macro-1" }],
            "release": [{ "snapshot": "snapshot-1" }],
        } },
    });
    let show = Show::loads(&file(written.clone())).unwrap();
    let dumped: Value = serde_json::from_str(&show.dumps()).unwrap();
    assert_eq!(dumped["controls"], written);
}

#[test]
fn an_older_show_is_as_before() {
    let older = json!({
        "keys": { "F5": [{ "text": "go" }] },
        "songs": [{ "name": "Opening" }],
    });
    let show = Show::loads(&older.to_string()).unwrap();
    assert!(show.controls.0.is_empty());
    assert_eq!(show.keys.0.len(), 1);
    assert_eq!(show.songs.len(), 1);
    let text = show.dumps();
    assert!(!text.contains("controls"), "{text}");
    assert_eq!(Show::loads(&text).unwrap(), show);
    let empty = Show::loads("{}").unwrap();
    assert_eq!(Show::loads(&file(json!({}))).unwrap(), empty);
}

#[test]
fn an_input_is_written_in_one_way() {
    let longest = format!("osc:/{}", "a".repeat(MAX_PATH - 1));
    assert_eq!(MAX_PATH, 100);
    for input in [
        "cc:1:0",
        "cc:16:127",
        "note:9:60",
        "osc:/a",
        "osc:/Fader/1:2",
        &longest,
    ] {
        assert!(check_input(input).is_ok(), "{input}");
    }
    let long = longest.clone() + "a";
    for input in [
        "",
        "cc",
        "cc:1",
        "cc:0:1",
        "cc:17:1",
        "cc:1:128",
        "cc:1:256",
        "cc:01:1",
        "cc:1:007",
        "cc:+1:1",
        "cc:1:-0",
        "cc: 1:1",
        "cc:1:1 ",
        "cc:1:1:1",
        "CC:1:1",
        "Note:1:1",
        "pitch:1:1",
        "osc:",
        "osc:/",
        "osc:a",
        "osc:ab",
        "osc:/a b",
        "osc:/a\n",
        "osc:/å",
        "OSC:/a",
        &long,
    ] {
        assert!(check_input(input).is_err(), "{input:?}");
        let controls = json!({ input: { "fader": "master" } });
        assert!(error(controls).starts_with("controls: "), "{input:?}");
    }
}

#[test]
fn wrong_controls_are_not_loaded() {
    let press = json!([{ "text": "go" }]);
    for control in [
        json!(null),
        json!("fader"),
        json!({}),
        json!({ "knob": "master" }),
        json!({ "fader": "grand" }),
        json!({ "fader": { "variable": 0 } }),
        json!({ "fader": { "variable": 65 } }),
        json!({ "fader": { "variable": "speed" } }),
        json!({ "fader": { "named": "" } }),
        json!({ "fader": { "named": "a\n" } }),
        json!({ "fader": { "named": "a".repeat(101) } }),
        json!({ "fader": { "list": 0 } }),
        json!({ "fader": { "list": -1 } }),
        json!({ "fader": { "list": 1, "variable": 1 } }),
        json!({ "fader": "master", "button": { "press": press } }),
        json!({ "button": {} }),
        json!({ "button": { "release": press } }),
        json!({ "button": { "press": [] } }),
        json!({ "button": { "press": [{ "text": "" }] } }),
        json!({ "button": { "press": press, "release": [] } }),
        json!({ "button": { "press": press, "release": [{ "text": "a\u{7}" }] } }),
        json!({ "button": { "press": press, "extra": 1 } }),
    ] {
        let message = error(json!({ "cc:1:1": control }));
        assert!(message.starts_with("controls: "), "{control}: {message}");
    }
    for controls in [json!([]), json!(null), json!("a")] {
        assert!(error(controls).starts_with("controls: "));
    }
}

#[test]
fn a_control_for_what_is_gone_stays_and_the_show_opens() {
    saved(&[
        ("cc:1:1", Control::Fader(Fader::Variable(9))),
        ("cc:1:2", Control::Fader(Fader::Named("master-9".into()))),
        ("cc:1:3", Control::Fader(Fader::List(99))),
    ]);
}

#[test]
fn a_show_has_at_most_500_controls() {
    assert_eq!(MAX_CONTROLS, 500);
    let controls = |n: usize| {
        let all = (0..n).map(|i| (format!("osc:/{i}"), json!({ "fader": "master" })));
        Value::Object(all.collect())
    };
    assert!(Show::loads(&file(controls(MAX_CONTROLS))).is_ok());
    assert!(error(controls(MAX_CONTROLS + 1)).contains("at most 500"));
}
