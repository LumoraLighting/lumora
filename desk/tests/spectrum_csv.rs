//! Curves from CSV. All data here is made up.

use lumora_desk::spectrum_csv::*;
use lumora_desk::{gels, spectra};

fn spectrum(text: &str) -> Result<Vec<(f64, f64)>, String> {
    read_spectrum(text.as_bytes())
}

fn transmission(text: &str) -> Result<Vec<(f64, f64)>, String> {
    read_transmission(text.as_bytes())
}

/// Both kinds refuse it, each with a reason that has `why` in it.
fn both_refuse(rows: &str, why: &str) {
    for (error, kind) in [
        (spectrum(&format!("wavelength (nm),power\n{rows}")), "power"),
        (
            transmission(&format!("wavelength (nm),transmission (0-1)\n{rows}")),
            "transmission",
        ),
    ] {
        let error = error.unwrap_err();
        assert!(error.contains(why), "{kind}: {error}");
    }
}

fn refused(result: Result<Vec<(f64, f64)>, String>, why: &str) {
    let error = result.unwrap_err();
    assert!(error.contains(why), "{error}");
}

/// Rows every 0.2 nm, which all fit between the shortest and longest.
fn rows(count: usize) -> String {
    (0..count)
        .map(|i| format!("{:.1},0.5\n", 380.0 + 0.2 * i as f64))
        .collect()
}

#[test]
fn a_spectrum_keeps_its_scale() {
    let low = spectrum("wavelength (nm),power\n450,0.02\n460,0.25\n").unwrap();
    let high = spectrum("Wavelength (NM) , Power\r\n600,3\r\n610,40.5\r\n\r\n").unwrap();
    assert_eq!(low, [(450.0, 0.02), (460.0, 0.25)]);
    assert_eq!(high, [(600.0, 3.0), (610.0, 40.5)]);
    let emitter = |attribute: &str, spectrum| spectra::Emitter {
        attribute: attribute.into(),
        source: "made up".into(),
        date: "2026-01-02".into(),
        quality: spectra::Quality::Estimated,
        spectrum,
    };
    spectra::LampData::new(
        "Test".into(),
        "Test".into(),
        "Test".into(),
        vec![emitter("Blue", low), emitter("Red", high)],
    )
    .unwrap();
}

#[test]
fn a_transmission_from_either_scale() {
    let points = [(400.0, 0.0), (500.5, 0.5), (700.0, 1.0)];
    for text in [
        "wavelength (nm),transmission (0-1)\n400,0\n500.5,0.5\n700,1\n",
        "wavelength (nm);transmission (0–1)\n400;0\n500,5;0,5\n700;1\n",
        "wavelength (nm);transmission (%)\n400;0\n500.5;50\n700;100\n",
        "\u{feff}\"wavelength (nm)\";\"transmission (%)\"\n400;0\n500,5;50\n700;100",
    ] {
        assert_eq!(transmission(text).unwrap(), points, "{text}");
    }
    let curve = transmission("wavelength (nm),transmission (%)\n400,10\n700,90").unwrap();
    gels::Filter::new("1".into(), "a".into(), "made up".into(), Some(curve)).unwrap();
}

#[test]
fn the_header_is_refused() {
    let both = |header: &str, why: &str| {
        let text = format!("{header}\n400,0.1\n500,0.2\n");
        refused(spectrum(&text), why);
        refused(transmission(&text), why);
    };
    both("wavelength,power", "unit of the wavelength is missing");
    both("wavelength (um),power", "\"(um)\" is unknown");
    both("wavelength nm,power", "is unknown");
    both("nm,power", "first column");
    both("400,0.1", "first column");
    both("wavelength (nm)", "two columns");
    both("wavelength (nm),power,power", "two columns");
    both("wavelength (nm),value", "second column");
    both("wavelength (nm),transmission", "second column");
    refused(
        spectrum("wavelength (nm),transmission (%)\n400,1\n500,2"),
        "must be \"power\"",
    );
    refused(
        transmission("wavelength (nm),power\n400,1\n500,1"),
        "for a filter",
    );
    refused(spectrum("\n \n"), "empty");
    refused(read_spectrum(&[0xff, 0xfe]), "UTF-8");
    refused(read_transmission(&[0xff, 0xfe]), "UTF-8");
}

#[test]
fn rows_are_refused() {
    both_refuse("400,0.1\n500", "line 3: there are not two columns");
    // A decimal comma needs the semicolon.
    both_refuse("400,0,1\n500,0,2", "two columns");
    both_refuse("400,x\n500,0.2", "\"x\" is not a number");
    both_refuse("400,NaN\n500,0.2", "not a number");
    both_refuse("400,0.1\n500,inf", "not a number");
    both_refuse("", "fewer than two points");
    both_refuse("400,0.1", "fewer than two points");
    both_refuse("500,0.1\n400,0.2", "do not rise");
    both_refuse("400,0.1\n400,0.2", "do not rise");
    both_refuse("300,0.1\n500,0.2", "outside 360 to 830");
    both_refuse("400,0.1\n900,0.2", "outside 360 to 830");
    refused(
        spectrum("wavelength (nm);power\n400,5;1\n500;1.000"),
        "line 3: both decimal points and commas",
    );
    refused(
        spectrum("wavelength (nm),power\n400,-1\n500,1"),
        "below zero",
    );
    refused(
        spectrum("wavelength (nm),power\n400,0\n500,0"),
        "every power is zero",
    );
    for (scale, value, why) in [
        ("0-1", "1.5", "outside 0 to 1"),
        ("0-1", "-0.1", "outside 0 to 1"),
        ("%", "101", "outside 0 to 100"),
        ("%", "-1", "outside 0 to 100"),
    ] {
        let text = format!("wavelength (nm),transmission ({scale})\n400,0\n500,{value}");
        refused(transmission(&text), why);
    }
}

#[test]
fn too_much_is_refused_and_not_thinned() {
    let most = spectra::MAX_POINTS;
    let text = format!("wavelength (nm),power\n{}", rows(most));
    assert_eq!(spectrum(&text).unwrap().len(), most);
    let text = format!("wavelength (nm),transmission (0-1)\n{}", rows(most));
    assert_eq!(transmission(&text).unwrap().len(), gels::MAX_POINTS);
    both_refuse(&rows(most + 1), "at most 1000 points");
    both_refuse(&rows(MAX_ROWS), "at most 1000 points");
    both_refuse(&rows(MAX_ROWS + 1), "more than 2000 rows");
    both_refuse(&" ".repeat(MAX_BYTES), "larger than 1048576 bytes");
}
