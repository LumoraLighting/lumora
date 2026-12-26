//! Timecode and frame rates.

use lumora_desk::timecode::{offset_text, parse_offset, Rate, Timecode};

fn at(rate: Rate, text: &str) -> Timecode {
    Timecode::parse(rate, text).unwrap()
}

#[test]
fn rates() {
    // Name, numbers in a second, frames in a day, and when 01:00:00:00 is.
    let all = [
        (Rate::Fps23_976, "23.976", 24, 2_073_600, 3_603_600_000),
        (Rate::Fps24, "24", 24, 2_073_600, 3_600_000_000),
        (Rate::Fps25, "25", 25, 2_160_000, 3_600_000_000),
        (Rate::Fps29_97, "29.97", 30, 2_592_000, 3_603_600_000),
        (Rate::Fps29_97Drop, "29.97df", 30, 2_589_408, 3_599_996_400),
        (Rate::Fps30, "30", 30, 2_592_000, 3_600_000_000),
    ];
    assert_eq!(all.map(|a| a.0), Rate::ALL);
    for (rate, name, numbers, day, hour) in all {
        assert_eq!((rate.name(), Rate::named(name)), (name, Some(rate)));
        assert_eq!((rate.numbers(), rate.day()), (numbers, day));
        let sep = if rate.drops() { ';' } else { ':' };
        let text = format!("01:00:00{sep}00");
        assert_eq!(at(rate, &text).micros(), hour, "{name}");
        assert_eq!(at(rate, &text).to_string(), text);
        assert_eq!(Timecode::from_micros(rate, hour).to_string(), text);
    }
    assert_eq!(Rate::named("60"), None);
}

#[test]
fn dropped_numbers() {
    let df = Rate::Fps29_97Drop;
    for hour in 0..24 {
        for minute in 0..60 {
            for frame in 0..2 {
                let made = Timecode::new(df, hour, minute, 0, frame);
                assert_eq!(made.is_ok(), minute % 10 == 0, "{hour}:{minute} {frame}");
            }
            assert!(Timecode::new(df, hour, minute, 0, 2).is_ok());
            assert!(Timecode::new(df, hour, minute, 1, 0).is_ok());
        }
    }
    let next = |text| at(df, text).offset(1).to_string();
    assert_eq!(next("00:00:59;29"), "00:01:00;02");
    assert_eq!(next("00:09:59;29"), "00:10:00;00");
    assert_eq!(at(df, "00:10:00;00").frame(), 17_982);
    // All the numbers are there without drop frame.
    assert!(Timecode::new(Rate::Fps29_97, 0, 1, 0, 0).is_ok());
}

#[test]
fn impossible_numbers() {
    for rate in Rate::ALL {
        let frames = rate.numbers() as u8;
        assert!(Timecode::new(rate, 24, 0, 0, 0).is_err());
        assert!(Timecode::new(rate, 0, 60, 0, 0).is_err());
        assert!(Timecode::new(rate, 0, 0, 60, 0).is_err());
        assert!(Timecode::new(rate, 0, 0, 0, frames).is_err());
        assert!(Timecode::new(rate, 23, 59, 59, frames - 1).is_ok());
    }
    for text in [
        "",
        "1:00:00:00",
        "01:00:00",
        "01:00:00.00",
        "01;00:00:00",
        "01:00:00;00",
        "+1:00:00:00",
        "-01:00:00:00",
        "01:00:00:00 ",
        "24:00:00:00",
        "01:00:00:é",
    ] {
        assert!(Timecode::parse(Rate::Fps25, text).is_err(), "{text}");
    }
    assert!(Timecode::parse(Rate::Fps29_97Drop, "01:00:00:00").is_err());
    assert_eq!(
        Timecode::parse(Rate::Fps29_97Drop, "00:01:00;00").unwrap_err(),
        "no timecode 00:01:00;00 at 29.97df: drop frame leaves this number out"
    );
}

/// Counts through the numbers of a day one at a time, and holds each against
/// the frame and the time.
#[test]
fn a_whole_day() {
    for rate in Rate::ALL {
        let (num, den) = rate.per_second();
        let [mut h, mut m, mut s, mut f] = [0u8; 4];
        let mut frame = 0;
        while h < 24 {
            let code = Timecode::new(rate, h, m, s, f).unwrap();
            assert_eq!((code.frame(), code.parts()), (frame, [h, m, s, f]));
            // The first microsecond of the frame, and the one before it.
            let micros = code.micros();
            let parts = u64::from(frame) * u64::from(den) * 1_000_000;
            assert_eq!(micros as u64, parts.div_ceil(u64::from(num)));
            assert_eq!(Timecode::from_micros(rate, micros), code);
            assert_eq!(Timecode::from_micros(rate, micros - 1), code.offset(-1));
            frame += 1;
            f += 1;
            if u32::from(f) == rate.numbers() {
                (f, s) = (0, s + 1);
            }
            if s == 60 {
                (s, m) = (0, m + 1);
                if rate.drops() && m % 10 != 0 {
                    f = 2;
                }
            }
            if m == 60 {
                (m, h) = (0, h + 1);
            }
        }
        assert_eq!(frame, rate.day(), "{}", rate.name());
    }
}

#[test]
fn midnight() {
    for rate in Rate::ALL {
        let zero = Timecode::from_frame(rate, 0);
        let last = zero.offset(-1);
        assert_eq!(last.parts(), [23, 59, 59, rate.numbers() as u8 - 1]);
        assert_eq!(last.offset(1), zero);
        assert_eq!(Timecode::from_micros(rate, -1), last);
        assert_eq!(zero.frames_since(last), Some(1));
        assert_eq!(last.frames_since(zero), Some(rate.day() - 1));
        let day = i64::from(rate.day());
        assert_eq!(Timecode::from_frame(rate, -2 * day - 1), last);
        // The ends of the numbers do not overflow.
        assert_eq!(last.offset(i64::MAX), last.offset(i64::MAX % day));
        assert_eq!(last.offset(i64::MIN), last.offset(i64::MIN % day));
        for micros in [i64::MIN, i64::MAX] {
            assert!(Timecode::from_micros(rate, micros).frame() < rate.day());
        }
    }
    // A day of 29.97 drop frame is 86.4 ms short of 24 hours.
    let df = Rate::Fps29_97Drop;
    let late = Timecode::from_micros(df, 86_399_913_600);
    assert_eq!(late.to_string(), "00:00:00;00");
}

#[test]
fn offsets() {
    let rate = Rate::Fps25;
    let ten = parse_offset(rate, "00:00:10:00").unwrap();
    assert_eq!(ten, 250);
    assert_eq!(parse_offset(rate, "-00:00:10:00"), Ok(-250));
    let hour = at(rate, "01:00:00:00");
    assert_eq!(hour.offset(ten).to_string(), "01:00:10:00");
    assert_eq!(hour.offset(-ten).to_string(), "00:59:50:00");
    let start = at(rate, "00:00:05:00");
    assert_eq!(start.offset(-ten).to_string(), "23:59:55:00");
    for rate in Rate::ALL {
        for frames in [0, 1, -1, 1800, -17_982, i64::from(rate.day()) - 1] {
            assert_eq!(parse_offset(rate, &offset_text(rate, frames)), Ok(frames));
        }
        assert_eq!(
            offset_text(rate, -i64::from(rate.day())),
            offset_text(rate, 0)
        );
    }
    assert!(parse_offset(rate, "--00:00:10:00").is_err());
    assert!(parse_offset(Rate::Fps29_97Drop, "-00:01:00;00").is_err());
    assert_eq!(hour.frames_since(at(Rate::Fps24, "01:00:00:00")), None);
}
