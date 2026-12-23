//! How long frames take for big rigs. Nothing is sent, except with a number of
//! universes and `send`, which sends to a socket of its own on 127.0.0.1.
//!
//! cargo run --release -p lumora-engine --example bench -- 100 [send]

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Instant;

use lumora_engine::cues::CueList;
use lumora_engine::effects::Param;
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::output::{Config, Destination, Output};
use lumora_engine::profile::{Profile, Transition};
use lumora_engine::rig::{Types, Unit, Units};
use lumora_engine::stage::Stage;
use lumora_engine::wire::{Do, Edit, ListEdit, Patched, MAIN};

type Fail = Box<dyn std::error::Error>;
const FRAME_US: i64 = 25_000;

fn main() -> Result<(), Fail> {
    let mut args = std::env::args().skip(1);
    let universes = args.next().map_or(Ok(100), |n| n.parse::<u64>())?;
    let send = args.next().as_deref() == Some("send");
    for (name, text) in [
        (
            "moving heads",
            include_str!("../../profiles/robe-iforte-ltx-mode-1.json"),
        ),
        (
            "LED bars",
            include_str!("../../profiles/generic-bar-12-rgb.json"),
        ),
    ] {
        run(name, &Profile::loads(text)?, universes, send)?;
    }
    Ok(())
}

fn run(name: &str, profile: &Profile, universes: u64, send: bool) -> Result<(), Fail> {
    let each = 512 / profile.channels();
    let unit = |i: u64| Unit {
        fixture: format!("unit-{i:05}"),
        kind: "t".into(),
        universe: i / each + 1,
        address: i % each * profile.channels() + 1,
        more: Vec::new(),
    };
    let units: Units = (0..universes * each).map(|i| (i + 1, unit(i))).collect();
    let attributes = profile.attributes();
    let settable = attributes
        .iter()
        .filter(|a| a.transition != Transition::Locked);
    let names: Vec<&str> = settable.map(|a| a.name.as_str()).collect();
    let moving = |name: &str| {
        let fades = profile.transition(name) == Some(Transition::Fade);
        fades
            && ["dimmer", "pan", "tilt", "cyan"]
                .iter()
                .any(|m| name.starts_with(m))
    };
    // Everything set, everything else, and effects.
    let mut cues = CueList::new();
    for (id, level) in [("1", 10_000), ("2", 50_000), ("3", 50_000), ("4", 20_000)] {
        let mut set: Vec<(String, String, Option<i64>)> = Vec::new();
        // The last one changes only one unit.
        let few = if id == "4" { 1 } else { units.len() };
        for unit in units.values().take(few) {
            for name in &names {
                set.push((unit.fixture.clone(), name.to_string(), Some(level)));
                if id == "3" && moving(name) {
                    for (param, v) in [(Param::Amount, 40_000), (Param::Speed, 3_000)] {
                        set.push((unit.fixture.clone(), param.of(name), Some(v)));
                    }
                }
            }
        }
        let set: Vec<(&str, &str, Option<i64>)> =
            set.iter().map(|(u, a, v)| (&**u, &**a, *v)).collect();
        cues.add_cue(id, id, &set)?;
        let fade = FadeSettings {
            delay_us: 0,
            up_us: 1_000_000,
            down_us: 1_000_000,
            curve: Curve::Linear,
        };
        cues.set_timing(id, Some(fade))?;
        cues.set_mib(id, true)?;
    }
    let count = units.len();
    let mut stage = Stage::new()?;
    if send {
        let to = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        let mut config = Config::new(Ipv4Addr::LOCALHOST, vec![1], [1; 16]);
        if let SocketAddr::V4(to) = to.local_addr()? {
            config.destination = Destination::Unicast(to);
        }
        std::thread::spawn(move || {
            let mut packet = [0; 700];
            while to.recv(&mut packet).is_ok() {}
        });
        let mut output = Output::new(config)?;
        output.enable();
        stage.attach(output)?;
    }
    let edit = Edit {
        whole: true,
        patch: Some(Patched {
            units,
            types: Types::from([("t".to_string(), profile.clone())]),
        }),
        lists: vec![ListEdit {
            number: MAIN,
            cues,
            priority: 5,
            ..ListEdit::default()
        }],
        ..Edit::default()
    };
    println!(
        "{name}: {universes} universes, {count} units, {} values",
        count * names.len()
    );
    let start = Instant::now();
    stage.act(Do::Edit(Box::new(edit)), 0)?;
    println!("  load              {:7.1} ms", ms(start));
    let mut now = 0;
    for (what, cue, frames) in [
        ("first cue", "1", 60),
        ("fading", "2", 35),
        ("still", "2", 40),
        ("effects", "3", 60),
        ("one unit", "4", 40),
    ] {
        if what != "still" {
            let start = Instant::now();
            stage.act(Do::Goto(cue.into()), now)?;
            println!("  go                {:7.1} ms", ms(start));
        }
        let mut times = Vec::new();
        for _ in 0..frames {
            now += FRAME_US;
            let start = Instant::now();
            stage.tick(now)?;
            times.push(ms(start));
        }
        times.sort_by(f64::total_cmp);
        let middle = times[times.len() / 2];
        let most = times[times.len() - 1];
        println!("  {what:17} {middle:7.1} ms a frame, at most {most:.1}");
    }
    Ok(())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}
