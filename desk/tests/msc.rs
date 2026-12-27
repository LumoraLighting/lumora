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
        runner.msc_in("Pad", command(3), at, 0).unwrap();
    }
    assert!(runner.look(0).unwrap().paused);
    runner
        .msc_in("Pad", command(2), at + Duration::from_millis(50), 0)
        .unwrap();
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
