//! Colour sums: from a spectrum to CIE XYZ, xy, u′v′ and sRGB.
//!
//! All sums are made on one grid, every 5 nm from 380 to 780 nm. The CIE 1931
//! 2° colour matching functions are the multi-lobe fit of Wyman, Sloan and
//! Shirley, "Simple Analytic Approximations to the CIE XYZ Color Matching
//! Functions", JCGT 2(2), 2013.

/// The first wavelength of the grid, in nm.
pub const FIRST: f64 = 380.0;
/// From one wavelength of the grid to the next, in nm.
pub const STEP: f64 = 5.0;
/// Wavelengths in the grid, the last one 780 nm.
pub const COUNT: usize = 81;
/// The colour temperature of the reference, in kelvin.
pub const REFERENCE_KELVIN: f64 = 3200.0;

/// A value for each wavelength of the grid.
pub type Grid = [f64; COUNT];

/// CIE XYZ. From [`xyz`] the scale is that of the spectrum, per nm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xyz {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// The wavelength in nm at a place in the grid.
pub fn wavelength(index: usize) -> f64 {
    FIRST + STEP * index as f64
}

/// Puts a spectrum or a transmission curve on the grid. The points are pairs
/// of wavelength in nm and value, by rising wavelength.
///
/// Each place of the grid gets the value at its own wavelength, on a straight
/// line between the two points around it, and zero before the first point and
/// after the last. So a filter passes nothing where its curve has no points.
/// Nothing is averaged: a peak narrower than the grid step can be missed.
pub fn resample(points: &[(f64, f64)]) -> Grid {
    std::array::from_fn(|index| {
        let at = wavelength(index);
        let after = points.partition_point(|&(w, _)| w < at);
        match points.get(after) {
            Some(&(w, value)) if w == at => value,
            Some(&(w, value)) if after > 0 => {
                let (before, start) = points[after - 1];
                start + (value - start) * (at - before) / (w - before)
            }
            _ => 0.0,
        }
    })
}

/// The spectrum of a black body, as 1 at 560 nm. `kelvin` is above zero.
pub fn black_body(kelvin: f64) -> Grid {
    // The second radiation constant, in nm K.
    const C2: f64 = 1.438_776_877e7;
    let power = |nm: f64| nm.powi(-5) / (C2 / (nm * kelvin)).exp_m1();
    let one = power(560.0);
    std::array::from_fn(|index| power(wavelength(index)) / one)
}

/// The light that filters are seen in: a black body at 3200 K.
pub fn reference() -> Grid {
    black_body(REFERENCE_KELVIN)
}

/// What a filter is to give: its transmission, 0 to 1, times the reference.
pub fn filtered(transmission: &Grid) -> Grid {
    let reference = reference();
    std::array::from_fn(|index| transmission[index] * reference[index])
}

/// The colour matching functions x̄, ȳ and z̄ at a wavelength in nm.
fn matching(nm: f64) -> [f64; 3] {
    // A Gaussian with one width below its middle and another above.
    let lobe = |middle: f64, below: f64, above: f64| {
        let t = (nm - middle) / if nm < middle { below } else { above };
        (-0.5 * t * t).exp()
    };
    [
        1.056 * lobe(599.8, 37.9, 31.0) + 0.362 * lobe(442.0, 16.0, 26.7)
            - 0.065 * lobe(501.1, 20.4, 26.2),
        0.821 * lobe(568.8, 46.9, 40.5) + 0.286 * lobe(530.9, 16.3, 31.1),
        1.217 * lobe(437.0, 11.8, 36.0) + 0.681 * lobe(459.0, 26.0, 13.8),
    ]
}

pub fn xyz(spectrum: &Grid) -> Xyz {
    let mut sum = [0.0; 3];
    for (index, power) in spectrum.iter().enumerate() {
        for (sum, weight) in sum.iter_mut().zip(matching(wavelength(index))) {
            *sum += power * weight * STEP;
        }
    }
    let [x, y, z] = sum;
    Xyz { x, y, z }
}

impl Xyz {
    /// The chromaticity x and y. `None` when there is no light.
    pub fn xy(self) -> Option<(f64, f64)> {
        let all = self.x + self.y + self.z;
        (all > 0.0).then_some((self.x / all, self.y / all))
    }

    /// The chromaticity u′ and v′ of CIE 1976. `None` when there is no light.
    pub fn uv(self) -> Option<(f64, f64)> {
        let all = self.x + 15.0 * self.y + 3.0 * self.z;
        (all > 0.0).then_some((4.0 * self.x / all, 9.0 * self.y / all))
    }

    /// The colour for the screen, as sRGB. `white` is the Y that is shown as
    /// full brightness: for a filter, the Y of the reference.
    ///
    /// The white of the screen is D65 and there is no adaptation to it, so the
    /// reference looks orange. A colour that is too bright is dimmed as a
    /// whole. A part that the screen cannot show (below zero) becomes zero.
    pub fn srgb(self, white: f64) -> [u8; 3] {
        if white <= 0.0 {
            return [0; 3];
        }
        let Xyz { x, y, z } = self;
        let linear = [
            3.2406 * x - 1.5372 * y - 0.4986 * z,
            -0.9689 * x + 1.8758 * y + 0.0415 * z,
            0.0557 * x - 0.2040 * y + 1.0570 * z,
        ]
        .map(|part| (part / white).max(0.0));
        let most = linear.into_iter().fold(1.0, f64::max);
        linear.map(|part| {
            let part = part / most;
            let coded = if part <= 0.003_130_8 {
                12.92 * part
            } else {
                1.055 * part.powf(1.0 / 2.4) - 0.055
            };
            (coded * 255.0).round() as u8
        })
    }
}
