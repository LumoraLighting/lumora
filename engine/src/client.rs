//! Talks to an engine that runs as a program of its own.

use std::cell::RefCell;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::server::{read_address, write_address};
use crate::wire::{decode, encode, Address, Answer, Config, Hello, Request, Welcome, VERSION};

/// An engine that takes longer than this to answer is lost.
const PATIENCE: Duration = Duration::from_secs(5);

pub const LOST: &str =
    "the engine has stopped or does not answer, so the lights may be out. Save, quit and start Lumora again";

pub struct Client {
    /// `None` after a failure, because later answers could belong to earlier
    /// requests.
    stream: RefCell<Option<BufReader<TcpStream>>>,
    pub welcome: Welcome,
}

fn line<T: DeserializeOwned>(from: &mut impl BufRead) -> Result<T, String> {
    let mut line = String::new();
    match from.read_line(&mut line) {
        Ok(0) => Err("it hung up".into()),
        Ok(_) => decode(&line),
        Err(e) => Err(e.to_string()),
    }
}

/// `None` if nobody is there.
fn open(address: &Address, stop: bool) -> Result<Option<BufReader<TcpStream>>, String> {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, address.port));
    let failed = |e: io::Error| e.to_string();
    let stream = match TcpStream::connect_timeout(&at, PATIENCE) {
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => return Ok(None),
        other => other.map_err(failed)?,
    };
    stream.set_read_timeout(Some(PATIENCE)).map_err(failed)?;
    stream.set_write_timeout(Some(PATIENCE)).map_err(failed)?;
    stream.set_nodelay(true).map_err(failed)?;
    let hello = Hello {
        lumora: VERSION,
        key: address.key.clone(),
        stop,
    };
    let hello = encode(&hello)? + "\n";
    (&stream).write_all(hello.as_bytes()).map_err(failed)?;
    Ok(Some(BufReader::new(stream)))
}

impl Client {
    fn connect(address: &Address) -> Result<Option<Client>, String> {
        let Some(mut stream) = open(address, false)? else {
            return Ok(None);
        };
        let welcome = line::<Result<Welcome, String>>(&mut stream)??;
        Ok(Some(Client {
            stream: RefCell::new(Some(stream)),
            welcome,
        }))
    }

    /// Start an engine. `program` must call [`crate::server::main`].
    pub fn launch(mut program: Command, config: &Config) -> Result<Client, String> {
        let failed = |e: io::Error| format!("the engine did not start: {e}");
        apart(&mut program);
        let program = program.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = program.spawn().map_err(failed)?;
        if let Some(mut stdin) = child.stdin.take() {
            let config = encode(config)? + "\n";
            stdin.write_all(config.as_bytes()).map_err(failed)?;
        }
        let stdout = child.stdout.take().ok_or("the engine did not start")?;
        let address = line::<Result<Address, String>>(&mut BufReader::new(stdout))
            .map_err(|e| format!("the engine did not start: {e}"))??;
        // Take note of its end, or it stays in the list of processes.
        std::thread::spawn(move || child.wait());
        let client = Client::connect(&address)?;
        client.ok_or_else(|| "the engine stopped at once".into())
    }

    /// Connect as a plugin, with the file that the desk made for it.
    pub fn join(file: &Path) -> Result<Client, String> {
        let address = known(file)?.ok_or_else(|| format!("{} does not exist", file.display()))?;
        let client = Client::connect(&address)?;
        client.ok_or_else(|| {
            "no engine runs, or it was started again after the plugin was let in".into()
        })
    }

    /// The engine that `file` tells of, if it still runs. A file that an engine
    /// left behind when it was killed is removed.
    pub fn find(file: &Path) -> Result<Option<Client>, String> {
        let Some(address) = known(file)? else {
            return Ok(None);
        };
        let found = Client::connect(&address)
            .map_err(|e| format!("an engine is already sending, but {e} (process {}). --stop-engine ends it. If there is no such process, delete {}", address.pid, file.display()))?;
        if found.is_none() {
            std::fs::remove_file(file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        Ok(found)
    }

    /// End the engine that `file` tells of. Returns whether there was one.
    pub fn stop(file: &Path) -> Result<bool, String> {
        let Some(address) = known(file)? else {
            return Ok(false);
        };
        let Some(mut stream) = open(&address, true)? else {
            return Ok(false);
        };
        let answer = line::<Result<(), String>>(&mut stream).and_then(|r| r);
        let pid = address.pid;
        answer.map_err(|e| format!("the engine did not stop as it should: {e} (process {pid})"))?;
        Ok(true)
    }

    pub fn request(&self, request: &Request) -> Result<Answer, String> {
        let mut stream = self.stream.borrow_mut();
        let Some(open) = stream.as_mut() else {
            return Err(LOST.into());
        };
        let text = encode(request)? + "\n";
        let sent = open.get_mut().write_all(text.as_bytes());
        let answer = sent.map_err(|e| e.to_string()).and_then(|_| line(open));
        answer.unwrap_or_else(|_| {
            *stream = None;
            Err(LOST.into())
        })
    }
}

/// Ctrl-C in the terminal is for the desk, and not for this program.
pub fn apart(program: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(program, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(program, 0x0800_0200);
}

/// Write the address for a plugin, in place of an earlier one.
pub fn write(file: &Path, address: &Address) -> Result<(), String> {
    let failed = |e: io::Error| format!("{}: {e}", file.display());
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(failed(e)),
        _ => write_address(file, address).map_err(failed),
    }
}

fn known(file: &Path) -> Result<Option<Address>, String> {
    if !file.exists() {
        return Ok(None);
    }
    let unread = || {
        format!(
            "{} cannot be read. Delete it if no engine runs",
            file.display()
        )
    };
    read_address(file).map(Some).ok_or_else(unread)
}
