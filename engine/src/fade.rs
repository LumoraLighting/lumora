//! Deterministic fades. Port of `lumora/fade.py`.
//!
//! Time is always an argument in integer microseconds; no clock is read. All
//! maths is exact integer maths. The distance `|end - start| * progress` is
//! rounded half up and applied toward the end value.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub const MAX_VALUE: i64 = 0xFFFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A value outside 0..=65535.
    ValueRange,
    /// A negative time where Python requires `>= 0`.
    NegativeTime,
    UnknownCurve(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::ValueRange => write!(f, "value out of range"),
            Error::NegativeTime => write!(f, "time must not be negative"),
            Error::UnknownCurve(c) => write!(f, "unknown curve: {c:?}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Curve {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Snap,
    /// To the end, and three smaller bounces back from it. Only key frames have
    /// it: the name is not read, as `lumora/fade.py` does not have it.
    Bounce,
}

impl Curve {
    pub fn name(self) -> &'static str {
        match self {
            Curve::Linear => "linear",
            Curve::EaseIn => "ease-in",
            Curve::EaseOut => "ease-out",
            Curve::EaseInOut => "ease-in-out",
            Curve::Snap => "snap",
            Curve::Bounce => "bounce",
        }
    }
}

impl FromStr for Curve {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "linear" => Ok(Curve::Linear),
            "ease-in" => Ok(Curve::EaseIn),
            "ease-out" => Ok(Curve::EaseOut),
            "ease-in-out" => Ok(Curve::EaseInOut),
            "snap" => Ok(Curve::Snap),
            other => Err(Error::UnknownCurve(other.to_string())),
        }
    }
}

/// Fade timing in microseconds (all `>= 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FadeSettings {
    pub delay_us: i64,
    pub up_us: i64,
    pub down_us: i64,
    pub curve: Curve,
}

fn check_value(v: i64) -> Result<(), Error> {
    if (0..=MAX_VALUE).contains(&v) {
        Ok(())
    } else {
        Err(Error::ValueRange)
    }
}

fn check_time(v: i64) -> Result<(), Error> {
    if v >= 0 {
        Ok(())
    } else {
        Err(Error::NegativeTime)
    }
}

/// `floor(dist * num / den + 1/2)` for `0 <= num <= den`, `den > 0`, without
/// overflow (bitwise long division; `num` and `den` may use all 128 bits).
fn mul_div_round(dist: u64, num: u128, den: u128) -> u128 {
    // This is nearly all of them, and there can be many in a frame.
    let doubled = num
        .checked_mul(2 * u128::from(dist))
        .and_then(|n| n.checked_add(den));
    if let (Some(n), Some(d)) = (doubled, den.checked_mul(2)) {
        return match (u64::try_from(n), u64::try_from(d)) {
            (Ok(n), Ok(d)) => u128::from(n / d),
            _ => n / d,
        };
    }
    let (mut q, mut r) = (0u128, 0u128);
    for bit in (0..64).rev() {
        q <<= 1;
        let (r2, carry) = r.overflowing_add(r);
        if carry || r2 >= den {
            r = r2.wrapping_sub(den);
            q += 1;
        } else {
            r = r2;
        }
        if (dist >> bit) & 1 == 1 {
            let (r2, carry) = r.overflowing_add(num);
            if carry || r2 >= den {
                r = r2.wrapping_sub(den);
                q += 1;
            } else {
                r = r2;
            }
        }
    }
    let (twice, carry) = r.overflowing_add(r);
    if carry || twice >= den {
        q + 1
    } else {
        q
    }
}

#[allow(clippy::too_many_arguments)]
fn value(
    start: i64,
    end: i64,
    elapsed: i128,
    delay_us: i64,
    up_us: i64,
    down_us: i64,
    curve: Curve,
) -> Result<u16, Error> {
    check_value(start)?;
    check_value(end)?;
    check_time(delay_us)?;
    check_time(up_us)?;
    check_time(down_us)?;
    let x = elapsed - i128::from(delay_us);
    if x < 0 || start == end {
        return Ok(start as u16);
    }
    let d = i128::from(if end > start { up_us } else { down_us });
    if d == 0 || x >= d {
        return Ok(end as u16);
    }
    if curve == Curve::Snap {
        return Ok(start as u16);
    }
    // 0 < x < d < 2^63, so everything below fits in u128.
    let (x, d) = (x as u128, d as u128);
    if curve == Curve::Bounce {
        let (num, den) = bounce(x, d);
        let step = mul_div_round(start.abs_diff(end), num, den) as i64;
        return Ok(apply(start, end, step));
    }
    let den = d * d;
    let num = match curve {
        Curve::Linear => {
            // x/d exactly; keep the denominator small.
            let step = mul_div_round(start.abs_diff(end), x, d) as i64;
            return Ok(apply(start, end, step));
        }
        Curve::EaseIn => x * x,
        Curve::EaseOut => den - (d - x) * (d - x),
        Curve::EaseInOut => {
            if 2 * x < d {
                2 * x * x
            } else {
                den - 2 * (d - x) * (d - x)
            }
        }
        Curve::Snap | Curve::Bounce => unreachable!(),
    };
    let step = mul_div_round(start.abs_diff(end), num, den) as i64;
    Ok(apply(start, end, step))
}

/// How far a bounce is after `x` of `d`, as a fraction. Four parabolas, the
/// first to the end and the others down from it and back.
fn bounce(x: u128, d: u128) -> (u128, u128) {
    // So that 64 * d * d fits.
    let shift = if d >> 60 == 0 { 0 } else { 3 };
    let (x, d) = (x >> shift, d >> shift);
    // In parts of 1 / (8 * d): where it is, where the parabola is lowest and
    // how high that is.
    let at = 22 * x;
    let (low, height) = match at {
        _ if at < 8 * d => (0, 0),
        _ if at < 16 * d => (12 * d, 48),
        _ if at < 20 * d => (18 * d, 60),
        _ => (21 * d, 63),
    };
    let from = at.abs_diff(low);
    (from * from + height * d * d, 64 * d * d)
}

fn apply(start: i64, end: i64, step: i64) -> u16 {
    (if end > start {
        start + step
    } else {
        start - step
    }) as u16
}

/// The 16-bit value `elapsed_us` after the fade was triggered.
pub fn fade_value(
    start: i64,
    end: i64,
    elapsed_us: i64,
    delay_us: i64,
    up_us: i64,
    down_us: i64,
    curve: Curve,
) -> Result<u16, Error> {
    value(
        start,
        end,
        i128::from(elapsed_us),
        delay_us,
        up_us,
        down_us,
        curve,
    )
}

/// Immutable running fade; `retarget` returns a new `Fade`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fade {
    start: i64,
    end: i64,
    t0_us: i64,
    delay_us: i64,
    up_us: i64,
    down_us: i64,
    curve: Curve,
}

impl Fade {
    pub fn new(
        start: i64,
        end: i64,
        t0_us: i64,
        delay_us: i64,
        up_us: i64,
        down_us: i64,
        curve: Curve,
    ) -> Result<Self, Error> {
        check_value(start)?;
        check_value(end)?;
        check_time(delay_us)?;
        check_time(up_us)?;
        check_time(down_us)?;
        Ok(Fade {
            start,
            end,
            t0_us,
            delay_us,
            up_us,
            down_us,
            curve,
        })
    }

    /// Where it came from.
    pub fn start(&self) -> u16 {
        self.start as u16
    }

    pub fn value_at(&self, now_us: i64) -> u16 {
        // Fields were validated in `new`, so this cannot fail.
        value(
            self.start,
            self.end,
            i128::from(now_us) - i128::from(self.t0_us),
            self.delay_us,
            self.up_us,
            self.down_us,
            self.curve,
        )
        .unwrap_or(self.start as u16)
    }

    /// Start a new fade from the current value at `now_us` (no jump).
    pub fn retarget(
        &self,
        now_us: i64,
        new_end: i64,
        delay_us: i64,
        up_us: i64,
        down_us: i64,
        curve: Curve,
    ) -> Result<Fade, Error> {
        Fade::new(
            i64::from(self.value_at(now_us)),
            new_end,
            now_us,
            delay_us,
            up_us,
            down_us,
            curve,
        )
    }
}
