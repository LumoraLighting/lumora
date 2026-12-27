//! An outside calendar from an https link, see [`crate::outside`].
//!
//! The link is a secret, as whoever has it can read the calendar. It is kept in
//! `links.json` next to the users, which only the owner can read, by the id of
//! the show. The show only keeps that it has one. A line that holds a link is
//! never kept or said again, see [`shown`], and nothing that went wrong is said
//! in the words of the library, which can quote it.
//!
//! The last copy that could be read is kept beside it, also for the owner only,
//! as a calendar can hold the link too.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::autosave::write_private;
use crate::ics::{self, Calendar};

/// The most characters of a link.
const MAX_LINK: usize = 2000;
/// What is said in place of a line that holds a link.
pub const HIDDEN: &str = "a line with a link (hidden)";
/// What is refused. It does not say the line.
pub(crate) const ONLY_TYPED: &str = "a link is only typed by itself, in the terminal of this computer, as outside link URL. The line was not kept";

/// Whether this line may hold a link, also a mistyped one.
pub fn holds(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    let is = |w: &str, to: &str| w.trim_matches('"').eq_ignore_ascii_case(to);
    let order = words
        .windows(3)
        .any(|w| is(w[0], "outside") && is(w[1], "link") && !is(w[2], "off"));
    let first = words.first().map(|w| w.to_ascii_lowercase());
    let first = first.unwrap_or_default();
    let address = ["http://", "https://", "webcal://"]
        .iter()
        .any(|s| first.trim_start_matches('"').starts_with(s));
    order || address || first.starts_with("outside") && line.contains("://")
}

/// The line as it may be said again.
pub fn shown(line: &str) -> &str {
    match holds(line) {
        true => HIDDEN,
        false => line,
    }
}

/// Whether it can be read. The error does not say the link.
pub(crate) fn check_link(link: &str) -> Result<(), String> {
    let rest = link.strip_prefix("https://");
    let host = rest.and_then(|r| r.split(['/', '?', '#']).next());
    let bad = |c: char| c.is_whitespace() || c.is_control();
    match host.is_some_and(|h| !h.is_empty()) && !link.contains(bad) && link.len() <= MAX_LINK {
        true => Ok(()),
        false => Err(format!(
            "that is not a link that can be read: it starts with https:// and is at most {MAX_LINK} characters"
        )),
    }
}

/// Remove a file, if it is there.
fn remove(file: &Path) -> io::Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The links and last copies in the folder where the users are.
#[derive(Debug, Clone)]
pub(crate) struct Store(pub PathBuf);

impl Store {
    fn file(&self) -> PathBuf {
        self.0.join("links.json")
    }

    /// The last copy of the show with this id.
    fn copy_file(&self, show: &str) -> PathBuf {
        // FNV-1a.
        let number = show.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |n, b| {
            (n ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        self.0.join(format!("outside-{number:016x}.ics"))
    }

    fn all(&self) -> Result<BTreeMap<String, String>, String> {
        match std::fs::read(self.file()) {
            // Not what serde says, which can quote a link.
            Ok(text) => serde_json::from_slice(&text)
                .map_err(|_| format!("{} is damaged", self.file().display())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(format!("{}: {e}", self.file().display())),
        }
    }

    pub fn link(&self, show: &str) -> Result<Option<String>, String> {
        Ok(self.all()?.remove(show))
    }

    /// Keep the link of a show, or forget it. The copy of another link goes.
    pub fn set(&self, show: &str, link: Option<&str>) -> Result<(), String> {
        let mut all = self.all()?;
        let old = match link {
            Some(link) => all.insert(show.to_string(), link.to_string()),
            None => all.remove(show),
        };
        let failed = |e: io::Error| format!("not kept: {}: {e}", self.file().display());
        let text = serde_json::json!(all).to_string();
        write_private(&self.file(), &text).map_err(failed)?;
        if old.as_deref() != link {
            remove(&self.copy_file(show)).map_err(failed)?;
        }
        Ok(())
    }

    /// The show was saved under another name. Its link and copy go with it,
    /// and take the place of what was kept under that name, if anything.
    pub fn carry(&self, from: &str, to: &str) -> Result<(), String> {
        let link = self.link(from)?;
        // The copy goes also if the link there was the same.
        self.set(to, None)?;
        let failed = |e: io::Error| format!("the copy was not kept: {e}");
        remove(&self.copy_file(to)).map_err(failed)?;
        if let Some(link) = link {
            self.set(to, Some(&link))?;
        }
        let old = self.copy_file(from);
        let Ok(copy) = std::fs::read_to_string(&old) else {
            return Ok(());
        };
        // As old as it was, not as if it was read now.
        let at = std::fs::metadata(&old).and_then(|m| m.modified());
        let new = self.copy_file(to);
        let kept = at.and_then(|at| {
            write_private(&new, &copy)?;
            let file = std::fs::File::options().write(true).open(&new)?;
            file.set_modified(at)
        });
        if kept.is_err() {
            // Rather none than one that seems fresh.
            remove(&new).map_err(failed)?;
        }
        kept.map_err(failed)
    }

    /// The last copy and when it was read.
    fn copy(&self, show: &str) -> Option<(Calendar, SystemTime)> {
        let file = self.copy_file(show);
        let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
        let calendar = ics::read(&std::fs::read(file).ok()?).ok()?;
        Some((calendar, at))
    }
}

/// Why a link could not be read. It holds no text, so it cannot say the link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    Unreachable,
    /// The server answered with this status.
    Status(u16),
    /// The link leads to something that is not https.
    NotHttps,
    Slow,
    Large,
}

impl Failed {
    fn text(self, limits: &Limits) -> String {
        match self {
            Failed::Unreachable => "the link cannot be read".into(),
            Failed::Status(n) => format!("the server of the link answered {n}"),
            Failed::NotHttps => "the link leads to something that is not https".into(),
            Failed::Slow => format!("the link took over {} s", limits.time.as_secs()),
            Failed::Large => format!("what the link gives is over {} bytes", limits.bytes),
        }
    }
}

/// Ask for what is at a link, within a time.
pub type Fetch =
    Arc<dyn Fn(&str, Duration) -> Result<Box<dyn Read>, Failed> + Send + Sync + 'static>;

/// How often a link is read, and within what.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub every: Duration,
    /// After a failure.
    pub again: Duration,
    /// For all of one read.
    pub time: Duration,
    pub bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            every: Duration::from_secs(300),
            again: Duration::from_secs(60),
            time: Duration::from_secs(30),
            bytes: ics::MAX_BYTES,
        }
    }
}

/// Over the internet, with https only, also where a redirect leads.
pub(crate) fn over_https() -> Fetch {
    Arc::new(|link, time| {
        // It is an error only if one is there already. ring is the approved
        // library, though rustls would rather have one with newer key exchange.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(5)
            .timeout_global(Some(time))
            .build();
        let answer = ureq::Agent::new_with_config(config).get(link).call();
        match answer {
            Ok(answer) if answer.status().as_u16() == 200 => {
                Ok(Box::new(answer.into_body().into_reader()) as Box<dyn Read>)
            }
            Ok(answer) => Err(Failed::Status(answer.status().as_u16())),
            Err(ureq::Error::StatusCode(n)) => Err(Failed::Status(n)),
            Err(ureq::Error::RequireHttpsOnly(_)) => Err(Failed::NotHttps),
            Err(ureq::Error::Timeout(_)) => Err(Failed::Slow),
            Err(_) => Err(Failed::Unreachable),
        }
    })
}

/// All that is at the link, if it is not too much and does not take too long.
fn fetch_all(fetch: &Fetch, link: &str, limits: &Limits) -> Result<Vec<u8>, Failed> {
    let start = Instant::now();
    let in_time = || match start.elapsed() > limits.time {
        true => Err(Failed::Slow),
        false => Ok(()),
    };
    let mut from = fetch(link, limits.time)?;
    let mut all = Vec::new();
    let mut part = [0; 16 * 1024];
    loop {
        in_time()?;
        match from.read(&mut part) {
            Ok(0) => return Ok(all),
            Ok(n) if all.len() + n > limits.bytes => return Err(Failed::Large),
            Ok(n) => all.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err(Failed::Slow),
            Err(_) => return Err(in_time().err().unwrap_or(Failed::Unreachable)),
        }
    }
}

/// What the thread of a link has to say.
pub(crate) enum News {
    /// The copy that was kept, from then.
    Copy(Arc<Calendar>, SystemTime),
    /// What the link gave just now, and whether it is another than before.
    Read(Arc<Calendar>, SystemTime, bool),
    Wrong(String),
    /// This computer has no link for the show.
    Missing,
}

/// Keep the copy, if the link is still the one that it came from.
fn keep(store: &Store, show: &str, link: &str, text: &str) -> Result<(), String> {
    if store.link(show)?.as_deref() != Some(link) {
        return Ok(());
    }
    write_private(&store.copy_file(show), text)
        .map_err(|e| format!("the last copy was not kept: {e}"))
}

/// Read the link of a show now and then, in a thread of its own, until what is
/// returned is dropped.
pub(crate) fn start(
    home: Option<&Path>,
    show: String,
    fetch: Fetch,
    limits: Limits,
) -> (Receiver<News>, Sender<()>) {
    let (tx, rx) = mpsc::channel();
    let (stop, stopped) = mpsc::channel::<()>();
    let store = home.map(|home| Store(home.to_path_buf()));
    std::thread::spawn(move || {
        if let Some((calendar, at)) = store.as_ref().and_then(|s| s.copy(&show)) {
            if tx.send(News::Copy(Arc::new(calendar), at)).is_err() {
                return;
            }
        }
        // The link that was read last, and when it is read again.
        let mut last: Option<(String, Instant)> = None;
        // What it gave.
        let mut gave = None;
        loop {
            let link = store.as_ref().map_or(Ok(None), |s| s.link(&show));
            let news = match (link, &store) {
                (Ok(Some(link)), Some(store)) => {
                    let due = last
                        .as_ref()
                        .is_none_or(|(old, next)| *old != link || Instant::now() >= *next);
                    due.then(|| {
                        let read = check_link(&link)
                            .and_then(|()| {
                                fetch_all(&fetch, &link, &limits).map_err(|e| e.text(&limits))
                            })
                            .and_then(|bytes| {
                                // Not what the reader says, which can quote it.
                                let not = || "what the link gives is not a calendar".to_string();
                                let text = String::from_utf8(bytes).map_err(|_| not())?;
                                let calendar = ics::read(text.as_bytes()).map_err(|_| not())?;
                                Ok((calendar, text))
                            });
                        let wait = match read.is_ok() {
                            true => limits.every,
                            false => limits.again,
                        };
                        let news = match read {
                            Ok((calendar, text)) => {
                                let kept = keep(store, &show, &link, &text);
                                if let Err(e) = kept {
                                    let _ = tx.send(News::Wrong(e));
                                }
                                let changed = gave.as_ref() != Some(&text);
                                gave = Some(text);
                                News::Read(Arc::new(calendar), SystemTime::now(), changed)
                            }
                            Err(e) => News::Wrong(e),
                        };
                        last = Some((link, Instant::now() + wait));
                        news
                    })
                }
                (Err(e), _) => Some(News::Wrong(e)),
                _ => {
                    last = None;
                    Some(News::Missing)
                }
            };
            if news.is_some_and(|news| tx.send(news).is_err()) {
                return;
            }
            let pause = Duration::from_secs(1).min(limits.again).min(limits.every);
            if stopped.recv_timeout(pause) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
    (rx, stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_with_a_link_are_hidden() {
        for line in [
            "outside link https://a.example/x",
            "add 1 outside link x",
            "Outside LINK x",
            "outside lnk https://a.example/x do master 1",
            "https://a.example/x",
        ] {
            assert_eq!(shown(line), HIDDEN, "{line}");
        }
        for line in [
            "outside link off",
            "outside file a.ics",
            "note see https://a",
        ] {
            assert_eq!(shown(line), line);
        }
    }
}
