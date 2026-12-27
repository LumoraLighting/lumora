//! One of the two network cards of an [`crate::output::Output`] that sends on
//! two networks.
//!
//! Each has a socket and a thread of its own, so that a card that fails, is slow
//! or is missing never delays or stops the other one, or the frames. The packets
//! are made where the frames are, so both cards get the same ones.
//!
//! A card that is missing is looked for once a second. What could not be sent
//! then is not sent later.

use crate::awake::Moment;
use crate::sacn;
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How often a card is looked at.
const RETRY: Duration = Duration::from_secs(1);
/// A frame that has waited longer than this is not light any more.
const OLD: Duration = Duration::from_millis(500);
/// More packets than this do not wait for a card. A stream that ends waits
/// all the same.
const MOST_WAITING: usize = 4096;

/// A socket that is bound to the address of a card, and sends multicast there.
pub(crate) fn socket(interface: Ipv4Addr, ttl: u32, multicast_loop: bool) -> io::Result<Socket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Port 0: the OS picks a free source port. Binding to the interface
    // address fails if the address does not belong to this host.
    socket.bind(&SockAddr::from(SocketAddrV4::new(interface, 0)))?;
    socket.set_multicast_if_v4(&interface)?;
    socket.set_multicast_ttl_v4(ttl)?;
    socket.set_multicast_loop_v4(multicast_loop)?;
    Ok(socket)
}

/// The IPv4 addresses of the network cards that are up, by the name of the
/// card, for a person to choose one for [`listen`]. Empty where they cannot be
/// listed, which is on other systems than Linux and macOS.
pub fn addresses() -> Vec<(String, Ipv4Addr)> {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        use nix::net::if_::InterfaceFlags;

        let up = InterfaceFlags::IFF_UP | InterfaceFlags::IFF_RUNNING;
        let all = nix::ifaddrs::getifaddrs().into_iter().flatten();
        let found = all.filter(|i| i.flags.contains(up)).filter_map(|i| {
            let address = i.address.as_ref()?.as_sockaddr_in()?.ip();
            Some((i.interface_name, address))
        });
        found.collect()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    Vec::new()
}

/// Which socket of [`listen`] hears the card with this address: addresses
/// with the same number are heard by one. On Linux and macOS it is the number
/// of the device, as a socket tied to it takes all that comes to the card, and
/// a second one cannot have the port. Elsewhere each address has its own.
pub fn device_number(interface: Ipv4Addr) -> io::Result<u32> {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    return Ok(device(interface)?.1);
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    return Ok(u32::from(interface));
}

/// A socket that takes what comes to `port` by the card with the address
/// `interface`, also what is broadcast there, and nothing from other cards.
///
/// On Linux and macOS it is bound to all addresses and tied to the device of
/// the card, as one bound to the address of the card would get no broadcast.
/// Elsewhere it is bound to the address, and Windows then gives it the
/// broadcasts of that card too. The port is not shared, so this fails if
/// another program has it.
///
/// `alone` says that the caller has no other socket on this port. Windows lets
/// an address be bound beside a program that has the port on all addresses, so
/// there it is then first tried whether all of the port is free.
pub fn listen(interface: Ipv4Addr, port: u16, alone: bool) -> io::Result<UdpSocket> {
    let found = device(interface)?;
    let new = || -> io::Result<Socket> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        #[cfg(windows)]
        socket.set_exclusive_address(true)?;
        Ok(socket)
    };
    #[cfg(windows)]
    if alone {
        let all = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
        new()?.bind(&SockAddr::from(all))?;
    }
    #[cfg(not(windows))]
    let _ = alone;
    let socket = new()?;
    // Before it is bound, so that nothing from another card gets in between.
    tie(&socket, &found).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => io::Error::other("the system does not let Lumora tie a socket to a network card. It needs Linux 5.7 or newer, or the right CAP_NET_RAW for lumora-play"),
        _ => e,
    })?;
    let at = match cfg!(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos"
    )) {
        true => Ipv4Addr::UNSPECIFIED,
        false => interface,
    };
    socket.bind(&SockAddr::from(SocketAddrV4::new(at, port)))?;
    Ok(socket.into())
}

/// The name and number of the device that has this address.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
type Device = (String, u32);
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
#[derive(PartialEq)]
struct Device;

/// Fails if no card has the address, or it is down or without a cable.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
fn device(address: Ipv4Addr) -> io::Result<Device> {
    use nix::net::if_::{if_nametoindex, InterfaceFlags};

    let all: Vec<_> = nix::ifaddrs::getifaddrs()?.collect();
    let ip = |a: &Option<nix::sys::socket::SockaddrStorage>| {
        a.as_ref().and_then(|a| a.as_sockaddr_in()).map(|a| a.ip())
    };
    let exact = all.iter().find(|i| ip(&i.address) == Some(address));
    // All of 127.0.0.0/8 is on the loopback, which only tells of one of them.
    let found = exact.or_else(|| {
        all.iter().find(|i| {
            let both = ip(&i.address).zip(ip(&i.netmask));
            address.is_loopback()
                && i.flags.contains(InterfaceFlags::IFF_LOOPBACK)
                && both.is_some_and(|(own, mask)| {
                    u32::from(own) & u32::from(mask) == u32::from(address) & u32::from(mask)
                })
        })
    });
    let found = found.ok_or_else(|| io::Error::other("no network card has this address"))?;
    let up = InterfaceFlags::IFF_UP | InterfaceFlags::IFF_RUNNING;
    if !found.flags.contains(up) {
        return Err(io::Error::other("it is down, or no cable is plugged in"));
    }
    // A second address of a card can have a name such as eth0:1.
    let name = found.interface_name.split(':').next().unwrap_or_default();
    Ok((name.to_string(), if_nametoindex(name)?))
}

/// Here the system sends from an address only by the card that has it, which
/// Windows does unless it is set up to do otherwise.
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn device(_: Ipv4Addr) -> io::Result<Device> {
    Ok(Device)
}

/// So that nothing leaves by another card, whatever the routing table says.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn tie(socket: &Socket, (name, _): &Device) -> io::Result<()> {
    socket
        .bind_device(Some(name.as_bytes()))
        .map_err(cannot_tie)
}

/// Linux before 5.7 lets only those with `CAP_NET_RAW` tie a socket to a card.
/// Without that, what is sent to one receiver could leave by any card, so two
/// networks are refused.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn cannot_tie(e: io::Error) -> io::Error {
    if e.kind() != io::ErrorKind::PermissionDenied {
        return e;
    }
    let why = format!("the system does not let Lumora tie a socket to a network card ({e}), so packets could leave by a card that was not chosen. Two networks need Linux 5.7 or newer, or the right CAP_NET_RAW for lumora-play");
    io::Error::new(e.kind(), why)
}

/// Whether this system lets a socket be tied to a card.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn may_tie() -> io::Result<()> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    match socket.bind_device(Some(b"lo")).map_err(cannot_tie) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(e),
        _ => Ok(()),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(crate) fn may_tie() -> io::Result<()> {
    Ok(())
}

/// The number of the card, where it can be told. Not on Windows.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
fn number(address: Ipv4Addr) -> Option<u32> {
    device(address).ok().map(|(_, number)| number)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn number(_: Ipv4Addr) -> Option<u32> {
    None
}

/// Whether the two addresses are on one card, by what `number` says of them.
/// Those of the loopback are taken for two, so that all can be tried there.
fn one_card(a: Ipv4Addr, b: Ipv4Addr, number: impl Fn(Ipv4Addr) -> Option<u32>) -> bool {
    if a.is_loopback() && b.is_loopback() {
        return false;
    }
    number(a).is_some_and(|n| number(b) == Some(n))
}

pub(crate) fn same_card(a: Ipv4Addr, b: Ipv4Addr) -> bool {
    one_card(a, b, number)
}

#[cfg(target_os = "macos")]
fn tie(socket: &Socket, (_, index): &Device) -> io::Result<()> {
    socket.bind_device_by_index_v4(std::num::NonZeroU32::new(*index))
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn tie(_: &Socket, _: &Device) -> io::Result<()> {
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup {
    pub interface: Ipv4Addr,
    /// The address on the other card.
    pub other: Ipv4Addr,
    pub ttl: u32,
    pub multicast_loop: bool,
}

impl Setup {
    fn open(&self) -> io::Result<(Socket, Device)> {
        let found = device(self.interface)?;
        // Also for one that is found later.
        if same_card(self.interface, self.other) {
            let why = format!("it is on the same network card as {}", self.other);
            return Err(io::Error::other(why));
        }
        let socket = socket(self.interface, self.ttl, self.multicast_loop)?;
        tie(&socket, &found)?;
        // So that the thread gets to look at the card also when it is stuck.
        socket.set_write_timeout(Some(RETRY))?;
        Ok((socket, found))
    }
}

/// What is wrong with a card.
#[derive(Debug, Default)]
struct Trouble {
    missing: Option<String>,
    slow: bool,
    send: Option<String>,
    /// Since when nothing has got out, while packets could not be sent.
    failing: Option<Moment>,
}

/// After so long without a packet that got out, a card that cannot send does
/// not work. One that only fails to reach some receiver gets others out.
const DEAD: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Shared {
    waiting: AtomicUsize,
    /// Goes up when what waits is not to be sent.
    epoch: AtomicU64,
    /// For tests: as if the card were taken away.
    pulled: AtomicBool,
    dropped: AtomicBool,
    trouble: Mutex<Trouble>,
    /// For tests: the thread does not send while this is held.
    #[cfg(test)]
    stuck: Mutex<()>,
}

impl Shared {
    /// No thread panics while it has it.
    fn trouble(&self) -> MutexGuard<'_, Trouble> {
        self.trouble.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn drop_one(&self) {
        self.dropped.store(true, Ordering::SeqCst);
        self.trouble().slow = true;
    }
}

struct Packet {
    bytes: [u8; sacn::PACKET_SIZE],
    length: usize,
    to: SocketAddrV4,
    made: Moment,
    epoch: u64,
    /// It ends a stream, so it goes however late it is.
    ends: bool,
}

enum Job {
    Send(Box<Packet>),
    /// Answered when all before it is done.
    Flush(Sender<()>),
}

pub(crate) struct Card {
    pub interface: Ipv4Addr,
    jobs: Sender<Job>,
    shared: Arc<Shared>,
}

impl Card {
    /// Also for a card that is missing, which is then looked for. The second
    /// value says why it is.
    pub fn start(setup: Setup) -> (Card, Result<(), String>) {
        let shared = Arc::new(Shared::default());
        let (socket, found) = match setup.open() {
            Ok(open) => (Some(open), Ok(())),
            Err(e) => (None, Err(e.to_string())),
        };
        shared.trouble().missing = found.clone().err();
        let (jobs, rx) = mpsc::channel();
        let worker = Worker {
            setup,
            socket,
            shared: shared.clone(),
            failed: false,
            failing: false,
        };
        std::thread::spawn(move || worker.run(rx));
        let card = Card {
            interface: setup.interface,
            jobs,
            shared,
        };
        (card, found)
    }

    /// Does not wait. `bytes` is at most a sACN packet.
    pub fn send(&self, bytes: &[u8], to: SocketAddrV4, ends: bool) {
        if !ends && self.shared.waiting.load(Ordering::SeqCst) >= MOST_WAITING {
            return self.shared.drop_one();
        }
        let mut packet = Box::new(Packet {
            bytes: [0; sacn::PACKET_SIZE],
            length: bytes.len(),
            to,
            made: Moment::now(),
            epoch: self.shared.epoch.load(Ordering::SeqCst),
            ends,
        });
        packet.bytes[..bytes.len()].copy_from_slice(bytes);
        self.shared.waiting.fetch_add(1, Ordering::SeqCst);
        let _ = self.jobs.send(Job::Send(packet));
    }

    /// Do not send the frames that wait.
    pub fn discard(&self) {
        self.shared.epoch.fetch_add(1, Ordering::SeqCst);
    }

    /// Answers when all that waits now is done.
    pub fn flush(&self) -> Receiver<()> {
        let (done, rx) = mpsc::channel();
        let _ = self.jobs.send(Job::Flush(done));
        rx
    }

    pub fn pull(&self, gone: bool) {
        self.shared.pulled.store(gone, Ordering::SeqCst);
    }

    /// [`Card::trouble`], if the card itself does not work: it is missing, too
    /// slow or gets nothing out. Not if only some receiver cannot be reached.
    pub fn broken(&self, option: &str) -> Option<String> {
        let broken = {
            let trouble = self.shared.trouble();
            let dead = trouble
                .failing
                .as_ref()
                .is_some_and(|at| at.elapsed() >= DEAD);
            trouble.missing.is_some() || trouble.slow || dead
        };
        broken.then(|| self.trouble(option)).flatten()
    }

    /// What is wrong, in words that stay the same for as long as it is.
    pub fn trouble(&self, option: &str) -> Option<String> {
        let trouble = self.shared.trouble();
        let what = if let Some(why) = &trouble.missing {
            format!("IS MISSING: {why}. Nothing goes out by it, and it is tried again every second")
        } else if let Some(why) = &trouble.send {
            format!("FAILS: {why}")
        } else if trouble.slow {
            "IS TOO SLOW: packets for it are dropped".to_string()
        } else {
            return None;
        };
        let interface = self.interface;
        Some(format!("NETWORK CARD {interface} ({option}) {what}"))
    }
}

struct Worker {
    setup: Setup,
    socket: Option<(Socket, Device)>,
    shared: Arc<Shared>,
    /// Whether a packet could not be sent since the last look.
    failed: bool,
    /// Whether the last packet could not be sent.
    failing: bool,
}

impl Worker {
    fn run(mut self, jobs: Receiver<Job>) {
        let mut next = Instant::now() + RETRY;
        loop {
            let job = jobs.recv_timeout(next.saturating_duration_since(Instant::now()));
            if Instant::now() >= next {
                self.look();
                next = Instant::now() + RETRY;
            }
            match job {
                Ok(Job::Send(packet)) => {
                    self.send(&packet);
                    self.shared.waiting.fetch_sub(1, Ordering::SeqCst);
                }
                Ok(Job::Flush(done)) => {
                    let _ = done.send(());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn missing(&mut self, why: String) {
        self.socket = None;
        self.shared.trouble().missing = Some(why);
    }

    /// See whether the card is there, and open it if it is back.
    fn look(&mut self) {
        let failed = std::mem::take(&mut self.failed);
        let dropped = self.shared.dropped.swap(false, Ordering::SeqCst);
        {
            let mut trouble = self.shared.trouble();
            trouble.slow = dropped;
            if !failed {
                trouble.send = None;
                trouble.failing = None;
            }
        }
        if self.shared.pulled.load(Ordering::SeqCst) {
            return self.missing("it was taken away".into());
        }
        if let Some((_, old)) = &self.socket {
            match device(self.setup.interface) {
                Ok(now) if now == *old => return,
                Ok(_) => self.socket = None,
                Err(e) => return self.missing(e.to_string()),
            }
        }
        match self.setup.open() {
            Ok(open) => {
                self.socket = Some(open);
                self.shared.trouble().missing = None;
            }
            Err(e) => self.missing(e.to_string()),
        }
    }

    fn send(&mut self, packet: &Packet) {
        #[cfg(test)]
        drop(self.shared.stuck.lock());
        if self.shared.pulled.load(Ordering::SeqCst) {
            return self.missing("it was taken away".into());
        }
        let current = packet.epoch == self.shared.epoch.load(Ordering::SeqCst);
        if !packet.ends {
            if !current {
                return;
            }
            if packet.made.elapsed() > OLD {
                return self.shared.drop_one();
            }
        } else if self.socket.is_none() {
            // It may just be back.
            self.look();
        }
        let Some((socket, _)) = &self.socket else {
            return;
        };
        let to = packet.to;
        let sent = match reachable(self.setup.interface, to) {
            Ok(()) => socket.send_to(&packet.bytes[..packet.length], &SockAddr::from(to)),
            Err(e) => Err(e),
        };
        match sent {
            Ok(_) => {
                if std::mem::take(&mut self.failing) {
                    self.shared.trouble().failing = None;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.shared.drop_one(),
            Err(e) => {
                self.failed = true;
                // The first one stays, so that the words do not jump.
                let why = format!("cannot send to {to}: {e}");
                self.failing = true;
                let mut trouble = self.shared.trouble();
                trouble.failing.get_or_insert_with(Moment::now);
                trouble.send.get_or_insert(why);
            }
        }
    }
}

/// The system may take a packet from the loopback to elsewhere and lose it,
/// which nobody would find.
pub(crate) fn reachable(interface: Ipv4Addr, to: SocketAddrV4) -> io::Result<()> {
    if interface.is_loopback() && !to.ip().is_loopback() && !to.ip().is_multicast() {
        return Err(io::Error::other(
            "with --interface 127.0.0.1, only programs on this computer can be reached",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;

    fn setup(last: u8) -> Setup {
        Setup {
            interface: Ipv4Addr::new(127, 0, 0, last),
            other: Ipv4Addr::new(127, 0, 0, 3 - last),
            ttl: 1,
            multicast_loop: true,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_listener_is_tied_to_the_device_of_its_card() {
        let socket = listen(Ipv4Addr::LOCALHOST, 0, true).unwrap();
        let socket = Socket::from(socket);
        assert_eq!(socket.device().unwrap(), Some(b"lo".to_vec()));
        let number = |last| device_number(Ipv4Addr::new(127, 0, 0, last)).unwrap();
        assert_eq!(number(1), number(2));
        assert!(listen(Ipv4Addr::new(192, 0, 2, 1), 0, true).is_err());
    }

    #[test]
    #[cfg_attr(
        target_os = "macos",
        ignore = "needs: sudo ifconfig lo0 alias 127.0.0.2"
    )]
    fn multicast_leaves_by_the_card_of_the_socket() {
        for last in [1, 2] {
            let (socket, _device) = setup(last).open().unwrap();
            assert_eq!(socket.multicast_if_v4().unwrap(), setup(last).interface);
            #[cfg(target_os = "linux")]
            assert_eq!(socket.device().unwrap(), Some(_device.0.into_bytes()));
        }
    }

    #[test]
    fn two_addresses_of_one_card_are_told() {
        let [a, b, c] = [1, 2, 3].map(|n| Ipv4Addr::new(10, 0, 0, n));
        let number = |address: Ipv4Addr| match address.octets()[3] {
            1 | 2 => Some(4),
            3 => Some(5),
            _ => None,
        };
        assert!(one_card(a, b, number));
        assert!(!one_card(a, c, number));
        // A missing one is on none.
        let none = Ipv4Addr::new(10, 0, 0, 9);
        assert!(!one_card(none, none, number));
        let loopback = [Ipv4Addr::LOCALHOST, Ipv4Addr::new(127, 0, 0, 2)];
        assert!(!one_card(loopback[0], loopback[1], |_| Some(1)));
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_system_that_cannot_tie_is_told_what_is_needed() {
        let why = cannot_tie(io::ErrorKind::PermissionDenied.into()).to_string();
        assert!(
            why.contains("Linux 5.7") && why.contains("CAP_NET_RAW"),
            "{why}"
        );
        let other = cannot_tie(io::ErrorKind::NotFound.into());
        assert!(!other.to_string().contains("CAP_NET_RAW"), "{other}");
    }

    #[test]
    fn a_stuck_card_holds_up_nothing_and_is_named() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_nonblocking(true).unwrap();
        let std::net::SocketAddr::V4(to) = rx.local_addr().unwrap() else {
            unreachable!()
        };
        let (card, found) = Card::start(setup(1));
        found.unwrap();
        let held = card.shared.clone();
        let stuck = held.stuck.lock().unwrap();
        for _ in 0..MOST_WAITING + 10 {
            card.send(&[1; 8], to, false);
        }
        let why = card.trouble("--second").unwrap();
        assert!(why.contains("127.0.0.1 (--second) IS TOO SLOW"), "{why}");
        // What waited is not sent after all, and the end of a stream is.
        card.discard();
        card.send(&[2; 8], to, true);
        let done = card.flush();
        drop(stuck);
        done.recv_timeout(Duration::from_secs(30)).unwrap();
        let mut packet = [0; 8];
        // At most the one that the thread had taken before it got stuck.
        let mut got = Vec::new();
        rx.set_nonblocking(false).unwrap();
        rx.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        while got.last() != Some(&2) {
            rx.recv(&mut packet).unwrap();
            got.push(packet[0]);
        }
        assert!(got.len() <= 2, "{got:?}");
    }
}
