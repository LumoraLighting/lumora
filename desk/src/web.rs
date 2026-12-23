//! A small HTTP server for the control page, for this computer only.
//!
//! It must listen on a loopback address. A web page from elsewhere cannot
//! control the lights either: `Host` must be this server, which stops DNS
//! rebinding, and a command must come from its own page (`Origin`).

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const PAGE: &str = include_str!("../ui/index.html");
const SCRIPT: &str = include_str!("../ui/app.js");
const STYLE: &str = include_str!("../ui/style.css");

const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 16 * 1024;
/// A GDTF file also holds pictures and 3D models.
const MAX_FILE: usize = 128 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(5);

/// What the page asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    State,
    /// Commands to run in order until one fails. Those with the same gesture
    /// are one undo step.
    Command {
        lines: Vec<String>,
        gesture: Option<u64>,
    },
    /// List the modes in a GDTF file, or import the one with this index.
    Gdtf {
        file: Vec<u8>,
        mode: Option<usize>,
    },
}

/// Serve the page from a background thread until the program ends.
pub fn serve(
    listener: TcpListener,
    handle: impl Fn(Call) -> Result<Value, String> + Send + Sync + 'static,
) -> io::Result<()> {
    let address = listener.local_addr()?;
    if !address.ip().is_loopback() {
        return Err(io::Error::other("the page is for this computer only"));
    }
    let handle = Arc::new(handle);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || loop {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (handle, open) = (handle.clone(), open.clone());
        std::thread::spawn(move || {
            // The browser going away is not a problem.
            let _ = answer(stream, address, &*handle);
            open.fetch_sub(1, Ordering::SeqCst);
        });
    });
    Ok(())
}

struct Response {
    status: &'static str,
    kind: &'static str,
    body: String,
}

fn ok(kind: &'static str, body: &str) -> Response {
    Response {
        status: "200 OK",
        kind,
        body: body.to_string(),
    }
}

fn refuse(status: &'static str) -> Response {
    Response {
        status,
        kind: "text/plain",
        body: status.to_string(),
    }
}

fn answer(
    mut stream: TcpStream,
    address: SocketAddr,
    handle: &dyn Fn(Call) -> Result<Value, String>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let r = respond(&mut stream, address, handle)?;
    write!(
        stream,
        "HTTP/1.1 {}\r\nContent-Type: {}; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: same-origin\r\nContent-Security-Policy: default-src 'none'; \
         script-src 'self'; style-src 'self'; connect-src 'self'; img-src data:; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\r\n",
        r.status,
        r.kind,
        r.body.len()
    )?;
    stream.write_all(r.body.as_bytes())?;
    stream.flush()?;
    // Closing with something unread would throw away the answer on its way, so
    // read what is left of a request that was refused, but not for ever.
    stream.shutdown(Shutdown::Write)?;
    let end = Instant::now() + TIMEOUT;
    let mut part = [0; 65536];
    while Instant::now() < end && stream.read(&mut part)? > 0 {}
    Ok(())
}

fn respond(
    stream: &mut TcpStream,
    address: SocketAddr,
    handle: &dyn Fn(Call) -> Result<Value, String>,
) -> io::Result<Response> {
    let mut data = Vec::new();
    let mut part = [0; 4096];
    let end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if data.len() > MAX_HEAD {
            return Ok(refuse("431 Request Header Fields Too Large"));
        }
        match stream.read(&mut part)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => data.extend_from_slice(&part[..n]),
        }
    };
    let head = String::from_utf8_lossy(&data[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let request: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
    let headers: Vec<(String, &str)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim()))
        .collect();
    // A header given twice counts as missing.
    let header = |name: &str| {
        let mut found = headers.iter().filter(|(k, _)| k == name);
        found.next().filter(|_| found.next().is_none()).map(|h| h.1)
    };
    let names = [address.to_string(), format!("localhost:{}", address.port())];
    let Some(host) = header("host").filter(|h| names.iter().any(|n| n == h)) else {
        return Ok(refuse("403 Forbidden"));
    };
    let json = |v: Value| ok("application/json", &v.to_string());
    let result = |r: Result<Value, String>| json(r.unwrap_or_else(|e| json!({ "error": e })));
    Ok(match request[..] {
        ["GET", "/", _] => ok("text/html", PAGE),
        ["GET", "/app.js", _] => ok("text/javascript", SCRIPT),
        ["GET", "/style.css", _] => ok("text/css", STYLE),
        ["GET", "/state", _] => result(handle(Call::State)),
        ["POST", path, _] if path == "/command" || path.split('?').next() == Some("/gdtf") => {
            if header("origin") != Some(&format!("http://{host}")) {
                return Ok(refuse("403 Forbidden"));
            }
            let length = header("content-length").and_then(|l| l.parse::<usize>().ok());
            let Some(length) = length else {
                return Ok(refuse("411 Length Required"));
            };
            let command = path == "/command";
            if length > if command { MAX_BODY } else { MAX_FILE } {
                return Ok(refuse("413 Content Too Large"));
            }
            let mut body = data.split_off(end + 4);
            body.truncate(length);
            let left = (length - body.len()) as u64;
            // Grows as it arrives, whatever length was promised.
            stream.take(left).read_to_end(&mut body)?;
            if body.len() < length {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let call = if command {
                parse_command(&body)
            } else {
                parse_file(path, body)
            };
            match call {
                Some(call) => result(handle(call)),
                None => refuse("400 Bad Request"),
            }
        }
        [_, _, _] => refuse("404 Not Found"),
        _ => refuse("400 Bad Request"),
    })
}

fn parse_file(path: &str, file: Vec<u8>) -> Option<Call> {
    let mode = match path.split_once('?') {
        None => None,
        Some((_, query)) => Some(query.strip_prefix("mode=")?.parse().ok()?),
    };
    Some(Call::Gdtf { file, mode })
}

fn parse_command(body: &[u8]) -> Option<Call> {
    let body: Value = serde_json::from_slice(body).ok()?;
    let lines = body.get("lines")?.as_array()?.iter();
    let lines = lines.map(|l| {
        let line = l.as_str()?;
        (!line.contains(char::is_control)).then(|| line.to_string())
    });
    let gesture = match body.get("gesture") {
        None | Some(Value::Null) => None,
        Some(g) => Some(g.as_u64()?),
    };
    Some(Call::Command {
        lines: lines.collect::<Option<_>>()?,
        gesture,
    })
}
