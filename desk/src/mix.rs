//! Find the mix: the emitter levels of one lamp type for one target spectrum.
//!
//! First the colour point. It is the colour of the target, or, when the
//! emitters cannot make that, the nearest colour in u′v′ that they can. All
//! mixes of one colour can be added and dimmed and keep that colour, so the
//! fader goes on a straight line between two of them:
//!
//! - Brightest gives the most light (CIE Y): a linear program, solved by the
//!   simplex method for variables with bounds.
//! - Spectral has the spectrum most like the target: the point of the cone of
//!   mixes that is nearest to the target, found by the non-negative least
//!   squares of Lawson and Hanson, with the colour as heavily weighted rows.
//!
//! Then the strongest emitter is brought to 1. From Brightest to Spectral the
//! light never rises and the likeness never falls.
//!
//! The score, 0 to 100, is a first proposal: 50 × (1 − Δu′v′ / 0.02), not
//! below 0, plus 50 × the cosine of the angle between the two spectra, each
//! taken as a list of values on the grid.

use crate::colour::{self, Grid, Xyz, COUNT};
use crate::spectra::LampData;

/// The fader position for the most light.
pub const BRIGHTEST: f64 = 0.0;
/// The fader position in the middle.
pub const HYBRID: f64 = 0.5;
/// The fader position for the spectrum most like the target.
pub const SPECTRAL: f64 = 1.0;
/// The colour is reached within this distance in u′v′.
pub const REACHED: f64 = 0.001;
/// The distance in u′v′ at which the colour gives no points.
const NO_POINTS: f64 = 0.02;
/// An emitter with less than this part of the most visible one is left dark.
const UNSEEN: f64 = 1e-6;
/// The weight of the colour rows in the least squares.
const WEIGHT: f64 = 1e3;

#[derive(Debug, Clone, PartialEq)]
pub struct Mix {
    /// 0 to 1, in the order of [`LampData::emitters`].
    pub levels: Vec<f64>,
    /// 0 to 100.
    pub score: f64,
    /// Whether the colour of the target could be made.
    pub reached: bool,
}

/// An emitter that gives visible light.
struct Source {
    /// Its place in the lamp data.
    place: usize,
    spectrum: Grid,
    light: Xyz,
}

/// The mix for `target`, a spectrum on the grid in any scale (for a filter,
/// [`colour::filtered`]). `fader` is from [`BRIGHTEST`] to [`SPECTRAL`];
/// a position outside is taken as the end.
pub fn mix(lamp: &LampData, target: &Grid, fader: f64) -> Result<Mix, String> {
    if fader.is_nan() {
        return Err("the fader position is not a number".into());
    }
    let fader = fader.clamp(BRIGHTEST, SPECTRAL);
    if target.iter().any(|&p| !p.is_finite() || p < 0.0) {
        return Err("the target has a value that is below zero or not finite".into());
    }
    let most = target.iter().copied().fold(0.0, f64::max);
    if most <= 0.0 {
        return Err("the target gives no light".into());
    }
    let target: Grid = std::array::from_fn(|i| target[i] / most);
    let wanted = colour::xyz(&target)
        .uv()
        .ok_or("the target gives no visible light")?;

    let sources = sources(lamp)?;
    let mut point = wanted;
    let mut brightest = most_light(&sources, point);
    if light(&sources, &brightest) <= 0.0 {
        let (near, pair) = nearest(&sources, wanted);
        point = near;
        brightest = most_light(&sources, point);
        // On the edge of what can be made, rounding can leave nothing.
        if light(&sources, &brightest) < light(&sources, &pair)
            || distance(&sources, &brightest, point) > REACHED
        {
            brightest = pair;
        }
    }
    full(&mut brightest);

    let mut spectral = most_alike(&sources, &target, point);
    full(&mut spectral);
    // Each end is the best at its own aim, also after rounding.
    if light(&sources, &spectral) <= 0.0
        || distance(&sources, &spectral, point) > REACHED
        || likeness(&sources, &spectral, &target) < likeness(&sources, &brightest, &target)
    {
        spectral.clone_from(&brightest);
    }
    if light(&sources, &spectral) > light(&sources, &brightest) {
        brightest.clone_from(&spectral);
    }

    let mut found: Vec<f64> = brightest
        .iter()
        .zip(&spectral)
        .map(|(b, s)| (1.0 - fader) * b + fader * s)
        .collect();
    full(&mut found);

    let off = distance(&sources, &found, wanted);
    let score = 50.0 * (1.0 - off / NO_POINTS).max(0.0)
        + 50.0 * likeness(&sources, &found, &target).clamp(0.0, 1.0);
    let mut levels = vec![0.0; lamp.emitters().len()];
    for (source, level) in sources.iter().zip(found) {
        levels[source.place] = level;
    }
    Ok(Mix {
        levels,
        score,
        reached: off <= REACHED,
    })
}

fn sources(lamp: &LampData) -> Result<Vec<Source>, String> {
    // One scale for all, so that no sum overflows.
    let most = lamp
        .emitters()
        .iter()
        .flat_map(|e| &e.spectrum)
        .fold(0.0, |most, &(_, p)| f64::max(most, p));
    let mut sources: Vec<Source> = lamp
        .emitters()
        .iter()
        .enumerate()
        .map(|(place, emitter)| {
            let points: Vec<_> = emitter
                .spectrum
                .iter()
                .map(|&(w, p)| (w, p / most))
                .collect();
            let spectrum = colour::resample(&points);
            let light = colour::xyz(&spectrum);
            Source {
                place,
                spectrum,
                light,
            }
        })
        .collect();
    let seen = sources.iter().map(|s| weight(s.light)).fold(0.0, f64::max);
    sources.retain(|s| weight(s.light) > UNSEEN * seen && s.light.y > 0.0);
    if sources.is_empty() {
        return Err("no emitter gives visible light".into());
    }
    Ok(sources)
}

/// The denominator of u′ and v′.
fn weight(light: Xyz) -> f64 {
    light.x + 15.0 * light.y + 3.0 * light.z
}

/// Two sums that are both zero for a mix with the colour `(u, v)`.
fn off_colour(light: Xyz, (u, v): (f64, f64)) -> [f64; 2] {
    [
        4.0 * light.x - u * weight(light),
        9.0 * light.y - v * weight(light),
    ]
}

/// CIE Y of a mix.
fn light(sources: &[Source], levels: &[f64]) -> f64 {
    sources.iter().zip(levels).map(|(s, l)| s.light.y * l).sum()
}

/// How far the colour of a mix is from a point. Infinite for no light.
fn distance(sources: &[Source], levels: &[f64], (u, v): (f64, f64)) -> f64 {
    let mut sum = Xyz {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    for (s, l) in sources.iter().zip(levels) {
        sum.x += s.light.x * l;
        sum.y += s.light.y * l;
        sum.z += s.light.z * l;
    }
    sum.uv()
        .map_or(f64::INFINITY, |(a, b)| (a - u).hypot(b - v))
}

/// The cosine between the spectrum of a mix and the target, 0 for no light.
fn likeness(sources: &[Source], levels: &[f64], target: &Grid) -> f64 {
    let made: Grid = std::array::from_fn(|i| {
        sources
            .iter()
            .zip(levels)
            .map(|(s, l)| s.spectrum[i] * l)
            .sum()
    });
    let length = dot(&made, &made).sqrt() * dot(target, target).sqrt();
    if length > 0.0 {
        dot(&made, target) / length
    } else {
        0.0
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Dims or raises a mix so that its strongest level is 1. No light stays so.
fn full(levels: &mut [f64]) {
    let most = levels.iter().copied().fold(0.0, f64::max);
    if most > 1e-9 {
        levels.iter_mut().for_each(|l| *l = (*l / most).max(0.0));
    } else {
        levels.fill(0.0);
    }
}

/// The colour nearest to `wanted` on a line between two emitters, or at one,
/// with the mix of the two that makes it.
fn nearest(sources: &[Source], wanted: (f64, f64)) -> ((f64, f64), Vec<f64>) {
    let points: Vec<(f64, f64)> = sources
        .iter()
        .map(|s| {
            let d = weight(s.light);
            (4.0 * s.light.x / d, 9.0 * s.light.y / d)
        })
        .collect();
    // Distance, the two emitters, how far from the first and the point.
    let mut best = (f64::INFINITY, 0, 0, 0.0, wanted);
    for (i, &(au, av)) in points.iter().enumerate() {
        for (j, &(bu, bv)) in points.iter().enumerate().skip(i) {
            let (du, dv) = (bu - au, bv - av);
            let length = du * du + dv * dv;
            let along = if length > 0.0 {
                (((wanted.0 - au) * du + (wanted.1 - av) * dv) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let at = (au + along * du, av + along * dv);
            let off = (at.0 - wanted.0).hypot(at.1 - wanted.1);
            if off < best.0 {
                best = (off, i, j, along, at);
            }
        }
    }
    let (_, i, j, along, at) = best;
    let mut levels = vec![0.0; sources.len()];
    levels[i] += (1.0 - along) / weight(sources[i].light);
    levels[j] += along / weight(sources[j].light);
    full(&mut levels);
    (at, levels)
}

/// The levels, each 0 to 1, with the most light among those of the colour.
///
/// The simplex method for variables with bounds, with Bland's rule against
/// going round. Two further variables, held at zero, are the first basis: all
/// emitters dark is a mix of every colour.
fn most_light(sources: &[Source], point: (f64, f64)) -> Vec<f64> {
    const SMALL: f64 = 1e-11;
    let count = sources.len();
    let rows: Vec<[f64; 2]> = sources.iter().map(|s| off_colour(s.light, point)).collect();
    let size = rows.iter().flatten().fold(0.0, |m, a| f64::max(m, a.abs()));
    let size = if size > 0.0 { size } else { 1.0 };
    let brightest = sources.iter().fold(0.0, |m, s| f64::max(m, s.light.y));
    let mut column: Vec<[f64; 2]> = rows.iter().map(|r| r.map(|a| a / size)).collect();
    column.extend([[1.0, 0.0], [0.0, 1.0]]);
    let gain = |j: usize| {
        if j < count {
            sources[j].light.y / brightest
        } else {
            0.0
        }
    };
    let top = |j: usize| if j < count { 1.0 } else { 0.0 };

    let mut basis = [count, count + 1];
    let mut upper = vec![false; count + 2];
    let mut value = [0.0; 2];
    for _ in 0..100 * (count + 2) {
        let [[a, c], [b, d]] = basis.map(|j| column[j]);
        let det = a * d - b * c;
        let solve = |[p, q]: [f64; 2]| [(d * p - b * q) / det, (a * q - c * p) / det];
        let mut rest = [0.0; 2];
        for j in (0..count).filter(|&j| upper[j] && !basis.contains(&j)) {
            rest[0] -= column[j][0];
            rest[1] -= column[j][1];
        }
        value = solve(rest);
        let [g, h] = basis.map(gain);
        let price = [(g * d - h * c) / det, (h * a - g * b) / det];
        let entering = (0..count).find(|&j| {
            let better = gain(j) - dot(&price, &column[j]);
            !basis.contains(&j)
                && if upper[j] {
                    better < -SMALL
                } else {
                    better > SMALL
                }
        });
        let Some(enter) = entering else { break };
        let way = if upper[enter] { -1.0 } else { 1.0 };
        let change = solve(column[enter]).map(|a| -way * a);
        // How far it can go: to its other bound, or until a basic one stops it.
        let mut step = 1.0;
        let mut leaving: Option<usize> = None;
        for k in 0..2 {
            let room = if change[k] < -SMALL {
                value[k] / -change[k]
            } else if change[k] > SMALL {
                (top(basis[k]) - value[k]) / change[k]
            } else {
                continue;
            };
            let room = room.max(0.0);
            if room < step || leaving.is_some_and(|l| room == step && basis[k] < basis[l]) {
                step = room;
                leaving = Some(k);
            }
        }
        match leaving {
            Some(k) => {
                upper[basis[k]] = change[k] > 0.0;
                basis[k] = enter;
            }
            None => upper[enter] = !upper[enter],
        }
    }
    let mut levels: Vec<f64> = (0..count).map(|j| f64::from(u8::from(upper[j]))).collect();
    for (j, value) in basis.into_iter().zip(value) {
        if j < count {
            levels[j] = value.clamp(0.0, 1.0);
        }
    }
    if levels.iter().all(|&l| l < 1e-9) {
        levels.fill(0.0);
    }
    levels
}

/// The levels, zero or more, of the colour whose spectrum is nearest to the
/// target at length 1. The nearest point of a cone is also the one at the
/// smallest angle.
fn most_alike(sources: &[Source], target: &Grid, point: (f64, f64)) -> Vec<f64> {
    let mut columns: Vec<Vec<f64>> = Vec::new();
    let mut lengths = Vec::new();
    for s in sources {
        let mut column = s.spectrum.to_vec();
        column.extend(off_colour(s.light, point).map(|a| WEIGHT * a));
        let length = dot(&column, &column).sqrt();
        column.iter_mut().for_each(|a| *a /= length);
        columns.push(column);
        lengths.push(length);
    }
    let size = dot(target, target).sqrt();
    let mut aim: Vec<f64> = target.iter().map(|p| p / size).collect();
    aim.resize(COUNT + 2, 0.0);
    let levels = non_negative(&columns, &aim);
    levels.iter().zip(lengths).map(|(l, n)| l / n).collect()
}

/// Lawson and Hanson: the `x`, none below zero, for which the sum of the
/// columns times `x` is nearest to `aim`. The columns have length 1.
fn non_negative(columns: &[Vec<f64>], aim: &[f64]) -> Vec<f64> {
    const SMALL: f64 = 1e-10;
    let mut x = vec![0.0; columns.len()];
    let mut used: Vec<usize> = Vec::new();
    for _ in 0..3 * columns.len() {
        let mut left = aim.to_vec();
        for &j in &used {
            for (left, a) in left.iter_mut().zip(&columns[j]) {
                *left -= a * x[j];
            }
        }
        let next = (0..columns.len())
            .filter(|j| !used.contains(j))
            .map(|j| (j, dot(&columns[j], &left)))
            .filter(|&(_, pull)| pull > SMALL)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((next, _)) = next else { break };
        used.push(next);
        while !used.is_empty() {
            let best = least_squares(columns, &used, aim);
            // The part of the way to `best` that keeps all at zero or more.
            let part = used
                .iter()
                .zip(&best)
                .filter(|(_, &b)| b <= 0.0)
                .map(|(&j, &b)| if x[j] > 0.0 { x[j] / (x[j] - b) } else { 0.0 })
                .min_by(f64::total_cmp);
            let Some(part) = part else {
                for (&j, b) in used.iter().zip(best) {
                    x[j] = b;
                }
                break;
            };
            for (&j, b) in used.iter().zip(best) {
                x[j] += part * (b - x[j]);
                if b <= 0.0 && x[j] <= SMALL {
                    x[j] = 0.0;
                }
            }
            used.retain(|&j| x[j] > 0.0);
        }
        // It could not be taken in: more rounds would only pick it again.
        if !used.contains(&next) {
            break;
        }
    }
    x
}

/// The weights of the used columns that are nearest to `aim`, by modified
/// Gram and Schmidt. A column that the ones before it make gets zero.
fn least_squares(columns: &[Vec<f64>], used: &[usize], aim: &[f64]) -> Vec<f64> {
    let count = used.len();
    let mut q: Vec<Vec<f64>> = used.iter().map(|&j| columns[j].clone()).collect();
    let mut r = vec![vec![0.0; count]; count];
    let mut left = aim.to_vec();
    let mut against = vec![0.0; count];
    for i in 0..count {
        let length = dot(&q[i], &q[i]).sqrt();
        if length <= 1e-9 {
            q[i].fill(0.0);
            continue;
        }
        r[i][i] = length;
        q[i].iter_mut().for_each(|a| *a /= length);
        let (done, later) = q.split_at_mut(i + 1);
        let unit = &done[i];
        for (k, other) in later.iter_mut().enumerate() {
            let along = dot(unit, other);
            r[i][i + 1 + k] = along;
            other
                .iter_mut()
                .zip(unit)
                .for_each(|(o, u)| *o -= along * u);
        }
        against[i] = dot(unit, &left);
        left.iter_mut()
            .zip(unit)
            .for_each(|(l, u)| *l -= against[i] * u);
    }
    let mut x = vec![0.0; count];
    for i in (0..count).rev() {
        if r[i][i] > 0.0 {
            x[i] = (against[i] - dot(&r[i][i + 1..], &x[i + 1..])) / r[i][i];
        }
    }
    x
}
