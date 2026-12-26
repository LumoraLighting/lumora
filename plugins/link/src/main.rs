//! Joins Ableton Link, and tells the engine the tempo of the session and the
//! place in its bar of four, as the source `link`.
//!
//! It never commits a tempo or a timeline to a session. Link has no way to only
//! listen, though: who joins this one while it is the older takes its tempo, at
//! first 120 beats per minute. See the README.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use lumora_engine::wire::{
    decode, encode, Address, Answer, Ask, Do, Hello, Line, Request, TempoSource, Timing, Welcome,
    VERSION,
};
use rusty_link::{AblLink, SessionState};

/// The beats of a bar.
const BAR: u8 = 4;
/// Four times a second.
const EVERY_US: i64 = 250_000;
/// How often Link is looked at, so that a change of tempo goes out at once.
const LOOK: Duration = Duration::from_millis(10);
/// An engine that takes longer than this to answer is lost.
const PATIENCE: Duration = Duration::from_secs(5);

/// What Link says at one time.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// Others in the session.
    peers: u64,
    /// Beats per minute.
    tempo: f64,
    /// The place in the bar, in beats.
    place: f64,
    /// When this was so.
    at_us: i64,
}

/// Decides what to send.
#[derive(Debug, Default)]
struct Sender {
    /// The tempo that was sent last and when the next is due. `None` while
    /// nothing is sent.
    last: Option<(u16, i64)>,
}

impl Sender {
    /// What to send now, if anything: at once when there is someone to follow,
    /// then four times a second and at each change of tempo. Nothing while
    /// alone, or with a tempo that the engine does not take.
    fn next(&mut self, seen: Seen, now_us: i64) -> Option<Timing> {
        // Hundredths of a beat per minute, 20 to 300 beats.
        let tempo = (seen.tempo * 100.0).round();
        if seen.peers == 0 || !(2_000.0..=30_000.0).contains(&tempo) || !seen.place.is_finite() {
            self.last = None;
            return None;
        }
        let tempo = tempo as u16;
        let due = match self.last {
            Some((was, due)) if was == tempo && now_us < due => return None,
            // Keep the pace, unless it is far behind or the tempo has changed.
            Some((was, due)) if was == tempo && now_us - due < EVERY_US => due + EVERY_US,
            _ => now_us + EVERY_US,
        };
        self.last = Some((tempo, due));
        Some(Timing {
            source: TempoSource::Link,
            tempo,
            beat: seen.place.rem_euclid(f64::from(BAR)),
            within: BAR,
            ago_us: now_us.saturating_sub(seen.at_us).clamp(0, 1_000_000) as u64,
        })
    }
}

/// A connection to the engine.
struct Engine(BufReader<TcpStream>);

impl Engine {
    fn connect(address: &Address) -> Result<Engine, String> {
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, address.port));
        let failed = |e: std::io::Error| e.to_string();
        let stream = TcpStream::connect_timeout(&at, PATIENCE).map_err(failed)?;
        stream.set_read_timeout(Some(PATIENCE)).map_err(failed)?;
        stream.set_write_timeout(Some(PATIENCE)).map_err(failed)?;
        stream.set_nodelay(true).map_err(failed)?;
        let mut engine = Engine(BufReader::new(stream));
        engine.write(&Hello {
            lumora: VERSION,
            key: address.key.clone(),
            stop: false,
        })?;
        engine.read::<Result<Welcome, String>>()??;
        Ok(engine)
    }

    fn write(&mut self, message: &impl serde::Serialize) -> Result<(), String> {
        let line = encode(message)? + "\n";
        let sent = self.0.get_mut().write_all(line.as_bytes());
        sent.map_err(|e| e.to_string())
    }

    fn read<T: serde::de::DeserializeOwned>(&mut self) -> Result<T, String> {
        let mut line = String::new();
        match self.0.read_line(&mut line) {
            Ok(0) => Err("it hung up".into()),
            Ok(_) => decode(&line),
            Err(e) => Err(e.to_string()),
        }
    }

    /// The outer error is the end of the connection, the inner one a refusal.
    fn say(&mut self, request: &Request) -> Result<Result<Answer, String>, String> {
        self.write(request)?;
        loop {
            match self.read()? {
                Line::Ok(answer) => return Ok(Ok(answer)),
                Line::Err(why) => return Ok(Err(why)),
                Line::News(_) => {}
            }
        }
    }
}

/// Lumora gives the address to plugins that it starts. One that is started by
/// hand finds it in a file, after `plugin link play`.
fn address() -> Result<Address, String> {
    if let Ok(address) = std::env::var("LUMORA_ENGINE") {
        return decode(&address);
    }
    let home = std::env::var_os("LUMORA_HOME").filter(|h| !h.is_empty());
    let home = home.map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".lumora")
    });
    let file = home.join("plugins").join("link.json");
    let text = std::fs::read_to_string(&file).map_err(|e| {
        format!(
            "{}: {e}. Type this in Lumora first: plugin link play",
            file.display()
        )
    })?;
    decode(&text)
}

/// Until the connection to the engine ends.
fn run() -> Result<(), String> {
    // The engine first, so that Link is not joined for nothing.
    let mut engine = Engine::connect(&address()?)?;
    // An older session that is there wins over this one. Who joins while this one
    // is the older gets this tempo.
    let link = AblLink::new(120.0);
    link.enable(true);
    let mut state = SessionState::new();
    let mut sender = Sender::default();
    let mut said = String::new();
    let mut asked_us = link.clock_micros();
    loop {
        link.capture_app_session_state(&mut state);
        let at_us = link.clock_micros();
        let seen = Seen {
            peers: link.num_peers(),
            tempo: state.tempo(),
            place: state.phase_at_time(at_us, f64::from(BAR)),
            at_us,
        };
        let now = link.clock_micros();
        let request = match sender.next(seen, now) {
            Some(timing) => Some(Request::Do(Do::Sync(timing))),
            // While nothing is sent, ask, to notice when the engine is gone.
            None if now - asked_us >= EVERY_US => Some(Request::Ask(Ask::Settings)),
            None => None,
        };
        if let Some(request) = request {
            asked_us = now;
            // Such as when another sender has the source. It may be free later.
            if let Err(why) = engine.say(&request)? {
                if why != said {
                    println!("The engine says: {why}");
                    said = why;
                }
            }
        }
        std::thread::sleep(LOOK);
    }
}

fn main() {
    // Lumora starts it again if the engine was lost, and not if it was turned off.
    if let Err(why) = run() {
        eprintln!("The connection to the engine ended: {why}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn seen(peers: u64, tempo: f64, place: f64, at_us: i64) -> Seen {
        Seen {
            peers,
            tempo,
            place,
            at_us,
        }
    }

    fn sent(tempo: u16, beat: f64, ago_us: u64) -> Option<Timing> {
        Some(Timing {
            source: TempoSource::Link,
            tempo,
            beat,
            within: 4,
            ago_us,
        })
    }

    #[test]
    fn the_tempo_and_the_place_in_the_bar_are_sent() {
        let next = |s: Seen, now| Sender::default().next(s, now);
        assert_eq!(
            next(seen(1, 120.0, 2.5, 1_000), 1_200),
            sent(12_000, 2.5, 200)
        );
        // Hundredths, and a place within the bar.
        assert_eq!(next(seen(3, 128.126, 5.0, 0), 0), sent(12_813, 1.0, 0));
        assert_eq!(next(seen(1, 90.0, -0.5, 0), 0), sent(9_000, 3.5, 0));
        // Never more than the engine takes.
        assert_eq!(
            next(seen(1, 90.0, 0.0, 0), 5_000_000),
            sent(9_000, 0.0, 1_000_000)
        );
    }

    #[test]
    fn nothing_is_sent_while_alone() {
        let mut sender = Sender::default();
        for t in 0..100 {
            assert_eq!(
                sender.next(seen(0, 120.0, 0.0, t * 10_000), t * 10_000),
                None
            );
        }
        // At once when another comes, and again after all have left and one is back.
        for t in [1_000_000, 1_020_000] {
            assert!(sender.next(seen(1, 120.0, 0.0, t), t).is_some());
            assert_eq!(sender.next(seen(0, 120.0, 0.0, t), t + 10_000), None);
        }
    }

    #[test]
    fn it_is_sent_four_times_a_second() {
        let mut sender = Sender::default();
        // Looked at a little unevenly.
        let times: Vec<i64> = (0..10_000_000)
            .step_by(10_300)
            .filter(|&t| sender.next(seen(2, 120.0, 0.0, t), t).is_some())
            .collect();
        assert_eq!(times.len(), 40);
        assert!(times.windows(2).all(|w| w[1] - w[0] < 265_000));
    }

    #[test]
    fn a_change_of_tempo_is_sent_at_once() {
        let mut sender = Sender::default();
        let mut next = |tempo, t| sender.next(seen(1, tempo, 0.0, t), t).map(|s| s.tempo);
        assert_eq!(next(120.0, 0), Some(12_000));
        assert_eq!(next(120.0, 10_000), None);
        assert_eq!(next(121.0, 20_000), Some(12_100));
        // Less than a hundredth is no change.
        assert_eq!(next(121.001, 30_000), None);
        // The next is a quarter of a second after the change.
        assert_eq!(next(121.0, 260_000), None);
        assert_eq!(next(121.0, 270_000), Some(12_100));
    }

    #[test]
    fn what_the_engine_does_not_take_is_not_sent() {
        let next = |tempo, place| Sender::default().next(seen(1, tempo, place, 0), 0);
        for tempo in [19.99, 300.01, 999.0, f64::NAN, f64::INFINITY] {
            assert_eq!(next(tempo, 0.0), None, "{tempo}");
        }
        assert!(next(20.0, 0.0).is_some() && next(300.0, 0.0).is_some());
        assert_eq!(next(120.0, f64::NAN), None);
    }

    /// Against a stand-in for the engine on this computer.
    #[test]
    fn it_greets_the_engine_and_notices_its_end() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = Address {
            port: listener.local_addr().unwrap().port(),
            key: "secret".into(),
            pid: 0,
        };
        let engine = std::thread::spawn(move || {
            let mut stream = BufReader::new(listener.accept().unwrap().0);
            let mut hear = || {
                let mut line = String::new();
                stream.read_line(&mut line).unwrap();
                line
            };
            let hello: Hello = decode(&hear()).unwrap();
            assert_eq!(hello.key, "secret");
            let welcome: Result<Welcome, String> = Ok(Welcome {
                offer: None,
                show: String::new(),
                send: None,
                loaded: true,
                plugin: None,
            });
            let say = |line: String| (&mut stream.get_ref()).write_all(line.as_bytes());
            say(encode(&welcome).unwrap() + "\n").unwrap();
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            let refused = Line::Err("another sender has link".into());
            let refused = encode(&refused).unwrap() + "\n";
            (&mut stream.get_ref())
                .write_all(refused.as_bytes())
                .unwrap();
        });
        let mut plugin = Engine::connect(&address).unwrap();
        let ask = Request::Ask(Ask::Settings);
        let refused = plugin.say(&ask).unwrap();
        assert_eq!(refused, Err("another sender has link".into()));
        engine.join().unwrap();
        assert!(plugin.say(&ask).is_err());
    }
}
