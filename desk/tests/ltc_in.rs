//! LTC from sound inputs, with made-up ones: no device and no `cpal` is used.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use lumora_desk::mtc::Heard;
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::sound::{Backend, Came, Data, Failed, Format, Hub, Samples, View};
use lumora_desk::timecode::{Rate, Timecode};
use lumora_desk::tracks::{State, Status};
use lumora_engine::wire::TempoSource;

const RATE: u32 = 8000;
/// The samples of a block of 0.1 s.
const BLOCK: usize = 800;

/// The made-up system, which the test keeps a hold of.
#[derive(Default)]
struct System {
    /// Each input and its channels.
    inputs: Vec<(String, u16)>,
    /// The callback of each open input, with its name.
    open: Vec<(usize, String, Option<Came>)>,
    opens: usize,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<System>>);

struct Connection(Fake, usize);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.system().open.retain(|o| o.0 != self.1);
    }
}

impl Fake {
    fn system(&self) -> MutexGuard<'_, System> {
        self.0.lock().unwrap()
    }

    fn plug(&self, inputs: &[(&str, u16)]) {
        self.system().inputs = inputs.iter().map(|&(n, c)| (n.into(), c)).collect();
    }

    fn open(&self) -> Vec<String> {
        let mut open: Vec<String> = self.system().open.iter().map(|o| o.1.clone()).collect();
        open.sort();
        open
    }
}

impl Backend for Fake {
    type Connection = Connection;

    fn list(&mut self) -> Result<Vec<String>, String> {
        Ok(self.system().inputs.iter().map(|i| i.0.clone()).collect())
    }

    fn format(&mut self, at: usize) -> Result<Format, String> {
        Ok(Format {
            rate: RATE,
            channels: self.system().inputs[at].1,
        })
    }

    fn open(&mut self, at: usize, _: Format, came: Came, _: Failed) -> Result<Connection, String> {
        let mut system = self.system();
        let name = system.inputs[at].0.clone();
        assert!(system.open.iter().all(|o| o.1 != name), "{name} twice");
        let which = system.opens;
        system.opens += 1;
        system.open.push((which, name, Some(came)));
        Ok(Connection(self.clone(), which))
    }
}

/// What a channel hears, by the number of the sample.
type Wave = Box<dyn Fn(usize) -> f32>;

fn silence() -> Wave {
    Box::new(|_| 0.0)
}

/// LTC at 25 frames a second from `first`, which starts at sample 0.
fn ltc(first: &str) -> Wave {
    paused(first, 600)
}

/// The same, but it stands still from frame `stop` on.
fn paused(first: &str, stop: i64) -> Wave {
    let first = Timecode::parse(Rate::Fps25, first).unwrap();
    let mut levels = Vec::new();
    let mut level = 0.5_f32;
    for frame in 0..600 {
        let [h, m, s, f] = first.offset(frame.min(stop)).parts();
        let mut bits = [false; 80];
        for (at, value) in [(0, f), (16, s), (32, m), (48, h)] {
            for i in 0..4 {
                bits[at + i] = (value % 10) >> i & 1 == 1;
                bits[at + 8 + i] |= i < 3 && (value / 10) >> i & 1 == 1;
            }
        }
        for (i, bit) in "0011111111111101".bytes().enumerate() {
            bits[64 + i] = bit == b'1';
        }
        // A bit is 4 samples.
        for one in bits {
            level = -level;
            levels.extend([level; 2]);
            if one {
                level = -level;
            }
            levels.extend([level; 2]);
        }
    }
    Box::new(move |at| levels[at])
}

/// A low knock at each beat of 128 BPM.
fn knocks() -> Wave {
    Box::new(|at| {
        let since = at % 3750;
        if since >= BLOCK {
            return 0.001 * ((at * 7919 % 100) as f32 / 100.0 - 0.5);
        }
        let fade = 1.0 - since as f32 / BLOCK as f32;
        let wave = (since as f32 * std::f32::consts::TAU * 100.0 / RATE as f32).sin();
        0.6 * fade * wave
    })
}

fn say(runner: &mut Runner, line: &str) -> String {
    match runner.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

struct Desk {
    runner: Runner,
    fake: Fake,
    hub: Hub<Fake>,
    samples: Samples,
    /// What each channel of each input hears.
    waves: Vec<(&'static str, Vec<Wave>)>,
    /// Samples that have gone by, and what was newly said to be wrong.
    sent: usize,
    said: Vec<String>,
    start: Instant,
}

impl Desk {
    fn new(waves: Vec<(&'static str, Vec<Wave>)>) -> Desk {
        let patch = include_str!("../../rigs/iforte-ltx-24/patch.json");
        let fixtures = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
        let profile = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");
        let fake = Fake::default();
        let (hub, samples) = Hub::new(fake.clone());
        let mut desk = Desk {
            runner: Runner::load(patch, fixtures, profile, "[]", 0).unwrap(),
            fake,
            hub,
            samples,
            waves,
            sent: 0,
            said: Vec::new(),
            start: Instant::now(),
        };
        desk.plug_all();
        desk.look();
        desk
    }

    fn plug_all(&self) {
        let all = self.waves.iter().map(|w| (w.0, w.1.len() as u16));
        self.fake.plug(&all.collect::<Vec<_>>());
    }

    fn say(&mut self, line: &str) -> String {
        let reply = say(&mut self.runner, line);
        self.look();
        reply
    }

    /// What the program does each time round, apart from listening.
    fn look(&mut self) {
        self.hub
            .set_wanted(self.runner.sound_input().map(String::from));
        self.hub.set_timecode(self.runner.timecode_inputs());
        self.hub.scan();
        let view = View {
            inputs: self.hub.inputs(),
            problem: None,
        };
        self.said.extend(self.runner.set_sound(view));
    }

    fn now_us(&self) -> i64 {
        (self.sent as i64) * 1_000_000 / i64::from(RATE)
    }

    /// Let all open inputs hear so many blocks, listening `late` after each.
    /// Sample 0 is at time 0 of the engine.
    fn hear_late(&mut self, blocks: usize, late: Duration) {
        for _ in 0..blocks {
            let first = self.sent;
            let at = self.start + Duration::from_micros(self.now_us() as u64);
            self.sent += BLOCK;
            for (_, name, came) in &mut self.fake.system().open {
                let waves = &self.waves.iter().find(|w| w.0 == name).unwrap().1;
                let data: Vec<f32> = (first..first + BLOCK)
                    .flat_map(|i| waves.iter().map(move |wave| wave(i)))
                    .collect();
                came.as_mut().unwrap()(Data::F32(&data), at);
            }
            let now = self.start + Duration::from_micros(self.now_us() as u64) + late;
            let now_us = self.now_us() + late.as_micros() as i64;
            let heard = self.runner.listen_at(&mut self.samples, now_us, now);
            assert_eq!(heard, (false, None));
        }
        self.look();
    }

    fn hear(&mut self, blocks: usize) {
        self.hear_late(blocks, Duration::ZERO);
    }

    fn track(&mut self, number: usize) -> Status {
        let now = self.now_us();
        self.runner.timecode_tracks(now)[number - 1]
    }

    /// The track is locked, and where the LTC from `first` is now.
    fn is_at(&mut self, number: usize, first: &str) {
        let status = self.track(number);
        assert_eq!(status.state, State::Locked, "{number}");
        let first = Timecode::parse(Rate::Fps25, first).unwrap();
        let want = first.offset(self.now_us() / 40_000);
        assert_eq!(status.position, Some(want), "{number}");
    }
}

#[test]
fn two_tracks_on_two_channels_of_one_device() {
    let channels = vec![ltc("01:00:00:00"), ltc("10:00:00:00")];
    let mut desk = Desk::new(vec![("Box", channels)]);
    // Nothing is opened before it is chosen.
    desk.hear(2);
    assert_eq!(desk.fake.system().opens, 0);
    desk.say("timecode 1 source ltc Box");
    desk.say("timecode 2 source ltc Box channel 2");
    assert_eq!(
        (desk.fake.open(), desk.fake.system().opens),
        (vec!["Box".into()], 1)
    );
    desk.hear(30);
    desk.is_at(1, "01:00:00:00");
    desk.is_at(2, "10:00:00:00");
    assert_eq!(desk.said, [""; 0]);
    desk.say("timecode 1 source off");
    desk.say("timecode 2 source off");
    assert_eq!(desk.fake.open(), [""; 0]);
}

#[test]
fn two_devices_and_the_time_is_that_of_the_samples() {
    let waves = vec![
        ("A", vec![ltc("01:00:00:00")]),
        ("B", vec![ltc("02:00:00:00")]),
    ];
    let mut desk = Desk::new(waves);
    desk.say("timecode 1 source ltc A");
    desk.say("timecode 2 source ltc B");
    assert_eq!(desk.fake.open(), ["A", "B"]);
    // Read well after it was heard.
    desk.hear_late(30, Duration::from_millis(150));
    desk.is_at(1, "01:00:00:00");
    desk.is_at(2, "02:00:00:00");
}

#[test]
fn beat_and_timecode_at_once() {
    let waves = vec![("Box", vec![ltc("01:00:00:00"), knocks()])];
    let mut desk = Desk::new(waves);
    desk.say("speedmaster 1 sync sound");
    desk.say("sound input Box channel 2");
    desk.say("timecode 1 source ltc Box channel 1");
    assert_eq!(desk.fake.system().opens, 1);
    desk.hear(120);
    desk.is_at(1, "01:00:00:00");
    let speed = desk.runner.look(desk.now_us()).unwrap().speed_masters[0];
    assert_eq!(speed.source, TempoSource::Sound);
    assert!(speed.tempo.abs_diff(12_800) <= 100, "{}", speed.tempo);
    assert_eq!(desk.said, [""; 0]);
}

#[test]
fn a_gap_is_not_read_across() {
    let mut desk = Desk::new(vec![("Box", vec![ltc("01:00:00:00")])]);
    desk.say("timecode 1 source ltc Box");
    desk.hear(30);
    desk.is_at(1, "01:00:00:00");
    // More than fits waits, so some is dropped.
    let came = desk.fake.system().open[0].2.take();
    let mut came = came.unwrap();
    let long = vec![0.0; lumora_desk::sound::MAX_SAMPLES];
    came(Data::F32(&long), Instant::now());
    came(Data::F32(&[0.0; 10]), Instant::now());
    desk.fake.system().open[0].2 = Some(came);
    let now_us = desk.now_us();
    while desk.runner.listen(&mut desk.samples, now_us).0 {}
    desk.sent += lumora_desk::sound::MAX_SAMPLES + 10;
    // The decoder starts anew: nothing in the first second.
    desk.hear(5);
    assert_eq!(desk.track(1).state, State::Lost);
    desk.hear(30);
    desk.is_at(1, "01:00:00:00");
}

#[test]
fn mtc_and_ltc_have_one_clock() {
    let mut desk = Desk::new(vec![("Box", vec![ltc("01:00:00:00")])]);
    desk.say("timecode 1 source ltc Box");
    desk.say("timecode 2 source mtc Keys");
    desk.hear(30);
    let position = Timecode::parse(Rate::Fps25, "02:00:00:00").unwrap();
    let heard = Heard {
        position,
        locate: true,
    };
    let at = desk.start + Duration::from_micros(desk.now_us() as u64);
    desk.runner.mtc_in("Keys", heard, at);
    desk.is_at(1, "01:00:00:00");
    let status = desk.track(2);
    assert_eq!(
        (status.state, status.position),
        (State::Stopped, Some(position))
    );
}

#[test]
fn channels_are_told_without_opening_and_the_level_of_a_source_is() {
    let mut desk = Desk::new(vec![("Box", vec![silence(), ltc("10:00:00:00")])]);
    assert_eq!(desk.hub.channels(), [("Box".to_string(), 2)].into());
    assert!(desk.fake.open().is_empty());
    desk.say("timecode 1 source ltc Box channel 2");
    assert_eq!(desk.hub.channels(), [("Box".to_string(), 2)].into());
    let level =
        |desk: &Desk| desk.runner.view(0).unwrap()["timecode"]["tracks"][0]["level"].clone();
    assert!(level(&desk).is_null());
    desk.hear(20);
    let heard = level(&desk).as_i64().unwrap();
    assert!((-59..=0).contains(&heard), "{heard}");
}

#[test]
fn an_input_goes_and_comes_back() {
    let mut desk = Desk::new(vec![("Box", vec![ltc("01:00:00:00")])]);
    desk.say("timecode 1 source ltc Box");
    desk.hear(30);
    desk.fake.plug(&[]);
    desk.look();
    assert_eq!(desk.fake.open(), [""; 0]);
    assert_eq!(desk.said, ["sound input Box is missing"]);
    desk.hear(10);
    assert_eq!(desk.track(1).state, State::Lost);
    desk.plug_all();
    desk.look();
    desk.hear(30);
    desk.is_at(1, "01:00:00:00");
    assert_eq!(desk.fake.system().opens, 2);
}

#[test]
fn a_paused_generator_is_stopped_and_is_ltc() {
    // One stands still after 2 s, and one from the start, so its rate is
    // never known.
    let channels = vec![paused("01:00:00:00", 50), paused("02:00:00:00", 0)];
    let mut desk = Desk::new(vec![("Box", channels)]);
    desk.say("timecode 1 source ltc Box");
    desk.say("timecode 2 source ltc Box channel 2");
    desk.hear(80);
    let status = desk.track(1);
    assert_eq!(status.state, State::Stopped);
    let want = Timecode::parse(Rate::Fps25, "01:00:02:00").unwrap();
    assert_eq!(status.position, Some(want));
    assert_eq!(desk.said, [""; 0]);
}

#[test]
fn an_unplugged_input_with_a_channel_is_said() {
    let mut desk = Desk::new(vec![("Box", vec![silence()])]);
    let reply = desk.say("sound input Foo channel 2");
    assert!(reply.contains("It is not plugged in now"), "{reply}");
    let reply = desk.say("sound input Box channel 1");
    assert!(!reply.contains("plugged"), "{reply}");
}

#[test]
fn what_is_wrong_is_said_in_words() {
    let mut desk = Desk::new(vec![("Box", vec![silence(), knocks()])]);
    desk.say("timecode 1 source ltc Box");
    desk.say("timecode 2 source ltc Box channel 2");
    desk.say("timecode 3 source ltc Box channel 3");
    desk.say("timecode 4 source ltc Other");
    desk.hear(60);
    let said = desk.said.join("\n");
    for words in [
        "timecode from Box: it gives only silence",
        "timecode from Box channel 2: the signal is not LTC",
        "sound input Box has no channel 3: it has 2",
        "sound input Other is missing",
    ] {
        assert!(said.contains(words), "{words}: {said}");
        assert!(desk.say("sound").contains(words), "{words}");
    }
    assert_eq!(desk.said.len(), 4, "{said}");
}
