//! Export a bounded, fixed Spectra pixel conversion for one fixture kind.
//! Offline only: reads local profile/SPD data, writes JSON to stdout.
use lumora_desk::{mix, spectra};
use lumora_engine::{cells, profile::Profile};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

fn additive(name: &str, inverted: bool) -> bool {
    let kind = name
        .rsplit_once('_')
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(name, |(kind, _)| kind);
    matches!(
        kind,
        "red"
            | "green"
            | "blue"
            | "white"
            | "warm_white"
            | "cool_white"
            | "amber"
            | "lime"
            | "light_blue"
            | "cyan_led"
            | "blue_green"
            | "purple"
            | "pink"
            | "magenta_led"
            | "yellow_led"
            | "red_led"
            | "green_led"
            | "blue_led"
            | "white_led"
    ) || inverted && matches!(kind, "cyan" | "magenta" | "yellow")
        || (kind.starts_with("colour_add_") || kind.starts_with("colour_rgb_"))
            && kind
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn bounded(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(spectra::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > spectra::MAX_BYTES {
        return Err("file exceeds 4 MiB".into());
    }
    Ok(bytes)
}

fn calibration(
    profile: &Profile,
    lamp: &spectra::LampData,
    kind: &str,
) -> Result<serde_json::Value, String> {
    let label = format!("{} {}, {}", lamp.manufacturer(), lamp.model(), lamp.mode());
    if profile.label() != label {
        return Err("Spectra data does not match the profile manufacturer/model/mode".into());
    }
    if kind.is_empty() || kind.len() > 64 || !(3..=16).contains(&lamp.emitters().len()) {
        return Err("expected fixture kind and 3–16 additive emitter spectra".into());
    }
    let inverted: std::collections::BTreeSet<_> = profile.inverted().collect();
    // An export is one uniform emitter basis, used by matched cells. Do not
    // silently collapse different cell measurements into a single calibration.
    let mut names = std::collections::BTreeSet::new();
    for emitter in lamp.emitters() {
        if emitter.quality == spectra::Quality::Estimated || emitter.attribute.contains('.') {
            return Err(
                "export requires non-estimated, unindexed (uniform) emitter spectra".into(),
            );
        }
        names.insert(emitter.attribute.as_str());
    }
    // At least one real cell (or the whole fixture) must match every additive
    // channel. The renderer rechecks each actual pixel before output.
    let mut groups = BTreeMap::<Option<u64>, std::collections::BTreeSet<&str>>::new();
    for attribute in profile.names() {
        let (name, cell) = cells::split(attribute).map_or((attribute, None), |(n, c)| (n, Some(c)));
        if additive(name, inverted.contains(attribute)) {
            groups.entry(cell).or_default().insert(name);
        }
    }
    if !groups.values().any(|group| *group == names) {
        return Err(
            "spectra must cover the complete additive channel set of a profile cell".into(),
        );
    }
    let (matrix, reached) = mix::pixel_primaries(lamp)?;
    let rows: BTreeMap<_, _> = lamp
        .emitters()
        .iter()
        .zip(matrix)
        .map(|(emitter, row)| (emitter.attribute.as_str(), row))
        .collect();
    Ok(
        json!({"types": { (kind): {"spectra": {"revision": 1, "matrix": rows, "reached": reached}}}}),
    )
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let profile = args
        .next()
        .ok_or("usage: lumora-pixel-calibrate PROFILE.json SPECTRA.json")?;
    let lamp = args
        .next()
        .ok_or("usage: lumora-pixel-calibrate PROFILE.json SPECTRA.json")?;
    if args.next().is_some() {
        return Err("usage: lumora-pixel-calibrate PROFILE.json SPECTRA.json".into());
    }
    let path = Path::new(&profile);
    let kind = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("invalid fixture kind")?;
    let bytes = bounded(path)?;
    let profile = Profile::loads(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let lamp = spectra::LampData::read(&bounded(Path::new(&lamp))?)?;
    let value = calibration(&profile, &lamp, kind)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_desk::spectra::{Emitter, LampData, Quality};

    fn sample(quality: Quality) -> LampData {
        // Synthetic triangular spectra solely for solver tests, not lamp data.
        let emitters = [
            ("cyan", 630.0),
            ("magenta", 530.0),
            ("yellow", 460.0),
            ("white", 570.0),
        ]
        .into_iter()
        .map(|(attribute, nm)| Emitter {
            attribute: attribute.into(),
            source: "synthetic test".into(),
            date: "2026-01-01".into(),
            quality,
            spectrum: vec![(nm - 30.0, 0.0), (nm, 1.0), (nm + 30.0, 0.0)],
        })
        .collect();
        LampData::new(
            "Generic".into(),
            "RGBW".into(),
            "red, green, blue, white".into(),
            emitters,
        )
        .unwrap()
    }

    #[test]
    fn bounded_calibration_uses_real_solver_and_exact_profile() {
        let profile = Profile::loads(include_str!("../../../profiles/generic-rgbw.json")).unwrap();
        let data = sample(Quality::Measured);
        let value = calibration(&profile, &data, "generic-rgbw").unwrap();
        let spectra = &value["types"]["generic-rgbw"]["spectra"];
        let rows = spectra["matrix"].as_object().unwrap();
        assert_eq!(rows.len(), 4);
        let mut columns = [0.0; 3];
        let mut peak: f64 = 0.0;
        for row in rows.values() {
            let row = row.as_array().unwrap();
            let sum: f64 = row
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let v = v.as_f64().unwrap();
                    assert!((0.0..=1.0).contains(&v));
                    columns[i] += v;
                    v
                })
                .sum();
            assert!(sum <= 1.0 + 1e-12);
            peak = peak.max(sum);
        }
        assert!(columns.iter().all(|v| *v > 0.0));
        assert!((peak - 1.0).abs() < 1e-12);
        assert!(calibration(&profile, &sample(Quality::Estimated), "generic-rgbw").is_err());
        let other = Profile::loads(include_str!("../../../profiles/generic-rgb.json")).unwrap();
        assert!(calibration(&other, &data, "generic-rgb").is_err());
    }
}
