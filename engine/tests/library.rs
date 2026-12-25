//! Library effects, through the messages of the engine. Nothing is sent.

use std::collections::BTreeMap;
use std::sync::Arc;

use lumora_engine::cues::{CueList, Direction, Shift};
use lumora_engine::effects::Form;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::library::{
    Action, Cycle, Effect, Grouping, Kind, Level, Library, Order, Run, Seed, Trail, MAX_ACTIONS,
    MAX_CYCLE_US,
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
