//! In-process synthetic atomic Set and frame rendering benchmark.
//! No desk, worker, socket, network route or physical output is opened.
//! cargo run --release -p lumora-engine --example pixel_batch_bench -- 30 32
//! Larger cases measure the in-process mixer only, NOT a supported wire size.
use std::time::Instant;

use lumora_engine::playback::Playback;
use lumora_engine::profile::{Attribute, Profile, Transition};
use lumora_engine::rig::{renderer, Types, Unit, Units};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{Do, Edit, Patched};

fn report(case: &str, samples: &mut [f64]) {
    samples.sort_by(f64::total_cmp);
    let at = |fraction: f64| {
        samples[((samples.len() as f64 * fraction).ceil() as usize - 1).min(samples.len() - 1)]
    };
    println!(
        "{case}: n={} p50={:.3} ms p95={:.3} ms max={:.3} ms",
        samples.len(),
        at(0.5),
        at(0.95),
        samples[samples.len() - 1]
    );
}

fn main() {
    let frames: usize = std::env::args()
        .nth(1)
        .map(|v| v.parse().expect("frame count"))
        .unwrap_or(30);
    assert!((1..=1000).contains(&frames), "frames must be 1..1000");
    let universes: u64 = std::env::args()
        .nth(2)
        .map(|v| v.parse().expect("universe count"))
        .unwrap_or(32);
    assert!((1..=512).contains(&universes), "universes must be 1..512");
    println!(
        "{universes} synthetic universes, {} RGBW pixels, {} keys (in-process only)",
        universes * 128,
        universes * 512
    );
    let attrs: Vec<Attribute> = (0..128)
        .flat_map(|cell| {
            ["cyan", "magenta", "yellow", "white"]
                .into_iter()
                .enumerate()
                .map(move |(j, name)| Attribute {
                    name: format!("{name}.{}", cell + 1),
                    coarse: (cell * 4 + j + 1) as u64,
                    fine: None,
                    default: 0,
                    transition: Transition::Fade,
                })
        })
        .collect();
    let profile = Profile::new("Synthetic", "128 RGBW cells", "performance", 512, &attrs).unwrap();
    let units: Units = (1..=universes)
        .map(|n| {
            (
                n,
                Unit {
                    fixture: format!("synthetic-strip-{n:02}"),
                    kind: "pixel".into(),
                    universe: n,
                    address: 1,
                    more: Vec::new(),
                },
            )
        })
        .collect();
    let keys: Vec<(String, String)> = units
        .values()
        .flat_map(|unit| attrs.iter().map(|a| (unit.fixture.clone(), a.name.clone())))
        .collect();
    let types = Types::from([("pixel".into(), profile)]);
    let playback = Playback::new(renderer(&units, &types).unwrap());
    let mut validation = Vec::new();
    for i in 0..frames + 3 {
        let start = Instant::now();
        for (u, a) in &keys {
            std::hint::black_box(playback.can_set_value(u, a, 54000)).unwrap();
        }
        if i >= 3 {
            validation.push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    report("dense validation only", &mut validation);
    let mut stage = Stage::new().unwrap();
    stage
        .act(
            Do::Edit(Box::new(Edit {
                whole: true,
                patch: Some(Patched { units, types }),
                ..Edit::default()
            })),
            0,
        )
        .unwrap();
    let mut now = 0;
    for (name, stride) in [("dense", 1), ("sparse", 64)] {
        let mut set = Vec::new();
        let mut tick = Vec::new();
        for i in 0..frames + 3 {
            let value = if i % 2 == 0 { 12500 } else { 54000 };
            let rows = keys
                .iter()
                .step_by(stride)
                .map(|(u, a)| (u.clone(), a.clone(), value))
                .collect();
            let start = Instant::now();
            stage.set(1, "pixel-bench", rows, vec![]).unwrap();
            let set_ms = start.elapsed().as_secs_f64() * 1000.;
            now += 25_000;
            let start = Instant::now();
            stage.tick(now).unwrap();
            let tick_ms = start.elapsed().as_secs_f64() * 1000.;
            assert_eq!(stage.frames().len(), universes as usize);
            if i >= 3 {
                set.push(set_ms);
                tick.push(tick_ms);
            }
        }
        report(&format!("{name} Set"), &mut set);
        report(&format!("{name} tick"), &mut tick);
    }
    let start = Instant::now();
    stage.set(1, "pixel-bench", vec![], keys).unwrap();
    let release_ms = start.elapsed().as_secs_f64() * 1000.;
    stage.tick(now + 25_000).unwrap();
    assert!(stage.frames().iter().flatten().all(|v| *v == 0));
    println!("release Set: {release_ms:.3} ms; all {universes} synthetic universes restored");
}
