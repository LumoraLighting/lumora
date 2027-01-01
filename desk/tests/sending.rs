use lumora_desk::sending::{Change, Confirmation};
use std::net::Ipv4Addr;

#[test]
fn preview_requires_active_distinct_cards() {
    let a = Ipv4Addr::LOCALHOST;
    let b = Ipv4Addr::new(192, 0, 2, 1);
    let change = Change::On(a, Some(b));
    let mut cards = vec![("First".into(), a)];
    assert!(change.preview(&[1, 2], "", &cards).is_err());
    cards.push(("First".into(), b));
    assert!(change.preview(&[1, 2], "", &cards).is_err());
    cards[1].0 = "Second".into();
    let preview = change.preview(&[1, 2], "Output", &cards).unwrap();
    for word in ["First", "Second", "[1, 2]", "Output"] {
        assert!(preview.contains(word));
    }
    assert!(change.preview(&[], "", &cards).is_err());
}

#[test]
fn only_the_operator_who_saw_the_current_output_can_confirm_once() {
    let mut pending = Confirmation::default();
    for (who, show, output) in [("Pat", 1, "A"), ("Lee", 2, "A"), ("Lee", 1, "B")] {
        pending.ask("Lee".into(), 1, "A".into(), Change::Off);
        assert!(pending.confirm(who, show, |_| Ok(output.into())).is_err());
    }
    pending.ask("Lee".into(), 1, "A".into(), Change::Off);
    assert_eq!(
        pending.confirm("Lee", 1, |_| Ok("A".into())).unwrap(),
        Change::Off
    );
    assert!(pending.confirm("Lee", 1, |_| Ok("A".into())).is_err());
}

mod common;
use common::{Desk, Stage, DIMMER};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn command(host: &str, line: &str) -> String {
    let mut socket = TcpStream::connect(host).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    let body = serde_json::json!({"lines":[line]}).to_string();
    write!(socket,"POST /command HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
    let mut reply = String::new();
    socket.read_to_string(&mut reply).unwrap();
    reply.split_once("\r\n\r\n").unwrap().1.to_string()
}

fn page(stage: &Stage, name: &str) -> (Desk, String) {
    std::fs::write(
        stage.home.join(name),
        r#"{"cues":[],"groups":{},"presets":{},"outputs":{"all":[]}}"#,
    )
    .unwrap();
    let mut desk = Desk::open(stage.play(name, &["--ui", "0"]));
    let out = desk.until("Control page: http://");
    let host = out
        .split("Control page: http://")
        .nth(1)
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let to = stage.rx.local_addr().unwrap();
    let reply = command(&host, &format!("output 1 sacn {to}"));
    assert!(reply.contains(&to.to_string()), "{reply}");
    (desk, host)
}

#[test]
fn the_running_cue_keeps_its_time_and_only_one_desk_sends() {
    let stage = Stage::new("switch sending");
    let (_desk, host) = page(&stage, "one.json");
    let (_other, other) = page(&stage, "two.json");
    assert!(command(&host, "send 127.0.0.1").contains("yes"));
    assert!(command(&host, "send 192.0.2.83").contains("unavailable"));
    assert!(command(&host, "yes").contains("Ask to send first"));
    for line in ["f all", "dimmer 100", "store 1", "clear", "time 1 5", "g"] {
        let reply = command(&host, line);
        assert!(!reply.contains("error"), "{reply}");
    }
    std::thread::sleep(Duration::from_millis(650));
    let preview = command(&host, "send 127.0.0.1");
    assert!(preview.contains("yes"), "{preview}");
    stage.rx.set_nonblocking(true).unwrap();
    assert!(stage.rx.recv(&mut [0; 1024]).is_err());
    stage.rx.set_nonblocking(false).unwrap();
    let reply = command(&host, "yes");
    assert!(reply.contains("Sending from"), "{reply}");
    let first = stage.packet().0[DIMMER];
    assert!((10..240).contains(&first), "{first}");
    assert!(command(&other, "send 127.0.0.1").contains("yes"));
    let reply = command(&other, "yes");
    assert!(reply.contains("already sending"), "{reply}");
    assert!(command(&host, "send off").contains("yes"));
    assert!(command(&host, "yes").contains("Not sending"));
    assert!((0..100).any(|_| stage.packet().1));
    stage.drain();
    std::thread::sleep(Duration::from_millis(300));
    assert!(command(&host, "send 127.0.0.1").contains("yes"));
    assert!(command(&host, "yes").contains("Sending from"));
    let next = stage.packet().0[DIMMER];
    assert!(next > first, "{first} to {next}");
    assert_eq!(
        std::fs::read_to_string(stage.home.join("last-card")).unwrap(),
        "127.0.0.1"
    );
    assert!(!stage.home.join("engine.json").exists());
    command(&host, "send off");
    assert!(command(&host, "yes").contains("Not sending"));
}

#[test]
#[cfg(target_os = "linux")]
fn both_loopback_sources_reach_only_the_local_receiver() {
    let stage = Stage::new("two page senders");
    let (_desk, host) = page(&stage, "two.json");
    let preview = command(&host, "send 127.0.0.1 127.0.0.2");
    assert!(preview.contains("yes"), "{preview}");
    let result = command(&host, "yes");
    assert!(result.contains("Sending from"), "{result}");
    let mut sources = std::collections::BTreeSet::new();
    for _ in 0..50 {
        let (_, from) = stage.rx.recv_from(&mut [0; 1024]).unwrap();
        assert!(from.ip().is_loopback());
        sources.insert(from.ip());
        if sources.len() == 2 {
            break;
        }
    }
    assert_eq!(sources.len(), 2);
    command(&host, "send off");
    assert!(command(&host, "yes").contains("Not sending"));
}

#[test]
#[cfg(unix)]
fn app_signal_keeps_output_until_explicit_stop() {
    use std::process::{Command, Stdio};
    let stage = Stage::new("app keeps output");
    let mut app = Command::new(common::PLAY);
    app.current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .env("LUMORA_HOME", &stage.home)
        .env("PATH", &stage.home)
        .env("HOME", &stage.home)
        .arg("--app")
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let mut desk = Desk::open(app);
    let start = std::time::Instant::now();
    let host = loop {
        if let Ok(port) = std::fs::read_to_string(stage.home.join("file")) {
            break format!("127.0.0.1:{port}");
        }
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(20));
    };
    let to = stage.rx.local_addr().unwrap();
    let reply = command(&host, "patch 1 generic-dimmer 1.1");
    assert!(!reply.contains("error"), "{reply}");
    let reply = command(&host, &format!("output 1 sacn {to}"));
    assert!(reply.contains(&to.to_string()), "{reply}");
    assert!(command(&host, "send 127.0.0.1").contains("yes"));
    let on = command(&host, "yes");
    assert!(on.contains("Sending from"), "{on}");
    assert!(!stage.packet().1);
    assert!(command(&host, "q!").contains("quit keep"));
    assert!(Command::new("kill")
        .args(["-TERM", &desk.child.id().to_string()])
        .status()
        .unwrap()
        .success());
    assert!(desk.child.wait().unwrap().success());
    stage.drain();
    assert!(!stage.packet().1);
    assert!(stage.stop_engine().contains("stopped"));
    for _ in 0..100 {
        if stage.packet().1 {
            return;
        }
    }
    panic!("no termination");
}
