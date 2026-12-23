//! Plugins in a .zip file, to install without touching folders.
//!
//! The file has one folder with a `plugin.json` in it, and the name of the folder
//! is that of the plugin. Without a folder around it all, the name of the file is.
//! What computers add by themselves is left out.

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::plugins::{is_name, Manifest, MANIFEST};

const MAX_FILES: usize = 5000;
const MAX_MANIFEST: u64 = 1024 * 1024;
/// Of all files together, when they are unpacked.
const MAX_SIZE: u64 = 512 * 1024 * 1024;

struct Item {
    /// Its place in the archive.
    index: usize,
    /// From the folder of the plugin.
    path: PathBuf,
    is_folder: bool,
}

pub struct Package<'a> {
    pub name: String,
    pub manifest: Manifest,
    archive: ZipArchive<Cursor<&'a [u8]>>,
    items: Vec<Item>,
}

/// Turn what someone called a folder or a file into a name for a plugin.
fn named(text: &str) -> String {
    let fit = |c: char| match c.to_ascii_lowercase() {
        c if c.is_ascii_alphanumeric() || c == '_' => c,
        _ => '-',
    };
    let name: String = text.chars().map(fit).collect();
    name.trim_matches('-').to_string()
}

/// The words of a path that is safe on every computer.
fn split(path: &str) -> Option<Vec<&str>> {
    let odd = |c: char| c.is_control() || "\\:*?\"<>|".contains(c);
    let safe = |w: &&str| !w.is_empty() && !w.contains(odd) && !w.ends_with(['.', ' ']);
    let words: Vec<&str> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
    words.iter().all(safe).then_some(words)
}

fn is_clutter(words: &[&str]) -> bool {
    let last = words.last().copied().unwrap_or_default();
    words[0] == "__MACOSX" || [".DS_Store", "Thumbs.db", "desktop.ini"].contains(&last)
}

fn damaged(e: impl std::fmt::Display) -> String {
    format!("the file is damaged: {e}")
}

impl<'a> Package<'a> {
    /// `called` is the name of the file.
    pub fn open(file: &'a [u8], called: &str) -> Result<Package<'a>, String> {
        let mut archive = ZipArchive::new(Cursor::new(file))
            .map_err(|_| "this is not a .zip file, or it is damaged")?;
        let mut paths = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(damaged)?;
            let path = entry.name().map_err(damaged)?.into_owned();
            let words = split(&path).ok_or_else(|| {
                format!("Lumora does not unpack it, because of the name of {path:?} in it")
            })?;
            if is_clutter(&words) {
                continue;
            }
            if entry.encrypted() {
                return Err("the file has a password. Lumora cannot open it".into());
            }
            if !entry.is_dir() && !entry.is_file() {
                return Err(format!(
                    "Lumora does not unpack it, because {path} in it is a link"
                ));
            }
            let words: Vec<String> = words.into_iter().map(str::to_string).collect();
            paths.push((index, words, entry.is_dir()));
        }
        if paths.len() > MAX_FILES {
            return Err(format!("there are more than {MAX_FILES} files in it"));
        }
        let manifests = paths
            .iter()
            .filter(|(_, words, is_folder)| {
                !is_folder && words.len() <= 2 && words.last().is_some_and(|w| w == MANIFEST)
            })
            .map(|(_, words, _)| &words[..words.len() - 1]);
        let mut tops: Vec<Vec<String>> = manifests.map(<[String]>::to_vec).collect();
        tops.sort_by_key(Vec::len);
        let top = match &tops[..] {
            [] => {
                return Err(format!(
                    "this is not a plugin for Lumora: it has no {MANIFEST}"
                ))
            }
            // One further in belongs to the plugin around it.
            [top, ..] if top.is_empty() => top.clone(),
            [top] => top.clone(),
            _ => return Err("there are several plugins in it. Install them one by one".into()),
        };
        let name = named(top.first().map_or(called, String::as_str));
        if !is_name(&name) {
            return Err(
                "the folder in it needs the name of the plugin: at most 32 letters a to z, digits, - and _"
                    .into(),
            );
        }
        let items: Vec<Item> = paths
            .into_iter()
            .filter(|(_, words, _)| words.starts_with(&top) && words.len() > top.len())
            .map(|(index, words, is_folder)| Item {
                index,
                path: words[top.len()..].iter().collect(),
                is_folder,
            })
            .collect();
        let about = items.iter().find(|i| i.path == Path::new(MANIFEST));
        let about = about.ok_or("it has no manifest")?.index;
        let mut text = String::new();
        let entry = archive.by_index(about).map_err(damaged)?;
        let read = entry.take(MAX_MANIFEST).read_to_string(&mut text);
        read.map_err(|e| format!("{MANIFEST} cannot be read: {e}"))?;
        let manifest =
            Manifest::loads(&text).map_err(|e| format!("{MANIFEST} cannot be used: {e}"))?;
        let files: BTreeSet<&Path> = items
            .iter()
            .filter(|i| !i.is_folder)
            .map(|i| i.path.as_path())
            .collect();
        if let Some(page) = manifest.pages().find(|p| !files.contains(Path::new(p))) {
            return Err(format!("the file {page} of one of its parts is missing"));
        }
        Ok(Package {
            name,
            manifest,
            archive,
            items,
        })
    }

    /// Put all of it in `folder`, which must not be there yet.
    pub fn unpack(&mut self, folder: &Path) -> Result<(), String> {
        let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        let above = folder.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(above).map_err(|e| failed(above, e))?;
        std::fs::create_dir(folder).map_err(|e| failed(folder, e))?;
        let mut left = MAX_SIZE;
        for item in &self.items {
            let path = folder.join(&item.path);
            let inside = match item.is_folder {
                true => path.as_path(),
                false => path.parent().unwrap_or(folder),
            };
            std::fs::create_dir_all(inside).map_err(|e| failed(inside, e))?;
            if item.is_folder {
                continue;
            }
            let entry = self.archive.by_index(item.index).map_err(damaged)?;
            let runs = entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
            let mut options = OpenOptions::new();
            // Never over another file, also if only the case is different.
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, if runs { 0o755 } else { 0o644 });
            #[cfg(not(unix))]
            let _ = runs;
            let mut file = options.open(&path).map_err(|e| failed(&path, e))?;
            // What the archive says of the size need not be true.
            let mut entry = entry.take(left + 1);
            let mut part = vec![0; 65536];
            loop {
                let n = entry.read(&mut part).map_err(damaged)?;
                if n == 0 {
                    break;
                }
                left = left.checked_sub(n as u64).ok_or("it is too large")?;
                file.write_all(&part[..n]).map_err(|e| failed(&path, e))?;
            }
        }
        Ok(())
    }
}
