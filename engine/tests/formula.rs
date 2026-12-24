use lumora_engine::formula::Formula;

const FULL: u16 = u16::MAX;

fn of(text: &str) -> Result<Formula, String> {
    Formula::new("test/it", "It", text)
}

/// In percent.
fn at(text: &str, under: u16, own: u16) -> u16 {
    let up = |v: u16| (u32::from(v) * u32::from(FULL) / 100) as u16;
    let out = of(text).unwrap().at(up(under), up(own), FULL);
    (f64::from(out) / f64::from(FULL) * 100.0).round() as u16
}

#[test]
fn it_does_the_sums() {
    for (text, expected) in [
        ("under", 20),
        ("own", 60),
        ("there", 100),
        ("under + own * 0.5", 50),
        ("(under + own) * 0.5", 40),
        ("own - under - 0.1", 30),
        ("own / under / 10", 30),
        ("-under + own", 40),
        ("own - -under", 80),
        ("min(own, max(under, .3))", 30),
        ("abs(under - own)", 40),
        ("sqrt(0.25)", 50),
        // Cut off, and never a failure.
        ("under - own", 0),
        ("own + own", 100),
        ("1 / 0 + 0.5", 50),
        ("sqrt(under - own)", 0),
        ("99999999999999999999 * 99999999999999999999", 100),
    ] {
        assert_eq!(at(text, 20, 60), expected, "{text}");
    }
    assert_eq!(of("there").unwrap().at(0, 0, 500), 500);
    // Nothing is lost on the way.
    assert!((0..=FULL).all(|v| of("own").unwrap().at(0, v, 0) == v));
}

#[test]
fn what_makes_no_sense_is_refused() {
    let long = "1+".repeat(150) + "1";
    let deep = "(".repeat(60) + "1" + &")".repeat(60);
    let minus = "-".repeat(100) + "1";
    let waits = "1+(".repeat(30) + "1" + &")".repeat(30);
    for text in [
        "",
        " ",
        "under own",
        "(own",
        "own)",
        "min(own)",
        "max(1, 2, 3)",
        "sin(1)",
        "own +",
        "* 2",
        "1.2.3",
        "own; 2",
        "Under",
        "æ",
        "()",
        "abs own",
        &long,
        &deep,
        &minus,
        &waits,
    ] {
        assert!(of(text).is_err(), "{text}");
    }
    assert!(Formula::new("", "It", "1").is_err());
    assert!(Formula::new("a/b", "a\nb", "1").is_err());
}

/// Whatever is accepted gives a value, also with odd input.
#[test]
fn random_words_never_break_it() {
    let words = [
        "under", "own", "there", "+", "-", "*", "/", "(", ")", ",", "min(", "max(", "abs(",
        "sqrt(", "0", "1", "0.5",
    ];
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut accepted = 0;
    for _ in 0..200_000 {
        let text: Vec<&str> = (0..1 + random(9))
            .map(|_| words[random(words.len())])
            .collect();
        if let Ok(f) = of(&text.join(" ")) {
            accepted += 1;
            for (under, own) in [(0, 0), (FULL, 0), (0, FULL), (FULL, FULL)] {
                f.at(under, own, FULL);
            }
        }
    }
    assert!(accepted > 1000, "{accepted}");
}
