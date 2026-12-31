//! Preview output on the desk before changing anything in the engine.
use lumora_engine::card;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

pub fn cards() -> String {
    let mut list = card::addresses();
    list.sort();
    list.dedup();
    if list.is_empty() {
        return "No active IPv4 network cards".into();
    }
    list.iter()
        .map(|(name, ip)| format!("{name} {ip}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Off,
    On(Ipv4Addr, Option<Ipv4Addr>),
}

impl Change {
    pub fn parse(words: &str) -> Result<Self, String> {
        let address = |s: &str| s.parse().map_err(|_| format!("{s} is not an IPv4 address"));
        match words.split_whitespace().collect::<Vec<_>>()[..] {
            ["off"] => Ok(Self::Off),
            [a] => Ok(Self::On(address(a)?, None)),
            [a, b] => Ok(Self::On(address(a)?, Some(address(b)?))),
            _ => Err("Use send ADDRESS [ADDRESS] or send off".into()),
        }
    }

    pub fn preview(
        &self,
        universes: &[i64],
        outputs: &str,
        available: &[(String, Ipv4Addr)],
    ) -> Result<String, String> {
        let Self::On(first, second) = self else {
            return Ok("Stop sending".into());
        };
        let name = |a: &Ipv4Addr| {
            available
                .iter()
                .find(|(_, ip)| ip == a)
                .map(|(n, _)| n.as_str())
                .ok_or_else(|| {
                    format!("Network card {a} is unavailable. Use cards to list active addresses.")
                })
        };
        let one = name(first)?;
        let mut via = format!("{one} {first}");
        if let Some(b) = second {
            let two = name(b)?;
            if first == b || one == two {
                return Err("Choose two different network cards".into());
            }
            via.push_str(&format!(" and {two} {b}"));
        }
        if universes.is_empty() {
            return Err("There are no patched universes to send".into());
        }
        Ok(format!(
            "Send universes {universes:?} through {via}\n{outputs}"
        ))
    }
}

// A different operator, a new show or a changed patch needs a fresh preview.
#[derive(Default)]
pub struct Confirmation(Option<(String, u64, String, Change, Instant)>);

impl Confirmation {
    pub fn ask(&mut self, who: String, opened: u64, summary: String, change: Change) -> String {
        let text = format!("{summary}\nType yes within 30 seconds to confirm.");
        self.0 = Some((who, opened, summary, change, Instant::now()));
        text
    }

    pub fn confirm(
        &mut self,
        who: &str,
        opened: u64,
        preview: impl FnOnce(&Change) -> Result<String, String>,
    ) -> Result<Change, String> {
        let (owner, show, summary, change, at) = self.0.take().ok_or("Ask to send first")?;
        if who != owner
            || show != opened
            || at.elapsed() > Duration::from_secs(30)
            || summary != preview(&change)?
        {
            return Err(
                "The output or operator changed, or the request expired. Ask to send again.".into(),
            );
        }
        Ok(change)
    }
}
