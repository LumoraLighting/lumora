//! Colour sums. All spectra here are made up.

use lumora_desk::colour::*;

fn near((x, y): (f64, f64), (want_x, want_y): (f64, f64), within: f64) {
    assert!(
        (x - want_x).abs() < within && (y - want_y).abs() < within,
        "({x}, {y}) is not near ({want_x}, {want_y})"
    );
}

#[test]
fn equal_energy_is_in_the_middle() {
    let flat = resample(&[(380.0, 1.0), (780.0, 1.0)]);
    assert_eq!(flat, [1.0; COUNT]);
    let light = xyz(&flat);
    near(light.xy().unwrap(), (0.333, 0.333), 0.01);
    near(light.uv().unwrap(), (0.2105, 0.4737), 0.01);
}

#[test]
fn the_reference_is_a_black_body_at_3200_k() {
    near(xyz(&reference()).xy().unwrap(), (0.423, 0.399), 0.01);
    assert_eq!(reference(), black_body(3200.0));
}

#[test]
fn a_filter_that_passes_everything_gives_the_reference() {
    let open = resample(&[(380.0, 1.0), (780.0, 1.0)]);
    assert_eq!(filtered(&open), reference());
}

#[test]
fn a_filter_that_passes_nothing_gives_no_light() {
    let shut = resample(&[(380.0, 0.0), (780.0, 0.0)]);
    let light = xyz(&filtered(&shut));
    assert_eq!((light.x, light.y, light.z), (0.0, 0.0, 0.0));
    assert_eq!((light.xy(), light.uv()), (None, None));
    assert_eq!(light.srgb(xyz(&reference()).y), [0, 0, 0]);
    assert_eq!(light.srgb(0.0), [0, 0, 0]);
}

#[test]
fn resamples_on_straight_lines_and_is_zero_outside() {
    let grid = resample(&[(402.5, 1.0), (412.5, 3.0), (420.0, 3.0)]);
    // 400, 405, 410, 415, 420 and 425 nm.
    assert_eq!(grid[4..10], [0.0, 1.5, 2.5, 3.0, 3.0, 0.0]);
    assert_eq!(wavelength(4), 400.0);
    assert_eq!(wavelength(COUNT - 1), 780.0);
    assert_eq!(resample(&[]), [0.0; COUNT]);
}

#[test]
fn colours_for_the_screen() {
    let d65 = Xyz {
        x: 0.9505,
        y: 1.0,
        z: 1.089,
    };
    assert_eq!(d65.srgb(1.0), [255, 255, 255]);
    let red = xyz(&resample(&[(620.0, 1.0), (660.0, 1.0)]));
    let [r, g, b] = red.srgb(red.y);
    assert!(r == 255 && g < 60 && b < 60, "{r} {g} {b}");
}
