//! Several cue lists at the same time, with literal expected values.

use std::collections::BTreeMap;

use std::sync::Arc;

use lumora_engine::cues::{time_of, CueList, Times};
use lumora_engine::effects::{random, random_place};
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::formula::Formula;
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::patch::Patch;
use lumora_engine::playback::{Mix, Playback, Shape};
use lumora_engine::profile::{Attribute, Profile, Renderer, Transition, FRAME_SIZE};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{decode, encode, Answer, Ask, Do, Rhythm};

const S: i64 = 1_000_000;
const NOW: FadeSettings = fade(0);
const TEN: FadeSettings = fade(10 * S);

const fn fade(us: i64) -> FadeSettings {
    FadeSettings {
        delay_us: 0,
        up_us: us,
        down_us: us,
        curve: Curve::Linear,
    }
}

/// `dimmer` and `red` fade from 0, `gobo` snaps.
fn playback() -> Playback {
    let attribute = |name: &str, coarse, transition| Attribute {
        name: name.into(),
        coarse,
        fine: None,
        default: 0,
        transition,
    };
    let attributes = [
        attribute("dimmer", 1, Transition::Fade),
        attribute("red", 2, Transition::Fade),
        attribute("gobo", 3, Transition::Snap),
    ];
    let profile = Profile::new("Synth", "Test", "3ch", 3, &attributes).unwrap();
    let mut patch = Patch::new();
    patch.add("f", 1, 1, 3).unwrap();
    let profiles = BTreeMap::from([("f".to_string(), profile)]);
    Playback::new(Renderer::new(&patch, &profiles).unwrap())
}

type Set<'a> = &'a [(&'a str, u16)];

fn cues(all: &[Set]) -> CueList {
    let mut cues = CueList::new();
    for (i, set) in all.iter().enumerate() {
        let changes: Vec<_> = set
            .iter()
            .map(|(a, v)| ("f", *a, Some(i64::from(*v))))
            .collect();
        let number = (i + 1).to_string();
        cues.add_cue(&number, &number, &changes).unwrap();
    }
    cues
}

fn get(p: &Playback, t: i64, attribute: &str) -> Option<u16> {
    let key = ("f".to_string(), attribute.to_string());
    p.values_at(t).unwrap().get(&key).copied()
}

fn dimmer(p: &Playback, t: i64) -> Option<u16> {
    get(p, t, "dimmer")
}

#[test]
fn the_list_started_last_wins_and_gives_back() {
    let mut p = playback();
    let song = cues(&[&[("dimmer", 40_000), ("red", 100)]]);
    let hall = cues(&[&[("dimmer", 20_000)]]);
    p.go(1, &song, 0, NOW).unwrap();
    p.go(2, &hall, 0, TEN).unwrap();
    assert_eq!(dimmer(&p, 0), Some(40_000));
    assert_eq!(dimmer(&p, 5 * S), Some(30_000));
    assert_eq!(dimmer(&p, 10 * S), Some(20_000));
    assert_eq!(get(&p, 10 * S, "red"), Some(100));
    // Release fades back to the song, not to the default.
    p.release(2, 20 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 20 * S), Some(20_000));
    assert_eq!(dimmer(&p, 25 * S), Some(30_000));
    assert_eq!(dimmer(&p, 30 * S), Some(40_000));
    assert_eq!(p.current_cue(1), Some("1"));
    assert_eq!(p.current_cue(2), None);
    assert!(!p.status(30 * S).unwrap().fading);
    // The one under it can be released first.
    p.go(2, &hall, 30 * S, NOW).unwrap();
    p.release(1, 30 * S, NOW).unwrap();
    assert_eq!(dimmer(&p, 30 * S), Some(20_000));
    p.release(2, 40 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 45 * S), Some(10_000));
    assert_eq!(dimmer(&p, 50 * S), None);
}

#[test]
fn a_cue_takes_back_only_what_it_sets() {
    let mut p = playback();
    let song = cues(&[
        &[("dimmer", 40_000), ("red", 100)],
        &[("red", 200)],
        &[("dimmer", 40_000)],
    ]);
    let hall = cues(&[&[("dimmer", 20_000)]]);
    p.go(1, &song, 0, NOW).unwrap();
    p.go(2, &hall, 0, NOW).unwrap();
    // Cue 2 only tracks the dimmer.
    p.go(1, &song, S, NOW).unwrap();
    assert_eq!(dimmer(&p, S), Some(20_000));
    assert_eq!(get(&p, S, "red"), Some(200));
    // Cue 3 sets it, to the value that it had in this list.
    p.go(1, &song, 2 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 2 * S), Some(20_000));
    assert_eq!(dimmer(&p, 7 * S), Some(30_000));
    assert_eq!(dimmer(&p, 12 * S), Some(40_000));
    // Now the hall is under the song, and releasing it cannot be seen.
    p.release(2, 20 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 25 * S), Some(40_000));
}

#[test]
fn a_release_follows_what_is_under_it() {
    let mut p = playback();
    let song = cues(&[&[("dimmer", 40_000)], &[("dimmer", 0)]]);
    let hall = cues(&[&[("dimmer", 20_000)]]);
    p.go(1, &song, 0, NOW).unwrap();
    p.go(2, &hall, 0, NOW).unwrap();
    p.release(2, 0, TEN).unwrap();
    // The song goes out while the hall fades to it.
    p.go(1, &song, 5 * S, NOW).unwrap();
    assert_eq!(dimmer(&p, 10 * S), Some(0));
    assert_eq!(p.previous_cue(1, &song).unwrap(), "1");
}

#[test]
fn a_level_scales_only_the_dimmers_of_its_list() {
    let mut p = playback();
    let song = cues(&[&[("dimmer", 40_000), ("red", 100)]]);
    let hall = cues(&[&[("dimmer", 20_000)]]);
    p.set_level(1, 32_768);
    p.go(1, &song, 0, NOW).unwrap();
    assert_eq!(dimmer(&p, 0), Some(20_000));
    assert_eq!(get(&p, 0, "red"), Some(100));
    p.go(2, &hall, 0, NOW).unwrap();
    assert_eq!(dimmer(&p, 0), Some(20_000));
    p.set_level(2, 0);
    assert_eq!(dimmer(&p, 0), Some(0));
    p.set_level(2, 65_535);
    p.set_level(1, 65_535);
    p.release(2, 0, NOW).unwrap();
    assert_eq!(dimmer(&p, 0), Some(40_000));
}

#[test]
fn snapping_attributes_do_not_fade_between_lists() {
    let mut p = playback();
    p.go(1, &cues(&[&[("gobo", 1000)]]), 0, TEN).unwrap();
    p.go(2, &cues(&[&[("gobo", 9000)]]), 0, TEN).unwrap();
    assert_eq!(get(&p, 1, "gobo"), Some(9000));
    p.release(2, S, TEN).unwrap();
    let after = get(&p, 20 * S, "gobo");
    assert_eq!(after, Some(1000));
    for t in 0..12 {
        let v = get(&p, S + t * S, "gobo").unwrap();
        assert!(v == 1000 || v == 9000, "{v}");
    }
}

#[test]
fn a_list_hides_the_effects_under_it() {
    let mut p = playback();
    let effect = cues(&[&[
        ("dimmer", 0),
        ("dimmer.amount", 65_535),
        ("dimmer.to", 65_535),
        ("dimmer.speed", 6000),
    ]]);
    let still = cues(&[&[("dimmer", 20_000)]]);
    let out = |p: &mut Playback, t| {
        let mut frames = [[0; FRAME_SIZE]; 1];
        p.render_into(t, &mut frames).unwrap();
        frames[0][0]
    };
    p.go(1, &effect, 0, NOW).unwrap();
    let mut seen: Vec<u8> = (0..40).map(|i| out(&mut p, i * S / 40)).collect();
    seen.sort_unstable();
    assert!(seen[0] < 10 && seen[39] > 245);
    p.go(2, &still, S, NOW).unwrap();
    assert!((40..80).all(|i| out(&mut p, i * S / 40) == 78));
    assert!(p.effect_targets().is_empty());
    p.release(2, 2 * S, NOW).unwrap();
    let mut seen: Vec<u8> = (80..120).map(|i| out(&mut p, i * S / 40)).collect();
    seen.sort_unstable();
    assert!(seen[0] < 10 && seen[39] > 245);
    // An effect in the list on top moves what is under it.
    let mut p = playback();
    p.go(1, &still, 0, NOW).unwrap();
    let on_top = cues(&[&[
        ("dimmer.amount", 65_535),
        ("dimmer.to", 65_535),
        ("dimmer.speed", 6000),
    ]]);
    p.go(2, &on_top, 0, NOW).unwrap();
    let mut seen: Vec<u8> = (0..40).map(|i| out(&mut p, i * S / 40)).collect();
    seen.sort_unstable();
    assert!((78..85).contains(&seen[0]) && seen[39] > 245);
}

#[test]
fn a_higher_priority_wins_whatever_is_started_last() {
    let mut p = playback();
    let song = cues(&[&[("dimmer", 40_000)], &[("dimmer", 50_000)]]);
    let hall = cues(&[&[("dimmer", 20_000)]]);
    p.set_priority(2, 6, 0, NOW).unwrap();
    p.go(2, &hall, 0, NOW).unwrap();
    p.go(1, &song, 0, NOW).unwrap();
    p.goto(1, &song, "2", 0, TEN).unwrap();
    assert_eq!(dimmer(&p, 5 * S), Some(20_000));
    // Release fades to where the song has gone in the meantime.
    p.release(2, 10 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 15 * S), Some(35_000));
    assert_eq!(dimmer(&p, 20 * S), Some(50_000));
    p.go(2, &hall, 20 * S, NOW).unwrap();
    // A change of priority on stage fades, both ways.
    p.set_priority(2, 4, 20 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 20 * S), Some(20_000));
    assert_eq!(dimmer(&p, 25 * S), Some(35_000));
    assert_eq!(dimmer(&p, 30 * S), Some(50_000));
    p.goto(2, &hall, "1", 30 * S, NOW).unwrap();
    assert_eq!(dimmer(&p, 30 * S), Some(50_000));
    p.set_priority(2, 9, 30 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 35 * S), Some(35_000));
    assert_eq!(dimmer(&p, 40 * S), Some(20_000));
}

#[test]
fn effects_fade_with_the_priority() {
    let mut p = playback();
    let effect = cues(&[&[("dimmer.amount", 60_000), ("dimmer.to", 65_535)]]);
    let still = cues(&[&[("dimmer", 20_000)]]);
    p.go(1, &effect, 0, NOW).unwrap();
    p.go(2, &still, 0, NOW).unwrap();
    let amount = |p: &Playback, t| get(p, t, "dimmer.amount").unwrap();
    assert_eq!(amount(&p, 0), 0);
    p.set_priority(2, 4, 0, TEN).unwrap();
    assert_eq!(amount(&p, 0), 0);
    assert_eq!(amount(&p, 10 * S), 60_000);
    p.set_priority(1, 3, 10 * S, TEN).unwrap();
    assert_eq!(amount(&p, 10 * S), 60_000);
    assert_eq!(amount(&p, 20 * S), 0);
    p.set_priority(2, 2, 20 * S, TEN).unwrap();
    assert_eq!(amount(&p, 20 * S), 0);
    assert_eq!(amount(&p, 30 * S), 60_000);
    assert_eq!(dimmer(&p, 30 * S), Some(20_000));
}

#[test]
fn what_is_stored_on_stage_stays_there() {
    let mut p = playback();
    let song = cues(&[&[("dimmer", 40_000), ("red", 100)]]);
    p.go(2, &cues(&[&[("dimmer", 20_000), ("red", 1)]]), 0, NOW)
        .unwrap();
    p.go(1, &song, 0, NOW).unwrap();
    let new = cues(&[&[("dimmer", 30_000), ("red", 2)]]);
    let key = ("f".to_string(), "dimmer".to_string());
    let stored = |cue: &str| (cue.to_string(), [key.clone()].into());
    p.refresh(2, &new, Some(&stored("7")), 0).unwrap();
    assert_eq!(dimmer(&p, 0), Some(40_000));
    // Also when it already had the value, and nothing but what was stored.
    p.refresh(2, &new, Some(&stored("1")), 0).unwrap();
    assert_eq!(dimmer(&p, 0), Some(30_000));
    assert_eq!(get(&p, 0, "red"), Some(100));
}

/// A cue's own times go for groups and attributes, their effects and cells, and
/// also for what the cue releases.
#[test]
fn own_times_apply_to_their_part_of_a_cue() {
    let mut p = playback();
    let mut list = cues(&[&[("dimmer", 60_000), ("red", 60_000)]]);
    list.add_cue(
        "2",
        "2",
        &[("f", "dimmer", None), ("f", "red", Some(20_000))],
    )
    .unwrap();
    list.set_own_time("1", "colour", Some(fade(2 * S))).unwrap();
    list.set_own_time("2", "dimmer", Some(fade(4 * S))).unwrap();
    p.goto(1, &list, "1", 0, TEN).unwrap();
    assert_eq!(get(&p, S, "red"), Some(30_000));
    assert_eq!(get(&p, 2 * S, "red"), Some(60_000));
    assert_eq!(dimmer(&p, 2 * S), Some(12_000));
    assert_eq!(dimmer(&p, 10 * S), Some(60_000));
    p.goto(1, &list, "2", 10 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 12 * S), Some(30_000));
    assert_eq!(dimmer(&p, 14 * S), None);
    assert_eq!(get(&p, 15 * S, "red"), Some(40_000));

    let times = Times::from([
        ("colour".to_string(), fade(1)),
        ("red".to_string(), fade(2)),
        ("position".to_string(), fade(3)),
        ("beam".to_string(), fade(4)),
    ]);
    for (name, time) in [
        ("cyan", 1),
        ("colour_wheel_1", 1),
        ("cyan.12", 1),
        ("red", 2),
        ("red.3", 2),
        ("red.3.amount", 2),
        ("pan.speed", 3),
        ("zoom", 4),
        ("dimmer", 9),
        ("dimmer.amount", 9),
    ] {
        assert_eq!(time_of(&times, name, fade(9)), fade(time), "{name}");
    }
}

/// Random orders: nothing ever jumps when a command is given, and when all
/// fades are done the value is that of the highest priority set last.
#[test]
fn no_order_of_commands_jumps_or_ends_wrong() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for round in 0..3000 {
        let mut p = playback();
        // One value for each list, or none, last set at the end.
        let mut order: Vec<(u64, u16)> = Vec::new();
        let mut priority = [5; 4];
        let mut t = 0;
        for _ in 0..12 {
            let list = 1 + random(3);
            let before = dimmer(&p, t).unwrap_or(0);
            let s = fade(S + random(5) as i64 * S);
            if random(3) == 0 {
                priority[list as usize] = 4 + random(3) as u8;
                p.set_priority(list, priority[list as usize], t, s).unwrap();
                let after = dimmer(&p, t).unwrap_or(0);
                assert!(before.abs_diff(after) <= 2, "{round}: {before} {after}");
                continue;
            }
            order.retain(|(l, _)| *l != list);
            if random(3) == 0 {
                p.release(list, t, s).unwrap();
            } else {
                let value = random(65_536) as u16;
                let mut cues = cues(&[&[("dimmer", value)]]);
                if random(2) == 0 {
                    let own = fade(S + random(5) as i64 * S);
                    cues.set_own_time("1", "dimmer", Some(own)).unwrap();
                }
                p.goto(list, &cues, "1", t, s).unwrap();
                order.push((list, value));
            }
            let after = dimmer(&p, t).unwrap_or(0);
            assert!(before.abs_diff(after) <= 2, "{round}: {before} {after}");
            t += random(4) as i64 * S + random(1000) as i64;
            // Within a frame, no fade of a second or more moves far.
            let (a, b) = (dimmer(&p, t).unwrap_or(0), dimmer(&p, t + 1000));
            let step = a.abs_diff(b.unwrap_or(0));
            assert!(step < 1000, "{round}: {a} {b:?}");
        }
        t += 20 * S;
        let expected = order.iter().max_by_key(|(l, _)| priority[*l as usize]);
        let expected = expected.map(|(_, v)| *v);
        assert_eq!(dimmer(&p, t), expected, "{round}");
        assert!(!p.status(t).unwrap().fading, "{round}");
    }
}

/// An offset by this part of 65535.
fn by(part: i32) -> u16 {
    (32768 + part / 2) as u16
}

fn sent(p: &mut Playback, t: i64) -> [u8; 3] {
    let mut frames = [[0; FRAME_SIZE]; 1];
    p.render_into(t, &mut frames).unwrap();
    [frames[0][0], frames[0][1], frames[0][2]]
}

#[test]
fn offsets_of_all_lists_are_added_up() {
    let mut p = playback();
    let base = cues(&[&[("red", 100 << 8)], &[("red", 150 << 8)]]);
    let up = cues(&[
        &[("red.offset", by(40 << 8))],
        &[("red.offset", by(20 << 8))],
    ]);
    let down = cues(&[&[("red.offset", by(-10 << 8))]]);
    // The one with the value goes over the others, and they still count.
    p.set_priority(1, 9, 0, NOW).unwrap();
    p.go(2, &up, 0, NOW).unwrap();
    p.go(3, &down, 0, NOW).unwrap();
    p.go(1, &base, 0, NOW).unwrap();
    assert_eq!(sent(&mut p, 0)[1], 130);
    // Each fades by itself, also while the value under it does.
    p.go(1, &base, 0, TEN).unwrap();
    p.go(2, &up, 0, TEN).unwrap();
    assert_eq!(sent(&mut p, 5 * S)[1], 145);
    assert_eq!(sent(&mut p, 10 * S)[1], 160);
    p.release(2, 10 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 15 * S)[1], 150);
    assert_eq!(sent(&mut p, 20 * S)[1], 140);
    p.release(3, 20 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 30 * S)[1], 150);
    assert_eq!(get(&p, 30 * S, "red.offset"), None);
    // A release that is taken back goes on from where it is.
    p.go(3, &down, 30 * S, NOW).unwrap();
    p.release(3, 30 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 35 * S)[1], 145);
    p.go(3, &down, 35 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 35 * S)[1], 145);
    assert_eq!(sent(&mut p, 45 * S)[1], 140);
    // Priorities change nothing about them.
    p.set_priority(3, 1, 45 * S, NOW).unwrap();
    assert_eq!(sent(&mut p, 45 * S)[1], 140);
}

#[test]
fn an_offset_stays_in_the_range_and_follows_level_and_master() {
    let mut p = playback();
    let full = cues(&[&[("dimmer", 65_535), ("red", 0)]]);
    let more = cues(&[&[
        ("dimmer.offset", by(-100 << 8)),
        ("red.offset", by(-100 << 8)),
        ("gobo.offset", by(20 << 8)),
    ]]);
    p.go(1, &full, 0, NOW).unwrap();
    p.go(2, &more, 0, NOW).unwrap();
    assert_eq!(sent(&mut p, 0), [155, 0, 20]);
    // Half of it on the dimmer, and all of it on the rest.
    p.set_level(2, 32_768);
    assert_eq!(sent(&mut p, 0), [205, 0, 20]);
    p.set_level(2, 65_535);
    p.set_master(32_768);
    assert_eq!(sent(&mut p, 0)[0], 77);
    p.set_master(65_535);
    // By hand goes before the lists, also for an offset.
    p.set_programmer("f", "dimmer.offset", i64::from(by(-50 << 8)))
        .unwrap();
    assert_eq!(sent(&mut p, 0)[0], 205);
    p.set_programmer("f", "dimmer.offset", 32_768).unwrap();
    assert_eq!(sent(&mut p, 0)[0], 255);
    p.clear_programmer(None, None);
    assert_eq!(sent(&mut p, 0)[0], 155);
    // It goes on after a crash.
    let mut next = playback();
    next.restore(p.save());
    assert_eq!(sent(&mut next, 0), [155, 0, 20]);
    assert_eq!(next.effect_targets(), p.effect_targets());
}

#[test]
fn an_effect_moves_around_the_offset() {
    let mut p = playback();
    let effect = cues(&[&[
        ("dimmer", 100 << 8),
        ("dimmer.amount", 65_535),
        ("dimmer.to", 65_535),
        ("dimmer.speed", 6000),
        ("dimmer.offset", by(50 << 8)),
    ]]);
    p.go(1, &effect, 0, NOW).unwrap();
    let mut seen: Vec<u8> = (0..40).map(|i| sent(&mut p, i * S / 40)[0]).collect();
    seen.sort_unstable();
    assert_eq!((seen[0], seen[39]), (150, 255));
}

#[test]
fn a_unit_with_light_from_an_offset_is_not_dark() {
    let mut p = playback();
    let mut list = cues(&[
        &[("dimmer.offset", by(50 << 8)), ("red", 0)],
        &[("dimmer.offset", 32_768)],
        &[("dimmer", 65_535), ("red", 65_535)],
    ]);
    list.set_mib("3", true).unwrap();
    p.go(1, &list, 0, NOW).unwrap();
    assert!(!p.prepare(1, &list, S).unwrap());
    p.go(1, &list, S, TEN).unwrap();
    assert!(!p.prepare(1, &list, 5 * S).unwrap());
    assert!(p.prepare(1, &list, 12 * S).unwrap());
    assert_eq!(sent(&mut p, 20 * S)[..2], [0, 255]);
}

fn hand(set: Set) -> BTreeMap<(String, String), u16> {
    let key = |a: &str| ("f".to_string(), a.to_string());
    set.iter().map(|(a, v)| (key(a), *v)).collect()
}

#[test]
fn programmers_fade_into_each_other_and_to_the_cues() {
    let mut p = playback();
    let base = cues(&[&[("dimmer", 100 << 8)], &[("dimmer", 200 << 8)]]);
    p.go(1, &base, 0, NOW).unwrap();
    let one = hand(&[("dimmer", 200 << 8), ("red", 100 << 8), ("gobo", 9 << 8)]);
    let two = hand(&[("red", 50 << 8)]);
    p.change_programmer(&one, Some((10 * S, 0))).unwrap();
    assert_eq!(sent(&mut p, 0), [100, 0, 9]);
    assert_eq!(sent(&mut p, 5 * S), [150, 50, 9]);
    assert_eq!(sent(&mut p, 10 * S), [200, 100, 9]);
    p.change_programmer(&two, Some((10 * S, 10 * S))).unwrap();
    assert_eq!(sent(&mut p, 10 * S), [200, 100, 0]);
    assert_eq!(sent(&mut p, 15 * S), [150, 75, 0]);
    // The other way from where it is, without a jump. A pause of the cues does
    // not hold it, and it goes to where they are.
    p.change_programmer(&one, Some((10 * S, 15 * S))).unwrap();
    assert_eq!(sent(&mut p, 15 * S), [150, 75, 9]);
    p.set_freeze(true);
    p.goto(1, &base, "2", 15 * S, NOW).unwrap();
    p.pause(15 * S).unwrap();
    assert_eq!(sent(&mut p, 20 * S)[..2], [175, 87]);
    p.change_programmer(&hand(&[]), Some((10 * S, 25 * S)))
        .unwrap();
    p.resume(25 * S).unwrap();
    assert_eq!(sent(&mut p, 35 * S), [200, 0, 0]);
}

#[test]
fn a_value_that_is_set_ends_only_its_own_fade() {
    let mut p = playback();
    let one = hand(&[("dimmer", 200 << 8), ("red", 100 << 8)]);
    p.change_programmer(&one, Some((10 * S, 0))).unwrap();
    p.set_programmer("f", "red", 30 << 8).unwrap();
    assert_eq!(sent(&mut p, 5 * S), [100, 30, 0]);
    // Another change at once leaves what goes to the same value alone.
    let two = hand(&[("dimmer", 200 << 8), ("red", 40 << 8)]);
    p.change_programmer(&two, None).unwrap();
    assert_eq!(sent(&mut p, 6 * S), [120, 40, 0]);
    p.change_programmer(&hand(&[]), None).unwrap();
    assert_eq!(sent(&mut p, 6 * S), [0, 0, 0]);
    let wrong = BTreeMap::from([(("f".to_string(), "x".to_string()), 1)]);
    assert!(p.change_programmer(&wrong, None).is_err());
}

#[test]
fn an_effect_of_a_programmer_fades_out_while_it_moves() {
    let mut p = playback();
    let wave = hand(&[
        ("dimmer", 0),
        ("dimmer.amount", 65_535),
        ("dimmer.to", 65_535),
        ("dimmer.speed", 6000),
    ]);
    p.change_programmer(&wave, None).unwrap();
    let width = |p: &mut Playback, from: i64| {
        let mut seen: Vec<u8> = (0..40).map(|i| sent(p, from + i * S / 40)[0]).collect();
        seen.sort_unstable();
        seen[39] - seen[0]
    };
    assert!(width(&mut p, 0) > 245);
    p.change_programmer(&hand(&[]), Some((10 * S, S))).unwrap();
    let later = [width(&mut p, S), width(&mut p, 5 * S), width(&mut p, 9 * S)];
    assert!(
        later[0] > 200 && later[1] < 170 && later[1] > 40 && later[2] < 80,
        "{later:?}"
    );
    assert!(later[2] > 5);
    assert_eq!(width(&mut p, 11 * S), 0);
}

#[test]
fn a_cue_takes_what_it_sets_from_the_programmer() {
    let mut p = playback();
    let base = cues(&[
        &[("dimmer", 100 << 8), ("red", 100 << 8), ("gobo", 1 << 8)],
        &[("dimmer", 200 << 8)],
        &[("dimmer", 200 << 8), ("gobo", 2 << 8)],
    ]);
    p.go(1, &base, 0, NOW).unwrap();
    for (attribute, v) in [("dimmer", 40), ("red", 50), ("gobo", 9)] {
        p.set_programmer("f", attribute, v << 8).unwrap();
    }
    assert_eq!(sent(&mut p, 0), [40, 50, 9]);
    // From what is seen, in the time of the cue. What it only tracks stays.
    p.go(1, &base, 0, TEN).unwrap();
    assert_eq!(sent(&mut p, 0), [40, 50, 9]);
    assert_eq!(sent(&mut p, 5 * S), [120, 50, 9]);
    assert_eq!(sent(&mut p, 10 * S), [200, 50, 9]);
    assert_eq!(p.passed().len(), 1);
    // Set by hand again, it is over the cue, and the same value is taken too.
    p.find_again(|_| true);
    p.set_programmer("f", "dimmer", 40 << 8).unwrap();
    assert_eq!(sent(&mut p, 10 * S)[0], 40);
    p.go(1, &base, 10 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 15 * S), [120, 50, 2]);
    assert_eq!(sent(&mut p, 20 * S), [200, 50, 2]);
    // It does not come back when the cues let go, and not with freeze.
    p.release(1, 20 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 20 * S), [200, 50, 0]);
    assert_eq!(sent(&mut p, 25 * S), [100, 50, 0]);
    p.set_freeze(true);
    assert_eq!(sent(&mut p, 30 * S), [0, 50, 0]);
    assert_eq!(p.passed().len(), 2);
    p.clear_programmer(None, None);
    assert_eq!(sent(&mut p, 30 * S), [0, 0, 0]);
}

#[test]
fn freeze_puts_the_programmer_before_all_cues() {
    let mut p = playback();
    let base = cues(&[&[("dimmer", 100 << 8)], &[("dimmer", 200 << 8)]]);
    p.set_freeze(true);
    p.set_programmer("f", "dimmer", 40 << 8).unwrap();
    p.set_priority(2, 9, 0, NOW).unwrap();
    p.go(1, &base, 0, TEN).unwrap();
    p.go(2, &base, 0, NOW).unwrap();
    assert!((0..12).all(|i| sent(&mut p, i * S)[0] == 40));
    // It is over the cues again until freeze is off, also after a crash.
    let mut next = playback();
    let saved = p.save();
    let passed = saved.passed.clone();
    next.restore(saved);
    next.set_programmer("f", "dimmer", 40 << 8).unwrap();
    next.pass(&passed);
    assert_eq!(sent(&mut next, 12 * S)[0], 40);
    next.set_freeze(false);
    assert_eq!(sent(&mut next, 12 * S)[0], 100);
    p.set_freeze(false);
    assert_eq!(sent(&mut p, 12 * S)[0], 100);
    p.set_freeze(true);
    assert_eq!(sent(&mut p, 12 * S)[0], 40);
}

#[test]
fn the_programmer_has_normal_priority_among_the_lists() {
    let mut p = playback();
    let base = cues(&[&[("dimmer", 100 << 8)], &[("dimmer", 200 << 8)]]);
    p.set_programmer("f", "dimmer", 40 << 8).unwrap();
    // A low one never takes it, and a high one has it whatever is set.
    p.set_priority(1, 4, 0, NOW).unwrap();
    p.go(1, &base, 0, NOW).unwrap();
    assert_eq!(sent(&mut p, 0)[0], 40);
    p.set_priority(1, 6, 0, TEN).unwrap();
    assert_eq!(sent(&mut p, 5 * S)[0], 70);
    p.set_programmer("f", "dimmer", 50 << 8).unwrap();
    assert_eq!(sent(&mut p, 10 * S)[0], 100);
    // What only lies under a list shows with freeze.
    p.set_freeze(true);
    assert_eq!(sent(&mut p, 10 * S)[0], 50);
    p.set_freeze(false);
    p.set_priority(1, 4, 10 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 20 * S)[0], 100);
    p.set_programmer("f", "dimmer", 50 << 8).unwrap();
    assert_eq!(sent(&mut p, 20 * S)[0], 50);
    // No cue takes what a plugin sets.
    p.set_priority(1, 5, 20 * S, NOW).unwrap();
    let key = ("f".to_string(), "dimmer".to_string());
    p.set_pins([key].into());
    p.go(1, &base, 20 * S, NOW).unwrap();
    assert_eq!(sent(&mut p, 20 * S)[0], 50);
    // An edit of the cue is no reason to take it either.
    p.set_pins(Default::default());
    p.set_programmer("f", "dimmer", 60 << 8).unwrap();
    p.refresh(
        1,
        &cues(&[&[], &[("dimmer", 9 << 8), ("red", 9 << 8)]]),
        None,
        20 * S,
    )
    .unwrap();
    assert_eq!(sent(&mut p, 20 * S), [60, 9, 0]);
}

#[test]
fn a_cue_takes_effects_and_offsets_from_the_programmer() {
    let mut p = playback();
    let base = cues(&[
        &[
            ("dimmer", 100 << 8),
            ("red", 100 << 8),
            ("red.offset", by(10 << 8)),
        ],
        &[("dimmer", 150 << 8), ("red.offset", by(20 << 8))],
    ]);
    p.go(1, &base, 0, NOW).unwrap();
    for (k, v) in hand(&[
        ("dimmer.amount", 65_535),
        ("dimmer.to", 65_535),
        ("dimmer.speed", 6000),
        ("red.offset", by(50 << 8)),
    ]) {
        p.set_programmer(&k.0, &k.1, v.into()).unwrap();
    }
    let width = |p: &mut Playback, from: i64| {
        let mut seen: Vec<u8> = (0..40).map(|i| sent(p, from + i * S / 40)[0]).collect();
        seen.sort_unstable();
        seen[39] - seen[0]
    };
    assert!(width(&mut p, 0) > 100);
    assert_eq!(sent(&mut p, S)[1], 150);
    p.go(1, &base, S, TEN).unwrap();
    assert_eq!(sent(&mut p, S)[1], 150);
    assert_eq!(sent(&mut p, 6 * S)[1], 135);
    // The effect fades out with the cue that sets what it moves.
    let half = width(&mut p, 6 * S);
    assert!((20..140).contains(&half), "{half}");
    assert!(width(&mut p, 12 * S) == 0);
    assert_eq!(sent(&mut p, 13 * S), [150, 120, 0]);
}

#[test]
fn lists_mix_their_dimmers() {
    let at = |v: u16| cues(&[&[("dimmer", v << 8), ("red", v << 8)]]);
    for (mix, alone, both, other) in [
        (Mix::Latest, 100, 100, 100),
        (Mix::Highest, 100, 200, 100),
        (Mix::Lowest, 100, 100, 50),
        (Mix::Add, 100, 255, 150),
        (Mix::Subtract, 0, 100, 0),
        (Mix::Multiply, 0, 78, 19),
    ] {
        let mut p = playback();
        p.set_mix(2, mix.clone(), 0, NOW).unwrap();
        p.go(2, &at(100), 0, NOW).unwrap();
        assert_eq!(sent(&mut p, 0)[..2], [alone, 100], "{mix:?}");
        p.go(1, &at(200), 0, NOW).unwrap();
        // It stays over the others with the same priority, whatever comes last.
        let last = if mix == Mix::Latest { 200 } else { both };
        assert_eq!(sent(&mut p, 0)[..2], [last, 200], "{mix:?}");
        p.goto(2, &at(100), "1", 0, NOW).unwrap();
        assert_eq!(sent(&mut p, 0)[..2], [both, 100], "{mix:?}");
        p.goto(1, &at(50), "1", 0, NOW).unwrap();
        let last = if mix == Mix::Latest { 50 } else { other };
        assert_eq!(sent(&mut p, 0)[0], last, "{mix:?}");
        // One with a higher priority goes over it.
        p.set_priority(1, 6, 0, NOW).unwrap();
        assert_eq!(sent(&mut p, 0)[0], 50, "{mix:?}");
        p.set_priority(1, 5, 0, NOW).unwrap();
        p.release(2, 0, NOW).unwrap();
        assert_eq!(sent(&mut p, 0)[..2], [50, 50], "{mix:?}");
    }
}

#[test]
fn what_mixes_fades_in_and_out_and_has_a_level() {
    let mut p = playback();
    let at = |v: u16| cues(&[&[("dimmer", v << 8)]]);
    p.set_mix(2, Mix::Multiply, 0, NOW).unwrap();
    p.go(1, &at(200), 0, NOW).unwrap();
    p.go(2, &at(0), 0, TEN).unwrap();
    assert_eq!(sent(&mut p, 0)[0], 200);
    assert_eq!(sent(&mut p, 5 * S)[0], 100);
    assert_eq!(sent(&mut p, 10 * S)[0], 0);
    // The level is how much it does.
    p.set_level(2, u16::MAX / 2);
    assert_eq!(sent(&mut p, 10 * S)[0], 100);
    p.set_level(2, u16::MAX);
    p.release(2, 10 * S, TEN).unwrap();
    assert!(p.status(12 * S).unwrap().fading);
    assert_eq!(sent(&mut p, 15 * S)[0], 100);
    assert_eq!(sent(&mut p, 20 * S)[0], 200);
    assert!(!p.status(20 * S).unwrap().fading);
    // Another way to mix fades too.
    p.go(2, &at(50), 20 * S, NOW).unwrap();
    assert_eq!(sent(&mut p, 20 * S)[0], 39);
    p.set_mix(2, Mix::Add, 20 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 20 * S)[0], 39);
    assert_eq!(sent(&mut p, 30 * S)[0], 250);
    // The programmer goes over all of them, and a cue that mixes takes it.
    p.set_programmer("f", "dimmer", 10 << 8).unwrap();
    assert_eq!(sent(&mut p, 30 * S)[0], 10);
    p.goto(2, &at(50), "1", 30 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 30 * S)[0], 10);
    assert_eq!(sent(&mut p, 40 * S)[0], 250);
    // After a crash it is the same.
    let mut next = playback();
    next.restore(p.save());
    assert_eq!((sent(&mut next, 40 * S)[0], next.mix(2)), (250, Mix::Add));
    // It takes no effect away.
    let wave = cues(&[&[
        ("dimmer.amount", 65_535),
        ("dimmer.to", 0),
        ("dimmer.speed", 6000),
    ]]);
    p.go(3, &wave, 40 * S, NOW).unwrap();
    p.goto(2, &at(50), "1", 40 * S, NOW).unwrap();
    assert_eq!(p.effect_targets().len(), 3);
    assert_eq!(get(&p, 40 * S, "dimmer.amount"), Some(65_535));
}

fn own(formula: &str) -> Mix {
    Mix::Own(Arc::new(Formula::new("test/own", "Own", formula).unwrap()))
}

#[test]
fn a_plugin_can_say_how_lists_mix() {
    let at = |v: u16| cues(&[&[("dimmer", v), ("red", v)]]);
    let mut p = playback();
    p.set_mix(2, own("1 - (1 - under) * (1 - own)"), 0, NOW)
        .unwrap();
    p.go(1, &at(32_768), 0, NOW).unwrap();
    p.go(2, &at(32_768), 0, TEN).unwrap();
    assert_eq!(sent(&mut p, 0)[0], 128);
    assert_eq!(sent(&mut p, 10 * S)[..2], [192, 128]);
    // The level is how much it does.
    p.set_level(2, u16::MAX / 2);
    assert_eq!(sent(&mut p, 10 * S)[0], 160);
    p.set_level(2, u16::MAX);
    // Another formula fades, and is there after a crash.
    p.set_mix(2, own("abs(under - own)"), 10 * S, TEN).unwrap();
    assert_eq!(sent(&mut p, 10 * S)[0], 192);
    let saved = serde_json::to_string(&p.save()).unwrap();
    let mut next = playback();
    next.restore(serde_json::from_str(&saved).unwrap());
    assert_eq!(next.mix(2), own("abs(under - own)"));
    assert_eq!(sent(&mut next, 20 * S)[0], 0);
    next.release(1, 20 * S, NOW).unwrap();
    assert_eq!(sent(&mut next, 20 * S)[0], 128);
}

/// Random orders of everything that changes how lists mix.
#[test]
fn nothing_that_mixes_jumps_or_ends_wrong() {
    let mut seed = 0x1234_5678_9ABC_DEF1_u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for round in 0..2000 {
        let mut p = playback();
        let mut values: [Option<u16>; 4] = [None; 4];
        let mut order: Vec<u64> = Vec::new();
        let mut t = 0;
        for step in 0..12 {
            let list = 1 + random(3);
            let i = list as usize;
            let before = sent(&mut p, t)[0];
            let s = fade(S + random(5) as i64 * S);
            let what = random(5);
            match what {
                0 => p.set_priority(list, 4 + random(3) as u8, t, s).unwrap(),
                1 => {
                    let mix = match random(8) as usize {
                        6 => own("own + (under - own) / 2 * there"),
                        7 => own("abs(under - own)"),
                        i => Mix::ALL[i].clone(),
                    };
                    p.set_mix(list, mix, t, s).unwrap();
                }
                2 => {
                    p.release(list, t, s).unwrap();
                    values[i] = None;
                }
                _ => {
                    let value = [0, 65_535, random(65_536) as u16][random(3) as usize];
                    p.goto(list, &cues(&[&[("dimmer", value)]]), "1", t, s)
                        .unwrap();
                    values[i] = Some(value);
                    order.retain(|l| *l != list);
                    order.push(list);
                }
            }
            let after = sent(&mut p, t)[0];
            assert!(
                before.abs_diff(after) <= 1,
                "{round} {step} {what}: {before} {after}"
            );
            t += random(4) as i64 * S + random(1000) as i64;
            let (a, b) = (sent(&mut p, t)[0], sent(&mut p, t + 1000)[0]);
            assert!(a.abs_diff(b) <= 4, "{round} {step} {what}: {a} {b}");
            t += 1000;
        }
        t += 20 * S;
        let mut all: Vec<u64> = order
            .into_iter()
            .filter(|l| values[*l as usize].is_some())
            .collect();
        // Those that mix come last in each priority, by their number.
        let place = |l: &u64| match p.mix(*l) {
            Mix::Latest => (p.priority(*l), 0),
            _ => (p.priority(*l), *l),
        };
        all.sort_by_key(place);
        let mut out: Option<f64> = None;
        for l in all {
            let v = f64::from(values[l as usize].unwrap());
            let under = out.unwrap_or(0.0);
            out = Some(match p.mix(l) {
                Mix::Latest => v,
                Mix::Highest => under.max(v),
                Mix::Lowest => out.map_or(v, |under| under.min(v)),
                Mix::Add => (under + v).min(65_535.0),
                Mix::Subtract => (under - v).max(0.0),
                Mix::Multiply => under * v / 65_535.0,
                Mix::Own(f) if f.text().starts_with("abs") => (under - v).abs(),
                Mix::Own(_) => out.map_or(v, |under| (under + v) / 2.0),
            });
        }
        let end = f64::from(sent(&mut p, t)[0]);
        let expected = out.unwrap_or(0.0) / 256.0;
        assert!((end - expected).abs() < 1.5, "{round}: {end} {expected}");
        assert!(!p.status(t).unwrap().fading, "{round}");
    }
}

#[test]
fn a_part_of_a_list_can_have_another_priority() {
    let of = |parts: &[(&str, u8)]| {
        let parts = parts.iter().map(|(name, p)| (name.to_string(), *p));
        parts.collect::<std::collections::BTreeMap<String, u8>>()
    };
    let at = |v: u16| cues(&[&[("dimmer", v), ("red", v), ("gobo", v)]]);
    let seen = |p: &Playback, t| ["dimmer", "red", "gobo"].map(|a| get(p, t, a).unwrap());
    let mut p = playback();
    p.set_priorities(1, 5, of(&[("colour", 7)]), 0, NOW)
        .unwrap();
    p.go(1, &at(1000), 0, NOW).unwrap();
    p.go(2, &at(30_000), 0, NOW).unwrap();
    assert_eq!(seen(&p, 0), [30_000, 1000, 30_000]);
    // What the whole list has does not touch the part, and the other way around.
    p.set_priority(1, 6, 0, TEN).unwrap();
    // A gobo does not fade.
    assert_eq!(seen(&p, 0), [30_000, 1000, 1000]);
    assert_eq!(seen(&p, 10 * S), [1000, 1000, 1000]);
    // An attribute goes before its group.
    let parts = of(&[("colour", 7), ("red", 4), ("beam", 3)]);
    p.set_priorities(1, 6, parts.clone(), 10 * S, TEN).unwrap();
    assert_eq!(seen(&p, 10 * S), [1000, 1000, 30_000]);
    assert_eq!(seen(&p, 20 * S), [1000, 30_000, 30_000]);
    assert_eq!(p.priorities(1), parts);
    // It holds for what comes later, and over the programmer.
    p.set_programmer("f", "dimmer", 5 << 8).unwrap();
    p.set_programmer("f", "red", 5 << 8).unwrap();
    p.goto(1, &at(2000), "1", 20 * S, NOW).unwrap();
    assert_eq!(sent(&mut p, 20 * S), [7, 5, 117]);
    let mut next = playback();
    next.restore(p.save());
    assert_eq!(next.priorities(1), parts);
}

#[test]
fn a_list_that_is_down_shows_nothing_on_its_way() {
    let at = |v: u16| cues(&[&[("dimmer", v)]]);
    for under in [0, 30_000] {
        let mut p = playback();
        p.go(2, &at(under), 0, NOW).unwrap();
        p.set_level(1, 0);
        p.go(1, &at(60_000), 0, TEN).unwrap();
        for t in 0..=10 {
            let straight = i64::from(under) * (10 - t) / 10;
            let v = i64::from(dimmer(&p, t * S).unwrap());
            assert!((v - straight).abs() <= 1, "{t}: {v} {straight}");
        }
        p.release(1, 10 * S, TEN).unwrap();
        for t in 0..=10 {
            let straight = i64::from(under) * t / 10;
            let v = i64::from(dimmer(&p, (10 + t) * S).unwrap());
            assert!((v - straight).abs() <= 1, "{t}: {v} {straight}");
        }
    }
}

#[test]
fn a_list_has_its_time_to_fade_in() {
    let mut p = playback();
    let mut list = cues(&[&[("dimmer", 60_000), ("red", 60_000)], &[("dimmer", 0)]]);
    list.set_own_time("1", "colour", Some(fade(2 * S))).unwrap();
    p.set_fade_in(1, Some(4 * S));
    p.go(1, &list, 0, TEN).unwrap();
    assert_eq!(dimmer(&p, 2 * S), Some(30_000));
    assert_eq!(get(&p, 2 * S, "red"), Some(30_000));
    // The next ones are as the cues say.
    p.go(1, &list, 10 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 15 * S), Some(30_000));
    p.release(1, 20 * S, NOW).unwrap();
    p.go(1, &list, 20 * S, TEN).unwrap();
    assert_eq!(dimmer(&p, 24 * S), Some(60_000));
}

#[test]
fn a_shape_goes_straight_between_its_points() {
    let shape = Shape(vec![(0, 0), (32_768, 13_107), (65_535, 60_000)]);
    let at = [0, 16_384, 32_768, 65_535].map(|v| shape.of(v));
    assert_eq!(at, [0, 6553, 13_107, 60_000]);
    // Outside of them it is flat.
    let shape = Shape(vec![(20_000, 100), (40_000, 65_535)]);
    assert_eq!([0, 20_000, 50_000].map(|v| shape.of(v)), [100, 100, 65_535]);
}

/// Up to half of the fader the colour comes, and the dimmer is from there on.
fn split() -> std::collections::BTreeMap<String, Shape> {
    let shape = |points: &[(u16, u16)]| Shape(points.to_vec());
    std::collections::BTreeMap::from([
        ("dimmer".into(), shape(&[(30_000, 0), (60_000, 65_535)])),
        ("colour".into(), shape(&[(0, 0), (30_000, 65_535)])),
        ("beam".into(), shape(&[(0, 0), (60_000, 65_535)])),
    ])
}

#[test]
fn a_fader_moves_several_parts_by_curves_of_their_own() {
    let at = |v: u16| cues(&[&[("dimmer", v), ("red", v), ("gobo", v)]]);
    let mut p = playback();
    p.go(1, &at(10_000), 0, NOW).unwrap();
    p.go(2, &at(50_000), 0, NOW).unwrap();
    p.set_faders(2, split(), 0, NOW).unwrap();
    let mut seen = |level| {
        p.set_level(2, level);
        ["dimmer", "red", "gobo"].map(|a| get(&p, 0, a).unwrap())
    };
    // The dimmer is scaled, and the rest goes from what is under it.
    assert_eq!(seen(0), [0, 10_000, 10_000]);
    assert_eq!(seen(15_000), [0, 30_000, 10_000]);
    assert_eq!(seen(29_000)[2], 10_000);
    assert_eq!(seen(45_000), [25_000, 50_000, 50_000]);
    assert_eq!(seen(65_535), [50_000, 50_000, 50_000]);
    // A new curve fades.
    p.set_level(2, 15_000);
    p.set_faders(2, Default::default(), 0, TEN).unwrap();
    assert!(sent(&mut p, 0)[1].abs_diff((30_000 >> 8) as u8) <= 1);
    assert_eq!(sent(&mut p, 10 * S)[1], (50_000 >> 8) as u8);
    let mut next = playback();
    p.set_faders(2, split(), 10 * S, NOW).unwrap();
    p.set_fade_in(2, Some(5));
    next.restore(p.save());
    assert_eq!((next.faders(2), next.fade_in(2)), (split(), Some(5)));
}

#[test]
fn an_effect_follows_the_fader_too() {
    let mut p = playback();
    let effect = cues(&[&[("red.amount", 60_000), ("red.to", 65_535)]]);
    let still = cues(&[&[("red", 20_000)]]);
    p.go(1, &effect, 0, NOW).unwrap();
    p.set_faders(1, split(), 0, NOW).unwrap();
    p.set_level(1, 15_000);
    assert_eq!(get(&p, 0, "red.amount"), Some(30_000));
    p.set_level(1, 65_535);
    // What is over it hides it only as far as its fader is up.
    p.set_faders(2, split(), 0, NOW).unwrap();
    p.set_level(2, 0);
    p.go(2, &still, 0, NOW).unwrap();
    assert_eq!(get(&p, 0, "red.amount"), Some(60_000));
    p.set_level(2, 65_535);
    assert_eq!(get(&p, 0, "red.amount"), Some(0));
}

/// Random orders with faders that are part of the way up.
#[test]
fn nothing_with_a_fader_jumps_or_ends_wrong() {
    let mut seed = 0x0FED_CBA9_8765_4321_u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for round in 0..2000 {
        let mut p = playback();
        let mut levels = [65_535; 4];
        for list in 1..4 {
            levels[list as usize] = [0, 65_535, random(65_536) as u16][random(3) as usize];
            p.set_level(list, levels[list as usize]);
            if random(2) == 0 {
                p.set_faders(list, split(), 0, NOW).unwrap();
            }
        }
        let mut order: Vec<(u64, u16)> = Vec::new();
        let mut priority = [5; 4];
        let mut t = 0;
        let both = |p: &Playback, t| ["dimmer", "red"].map(|a| get(p, t, a).unwrap_or(0));
        for step in 0..12 {
            let list = 1 + random(3);
            let before = both(&p, t);
            let s = fade(S + random(5) as i64 * S);
            let what = random(4);
            match what {
                0 => {
                    priority[list as usize] = 4 + random(3) as u8;
                    p.set_priority(list, priority[list as usize], t, s).unwrap();
                }
                1 => {
                    order.retain(|(l, _)| *l != list);
                    p.release(list, t, s).unwrap();
                }
                _ => {
                    order.retain(|(l, _)| *l != list);
                    let v = random(65_536) as u16;
                    let cues = cues(&[&[("dimmer", v), ("red", v)]]);
                    p.goto(list, &cues, "1", t, s).unwrap();
                    order.push((list, v));
                }
            }
            for (a, b) in before.into_iter().zip(both(&p, t)) {
                assert!(a.abs_diff(b) <= 4, "{round} {step} {what}: {a} {b}");
            }
            t += random(4) as i64 * S + random(1000) as i64;
            let (a, b) = (both(&p, t), both(&p, t + 1000));
            for (a, b) in a.into_iter().zip(b) {
                assert!(a.abs_diff(b) < 1000, "{round} {step} {what}: {a} {b}");
            }
        }
        t += 20 * S;
        order.sort_by_key(|(l, _)| priority[*l as usize]);
        let mut expected = [0.0, 0.0];
        for (l, v) in order {
            let (level, v) = (levels[l as usize], f64::from(v));
            let faders = p.faders(l);
            let part = |name: &str, other: u16| {
                f64::from(faders.get(name).map_or(other, |s| s.of(level))) / 65_535.0
            };
            let up = part("colour", 65_535);
            expected = [
                v * part("dimmer", level),
                expected[1] + (v - expected[1]) * up,
            ];
        }
        for (v, want) in both(&p, t).into_iter().zip(expected) {
            assert!((f64::from(v) - want).abs() < 3.0, "{round}: {v} {want}");
        }
        assert!(!p.status(t).unwrap().fading, "{round}");
    }
}

/// One unit with `dimmer`, `pan` and `tilt`, all with 16 bits.
fn head() -> Playback {
    let attribute = |name: &str, coarse, default| Attribute {
        name: name.into(),
        coarse,
        fine: Some(coarse + 1),
        default,
        transition: Transition::Fade,
    };
    let attributes = [
        attribute("dimmer", 1, 0),
        attribute("pan", 3, 32_768),
        attribute("tilt", 5, 32_768),
    ];
    let profile = Profile::new("Synth", "Test", "6ch", 6, &attributes).unwrap();
    let mut patch = Patch::new();
    patch.add("f", 1, 1, 6).unwrap();
    let profiles = BTreeMap::from([("f".to_string(), profile)]);
    Playback::new(Renderer::new(&patch, &profiles).unwrap())
}

/// Start the list at 0, where its effects then start their cycles.
fn started(list: &CueList) -> Playback {
    let mut p = head();
    p.go(1, list, 0, NOW).unwrap();
    at(&mut p, 0);
    p
}

/// What is sent for `dimmer`, `pan` and `tilt` at `t`. A cycle takes 1 s.
fn at(p: &mut Playback, t: i64) -> [u16; 3] {
    let mut frames = [[0; FRAME_SIZE]; 1];
    p.render_into(t, &mut frames).unwrap();
    [0, 2, 4].map(|i| u16::from_be_bytes([frames[0][i], frames[0][i + 1]]))
}

/// A list with one cue that has effects at one cycle a second on `attributes`.
/// `shared` goes to each of them.
fn moving(attributes: &[&str], shared: &[(&str, u16)], set: Set) -> CueList {
    let mut all: Vec<(String, u16)> = set.iter().map(|(a, v)| (a.to_string(), *v)).collect();
    for attribute in attributes {
        all.push((format!("{attribute}.speed"), 6000));
        let each = shared.iter().map(|(p, v)| (format!("{attribute}.{p}"), *v));
        all.extend(each);
    }
    let all: Vec<(&str, u16)> = all.iter().map(|(a, v)| (a.as_str(), *v)).collect();
    cues(&[&all])
}

/// A movement on pan or tilt, as a step stores it.
fn step(by: i32) -> u16 {
    (32_768 + by / 2) as u16
}

const STEPS: u16 = 4;

/// Steps on all three: the dimmer over 10000, pan and tilt around 30000 and
/// 40000.
fn steps(count: u16, width: u16, amount: u16) -> Playback {
    let list = moving(
        &["dimmer", "pan", "tilt"],
        &[
            ("form", STEPS),
            ("steps", count),
            ("width", width),
            ("amount", amount),
        ],
        &[
            ("dimmer", 10_000),
            ("dimmer.to", 50_000),
            ("dimmer.to2", 20_000),
            ("dimmer.to3", 60_000),
            ("dimmer.to4", 0),
            ("pan", 30_000),
            ("pan.to", step(8000)),
            ("pan.to2", step(-4000)),
            ("pan.to3", step(-8000)),
            ("pan.to4", step(2000)),
            ("tilt", 40_000),
            ("tilt.to", step(2000)),
            ("tilt.to2", step(6000)),
            ("tilt.to3", step(-2000)),
            ("tilt.to4", step(-6000)),
        ],
    );
    started(&list)
}

/// What is sent in the middle of each of `count` steps.
fn middles(p: &mut Playback, count: i64) -> Vec<[u16; 3]> {
    (0..count)
        .map(|i| at(p, (2 * i + 1) * S / (2 * count)))
        .collect()
}

#[test]
fn steps_jump_from_one_to_the_next() {
    let two = [[50_000, 38_000, 42_000], [20_000, 26_000, 46_000]];
    assert_eq!(middles(&mut steps(2, 0, 65_535), 2), two);
    let three = [two[0], two[1], [60_000, 22_000, 38_000]];
    assert_eq!(middles(&mut steps(3, 0, 65_535), 3), three);
    let four = [two[0], two[1], three[2], [0, 32_000, 34_000]];
    assert_eq!(middles(&mut steps(4, 0, 65_535), 4), four);
    // Too many count as all there can be, and too few as 2.
    assert_eq!(middles(&mut steps(9, 0, 65_535), 4), four);
    assert_eq!(middles(&mut steps(65_535, 0, 65_535), 4), four);
    assert_eq!(middles(&mut steps(1, 0, 65_535), 2), two);
    assert_eq!(middles(&mut steps(0, 0, 65_535), 2), two);
}

#[test]
fn steps_glide_from_the_one_before() {
    // All the time: a quarter into a step is a quarter of the way there, and the
    // first comes from the last.
    let mut p = steps(2, 65_535, 65_535);
    assert_eq!(at(&mut p, S / 8), [27_500, 29_000, 45_000]);
    assert_eq!(at(&mut p, 5 * S / 8), [42_500, 35_000, 43_000]);
    let mut p = steps(3, 65_535, 65_535);
    assert_eq!(at(&mut p, S / 12), [57_500, 26_000, 39_000]);
    assert_eq!(at(&mut p, 9 * S / 12), [30_000, 25_000, 44_000]);
    let mut p = steps(4, 65_535, 65_535);
    assert_eq!(at(&mut p, S / 16), [12_500, 33_500, 36_000]);
    assert_eq!(at(&mut p, 13 * S / 16), [45_000, 24_500, 37_000]);
    // Half of the time: there in the middle of the step, and then it stays.
    let mut p = steps(2, 32_768, 65_535);
    assert_eq!(at(&mut p, S / 8), [35_000, 32_000, 44_000]);
    assert_eq!(at(&mut p, 3 * S / 8), [50_000, 38_000, 42_000]);
}

#[test]
fn half_the_amount_of_steps_goes_half_as_far() {
    let mut p = steps(2, 0, 32_768);
    let half = [[30_000, 34_000, 41_000], [15_000, 28_000, 43_000]];
    assert_eq!(middles(&mut p, 2), half);
}

#[test]
fn steps_stay_in_the_range_and_a_missing_one_moves_nothing() {
    let list = moving(
        &["pan", "tilt"],
        &[("form", STEPS), ("steps", 3), ("amount", 65_535)],
        &[
            ("pan", 65_000),
            ("pan.to", step(10_000)),
            ("pan.to2", step(-10_000)),
            ("tilt", 500),
            ("tilt.to", step(-10_000)),
        ],
    );
    let mut p = started(&list);
    let seen = [[0, 65_535, 0], [0, 55_000, 500], [0, 65_000, 500]];
    assert_eq!(middles(&mut p, 3), seen);
}

#[test]
fn a_cue_stores_and_fades_steps() {
    let effect = [
        ("dimmer.form", STEPS),
        ("dimmer.amount", 65_535),
        ("dimmer.speed", 6000),
        ("pan.form", STEPS),
        ("pan.amount", 65_535),
        ("pan.speed", 6000),
    ];
    let mut first = effect.to_vec();
    first.extend([
        ("dimmer.steps", 2),
        ("dimmer.to", 50_000),
        ("dimmer.to2", 20_000),
        ("pan.steps", 2),
        ("pan.to", step(8000)),
    ]);
    let list = cues(&[
        &first,
        &[
            ("dimmer.steps", 3),
            ("dimmer.to2", 40_000),
            ("dimmer.to3", 30_000),
            ("pan.to", step(4000)),
            ("pan.to2", step(-4000)),
        ],
    ]);
    let mut p = started(&list);
    assert_eq!(at(&mut p, 3 * S / 4), [20_000, 32_768, 32_768]);
    assert_eq!(
        p.effect_targets()[&("f".into(), "dimmer.to2".into())],
        20_000
    );
    p.go(1, &list, S, TEN).unwrap();
    // There are three steps at once. The values of the others fade.
    assert_eq!(at(&mut p, 6 * S + S / 4)[1], 38_668);
    assert_eq!(at(&mut p, 6 * S + S / 2)[0], 31_000);
    // The third step is new, so it fades in from nothing.
    assert_eq!(at(&mut p, 6 * S + 5 * S / 6)[0], 17_500);
    assert_eq!(at(&mut p, 12 * S + S / 2)[0], 40_000);
    assert_eq!(at(&mut p, 12 * S + 3 * S / 4)[1], 28_768);
    // While the effect fades out, its steps stay where they are.
    p.release(1, 20 * S, TEN).unwrap();
    assert_eq!(at(&mut p, 25 * S + S / 2), [18_000, 30_968, 32_768]);
    assert_eq!(at(&mut p, 30 * S + S / 2), [0, 32_768, 32_768]);
}

#[test]
fn the_forms_from_before_steps_are_unchanged() {
    // Sine, ramp, step and cosine, at 0.25, 0.625 and 0.75 of the cycle.
    let seen = [
        [[30_000, 32_768], [44_142, 44_353], [30_000, 32_768]],
        [[20_000, 24_576], [35_000, 36_864], [40_000, 40_960]],
        [[50_000, 49_152], [10_000, 16_384], [10_000, 16_384]],
        [[50_000, 49_152], [15_858, 21_183], [10_000, 16_384]],
    ];
    for (form, expected) in (0..).zip(seen) {
        let list = moving(
            &["dimmer", "pan", "tilt"],
            &[("form", form), ("width", 32_768)],
            &[
                ("dimmer", 10_000),
                ("dimmer.to", 50_000),
                ("dimmer.amount", 65_535),
                ("pan.amount", 32_768),
                ("tilt.amount", 32_768),
            ],
        );
        let mut p = started(&list);
        let times = [S / 4, 5 * S / 8, 3 * S / 4];
        // Pan and tilt are the same here.
        let expected = expected.map(|[dimmer, moved]| [dimmer, moved, moved]);
        assert_eq!(times.map(|t| at(&mut p, t)), expected, "form {form}");
    }
}

#[test]
fn a_step_that_comes_or_goes_fades_while_the_effect_runs() {
    let mut list = moving(
        &["dimmer", "pan"],
        &[("form", STEPS), ("steps", 2), ("amount", 65_535)],
        &[("dimmer.to", 50_000), ("pan.to", step(8000))],
    );
    list.add_cue("2", "2", &[]).unwrap();
    list.add_cue("3", "3", &[]).unwrap();
    // Only cue 2 has a second step.
    list.set_value("2", "f", "dimmer.to2", 40_000, true)
        .unwrap();
    list.set_value("2", "f", "pan.to2", step(-8000).into(), true)
        .unwrap();
    let mut p = started(&list);
    // The second step is on at these times.
    let second = |p: &mut Playback, t: i64| {
        let [dimmer, pan, _] = at(p, t * S + 3 * S / 4);
        (dimmer, pan)
    };
    assert_eq!(second(&mut p, 0), (0, 32_768));
    p.go(1, &list, S, TEN).unwrap();
    assert_eq!(second(&mut p, 6), (23_000, 28_168));
    assert_eq!(second(&mut p, 11), (40_000, 24_768));
    // The cue after it is without it again.
    p.go(1, &list, 20 * S, TEN).unwrap();
    assert_eq!(second(&mut p, 25), (17_000, 29_368));
    assert_eq!(second(&mut p, 30), (0, 32_768));
    // Going back brings it, and further back takes it away.
    p.back(1, &list, 40 * S, TEN).unwrap();
    assert_eq!(second(&mut p, 45), (23_000, 28_168));
    p.back(1, &list, 60 * S, TEN).unwrap();
    assert_eq!(second(&mut p, 65), (17_000, 29_368));
    assert_eq!(second(&mut p, 70), (0, 32_768));
}

#[test]
fn a_step_that_goes_with_its_effect_stays_while_that_fades_out() {
    let mut list = moving(
        &["dimmer"],
        &[("form", STEPS), ("steps", 2), ("amount", 65_535)],
        &[("dimmer.to", 50_000), ("dimmer.to2", 40_000)],
    );
    let out = [("f", "dimmer.amount", Some(0)), ("f", "dimmer.to2", None)];
    list.add_cue("2", "2", &out).unwrap();
    let mut p = started(&list);
    p.go(1, &list, S, TEN).unwrap();
    assert_eq!(at(&mut p, 6 * S + 3 * S / 4)[0], 17_000);
}

/// What is sent to `gobo`, 40 times a second for one second.
fn gobo(p: &mut Playback, from: i64) -> Vec<u8> {
    let mut frames = [[0; FRAME_SIZE]; 1];
    let mut seen: Vec<u8> = (0..40)
        .map(|i| {
            p.render_into(from + i * S / 40, &mut frames).unwrap();
            frames[0][2]
        })
        .collect();
    seen.dedup();
    seen
}

#[test]
fn what_snaps_has_steps_that_jump_and_no_other_effect() {
    // Steps through 10, 200 and 90, asked to glide all the way.
    let steps: Set = &[
        ("gobo", 0),
        ("gobo.amount", 65_535),
        ("gobo.form", STEPS),
        ("gobo.steps", 3),
        ("gobo.width", 65_535),
        ("gobo.to", 10 * 257),
        ("gobo.to2", 200 * 257),
        ("gobo.to3", 90 * 257),
        ("gobo.speed", 6000),
    ];
    let sine: Set = &[("gobo.form", 0)];
    let list = cues(&[steps, sine]);
    let mut p = playback();
    p.go(1, &list, 0, TEN).unwrap();
    assert_eq!(gobo(&mut p, 0), [10, 200, 90]);
    // A cue that makes it a sine stops it: a wheel never runs one.
    p.go(1, &list, 20 * S, TEN).unwrap();
    assert_eq!(gobo(&mut p, 20 * S), [0]);
    // Released, it stays on its values until it is gone.
    p.goto(1, &list, "1", 40 * S, NOW).unwrap();
    assert_eq!(gobo(&mut p, 40 * S), [10, 200, 90]);
    p.release(1, 41 * S, TEN).unwrap();
    for t in 0..12 {
        let seen = gobo(&mut p, (41 + t) * S);
        assert!(
            seen.iter().all(|v| [0, 10, 90, 200].contains(v)),
            "{seen:?}"
        );
    }

    // By hand the other forms are refused, and an amount needs a form.
    let mut p = playback();
    for form in 0..STEPS {
        assert!(p.set_programmer("f", "gobo.form", form.into()).is_err());
    }
    p.set_programmer("f", "gobo.form", STEPS.into()).unwrap();
    let alone = cues(&[&[("gobo.amount", 65_535), ("gobo.to", 9000)]]);
    assert!(p.go(1, &alone, 0, NOW).is_err());
}

const FOLLOW: u16 = 5;
const HALF: u16 = 32_768;
const QUARTER: u16 = 16_384;

/// Sines at one cycle a second: the dimmer from 10000 to 50000, and pan around
/// 30000 over half the range. Variable 1 has their size, 2 their speed.
fn varied() -> CueList {
    moving(
        &["dimmer", "pan"],
        &[("sizeby", 1), ("speedby", 2)],
        &[
            ("dimmer", 10_000),
            ("dimmer.to", 50_000),
            ("dimmer.amount", 65_535),
            ("pan", 30_000),
            ("pan.amount", 32_768),
        ],
    )
}

fn set(p: &mut Playback, number: u16, level: u16) {
    assert!(p.set_variable(number, level));
}

#[test]
fn a_variable_multiplies_the_size() {
    // The top of the sine, and pan a quarter of the range up.
    for (level, seen) in [
        (65_535, [50_000, 46_384]),
        (HALF, [30_000, 38_192]),
        (QUARTER, [20_000, 34_096]),
        (0, [10_000, 30_000]),
    ] {
        let mut p = started(&varied());
        set(&mut p, 1, level);
        let [dimmer, pan, _] = at(&mut p, S / 2);
        assert_eq!([dimmer, pan], seen, "{level}");
    }
}

#[test]
fn a_size_of_nothing_keeps_the_cycle() {
    let mut p = started(&varied());
    set(&mut p, 1, 0);
    assert_eq!(at(&mut p, S / 4)[0], 10_000);
    set(&mut p, 1, 65_535);
    assert_eq!(at(&mut p, S / 2)[0], 50_000);
}

#[test]
fn a_variable_multiplies_the_speed_without_a_jump() {
    let mut p = started(&varied());
    assert_eq!(at(&mut p, S / 4)[0], 30_000);
    set(&mut p, 2, HALF);
    assert_eq!(at(&mut p, S / 4)[0], 30_000);
    // Half a second for a quarter of the cycle.
    assert_eq!(at(&mut p, 3 * S / 4)[0], 50_000);
    set(&mut p, 2, 0);
    assert_eq!(at(&mut p, 3 * S / 4)[0], 50_000);
    assert_eq!(at(&mut p, 10 * S)[0], 50_000);
    set(&mut p, 2, 65_535);
    assert_eq!(at(&mut p, 10 * S)[0], 50_000);
    assert_eq!(at(&mut p, 10 * S + S / 4)[0], 30_000);
}

#[test]
fn a_change_of_size_leaves_the_cycle_where_it_is() {
    let mut p = started(&varied());
    assert_eq!(at(&mut p, S / 2)[0], 50_000);
    set(&mut p, 1, HALF);
    assert_eq!(at(&mut p, S / 2)[0], 30_000);
    assert_eq!(at(&mut p, 3 * S / 4)[0], 20_000);
}

#[test]
fn speed_masters_and_variables_both_count() {
    let mut p = started(&varied());
    let master = Master {
        does: Does::Speed,
        ..Master::default()
    };
    p.set_masters(Masters {
        all: BTreeMap::from([("s".to_string(), master)]),
        ..Masters::default()
    });
    assert!(p.set_master_level("s", 20_000));
    set(&mut p, 2, HALF);
    at(&mut p, 0);
    assert_eq!(at(&mut p, S / 2)[0], 50_000);
}

#[test]
fn an_effect_on_the_beat_keeps_it() {
    let list = moving(
        &["dimmer"],
        &[("speedby", 2), ("beats", 200)],
        &[("dimmer.to", 50_000), ("dimmer.amount", 65_535)],
    );
    // Two beats at 120 take a second.
    let mut p = started(&list);
    set(&mut p, 2, QUARTER);
    assert_eq!(at(&mut p, S / 2)[0], 50_000);
    set(&mut p, 2, 0);
    assert_eq!(at(&mut p, S)[0], 0);
}

#[test]
fn a_variable_without_a_level_or_none_counts_as_all_of_it() {
    let mut p = started(&varied());
    set(&mut p, 3, 0);
    assert_eq!(at(&mut p, S / 2)[..2], [50_000, 46_384]);
    for number in [0, 65] {
        assert!(!p.set_variable(number, 0));
    }
    // Neither is one a variable in a cue.
    for number in [0, 65] {
        let mut list = varied();
        list.set_value("1", "f", "dimmer.sizeby", number, true)
            .unwrap();
        let mut p = started(&list);
        set(&mut p, 1, 0);
        set(&mut p, 64, 0);
        assert_eq!(at(&mut p, S / 2)[0], 50_000, "{number}");
    }
}

/// Follow on all three: the dimmer towards 50000, pan and tilt by 8000 and
/// -4000 from where they are.
fn following(amount: u16) -> CueList {
    moving(
        &["dimmer", "pan", "tilt"],
        &[("form", FOLLOW), ("sizeby", 64), ("amount", amount)],
        &[
            ("dimmer", 10_000),
            ("dimmer.to", 50_000),
            ("pan", 30_000),
            ("pan.to", step(8000)),
            ("tilt", 40_000),
            ("tilt.to", step(-4000)),
        ],
    )
}

#[test]
fn follow_goes_as_far_as_the_variable_says() {
    let mut p = started(&following(65_535));
    // No level yet.
    assert_eq!(at(&mut p, 0), [50_000, 38_000, 36_000]);
    for (level, seen) in [
        (0, [10_000, 30_000, 40_000]),
        (QUARTER, [20_000, 32_000, 39_000]),
        (HALF, [30_000, 34_000, 38_000]),
        (65_535, [50_000, 38_000, 36_000]),
    ] {
        set(&mut p, 64, level);
        // The time does not count.
        for t in [S / 8, S / 2, 7 * S / 8] {
            assert_eq!(at(&mut p, S + t), seen, "{level}");
        }
    }
    // The amount and the level, each once.
    let mut p = started(&following(HALF));
    set(&mut p, 64, HALF);
    assert_eq!(at(&mut p, S), [20_000, 32_000, 39_000]);
}

#[test]
fn a_stored_cue_and_a_kept_state_give_the_same() {
    let list = CueList::loads(&following(65_535).dumps()).unwrap();
    let mut p = started(&list);
    set(&mut p, 64, QUARTER);
    let seen = at(&mut p, S / 3);
    assert_eq!(seen, [20_000, 32_000, 39_000]);
    let kept = serde_json::to_string(&p.save()).unwrap();
    let mut next = head();
    next.restore(serde_json::from_str(&kept).unwrap());
    assert_eq!(at(&mut next, S / 3), seen);
    // Releasing fades out what there is, with the variable as it is.
    next.release(1, S, TEN).unwrap();
    // The dimmer under it is half gone, and so is the amount.
    assert_eq!(at(&mut next, 6 * S)[..2], [10_625, 32_384]);
    assert_eq!(at(&mut next, 11 * S), [0, 32_768, 32_768]);
}

#[test]
fn a_later_cue_changes_the_variable_at_once() {
    let mut list = following(65_535);
    list.add_cue("2", "2", &[]).unwrap();
    list.set_value("2", "f", "dimmer.sizeby", 2, true).unwrap();
    let mut p = started(&list);
    set(&mut p, 64, HALF);
    assert_eq!(at(&mut p, 0)[0], 30_000);
    p.go(1, &list, S, TEN).unwrap();
    assert_eq!(at(&mut p, S)[0], 50_000);
}

#[test]
fn the_engine_takes_the_level_of_a_variable() {
    let mut stage = Stage::new().unwrap();
    let message = encode(&Do::Variable(64, 100)).unwrap();
    assert!(stage.act(decode(&message).unwrap(), 0).is_ok());
    for number in [0, 65] {
        assert!(stage.act(Do::Variable(number, 0), 0).is_err());
    }
}

#[test]
fn a_new_effect_falls_in_by_its_own_speed_and_variable() {
    let effect = |attribute: &str, speed: u16| {
        [("speed", speed), ("speedby", 2), ("amount", 32_768)]
            .map(|(p, v)| (format!("{attribute}.{p}"), v))
    };
    let mut first = vec![("dimmer.to".to_string(), 50_000)];
    first.extend(effect("dimmer", 6000));
    // Pan is half as fast as the dimmer, tilt as fast.
    let mut second = effect("pan", 3000).to_vec();
    second.extend(effect("tilt", 6000));
    let first: Vec<(&str, u16)> = first.iter().map(|(a, v)| (a.as_str(), *v)).collect();
    let second: Vec<(&str, u16)> = second.iter().map(|(a, v)| (a.as_str(), *v)).collect();
    let list = cues(&[&first, &second]);
    let mut p = started(&list);
    at(&mut p, S / 4);
    set(&mut p, 2, 0);
    at(&mut p, S / 4);
    p.go(1, &list, S / 4, NOW).unwrap();
    // Pan starts its cycle. Tilt is with the dimmer, a quarter into it.
    assert_eq!(at(&mut p, S / 4)[1..], [16_384, 32_768]);
}

#[test]
fn a_variable_takes_steps_off_what_snaps_all_at_once() {
    let list = cues(&[&[
        ("gobo.amount", 65_535),
        ("gobo.form", STEPS),
        ("gobo.steps", 2),
        ("gobo.to", 10 * 257),
        ("gobo.to2", 200 * 257),
        ("gobo.speed", 6000),
        ("gobo.sizeby", 1),
    ]]);
    let mut p = playback();
    p.go(1, &list, 0, NOW).unwrap();
    for (t, level, seen) in [
        (0, 40_000, &[10, 200][..]),
        (1, HALF - 1, &[0]),
        (2, 0, &[0]),
    ] {
        set(&mut p, 1, level);
        assert_eq!(gobo(&mut p, t * S), seen, "{level}");
    }
    assert!(p.set_programmer("f", "gobo.form", FOLLOW.into()).is_err());
}

const RAMP: u16 = 1;

/// Ramps of 4 beats: the dimmer towards 40000, and pan half as wide as the range
/// around 32768. `dimmer` and `pan` are their speed masters, if they have one.
fn on_masters(dimmer: Option<u16>, pan: Option<u16>) -> CueList {
    let shared = [("form", RAMP), ("beats", 400)];
    let mut set = vec![
        ("dimmer.to", 40_000),
        ("dimmer.amount", 65_535),
        ("pan.amount", 32_768),
    ];
    set.extend(dimmer.map(|n| ("dimmer.master", n)));
    set.extend(pan.map(|n| ("pan.master", n)));
    moving(&["dimmer", "pan"], &shared, &set)
}

/// The dimmer and pan.
fn both(p: &mut Playback, t: i64) -> [u16; 2] {
    let [dimmer, pan, _] = at(p, t);
    [dimmer, pan]
}

/// The dimmer on speed master 1 at 120, pan on number 2 at 60.
fn two_tempos() -> Playback {
    let mut p = head();
    p.set_tempo(2, 6_000, 0).unwrap();
    p.go(1, &on_masters(None, Some(2)), 0, NOW).unwrap();
    assert_eq!(both(&mut p, 0), [0, 16_384]);
    p
}

#[test]
fn two_effects_follow_two_speed_masters() {
    let mut p = two_tempos();
    // Half a cycle of the one, a quarter of the other.
    assert_eq!(both(&mut p, S), [20_000, 24_576]);
    // A new tempo makes no jump.
    p.set_tempo(2, 24_000, S).unwrap();
    assert_eq!(both(&mut p, S), [20_000, 24_576]);
    // Pan goes on with it, and the dimmer as before.
    assert_eq!(both(&mut p, 3 * S / 2), [30_000, 40_960]);
    assert_eq!([p.tempo(1), p.tempo(2)], [12_000, 24_000]);
}

#[test]
fn pause_holds_all_speed_masters() {
    let mut p = two_tempos();
    p.pause(S).unwrap();
    assert_eq!(both(&mut p, 5 * S), [20_000, 24_576]);
    let beats = [1, 2, 10].map(|n| p.beat_at(n, 5 * S).unwrap());
    assert_eq!(beats, [2.0, 1.0, 2.0]);
    p.resume(5 * S).unwrap();
    assert_eq!(both(&mut p, 11 * S / 2), [30_000, 28_672]);
}

#[test]
fn a_cue_stores_and_changes_the_speed_master() {
    let mut list = on_masters(Some(3), None);
    list.add_cue("2", "2", &[]).unwrap();
    list.set_value("2", "f", "dimmer.master", 2, true).unwrap();
    let list = CueList::loads(&list.dumps()).unwrap();
    let mut p = head();
    p.set_tempo(2, 6_000, 0).unwrap();
    p.set_tempo(3, 24_000, 0).unwrap();
    p.go(1, &list, 0, NOW).unwrap();
    at(&mut p, 0);
    assert_eq!(at(&mut p, S / 4)[0], 10_000);
    // It does not fade, though the cue does.
    p.go(1, &list, S / 4, TEN).unwrap();
    assert_eq!(at(&mut p, S / 4)[0], 2_500);
}

#[test]
fn a_number_without_a_speed_master_is_number_1() {
    for number in [0, 1, 11, 65_535] {
        let mut p = head();
        p.set_tempo(2, 6_000, 0).unwrap();
        p.set_tempo(10, 6_000, 0).unwrap();
        p.go(1, &on_masters(Some(number), None), 0, NOW).unwrap();
        at(&mut p, 0);
        assert_eq!(at(&mut p, S / 2)[0], 10_000, "{number}");
    }
}

#[test]
fn a_show_without_a_speed_master_is_as_before() {
    let mut p = head();
    p.go(1, &on_masters(None, None), 0, NOW).unwrap();
    for number in 2..=10 {
        p.set_tempo(number, 3_000, 0).unwrap();
    }
    assert_eq!(both(&mut p, 0), [0, 16_384]);
    assert_eq!(both(&mut p, S / 2), [10_000, 24_576]);
    assert_eq!(both(&mut p, 3 * S / 2), [30_000, 40_960]);
}

#[test]
fn without_beats_a_speed_master_does_nothing() {
    let list = moving(
        &["dimmer"],
        &[("form", RAMP), ("master", 2)],
        &[("dimmer.to", 40_000), ("dimmer.amount", 65_535)],
    );
    let mut p = head();
    p.set_tempo(2, 3_000, 0).unwrap();
    p.go(1, &list, 0, NOW).unwrap();
    at(&mut p, 0);
    assert_eq!(at(&mut p, S / 4)[0], 10_000);
}

#[test]
fn a_kept_state_has_all_speed_masters() {
    let mut p = two_tempos();
    p.set_tempo(10, 9_000, 0).unwrap();
    assert_eq!(both(&mut p, S), [20_000, 24_576]);
    let kept = serde_json::to_value(p.save()).unwrap();
    let mut next = head();
    next.restore(serde_json::from_value(kept.clone()).unwrap());
    assert_eq!(both(&mut next, 3 * S / 2), [30_000, 28_672]);
    assert_eq!([next.tempo(2), next.tempo(10)], [6_000, 9_000]);

    // As an engine with one beat kept it.
    let mut old = kept;
    let fields = old.as_object_mut().unwrap();
    assert!(fields.remove("more_beats").is_some());
    for clock in fields["clocks"].as_array_mut().unwrap() {
        assert!(clock[1].as_object_mut().unwrap().remove("master").is_some());
    }
    old["beat"]["tempo"] = 6_000.into();
    let mut next = head();
    next.restore(serde_json::from_value(old).unwrap());
    assert_eq!([1, 2, 10].map(|n| next.tempo(n)), [6_000, 12_000, 12_000]);
}

/// Tempo and beat of each speed master, as the engine tells them.
fn told(stage: &Stage, t: i64) -> Vec<(u16, f64)> {
    let Ok(Answer::Look(look)) = stage.ask(&Ask::Look, t) else {
        panic!("no look")
    };
    let all: Vec<_> = look
        .speed_masters
        .iter()
        .map(|m| (m.tempo, m.beat))
        .collect();
    assert_eq!(all[0], (look.tempo, look.beat));
    all
}

#[test]
fn the_engine_takes_tempo_tap_and_first_beat_for_each_speed_master() {
    let mut stage = Stage::new().unwrap();
    let act = |stage: &mut Stage, number, what, t| {
        let message = encode(&Do::SpeedMaster(number, what)).unwrap();
        stage.act(decode(&message).unwrap(), t)
    };
    assert_eq!(told(&stage, 0), [(12_000, 0.0); 10]);
    // Two taps a second apart on number 3 are 60 beats a minute.
    let tapped = act(&mut stage, 3, Rhythm::Tap, 0);
    assert_eq!(tapped, Ok(Answer::Tapped(false)));
    // Taps elsewhere are not between them.
    stage.act(Do::Tap, S / 2).unwrap();
    let tapped = act(&mut stage, 3, Rhythm::Tap, S);
    assert_eq!(tapped, Ok(Answer::Tapped(true)));
    act(&mut stage, 10, Rhythm::Tempo(9_000), S).unwrap();
    let all = told(&stage, S);
    assert_eq!(
        [0, 1, 2, 9].map(|i| all[i].0),
        [12_000, 12_000, 6_000, 9_000]
    );

    act(&mut stage, 3, Rhythm::One, 2 * S).unwrap();
    let all = told(&stage, 2 * S);
    assert_eq!([all[2].1, all[1].1], [0.0, 4.0]);

    let before = told(&stage, 3 * S);
    for number in [0, 11] {
        for what in [Rhythm::Tap, Rhythm::One, Rhythm::Tempo(3_000)] {
            let refused = act(&mut stage, number, what, 3 * S);
            assert_eq!(refused, Err(format!("no speed master {number}")));
        }
    }
    assert_eq!(told(&stage, 3 * S), before);
}

/// Every kind of thing that moves a clock, and what is sent after each.
fn a_busy_evening() -> Vec<[u16; 3]> {
    let effect = |attribute: &str, form: u16, speed: u16, beats: u16| {
        [
            ("form", form),
            ("speed", speed),
            ("beats", beats),
            ("amount", 65_535),
        ]
        .map(|(p, v)| (format!("{attribute}.{p}"), v))
    };
    let mut first = vec![("dimmer.to".to_string(), 50_000)];
    first.extend(effect("dimmer", RAMP, 6000, 0));
    first.extend(effect("pan", 0, 0, 300));
    let mut second = effect("tilt", RAMP, 6000, 0).to_vec();
    second.push(("pan.beats".to_string(), 500));
    let first: Vec<(&str, u16)> = first.iter().map(|(a, v)| (a.as_str(), *v)).collect();
    let second: Vec<(&str, u16)> = second.iter().map(|(a, v)| (a.as_str(), *v)).collect();
    let list = cues(&[&first, &second]);
    let mut p = started(&list);
    let mut seen = vec![at(&mut p, 7 * S / 10)];
    p.set_tempo(1, 9_000, S).unwrap();
    seen.push(at(&mut p, 17 * S / 10));
    p.go(1, &list, 2 * S, NOW).unwrap();
    seen.push(at(&mut p, 2 * S));
    p.align_beat(1, 23 * S / 10).unwrap();
    seen.push(at(&mut p, 26 * S / 10));
    p.follow_beat(1, 13_000, (0.5, 4.0), 3 * S).unwrap();
    seen.push(at(&mut p, 32 * S / 10));
    p.restart_beat(1, 41 * S / 10).unwrap();
    seen.push(at(&mut p, 42 * S / 10));
    p.pause(5 * S).unwrap();
    seen.push(at(&mut p, 9 * S));
    p.resume(9 * S).unwrap();
    seen.push(at(&mut p, 123 * S / 10));
    seen
}

#[test]
fn old_effects_give_the_same_output_as_before() {
    let seen = [
        [35_000, 64_819, 32_768],
        [35_000, 180, 32_768],
        [0, 42_894, 1],
        [30_000, 8_257, 39_322],
        [10_000, 1_541, 13_107],
        [10_000, 50_045, 13_107],
        [0, 58_016, 1],
        [15_000, 18_816, 19_661],
    ];
    assert_eq!(a_busy_evening(), seen);
}

/// The whole turns of the effect on an attribute at `t`, after a frame then.
fn turns(p: &mut Playback, attribute: &str, t: i64) -> u64 {
    at(p, t);
    p.turn_at("f", attribute, t).unwrap().unwrap().0
}

#[test]
fn turns_count_from_the_start_over_a_change_of_speed() {
    let mut p = started(&varied());
    assert_eq!(turns(&mut p, "dimmer", 0), 0);
    assert_eq!(turns(&mut p, "dimmer", 9 * S / 10), 0);
    assert_eq!(turns(&mut p, "dimmer", S), 1);
    // Also over frames that are many cycles apart.
    assert_eq!(turns(&mut p, "dimmer", 13 * S / 4), 3);
    // Half the speed, and then none.
    set(&mut p, 2, HALF);
    assert_eq!(turns(&mut p, "dimmer", 13 * S / 4), 3);
    assert_eq!(turns(&mut p, "dimmer", 17 * S / 4), 3);
    assert_eq!(turns(&mut p, "dimmer", 6 * S), 4);
    set(&mut p, 2, 0);
    assert_eq!(turns(&mut p, "dimmer", 6 * S), 4);
    assert_eq!(turns(&mut p, "dimmer", 60 * S), 4);
    // A pause holds them.
    set(&mut p, 2, 65_535);
    at(&mut p, 60 * S);
    p.pause(60 * S).unwrap();
    assert_eq!(turns(&mut p, "dimmer", 90 * S), 4);
    p.resume(90 * S).unwrap();
    assert_eq!(turns(&mut p, "dimmer", 91 * S), 5);
    assert_eq!(p.turn_at("f", "tilt", 91 * S).unwrap(), None);
}

#[test]
fn a_new_effect_that_falls_in_starts_at_turn_0() {
    let mut list = varied();
    list.add_cue("2", "2", &[]).unwrap();
    for (param, value) in [("speed", 6000), ("amount", 32_768), ("speedby", 2)] {
        let name = format!("tilt.{param}");
        list.set_value("2", "f", &name, value, true).unwrap();
    }
    let mut p = started(&list);
    at(&mut p, 11 * S / 4);
    p.go(1, &list, 11 * S / 4, NOW).unwrap();
    at(&mut p, 11 * S / 4);
    let turn = |p: &Playback, a: &str| p.turn_at("f", a, 11 * S / 4).unwrap().unwrap();
    assert_eq!(turn(&p, "dimmer"), (2, 0.75));
    assert_eq!(turn(&p, "tilt"), (0, 0.75));
    assert_eq!(turns(&mut p, "tilt", 3 * S), 1);
}

#[test]
fn turns_on_the_beat_keep_count_over_tempo_beats_and_master() {
    // Cycles of 4 beats, 2 s at 120.
    let mut list = on_masters(None, None);
    list.add_cue("2", "2", &[]).unwrap();
    list.set_value("2", "f", "dimmer.beats", 100, true).unwrap();
    list.add_cue("3", "3", &[]).unwrap();
    list.set_value("3", "f", "dimmer.master", 2, true).unwrap();
    list.add_cue("4", "4", &[]).unwrap();
    list.set_value("4", "f", "dimmer.beats", 0, true).unwrap();
    let mut p = started(&list);
    assert_eq!(turns(&mut p, "dimmer", 5 * S), 2);
    p.set_tempo(1, 24_000, 5 * S).unwrap();
    assert_eq!(turns(&mut p, "dimmer", 5 * S), 2);
    assert_eq!(turns(&mut p, "dimmer", 6 * S), 3);
    // 14 beats. One beat for a cycle is cycle 14 of the beat, not 11 more turns.
    p.go(1, &list, 6 * S, NOW).unwrap();
    assert_eq!(turns(&mut p, "dimmer", 6 * S), 3);
    assert_eq!(turns(&mut p, "dimmer", 13 * S / 2), 5);
    // Speed master 2 has 13 beats and is at 120.
    p.go(1, &list, 13 * S / 2, NOW).unwrap();
    assert_eq!(turns(&mut p, "dimmer", 13 * S / 2), 5);
    assert_eq!(turns(&mut p, "dimmer", 15 * S / 2), 7);
    // To a speed of its own, at one cycle a second.
    p.go(1, &list, 15 * S / 2, NOW).unwrap();
    assert_eq!(turns(&mut p, "dimmer", 15 * S / 2), 7);
    assert_eq!(turns(&mut p, "dimmer", 17 * S / 2), 8);
}

#[test]
fn corrections_of_the_beat_neither_lose_nor_double_a_turn() {
    let mut p = started(&on_masters(None, None));
    let mut last = 0;
    let mut wraps = 0;
    let mut was = 0.0;
    for frame in 0..2_000 {
        let t = frame * S / 50;
        match frame % 90 {
            30 => p.align_beat(1, t).unwrap(),
            60 => {
                let place = f64::from(u32::try_from(frame % 7).unwrap()) / 2.0;
                p.follow_beat(1, 9_000, (place, 4.0), t).unwrap();
            }
            _ => {}
        }
        at(&mut p, t);
        let (turns, phase) = p.turn_at("f", "dimmer", t).unwrap().unwrap();
        wraps += u64::from(phase < was);
        assert_eq!(turns, wraps, "frame {frame}");
        assert!(turns >= last);
        (last, was) = (turns, phase);
    }
    assert!(last > 10);
}

#[test]
fn a_restart_of_the_beat_keeps_the_turns() {
    // Just before and just after the start of a cycle of 2 s.
    for (t, before, after) in [(58 * S / 10, 2, 3), (62 * S / 10, 3, 3)] {
        let mut p = started(&on_masters(None, None));
        assert_eq!(turns(&mut p, "dimmer", t), before);
        p.restart_beat(1, t).unwrap();
        assert_eq!(turns(&mut p, "dimmer", t), before);
        // Where it gets during the first beat, going on or back.
        assert_eq!(turns(&mut p, "dimmer", t + S / 2), after);
        assert_eq!(turns(&mut p, "dimmer", t + 3 * S / 2), after);
        assert_eq!(turns(&mut p, "dimmer", t + 5 * S / 2), after + 1);
        // Twice with no frame between.
        p.restart_beat(1, t + 5 * S / 2).unwrap();
        p.restart_beat(1, t + 5 * S / 2).unwrap();
        assert_eq!(turns(&mut p, "dimmer", t + 5 * S / 2), after + 1);
    }
}

#[test]
fn turns_are_kept_and_an_older_state_begins_at_0() {
    let mut p = two_tempos();
    set(&mut p, 1, HALF);
    at(&mut p, 9 * S);
    let kept = serde_json::to_value(p.save()).unwrap();
    let mut next = head();
    next.restore(serde_json::from_value(kept.clone()).unwrap());
    assert_eq!(turns(&mut next, "dimmer", 9 * S), 4);
    assert_eq!(turns(&mut next, "pan", 9 * S), 2);
    assert_eq!(turns(&mut next, "dimmer", 10 * S), 5);

    // With a speed of its own, too.
    let mut own = started(&varied());
    at(&mut own, 7 * S / 2);
    let state = serde_json::to_string(&own.save()).unwrap();
    let mut again = head();
    again.restore(serde_json::from_str(&state).unwrap());
    assert_eq!(turns(&mut again, "dimmer", 4 * S), 4);

    // As an engine that did not count them kept it.
    let mut old = kept;
    for clock in old["clocks"].as_array_mut().unwrap() {
        let fields = clock[1].as_object_mut().unwrap();
        assert!(fields.remove("turns").is_some());
        assert!(fields.remove("origin").is_some());
    }
    let mut next = head();
    next.restore(serde_json::from_value(old).unwrap());
    assert_eq!(turns(&mut next, "dimmer", 9 * S), 0);
    assert_eq!(turns(&mut next, "dimmer", 10 * S), 1);
}

#[test]
fn random_numbers_are_the_same_everywhere() {
    let numbers = [
        random(0, 0, 0, 0),
        random(1, 0, 0, 0),
        random(1, 1, 0, 0),
        random(1, 1, 1, 0),
        random(1, 1, 1, 1),
        random(u64::MAX, u64::MAX, u32::MAX, u32::MAX),
    ];
    let fixed = [
        0.1296456182997474,
        0.8847898165349132,
        0.7867101553239042,
        0.24463888341219708,
        0.8834677013996491,
        0.8247763105834313,
    ];
    assert_eq!(numbers, fixed);
    let order: Vec<u32> = (0..10).map(|place| random_place(1, 0, place, 10)).collect();
    assert_eq!(order, [2, 5, 8, 6, 9, 4, 3, 0, 1, 7]);
    let next: Vec<u32> = (0..10).map(|place| random_place(1, 1, place, 10)).collect();
    assert_eq!(next, [5, 0, 7, 2, 4, 8, 9, 3, 6, 1]);
    assert_eq!(
        random_place(u64::MAX, u64::MAX, u32::MAX - 1, u32::MAX),
        4_212_337_306
    );
    assert_eq!([random_place(5, 5, 3, 0), random_place(5, 5, 3, 1)], [0, 0]);
    assert_eq!(random_place(1, 0, 12, 10), random_place(1, 0, 2, 10));
}

#[test]
fn each_lamp_gets_a_place_of_its_own() {
    for n in 1..=500 {
        for (seed, turn) in [(0, 0), (7, u64::from(n))] {
            let mut taken = vec![false; n as usize];
            for place in 0..n {
                let to = random_place(seed, turn, place, n) as usize;
                assert!(!std::mem::replace(&mut taken[to], true), "{n}");
            }
        }
    }
}

#[test]
fn random_numbers_and_places_are_spread_evenly() {
    // 100 000 numbers in 10 parts, over each of the four in turn.
    for which in 0..4 {
        let mut parts = [0u32; 10];
        for i in 0..100_000u32 {
            let mut four = [3, 5, 7, 11];
            four[which] = i;
            let [seed, turn, place, purpose] = four;
            let number = random(seed.into(), turn.into(), place, purpose);
            assert!((0.0..1.0).contains(&number));
            parts[(number * 10.0) as usize] += 1;
        }
        let even = parts.iter().all(|&n| (9_600..10_400).contains(&n));
        assert!(even, "{which}: {parts:?}");
    }
    // Every lamp comes to every place about as often, over turns and over seeds.
    for n in [2, 3, 5, 8, 13] {
        for over_turns in [true, false] {
            let mut seen = vec![0u32; (n * n) as usize];
            for i in 0..1_000 * u64::from(n) {
                let (seed, turn) = if over_turns { (9, i) } else { (i, 9) };
                for place in 0..n {
                    let to = random_place(seed, turn, place, n);
                    seen[(place * n + to) as usize] += 1;
                }
            }
            let even = seen.iter().all(|c| (850..1_150).contains(c));
            assert!(even, "{n} {over_turns}: {seen:?}");
        }
    }
}
