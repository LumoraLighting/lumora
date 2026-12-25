//! Library effects, through the messages of the engine. Nothing is sent.

use std::collections::BTreeMap;
use std::sync::Arc;

use lumora_engine::cues::CueList;
use lumora_engine::effects::Form;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::library::{
    Action, Cycle, Effect, Kind, Level, Library, MAX_ACTIONS, MAX_CYCLE_US,
};
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::server::allow;
use lumora_engine::stage::Stage;
use lumora_engine::wire::{
    decode, encode, Answer, Ask, Do, Edit, ListEdit, Patched, Request, Rhythm, Rights, MAIN,
};

const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;
const MS: i64 = 1_000;
const FULL: u16 = u16::MAX;

/// An action for the dimmer.
fn action(fade_ms: i64, dwell_ms: i64, level: Option<Level>) -> Action {
    Action {
        fade_us: fade_ms * MS,
        dwell_us: dwell_ms * MS,
        step_us: None,
        levels: level
            .map(|l| ("dimmer".to_string(), l))
            .into_iter()
            .collect(),
    }
}

fn effect(cycle: Cycle, actions: Vec<Action>) -> Effect {
    Effect {
        cycle,
        seed: 7,
        kind: Kind::Absolute(actions),
    }
}

/// 1 s up to 40000, stay 1 s, 2 s down to 10000.
fn two() -> Effect {
    let up = action(1000, 1000, Some(Level::Value(40000)));
    let down = action(2000, 0, Some(Level::Value(10000)));
    effect(Cycle::Time(4 * S), vec![up, down])
}

/// What a unit has of an effect besides `effect`, `form` and `amount`.
type More<'a> = &'a [(&'a str, &'a str, u16)];

/// Units "one" and "two", with `under` on their dimmers and `effects` on the
/// first or both, as one cue that is stored.
fn show(library: Library, under: u16, more: More) -> Edit {
    let unit = |id: &str, address| Unit {
        fixture: id.into(),
        kind: "ltx".into(),
        universe: 1,
        address,
        more: Vec::new(),
    };
    let mut values = Vec::new();
    for id in ["one", "two"] {
        values.push((id, "dimmer".to_string(), under));
        let form = Form::Library.code();
        for (name, value) in [
            ("effect", 1),
            ("form", form),
            ("amount", FULL),
            ("speed", 10000),
        ] {
            values.push((id, format!("dimmer.{name}"), value));
        }
    }
    for &(id, name, value) in more {
        let name = format!("dimmer.{name}");
        values.retain(|(u, a, _)| (*u, a) != (id, &name));
        values.push((id, name, value));
    }
    let values: Vec<_> = values
        .iter()
        .map(|(u, a, v)| (*u, a.as_str(), Some(i64::from(*v))))
        .collect();
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &values).unwrap();
    cues.add_cue("b", "2", &[("one", "dimmer.amount", Some(0))])
        .unwrap();
    Edit {
        whole: true,
        patch: Some(Patched {
            units: Units::from([(1, unit("one", 1)), (2, unit("two", 100))]),
            types: Types::from([("ltx".to_string(), Profile::loads(PROFILE).unwrap())]),
        }),
        lists: vec![ListEdit {
            number: MAIN,
            cues,
            priority: 5,
            ..ListEdit::default()
        }],
        library: Some(library),
        ..Edit::default()
    }
}

fn act(stage: &mut Stage, what: Do, t: i64) -> Result<Answer, String> {
    // As it comes over the connection.
    let line = encode(&Request::Do(what)).unwrap();
    let Request::Do(what) = decode(&line).unwrap() else {
        panic!()
    };
    stage.act(what, t)
}

fn edit(stage: &mut Stage, edit: Edit, t: i64) -> Result<Answer, String> {
    act(stage, Do::Edit(Box::new(edit)), t)
}

/// A stage that runs the effects from time 0.
fn playing(show: Edit) -> Stage {
    let mut stage = Stage::new().unwrap();
    edit(&mut stage, show, 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    stage.tick(0).unwrap();
    stage
}

fn one(effect: Effect) -> Library {
    Library::from([(1, effect)])
}

/// The dimmer of a unit at a time.
fn dimmer_of(stage: &mut Stage, unit: &str, t: i64) -> u16 {
    stage.tick(t).unwrap();
    let Answer::Values { output, .. } = stage.ask(&Ask::Values, t).unwrap() else {
        panic!()
    };
    let values = output.to_values();
    let found = values.get(unit).and_then(|v| v.get("dimmer"));
    found.map_or(0, |&v| u16::try_from(v).unwrap())
}

fn dimmer(stage: &mut Stage, t: i64) -> u16 {
    dimmer_of(stage, "one", t)
}

fn check(stage: &mut Stage, expected: &[(i64, u16)]) {
    for &(ms, value) in expected {
        assert_eq!(dimmer(stage, ms * MS), value, "at {ms} ms");
    }
}

#[test]
fn two_actions_fade_and_dwell_from_where_the_light_is() {
    let mut stage = playing(show(one(two()), 2000, &[]));
    check(
        &mut stage,
        &[
            // The first turn starts from what is under the effect.
            (0, 2000),
            (500, 21000),
            (1000, 40000),
            (1999, 40000),
            (2000, 40000),
            (3000, 25000),
            (4000, 10000),
            (4500, 25000),
            (5000, 40000),
            (7000, 25000),
            (8000, 10000),
            (400_500, 25000),
        ],
    );
}

#[test]
fn three_actions() {
    let actions = vec![
        action(0, 1000, Some(Level::Value(60000))),
        action(1000, 0, Some(Level::Value(20000))),
        action(500, 500, Some(Level::Value(0))),
    ];
    let mut stage = playing(show(one(effect(Cycle::Time(3 * S), actions)), 0, &[]));
    check(
        &mut stage,
        &[
            (0, 60000),
            (999, 60000),
            (1500, 40000),
            (2000, 20000),
            (2250, 10000),
            (2500, 0),
            (3000, 60000),
            (4500, 40000),
        ],
    );
}

#[test]
fn a_cycle_time_stretches_all_actions() {
    let mut double = two();
    double.cycle = Cycle::Time(8 * S);
    let mut stage = playing(show(one(double), 2000, &[]));
    check(
        &mut stage,
        &[(1000, 21000), (2000, 40000), (6000, 25000), (8000, 10000)],
    );
}

#[test]
fn a_step_time_shorter_than_the_fade_goes_on_from_there() {
    let mut up = action(2000, 0, Some(Level::Value(40000)));
    up.step_us = Some(S);
    let down = action(1000, 0, Some(Level::Value(0)));
    let mut stage = playing(show(
        one(effect(Cycle::Time(2 * S), vec![up, down])),
        0,
        &[],
    ));
    check(
        &mut stage,
        &[(500, 10000), (1000, 20000), (1500, 10000), (2500, 10000)],
    );

    // Neither fade is done, so each turn starts somewhere else.
    let mut up = action(2000, 0, Some(Level::Value(40000)));
    up.step_us = Some(S);
    let mut down = action(2000, 0, Some(Level::Value(0)));
    down.step_us = Some(S);
    let mut stage = playing(show(
        one(effect(Cycle::Time(2 * S), vec![up, down])),
        0,
        &[],
    ));
    // Turns start at 0, 10000, 12500 and in the end at 40000 / 3.
    check(
        &mut stage,
        &[
            (1000, 20000),
            (2000, 10000),
            (3000, 25000),
            (4000, 12500),
            (5000, 26250),
            (200_000, 13333),
            (201_000, 26667),
        ],
    );
}

#[test]
fn background_and_amounts_above_and_below_it() {
    let actions = vec![
        action(1000, 0, Some(Level::Plus(10000))),
        action(1000, 0, Some(Level::Background)),
        action(1000, 0, Some(Level::Minus(50000))),
        action(1000, 0, Some(Level::Plus(FULL))),
    ];
    let library = one(effect(Cycle::Time(4 * S), actions));
    let mut stage = playing(show(library, 30000, &[]));
    check(
        &mut stage,
        &[
            (1000, 40000),
            (2000, 30000),
            // Never below 0 or above full.
            (3000, 0),
            (4000, FULL),
        ],
    );
}

#[test]
fn an_attribute_without_a_level_goes_on_to_the_next_one() {
    let mut up = action(3000, 0, Some(Level::Value(30000)));
    up.step_us = Some(S);
    let none = action(1000, 0, None);
    let down = action(1000, 0, Some(Level::Value(0)));
    let library = one(effect(
        Cycle::Time(4 * S),
        vec![up, none.clone(), down, none],
    ));
    let mut stage = playing(show(library, 0, &[]));
    // The fade goes on through the action without a level.
    check(
        &mut stage,
        &[(1000, 10000), (2000, 20000), (2500, 10000), (3500, 0)],
    );
}

#[test]
fn a_level_for_each_unit() {
    let each = |one, two| {
        let units = [("one".to_string(), one), ("two".to_string(), two)];
        Some(Level::Units(Arc::new(BTreeMap::from(units))))
    };
    let actions = vec![
        action(1000, 0, each(10000, 50000)),
        action(1000, 0, each(20000, 0)),
    ];
    let library = one(effect(Cycle::Time(2 * S), actions));
    let mut stage = playing(show(library, 0, &[]));
    for (t, first, second) in [(1000, 10000, 50000), (1500, 15000, 25000), (2000, 20000, 0)] {
        assert_eq!(dimmer_of(&mut stage, "one", t * MS), first);
        assert_eq!(dimmer_of(&mut stage, "two", t * MS), second);
    }
}

#[test]
fn size() {
    let half = [("one", "amount", 32768)];
    let mut stage = playing(show(one(two()), 2000, &half));
    // Half of the way from 2000.
    check(&mut stage, &[(1000, 21000), (4000, 6000)]);
}

#[test]
fn rate_and_speed_masters() {
    let twice = [("one", "speed", 20000)];
    let mut stage = playing(show(one(two()), 2000, &twice));
    check(&mut stage, &[(500, 40000), (1500, 25000), (2000, 10000)]);
    // The other unit is at 100 %.
    assert_eq!(dimmer_of(&mut stage, "two", 2000 * MS), 40000);

    let master = |does| Master {
        does,
        ..Master::default()
    };
    let mut held = show(one(two()), 2000, &[]);
    held.masters = Some(Masters {
        all: BTreeMap::from([
            ("size".to_string(), master(Does::Effects)),
            ("speed".to_string(), master(Does::Speed)),
        ]),
        ..Masters::default()
    });
    let mut stage = playing(held);
    act(&mut stage, Do::Submaster("speed".into(), 5000), 0).unwrap();
    stage.tick(0).unwrap();
    check(&mut stage, &[(1000, 21000), (2000, 40000)]);
    act(&mut stage, Do::Submaster("size".into(), 32768), 2 * S).unwrap();
    check(&mut stage, &[(2000, 21000)]);
}

#[test]
fn beats_on_speed_master_2() {
    // 4 beats at 120 per minute are 2 s.
    let mut on_beat = two();
    on_beat.cycle = Cycle::Beats {
        beats: 400,
        master: 2,
    };
    // The rate does not count on the beat.
    let slow = [("one", "speed", 100)];
    let mut stage = playing(show(one(on_beat.clone()), 2000, &slow));
    check(&mut stage, &[(500, 40000), (1500, 25000), (2000, 10000)]);
    act(&mut stage, Do::SpeedMaster(2, Rhythm::Tempo(6000)), 2 * S).unwrap();
    check(&mut stage, &[(3000, 40000), (5000, 25000)]);

    // Beats and master of the unit go before those of the effect.
    let own = [("one", "beats", 800), ("one", "master", 3)];
    let mut stage = playing(show(one(on_beat), 2000, &own));
    act(&mut stage, Do::SpeedMaster(3, Rhythm::Tempo(24000)), 0).unwrap();
    stage.tick(0).unwrap();
    check(&mut stage, &[(500, 40000), (1500, 25000), (2000, 10000)]);
}

#[test]
fn places_follow_each_other() {
    let places = [
        ("one", "steps", 2),
        ("two", "steps", 2),
        ("two", "phase", 1),
    ];
    let mut stage = playing(show(one(two()), 2000, &places));
    for (t, first, second) in [
        // Not its turn yet.
        (1000, 40000, 2000),
        (2500, 32500, 21000),
        (3000, 25000, 40000),
        (5000, 40000, 25000),
        (6000, 40000, 10000),
    ] {
        assert_eq!(dimmer_of(&mut stage, "one", t * MS), first, "at {t}");
        assert_eq!(dimmer_of(&mut stage, "two", t * MS), second, "at {t}");
    }
}

#[test]
fn a_new_version_goes_on_from_where_the_old_one_was() {
    let mut stage = playing(show(one(two()), 2000, &[]));
    check(&mut stage, &[(3000, 25000)]);
    let new = |library| Edit {
        library: Some(library),
        ..Edit::default()
    };
    // Twice as long, three quarters into it as before.
    let mut slow = two();
    slow.cycle = Cycle::Time(8 * S);
    edit(&mut stage, new(one(slow)), 3 * S).unwrap();
    check(&mut stage, &[(3000, 25000), (5000, 10000), (7000, 40000)]);
    // Other levels, a quarter into the cycle.
    let actions = vec![
        action(1000, 1000, Some(Level::Value(50000))),
        action(2000, 0, Some(Level::Value(0))),
    ];
    let other = one(effect(Cycle::Time(8 * S), actions));
    edit(&mut stage, new(other), 7 * S).unwrap();
    check(&mut stage, &[(7000, 50000), (11000, 25000)]);
}

#[test]
fn another_number_starts_anew_from_where_the_light_is() {
    let up = action(1000, 0, Some(Level::Value(5000)));
    let down = action(1000, 0, Some(Level::Value(45000)));
    let mut library = one(two());
    library.insert(2, effect(Cycle::Time(2 * S), vec![up, down]));
    let mut stage = playing(show(library, 2000, &[]));
    check(&mut stage, &[(3000, 25000)]);
    let other = Edit {
        values: vec![("one".into(), "dimmer.effect".into(), 2)],
        ..Edit::default()
    };
    edit(&mut stage, other, 3 * S).unwrap();
    check(
        &mut stage,
        &[
            // Not 3 s into the new one.
            (3000, 25000),
            (3500, 15000),
            (4000, 5000),
            (4500, 25000),
            (5000, 45000),
            (6000, 5000),
        ],
    );
    // The other unit goes on with the first one.
    assert_eq!(dimmer_of(&mut stage, "two", 6 * S), 40000);
}

#[test]
fn another_number_and_place_at_once_do_not_jump() {
    let up = action(1000, 0, Some(Level::Value(5000)));
    let down = action(1000, 0, Some(Level::Value(45000)));
    let mut library = one(two());
    library.insert(2, effect(Cycle::Time(2 * S), vec![up, down]));
    let places = [("one", "steps", 2), ("one", "phase", 1)];
    let mut stage = playing(show(library, 2000, &places));
    check(&mut stage, &[(3000, 40000)]);
    let other = Edit {
        values: vec![
            ("one".into(), "dimmer.effect".into(), 2),
            ("one".into(), "dimmer.phase".into(), 0),
        ],
        ..Edit::default()
    };
    edit(&mut stage, other, 3 * S).unwrap();
    check(&mut stage, &[(3000, 40000), (3500, 22500), (4000, 5000)]);
}

#[test]
fn an_effect_that_is_not_there_moves_nothing() {
    let unknown = [("one", "effect", 2)];
    let mut stage = playing(show(one(two()), 2000, &unknown));
    check(&mut stage, &[(0, 2000), (1000, 2000), (3000, 2000)]);
    assert_eq!(dimmer_of(&mut stage, "two", 3 * S), 25000);
    // When it comes, it starts.
    let come = Edit {
        library: Some(Library::from([(1, two()), (2, two())])),
        ..Edit::default()
    };
    edit(&mut stage, come, 3 * S).unwrap();
    check(&mut stage, &[(3000, 2000), (4000, 40000)]);
    // And when it goes.
    let gone = Edit {
        library: Some(Library::new()),
        ..Edit::default()
    };
    edit(&mut stage, gone, 4 * S).unwrap();
    check(&mut stage, &[(4000, 2000), (5000, 2000)]);
}

#[test]
fn a_cue_stores_and_fades_it() {
    let mut show = show(one(two()), 2000, &[]);
    show.fade = Some(FadeSettings {
        delay_us: 0,
        up_us: 2 * S,
        down_us: 2 * S,
        curve: Curve::Linear,
    });
    let mut stage = Stage::new().unwrap();
    edit(&mut stage, show, 0).unwrap();
    act(&mut stage, Do::Go, 0).unwrap();
    stage.tick(0).unwrap();
    // It starts with the first frame where it has a size, here at 1 ms.
    check(&mut stage, &[(0, 0), (1, 1)]);
    // The dimmer under it fades to 2000 while the size fades in: half of both
    // way up to 40000.
    check(&mut stage, &[(1001, 20520), (2001, 40000), (3001, 25000)]);
    // The next cue takes the size away.
    act(&mut stage, Do::Go, 4001 * MS).unwrap();
    check(&mut stage, &[(4001, 10000), (5001, 21000), (6001, 2000)]);
}

#[test]
fn another_stage_goes_on_with_it() {
    let mut up = action(2000, 0, Some(Level::Value(40000)));
    up.step_us = Some(S);
    let mut down = action(2000, 0, Some(Level::Value(0)));
    down.step_us = Some(S);
    let library = one(effect(Cycle::Time(2 * S), vec![up, down]));
    let mut stage = playing(show(library, 0, &[]));
    check(&mut stage, &[(3000, 25000)]);

    // As the guard keeps it.
    let show = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut next = Stage::new().unwrap();
    next.act(Do::Edit(Box::new(decode(&show).unwrap())), 0)
        .unwrap();
    next.resume(decode(&live).unwrap()).unwrap();
    check(&mut next, &[(3000, 25000), (4000, 12500), (5000, 26250)]);
}

#[test]
fn what_cannot_be_played_is_refused_and_changes_nothing() {
    let mut stage = playing(show(one(two()), 2000, &[]));
    // As long as a cycle can be.
    let day = 86_400_000;
    let longest = action(day, day, Some(Level::Value(1)));
    let cycle = Cycle::Time(MAX_CYCLE_US);
    let longest = effect(cycle, vec![longest; MAX_ACTIONS]);
    assert_eq!(MAX_CYCLE_US, 100 * day * MS);
    assert_eq!(lumora_engine::library::check(&one(longest)), Ok(()));
    let good = || action(1000, 0, Some(Level::Value(1)));
    let time = |cycle| effect(cycle, vec![good(), good()]);
    let with = |actions| effect(Cycle::Time(S), actions);
    let mut no_step = good();
    no_step.step_us = Some(0);
    let mut too_long = good();
    too_long.dwell_us = i64::MAX;
    let mut negative = good();
    negative.fade_us = -1;
    let mut many = good();
    many.levels = (0..65)
        .map(|n| (format!("a{n}"), Level::Background))
        .collect();
    let mut long_name = good();
    long_name.levels = BTreeMap::from([("a".repeat(201), Level::Background)]);
    let bad = [
        with(vec![good()]),
        with(vec![good(); MAX_ACTIONS + 1]),
        with(vec![good(), action(0, 0, None)]),
        with(vec![good(), no_step]),
        with(vec![good(), too_long]),
        with(vec![good(), negative]),
        with(vec![good(), many]),
        with(vec![good(), long_name]),
        time(Cycle::Time(0)),
        time(Cycle::Time(i64::MAX)),
        time(Cycle::Beats {
            beats: 0,
            master: 1,
        }),
        time(Cycle::Beats {
            beats: 100,
            master: 11,
        }),
    ];
    for effect in bad {
        let edit_of = Edit {
            library: Some(one(effect.clone())),
            ..Edit::default()
        };
        assert!(edit(&mut stage, edit_of, S).is_err(), "{effect:?}");
    }
    let zero = Edit {
        library: Some(Library::from([(0, two())])),
        ..Edit::default()
    };
    assert!(edit(&mut stage, zero, S).is_err());
    let too_many = Edit {
        library: Some((1..=1001).map(|n| (n, two())).collect()),
        ..Edit::default()
    };
    assert!(edit(&mut stage, too_many, S).is_err());
    check(&mut stage, &[(3000, 25000)]);
}

#[test]
fn only_the_desk_sends_library_effects() {
    let may = Rights {
        play: true,
        values: true,
        master: true,
    };
    let send = Request::Do(Do::Edit(Box::new(Edit {
        library: Some(one(two())),
        ..Edit::default()
    })));
    assert!(allow(may, &send).is_err());
}
