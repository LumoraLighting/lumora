//! Sound inputs, with made-up ones: no device and no `cpal` is used.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use lumora_desk::sound::{
    Backend, Block, Came, Data, Failed, Format, Hub, Input, Samples, State, Watcher, MAX_BLOCKS,
    MAX_INPUTS, MAX_NAME, MAX_SAMPLES,
};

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
