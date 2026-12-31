//! Installed data is read-only. Files made by the operator survive app updates.
use crate::autosave::write_file;
use crate::colour_library::Library;
use crate::gdtf::Imported;
use crate::plugins::Host;
use lumora_engine::profile::Profile;
use lumora_engine::rig::Types;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub fn home() -> Result<PathBuf, String> {
    let folder = std::env::var_os("LUMORA_HOME").map(PathBuf::from);
    let home = || std::env::var_os("HOME").or(std::env::var_os("USERPROFILE"));
    let folder = folder.or_else(|| Some(PathBuf::from(home()?).join(".lumora")));
    folder.ok_or("no home folder. Set LUMORA_HOME to a folder".into())
}

pub fn type_name(file: &Path) -> String {
    file.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

pub struct Folders {
    pub home: PathBuf,
    pub resources: PathBuf,
    bundled: bool,
}

impl Folders {
    pub fn discover() -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        Ok(Self::at(&exe, &cwd, home()?))
    }

    pub fn at(exe: &Path, cwd: &Path, home: PathBuf) -> Self {
        let bundle = exe
            .parent()
            .and_then(Path::parent)
            .map(|p| p.join("Resources"))
            .filter(|p| p.is_dir());
        Self {
            home,
            bundled: bundle.is_some(),
            resources: bundle.unwrap_or_else(|| cwd.to_owned()),
        }
    }

    /// Only an installed app may supply executables. Never search the
    /// directory from which the desk was started for a runtime.
    pub fn python(&self, args: &[String]) -> std::process::Command {
        let runtime = self.resources.join("runtime");
        let python = runtime.join("python/bin/python3");
        let mut command = if self.bundled && python.is_file() {
            std::process::Command::new(python)
        } else {
            std::process::Command::new("python3")
        };
        command.args(["-I", "-B"]);
        // Isolated mode removes the script directory as well. Allow sibling
        // modules after the standard library, without interpolating the path.
        if args.first().is_some_and(|s| !s.starts_with('-')) {
            command.args(["-c", "import os,runpy,sys; sys.argv.pop(0); sys.path.append(os.path.dirname(os.path.abspath(sys.argv[0]))); runpy.run_path(sys.argv[0],run_name='__main__')"]);
        }
        command.args(args).env_remove("LUMORA_VIDEO_BIN");
        if self.bundled {
            command.env("LUMORA_VIDEO_BIN", runtime.join("bin"));
        }
        command
    }

    pub fn plugins(&self) -> Vec<PathBuf> {
        vec![self.resources.join("plugins"), Host::own(&self.home)]
    }

    pub fn profiles(&self, chosen: Option<&Path>) -> Profiles {
        let supplied = match chosen.and_then(Path::parent) {
            Some(p) if p.as_os_str().is_empty() => PathBuf::from("."),
            Some(p) => p.to_owned(),
            None => self.resources.join("profiles"),
        };
        Profiles {
            supplied,
            own: self.home.join("profiles"),
            chosen: chosen.map(Path::to_owned),
        }
    }

    /// The colour reader takes a show path. Keep existing show libraries and
    /// terminal rigs working. New app shows share the operator's colour folder.
    pub fn colour_anchor(&self, show: Option<&Path>) -> Option<PathBuf> {
        if !self.bundled
            || show.is_some_and(|s| Library::beside(s).is_dir() && !s.starts_with(&self.resources))
        {
            return show.map(Path::to_owned);
        }
        Some(self.home.join("show.json"))
    }

    /// Make the built-in gel books available to the existing single-folder
    /// colour reader. Never replace a book the operator already has.
    pub fn install_books(&self) -> Result<(), String> {
        if !self.bundled {
            return Ok(());
        }
        let books = self.home.join("colour/books");
        for file in files(&self.resources.join("gels"))? {
            let Some(name) = file.file_name() else {
                continue;
            };
            let dest = books.join(name);
            if dest.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            crate::gels::Book::read(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
            fs::create_dir_all(&books).map_err(|e| format!("{}: {e}", books.display()))?;
            use std::io::Write;
            match fs::File::create_new(&dest) {
                Ok(mut out) => out
                    .write_all(&bytes)
                    .map_err(|e| format!("{}: {e}", dest.display()))?,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(format!("{}: {e}", dest.display())),
            }
        }
        Ok(())
    }
}

fn files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let failed = |e| format!("{}: {e}", folder.display());
    let list = match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        other => other.map_err(failed)?,
    };
    let mut found = Vec::new();
    for entry in list {
        let file = entry.map_err(failed)?.path();
        if file.extension().is_some_and(|s| s == "json") {
            found.push(file);
        }
    }
    found.sort();
    Ok(found)
}

fn load(file: &Path) -> Result<Profile, String> {
    let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Profile::loads(&text).map_err(|e| format!("{}: {e}", file.display()))
}

pub struct Profiles {
    supplied: PathBuf,
    own: PathBuf,
    chosen: Option<PathBuf>,
}

impl Profiles {
    fn entries(&self) -> Result<Vec<PathBuf>, String> {
        // Old installations stored GDTF imports beside the supplied profiles.
        let mut paths = files(&self.supplied.join("imported"))?;
        paths.extend(files(&self.supplied)?);
        if self.own != self.supplied {
            paths.extend(files(&self.own)?);
        }
        Ok(paths)
    }

    pub fn load(&self, mut report: impl FnMut(String)) -> Result<Types, String> {
        if !self.supplied.is_dir() {
            report(format!("Profiles folder not found: {}. Check the installation or start in the Lumora folder.", self.supplied.display()));
        }
        let mut types = Types::new();
        for path in self.entries()? {
            let name = type_name(&path);
            match load(&path) {
                Ok(p) => {
                    if types.insert(name.clone(), p).is_some() {
                        report(format!("Duplicate type {name}: using {}", path.display()));
                    }
                }
                Err(e) => report(format!("This type cannot be used: {e}")),
            }
        }
        // An explicitly requested rig must keep its exact channel layout.
        if let Some(file) = &self.chosen {
            let name = type_name(file);
            let chosen = load(file)?;
            if types.get(&name).is_some_and(|p| p != &chosen) {
                report(format!(
                    "Using explicit --profile {} for {name}",
                    file.display()
                ));
            }
            types.insert(name, chosen);
        }
        Ok(types)
    }

    pub fn store(&self, made: &Imported) -> Result<String, String> {
        let mut paths: std::collections::BTreeMap<_, _> = self
            .entries()?
            .into_iter()
            .map(|p| (type_name(&p), p))
            .collect();
        if let Some(p) = &self.chosen {
            paths.insert(type_name(p), p.clone());
        }
        for n in 1.. {
            let name = if n == 1 {
                made.name.clone()
            } else {
                format!("{}-{n}", made.name)
            };
            if let Some(path) = paths.get(&name.to_lowercase()) {
                if load(path).ok().as_ref() == Some(&made.profile) {
                    return Ok(name);
                }
                continue;
            }
            let file = self.own.join(format!("{name}.json"));
            write_file(&file, &(made.profile.dumps() + "\n"))
                .map_err(|e| format!("{}: {e}", file.display()))?;
            return Ok(name);
        }
        unreachable!("some number is free")
    }
}

pub fn load_types(chosen: Option<&PathBuf>) -> Result<Types, String> {
    Folders::discover()?
        .profiles(chosen.map(PathBuf::as_path))
        .load(|message| println!("{message}"))
}
