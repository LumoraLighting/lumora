//! MIDI Show Control for lighting. One complete Universal Real-Time SysEx.
pub const ALL: u8 = 0x7f;
const MAX_NUMBER: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Go,
    Stop,
    Resume,
    Load,
}

/// A bounded, ASCII cue or cue list number, without rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Number {
    bytes: [u8; MAX_NUMBER],
    len: usize,
}

impl Number {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_NUMBER {
            return None;
        }
        let mut parts = bytes.split(|&b| b == b'.');
        let digits = |part: &[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
        if !parts.next().is_some_and(digits)
            || parts.next().is_some_and(|p| !digits(p))
            || parts.next().is_some()
        {
            return None;
        }
        let mut number = Self {
            bytes: [0; MAX_NUMBER],
            len: bytes.len(),
        };
        number.bytes[..bytes.len()].copy_from_slice(bytes);
        Some(number)
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).expect("ASCII number")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    pub device: u8,
    pub command: Command,
    pub cue: Option<Number>,
    pub list: Option<Number>,
}

pub fn read(bytes: &[u8]) -> Option<Heard> {
    let (&0xf7, body) = bytes.split_last()? else {
        return None;
    };
    let [0xf0, 0x7f, device, 0x02, 0x01 | 0x7f, command, data @ ..] = body else {
        return None;
    };
    if *device > ALL || data.len() > 2 * MAX_NUMBER + 2 {
        return None;
    }
    let command = match command {
        1 => Command::Go,
        2 => Command::Stop,
        3 => Command::Resume,
        5 => Command::Load,
        _ => return None,
    };
    // Empty data means the selected list and its next cue. A NUL separates
    // cue and list; an optional final NUL terminates the list. Paths are not
    // supported, and cannot accidentally address the wrong list.
    let mut fields = data.split(|&b| b == 0);
    let cue = fields.next().filter(|p| !p.is_empty());
    let list = fields.next().filter(|p| !p.is_empty());
    if fields.next().is_some_and(|p| !p.is_empty()) || fields.next().is_some() {
        return None;
    }
    let number = |part: Option<&[u8]>| match part {
        None => Some(None),
        Some(part) => Number::parse(part).map(Some),
    };
    let cue = number(cue)?;
    let list = number(list)?;
    if command == Command::Load && cue.is_none() {
        return None;
    }
    Some(Heard {
        device: *device,
        command,
        cue,
        list,
    })
}

pub fn go(device: u8, cue: &str, list: Option<&str>) -> Option<Vec<u8>> {
    if device > ALL {
        return None;
    }
    Number::parse(cue.as_bytes())?;
    let mut bytes = vec![0xf0, 0x7f, device, 0x02, 0x01, 0x01];
    bytes.extend(cue.as_bytes());
    if let Some(list) = list {
        Number::parse(list.as_bytes())?;
        bytes.push(0);
        bytes.extend(list.as_bytes());
    }
    bytes.push(0xf7);
    Some(bytes)
}

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

/// A bounded worker keeps driver calls off the programming/playback thread.
pub struct Output {
    send: SyncSender<(u64, String, Vec<u8>, Instant)>,
    errors: Receiver<String>,
    epoch: std::sync::Arc<std::sync::atomic::AtomicU64>,
    generation: u64,
}

impl Output {
    pub fn with_backend<B>(make: impl FnOnce() -> B + Send + 'static) -> Result<Self, String>
    where
        B: FnMut(&str, &[u8]) -> Result<(), String> + 'static,
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        let (send, queue) = mpsc::sync_channel::<(u64, String, Vec<u8>, Instant)>(32);
        let (report, errors) = mpsc::sync_channel(8);
        let epoch = std::sync::Arc::new(AtomicU64::new(0));
        let current = epoch.clone();
        std::thread::Builder::new()
            .name("msc-output".into())
            .spawn(move || {
                let mut backend = make();
                while let Ok((generation, name, packet, at)) = queue.recv() {
                    if generation != current.load(Ordering::Acquire)
                        || at.elapsed() > Duration::from_secs(1)
                    {
                        continue;
                    }
                    if let Err(error) = backend(&name, &packet) {
                        let _ = report.try_send(error);
                    }
                }
            })
            .map_err(|e| format!("MSC output: {e}"))?;
        Ok(Self {
            send,
            errors,
            epoch,
            generation: 0,
        })
    }

    pub fn cancel(&mut self) {
        use std::sync::atomic::Ordering;
        self.generation = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
    }

    pub fn send(&self, name: &str, packet: Vec<u8>) -> Result<(), String> {
        self.send
            .try_send((self.generation, name.to_string(), packet, Instant::now()))
            .map_err(|_| "MSC output queue is full or closed".into())
    }

    pub fn errors(&self) -> impl Iterator<Item = String> + '_ {
        self.errors.try_iter()
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.cancel();
    }
}

// System backend is made on its worker. Reopening on a later send lets a
// device that has been unplugged come back without replaying old cues.
pub type Sender = Box<dyn FnMut(&str, &[u8]) -> Result<(), String>>;
pub fn computer() -> Sender {
    #[cfg(any(target_os = "macos", windows))]
    {
        use midir::{MidiOutput, MidiOutputConnection};
        let mut open: Option<(String, MidiOutputConnection)> = None;
        Box::new(move |name, bytes| {
            if open.as_ref().is_none_or(|(old, _)| old != name) {
                let midi = MidiOutput::new("Lumora MSC").map_err(|e| e.to_string())?;
                let ports: Vec<_> = midi
                    .ports()
                    .into_iter()
                    .filter(|port| midi.port_name(port).is_ok_and(|n| n == name))
                    .collect();
                let [port] = ports.as_slice() else {
                    return Err(format!("MSC output {name} is missing or ambiguous"));
                };
                let connection = midi
                    .connect(port, "Lumora MSC")
                    .map_err(|e| e.to_string())?;
                open = Some((name.to_string(), connection));
            }
            let (_, connection) = open.as_mut().expect("MSC output opened");
            if let Err(e) = connection.send(bytes) {
                open = None;
                return Err(format!("MSC output {name}: {e}"));
            }
            Ok(())
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Box::new(|_, _| Err("MSC output is available on macOS and Windows".into()))
    }
}
