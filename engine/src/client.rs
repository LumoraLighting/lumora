//! Talks to an engine that runs as a program of its own.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;

use crate::offer;
use crate::server::{read_address, write_address};
use crate::wire::{
    decode, encode, Address, Answer, BackupHello, BackupProof, Config, Given, Hello, Line,
    MainChallenge, MainProof, News, Offered, Readiness, Request, Twin, Welcome, OLD, VERSION,
};

/// An engine that takes longer than this to answer is lost.
const PATIENCE: Duration = Duration::from_secs(5);

pub const LOST: &str =
    "the engine has stopped or does not answer. It normally starts again by itself within seconds. If the lights stay out, save, quit and start Lumora again";

/// How often a backup that sends says that it is there.
const BEAT: Duration = Duration::from_secs(1);

/// An engine that crashed is back within this time.
const BACK: Duration = Duration::from_millis(1500);

pub struct Client {
    address: Address,
    /// `None` after a failure, because later answers could belong to earlier
    /// requests. See [`Client::again`].
    stream: RefCell<Option<Lines>>,
    pub welcome: Welcome,
}

/// What comes from the engine.
struct Lines {
    from: BufReader<TcpStream>,
    /// The begin of a line that is still on its way.
    part: Vec<u8>,
    /// News that came while waiting for an answer.
    news: VecDeque<News>,
}

impl Lines {
    /// The next line, or `None` if it takes longer than `wait`.
    fn next<T: DeserializeOwned>(&mut self, wait: Duration) -> Result<Option<T>, String> {
        use io::ErrorKind::{TimedOut, WouldBlock};
        let failed = |e: io::Error| e.to_string();
        let wait = wait.max(Duration::from_millis(1));
        let stream = self.from.get_ref();
        stream.set_read_timeout(Some(wait)).map_err(failed)?;
        match self.from.read_until(b'\n', &mut self.part) {
            Err(e) if matches!(e.kind(), WouldBlock | TimedOut) => return Ok(None),
            Err(e) => return Err(failed(e)),
            Ok(_) if self.part.last() != Some(&b'\n') => return Err("it hung up".into()),
            Ok(_) => {}
        }
        let line = decode(&String::from_utf8_lossy(&self.part));
        self.part.clear();
        line.map(Some)
    }

    fn answer(&mut self, request: &str) -> Result<Result<Answer, String>, String> {
        let sent = self.from.get_mut().write_all(request.as_bytes());
        sent.map_err(|e| e.to_string())?;
        loop {
            match self.next(PATIENCE)?.ok_or("it does not answer")? {
                Line::Ok(answer) => return Ok(Ok(answer)),
                Line::Err(why) => return Ok(Err(why)),
                Line::News(news) => self.news.push_back(news),
            }
        }
    }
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

/// [`open`], but wait a little for one that is just starting again.
fn open_or_wait(address: &Address, stop: bool) -> Result<Option<BufReader<TcpStream>>, String> {
    let start = Instant::now();
    loop {
        let found = open(address, stop)?;
        if found.is_some() || start.elapsed() > BACK {
            return Ok(found);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Client {
    fn connect(address: &Address) -> Result<Option<Client>, String> {
        open(address, false)?
            .map(|stream| Client::greet(address, stream))
            .transpose()
    }

    fn greet(address: &Address, mut stream: BufReader<TcpStream>) -> Result<Client, String> {
        let welcome = line::<Result<Welcome, String>>(&mut stream)??;
        Ok(Client {
            address: address.clone(),
            stream: RefCell::new(Some(Lines {
                from: stream,
                part: Vec::new(),
                news: VecDeque::new(),
            })),
            welcome,
        })
    }

    /// Whether an earlier request has failed with [`LOST`].
    pub fn is_lost(&self) -> bool {
        self.stream.borrow().is_none()
    }

    /// Another connection to the same engine, if it is there again after a
    /// crash. It may not have the last things that it was told.
    pub fn again(&self) -> Option<Client> {
        Client::connect(&self.address).ok()?
    }

    /// Start an engine. `program` must call [`crate::guard::main`], or
    /// [`crate::server::main`] with the argument [`crate::guard::WORKER`].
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
        let found = open_or_wait(&address, false)
            .and_then(|s| s.map(|s| Client::greet(&address, s)).transpose())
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
        let Some(mut stream) = open_or_wait(&address, true)? else {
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
        open.answer(&text).unwrap_or_else(|_| {
            *stream = None;
            Err(LOST.into())
        })
    }

    /// The next news, after a [`Request::Follow`]. `None` if there are none within
    /// this time.
    pub fn news(&self, wait: Duration) -> Result<Option<News>, String> {
        let mut stream = self.stream.borrow_mut();
        let Some(open) = stream.as_mut() else {
            return Err(LOST.into());
        };
        if let Some(news) = open.news.pop_front() {
            return Ok(Some(news));
        }
        match open.next(wait) {
            Ok(None) => Ok(None),
            Ok(Some(Line::News(news))) => Ok(Some(news)),
            // Nothing was asked.
            Ok(Some(_)) | Err(_) => {
                *stream = None;
                Err(LOST.into())
            }
        }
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

/// Whether an engine answers as one that offers its state at `address`, within
/// `wait`. It needs no key, and is not let in as a backup.
pub fn offers_at(address: SocketAddr, wait: Duration) -> bool {
    let answer = || -> Result<MainChallenge, String> {
        let failed = |e: io::Error| e.to_string();
        let stream = TcpStream::connect_timeout(&address, wait).map_err(failed)?;
        stream.set_write_timeout(Some(wait)).map_err(failed)?;
        let until = Instant::now() + wait;
        let hello = BackupHello {
            lumora: VERSION,
            nonce: offer::nonce()?,
            sends: None,
            twin: None,
        };
        let hello = encode(&hello)? + "\n";
        (&stream).write_all(hello.as_bytes()).map_err(failed)?;
        decode(&offer::short_line(&stream, until)?)
    };
    answer().is_ok()
}

/// A connection to a main computer that offers its state, see [`crate::offer`].
pub struct Backup {
    lines: Lines,
    priority: Option<u8>,
    listens: bool,
    run: Option<String>,
    says: Says,
}

/// What a backup that sends says of itself to the main computer.
#[derive(Debug, Clone, Default)]
pub struct Says {
    said: Arc<Mutex<Said>>,
    /// The connection, one line at a time.
    out: Arc<Mutex<Option<TcpStream>>>,
}

/// And when the last comparison was made.
type Said = Option<(Readiness, Option<Instant>)>;

impl Says {
    /// With when the last comparison was made. Ready is only said for as long
    /// as that is not old, also if nothing more is set.
    pub fn set(&self, ready: Readiness, compared: Option<Instant>) {
        *self.said.lock().unwrap_or_else(PoisonError::into_inner) = Some((ready, compared));
    }

    /// Answer [`Offered::Give`].
    pub fn give(&self, answer: &Result<Given, String>) -> Result<(), String> {
        let line = format!("{}\n", encode(answer)?);
        self.write(line.as_bytes()).map_err(|e| e.to_string())
    }

    /// As [`Says::give`], on one of two connections: with the number of the
    /// question.
    pub fn give_numbered(
        &self,
        question: u64,
        answer: &Result<Given, String>,
    ) -> Result<(), String> {
        let line = format!("#{question} {}\n", encode(answer)?);
        self.write(line.as_bytes()).map_err(|e| e.to_string())
    }

    fn write(&self, line: &[u8]) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        let gone = || io::Error::from(io::ErrorKind::NotConnected);
        out.as_mut().ok_or_else(gone)?.write_all(line)
    }

    /// The line to send, which is empty before anything is set.
    fn line(&self) -> Vec<u8> {
        let said = *self.said.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((mut ready, compared)) = said else {
            return vec![b'\n'];
        };
        if ready.is_ready() && compared.is_none_or(|at| at.elapsed() > OLD) {
            ready = Readiness::Old;
        }
        vec![ready.code(), b'\n']
    }
}

/// Why there is no connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The key or the version does not fit, so trying again does not help
    /// unless something is changed.
    pub for_good: bool,
    pub why: String,
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused {
            for_good: false,
            why,
        }
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        // Also for the thread that says that it is there.
        let _ = self.lines.from.get_ref().shutdown(Shutdown::Both);
    }
}

impl Backup {
    /// Connect to the engine at `address` with the key that it printed. It is
    /// not sent. Fails also if the other side does not have it.
    pub fn connect(address: SocketAddr, key: &str) -> Result<Backup, String> {
        Backup::try_connect(address, key, None).map_err(|refused| refused.why)
    }

    /// As [`Backup::connect`], and says whether it is any use to try again. A
    /// backup that sends gives [`BackupHello::sends`].
    pub fn try_connect(
        address: SocketAddr,
        key: &str,
        sends: Option<&str>,
    ) -> Result<Backup, Refused> {
        Backup::greet(address, key, sends, false, false, None)
    }

    /// As [`Backup::try_connect`], and says whether this backup has the light,
    /// see [`BackupProof::light`].
    pub fn try_connect_with(
        address: SocketAddr,
        key: &str,
        sends: Option<&str>,
        light: bool,
    ) -> Result<Backup, Refused> {
        Backup::greet(address, key, sends, light, false, None)
    }

    /// As [`Backup::try_connect_with`], for one of the two connections of a
    /// backup, see [`BackupHello::twin`]. [`Backup::run`] is then set.
    pub fn try_connect_twin(
        address: SocketAddr,
        key: &str,
        sends: Option<&str>,
        light: bool,
        twin: Twin,
    ) -> Result<Backup, Refused> {
        Backup::greet(address, key, sends, light, false, Some(twin))
    }

    /// Tell a main computer at `address` that this one has taken over, see
    /// [`BackupProof::taken`]. Whether one with this key heard it.
    pub fn say_taken(address: SocketAddr, key: &str) -> bool {
        // It is never let in.
        let told = Backup::greet(address, key, None, false, true, None);
        matches!(told, Err(refused) if refused.why.contains("has taken over"))
    }

    fn greet(
        address: SocketAddr,
        key: &str,
        sends: Option<&str>,
        light: bool,
        taken: bool,
        twin: Option<Twin>,
    ) -> Result<Backup, Refused> {
        let failed = |e: io::Error| format!("{address}: {e}");
        let for_good = |why: String| Refused {
            for_good: true,
            why,
        };
        let key = key.trim().to_ascii_lowercase();
        let stream = TcpStream::connect_timeout(&address, PATIENCE).map_err(failed)?;
        stream.set_write_timeout(Some(PATIENCE)).map_err(failed)?;
        stream.set_nodelay(true).map_err(failed)?;
        let until = Instant::now() + PATIENCE;
        let say = |line: String| {
            (&stream)
                .write_all((line + "\n").as_bytes())
                .map_err(failed)
        };
        let hear = || offer::short_line(&stream, until).map_err(|e| format!("{address}: {e}"));
        let mine = offer::nonce()?;
        say(encode(&BackupHello {
            lumora: VERSION,
            nonce: mine.clone(),
            sends: sends.map(String::from),
            twin: twin.clone(),
        })?)?;
        let main: MainChallenge = decode(&hear()?)?;
        if main.lumora != VERSION {
            let why = format!("{address} is from another version of Lumora");
            return Err(for_good(why));
        }
        say(encode(&BackupProof {
            proof: offer::proof_of(&key, "backup", &mine, &main.nonce),
            light,
            taken,
        })?)?;
        let refused = |_| for_good(format!("{address} did not accept the key"));
        let proof: MainProof = decode(&hear().map_err(refused)?)?;
        if !offer::same(
            &proof.proof,
            &offer::proof_of(&key, "main", &mine, &main.nonce),
        ) {
            return Err(for_good(format!("{address} does not have the key")));
        }
        if let Some(why) = proof.refused {
            return Err(for_good(format!("{address} refused this backup: {why}")));
        }
        if twin.is_some() && proof.run.is_none() {
            let why = format!("{address} is from a Lumora that cannot be followed on two networks");
            return Err(for_good(why));
        }
        let says = Says::default();
        if sends.is_some() {
            let said = says.clone();
            let out = stream.try_clone().map_err(failed)?;
            *says.out.lock().unwrap_or_else(PoisonError::into_inner) = Some(out);
            // It ends with the connection.
            std::thread::spawn(move || {
                while said.write(&said.line()).is_ok() {
                    std::thread::sleep(BEAT);
                }
            });
        }
        Ok(Backup {
            lines: Lines {
                from: BufReader::new(stream),
                part: Vec::new(),
                news: VecDeque::new(),
            },
            priority: proof.priority,
            listens: proof.listens,
            run: proof.run,
            says,
        })
    }

    /// Whether the main computer held back and listened when this one came.
    pub fn listens(&self) -> bool {
        self.listens
    }

    /// Another handle of the connection, to end it from elsewhere.
    pub fn socket(&self) -> io::Result<TcpStream> {
        self.lines.from.get_ref().try_clone()
    }

    /// Which run of the engine this is, see [`MainProof::run`].
    pub fn run(&self) -> Option<&str> {
        self.run.as_deref()
    }

    /// Where to say how this backup is. Only one that sends is heard.
    pub fn says(&self) -> Says {
        self.says.clone()
    }

    /// The sACN priority that the main computer sends with, if it sends.
    pub fn priority(&self) -> Option<u8> {
        self.priority
    }

    /// The next line, or `None` if nothing at all has come for this long. After
    /// an error there are no more; connect again. A main computer that is there
    /// sends at least one line a second, unless a large one is still on its way.
    ///
    /// For the clock difference, which [`crate::stage::Transfer::offset_us`]
    /// wants: read the own clock when [`Offered::Clock`] arrives and take off
    /// what it says. That is too large by the time the line took, so the least
    /// of the latest ones is the best.
    pub fn next(&mut self, wait: Duration) -> Result<Option<Offered>, String> {
        self.lines.next(wait)
    }
}
