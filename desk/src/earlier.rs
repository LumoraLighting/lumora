//! The earlier versions of a show, in the folder `SHOW.earlier` next to it.
//!
//! Each time a show is saved over an old one, the old one goes there first. The
//! name of a version is when it was saved, in milliseconds since 1970.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::autosave::write_file;

/// That can be opened, for each show.
pub const VERSIONS: usize = 20;
/// One more is kept: the user can choose the oldest and save before it opens.
const KEPT: usize = VERSIONS + 1;

fn folder(show: &Path) -> PathBuf {
    let mut name = OsString::from(show);
    name.push(".earlier");
    name.into()
}

fn all(show: &Path) -> io::Result<Vec<u64>> {
    let files = match std::fs::read_dir(folder(show)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut found = Vec::new();
    for file in files {
        let name = file?.file_name();
        // Anything else there is not ours.
        let number = name.to_str().and_then(|n| n.strip_suffix(".json"));
        let number = number.and_then(|n| n.parse::<u64>().ok());
        found.extend(number.filter(|n| *n > 0 && name == *format!("{n}.json")));
    }
    found.sort_unstable_by(|a, b| b.cmp(a));
    Ok(found)
}

/// When the versions were saved, the latest first.
pub fn list(show: &Path) -> io::Result<Vec<u64>> {
    let mut found = all(show)?;
    found.truncate(VERSIONS);
    Ok(found)
}

pub fn path(show: &Path, version: u64) -> PathBuf {
    folder(show).join(format!("{version}.json"))
}

/// Keep what is in the file of the show, if `new` is something else. Call this
/// before writing `new` there.
pub fn keep(show: &Path, new: &str) -> io::Result<()> {
    let old = match std::fs::read(show) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    if old == new.as_bytes() {
        return Ok(());
    }
    let old = String::from_utf8(old).map_err(io::Error::other)?;
    let saved = std::fs::metadata(show)?.modified()?;
    let at = saved.duration_since(UNIX_EPOCH).unwrap_or_default();
    let versions = all(show)?;
    // After the last one, also if a clock was wrong.
    let after = versions.first().map_or(1, |last| last + 1);
    let version = u64::try_from(at.as_millis()).unwrap_or(0).max(after);
    let path = path(show, version);
    write_file(&path, &old)?;
    // So that it can be told from the others in a list of files.
    let file = std::fs::File::options().append(true).open(&path)?;
    let _ = file.set_modified(saved);
    for old in versions.iter().skip(KEPT - 1) {
        std::fs::remove_file(self::path(show, *old))?;
    }
    Ok(())
}

/// How long ago that was, for people.
pub fn ago(version: u64, now: SystemTime) -> String {
    let then = UNIX_EPOCH + Duration::from_millis(version);
    let s = now.duration_since(then).unwrap_or_default().as_secs();
    let (n, what) = match s {
        0..60 => return "less than a minute ago".into(),
        60..3600 => (s / 60, "minute"),
        3600..86400 => (s / 3600, "hour"),
        _ => (s / 86400, "day"),
    };
    format!("{n} {what}{} ago", if n == 1 { "" } else { "s" })
}
