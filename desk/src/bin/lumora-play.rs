//! Makes and plays a show from the keyboard and a control page. See
//! `rigs/iforte-ltx-24`.
//!
//! The light comes from an engine, which is this program once more, started with
//! `--engine`. With `--send` it goes on if this one crashes, and the next start
//! finds it again.
//!
//! A dry run unless both `--send` and `--interface` are given.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use jiff::Timestamp;
use lumora_desk::apps::{self, Apps, Right};
use lumora_desk::artnet_time;
use lumora_desk::autosave::{self, write_file, Found, Writer};
use lumora_desk::calendar::{Light, Memory};
use lumora_desk::colour_import::Imported as Brought;
use lumora_desk::colour_library::{self, Library};
use lumora_desk::controls::Feed;
use lumora_desk::earlier;
use lumora_desk::folders::{home, load_types, type_name, Folders, Profiles};
use lumora_desk::follow;
use lumora_desk::gdtf::{self, Imported};
use lumora_desk::history::{self, Packer};
use lumora_desk::midi::{self, Watcher};
use lumora_desk::mvr;
use lumora_desk::osc;
use lumora_desk::package::Package;
use lumora_desk::plugins::Host;
use lumora_desk::runner::{Reply, Runner, SheetJob};
use lumora_desk::sound;
use lumora_desk::users::{self, Users};
use lumora_desk::web::{self, Call};
use lumora_engine::client::{Client, LOST};
use lumora_engine::guard;
use lumora_engine::offer::can_offer_at;
use lumora_engine::output::SACN_PORT;
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Units};
use lumora_engine::wire::{Config, Offer, Patched, Readiness, Second, Send, Standby};
use serde_json::{json, Value};

use lumora_desk::{news, start};
use std::sync::atomic::AtomicBool;

// Dynamic values include commands, plugin replies and credentials. Only
// persist the fixed part of a diagnostic, never its untrusted arguments.
macro_rules! println {
    ($fmt:literal $(,$arg:expr)* $(,)?) => {
        if start::app() {
            let prefix = $fmt.split('{').next().unwrap_or_default().trim();
            start::log(if prefix.is_empty() { "Desk message (details private)" } else { prefix });
        } else {
            std::println!($fmt $(,$arg)*)
        }
    };
}

static END: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
fn signals() -> Result<(), String> {
    extern "C" fn end(_: i32) {
        END.store(true, Ordering::Relaxed);
    }
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    for sig in [2, 15] {
        // SAFETY: SIGINT and SIGTERM use the C ABI. The handler only
        // stores a lock-free flag. The desk thread does all cleanup.
        if unsafe { signal(sig, end) } == usize::MAX {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    Ok(())
}

enum Page {
    Terminal(u16),
    App(start::Instance, TcpListener),
}

fn app() -> Result<(), String> {
    let dir = home()?;
    let failed = |e| format!("Cannot start Lumora in {}: {e}", dir.display());
    match start::launch(&dir).map_err(failed)? {
        start::Launch::Already(port) => {
            let url = format!("http://127.0.0.1:{port}/");
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            if !Command::new(opener)
                .arg(&url)
                .status()
                .map_err(failed)?
                .success()
            {
                return Err(format!("Open {url} in your browser"));
            }
            Ok(())
        }
        start::Launch::First(instance, listener) => {
            start::logging(&dir).map_err(failed)?;
            #[cfg(unix)]
            signals()?;
            let args = parse(std::iter::empty())?;
            run(args, Some(Page::App(instance, listener)))
        }
    }
}

const USAGE: &str = "usage: lumora-play [--rig DIR] [--profile FILE] [--cues FILE] [--fade SECONDS] [--rate HZ] [--ui PORT [--network ADDRESS [--network ADDRESS]]]
                   [--send --interface ADDRESS [--second ADDRESS] [--unicast ADDRESS[:PORT][,ADDRESS[:PORT]]] [--priority N]] [--offer ADDRESS:PORT [--offer ADDRESS:PORT]]
       lumora-play --backup ADDRESS:PORT [--backup ADDRESS:PORT] --key KEY [--rate HZ] [--send --interface ADDRESS [--second ADDRESS] [--unicast ADDRESS[:PORT][,ADDRESS[:PORT]]]]
       lumora-play --stop-engine | --stop-backup

Nothing is sent without --send.
--rig is a folder with patch.json, fixtures.json and cues.json, where all units have the type in --profile.
A show with a patch of its own does not use it. Without --rig, a new show has no units until you patch some.
All types in the folder of --profile can be patched. Without --profile that is the folder profiles.
--cues is your own show, used instead of cues.json. A new file starts empty.
Unsaved changes to it are kept in FILE.autosave and come back after a crash. What Undo needs, and who changed what, is in FILE.history.
--interface is the IPv4 address of the network card to send from.
Without --unicast, the show says where each universe goes, see output. In a new show that is sACN multicast.
--unicast sends everything to one receiver only, as sACN, whatever the show says.
--second is the IPv4 address of a second network card, which everything is sent from too, with the same sACN source and sequence numbers. A card that fails or is missing is named, does not stop the other and is tried again every second. networks shows both, and network 1 off or network 2 off tries the other one alone before a show.
A receiver can have another address on the second network: --unicast FIRST,SECOND, or in the show output 1 sacn FIRST,SECOND. Without one, the same address is used on both.
--priority is the sACN priority of everything that is sent, 0 to 200, default 100.
--fade is the time for release and cues without their own, default 3. --rate is 1 to 44, default 40.
--app starts a dry run without a terminal, on 127.0.0.1 from port 7070.
--ui serves a control page to browsers on this computer only, for example --ui 7070.
--network also serves it on this address of this computer, for users on the network, each with their key, see user. Nothing of it is encrypted.
--offer, --backup and --network can each be given twice, with one address for each of two networks. A backup is connected on both, uses what comes first, and takes the main computer for gone only when it hears it on neither.
--offer listens on this address of this computer for backups, and prints the key that they need. The key is kept in the file offer-key next to the engine's files. Deleting it gives a new one, but a backup with the old key may hold the light: see to the backup first.
A backup gets the show and what is live, and can change nothing while this computer sends. Nothing of it is encrypted.
With --offer and --send, nothing is sent for up to five seconds after the start, or after this computer has not run for more than two seconds, for example after sleep. If a backup says that it has the light,
nothing is sent until you type main take here, which gets the show and what is live from it. main take anyway takes over also if the show here differs, or sends what is here if the backup is not heard.
OSC is not listened for until you say so, for example osc on 9000.
MIDI inputs are used once you choose them, see midi, midi NAME on, midi clock NAME and timecode NUMBER source mtc NAME. The show keeps the choice.
Art-Net timecode is heard once a track uses it, see timecode NUMBER source artnet CARD, where CARD is the IPv4 address of the network card to listen on. It takes UDP port 6454.
--backup follows a main computer that was started with --offer at that address, with the key that it printed. It sends the same as that one, only as sACN and with a priority one lower,
so universes that the show sends only as Art-Net are not backed up. It takes no commands that change the light, and goes on by itself when the main computer is gone. A copy of the show is kept in the folder backup next to the engine's files.
backup take in its terminal, with the main computer stopped, makes it an ordinary desk with that copy, which sends with the priority of the main computer, and as Art-Net what the show sends so, unless --unicast was given.
As a backup, it is ended only by q: when input ends it goes on until killed, and --stop-engine then ends its engine. It has no control page and offers nothing to backups.
Values that plugins hold on the main computer are not backed up. The main computer lets in one connected backup that sends at a time; the engine of one that has lost its connection or its program can still send. Only q ends what a backup sends: without input it goes on until killed, and --stop-backup ends its engine.
An engine that crashes is started again. The engine that sends goes on if this program crashes or is stopped with Ctrl-C. Start it again with the same
show to take over, or use --stop-engine to end it. q ends both.";

struct Args {
    rig: Option<PathBuf>,
    profile: Option<PathBuf>,
    cues: Option<PathBuf>,
    fade_us: i64,
    rate: u32,
    send: bool,
    interface: Option<Ipv4Addr>,
    second: Option<Ipv4Addr>,
    /// And its address on the second network.
    unicast: Option<(SocketAddrV4, Option<SocketAddrV4>)>,
    priority: u8,
    ui: Option<u16>,
    network: Option<IpAddr>,
    offer: Option<SocketAddr>,
    /// Those on a second network.
    second_network: Option<IpAddr>,
    second_offer: Option<SocketAddr>,
}

/// Something for the main loop to do between frames.
enum Event {
    Line(String),
    EndOfInput,
    Web(Call, mpsc::Sender<Result<Value, String>>),
    NewType(String, Profile, mpsc::Sender<Result<Value, String>>),
    /// Emitter data is in the colour library, which is to be read again.
    StoredColour(mpsc::Sender<Result<Value, String>>),
    /// Whether a plugin with this name can be installed.
    Offer(String, mpsc::Sender<Result<Value, String>>),
    /// The plugin that is unpacked in this folder.
    Install(String, PathBuf, mpsc::Sender<Result<Value, String>>),
    /// The fixtures of an MVR file, for their places.
    Places(Vec<mvr::Fixture>, mpsc::Sender<Result<Value, String>>),
    /// An OSC message waits to be done.
    Osc,
    /// Something from a MIDI input waits to be done.
    Midi,
    /// Art-Net timecode waits to be taken.
    Artnet,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let (mut rig, mut profile, mut cues) = (None, None, None);
    let (mut interface, mut unicast, mut ui) = (None, None, None);
    let (mut network, mut offer, mut second) = (None, None, None);
    let (mut second_network, mut second_offer) = (None, None);
    let mut priority = 100;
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
            "--second",
            "--unicast",
            "--priority",
            "--ui",
            "--network",
            "--offer",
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
            "--network" => {
                let address = value.parse().ok().filter(|a| web::can_serve_at(*a));
                one_or_two(
                    &name,
                    &mut network,
                    &mut second_network,
                    address.ok_or_else(bad)?,
                )?;
            }
            "--offer" => {
                let address = value.parse::<SocketAddr>().ok();
                let fits = |a: &SocketAddr| a.port() != 0 && can_offer_at(a.ip());
                let address = address.filter(fits).ok_or_else(bad)?;
                one_or_two(&name, &mut offer, &mut second_offer, address)?;
            }
            "--interface" => interface = Some(value.parse().map_err(|_| bad())?),
            "--second" => second = Some(value.parse().map_err(|_| bad())?),
            "--priority" => {
                priority = value.parse().ok().filter(|p| *p <= 200).ok_or_else(bad)?;
            }
            _ => unicast = Some(receivers(&value).ok_or_else(bad)?),
        }
    }
    check_second(interface, second, unicast)?;
    if network.is_some() && ui.is_none() {
        return Err("--network needs --ui".into());
    }
    if send && interface.is_none() {
        return Err("--send needs --interface".into());
    }
    if rig.is_some() != profile.is_some() {
        return Err("--rig and --profile belong together".into());
    }
    if rig.is_none() && cues.is_none() && !start::app() {
        return Err("give a show with --cues, or --rig and --profile".into());
    }
    Ok(Args {
        rig,
        profile,
        cues,
        fade_us,
        rate,
        send,
        interface,
        second,
        unicast,
        priority,
        ui,
        network,
        offer,
        second_network,
        second_offer,
    })
}

/// An option that can be given twice, once for each network.
fn one_or_two<T: PartialEq>(
    name: &str,
    first: &mut Option<T>,
    second: &mut Option<T>,
    value: T,
) -> Result<(), String> {
    if first.is_none() {
        *first = Some(value);
    } else if first.as_ref() == Some(&value) {
        return Err(format!("{name} was given twice with the same address"));
    } else if second.replace(value).is_some() {
        return Err(format!("{name} can be given twice at most"));
    }
    Ok(())
}

/// The arguments of a backup. All that is not named here is refused, so that
/// nothing that could change the light gets in.
fn parse_backup(mut args: impl Iterator<Item = String>) -> Result<follow::Options, String> {
    let (mut address, mut key, mut interface, mut unicast) = (None, None, None, None);
    let (mut rate, mut send, mut second) = (40, false, None);
    let mut second_address = None;
    while let Some(name) = args.next() {
        if name == "--send" {
            send = true;
            continue;
        }
        let known = [
            "--backup",
            "--key",
            "--rate",
            "--interface",
            "--second",
            "--unicast",
        ];
        if !known.contains(&name.as_str()) {
            return Err(format!("{name} cannot be used with --backup"));
        }
        let value = args.next().ok_or(format!("{name} needs a value"))?;
        // The value can be the key.
        let bad = || format!("invalid value for {name}");
        match name.as_str() {
            "--backup" => {
                let at = value.parse::<SocketAddr>().ok();
                let at = at.filter(|a| a.port() != 0).ok_or_else(bad)?;
                one_or_two(&name, &mut address, &mut second_address, at)?;
            }
            "--key" => key = Some(value),
            "--rate" => {
                let hz = value.parse().ok().filter(|r| (1..=44).contains(r));
                rate = hz.ok_or_else(bad)?;
            }
            "--interface" => interface = Some(value.parse().map_err(|_| bad())?),
            "--second" => second = Some(value.parse().map_err(|_| bad())?),
            _ => unicast = Some(receivers(&value).ok_or_else(bad)?),
        }
    }
    check_second(interface, second, unicast)?;
    if send && interface.is_none() {
        return Err("--send needs --interface".into());
    }
    let send = interface.filter(|_| send);
    Ok(follow::Options {
        address: address.ok_or("--backup needs a value")?,
        second_address,
        key: key.ok_or("--backup needs --key with the key that the main computer printed")?,
        send: send.map(|interface| (interface, unicast.map(|u| u.0))),
        second: send.and(two_cards(second, unicast)),
        rate,
        home: home()?,
        engine_file: backup_engine_file()?,
        taken_file: engine_file()?,
    })
}

/// What `--second` needs, and what needs it.
fn check_second(
    interface: Option<Ipv4Addr>,
    second: Option<Ipv4Addr>,
    unicast: Option<(SocketAddrV4, Option<SocketAddrV4>)>,
) -> Result<(), String> {
    match second {
        None if unicast.is_some_and(|u| u.1.is_some()) => {
            Err("a second address in --unicast needs --second".into())
        }
        None => Ok(()),
        Some(_) if interface.is_none() => Err("--second needs --interface".into()),
        Some(second) if interface == Some(second) => {
            Err("--second must be another network card than --interface".into())
        }
        Some(_) => Ok(()),
    }
}

fn two_cards(
    second: Option<Ipv4Addr>,
    unicast: Option<(SocketAddrV4, Option<SocketAddrV4>)>,
) -> Option<Second> {
    second.map(|interface| Second {
        interface,
        to: unicast.and_then(|u| u.1),
    })
}

/// The receiver for `--unicast`, and after a comma its address on the second
/// network.
fn receivers(value: &str) -> Option<(SocketAddrV4, Option<SocketAddrV4>)> {
    match value.split_once(',') {
        None => Some((receiver(value)?, None)),
        Some((first, second)) => Some((receiver(first)?, Some(receiver(second)?))),
    }
}

/// A receiver for `--unicast`, with the usual port if none is given.
fn receiver(value: &str) -> Option<SocketAddrV4> {
    let with_port = value.parse::<SocketAddrV4>();
    let plain = value.parse().map(|ip| SocketAddrV4::new(ip, SACN_PORT));
    with_port.or(plain).ok()
}

/// Do what the user wants with OSC.
fn order_osc(
    osc: &mut osc::Listener,
    runner: &mut Runner,
    order: osc::Order,
) -> Result<String, String> {
    let reply = osc.order(order, runner.osc_inputs());
    if osc.take_closed() {
        for wrong in runner.let_go_osc(0) {
            println!("error: {wrong}");
        }
    }
    reply
}

/// Where `save` or `save FILE` goes. Another show is never overwritten.
/// Also drops what a program that was removed had in the runner.
fn order_apps(
    apps: &mut Apps,
    runner: &mut Runner,
    order: apps::Order,
) -> Result<(String, Option<String>), String> {
    let removed = match &order {
        apps::Order::Remove(name) => Some(name.clone()),
        _ => None,
    };
    let done = apps.order(order)?;
    if let Some(name) = removed {
        runner.forget_program(&name);
    }
    Ok(done)
}

fn order_users(
    users: &Users,
    runner: &mut Runner,
    order: users::Order,
) -> Result<(String, Option<String>), String> {
    let removed = match &order {
        users::Order::Remove(name) => Some(name.clone()),
        _ => None,
    };
    let done = users.order(order)?;
    if let Some(name) = removed {
        runner.forget_user(&name);
    }
    Ok(done)
}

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

/// How the engine knows a show.
fn id_of(file: &Path) -> String {
    let id = std::path::absolute(file).unwrap_or(file.to_path_buf());
    id.display().to_string()
}

/// What stays the same from show to show.
struct Base {
    /// For shows without a patch of their own.
    units: Units,
    profile: Option<PathBuf>,
    fade_us: i64,
    /// For the list of what was changed.
    who: String,
}

impl Base {
    fn load(&self, show: &str) -> Result<Runner, String> {
        let rig = Rig {
            units: self.units.clone(),
            // Some may have been imported since the last time.
            types: load_types(self.profile.as_ref())?,
        };
        let mut runner = Runner::open(rig, show, self.fade_us)?;
        runner.set_who(&self.who);
        Ok(runner)
    }
}

/// Go over to the show in `file`. If that fails, the one that is open stays.
fn open_show(
    base: &Base,
    runner: &mut Runner,
    current: &mut Option<PathBuf>,
    changes: &mut Changes,
    file: String,
) -> Result<String, String> {
    let path = PathBuf::from(file);
    if !path.is_file() {
        return Err(format!("there is no show {}", path.display()));
    }
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let same = current.as_ref().is_some_and(|c| real(c) == real(&path));
    changes.remember(runner, current.as_deref());
    // An autosave that is about to go must not come back.
    changes.writer.wait();
    let mut next = base.load(&read(path.clone())?)?;
    let lost = recall(&mut next, &path);
    let (kept, note) = match same {
        // The user does not want what is in it.
        true => (false, None),
        false => recover(&mut next, &path, |text| base.load(text).map(|_| ()))?,
    };
    runner.change_show(next, &id_of(&path), 0)?;
    changes.forget(current.as_deref());
    changes.follow(kept);
    let reply = format!("opened {}. It waits for go", path.display());
    *current = Some(path);
    let notes = [Some(reply), lost, note];
    Ok(notes.into_iter().flatten().collect::<Vec<_>>().join(". "))
}

/// Make an empty show in `file` and go over to it.
fn new_show(
    base: &Base,
    runner: &mut Runner,
    current: &mut Option<PathBuf>,
    changes: &mut Changes,
    file: String,
    lamps: bool,
) -> Result<String, String> {
    let text = runner.blank(lamps).dumps();
    let path = begin_show(base, runner, current, changes, file, &text)?;
    Ok(match lamps {
        true => format!("new show {} with the same lamps", path.display()),
        false => format!("new show {}. Patch some lamps to begin", path.display()),
    })
}

/// The versions of the show that is open.
fn versions(current: Option<&PathBuf>) -> Result<(&PathBuf, Vec<u64>), String> {
    let show = current.ok_or("the show has no file yet, so there are no earlier versions")?;
    let found = earlier::list(show).map_err(|e| format!("earlier versions: {e}"))?;
    Ok((show, found))
}

fn list_versions(current: Option<&PathBuf>) -> Result<String, String> {
    let (show, found) = versions(current)?;
    if found.is_empty() {
        return Ok(format!("no earlier versions of {}", show.display()));
    }
    let now = std::time::SystemTime::now();
    let line = |(i, v): (usize, &u64)| format!("{}: saved {}", i + 1, earlier::ago(*v, now));
    let lines: Vec<String> = found.iter().enumerate().map(line).collect();
    Ok(lines.join("\n"))
}

/// Go over to a copy of an earlier version. `version` is its place in the list,
/// or when it was saved.
fn open_version(
    base: &Base,
    runner: &mut Runner,
    current: &mut Option<PathBuf>,
    changes: &mut Changes,
    version: u64,
    file: String,
) -> Result<String, String> {
    let (show, found) = versions(current.as_ref())?;
    let place = usize::try_from(version).ok().and_then(|n| n.checked_sub(1));
    let version = place.and_then(|i| found.get(i)).copied().unwrap_or(version);
    let from = earlier::path(show, version);
    if version == 0 || !from.is_file() {
        return Err("there is no such version. earlier lists them".into());
    }
    let text = read(from)?;
    let path = begin_show(base, runner, current, changes, file, &text)?;
    Ok(format!(
        "opened the earlier version as {}. It waits for go",
        path.display()
    ))
}

/// Write a show to a new `file` and go over to it.
fn begin_show(
    base: &Base,
    runner: &mut Runner,
    current: &mut Option<PathBuf>,
    changes: &mut Changes,
    file: String,
    text: &str,
) -> Result<PathBuf, String> {
    let path = PathBuf::from(file);
    if path.exists() {
        return Err(format!("{} already exists, choose another", path.display()));
    }
    changes.remember(runner, current.as_deref());
    let next = base.load(text)?;
    let failed = |e| format!("not made: {}: {e}", path.display());
    write_file(&path, text).map_err(failed)?;
    if let Err(e) = runner.change_show(next, &id_of(&path), 0) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    changes.forget(current.as_deref());
    changes.writer.wait();
    // Of a show that had this name before. Usually there are none.
    let _ = autosave::set_aside(&autosave::path_for(&path));
    let _ = autosave::set_aside(&history::path_for(&path));
    changes.follow(false);
    if start::app() {
        let _ = news::saved(&path);
    }
    *current = Some(path.clone());
    Ok(path)
}

/// The shows next to the one that is open, the latest first.
fn list_shows(current: Option<&PathBuf>) -> Value {
    let folder = match current.and_then(|c| c.parent()) {
        Some(folder) if folder == Path::new("") => Path::new("."),
        Some(folder) => folder,
        None => Path::new("shows"),
    };
    // Other files can be there too, such as a patch.
    let is_show = |path: &Path| {
        let mut begin = String::new();
        let file = std::fs::File::open(path).map(|f| f.take(200));
        let read = file.and_then(|mut f| f.read_to_string(&mut begin));
        // The end can be in the middle of a letter.
        let begin: String = begin.split_whitespace().collect();
        read.is_ok() && (begin.starts_with("{\"cues\":") || begin.starts_with("[]"))
    };
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut found = Vec::new();
    for file in files {
        let path = file.path();
        if path.extension().is_none_or(|e| e != "json") || !is_show(&path) {
            continue;
        }
        let at = file.metadata().and_then(|m| m.modified()).ok();
        let at = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        found.push((at.map_or(0, |t| t.as_secs()), path));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let show = |(at, path): &(u64, PathBuf)| {
        json!({
            "file": path.display().to_string(),
            "name": path.file_stem().unwrap_or_default().to_string_lossy(),
            "changed": at,
            "open": current.is_some_and(|c| c.file_name() == path.file_name()),
        })
    };
    json!({
        "folder": folder.display().to_string(),
        "shows": found.iter().map(show).collect::<Vec<_>>(),
        "earlier": current.and_then(|c| earlier::list(c).ok()).unwrap_or_default(),
    })
}

/// Save the show and return the reply. `current` is the file it belongs to.
fn save_show(
    runner: &mut Runner,
    current: &mut Option<PathBuf>,
    changes: &mut Changes,
    file: Option<String>,
) -> Result<String, String> {
    let path = save_path(current.as_ref(), file)?;
    let text = runner.show();
    if start::app() {
        news::preserve(&path).map_err(|e| format!("Cannot keep the previous version: {e}"))?;
    }
    let kept = earlier::keep(&path, &text);
    if current.as_ref() != Some(&path) {
        // Of a show that had this name before. Usually there is none.
        let _ = autosave::set_aside(&history::path_for(&path));
    }
    // On the disk before the show, so that a crash now cannot part them.
    changes.remember(runner, Some(&path));
    changes.writer.wait();
    write_file(&path, &text).map_err(|e| format!("not saved: {}: {e}", path.display()))?;
    if start::app() {
        let _ = news::saved(&path);
    }
    runner.saved();
    runner.set_id(&id_of(&path));
    let reply = match kept {
        Ok(()) => format!("saved {}", path.display()),
        // The work now matters more than that.
        Err(e) => format!(
            "saved {}, but the version before it was not kept: {e}",
            path.display()
        ),
    };
    changes.forget(current.as_deref());
    if current.as_ref() != Some(&path) {
        // Changes to a show that had this name before. Usually there are none.
        let _ = autosave::set_aside(&autosave::path_for(&path));
    }
    *current = Some(path);
    Ok(reply)
}

/// How often the terminal looks at what the engine does.
const LOOK: Duration = Duration::from_millis(100);

/// Where an engine that sends says how to reach it. One place for all shows, so
/// that a forgotten one is found and there are never two.
fn engine_file() -> Result<PathBuf, String> {
    Ok(home()?.join("engine.json"))
}

/// That of a backup, which may run beside the main computer.
fn backup_engine_file() -> Result<PathBuf, String> {
    Ok(home()?.join("backup-engine.json"))
}

/// Start an engine for the show, or take over the one that already sends it.
/// Returns whether it was there.
fn begin(
    runner: &mut Runner,
    show: String,
    rate: u32,
    send: Option<Send>,
    offer: Option<SocketAddr>,
    second_offer: Option<SocketAddr>,
) -> Result<bool, String> {
    let file = engine_file();
    let offer = offer.map(new_offer).transpose()?;
    if backup_engine_file().is_ok_and(|f| f.exists()) {
        println!("Note: a backup may be sending on this computer, under what this sends");
    }
    let Some(send) = send else {
        // Looking must not disturb it.
        if file.is_ok_and(|f| f.exists()) {
            println!("Note: an engine may still be sending from an earlier start. This is a dry run and does not control it. --stop-engine ends it");
        }
        let client = launch(Config {
            show: show.clone(),
            rate,
            send: None,
            file: None,
            offer,
            second_offer,
            backup: false,
        })?;
        let offered = client.welcome.offer.clone();
        let second_offered = client.welcome.second_offer;
        let off = client.welcome.not_listening.clone();
        runner.connect(client)?;
        runner.set_id(&show);
        println!(
            "Dry run: universes {:?}, nothing is sent",
            runner.universes()
        );
        tell_offer(offered.as_ref(), second_offered, &off);
        return Ok(false);
    };
    let file = file?;
    let found = Client::find(&file)?;
    let resumed = found.is_some();
    let client = match found {
        Some(client) if client.welcome.show != show => {
            return Err(format!(
                "an engine is still sending {}. Open that show to take over, or end it with --stop-engine",
                client.welcome.show
            ));
        }
        Some(client) => client,
        None => {
            // Serialize startup with a desk enabling output on a running engine.
            let _lock = lumora_engine::server::claim_output(&home()?)?;
            // Of an engine that is gone.
            follow::forget_taken(&file);
            launch(Config {
                show: show.clone(),
                rate,
                send: Some(send.clone()),
                file: Some(file.clone()),
                offer: offer.clone(),
                second_offer,
                backup: false,
            })?
        }
    };
    let offered = client.welcome.offer.clone();
    let second_offered = client.welcome.second_offer;
    let off = client.welcome.not_listening.clone();
    let now = client.welcome.send.clone().unwrap_or(send.clone());
    runner.connect(client)?;
    runner.set_id(&show);
    // It may be that a backup has the light.
    let main = runner.backups().map_or(Standby::Sends, |(_, _, main)| main);
    let holds = waits(main) || main == Standby::Listens;
    if resumed {
        follow::tell_taken_again(&file);
        match holds {
            true => println!("The engine was still running"),
            false => println!("The engine was still running, and the light went on"),
        }
    }
    match holds {
        true => println!(
            "NOTHING IS SENT from this computer yet. Universes {:?} are to go {now}",
            runner.universes()
        ),
        false => println!("SENDING universes {:?} {now}", runner.universes()),
    }
    if now.to.is_none() {
        println!("{}", runner.outputs());
    }
    if now != send {
        println!("It keeps that until you quit with q. Then start again to send {send}");
    }
    tell_offer(offered.as_ref(), second_offered, &off);
    let asked = offer.map(|o| o.address);
    if asked != offered.map(|o| o.address) || second_offer != second_offered {
        println!("It keeps what it offers to backups until you quit with q. Then start again to change it");
    }
    Ok(resumed)
}

/// With the key of this computer, which stays the same, so that a backup can
/// reach a main computer that was started again.
fn new_offer(address: SocketAddr) -> Result<Offer, String> {
    let key = offer_key(&home()?.join("offer-key"))?;
    Ok(Offer { address, key })
}

/// The key in `file`, or a new one from the secure source of the system, in a
/// file that only this user can read.
fn offer_key(file: &Path) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("the key for backups, {}: {e}", file.display());
    match std::fs::read_to_string(file) {
        Ok(key) => {
            let key = key.trim();
            if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
                let file = file.display();
                return Err(format!("{file} is not a key. A backup may have the light: LOOK AT THE BACKUP COMPUTER first. Deleting the file gives a new key, which that backup does not have"));
            }
            #[cfg(unix)]
            std::fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o600))
                .map_err(failed)?;
            return Ok(key.to_ascii_lowercase());
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
        Err(_) => {}
    }
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("the system gives no random key: {e}"))?;
    let key: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    follow::write_private(file, &key).map_err(failed)?;
    Ok(key)
}

/// The only place where the key for backups is written.
fn tell_offer(offer: Option<&Offer>, second: Option<SocketAddr>, off: &[SocketAddr]) {
    if let Some(Offer { address, key }) = offer {
        let mut on = [Some(*address), second]
            .into_iter()
            .flatten()
            .filter(|a| !off.contains(a));
        match on.next() {
            Some(at) => println!("Backups can follow at {at} with the key {key}"),
            None => println!("Backups are to follow with the key {key}"),
        }
        if let Some(at) = on.next() {
            println!(
                "And at {at}, on the second network. A backup is given both, each with --backup"
            );
        }
        for at in off {
            println!("!!! NOT LISTENING for backups at {at}: the address cannot be had now. It is tried again every second");
        }
        println!("It is not encrypted, so others on the network can read the show and what is live. The key itself is not sent");
    }
}

fn launch(config: Config) -> Result<Client, String> {
    let program = std::env::current_exe().map_err(|e| format!("the engine did not start: {e}"))?;
    let mut program = Command::new(program);
    program.arg("--engine").env("LUMORA_HOME", home()?);
    Client::launch(program, &config)
}

/// At most this much work is lost in a crash.
const AUTOSAVE: Duration = Duration::from_secs(2);

/// Keeps the changes that are not saved in the autosave.
struct Changes {
    packer: Arc<Mutex<Packer>>,
    writer: Writer,
    /// Whether there is an autosave.
    kept: bool,
    revision: u64,
    next: Instant,
    /// The show file for backups, from the thread that writes it, if the engine
    /// offers its state.
    offer: Option<(mpsc::Sender<String>, mpsc::Receiver<String>)>,
    /// The latest of it, until the engine has it.
    unsent: Option<String>,
}

impl Changes {
    /// Keep the undo steps, so that they are there the next time.
    fn remember(&self, runner: &Runner, show: Option<&Path>) {
        let Some(show) = show else { return };
        let (now, packer) = (runner.history(), self.packer.clone());
        let pack = move || packer.lock().unwrap_or_else(|e| e.into_inner()).pack(now);
        self.writer.write_history(show, pack);
    }

    fn keep(&mut self, runner: &Runner, show: Option<&Path>) {
        // First, as what is not saved must have its place in it.
        self.remember(runner, show);
        let Some(show) = show else { return };
        self.revision = runner.revision();
        if runner.is_saved() {
            if std::mem::take(&mut self.kept) {
                self.writer.remove(show);
            }
            self.offer_saved(runner);
            return;
        }
        let now = runner.snapshot();
        let offer = self.offer.as_ref().map(|(tx, _)| tx.clone());
        self.writer.write(show, move || {
            let text = now.dumps();
            if let Some(offer) = offer {
                let _ = offer.send(text.clone());
            }
            text
        });
        self.kept = true;
    }

    /// The show as it is, for backups. The writer makes it into text, after what
    /// it has still to write, which is older.
    fn offer_saved(&self, runner: &Runner) {
        let Some((tx, _)) = &self.offer else { return };
        let (tx, now) = (tx.clone(), runner.snapshot());
        self.writer.run(move || {
            let _ = tx.send(now.dumps());
        });
    }

    /// Give the engine the latest show file, if it does not have it. While the
    /// engine is lost it is kept, and given to the one that starts again.
    fn offer_latest(&mut self, runner: &Runner) {
        if let Some(new) = self.offer.as_ref().and_then(|(_, rx)| rx.try_iter().last()) {
            self.unsent = Some(new);
        }
        let Some(text) = &self.unsent else { return };
        match runner.offer_file(text) {
            Err(e) if e == LOST => return,
            Err(e) => println!("error: the show file did not reach the backups: {e}"),
            Ok(()) => {}
        }
        self.unsent = None;
    }

    fn keep_now_and_then(&mut self, runner: &Runner, show: Option<&Path>) {
        let now = Instant::now();
        if runner.revision() != self.revision && now >= self.next {
            self.next = now + AUTOSAVE;
            self.keep(runner, show);
        }
    }

    /// Look after another show. `kept` says whether it has an autosave.
    fn follow(&mut self, kept: bool) {
        self.kept = kept;
        self.revision = u64::MAX;
        self.next = Instant::now();
    }

    fn forget(&mut self, show: Option<&Path>) {
        self.kept = false;
        if let Some(show) = show {
            self.writer.remove(show);
        }
    }
}

/// Whose changes they are.
fn who() -> String {
    let name = ["USER", "USERNAME"]
        .iter()
        .find_map(|n| std::env::var(n).ok());
    name.unwrap_or_default().chars().take(60).collect()
}

/// Take up the undo steps from the last time. Returns what the user should know.
fn recall(runner: &mut Runner, show: &Path) -> Option<String> {
    let path = history::path_for(show);
    // Of a show that is gone or was never saved.
    if !path.exists() || !(show.exists() || autosave::path_for(show).exists()) {
        return None;
    }
    let why = match read(path.clone()).and_then(|text| runner.remember(&text)) {
        Ok(true) => return None,
        Ok(false) => "the show was changed somewhere else".to_string(),
        Err(e) => e,
    };
    Some(match autosave::set_aside(&path) {
        Ok(kept) => format!(
            "Undo cannot go back to before now: {why}. The steps are in {}",
            kept.display()
        ),
        Err(e) => format!(
            "Undo cannot go back to before now: {why}. {}: {e}",
            path.display()
        ),
    })
}

/// Take up the changes from an earlier run that did not end well. `check` says
/// whether they fit this rig. Returns whether there is an autosave, and what the
/// user should know.
fn recover(
    runner: &mut Runner,
    show: &Path,
    check: impl Fn(&str) -> Result<(), String>,
) -> Result<(bool, Option<String>), String> {
    let path = autosave::path_for(show);
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let why = match autosave::find(show).map_err(failed)? {
        Found::Nothing => return Ok((false, None)),
        Found::Older => "the show was written later".to_string(),
        Found::Changes(text) => match check(&text).and_then(|_| runner.recover(&text, 0)) {
            Ok(()) => {
                let note = "RECOVERED changes that were not saved. save keeps them, undo takes them back, except for the canvas and plugins";
                return Ok((true, (!runner.is_saved()).then(|| note.to_string())));
            }
            Err(e) => e,
        },
    };
    let kept = autosave::set_aside(&path).map_err(failed)?;
    let kept = kept.display();
    let note = format!("Unsaved changes from earlier are not used: {why}. They are in {kept}");
    Ok((false, Some(note)))
}

/// How many sheets of the computer may wait or be made. More are refused.
const SHEETS_HERE: usize = 4;
/// And how many of all users on the network together. They have places of
/// their own, so that they never leave the person at the computer without one,
/// who then waits for no more than these.
const SHEETS_NETWORK: usize = 2;

type Answer = mpsc::Sender<Result<Value, String>>;
/// How many have a place, of the computer or of the network.
type Places = Arc<AtomicUsize>;

/// The thread that makes the sheets which take long, one at a time, so that
/// neither go nor a command waits for them.
struct Sheets {
    waiting: mpsc::Sender<(SheetJob, Places, Answer)>,
    here: Places,
    network: Places,
}

impl Sheets {
    fn start() -> Sheets {
        let (sheets, waiting) = mpsc::channel::<(SheetJob, Places, Answer)>();
        std::thread::spawn(move || {
            for (job, places, reply) in waiting {
                let sheet = job();
                // Free before the answer, after which the page asks again.
                places.fetch_sub(1, Ordering::SeqCst);
                // The browser may have given up.
                let _ = reply.send(sheet);
            }
        });
        Sheets {
            waiting: sheets,
            here: Places::default(),
            network: Places::default(),
        }
    }

    /// Only the main loop calls this, so no other takes a place meanwhile.
    fn make(&self, network: bool, job: SheetJob, reply: Answer) {
        let (places, most) = match network {
            true => (&self.network, SHEETS_NETWORK),
            false => (&self.here, SHEETS_HERE),
        };
        if places.load(Ordering::SeqCst) >= most {
            let _ = reply.send(Err("Lumora is busy".into()));
            return;
        }
        places.fetch_add(1, Ordering::SeqCst);
        // It fails only if the thread is gone, and then the one who asks is
        // told that Lumora is not answering.
        let _ = self.waiting.send((job, places.clone(), reply));
    }
}

/// What makes the Group Sheet, with the programmer of the one who asks. Only
/// this copy is made in the main loop.
fn group_sheet(
    runner: &mut Runner,
    user: Option<(String, Right, String)>,
    list: u64,
    page: usize,
) -> Option<(bool, Result<SheetJob, String>)> {
    let network = user.is_some();
    let job = |r: &mut Runner| r.group_sheet_job(list, page);
    let job = match user {
        Some((name, _, from)) => runner.as_user(&name, &from, false, job).and_then(|job| job),
        None => job(runner),
    };
    Some((network, job))
}

/// Ask the main loop.
fn ask(
    events: &mpsc::Sender<Event>,
    event: impl FnOnce(mpsc::Sender<Result<Value, String>>) -> Event,
) -> Result<Value, String> {
    let gone = "Lumora is not answering";
    let (reply, answer) = mpsc::channel();
    events.send(event(reply)).map_err(|_| gone)?;
    let wait = Duration::from_secs(5);
    answer.recv_timeout(wait).map_err(|_| gone)?
}

/// Tell what a plugin in a file is, or install it in `folder`. Outside the main
/// loop as well.
fn install(
    file: &[u8],
    called: &str,
    now: bool,
    folder: &Path,
    events: &mpsc::Sender<Event>,
) -> Result<Value, String> {
    let mut package = Package::open(file, called)?;
    let name = package.name.clone();
    let offer = ask(events, |reply| Event::Offer(name.clone(), reply))?;
    if !now {
        let what = package.manifest.view();
        return Ok(json!({ "name": name, "what": what, "there": offer }));
    }
    // With a dot, so it is not taken for a plugin before all of it is there.
    let new = folder.join(format!("{name}.new"));
    // From an earlier time that was cut short.
    let _ = std::fs::remove_dir_all(&new);
    let done = package
        .unpack(&new)
        .and_then(|()| ask(events, |reply| Event::Install(name, new.clone(), reply)));
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    done
}

/// Runs outside the main loop, so a large file cannot delay the lights.
fn import(
    file: &[u8],
    mode: Option<usize>,
    folder: &Profiles,
    events: &mpsc::Sender<Event>,
) -> Result<Value, String> {
    let description = gdtf::description(file)?;
    let mut modes = gdtf::modes(&description)?;
    let Some(mode) = mode else {
        let list = modes.iter().map(|(name, made)| {
            json!({
                "name": name,
                "channels": made.as_ref().map(|m| m.profile.channels()).ok(),
                "problem": made.as_ref().err(),
            })
        });
        return Ok(json!({ "modes": list.collect::<Vec<_>>() }));
    };
    if mode >= modes.len() {
        return Err("the file has no such mode".into());
    }
    let (mode, made) = modes.swap_remove(mode);
    let made = made.map_err(|e| format!("{mode} cannot be imported: {e}"))?;
    let name = folder.store(&made)?;
    let profile = made.profile.clone();
    let new = |reply| Event::NewType(name.clone(), profile, reply);
    let added = ask(events, new)?;
    let library = added["colour"].as_str().map(Path::new);
    let mut notes = made.notes.clone();
    let (more, stored) = store_colour(&description, &made, &name, library);
    notes.extend(more);
    if stored {
        // Before the answer, so that it is used from then on. The type is
        // imported also if this is not heard.
        let _ = ask(events, Event::StoredColour);
    }
    Ok(json!({
        "type": name,
        "label": made.profile.label(),
        "channels": made.profile.channels(),
        "notes": notes,
    }))
}

/// Store the emitter data of an imported type in the colour library of the show.
/// Returns what to tell about it, and whether the data is in the library now.
/// The type is imported whatever happens here.
fn store_colour(
    description: &str,
    made: &Imported,
    name: &str,
    library: Option<&Path>,
) -> (Vec<String>, bool) {
    let colour = gdtf::colour_data(description, made);
    let mut notes = colour.notes;
    let Some(data) = colour.data else {
        return (notes, false);
    };
    let stored = library
        .ok_or_else(|| "the show has no file".to_string())
        .and_then(|folder| colour_library::store_lamp(folder, name, &data));
    let names: Vec<&str> = data.emitters().iter().map(|e| &*e.attribute).collect();
    let names = names.join(", ");
    let there = stored.is_ok();
    notes.push(match stored {
        Ok(Some(file)) => format!("Emitter data for {names} is stored in {}", file.display()),
        Ok(None) => format!("Emitter data for {names} was stored already"),
        Err(e) => format!("Emitter data for {names} is not stored: {e}"),
    });
    (notes, there)
}

const NOT_A_BACKUP: &str =
    "this is not a backup. backup take is typed in the terminal of the computer that runs one";
const NOT_HERE: &str = "main take is typed in the terminal of the main computer";

/// How often it is said again that nothing is sent.
const REMIND: Duration = Duration::from_secs(10);

/// What to say of an engine that holds back, or that has done so.
fn standby_text(main: Standby) -> Option<&'static str> {
    Some(match main {
        Standby::Sends | Standby::Taken => return None,
        Standby::NoneHeard => "!!! NO BACKUP WAS HEARD. SENDING. If there is a backup computer, CHECK IT NOW: if it still sends, it and this one send at once",
        Standby::NotTheirs => "A backup is there and does not have the light. SENDING",
        Standby::Listens => "Listening for a backup before anything is sent",
        Standby::Waits => "!!! THIS COMPUTER SENDS NOTHING: THE BACKUP HAS THE LIGHT. Type main take to get the show and what is live from it",
        Standby::WaitsAlone => "!!! THIS COMPUTER SENDS NOTHING, AND THE BACKUP THAT HAD THE LIGHT IS NOT HEARD. The stage may be DARK. Look, and type main take anyway to send what this computer has",
        Standby::WaitsBeside => "!!! THIS COMPUTER SENDS NOTHING, AND THE BACKUP THAT IS THERE NOW DOES NOT HAVE THE LIGHT. The stage may be DARK. Look, and type main take anyway to send what this computer has",
        Standby::WaitsKey => "!!! THIS COMPUTER SENDS NOTHING: a backup that may have the light is there and is not let in, as it has another key or its place is taken. Look at it. main take anyway sends what this computer has",
        Standby::WaitsVersion => "!!! THIS COMPUTER SENDS NOTHING: a backup of another version of Lumora is there and may have the light. Look at it. main take anyway sends what this computer has",
        Standby::WaitsTaken => "!!! THIS COMPUTER SENDS NOTHING: another computer has done backup take and sends. Quit it there with q, or leave it the light. main take anyway sends what this computer has",
    })
}

fn waits(main: Standby) -> bool {
    matches!(
        main,
        Standby::Waits
            | Standby::WaitsAlone
            | Standby::WaitsBeside
            | Standby::WaitsTaken
            | Standby::WaitsKey
            | Standby::WaitsVersion
    )
}

/// The backups of a main computer, as last seen.
#[derive(Default)]
struct Backups {
    now: usize,
    /// One has gone, and none has come since.
    lost: bool,
    /// Whether the one that sends is ready.
    ready: Option<Readiness>,
    /// Whether the engine holds back, and when that was last said.
    main: Standby,
    said: Option<Instant>,
}

impl Backups {
    /// Returns what to tell the user, if it is news.
    fn see(&mut self, (now, ready, main): (usize, Option<Readiness>, Standby)) -> Option<String> {
        let mut news = Vec::new();
        let again = waits(main) && self.said.is_some_and(|at| at.elapsed() >= REMIND);
        if std::mem::replace(&mut self.main, main) != main || again {
            if let Some(text) = standby_text(main) {
                news.push(text.to_string());
                self.said = Some(Instant::now());
            }
        }
        if now != self.now {
            self.lost = now < self.now;
            self.now = now;
            news.push(self.say());
        }
        let was = std::mem::replace(&mut self.ready, ready);
        match ready {
            // Waiting at the start is no news.
            Some(Readiness::Waiting) if was.is_none() => {}
            Some(new) if was != ready => news.push(match new {
                Readiness::Ready => new.to_string(),
                _ => format!("!!! {new}"),
            }),
            None if was.is_some() => {
                news.push("!!! BACKUP NOT READY: no backup that sends is there".into());
            }
            _ => {}
        }
        (!news.is_empty()).then(|| news.join("\n"))
    }

    fn say(&self) -> String {
        match self.lost {
            true => format!("!!! A BACKUP IS LOST. Backups that follow: {}", self.now),
            false => format!("Backups that follow: {}", self.now),
        }
    }
}

/// All that the control page shows.
fn page_state(
    runner: &Runner,
    show: Option<&Path>,
    host: &Host,
    apps: &Apps,
    osc: &osc::Listener,
    network: Option<SocketAddr>,
    backups: &Backups,
) -> Result<Value, String> {
    let mut view = runner.view(0)?;
    let offers = runner.offers();
    view["backups"] = json!(offers.then(|| json!({ "follow": backups.now, "lost": backups.lost })));
    // For the links of users.
    // Of the backup that sends, in words.
    view["backup_ready"] = json!(backups.ready.map(|r| r.to_string()));
    view["network"] = json!(network.map(|a| a.to_string()));
    let waiting = standby_text(backups.main).filter(|_| waits(backups.main));
    view["main_waits"] = json!(waiting);
    // Loud on every page.
    let problem = loud(
        waiting,
        view["networks"]["alarm"].as_str(),
        view["problem"].as_str(),
    );
    view["problem"] = json!(problem);
    view["file"] = json!(show.map(|p| p.display().to_string()));
    view["installed"] = host.view();
    view["apps"] = apps.view();
    view["osc"] = osc.view();
    view["parts"] = host.view_parts(runner);
    Ok(view)
}

/// What is loud on every page: what is wrong with the networks, and then that
/// nothing is sent or else what is wrong otherwise.
fn loud(waiting: Option<&str>, alarm: Option<&str>, problem: Option<&str>) -> Option<String> {
    let all: Vec<&str> = alarm.into_iter().chain(waiting.or(problem)).collect();
    (!all.is_empty()).then(|| all.join(". "))
}

/// Serve the control page, also to the users on a `network` if there is an
/// address of it. Its calls are answered by the main loop.
fn serve(
    listener: TcpListener,
    port: u16,
    network: Option<(Vec<IpAddr>, Users)>,
    events: mpsc::Sender<Event>,
    types: Profiles,
    plugins: PathBuf,
) -> Result<Option<SocketAddr>, String> {
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let failed = |e| format!("--ui {port}: {e}");
    let network = match network {
        Some((ips, users)) => {
            let mut listeners = Vec::new();
            for ip in ips {
                // The desk matters more.
                match TcpListener::bind((ip, port)) {
                    Ok(listener) => listeners.push(listener),
                    Err(e) => println!("!!! NOT SERVED to users on the network at {ip}: {e}. Start again when the address is there"),
                }
            }
            (!listeners.is_empty()).then_some((listeners, users))
        }
        None => None,
    };
    let mut shared = Vec::new();
    for listener in network.iter().flat_map(|(listeners, _)| listeners) {
        shared.push(listener.local_addr().map_err(|e| e.to_string())?);
    }
    let importing = Mutex::new(());
    web::serve_each(listener, network, move |call| {
        // One at a time, so two cannot take the same name.
        let one = || importing.lock().map_err(|_| "an earlier import failed");
        match &call {
            Call::Gdtf { file, mode } => {
                let _one = one()?;
                import(file, *mode, &types, &events)
            }
            // Read here, so a large file cannot delay the lights.
            Call::Mvr { file } => {
                let _one = one()?;
                let fixtures = mvr::read(file)?;
                ask(&events, |reply| Event::Places(fixtures, reply))
            }
            Call::Plugin {
                file,
                name,
                install: now,
            } => {
                let _one = one()?;
                install(file, name, *now, &plugins, &events)
            }
            _ => ask(&events, |reply| Event::Web(call, reply)),
        }
    })
    .map_err(failed)?;
    println!("Control page: http://{address}/");
    for address in &shared {
        println!("For users on the network: http://{address}/#key=THEIR-KEY. It is not encrypted, so others on the network can read it, keys too");
    }
    // The page makes its links of the first one.
    Ok(shared.first().copied())
}

fn read(path: PathBuf) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// A desk of what is on stage, for a backup that takes over.
fn open_taken(show: &str, patched: &Patched, fade_us: i64) -> Result<Runner, String> {
    // Those on stage win, and are enough if there is no folder with types.
    let mut types = load_types(None).unwrap_or_default();
    types.extend(patched.types.clone());
    let rig = Rig {
        units: patched.units.clone(),
        types,
    };
    let mut runner = Runner::open(rig, show, fade_us)?;
    runner.set_who(&who());
    Ok(runner)
}

/// Go on as an ordinary desk after `backup take`.
fn taken(taken: follow::Taken) -> Result<(), String> {
    let follow::Taken {
        mut runner,
        show,
        patched,
        fade_us,
        heard,
        playing,
    } = taken;
    runner.set_id(&id_of(&show));
    println!("{START}");
    if let Ok(Reply::Text(t)) = runner.command("s", 0) {
        println!("{t}");
    }
    for line in runner.join_timelines(playing.as_deref()) {
        println!("{line}");
    }
    let base = Base {
        units: patched.units,
        profile: None,
        fade_us,
        who: who(),
    };
    // What was due since the main computer was last heard has run nowhere.
    let from = heard.unwrap_or_else(Timestamp::now);
    desk(
        base,
        runner,
        Some(show),
        false,
        None,
        Vec::new(),
        Some(from),
    )
}

fn run(args: Args, page: Option<Page>) -> Result<(), String> {
    // The rig's own cues are an example, so `save` does not go there.
    let show = args.cues;
    let cues = match &show {
        Some(file) if !file.exists() => {
            println!("New show: {}", file.display());
            "[]".to_string()
        }
        Some(file) => read(file.clone())?,
        None if start::app() => "[]".into(),
        None => read(args.rig.clone().unwrap_or_default().join("cues.json"))?,
    };
    let units = match (&args.rig, &args.profile) {
        (Some(rig), Some(profile)) => {
            let (patch, fixtures) = (rig.join("patch.json"), rig.join("fixtures.json"));
            let kind = type_name(profile);
            Rig::of_one_type(
                &read(patch)?,
                &read(fixtures)?,
                &kind,
                load_types(Some(profile))?,
            )?
            .units
        }
        _ => Units::new(),
    };
    let base = Base {
        units,
        profile: args.profile,
        fade_us: args.fade_us,
        who: who(),
    };
    let mut runner = base.load(&cues)?;
    let lost = show.as_ref().and_then(|file| recall(&mut runner, file));
    let (kept, note) = match &show {
        Some(file) => recover(&mut runner, file, |text| base.load(text).map(|_| ()))?,
        None => (false, None),
    };
    for note in lost.into_iter().chain(note) {
        println!("{note}");
    }
    let id = show.clone().or(args.rig.map(|r| r.join("cues.json")));
    let id = id_of(&id.unwrap_or_default());
    let send = args.interface.filter(|_| args.send);
    let send = send.map(|interface| Send {
        interface,
        to: args.unicast.map(|u| u.0),
        priority: args.priority,
        second: two_cards(args.second, args.unicast),
    });
    let offers = (args.offer, args.second_offer);
    let resumed = begin(&mut runner, id, args.rate, send, offers.0, offers.1)?;
    println!("{START}");
    if resumed {
        if let Ok(Reply::Text(t)) = runner.command("s", 0) {
            println!("{t}");
        }
    }
    let networks = args
        .network
        .into_iter()
        .chain(args.second_network)
        .collect();
    desk(base, runner, show, kept, page, networks, None)
}

/// The calendar of the show that is open, and what is remembered of it in
/// calendar.json next to the engine's files, by show.
struct Calendar {
    shows: BTreeMap<String, Memory>,
    /// The show that was last looked at: which opening of it, and its id.
    open: Option<(u64, String)>,
    /// Where a backup that has taken over starts from.
    taken: Option<Timestamp>,
    zone: TimeZone,
    next: Instant,
    written: Instant,
    writer: CalendarWriter,
    /// Whether something is not written.
    dirty: bool,
}

/// How often the calendar is looked at.
const CALENDAR: Duration = Duration::from_millis(500);
/// How often what is remembered is written when nothing has run.
const CALENDAR_KEPT: Duration = Duration::from_secs(10);
/// The longest that an entry waits for it to be written before it runs.
const CALENDAR_WAIT: Duration = Duration::from_millis(200);

/// Writes calendar.json in a thread of its own, as a slow disk must not hold up
/// the desk.
struct CalendarWriter {
    jobs: mpsc::Sender<(String, mpsc::Sender<()>)>,
}

impl CalendarWriter {
    fn new(file: PathBuf) -> CalendarWriter {
        let (jobs, rx) = mpsc::channel::<(String, mpsc::Sender<()>)>();
        std::thread::spawn(move || {
            let mut failed = false;
            for (text, done) in rx {
                let written = write_file(&file, &text);
                if let (Err(e), false) = (&written, failed) {
                    println!(
                        "error: what the calendar has run is not remembered: {}: {e}",
                        file.display()
                    );
                }
                failed = written.is_err();
                let _ = done.send(());
            }
        });
        CalendarWriter { jobs }
    }

    /// Write `text`, and wait for at most `wait`. Returns whether it is done.
    fn write(&self, text: String, wait: Duration) -> bool {
        let (done, written) = mpsc::channel();
        let _ = self.jobs.send((text, done));
        wait.is_zero() || written.recv_timeout(wait).is_ok()
    }
}

impl Calendar {
    fn open(home: &Path, taken: Option<Timestamp>) -> Calendar {
        let file = home.join("calendar.json");
        let shows = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                println!(
                    "error: what the calendar had run is not known: {}: {e}",
                    file.display()
                );
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
        Calendar {
            shows,
            open: None,
            taken,
            zone: TimeZone::system(),
            next: Instant::now(),
            written: Instant::now(),
            writer: CalendarWriter::new(file),
            dirty: false,
        }
    }

    fn run(&mut self, runner: &mut Runner) {
        if Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + CALENDAR;
        let id = runner.id().unwrap_or_default().to_string();
        // Saved under another name, it is the same calendar.
        if let Some((opened, old)) = &self.open {
            if *opened == runner.opened() && *old != id {
                if let Some(memory) = self.shows.get(old) {
                    self.shows.insert(id.clone(), memory.clone());
                }
            }
        }
        self.open = Some((runner.opened(), id.clone()));
        let light = runner.light();
        let new = !self.shows.contains_key(&id);
        let mut memory = match self.taken.filter(|_| light == Light::Has) {
            Some(from) => {
                self.taken = None;
                Memory::starting(from)
            }
            None => self.shows.get(&id).cloned().unwrap_or_default(),
        };
        let before = memory.ran().clone();
        let empty = runner.no_calendar();
        let due = self.written.elapsed() >= CALENDAR_KEPT;
        let zone = self.zone.clone();
        let ran = runner.run_calendar(&mut memory, light, Timestamp::now(), &zone, |memory| {
            let changed = *memory.ran() != before;
            let other = self.shows.insert(id, memory.clone()).as_ref() != Some(memory);
            // A show without entries needs no file.
            self.dirty |= other && !empty;
            if empty || !(changed || new || due && self.dirty) {
                return;
            }
            self.dirty = false;
            self.written = Instant::now();
            let wait = match changed {
                true => CALENDAR_WAIT,
                false => Duration::ZERO,
            };
            let text = json!(self.shows).to_string();
            if !self.writer.write(text, wait) {
                println!("error: the calendar runs before it is written that it has: a restart now could run it again");
            }
        });
        for ran in ran {
            match ran.failed {
                true => println!("error: {}", ran.text),
                false => println!("{}", ran.text),
            }
        }
    }
}

impl Drop for Calendar {
    /// So that the last of it is not lost when the program ends.
    fn drop(&mut self) {
        // Only what this program has changed: a dry run writes nothing.
        if self.dirty {
            let text = json!(self.shows).to_string();
            self.writer.write(text, Duration::from_secs(1));
        }
    }
}

/// Run a desk that has its engine, until the user quits, or also until input
/// ends unless it has `taken` over: there only `q` ends what is sent. `taken`
/// is from when the calendar is to be looked at.
fn desk(
    base: Base,
    mut runner: Runner,
    mut show: Option<PathBuf>,
    kept: bool,
    ui: Option<Page>,
    networks: Vec<IpAddr>,
    taken: Option<Timestamp>,
) -> Result<(), String> {
    let goes_on = taken.is_some();
    // Those that come with Lumora, and the user's own.
    let folders = Folders::discover()?;
    let home = folders.home.clone();
    let home_folder = home.clone();
    let own = Host::own(&home);
    let (mut apps, wrong) = Apps::open(&home);
    if let Some(e) = wrong {
        println!("No other programs are let in: {e}");
    }
    let (users, wrong) = Users::open(&home);
    if let Some(e) = wrong {
        println!("No user is let in: {e}");
    }
    runner.set_users(Users::open(&home_folder).0);
    let (mut host, wrong) = Host::open(folders.plugins(), home, &runner);
    if let Some(e) = wrong {
        println!("No plugins are started: {e}");
    }

    let (tx, rx) = mpsc::channel();
    let mut changes = Changes {
        packer: Arc::default(),
        // Also one that says the same as the show is looked at soon.
        revision: u64::MAX,
        kept,
        next: Instant::now(),
        writer: Writer::new(|problem| println!("error: {problem}")),
        offer: runner.offers().then(mpsc::channel),
        unsent: None,
    };
    // What they start with, before anything changes.
    changes.offer_saved(&runner);
    let mut shared = None;
    let _instance = if let Some(page) = ui {
        // Preserve --ui 0 for each network listener. The OS must choose
        // separate ports even when the addresses are the same.
        let (instance, listener, requested) = match page {
            Page::Terminal(port) => (
                None,
                TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                    .map_err(|e| format!("--ui {port}: {e}"))?,
                port,
            ),
            Page::App(instance, listener) => (Some(instance), listener, 0),
        };
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let types = folders.profiles(base.profile.as_deref());
        let network = (!networks.is_empty()).then(|| (networks, Users::open(&home_folder).0));
        shared = serve(listener, requested, network, tx.clone(), types, own)?;
        if let Some(app) = &instance {
            app.publish(port)
                .map_err(|e| format!("Cannot publish Lumora port: {e}"))?;
            start::log(&format!("Control page ready on http://127.0.0.1:{port}/"));
        }
        instance
    } else {
        None
    };
    let wake = tx.clone();
    let mut osc = osc::Listener::new(move || {
        let _ = wake.send(Event::Osc);
    });
    let wake = tx.clone();
    // Off until a timecode track uses it.
    let mut artnet = artnet_time::Listener::new(artnet_time::PORT, move || {
        let _ = wake.send(Event::Artnet);
    });
    // Those that the page offers for Art-Net timecode.
    let cards = artnet_time::Cards::start(Duration::from_secs(2));
    let wake = tx.clone();
    let midi = Watcher::start(midi::LOOK, midi::Computer::default).and_then(|(watcher, events)| {
        let wake = move || {
            let _ = wake.send(Event::Midi);
        };
        Ok((Feed::start(events, wake)?, watcher))
    });
    // Without it, all else still works.
    let midi = midi.map_err(|e| println!("error: {e}")).ok();
    let sound = sound::Watcher::start(sound::LOOK, sound::Computer::default);
    let mut sound = sound.map_err(|e| println!("error: {e}")).ok();
    // The sound input that was last asked for.
    let mut hearing = None;
    // And the sound inputs for LTC.
    let mut reading = BTreeSet::new();
    // The inputs that were last asked for.
    let mut chosen = BTreeSet::new();
    if let Some((feed, _)) = &midi {
        feed.waiting().set_buttons(runner.midi_buttons());
    }
    let mut opened = runner.opened();
    // What an input last could not do, and when that was said.
    let mut refused: Option<(Instant, String)> = None;
    // So that the loop goes on also when nothing else can send to it.
    let _open = tx.clone();
    if !start::app() {
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if tx.send(Event::Line(line)).is_err() {
                    break;
                }
            }
            let _ = tx.send(Event::EndOfInput);
        });
    }

    let mut next = Instant::now();
    let mut problem: Option<String> = None;
    let mut shown = runner.cue();
    // For the control page when the engine does not answer.
    let mut last = json!(null);
    let mut backups = Backups::default();
    let sheets = Sheets::start();
    let mut calendar = Calendar::open(&home_folder, taken);
    // The clock of the timelines.
    let started = Instant::now();
    let mut releases = start::app().then(|| news::News::open(&home_folder));
    let mut suggestion = std::fs::read_to_string(home_folder.join("last-card"))
        .ok()
        .and_then(|s| s.parse::<Ipv4Addr>().ok());
    let mut confirmation = lumora_desk::sending::Confirmation::default();
    let mut keep_sending = false;
    let mut colour_show = None;
    let mut anchor = folders.colour_anchor(show.as_deref());
    loop {
        // Read at the start, and when a show in another folder is chosen.
        if colour_show != show {
            colour_show = show.clone();
            anchor = folders.colour_anchor(show.as_deref());
        }
        for wrong in runner.follow_colours(anchor.as_deref()) {
            println!("Colour library: {wrong}");
        }
        for news in runner.follow_outside(show.as_deref()) {
            println!("{news}");
        }
        // Before the macros, as it stops its own without the light.
        calendar.run(&mut runner);
        // The engine keeps the time. It only looks here what it does.
        for wrong in runner.go_on(Instant::now(), 0) {
            println!("error: {wrong}");
        }
        for wrong in runner.follow_msc(0) {
            println!("error: {wrong}");
        }
        // Plugins can have been turned on or off.
        runner.set_mixes(host.mixes());
        // What waited for the show before is not for this one.
        if runner.opened() != opened {
            opened = runner.opened();
            osc.clear();
            osc.set_inputs(runner.osc_inputs());
            if let Some((feed, _)) = &midi {
                let mut waiting = feed.waiting();
                waiting.clear();
                waiting.set_buttons(runner.midi_buttons());
            }
        }
        // What an input could not do.
        let mut failed = Vec::new();
        if let Some((feed, watcher)) = &midi {
            // Before it is opened, so that nothing of its clock is missed.
            feed.waiting()
                .follow_clock(runner.midi_clock(), runner.midi_clock_lost());
            // Opened with the show, and after each change of the choice.
            if runner.midi_wanted() != chosen {
                chosen = runner.midi_wanted();
                watcher.set_wanted(chosen.clone());
            }
            for news in runner.set_midi(watcher.view()) {
                println!("{news}");
            }
            failed = runner.let_go_midi(0);
            // Not kept locked while it is done.
            let read = feed.waiting().take_clock();
            if let Some(read) = read {
                failed.extend(runner.clock_sync(read, 0).err());
            }
            let times = feed.waiting().take_times();
            for event in times {
                if let midi::What::Timecode(heard) = event.what {
                    runner.mtc_in(&event.input, heard, event.at);
                }
            }
            let msc = feed.waiting().take_show_control();
            if let Some(event) = msc {
                if let midi::What::ShowControl(heard) = event.what {
                    failed.extend(runner.msc_in(&event.input, heard, event.at, 0).err());
                }
            }
            let moved = feed.waiting().take();
            if let Some(moved) = moved {
                failed.extend(runner.midi(&moved, 0).err());
            }
        }
        let channels = sound.as_ref().map(|(watcher, _)| watcher.channels());
        runner.set_choices(channels.unwrap_or_default(), cards.list());
        for news in runner.follow_artnet(&mut artnet) {
            println!("{news}");
        }
        // Nothing wakes it for sound, but it comes here at least every LOOK,
        // which is often enough for what waits to fit.
        let mut more_sound = false;
        if let Some((watcher, samples)) = &mut sound {
            if runner.sound_input() != hearing.as_deref() {
                hearing = runner.sound_input().map(String::from);
                watcher.set_wanted(hearing.clone());
            }
            let ltc = runner.timecode_inputs();
            if ltc != reading {
                watcher.set_timecode(ltc.clone());
                reading = ltc;
            }
            let (more, wrong) = runner.listen(samples, 0);
            more_sound = more;
            failed.extend(wrong);
            for news in runner.set_sound(watcher.view()) {
                println!("{news}");
            }
        }
        // One each time round, so that everything else gets its turn.
        if let Some((input, value)) = osc.take() {
            failed.extend(runner.control(&input, f64::from(value), 0).err());
        }
        for e in failed {
            // Messages can come fast.
            let lately = |at: Instant| at.elapsed() < Duration::from_secs(1);
            if refused
                .as_ref()
                .is_none_or(|(at, old)| *old != e && !lately(*at))
            {
                println!("error: {e}");
                refused = Some((Instant::now(), e));
            }
        }
        // After the inputs, so that they go by the latest timecode.
        if runner.timelines_run() {
            let light = runner.light();
            let now_us = started.elapsed().as_micros() as i64;
            for ran in runner.run_timelines(light, now_us) {
                match ran.failed {
                    true => println!("error: {}", ran.text),
                    false => println!("{}", ran.text),
                }
            }
        }
        runner.offer_timelines();
        let until = runner.due().map_or(next, |due| due.min(next));
        let until = runner
            .timelines_due()
            .map_or(until, |wait| until.min(Instant::now() + wait));
        let until = osc.due().map_or(until, |due| due.min(until));
        // More from MIDI or of the sound is done at once.
        let more = more_sound
            || midi
                .as_ref()
                .is_some_and(|(feed, _)| !feed.waiting().is_empty());
        let until = if more { Instant::now() } else { until };
        // A level that is followed changes often, and timecode must not wait.
        let often = runner.follows_sound() || !reading.is_empty();
        let until = match sound.is_some() && often {
            true => until.min(Instant::now() + Duration::from_millis(10)),
            false => until,
        };
        let event = if END.load(Ordering::Relaxed) {
            keep_sending = runner.look(0).is_ok_and(|look| look.sending);
            if keep_sending {
                start::log("Light is being sent. The engine will keep sending without the desk.");
            }
            Ok(Event::EndOfInput)
        } else {
            rx.recv_timeout(until.saturating_duration_since(Instant::now()))
        };
        // A command can map an input anew.
        let may_map = matches!(event, Ok(Event::Web(..) | Event::Line(_)));
        match event {
            Ok(Event::Osc | Event::Midi | Event::Artnet) => {}
            Ok(Event::Web(mut call, reply)) => {
                // The turn of the network is held until all of this is done.
                let mut quit = false;
                let (mut user, mut _turn) = (None, None);
                if let Call::User {
                    name,
                    right,
                    from,
                    call: asked,
                    turn,
                } = call
                {
                    (user, _turn, call) = (Some((name, right, from)), Some(turn), *asked);
                }
                // A sheet that takes long, and is made in another thread.
                let mut later = None;
                let result = match call {
                    Call::Command { lines, .. }
                        if user.is_none()
                            && lines.len() == 1
                            && matches!(lines[0].as_str(), "updates yes" | "updates no")
                            && releases.is_some() =>
                    {
                        releases
                            .as_mut()
                            .ok_or_else(|| "Updates require the app".to_string())
                            .and_then(|r| r.choose(lines[0] == "updates yes"))
                            .map(|_| json!({"reply":"Update preference saved"}))
                    }
                    Call::Command { lines, .. }
                        if lines.len() == 1
                            && matches!(
                                lines[0].split_whitespace().next(),
                                Some("send" | "yes")
                            ) =>
                    {
                        let change = || -> Result<String, String> {
                            let who = if let Some((name, right, from)) = user {
                                runner
                                    .as_user(&name, &from, false, |r| r.allow_output(right))??;
                                format!("{name:?} from {from}")
                            } else {
                                "local".into()
                            };
                            let line = lines[0].trim();
                            let result = confirmation.command(&mut runner, who, line)?;
                            if line == "yes" {
                                if let Some(card) = runner.sending_card() {
                                    suggestion = Some(card);
                                }
                            }
                            Ok(result)
                        };
                        change().map(|reply| json!({"reply":reply}))
                    }
                    Call::Command { lines, gesture } if user.is_some() => {
                        let (name, right, from) =
                            user.unwrap_or((String::new(), Right::Look, String::new()));
                        let done = runner.work_as(&name, &from, right, gesture, &lines);
                        done.map(|reply| json!({ "reply": reply, "key": null }))
                    }
                    Call::Pages { known, pages } if user.is_some() => {
                        let (name, right, from) =
                            user.unwrap_or((String::new(), Right::Look, String::new()));
                        let set = |r: &mut Runner| r.set_pages_as(right, known, pages);
                        let done = runner.as_user(&name, &from, false, set);
                        done.and_then(|done| done)
                    }
                    Call::User { .. } => Err("not here".into()),
                    // Their own selection and programmer. Never the last state
                    // of another, also if theirs cannot be had.
                    Call::State if user.is_some() => {
                        let (name, right, from) =
                            user.unwrap_or((String::new(), Right::Look, String::new()));
                        let view = runner.as_user(&name, &from, false, |runner| {
                            page_state(
                                runner,
                                show.as_deref(),
                                &host,
                                &apps,
                                &osc,
                                shared,
                                &backups,
                            )
                        });
                        // Who they are, and so what their page offers.
                        view.and_then(|view| view).map(|mut view| {
                            view["you"] = json!({ "name": name, "role": right.word() });
                            view
                        })
                    }
                    Call::State => {
                        runner.desk_seen();
                        let view = page_state(
                            &runner,
                            show.as_deref(),
                            &host,
                            &apps,
                            &osc,
                            shared,
                            &backups,
                        );
                        match view {
                            Ok(mut view) => {
                                if let Some(r) = &releases {
                                    view["updates"] = r.view();
                                }
                                runner.add_timecode_choices(&mut view);
                                view["suggestedCard"] = json!(suggestion);
                                last = view.clone();
                                Ok(view)
                            }
                            Err(e) if last.is_object() => {
                                last["problem"] = json!(e);
                                Ok(last.clone())
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Call::Import(_) if user.is_some() => {
                        Err("only the person at the computer can import".into())
                    }
                    Call::Import(upload) => {
                        runner.set_from("page");
                        runner.import_upload(&upload).map(|done| match done {
                            Brought::Done(reply) => json!({ "reply": reply }),
                            Brought::Ask(question) => json!({ "ask": question }),
                        })
                    }
                    Call::Outside(_) if user.is_some() => {
                        Err("only the person at the computer can do this".into())
                    }
                    Call::Outside(asked) => runner.page_outside(show.as_deref(), &asked, 0),
                    Call::Changes => Ok(runner.changes()),
                    Call::ExportMvr => runner.mvr_scene().map(|s| json!(s)),
                    Call::Why(unit) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| runner.why(&unit, 0))
                            .and_then(|why| why),
                        None => runner.why(&unit, 0),
                    },
                    Call::Track(list, attribute) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| runner.track(list, &attribute))
                            .and_then(|track| track),
                        None => runner.track(list, &attribute),
                    },
                    Call::TrackMatrix(list, scope, selector, kind, page) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| {
                                runner.track_matrix(list, &scope, &selector, &kind, page)
                            })
                            .and_then(|sheet| sheet),
                        None => runner.track_matrix(list, &scope, &selector, &kind, page),
                    },
                    Call::DesignerSheet(page) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| runner.designer_sheet(page, 0))
                            .and_then(|sheet| sheet),
                        None => runner.designer_sheet(page, 0),
                    },
                    Call::FixtureSheet(selected, sources) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| {
                                runner.fixture_sheet(selected, sources, 0)
                            })
                            .and_then(|sheet| sheet),
                        None => runner.fixture_sheet(selected, sources, 0),
                    },
                    Call::FixtureSheetPage(selected, sources, page) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| {
                                runner.fixture_sheet_page(selected, sources, page, 0)
                            })
                            .and_then(|sheet| sheet),
                        None => runner.fixture_sheet_page(selected, sources, page, 0),
                    },
                    Call::Features(target) => {
                        let network = user.is_some();
                        let job = |r: &mut Runner| r.feature_sheet_job(target, 0);
                        later = Some((
                            network,
                            match user {
                                Some((name, _, from)) => {
                                    runner.as_user(&name, &from, false, job).and_then(|job| job)
                                }
                                None => job(&mut runner),
                            },
                        ));
                        Ok(Value::Null)
                    }
                    Call::GroupSheet(list) => {
                        later = group_sheet(&mut runner, user, list, 0);
                        Ok(Value::Null)
                    }
                    Call::GroupSheetPage(list, page) => {
                        later = group_sheet(&mut runner, user, list, page);
                        Ok(Value::Null)
                    }
                    Call::Timeline(id) => runner.timeline_view(&id),
                    Call::Picture(number) => runner.picture(number, 0),
                    Call::App { key, want } => {
                        apps.answer(&key, want, &mut runner, show.as_deref())
                    }
                    Call::Command { lines, gesture } => {
                        runner.set_from("page");
                        let local = start::app() && user.is_none() && lines.len() == 1;
                        // All or nothing, also when others have locks.
                        let locked = runner.locked_out(&lines);
                        // Of a program that was let in now.
                        let mut key = None;
                        let mut run = |line: &String| {
                            let choice = local && matches!(line.trim(), "quit keep" | "quit stop");
                            let command = if choice { "q!" } else { line };
                            match runner.command_in(gesture, command, 0)? {
                                Reply::Quit if local => {
                                    let live = runner.look(0)?.sending;
                                    if live && !choice {
                                        return Err("Light is being sent. Use quit keep to go on sending without the desk, or quit stop to end output.".into());
                                    }
                                    keep_sending = live && line.trim() == "quit keep";
                                    quit = true;
                                    Ok("Closing Lumora".into())
                                }
                                Reply::Quit => Err("quit in the terminal".to_string()),
                                Reply::Take { .. } => Err(NOT_A_BACKUP.to_string()),
                                Reply::MainTake { .. } => Err(NOT_HERE.to_string()),
                                Reply::Network { network, on } => {
                                    runner.switch_network(network, on)
                                }
                                Reply::Text(t) => Ok(t),
                                Reply::Save(file) => {
                                    save_show(&mut runner, &mut show, &mut changes, file)
                                }
                                Reply::Open(file) => {
                                    open_show(&base, &mut runner, &mut show, &mut changes, file)
                                }
                                Reply::New { file, lamps } => new_show(
                                    &base,
                                    &mut runner,
                                    &mut show,
                                    &mut changes,
                                    file,
                                    lamps,
                                ),
                                Reply::Versions => list_versions(show.as_ref()),
                                Reply::Version { version, file } => open_version(
                                    &base,
                                    &mut runner,
                                    &mut show,
                                    &mut changes,
                                    version,
                                    file,
                                ),
                                Reply::Plugins(order) => {
                                    let done = host.order(&runner, order);
                                    // For the lines after this one.
                                    runner.set_mixes(host.mixes());
                                    done
                                }
                                Reply::Apps(order) => {
                                    let (text, new) = order_apps(&mut apps, &mut runner, order)?;
                                    key = new;
                                    Ok(text)
                                }
                                Reply::Users(order) => {
                                    let (text, new) = order_users(&users, &mut runner, order)?;
                                    key = new;
                                    Ok(text)
                                }
                                Reply::Osc(order) => order_osc(&mut osc, &mut runner, order),
                            }
                        };
                        let replies: Result<Vec<String>, String> =
                            locked.and_then(|()| lines.iter().map(&mut run).collect());
                        // Only the last reply is shown.
                        if replies.is_ok() && lines.last().is_some_and(|l| l.trim() == "networks") {
                            runner.networks_seen();
                        }
                        replies.map(|r| json!({ "reply": r.last(), "key": key }))
                    }
                    Call::Shows => Ok(list_shows(show.as_ref())),
                    Call::Variable {
                        number,
                        level,
                        name,
                        opened,
                    } => {
                        let set = |r: &mut Runner| {
                            r.is_variable(number, name.as_deref(), opened)
                                .and_then(|()| r.set_variable(number, level, 0))
                        };
                        let set = match user {
                            Some((who, _, from)) => runner
                                .as_user(&who, &from, false, set)
                                .and_then(|done| done),
                            None => set(&mut runner),
                        };
                        set.map(|()| json!({}))
                    }
                    Call::Sync { at, opened } => {
                        let send = |r: &mut Runner| r.is_show(opened).and_then(|()| r.sync(at, 0));
                        let sent = match user {
                            Some((name, _, from)) => runner
                                .as_user(&name, &from, false, send)
                                .and_then(|done| done),
                            None => send(&mut runner),
                        };
                        sent.map(|()| json!({}))
                    }
                    Call::Pages { known, pages } => runner.set_pages(known, pages),
                    Call::Action(line) => match user {
                        Some((name, _, from)) => runner
                            .as_user(&name, &from, false, |runner| runner.action(&line))
                            .and_then(|kept| kept),
                        None => runner.action(&line),
                    },
                    Call::PartPage { plugin, part } => {
                        host.page(&plugin, &part).map(|page| json!(page))
                    }
                    Call::Part { plugin, set, act } => {
                        runner.set_from(&format!("plugin {plugin}"));
                        let done = host.wish(&mut runner, &plugin, set, act);
                        done.map(|_| json!({}))
                    }
                    Call::Gdtf { .. } | Call::Mvr { .. } | Call::Plugin { .. } => {
                        Err("not here".into())
                    }
                };
                // The browser may have given up.
                match later {
                    Some((network, Ok(job))) => sheets.make(network, job, reply),
                    Some((_, Err(e))) => drop(reply.send(Err(e))),
                    None => drop(reply.send(result)),
                }
                if quit {
                    changes.remember(&runner, show.as_deref());
                    changes.forget(show.as_deref());
                    break;
                }
            }
            Ok(Event::NewType(name, profile, reply)) => {
                let added = runner.add_type(&name, profile);
                // Where emitter data of the type goes.
                let colour = anchor.as_deref().map(Library::beside);
                let _ = reply.send(added.map(|_| json!({ "colour": colour })));
            }
            Ok(Event::StoredColour(reply)) => {
                for wrong in runner.reread_colours() {
                    println!("Colour library: {wrong}");
                }
                let _ = reply.send(Ok(json!({})));
            }
            Ok(Event::Places(fixtures, reply)) => {
                runner.set_from("page");
                let _ = reply.send(runner.places_from_mvr(&fixtures, 0));
            }
            Ok(Event::Offer(name, reply)) => {
                let _ = reply.send(host.offer(&name));
            }
            Ok(Event::Install(name, folder, reply)) => {
                let done = host.install(&runner, &name, &folder);
                let _ = reply.send(done.map(|text| json!({ "reply": text })));
            }
            Ok(Event::Line(line)) => {
                runner.set_from("terminal");
                let done = if matches!(line.split_whitespace().next(), Some("send" | "yes")) {
                    confirmation
                        .command(&mut runner, "terminal".into(), line.trim())
                        .map(Reply::Text)
                } else {
                    runner.command(&line, 0)
                };
                for news in runner.recording_news() {
                    println!("{news}");
                }
                match done {
                    Ok(Reply::Quit) => {
                        changes.remember(&runner, show.as_deref());
                        // Saved, or not wanted.
                        changes.forget(show.as_deref());
                        break;
                    }
                    Ok(Reply::Text(t)) => {
                        println!("{t}");
                        if line.trim() == "networks" {
                            runner.networks_seen();
                        }
                        if line.trim() == "s" && runner.offers() {
                            if let Some(main) =
                                standby_text(backups.main).filter(|_| waits(backups.main))
                            {
                                println!("{main}");
                            }
                            println!("{}", backups.say());
                            if let Some(ready) = backups.ready {
                                println!("{ready}");
                            }
                        }
                    }
                    Ok(Reply::Take { .. }) => println!("error: {NOT_A_BACKUP}"),
                    Ok(Reply::MainTake { anyway }) => match runner.main_take(anyway) {
                        Ok(reply) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Ok(Reply::Network { network, on }) => {
                        match runner.switch_network(network, on) {
                            Ok(reply) => println!("{reply}"),
                            Err(e) => println!("error: {e}"),
                        }
                    }
                    Ok(Reply::Plugins(order)) => match host.order(&runner, order) {
                        Ok(reply) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Ok(Reply::Apps(order)) => match order_apps(&mut apps, &mut runner, order) {
                        Ok((reply, _)) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Ok(Reply::Users(order)) => match order_users(&users, &mut runner, order) {
                        Ok((reply, _)) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Ok(Reply::Osc(order)) => match order_osc(&mut osc, &mut runner, order) {
                        Ok(reply) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Ok(Reply::Save(file)) => {
                        match save_show(&mut runner, &mut show, &mut changes, file) {
                            Ok(reply) => println!("{reply}"),
                            Err(e) => println!("error: {e}"),
                        }
                    }
                    Ok(Reply::Open(file)) => {
                        match open_show(&base, &mut runner, &mut show, &mut changes, file) {
                            Ok(reply) => println!("{reply}"),
                            Err(e) => println!("error: {e}"),
                        }
                    }
                    Ok(Reply::Versions) => match list_versions(show.as_ref()) {
                        Ok(reply) => println!("{reply}"),
                        Err(e) => println!("error: {e}"),
                    },
                    Ok(Reply::Version { version, file }) => {
                        let done = open_version(
                            &base,
                            &mut runner,
                            &mut show,
                            &mut changes,
                            version,
                            file,
                        );
                        match done {
                            Ok(reply) => println!("{reply}"),
                            Err(e) => println!("error: {e}"),
                        }
                    }
                    Ok(Reply::New { file, lamps }) => {
                        match new_show(&base, &mut runner, &mut show, &mut changes, file, lamps) {
                            Ok(reply) => println!("{reply}"),
                            Err(e) => println!("error: {e}"),
                        }
                    }
                    Err(e) => println!("error: {e}"),
                }
                shown = runner.cue();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Event::EndOfInput) if goes_on => {
                // The terminal may be gone, and the light matters more.
                let _ = writeln!(std::io::stdout(), "No more input. The desk goes on until it is killed, and --stop-engine then ends what it sends");
            }
            Ok(Event::EndOfInput) | Err(RecvTimeoutError::Disconnected) => {
                // First, so that it is in what is kept.
                if let Some(ended) = runner.end_of_input() {
                    println!("{ended}");
                }
                changes.remember(&runner, show.as_deref());
                if !runner.is_saved() {
                    println!("warning: the show was not saved");
                    changes.keep(&runner, show.as_deref());
                    if let Some(show) = &show {
                        println!(
                            "The changes come back the next time you open {}",
                            show.display()
                        );
                    }
                }
                break;
            }
        }
        // Also while events keep coming.
        if Instant::now() >= next {
            if runner.reconnect() {
                println!("The engine had stopped and was started again. The light goes on from where it was");
                // Not a cue that started by itself.
                shown = runner.cue();
            }
            // Report a problem once.
            let look = runner.look(0);
            if let Some(r) = &mut releases {
                r.tick(
                    look.as_ref().map_or(true, |l| l.sending)
                        || engine_file().is_ok_and(|f| f.exists())
                        || backup_engine_file().is_ok_and(|f| f.exists()),
                );
            }
            let result = look.map_or_else(Some, |look| look.problem);
            if result != problem {
                match &result {
                    Some(e) => println!("error: {e}"),
                    None => println!("output works again"),
                }
                problem = result;
            }
            let cue = runner.cue();
            if cue != shown && problem.as_deref() != Some(LOST) {
                // A cue started by itself.
                if let Ok(Reply::Text(t)) = runner.command("s", 0) {
                    println!("{t}");
                }
                shown = cue;
            }
            if let Some(news) = runner.backups().and_then(|now| backups.see(now)) {
                println!("{news}");
            }
            for news in runner.recording_news() {
                println!("{news}");
            }
            if let Err(e) = runner.watch_highlight(0) {
                println!("error: {e}");
            }
            for news in runner.watch_networks() {
                println!("{news}");
            }
            for news in host.tick(&runner) {
                println!("{news}");
            }
            changes.keep_now_and_then(&runner, show.as_deref());
            changes.offer_latest(&runner);
            next = Instant::now() + LOOK;
        }
        if may_map {
            osc.set_inputs(runner.osc_inputs());
            if let Some((feed, _)) = &midi {
                feed.waiting().set_buttons(runner.midi_buttons());
            }
        }
    }
    // Nothing more comes in.
    drop(osc);
    drop(midi);
    let stopped = if keep_sending {
        runner.keep_output()
    } else {
        runner.stop()
    };
    start::log("Desk stopped");
    if let Ok(file) = engine_file() {
        // Not that of a sending engine that this desk did not have.
        if !file.exists() {
            follow::forget_taken(&file);
        }
    }
    host.finish();
    changes.writer.finish();
    // One that was lost has been reported, and the show is safe.
    stopped.or_else(|e| if e == LOST { Ok(()) } else { Err(e) })
}

const START: &str = "Enter or g: go | b: back | c CUE: start a cue | p: pause or resume | r: release | blackout | save | q: quit | help: all that can be done";

fn main() -> ExitCode {
    let only: Vec<String> = std::env::args().skip(1).collect();
    match only.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--app"] => return report(app()),
        ["--engine"] => return guard::main(),
        ["--engine", guard::WORKER] => return lumora_engine::server::main(),
        ["--stop-engine"] => return stop_engine(engine_file(), "engine"),
        ["--stop-backup"] => return stop_engine(backup_engine_file(), "engine of a backup"),
        _ => {}
    }
    if std::env::args().any(|a| a == "--backup") {
        return match parse_backup(std::env::args().skip(1)) {
            Ok(options) => report(match follow::run(options, &open_taken) {
                Ok(Some(desk)) => taken(desk),
                Ok(None) => Ok(()),
                Err(e) => Err(e),
            }),
            Err(e) => {
                eprintln!("error: {e}\n\n{USAGE}");
                ExitCode::from(2)
            }
        };
    }
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let page = args.ui.map(Page::Terminal);
    report(run(args, page))
}

/// End the engine that `file` tells of.
fn stop_engine(file: Result<PathBuf, String>, what: &str) -> ExitCode {
    let done = file.and_then(|f| {
        let mut was = Client::stop(&f)?;
        if what == "engine" {
            let marker = f.with_file_name("keep-output");
            if marker.try_exists().map_err(|e| e.to_string())? {
                std::fs::remove_file(marker).map_err(|e| e.to_string())?;
                was = true;
            }
        }
        follow::forget_taken(&f);
        Ok(was)
    });
    let done = done.map(|was| match was {
        true => println!("The {what} has stopped sending"),
        false => println!("No {what} is sending"),
    });
    report(done)
}

fn report(done: Result<(), String>) -> ExitCode {
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_network_cannot_take_the_place_of_the_computer_for_a_sheet() {
        use super::{mpsc, Arc, Duration, Mutex, Sheets, SHEETS_HERE, SHEETS_NETWORK};
        let sheets = Sheets::start();
        // No sheet is done before this is opened, on however slow a machine.
        let gate = Arc::new(Mutex::new(()));
        let closed = gate.lock().unwrap();
        let ask = |network| {
            let (reply, answer) = mpsc::channel();
            let gate = gate.clone();
            let job = Box::new(move || {
                drop(gate.lock());
                Ok(serde_json::json!("sheet"))
            });
            sheets.make(network, job, reply);
            answer
        };
        let wait = Duration::from_secs(60);
        let flood: Vec<_> = (0..20).map(|_| ask(true)).collect();
        for refused in &flood[SHEETS_NETWORK..] {
            let answer = refused.recv_timeout(wait).unwrap();
            assert_eq!(answer, Err("Lumora is busy".into()));
        }
        let here: Vec<_> = (0..SHEETS_HERE).map(|_| ask(false)).collect();
        assert!(here.iter().all(|a| a.try_recv().is_err()), "refused");
        drop(closed);
        for answer in flood[..SHEETS_NETWORK].iter().chain(&here) {
            assert!(answer.recv_timeout(wait).unwrap().is_ok());
        }
        // Their places are free again.
        assert!(ask(true).recv_timeout(wait).unwrap().is_ok());
    }

    #[test]
    fn waiting_does_not_hide_the_network_alarm() {
        let both = super::loud(Some("waits"), Some("off"), Some("other"));
        assert_eq!(both.as_deref(), Some("off. waits"));
        assert_eq!(super::loud(None, None, None), None);
    }

    use super::*;

    #[test]
    fn a_second_network_card_is_passed_on() {
        let parsed = |line: &str| parse(line.split(' ').map(String::from));
        let args = parsed(
            "--cues a --send --interface 10.0.0.2 --second 10.1.0.2 --unicast 10.0.0.5,10.1.0.5:9",
        )
        .unwrap();
        let second = two_cards(args.second, args.unicast).unwrap();
        assert_eq!(second.interface.to_string(), "10.1.0.2");
        assert_eq!(second.to.unwrap().to_string(), "10.1.0.5:9");
        let line = "--backup 10.0.0.1:9 --key k --send --interface 10.0.0.2 --second 10.1.0.2";
        let backup = parse_backup(line.split(' ').map(String::from)).unwrap();
        assert_eq!(backup.second.unwrap().interface.to_string(), "10.1.0.2");
        for wrong in [
            "--cues a --second 10.1.0.2",
            "--cues a --interface 10.0.0.2 --unicast 10.0.0.5,10.1.0.5",
            "--cues a --interface 10.0.0.2 --second 10.0.0.2",
        ] {
            assert!(parsed(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_key_is_private_stays_and_is_never_half_there() {
        let folder = std::env::temp_dir().join(format!("lumora-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join("offer-key");
        let key = offer_key(&file).unwrap();
        assert_eq!(key.len(), 32);
        assert_eq!(offer_key(&file).unwrap(), key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Nothing else is left, and a broken one is not replaced by itself.
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::write(&file, "").unwrap();
        let why = offer_key(&file).unwrap_err();
        assert!(why.contains("LOOK AT THE BACKUP COMPUTER"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
