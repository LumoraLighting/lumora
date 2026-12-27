//! MIDI timecode in, with made-up inputs and made-up times: no device and no
//! `midir` is used.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lumora_desk::controls::Waiting;
use lumora_desk::midi::{
    Backend, Came, Event, Events, Hub, Message, Port, View, What, MAX_TIMES_EACH,
};
use lumora_desk::mtc::{Decoder, Heard};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::timecode::{Rate, Timecode};
use lumora_desk::tracks::State;

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

/// The rates of MTC, with the bits that say them.
const RATES: [(Rate, u8); 4] = [
    (Rate::Fps24, 0),
    (Rate::Fps25, 1),
    (Rate::Fps29_97Drop, 2),
    (Rate::Fps30, 3),
];

fn bits(rate: Rate) -> u8 {
    RATES.iter().find(|r| r.0 == rate).unwrap().1
}

fn tc(rate: Rate, text: &str) -> Timecode {
    let mut text = text.to_string();
    if rate.drops() {
        text.replace_range(8..9, ";");
    }
    Timecode::parse(rate, &text).unwrap()
}

/// The data bytes of the eight pieces of `t`.
fn pieces(t: Timecode) -> [u8; 8] {
    let [h, m, s, f] = t.parts();
    let h = h | bits(t.rate()) << 5;
    let nibbles = [f, f >> 4, s, s >> 4, m, m >> 4, h, h >> 4];
    std::array::from_fn(|n| (n as u8) << 4 | (nibbles[n] & 0x0f))
}

/// The quarter frames of `groups` groups from `start`, two frames apart.
fn quarters(start: Timecode, groups: i64, backwards: bool) -> Vec<[u8; 2]> {
    let mut all = Vec::new();
    for g in 0..groups {
        let mut eight = pieces(start.offset(if backwards { -2 * g } else { 2 * g }));
        if backwards {
            eight.reverse();
        }
        all.extend(eight.map(|data| [0xf1, data]));
    }
    all
}

fn full(t: Timecode) -> [u8; 10] {
    let [h, m, s, f] = t.parts();
    let h = h | bits(t.rate()) << 5;
    [0xf0, 0x7f, 0x7f, 1, 1, h, m, s, f, 0xf7]
}

/// The time of one quarter frame.
fn quarter(rate: Rate) -> Duration {
    let (num, den) = rate.per_second();
    Duration::from_nanos(u64::from(den) * 1_000_000_000 / (4 * u64::from(num)))
}

fn say(runner: &mut Runner, line: &str) -> String {
    match runner.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn desk(lines: &[&str]) -> Runner {
    let mut runner = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in lines {
        say(&mut runner, line);
    }
    runner
}

/// A desk whose track 1 takes MTC from `A`, with a made-up clock.
struct Timed {
    runner: Runner,
    decoder: Decoder,
    start: Instant,
    now: Instant,
    heard: Vec<Heard>,
}

impl Timed {
    fn new() -> Timed {
        let start = Instant::now();
        Timed {
            runner: desk(&["timecode 1 source mtc A"]),
            decoder: Decoder::default(),
            start,
            now: start,
            heard: Vec::new(),
        }
    }

    fn hear(&mut self, bytes: &[u8]) {
        if let Some((heard, at)) = self.decoder.hear(bytes, self.now) {
            self.heard.push(heard);
            self.runner.mtc_in("A", heard, at);
        }
    }

    fn send(&mut self, rate: Rate, messages: &[[u8; 2]]) {
        for message in messages {
            self.now += quarter(rate);
            self.hear(message);
        }
    }

    /// Track 1, as long after the first message as has passed. The desk counts
    /// from a second before the first position.
    fn track(&mut self) -> (State, Option<Timecode>) {
        let first = quarters_to_first(&self.heard);
        let now_us = (self.now - self.start - first).as_micros() as i64 + 1_000_000;
        let status = self.runner.timecode_tracks(now_us)[0];
        (status.state, status.position)
    }
}

/// How long after the start the first position was.
fn quarters_to_first(heard: &[Heard]) -> Duration {
    let first = heard.first().expect("nothing heard");
    let quarter = quarter(first.position.rate());
    match first.locate {
        true => Duration::ZERO,
        // Eight pieces, and the quarter that is added forwards.
        false => quarter * 9,
    }
}

/// Within a frame of `expected`.
fn near(position: Option<Timecode>, expected: Timecode) {
    let position = position.expect("no position");
    let off = position.frames_since(expected).unwrap();
    let day = expected.rate().day();
    assert!(off <= 1 || off >= day - 1, "{position}, not {expected}");
}

#[test]
fn each_rate_is_read_forwards() {
    for (rate, _) in RATES {
        // Over a minute, where drop frame leaves numbers out.
        let start = tc(Rate::Fps30, "01:00:59:00").frame();
        let start = Timecode::from_frame(rate, i64::from(start) + 10);
        let mut desk = Timed::new();
        desk.send(rate, &quarters(start, 20, false));
        let expected: Vec<Timecode> = (1..=20).map(|g| start.offset(2 * g)).collect();
        let heard: Vec<Timecode> = desk.heard.iter().map(|h| h.position).collect();
        assert_eq!(heard, expected, "{}", rate.name());
        let (state, position) = desk.track();
        assert_eq!(state, State::Locked, "{}", rate.name());
        near(position, start.offset(40));
    }
}

#[test]
fn each_rate_is_read_backwards() {
    for (rate, _) in RATES {
        let start = tc(rate, "02:01:00:10");
        let mut desk = Timed::new();
        desk.send(rate, &quarters(start, 20, true));
        let expected: Vec<Timecode> = (0..20).map(|g| start.offset(-2 * g)).collect();
        let heard: Vec<Timecode> = desk.heard.iter().map(|h| h.position).collect();
        assert_eq!(heard, expected, "{}", rate.name());
        let (state, position) = desk.track();
        assert_eq!(state, State::Locked);
        near(position, start.offset(-38));
    }
}

#[test]
fn a_turn_takes_a_whole_group() {
    let mut decoder = Decoder::default();
    let mut now = Instant::now();
    let start = tc(Rate::Fps25, "00:00:10:00");
    let mut messages = quarters(start, 2, false);
    messages.truncate(11);
    messages.extend(quarters(start, 3, true));
    let heard: Vec<Timecode> = messages
        .iter()
        .filter_map(|m| {
            now += quarter(Rate::Fps25);
            decoder.hear(m, now).map(|h| h.0.position)
        })
        .collect();
    assert_eq!(heard[0], start.offset(2));
    assert_eq!(heard[1..], [start, start.offset(-2), start.offset(-4)]);
}

#[test]
fn a_full_frame_is_a_jump() {
    for (rate, _) in RATES {
        let mut desk = Timed::new();
        let start = tc(rate, "00:10:00:00");
        desk.send(rate, &quarters(start, 10, false));
        assert_eq!(desk.track().0, State::Locked);
        // At once, while it runs.
        let to = tc(rate, "05:00:00:00");
        desk.hear(&full(to));
        assert_eq!(desk.track(), (State::Stopped, Some(to)));
        // And it goes on from there.
        desk.send(rate, &quarters(to, 10, false));
        let (state, position) = desk.track();
        assert_eq!(state, State::Locked);
        near(position, to.offset(20));
        // Back, with nothing after it: it is held there.
        let back = tc(rate, "00:00:03:00");
        desk.hear(&full(back));
        desk.now += Duration::from_secs(2);
        assert_eq!(desk.track(), (State::Lost, Some(back)));
    }
}

#[test]
fn a_full_frame_from_nothing_places_the_track() {
    let mut desk = Timed::new();
    let to = tc(Rate::Fps30, "00:01:00:00");
    desk.hear(&full(to));
    assert_eq!(desk.track(), (State::Stopped, Some(to)));
    // A frame further, as when one steps through.
    desk.now += Duration::from_millis(50);
    desk.hear(&full(to.offset(1)));
    desk.now += Duration::from_millis(200);
    assert_eq!(desk.track(), (State::Stopped, Some(to.offset(1))));
    assert!(say(&mut desk.runner, "timecode").contains("at 00:01:00:01"));
}

#[test]
fn broken_and_other_sysex_is_dropped() {
    let mut decoder = Decoder::default();
    let now = Instant::now();
    let good = full(tc(Rate::Fps25, "01:02:03:04"));
    let mut long = good.to_vec();
    long.insert(9, 0);
    let mut huge = vec![0xf0; 1];
    huge.resize(100_000, 0x11);
    huge.push(0xf7);
    let with = |at: usize, value: u8| {
        let mut bytes = good;
        bytes[at] = value;
        bytes.to_vec()
    };
    let wrong = [
        Vec::new(),
        vec![0xf0],
        vec![0xf0, 0xf7],
        good[..9].to_vec(),
        long,
        huge,
        // MIDI Show Control (not timecode), and an identity request.
        vec![0xf0, 0x7f, 0x7f, 2, 1, 1, 0xf7],
        vec![0xf0, 0x7e, 0x7f, 6, 1, 0xf7],
        // User bits, not realtime, another maker.
        with(4, 2),
        with(1, 0x7e),
        with(1, 0x41),
        with(9, 0),
        // No such time.
        with(5, 0x3f),
        with(6, 60),
        with(7, 60),
        with(8, 25),
        with(8, 0x80),
        vec![0xf1],
        vec![0xf1, 0x80],
        vec![0xf1, 0, 0],
    ];
    for bytes in wrong {
        assert_eq!(decoder.hear(&bytes, now), None, "{:x?}", bytes.get(..10));
    }
    assert!(decoder.hear(&good, now).is_some());
}

#[test]
fn quarter_frames_that_are_not_eight_in_a_row_give_nothing() {
    let start = tc(Rate::Fps25, "01:02:03:04");
    let all = quarters(start, 1, false);
    let count = |messages: &[[u8; 2]], apart: Duration| {
        let mut decoder = Decoder::default();
        let mut now = Instant::now();
        let heard = messages.iter().filter(|&m| {
            now += apart;
            decoder.hear(m, now).is_some()
        });
        heard.count()
    };
    let apart = quarter(Rate::Fps25);
    assert_eq!(count(&all, apart), 1);
    for lost in 0..8 {
        let mut some = all.clone();
        some.remove(lost);
        assert_eq!(count(&some, apart), 0, "{lost}");
    }
    assert_eq!(count(&all, Duration::from_millis(200)), 0);
    assert_eq!(count(&[all[0]; 100], apart), 0);
}

/// The made-up system: the callbacks of the open inputs, by name.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Vec<Open>>>);

/// The name of an open input, and its callback.
type Open = (String, Arc<Mutex<Came>>);

const PORTS: [&str; 2] = ["A", "B"];

impl Backend for Fake {
    type Connection = ();

    fn list(&mut self) -> Result<Vec<Port>, String> {
        let port = |name: &str| Port {
            id: name.into(),
            name: name.into(),
        };
        Ok(PORTS.map(port).to_vec())
    }

    fn open(&mut self, at: usize, came: Came) -> Result<(), String> {
        let came = Arc::new(Mutex::new(came));
        self.0.lock().unwrap().push((PORTS[at].into(), came));
        Ok(())
    }
}

impl Fake {
    fn send(&self, name: &str, bytes: &[u8]) {
        let open = self.0.lock().unwrap();
        let came = &open.iter().find(|o| o.0 == name).expect("not open").1;
        (came.lock().unwrap())(bytes);
    }
}

fn inputs(wanted: BTreeSet<String>) -> (Fake, Hub<Fake>, Events) {
    let fake = Fake::default();
    let (mut hub, events) = Hub::new(fake.clone());
    hub.set_wanted(wanted);
    hub.scan();
    (fake, hub, events)
}

fn all(events: &Events) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv()).collect()
}

#[test]
fn the_tracks_say_which_inputs_are_opened() {
    let mut runner = desk(&[]);
    assert!(runner.midi_wanted().is_empty());
    say(&mut runner, "timecode 1 source mtc A");
    say(&mut runner, "timecode 2 source mtc A");
    say(&mut runner, "timecode 3 source mtc Gone");
    say(&mut runner, "timecode 4 source ltc B");
    let wanted = runner.midi_wanted();
    assert_eq!(wanted, BTreeSet::from(["A".into(), "Gone".into()]));
    assert!(runner.midi_chosen().is_empty());

    let (fake, hub, _events) = inputs(wanted);
    let open: Vec<String> = fake.0.lock().unwrap().iter().map(|o| o.0.clone()).collect();
    assert_eq!(open, ["A"]);
    let view = View {
        inputs: hub.inputs(),
        problem: None,
    };
    assert_eq!(runner.set_midi(view), ["MIDI input Gone is missing"]);
    let text = say(&mut runner, "midi");
    assert!(text.contains("A: not used, timecode"), "{text}");
    assert!(text.contains("Gone: not used, timecode"), "{text}");

    for n in 1..=3 {
        say(&mut runner, &format!("timecode {n} source off"));
    }
    assert!(runner.midi_wanted().is_empty());
}

#[test]
fn two_inputs_send_at_once() {
    let mut runner = desk(&["timecode 1 source mtc A", "timecode 2 source mtc B"]);
    let (fake, _hub, events) = inputs(runner.midi_wanted());
    let first = tc(Rate::Fps25, "01:00:00:00");
    let second = tc(Rate::Fps30, "10:00:00:00");
    let a = quarters(first, 20, false);
    let b = quarters(second, 20, true);
    let start = Instant::now();
    let mut waiting = Waiting::default();
    for n in 0..a.len() {
        for (name, message, rate) in [("A", a[n], Rate::Fps25), ("B", b[n], Rate::Fps30)] {
            fake.send(name, &message);
            for mut event in all(&events) {
                // The made-up time in place of when the test sent it.
                event.at = start + quarter(rate) * (n as u32 + 1);
                waiting.push(&event);
            }
        }
        for event in waiting.take_times() {
            let What::Timecode(heard) = event.what else {
                panic!("{event:?}");
            };
            runner.mtc_in(&event.input, heard, event.at);
        }
    }
    // The desk counts from a second before the first position.
    let end = (quarter(Rate::Fps25) * 160 - quarter(Rate::Fps25) * 8).as_micros();
    let status = runner.timecode_tracks(end as i64 + 1_000_000);
    assert_eq!(status[0].state, State::Locked);
    near(status[0].position, first.offset(40));
    assert_eq!(status[1].state, State::Locked);
    // The last of B was at 160 quarters at 30, and it goes on backwards from
    // there to when A was last heard.
    let ago = quarter(Rate::Fps25) * 161 - quarter(Rate::Fps30) * 160;
    let gone = (ago.as_secs_f64() * 30.0).round() as i64;
    near(status[1].position, second.offset(-38 - gone));
}

#[test]
fn a_flood_takes_no_place_from_controls() {
    let names = BTreeSet::from(["A".into(), "B".into()]);
    let (fake, _hub, events) = inputs(names);
    let t = tc(Rate::Fps25, "00:00:01:00");
    for _ in 0..10_000 {
        fake.send("A", &full(t));
        for message in quarters(t, 1, false) {
            fake.send("A", &message);
        }
        fake.send("A", &[0xf0, 0x43, 1, 2, 3, 0xf7]);
    }
    fake.send("B", &full(t));
    fake.send("A", &[0x90, 36, 100]);
    fake.send("A", &[0xb0, 7, 3]);
    fake.send("A", &[0x80, 36, 0]);
    assert_eq!(events.dropped(), 20_000 - MAX_TIMES_EACH as u64);
    let came = all(&events);
    let times = |name: &str| {
        let of = came.iter().filter(|e| &*e.input == name);
        of.filter(|e| matches!(e.what, What::Timecode(_))).count()
    };
    assert_eq!((times("A"), times("B")), (MAX_TIMES_EACH, 1));
    assert_eq!(came.len(), MAX_TIMES_EACH + 4);
    // The places are free again.
    fake.send("A", &full(t));
    assert_eq!(all(&events).len(), 1);

    // What waits to be done is bounded for each input too.
    let mut waiting = Waiting::default();
    let mut one = came[0].clone();
    for _ in 0..1000 {
        waiting.push(&one);
    }
    one.input = "B".into();
    waiting.push(&one);
    let times: VecDeque<Event> = waiting.take_times();
    assert_eq!(times.len(), MAX_TIMES_EACH + 1);
}

#[test]
fn controls_and_clock_go_on_on_the_same_input() {
    let mut runner = desk(&[
        "midi A on",
        "midi clock A",
        "map cc:1:7 master",
        "timecode 1 source mtc A",
    ]);
    let (fake, _hub, events) = inputs(runner.midi_wanted());
    let mut waiting = Waiting::default();
    waiting.follow_clock(runner.midi_clock(), false);
    let start = Instant::now() - Duration::from_secs(2);
    let t = tc(Rate::Fps25, "00:00:01:00");
    let messages = quarters(t, 12, false);
    fake.send("A", &[0xfa]);
    let mut clocks = 0;
    let mut came = Vec::new();
    for (n, message) in messages.iter().enumerate() {
        fake.send("A", message);
        if n % 2 == 0 {
            fake.send("A", &[0xf8]);
        }
        fake.send("A", &[0xb0, 7, n as u8]);
        for mut event in all(&events) {
            if event.what == What::Sent(Message::Clock) {
                // 120 BPM.
                event.at = start + Duration::from_micros(500_000 / 24) * clocks;
                clocks += 1;
            }
            came.push(event.what);
            waiting.push(&event);
        }
    }
    assert_eq!(came.len(), 1 + 48 + 96 + 12);
    let reading = waiting.take_clock().expect("no clock");
    assert!((reading.tempo - 120.0).abs() < 0.1, "{}", reading.tempo);
    assert_eq!(waiting.take_times().len(), 12);
    // Of a fader only the latest waits, as before.
    assert_eq!(waiting.len(), 1);
    let moved = waiting.take().unwrap();
    assert_eq!(moved.value, Some(95.0 / 127.0));
    runner.midi(&moved, 0).unwrap();
    assert!(waiting.is_empty());
}
