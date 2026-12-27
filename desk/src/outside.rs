//! An outside calendar: an `.ics` file beside the show, see [`crate::ics`], or
//! one from a link, see [`crate::outside_link`].
//!
//! The show keeps the name of the file or that there is a link, and by the name of an event the command
//! that it runs at the start of the event. The events are not kept. The text of
//! the file is never run: the name of an event is only compared with the names
//! that have a command. [`crate::runner::Runner::run_calendar`] runs them as
//! the entries of the calendar, see [`crate::calendar::Memory::due_with`].

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::calendar::Missed;
use crate::ics::{self, Calendar};
use crate::keys::{self, Line};
use crate::outside_link::{self, News};

/// The most names with a command in a show.
pub const MAX_NAMES: usize = 200;
/// The most characters of the name of an event, or of the file.
pub const MAX_NAME: usize = 200;
/// How often the file is read again.
const READ: Duration = Duration::from_secs(1);
/// The longest that the calendar waits for the first read of the file, so that
/// what was missed in the two is caught up in the same look.
const FIRST: SignedDuration = SignedDuration::from_secs(5);
/// The most names of the file that `outside` shows.
pub(crate) const SHOWN: usize = 30;
/// The most times that a page shows as coming next.
pub(crate) const NEXT: usize = 20;
/// How far ahead a page is told of events.
const AHEAD: SignedDuration = SignedDuration::from_hours(92 * 24);
/// The most files beside the show that a page offers.
const FILES: usize = 100;

/// What the show keeps of the outside calendar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outside {
    /// The name of a file in the folder of the show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Instead of a file, a link is read. The link itself is not in the show.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
    /// By the name of an event, as [`plain`] writes it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, Mapping>,
}

/// What the events with one name do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    /// The things in it are kept by id, as for a calendar entry.
    pub command: Line,
    #[serde(default, skip_serializing_if = "skips")]
    pub missed: Missed,
}

fn skips(missed: &Missed) -> bool {
    *missed == Missed::Skip
}

impl Outside {
    pub fn is_empty(&self) -> bool {
        !self.has_source() && self.names.is_empty()
    }

    /// Whether there is a file or a link.
    pub fn has_source(&self) -> bool {
        self.file.is_some() || self.link
    }

    /// Whether it can be kept.
    pub fn check(&self) -> Result<(), String> {
        if let Some(file) = &self.file {
            check_file(file)?;
        }
        if self.file.is_some() && self.link {
            return Err("the outside calendar has a file or a link, not both".into());
        }
        if self.names.len() > MAX_NAMES {
            return Err(format!("at most {MAX_NAMES} event names have a command"));
        }
        for (name, to) in &self.names {
            let long = name.chars().count() > MAX_NAME;
            if name.is_empty() || long || *name != plain(name) {
                return Err(format!("{name:?} is not the name of an event"));
            }
            if !keys::fits(&to.command) {
                return Err(format!("{name}: the command is empty or too long"));
            }
        }
        Ok(())
    }
}

/// The name of an event with single spaces, as names are compared.
pub fn plain(name: &str) -> String {
    let words = name.split(|c: char| c.is_whitespace() || c.is_control());
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

/// A plain name of an `.ics` file: no folder, and so no way out of that of the
/// show.
pub fn check_file(name: &str) -> Result<(), String> {
    let bad = |c: char| matches!(c, '/' | '\\' | ':') || c.is_control();
    let ends = name.to_ascii_lowercase().ends_with(".ics");
    match ends && !name.starts_with('.') && !name.contains(bad) && name.chars().count() <= MAX_NAME {
        true => Ok(()),
        false => Err(format!(
            "{name:?} is not the name of an .ics file beside the show: give only the name, such as events.ics"
        )),
    }
}

/// The `.ics` files beside the show that `outside file` can name.
pub(crate) fn files(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        // A command has single spaces, and no link.
        .filter(|name| check_file(name).is_ok() && *name == plain(name))
        .filter(|name| !outside_link::holds(&format!("outside file {name}")))
        .collect();
    files.sort();
    files.truncate(FILES);
    files
}

/// The name of an event as a page shows it. A calendar can hold its own link,
/// so what looks like one is not shown.
pub(crate) fn shown_name(name: &str) -> &str {
    match name.contains("://") {
        true => outside_link::HIDDEN,
        false => name,
    }
}

/// The name as it is written in `outside NAME ...`, if it can be.
pub(crate) fn word(name: &str) -> Option<String> {
    let quoted = format!("\"{name}\"");
    let line = format!("outside {quoted} off");
    let words: Vec<&str> = line.split_whitespace().skip(1).collect();
    let same = name_words(&words).is_some_and(|(n, rest)| n == name && rest == ["off"]);
    let link = name.contains("://") || outside_link::holds(&format!("outside {quoted} do x"));
    (same && !link && name.chars().count() <= MAX_NAME).then_some(quoted)
}

/// The events that come, as a page is told them.
pub(crate) struct Coming {
    zone: TimeZone,
    /// When it was looked for.
    made: Timestamp,
    /// The first times, each with the name of the event.
    pub times: Vec<(Timestamp, String)>,
    /// By the name, its first time.
    pub names: BTreeMap<String, Timestamp>,
}

impl Coming {
    fn of(calendar: &Calendar, now: Timestamp, zone: &TimeZone) -> Coming {
        let to = now.checked_add(AHEAD).unwrap_or(Timestamp::MAX);
        let mut coming = Coming {
            zone: zone.clone(),
            made: now,
            times: Vec::new(),
            names: BTreeMap::new(),
        };
        for event in calendar.between(now, to, zone).occurrences {
            let name = plain(event.name);
            if name.is_empty() {
                continue;
            }
            if coming.times.len() < NEXT {
                coming.times.push((event.at, name.clone()));
            }
            if coming.names.len() < MAX_NAMES {
                coming.names.entry(name).or_insert(event.at);
            }
        }
        coming
    }

    /// Whether it can still be told at `now`: looking again walks all events,
    /// so it is not done each time.
    fn holds(&self, now: Timestamp, zone: &TimeZone) -> bool {
        let age = now.duration_since(self.made);
        let passed = self.times.first().is_some_and(|(at, _)| *at < now);
        self.zone == *zone
            && !age.is_negative()
            && age < SignedDuration::from_hours(1)
            && !(passed && age >= SignedDuration::from_secs(10))
    }
}

/// What a page is told of the reading.
#[derive(Default)]
pub(crate) struct Page {
    /// When the copy was read.
    pub read: Option<Timestamp>,
    /// How old the copy is.
    pub age: Option<String>,
    /// Why it cannot be read now.
    pub problem: Option<String>,
}

/// The bytes of the file. A link is not followed, and nothing but a plain file
/// is opened.
fn bytes(folder: &Path, name: &str) -> Result<Vec<u8>, String> {
    check_file(name)?;
    let path = folder.join(name);
    let failed = |e: std::io::Error| format!("{name}: {e}");
    let before = std::fs::symlink_metadata(&path).map_err(failed)?;
    if !before.is_file() {
        return Err(format!("{name} is a link or not a file"));
    }
    let file = std::fs::File::open(&path).map_err(failed)?;
    // It can have been changed to a link since.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let now = file.metadata().map_err(failed)?;
        if (now.dev(), now.ino()) != (before.dev(), before.ino()) {
            return Err(format!("{name} was changed while it was opened"));
        }
    }
    let mut bytes = Vec::new();
    let mut limited = file.take(ics::MAX_BYTES as u64 + 1);
    limited.read_to_end(&mut bytes).map_err(failed)?;
    Ok(bytes)
}

/// Where the outside calendar comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    File(PathBuf, String),
    /// The folder where links are kept, and the id of the show.
    Link(Option<PathBuf>, String),
}

impl Source {
    /// Whether it is where the calendar of `kept` comes from.
    fn of(&self, kept: &Outside) -> bool {
        match self {
            Source::File(_, file) => kept.file.as_ref() == Some(file),
            Source::Link(..) => kept.link,
        }
    }
}

/// Reads the file or link in a thread of its own, so that a slow disk or server
/// does not hold up the desk, and keeps the last copy that could be read.
#[derive(Default)]
pub(crate) struct Watch {
    of: Option<Source>,
    /// What was read, and the way to stop the thread, which is to drop this.
    thread: Option<(Receiver<News>, Sender<()>)>,
    good: Option<Arc<Calendar>>,
    /// When a link gave the copy.
    from: Option<SystemTime>,
    /// Whether the copy is one that was kept, and nothing is read yet.
    old: bool,
    /// Why it cannot be read now.
    wrong: Option<String>,
    missing: bool,
    /// Since when the calendar has waited for the first read.
    waits: Option<Timestamp>,
    /// No event of the copy starts after the first time and before the second,
    /// on the clock of this zone, so that it is not looked through again.
    quiet: Option<(TimeZone, Timestamp, Option<Timestamp>)>,
    coming: Option<Coming>,
    /// The look for what comes that goes on, in a thread of its own, and the
    /// copy that it is of.
    looking: Option<(Arc<Calendar>, Receiver<Coming>)>,
    /// A page has been told of it since the last look.
    asked: Cell<bool>,
}

/// How long ago.
fn age(since: SystemTime) -> String {
    let seconds = since.elapsed().unwrap_or_default().as_secs();
    match seconds {
        0..60 => "less than a minute".into(),
        60..3600 => format!("{} min", seconds / 60),
        3600..172_800 => format!("{} h", seconds / 3600),
        _ => format!("{} days", seconds / 86_400),
    }
}

/// What is said, loudly, without the link.
const MISSING: &str = "the link is MISSING on this computer. Set it again there, in the Calendar part or as outside link URL in its terminal";

impl Watch {
    /// Follow this, and give what there is to say about it.
    pub fn follow(
        &mut self,
        of: Option<Source>,
        fetch: &outside_link::Fetch,
        limits: outside_link::Limits,
    ) -> Vec<String> {
        if of != self.of {
            let thread = of.clone().map(|of| match of {
                Source::File(folder, file) => start(folder, file),
                Source::Link(home, show) => {
                    outside_link::start(home.as_deref(), show, fetch.clone(), limits)
                }
            });
            *self = Watch {
                thread,
                of,
                ..Watch::default()
            };
        }
        let mut said = Vec::new();
        let Some((rx, _)) = &self.thread else {
            return said;
        };
        let news: Vec<News> = rx.try_iter().collect();
        for news in news {
            match news {
                News::Copy(calendar, at) => {
                    said.push(format!(
                        "outside calendar: a copy from {} ago is used until the link is read",
                        age(at)
                    ));
                    self.took(calendar, Some(at));
                    self.old = true;
                }
                News::Read(calendar, at, changed) => {
                    let new = self.old || self.wrong.is_some() || self.missing;
                    if new || changed {
                        said.push(read_text(&calendar));
                        self.took(calendar, Some(at));
                    }
                    self.from = Some(at);
                    (self.old, self.missing, self.wrong) = (false, false, None);
                }
                News::Wrong(e) => {
                    if self.wrong.as_ref() != Some(&e) {
                        said.push(format!("error: outside calendar: {e}{}", self.kept()));
                        self.wrong = Some(e);
                    }
                }
                News::Missing => {
                    if !self.missing {
                        said.push(format!("error: outside calendar: {MISSING}{}", self.kept()));
                        self.wrong = Some(MISSING.into());
                        self.missing = true;
                    }
                }
            }
        }
        said
    }

    /// Whether the link is not on this computer.
    pub fn missing(&self) -> bool {
        self.missing
    }

    fn took(&mut self, calendar: Arc<Calendar>, from: Option<SystemTime>) {
        self.good = Some(calendar);
        self.from = from;
        self.quiet = None;
        self.coming = None;
    }

    /// Keep what comes after `now` for a page. To find it walks all events,
    /// which can take seconds, so it is done in a thread of its own, one at a
    /// time, and only when a page has asked. This does not wait for it.
    pub fn come_up(&mut self, kept: &Outside, now: Timestamp, zone: &TimeZone) {
        if let Some((of, found)) = &self.looking {
            match found.try_recv() {
                Ok(found) => {
                    // Not if another copy was read meanwhile.
                    if self.good.as_ref().is_some_and(|good| Arc::ptr_eq(good, of)) {
                        self.coming = Some(found);
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.looking = None;
        }
        let held = self.coming.as_ref().is_some_and(|c| c.holds(now, zone));
        if held || self.copy(kept).is_none() || !self.asked.replace(false) {
            return;
        }
        if let Some(calendar) = self.good.clone() {
            let (tx, rx) = mpsc::channel();
            let (of, zone) = (calendar.clone(), zone.clone());
            std::thread::spawn(move || tx.send(Coming::of(&of, now, &zone)));
            self.looking = Some((calendar, rx));
        }
    }

    /// What [`Watch::come_up`] found in where `kept` says, for a page.
    pub fn coming(&self, kept: &Outside) -> Option<&Coming> {
        self.copy(kept)?;
        self.asked.set(true);
        self.coming.as_ref()
    }

    /// The reading of where `kept` says.
    pub fn page(&self, kept: &Outside) -> Page {
        if !self.of.as_ref().is_some_and(|of| of.of(kept)) {
            return Page::default();
        }
        let from = self.good.as_ref().and(self.from);
        Page {
            read: from.and_then(|from| Timestamp::try_from(from).ok()),
            age: from.map(age),
            problem: self.wrong.as_ref().map(|e| format!("{e}{}", self.kept())),
        }
    }

    /// The age of the copy, which only counts for one from a link.
    fn age(&self) -> Option<String> {
        let link = matches!(self.of, Some(Source::Link(..)));
        self.from.filter(|_| link).map(age)
    }

    /// What is said of the copy that is used when it cannot be read.
    fn kept(&self) -> String {
        match (&self.good, self.age()) {
            (Some(_), Some(age)) => format!(". The last good copy, {age} old, is used"),
            (Some(_), None) => ". The last good copy is used".into(),
            (None, _) if matches!(self.of, Some(Source::Link(..))) => {
                ". There is no copy, so its events do not run".into()
            }
            (None, _) => String::new(),
        }
    }

    /// The last good copy of where `kept` says.
    pub fn copy(&self, kept: &Outside) -> Option<&Calendar> {
        self.of.as_ref().filter(|of| of.of(kept))?;
        self.good.as_deref()
    }

    /// Whether the calendar is to wait at `now` for what `kept` names, which
    /// has not yet been read or found wrong.
    pub fn wait(&mut self, kept: &Outside, now: Timestamp) -> bool {
        let same = self.of.as_ref().is_some_and(|of| of.of(kept));
        if same && (self.good.is_some() && !self.old || self.wrong.is_some()) {
            return false;
        }
        let since = *self.waits.get_or_insert(now);
        now.duration_since(since).abs() < FIRST
    }

    /// Whether no event starts after `upto` and not after `now`, as far as is
    /// known.
    pub fn quiet(&self, upto: Option<Timestamp>, now: Timestamp, zone: &TimeZone) -> bool {
        let Some(((of, from, next), upto)) = self.quiet.as_ref().zip(upto) else {
            return false;
        };
        of == zone && upto.min(now) >= *from && next.is_none_or(|next| now < next)
    }

    /// The copy was looked through at `now`.
    pub fn looked(&mut self, now: Timestamp, zone: &TimeZone) {
        if let Some(calendar) = &self.good {
            let next = calendar.next(now, zone).map(|event| event.at);
            self.quiet = Some((zone.clone(), now, next));
        }
    }

    /// What `outside` says of where `kept` says.
    pub fn told(&self, kept: &Outside) -> String {
        let good = self.copy(kept);
        let mut told = match (&self.wrong, good) {
            (Some(e), _) => format!("{e}{}", self.kept()),
            (None, Some(calendar)) => {
                let events = format!("{} events", calendar.events.len());
                match self.age() {
                    Some(age) => format!("{events}, read {age} ago"),
                    None => events,
                }
            }
            (None, None) => "not read yet".into(),
        };
        if let Some(calendar) = good {
            let names = calendar.events.iter().map(|e| plain(&e.name));
            let names: BTreeSet<String> = names.filter(|n| !n.is_empty()).collect();
            let more = names.len().saturating_sub(SHOWN);
            let names: Vec<String> = names.into_iter().take(SHOWN).collect();
            if !names.is_empty() {
                told += &format!(". Names in it: {}", names.join(", "));
            }
            if more > 0 {
                told += &format!(" and {more} more");
            }
        }
        told
    }
}

fn read_text(calendar: &Calendar) -> String {
    let left = calendar.left_out.len() + calendar.more_left_out;
    format!(
        "outside calendar: read {} events, {left} things left out",
        calendar.events.len()
    )
}

fn start(folder: PathBuf, file: String) -> (Receiver<News>, Sender<()>) {
    let (tx, rx) = mpsc::channel();
    let (stop, stopped) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let now = bytes(&folder, &file);
            if last.as_ref() != Some(&now) {
                let read = now.as_ref().map_err(String::clone);
                let read = read.and_then(|b| ics::read(b).map(Arc::new));
                let news = match read {
                    Ok(calendar) => News::Read(calendar, SystemTime::now(), true),
                    Err(e) => News::Wrong(e),
                };
                if tx.send(news).is_err() {
                    return;
                }
                last = Some(now);
            }
            if stopped.recv_timeout(READ) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
    (rx, stop)
}

/// The words of `outside NAME ...`: the name, perhaps in double quotes, and
/// what is after it.
pub(crate) fn name_words<'a>(words: &'a [&'a str]) -> Option<(String, &'a [&'a str])> {
    let quoted = words.first()?.starts_with('"');
    let end = match quoted {
        true => {
            let ends = |(i, w): (usize, &&str)| w.ends_with('"') && (i > 0 || w.len() > 1);
            words.iter().enumerate().position(ends)? + 1
        }
        false => {
            let after = |w: &&str| matches!(*w, "do" | "skip" | "catch" | "off");
            words.iter().position(after)?
        }
    };
    let name = words[..end].join(" ");
    let name = match quoted {
        true => name.get(1..name.len() - 1)?,
        false => &name,
    };
    let name = plain(name);
    (!name.is_empty()).then_some((name, &words[end..]))
}
