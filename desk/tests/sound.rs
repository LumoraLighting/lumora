//! Sound inputs, with made-up ones: no device and no `cpal` is used.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use lumora_desk::actions::is_step;
use lumora_desk::apps::{needs, Apps, Want};
use lumora_desk::runner::{Reply, Runner};
use lumora_desk::sound::{
    Backend, Band, Block, Came, Data, Failed, Follow, Follower, Format, Hub, Input, Samples, State,
    View, Watcher, MAX_BLOCKS, MAX_INPUTS, MAX_NAME, MAX_SAMPLES,
};
use lumora_engine::wire::{SpeedMaster, TempoSource, Timing};
use serde_json::json;

const STEREO: Format = Format {
    rate: 48_000,
    channels: 2,
};

/// The made-up system, which the test keeps a hold of.
#[derive(Default)]
struct System {
    names: Vec<String>,
    format: Option<Format>,
    /// The callbacks of each input that was opened, the last last.
    callbacks: Vec<Option<(Came, Failed)>>,
    /// The names of those that are open, by the number of the opening.
    open: Vec<(usize, String)>,
    refuse: bool,
    broken: bool,
    /// The next list panics.
    panic: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<System>>);

struct Connection(Fake, usize);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.system().open.retain(|(at, _)| *at != self.1);
    }
}

impl Fake {
    fn new(names: &[&str]) -> Fake {
        let fake = Fake::default();
        fake.system().format = Some(STEREO);
        fake.plug(names);
        fake
    }

    fn system(&self) -> MutexGuard<'_, System> {
        self.0.lock().unwrap()
    }

    fn plug(&self, names: &[&str]) {
        self.system().names = names.iter().map(|&n| n.into()).collect();
    }

    fn open(&self) -> Vec<String> {
        let system = self.system();
        system.open.iter().map(|(_, name)| name.clone()).collect()
    }

    fn opens(&self) -> usize {
        self.system().callbacks.len()
    }

    /// Call the callback of the opening `which`, closed or not.
    fn with(&self, which: usize, call: impl FnOnce(&mut Came, &mut Failed)) {
        let mut callbacks = self.system().callbacks[which].take().unwrap();
        call(&mut callbacks.0, &mut callbacks.1);
        self.system().callbacks[which] = Some(callbacks);
    }

    fn send(&self, data: Data<'_>, at: Instant) {
        self.with(self.opens() - 1, |came, _| came(data, at));
    }

    fn stop(&self) {
        self.with(self.opens() - 1, |_, failed| failed());
    }
}

impl Backend for Fake {
    type Connection = Connection;

    fn list(&mut self) -> Result<Vec<String>, String> {
        // Not while the lock is held, which would poison it.
        let panic = std::mem::take(&mut self.system().panic);
        assert!(!panic, "the made-up panic");
        let system = self.system();
        match system.broken {
            true => Err("broken".into()),
            false => Ok(system.names.clone()),
        }
    }

    fn format(&mut self, _: usize) -> Result<Format, String> {
        self.system().format.ok_or_else(|| "no format".into())
    }

    fn open(
        &mut self,
        at: usize,
        _: Format,
        came: Came,
        failed: Failed,
    ) -> Result<Connection, String> {
        let mut system = self.system();
        if system.refuse {
            return Err("in use".into());
        }
        assert_eq!(system.open, [], "the one before is still open");
        let which = system.callbacks.len();
        let name = system.names[at].clone();
        system.callbacks.push(Some((came, failed)));
        system.open.push((which, name));
        Ok(Connection(self.clone(), which))
    }
}

fn hub(names: &[&str], wanted: &str) -> (Fake, Hub<Fake>, Samples) {
    let fake = Fake::new(names);
    let (mut hub, samples) = Hub::new(fake.clone());
    hub.set_wanted(Some(wanted.into()));
    hub.scan();
    (fake, hub, samples)
}

fn states(hub: &Hub<Fake>) -> Vec<(String, State)> {
    let inputs = hub.inputs().into_iter();
    inputs.map(|i| (i.label, i.state)).collect()
}

fn input(label: &str, state: State) -> (String, State) {
    (label.into(), state)
}

fn all(samples: &mut Samples) -> Vec<Block> {
    std::iter::from_fn(|| samples.try_recv()).collect()
}

#[test]
fn nothing_is_opened_unless_wanted() {
    let fake = Fake::new(&["Mic", "Line"]);
    let (mut hub, mut samples) = Hub::new(fake.clone());
    hub.scan();
    assert_eq!(
        states(&hub),
        [input("Line", State::Closed), input("Mic", State::Closed)]
    );
    assert_eq!(fake.opens(), 0);
    assert_eq!(samples.try_recv(), None);
}

#[test]
fn the_wanted_one_is_opened_and_another_instead() {
    let (fake, mut hub, mut samples) = hub(&["Mic", "Line"], "Mic");
    assert_eq!(fake.open(), ["Mic"]);
    assert_eq!(
        states(&hub),
        [input("Line", State::Closed), input("Mic", State::Open)]
    );
    fake.send(Data::F32(&[0.5, 0.5]), Instant::now());
    let first = samples.try_recv().unwrap();
    hub.scan();
    assert_eq!(fake.opens(), 1, "kept open");

    hub.set_wanted(Some("Line".into()));
    hub.scan();
    assert_eq!(fake.open(), ["Line"]);
    // A late call of the closed one is not heard.
    fake.with(0, |came, failed| {
        came(Data::F32(&[1.0, 1.0]), Instant::now());
        failed();
    });
    assert_eq!(samples.try_recv(), None);
    fake.send(Data::F32(&[0.25, 0.25]), Instant::now());
    let next = samples.try_recv().unwrap();
    assert_ne!(next.stream, first.stream);
    assert_eq!((next.first, next.samples), (0, vec![0.25]));
    hub.scan();
    assert_eq!(fake.opens(), 2);

    hub.set_wanted(None);
    hub.scan();
    assert_eq!(fake.open(), [""; 0]);
}

#[test]
fn a_lost_one_is_missing_and_opened_when_back() {
    let (fake, mut hub, mut samples) = hub(&["Line"], "Mic");
    assert_eq!(
        states(&hub),
        [input("Line", State::Closed), input("Mic", State::Missing)]
    );
    fake.plug(&["Line", "Mic"]);
    hub.scan();
    assert_eq!(fake.open(), ["Mic"]);
    fake.send(Data::F32(&[0.0, 0.0]), Instant::now());
    let before = samples.try_recv().unwrap().stream;

    fake.plug(&["Line"]);
    hub.scan();
    assert_eq!(fake.open(), [""; 0]);
    assert_eq!(states(&hub)[1], input("Mic", State::Missing));

    fake.plug(&["Mic"]);
    hub.scan();
    assert_eq!(fake.open(), ["Mic"]);
    fake.send(Data::F32(&[0.0, 0.0]), Instant::now());
    assert_ne!(samples.try_recv().unwrap().stream, before);
}

#[test]
fn one_that_stops_is_opened_again() {
    let (fake, mut hub, _samples) = hub(&["Mic"], "Mic");
    fake.stop();
    hub.scan();
    assert_eq!((fake.opens(), fake.open().len()), (2, 1));

    fake.stop();
    fake.system().refuse = true;
    hub.scan();
    assert_eq!(fake.open(), [""; 0]);
    assert_eq!(states(&hub), [input("Mic", State::Failed("in use".into()))]);
    fake.system().refuse = false;
    hub.scan();
    assert_eq!(states(&hub), [input("Mic", State::Open)]);
    assert_eq!(fake.open(), ["Mic"]);
}

#[test]
fn a_new_format_opens_it_again() {
    let (fake, mut hub, mut samples) = hub(&["Mic"], "Mic");
    fake.system().format = Some(Format {
        rate: 44_100,
        channels: 1,
    });
    hub.scan();
    assert_eq!((fake.opens(), fake.open().len()), (2, 1));
    fake.send(Data::F32(&[0.5, 0.25]), Instant::now());
    let block = samples.try_recv().unwrap();
    assert_eq!((block.rate, block.samples), (44_100, vec![0.5, 0.25]));

    // One that cannot be asked is kept.
    fake.system().format = None;
    hub.scan();
    assert_eq!((fake.opens(), fake.open().len()), (2, 1));
}

#[test]
fn what_cannot_be_used_is_said() {
    let fake = Fake::new(&["Mic"]);
    fake.system().format = Some(Format {
        rate: 48_000,
        channels: 0,
    });
    let (mut hub, _samples) = Hub::new(fake.clone());
    hub.set_wanted(Some("Mic".into()));
    hub.scan();
    assert_eq!(
        states(&hub),
        [input(
            "Mic",
            State::Failed("it has no usable format".into())
        )]
    );
    fake.system().format = None;
    hub.scan();
    assert_eq!(
        states(&hub),
        [input("Mic", State::Failed("no format".into()))]
    );
    fake.system().broken = true;
    hub.scan();
    assert_eq!((hub.problem(), hub.inputs()), (Some("broken"), Vec::new()));
}

#[test]
fn the_same_name_is_numbered() {
    let (fake, mut hub, _samples) = hub(&["Mic", "Mic"], "Mic (2)");
    assert_eq!(
        states(&hub),
        [input("Mic", State::Closed), input("Mic (2)", State::Open)]
    );
    fake.plug(&["Mic"]);
    hub.scan();
    assert_eq!(fake.open(), [""; 0]);
    assert_eq!(states(&hub)[1], input("Mic (2)", State::Missing));

    // The first may be another device when one with its name comes or goes.
    hub.set_wanted(Some("Mic".into()));
    hub.scan();
    let opens = fake.opens();
    fake.plug(&["Mic", "Mic"]);
    hub.scan();
    assert_eq!((fake.opens(), fake.open().len()), (opens + 1, 1));
}

#[test]
fn names_are_cleaned_and_the_list_is_bounded() {
    let long = "x".repeat(MAX_NAME + 1);
    let mut names = vec!["a\n\u{202e}b", "", long.as_str()];
    names.resize(MAX_INPUTS + 3, "more");
    let fake = Fake::new(&names);
    let (mut hub, _samples) = Hub::new(fake);
    hub.scan();
    let labels: Vec<String> = hub.inputs().into_iter().map(|i: Input| i.label).collect();
    assert_eq!(labels.len(), MAX_INPUTS);
    assert!(labels.contains(&"a b".to_string()));
    assert!(labels.contains(&"Sound input".to_string()));
    assert!(labels.contains(&"x".repeat(MAX_NAME)));
}

#[test]
fn channels_are_mixed_to_one() {
    let (fake, _hub, mut samples) = hub(&["Mic"], "Mic");
    let at = Instant::now();
    fake.send(Data::F32(&[1.0, 0.0, -0.5, -0.5, f32::NAN, 0.5]), at);
    fake.send(Data::I16(&[i16::MIN, i16::MIN, 16384, 0]), at);
    fake.send(Data::U16(&[0, 0, 32768, 49152]), at);
    // The last is half a frame, which is left out.
    fake.send(Data::I32(&[i32::MIN, 0, 1 << 30, 1 << 30, 7]), at);
    let blocks = all(&mut samples);
    let heard: Vec<&[f32]> = blocks.iter().map(|b| &b.samples[..]).collect();
    assert_eq!(
        heard,
        [
            &[0.5, -0.5, 0.25][..],
            &[-1.0, 0.25],
            &[-1.0, 0.25],
            &[-0.5, 0.5],
        ]
    );
    let firsts: Vec<u64> = blocks.iter().map(|b| b.first).collect();
    assert_eq!(firsts, [0, 3, 5, 7]);
    assert!(blocks.iter().all(|b| b.rate == 48_000 && b.stream == 1));
}

#[test]
fn each_block_has_its_time() {
    let (fake, _hub, mut samples) = hub(&["Mic"], "Mic");
    let now = Instant::now();
    let times = [
        now.checked_sub(Duration::from_millis(5)).unwrap(),
        now + Duration::from_secs(3),
    ];
    for at in times {
        fake.send(Data::F32(&[0.0, 0.0]), at);
    }
    let heard: Vec<Instant> = all(&mut samples).iter().map(|b| b.at).collect();
    assert_eq!(heard, times);
}

#[test]
fn a_full_buffer_drops_what_does_not_fit() {
    let (fake, _hub, mut samples) = hub(&["Mic"], "Mic");
    let at = Instant::now();
    let long = vec![0.5; (MAX_SAMPLES - 1) * 2];
    fake.send(Data::F32(&long), at);
    // Only the first of these fits, and nothing of the next.
    fake.send(Data::F32(&[0.1, 0.1, 0.2, 0.2]), at);
    fake.send(Data::F32(&[0.3, 0.3]), at);
    assert_eq!(samples.try_recv().unwrap().samples.len(), MAX_SAMPLES - 1);
    let part = samples.try_recv().unwrap();
    assert_eq!(
        (part.first, part.samples),
        (MAX_SAMPLES as u64 - 1, vec![0.1])
    );
    assert_eq!(samples.try_recv(), None);
    // There is room again, and the gap shows what was dropped.
    fake.send(Data::F32(&[0.4, 0.4]), at);
    let next = samples.try_recv().unwrap();
    assert_eq!(
        (next.first, next.samples),
        (MAX_SAMPLES as u64 + 2, vec![0.4])
    );
}

#[test]
fn short_blocks_are_bounded_too() {
    let (fake, _hub, mut samples) = hub(&["Mic"], "Mic");
    let at = Instant::now();
    for _ in 0..MAX_BLOCKS + 3 {
        fake.send(Data::F32(&[0.0, 0.0]), at);
    }
    assert_eq!(all(&mut samples).len(), MAX_BLOCKS);
    fake.send(Data::F32(&[0.0, 0.0]), at);
    assert_eq!(samples.try_recv().unwrap().first, MAX_BLOCKS as u64 + 3);
}

#[test]
fn samples_stay_in_order_while_they_are_read() {
    let (fake, _hub, mut samples) = hub(&["Mic"], "Mic");
    let writer = std::thread::spawn(move || {
        for block in 0..2000_u32 {
            // Each sample says where it is.
            let data: Vec<f32> = (0..500)
                .flat_map(|i| [(block * 500 + i) as f32; 2])
                .collect();
            fake.send(Data::F32(&data), Instant::now());
        }
    });
    let mut next = 0;
    let mut check = |block: Block| {
        assert!(block.first >= next);
        for (i, &v) in block.samples.iter().enumerate() {
            assert_eq!(v, (block.first + i as u64) as f32);
        }
        next = block.first + block.samples.len() as u64;
    };
    while !writer.is_finished() {
        all(&mut samples).into_iter().for_each(&mut check);
    }
    writer.join().unwrap();
    all(&mut samples).into_iter().for_each(&mut check);
    assert!(next > 0);
}

#[test]
fn the_watcher_opens_and_closes() {
    let fake = Fake::new(&[]);
    let backend = fake.clone();
    let (watcher, mut samples) =
        Watcher::start(Duration::from_millis(20), move || backend.clone()).unwrap();
    watcher.set_wanted(Some("Mic".into()));
    let soon = |done: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(20), "too long");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let is = |state: State| watcher.view().inputs.iter().any(|i| i.state == state);
    soon(&|| is(State::Missing));
    fake.plug(&["Mic"]);
    soon(&|| is(State::Open));
    fake.send(Data::F32(&[1.0, 1.0]), Instant::now());
    assert_eq!(samples.try_recv().unwrap().samples, [1.0]);
    drop(watcher);
    assert_eq!(fake.open(), [""; 0]);
}

fn soon(done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(20), "too long");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_panic_is_said_and_all_is_closed() {
    let fake = Fake::new(&["Mic"]);
    let backend = fake.clone();
    // Only orders make it look, within the time of this test.
    let (watcher, _samples) =
        Watcher::start(Duration::from_secs(3600), move || backend.clone()).unwrap();
    watcher.set_wanted(Some("Mic".into()));
    soon(|| fake.open() == ["Mic"]);
    fake.system().panic = true;
    watcher.set_wanted(Some("Mic".into()));
    soon(|| watcher.view().problem.is_some());
    assert_eq!(watcher.view().inputs, []);
    soon(|| fake.open().is_empty());
    watcher.set_wanted(Some("Mic".into()));
    soon(|| fake.open() == ["Mic"] && watcher.view().problem.is_none());
}

#[test]
fn it_goes_on_at_the_next_look_after_a_panic() {
    let fake = Fake::new(&["Mic"]);
    let backend = fake.clone();
    let (watcher, mut samples) =
        Watcher::start(Duration::from_millis(20), move || backend.clone()).unwrap();
    watcher.set_wanted(Some("Mic".into()));
    soon(|| fake.open() == ["Mic"]);
    fake.send(Data::F32(&[0.0, 0.0]), Instant::now());
    let before = samples.try_recv().unwrap().stream;
    fake.system().panic = true;
    soon(|| fake.opens() == 2 && watcher.view().problem.is_none());
    soon(|| fake.open() == ["Mic"]);
    let mut after = None;
    let started = Instant::now();
    while after.is_none() {
        assert!(started.elapsed() < Duration::from_secs(20), "too long");
        fake.send(Data::F32(&[0.0, 0.0]), Instant::now());
        after = samples.try_recv().filter(|b| b.stream != before);
    }
}

#[test]
fn one_that_keeps_stopping_is_opened_less_often() {
    let (fake, mut hub, _samples) = hub(&["Mic"], "Mic");
    let mut opened = Vec::new();
    for look in 1..=60 {
        if !fake.open().is_empty() {
            fake.stop();
        }
        let before = fake.opens();
        hub.scan();
        if fake.opens() > before {
            opened.push(look);
        } else {
            let why = "it stops as soon as it is opened".into();
            assert_eq!(states(&hub), [input("Mic", State::Failed(why))]);
        }
    }
    assert_eq!(opened, [1, 2, 4, 8, 16, 32, 48]);

    // Wanted anew, it is opened at once.
    hub.set_wanted(None);
    hub.scan();
    hub.set_wanted(Some("Mic".into()));
    hub.scan();
    assert_eq!(fake.open(), ["Mic"]);
    // One that ran for a look starts over.
    hub.scan();
    for _ in 0..2 {
        fake.stop();
        hub.scan();
        assert_eq!(fake.open(), ["Mic"]);
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
#[test]
fn other_systems_have_no_inputs() {
    let (mut hub, _samples) = Hub::new(lumora_desk::sound::Computer);
    hub.set_wanted(Some("Mic".into()));
    hub.scan();
    assert!(hub.problem().unwrap().contains("macOS and Windows"));
    assert_eq!(hub.inputs(), []);
}

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

fn open_show(show: &str) -> Runner {
    Runner::load(PATCH, FIXTURES, PROFILE, show, 0).unwrap()
}

fn say(runner: &mut Runner, line: &str) -> String {
    match runner.command(line, 0) {
        Ok(Reply::Text(text)) => text,
        other => panic!("{line}: {other:?}"),
    }
}

/// Samples a second, and those of a block of 0.1 s.
const RATE: u32 = 8000;
const BLOCK: usize = 800;
/// 128 BPM.
const BEAT: usize = 3750;

/// A desk with a made-up input of one channel, taken as the program takes it.
struct Desk {
    runner: Runner,
    fake: Fake,
    hub: Hub<Fake>,
    samples: Samples,
    /// Samples that were sent, and what was newly said to be wrong.
    sent: usize,
    said: Vec<String>,
}

impl Desk {
    fn new(names: &[&str]) -> Desk {
        let fake = Fake::new(names);
        fake.system().format = Some(Format {
            rate: RATE,
            channels: 1,
        });
        let (hub, samples) = Hub::new(fake.clone());
        let mut desk = Desk {
            runner: open_show("[]"),
            fake,
            hub,
            samples,
            sent: 0,
            said: Vec::new(),
        };
        desk.look();
        desk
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
        self.hub.scan();
        let view = View {
            inputs: self.hub.inputs(),
            problem: self.hub.problem().map(String::from),
        };
        self.said.extend(self.runner.set_sound(view));
    }

    /// The time of the engine at the end of what was sent.
    fn now_us(&self) -> i64 {
        (self.sent as i64) * 1_000_000 / i64::from(RATE)
    }

    /// Hear so many blocks, each just now, `late` more than that.
    fn hear(&mut self, blocks: usize, level: impl Fn(usize) -> f32, late: Duration) {
        for _ in 0..blocks {
            let data: Vec<f32> = (self.sent..self.sent + BLOCK).map(&level).collect();
            // One moment for when it was heard and for the time of the engine,
            // so that a busy computer does not move the beat.
            let now = Instant::now();
            let at = now - Duration::from_millis(100) - late;
            self.fake.send(Data::F32(&data), at);
            self.sent += BLOCK;
            let now_us = self.now_us();
            let heard = self.runner.listen_at(&mut self.samples, now_us, now);
            assert_eq!(heard, (false, None));
        }
        self.look();
    }

    fn speed(&self, now_us: i64) -> SpeedMaster {
        self.runner.look(now_us).unwrap().speed_masters[0]
    }
}

/// A low knock at each beat.
fn knocks(at: usize) -> f32 {
    let since = at % BEAT;
    if since >= BLOCK {
        return 0.001 * ((at * 7919 % 100) as f32 / 100.0 - 0.5);
    }
    let fade = 1.0 - since as f32 / BLOCK as f32;
    let wave = (since as f32 * std::f32::consts::TAU * 100.0 / RATE as f32).sin();
    0.6 * fade * wave
}

const NOW: Duration = Duration::ZERO;

#[test]
fn a_beat_of_the_input_reaches_the_engine() {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("speedmaster 1 sync sound");
    // Nothing is heard before the input is chosen.
    assert_eq!(desk.fake.opens(), 0);
    desk.say("sound input Mic");
    assert_eq!(desk.fake.open(), ["Mic"]);
    desk.hear(120, knocks, NOW);
    let now = desk.now_us();
    let speed = desk.speed(now);
    assert_eq!((speed.source, speed.lost), (TempoSource::Sound, false));
    assert!(speed.tempo.abs_diff(12_800) <= 100, "{}", speed.tempo);
    // The beats of the engine are where the knocks were.
    let knock = (desk.sent % BEAT) as f64 / BEAT as f64;
    let off = (speed.beat - knock).rem_euclid(1.0);
    assert!(off.min(1.0 - off) < 0.12, "{off}");

    // The page cannot send it as well.
    let page = Timing {
        source: TempoSource::Sound,
        tempo: 9000,
        beat: 0.0,
        within: 1,
        ago_us: 0,
    };
    let refused = desk.runner.sync(page, now).unwrap_err();
    assert!(refused.contains("sound input off"), "{refused}");
    assert_eq!(desk.speed(now).tempo, speed.tempo);

    // After the sound has stopped, nothing more is sent, and it is lost.
    desk.hear(30, |_| 0.0, NOW);
    let tempo = desk.speed(desk.now_us()).tempo;
    desk.hear(30, |_| 0.0, NOW);
    let stopped = desk.speed(desk.now_us());
    assert_eq!((stopped.lost, stopped.tempo), (true, tempo));

    desk.say("sound input off");
    let now = desk.now_us();
    desk.runner.sync(page, now).unwrap();
    assert_eq!(desk.speed(now).tempo, 9000);
    assert_eq!(desk.fake.open(), [""; 0]);
}

#[test]
fn the_age_of_the_beat_is_that_of_the_sound() {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("speedmaster 1 sync sound");
    desk.say("sound input Mic");
    // Read 0.2 s after it was heard, which is 0.43 beats.
    desk.hear(120, knocks, Duration::from_millis(200));
    let speed = desk.speed(desk.now_us());
    let knock = (desk.sent % BEAT) as f64 / BEAT as f64;
    let ahead = (speed.beat - knock).rem_euclid(1.0);
    assert!((ahead - 0.2 * 128.0 / 60.0).abs() < 0.12, "{ahead}");
}

#[test]
fn old_sound_and_sound_after_a_gap_say_nothing() {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("speedmaster 1 sync sound");
    desk.say("sound input Mic");
    desk.hear(120, knocks, Duration::from_secs(2));
    assert!(desk.speed(desk.now_us()).lost);

    // Another stream is heard anew, so not sure at once.
    desk.fake.stop();
    desk.look();
    assert_eq!(desk.fake.opens(), 2);
    desk.hear(40, knocks, NOW);
    assert!(desk.speed(desk.now_us()).lost);
    desk.hear(80, knocks, NOW);
    assert!(!desk.speed(desk.now_us()).lost);
}

#[test]
fn only_zeros_are_said_to_be_a_problem() {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("speedmaster 1 sync sound");
    desk.say("sound input Mic");
    desk.hear(49, |_| 0.0, NOW);
    assert_eq!(desk.said, [""; 0]);
    assert_eq!(desk.say("sound"), "Mic: used");
    desk.hear(1, |_| 0.0, NOW);
    desk.hear(10, |_| 0.0, NOW);
    assert_eq!(desk.said.len(), 1, "once: {:?}", desk.said);
    assert!(desk.said[0].contains("permission to use the microphone"));
    assert!(desk
        .say("sound")
        .contains("permission to use the microphone"));
    let state = desk.runner.view(0).unwrap();
    assert!(state["sound"]["problem"].as_str().is_some());
    assert!(desk.speed(desk.now_us()).lost);

    // Any sound ends it, however faint.
    desk.hear(1, |_| 1e-6, NOW);
    assert_eq!(desk.say("sound"), "Mic: used");
    assert_eq!(
        desk.runner.view(0).unwrap()["sound"]["problem"],
        json!(null)
    );
}

#[test]
fn the_commands_list_and_choose() {
    let mut desk = Desk::new(&["Mic", "Line  in"]);
    assert_eq!(desk.say("sound"), "Line in: not used\nMic: not used");
    assert_eq!(
        desk.say("sound input Line in"),
        "the beat of the sound is from Line in"
    );
    assert_eq!(desk.say("sound"), "Line in: used\nMic: not used");
    assert_eq!(
        desk.say("sound input Desk mic on"),
        "the beat of the sound is from Desk mic on. It is not plugged in now"
    );
    assert_eq!(
        desk.say("sound"),
        "Desk mic on: used, missing\nLine in: not used\nMic: not used"
    );
    assert_eq!(desk.said, ["sound input Desk mic on is missing"]);
    assert_eq!(desk.say("sound input off"), "no sound input is used");
    assert_eq!(desk.say("sound input off"), "no sound input was used");
    for line in ["sound input", "sound Mic", "sound off"] {
        assert!(desk.runner.command(line, 0).is_err(), "{line}");
    }
    assert_eq!(Desk::new(&[]).say("sound"), "there are no sound inputs");
}

#[test]
fn an_input_named_off_can_be_chosen_and_left() {
    let mut desk = Desk::new(&["off"]);
    assert_eq!(desk.say("sound"), "off (2): not used");
    desk.say("sound input off (2)");
    assert_eq!(desk.fake.open(), ["off"]);
    desk.say("sound input off");
    assert_eq!(desk.runner.sound_input(), None);
    assert_eq!(desk.fake.open(), [""; 0]);
}

#[test]
fn the_show_keeps_the_sound_input() {
    let mut runner = open_show("[]");
    assert!(!runner.show().contains("sound_input"));
    say(&mut runner, "sound input USB  Audio");
    let saved = runner.show();
    assert!(saved.contains(r#""sound_input":"USB Audio""#), "{saved}");
    assert_eq!(open_show(&saved).sound_input(), Some("USB Audio"));
    // One from before has none.
    assert_eq!(open_show(r#"{"cues":[]}"#).sound_input(), None);
    for name in ["", "off"] {
        let show = format!(r#"{{"cues":[],"sound_input":"{name}"}}"#);
        assert!(Runner::load(PATCH, FIXTURES, PROFILE, &show, 0).is_err());
    }
    say(&mut runner, "undo");
    assert_eq!(runner.sound_input(), None);
    say(&mut runner, "redo");
    assert_eq!(runner.sound_input(), Some("USB Audio"));
}

#[test]
fn only_the_user_chooses_the_sound_input() {
    for line in [
        "sound input Mic",
        "sound input off",
        "add 1 sound input Mic",
        "key F1 sound input Mic",
        "song 1 do sound input Mic",
        "map cc:1:1 do sound input Mic",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
    assert!(needs("sound").is_ok());
    assert!(!is_step("sound input Mic"));

    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sound apps");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let (mut apps, _) = Apps::open(&home);
    let order = lumora_desk::apps::order("claude change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    let mut runner = open_show("[]");
    let mut run = |runner: &mut Runner, line: &str| {
        let lines = vec![line.to_string()];
        let want = Want::Run { lines, task: None };
        let done = apps.answer(&key, want, runner, None).unwrap();
        done["error"].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(run(&mut runner, "sound"), "");
    assert!(run(&mut runner, "sound input Mic").contains("only the user"));
    assert_eq!(runner.sound_input(), None);
    // Also not by taking back what the user chose, or bringing it back.
    say(&mut runner, "sound input Mic");
    assert!(run(&mut runner, "undo").contains("only the user"));
    assert_eq!(runner.sound_input(), Some("Mic"));
    say(&mut runner, "undo");
    assert!(run(&mut runner, "redo").contains("only the user"));
    assert_eq!(runner.sound_input(), None);

    // Neither an input nor a macro of a show edited by hand can.
    for line in ["map cc:1:1 do sound input Mic", "add 1 sound input Mic"] {
        assert!(runner.command(line, 0).is_err(), "{line}");
    }
    let edited = r#"{"cues":[],
        "controls":{"cc:1:1":{"button":{"press":[{"text":"sound input Mic"}]}}}}"#;
    let mut runner = open_show(edited);
    assert!(runner.control("cc:1:1", 1.0, 0).is_err());
    assert_eq!(runner.sound_input(), None);
}

#[test]
fn the_beat_is_taken_half_double_or_as_it_is() {
    // Each on its own desk, as the tracker is kept from one to the next.
    for (line, tempo) in [
        ("sound beat normal", 12_800),
        ("sound beat half", 6_400),
        ("sound beat double", 25_600),
    ] {
        let mut desk = Desk::new(&["Mic"]);
        desk.say("speedmaster 1 sync sound");
        desk.say("sound input Mic");
        let saved = desk.runner.show();
        let how = line.trim_start_matches("sound beat ");
        assert_eq!(desk.say(line), format!("the beat of the sound is {how}"));
        // Not saved, as on the page.
        assert_eq!(desk.runner.show(), saved, "{line}");
        desk.hear(120, knocks, NOW);
        let speed = desk.speed(desk.now_us());
        assert_eq!(
            (speed.source, speed.lost),
            (TempoSource::Sound, false),
            "{line}"
        );
        assert!(
            speed.tempo.abs_diff(tempo) <= 100,
            "{line}: {}",
            speed.tempo
        );
    }

    // Only the three words are taken.
    let mut desk = Desk::new(&["Mic"]);
    for line in ["sound beat", "sound beat quarter", "sound beat half 2"] {
        assert!(desk.runner.command(line, 0).is_err(), "{line}");
    }
}

#[test]
fn only_the_user_scales_the_beat_of_the_sound() {
    for line in [
        "sound beat half",
        "sound beat double",
        "sound beat normal",
        "add 1 sound beat half",
        "key F1 sound beat double",
        "song 1 do sound beat half",
        "map cc:1:1 do sound beat double",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
    assert!(!is_step("sound beat half"));

    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sound beat apps");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let (mut apps, _) = Apps::open(&home);
    let order = lumora_desk::apps::order("claude change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    let mut runner = open_show("[]");
    let mut run = |runner: &mut Runner, line: &str| {
        let lines = vec![line.to_string()];
        let want = Want::Run { lines, task: None };
        let done = apps.answer(&key, want, runner, None).unwrap();
        done["error"].as_str().unwrap_or_default().to_string()
    };
    // A program cannot scale the beat.
    assert!(run(&mut runner, "sound beat half").contains("only the user"));
    assert!(run(&mut runner, "sound beat double").contains("only the user"));

    // Nor can a macro or a control.
    for line in ["add 1 sound beat half", "map cc:1:1 do sound beat double"] {
        assert!(runner.command(line, 0).is_err(), "{line}");
    }
}

/// A low knock at each beat of `period` samples.
fn knocks_every(period: usize) -> impl Fn(usize) -> f32 {
    move |at| {
        let since = at % period;
        if since >= BLOCK {
            return 0.001 * ((at * 7919 % 100) as f32 / 100.0 - 0.5);
        }
        let fade = 1.0 - since as f32 / BLOCK as f32;
        let wave = (since as f32 * std::f32::consts::TAU * 100.0 / RATE as f32).sin();
        0.6 * fade * wave
    }
}

#[test]
fn half_keeps_the_same_beat_over_many_estimates() {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("speedmaster 1 sync sound");
    desk.say("sound input Mic");
    desk.hear(120, knocks, NOW);
    desk.say("sound beat half");
    // At half the tempo, the beat is every other knock, so which of the knocks
    // it is must stay the same from one reading to the next.
    let knock = BEAT as f64 / f64::from(RATE);
    let period = 2.0 * knock;
    let mut which = Vec::new();
    for _ in 0..40 {
        desk.hear(10, knocks, NOW);
        let now = desk.now_us();
        let speed = desk.speed(now);
        assert!(!speed.lost);
        let beat = now as f64 / 1e6 - speed.beat * period;
        let n = beat / knock;
        assert!((n - n.round()).abs() < 0.12, "not on a knock: {n}");
        which.push((n.round() as i64).rem_euclid(2));
    }
    assert!(which.iter().all(|&w| w == which[0]), "{which:?}");
}

#[test]
fn half_and_back_to_normal_and_out_of_range_is_not_sent() {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("speedmaster 1 sync sound");
    desk.say("sound input Mic");
    desk.hear(120, knocks, NOW);
    desk.say("sound beat half");
    desk.hear(120, knocks, NOW);
    let half = desk.speed(desk.now_us());
    assert!(!half.lost);
    assert!(half.tempo.abs_diff(6_400) <= 100, "{}", half.tempo);
    assert_eq!(
        desk.say("sound beat normal"),
        "the beat of the sound is normal"
    );
    desk.hear(120, knocks, NOW);
    let normal = desk.speed(desk.now_us());
    assert!(normal.tempo.abs_diff(12_800) <= 100, "{}", normal.tempo);

    // A new input is heard as it is, so the half is gone with the old one.
    desk.say("sound beat half");
    desk.say("sound input off");
    desk.say("sound input Mic");
    desk.hear(120, knocks, NOW);
    let again = desk.speed(desk.now_us());
    assert!(again.tempo.abs_diff(12_800) <= 100, "{}", again.tempo);

    // About 167 BPM, doubled to 334, is above what the engine takes: nothing
    // is sent for it, so the speed master is lost.
    let mut fast = Desk::new(&["Mic"]);
    fast.say("speedmaster 1 sync sound");
    fast.say("sound input Mic");
    let knocks_fast = knocks_every(2871);
    fast.say("sound beat double");
    fast.hear(120, &knocks_fast, NOW);
    assert!(fast.speed(fast.now_us()).lost);
}

/// A sine of `hertz` with a peak of `peak`.
fn sine(hertz: f32, peak: f32) -> impl Fn(usize) -> f32 {
    move |at| {
        let turn = hertz * (at % RATE as usize) as f32 / RATE as f32;
        peak * (std::f32::consts::TAU * turn).sin()
    }
}

/// The program goes round with nothing new to hear.
fn tick(desk: &mut Desk) {
    let now = desk.now_us();
    desk.runner.listen(&mut desk.samples, now);
}

/// A desk with a variable `size` and the input chosen.
fn follow_desk() -> Desk {
    let mut desk = Desk::new(&["Mic"]);
    desk.say("variable size 50");
    desk.say("sound input Mic");
    desk
}

/// The level of the variable at `at` in the state, in percent.
fn level(desk: &Desk, at: usize) -> f64 {
    desk.runner.view(desk.now_us()).unwrap()["variables"][at]["level"]
        .as_f64()
        .unwrap()
}

/// The level after a second of this.
fn after(desk: &mut Desk, sound: impl Fn(usize) -> f32) -> f64 {
    desk.hear(10, sound, NOW);
    level(desk, 0)
}

#[test]
fn all_low_and_high_sound_are_followed_as_on_the_page() {
    // A sine with a peak of 0.1 is 7.07 %, and 28.2 % with 12 dB more. The
    // filters of Web Audio with their Q of 1 dB make 125 Hz 1.21 times as much
    // under 200 Hz, and 3000 Hz 1.10 times over 2000 Hz.
    for (band, hertz, expected) in [
        ("all", 125.0, 28.2),
        ("all", 3000.0, 28.2),
        ("low", 125.0, 34.1),
        ("low", 3000.0, 0.0),
        ("high", 125.0, 0.1),
        ("high", 3000.0, 31.0),
    ] {
        let mut desk = follow_desk();
        desk.say(&format!("sound follow size {band}"));
        let found = after(&mut desk, sine(hertz, 0.1));
        assert_eq!(found, expected, "{band} {hertz}");
    }
}

#[test]
fn the_gain_is_12_db_unless_said() {
    for (words, expected) in [
        ("all", 28.2),
        ("all 12", 28.2),
        ("all 0", 7.1),
        ("all 20", 70.7),
        ("all 40", 100.0),
    ] {
        let mut desk = follow_desk();
        desk.say(&format!("sound follow size {words}"));
        assert_eq!(after(&mut desk, sine(125.0, 0.1)), expected, "{words}");
    }
}

#[test]
fn silence_and_no_sound_give_0() {
    let mut desk = follow_desk();
    assert_eq!(
        desk.say("sound follow size all"),
        "the level of the sound goes to variable 1"
    );
    // Before any sound.
    desk.hear(0, |_| 0.0, NOW);
    assert_eq!(desk.runner.listen(&mut desk.samples, 0), (false, None));
    assert_eq!(level(&desk, 0), 0.0);
    let loud = sine(125.0, 0.1);
    assert_eq!(after(&mut desk, &loud), 28.2);
    assert_eq!(after(&mut desk, |_| 0.0), 0.0);

    // Sound that stops coming.
    assert_eq!(after(&mut desk, &loud), 28.2);
    std::thread::sleep(Duration::from_millis(600));
    tick(&mut desk);
    assert_eq!(level(&desk, 0), 0.0);

    // An input that is lost, and one that is off.
    assert_eq!(after(&mut desk, &loud), 28.2);
    desk.fake.plug(&[]);
    desk.look();
    tick(&mut desk);
    assert_eq!(level(&desk, 0), 0.0);
    desk.fake.plug(&["Mic"]);
    desk.look();
    assert_eq!(after(&mut desk, &loud), 28.2);
    desk.say("sound input off");
    tick(&mut desk);
    assert_eq!(level(&desk, 0), 0.0);
    assert!(desk.say("sound follow size all").contains("it is at 0"));
}

#[test]
fn follow_off_and_another_variable_leave_0_behind() {
    let mut desk = follow_desk();
    desk.say("variable the other one 50");
    desk.say("sound follow size all");
    let loud = sine(125.0, 0.1);
    assert_eq!(after(&mut desk, &loud), 28.2);
    assert_eq!(level(&desk, 1), 50.0);
    // A name of more words.
    desk.say("sound follow the other one all 0");
    desk.hear(10, &loud, NOW);
    assert_eq!((level(&desk, 0), level(&desk, 1)), (0.0, 7.1));
    assert_eq!(
        desk.say("sound"),
        "Mic: used\nvariable 2 follows all sound with a gain of 0 dB"
    );
    assert_eq!(
        desk.say("sound follow off"),
        "the sound is followed no more"
    );
    tick(&mut desk);
    assert_eq!(level(&desk, 1), 0.0);
    // Then it is left alone.
    desk.say("variable the other one 30");
    assert_eq!(after(&mut desk, &loud), 0.0);
    assert_eq!(level(&desk, 1), 30.0);
    assert_eq!(desk.say("sound follow off"), "the sound was not followed");
}

#[test]
fn what_cannot_follow_is_refused() {
    let mut desk = follow_desk();
    desk.say("variable twice = size * 2");
    for (line, why) in [
        ("sound follow twice all", "calculated"),
        ("sound follow nothing all", "no variable nothing"),
        ("sound follow size mid", "sound follow"),
        ("sound follow size all 41", "0 to 40"),
        ("sound follow size all -1", "0 to 40"),
        ("sound follow size all loud", "0 to 40"),
        ("sound follow size", "sound follow"),
        ("sound follow all", "sound follow"),
        ("sound follow all 12", "sound follow"),
    ] {
        let refused = desk.runner.command(line, 0).unwrap_err();
        assert!(refused.contains(why), "{line}: {refused}");
    }
    assert_eq!(desk.runner.sound_follow(), None);
    // One that follows stays one that can be set.
    desk.say("sound follow size all");
    for line in ["variable size off", "variable size = 3"] {
        let refused = desk.runner.command(line, 0).unwrap_err();
        assert!(refused.contains("sound follow off"), "{line}: {refused}");
    }
}

#[test]
fn the_show_keeps_what_follows_and_no_level() {
    let mut runner = open_show("[]");
    assert!(!runner.show().contains("sound_follow"));
    say(&mut runner, "variable size 50");
    say(&mut runner, "sound follow size high 7");
    let saved = runner.show();
    let kept = r#""sound_follow":{"band":"high","gain":7,"variable":1}"#;
    assert!(saved.contains(kept), "{saved}");
    let follow = Follow {
        variable: 1,
        band: Band::High,
        gain: 7,
    };
    assert_eq!(open_show(&saved).sound_follow(), Some(follow));
    say(&mut runner, "undo");
    assert_eq!(runner.sound_follow(), None);
    say(&mut runner, "redo");
    assert_eq!(runner.sound_follow(), Some(follow));

    let mut opened = open_show(&saved);
    let (_, mut samples) = Hub::new(Fake::new(&[]));
    assert_eq!(opened.listen(&mut samples, 0), (false, None));
    assert_eq!(opened.view(0).unwrap()["variables"][0]["level"], json!(0.0));
    assert!(opened.is_saved());

    // Edited by hand.
    for bad in [
        saved.replace(r#""gain":7"#, r#""gain":41"#),
        saved.replace(r#""variable":1}"#, r#""variable":2}"#),
        saved.replace(r#""band":"high""#, r#""band":"mid""#),
    ] {
        assert!(Runner::load(PATCH, FIXTURES, PROFILE, &bad, 0).is_err());
    }

    // A level is no change of the show and no undo step.
    let mut desk = follow_desk();
    desk.say("sound follow size all");
    let saved = desk.runner.show();
    let edits = desk.runner.view(0).unwrap()["edits"].clone();
    let unsaved = desk.runner.is_saved();
    assert_eq!(after(&mut desk, sine(125.0, 0.1)), 28.2);
    assert_eq!(desk.runner.show(), saved);
    assert_eq!(desk.runner.is_saved(), unsaved);
    let now = desk.now_us();
    assert_eq!(desk.runner.view(now).unwrap()["edits"], edits);
    desk.say("undo");
    assert_eq!(desk.runner.sound_follow(), None);
}

#[test]
fn follow_the_music_of_the_page_is_refused_for_it() {
    let mut desk = follow_desk();
    desk.say("variable other 50");
    desk.say("sound follow size all");
    let refused = desk.runner.is_variable(1, Some("size"), None).unwrap_err();
    assert!(refused.contains("sound follow off"), "{refused}");
    // A fader says no name, and another variable is free.
    desk.runner.is_variable(1, None, None).unwrap();
    desk.runner.is_variable(2, Some("other"), None).unwrap();
    desk.say("sound follow off");
    desk.runner.is_variable(1, Some("size"), None).unwrap();
}

#[test]
fn the_level_and_the_beat_are_heard_at_once() {
    let mut desk = follow_desk();
    desk.say("speedmaster 1 sync sound");
    desk.say("sound follow size all");
    let mut seen = Vec::new();
    for _ in 0..120 {
        desk.hear(1, knocks, NOW);
        seen.push(level(&desk, 0));
    }
    let speed = desk.speed(desk.now_us());
    assert_eq!((speed.source, speed.lost), (TempoSource::Sound, false));
    assert!(speed.tempo.abs_diff(12_800) <= 100, "{}", speed.tempo);
    assert!(seen.iter().any(|&l| l > 50.0), "{seen:?}");
    assert!(seen.iter().any(|&l| l < 5.0), "{seen:?}");
}

#[test]
fn at_most_30_levels_a_second() {
    for rate in [8000, 44_100, 48_000] {
        let follow = Follow {
            variable: 1,
            band: Band::All,
            gain: 0,
        };
        let block = |first: u64| Block {
            stream: 1,
            rate,
            first,
            at: Instant::now(),
            samples: vec![0.5; 64],
        };
        let mut follower = Follower::new(follow, &block(0));
        let blocks = u64::from(rate) / 64;
        let given = (0..blocks).filter(|&i| follower.hear(&block(i * 64)).is_some());
        let given = given.count();
        assert!((10..=30).contains(&given), "{rate}: {given}");
    }
}

#[test]
fn only_the_user_chooses_what_follows_the_sound() {
    for line in [
        "sound follow size all",
        "sound follow off",
        "add 1 sound follow size all",
        "key F1 sound follow off",
        "song 1 do sound follow size low",
        "map cc:1:1 do sound follow off",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
    assert!(!is_step("sound follow size all"));

    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sound follow apps");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let (mut apps, _) = Apps::open(&home);
    let order = lumora_desk::apps::order("claude change").unwrap().unwrap();
    let key = apps.order(order).unwrap().1.unwrap();
    let mut runner = open_show("[]");
    let mut run = |runner: &mut Runner, line: &str| {
        let lines = vec![line.to_string()];
        let want = Want::Run { lines, task: None };
        let done = apps.answer(&key, want, runner, None).unwrap();
        done["error"].as_str().unwrap_or_default().to_string()
    };
    say(&mut runner, "variable size 50");
    assert!(run(&mut runner, "sound follow size all").contains("only the user"));
    say(&mut runner, "sound follow size all");
    let follow = runner.sound_follow();
    assert!(run(&mut runner, "undo").contains("only the user"));
    assert_eq!(runner.sound_follow(), follow);
    say(&mut runner, "undo");
    assert!(run(&mut runner, "redo").contains("only the user"));
    assert_eq!(runner.sound_follow(), None);

    for line in [
        "map cc:1:1 do sound follow size all",
        "add 1 sound follow off",
    ] {
        assert!(runner.command(line, 0).is_err(), "{line}");
    }
}

#[test]
fn what_is_set_right_after_following_ends_stays() {
    let loud = sine(125.0, 0.1);
    // As the lines of one batch, with no time to listen in between.
    for (end, other) in [
        ("sound follow off", 50.0),
        ("sound follow other all", 0.0),
        ("sound input off", 50.0),
    ] {
        let mut desk = follow_desk();
        desk.say("variable other 50");
        desk.say("sound follow size all");
        assert_eq!(after(&mut desk, &loud), 28.2);
        say(&mut desk.runner, end);
        assert_eq!((level(&desk, 0), level(&desk, 1)), (0.0, other), "{end}");
        say(&mut desk.runner, "variable size 50");
        desk.look();
        tick(&mut desk);
        tick(&mut desk);
        assert_eq!(level(&desk, 0), 50.0, "{end}");
    }
}

#[test]
fn the_state_tells_the_page_what_it_shows() {
    let mut desk = Desk::new(&["Mic"]);
    let sound = |desk: &Desk| desk.runner.view(desk.now_us()).unwrap()["sound"].clone();
    assert_eq!(
        sound(&desk),
        json!({
            "inputs": [{ "name": "Mic", "used": false, "missing": false, "problem": null }],
            "problem": null,
            "input": null,
            "heard": false,
            "beat": "normal",
            "follow": null,
            "own": cfg!(any(target_os = "macos", windows)),
        })
    );

    desk.say("variable size 50");
    desk.say("sound input Mic");
    desk.say("sound follow size low 18");
    desk.say("sound beat half");
    let state = sound(&desk);
    assert_eq!(state["input"], "Mic");
    assert_eq!(state["beat"], "half");
    assert_eq!(
        state["follow"],
        json!({ "variable": 1, "band": "low", "gain": 18 })
    );
    // An input that is open and gives only zeros is not heard.
    desk.hear(1, |_| 0.0, NOW);
    assert_eq!(sound(&desk)["heard"], false);
    desk.hear(1, sine(125.0, 0.1), NOW);
    assert_eq!(sound(&desk)["heard"], true);
    // Nor after a second of them.
    desk.hear(10, |_| 0.0, NOW);
    assert_eq!(sound(&desk)["heard"], false);

    desk.say("sound beat double");
    assert_eq!(sound(&desk)["beat"], "double");
    desk.hear(1, sine(125.0, 0.1), NOW);
    desk.say("sound input off");
    desk.say("sound follow off");
    let state = sound(&desk);
    assert_eq!(state["heard"], false);
    assert_eq!(state["follow"], json!(null));
    // Another input starts with the beat as it is.
    assert_eq!(state["beat"], "normal");
}
