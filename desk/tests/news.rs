//! No outside requests. Every endpoint in these tests is local.
use lumora_desk::news::{self, News};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

fn dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("news-{}-{name}", std::process::id()));
    fs::create_dir(&path).unwrap();
    path
}

fn finish(n: &mut News) {
    let before = Instant::now();
    while n.checking() {
        assert!(before.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
        n.tick(false);
    }
}

#[test]
fn only_new_stable_releases_once_a_day_after_consent() {
    let root = dir("responses");
    for (i, (tag, draft, pre, expected)) in [
        ("v20.0.0", false, false, true),
        (env!("CARGO_PKG_VERSION"), false, false, false),
        ("0.0.0", false, false, false),
        ("v20.0.0", true, false, false),
        ("v20.0.0", false, true, false),
        ("not-a-version", false, false, false),
    ]
    .into_iter()
    .enumerate()
    {
        let home = root.join(i.to_string());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let local = || News::local(&home, port, Duration::from_secs(2));
        let mut check = local();
        check.tick(false);
        assert!(!check.checking());
        check.choose(false).unwrap();
        check.tick(false);
        assert!(!check.checking());
        check.choose(true).unwrap();
        check.tick(true);
        assert!(!check.checking());
        let sender = lumora_engine::server::claim_output(&home).unwrap();
        check.tick(false);
        assert!(!check.checking());
        drop(sender);
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err());
        let start = Instant::now();
        check.tick(false);
        let mut stream = loop {
            if let Ok((s, _)) = listener.accept() {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(5));
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut lines = BufReader::new(&stream).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "GET /latest HTTP/1.1");
        for line in lines {
            let line = line.unwrap();
            if line.is_empty() {
                break;
            }
            assert!(!line.contains(home.to_str().unwrap()));
            assert!(!line.to_lowercase().starts_with("authorization:"));
        }
        let body = serde_json::json!({"tag_name":tag,"draft":draft,"prerelease":pre}).to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        finish(&mut check);
        assert_eq!(check.view()["latest"].is_string(), expected, "{tag}");
        let mut restart = local();
        restart.tick(false);
        assert!(!restart.checking());
        assert!(listener.accept().is_err());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn slow_and_unavailable_servers_do_not_hold_the_desk() {
    for slow in [true, false] {
        let home = dir(if slow { "slow" } else { "offline" });
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut n = News::local(
            &home,
            socket.local_addr().unwrap().port(),
            Duration::from_millis(150),
        );
        if !slow {
            drop(socket)
        }
        n.choose(true).unwrap();
        n.tick(false);
        assert!(n.checking());
        finish(&mut n);
        assert!(n.view()["latest"].is_null());
        fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn the_previous_show_is_kept_once() {
    let home = dir("save");
    let file = home.join("Tour.json");
    fs::write(&file, "original").unwrap();
    news::preserve(&file).unwrap();
    fs::write(&file, "later").unwrap();
    news::saved(&file).unwrap();
    news::preserve(&file).unwrap();
    let old = home.join(concat!("Tour.json.before-", env!("CARGO_PKG_VERSION")));
    assert_eq!(fs::read_to_string(old).unwrap(), "original");
    fs::remove_dir_all(home).unwrap();
}
