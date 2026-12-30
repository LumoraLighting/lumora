//! sACN and Art-Net output on an explicitly chosen network interface.
//!
//! Nothing is sent until [`Output::enable`] is called. There is no default
//! interface, no broadcast fallback, and no thread or timer: the caller
//! decides when to call [`Output::send`].
//!
//! With a [`Config::second`] network card every packet goes out by both, with
//! the same sequence number. Only then are there threads, one for each card, see
//! `card.rs`: a card that fails, is slow or is missing does not hold up the
//! other one. What is wrong with it is in [`Output::trouble`].

use crate::artnet;
use crate::awake::Moment;
use crate::card::{self, Card, Setup};
use crate::route::{is_receiver, Protocol, Route, Routes, Target};
pub use crate::route::{ARTNET_PORT, SACN_PORT};
use crate::sacn;
pub use crate::wire::Second;
use socket2::{SockAddr, Socket};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

/// Option bit: stream terminated.
pub const OPTION_TERMINATED: i64 = 0x40;
/// Packets sent per universe when an sACN stream ends. Art-Net has no end.
pub const TERMINATION_PACKETS: usize = 3;
/// For the ends of the streams to get out of two cards.
const FLUSH: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub enum Error {
    /// The interface address is 0.0.0.0.
    UnspecifiedInterface,
    /// The unicast destination is 0.0.0.0, multicast, broadcast or port 0.
    InvalidDestination,
    /// The second interface is the first one, or not one address.
    Second,
    /// The two interface addresses are on one network card.
    SameCard(Ipv4Addr, Ipv4Addr),
    /// The system cannot keep packets to their card.
    CannotTie(std::io::Error),
    /// Neither of two network cards can be used.
    Cards(String),
    /// The universe list is empty.
    NoUniverses,
    /// The universe is invalid or not configured for this output.
    Universe(i64),
    /// The interface could not be used (bind or multicast interface failed).
    Interface(std::io::Error),
    /// Setting a socket option failed.
    Socket(std::io::Error),
    /// A packet could not be sent there.
    Send(SocketAddrV4, std::io::Error),
    /// The routes cannot be used.
    Routes(String),
    /// The packet could not be encoded.
    Encode(sacn::Error),
    /// Sending requires `enable` first.
    NotEnabled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnspecifiedInterface => f.write_str("interface address must be specified"),
            Error::InvalidDestination => {
                f.write_str("unicast destination must be a single host and port")
            }
            Error::Second => f.write_str(
                "the second interface must be the address of another network card than the first",
            ),
            Error::SameCard(a, b) => write!(
                f,
                "{a} and {b} are on the same network card, and the second interface must be on another one"
            ),
            Error::CannotTie(e) => write!(f, "two networks cannot be used: {e}"),
            Error::Cards(why) => write!(f, "neither network card can be used: {why}"),
            Error::NoUniverses => f.write_str("universe list must not be empty"),
            Error::Universe(u) => write!(f, "universe {u} is invalid or not configured"),
            Error::Interface(e) => write!(f, "interface cannot be used: {e}"),
            Error::Socket(e) => write!(f, "socket error: {e}"),
            Error::Send(to, e) => {
                write!(f, "cannot send to {to}: {e}")?;
                match e.kind() {
                    std::io::ErrorKind::PermissionDenied => {
                        f.write_str(". It may be a broadcast address, which is not allowed")
                    }
                    _ => Ok(()),
                }
            }
            Error::Routes(e) => f.write_str(e),
            Error::Encode(e) => write!(f, "encode error: {e}"),
            Error::NotEnabled => f.write_str("output is not enabled"),
        }
    }
}

impl std::error::Error for Error {}

/// Where packets go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// Where the [`Routes`] say. Without any that is multicast: the standard
    /// group `239.255.<hi>.<lo>` port 5568 for each universe.
    Routes,
    /// All universes to a single address as sACN, whatever the routes say. The
    /// packets carry the chosen interface address as source, but the operating
    /// system's routing table picks the route, so the receiver must be on that
    /// network.
    Unicast(SocketAddrV4),
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Local interface address. Must not be 0.0.0.0.
    pub interface: Ipv4Addr,
    pub universes: Vec<i64>,
    pub destination: Destination,
    /// Multicast TTL. Default 1.
    pub ttl: u32,
    /// Let receivers on this computer, such as a visualizer, get the multicast
    /// packets too. Default true, as in the operating systems.
    pub multicast_loop: bool,
    pub cid: [u8; 16],
    pub source_name: String,
    pub priority: i64,
    /// The count of the first packet. Above 0 when another sender goes on for
    /// one with the same `cid`.
    pub sequence: u32,
    /// Leave out what the routes send as Art-Net, which has no priority. For a
    /// backup, which must not be heard while the main computer is there.
    pub sacn_only: bool,
    /// Send everything from this network card too.
    pub second: Option<Second>,
}

impl Config {
    /// Interface and universes are required; there are no defaults for them.
    pub fn new(interface: Ipv4Addr, universes: Vec<i64>, cid: [u8; 16]) -> Config {
        Config {
            interface,
            universes,
            destination: Destination::Routes,
            ttl: 1,
            multicast_loop: true,
            cid,
            source_name: "Lumora".to_string(),
            priority: 100,
            sequence: 0,
            sacn_only: false,
            second: None,
        }
    }
}

struct Stream {
    /// Counts packets. The numbers in the packets come from it.
    sequence: u32,
    to: Vec<Target>,
}

enum Net {
    /// Sent from here, at once.
    One(Socket),
    /// The first and the second card.
    Two(Box<[Card; 2]>),
}

/// What has been seen of one network card.
#[derive(Debug, Default)]
struct Seen {
    down: bool,
    failures: u64,
    last: Option<String>,
}

impl Seen {
    /// `wrong` is what is wrong now, and `down` whether the card does not work,
    /// which a receiver that cannot be reached does not mean.
    fn note(&mut self, wrong: Option<String>, down: bool) {
        self.failures += u64::from(down && !self.down);
        self.down = down;
        self.last = wrong.or(self.last.take());
    }
}

/// How one network card is, see [`Output::networks`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub off: bool,
    pub works: bool,
    pub problem: Option<String>,
    pub failures: u64,
}

/// What the cards are called by.
const OPTIONS: [&str; 2] = ["--interface", "--second"];

pub struct Output {
    config: Config,
    /// The card of two that nothing is sent by, see [`Output::switch`].
    off: Option<usize>,
    seen: [Seen; 2],
    /// See [`Output::restored`].
    restored: Option<String>,
    net: Net,
    streams: BTreeMap<i64, Stream>,
    enabled: bool,
    /// See [`Output::only_while_awake`].
    awake: Option<(Moment, Duration)>,
}

impl Output {
    /// Validate the config and bind the socket. Sends nothing.
    pub fn new(config: Config) -> Result<Output, Error> {
        if config.interface.is_unspecified() {
            return Err(Error::UnspecifiedInterface);
        }
        if config.universes.is_empty() {
            return Err(Error::NoUniverses);
        }
        if let Destination::Unicast(to) = config.destination {
            if !is_receiver(to) {
                return Err(Error::InvalidDestination);
            }
        }
        for &u in &config.universes {
            sacn::multicast_address(u).map_err(|_| Error::Universe(u))?;
        }
        // Encode once so a bad source name or priority fails here, not live.
        let mut buf = [0; sacn::PACKET_SIZE];
        sacn::encode_data_packet_into(
            &mut buf,
            config.universes[0],
            &[0; sacn::UNIVERSE_SIZE],
            &config.cid,
            &config.source_name,
            config.priority,
            0,
            0,
        )
        .map_err(Error::Encode)?;
        let net = match config.second {
            None => Net::One(
                card::socket(config.interface, config.ttl, config.multicast_loop)
                    .map_err(Error::Interface)?,
            ),
            Some(second) => Net::Two(two_cards(&config, second)?),
        };
        let universes = config.universes.clone();
        let mut output = Output {
            config,
            off: None,
            seen: Default::default(),
            restored: None,
            net,
            streams: BTreeMap::new(),
            enabled: false,
            awake: None,
        };
        output.set(&universes, &Routes::default())?;
        Ok(output)
    }

    /// Send these universes from now on, and there. Streams that go on keep
    /// their sequence, and sACN streams that end are terminated. If it fails,
    /// everything stays as it was.
    pub fn set(&mut self, universes: &[i64], routes: &Routes) -> Result<(), Error> {
        let targets = match self.config.destination {
            Destination::Routes => routes.targets(universes),
            Destination::Unicast(to) => {
                let mut route = Route::sacn(Some(to));
                route.second = self.config.second.and_then(|s| s.to);
                let all = vec![route];
                let own = BTreeMap::new();
                Routes { all, own }.targets(universes)
            }
        };
        let mut targets = targets.map_err(Error::Routes)?;
        if self.config.sacn_only {
            for to in targets.values_mut() {
                to.retain(|t| t.protocol == Protocol::Sacn);
            }
        }
        // In step with the others, so that one number is enough for all.
        let sequence = self.sequence();
        if self.enabled {
            // Another universe may go there now.
            let networks = if self.config.second.is_some() { 2 } else { 1 };
            let places = |network: usize| -> BTreeSet<Place> {
                let all = targets.values().flatten();
                all.map(|t| place(t, network)).collect()
            };
            let stay: Vec<BTreeSet<Place>> = (0..networks).map(places).collect();
            let by = self.by();
            for stream in self.streams.values_mut() {
                for target in &stream.to {
                    let goes = |n: usize| stay[n].contains(&place(target, n));
                    let ends = [!goes(0), networks == 2 && !goes(1)];
                    let ends = [ends[0] && by[0], ends[1] && by[1]];
                    if ends.contains(&true) {
                        // Receivers that do not get it time out by themselves.
                        let number = &mut stream.sequence;
                        let _ = terminate(&self.net, &self.config, target, number, ends);
                    }
                }
            }
        }
        let old = std::mem::take(&mut self.streams);
        let stream = |(universe, to)| {
            let sequence = old.get(&universe).map_or(sequence, |s| s.sequence);
            (universe, Stream { sequence, to })
        };
        self.streams = targets.into_iter().map(stream).collect();
        self.config.universes = universes.to_vec();
        Ok(())
    }

    /// Send with this priority from now on, and also what the routes send as
    /// Art-Net: what a backup does that takes over. The streams go on. If it
    /// fails, everything stays as it was.
    pub fn lead(&mut self, priority: i64, routes: &Routes) -> Result<(), Error> {
        if !(0..=200).contains(&priority) {
            return Err(Error::Routes(format!("no sACN priority {priority}")));
        }
        let old = (self.config.priority, self.config.sacn_only);
        (self.config.priority, self.config.sacn_only) = (priority, false);
        let universes = self.config.universes.clone();
        self.set(&universes, routes).inspect_err(|_| {
            (self.config.priority, self.config.sacn_only) = old;
        })
    }

    /// The count of the next packet.
    pub fn sequence(&self) -> u32 {
        let first = self.streams.values().next();
        first.map_or(self.config.sequence, |s| s.sequence)
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The socket, if there is only one network card.
    fn socket(&self) -> std::io::Result<&Socket> {
        match &self.net {
            Net::One(socket) => Ok(socket),
            Net::Two(_) => Err(std::io::Error::other("there are two sockets")),
        }
    }

    /// Interface address the socket is bound to (for inspection). This and what
    /// follows is only for an output with one network card.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket()?
            .local_addr()?
            .as_socket()
            .ok_or_else(|| std::io::Error::other("not an IP socket"))
    }

    /// Multicast interface set on the socket.
    pub fn multicast_interface(&self) -> std::io::Result<Ipv4Addr> {
        self.socket()?.multicast_if_v4()
    }

    /// Multicast TTL set on the socket.
    pub fn multicast_ttl(&self) -> std::io::Result<u32> {
        self.socket()?.multicast_ttl_v4()
    }

    /// Whether receivers on this computer get the multicast packets.
    pub fn multicast_loop(&self) -> std::io::Result<bool> {
        self.socket()?.multicast_loop_v4()
    }

    /// What is wrong with one of two network cards, or both. It stays the same
    /// for as long as that is wrong.
    pub fn trouble(&self) -> Option<String> {
        let Net::Two(cards) = &self.net else {
            return None;
        };
        let wrong = cards.iter().zip(["--interface", "--second"]);
        let wrong: Vec<String> = wrong.filter_map(|(c, option)| c.trouble(option)).collect();
        (!wrong.is_empty()).then(|| wrong.join(". "))
    }

    /// The card that has trouble, 0 or 1, if the other one has none, and what
    /// [`Output::trouble`] says then.
    pub fn lone_trouble(&self) -> Option<(u8, String)> {
        let Net::Two(cards) = &self.net else {
            return None;
        };
        let first = cards[0].trouble("--interface");
        match (first, cards[1].trouble("--second")) {
            (Some(why), None) => Some((0, why)),
            (None, Some(why)) => Some((1, why)),
            _ => None,
        }
    }

    /// Do not send frames that still wait for a card: nothing is to be sent.
    pub fn discard(&mut self) {
        if let Net::Two(cards) = &self.net {
            cards.iter().for_each(Card::discard);
        }
    }

    /// For tests: be as if the first network card, 0, or the second, 1, were
    /// taken away, or put back.
    #[doc(hidden)]
    pub fn pull(&self, card: usize, gone: bool) {
        if let Net::Two(cards) = &self.net {
            cards[card].pull(gone);
        }
    }

    /// Where a universe goes.
    pub fn targets(&self, universe: i64) -> &[Target] {
        self.streams.get(&universe).map_or(&[], |s| &s.to)
    }

    /// Send no frame more than this long after that moment, or whenever `None`.
    /// It is looked at for every packet, so that also a frame that was made
    /// before the computer slept does not go out after it. The ends of streams
    /// always go.
    pub(crate) fn only_while_awake(&mut self, awake: Option<(Moment, Duration)>) {
        self.awake = awake;
    }

    /// Allow sending. Does not send anything itself.
    pub fn enable(&mut self) {
        self.enabled = true;
    }

    /// Send one frame (exactly 512 slots) for a configured universe. If it cannot
    /// be sent to one place, the others still get it.
    pub fn send(&mut self, universe: i64, data: &[u8]) -> Result<(), Error> {
        if !self.enabled {
            return Err(Error::NotEnabled);
        }
        let stream = self.streams.get_mut(&universe);
        let stream = stream.ok_or(Error::Universe(universe))?;
        let mut result = Ok(());
        let by = [self.off != Some(0), self.off != Some(1)];
        for target in &stream.to {
            let n = stream.sequence;
            let sent = send(&self.net, &self.config, target, data, n, 0, by, self.awake);
            result = result.and(sent);
        }
        // It advances per attempt.
        stream.sequence = stream.sequence.wrapping_add(1);
        result
    }

    /// Send frames for several universes. A failure on one universe does not
    /// stop the others; the failed universes are returned with their errors.
    pub fn send_all(&mut self, frames: &[(i64, &[u8])]) -> Vec<(i64, Error)> {
        let failed: Vec<_> = frames
            .iter()
            .filter_map(|(u, data)| self.send(*u, data).err().map(|e| (*u, e)))
            .collect();
        // Two cards say for themselves what is wrong, see `watch`.
        // Of one card only what failed last is kept: a send that fails says
        // nothing about the card.
        if matches!(self.net, Net::One(_)) {
            if let Some((_, e)) = failed.first() {
                self.seen[0].last = Some(e.to_string());
            }
        }
        failed
    }

    /// Look at what is wrong with two network cards. A card that is off is on
    /// again as soon as the other one has trouble, so that both are never
    /// without light for longer than it takes to notice. Call this before the
    /// frames are sent.
    pub fn watch(&mut self) {
        let Net::Two(cards) = &self.net else { return };
        for (n, card) in cards.iter().enumerate() {
            let down = card.broken(OPTIONS[n]).is_some();
            self.seen[n].note(card.trouble(OPTIONS[n]), down);
        }
        if let Some(off) = self.off.filter(|&off| self.seen[1 - off].down) {
            self.off = None;
            self.restored = Some(format!(
                "NETWORK {} IS ON AGAIN, as network {} failed while it was off",
                off + 1,
                2 - off
            ));
        }
    }

    /// Stop sending by the first network card, 0, or the second, 1, or start
    /// again. Nothing says that the streams end: a receiver that hears both
    /// networks takes them for one source and would drop it. It times out on
    /// the network that is off.
    pub fn switch(&mut self, network: usize, on: bool) -> Result<(), String> {
        let number = network + 1;
        let Net::Two(cards) = &self.net else {
            return match (network, on) {
                (0, true) => Ok(()),
                (0, false) => {
                    Err("there is only one network, so it stays on. --second gives another".into())
                }
                _ => Err(format!("there is no network {number}. --second gives one")),
            };
        };
        if network > 1 {
            return Err(format!("there is no network {number}"));
        }
        if on {
            if self.off == Some(network) {
                self.off = None;
            }
        } else {
            let other = 1 - network;
            if !self.enabled {
                return Err("nothing is sent now, so there is nothing to try".into());
            }
            if self.off == Some(other) {
                return Err(format!(
                    "network {number} stays on, as network {} is off. Turn that on first",
                    other + 1
                ));
            }
            if let Some(why) = cards[other].broken(OPTIONS[other]) {
                return Err(format!(
                    "network {number} stays on, as network {} does not work: {why}",
                    other + 1
                ));
            }
            self.off = Some(network);
            cards[network].discard();
        }
        self.restored = None;
        Ok(())
    }

    /// Send by all cards again.
    pub fn all_on(&mut self) {
        self.off = None;
    }

    /// Whether packets go by each card.
    fn by(&self) -> [bool; 2] {
        [self.off != Some(0), self.off != Some(1)]
    }

    /// What is said of a card that was turned on again, see [`Output::watch`].
    pub fn restored(&self) -> Option<&str> {
        self.restored.as_deref()
    }

    /// How each network card is, the first first.
    pub fn networks(&self) -> Vec<State> {
        let state = |n: usize, works| State {
            off: self.off == Some(n),
            works,
            problem: self.seen[n].last.clone(),
            failures: self.seen[n].failures,
        };
        match &self.net {
            Net::One(_) => vec![state(0, true)],
            Net::Two(cards) => (0..2)
                .map(|n| state(n, cards[n].broken(OPTIONS[n]).is_none()))
                .collect(),
        }
    }

    /// Terminate all sACN streams (three packets per universe) and disable.
    /// Art-Net just stops, and the receiver decides what happens then.
    /// Returns the universes that failed. Does nothing if not enabled.
    pub fn stop(&mut self) -> Vec<(i64, Error)> {
        if !self.enabled {
            return Vec::new();
        }
        self.enabled = false;
        let by = self.by();
        let mut failed = Vec::new();
        for (&universe, stream) in &mut self.streams {
            for target in &stream.to {
                let number = &mut stream.sequence;
                let done = terminate(&self.net, &self.config, target, number, by);
                failed.extend(done.err().map(|e| (universe, e)));
            }
        }
        if let Net::Two(cards) = &self.net {
            // Both at once, so that a stuck one takes no time from the other.
            let flushed: Vec<_> = cards.iter().map(Card::flush).collect();
            let until = Instant::now() + FLUSH;
            for done in flushed {
                let _ = done.recv_timeout(until.saturating_duration_since(Instant::now()));
            }
        }
        failed
    }
}

fn two_cards(config: &Config, second: Second) -> Result<Box<[Card; 2]>, Error> {
    let other = second.interface;
    if other.is_unspecified()
        || other.is_multicast()
        || other.is_broadcast()
        || other == config.interface
    {
        return Err(Error::Second);
    }
    if second.to.is_some_and(|to| !is_receiver(to))
        || second.to.is_some() && config.destination == Destination::Routes
    {
        return Err(Error::InvalidDestination);
    }
    card::may_tie().map_err(Error::CannotTie)?;
    if card::same_card(config.interface, other) {
        return Err(Error::SameCard(config.interface, other));
    }
    let start = |interface, other| {
        Card::start(Setup {
            interface,
            other,
            ttl: config.ttl,
            multicast_loop: config.multicast_loop,
        })
    };
    let (first, one) = start(config.interface, other);
    let (second, two) = start(other, config.interface);
    match (one, two) {
        (Err(one), Err(two)) => Err(Error::Cards(format!(
            "{}: {one}; {other}: {two}",
            config.interface
        ))),
        _ => Ok(Box::new([first, second])),
    }
}

/// Where a stream is on one of the networks.
type Place = (Protocol, SocketAddrV4, i64);

fn place(target: &Target, network: usize) -> Place {
    (target.protocol, target.on(network), target.universe)
}

/// `cards` says on which of two cards the stream ends.
fn terminate(
    net: &Net,
    config: &Config,
    target: &Target,
    sequence: &mut u32,
    cards: [bool; 2],
) -> Result<(), Error> {
    if target.protocol == Protocol::Artnet {
        return Ok(());
    }
    for _ in 0..TERMINATION_PACKETS {
        let n = *sequence;
        *sequence = n.wrapping_add(1);
        let nothing = [0; sacn::UNIVERSE_SIZE];
        let options = OPTION_TERMINATED;
        send(net, config, target, &nothing, n, options, cards, None)?;
    }
    Ok(())
}

/// Send one packet. `options` are for sACN. For `awake`, see
/// [`Output::only_while_awake`].
#[allow(clippy::too_many_arguments)]
fn send(
    net: &Net,
    config: &Config,
    target: &Target,
    data: &[u8],
    sequence: u32,
    options: i64,
    cards: [bool; 2],
    awake: Option<(Moment, Duration)>,
) -> Result<(), Error> {
    let to = target.address;
    let failed = |e| Error::Send(to, e);
    // Each of two cards looks for itself.
    if matches!(net, Net::One(_)) {
        card::reachable(config.interface, to).map_err(failed)?;
    }
    let mut buf = [0; sacn::PACKET_SIZE];
    let packet = match target.protocol {
        Protocol::Sacn => {
            sacn::encode_data_packet_into(
                &mut buf,
                target.universe,
                data,
                &config.cid,
                &config.source_name,
                config.priority,
                i64::from(sequence % 256),
                options,
            )
            .map_err(Error::Encode)?;
            &buf[..]
        }
        Protocol::Artnet => {
            let buf = &mut buf[..artnet::PACKET_LENGTH];
            // 0 would mean that the packets have no numbers.
            let sequence = i64::from(sequence % 255) + 1;
            artnet::encode_artdmx_into(buf, data, target.universe, sequence, 0)
                .map_err(|e| Error::Routes(e.to_string()))?;
            buf
        }
    };
    // Last, as the computer can sleep between any two steps before this.
    if awake.is_some_and(|(since, most)| since.elapsed() > most) {
        return Ok(());
    }
    match net {
        Net::One(socket) => {
            let sent = socket.send_to(packet, &SockAddr::from(to));
            sent.map_err(failed).map(|_| ())
        }
        Net::Two(both) => {
            for (network, card) in both.iter().enumerate() {
                if cards[network] {
                    card.send(packet, target.on(network), options == OPTION_TERMINATED);
                }
            }
            Ok(())
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // Another worker goes on after a crash, so the light must stay.
        if !std::thread::panicking() {
            let _ = self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::time::Duration;

    const LO: Ipv4Addr = Ipv4Addr::LOCALHOST;
    const CID: [u8; 16] = [7; 16];

    fn receiver() -> (UdpSocket, SocketAddrV4) {
        let s = UdpSocket::bind((LO, 0)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let SocketAddr::V4(addr) = s.local_addr().unwrap() else {
            unreachable!()
        };
        (s, addr)
    }

    fn unicast(universes: Vec<i64>, to: SocketAddrV4) -> Output {
        let mut c = Config::new(LO, universes, CID);
        c.destination = Destination::Unicast(to);
        Output::new(c).unwrap()
    }

    fn recv(s: &UdpSocket) -> Vec<u8> {
        let mut b = [0u8; 1024];
        let n = s.recv(&mut b).unwrap();
        b[..n].to_vec()
    }

    fn universe_of(p: &[u8]) -> u16 {
        u16::from_be_bytes([p[113], p[114]])
    }

    #[test]
    fn rejects_unspecified_and_empty() {
        let c = Config::new(Ipv4Addr::UNSPECIFIED, vec![1], CID);
        assert!(matches!(Output::new(c), Err(Error::UnspecifiedInterface)));
        let c = Config::new(LO, vec![], CID);
        assert!(matches!(Output::new(c), Err(Error::NoUniverses)));
        let c = Config::new(LO, vec![0], CID);
        assert!(matches!(Output::new(c), Err(Error::Universe(0))));
    }

    #[test]
    fn with_sacn_only_nothing_goes_as_artnet() {
        let (_rx, addr) = receiver();
        let routes = Routes {
            all: vec![Route::sacn(Some(addr)), Route::artnet(addr)],
            own: BTreeMap::from([(2, vec![Route::artnet(addr)])]),
        };
        let mut config = Config::new(LO, vec![1], CID);
        config.sacn_only = true;
        let mut out = Output::new(config).unwrap();
        out.set(&[1, 2], &routes).unwrap();
        assert_eq!(out.targets(1).len(), 1);
        assert_eq!(out.targets(1)[0].protocol, Protocol::Sacn);
        assert!(out.targets(2).is_empty());
    }

    #[test]
    fn universes_can_change_while_sending() {
        let (rx, addr) = receiver();
        let mut out = unicast(vec![1, 2], addr);
        out.enable();
        out.send_all(&[(1, &[0; 512]), (2, &[0; 512])]);
        let _ = (recv(&rx), recv(&rx));
        assert!(out.set(&[0], &Routes::default()).is_err());
        out.set(&[2, 3], &Routes::default()).unwrap();
        for _ in 0..TERMINATION_PACKETS {
            let p = recv(&rx);
            assert_eq!((universe_of(&p), i64::from(p[112])), (1, OPTION_TERMINATED));
        }
        assert!(out.send(1, &[0; 512]).is_err());
        out.send_all(&[(2, &[0; 512]), (3, &[0; 512])]);
        // A new one is in step with the others.
        let (two, three) = (recv(&rx), recv(&rx));
        assert_eq!((universe_of(&two), two[111]), (2, 1));
        assert_eq!((universe_of(&three), three[111]), (3, 1));
        out.set(&[], &Routes::default()).unwrap();
        assert!(out.send_all(&[]).is_empty());
    }

    #[test]
    fn rejects_interface_not_on_host() {
        // TEST-NET-1 address is never assigned to a local interface.
        let c = Config::new(Ipv4Addr::new(192, 0, 2, 1), vec![1], CID);
        assert!(matches!(Output::new(c), Err(Error::Interface(_))));
    }

    #[test]
    fn rejects_bad_settings_before_sending() {
        for to in [
            "0.0.0.0:5568",
            "239.255.0.1:5568",
            "255.255.255.255:5568",
            "127.0.0.1:0",
        ] {
            let mut c = Config::new(LO, vec![1], CID);
            c.destination = Destination::Unicast(to.parse().unwrap());
            assert!(
                matches!(Output::new(c), Err(Error::InvalidDestination)),
                "{to}"
            );
        }
        let mut c = Config::new(LO, vec![1], CID);
        c.priority = 201;
        assert!(matches!(
            Output::new(c),
            Err(Error::Encode(sacn::Error::Priority))
        ));
        let mut c = Config::new(LO, vec![1], CID);
        c.source_name = "x".repeat(64);
        assert!(matches!(
            Output::new(c),
            Err(Error::Encode(sacn::Error::SourceName))
        ));
    }

    /// Protocol, universe there, sequence, whether it ends, and the first slot.
    fn read(p: &[u8]) -> (Protocol, u16, u8, bool, u8) {
        match p.len() {
            artnet::PACKET_LENGTH => {
                let universe = u16::from_le_bytes([p[14], p[15]]);
                (Protocol::Artnet, universe, p[12], false, p[18])
            }
            _ => (Protocol::Sacn, universe_of(p), p[111], p[112] != 0, p[126]),
        }
    }

    #[test]
    fn a_universe_goes_where_the_routes_say() {
        use Protocol::{Artnet, Sacn};
        let (node, to_node) = receiver();
        let (other, to_other) = receiver();
        let mut c = Config::new(LO, vec![1], CID);
        c.sequence = 253;
        let mut out = Output::new(c).unwrap();
        let shifted = Route {
            shift: 100,
            ..Route::sacn(Some(to_other))
        };
        let mut routes = Routes {
            all: vec![Route::artnet(to_node), shifted],
            own: BTreeMap::from([(2, vec![])]),
        };
        out.set(&[1, 2], &routes).unwrap();
        out.enable();
        // Art-Net never has number 0.
        for (sacn, art) in [(253, 254), (254, 255), (255, 1), (0, 2)] {
            assert!(out.send_all(&[(1, &[9; 512]), (2, &[8; 512])]).is_empty());
            assert_eq!(read(&recv(&node)), (Artnet, 0, art, false, 9));
            assert_eq!(read(&recv(&other)), (Sacn, 101, sacn, false, 9));
        }

        // What stays goes on. The sACN stream ends, and Art-Net has no end.
        routes.own.insert(1, vec![Route::artnet(to_node)]);
        out.set(&[1], &routes).unwrap();
        for n in 1..=3 {
            assert_eq!(read(&recv(&other)), (Sacn, 101, n, true, 0));
        }
        out.send(1, &[7; 512]).unwrap();
        assert_eq!(read(&recv(&node)).4, 7);

        // Nothing changes if it cannot be used.
        routes.own.insert(1, vec![Route::artnet(to_node); 2]);
        assert!(matches!(out.set(&[1], &routes), Err(Error::Routes(_))));

        // One that cannot be reached does not take the light from the others.
        let far = "192.0.2.1:6454".parse().unwrap();
        routes
            .own
            .insert(1, vec![Route::artnet(far), Route::artnet(to_node)]);
        out.set(&[1], &routes).unwrap();
        assert!(matches!(out.send(1, &[6; 512]), Err(Error::Send(to, _)) if to == far));
        assert_eq!(read(&recv(&node)).4, 6);
        assert!(out.stop().is_empty());
        for rx in [node, other] {
            rx.set_nonblocking(true).unwrap();
            assert!(rx.recv(&mut [0; 700]).is_err());
        }
    }

    #[test]
    fn multicast_loop_is_configurable() {
        let mut c = Config::new(LO, vec![1], CID);
        assert!(Output::new(c.clone()).unwrap().multicast_loop().unwrap());
        c.multicast_loop = false;
        assert!(!Output::new(c).unwrap().multicast_loop().unwrap());
    }

    #[test]
    fn multicast_options_without_sending() {
        let out = Output::new(Config::new(LO, vec![1, 300], CID)).unwrap();
        assert!(!out.is_enabled());
        assert_eq!(out.multicast_interface().unwrap(), LO);
        assert_eq!(out.multicast_ttl().unwrap(), 1);
        assert_eq!(
            out.targets(300)[0].address,
            SocketAddrV4::new(Ipv4Addr::new(239, 255, 1, 44), 5568)
        );
        let mut c = Config::new(LO, vec![1], CID);
        c.ttl = 4;
        assert_eq!(Output::new(c).unwrap().multicast_ttl().unwrap(), 4);
    }

    #[test]
    fn creation_sends_nothing_and_send_needs_enable() {
        let (rx, addr) = receiver();
        rx.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut out = unicast(vec![1], addr);
        assert!(matches!(out.send(1, &[0; 512]), Err(Error::NotEnabled)));
        assert!(rx.recv(&mut [0u8; 1024]).is_err());
        // Dropping a never-enabled output sends nothing either.
        drop(out);
        assert!(rx.recv(&mut [0u8; 1024]).is_err());
    }

    #[test]
    fn nothing_but_the_end_goes_out_after_a_sleep() {
        let rx = UdpSocket::bind((LO, 0)).unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let SocketAddr::V4(to) = rx.local_addr().unwrap() else {
            panic!("not IPv4");
        };
        let mut config = Config::new(LO, vec![1], CID);
        config.destination = Destination::Unicast(to);
        let mut out = Output::new(config).unwrap();
        out.enable();
        // As if it had slept since that moment.
        out.only_while_awake(Some((Moment::now(), Duration::ZERO)));
        std::thread::sleep(Duration::from_millis(2));
        out.send(1, &[1; 512]).unwrap();
        out.only_while_awake(Some((Moment::now(), Duration::from_secs(60))));
        out.send(1, &[2; 512]).unwrap();
        out.only_while_awake(Some((Moment::now(), Duration::ZERO)));
        std::thread::sleep(Duration::from_millis(2));
        out.stop();
        let mut packet = [0; sacn::PACKET_SIZE];
        rx.recv(&mut packet).unwrap();
        assert_eq!((packet[112] & 0x40, packet[126]), (0, 2));
        rx.recv(&mut packet).unwrap();
        assert_eq!(packet[112] & 0x40, 0x40);
    }

    #[test]
    fn sends_with_per_universe_sequence_and_wraps() {
        let (rx, addr) = receiver();
        let mut out = unicast(vec![1, 2], addr);
        out.enable();
        let mut data = [0u8; 512];
        data[0] = 99;
        for i in 0..257u32 {
            out.send(1, &data).unwrap();
            let p = recv(&rx);
            assert_eq!(p.len(), 638);
            assert_eq!(universe_of(&p), 1);
            assert_eq!(p[111], (i % 256) as u8);
            assert_eq!(p[126], 99);
            assert_eq!(p[112], 0);
        }
        out.send(2, &data).unwrap();
        let p = recv(&rx);
        assert_eq!((universe_of(&p), p[111]), (2, 0));
        assert!(matches!(out.send(3, &data), Err(Error::Universe(3))));
        out.enable();
        let _ = out.stop();
    }

    #[test]
    fn failure_on_one_universe_does_not_stop_others() {
        let (rx, addr) = receiver();
        let mut out = unicast(vec![1, 2], addr);
        out.enable();
        let good = [1u8; 512];
        let bad = [1u8; 10];
        let failed = out.send_all(&[(1, &bad), (2, &good)]);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, 1);
        assert_eq!(universe_of(&recv(&rx)), 2);
    }

    #[test]
    fn stop_sends_three_terminations_per_universe() {
        let (rx, addr) = receiver();
        let mut out = unicast(vec![1, 2], addr);
        out.enable();
        assert!(out.stop().is_empty());
        assert!(!out.is_enabled());
        let mut count = [0; 2];
        for _ in 0..6 {
            let p = recv(&rx);
            assert_eq!(p[112] & 0x40, 0x40);
            count[usize::from(universe_of(&p)) - 1] += 1;
        }
        assert_eq!(count, [3, 3]);
        // A second stop sends nothing.
        rx.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        assert!(out.stop().is_empty());
        assert!(rx.recv(&mut [0u8; 1024]).is_err());
    }

    #[test]
    fn drop_of_enabled_output_terminates() {
        let (rx, addr) = receiver();
        let mut out = unicast(vec![5], addr);
        out.enable();
        drop(out);
        for _ in 0..3 {
            let p = recv(&rx);
            assert_eq!((universe_of(&p), p[112] & 0x40), (5, 0x40));
        }
    }
}
