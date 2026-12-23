//! Plays a cue list on a rig from the keyboard. See `rigs/iforte-ltx-24`.
//!
//! A dry run unless both `--send` and `--interface` are given.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::BufRead;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use lumora_engine::output::{Config, Destination, Output, SACN_PORT};
use lumora_engine::runner::{Reply, Runner, HELP};
use lumora_engine::web::{self, Call};
use serde_json::{json, Value};

const USAGE: &str = "usage: lumora-play --rig DIR --profile FILE [--cues FILE] [--fade SECONDS] [--rate HZ] [--ui PORT]
                   [--send --interface ADDRESS [--unicast ADDRESS[:PORT]]]

DIR holds patch.json, fixtures.json and cues.json. Nothing is sent without --send.
--cues is your own show, used instead of cues.json. A new file starts empty.
--interface is the IPv4 address of the network card to send from.
--unicast sends to one receiver instead of sACN multicast.
--fade is the time for release and cues without their own, default 3. --rate is 1 to 44, default 40.
--ui serves a control page to browsers on this computer only, for example --ui 7070.";

struct Args {
    rig: PathBuf,
    profile: PathBuf,
    cues: Option<PathBuf>,
    fade_us: i64,
    rate: u32,
    send: bool,
    interface: Option<Ipv4Addr>,
    unicast: Option<SocketAddrV4>,
    ui: Option<u16>,
}

/// Something for the main loop to do between frames.
enum Event {
    Line(String),
    EndOfInput,
    Web(Call, mpsc::Sender<Result<Value, String>>),
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut rig, mut profile, mut cues) = (None, None, None);
    let (mut interface, mut unicast, mut ui) = (None, None, None);
    let (mut fade_us, mut rate, mut send) = (3_000_000, 40, false);
    while let Some(name) = args.next() {
        if name == "--send" {
            send = true;
            continue;
        }
        if ![
            "--rig",
            "--profile",
            "--cues",
            "--fade",
            "--rate",
            "--interface",
            "--unicast",
            "--ui",
        ]
        .contains(&name.as_str())
        {
            return Err(format!("unknown option {name}"));
        }
        let value = args.next().ok_or(format!("{name} needs a value"))?;
        let bad = || format!("invalid value for {name}: {value}");
        match name.as_str() {
            "--rig" => rig = Some(PathBuf::from(&value)),
            "--profile" => profile = Some(PathBuf::from(&value)),
            "--cues" => cues = Some(PathBuf::from(&value)),
            "--fade" => {
                let s: f64 = value.parse().map_err(|_| bad())?;
                if !(0.0..=3600.0).contains(&s) {
                    return Err(bad());
                }
                fade_us = (s * 1e6) as i64;
            }
            "--rate" => {
                rate = value.parse().map_err(|_| bad())?;
                if !(1..=44).contains(&rate) {
                    return Err(bad());
                }
            }
            "--ui" => ui = Some(value.parse().map_err(|_| bad())?),
            "--interface" => interface = Some(value.parse().map_err(|_| bad())?),
            _ => {
                let with_port = value.parse::<SocketAddrV4>();
                let plain = value.parse().map(|ip| SocketAddrV4::new(ip, SACN_PORT));
                unicast = Some(with_port.or(plain).map_err(|_| bad())?);
            }
        }
    }
    if send && interface.is_none() {
        return Err("--send needs --interface".into());
    }
    Ok(Args {
        rig: rig.ok_or("--rig is missing")?,
        profile: profile.ok_or("--profile is missing")?,
        cues,
        fade_us,
        rate,
        send,
        interface,
        unicast,
        ui,
    })
}

/// A random version 4 UUID, new for each run.
fn cid() -> [u8; 16] {
    let random = || u128::from(RandomState::new().build_hasher().finish());
    let mut out = (random() << 64 | random()).to_be_bytes();
    out[6] = out[6] & 0x0F | 0x40;
    out[8] = out[8] & 0x3F | 0x80;
    out
}

/// Write through a temporary file, so a failure cannot damage an old show.
fn save(path: &Path, show: &str) -> Result<(), String> {
    let write = || {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(".tmp");
        std::fs::write(&temporary, show)?;
        std::fs::rename(&temporary, path)
    };
    write().map_err(|e| format!("not saved: {}: {e}", path.display()))
}

/// Where `save` or `save FILE` goes. Another show is never overwritten.
fn save_path(current: Option<&PathBuf>, file: Option<String>) -> Result<PathBuf, String> {
    match (file.map(PathBuf::from), current) {
        (None, Some(current)) => Ok(current.clone()),
        (None, None) => Err("give a file name, for example save shows/my-show.json".into()),
        (Some(new), current) if new.exists() && current != Some(&new) => {
            Err(format!("{} already exists, choose another", new.display()))
        }
        (Some(new), _) => Ok(new),
    }
}

/// Save the show and return the reply. `current` is the file it belongs to.
fn save_show(
    runner: &mut Runner,
    current: &mut Option<PathBuf>,
    file: Option<String>,
) -> Result<String, String> {
    let path = save_path(current.as_ref(), file)?;
    save(&path, &runner.show())?;
    runner.saved();
    let reply = format!("saved {}", path.display());
    *current = Some(path);
    Ok(reply)
}

/// Serve the control page. Its calls are answered by the main loop.
fn serve(port: u16, events: mpsc::Sender<Event>) -> Result<(), String> {
    let failed = |e| format!("--ui {port}: {e}");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(failed)?;
    let address = listener.local_addr().map_err(failed)?;
    web::serve(listener, move |call| {
        let gone = "Lumora is not answering";
        let (reply, answer) = mpsc::channel();
        events.send(Event::Web(call, reply)).map_err(|_| gone)?;
        let wait = Duration::from_secs(5);
        answer.recv_timeout(wait).map_err(|_| gone)?
    })
    .map_err(failed)?;
    println!("Control page: http://{address}/");
    Ok(())
}

fn run(args: Args) -> Result<(), String> {
    let read =
        |p: PathBuf| std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()));
    // The rig's own cues are an example, so `save` does not go there.
    let mut show = args.cues;
    let cues = match &show {
        Some(file) if !file.exists() => {
            println!("New show: {}", file.display());
            "[]".to_string()
        }
        Some(file) => read(file.clone())?,
        None => read(args.rig.join("cues.json"))?,
    };
    let mut runner = Runner::load(
        &read(args.rig.join("patch.json"))?,
        &read(args.rig.join("fixtures.json"))?,
        &read(args.profile)?,
        &cues,
        args.fade_us,
    )?;
    let universes = runner.universes();
    match args.interface {
        Some(interface) if args.send => {
            let mut config = Config::new(interface, universes.clone(), cid());
            let to = match args.unicast {
                Some(to) => {
                    config.destination = Destination::Unicast(to);
                    to.to_string()
                }
                None => "multicast".to_string(),
            };
            let mut output = Output::new(config).map_err(|e| e.to_string())?;
            output.enable();
            runner.attach(output);
            println!("SENDING sACN universes {universes:?} from {interface} to {to}");
        }
        _ => println!("Dry run: universes {universes:?}, nothing is sent"),
    }
    println!("{HELP}");

    let (tx, rx) = mpsc::channel();
    if let Some(port) = args.ui {
        serve(port, tx.clone())?;
    }
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(Event::Line(line)).is_err() {
                break;
            }
        }
        let _ = tx.send(Event::EndOfInput);
    });

    let start = Instant::now();
    let now_us = || i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX);
    let period = Duration::from_secs(1) / args.rate;
    let mut next = start;
    let mut problem: Option<String> = None;
    let mut shown: Option<String> = None;
    loop {
        // A frame that is due goes first, however many events are waiting.
        let left = next.saturating_duration_since(Instant::now());
        let event = if left.is_zero() {
            Err(RecvTimeoutError::Timeout)
        } else {
            rx.recv_timeout(left)
        };
        match event {
            Ok(Event::Web(call, reply)) => {
                let result = match call {
                    Call::State => runner.view(now_us()).map(|mut view| {
                        view["file"] = json!(show.as_ref().map(|p| p.display().to_string()));
                        view["problem"] = json!(problem);
                        view
                    }),
                    Call::Command { lines, gesture } => {
                        let mut run =
                            |line: &String| match runner.command_in(gesture, line, now_us())? {
                                Reply::Quit => Err("quit in the terminal".to_string()),
                                Reply::Text(t) => Ok(t),
                                Reply::Save(file) => save_show(&mut runner, &mut show, file),
                            };
                        let replies: Result<Vec<String>, String> =
                            lines.iter().map(&mut run).collect();
                        replies.map(|r| json!({ "reply": r.last() }))
                    }
                };
                // The browser may have given up.
                let _ = reply.send(result);
            }
            Ok(Event::Line(line)) => {
                match runner.command(&line, now_us()) {
                    Ok(Reply::Quit) => break,
                    Ok(Reply::Text(t)) => println!("{t}"),
                    Ok(Reply::Save(file)) => match save_show(&mut runner, &mut show, file) {
                        Ok(reply) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Err(e) => println!("error: {e}"),
                }
                shown = runner.cue().map(str::to_string);
            }
            Err(RecvTimeoutError::Timeout) => {
                // Report a problem once, not on every frame.
                let result = runner.tick(now_us()).err();
                if result != problem {
                    match &result {
                        Some(e) => println!("error: {e}"),
                        None => println!("output works again"),
                    }
                    problem = result;
                }
                if runner.cue() != shown.as_deref() {
                    // A cue started by itself.
                    if let Ok(Reply::Text(t)) = runner.command("s", now_us()) {
                        println!("{t}");
                    }
                    shown = runner.cue().map(str::to_string);
                }
                next += period;
                let now = Instant::now();
                if next < now {
                    // After a stall, carry on from now instead of catching up.
                    next = now + period;
                }
            }
            Ok(Event::EndOfInput) | Err(RecvTimeoutError::Disconnected) => {
                if !runner.is_saved() {
                    println!("warning: the show was not saved");
                }
                break;
            }
        }
    }
    runner.stop()
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
