//! Other programs and AI that may use Lumora: which there are, their keys, and
//! what each may do.
//!
//! None can do anything before the user has let it in by name. Each has a key of
//! its own, which it sends with everything it asks. `API.md` says how they ask,
//! [`crate::mcp`] is the way for AI, and [`crate::web`] is where they come in.

use crate::words::Taken;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::actions::{
    changes_calendar, changes_timeline, is_blank, is_emitter_import, is_gel_import, is_gel_save,
    is_give, is_source, snapshot_change, Kind, ACTIONS,
};
use crate::autosave::write_private;
use crate::editor::Place;
use crate::plugins::is_name;
use crate::runner::Runner;

/// The answer to one that is not let in.
pub const NOBODY: &str = "Lumora does not know this key, or other programs are turned off";
/// At a time.
pub const MAX_LINES: usize = 500;
/// In bytes. A new key is written with two letters for each.
pub(crate) const KEY_BYTES: usize = 32;

/// What a program may do. Each may also do what those before it may.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Right {
    /// See everything, and change nothing.
    Look,
    /// Run the cues and macros that are there.
    Play,
    /// Program the show.
    Change,
}

impl Right {
    pub fn from_word(word: &str) -> Option<Right> {
        serde_json::from_value(json!(word)).ok()
    }

    pub fn word(self) -> &'static str {
        match self {
            Right::Look => "look",
            Right::Play => "play",
            Right::Change => "change",
        }
    }
}

/// What the user wants with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    List,
    /// All of them, on or off.
    All(bool),
    Let(String, Right),
    /// A new key in place of the old one.
    Key(String),
    Remove(String),
}

/// `all on`, `all off`, or a name and what to do with it.
pub fn order(words: &str) -> Option<Result<Order, String>> {
    let words: Vec<&str> = words.split_whitespace().collect();
    let [name, what] = words[..] else {
        return None;
    };
    let name = name.to_lowercase();
    if name == "all" {
        return match what {
            "on" | "off" => Some(Ok(Order::All(what == "on"))),
            _ => None,
        };
    }
    if !is_name(&name) {
        return Some(Err(
            "the name has at most 32 letters a to z, digits, - and _".into(),
        ));
    }
    Some(Ok(match what {
        "key" => Order::Key(name),
        "remove" => Order::Remove(name),
        what => Order::Let(name, Right::from_word(what)?),
    }))
}

/// What a program asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Want {
    /// Who am I, and what may I do.
    Hello,
    Actions,
    /// What is at this place, such as `/lists/0/cues`.
    Look(String),
    /// Commands in order until one fails. They are one undo step, together with
    /// those before them for the same task.
    Run {
        lines: Vec<String>,
        task: Option<String>,
    },
}

/// The right that a command needs. An error if no program may do it.
pub fn needs(line: &str) -> Result<Right, String> {
    needs_beside(line, &Taken::default())
}

/// [`needs`] on a desk with these attributes.
pub fn needs_beside(line: &str, taken: &Taken) -> Result<Right, String> {
    if let Some(lines) = crate::words::translate_beside(line, taken)? {
        // Canonical actions never contain operator-only words, except for an
        // already valid legacy command with Please removed.
        let mut right = Right::Look;
        for command in lines {
            right = right.max(needs_plain(&command, taken)?);
        }
        return Ok(right);
    }
    needs_plain(line, taken)
}

fn needs_plain(line: &str, taken: &Taken) -> Result<Right, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some(word) = words.first() else {
        // As Enter in the terminal.
        return Ok(Right::Play);
    };
    // Delegation is a narrow capability checked against the authenticated
    // recipient in Runner; it does not grant general programming rights.
    if *word == "delegate" {
        return Ok(if words.get(1) == Some(&"request") {
            Right::Change
        } else {
            Right::Look
        });
    }
    // These keep a command for later.
    let inner = match *word {
        "add" | "key" => 2,
        "insert" => 3,
        // Not `song add NAME`, where the rest is the name.
        "song" if words.get(1) != Some(&"add") && words.get(2) == Some(&"do") => 3,
        "map" if words.get(2) == Some(&"do") => 3,
        "map" if words.get(2..4) == Some(&["let", "go"][..]) => 4,
        _ => words.len(),
    };
    if inner < words.len() {
        needs_beside(&words[inner..].join(" "), taken)?;
    }
    if *word == "network" {
        return Err("only the person at the computer can turn a network off or on".into());
    }
    // Inputs can work all that is mapped.
    if *word == "midi" && words.len() > 1 {
        return Err("only the user can choose MIDI inputs".into());
    }
    // It opens a microphone.
    if *word == "sound" && words.len() > 1 {
        return Err("only the user can choose the sound input".into());
    }
    if is_source(line) {
        return Err("only the person at the computer can choose a timecode source".into());
    }
    // These run what is there. What the song does needs its own right, which is
    // checked when it is known which song it is.
    if matches!(words[..], ["song", "next" | "back"] | ["song", "go", _]) {
        return Ok(Right::Play);
    }
    // To use a snapshot only runs what is there. Saving and removing does not.
    if *word == "snapshot" && words.len() > 1 && snapshot_change(&words[1..].join(" ")).is_none() {
        return Ok(Right::Play);
    }
    if is_gel_save(&words.join(" ")) {
        return Err("only the person at the computer can save a gel".into());
    }
    let line = words.join(" ");
    if is_gel_import(&line) || is_emitter_import(&line) {
        return Err("only the person at the computer can import".into());
    }
    // Without an import it only tells something.
    if *word == "emitter" {
        return Ok(Right::Look);
    }
    let all = || {
        ACTIONS
            .iter()
            .filter(|a| a.word() == *word && !is_blank(a.word()))
    };
    let only = |kinds: &[Kind]| all().next().is_some() && all().all(|a| kinds.contains(&a.kind));
    // It changes nothing, unlike `gel` of a book with the name check.
    if matches!(words[..], ["gel", "check", _, _, ..]) {
        return Ok(Right::Look);
    }
    let asks = all().any(|a| a.kind == Kind::Tell && a.form == line);
    if asks || only(&[Kind::Tell]) {
        return Ok(Right::Look);
    }
    if *word == "output" || all().any(|a| a.kind == Kind::File && a.word() != "gel") {
        return Err(format!(
            "only the user can do {word}: files, plugins, other programs and where the light is sent"
        ));
    }
    Ok(match only(&[Kind::Play, Kind::Tell]) {
        true => Right::Play,
        // Also what units can do, which is not in the list by name.
        false => Right::Change,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct App {
    key: String,
    may: Right,
    /// It has a selection of its own, until Lumora is closed.
    #[serde(skip)]
    place: Option<Place>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Known {
    on: bool,
    apps: BTreeMap<String, App>,
}

pub struct Apps {
    file: PathBuf,
    known: Known,
    /// For calls that do not say what they are for.
    calls: u64,
}

/// From the secure random source of the system.
pub(crate) fn new_key() -> Result<String, String> {
    let mut bytes = [0; KEY_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| format!("the system gives no random key: {e}"))?;
    Ok(bytes.iter().fold(String::new(), |mut key, b| {
        // Writing to a string does not fail.
        let _ = write!(key, "{b:02x}");
        key
    }))
}

/// All of it takes the same time, wherever the first difference is.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

impl Apps {
    /// Those that were let in before. If that cannot be read, none are, and the
    /// text says why.
    pub fn open(home: &Path) -> (Apps, Option<String>) {
        let file = home.join("apps.json");
        let none = Known {
            on: true,
            apps: BTreeMap::new(),
        };
        let (known, problem) = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (none, None),
            Err(e) => (none, Some(e.to_string())),
            Ok(text) => match serde_json::from_str(&text) {
                Ok(known) => (known, None),
                Err(e) => (none, Some(e.to_string())),
            },
        };
        let problem = problem.map(|e| format!("{}: {e}", file.display()));
        let calls = 0;
        (Apps { file, known, calls }, problem)
    }

    fn keep(&self) -> Result<(), String> {
        let text = json!(self.known).to_string();
        let failed = |e| format!("not kept: {}: {e}", self.file.display());
        write_private(&self.file, &text).map_err(failed)
    }

    /// Do what the user wants. Returns the reply, and a key if there is a new one.
    pub fn order(&mut self, order: Order) -> Result<(String, Option<String>), String> {
        let missing = |name: &str| format!("there is no app {name}. apps lists them");
        let apps = &mut self.known.apps;
        let done = match order {
            Order::List => return Ok((self.list(), None)),
            Order::All(on) => {
                self.known.on = on;
                let text = match on {
                    true => "other programs can come in, if you have let them",
                    false => "no other program can do anything now",
                };
                (text.to_string(), None)
            }
            Order::Let(name, may) => match apps.get_mut(&name) {
                Some(app) => {
                    app.may = may;
                    (format!("{name} may {} now", may.word()), None)
                }
                None => {
                    let key = new_key()?;
                    let app = App {
                        key: key.clone(),
                        may,
                        place: None,
                    };
                    let text = format!("{name} may {}. Its key is {key}", may.word());
                    apps.insert(name, app);
                    (text, Some(key))
                }
            },
            Order::Key(name) => {
                let app = apps.get_mut(&name).ok_or_else(|| missing(&name))?;
                app.key = new_key()?;
                let text = format!(
                    "the new key of {name} is {}. The old one is no use now",
                    app.key
                );
                (text, Some(app.key.clone()))
            }
            Order::Remove(name) => {
                apps.remove(&name).ok_or_else(|| missing(&name))?;
                (format!("{name} can do nothing now"), None)
            }
        };
        self.keep()?;
        Ok(done)
    }

    fn list(&self) -> String {
        let line = |(name, app): (&String, &App)| format!("{name}: may {}", app.may.word());
        let mut lines: Vec<String> = self.known.apps.iter().map(line).collect();
        if lines.is_empty() {
            return "no other programs. app NAME look lets one in".into();
        }
        if !self.known.on {
            lines.push("all of them are off. app all on turns them on".into());
        }
        lines.join("\n")
    }

    /// For the page. It never has the keys.
    pub fn view(&self) -> Value {
        let row = |(name, app): (&String, &App)| json!({ "name": name, "may": app.may });
        let all: Vec<Value> = self.known.apps.iter().map(row).collect();
        json!({ "on": self.known.on, "all": all })
    }

    /// Answer a program. `file` is the show that is open.
    pub fn answer(
        &mut self,
        key: &str,
        want: Want,
        runner: &mut Runner,
        file: Option<&Path>,
    ) -> Result<Value, String> {
        let Known { on, apps } = &mut self.known;
        let mut found = apps.iter_mut().filter(|(_, app)| same(&app.key, key));
        let (name, app) = found.next().filter(|_| *on).ok_or(NOBODY)?;
        runner.program_seen(name);
        match want {
            Want::Hello => Ok(json!({ "name": name, "may": app.may })),
            Want::Actions => Ok(actions_for(app.may)),
            Want::Look(path) => look(runner, name, &path, file),
            Want::Run { lines, task } => {
                if lines.len() > MAX_LINES {
                    return Err(format!("at most {MAX_LINES} commands at a time"));
                }
                self.calls += 1;
                let mut hasher = std::hash::DefaultHasher::new();
                match &task {
                    Some(task) => (name, task).hash(&mut hasher),
                    None => (name, self.calls).hash(&mut hasher),
                }
                // Other than those of a page and of macros.
                let gesture = (1 << 62) | (hasher.finish() >> 2);
                let may = app.may;
                let taken = runner.taken();
                let allowed = |line: &str| {
                    if is_give(line) {
                        return Err("other programs cannot give a programmer".to_string());
                    }
                    if changes_calendar(line) {
                        return Err("other programs cannot change the calendar".to_string());
                    }
                    if changes_timeline(line) {
                        return Err("other programs cannot change timelines".to_string());
                    }
                    match needs_beside(line, &taken)? {
                    right if right <= may => Ok(()),
                    right => Err(format!(
                        "this needs the right to {}, and {name} may only {}. The user can change that under Settings",
                        right.word(),
                        may.word()
                    )),
                }
                };
                Ok(runner.work_for(name, &mut app.place, gesture, &lines, allowed))
            }
        }
    }
}

/// The actions that a program with this right can use.
fn actions_for(may: Right) -> Value {
    let row = |a: &crate::actions::Action| {
        // Only the person at the computer takes over, or takes back.
        if is_give(a.form)
            || is_source(a.form)
            || changes_calendar(a.form)
            || changes_timeline(a.form)
            || ["backup", "main", "network"].contains(&a.word())
        {
            return None;
        }
        let right = match is_blank(a.word()) {
            true => Right::Change,
            // Some words both tell and change.
            false if a.kind == Kind::Tell => Right::Look,
            // Forms contain placeholders, not actual operator commands.
            false => needs_plain(a.form, &Taken::default()).ok()?,
        };
        let about = crate::actions::more(a.word());
        (right <= may).then(
            || json!({ "kind": a.kind.name(), "form": a.form, "name": a.name, "about": about }),
        )
    };
    let mut rows: Vec<_> = ACTIONS.iter().filter_map(row).collect();
    if may >= Right::Change {
        for (form, name) in [
            (
                "Fixture UNITS [At PERCENT]",
                "Select fixtures and set intensity",
            ),
            ("Group NUMBER", "Select a group"),
            ("Preset NUMBER", "Recall a preset"),
            ("Color|Position|Beam NUMBER", "Recall a family of a preset"),
            ("Store Group NUMBER", "Save a numbered group"),
            ("Store Preset NUMBER", "Save a numbered preset"),
            (
                "Store Cue CUE [Fade SECONDS] [Delay SECONDS] [only|track]",
                "Store a cue",
            ),
            ("Cue CUE Fade|Delay SECONDS", "Change an existing cue time"),
        ] {
            rows.push(
                json!({ "kind": "Programming words", "form": form, "name": name, "about": "" }),
            );
        }
    }
    Value::Array(rows)
}

/// What is on the page, and in `show` all that the show file has.
fn look(runner: &mut Runner, name: &str, path: &str, file: Option<&Path>) -> Result<Value, String> {
    let mut all = runner.view_for_program(name, 0)?;
    let parts: &mut Map<String, Value> = all.as_object_mut().ok_or("nothing to show")?;
    // The first are for the page alone, and the last is in the show.
    for part in ["buttons", "wrong", "users", "limits", "locks", "pages"] {
        parts.remove(part);
    }
    parts.insert("file".into(), json!(file.map(|f| f.display().to_string())));
    let show = serde_json::from_str(&runner.show()).map_err(|e| e.to_string())?;
    parts.insert("show".into(), show);
    let path = path.trim_end_matches('/');
    let found = all.pointer_mut(path).map(Value::take);
    found.ok_or_else(|| {
        format!("there is nothing at {path}. Begin with / and go on with names, and numbers from 0 in lists, for example /lists/0/cues")
    })
}
