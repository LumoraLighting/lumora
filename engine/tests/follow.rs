//! A stage that runs takes over the state of another one, with a clock of its
//! own, and then sends the same frames. And an engine offers that state to
//! backups. Nothing is sent to a network.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use lumora_engine::client::Backup;

use lumora_engine::cues::CueList;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::masters::{Does, Master, Masters};
use lumora_engine::offer::{self, Offering, MAX_BACKUPS};
use lumora_engine::output::{Config, Destination, Output};
use lumora_engine::profile::{Frame, Profile};
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::route::{Route, Routes};
use lumora_engine::stage::{Stage, Transfer};
use lumora_engine::wire::{
    decode, encode, Answer, Ask, Check, Do, Edit, ListEdit, Offer, Offered, Patched, Play,
    Readiness, Rhythm, MAIN,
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

const KEY: &str = "0123456789abcdef0123456789abcdef";
/// What the clock of the offering engine reads.
const CLOCK_US: i64 = 4_000 * S;

/// On this computer only.
fn offering() -> Offering {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let offer = Offer {
        address,
        key: KEY.into(),
    };
    let listener = offer::listen(address).unwrap();
    let start = Instant::now();
    let clock = move || CLOCK_US + start.elapsed().as_micros() as i64;
    Offering::start(&offer, Some(listener), clock).unwrap()
}

/// The next line that is not the clock.
fn hear(backup: &mut Backup) -> Offered {
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(5), "nothing came");
        match backup.next(Duration::from_secs(2)).unwrap() {
            Some(Offered::Clock(_)) | None => {}
            Some(line) => return line,
        }
    }
}

/// Whether the other side closes without saying more than `most` lines.
fn closes(mut stream: &TcpStream, most: usize) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut said: Vec<u8> = Vec::new();
    let mut buffer = [0; 256];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => said.extend(&buffer[..n]),
            // Closed with something of ours unread.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(e) => panic!("{e}"),
        }
        assert!(said.len() < 1000);
    }
    said.iter().filter(|&&b| b == b'\n').count() <= most
}

#[test]
fn only_one_with_the_key_is_told_anything() {
    let main = offering();
    let stage = stage(show());
    main.publish(Some(stage.loaded()), stage.keep());
    let at = main.address();
    for wrong in ["", "0123456789abcdef0123456789abcde0"] {
        let why = Backup::connect(at, wrong).err().unwrap();
        assert!(why.contains("did not accept the key"), "{why}");
    }

    let connect = || TcpStream::connect(at).unwrap();
    // A wrong proof gets the number to prove it with, and no more.
    let mut stream = connect();
    let nonce = "0".repeat(32);
    writeln!(stream, "{{\"lumora\":38,\"nonce\":\"{nonce}\"}}").unwrap();
    writeln!(stream, "{{\"proof\":\"{KEY}\"}}").unwrap();
    assert!(closes(&stream, 1));
    // Something else, and a line without end.
    let mut stream = connect();
    writeln!(stream, "{{\"Ask\":\"Look\"}}").unwrap();
    assert!(closes(&stream, 0));
    let mut stream = connect();
    stream.write_all(&[b'x'; 300]).unwrap();
    assert!(closes(&stream, 0));
    assert_eq!(main.backups(), 0);

    // The key may be written in capitals.
    let mut backup = Backup::connect(at, &KEY.to_uppercase()).unwrap();
    assert!(matches!(hear(&mut backup), Offered::State { .. }));
}

#[test]
fn who_says_nothing_is_not_waited_for() {
    let main = offering();
    let connect = || TcpStream::connect(main.address()).unwrap();
    let start = Instant::now();
    let silent = [connect(), connect()];
    // No more from one address until those are done with.
    assert!(closes(&connect(), 0));
    assert!(start.elapsed() < Duration::from_millis(1500));
    for stream in &silent {
        assert!(closes(stream, 0));
    }
    assert!(start.elapsed() < Duration::from_secs(4));
    Backup::connect(main.address(), KEY).unwrap();
}

/// From another address of this computer, which Linux has many of.
#[cfg(target_os = "linux")]
fn connect_from(last: u8, to: SocketAddr) -> TcpStream {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    let from = SocketAddr::from((Ipv4Addr::new(127, 0, 0, last), 0));
    socket.bind(&from.into()).unwrap();
    socket.connect(&to.into()).unwrap();
    socket.into()
}

#[cfg(target_os = "linux")]
#[test]
fn silent_ones_from_many_addresses_do_not_keep_a_backup_out() {
    let main = offering();
    let stage = stage(show());
    main.publish(Some(stage.loaded()), stage.keep());
    let start = Instant::now();
    let silent: Vec<TcpStream> = [2, 2, 3, 3, 4, 4, 5, 5]
        .map(|from| connect_from(from, main.address()))
        .into();
    let mut backup = Backup::connect(main.address(), KEY).unwrap();
    assert!(matches!(hear(&mut backup), Offered::State { .. }));
    // The oldest made room, and not because its time was up.
    assert!(closes(&silent[0], 0));
    assert!(start.elapsed() < Duration::from_millis(1500));
    silent[1].set_nonblocking(true).unwrap();
    let still = (&silent[1]).read(&mut [0]).unwrap_err();
    assert_eq!(still.kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn the_show_file_does_not_come_before_the_state() {
    let main = offering();
    main.file("\"early\"");
    let mut backup = Backup::connect(main.address(), KEY).unwrap();
    for _ in 0..2 {
        let line = backup.next(Duration::from_secs(2)).unwrap();
        assert!(matches!(line, Some(Offered::Clock(_))), "{line:?}");
    }
    let stage = stage(show());
    main.publish(Some(stage.loaded()), stage.keep());
    assert!(matches!(hear(&mut backup), Offered::State { .. }));
    assert!(matches!(hear(&mut backup), Offered::File(text) if text == "early"));
}

#[test]
fn not_on_every_address() {
    for wrong in ["0.0.0.0:0", "[::]:0", "224.0.0.1:0", "255.255.255.255:0"] {
        assert!(offer::listen(wrong.parse().unwrap()).is_err(), "{wrong}");
    }
}

#[test]
fn a_backup_gets_the_state_at_once_and_each_change() {
    let main = offering();
    let mut first = stage(show());
    first.act(Do::Go, S).unwrap();
    first.tick(2 * S).unwrap();
    main.publish(Some(first.loaded()), first.keep());
    main.file("\"the show file\"");
    main.playing("\"what plays\"");
    let mut backup = Backup::connect(main.address(), KEY).unwrap();

    let line = backup.next(Duration::from_secs(5)).unwrap();
    assert!(matches!(line, Some(Offered::Clock(at)) if at >= CLOCK_US));
    let Offered::State { show, live } = hear(&mut backup) else {
        panic!("no state first")
    };
    let Offered::File(file) = hear(&mut backup) else {
        panic!("no show file")
    };
    assert_eq!(file, "the show file");
    assert!(matches!(hear(&mut backup), Offered::Playing(text) if text == "what plays"));
    let mut second = Stage::new().unwrap();
    let transfer = Transfer {
        show: *show,
        live: *live,
        offset_us: 0,
    };
    second.take_over(transfer, 2 * S).unwrap();
    second.tick(2 * S).unwrap();
    assert_eq!(second.frames(), first.frames());

    // A change without one of the show.
    first.act(Do::Master(1_000), 2 * S).unwrap();
    first.tick(3 * S).unwrap();
    main.publish(None, first.keep());
    let Offered::Live(live) = hear(&mut backup) else {
        panic!("no change")
    };
    let transfer = Transfer {
        show: first.loaded().edit(),
        live: *live,
        offset_us: 0,
    };
    second.take_over(transfer, 3 * S).unwrap();
    second.tick(3 * S).unwrap();
    assert_eq!(second.frames(), first.frames());

    // The clock goes on by itself, at least once a second.
    let mut last = Instant::now();
    for _ in 0..3 {
        let line = backup.next(Duration::from_secs(2)).unwrap();
        assert!(matches!(line, Some(Offered::Clock(_))), "{line:?}");
        assert!(last.elapsed() < Duration::from_secs(1));
        last = Instant::now();
    }
}

#[test]
fn a_backup_that_does_not_read_does_not_stop_the_output() {
    let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let SocketAddr::V4(to) = receiver.local_addr().unwrap() else {
        panic!()
    };
    let mut config = Config::new(Ipv4Addr::LOCALHOST, vec![1], [8; 16]);
    config.destination = Destination::Unicast(to);
    let mut running = stage(show());
    running.attach(Output::new(config).unwrap()).unwrap();

    let main = offering();
    main.publish(Some(running.loaded()), running.keep());
    let mut reads = Backup::connect(main.address(), KEY).unwrap();
    let _does_not = Backup::connect(main.address(), KEY).unwrap();
    let start = Instant::now();
    while main.backups() < 2 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    let reader = std::thread::spawn(move || loop {
        if let Offered::File(text) = hear(&mut reads) {
            if text == "last" {
                return;
            }
        }
    });

    // Much more than the system holds for one that does not read.
    let large = format!("\"{}\"", "x".repeat(1 << 20));
    let mut packet = [0; 1024];
    let mut now = S;
    let mut slowest = Duration::ZERO;
    let start = Instant::now();
    while main.backups() > 1 {
        assert!(start.elapsed() < Duration::from_secs(20), "still there");
        let frame = Instant::now();
        now += STEP;
        running.tick(now).unwrap();
        main.publish(Some(running.loaded()), running.keep());
        main.file(&large);
        slowest = slowest.max(frame.elapsed());
        for _ in 0..2 {
            receiver.recv(&mut packet).expect("the light stopped");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(slowest < Duration::from_millis(500), "{slowest:?}");
    // The one that reads is still there, and gets the newest.
    main.file("\"last\"");
    reader.join().unwrap();
}

#[test]
fn a_backup_never_goes_back_and_gets_the_newest() {
    let main = offering();
    let mut source = stage(show());
    main.publish(Some(source.loaded()), source.keep());
    let mut backup = Backup::connect(main.address(), KEY).unwrap();
    let Offered::State { show, .. } = hear(&mut backup) else {
        panic!("no state first")
    };
    for n in 1..=200 {
        source
            .act(Do::Tempo(3_000 + n), i64::from(n) * 1_000)
            .unwrap();
        let loaded = (n % 7 == 0).then(|| source.loaded());
        main.publish(loaded, source.keep());
    }
    let mut taken = Stage::new().unwrap();
    let mut tempo = 0;
    while tempo < 3_200 {
        let (show, live) = match hear(&mut backup) {
            Offered::State { show, live } => (*show, live),
            Offered::Live(live) => ((*show).clone(), live),
            other => panic!("{other:?}"),
        };
        let transfer = Transfer {
            show,
            live: *live,
            offset_us: 0,
        };
        taken.take_over(transfer, S).unwrap();
        assert!(taken.speed_tempo(1) >= tempo);
        tempo = taken.speed_tempo(1);
    }
}

#[test]
fn a_new_backup_puts_out_the_oldest() {
    let main = offering();
    let stage = stage(show());
    main.publish(Some(stage.loaded()), stage.keep());
    let mut all: Vec<Backup> = Vec::new();
    for _ in 0..=MAX_BACKUPS {
        let mut backup = Backup::connect(main.address(), KEY).unwrap();
        hear(&mut backup);
        all.push(backup);
    }
    let start = Instant::now();
    while all[0].next(Duration::from_millis(100)).is_ok() {
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert!(all[1].next(Duration::from_secs(2)).is_ok());
    assert_eq!(main.backups(), MAX_BACKUPS);
}

#[test]
fn only_one_backup_that_sends_is_let_in() {
    let main = offering();
    let stage = stage(show());
    main.publish(Some(stage.loaded()), stage.keep());
    let try_as = |sends| Backup::try_connect(main.address(), KEY, sends);
    let (one, two) = ("1".repeat(32), "2".repeat(32));
    let mut first = try_as(Some(&one)).unwrap();
    hear(&mut first);
    let why = try_as(Some(&two)).err().unwrap();
    assert!(why.why.contains("another backup that sends"), "{why:?}");
    // The same one again takes the place of its old connection.
    let mut again = try_as(Some(&one)).unwrap();
    hear(&mut again);
    let start = Instant::now();
    while first.next(Duration::from_millis(100)).is_ok() {
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    // Those that do not send cannot push it out, so the place stays taken.
    let _others: Vec<Backup> = (0..MAX_BACKUPS)
        .map(|_| {
            let mut backup = try_as(None).unwrap();
            hear(&mut backup);
            backup
        })
        .collect();
    assert!(again.next(Duration::from_secs(2)).is_ok());
    assert!(try_as(Some(&two)).is_err());
    assert_eq!(main.backups(), MAX_BACKUPS);
}

/// How many units differ.
fn differ(main: &[Option<Vec<u8>>], own: &[Option<Vec<u8>>]) -> usize {
    let check = Check {
        at_us: 0,
        units: main.to_vec(),
    };
    check.compare(own).1
}

/// What a backup compares is of the moment that the main computer names, on the
/// same difference of the clocks. So neither a difference that is not exact nor
/// frames at other times make them differ.
#[test]
fn the_levels_of_a_moment_are_the_same_in_fades_effects_and_chasers() {
    // Not what the clocks really are apart, and frames at other times.
    let offset = 17 * S + 345_678;
    let mut first = stage(show());
    let mut now = S;
    first.act(Do::Go, now).unwrap();
    first.act(Do::List(2, Play::Go), now).unwrap();
    run(&mut first, &mut now, 4 * S);
    first.act(Do::Go, now).unwrap();
    run(&mut first, &mut now, S / 2);
    let mut second = Stage::new().unwrap();
    second
        .take_over(taken(&first, offset), now + offset)
        .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut later = now + offset + 11_000;
    for _ in 0..6 * S / STEP {
        now += STEP;
        first.tick(now).unwrap();
        let main = first.levels(false, now).unwrap();
        // The backup is asked some time after the moment.
        while later < now + offset {
            later += 31_000;
            second.tick(later).unwrap();
        }
        let own = second.levels_at(now + offset).unwrap();
        assert_eq!(main, own, "at {now}");
        seen.insert(main);
    }
    assert!(seen.len() > 100);
    // Without a frame of that moment there is nothing to say.
    assert_eq!(first.levels(false, now + 1), None);
}

#[test]
fn a_backup_that_differs_has_other_levels() {
    let mut first = stage(show());
    first.act(Do::Go, S).unwrap();
    let mut second = Stage::new().unwrap();
    second.take_over(taken(&first, 0), S).unwrap();
    first.act(Do::Master(30_000), 9 * S).unwrap();
    first.tick(9 * S).unwrap();
    let main = first.levels(false, 9 * S).unwrap();
    assert!(differ(&main, &second.levels_at(9 * S).unwrap()) > 0);
    second.take_over(taken(&first, 0), 9 * S).unwrap();
    assert_eq!(differ(&main, &second.levels_at(9 * S).unwrap()), 0);
}

#[test]
fn what_a_backup_cannot_have_is_left_out_of_the_levels() {
    let mut first = stage(show());
    let held = vec![("one".into(), "focus".into(), 500)];
    first.set(1, "plugin", held, Vec::new()).unwrap();
    first.tick(S).unwrap();
    let sums = first.levels(true, S).unwrap();
    assert!(sums[0].is_none() && sums[1].is_some(), "{sums:?}");
    first.leave(1).unwrap();

    // Unit two is in universe 2.
    let mut routes = Routes::default();
    let node = "127.0.0.1:6454".parse().unwrap();
    routes.own.insert(2, vec![Route::artnet(node)]);
    let change = Edit {
        routes: Some(routes),
        ..Edit::default()
    };
    first.act(Do::Edit(Box::new(change)), S).unwrap();
    first.tick(2 * S).unwrap();
    let sums = first.levels(true, 2 * S).unwrap();
    assert!(sums[0].is_some() && sums[1].is_none(), "{sums:?}");
    let all = first.levels(false, 2 * S).unwrap();
    assert!(all.iter().all(Option::is_some), "{all:?}");
}

/// What a backup says of itself is shown and nothing else, whatever it sends.
#[test]
fn what_a_backup_says_of_itself_is_bounded() {
    let main = offering();
    let stage = stage(show());
    main.publish(Some(stage.loaded()), stage.keep());
    assert_eq!(main.readiness(), None);
    let who = "1".repeat(32);
    let mut backup = Backup::try_connect(main.address(), KEY, Some(&who)).unwrap();
    hear(&mut backup);
    assert_eq!(main.readiness(), Some(Readiness::Waiting));
    let says = backup.says();
    for ready in [Readiness::Differs, Readiness::Ready] {
        says.set(ready, Some(Instant::now()));
        let start = Instant::now();
        while main.readiness() != Some(ready) {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    // It goes on saying that it is there, but no new comparison is made.
    let start = Instant::now();
    while main.readiness() != Some(Readiness::Old) {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(main.backups(), 1);
    for code in 0..=u8::MAX {
        let known = Readiness::from_code(code);
        assert!(known.is_none_or(|r| r.code() == code && code != b'\n'));
    }
}

/// The check comes after the state that it is of, and not after a newer one.
#[test]
fn a_check_follows_its_state() {
    let main = offering();
    let mut source = stage(show());
    source.tick(S).unwrap();
    main.publish(Some(source.loaded()), source.keep());
    let check = Check {
        at_us: S,
        units: source.levels(false, S).unwrap(),
    };
    main.check(check.clone());
    let mut backup = Backup::connect(main.address(), KEY).unwrap();
    assert!(matches!(hear(&mut backup), Offered::State { .. }));
    assert!(matches!(hear(&mut backup), Offered::Check(c) if c == check));
    source.act(Do::Master(1_000), 2 * S).unwrap();
    main.publish(None, source.keep());
    assert!(matches!(hear(&mut backup), Offered::Live(_)));
    // Not the old one again, only the clock.
    for _ in 0..3 {
        let line = backup.next(Duration::from_secs(2)).unwrap();
        assert!(matches!(line, Some(Offered::Clock(_))), "{line:?}");
    }
}

/// Also a small error of one channel, and errors that make up for each other.
#[test]
fn channels_that_are_off_are_not_taken_for_rounding() {
    let check = Check {
        at_us: 0,
        units: vec![Some(vec![100, 100, 0]), None],
    };
    let own = |levels: [u8; 3]| [Some(levels.to_vec()), Some(vec![9])];
    for rounding in [[100, 100, 0], [101, 99, 1]] {
        assert_eq!(check.compare(&own(rounding)), (1, 0), "{rounding:?}");
    }
    // The last is a pan that is some degrees off.
    for wrong in [[102, 100, 0], [116, 84, 0], [100, 100, 16]] {
        assert_eq!(check.compare(&own(wrong)), (1, 1), "{wrong:?}");
    }
    assert_eq!(check.compare(&own([0; 3])[..1]), (2, 2));

    // And of what a stage sends: pan moves by 4 steps of 256.
    let mut first = stage(show());
    first.act(hand("pan", 20_000, None), S).unwrap();
    let mut second = Stage::new().unwrap();
    second.take_over(taken(&first, 0), S).unwrap();
    second.act(hand("pan", 21_024, None), S).unwrap();
    let main = first.levels_at(S).unwrap();
    assert_eq!(differ(&main, &second.levels_at(S).unwrap()), 1);
}

/// A desk that connects again sends everything. A preview that it has returned
/// since is set then, and is not given back to the cue that had the attribute.
#[test]
fn a_returned_preview_sent_whole_is_not_given_back_to_the_cue() {
    let mut stage = stage(show());
    stage.act(Do::Go, S).unwrap();
    let key = || ("one".to_string(), "pan".to_string());
    let values = vec![("one".into(), "pan".into(), 1_000)];
    let preview = Edit {
        values: values.clone(),
        previews: vec![("one".into(), "pan".into(), None, true)],
        ..Edit::default()
    };
    stage.act(Do::Edit(Box::new(preview)), 10 * S).unwrap();
    let returned = Edit {
        values,
        values_new: vec![key()],
        ..show()
    };
    stage.act(Do::Edit(Box::new(returned)), 11 * S).unwrap();
    let Answer::Why(found) = stage.ask(&Ask::Why("one".into()), 30 * S).unwrap() else {
        panic!("no unit");
    };
    let pan = found.iter().find(|w| w.attribute == "pan").unwrap();
    assert_eq!(pan.plain, 1_000);
}
