use lumora_desk::msc::{go, read, Command, Output, ALL};
use lumora_desk::runner::Runner;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATCH: &str = include_str!("../../rigs/iforte-ltx-24/patch.json");
const FIXTURES: &str = include_str!("../../rigs/iforte-ltx-24/fixtures.json");
const PROFILE: &str = include_str!("../../profiles/robe-iforte-ltx-mode-1.json");

#[test]
fn show_control_frames() {
    for device in [0, 12, ALL] {
        let bytes = go(device, "15.1", Some("2")).unwrap();
        let heard = read(&bytes).unwrap();
        assert_eq!(heard.device, device);
        assert_eq!(heard.command, Command::Go);
        assert_eq!(heard.cue.unwrap().as_str(), "15.1");
        assert_eq!(heard.list.unwrap().as_str(), "2");
    }
    for (number, command) in [
        (1, Command::Go),
        (2, Command::Stop),
        (3, Command::Resume),
        (5, Command::Load),
    ] {
        let bytes = [0xf0, 0x7f, 3, 2, ALL, number, b'1', 0xf7];
        assert_eq!(read(&bytes).unwrap().command, command);
    }
    for bad in [
        vec![0xf0, 0x7f, 128, 2, 1, 1, 0xf7],
        vec![0xf0, 0x7f, 1, 2, 2, 1, 0xf7],
        vec![0xf0, 0x7f, 1, 2, 1, 4, 0xf7],
        vec![0xf0, 0x7f, 1, 2, 1, 1, b'1', b'.', 0xf7],
        vec![0xf0, 0x7f, 1, 2, 1, 5, 0xf7],
        vec![0xf0, 0x7f, 1, 2, 1, 1, b'1', 0, b'2', 0, b'3', 0xf7],
        vec![0xf0, 0x7f, 1, 2, 1, 1],
    ] {
        assert!(read(&bad).is_none(), "{bad:?}");
    }
    let mut huge = vec![0xf0, 0x7f, 1, 2, 1, 1];
    huge.extend([b'1'; 100]);
    huge.push(0xf7);
    assert!(read(&huge).is_none());
    assert!(go(128, "1", None).is_none());
    assert!(go(1, "1e2", None).is_none());
}

#[test]
fn msc_is_opt_in_and_does_not_echo() {
    let mut runner = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in ["f 1", "dimmer 10", "store 1", "dimmer 20", "store 2"] {
        runner.command(line, 0).unwrap();
    }
    let (sent, received) = mpsc::channel();
    let output = Output::with_backend(move || {
        move |name: &str, data: &[u8]| {
            sent.send((name.to_string(), data.to_vec())).unwrap();
            Ok(())
        }
    })
    .unwrap();
    runner.set_msc_output(output);
    runner.command("midi msc send Fake 2", 0).unwrap();
    let at = Instant::now() - Duration::from_millis(300);
    let command = read(&go(4, "1", None).unwrap()).unwrap();
    runner.msc_in("Pad", command, at, 0).unwrap();
    assert!(runner.look(0).unwrap().current.is_none());
    runner.command("midi Pad msc 3", 0).unwrap();
    runner.msc_in("Pad", command, at, 0).unwrap();
    assert!(runner.look(0).unwrap().current.is_none());
    let command = read(&go(3, "1", None).unwrap()).unwrap();
    runner.msc_in("Pad", command, at, 0).unwrap();
    assert!(runner.look(0).unwrap().current.is_some());
    runner.follow_msc(0);
    assert!(received.try_recv().is_err());
    // An ordinary Go sends the cue after that.
    runner.command("g", 0).unwrap();
    let (name, bytes) = received.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(name, "Fake");
    assert_eq!(read(&bytes).unwrap().cue.unwrap().as_str(), "2");
    runner.follow_msc(0);
    assert!(received.try_recv().is_err());
    runner.command("midi msc send off", 0).unwrap();
    runner.command("midi Pad msc off", 0).unwrap();
}

#[test]
fn worker_reports_loss_and_retries_on_next_message() {
    let (sent, received) = mpsc::channel();
    let output = Output::with_backend(move || {
        let mut missing = true;
        move |_: &str, data: &[u8]| {
            if std::mem::take(&mut missing) {
                return Err("missing fake device".into());
            }
            sent.send(data.to_vec()).unwrap();
            Ok(())
        }
    })
    .unwrap();
    let packet = go(1, "2", None).unwrap();
    output.send("Fake", packet.clone()).unwrap();
    output.send("Fake", packet.clone()).unwrap();
    assert_eq!(
        received.recv_timeout(Duration::from_secs(2)).unwrap(),
        packet
    );
    assert_eq!(
        output.errors().next().as_deref(),
        Some("missing fake device")
    );
}

#[test]
fn stop_resume_load_and_flood() {
    let mut runner = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in ["f 1", "dimmer 10", "store 1", "midi Pad msc 3"] {
        runner.command(line, 0).unwrap();
    }
    let at = Instant::now() - Duration::from_millis(500);
    let command = |kind| read(&[0xf0, 0x7f, 3, 2, 1, kind, b'1', 0xf7]).unwrap();
    runner.msc_in("Pad", command(2), at, 0).unwrap();
    assert!(runner.look(0).unwrap().paused);
    // Repeated packets in a flood don't turn a Stop into a toggle.
    for _ in 0..100 {
        let _ = runner.msc_in("Pad", command(2), at, 0);
    }
    assert!(runner.look(0).unwrap().paused);
    // Another command close after it is carried out.
    runner
        .msc_in("Pad", command(3), at + Duration::from_millis(5), 0)
        .unwrap();
    assert!(!runner.look(0).unwrap().paused);
    runner
        .msc_in("Pad", command(2), at + Duration::from_millis(50), 0)
        .unwrap();
    assert!(runner.look(0).unwrap().paused);
    for _ in 0..100 {
        let _ = runner.msc_in("Pad", command(2), at + Duration::from_millis(55), 0);
    }
    assert!(runner.look(0).unwrap().paused);
    runner
        .msc_in("Pad", command(3), at + Duration::from_millis(100), 0)
        .unwrap();
    assert!(!runner.look(0).unwrap().paused);
    runner
        .msc_in("Pad", command(3), at + Duration::from_millis(150), 0)
        .unwrap();
    assert!(!runner.look(0).unwrap().paused);
    assert!(runner
        .msc_in("Pad", command(5), at + Duration::from_millis(200), 0)
        .unwrap_err()
        .contains("not supported"));
    assert!(runner.look(0).unwrap().current.is_none());
}

#[test]
fn goto_and_observed_follow_send_the_correct_cue() {
    let mut runner = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in [
        "f 1",
        "dimmer 10",
        "store 1",
        "dimmer 20",
        "store 2",
        "follow 1 1",
    ] {
        runner.command(line, 0).unwrap();
    }
    let (sent, received) = mpsc::channel();
    runner.set_msc_output(
        Output::with_backend(move || {
            move |_: &str, data: &[u8]| {
                sent.send(data.to_vec()).unwrap();
                Ok(())
            }
        })
        .unwrap(),
    );
    runner.command("midi msc send Fake 2", 0).unwrap();
    runner.command("c 1", 0).unwrap();
    let first = read(&received.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
    assert_eq!(first.cue.unwrap().as_str(), "1");
    assert_eq!(first.list.unwrap().as_str(), "1");
    runner.tick(2_000_000).unwrap();
    assert!(runner.follow_msc(2_000_000).is_empty());
    let second = read(&received.recv_timeout(Duration::from_secs(2)).unwrap()).unwrap();
    assert_eq!(second.cue.unwrap().as_str(), "2");
    assert_eq!(second.list.unwrap().as_str(), "1");
    runner.follow_msc(2_000_000);
    assert!(received.try_recv().is_err());
}

#[test]
fn close_messages_are_dropped_only_when_equal_and_floods_are_limited() {
    let mut runner = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    for line in [
        "f 1",
        "dimmer 10",
        "store 1",
        "dimmer 20",
        "store 2",
        "midi Pad msc 3",
    ] {
        runner.command(line, 0).unwrap();
    }
    let said = |r: &Runner| r.view(0).unwrap()["wrong"].clone();
    let go = |cue| read(&go(3, cue, None).unwrap()).unwrap();
    let at = Instant::now() - Duration::from_millis(500);
    let ms = |n| at + Duration::from_millis(n);
    let cue = |r: &Runner| r.look(0).unwrap().current;

    // Two different ones 5 ms apart are both carried out.
    runner.msc_in("Pad", go("1"), ms(0), 0).unwrap();
    let first = cue(&runner);
    runner.msc_in("Pad", go("2"), ms(5), 0).unwrap();
    assert_ne!(cue(&runner), first);

    // Of two equal ones the second is dropped, and that is said.
    let before = said(&runner);
    let error = runner.msc_in("Pad", go("2"), ms(10), 0).unwrap_err();
    assert!(error.contains("same message again"), "{error}");
    let after = said(&runner);
    assert_ne!(after, before);
    assert_eq!(after[1], serde_json::json!(error));

    // Also with another one between them.
    let second = cue(&runner);
    assert!(runner.msc_in("Pad", go("1"), ms(12), 0).is_ok());
    assert_eq!(cue(&runner), second);

    // A flood is carried out only so far, and said once.
    let count = said(&runner)[0].as_u64().unwrap();
    let mut errors = Vec::new();
    for n in 0..1000 {
        let which = if n % 2 == 0 { "1" } else { "2" };
        errors.extend(runner.msc_in("Pad", go(which), ms(100), 0).err());
    }
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("same message again"), "{errors:?}");
    assert_eq!(said(&runner)[0].as_u64().unwrap(), count + 1);
    // Each was carried out once, and cue 2 was the last.
    assert_ne!(cue(&runner), first);
    // After it, the input is heard again.
    runner.msc_in("Pad", go("1"), ms(140), 0).unwrap();
    assert_eq!(cue(&runner), first);
}

#[test]
fn the_limit_slides_and_a_dropped_bare_go_does_not_fire() {
    let mut runner = Runner::load(PATCH, FIXTURES, PROFILE, "[]", 0).unwrap();
    runner.command("f 1", 0).unwrap();
    for n in 1..=10 {
        runner.command(&format!("dimmer {n}"), 0).unwrap();
        runner.command(&format!("store {n}"), 0).unwrap();
    }
    runner.command("midi Pad msc 3", 0).unwrap();
    let at = Instant::now() - Duration::from_millis(500);
    let ms = |n| at + Duration::from_millis(n);
    let cue = |r: &Runner| r.look(0).unwrap().current;
    let go = |cue: u32| read(&go(3, &cue.to_string(), None).unwrap()).unwrap();

    runner.msc_in("Pad", go(1), ms(0), 0).unwrap();
    for n in 2..=8 {
        runner.msc_in("Pad", go(n), ms(39), 0).unwrap();
    }
    // Only the first is old enough to make room for one more.
    runner.msc_in("Pad", go(9), ms(41), 0).unwrap();
    let ninth = cue(&runner);
    let error = runner.msc_in("Pad", go(10), ms(41), 0).unwrap_err();
    assert!(error.contains("too many"), "{error}");
    assert_eq!(cue(&runner), ninth);

    let bare = read(&[0xf0, 0x7f, 3, 2, 1, 1, 0xf7]).unwrap();
    runner.msc_in("Pad", go(1), ms(150), 0).unwrap();
    let first = cue(&runner);
    runner.msc_in("Pad", bare, ms(200), 0).unwrap();
    let once = cue(&runner);
    assert_ne!(once, first);
    assert!(runner.msc_in("Pad", bare, ms(205), 0).is_err());
    assert_eq!(cue(&runner), once);
    runner.msc_in("Pad", bare, ms(250), 0).unwrap();
    assert_ne!(cue(&runner), once);
}
