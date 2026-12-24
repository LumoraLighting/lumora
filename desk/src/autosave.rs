//! Unsaved changes, kept in `SHOW.autosave` next to the show.
//!
//! The file exists only while there are changes that are not saved. After a
//! crash or a power cut it holds them for the next start. The show itself is
//! never touched here.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

pub(crate) fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(ending);
    name.into()
}

/// Write through a temporary file, so a failure cannot damage an old file.
pub fn write_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = with_ending(path, ".tmp");
    let mut file = std::fs::File::create(&temporary)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    // On the disk before it takes the place of the old one.
    file.sync_all()?;
    std::fs::rename(&temporary, path)
}

/// Like [`write_file`], for what only this user may read.
pub fn write_private(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Such from the first, as write_file fills the one that is there.
        let temporary = with_ending(path, ".tmp");
        let _ = std::fs::remove_file(&temporary);
        let mut new = std::fs::OpenOptions::new();
        new.write(true)
            .create_new(true)
            .mode(0o600)
            .open(temporary)?;
    }
    write_file(path, text)
}

/// The autosave of a show.
pub fn path_for(show: &Path) -> PathBuf {
    with_ending(show, ".autosave")
}

/// Move a file that cannot be used out of the way, under a free name.
pub fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let free = (1..)
        .map(|n| with_ending(path, &format!(".old{n}")))
        .find(|p| !p.exists());
    let to = free.ok_or(io::ErrorKind::AlreadyExists)?;
    std::fs::rename(path, &to)?;
    Ok(to)
}

/// What an earlier run left behind.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Nothing,
    /// Changes made after the show was saved.
    Changes(String),
    /// The show was written later, for example replaced by a copy.
    Older,
}

pub fn find(show: &Path) -> io::Result<Found> {
    let path = path_for(show);
    let modified = |p: &Path| match std::fs::metadata(p) {
        Ok(m) => m.modified().map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let Some(changes) = modified(&path)? else {
        return Ok(Found::Nothing);
    };
    if modified(show)?.is_some_and(|show| show > changes) {
        return Ok(Found::Older);
    }
    Ok(Found::Changes(std::fs::read_to_string(&path)?))
}

type Text = Box<dyn FnOnce() -> String + Send>;

enum Job {
    /// Without a text, the file goes.
    Write(PathBuf, Option<Text>),
    Tell(mpsc::Sender<()>),
}

/// Writes from a thread of its own, so a slow disk cannot delay the lights.
pub struct Writer {
    jobs: mpsc::Sender<Job>,
    thread: JoinHandle<()>,
}

impl Writer {
    /// `report` gets each new problem once.
    pub fn new(report: impl Fn(String) + Send + 'static) -> Writer {
        let (jobs, rx) = mpsc::channel::<Job>();
        let thread = std::thread::spawn(move || {
            let mut problem = None;
            // What each file has now.
            let mut written: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
            for job in rx {
                let (path, text) = match job {
                    Job::Write(path, text) => (path, text),
                    Job::Tell(done) => {
                        // Somebody else may change the files now.
                        written.clear();
                        let _ = done.send(());
                        continue;
                    }
                };
                let text = text.map(|make| make());
                if written.get(&path) == Some(&text) {
                    continue;
                }
                let result = match &text {
                    Some(text) => write_file(&path, text),
                    None => std::fs::remove_file(&path).or_else(|e| match e.kind() {
                        io::ErrorKind::NotFound => Ok(()),
                        _ => Err(e),
                    }),
                };
                match result {
                    Ok(()) => written.insert(path.clone(), text),
                    Err(_) => written.remove(&path),
                };
                let now = result
                    .err()
                    .map(|e| format!("autosave: {}: {e}", path.display()));
                if now != problem {
                    if let Some(p) = &now {
                        report(p.clone());
                    }
                    problem = now;
                }
            }
        });
        Writer { jobs, thread }
    }

    /// `text` is called in the thread, since a large show takes time to turn
    /// into text. The same text is not written twice in a row.
    pub fn write(&self, show: &Path, text: impl FnOnce() -> String + Send + 'static) {
        let _ = self
            .jobs
            .send(Job::Write(path_for(show), Some(Box::new(text))));
    }

    /// The history of a show, see [`crate::history`].
    pub fn write_history(&self, show: &Path, text: impl FnOnce() -> String + Send + 'static) {
        let path = crate::history::path_for(show);
        let _ = self.jobs.send(Job::Write(path, Some(Box::new(text))));
    }

    pub fn remove(&self, show: &Path) {
        let _ = self.jobs.send(Job::Write(path_for(show), None));
    }

    /// Wait until everything so far is written, and go on.
    pub fn wait(&self) {
        let (tx, done) = mpsc::channel();
        let _ = self.jobs.send(Job::Tell(tx));
        let _ = done.recv();
    }

    /// Wait until everything is written.
    pub fn finish(self) {
        drop(self.jobs);
        let _ = self.thread.join();
    }
}
