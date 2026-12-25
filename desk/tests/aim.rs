use lumora_desk::actions::name_of;
use lumora_desk::aim::{aim, direction, floor, Angles, Lamp, Travel};
use lumora_desk::runner::{Reply, Runner};
use lumora_engine::profile::{Physical, Profile, Unit};
use lumora_engine::rig::{Rig, Types, Units};
use serde_json::{json, Value};

fn travel(from: f64, to: f64) -> Travel {
    Travel::new(Physical::new(from, to, Unit::Degrees).unwrap()).unwrap()
}

fn angles(pan: f64, tilt: f64) -> Angles {
    Angles { pan, tilt }
}

fn lamp(position: [f64; 3], rx: f64, ry: f64, rz: f64) -> Lamp {
    Lamp {
        position,
        rx,
        ry,
        rz,
    }
}

fn close(a: [f64; 3], b: [f64; 3]) {
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < 1e-7, "{a:?} is not {b:?}");
    }
}

fn same(a: Option<Angles>, pan: f64, tilt: f64) {
    let a = a.expect("an answer");
    assert!(
        (a.pan - pan).abs() < 1e-7 && (a.tilt - tilt).abs() < 1e-7,
        "{a:?} is not {pan} {tilt}"
    );
}

/// The beam from the lamp goes through the target.
fn hits(l: &Lamp, a: Angles, target: [f64; 3]) {
    let to = [0, 1, 2].map(|i| target[i] - l.position[i]);
    let length = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    close(direction(l, a).unwrap(), to.map(|v| v / length));
}

#[test]
fn straight_down_and_each_way() {
    let l = lamp([0.0; 3], 0.0, 0.0, 0.0);
    let way = |p, t| direction(&l, angles(p, t)).unwrap();
    close(way(0.0, 0.0), [0.0, 0.0, -1.0]);
    close(way(123.0, 0.0), [0.0, 0.0, -1.0]);
    close(way(0.0, 90.0), [0.0, 1.0, 0.0]);
    close(way(0.0, -90.0), [0.0, -1.0, 0.0]);
    close(way(90.0, 90.0), [-1.0, 0.0, 0.0]);
    close(way(-90.0, 90.0), [1.0, 0.0, 0.0]);
    close(way(0.0, 180.0), [0.0, 0.0, 1.0]);
}

#[test]
fn each_axis_of_the_turn_and_their_order() {
    let down = |rx, ry, rz| direction(&lamp([0.0; 3], rx, ry, rz), Angles::default()).unwrap();
    close(down(90.0, 0.0, 0.0), [0.0, 1.0, 0.0]);
    close(down(0.0, 90.0, 0.0), [-1.0, 0.0, 0.0]);
    close(down(0.0, 0.0, 90.0), [0.0, 0.0, -1.0]);
    // rx first, then ry, then rz.
    close(down(90.0, 0.0, 90.0), [-1.0, 0.0, 0.0]);
    close(down(90.0, 90.0, 0.0), [0.0, 1.0, 0.0]);
    close(down(0.0, 90.0, 90.0), [0.0, -1.0, 0.0]);
    let turned = lamp([0.0; 3], 0.0, 0.0, 90.0);
    close(
        direction(&turned, angles(0.0, 90.0)).unwrap(),
        [-1.0, 0.0, 0.0],
    );
}

#[test]
fn a_lamp_on_its_side() {
    // On a boom at the left, its base to the left: the pan axis lies along x.
    let l = lamp([-5.0, 0.0, 3.0], 0.0, -90.0, 0.0);
    close(direction(&l, Angles::default()).unwrap(), [1.0, 0.0, 0.0]);
    close(direction(&l, angles(0.0, 90.0)).unwrap(), [0.0, 1.0, 0.0]);
    close(direction(&l, angles(90.0, 90.0)).unwrap(), [0.0, 0.0, -1.0]);
    close(direction(&l, angles(-90.0, 90.0)).unwrap(), [0.0, 0.0, 1.0]);
    let (pan, tilt) = (travel(-270.0, 270.0), travel(-135.0, 135.0));
    for target in [[0.0, 0.0, 0.0], [2.0, 4.0, 1.0], [-4.0, -3.0, 6.0]] {
        hits(
            &l,
            aim(&l, target, Angles::default(), pan, tilt).unwrap(),
            target,
        );
    }
    // On its own pan axis, pan stays.
    same(
        aim(&l, [2.0, 0.0, 3.0], angles(33.0, 40.0), pan, tilt),
        33.0,
        0.0,
    );
}

#[test]
fn aiming_gives_the_point_again() {
    let (pan, tilt) = (travel(-270.0, 270.0), travel(-135.0, 135.0));
    let turns = [
        (0.0, 0.0, 0.0),
        (180.0, 0.0, 0.0),
        (90.0, 0.0, 45.0),
        (0.0, -90.0, 0.0),
        (30.0, 40.0, -110.0),
    ];
    let mut reached = 0;
    for (rx, ry, rz) in turns {
        let l = lamp([1.5, -2.0, 6.0], rx, ry, rz);
        for x in [-8.0, -1.0, 1.5, 4.0] {
            for y in [-6.0, -2.0, 0.0, 7.0] {
                for z in [0.0, 1.7, 6.0, 9.0] {
                    let current = angles(x * 30.0, y * 15.0);
                    if [x, y, z] == l.position {
                        continue;
                    }
                    if let Some(a) = aim(&l, [x, y, z], current, pan, tilt) {
                        assert!(a.pan.abs() <= 270.0 && a.tilt.abs() <= 135.0);
                        hits(&l, a, [x, y, z]);
                        reached += 1;
                    }
                }
            }
        }
        // With all the way round in both, every place is in reach.
        let (all, over) = (travel(-270.0, 270.0), travel(-180.0, 180.0));
        for target in [[0.0, 0.0, 0.0], [9.0, 3.0, 12.0], [1.5, -2.0, 9.0]] {
            hits(
                &l,
                aim(&l, target, Angles::default(), all, over).unwrap(),
                target,
            );
        }
    }
    assert!(reached > 250, "{reached}");
}

#[test]
fn the_nearest_answer_is_chosen() {
    let l = lamp([0.0, 0.0, 5.0], 0.0, 0.0, 0.0);
    let (pan, tilt) = (travel(-270.0, 270.0), travel(-135.0, 135.0));
    // Upstage on the floor: pan 0 and tilt 45, or pan 180 either way and -45.
    let target = [0.0, 5.0, 0.0];
    let go = |p, t| aim(&l, target, angles(p, t), pan, tilt);
    same(go(0.0, 0.0), 0.0, 45.0);
    same(go(20.0, 40.0), 0.0, 45.0);
    same(go(170.0, -40.0), 180.0, -45.0);
    same(go(-170.0, -40.0), -180.0, -45.0);
    // A whole turn of pan is used only where it is nearer.
    let wide = travel(-450.0, 450.0);
    same(
        aim(&l, target, angles(350.0, 45.0), wide, tilt),
        360.0,
        45.0,
    );
    same(
        aim(&l, target, angles(-440.0, 45.0), wide, tilt),
        -360.0,
        45.0,
    );
    // The larger of the two changes counts, not their sum: from here the changes
    // are 100 and 0, or 80 and 90.
    same(go(100.0, 45.0), 180.0, -45.0);
    // And tilt may turn right round.
    let round = travel(-420.0, 420.0);
    same(aim(&l, target, angles(0.0, 390.0), pan, round), 0.0, 405.0);
}

#[test]
fn equally_near_answers_are_chosen_alike() {
    let l = lamp([0.0, 0.0, 5.0], 0.0, 0.0, 0.0);
    let (pan, tilt) = (travel(-270.0, 270.0), travel(-135.0, 135.0));
    for off in [-1e-12, 0.0, 1e-12] {
        // Exactly to the side from home: positive tilt.
        for (x, p) in [(5.0, -90.0), (-5.0, 90.0)] {
            let got = aim(&l, [x, off, 0.0], Angles::default(), pan, tilt);
            same(got, p, 45.0);
        }
        // Half a turn of pan either way: positive pan.
        let got = aim(&l, [off, -5.0, 0.0], angles(0.0, 300.0), pan, tilt);
        same(got, 180.0, 45.0);
    }
}

#[test]
fn straight_under_and_above_keep_the_pan() {
    let l = lamp([2.0, 3.0, 5.0], 0.0, 0.0, 0.0);
    let (pan, tilt) = (travel(-270.0, 270.0), travel(-135.0, 135.0));
    same(
        aim(&l, [2.0, 3.0, 0.0], angles(77.0, 30.0), pan, tilt),
        77.0,
        0.0,
    );
    assert_eq!(
        aim(&l, [2.0, 3.0, 9.0], angles(77.0, 30.0), pan, tilt),
        None
    );
    let over = travel(-200.0, 200.0);
    same(
        aim(&l, [2.0, 3.0, 9.0], angles(77.0, -100.0), pan, over),
        77.0,
        -180.0,
    );
}

#[test]
fn what_is_out_of_reach_has_no_answer() {
    let l = lamp([0.0, 0.0, 5.0], 0.0, 0.0, 0.0);
    let (pan, tilt) = (travel(-270.0, 270.0), travel(-135.0, 135.0));
    let go = |target, pan, tilt| aim(&l, target, Angles::default(), pan, tilt);
    // Steeply up is past the tilt.
    assert_eq!(go([0.0, 1.0, 9.0], pan, tilt), None);
    // Upstage needs 45 degrees of tilt, one way or the other.
    assert_eq!(go([0.0, 5.0, 0.0], pan, travel(-10.0, 10.0)), None);
    // To the side needs a quarter turn of pan.
    assert_eq!(go([5.0, 0.0, 0.0], travel(-45.0, 45.0), tilt), None);
    assert_eq!(go(l.position, pan, tilt), None);
    assert_eq!(go([f64::NAN, 0.0, 0.0], pan, tilt), None);
    assert_eq!(go([f64::INFINITY, 0.0, 0.0], pan, tilt), None);
    assert_eq!(aim(&l, [1.0; 3], angles(f64::NAN, 0.0), pan, tilt), None);
    let broken = lamp([0.0; 3], f64::NAN, 0.0, 0.0);
    assert_eq!(direction(&broken, Angles::default()), None);
    assert_eq!(floor(&broken, Angles::default()), None);
    assert_eq!(aim(&broken, [1.0; 3], Angles::default(), pan, tilt), None);
}

#[test]
fn the_ends_of_a_range_are_in_reach() {
    let (pan, tilt) = (travel(-90.0, 90.0), travel(-45.0, 45.0));
    for rz in [0.0, 17.0, 123.4, -301.7] {
        let l = lamp([0.3, -0.7, 4.1], 0.0, 0.0, rz);
        for a in [
            angles(90.0, 45.0),
            angles(-90.0, -45.0),
            angles(90.0, -45.0),
        ] {
            let target = floor(&l, a).unwrap();
            let got = aim(&l, target, a, pan, tilt).unwrap();
            same(Some(got), a.pan, a.tilt);
            assert!(got.pan.abs() <= 90.0 && got.tilt.abs() <= 45.0);
            assert!(pan.level(got.pan).is_some() && tilt.level(got.tilt).is_some());
        }
    }
}

#[test]
fn angles_and_values() {
    let pan = travel(-270.0, 270.0);
    assert_eq!(
        (pan.half(), pan.angle(0), pan.angle(65535)),
        (270.0, -270.0, 270.0)
    );
    assert_eq!(pan.level(270.0 + 1e-12), Some(65535));
    assert_eq!(pan.level(271.0), None);
    assert_eq!(pan.level(f64::NAN), None);
    // The middle of the type is zero, wherever that is.
    let from_zero = travel(0.0, 540.0);
    assert_eq!(
        (from_zero.angle(0), from_zero.level(0.0)),
        (-270.0, Some(32768))
    );
    let reversed = travel(135.0, -135.0);
    assert_eq!((reversed.angle(0), reversed.angle(65535)), (135.0, -135.0));
    assert_eq!(
        (reversed.level(135.0), reversed.level(-135.0)),
        (Some(0), Some(65535))
    );
    for level in [0, 1, 12345, 65534, 65535] {
        assert_eq!(reversed.level(reversed.angle(level)), Some(level));
    }
    let kelvin = Physical::new(3000.0, 6700.0, Unit::Kelvin).unwrap();
    assert_eq!(Travel::new(kelvin), None);
}

#[test]
fn where_a_beam_meets_the_floor() {
    let l = lamp([1.0, 2.0, 4.0], 0.0, 0.0, 0.0);
    close(floor(&l, Angles::default()).unwrap(), [1.0, 2.0, 0.0]);
    close(floor(&l, angles(0.0, 45.0)).unwrap(), [1.0, 6.0, 0.0]);
    close(floor(&l, angles(90.0, 45.0)).unwrap(), [-3.0, 2.0, 0.0]);
    // Level, and up.
    assert_eq!(floor(&l, angles(0.0, 90.0)), None);
    assert_eq!(floor(&l, angles(0.0, 120.0)), None);
    // From under the floor it is met going up.
    let pit = lamp([0.0, 0.0, -1.0], 180.0, 0.0, 0.0);
    close(floor(&pit, Angles::default()).unwrap(), [0.0, 0.0, 0.0]);
    // A lamp on the floor meets it where it is going down, and not going up.
    for z in [0.0, -0.0] {
        let on = lamp([1.0, 2.0, z], 0.0, 0.0, 0.0);
        close(floor(&on, Angles::default()).unwrap(), [1.0, 2.0, 0.0]);
        assert_eq!(floor(&on, angles(0.0, 180.0)), None);
    }
}

/// A moving head with these attributes, each on two channels, and `more` after
/// them on one each.
fn head(pan: bool, tilt: bool, more: &[&str]) -> Profile {
    let degrees = |on: bool, most: u16| match on {
        true => format!(r#", "physical": {{"from": -{most}, "to": {most}, "unit": "deg"}}"#),
        false => String::new(),
    };
    let mut attributes = vec![
        format!(
            r#"{{"name": "pan", "coarse": 1, "fine": 2, "default": 32768{}}}"#,
            degrees(pan, 270)
        ),
        format!(
            r#"{{"name": "tilt", "coarse": 3, "fine": 4, "default": 32768{}}}"#,
            degrees(tilt, 135)
        ),
    ];
    for (i, name) in more.iter().enumerate() {
        attributes.push(format!(
            r#"{{"name": "{name}", "coarse": {}, "fine": null, "default": 0}}"#,
            5 + i
        ));
    }
    let text = format!(
        r#"{{"manufacturer": "Test", "model": "head", "mode": "test", "channels": {}, "attributes": [{}]}}"#,
        4 + more.len(),
        attributes.join(", ")
    );
    Profile::loads(&text).unwrap()
}

/// Units 1 to 3 are moving heads and 1 and 2 hang. 4 is a bar, 5 has only pan in
/// degrees, and 6 is a head with two cells.
fn rigged() -> Runner {
    let load = |text| Profile::loads(text).unwrap();
    let types = Types::from([
        (
            "ltx".to_string(),
            load(include_str!("../../profiles/robe-iforte-ltx-mode-1.json")),
        ),
        (
            "bar".to_string(),
            load(include_str!("../../profiles/generic-bar-8-rgb.json")),
        ),
        ("half".to_string(), head(true, false, &[])),
        ("cells".to_string(), head(true, true, &["cyan.1", "cyan.2"])),
    ]);
    let rig = Rig {
        units: Units::new(),
        types,
    };
    let mut r = Runner::open(rig, "[]", 0).unwrap();
    for line in [
        "patch 1 thru 3 ltx 1.1",
        "patch 4 bar 2.1",
        "patch 5 half 3.1",
        "patch 6 cells 4.1",
        "place 1 -3 0 6",
        "place 2 3 1 5",
    ] {
        run(&mut r, line);
    }
    r
}

fn run(r: &mut Runner, line: &str) -> String {
    match r.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

/// Pan and tilt of each unit as sent, by its number.
fn sent(r: &Runner) -> Vec<(Value, Value)> {
    let view = r.view(0).unwrap();
    let units = view["units"].as_array().unwrap().iter();
    let of = |u: &Value| (u["levels"]["pan"].clone(), u["levels"]["tilt"].clone());
    units.map(of).collect()
}

/// Which units have something in the programmer.
fn held(r: &Runner) -> Vec<u64> {
    let view = r.view(0).unwrap();
    let units = view["units"].as_array().unwrap().iter();
    let held = units.filter(|u| u["programmer"] == true);
    held.map(|u| u["number"].as_u64().unwrap()).collect()
}

/// The angles that unit `n` has now.
fn has(r: &Runner, n: usize) -> Angles {
    let (p, t) = sent(r)[n - 1].clone();
    let angle = |v: Value, most: f64| travel(-most, most).angle(v.as_u64().unwrap() as u16);
    angles(angle(p, 270.0), angle(t, 135.0))
}

/// The beam of unit `n` goes to `target`, as close as 16 bits allow.
fn points(r: &Runner, n: usize, position: [f64; 3], target: [f64; 3]) {
    let to = [0, 1, 2].map(|i| target[i] - position[i]);
    let length = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    let beam = direction(&lamp(position, 0.0, 0.0, 0.0), has(r, n)).unwrap();
    for i in 0..3 {
        assert!(
            (beam[i] - to[i] / length).abs() < 2e-4,
            "unit {n}: {beam:?} is not towards {target:?}"
        );
    }
}

#[test]
fn two_units_are_aimed_and_undone() {
    let mut r = rigged();
    let before = sent(&r);
    assert_eq!(held(&r), Vec::<u64>::new());
    assert_eq!(run(&mut r, "aim 1 thru 2 at 0,5 2 -0,5"), "2 units aimed");
    points(&r, 1, [-3.0, 0.0, 6.0], [0.5, 2.0, -0.5]);
    points(&r, 2, [3.0, 1.0, 5.0], [0.5, 2.0, -0.5]);
    assert_eq!(held(&r), [1, 2]);
    let aimed = sent(&r);
    assert_eq!(aimed[2..], before[2..]);
    // One step for both.
    run(&mut r, "undo");
    assert_eq!(sent(&r), before);
    assert_eq!(held(&r), Vec::<u64>::new());
    run(&mut r, "redo");
    assert_eq!(sent(&r), aimed);
}

#[test]
fn each_unit_that_is_left_is_named_and_unchanged() {
    let mut r = rigged();
    for line in ["place 4 thru 5 0 0 6", "f 1 thru 6", "pan 10", "tilt 20"] {
        run(&mut r, line);
    }
    let before = sent(&r);
    // Over unit 1, higher than it hangs: its tilt does not go so far.
    assert_eq!(
        run(&mut r, "aim 1 thru 5 at -3 0 9"),
        "1 unit aimed. Left unchanged: unit 3 has no place; \
         units 4, 5 have no pan and tilt in degrees; unit 1 cannot reach it"
    );
    let after = sent(&r);
    for n in [1, 3, 4, 5, 6] {
        assert_eq!(after[n - 1], before[n - 1], "unit {n}");
    }
    assert_ne!(after[1], before[1]);
    // Where a unit hangs there is no way to point.
    assert_eq!(
        run(&mut r, "aim 1 at -3 0 6"),
        "0 units aimed. Left unchanged: unit 1 cannot reach it"
    );
    assert_eq!(sent(&r), after);
    // Which made no step: this takes back the aim before it.
    run(&mut r, "undo");
    assert_eq!(sent(&r), before);
}

#[test]
fn the_answer_is_the_nearest_to_what_the_unit_has() {
    let mut r = rigged();
    run(&mut r, "place 1 0 0 6");
    let tilt = 0.5_f64.atan().to_degrees();
    let near = |r: &Runner, pan: f64, tilt: f64| {
        let a = has(r, 1);
        assert!(
            (a.pan - pan).abs() < 0.01 && (a.tilt - tilt).abs() < 0.01,
            "{a:?} is not {pan} {tilt}"
        );
    };
    // From the default of the type.
    run(&mut r, "aim 1 at 0 3 0");
    near(&r, 0.0, tilt);
    // From the programmer.
    for line in ["f 1", "pan 170deg", "tilt -20deg", "aim 1 at 0 3 0"] {
        run(&mut r, line);
    }
    near(&r, 180.0, -tilt);
    // From another programmer that is on.
    run(&mut r, "programmer 2");
    run(&mut r, "aim 1 at 0 3 0");
    near(&r, 180.0, -tilt);
}

/// Unit 1 hangs over the middle, and cue 1 holds it at pan 170, tilt -20.
fn held_by_a_cue() -> Runner {
    let mut r = rigged();
    for line in [
        "place 1 0 0 6",
        "f 1",
        "pan 170deg",
        "tilt -20deg",
        "store 1",
        "clear",
    ] {
        run(&mut r, line);
    }
    r
}

/// Of the two ways to 0 3 0, the one next to pan 170, tilt -20.
fn behind(r: &Runner) {
    let a = has(r, 1);
    let tilt = 0.5_f64.atan().to_degrees();
    assert!(
        (a.pan - 180.0).abs() < 0.01 && (a.tilt + tilt).abs() < 0.01,
        "{a:?}"
    );
}

#[test]
fn the_answer_is_the_nearest_to_what_a_cue_holds() {
    let mut r = held_by_a_cue();
    run(&mut r, "g");
    run(&mut r, "aim 1 at 0 3 0");
    behind(&r);
}

#[test]
fn a_value_that_a_cue_has_taken_does_not_count() {
    let mut r = held_by_a_cue();
    run(&mut r, "pan -170deg");
    run(&mut r, "g");
    // The cue has taken it, so the lamp is at 170.
    assert!((has(&r, 1).pan - 170.0).abs() < 0.01);
    run(&mut r, "aim 1 at 0 3 0");
    behind(&r);
}

#[test]
fn a_cell_stands_for_its_unit() {
    let mut r = rigged();
    run(&mut r, "place 6 0 0 4");
    assert_eq!(run(&mut r, "aim 6.1 + 6.2 at 1 1 0"), "1 unit aimed");
    points(&r, 6, [0.0, 0.0, 4.0], [1.0, 1.0, 0.0]);
}

#[test]
fn cues_and_update_take_the_values_as_typed_ones() {
    let mut r = rigged();
    run(&mut r, "aim 1 at 0 0 0");
    let first = sent(&r)[0].clone();
    run(&mut r, "store 1");
    run(&mut r, "clear");
    run(&mut r, "g");
    assert_eq!(sent(&r)[0], first);
    run(&mut r, "aim 1 at 2 3 0");
    let second = sent(&r)[0].clone();
    assert_ne!(second, first);
    run(&mut r, "update");
    run(&mut r, "clear");
    assert_eq!(sent(&r)[0], second);
}

#[test]
fn what_is_written_wrong_changes_nothing() {
    let mut r = rigged();
    let show = r.show();
    for (line, error) in [
        (
            "aim 1, at 0 0 0",
            "the units end in 1,, so a unit is missing",
        ),
        (
            "aim 1 + at 0 0 0",
            "the units end in +, so a unit is missing",
        ),
        (
            "aim 1 at 0 0 1001",
            "1001 is not a number from -1000 to 1000",
        ),
        ("aim 1 at x 0 0", "x is not a number from -1000 to 1000"),
        ("aim 9 at 0 0 0", "no unit 9"),
        (
            "aim none at 0 0 0",
            "which units? For example aim 1 thru 4 at 0 2 0",
        ),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), error, "{line}");
    }
    for line in ["aim", "aim at 0 0 0", "aim 1 at 0 0", "aim 1 0 0 0"] {
        let error = r.command(line, 0).unwrap_err();
        assert!(error.starts_with("wrong use of aim\n"), "{line}: {error}");
    }
    assert_eq!(r.show(), show);
}

/// The targets as the state lists them: number, name and point.
fn targets(r: &Runner) -> Vec<(u64, String, [f64; 3])> {
    let view = r.view(0).unwrap();
    let all = view["targets"].as_array().unwrap().iter();
    let of = |t: &Value| {
        let name = t["name"].as_str().unwrap().to_string();
        let point = ["x", "y", "z"].map(|a| t[a].as_f64().unwrap());
        (t["number"].as_u64().unwrap(), name, point)
    };
    all.map(of).collect()
}

fn target(number: u64, name: &str, point: [f64; 3]) -> (u64, String, [f64; 3]) {
    (number, name.to_string(), point)
}

#[test]
fn a_target_is_saved_and_aimed_at_by_name_and_number() {
    let mut r = rigged();
    assert!(targets(&r).is_empty());
    assert_eq!(
        run(&mut r, "target Mic 2 0,5 2 -0,5"),
        "target Mic 2 is at 0.5 2 -0.5"
    );
    assert_eq!(targets(&r), [target(1, "Mic 2", [0.5, 2.0, -0.5])]);
    let before = sent(&r);
    for line in ["aim 1 thru 2 at target mic 2", "aim 1 thru 2 at target 1"] {
        assert_eq!(run(&mut r, line), "2 units aimed", "{line}");
        points(&r, 1, [-3.0, 0.0, 6.0], [0.5, 2.0, -0.5]);
        points(&r, 2, [3.0, 1.0, 5.0], [0.5, 2.0, -0.5]);
        run(&mut r, "undo");
        assert_eq!(sent(&r), before);
    }
    // One step for the target too.
    run(&mut r, "undo");
    assert!(targets(&r).is_empty());
    run(&mut r, "redo");
    assert_eq!(targets(&r).len(), 1);
}

#[test]
fn a_moved_target_leaves_the_values_as_they_are() {
    let mut r = rigged();
    run(&mut r, "target Mic 0 2 0");
    run(&mut r, "aim 1 at target Mic");
    let first = sent(&r);
    assert_eq!(run(&mut r, "target mic 2 3 1"), "target Mic is at 2 3 1");
    assert_eq!(targets(&r), [target(1, "Mic", [2.0, 3.0, 1.0])]);
    assert_eq!(sent(&r), first);
    assert_eq!(held(&r), [1]);
    run(&mut r, "aim 1 at target Mic");
    points(&r, 1, [-3.0, 0.0, 6.0], [2.0, 3.0, 1.0]);
    run(&mut r, "undo");
    run(&mut r, "undo");
    assert_eq!(targets(&r), [target(1, "Mic", [0.0, 2.0, 0.0])]);
    assert_eq!(sent(&r), first);
}

#[test]
fn a_target_is_named_marked_deleted_and_brought_back() {
    let mut r = rigged();
    run(&mut r, "target 3 0 0 1");
    assert_eq!(targets(&r), [target(3, "Target 3", [0.0, 0.0, 1.0])]);
    assert_eq!(
        run(&mut r, "target 3 Drums 1 0 0"),
        "target Drums is at 1 0 0"
    );
    for (line, reply) in [
        ("name target 3 Kit", "target 3 is now called Kit"),
        ("renumber target Kit 5", "target Kit is now target 5"),
        ("colour target 5 2", "target 5 has colour 2"),
        ("tag target 5 band", "target 5 is tagged band"),
        ("tags", "band: target 5 Kit"),
        ("untag target 5 band", "target 5 is no longer tagged band"),
        ("tag target 5 band", "target 5 is tagged band"),
    ] {
        assert_eq!(run(&mut r, line), reply, "{line}");
    }
    let view = r.view(0).unwrap();
    assert_eq!(view["targets"][0]["colour"], 2);
    assert_eq!(view["targets"][0]["tags"][0], "band");
    run(&mut r, "aim 1 at target Kit");
    let aimed = sent(&r);
    assert_eq!(run(&mut r, "delete target kit"), "target Kit deleted");
    assert!(targets(&r).is_empty());
    assert_eq!(sent(&r), aimed);
    assert_eq!(
        r.command("aim 1 at target Kit", 0).unwrap_err(),
        "no target Kit"
    );
    assert_eq!(run(&mut r, "restore"), "target 5 Kit is back");
    assert_eq!(targets(&r), [target(5, "Kit", [1.0, 0.0, 0.0])]);
    assert_eq!(run(&mut r, "aim 1 at target 5"), "1 unit aimed");
    assert_eq!(sent(&r), aimed);
    // Deleting is one step.
    run(&mut r, "delete target 5");
    run(&mut r, "undo");
    assert_eq!(targets(&r).len(), 1);
}

#[test]
fn names_can_be_words_of_the_command() {
    let mut r = rigged();
    for (name, z) in [("target", 1), ("at", 2), ("Wall at 2 0 0", 3)] {
        run(&mut r, &format!("target {name} 0 2 {z}"));
        assert_eq!(
            run(&mut r, &format!("aim 1 at target {name}")),
            "1 unit aimed"
        );
        points(&r, 1, [-3.0, 0.0, 6.0], [0.0, 2.0, f64::from(z)]);
    }
    // A group can have them too, before a point.
    run(&mut r, "f 1");
    run(&mut r, "group Look at target");
    assert_eq!(run(&mut r, "aim Look at target at 0 2 0"), "1 unit aimed");
    points(&r, 1, [-3.0, 0.0, 6.0], [0.0, 2.0, 0.0]);
    assert_eq!(
        run(&mut r, "aim Look at target at target at"),
        "1 unit aimed"
    );
    points(&r, 1, [-3.0, 0.0, 6.0], [0.0, 2.0, 2.0]);
}

#[test]
fn a_key_and_a_macro_keep_the_target() {
    let mut r = rigged();
    run(&mut r, "target Mic 0 2 0");
    assert_eq!(
        run(&mut r, "key F5 aim 1 thru 2 at target Mic"),
        "F5 is for: Aim units at a target: 1 thru 2 at target 1 Mic"
    );
    run(&mut r, "record");
    run(&mut r, "aim 1 at target 1");
    run(&mut r, "macro Sing");
    run(&mut r, "name target 1 Voice");
    run(&mut r, "renumber target 1 7");
    // Another one takes the old number.
    run(&mut r, "target 1 Other 5 5 0");
    let keys = run(&mut r, "keys");
    assert!(keys.contains("F5: aim 1 thru 2 at target 7 ("), "{keys}");
    run(&mut r, "clear");
    run(&mut r, "run Sing");
    points(&r, 1, [-3.0, 0.0, 6.0], [0.0, 2.0, 0.0]);
}

#[test]
fn a_target_written_wrong_changes_nothing() {
    let mut r = rigged();
    run(&mut r, "target Mic 0 2 0");
    let show = r.show();
    for (line, error) in [
        (
            "target Mic 0 0 1001",
            "1001 is not a number from -1000 to 1000",
        ),
        ("target Mic x 0 0", "x is not a number from -1000 to 1000"),
        (
            "target all 0 0 0",
            "all cannot be a name. Start with a letter",
        ),
        ("aim 1 at target Drums", "no target Drums"),
        // Three numbers after the word are no point.
        ("aim 1 at target 2 0 1", "no target 2 0 1"),
        (
            "aim 1, at target Mic",
            "the units end in 1,, so a unit is missing",
        ),
        ("delete target Drums", "no target Drums"),
        ("key F5 aim 1 at target Drums", "no target Drums"),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), error, "{line}");
    }
    for line in ["target", "target Mic", "target 0 0 0"] {
        let error = r.command(line, 0).unwrap_err();
        assert!(
            error.starts_with("wrong use of target\n"),
            "{line}: {error}"
        );
    }
    for line in ["aim 1 at target", "aim at target Mic"] {
        let error = r.command(line, 0).unwrap_err();
        assert!(error.starts_with("wrong use of aim\n"), "{line}: {error}");
    }
    assert_eq!(r.show(), show);
}

#[test]
fn a_key_and_a_macro_keep_the_group_that_is_aimed() {
    let mut r = rigged();
    for line in [
        "f 1",
        "group Front",
        "f 2",
        "group Back",
        "target Mic 0 2 0",
    ] {
        run(&mut r, line);
    }
    for (line, reply) in [
        (
            "key F5 aim group 1 at target Mic",
            "F5 is for: Aim units at a target: group 1 Front at target 1 Mic",
        ),
        (
            "key F6 aim front at 0 2 0",
            "F6 is for: Aim units at a point: group 1 Front at 0 2 0",
        ),
        (
            "key F7 aim group 1, Back at 0 2 0",
            "F7 is for: Aim units at a point: group 1 Front group 2 Back at 0 2 0",
        ),
    ] {
        assert_eq!(run(&mut r, line), reply, "{line}");
    }
    run(&mut r, "record");
    run(&mut r, "aim group 1 at target Mic");
    run(&mut r, "macro Sing");
    run(&mut r, "record");
    run(&mut r, "aim Front at 2 3 0");
    run(&mut r, "macro Point");
    // Another group takes the old number and name.
    run(&mut r, "renumber group 1 7");
    run(&mut r, "name group 7 Kit");
    run(&mut r, "f 2");
    run(&mut r, "group 1 Front");
    let keys = run(&mut r, "keys");
    for kept in [
        "F5: aim group 7 at target 1 (",
        "F6: aim group 7 at 0 2 0 (",
        "F7: aim group 7 group 2 at 0 2 0 (",
    ] {
        assert!(keys.contains(kept), "{kept}: {keys}");
    }
    for (name, to) in [("Sing", [0.0, 2.0, 0.0]), ("Point", [2.0, 3.0, 0.0])] {
        run(&mut r, "clear");
        run(&mut r, &format!("run {name}"));
        assert_eq!(held(&r), [1], "{name}");
        points(&r, 1, [-3.0, 0.0, 6.0], to);
    }
}

#[test]
fn a_point_after_a_group_is_not_called_a_target() {
    let mut r = rigged();
    run(&mut r, "f 1");
    run(&mut r, "group Look at target");
    assert_eq!(
        run(&mut r, "key F5 aim Look at target at 0 2 0"),
        "F5 is for: Aim units at a point: group 1 Look at target at 0 2 0"
    );
    assert_eq!(
        name_of("aim Look at target at 0 2 0"),
        Some("Aim units at a point")
    );
}

/// The numbers of the selected units, in the order they are selected.
fn selected(r: &Runner) -> Value {
    r.view(0).unwrap()["selection"].clone()
}

#[test]
fn units_are_selected_by_where_their_beam_meets_the_floor() {
    let mut r = rigged();
    // Heads 1 and 2 point straight down, from -3 0 and from 3 1.
    run(&mut r, "f 2");
    assert_eq!(run(&mut r, "select floor -3 0 0,5"), "1 units selected");
    assert_eq!(selected(&r), json!([1]));
    // Both are within, and the order is that of the units.
    run(&mut r, "f 2 1");
    assert_eq!(run(&mut r, "select floor 0 0,5 3,1"), "2 units selected");
    assert_eq!(selected(&r), json!([1, 2]));
    // Just inside and just outside.
    for (line, found) in [
        ("select floor -3 -2 2.01", json!([1])),
        ("select floor -3 -2 1.99", json!([])),
        ("select floor 3 1 0.01", json!([2])),
    ] {
        run(&mut r, line);
        assert_eq!(selected(&r), found, "{line}");
    }
    // Nothing there takes the selection away.
    run(&mut r, "f 1");
    assert_eq!(run(&mut r, "select floor 100 100 5"), "no units selected");
    assert_eq!(selected(&r), json!([]));
}

#[test]
fn a_beam_that_does_not_go_down_is_not_selected() {
    let mut r = rigged();
    let all = "select floor 0 0 1000";
    for line in ["f 1", "tilt 100deg"] {
        run(&mut r, line);
    }
    run(&mut r, all);
    assert_eq!(selected(&r), json!([2]));
    // Under the floor nothing is selected, also going up to it.
    for line in ["place 2 3 1 -1", "f 2", "tilt 135deg"] {
        run(&mut r, line);
    }
    assert_eq!(run(&mut r, all), "no units selected");
    // On the floor and pointing down it is met where the unit is.
    for line in ["clear", "place 2 3 1 0"] {
        run(&mut r, line);
    }
    run(&mut r, "select floor 3 1 0.01");
    assert_eq!(selected(&r), json!([2]));
}

#[test]
fn a_unit_without_pan_and_tilt_points_down_as_it_is_turned() {
    let mut r = rigged();
    // The bar. Unit 5 moves in tilt, but not in degrees.
    run(&mut r, "place 4 thru 5 0 10 4");
    run(&mut r, "select floor 0 10 0.1");
    assert_eq!(selected(&r), json!([4]));
    run(&mut r, "turn 4 45 0 0");
    run(&mut r, "select floor 0 10 0.1");
    assert_eq!(selected(&r), json!([]));
    run(&mut r, "select floor 0 14 0.1");
    assert_eq!(selected(&r), json!([4]));
    run(&mut r, "turn 4 180 0 0");
    run(&mut r, "select floor 0 10 1000");
    assert!(!selected(&r).as_array().unwrap().contains(&json!(4)));
}

#[test]
fn the_beam_is_where_the_light_is_now() {
    let mut r = rigged();
    run(&mut r, "place 1 0 0 6");
    let at = |r: &mut Runner, y: &str| {
        run(r, &format!("select floor 0 {y} 0.1"));
        selected(r)
    };
    for line in ["f 1", "tilt 45deg"] {
        run(&mut r, line);
    }
    assert_eq!(at(&mut r, "6"), json!([1]));
    // What a cue holds counts.
    for line in ["store 1", "clear", "g"] {
        run(&mut r, line);
    }
    assert_eq!(at(&mut r, "6"), json!([1]));
    // An offset lies on top.
    for line in ["f 1", "offset tilt -45deg"] {
        run(&mut r, line);
    }
    assert_eq!(at(&mut r, "0"), json!([1]));
    run(&mut r, "f 1");
    run(&mut r, "offset off");
    assert_eq!(at(&mut r, "6"), json!([1]));
    // Another programmer moves it while it is on.
    for line in ["programmer 2", "f 1", "tilt 0deg"] {
        run(&mut r, line);
    }
    assert_eq!(at(&mut r, "0"), json!([1]));
    run(&mut r, "programmer pause 2");
    assert_eq!(at(&mut r, "6"), json!([1]));
}

#[test]
fn a_selection_by_the_floor_written_wrong_changes_nothing() {
    let mut r = rigged();
    run(&mut r, "f 2");
    for (line, error) in [
        ("select floor 0 0 -1", "-1 is not a number from 0 to 1000"),
        ("select floor 0 x 1", "x is not a number from -1000 to 1000"),
    ] {
        assert_eq!(r.command(line, 0).unwrap_err(), error, "{line}");
    }
    for line in ["select", "select floor 0 0", "select 0 0 1"] {
        let error = r.command(line, 0).unwrap_err();
        assert!(
            error.starts_with("wrong use of select\n"),
            "{line}: {error}"
        );
    }
    assert_eq!(selected(&r), json!([2]));
}

/// The `beam` of unit `n` in the state.
fn beam(r: &Runner, n: usize) -> Value {
    r.view(0).unwrap()["units"][n - 1]["beam"].clone()
}

/// The `beam` of unit `n` is the way of `to`, as close as its rounding and 16
/// bits allow.
fn beams(r: &Runner, n: usize, to: [f64; 3]) {
    let length = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    let beam = beam(r, n);
    assert_eq!(beam.as_array().map(Vec::len), Some(3), "unit {n}: {beam}");
    for i in 0..3 {
        let v = beam[i].as_f64().unwrap();
        assert!(
            (v - to[i] / length).abs() < 2e-4,
            "unit {n}: {beam} is not the way of {to:?}"
        );
        assert!(v != 0.0 || v.is_sign_positive(), "unit {n}: {beam}");
    }
}

#[test]
fn the_state_has_the_beam_before_and_after_aim() {
    let mut r = rigged();
    // The heads hang level and are at home: straight down.
    for n in [1, 2] {
        assert_eq!(beam(&r, n), json!([0.0, 0.0, -1.0]), "unit {n}");
    }
    run(&mut r, "aim 1 at 0 2 0");
    // Unit 1 hangs at -3 0 6.
    beams(&r, 1, [3.0, 2.0, -6.0]);
    assert_eq!(beam(&r, 2), json!([0.0, 0.0, -1.0]));
    // The same again while nothing moves.
    assert_eq!(beam(&r, 1), beam(&r, 1));
    run(&mut r, "clear");
    assert_eq!(beam(&r, 1), json!([0.0, 0.0, -1.0]));
}

#[test]
fn a_unit_without_a_place_has_no_beam() {
    let mut r = rigged();
    let has_beam = |r: &Runner| {
        let view = r.view(0).unwrap();
        let units = view["units"].as_array().unwrap().iter();
        let with = units.filter(|u| u.as_object().unwrap().contains_key("beam"));
        with.map(|u| u["number"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(has_beam(&r), [1, 2]);
    // Aiming leaves unit 3 as it is, and it still has none.
    run(&mut r, "aim 1 thru 3 at 0 2 0");
    assert_eq!(has_beam(&r), [1, 2]);
    run(&mut r, "place 1 off");
    assert_eq!(has_beam(&r), [2]);
}

#[test]
fn without_pan_and_tilt_in_degrees_the_beam_is_that_of_the_lamp() {
    let mut r = rigged();
    // The bar, and unit 5 that moves in tilt but not in degrees.
    run(&mut r, "place 4 thru 5 0 10 4");
    for line in ["f 5", "tilt 100%", "pan 100%"] {
        run(&mut r, line);
    }
    for n in [4, 5] {
        assert_eq!(beam(&r, n), json!([0.0, 0.0, -1.0]), "unit {n}");
    }
    run(&mut r, "turn 4 thru 5 45 0 0");
    for n in [4, 5] {
        beams(&r, n, [0.0, 1.0, -1.0]);
    }
    // Straight up, with nothing written as -0.
    run(&mut r, "turn 4 180 0 0");
    beams(&r, 4, [0.0, 0.0, 1.0]);
}

#[test]
fn the_beam_in_the_state_is_where_the_light_is_now() {
    let mut r = rigged();
    run(&mut r, "place 1 0 0 6");
    // At 45 degrees of tilt it goes upstage and down alike.
    for line in ["f 1", "tilt 45deg"] {
        run(&mut r, line);
    }
    beams(&r, 1, [0.0, 1.0, -1.0]);
    // An offset lies on top of the value and moves the beam.
    run(&mut r, "offset tilt -45deg");
    beams(&r, 1, [0.0, 0.0, -1.0]);
    run(&mut r, "offset off");
    beams(&r, 1, [0.0, 1.0, -1.0]);
}
