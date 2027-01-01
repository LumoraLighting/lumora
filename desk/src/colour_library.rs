//! The colour library: emitter data for lamp types and gel books, in files that
//! the user puts in a folder `colour` beside the show file.
//!
//! ```text
//! SHOW.json
//! colour/
//!   books/NAME.json   a gel book, see [`crate::gels`]
//!   lamps/NAME.json   the data of one lamp type in one mode, see [`crate::spectra`]
//! ```
//!
//! The names of the files are free: a book is known by the name in it, and lamp
//! data by manufacturer, model and mode, both without regard to case or to
//! space around them. Only files that end in `.json` and do not start with a
//! dot are read, and no folders further down. All of this may be missing.
//!
//! A file that cannot be used is left out and named in [`Library::problems`].
//! Files are read in the order of their names, books first, so of two with the
//! same book or lamp type the first is kept and the other named. Links are not
//! followed, and only regular files are opened. The show file does not know
//! about the library.
//!
//! [`store_lamp`] adds a file with lamp data. It never changes one that is
//! there. [`store_gel`] adds or changes a gel book of your own, and no other
//! file. [`store_emitters`] adds or changes the data of one lamp type, as the
//! user imports it.
//!
//! For a lamp type without data, or with data for only some of its emitters,
//! [`crate::typical::colour_data`] gives an estimate.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumora_engine::profile::Profile;

use crate::gels::{self, Book};
use crate::spectra::{self, LampData};

/// The name of the folder beside the show.
pub const FOLDER: &str = "colour";
pub const BOOKS: &str = "books";
pub const LAMPS: &str = "lamps";
/// Files in `books` that are read, also those that turn out to be broken.
pub const MAX_BOOKS: usize = 64;
/// Files in `lamps` that are read, also those that turn out to be broken.
pub const MAX_LAMPS: usize = 256;
/// Of all files that are read, together. Each has the limit of its kind too.
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;
/// A folder with more in it than this, of any kind, is left out as a whole.
pub const MAX_ENTRIES: usize = 4096;
/// Characters in a problem, which may quote a name or what is in a file.
const MAX_PROBLEM: usize = 400;

/// Manufacturer, model and mode, as they are compared.
type Kind = (String, String, String);

#[derive(Debug, Default)]
pub struct Library {
    folder: Option<PathBuf>,
    /// By the name as it is compared.
    books: BTreeMap<String, Book>,
    /// The file of each book, by the same.
    files: BTreeMap<String, PathBuf>,
    lamps: BTreeMap<Kind, LampData>,
    /// The file of the data of each lamp type.
    lamp_files: BTreeMap<Kind, PathBuf>,
    problems: Vec<String>,
    /// Files whose content is not known, as they could not be read.
    unread: Vec<PathBuf>,
    generation: u64,
}

impl Library {
    /// The folder of the library of the show in the file `show`.
    pub fn beside(show: &Path) -> PathBuf {
        show.parent().unwrap_or(Path::new("")).join(FOLDER)
    }

    /// Read the library in `folder`. This never fails: what cannot be used is
    /// in [`Library::problems`], and a missing folder is an empty library.
    pub fn read(folder: &Path) -> Self {
        static READS: AtomicU64 = AtomicU64::new(1);
        let mut library = Library {
            generation: READS.fetch_add(1, Ordering::Relaxed),
            folder: Some(folder.to_path_buf()),
            ..Library::default()
        };
        let mut left = MAX_TOTAL_BYTES;
        // Only to check the folder itself, and to name what is in a wrong place.
        let Some(here) = library.list(folder) else {
            return library;
        };
        for name in here.iter().filter(|name| is_json(name)) {
            library.problem(
                &folder.join(name),
                &format!("is not read: it belongs in {BOOKS} or {LAMPS}"),
            );
        }
        library.load(
            &folder.join(BOOKS),
            MAX_BOOKS,
            gels::MAX_BYTES,
            &mut left,
            Library::add_book,
        );
        library.load(
            &folder.join(LAMPS),
            MAX_LAMPS,
            spectra::MAX_BYTES,
            &mut left,
            Library::add_lamp,
        );
        library
    }

    // Reading and editing must agree about which book owns each name.
    fn for_show(folder: &Path) -> Self {
        let mut library = Self::read(folder);
        if let Some(books) = crate::folders::Folders::discover()
            .ok()
            .and_then(|folders| folders.supplied_books())
        {
            // add_book keeps the first book by logical name and reports duplicates.
            let mut left = MAX_TOTAL_BYTES;
            library.load(
                &books,
                MAX_BOOKS,
                gels::MAX_BYTES,
                &mut left,
                Library::add_book,
            );
        }
        library
    }

    /// Read the library of `show`, if it is in another folder than the one that
    /// was read last. Without a show the library is empty. Tells whether this
    /// changed which folder the library is of.
    pub fn follow(&mut self, show: Option<&Path>) -> bool {
        let folder = show.map(Library::beside);
        if folder == self.folder {
            return false;
        }
        *self = folder.map(|f| Library::for_show(&f)).unwrap_or_default();
        true
    }

    /// Read the folder that was read last once more, as after a file was added
    /// to it.
    pub fn reread(&mut self) {
        if let Some(folder) = &self.folder {
            *self = Library::for_show(folder);
        }
    }

    /// The folder that was read, whether it is there or not.
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Another for each time that a folder is read, and 0 for the empty
    /// library of no show. So what was made from a library can be kept.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// What was left out and why, each with the path.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// By name.
    pub fn books(&self) -> impl Iterator<Item = &Book> {
        self.books.values()
    }

    pub fn book(&self, name: &str) -> Option<&Book> {
        self.books.get(&compared(name))
    }

    /// By manufacturer, model and mode.
    pub fn lamps(&self) -> impl Iterator<Item = &LampData> {
        self.lamps.values()
    }

    pub fn lamp(&self, manufacturer: &str, model: &str, mode: &str) -> Option<&LampData> {
        self.lamps.get(&kind(manufacturer, model, mode))
    }

    /// The data for the lamp type of a profile.
    pub fn lamp_for(&self, profile: &Profile) -> Option<&LampData> {
        let form = form(profile)?;
        let field = |name: &str| form.get(name)?.as_str();
        self.lamp(field("manufacturer")?, field("model")?, field("mode")?)
    }

    /// Refuse to write in `folder` while a file there cannot be read: it may
    /// be the one that should be written, and a second one would hide it.
    fn all_read(&self, folder: &Path) -> Result<(), String> {
        match self
            .unread
            .iter()
            .find(|path| path.parent() == Some(folder))
        {
            Some(path) => Err(format!(
                "{} cannot be read, so nothing is written there. Repair it or move it away first",
                path.display()
            )),
            None => Ok(()),
        }
    }

    fn problem(&mut self, path: &Path, what: &str) {
        let text = format!("{}: {what}", path.display());
        // Nothing from a file or its name may control the terminal.
        let safe = text.chars().map(|c| if c.is_control() { '?' } else { c });
        self.problems.push(safe.take(MAX_PROBLEM).collect());
    }

    /// The names in `folder` that do not start with a dot, sorted. `None` if
    /// there is no such folder, or it cannot be used, which is then noted.
    fn list(&mut self, folder: &Path) -> Option<Vec<OsString>> {
        let wrong = match fs::symlink_metadata(folder) {
            Err(e) if e.kind() == ErrorKind::NotFound => return None,
            Err(e) => e.to_string(),
            Ok(found) if found.is_symlink() => "is a link, which is not followed".into(),
            Ok(found) if !found.is_dir() => "is not a folder".into(),
            Ok(_) => match names(folder) {
                Ok(Some(names)) => return Some(names),
                Ok(None) => format!("has more than {MAX_ENTRIES} entries and is left out"),
                Err(e) => e.to_string(),
            },
        };
        self.problem(folder, &wrong);
        None
    }

    fn load(
        &mut self,
        folder: &Path,
        most: usize,
        largest: usize,
        left: &mut usize,
        add: fn(&mut Library, &Path, &[u8]) -> Result<(), String>,
    ) {
        let Some(mut names) = self.list(folder) else {
            return;
        };
        names.retain(is_json);
        if names.len() > most {
            let what = format!(
                "this and all after it are left out: only {most} files are read, {} are not",
                names.len() - most
            );
            self.problem(&folder.join(&names[most]), &what);
            self.unread.push(folder.join(&names[most]));
            names.truncate(most);
        }
        for name in &names {
            let path = folder.join(name);
            let found = read_file(&path, largest.min(*left));
            if found.is_err() {
                self.unread.push(path.clone());
            }
            let done = found.and_then(|bytes| {
                let Some(bytes) = bytes else {
                    self.unread.push(path.clone());
                    return Err(if *left < largest {
                        format!("is left out: the library is limited to {MAX_TOTAL_BYTES} bytes")
                    } else {
                        format!("the file is larger than {largest} bytes")
                    });
                };
                *left -= bytes.len();
                add(self, &path, &bytes)
            });
            if let Err(what) = done {
                self.problem(&path, &what);
            }
        }
    }

    fn add_book(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let book = Book::read(bytes).inspect_err(|_| self.unread.push(path.to_path_buf()))?;
        let key = compared(book.name());
        if let Some(first) = self.books.get(&key) {
            return Err(format!(
                "is left out: there is a gel book {} already, from a file before this one",
                first.name()
            ));
        }
        self.files.insert(key.clone(), path.to_path_buf());
        self.books.insert(key, book);
        Ok(())
    }

    fn add_lamp(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let lamp = LampData::read(bytes).inspect_err(|_| self.unread.push(path.to_path_buf()))?;
        let key = kind(lamp.manufacturer(), lamp.model(), lamp.mode());
        if self.lamps.contains_key(&key) {
            return Err(format!(
                "is left out: there is data for {} {}, {} already, from a file before this one",
                lamp.manufacturer(),
                lamp.model(),
                lamp.mode()
            ));
        }
        self.lamp_files.insert(key.clone(), path.to_path_buf());
        self.lamps.insert(key, lamp);
        Ok(())
    }
}

/// Add `data` to the library in `folder`, in a new file called after `name`, a
/// word without dots or slashes. The file is there whole or not at all, and no
/// file that is there is changed: with data for the lamp type already, that is
/// kept. Returns the new file, or `None` if the same data was there.
pub fn store_lamp(folder: &Path, name: &str, data: &LampData) -> Result<Option<PathBuf>, String> {
    let lamps = folder.join(LAMPS);
    for part in [folder, &lamps] {
        if fs::symlink_metadata(part).is_ok_and(|found| found.is_symlink()) {
            return Err(format!(
                "{} is a link, which is not followed",
                part.display()
            ));
        }
    }
    let library = Library::read(folder);
    if let Some(there) = library.lamp(data.manufacturer(), data.model(), data.mode()) {
        // The day does not make it other data.
        let same = there.emitters().len() == data.emitters().len()
            && there.emitters().iter().zip(data.emitters()).all(|(a, b)| {
                (&a.attribute, &a.source, a.quality, &a.spectrum)
                    == (&b.attribute, &b.source, b.quality, &b.spectrum)
            });
        return match same {
            true => Ok(None),
            false => Err("there is other data for this lamp type and mode already, \
                          which is kept"
                .into()),
        };
    }
    let failed = |e: std::io::Error| format!("{}: {e}", lamps.display());
    fs::create_dir_all(&lamps).map_err(failed)?;
    let there = names(&lamps).map_err(failed)?;
    if there.is_none_or(|n| n.iter().filter(|n| is_json(n)).count() >= MAX_LAMPS) {
        return Err(format!("{} is full", lamps.display()));
    }
    // With a dot, so that it is not read before all of it is there.
    let new = lamps.join(format!(".{name}.{}.new", std::process::id()));
    // Of an earlier one that was cut short.
    let _ = fs::remove_file(&new);
    let done = fs::File::create_new(&new)
        .and_then(|mut file| {
            file.write_all(data.write().as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| give_name(&new, &lamps, name));
    let _ = fs::remove_file(&new);
    done.map(Some).map_err(failed)
}

/// Write the gel book of your own that is called `name`, as `change` makes it
/// from the one that is there, which is read now. It goes into its file, or
/// into a new one with a name made from that of the book. It is there whole or
/// not at all. No other file is changed. Nothing is written while a book there
/// cannot be read.
pub fn store_gel(
    folder: &Path,
    name: &str,
    change: impl FnOnce(Option<&Book>) -> Result<Book, String>,
) -> Result<PathBuf, String> {
    let books = plain_folder(folder, BOOKS)?;
    let library = Library::for_show(folder);
    library.all_read(&books)?;
    let old = library.book(name);
    let file = library.files.get(&compared(name));
    // Even a bundled book marked as own must never be written or shadowed.
    if file.is_some_and(|path| path.parent() != Some(books.as_path())) {
        return Err(format!(
            "{name} is not one of your own books, so it is not written"
        ));
    }
    let new = change(old)?;
    let same = |bytes: &[u8]| Book::read(bytes).ok().as_ref() == old;
    let kind = (MAX_BOOKS, gels::MAX_BYTES);
    let stem = file_stem(new.name());
    write_whole(&books, file, &stem, &new.write(), kind, same)
}

/// Write the data of a lamp type, as `change` makes it from what is there,
/// which is read now. As [`store_gel`], into its file or a new one.
pub fn store_emitters(
    folder: &Path,
    manufacturer: &str,
    model: &str,
    mode: &str,
    change: impl FnOnce(Option<&LampData>) -> Result<LampData, String>,
) -> Result<PathBuf, String> {
    let lamps = plain_folder(folder, LAMPS)?;
    let library = Library::read(folder);
    library.all_read(&lamps)?;
    let old = library.lamp(manufacturer, model, mode);
    let file = library.lamp_files.get(&kind(manufacturer, model, mode));
    let new = change(old)?;
    let same = |bytes: &[u8]| LampData::read(bytes).ok().as_ref() == old;
    let limits = (MAX_LAMPS, spectra::MAX_BYTES);
    let stem = file_stem(&format!("{manufacturer} {model} {mode}"));
    write_whole(&lamps, file, &stem, &new.write(), limits, same)
}

/// `folder/name`, if neither is a link.
fn plain_folder(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let inner = folder.join(name);
    for part in [folder, &inner] {
        if fs::symlink_metadata(part).is_ok_and(|found| found.is_symlink()) {
            return Err(format!(
                "{} is a link, which is not followed",
                part.display()
            ));
        }
    }
    Ok(inner)
}

/// Put `data` into `file`, if `unchanged` still says so of what is in it, or
/// else into a new file in `folder` called after `stem`.
fn write_whole(
    folder: &Path,
    file: Option<&PathBuf>,
    stem: &str,
    data: &str,
    (most, largest): (usize, usize),
    unchanged: impl Fn(&[u8]) -> bool,
) -> Result<PathBuf, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
    fs::create_dir_all(folder).map_err(failed)?;
    let there = names(folder).map_err(failed)?;
    let there: Vec<_> = there
        .ok_or_else(|| format!("{} is full", folder.display()))?
        .into_iter()
        .filter(is_json)
        .collect();
    // So that it is read again, within the limits of the library.
    let others: u64 = there
        .iter()
        .map(|n| folder.join(n))
        .filter(|path| Some(path) != file)
        .filter_map(|path| fs::symlink_metadata(path).ok())
        .map(|found| found.len())
        .sum();
    if file.is_none() && there.len() >= most
        || data.len() > largest
        || others + data.len() as u64 > MAX_TOTAL_BYTES as u64
    {
        return Err(format!("{} is full", folder.display()));
    }
    // With a dot, so that it is not read before all of it is there.
    let part = folder.join(format!(".{stem}.{}.new", std::process::id()));
    // Of an earlier one that was cut short.
    let _ = fs::remove_file(&part);
    let done = fs::File::create_new(&part)
        .and_then(|mut file| {
            file.write_all(data.as_bytes())?;
            file.sync_all()
        })
        .map_err(failed)
        .and_then(|()| match file {
            None => give_name(&part, folder, stem).map_err(failed),
            Some(path) => {
                // Still what was read, and not a link or another.
                if !read_file(path, largest)?.is_some_and(|bytes| unchanged(&bytes)) {
                    return Err(format!("{} was changed, so save again", path.display()));
                }
                fs::rename(&part, path).map_err(failed)?;
                Ok(path.clone())
            }
        });
    let _ = fs::remove_file(&part);
    done
}

/// A file name from the name of a book: only a to z, digits and `-`, and never
/// one that a system keeps for itself.
fn file_stem(book: &str) -> String {
    let mut stem = String::from("own");
    let lower = book.to_lowercase();
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    for word in words.filter(|w| !w.is_empty()) {
        stem.push('-');
        stem.push_str(word);
    }
    stem.truncate(60);
    stem
}

/// Give the file `new` the first free name in `folder`.
fn give_name(new: &Path, folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    for n in 1..=MAX_ENTRIES {
        let path = folder.join(match n {
            1 => format!("{name}.json"),
            n => format!("{name}-{n}.json"),
        });
        if fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        // A link is never put where there is something.
        match fs::hard_link(new, &path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            // Some drives have no hard links. The name was free just now.
            Err(_) => return fs::rename(new, &path).map(|()| path),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// The JSON form of a profile, the only way to some of what is in it.
pub(crate) fn form(profile: &Profile) -> Option<serde_json::Value> {
    serde_json::from_str(&profile.dumps()).ok()
}

fn compared(text: &str) -> String {
    text.trim().to_lowercase()
}

fn kind(manufacturer: &str, model: &str, mode: &str) -> Kind {
    (compared(manufacturer), compared(model), compared(mode))
}

fn is_json(name: &OsString) -> bool {
    let extension = Path::new(name).extension();
    extension.is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// `None` if there are more than [`MAX_ENTRIES`].
fn names(folder: &Path) -> std::io::Result<Option<Vec<OsString>>> {
    let mut names = Vec::new();
    for (i, entry) in fs::read_dir(folder)?.enumerate() {
        if i == MAX_ENTRIES {
            return Ok(None);
        }
        let name = entry?.file_name();
        if !name.as_encoded_bytes().starts_with(b".") {
            names.push(name);
        }
    }
    names.sort();
    Ok(Some(names))
}

/// The bytes of a regular file, or `None` if it has more than `most`. A link,
/// a pipe or a device is refused before it is opened.
fn read_file(path: &Path, most: usize) -> Result<Option<Vec<u8>>, String> {
    let failed = |e: std::io::Error| e.to_string();
    let found = fs::symlink_metadata(path).map_err(failed)?;
    if found.is_symlink() {
        return Err("is a link, which is not followed".into());
    }
    if !found.is_file() {
        return Err("is not a regular file".into());
    }
    if found.len() > most as u64 {
        return Ok(None);
    }
    let file = fs::File::open(path).map_err(failed)?;
    let opened = file.metadata().map_err(failed)?;
    if !same_file(&found, &opened) {
        return Err("was changed while it was read".into());
    }
    let mut bytes = Vec::new();
    // It may grow while it is read.
    let mut limited = file.take(most as u64 + 1);
    limited.read_to_end(&mut bytes).map_err(failed)?;
    Ok((bytes.len() <= most).then_some(bytes))
}

/// Whether what was opened is what was looked at, and not for example the
/// target of a link that took its place.
#[cfg(unix)]
fn same_file(found: &fs::Metadata, opened: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    opened.is_file() && (found.dev(), found.ino()) == (opened.dev(), opened.ino())
}

#[cfg(not(unix))]
fn same_file(_: &fs::Metadata, opened: &fs::Metadata) -> bool {
    opened.is_file()
}
