//! What a client says to the engine and what it answers.
//!
//! One JSON value per line over a TCP connection on this computer. The first
//! line from the client is a [`Hello`] and the answer a [`Welcome`]. After that
//! every [`Request`] gets one answer, `{"Ok": Answer}` or `{"Err": "why"}`, in
//! order.
//!
//! The one desk may do everything. Programs beside it are plugins: the desk lets
//! each of them in with a key of its own and says what it may do, see
//! [`Rights`]. What a plugin sets lies over all cues and under the programmer,
//! and is gone as soon as the plugin is.
//!
//! A client that shows what goes on need not ask again and again: after a
//! [`Request::Follow`] the engine sends lines `{"News": News}` by itself when
//! something changes. They can come between a request and its answer, but only
//! to clients that follow.
//!
//! A plugin can have parts on the canvas of the desk. A part and the program of
//! the plugin do not talk directly: the part changes the settings of the plugin,
//! which the program asks for with [`Ask::Settings`], and the program says with
//! [`Request::Show`] what the part is to show.
//!
//! Backups on other computers can follow an engine that offers its state, see
//! [`Offer`] and [`crate::offer`]. That is another listener, with lines of its
//! own.
//!
//! The engine keeps the time, so nothing here says when something is to happen:
//! it happens on arrival. Change [`VERSION`] when a client or an engine from
//! before the change would misunderstand something.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::cues::CueList;
use crate::fade::FadeSettings;
use crate::library::Library;
use crate::masters::{Levels, Masters};
use crate::playback::{Holder, Mix, Shape};
use crate::profile::{Profile, Values};
use crate::rig::{Types, Units};
use crate::route::Routes;
use crate::shown::Shown;
use crate::stage::Live;

pub const VERSION: u32 = 48;
/// Plugins from this version on still mean what they say.
pub const PLUGINS_FROM: u32 = 2;

/// What has been set in the parts of a plugin, by name.
pub type Settings = serde_json::Map<String, Value>;

/// Reserved session properties are live only; neither a show nor the engine
/// guard's restart record may keep them.
pub fn persistent_settings(settings: &Settings) -> Settings {
    settings
        .iter()
        .filter(|(key, _)| !key.starts_with("_session_"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Orders that do not name a cue list are for this one, which every show has.
pub const MAIN: u64 = 1;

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
    /// Let backups follow it.
    #[serde(default)]
    pub offer: Option<Offer>,
    /// The address on a second network where the same backups are let in,
    /// with the same key.
    #[serde(default)]
    pub second_offer: Option<SocketAddr>,
    /// It is the engine of a backup: it does what [`Request::TakeOver`] says
    /// and no other command, sends nothing before the first of these and
    /// nothing as Art-Net.
    #[serde(default)]
    pub backup: bool,
}

/// Where backups are let in, and with which key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub address: SocketAddr,
    /// At least 32 characters, from the secure source of the system.
    pub key: String,
}

/// Without the key, so that it cannot get into a log by chance.
impl std::fmt::Debug for Offer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Offer")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// The first line of a backup. The main computer answers with a
/// [`MainChallenge`], the backup with a [`BackupProof`], and only if that is
/// right the main computer with a [`MainProof`]. From then on it sends lines of
/// [`Offered`]. It reads nothing more, except that a backup that sends says now
/// and then that it is there: an empty line, or one with the
/// [`Readiness::code`] of how it is. Only after [`Offered::Give`] it also reads
/// one line from it, a `Result` of [`Given`].
///
/// A proof is the HMAC-SHA256 in hex, with the key as it is written, of
/// `lumora SIDE BACKUPNONCE MAINNONCE`, where SIDE is `backup` or `main`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupHello {
    /// [`VERSION`]
    pub lumora: u32,
    /// 32 characters that are used only once.
    pub nonce: String,
    /// Set by a backup that sends, to what stays the same for it. Only one
    /// such is let in at a time, as two would send at the same priority. It
    /// then sends an empty line every second, and one that has been silent for
    /// five loses its place to another.
    #[serde(default)]
    pub sends: Option<String>,
    /// Set by a backup that connects on two networks, on both connections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twin: Option<Twin>,
}

/// One of the two connections of a backup. Both count as one backup. It is
/// sent [`Offered::Seq`], to tell which of two lines is newer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Twin {
    /// What is the same on both.
    pub id: String,
    /// 0 or 1. A new one takes the place of an earlier one with the same.
    pub path: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MainChallenge {
    pub lumora: u32,
    pub nonce: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupProof {
    pub proof: String,
    /// This backup sends a state of the main computer, so it has the light
    /// when that one does not send.
    #[serde(default)]
    pub light: bool,
    /// It is not a backup any more: it has taken over and sends with the
    /// priority of the main computer. It says so and is not let in.
    #[serde(default)]
    pub taken: bool,
}

/// What a backup that has the light gives to a main computer that waits, see
/// [`Offered::Give`]. It is as little trusted as a show that is opened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Given {
    pub show: Box<Edit>,
    /// The [`Live`] of the backup, as JSON.
    pub live: String,
    /// What to add to the times in `live` for the clock of the main computer.
    pub offset_us: i64,
}

/// Whether an engine that offers its state sends, and if not, why.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standby {
    /// It sends, or never does. Nothing was waited for.
    #[default]
    Sends,
    /// It sends, as no backup was heard.
    NoneHeard,
    /// It sends, as the backup that answered does not have the light.
    NotTheirs,
    /// It sends, as the person at its computer said `main take`.
    Taken,
    /// It listens for a backup before it sends.
    Listens,
    /// It sends nothing, as a backup has the light.
    Waits,
    /// It waits, and the backup that had the light is not heard any more.
    WaitsAlone,
    /// It waits, and the backup that is there now does not have the light.
    WaitsBeside,
    /// It waits, as another computer has taken over and sends.
    WaitsTaken,
    /// It waits, as a backup that may have the light is there and does not have
    /// the key, or is refused.
    WaitsKey,
    /// It waits, as a backup of another version of Lumora is there.
    WaitsVersion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MainProof {
    pub proof: String,
    /// The sACN priority that the main computer sends with, if it sends.
    #[serde(default)]
    pub priority: Option<u8>,
    /// Why this backup is not let in, although it has the key.
    #[serde(default)]
    pub refused: Option<String>,
    /// It sends nothing yet and listens for one that has the light.
    #[serde(default)]
    pub listens: bool,
    /// For a [`BackupHello::twin`] that is let in: which run of the engine this
    /// is. The counts of [`Offered::Seq`] are of one run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

/// A line from the main computer to a backup. The times in `live` are of the
/// clock of the main computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Offered {
    /// What that clock reads now, in microseconds. There is at least one of
    /// these a second, and one before the first state.
    Clock(i64),
    /// The show and what goes on in it, of the same moment. The first state,
    /// and each one where the show has changed.
    State { show: Box<Edit>, live: Box<Live> },
    /// What goes on, with the show of the latest `State`.
    Live(Box<Live>),
    /// The show file of the desk, as it was last saved or autosaved.
    File(String),
    /// Which timelines the desk of the main computer plays, as that desk
    /// writes it, so that a backup that takes over can start the same.
    Playing(String),
    /// What the main computer sends at a moment, to compare with. It is of the
    /// latest state before it.
    Check(Check),
    /// The main computer waits, and the person at it has typed `main take`:
    /// say what is live here, as a `Result` of [`Given`] in one line.
    Give,
    /// Only for a [`BackupHello::twin`]: the count of the line that comes next,
    /// which is a `State`, `Live`, `Check`, `File` or `Give`. It only goes up
    /// within one run. That of a `Check` is that of the state that it is of.
    /// Files are counted on their own. That of a `Give` is the number of the
    /// question, and the answer is `#`, that number, a space and the `Result`.
    Seq(u64),
}

/// A comparison that is older than this says nothing about now.
pub const OLD: Duration = Duration::from_secs(3);
/// How far apart two coarse channels of the same moment may be. Both are worked
/// out on the same difference of the clocks, so fades, effects and chasers give
/// the same, and this is only room for rounding. 2 steps of 256 are not.
const TOLERANCE: u8 = 1;

/// What an engine sends at one moment, without the fine channels. See
/// [`crate::stage::Stage::levels`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The moment, on the clock of the main computer.
    pub at_us: i64,
    /// The coarse channels of each unit of the patch, in order. None for one
    /// that is not compared: a plugin holds a value of it, or it goes only as
    /// Art-Net.
    pub units: Vec<Option<Vec<u8>>>,
}

impl Check {
    /// How many units are compared with `own`, and how many of them differ.
    pub fn compare(&self, own: &[Option<Vec<u8>>]) -> (usize, usize) {
        // With another patch they cannot be matched, and none is the same.
        if self.units.len() != own.len() {
            let all = self.units.len().max(own.len());
            return (all, all);
        }
        let both = self.units.iter().zip(own);
        let both = both.filter_map(|(a, b)| a.as_ref().zip(b.as_ref()));
        both.fold((0, 0), |(all, differ), (a, b)| {
            let apart =
                a.len() != b.len() || a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > TOLERANCE);
            (all + 1, differ + usize::from(apart))
        })
    }
}

/// Whether a backup is ready to take over, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Readiness {
    Ready,
    /// Nothing has been compared yet.
    Waiting,
    /// What it sends differed several times in a row.
    Differs,
    /// Its state has not been confirmed for too long.
    Old,
    /// It does not take over the state of the main computer.
    NotFollowing,
    /// Its engine does not answer.
    NoEngine,
    /// Nothing that the main computer sends can be compared.
    Unchecked,
    /// Its output fails, so it could not take over.
    CannotSend,
    /// Ready, but its first network card has trouble, so it may only be able to
    /// take over on the second network.
    ReadyNotFirst,
    /// The same the other way around.
    ReadyNotSecond,
}

impl Readiness {
    const ALL: [Readiness; 10] = [
        Readiness::Ready,
        Readiness::Waiting,
        Readiness::Differs,
        Readiness::Old,
        Readiness::NotFollowing,
        Readiness::NoEngine,
        Readiness::Unchecked,
        Readiness::CannotSend,
        Readiness::ReadyNotFirst,
        Readiness::ReadyNotSecond,
    ];

    /// Whether it can take over, at least on one network.
    pub fn is_ready(self) -> bool {
        matches!(
            self,
            Readiness::Ready | Readiness::ReadyNotFirst | Readiness::ReadyNotSecond
        )
    }

    /// One byte for the line that a backup sends.
    pub fn code(self) -> u8 {
        b'0' + self as u8
    }

    pub fn from_code(code: u8) -> Option<Readiness> {
        Self::ALL.into_iter().find(|r| r.code() == code)
    }
}

/// What both computers say. The words are never those of the other computer.
impl std::fmt::Display for Readiness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = match self {
            Readiness::Ready => return f.write_str("BACKUP READY"),
            Readiness::ReadyNotFirst => {
                return f.write_str(
                    "BACKUP READY, but its first network card (--interface) has trouble",
                )
            }
            Readiness::ReadyNotSecond => {
                return f
                    .write_str("BACKUP READY, but its second network card (--second) has trouble")
            }
            Readiness::Waiting => "nothing has been compared yet",
            Readiness::Differs => "what the backup sends differs from the main computer",
            Readiness::Old => "the state of the backup is more than three seconds old",
            Readiness::NotFollowing => "the backup does not follow the main computer",
            Readiness::NoEngine => "the engine of the backup does not answer",
            Readiness::Unchecked => "nothing that the main computer sends can be compared",
            Readiness::CannotSend => "the backup cannot send",
        };
        write!(f, "BACKUP NOT READY: {why}")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Send {
    pub interface: Ipv4Addr,
    /// One receiver for all as sACN, instead of where the show says.
    pub to: Option<SocketAddrV4>,
    /// The sACN priority of everything that is sent, 0 to 200.
    pub priority: u8,
    /// Send all of it from a second network card too.
    #[serde(default)]
    pub second: Option<Second>,
}

/// The second network card of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Second {
    pub interface: Ipv4Addr,
    /// The address on the second network of the one receiver in [`Send::to`].
    /// Without it, that one is used on both.
    pub to: Option<SocketAddrV4>,
}

impl std::fmt::Display for Send {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "from {}", self.interface)?;
        if let Some(second) = self.second {
            write!(f, " and from {}", second.interface)?;
        }
        f.write_str(" to ")?;
        match (self.to, self.second.and_then(|s| s.to)) {
            (Some(to), Some(second)) => {
                write!(f, "{to} only ({second} on the second network), as sACN")
            }
            (Some(to), None) => write!(f, "{to} only, as sACN"),
            (None, _) => f.write_str("where the show says"),
        }?;
        write!(f, ", sACN priority {}", self.priority)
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
    /// Who the client is, if it is a plugin. It is not told `show`.
    pub plugin: Option<Plugin>,
    /// What it offers to backups. Only the desk is told.
    #[serde(default)]
    pub offer: Option<Offer>,
    /// And on the second network, see [`Config::second_offer`].
    #[serde(default)]
    pub second_offer: Option<SocketAddr>,
    /// Those of the two where nobody listens yet, as the address cannot be had.
    /// It is tried again every second.
    #[serde(default)]
    pub not_listening: Vec<SocketAddr>,
}

/// What a plugin may do besides asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rights {
    /// Start cues, pause and release, and set the tempo.
    pub play: bool,
    /// Set values, see [`Request::Set`].
    pub values: bool,
    /// Master and blackout.
    pub master: bool,
}

impl std::fmt::Display for Rights {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("look")?;
        let all = [
            (self.play, " play"),
            (self.values, " values"),
            (self.master, " master"),
        ];
        all.iter()
            .filter(|(may, _)| *may)
            .try_for_each(|(_, name)| f.write_str(name))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plugin {
    pub name: String,
    pub may: Rights,
}

/// Only for the desk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Plugins {
    /// Let a plugin in, with [`Answer::Address`]. One that has the name already
    /// is put out.
    Admit(Plugin),
    /// Put a plugin out, by name.
    Dismiss(String),
    /// [`Answer::Plugins`]
    List,
    /// The settings of a plugin, in place of all from before.
    Settings(String, Settings),
    /// [`Answer::Shows`]
    Shows,
}

/// Connection-local staging of one large plugin Set. Only Commit changes output.
/// Each step receives Done; a rejected step discards the entire pending batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetBatch {
    /// Exactly this many bytes of UTF-8 JSON slot names follow the line.
    PixelMap {
        bytes: usize,
        epoch: [u8; 16],
    },
    /// Exactly this many LPX1 bytes follow the line.
    PixelFrame {
        bytes: usize,
    },
    #[serde(skip)]
    Register(Vec<(String, String)>, [u8; 16]),
    #[serde(skip)]
    Apply(Vec<u8>),
    Begin {
        id: u64,
        values: usize,
        gone: usize,
    },
    Chunk {
        id: u64,
        sequence: u32,
        #[serde(default)]
        values: Vec<(String, String, u16)>,
        #[serde(default)]
        gone: Vec<(String, String)>,
    },
    Commit {
        id: u64,
    },
    Abort {
        id: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Ask(Ask),
    Do(Do),
    /// Set values of a plugin, and take back some that it has set. If one
    /// cannot be set, nothing happens. Among plugins the latest value wins.
    Set {
        #[serde(default)]
        values: Vec<(String, String, u16)>,
        #[serde(default)]
        gone: Vec<(String, String)>,
    },
    /// Stage one bounded, ordered large Set. Only a complete Commit applies it.
    SetBatch(SetBatch),
    Plugins(Plugins),
    /// The show file of the desk, for backups. Only the desk may say it.
    ShowFile(String),
    /// Which timelines the desk plays, for backups, which get it as it is, see
    /// [`Offered::Playing`]. Only the desk may say it.
    Playing(String),
    /// What the parts of a plugin are to show, in place of what was there. Any
    /// value of at most 64 KiB, which means what the plugin wants it to.
    Show(Value),
    /// Tell what changes from now on, starting with how it is.
    Follow(Follow),
    /// Stop being a backup: be an engine like any other from now on, which
    /// sends with a priority one higher, so with that of the main computer, and
    /// also as Art-Net. The light goes on. Only the desk of a backup may say
    /// it, to an engine that has a state.
    Take {
        /// Where an engine that sends says how to reach it from now on. It must
        /// not be there.
        file: Option<PathBuf>,
    },
    /// Be as the main computer is, see [`crate::stage::Stage::take_over`]. Only
    /// the desk of a backup may say it, to an engine with [`Config::backup`].
    TakeOver {
        /// [`Offered::State`]. `None` is the one of the last time.
        show: Option<Box<Edit>>,
        /// The [`Live`] of the main computer, as JSON.
        live: String,
        /// What the clock of the main computer reads now. The engine knows its
        /// own, so the desk need not.
        main_us: i64,
    },
    /// Compare with what the main computer sends at a moment,
    /// [`Offered::Check`], with [`Answer::Checked`]. Only the desk of a backup
    /// may say it, to an engine that has taken over the state before it.
    Check(Check),
    /// What goes on here, for a main computer that waits, with
    /// [`Answer::Given`]. Only the desk of a backup may say it.
    Give {
        /// What the clock of the main computer reads now.
        main_us: i64,
    },
    /// An engine that waits takes over the state of the backup and sends, with
    /// [`Answer::Done`] if it has that state, and [`Answer::Alone`] if not.
    /// Only the desk may say it.
    MainTake {
        /// Also if the backup is not heard, sending then what is here, or if
        /// its show is another one.
        anyway: bool,
    },
    /// Change output on the running dry-started engine. Desk only.
    Output(Option<Send>),
    /// Leave page-enabled output running when the desk disconnects.
    KeepOutput,
    /// Stop sending on one of two network cards, to try the other, or start
    /// again. It is not kept: an engine that starts, also after a crash, sends
    /// on both, and so does one whose desk has gone. Only the desk may say it.
    Network {
        /// 0 or 1.
        network: u8,
        on: bool,
    },
}

/// This takes the place of what was followed before. Without topics it ends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follow {
    pub topics: Vec<Topic>,
    /// The shortest time between two news of a topic, at least 25. What changes
    /// faster is left out, but never the last change.
    #[serde(default)]
    pub every_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Topic {
    Look,
    Values,
    Rig,
    Lists,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum News {
    /// Not sent only because time goes by. While it is not paused, `beat` goes on
    /// with `tempo`, and `follow_left_us` goes down.
    Look(Look),
    /// What is sent to the lamps, with effects and master. Attributes that are not
    /// there are at the default of their type.
    Values {
        /// Forget all from before.
        whole: bool,
        set: Values,
        gone: Vec<(String, String)>,
    },
    Rig(Vec<RigUnit>),
    Lists(Vec<List>),
}

/// A line from the engine, after the [`Welcome`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Line {
    Ok(Answer),
    Err(String),
    News(News),
}

/// Questions change nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Ask {
    /// [`Answer::Look`]
    Look,
    /// [`Answer::Values`]
    Values,
    /// [`Answer::Values`] without what [`Do::Over`] has laid over the output.
    Under,
    /// The effects that cues are running, see `Playback::effect_targets`.
    Targets,
    /// [`Answer::Unit`]
    Unit(String),
    /// [`Answer::Why`], for a unit by its id.
    Why(String),
    /// [`Answer::Holders`]
    Holders,
    /// [`Answer::Rig`]
    Rig,
    /// [`Answer::Cues`], of the main list
    Cues,
    /// [`Answer::Lists`]
    Lists,
    /// Values from [`Edit::values`], for a client that takes over.
    Programmer,
    /// [`Answer::Settings`], for the plugin that asks.
    Settings,
    /// [`Answer::Show`], only for the desk.
    Show,
    /// [`Answer::Backups`], only for the desk of an engine that offers its
    /// state.
    Backups,
    /// [`Answer::Networks`], only for the desk.
    Networks,
}

/// One network card that sends, see [`Networks`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    pub address: Ipv4Addr,
    /// Turned off with [`Request::Network`].
    pub off: bool,
    /// Nothing is wrong with it now.
    pub works: bool,
    /// The last thing that was wrong, also once that is over.
    pub problem: Option<String>,
    /// How often it has begun to fail since the engine started.
    pub failures: u64,
    /// Whether a backup is heard on it. `None` if none is let in there.
    pub heard: Option<bool>,
}

/// The network cards of the output, the first first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Networks {
    /// Whether the engine sends at all now.
    pub sending: bool,
    pub list: Vec<Network>,
    /// Set if a card that was off is on again because the other one failed.
    pub restored: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Do {
    /// [`Play`] for the main list.
    Go,
    Back,
    /// A cue by its id.
    Goto(String),
    Release,
    /// An order for the cue list with this number.
    List(u64, Play),
    /// Pause, or go on.
    Pause,
    /// A tap on the beat of speed master 1.
    Tap,
    /// This is the first beat of speed master 1.
    One,
    /// Hundredths of a beat per minute of speed master 1.
    Tempo(u16),
    /// The same for the speed master with a number, 1 to
    /// [`crate::effects::SPEED_MASTERS`].
    SpeedMaster(u16, Rhythm),
    /// Where a source is. Every speed master that follows it goes with it.
    Sync(Timing),
    /// On, off or the other one.
    Blackout(Option<bool>),
    /// 65535 is full.
    Master(u16),
    /// Another master by its id, see [`crate::masters`]. 65535 is full, and 10000 is as
    /// it is for speed and rate.
    Submaster(String, u16),
    /// The level of a variable, 1 to [`crate::effects::VARIABLES`], for the
    /// effects that name it. 65535 is 100 %.
    Variable(u16, u16),
    /// Whether no cue takes anything from [`Edit::values`]. On, off or the other one.
    Freeze(Option<bool>),
    Edit(Box<Edit>),
    /// Unit, attribute and value that lie over what is sent, for `highlight`
    /// and `remdim`, in place of those from before. Only the grand master and
    /// blackout are over them. They are not part of what goes on: an engine
    /// that starts, takes over or loses its desk has none, and backups are not
    /// told. Only the desk may say it.
    Over(Vec<(String, String, u16)>),
    /// End the streams and the engine.
    Stop,
}

/// What is to happen to the beat of a speed master.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rhythm {
    /// As [`Do::Tap`].
    Tap,
    /// As [`Do::One`].
    One,
    /// As [`Do::Tempo`].
    Tempo(u16),
    /// Follow this source from now on. Unless it is [`TempoSource::Hand`], taps
    /// and tempos are refused, and cues with a tempo leave it as it is.
    Source(TempoSource),
}

/// Where a speed master has its tempo and beat from.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum TempoSource {
    /// Taps, tempos and cues.
    #[default]
    Hand,
    Midi,
    Link,
    Sound,
}

impl std::fmt::Display for TempoSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            TempoSource::Hand => "hand",
            TempoSource::Midi => "midi",
            TempoSource::Link => "link",
            TempoSource::Sound => "sound",
        })
    }
}

/// Where a source is, see [`Do::Sync`]. The first sender of a source keeps it
/// until it is silent for two seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    /// Not [`TempoSource::Hand`].
    pub source: TempoSource,
    /// Hundredths of a beat per minute, 20 to 300 beats.
    pub tempo: u16,
    /// The place in beats. Whole numbers are beats.
    pub beat: f64,
    /// How many beats the place counts within: 1 if it only knows the beats, 4
    /// if it knows the bar, which starts at 0.
    pub within: u8,
    /// How long ago it was there, at most a second.
    pub ago_us: u64,
}

/// What one cue list is to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Play {
    /// The next cue. If there is only one, it starts again.
    Go,
    Back,
    /// A cue by its id.
    Goto(String),
    Release,
    /// How bright its dimmers are. 65535 is full.
    Level(u16),
}

/// Unit and attribute of a value that is a preview, the value without it if
/// there is one, and whether a cue has had that. A desk that starts again gets
/// this in place of the preview.
pub type Preview = (String, String, Option<u16>, bool);

/// What to play. Only what has changed, unless it is `whole`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Forget the cues and values from before.
    pub whole: bool,
    /// Which show it is from now on, as in [`Config`].
    pub show: Option<String>,
    /// This is another show, and `whole`: what the one before holds fades out,
    /// and no cue is current.
    #[serde(default)]
    pub fresh: bool,
    pub patch: Option<Patched>,
    /// New lists, and lists that have changed.
    pub lists: Vec<ListEdit>,
    /// What they hold is released.
    pub lists_gone: Vec<u64>,
    /// Unit, attribute and value. They override the cues until a cue sets the same,
    /// see [`Do::Freeze`]. If not `whole`, these are set now, also where the value is
    /// the one from before.
    pub values: Vec<(String, String, u16)>,
    pub values_gone: Vec<(String, String)>,
    /// A cue had these before the programmer showed something else for a while,
    /// or has taken that since. It keeps them, also where the value is in
    /// `values` again.
    #[serde(default)]
    pub values_taken: Vec<(String, String)>,
    /// Those of `values` that are set now also in a `whole` edit.
    #[serde(default)]
    pub values_new: Vec<(String, String)>,
    /// Those of `values` that are only shown for a while, all of them each
    /// time: see [`Preview`].
    #[serde(default)]
    pub previews: Vec<Preview>,
    /// How long the change of these values takes, if not at once.
    #[serde(default)]
    pub values_us: Option<i64>,
    /// All masters but the grand master, and what is free of that one.
    #[serde(default)]
    pub masters: Option<Masters>,
    /// All library effects, see [`crate::library`].
    #[serde(default)]
    pub library: Option<Library>,
    /// Where the universes go.
    pub routes: Option<Routes>,
    /// For release of lists without their own time, and for cues without theirs.
    pub fade: Option<FadeSettings>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ListEdit {
    /// This stays the same as long as the list is there.
    pub number: u64,
    /// The number that people see, if it is another one.
    #[serde(default)]
    pub shown: Option<u64>,
    pub name: Option<String>,
    /// Lists with a higher one win, whatever is started last.
    pub priority: u8,
    /// Those of attributes, and of groups of them as in [`crate::cues::GROUPS`],
    /// that have another one.
    #[serde(default)]
    pub priorities: BTreeMap<String, u8>,
    /// How its dimmers go together with those of other lists.
    #[serde(default)]
    pub mix: Mix,
    /// How long its light fades in when it starts, if not as the cue says.
    #[serde(default)]
    pub fade_us: Option<i64>,
    /// What its level does to attributes and groups of them. Without any it scales the
    /// dimmers.
    #[serde(default)]
    pub faders: BTreeMap<String, Shape>,
    /// How long its light takes to fade out when it is released, if not as
    /// `fade` in [`Edit`].
    pub release_us: Option<i64>,
    /// The cue that was just stored in, and what: unit and attribute. If the cue
    /// is on stage, this wins as if the cue had set it now.
    pub stored: Option<(String, BTreeSet<(String, String)>)>,
    /// New cues, and cues that have changed.
    pub cues: CueList,
    pub cues_gone: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Patched {
    pub units: Units,
    /// The types of these units.
    pub types: Types,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    /// See [`Ask::Networks`].
    Networks(Networks),
    Done,
    /// The show that the engine has, whole.
    Show(Box<Edit>),
    /// How many backups follow. One that sends and has fallen silent is not
    /// counted. `ready` is how the one that sends is, if there is one.
    Backups {
        follow: usize,
        ready: Option<Readiness>,
        main: Standby,
    },
    /// [`Request::Give`]
    Given(Box<Given>),
    /// [`Request::MainTake`] sends what was here, for this reason.
    Alone(String),
    /// Of the units that were compared, how many differ.
    Checked {
        compared: usize,
        differ: usize,
    },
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
        output: Shown,
        /// The same without them.
        plain: Shown,
    },
    Targets(BTreeMap<String, BTreeMap<String, u16>>),
    Unit {
        /// What cues give the unit.
        values: Vec<(String, u16)>,
        /// How many units have an effect from a cue.
        moving: usize,
    },
    /// Each attribute of the unit, in order.
    Why(Vec<Why>),
    /// What decides all that is held, see [`crate::playback::Playback::holders`].
    Holders(Vec<Holder>),
    Programmer(Vec<(String, String, u16)>),
    /// The units in order.
    Rig(Vec<RigUnit>),
    /// The cues in order.
    Cues(Vec<Cue>),
    /// The cue lists in order.
    Lists(Vec<List>),
    Address(Address),
    /// The plugins, and whether each is connected.
    Plugins(Vec<(Plugin, bool)>),
    Settings(Settings),
    /// What plugins have for their parts, see [`Request::Show`].
    Shows(BTreeMap<String, Value>),
}

/// Why an attribute is where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Why {
    pub attribute: String,
    /// Without any source.
    pub default: u16,
    /// All that want something here. The one that wins is last.
    pub sources: Vec<Source>,
    /// The same for how much its effect moves it, if one does.
    pub effect: Vec<Source>,
    /// What is added to it, see [`crate::effects::offset_of`]. All of them are.
    pub offset: Vec<Source>,
    /// What comes of the sources, and that with effects, master and blackout.
    pub plain: u16,
    pub output: u16,
    /// Dimmers that scale it on the way to the channels.
    pub scaled_by: Vec<String>,
    /// The channels have it the other way around.
    pub inverted: bool,
    /// Universe, address and what was in the last frame. The coarse one first.
    /// Empty if it has no channel of its own.
    pub channels: Vec<(u64, u16, u8)>,
}

/// Something that wants a value for an attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub from: Origin,
    /// What it wants. It may still be on the way there.
    pub value: u16,
    /// How much it covers what is under it. 65535 is all.
    pub cover: u16,
    pub moving: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    /// A cue list.
    List {
        number: u64,
        /// The id of the cue that set it, which can be before the current one.
        /// None if it lets go, gets ready for a later cue, or the cue is gone.
        cue: Option<String>,
        /// It lets go.
        released: bool,
        /// Its level, if that counts here.
        level: u16,
    },
    Plugin(String),
    /// Values from [`Edit::values`].
    Hand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RigUnit {
    pub number: u64,
    pub id: String,
    /// Names that can be set.
    pub attributes: Vec<String>,
    /// Stable profile kind, omitted by engines before Step 15.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// Names whose DMX representation is inverted (for additive colour mapping).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inverted: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cue {
    pub id: String,
    pub number: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct List {
    /// For orders to the list.
    pub number: u64,
    /// The number that people see, if it is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<u64>,
    pub name: Option<String>,
    pub cues: Vec<Cue>,
}

/// How one cue list goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListLook {
    pub number: u64,
    /// The id of the cue that was started last.
    pub current: Option<String>,
    /// Until the next cue starts by itself, by a follow or a hang.
    pub follow_left_us: Option<i64>,
    pub level: u16,
}

/// How one speed master goes, see [`crate::effects::Beat`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SpeedMaster {
    /// Hundredths of a beat per minute.
    pub tempo: u16,
    /// Beats since beat one.
    pub beat: f64,
    pub source: TempoSource,
    /// Its source has been silent for two seconds, and it goes on at the last
    /// tempo.
    pub lost: bool,
}

/// How it goes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// The main list, as in `lists`.
    pub current: Option<String>,
    pub follow_left_us: Option<i64>,
    pub lists: Vec<ListLook>,
    pub fading: bool,
    pub paused: bool,
    /// That of speed master 1.
    pub tempo: u16,
    /// Beats of speed master 1 since beat one.
    pub beat: f64,
    /// Tempo and beat of each of the [`crate::effects::SPEED_MASTERS`], number 1
    /// first.
    pub speed_masters: Vec<SpeedMaster>,
    pub master: u16,
    /// Those of the other masters that change something.
    #[serde(default)]
    pub masters: Levels,
    /// Explicit show variable levels. Unset variables are at full.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: crate::effects::Variables,
    pub blackout: bool,
    /// See [`Do::Freeze`].
    pub freeze: bool,
    /// Unit and attribute of what cues have taken from [`Edit::values`].
    pub passed: Arc<Vec<(String, String)>>,
    pub sending: bool,
    pub universes: Vec<i64>,
    /// Plugins that have set values, and how many.
    pub plugins: Vec<(String, usize)>,
    /// What went wrong with the last frame.
    pub problem: Option<String>,
    /// Set if all that `problem` tells of is one of two network cards, the
    /// first, 0, or the second, 1, so that the other one still sends.
    #[serde(default)]
    pub one_card: Option<u8>,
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

#[cfg(test)]
mod session_setting_tests {
    use super::*;

    #[test]
    fn only_durable_keys_enter_restart_and_show_snapshots() {
        let settings = serde_json::json!({
            "mapping": {"layers": ["stream"]},
            "_session_frame": {"seq": 12, "raster": "not saved"},
            "_session_arm": "invalid after restart",
            "_session_geometry": {"seq": 7, "places": [["pixel", 1, 2, 3]]},
            "ordinary_session_name": 7
        });
        let saved = persistent_settings(settings.as_object().unwrap());
        assert_eq!(
            Value::Object(saved),
            serde_json::json!({"mapping": {"layers": ["stream"]}, "ordinary_session_name": 7})
        );
    }
}
