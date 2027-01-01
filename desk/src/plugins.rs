//! Installed plugins: which there are, which are on, and their programs.
//!
//! A plugin is a folder with a `plugin.json` that says what it is, how to start
//! it and what it wants to do:
//!
//! ```json
//! { "about": "What it does.", "run": ["python3", "name.py"], "may": ["values"] }
//! ```
//!
//! The name of the folder is its name. Nothing runs before the user has turned
//! it on by name, and that is for this folder and these rights only. From then
//! on it starts with Lumora. Its program finds the engine's address in the
//! environment variable [`ADDRESS`], and must end when the connection does.
//!
//! It can have parts for the canvas:
//!
//! ```json
//! "parts": { "speed": { "name": "Speed", "about": "How fast it goes.",
//!                       "page": "speed.html", "size": [300, 200] } }
//! ```
//!
//! With `"bare": true` it has no name and no ground of its own, as a button. What
//! each copy of it on the canvas has for itself is chosen there while it is edited:
//!
//! ```json
//! "choose": [{ "id": "cue", "type": "cue", "name": "Cue", "empty": "Choose a cue" }]
//! ```
//!
//! The types are `cue`, `list`, `text`, `colour` and `switch`. `empty` stands there before
//! something is chosen, for a cue or a list.
//!
//! And it can have ways to mix the dimmers of cue lists, as formulas that the engine
//! does the sums of, see [`lumora_engine::formula`]:
//!
//! ```json
//! "mixes": { "screen": { "name": "Screen", "formula": "1 - (1 - under) * (1 - own)" } }
//! ```
//!
//! `page` is a file in the folder of the plugin: what goes in the body of an HTML
//! page, with its scripts and styles in it. `desk/ui/part.js` says what such a
//! page can do. It never has more rights than the plugin.
//!
//! Without `run`, some other program starts it, such as the app of a device. It
//! finds the address in `plugins/NAME.json` in the home of Lumora, a new one
//! each time an engine starts.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lumora_engine::client;
use lumora_engine::formula::Formula;
use lumora_engine::wire::{encode, Address, Do, Plugin, Rights, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::autosave::{set_aside, write_file};
use crate::runner::Runner;

pub const ADDRESS: &str = "LUMORA_ENGINE";
pub const MANIFEST: &str = "plugin.json";

/// Time to end after the connection has.
const GRACE: Duration = Duration::from_secs(2);
/// Time until one that failed is started again.
const AGAIN: Duration = Duration::from_secs(2);
/// It is given up when it fails this many times in a row, each before `STEADY`.
const TRIES: u32 = 3;
const STEADY: Duration = Duration::from_secs(60);

/// The largest page of a part.
const MAX_PAGE: u64 = 1024 * 1024;
/// Things to choose for one part.
const MAX_CHOICES: usize = 8;
/// Ways to mix from one plugin.
const MAX_MIXES: usize = 16;
const SIZES: std::ops::RangeInclusive<u32> = 40..=2000;

/// What the user wants with plugins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    List,
    /// Turn an installed one on.
    On(String),
    /// Turn it off, or put out one that was let in.
    Off(String),
    /// Take one that the user has installed away.
    Remove(String),
    /// Let in one that somebody else starts.
    Let(String, Rights),
}

/// `play`, `values` and `master`. `look` is for all.
pub fn rights<'a>(words: impl IntoIterator<Item = &'a str>) -> Option<Rights> {
    let mut may = Rights::default();
    for word in words {
        match word {
            "look" => {}
            "play" => may.play = true,
            "values" => may.values = true,
            "master" => may.master = true,
            _ => return None,
        }
    }
    Some(may)
}

fn words(may: Rights) -> Vec<String> {
    let all = may.to_string();
    all.split(' ').skip(1).map(str::to_string).collect()
}

/// It is also the name of a file.
pub fn is_name(name: &str) -> bool {
    let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    (1..=32).contains(&name.len()) && name.chars().all(fits)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Cue,
    List,
    Text,
    Colour,
    /// Yes, or nothing.
    Switch,
}

/// Something to choose for each copy of a part.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    id: String,
    #[serde(rename = "type")]
    kind: Kind,
    name: String,
    #[serde(default)]
    empty: Option<String>,
}

/// One that can be put on the canvas.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    name: String,
    #[serde(default)]
    about: String,
    /// A file in the folder of the plugin.
    page: String,
    size: [u32; 2],
    #[serde(default)]
    bare: bool,
    #[serde(default)]
    choose: Vec<Choice>,
}

impl Part {
    fn check(&self, id: &str) -> Result<(), String> {
        let words = |s: &str, most| !s.trim().is_empty() && s.chars().count() <= most;
        let file = Path::new(&self.page);
        if !is_name(id) {
            return Err(format!("the part {id} needs an id of a-z, 0-9, - and _"));
        }
        if !words(&self.name, 40) || self.about.chars().count() > 200 {
            return Err(format!("the part {id} needs a name of at most 40 letters"));
        }
        let mut ids = HashSet::new();
        let fits = |c: &Choice| {
            let empty = c.empty.as_ref().is_none_or(|e| words(e, 40));
            is_name(&c.id) && words(&c.name, 40) && empty
        };
        if self.choose.len() > MAX_CHOICES
            || !self.choose.iter().all(|c| fits(c) && ids.insert(&c.id))
        {
            return Err(format!(
                "choose of the part {id} has at most {MAX_CHOICES}, each with an id and a name of its own"
            ));
        }
        // Nothing outside of its folder.
        let plain = file.file_name() == Some(file.as_os_str());
        if !plain || self.page.contains('\\') || !self.page.ends_with(".html") {
            return Err(format!("page of the part {id} must be an .html file"));
        }
        if !self.size.iter().all(|s| SIZES.contains(s)) {
            return Err(format!("size of the part {id} goes from 40 to 2000"));
        }
        Ok(())
    }
}

/// A way to mix dimmers.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Way {
    name: String,
    formula: String,
}

impl Way {
    fn of(&self, plugin: &str, id: &str) -> Result<Formula, String> {
        let fits = !self.name.trim().is_empty() && self.name.chars().count() <= 40;
        if !is_name(id) || !fits {
            return Err(
                "it needs an id of a-z, 0-9, - and _, and a name of 1 to 40 letters".into(),
            );
        }
        Formula::new(&format!("{plugin}/{id}"), &self.name, &self.formula)
    }
}

#[derive(Clone)]
pub struct Manifest {
    about: String,
    /// Empty if another program starts it.
    run: Vec<String>,
    may: Rights,
    parts: BTreeMap<String, Part>,
    /// By their own ids. What people choose them by has the name of the plugin too.
    mixes: BTreeMap<String, Way>,
}

impl Manifest {
    /// Whether it is of use without a program.
    fn is_enough(&self) -> bool {
        !self.parts.is_empty() || !self.mixes.is_empty()
    }

    /// The files of its parts.
    pub fn pages(&self) -> impl Iterator<Item = &str> {
        self.parts.values().map(|p| p.page.as_str())
    }

    /// What the user should know before installing it.
    pub fn view(&self) -> Value {
        json!({
            "about": self.about,
            "run": self.run,
            "may": words(self.may),
            "parts": self.parts.values().map(|p| &p.name).collect::<Vec<_>>(),
            "mixes": self.mixes.values().map(|m| &m.name).collect::<Vec<_>>(),
        })
    }

    pub fn loads(text: &str) -> Result<Manifest, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let doc = doc.as_object().ok_or("it must be an object")?;
        if let Some(other) = doc
            .keys()
            .find(|k| !["about", "run", "may", "parts", "mixes"].contains(&k.as_str()))
        {
            return Err(format!("{other} is not known. A newer Lumora may know it"));
        }
        let list = |key: &str| {
            let list = doc.get(key).and_then(Value::as_array);
            let list =
                list.and_then(|l| l.iter().map(|w| w.as_str().map(str::to_string)).collect());
            list.ok_or_else(|| format!("{key} must be a list of words"))
        };
        let may: Vec<String> = list("may")?;
        let run = match doc.contains_key("run") {
            true => list("run")?,
            false => Vec::new(),
        };
        if doc.contains_key("run") && run.first().is_none_or(String::is_empty) {
            return Err("run must name a program".into());
        }
        let may = rights(may.iter().map(String::as_str));
        let parts: BTreeMap<String, Part> = match doc.get("parts") {
            None => BTreeMap::new(),
            Some(parts) => BTreeMap::deserialize(parts).map_err(|e| format!("parts: {e}"))?,
        };
        parts.iter().try_for_each(|(id, part)| part.check(id))?;
        let mixes: BTreeMap<String, Way> = match doc.get("mixes") {
            None => BTreeMap::new(),
            Some(mixes) => BTreeMap::deserialize(mixes).map_err(|e| format!("mixes: {e}"))?,
        };
        if mixes.len() > MAX_MIXES {
            return Err(format!("a plugin has at most {MAX_MIXES} mixes"));
        }
        for (id, way) in &mixes {
            way.of("", id).map_err(|e| format!("the mix {id}: {e}"))?;
        }
        Ok(Manifest {
            about: doc
                .get("about")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            run,
            may: may.ok_or("may takes play, values and master")?,
            parts,
            mixes,
        })
    }
}

struct Installed {
    folder: PathBuf,
    manifest: Result<Manifest, String>,
}

enum State {
    /// Start it then.
    Waiting(Instant),
    Running {
        /// Not if an earlier desk has started it.
        child: Option<Child>,
        since: Instant,
    },
    /// Another program starts it, and finds this address in a file.
    Outside(Option<Address>),
    Stopped(String),
}

struct On {
    folder: PathBuf,
    may: Rights,
    state: State,
    /// How many times in a row it has failed.
    failed: u32,
    connected: bool,
    /// Another each time it is turned on, so that pages load its parts again.
    turn: u64,
}

pub struct Host {
    /// Where plugins are installed. The first wins.
    folders: Vec<PathBuf>,
    /// For the list of those that are on, logs and addresses.
    home: PathBuf,
    installed: BTreeMap<String, Installed>,
    on: BTreeMap<String, On>,
    /// Those that were turned off, and when their time is up.
    ending: Vec<(Child, Instant)>,
    turns: u64,
}

impl Host {
    /// Plugins that are on start with the first [`Host::tick`]. Also returns
    /// what is wrong with the list of them, if anything.
    pub fn open(folders: Vec<PathBuf>, home: PathBuf, runner: &Runner) -> (Host, Option<String>) {
        let mut host = Host {
            folders,
            home,
            installed: BTreeMap::new(),
            on: BTreeMap::new(),
            ending: Vec::new(),
            turns: 0,
        };
        host.scan();
        let (remembered, problem) = match host.remembered() {
            Ok(all) => (all, None),
            Err(e) => (Map::new(), Some(e)),
        };
        let here = runner.plugins().unwrap_or_default();
        for (name, was) in remembered {
            let folder = was["folder"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_default();
            let may = was["may"].as_array().into_iter().flatten();
            let may = rights(may.filter_map(Value::as_str)).unwrap_or_default();
            // From an engine that went on without its desk.
            let connected = here.iter().any(|(p, here)| *here && p.name == name);
            let state = match host.fits(&name, &folder, may) {
                Err(why) => State::Stopped(why),
                // Its address still holds.
                Ok(()) if connected && host.is_outside(&name) => State::Outside(None),
                Ok(()) if connected => State::Running {
                    child: None,
                    since: Instant::now(),
                },
                Ok(()) => State::Waiting(Instant::now()),
            };
            let on = On {
                folder,
                may,
                state,
                failed: 0,
                connected,
                turn: 0,
            };
            host.on.insert(name, on);
        }
        (host, problem)
    }

    fn is_outside(&self, name: &str) -> bool {
        let manifest = self.installed.get(name).map(|p| &p.manifest);
        matches!(manifest, Some(Ok(m)) if m.run.is_empty())
    }

    /// Whether it still is what the user turned on.
    fn fits(&self, name: &str, folder: &Path, may: Rights) -> Result<(), String> {
        let again = "Turn it on again if that is right";
        match self.installed.get(name) {
            None => Err("it is not installed any more".into()),
            Some(p) if p.folder != folder => Err(format!(
                "it is in another folder now, {}. {again}",
                p.folder.display()
            )),
            Some(p) => match &p.manifest {
                Err(e) => Err(e.clone()),
                Ok(m) if m.may != may => {
                    Err(format!("it wants other rights now: {}. {again}", m.may))
                }
                Ok(_) => Ok(()),
            },
        }
    }

    /// Look for installed plugins again.
    fn scan(&mut self) {
        self.installed.clear();
        for folder in &self.folders {
            let Ok(all) = std::fs::read_dir(folder) else {
                continue;
            };
            for folder in all.flatten().map(|f| f.path()) {
                let name = folder.file_name().unwrap_or_default().to_string_lossy();
                let file = folder.join(MANIFEST);
                if !is_name(&name) || !file.is_file() || self.installed.contains_key(&*name) {
                    continue;
                }
                let text = std::fs::read_to_string(&file).map_err(|e| e.to_string());
                let manifest = text.and_then(|t| Manifest::loads(&t));
                let manifest = manifest.map_err(|e| format!("plugin.json cannot be used: {e}"));
                let name = name.into_owned();
                self.installed.insert(name, Installed { folder, manifest });
            }
        }
    }

    fn list_file(&self) -> PathBuf {
        self.home.join("plugins.json")
    }

    /// For addresses and logs.
    fn file(&self, name: &str, end: &str) -> PathBuf {
        self.home.join("plugins").join(format!("{name}.{end}"))
    }

    fn remembered(&self) -> Result<Map<String, Value>, String> {
        let file = self.list_file();
        let failed = |e: String| format!("{}: {e}", file.display());
        match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Map::new()),
            Err(e) => Err(failed(e.to_string())),
            Ok(text) => serde_json::from_str(&text).map_err(|e| failed(e.to_string())),
        }
    }

    /// Change what is remembered of one plugin, and keep the others as they are
    /// in the file now.
    fn remember(&self, name: &str, on: Option<Value>) -> Result<(), String> {
        let mut all = self.remembered()?;
        match on {
            Some(on) => all.insert(name.to_string(), on),
            None => all.remove(name),
        };
        let file = self.list_file();
        let text = Value::Object(all).to_string() + "\n";
        write_file(&file, &text).map_err(|e| format!("{}: {e}", file.display()))
    }

    pub fn order(&mut self, runner: &Runner, order: Order) -> Result<String, String> {
        match order {
            Order::List => {
                self.scan();
                self.list(runner)
            }
            Order::On(name) => {
                self.scan();
                self.turn_on(runner, name)
            }
            Order::Off(name) => self.turn_off(runner, &name),
            Order::Remove(name) => {
                self.scan();
                self.remove(runner, &name)
            }
            Order::Let(name, _) if self.on.contains_key(&name) => Err(format!(
                "{name} is an installed plugin that is on. Turn it off first"
            )),
            Order::Let(name, may) => {
                self.let_in(runner, &name, may)?;
                let file = self.file(&name, "json");
                Ok(format!("plugin {name} can connect with {}", file.display()))
            }
        }
    }

    /// Admit it, and put the address where it looks.
    fn let_in(&self, runner: &Runner, name: &str, may: Rights) -> Result<Address, String> {
        let address = runner.admit(name, may)?;
        client::write(&self.file(name, "json"), &address)?;
        Ok(address)
    }

    /// Take an address away, unless another Lumora has put its own there.
    fn forget(&self, name: &str, address: &Address) {
        let file = self.file(name, "json");
        let there = std::fs::read_to_string(&file).ok();
        if there.is_some() && there == encode(address).ok() {
            let _ = std::fs::remove_file(file);
        }
    }

    fn turn_on(&mut self, runner: &Runner, name: String) -> Result<String, String> {
        let Some(found) = self.installed.get(&name) else {
            let all: Vec<&str> = self.installed.keys().map(String::as_str).collect();
            return Err(format!(
                "no plugin {name} is installed. There is: {}",
                all.join(" ")
            ));
        };
        let manifest = found.manifest.clone()?;
        if let Some(on) = self.on.get(&name) {
            if !matches!(on.state, State::Stopped(_)) {
                return Ok(format!("plugin {name} is already on"));
            }
        }
        let folder = found.folder.clone();
        self.turns += 1;
        let on = On {
            state: self.start(runner, &name, &folder, &manifest)?,
            folder: folder.clone(),
            may: manifest.may,
            failed: 0,
            connected: false,
            turn: self.turns,
        };
        self.on.insert(name.clone(), on);
        let folder = folder
            .to_str()
            .ok_or("the name of its folder cannot be remembered")?;
        self.remember(
            &name,
            Some(json!({ "folder": folder, "may": words(manifest.may) })),
        )
        .map_err(|e| format!("plugin {name} is on, but only until you quit: {e}"))?;
        Ok(format!(
            "plugin {name} is on, and may {}. It starts with Lumora until you turn it off",
            manifest.may
        ))
    }

    fn turn_off(&mut self, runner: &Runner, name: &str) -> Result<String, String> {
        let out = runner.dismiss(name);
        // Its key is worth nothing now, so one that stays does no harm.
        let _ = std::fs::remove_file(self.file(name, "json"));
        let Some(on) = self.on.remove(name) else {
            return out.map(|_| format!("plugin {name} is out, and its values are gone"));
        };
        self.end(on.state);
        self.remember(name, None)
            .map_err(|e| format!("plugin {name} is off, but it comes back the next time: {e}"))?;
        Ok(format!("plugin {name} is off"))
    }

    /// Where the user's own plugins are.
    pub fn own(home: &Path) -> PathBuf {
        home.join("plugins")
    }

    fn is_own(&self, installed: &Installed) -> bool {
        installed.folder.parent() == Some(&Host::own(&self.home))
    }

    /// Whether a plugin with this name can be installed, and what is there now.
    pub fn offer(&mut self, name: &str) -> Result<Value, String> {
        self.scan();
        let there = self.installed.get(name);
        if there.is_some_and(|p| !self.is_own(p)) {
            return Err(format!(
                "a plugin {name} comes with Lumora. Give the folder of the other one a new name"
            ));
        }
        let before = there.map(|p| p.manifest.as_ref().map(Manifest::view).unwrap_or_default());
        Ok(json!({ "before": before, "on": self.on.contains_key(name) }))
    }

    /// Take the folder `new` as the plugin `name`, in place of one that is there,
    /// and turn it on.
    pub fn install(&mut self, runner: &Runner, name: &str, new: &Path) -> Result<String, String> {
        self.offer(name)?;
        self.stop(runner, name)?;
        let folder = Host::own(&self.home).join(name);
        let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
        // Also what is there without being a plugin.
        let old = match folder.symlink_metadata() {
            Ok(_) => Some(set_aside(&folder).map_err(failed)?),
            Err(_) => None,
        };
        if let Err(e) = std::fs::rename(new, &folder) {
            if let Some(old) = old {
                let _ = std::fs::rename(old, &folder);
            }
            return Err(failed(e));
        }
        self.scan();
        let kept = old.map_or(String::new(), |old| {
            format!(". The one before is in {}", old.display())
        });
        match self.turn_on(runner, name.to_string()) {
            Ok(reply) => Ok(format!("{reply}{kept}")),
            Err(e) => Err(format!("{name} is installed, but not on: {e}{kept}")),
        }
    }

    fn remove(&mut self, runner: &Runner, name: &str) -> Result<String, String> {
        let there = self.installed.get(name);
        let there = there.ok_or_else(|| format!("no plugin {name} is installed"))?;
        if !self.is_own(there) {
            return Err(format!(
                "{name} comes with Lumora and cannot be removed. Turn it off instead"
            ));
        }
        let folder = there.folder.clone();
        self.stop(runner, name)?;
        let old = set_aside(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        self.scan();
        Ok(format!(
            "plugin {name} is removed. Its files are kept in {}",
            old.display()
        ))
    }

    /// Turn it off if it is on, and wait until its program has ended: it may
    /// have files open.
    fn stop(&mut self, runner: &Runner, name: &str) -> Result<(), String> {
        if self.on.contains_key(name) {
            self.turn_off(runner, name)?;
        }
        while !self.ending.is_empty() {
            self.reap();
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn end(&mut self, state: State) {
        if let State::Running {
            child: Some(child), ..
        } = state
        {
            self.ending.push((child, Instant::now() + GRACE));
        }
    }

    /// Start its program, or let it in if another program starts it.
    fn start(
        &self,
        runner: &Runner,
        name: &str,
        folder: &Path,
        manifest: &Manifest,
    ) -> Result<State, String> {
        if manifest.run.is_empty() {
            let address = self.let_in(runner, name, manifest.may)?;
            return Ok(State::Outside(Some(address)));
        }
        let log = self.file(name, "log");
        let failed = |e: std::io::Error| format!("plugin {name} did not start: {e}");
        std::fs::create_dir_all(self.home.join("plugins")).map_err(failed)?;
        let log = File::create(log).map_err(failed)?;
        let own = folder.join(&manifest.run[0]);
        let python = manifest.run[0] == "python3";
        let mut program = if python {
            crate::folders::Folders::discover()?.python(&manifest.run[1..])
        } else {
            let mut command = if own.is_file() {
                Command::new(own)
            } else {
                Command::new(&manifest.run[0])
            };
            command.args(&manifest.run[1..]);
            command
        };
        let address = runner.admit(name, manifest.may)?;
        client::apart(&mut program);
        let program = program
            .current_dir(folder)
            .env(ADDRESS, encode(&address)?)
            .stdin(Stdio::null())
            .stderr(log.try_clone().map_err(failed)?)
            .stdout(log);
        let child = program.spawn().map_err(|e| {
            let _ = runner.dismiss(name);
            if python && e.kind() == std::io::ErrorKind::NotFound {
                return format!(
                    "plugin {name} needs Python 3. Install python3 or use the Lumora app."
                );
            }
            format!("plugin {name} did not start: {}: {e}", manifest.run[0])
        })?;
        Ok(State::Running {
            child: Some(child),
            since: Instant::now(),
        })
    }

    /// The last thing that it wrote.
    fn last_words(&self, name: &str) -> Option<String> {
        let mut file = File::open(self.file(name, "log")).ok()?;
        let length = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(2048)))
            .ok()?;
        let mut text = Vec::new();
        file.take(2048).read_to_end(&mut text).ok()?;
        let text = String::from_utf8_lossy(&text);
        let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
        Some(line.chars().filter(|c| !c.is_control()).take(200).collect())
    }

    /// See to the programs. Returns what the user should know.
    pub fn tick(&mut self, runner: &Runner) -> Vec<String> {
        let mut news = Vec::new();
        self.reap();
        if self.on.is_empty() {
            return news;
        }
        // Without an engine there is nothing to start them for.
        let Ok(here) = runner.plugins() else {
            return news;
        };
        let now = Instant::now();
        for (name, mut on) in std::mem::take(&mut self.on) {
            on.connected = here.iter().any(|(p, here)| *here && p.name == name);
            let next = match &mut on.state {
                State::Waiting(at) if now >= *at => {
                    let ready = self.fits(&name, &on.folder, on.may);
                    let manifest = self.installed.get(&name).map(|p| p.manifest.clone());
                    let manifest = manifest.unwrap_or_else(|| Err("it is not installed".into()));
                    let started = ready
                        .and(manifest)
                        .and_then(|m| self.start(runner, &name, &on.folder, &m));
                    Some(started.unwrap_or_else(State::Stopped))
                }
                State::Running { child: None, .. } if !on.connected => Some(State::Waiting(now)),
                State::Running {
                    child: Some(child),
                    since,
                } => match child.try_wait() {
                    Ok(None) => None,
                    Ok(Some(how)) if how.success() => {
                        Some(State::Stopped("its program has ended".into()))
                    }
                    ended => {
                        if since.elapsed() > STEADY {
                            on.failed = 0;
                        }
                        on.failed += 1;
                        let why = self.last_words(&name).unwrap_or_else(|| match ended {
                            Ok(Some(how)) => how.to_string(),
                            _ => "its program was lost".into(),
                        });
                        Some(match on.failed >= TRIES {
                            true => State::Stopped(format!("it fails: {why}")),
                            false => State::Waiting(now + AGAIN),
                        })
                    }
                },
                _ => None,
            };
            if let Some(next) = next {
                if let State::Stopped(why) = &next {
                    let _ = runner.dismiss(&name);
                    news.push(format!("plugin {name} has stopped: {why}"));
                }
                on.state = next;
            }
            self.on.insert(name, on);
        }
        news
    }

    /// Take note of programs that have ended, and end those that will not.
    fn reap(&mut self) {
        self.ending.retain_mut(|(child, until)| {
            if matches!(child.try_wait(), Ok(None)) && Instant::now() < *until {
                return true;
            }
            let _ = child.kill();
            let _ = child.wait();
            false
        });
    }

    /// After the engine has stopped: wait until all programs have ended.
    pub fn finish(mut self) {
        for (name, on) in std::mem::take(&mut self.on) {
            if let State::Outside(Some(address)) = &on.state {
                self.forget(&name, address);
            }
            self.end(on.state);
        }
        while !self.ending.is_empty() {
            self.reap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// What a plugin that is on may do, and how it is installed.
    fn working(&self, name: &str) -> Result<(Rights, &Path, &Manifest), String> {
        let on = self.on.get(name);
        let on = on.filter(|on| !matches!(on.state, State::Stopped(_)));
        let on = on.ok_or_else(|| format!("the plugin {name} is off"))?;
        let found = self.installed.get(name).ok_or("it is not installed")?;
        let manifest = found.manifest.as_ref().map_err(String::clone)?;
        Ok((on.may, &found.folder, manifest))
    }

    /// The page of a part. Nothing of a plugin is shown before the user has turned
    /// it on.
    pub fn page(&self, name: &str, part: &str) -> Result<String, String> {
        let (_, folder, manifest) = self.working(name)?;
        let part = manifest.parts.get(part);
        let page = &part.ok_or("the plugin has no such part")?.page;
        let failed = |e: std::io::Error| format!("{page}: {e}");
        let folder = folder.canonicalize().map_err(failed)?;
        let file = folder.join(page).canonicalize().map_err(failed)?;
        if file.parent() != Some(&folder) {
            return Err(format!("{page} is not in the folder of the plugin"));
        }
        let mut text = String::new();
        let file = File::open(file).map_err(failed)?;
        let length = file.take(MAX_PAGE + 1).read_to_string(&mut text);
        match length.map_err(failed)? as u64 > MAX_PAGE {
            true => Err(format!("{page} is larger than {MAX_PAGE} bytes")),
            false => Ok(text),
        }
    }

    /// Do what a part wants, within the rights that the user has given the plugin.
    pub fn wish(
        &self,
        runner: &mut Runner,
        name: &str,
        set: Settings,
        act: Option<Value>,
    ) -> Result<(), String> {
        let (may, _, manifest) = self.working(name)?;
        if manifest.parts.is_empty() {
            return Err(format!("the plugin {name} has no parts"));
        }
        let failed = |e: String| format!("{name}: {e}");
        if !set.is_empty() {
            runner.set_settings(name, set).map_err(failed)?;
        }
        if let Some(act) = act {
            let act: Do = serde_json::from_value(act).map_err(|e| failed(e.to_string()))?;
            runner.act_for(may, act).map_err(failed)?;
        }
        Ok(())
    }

    /// The ways to mix of plugins that are on, for [`Runner::set_mixes`].
    pub fn mixes(&self) -> Vec<Arc<Formula>> {
        let with = self
            .on
            .keys()
            .filter_map(|name| Some((name, self.working(name).ok()?.2)));
        let ways = with.flat_map(|(name, m)| m.mixes.iter().map(move |(id, w)| w.of(name, id)));
        ways.flatten().map(Arc::new).collect()
    }

    /// For the parts of plugins that are on.
    pub fn view_parts(&self, runner: &Runner) -> Value {
        let with =
            |name: &&String| matches!(self.working(name), Ok((.., m)) if !m.parts.is_empty());
        let names: Vec<&String> = self.on.keys().filter(with).collect();
        if names.is_empty() {
            return json!({});
        }
        let shows = runner.shows().unwrap_or_default();
        let row = |name: &String| {
            let settings = runner.settings(name).cloned().unwrap_or_default();
            let row = json!({ "settings": settings, "shows": shows.get(name) });
            (name.clone(), row)
        };
        Value::Object(names.into_iter().map(row).collect())
    }

    fn state<'a>(
        installed: Option<&Installed>,
        on: Option<&'a On>,
    ) -> (&'static str, Option<&'a str>) {
        let manifest = installed.and_then(|p| p.manifest.as_ref().ok());
        match on {
            None => ("off", None),
            Some(on) => match &on.state {
                State::Stopped(why) => ("stopped", Some(why)),
                State::Running { .. } | State::Outside(_) if on.connected => ("running", None),
                // It may well have no program.
                State::Outside(_) if manifest.is_some_and(|m| m.is_enough()) => ("ready", None),
                State::Outside(_) => ("waiting", None),
                _ => ("starting", None),
            },
        }
    }

    /// What there is to list: also those that are on but not installed any more.
    fn all(&self) -> BTreeMap<&str, (Option<&Installed>, Option<&On>)> {
        let names = self.installed.keys().chain(self.on.keys());
        let row = |name: &String| (self.installed.get(name), self.on.get(name));
        names.map(|name| (name.as_str(), row(name))).collect()
    }

    fn list(&self, runner: &Runner) -> Result<String, String> {
        let mut rows = Vec::new();
        for (name, (installed, on)) in self.all() {
            let (state, why) = Host::state(installed, on);
            let mut row = format!("{name}: {state}");
            match installed.map(|p| &p.manifest) {
                Some(Ok(m)) => row += &format!(", may {}. {}", m.may, m.about),
                Some(Err(e)) if on.is_none() => row += &format!(", {e}"),
                _ => {}
            }
            if let Some(why) = why {
                row += &format!(" ({why})");
            }
            rows.push(row);
        }
        for (Plugin { name, may }, here) in runner.plugins()? {
            if !self.on.contains_key(&name) {
                let here = if here { "connected" } else { "not connected" };
                rows.push(format!("{name}: may {may}, {here}"));
            }
        }
        rows.push("plugin NAME on and plugin NAME off turn an installed one on and off".into());
        Ok(rows.join("\n"))
    }

    /// For the control page.
    pub fn view(&self) -> Value {
        let row = |(name, (installed, on)): (&str, (Option<&Installed>, Option<&On>))| {
            let (state, why) = Host::state(installed, on);
            let manifest = installed.map(|p| &p.manifest);
            let broken = manifest.and_then(|m| m.as_ref().err());
            let manifest = manifest.and_then(|m| m.as_ref().ok());
            json!({
                "name": name,
                "on": on.is_some(),
                "turn": on.map(|on| on.turn),
                "own": installed.is_some_and(|p| self.is_own(p)),
                "state": state,
                "why": why.or(broken.map(String::as_str)),
                "about": manifest.map(|m| &m.about),
                "may": manifest.map(|m| words(m.may)),
                "parts": manifest.map(|m| m.parts.iter().map(|(id, p)| json!({
                    "id": id,
                    "name": p.name,
                    "about": p.about,
                    "size": p.size,
                    "bare": p.bare,
                    "choose": p.choose,
                })).collect::<Vec<_>>()),
                "mixes": manifest.map(|m| m.mixes.values().map(|w| &w.name).collect::<Vec<_>>()),
            })
        };
        self.all().into_iter().map(row).collect()
    }
}
