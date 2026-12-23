//! The engine without a desk: only messages. Nothing is sent.

use lumora_engine::cues::CueList;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{
    decode, encode, Answer, Ask, Do, Edit, ListEdit, Patched, Play, Request, MAIN,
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
