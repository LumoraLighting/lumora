//! MIDI inputs, with made-up ones: no device and no `midir` is used.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lumora_desk::controls::check_input;
use lumora_desk::midi::{
    read, Backend, Event, Events, Hub, Message, Port, State, Watcher, What, MAX_HELD, MAX_INPUTS,
    MAX_NAME, MAX_QUEUE,
};

type Callback = lumora_desk::midi::Came;

/// The made-up system, which the test keeps a hold of.
#[derive(Default)]
struct System {
    ports: Vec<Port>,
    /// The callbacks of the open inputs, by id.
    open: BTreeMap<String, Shared>,
    /// Those of closed ones, which a driver may still call.
    late: Vec<Shared>,
    /// What was closed, and whether it was said to be gone.
    closed: Vec<(String, bool)>,
    opens: usize,
    refuse: bool,
    broken: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<System>>);

struct Connection(Fake, String);

impl Drop for Connection {
    fn drop(&mut self) {
        let mut system = self.0 .0.lock().unwrap();
        let callback = system.open.remove(&self.1);
        system.late.extend(callback);
    }
}

type Shared = Arc<Mutex<Callback>>;

impl Fake {
    /// The ids and names of what is plugged in.
    fn plug(&self, ports: &[(&str, &str)]) {
        let ports = ports.iter().map(|&(id, name)| Port {
            id: id.into(),
            name: name.into(),
        });
        self.0.lock().unwrap().ports = ports.collect();
    }

    fn send(&self, id: &str, bytes: &[u8]) {
        let callback = self.callback(id);
        (callback.lock().unwrap())(bytes);
    }

    fn callback(&self, id: &str) -> Shared {
        self.0
            .lock()
            .unwrap()
            .open
            .get(id)
            .expect("not open")
            .clone()
    }

    fn open(&self) -> Vec<String> {
        self.0.lock().unwrap().open.keys().cloned().collect()
    }
}

impl Backend for Fake {
    type Connection = Connection;

    fn list(&mut self) -> Result<Vec<Port>, String> {
        let system = self.0.lock().unwrap();
        match system.broken {
            true => Err("broken".into()),
            false => Ok(system.ports.clone()),
        }
    }

    fn open(&mut self, at: usize, came: Callback) -> Result<Connection, String> {
        let mut system = self.0.lock().unwrap();
        if system.refuse {
            return Err("in use".into());
        }
        let id = system.ports[at].id.clone();
        system.open.insert(id.clone(), Arc::new(Mutex::new(came)));
        system.opens += 1;
        Ok(Connection(self.clone(), id))
    }

    fn close(&mut self, connection: Connection, gone: bool) {
        let closed = (connection.1.clone(), gone);
        self.0.lock().unwrap().closed.push(closed);
    }
}

fn wanted(labels: &[&str]) -> BTreeSet<String> {
    labels.iter().map(|&l| l.into()).collect()
}

/// One input that is plugged in, wanted and open.
fn pad() -> (Fake, Hub<Fake>, Events) {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad")]);
    let (mut hub, events) = Hub::new(fake.clone());
    hub.set_wanted(wanted(&["Pad"]));
    hub.scan();
    (fake, hub, events)
}

fn all(events: &Events) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv()).collect()
}

fn whats(events: &Events) -> Vec<What> {
    all(events).into_iter().map(|e| e.what).collect()
}

fn states(hub: &Hub<Fake>) -> Vec<(String, State)> {
    hub.inputs()
        .into_iter()
        .map(|i| (i.label, i.state))
        .collect()
}

fn on(note: u8) -> Message {
    Message::NoteOn {
        channel: 1,
        note,
        velocity: 100,
    }
}

fn off(note: u8) -> Message {
    Message::NoteOff { channel: 1, note }
}

fn cc(number: u8, value: u8) -> Message {
    Message::ControlChange {
        channel: 1,
        number,
        value,
    }
}

#[test]
fn each_message_is_read() {
    for (bytes, message) in [
        (&[0x90, 36, 100][..], on(36)),
        (&[0x80, 36, 64], off(36)),
        (&[0x90, 36, 0], off(36)),
        (
            &[0x9f, 127, 1],
            Message::NoteOn {
                channel: 16,
                note: 127,
                velocity: 1,
            },
        ),
        (&[0xb0, 7, 127], cc(7, 127)),
        (&[0xf8], Message::Clock),
        (&[0xfa], Message::Start),
        (&[0xfb], Message::Continue),
        (&[0xfc], Message::Stop),
        (&[0xf2, 0, 0], Message::SongPosition(0)),
        (&[0xf2, 1, 2], Message::SongPosition(257)),
        (&[0xf2, 127, 127], Message::SongPosition(16383)),
    ] {
        assert_eq!(read(bytes), Some(message), "{bytes:?}");
    }
}

#[test]
fn what_is_not_taken_or_malformed_is_left_out() {
    for bytes in [
        &[][..],
        &[0x90],
        &[0x90, 36],
        &[0x90, 36, 100, 0],
        &[0x90, 0x80, 1],
        &[0xb0, 1, 0xf8],
        &[36, 100],
        &[0xa0, 1, 2],
        &[0xc0, 1],
        &[0xd0, 1],
        &[0xe0, 1, 2],
        &[0xf0, 1, 0xf7],
        &[0xf1, 1],
        &[0xf2, 1],
        &[0xf3, 1],
        &[0xf8, 0],
        &[0xfe],
        &[0xff],
    ] {
        assert_eq!(read(bytes), None, "{bytes:?}");
    }
}

#[test]
fn inputs_fit_the_controls() {
    for status in 0x80..=0xbf_u8 {
        for number in 0..128 {
            if let Some(input) = read(&[status, number, 1]).and_then(|m| m.input()) {
                check_input(&input).unwrap();
            }
        }
    }
    assert_eq!(on(36).input().as_deref(), Some("note:1:36"));
    assert_eq!(cc(7, 0).input().as_deref(), Some("cc:1:7"));
    assert_eq!(Message::Clock.input(), None);
}

#[test]
fn random_bytes_never_panic() {
    let (fake, _hub, events) = pad();
    let mut seed = 1_u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize
    };
    for _ in 0..200_000 {
        let length = next() % 6;
        let bytes: Vec<u8> = (0..length).map(|_| next() as u8).collect();
        fake.send("1", &bytes);
        if let Some(input) = read(&bytes).and_then(|m| m.input()) {
            check_input(&input).unwrap();
        }
    }
    all(&events);
}

#[test]
fn what_comes_has_the_input_and_the_time() {
    let (fake, _hub, events) = pad();
    let before = Instant::now();
    fake.send("1", &[0x90, 36, 100]);
    fake.send("1", &[0xfe]);
    fake.send("1", &[0xf8]);
    let came = all(&events);
    assert_eq!(came.len(), 2);
    assert_eq!(&*came[0].input, "Pad");
    assert_eq!(came[0].what, What::Sent(on(36)));
    assert_eq!(came[1].what, What::Sent(Message::Clock));
    assert!(before <= came[0].at && came[0].at <= came[1].at);
}

#[test]
fn only_what_is_wanted_is_open() {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad"), ("2", "Keys")]);
    let (mut hub, _events) = Hub::new(fake.clone());
    hub.scan();
    assert_eq!(fake.open(), [""; 0]);
    assert_eq!(
        states(&hub),
        [
            ("Keys".into(), State::Closed),
            ("Pad".into(), State::Closed)
        ]
    );
    hub.set_wanted(wanted(&["Keys", "Desk"]));
    hub.scan();
    hub.scan();
    assert_eq!(fake.open(), ["2"]);
    assert_eq!(fake.0.lock().unwrap().opens, 1);
    assert_eq!(
        states(&hub),
        [
            ("Desk".into(), State::Missing),
            ("Keys".into(), State::Open),
            ("Pad".into(), State::Closed)
        ]
    );
    hub.set_wanted(wanted(&[]));
    hub.scan();
    assert_eq!(fake.open(), [""; 0]);
    assert_eq!(fake.0.lock().unwrap().closed, [("2".into(), false)]);
}

#[test]
fn one_is_plugged_in_taken_out_and_back() {
    let fake = Fake::default();
    let (mut hub, events) = Hub::new(fake.clone());
    hub.set_wanted(wanted(&["Pad"]));
    hub.scan();
    assert_eq!(states(&hub), [("Pad".into(), State::Missing)]);
    fake.plug(&[("1", "Pad")]);
    hub.scan();
    assert_eq!(states(&hub), [("Pad".into(), State::Open)]);
    fake.send("1", &[0x90, 36, 100]);
    fake.send("1", &[0x90, 37, 100]);
    fake.send("1", &[0x80, 37, 0]);
    fake.send("1", &[0xb0, 7, 127]);
    assert_eq!(whats(&events).len(), 4);

    fake.plug(&[]);
    hub.scan();
    assert_eq!(states(&hub), [("Pad".into(), State::Missing)]);
    assert_eq!(fake.open(), [""; 0]);
    // What it held is let go, and not what was let go already.
    assert_eq!(
        whats(&events),
        [What::LetGo(off(36)), What::LetGo(cc(7, 0))]
    );

    // With another id, as in another socket.
    fake.plug(&[("9", "Pad")]);
    hub.scan();
    assert_eq!(states(&hub), [("Pad".into(), State::Open)]);
    assert_eq!(fake.open(), ["9"]);
    assert_eq!(whats(&events), []);
}

#[test]
fn one_with_another_id_is_opened_again() {
    let (fake, mut hub, events) = pad();
    fake.send("1", &[0x90, 36, 100]);
    // Taken out and put back between two looks.
    fake.plug(&[("9", "Pad")]);
    hub.scan();
    assert_eq!(fake.open(), ["9"]);
    assert_eq!(fake.0.lock().unwrap().closed, [("1".into(), true)]);
    assert_eq!(states(&hub), [("Pad".into(), State::Open)]);
    assert_eq!(whats(&events), [What::Sent(on(36)), What::LetGo(off(36))]);
    fake.send("9", &[0xf8]);
    assert_eq!(whats(&events), [What::Sent(Message::Clock)]);
}

#[test]
fn nothing_is_taken_from_one_that_is_closed() {
    let (fake, mut hub, events) = pad();
    let late = fake.callback("1");
    hub.set_wanted(wanted(&[]));
    hub.scan();
    for bytes in [&[0x90, 36, 100][..], &[0xb0, 7, 127], &[0xf8]] {
        (late.lock().unwrap())(bytes);
    }
    assert_eq!(whats(&events), []);
}

#[test]
fn a_press_that_comes_while_it_closes_is_let_go() {
    for _ in 0..200 {
        let (fake, mut hub, events) = pad();
        let callback = fake.callback("1");
        let started = Arc::new(std::sync::Barrier::new(2));
        let start = started.clone();
        let presses = std::thread::spawn(move || {
            start.wait();
            for note in 0..128 {
                (callback.lock().unwrap())(&[0x90, note, 100]);
            }
        });
        started.wait();
        hub.set_wanted(wanted(&[]));
        hub.scan();
        presses.join().unwrap();
        let mut down = BTreeSet::new();
        for what in whats(&events) {
            match what {
                What::Sent(Message::NoteOn { note, .. }) => assert!(down.insert(note)),
                What::LetGo(Message::NoteOff { note, .. }) => assert!(down.remove(&note)),
                what => panic!("{what:?}"),
            }
        }
        assert_eq!(down, BTreeSet::new());
    }
}

#[test]
fn one_that_cannot_be_opened_is_tried_again() {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad")]);
    fake.0.lock().unwrap().refuse = true;
    let (mut hub, _events) = Hub::new(fake.clone());
    hub.set_wanted(wanted(&["Pad"]));
    hub.scan();
    assert_eq!(
        states(&hub),
        [("Pad".into(), State::Failed("in use".into()))]
    );
    fake.0.lock().unwrap().refuse = false;
    hub.scan();
    assert_eq!(states(&hub), [("Pad".into(), State::Open)]);
}

#[test]
fn a_listing_that_fails_gives_no_inputs() {
    let (fake, mut hub, events) = pad();
    fake.send("1", &[0x90, 36, 100]);
    fake.0.lock().unwrap().broken = true;
    hub.scan();
    assert_eq!(hub.problem(), Some("broken"));
    assert_eq!(hub.inputs(), []);
    assert_eq!(whats(&events), [What::Sent(on(36)), What::LetGo(off(36))]);
    fake.0.lock().unwrap().broken = false;
    hub.scan();
    assert_eq!(hub.problem(), None);
    assert_eq!(states(&hub), [("Pad".into(), State::Open)]);
}

#[test]
fn two_with_the_same_name_get_a_number_each() {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad"), ("2", "Pad")]);
    let (mut hub, events) = Hub::new(fake.clone());
    hub.set_wanted(wanted(&["Pad", "Pad (2)"]));
    hub.scan();
    let numbers: Vec<_> = hub.inputs().iter().map(|i| i.number).collect();
    assert_eq!(numbers, [1, 2]);
    fake.send("2", &[0xf8]);
    assert_eq!(&*all(&events)[0].input, "Pad (2)");

    // The one that stays keeps its number, also when listed first.
    fake.plug(&[("2", "Pad")]);
    hub.scan();
    assert_eq!(
        states(&hub),
        [
            ("Pad".into(), State::Missing),
            ("Pad (2)".into(), State::Open)
        ]
    );
    fake.plug(&[("2", "Pad"), ("1", "Pad")]);
    hub.scan();
    fake.send("1", &[0xf8]);
    fake.send("2", &[0xf8]);
    let from: Vec<_> = all(&events).into_iter().map(|e| e.input).collect();
    assert_eq!(from, ["Pad".into(), "Pad (2)".into()]);
}

#[test]
fn a_device_with_a_number_in_its_name_is_not_mixed_up() {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad (2)"), ("2", "Pad"), ("3", "Pad")]);
    let (mut hub, _events) = Hub::new(fake);
    hub.scan();
    let labels: Vec<_> = hub.inputs().into_iter().map(|i| i.label).collect();
    assert_eq!(labels, ["Pad", "Pad (2)", "Pad (3)"]);
}

#[test]
fn a_name_is_made_safe() {
    let fake = Fake::default();
    let long = "x".repeat(1000);
    fake.plug(&[
        ("1", " a\n\u{1b}[2J\u{202e}b\0 "),
        ("2", &long),
        ("3", "\t"),
    ]);
    let (mut hub, _events) = Hub::new(fake);
    hub.scan();
    let names: Vec<_> = hub.inputs().into_iter().map(|i| i.name).collect();
    assert_eq!(names, ["MIDI input", "a [2Jb", &long[..MAX_NAME]]);
}

#[test]
fn names_that_keep_changing_do_not_pile_up() {
    let fake = Fake::default();
    let (mut hub, _events) = Hub::new(fake.clone());
    for n in 0..3 * MAX_INPUTS {
        fake.plug(&[("1", &format!("Port {n}"))]);
        hub.scan();
    }
    assert_eq!(hub.inputs().len(), MAX_INPUTS);
}

#[test]
fn a_flood_is_bounded_and_leaves_nothing_pressed() {
    let (fake, mut hub, events) = pad();
    let started = Instant::now();
    // Nothing reads. Every note is pressed and let go, over and over.
    for round in 0..100_u32 {
        for note in 0..128 {
            fake.send("1", &[0xf8]);
            fake.send("1", &[0x90, note, 100]);
            if round < 99 || note % 2 == 0 {
                fake.send("1", &[0x80, note, 0]);
            }
        }
    }
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(events.dropped() > 0);
    fake.plug(&[]);
    hub.scan();
    let came = whats(&events);
    assert!(came.len() <= MAX_QUEUE + MAX_HELD);
    let mut down = BTreeSet::new();
    for what in came {
        match what {
            What::Sent(Message::NoteOn { note, .. }) => {
                down.insert(note);
            }
            What::Sent(Message::NoteOff { note, .. })
            | What::LetGo(Message::NoteOff { note, .. }) => {
                down.remove(&note);
            }
            _ => {}
        }
    }
    assert_eq!(down, BTreeSet::new());
}

#[test]
fn a_release_is_taken_when_the_queue_is_full() {
    let (fake, _hub, events) = pad();
    fake.send("1", &[0x90, 36, 100]);
    fake.send("1", &[0xb0, 7, 127]);
    for _ in 0..2 * MAX_QUEUE {
        fake.send("1", &[0xf8]);
    }
    fake.send("1", &[0x90, 37, 100]);
    fake.send("1", &[0x80, 36, 0]);
    fake.send("1", &[0xb0, 7, 0]);
    let came = whats(&events);
    assert_eq!(came.len(), MAX_QUEUE + 2);
    assert_eq!(
        came[MAX_QUEUE..],
        [What::Sent(off(36)), What::Sent(cc(7, 0))]
    );
    assert!(!came.contains(&What::Sent(on(37))));
    // And there is room again.
    fake.send("1", &[0x90, 37, 100]);
    assert_eq!(whats(&events), [What::Sent(on(37))]);
}

#[test]
fn the_places_for_releases_are_bounded_and_come_back() {
    let (fake, _hub, events) = pad();
    // All of 16 channels of notes and controls is more than there are places.
    let press = |events: &Events| {
        let mut taken = 0;
        for status in (0x90..=0x9f).chain(0xb0..=0xbf) {
            for number in 0..128 {
                fake.send("1", &[status, number, 127]);
                taken += all(events).len();
            }
        }
        taken
    };
    assert_eq!(press(&events), MAX_HELD);
    for status in (0x80..=0x8f).chain(0xb0..=0xbf) {
        for number in 0..128 {
            fake.send("1", &[status, number, 0]);
            all(&events);
        }
    }
    assert_eq!(press(&events), MAX_HELD);
}

#[test]
fn the_watcher_looks_by_itself() {
    let fake = Fake::default();
    let backend = fake.clone();
    let every = Duration::from_millis(20);
    let (watcher, events) = Watcher::start(every, move || backend).unwrap();
    watcher.set_wanted(wanted(&["Pad"]));
    let soon = |done: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(20), "it did not");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let is = |state: State| watcher.view().inputs.iter().any(|i| i.state == state);
    // The look that the order made is over, so only the next can find it.
    soon(&|| is(State::Missing));
    fake.plug(&[("1", "Pad")]);
    soon(&|| is(State::Open));
    fake.send("1", &[0xfa]);
    let came = events.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(came.what, What::Sent(Message::Start));
    drop(watcher);
    assert_eq!(fake.open(), [""; 0]);
}

#[cfg(not(any(target_os = "macos", windows)))]
#[test]
fn other_systems_have_no_midi() {
    let (mut hub, _events) = Hub::new(lumora_desk::midi::Computer);
    hub.set_wanted(wanted(&["Pad"]));
    hub.scan();
    assert_eq!(hub.inputs(), []);
    assert!(hub.problem().unwrap().contains("no MIDI"));
}
