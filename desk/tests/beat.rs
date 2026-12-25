//! The beat of a sound against `vectors/beat.json` (from `tools/beat_vectors.js`,
//! which runs `ui/beats.js`).

use lumora_desk::beat::{scaled, Estimate, Frame, Frames, Tracker};
use serde_json::Value;

/// The samples, as whole numbers. Keep it as in `tools/beat_vectors.js`.
fn sound(rate: i64, kind: &str, parts: &[Vec<i64>]) -> Vec<i64> {
    let mut seed: u32 = 2_463_534_242;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        i64::from(seed % 32768) - 16384
    };
    let (mut out, click, wave) = (Vec::new(), rate / 10, rate / 80);
    for part in parts {
        let or = |i: usize, other: i64| part.get(i).copied().unwrap_or(other);
        let (bpm, seconds, div) = (part[0], part[1], or(2, 1));
        let (weak, soft, bed) = (or(3, 1), or(4, 1), or(5, 256));
        for i in 0..seconds * rate {
            let noise = random();
            out.push(match kind {
                "noise" => noise,
                "silence" => 0,
                _ => {
                    let since = (i * bpm + rate * 60 - rate / 4 * bpm) % (rate * 60) / bpm;
                    let tone = (((since % wave) * 4 - wave * 2).abs() - wave) * 16384 / wave;
                    let mut hit = if since < click {
                        (tone + noise / 2) * (click - since) / click / soft
                    } else {
                        0
                    };
                    if (i * bpm + rate * 60 - rate / 4 * bpm) / (rate * 60) % 2 == 0 {
                        hit /= weak;
                    }
                    (hit + noise / bed) / div
                }
            });
        }
    }
    out
}

struct Case {
    rate: u32,
    kind: String,
    parts: Vec<Vec<i64>>,
    samples: Vec<f32>,
    /// What beats.js said, four times a second.
    estimates: Vec<Option<(f64, f64)>>,
}

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../vectors/beat.json")).unwrap()
}

fn cases() -> Vec<Case> {
    let all = vectors();
    let cases = all["cases"].as_array().unwrap().iter();
    cases
        .map(|c| {
            let rate = c["rate"].as_i64().unwrap();
            let kind = c["kind"].as_str().unwrap().to_string();
            let parts: Vec<Vec<i64>> = serde_json::from_value(c["parts"].clone()).unwrap();
            let whole = sound(rate, &kind, &parts);
            let sum: i64 = whole.iter().zip((1..=7).cycle()).map(|(v, w)| v * w).sum();
            assert_eq!(
                Some(sum),
                c["sum"].as_i64(),
                "the sound of {kind} {parts:?}"
            );
            Case {
                rate: rate as u32,
                kind,
                parts,
                samples: whole.iter().map(|&v| v as f32 / 32768.0).collect(),
                estimates: serde_json::from_value(c["estimates"].clone()).unwrap(),
            }
        })
        .collect()
}

/// Frames of the samples, given in pieces of these lengths in turn.
fn frames(rate: u32, samples: &[f32], pieces: &[usize]) -> Vec<Frame> {
    let mut frames = Frames::new(rate);
    let (mut out, mut rest) = (Vec::new(), samples);
    for &length in pieces.iter().cycle() {
        if rest.is_empty() {
            break;
        }
        let (piece, more) = rest.split_at(length.min(rest.len()));
        out.extend(frames.push(piece));
        rest = more;
    }
    out
}

fn estimates(rate: u32, frames: &[Frame]) -> Vec<Option<Estimate>> {
    let mut tracker = Tracker::new(Frames::new(rate).rate());
    let mut out = Vec::new();
    for (i, &frame) in frames.iter().enumerate() {
        tracker.add(frame);
        if (i + 1) % 25 == 0 {
            out.push(tracker.estimate());
        }
    }
    out
}

/// That the tempo is `bpm`, and the beat where the sound has one, `end`
/// seconds into a part that began with it.
fn right(found: Estimate, bpm: i64, end: f64) {
    let period = 60.0 / bpm as f64;
    assert!((found.tempo - bpm as f64).abs() < 1.0, "{bpm}: {found:?}");
    let off = (end - found.beat - 0.25) / period;
    let off = (off - off.round()).abs() * period;
    assert!(off < 0.02, "{bpm}: {off} s off, {found:?}");
}

#[test]
fn hears_what_beats_js_hears() {
    for case in cases() {
        let name = format!("{} {:?} at {}", case.kind, case.parts, case.rate);
        let found = estimates(case.rate, &frames(case.rate, &case.samples, &[4096]));
        assert_eq!(found.len(), case.estimates.len(), "{name}");
        for (i, (mine, theirs)) in found.iter().zip(&case.estimates).enumerate() {
            match (mine, theirs) {
                (None, None) => {}
                (Some(e), Some((tempo, beat))) => {
                    assert!((e.tempo - tempo).abs() < 1e-6, "{name}, {i}: {e:?}");
                    assert!((e.beat - beat).abs() < 1e-6, "{name}, {i}: {e:?}");
                }
                _ => panic!("{name}, {i}: {mine:?} but beats.js {theirs:?}"),
            }
        }
        if case.kind == "noise" || case.kind == "silence" {
            assert!(found.iter().all(Option::is_none), "{name}");
        }
        if case.kind != "beats" {
            continue;
        }
        // At the end of each part, the last whole second of which is heard.
        let mut seconds = 0;
        for part in &case.parts {
            let (bpm, long) = (part[0], part[1]);
            seconds += long;
            let last = found[seconds as usize * 4 - 1].expect(&name);
            right(last, bpm, long as f64);
        }
    }
}

#[test]
fn gives_the_same_in_pieces_of_any_length() {
    for case in cases() {
        if case.kind != "beats" || ![96, 120].contains(&case.parts[0][0]) {
            continue;
        }
        let whole = frames(case.rate, &case.samples, &[case.samples.len()]);
        assert_eq!(whole.len(), case.samples.len() / (case.rate as usize / 100));
        for pieces in [&[1][..], &[128], &[441], &[479, 0, 1, 5000, 3]] {
            assert!(
                frames(case.rate, &case.samples, pieces) == whole,
                "{pieces:?}"
            );
        }
    }
}

#[test]
fn halves_and_doubles_as_beats_js_does() {
    let found = Estimate {
        tempo: 120.0,
        beat: 10.1,
    };
    for case in vectors()["scaled"].as_array().unwrap() {
        let made = scaled(found, case[0].as_f64().unwrap(), case[1].as_f64());
        assert_eq!(Some(made.tempo), case[2]["tempo"].as_f64(), "{case}");
        assert_eq!(Some(made.beat), case[2]["beat"].as_f64(), "{case}");
    }
}

#[test]
fn gives_nothing_at_a_rate_that_it_cannot_use() {
    let samples = [0.5; 4096];
    for rate in [0, 1, 49, 99, 1_000_001, u32::MAX] {
        let mut frames = Frames::new(rate);
        assert!(frames.push(&samples).is_empty(), "{rate}");
        assert_eq!(frames.rate(), 0.0, "{rate}");
    }
    let frame = Frames::new(48000).push(&samples)[0];
    for rate in [f64::NAN, f64::INFINITY, -100.0, 0.0, 1e-9, 49.0, 1e300] {
        let mut tracker = Tracker::new(rate);
        assert_eq!(tracker.estimate(), None, "{rate}");
        for _ in 0..1000 {
            tracker.add(frame);
        }
        assert_eq!(tracker.estimate(), None, "{rate}");
    }
    // The lowest and highest rates that are used.
    for rate in [100, 150, 1_000_000] {
        let mut frames = Frames::new(rate);
        let mut tracker = Tracker::new(frames.rate());
        for _ in 0..1000 {
            for frame in frames.push(&vec![0.5; rate as usize / 100]) {
                tracker.add(frame);
            }
        }
        assert_eq!(tracker.estimate(), None, "{rate}");
    }
}

#[test]
fn counts_a_sample_that_is_no_number_as_silence() {
    let mut samples: Vec<f32> = (0..4800).map(|i| (i % 7) as f32 / 8.0).collect();
    let mut silent = samples.clone();
    for (at, v) in [
        (5, f32::NAN),
        (900, f32::INFINITY),
        (901, f32::NEG_INFINITY),
    ] {
        samples[at] = v;
        silent[at] = 0.0;
    }
    let heard = frames(48000, &samples, &[128]);
    assert_eq!(heard, frames(48000, &silent, &[128]));
    assert!(heard.iter().all(|f| (f.low + f.all + f.level).is_finite()));
}
