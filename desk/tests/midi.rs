//! MIDI inputs, with made-up ones: no device and no `midir` is used.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lumora_desk::apps::{needs, Apps, Want};
use lumora_desk::clock::Reading;
use lumora_desk::controls::{check_input, Feed, Waiting};
use lumora_desk::midi::{
    read, Backend, Event, Events, Hub, Message, Port, State, View, Watcher, What, MAX_HELD,
    MAX_INPUTS, MAX_NAME, MAX_QUEUE,
};
use lumora_desk::runner::{Reply, Runner};
use lumora_engine::wire::{SpeedMaster, TempoSource, Timing};
use serde_json::json;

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

fn master(runner: &Runner) -> u16 {
    runner.look(0).unwrap().master
}

fn blackout(runner: &Runner) -> bool {
    runner.look(0).unwrap().blackout
}

/// A desk with made-up inputs, taken as the program takes them, and no page.
struct Desk {
    runner: Runner,
    fake: Fake,
    hub: Hub<Fake>,
    events: Events,
    waiting: Waiting,
    /// What was newly said to be wrong.
    said: Vec<String>,
}

impl Desk {
    fn new(show: &str, ports: &[(&str, &str)]) -> Desk {
        let fake = Fake::default();
        fake.plug(ports);
        let (hub, events) = Hub::new(fake.clone());
        Desk {
            runner: open_show(show),
            fake,
            hub,
            events,
            waiting: Waiting::default(),
            said: Vec::new(),
        }
    }

    fn mapped(ports: &[(&str, &str)]) -> Desk {
        let mut desk = Desk::new("[]", ports);
        for line in [
            "map cc:1:7 master",
            "map note:1:36 do blackout on",
            "map note:1:36 let go blackout off",
        ] {
            desk.say(line);
        }
        desk
    }

    fn say(&mut self, line: &str) -> String {
        let reply = say(&mut self.runner, line);
        self.look();
        reply
    }

    /// What the program does each time round.
    fn look(&mut self) {
        let (clock, lost) = (self.runner.midi_clock(), self.runner.midi_clock_lost());
        self.waiting.follow_clock(clock, lost);
        self.hub.set_wanted(self.runner.midi_wanted());
        self.hub.scan();
        let view = View {
            inputs: self.hub.inputs(),
            problem: self.hub.problem().map(String::from),
        };
        self.said.extend(self.runner.set_midi(view));
        assert_eq!(self.runner.let_go_midi(0), [""; 0]);
    }

    fn take_in(&mut self) {
        self.waiting.set_buttons(self.runner.midi_buttons());
        while let Some(event) = self.events.try_recv() {
            self.waiting.push(&event);
        }
    }

    fn work(&mut self) {
        self.take_in();
        while let Some(moved) = self.waiting.take() {
            self.runner.midi(&moved, 0).unwrap();
        }
    }

    fn send(&mut self, id: &str, bytes: &[u8]) {
        self.fake.send(id, bytes);
        self.work();
    }

    fn state(&self) -> serde_json::Value {
        self.runner.view(0).unwrap()["midi"].clone()
    }
}

#[test]
fn a_mapped_fader_and_button_work_without_a_page() {
    let mut desk = Desk::mapped(&[("1", "Pad")]);
    assert_eq!(desk.say("midi"), "Pad: not used");
    // Nothing comes from one that is not used.
    assert!(desk.fake.open().is_empty());
    assert_eq!(desk.say("midi Pad on"), "MIDI input Pad is used");
    assert_eq!(desk.say("midi"), "Pad: used");
    desk.send("1", &[0xb0, 7, 0]);
    assert_eq!(master(&desk.runner), 0);
    desk.send("1", &[0xb0, 7, 127]);
    assert_eq!(master(&desk.runner), u16::MAX);
    desk.send("1", &[0x90, 36, 100]);
    assert!(blackout(&desk.runner));
    desk.send("1", &[0x90, 36, 0]);
    assert!(!blackout(&desk.runner));
    desk.send("1", &[0x90, 36, 100]);
    desk.send("1", &[0x80, 36, 64]);
    assert!(!blackout(&desk.runner));
    let state = desk.state();
    assert_eq!(
        state["moved"],
        json!({ "input": "note:1:36", "from": "Pad" })
    );
    assert_eq!(
        state["inputs"],
        json!([{ "name": "Pad", "used": true, "missing": false, "problem": null }])
    );
}

#[test]
fn the_show_keeps_the_names_and_opens_them() {
    let mut desk = Desk::new("[]", &[("1", "Pad")]);
    assert!(!desk.runner.show().contains("\"midi\""));
    // A show from before has none, and is written the same.
    let before = desk.runner.show();
    assert_eq!(open_show(&before).show(), before);
    for name in ["Pad", "Keys  on stage off (2)"] {
        desk.say(&format!("midi {name} on"));
    }
    desk.runner.saved();
    let saved = desk.runner.show();
    assert!(saved.contains(r#""midi":["Keys on stage off (2)","Pad"]"#));
    let again = Desk::new(&saved, &[("1", "Pad")]);
    assert_eq!(again.runner.midi_chosen(), desk.runner.midi_chosen());
    assert!(again.runner.is_saved());
    assert!(Runner::load(PATCH, FIXTURES, PROFILE, r#"{"cues":[],"midi":[""]}"#, 0).is_err());

    // Choosing is an undo step, and so is leaving off.
    let reply = desk.say("midi Keys on stage off (2) off");
    assert_eq!(
        reply,
        "MIDI input Keys on stage off (2) is not used any more"
    );
    assert!(!desk.runner.is_saved());
    desk.say("undo");
    assert_eq!(desk.runner.midi_chosen().len(), 2);
    desk.say("undo");
    desk.say("undo");
    assert!(desk.runner.midi_chosen().is_empty());
    assert!(!desk.runner.show().contains("\"midi\""));
    desk.say("redo");
    assert_eq!(desk.runner.midi_chosen().len(), 1);
    assert!(desk.runner.command("midi on", 0).is_err());
    assert!(desk.runner.command("midi Pad", 0).is_err());
}

#[test]
fn an_input_that_comes_later_is_opened_and_one_missing_is_said_once() {
    let mut desk = Desk::mapped(&[]);
    let reply = desk.say("midi Pad on");
    assert_eq!(reply, "MIDI input Pad is used. It is not plugged in now");
    desk.look();
    desk.look();
    assert_eq!(desk.said, ["MIDI input Pad is missing"]);
    assert_eq!(desk.say("midi"), "Pad: used, missing");
    assert_eq!(desk.state()["inputs"][0]["missing"], json!(true));
    desk.say("blackout on");
    desk.say("blackout off");

    desk.fake.plug(&[("1", "Pad")]);
    desk.look();
    desk.send("1", &[0xb0, 7, 0]);
    assert_eq!(master(&desk.runner), 0);
    assert_eq!(desk.said.len(), 1);

    // Taken out while it holds a button, which is let go. The fader stays.
    desk.send("1", &[0x90, 36, 100]);
    desk.fake.plug(&[]);
    desk.look();
    desk.work();
    assert!(!blackout(&desk.runner));
    assert_eq!(master(&desk.runner), 0);
    desk.look();
    assert_eq!(desk.said.len(), 2);
}

#[test]
fn a_button_is_held_until_the_last_input_lets_go() {
    let mut desk = Desk::mapped(&[("1", "A"), ("2", "B")]);
    desk.say("midi A on");
    desk.say("midi B on");
    desk.send("1", &[0x90, 36, 100]);
    desk.send("2", &[0x90, 36, 100]);
    desk.send("1", &[0x80, 36, 0]);
    assert!(blackout(&desk.runner));
    desk.send("1", &[0x90, 36, 100]);
    // Neither is a fader moved by leaving an input off.
    desk.send("1", &[0xb0, 7, 64]);
    let level = master(&desk.runner);
    desk.say("midi A off");
    desk.work();
    assert!(blackout(&desk.runner));
    assert_eq!(master(&desk.runner), level);
    desk.say("midi B off");
    assert!(!blackout(&desk.runner));
    desk.work();
    assert!(!blackout(&desk.runner));

    // Undo takes the choice back, and also lets go.
    desk.say("undo");
    desk.send("2", &[0x90, 36, 100]);
    assert!(blackout(&desk.runner));
    desk.say("redo");
    assert!(!blackout(&desk.runner));
}

#[test]
fn a_flood_ends_at_the_last_value_and_no_press_is_left_out() {
    let mut desk = Desk::mapped(&[("1", "Pad")]);
    desk.say("midi Pad on");
    desk.say("map note:1:37 do master 30");
    for i in 0..500_u32 {
        desk.fake.send("1", &[0xb0, 7, (i % 128) as u8]);
        if i == 100 {
            desk.fake.send("1", &[0x90, 36, 100]);
            desk.fake.send("1", &[0x80, 36, 0]);
            desk.fake.send("1", &[0x90, 36, 100]);
        }
        // In lots, as the queue of the inputs is bounded.
        if i % 50 == 0 {
            desk.take_in();
        }
    }
    desk.fake.send("1", &[0xb0, 7, 0]);
    desk.take_in();
    // The fader once, and the button down, up and down.
    assert_eq!(desk.waiting.len(), 4);
    desk.work();
    assert_eq!(master(&desk.runner), 0);
    assert!(blackout(&desk.runner));
    assert_eq!(desk.events.dropped(), 0);
}

#[test]
fn another_show_drops_what_waits_but_not_a_release() {
    let mut desk = Desk::mapped(&[("1", "Pad")]);
    desk.say("midi Pad on");
    desk.send("1", &[0x90, 36, 100]);
    desk.fake.send("1", &[0xb0, 7, 0]);
    desk.fake.send("1", &[0x80, 36, 0]);
    desk.take_in();
    desk.waiting.clear();
    let next = open_show(&desk.runner.show());
    desk.runner.change_show(next, "next", 0).unwrap();
    desk.work();
    assert_eq!(master(&desk.runner), u16::MAX);
    // It can be pressed in the new show.
    desk.send("1", &[0x90, 36, 100]);
    assert!(blackout(&desk.runner));
}

/// The clock of an input at made-up times. They start now and go ahead, so that
/// no reading is too old.
struct Ticks {
    at: Instant,
    /// For the jitter, which is the same in each run of a test.
    seed: u32,
}

impl Ticks {
    fn new() -> Ticks {
        Ticks {
            at: Instant::now() + Duration::from_secs(1),
            seed: 1,
        }
    }

    /// From -1 to 1.
    fn any(&mut self) -> f64 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        f64::from(self.seed >> 16) / 32_767.5 - 1.0
    }

    fn put(waiting: &mut Waiting, message: Message, at: Instant) {
        waiting.push(&Event {
            input: "Pad".into(),
            at,
            what: What::Sent(message),
        });
    }

    /// This many clocks, each late by at most `jitter` seconds, as a message
    /// is never early, and every `late`th of them by 15 ms more. Returns the
    /// readings.
    fn run(
        &mut self,
        waiting: &mut Waiting,
        bpm: f64,
        clocks: u32,
        jitter: f64,
        late: Option<u32>,
    ) -> Vec<Reading> {
        let mut all = Vec::new();
        for i in 1..=clocks {
            self.at += Duration::from_secs_f64(60.0 / bpm / 24.0);
            let mut off = jitter * (self.any() + 1.0) / 2.0;
            if late.is_some_and(|late| i % late == 0) {
                off += 0.015;
            }
            let at = self.at + Duration::from_secs_f64(off);
            Ticks::put(waiting, Message::Clock, at);
            all.extend(waiting.take_clock());
        }
        all
    }
}

fn following() -> Waiting {
    let mut waiting = Waiting::default();
    waiting.follow_clock(Some("Pad"), false);
    waiting
}

#[track_caller]
fn near(readings: &[Reading], bpm: f64) {
    assert!(!readings.is_empty());
    for read in readings {
        assert!((read.tempo - bpm).abs() <= 0.2, "{} for {bpm}", read.tempo);
    }
}

#[test]
fn the_tempo_of_a_clock_is_found_through_jitter_and_late_clocks() {
    let mut waiting = following();
    let mut ticks = Ticks::new();
    let steady = ticks.run(&mut waiting, 128.0, 24 * 60, 0.002, None);
    // About four a second, for 28 seconds.
    assert!((90..=115).contains(&steady.len()), "{}", steady.len());
    near(&steady, 128.0);
    // All of the last two beats are new after a second.
    let changed = ticks.run(&mut waiting, 140.0, 24 * 10, 0.002, None);
    near(&changed[6..], 140.0);
    near(
        &ticks.run(&mut waiting, 140.0, 24 * 10, 0.002, Some(31)),
        140.0,
    );
    for bpm in [20.0, 300.0] {
        let mut waiting = following();
        near(&Ticks::new().run(&mut waiting, bpm, 24 * 8, 0.0, None), bpm);
    }
    // Held up and then all at once, it says nothing.
    let mut waiting = following();
    let at = Instant::now();
    for _ in 0..60 {
        Ticks::put(&mut waiting, Message::Clock, at);
    }
    assert_eq!(waiting.take_clock(), None);
}

#[test]
fn start_continue_stop_and_song_position_give_the_place() {
    let mut waiting = following();
    let mut ticks = Ticks::new();
    let all = ticks.run(&mut waiting, 120.0, 48, 0.0, None);
    // Before a start, only the beats are known.
    assert_eq!((all[0].within, all[0].beat), (1, 1.0));

    Ticks::put(&mut waiting, Message::Start, ticks.at);
    let read = ticks.run(&mut waiting, 120.0, 1, 0.0, None)[0];
    assert_eq!((read.within, read.beat), (4, 0.0));
    assert!(read.at.saturating_duration_since(ticks.at) < Duration::from_millis(1));

    Ticks::put(&mut waiting, Message::Stop, ticks.at);
    assert_eq!(ticks.run(&mut waiting, 90.0, 96, 0.0, None), []);
    // In sixteenths: beat 4. It does not start by itself.
    Ticks::put(&mut waiting, Message::SongPosition(16), ticks.at);
    assert_eq!(ticks.run(&mut waiting, 90.0, 96, 0.0, None), []);
    Ticks::put(&mut waiting, Message::Continue, ticks.at);
    let read = ticks.run(&mut waiting, 90.0, 1, 0.0, None)[0];
    assert_eq!((read.within, read.beat), (4, 4.0));
    // The clocks while stopped told the tempo.
    near(&[read], 90.0);

    // After a pause the old times say nothing.
    ticks.at += Duration::from_secs(5);
    let after = ticks.run(&mut waiting, 100.0, 24, 0.0, None);
    assert_eq!(after, []);
    near(&ticks.run(&mut waiting, 100.0, 48, 0.0, None), 100.0);

    // Continue alone does not tell the bar.
    let mut waiting = following();
    Ticks::put(&mut waiting, Message::Continue, ticks.at);
    assert_eq!(ticks.run(&mut waiting, 100.0, 25, 0.0, None)[0].within, 1);
}

#[test]
fn only_the_clock_of_the_chosen_input_is_read() {
    let mut waiting = Waiting::default();
    let mut ticks = Ticks::new();
    assert_eq!(ticks.run(&mut waiting, 120.0, 96, 0.0, None), []);
    waiting.follow_clock(Some("Other"), false);
    assert_eq!(ticks.run(&mut waiting, 120.0, 96, 0.0, None), []);
    assert!(waiting.is_empty());
}

fn speed_one(desk: &Desk, now_us: i64) -> SpeedMaster {
    desk.runner.look(now_us).unwrap().speed_masters[0]
}

#[test]
fn a_clock_and_a_controller_on_the_same_input_until_it_is_lost() {
    let mut desk = Desk::mapped(&[("1", "Pad")]);
    desk.say("speedmaster 1 sync midi");
    assert_eq!(desk.say("midi clock Pad"), "the MIDI clock is from Pad");
    assert_eq!(desk.say("midi"), "Pad: not used, clock");
    assert_eq!(desk.fake.open(), ["1"]);
    // Only the clock is read of one that is not used for controls.
    desk.send("1", &[0xb0, 7, 0]);
    assert_eq!(master(&desk.runner), u16::MAX);
    desk.say("midi Pad on");
    assert_eq!(desk.say("midi"), "Pad: used, clock");

    let mut ticks = Ticks::new();
    let mut tempo = |desk: &mut Desk| {
        for read in ticks.run(&mut desk.waiting, 128.0, 72, 0.001, None) {
            desk.runner.clock_sync(read, 0).unwrap();
            desk.send("1", &[0xb0, 7, 0]);
        }
    };
    tempo(&mut desk);
    assert_eq!(master(&desk.runner), 0);
    let one = speed_one(&desk, 0);
    assert_eq!((one.source, one.lost), (TempoSource::Midi, false));
    assert!(one.tempo.abs_diff(12_800) <= 20, "{}", one.tempo);

    // The page sends it too, and the two must not take turns.
    let page = Timing {
        source: TempoSource::Midi,
        tempo: 9000,
        beat: 0.0,
        within: 1,
        ago_us: 0,
    };
    let refused = desk.runner.sync(page, 0).unwrap_err();
    assert!(refused.contains("midi clock off"), "{refused}");
    assert_eq!(speed_one(&desk, 0).tempo, one.tempo);
    // Stopped there, nothing more is sent, and it is lost after 2 s.
    desk.send("1", &[0xfc]);
    desk.send("1", &[0xf8]);
    assert_eq!(desk.waiting.take_clock(), None);
    let stopped = speed_one(&desk, 2_100_000);
    assert_eq!((stopped.lost, stopped.tempo), (true, one.tempo));
    desk.send("1", &[0xfa]);

    // Leaving off the controls keeps the clock.
    desk.say("midi Pad off");
    tempo(&mut desk);
    assert_eq!(desk.fake.open(), ["1"]);
    let last = speed_one(&desk, 0).tempo;

    desk.fake.plug(&[]);
    desk.look();
    desk.look();
    assert!(desk.runner.midi_clock_lost());
    assert_eq!(desk.said, ["MIDI input Pad is missing"]);
    assert_eq!(desk.state()["clock"], json!("Pad"));
    assert_eq!(desk.state()["inputs"][0]["missing"], json!(true));
    let lost = speed_one(&desk, 2_100_000);
    assert_eq!((lost.lost, lost.tempo), (true, last));

    // Without a choice, the page may send it again.
    assert_eq!(
        desk.say("midi clock off"),
        "no MIDI input is used for the clock"
    );
    desk.runner.sync(page, 2_100_000).unwrap();
    assert_eq!(speed_one(&desk, 2_100_000).tempo, 9000);
}

#[test]
fn a_reading_that_cannot_be_used_is_not_sent() {
    let mut desk = Desk::new("[]", &[]);
    desk.say("speedmaster 1 sync midi");
    let read = |tempo, ago| Reading {
        tempo,
        beat: 0.0,
        within: 1,
        at: Instant::now() - Duration::from_millis(ago),
    };
    // No input is chosen.
    desk.runner.clock_sync(read(100.0, 0), 0).unwrap();
    desk.say("midi clock Pad");
    desk.runner.clock_sync(read(100.0, 1500), 0).unwrap();
    assert!(speed_one(&desk, 0).lost);
    for tempo in [19.0, 310.0] {
        assert!(desk.runner.clock_sync(read(tempo, 0), 0).is_err());
    }
    desk.runner.clock_sync(read(301.0, 0), 0).unwrap();
    assert_eq!(speed_one(&desk, 0).tempo, 30_000);
}

#[test]
fn the_show_keeps_the_input_of_the_clock() {
    let mut desk = Desk::new("[]", &[("1", "Pad")]);
    assert!(!desk.runner.show().contains("midi_clock"));
    let reply = desk.say("midi clock Keys  on stage");
    assert_eq!(
        reply,
        "the MIDI clock is from Keys on stage. It is not plugged in now"
    );
    let saved = desk.runner.show();
    assert!(saved.contains(r#""midi_clock":"Keys on stage""#));
    assert_eq!(open_show(&saved).midi_clock(), Some("Keys on stage"));
    assert!(Runner::load(
        PATCH,
        FIXTURES,
        PROFILE,
        r#"{"cues":[],"midi_clock":""}"#,
        0
    )
    .is_err());
    desk.say("undo");
    assert_eq!(desk.runner.midi_clock(), None);
    desk.say("redo");
    assert_eq!(desk.runner.midi_clock(), Some("Keys on stage"));
    desk.say("midi clock off");
    assert!(desk.runner.midi_wanted().is_empty());
    assert!(desk.runner.command("midi clock", 0).is_err());

    // Inputs with such names.
    desk.say("midi clock on");
    assert_eq!(desk.runner.midi_chosen(), &wanted(&["clock"]));
    desk.say("midi clock clock");
    assert_eq!(desk.runner.midi_clock(), Some("clock"));
    desk.say("midi clock off");
    assert_eq!(desk.runner.midi_clock(), None);
    assert_eq!(desk.runner.midi_chosen(), &wanted(&["clock"]));
    assert_eq!(
        desk.say("midi clock off"),
        "MIDI input clock is not used any more"
    );
    assert!(desk.runner.midi_wanted().is_empty());
}

#[test]
fn the_clock_comes_through_the_queue_with_its_times() {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad")]);
    let backend = fake.clone();
    let (watcher, events) = Watcher::start(Duration::from_millis(20), move || backend).unwrap();
    let (wake, woken) = std::sync::mpsc::channel();
    let feed = Feed::start(events, move || {
        let _ = wake.send(());
    })
    .unwrap();
    feed.waiting().follow_clock(Some("Pad"), false);
    watcher.set_wanted(wanted(&["Pad"]));
    let started = Instant::now();
    while fake.open().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20), "not open");
        std::thread::sleep(Duration::from_millis(10));
    }
    let first = Instant::now();
    for _ in 0..30 {
        fake.send("1", &[0xf8]);
        std::thread::sleep(Duration::from_millis(10));
    }
    woken.recv_timeout(Duration::from_secs(20)).unwrap();
    let read = feed.waiting().take_clock().unwrap();
    // At least 10 ms apart, so at most 250 BPM.
    assert!(read.tempo > 20.0 && read.tempo <= 251.0, "{}", read.tempo);
    assert!(read.at > first && read.at < Instant::now());
}

#[test]
fn only_the_user_chooses_inputs() {
    for line in [
        "midi Pad on",
        "midi Pad off",
        "midi clock Pad",
        "midi clock off",
        "add 1 midi clock Pad",
        "add 1 midi Pad on",
        "key F1 midi Pad on",
        "song 1 do midi Pad on",
        "map cc:1:1 do midi Pad on",
    ] {
        assert!(needs(line).is_err(), "{line}");
    }
    assert!(needs("midi").is_ok());

    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("midi apps");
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
    assert!(run(&mut runner, "midi Pad on").contains("only the user"));
    assert!(runner.midi_chosen().is_empty());
    // Also not by taking back what the user chose, or bringing it back.
    say(&mut runner, "midi Pad on");
    assert!(run(&mut runner, "undo").contains("only the user"));
    assert_eq!(runner.midi_chosen(), &wanted(&["Pad"]));
    say(&mut runner, "undo");
    assert!(run(&mut runner, "redo").contains("only the user"));
    assert!(runner.midi_chosen().is_empty());
    assert!(run(&mut runner, "midi clock Pad").contains("only the user"));
    say(&mut runner, "midi clock Pad");
    assert!(run(&mut runner, "undo").contains("only the user"));
    assert_eq!(runner.midi_clock(), Some("Pad"));
    say(&mut runner, "undo");
    assert!(run(&mut runner, "redo").contains("only the user"));
    assert_eq!(runner.midi_clock(), None);

    assert!(runner.command("map cc:1:1 do midi clock Pad", 0).is_err());

    for line in ["map cc:1:1 do midi Pad on", "record"] {
        let done = runner.command(line, 0);
        assert_eq!(done.is_err(), line.starts_with("map"), "{line}");
    }
    say(&mut runner, "midi Pad on");
    say(&mut runner, "blackout on");
    say(&mut runner, "macro Dark");
    assert!(!runner.show().contains("midi Pad on"));
    assert!(runner.command("add 1 midi Pad off", 0).is_err());
    // A show file edited by hand does not get round it.
    let show = runner.show().replace("blackout on", "midi Pad off");
    let mut edited = open_show(&show);
    assert!(edited.command("run 1", 0).is_err());
    assert_eq!(edited.midi_chosen(), &wanted(&["Pad"]));
}

#[test]
fn what_comes_wakes_and_waits_to_be_done() {
    let fake = Fake::default();
    fake.plug(&[("1", "Pad")]);
    let backend = fake.clone();
    let (watcher, events) = Watcher::start(Duration::from_millis(20), move || backend).unwrap();
    let (wake, woken) = std::sync::mpsc::channel();
    let feed = Feed::start(events, move || {
        let _ = wake.send(());
    })
    .unwrap();
    watcher.set_wanted(wanted(&["Pad"]));
    let started = Instant::now();
    while fake.open().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20), "not open");
        std::thread::sleep(Duration::from_millis(10));
    }
    fake.send("1", &[0xb0, 7, 127]);
    woken.recv_timeout(Duration::from_secs(20)).unwrap();
    let moved = feed.waiting().take().unwrap();
    assert_eq!((&*moved.from, moved.value), ("Pad", Some(1.0)));
    drop(watcher);
    // It ends also when nothing can send any more.
    drop(feed);
}

#[cfg(unix)]
mod common;

/// The program itself, without `--ui`, on a system without MIDI.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn the_program_keeps_the_choice_and_says_once_that_there_is_no_midi() {
    let stage = common::Stage::new("midi program");
    let quit = |mut desk: common::Desk| {
        desk.say("q\n");
        assert!(desk.child.wait().unwrap().success());
        let rest = desk.lines.by_ref().map(Result::unwrap);
        rest.collect::<Vec<_>>().join("\n")
    };
    let mut desk = common::Desk::open(stage.play("a.json", &[]));
    desk.say("midi Pad on\n");
    desk.until("there is no MIDI");
    desk.say("midi\n");
    desk.until("Pad: used, missing");
    desk.say("save\n");
    desk.until("saved ");
    assert!(!quit(desk).contains("there is no MIDI"));
    // Opened with the show, and said without being asked.
    let mut desk = common::Desk::open(stage.play("a.json", &[]));
    desk.until("there is no MIDI");
    assert!(!quit(desk).contains("there is no MIDI"));
}
