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
