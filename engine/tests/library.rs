//! Library effects, through the messages of the engine. Nothing is sent.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lumora_engine::cues::{CueList, Direction, Shift};
use lumora_engine::effects::Form;
use lumora_engine::fade::{fade_value, Curve, FadeSettings};
use lumora_engine::library::{
    Action, Channel, Cycle, Effect, Frame, Grouping, Keys, Kind, Layer, Level, Library, Moves,
    Order, Point, Relative, Run, Seed, Shape, Step, Steps, Trail, FRAME_ONE, MAX_ACTIONS,
    MAX_CYCLE_US, MAX_FRAMES, MAX_LAYERS, MAX_POINTS, MAX_STEPS, NEW_SCALE, POINT_ONE,
};
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::server::allow;
use lumora_engine::stage::Stage;
use lumora_engine::wire::{
    decode, encode, Answer, Ask, Do, Edit, ListEdit, Patched, Request, Rhythm, Rights, MAIN,
    VERSION,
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
        seed: Seed::Number(7),
        order: Order::Forward,
        run: Run::On,
        grouping: Grouping::Spread,
        trail: Trail::Even,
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
    show_of(&["one", "two"], library, under, more)
}

/// The same with these units.
fn show_of(ids: &[&str], library: Library, under: u16, more: More) -> Edit {
    let unit = |id: &str, address| Unit {
        fixture: id.into(),
        kind: "ltx".into(),
        universe: 1,
        address,
        more: Vec::new(),
    };
    let mut values = Vec::new();
    for &id in ids {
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
            units: (1..)
                .zip(ids)
                .map(|(n, id)| (n, unit(id, 1 + 60 * (n - 1))))
                .collect::<Units>(),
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

/// Seven units in a row, at the places 0 to 6 of so many.
const ROW: [&str; 7] = ["u0", "u1", "u2", "u3", "u4", "u5", "u6"];

/// The first `count` of the row, each at its place, over `under`.
fn row_show(count: usize, effect: Effect, under: u16) -> Edit {
    let places: Vec<_> = ROW[..count]
        .iter()
        .zip(0..)
        .flat_map(|(&id, n)| [(id, "steps", count as u16), (id, "phase", n)])
        .collect();
    show_of(&ROW[..count], one(effect), under, &places)
}

fn row(count: usize, effect: Effect) -> Stage {
    playing(row_show(count, effect, 0))
}

/// Which of the first `count` of the row are lit at a time.
fn lit(stage: &mut Stage, count: usize, ms: i64) -> Vec<usize> {
    (0..count)
        .filter(|&n| dimmer_of(stage, ROW[n], ms * MS) > 0)
        .collect()
}

/// On for 1 s of a cycle of so many seconds, at once.
fn flash(seconds: i64) -> Effect {
    let on = action(0, 1000, Some(Level::Value(40000)));
    let off = action(0, (seconds - 1) * 1000, Some(Level::Background));
    effect(Cycle::Time(seconds * S), vec![on, off])
}

/// The one that is lit in the middle of each second.
fn chase(stage: &mut Stage, count: usize, seconds: i64) -> Vec<Vec<usize>> {
    (0..seconds)
        .map(|s| lit(stage, count, s * 1000 + 500))
        .collect()
}

fn each(units: &[usize]) -> Vec<Vec<usize>> {
    units.iter().map(|&u| vec![u]).collect()
}

#[test]
fn each_order_over_three_cycles() {
    for (order, expected) in [
        (Order::Forward, [0, 1, 2, 0, 1, 2, 0, 1, 2]),
        (Order::Reverse, [2, 1, 0, 2, 1, 0, 2, 1, 0]),
        (Order::Bounce, [0, 1, 2, 2, 1, 0, 0, 1, 2]),
    ] {
        let mut effect = flash(3);
        effect.order = order;
        let mut stage = row(3, effect);
        assert_eq!(chase(&mut stage, 3, 9), each(&expected), "{order:?}");
    }
    // Exactly when they change, at the turn back.
    let mut bounce = flash(3);
    bounce.order = Order::Bounce;
    let mut stage = row(3, bounce);
    for (ms, expected) in [
        (999, 0),
        (1000, 1),
        (2999, 2),
        (3000, 2),
        (3999, 2),
        (4000, 1),
        (5000, 0),
        (6000, 0),
        (7000, 1),
    ] {
        assert_eq!(lit(&mut stage, 3, ms), [expected], "at {ms}");
    }
}

#[test]
fn random_order_takes_every_group_once_in_a_cycle() {
    let mut effect = flash(7);
    effect.order = Order::Random;
    let mut stage = row(7, effect.clone());
    let cycles: Vec<_> = (0..3)
        .map(|c| {
            let order: Vec<_> = (0..7)
                .map(|s| {
                    let lit = lit(&mut stage, 7, (7 * c + s) * 1000 + 500);
                    assert_eq!(lit.len(), 1, "cycle {c}, second {s}: {lit:?}");
                    lit[0]
                })
                .collect();
            let mut all = order.clone();
            all.sort_unstable();
            assert_eq!(all, [0, 1, 2, 3, 4, 5, 6], "{order:?}");
            order
        })
        .collect();
    assert_ne!(cycles[0], cycles[1]);
    assert_ne!(cycles[1], cycles[2]);
    // The same in groups of 3.
    effect.grouping = Grouping::Of(3);
    effect.cycle = Cycle::Time(3 * S);
    let on = action(0, 1000, Some(Level::Value(40000)));
    let off = action(0, 2000, Some(Level::Background));
    effect.kind = Kind::Absolute(vec![on, off]);
    let mut stage = row(7, effect);
    for c in 0..3 {
        let mut all: Vec<_> = (0..3)
            .flat_map(|s| lit(&mut stage, 7, (3 * c + s) * 1000 + 500))
            .collect();
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2, 3, 4, 5, 6]);
    }
}

#[test]
fn a_run_of_3_cycles_and_of_2_and_a_half_seconds() {
    let mut three = flash(2);
    three.run = Run::Cycles(3);
    let mut stage = playing(row_show(2, three, 2000));
    for (ms, first, second) in [
        (0, 40000, 2000),
        (1000, 2000, 40000),
        (4000, 40000, 2000),
        (4999, 40000, 2000),
        // The one behind has its third cycle still.
        (5000, 2000, 40000),
        (5999, 2000, 40000),
        (6000, 2000, 2000),
        (7000, 2000, 2000),
        (8000, 2000, 2000),
    ] {
        assert_eq!(dimmer_of(&mut stage, "u0", ms * MS), first, "at {ms}");
        assert_eq!(dimmer_of(&mut stage, "u1", ms * MS), second, "at {ms}");
    }

    let mut timed = flash(2);
    timed.run = Run::Time(2500 * MS);
    let mut stage = playing(row_show(2, timed, 2000));
    for (ms, first, second) in [
        (0, 40000, 2000),
        (1500, 2000, 40000),
        (2000, 40000, 2000),
        (2499, 40000, 2000),
        (2500, 2000, 2000),
        (4000, 2000, 2000),
    ] {
        assert_eq!(dimmer_of(&mut stage, "u0", ms * MS), first, "at {ms}");
        assert_eq!(dimmer_of(&mut stage, "u1", ms * MS), second, "at {ms}");
    }
}

#[test]
fn a_run_with_another_order_ends_too() {
    for order in [Order::Bounce, Order::Random] {
        let mut effect = flash(3);
        effect.order = order;
        effect.run = Run::Cycles(3);
        let mut stage = row(3, effect);
        let seen = chase(&mut stage, 3, 12);
        assert!(seen[..9].iter().all(|l| l.len() == 1), "{seen:?}");
        assert!(seen[9..].iter().all(Vec::is_empty), "{seen:?}");
    }
}

#[test]
fn a_run_starts_at_the_beginning_and_falls_in_with_none() {
    let run_on = flash(2);
    let mut three = run_on.clone();
    three.run = Run::Cycles(3);
    for on_beat in [false, true] {
        // 4 beats at 120 per minute are 2 s.
        let mut effect = three.clone();
        if on_beat {
            effect.cycle = Cycle::Beats {
                beats: 400,
                master: 1,
            };
        }
        let mut show = row_show(2, effect, 0);
        let mut stage = Stage::new().unwrap();
        edit(&mut stage, std::mem::take(&mut show), 0).unwrap();
        // In the middle of a beat cycle.
        act(&mut stage, Do::Go, 1500 * MS).unwrap();
        stage.tick(1500 * MS).unwrap();
        for (ms, expected) in [(1500, 40000), (2499, 40000), (2500, 0), (5500, 40000)] {
            assert_eq!(dimmer_of(&mut stage, "u0", ms * MS), expected, "at {ms}");
        }
        assert_eq!(dimmer_of(&mut stage, "u0", 7500 * MS), 0);
    }
}

#[test]
fn the_same_seed_and_a_new_one() {
    let seen = |seed, start: i64| {
        let mut effect = flash(7);
        effect.order = Order::Random;
        effect.seed = seed;
        let mut stage = Stage::new().unwrap();
        edit(&mut stage, row_show(7, effect, 0), 0).unwrap();
        act(&mut stage, Do::Go, start).unwrap();
        stage.tick(start).unwrap();
        (0..21)
            .map(|s| lit(&mut stage, 7, start / MS + s * 1000 + 500))
            .collect::<Vec<_>>()
    };
    let fixed = seen(Seed::Number(12), 0);
    assert_eq!(fixed, seen(Seed::Number(12), 0));
    assert_eq!(fixed, seen(Seed::Number(12), 5 * S));
    assert_ne!(fixed, seen(Seed::Number(13), 0));
    // A new one is another one at each start, and the same input gives the
    // same light.
    let new = seen(Seed::New, 0);
    assert_eq!(new, seen(Seed::New, 0));
    assert_ne!(new, seen(Seed::New, 5 * S));
    assert!(new.iter().all(|l| l.len() == 1), "{new:?}");
}

#[test]
fn grouping_of_2_and_3_on_seven_units() {
    for (g, groups) in [
        (2, vec![vec![0, 2, 4, 6], vec![1, 3, 5]]),
        (3, vec![vec![0, 3, 6], vec![1, 4], vec![2, 5]]),
    ] {
        let mut effect = flash(g);
        effect.grouping = Grouping::Of(g as u16);
        let mut stage = row(7, effect);
        let expected: Vec<_> = (0..3).flat_map(|_| groups.clone()).collect();
        assert_eq!(chase(&mut stage, 7, 3 * g), expected);
    }
}

#[test]
fn trail_even_10_percent_and_solo() {
    // Up to 40000 in 1 s, then down again in 1 s.
    let up = action(1000, 0, Some(Level::Value(40000)));
    let down = action(1000, 0, Some(Level::Value(0)));
    let ramp = effect(Cycle::Time(2 * S), vec![up, down]);
    let at =
        |stage: &mut Stage, ms: i64| ["u0", "u1", "u2", "u3"].map(|u| dimmer_of(stage, u, ms * MS));
    // Four units, 500 ms behind each other.
    let mut stage = row(4, ramp.clone());
    assert_eq!(at(&mut stage, 500), [20000, 0, 0, 0]);
    assert_eq!(at(&mut stage, 1750), [10000, 30000, 30000, 10000]);
    assert_eq!(at(&mut stage, 6000), [0, 20000, 40000, 20000]);

    // 200 ms behind each other.
    let mut ten = ramp.clone();
    ten.trail = Trail::Percent(10);
    let mut stage = row(4, ten);
    assert_eq!(at(&mut stage, 600), [24000, 16000, 8000, 0]);
    assert_eq!(at(&mut stage, 1400), [24000, 32000, 40000, 32000]);
    assert_eq!(at(&mut stage, 5000), [40000, 32000, 24000, 16000]);

    let mut solo = ramp;
    solo.trail = Trail::Solo;
    let mut stage = playing(row_show(4, solo, 2000));
    let under = 2000;
    for (ms, unit, value) in [
        (500, 0, 21000),
        (1000, 0, 40000),
        (1500, 0, 20000),
        (2500, 1, 21000),
        (5000, 2, 40000),
        (7500, 3, 20000),
        // The first one again, from the background.
        (8500, 0, 21000),
        (10500, 1, 21000),
        (17000, 0, 40000),
    ] {
        let mut expected = [under; 4];
        expected[unit] = value;
        assert_eq!(at(&mut stage, ms), expected, "at {ms}");
    }
    // One cycle of each is one time through the row.
    let mut once = flash(2);
    once.trail = Trail::Solo;
    once.run = Run::Cycles(1);
    let mut stage = row(3, once);
    let seen = chase(&mut stage, 3, 10);
    let expected: [&[usize]; 10] = [&[0], &[], &[1], &[], &[2], &[], &[], &[], &[], &[]];
    assert_eq!(seen, expected);
}

/// The most that the light of a row changes from one millisecond to the next.
fn largest_step(effect: Effect, count: usize, seconds: i64) -> u16 {
    let mut stage = row(count, effect);
    let mut before = vec![None; count];
    let mut most = 0;
    for ms in (0..seconds * 1000).step_by(5) {
        for (n, before) in before.iter_mut().enumerate() {
            let now = dimmer_of(&mut stage, ROW[n], ms * MS);
            let step = before.map_or(0, |b: u16| b.abs_diff(now));
            most = most.max(step);
            *before = Some(now);
        }
    }
    most
}

#[test]
fn from_where_the_light_is_with_any_order_and_trail() {
    // Fades that take longer than their steps, so that a turn starts where the
    // one before left the light.
    let mut up = action(1500, 0, Some(Level::Value(40000)));
    up.step_us = Some(S);
    let mut down = action(1500, 0, Some(Level::Value(0)));
    down.step_us = Some(S);
    let smooth = effect(Cycle::Time(2 * S), vec![up, down]);
    for order in [Order::Reverse, Order::Bounce, Order::Random] {
        for trail in [
            Trail::Even,
            Trail::Percent(10),
            Trail::Percent(130),
            Trail::Percent(200),
        ] {
            let mut effect = smooth.clone();
            effect.order = order;
            effect.trail = trail;
            // 40000 in 1.5 s is 134 in 5 ms.
            let most = largest_step(effect, 4, 20);
            assert!(most <= 135, "{order:?} {trail:?}: {most}");
        }
    }
}

#[test]
fn another_stage_goes_on_with_a_seed_and_a_start() {
    let mut effect = flash(7);
    effect.order = Order::Random;
    effect.seed = Seed::New;
    effect.run = Run::Cycles(3);
    let mut stage = Stage::new().unwrap();
    edit(&mut stage, row_show(7, effect, 0), 0).unwrap();
    act(&mut stage, Do::Go, 3 * S).unwrap();
    stage.tick(3 * S).unwrap();
    stage.tick(5 * S).unwrap();
    let show = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut next = Stage::new().unwrap();
    next.act(Do::Edit(Box::new(decode(&show).unwrap())), 0)
        .unwrap();
    next.resume(decode(&live).unwrap()).unwrap();
    for s in 2..25 {
        let ms = 3000 + s * 1000 + 500;
        assert_eq!(lit(&mut next, 7, ms), lit(&mut stage, 7, ms), "at {ms}");
    }
}

#[test]
fn what_is_out_of_range_is_refused() {
    let bad: [fn(&mut Effect); 7] = [
        |e| e.seed = Seed::Number(0),
        |e| e.seed = Seed::Number(10000),
        |e| e.run = Run::Cycles(0),
        |e| e.run = Run::Time(0),
        |e| e.run = Run::Time(i64::MAX),
        |e| e.grouping = Grouping::Of(0),
        |e| e.trail = Trail::Percent(201),
    ];
    for change in bad {
        let mut effect = two();
        change(&mut effect);
        assert!(lumora_engine::library::check(&one(effect)).is_err());
    }
}

#[test]
fn one_that_comes_later_is_in_the_same_order() {
    for (order, trail) in [
        (Order::Random, Trail::Even),
        (Order::Bounce, Trail::Even),
        (Order::Forward, Trail::Solo),
    ] {
        let mut effect = flash(7);
        effect.order = order;
        effect.trail = trail;
        effect.seed = Seed::New;
        let mut all = row(7, effect.clone());
        let mut show = row_show(7, effect, 0);
        let without = Edit {
            values: vec![("u3".into(), "dimmer.amount".into(), 0)],
            ..Edit::default()
        };
        let mut late = Stage::new().unwrap();
        edit(&mut late, std::mem::take(&mut show), 0).unwrap();
        act(&mut late, Do::Go, 0).unwrap();
        edit(&mut late, without, 0).unwrap();
        late.tick(0).unwrap();
        let with = Edit {
            values: vec![("u3".into(), "dimmer.amount".into(), FULL)],
            ..Edit::default()
        };
        late.tick(15 * S).unwrap();
        edit(&mut late, with, 16 * S).unwrap();
        for s in 21..56 {
            let ms = s * 1000 + 500;
            let expected = lit(&mut all, 7, ms);
            assert_eq!(lit(&mut late, 7, ms), expected, "{order:?} at {ms}");
        }
    }
}

/// Each of the row starts so much after the one before in the cue.
fn delayed(mut show: Edit, cue: &str, us: i64) -> Edit {
    let shift = Shift {
        from: Direction::Start,
        units: ROW.iter().map(|id| id.to_string()).collect(),
        us,
    };
    let cues = &mut show.lists[0].cues;
    cues.set_shift(cue, "all", Some(shift)).unwrap();
    show
}

#[test]
fn units_that_a_cue_starts_one_after_another_share_a_new_seed() {
    for run in [Run::Cycles(3), Run::On] {
        let mut effect = flash(7);
        effect.order = Order::Random;
        effect.seed = Seed::New;
        effect.run = run;
        // 25 ms apart.
        let show = delayed(row_show(7, effect, 0), "a", 150 * MS);
        let mut stage = playing(show);
        for ms in (0..150).step_by(5) {
            stage.tick(ms * MS).unwrap();
        }
        for s in 0..21 {
            let seen = lit(&mut stage, 7, s * 1000 + 500);
            assert_eq!(seen.len(), 1, "{run:?} at {s} s: {seen:?}");
        }
    }
}

#[test]
fn units_that_go_over_one_after_another_share_a_new_seed() {
    for run in [Run::Cycles(3), Run::On] {
        let mut effect = flash(7);
        effect.order = Order::Random;
        effect.seed = Seed::New;
        effect.run = run;
        let mut off = flash(7);
        off.kind = Kind::Absolute(vec![
            action(0, 1000, Some(Level::Background)),
            action(0, 6000, Some(Level::Background)),
        ]);
        let mut show = row_show(7, off.clone(), 0);
        show.library = Some(Library::from([(1, off), (2, effect)]));
        let over: Vec<_> = ROW.iter().map(|&u| (u, "dimmer.effect", Some(2))).collect();
        show.lists[0].cues.add_cue("c", "1.5", &over).unwrap();
        let mut stage = playing(delayed(show, "c", 150 * MS));
        act(&mut stage, Do::Go, 2 * S).unwrap();
        for ms in (2000..2200).step_by(5) {
            stage.tick(ms * MS).unwrap();
        }
        for s in 0..21 {
            let seen = lit(&mut stage, 7, 2000 + s * 1000 + 500);
            assert_eq!(seen.len(), 1, "{run:?} at {s} s: {seen:?}");
        }
    }
}

#[test]
fn a_long_trail_repeats_every_cycle_in_any_order() {
    for order in [Order::Bounce, Order::Forward] {
        for run in [Run::On, Run::Cycles(7)] {
            let mut effect = flash(3);
            effect.order = order;
            effect.trail = Trail::Percent(200);
            effect.run = run;
            // 6 s behind each other, which is whole cycles, so all passes are
            // in step.
            let mut stage = row(3, effect);
            for s in 0..60 {
                let expected: Vec<usize> = (0..3)
                    .filter(|&u| {
                        let from = 6 * u as i64;
                        let ends = match run {
                            Run::Cycles(n) => from + 3 * i64::from(n),
                            _ => i64::MAX,
                        };
                        s % 3 == 0 && (from..ends).contains(&s)
                    })
                    .collect();
                let seen = lit(&mut stage, 3, s * 1000 + 500);
                assert_eq!(seen, expected, "{order:?} {run:?} at {s} s");
            }
        }
    }
}

/// A step for the dimmers of these units, from `on` to 0. Step time, in, dwell
/// and decay.
fn step(units: &[&str], [step, fade, dwell, decay]: [i64; 4], on: u16) -> Step {
    let dimmer = |level| BTreeMap::from([("dimmer".to_string(), level)]);
    Step {
        units: units.iter().map(|u| u.to_string()).collect::<BTreeSet<_>>(),
        step_us: step * MS,
        in_us: fade * MS,
        dwell_us: dwell * MS,
        decay_us: decay * MS,
        on: dimmer(Level::Value(on)),
        off: dimmer(Level::Value(0)),
    }
}

fn steps(seconds: i64, steps: Vec<Step>) -> Effect {
    let mut effect = effect(Cycle::Time(seconds * S), Vec::new());
    effect.kind = Kind::Step(Steps {
        steps,
        ..Steps::default()
    });
    effect
}

fn set_steps(effect: &mut Effect, build: bool, negative: bool) {
    let Kind::Step(steps) = &mut effect.kind else {
        panic!()
    };
    (steps.build, steps.negative) = (build, negative);
}

/// The first four of the row, over `under`.
fn four(effect: Effect, under: u16) -> Stage {
    playing(show_of(&ROW[..4], one(effect), under, &[]))
}

fn check_four(stage: &mut Stage, expected: &[(i64, [u16; 4])]) {
    for &(ms, values) in expected {
        let seen = [0, 1, 2, 3].map(|n| dimmer_of(stage, ROW[n], ms * MS));
        assert_eq!(seen, values, "at {ms} ms");
    }
}

/// Four steps of 1, 2, 3 and 4 s, each on for its step time.
fn chase_of_four() -> Vec<Step> {
    (1..=4)
        .map(|n| {
            step(
                &[ROW[n - 1]],
                [n as i64 * 1000, 0, n as i64 * 1000, 0],
                40000,
            )
        })
        .collect()
}

#[test]
fn a_chase_of_four_steps_with_different_times() {
    const ON: u16 = 40000;
    let mut stage = four(steps(10, chase_of_four()), 0);
    check_four(
        &mut stage,
        &[
            (0, [ON, 0, 0, 0]),
            (999, [ON, 0, 0, 0]),
            (1000, [0, ON, 0, 0]),
            (2999, [0, ON, 0, 0]),
            (3000, [0, 0, ON, 0]),
            (5999, [0, 0, ON, 0]),
            (6000, [0, 0, 0, ON]),
            (9999, [0, 0, 0, ON]),
            (10000, [ON, 0, 0, 0]),
            (11000, [0, ON, 0, 0]),
        ],
    );
    // The cycle time stretches the step times.
    let mut stage = four(steps(20, chase_of_four()), 0);
    check_four(
        &mut stage,
        &[
            (1999, [ON, 0, 0, 0]),
            (2000, [0, ON, 0, 0]),
            (12000, [0, 0, 0, ON]),
        ],
    );
    // Each step keeps its time in reverse.
    let mut reverse = steps(10, chase_of_four());
    reverse.order = Order::Reverse;
    let mut stage = four(reverse, 0);
    check_four(
        &mut stage,
        &[
            (3999, [0, 0, 0, ON]),
            (4000, [0, 0, ON, 0]),
            (7000, [0, ON, 0, 0]),
            (9000, [ON, 0, 0, 0]),
            (10000, [0, 0, 0, ON]),
        ],
    );
}

#[test]
fn random_order_mixes_the_steps() {
    let mut effect = steps(10, chase_of_four());
    effect.order = Order::Random;
    let mut stage = four(effect, 0);
    let mut orders = BTreeSet::new();
    for cycle in 0..8 {
        // How long each was on, in the middle of each second.
        let mut on = [0; 4];
        let mut order = Vec::new();
        for s in 0..10 {
            let ms = (cycle * 10 + s) * 1000 + 500;
            let seen = lit(&mut stage, 4, ms);
            assert_eq!(seen.len(), 1, "at {ms}");
            on[seen[0]] += 1;
            if order.last() != Some(&seen[0]) {
                order.push(seen[0]);
            }
        }
        assert_eq!(on, [1, 2, 3, 4], "cycle {cycle}");
        orders.insert(order);
    }
    assert!(orders.len() > 2, "{orders:?}");
}

#[test]
fn fades_longer_than_a_step() {
    let effect = steps(
        10,
        vec![
            step(&["u0"], [1000, 2000, 1000, 2000], 40000),
            step(&["u1"], [1000, 2000, 1000, 2000], 40000),
            step(&[], [8000, 0, 0, 0], 0),
        ],
    );
    let mut stage = four(effect, 0);
    check_four(
        &mut stage,
        &[
            (0, [0, 0, 0, 0]),
            (1000, [20000, 0, 0, 0]),
            (2000, [40000, 20000, 0, 0]),
            (3000, [40000, 40000, 0, 0]),
            (4000, [20000, 40000, 0, 0]),
            (5000, [0, 20000, 0, 0]),
            (6000, [0, 0, 0, 0]),
            (11000, [20000, 0, 0, 0]),
        ],
    );
}

#[test]
fn a_unit_in_two_steps_and_units_in_none() {
    let effect = steps(
        4,
        vec![
            step(&["u0"], [1000, 2000, 0, 1000], 40000),
            step(&["u0"], [3000, 1000, 1000, 1000], 10000),
        ],
    );
    let mut stage = four(effect, 3000);
    // The last that started counts, from where the light is. The first one
    // starts from what is under the effect.
    check_four(
        &mut stage,
        &[
            (0, [3000, 3000, 3000, 3000]),
            (1000, [21500, 3000, 3000, 3000]),
            (1500, [15750, 3000, 3000, 3000]),
            (2000, [10000, 3000, 3000, 3000]),
            (3000, [10000, 3000, 3000, 3000]),
            (3500, [5000, 3000, 3000, 3000]),
            (4000, [0, 3000, 3000, 3000]),
            (4500, [10000, 3000, 3000, 3000]),
            (5500, [15000, 3000, 3000, 3000]),
        ],
    );
}

#[test]
fn build_keeps_units_on_until_the_end_of_the_cycle() {
    let each = [1000, 0, 0, 1000];
    let mut effect = steps(3, (0..3).map(|n| step(&[ROW[n]], each, 40000)).collect());
    set_steps(&mut effect, true, false);
    let mut stage = four(effect, 0);
    check_four(
        &mut stage,
        &[
            (500, [40000, 0, 0, 0]),
            (1500, [40000, 40000, 0, 0]),
            (2500, [40000, 40000, 40000, 0]),
            (2999, [40000, 40000, 40000, 0]),
            (3500, [40000, 20000, 20000, 0]),
            (4000, [40000, 40000, 0, 0]),
        ],
    );
}

#[test]
fn negative_changes_the_states_with_each_other() {
    let both = vec![
        step(&["u0"], [1000, 0, 500, 0], 40000),
        step(&["u1"], [1000, 0, 500, 0], 40000),
    ];
    let mut effect = steps(2, both);
    set_steps(&mut effect, false, true);
    let mut stage = four(effect, 3000);
    check_four(
        &mut stage,
        &[
            (0, [0, 3000, 3000, 3000]),
            (499, [0, 3000, 3000, 3000]),
            (500, [40000, 3000, 3000, 3000]),
            (1000, [40000, 0, 3000, 3000]),
            (1500, [40000, 40000, 3000, 3000]),
            (2000, [0, 40000, 3000, 3000]),
        ],
    );
}

#[test]
fn a_unit_that_is_on_at_the_end_of_the_cycle_finishes_its_fade() {
    let mut off = step(&["u1"], [1000, 0, 0, 4000], 40000);
    off.off = BTreeMap::from([("dimmer".to_string(), Level::Background)]);
    let mut effect = steps(2, vec![step(&["u0"], [1000, 0, 0, 0], 40000), off]);
    let mut stage = four(effect.clone(), 4000);
    check_four(
        &mut stage,
        &[
            (2000, [0, 31000, 4000, 4000]),
            (2500, [0, 26500, 4000, 4000]),
        ],
    );
    effect.run = Run::Cycles(1);
    let mut stage = four(effect, 4000);
    check_four(
        &mut stage,
        &[
            (1000, [0, 40000, 4000, 4000]),
            (1999, [0, 31009, 4000, 4000]),
            // The cycle is over: the first has the background again.
            (2000, [4000, 31000, 4000, 4000]),
            (3000, [4000, 22000, 4000, 4000]),
            (4999, [4000, 4009, 4000, 4000]),
            (5000, [4000, 4000, 4000, 4000]),
            (9000, [4000, 4000, 4000, 4000]),
        ],
    );
}

#[test]
fn steps_in_a_changing_order_do_not_jump() {
    for (order, build) in [
        (Order::Bounce, false),
        (Order::Random, false),
        (Order::Random, true),
    ] {
        let times = [1000, 1500, 500, 1500];
        let all = (0..4).map(|n| step(&[ROW[n], ROW[(n + 1) % 4]], times, 40000));
        let mut effect = steps(4, all.collect());
        effect.order = order;
        set_steps(&mut effect, build, false);
        let mut stage = four(effect, 0);
        let mut last = [0; 4];
        for ms in (0..40_000).step_by(20) {
            let seen = [0, 1, 2, 3].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS));
            for (seen, last) in seen.into_iter().zip(last) {
                // The fastest fade is all the way in 1500 ms.
                assert!(seen.abs_diff(last) <= 600, "{order:?} {build} at {ms}");
            }
            last = seen;
        }
    }
}

/// Unit "one" with these values, and library effect 1 on each of them.
fn moving(effect: Effect, under: &[(&str, u16)]) -> Edit {
    let mut values = Vec::new();
    for &(attribute, value) in under {
        values.push((attribute.to_string(), value));
        for (name, value) in [
            ("effect", 1),
            ("form", Form::Library.code()),
            ("amount", FULL),
            ("speed", 10000),
        ] {
            values.push((format!("{attribute}.{name}"), value));
        }
    }
    let values: Vec<_> = values
        .iter()
        .map(|(a, v)| ("one", a.as_str(), Some(i64::from(*v))))
        .collect();
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &values).unwrap();
    let mut edit = show_of(&["one"], one(effect), 0, &[]);
    edit.lists[0].cues = cues;
    edit
}

fn relative(seconds: i64, shape: Shape, moves: Moves) -> Effect {
    let mut effect = effect(Cycle::Time(seconds * S), Vec::new());
    effect.kind = Kind::Relative(Relative { shape, moves });
    effect
}

fn linear() -> Moves {
    Moves::Linear(BTreeMap::from([("dimmer".to_string(), NEW_SCALE)]))
}

const FOCUS: Moves = Moves::Focus {
    pan: NEW_SCALE,
    tilt: NEW_SCALE,
};

/// Values of unit "one" at a time.
fn values_of<const N: usize>(stage: &mut Stage, names: [&str; N], ms: i64) -> [u16; N] {
    stage.tick(ms * MS).unwrap();
    let Answer::Values { output, .. } = stage.ask(&Ask::Values, ms * MS).unwrap() else {
        panic!()
    };
    let values = output.to_values();
    names.map(|n| u16::try_from(values["one"][n]).unwrap())
}

#[test]
fn each_ready_made_shape_for_linear() {
    for (shape, expected) in [
        (Shape::sine(), [30000, 46384, 30000, 13616]),
        (Shape::triangle(), [30000, 46384, 30000, 13616]),
        (Shape::square_wave(), [46384, 46384, 13616, 13616]),
        (Shape::saw_up(), [13616, 21808, 30000, 38192]),
        (Shape::saw_down(), [46384, 38192, 30000, 21808]),
    ] {
        let effect = relative(4, shape.clone(), linear());
        let mut stage = playing(moving(effect, &[("dimmer", 30000)]));
        let seen = [0, 1000, 2000, 3000].map(|ms| values_of(&mut stage, ["dimmer"], ms)[0]);
        assert_eq!(seen, expected, "{shape:?}");
    }
    // At an eighth, which tells the sine from the triangle.
    for (shape, expected) in [(Shape::sine(), 41585), (Shape::triangle(), 38192)] {
        let mut stage = playing(moving(relative(4, shape, linear()), &[("dimmer", 30000)]));
        assert_eq!(values_of(&mut stage, ["dimmer"], 500), [expected]);
    }
}

#[test]
fn each_ready_made_shape_for_focus() {
    const LOW: u16 = 13616;
    const MID: u16 = 30000;
    const HIGH: u16 = 46384;
    // 0.7071 of the scale.
    const RIGHT: u16 = 41585;
    const LEFT: u16 = 18415;
    let quarters = [0, 1000, 2000, 3000];
    for (shape, times, expected) in [
        (
            Shape::circle(),
            quarters,
            [[MID, HIGH], [HIGH, MID], [MID, LOW], [LOW, MID]],
        ),
        (
            Shape::figure_eight(),
            [500, 1500, 2500, 3500],
            [[RIGHT, HIGH], [RIGHT, LOW], [LEFT, HIGH], [LEFT, LOW]],
        ),
        (
            Shape::square(),
            quarters,
            [[LOW, HIGH], [HIGH, HIGH], [HIGH, LOW], [LOW, LOW]],
        ),
        (
            Shape::line(),
            quarters,
            [[LOW, MID], [MID, MID], [HIGH, MID], [MID, MID]],
        ),
    ] {
        let effect = relative(4, shape.clone(), FOCUS);
        let mut stage = playing(moving(effect, &[("pan", MID), ("tilt", MID)]));
        let seen = times.map(|ms| values_of(&mut stage, ["pan", "tilt"], ms));
        assert_eq!(seen, expected, "{shape:?}");
    }
}

const CMY: [&str; 3] = ["cyan", "magenta", "yellow"];
const RED: [(&str, u16); 3] = [("cyan", 0), ("magenta", FULL), ("yellow", FULL)];

#[test]
fn the_ready_made_circle_for_colour() {
    let moves = Moves::Colour {
        hue: NEW_SCALE,
        saturation: NEW_SCALE,
    };
    let effect = relative(4, Shape::circle(), moves);
    let mut stage = playing(moving(effect, &RED));
    let seen = [0, 1000, 2000, 3000].map(|ms| values_of(&mut stage, CMY, ms));
    let expected = [
        // More saturation than there can be.
        [0, FULL, FULL],
        // A quarter round, towards green.
        [32769, 0, FULL],
        // A quarter less saturation.
        [0, 49151, 49151],
        [32769, FULL, 0],
    ];
    assert_eq!(seen, expected);
}

#[test]
fn red_goes_round_the_hues_and_back() {
    let at = |x| Point { x, y: 0 };
    let shape = Shape {
        points: vec![at(0), at(POINT_ONE)],
        smooth: false,
    };
    let moves = Moves::Colour {
        hue: FULL,
        saturation: NEW_SCALE,
    };
    let mut stage = playing(moving(relative(12, shape, moves), &RED));
    let [red, yellow, green] = [[0, FULL, FULL], [0, 0, FULL], [FULL, 0, FULL]];
    let [cyan, blue, magenta] = [[FULL, 0, 0], [FULL, FULL, 0], [0, FULL, 0]];
    let round = [
        red, yellow, green, cyan, blue, magenta, red, magenta, blue, cyan, green, yellow, red,
    ];
    for (s, expected) in (0..).zip(round) {
        let seen = values_of(&mut stage, CMY, s * 1000);
        let near = seen.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "at {s} s: {seen:?}, not {expected:?}");
    }
}

#[test]
fn a_shape_of_five_points() {
    let p = |x, y| Point { x, y };
    let points = vec![
        p(0, 0),
        p(10000, 0),
        p(5000, 10000),
        p(-5000, 10000),
        p(-10000, 0),
    ];
    let shape = |smooth| Shape {
        points: points.clone(),
        smooth,
    };
    let under = [("pan", 30000), ("tilt", 30000)];
    let mut stage = playing(moving(relative(5, shape(false), FOCUS), &under));
    for (ms, expected) in [
        (0, [30000, 30000]),
        (1000, [46384, 30000]),
        (2000, [38192, 46384]),
        (2500, [30000, 46384]),
        (3000, [21808, 46384]),
        (4000, [13616, 30000]),
        (4500, [21808, 30000]),
        (5000, [30000, 30000]),
    ] {
        assert_eq!(values_of(&mut stage, ["pan", "tilt"], ms), expected, "{ms}");
    }
    let mut stage = playing(moving(relative(5, shape(true), FOCUS), &under));
    assert_eq!(values_of(&mut stage, ["pan", "tilt"], 2000), [38192, 46384]);
    assert_eq!(values_of(&mut stage, ["pan", "tilt"], 3500), [15664, 38192]);
    // For linear, x is the time.
    let points = vec![
        p(-10000, 0),
        p(-5000, 10000),
        p(0, 10000),
        p(0, -10000),
        p(5000, 0),
    ];
    let shape = Shape {
        points,
        smooth: false,
    };
    let mut stage = playing(moving(relative(8, shape, linear()), &[("dimmer", 30000)]));
    for (ms, expected) in [
        (1000, 38192),
        (2000, 46384),
        (3999, 46384),
        (4000, 13616),
        (5000, 21808),
        (6000, 30000),
        (7000, 30000),
    ] {
        assert_eq!(values_of(&mut stage, ["dimmer"], ms), [expected], "{ms}");
    }
}

#[test]
fn moving_the_lamp_under_a_shape() {
    let effect = relative(4, Shape::circle(), FOCUS);
    let mut stage = playing(moving(effect, &[("pan", 30000), ("tilt", 30000)]));
    let names = ["pan", "tilt"];
    assert_eq!(values_of(&mut stage, names, 1000), [46384, 30000]);
    let moved = Edit {
        values: vec![("one".into(), "pan".into(), 10000)],
        ..Edit::default()
    };
    edit(&mut stage, moved, S).unwrap();
    assert_eq!(values_of(&mut stage, names, 1000), [26384, 30000]);
    assert_eq!(values_of(&mut stage, names, 3000), [0, 30000]);
    assert_eq!(values_of(&mut stage, names, 4000), [10000, 46384]);
}

#[test]
fn a_shape_stays_in_the_range() {
    let effect = relative(4, Shape::circle(), FOCUS);
    let mut stage = playing(moving(effect, &[("pan", 60000), ("tilt", 5000)]));
    let names = ["pan", "tilt"];
    assert_eq!(values_of(&mut stage, names, 1000), [FULL, 5000]);
    assert_eq!(values_of(&mut stage, names, 2000), [60000, 0]);
    assert_eq!(values_of(&mut stage, names, 3000), [43616, 5000]);
}

#[test]
fn relative_follows_the_order_and_the_places() {
    let effect = relative(4, Shape::saw_up(), linear());
    let mut stage = playing(row_show(2, effect.clone(), 30000));
    // The second is half a cycle behind, and does not move before its pass.
    for (ms, expected) in [(1000, [21808, 30000]), (3000, [38192, 21808])] {
        let seen = [0, 1].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS));
        assert_eq!(seen, expected, "at {ms}");
    }
    let mut solo = effect;
    solo.trail = Trail::Solo;
    let mut stage = playing(row_show(2, solo, 30000));
    // One that has had its turn stays where the shape ends.
    for (ms, expected) in [(1000, [21808, 30000]), (5000, [46384, 21808])] {
        let seen = [0, 1].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS));
        assert_eq!(seen, expected, "solo at {ms}");
    }
}

#[test]
fn steps_and_shapes_that_cannot_be_played_are_refused() {
    let good = || step(&["one"], [1000, 0, 0, 0], 1);
    let mut no_time = good();
    no_time.step_us = 0;
    let mut negative = good();
    negative.decay_us = -1;
    let mut long_name = good();
    long_name.units = BTreeSet::from(["a".repeat(201)]);
    let p = |x, y| Point { x, y };
    let of = |points| Shape {
        points,
        smooth: true,
    };
    let bad = [
        steps(1, Vec::new()),
        steps(1, vec![good(); MAX_STEPS + 1]),
        steps(1, vec![no_time]),
        steps(1, vec![negative]),
        steps(1, vec![long_name]),
        relative(1, of(vec![p(0, 0)]), FOCUS),
        relative(1, of(vec![p(0, 0); MAX_POINTS + 1]), FOCUS),
        relative(1, of(vec![p(0, 0), p(0, 10001)]), FOCUS),
        relative(1, of(vec![p(1, 0), p(0, 0)]), linear()),
        relative(1, Shape::sine(), Moves::Linear(BTreeMap::new())),
    ];
    let mut stage = playing(show(one(two()), 2000, &[]));
    for effect in bad {
        let edit_of = Edit {
            library: Some(one(effect.clone())),
            ..Edit::default()
        };
        assert!(edit(&mut stage, edit_of, S).is_err(), "{effect:?}");
    }
    // All points at one time is odd but can be played.
    let odd = relative(1, of(vec![p(0, 0); MAX_POINTS]), linear());
    let edit_of = Edit {
        library: Some(one(odd)),
        ..Edit::default()
    };
    assert!(edit(&mut stage, edit_of, S).is_ok());
    dimmer(&mut stage, 2 * S);
}

#[test]
fn a_shape_does_not_jump_in_any_order() {
    for order in [Order::Forward, Order::Bounce, Order::Random] {
        for trail in [
            Trail::Even,
            Trail::Percent(10),
            Trail::Percent(150),
            Trail::Solo,
        ] {
            let mut effect = relative(4, Shape::sine(), linear());
            (effect.order, effect.trail) = (order, trail);
            let mut stage = playing(row_show(4, effect, 30000));
            let mut last = [30000; 4];
            for ms in (0..60_000).step_by(20) {
                let seen = [0, 1, 2, 3].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS));
                for (seen, last) in seen.into_iter().zip(last) {
                    // Twice as fast as the sine goes at most.
                    assert!(
                        seen.abs_diff(last) <= 1100,
                        "{order:?} {trail:?} at {ms}: {last} to {seen}"
                    );
                }
                last = seen;
            }
        }
    }
}

#[test]
fn a_pass_with_less_than_a_cycle_goes_faster() {
    let mut effect = relative(4, Shape::saw_up(), linear());
    effect.order = Order::Bounce;
    let mut stage = playing(row_show(2, effect, 30000));
    // The second starts at 2 s and next at 4 s, so it goes twice as fast. The
    // first then waits where the shape ends.
    for (ms, expected) in [
        (1000, [21808, 30000]),
        (3000, [38192, 30000]),
        (3500, [42288, 38192]),
        (5000, [46384, 21808]),
    ] {
        let seen = [0, 1].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS));
        assert_eq!(seen, expected, "at {ms}");
    }
}

/// A plain pulse: 4 s, high in the first half.
fn channel() -> Channel {
    Channel {
        cycle: Cycle::Time(4 * S),
        speed_variance: 0,
        phase: 0,
        phase_variance: 0,
        moves: false,
        low: 10000,
        high: 40000,
        low_variance: 0,
        high_variance: 0,
        ratio: 50,
        ratio_variance: 0,
        attack: 0,
        decay: 0,
    }
}

fn channels<const N: usize>(all: [(&str, Channel); N]) -> Effect {
    let mut effect = effect(Cycle::Time(S), Vec::new());
    let named = all.map(|(a, c)| (a.to_string(), c));
    effect.kind = Kind::Random(BTreeMap::from(named));
    effect
}

fn pulse(change: impl FnOnce(&mut Channel)) -> Effect {
    let mut own = channel();
    change(&mut own);
    channels([("dimmer", own)])
}

/// Every variance at once.
fn all_vary(c: &mut Channel) {
    c.speed_variance = 100;
    c.phase = 90;
    c.phase_variance = 100;
    c.low_variance = 100;
    c.high_variance = 100;
    c.ratio_variance = 100;
    c.attack = 20;
    c.decay = 30;
}

/// How often [`trace`] looks, in ms.
const LOOK: i64 = 20;

/// The dimmers of the first `N` of the row over 80 s.
fn trace<const N: usize>(effect: Effect) -> [Vec<u16>; N] {
    let mut stage = playing(row_show(N, effect, 2000));
    let mut seen = [(); N].map(|()| Vec::new());
    for ms in (0..80_000).step_by(LOOK as usize) {
        for (n, seen) in seen.iter_mut().enumerate() {
            seen.push(dimmer_of(&mut stage, ROW[n], ms * MS));
        }
    }
    seen
}

/// When it goes up from the low of [`channel`], in ms.
fn rises(seen: &[u16]) -> Vec<i64> {
    let both = seen.windows(2).zip(1..);
    both.filter(|(w, _)| w[0] == 10000 && w[1] > 10000)
        .map(|(_, i)| i * LOOK)
        .collect()
}

/// How long each high is that starts and ends in the trace, in ms.
fn highs(seen: &[u16]) -> Vec<i64> {
    let ends = seen.windows(2).zip(1..);
    let ends: Vec<i64> = ends
        .filter(|(w, _)| w[0] > 10000 && w[1] == 10000)
        .map(|(_, i)| i * LOOK)
        .collect();
    rises(seen)
        .into_iter()
        .filter_map(|from| Some(ends.iter().find(|&&to| to > from)? - from))
        .collect()
}

/// The values of a trace, each once.
fn seen_in(seen: &[u16]) -> BTreeSet<u16> {
    seen.iter().copied().collect()
}

#[test]
fn random_without_variance_is_a_plain_pulse() {
    let [first, second] = trace(pulse(|_| {}));
    assert_eq!(first, second);
    for (i, &value) in first.iter().enumerate() {
        let high = i as i64 * LOOK % 4000 < 2000;
        assert_eq!(value, if high { 40000 } else { 10000 }, "look {i}");
    }

    let slopes = pulse(|c| (c.attack, c.ratio, c.decay) = (25, 25, 25));
    let mut stage = playing(show(one(slopes), 2000, &[]));
    check(
        &mut stage,
        &[
            (500, 25000),
            (1500, 40000),
            (2500, 25000),
            (3500, 10000),
            (4500, 25000),
        ],
    );

    // It waits at low for its first cycle.
    let mut stage = playing(show(one(pulse(|c| c.phase = 90)), 2000, &[]));
    check(
        &mut stage,
        &[(0, 10000), (999, 10000), (1000, 40000), (3000, 10000)],
    );
}

#[test]
fn random_speed_variance_gives_each_unit_a_rate_of_its_own() {
    let [first, second] = trace(pulse(|c| c.speed_variance = 100));
    let periods = [&first, &second].map(|seen| {
        assert_eq!(seen_in(seen), BTreeSet::from([10000, 40000]));
        let rises = rises(seen);
        let periods: Vec<i64> = rises.windows(2).map(|w| w[1] - w[0]).collect();
        // Half to twice the speed, and the same in each cycle.
        assert!(periods
            .iter()
            .all(|&p| (2000 - LOOK..=8000 + LOOK).contains(&p)));
        assert!(periods
            .iter()
            .all(|&p| p.abs_diff(periods[0]) <= LOOK as u64));
        periods[0]
    });
    assert!(periods[0].abs_diff(periods[1]) > 100, "{periods:?}");

    // On the beat it does nothing: 8 beats at 120 per minute are 4 s.
    let [first, second] = trace(pulse(|c| {
        c.speed_variance = 100;
        c.cycle = Cycle::Beats {
            beats: 800,
            master: 1,
        };
    }));
    let [plain] = trace(pulse(|_| {}));
    assert_eq!((&first, &second), (&plain, &plain));
}

#[test]
fn random_phase_variance_only_starts_later_and_never_jumps_or_doubles() {
    let [first, second] = trace(pulse(|c| c.phase_variance = 100));
    let later = [&first, &second].map(|seen| {
        // The one at 0 s may be there from the start of the trace.
        let rises: Vec<i64> = rises(seen).into_iter().filter(|&t| t >= 4000).collect();
        assert_eq!(rises.len(), 19, "{rises:?}");
        let later: Vec<i64> = rises.iter().zip(1..).map(|(t, k)| t - 4000 * k).collect();
        // Up to half a cycle later, never sooner.
        assert!(
            later.iter().all(|l| (0..=2000 + LOOK).contains(l)),
            "{later:?}"
        );
        assert!(
            later.iter().any(|l| l.abs_diff(later[0]) > 300),
            "{later:?}"
        );
        later
    });
    assert_ne!(later[0], later[1]);

    for seen in trace::<2>(pulse(|c| {
        c.phase_variance = 100;
        (c.attack, c.ratio, c.decay) = (25, 25, 25);
    })) {
        // Attack and decay of 1 s, at most twice as fast.
        let step = seen.windows(2).map(|w| w[0].abs_diff(w[1])).max();
        assert!(step <= Some(1201), "{step:?}");
        assert!((19..=20).contains(&rises(&seen).len()));
    }
}

#[test]
fn random_low_and_high_variance_go_one_way_each() {
    let low = trace::<2>(pulse(|c| c.low_variance = 100));
    let high = trace::<2>(pulse(|c| c.high_variance = 100));
    for seen in &low {
        // The high stays, and the low is anywhere above its own.
        assert!(seen.iter().step_by(200).all(|&v| v == 40000));
        assert!(seen.iter().all(|&v| (10000..=40000).contains(&v)));
        assert!(seen_in(seen).len() > 10);
    }
    for seen in &high {
        let lows = seen.iter().skip(150).step_by(200);
        assert!(lows.clone().all(|&v| v == 10000));
        assert!(seen.iter().all(|&v| (10000..=40000).contains(&v)));
        assert!(seen_in(seen).len() > 10);
    }
    assert_ne!(low[0], low[1]);
    assert_ne!(high[0], high[1]);
    // Two cycles of one unit.
    assert_ne!(low[0][150], low[0][350]);
    assert_ne!(high[0][50], high[0][250]);
}

#[test]
fn random_ratio_variance_changes_how_long_it_is_high() {
    let [first, second] = trace(pulse(|c| c.ratio_variance = 50));
    for seen in [&first, &second] {
        assert_eq!(seen_in(seen), BTreeSet::from([10000, 40000]));
        assert!(rises(seen).iter().all(|t| t % 4000 == 0));
        let highs = highs(seen);
        // Half as long to half as long again.
        assert!(highs
            .iter()
            .all(|h| (1000 - LOOK..=3000 + LOOK).contains(h)));
        assert!(
            highs.iter().any(|h| h.abs_diff(highs[0]) > 200),
            "{highs:?}"
        );
    }
    assert_ne!(first, second);
}

#[test]
fn random_is_the_same_with_the_same_seed_only() {
    let effect = pulse(all_vary);
    let mut other = effect.clone();
    other.seed = Seed::Number(8);
    let first = trace::<2>(effect.clone());
    assert_eq!(first, trace::<2>(effect));
    assert_ne!(first, trace::<2>(other));
}

#[test]
fn random_never_leaves_low_and_high() {
    for seen in trace::<7>(pulse(all_vary)) {
        assert!(seen.iter().all(|v| (10000..=40000).contains(v)));
    }
    // Movements are around the background of 2000, and kept within the range.
    let moving = pulse(|c| {
        all_vary(c);
        c.moves = true;
        (c.low, c.high) = (-5000, 3000);
    });
    for seen in trace::<7>(moving) {
        assert!(seen.iter().all(|v| (0..=5000).contains(v)));
    }
}

#[test]
fn random_channels_have_their_own_speed_and_movements_on_pan_and_tilt() {
    let fast = Channel {
        cycle: Cycle::Time(2 * S),
        moves: true,
        low: -1000,
        high: 2000,
        ..channel()
    };
    let slow = Channel {
        cycle: Cycle::Time(8 * S),
        ..fast
    };
    let effect = channels([("pan", fast), ("tilt", slow), ("dimmer", channel())]);
    let under = [("dimmer", 0), ("pan", 30000), ("tilt", 65000)];
    let mut stage = playing(moving(effect, &under));
    for (ms, expected) in [
        (500, [40000, 32000, 65535]),
        (1500, [40000, 29000, 65535]),
        (2500, [10000, 32000, 65535]),
        (3500, [10000, 29000, 65535]),
        (4500, [40000, 32000, 64000]),
    ] {
        let seen = values_of(&mut stage, ["dimmer", "pan", "tilt"], ms);
        assert_eq!(seen, expected, "at {ms}");
    }
}

#[test]
fn random_follows_the_rate_of_the_unit_the_run_and_the_groups() {
    let twice = [("one", "speed", 20000)];
    let mut stage = playing(show(one(pulse(|_| {})), 2000, &twice));
    check(&mut stage, &[(500, 40000), (1500, 10000), (2500, 40000)]);

    let mut effect = pulse(|_| {});
    effect.run = Run::Cycles(2);
    let mut stage = playing(show(one(effect), 2000, &[]));
    check(&mut stage, &[(4500, 40000), (7999, 10000), (8000, 2000)]);

    let mut effect = pulse(all_vary);
    effect.grouping = Grouping::Of(2);
    let [a, b, c, d] = trace(effect);
    assert_eq!((&a, &b), (&c, &d));
    assert_ne!(a, b);
}

#[test]
fn random_changes_count_at_once() {
    let mut stage = playing(show(one(pulse(|_| {})), 2000, &[]));
    check(&mut stage, &[(1000, 40000)]);
    let change = |change: fn(&mut Channel)| Edit {
        library: Some(one(pulse(change))),
        ..Edit::default()
    };
    edit(&mut stage, change(|c| c.high = 50000), S).unwrap();
    check(&mut stage, &[(1000, 50000)]);
    // Another speed goes on from the same place, a quarter of the way.
    edit(&mut stage, change(|c| c.cycle = Cycle::Time(8 * S)), S).unwrap();
    check(&mut stage, &[(1000, 40000), (2900, 40000), (3100, 10000)]);
}

#[test]
fn another_stage_goes_on_with_random() {
    let slow = Channel {
        cycle: Cycle::Time(7 * S),
        ..channel()
    };
    let mut effect = pulse(all_vary);
    let Kind::Random(all) = &mut effect.kind else {
        panic!()
    };
    all.insert("zoom".into(), slow);
    effect.seed = Seed::New;
    let mut stage = Stage::new().unwrap();
    edit(&mut stage, row_show(3, effect, 2000), 0).unwrap();
    act(&mut stage, Do::Go, 3 * S).unwrap();
    stage.tick(3 * S).unwrap();
    stage.tick(5 * S).unwrap();
    let show = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut next = Stage::new().unwrap();
    next.act(Do::Edit(Box::new(decode(&show).unwrap())), 0)
        .unwrap();
    next.resume(decode(&live).unwrap()).unwrap();
    for ms in (5000..40_000).step_by(700) {
        for unit in &ROW[..3] {
            let expected = dimmer_of(&mut stage, unit, ms * MS);
            assert_eq!(dimmer_of(&mut next, unit, ms * MS), expected, "at {ms}");
        }
    }
}

#[test]
fn random_that_cannot_be_played_is_refused() {
    let bad: [fn(&mut Channel); 10] = [
        |c| c.cycle = Cycle::Time(0),
        |c| c.speed_variance = 101,
        |c| c.phase = 361,
        |c| c.low = -1,
        |c| c.high = 65536,
        |c| c.low = 40001,
        |c| c.ratio = 101,
        |c| c.attack = 101,
        |c| (c.attack, c.decay) = (60, 41),
        |c| (c.moves, c.low) = (true, -65536),
    ];
    let library = |effect| lumora_engine::library::check(&one(effect));
    assert!(library(pulse(all_vary)).is_ok());
    for change in bad {
        assert!(library(pulse(change)).is_err());
    }
    assert!(library(channels([])).is_err());
    assert!(library(channels([("", channel())])).is_err());
}

/// A linear frame of full size for the dimmer. Its start and fade are in
/// [`FRAME_ONE`].
fn frame(start: u16, fade: u16, value: Option<u16>) -> Frame {
    Frame {
        start,
        fade,
        curve: Curve::Linear,
        size: 100,
        levels: value
            .map(|v| ("dimmer".to_string(), Level::Value(v)))
            .into_iter()
            .collect(),
    }
}

fn keyed(seconds: i64, frames: Vec<Frame>) -> Effect {
    let mut effect = effect(Cycle::Time(seconds * S), Vec::new());
    effect.kind = Kind::Frames(frames.into());
    effect
}

fn playing_frames(seconds: i64, frames: Vec<Frame>) -> Stage {
    playing(show(one(keyed(seconds, frames)), 2000, &[]))
}

#[test]
fn each_curve_of_a_frame_at_its_start_middle_and_end() {
    // At 2000, 2250, 2500, 3000 and 3500 ms: a quarter tells ease-in-out from
    // linear.
    for (curve, expected) in [
        (Curve::Linear, [10000, 20000, 30000, 50000, 50000]),
        (Curve::EaseIn, [10000, 12500, 20000, 50000, 50000]),
        (Curve::EaseOut, [10000, 27500, 40000, 50000, 50000]),
        (Curve::EaseInOut, [10000, 15000, 30000, 50000, 50000]),
        (Curve::Snap, [10000, 10000, 10000, 50000, 50000]),
        (Curve::Bounce, [10000, 28907, 40625, 50000, 50000]),
    ] {
        let mut second = frame(5000, 5000, Some(50000));
        second.curve = curve;
        let mut stage = playing_frames(4, vec![frame(0, 0, Some(10000)), second]);
        for (ms, value) in [2000, 2250, 2500, 3000, 3500].into_iter().zip(expected) {
            assert_eq!(dimmer(&mut stage, ms * MS), value, "{curve:?} at {ms} ms");
        }
    }
}

#[test]
fn a_bounce_comes_back_three_times() {
    let at =
        |part: i64, of: i64| fade_value(0, 44000, part, 0, of, of, Curve::Bounce).expect("a fade");
    // It touches the end at 4, 8 and 10 of 11 parts, and is lowest between.
    let seen: Vec<u16> = [0, 4, 6, 8, 9, 10, 11].map(|p| at(p, 11)).into();
    assert_eq!(seen, [0, 44000, 33000, 44000, 41250, 44000, 44000]);
    assert!(at(21, 22) < 44000);
    // Down too, and with times that are as long as can be.
    let down = fade_value(44000, 0, 6, 0, 11, 11, Curve::Bounce);
    assert_eq!(down, Ok(11000));
    assert_eq!(at(i64::MAX / 2, i64::MAX), at(1, 2));
    assert_eq!(Curve::Bounce.name(), "bounce");
}

#[test]
fn frames_fade_within_their_own_time_and_hold_and_the_first_follows_the_last() {
    // The second has 3 s of its own, half of which it fades for.
    let frames = vec![frame(0, 10000, Some(10000)), frame(2500, 5000, Some(50000))];
    let mut stage = playing_frames(4, frames);
    check(
        &mut stage,
        &[
            // The first turn starts where the light is.
            (0, 2000),
            (500, 6000),
            (1000, 10000),
            (1750, 30000),
            (2500, 50000),
            (3999, 50000),
            // The way back to the first frame.
            (4000, 50000),
            (4500, 30000),
            (5000, 10000),
            (400_500, 30000),
        ],
    );
}

#[test]
fn one_frame_fades_to_its_values_and_stays() {
    let mut stage = playing_frames(4, vec![frame(0, 5000, Some(40000))]);
    check(
        &mut stage,
        &[
            (0, 2000),
            (1000, 21000),
            (2000, 40000),
            (4000, 40000),
            (5000, 40000),
            (401_000, 40000),
        ],
    );
}

#[test]
fn a_value_that_a_frame_does_not_have_stays() {
    // Frames of 1 s. Only the second and fourth have a dimmer, and they fade
    // for their own time, not until the next one that has it.
    let frames = vec![
        frame(0, 10000, None),
        frame(2500, 10000, Some(10000)),
        frame(5000, 10000, None),
        frame(7500, 10000, Some(50000)),
    ];
    let mut stage = playing_frames(4, frames);
    check(
        &mut stage,
        &[
            (500, 2000),
            (1500, 6000),
            (2000, 10000),
            (2999, 10000),
            (3500, 30000),
            (4000, 50000),
            (4999, 50000),
            (5500, 30000),
            (6500, 10000),
        ],
    );
}

#[test]
fn the_size_of_a_frame_is_how_far_it_goes_from_what_is_under() {
    let mut half = frame(0, 0, Some(42000));
    half.size = 50;
    let mut none = frame(5000, 0, Some(42000));
    none.size = 0;
    let library = one(keyed(4, vec![half, none]));
    let mut stage = playing(show(library.clone(), 2000, &[]));
    check(&mut stage, &[(1000, 22000), (3000, 2000), (5000, 22000)]);
    // And the size of the effect on top of it.
    let halved = [("one", "amount", 32768)];
    let mut stage = playing(show(library, 2000, &halved));
    check(&mut stage, &[(1000, 12000)]);
}

#[test]
fn frames_on_two_speed_masters() {
    // 4 beats: 2 s at 120 per minute, 1 s at 240.
    let mut effect = keyed(
        1,
        vec![frame(0, 5000, Some(10000)), frame(5000, 5000, Some(50000))],
    );
    effect.cycle = Cycle::Beats {
        beats: 400,
        master: 2,
    };
    let own = [("two", "master", 3)];
    let mut stage = playing(show(one(effect), 2000, &own));
    act(&mut stage, Do::SpeedMaster(3, Rhythm::Tempo(24000)), 0).unwrap();
    for (ms, first, second) in [
        (2250, 30000, 10000),
        (3000, 10000, 50000),
        (3125, 20000, 30000),
    ] {
        assert_eq!(dimmer_of(&mut stage, "one", ms * MS), first, "at {ms}");
        assert_eq!(dimmer_of(&mut stage, "two", ms * MS), second, "at {ms}");
    }
}

#[test]
fn a_backup_takes_over_in_the_middle_of_a_frame() {
    // One from before key frames is not let in.
    const { assert!(VERSION > 45) };
    let mut second = frame(5000, 10000, Some(40000));
    second.curve = Curve::EaseIn;
    second.size = 50;
    let frames = vec![frame(0, 5000, Some(10000)), second];
    let mut stage = playing_frames(2, frames);
    // In the way back to the first frame, from 21000 to 10000.
    check(&mut stage, &[(2250, 15500)]);

    let show = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut next = Stage::new().unwrap();
    next.act(Do::Edit(Box::new(decode(&show).unwrap())), 0)
        .unwrap();
    next.resume(decode(&live).unwrap()).unwrap();
    let after = [(2250, 15500), (2500, 10000), (3500, 12750), (4250, 15500)];
    check(&mut next, &after);
    check(&mut stage, &after);
}

/// Key frames go by the order, grouping, trail and run as actions do.
#[test]
fn frames_go_as_actions_with_the_same_times() {
    let actions = vec![
        action(500, 500, Some(Level::Value(40000))),
        action(1500, 1500, Some(Level::Value(10000))),
    ];
    let frames = vec![frame(0, 5000, Some(40000)), frame(2500, 5000, Some(10000))];
    for (order, trail, grouping, run) in [
        (Order::Forward, Trail::Even, Grouping::Spread, Run::On),
        (Order::Reverse, Trail::Percent(10), Grouping::Of(2), Run::On),
        (Order::Bounce, Trail::Even, Grouping::Spread, Run::Cycles(3)),
        (Order::Random, Trail::Even, Grouping::Spread, Run::On),
        (
            Order::Forward,
            Trail::Solo,
            Grouping::Spread,
            Run::Time(9 * S),
        ),
    ] {
        let [mut old, mut new] = [
            effect(Cycle::Time(4 * S), actions.clone()),
            keyed(4, frames.clone()),
        ]
        .map(|mut effect| {
            (effect.order, effect.trail) = (order, trail);
            (effect.grouping, effect.run) = (grouping, run);
            row(4, effect)
        });
        for ms in (0..20_000).step_by(250) {
            for unit in &ROW[..4] {
                let expected = dimmer_of(&mut old, unit, ms * MS);
                let found = dimmer_of(&mut new, unit, ms * MS);
                assert_eq!(found, expected, "{order:?} {trail:?} {unit} at {ms}");
            }
        }
    }
}

#[test]
fn an_older_show_gives_the_same_light() {
    // As it was written before there were key frames.
    let line = concat!(
        r#"{"1":{"cycle":{"Time":4000000},"seed":{"Number":7},"kind":{"Absolute":["#,
        r#"{"fade_us":1000000,"dwell_us":1000000,"step_us":null,"levels":{"dimmer":{"Value":40000}}},"#,
        r#"{"fade_us":2000000,"dwell_us":0,"step_us":null,"levels":{"dimmer":{"Value":10000}}}]}}}"#,
    );
    let library: Library = decode(line).unwrap();
    let mut stage = playing(show(library, 2000, &[]));
    check(
        &mut stage,
        &[
            (0, 2000),
            (333, 14654),
            (1000, 40000),
            (2777, 28345),
            (4000, 10000),
            (4333, 19990),
            (7001, 24985),
        ],
    );
}

#[test]
fn frames_that_cannot_be_played_are_refused() {
    let library = |frames| lumora_engine::library::check(&one(keyed(4, frames)));
    let many = |n: usize| (0..n as u16).map(|i| frame(i, 0, None)).collect();
    assert!(library(many(1)).is_ok());
    assert!(library(many(MAX_FRAMES)).is_ok());
    let last = vec![frame(0, FRAME_ONE, None), frame(FRAME_ONE - 1, 0, None)];
    assert!(library(last).is_ok());
    let mut large = frame(0, 0, None);
    large.size = 101;
    let mut nameless = frame(0, 0, None);
    nameless.levels.insert(String::new(), Level::Value(1));
    for bad in [
        Vec::new(),
        many(MAX_FRAMES + 1),
        vec![frame(1, 0, None)],
        vec![frame(0, 0, None), frame(0, 0, None)],
        vec![frame(0, 0, None), frame(2, 0, None), frame(1, 0, None)],
        vec![frame(0, 0, None), frame(FRAME_ONE, 0, None)],
        vec![frame(0, FRAME_ONE + 1, None)],
        vec![large],
        vec![nameless],
    ] {
        assert!(library(bad.clone()).is_err(), "{bad:?}");
    }
}

/// A layer that is at `low` in the first half of its round and at 50000 in the
/// second, without fades.
fn square(attribute: &str, low: u16, cycle: Option<Cycle>) -> Layer {
    let at = |start, value| {
        let mut frame = frame(start, 0, None);
        let level = Level::Value(value);
        frame.levels.insert(attribute.to_string(), level);
        frame
    };
    Layer {
        frames: vec![at(0, low), at(5000, 50000)],
        cycle,
        ..Layer::default()
    }
}

fn layered(seconds: i64, layers: Vec<Layer>) -> Effect {
    let mut effect = keyed(seconds, Vec::new());
    effect.kind = Kind::Frames(Keys {
        layers,
        overlap: 100,
    });
    effect
}

/// Unit "one" with 2000 on its dimmer, 3000 on pan and 4000 on tilt under the
/// effect.
fn three(effect: Effect) -> Stage {
    playing(moving(
        effect,
        &[("dimmer", 2000), ("pan", 3000), ("tilt", 4000)],
    ))
}

const THREE: [&str; 3] = ["dimmer", "pan", "tilt"];

#[test]
fn three_layers_with_1_4_and_16_beats_run_at_once() {
    let beats = |beats: u16| {
        Some(Cycle::Beats {
            beats: beats * 100,
            master: 1,
        })
    };
    let mut effect = layered(
        1,
        vec![
            square("dimmer", 10000, beats(1)),
            square("pan", 20000, beats(4)),
            square("tilt", 30000, None),
        ],
    );
    // A layer without a cycle of its own goes by that of the effect.
    effect.cycle = beats(16).unwrap();
    let mut stage = three(effect);
    act(&mut stage, Do::SpeedMaster(1, Rhythm::Tempo(12000)), 0).unwrap();
    // A beat is 500 ms.
    for (ms, expected) in [
        (100, [10000, 20000, 30000]),
        (350, [50000, 20000, 30000]),
        (600, [10000, 20000, 30000]),
        (1100, [10000, 50000, 30000]),
        (2100, [10000, 20000, 30000]),
        (3900, [50000, 50000, 30000]),
        (4100, [10000, 20000, 50000]),
        (8100, [10000, 20000, 30000]),
    ] {
        assert_eq!(values_of(&mut stage, THREE, ms), expected, "at {ms}");
    }
}

#[test]
fn the_offset_of_a_layer_starts_its_rounds_later() {
    for (offset, late) in [(0, 0), (90, 1000), (270, 3000), (360, 4000)] {
        let mut shifted = square("pan", 20000, None);
        shifted.offset = offset;
        let mut stage = three(layered(4, vec![square("dimmer", 10000, None), shifted]));
        // The other one has no offset.
        assert_eq!(values_of(&mut stage, ["dimmer"], 100), [10000]);
        for (ms, expected) in [(100, 20000), (2100, 50000), (4100, 20000), (6100, 50000)] {
            if late > 0 {
                // Before its first round it is where it would be without.
                let [before] = values_of(&mut stage, ["pan"], late - 100);
                assert_eq!(before, 3000, "offset {offset}");
            }
            let [seen] = values_of(&mut stage, ["pan"], ms + late);
            assert_eq!(seen, expected, "offset {offset} at {ms}");
        }
    }
}

#[test]
fn the_offset_works_with_solo_and_an_order_that_changes() {
    for (order, trail) in [
        (Order::Bounce, Trail::Percent(0)),
        (Order::Forward, Trail::Solo),
    ] {
        let mut layer = square("dimmer", 10000, None);
        layer.offset = 90;
        let mut effect = layered(4, vec![layer]);
        (effect.order, effect.trail) = (order, trail);
        let mut stage = row(1, effect);
        for (ms, expected) in [
            (900, 0),
            (1100, 10000),
            (2900, 10000),
            (3100, 50000),
            (5100, 10000),
        ] {
            let seen = dimmer_of(&mut stage, ROW[0], ms * MS);
            assert_eq!(seen, expected, "{order:?} {trail:?} at {ms}");
        }
    }
}

#[test]
fn a_layer_that_has_ended_holds_nothing_while_others_go_on() {
    for (order, trail) in [
        (Order::Forward, Trail::Even),
        (Order::Bounce, Trail::Even),
        (Order::Forward, Trail::Solo),
    ] {
        let mut once = square("dimmer", 10000, None);
        once.rounds = 1;
        let mut twice = square("pan", 20000, Some(Cycle::Time(2 * S)));
        twice.rounds = 3;
        let on = square("tilt", 30000, None);
        let mut effect = layered(4, vec![once, twice, on]);
        (effect.order, effect.trail) = (order, trail);
        let mut stage = three(effect);
        for (ms, expected) in [
            (100, [10000, 20000, 30000]),
            (3900, [50000, 50000, 50000]),
            (4100, [2000, 20000, 30000]),
            (5900, [2000, 50000, 30000]),
            (6100, [2000, 3000, 50000]),
            (40_100, [2000, 3000, 30000]),
        ] {
            let seen = values_of(&mut stage, THREE, ms);
            assert_eq!(seen, expected, "{order:?} {trail:?} at {ms}");
        }
    }
}

#[test]
fn the_run_of_the_effect_counts_for_all_layers() {
    for (run, rounds, end) in [
        (Run::Cycles(1), 2, 4000),
        (Run::Cycles(3), 1, 4000),
        (Run::Time(2 * S), 0, 2000),
    ] {
        let mut layer = square("dimmer", 10000, None);
        layer.rounds = rounds;
        let mut effect = layered(4, vec![layer]);
        effect.run = run;
        let mut stage = three(effect);
        assert_ne!(values_of(&mut stage, ["dimmer"], end - 100), [2000]);
        assert_eq!(values_of(&mut stage, ["dimmer"], end + 100), [2000]);
    }
}

#[test]
fn rounds_on_the_beat_are_counted_from_the_start_of_the_effect() {
    let mut layer = square("dimmer", 10000, None);
    layer.rounds = 1;
    let mut effect = layered(1, vec![layer]);
    effect.cycle = Cycle::Beats {
        beats: 400,
        master: 1,
    };
    let mut stage = Stage::new().unwrap();
    edit(&mut stage, show(one(effect), 2000, &[]), 0).unwrap();
    act(&mut stage, Do::SpeedMaster(1, Rhythm::Tempo(12000)), 0).unwrap();
    // In the middle of a round of the beat, which is 2 s.
    act(&mut stage, Do::Go, 3 * S).unwrap();
    check(&mut stage, &[(3100, 10000), (4900, 50000), (5100, 2000)]);
}

#[test]
fn of_two_layers_with_an_attribute_the_later_one_wins() {
    let first = square("dimmer", 10000, None);
    let mut second = square("dimmer", 20000, Some(Cycle::Time(2 * S)));
    second.rounds = 2;
    let mut stage = three(layered(8, vec![first.clone(), second]));
    for (ms, expected) in [
        (100, 20000),
        (1100, 50000),
        (2100, 20000),
        (3900, 50000),
        // It has ended, and the first one does not come back.
        (4100, 2000),
        (9000, 2000),
    ] {
        assert_eq!(values_of(&mut stage, ["dimmer"], ms), [expected], "at {ms}");
    }
    // A later one that has a level for another unit only is not for this one.
    let mut other = square("dimmer", 20000, Some(Cycle::Time(2 * S)));
    for frame in &mut other.frames {
        let units = BTreeMap::from([("two".to_string(), 60000)]);
        let level = Level::Units(Arc::new(units));
        frame.levels.insert("dimmer".into(), level);
    }
    let mut effect = layered(8, vec![first, other]);
    effect.trail = Trail::Percent(0);
    let mut stage = playing(show(one(effect), 2000, &[]));
    for (ms, first, second) in [(100, 10000, 60000), (4100, 50000, 60000)] {
        assert_eq!(dimmer_of(&mut stage, "one", ms * MS), first, "at {ms}");
        assert_eq!(dimmer_of(&mut stage, "two", ms * MS), second, "at {ms}");
    }
}

/// Two frames of 2 s each, that fade to 10000 and 50000 for this much of
/// their time, over 0.
fn shared(fade: u16, overlap: u8, order: Order) -> Effect {
    let mut effect = keyed(4, Vec::new());
    let frames = vec![frame(0, fade, Some(10000)), frame(5000, fade, Some(50000))];
    effect.kind = Kind::Frames(Keys {
        overlap,
        ..frames.into()
    });
    (effect.order, effect.trail) = (order, Trail::Percent(0));
    effect
}

/// Where the fixture at this place of `count` is, `ms` after the start.
fn in_turn(ms: i64, fade: u16, overlap: u8, place: usize, count: usize) -> f64 {
    let apart = 1.0 - f64::from(overlap) / 100.0;
    let each = 2000.0 / (1.0 + (count - 1) as f64 * apart);
    let mut value = 0.0;
    for n in 0..=ms / 2000 {
        let to = if n % 2 == 0 { 10000.0 } else { 50000.0 };
        let since = (ms - 2000 * n) as f64 - place as f64 * each * apart;
        if since < 0.0 {
            break;
        }
        let fade = each * f64::from(fade) / f64::from(FRAME_ONE);
        value += (to - value) * (since / fade).min(1.0);
    }
    value
}

#[test]
fn overlap_shares_the_time_of_a_frame_between_the_fixtures() {
    for fade in [FRAME_ONE, 5000] {
        for overlap in [0, 50, 100] {
            for count in [1, 2, 6] {
                let mut stage = row(count, shared(fade, overlap, Order::Forward));
                for ms in (0..12_000).step_by(130) {
                    for (place, unit) in ROW[..count].iter().enumerate() {
                        let expected = in_turn(ms, fade, overlap, place, count);
                        let seen = f64::from(dimmer_of(&mut stage, unit, ms * MS));
                        assert!(
                            (seen - expected).abs() <= 1.0,
                            "{fade} {overlap} {count} {place} at {ms}: {seen} {expected}"
                        );
                    }
                }
            }
        }
    }
    // At 0 each has finished before the next begins, at 50 it rolls.
    let at = |overlap, ms| {
        let mut stage = row(2, shared(FRAME_ONE, overlap, Order::Forward));
        [0, 1].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS))
    };
    assert_eq!(at(100, 1000), [5000, 5000]);
    assert_eq!(at(0, 500), [5000, 0]);
    assert_eq!(at(0, 1000), [10000, 0]);
    assert_eq!(at(0, 1500), [10000, 5000]);
    assert_eq!(at(50, 1000), [7500, 2500]);
}

#[test]
fn the_order_and_groups_say_which_fixture_has_which_part() {
    // In the middle of the first and second half of a frame, in rounds 1 and 2.
    let seen = |effect: Effect| {
        let mut stage = row(2, effect);
        [4500, 5500, 8500, 9500].map(|ms| [0, 1].map(|n| dimmer_of(&mut stage, ROW[n], ms * MS)))
    };
    let first = [[30000, 50000], [10000, 30000]];
    let last = [[50000, 30000], [30000, 10000]];
    let forward = seen(shared(FRAME_ONE, 0, Order::Forward));
    assert_eq!(forward, [first[0], first[1], first[0], first[1]]);
    let reverse = seen(shared(FRAME_ONE, 0, Order::Reverse));
    assert_eq!(reverse, [last[0], last[1], last[0], last[1]]);
    // Bounce: the second round goes back, and the third forward.
    let bounce = seen(shared(FRAME_ONE, 0, Order::Bounce));
    assert_eq!(bounce[..2], last);
    assert_eq!(bounce[2..], first);

    // Solo has one group at a time, which has all of the time.
    let solo = |overlap| {
        let mut effect = shared(FRAME_ONE, overlap, Order::Forward);
        effect.trail = Trail::Solo;
        seen(effect)
    };
    assert_eq!(solo(0), solo(100));

    // Two groups of four fixtures have a half each.
    let mut effect = shared(FRAME_ONE, 0, Order::Forward);
    effect.grouping = Grouping::Of(2);
    let mut stage = row(4, effect);
    let found = [0, 1, 2, 3].map(|n| dimmer_of(&mut stage, ROW[n], 500 * MS));
    assert_eq!(found, [5000, 0, 5000, 0]);
}

/// A pass that a changing order cuts short leaves the light where the next
/// one goes on from, with the place that the group had in that pass.
#[test]
fn overlap_goes_on_from_earlier_rounds_of_a_changing_order() {
    let mut effect = shared(FRAME_ONE, 0, Order::Bounce);
    effect.trail = Trail::Percent(30);
    let mut stage = row(3, effect);
    let mut last = [0; 3];
    for ms in (0..40_000).step_by(10) {
        for (n, last) in last.iter_mut().enumerate() {
            let seen = dimmer_of(&mut stage, ROW[n], ms * MS);
            // The fastest fade is 40000 in two thirds of a second.
            let step = i32::from(seen) - i32::from(*last);
            assert!(step.abs() <= 700, "{n} jumps {step} at {ms}");
            *last = seen;
        }
    }
}

#[test]
fn a_backup_takes_over_layers_with_rounds_and_overlap() {
    let mut once = square("dimmer", 10000, Some(Cycle::Time(2 * S)));
    once.rounds = 3;
    once.offset = 45;
    let mut effect = layered(4, vec![once]);
    let Kind::Frames(keys) = &mut effect.kind else {
        panic!()
    };
    keys.overlap = 0;
    let mut stage = row(2, effect);
    let at = |stage: &mut Stage, ms: i64| [0, 1].map(|n| dimmer_of(stage, ROW[n], ms * MS));
    at(&mut stage, 1500);
    let show = encode(&stage.loaded().edit()).unwrap();
    let live = encode(&stage.keep()).unwrap();
    let mut next = Stage::new().unwrap();
    next.act(Do::Edit(Box::new(decode(&show).unwrap())), 0)
        .unwrap();
    next.resume(decode(&live).unwrap()).unwrap();
    for ms in (1500..9000).step_by(250) {
        assert_eq!(at(&mut next, ms), at(&mut stage, ms), "at {ms}");
    }
}

#[test]
fn two_hundred_fixtures_with_8_layers_are_made_in_the_time_of_a_frame() {
    const ATTRIBUTES: [&str; 8] = [
        "dimmer", "pan", "tilt", "zoom", "focus", "cyan", "magenta", "yellow",
    ];
    let layers = ATTRIBUTES.map(|a| {
        let mut layer = square(a, 10000, None);
        // Frames that fade.
        layer.frames = (0..8)
            .map(|n| {
                let mut next = frame(n * 1250, 10000, None);
                next.curve = Curve::EaseInOut;
                next.levels.insert(a.into(), Level::Value(1000 + 1000 * n));
                next
            })
            .collect();
        layer
    });
    let mut effect = layered(4, layers.into());
    let Kind::Frames(keys) = &mut effect.kind else {
        panic!()
    };
    keys.overlap = 50;
    effect.order = Order::Bounce;
    let ids: Vec<String> = (0..200).map(|n| format!("u{n}")).collect();
    let mut values = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        for attribute in ATTRIBUTES {
            for (name, value) in [
                ("effect", 1),
                ("form", Form::Library.code()),
                ("amount", FULL),
                ("speed", 10000),
                ("steps", 200),
                ("phase", n as u16),
            ] {
                let name = format!("{attribute}.{name}");
                values.push((id.as_str(), name, Some(i64::from(value))));
            }
        }
    }
    let values: Vec<_> = values
        .iter()
        .map(|(u, a, v)| (*u, a.as_str(), *v))
        .collect();
    let mut cues = CueList::new();
    cues.add_cue("a", "1", &values).unwrap();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut show = show_of(&[], one(effect), 0, &[]);
    show.patch.as_mut().unwrap().units = (0..)
        .zip(&ids)
        .map(|(n, id)| {
            let unit = Unit {
                fixture: id.to_string(),
                kind: "ltx".into(),
                universe: 1 + n / 8,
                address: 1 + 60 * (n % 8),
                more: Vec::new(),
            };
            (n + 1, unit)
        })
        .collect();
    show.lists[0].cues = cues;
    let mut stage = playing(show);
    let mut times: Vec<_> = (0..41)
        .map(|n| {
            let start = std::time::Instant::now();
            stage.tick(10 * S + n * 25 * MS).unwrap();
            start.elapsed()
        })
        .collect();
    // All of them play it.
    let Answer::Values { output, .. } = stage.ask(&Ask::Values, 11 * S).unwrap() else {
        panic!()
    };
    let output = output.to_values();
    for id in ids {
        assert!(ATTRIBUTES.iter().all(|&a| output[id][a] > 0), "{id}");
    }
    // The middle one, so that other work on the computer does not count.
    times.sort();
    println!("200 fixtures with 8 layers: {:?}", times[20]);
    assert!(times[20].as_millis() < 25, "{:?}", times[20]);
}

#[test]
fn key_frames_of_before_layers_are_read_and_written_as_they_were() {
    let line = concat!(
        r#"{"1":{"cycle":{"Time":4000000},"seed":{"Number":7},"order":"Forward","run":"On","#,
        r#""grouping":"Spread","trail":"Even","kind":{"Frames":["#,
        r#"{"start":0,"fade":5000,"curve":"Linear","size":100,"levels":{"dimmer":{"Value":40000}}},"#,
        r#"{"start":5000,"fade":10000,"curve":"EaseIn","size":50,"levels":{"dimmer":{"Value":10000}}}"#,
        r#"]}}}"#,
    );
    let library: Library = decode(line).unwrap();
    assert_eq!(encode(&library).unwrap().trim_end(), line);
    let mut stage = playing(show(library, 2000, &[]));
    // As LUM-322 played it.
    check(
        &mut stage,
        &[
            (0, 2000),
            (500, 21000),
            (1000, 40000),
            (2000, 40000),
            (3000, 31500),
            (3999, 6034),
            (4500, 23000),
        ],
    );
}

#[test]
fn layers_and_overlap_are_written_and_read() {
    let changes: [fn(&mut Keys); 5] = [
        |k| k.overlap = 99,
        |k| k.layers[0].offset = 1,
        |k| k.layers[0].rounds = 1,
        |k| k.layers[0].cycle = Some(Cycle::Time(S)),
        |k| k.layers.push(k.layers[0].clone()),
    ];
    for change in changes {
        let mut keys = Keys::from(vec![frame(0, 0, Some(1))]);
        change(&mut keys);
        let mut effect = keyed(4, Vec::new());
        effect.kind = Kind::Frames(keys);
        let library = one(effect);
        let line = encode(&library).unwrap();
        assert_eq!(decode::<Library>(&line).unwrap(), library, "{line}");
    }
    // What is not known is not left out without a word.
    let line = encode(&one(layered(4, vec![square("dimmer", 1, None)]))).unwrap();
    assert!(decode::<Library>(&line).is_ok());
    let effect = layered(4, vec![square("dimmer", 1, None); 2]);
    let line = encode(&one(effect)).unwrap();
    for known in [r#""overlap""#, r#""offset""#, r#""fade""#] {
        let more = line.replacen(known, &format!(r#""new":1,{known}"#), 1);
        assert!(decode::<Library>(&more).is_err(), "{more}");
    }
}

#[test]
fn layers_that_cannot_be_played_are_refused() {
    let library = |layers: Vec<Layer>, overlap| {
        let mut effect = keyed(4, Vec::new());
        effect.kind = Kind::Frames(Keys { layers, overlap });
        lumora_engine::library::check(&one(effect))
    };
    let good = square("dimmer", 1, None);
    let with = |change: fn(&mut Layer)| {
        let mut bad = good.clone();
        change(&mut bad);
        // The last one, so that all of them are looked at.
        library(vec![good.clone(), bad], 100)
    };
    assert!(library(vec![good.clone(); MAX_LAYERS], 0).is_ok());
    assert!(with(|l| (l.offset, l.rounds) = (360, 9999)).is_ok());
    assert!(library(Vec::new(), 100).is_err());
    assert!(library(vec![good.clone(); MAX_LAYERS + 1], 100).is_err());
    assert!(library(vec![good.clone()], 101).is_err());
    assert!(with(|l| l.offset = 361).is_err());
    assert!(with(|l| l.rounds = 10000).is_err());
    assert!(with(|l| l.cycle = Some(Cycle::Time(0))).is_err());
    assert!(with(|l| l.frames.clear()).is_err());
}

/// Two layers that go alike, on dimmer and pan, the second with rounds.
fn alike(seconds: i64, rounds: u16) -> Effect {
    let mut pan = square("pan", 10000, None);
    pan.rounds = rounds;
    layered(seconds, vec![square("dimmer", 10000, None), pan])
}

/// The units of the row with the effect on dimmer and pan, the first `first` of
/// them from cue 1 and the others from cue 2.
fn in_two_cues(effect: Effect, first: usize, count: usize) -> Edit {
    let mut cues = [Vec::new(), Vec::new()];
    for (n, &id) in ROW[..count].iter().enumerate() {
        for attribute in ["dimmer", "pan"] {
            // Nothing under the effect.
            cues[usize::from(n >= first)].push((id, attribute.to_string(), Some(0)));
            for (name, value) in [
                ("effect", 1),
                ("form", Form::Library.code()),
                ("amount", FULL),
                ("speed", 10000),
                ("steps", count as u16),
                ("phase", n as u16),
            ] {
                let name = format!("{attribute}.{name}");
                cues[usize::from(n >= first)].push((id, name, Some(i64::from(value))));
            }
        }
    }
    let mut list = CueList::new();
    for (name, number, values) in [("a", "1", &cues[0]), ("b", "2", &cues[1])] {
        let values: Vec<_> = values
            .iter()
            .map(|(u, a, v)| (*u, a.as_str(), *v))
            .collect();
        list.add_cue(name, number, &values).unwrap();
    }
    let mut edit = show_of(&ROW[..count], one(effect), 0, &[]);
    edit.lists[0].cues = list;
    edit
}

/// Dimmer and pan of a unit.
fn both(stage: &mut Stage, unit: &str, ms: i64) -> [u64; 2] {
    stage.tick(ms * MS).unwrap();
    let Answer::Values { output, .. } = stage.ask(&Ask::Values, ms * MS).unwrap() else {
        panic!()
    };
    let values = output.to_values();
    ["dimmer", "pan"].map(|a| values[unit][a])
}

fn on_beats(mut effect: Effect, beats: u16) -> Effect {
    effect.cycle = Cycle::Beats {
        beats: beats * 100,
        master: 1,
    };
    effect
}

#[test]
fn layers_with_and_without_rounds_are_in_step_on_the_beat() {
    // 4 beats at 120 per minute are a round of 2 s. GO in the middle of one.
    let mut stage = Stage::new().unwrap();
    edit(&mut stage, in_two_cues(on_beats(alike(1, 8), 4), 1, 1), 0).unwrap();
    act(&mut stage, Do::SpeedMaster(1, Rhythm::Tempo(12000)), 0).unwrap();
    act(&mut stage, Do::Go, 2600 * MS).unwrap();
    stage.tick(2600 * MS).unwrap();
    for (ms, value) in [
        (2700, 10000),
        (3100, 10000),
        (3700, 50000),
        (4100, 50000),
        (4700, 10000),
    ] {
        assert_eq!(both(&mut stage, "u0", ms), [value; 2], "at {ms}");
    }

    // 1, 4 and 16 beats, one with rounds: all start at GO.
    let beats = |layer: Layer, beats: u16| Layer {
        cycle: Some(Cycle::Beats {
            beats: beats * 100,
            master: 1,
        }),
        ..layer
    };
    let mut pan = beats(square("pan", 10000, None), 4);
    pan.rounds = 8;
    let effect = layered(
        1,
        vec![
            beats(square("dimmer", 10000, None), 1),
            pan,
            beats(square("tilt", 10000, None), 16),
        ],
    );
    let mut stage = Stage::new().unwrap();
    edit(
        &mut stage,
        moving(effect, &[("dimmer", 0), ("pan", 0), ("tilt", 0)]),
        0,
    )
    .unwrap();
    act(&mut stage, Do::SpeedMaster(1, Rhythm::Tempo(12000)), 0).unwrap();
    act(&mut stage, Do::Go, 2600 * MS).unwrap();
    stage.tick(2600 * MS).unwrap();
    for (ms, expected) in [
        (2700, [10000, 10000, 10000]),
        (2800, [10000, 10000, 10000]),
        (2900, [50000, 10000, 10000]),
        (3700, [10000, 50000, 10000]),
        (4100, [10000, 50000, 10000]),
        (6700, [10000, 10000, 50000]),
    ] {
        assert_eq!(values_of(&mut stage, THREE, ms), expected, "at {ms}");
    }
}

#[test]
fn a_unit_that_is_added_has_its_layers_in_step() {
    for (rounds, beats) in [(100, false), (100, true), (0, false), (0, true)] {
        // Rounds of 4 s.
        let mut effect = alike(4, rounds);
        if beats {
            effect = on_beats(effect, 8);
        }
        effect.trail = Trail::Percent(0);
        let mut stage = Stage::new().unwrap();
        edit(&mut stage, in_two_cues(effect, 1, 2), 0).unwrap();
        act(&mut stage, Do::SpeedMaster(1, Rhythm::Tempo(12000)), 0).unwrap();
        act(&mut stage, Do::Go, 0).unwrap();
        both(&mut stage, "u0", 2900);
        act(&mut stage, Do::Go, 3 * S).unwrap();
        for ms in (3100..16_000).step_by(500) {
            let [dimmer, pan] = both(&mut stage, "u1", ms);
            assert_eq!(dimmer, pan, "{rounds} {beats} at {ms}");
            // Without rounds it falls in with the first.
            if rounds == 0 {
                let first = both(&mut stage, "u0", ms);
                assert_eq!([dimmer, pan], first, "{beats} at {ms}");
            }
        }
    }
}

#[test]
fn the_layers_share_a_new_seed_also_on_units_that_are_added() {
    for rounds in [0, 9999] {
        let mut effect = alike(2, rounds);
        (effect.seed, effect.order) = (Seed::New, Order::Random);
        let mut stage = Stage::new().unwrap();
        edit(&mut stage, in_two_cues(effect, 3, 6), 0).unwrap();
        act(&mut stage, Do::Go, 1234 * MS).unwrap();
        both(&mut stage, "u0", 4000);
        act(&mut stage, Do::Go, 4321 * MS).unwrap();
        for ms in (4400..30_000).step_by(170) {
            for unit in &ROW[..6] {
                let [dimmer, pan] = both(&mut stage, unit, ms);
                assert_eq!(dimmer, pan, "{rounds} {unit} at {ms}");
            }
        }
    }
}

#[test]
fn wrong_key_frames_say_what_is_wrong() {
    let plain = encode(&one(keyed(4, vec![frame(0, 0, Some(1))]))).unwrap();
    let layers = encode(&one(layered(4, vec![square("dimmer", 1, None); 2]))).unwrap();
    for (line, from, to, says) in [
        (&plain, r#""Linear""#, r#""Lin""#, "unknown variant `Lin`"),
        (&plain, r#""size":100"#, r#""size":300"#, "integer `300`"),
        (&plain, r#""start":0,"#, "", "missing field `start`"),
        (&layers, r#""Linear""#, r#""Lin""#, "unknown variant `Lin`"),
        (
            &layers,
            r#""overlap":100"#,
            r#""overlap":300"#,
            "integer `300`",
        ),
        (&layers, r#""offset":0"#, r#""offset":-1"#, "integer `-1`"),
        (
            &layers,
            r#""offset""#,
            r#""ofset""#,
            "unknown field `ofset`",
        ),
        (&layers, r#","overlap":100"#, "", "missing field `overlap`"),
        (
            &plain,
            r#""Frames":["#,
            r#""Frames":5,"x":["#,
            "a list of frames, or layers with overlap",
        ),
    ] {
        let wrong = line.replacen(from, to, 1);
        assert_ne!(&wrong, line, "{from}");
        let error = decode::<Library>(&wrong).unwrap_err().to_string();
        assert!(error.contains(says), "{wrong}: {error}");
    }
}
