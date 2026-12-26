//! Where the universes of a show go.
//!
//! A universe can go to several places, as sACN or as Art-Net, and it can have
//! another number there. Without an address, sACN is multicast. Art-Net always
//! needs one: nothing is ever broadcast.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{Ipv4Addr, SocketAddrV4};

use serde::{Deserialize, Serialize};

use crate::artnet;
use crate::rig::MAX_UNIVERSE;
use crate::sacn;

pub const SACN_PORT: u16 = 5568;
pub const ARTNET_PORT: u16 = 6454;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Sacn,
    Artnet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub protocol: Protocol,
    /// One receiver, or multicast.
    pub to: Option<SocketAddrV4>,
    /// What to add to the universe to get its number there. Art-Net counts
    /// from 0, so it is -1 for the same universe.
    pub shift: i64,
    /// The address of the same receiver on the second network, if it is
    /// another one. Only used by an output with two network cards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<SocketAddrV4>,
}

/// One place that packets go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Target {
    pub protocol: Protocol,
    pub address: SocketAddrV4,
    /// Its number there.
    pub universe: i64,
    /// See [`Route::second`].
    pub second: Option<SocketAddrV4>,
}

impl Target {
    /// Where it is on the first network, 0, or on the second one, 1.
    pub fn on(&self, network: usize) -> SocketAddrV4 {
        match network {
            0 => self.address,
            _ => self.second.unwrap_or(self.address),
        }
    }
}

/// Whether this is a single receiver.
pub fn is_receiver(to: SocketAddrV4) -> bool {
    let ip = to.ip();
    !(ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || to.port() == 0)
}

impl Route {
    /// To this receiver, or multicast, with the usual numbers.
    pub fn sacn(to: Option<SocketAddrV4>) -> Route {
        Route {
            protocol: Protocol::Sacn,
            to,
            shift: 0,
            second: None,
        }
    }

    pub fn artnet(to: SocketAddrV4) -> Route {
        Route {
            protocol: Protocol::Artnet,
            to: Some(to),
            shift: -1,
            second: None,
        }
    }

    pub fn target(&self, universe: i64) -> Result<Target, String> {
        let number = universe.checked_add(self.shift);
        let number = number.ok_or("the universe is out of range")?;
        let address = match (self.to, self.protocol) {
            (Some(to), _) if !is_receiver(to) => {
                return Err(format!("{to} is not the address of one receiver"));
            }
            (Some(to), _) => to,
            (None, Protocol::Artnet) => return Err("Art-Net needs an address".into()),
            (None, Protocol::Sacn) => {
                let ip = sacn::multicast_address(number).ok();
                let ip = ip.and_then(|ip| ip.parse::<Ipv4Addr>().ok());
                SocketAddrV4::new(ip.unwrap_or(Ipv4Addr::UNSPECIFIED), SACN_PORT)
            }
        };
        if let Some(second) = self.second {
            if self.to.is_none() {
                return Err("multicast has no second address".into());
            }
            if !is_receiver(second) {
                return Err(format!("{second} is not the address of one receiver"));
            }
        }
        let (known, most) = match self.protocol {
            Protocol::Sacn => (sacn::multicast_address(number).is_ok(), "1 to 63999"),
            Protocol::Artnet => (
                artnet::universe_to_port_address(number, 0).is_ok(),
                "0 to 32767",
            ),
        };
        if !known {
            return Err(format!(
                "universe {universe} would be {number} there, and {} has {most}",
                self.protocol
            ));
        }
        Ok(Target {
            protocol: self.protocol,
            address,
            universe: number,
            second: self.second,
        })
    }

    /// For the universes `from` to `to`.
    pub fn describe(&self, from: i64, to: i64) -> String {
        let usual = match self.protocol {
            Protocol::Sacn => SACN_PORT,
            Protocol::Artnet => ARTNET_PORT,
        };
        let mut out = match self.to {
            None => format!("{} multicast", self.protocol),
            Some(to) if to.port() == usual => format!("{} to {}", self.protocol, to.ip()),
            Some(to) => format!("{} to {to}", self.protocol),
        };
        match self.second {
            None => {}
            Some(to) if to.port() == usual => out += &format!(" (second network {})", to.ip()),
            Some(to) => out += &format!(" (second network {to})"),
        }
        // Always for Art-Net, since it counts in another way.
        if self.shift != 0 || self.protocol == Protocol::Artnet {
            let there = |u: i64| u.saturating_add(self.shift);
            out += &match from == to {
                true => format!(", universe {} there", there(from)),
                false => format!(", universes {} to {} there", there(from), there(to)),
            };
        }
        out
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Protocol::Sacn => "sACN",
            Protocol::Artnet => "Art-Net",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routes {
    /// For universes without their own.
    pub all: Vec<Route>,
    /// By universe. An empty one is not sent.
    #[serde(default)]
    pub own: BTreeMap<i64, Vec<Route>>,
}

/// Everything as sACN multicast.
impl Default for Routes {
    fn default() -> Routes {
        Routes {
            all: vec![Route::sacn(None)],
            own: BTreeMap::new(),
        }
    }
}

impl Routes {
    pub fn of(&self, universe: i64) -> &[Route] {
        self.own.get(&universe).unwrap_or(&self.all)
    }

    /// Where each universe goes. Two that would meet are refused, since a
    /// receiver would jump between them.
    pub fn targets(&self, universes: &[i64]) -> Result<BTreeMap<i64, Vec<Target>>, String> {
        // On each of the two networks.
        let mut taken: BTreeMap<(usize, Protocol, SocketAddrV4, i64), i64> = BTreeMap::new();
        let mut out = BTreeMap::new();
        for &universe in universes.iter().collect::<BTreeSet<_>>() {
            if !(1..=MAX_UNIVERSE as i64).contains(&universe) {
                return Err(format!("universes go from 1 to {MAX_UNIVERSE}"));
            }
            let mut targets = Vec::new();
            for route in self.of(universe) {
                let target = route.target(universe)?;
                for network in 0..2 {
                    let place = (
                        network,
                        target.protocol,
                        target.on(network),
                        target.universe,
                    );
                    if let Some(other) = taken.insert(place, universe) {
                        let what = route.describe(universe, universe);
                        return Err(match other == universe {
                            true => format!("universe {universe} already goes to {what}"),
                            false => {
                                format!("universes {other} and {universe} would both go to {what}")
                            }
                        });
                    }
                }
                targets.push(target);
            }
            out.insert(universe, targets);
        }
        Ok(out)
    }

    /// Neighbours that go to the same places together: the first, the last and
    /// where. Universes that have their own places are there even if they are
    /// not in `universes`.
    pub fn describe(&self, universes: &[i64]) -> Vec<(i64, i64, Vec<String>)> {
        let all: BTreeSet<i64> = universes.iter().chain(self.own.keys()).copied().collect();
        let mut runs: Vec<(i64, i64)> = Vec::new();
        for universe in all {
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == universe && self.of(*last) == self.of(universe) => {
                    *last = universe;
                }
                _ => runs.push((universe, universe)),
            }
        }
        let told = |(from, to)| {
            let routes = self.of(from).iter();
            (from, to, routes.map(|r| r.describe(from, to)).collect())
        };
        runs.into_iter().map(told).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 5), ARTNET_PORT);

    #[test]
    fn universes_get_their_numbers() {
        let t = Route::artnet(NODE).target(1).unwrap();
        assert_eq!((t.address, t.universe), (NODE, 0));
        assert_eq!(Route::artnet(NODE).target(32_768).unwrap().universe, 32_767);
        assert!(Route::artnet(NODE).target(32_769).is_err());
        let sacn = |shift| Route {
            shift,
            ..Route::sacn(None)
        };
        let t = sacn(299).target(1).unwrap();
        assert_eq!(t.address, "239.255.1.44:5568".parse().unwrap());
        assert!(sacn(-1).target(1).is_err());
        assert!(sacn(i64::MAX).target(1).is_err());
    }

    #[test]
    fn only_single_receivers() {
        for to in [
            "0.0.0.0:1",
            "239.255.0.1:1",
            "255.255.255.255:1",
            "10.0.0.1:0",
        ] {
            assert!(
                Route::artnet(to.parse().unwrap()).target(1).is_err(),
                "{to}"
            );
        }
        let none = Route {
            to: None,
            ..Route::artnet(NODE)
        };
        assert!(none.target(1).is_err());
    }

    #[test]
    fn two_universes_must_not_meet() {
        let mut routes = Routes::default();
        assert_eq!(routes.targets(&[1, 2]).unwrap().len(), 2);
        let onto = Route {
            shift: 1,
            ..Route::sacn(None)
        };
        routes.own.insert(1, vec![onto]);
        assert!(routes.targets(&[1]).is_ok());
        assert!(routes.targets(&[1, 2]).unwrap_err().contains("1 and 2"));
        routes.own.insert(1, vec![Route::sacn(None); 2]);
        assert!(routes.targets(&[1]).unwrap_err().contains("already"));
        assert!(routes.targets(&[0]).is_err());
    }

    #[test]
    fn neighbours_are_told_together() {
        let mut routes = Routes::default();
        for u in [3, 4, 9] {
            routes.own.insert(u, vec![Route::artnet(NODE)]);
        }
        routes.own.insert(5, vec![]);
        let told = routes.describe(&[1, 2, 3, 4, 5]);
        let art = |numbers: &str| vec![format!("Art-Net to 10.0.0.5, {numbers} there")];
        assert_eq!(
            told,
            [
                (1, 2, vec!["sACN multicast".to_string()]),
                (3, 4, art("universes 2 to 3")),
                (5, 5, vec![]),
                (9, 9, art("universe 8")),
            ]
        );
        let text = serde_json::to_string(&routes).unwrap();
        assert_eq!(serde_json::from_str::<Routes>(&text).unwrap(), routes);
    }
}
