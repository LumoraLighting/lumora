//! What a client says to the engine and what it answers.
//!
//! One JSON value per line over a TCP connection on this computer. The first
//! line from the client is a [`Hello`] and the answer a [`Welcome`]. After that
//! every [`Request`] gets one answer, `{"Ok": Answer}` or `{"Err": "why"}`, in
//! order.
//!
//! The engine keeps the time, so nothing here says when something is to happen:
//! it happens on arrival. Change [`VERSION`] when a client or an engine from
//! before the change would misunderstand something.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cues::CueList;
use crate::fade::FadeSettings;
use crate::profile::{Profile, Values};
use crate::rig::{Types, Units};

pub const VERSION: u32 = 1;

/// How an engine is started: this, as one line on its standard input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Which show this is for, so that another one is not mixed up with it.
    pub show: String,
    pub rate: u32,
    /// Without it, nothing is sent.
    pub send: Option<Send>,
    /// Where to say how to reach this engine. With it, the engine goes on
    /// without its client until someone stops it. Otherwise it ends with it.
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Send {
    pub interface: Ipv4Addr,
    /// One receiver instead of multicast.
    pub to: Option<SocketAddrV4>,
}

impl std::fmt::Display for Send {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "from {} to ", self.interface)?;
        match self.to {
            Some(to) => to.fmt(f),
            None => f.write_str("multicast"),
        }
    }
}

/// How to reach a running engine. Whoever can read it can control the lights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub port: u16,
    pub key: String,
    pub pid: u32,
}

/// `lumora`, `key` and `stop` must mean the same in every version, so that an
/// engine from another one can be stopped.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    /// [`VERSION`]
    pub lumora: u32,
    pub key: String,
    /// End the engine, and nothing else.
    #[serde(default)]
    pub stop: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub show: String,
    pub send: Option<Send>,
    /// Whether it already has a show from an earlier client.
    pub loaded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Ask(Ask),
    Do(Do),
}

/// Questions change nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ask {
    /// [`Answer::Look`]
    Look,
    /// [`Answer::Values`]
    Values,
    /// The effects that cues are running, see `Playback::effect_targets`.
    Targets,
    /// [`Answer::Unit`]
    Unit(String),
    /// Values from [`Edit::values`], for a client that takes over.
    Programmer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Do {
    Go,
    Back,
    /// A cue by its id.
    Goto(String),
    Release,
    /// Pause, or go on.
    Pause,
    /// A tap on the beat.
    Tap,
    /// This is the first beat.
    One,
    /// Hundredths of a beat per minute.
    Tempo(u16),
    /// On, off or the other one.
    Blackout(Option<bool>),
    /// 65535 is full.
    Master(u16),
    Edit(Box<Edit>),
    /// End the streams and the engine.
    Stop,
}

/// What to play. Only what has changed, unless it is `whole`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Forget the cues and values from before.
    pub whole: bool,
    pub patch: Option<Patched>,
    /// New cues, and cues that have changed.
    pub cues: CueList,
    pub cues_gone: Vec<String>,
    /// Unit, attribute and value. They override the cues.
    pub values: Vec<(String, String, u16)>,
    pub values_gone: Vec<(String, String)>,
    /// For release, and for cues without their own.
    pub fade: Option<FadeSettings>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Patched {
    pub units: Units,
    /// The types of these units.
    pub types: Types,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    Done,
    /// What now holds the light down, after [`Do::Blackout`] and [`Do::Master`].
    Dark {
        blackout: bool,
        master: u16,
    },
    /// Whether the taps so far gave a tempo.
    Tapped(bool),
    /// The universes that there are after an edit.
    Universes(Vec<i64>),
    Look(Look),
    Values {
        /// What is sent, with effects and master.
        output: Arc<Values>,
        /// The same without them.
        plain: Values,
    },
    Targets(BTreeMap<String, BTreeMap<String, u16>>),
    Unit {
        /// What cues give the unit.
        values: Vec<(String, u16)>,
        /// How many units have an effect from a cue.
        moving: usize,
    },
    Programmer(Vec<(String, String, u16)>),
}

/// How it goes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// The id of the cue that was started last.
    pub current: Option<String>,
    pub fading: bool,
    pub paused: bool,
    /// Until the next cue starts by itself.
    pub follow_left_us: Option<i64>,
    pub tempo: u16,
    /// Beats since beat one.
    pub beat: f64,
    pub master: u16,
    pub blackout: bool,
    pub sending: bool,
    pub universes: Vec<i64>,
    /// What went wrong with the last frame.
    pub problem: Option<String>,
}

pub fn encode(message: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(message).map_err(|e| e.to_string())
}

pub fn decode<T: DeserializeOwned>(line: &str) -> Result<T, String> {
    serde_json::from_str(line).map_err(|e| format!("not understood: {e}"))
}

// These have a text form of their own, which also checks them.

impl Serialize for CueList {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.dumps())
    }
}

impl<'de> Deserialize<'de> for CueList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        CueList::loads(&String::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl Serialize for Profile {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.dumps())
    }
}

impl<'de> Deserialize<'de> for Profile {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Profile::loads(&String::deserialize(d)?).map_err(D::Error::custom)
    }
}
