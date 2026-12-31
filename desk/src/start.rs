//! One local control page per Lumora home. The OS releases the lock even
//! when the app crashes. Publish the port only after the page is listening.
use crate::autosave::write_private;
use std::fs::{self, File};
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub struct Instance {
    _lock: File,
    file: PathBuf,
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
    }
}

impl Instance {
    pub fn publish(&self, port: u16) -> io::Result<()> {
        write_private(&self.file, &port.to_string())
    }
}

pub enum Launch {
    First(Instance, TcpListener),
    Already(u16),
}

pub fn launch(home: &Path) -> io::Result<Launch> {
    fs::create_dir_all(home)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join("app.lock"))?;
    let file = home.join("file");
    for _ in 0..400 {
        match lock.try_lock() {
            Ok(()) => {
                if file.try_exists()? {
                    fs::remove_file(&file)?;
                }
                let instance = Instance { _lock: lock, file };
                for port in 7070..=u16::MAX {
                    match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
                        Ok(socket) => return Ok(Launch::First(instance, socket)),
                        Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
                        Err(e) => return Err(e),
                    }
                }
                return Err(io::Error::other("no free local port"));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                if let Some(port) = fs::read_to_string(&file).ok().and_then(|s| s.parse().ok()) {
                    return Ok(Launch::Already(port));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    Err(io::Error::other(
        "the first Lumora has not opened its page yet",
    ))
}

static LOG: OnceLock<Mutex<PathBuf>> = OnceLock::new();

pub fn logging(home: &Path) -> io::Result<()> {
    let dir = home.join("logs");
    fs::create_dir_all(&dir)?;
    append(&dir, "Starting Lumora")?;
    LOG.set(Mutex::new(dir))
        .map_err(|_| io::Error::other("already logging"))
}

pub fn app() -> bool {
    LOG.get().is_some()
}

pub fn log(line: &str) {
    if let Some(dir) = LOG.get() {
        let dir = dir.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = append(&dir, line) {
            eprintln!("Cannot write Lumora log: {e}");
        }
    }
}

fn append(dir: &Path, line: &str) -> io::Result<()> {
    let current = dir.join("lumora.log");
    let size = fs::metadata(&current).map_or(0, |m| m.len());
    if size + line.len() as u64 + 1 > 5_000_000 {
        for i in (1..=4).rev() {
            let from = if i == 1 {
                current.clone()
            } else {
                dir.join(format!("lumora.log.{}", i - 1))
            };
            if from.try_exists()? {
                fs::rename(from, dir.join(format!("lumora.log.{i}")))?;
            }
        }
    }
    let mut file = File::options().create(true).append(true).open(current)?;
    writeln!(file, "{line}")
}

use crate::{autosave, earlier};
use serde_json::{json, Value};

#[derive(serde::Serialize, serde::Deserialize)]
struct Library {
    folder: PathBuf,
    recent: Vec<PathBuf>,
}

fn show_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty()
        || name.starts_with('.')
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err("Give a show name without a folder".into());
    }
    Ok(if name.ends_with(".json") {
        name.into()
    } else {
        format!("{name}.json")
    })
}

fn info(path: &Path) -> Value {
    let modified = |p: &Path| fs::metadata(p).ok()?.modified().ok();
    let saved = modified(path);
    let unsaved = modified(&autosave::path_for(path)).is_some_and(|t| Some(t) >= saved);
    let date = saved
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    json!({"file":path,"folder":path.parent(),"name":path.file_stem().and_then(|s|s.to_str()),"date":date,"unsaved":unsaved})
}

fn copy_show(dir: &Path, name: &str, text: &str) -> Result<PathBuf, String> {
    crate::show::Show::loads(text).map_err(|e| format!("Cannot read this show. {e}"))?;
    let name = show_name(name)?;
    let stem = name.trim_end_matches(".json");
    for i in 1..=999 {
        let path = if i == 1 {
            dir.join(&name)
        } else {
            dir.join(format!("{stem} {i}.json"))
        };
        match File::create_new(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(text.as_bytes()) {
                    let _ = fs::remove_file(&path);
                    return Err(e.to_string());
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Choose another show name".into())
}

static LIBRARY: Mutex<()> = Mutex::new(());

/// Only called on the local, origin-checked app route. Keep using the normal
/// desk commands for loading, validation and unsaved change recovery.
pub(crate) fn page(
    request: Value,
    open: impl FnOnce(String) -> Result<Value, String>,
) -> Result<Value, String> {
    let _guard = LIBRARY
        .lock()
        .map_err(|_| "Restart Lumora to open the show list")?;
    let settings = crate::folders::home()?.join("recent-shows.json");
    let mut library: Library = match fs::read(&settings) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Library {
            folder: PathBuf::from(std::env::var_os("HOME").ok_or("No home folder")?).join("Lumora"),
            recent: vec![],
        },
        Err(e) => return Err(e.to_string()),
    };
    let field = |key: &str| request[key].as_str().ok_or("Missing show information");
    let action = field("action")?;
    if action == "folder" {
        let path = field("folder")?;
        if !Path::new(path).is_absolute() || path.chars().any(char::is_control) {
            return Err("Give a full folder path".into());
        }
        library.folder = path.into();
    }
    let dir = &library.folder;
    let parent = dir
        .ancestors()
        .find(|p| p.exists())
        .ok_or("Choose a local folder")?;
    let real = parent.canonicalize().map_err(|e| e.to_string())?;
    if real
        .ancestors()
        .any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
    {
        return Err("Choose a folder outside the app".into());
    }
    fs::create_dir_all(dir).map_err(|e| format!("Cannot use {}. {e}", dir.display()))?;
    let save = |lib: &Library| {
        autosave::write_private(&settings, &json!(lib).to_string()).map_err(|e| e.to_string())
    };
    if matches!(action, "list" | "folder") {
        if action == "folder" {
            save(&library)?
        }
        let mut files = fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json") && p.is_file())
            .collect::<Vec<_>>();
        files.sort_by_cached_key(|p| {
            std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok())
        });
        let mut recent = library.recent.clone();
        recent.retain(|p| p.is_file());
        for path in files {
            if recent.len() >= 10 {
                break;
            }
            if !recent.contains(&path) {
                recent.push(path)
            }
        }
        return Ok(
            json!({"folder":dir,"shows":recent.iter().take(10).map(|p|info(p)).collect::<Vec<_>>()}),
        );
    }
    let path = match action {
        "new" => dir.join(show_name(field("name")?)?),
        "copy" => copy_show(dir, field("name")?, field("text")?)?,
        "open" | "recover" => {
            let path = PathBuf::from(field("file")?);
            if !(path.parent() == Some(dir.as_path()) || library.recent.contains(&path))
                || path.extension().is_none_or(|e| e != "json")
                || !path.is_file()
            {
                return Err("Choose a show from the list".into());
            }
            if action == "recover" {
                let version = earlier::list(&path)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .next()
                    .ok_or("No earlier save")?;
                let text =
                    fs::read_to_string(earlier::path(&path, version)).map_err(|e| e.to_string())?;
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                copy_show(dir, &format!("{stem} recovered"), &text)?
            } else {
                path
            }
        }
        _ => return Err("Unknown start page request".into()),
    };
    let verb = if action == "new" { "new" } else { "open" };
    let file = path
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or("Invalid show path")?;
    if let Err(e) = open(format!("{verb} {file}")) {
        let earlier = action == "open" && earlier::list(&path).is_ok_and(|v| !v.is_empty());
        let problem = if earlier {
            format!("Cannot open this show. Try the previous save. The original will stay in place. ({e})")
        } else {
            format!("Cannot {verb} this show. {e}")
        };
        return Ok(json!({"error":problem,"earlier":earlier}));
    }
    library.recent.retain(|p| p != &path);
    library.recent.insert(0, path);
    library.recent.truncate(10);
    save(&library)?;
    Ok(json!({"opened":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_stay_in_the_chosen_folder() {
        for name in ["../other", "/tmp/file.json", "bad\nname", ".hidden"] {
            assert!(super::show_name(name).is_err());
        }
        let dir = std::env::temp_dir().join(format!("lumora-start-copy-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let original = dir.join("Tour.json");
        fs::write(&original, "original").unwrap();
        let copy = super::copy_show(&dir, "Tour.json", "[]").unwrap();
        assert_ne!(copy, original);
        assert_eq!(fs::read_to_string(original).unwrap(), "original");
        assert!(super::copy_show(&dir, "Invalid.json", "broken").is_err());
        assert!(!dir.join("Invalid.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn five_logs_including_current() {
        let dir = std::env::temp_dir().join(format!("lumora-log-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for n in 0..7 {
            append(&dir, &n.to_string()).unwrap();
            File::options()
                .write(true)
                .open(dir.join("lumora.log"))
                .unwrap()
                .set_len(5_000_000)
                .unwrap();
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 5);
        assert_eq!(fs::read(dir.join("lumora.log.4")).unwrap()[0], b'2');
        fs::remove_dir_all(dir).unwrap();
    }
}
