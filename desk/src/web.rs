//! A small HTTP server for the control page, for this computer only.
//!
//! It must listen on a loopback address. A web page from elsewhere cannot
//! control the lights either: `Host` must be this server, which stops DNS
//! rebinding, and a command must come from its own page (`Origin`).
//!
//! Other programs come in at `/api/` and `/mcp`, with a key, see [`crate::apps`].

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use lumora_engine::cues::{MAX_TEMPO, MIN_TEMPO};
use lumora_engine::effects::SPEED_UNIT;
use lumora_engine::wire::{TempoSource, Timing};

use crate::actions;
use crate::apps::{Want, NOBODY};
use crate::canvas::Page;
use crate::mcp;
use crate::mvr;
use crate::show::tempo_source;

const HTML: &str = "text/html";
const SCRIPT: &str = "text/javascript";
const STYLE: &str = "text/css";
/// Path, kind and text.
const FILES: [(&str, &str, &str); 25] = [
    ("/", HTML, include_str!("../ui/canvas.html")),
    ("/common.js", SCRIPT, include_str!("../ui/common.js")),
    ("/setup.js", SCRIPT, include_str!("../ui/setup.js")),
    // Where it was at first.
    ("/canvas", HTML, include_str!("../ui/canvas.html")),
    ("/press.js", SCRIPT, include_str!("../ui/press.js")),
    ("/apps.js", SCRIPT, include_str!("../ui/apps.js")),
    ("/why.js", SCRIPT, include_str!("../ui/why.js")),
    ("/track.js", SCRIPT, include_str!("../ui/track.js")),
    ("/macros.js", SCRIPT, include_str!("../ui/macros.js")),
    ("/keys.js", SCRIPT, include_str!("../ui/keys.js")),
    ("/find.js", SCRIPT, include_str!("../ui/find.js")),
    ("/canvas.js", SCRIPT, include_str!("../ui/canvas.js")),
    ("/canvas.css", STYLE, include_str!("../ui/canvas.css")),
    ("/base.css", STYLE, include_str!("../ui/base.css")),
    // For parts of plugins, see [`part_page`].
    ("/part.js", SCRIPT, include_str!("../ui/part.js")),
    ("/part.css", STYLE, include_str!("../ui/part.css")),
    ("/parts.js", SCRIPT, include_str!("../ui/parts.js")),
    ("/nodes.js", SCRIPT, include_str!("../ui/nodes.js")),
    ("/library.js", SCRIPT, include_str!("../ui/library.js")),
    ("/beats.js", SCRIPT, include_str!("../ui/beats.js")),
    ("/music.js", SCRIPT, include_str!("../ui/music.js")),
    ("/midi.js", SCRIPT, include_str!("../ui/midi.js")),
    ("/space.js", SCRIPT, include_str!("../ui/space.js")),
    ("/theme.css", STYLE, include_str!("../ui/theme.css")),
    ("/symbols.js", SCRIPT, include_str!("../ui/symbols.js")),
];

const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 16 * 1024;
/// For other programs, which can do much at once.
const MAX_WORK: usize = 256 * 1024;
const MAX_PAGES: usize = 4 * 1024 * 1024;
/// A GDTF or MVR file also holds pictures and 3D models, and a plugin can hold
/// programs.
const MAX_FILE: usize = 128 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(5);

/// What the page asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    State,
    /// The shows that can be opened.
    Shows,
    /// What was changed in the show.
    Changes,
    /// Why this unit looks as it does.
    Why(String),
    /// The track sheet of a list, by its id, for an attribute.
    Track(u64, String),
    /// The light now with the values of the programmer with this number on top.
    Picture(u64),
    /// Commands to run in order until one fails. Those with the same gesture
    /// are one undo step.
    Command {
        lines: Vec<String>,
        gesture: Option<u64>,
    },
    /// Set the level of the variable with this number, 65535 being 100 %. It is
    /// not a command, so a macro does not record it.
    ///
    /// `name` and `opened`, if given, say which variable is meant, see
    /// [`crate::runner::Runner::is_variable`].
    Variable {
        number: u16,
        level: u16,
        name: Option<String>,
        opened: Option<u64>,
    },
    /// Say where a tempo source is, see [`lumora_engine::wire::Do::Sync`].
    /// Like a variable it is not a command.
    /// `opened`, if given, is the show that it was meant for, see
    /// [`crate::runner::Runner::is_show`].
    Sync {
        at: Timing,
        opened: Option<u64>,
    },
    /// Put other pages on the canvas in place of those with this count.
    Pages {
        known: u64,
        pages: Vec<Page>,
    },
    /// How a button keeps this command, and what it does.
    Action(String),
    /// The page of a part that a plugin has, as text.
    PartPage {
        plugin: String,
        part: String,
    },
    /// What a part of a plugin wants: change settings, and then do something.
    Part {
        plugin: String,
        set: Map<String, Value>,
        act: Option<Value>,
    },
    /// What another program wants, which has this key.
    App {
        key: String,
        want: Want,
    },
    /// List the modes in a GDTF file, or import the one with this index.
    Gdtf {
        file: Vec<u8>,
        mode: Option<usize>,
    },
    /// The scene of an MVR file with the places of the units, as text.
    ExportMvr,
    /// Give the units the places that an MVR file has for their numbers.
    Mvr {
        file: Vec<u8>,
    },
    /// Say what the plugin in a .zip file is, or install it. `name` is that of
    /// the file.
    Plugin {
        file: Vec<u8>,
        name: String,
        install: bool,
    },
}

/// Pages that ask at about the same time get the same state.
const FRESH: Duration = Duration::from_millis(40);
/// A page that has not asked for longer than so many states gets all of it.
const STATES: usize = 50;

/// The states that pages may have, so that each gets only what has changed.
/// However many pages there are, the show is looked at once.
struct States {
    /// Unlike those of an earlier start.
    count: u64,
    latest: VecDeque<(u64, Value)>,
    /// When the last one was made, until a command changes something.
    at: Option<Instant>,
}

impl States {
    fn new() -> States {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        States {
            count: since.map_or(1, |t| t.as_millis() as u64),
            latest: VecDeque::new(),
            at: None,
        }
    }

    fn since(
        &mut self,
        known: u64,
        state: impl Fn() -> Result<Value, String>,
    ) -> Result<Value, String> {
        if self.at.is_none_or(|at| at.elapsed() >= FRESH) {
            let new = state()?;
            self.at = Some(Instant::now());
            if self.latest.back().is_none_or(|(_, last)| *last != new) {
                self.count += 1;
                self.latest.push_back((self.count, new));
            }
            if self.latest.len() > STATES {
                self.latest.pop_front();
            }
        }
        let (count, now) = self.latest.back().ok_or("nothing to show")?;
        let old = self.latest.iter().find(|(n, _)| *n == known);
        let new = old.and_then(|(_, old)| changes(old, now));
        let mut out = new.unwrap_or_else(|| json!({ "whole": now }));
        out["count"] = json!(count);
        Ok(out)
    }
}

/// `set` has the parts that are different. Of `units`, which is most of it, there
/// are only those that are, by their place. `None` if that cannot tell it all.
fn changes(old: &Value, new: &Value) -> Option<Value> {
    let (old, new) = (old.as_object()?, new.as_object()?);
    if !old.keys().eq(new.keys()) {
        return None;
    }
    let mut set = Map::new();
    let mut units = Map::new();
    for (key, new) in new {
        let old = &old[key];
        if old == new {
            continue;
        }
        match (key.as_str(), old, new) {
            ("units", Value::Array(old), Value::Array(new)) if old.len() == new.len() => {
                let both = old.iter().zip(new).enumerate();
                let changed = both.filter(|(_, (old, new))| old != new);
                units.extend(changed.map(|(i, (_, new))| (i.to_string(), new.clone())));
            }
            _ => {
                set.insert(key.clone(), new.clone());
            }
        }
    }
    Some(json!({ "set": set, "units": units }))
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
    let states = Mutex::new(States::new());
    let handle = Arc::new(move |ask: Ask| {
        let states = || states.lock().unwrap_or_else(PoisonError::into_inner);
        match ask {
            Ask::Since(known) => states().since(known, || handle(Call::State)),
            Ask::Call(
                call @ (Call::State
                | Call::Shows
                | Call::Why(_)
                | Call::Track(..)
                | Call::Picture(_)
                | Call::ExportMvr),
            ) => handle(call),
            Ask::Call(call) => {
                let result = handle(call);
                states().at = None;
                result
            }
        }
    });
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

enum Ask {
    Call(Call),
    /// What has changed in the state since the one with this number.
    Since(u64),
}

struct Response {
    status: &'static str,
    kind: &'static str,
    /// What the browser lets the page do.
    policy: String,
    /// The name of the file, if it is one to save.
    save: Option<&'static str>,
    body: Vec<u8>,
}

/// Lumora's own pages.
const OWN: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
                   img-src data:; frame-src 'self'; base-uri 'none'; form-action 'none'; \
                   frame-ancestors 'none'";

/// A page of a plugin. It is in a frame on the canvas, as if it came from
/// another place: it can talk to the canvas, which says who it is and passes on
/// what it wants, and to nobody else.
fn part_page(host: &str, text: &str) -> Response {
    let own = format!("http://{host}");
    let head = concat!(
        "<!DOCTYPE html>\n<meta charset=\"utf-8\">\n",
        "<link rel=\"stylesheet\" href=\"/theme.css\">\n",
        "<link rel=\"stylesheet\" href=\"/base.css\">\n",
        "<link rel=\"stylesheet\" href=\"/part.css\">\n",
        "<script src=\"/part.js\"></script>\n",
    );
    Response {
        policy: format!(
            "sandbox allow-scripts allow-forms; default-src 'none'; \
             script-src {own}/part.js 'unsafe-inline'; \
             style-src {own}/theme.css {own}/base.css {own}/part.css 'unsafe-inline'; \
             img-src data:; font-src data:; base-uri 'none'; form-action 'none'; \
             frame-ancestors {own}"
        ),
        ..ok(HTML, &format!("{head}{text}"))
    }
}

fn ok(kind: &'static str, body: &str) -> Response {
    Response {
        status: "200 OK",
        kind,
        policy: OWN.into(),
        save: None,
        body: body.into(),
    }
}

fn refuse(status: &'static str) -> Response {
    Response {
        status,
        kind: "text/plain",
        policy: OWN.into(),
        save: None,
        body: status.into(),
    }
}

/// An MVR file to save. If there is none, the status is not 200, so that a
/// browser saves nothing, and the page shows why.
fn mvr_file(scene: Result<Value, String>) -> Response {
    let file = scene.and_then(|s| mvr::packed(s.as_str().ok_or("no scene")?));
    match file {
        Ok(body) => Response {
            kind: "application/octet-stream",
            save: Some("lumora.mvr"),
            body,
            ..ok("", "")
        },
        Err(error) => Response {
            status: "409 Conflict",
            ..ok("application/json", &json!({ "error": error }).to_string())
        },
    }
}

fn answer(
    mut stream: TcpStream,
    address: SocketAddr,
    handle: &dyn Fn(Ask) -> Result<Value, String>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let r = respond(&mut stream, address, handle)?;
    let about = match r.save {
        None => "; charset=utf-8".to_string(),
        Some(name) => format!("\r\nContent-Disposition: attachment; filename=\"{name}\""),
    };
    write!(
        stream,
        "HTTP/1.1 {}\r\nContent-Type: {}{about}\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: same-origin\r\nContent-Security-Policy: {}\r\n\r\n",
        r.status,
        r.kind,
        r.body.len(),
        r.policy
    )?;
    stream.write_all(&r.body)?;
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
    handle: &dyn Fn(Ask) -> Result<Value, String>,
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
    if let ["GET" | "POST" | "DELETE", path, _] = request[..] {
        if path == "/mcp" || path.starts_with("/api/") {
            // No page from elsewhere, also one that knows a key.
            let own = format!("http://{host}");
            if header("origin").is_some_and(|o| o != own) {
                return Ok(refuse("403 Forbidden"));
            }
            let key = header("authorization").and_then(|h| h.split_once(' '));
            let key = key.filter(|(how, _)| how.eq_ignore_ascii_case("bearer"));
            let key = key.map_or("", |(_, key)| key.trim()).to_string();
            let ask = |want| {
                let key = key.clone();
                handle(Ask::Call(Call::App { key, want }))
            };
            let mut body = Vec::new();
            if request[0] == "POST" {
                // Before it is read, so that only those with a key can send much.
                if ask(Want::Hello).is_err() {
                    return Ok(refuse("401 Unauthorized"));
                }
                let length = header("content-length").and_then(|l| l.parse::<usize>().ok());
                let Some(length) = length else {
                    return Ok(refuse("411 Length Required"));
                };
                if length > MAX_WORK {
                    return Ok(refuse("413 Content Too Large"));
                }
                body = read_body(stream, data.split_off(end + 4), length)?;
            }
            return Ok(for_app(request[0], path, &body, &ask));
        }
    }
    Ok(match request[..] {
        ["GET", "/state", _] => result(handle(Ask::Call(Call::State))),
        ["GET", path, _] if path.starts_with("/state?since=") => {
            match path["/state?since=".len()..].parse() {
                Ok(known) => result(handle(Ask::Since(known))),
                Err(_) => refuse("400 Bad Request"),
            }
        }
        ["GET", "/actions", _] => result(Ok(actions::json())),
        ["GET", "/changes", _] => result(handle(Ask::Call(Call::Changes))),
        ["GET", "/shows", _] => result(handle(Ask::Call(Call::Shows))),
        ["GET", "/mvr", _] => mvr_file(handle(Ask::Call(Call::ExportMvr))),
        ["GET", path, _] if path.starts_with("/why/") => {
            let unit = path["/why/".len()..].to_string();
            result(handle(Ask::Call(Call::Why(unit))))
        }
        ["GET", path, _] if path.starts_with("/programmer/") => {
            match path["/programmer/".len()..].parse() {
                Ok(number) => result(handle(Ask::Call(Call::Picture(number)))),
                Err(_) => refuse("404 Not Found"),
            }
        }
        ["GET", path, _] if path.starts_with("/track/") => {
            let asked = path["/track/".len()..].split_once('/');
            let asked = asked.and_then(|(list, name)| Some((list.parse().ok()?, name)));
            match asked {
                Some((list, name)) => result(handle(Ask::Call(Call::Track(list, name.into())))),
                None => refuse("404 Not Found"),
            }
        }
        ["GET", path, _] if path.starts_with("/part/") => {
            let Some((plugin, name)) = path["/part/".len()..].split_once('/') else {
                return Ok(refuse("404 Not Found"));
            };
            let page = handle(Ask::Call(Call::PartPage {
                plugin: plugin.to_string(),
                part: name.to_string(),
            }));
            match page {
                Ok(Value::String(text)) => part_page(host, &text),
                _ => refuse("404 Not Found"),
            }
        }
        ["GET", path, _] => match FILES.iter().find(|(at, ..)| *at == path) {
            Some((_, kind, text)) => ok(kind, text),
            None => refuse("404 Not Found"),
        },
        ["POST", path, _]
            if [
                "/command",
                "/action",
                "/pages",
                "/part",
                "/variable",
                "/sync",
                "/mvr",
            ]
            .contains(&path)
                || ["/gdtf", "/plugin"].contains(&path.split('?').next().unwrap_or("")) =>
        {
            if header("origin") != Some(&format!("http://{host}")) {
                return Ok(refuse("403 Forbidden"));
            }
            let length = header("content-length").and_then(|l| l.parse::<usize>().ok());
            let Some(length) = length else {
                return Ok(refuse("411 Length Required"));
            };
            let most = match path {
                "/command" | "/action" | "/part" | "/variable" | "/sync" => MAX_BODY,
                "/pages" => MAX_PAGES,
                _ => MAX_FILE,
            };
            if length > most {
                return Ok(refuse("413 Content Too Large"));
            }
            let body = read_body(stream, data.split_off(end + 4), length)?;
            let call = match path {
                "/command" => parse_command(&body),
                "/action" => match parse_command(&body) {
                    Some(Call::Command { mut lines, .. }) if lines.len() == 1 => {
                        lines.pop().map(Call::Action)
                    }
                    _ => None,
                },
                "/pages" => match serde_json::from_slice(&body) {
                    Ok(NewPages { known, pages }) => Some(Call::Pages { known, pages }),
                    Err(_) => None,
                },
                "/part" => match serde_json::from_slice(&body) {
                    Ok(Wish { plugin, set, act }) => Some(Call::Part { plugin, set, act }),
                    Err(_) => None,
                },
                "/variable" => parse_level(&body),
                "/sync" => parse_sync(&body),
                "/mvr" => Some(Call::Mvr { file: body }),
                _ => parse_file(path, body),
            };
            match call {
                Some(call) => result(handle(Ask::Call(call))),
                None => refuse("400 Bad Request"),
            }
        }
        [_, _, _] => refuse("404 Not Found"),
        _ => refuse("400 Bad Request"),
    })
}

/// `body` is what has come already.
fn read_body(stream: &mut TcpStream, mut body: Vec<u8>, length: usize) -> io::Result<Vec<u8>> {
    body.truncate(length);
    let left = (length - body.len()) as u64;
    // Grows as it arrives, whatever length was promised.
    stream.take(left).read_to_end(&mut body)?;
    if body.len() < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(body)
}

/// The answer to another program, see `API.md`.
fn for_app(
    method: &str,
    path: &str,
    body: &[u8],
    ask: &dyn Fn(Want) -> Result<Value, String>,
) -> Response {
    let give = |answer: Result<Value, String>| match answer {
        Err(e) if e == NOBODY => refuse("401 Unauthorized"),
        other => {
            let value = other.unwrap_or_else(|e| json!({ "error": e }));
            ok("application/json", &value.to_string())
        }
    };
    match (method, path) {
        ("POST", "/mcp") => {
            let Ok(message @ Value::Object(_)) = serde_json::from_slice(body) else {
                return refuse("400 Bad Request");
            };
            match mcp::answer(&message, ask) {
                Ok(Some(answer)) => give(Ok(answer)),
                Ok(None) => refuse("202 Accepted"),
                Err(e) => give(Err(e)),
            }
        }
        (_, "/mcp") => refuse("405 Method Not Allowed"),
        ("GET", "/api/me") => give(ask(Want::Hello)),
        ("GET", "/api/actions") => give(ask(Want::Actions)),
        ("GET", path) if path == "/api/look" || path.starts_with("/api/look/") => {
            give(ask(Want::Look(path["/api/look".len()..].to_string())))
        }
        ("POST", "/api/run") => {
            let task = serde_json::from_slice::<Value>(body).ok();
            let task = task.and_then(|b| Some(b.get("task")?.as_str()?.to_string()));
            match parse_command(body) {
                Some(Call::Command { lines, .. }) => give(ask(Want::Run { lines, task })),
                _ => refuse("400 Bad Request"),
            }
        }
        _ => refuse("404 Not Found"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Level {
    variable: u16,
    /// Percent.
    level: f64,
    name: Option<String>,
    opened: Option<u64>,
}

fn parse_level(body: &[u8]) -> Option<Call> {
    let Level {
        variable,
        level,
        name,
        opened,
    } = serde_json::from_slice(body).ok()?;
    (0.0..=100.0).contains(&level).then_some(Call::Variable {
        number: variable,
        level: (level * 655.35).round() as u16,
        name,
        opened,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Heard {
    source: String,
    /// Beats per minute.
    tempo: f64,
    beat: f64,
    within: u8,
    ago_us: u64,
    opened: Option<u64>,
}

/// An object with all of [`Heard`], where `opened` can be left out, and nothing
/// else.
fn parse_sync(body: &[u8]) -> Option<Call> {
    // Serde would also take the values in an array, without their names.
    if !body.trim_ascii_start().starts_with(b"{") {
        return None;
    }
    let heard: Heard = serde_json::from_slice(body).ok()?;
    let source = tempo_source(&heard.source).filter(|s| *s != TempoSource::Hand)?;
    let tempo = heard.tempo * SPEED_UNIT;
    let right = (f64::from(MIN_TEMPO)..=f64::from(MAX_TEMPO)).contains(&tempo)
        && heard.beat.is_finite()
        && [1, 4].contains(&heard.within)
        && heard.ago_us <= 1_000_000;
    right.then_some(Call::Sync {
        at: Timing {
            source,
            tempo: tempo.round() as u16,
            beat: heard.beat,
            within: heard.within,
            ago_us: heard.ago_us,
        },
        opened: heard.opened,
    })
}

#[derive(Deserialize)]
struct NewPages {
    known: u64,
    pages: Vec<Page>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wish {
    plugin: String,
    #[serde(default)]
    set: Map<String, Value>,
    #[serde(default, rename = "do")]
    act: Option<Value>,
}

fn parse_file(path: &str, file: Vec<u8>) -> Option<Call> {
    if let Some(query) = path.strip_prefix("/plugin") {
        let name = query.strip_prefix("?name=")?;
        let (name, install) = match name.strip_suffix("&install") {
            Some(name) => (name, true),
            None => (name, false),
        };
        return Some(Call::Plugin {
            file,
            name: name.to_string(),
            install,
        });
    }
    let mode = match path.split_once('?') {
        None => None,
        Some((_, query)) => Some(query.strip_prefix("mode=")?.parse().ok()?),
    };
    Some(Call::Gdtf { file, mode })
}

/// Whether it can be a command.
pub(crate) fn is_line(line: &str) -> bool {
    // Only a note can have more than one line.
    let note = line.starts_with("note ");
    !line.contains(|c: char| c.is_control() && !(note && c == '\n'))
}

fn parse_command(body: &[u8]) -> Option<Call> {
    let body: Value = serde_json::from_slice(body).ok()?;
    let lines = body.get("lines")?.as_array()?.iter();
    let lines = lines.map(|l| Some(l.as_str().filter(|l| is_line(l))?.to_string()));
    let gesture = match body.get("gesture") {
        None | Some(Value::Null) => None,
        Some(g) => Some(g.as_u64()?),
    };
    Some(Call::Command {
        lines: lines.collect::<Option<_>>()?,
        gesture,
    })
}
