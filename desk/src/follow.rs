//! The backup of a main computer that offers its state, see
//! [`lumora_engine::offer`].
//!
//! Its engine takes over each state that comes, see
//! [`lumora_engine::wire::Request::TakeOver`], and sends it all the time, under
//! the main computer: with a priority that is one lower, only as sACN. When the
//! main computer is gone, the engine just goes on from the last state.
//!
//! The engine has a file of its own, so that a backup can run on the computer of
//! the main one.
//!
//! A main computer that is started again, or that has not run for a while,
//! listens before it sends. A backup that holds a state says that it has the
//! light, and gives it back when the person there types `main take`.
//!
//! Nothing here plays: there is no show, page, plugin, MIDI, OSC or sound, and
//! the terminal can only look, quit and take over. With `backup take` the engine
//! becomes an ordinary one that goes on with the same light and the same sACN
//! source, and the program becomes an ordinary desk with the copy of the show,
//! see [`Taken`].

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use lumora_engine::client::{offers_at, Backup, Client, Refused, Says, LOST};
use lumora_engine::output::{self, Output};
use lumora_engine::route::{Protocol, Routes};
use lumora_engine::wire::Twin;
use lumora_engine::wire::{
    encode, Answer, Ask, Check, Config, Do, Edit, Given, Offered, Patched, Readiness, Request,
    Second, Send, OLD,
};

use jiff::Timestamp;

use crate::autosave::{self, write_file};
use crate::history;
use crate::runner::Runner;
use crate::show::Show;

/// Nothing for this long, and the main computer is lost.
const SILENCE: Duration = Duration::from_secs(3);
/// Between two tries to connect.
const RETRY: Duration = Duration::from_millis(500);
/// How often the engine is looked at.
const LOOK: Duration = Duration::from_millis(100);
/// An engine that was asked to take over and did not answer is asked again for
/// this long which of the two it is.
const ASK_AGAIN: Duration = Duration::from_secs(10);
/// How often it is said again that the main computer is gone.
const REMIND: Duration = Duration::from_secs(10);
/// An engine that is not back within this time does not come back.
const ENGINE_BACK: Duration = Duration::from_secs(5);
/// The clock difference is the least of this many of the latest.
const SAMPLES: usize = 10;
/// This many differences in a row, and it is not ready.
const DIFFERENCES: u32 = 3;

const HELP: &str = "s: how it is | backup take: take over from the main computer | q: quit, which ends what this backup sends";
/// What is not part of the state that a main computer offers.
const NOT_BACKED_UP: &str =
    "Values that plugins hold on the main computer are NOT backed up, so there the light can differ";

/// How a backup is started.
pub struct Options {
    /// Where the main computer offers its state.
    pub address: SocketAddr,
    /// And its address on a second network.
    pub second_address: Option<SocketAddr>,
    pub key: String,
    /// The interface to send from, and one receiver for all if not where the
    /// show says. Without it, nothing is sent.
    pub send: Option<(Ipv4Addr, Option<SocketAddrV4>)>,
    /// The second network card to send from too.
    pub second: Option<Second>,
    pub rate: u32,
    /// Where the copies of the show go, in a folder of their own.
    pub home: PathBuf,
    /// Where the engine of the backup says how to reach it, if it sends. Not the
    /// file of the engine of a main computer.
    pub engine_file: PathBuf,
    /// Where the engine says it after `backup take`: the file of an ordinary
    /// engine.
    pub taken_file: PathBuf,
}

/// Makes a desk of a show, its text, with the units and types that are on stage
/// and this time for release in microseconds.
pub type Open<'a> = dyn Fn(&str, &Patched, i64) -> Result<Runner, String> + 'a;

/// What a backup has become after `backup take`.
pub struct Taken {
    /// With the engine, which plays on.
    pub runner: Runner,
    /// The copy of the show.
    pub show: PathBuf,
    /// What was on stage, for shows that are opened later.
    pub patched: Patched,
    pub fade_us: i64,
    /// When the main computer was last heard to send, if it was.
    pub heard: Option<Timestamp>,
    /// The ids of the timelines that the main computer played when it last had
    /// the light, if it has said.
    pub playing: Option<Vec<String>>,
}

enum Event {
    Line(String),
    EndOfInput,
    /// On the connection with this number, 0 or 1. With the priority of the
    /// main computer, if it sends, where to say how this backup is, whether it
    /// listens before it sends, which run of it this is, and the connection,
    /// to end it.
    Connected(
        usize,
        Option<u8>,
        Says,
        bool,
        Option<String>,
        Option<TcpStream>,
    ),
    /// And when it arrived, on the clock of this program.
    Offered(usize, Box<Offered>, i64),
    Lost(usize, String),
    Failed(usize, Refused),
}

/// Connect, pass on all that comes, and connect again, for as long as somebody
/// wants to hear it.
fn listen(
    (path, address): (usize, SocketAddr),
    key: String,
    sends: Option<String>,
    twin: Option<Twin>,
    light: Arc<AtomicBool>,
    start: Instant,
    events: Sender<Event>,
) {
    loop {
        let has = light.load(Ordering::SeqCst);
        let sends = sends.as_deref();
        let tried = match &twin {
            None => Backup::try_connect_with(address, &key, sends, has),
            Some(twin) => Backup::try_connect_twin(address, &key, sends, has, twin.clone()),
        };
        let done = match tried {
            Err(refused) => events.send(Event::Failed(path, refused)),
            Ok(mut main) => {
                let run = main.run().map(String::from);
                let (priority, says) = (main.priority(), main.says());
                let (listens, socket) = (main.listens(), main.socket().ok());
                let connected = Event::Connected(path, priority, says, listens, run, socket);
                if events.send(connected).is_err() {
                    return;
                }
                let why = loop {
                    match main.next(SILENCE) {
                        Ok(Some(line)) => {
                            let at = micros(start);
                            if events
                                .send(Event::Offered(path, Box::new(line), at))
                                .is_err()
                            {
                                return;
                            }
                        }
                        Ok(None) => break "nothing has come for three seconds".to_string(),
                        Err(e) => break e,
                    }
                };
                events.send(Event::Lost(path, why))
            }
        };
        if done.is_err() {
            return;
        }
        std::thread::sleep(RETRY);
    }
}

fn micros(start: Instant) -> i64 {
    i64::try_from(start.elapsed().as_micros()).unwrap_or(i64::MAX)
}

/// What `backup take` says, and whether it is `anyway`.
fn take_asked(line: &str) -> Option<bool> {
    match line.split_whitespace().collect::<Vec<_>>()[..] {
        ["backup", "take"] => Some(false),
        ["backup", "take", "anyway"] => Some(true),
        _ => None,
    }
}

/// What became of [`Request::Take`].
enum Took {
    /// It has taken over. With the new connection, if the first one was lost.
    Yes(Option<Client>),
    /// It is a backup as before, for this reason.
    No(String, Option<Client>),
    /// The engine does not answer.
    Unknown,
}

/// Ask the engine of a backup, which sends with priority `before`, to take
/// over. An answer that is lost says nothing, so then the engine is asked which
/// of the two it is.
fn ask_take(engine: &Client, file: Option<PathBuf>, before: Option<u8>, wait: Duration) -> Took {
    match engine.request(&Request::Take { file }) {
        Ok(_) => return Took::Yes(None),
        Err(e) if e != LOST => return Took::No(e, None),
        Err(_) => {}
    }
    let start = Instant::now();
    while start.elapsed() < wait {
        // It lets the desk in again only when it is done with what was asked.
        if let Some(again) = engine.again() {
            let now = again.welcome.send.as_ref().map(|s| s.priority);
            return match (before, now) {
                (Some(before), Some(now)) if now != before => Took::Yes(Some(again)),
                (Some(_), Some(_)) => Took::No(LOST.into(), Some(again)),
                // A dry run does not tell.
                _ => Took::Unknown,
            };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Took::Unknown
}

/// Write a file that only this user can read, so that it is there whole or not
/// at all, also after a power cut.
pub fn write_private(file: &Path, text: &str) -> io::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let new = file.with_extension(format!("{}.new", std::process::id()));
    // Of an earlier one that was cut short.
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let done = options.open(&new).and_then(|mut to| {
        to.write_all(text.as_bytes())?;
        to.sync_all()
    });
    let done = done.and_then(|()| std::fs::rename(&new, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    // The new name too.
    #[cfg(unix)]
    let done = done.and_then(|()| std::fs::File::open(folder)?.sync_all());
    done
}

/// Beside the file of an engine that was taken over: the main computer that is
/// to be told so, also by a desk that is started again.
fn taken_record(engine_file: &Path) -> PathBuf {
    engine_file.with_extension("taken")
}

/// Go on telling the old main computer that the engine of `engine_file` has
/// taken over from it, if it has.
pub fn tell_taken_again(engine_file: &Path) {
    let Ok(text) = std::fs::read_to_string(taken_record(engine_file)) else {
        return;
    };
    let mut lines = text.lines();
    let address = lines.next().and_then(|a| a.parse().ok());
    if let Some((address, key)) = address.zip(lines.next()) {
        watch(address, key.to_string());
        // Its address on a second network, if it has one.
        if let Some(second) = lines.next().and_then(|a| a.parse().ok()) {
            watch(second, key.to_string());
        }
    }
}

/// That engine is gone.
pub fn forget_taken(engine_file: &Path) {
    let _ = std::fs::remove_file(taken_record(engine_file));
}

/// After a take: say when the old main computer is heard, as both may then
/// send. It is told that this one has taken over, so that one that was started
/// again waits. Nothing is taken from it.
fn watch(address: SocketAddr, key: String) {
    std::thread::spawn(move || {
        let mut said: Option<Instant> = None;
        loop {
            // One with another key is heard too.
            let heard = Backup::say_taken(address, &key) || offers_at(address, SILENCE);
            if heard && said.is_none_or(|at| at.elapsed() >= REMIND) {
                said = Some(Instant::now());
                say(&format!(
                    "\n!!! THE OLD MAIN COMPUTER IS HEARD at {address}. If it sends, both send with the same priority and the light can be wrong. STOP IT\n"
                ));
            }
            std::thread::sleep(RETRY);
        }
    });
}

/// The copy of the show file of the main computer. It is a file of its own, and
/// never takes the place of one that somebody else has written.
struct Copy {
    folder: PathBuf,
    /// The file and what was written there.
    mine: Option<(PathBuf, String)>,
    /// The file is that of a desk now, and is written by that one only.
    taken: bool,
}

impl Copy {
    /// Returns the file if it is a new one.
    fn keep(&mut self, text: String) -> io::Result<Option<PathBuf>> {
        let untouched = self.mine.as_ref().filter(|(path, written)| {
            std::fs::read_to_string(path).is_ok_and(|there| there == *written)
        });
        let path = match untouched {
            Some((path, _)) => path.clone(),
            None => new_file(&self.folder)?,
        };
        write_file(&path, &text)?;
        let new = self.mine.as_ref().is_none_or(|(old, _)| *old != path);
        self.mine = Some((path.clone(), text));
        Ok(new.then_some(path))
    }
}

/// An empty file that was not there.
fn new_file(folder: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    for n in 1.. {
        let path = folder.join(format!("show-{n}.json"));
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("some number is free")
}

/// What stays the same for the backup in this home, so that the main computer
/// knows it when it comes again.
fn identity(folder: &Path) -> Result<String, String> {
    let path = folder.join("id");
    let failed = |e: io::Error| format!("{}: {e}", path.display());
    match std::fs::read_to_string(&path) {
        Ok(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => return Ok(id),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(e)),
        _ => {}
    }
    let id = random_id()?;
    write_file(&path, &id).map_err(failed)?;
    Ok(id)
}

fn random_id() -> Result<String, String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("the system gives no random number: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The copy that was written last, also by an earlier start.
fn last_copy(folder: &Path) -> Option<String> {
    let files = std::fs::read_dir(folder).ok()?.flatten();
    let copies = files.filter(|f| {
        let name = f.file_name();
        let name = name.to_string_lossy();
        name.starts_with("show-") && name.ends_with(".json")
    });
    let written = |f: &std::fs::DirEntry| f.metadata().and_then(|m| m.modified()).ok();
    let last = copies.max_by_key(written)?;
    let text = std::fs::read_to_string(last.path()).ok()?;
    (!text.is_empty()).then_some(text)
}

fn lock(copy: &Mutex<Copy>) -> MutexGuard<'_, Copy> {
    copy.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Write the copies in a thread of their own, so that a slow disk cannot hold
/// up what goes to the engine.
fn copier(copy: Arc<Mutex<Copy>>) -> Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        while let Ok(mut text) = rx.recv() {
            // Only the latest matters.
            text = rx.try_iter().last().unwrap_or(text);
            let mut copy = lock(&copy);
            if copy.taken {
                return;
            }
            match copy.keep(text) {
                Ok(Some(path)) => say(&format!("A copy of the show is kept in {}", path.display())),
                Ok(None) => {}
                Err(e) => say(&format!("error: the copy of the show was not written: {e}")),
            }
        }
    });
    tx
}

/// The terminal may be gone, and the light matters more.
fn say(text: &str) {
    let _ = writeln!(io::stdout(), "{text}");
}

/// Which universes the show sends as Art-Net, which the backup does not.
fn artnet_note(universes: &[i64], routes: &Routes) -> Option<String> {
    let is = |u: i64, protocol| routes.of(u).iter().any(|r| r.protocol == protocol);
    let some = |only: bool| {
        let found = universes
            .iter()
            .filter(|&&u| is(u, Protocol::Artnet) && is(u, Protocol::Sacn) != only);
        found.map(i64::to_string).collect::<Vec<_>>().join(", ")
    };
    let (only, also) = (some(true), some(false));
    let mut notes = Vec::new();
    if !only.is_empty() {
        notes.push(format!(
            "WARNING: NOT BACKED UP: the show sends universes {only} only as Art-Net, which a backup does not send"
        ));
    }
    if !also.is_empty() {
        notes.push(format!(
            "Universes {also} also go as Art-Net, which a backup does not send. Only their sACN is backed up"
        ));
    }
    (!notes.is_empty()).then(|| notes.join("\n"))
}

/// One of the connections to the main computer, of which there are two on two
/// networks.
struct Way {
    address: SocketAddr,
    /// Whether it is there, and of the run of the main computer that is
    /// followed.
    connected: bool,
    /// Whether it has been connected or failed.
    tried: bool,
    /// Why the other side does not let this backup in, if it was the last time
    /// and will not by itself.
    refused: Option<String>,
    /// Where the main computer is told whether this backup is ready.
    says: Says,
    /// The count of the line that comes next, see [`Offered::Seq`].
    seq: Option<u64>,
    /// Since when nothing comes over it while the other one is there.
    down: Option<Instant>,
    /// Whether the main computer listened or waited when it was connected.
    listens: bool,
    socket: Option<TcpStream>,
    /// Whether it has been said that another run answers there.
    told_other: bool,
}

impl Way {
    fn new(address: SocketAddr) -> Way {
        Way {
            address,
            connected: false,
            tried: false,
            refused: None,
            says: Says::default(),
            seq: None,
            down: None,
            listens: false,
            socket: None,
            told_other: false,
        }
    }

    /// End the connection, so that it is made anew.
    fn close(&self) {
        if let Some(socket) = &self.socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

struct Follower {
    options: Options,
    paths: Vec<Way>,
    /// Which run of the main computer is followed, on two networks.
    run: Option<String>,
    /// The counts of the latest state, file and check that were used, so that an
    /// older one that comes late on the other network is not.
    applied: u64,
    file_seq: u64,
    playing_seq: u64,
    /// What the main computer that is connected says that it plays.
    said: Option<String>,
    /// The latest of that from when it did not wait, see [`Taken::playing`].
    playing: Option<String>,
    checked_us: i64,
    /// When it was last said that the main computer takes the state from here.
    gave: Option<Instant>,
    /// See [`Taken::heard`].
    heard: Option<Timestamp>,
    /// What the engine knows this as.
    id: String,
    start: Instant,
    engine: Option<Client>,
    /// Whether the engine has a state, and so sends if it may.
    holds: bool,
    /// Since when the engine does not answer.
    down: Option<Instant>,
    /// Whether the engine has the latest show.
    has_show: bool,
    /// The latest of each from the connection that there is now.
    show: Option<Box<Edit>>,
    live: Option<String>,
    /// Whether the engine does not have the latest live state.
    news: bool,
    priority: Option<u8>,
    /// Own clock at arrival less that of the main computer.
    offsets: VecDeque<i64>,
    /// Whether the engine does what the main computer does.
    following: bool,
    /// Why it does not, and when that was last said.
    gone: Option<(String, Instant)>,
    /// Why the engine did not take over the latest state, while the main
    /// computer is there.
    failed: Option<(String, Instant)>,
    copies: Sender<String>,
    copy: Arc<Mutex<Copy>>,
    /// The latest show file of the main computer.
    file: Option<String>,
    /// Whether the main computer is heard.
    there: bool,
    /// Whether it is there and does not let this backup in.
    refuses: bool,
    /// The priority before a take of which it is not known whether it worked.
    unsure: Option<u8>,
    /// `backup take`, and whether `anyway`, once it has been said.
    asked: Option<bool>,
    /// What was last said about these, so that each is said once.
    refused: String,
    problem: Option<String>,
    /// The only one of two network cards that `problem` is about.
    one_card: Option<u8>,
    /// An output that sends nothing and watches the network cards until there
    /// is an engine to do that.
    watch: Option<Output>,
    artnet: Option<String>,
    /// Whether this backup has the light when the main computer does not send,
    /// for the next connection.
    light: Arc<AtomicBool>,
    /// Whether the main computer that is there listens or waits.
    waiting: bool,
    /// How many comparisons in a row have differed, and when the last one was.
    differences: u32,
    compared: Option<Instant>,
    /// Whether one has matched since the checks were last forgotten.
    matched: bool,
    /// Whether the last one had nothing to compare.
    unchecked: bool,
    /// What was last said about being ready.
    ready: Option<Readiness>,
}

impl Follower {
    /// Take note of a connection that is not there.
    fn lost(&mut self, why: String) {
        let was = std::mem::take(&mut self.following);
        self.waiting = false;
        self.forget_checks();
        (self.show, self.live, self.news) = (None, None, false);
        self.failed = None;
        self.offsets.clear();
        self.start_counts();
        // Once, until it is back or the reason is another one that matters.
        if was || self.gone.is_none() {
            self.tell_gone(&why);
            self.gone = Some((why, Instant::now()));
        }
    }

    /// Nothing that was counted before is compared with what comes now.
    fn start_counts(&mut self) {
        (self.applied, self.file_seq, self.checked_us) = (0, 0, i64::MIN);
        (self.playing_seq, self.said) = (0, None);
    }

    /// Returns whether all that is known of the main computer starts anew, or
    /// `None` if the connection is not used.
    fn connected(
        &mut self,
        p: usize,
        says: Says,
        listens: bool,
        run: Option<String>,
        socket: Option<TcpStream>,
    ) -> Option<bool> {
        let others = self.paths.iter().any(|x| x.connected);
        let new_run = run != self.run;
        let path = &mut self.paths[p];
        path.socket = socket;
        path.tried = true;
        // Another run while the one that is followed is still heard is not
        // taken: it may be another computer. A main computer that has started
        // again is taken once the old connection is gone.
        if new_run && others {
            path.close();
            if !std::mem::replace(&mut path.told_other, true) {
                say(&format!(
                    "!!! What answers at {} is NOT the main computer that is heard on the other network. It is not followed while that one is heard",
                    path.address
                ));
            }
            return None;
        }
        path.told_other = false;
        // It holds back now, so what was connected before it did is old.
        let stops =
            listens && (self.following || self.paths.iter().any(|x| x.connected && !x.listens));
        for (n, path) in self.paths.iter_mut().enumerate() {
            if n != p && path.connected && stops && !path.listens {
                (path.connected, path.down) = (false, Some(Instant::now()));
                path.close();
            }
        }
        if new_run || stops {
            (self.show, self.live, self.news) = (None, None, false);
            self.following = false;
        }
        if new_run {
            self.offsets.clear();
            self.start_counts();
            self.run = run;
        }
        // What was played before says nothing of this main computer. One on one
        // network does not say which run it is, so this goes for each new
        // connection, unless it is heard on the other one. It is said again.
        if new_run || !others {
            (self.playing_seq, self.said, self.playing) = (0, None, None);
        }
        let beside = !new_run && !stops && others;
        let path = &mut self.paths[p];
        (path.connected, path.says, path.listens) = (true, says, listens);
        (path.refused, path.seq, path.down) = (None, None, None);
        if beside {
            say(&format!(
                "The main computer is heard at {} too",
                path.address
            ));
        }
        Some(!beside)
    }

    fn disconnected(&mut self, p: usize, why: String) {
        // One of an earlier run is counted as gone already.
        if !std::mem::take(&mut self.paths[p].connected) {
            return;
        }
        if self.paths.iter().any(|x| x.connected) {
            let path = &mut self.paths[p];
            path.down = Some(Instant::now());
            say(&format!(
                "!!! Nothing comes from the main computer at {} any more: {why}. It is still heard on the other network",
                path.address
            ));
            return;
        }
        (self.there, self.refuses) = (false, false);
        self.lost(why);
    }

    fn failed_to_connect(&mut self, p: usize, refused: Refused) -> Result<(), String> {
        let for_good = refused.for_good.then(|| refused.why.clone());
        let path = &mut self.paths[p];
        let new = path.refused != for_good;
        (path.tried, path.refused, path.connected) = (true, for_good, false);
        if self.paths.iter().any(|x| x.connected) {
            if refused.for_good && new {
                say(&format!(
                    "error: {}. The other network goes on",
                    refused.why
                ));
            }
            return Ok(());
        }
        let why = self.paths.iter().find_map(|x| x.refused.clone());
        // One that refuses is there.
        (self.there, self.refuses) = (why.is_some(), why.is_some());
        // At the start all are tried before it is given up.
        if !self.holds && self.gone.is_none() {
            if self.paths.iter().any(|x| !x.tried) {
                return Ok(());
            }
            if let Some(why) = why {
                return Err(why);
            }
        }
        self.refused(refused)
    }

    fn tell_gone(&self, why: &str) {
        if self.refuses {
            return self.tell_refuses();
        }
        match self.holds {
            true => say(&format!(
                "\n!!! THE MAIN COMPUTER IS GONE: {why}\n!!! This backup goes on by itself from the last state. It connects again when it can\n"
            )),
            false => say(&format!(
                "THE MAIN COMPUTER IS NOT THERE: {why}. Nothing is sent. Trying again"
            )),
        }
    }

    fn tell_refuses(&self) {
        let goes_on = match self.holds {
            true => "This backup goes on by itself from the last state",
            false => "Nothing is sent",
        };
        say(&format!(
            "!!! THE MAIN COMPUTER IS THERE, BUT REFUSES THIS BACKUP: {}\n!!! {goes_on}",
            self.refused
        ));
    }

    fn refused(&mut self, refused: Refused) -> Result<(), String> {
        let Refused { for_good, why } = refused;
        if for_good && why != self.refused {
            match why.contains("did not accept the key") {
                true => say(&format!(
                    "error: {why}. The main computer there has another key. To follow it, quit with q and start the backup again with that key. q ENDS WHAT THIS BACKUP SENDS, so first see that the main computer sends"
                )),
                false => say(&format!("error: {why}")),
            }
            self.refused = why.clone();
        }
        // The main computer is there and another backup has the place, so two
        // would send. This one stops.
        if why.contains("another backup that sends") && self.holds {
            self.stop();
            say("!!! NOTHING IS SENT by this backup any more: another one has its place. It takes over again if that one goes");
        }
        self.lost(why);
        Ok(())
    }

    /// Returns whether all goes on.
    fn event(&mut self, event: Event) -> Result<bool, String> {
        match event {
            Event::Line(line) if take_asked(&line).is_some() => self.asked = take_asked(&line),
            Event::Line(line) => match line.trim() {
                "q" => return Ok(false),
                "s" => self.status(),
                "help" => say(HELP),
                _ => say(&format!(
                    "error: a backup takes no commands that change the light. {HELP}"
                )),
            },
            // Only q ends what is sent, also where there is no terminal.
            Event::EndOfInput => say(
                "No more input. The backup goes on until it is killed, and --stop-backup then ends what it sends",
            ),
            Event::Connected(p, priority, says, listens, run, socket) => {
                match self.connected(p, says, listens, run, socket) {
                    None => return Ok(true),
                    Some(false) => {
                        self.waiting |= listens;
                        return Ok(true);
                    }
                    Some(true) => {}
                }
                self.waiting = listens;
                if listens && self.has_light() {
                    self.gone = None;
                    say("\n!!! THE MAIN COMPUTER IS BACK AND SENDS NOTHING. This backup has the light and goes on sending it. main take, typed there, gives it back\n");
                }
                self.forget_checks();
                (self.there, self.refuses) = (true, false);
                say("The main computer is there");
                self.priority = priority;
                self.has_show = false;
                self.refused.clear();
            }
            Event::Offered(p, line, at) => {
                if self.paths[p].connected {
                    self.offered(p, *line, at)?;
                }
            }
            Event::Lost(p, why) => self.disconnected(p, why),
            Event::Failed(p, refused) => self.failed_to_connect(p, refused)?,
        }
        Ok(true)
    }

    /// A line of the main computer. What is not newer than what came on the
    /// other network is dropped.
    fn offered(&mut self, p: usize, line: Offered, at: i64) -> Result<(), String> {
        let sent = matches!(
            line,
            Offered::State { .. } | Offered::Live(_) | Offered::Check(_)
        );
        if sent && !self.waiting {
            self.heard = Some(Timestamp::now());
        }
        match line {
            Offered::Seq(n) => self.paths[p].seq = Some(n),
            Offered::Clock(main) => {
                if self.offsets.len() >= SAMPLES * self.paths.len() {
                    self.offsets.pop_front();
                }
                self.offsets.push_back(at.saturating_sub(main));
            }
            Offered::State { show, live } => {
                if self.newer(p) {
                    (self.show, self.has_show) = (Some(show), false);
                    (self.live, self.news) = (encode(&live).ok(), true);
                }
            }
            Offered::Live(live) => {
                if self.newer(p) {
                    (self.live, self.news) = (encode(&live).ok(), true);
                }
            }
            Offered::Give => self.give(p),
            Offered::File(text) => {
                let seq = self.paths[p].seq.take();
                if seq.is_none_or(|n| n > self.file_seq) {
                    self.file_seq = seq.unwrap_or(0);
                    self.file = Some(text.clone());
                    let _ = self.copies.send(text);
                }
            }
            Offered::Playing(text) => {
                let seq = self.paths[p].seq.take();
                if seq.is_none_or(|n| n > self.playing_seq) {
                    self.playing_seq = seq.unwrap_or(0);
                    self.said = Some(text);
                }
            }
            // Of the state before it, which the engine must have.
            Offered::Check(main) => {
                // On two networks: only of the state that is here, and once.
                let seq = self.paths[p].seq.take();
                let fits = |n| n == self.applied && main.at_us > self.checked_us;
                if seq.is_none_or(fits) {
                    self.checked_us = main.at_us;
                    self.take_over()?;
                    self.check(main);
                }
            }
        }
        // What one that waits plays is not what was played with the light.
        if let (false, Some(said)) = (self.waiting, &self.said) {
            self.playing = Some(said.clone());
        }
        Ok(())
    }

    /// Whether the state that comes now on this connection is a newer one, or
    /// the same while it is not followed. On one network they all are.
    fn newer(&mut self, p: usize) -> bool {
        match self.paths[p].seq.take() {
            None => true,
            Some(n) if n > self.applied || n == self.applied && !self.following => {
                self.applied = n;
                true
            }
            Some(_) => false,
        }
    }

    /// Whether this backup sends a state of the main computer.
    fn has_light(&self) -> bool {
        let sends = self
            .engine
            .as_ref()
            .is_some_and(|e| e.welcome.send.is_some());
        self.holds && sends && self.down.is_none()
    }

    /// Give the main computer, which waits, what is live here.
    fn give(&mut self, p: usize) {
        let given = self.given();
        // It is asked on both networks, and said once.
        let again = self
            .gave
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1));
        let question = self.paths[p].seq.take();
        let says = &self.paths[p].says;
        let told = match question {
            None => says.give(&given),
            Some(question) => says.give_numbered(question, &given),
        };
        match (told, &given) {
            (Err(e), _) => say(&format!(
                "error: the main computer did not get the state: {e}"
            )),
            (Ok(()), Err(why)) => say(&format!("error: the state was not given: {why}")),
            (Ok(()), Ok(_)) if again => {}
            (Ok(()), Ok(_)) => {
                self.gave = Some(Instant::now());
                say("The main computer takes the show and what is live from here");
            }
        }
    }

    fn given(&self) -> Result<Given, String> {
        let engine = self.engine.as_ref().filter(|_| self.has_light());
        let engine = engine.ok_or("this backup does not send a state")?;
        let offset = self.offsets.iter().min();
        let offset = offset.ok_or("the clock of the main computer is not known yet")?;
        let main_us = micros(self.start).saturating_sub(*offset);
        match engine.request(&Request::Give { main_us })? {
            Answer::Given(given) => Ok(*given),
            _ => Err("the engine gave an answer that does not fit".into()),
        }
    }

    fn forget_checks(&mut self) {
        (self.differences, self.compared) = (0, None);
        (self.matched, self.unchecked) = (false, false);
    }

    /// Compare what the engine sends with what the main computer sends.
    fn check(&mut self, main: Check) {
        if !self.following || self.news {
            return;
        }
        let Some(engine) = &self.engine else { return };
        // One that cannot be made leaves what was compared to grow old.
        let Ok(Answer::Checked { compared, differ }) = engine.request(&Request::Check(main)) else {
            return;
        };
        self.unchecked = compared == 0;
        self.differences = match differ {
            0 => 0,
            _ => self.differences.saturating_add(1),
        };
        self.matched |= compared > 0 && differ == 0;
        self.compared = Some(Instant::now());
    }

    fn readiness(&self) -> Readiness {
        if self.down.is_some() {
            Readiness::NoEngine
        } else if !self.following || self.failed.is_some() {
            Readiness::NotFollowing
        } else if self.problem.is_some() && self.one_card.is_none() {
            Readiness::CannotSend
        } else if self.differences >= DIFFERENCES {
            Readiness::Differs
        } else if self.compared.is_some_and(|at| at.elapsed() > OLD) {
            Readiness::Old
        } else if self.unchecked {
            Readiness::Unchecked
        } else if !self.matched {
            Readiness::Waiting
        } else {
            match self.one_card {
                None => Readiness::Ready,
                Some(0) => Readiness::ReadyNotFirst,
                Some(_) => Readiness::ReadyNotSecond,
            }
        }
    }

    /// Tell the main computer whether this backup is ready, and the user when
    /// that changes.
    fn judge(&mut self) {
        let ready = self.readiness();
        for path in &self.paths {
            path.says.set(ready, self.compared);
        }
        // Before it has been ready or not, the other messages say enough.
        let quiet = matches!(ready, Readiness::Waiting | Readiness::NotFollowing);
        if self.ready == Some(ready) || (self.ready.is_none() && quiet) {
            return;
        }
        match ready {
            Readiness::Ready => say(&ready.to_string()),
            _ => say(&format!("!!! {ready}")),
        }
        self.ready = Some(ready);
    }

    fn status(&self) {
        say(&self.readiness().to_string());
        if let Some(problem) = &self.problem {
            say(&format!("error: {problem}"));
        }
        if self.refuses && self.down.is_none() {
            return self.tell_refuses();
        }
        say(match self.there {
            true => "The main computer is there",
            false => "The main computer is NOT there",
        });
        for path in self.paths.iter().filter(|_| self.paths.len() > 1) {
            let how = match path.connected {
                true => "heard",
                false => "NOT heard",
            };
            say(&format!("At {}: {how}", path.address));
        }
        if self.down.is_some() {
            return say("!!! NOTHING IS SENT: the engine of this backup does not answer");
        }
        if let Some((why, _)) = &self.failed {
            return self.tell_failed(why);
        }
        say(match (self.following, self.holds) {
            (true, _) => "Following the main computer",
            (false, true) if self.waiting => {
                "THE MAIN COMPUTER SENDS NOTHING. This backup has the light until main take is typed there"
            }
            (false, true) => {
                "THE MAIN COMPUTER IS GONE. This backup goes on by itself from the last state"
            }
            (false, false) => "Waiting for the main computer. Nothing is sent",
        });
        if !self.following && !self.refused.is_empty() {
            say(&self.refused);
        }
    }

    fn tell_failed(&self, why: &str) {
        let sends = match self.holds {
            true => "This backup sends an earlier state",
            false => "Nothing is sent",
        };
        say(&format!(
            "!!! NOT FOLLOWING: the state was not taken over: {why}. {sends}"
        ));
    }

    /// What it sends with, or `None` if it must not take over from this one.
    fn send(&mut self) -> Result<Option<Option<Send>>, String> {
        let Some((interface, to)) = self.options.send else {
            return Ok(Some(None));
        };
        match self.priority {
            Some(0) => {
                self.stop();
                Err("the main computer sends with sACN priority 0, and a backup must be below it, which nothing is. Start the main computer with a priority of at least 1".into())
            }
            Some(main) => Ok(Some(Some(Send {
                interface,
                to,
                priority: main - 1,
                second: self.options.second,
            }))),
            None => {
                let why = "it sends nothing itself, so there is no priority to go under. Start it with --send";
                if self.refused != why {
                    say(&format!("error: not following the main computer: {why}"));
                    self.refused = why.into();
                }
                self.news = false;
                Ok(None)
            }
        }
    }

    /// Give the engine the latest state, if it does not have it.
    fn take_over(&mut self) -> Result<(), String> {
        if !self.news || self.show.is_none() || self.offsets.is_empty() {
            return Ok(());
        }
        let Some(send) = self.send()? else {
            return Ok(());
        };
        // Its priority cannot be changed. The main computer is there, so it can
        // end and start again.
        let sends = self.engine.as_ref().map(|e| e.welcome.send.as_ref());
        let priority = |s: Option<&Send>| s.map(|s| s.priority);
        if sends.is_some_and(|old| priority(old) != priority(send.as_ref())) {
            self.stop();
        }
        if self.engine.is_none() {
            self.engine = Some(launch(Config {
                show: self.id.clone(),
                rate: self.options.rate,
                file: send.as_ref().map(|_| self.options.engine_file.clone()),
                send: send.clone(),
                offer: None,
                second_offer: None,
                backup: true,
            })?);
            self.has_show = false;
        }
        let (Some(engine), Some(live), Some(offset)) =
            (&self.engine, &self.live, self.offsets.iter().min())
        else {
            return Ok(());
        };
        let request = Request::TakeOver {
            show: self.show.clone().filter(|_| !self.has_show),
            live: live.clone(),
            main_us: micros(self.start).saturating_sub(*offset),
        };
        match engine.request(&request) {
            Ok(_) => {}
            // It is looked after in `look`, and then gets it again.
            Err(e) if e == LOST => return Ok(()),
            Err(e) => {
                (self.following, self.news) = (false, false);
                self.forget_checks();
                if self.failed.as_ref().is_none_or(|(old, _)| *old != e) {
                    self.tell_failed(&e);
                    self.failed = Some((e, Instant::now()));
                }
                return Ok(());
            }
        }
        let new_show = !std::mem::replace(&mut self.has_show, true);
        (self.news, self.holds) = (false, true);
        self.waiting = false;
        if !std::mem::replace(&mut self.following, true) {
            (self.gone, self.failed) = (None, None);
            match self.engine.as_ref().and_then(|e| e.welcome.send.as_ref()) {
                Some(send) => say(&format!("FOLLOWING the main computer. SENDING {send}")),
                None => say("FOLLOWING the main computer. Dry run: nothing is sent"),
            }
            say(NOT_BACKED_UP);
        }
        if new_show && send.is_some_and(|s| s.to.is_none()) {
            self.tell_artnet();
        }
        Ok(())
    }

    fn tell_artnet(&mut self) {
        let Some(Ok(Answer::Look(look))) = self
            .engine
            .as_ref()
            .map(|e| e.request(&Request::Ask(Ask::Look)))
        else {
            return;
        };
        let routes = self.show.as_ref().and_then(|s| s.routes.as_ref());
        let note = routes.and_then(|r| artnet_note(&look.universes, r));
        if note != self.artnet {
            if let Some(note) = &note {
                say(note);
            }
            self.artnet = note;
        }
    }

    /// See to the engine, and remind of a main computer that is gone. Fails if
    /// the engine is gone for good, so that this program ends and another backup
    /// can have its place at the main computer.
    fn look(&mut self) -> Result<(), String> {
        if let Some((why, at)) = &mut self.gone {
            if at.elapsed() >= REMIND {
                *at = Instant::now();
                let why = why.clone();
                self.tell_gone(&why);
            }
        }
        if let Some((why, at)) = &mut self.failed {
            if at.elapsed() >= REMIND {
                *at = Instant::now();
                let why = why.clone();
                self.tell_failed(&why);
            }
        }
        // One network that is gone is not to be forgotten, also one that was
        // never there.
        let heard = self.paths.iter().any(|p| p.connected);
        for path in self.paths.iter_mut().filter(|p| heard && !p.connected) {
            if path.down.get_or_insert_with(Instant::now).elapsed() >= REMIND {
                path.down = Some(Instant::now());
                say(&format!(
                    "!!! The main computer is NOT heard at {}, only on the other network",
                    path.address
                ));
            }
        }
        let Some(engine) = &self.engine else {
            let watch = self.watch.as_ref();
            let lone = watch.and_then(Output::lone_trouble).map(|(card, _)| card);
            self.see_problem(watch.and_then(Output::trouble), lone);
            return Ok(());
        };
        let (problem, one_card) = match engine.request(&Request::Ask(Ask::Look)) {
            Ok(Answer::Look(look)) => (look.problem, look.one_card),
            Ok(_) => (None, None),
            Err(_) => {
                if let Some(again) = engine.again() {
                    say("The engine had stopped and was started again");
                    (self.engine, self.down) = (Some(again), None);
                    self.forget_checks();
                    // It may not have the last things that it was told.
                    self.has_show = false;
                    self.news = self.following;
                    return Ok(());
                }
                if self.down.is_none() {
                    say("!!! NOTHING IS SENT: the engine of this backup does not answer");
                }
                let since = *self.down.get_or_insert_with(Instant::now);
                // Its file goes when it is ended, or given up.
                let ended = engine.welcome.send.is_some() && !self.options.engine_file.exists();
                // One that may have taken over has another file, and sends.
                return match self.unsure.is_none() && (ended || since.elapsed() > ENGINE_BACK) {
                    true => Err("THE ENGINE OF THIS BACKUP IS GONE, AND NOTHING IS SENT. Start the backup again".into()),
                    false => Ok(()),
                };
            }
        };
        self.down = None;
        self.see_problem(problem, one_card);
        Ok(())
    }

    /// What is wrong with what is sent, said when it changes.
    fn see_problem(&mut self, problem: Option<String>, one_card: Option<u8>) {
        self.one_card = one_card;
        if problem != self.problem {
            match &problem {
                Some(e) => say(&format!("error: {e}")),
                None => say("output works again"),
            }
            self.problem = problem;
        }
    }

    /// `backup take`. One that fails leaves the backup as it was.
    fn take(&mut self, anyway: bool, open: &Open) -> Result<Taken, String> {
        say("Taking over. The main computer must be stopped, as this one then sends in its place");
        if self.there {
            say("!!! WARNING: THE MAIN COMPUTER IS STILL HEARD. Stop it now, or both send with the same priority and the light can be wrong");
        }
        if self.down.is_some() {
            return Err("the engine of this backup does not answer".into());
        }
        // One that did not answer may be there again.
        if let Some(again) = self
            .engine
            .as_ref()
            .filter(|e| e.is_lost())
            .and_then(Client::again)
        {
            self.engine = Some(again);
        }
        let engine = self.engine.as_ref().filter(|_| self.holds);
        let engine = engine.ok_or("no state of the main computer has been taken over yet")?;
        let Answer::Show(stage) = engine.request(&Request::Ask(Ask::Show))? else {
            return Err("the engine gave an answer that does not fit".into());
        };
        let Answer::Look(look) = engine.request(&Request::Ask(Ask::Look))? else {
            return Err("the engine gave an answer that does not fit".into());
        };
        let folder = lock(&self.copy).folder.clone();
        let text = self.file.clone().or_else(|| last_copy(&folder));
        let text = text.ok_or("there is no copy of the show of the main computer")?;
        let unread = |e: String| format!("the copy of the show cannot be opened: {e}");
        let patched = stage.patch.clone().unwrap_or_else(|| Patched {
            units: Default::default(),
            types: Default::default(),
        });
        let mut show = Show::loads(&text).map_err(unread)?;
        // So that the file says all by itself, also without the rig.
        show.patch.get_or_insert_with(|| patched.units.clone());
        let text = show.dumps();
        let fade_us = stage.fade.map_or(0, |f| f.up_us);
        let mut runner = open(&text, &patched, fade_us).map_err(unread)?;
        let differs = runner.differs(&stage, &look);
        if !differs.is_empty() && !anyway {
            let differs = differs.join(", ");
            return Err(format!(
                "the copy of the show is not what is on stage: {differs} differ, so the light can change there. backup take anyway takes over all the same"
            ));
        }
        let now = engine.welcome.send.as_ref().map(|s| s.priority);
        // An earlier take that was not answered may have worked.
        let done = self.unsure.is_some() && now != self.unsure;
        let before = if done { self.unsure } else { now };
        let file = before.map(|_| self.options.taken_file.clone());
        if let Some(file) = file.as_ref().filter(|_| !done) {
            // One that was left behind by a killed engine is removed.
            if !matches!(Client::find(file), Ok(None)) {
                return Err("a main computer still sends on this computer. Quit it with q; only if its program is gone, --stop-engine ends it".into());
            }
        }
        let path = {
            let mut copy = lock(&self.copy);
            let failed = |e: io::Error| format!("the copy of the show was not written: {e}");
            copy.keep(text).map_err(failed)?;
            let path = copy.mine.as_ref().map(|(path, _)| path.clone());
            path.ok_or("the copy of the show was not written")?
        };
        // Of a show that had this name before.
        let _ = autosave::set_aside(&autosave::path_for(&path));
        let _ = autosave::set_aside(&history::path_for(&path));
        // Before it takes over, so that it is there however this ends.
        if before.is_some() {
            let record = taken_record(&self.options.taken_file);
            let second = self.options.second_address.map(|a| format!("{a}\n"));
            let text = format!(
                "{}\n{}\n{}",
                self.options.address,
                self.options.key,
                second.unwrap_or_default()
            );
            write_private(&record, &text).map_err(|e| format!("{}: {e}", record.display()))?;
        }
        let engine = self.engine.as_ref().ok_or("the engine is gone")?;
        let took = match done {
            true => Took::Yes(None),
            false => ask_take(engine, file, before, ASK_AGAIN),
        };
        let again = match took {
            Took::Yes(again) => again,
            Took::No(why, again) => {
                forget_taken(&self.options.taken_file);
                self.engine = again.or(self.engine.take());
                self.unsure = None;
                return Err(why);
            }
            Took::Unknown => {
                self.unsure = before;
                return Err("THE ENGINE DOES NOT ANSWER, so it is NOT KNOWN whether it has taken over. Type backup take again when it answers".into());
            }
        };
        // From here on there is no way back, and the engine plays on.
        lock(&self.copy).taken = true;
        let mut engine = again
            .or_else(|| self.engine.take())
            .ok_or("the engine is gone")?;
        engine.welcome.loaded = true;
        if let Some(send) = &mut engine.welcome.send {
            send.priority = before.unwrap_or(0).saturating_add(1);
        }
        let now = engine.welcome.send.clone();
        if let Err(e) = runner.connect(engine) {
            say(&format!(
                "error: the desk did not get all of the engine: {e}. The light goes on"
            ));
        }
        say(&format!(
            "TAKEN OVER. This is an ordinary desk now, with the show {}. Values that plugins held on the main computer are not there",
            path.display()
        ));
        match &now {
            Some(send) => {
                say(&format!("SENDING {send}"));
                say("Only q ends what is sent, also when input ends. If the old main computer comes back, stop it: both would send with the same priority");
                for path in &self.paths {
                    watch(path.address, self.options.key.clone());
                }
            }
            None => say("Dry run: nothing is sent"),
        }
        if now.is_some_and(|s| s.to.is_none()) {
            say(&runner.outputs());
        }
        Ok(Taken {
            runner,
            show: path,
            patched,
            fade_us,
            heard: self.heard,
            playing: self
                .playing
                .as_deref()
                .and_then(|text| serde_json::from_str(text).ok()),
        })
    }

    /// End what is sent.
    fn stop(&mut self) {
        if let Some(engine) = self.engine.take() {
            if let Err(e) = engine.request(&Request::Do(Do::Stop)) {
                say(&format!("error: {e}"));
            }
        }
        self.holds = false;
    }
}

fn launch(config: Config) -> Result<Client, String> {
    let program = std::env::current_exe().map_err(|e| format!("the engine did not start: {e}"))?;
    let mut program = Command::new(program);
    program.arg("--engine");
    Client::launch(program, &config)
}

/// Follow the main computer until the user quits or takes over. This program
/// must be one that is an engine when started with `--engine`, as `lumora-play`
/// is. After `backup take` it has read standard input up to that line.
pub fn run(options: Options, open: &Open) -> Result<Option<Taken>, String> {
    // The rate is in it, as the engine tells nothing else of it.
    let id = format!("backup of {} at {} Hz", options.address, options.rate);
    let mut sends = None;
    let (mut watch, mut wrong) = (None, None);
    if let Some((interface, to)) = options.send {
        // Find out now whether it can send, not when it has to. Sends nothing.
        let mut config = output::Config::new(interface, vec![1], [0; 16]);
        if let Some(to) = to {
            config.destination = output::Destination::Unicast(to);
        }
        config.second = options.second;
        let output = Output::new(config).map_err(|e| e.to_string())?;
        wrong = output.trouble();
        if let Some(wrong) = &wrong {
            say(&format!("!!! {wrong}"));
        }
        watch = Some(output);
        sends = Some(identity(&options.home.join("backup"))?);
    }
    // Also without --send, so that nothing is said to be silent that is not.
    let found = Client::find(&options.engine_file);
    // One that is in use is not to be ended from here, which would end the light
    // of the backup that runs.
    let engine = found.map_err(|e| match e.contains("already open") {
        true => "a backup is already running with this home folder. Use that one; q there ends it"
            .into(),
        false => e.replace("--stop-engine", "--stop-backup"),
    })?;
    if let Some(old) = &engine {
        let send = old.welcome.send.as_ref();
        let sends = send.map(|s| (s.interface, s.to));
        let second = send.and_then(|s| s.second);
        let other = sends != options.send || send.is_some() && second != options.second;
        if old.welcome.show != id || other {
            let sent = send.map(Send::to_string).unwrap_or_default();
            return Err(format!(
                "the engine of an earlier backup is still sending, as {}, {sent}. It goes on like that. Start the backup with the same settings to take it over, or end it and its light with --stop-backup",
                old.welcome.show
            ));
        }
    }
    let second = options.second_address.map(|a| format!(" and {a}"));
    say(&format!(
        "BACKUP of {}{}. {HELP}",
        options.address,
        second.unwrap_or_default()
    ));
    say(NOT_BACKED_UP);
    let holds = engine.as_ref().is_some_and(|e| e.welcome.loaded);
    match engine.as_ref().and_then(|e| e.welcome.send.as_ref()) {
        Some(send) if holds => say(&format!(
            "The engine was still running, and goes on sending the last state {send}"
        )),
        _ => say("Nothing is sent before the first state is here"),
    }
    let (events, rx) = mpsc::channel();
    let start = Instant::now();
    // Before the first connection, which says it.
    let sending = engine.as_ref().is_some_and(|e| e.welcome.send.is_some());
    let light = Arc::new(AtomicBool::new(holds && sending));
    let addresses: Vec<_> = std::iter::once(options.address)
        .chain(options.second_address)
        .collect();
    // What tells the main computer that both connections are of one backup.
    let twin = match (addresses.len(), &sends) {
        (1, _) => None,
        (_, Some(id)) => Some(id.clone()),
        (_, None) => Some(random_id()?),
    };
    for (path, &address) in addresses.iter().enumerate() {
        let (key, events) = (options.key.clone(), events.clone());
        let (light, sends) = (light.clone(), sends.clone());
        let twin = twin.clone().map(|id| Twin {
            id,
            path: path as u8,
        });
        std::thread::spawn(move || listen((path, address), key, sends, twin, light, start, events));
    }
    // Whether the last `backup take` worked, so that the desk that comes then
    // gets the lines after it.
    let (took, taken) = mpsc::channel::<bool>();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let take = take_asked(&line).is_some();
            if events.send(Event::Line(line)).is_err() {
                return;
            }
            if take && taken.recv().unwrap_or(true) {
                return;
            }
        }
        let _ = events.send(Event::EndOfInput);
    });
    let copy = Arc::new(Mutex::new(Copy {
        folder: options.home.join("backup"),
        mine: None,
        taken: false,
    }));
    let mut follower = Follower {
        paths: addresses.into_iter().map(Way::new).collect(),
        run: None,
        applied: 0,
        file_seq: 0,
        playing_seq: 0,
        said: None,
        playing: None,
        checked_us: i64::MIN,
        gave: None,
        heard: None,
        copies: copier(copy.clone()),
        copy,
        file: None,
        there: false,
        refuses: false,
        unsure: None,
        asked: None,
        options,
        id,
        start,
        engine,
        holds,
        down: None,
        has_show: false,
        show: None,
        live: None,
        news: false,
        priority: None,
        offsets: VecDeque::new(),
        following: false,
        gone: None,
        failed: None,
        refused: String::new(),
        problem: wrong,
        one_card: None,
        watch,
        artnet: None,
        light,
        waiting: false,
        differences: 0,
        compared: None,
        matched: false,
        unchecked: false,
        ready: None,
    };
    let mut next = Instant::now();
    'all: loop {
        let first = rx.recv_timeout(next.saturating_duration_since(Instant::now()));
        // All that waits, so that only the latest state goes to the engine.
        let mut waiting: Vec<Event> = first.into_iter().collect();
        waiting.extend(rx.try_iter());
        for event in waiting {
            if !follower.event(event)? {
                break 'all;
            }
        }
        follower.take_over()?;
        let has = follower.has_light();
        follower.light.store(has, Ordering::SeqCst);
        if let Some(anyway) = follower.asked.take() {
            match follower.take(anyway, open) {
                Ok(desk) => {
                    let _ = took.send(true);
                    return Ok(Some(desk));
                }
                Err(e) => {
                    say(&format!(
                        "!!! NOT TAKEN OVER: {e}. This stays a backup as it was"
                    ));
                    let _ = took.send(false);
                }
            }
        }
        if Instant::now() >= next {
            follower.look()?;
            follower.judge();
            next = Instant::now() + LOOK;
        }
    }
    follower.stop();
    say("The backup has stopped");
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_engine::route::Route;

    #[test]
    fn a_copy_never_takes_the_place_of_what_others_wrote() {
        let folder = std::env::temp_dir().join(format!("lumora-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("show-1.json"), "theirs").unwrap();
        let mut copy = Copy {
            folder: folder.clone(),
            mine: None,
            taken: false,
        };
        let second = copy.keep("one".into()).unwrap().unwrap();
        assert_eq!(second, folder.join("show-2.json"));
        assert_eq!(copy.keep("two".into()).unwrap(), None);
        std::fs::write(&second, "changed by the user").unwrap();
        let third = copy.keep("three".into()).unwrap().unwrap();
        assert_eq!(third, folder.join("show-3.json"));
        let read = |path| std::fs::read_to_string(path).unwrap();
        assert_eq!(read(folder.join("show-1.json")), "theirs");
        assert_eq!(read(second), "changed by the user");
        assert_eq!(read(third), "three");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn universes_that_go_as_artnet_are_named() {
        let node = "127.0.0.1:6454".parse().unwrap();
        let mut routes = Routes::default();
        assert_eq!(artnet_note(&[1, 2], &routes), None);
        routes.own.insert(1, vec![Route::artnet(node)]);
        routes
            .own
            .insert(2, vec![Route::artnet(node), Route::sacn(None)]);
        let note = artnet_note(&[1, 2, 3], &routes).unwrap();
        assert!(note.contains("universes 1 only as Art-Net"), "{note}");
        assert!(note.contains("Universes 2 also go"), "{note}");
    }

    /// An engine that sends with `before`, reads what it is asked, hangs up
    /// without an answer, and lets the desk in again with `after`, if at all.
    fn lost_answer(before: u8, after: Option<u8>) -> Took {
        use lumora_engine::wire::{Address, Welcome};
        use std::io::BufRead;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = Address {
            port: listener.local_addr().unwrap().port(),
            key: "key".into(),
            pid: std::process::id(),
        };
        let folder = std::env::temp_dir();
        let file = folder.join(format!("lumora-take-{}.json", address.port));
        std::fs::write(&file, encode(&address).unwrap()).unwrap();
        let engine = std::thread::spawn(move || {
            let greet = |priority| {
                let (stream, _) = listener.accept().unwrap();
                let mut lines = io::BufReader::new(stream);
                lines.read_line(&mut String::new()).unwrap();
                let welcome: Result<Welcome, String> = Ok(Welcome {
                    not_listening: Vec::new(),
                    show: "backup".into(),
                    send: Some(Send {
                        interface: Ipv4Addr::LOCALHOST,
                        to: None,
                        priority,
                        second: None,
                    }),
                    loaded: true,
                    plugin: None,
                    offer: None,
                    second_offer: None,
                });
                let welcome = encode(&welcome).unwrap() + "\n";
                lines.get_mut().write_all(welcome.as_bytes()).unwrap();
                lines
            };
            greet(before).read_line(&mut String::new()).unwrap();
            if let Some(after) = after {
                greet(after);
            }
        });
        let client = Client::find(&file).unwrap().unwrap();
        let took = ask_take(&client, None, Some(before), Duration::from_millis(500));
        engine.join().unwrap();
        std::fs::remove_file(file).unwrap();
        took
    }

    #[test]
    fn a_lost_answer_to_take_is_settled_by_what_the_engine_is() {
        assert!(matches!(lost_answer(99, Some(100)), Took::Yes(Some(_))));
        assert!(matches!(lost_answer(99, Some(99)), Took::No(_, Some(_))));
        assert!(matches!(lost_answer(99, None), Took::Unknown));
    }
}
