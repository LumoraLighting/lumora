//! The engine without a desk: only messages. Nothing is sent.

use lumora_engine::cues::{CueList, Direction, Shift};
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::playback::Mix;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{
    decode, encode, Answer, Ask, Do, Edit, ListEdit, Origin, Patched, Play, Request, Rhythm,
    SpeedMaster, TempoSource, Timing, MAIN,
};

const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;

fn edit() -> Edit {
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(65535))])
        .unwrap();
    cues.add_cue("b", "2", &[("one", "dimmer", Some(0))])
        .unwrap();
    let unit = Unit {
        fixture: "one".into(),
        kind: "ltx".into(),
        universe: 1,
        address: 1,
        more: Vec::new(),
    };
    let profile = Profile::loads(PROFILE).unwrap();
    Edit {
        whole: true,
        patch: Some(Patched {
            units: Units::from([(1, unit)]),
            types: Types::from([("ltx".to_string(), profile)]),
        }),
        lists: main(cues, &[]),
        ..Edit::default()
    }
}

fn main(cues: CueList, gone: &[&str]) -> Vec<ListEdit> {
    vec![ListEdit {
        number: MAIN,
        cues,
        cues_gone: gone.iter().map(|id| id.to_string()).collect(),
        priority: 5,
        ..ListEdit::default()
    }]
}

fn act(stage: &mut Stage, what: Do, t: i64) -> Result<Answer, String> {
    // As it comes over the connection.
    let line = encode(&Request::Do(what)).unwrap();
    assert!(!line.contains('\n'));
    let Request::Do(what) = decode(&line).unwrap() else {
        panic!()
    };
    stage.act(what, t)
}

fn dimmer(stage: &mut Stage, t: i64) -> u8 {
    stage.tick(t).unwrap();
    stage.frames()[0][52]
}

#[test]
fn messages_are_enough_to_play_a_show() {
    let mut stage = Stage::new().unwrap();
    stage.tick(0).unwrap();
    assert!(act(&mut stage, Do::Go, 0).is_err());
    let answer = act(&mut stage, Do::Edit(Box::new(edit())), 0).unwrap();
    assert_eq!(answer, Answer::Universes(vec![1]));
    act(&mut stage, Do::Go, S).unwrap();
    assert_eq!(dimmer(&mut stage, S), 255);
    let Answer::Look(look) = stage.ask(&Ask::Look, S).unwrap() else {
        panic!()
    };
    assert_eq!(look.current.as_deref(), Some("a"));

    // Only what changed: a value on top, and then the cue under it.
    let value = |v| Edit {
        values: vec![("one".into(), "dimmer".into(), v)],
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(value(0x8000))), S).unwrap();
    assert_eq!(dimmer(&mut stage, S), 0x80);
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(0x4000))])
        .unwrap();
    let change = Edit {
        lists: main(cues, &[]),
        values_gone: vec![("one".into(), "dimmer".into())],
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(change)), S).unwrap();
    assert_eq!(dimmer(&mut stage, S), 0x40);

    // The cue on stage is deleted: its look stays.
    let gone = Edit {
        lists: main(CueList::new(), &["a"]),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(gone)), S).unwrap();
    assert_eq!(dimmer(&mut stage, 2 * S), 0x40);
    act(&mut stage, Do::Goto("b".into()), 2 * S).unwrap();
    assert_eq!(dimmer(&mut stage, 2 * S), 0);

    // A patch that cannot be used changes nothing.
    let mut bad = edit();
    bad.patch.as_mut().unwrap().types.clear();
    assert!(act(&mut stage, Do::Edit(Box::new(bad)), 2 * S).is_err());
    act(&mut stage, Do::Goto("b".into()), 2 * S).unwrap();
}

#[test]
fn nonsense_is_refused() {
    for line in [
        "",
        "{}",
        "{\"Do\":\"Dance\"}",
        "{\"Do\":{\"Master\":70000}}",
    ] {
        assert!(decode::<Request>(line).is_err(), "{line}");
    }
}

#[test]
fn values_of_plugins_lie_between_cues_and_programmer() {
    let mut stage = Stage::new().unwrap();
    act(&mut stage, Do::Edit(Box::new(edit())), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    let dim = |v| vec![("one".to_string(), "dimmer".to_string(), v)];
    let key = || vec![("one".to_string(), "dimmer".to_string())];
    let (a, b) = (1, 2);
    stage.set(a, "a", dim(0x1000), vec![]).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x10);
    // Among plugins the latest wins, and the other is still there after it.
    stage.set(b, "b", dim(0x2000), vec![]).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x20);
    stage.set(a, "a", dim(0x3000), vec![]).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x30);
    stage.set(a, "a", vec![], key()).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x20);

    // The programmer is over both.
    let own = Edit {
        values: dim(0x8000),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(own)), 0).unwrap();
    stage.set(b, "b", dim(0x4000), vec![]).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x80);
    let clear = Edit {
        values_gone: key(),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(clear)), 0).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x40);

    // One value that cannot be set stops all of them.
    let mut bad = dim(0x5000);
    bad.push(("two".into(), "dimmer".into(), 0));
    assert!(stage.set(b, "b", bad, vec![]).is_err());
    assert_eq!(dimmer(&mut stage, 0), 0x40);
    let Answer::Look(look) = stage.ask(&Ask::Look, 0).unwrap() else {
        panic!()
    };
    assert_eq!(look.plugins, [("b".to_string(), 1)]);

    // Another desk takes over, and then the unit is taken out of the patch.
    act(&mut stage, Do::Edit(Box::new(edit())), 0).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0x40);
    let mut other = edit();
    other.lists = main(CueList::new(), &[]);
    let patch = other.patch.as_mut().unwrap();
    patch.units.get_mut(&1).unwrap().fixture = "three".into();
    act(&mut stage, Do::Edit(Box::new(other)), 0).unwrap();
    act(&mut stage, Do::Edit(Box::new(edit())), 0).unwrap();
    act(&mut stage, Do::Goto("a".into()), 0).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 255);
    stage.set(b, "b", dim(0), vec![]).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 0);
    stage.leave(b).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 255);
}

#[test]
fn streaming_plugin_updates_keep_pins_across_cues_and_overlapping_sources() {
    let mut stage = Stage::new().unwrap();
    act(&mut stage, Do::Edit(Box::new(edit())), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    let dim = |v| vec![("one".to_string(), "dimmer".to_string(), v)];
    let key = || vec![("one".to_string(), "dimmer".to_string())];
    stage.set(1, "a", dim(0x1000), vec![]).unwrap();
    stage.set(2, "b", dim(0x2000), vec![]).unwrap();
    for t in 1..=4 {
        // Repeated value changes do not replace the pinned key set. A cue
        // must never take a held key, even when changing plugin priority.
        stage.set(1, "a", dim(t * 0x1000), vec![]).unwrap();
        act(
            &mut stage,
            Do::Goto(if t % 2 == 0 { "a" } else { "b" }.into()),
            i64::from(t) * S,
        )
        .unwrap();
        assert_eq!(dimmer(&mut stage, i64::from(t) * S), (t * 0x10) as u8);
    }
    let later = 5 * S;
    stage.set(1, "a", vec![], key()).unwrap();
    assert_eq!(dimmer(&mut stage, later), 0x20);
    stage.leave(2).unwrap();
    assert_eq!(dimmer(&mut stage, later), 255);
}

#[test]
fn resolved_plugin_rows_reject_locked_and_invalid_effect_before_any_release() {
    use lumora_engine::effects::Form;
    use lumora_engine::profile::{Attribute, Transition};

    let mut stage = Stage::new().unwrap();
    let mut patch = edit();
    patch.lists.clear();
    let profile = |locked| {
        let attr = |name: &str, coarse, transition| Attribute {
            name: name.into(),
            coarse,
            fine: None,
            default: 0,
            transition,
        };
        Profile::new(
            "Test",
            "RGB",
            "test",
            4,
            &[
                attr("dimmer", 1, Transition::Fade),
                attr("shutter", 2, Transition::Snap),
                attr(
                    "control",
                    3,
                    if locked {
                        Transition::Locked
                    } else {
                        Transition::Fade
                    },
                ),
                // A real profile attribute can have an effect-like name.
                attr("shutter.form", 4, Transition::Fade),
            ],
        )
        .unwrap()
    };
    patch.patch.as_mut().unwrap().types = Types::from([("ltx".into(), profile(true))]);
    act(&mut stage, Do::Edit(Box::new(patch.clone())), 0).unwrap();
    let row = |a: &str, v| ("one".into(), a.into(), v);
    let release = || vec![("one".into(), "dimmer".into())];
    stage
        .set(1, "pixel", vec![row("dimmer", 0x4400)], vec![])
        .unwrap();
    for invalid in [
        row("control", 1),
        row("shutter.form", Form::Sine.code()),
        row("shutter.speed.form", Form::Sine.code()),
        row("not-patched", 1),
    ] {
        assert!(stage
            .set(1, "pixel", vec![row("dimmer", 0x9900), invalid], release())
            .is_err());
        stage.tick(0).unwrap();
        assert_eq!(stage.frames()[0][0], 0x44);
    }
    // A validated actual profile attribute with an effect-like name is still
    // writable if its form is allowed; direct and virtual forms remain distinct.
    stage
        .set(
            1,
            "pixel",
            vec![
                row("shutter.form", Form::Steps.code()),
                row("dimmer.form", Form::Sine.code()),
                row("dimmer", 0x5500),
            ],
            vec![],
        )
        .unwrap();
    stage.tick(0).unwrap();
    assert_eq!(stage.frames()[0][0], 0x55);
    stage.leave(1).unwrap();
    stage.tick(0).unwrap();
    assert_eq!(stage.frames()[0][0], 0);
    // Resolving a new patch must not retain old locked metadata or place IDs.
    patch.patch.as_mut().unwrap().types = Types::from([("ltx".into(), profile(false))]);
    act(&mut stage, Do::Edit(Box::new(patch)), 0).unwrap();
    stage
        .set(2, "pixel", vec![row("control", 0x6600)], vec![])
        .unwrap();
    stage.tick(0).unwrap();
    assert_eq!(stage.frames()[0][2], 0x66);
}

/// After a crash another stage goes on from what was kept, and nobody can see a
/// difference: fades, effects, follow, pause, priorities and values.
#[test]
fn a_stage_goes_on_from_what_was_kept() {
    let show = || {
        let mut main = CueList::new();
        let value = |name, v| ("one", name, Some(v));
        main.add_cue("a", "1", &[value("dimmer", 60_000), value("pan", 10_000)])
            .unwrap();
        main.add_cue(
            "b",
            "2",
            &[
                value("dimmer", 20_000),
                value("pan", 50_000),
                value("cyan.amount", 65_535),
                value("cyan.to", 65_535),
                value("cyan.speed", 6_000),
            ],
        )
        .unwrap();
        main.add_cue("c", "3", &[value("dimmer", 5_000)]).unwrap();
        main.set_follow("b", Some(4 * S)).unwrap();
        let units = vec!["none".to_string(), "one".to_string()];
        let shift = Shift {
            from: Direction::Start,
            units,
            us: S,
        };
        main.set_shift("b", "position", Some(shift)).unwrap();
        let mut other = CueList::new();
        other
            .add_cue("x", "1", &[value("dimmer", 40_000), value("zoom", 9_000)])
            .unwrap();
        let mut show = edit();
        show.fade = Some(FadeSettings {
            delay_us: 0,
            up_us: 3 * S,
            down_us: 3 * S,
            curve: Curve::EaseInOut,
        });
        show.lists = vec![
            ListEdit {
                cues: main,
                ..self::main(CueList::new(), &[]).remove(0)
            },
            ListEdit {
                number: 2,
                cues: other,
                priority: 6,
                release_us: Some(5 * S),
                ..ListEdit::default()
            },
        ];
        show
    };
    let commands = [
        (0, Do::Go),
        (S, Do::List(2, Play::Go)),
        (2 * S, Do::Go),
        (3 * S, Do::List(2, Play::Level(30_000))),
        (3 * S, Do::Tempo(9_000)),
        (4 * S, Do::Pause),
        (5 * S, Do::Pause),
        (5 * S, Do::Master(50_000)),
        (
            6 * S,
            Do::Edit(Box::new(Edit {
                values: vec![("one".into(), "tilt".into(), 7_000)],
                ..Edit::default()
            })),
        ),
        (7 * S, Do::List(2, Play::Release)),
    ];
    // Without a crash, and with one after each command.
    let run = |crash: Option<usize>| {
        let mut stage = Stage::new().unwrap();
        act(&mut stage, Do::Edit(Box::new(show())), 0).unwrap();
        let mut commands = commands.iter().enumerate().peekable();
        let mut frames = Vec::new();
        for n in 0..500 {
            let t = n * S / 40;
            let mut now = None;
            while let Some((i, (_, what))) = commands.next_if(|(_, (at, _))| *at <= t) {
                act(&mut stage, what.clone(), t).unwrap();
                now = Some(i);
            }
            stage.tick(t).unwrap();
            frames.push(stage.frames()[0]);
            if now.is_some() && now == crash {
                let show = encode(&stage.loaded().edit()).unwrap();
                let live = encode(&stage.keep()).unwrap();
                stage = Stage::new().unwrap();
                let show = Do::Edit(Box::new(decode(&show).unwrap()));
                stage.act(show, 0).unwrap();
                stage.resume(decode(&live).unwrap()).unwrap();
            }
        }
        frames
    };
    let expected = run(None);
    assert_ne!(expected[80], expected[499]);
    for crash in [1, 2, 4, 5, 7, 8, 9] {
        let found = run(Some(crash));
        let wrong = (0..500).find(|&i| found[i] != expected[i]);
        assert_eq!(wrong, None, "after command {crash}");
    }
}

/// The coarse channels of pan and the dimmer.
fn pan_and_dimmer(stage: &mut Stage, t: i64) -> (u8, u8) {
    stage.tick(t).unwrap();
    (stage.frames()[0][0], stage.frames()[0][52])
}

/// Lit at the left, dark twice, and then lit at the right.
fn in_black() -> CueList {
    let mut cues = CueList::new();
    let (pan, dim) = ("pan", "dimmer");
    for (id, number, changes) in [
        ("a", "1", vec![(pan, 0), (dim, 65_535)]),
        ("b", "2", vec![(dim, 0)]),
        ("c", "3", vec![(pan, 20_000), ("zoom", 1)]),
        ("d", "4", vec![(pan, 65_535), (dim, 65_535)]),
        ("e", "5", vec![(pan, 0)]),
    ] {
        let changes = changes.into_iter().map(|(a, v)| ("one", a, Some(v)));
        cues.add_cue(id, number, &changes.collect::<Vec<_>>())
            .unwrap();
    }
    cues.set_mib("d", true).unwrap();
    cues
}

fn seconds(s: i64) -> FadeSettings {
    FadeSettings {
        delay_us: 0,
        up_us: s * S,
        down_us: s * S,
        curve: Curve::Linear,
    }
}

fn with(lists: Vec<ListEdit>) -> Stage {
    let mut stage = Stage::new().unwrap();
    let show = Edit {
        lists,
        fade: Some(seconds(1)),
        ..edit()
    };
    act(&mut stage, Do::Edit(Box::new(show)), 0).unwrap();
    stage
}

#[test]
fn dark_units_get_ready_for_the_cue_that_lights_them() {
    let mut stage = with(main(in_black(), &[]));
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(pan_and_dimmer(&mut stage, 2 * S), (0, 255));
    act(&mut stage, Do::Go, 2 * S).unwrap();
    // It stays while there is any light.
    let (pan, dimmer) = pan_and_dimmer(&mut stage, 2 * S + 900_000);
    assert!(pan == 0 && dimmer > 0);
    assert_eq!(pan_and_dimmer(&mut stage, 3 * S), (0, 0));
    let (pan, dimmer) = pan_and_dimmer(&mut stage, 4 * S);
    assert!((100..156).contains(&pan) && dimmer == 0, "{pan} {dimmer}");
    assert_eq!(pan_and_dimmer(&mut stage, 5 * S), (255, 0));
    // The cue in between has another place for it, but it is dark there too.
    act(&mut stage, Do::Go, 5 * S).unwrap();
    for n in 0..10 {
        assert_eq!(pan_and_dimmer(&mut stage, 5 * S + n * S / 4), (255, 0));
    }
    // An edit does not move it back.
    let mut change = in_black();
    change.set_name("e", Some("x")).unwrap();
    let change = Edit {
        lists: main(change, &[]),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(change)), 8 * S).unwrap();
    assert_eq!(pan_and_dimmer(&mut stage, 8 * S), (255, 0));
    act(&mut stage, Do::Go, 8 * S).unwrap();
    assert_eq!(pan_and_dimmer(&mut stage, 8 * S + 500_000).0, 255);
    assert_eq!(pan_and_dimmer(&mut stage, 9 * S), (255, 255));
    // Lit, it moves with the cue.
    act(&mut stage, Do::Go, 9 * S).unwrap();
    assert_eq!(pan_and_dimmer(&mut stage, 9 * S + 500_000), (127, 255));

    // Without the wish it stays, and it goes back when the wish is gone.
    act(&mut stage, Do::Goto("b".into()), 20 * S).unwrap();
    pan_and_dimmer(&mut stage, 21 * S);
    assert_eq!(pan_and_dimmer(&mut stage, 25 * S), (255, 0));
    let mut change = in_black();
    change.set_mib("d", false).unwrap();
    let change = Edit {
        lists: main(change, &[]),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(change)), 25 * S).unwrap();
    assert_eq!(pan_and_dimmer(&mut stage, 26 * S), (0, 0));
    assert_eq!(pan_and_dimmer(&mut stage, 30 * S), (0, 0));
}

#[test]
fn units_wait_while_something_else_lights_them() {
    // The programmer lights it.
    let mut stage = with(main(in_black(), &[]));
    let dimmer = ("one".to_string(), "dimmer".to_string());
    let light = Edit {
        values: vec![(dimmer.0.clone(), dimmer.1.clone(), 65_535)],
        ..Edit::default()
    };
    act(&mut stage, Do::Freeze(Some(true)), 0).unwrap();
    act(&mut stage, Do::Edit(Box::new(light)), 0).unwrap();
    act(&mut stage, Do::Goto("b".into()), 0).unwrap();
    assert_eq!(pan_and_dimmer(&mut stage, 5 * S), (0, 255));
    let clear = Edit {
        values_gone: vec![dimmer],
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(clear)), 5 * S).unwrap();
    pan_and_dimmer(&mut stage, 5 * S);
    assert_eq!(pan_and_dimmer(&mut stage, 7 * S), (255, 0));

    // Another list holds it, even if that is dark too.
    let mut other = CueList::new();
    other
        .add_cue("x", "1", &[("one", "zoom", Some(9_000))])
        .unwrap();
    let mut lists = main(in_black(), &[]);
    lists.push(ListEdit {
        number: 2,
        cues: other,
        priority: 5,
        ..ListEdit::default()
    });
    let mut stage = with(lists);
    act(&mut stage, Do::List(2, Play::Go), 0).unwrap();
    act(&mut stage, Do::Goto("b".into()), 0).unwrap();
    pan_and_dimmer(&mut stage, S);
    assert_eq!(pan_and_dimmer(&mut stage, 5 * S), (0, 0));
    act(&mut stage, Do::List(2, Play::Release), 5 * S).unwrap();
    pan_and_dimmer(&mut stage, 5 * S);
    assert_eq!(pan_and_dimmer(&mut stage, 7 * S), (255, 0));
}

/// It goes on with that after a crash too, and does not start over.
#[test]
fn getting_ready_goes_on_after_a_crash() {
    let run = |crash: i64| {
        let mut stage = with(main(in_black(), &[]));
        act(&mut stage, Do::Goto("a".into()), 0).unwrap();
        let mut out = Vec::new();
        for n in 0..200 {
            let t = n * S / 20;
            if [40, 120, 160].contains(&n) {
                act(&mut stage, Do::Go, t).unwrap();
            }
            stage.tick(t).unwrap();
            out.push(stage.frames()[0]);
            if n == crash {
                let show = Do::Edit(Box::new(stage.loaded().edit()));
                let live = encode(&stage.keep()).unwrap();
                stage = Stage::new().unwrap();
                stage.act(show, 0).unwrap();
                stage.resume(decode(&live).unwrap()).unwrap();
            }
        }
        out
    };
    let expected = run(-1);
    for crash in [45, 60, 75, 110, 125, 165] {
        assert!(run(crash) == expected, "{crash}");
    }
}

#[test]
fn masters_hold_on_over_a_crash_and_until_an_old_show_is_out() {
    let mut cues = CueList::new();
    let value = [("one", "dimmer", Some(65_535))];
    cues.add_cue("a", "1", &value).unwrap();
    let master = |under: Option<&str>| Master {
        parts: Some(["dimmer".to_string()].into()),
        under: under.map(str::to_string),
        ..Master::default()
    };
    let show = |name: &str, fresh: bool, all: &[(&str, Option<&str>)]| {
        let all = all.iter().map(|(id, u)| (id.to_string(), master(*u)));
        let edit = Edit {
            show: Some(name.into()),
            fresh,
            fade: Some(FadeSettings {
                delay_us: 0,
                up_us: 0,
                down_us: 0,
                curve: Curve::Linear,
            }),
            lists: vec![ListEdit {
                release_us: Some(10 * S),
                ..main(cues.clone(), &[]).remove(0)
            }],
            masters: Some(Masters {
                all: all.collect(),
                ..Masters::default()
            }),
            ..edit()
        };
        Do::Edit(Box::new(edit))
    };
    let mut stage = Stage::new().unwrap();
    // Two that are under each other, as a broken file could have them.
    let all = [
        ("top", None),
        ("low", Some("top")),
        ("x", Some("y")),
        ("y", Some("x")),
    ];
    act(&mut stage, show("a", false, &all), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::Submaster("top".into(), 32_768), 0).unwrap();
    // Both are over it, and the lower one has the level of the upper one too.
    assert_eq!(dimmer(&mut stage, 0), 64);
    assert!(act(&mut stage, Do::Submaster("gone".into(), 0), 0).is_err());
    let kept = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut stage = Stage::new().unwrap();
    stage.act(Do::Edit(decode(&kept).unwrap()), 0).unwrap();
    stage.resume(decode(&live).unwrap()).unwrap();
    assert_eq!(dimmer(&mut stage, S), 64);
    // Another show has a master with the same id. It is up, and nothing flashes.
    act(&mut stage, show("b", true, &[("top", None)]), S).unwrap();
    let Answer::Look(look) = stage.ask(&Ask::Look, S).unwrap() else {
        panic!()
    };
    assert!(look.masters.is_empty());
    assert_eq!(dimmer(&mut stage, S), 64);
    assert_eq!(dimmer(&mut stage, 6 * S), 31);
    assert_eq!(dimmer(&mut stage, 11 * S), 0);
    act(&mut stage, Do::Go, 12 * S).unwrap();
    assert_eq!(dimmer(&mut stage, 12 * S), 255);
}

#[test]
fn another_show_begins_while_the_light_fades_out() {
    let seconds = |s: i64| FadeSettings {
        delay_us: 0,
        up_us: s * S,
        down_us: s * S,
        curve: Curve::Linear,
    };
    let dim = |level: u16| {
        let mut cues = CueList::new();
        let value = [("one", "dimmer", Some(i64::from(level)))];
        cues.add_cue("a", "1", &value).unwrap();
        cues
    };
    let show = |name: &str, level: u16, fresh: bool| Edit {
        show: Some(name.into()),
        fresh,
        fade: Some(seconds(0)),
        lists: vec![ListEdit {
            release_us: Some(10 * S),
            ..main(dim(level), &[]).remove(0)
        }],
        ..edit()
    };
    let open = |stage: &mut Stage, e: Edit, t| act(stage, Do::Edit(Box::new(e)), t).unwrap();
    let mut stage = Stage::new().unwrap();
    open(&mut stage, show("a", 65_535, false), 0);
    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::List(MAIN, Play::Level(32_768)), 0).unwrap();
    assert_eq!(dimmer(&mut stage, 0), 128);
    // Another cue with the same id, a list with the same number, and a pause.
    act(&mut stage, Do::Pause, S).unwrap();
    open(&mut stage, show("b", 13_107, true), S);
    assert_eq!(stage.show(), Some("b"));
    let Answer::Look(look) = stage.ask(&Ask::Look, S).unwrap() else {
        panic!()
    };
    assert_eq!((look.current, look.paused), (None, false));
    assert_eq!((look.lists.len(), look.lists[0].level), (1, 65_535));
    // The old light goes out from where it was, without a jump.
    assert_eq!(dimmer(&mut stage, S), 128);
    assert_eq!(dimmer(&mut stage, 6 * S), 64);
    // Also over a crash, and the name comes along.
    let kept = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut stage = Stage::new().unwrap();
    stage.act(Do::Edit(decode(&kept).unwrap()), 0).unwrap();
    stage.resume(decode(&live).unwrap()).unwrap();
    assert_eq!(stage.show(), Some("b"));
    assert_eq!(dimmer(&mut stage, 6 * S), 64);
    assert_eq!(dimmer(&mut stage, 11 * S), 0);
    act(&mut stage, Do::Go, 12 * S).unwrap();
    assert_eq!(dimmer(&mut stage, 12 * S), 51);

    // Go in the new show before the old one is out: it is there afterwards.
    open(&mut stage, show("c", 26_214, true), 13 * S);
    act(&mut stage, Do::Go, 14 * S).unwrap();
    assert_eq!(dimmer(&mut stage, 14 * S), 102);
    assert_eq!(dimmer(&mut stage, 30 * S), 102);

    // A whole edit alone is the same show, and the light stays.
    open(&mut stage, show("c", 26_214, false), 31 * S);
    assert_eq!(dimmer(&mut stage, 40 * S), 102);
    // One that cannot be used changes nothing.
    let mut bad = show("d", 0, true);
    bad.patch.as_mut().unwrap().types.clear();
    assert!(act(&mut stage, Do::Edit(Box::new(bad)), 41 * S).is_err());
    assert_eq!(stage.show(), Some("c"));
    assert_eq!(dimmer(&mut stage, 60 * S), 102);
}

#[test]
fn a_shift_starts_units_one_after_another() {
    let mut show = edit();
    let units = &mut show.patch.as_mut().unwrap().units;
    let one = units[&1].clone();
    for n in 2..=5 {
        let unit = Unit {
            fixture: format!("u{n}"),
            address: 1 + 54 * (n - 1),
            ..one.clone()
        };
        units.insert(n, unit);
    }
    let ids: Vec<String> = units.values().map(|u| u.fixture.clone()).collect();
    let mut cues = CueList::new();
    let all = ids.iter().flat_map(|id| {
        let id = id.as_str();
        [(id, "dimmer", Some(65_535)), (id, "pan", Some(65_535))]
    });
    cues.add_cue("a", "1", &all.collect::<Vec<_>>()).unwrap();
    let shift = |from, us| Shift {
        from,
        units: ids.clone(),
        us,
    };
    // The dimmers have their own.
    let whole = Some(shift(Direction::Middle, 4 * S));
    cues.set_shift("a", "all", whole).unwrap();
    let dimmers = Some(shift(Direction::Reverse, 8 * S));
    cues.set_shift("a", "dimmer", dimmers).unwrap();
    cues.set_timing("a", Some(seconds(0))).unwrap();
    show.lists = main(cues, &[]);
    let mut stage = Stage::new().unwrap();
    act(&mut stage, Do::Edit(Box::new(show)), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    let mut started = |t: i64, channel: usize| -> Vec<bool> {
        stage.tick(t).unwrap();
        let frame = stage.frames()[0];
        (0..5).map(|i| frame[i * 54 + channel] == 255).collect()
    };
    let (yes, no) = (true, false);
    assert_eq!(started(0, 0), [no, no, yes, no, no]);
    assert_eq!(started(0, 52), [no, no, no, no, yes]);
    assert_eq!(started(2 * S - 1, 0), [no, no, yes, no, no]);
    assert_eq!(started(2 * S, 0), [no, yes, yes, yes, no]);
    assert_eq!(started(2 * S, 52), [no, no, no, yes, yes]);
    assert_eq!(started(4 * S, 0), [yes; 5]);
    assert_eq!(started(8 * S - 1, 52), [no, yes, yes, yes, yes]);
    assert_eq!(started(8 * S, 52), [yes; 5]);
}

#[test]
fn a_big_rig_plays_like_a_small_one() {
    // So many units that several cores share the work.
    const UNITS: u64 = 450;
    let rig = |ids: Vec<u64>| {
        let mut stage = Stage::new().unwrap();
        let unit = |(at, &id): (usize, &u64)| {
            let unit = Unit {
                fixture: format!("u{id:03}"),
                kind: "ltx".into(),
                universe: at as u64 / 4 + 1,
                address: at as u64 % 4 * 100 + 1,
                more: Vec::new(),
            };
            (id + 1, unit)
        };
        let units: Units = ids.iter().enumerate().map(unit).collect();
        let mut cues = CueList::new();
        for (cue, level) in [("1", 60_000), ("2", 0), ("3", 30_000)] {
            let mut changes = Vec::new();
            for id in &ids {
                let level = level + *id as i64 * 7;
                for name in ["dimmer", "pan", "tilt", "zoom", "cyan", "yellow"] {
                    changes.push((format!("u{id:03}"), name.to_string(), Some(level)));
                }
                for (name, v) in [("amount", 9_000), ("speed", 3_000), ("phase", *id as i64)] {
                    changes.push((format!("u{id:03}"), format!("tilt.{name}"), Some(v)));
                }
            }
            let changes: Vec<_> = changes.iter().map(|(u, a, v)| (&**u, &**a, *v)).collect();
            cues.add_cue(cue, cue, &changes).unwrap();
            cues.set_timing(cue, Some(seconds(2))).unwrap();
        }
        let edit = Edit {
            whole: true,
            patch: Some(Patched {
                units,
                types: Types::from([("ltx".to_string(), Profile::loads(PROFILE).unwrap())]),
            }),
            lists: main(cues, &[]),
            ..Edit::default()
        };
        stage.act(Do::Edit(Box::new(edit)), 0).unwrap();
        stage
    };
    let mut big = rig((0..UNITS).collect());
    let few = [0, 111, 237, UNITS - 1];
    let mut small = rig(few.to_vec());
    let mut t = 0;
    for cue in ["1", "2", "3", "1"] {
        for stage in [&mut big, &mut small] {
            stage.act(Do::Goto(cue.into()), t).unwrap();
        }
        for _ in 0..25 {
            t += 90_000;
            big.tick(t).unwrap();
            small.tick(t).unwrap();
            for (at, id) in few.iter().enumerate() {
                let from = at * 100;
                let (universe, of_big) = (*id as usize / 4, *id as usize % 4 * 100);
                assert_eq!(
                    big.frames()[universe][of_big..of_big + 100],
                    small.frames()[0][from..from + 100],
                    "unit {id} at {t}"
                );
            }
        }
    }
}

/// Orders go by the number that never changes, whatever people see.
#[test]
fn lists_come_in_the_order_that_people_see() {
    let mut lists = main(in_black(), &[]);
    lists[0].shown = Some(7);
    lists.push(ListEdit {
        number: 2,
        cues: in_black(),
        priority: 5,
        ..ListEdit::default()
    });
    let mut stage = with(lists);
    let seen = |stage: &mut Stage| {
        let Answer::Lists(lists) = stage.ask(&Ask::Lists, 0).unwrap() else {
            panic!("no lists");
        };
        lists
            .iter()
            .map(|l| (l.number, l.shown))
            .collect::<Vec<_>>()
    };
    assert_eq!(seen(&mut stage), [(2, None), (1, Some(7))]);
    // The same after a crash.
    let edit = stage.loaded().edit();
    let mut other = Stage::new().unwrap();
    act(&mut other, Do::Edit(Box::new(edit)), 0).unwrap();
    assert_eq!(seen(&mut other), [(2, None), (1, Some(7))]);
    act(&mut other, Do::List(1, Play::Go), 0).unwrap();
}

#[test]
fn it_tells_where_a_value_comes_from() {
    let mut stage = Stage::new().unwrap();
    let mut first = edit();
    let mut over = CueList::new();
    over.add_cue("x", "1", &[("one", "dimmer", Some(20000))])
        .unwrap();
    over.add_cue("y", "2", &[("one", "cyan", Some(65535))])
        .unwrap();
    first.lists.push(ListEdit {
        number: 7,
        cues: over,
        priority: 5,
        ..ListEdit::default()
    });
    act(&mut stage, Do::Edit(Box::new(first)), 0).unwrap();
    let why = |stage: &Stage, attribute: &str, t: i64| {
        let answer = stage.ask(&Ask::Why("one".into()), t).unwrap();
        let answer: Answer = decode(&encode(&answer).unwrap()).unwrap();
        let Answer::Why(all) = answer else { panic!() };
        all.into_iter().find(|w| w.attribute == attribute).unwrap()
    };
    let list = |number, cue: Option<&str>, released, level| Origin::List {
        number,
        cue: cue.map(str::to_string),
        released,
        level,
    };
    let rest = why(&stage, "dimmer", 0);
    assert_eq!((rest.sources.len(), rest.output), (0, rest.default));
    assert!(stage.ask(&Ask::Why("two".into()), 0).is_err());

    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::List(7, Play::Go), S).unwrap();
    act(&mut stage, Do::List(7, Play::Go), S).unwrap();
    act(&mut stage, Do::List(7, Play::Level(32768)), S).unwrap();
    stage
        .set(
            1,
            "breathe",
            vec![("one".into(), "dimmer".into(), 40000)],
            vec![],
        )
        .unwrap();
    let hand = Edit {
        values: vec![("one".into(), "dimmer".into(), 50000)],
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(hand)), S).unwrap();
    act(&mut stage, Do::Master(32768), S).unwrap();
    stage.tick(S).unwrap();
    let dimmer = why(&stage, "dimmer", S);
    let from: Vec<_> = dimmer.sources.iter().map(|s| (&s.from, s.value)).collect();
    // The dimmer is still that of the first cue in list 7.
    assert_eq!(
        from,
        [
            (&list(1, Some("a"), false, 65535), 65535),
            (&list(7, Some("x"), false, 32768), 20000),
            (&Origin::Plugin("breathe".into()), 40000),
            (&Origin::Hand, 50000),
        ]
    );
    assert_eq!((dimmer.plain, dimmer.output), (50000, 25000));
    // What it says was sent is what was sent.
    assert_eq!(dimmer.channels.len(), 2);
    for &(universe, address, value) in &dimmer.channels {
        assert_eq!(universe, 1);
        assert_eq!(stage.frames()[0][usize::from(address) - 1], value);
    }
    let both = dimmer.channels.iter().map(|c| u16::from(c.2));
    assert_eq!(both.fold(0, |all, v| all << 8 | v), 25000);
    let cyan = why(&stage, "cyan", S);
    assert_eq!(cyan.sources[0].from, list(7, Some("y"), false, 65535));

    // One that lets go is there until it is done.
    let slow = Edit {
        fade: Some(FadeSettings {
            delay_us: 0,
            up_us: 2 * S,
            down_us: 2 * S,
            curve: Curve::Linear,
        }),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(slow)), S).unwrap();
    act(&mut stage, Do::List(7, Play::Release), S).unwrap();
    let cyan = why(&stage, "cyan", 2 * S);
    assert_eq!(cyan.sources[0].from, list(7, None, true, 65535));
    assert!((30000..36000).contains(&cyan.sources[0].cover), "{cyan:?}");
    assert!(why(&stage, "cyan", 4 * S).sources.is_empty());
    assert_eq!(why(&stage, "dimmer", 4 * S).sources.len(), 3);
}

#[test]
fn what_cues_have_taken_is_told_and_kept() {
    let list = || {
        let mut cues = CueList::new();
        cues.add_cue("a", "1", &[("one", "dimmer", Some(10_000))])
            .unwrap();
        cues.add_cue("b", "2", &[("one", "dimmer", Some(20_000))])
            .unwrap();
        main(cues, &[])
    };
    let mut stage = with(list());
    let light = |whole| Edit {
        whole,
        lists: if whole { list() } else { Vec::new() },
        values: vec![("one".into(), "dimmer".into(), 65_535)],
        ..Edit::default()
    };
    let passed = |stage: &mut Stage| match stage.ask(&Ask::Look, S) {
        Ok(Answer::Look(look)) => look.passed.len(),
        other => panic!("{other:?}"),
    };
    let last = |stage: &mut Stage| match stage.ask(&Ask::Why("one".into()), S) {
        Ok(Answer::Why(all)) => {
            let dimmer = all.into_iter().find(|w| w.attribute == "dimmer").unwrap();
            let hand = dimmer.sources.iter().position(|s| s.from == Origin::Hand);
            (hand, dimmer.sources.len(), dimmer.plain)
        }
        other => panic!("{other:?}"),
    };
    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::Edit(Box::new(light(false))), 0).unwrap();
    assert_eq!(
        (passed(&mut stage), last(&mut stage)),
        (0, (Some(1), 2, 65_535))
    );
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(
        (passed(&mut stage), last(&mut stage)),
        (1, (Some(0), 2, 20_000))
    );
    // Another desk that sends all anew takes nothing back, and a crash does not.
    act(&mut stage, Do::Edit(Box::new(light(true))), S).unwrap();
    assert_eq!((passed(&mut stage), last(&mut stage).2), (1, 20_000));
    let mut next = with(list());
    next.resume(stage.keep()).unwrap();
    assert_eq!((passed(&mut next), last(&mut next).2), (1, 20_000));
    act(&mut stage, Do::Freeze(None), S).unwrap();
    assert_eq!((passed(&mut stage), last(&mut stage).2), (1, 20_000));
    act(&mut stage, Do::Freeze(None), S).unwrap();
    // Nor does it when a plugin sets it and lets go.
    let key = ("one".to_string(), "dimmer".to_string());
    let value = vec![(key.0.clone(), key.1.clone(), 30_000)];
    stage.set(1, "p", value, Vec::new()).unwrap();
    assert_eq!((passed(&mut stage), last(&mut stage).2), (1, 30_000));
    stage.set(1, "p", Vec::new(), vec![key]).unwrap();
    assert_eq!((passed(&mut stage), last(&mut stage).2), (1, 20_000));
    // The same value, set again.
    act(&mut stage, Do::Edit(Box::new(light(false))), S).unwrap();
    assert_eq!((passed(&mut stage), last(&mut stage).2), (0, 65_535));
}

/// A main list where `a` fades the dimmer up and `b` takes it out again, both
/// with the default fade of the show, after `change`.
fn hanging(fade_s: i64, hang_us: i64, change: impl FnOnce(&mut CueList)) -> Stage {
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(65_535))])
        .unwrap();
    cues.add_cue("b", "2", &[("one", "dimmer", Some(0))])
        .unwrap();
    cues.set_timing("a", Some(seconds(fade_s))).unwrap();
    cues.set_hang("a", Some(hang_us)).unwrap();
    change(&mut cues);
    with(main(cues, &[]))
}

fn look(stage: &mut Stage, t: i64) -> (Option<String>, Option<i64>) {
    stage.tick(t).unwrap();
    let Answer::Look(look) = stage.ask(&Ask::Look, t).unwrap() else {
        panic!()
    };
    (look.current, look.follow_left_us)
}

/// The cue `a` was started at 0, and `b` must start exactly at `at`.
fn starts_b_at(stage: &mut Stage, at: i64) {
    let (current, left) = look(stage, at - 1);
    assert_eq!((current.as_deref(), left), (Some("a"), Some(1)));
    let (current, left) = look(stage, at);
    assert_eq!((current.as_deref(), left), (Some("b"), None));
}

#[test]
fn a_hang_starts_the_next_cue_after_the_fades() {
    let mut stage = hanging(5, 2 * S, |_| {});
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(look(&mut stage, 0).1, Some(7 * S));
    starts_b_at(&mut stage, 7 * S);
    // The next one begins at that time however late the tick comes.
    let mut late = hanging(5, 2 * S, |_| {});
    act(&mut late, Do::Go, 0).unwrap();
    assert_eq!(dimmer(&mut late, 7 * S + S / 2), 127);
}

#[test]
fn delays_own_times_and_shifts_count_into_a_hang() {
    let delayed = FadeSettings {
        delay_us: S,
        ..seconds(5)
    };
    let mut stage = hanging(5, 2 * S, |cues| {
        cues.set_timing("a", Some(delayed)).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    starts_b_at(&mut stage, 8 * S);

    // The dimmer has a time of its own, longer than that of the cue.
    let mut stage = hanging(5, 2 * S, |cues| {
        cues.set_own_time("a", "dimmer", Some(seconds(9))).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    starts_b_at(&mut stage, 11 * S);

    let mut stage = hanging(5, 2 * S, |cues| {
        let shift = Shift {
            from: Direction::Start,
            units: vec!["none".into(), "one".into()],
            us: 3 * S,
        };
        cues.set_shift("a", "all", Some(shift)).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    starts_b_at(&mut stage, 10 * S);
}

#[test]
fn a_negative_hang_is_early_but_never_before_the_cue() {
    let mut stage = hanging(5, -2 * S, |_| {});
    act(&mut stage, Do::Go, 0).unwrap();
    starts_b_at(&mut stage, 3 * S);

    let mut stage = hanging(5, -9 * S, |_| {});
    act(&mut stage, Do::Go, 10 * S).unwrap();
    // Not before it was started, and at once.
    stage.advance(10 * S).unwrap();
    let (current, left) = look(&mut stage, 10 * S);
    assert_eq!((current.as_deref(), left), (Some("b"), None));
    // `b` began its fade from where `a` was at its start, which was dark.
    assert_eq!(dimmer(&mut stage, 10 * S), 0);
}

#[test]
fn a_cue_that_starts_no_fade_is_complete_at_once() {
    let mut stage = hanging(5, 2 * S, |cues| {
        cues.add_cue("a2", "1.5", &[]).unwrap();
        cues.set_hang("a2", Some(3 * S)).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(look(&mut stage, 7 * S).0.as_deref(), Some("a2"));
    assert_eq!(look(&mut stage, 7 * S).1, Some(3 * S));
    assert_eq!(look(&mut stage, 10 * S - 1).0.as_deref(), Some("a2"));
    assert_eq!(look(&mut stage, 10 * S).0.as_deref(), Some("b"));

    // Also while what the cue before began is still fading.
    let mut stage = hanging(5, -5 * S, |cues| {
        cues.add_cue("a2", "1.5", &[]).unwrap();
        cues.set_hang("a2", Some(S)).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(look(&mut stage, 0), (Some("a2".into()), Some(S)));
    assert_eq!(look(&mut stage, S).0.as_deref(), Some("b"));
}

#[test]
fn nothing_hangs_after_back_and_pause_holds_a_hang() {
    let mut stage = hanging(5, 2 * S, |cues| {
        cues.set_hang("b", Some(0)).unwrap();
        cues.add_cue("c", "3", &[]).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::Go, S).unwrap();
    act(&mut stage, Do::Back, S).unwrap();
    assert_eq!(look(&mut stage, S), (Some("a".into()), None));
    assert_eq!(look(&mut stage, 100 * S), (Some("a".into()), None));
    // The next go starts it again.
    act(&mut stage, Do::Go, 100 * S).unwrap();
    assert_eq!(look(&mut stage, 100 * S).0.as_deref(), Some("b"));

    // Pause in the fade, and in the hang after it.
    let mut stage = hanging(5, 2 * S, |_| {});
    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::Pause, 3 * S).unwrap();
    assert_eq!(look(&mut stage, 50 * S), (Some("a".into()), Some(4 * S)));
    act(&mut stage, Do::Pause, 50 * S).unwrap();
    act(&mut stage, Do::Pause, 53 * S).unwrap();
    assert_eq!(look(&mut stage, 90 * S), (Some("a".into()), Some(S)));
    act(&mut stage, Do::Pause, 90 * S).unwrap();
    starts_b_at(&mut stage, 91 * S);
}

#[test]
fn a_rate_master_applies_to_a_hang() {
    let mut stage = hanging(5, 2 * S, |_| {});
    let rate = Master {
        does: Does::Rate,
        ..Master::default()
    };
    let masters = Edit {
        masters: Some(Masters {
            all: [("rate".to_string(), rate)].into(),
            ..Masters::default()
        }),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(masters)), 0).unwrap();
    // Twice as fast.
    act(&mut stage, Do::Submaster("rate".into(), 20_000), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    starts_b_at(&mut stage, 7 * S / 2);
}

#[test]
fn a_hang_counts_only_what_its_cue_began() {
    let mut other = CueList::new();
    other
        .add_cue("x", "1", &[("one", "pan", Some(65_535))])
        .unwrap();
    other.set_timing("x", Some(seconds(60))).unwrap();
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(65_535))])
        .unwrap();
    cues.add_cue("b", "2", &[("one", "dimmer", Some(0))])
        .unwrap();
    cues.set_timing("a", Some(seconds(5))).unwrap();
    cues.set_hang("a", Some(2 * S)).unwrap();
    let mut lists = main(cues, &[]);
    lists.push(ListEdit {
        number: 2,
        cues: other,
        priority: 5,
        ..ListEdit::default()
    });
    let mut stage = with(lists);
    // Another list fades before, and it and the programmer take over later.
    act(&mut stage, Do::List(2, Play::Go), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    let own = Edit {
        values: vec![("one".into(), "dimmer".into(), 100)],
        values_us: Some(30 * S),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(own)), S).unwrap();
    act(&mut stage, Do::List(2, Play::Release), 2 * S).unwrap();
    starts_b_at(&mut stage, 7 * S);
}

#[test]
fn a_hang_goes_on_after_a_crash() {
    let mut stage = hanging(5, 2 * S, |_| {});
    act(&mut stage, Do::Go, 0).unwrap();
    stage.tick(S).unwrap();
    let show = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let again = |live: &str| {
        let mut stage = Stage::new().unwrap();
        stage.act(Do::Edit(decode(&show).unwrap()), 0).unwrap();
        stage.resume(decode(live).unwrap()).unwrap();
        stage
    };
    starts_b_at(&mut again(&live), 7 * S);

    // A state without the time, as from an engine before, starts nothing.
    assert!(live.contains(",\"complete_us\":5000000"), "{live}");
    let mut old = again(&live.replace(",\"complete_us\":5000000", ""));
    assert_eq!(look(&mut old, 100 * S), (Some("a".into()), None));
    act(&mut old, Do::Go, 100 * S).unwrap();
}

#[test]
fn cues_that_hang_for_no_time_start_one_after_another_and_end() {
    let mut cues = CueList::new();
    for n in 1..=200 {
        let id = n.to_string();
        cues.add_cue(&id, &id, &[]).unwrap();
        cues.set_hang(&id, Some(-S)).unwrap();
    }
    let mut stage = with(main(cues, &[]));
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(look(&mut stage, 0), (Some("200".into()), None));
}

/// An edit can make the current cue due before the edit itself. The next one
/// starts then, and go still works.
#[test]
fn a_hang_made_shorter_while_it_runs_does_not_block_anything() {
    let mut stage = hanging(5, 20 * S, |_| {});
    act(&mut stage, Do::Go, 0).unwrap();
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(65_535))])
        .unwrap();
    cues.set_hang("a", Some(0)).unwrap();
    let change = Edit {
        lists: main(cues, &[]),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(change)), 10 * S).unwrap();
    assert_eq!(look(&mut stage, 11 * S), (Some("b".into()), None));
}

/// Like [`hanging`], in a list that mixes its dimmers, and where the dimmer
/// itself changes at once although the cues take 5 s.
fn hanging_mixed(change: impl FnOnce(&mut CueList)) -> Stage {
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(65_535))])
        .unwrap();
    cues.add_cue("b", "2", &[("one", "dimmer", Some(0))])
        .unwrap();
    for id in ["a", "b"] {
        cues.set_timing(id, Some(seconds(5))).unwrap();
        cues.set_own_time(id, "dimmer", Some(seconds(0))).unwrap();
    }
    change(&mut cues);
    with(vec![ListEdit {
        mix: Mix::Highest,
        ..main(cues, &[]).remove(0)
    }])
}

#[test]
fn a_hang_counts_the_fade_that_takes_over_from_the_programmer() {
    let mut stage = hanging_mixed(|cues| cues.set_hang("a", Some(2 * S)).unwrap());
    let own = Edit {
        values: vec![("one".into(), "dimmer".into(), 0)],
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(own)), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    // Only the way from the programmer to the cue takes time.
    assert_eq!(dimmer(&mut stage, 5 * S / 2), 127);
    starts_b_at(&mut stage, 7 * S);
}

#[test]
fn a_hang_counts_the_fade_that_smooths_a_jump_of_a_mixing_list() {
    let mut stage = hanging_mixed(|cues| {
        cues.add_cue("c", "3", &[]).unwrap();
        cues.set_hang("b", Some(2 * S)).unwrap();
    });
    act(&mut stage, Do::Go, 0).unwrap();
    act(&mut stage, Do::Go, 10 * S).unwrap();
    assert_eq!(dimmer(&mut stage, 25 * S / 2), 128);
    let (current, left) = look(&mut stage, 17 * S - 1);
    assert_eq!((current.as_deref(), left), (Some("b"), Some(1)));
    assert_eq!(look(&mut stage, 17 * S).0.as_deref(), Some("c"));
}

#[test]
fn a_follow_made_shorter_than_the_cue_has_been_up_does_not_block_anything() {
    let show = |follow| {
        let mut cues = CueList::new();
        cues.add_cue("a", "1", &[("one", "dimmer", Some(65_535))])
            .unwrap();
        cues.add_cue("b", "2", &[("one", "dimmer", Some(0))])
            .unwrap();
        cues.add_cue("c", "3", &[]).unwrap();
        cues.set_follow("a", Some(follow)).unwrap();
        main(cues, &[])
    };
    let mut stage = with(show(20 * S));
    act(&mut stage, Do::Go, 0).unwrap();
    let change = Edit {
        lists: show(S),
        ..Edit::default()
    };
    act(&mut stage, Do::Edit(Box::new(change)), 10 * S).unwrap();
    // The follow is long due. The go comes after it.
    act(&mut stage, Do::Go, 11 * S).unwrap();
    assert_eq!(look(&mut stage, 11 * S), (Some("c".into()), None));
    act(&mut stage, Do::Back, 12 * S).unwrap();
    assert_eq!(look(&mut stage, 12 * S).0.as_deref(), Some("b"));
}

#[test]
fn a_hang_counts_the_time_in_which_a_list_fades_in() {
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &[("one", "dimmer", Some(65_535))])
        .unwrap();
    cues.add_cue("b", "2", &[("one", "dimmer", Some(0))])
        .unwrap();
    cues.set_timing("a", Some(seconds(5))).unwrap();
    // The time in which the list fades in goes before this one too.
    cues.set_own_time("a", "dimmer", Some(seconds(9))).unwrap();
    cues.set_hang("a", Some(2 * S)).unwrap();
    let mut stage = with(vec![ListEdit {
        fade_us: Some(S),
        ..main(cues, &[]).remove(0)
    }]);
    act(&mut stage, Do::Go, 0).unwrap();
    starts_b_at(&mut stage, 3 * S);
}

fn speed(stage: &Stage, number: usize, t: i64) -> SpeedMaster {
    let Answer::Look(look) = stage.ask(&Ask::Look, t).unwrap() else {
        panic!()
    };
    look.speed_masters[number - 1]
}

fn follow(stage: &mut Stage, number: u16, source: TempoSource, t: i64) {
    let what = Do::SpeedMaster(number, Rhythm::Source(source));
    act(stage, what, t).unwrap();
}

fn midi(tempo: u16, beat: f64) -> Timing {
    Timing {
        source: TempoSource::Midi,
        tempo,
        beat,
        within: 4,
        ago_us: 0,
    }
}

/// How far a beat is from a place in the bar, in beats.
fn off(beat: f64, place: f64) -> f64 {
    let ahead = (beat - place).rem_euclid(4.0);
    ahead.min(4.0 - ahead)
}

#[test]
fn a_speed_master_keeps_to_a_source_whose_messages_are_late() {
    let mut stage = Stage::new().unwrap();
    follow(&mut stage, 1, TempoSource::Midi, 0);
    follow(&mut stage, 7, TempoSource::Midi, 0);
    // 120 BPM, and 0.3 beats into the bar at the start.
    let place = |t: i64| 0.3 + 2.0 * t as f64 / S as f64;
    // Every half second the source says where it is. It arrives this much later.
    let late = [0, 40_000, 300_000, 10_000, 120_000, 450_000];
    let mut messages = (0..40usize)
        .map(|n| (n as i64 * S / 2, late[n % late.len()]))
        .peekable();
    let mut before = [0.0; 2];
    for t in (0..20 * S).step_by(10_000) {
        while let Some((at, late)) = messages.next_if(|(at, late)| at + late <= t) {
            let timing = Timing {
                ago_us: late as u64,
                ..midi(12_000, place(at).rem_euclid(4.0))
            };
            act(&mut stage, Do::Sync(timing), t).unwrap();
        }
        for (before, number) in before.iter_mut().zip([1, 7]) {
            let master = speed(&stage, number, t);
            assert!(master.beat >= *before, "back at {t}");
            *before = master.beat;
            if t >= 3 * S {
                assert!(off(master.beat, place(t)) < 0.01, "off at {t}");
                assert_eq!((master.tempo, master.lost), (12_000, false));
            }
        }
    }
    // The others are by hand, as before.
    let other = speed(&stage, 2, 20 * S);
    assert_eq!((other.source, other.beat), (TempoSource::Hand, 40.0));
}

#[test]
fn a_source_that_says_often_where_it_is_is_reached_within_a_beat() {
    // Messages a second, and where the source is at the start: ahead, far
    // ahead and behind.
    for rate in [20, 48] {
        for start in [0.5, 1.9, 3.5] {
            let mut stage = Stage::new().unwrap();
            follow(&mut stage, 1, TempoSource::Midi, 0);
            // 120 BPM, so a beat is half a second.
            let place = |t: i64| start + 2.0 * t as f64 / S as f64;
            let mut sent = 0;
            let mut before = 0.0;
            for t in (0..3 * S).step_by(1_000) {
                if t >= sent * S / rate {
                    let timing = midi(12_000, place(t).rem_euclid(4.0));
                    act(&mut stage, Do::Sync(timing), t).unwrap();
                    sent += 1;
                }
                let beat = speed(&stage, 1, t).beat;
                assert!(beat >= before, "back at {t}, {rate}, {start}");
                before = beat;
                if t >= S / 2 {
                    let off = off(beat, place(t));
                    assert!(off < 0.01, "{off} off at {t}, {rate}, {start}");
                }
            }
        }
    }
}

#[test]
fn a_source_changes_tempo_and_place_and_nothing_goes_back() {
    let mut stage = Stage::new().unwrap();
    follow(&mut stage, 1, TempoSource::Midi, 0);
    // 120 BPM, after 4 s 60, after 8 s 240, and after 12 s two beats earlier.
    let tempo = |t: i64| match t / (4 * S) {
        0 => 12_000,
        1 => 6_000,
        _ => 24_000,
    };
    let place = |t: i64| {
        let s = t as f64 / S as f64;
        let played = match tempo(t) {
            12_000 => 2.0 * s,
            6_000 => 8.0 + (s - 4.0),
            _ => 12.0 + 4.0 * (s - 8.0),
        };
        played - if t >= 12 * S { 2.0 } else { 0.0 }
    };
    let mut before = 0.0;
    for t in (0..16 * S).step_by(10_000) {
        if t % (S / 4) == 0 {
            let timing = midi(tempo(t), place(t).rem_euclid(4.0));
            act(&mut stage, Do::Sync(timing), t).unwrap();
        }
        let master = speed(&stage, 1, t);
        assert!(master.beat >= before, "back at {t}");
        before = master.beat;
        // Just before each change.
        if (t + 10_000) % (4 * S) == 0 {
            assert!(off(master.beat, place(t)) < 0.01, "off at {t}");
            assert_eq!(master.tempo, tempo(t));
        }
    }
}

#[test]
fn a_silent_source_is_lost_and_its_speed_masters_go_on() {
    let mut stage = Stage::new().unwrap();
    follow(&mut stage, 3, TempoSource::Midi, 0);
    // Nothing has been heard of it yet.
    assert!(speed(&stage, 3, 0).lost);
    act(&mut stage, Do::Sync(midi(9_000, 0.0)), 0).unwrap();
    act(&mut stage, Do::Sync(midi(9_000, 1.5)), S).unwrap();
    let is = |stage: &Stage, t: i64| {
        let master = speed(stage, 3, t);
        (master.tempo, master.beat, master.lost)
    };
    assert!(!is(&stage, 3 * S - 1).2);
    assert_eq!(is(&stage, 3 * S), (9_000, 4.5, true));
    assert_eq!(is(&stage, 13 * S), (9_000, 19.5, true));
    // A speed master by hand is never lost.
    assert!(!speed(&stage, 1, 13 * S).lost);
    act(&mut stage, Do::Sync(midi(9_000, 3.5)), 13 * S).unwrap();
    assert_eq!(is(&stage, 13 * S), (9_000, 19.5, false));
}

#[test]
fn a_source_has_one_sender_until_it_is_silent() {
    let mut stage = Stage::new().unwrap();
    follow(&mut stage, 1, TempoSource::Midi, 0);
    let mut send = |sender, timing, t| {
        let done = stage.act_from(sender, Do::Sync(timing), t);
        (done.err(), speed(&stage, 1, t).tempo)
    };
    let taken = Some("another sender has midi".to_string());
    assert_eq!(send(Some(1), midi(9_000, 0.0), 0), (None, 9_000));
    assert_eq!(send(Some(2), midi(15_000, 0.0), S), (taken.clone(), 9_000));
    // Each source has its own sender.
    let link = Timing {
        source: TempoSource::Link,
        ..midi(10_000, 0.0)
    };
    assert_eq!(send(Some(2), link, S), (None, 9_000));
    assert_eq!(send(Some(1), midi(9_000, 1.5), S), (None, 9_000));
    // What was refused does not count as heard.
    assert_eq!(
        send(None, midi(15_000, 0.0), 3 * S - 1),
        (taken.clone(), 9_000)
    );
    assert_eq!(send(None, midi(15_000, 0.0), 3 * S), (None, 15_000));
    assert_eq!(send(Some(1), midi(9_000, 0.0), 3 * S), (taken, 15_000));
}

#[test]
fn what_cannot_be_followed_is_refused() {
    let mut stage = Stage::new().unwrap();
    follow(&mut stage, 1, TempoSource::Midi, 0);
    let good = midi(12_000, 0.0);
    let bad = [
        (
            Timing {
                source: TempoSource::Hand,
                ..good
            },
            "hand is not a source that can be sent",
        ),
        (midi(1_999, 0.0), "the tempo must be 20 to 300 BPM"),
        (midi(30_001, 0.0), "the tempo must be 20 to 300 BPM"),
        (midi(12_000, f64::NAN), "the place is not a number of beats"),
        (
            midi(12_000, f64::INFINITY),
            "the place is not a number of beats",
        ),
        (
            midi(12_000, f64::NEG_INFINITY),
            "the place is not a number of beats",
        ),
        (
            Timing { within: 3, ..good },
            "a place counts within 1 or 4 beats",
        ),
        (
            Timing {
                ago_us: 1_000_001,
                ..good
            },
            "the time is more than a second old",
        ),
    ];
    for (timing, why) in bad {
        // Not over the connection, which has no way to write some of these.
        let refused = stage.act(Do::Sync(timing), 0);
        assert_eq!(refused, Err(why.to_string()));
    }
    let master = speed(&stage, 1, S);
    assert_eq!(
        (master.tempo, master.beat, master.lost),
        (12_000, 2.0, true)
    );
    for tempo in [2_000, 30_000] {
        act(&mut stage, Do::Sync(midi(tempo, 0.0)), S).unwrap();
    }
    let old = Timing {
        ago_us: 1_000_000,
        ..good
    };
    act(&mut stage, Do::Sync(old), S).unwrap();

    let why = Err("speed master 1 follows midi, set it to hand first".to_string());
    for what in [
        Do::Tempo(9_000),
        Do::Tap,
        Do::SpeedMaster(1, Rhythm::Tempo(9_000)),
        Do::SpeedMaster(1, Rhythm::Tap),
    ] {
        assert_eq!(act(&mut stage, what, S), why);
    }
    assert_eq!(speed(&stage, 1, S).tempo, 12_000);
    // Also while it is lost.
    assert!(speed(&stage, 1, 5 * S).lost);
    assert_eq!(act(&mut stage, Do::Tap, 5 * S), why);
    // The first beat can be named, until the source says otherwise.
    act(&mut stage, Do::One, 5 * S).unwrap();
    assert_eq!(speed(&stage, 1, 5 * S).beat, 0.0);
    follow(&mut stage, 1, TempoSource::Hand, 5 * S);
    act(&mut stage, Do::Tempo(9_000), 5 * S).unwrap();
    assert_eq!(speed(&stage, 1, 5 * S).tempo, 9_000);
    assert!(act(
        &mut stage,
        Do::SpeedMaster(11, Rhythm::Source(TempoSource::Link)),
        5 * S
    )
    .is_err());
}

#[test]
fn a_cue_with_a_tempo_leaves_a_speed_master_that_follows() {
    let mut cues = CueList::new();
    for (id, number) in [("a", "1"), ("b", "2")] {
        cues.add_cue(id, number, &[("one", "dimmer", Some(65535))])
            .unwrap();
        cues.set_tempo(id, Some(9_000)).unwrap();
    }
    let mut stage = with(main(cues, &[]));
    follow(&mut stage, 1, TempoSource::Midi, 0);
    act(&mut stage, Do::Sync(midi(15_000, 0.0)), 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(stage.current_cue(MAIN), Some("a"));
    assert_eq!(dimmer(&mut stage, S), 255);
    assert_eq!(stage.tempo(), 15_000);

    // What it follows is kept, and who sent it is not.
    let show = stage.loaded().edit();
    let live = encode(&stage.keep()).unwrap();
    let mut stage = Stage::new().unwrap();
    act(&mut stage, Do::Edit(Box::new(show)), 0).unwrap();
    stage.resume(decode(&live).unwrap()).unwrap();
    let master = speed(&stage, 1, 0);
    assert_eq!(
        (master.source, master.tempo, master.lost),
        (TempoSource::Midi, 15_000, true)
    );
    assert!(act(&mut stage, Do::Tempo(9_000), 0).is_err());
    stage
        .act_from(Some(2), Do::Sync(midi(15_000, 0.0)), 0)
        .unwrap();

    follow(&mut stage, 1, TempoSource::Hand, 0);
    act(&mut stage, Do::Go, 0).unwrap();
    assert_eq!(stage.tempo(), 9_000);
}
