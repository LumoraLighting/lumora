//! Find the mix. All emitters and targets here are made up.

use lumora_desk::colour::{self, Grid, Xyz};
use lumora_desk::mix::*;
use lumora_desk::spectra::{Emitter, LampData, Quality};

/// A bell around `middle`, as points of a spectrum.
fn bell(middle: f64, width: f64, power: f64) -> Vec<(f64, f64)> {
    (0..=80)
        .map(|i| {
            let nm = 380.0 + 5.0 * f64::from(i);
            (nm, power * (-((nm - middle) / width).powi(2)).exp())
        })
        .collect()
}

fn lamp(spectra: Vec<Vec<(f64, f64)>>) -> LampData {
    let emitters = spectra
        .into_iter()
        .enumerate()
        .map(|(i, spectrum)| Emitter {
            attribute: format!("Made up {i}"),
            source: "made up".into(),
            date: "2026-01-01".into(),
            quality: Quality::Estimated,
            spectrum,
        })
        .collect();
    LampData::new("None".into(), "None".into(), "Test".into(), emitters).unwrap()
}

fn eight() -> LampData {
    lamp(vec![
        bell(450.0, 15.0, 0.8),
        bell(480.0, 20.0, 0.5),
        bell(520.0, 25.0, 0.7),
        bell(560.0, 60.0, 1.0),
        bell(595.0, 12.0, 0.6),
        bell(630.0, 14.0, 0.9),
        bell(660.0, 14.0, 0.5),
        bell(580.0, 110.0, 0.9),
    ])
}

fn made(lamp: &LampData, levels: &[f64]) -> Grid {
    let mut sum = [0.0; colour::COUNT];
    for (emitter, level) in lamp.emitters().iter().zip(levels) {
        for (sum, p) in sum.iter_mut().zip(colour::resample(&emitter.spectrum)) {
            *sum += p * level;
        }
    }
    sum
}

fn off(a: Xyz, b: Xyz) -> f64 {
    let (a, b) = (a.uv().unwrap(), b.uv().unwrap());
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn alike(a: &Grid, b: &Grid) -> f64 {
    let dot = |a: &Grid, b: &Grid| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

fn sound(found: &Mix) {
    assert!(found.levels.iter().all(|l| (0.0..=1.0).contains(l)));
    assert!(found.levels.contains(&1.0), "{:?}", found.levels);
    assert!((0.0..=100.0).contains(&found.score), "{}", found.score);
}

/// Some filters, all within what `eight` can make.
fn targets() -> Vec<Grid> {
    let open = colour::reference();
    let pink = colour::filtered(&colour::resample(&[
        (380.0, 0.6),
        (460.0, 0.6),
        (540.0, 0.3),
        (620.0, 0.9),
        (780.0, 0.9),
    ]));
    let blue = colour::filtered(&colour::resample(&[
        (380.0, 0.7),
        (470.0, 0.7),
        (560.0, 0.2),
        (780.0, 0.2),
    ]));
    vec![open, pink, blue]
}

#[test]
fn a_reachable_colour_is_hit_at_every_fader_position() {
    let lamp = eight();
    for target in targets() {
        for fader in [BRIGHTEST, 0.25, HYBRID, 0.75, SPECTRAL] {
            let found = mix(&lamp, &target, fader).unwrap();
            sound(&found);
            assert!(found.reached);
            let light = colour::xyz(&made(&lamp, &found.levels));
            assert!(off(light, colour::xyz(&target)) < 0.005);
        }
    }
}

#[test]
fn the_fader_goes_from_more_light_to_a_closer_spectrum() {
    let lamp = eight();
    for target in targets() {
        let mut before: Option<(f64, f64)> = None;
        for fader in [BRIGHTEST, HYBRID, SPECTRAL] {
            let levels = mix(&lamp, &target, fader).unwrap().levels;
            let spectrum = made(&lamp, &levels);
            let now = (colour::xyz(&spectrum).y, alike(&spectrum, &target));
            if let Some((light, likeness)) = before {
                assert!(now.0 <= light + 1e-9 && now.1 >= likeness - 1e-9);
            }
            before = Some(now);
        }
    }
}

#[test]
fn a_target_that_the_emitters_make_is_found_again() {
    let lamp = eight();
    let target = made(&lamp, &[0.5, 0.0, 0.25, 1.0, 0.0, 0.75, 0.0, 0.5]);
    let found = mix(&lamp, &target, SPECTRAL).unwrap();
    assert!(found.reached && found.score > 99.9, "{}", found.score);
}

#[test]
fn an_unreachable_colour_says_so_and_gives_the_nearest() {
    // Two emitters make only the colours on the line between them.
    let two = lamp(vec![bell(620.0, 15.0, 1.0), bell(660.0, 15.0, 1.0)]);
    let green = made(&lamp(vec![bell(520.0, 20.0, 1.0)]), &[1.0]);
    let one = lamp(vec![bell(590.0, 30.0, 1.0)]);
    for (lamp, target) in [(&two, green), (&one, green), (&eight(), green)] {
        for fader in [BRIGHTEST, SPECTRAL] {
            let found = mix(lamp, &target, fader).unwrap();
            sound(&found);
            if lamp.emitters().len() < 8 {
                assert!(!found.reached);
                assert!(found.score < 50.0);
            }
        }
    }
    // An emitter that is the target, at the very edge of what can be made.
    let found = mix(&two, &made(&two, &[1.0, 0.0]), HYBRID).unwrap();
    sound(&found);
    assert!(found.reached && found.score > 99.0);
}

#[test]
fn the_same_input_gives_the_same_output() {
    let lamp = eight();
    for target in targets() {
        assert_eq!(mix(&lamp, &target, HYBRID), mix(&lamp, &target, HYBRID));
    }
}

#[test]
fn thirty_two_emitters_some_of_them_alike() {
    let lamp = lamp(
        (0..32)
            .map(|i| bell(400.0 + 10.0 * f64::from(i / 2 * 2), 20.0, 1.0))
            .collect(),
    );
    for target in targets() {
        for fader in [BRIGHTEST, HYBRID, SPECTRAL] {
            let found = mix(&lamp, &target, fader).unwrap();
            sound(&found);
            assert!(found.reached);
        }
    }
}

#[test]
fn no_light_is_an_error_and_never_nan() {
    let lamp_of_eight = eight();
    let black = [0.0; colour::COUNT];
    assert!(mix(&lamp_of_eight, &black, HYBRID).is_err());
    let mut bad = colour::reference();
    bad[3] = f64::NAN;
    assert!(mix(&lamp_of_eight, &bad, HYBRID).is_err());
    assert!(mix(&lamp_of_eight, &colour::reference(), f64::NAN).is_err());
    // Infrared only, outside the grid.
    let unseen = lamp(vec![vec![(800.0, 1.0), (820.0, 1.0)]]);
    assert!(mix(&unseen, &colour::reference(), HYBRID).is_err());
    // One of them unseen is left dark.
    let some = lamp(vec![
        vec![(800.0, 1.0), (820.0, 1.0)],
        bell(580.0, 80.0, 1.0),
    ]);
    let found = mix(&some, &colour::reference(), HYBRID).unwrap();
    assert_eq!(found.levels, [0.0, 1.0]);
    // Very large and very small numbers.
    for power in [1e300, 1e-300] {
        let huge = lamp(vec![bell(450.0, 20.0, power), bell(580.0, 80.0, power)]);
        let mut target = colour::reference();
        target.iter_mut().for_each(|p| *p *= power);
        sound(&mix(&huge, &target, HYBRID).unwrap());
    }
}

fn every_position(lamp: &LampData, target: &Grid) -> Vec<Mix> {
    (0..=8)
        .map(|i| mix(lamp, target, f64::from(i) / 8.0).unwrap())
        .collect()
}

#[test]
fn two_of_the_same_emitter_are_both_full() {
    for middle in [450.0, 530.0, 580.0, 640.0] {
        let lamp = lamp(vec![bell(middle, 20.0, 1.0); 2]);
        let target = made(&lamp, &[1.0, 0.0]);
        for found in every_position(&lamp, &target) {
            assert!(found.reached);
            assert!(found.levels.iter().all(|&l| l > 1.0 - 1e-9), "{found:?}");
        }
    }
}

#[test]
fn a_target_of_one_emitter_among_near_duplicates() {
    // From about 1e-10 to 3e-9 apart in u′v′, and some further.
    for apart in [1e-13, 1e-7, 3e-7, 1e-6, 3e-6] {
        let lamp = lamp(
            (0..6)
                .map(|i| bell(580.0 + apart * f64::from(i), 30.0, 1.0))
                .collect(),
        );
        let target = made(&lamp, &[0.0, 0.0, 1.0]);
        for found in every_position(&lamp, &target) {
            sound(&found);
            assert!(found.reached);
            assert!(
                found.levels.iter().all(|&l| l > 0.999),
                "{apart}: {found:?}"
            );
        }
    }
}

#[test]
fn light_never_rises_along_the_fader() {
    // A fixed scatter of numbers from 0 to 1, the same on every run.
    let mut at = 0.0_f64;
    let mut next = move || {
        at = (at + 0.618_033_988_749_895).fract();
        (at * 97.0).fract()
    };
    for round in 0..150 {
        let mut spectra = Vec::new();
        for _ in 0..2 + round % 5 {
            let (middle, width) = (430.0 + 220.0 * next(), 12.0 + 60.0 * next());
            let power = 0.2 + next();
            spectra.push(bell(middle, width, power));
            // The same again, the same but weaker, or very nearly the same.
            match round % 4 {
                0 => spectra.push(bell(middle, width, power)),
                1 => spectra.push(bell(middle, width, power / 3.0)),
                2 => spectra.push(bell(middle + 1e-6 * next(), width, power)),
                _ => (),
            }
        }
        let lamp = lamp(spectra);
        let count = lamp.emitters().len();
        let mut levels = vec![0.0; count];
        levels[round % count] = 1.0;
        if round % 3 > 0 {
            levels.iter_mut().for_each(|l| *l += next());
        }
        let target = if round % 7 == 0 {
            colour::reference()
        } else {
            made(&lamp, &levels)
        };
        let light: Vec<f64> = every_position(&lamp, &target)
            .iter()
            .map(|found| colour::xyz(&made(&lamp, &found.levels)).y)
            .collect();
        assert!(light[0] >= light[8] * (1.0 - 1e-5), "{round}: {light:?}");
        assert!(
            light.windows(2).all(|w| w[1] <= w[0] * (1.0 + 1e-5)),
            "{round}: {light:?}"
        );
    }
}
