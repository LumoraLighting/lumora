//! Plays a cue list on a rig from the keyboard. See `rigs/iforte-ltx-24`.
//!
//! A dry run unless both `--send` and `--interface` are given.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::BufRead;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use lumora_engine::output::{Config, Destination, Output, SACN_PORT};
use lumora_engine::runner::{Reply, Runner, HELP};

const USAGE: &str = "usage: lumora-play --rig DIR --profile FILE [--cues FILE] [--fade SECONDS] [--rate HZ]
                   [--send --interface ADDRESS [--unicast ADDRESS[:PORT]]]

DIR holds patch.json, fixtures.json and cues.json. Nothing is sent without --send.
--cues is your own show, used instead of cues.json. A new file starts empty.
--interface is the IPv4 address of the network card to send from.
--unicast sends to one receiver instead of sACN multicast.
--fade is the time for release and cues without their own, default 3. --rate is 1 to 44, default 40.";

struct Args {
    rig: PathBuf,
    profile: PathBuf,
    cues: Option<PathBuf>,
    fade_us: i64,
    rate: u32,
    send: bool,
    interface: Option<Ipv4Addr>,
    unicast: Option<SocketAddrV4>,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut rig, mut profile, mut cues) = (None, None, None);
    let (mut interface, mut unicast) = (None, None);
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
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let start = Instant::now();
    let now_us = || i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX);
    let period = Duration::from_secs(1) / args.rate;
    let mut next = start;
    let mut problem: Option<String> = None;
    let mut shown: Option<String> = None;
    loop {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                match runner.command(&line, now_us()) {
                    Ok(Reply::Quit) => break,
                    Ok(Reply::Text(t)) => println!("{t}"),
                    Ok(Reply::Save(file)) => {
                        let result = save_path(show.as_ref(), file)
                            .and_then(|path| save(&path, &runner.show()).map(|_| path));
                        match result {
                            Ok(path) => {
                                println!("saved {}", path.display());
                                runner.saved();
                                show = Some(path);
                            }
                            Err(e) => println!("error: {e}"),
                        }
                    }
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
            // End of input.
            Err(RecvTimeoutError::Disconnected) => {
                if !runner.is_saved() {
                    println!("warning: the cues were not saved");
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
