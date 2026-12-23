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
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lumora_engine::autosave::{self, write_file, Found, Writer};
use lumora_engine::gdtf::{self, Imported};
use lumora_engine::output::{Config, Destination, Output, SACN_PORT};
use lumora_engine::profile::Profile;
use lumora_engine::rig::{Rig, Types, Units};
use lumora_engine::runner::{Reply, Runner, HELP};
use lumora_engine::web::{self, Call};
use serde_json::{json, Value};

const USAGE: &str = "usage: lumora-play [--rig DIR] [--profile FILE] [--cues FILE] [--fade SECONDS] [--rate HZ] [--ui PORT]
                   [--send --interface ADDRESS [--unicast ADDRESS[:PORT]]]

Nothing is sent without --send.
--rig is a folder with patch.json, fixtures.json and cues.json, where all units have the type in --profile.
A show with a patch of its own does not use it. Without --rig, a new show has no units until you patch some.
All types in the folder of --profile can be patched. Without --profile that is the folder profiles.
--cues is your own show, used instead of cues.json. A new file starts empty.
Unsaved changes to it are kept in FILE.autosave and come back after a crash.
--interface is the IPv4 address of the network card to send from.
--unicast sends to one receiver instead of sACN multicast.
--fade is the time for release and cues without their own, default 3. --rate is 1 to 44, default 40.
--ui serves a control page to browsers on this computer only, for example --ui 7070.";

struct Args {
    rig: Option<PathBuf>,
    profile: Option<PathBuf>,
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
    NewType(String, Profile, mpsc::Sender<Result<Value, String>>),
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
    if rig.is_some() != profile.is_some() {
        return Err("--rig and --profile belong together".into());
    }
    if rig.is_none() && cues.is_none() {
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
    changes: &mut Changes,
    file: Option<String>,
) -> Result<String, String> {
    let path = save_path(current.as_ref(), file)?;
    write_file(&path, &runner.show()).map_err(|e| format!("not saved: {}: {e}", path.display()))?;
    runner.saved();
    let reply = format!("saved {}", path.display());
    changes.forget(current.as_deref());
    if current.as_ref() != Some(&path) {
        // Changes to a show that had this name before. Usually there are none.
        let _ = autosave::set_aside(&autosave::path_for(&path));
    }
    *current = Some(path);
    Ok(reply)
}

/// At most this much work is lost in a crash.
const AUTOSAVE: Duration = Duration::from_secs(2);

/// Keeps the changes that are not saved in the autosave.
struct Changes {
    writer: Writer,
    /// Whether there is an autosave.
    kept: bool,
    revision: u64,
    next: Instant,
}

impl Changes {
    fn keep(&mut self, runner: &Runner, show: Option<&Path>) {
        let Some(show) = show else { return };
        self.revision = runner.revision();
        if runner.is_saved() {
            if std::mem::take(&mut self.kept) {
                self.writer.remove(show);
            }
            return;
        }
        let now = runner.snapshot();
        self.writer.write(show, move || now.dumps());
        self.kept = true;
    }

    fn keep_now_and_then(&mut self, runner: &Runner, show: Option<&Path>) {
        let now = Instant::now();
        if runner.revision() != self.revision && now >= self.next {
            self.next = now + AUTOSAVE;
            self.keep(runner, show);
        }
    }

    fn forget(&mut self, show: Option<&Path>) {
        self.kept = false;
        if let Some(show) = show {
            self.writer.remove(show);
        }
    }
}

/// Take up the changes from an earlier run that did not end well. `check` says
/// whether they fit this rig. Returns whether there is an autosave.
fn recover(
    runner: &mut Runner,
    show: &Path,
    check: impl Fn(&str) -> Result<(), String>,
) -> Result<bool, String> {
    let path = autosave::path_for(show);
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let why = match autosave::find(show).map_err(failed)? {
        Found::Nothing => return Ok(false),
        Found::Older => "the show was written later".to_string(),
        Found::Changes(text) => match check(&text).and_then(|_| runner.recover(&text, 0)) {
            Ok(()) => {
                if !runner.is_saved() {
                    println!("RECOVERED changes that were not saved. save keeps them, undo goes back to the saved show");
                }
                return Ok(true);
            }
            Err(e) => e,
        },
    };
    let kept = autosave::set_aside(&path).map_err(failed)?;
    println!(
        "Unsaved changes from earlier are not used: {why}. They are in {}",
        kept.display()
    );
    Ok(false)
}

/// Store an imported type in `folder`. Another type is never overwritten: if the
/// name is taken, the new one gets a number. Returns its name.
fn store_type(folder: &Path, made: &Imported) -> Result<String, String> {
    let failed = |e| format!("{}: {e}", folder.display());
    let same = |file: &PathBuf| {
        let profile = read(file.clone())
            .ok()
            .and_then(|t| Profile::loads(&t).ok());
        profile.as_ref() == Some(&made.profile)
    };
    for n in 1.. {
        let name = match n {
            1 => made.name.clone(),
            n => format!("{}-{n}", made.name),
        };
        let file = format!("{name}.json");
        // The types that come with Lumora are in the folder above.
        let above = folder.parent().unwrap_or(Path::new(".")).join(&file);
        let own = folder.join(&file);
        let there = [above, own.clone()].into_iter().find(|f| f.exists());
        match there {
            None => {
                let text = made.profile.dumps() + "\n";
                write_file(&own, &text).map_err(failed)?;
                return Ok(name);
            }
            Some(f) if same(&f) => return Ok(name),
            Some(_) => {}
        }
    }
    unreachable!("some number is free")
}

/// Runs outside the main loop, so a large file cannot delay the lights.
fn import(
    file: &[u8],
    mode: Option<usize>,
    folder: &Path,
    events: &mpsc::Sender<Event>,
) -> Result<Value, String> {
    let mut modes = gdtf::modes(&gdtf::description(file)?)?;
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
    let name = store_type(folder, &made)?;
    let (reply, answer) = mpsc::channel();
    let gone = "Lumora is not answering";
    events
        .send(Event::NewType(name.clone(), made.profile.clone(), reply))
        .map_err(|_| gone)?;
    answer
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| gone)??;
    Ok(json!({
        "type": name,
        "label": made.profile.label(),
        "channels": made.profile.channels(),
        "notes": made.notes,
    }))
}

/// Serve the control page. Its calls are answered by the main loop.
fn serve(port: u16, events: mpsc::Sender<Event>, types: PathBuf) -> Result<(), String> {
    let failed = |e| format!("--ui {port}: {e}");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(failed)?;
    let address = listener.local_addr().map_err(failed)?;
    let importing = Mutex::new(());
    web::serve(listener, move |call| {
        let gone = "Lumora is not answering";
        if let Call::Gdtf { file, mode } = &call {
            // One at a time, so two cannot take the same name.
            let _one = importing.lock().map_err(|_| "the import failed")?;
            return import(file, *mode, &types, &events);
        }
        let (reply, answer) = mpsc::channel();
        events.send(Event::Web(call, reply)).map_err(|_| gone)?;
        let wait = Duration::from_secs(5);
        answer.recv_timeout(wait).map_err(|_| gone)?
    })
    .map_err(failed)?;
    println!("Control page: http://{address}/");
    Ok(())
}

fn read(path: PathBuf) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The name of a type is that of its file.
fn type_name(file: &Path) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    name.to_lowercase()
}

/// Where types from GDTF files go, inside the folder with the others.
const IMPORTED: &str = "imported";

/// The folder of `chosen`, or `profiles`.
fn types_folder(chosen: Option<&PathBuf>) -> &Path {
    match chosen.map(|f| f.parent()) {
        None => Path::new("profiles"),
        Some(Some(p)) if p != Path::new("") => p,
        Some(_) => Path::new("."),
    }
}

/// All profiles next to `chosen`, or in the folder `profiles`.
fn load_types(chosen: Option<&PathBuf>) -> Result<Types, String> {
    let load = |file: &Path| {
        let profile = Profile::loads(&read(file.to_path_buf())?);
        profile.map_err(|e| format!("{}: {e}", file.display()))
    };
    let mut types = Types::new();
    let folder = types_folder(chosen);
    let failed = |e| format!("{}: {e}", folder.display());
    let list = |folder: &Path| -> std::io::Result<Vec<PathBuf>> {
        std::fs::read_dir(folder)?.map(|f| Ok(f?.path())).collect()
    };
    // The ones that come with Lumora go last and win.
    let mut files = match list(&folder.join(IMPORTED)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        other => other.map_err(failed)?,
    };
    files.extend(list(folder).map_err(failed)?);
    for file in files {
        if file.extension().is_none_or(|e| e != "json") {
            continue;
        }
        match load(&file) {
            Ok(profile) => {
                types.insert(type_name(&file), profile);
            }
            Err(e) => println!("This type cannot be used: {e}"),
        }
    }
    if let Some(file) = chosen {
        types.insert(type_name(file), load(file)?);
    }
    Ok(types)
}

fn run(args: Args) -> Result<(), String> {
    // The rig's own cues are an example, so `save` does not go there.
    let mut show = args.cues;
    let cues = match &show {
        Some(file) if !file.exists() => {
            println!("New show: {}", file.display());
            "[]".to_string()
        }
        Some(file) => read(file.clone())?,
        None => read(args.rig.clone().unwrap_or_default().join("cues.json"))?,
    };
    let types = load_types(args.profile.as_ref())?;
    let units = match (&args.rig, &args.profile) {
        (Some(rig), Some(profile)) => {
            let (patch, fixtures) = (rig.join("patch.json"), rig.join("fixtures.json"));
            let kind = type_name(profile);
            Rig::of_one_type(&read(patch)?, &read(fixtures)?, &kind, types.clone())?.units
        }
        _ => Units::new(),
    };
    let load = |show: &str| {
        let rig = Rig {
            units: units.clone(),
            types: types.clone(),
        };
        Runner::open(rig, show, args.fade_us)
    };
    let mut runner = load(&cues)?;
    let kept = match &show {
        Some(file) => recover(&mut runner, file, |text| load(text).map(|_| ()))?,
        None => false,
    };
    let universes = runner.universes();
    match args.interface {
        Some(interface) if args.send => {
            // Without units there is nothing to send yet.
            let first = match universes.is_empty() {
                true => vec![1],
                false => universes.clone(),
            };
            let mut config = Config::new(interface, first, cid());
            let to = match args.unicast {
                Some(to) => {
                    config.destination = Destination::Unicast(to);
                    to.to_string()
                }
                None => "multicast".to_string(),
            };
            let mut output = Output::new(config).map_err(|e| e.to_string())?;
            output.enable();
            runner.attach(output)?;
            println!("SENDING sACN universes {universes:?} from {interface} to {to}");
        }
        _ => println!("Dry run: universes {universes:?}, nothing is sent"),
    }
    println!("{HELP}");

    let (tx, rx) = mpsc::channel();
    let mut changes = Changes {
        // Also one that says the same as the show is looked at soon.
        revision: u64::MAX,
        kept,
        next: Instant::now(),
        writer: Writer::new(|problem| println!("error: {problem}")),
    };
    if let Some(port) = args.ui {
        let types = types_folder(args.profile.as_ref()).join(IMPORTED);
        serve(port, tx.clone(), types)?;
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
                                Reply::Save(file) => {
                                    save_show(&mut runner, &mut show, &mut changes, file)
                                }
                            };
                        let replies: Result<Vec<String>, String> =
                            lines.iter().map(&mut run).collect();
                        replies.map(|r| json!({ "reply": r.last() }))
                    }
                    Call::Gdtf { .. } => Err("not here".into()),
                };
                // The browser may have given up.
                let _ = reply.send(result);
            }
            Ok(Event::NewType(name, profile, reply)) => {
                let added = runner.add_type(&name, profile);
                let _ = reply.send(added.map(|_| json!({})));
            }
            Ok(Event::Line(line)) => {
                match runner.command(&line, now_us()) {
                    Ok(Reply::Quit) => {
                        // Saved, or not wanted.
                        changes.forget(show.as_deref());
                        break;
                    }
                    Ok(Reply::Text(t)) => println!("{t}"),
                    Ok(Reply::Save(file)) => {
                        match save_show(&mut runner, &mut show, &mut changes, file) {
                            Ok(reply) => println!("{reply}"),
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
                changes.keep_now_and_then(&runner, show.as_deref());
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
    }
    let stopped = runner.stop();
    changes.writer.finish();
    stopped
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
