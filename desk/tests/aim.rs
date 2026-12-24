use lumora_desk::aim::{aim, direction, floor, Angles, Lamp, Travel};
use lumora_engine::profile::{Physical, Unit};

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
