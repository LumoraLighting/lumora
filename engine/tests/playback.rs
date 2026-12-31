//! Playback tests with a synthetic profile and literal expected values.

use lumora_engine::cues::{CueList, Direction, Shift};
use lumora_engine::fade::Curve;
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::patch::Patch;
use lumora_engine::playback::{Error, FadeSettings, Mix, Playback};
use lumora_engine::profile::{Attribute, Frame, Profile, Renderer, Transition, FRAME_SIZE};
use std::collections::BTreeMap;

const S: i64 = 1_000_000;

fn fs(delay: i64, up: i64, down: i64) -> FadeSettings {
    FadeSettings {
        delay_us: delay,
        up_us: up,
        down_us: down,
        curve: Curve::Linear,
    }
}

fn attr(name: &str, coarse: u64, fine: Option<u64>, default: u64) -> Attribute {
    Attribute {
        name: name.into(),
        coarse,
        fine,
        default,
        transition: Transition::Fade,
    }
}

/// f1 at 1..3: dim (8-bit, default 0), pan (16-bit, default 32768).
fn playback() -> Playback {
    let profile = Profile::new(
        "Synth",
        "Test",
        "3ch",
        3,
        &[attr("dim", 1, None, 0), attr("pan", 2, Some(3), 32768)],
    )
    .unwrap();
    let mut patch = Patch::new();
    patch.add("f1", 1, 1, 3).unwrap();
    let profiles = BTreeMap::from([("f1".to_string(), profile)]);
    Playback::new(Renderer::new(&patch, &profiles).unwrap())
}

fn cues() -> CueList {
    let mut c = CueList::new();
    c.add_cue(
        "a",
        "1",
        &[("f1", "dim", Some(65280)), ("f1", "pan", Some(0))],
    )
    .unwrap();
    c.add_cue("b", "2", &[("f1", "dim", Some(0))]).unwrap();
    c.add_cue("c", "3", &[("f1", "dim", Some(65280))]).unwrap();
    c
}

fn get(p: &Playback, t: i64, attribute: &str) -> Option<u16> {
    p.values_at(t)
        .unwrap()
        .get(&("f1".to_string(), attribute.to_string()))
        .copied()
}

fn frame(p: &mut Playback, t: i64) -> [u8; 3] {
    let mut f = [[0u8; FRAME_SIZE]; 1];
    p.render_into(t, &mut f).unwrap();
    [f[0][0], f[0][1], f[0][2]]
}

#[test]
fn nothing_active_before_go() {
    let p = playback();
    assert!(p.values_at(0).unwrap().is_empty());
    let s = p.status(0).unwrap();
    assert_eq!((s.fading, s.paused), (false, false));
    assert_eq!(p.current_cue(1), None);
}

#[test]
fn up_fade_start_middle_end() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 2 * S, 0)).unwrap();
    assert_eq!(get(&p, 0, "dim"), Some(0));
    assert_eq!(get(&p, S, "dim"), Some(32640));
    assert_eq!(get(&p, 2 * S, "dim"), Some(65280));
    // pan fades down from its default 32768 to 0 using the down time (0).
    assert_eq!(get(&p, 0, "pan"), Some(0));
    assert!(p.status(S).unwrap().fading);
    assert!(!p.status(2 * S).unwrap().fading);
    assert_eq!(p.current_cue(1), Some("a"));
}

#[test]
fn down_fade_with_delay() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    p.go(1, &c, 10 * S, fs(S, 0, 4 * S)).unwrap();
    assert_eq!(get(&p, 10 * S, "dim"), Some(65280));
    assert_eq!(get(&p, 11 * S, "dim"), Some(65280)); // delay over
    assert_eq!(get(&p, 12 * S, "dim"), Some(48960));
    assert_eq!(get(&p, 13 * S, "dim"), Some(32640));
    assert_eq!(get(&p, 15 * S, "dim"), Some(0));
}

#[test]
fn interrupted_fade_does_not_jump_and_untouched_attribute_continues() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 4 * S, 4 * S)).unwrap(); // dim 0 -> 65280, pan 32768 -> 0
    assert_eq!(get(&p, S, "dim"), Some(16320));
    assert_eq!(get(&p, S, "pan"), Some(24576));
    // cue b: dim -> 0, pan unchanged: its fade keeps running.
    p.go(1, &c, S, fs(0, 4 * S, 2 * S)).unwrap();
    assert_eq!(get(&p, S, "dim"), Some(16320));
    assert_eq!(get(&p, 2 * S, "dim"), Some(8160));
    assert_eq!(get(&p, 3 * S, "dim"), Some(0));
    assert_eq!(get(&p, 2 * S, "pan"), Some(16384));
    assert_eq!(get(&p, 4 * S, "pan"), Some(0));
}

#[test]
fn pause_and_resume_keep_remaining_time() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 4 * S, 4 * S)).unwrap();
    p.pause(S).unwrap();
    assert!(p.is_paused());
    assert_eq!(get(&p, S, "dim"), Some(16320));
    assert_eq!(get(&p, 100 * S, "dim"), Some(16320));
    assert!(p.status(100 * S).unwrap().paused);
    p.resume(10 * S).unwrap();
    assert_eq!(get(&p, 10 * S, "dim"), Some(16320));
    assert_eq!(get(&p, 11 * S, "dim"), Some(32640));
    assert_eq!(get(&p, 13 * S, "dim"), Some(65280));
}

#[test]
fn command_while_paused_resumes_from_held_values() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 4 * S, 4 * S)).unwrap();
    p.pause(S).unwrap();
    p.go(1, &c, 20 * S, fs(0, 0, 4 * S)).unwrap(); // cue b, dim down in 4 s
    assert!(!p.is_paused());
    assert_eq!(get(&p, 20 * S, "dim"), Some(16320));
    assert_eq!(get(&p, 22 * S, "dim"), Some(8160));
}

#[test]
fn release_fades_to_default_then_removes() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap(); // dim 65280, pan 0
    p.release(1, S, fs(0, 2 * S, 2 * S)).unwrap();
    assert_eq!(p.current_cue(1), None);
    assert_eq!(get(&p, 2 * S, "dim"), Some(32640));
    assert_eq!(get(&p, 2 * S, "pan"), Some(16384));
    assert_eq!(get(&p, 3 * S, "dim"), None);
    assert_eq!(get(&p, 3 * S, "pan"), None);
    assert_eq!(frame(&mut p, 3 * S), [0, 128, 0]); // defaults again
    p.go(1, &c, 4 * S, fs(0, 0, 0)).unwrap(); // starts at the first cue
    assert_eq!(p.current_cue(1), Some("a"));
}

#[test]
fn frames_8_and_16_bit() {
    let (mut p, c) = (playback(), cues());
    assert_eq!(frame(&mut p, 0), [0, 128, 0]);
    let mut c2 = c.clone();
    c2.set_value("a", "f1", "pan", 0x1234, false).unwrap();
    p.go(1, &c2, 0, fs(0, 2 * S, 2 * S)).unwrap();
    assert_eq!(frame(&mut p, 0), [0, 128, 0]);
    // dim 32640 = 0x7F80, pan halfway 32768 -> 4660 = 18714 = 0x491A
    assert_eq!(frame(&mut p, S), [0x7F, 0x49, 0x1A]);
    assert_eq!(frame(&mut p, 2 * S), [0xFF, 0x12, 0x34]);
}

#[test]
fn programmer_overrides_until_cleared() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    p.set_programmer("f1", "dim", 0x4000).unwrap();
    assert_eq!(frame(&mut p, S)[0], 0x40);
    p.clear_programmer(None, None);
    assert_eq!(frame(&mut p, S)[0], 0xFF);
}

#[test]
fn errors_change_nothing() {
    let (mut p, c) = (playback(), cues());
    assert_eq!(p.back(1, &c, 0, fs(0, 0, 0)), Err(Error::NoCurrentCue));
    p.goto(1, &c, "c", 5, fs(0, 0, 0)).unwrap();
    assert_eq!(p.go(1, &c, 6, fs(0, 0, 0)), Err(Error::EndOfList));
    assert!(p.goto(1, &c, "zz", 6, fs(0, 0, 0)).is_err());
    assert_eq!(
        p.goto(1, &c, "a", 4, fs(0, 0, 0)),
        Err(Error::TimeWentBackwards)
    );
    assert_eq!(p.pause(4), Err(Error::TimeWentBackwards));
    assert!(p.values_at(4).is_err());
    assert!(p.go(1, &c, 6, fs(-1, 0, 0)).is_err());
    assert_eq!(p.current_cue(1), Some("c"));
    p.goto(1, &c, "a", 7, fs(0, 0, 0)).unwrap();
    assert_eq!(p.back(1, &c, 8, fs(0, 0, 0)), Err(Error::StartOfList));
    assert_eq!(p.current_cue(1), Some("a"));
}

#[test]
fn goto_equals_stepping() {
    let c = cues();
    let (mut x, mut y) = (playback(), playback());
    x.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    x.go(1, &c, 1, fs(0, 0, 0)).unwrap();
    x.go(1, &c, 2, fs(0, 0, 0)).unwrap();
    y.goto(1, &c, "c", 2, fs(0, 0, 0)).unwrap();
    assert_eq!(x.values_at(10).unwrap(), y.values_at(10).unwrap());
    x.back(1, &c, 11, fs(0, 0, 0)).unwrap();
    y.goto(1, &c, "b", 11, fs(0, 0, 0)).unwrap();
    assert_eq!(x.values_at(12).unwrap(), y.values_at(12).unwrap());
}

#[test]
fn list_edits_apply_at_next_command_and_renumber_is_defined() {
    let (mut p, mut c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    c.set_value("a", "f1", "dim", 0x1000, false).unwrap();
    assert_eq!(get(&p, 1, "dim"), Some(65280)); // not yet
    c.renumber("a", "9").unwrap(); // a is now last
    assert_eq!(p.go(1, &c, 2, fs(0, 0, 0)), Err(Error::EndOfList));
    p.back(1, &c, 3, fs(0, 0, 0)).unwrap();
    assert_eq!(p.current_cue(1), Some("c"));
    // A current cue missing from the list: go/back error, goto recovers.
    let empty = CueList::new();
    assert_eq!(
        p.go(1, &empty, 4, fs(0, 0, 0)),
        Err(Error::CurrentCueMissing)
    );
    assert_eq!(
        p.back(1, &empty, 4, fs(0, 0, 0)),
        Err(Error::CurrentCueMissing)
    );
}

#[test]
fn unpatched_attribute_is_an_error_and_changes_nothing() {
    let (mut p, mut c) = (playback(), cues());
    c.add_cue("d", "4", &[("zz", "dim", Some(1))]).unwrap();
    p.goto(1, &c, "c", 0, fs(0, 0, 0)).unwrap();
    assert_eq!(p.go(1, &c, 1, fs(0, 0, 0)), Err(Error::UnknownAttribute));
    assert_eq!(p.current_cue(1), Some("c"));
}

#[test]
fn reading_often_equals_reading_once() {
    let c = cues();
    let run = |reads: bool| {
        let mut p = playback();
        let mut f: [Frame; 1] = [[0; FRAME_SIZE]];
        let mut at = |p: &mut Playback, t: i64| {
            if reads {
                p.render_into(t, &mut f).unwrap();
                let _ = p.values_at(t).unwrap();
                let _ = p.status(t).unwrap();
            }
        };
        p.go(1, &c, 0, fs(0, 4 * S, 4 * S)).unwrap();
        for t in (0..S).step_by(77_777) {
            at(&mut p, t);
        }
        p.pause(S).unwrap();
        for t in [S, 2 * S, 3 * S] {
            at(&mut p, t);
        }
        p.resume(5 * S).unwrap();
        p.go(1, &c, 6 * S, fs(S, 3 * S, 3 * S)).unwrap();
        for t in (6 * S..9 * S).step_by(123_457) {
            at(&mut p, t);
        }
        p.release(1, 9 * S, fs(0, 2 * S, 2 * S)).unwrap();
        for t in (9 * S..12 * S).step_by(99_999) {
            at(&mut p, t);
        }
        p.render_into(12 * S, &mut f).unwrap();
        (p.values_at(12 * S).unwrap(), f[0])
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn unknown_programmer_value_is_rejected_and_frames_keep_rendering() {
    let (mut p, c) = (playback(), cues());
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    for (fixture, attribute) in [("f1", "typo"), ("f9", "dim")] {
        assert_eq!(
            p.set_programmer(fixture, attribute, 1),
            Err(Error::UnknownAttribute)
        );
    }
    assert_eq!(frame(&mut p, S)[0], 0xFF);
}

#[test]
fn release_to_the_same_target_keeps_the_running_fade() {
    let mut p = playback();
    let mut c = cues();
    c.add_cue("d", "4", &[("f1", "pan", Some(32768))]).unwrap();
    c.add_cue("e", "5", &[("f1", "pan", None)]).unwrap();
    p.goto(1, &c, "a", 0, fs(0, 0, 0)).unwrap();
    // Pan fades from 0 to its default, 32768, over 4 s.
    p.goto(1, &c, "d", 0, fs(0, 4 * S, 4 * S)).unwrap();
    // Released halfway, and later active again with the same value.
    p.go(1, &c, 2 * S, fs(S, 10 * S, 10 * S)).unwrap();
    assert_eq!(get(&p, 3 * S, "pan"), Some(24576));
    assert_eq!(get(&p, 4 * S, "pan"), None);
    p.back(1, &c, 3 * S, fs(S, 10 * S, 10 * S)).unwrap();
    assert_eq!(get(&p, 3 * S + S / 2, "pan"), Some(28672));
    assert_eq!(get(&p, 4 * S, "pan"), Some(32768));
}

/// f1 at 1..3: dim fades, wheel snaps (default 0x1000), reset is locked.
fn snapping() -> Playback {
    let with = |a: Attribute, transition| Attribute { transition, ..a };
    let rows = [
        attr("dim", 1, None, 0),
        with(attr("wheel", 2, None, 0x1000), Transition::Snap),
        with(attr("reset", 3, None, 0x0A00), Transition::Locked),
    ];
    let profile = Profile::new("Synth", "Test", "snap", 3, &rows).unwrap();
    let mut patch = Patch::new();
    patch.add("f1", 1, 1, 3).unwrap();
    let profiles = BTreeMap::from([("f1".to_string(), profile)]);
    Playback::new(Renderer::new(&patch, &profiles).unwrap())
}

fn wheel_cues() -> CueList {
    let mut c = CueList::new();
    let both = [("f1", "dim", Some(0xFF00)), ("f1", "wheel", Some(0x8000))];
    c.add_cue("a", "1", &both).unwrap();
    c.add_cue("b", "2", &[("f1", "wheel", Some(0x4000))])
        .unwrap();
    c.add_cue("c", "3", &[("f1", "wheel", None)]).unwrap();
    c
}

#[test]
fn snap_goes_straight_to_the_target_after_the_delay() {
    let (mut p, c) = (snapping(), wheel_cues());
    // No delay: at once, while dim still fades.
    p.go(1, &c, 0, fs(0, 4 * S, 4 * S)).unwrap();
    assert_eq!(get(&p, 0, "wheel"), Some(0x8000));
    assert_eq!(get(&p, 2 * S, "dim"), Some(0x7F80));
    assert_eq!(frame(&mut p, 2 * S), [0x7F, 0x80, 0x0A]);
    // With a delay it holds, then changes.
    p.go(1, &c, 5 * S, fs(S, 4 * S, 4 * S)).unwrap();
    assert_eq!(get(&p, 6 * S - 1, "wheel"), Some(0x8000));
    assert!(p.status(6 * S - 1).unwrap().fading);
    assert_eq!(get(&p, 6 * S, "wheel"), Some(0x4000));
    assert!(!p.status(6 * S).unwrap().fading);
    // Released: holds, then the default, which is then removed.
    p.go(1, &c, 7 * S, fs(S, 4 * S, 4 * S)).unwrap();
    assert_eq!(get(&p, 8 * S - 1, "wheel"), Some(0x4000));
    assert_eq!(get(&p, 8 * S, "wheel"), None);
    assert_eq!(frame(&mut p, 8 * S)[1], 0x10);
}

#[test]
fn snap_interrupted_or_paused_during_its_delay() {
    let (mut p, c) = (snapping(), wheel_cues());
    p.go(1, &c, 0, fs(2 * S, 4 * S, 4 * S)).unwrap();
    // Interrupted before it changed: still the default, with a new delay.
    p.go(1, &c, S, fs(2 * S, 4 * S, 4 * S)).unwrap();
    assert_eq!(get(&p, 3 * S - 1, "wheel"), Some(0x1000));
    // Paused with half a second left.
    p.pause(2 * S + S / 2).unwrap();
    assert_eq!(get(&p, 9 * S, "wheel"), Some(0x1000));
    p.resume(10 * S).unwrap();
    assert_eq!(get(&p, 10 * S + S / 2 - 1, "wheel"), Some(0x1000));
    assert_eq!(get(&p, 10 * S + S / 2, "wheel"), Some(0x4000));
}

#[test]
fn locked_attributes_cannot_be_set() {
    let (mut p, mut c) = (snapping(), wheel_cues());
    // Releasing a locked attribute does nothing.
    c.add_cue("d", "4", &[("f1", "reset", None)]).unwrap();
    c.add_cue("e", "5", &[("f1", "reset", Some(0x0A00))])
        .unwrap();
    p.goto(1, &c, "d", 0, fs(0, 0, 0)).unwrap();
    assert_eq!(frame(&mut p, 0), [0xFF, 0x10, 0x0A]);
    assert_eq!(p.go(1, &c, S, fs(0, 0, 0)), Err(Error::LockedAttribute));
    assert_eq!(
        p.set_programmer("f1", "reset", 0x8200),
        Err(Error::LockedAttribute)
    );
    assert_eq!(p.current_cue(1), Some("d"));
    assert_eq!(frame(&mut p, 0), [0xFF, 0x10, 0x0A]);
}

/// f1 and f2, each with dimmer, pan and tilt (8-bit, default 0).
fn pair() -> Playback {
    let rows = [
        attr("dimmer", 1, None, 0),
        attr("pan", 2, None, 0),
        attr("tilt", 3, None, 0),
    ];
    let profile = Profile::new("Synth", "Test", "pair", 3, &rows).unwrap();
    let mut patch = Patch::new();
    patch.add("f1", 1, 1, 3).unwrap();
    patch.add("f2", 1, 4, 3).unwrap();
    let profiles = BTreeMap::from([
        ("f1".to_string(), profile.clone()),
        ("f2".to_string(), profile),
    ]);
    Playback::new(Renderer::new(&patch, &profiles).unwrap())
}

fn key(unit: &str, attribute: &str) -> (String, String) {
    (unit.into(), attribute.into())
}

fn at(p: &Playback, t: i64, unit: &str, attribute: &str) -> u16 {
    let values = p.values_at(t).unwrap();
    values.get(&key(unit, attribute)).copied().unwrap_or(0)
}

const TOP: i64 = 60_000;

/// One cue with all of f1 and the dimmer of f2.
fn one_cue() -> CueList {
    let mut c = CueList::new();
    let changes = [
        ("f1", "dimmer", Some(TOP)),
        ("f1", "pan", Some(TOP)),
        ("f1", "tilt", Some(TOP)),
        ("f2", "dimmer", Some(TOP)),
    ];
    c.add_cue("a", "1", &changes).unwrap();
    c
}

fn part(c: &mut CueList, cue: &str, number: i64, time: FadeSettings, keys: &[(&str, &str)]) {
    c.set_part_time(cue, number, time).unwrap();
    let keys: Vec<_> = keys.iter().map(|(u, a)| key(u, a)).collect();
    c.put_in_part(cue, number, &keys).unwrap();
}

/// Where it is 0 until `delay` and at `TOP` after `up`, going straight.
fn arrives(p: &Playback, unit: &str, attribute: &str, delay: i64, up: i64) {
    let value = |t| at(p, t, unit, attribute);
    assert_eq!(value(delay * S), 0, "{unit} {attribute}");
    assert_eq!(value(delay * S + up * S / 2), 30_000, "{unit} {attribute}");
    assert!(value((delay + up) * S - S / 10) < 60_000);
    assert_eq!(value((delay + up) * S), 60_000, "{unit} {attribute}");
}

#[test]
fn parts_fade_with_their_times_and_the_rest_with_that_of_the_cue() {
    let (mut p, mut c) = (pair(), one_cue());
    part(&mut c, "a", 1, fs(S, 2 * S, 0), &[("f1", "dimmer")]);
    part(&mut c, "a", 2, fs(3 * S, 4 * S, 0), &[("f1", "pan")]);
    // The time of a part goes before that of a feature group.
    let group = Some(fs(0, 8 * S, 8 * S));
    c.set_own_time("a", "position", group).unwrap();
    p.go(1, &c, 0, fs(0, 6 * S, 6 * S)).unwrap();
    arrives(&p, "f1", "dimmer", 1, 2);
    arrives(&p, "f1", "pan", 3, 4);
    arrives(&p, "f1", "tilt", 0, 8);
    arrives(&p, "f2", "dimmer", 0, 6);
    // The last part is the last to arrive; here the feature group is later.
    assert_eq!(p.cue_complete_us(1), Some(8 * S));
}

#[test]
fn a_cue_is_complete_with_its_last_part() {
    let (mut p, mut c) = (pair(), one_cue());
    part(&mut c, "a", 7, fs(5 * S, 4 * S, 0), &[("f2", "dimmer")]);
    part(&mut c, "a", 8, fs(20 * S, S, 0), &[]);
    p.go(1, &c, 0, fs(0, 2 * S, 2 * S)).unwrap();
    assert_eq!(p.cue_complete_us(1), Some(9 * S));
    assert!(p.status(9 * S - 1).unwrap().fading);
    assert!(!p.status(9 * S).unwrap().fading);
}

#[test]
fn a_shift_adds_to_the_delay_of_a_part_and_rate_applies() {
    let (mut p, mut c) = (pair(), one_cue());
    let keys = [("f1", "dimmer"), ("f2", "dimmer")];
    part(&mut c, "a", 1, fs(S, 2 * S, 0), &keys);
    let shift = Shift {
        from: Direction::Start,
        units: vec!["f1".into(), "f2".into()],
        us: 3 * S,
    };
    c.set_shift("a", "dimmer", Some(shift)).unwrap();
    p.go(1, &c, 0, fs(0, 6 * S, 6 * S)).unwrap();
    arrives(&p, "f1", "dimmer", 1, 2);
    arrives(&p, "f2", "dimmer", 4, 2);
    assert_eq!(p.cue_complete_us(1), Some(6 * S));
    // Twice as fast: delays, shift and times are half.
    let mut p = pair();
    let rate = Master {
        does: Does::Rate,
        ..Master::default()
    };
    p.set_masters(Masters {
        all: BTreeMap::from([("r".to_string(), rate)]),
        ..Masters::default()
    });
    assert!(p.set_master_level("r", 20_000));
    p.go(1, &c, 0, fs(0, 6 * S, 6 * S)).unwrap();
    assert_eq!(at(&p, 2 * S, "f2", "dimmer"), 0);
    assert_eq!(at(&p, 2 * S + S / 2, "f2", "dimmer"), 30_000);
    assert_eq!(at(&p, 3 * S, "f2", "dimmer"), 60_000);
    assert_eq!(p.cue_complete_us(1), Some(3 * S));
}

#[test]
fn a_cue_without_parts_plays_as_before() {
    let (mut p, mut c) = (pair(), one_cue());
    let group = Some(fs(S, 8 * S, 8 * S));
    c.set_own_time("a", "position", group).unwrap();
    p.go(1, &c, 0, fs(2 * S, 6 * S, 6 * S)).unwrap();
    arrives(&p, "f1", "dimmer", 2, 6);
    arrives(&p, "f1", "pan", 1, 8);
    arrives(&p, "f2", "dimmer", 2, 6);
    assert_eq!(p.cue_complete_us(1), Some(9 * S));
}

#[test]
fn only_values_in_a_part_take_its_time() {
    let (mut p, mut c) = (pair(), one_cue());
    // Cue b lets go of pan, changes tilt and tracks the dimmers.
    let changes = [("f1", "pan", None), ("f1", "tilt", Some(0))];
    c.add_cue("b", "2", &changes).unwrap();
    part(&mut c, "b", 1, fs(S, 2 * S, 2 * S), &[("f1", "pan")]);
    part(&mut c, "a", 1, fs(0, 20 * S, 20 * S), &[("f1", "dimmer")]);
    c.set_assert("b", true).unwrap();
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    // Cue b asserts the dimmer, which keeps its running fade.
    p.go(1, &c, 10 * S, fs(0, 4 * S, 4 * S)).unwrap();
    assert_eq!(at(&p, 10 * S, "f1", "dimmer"), 30_000);
    assert_eq!(at(&p, 20 * S, "f1", "dimmer"), 60_000);
    // The release is in a part.
    assert_eq!(at(&p, 11 * S, "f1", "pan"), 60_000);
    assert_eq!(at(&p, 12 * S, "f1", "pan"), 30_000);
    assert_eq!(at(&p, 13 * S, "f1", "pan"), 0);
    assert_eq!(at(&p, 12 * S, "f1", "tilt"), 30_000);
    // Back to a: by its parts, and not by those of the cue that is left.
    p.back(1, &c, 30 * S, fs(0, 4 * S, 4 * S)).unwrap();
    assert_eq!(at(&p, 32 * S, "f1", "pan"), 30_000);
    assert_eq!(at(&p, 32 * S, "f1", "tilt"), 30_000);
    assert_eq!(at(&p, 34 * S, "f1", "tilt"), 60_000);
    // Going to b again is as going there the first time.
    p.goto(1, &c, "b", 40 * S, fs(0, 4 * S, 4 * S)).unwrap();
    assert_eq!(at(&p, 41 * S, "f1", "pan"), 60_000);
    assert_eq!(at(&p, 43 * S, "f1", "pan"), 0);
}

#[test]
fn a_tracked_value_has_the_time_of_the_cue_that_is_started() {
    let (mut p, mut c) = (pair(), one_cue());
    c.add_cue("b", "2", &[("f1", "tilt", Some(0))]).unwrap();
    part(&mut c, "a", 1, fs(5 * S, 20 * S, 0), &[("f1", "dimmer")]);
    p.goto(1, &c, "b", 0, fs(0, 4 * S, 4 * S)).unwrap();
    arrives(&p, "f1", "dimmer", 0, 4);
}

#[test]
fn a_time_to_fade_in_goes_before_parts() {
    let (mut p, mut c) = (pair(), one_cue());
    part(&mut c, "a", 1, fs(5 * S, 20 * S, 0), &[("f1", "dimmer")]);
    p.set_fade_in(1, Some(2 * S));
    p.go(1, &c, 0, fs(0, 4 * S, 4 * S)).unwrap();
    arrives(&p, "f1", "dimmer", 0, 2);
    assert_eq!(p.cue_complete_us(1), Some(2 * S));
}

#[test]
fn getting_ready_in_the_dark_goes_before_parts() {
    let mut p = pair();
    let mut c = CueList::new();
    c.add_cue("a", "1", &[("f1", "tilt", Some(0))]).unwrap();
    c.add_cue("b", "2", &[("f1", "tilt", Some(100))]).unwrap();
    let lit = [("f1", "dimmer", Some(TOP)), ("f1", "pan", Some(TOP))];
    c.add_cue("c", "3", &lit).unwrap();
    c.set_mib("c", true).unwrap();
    part(&mut c, "c", 1, fs(5 * S, 20 * S, 20 * S), &[("f1", "pan")]);
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    assert!(p.prepare(1, &c, 0).unwrap());
    // Two seconds, as ever.
    assert_eq!(at(&p, 2 * S, "f1", "pan"), 60_000);
}

/// f1 goes over to an effect on its dimmer, which cue b lets go.
#[test]
fn an_effect_keeps_moving_while_its_amount_fades_in_a_part() {
    let mut p = pair();
    let mut c = CueList::new();
    let on = [
        ("f1", "dimmer.amount", Some(TOP)),
        ("f1", "dimmer.speed", Some(6000)),
    ];
    c.add_cue("a", "1", &on).unwrap();
    let off = [("f1", "dimmer.amount", None), ("f1", "dimmer.speed", None)];
    c.add_cue("b", "2", &off).unwrap();
    part(
        &mut c,
        "b",
        1,
        fs(S, 8 * S, 8 * S),
        &[("f1", "dimmer.amount")],
    );
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    p.go(1, &c, S, fs(0, 2 * S, 2 * S)).unwrap();
    assert_eq!(at(&p, 6 * S, "f1", "dimmer.amount"), 30_000);
    assert_eq!(at(&p, 10 * S - 1, "f1", "dimmer.speed"), 6000);
    assert_eq!(at(&p, 10 * S, "f1", "dimmer.speed"), 0);
}

#[test]
fn a_part_times_taking_over_from_the_programmer_in_a_mixing_list() {
    let (mut p, mut c) = (pair(), one_cue());
    part(&mut c, "a", 1, fs(S, 4 * S, 4 * S), &[("f1", "dimmer")]);
    p.set_mix(1, Mix::Highest, 0, fs(0, 0, 0)).unwrap();
    p.set_programmer("f1", "dimmer", 20_000).unwrap();
    p.go(1, &c, 0, fs(0, 20 * S, 20 * S)).unwrap();
    assert_eq!(p.glide(&key("f1", "dimmer"), 0).map(|g| g.0), Some(20_000));
    assert!(p.glide(&key("f1", "dimmer"), 5 * S - 1).is_some());
    assert!(p.glide(&key("f1", "dimmer"), 5 * S).is_none());
    assert_eq!(at(&p, 5 * S, "f1", "dimmer"), 60_000);
}

/// List 1 mixes, and goes from cue a to a cue b where the dimmer of f1 is in a
/// part with this time, 10 s in. The cue has 10 s.
fn mixing(from: i64, to: Option<i64>, time: FadeSettings) -> Playback {
    let mut p = pair();
    let mut c = CueList::new();
    c.add_cue("a", "1", &[("f1", "dimmer", Some(from))])
        .unwrap();
    c.add_cue("b", "2", &[("f1", "dimmer", to)]).unwrap();
    part(&mut c, "b", 1, time, &[("f1", "dimmer")]);
    p.set_mix(1, Mix::Highest, 0, fs(0, 0, 0)).unwrap();
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    p.go(1, &c, 10 * S, fs(0, 10 * S, 10 * S)).unwrap();
    p
}

#[test]
fn a_mixing_list_goes_to_a_value_in_a_part_with_its_time() {
    // What is sent for the dimmer of f1, which smoothing is part of.
    let sent = |p: &mut Playback, t| {
        let mut f = [[0u8; FRAME_SIZE]; 1];
        p.render_into(t, &mut f).unwrap();
        f[0][0]
    };
    // At once: down, up, and when the cue lets go.
    let cases = [
        (TOP, Some(100), fs(0, 5 * S, 0), 0),
        (100, Some(TOP), fs(0, 0, 5 * S), 234),
        (TOP, None, fs(0, 0, 0), 0),
    ];
    for (from, to, time, end) in cases {
        let mut p = mixing(from, to, time);
        assert_eq!(sent(&mut p, 10 * S), end, "{from} {to:?}");
        assert_eq!(p.cue_complete_us(1), Some(0), "{from} {to:?}");
    }
    let mut p = mixing(TOP, Some(0), fs(S, 0, 4 * S));
    assert_eq!(sent(&mut p, 11 * S), 234);
    assert_eq!(sent(&mut p, 13 * S), 117);
    assert_eq!(sent(&mut p, 15 * S), 0);
    assert_eq!(p.cue_complete_us(1), Some(5 * S));
}

#[test]
fn an_effect_value_let_go_without_its_amount_has_the_time_of_its_part() {
    let mut p = pair();
    let mut c = CueList::new();
    let on = [
        ("f1", "dimmer.amount", Some(TOP)),
        ("f1", "dimmer.speed", Some(6000)),
    ];
    c.add_cue("a", "1", &on).unwrap();
    c.add_cue("b", "2", &[("f1", "dimmer.speed", None)])
        .unwrap();
    part(
        &mut c,
        "b",
        1,
        fs(2 * S, 3 * S, 3 * S),
        &[("f1", "dimmer.speed")],
    );
    p.go(1, &c, 0, fs(0, 0, 0)).unwrap();
    p.go(1, &c, 10 * S, fs(0, S, S)).unwrap();
    assert_eq!(at(&p, 15 * S - 1, "f1", "dimmer.speed"), 6000);
    assert_eq!(at(&p, 15 * S, "f1", "dimmer.speed"), 0);
    assert_eq!(at(&p, 15 * S, "f1", "dimmer.amount"), 60_000);
}

#[test]
fn holders_are_the_list_that_changed_an_attribute_and_the_one_seen() {
    let mut p = playback();
    let cues = cues();
    p.go(1, &cues, 0, fs(0, 0, 0)).unwrap();
    p.go(1, &cues, 0, fs(0, 0, 0)).unwrap();
    p.go(2, &cues, S, fs(0, 0, 0)).unwrap();
    let holder = |p: &Playback, at| {
        let all = p.holders(at).unwrap();
        all.into_iter()
            .find(|h| h.attribute == "dim")
            .map(|h| (h.list, h.shows, h.value, h.went))
    };
    assert_eq!(holder(&p, 2 * S), Some((Some(2), Some(2), 65280, None)));
    // A list that lets go has it until its fade is done.
    p.release(2, 2 * S, fs(0, S, S)).unwrap();
    assert_eq!(holder(&p, 2 * S + S / 2).unwrap().0, Some(2));
    // Then that of list 1 is seen, and list 2 changed it, downwards.
    assert_eq!(holder(&p, 4 * S), Some((Some(2), Some(1), 0, Some(-1))));
    p.release(1, 4 * S, fs(0, 0, 0)).unwrap();
    assert_eq!(holder(&p, 5 * S), None);
}

#[test]
fn holders_of_an_offset_leave_out_a_list_that_let_go() {
    let mut p = playback();
    let mut offset = CueList::new();
    let by = 40000;
    offset
        .add_cue("o", "1", &[("f1", "pan.offset", Some(by))])
        .unwrap();
    p.go(1, &offset, 0, fs(0, 0, 0)).unwrap();
    p.go(2, &offset, S, fs(0, 0, 0)).unwrap();
    let list = |p: &Playback, at| {
        let all = p.holders(at).unwrap();
        all.into_iter()
            .find(|h| h.attribute == "pan.offset")
            .and_then(|h| h.list)
    };
    assert_eq!(list(&p, 2 * S), Some(2));
    p.release(2, 2 * S, fs(0, 0, 0)).unwrap();
    assert_eq!(list(&p, 3 * S), Some(1));
}
