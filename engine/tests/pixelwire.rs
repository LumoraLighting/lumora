//! Synthetic frames only. Both paths use the production Stage mixer.
use lumora_engine::pixelwire::Dictionary;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{Do, Edit, Patched};

fn patch() -> Do {
    let unit = Unit {
        fixture: "one".into(),
        kind: "ltx".into(),
        universe: 1,
        address: 1,
        more: vec![],
    };
    let profile =
        Profile::loads(include_str!("../../profiles/robe-iforte-ltx-mode-1.json")).unwrap();
    Do::Edit(Box::new(Edit {
        whole: true,
        patch: Some(Patched {
            units: Units::from([(1, unit)]),
            types: Types::from([("ltx".into(), profile)]),
        }),
        ..Default::default()
    }))
}

#[test]
fn same_picture_and_release_on_disconnect_cut_wrong_map_and_patch() {
    let keys = vec![("one".to_owned(), "dimmer".to_owned())];
    let dictionary = Dictionary::new(keys.clone()).unwrap();
    let mut full = b"LPX1\x01".to_vec();
    full.extend([2; 16]);
    full.extend(dictionary.digest());
    full.extend(1u64.to_be_bytes());
    full.extend([0, 1, 0, 0, 0xff, 0xff]);
    for failure in 0..4 {
        let mut stage = Stage::new().unwrap();
        let mut original = Stage::new().unwrap();
        for s in [&mut stage, &mut original] {
            s.act(patch(), 0).unwrap();
        }
        stage.register_pixels(1, keys.clone(), [2; 16]).unwrap();
        stage.apply_pixels(1, "pixel", &full).unwrap();
        original
            .set(
                1,
                "pixel",
                vec![("one".into(), "dimmer".into(), 65535)],
                vec![],
            )
            .unwrap();
        stage.tick(0).unwrap();
        original.tick(0).unwrap();
        assert_eq!(stage.frames(), original.frames());
        let mut next = full.clone();
        next[60] = 2;
        // Runner::set_id sends this edit when saving the current show.
        stage
            .act(
                Do::Edit(Box::new(Edit {
                    show: Some("saved".into()),
                    ..Default::default()
                })),
                1,
            )
            .unwrap();
        stage.apply_pixels(1, "pixel", &next).unwrap();
        stage.tick(1).unwrap();
        assert_eq!(stage.frames(), original.frames());
        next[60] = 3;
        match failure {
            0 => stage.leave(1).unwrap(),
            1 => {
                next.pop();
                assert!(stage.apply_pixels(1, "pixel", &next).is_err());
            }
            2 => {
                next[21] ^= 1;
                assert!(stage.apply_pixels(1, "pixel", &next).is_err());
            }
            _ => {
                stage.act(patch(), 1).unwrap();
                stage.apply_pixels(1, "pixel", &next).unwrap();
                stage.tick(2).unwrap();
                assert_eq!(stage.frames(), original.frames());
                stage.leave(1).unwrap();
            }
        }
        original.leave(1).unwrap();
        stage.tick(25000).unwrap();
        original.tick(25000).unwrap();
        assert_eq!(stage.frames(), original.frames());
    }
}

#[test]
fn full_delta_and_release_have_the_same_priority_as_json() {
    let keys = vec![
        ("one".to_owned(), "dimmer".to_owned()),
        ("two".to_owned(), "dimmer".to_owned()),
    ];
    let dictionary = Dictionary::new(keys.clone()).unwrap();
    let frame = |seq: u64, kind: u8, body: &[u8]| {
        let mut bytes = b"LPX1".to_vec();
        bytes.push(kind);
        bytes.extend([4; 16]);
        bytes.extend(dictionary.digest());
        bytes.extend(seq.to_be_bytes());
        bytes.extend(body);
        bytes
    };
    for remove in [false, true] {
        let mut binary = Stage::new().unwrap();
        let mut json = Stage::new().unwrap();
        for stage in [&mut binary, &mut json] {
            let Do::Edit(mut edit) = patch() else {
                unreachable!()
            };
            let units = &mut edit.patch.as_mut().unwrap().units;
            let mut second = units[&1].clone();
            second.fixture = "two".into();
            second.universe = 2;
            units.insert(2, second);
            stage.act(Do::Edit(edit), 0).unwrap();
        }
        let same = |a: &mut Stage, b: &mut Stage, t| {
            a.tick(t).unwrap();
            b.tick(t).unwrap();
            assert_eq!(a.frames(), b.frames());
        };
        let row = |i: usize, value| (keys[i].0.clone(), keys[i].1.clone(), value);
        binary.register_pixels(1, keys.clone(), [4; 16]).unwrap();
        binary
            .apply_pixels(1, "map", &frame(1, 1, &[0, 2, 0, 0, 0, 1, 255, 255]))
            .unwrap();
        json.set(1, "map", vec![row(0, 1), row(1, 65535)], vec![])
            .unwrap();
        for stage in [&mut binary, &mut json] {
            stage.set(2, "other", vec![row(1, 1000)], vec![]).unwrap();
            if remove {
                stage.act(patch(), 1).unwrap();
            }
        }
        same(&mut binary, &mut json, 100);
        binary
            .apply_pixels(1, "map", &frame(2, 1, &[0, 2, 0, 0, 128, 0, 255, 255]))
            .unwrap();
        json.set(1, "map", vec![row(0, 32768)], vec![]).unwrap();
        same(&mut binary, &mut json, 200);
        binary
            .apply_pixels(1, "map", &frame(3, 2, &[0, 1, 0, 1, 0, 0, 64, 0, 0, 1]))
            .unwrap();
        json.set(1, "map", vec![row(0, 16384)], vec![keys[1].clone()])
            .unwrap();
        for stage in [&mut binary, &mut json] {
            stage.leave(2).unwrap();
        }
        same(&mut binary, &mut json, 300);
        binary
            .apply_pixels(1, "map", &frame(4, 3, &[0; 4]))
            .unwrap();
        json.leave(1).unwrap();
        same(&mut binary, &mut json, 400);
    }
}

#[test]
fn connected_pixel_sender_can_continue_after_takeover() {
    let keys = vec![("one".to_owned(), "dimmer".to_owned())];
    let mut sender = Stage::new().unwrap();
    let mut other = Stage::new().unwrap();
    for stage in [&mut sender, &mut other] {
        stage.act(patch(), 0).unwrap();
        stage.tick(0).unwrap();
    }
    let mut frame = b"LPX1\x01".to_vec();
    frame.extend([5; 16]);
    frame.extend(Dictionary::new(keys.clone()).unwrap().digest());
    frame.extend(1u64.to_be_bytes());
    frame.extend([0, 1, 0, 0, 0, 1]);
    sender.register_pixels(1, keys, [5; 16]).unwrap();
    sender.apply_pixels(1, "map", &frame).unwrap();
    sender
        .take_over(
            lumora_engine::stage::Transfer {
                show: other.loaded().edit(),
                live: other.keep(),
                offset_us: 0,
            },
            0,
        )
        .unwrap();
    frame[60] = 2;
    frame[65] = 255;
    sender.apply_pixels(1, "map", &frame).unwrap();
    sender.tick(25000).unwrap();
    assert_ne!(sender.frames(), other.frames());
}
