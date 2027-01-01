//! A small HTTP server for the control page, for this computer and, if asked
//! for, for users on a network.
//!
//! The page for this computer must listen on a loopback address. A web page
//! from elsewhere cannot control the lights either: `Host` must be this server,
//! which stops DNS rebinding, and a command must come from its own page
//! (`Origin`).
//!
//! On the network, all but the files of the page also needs the key of a user,
//! and their role decides what they may, see [`crate::users`]. Nothing is
//! encrypted.
//!
//! The state says which users have pages that asked for it just now.
//!
//! Other programs come in at `/api/` and `/mcp`, with a key, see [`crate::apps`].
//! Only on this computer.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use lumora_engine::cues::{MAX_TEMPO, MIN_TEMPO};
use lumora_engine::effects::SPEED_UNIT;
use lumora_engine::wire::{TempoSource, Timing};

use crate::actions;
use crate::apps::{Right, Want, NOBODY};
use crate::canvas::Page;
use crate::colour_import::{self, Upload};
use crate::mcp;
use crate::mvr;
use crate::show::tempo_source;
use crate::users::{programmer_name, same_name, Users};

const HTML: &str = "text/html";
const SCRIPT: &str = "text/javascript";
const STYLE: &str = "text/css";
/// Path, kind and text.
const FILES: [(&str, &str, &str); 30] = [
    ("/start.js", SCRIPT, include_str!("../ui/start.js")),
    ("/start.css", STYLE, include_str!("../ui/start.css")),
    ("/", HTML, include_str!("../ui/canvas.html")),
    ("/common.js", SCRIPT, include_str!("../ui/common.js")),
    ("/setup.js", SCRIPT, include_str!("../ui/setup.js")),
    // Where it was at first.
    ("/canvas", HTML, include_str!("../ui/canvas.html")),
    ("/press.js", SCRIPT, include_str!("../ui/press.js")),
    ("/apps.js", SCRIPT, include_str!("../ui/apps.js")),
    ("/why.js", SCRIPT, include_str!("../ui/why.js")),
    ("/sheets.js", SCRIPT, include_str!("../ui/sheets.js")),
    ("/fixtures.js", SCRIPT, include_str!("../ui/fixtures.js")),
    ("/track.js", SCRIPT, include_str!("../ui/track.js")),
    ("/macros.js", SCRIPT, include_str!("../ui/macros.js")),
    ("/keys.js", SCRIPT, include_str!("../ui/keys.js")),
    ("/keyboard.js", SCRIPT, include_str!("../ui/keyboard.js")),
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
/// For all of a request from the network to come, so that one that drips does
/// not keep its place.
const NETWORK_REQUEST: Duration = Duration::from_secs(20);
/// For its headers, which come before anyone says who they are.
const NETWORK_HEAD: Duration = Duration::from_secs(3);
/// Connections from one address on the network. A browser opens up to six.
const MAX_PER_PEER: usize = 12;
/// Commands in one request from the network, and the pages in one.
const NETWORK_LINES: usize = 100;
const NETWORK_PAGES: usize = 512 * 1024;
/// How long a request from the network waits for those before it.
const TURN_WAIT: Duration = Duration::from_secs(1);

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
    TrackMatrix(u64, String, String, String, usize),
    Features(Option<(u64, String)>),
    FixtureSheet(bool, bool),
    FixtureSheetPage(bool, bool, usize),
    GroupSheet(u64),
    GroupSheetPage(u64, usize),
    DesignerSheet(usize),
    /// What the timeline with this id holds.
    Timeline(String),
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
    /// What a user on the network wants. Commands and other pages they may
    /// only give as far as their role goes, see
    /// [`crate::runner::Runner::work_as`] and
    /// [`crate::runner::Runner::set_pages_as`]. Keep `turn` until all of it is
    /// done.
    User {
        name: String,
        right: Right,
        /// The address the request came from, as the history says it.
        from: String,
        call: Box<Call>,
        turn: Turn,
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
    /// What the page on this computer wants of the outside calendar.
    Outside(OutsideAsk),
    /// A CSV file with a curve, chosen in the page on this computer.
    Import(Upload),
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

/// What only the page on this computer asks of the outside calendar: the files
/// there are, and to keep or forget its link. The link is a secret, so it does
/// not come as a command, which is kept and said again, and `Debug` does not
/// show it.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutsideAsk {
    /// The `.ics` files beside the show.
    Files(()),
    /// Keep this link, or forget the one there is.
    Link(Option<String>),
}

impl std::fmt::Debug for OutsideAsk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            OutsideAsk::Files(()) => "Files",
            OutsideAsk::Link(Some(_)) => "Link(hidden)",
            OutsideAsk::Link(None) => "Link(off)",
        })
    }
}

/// The network has one request at a time in the main loop, so that what waits
/// there of it has a bound. The turn is over when this and its copies are gone.
#[derive(Debug, Clone)]
pub struct Turn {
    _held: Arc<Held>,
}

impl PartialEq for Turn {
    fn eq(&self, other: &Turn) -> bool {
        Arc::ptr_eq(&self._held, &other._held)
    }
}

#[derive(Debug, Default)]
struct Turns {
    taken: Mutex<bool>,
    free: Condvar,
}

#[derive(Debug)]
struct Held(Arc<Turns>);

impl Drop for Held {
    fn drop(&mut self) {
        *self.0.taken.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.free.notify_one();
    }
}

/// The next turn, or nothing if none comes soon.
fn take_turn(turns: &Arc<Turns>) -> Option<Turn> {
    let taken = turns.taken.lock().unwrap_or_else(PoisonError::into_inner);
    let waited = turns
        .free
        .wait_timeout_while(taken, TURN_WAIT, |taken| *taken);
    let (mut taken, _) = waited.unwrap_or_else(PoisonError::into_inner);
    if *taken {
        return None;
    }
    *taken = true;
    let held = Arc::new(Held(turns.clone()));
    Some(Turn { _held: held })
}

/// A user on the network who has a turn.
#[derive(Clone)]
struct User {
    name: String,
    right: Right,
    from: String,
    /// Which they sent, to see later that they are still a user.
    key: String,
    turn: Turn,
}

impl User {
    fn asks(self, call: Call) -> Call {
        Call::User {
            name: self.name,
            right: self.right,
            from: self.from,
            call: Box::new(call),
            turn: self.turn,
        }
    }
}

/// Whether it changes nothing, so that the state stays as it is.
fn only_reads(call: &Call) -> bool {
    match call {
        Call::User { call, .. } => only_reads(call),
        call => matches!(
            call,
            Call::State
                | Call::Shows
                | Call::Why(_)
                | Call::Track(..)
                | Call::TrackMatrix(..)
                | Call::Features(_)
                | Call::FixtureSheet(..)
                | Call::FixtureSheetPage(..)
                | Call::GroupSheet(_)
                | Call::GroupSheetPage(..)
                | Call::Timeline(_)
                | Call::Picture(_)
                | Call::ExportMvr
        ),
    }
}

/// Pages of one user that ask at about the same time get the same state.
const FRESH: Duration = Duration::from_millis(40);
/// A page that has not asked for longer than so many states gets all of it.
const STATES: usize = 50;
/// The same for a user on the network, as there can be many of them.
const USER_STATES: usize = 4;
/// The states of a user who has not asked for so long are forgotten, as of one
/// who is no user any more.
const IDLE: Duration = Duration::from_secs(60);
/// A user is here for so long after a page of theirs asked for the state.
const HERE: Duration = Duration::from_secs(10);

/// What time it is, to say who is here.
type Clock = Box<dyn Fn() -> Instant + Send>;

/// The users on the network whose pages have asked for the state.
struct Here {
    now: Clock,
    users: Option<Arc<Users>>,
    /// By name, the key that each sent last, and when.
    asked: BTreeMap<String, (String, Instant)>,
}

impl Here {
    /// A page of this user got the state.
    fn asks(&mut self, user: &User) {
        let asked = (user.key.clone(), (self.now)());
        self.asked.insert(user.name.clone(), asked);
    }

    /// Those who are here, with their role and the number of their programmer
    /// in this state. One who was removed is not. Nothing without a network,
    /// where the state is left as it is.
    fn list(&mut self, state: &Value) -> Option<Value> {
        let users = self.users.as_ref()?;
        let now = (self.now)();
        self.asked
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < HERE);
        if self.asked.is_empty() {
            return Some(json!([]));
        }
        let keys: Vec<&str> = self.asked.values().map(|(key, _)| key.as_str()).collect();
        let found = users.by_keys(&keys);
        let programmers = state["programmers"].as_array();
        let list = self.asked.keys().zip(found).filter_map(|(name, found)| {
            let (_, right) = found.filter(|(found, _)| found == name)?;
            let owner = programmer_name(name);
            let theirs = |p: &&Value| p["user"].as_str().is_some_and(|u| same_name(u, &owner));
            let programmer = programmers.and_then(|all| {
                all.iter()
                    .filter(theirs)
                    .find(|p| p["editing"] == true)
                    .or_else(|| all.iter().find(theirs))
            });
            Some(json!({
                "name": name,
                "role": right.word(),
                "programmer": programmer.map(|p| &p["number"]),
            }))
        });
        Some(Value::Array(list.collect()))
    }

    /// Put the list in this state.
    fn add_to(&mut self, state: &mut Value) {
        if let (Some(list), Some(state)) = (self.list(state), state.as_object_mut()) {
            state.insert("users".into(), list);
        }
    }
}

/// The states that pages may have, so that each gets only what has changed.
/// However many pages a user has, the show is looked at once for them.
struct States {
    /// Unlike those of an earlier start. One for all, so that the number of a
    /// state never means that of another user.
    count: u64,
    /// Of the page at this computer, without a name, and of each user on the
    /// network, who all see something else.
    seen: HashMap<Option<String>, Seen>,
    here: Here,
}

#[derive(Default)]
struct Seen {
    latest: VecDeque<(u64, Value)>,
    /// When the last one was made, until a command changes something.
    at: Option<Instant>,
    asked: Option<Instant>,
}

impl States {
    fn new(users: Option<Arc<Users>>, now: Clock) -> States {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        States {
            count: since.map_or(1, |t| t.as_millis() as u64),
            seen: HashMap::new(),
            here: Here {
                now,
                users,
                asked: BTreeMap::new(),
            },
        }
    }

    /// Something was changed, so each must be looked at again.
    fn changed(&mut self) {
        self.seen.values_mut().for_each(|s| s.at = None);
    }

    fn since(
        &mut self,
        user: Option<&User>,
        known: u64,
        state: impl Fn() -> Result<Value, String>,
    ) -> Result<Value, String> {
        let who = user.map(|u| u.name.as_str());
        self.seen
            .retain(|who, seen| who.is_none() || seen.asked.is_some_and(|at| at.elapsed() < IDLE));
        let most = if who.is_some() { USER_STATES } else { STATES };
        let seen = self.seen.entry(who.map(String::from)).or_default();
        seen.asked = Some(Instant::now());
        let mut fresh = None;
        if seen.at.is_none_or(|at| at.elapsed() >= FRESH) {
            fresh = Some(state()?);
            seen.at = Some(Instant::now());
        }
        // Also when the state is one from before.
        if let Some(user) = user {
            self.here.asks(user);
        }
        // Who is here can change while the rest stays as it was.
        let last = seen.latest.back().map(|(_, last)| last);
        let new = match (fresh, last) {
            (Some(mut new), _) => {
                self.here.add_to(&mut new);
                Some(new)
            }
            (None, Some(last)) => {
                let list = self.here.list(last).filter(|list| last["users"] != *list);
                list.map(|list| {
                    let mut new = last.clone();
                    new["users"] = list;
                    new
                })
            }
            (None, None) => None,
        };
        if let Some(new) = new.filter(|new| last != Some(new)) {
            self.count += 1;
            seen.latest.push_back((self.count, new));
        }
        if seen.latest.len() > most {
            seen.latest.pop_front();
        }
        let (count, now) = seen.latest.back().ok_or("nothing to show")?;
        let old = seen.latest.iter().find(|(n, _)| *n == known);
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
    serve_all(listener, None, handle)
}

/// Whether the page can be served to a network at this address: it must be one
/// address, and not all that there are.
pub fn can_serve_at(address: IpAddr) -> bool {
    let address = address.to_canonical();
    let everyone = matches!(address, IpAddr::V4(a) if a.is_broadcast());
    !(address.is_unspecified() || address.is_multicast() || everyone)
}

/// Like [`serve`], and also on the `network` listener, where `users` come in
/// with their keys.
pub fn serve_all(
    listener: TcpListener,
    network: Option<(TcpListener, Users)>,
    handle: impl Fn(Call) -> Result<Value, String> + Send + Sync + 'static,
) -> io::Result<()> {
    serve_all_at(listener, network, Instant::now, handle)
}

/// Like [`serve_all`], with `now` as the clock that says who of the users is
/// still here, so that a test need not wait.
pub fn serve_all_at(
    listener: TcpListener,
    network: Option<(TcpListener, Users)>,
    now: impl Fn() -> Instant + Send + 'static,
    handle: impl Fn(Call) -> Result<Value, String> + Send + Sync + 'static,
) -> io::Result<()> {
    let network = network.map(|(network, users)| (vec![network], users));
    serve_each_at(listener, network, now, handle)
}

/// Like [`serve_all`], with a listener for each network that the users are on.
pub fn serve_each(
    listener: TcpListener,
    network: Option<(Vec<TcpListener>, Users)>,
    handle: impl Fn(Call) -> Result<Value, String> + Send + Sync + 'static,
) -> io::Result<()> {
    serve_each_at(listener, network, Instant::now, handle)
}

fn serve_each_at(
    listener: TcpListener,
    network: Option<(Vec<TcpListener>, Users)>,
    now: impl Fn() -> Instant + Send + 'static,
    handle: impl Fn(Call) -> Result<Value, String> + Send + Sync + 'static,
) -> io::Result<()> {
    let address = listener.local_addr()?;
    if !address.ip().is_loopback() {
        return Err(io::Error::other("the page is for this computer only"));
    }
    let network = match network {
        Some((listeners, users)) => {
            let mut all = Vec::new();
            for listener in listeners {
                let address = listener.local_addr()?;
                if !can_serve_at(address.ip()) {
                    return Err(io::Error::other(
                        "the page needs one address of the network",
                    ));
                }
                all.push((listener, address));
            }
            Some((all, Arc::new(users)))
        }
        None => None,
    };
    let users = network.as_ref().map(|(_, users)| users.clone());
    let states = Mutex::new(States::new(users, Box::new(now)));
    let handle = Arc::new(move |ask: Ask| {
        let states = || states.lock().unwrap_or_else(PoisonError::into_inner);
        let state = |user: &Option<User>| match user {
            Some(user) => handle(user.clone().asks(Call::State)),
            None => handle(Call::State),
        };
        match ask {
            Ask::State(user) => {
                let mut view = state(&user)?;
                let here = &mut states().here;
                if let Some(user) = &user {
                    here.asks(user);
                }
                here.add_to(&mut view);
                Ok(view)
            }
            Ask::Since(known, user) => states().since(user.as_ref(), known, || state(&user)),
            Ask::Call(call) if only_reads(&call) => handle(call),
            Ask::Call(call) => {
                let result = handle(call);
                states().changed();
                result
            }
        }
    });
    if let Some((listeners, users)) = network {
        // The turns are shared, so that all networks together have one request
        // at a time.
        let users = Arc::new((users, Arc::new(Turns::default())));
        for (network, address) in listeners {
            listen(network, address, Some(users.clone()), handle.clone());
        }
    }
    listen(listener, address, None, handle);
    Ok(())
}

/// Each listener has its own limit of connections, so that the network cannot
/// keep the page at this computer waiting.
fn listen(
    listener: TcpListener,
    address: SocketAddr,
    users: Option<Arc<(Arc<Users>, Arc<Turns>)>>,
    handle: Arc<impl Fn(Ask) -> Result<Value, String> + Send + Sync + 'static>,
) {
    let open = Arc::new(AtomicUsize::new(0));
    // How many connections each address on the network has.
    let peers = Arc::new(Mutex::new(HashMap::<IpAddr, usize>::new()));
    std::thread::spawn(move || loop {
        let Ok((stream, peer)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let peer = users.is_some().then(|| peer.ip());
        if let Some(peer) = peer {
            let mut peers = peers.lock().unwrap_or_else(PoisonError::into_inner);
            let count = peers.entry(peer).or_default();
            if *count >= MAX_PER_PEER {
                open.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            *count += 1;
        }
        let (handle, open, users) = (handle.clone(), open.clone(), users.clone());
        let peers = peers.clone();
        std::thread::spawn(move || {
            // The browser going away is not a problem.
            let _ = answer(stream, address, users.as_deref(), &*handle);
            if let Some(peer) = peer {
                let mut peers = peers.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(count) = peers.get_mut(&peer) {
                    *count -= 1;
                    if *count == 0 {
                        peers.remove(&peer);
                    }
                }
            }
            open.fetch_sub(1, Ordering::SeqCst);
        });
    });
}

enum Ask {
    Call(Call),
    /// The whole state, for the user on the network if it is one.
    State(Option<User>),
    /// What has changed in the state since the one with this number, for the
    /// user on the network if it is one.
    Since(u64, Option<User>),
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

/// What a user on the network needs for a request, other than for the files of
/// the page. `Some(None)` is what the page asks but no user may, and `None` is
/// all else, which is refused as well.
fn needed(method: &str, path: &str) -> Option<Option<Right>> {
    let look = Some(Some(Right::Look));
    let change = Some(Some(Right::Change));
    let route = path.split('?').next().unwrap_or("");
    match (method, path) {
        ("GET", "/state" | "/actions" | "/changes" | "/mvr") => look,
        ("GET", _) if path.starts_with("/state?since=") => look,
        ("GET", _)
            if ["/why/", "/track/", "/programmer/", "/timeline/", "/sheet/"]
                .iter()
                .any(|p| path.starts_with(p)) =>
        {
            look
        }
        // Which commands, their role decides for each, see `Runner::work_as`.
        ("POST", "/command") => look,
        ("POST", "/action" | "/pages" | "/variable" | "/sync") => change,
        // Files, shows and plugins are for the user at this computer.
        ("GET", "/shows") => Some(None),
        ("POST", _)
            if ["/part", "/mvr", "/gdtf", "/plugin", "/colour", "/outside"].contains(&route) =>
        {
            Some(None)
        }
        _ => None,
    }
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
             img-src data:; media-src blob:; font-src data:; base-uri 'none'; form-action 'none'; \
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
    users: Option<&(Arc<Users>, Arc<Turns>)>,
    handle: &dyn Fn(Ask) -> Result<Value, String>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let r = respond(&mut stream, address, users, handle)?;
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
    let wait = users.map_or(TIMEOUT, |_| NETWORK_HEAD);
    stream.set_read_timeout(Some(wait))?;
    let end = Instant::now() + wait;
    let mut part = [0; 65536];
    while Instant::now() < end && stream.read(&mut part)? > 0 {}
    Ok(())
}

fn respond(
    stream: &mut TcpStream,
    address: SocketAddr,
    users: Option<&(Arc<Users>, Arc<Turns>)>,
    handle: &dyn Fn(Ask) -> Result<Value, String>,
) -> io::Result<Response> {
    let mut data = Vec::new();
    let mut part = [0; 4096];
    let deadline = users.map(|_| Instant::now() + NETWORK_REQUEST);
    let head_end = users.map(|_| Instant::now() + NETWORK_HEAD);
    let end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if data.len() > MAX_HEAD {
            return Ok(refuse("431 Request Header Fields Too Large"));
        }
        if let Some(end) = head_end {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            stream.set_read_timeout(Some(left))?;
        }
        match stream.read(&mut part)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => data.extend_from_slice(&part[..n]),
        }
    };
    stream.set_read_timeout(Some(TIMEOUT))?;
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
    let mut names = vec![address.to_string()];
    if users.is_none() {
        names.push(format!("localhost:{}", address.port()));
    }
    let Some(host) = header("host").filter(|h| names.iter().any(|n| n == h)) else {
        return Ok(refuse("403 Forbidden"));
    };
    // Given twice it would count as missing, which for this one lets through.
    if headers.iter().filter(|(k, _)| k == "origin").count() > 1 {
        return Ok(refuse("403 Forbidden"));
    }
    let json = |v: Value| ok("application/json", &v.to_string());
    let result = |r: Result<Value, String>| json(r.unwrap_or_else(|e| json!({ "error": e })));
    // The user on the network who asks, and their role.
    let mut user = None;
    // The address of the one who asks, which the history names.
    let from = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    if let Some((users, _)) = users {
        // No page from elsewhere, also one that knows a key.
        if header("origin").is_some_and(|o| o != format!("http://{host}")) {
            return Ok(refuse("403 Forbidden"));
        }
        let [method, path, _] = request[..] else {
            return Ok(refuse("400 Bad Request"));
        };
        // The files of the page tell nothing of the show.
        if !(method == "GET" && FILES.iter().any(|(at, ..)| *at == path)) {
            // In a frame, which cannot send a key. So it says this and no more.
            if method == "GET" && path.starts_with("/part/") {
                let text = "<p>Parts of plugins are not shown over the network.</p>";
                return Ok(part_page(host, text));
            }
            let key = bearer(header("authorization"));
            let Some((name, right)) = users.by_key(key) else {
                return Ok(refuse("401 Unauthorized"));
            };
            match needed(method, path) {
                Some(Some(needed)) if needed <= right => {
                    user = Some((name, right, from.clone(), key.to_string()))
                }
                Some(needed) => {
                    let why = match needed {
                        Some(needed) => format!(
                            "this needs the right to {}, and {name} may only {}",
                            needed.word(),
                            right.word()
                        ),
                        None => "only the user at the computer can do this".to_string(),
                    };
                    return Ok(result(Err(why)));
                }
                None => return Ok(refuse("403 Forbidden")),
            }
        }
    }
    // A request from the network waits its turn before it goes on.
    let direct = handle;
    let handle = |ask: Ask| {
        let (Some((name, right, from, key)), Some((_, turns))) = (&user, users) else {
            return direct(ask);
        };
        let user = User {
            name: name.clone(),
            right: *right,
            from: from.clone(),
            key: key.clone(),
            turn: take_turn(turns).ok_or("Lumora is busy. Try again")?,
        };
        direct(match ask {
            Ask::Call(call) => Ask::Call(user.asks(call)),
            Ask::State(_) => Ask::State(Some(user)),
            Ask::Since(known, _) => Ask::Since(known, Some(user)),
        })
    };
    if let ["GET" | "POST" | "DELETE", path, _] = request[..] {
        if users.is_none() && (path == "/mcp" || path.starts_with("/api/")) {
            // No page from elsewhere, also one that knows a key.
            let own = format!("http://{host}");
            if header("origin").is_some_and(|o| o != own) {
                return Ok(refuse("403 Forbidden"));
            }
            let key = bearer(header("authorization")).to_string();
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
                body = read_body(stream, data.split_off(end + 4), length, None)?;
            }
            return Ok(for_app(request[0], path, &body, &ask));
        }
    }
    Ok(match request[..] {
        ["GET", "/", _] if users.is_none() && crate::start::app() => {
            ok(HTML, include_str!("../ui/start.html"))
        }
        ["GET", "/state", _] => result(handle(Ask::State(None))),
        ["GET", path, _] if path.starts_with("/state?since=") => {
            match path["/state?since=".len()..].parse() {
                Ok(known) => result(handle(Ask::Since(known, None))),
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
        ["GET", "/sheet/features", _] => result(handle(Ask::Call(Call::Features(None)))),
        ["GET", path, _] if path.starts_with("/sheet/features/") => {
            let Some((list, cue)) = path["/sheet/features/".len()..].split_once('/') else {
                return Ok(refuse("404 Not Found"));
            };
            match list.parse() {
                Ok(list) if !cue.is_empty() && !cue.contains('/') => result(handle(Ask::Call(
                    Call::Features(Some((list, cue.to_owned()))),
                ))),
                _ => refuse("404 Not Found"),
            }
        }
        ["GET", path, _] if path.starts_with("/sheet/designer/") => {
            match path["/sheet/designer/".len()..].parse() {
                Ok(page) => result(handle(Ask::Call(Call::DesignerSheet(page)))),
                Err(_) => refuse("404 Not Found"),
            }
        }
        ["GET", path, _] if path.starts_with("/sheet/fixtures/") => {
            match &path["/sheet/fixtures/".len()..] {
                "all/values" => result(handle(Ask::Call(Call::FixtureSheet(false, false)))),
                "all/sources" => result(handle(Ask::Call(Call::FixtureSheet(false, true)))),
                "selected/values" => result(handle(Ask::Call(Call::FixtureSheet(true, false)))),
                "selected/sources" => result(handle(Ask::Call(Call::FixtureSheet(true, true)))),
                other => {
                    let parts: Vec<_> = other.split('/').collect();
                    match parts.as_slice() {
                        [scope @ ("all" | "selected"), view @ ("values" | "sources"), page] => {
                            match page.parse() {
                                Ok(page) => result(handle(Ask::Call(Call::FixtureSheetPage(
                                    *scope == "selected",
                                    *view == "sources",
                                    page,
                                )))),
                                Err(_) => refuse("404 Not Found"),
                            }
                        }
                        _ => refuse("404 Not Found"),
                    }
                }
            }
        }
        ["GET", path, _] if path.starts_with("/sheet/groups/") => {
            let asked = &path["/sheet/groups/".len()..];
            if let Some((list, page)) = asked.split_once('/') {
                match (list.parse(), page.parse()) {
                    (Ok(list), Ok(page)) => {
                        result(handle(Ask::Call(Call::GroupSheetPage(list, page))))
                    }
                    _ => refuse("404 Not Found"),
                }
            } else {
                match asked.parse() {
                    Ok(list) => result(handle(Ask::Call(Call::GroupSheet(list)))),
                    Err(_) => refuse("404 Not Found"),
                }
            }
        }
        ["GET", path, _] if path.starts_with("/sheet/track/") => {
            let parts: Vec<_> = path["/sheet/track/".len()..].split('/').collect();
            match parts.as_slice() {
                [list, scope, selector, kind, page] => match (list.parse(), page.parse()) {
                    (Ok(list), Ok(page)) => result(handle(Ask::Call(Call::TrackMatrix(
                        list,
                        (*scope).into(),
                        (*selector).into(),
                        (*kind).into(),
                        page,
                    )))),
                    _ => refuse("404 Not Found"),
                },
                _ => refuse("404 Not Found"),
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
        ["GET", path, _] if path.starts_with("/timeline/") => {
            let id = &path["/timeline/".len()..];
            result(handle(Ask::Call(Call::Timeline(id.into()))))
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
                "/start",
                "/command",
                "/action",
                "/pages",
                "/part",
                "/variable",
                "/sync",
                "/mvr",
                "/colour",
                "/outside",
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
                "/command" | "/action" | "/part" | "/variable" | "/sync" | "/outside" => MAX_BODY,
                "/pages" if user.is_some() => NETWORK_PAGES,
                "/pages" => MAX_PAGES,
                "/colour" => colour_import::MAX_UPLOAD,
                _ => MAX_FILE,
            };
            if length > most {
                return Ok(refuse("413 Content Too Large"));
            }
            let body = read_body(stream, data.split_off(end + 4), length, deadline)?;
            if path == "/start" {
                if users.is_some() || !crate::start::app() {
                    return Ok(refuse("403 Forbidden"));
                }
                let Ok(request) = serde_json::from_slice(&body) else {
                    return Ok(refuse("400 Bad Request"));
                };
                return Ok(result(crate::start::page(request, |line| {
                    handle(Ask::Call(Call::Command {
                        lines: vec![line],
                        gesture: None,
                    }))
                })));
            }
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
                "/colour" => serde_json::from_slice(&body).ok().map(Call::Import),
                // What is wrong with it is not said, as it can quote the link.
                "/outside" => serde_json::from_slice(&body).ok().map(Call::Outside),
                _ => parse_file(path, body),
            };
            match call {
                Some(Call::Command { lines, .. })
                    if user.is_some() && lines.len() > NETWORK_LINES =>
                {
                    let most = format!("at most {NETWORK_LINES} commands at a time");
                    result(Err(most))
                }
                Some(call) => result(handle(Ask::Call(call))),
                None => refuse("400 Bad Request"),
            }
        }
        [_, _, _] => refuse("404 Not Found"),
        _ => refuse("400 Bad Request"),
    })
}

/// The key in an `Authorization` header, or nothing.
fn bearer(header: Option<&str>) -> &str {
    let key = header.and_then(|h| h.split_once(' '));
    let key = key.filter(|(how, _)| how.eq_ignore_ascii_case("bearer"));
    key.map_or("", |(_, key)| key.trim())
}

fn in_time(deadline: Option<Instant>) -> io::Result<()> {
    match deadline.is_some_and(|end| Instant::now() > end) {
        true => Err(io::ErrorKind::TimedOut.into()),
        false => Ok(()),
    }
}

/// `body` is what has come already.
fn read_body(
    stream: &mut TcpStream,
    mut body: Vec<u8>,
    length: usize,
    deadline: Option<Instant>,
) -> io::Result<Vec<u8>> {
    body.truncate(length);
    // Grows as it arrives, whatever length was promised.
    let mut part = [0; 65536];
    while body.len() < length {
        in_time(deadline)?;
        let most = part.len().min(length - body.len());
        match stream.read(&mut part[..most])? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => body.extend_from_slice(&part[..n]),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_states_of_users_are_bounded() {
        let mut states = States::new(None, Box::new(Instant::now));
        let user = |name: &str| User {
            name: name.into(),
            right: Right::Look,
            from: String::new(),
            key: String::new(),
            turn: take_turn(&Arc::default()).unwrap(),
        };
        for n in 0..10 {
            for who in [None, Some("Kim"), Some("Bo")] {
                states.changed();
                let who = who.map(user);
                let state = || Ok(json!({ "n": n }));
                states.since(who.as_ref(), 0, state).unwrap();
            }
        }
        let kept = |states: &States, who: Option<&str>| {
            let seen = states.seen.get(&who.map(String::from));
            seen.map(|s| s.latest.len())
        };
        assert_eq!(kept(&states, None), Some(10));
        assert_eq!(kept(&states, Some("Kim")), Some(USER_STATES));
        // One who does not ask any more, as one who was removed.
        let long_ago = Instant::now().checked_sub(IDLE);
        for seen in states.seen.values_mut() {
            seen.asked = long_ago;
        }
        let bo = user("Bo");
        states.since(Some(&bo), 0, || Ok(json!({}))).unwrap();
        assert_eq!(kept(&states, Some("Kim")), None);
        assert!(kept(&states, None).is_some());
    }
}
