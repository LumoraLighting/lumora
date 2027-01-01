#![cfg(unix)]
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn app(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lumora-play"));
    cmd.arg("--app")
        .env("LUMORA_HOME", home)
        .env("PATH", home)
        .stdin(Stdio::null());
    cmd
}

fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
    for _ in 0..500 {
        if let Some(v) = f() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("Lumora did not respond")
}
struct Desk(Child);
impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn no_home_reports_the_problem() {
    let out = app(Path::new(env!("CARGO_BIN_EXE_lumora-play")))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Cannot start Lumora in"));
}

#[test]
fn one_page_without_stdin_and_orderly_shutdown() {
    let home = std::env::temp_dir().join(format!("Lumora start {}", std::process::id()));
    fs::create_dir(&home).unwrap();
    for name in ["open", "xdg-open"] {
        let path = home.join(name);
        fs::write(&path, "#!/bin/sh\necho \"$1\" > \"$LUMORA_HOME/opened\"\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let _busy = TcpListener::bind("127.0.0.1:7070").ok();
    for signal in [true, false] {
        let mut first = Desk(app(&home).spawn().unwrap());
        let mut second = Desk(app(&home).spawn().unwrap());
        let file = home.join("file");
        let port: u16 = wait_for(|| fs::read_to_string(&file).ok()?.parse().ok());
        assert!(port > 7070);
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let host = format!("127.0.0.1:{port}");
        let opened = home.join("opened");
        wait_for(|| {
            (fs::read_to_string(&opened).ok()?.trim() == format!("http://{host}/")).then_some(())
        });
        fs::remove_file(opened).unwrap();
        let other = wait_for(|| {
            if let Some(status) = first.0.try_wait().unwrap() {
                Some((true, status))
            } else {
                second.0.try_wait().unwrap().map(|s| (false, s))
            }
        });
        assert!(other.1.success());
        let desk = if other.0 { &mut second.0 } else { &mut first.0 };
        let call = |text: String| {
            let mut socket = TcpStream::connect(&host).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket.write_all(text.as_bytes()).unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
            reply
        };
        let state = call(format!("GET /state HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        assert!(state.contains("\"sending\":false"));
        if signal {
            assert!(Command::new("kill")
                .args(["-TERM", &desk.id().to_string()])
                .status()
                .unwrap()
                .success());
        } else {
            let body = r#"{"lines":["q!"]}"#;
            let reply=call(format!("POST /command HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Length: {}\r\n\r\n{body}",body.len()));
            assert!(reply.contains("Closing Lumora"), "{reply}");
        }
        assert!(wait_for(|| desk.try_wait().unwrap()).success());
        assert!(!file.exists());
        let log = fs::read_to_string(home.join("logs/lumora.log")).unwrap();
        assert!(log.contains("Dry run"));
        assert!(log.contains("Desk stopped"));
    }
    fs::remove_dir_all(home).unwrap();
}
