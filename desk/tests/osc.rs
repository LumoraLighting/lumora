//! Reading OSC messages from datagrams.

use lumora_desk::controls::{check_input, MAX_PATH};
use lumora_desk::osc::{read, MAX_DATAGRAM};

/// A string as OSC has it: ended and filled with zeros.
fn string(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize((bytes.len() + 4) / 4 * 4, 0);
    bytes
}

fn message(path: &str, tags: &str, arguments: &[u8]) -> Vec<u8> {
    [&string(path)[..], &string(tags), arguments].concat()
}

fn float(number: f32) -> Option<Option<f32>> {
    let data = message("/a", ",f", &number.to_be_bytes());
    read(&data).map(|(_, value)| value)
}

fn int(number: i32) -> Option<Option<f32>> {
    let data = message("/a", ",i", &number.to_be_bytes());
    read(&data).map(|(_, value)| value)
}

#[test]
fn each_type_is_read() {
    assert_eq!(read(b"/go\0,\0\0\0"), Some(("/go", None)));
    assert_eq!(
        read(b"/fader/1\0\0\0\0,f\0\0\x3f\0\0\0"),
        Some(("/fader/1", Some(0.5)))
    );
    assert_eq!(read(b"/a\0\0,i\0\0\0\0\0\x01"), Some(("/a", Some(1.0))));
    assert_eq!(read(b"/a\0\0,T\0\0"), Some(("/a", Some(1.0))));
    assert_eq!(read(b"/a\0\0,F\0\0"), Some(("/a", Some(0.0))));
}

#[test]
fn a_value_is_kept_in_0_to_1() {
    for (number, kept) in [
        (0.0, 0.0),
        (0.25, 0.25),
        (1.0, 1.0),
        (1.5, 1.0),
        (-2.0, 0.0),
        (f32::MAX, 1.0),
        (f32::INFINITY, 1.0),
        (f32::NEG_INFINITY, 0.0),
    ] {
        assert_eq!(float(number), Some(Some(kept)), "{number}");
    }
    for (number, kept) in [(0, 0.0), (1, 1.0), (127, 1.0), (-1, 0.0)] {
        assert_eq!(int(number), Some(Some(kept)), "{number}");
    }
    assert_eq!(int(i32::MAX), Some(Some(1.0)));
    assert_eq!(int(i32::MIN), Some(Some(0.0)));
}

#[test]
fn what_is_not_a_number_is_refused() {
    assert_eq!(float(f32::NAN), None);
    assert_eq!(float(-f32::NAN), None);
    assert_eq!(float(f32::from_bits(0x7f80_0001)), None);
}

#[test]
fn the_path_is_one_that_can_be_mapped() {
    let longest = format!("/{}", "a".repeat(MAX_PATH - 1));
    let data = message(&longest, ",", &[]);
    assert_eq!(read(&data), Some((longest.as_str(), None)));
    let long = format!("{longest}a");
    for path in ["", "/", "a", "/a b", "/a\n", "/å", &long] {
        assert_eq!(read(&message(path, ",", &[])), None, "{path:?}");
    }
    assert_eq!(read(b"/\xff\0\0,\0\0\0"), None);
}

/// One message with each type that can follow the first argument.
fn every_type() -> Vec<u8> {
    let arguments = [
        &[0; 4][..],               // f
        &[0; 4],                   // i
        &string("text"),           // s
        &[0, 0, 0, 1, 9, 0, 0, 0], // b
        &[0; 8],                   // h
        &[0; 8],                   // t
        &[0; 8],                   // d
        &string(""),               // S
        &[0; 12],                  // c r m
    ]
    .concat();
    message(
        "/a",
        ",fisbhtdScrmTFNI[i]",
        &[&arguments[..], &[0; 4]].concat(),
    )
}

#[test]
fn further_arguments_are_not_used() {
    assert_eq!(read(&every_type()), Some(("/a", Some(0.0))));
    let two = message("/a", ",Tf", &f32::NAN.to_be_bytes());
    assert_eq!(read(&two), Some(("/a", Some(1.0))));
}

#[test]
fn truncated_data_gives_nothing() {
    let whole = [
        message("/fader/1", ",f", &0.5_f32.to_be_bytes()),
        message("/go", ",", &[]),
        every_type(),
    ];
    for data in whole {
        assert!(read(&data).is_some());
        for length in 0..data.len() {
            assert_eq!(read(&data[..length]), None, "{:?}", &data[..length]);
        }
    }
}

#[test]
fn malformed_data_gives_nothing() {
    let cases: [&[u8]; 12] = [
        // No type tag string.
        b"/a\0\0",
        // It does not start with a comma.
        b"/a\0\0f\0\0\0\0\0\0\0",
        // Padding that is not zeros.
        b"/a\0x,\0\0\0",
        b"/a\0\0,\0\0x",
        b"/a\0\0,Ts\0a\0\0x",
        b"/a\0\0,Tb\0\0\0\0\x01\x09\0\0x",
        // Bytes after the last argument.
        b"/a\0\0,\0\0\0\0\0\0\0",
        // A first argument of another type.
        b"/a\0\0,s\0\0a\0\0\0",
        // An unknown type after the first.
        b"/a\0\0,Tq\0",
        // Arrays that are not closed or not opened.
        b"/a\0\0,T[\0",
        b"/a\0\0,T]\0",
        // A blob with a negative length.
        b"/a\0\0,Tb\0\xff\xff\xff\xff",
    ];
    for data in cases {
        assert_eq!(read(data), None, "{data:?}");
    }
    // With zeros there, the string and the blob are taken.
    for data in [
        &b"/a\0\0,Ts\0a\0\0\0"[..],
        b"/a\0\0,Tb\0\0\0\0\x01\x09\0\0\0",
    ] {
        assert_eq!(read(data), Some(("/a", Some(1.0))), "{data:?}");
    }
    let huge = message("/a", ",Tb", &i32::MAX.to_be_bytes());
    assert_eq!(read(&huge), None);
}

#[test]
fn oversized_data_gives_nothing() {
    // The path and the tags take 8 bytes and the length of the blob 4.
    let sized = |length: usize| {
        let mut blob = (length as i32).to_be_bytes().to_vec();
        blob.resize(4 + length, 1);
        message("/a", ",Tb", &blob)
    };
    let most = sized(MAX_DATAGRAM - 12);
    assert_eq!(most.len(), MAX_DATAGRAM);
    assert_eq!(read(&most), Some(("/a", Some(1.0))));
    let more = sized(MAX_DATAGRAM - 8);
    assert_eq!(more.len(), MAX_DATAGRAM + 4);
    assert_eq!(read(&more), None);
}

#[test]
fn a_bundle_gives_nothing() {
    let inner = message("/a", ",T", &[]);
    let size = (inner.len() as i32).to_be_bytes();
    let bundle = [&string("#bundle")[..], &[0; 8], &size, &inner].concat();
    assert_eq!(read(&bundle), None);
}

#[test]
fn random_bytes_never_panic() {
    // Xorshift, so that a failure comes again.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    // Mostly what messages are made of, to get far into them.
    let some = b"\0\0\0\0\0\0/,#abfisTFNI[]htd\x01\x04\x3f\x7f\x80\xff";
    let valid = every_type();
    let mut taken = 0;
    for round in 0..200_000 {
        let mut data = match round % 4 {
            0 => (0..random(64)).map(|_| random(256) as u8).collect(),
            1 => (0..random(64)).map(|_| some[random(some.len())]).collect(),
            2 => {
                let mut data = string("/a");
                data.push(b',');
                data.extend((0..random(32)).map(|_| some[random(some.len())]));
                data
            }
            _ => valid.clone(),
        };
        if round % 4 == 3 {
            for _ in 0..1 + random(3) {
                let at = random(data.len());
                data[at] = some[random(some.len())];
            }
        }
        if let Some((path, value)) = read(&data) {
            taken += 1;
            assert_eq!(check_input(&format!("osc:{path}")), Ok(()));
            assert!(value.is_none_or(|v| (0.0..=1.0).contains(&v)));
        }
    }
    assert!(taken > 1000, "{taken}");
}
