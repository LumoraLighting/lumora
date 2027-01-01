//! Optional release notices. One bounded request in a worker, never an installer.
use crate::autosave::{with_ending, write_private};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, Read};
use std::net::SocketAddrV4;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/LumoraLighting/lumora/releases/latest";

fn version(s: &str) -> Option<[u64; 3]> {
    let mut parts = s.strip_prefix('v').unwrap_or(s).split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|c| c.is_ascii_digit()) || (part.starts_with('0') && part.len() > 1) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

fn newer(s: &str) -> bool {
    version(s).is_some_and(|v| Some(v) > version(VERSION))
}

fn fetch(endpoint: &str, wait: Duration) -> Option<String> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = ureq::Agent::config_builder()
        .https_only(endpoint == LATEST)
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(wait))
        .build();
    let response = ureq::Agent::new_with_config(config)
        .get(endpoint)
        .header("User-Agent", "Lumora")
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let mut body = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(262145)
        .read_to_end(&mut body)
        .ok()?;
    if body.len() > 262144 {
        return None;
    }
    let release: Value = serde_json::from_slice(&body).ok()?;
    if release["draft"] != false || release["prerelease"] != false {
        return None;
    }
    let tag = release["tag_name"].as_str()?;
    newer(tag).then(|| tag.to_owned())
}

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    consent: Option<bool>,
    checked: Option<u64>,
    latest: Option<String>,
}

pub struct News {
    file: PathBuf,
    settings: Settings,
    pending: Option<Receiver<Option<String>>>,
    endpoint: String,
    wait: Duration,
}

impl News {
    pub fn open(home: &Path) -> Self {
        let file = home.join("updates.json");
        let settings = fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            file,
            settings,
            pending: None,
            endpoint: LATEST.into(),
            wait: Duration::from_secs(5),
        }
    }

    /// The test transport can only address this machine.
    pub fn local(home: &Path, port: u16, wait: Duration) -> Self {
        let mut news = Self::open(home);
        let at = SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port);
        news.endpoint = format!("http://{at}/latest");
        news.wait = wait;
        news
    }

    fn save(&self) -> io::Result<()> {
        write_private(&self.file, &json!(self.settings).to_string())
    }

    pub fn choose(&mut self, yes: bool) -> Result<(), String> {
        self.settings.consent = Some(yes);
        if !yes {
            self.pending = None;
            self.settings.latest = None;
        }
        self.save().map_err(|e| {
            self.settings.consent = Some(false);
            format!("Cannot save update preference: {e}")
        })
    }

    pub fn view(&self) -> Value {
        let latest = self
            .settings
            .latest
            .as_ref()
            .filter(|s| self.settings.consent == Some(true) && newer(s));
        json!({"consent":self.settings.consent,"latest":latest})
    }

    pub fn tick(&mut self, sending: bool) {
        if self.settings.consent != Some(true) {
            return;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(latest) => {
                    self.settings.latest = latest;
                    let _ = self.save();
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
            self.pending = None;
        }
        if sending {
            return;
        }
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return;
        };
        if self
            .settings
            .checked
            .is_some_and(|at| now.as_secs().saturating_sub(at) < 86400)
        {
            return;
        }
        // A separate desk can be sending, including after Quit → Keep sending.
        // Check the lease only when a request would otherwise be due.
        let lock = self.file.with_file_name("output.lock");
        match fs::OpenOptions::new().write(true).open(lock) {
            Ok(file) => {
                if file.try_lock().is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return,
        }
        self.settings.checked = Some(now.as_secs());
        if self.save().is_err() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let endpoint = self.endpoint.clone();
        let wait = self.wait;
        if std::thread::Builder::new()
            .name("release check".into())
            .spawn(move || {
                let _ = tx.send(fetch(&endpoint, wait));
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
    }

    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }
}

/// Record the previous writer outside the show, so older desks still open it.
pub fn saved(path: &Path) -> io::Result<()> {
    write_private(&with_ending(path, ".earlier").join("saved-by"), VERSION)
}

/// Keep exactly one pre-upgrade copy for this version, separate from the
/// rolling history. A failed copy must leave the original untouched.
pub fn preserve(path: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    let marker = with_ending(path, ".earlier").join("saved-by");
    if fs::read_to_string(marker).is_ok_and(|s| version(&s) >= version(VERSION)) {
        return Ok(());
    }
    let previous = with_ending(path, &format!(".before-{VERSION}"));
    if previous.try_exists()? {
        if previous.is_file() {
            return Ok(());
        }
        return Err(io::Error::other("The backup path is not a file"));
    }
    let old = fs::read_to_string(path)?;
    write_private(&previous, &old)
}
