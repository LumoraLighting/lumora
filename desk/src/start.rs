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

#[cfg(test)]
mod tests {
    use super::*;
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
