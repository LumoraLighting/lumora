//! The sums for aiming a lamp.
//!
//! x is to the right, y upstage and z up, in metres. All angles are in degrees.
//! A lamp is turned by R = Rz(rz) * Ry(ry) * Rx(rx), right handed, and its beam
//! goes along R * Rz(pan) * Rx(tilt) * (0, 0, -1). Pan and tilt are counted from
//! the middle of the range of the type, see [`Travel`]. A lamp that does not move
//! has the default [`Angles`].
//!
//! No function here returns NaN or infinity: what has no answer is `None`.

use std::cmp::Ordering;

use lumora_engine::profile::{Physical, Unit};

/// Room for rounding, in degrees, in metres and in parts of a unit vector.
const SLACK: f64 = 1e-9;

/// Where a lamp hangs and how it is turned.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lamp {
    pub position: [f64; 3],
    pub rx: f64,
    pub ry: f64,
    pub rz: f64,
}

/// Pan and tilt, counted from the middle of their ranges.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Angles {
    pub pan: f64,
    pub tilt: f64,
}

/// How far pan or tilt of a type can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Travel(Physical);

impl Travel {
    /// `None` if this is not a range in degrees.
    pub fn new(physical: Physical) -> Option<Self> {
        (physical.unit() == Unit::Degrees).then_some(Self(physical))
    }

    /// The angles go from minus this to this.
    pub fn half(&self) -> f64 {
        let (from, to) = self.0.ends();
        (to - from).abs() / 2.0
    }

    fn middle(&self) -> f64 {
        let (from, to) = self.0.ends();
        (from + to) / 2.0
    }

    /// The angle at a 16-bit value. It falls with the value if the range of
    /// the type is reversed.
    pub fn angle(&self, level: u16) -> f64 {
        self.0.at(level) - self.middle()
    }

    /// The 16-bit value that comes closest, or `None` outside the range.
    pub fn level(&self, angle: f64) -> Option<u16> {
        let (from, to) = self.0.ends();
        let real = self.middle() + self.within(angle)?;
        self.0.level(real.clamp(from.min(to), from.max(to)))
    }

    /// The angle itself, put on the end if rounding took it just past.
    fn within(&self, angle: f64) -> Option<f64> {
        let half = self.half();
        (angle.abs() <= half + SLACK).then(|| angle.clamp(-half, half))
    }

    /// Of the angle and its whole turns, the one in range nearest to `current`.
    fn nearest_turn(&self, angle: f64, current: f64) -> Option<f64> {
        let reach = self.half() + SLACK;
        let first = ((-reach - angle) / 360.0).ceil() as i32;
        let last = ((reach - angle) / 360.0).floor() as i32;
        (first..=last)
            .filter_map(|turn| self.within(angle + 360.0 * f64::from(turn)))
            // Of two equally near, the positive one.
            .min_by(|a, b| order((a - current).abs(), (b - current).abs()).then(order(*b, *a)))
    }
}

/// Which is less, where rounding alone does not make two numbers differ.
fn order(a: f64, b: f64) -> Ordering {
    if (a - b).abs() <= SLACK {
        Ordering::Equal
    } else {
        a.total_cmp(&b)
    }
}

/// The turn of the lamp as the rows of a matrix.
fn turn(lamp: &Lamp) -> [[f64; 3]; 3] {
    let (sx, cx) = lamp.rx.to_radians().sin_cos();
    let (sy, cy) = lamp.ry.to_radians().sin_cos();
    let (sz, cz) = lamp.rz.to_radians().sin_cos();
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

fn finite(all: &[f64]) -> bool {
    all.iter().all(|v| v.is_finite())
}

/// The way the beam goes, as a vector of length 1.
pub fn direction(lamp: &Lamp, angles: Angles) -> Option<[f64; 3]> {
    let (sp, cp) = angles.pan.to_radians().sin_cos();
    let (st, ct) = angles.tilt.to_radians().sin_cos();
    let own = [-sp * st, cp * st, -ct];
    let beam = turn(lamp).map(|row| row[0] * own[0] + row[1] * own[1] + row[2] * own[2]);
    finite(&beam).then_some(beam)
}

/// The pan and tilt that point the lamp at `target`, or `None` if it cannot.
///
/// Of all answers within the ranges this is the nearest to `current`: the one
/// where the larger of the two changes is smallest, as pan and tilt move at the
/// same time, and of equals the one with the smaller sum of the changes. If
/// that is equal too: positive tilt, then the smaller pan either way, then
/// positive pan. So lamps that are alike choose alike. A target on the axis that pan turns about leaves pan as it is. A target where
/// the lamp itself is has no answer.
pub fn aim(
    lamp: &Lamp,
    target: [f64; 3],
    current: Angles,
    pan: Travel,
    tilt: Travel,
) -> Option<Angles> {
    let to = [0, 1, 2].map(|i| target[i] - lamp.position[i]);
    let length = to[0].hypot(to[1]).hypot(to[2]);
    if !finite(&[length, current.pan, current.tilt]) || length <= SLACK {
        return None;
    }
    // The way to the target as the lamp sees it: the turn backwards.
    let r = turn(lamp);
    let own = [0, 1, 2].map(|i| (r[0][i] * to[0] + r[1][i] * to[1] + r[2][i] * to[2]) / length);
    if !finite(&own) {
        return None;
    }
    let side = own[0].hypot(own[1]);
    let answers = if side <= SLACK {
        let down = if own[2] < 0.0 { 0.0 } else { 180.0 };
        // Any pan will do, so the current one, or the end nearest to it.
        let kept = current.pan.clamp(-pan.half(), pan.half());
        [
            tilt.nearest_turn(down, current.tilt).map(|t| (kept, t)),
            None,
        ]
    } else {
        let p = (-own[0]).atan2(own[1]).to_degrees();
        let t = side.atan2(-own[2]).to_degrees();
        [(p, t), (p + 180.0, -t)].map(|(p, t)| {
            let p = pan.nearest_turn(p, current.pan)?;
            Some((p, tilt.nearest_turn(t, current.tilt)?))
        })
    };
    let changes = |(p, t): &(f64, f64)| {
        let (p, t) = ((p - current.pan).abs(), (t - current.tilt).abs());
        (p.max(t), p + t)
    };
    answers
        .into_iter()
        .flatten()
        .min_by(|a, b| {
            let (m, n) = (changes(a), changes(b));
            order(m.0, n.0)
                .then(order(m.1, n.1))
                .then((b.1 > SLACK).cmp(&(a.1 > SLACK)))
                .then(order(a.0.abs(), b.0.abs()))
                .then(order(b.0, a.0))
        })
        .map(|(pan, tilt)| Angles { pan, tilt })
}

/// Where the beam meets the floor, z = 0. `None` if it goes level or away from it.
pub fn floor(lamp: &Lamp, angles: Angles) -> Option<[f64; 3]> {
    let beam = direction(lamp, angles)?;
    let height = lamp.position[2];
    // Under the floor the beam has to go up. On it or over it, down.
    let towards = if height < 0.0 { beam[2] } else { -beam[2] };
    if towards <= SLACK {
        return None;
    }
    let far = -height / beam[2];
    let point = [
        lamp.position[0] + far * beam[0],
        lamp.position[1] + far * beam[1],
        0.0,
    ];
    finite(&point).then_some(point)
}
