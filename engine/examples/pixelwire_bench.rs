//! Offline LPX1 decoder/commit latency. No network, mixer, DMX or live protocol.
use lumora_engine::pixelwire::{Dictionary, Receiver, MAX_KEYS};
use std::time::Instant;

fn frame(digest: &[u8; 32], kind: u8, seq: u64, values: u16, gone: u16) -> Vec<u8> {
    let mut f = b"LPX1".to_vec();
    f.push(kind);
    f.extend([7; 16]);
    f.extend(digest);
    f.extend(seq.to_be_bytes());
    f.extend(values.to_be_bytes());
    f.extend(gone.to_be_bytes());
    f
}
fn report(name: &str, bytes: usize, mut times: Vec<f64>) {
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[(q * times.len() as f64).ceil() as usize - 1];
    println!(
        "{name}: bytes={bytes}, n={}, p50={:.3} ms p95={:.3} ms max={:.3} ms",
        times.len(),
        at(0.5),
        at(0.95),
        times[times.len() - 1]
    );
}
fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .map(|v| v.parse().unwrap())
        .unwrap_or(100);
    assert!((1..=1000).contains(&n));
    for kind in [1, 2, 3] {
        let mut times = Vec::new();
        let mut bytes = 0;
        for i in 0..n + 3 {
            let d = Dictionary::new(
                (0..MAX_KEYS)
                    .map(|i| {
                        (
                            format!("strip-{:02}", i / 512),
                            format!("channel.{:03}", i % 512),
                        )
                    })
                    .collect(),
            )
            .unwrap();
            let digest = *d.digest();
            let mut initial = frame(&digest, 1, 1, MAX_KEYS as u16, 0);
            for _ in 0..MAX_KEYS {
                initial.extend(100u16.to_be_bytes());
            }
            let mut r = Receiver::new(d, [7; 16]);
            r.prepare(&initial).unwrap().commit();
            let mut next = match kind {
                1 => frame(&digest, 1, 2, MAX_KEYS as u16, 0),
                2 => frame(&digest, 2, 2, (MAX_KEYS / 64) as u16, 0),
                _ => frame(&digest, 3, 2, 0, 0),
            };
            if kind == 1 {
                for _ in 0..MAX_KEYS {
                    next.extend(200u16.to_be_bytes());
                }
            } else if kind == 2 {
                for slot in (0..MAX_KEYS).step_by(64) {
                    next.extend((slot as u16).to_be_bytes());
                    next.extend(200u16.to_be_bytes());
                }
            }
            bytes = next.len();
            let start = Instant::now();
            let txn = r.prepare(&next).unwrap();
            std::hint::black_box(txn.sets());
            std::hint::black_box(txn.releases());
            txn.commit();
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            if i >= 3 {
                times.push(elapsed);
            }
            assert_eq!(r.held()[0], if kind == 3 { None } else { Some(200) });
            assert_eq!(
                r.held()[1],
                match kind {
                    1 => Some(200),
                    2 => Some(100),
                    _ => None,
                }
            );
            assert_eq!(r.closed(), kind == 3);
        }
        report(
            match kind {
                1 => "dense",
                2 => "sparse",
                _ => "release",
            },
            bytes,
            times,
        );
    }
}
