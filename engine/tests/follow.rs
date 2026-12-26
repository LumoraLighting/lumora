//! A stage that runs takes over the state of another one, with a clock of its
//! own, and then sends the same frames. Nothing is sent to a network.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

use lumora_engine::cues::CueList;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::output::{Config, Destination, Output};
use lumora_engine::profile::{Frame, Profile};
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::stage::{Stage, Transfer};
use lumora_engine::wire::{
    decode, encode, Answer, Ask, Do, Edit, ListEdit, Patched, Play, Rhythm, MAIN,
};

const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
const S: i64 = 1_000_000;
/// Between two frames.
const STEP: i64 = 23_000;

type Set = (&'static str, &'static str, Option<i64>);

fn list(number: u64, cues: &[(&str, &[Set], Option<i64>)]) -> ListEdit {
    let mut all = CueList::new();
    for (n, (id, values, follow)) in cues.iter().enumerate() {
        all.add_cue(id, &(n + 1).to_string(), values).unwrap();
        all.set_follow(id, *follow).unwrap();
    }
    ListEdit {
        number,
        cues: all,
        priority: 5,
        ..ListEdit::default()
    }
}

fn patch(units: &[(u64, &str, u32)]) -> Patched {
    let unit = |&(number, name, universe): &(u64, &str, u32)| {
        let unit = Unit {
            fixture: name.into(),
            kind: "ltx".into(),
            universe: universe.into(),
            address: 1,
            more: Vec::new(),
        };
        (number, unit)
    };
    Patched {
        units: units.iter().map(unit).collect::<Units>(),
        types: Types::from([("ltx".to_string(), Profile::loads(PROFILE).unwrap())]),
    }
}

/// Fades, an effect with a speed of its own, one on speed master 2, and a
/// chaser in list 2.
fn show() -> Edit {
    let main = list(
        MAIN,
        &[
            (
                "a",
                &[
                    ("one", "dimmer", Some(60_000)),
                    ("one", "pan", Some(10_000)),
                    ("two", "dimmer", Some(30_000)),
                ],
                None,
            ),
            (
                "b",
                &[
                    ("one", "dimmer", Some(20_000)),
                    ("one", "pan", Some(50_000)),
                    ("one", "cyan.amount", Some(65_535)),
                    ("one", "cyan.to", Some(65_535)),
                    ("one", "cyan.speed", Some(6_000)),
                    ("two", "magenta.amount", Some(65_535)),
                    ("two", "magenta.to", Some(65_535)),
                    ("two", "magenta.beats", Some(200)),
                    ("two", "magenta.master", Some(2)),
                ],
                None,
            ),
            ("c", &[("one", "dimmer", Some(5_000))], None),
        ],
    );
    let step = Some(700_000);
    let chaser = list(
        2,
        &[
            ("x", &[("two", "pan", Some(1_000))], step),
            ("y", &[("two", "pan", Some(30_000))], step),
            ("z", &[("two", "pan", Some(60_000))], step),
            ("w", &[("two", "pan", Some(9_000))], step),
            ("v", &[("two", "pan", Some(40_000))], step),
            ("u", &[("two", "pan", Some(20_000))], step),
            ("t", &[("two", "pan", Some(50_000))], None),
        ],
    );
    Edit {
        whole: true,
        patch: Some(patch(&[(1, "one", 1), (2, "two", 2)])),
        lists: vec![main, chaser],
        fade: Some(FadeSettings {
            delay_us: 0,
            up_us: 3 * S,
            down_us: 4 * S,
            curve: Curve::EaseInOut,
        }),
        ..Edit::default()
    }
}

fn stage(edit: Edit) -> Stage {
    let mut stage = Stage::new().unwrap();
    stage.act(Do::Edit(Box::new(edit)), 0).unwrap();
    stage
}

fn hand(attribute: &str, value: u16, us: Option<i64>) -> Do {
    Do::Edit(Box::new(Edit {
        values: vec![("one".into(), attribute.into(), value)],
        values_us: us,
        ..Edit::default()
    }))
}

/// As it goes from one computer to another.
fn taken(from: &Stage, offset_us: i64) -> Transfer {
    let transfer = Transfer {
        show: from.loaded().edit(),
        live: from.keep(),
        offset_us,
    };
    decode(&encode(&transfer).unwrap()).unwrap()
}

/// One stage with its clock, and the commands it gets on the way.
struct Pair {
    first: Stage,
    second: Stage,
    /// Of the clock of the first.
    now: i64,
    offset: i64,
}

impl Pair {
    fn transfer(&mut self) {
        let transfer = taken(&self.first, self.offset);
        let at = self.now + self.offset;
        self.second.take_over(transfer, at).unwrap();
        self.second.tick(at).unwrap();
        assert_eq!(self.second.frames(), self.first.frames(), "at {}", self.now);
    }

    /// Both get the command, each at its own time.
    fn both(&mut self, what: Do) {
        self.first.act(what.clone(), self.now).unwrap();
        self.second.act(what, self.now + self.offset).unwrap();
    }

    /// Run both and compare every frame. Returns how many frames differ from
    /// the one before.
    fn same_for(&mut self, us: i64) -> usize {
        let mut changes = 0;
        for _ in 0..us / STEP {
            let before: Vec<Frame> = self.first.frames().to_vec();
            self.now += STEP;
            self.first.tick(self.now).unwrap();
            self.second.tick(self.now + self.offset).unwrap();
            assert_eq!(self.second.frames(), self.first.frames(), "at {}", self.now);
            changes += usize::from(self.first.frames() != before);
        }
        changes
    }
}

fn run(stage: &mut Stage, now: &mut i64, us: i64) {
    for _ in 0..us / STEP {
        *now += STEP;
        stage.tick(*now).unwrap();
    }
}

/// Something of its own, all of which must go.
fn busy(offset: i64, start: i64) -> Stage {
    let mut other = show();
    other.patch = Some(patch(&[(7, "seven", 3), (1, "one", 1)]));
    other.lists = vec![
        list(MAIN, &[("q", &[("one", "tilt", Some(40_000))], None)]),
        list(9, &[("r", &[("seven", "dimmer", Some(65_535))], None)]),
    ];
    let mut stage = stage(other);
    let now = start + offset;
    for what in [
        Do::Go,
        Do::List(9, Play::Go),
        hand("zoom", 12_345, None),
        Do::Master(1_000),
        Do::Blackout(Some(true)),
        Do::Freeze(Some(true)),
        Do::Tempo(3_000),
        Do::Pause,
    ] {
        stage.act(what, now).unwrap();
    }
    let plugin = vec![("one".into(), "focus".into(), 500)];
    stage.set(1, "plugin", plugin, Vec::new()).unwrap();
    stage.tick(now).unwrap();
    stage
}

#[test]
fn a_running_stage_takes_over_another_again_and_again() {
    // The clock of the second is ahead, or far behind.
    for offset in [7_654_321_987, -400 * S - 13] {
        let start = 500 * S;
        let mut pair = Pair {
            first: stage(show()),
            second: busy(offset, start),
            now: start,
            offset,
        };
        let first = &mut pair.first;
        let now = &mut pair.now;
        first.act(Do::Go, *now).unwrap();
        first.act(Do::List(2, Play::Go), *now).unwrap();
        run(first, now, 4 * S);
        first.act(Do::Go, *now).unwrap();
        first
            .act(Do::SpeedMaster(2, Rhythm::Tempo(9_000)), *now)
            .unwrap();
        run(first, now, S / 2);
        first.act(hand("tilt", 50_000, Some(3 * S)), *now).unwrap();
        run(first, now, S / 2);

        // In the middle of the fade of cue b and of that of the programmer,
        // with effects and the chaser running.
        pair.transfer();
        assert!(pair.same_for(5 * S) > 150);

        // Only the first gets these, so the second is behind until it is told.
        let first = &mut pair.first;
        let now = &mut pair.now;
        first.act(Do::Go, *now).unwrap();
        first.act(Do::Master(40_000), *now).unwrap();
        let change = Edit {
            lists_gone: vec![2],
            values_gone: vec![("one".into(), "tilt".into())],
            ..Edit::default()
        };
        first.act(Do::Edit(Box::new(change)), *now).unwrap();
        first.act(hand("zoom", 60_000, None), *now).unwrap();
        run(first, now, S);
        first.act(Do::Pause, *now).unwrap();
        run(first, now, S);

        // While the fade is paused.
        pair.transfer();
        assert_eq!(pair.second.current_cue(2), None);
        assert_eq!(pair.second.speed_tempo(2), 9_000);
        assert_eq!(pair.same_for(S), 0);
        pair.both(Do::Pause);
        assert!(pair.same_for(5 * S) > 50);
        pair.both(Do::Back);
        assert!(pair.same_for(2 * S) > 50);

        let look = |stage: &Stage, at| match stage.ask(&Ask::Look, at).unwrap() {
            Answer::Look(look) => look,
            other => panic!("{other:?}"),
        };
        let at = pair.now + pair.offset;
        assert_eq!(look(&pair.second, at), look(&pair.first, pair.now));
    }
}

/// Also what is left of the times: a follow that has not come yet, and one that
/// comes while the chaser is paused.
#[test]
fn a_chaser_goes_on_from_a_pause() {
    let offset = 33 * S + 1;
    let mut pair = Pair {
        first: stage(show()),
        second: Stage::new().unwrap(),
        now: S,
        offset,
    };
    pair.first.act(Do::List(2, Play::Go), pair.now).unwrap();
    run(&mut pair.first, &mut pair.now, S);
    pair.first.act(Do::Pause, pair.now).unwrap();
    run(&mut pair.first, &mut pair.now, 3 * S);
    pair.transfer();
    assert_eq!(pair.same_for(S), 0);
    pair.both(Do::Pause);
    assert!(pair.same_for(8 * S) > 100);
    assert_eq!(pair.second.current_cue(2), Some("t"));
}

/// After another show began, the masters of the one before still hold its light
/// while that fades out.
#[test]
fn the_masters_of_an_old_show_go_with_its_light() {
    let master = |does| Master {
        does,
        ..Master::default()
    };
    let mut old = show();
    old.masters = Some(Masters {
        all: [
            ("half".to_string(), master(Does::Values)),
            ("small".to_string(), master(Does::Effects)),
        ]
        .into(),
        ..Masters::default()
    });
    let offset = 91 * S + 7;
    let mut pair = Pair {
        first: stage(old),
        second: Stage::new().unwrap(),
        now: S,
        offset,
    };
    let now = &mut pair.now;
    for what in [
        Do::Go,
        Do::Go,
        Do::Submaster("half".into(), 20_000),
        Do::Submaster("small".into(), 10_000),
    ] {
        pair.first.act(what, *now).unwrap();
        run(&mut pair.first, now, 4 * S);
    }
    let next = Edit {
        fresh: true,
        ..show()
    };
    pair.first.act(Do::Edit(Box::new(next)), *now).unwrap();
    run(&mut pair.first, now, S);

    pair.transfer();
    assert!(pair.same_for(6 * S) > 100);
}

#[test]
fn one_that_fails_changes_nothing() {
    let mut running = stage(show());
    let mut same = stage(show());
    for stage in [&mut running, &mut same] {
        stage.act(Do::Go, S).unwrap();
        stage.tick(2 * S).unwrap();
    }
    let source = busy(0, S);

    let mut bad_patch = taken(&source, 0);
    bad_patch.show.patch.as_mut().unwrap().types.clear();
    let mut part = taken(&source, 0);
    part.show.whole = false;
    let too_far = taken(&source, i64::MAX);
    for transfer in [bad_patch, part, too_far] {
        let before = running.frames().to_vec();
        assert!(running.take_over(transfer, 2 * S).is_err());
        assert_eq!(running.frames(), before);
    }
    for n in 1..100 {
        running.tick(2 * S + n * STEP).unwrap();
        same.tick(2 * S + n * STEP).unwrap();
        assert_eq!(running.frames(), same.frames());
    }
}

/// A clock difference that is a little off must not stop anything.
#[test]
fn a_last_command_that_seems_to_be_ahead_is_no_problem() {
    let mut first = stage(show());
    first.act(Do::Go, 10 * S).unwrap();
    let mut second = Stage::new().unwrap();
    second.take_over(taken(&first, 5_000), 10 * S).unwrap();
    second.tick(10 * S).unwrap();
    second.act(Do::Go, 10 * S).unwrap();
}

#[test]
fn the_output_stays_and_its_sequence_goes_on() {
    // On this computer only.
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    let SocketAddr::V4(to) = receiver.local_addr().unwrap() else {
        panic!()
    };
    let mut config = Config::new(Ipv4Addr::LOCALHOST, vec![1], [7; 16]);
    config.destination = Destination::Unicast(to);
    let mut running = stage(show());
    running.attach(Output::new(config).unwrap()).unwrap();
    running.act(Do::Go, S).unwrap();
    let mut packet = [0; 1024];
    // Universe, sequence, options and the first dimmer channel.
    let mut receive = || {
        let length = receiver.recv(&mut packet).unwrap();
        assert_eq!(length, 638);
        let universe = u16::from_be_bytes([packet[113], packet[114]]);
        (universe, packet[111], packet[112], packet[126 + 52])
    };
    running.tick(9 * S).unwrap();
    let before = [receive(), receive()];

    let mut source = stage(show());
    source.act(Do::Go, S).unwrap();
    source.tick(9 * S).unwrap();
    running.take_over(taken(&source, 0), 9 * S).unwrap();
    running.tick(9 * S).unwrap();
    for (universe, sequence, options, dimmer) in before {
        let after = receive();
        assert_eq!(after, (universe, sequence + 1, options, dimmer));
    }
}
