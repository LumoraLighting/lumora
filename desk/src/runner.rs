//! Turns text commands into edits of the show and orders to the engine, and
//! describes both for a control page.
//!
//! The engine plays and sends; see `lumora_engine::stage`. It usually is a
//! program of its own. Tests, and the check of a show before it is played, have
//! one in here instead and give it the time.
//!
//! Editing commands go to the [`Editor`]. What the engine plays then follows:
//! programmer values show at once, and so does an edit of the current cue.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Display;
use std::hash::{Hash, Hasher};
use std::net::Ipv4Addr;
use std::net::SocketAddrV4;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lumora_engine::cells;
use lumora_engine::client::{Client, LOST};
use lumora_engine::cues::{group_of, CueList, Shift, MAX_TEMPO, MIN_TEMPO};
use lumora_engine::effects::{self, Form, Param, NO_OFFSET, SPEED_MASTERS, SPEED_UNIT, VARIABLES};
use lumora_engine::fade::{Curve, FadeSettings};
use lumora_engine::formula::Formula;
use lumora_engine::library::Library;
use lumora_engine::masters::{Holding, Masters};
use lumora_engine::output::Output;
use lumora_engine::playback::{Holder, Key, Mix, Playback, Shape};
use lumora_engine::profile::{Frame, Profile, Renderer, Transition};
use lumora_engine::rig::{self, Rig, Types, Units};
use lumora_engine::route::Routes;
use lumora_engine::server::allow;
use lumora_engine::shown::Shown;
use lumora_engine::stage::Stage;
use lumora_engine::wire::{
    decode, encode, persistent_settings, Address, Answer, Ask, Do, Edit, ListEdit, ListLook, Look,
    Network, Networks, Origin, Patched, Play, Plugin, Plugins, Readiness, Request, Rhythm, Rights,
    Settings, Standby, TempoSource, Timing, MAIN,
};
use serde_json::{json, Value};

use jiff::tz::TimeZone;
use jiff::Timestamp;

use crate::actions::{self, Kind};
use crate::apps::{self, Right};
use crate::artnet_time;
use crate::beat::{scaled, Estimate, Frames, Tracker};
use crate::calendar::{self, Light};
use crate::canvas::{self, Page};
use crate::clock::Reading;
use crate::colour;
use crate::colour_import::{self, Imported};
use crate::controls::{check_input, Control, Fader, Moved};
use crate::editor::RigCopy;
use crate::editor::{self, Editor, InMacro, Place, Seat, Shows, Target};
use crate::families::Families;
use crate::gels::{self, Book};
use crate::hands::Hand;
use crate::hands::{Hands, Values};
use crate::history::{History, Made, Refused, Snapshot};
use crate::keys::{Line, Piece};
use crate::locks::{Held, Person, Thing};
use crate::macros;
use crate::masters::Scope;
use crate::match_selection;
use crate::midi;
use crate::mtc;
use crate::mvr::{self, Fixture};
use crate::objects::{About, Marks, Object, Objects};
use crate::osc;
use crate::outside;
use crate::outside_link;
use crate::plugins::{self, Order};
use crate::show;
use crate::show::{Layers, Level, List, Point, Preset, Show, Stored, CURVES};
use crate::snapshots::Playing;
use crate::songs::Song;
use crate::sound;
use crate::timecode::Timecode;
use crate::timeline::{self, Player, State as Running, TimeSource};
use crate::track;
use crate::tracks::{self, Source};
use crate::typical;
use crate::users;
use crate::web::OutsideAsk;
use crate::why;
use crate::words::Taken;

const APP: &str = "app NAME look, play or change lets a program in. app NAME key, app NAME remove, app all on or app all off";
const PLUGIN: &str = "plugin NAME on or off for an installed one, remove for one of your own. For another: plugin NAME, and what it may do: play, values, master, or look";

/// Commands that depend on the effects in the cues that are playing.
const EFFECTS: [&str; 16] = [
    "home", "effect", "wave", "ramp", "step", "chase", "circle", "steps", "smooth", "speed",
    "beats", "spread", "stop", "offset", "size", "follow",
];

/// What a show must be like to be opened with a patch, apart from what
/// [`Show::loads`] looks at. Every cue is tried, so a cue that cannot play is
/// found here and not in a show.
pub(crate) fn check_show(show: &Show, patch: &Units, types: &Types) -> Result<(), String> {
    rig::check(patch, types)?;
    let outputs = show.outputs.targets(&editor::universes(patch));
    outputs.map_err(|e| format!("outputs: {e}"))?;
    for (_, preset) in show.presets.iter() {
        let known = |a: &String| types.values().any(|p| rig::reaches(p, a));
        if let Some(a) = preset.holds.keys().find(|a| !known(a)) {
            let name = &preset.about.name;
            return Err(format!("preset {name}: {a} cannot be set"));
        }
    }
    editor::check_recipe_cache(show, patch, types)?;
    check_snapping(show, patch, types)?;
    let mut trial = rig::renderer(patch, types).map(Playback::new)?;
    let fade = FadeSettings {
        delay_us: 0,
        up_us: 0,
        down_us: 0,
        curve: Curve::Linear,
    };
    for (&at, list) in &show.lists {
        let (cues, number) = (&list.cues, list.number);
        for id in &cues.order() {
            trial.goto(at, cues, id, 0, fade).map_err(|e| {
                let cue = cues.number(id).unwrap_or(id);
                match show.lists.len() {
                    1 => format!("cue {cue}: {e}"),
                    _ => format!("list {number} cue {cue}: {e}"),
                }
            })?;
        }
    }
    Ok(())
}

/// As in a cue: what snaps runs no effect without a form, so a preset cannot
/// start one there. Each unit is taken by its own type.
fn check_snapping(show: &Show, patch: &Units, types: &Types) -> Result<(), String> {
    for (id, preset) in show.presets.iter() {
        let layers = show.preset_shared(id);
        for (name, level) in &preset.holds {
            let Some((of, Param::Amount)) = effects::split(name) else {
                continue;
            };
            let form = Param::Form.of(of);
            // A form in a layer counts for all.
            if layers.is_some_and(|l| l.all_names().any(|n| *n == form)) {
                continue;
            }
            // What the preset starts on a unit: whether that snaps.
            let started = patch.values().filter_map(|u| {
                let how = types.get(&u.kind)?.transition(of)?;
                level.get(&u.fixture).filter(|&v| v > 0)?;
                let forms = preset.holds.get(&form);
                let has_form = forms.and_then(|f| f.get(&u.fixture)).is_some();
                Some((how == Transition::Snap && !has_form, how))
            });
            let started: Vec<_> = started.collect();
            // One value for all units is of use if any of them can fade it.
            let used =
                matches!(level, Level::All(_)) && started.iter().any(|s| s.1 == Transition::Fade);
            if !used && started.iter().any(|s| s.0) {
                let preset = &preset.about.name;
                return Err(format!("preset {preset}: {name} cannot be set"));
            }
        }
    }
    Ok(())
}

/// What a preset does to colour. `None` if it sets no colour attribute, and
/// `Some(None)` if it does, but not one colour that can be drawn: its units or
/// cells differ, or it uses a wheel, another emitter or an effect.
fn preset_colour(
    preset: &Preset,
    layers: Option<&Layers>,
) -> Option<Option<BTreeMap<String, u16>>> {
    const DRAWN: [&str; 5] = ["cyan", "magenta", "yellow", "white", "cto"];
    // The values that go together: of each unit, and of each shared layer.
    let mut sources: BTreeMap<String, Vec<(&str, u16)>> = BTreeMap::new();
    let mut for_all = Vec::new();
    for (name, level) in preset {
        match level {
            Level::All(v) => for_all.push((name.as_str(), *v)),
            Level::Each(each) => {
                for (unit, v) in each {
                    let source = sources.entry(format!("unit {unit}")).or_default();
                    source.push((name, *v));
                }
            }
        }
    }
    if let Some(layers) = layers {
        let types = layers.types.iter().map(|(n, s)| (format!("type {n}"), s));
        let families = layers.families.iter();
        let families = families.map(|(n, s)| (format!("family {n}"), s));
        let universal = [("universal".to_string(), &layers.universal)];
        for (source, shared) in types.chain(families).chain(universal) {
            let values = shared.iter().map(|(n, v)| (n.as_str(), *v));
            sources.entry(source).or_default().extend(values);
        }
    }
    if !for_all.is_empty() {
        sources.entry(String::new()).or_default();
    }

    let mut sets = false;
    let mut drawn = true;
    let mut shown: BTreeSet<String> = BTreeSet::new();
    // The levels above 0, so that one that is not there is the same as one at 0.
    let mut one: Option<BTreeMap<String, u16>> = None;
    for values in sources.values() {
        // What is for the whole unit, and what each cell has of its own.
        let mut whole = BTreeMap::new();
        let mut own: BTreeMap<u64, BTreeMap<String, u16>> = BTreeMap::new();
        for &(name, value) in for_all.iter().chain(values) {
            let (name, cell) = cells::plain(name);
            let effect = effects::split(&name);
            let attribute = effect.map_or(name.as_str(), |(a, _)| a);
            if group_of(attribute) != "colour" {
                continue;
            }
            sets = true;
            if effect.is_some() {
                drawn = false;
                continue;
            }
            if ["green_correction", "tint"].contains(&attribute) {
                continue;
            }
            if DRAWN.contains(&attribute) {
                shown.insert(attribute.to_string());
            } else {
                // At 0 a wheel is open and another emitter is dark.
                drawn &= value == 0;
            }
            let at = match cell {
                Some(cell) => own.entry(cell).or_default(),
                None => &mut whole,
            };
            at.insert(attribute.to_string(), value);
        }
        let with_whole = own.into_values().map(|cell| {
            let mut all = whole.clone();
            all.extend(cell);
            all
        });
        let whole = (!whole.is_empty()).then(|| whole.clone());
        for mut levels in with_whole.chain(whole) {
            levels.retain(|_, v| *v > 0);
            drawn &= one.get_or_insert_with(|| levels.clone()) == &levels;
        }
    }
    sets.then(|| {
        let one = one.filter(|_| drawn && !shown.is_empty())?;
        // White at 0 and no ink says nothing of what is seen.
        let inks = shown.iter().any(|a| a != "white" && a != "cto");
        if !inks && shown.contains("white") && !one.contains_key("white") {
            return None;
        }
        let level = |a: String| {
            let v = one.get(&a).copied().unwrap_or(0);
            (a, v)
        };
        Some(shown.into_iter().map(level).collect())
    })
}

/// A tempo that was set this short a time ago may not be in what an engine that
/// crashed had kept.
const LATELY: Duration = Duration::from_secs(5);

/// The tempos of the speed masters, number 1 first.
type Tempos = [u16; SPEED_MASTERS];

fn sources(look: &Look) -> Vec<TempoSource> {
    look.speed_masters.iter().map(|m| m.source).collect()
}

fn to_master(number: u16, what: Rhythm) -> Do {
    Do::SpeedMaster(number, what)
}

/// An engine that speaks the same version never gives another kind of answer.
/// The settings of one plugin, as text.
const MAX_SETTINGS: usize = 8 * 1024;

// Reserved session keys belong to the live plugin only, never the saved show,
// autosave, backup or dirty-state comparison. Filter on import too.
fn persisted_settings(all: &BTreeMap<String, Settings>) -> BTreeMap<String, Settings> {
    all.iter()
        .filter_map(|(name, settings)| {
            let saved = persistent_settings(settings);
            (!saved.is_empty()).then_some((name.clone(), saved))
        })
        .collect()
}

const ODD: &str = "the engine gave an answer that does not fit";

/// Attributes that a control page draws on each unit, where it has them.
const ON_UNIT: [&str; 11] = [
    "dimmer",
    "white",
    "cyan",
    "magenta",
    "yellow",
    "cto",
    "colour_wheel_1",
    "colour_wheel_2",
    "pan",
    "tilt",
    "zoom",
];

/// The first ones are what is drawn on a cell.
const CELL_COLOURS: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Turn a network off or on, see [`Runner::switch_network`], which only the
    /// person at the computer does.
    Network {
        /// 0 or 1.
        network: u8,
        on: bool,
    },
    Text(String),
    /// Save [`Runner::show`], to this file if one is given, and call
    /// [`Runner::saved`] when that worked.
    Save(Option<String>),
    Quit,
    /// Take over from the main computer, which only the program of a backup
    /// can, see [`crate::follow`]. `anyway` also if the light can change.
    Take {
        anyway: bool,
    },
    /// Take back the light from the backup, see [`Runner::main_take`], which
    /// only the person at the computer of a main computer does.
    MainTake {
        anyway: bool,
    },
    /// Go over to the show in this file, see [`Runner::change_show`].
    Open(String),
    /// Go over to a new one, with this file. See [`Runner::blank`].
    New {
        file: String,
        lamps: bool,
    },
    /// List the earlier versions of the show, see [`crate::earlier`].
    Versions,
    /// Go over to a copy of this version, in this file.
    Version {
        version: u64,
        file: String,
    },
    /// For [`crate::plugins::Host::order`].
    Plugins(Order),
    /// For [`crate::apps::Apps::order`].
    Apps(apps::Order),
    /// For [`crate::users::Users::order`].
    Users(users::Order),
    /// For [`crate::osc::Listener::order`].
    Osc(osc::Order),
}

/// The engine: a program of its own, or one in here that is given the time.
enum Link {
    Here(Box<Stage>),
    There(Box<Client>),
}

/// Everything that is said to an engine in here is also written and read once
/// in debug builds, so that tests notice what would not survive it.
fn as_sent<T: serde::Serialize + serde::de::DeserializeOwned + PartialEq>(
    message: T,
) -> Result<T, String> {
    if !cfg!(debug_assertions) {
        return Ok(message);
    }
    let read = decode(&encode(&message)?)?;
    assert!(
        read == message,
        "changed on the way: {:?}",
        encode(&message)
    );
    Ok(read)
}

impl Link {
    fn ask(&self, ask: Ask, now_us: i64) -> Result<Answer, String> {
        match self {
            Link::Here(stage) => as_sent(stage.ask(&as_sent(ask)?, now_us)?),
            Link::There(client) => client.request(&Request::Ask(ask)),
        }
    }

    fn act(&mut self, what: Do, now_us: i64) -> Result<Answer, String> {
        match self {
            Link::Here(stage) => as_sent(stage.act(as_sent(what)?, now_us)?),
            Link::There(client) => client.request(&Request::Do(what)),
        }
    }

    fn plugins(&self, what: Plugins) -> Result<Answer, String> {
        match self {
            Link::Here(_) => Err("plugins need an engine that runs by itself".into()),
            Link::There(client) => client.request(&Request::Plugins(what)),
        }
    }
}

/// The parts of the show that the engine has.
#[derive(Default)]
struct Sent {
    /// The revision of the editor that this was.
    revision: Option<u64>,
    lists: BTreeMap<u64, List>,
    features: BTreeMap<String, BTreeSet<String>>,
    curves: BTreeMap<String, Shape>,
    masters: Option<Masters>,
    /// The library that the engine has, and what it was made from.
    library: Option<SentLibrary>,
    patch: Option<Units>,
    outputs: Option<Routes>,
    values: BTreeMap<Key, u16>,
    /// What each speed master follows, number 1 first. `None` if not known.
    sources: Option<Vec<TempoSource>>,
}

/// What the library was made from, the library, and the ids of the effects
/// that there was no room for in it.
type SentLibrary = (Option<LibraryOf>, Library, Vec<String>);

/// All that the values of the effects in the library come from.
#[derive(PartialEq)]
struct LibraryOf {
    effects: Objects<Stored>,
    presets: Objects<Preset>,
    shared: Vec<Option<Layers>>,
    families: Families,
    patch: Units,
}

/// The presets in each cue, by list and cue id, and the revision that it is for.
type Linked = (u64, BTreeMap<(u64, String), Vec<String>>);

/// All that the score in the Gels part comes from, beside the patch.
#[derive(PartialEq, Eq, Hash)]
struct ScoreOf {
    /// See [`colour_library::Library::generation`].
    library: u64,
    /// See [`Editor::id`].
    editor: u64,
    chosen: (String, String),
    selection: Vec<String>,
}

/// What one has chosen in the Gels part. It is not in the show, and nothing of
/// it changes a light.
#[derive(Default)]
struct GelChoice {
    /// The name of the book that is looked at. The first one if it is not there.
    book: String,
    /// What is searched for.
    find: String,
    sort: GelSort,
    /// The book and number of the chosen filter.
    chosen: Option<(String, String)>,
}

#[derive(Default, Clone, Copy)]
enum GelSort {
    #[default]
    Number,
    Hue,
    Name,
}

impl GelSort {
    const ALL: [(GelSort, &'static str, gels::Order); 3] = [
        (GelSort::Number, "number", gels::Order::Number),
        (GelSort::Hue, "hue", gels::Order::Hue),
        (GelSort::Name, "name", gels::Order::Name),
    ];
}

/// What the Raw part was told of a selection in an editor, with the patch.
type RawBuilt = HashMap<(u64, Vec<String>), (Units, Arc<Value>)>;

/// The filters that the Gels part is told at most.
pub const GELS_SHOWN: usize = 200;
/// The lists of filters that are kept, for as many who look at others.
const GELS_KEPT: usize = 64;

/// All that the Gels part of one is built from.
#[derive(PartialEq, Eq, Hash)]
struct GelsOf {
    /// See [`colour_library::Library::generation`].
    library: u64,
    book: String,
    find: String,
    sort: &'static str,
    chosen: Option<(String, String)>,
}

/// The colour of a filter for the screen, such as `#ff8000`. `None` without a
/// curve. It is what the filter lets through of the 3200 K reference, scaled in
/// X, Y and Z so that the reference itself, and so a clear filter, is the white
/// of the screen. So it is only a guide, not the colour on a stage.
fn swatch(curve: Option<&[(f64, f64)]>) -> Option<String> {
    let through = colour::filtered(&colour::resample(curve?));
    let (seen, clear) = (colour::xyz(&through), colour::xyz(&colour::reference()));
    // The white of sRGB, D65.
    let adapted = colour::Xyz {
        x: seen.x / clear.x * 0.950_47,
        y: seen.y / clear.y,
        z: seen.z / clear.z * 1.088_83,
    };
    let [red, green, blue] = adapted.srgb(1.0);
    Some(format!("#{red:02x}{green:02x}{blue:02x}"))
}

/// Values by unit and attribute.
type LaidOver<'a> = HashMap<&'a str, HashMap<&'a str, u16>>;

/// A macro that has begun, and which steps are done.
#[derive(Clone)]
struct Begun {
    id: String,
    name: String,
    /// As they were when it began.
    lines: Vec<Line>,
    at: usize,
}

#[derive(Clone)]
struct Waiting {
    /// Each was started by the one before.
    frames: Vec<Begun>,
    gesture: Option<u64>,
    /// See [`InMacro::run`].
    run: u64,
    made: Made,
    place: Place,
    /// Do not resume a manual macro in a different editing programmer.
    hand: u64,
    /// The user on the network who started it, see [`Runner::as_user`].
    user: Option<String>,
    /// Whether that one was among the users then.
    listed: bool,
    due: Instant,
    /// Whether an input or a user on the network started it, see
    /// [`Runner::control`] and [`Runner::work_as`].
    from_input: bool,
    /// Whether the calendar or a timeline started it.
    calendar: bool,
    /// The id of the timeline that did.
    timeline: Option<String>,
}

/// What came of running an entry of the calendar or an event of a timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// Which entry, and what it did or why not.
    pub text: String,
    pub failed: bool,
}

/// How long a carried out MSC message counts against those that come after it.
const MSC_CLOSE: Duration = Duration::from_millis(40);
/// The most messages of one input that are carried out in [`MSC_CLOSE`].
const MSC_BURST: usize = 8;

/// What an MSC input sent lately.
#[derive(Default)]
struct MscRecent {
    /// Those carried out less than [`MSC_CLOSE`] ago, and when they came. At
    /// most [`MSC_BURST`].
    carried: VecDeque<(Instant, crate::msc::Heard)>,
    /// When it was last said that one was dropped.
    said: Option<Instant>,
}

pub struct Runner {
    /// Where the timecode tracks are.
    timecode: tracks::Running,
    /// What reads the LTC of each sound input source, by its name.
    ltc: BTreeMap<String, sound::LtcReader>,
    /// The level of each LTC source in dB under full, and when it was heard.
    ltc_level: BTreeMap<String, (i8, Instant)>,
    /// What the page offers to choose a timecode source from, besides the MIDI
    /// and sound inputs: the channels of those, and the network cards.
    sound_channels: BTreeMap<String, u16>,
    cards: Vec<(String, Ipv4Addr)>,
    /// What is wrong with Art-Net timecode, as last said.
    artnet_wrong: BTreeSet<String>,
    /// Where the times of the tracks count from, once a source gave one.
    timecode_since: Option<Instant>,
    /// The user on the network who works now, and what each keeps.
    user: Option<String>,
    /// Whether what is done now is only tried, see [`Runner::rehearse`].
    dry: bool,
    /// Whether a trial is to wait where a macro waits.
    exact: bool,
    /// Whether the trial has left out or given up something, so that an error
    /// in it does not show where the real one stops.
    unsure: bool,
    /// What locks have left out of macros, until it is told.
    skipped: Vec<String>,
    /// Whether the trial has left out a change of what the cue lists play.
    unsent: bool,
    /// The revision that the trial began at.
    tried: u64,
    seats: HashMap<String, Seat>,
    /// `highlight` and `remdim` that are on, of the person at the computer and
    /// of users on the network. Never kept.
    lights: BTreeMap<Option<String>, Shows>,
    /// While the editor holds a selection that is not a person's, as that of
    /// the calendar or of a program, what the person has selected.
    real: Option<Vec<String>>,
    /// What the engine has of them, see [`Runner::lay`].
    laid: Vec<(String, String, u16)>,
    /// Those that `programmer give` can give to.
    users: Option<users::Users>,
    link: Link,
    /// The tempo of each speed master that was last set here, and when.
    set_tempos: [Option<(Instant, u16)>; SPEED_MASTERS],
    /// Which show it is, for the engine.
    id: Option<String>,
    sent: Sent,
    /// As the engine last told.
    universes: Vec<i64>,
    editor: Editor,
    /// Kept, as a control page asks often and big shows have many values.
    linked: RefCell<Option<Linked>>,
    /// Of those who have used the Gels part.
    gel_choices: Vec<(Person, GelChoice)>,
    /// What the Gels part was told, as the colours take long to work out.
    gels_built: RefCell<HashMap<GelsOf, Arc<Value>>>,
    /// Also the scores, each with the patch that it was worked out for.
    gels_scored: RefCell<HashMap<ScoreOf, (Units, Arc<Value>)>>,
    raw_built: RefCell<RawBuilt>,
    /// The last copy for [`Runner::group_sheet_job`], by the show, revision
    /// and list that it is of.
    sheet_copy: RefCell<Option<(SheetAt, Arc<SheetCopy>)>>,
    /// The places and dimmers of the patch, for [`Runner::picture`], by the
    /// revision that they are for.
    places: RefCell<Option<(u64, Renderer)>>,
    /// The show as last loaded or saved.
    saved: Show,
    saved_pages: Vec<Page>,
    /// See [`Hands::worth`].
    saved_hands: Hands,
    /// The canvas. The show in the editor has none.
    pages: Vec<Page>,
    /// Goes up with every change of the pages, also over a restart.
    pages_count: u64,
    macros_run: u64,
    /// Tells the runs of macros apart, see [`InMacro::run`].
    runs: u64,
    /// The place of the current song, and the setlist as it was then. It is not
    /// saved.
    song: Option<(usize, Vec<Song>)>,
    /// Another for each show that is opened, and the same when it is saved, also
    /// under another name. So a page knows whether numbers still mean the same.
    opened: u64,
    /// The macros that go on later.
    waiting: Vec<Waiting>,
    /// The timelines that have been played, by id, see
    /// [`Runner::run_timelines`].
    players: BTreeMap<String, Player>,
    /// What is recorded into a timeline now.
    recording: Option<timeline::Pass>,
    /// What is to be said about a recording where no reply says it.
    recording_news: Vec<String>,
    /// What the engine was last told that plays, for its backups.
    told_playing: Option<Vec<String>>,
    /// The id of the timeline whose event or macro is run now.
    running_timeline: Option<String>,
    /// What a page is told of the calendar, see [`Runner::calendar_view`].
    calendar_told: calendar::Told,
    /// The file of the outside calendar, see [`Runner::follow_outside`].
    outside: outside::Watch,
    /// What went wrong with the link when the show got another name.
    link_note: Option<String>,
    /// How a link is read, and within what.
    fetch: (outside_link::Fetch, outside_link::Limits),
    /// What went wrong last in one that had waited, and how many times.
    wrong: (u64, String),
    /// Of the plugins, by name. The show in the editor has none.
    settings: BTreeMap<String, Settings>,
    saved_settings: BTreeMap<String, Settings>,
    /// How many times they have changed.
    settings_count: u64,
    /// What the engine has as the level of each variable, from number 1. It does
    /// not tell, so `None` if an engine that was playing already has it.
    levels: [Option<u16>; VARIABLES as usize],
    /// The variables that there were when the engine was last told.
    variables: BTreeSet<u16>,
    /// For release, and for cues without their own timing.
    fade: FadeSettings,
    /// The inputs that are down, mapped or not, each with the button that it
    /// pressed. Nothing if it pressed none, or one in another show.
    down: BTreeMap<String, Option<Control>>,
    /// Whether what is done now comes from an input or a user on the network.
    from_input: bool,
    /// The MIDI inputs that hold each `cc:` and `note:` at 0.5 or more.
    holds: BTreeMap<String, BTreeSet<Arc<str>>>,
    /// The MIDI inputs of the computer, as they were last told.
    midi: midi::View,
    // Machine-local, never restored from a show.
    msc_inputs: BTreeMap<String, u8>,
    msc_last: BTreeMap<String, MscRecent>,
    msc_send: Option<(String, u8)>,
    msc_output: Option<crate::msc::Output>,
    msc_seen: BTreeMap<u64, Option<String>>,
    /// What moved last on a used MIDI input, and on which.
    moved: Option<Moved>,
    /// What was said to be wrong with MIDI, and still is.
    midi_said: BTreeSet<String>,
    /// The sound inputs that there are, what was said to be wrong with the used
    /// one, and what is heard of it.
    sound: sound::View,
    sound_said: BTreeSet<String>,
    /// What the beat of the sound is taken at: 0.5, 1 or 2 times its tempo.
    /// Not saved, as on the page.
    sound_scale: f64,
    ear: Option<Ear>,
    /// What finds the level that is followed, the last level that it gave, and
    /// when sound last came for it.
    follower: Option<sound::Follower>,
    level_heard: u16,
    heard_at: Option<Instant>,
    watch: Watch,
    /// Whether the used input is not there or cannot be used.
    input_lost: bool,
    /// The variable that was last set from the sound.
    followed: Option<u16>,
    /// That variable, once it is at 0 as no input is chosen. Then what else
    /// sets it stays.
    rested: Option<u16>,
}

/// The gesture of all faders of inputs, so that a macro that is recorded keeps
/// only the last of their moves. The faders make no undo steps.
const FADERS: u64 = 1 << 62;

/// The most inputs that are not buttons whose being down is kept, as any number
/// of OSC paths can come over the network. It is more than MIDI has.
const MAX_DOWN: usize = 10_000;

/// The folder of the show in the file `show`.
fn folder_of(show: &Path) -> &Path {
    match show.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    }
}

/// The error of the first of these that may not be done, and its place.
fn all_may(
    lines: &[String],
    may: &impl Fn(&str) -> Result<(), String>,
) -> Result<(), (usize, String)> {
    for (i, line) in lines.iter().enumerate() {
        if let Err(e) = may(line) {
            let line = outside_link::shown(line);
            let e = format!("command {} ({line}): {e}. Nothing was done", i + 1);
            return Err((i, e));
        }
    }
    Ok(())
}

/// What a network that is off leaves untried.
const NOT_CABLES: &str = "This tries Lumora, not the cables: to try those, unplug one";
/// How often it is said again that a network is off.
const REMIND_OFF: Duration = Duration::from_secs(10);

fn off_text(network: usize) -> String {
    format!(
        "NETWORK {} IS OFF: nothing is sent on it until network {} on or a restart",
        network + 1,
        network + 1
    )
}

/// What has been seen of the networks, and what the person at the computer has
/// not seen yet.
struct Watch {
    failures: [u64; 2],
    /// What failed on each, and which was turned on again.
    unseen: [Option<String>; 3],
    /// What was unseen when `networks` last listed it.
    listed: Option<[Option<String>; 3]>,
    /// Not yet told in the terminal.
    news: Vec<String>,
    restored: Option<String>,
    off: Option<usize>,
    reminded: Instant,
}

impl Watch {
    fn new() -> Watch {
        Watch {
            failures: [0; 2],
            unseen: Default::default(),
            listed: None,
            news: Vec::new(),
            restored: None,
            off: None,
            reminded: Instant::now(),
        }
    }
}

/// Whether a user on the network with this right may give this command.
fn may_do(name: &str, right: Right, line: &str, taken: &Taken) -> Result<(), String> {
    match apps::needs_beside(line, taken)? {
        needs if needs <= right => Ok(()),
        needs => Err(format!(
            "this needs the right to {}, and {name} may only {}",
            needs.word(),
            right.word()
        )),
    }
}

/// Whether these words after `timeline` start or end a recording.
fn is_record(words: &str) -> bool {
    let words: Vec<&str> = words.split_whitespace().collect();
    // `timeline add record` names a new one.
    matches!(words[..], [which, "record"] | [which, "record", "off"] if which != "add")
}

/// Whether what was recorded is to be in its timeline before this line is
/// done: it takes back, saves or leaves the show, or changes a timeline.
fn ends_recording(line: &str) -> bool {
    let (word, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    match word {
        "undo" | "save" | "open" | "open!" | "new" | "new!" | "q" | "q!" => true,
        // Without a word it only lists.
        "earlier" | "earlier!" => !rest.trim().is_empty(),
        "timeline" => actions::changes_timeline(line) && !is_record(rest),
        "delete" => actions::changes_timeline(line),
        _ => false,
    }
}

fn no_position(number: u8, called: &str) -> String {
    format!("timecode track {number} has no position, so {called} has no time to record at")
}

fn no_light(job: &Waiting) -> String {
    let frame = &job.frames[0];
    let by = match job.timeline {
        Some(_) => "a timeline",
        None => "the calendar",
    };
    format!(
        "{} of {by} stopped at step {} of {}: this computer does not have the light",
        frame.name,
        frame.at,
        frame.lines.len()
    )
}

/// Whether an input may have this done for it by a macro or a song: what a
/// macro can be given, and nothing with files, programs or where the light is
/// sent.
fn input_may(line: &str, taken: &Taken) -> bool {
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    actions::is_step_beside(&line, taken) && apps::needs_beside(&line, taken).is_ok()
}

/// The most blocks and samples of the sound that are taken in at a time, so
/// that all else gets its turn. One block can take it over the samples.
const HEARD_BLOCKS: usize = 64;
const HEARD_SAMPLES: usize = 1 << 15;
/// After so long without sound, the level that is followed is 0.
/// The level of a sound input that gives nothing, in dB.
const NO_LEVEL: i8 = -60;
/// How long the peak of the level of an LTC source is shown.
const LEVEL_HELD: Duration = Duration::from_millis(300);

/// How often timelines that play are looked at.
const TIMELINES: Duration = Duration::from_millis(10);
const STALE: Duration = Duration::from_millis(500);
/// Sound is heard for this long after it last came, which is longer than the
/// program waits before it takes in more.
const HEARD: Duration = Duration::from_secs(3);

/// What is heard of the sound input of the show.
struct Ear {
    name: String,
    stream: u64,
    rate: u32,
    /// The sample that comes next, and the one that the frames began with.
    next: u64,
    from: u64,
    frames: Frames,
    tracker: Tracker,
    /// Frames that were taken in.
    count: u64,
    /// How many samples up to now are zeros.
    zeros: u64,
    /// The beat last sent, as [`scaled`] takes it.
    last: Option<f64>,
    /// When the last block came.
    came: Instant,
}

impl Ear {
    fn new(name: &str, block: &sound::Block) -> Ear {
        let frames = Frames::new(block.rate);
        let tracker = Tracker::new(frames.rate());
        Ear {
            name: name.to_string(),
            stream: block.stream,
            rate: block.rate,
            next: block.first,
            from: block.first,
            frames,
            tracker,
            count: 0,
            zeros: 0,
            last: None,
            came: Instant::now(),
        }
    }

    /// Whether this goes on where the last block ended.
    fn goes_on(&self, name: &str, block: &sound::Block) -> bool {
        (&*self.name, self.stream, self.rate, self.next)
            == (name, block.stream, block.rate, block.first)
    }

    /// Take in a block. Returns what it sounds like, about four times a second,
    /// scaled by `factor` as [`scaled`] does, and when the sound was heard that
    /// this goes by.
    fn hear(&mut self, block: &sound::Block, factor: f64) -> Vec<(Estimate, Instant)> {
        self.came = Instant::now();
        self.next += block.samples.len() as u64;
        for &v in &block.samples {
            self.zeros = if v == 0.0 { self.zeros + 1 } else { 0 };
        }
        let every = (self.frames.rate() / 4.0).round().max(1.0) as u64;
        let mut found = Vec::new();
        for frame in self.frames.push(&block.samples) {
            self.tracker.add(frame);
            self.count += 1;
            if !self.count.is_multiple_of(every) {
                continue;
            }
            if let Some(estimate) = self.tracker.estimate() {
                // The end of the frame is in this block.
                let into = (self.from + frame.end).saturating_sub(block.first);
                let into = Duration::from_secs_f64(into as f64 / f64::from(self.rate));
                // `scaled` takes the beat as a time from the start of the sound,
                // so that the one it goes on from is the same beat.
                let end = (self.from + frame.end) as f64 / f64::from(self.rate);
                let absolute = Estimate {
                    tempo: estimate.tempo,
                    beat: end - estimate.beat,
                };
                let shown = scaled(absolute, factor, self.last);
                self.last = Some(shown.beat);
                let before = Estimate {
                    tempo: shown.tempo,
                    beat: end - shown.beat,
                };
                found.push((before, block.at + into));
            }
        }
        found
    }

    fn silent(&self) -> bool {
        self.zeros >= sound::ZEROS_S * u64::from(self.rate)
    }

    /// Whether something else than zeros came in the last second of sound, and
    /// lately.
    fn heard(&self) -> bool {
        let within = (self.next - self.from).min(u64::from(self.rate));
        self.zeros < within && self.came.elapsed() < HEARD
    }
}

/// Whether these words after `song` play a song, and do not change the setlist.
fn is_song_order(words: &str) -> bool {
    let words: Vec<&str> = words.split_whitespace().collect();
    matches!(words[..], ["next"] | ["back"] | ["go", _])
}

/// Where the song at `at` in `old` is in `new`, or the one before it if it is
/// gone.
fn moved(old: &[Song], at: usize, new: &[Song]) -> Option<usize> {
    let same = |(a, b): &(&Song, &Song)| a == b;
    let start = old.iter().zip(new).take_while(same).count();
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(same)
        .count();
    // Before or after all that changed.
    if at < start {
        return Some(at);
    }
    if old.len() - at <= end {
        return Some(new.len() - (old.len() - at));
    }
    // Only it was changed, such as its name.
    if old.len() == new.len() && start == at && end == old.len() - at - 1 {
        return Some(at);
    }
    // It is elsewhere if songs were moved, not if some were taken out.
    let found = new.iter().enumerate();
    let found = found.filter(|(_, song)| new.len() >= old.len() && **song == old[at]);
    let found = found.map(|(i, _)| i).min_by_key(|i| i.abs_diff(at));
    // Only taken out.
    found.or_else(|| at.checked_sub(1).filter(|_| start == at))
}

/// Seconds, for people.
fn short(wait: Duration) -> f64 {
    (wait.as_secs_f64() * 100.0).round() / 100.0
}

fn text(e: impl Display) -> String {
    e.to_string()
}

impl Runner {
    /// Load a rig where every fixture uses the same profile.
    pub fn load(
        patch: &str,
        fixtures: &str,
        profile: &str,
        show: &str,
        fade_us: i64,
    ) -> Result<Runner, String> {
        let profile = Profile::loads(profile).map_err(|e| format!("profile: {e}"))?;
        let types = Types::from([("unit".to_string(), profile)]);
        let rig = Rig::of_one_type(patch, fixtures, "unit", types)?;
        Runner::open(rig, show, fade_us)
    }

    /// Open a show. It uses the units of `rig` until it has a patch of its own.
    /// Every cue is tried first, so a cue that cannot play is found here and not
    /// in a show.
    pub fn open(rig: Rig, show: &str, fade_us: i64) -> Result<Runner, String> {
        let mut show = Show::loads(show)?;
        let patch = show.patch.clone().unwrap_or_else(|| rig.units.clone());
        editor::upgrade_recipe_cache(&mut show, &patch, &rig.types)?;
        check_show(&show, &patch, &rig.types)?;
        let fade = FadeSettings {
            delay_us: 0,
            up_us: fade_us,
            down_us: fade_us,
            curve: Curve::Linear,
        };
        if fade_us < 0 {
            return Err("fade time must not be negative".into());
        }
        let tempos = std::array::from_fn(|at| show.speed_tempo(at as u16 + 1));
        let pages = std::mem::take(&mut show.pages);
        let settings = persisted_settings(&std::mem::take(&mut show.plugins));
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        static OPENED: AtomicU64 = AtomicU64::new(0);
        let count = OPENED.fetch_add(1, Ordering::Relaxed);
        let mut runner = Runner {
            user: None,
            dry: false,
            exact: false,
            unsure: false,
            skipped: Vec::new(),
            unsent: false,
            lights: BTreeMap::new(),
            real: None,
            laid: Vec::new(),
            tried: 0,
            seats: HashMap::new(),
            users: None,
            // Unlike those of an earlier start too.
            opened: since.as_ref().map_or(0, |t| t.as_millis() as u64) + count,
            saved_pages: pages.clone(),
            saved_hands: Hands::default(),
            saved_settings: settings.clone(),
            settings,
            settings_count: 0,
            levels: [Some(u16::MAX); VARIABLES as usize],
            variables: show.variables.iter().map(|(n, _)| n).collect(),
            pages,
            macros_run: 0,
            runs: 0,
            song: None,
            waiting: Vec::new(),
            wrong: (0, String::new()),
            calendar_told: calendar::Told::default(),
            players: BTreeMap::new(),
            recording: None,
            recording_news: Vec::new(),
            told_playing: None,
            running_timeline: None,
            outside: outside::Watch::default(),
            link_note: None,
            fetch: (outside_link::over_https(), Default::default()),
            pages_count: since.map_or(1, |t| t.as_millis() as u64),
            link: Link::Here(Box::new(Stage::new()?)),
            set_tempos: [None; SPEED_MASTERS],
            id: None,
            sent: Sent::default(),
            universes: Vec::new(),
            saved: Show {
                hands: Hands::default(),
                ..show.clone()
            },
            editor: Editor::new(rig, show),
            down: BTreeMap::new(),
            from_input: false,
            timecode: tracks::Running::default(),
            ltc: BTreeMap::new(),
            ltc_level: BTreeMap::new(),
            sound_channels: BTreeMap::new(),
            cards: Vec::new(),
            artnet_wrong: BTreeSet::new(),
            timecode_since: None,
            holds: BTreeMap::new(),
            midi: midi::View::default(),
            msc_inputs: BTreeMap::new(),
            msc_last: BTreeMap::new(),
            msc_send: None,
            msc_output: None,
            msc_seen: BTreeMap::new(),
            moved: None,
            midi_said: BTreeSet::new(),
            sound: sound::View::default(),
            sound_said: BTreeSet::new(),
            sound_scale: 1.0,
            ear: None,
            follower: None,
            level_heard: 0,
            heard_at: None,
            watch: Watch::new(),
            input_lost: false,
            followed: None,
            rested: None,
            linked: RefCell::new(None),
            gel_choices: Vec::new(),
            gels_built: RefCell::default(),
            gels_scored: RefCell::default(),
            raw_built: RefCell::default(),
            sheet_copy: RefCell::new(None),
            places: RefCell::new(None),
            fade,
        };
        runner.editor.fade = fade;
        runner.saved_hands = runner.editor.hands().worth();
        runner.tell(0, false)?;
        runner.set_tempos(tempos, 0)?;
        Ok(runner)
    }

    /// Go over to an engine that runs as a program of its own. If it already
    /// plays, from an earlier desk, it goes on, and its values come here.
    pub fn connect(&mut self, client: Client) -> Result<(), String> {
        let tempos = self.tempos(0);
        let loaded = client.welcome.loaded;
        self.link = Link::There(Box::new(client));
        self.go_over(loaded, tempos, true)
    }

    /// Get what a `loaded` engine has, and tell it what differs here.
    fn go_over(&mut self, loaded: bool, tempos: Tempos, restart: bool) -> Result<(), String> {
        self.sent = Sent::default();
        if loaded {
            let Answer::Programmer(values) = self.link.ask(Ask::Programmer, 0)? else {
                return Err(ODD.into());
            };
            let values = values.into_iter().map(|(u, a, v)| ((u, a), v));
            match restart {
                true => self.editor.hold(values.collect()),
                false => self.editor.take_live(values.collect()),
            }
        }
        if loaded {
            self.levels = [None; VARIABLES as usize];
            // So that only what differs is sent, and taps go on.
            self.sent.sources = Some(sources(&self.look(0)?));
        }
        self.tell(0, false)?;
        if !loaded {
            self.set_tempos(tempos, 0)?;
            self.send_levels(0)?;
        }
        self.tell_settings();
        Ok(())
    }

    /// Whether the engine offers its state to backups.
    pub fn offers(&self) -> bool {
        matches!(&self.link, Link::There(client) if client.welcome.offer.is_some())
    }

    /// Let an engine that waits take back the light from its backup, see
    /// [`Request::MainTake`]. What is live there comes here.
    pub fn main_take(&mut self, anyway: bool) -> Result<String, String> {
        if !self.offers() {
            return Err("this computer offers nothing to backups, so it does not wait".into());
        }
        let Link::There(client) = &self.link else {
            return Err(ODD.into());
        };
        let text = match client.request(&Request::MainTake { anyway })? {
            Answer::Done => "TAKEN BACK from the backup, which follows again".to_string(),
            Answer::Alone(why) => format!(
                "!!! NOTHING WAS TAKEN FROM THE BACKUP: {why}. This computer now sends what it has. CHECK THE BACKUP COMPUTER: if it still sends, it and this one send at once"
            ),
            _ => return Err(ODD.into()),
        };
        // What was taken over has none laid over it.
        self.lights.clear();
        let tempos = self.tempos(0);
        self.go_over(true, tempos, false)
            .map_err(|e| format!("{text}. But the desk did not get all of the engine: {e}"))?;
        Ok(text)
    }

    /// The networks of the engine that sends, if it answers.
    fn networks(&self) -> Option<Networks> {
        let Link::There(client) = &self.link else {
            return None;
        };
        if client.welcome.send.is_none() || client.is_lost() {
            return None;
        }
        match self.link.ask(Ask::Networks, 0) {
            Ok(Answer::Networks(networks)) => Some(networks),
            _ => None,
        }
    }

    pub fn sending_card(&self) -> Option<std::net::Ipv4Addr> {
        let Link::There(client) = &self.link else {
            return None;
        };
        client.welcome.send.as_ref().map(|s| s.interface)
    }

    pub fn keep_output(&self) -> Result<(), String> {
        let Link::There(client) = &self.link else {
            return Err(LOST.into());
        };
        client.request(&Request::KeepOutput)?;
        Ok(())
    }

    pub fn change_output(&mut self, change: crate::sending::Change) -> Result<String, String> {
        use crate::sending::Change;
        use lumora_engine::wire::{Second, Send};
        let Link::There(client) = &mut self.link else {
            return Err(LOST.into());
        };
        let target = match change {
            Change::Off => None,
            Change::On(interface, second) => Some(Send {
                interface,
                to: None,
                priority: 100,
                second: second.map(|interface| Second {
                    interface,
                    to: None,
                }),
            }),
        };
        client.request(&Request::Output(target.clone()))?;
        client.welcome.send = target.clone();
        self.watch = Watch::new();
        let Some(send) = target else {
            return Ok("Not sending".into());
        };
        let saved = crate::folders::home().and_then(|home| {
            crate::autosave::write_private(&home.join("last-card"), &send.interface.to_string())
                .map_err(|e| e.to_string())
        });
        let mut text = format!("Sending {send}");
        if let Err(e) = saved {
            text.push_str(&format!(". Cannot remember the card: {e}"));
        }
        Ok(text)
    }

    /// Turn a network off or on, see [`Request::Network`]. Only call this for
    /// the person at the computer.
    pub fn switch_network(&mut self, network: u8, on: bool) -> Result<String, String> {
        let Link::There(client) = &self.link else {
            return Err("nothing is sent, so there is no network to try".into());
        };
        client.request(&Request::Network { network, on })?;
        let number = network + 1;
        self.watch.restored = None;
        self.watch.off = (!on).then_some(network.into());
        self.watch.reminded = Instant::now();
        Ok(match on {
            true => format!("Network {number} is on"),
            false => format!("{}. {NOT_CABLES}", off_text(network.into())),
        })
    }

    /// Look at the networks. Returns what to tell the person at the computer.
    /// Call this now and then.
    pub fn watch_networks(&mut self) -> Vec<String> {
        if let Some(now) = self.networks() {
            self.note_networks(&now);
        }
        std::mem::take(&mut self.watch.news)
    }

    /// The person at the computer has been shown what `networks` last said.
    /// Call this only once it has been.
    pub fn networks_seen(&mut self) {
        let Some(listed) = self.watch.listed.take() else {
            return;
        };
        for (unseen, listed) in self.watch.unseen.iter_mut().zip(listed) {
            if *unseen == listed {
                *unseen = None;
            }
        }
    }

    /// Keep what is new of the networks, also what there is to tell.
    fn note_networks(&mut self, now: &Networks) {
        let watch = &mut self.watch;
        let news = &mut watch.news;
        for (n, network) in now.list.iter().enumerate().take(2) {
            if network.failures != watch.failures[n] && network.failures > 0 {
                let why = network.problem.as_deref().unwrap_or("it failed");
                let text = format!("NETWORK {} HAS FAILED: {why}", n + 1);
                if watch.unseen[n].is_none() {
                    news.push(format!("!!! {text}"));
                }
                watch.unseen[n] = Some(text);
            }
            watch.failures[n] = network.failures;
        }
        if now.restored != watch.restored {
            if let Some(text) = &now.restored {
                news.push(format!("!!! {text}"));
                watch.unseen[2] = Some(text.clone());
            }
            watch.restored = now.restored.clone();
        }
        let off = now.list.iter().position(|n| n.off);
        if let Some(n) = off {
            if watch.off != off || watch.reminded.elapsed() >= REMIND_OFF {
                news.push(format!("!!! {}", off_text(n)));
                watch.reminded = Instant::now();
            }
        } else if let Some(n) = watch.off {
            news.push(format!("Network {} is on again", n + 1));
        }
        watch.off = off;
    }

    /// `networks`
    fn networks_text(&mut self) -> String {
        let Some(now) = self.networks() else {
            return "nothing is sent, so there is no network. Start Lumora with --send".into();
        };
        self.note_networks(&now);
        let lines = now.list.iter().enumerate().map(|(n, network)| {
            let option = ["--interface", "--second"][n.min(1)];
            let sends = match () {
                () if network.off => "OFF, turned off here",
                () if !network.works => "DOES NOT WORK",
                () if !now.sending => "sends nothing now",
                () => "sends",
            };
            let problem = network.problem.as_deref();
            let problem = problem.map_or("no problem".into(), |p| format!("last problem: {p}"));
            let heard = match network.heard {
                Some(true) => ". The backup is heard on it",
                Some(false) => ". No backup is heard on it",
                None => "",
            };
            let address = network.address;
            format!(
                "network {} ({option}) {address}: {sends}, {problem}{heard}",
                n + 1
            )
        });
        let mut lines: Vec<String> = lines.collect();
        lines.extend(now.restored.clone());
        let unseen = self.watch.unseen.iter().flatten();
        lines.extend(unseen.map(|u| format!("not seen before: {u}")));
        self.watch.listed = Some(self.watch.unseen.clone());
        if now.list.len() > 1 {
            lines.push(format!(
                "network 1 off or network 2 off tries the other one alone. {NOT_CABLES}"
            ));
        }
        lines.join("\n")
    }

    /// The networks for the page, and what is loud on all of it.
    fn networks_view(&self) -> Value {
        let Some(now) = self.networks() else {
            return Value::Null;
        };
        let off = now.list.iter().position(|n| n.off).map(off_text);
        let unseen = self.watch.unseen.iter().flatten().cloned();
        let unseen: Vec<String> = unseen.collect();
        let seen = (!unseen.is_empty())
            .then(|| format!("{}. Type networks to say it is seen", unseen.join(". ")));
        let alarm: Vec<String> = off.into_iter().chain(seen).collect();
        let row = |(n, network): (usize, &Network)| {
            json!({
                "number": n + 1,
                "address": network.address.to_string(),
                "off": network.off,
                "sends": now.sending && !network.off && network.works,
                "works": network.works,
                "problem": network.problem,
                "heard": network.heard,
            })
        };
        json!({
            "list": now.list.iter().enumerate().map(row).collect::<Vec<_>>(),
            "unseen": !unseen.is_empty(),
            "alarm": (!alarm.is_empty()).then(|| alarm.join(". ")),
            "note": NOT_CABLES,
        })
    }

    /// How many backups follow, whether the one that sends is ready, and
    /// whether the engine holds back, if it offers its state and answers.
    pub fn backups(&self) -> Option<(usize, Option<Readiness>, Standby)> {
        if !self.offers() {
            return None;
        }
        match self.link.ask(Ask::Backups, 0) {
            Ok(Answer::Backups {
                follow,
                ready,
                main,
            }) => Some((follow, ready, main)),
            _ => None,
        }
    }

    /// What of this show, which has not yet gone over to another engine, is not
    /// as in the engine that has `stage` and looks like `look`. Taking that
    /// engine over changes the light there.
    pub fn differs(&self, stage: &Edit, look: &Look) -> Vec<&'static str> {
        let Link::Here(own) = &self.link else {
            return Vec::new();
        };
        let own = own.loaded().edit();
        let show = self.editor.show();
        let speeds = (1..).zip(sources(look));
        let speeds = speeds
            .into_iter()
            .any(|(n, source)| show.speed(n).source != source);
        [
            (own.patch != stage.patch, "the patch"),
            (own.lists != stage.lists, "the cue lists"),
            (own.routes != stage.routes, "where the universes go"),
            (own.masters != stage.masters, "the masters"),
            (own.library != stage.library, "effects and presets"),
            (speeds, "what speed masters follow"),
        ]
        .into_iter()
        .filter_map(|(differs, what)| differs.then_some(what))
        .collect()
    }

    /// Give the engine the show file, for its backups.
    pub fn offer_file(&self, text: &str) -> Result<(), String> {
        match &self.link {
            Link::Here(_) => Ok(()),
            // Before a large text is copied for nothing.
            Link::There(client) if client.is_lost() => Err(LOST.into()),
            Link::There(client) => {
                let request = Request::ShowFile(text.to_string());
                client.request(&request).map(|_| ())
            }
        }
    }

    /// Go over to the engine that has started again after a crash, if that is
    /// what has happened. It has gone on by itself; here it gets what it may have
    /// missed. Call this now and then.
    pub fn reconnect(&mut self) -> bool {
        let Link::There(client) = &self.link else {
            return false;
        };
        let Some(client) = client.is_lost().then(|| client.again()).flatten() else {
            return false;
        };
        self.link = Link::There(Box::new(client));
        self.watch.failures = [0; 2];
        self.sent = Sent::default();
        // The engine let go of them when the desk was lost.
        self.lights.clear();
        self.laid.clear();
        self.told_playing = None;
        self.tell_settings();
        let look = self.look(0).ok();
        self.sent.sources = look.as_ref().map(sources);
        // Levels and tempos after the last that the engine kept are lost there.
        self.tell(0, false).is_ok()
            && self.send_levels(0).is_ok()
            && look.is_some_and(|look| self.send_lost_tempos(&look, 0).is_ok())
    }

    /// Set the tempos that were set here lately and that the engine does not
    /// have. No beat starts anew.
    fn send_lost_tempos(&mut self, look: &Look, now_us: i64) -> Result<(), String> {
        for ((number, set), has) in (1..).zip(self.set_tempos).zip(&look.speed_masters) {
            let hand = self.editor.show().speed(number).source == TempoSource::Hand;
            let lost = set.filter(|(at, tempo)| at.elapsed() < LATELY && *tempo != has.tempo);
            if let Some((_, tempo)) = lost.filter(|_| hand) {
                self.link
                    .act(to_master(number, Rhythm::Tempo(tempo)), now_us)?;
            }
        }
        Ok(())
    }

    /// Give the engine the tempo of every speed master, so that none is left
    /// from another show. It takes one only for a master that follows no source.
    fn set_tempos(&mut self, tempos: Tempos, now_us: i64) -> Result<(), String> {
        for (number, tempo) in (1..).zip(tempos) {
            let source = self.editor.show().speed(number).source;
            let hand = Rhythm::Source(TempoSource::Hand);
            self.link.act(to_master(number, hand), now_us)?;
            self.link
                .act(to_master(number, Rhythm::Tempo(tempo)), now_us)?;
            if source != TempoSource::Hand {
                let what = to_master(number, Rhythm::Source(source));
                self.link.act(what, now_us)?;
            }
            self.set_tempos[usize::from(number - 1)] = Some((Instant::now(), tempo));
        }
        Ok(())
    }

    /// The tempos now, or those of the show if the engine does not say.
    fn tempos(&self, now_us: i64) -> Tempos {
        let look = match &self.link {
            Link::Here(_) => None,
            Link::There(_) => self.look(now_us).ok(),
        };
        std::array::from_fn(|at| {
            let number = at as u16 + 1;
            match (&self.link, &look) {
                (Link::Here(stage), _) => stage.speed_tempo(number),
                (_, Some(look)) => look.speed_masters[at].tempo,
                _ => self.editor.show().speed_tempo(number),
            }
        })
    }

    /// Tap a speed master, say that this is its beat 1, or set its tempo.
    fn rhythm(&mut self, number: u16, what: Rhythm, now_us: i64) -> Result<String, String> {
        let at = usize::from(number - 1);
        let answer = self.link.act(to_master(number, what), now_us)?;
        let tempo = match (what, answer) {
            (Rhythm::One, _) => return Ok("this is beat 1".into()),
            (Rhythm::Tap, Answer::Tapped(false)) => {
                return Ok("beat is here, tap on to set the tempo".into())
            }
            (Rhythm::Tempo(tempo), _) => tempo,
            _ => self.tempos(now_us)[at],
        };
        self.set_tempos[at] = Some((Instant::now(), tempo));
        Ok(format!("tempo {} BPM", f64::from(tempo) / SPEED_UNIT))
    }

    /// `speedmaster NUMBER` and what to do with it.
    fn speed_master(&mut self, words: &str, now_us: i64) -> Result<String, String> {
        let args: Vec<&str> = words.split_whitespace().collect();
        if let [number, what] = args[..] {
            if !matches!(what, "name" | "sync") {
                let number = show::speed_number(number)?;
                let what = match what {
                    "tap" => Rhythm::Tap,
                    "one" => Rhythm::One,
                    bpm => Rhythm::Tempo(editor::tempo(bpm)?),
                };
                let reply = self.rhythm(number, what, now_us)?;
                return Ok(format!("speed master {number}: {reply}"));
            }
        }
        let reply = self.change("speedmaster", words, now_us)?;
        // Also when the show had it already, as a plugin can have changed it.
        if let [number, "sync", _] = args[..] {
            let number = show::speed_number(number)?;
            let source = self.editor.show().speed(number).source;
            self.link
                .act(to_master(number, Rhythm::Source(source)), now_us)?;
        }
        Ok(reply)
    }

    /// Give the engine the level of every number that is known here, also of
    /// those without a variable, as it may have some from before. It cannot
    /// forget one.
    fn send_levels(&mut self, now_us: i64) -> Result<(), String> {
        for (number, level) in (1..=VARIABLES).zip(self.levels) {
            if let Some(level) = level {
                self.link.act(Do::Variable(number, level), now_us)?;
            }
        }
        Ok(())
    }

    fn set_level(&mut self, number: u16, level: u16, now_us: i64) -> Result<(), String> {
        self.link.act(Do::Variable(number, level), now_us)?;
        self.levels[usize::from(number - 1)] = Some(level);
        Ok(())
    }

    /// Whether variable `number` is still the one that a page means: with this
    /// `name`, in the show that was `opened` when it was chosen. A level may
    /// come after another show is opened, which has its own variables.
    pub fn is_variable(
        &self,
        number: u16,
        name: Option<&str>,
        opened: Option<u64>,
    ) -> Result<(), String> {
        // Only Follow the music of the page says a name. It and this would take
        // turns.
        let followed = self.sound_follow().map(|f| f.variable);
        if opened.is_some_and(|o| o != self.opened) {
            return Err(format!("no variable {number}: another show is open"));
        }
        let variables = &self.editor.show().variables;
        match name {
            Some(name) if !variables.iter().any(|v| v.0 == number && v.1 == name) => {
                Err(format!("no variable {number} named {name}"))
            }
            Some(name) if followed == Some(number) => Err(format!(
                "Lumora follows the sound into {name} itself: sound follow off ends that"
            )),
            _ => Ok(()),
        }
    }

    /// Set the level of a variable that there is, as a fader does, 65535 being
    /// 100 %. Unlike the command it is not recorded.
    pub fn set_variable(&mut self, number: u16, level: u16, now_us: i64) -> Result<(), String> {
        self.unlimited("the variables")?;
        if !self
            .editor
            .show()
            .variables
            .iter()
            .any(|(n, _)| n == number)
        {
            return Err(format!("no variable {number}"));
        }
        self.by_hand(number)?;
        if let Link::Here(stage) = &mut self.link {
            stage.advance(now_us)?;
        }
        self.set_level(number, level, now_us)?;
        self.calculate(now_us)
    }

    /// Refuse to set one that is calculated.
    fn by_hand(&self, number: u16) -> Result<(), String> {
        match self.editor.show().variables.calculation(number) {
            None => Ok(()),
            Some(text) => Err(format!(
                "variable {number} is calculated as {text}, so it cannot be set"
            )),
        }
    }

    /// Give the engine the level of each calculated variable that has changed.
    fn calculate(&mut self, now_us: i64) -> Result<(), String> {
        let levels = self.editor.show().variables.levels(&self.levels);
        for (number, level) in levels {
            let at = usize::from(number - 1);
            match level {
                Some(level) if self.levels[at] != Some(level) => {
                    self.set_level(number, level, now_us)?
                }
                Some(_) => {}
                // The engine keeps what it has, which is not known here.
                None => self.levels[at] = None,
            }
        }
        Ok(())
    }

    /// Whether the show that a page means is still open: the one that was
    /// `opened`, if it says which.
    pub fn is_show(&self, opened: Option<u64>) -> Result<(), String> {
        match opened {
            Some(o) if o != self.opened => Err("another show is open".into()),
            _ => Ok(()),
        }
    }

    /// Say where a tempo source is, see [`Do::Sync`]. Unlike a command it is
    /// not recorded.
    pub fn sync(&mut self, at: Timing, now_us: i64) -> Result<(), String> {
        self.unlimited("the tempo")?;
        // A page sends it too, and the two would take turns.
        if let Some(name) = self.midi_clock().filter(|_| at.source == TempoSource::Midi) {
            return Err(format!(
                "Lumora reads the MIDI clock itself, from {name}: midi clock off ends that"
            ));
        }
        if let Some(name) = self
            .sound_input()
            .filter(|_| at.source == TempoSource::Sound)
        {
            return Err(format!(
                "Lumora hears the beat itself, from {name}: sound input off ends that"
            ));
        }
        self.link.act(Do::Sync(at), now_us).map(drop)
    }

    /// `variable NAME PERCENT`, which makes the variable if there is none,
    /// `variable NAME new`, which only makes it, and `variable NAME off`.
    fn variable(&mut self, words: &str, now_us: i64) -> Result<String, String> {
        if words.split_whitespace().any(|w| w == "=") {
            return self.change("variable", words, now_us);
        }
        if words.split_whitespace().next_back() == Some("new") {
            let reply = self.change("variable", words, now_us)?;
            // The new one has the highest number.
            let made = self.editor.show().variables.iter().last();
            let number = made.ok_or("the variable is gone")?.0;
            self.set_level(number, u16::MAX, now_us)?;
            return Ok(reply);
        }
        let found = words.rsplit_once(char::is_whitespace);
        let level = found.and_then(|(name, level)| Some((name, percent(level)?)));
        let Some((name, level)) = level else {
            // Removing, or wrong.
            return self.change("variable", words, now_us);
        };
        let number = match self.editor.show().variables.find(name) {
            Some(number) => {
                self.by_hand(number)?;
                number
            }
            None => {
                self.change("variable", words, now_us)?;
                let made = self.editor.show().variables.find(name);
                made.ok_or("the variable is gone")?
            }
        };
        self.set_level(number, level, now_us)?;
        self.calculate(now_us)?;
        let mut all = self.editor.show().variables.iter();
        let (_, name) = all.find(|(n, _)| *n == number).ok_or(ODD)?;
        Ok(format!("variable {number} {name} at {}%", master(level)))
    }

    /// Say which show it is, so that nobody takes over the engine with another.
    pub fn set_id(&mut self, id: &str) {
        // Saved under another name, the link and its copy go with it, and
        // what an earlier show had under that name goes.
        if let (Some(old), Some(links)) = (&self.id, self.links()) {
            if old != id {
                if let Err(e) = links.carry(old, id) {
                    let e = format!("error: outside calendar: {e}");
                    self.wrong = (self.wrong.0 + 1, e.clone());
                    self.link_note = Some(e);
                }
            }
        }
        self.id = Some(id.to_string());
        let edit = Edit {
            show: self.id.clone(),
            ..Edit::default()
        };
        // One that does not answer now is told with the whole show later.
        let _ = self.link.act(Do::Edit(Box::new(edit)), 0);
    }

    /// Go over to the show in `next`, with the same engine. What is on stage
    /// fades out, and nothing plays until somebody says so. If it fails, this
    /// show stays.
    pub fn change_show(&mut self, mut next: Runner, id: &str, now_us: i64) -> Result<(), String> {
        let tempos = next.tempos(now_us);
        std::mem::swap(&mut self.link, &mut next.link);
        next.id = Some(id.to_string());
        next.sent = Sent::default();
        // The show that comes has none, so that the engine lets go of these.
        next.laid = self.laid.clone();
        if let Err(e) = next.tell(now_us, true) {
            std::mem::swap(&mut self.link, &mut next.link);
            // It may have got it all the same.
            self.sent = Sent::default();
            self.laid.clear();
            return Err(e);
        }
        // The show has come, so there is no way back.
        // The limits of those on the network go by them.
        next.users = self.users.take();
        next.fetch = self.fetch.clone();
        let _ = next.set_tempos(tempos, now_us);
        // So that no level of the show before is left in the engine.
        let _ = next.send_levels(now_us);
        next.tell_settings();
        // A button that is still down does not press in the new show, and has
        // nothing to let go there.
        let held = std::mem::take(&mut self.down).into_keys();
        next.down = held.map(|input| (input, None)).collect();
        next.holds = std::mem::take(&mut self.holds);
        next.midi = std::mem::take(&mut self.midi);
        next.moved = self.moved.take();
        next.sound = std::mem::take(&mut self.sound);
        next.ear = self.ear.take();
        if let Some(ear) = next.ear.as_mut() {
            ear.last = None;
        }
        // `next` starts with the beat as it is, as on a new start of the page.
        *self = next;
        Ok(())
    }

    /// A show without cues, for the same network. With `lamps`, it also has the
    /// patch, the places, the targets and the groups of this one.
    pub fn blank(&self, lamps: bool) -> Show {
        let now = self.editor.show();
        let mut show = Show {
            patch: Some(Units::new()),
            outputs: now.outputs.clone(),
            ..Show::default()
        };
        if lamps {
            show.patch = Some(self.editor.patch().clone());
            show.groups = now.groups.clone();
            show.places = now.places.clone();
            show.targets = now.targets.clone();
        }
        // Hands know their keys. Those for what is not there would do nothing.
        let here = |p: &Piece| match p {
            Piece::Text(_) => true,
            Piece::Group(_) | Piece::Target(_) => lamps,
            _ => false,
        };
        show.keys = now.keys.clone();
        show.keys.0.retain(|_, line| line.iter().all(here));
        show
    }

    pub fn universes(&self) -> &[i64] {
        &self.universes
    }

    /// Send frames of the engine in here through `output` from now on. It must
    /// be enabled.
    pub fn attach(&mut self, output: Output) -> Result<(), String> {
        match &mut self.link {
            Link::Here(stage) => stage.attach(output),
            Link::There(_) => Err("the engine has its own output".into()),
        }
    }

    /// See [`Editor::reread_colours`]. Called after a file was added.
    pub fn reread_colours(&mut self) -> &[String] {
        self.editor.reread_colours()
    }

    /// See [`Editor::follow_colours`]. Called with the show that is open.
    pub fn follow_colours(&mut self, show: Option<&Path>) -> &[String] {
        self.editor.follow_colours(show)
    }

    /// Add a type that units can be patched as.
    /// See [`Editor::set_mixes`].
    pub fn set_mixes(&mut self, mixes: Vec<Arc<Formula>>) {
        self.editor.set_mixes(mixes);
    }

    pub fn add_type(&mut self, name: &str, profile: Profile) -> Result<(), String> {
        self.editor.add_type(name, profile)
    }

    /// Frames of the engine in here.
    pub fn frames(&self) -> &[Frame] {
        match &self.link {
            Link::Here(stage) => stage.frames(),
            Link::There(_) => &[],
        }
    }

    /// The next frame of the engine in here. Another one does it by itself.
    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        match &mut self.link {
            Link::Here(stage) => stage.tick(now_us),
            Link::There(_) => Ok(()),
        }
    }

    /// End the engine and what it sends.
    pub fn stop(&mut self) -> Result<(), String> {
        let mut done = self.link.act(Do::Stop, 0);
        // One that has just crashed comes back, and must not stay.
        for _ in 0..20 {
            let lost = matches!(&self.link, Link::There(client) if client.is_lost());
            if done.is_ok() || !lost {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            if self.reconnect() {
                done = self.link.act(Do::Stop, 0);
            }
        }
        done.map(|_| ())
    }

    pub fn look(&self, now_us: i64) -> Result<Look, String> {
        match self.link.ask(Ask::Look, now_us)? {
            Answer::Look(look) => Ok(look),
            _ => Err(ODD.into()),
        }
    }

    /// The tempo of speed master 1 now.
    fn tempo(&self, now_us: i64) -> u16 {
        self.tempos(now_us)[0]
    }

    fn cues(&self) -> &CueList {
        self.editor.cues()
    }

    /// The show as text, for saving. It takes the tempo along, but a new tempo
    /// alone does not make the show unsaved.
    pub fn show(&self) -> String {
        self.snapshot().dumps()
    }

    /// The show as it is now, to turn into text somewhere else.
    pub fn snapshot(&self) -> Show {
        let mut show = self.editor.show().clone();
        for (number, tempo) in (1..).zip(self.tempos(0)) {
            show.set_speed_tempo(number, tempo);
        }
        show.pages = self.pages.clone();
        show.plugins = persisted_settings(&self.settings);
        show.hands = self.editor.hands_to_keep();
        show
    }

    pub fn saved(&mut self) {
        self.saved = self.editor.show().clone();
        self.saved_pages = self.pages.clone();
        self.saved_hands = self.editor.hands().worth();
        self.saved_settings = persisted_settings(&self.settings);
    }

    /// Another number means that the show may have changed.
    pub fn revision(&self) -> u64 {
        // All of them only go up.
        self.editor.revision() + self.pages_count + self.settings_count
    }

    /// A command for a button on the canvas, see [`Part::lines`](canvas::Part::lines).
    pub fn action(&self, line: &str) -> Result<Value, String> {
        let (kept, _) = self.editor.action(line)?;
        Ok(json!(self.does(&kept)))
    }

    /// As it is kept, the command now if there is one, and what it does.
    fn does(&self, line: &Line) -> Value {
        let (command, does) = self.editor.does(line);
        json!([line, command, does])
    }

    /// Each command that is on a button, once.
    fn buttons(&self) -> Vec<Value> {
        let parts = self.pages.iter().flat_map(|p| &p.parts);
        let lines = parts.flat_map(|p| p.lines().unwrap_or_default());
        let mut all: Vec<Line> = Vec::new();
        for line in lines {
            if !all.contains(&line) {
                all.push(line);
            }
        }
        all.iter().map(|line| self.does(line)).collect()
    }

    /// Hang the units where an MVR file says, see [`Editor::places_from`]. It
    /// is not a command, so no macro or other program can do it.
    pub fn places_from_mvr(&mut self, fixtures: &[Fixture], now_us: i64) -> Result<Value, String> {
        self.editor.set_what("places from an MVR file");
        let (reply, notes) = self.editor.places_from(fixtures)?;
        self.tell(now_us, false)?;
        Ok(json!({ "reply": reply, "notes": notes }))
    }

    /// The scene of the MVR file with the places of the units, see
    /// [`mvr::scene`].
    pub fn mvr_scene(&self) -> Result<String, String> {
        let show = self.editor.show();
        let place = |unit: &str| show.place(unit);
        mvr::scene(self.editor.patch(), self.editor.types(), place)
    }

    /// Put other pages on the canvas. `known` is the count of those that were
    /// changed, so that two screens do not undo the work of each other.
    pub fn set_pages(&mut self, known: u64, pages: Vec<Page>) -> Result<Value, String> {
        if known != self.pages_count {
            return Err(
                "the pages were changed on another screen, so this change was not kept. Try again"
                    .into(),
            );
        }
        canvas::check(&pages)?;
        // A button is kept in the show, so it cannot hold a link.
        let parts = pages.iter().flat_map(|p| &p.parts);
        for line in parts.flat_map(|p| p.lines().unwrap_or_default()) {
            let text: Vec<&str> = line
                .iter()
                .filter_map(|piece| match piece {
                    crate::keys::Piece::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            if outside_link::holds(&text.join(" ")) {
                return Err(outside_link::ONLY_TYPED.into());
            }
        }
        self.pages = pages;
        self.pages_count += 1;
        Ok(json!({ "count": self.pages_count }))
    }

    /// Go on with changes that were not saved, from [`Runner::show`] of an
    /// earlier run. Undo goes back to the saved show. Check first that they
    /// can be loaded with this rig.
    pub fn recover(&mut self, show: &str, now_us: i64) -> Result<(), String> {
        let mut show = Show::loads(show)?;
        self.editor.upgrade(&mut show)?;
        self.editor.check_recovery(&show)?;
        self.pages = std::mem::take(&mut show.pages);
        self.pages_count += 1;
        self.settings = persisted_settings(&std::mem::take(&mut show.plugins));
        self.settings_count += 1;
        self.tell_settings();
        let tempos = std::array::from_fn(|at| show.speed_tempo(at as u16 + 1));
        let hands = std::mem::take(&mut show.hands);
        self.editor.replace(show);
        self.follow_song();
        self.editor.set_hands(hands);
        self.tell(now_us, false)?;
        self.set_tempos(tempos, now_us)
    }

    /// Go on with the undo steps of an earlier run, from [`crate::history`]. Call
    /// this before [`Runner::recover`]. `false` if they are not for this show.
    pub fn remember(&mut self, history: &str) -> Result<bool, String> {
        Ok(self.editor.remember(History::load(history)?))
    }

    pub fn history(&self) -> Snapshot {
        self.editor.history()
    }

    /// The steps that are done, see [`Editor::done_steps`].
    pub fn done_steps(&self) -> Vec<Made> {
        self.editor.done_steps()
    }

    /// Take back one step, also when others came after it, see
    /// [`Editor::take_back`]. No command does this yet.
    pub fn take_back(&mut self, id: u64, now_us: i64) -> Result<String, Refused> {
        let heard = self.sound_input().map(String::from);
        let follow = self.sound_follow();
        let what = self.editor.take_back(id)?;
        self.follow_song();
        if self.sound_input() != heard.as_deref() {
            self.sound_scale = 1.0;
            self.ear = None;
        }
        if self.sound_input() != heard.as_deref() || self.sound_follow() != follow {
            self.forget_level();
            let _ = self.set_followed(now_us);
        }
        self.tell(now_us, false).map_err(Refused::new)?;
        Ok(what)
    }

    /// What was changed, the latest first, for the page.
    pub fn changes(&self) -> Value {
        json!(self.editor.log().0.iter().rev().collect::<Vec<_>>())
    }

    /// Who uses Lumora, and where they do what comes next.
    pub fn set_who(&mut self, who: &str) {
        self.editor.set_who(who);
    }

    pub fn set_from(&mut self, from: &str) {
        self.editor.set_from(from);
    }

    pub fn is_saved(&self) -> bool {
        self.recording.as_ref().is_none_or(|p| p.events.is_empty())
            && self.saved == *self.editor.show()
            && self.saved_pages == self.pages
            && self.saved_hands == self.editor.hands().worth()
            && self.saved_settings == persisted_settings(&self.settings)
    }

    /// Run one command line. Operator compounds are applied atomically.
    /// See [`crate::words::Taken`].
    pub(crate) fn taken(&self) -> Taken {
        self.editor.taken_names()
    }

    pub fn command(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        self.command_words(line, now_us, true)
    }

    fn command_words(&mut self, line: &str, now_us: i64, record: bool) -> Result<Reply, String> {
        let single = |this: &mut Self, line: &str| {
            if record {
                this.command_plain(line, now_us)
            } else {
                this.one(line, now_us)
            }
        };
        let Some(lines) = crate::words::translate_beside(line, &self.taken())? else {
            return single(self, line);
        };
        if let [one] = lines.as_slice() {
            return single(self, one);
        }

        // All operator words in one line are one edit. Use the existing trial
        // machinery to keep all changes local until every action succeeds.
        let was = self.editor.trial();
        let before = self.editor.revision();
        let gesture = self.editor.gesture();
        let dry = self.dry;
        let (unsent, tried) = (self.unsent, self.tried);
        if !dry {
            (self.dry, self.unsent, self.tried) = (true, false, before);
            if !self.editor.in_calendar() {
                let who = Person::of(self.editor.made());
                self.editor.locks.seen(&who);
            }
        }
        if gesture.is_none() {
            self.macros_run += 1;
            self.editor.set_gesture(Some((1 << 63) + self.macros_run));
        }
        // What a store says has its warnings, so it is kept with what comes
        // after it. Of other lines, only the last reply is kept.
        let stores = lines.iter().any(|l| l.starts_with("store "));
        let played = self.left_out().to_vec();
        let result: Result<String, String> =
            lines.iter().try_fold(String::new(), |all, command| {
                self.editor.set_what(command);
                match self.one(command, now_us)? {
                    Reply::Text(text) if stores && !all.is_empty() => Ok(format!("{all}. {text}")),
                    Reply::Text(text) => Ok(text),
                    _ => Err("not a programming command".into()),
                }
            });
        if record && result.is_ok() {
            self.editor.record(line, before);
        }
        self.editor.set_gesture(gesture);
        self.dry = dry;
        if let Err(error) = &result {
            self.editor.end_trial(was);
            (self.unsent, self.tried) = (unsent, tried);
            return Err(format!("{error}. Nothing was done"));
        }
        let mut warnings = String::new();
        if !dry {
            (self.unsent, self.tried) = (unsent, tried);
            if let Err(error) = self.tell(now_us, false) {
                self.editor.end_trial(was);
                self.sent = Sent::default();
                return Err(error);
            }
            // These are known only when the engine has all of it.
            warnings = self.newly_left_out(&played);
            if stores {
                warnings += &self.not_on_top(now_us)?;
            }
        }
        result.map(|text| Reply::Text(text + &warnings))
    }

    fn command_plain(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        // Before anything keeps the line, as a link is a secret.
        let words: Vec<&str> = line.split_whitespace().collect();
        if let ["outside", link, rest @ ..] = &words[..] {
            if link.eq_ignore_ascii_case("link") {
                return self.link_order(rest, now_us).map(Reply::Text);
            }
        }
        if outside_link::holds(line) {
            return Err(outside_link::ONLY_TYPED.into());
        }
        // What these work on has what was recorded.
        let ends = !self.dry && !self.editor.in_calendar() && ends_recording(line);
        // Undo of a pass with nothing in it takes back something else.
        let undo = line.split_whitespace().next() == Some("undo");
        let ends = ends
            && self
                .recording
                .as_ref()
                .is_some_and(|p| !(undo && p.events.is_empty()));
        // The number of an event is that of the list as it was before what was
        // recorded is in it.
        let renumbered = match ends {
            true => self.renumbered(line)?,
            false => None,
        };
        // All of it as it was, if the command is refused.
        let was = ends.then(|| {
            (
                self.editor.trial(),
                self.recording.clone(),
                self.wrong.clone(),
            )
        });
        let ended = ends.then(|| self.end_recording()).flatten();
        // The calendar is nobody who is here.
        if !self.dry && !self.editor.in_calendar() {
            let who = Person::of(self.editor.made());
            self.editor.locks.seen(&who);
        }
        let before = self.editor.revision();
        let heard = self.sound_input().map(String::from);
        let follow = self.sound_follow();
        self.editor.set_what(line);
        let words: Vec<&str> = line.split_whitespace().collect();
        // The movement of what Undo takes back, which is seen before it.
        let undone = match words[..] {
            ["undo"] => self.editor.undo_gesture(false),
            ["undo", "all"] => self.editor.undo_gesture(true),
            _ => None,
        };
        let reply = self.one(renumbered.as_deref().unwrap_or(line), now_us);
        if let (true, Some((trial, pass, wrong))) = (reply.is_err(), was) {
            self.editor.end_trial(trial);
            (self.recording, self.wrong) = (pass, wrong);
        }
        if reply.is_ok() && undone.is_some() {
            // One that is taken back must not go on. A user on the network
            // stops only their own.
            let user = &self.user;
            let other = |w: &Waiting| user.is_some() && w.user != *user;
            self.waiting.retain(|w| w.gesture != undone || other(w));
        }
        if let Ok(Reply::Text(text)) = &reply {
            // Redo says which command it did again.
            self.song_taken_out(text.strip_prefix("redone: ").unwrap_or(line));
        }
        self.follow_song();
        // A new input is heard anew, and the beat of it is as it is. Not for
        // what is only tried.
        if !self.dry && self.sound_input() != heard.as_deref() {
            self.sound_scale = 1.0;
            self.ear = None;
        }
        let changed = self.sound_input() != heard.as_deref() || self.sound_follow() != follow;
        if !self.dry && changed {
            self.forget_level();
            // At once, so that what the next command sets is not taken back. If
            // the engine does not take it, `listen` tries again.
            let _ = self.set_followed(now_us);
        }
        let mut reply = reply?;
        match (&mut reply, ended) {
            (Reply::Text(text), ended) => {
                self.editor.record(line, before);
                if let Some(ended) = ended {
                    *text = format!("{ended}. {text}");
                }
            }
            // It has no text to say it in.
            (_, Some(ended)) => self.tell_recording(ended),
            (_, None) => {}
        }
        Ok(reply)
    }

    /// Whether this computer has the light: not one that only looks, nor one
    /// that waits for a backup or listens for it. One with its engine in here
    /// has it.
    pub fn light(&self) -> Light {
        let Link::There(client) = &self.link else {
            return Light::Has;
        };
        if client.welcome.send.is_none() || client.is_lost() {
            return Light::Not;
        }
        if !self.offers() {
            return Light::Has;
        }
        match self.backups() {
            Some((
                _,
                _,
                Standby::Sends | Standby::NoneHeard | Standby::NotTheirs | Standby::Taken,
            )) => Light::Has,
            Some((_, _, Standby::Listens)) | None => Light::Not,
            Some(_) => Light::Elsewhere,
        }
    }

    /// Stop the macros that wait which the calendar started.
    fn halt_calendar(&mut self) -> Vec<Ran> {
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|w| w.calendar);
        self.waiting = stay;
        let stopped = |w: Waiting| {
            let text = no_light(&w);
            self.wrong = (self.wrong.0 + 1, text.clone());
            Ran { text, failed: true }
        };
        gone.into_iter().map(stopped).collect()
    }

    /// How the engine knows the show.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Whether the show has no calendar entries and no event names with a
    /// command.
    pub fn no_calendar(&self) -> bool {
        let show = self.editor.show();
        show.calendar.is_empty() && show.outside.names.is_empty()
    }

    /// Another way to read a link, to test it.
    pub fn set_fetch(&mut self, fetch: outside_link::Fetch, limits: outside_link::Limits) {
        self.fetch = (fetch, limits);
        self.outside = outside::Watch::default();
    }

    /// Where the links are kept: where the users are.
    fn links(&self) -> Option<outside_link::Store> {
        self.users.as_ref().map(|u| outside_link::Store(u.folder()))
    }

    /// `outside link URL` and `outside link off`. No error says the link.
    fn link_order(&mut self, words: &[&str], now_us: i64) -> Result<String, String> {
        // Also not by way of a macro, a song, an input or the page.
        if self.dry
            || self.user.is_some()
            || self.from_input
            || self.editor.in_macro()
            || self.editor.in_song()
            || self.editor.in_calendar()
            || !matches!(&*self.editor.made().from, "" | "terminal")
        {
            return Err(outside_link::ONLY_TYPED.into());
        }
        let link = match words {
            [off] if off.eq_ignore_ascii_case("off") => None,
            [link] => Some(*link),
            _ => return Err(actions::wrong_use("outside")),
        };
        self.keep_link(link, now_us)
    }

    /// What the page on this computer asks, see [`OutsideAsk`]. `show` is the
    /// file of the show. No error says the link.
    pub fn page_outside(
        &mut self,
        show: Option<&Path>,
        asked: &OutsideAsk,
        now_us: i64,
    ) -> Result<Value, String> {
        if self.dry
            || self.user.is_some()
            || self.from_input
            || self.editor.in_macro()
            || self.editor.in_song()
            || self.editor.in_calendar()
        {
            return Err("only the person at the computer can do this".into());
        }
        match asked {
            OutsideAsk::Files(()) => {
                let folder = show.map(folder_of);
                Ok(json!({
                    "files": folder.map(outside::files).unwrap_or_default(),
                    "folder": folder.map(|f| f.display().to_string()),
                }))
            }
            OutsideAsk::Link(link) => {
                self.editor.set_from("page");
                let reply = self.keep_link(link.as_deref(), now_us)?;
                Ok(json!({ "reply": reply }))
            }
        }
    }

    /// Keep the link of the show, or forget it, for who may.
    fn keep_link(&mut self, link: Option<&str>, now_us: i64) -> Result<String, String> {
        if let Some(link) = link {
            outside_link::check_link(link)?;
        }
        let store = self.links().ok_or("there is no place to keep a link")?;
        let show = self.id.clone().ok_or("save the show first")?;
        let old = store.link(&show)?;
        store.set(&show, link)?;
        self.editor.set_what("outside link");
        if let Err(e) = self.editor.set_outside_link(link.is_some()) {
            store.set(&show, old.as_deref())?;
            return Err(e);
        }
        if old.as_deref() != link {
            // What was read is of the other one.
            self.outside = outside::Watch::default();
        }
        self.tell(now_us, false)?;
        Ok(match link {
            Some(_) => {
                "the link is kept on this computer only, not in the show. It is read now and then"
            }
            None => "the link and its copy are forgotten",
        }
        .into())
    }

    /// Follow the outside calendar: a file beside the show in `show`, or the
    /// link of the show. Gives what there is to say about it. Call this often:
    /// it is read in another thread.
    pub fn follow_outside(&mut self, show: Option<&Path>) -> Vec<String> {
        let folder = show.map(folder_of);
        let kept = &self.editor.show().outside;
        let of = match (&kept.file, folder, &self.id) {
            (Some(file), Some(folder), _) => {
                Some(outside::Source::File(folder.to_path_buf(), file.clone()))
            }
            (None, _, Some(id)) if kept.link => {
                let home = self.links().map(|links| links.0);
                Some(outside::Source::Link(home, id.clone()))
            }
            _ => None,
        };
        let mut said: Vec<String> = self.link_note.take().into_iter().collect();
        let missing = self.outside.missing();
        said.extend(self.outside.follow(of, &self.fetch.0, self.fetch.1));
        if !missing && self.outside.missing() {
            // Also on the page.
            let text = said.last().cloned().unwrap_or_default();
            self.wrong = (self.wrong.0 + 1, text);
        }
        said
    }

    /// The outside calendar for [`calendar::Memory::due_with`]. With `quiet`
    /// no event of it can be due.
    fn outer(&self, quiet: bool) -> calendar::Outer<'_> {
        let kept = &self.editor.show().outside;
        if kept.is_empty() {
            return calendar::Outer::Nothing;
        }
        if !kept.has_source() {
            return calendar::Outer::NoFile;
        }
        let Some(copy) = self.outside.copy(kept) else {
            return calendar::Outer::Unread;
        };
        let names = kept.names.iter().filter(|_| !quiet);
        let names = names.map(|(name, to)| calendar::Named {
            name,
            missed: to.missed,
            thing: self.calendar_thing(&to.command),
        });
        calendar::Outer::Read(copy, names.collect())
    }

    /// `outside`.
    fn outside_text(&self) -> String {
        let show = self.editor.show();
        let told = || self.outside.told(&show.outside);
        let mut lines = vec![match &show.outside.file {
            Some(file) => format!("the outside calendar is {file}: {}", told()),
            None if show.outside.link => format!("the outside calendar is from a link: {}", told()),
            None => "the outside calendar has no file or link".into(),
        }];
        if show.calendar_off {
            lines.push("the calendar is off, so nothing runs".into());
        }
        for (name, to) in &show.outside.names {
            let does = self.editor.command_of(&to.command);
            let missed = match to.missed {
                calendar::Missed::Skip => "",
                calendar::Missed::CatchUp => " catch up",
            };
            lines.push(format!(
                "\"{name}\"{missed} do {}",
                does.unwrap_or_else(|e| format!("({e})"))
            ));
        }
        lines.join("\n")
    }

    /// Run what is due in the calendar at `now`, and say what came of each.
    /// Call this about once a second. Nothing is done, and nothing is taken as
    /// done, without the `light`, and macros of the calendar that wait are
    /// stopped. What passed while another computer had it is left. `save` gets what to remember, before anything
    /// runs, so that a restart does not run it again.
    pub fn run_calendar(
        &mut self,
        memory: &mut calendar::Memory,
        light: Light,
        now: Timestamp,
        zone: &TimeZone,
        save: impl FnOnce(&calendar::Memory),
    ) -> Vec<Ran> {
        // For the page, also without the light.
        self.calendar_told.runs = light == Light::Has;
        let show = self.editor.show();
        let place = show.calendar_place();
        self.calendar_told
            .look(self.opened, &show.calendar, place, zone, now);
        self.outside.come_up(&show.outside, now, zone);
        if light != Light::Has {
            if light == Light::Elsewhere {
                memory.given_away();
                save(memory);
            }
            return self.halt_calendar();
        }
        memory.come_back(now);
        let kept = &self.editor.show().outside;
        let named = kept.has_source() && !kept.names.is_empty();
        if named && self.outside.wait(kept, now) {
            save(memory);
            return Vec::new();
        }
        let quiet = self.outside.quiet(memory.outside_upto(), now, zone);
        let show = self.editor.show();
        let (off, place) = (show.calendar_off, show.calendar_place());
        let thing = |entry: &calendar::Entry| self.calendar_thing(&entry.command);
        let outer = self.outer(quiet);
        let due = memory.due_with(&show.calendar, off, place, zone, now, thing, outer);
        save(memory);
        if !quiet {
            self.outside.looked(now, zone);
        }
        let mut ran = Vec::new();
        for id in due.unplaced {
            let why = "no place is set for the sun, see calendar place";
            ran.extend(self.calendar_entry(&id, |_, _| Err(why.into())));
        }
        for id in due.run {
            ran.extend(match id.strip_prefix(calendar::OUTSIDE) {
                Some(name) => self.outside_event(name),
                None => self.calendar_entry(&id, |runner, line| runner.run_entry(line)),
            });
        }
        ran
    }

    /// Do something for the entry with this id, if it is still there.
    fn calendar_entry(
        &mut self,
        id: &str,
        what: impl FnOnce(&mut Runner, &Line) -> Result<String, String>,
    ) -> Option<Ran> {
        let found = self.editor.show().calendar.get(id)?;
        let called = format!("calendar entry {} {}", found.about.number, found.about.name);
        let command = found.holds.command.clone();
        let (said, failed) = self.calendar_said(|runner| what(runner, &command));
        self.calendar_told.ran(id, &said, failed);
        Some(self.calendar_ran(called, said, failed))
    }

    /// Run the command of an event name of the outside calendar.
    fn outside_event(&mut self, name: &str) -> Option<Ran> {
        let found = self.editor.show().outside.names.get(name)?;
        let command = found.command.clone();
        let (said, failed) = self.calendar_said(|runner| runner.run_entry(&command));
        Some(self.calendar_ran(format!("outside calendar {name}"), said, failed))
    }

    /// What was said by `what`, and whether it failed.
    fn calendar_said(
        &mut self,
        what: impl FnOnce(&mut Runner) -> Result<String, String>,
    ) -> (String, bool) {
        let skipped = self.skipped.len();
        let (mut said, failed) = match what(self) {
            Ok(said) => {
                let locked = said.contains("!!! NOT CHANGED");
                (said, locked)
            }
            Err(e) => (e, true),
        };
        for more in self.skipped.split_off(skipped) {
            said = format!("{said}. {more}");
        }
        (said, failed)
    }

    fn calendar_ran(&mut self, called: String, said: String, failed: bool) -> Ran {
        let text = format!("{called}: {said}");
        if failed {
            self.wrong = (self.wrong.0 + 1, text.clone());
        }
        Ran { text, failed }
    }

    /// What the Calendar part of a page shows. Next times and last runs are
    /// those of [`Runner::run_calendar`].
    fn calendar_view(&self) -> Value {
        let show = self.editor.show();
        let told = &self.calendar_told;
        let mut entries: Vec<_> = show.calendar.iter().collect();
        entries.sort_by_key(|(_, e)| e.about.number);
        let entries = entries.into_iter().map(|(id, e)| {
            let holds = &e.holds;
            let next = told.next(self.opened, id, &holds.when, show.calendar_place());
            let when = calendar::timing_words(&holds.when, calendar::Missed::Skip);
            json!({
                "id": id,
                "number": e.about.number,
                "name": e.about.name,
                "on": holds.on,
                // Without the `at` before it.
                "when": when.strip_prefix("at ").unwrap_or(&when),
                "catch_up": holds.missed == calendar::Missed::CatchUp,
                "command": self.does(&holds.command),
                "next": next.flatten(),
                // Without it, `next` is not worked out yet.
                "next_known": next.is_some(),
                "last": told.last(self.opened, id).map(|l| json!({
                    "at": l.at,
                    "said": l.said,
                    "failed": l.failed,
                })),
            })
        });
        json!({
            "on": !show.calendar_off,
            "place": show.calendar_place().map(|p| [p.latitude, p.longitude]),
            "runs": told.runs,
            "entries": entries.collect::<Vec<_>>(),
            "outside": self.outside_view(),
            "coming": self.coming_view(),
        })
    }

    /// The outside calendar as a page is told it: never the link, only that
    /// there is one. All text of the calendar is for a page to show as text.
    fn outside_view(&self) -> Value {
        let show = self.editor.show();
        let kept = &show.outside;
        let page = self.outside.page(kept);
        let coming = self.outside.coming(kept);
        let in_words = |at| self.calendar_told.in_words(at);
        // The names with a command, and then the others that come.
        let mut names: BTreeSet<&str> = kept.names.keys().map(String::as_str).collect();
        let others: Vec<&str> = coming
            .iter()
            .flat_map(|c| c.names.keys())
            .map(String::as_str)
            .filter(|name| !names.contains(name))
            .collect();
        let more = others.len().saturating_sub(outside::SHOWN);
        names.extend(others.into_iter().take(outside::SHOWN));
        let names = names.into_iter().map(|name| {
            let to = kept.names.get(name);
            let next = coming.and_then(|c| c.names.get(name));
            json!({
                "name": outside::shown_name(name),
                "word": outside::word(name),
                "next": next.and_then(|at| in_words(*at)),
                "command": to.map(|to| self.does(&to.command)),
                "catch_up": to.is_some_and(|to| to.missed == calendar::Missed::CatchUp),
            })
        });
        json!({
            "file": kept.file,
            "link": kept.link,
            "read": page.read.and_then(in_words),
            "age": page.age,
            "problem": page.problem,
            "names": names.collect::<Vec<_>>(),
            "more": more,
        })
    }

    /// The next times of the entries and of the outside events, together.
    fn coming_view(&self) -> Vec<Value> {
        let show = self.editor.show();
        if show.calendar_off {
            return Vec::new();
        }
        let told = &self.calendar_told;
        let place = show.calendar_place();
        let command = |line: &Line| self.editor.does(line).1;
        let mut all = Vec::new();
        for (id, e) in show.calendar.iter().filter(|(_, e)| e.holds.on) {
            let Some(at) = told.next_at(self.opened, id, &e.holds.when, place) else {
                continue;
            };
            let name = format!("{} {}", e.about.number, e.about.name);
            all.push((at, "Lumora", name, Some(command(&e.holds.command))));
        }
        let coming = self.outside.coming(&show.outside);
        for (at, name) in coming.iter().flat_map(|c| &c.times) {
            let does = show.outside.names.get(name).map(|to| command(&to.command));
            all.push((*at, "outside", outside::shown_name(name).to_string(), does));
        }
        // Stable, so that the entries of a moment are first, as they run.
        all.sort_by_key(|next| next.0);
        all.truncate(outside::NEXT);
        let all = all.into_iter().map(|(at, from, name, command)| {
            json!({
                "when": told.in_words(at),
                "from": from,
                "name": name,
                "command": command,
            })
        });
        all.collect()
    }

    /// What an entry works on, for [`calendar::Memory::due`].
    fn calendar_thing(&self, command: &Line) -> String {
        let line = self.editor.command_of(command).unwrap_or_default();
        let words: Vec<&str> = line.split_whitespace().collect();
        let list = |which: &str| self.editor.list_of(which).ok();
        let thing = match words[..] {
            ["g" | "b" | "r"] => list("").map(|l| format!("cues {l}")),
            ["g" | "b" | "r", which] | ["c", _, which] => list(which).map(|l| format!("cues {l}")),
            ["c", _] => list("").map(|l| format!("cues {l}")),
            ["level", _] => list("").map(|l| format!("level {l}")),
            ["level", _, which] => list(which).map(|l| format!("level {l}")),
            ["master", ref which @ .., _] => Some(format!("master {}", which.join(" "))),
            ["blackout", ..] => Some("blackout".into()),
            ["variable", number, ..] => Some(format!("variable {number}")),
            _ => None,
        };
        thing.unwrap_or_else(|| words.join(" "))
    }

    /// Run the command of an entry as a song runs its, but from the calendar
    /// and with a selection of its own, so that the one of the desk stays.
    fn run_entry(&mut self, command: &Line) -> Result<String, String> {
        self.scheduled(None, |runner| runner.run_line(command))
    }

    /// Do `what` as the calendar, or as the timeline with this id.
    fn scheduled<T>(&mut self, timeline: Option<&str>, what: impl FnOnce(&mut Runner) -> T) -> T {
        let (here, made) = (self.editor.place(), self.editor.made().clone());
        let gesture = self.editor.gesture();
        let real = self.borrow_from(&here);
        self.editor.set_place(self.editor.nowhere());
        self.editor.set_who(match timeline {
            Some(_) => "a timeline",
            None => "the calendar",
        });
        self.editor.set_from("calendar");
        self.editor.set_user(false);
        self.editor.set_gesture(None);
        self.set_scheduled(true, timeline.map(String::from));
        let done = what(self);
        self.set_scheduled(false, None);
        self.editor.set_gesture(gesture);
        self.editor.set_made(made);
        self.editor.set_place(here);
        self.real = real;
        done
    }

    /// The editor is to hold another selection than that of `here` for a while.
    /// Returns what to set `real` back to.
    fn borrow_from(&mut self, here: &Place) -> Option<Vec<String>> {
        let before = self.real.clone();
        self.real.get_or_insert_with(|| here.selected().to_vec());
        before
    }

    fn set_scheduled(&mut self, now: bool, timeline: Option<String>) {
        self.editor.set_in_calendar(now);
        self.editor.set_in_timeline(timeline.is_some());
        self.running_timeline = timeline;
    }

    fn run_line(&mut self, command: &Line) -> Result<String, String> {
        let line = self.editor.command_of(command)?;
        let by = self.editor.scheduled();
        // A show file edited by hand can have what `calendar` refuses.
        if matches!(
            line.split_whitespace().next(),
            Some("song" | "calendar" | "outside" | "timeline")
        ) || actions::is_give(&line)
            || apps::needs_beside(&line, &self.taken()).is_err()
        {
            return Err(format!("{by} cannot do {line}"));
        }
        // The engine keeps the time, as for a waiting macro.
        match self.command(&line, 0)? {
            Reply::Text(text) => Ok(text),
            _ => Err(format!("{by} cannot do {line}")),
        }
    }

    /// `timeline`, but what changes one.
    fn timeline_command(&mut self, words: &str, now_us: i64) -> Result<String, String> {
        let timelines = &self.editor.show().timelines;
        let words: Vec<&str> = words.split_whitespace().collect();
        let Some((&which, words)) = words.split_first() else {
            let mut all: Vec<_> = timelines.iter().collect();
            all.sort_by_key(|(_, t)| t.about.number);
            let lines: Vec<String> = all.iter().map(|(id, _)| self.timeline_line(id)).collect();
            return Ok(match lines.is_empty() {
                true => "there are no timelines. timeline add NAME makes one".into(),
                false => lines.join("\n"),
            });
        };
        let id = timelines.find(which)?;
        let found = timelines.get(&id).ok_or("the timeline is gone")?;
        let called = format!("timeline {} {}", found.about.number, found.about.name);
        let (rate, source) = (found.holds.rate, found.holds.source);
        let offset = found.holds.offset;
        if words.is_empty() {
            let mut lines = vec![self.timeline_line(&id)];
            for (number, event) in (1..).zip(&found.holds.events) {
                let at = Timecode::from_frame(rate, event.at.into());
                let command = self.editor.command_of(&event.command);
                let command = command.unwrap_or_else(|e| e);
                lines.push(format!("{number}: at {at} do {command}"));
            }
            for (number, marker) in (1..).zip(&found.holds.markers) {
                let at = Timecode::from_frame(rate, marker.at.into());
                lines.push(format!("marker {number}: at {at} {}", marker.name));
            }
            return Ok(lines.join("\n"));
        }
        let to = match words {
            ["record", "off"] => {
                self.unlimited("the timelines")?;
                if self.recording.as_ref().is_none_or(|p| p.id != id) {
                    return Err(format!("{called} does not record"));
                }
                return Ok(match self.dry {
                    true => String::new(),
                    false => self.end_recording().unwrap_or_default(),
                });
            }
            ["record"] => {
                self.start_recording(&id, &called)?;
                None
            }
            ["start" | "pause" | "stop"] => None,
            ["go", time] => {
                if let TimeSource::Track(number) = source {
                    return Err(format!("{called} follows timecode track {number}"));
                }
                Some(Timecode::parse(rate, time)?.frame())
            }
            _ => return Err(actions::wrong_use("timeline")),
        };
        if self.dry {
            return Ok(String::new());
        }
        // Without a position, all would be put at one time.
        let mut position = None;
        if let (["record"], TimeSource::Track(number)) = (words, source) {
            position = self
                .track_frame(number, rate, offset, now_us)
                .filter(|p| p.1);
            if position.is_none() {
                return Err(no_position(number, &called));
            }
        }
        let mut player = self
            .players
            .remove(&id)
            .filter(|p| p.source == source)
            .unwrap_or_else(|| Player::new(Running::Stopped, source));
        let record = words[0] == "record";
        if record {
            self.recording = Some(timeline::Pass {
                id: id.clone(),
                events: Vec::new(),
                made: self.editor.made().clone(),
            });
        }
        let said = match words[0] {
            "start" | "record" => {
                match player.state {
                    Running::Playing => {}
                    Running::Stopped => {
                        let levelled = std::mem::take(&mut player.levelled);
                        player = Player::new(Running::Playing, source);
                        player.levelled = levelled;
                        // On the clock it plays from the start.
                        player.mark = (source == TimeSource::Clock).then_some(0);
                    }
                    Running::Paused => {
                        // The track has gone on by itself, or stands.
                        player.resumed = source != TimeSource::Clock;
                        player.state = Running::Playing;
                    }
                }
                match record {
                    true => format!("{called} records"),
                    false => format!("{called} is started"),
                }
            }
            "pause" => {
                if player.state == Running::Playing {
                    player.state = Running::Paused;
                    player.anchor = None;
                }
                let at = Timecode::from_frame(rate, player.at.into());
                format!("{called} is paused at {at}")
            }
            "stop" => {
                let levelled = std::mem::take(&mut player.levelled);
                player = Player::new(Running::Stopped, source);
                player.levelled = levelled;
                self.halt_timeline(&id);
                format!("{called} is stopped")
            }
            _ => {
                let at = to.unwrap_or_default();
                if player.state == Running::Stopped {
                    player.state = Running::Paused;
                }
                player.leave();
                (player.at, player.anchor) = (at, None);
                self.halt_timeline(&id);
                format!("{called} goes to {}", Timecode::from_frame(rate, at.into()))
            }
        };
        if let Some((at, _)) = position {
            (player.at, player.heard) = (at, true);
        }
        let records = self.recording.as_ref().is_some_and(|p| p.id == id);
        self.players.insert(id, player);
        Ok(match records && matches!(words[0], "pause" | "stop") {
            true => format!("{said}. {}", self.end_recording().unwrap_or_default()),
            false => said,
        })
    }

    /// What the Timeline part of a page shows of all timelines. It changes only
    /// by edits; what a timeline holds is asked for with
    /// [`Runner::timeline_view`], and where it is, is in `transport`.
    fn timelines_view(&self) -> Vec<Value> {
        let mut all: Vec<_> = self.editor.show().timelines.iter().collect();
        all.sort_by_key(|(_, t)| t.about.number);
        let all = all.into_iter().map(|(id, t)| {
            let holds = &t.holds;
            json!({
                "id": id,
                "number": t.about.number,
                "name": t.about.name,
                "rate": holds.rate.name(),
                "source": match holds.source {
                    TimeSource::Clock => "clock".to_string(),
                    TimeSource::Track(number) => format!("track {number}"),
                },
                "offset": crate::timecode::offset_text(holds.rate, holds.offset),
                "events": holds.events.len(),
                "markers": holds.markers.len(),
            })
        });
        all.collect()
    }

    /// By id, where those timelines are that play, are paused or record.
    fn transport_view(&self) -> Value {
        let show = &self.editor.show().timelines;
        let all = self.players.iter().filter_map(|(id, player)| {
            let holds = &show.get(id)?.holds;
            if holds.source != player.source {
                return None;
            }
            let state = match player.state {
                Running::Stopped => return None,
                Running::Paused => "paused",
                Running::Playing => "playing",
            };
            let recording = self.recording.as_ref().filter(|p| p.id == *id);
            let (numerator, denominator) = holds.rate.per_second();
            let one = json!({
                "state": state,
                "at": Timecode::from_frame(holds.rate, player.at.into()).to_string(),
                "frame": player.at,
                "seconds": f64::from(player.at) * f64::from(denominator) / f64::from(numerator),
                // It waits for its timecode track.
                "waits": player.source != TimeSource::Clock && !player.heard,
                "recording": recording.map(|p| p.events.len()),
            });
            Some((id.clone(), one))
        });
        Value::Object(all.collect())
    }

    /// The events and markers of the timeline with this id, in their order,
    /// for the page that shows it. All text is for a page to show as text.
    pub fn timeline_view(&self, id: &str) -> Result<Value, String> {
        let found = self.editor.show().timelines.get(id);
        let holds = &found.ok_or("there is no such timeline")?.holds;
        let time = |at: u32| Timecode::from_frame(holds.rate, at.into()).to_string();
        let events = holds
            .events
            .iter()
            .map(|e| json!({ "frame": e.at, "at": time(e.at), "command": self.does(&e.command) }));
        let markers = holds
            .markers
            .iter()
            .map(|m| json!({ "frame": m.at, "at": time(m.at), "name": m.name }));
        Ok(json!({
            "events": events.collect::<Vec<_>>(),
            "markers": markers.collect::<Vec<_>>(),
        }))
    }

    fn timeline_line(&self, id: &str) -> String {
        let Some(found) = self.editor.show().timelines.get(id) else {
            return String::new();
        };
        let holds = &found.holds;
        let source = match holds.source {
            TimeSource::Clock => "clock".to_string(),
            TimeSource::Track(number) => format!("track {number}"),
        };
        let player = self.players.get(id).filter(|p| p.source == holds.source);
        let state = match player.map(|p| (p.state, p.at)) {
            None | Some((Running::Stopped, _)) => "stopped".to_string(),
            Some((state, at)) => {
                let at = Timecode::from_frame(holds.rate, at.into());
                match state {
                    Running::Paused => format!("paused at {at}"),
                    _ => format!("playing at {at}"),
                }
            }
        };
        let recording = self.recording.as_ref().filter(|p| p.id == id);
        let state = match recording {
            Some(pass) => format!("{state}, recording {} events", pass.events.len()),
            None => state,
        };
        format!(
            "{} {}: rate {}, {source}, offset {}, {state}, {} events",
            found.about.number,
            found.about.name,
            holds.rate.name(),
            crate::timecode::offset_text(holds.rate, holds.offset),
            holds.events.len()
        )
    }

    /// Stop the macros that wait which this timeline started.
    fn halt_timeline(&mut self, id: &str) {
        self.waiting.retain(|w| w.timeline.as_deref() != Some(id));
    }

    /// Whether [`Runner::run_timelines`] has something to do.
    pub fn timelines_run(&self) -> bool {
        self.players.values().any(Player::active)
    }

    /// How long until the timelines are to be looked at again, if they are.
    pub fn timelines_due(&self) -> Option<Duration> {
        let more = |p: &Player| p.state == Running::Playing && !p.queue.is_empty();
        match self.players.values().any(more) {
            true => Some(Duration::ZERO),
            false => self.timelines_run().then_some(TIMELINES),
        }
    }

    /// The ids of the timelines that play.
    pub fn timelines_playing(&self) -> Vec<String> {
        let show = &self.editor.show().timelines;
        let playing = self.players.iter().filter(|(id, p)| {
            p.state == Running::Playing && show.get(id).is_some_and(|t| t.holds.source == p.source)
        });
        playing.map(|(id, _)| id.clone()).collect()
    }

    /// Tell the engine which timelines play, if that has changed, so that a
    /// backup that takes over can start the same. Call this often.
    pub fn offer_timelines(&mut self) {
        if !self.offers() {
            return;
        }
        let playing = self.timelines_playing();
        if self.told_playing.as_ref() == Some(&playing) {
            return;
        }
        let Link::There(client) = &self.link else {
            return;
        };
        let text = json!(playing).to_string();
        // One that did not come is told again the next time.
        if !client.is_lost() && client.request(&Request::Playing(text)).is_ok() {
            self.told_playing = Some(playing);
        }
    }

    /// For a backup that has taken over: start the timelines that the main
    /// computer had playing, which are `playing`, and give what to say. Those
    /// on a track go on from where the track is, and leave the cue lists, as
    /// the light is as the main computer had it. Without `playing`, it is not
    /// known, and none is started.
    pub fn join_timelines(&mut self, playing: Option<&[String]>) -> Vec<String> {
        let timelines = &self.editor.show().timelines;
        let called = |id: &str| {
            let found = timelines.get(id)?;
            let (number, name) = (found.about.number, &found.about.name);
            Some((
                number,
                format!("timeline {number} {name}"),
                found.holds.source,
            ))
        };
        let Some(playing) = playing else {
            let mut all: Vec<_> = timelines.iter().filter_map(|(id, _)| called(id)).collect();
            all.sort_by_key(|t| t.0);
            let all: Vec<String> = all
                .iter()
                .map(|(number, name, _)| format!("timeline {number} start ({name})"))
                .collect();
            return match all.is_empty() {
                true => Vec::new(),
                false => vec![format!(
                    "!!! IT IS NOT KNOWN WHICH TIMELINES THE MAIN COMPUTER PLAYED, SO NONE IS STARTED. Start those that are to play: {}",
                    all.join(", ")
                )],
            };
        };
        let mut said = Vec::new();
        for id in playing {
            match called(id) {
                None => said.push(format!(
                    "!!! A TIMELINE THAT THE MAIN COMPUTER PLAYED IS NOT IN THE COPY OF THE SHOW, so it is not started ({id})"
                )),
                Some((number, name, TimeSource::Clock)) => said.push(format!(
                    "!!! {name} PLAYED ON LUMORA'S CLOCK ON THE MAIN COMPUTER AND IS NOT STARTED HERE. Use timeline {number} go TIME and timeline {number} start"
                )),
                Some((_, name, source)) => {
                    let mut player = Player::new(Running::Playing, source);
                    player.quiet = true;
                    self.players.insert(id.clone(), player);
                    said.push(format!("{name} goes on from its timecode track"));
                }
            }
        }
        said
    }

    /// Run what the timelines are at, at `now_us` on the clock of the caller,
    /// which only goes forwards. Call this as [`Runner::timelines_due`] says.
    /// Without the `light` nothing is run, and they keep their time: what
    /// passes then is left. At most 32 events are run at a time.
    pub fn run_timelines(&mut self, light: Light, now_us: i64) -> Vec<Ran> {
        let show = &self.editor.show().timelines;
        let mut gone = Vec::new();
        self.players.retain(|id, player| {
            let found = show.get(id);
            let stays = found.is_some_and(|t| t.holds.source == player.source);
            if !stays {
                gone.push(id.clone());
            }
            stays
        });
        for id in gone {
            self.halt_timeline(&id);
        }
        let mut ran = Vec::new();
        let records = self.recording.as_ref();
        if records.is_some_and(|p| light != Light::Has || !self.players.contains_key(&p.id)) {
            let ended = self.end_recording();
            ran.extend(ended.map(|text| Ran {
                text,
                failed: false,
            }));
        }
        if light != Light::Has {
            let (stop, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
                .into_iter()
                .partition(|w| w.timeline.is_some());
            self.waiting = stay;
            for job in stop {
                let text = no_light(&job);
                self.wrong = (self.wrong.0 + 1, text.clone());
                ran.push(Ran { text, failed: true });
            }
        }
        if !self.timelines_run() {
            return ran;
        }
        // By the clock of what came in, if anything did.
        let since = self.timecode_since;
        let track_us = since.map_or(now_us, |since| since.elapsed().as_micros() as i64);
        let status = self.timecode_tracks(track_us);
        let mut order: Vec<(u64, String)> = Vec::new();
        let mut jumps = Vec::new();
        for (id, player) in &mut self.players {
            let Some(found) = self.editor.show().timelines.get(id) else {
                continue;
            };
            if !player.active() {
                continue;
            }
            order.push((found.about.number, id.clone()));
            let holds = &found.holds;
            let position = match holds.source {
                TimeSource::Clock => Some((player.clock(holds.rate, now_us), true)),
                TimeSource::Track(number) => {
                    let track = status.iter().find(|s| s.number == number);
                    track.and_then(|track| {
                        let at = Timecode::from_micros(holds.rate, track.position?.micros());
                        // One that is lost is held, and is no jump.
                        let live = track.state != tracks::State::Lost;
                        Some((at.offset(holds.offset).frame(), live))
                    })
                }
            };
            player.heard = position.is_some_and(|p| p.1);
            if light != Light::Has {
                // Go on from there, when the light is back.
                (player.mark, player.quiet, player.resumed) = (None, true, false);
                player.queue.clear();
                player.at = position.map_or(player.at, |p| p.0);
                continue;
            }
            if let Some((at, live)) = position {
                if let Some((from, to)) = player.advance(holds, at, live) {
                    jumps.push((found.about.number, id.clone(), from, to));
                }
            }
        }
        if light != Light::Has {
            return ran;
        }
        jumps.sort();
        for (_, id, from, to) in jumps {
            self.halt_timeline(&id);
            ran.extend(self.seek(&id, from, to));
        }
        order.sort();
        // One of each in turn, so that none waits for all of another.
        let mut left = timeline::EVENTS_PER_PASS;
        let mut more = true;
        while more && left > 0 {
            more = false;
            for (_, id) in &order {
                let player = self.players.get_mut(id);
                let player = player.filter(|p| p.state == Running::Playing && left > 0);
                if let Some((at, command)) = player.and_then(|p| p.queue.pop_front()) {
                    ran.extend(self.event(id, at, &command));
                    left -= 1;
                    more = true;
                }
            }
        }
        ran
    }

    fn event(&mut self, id: &str, at: u32, command: &Line) -> Option<Ran> {
        let found = self.editor.show().timelines.get(id)?;
        let at = Timecode::from_frame(found.holds.rate, at.into());
        let called = format!(
            "timeline {} {} at {at}",
            found.about.number, found.about.name
        );
        let mut moved = None;
        let (said, failed) = self.calendar_said(|runner| {
            runner.scheduled(Some(id), |runner| {
                moved = runner.cue_order(command);
                runner.run_line(command)
            })
        });
        if let (false, Some(player), Some((list, order))) =
            (failed, self.players.get_mut(id), moved)
        {
            player.ordered(list, &order);
        }
        Some(self.calendar_ran(called, said, failed))
    }

    /// The cue lists that a command orders, if that is all that it does.
    /// `None` for `r all`, which has no one list.
    fn cue_order(&self, command: &Line) -> Option<(u64, Play)> {
        let line = self.editor.command_of(command).ok()?;
        let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
        self.play(word, rest.trim())?.ok()
    }

    /// Set the cue lists as they would be had the timeline with this id played
    /// to frame `to`, and say what of what is from `from` was left out.
    fn seek(&mut self, id: &str, from: u32, to: u32) -> Option<Ran> {
        let found = self.editor.show().timelines.get(id)?;
        let called = format!("timeline {} {}", found.about.number, found.about.name);
        let at = Timecode::from_frame(found.holds.rate, to.into());
        let events: Vec<(u32, Line)> = found
            .holds
            .events
            .iter()
            .take_while(|e| e.at < to)
            .map(|e| (e.at, e.command.clone()))
            .collect();
        let player = self.players.get(id)?;
        let (moved, levelled) = (player.moved.clone(), player.levelled.clone());
        let (said, failed) = self.calendar_said(|runner| {
            runner.scheduled(Some(id), |runner| {
                runner.set_lists(id, &events, moved, levelled, from)
            })
        });
        let said = format!("gone to {at}{said}");
        Some(self.calendar_ran(called, said, failed))
    }

    fn set_lists(
        &mut self,
        id: &str,
        events: &[(u32, Line)],
        moved: BTreeSet<u64>,
        levelled: BTreeSet<u64>,
        from: u32,
    ) -> Result<String, String> {
        // For each list, the cue if it is known, and the level.
        let mut lists: BTreeMap<u64, (Option<Option<String>>, Option<u16>)> = BTreeMap::new();
        // Those that it has moved and has nothing for by now are released.
        for list in moved {
            if self.editor.show().lists.contains_key(&list) {
                lists.insert(list, (Some(None), None));
            }
        }
        // A level that it has set is full again, if no event before here sets it.
        // Once only, so that a level set by hand stays after that.
        let mut restored = levelled.clone();
        for &list in &levelled {
            if self.editor.show().lists.contains_key(&list) {
                lists.entry(list).or_default().1 = Some(u16::MAX);
            }
        }
        let mut left = Vec::new();
        // The order of the cues of each list, worked out once.
        let mut orders_of: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        for (at, command) in events {
            let line = self.editor.command_of(command);
            if line.as_deref() == Ok("r all") {
                for &list in self.editor.show().lists.keys() {
                    lists.entry(list).or_default().0 = Some(None);
                }
                continue;
            }
            let Some((list, order)) = self.cue_order(command) else {
                if *at >= from {
                    left.push(line.unwrap_or_else(|e| e));
                }
                continue;
            };
            let Some(cues) = self.editor.show().lists.get(&list).map(|l| &l.cues) else {
                continue;
            };
            let (cue, level) = lists.entry(list).or_default();
            let now = cue.clone().flatten();
            let mut step = |by: isize| {
                let order = orders_of.entry(list).or_insert_with(|| cues.order());
                let here = now.as_ref().and_then(|c| order.iter().position(|o| o == c));
                let to = match here {
                    Some(here) => here.checked_add_signed(by),
                    None => (by > 0).then_some(0),
                };
                let to = to.and_then(|to| order.get(to).cloned());
                // At an end it stays.
                to.or_else(|| now.clone())
            };
            match order {
                Play::Go => *cue = Some(step(1)),
                Play::Back => *cue = Some(step(-1)),
                Play::Goto(to) => *cue = Some(Some(to)),
                Play::Release => *cue = Some(None),
                Play::Level(to) => {
                    *level = Some(to);
                    restored.remove(&list);
                }
            }
        }
        let look = self.look(0)?;
        let mut said = String::new();
        for (list, (cue, level)) in lists {
            let now = playing(&look, list)?;
            let mut orders = Vec::new();
            // Before it starts, so that it does not come up at another level.
            if let Some(level) = level.filter(|level| *level != now.level) {
                orders.push(Play::Level(level));
            }
            match cue {
                Some(None) if now.current.is_some() => orders.push(Play::Release),
                Some(Some(cue)) if now.current.as_ref() != Some(&cue) => {
                    orders.push(Play::Goto(cue))
                }
                _ => {}
            }
            for order in orders {
                let found = &self.editor.show().lists[&list];
                let name = editor::list_name(found);
                said += &match &order {
                    Play::Goto(cue) => {
                        format!(". {name}: cue {}", found.cues.number(cue).map_err(text)?)
                    }
                    Play::Release => format!(". {name}: released"),
                    Play::Level(level) => format!(". {name}: level {}%", master(*level)),
                    _ => String::new(),
                };
                self.may_order(list, &order, 0)?;
                self.order_list(list, order.clone(), 0)?;
                if let Some(player) = self.players.get_mut(id) {
                    player.ordered(list, &order);
                }
            }
        }
        if let Some(player) = self.players.get_mut(id) {
            player.levelled.retain(|list| !restored.contains(list));
        }
        if !left.is_empty() {
            let count = left.len();
            let mut named: Vec<String> = Vec::new();
            for line in left {
                if named.len() < 8 && !named.contains(&line) {
                    named.push(line);
                }
            }
            said += &format!(". Left out, {count} events: {}", named.join(", "));
        }
        Ok(said)
    }

    /// Which show is open: another number for each that is opened.
    pub fn opened(&self) -> u64 {
        self.opened
    }

    /// The OSC inputs that are mapped, and which of them are faders.
    pub fn osc_inputs(&self) -> BTreeMap<String, bool> {
        let all = self.editor.show().controls.0.iter();
        let osc = all.filter(|(input, _)| input.starts_with("osc:"));
        osc.map(|(input, c)| (input.clone(), matches!(c, Control::Fader(_))))
            .collect()
    }

    /// What a MIDI or OSC input does when it is moved to `value`, from 0 to 1.
    /// Nothing is done for an input that is not mapped. A button presses when
    /// it goes to 0.5 or more and lets go when it goes under, also if the press
    /// failed. It does not let go if it was mapped anew in between. One that is
    /// down already when it is mapped as a button must go under first.
    pub fn control(
        &mut self,
        input: &str,
        value: f64,
        now_us: i64,
    ) -> Result<Option<String>, String> {
        // Not a number is in no range.
        if !(0.0..=1.0).contains(&value) {
            return Err(format!("{input}: {value} is not from 0 to 1"));
        }
        let down = value >= 0.5;
        let Some(control) = self.editor.show().controls.0.get(input).cloned() else {
            self.hold(input, down);
            return Ok(None);
        };
        let line = match &control {
            Control::Fader(fader) => {
                self.hold(input, down);
                let moved = self.as_input(input, |r| r.move_fader(fader, value, now_us));
                return moved.map(Some);
            }
            Control::Button { press, release } => match down {
                true if self.down.contains_key(input) => return Ok(None),
                true => {
                    // Before it is done, so that one that fails is not tried
                    // again with each value that follows.
                    self.down.insert(input.to_string(), Some(control.clone()));
                    Some(press)
                }
                false => match self.down.remove(input) {
                    Some(Some(pressed)) if pressed == control => release.as_ref(),
                    _ => None,
                },
            },
        };
        let Some(line) = line else {
            return Ok(None);
        };
        self.as_input(input, |r| r.press(line, now_us)).map(Some)
    }

    /// Let go of the OSC buttons that are down, as their release may never
    /// come. Faders stay where they are. Returns what could not be done.
    pub fn let_go_osc(&mut self, now_us: i64) -> Vec<String> {
        let down = self.down.keys().filter(|input| input.starts_with("osc:"));
        let down: Vec<String> = down.cloned().collect();
        let mut wrong = Vec::new();
        for input in down {
            match self.editor.show().controls.0.get(&input) {
                Some(Control::Button { .. }) => {
                    wrong.extend(self.control(&input, 0.0, now_us).err());
                }
                _ => {
                    self.down.remove(&input);
                }
            }
        }
        wrong
    }

    /// The names of the MIDI inputs that the show uses.
    pub fn midi_chosen(&self) -> &BTreeSet<String> {
        &self.editor.show().midi
    }

    /// The name of the MIDI input whose clock the show uses.
    pub fn midi_clock(&self) -> Option<&str> {
        self.editor.show().midi_clock.as_deref()
    }

    /// Whether the input of the clock is not there.
    pub fn midi_clock_lost(&self) -> bool {
        let inputs = &self.midi.inputs;
        self.midi_clock().is_some_and(|name| {
            let lost = |i: &midi::Input| i.label == name && i.state == midi::State::Missing;
            self.midi.problem.is_some() || inputs.iter().any(lost)
        })
    }

    /// The MIDI inputs that are the source of a timecode track.
    fn midi_timecode(&self) -> BTreeSet<String> {
        let sources = self.editor.show().timecode.sources().into_iter();
        let mtc = sources.filter_map(|source| match source {
            Source::Mtc(name) => Some(name),
            _ => None,
        });
        mtc.collect()
    }

    /// The MIDI inputs to open: for controls, the clock and timecode.
    pub fn midi_wanted(&self) -> BTreeSet<String> {
        let mut wanted = self.midi_chosen().clone();
        wanted.extend(self.midi_clock().map(String::from));
        wanted.extend(self.midi_timecode());
        wanted.extend(self.msc_inputs.keys().cloned());
        wanted
    }

    /// Install a MIDI output worker, e.g. a simulated device for tests.
    pub fn set_msc_output(&mut self, output: crate::msc::Output) {
        self.msc_output = Some(output);
    }

    fn msc_go(&self, cue: &str, list: Option<&str>) -> Result<(), String> {
        let (name, device) = self.msc_send.as_ref().ok_or("MSC output is off")?;
        let packet = crate::msc::go(*device, cue, list).ok_or("invalid MSC cue or list")?;
        self.msc_output
            .as_ref()
            .ok_or("MSC output is off")?
            .send(name, packet)
    }

    /// Look for newly started cues, including automatic follows.
    pub fn follow_msc(&mut self, now_us: i64) -> Vec<String> {
        let mut errors = Vec::new();
        if self.msc_send.is_none() {
            return errors;
        }
        if let Some(output) = &self.msc_output {
            errors.extend(output.errors());
        }
        if self.light() != Light::Has {
            if let Some(output) = self.msc_output.as_mut() {
                output.cancel();
            }
            self.msc_seen.clear();
            return errors;
        }
        let Ok(look) = self.look(now_us) else {
            return errors;
        };
        // Establish a fresh baseline after taking the light. Do not send all
        // cues that were already on stage.
        let empty = self.msc_seen.is_empty();
        for list in look.lists {
            let old = self.msc_seen.insert(list.number, list.current.clone());
            if empty || old.as_ref() == Some(&list.current) {
                continue;
            }
            if let Some((show, cue)) = list.current.as_ref().and_then(|id| {
                self.editor
                    .show()
                    .lists
                    .get(&list.number)
                    .and_then(|l| l.cues.number(id).ok().map(|cue| (l.number, cue)))
            }) {
                errors.extend(self.msc_go(cue, Some(&show.to_string())).err());
            }
        }
        errors
    }

    /// Local, opt-in MIDI Show Control. Never controlled by an app or a macro.
    fn msc_order(&mut self, rest: &str) -> Result<String, String> {
        if self.dry
            || self.user.is_some()
            || self.from_input
            || self.editor.in_macro()
            || self.editor.in_song()
            || self.editor.in_calendar()
            || !matches!(&*self.editor.made().from, "" | "terminal")
        {
            return Err("only the local terminal can configure MSC".into());
        }
        if rest == "msc send off" {
            if let Some(output) = self.msc_output.as_mut() {
                output.cancel();
            }
            self.msc_send = None;
            self.msc_seen.clear();
            return Ok("MSC output off".into());
        }
        if let Some(rest) = rest.strip_prefix("msc send ") {
            let (name, value) = rest
                .rsplit_once(' ')
                .ok_or("midi msc send NAME DEVICE|off")?;
            if let Some(output) = self.msc_output.as_mut() {
                output.cancel();
            }
            if value == "off" {
                self.msc_send = None;
                return Ok("MSC output off".into());
            }
            let device = value
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= 127)
                .ok_or("MSC device is 0 to 127")?;
            if name.is_empty() || name.len() > midi::MAX_NAME * 4 {
                return Err("give a MIDI output name".into());
            }
            if self.msc_output.is_none() {
                self.msc_output = Some(crate::msc::Output::with_backend(crate::msc::computer)?);
            }
            self.msc_seen = self
                .look(0)?
                .lists
                .into_iter()
                .map(|l| (l.number, l.current))
                .collect();
            self.msc_send = Some((name.to_string(), device));
            return Ok(format!("MSC output {name}: device {device}"));
        }
        if let Some(cue) = rest.strip_prefix("msc test ") {
            if self.light() != Light::Has {
                return Err("only the computer with the light can send MSC".into());
            }
            self.msc_go(cue, None)?;
            return Ok(format!("MSC test cue {cue} queued"));
        }
        let (name, value) = rest
            .rsplit_once(" msc ")
            .ok_or("midi NAME msc DEVICE|off")?;
        if name.is_empty() || name.len() > midi::MAX_NAME * 4 {
            return Err("give a MIDI input name".into());
        }
        if value == "off" {
            self.msc_inputs.remove(name);
            self.msc_last.remove(name);
            return Ok(format!("MSC off for {name}"));
        }
        let device = value
            .parse::<u8>()
            .ok()
            .filter(|n| *n <= 127)
            .ok_or("MSC device is 0 to 127")?;
        if self.msc_inputs.len() >= midi::MAX_INPUTS && !self.msc_inputs.contains_key(name) {
            return Err("too many MSC inputs".into());
        }
        self.msc_inputs.insert(name.to_string(), device);
        self.msc_last.remove(name);
        Ok(format!("MSC on for {name}, device {device}"))
    }

    /// MIDI from a chosen input. Unknown devices and stale messages do nothing.
    /// One dropped for coming too soon is said in the status and is an error,
    /// at most once in [`MSC_CLOSE`].
    pub fn msc_in(
        &mut self,
        name: &str,
        heard: crate::msc::Heard,
        at: Instant,
        now_us: i64,
    ) -> Result<(), String> {
        use crate::msc::{Command, ALL};
        let Some(&device) = self.msc_inputs.get(name) else {
            return Ok(());
        };
        if (heard.device != device && heard.device != ALL)
            || self.light() != Light::Has
            || at.elapsed() > Duration::from_secs(1)
        {
            return Ok(());
        }
        let close = |from| at.saturating_duration_since(from) < MSC_CLOSE;
        let what = |h: crate::msc::Heard| (h.command, h.cue, h.list);
        let recent = self.msc_last.entry(name.to_string()).or_default();
        recent.carried.retain(|&(from, _)| close(from));
        let why = if recent.carried.iter().any(|&(_, h)| what(h) == what(heard)) {
            Some("the same message again")
        } else if recent.carried.len() >= MSC_BURST {
            Some("too many messages at once")
        } else {
            None
        };
        if let Some(why) = why {
            // Now and then, so that a flood does not flood the replies.
            if recent.said.is_some_and(close) {
                return Ok(());
            }
            recent.said = Some(at);
            let said = format!("MSC from {name}: {why}, so it was dropped");
            self.wrong = (self.wrong.0 + 1, said.clone());
            return Err(said);
        }
        recent.carried.push_back((at, heard));
        let list = match heard.list {
            Some(number) => {
                let shown = number
                    .as_str()
                    .parse::<u64>()
                    .map_err(|_| "invalid MSC list")?;
                self.editor.show().list(shown).ok_or("no such MSC list")?
            }
            None => self.editor.list(),
        };
        let cue = match heard.cue {
            Some(number) => Some(
                self.editor.show().lists[&list]
                    .cues
                    .find_number(number.as_str())
                    .map_err(text)?
                    .ok_or("no such MSC cue")?,
            ),
            None => None,
        };
        match heard.command {
            Command::Go => {
                self.link
                    .act(Do::List(list, cue.map_or(Play::Go, Play::Goto)), now_us)?;
                // Never echo a received MSC Go as another MSC Go.
                let current = self
                    .look(now_us)?
                    .lists
                    .into_iter()
                    .find(|l| l.number == list);
                if let Some(current) = current {
                    self.msc_seen.insert(list, current.current);
                }
                Ok(())
            }
            Command::Stop | Command::Resume => {
                // Pause is global in the present playback engine, after
                // validating any cue/list included by the sender.
                let paused = self.look(now_us)?.paused;
                if paused != (heard.command == Command::Stop) {
                    self.link.act(Do::Pause, now_us)?;
                }
                Ok(())
            }
            Command::Load => Err("MSC Load is not supported by this engine".into()),
        }
    }

    /// Say where the MIDI clock is, as [`Do::Sync`]. One that came more than a
    /// second ago is of no use and left out.
    pub fn clock_sync(&mut self, read: Reading, now_us: i64) -> Result<(), String> {
        let ago = read.at.elapsed();
        if self.midi_clock().is_none() || ago > Duration::from_secs(1) {
            return Ok(());
        }
        // Jitter can put a clock at either end a little outside.
        if !(19.5..=303.0).contains(&read.tempo) {
            return Err("Lumora takes a MIDI clock of 20 to 300 BPM".into());
        }
        let tempo = (read.tempo * SPEED_UNIT).round();
        let tempo = tempo.clamp(f64::from(MIN_TEMPO), f64::from(MAX_TEMPO));
        let at = Timing {
            source: TempoSource::Midi,
            tempo: tempo as u16,
            beat: read.beat,
            within: read.within,
            ago_us: ago.as_micros() as u64,
        };
        self.link.act(Do::Sync(at), now_us).map(drop)
    }

    /// The name of the sound input whose beat the show uses.
    pub fn sound_input(&self) -> Option<&str> {
        self.editor.show().sound_input.as_deref()
    }

    /// The variable that follows the level of the sound, and how.
    pub fn sound_follow(&self) -> Option<sound::Follow> {
        self.editor.show().sound_follow
    }

    /// Whether [`Runner::listen`] is to be called often, for the level.
    pub fn follows_sound(&self) -> bool {
        self.sound_follow().is_some() && self.sound_input().is_some()
    }

    /// The names of the sound inputs that timecode tracks take LTC from. While
    /// there are any, [`Runner::listen`] is to be called often.
    pub fn timecode_inputs(&self) -> BTreeSet<String> {
        let sources = self.editor.show().timecode.sources().into_iter();
        let ltc = |source| match source {
            Source::Ltc(name) => Some(name),
            _ => None,
        };
        sources.filter_map(ltc).collect()
    }

    /// The labels of the sound inputs that are there.
    fn plugged(&self) -> Vec<&str> {
        let there = self.sound.inputs.iter();
        let there = there.filter(|i| i.state != sound::State::Missing);
        there.map(|i| i.label.as_str()).collect()
    }

    /// Give the tracks the positions in a block of the LTC source `name`.
    fn hear_ltc(&mut self, name: String, block: &sound::Block, now_us: i64, now: Instant) {
        let source = Source::Ltc(name.clone());
        if !self.editor.show().timecode.sources().contains(&source) {
            self.ltc.remove(&name);
            return;
        }
        // When the block was heard, on the clock of the tracks, which is that of
        // an engine in here if nothing came before. Else it starts a little
        // before now, as another input's can be earlier.
        let back = match self.link {
            Link::Here(_) => Duration::from_micros(now_us.max(0) as u64),
            Link::There(_) => Duration::from_secs(1),
        };
        let first = now.checked_sub(back).unwrap_or(now);
        let since = *self.timecode_since.get_or_insert(first);
        let heard = match block.at.checked_duration_since(since) {
            Some(after) => after.as_micros() as i64,
            None => -(since.duration_since(block.at).as_micros() as i64),
        };
        self.hear_level(&name, &block.samples);
        let reader = self.ltc.entry(name);
        let reader = reader.or_insert_with(|| sound::LtcReader::new(block));
        // A gap is not read across.
        if !reader.goes_on(block) {
            *reader = sound::LtcReader::new(block);
        }
        for (position, after) in reader.hear(block) {
            self.timecode_in(&source, position, heard + after);
        }
    }

    /// Keep the level of an LTC source: its peak, which holds for a moment, so
    /// that it can be read.
    fn hear_level(&mut self, name: &str, samples: &[f32]) {
        let peak = samples.iter().fold(0f32, |most, s| most.max(s.abs()));
        let level = (20.0 * peak.max(1e-6).log10()).round();
        let level = level.clamp(f32::from(NO_LEVEL), 0.0) as i8;
        match self.ltc_level.get(name) {
            Some(&(held, at)) if held > level && at.elapsed() < LEVEL_HELD => {}
            _ => drop(self.ltc_level.insert(name.into(), (level, Instant::now()))),
        }
    }

    /// The channels of the sound inputs, see [`sound::Watcher::channels`], and
    /// the network cards, see [`artnet_time::Cards`].
    pub fn set_choices(&mut self, channels: BTreeMap<String, u16>, cards: Vec<(String, Ipv4Addr)>) {
        (self.sound_channels, self.cards) = (channels, cards);
    }

    /// What the Timecode part of a page shows. Nothing is looked for here: it
    /// is all from what was last told. Names of devices are for a page to show
    /// as text.
    fn timecode_view(&self, now_us: i64) -> Value {
        // By the clock of what came in, if anything did.
        let since = self.timecode_since;
        let now_us = since.map_or(now_us, |since| since.elapsed().as_micros() as i64);
        let tracks = &self.editor.show().timecode;
        // Looking at a copy changes nothing.
        let status = self.timecode.clone().status(tracks, now_us);
        let listed = self.plugged();
        let all = status.iter().map(|status| {
            let track = tracks.get(status.number);
            let mut level = None;
            let source = track.source.as_ref().map(|source| match source {
                Source::Mtc(name) => json!({ "kind": "mtc", "input": name }),
                Source::Ltc(name) => {
                    let heard = self.ltc_level.get(name);
                    level = heard
                        .filter(|(_, at)| at.elapsed() < STALE)
                        .map(|&(level, _)| level);
                    let (input, channel) = sound::resolve(name, &listed);
                    json!({ "kind": "ltc", "input": input, "channel": channel.unwrap_or(1) })
                }
                Source::Artnet => json!({ "kind": "artnet" }),
                Source::ArtnetIn(of) => json!({
                    "kind": "artnet", "card": of.card, "stream": of.stream, "from": of.from,
                }),
            });
            let position = status.position.map(|at| {
                let rate = at.rate();
                json!({
                    "frame": at.frame(),
                    "per_second": rate.per_second(),
                    "numbers": rate.numbers(),
                    "drop": rate.drops(),
                    "rate": rate.name(),
                })
            });
            json!({
                "number": status.number,
                "name": track.name,
                "source": source,
                "rate": track.rate,
                "offset": track.offset,
                "run_on": track.run_on,
                "state": status.state.name(),
                "position": position,
                "speed": status.speed,
                "wrong_rate": status.wrong_rate.map(crate::timecode::Rate::name),
                "level": level,
            })
        });
        let mut problems = self.ltc_wrong();
        let midi = self.midi_timecode();
        problems.extend(
            self.midi_said
                .iter()
                .filter(|said| {
                    midi.iter()
                        .any(|name| said.starts_with(&format!("MIDI input {name}")))
                })
                .cloned(),
        );
        problems.extend(self.artnet_wrong.iter().cloned());
        json!({ "tracks": all.collect::<Vec<_>>(), "problems": problems })
    }

    /// Add what a source is chosen from to the state: only to that of the page
    /// at this computer, as nobody else can choose one.
    pub fn add_timecode_choices(&self, view: &mut Value) {
        let cards = self.cards.iter();
        let cards = cards.map(|(name, address)| json!({ "name": name, "address": address }));
        view["timecode"]["channels"] = json!(self.sound_channels);
        view["timecode"]["cards"] = cards.collect();
    }

    /// What is wrong with the LTC sources, in words.
    fn ltc_wrong(&self) -> Vec<String> {
        let listed = self.plugged();
        let mut wrong = Vec::new();
        for name in self.timecode_inputs() {
            let (device, channel) = sound::resolve(&name, &listed);
            let found = self.sound.inputs.iter().find(|i| i.label == device);
            let channel = channel.unwrap_or(1);
            let reader = self.ltc.get(&name);
            wrong.extend(match found.map(|i| (&i.state, i.channels)) {
                Some((sound::State::Missing, _)) => {
                    Some(format!("sound input {device} is missing"))
                }
                Some((sound::State::Failed(e), _)) => Some(format!("sound input {device}: {e}")),
                Some((sound::State::Open, channels)) if channel > channels => Some(format!(
                    "sound input {device} has no channel {channel}: it has {channels}"
                )),
                _ if reader.is_some_and(sound::LtcReader::silent) => Some(format!(
                    "timecode from {name}: it gives only silence. Is it muted, or has Lumora no permission to use the microphone?"
                )),
                _ if reader.is_some_and(sound::LtcReader::not_ltc) => Some(format!(
                    "timecode from {name}: the signal is not LTC"
                )),
                _ => None,
            });
        }
        wrong
    }

    fn forget_level(&mut self) {
        self.follower = None;
        self.level_heard = 0;
        self.heard_at = None;
    }

    /// Set the variable that follows the sound, and to 0 the one that no longer
    /// does. It is no command: nothing to undo, and the show stays as saved.
    fn set_followed(&mut self, now_us: i64) -> Result<(), String> {
        let wanted = self.sound_follow().map(|f| f.variable);
        let variables = &self.editor.show().variables;
        let old = self.followed.filter(|&old| {
            Some(old) != wanted
                && variables.iter().any(|v| v.0 == old)
                && variables.calculation(old).is_none()
        });
        if let Some(old) = old {
            self.set_variable(old, 0, now_us)?;
        }
        self.followed = wanted;
        let idle = self.sound_input().is_none();
        let Some(number) = wanted.filter(|&n| !(idle && self.rested == Some(n))) else {
            self.rested = self.rested.filter(|&n| wanted == Some(n));
            return Ok(());
        };
        let fresh = self.heard_at.is_some_and(|at| at.elapsed() < STALE);
        let level = match fresh && !self.input_lost && !idle {
            true => self.level_heard,
            false => 0,
        };
        if self.levels[usize::from(number - 1)] != Some(level) {
            self.set_variable(number, level, now_us)?;
        }
        self.rested = idle.then_some(number);
        Ok(())
    }

    /// Take in what waits of the sound, but not all at once. Returns whether
    /// more may wait, and what could not be done.
    pub fn listen(&mut self, samples: &mut sound::Samples, now_us: i64) -> (bool, Option<String>) {
        self.listen_at(samples, now_us, Instant::now())
    }

    /// Like [`Runner::listen`], with `now` the moment that `now_us` is. An
    /// engine in here counts how long ago a sound was heard from there, so the
    /// beat does not move by the time that it takes to listen.
    pub fn listen_at(
        &mut self,
        samples: &mut sound::Samples,
        now_us: i64,
        now: Instant,
    ) -> (bool, Option<String>) {
        let (mut taken, mut wrong) = (0, None);
        let mut more = true;
        for _ in 0..HEARD_BLOCKS {
            let Some((ltc, block)) = samples.recv() else {
                more = false;
                break;
            };
            taken += block.samples.len();
            match ltc {
                Some(name) => self.hear_ltc(name, &block, now_us, now),
                None => wrong = self.hear(&block, now_us, now).err().or(wrong),
            }
            if taken >= HEARD_SAMPLES {
                break;
            }
        }
        wrong = self.set_followed(now_us).err().or(wrong);
        (more, wrong)
    }

    /// Say where the beat of the sound is, as [`Do::Sync`], if this block of
    /// the chosen input tells. Silence and what is not sure send nothing, and
    /// neither does a sound that was heard more than a second ago.
    fn hear(&mut self, block: &sound::Block, now_us: i64, now: Instant) -> Result<(), String> {
        let Some(name) = self.editor.show().sound_input.as_deref() else {
            self.ear = None;
            return Ok(());
        };
        if let Some(follow) = self.editor.show().sound_follow {
            let goes_on = |f: &sound::Follower| f.goes_on(follow, block);
            if !self.follower.as_ref().is_some_and(goes_on) {
                self.follower = Some(sound::Follower::new(follow, block));
            }
            if let Some(level) = self.follower.as_mut().and_then(|f| f.hear(block)) {
                self.level_heard = level;
            }
            self.heard_at = Some(Instant::now());
        }
        // Also after dropped samples all is heard anew.
        if !self.ear.as_ref().is_some_and(|e| e.goes_on(name, block)) {
            self.ear = Some(Ear::new(name, block));
        }
        let factor = self.sound_scale;
        let found = self.ear.as_mut().map(|e| e.hear(block, factor));
        for (Estimate { tempo, beat }, at) in found.unwrap_or_default() {
            // An engine of its own takes it as of when it gets it.
            let ago = match self.link {
                Link::Here(_) => now.saturating_duration_since(at),
                Link::There(_) => at.elapsed(),
            };
            if ago > Duration::from_secs(1) {
                continue;
            }
            // As the page: a tempo of 20 to 300 BPM, after the factor, is sent.
            if !(20.0..=300.0).contains(&tempo) {
                continue;
            }
            let speed = (tempo * SPEED_UNIT).round();
            let at = Timing {
                source: TempoSource::Sound,
                tempo: speed.clamp(f64::from(MIN_TEMPO), f64::from(MAX_TEMPO)) as u16,
                // How far it was from one beat to the next then.
                beat: (beat * tempo / 60.0).rem_euclid(1.0),
                within: 1,
                ago_us: ago.as_micros() as u64,
            };
            self.link.act(Do::Sync(at), now_us)?;
        }
        Ok(())
    }

    /// Say which sound inputs there are. Returns what is newly wrong with the
    /// used one, each only once for as long as it lasts.
    pub fn set_sound(&mut self, view: sound::View) -> Vec<String> {
        self.sound = view;
        let ltc = self.timecode_inputs();
        self.ltc.retain(|name, _| ltc.contains(name));
        // A reader of an input that is not open starts anew.
        let listed = self.plugged();
        let open = |name: &String| {
            let (device, _) = sound::resolve(name, &listed);
            let mut all = self.sound.inputs.iter();
            all.any(|i| i.label == device && i.state == sound::State::Open)
        };
        let closed: Vec<String> = self.ltc.keys().filter(|n| !open(n)).cloned().collect();
        for name in closed {
            self.ltc.remove(&name);
        }
        let mut wrong = BTreeSet::new();
        if !ltc.is_empty() {
            wrong.extend(self.sound.problem.iter().cloned());
            wrong.extend(self.ltc_wrong());
        }
        if let Some(name) = self.sound_input().map(String::from) {
            wrong.extend(self.sound.problem.iter().cloned());
            let listed = self.plugged();
            let (device, channel) = sound::resolve(&name, &listed);
            let found = self.sound.inputs.iter().find(|i| i.label == device);
            let lost = match found.map(|i| (&i.state, i.channels)) {
                Some((sound::State::Missing, _)) => {
                    Some(format!("sound input {device} is missing"))
                }
                Some((sound::State::Failed(e), _)) => Some(format!("sound input {device}: {e}")),
                Some((sound::State::Open, channels)) => {
                    let beyond = channel.filter(|&n| n > channels);
                    beyond.map(|n| {
                        format!("sound input {device} has no channel {n}: it has {channels}")
                    })
                }
                _ => None,
            };
            if lost.is_some() {
                self.ear = None;
            }
            self.input_lost = lost.is_some() || self.sound.problem.is_some();
            if self.input_lost {
                self.forget_level();
            }
            wrong.extend(lost);
            wrong.extend(self.silence());
        } else {
            self.ear = None;
            self.input_lost = false;
        }
        let new = wrong.difference(&self.sound_said).cloned().collect();
        self.sound_said = wrong;
        new
    }

    /// What to say when the used sound input gives nothing but zeros.
    fn silence(&self) -> Option<String> {
        let name = self.sound_input()?;
        self.ear.as_ref().filter(|e| e.name == name && e.silent())?;
        Some(format!(
            "sound input {name} gives only silence. Give Lumora, or the terminal that it runs in, the permission to use the microphone: on macOS under System Settings, Privacy & Security, Microphone, and on Windows under Settings, Privacy & security, Microphone. Or it is muted"
        ))
    }

    /// The sound inputs that there are and the one that is used: the name,
    /// whether it is used, whether it is missing, and why it cannot be opened.
    fn sound_inputs(&self) -> Vec<(&str, bool, bool, Option<&str>)> {
        let listed = self.plugged();
        let chosen = self.sound_input();
        let chosen = chosen.map(|name| sound::resolve(name, &listed).0);
        let mut all: BTreeMap<&str, (bool, bool, Option<&str>)> = chosen
            .iter()
            .map(|&name| (name, (true, true, None)))
            .collect();
        for input in &self.sound.inputs {
            let used = chosen == Some(input.label.as_str());
            let (missing, why) = match &input.state {
                sound::State::Missing => (true, None),
                sound::State::Failed(e) => (false, Some(e.as_str())),
                _ => (false, None),
            };
            if used || !missing {
                all.insert(&input.label, (used, missing, why.filter(|_| used)));
            }
        }
        let row = |(name, (used, missing, why))| (name, used, missing, why);
        all.into_iter().map(row).collect()
    }

    /// `sound`
    /// `sound beat half`, `sound beat double` and `sound beat normal`. Not a
    /// change of the show, so it is not saved nor taken back.
    fn sound_beat(&mut self, factor: f64, name: &str) -> Reply {
        self.sound_scale = factor;
        if let Some(ear) = self.ear.as_mut() {
            ear.last = None;
        }
        Reply::Text(format!("the beat of the sound is {name}"))
    }

    /// `sound`
    fn sound_text(&self) -> String {
        let mut lines: Vec<String> = self.sound.problem.iter().cloned().collect();
        for (name, used, missing, why) in self.sound_inputs() {
            let used = if used { "used" } else { "not used" };
            let state = match (missing, why) {
                (true, _) => ", missing".to_string(),
                (false, Some(why)) => format!(", {why}"),
                _ => String::new(),
            };
            lines.push(format!("{name}: {used}{state}"));
        }
        if let Some(follow) = self.sound_follow() {
            let band = match follow.band {
                sound::Band::All => "all",
                sound::Band::Low => "low",
                sound::Band::High => "high",
            };
            lines.push(format!(
                "variable {} follows {band} sound with a gain of {} dB",
                follow.variable, follow.gain
            ));
        }
        lines.extend(self.silence());
        let wrong = self.ltc_wrong();
        lines.extend(
            self.timecode_inputs()
                .iter()
                .map(|n| format!("timecode from {n}")),
        );
        lines.extend(wrong);
        match lines.is_empty() {
            true => "there are no sound inputs".into(),
            false => lines.join("\n"),
        }
    }

    /// For the state.
    fn sound_view(&self) -> Value {
        let ear = self.ear.as_ref();
        let ear = ear.filter(|e| Some(e.name.as_str()) == self.sound_input());
        // Only these three are ever set.
        let beat = match self.sound_scale {
            s if s < 1.0 => "half",
            s if s > 1.0 => "double",
            _ => "normal",
        };
        let row = |(name, used, missing, problem)| json!({ "name": name, "used": used, "missing": missing, "problem": problem });
        json!({
            "inputs": self.sound_inputs().into_iter().map(row).collect::<Vec<_>>(),
            "problem": self.sound.problem.clone().or_else(|| self.silence()),
            "input": self.sound_input(),
            "heard": ear.is_some_and(Ear::heard),
            "beat": beat,
            "follow": self.sound_follow(),
            // Whether Lumora hears itself on this system. Else the page offers
            // the microphone of its browser.
            "own": cfg!(any(target_os = "macos", windows)),
        })
    }

    /// The MIDI inputs that are mapped as buttons, for [`crate::controls::Waiting`].
    pub fn midi_buttons(&self) -> BTreeSet<String> {
        let all = self.editor.show().controls.0.iter();
        let buttons = all
            .filter(|(input, c)| !input.starts_with("osc:") && matches!(c, Control::Button { .. }));
        buttons.map(|(input, _)| input.clone()).collect()
    }

    /// Do what a MIDI input did, as [`Runner::control`] does. Several inputs can
    /// hold the same button, which is let go when the last of them does. One
    /// that is closed, or not used, lets go of buttons and moves nothing.
    pub fn midi(&mut self, moved: &Moved, now_us: i64) -> Result<Option<String>, String> {
        let Moved { from, input, value } = moved;
        let value = value.filter(|_| self.midi_chosen().contains(&**from));
        let down = value.is_some_and(|v| v >= 0.5);
        let held = if down {
            let holds = self.holds.entry(input.clone()).or_default();
            holds.insert(from.clone());
            false
        } else {
            let holds = self.holds.get_mut(input);
            let was = holds.is_some_and(|h| h.remove(from));
            self.holds.retain(|_, h| !h.is_empty());
            // Nothing to let go of for one that did not hold it.
            if value.is_none() && !was {
                return Ok(None);
            }
            self.holds.contains_key(input)
        };
        let control = self.editor.show().controls.0.get(input);
        let fader = matches!(control, Some(Control::Fader(_)));
        let button = matches!(control, Some(Control::Button { .. }));
        if value.is_some() {
            self.moved = Some(moved.clone());
        }
        match value {
            Some(_) if held && !fader => Ok(None),
            Some(value) => self.control(input, value, now_us),
            None if held => Ok(None),
            None if button => self.control(input, 0.0, now_us),
            None => {
                self.down.remove(input);
                Ok(None)
            }
        }
    }

    /// Let go of what MIDI inputs hold that are not used any more, at once and
    /// not only when they have closed. Returns what could not be done.
    pub fn let_go_midi(&mut self, now_us: i64) -> Vec<String> {
        let chosen = self.midi_chosen();
        let gone: Vec<Moved> = self
            .holds
            .iter()
            .flat_map(|(input, holds)| {
                let gone = holds.iter().filter(|from| !chosen.contains(&***from));
                gone.map(|from| Moved {
                    from: from.clone(),
                    input: input.clone(),
                    value: None,
                })
            })
            .collect();
        gone.iter()
            .filter_map(|moved| self.midi(moved, now_us).err())
            .collect()
    }

    /// Say which MIDI inputs there are. Returns what is newly wrong with the
    /// used ones, each only once for as long as it lasts.
    pub fn set_midi(&mut self, view: midi::View) -> Vec<String> {
        self.midi = view;
        let chosen = self.midi_wanted();
        let mut wrong = BTreeSet::new();
        if let Some(problem) = self.midi.problem.as_ref().filter(|_| !chosen.is_empty()) {
            wrong.insert(problem.clone());
        }
        for input in self
            .midi
            .inputs
            .iter()
            .filter(|i| chosen.contains(&i.label))
        {
            let name = &input.label;
            match &input.state {
                midi::State::Missing => wrong.insert(format!("MIDI input {name} is missing")),
                midi::State::Failed(e) => wrong.insert(format!("MIDI input {name}: {e}")),
                _ => false,
            };
        }
        let new = wrong.difference(&self.midi_said).cloned().collect();
        self.midi_said = wrong;
        new
    }

    /// The inputs that there are and those that are used: the name, whether it
    /// is used for controls, whether it is missing, and why it cannot be opened.
    /// The one of the clock is among them.
    fn midi_inputs(&self) -> Vec<(&str, bool, bool, Option<&str>)> {
        let chosen = self.midi_chosen();
        let clock = self.midi_clock();
        let mut all: BTreeMap<&str, (bool, bool, Option<&str>)> = chosen
            .iter()
            .map(|name| (name.as_str(), (true, true, None)))
            .collect();
        if let Some(name) = clock {
            all.entry(name).or_insert((false, true, None));
        }
        let wanted_names = self.midi_wanted();
        for input in &self.midi.inputs {
            let used = chosen.contains(&input.label);
            let (missing, why) = match &input.state {
                midi::State::Missing => (true, None),
                midi::State::Failed(e) => (false, Some(e.as_str())),
                _ => (false, None),
            };
            let wanted = wanted_names.contains(&input.label);
            if wanted || !missing {
                all.insert(&input.label, (used, missing, why.filter(|_| wanted)));
            }
        }
        let row = |(name, (used, missing, why))| (name, used, missing, why);
        all.into_iter().map(row).collect()
    }

    /// `midi`
    fn midi_text(&self) -> String {
        let mut lines: Vec<String> = self.midi.problem.iter().cloned().collect();
        lines.extend(
            self.msc_inputs
                .iter()
                .map(|(name, device)| format!("MSC {name}: device {device}")),
        );
        if let Some((name, device)) = &self.msc_send {
            lines.push(format!("MSC output {name}: device {device}"));
        }
        let timecode = self.midi_timecode();
        for (name, used, missing, why) in self.midi_inputs() {
            let mut used = if used { "used" } else { "not used" }.to_string();
            if self.midi_clock() == Some(name) {
                used += ", clock";
            }
            if timecode.contains(name) {
                used += ", timecode";
            }
            let state = match (missing, why) {
                (true, _) => ", missing".to_string(),
                (false, Some(why)) => format!(", {why}"),
                _ => String::new(),
            };
            lines.push(format!("{name}: {used}{state}"));
        }
        match lines.is_empty() {
            true => "there are no MIDI inputs".into(),
            false => lines.join("\n"),
        }
    }

    /// For the state.
    fn midi_view(&self) -> Value {
        let row = |(name, used, missing, problem)| json!({ "name": name, "used": used, "missing": missing, "problem": problem });
        json!({
            "inputs": self.midi_inputs().into_iter().map(row).collect::<Vec<_>>(),
            "problem": self.midi.problem,
            "clock": self.midi_clock(),
            "moved": self.moved.as_ref().map(|m| json!({ "input": m.input, "from": &*m.from })),
            // Whether Lumora reads MIDI itself on this system. Else the page offers
            // the MIDI of its browser for the clock.
            "own": cfg!(any(target_os = "macos", windows)),
        })
    }

    /// The map of MIDI and OSC inputs, for the state: what each does, as it is
    /// kept and in words.
    fn controls_view(&self) -> Vec<Value> {
        let all = self.editor.show().controls.0.iter();
        all.map(|(input, control)| {
            let does = self.editor.control_does(control);
            json!({ "input": input, "control": control, "does": does })
        })
        .collect()
    }

    /// Keep whether an input that is not a button is down.
    fn hold(&mut self, input: &str, down: bool) {
        if !down {
            self.down.remove(input);
        } else if check_input(input).is_ok()
            && (self.down.len() < MAX_DOWN || self.down.contains_key(input))
        {
            self.down.insert(input.to_string(), None);
        }
    }

    /// Do something for an input, which the history then names.
    fn as_input<T>(&mut self, input: &str, what: impl FnOnce(&mut Runner) -> T) -> T {
        let made = self.editor.made().clone();
        self.editor.set_from(&format!("input {input}"));
        self.from_input = true;
        let done = what(self);
        self.from_input = false;
        self.editor.set_made(made);
        done
    }

    /// Set what a fader is for, as the page would.
    fn move_fader(&mut self, fader: &Fader, value: f64, now_us: i64) -> Result<String, String> {
        // To three decimals, which is finer than a level.
        let percent = |least: f64, most: f64| {
            let percent = least + value * (most - least);
            ((percent * 1000.0).round() / 1000.0).clamp(least, most)
        };
        let show = self.editor.show();
        let line = match fader {
            Fader::Variable(number) => {
                let number = *number;
                let level = (value * f64::from(u16::MAX)).round() as u16;
                self.set_variable(number, level, now_us)?;
                return Ok(format!("variable {number} at {}%", master(level)));
            }
            Fader::Master => format!("master {}", percent(0.0, 100.0)),
            Fader::Named(id) => {
                let found = show.masters.get(id).ok_or("the master was deleted")?;
                let (least, most) = found.holds.range();
                format!("master {} {}", found.about.number, percent(least, most))
            }
            Fader::List(id) => {
                let found = show.lists.get(id).ok_or("the cue list was deleted")?;
                format!("level {} {}", percent(0.0, 100.0), found.number)
            }
        };
        match self.command_in(Some(FADERS), &line, now_us)? {
            Reply::Text(text) => Ok(text),
            _ => Err(ODD.into()),
        }
    }

    /// Do the command of a button.
    fn press(&mut self, line: &Line, now_us: i64) -> Result<String, String> {
        let line = self.editor.command_of(line)?;
        // As it is checked, also when a show file has other spaces in it.
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        // Again, as a show file can have what `map` refuses.
        self.editor.can_press(&line)?;
        match self.command(&line, now_us)? {
            Reply::Text(text) => Ok(text),
            _ => Err(format!("an input cannot do {line}")),
        }
    }

    /// Do the steps of a macro, up to a wait. They are one undo step.
    fn run_macro(&mut self, which: &str, now_us: i64) -> Result<Reply, String> {
        let frame = self.frame(which)?;
        // It starts over. Each user on the network has their own.
        let (user, calendar) = (&self.user, self.editor.in_calendar());
        let timeline = &self.running_timeline;
        self.waiting.retain(|w| {
            w.frames[0].id != frame.id
                || w.user != *user
                || w.calendar != calendar
                || w.timeline != *timeline
        });
        let gesture = self.editor.gesture();
        if gesture.is_none() {
            // Unlike those of a page, which are smaller.
            self.macros_run += 1;
            self.editor.set_gesture(Some((1 << 63) + self.macros_run));
        }
        let (name, steps) = (frame.name.clone(), frame.lines.len());
        let mut frames = vec![frame];
        let told = self.skipped.len();
        self.runs += 1;
        let run = self.runs;
        let before = self
            .editor
            .set_in_macro(Some(InMacro { run, waited: false }));
        let result = self.steps(&mut frames, now_us);
        self.editor.set_in_macro(before);
        let skipped = self.skipped.split_off(told);
        let skipped: String = skipped.iter().map(|s| format!(". {s}")).collect();
        let own = self.editor.gesture();
        self.editor.set_gesture(gesture);
        let said = match result.map_err(|e| format!("{e}{skipped}"))? {
            None => format!("{name} is done, {steps} steps"),
            Some(wait) => {
                let done = frames[0].at;
                self.waiting.push(Waiting {
                    frames,
                    gesture: own,
                    run,
                    made: self.editor.made().clone(),
                    place: self.editor.place(),
                    hand: self.editor.hand(),
                    user: self.user.clone(),
                    listed: self.user.as_deref().is_some_and(|name| self.listed(name)),
                    due: Instant::now() + wait,
                    from_input: self.from_input,
                    calendar: self.editor.in_calendar(),
                    timeline: self.running_timeline.clone(),
                });
                format!("{name} waits {} s at step {done} of {steps}", short(wait))
            }
        };
        Ok(Reply::Text(said + &skipped))
    }

    /// Do commands for another program, until one fails. It works in a `place` of
    /// its own, so that the user keeps theirs.
    pub fn work_for(
        &mut self,
        name: &str,
        place: &mut Option<Place>,
        gesture: u64,
        lines: &[String],
        may: impl Fn(&str) -> Result<(), String>,
    ) -> Value {
        // Nothing is done if something in it cannot be.
        if let Err((_, e)) = all_may(lines, &may) {
            return json!({ "done": [], "error": e });
        }
        let (here, made) = (self.editor.place(), self.editor.made().clone());
        let there = place.take().unwrap_or_else(|| self.editor.nowhere());
        let real = self.borrow_from(&here);
        self.editor.set_place(there);
        self.editor.set_from(&format!("app {name}"));
        let who = Person::Program(name.to_string());
        self.editor.locks.seen(&who);
        let (done, error) = match self.locked_out(lines) {
            Err(e) => (Vec::new(), Some(format!("{e}. Nothing was done"))),
            Ok(()) => self.work(Some(gesture), lines, &may),
        };
        *place = Some(self.editor.place());
        self.editor.set_place(here);
        self.real = real;
        self.editor.set_made(made);
        json!({ "done": done, "error": error })
    }

    /// The users of this computer, for `programmer give` and their limits.
    pub fn set_users(&mut self, users: users::Users) {
        self.users = Some(users);
    }

    /// What `user` with these words asks for.
    fn user_order(&mut self, words: &str) -> Result<users::Order, String> {
        // Only a limit needs to know who there is.
        let may_limit = words
            .split_whitespace()
            .any(|w| matches!(w, "units" | "attributes" | "lists"));
        let names = match &self.users {
            Some(users) if may_limit => users.names()?,
            _ => Vec::new(),
        };
        match users::reading(words, &names)? {
            users::Reading::Plain(order) => order.ok_or_else(|| actions::wrong_use("user"))?,
            users::Reading::Limit { user, part, items } => {
                // Also not by way of a macro or an input.
                if self.user.is_some() || self.from_input {
                    return Err("only the person at the computer can do this".into());
                }
                let (limit, said) = self.editor.limit(&user, part, &items)?;
                Ok(users::Order::Limit { user, limit, said })
            }
        }
    }

    /// Do `what` as a user on the network: with their selection, list and
    /// recording, and in their programmer. With `make`, one that has none gets
    /// one. Without it, nothing is kept for one who has not done anything.
    pub fn as_user<T>(
        &mut self,
        name: &str,
        from: &str,
        make: bool,
        what: impl FnOnce(&mut Runner) -> T,
    ) -> Result<T, String> {
        let who = Person::User(name.to_string());
        // One who was away does not get back what was on.
        if self.editor.locks.away(&who) {
            self.lights.remove(&Some(name.to_string()));
        }
        self.editor.locks.seen(&who);
        self.in_seat(name, from, make, what)
    }

    /// [`Runner::as_user`] for what goes on by itself, so that they are not
    /// taken to be here.
    fn in_seat<T>(
        &mut self,
        name: &str,
        from: &str,
        make: bool,
        what: impl FnOnce(&mut Runner) -> T,
    ) -> Result<T, String> {
        let preferred = self.seats.get(name).map_or(0, |seat| seat.hand);
        let hand = self
            .editor
            .hand_of(&users::programmer_name(name), preferred, make)?;
        let made = self.editor.made().clone();
        // The history names them, and the address they came from.
        self.editor.set_who(name);
        self.editor.set_from(from);
        self.editor.set_user(true);
        let limits = self.users.as_ref().and_then(|u| u.limits(name));
        self.editor.set_limits(limits);
        let seat = self.seats.remove(name);
        let keep = make || seat.is_some();
        let away = self.editor.enter(hand, seat.unwrap_or_default());
        self.user = Some(name.to_string());
        let result = what(self);
        self.user = None;
        let seat = self.editor.leave(away);
        self.editor.set_limits(None);
        if keep {
            self.seats.insert(name.to_string(), seat);
        }
        // Back to the desk, also when what was done failed.
        self.editor.set_made(made);
        Ok(result)
    }

    /// Whether this is one of the users now.
    fn listed(&self, name: &str) -> bool {
        let names = self.users.as_ref().and_then(|u| u.names().ok());
        names.is_some_and(|all| all.iter().any(|n| users::same_name(n, name)))
    }

    /// Drop what a user who was removed had here, and stop their macros that
    /// wait. What they set stays in their programmer.
    pub fn forget_user(&mut self, name: &str) {
        let is_it = |other: &str| users::same_name(other, name);
        self.seats.retain(|user, _| !is_it(user));
        self.lights
            .retain(|user, _| !user.as_deref().is_some_and(is_it));
        self.editor.locks.forget(&Person::User(name.to_string()));
        let gone = Person::User(name.to_string());
        self.gel_choices.retain(|(who, _)| !who.is(&gone));
        self.waiting
            .retain(|w| !w.user.as_deref().is_some_and(is_it));
    }

    /// Do the commands of a user on the network, until one fails. They have a
    /// selection and a programmer of their own, see [`Runner::as_user`]. They can do what a program
    /// with their right can, and what a macro or a song does for them is as
    /// little as what it may do for an input. Returns the last reply.
    pub fn work_as(
        &mut self,
        name: &str,
        from: &str,
        right: Right,
        gesture: Option<u64>,
        lines: &[String],
    ) -> Result<String, String> {
        let taken = self.taken();
        let may = |line: &str| may_do(name, right, line, &taken);
        all_may(lines, &may).map_err(|(_, e)| e)?;
        // Other than those of other users, of the page, programs and macros, so
        // that no undo step holds what two of them did.
        let gesture = gesture.map(|g| {
            let mut hasher = std::hash::DefaultHasher::new();
            (name, g).hash(&mut hasher);
            (1 << 61) | (hasher.finish() >> 3)
        });
        let (mut done, error) = self.as_user(name, from, right > Right::Look, |runner| {
            runner.from_input = true;
            let refused = runner.rehearse(|r| r.work(gesture, lines, &may).1);
            let refused = match refused {
                Some(e) => Some(e),
                None => runner.locked_out(lines).err().map(Some),
            };
            let worked = match refused {
                Some(e) => (Vec::new(), e.map(|e| format!("{e}. Nothing was done"))),
                None => runner.work(gesture, lines, &may),
            };
            runner.from_input = false;
            worked
        })?;
        if let Some(e) = error {
            return Err(e);
        }
        let last = done.pop().unwrap_or_default();
        Ok(last["reply"].as_str().unwrap_or_default().to_string())
    }

    /// Try what a user with limits asks for and go back, so that nothing of it
    /// is done if the limits or a lock refuse a part. Returns what the trial
    /// gave if they did.
    fn rehearse<T>(&mut self, run: impl FnOnce(&mut Runner) -> T) -> Option<T> {
        // Not in a trial.
        if self.dry || !self.editor.limited() {
            return None;
        }
        let (done, denied) = self.in_trial(run);
        denied.then_some(done)
    }

    /// Do `run` and go back, with nothing sent to the engine and no macro left
    /// waiting. Also tells whether something was refused.
    fn in_trial<T>(&mut self, run: impl FnOnce(&mut Runner) -> T) -> (T, bool) {
        let trial = self.editor.trial();
        let (waiting, song) = (self.waiting.clone(), self.song.clone());
        let (macros_run, skipped) = (self.macros_run, self.skipped.len());
        self.editor.take_denied();
        (self.dry, self.unsent, self.tried) = (true, false, self.editor.revision());
        let done = run(self);
        self.dry = false;
        let denied = self.editor.take_denied();
        self.editor.end_trial(trial);
        (self.waiting, self.song, self.macros_run) = (waiting, song, macros_run);
        self.skipped.truncate(skipped);
        (done, denied)
    }

    /// Refuse lines that are sent together, before any is done, if a lock could
    /// stop them part way: one is in the way of a line, or the trial cannot
    /// tell. Lines that only play and select are never refused, and macros
    /// and songs leave out what is locked.
    pub fn locked_out(&mut self, lines: &[String]) -> Result<(), String> {
        let who = Person::of(self.editor.made());
        let could = lines.len() > 1 && lines.iter().any(|l| self.may_change(l));
        if self.dry || !could || !self.editor.locks.others(&who) {
            return Ok(());
        }
        // A macro stops at a wait, as it will.
        (self.exact, self.unsure) = (true, false);
        let (done, denied) = self.in_trial(|r| {
            for (i, line) in lines.iter().enumerate() {
                // After these, there is another show, with no locks.
                let word = line.split_whitespace().next();
                if matches!(word, Some("open" | "open!" | "new" | "new!")) {
                    break;
                }
                let done = r.command(line, 0);
                let line = outside_link::shown(line);
                done.map_err(|e| format!("command {} ({line}): {e}", i + 1))?;
            }
            Ok(())
        });
        self.exact = false;
        // Another error stops the real one at the same line, with all before it
        // tried.
        match denied || self.unsure {
            true => done,
            false => Ok(()),
        }
    }

    /// Whether this line can change what can be locked, other than by a macro
    /// or a song.
    fn may_change(&self, line: &str) -> bool {
        if let Ok(Some(lines)) = crate::words::translate_beside(line, &self.taken()) {
            if lines.len() > 1 || lines.first().is_some_and(|l| l != line) {
                return lines.iter().any(|l| self.may_change(l));
            }
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let line = words.join(" ");
        let Some(&word) = words.first() else {
            return false;
        };
        if word == "run" || word == "song" && is_song_order(&words[1..].join(" ")) {
            return false;
        }
        let Some(action) = actions::action_of(&line) else {
            return !self.editor.sets(word);
        };
        match action.kind {
            Kind::Play | Kind::Select | Kind::Tell => false,
            Kind::Values => matches!(word, "group" | "preset" | "undo" | "redo"),
            // Only these forms change an effect of the library.
            Kind::Effects if word == "effect" => words.len() > 2 && words[1].parse::<u64>().is_ok(),
            Kind::Effects => word == "copy",
            _ => true,
        }
    }

    /// A lock has refused a change in a macro or a song, which goes on.
    fn skip(&mut self, what: String) -> String {
        let said = format!("!!! NOT CHANGED: {what}");
        if !self.dry {
            self.wrong = (self.wrong.0 + 1, said.clone());
        }
        said
    }

    /// The page at this computer has asked for the state, so the person there
    /// is here.
    pub fn desk_seen(&mut self) {
        self.editor.locks.seen(&Person::Desk);
    }

    /// Another program has asked for something.
    pub fn program_seen(&mut self, name: &str) {
        let who = Person::Program(name.to_string());
        self.editor.locks.seen(&who);
    }

    /// Another clock for the locks, to test them.
    pub fn set_clock(&mut self, now: impl Fn() -> Instant + Send + Sync + 'static) {
        self.editor.locks.set_clock(Arc::new(now));
    }

    /// Refuse what a user with limits cannot do at all.
    fn unlimited(&mut self, what: &str) -> Result<(), String> {
        match self.editor.limited() {
            true => Err(self.editor.deny(what)),
            false => Ok(()),
        }
    }

    /// Refuse an order for a cue list that the limits do not allow. A start or
    /// a release ends a pause, which holds all lists.
    fn may_order(&mut self, list: u64, what: &Play, now_us: i64) -> Result<(), String> {
        self.editor.may_play(list)?;
        let ends_pause = !matches!(what, Play::Level(_));
        if ends_pause && self.editor.limited() && self.look(now_us)?.paused {
            self.unlimited("the pause of all")?;
        }
        Ok(())
    }

    /// An order for a cue list, unless it is only tried.
    fn order_list(&mut self, list: u64, what: Play, now_us: i64) -> Result<(), String> {
        if self.dry {
            self.unsent = true;
            return Ok(());
        }
        let observe = self.msc_send.is_some() && self.light() == Light::Has;
        let starts = matches!(&what, Play::Go | Play::Back | Play::Goto(_));
        let goto = matches!(&what, Play::Goto(_));
        let before = if observe && starts {
            self.look(now_us)
                .ok()
                .and_then(|look| look.lists.into_iter().find(|l| l.number == list))
                .and_then(|l| l.current)
        } else {
            None
        };
        self.link.act(Do::List(list, what), now_us)?;
        if observe && starts {
            if let Ok(look) = self.look(now_us) {
                if let Some(current) = look.lists.into_iter().find(|l| l.number == list) {
                    self.msc_seen.insert(list, current.current.clone());
                    if (goto || current.current != before) && current.current.is_some() {
                        if let Some((number, cue)) = current.current.as_ref().and_then(|id| {
                            self.editor
                                .show()
                                .lists
                                .get(&list)
                                .and_then(|l| l.cues.number(id).ok().map(|cue| (l.number, cue)))
                        }) {
                            // Playback has succeeded; a failed enqueue must
                            // never tell the operator that Go itself failed.
                            if let Err(e) = self.msc_go(cue, Some(&number.to_string())) {
                                self.wrong = (self.wrong.0 + 1, e);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A trial sends nothing to the engine, so after a change it does not know
    /// what the engine would then tell. Refuse what goes by that: what would
    /// be tried could differ from what is done.
    fn can_try(&mut self, word: &str, rest: &str, now_us: i64) -> Result<(), String> {
        // To go to a snapshot changes nothing that can be locked.
        let recall = word == "snapshot" && actions::snapshot_change(rest).is_none();
        if !self.dry || recall && !self.editor.limited() {
            return Ok(());
        }
        let set = self.editor.revision() != self.tried;
        let by = rest.split_whitespace().next() == Some("by") && self.editor.sets(word);
        let stale = match word {
            // What is sent, with what is set by hand.
            "select" => !matches!(rest.trim(), "last" | "all of them") && (self.unsent || set),
            "update" | "snapshot" => self.unsent,
            // What is set by hand is known, but not what a cue has taken.
            "capture" | "aim" => self.unsent || set && !self.look(now_us)?.passed.is_empty(),
            _ if by => self.unsent || set && !self.look(now_us)?.passed.is_empty(),
            _ => self.unsent && EFFECTS.contains(&word),
        };
        self.unsure |= stale;
        match stale {
            true => Err(self.editor.untried(word)),
            false => Ok(()),
        }
    }

    /// [`Runner::set_pages`] for a user on the network. A button with a command
    /// that they may not give can stay as it is, but they cannot make one.
    pub fn set_pages_as(
        &mut self,
        right: Right,
        known: u64,
        pages: Vec<Page>,
    ) -> Result<Value, String> {
        // Others press the buttons.
        if pages != self.pages {
            self.unlimited("the canvas")?;
        }
        let may = |line: &Line| {
            let line = self.editor.command_of(line);
            line.is_ok_and(|line| {
                apps::needs_beside(&line, &self.taken()).is_ok_and(|needs| needs <= right)
            })
        };
        let parts = self.pages.iter().flat_map(|p| &p.parts);
        let mut there: Vec<_> = parts.map(|p| (&p.kind, &p.text, &p.own)).collect();
        for part in pages.iter().flat_map(|p| &p.parts) {
            if part.lines()?.iter().all(&may) {
                continue;
            }
            let same = |p: &(_, _, _)| *p == (&part.kind, &part.text, &part.own);
            let Some(at) = there.iter().position(same) else {
                return Err("only the user can make or change a button that does this".into());
            };
            there.swap_remove(at);
        }
        self.set_pages(known, pages)
    }

    /// Do commands until one fails, each only if it `may`. Returns what was done.
    fn work(
        &mut self,
        gesture: Option<u64>,
        lines: &[String],
        may: &impl Fn(&str) -> Result<(), String>,
    ) -> (Vec<Value>, Option<String>) {
        let mut done = Vec::new();
        let mut error = None;
        for (i, line) in lines.iter().enumerate() {
            // What a song does needs its own right, and only now it is known
            // which song that is.
            let may_run = self.song_runs(line).map_or(Ok(()), |command| may(&command));
            let chosen = (
                self.midi_chosen().clone(),
                self.midi_clock().map(String::from),
            );
            let heard = (self.sound_input().map(String::from), self.sound_follow());
            let back = match self.song_runs(line).as_deref().unwrap_or(line).trim() {
                "redo" => "undo",
                _ => "redo",
            };
            // For a user on the network or a program, Undo and Redo must not
            // move the light either.
            let program = self.editor.made().from.starts_with("app ");
            self.editor.keep_outputs(self.from_input || program);
            let reply = may_run.and_then(|()| match self.command_in(gesture, line, 0) {
                Ok(Reply::Text(text)) => Ok(text),
                Ok(_) => Err("only the user can do this".to_string()),
                Err(e) => Err(e),
            });
            self.editor.keep_outputs(false);
            // Undo and redo can bring back another choice of inputs.
            let reply = reply.and_then(|text| {
                if *self.midi_chosen() == chosen.0 && self.midi_clock() == chosen.1.as_deref() {
                    return Ok(text);
                }
                self.command_in(gesture, back, 0)?;
                Err("only the user can choose MIDI inputs".to_string())
            });
            let reply = reply.and_then(|text| {
                let what = if self.sound_input() != heard.0.as_deref() {
                    "choose the sound input"
                } else if self.sound_follow() != heard.1 {
                    "choose what follows the sound"
                } else {
                    return Ok(text);
                };
                self.command_in(gesture, back, 0)?;
                Err(format!("only the user can {what}"))
            });
            match reply {
                Ok(reply) => done.push(json!({ "command": line, "reply": reply })),
                Err(e) => {
                    let line = outside_link::shown(line);
                    error = Some(format!("command {} ({line}): {e}", i + 1));
                    break;
                }
            }
        }
        (done, error)
    }

    fn frame(&self, which: &str) -> Result<Begun, String> {
        let (id, name, lines) = self.editor.steps_of(which)?;
        Ok(Begun {
            id,
            name,
            lines,
            at: 0,
        })
    }

    /// Go on until all is done, or until there is something to wait for.
    fn steps(&mut self, frames: &mut Vec<Begun>, now_us: i64) -> Result<Option<Duration>, String> {
        while let Some(frame) = frames.last_mut() {
            let Some(line) = frame.lines.get(frame.at).cloned() else {
                frames.pop();
                continue;
            };
            frame.at += 1;
            let (name, at) = (frame.name.clone(), frame.at);
            let denied = self.editor.begin_step();
            let done = self.step(&line, frames, now_us);
            // A step can undo a change of the setlist.
            self.follow_song();
            match done {
                Ok(None) => {}
                Ok(wait) => return Ok(wait),
                // A lock keeps nothing from being played.
                Err(e) if self.editor.skip_blocked(denied) => {
                    let command = self.editor.command_of(&line).unwrap_or_default();
                    let said = self.skip(format!("{name} step {at} ({command}): {e}"));
                    self.skipped.push(said);
                }
                Err(e) => {
                    let at = |e, f: &Begun| {
                        let line = self.editor.command_of(&f.lines[f.at - 1]);
                        let line = line.map_or(String::new(), |line| format!(" ({line})"));
                        format!("{} stopped at step {}{line}: {e}", f.name, f.at)
                    };
                    return Err(frames.iter().rev().fold(e, at));
                }
            }
        }
        Ok(None)
    }

    fn step(
        &mut self,
        line: &Line,
        frames: &mut Vec<Begun>,
        now_us: i64,
    ) -> Result<Option<Duration>, String> {
        // Now, as it can have got another number while the macro waited.
        let line = self.editor.command_of(line)?;
        // As it is read when done, also with spaces around it.
        let line = line.trim();
        match line.split_once(' ') {
            // A trial goes on at once, to see all of it.
            Some(("wait", words)) => {
                let wait = self.wait(words, now_us)?;
                return Ok((self.exact || !self.dry).then_some(wait));
            }
            Some(("run", which)) => {
                let frame = self.frame(which)?;
                if frames.iter().any(|f| f.id == frame.id) {
                    return Err(format!("{} runs itself", frame.name));
                }
                frames.push(frame);
                return Ok(None);
            }
            // Also in a show file edited by hand, so that a song cannot run
            // itself through a macro.
            Some(("song", _)) => return Err("a macro cannot do this".into()),
            Some(("midi" | "sound", _)) => return Err("a macro cannot do this".into()),
            _ if actions::is_give(line) || actions::is_source(line) => {
                return Err("a macro cannot do this".into())
            }
            _ => {}
        }
        // A macro can do more than an entry of the calendar.
        if self.editor.in_calendar() && apps::needs_beside(line, &self.taken()).is_err() {
            return Err(format!("{} cannot do this", self.editor.scheduled()));
        }
        // Also in a show file edited by hand.
        if self.from_input && !input_may(line, &self.taken()) {
            return Err("an input cannot do this".into());
        }
        match self.command_words(line, now_us, false)? {
            Reply::Text(_) => Ok(None),
            _ => Err("a macro cannot do this".into()),
        }
    }

    fn wait(&self, words: &str, now_us: i64) -> Result<Duration, String> {
        macros::wait(words, f64::from(self.tempo(now_us)) / SPEED_UNIT)
    }

    /// When the next macro goes on, if one waits.
    pub fn due(&self) -> Option<Instant> {
        self.waiting.iter().map(|w| w.due).min()
    }

    /// Let the macros go on that have waited long enough. Call this at
    /// [`Runner::due`]. Returns what went wrong.
    pub fn go_on(&mut self, now: Instant, now_us: i64) -> Vec<String> {
        let mut wrong = Vec::new();
        loop {
            let ready = self
                .waiting
                .iter()
                .enumerate()
                .filter(|(_, w)| w.due <= now);
            let Some((i, _)) = ready.min_by_key(|(_, w)| w.due) else {
                return wrong;
            };
            let job = self.waiting.remove(i);
            if job.calendar && self.light() != Light::Has {
                let text = no_light(&job);
                self.wrong = (self.wrong.0 + 1, text.clone());
                wrong.push(text);
                continue;
            }
            let done = match job.user.clone() {
                None => self.go_on_with(job, now_us),
                // Removed by another Lumora, so their limits are gone too.
                Some(name) if job.listed && !self.listed(&name) => Err(format!(
                    "{name} is no user any more, so their macro stopped"
                )),
                Some(name) => {
                    // It goes on from the address it was started from.
                    let from = job.made.from.clone();
                    self.in_seat(&name, &from, true, |r| {
                        // The limits or the show can have changed.
                        match r.rehearse(|r| r.go_on_with(job.clone(), now_us)) {
                            Some(refused) => refused,
                            None => r.go_on_with(job, now_us),
                        }
                    })
                    .and_then(|done| done)
                }
            };
            wrong.append(&mut self.skipped);
            if let Err(e) = done {
                self.wrong = (self.wrong.0 + 1, e.clone());
                wrong.push(e);
            }
        }
    }

    /// Go on with a macro that has waited.
    fn go_on_with(&mut self, mut job: Waiting, now_us: i64) -> Result<(), String> {
        if !job.calendar && self.editor.hand() != job.hand {
            return Err(format!(
                "{} stopped: the editing programmer changed while it waited",
                job.frames[0].name
            ));
        }
        // It works where it was, and so does the user.
        let (here, made) = (self.editor.place(), self.editor.made().clone());
        // What the calendar does never stays on the desk.
        let moved = job.calendar || here != job.place;
        // Where they are the same, what `gel` applied last holds.
        let there = if moved { job.place } else { here.clone() };
        let real = self.real.clone();
        if moved {
            self.borrow_from(&here);
        }
        self.editor.set_place(there);
        self.editor.set_made(job.made.clone());
        self.editor.set_gesture(job.gesture);
        self.from_input = job.from_input;
        self.set_scheduled(job.calendar, job.timeline.clone());
        let run = job.run;
        let before = self
            .editor
            .set_in_macro(Some(InMacro { run, waited: true }));
        let result = self.steps(&mut job.frames, now_us);
        self.editor.set_in_macro(before);
        self.from_input = false;
        self.set_scheduled(false, None);
        self.editor.set_gesture(None);
        self.editor.set_made(made);
        job.place = self.editor.place();
        job.hand = self.editor.hand();
        if moved {
            self.editor.set_place(here);
        }
        self.real = real;
        if let Some(wait) = result? {
            // From when it should have been, so that it keeps the time.
            job.due += wait;
            self.waiting.push(job);
        }
        Ok(())
    }

    /// Stop the macros that wait, or one of them.
    fn halt(&mut self, which: &str) -> Result<String, String> {
        let id = match which {
            "" => None,
            which => Some(self.editor.macro_id(which)?),
        };
        // A user on the network stops only their own.
        let user = &self.user;
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|w| {
                (user.is_none() || w.user == *user)
                    && id.as_ref().is_none_or(|id| w.frames[0].id == *id)
            });
        self.waiting = stay;
        let tell = |w: &Waiting| {
            let f = &w.frames[0];
            format!("{} stopped at step {} of {}", f.name, f.at, f.lines.len())
        };
        let lines: Vec<String> = gone.iter().map(tell).collect();
        Ok(match lines.is_empty() {
            true => "no macro waits".into(),
            false => lines.join("\n"),
        })
    }

    /// A source of timecode read `position` at `now_us`, see [`crate::tracks`].
    pub fn timecode_in(&mut self, source: &Source, position: Timecode, now_us: i64) {
        let tracks = &self.editor.show().timecode;
        self.timecode.feed(tracks, source, position, now_us);
    }

    /// What the MIDI input `input` said at `at` about where it is.
    pub fn mtc_in(&mut self, input: &str, heard: mtc::Heard, at: Instant) {
        // A little before the first, as another input's can be earlier.
        let second = Duration::from_secs(1);
        let first = at.checked_sub(second).unwrap_or(at);
        let since = *self.timecode_since.get_or_insert(first);
        let now_us = at.saturating_duration_since(since).as_micros() as i64;
        let source = Source::Mtc(input.into());
        match heard.locate {
            true => {
                let tracks = &self.editor.show().timecode;
                self.timecode
                    .locate(tracks, &source, heard.position, now_us);
            }
            false => self.timecode_in(&source, heard.position, now_us),
        }
    }

    /// Have `listener` hear what the tracks want of Art-Net, and give them what
    /// it heard. To be called when it wakes, and now and then. Returns what is
    /// newly wrong, each only once for as long as it lasts.
    pub fn follow_artnet(&mut self, listener: &mut artnet_time::Listener) -> Vec<String> {
        let mut wanted = BTreeSet::new();
        let mut unnamed = Vec::new();
        for number in 1..=tracks::MAX_TRACKS {
            match self.editor.show().timecode.get(number).source {
                Some(Source::ArtnetIn(of)) => drop(wanted.insert(of)),
                Some(Source::Artnet) => unnamed.push(number),
                _ => {}
            }
        }
        listener.set_wanted(&wanted);
        for heard in listener.take() {
            // As for MTC.
            let second = Duration::from_secs(1);
            let first = heard.at.checked_sub(second).unwrap_or(heard.at);
            let since = *self.timecode_since.get_or_insert(first);
            let now_us = heard.at.saturating_duration_since(since).as_micros() as i64;
            self.timecode_in(&Source::ArtnetIn(heard.of), heard.position, now_us);
        }
        let mut wrong = listener.wrong();
        wrong.extend(unnamed.into_iter().map(|n| {
            format!("timecode track {n} names no network card for Art-Net, so nothing is read: say timecode {n} source artnet and the address of the card")
        }));
        let new = wrong.difference(&self.artnet_wrong).cloned().collect();
        self.artnet_wrong = wrong;
        new
    }

    /// Where the timecode tracks are at `now_us`.
    pub fn timecode_tracks(&mut self, now_us: i64) -> Vec<tracks::Status> {
        self.timecode.status(&self.editor.show().timecode, now_us)
    }

    fn timecode_text(&mut self, now_us: i64) -> String {
        // By the clock of what came in, if anything did.
        let since = self.timecode_since;
        let now_us = since.map_or(now_us, |since| since.elapsed().as_micros() as i64);
        let status = self.timecode_tracks(now_us);
        let mut text = self.editor.show().timecode.lines(&status);
        for wrong in &self.artnet_wrong {
            text = text + "\n" + wrong;
        }
        text
    }

    /// [`Runner::command`] without recording it.
    fn one(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        if word == "delegate" {
            return self.delegate_command(rest.trim(), now_us).map(Reply::Text);
        }
        // They go by what the operator did last, or by their holds. And what
        // a timeline runs does not play timelines.
        if self.editor.in_calendar()
            && matches!(
                word,
                "undo" | "redo" | "restore" | "lock" | "unlock" | "timeline"
            )
        {
            return Err(format!("{} cannot {word}", self.editor.scheduled()));
        }
        // What the engine gets that is over more than a user with limits has.
        let over_all = match (word, rest.trim()) {
            // Only the terminal does these, but nothing before them either.
            ("backup" | "main", _) => Some("which computer has the light"),
            ("network", _) => Some("which networks are sent on"),
            ("master", _) => Some("the masters"),
            ("blackout", _) => Some("blackout"),
            ("freeze", _) => Some("freeze"),
            ("p", _) => Some("the pause of all"),
            ("tap" | "one" | "speedmaster", _) => Some("the tempo"),
            // With a cue number first, it is an edit.
            ("tempo", bpm) if !bpm.contains(' ') => Some("the tempo"),
            ("variable", _) => Some("the variables"),
            // Its events are over more than any user has.
            ("timeline", words) if !actions::changes_timeline(line) && words.contains(' ') => {
                Some("the timelines")
            }
            ("sound", words) if !words.is_empty() => Some("the sound input"),
            _ => None,
        };
        if let Some(what) = over_all {
            self.unlimited(what)?;
            // These need no lock, and a trial sends nothing.
            if self.dry {
                self.unsure = true;
                return Ok(Reply::Text(String::new()));
            }
        }
        // First of all, so that no other problem can stand in the way.
        if let ("master", Some((which, level))) = (word, rest.trim().rsplit_once(' ')) {
            let masters = &self.editor.show().masters;
            let id = masters.find(which.trim())?;
            let m = masters.get(&id).ok_or(ODD)?;
            let level = m.holds.level(level)?;
            let reply = format!("master {} at {}%", m.about.name, m.holds.percent(level));
            self.link.act(Do::Submaster(id, level), now_us)?;
            return Ok(Reply::Text(reply));
        }
        if let Some(what) = darken(word, rest.trim()) {
            let Answer::Dark { blackout, master } = self.link.act(what?, now_us)? else {
                return Err(ODD.into());
            };
            let dark = dark(blackout, master);
            return Ok(Reply::Text(dark.unwrap_or("full light".into())));
        }
        if matches!(word, "highlight" | "remdim") {
            return self.set_light(word, rest.trim(), now_us).map(Reply::Text);
        }
        if word == "freeze" {
            self.link.act(freeze(rest.trim())?, now_us)?;
            let on = self.look(now_us)?.freeze;
            return Ok(Reply::Text(if on { FREEZE } else { NO_FREEZE }.into()));
        }
        // An empty line is go.
        if !(word.is_empty() || actions::known(word) || self.editor.sets(word)) {
            return Err(actions::unknown(word));
        }
        if let Link::Here(stage) = &mut self.link {
            stage.advance(now_us)?;
        }
        if let Some(play) = self.play(word, rest.trim()) {
            let (list, what) = play?;
            self.may_order(list, &what, now_us)?;
            let heard = self.event_line(word, rest, list, &what);
            self.order_list(list, what, now_us)?;
            let kept = heard.and_then(|line| self.keep_event(&line));
            let status = self.status(list, now_us)?;
            return Ok(Reply::Text(match kept {
                Some(kept) => format!("{status}. {kept}"),
                None => status,
            }));
        }
        let mut kept = None;
        let what = match (word, rest.trim()) {
            ("r", "all") => {
                let mut on = self.look(now_us)?.lists;
                on.retain(|l| l.current.is_some());
                for list in &on {
                    self.may_order(list.number, &Play::Release, now_us)?;
                }
                for list in on {
                    self.order_list(list.number, Play::Release, now_us)?;
                }
                kept = self.keep_event("r all");
                None
            }
            ("run", which) if !which.is_empty() => return self.run_macro(which, now_us),
            ("halt", which) => return self.halt(which).map(Reply::Text),
            ("snapshot", which)
                if !which.is_empty() && actions::snapshot_change(which).is_none() =>
            {
                let said = self.recall(which, now_us)?;
                let kept = self.keep_event(&format!("snapshot {which}"));
                return Ok(Reply::Text(match kept {
                    Some(kept) => format!("{said}. {kept}"),
                    None => said,
                }));
            }
            ("song", words) if is_song_order(words) => {
                return self.play_song(words, now_us).map(Reply::Text)
            }
            ("variable", words) => return self.variable(words, now_us).map(Reply::Text),
            ("wait", words) if !words.is_empty() => {
                let wait = self.wait(words, now_us)?;
                if self.editor.recorded().is_none() {
                    return Err("only a macro can wait. Use wait while you record one, or add MACRO wait SECONDS".into());
                }
                return Ok(Reply::Text(format!(
                    "the macro waits {} s here",
                    short(wait)
                )));
            }
            ("p", "") => Some(Do::Pause),
            ("s", "") => None,
            ("tap", "") => return self.rhythm(1, Rhythm::Tap, now_us).map(Reply::Text),
            ("one", "") => return self.rhythm(1, Rhythm::One, now_us).map(Reply::Text),
            ("speedmaster", words) => return self.speed_master(words, now_us).map(Reply::Text),
            // With a cue number first, it is an edit.
            ("tempo", bpm) if !bpm.contains(' ') => {
                let what = Rhythm::Tempo(editor::tempo(bpm)?);
                return self.rhythm(1, what, now_us).map(Reply::Text);
            }
            ("save", "") => return Ok(Reply::Save(None)),
            ("save", file) => return Ok(Reply::Save(Some(file.to_string()))),
            ("backup", "take") => return Ok(Reply::Take { anyway: false }),
            ("backup", "take anyway") => return Ok(Reply::Take { anyway: true }),
            ("main", "take") => return Ok(Reply::MainTake { anyway: false }),
            ("main", "take anyway") => return Ok(Reply::MainTake { anyway: true }),
            ("network", words) => {
                let (network, on) = match words.split_whitespace().collect::<Vec<_>>()[..] {
                    ["1", "on"] => (0, true),
                    ["1", "off"] => (0, false),
                    ["2", "on"] => (1, true),
                    ["2", "off"] => (1, false),
                    _ => return Err(actions::wrong_use("network")),
                };
                return Ok(Reply::Network { network, on });
            }
            ("cards", "") => return Ok(Reply::Text(crate::sending::cards())),
            ("send", words) => {
                self.unlimited("output on all network cards")?;
                crate::sending::Change::parse(words)?;
                return Ok(Reply::Text(
                    "Ask for output directly on the control page".into(),
                ));
            }
            ("yes", "") => {
                self.unlimited("output on all network cards")?;
                return Ok(Reply::Text(
                    "Confirm output directly on the control page".into(),
                ));
            }
            ("networks", "") => return Ok(Reply::Text(self.networks_text())),
            ("apps", "") => return Ok(Reply::Apps(apps::Order::List)),
            ("app", words) => return apps::order(words).ok_or(APP)?.map(Reply::Apps),
            ("users", "") => {
                let names = self.editor.limit_names();
                return Ok(Reply::Users(users::Order::ListIn(names)));
            }
            ("user", words) => return self.user_order(words).map(Reply::Users),
            ("midi", "") => return Ok(Reply::Text(self.midi_text())),
            ("midi", rest) if rest.contains(" msc ") || rest.starts_with("msc ") => {
                return self.msc_order(rest).map(Reply::Text);
            }
            ("outside", "") => return Ok(Reply::Text(self.outside_text())),
            ("timeline", words) if !actions::changes_timeline(line) || is_record(words) => {
                return self.timeline_command(rest, now_us).map(Reply::Text)
            }
            ("timecode", "") => return Ok(Reply::Text(self.timecode_text(now_us))),
            ("sound", "") => return Ok(Reply::Text(self.sound_text())),
            ("sound", "beat half") => return Ok(self.sound_beat(0.5, "half")),
            ("sound", "beat double") => return Ok(self.sound_beat(2.0, "double")),
            ("sound", "beat normal") => return Ok(self.sound_beat(1.0, "normal")),
            ("osc", words) => {
                let order = osc::order(words).ok_or_else(|| actions::wrong_use("osc"))?;
                return Ok(Reply::Osc(order));
            }
            ("plugins", "") => return Ok(Reply::Plugins(Order::List)),
            ("plugin", words) => return order(words).map(Reply::Plugins),
            ("gels", words) => return self.gels(words).map(Reply::Text),
            ("gel", _) if actions::is_gel_import(line) => {
                return self.typed_import(line).map(Reply::Text)
            }
            ("emitter", _) if actions::is_emitter_import(line) => {
                return self.typed_import(line).map(Reply::Text);
            }
            ("emitter", words) => return self.emitters(words).map(Reply::Text),
            ("why", _) if self.dry => return Ok(Reply::Text(String::new())),
            ("why", words) => return self.why_text(words, now_us).map(Reply::Text),
            ("help", word) => return actions::help(word).map(Reply::Text),
            ("earlier", "") => return Ok(Reply::Versions),
            ("open" | "new" | "earlier", _) if !self.is_saved() => {
                return Err(format!(
                    "the show is not saved. Use save, or {word}! to go on without saving"
                ))
            }
            ("open" | "open!", file) if !file.is_empty() => return Ok(Reply::Open(file.into())),
            ("new" | "new!", file) if !file.is_empty() => {
                let with = file.strip_prefix("with lamps ").map(str::trim);
                return Ok(Reply::New {
                    file: with.unwrap_or(file).into(),
                    lamps: with.is_some(),
                });
            }
            ("open" | "open!" | "new" | "new!", _) => {
                return Err("give a file name, for example open shows/my-show.json".into())
            }
            ("earlier" | "earlier!", words) => {
                let found = words.split_once(' ');
                let found = found.and_then(|(n, file)| Some((n.parse().ok()?, file.trim())));
                let Some((version, file)) = found.filter(|(_, file)| !file.is_empty()) else {
                    return Err("give a number from the list and a file name for the copy, for example earlier 1 shows/before.json".into());
                };
                let file = file.to_string();
                return Ok(Reply::Version { version, file });
            }
            ("q", "") if !self.is_saved() => {
                return Err("the show is not saved. Use save, or q! to quit without saving".into())
            }
            ("q" | "q!", "") => return Ok(Reply::Quit),
            (_, rest) => return self.change(word, rest, now_us).map(Reply::Text),
        };
        if let Some(what) = what {
            self.link.act(what, now_us)?;
        }
        let status = self.status(self.editor.list(), now_us)?;
        Ok(Reply::Text(match kept {
            Some(kept) => format!("{status}. {kept}"),
            None => status,
        }))
    }

    /// An order of a cue list as an event is to do it: with the list, as an
    /// event has no current one. `None` for a level, which is not recorded.
    fn event_line(&self, word: &str, rest: &str, list: u64, what: &Play) -> Option<String> {
        self.recording.as_ref()?;
        let number = self.editor.show().lists.get(&list)?.number;
        Some(match what {
            Play::Level(_) => return None,
            Play::Release => format!("r {number}"),
            Play::Back => format!("b {number}"),
            _ if word == "c" => format!("c {} {number}", rest.split_whitespace().next()?),
            _ => format!("g {number}"),
        })
    }

    /// A person has done this: keep it, if a timeline records. Gives what
    /// there is to say about it.
    fn keep_event(&mut self, line: &str) -> Option<String> {
        if self.dry || !self.editor.by_person() {
            return None;
        }
        let id = self.recording.as_ref()?.id.clone();
        if self.light() != Light::Has {
            let ended = self.end_recording()?;
            return self.say_of_recording(ended);
        }
        let player = self.players.get(&id)?;
        let at = player.at;
        let heard = player.heard;
        let found = self.editor.show().timelines.get(&id)?;
        if let TimeSource::Track(number) = found.holds.source {
            if !heard {
                let called = format!("timeline {} {}", found.about.number, found.about.name);
                let why = no_position(number, &called);
                return self.say_of_recording(format!("!!! NOT RECORDED: {why}"));
            }
        }
        let command = self.editor.event_command(line);
        let pass = self.recording.as_mut()?;
        let command = match command {
            Ok(command) => command,
            Err(e) => return Some(format!("!!! NOT RECORDED: {e}")),
        };
        pass.events.push(timeline::Event { at, command });
        let there = self.editor.show().timelines.get(&id);
        let count = there.map_or(0, |t| t.holds.events.len()) + pass.events.len();
        if count < timeline::MAX_EVENTS {
            return None;
        }
        let ended = self.end_recording().unwrap_or_default();
        let most = timeline::MAX_EVENTS;
        self.say_of_recording(format!(
            "!!! RECORDING ENDED, as a timeline has at most {most} events. {ended}"
        ))
    }

    /// What to add to the reply of what was heard, also from inside a macro.
    fn say_of_recording(&mut self, said: String) -> Option<String> {
        self.wrong = (self.wrong.0 + 1, said.clone());
        // A macro says what its steps did not.
        if self.editor.in_macro() {
            self.skipped.push(said);
            return None;
        }
        Some(said)
    }

    /// Say this about a recording in the terminal and on the page.
    fn tell_recording(&mut self, text: String) {
        self.wrong = (self.wrong.0 + 1, text.clone());
        self.recording_news.push(text);
    }

    /// What is to be said about a recording that no reply has said. Call this
    /// after a command.
    pub fn recording_news(&mut self) -> Vec<String> {
        std::mem::take(&mut self.recording_news)
    }

    /// No more commands will come: put what was recorded into its timeline,
    /// before the show is kept, and give what to say.
    pub fn end_of_input(&mut self) -> Option<String> {
        self.end_recording()
    }

    /// Where the track with this number is for a timeline, at `now_us`: the
    /// frame, and whether timecode is there. `None` before it has a position.
    fn track_frame(
        &mut self,
        number: u8,
        rate: crate::timecode::Rate,
        offset: i64,
        now_us: i64,
    ) -> Option<(u32, bool)> {
        // By the clock of what came in, if anything did.
        let since = self.timecode_since;
        let now_us = since.map_or(now_us, |since| since.elapsed().as_micros() as i64);
        let status = self.timecode_tracks(now_us);
        let track = status.iter().find(|s| s.number == number)?;
        let at = Timecode::from_micros(rate, track.position?.micros());
        Some((
            at.offset(offset).frame(),
            track.state != tracks::State::Lost,
        ))
    }

    /// End the recording, if there is one, and give what came of it.
    fn end_recording(&mut self) -> Option<String> {
        let pass = self.recording.take()?;
        if pass.events.is_empty() {
            return Some("recording ended, with nothing recorded".into());
        }
        Some(self.editor.add_recorded(pass).unwrap_or_else(|e| {
            let said = format!("!!! WHAT WAS RECORDED IS LOST: {e}");
            self.wrong = (self.wrong.0 + 1, said.clone());
            said
        }))
    }

    /// `line` with the number that its event has once what is recorded is in
    /// the timeline, if it is about an event of the timeline that records.
    fn renumbered(&self, line: &str) -> Result<Option<String>, String> {
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let (Some(pass), ["timeline", which, "event", event, ..]) = (&self.recording, &words[..])
        else {
            return Ok(None);
        };
        let timelines = &self.editor.show().timelines;
        let found = timelines.find(which).ok().filter(|id| *id == pass.id);
        let Some(found) = found.and_then(|id| timelines.get(&id)) else {
            return Ok(None);
        };
        let Ok(number) = event.parse::<usize>() else {
            return Ok(None);
        };
        // One that is not there must not come to be a recorded one.
        let old = number.checked_sub(1);
        let old = old.and_then(|i| found.holds.events.get(i));
        let at = old.ok_or_else(|| format!("there is no event {event}"))?.at;
        // Those of one time stay in their order, the recorded ones last.
        let before = pass.events.iter().filter(|e| e.at < at).count();
        let number = (number + before).to_string();
        words[3] = &number;
        Ok(Some(words.join(" ")))
    }

    /// `timeline NUMBER record`, for the timeline with this id.
    fn start_recording(&mut self, id: &str, called: &str) -> Result<(), String> {
        if let Some(who) = self.editor.calendar_kept_from() {
            return Err(format!("{who} cannot record a timeline"));
        }
        self.unlimited("the timelines")?;
        if self.light() != Light::Has {
            return Err("this computer does not have the light".into());
        }
        let show = &self.editor.show().timelines;
        if let Some(on) = self.recording.as_ref().and_then(|p| show.get(&p.id)) {
            let number = on.about.number;
            return Err(format!(
                "timeline {number} records. Say timeline {number} record off first"
            ));
        }
        let full = |t: &timeline::Timeline| t.events.len() >= timeline::MAX_EVENTS;
        if show.get(id).is_some_and(|t| full(&t.holds)) {
            let most = timeline::MAX_EVENTS;
            return Err(format!("{called} has {most} events, which is the most"));
        }
        Ok(())
    }

    /// The cue lists that are on, as a snapshot keeps them.
    fn on_now(&self, now_us: i64) -> Result<Vec<Playing>, String> {
        let lists = self.look(now_us)?.lists.into_iter();
        let on = lists.filter_map(|l| {
            Some(Playing {
                list: l.number,
                cue: l.current?,
                level: l.level,
            })
        });
        Ok(on.collect())
    }

    /// `snapshot SNAPSHOT`. All of it is checked before the first order, so that
    /// a refusal changes nothing.
    fn recall(&mut self, which: &str, now_us: i64) -> Result<String, String> {
        self.can_try("snapshot", which, now_us)?;
        let (called, snapshot) = self.editor.snapshot_for_use(which)?;
        let look = self.look(now_us)?;
        let mut orders = Vec::new();
        // First those that go, so that they take nothing back from the others.
        for list in &look.lists {
            let stays = snapshot.iter().any(|p| p.list == list.number);
            if list.current.is_some() && !stays {
                orders.push((list.number, Play::Release));
            }
        }
        for wanted in snapshot {
            let now = playing(&look, wanted.list)?;
            // Before it starts, so that it does not come up at another level.
            if now.level != wanted.level {
                orders.push((wanted.list, Play::Level(wanted.level)));
            }
            if now.current.as_ref() != Some(&wanted.cue) {
                orders.push((wanted.list, Play::Goto(wanted.cue)));
            }
        }
        for (list, what) in &orders {
            self.may_order(*list, what, now_us)?;
        }
        for (list, what) in orders {
            self.order_list(list, what, now_us)?;
        }
        // A cue with a tempo has set it, but a snapshot leaves the speeds.
        let after = self.look(now_us)?.speed_masters;
        for (number, (was, is)) in (1..).zip(look.speed_masters.iter().zip(after)) {
            if was.source == TempoSource::Hand && was.tempo != is.tempo {
                self.rhythm(number, Rhythm::Tempo(was.tempo), now_us)?;
            }
        }
        let status = self.status(self.editor.list(), now_us)?;
        Ok(format!("{called}. {status}"))
    }

    /// Where the song is that `next`, `back` or `go NUMBER` asks for.
    fn song_asked(&self, words: &str) -> Result<usize, String> {
        let count = self.editor.show().songs.len();
        let now = self.song.as_ref().map(|(at, _)| *at);
        match words.split_whitespace().collect::<Vec<_>>()[..] {
            ["next"] => Some(now.map_or(0, |at| at + 1))
                .filter(|at| *at < count)
                .ok_or_else(|| "there is no next song".into()),
            ["back"] => now
                .and_then(|at| at.checked_sub(1))
                .ok_or_else(|| "there is no song before".into()),
            ["go", number] => {
                let at = number.parse::<usize>().ok();
                let at = at.filter(|n| (1..=count).contains(n));
                Ok(at.ok_or_else(|| format!("there is no song {number}"))? - 1)
            }
            _ => Err(actions::wrong_use("song")),
        }
    }

    /// The command that this line runs, if it is one that plays a song which has
    /// one that can be done now.
    fn song_runs(&self, line: &str) -> Option<String> {
        let (word, words) = line.trim().split_once(' ')?;
        if word != "song" || !is_song_order(words.trim()) {
            return None;
        }
        let at = self.song_asked(words).ok()?;
        let command = self.editor.show().songs[at].command.as_ref()?;
        self.editor.command_of(command).ok()
    }

    /// Make another song the current one, and run its command as a key does.
    fn play_song(&mut self, words: &str, now_us: i64) -> Result<String, String> {
        let at = self.song_asked(words)?;
        let songs = self.editor.show().songs.clone();
        let called = format!("song {} {}", at + 1, songs[at].name);
        let command = songs[at].command.as_ref();
        let command = command.map(|line| self.editor.command_of(line));
        let command = command.transpose().map_err(|e| format!("{called}: {e}"))?;
        // A show file edited by hand can have what `song do` refuses.
        if let Some(command) = &command {
            if command.split_whitespace().next() == Some("song") {
                return Err(format!("{called}: what a song does cannot start with song"));
            }
            apps::needs_beside(command, &self.taken()).map_err(|_| {
                format!("{called}: a song cannot do anything with files, plugins, other programs or where the light is sent")
            })?;
            if actions::is_give(command) {
                return Err(format!("{called}: a song cannot give a programmer"));
            }
            if self.from_input && !input_may(command, &self.taken()) {
                return Err(format!("{called}: an input cannot do this"));
            }
        }
        // First, so that it follows what the command does to the setlist.
        let before = self.song.replace((at, songs));
        let Some(command) = command else {
            return Ok(called);
        };
        let denied = self.editor.begin_step();
        let was = self.editor.set_in_song(true);
        let done = self.command(&command, now_us);
        self.editor.set_in_song(was);
        match done {
            Ok(Reply::Text(reply)) => Ok(format!("{called}. {reply}")),
            // The song is the current one all the same.
            Err(e) if self.editor.skip_blocked(denied) => {
                let said = self.skip(format!("{called} ({command}): {e}"));
                Ok(format!("{called}. {said}"))
            }
            Ok(_) => {
                self.song = before;
                Err(format!("{called}: a song cannot do {command}"))
            }
            Err(e) => {
                self.song = before;
                Err(format!("{called}: {e}"))
            }
        }
    }

    /// Follow `song NUMBER off` by its number, as the setlist alone does not
    /// say which of two equal songs was taken out.
    fn song_taken_out(&mut self, line: &str) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let ["song", number, "off"] = words[..] else {
            return;
        };
        let (Some((at, _)), Ok(number)) = (&self.song, number.parse::<usize>()) else {
            return;
        };
        let (at, gone) = (*at, number.saturating_sub(1));
        let now = match gone <= at {
            true => at.checked_sub(1),
            false => Some(at),
        };
        let songs = &self.editor.show().songs;
        self.song = now.map(|now| (now, songs.clone()));
    }

    /// Keep the current song the same one after the setlist has changed. If it
    /// was taken out, the one before it is current, so that the next song is the
    /// one that came after it.
    fn follow_song(&mut self) {
        let Some((at, old)) = &self.song else {
            return;
        };
        let new = &self.editor.show().songs;
        if old != new {
            self.song = moved(old, *at, new).map(|at| (at, new.clone()));
        }
    }

    /// An order for one cue list: the one that is named last, or else the one
    /// that is worked with.
    fn play(&self, word: &str, rest: &str) -> Option<Result<(u64, Play), String>> {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let (what, list) = match (word, &args[..]) {
            ("" | "g" | "b" | "r", []) => ("", ""),
            ("r", ["all"]) => return None,
            ("g" | "b" | "r", [list]) => ("", *list),
            ("c" | "level", [what]) => (*what, ""),
            ("c" | "level", [what, list]) => (*what, *list),
            _ => return None,
        };
        let order = |list: u64| {
            Ok::<Play, String>(match word {
                "b" => Play::Back,
                "r" => Play::Release,
                "c" => {
                    let cues = &self.editor.show().lists[&list].cues;
                    let found = cues.find_number(what).map_err(text)?;
                    Play::Goto(found.ok_or_else(|| format!("no cue {what}"))?)
                }
                "level" => Play::Level(percent(what).ok_or("level goes from 0 to 100")?),
                _ => Play::Go,
            })
        };
        let list = self.editor.list_of(list);
        Some(list.and_then(|list| Ok((list, order(list)?))))
    }

    /// Let a plugin in, and get the address for it.
    pub fn admit(&self, name: &str, may: Rights) -> Result<Address, String> {
        let plugin = Plugin {
            name: name.to_string(),
            may,
        };
        let Answer::Address(address) = self.link.plugins(Plugins::Admit(plugin))? else {
            return Err(ODD.into());
        };
        // Before anybody has the address, so that it finds them when it comes.
        self.tell_setting(name)?;
        Ok(address)
    }

    /// Give the engine the settings of a plugin that is in.
    fn tell_setting(&self, name: &str) -> Result<(), String> {
        let settings = self.settings.get(name).cloned().unwrap_or_default();
        let what = Plugins::Settings(name.to_string(), settings);
        self.link.plugins(what).map(|_| ())
    }

    /// Those of all plugins that are in.
    fn tell_settings(&self) {
        for (plugin, _) in self.plugins().unwrap_or_default() {
            // One that has just gone needs none.
            let _ = self.tell_setting(&plugin.name);
        }
    }

    /// Change settings of a plugin. Those that are null go.
    pub fn set_settings(&mut self, name: &str, changes: Settings) -> Result<(), String> {
        let mut settings = self.settings.get(name).cloned().unwrap_or_default();
        let before = persistent_settings(&settings);
        for (key, value) in changes {
            match value {
                Value::Null => settings.remove(&key),
                value => settings.insert(key, value),
            };
        }
        if json!(settings).to_string().len() > MAX_SETTINGS {
            return Err(format!(
                "the settings of {name} are longer than {MAX_SETTINGS} bytes"
            ));
        }
        let changed = before != persistent_settings(&settings);
        match settings.is_empty() {
            true => self.settings.remove(name),
            false => self.settings.insert(name.to_string(), settings),
        };
        // Changing a session property (for example a sampled video frame)
        // is not a show edit and must never schedule an autosave/backup.
        if changed {
            self.settings_count += 1;
        }
        self.tell_setting(name)
    }

    pub fn settings(&self, name: &str) -> Option<&Settings> {
        self.settings.get(name)
    }

    /// What plugins have for their parts.
    pub fn shows(&self) -> Result<BTreeMap<String, Value>, String> {
        match self.link.plugins(Plugins::Shows)? {
            Answer::Shows(all) => Ok(all),
            _ => Err(ODD.into()),
        }
    }

    /// Do what a part of a plugin asks for, if the plugin may.
    pub fn act_for(&mut self, may: Rights, what: Do) -> Result<(), String> {
        let request = Request::Do(what);
        allow(may, &request)?;
        let Request::Do(what) = request else {
            return Err(ODD.into());
        };
        self.link.act(what, 0).map(|_| ())
    }

    /// Put a plugin out.
    pub fn dismiss(&self, name: &str) -> Result<(), String> {
        let out = self.link.plugins(Plugins::Dismiss(name.to_string()));
        out.map(|_| ())
    }

    /// Those that have been let in, and whether they are connected.
    pub fn plugins(&self) -> Result<Vec<(Plugin, bool)>, String> {
        match self.link.plugins(Plugins::List)? {
            Answer::Plugins(all) => Ok(all),
            _ => Err(ODD.into()),
        }
    }

    /// `dimmer by -10`: from what cues and hands say now, without offsets.
    fn change_by(
        &mut self,
        attribute: &str,
        amount: &[&str],
        now_us: i64,
    ) -> Result<String, String> {
        let Answer::Values { plain, .. } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let look = self.look(now_us)?;
        let passed = self.passed(&look);
        let units = self.editor.having(attribute, false);
        let level = |t: &Target| {
            let name = t.name(attribute);
            let default = || {
                let default = self.editor.profile(&t.unit)?.default(&name)?;
                u16::try_from(default).ok()
            };
            let own = self.editor.own(&t.unit, &name);
            let own = own.filter(|_| !passed.contains(&t.key(attribute)));
            let now = own.or_else(|| plain.get(&t.unit, &name));
            Some((t.clone(), now.or_else(default)?))
        };
        let now: BTreeMap<Target, u16> = units.iter().filter_map(level).collect();
        self.editor
            .change_by(attribute, amount, |t| now.get(t).copied())
    }

    /// What these have without effects and offsets, as `change_by` takes it.
    fn levels_now(
        &self,
        keys: impl Iterator<Item = Key>,
        now_us: i64,
    ) -> Result<BTreeMap<Key, u16>, String> {
        let Answer::Values { plain, .. } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let look = self.look(now_us)?;
        let passed = self.passed(&look);
        let level = |key: &Key| {
            let (unit, name) = key;
            let own = self.editor.own(unit, name);
            let own = own.filter(|_| !passed.contains(key));
            let default = || u16::try_from(self.editor.profile(unit)?.default(name)?).ok();
            own.or_else(|| plain.get(unit, name)).or_else(default)
        };
        Ok(keys.filter_map(|k| Some((k.clone(), level(&k)?))).collect())
    }

    /// `aim`, which starts from what each lamp is doing, as `change_by` does.
    fn aim(&mut self, rest: &str, now_us: i64) -> Result<String, String> {
        let units = self.editor.units().values();
        let keys = units.flat_map(|u| ["pan", "tilt"].map(|a| (u.clone(), a.to_string())));
        let now = self.levels_now(keys, now_us)?;
        self.editor.aim_at(rest, |key| now.get(key).copied())
    }

    /// `capture`: set by hand what the selected units have now.
    fn capture(&mut self, now_us: i64) -> Result<String, String> {
        let keys = self.editor.capture_keys()?;
        let now = self.levels_now(keys.into_iter(), now_us)?;
        self.editor.capture(now)
    }

    /// `select floor`, which goes by what is sent: effects and offsets move a
    /// beam too, and a paused programmer does not.
    fn select_floor(&mut self, rest: &str, now_us: i64) -> Result<String, String> {
        match rest.trim() {
            "last" => return self.editor.select_last(),
            "all of them" => return self.editor.select_walked(),
            _ => {}
        }
        // What highlight and remdim show is not what is on.
        let Answer::Values { output, .. } = self.link.ask(Ask::Under, now_us)? else {
            return Err(ODD.into());
        };
        let now = |unit: &str, name: &str| output.get(unit, name);
        if rest.trim() == "active" {
            return Ok(self.editor.select_active(now));
        }
        self.editor.select_floor(rest, now)
    }

    /// Only the person at the computer brings in files.
    fn may_import(&self) -> Result<(), String> {
        let from = &self.editor.made().from;
        let other = ["app ", "plugin ", "input "];
        if self.user.is_some()
            || self.from_input
            || self.editor.in_macro()
            || other.iter().any(|o| from.starts_with(o))
        {
            return Err("only the person at the computer can import".into());
        }
        Ok(())
    }

    /// `gel import` or `emitter import` with the path of a file on this
    /// computer, which no browser may name.
    fn typed_import(&mut self, line: &str) -> Result<String, String> {
        self.may_import()?;
        // A trial reads and writes nothing.
        if self.dry {
            return Ok(String::new());
        }
        if !matches!(&*self.editor.made().from, "" | "terminal") {
            return Err("a path is typed in the terminal. Here, use the button to choose a file, in the Gels or the Raw part".into());
        }
        let (target, path, replace) = colour_import::typed(line)?;
        let (name, bytes) = colour_import::read(&path)?;
        match self.import(&target, &name, &bytes, replace)? {
            Imported::Done(reply) => Ok(reply),
            Imported::Ask(question) => {
                let word = line.split_whitespace().next().unwrap_or_default();
                Err(format!(
                    "{question} Nothing was changed. To replace it, say {word} import! instead"
                ))
            }
        }
    }

    /// A file that was chosen in the page on this computer.
    pub fn import_upload(&mut self, upload: &colour_import::Upload) -> Result<Imported, String> {
        self.may_import()?;
        let colour_import::Upload {
            target,
            file,
            text,
            replace,
        } = upload;
        self.import(target, file, text.as_bytes(), *replace)
    }

    fn import(
        &mut self,
        target: &colour_import::Target,
        file: &str,
        bytes: &[u8],
        replace: bool,
    ) -> Result<Imported, String> {
        let library = self.editor.colour_library();
        let done =
            colour_import::import(library, self.editor.types(), target, file, bytes, replace)?;
        if matches!(done, Imported::Done(_)) {
            for wrong in self.editor.reread_colours() {
                println!("Colour library: {wrong}");
            }
        }
        Ok(done)
    }

    /// `emitter TYPE`.
    fn emitters(&self, words: &str) -> Result<String, String> {
        colour_import::tell(self.editor.colour_library(), self.editor.types(), words)
    }

    /// `gel save`: from what is set by hand, and else what is on now.
    fn gel_save(&mut self, rest: &str, now_us: i64) -> Result<String, String> {
        let from = &self.editor.made().from;
        let other = ["app ", "plugin ", "input "];
        if self.user.is_some()
            || self.from_input
            || self.editor.in_macro()
            || other.iter().any(|o| from.starts_with(o))
        {
            return Err("only the person at the computer can save a gel".into());
        }
        let keys = self.editor.capture_keys()?;
        let look = self.look(now_us)?;
        let passed = self.passed(&look);
        let by_hand = keys
            .iter()
            .any(|key| self.editor.own(&key.0, &key.1).is_some() && !passed.contains(key));
        let now = self.levels_now(keys.into_iter(), now_us)?;
        let words = rest.trim().strip_prefix("save").unwrap_or_default();
        let reply = self.editor.gel_save(words, &now, self.dry)?;
        let from = match by_hand {
            true => "from what is set by hand, and else what is on now",
            false => "from what is on now, as nothing of the selection is set by hand",
        };
        Ok(format!("{reply}. Taken {from}"))
    }

    fn delegate_command(&mut self, rest: &str, now_us: i64) -> Result<String, String> {
        // Never allow macros, external apps or mapped inputs to obtain a grant.
        if self.editor.in_macro()
            || self.editor.in_calendar()
            || self.editor.made().from.starts_with("app ")
            || (self.from_input && self.user.is_none())
        {
            return Err("designer assignments require an operator".into());
        }
        if !self.editor.delegations().active.is_empty() {
            if let Link::Here(stage) = &mut self.link {
                stage.advance(now_us)?;
            }
            let passed = self.look(now_us)?.passed;
            self.editor.delegate_passed(&passed);
        }
        let was = self.editor.trial();
        let result = self.delegate_order(rest, now_us);
        match result {
            Ok(reply) => {
                if let Err(e) = self.tell(now_us, false) {
                    self.editor.end_trial(was);
                    self.sent = Sent::default();
                    return Err(e);
                }
                Ok(reply)
            }
            Err(e) => {
                self.editor.end_trial(was);
                Err(e)
            }
        }
    }

    fn delegate_order(&mut self, rest: &str, now_us: i64) -> Result<String, String> {
        let words: Vec<_> = rest.split_whitespace().collect();
        // The local desk must always be able to revoke a grant, even if the
        // users file is damaged. Network accounts must still be the same account.
        if let ["cancel", id] = words.as_slice() {
            if self.user.is_none() {
                return self.editor.delegate_finish(id, false);
            }
        }
        let accounts = self.users.as_ref().ok_or("configure network users first")?;
        let roles = accounts.roles()?;
        let account = self
            .user
            .as_ref()
            .and_then(|u| roles.iter().find(|(name, _, _)| users::same_name(name, u)));
        if let ["cancel", id] = words.as_slice() {
            let request = self
                .editor
                .delegations()
                .active
                .get(*id)
                .ok_or("no pending assignment")?;
            if !account.is_some_and(|(name, _, identity)| {
                (users::same_name(name, &request.designer) && *identity == request.designer_account)
                    || (request
                        .owner
                        .as_ref()
                        .is_some_and(|o| users::same_name(o, &users::programmer_name(name)))
                        && Some(*identity) == request.owner_account)
            }) {
                return Err("not your designer assignment".into());
            }
            return self.editor.delegate_finish(id, false);
        }
        let limits = accounts.all_limits()?;
        let limited = |name: &str| {
            limits
                .iter()
                .find(|(u, _)| users::same_name(u, name))
                .map(|(_, l)| l.clone())
        };
        if let ["request", family, rest @ ..] = words.as_slice() {
            let family = crate::palettes::Family::parse(family)?;
            let target = match rest {
                [] => {
                    let mut designers = roles.iter().filter(|(_, role, _)| *role == Right::Look);
                    let one = designers
                        .next()
                        .ok_or("no read-only designer; specify to USER")?;
                    if designers.next().is_some() {
                        return Err("more than one designer; specify to USER".into());
                    }
                    one
                }
                ["to", name @ ..] if !name.is_empty() => {
                    let name = name.join(" ");
                    roles
                        .iter()
                        .find(|(u, _, _)| users::same_name(u, &name))
                        .ok_or("no such designer account")?
                }
                _ => return Err("use Delegate Request Color To USER".into()),
            };
            let owner = account.map(|(_, _, identity)| *identity);
            if self.user.is_some() && owner.is_none() {
                return Err("operator account missing".into());
            }
            let id = self
                .editor
                .delegate_start(family, target.0.clone(), owner, target.2)?;
            if !self.editor.delegate_scope_allowed(&id, limited(&target.0)) {
                return Err("the designer's limits exclude part of this assignment".into());
            }
            return Ok(format!("designer assignment {id} pending for {}", target.0));
        }
        let id = words.get(1).ok_or("choose a pending assignment")?;
        let request = self
            .editor
            .delegations()
            .active
            .get(*id)
            .ok_or("no pending assignment")?;
        let origin = request.owner.as_ref().and_then(|owner| {
            roles.iter().find(|(name, _, identity)| {
                users::same_name(&users::programmer_name(name), owner)
                    && Some(*identity) == request.owner_account
            })
        });
        if request.owner.is_some() && origin.is_none()
            || !roles.iter().any(|(name, _, identity)| {
                users::same_name(name, &request.designer) && *identity == request.designer_account
            })
        {
            return Err("assignment account removed; cancel the assignment".into());
        }
        if !self
            .editor
            .delegate_scope_allowed(id, limited(&request.designer))
            || origin.is_some_and(|(name, role, _)| {
                *role != Right::Change || !self.editor.delegate_scope_allowed(id, limited(name))
            })
        {
            return Err("operator limits have changed; cancel the assignment".into());
        }
        match words.as_slice() {
            ["set", id, attribute, value] => self.editor.delegate_set(id, attribute, value),
            ["gel", id, text @ ..] if !text.is_empty() => {
                self.editor.delegate_gel(id, &text.join(" "), None)
            }
            ["blend", id, percent, text @ ..] if !text.is_empty() => {
                let percent = percent.parse::<u8>().ok().filter(|p| *p <= 100);
                let percent = percent.ok_or("the fader goes from 0 to 100")?;
                let blend = Some(f64::from(percent) / 100.0);
                self.editor.delegate_gel(id, &text.join(" "), blend)
            }
            ["effect", id, word, ..] if EFFECTS.contains(word) => {
                // The words after the id, as they were written.
                let line = rest.split_once(*id).map_or("", |(_, line)| line.trim_start());
                let words = line.split_once(word).map_or("", |(_, words)| words.trim());
                self.can_try(word, words, now_us)?;
                let hand = self.editor.delegate_origin(id);
                let running = self.running_for(hand.ok_or("no pending assignment")?, now_us)?;
                self.editor.delegate_effect(id, word, words, &running)
            }
            ["time", id, words @ ..] => self.editor.delegate_time(id, words),
            ["done", id] => self.editor.delegate_finish(id, true),
            _ => Err("use Delegate Set ID ATTRIBUTE VALUE, Delegate Effect ID and an effect command, Delegate Time ID CUE UP DOWN DELAY, Delegate Gel ID BOOK NUMBER, Delegate Blend ID PERCENT BOOK NUMBER, Delegate Done ID, or Delegate Cancel ID".into()),
        }
    }

    fn change(&mut self, word: &str, rest: &str, now_us: i64) -> Result<String, String> {
        self.can_try(word, rest, now_us)?;
        // Only commands about effects ask what is running.
        let running = match EFFECTS.contains(&word) {
            true => self.running(now_us)?,
            false => BTreeMap::new(),
        };
        if word == "update" {
            let current = self.current_cue(now_us)?;
            self.editor.set_current(current);
        }
        // It would go over a cue that has taken the lamps since `gel`. A trial
        // that has not told the engine cannot know.
        if word == "gel" && !(self.dry && self.unsent) {
            let look = self.look(now_us)?;
            let passed = self.passed(&look);
            if self.editor.blend_keys(rest).any(|k| passed.contains(k)) {
                return Err("a cue has taken what gel set, so use gel again to go over it".into());
            }
        }
        let words: Vec<&str> = rest.split_whitespace().collect();
        let set = self.editor.programmer().len();
        let held = self.editor.hands().0.get(&self.editor.hand()).cloned();
        let mut reply = match words[..] {
            ["save", _, _, ..] if word == "gel" => self.gel_save(rest, now_us)?,
            ["by", ref amount @ ..] if self.editor.sets(word) => {
                self.change_by(word, amount, now_us)?
            }
            ["give", ref words @ ..] if word == "programmer" => {
                let names = self.users.as_ref().map(users::Users::names).transpose()?;
                self.editor.give_hand(words, &names.unwrap_or_default())?
            }
            _ if word == "aim" => self.aim(rest, now_us)?,
            _ if word == "capture" && words.is_empty() => self.capture(now_us)?,
            _ if word == "select" => self.select_floor(rest, now_us)?,
            [which, "quantize", ref step @ ..] if word == "timeline" => {
                let (count, unit, speed) = match step[..] {
                    [unit] => ("1", unit, "1"),
                    [count, unit] => (count, unit, "1"),
                    [count, "beats", "speedmaster", speed] => (count, "beats", speed),
                    _ => return Err(actions::wrong_use(word)),
                };
                let number = show::speed_number(speed)?;
                let tempo = self.tempos(now_us)[usize::from(number - 1)];
                let tempo = f64::from(tempo) / SPEED_UNIT;
                self.editor.quantize_timeline(which, count, unit, tempo)?
            }
            _ if word == "snapshot" => match actions::snapshot_change(rest) {
                Some((which, "save")) => {
                    let on = self.on_now(now_us)?;
                    self.editor.save_snapshot(which, on)?
                }
                Some((which, _)) => self.editor.remove_snapshot(which)?,
                None => return Err(actions::wrong_use(word)),
            },
            _ => match self.editor.command(word, rest, &running) {
                Some(result) => result?,
                None => return Err(actions::unknown(word)),
            },
        };
        let now = self.editor.hands().0.get(&self.editor.hand());
        if let (Some(old), Some(now)) = (held, now) {
            // `update` can link values to a preset, which changes none.
            if !matches!(word, "programmer" | "update")
                && !now.on
                && now.values.len() >= set
                // A user is also told when they set what it has.
                && (old.values != now.values
                    || self.user.is_some()
                        && (self.editor.sets(word)
                            || word == "preset"
                            || word == "gel" && words.first() != Some(&"check")))
            {
                let what = editor::call_hand(self.editor.hand(), now);
                reply += &format!(". {what} is paused, so no lamp shows it");
            }
        }
        let before = self.universes.clone();
        let updated = match word {
            "update" => self.editor.stored().cloned(),
            _ => None,
        };
        let played = self.left_out().to_vec();
        self.tell(now_us, false)?;
        reply += &self.newly_left_out(&played);
        if let Some((_, cue, written)) = updated.filter(|_| !self.dry) {
            reply += &self.gone_ahead(&cue, &written, now_us)?;
        }
        if matches!(word, "store" | "update") && !self.dry {
            reply += &self.not_on_top(now_us)?;
        }
        if word == "output" {
            if let Some((to, second)) = self.only_to() {
                let second = second.map(|to| format!(" ({to} on the second network)"));
                let second = second.unwrap_or_default();
                reply += &format!(". For now everything goes to {to}{second} only, because Lumora was started with --unicast");
            }
        }
        let added = match (word, &words[..]) {
            ("midi", [ref name @ .., "on"]) => Some(name.join(" ")),
            ("midi", ["clock", ref name @ ..]) if name != ["off"] => Some(name.join(" ")),
            _ => None,
        };
        // Not for `midi NAME off`, which looks like a clock of one named NAME off.
        if let Some(name) = added.filter(|_| words.last() != Some(&"off")) {
            let inputs = self.midi_inputs();
            if inputs
                .iter()
                .any(|&(n, _, missing, _)| n == name && missing)
            {
                reply += ". It is not plugged in now";
            }
        }
        if let ("sound", ["input", name @ ..]) = (word, &words[..]) {
            let name = name.join(" ");
            let device = sound::resolve(&name, &self.plugged()).0;
            let inputs = self.sound_inputs();
            if inputs
                .iter()
                .any(|&(n, _, missing, _)| n == device && missing)
            {
                reply += ". It is not plugged in now";
            }
        }
        if self.universes != before {
            reply += &format!(". Universes: {:?}", self.universes);
        }
        Ok(reply)
    }

    /// The ids of the effects that the engine does not have, as there is no
    /// room for them.
    fn left_out(&self) -> &[String] {
        self.sent.library.as_ref().map_or(&[], |(_, _, ids)| ids)
    }

    /// What to say about effects that were played before a change.
    fn newly_left_out(&self, before: &[String]) -> String {
        let new = self.left_out().iter().filter(|id| !before.contains(id));
        let effects = &self.editor.show().effects;
        let names: Vec<String> = new
            .filter_map(|id| effects.get(id))
            .map(|e| format!("effect {} {}", e.about.number, e.about.name))
            .collect();
        match names.is_empty() {
            true => String::new(),
            false => format!(
                ". {}, so {} is not played",
                editor::too_many_levels(),
                names.join(", ")
            ),
        }
    }

    /// The one receiver that gets everything, whatever the show says.
    fn only_to(&self) -> Option<(SocketAddrV4, Option<SocketAddrV4>)> {
        let Link::There(client) = &self.link else {
            return None;
        };
        let send = client.welcome.send.as_ref()?;
        Some((send.to?, send.second.and_then(|s| s.to)))
    }

    /// Changing physical output affects the entire rig.
    pub fn allow_output(&mut self, right: Right) -> Result<(), String> {
        if right != Right::Change {
            return Err("Changing output needs the right to change the show".into());
        }
        self.unlimited("output on all network cards")
    }

    /// Where the universes go, one line for those that go together.
    pub fn outputs(&self) -> String {
        self.editor.output_list()
    }

    /// Which of the `written` values the chosen list does not show, as it gets
    /// ready for a later cue, by moving in black.
    fn gone_ahead(
        &self,
        current: &str,
        written: &BTreeSet<Key>,
        now_us: i64,
    ) -> Result<String, String> {
        let chosen = self.editor.list();
        let cues = self.cues();
        let order = cues.order();
        let Some(at) = order.iter().position(|id| id == current) else {
            return Ok(String::new());
        };
        // By the later cue and the attribute.
        let mut found: BTreeMap<(usize, &str), Vec<&str>> = BTreeMap::new();
        let units: BTreeSet<&str> = written.iter().map(|(u, _)| u.as_str()).collect();
        for unit in units {
            let Answer::Why(all) = self.link.ask(Ask::Why(unit.to_string()), now_us)? else {
                return Err(ODD.into());
            };
            for (_, attribute) in written.iter().filter(|(u, _)| u == unit) {
                let why = all.iter().find(|w| w.attribute == *attribute);
                // Without a cue, it is not what the current cue has.
                let ahead = why.into_iter().flat_map(|w| &w.sources).find_map(|s| {
                    let own = matches!(
                        s.from,
                        Origin::List { number, cue: None, released: false, .. } if number == chosen
                    );
                    own.then_some(s.value)
                });
                let Some(value) = ahead else {
                    continue;
                };
                let from = order[at + 1..].iter().find_map(|id| {
                    let state = cues.mib(id).ok()?.then(|| cues.state_of(id, unit).ok())??;
                    let (there, from) = *state.get(attribute.as_str())?;
                    let from = order.iter().position(|o| o == from)?;
                    (there == value && from > at).then_some(from)
                });
                if let Some(from) = from {
                    found.entry((from, attribute)).or_default().push(unit);
                }
            }
        }
        let mut out = String::new();
        for ((from, attribute), units) in found {
            let number = |id: &str| cues.number(id).map_err(text);
            let which = match units[..] {
                [unit] => {
                    let mut all = self.editor.units().iter();
                    let found = all.find(|(_, id)| *id == unit);
                    found.map_or("1 unit".into(), |(n, _)| format!("unit {n}"))
                }
                _ => format!("{} units", units.len()),
            };
            out += &format!(
                ". {attribute} of {which} is now getting ready from cue {}, so the light does not show what cue {} has",
                number(&order[from])?,
                number(current)?
            );
        }
        Ok(out)
    }

    /// Why the light may change at `clear` after a store or update, though it is stored.
    fn not_on_top(&self, now_us: i64) -> Result<String, String> {
        let lists = &self.editor.show().lists;
        let chosen = self.editor.list();
        if lists.len() < 2 {
            return Ok(String::new());
        }
        let look = self.look(now_us)?;
        let name = editor::list_name(&lists[&chosen]);
        if playing(&look, chosen)?.current.is_none() {
            return Ok(format!(". Press go in {name} to see it on stage"));
        }
        let over = |l: &&ListLook| {
            let show = self.editor.show();
            let of = |list, attribute: &str| show.priority_for(list, attribute);
            let mut set = self.editor.programmer().map(|((_, a), _)| a);
            let over = lists
                .get(&l.number)
                .is_some_and(|l| set.any(|a| of(l, a) > of(&lists[&chosen], a)));
            l.current.is_some() && over
        };
        Ok(match look.lists.iter().find(over) {
            Some(l) => {
                let over = editor::list_name(&lists[&l.number]);
                format!(". {over} has a higher priority and goes before {name}")
            }
            None => String::new(),
        })
    }

    /// The value of each step on one unit, and the part of a step that is spent
    /// gliding, both in percent. Steps of pan and tilt are movements, from -100
    /// to 100. A unit that has no steps there has no values.
    fn steps_of(
        &self,
        running: &BTreeMap<Key, u16>,
        target: &Target,
        attribute: &str,
    ) -> (Vec<f64>, f64) {
        let name = target.name(attribute);
        let get = |p: Param| {
            let key = (target.unit.clone(), p.of(&name));
            let own = self.editor.own(&key.0, &key.1);
            own.or_else(|| running.get(&key).copied()).unwrap_or(0)
        };
        let part = |v: f64| v * 100.0 / f64::from(u16::MAX);
        if get(Param::Amount) == 0 || Form::from_code(get(Param::Form)) != Form::Steps {
            return (Vec::new(), 0.0);
        }
        let value = |n: u8| {
            let v = get(match n {
                0 => Param::To,
                n => Param::Next(n + 1),
            });
            match effects::is_position(attribute) {
                true => part(f64::from(effects::offset_of(v))),
                false => part(f64::from(v)),
            }
        };
        let count = usize::from(get(Param::Steps)).clamp(2, effects::MAX_STEPS);
        let values = (0..count).map(|n| value(n as u8)).collect();
        (values, part(f64::from(get(Param::Width))))
    }

    /// The effects that cues are running.
    fn running(&self, now_us: i64) -> Result<BTreeMap<Key, u16>, String> {
        self.running_for(self.editor.hand(), now_us)
    }

    /// [`Runner::running`] as it is for this programmer.
    fn running_for(&self, own: u64, now_us: i64) -> Result<BTreeMap<Key, u16>, String> {
        let Answer::Targets(units) = self.link.ask(Ask::Targets, now_us)? else {
            return Err(ODD.into());
        };
        let of = |(unit, values): (String, BTreeMap<String, u16>)| {
            let values = values.into_iter();
            values.map(move |(attribute, v)| ((unit.clone(), attribute), v))
        };
        let mut all: BTreeMap<Key, u16> = units.into_iter().flat_map(of).collect();
        // For the programmer that is worked in, the others are like cues.
        let others = self.editor.hands().active().into_iter();
        for (_, hand) in others.filter(|(n, _)| *n != own) {
            let parts = hand.values.iter();
            let parts = parts.filter(|((_, a), _)| effects::split(a).is_some());
            all.extend(parts.map(|(k, e)| (k.clone(), e.value)));
        }
        Ok(all)
    }

    /// `highlight [on|off]` and `remdim [on|off]` of who works now.
    fn set_light(&mut self, word: &str, rest: &str, now_us: i64) -> Result<String, String> {
        // It goes by a person's selection. An input or key is the person at
        // this computer.
        let made = self.editor.made();
        let program = ["app ", "plugin "]
            .iter()
            .any(|p| !made.user && made.from.starts_with(p));
        if self.editor.in_calendar() {
            return Err(format!("{} cannot {word}", self.editor.scheduled()));
        }
        if program {
            return Err(format!("a program cannot {word}"));
        }
        let mut light = self.lights.get(&self.user).cloned().unwrap_or_default();
        let now = match word {
            "highlight" => &mut light.high,
            _ => &mut light.rem,
        };
        let on = match rest {
            "" => !*now,
            "on" => true,
            "off" => false,
            _ => return Err(actions::wrong_use(word)),
        };
        *now = on;
        let said = format!("{word} is {}", if on { "on" } else { "off" });
        // A trial changes nothing.
        if self.dry {
            return Ok(said);
        }
        match light.high || light.rem {
            true => drop(self.lights.insert(self.user.clone(), light)),
            false => drop(self.lights.remove(&self.user)),
        }
        self.lay(now_us)?;
        Ok(said)
    }

    /// Take away the `highlight` and `remdim` of users who have gone away. The
    /// person at this computer keeps theirs until they turn it off.
    pub fn watch_highlight(&mut self, now_us: i64) -> Result<(), String> {
        self.lay(now_us)
    }

    /// Give the engine what `highlight` and `remdim` lay over the output, if it
    /// has changed.
    fn lay(&mut self, now_us: i64) -> Result<(), String> {
        let locks = &self.editor.locks;
        let here = |who: &Option<String>| {
            let user = who.as_ref();
            user.is_none_or(|name| !locks.away(&Person::User(name.clone())))
        };
        self.lights.retain(|who, _| here(who));
        if let Some(light) = self.lights.get_mut(&self.user) {
            let chosen = self.real.as_deref();
            light.chosen = chosen.unwrap_or(self.editor.selection()).to_vec();
        }
        let all = self.lights.iter().map(|(who, light)| {
            let users = self.users.as_ref();
            let limits = who.as_ref().and_then(|name| users?.limits(name));
            (limits, light)
        });
        let over = self.editor.laid(&all.collect::<Vec<_>>());
        if over != self.laid {
            self.link.act(Do::Over(over.clone()), now_us)?;
            self.laid = over;
        }
        Ok(())
    }

    /// Tell the engine what has changed in the show and the programmer.
    /// `fresh` if the engine has had another one.
    fn tell(&mut self, now_us: i64, fresh: bool) -> Result<(), String> {
        if !self.dry {
            // What is selected is not part of the revision.
            self.lay(now_us)?;
        }
        if self.dry {
            let lists = &self.editor.show().lists;
            self.unsent |= self.editor.stored().is_some() || *lists != self.sent.lists;
            return Ok(());
        }
        let revision = Some(self.editor.revision());
        let mut stored = self.editor.take_stored();
        let mut touched = self.editor.take_touched();
        if self.sent.revision == revision && stored.is_none() && touched.is_empty() {
            return Ok(());
        }
        let hands_us = self.editor.take_hands_us();
        let (put, kept) = self.editor.take_returned();
        touched.extend(put.iter().cloned());
        let whole = self.sent.revision.is_none();
        let now = &self.editor.show().lists;
        let features = &self.editor.show().features;
        let curves = &self.editor.show().curves;
        let mut lists = Vec::new();
        let nothing = List::new(MAIN);
        for (&number, list) in now {
            let sent = self.sent.lists.get(&number);
            let stored = stored.take_if(|(n, ..)| *n == number);
            // Its priorities and faders go by them.
            let plain = list.priorities.is_empty() && list.faders.is_empty();
            let same = plain || *features == self.sent.features && *curves == self.sent.curves;
            if sent != Some(list) || stored.is_some() || !same {
                let (cues, cues_gone) = list.cues.since(&sent.unwrap_or(&nothing).cues);
                lists.push(ListEdit {
                    number,
                    shown: Some(list.number).filter(|n| *n != number),
                    name: list.name.clone(),
                    priority: list.priority,
                    priorities: self.editor.show().priorities(list),
                    mix: list.mix.clone(),
                    fade_us: list.fade_us,
                    faders: self.editor.show().faders(list),
                    release_us: list.release_us,
                    stored: stored.map(|(_, cue, what)| (cue, what)),
                    cues,
                    cues_gone,
                });
            }
        }
        let gone = self.sent.lists.keys().filter(|n| !now.contains_key(n));
        let lists_gone = gone.copied().collect();
        let units = self.editor.patch();
        let patch = (self.sent.patch.as_ref() != Some(units)).then(|| {
            let types = units.values().filter_map(|u| {
                let profile = self.editor.types().get(&u.kind)?;
                Some((u.kind.clone(), profile.clone()))
            });
            Patched {
                units: units.clone(),
                types: types.collect(),
            }
        });
        let mut old = self.sent.values.clone();
        let mut values = Vec::new();
        let over = self.editor.over_cues();
        for (key, &v) in &over {
            // One that is set again goes over the cue that has taken it.
            if old.remove(key) != Some(v) || touched.contains(key) {
                values.push((key.0.clone(), key.1.clone(), v));
            }
        }
        let outputs = &self.editor.show().outputs;
        let masters = self.editor.show().engine_masters();
        let new_masters = self.sent.masters.as_ref() != Some(&masters);
        let show = self.editor.show();
        let shared = |(id, _): (&String, _)| show.preset_shared(id).cloned();
        // Without effects the library is empty, and nothing needs to be kept.
        let of = (!show.effects.is_empty()).then(|| LibraryOf {
            effects: show.effects.clone(),
            presets: show.presets.clone(),
            shared: show.presets.iter().map(shared).collect(),
            families: show.families.clone(),
            patch: self.editor.patch().clone(),
        });
        // Only made again if something that it comes from has changed.
        let sent = self.sent.library.as_ref();
        let (library, left_out) = match sent {
            Some((from, library, left_out)) if *from == of => (library.clone(), left_out.clone()),
            _ => self.editor.library(),
        };
        let new_library = sent.is_none_or(|(_, sent, _)| *sent != library);
        let edit = Edit {
            whole,
            show: self.id.clone().filter(|_| whole),
            fresh,
            fade: whole.then_some(self.fade),
            lists,
            lists_gone,
            values,
            values_gone: old.into_keys().collect(),
            values_taken: kept.into_iter().collect(),
            values_new: put.into_iter().collect(),
            previews: self
                .editor
                .previews()
                .into_iter()
                .map(|((unit, attribute), under, taken)| (unit, attribute, under, taken))
                .collect(),
            values_us: hands_us.filter(|us| *us > 0),
            patch,
            masters: new_masters.then(|| masters.clone()),
            library: new_library.then(|| library.clone()),
            routes: (self.sent.outputs.as_ref() != Some(outputs)).then(|| outputs.clone()),
        };
        let Answer::Universes(universes) = self.link.act(Do::Edit(Box::new(edit)), now_us)? else {
            return Err(ODD.into());
        };
        self.universes = universes;
        let want: Vec<TempoSource> = (1..=SPEED_MASTERS as u16)
            .map(|n| self.editor.show().speed(n).source)
            .collect();
        for (number, &source) in (1..).zip(&want) {
            let at = usize::from(number - 1u16);
            if self.sent.sources.as_ref().and_then(|s| s.get(at)) != Some(&source) {
                self.link
                    .act(to_master(number, Rhythm::Source(source)), now_us)?;
            }
        }
        self.sent.sources = Some(want);
        // One that has gone counts as 100 %, also when it comes back.
        let variables = self.editor.show().variables.iter();
        let variables: BTreeSet<u16> = variables.map(|(n, _)| n).collect();
        let gone: Vec<u16> = self.variables.difference(&variables).copied().collect();
        for number in gone {
            self.set_level(number, u16::MAX, now_us)?;
        }
        self.variables = variables;
        self.sent.lists = self.editor.show().lists.clone();
        self.sent.features = self.editor.show().features.clone();
        self.sent.curves = self.editor.show().curves.clone();
        self.sent.masters = Some(masters);
        self.sent.library = Some((of, library, left_out));
        self.sent.patch = Some(self.editor.patch().clone());
        self.sent.outputs = Some(self.editor.show().outputs.clone());
        self.sent.values = over;
        self.sent.revision = revision;
        // As a calculation, or what there is to read, can have changed.
        self.calculate(now_us)
    }

    /// Save or change an effect, see [`Show::set_effect`], and give its id.
    pub fn set_effect(
        &mut self,
        which: &str,
        effect: &Value,
        now_us: i64,
    ) -> Result<String, String> {
        self.editor.set_what(&format!("effect {which}"));
        if let Link::Here(stage) = &mut self.link {
            stage.advance(now_us)?;
        }
        let id = self.editor.set_effect(which, effect)?;
        self.tell(now_us, false)?;
        Ok(id)
    }

    /// Like [`Runner::command`], for one of many edits made by the same mouse or
    /// touch movement. Together they are one undo step.
    pub fn command_in(
        &mut self,
        gesture: Option<u64>,
        line: &str,
        now_us: i64,
    ) -> Result<Reply, String> {
        self.editor.set_gesture(gesture);
        let result = self.command(line, now_us);
        self.editor.set_gesture(None);
        result
    }

    /// What cues have taken from the programmer that is worked in.
    fn passed<'a>(&self, look: &'a Look) -> HashSet<&'a Key> {
        let hand = self.editor.hands().0.get(&self.editor.hand());
        match hand.is_some_and(|h| h.on) {
            true => look.passed.iter().collect(),
            // Cues have nothing to do with one that is paused.
            false => HashSet::new(),
        }
    }

    /// Bring [`Runner::linked`] up to date.
    fn link_presets(&self) {
        let revision = self.editor.revision();
        let mut linked = self.linked.borrow_mut();
        if linked.as_ref().is_some_and(|(at, _)| *at == revision) {
            return;
        }
        let mut all = BTreeMap::new();
        for (&at, list) in &self.editor.show().lists {
            for id in list.cues.order() {
                let presets = list.cues.presets_in(&id).unwrap_or_default();
                let presets: Vec<String> = presets.into_iter().map(str::to_string).collect();
                if !presets.is_empty() {
                    all.insert((at, id), presets);
                }
            }
        }
        *linked = Some((revision, all));
    }

    /// Why a unit, or a cell such as 25.3, looks as it does.
    pub fn why(&self, which: &str, now_us: i64) -> Result<Value, String> {
        let gone = || format!("no unit {which}");
        let (number, cell) = match which.split_once('.') {
            Some((unit, cell)) => (unit, Some(cell.parse::<u64>().map_err(|_| gone())?)),
            None => (which, None),
        };
        let number: u64 = number.parse().map_err(|_| gone())?;
        let unit = self.editor.units().get(&number).ok_or_else(gone)?;
        if cell.is_some_and(|c| !self.editor.cells(unit).contains(&c)) {
            return Err(gone());
        }
        let Answer::Why(all) = self.link.ask(Ask::Why(unit.clone()), now_us)? else {
            return Err(ODD.into());
        };
        let look = self.look(now_us)?;
        Ok(json!({
            "unit": which,
            "sending": look.sending,
            "attributes": why::view(
                &self.editor,
                &look,
                (unit, cell),
                &all,
                (&self.running(now_us)?, self.left_out()),
            ),
        }))
    }

    /// See [`track::view`].
    pub fn track(&self, list: u64, attribute: &str) -> Result<Value, String> {
        track::view(&self.editor, list, attribute)
    }

    pub fn track_matrix(
        &self,
        list: u64,
        scope: &str,
        selector: &str,
        kind: &str,
        page: usize,
    ) -> Result<Value, String> {
        track::matrix(&self.editor, list, scope, selector, kind, page)
    }

    /// A bounded, read-only snapshot of actual fixture output and the current
    /// user's own programmer. Cell identities and fixture numbers stay strings.
    pub fn fixture_sheet(
        &self,
        selected: bool,
        sources: bool,
        now_us: i64,
    ) -> Result<Value, String> {
        self.fixture_sheet_page(selected, sources, 0, now_us)
    }

    pub fn fixture_sheet_page(
        &self,
        selected: bool,
        sources: bool,
        page: usize,
        now_us: i64,
    ) -> Result<Value, String> {
        let Answer::Values { output, .. } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let details = if sources {
            Some((self.look(now_us)?, self.running(now_us)?))
        } else {
            None
        };
        let selection: BTreeSet<&str> =
            self.editor.selection().iter().map(String::as_str).collect();
        let hand = self.editor.hands().0.get(&self.editor.hand());
        let mut rows = Vec::new();
        let mut columns = BTreeMap::new();
        let mut total = 0;
        let limit = if sources { 64 } else { track::MOST };
        let start = page.checked_mul(limit).ok_or("page too large")?;
        let end = start.saturating_add(limit);
        for (number, unit) in self.editor.patch() {
            let id = &unit.fixture;
            let Some(profile) = self.editor.profile(id) else {
                continue;
            };
            let mut cells = BTreeMap::<Option<u64>, Vec<_>>::new();
            for actual in profile.names() {
                let (name, cell) = cells::plain(actual);
                let row_id = cells::id(id, cell);
                if selected
                    && !selection.contains(id.as_str())
                    && !selection.contains(row_id.as_str())
                {
                    continue;
                }
                cells.entry(cell).or_default().push((name, actual));
            }
            let first = total;
            total += cells.len();
            if cells.is_empty() || total <= start || first >= end {
                continue;
            }
            let why_rows = if let Some((look, running)) = &details {
                if rows.len() < limit {
                    let Answer::Why(all) = self.link.ask(Ask::Why(id.clone()), now_us)? else {
                        return Err(ODD.into());
                    };
                    why::view(
                        &self.editor,
                        look,
                        (id, None),
                        &all,
                        (running, self.left_out()),
                    )
                    .into_iter()
                    .filter_map(|row| Some((row["attribute"].as_str()?.to_owned(), row)))
                    .collect::<BTreeMap<_, _>>()
                } else {
                    BTreeMap::new()
                }
            } else {
                BTreeMap::new()
            };
            for (i, (cell, attrs)) in cells.into_iter().enumerate() {
                if first + i < start || first + i >= end {
                    continue;
                }
                let row_id = cells::id(id, cell);
                let mut values = BTreeMap::new();
                for (name, actual) in attrs {
                    columns.insert(name.clone(), group_of(&name));
                    let entry = hand.and_then(|h| h.values.get(&(id.clone(), actual.to_owned())));
                    let mut data = json!({
                        "value": output.get(id, actual).map(u64::from).or_else(|| profile.default(actual)),
                        "physical": profile.physical(actual).map(why::physical),
                        "programmer": entry.map(|e| e.value),
                    });
                    if let Some(w) = why_rows.get(actual) {
                        data["sources"] = w["sources"].clone();
                        data["then"] = w["then"].clone();
                    }
                    if sources {
                        if let Some(link) = entry.and_then(|e| e.preset.as_deref()) {
                            data["programmer_source"] = track::source(
                                self.editor.show(),
                                &(id.clone(), actual.to_owned()),
                                link,
                            );
                        }
                    }
                    values.insert(name, data);
                }
                let called = cell.map_or_else(|| number.to_string(), |c| format!("{number}.{c}"));
                rows.push(json!({"id": &row_id, "number": called, "type": unit.kind,
                    "selected": selection.contains(row_id.as_str()) || selection.contains(id.as_str()),
                    "values": values}));
            }
        }
        let attributes: Vec<_> = columns
            .into_iter()
            .map(|(name, family)| json!({"name": name, "family": family}))
            .collect();
        Ok(
            json!({"rows": rows, "attributes": attributes, "more": total.saturating_sub(end), "total":total,"page":page,"page_size":limit,"programmer": self.editor.hand()}),
        )
    }

    /// [`Runner::group_sheet_job`], done at once.
    pub fn group_sheet(&self, list: u64) -> Result<Value, String> {
        self.group_sheet_page(list, 0)
    }

    pub fn group_sheet_page(&self, list: u64, page: usize) -> Result<Value, String> {
        self.group_sheet_job(list, page)?()
    }

    /// The Group Sheet takes long with many cues. So this only copies what it
    /// needs, of the show and of the programmer of the one who reads, and the
    /// sheet is made by what is returned, which can be in another thread. The
    /// copy of the show is used again while nothing has changed.
    pub fn group_sheet_job(&self, list: u64, page: usize) -> Result<SheetJob, String> {
        let at = (self.opened, self.editor.revision(), list);
        let mut kept = self.sheet_copy.borrow_mut();
        let copy = match kept.as_ref().filter(|(of, _)| *of == at) {
            Some((_, copy)) => copy.clone(),
            None => {
                // Before the new one, so that there are not two for long.
                *kept = None;
                let show = self.editor.show();
                let mut part = Show::default();
                let playing = show.lists.get(&list).ok_or("the list is gone")?;
                part.lists.insert(list, playing.clone());
                part.group_recipes = show.group_recipes.clone();
                part.groups = show.groups.clone();
                part.presets = show.presets.clone();
                part.palettes = show.palettes.clone();
                part.palette_links = show.palette_links.clone();
                let copy = Arc::new(SheetCopy {
                    show: part,
                    rig: self.editor.rig_copy(),
                });
                *kept = Some((at, copy.clone()));
                copy
            }
        };
        let number = self.editor.hand();
        let hand = self.editor.hands().0.get(&number).cloned();
        Ok(Box::new(move || {
            group_rows(&copy, list, page, number, hand.as_ref())
        }))
    }

    /// What the programmers that are on set, each with its preset.
    fn held_by_hand(&self) -> BTreeMap<Key, ByHand> {
        let hands = self.editor.hands();
        let delegated = &self.editor.delegations().active;
        let mixed = self.editor.mixed().into_iter();
        mixed
            .filter_map(|(key, (value, number))| {
                let hand = hands.0.get(&number)?;
                let mut drafts = delegated.values().filter(|r| r.hand == number);
                let draft = drafts.find_map(|r| r.draft.get(&key));
                let entry = draft.or_else(|| hand.values.get(&key))?;
                let by_hand = ByHand {
                    value,
                    preset: entry.preset.clone(),
                };
                Some((key, by_hand))
            })
            .collect()
    }

    /// Capture one coherent desk selection and release the main loop before
    /// resolving tracking, references, cell rows or colour previews.
    pub fn feature_sheet_job(
        &self,
        target: Option<(u64, String)>,
        now_us: i64,
    ) -> Result<SheetJob, String> {
        let list = target
            .as_ref()
            .map_or(self.editor.list(), |(list, _)| *list);
        let bound = self.editor.bound(self.editor.show());
        if bound.as_ref().is_some_and(|b| !b.includes_list(list)) {
            return Err("cue list outside user limits".into());
        }
        let show = self.editor.show();
        // Of the cue that is asked for, or of each list that plays.
        let mut cued = Vec::new();
        let mut live = None;
        if target.is_none() {
            let look = self.look(now_us)?;
            let Answer::Values { output, .. } = self.link.ask(Ask::Values, now_us)? else {
                return Err(ODD.into());
            };
            let Answer::Holders(all) = self.link.ask(Ask::Holders, now_us)? else {
                return Err(ODD.into());
            };
            let holders: Holders = all
                .into_iter()
                .map(|h| ((h.unit.clone(), h.attribute.clone()), h))
                .collect();
            live = Some((output, holders, self.held_by_hand()));
            let playing = look.lists.into_iter();
            cued.extend(playing.filter_map(|l| Some((l.number, l.current?))));
        }
        // Only the lists that are needed: a show can have many.
        let wanted = cued.iter().map(|(number, _)| *number).chain([list]);
        let lists: BTreeMap<u64, (CueList, Mix)> = wanted
            .filter_map(|n| {
                show.lists
                    .get(&n)
                    .map(|l| (n, (l.cues.clone(), l.mix.clone())))
            })
            .collect();
        let asked = lists.get(&list).ok_or("the list is gone")?;
        let current = match target {
            Some((_, number)) => {
                let id = asked.0.find_number(&number).map_err(text)?;
                let id = id.ok_or("no such cue")?;
                cued.push((list, id.clone()));
                Some(id)
            }
            None => {
                let playing = cued.iter().find(|(number, _)| *number == list);
                playing.map(|(_, id)| id.clone())
            }
        };
        let preset = show.presets.iter().map(|(id, p)| {
            let number = p.about.exact().to_string();
            let about = json!({"id":id,"kind":"preset","number":number,"name":p.about.name});
            (id.to_string(), about)
        });
        let palette = show.palettes.iter().map(|(_, id, p)| {
            let number = p.about.exact().to_string();
            let about = json!({"id":id,"kind":"palette","number":number,"name":p.about.name});
            (id.to_string(), about)
        });
        let names: BTreeMap<String, Value> = preset.chain(palette).collect();
        let rules = show.group_recipes.rules.iter();
        let rules: BTreeMap<String, String> = rules
            .filter_map(|(id, rule)| match &rule.value {
                crate::recipes::Value::Linked(to) => Some((id.clone(), to.clone())),
                _ => None,
            })
            .collect();
        let groups = show.groups.clone();
        let rig = self.editor.rig_copy();
        let fixtures: Vec<_> = self
            .editor
            .patch()
            .iter()
            .map(|(n, u)| (*n, u.fixture.clone(), u.kind.clone()))
            .collect();
        let selection: BTreeSet<_> = self.editor.selection().iter().cloned().collect();
        Ok(Box::new(move || {
            let cues = &lists[&list].0;
            let stages = cued
                .iter()
                .filter_map(|(number, id)| CueChange::of(*number, lists.get(number)?, id))
                .collect::<Result<Vec<_>, _>>()?;
            let mut rows = Vec::new();
            for (number, id, kind) in fixtures {
                let Some(profile) = rig.profile(&id) else {
                    continue;
                };
                let mut by_cell =
                    BTreeMap::<Option<u64>, BTreeMap<&str, serde_json::Map<String, Value>>>::new();
                for actual in profile.names() {
                    let (name, cell) = cells::plain(actual);
                    let Some(family) = crate::families::feature(&name) else {
                        continue;
                    };
                    let key = (id.clone(), actual.to_owned());
                    if bound.as_ref().is_some_and(|b| !b.allows(&key)) {
                        continue;
                    }
                    let default = profile.default(actual).unwrap_or_default() as u16;
                    let place = Spot {
                        names: &names,
                        rules: &rules,
                        key,
                        default,
                    };
                    let selected = stages.iter().find(|s| s.number == list);
                    let (value, told) = match &live {
                        None => {
                            let told = selected.map(|s| place.told(s));
                            let told = told.ok_or("no such cue")?;
                            (told.then, told)
                        }
                        Some((output, holders, by_hand)) => {
                            let value = output.get(&id, actual).unwrap_or(default);
                            let told = place.won(&stages, selected, (holders, by_hand), value);
                            (value, told)
                        }
                    };
                    by_cell
                        .entry(cell)
                        .or_default()
                        .entry(family)
                        .or_default()
                        .insert(
                            name,
                            json!({
                                "value":value,"before":told.before,"changed":told.changed,
                                "status":told.status,"source":told.source,
                                "physical":profile.physical(actual).map(why::physical)
                            }),
                        );
                }
                // One with nothing in the groups is a fixture all the same. Not
                // for a limited user, as nothing of it is theirs.
                let in_a_group = |a: &str| crate::families::feature(&cells::plain(a).0).is_some();
                if bound.is_none() && !profile.names().any(in_a_group) {
                    by_cell.entry(None).or_default();
                }
                for (cell, features) in by_cell {
                    let row_id = cells::id(&id, cell);
                    // The narrowest group that holds it, so that "All" does
                    // not hide the others. A cell is in the groups of its unit.
                    let group = groups
                        .iter()
                        .map(|(_, g)| g)
                        .filter(|g| g.holds.contains(&row_id) || g.holds.contains(&id))
                        .min_by_key(|g| (g.holds.len(), g.about.exact()))
                        .map(|g| &g.about.name);
                    let called =
                        cell.map_or_else(|| number.to_string(), |c| format!("{number}.{c}"));
                    let mut groups = serde_json::Map::new();
                    for (family, values) in features {
                        let mut links = values.values().map(|v| &v["source"]);
                        let source = links
                            .next()
                            .filter(|first| links.all(|link| link == *first));
                        let changed = values.values().any(|v| v["changed"] == true);
                        let colour =
                            (family == "colour").then(|| crate::families::screen_colour(&values));
                        groups.insert(family.to_owned(),json!({"values":values,"source":source,"changed":changed,"colour":colour}));
                    }
                    rows.push(json!({"id":row_id,"number":called,"type":kind,"group":group,
                        "selected":selection.contains(&row_id)||selection.contains(&id),"features":groups}));
                }
            }
            // Name a compact row only when it represents a complete group.
            // Never disclose omitted fixtures through the membership list.
            let visible: BTreeSet<_> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
            let groups: Vec<_> = groups
                .iter()
                .filter(|(_, group)| group.holds.iter().all(|id| visible.contains(id.as_str())))
                .map(|(id, group)| json!({"id":id,"name":group.about.name,"members":group.holds}))
                .collect();
            Ok(
                json!({"list":list,"cue":current.as_deref().and_then(|id|cues.number(id).ok()),"rows":rows,"groups":groups}),
            )
        }))
    }

    fn why_text(&self, words: &str, now_us: i64) -> Result<String, String> {
        let words: Vec<&str> = words.split_whitespace().collect();
        let (which, only) = match words[..] {
            [which] => (which, None),
            [which, attribute] => (which, Some(attribute)),
            _ => return Err(actions::wrong_use("why")),
        };
        let view = self.why(which, now_us)?;
        let rows = view["attributes"].as_array().map_or(&[][..], Vec::as_slice);
        let number = which.split('.').next().and_then(|n| n.parse().ok());
        let unit = number.and_then(|n: u64| self.editor.units().get(&n));
        let unit = unit.map_or("", String::as_str);
        let lines = why::text(&self.editor, unit, rows, only);
        match (lines.is_empty(), only) {
            (false, _) => Ok(lines.join("\n")),
            (true, Some(name)) => Err(format!("unit {which} has no {name}")),
            (true, None) => Ok(format!("nothing sets anything on unit {which}")),
        }
    }

    /// `gels book NAME`, `gels find [TEXT]`, `gels sort number|hue|name` and
    /// `gels choose NUMBER`, for the Gels part. Each has their own, and nothing
    /// else changes.
    fn gels(&mut self, words: &str) -> Result<String, String> {
        let words = words.trim();
        let (what, rest) = words.split_once(' ').unwrap_or((words, ""));
        let rest = rest.trim();
        let wrong = || actions::wrong_use("gels");
        let who = Person::of(self.editor.made());
        let at = self.gel_choices.iter().position(|(one, _)| one.is(&who));
        let library = self.editor.colour_library();
        let book = at.and_then(|i| library.book(&self.gel_choices[i].1.book));
        let book = book.or_else(|| library.books().next());
        let none = GelChoice::default();
        let old = at.map_or(&none, |i| &self.gel_choices[i].1);
        let mut new = GelChoice {
            book: old.book.clone(),
            find: old.find.clone(),
            sort: old.sort,
            chosen: old.chosen.clone(),
        };
        let reply = match what {
            "book" if !rest.is_empty() => {
                let there = library.book(rest);
                let there = there.ok_or_else(|| format!("there is no gel book {rest}"))?;
                new.book = there.name().to_string();
                format!("gel book {}", there.name())
            }
            "find" => {
                if rest.chars().count() > gels::MAX_TEXT {
                    return Err("that is too long to search for".into());
                }
                new.find = rest.to_string();
                String::new()
            }
            "sort" => {
                let sort = GelSort::ALL.iter().find(|(_, word, _)| *word == rest);
                new.sort = sort.ok_or_else(wrong)?.0;
                format!("gels by {rest}")
            }
            "choose" if !rest.is_empty() => {
                let book = book.ok_or("there is no gel book")?;
                let number = rest.to_lowercase();
                let mut all = book.filters().iter();
                let filter = all.find(|f| f.number().to_lowercase() == number);
                let filter =
                    filter.ok_or_else(|| format!("{} has no filter {rest}", book.name()))?;
                new.book = book.name().to_string();
                new.chosen = Some((new.book.clone(), filter.number().to_string()));
                format!(
                    "{} {} is chosen. No light changes",
                    filter.number(),
                    filter.name()
                )
            }
            _ => return Err(wrong()),
        };
        // A trial keeps nothing.
        if !self.dry {
            match at {
                Some(i) => self.gel_choices[i].1 = new,
                None => self.gel_choices.push((who, new)),
            }
        }
        Ok(reply)
    }

    /// Drop what a program that was removed had here.
    pub fn forget_program(&mut self, name: &str) {
        let gone = Person::Program(name.to_string());
        self.gel_choices.retain(|(who, _)| !who.is(&gone));
    }

    /// [`Runner::view`] as the program `name` sees it, with its own choice in
    /// the Gels part.
    pub(crate) fn view_for_program(&mut self, name: &str, now_us: i64) -> Result<Value, String> {
        let made = self.editor.made().clone();
        self.editor.set_from(&format!("app {name}"));
        self.editor.set_user(false);
        let view = self.view(now_us);
        self.editor.set_made(made);
        view
    }

    /// What the Gels part of the one who looks shows: the names of the books,
    /// and of one book the filters that are searched for, in their order, at
    /// most [`GELS_SHOWN`] of them. No curves. It is built anew only when
    /// something that it is built from has changed.
    fn gels_view(&self) -> Arc<Value> {
        let library = self.editor.colour_library();
        let who = Person::of(self.editor.made());
        let none = GelChoice::default();
        let mine = self.gel_choices.iter().find(|(one, _)| one.is(&who));
        let choice = mine.map_or(&none, |(_, choice)| choice);
        let (_, sort, order) = GelSort::ALL[choice.sort as usize];
        let of = GelsOf {
            library: library.generation(),
            book: choice.book.clone(),
            find: choice.find.clone(),
            sort,
            chosen: choice.chosen.clone(),
        };
        let mut built = self.gels_built.borrow_mut();
        if let Some(view) = built.get(&of) {
            return view.clone();
        }
        let one = |f: &gels::Filter| {
            json!({
                "number": f.number(),
                "name": f.name(),
                "colour": swatch(f.curve()),
            })
        };
        let book = library.book(&choice.book);
        let book = book.or_else(|| library.books().next());
        let (filters, found) = book.map_or_else(Default::default, |book| {
            let found = book.search(&choice.find);
            let found: HashSet<&str> = found.iter().map(|f| f.number()).collect();
            let all = book.sorted(order).into_iter();
            let all = all.filter(|f| found.contains(f.number()));
            let shown: Vec<Value> = all.take(GELS_SHOWN).map(one).collect();
            (shown, found.len())
        });
        // Also when it is not among those, as long as it is there.
        let chosen = choice.chosen.as_ref().and_then(|(name, number)| {
            let book = library.book(name)?;
            let filter = book.filters().iter().find(|f| f.number() == number)?;
            let mut chosen = one(filter);
            chosen["book"] = json!(book.name());
            Some(chosen)
        });
        let view = Arc::new(json!({
            "books": library.books().map(Book::name).collect::<Vec<_>>(),
            "book": book.map(Book::name),
            "find": choice.find,
            "sort": sort,
            "filters": filters,
            "found": found,
            "chosen": chosen,
        }));
        // Those of an older library are of no use any more.
        built.retain(|kept, _| kept.library == of.library);
        if built.len() >= GELS_KEPT {
            built.clear();
        }
        built.insert(of, view.clone());
        view
    }

    /// [`Runner::gels_view`] with what the chosen filter does: `match`, which
    /// is null until one is chosen, and `fader`, where `gel blend` is for it,
    /// or null where it cannot move it. `passed` is what cues have taken.
    fn gels_told(&self, passed: &HashSet<&Key>) -> Value {
        let mut told = Value::clone(&self.gels_view());
        let text = |field: &str| told["chosen"][field].as_str().map(str::to_string);
        let chosen = text("book").zip(text("number"));
        let (mut fader, mut fader_why) = (Value::Null, Value::Null);
        if let Some((book, number, percent, values)) = self.editor.blendable() {
            let it = chosen.as_ref();
            let it = it.is_some_and(|(b, n)| b == book && n == number);
            if it && !values.keys().any(|k| passed.contains(k)) {
                match self.editor.blend_is_free() {
                    true => fader = json!(percent.round()),
                    false => {
                        fader_why =
                            json!("a book named blend has numbers that the fader would send")
                    }
                }
            }
        }
        told["match"] = chosen.map_or(Value::Null, |chosen| Value::clone(&self.gel_score(chosen)));
        let count = |field: &str| told["match"][field].as_u64().unwrap_or(0);
        let (saved, fixed) = (count("saved"), count("fixed"));
        if count("guessed") + fixed > 0 {
            // With no score, and no saved mix on emitters, nothing else moves.
            if told["match"]["score"].is_null() && saved == fixed {
                fader = Value::Null;
            }
            fader_why = json!("the fader does nothing for lamps with flags");
        }
        told["fader"] = fader;
        told["fader_why"] = fader_why;
        told
    }

    /// What the filter with this book and number would do to the selection.
    /// Worked out anew only when the choice, the selection, the patch or the
    /// library has changed, and nothing is changed by it.
    fn gel_score(&self, chosen: (String, String)) -> Arc<Value> {
        let library = self.editor.colour_library();
        let of = ScoreOf {
            library: library.generation(),
            editor: self.editor.id(),
            chosen,
            selection: self.editor.selection().to_vec(),
        };
        let patch = self.editor.patch();
        let mut scored = self.gels_scored.borrow_mut();
        if let Some((for_patch, score)) = scored.get(&of) {
            if for_patch == patch {
                return score.clone();
            }
        }
        let (book, number) = &of.chosen;
        let filter = library.book(book);
        let filter = filter.and_then(|b| b.filters().iter().find(|f| f.number() == number));
        // A whole unit and its cells are one lamp.
        let lamps: BTreeSet<String> = of
            .selection
            .iter()
            .filter_map(|id| self.editor.target(id))
            .map(|t| t.unit)
            .collect();
        let outlook = match filter {
            _ if lamps.is_empty() => Err("select units first".to_string()),
            Some(filter) => self.editor.gel_outlook(filter),
            None => Err("the filter is not there".to_string()),
        };
        let score = match outlook {
            Ok((found, saved, fixed)) => {
                // The types that would gain from data.
                let estimated = |u: &&rig::Unit| found.estimates.contains(&u.fixture);
                let gain = patch.values().filter(estimated);
                let gain: BTreeSet<&str> = gain.map(|u| u.kind.as_str()).collect();
                let line = self.editor.gel_line(book, number);
                let why = line.is_none().then_some(
                    "no command can say this filter, as its number has a space or its book's name reads as something else",
                );
                json!({
                    // As the reply of `gel` rounds it.
                    "score": found.score.and_then(|s| format!("{s:.0}").parse::<u64>().ok()),
                    "saved": saved,
                    "fixed": fixed,
                    "estimate": found.estimated > 0,
                    "selected": found.selected,
                    "estimated": found.estimated,
                    "guessed": found.guessed,
                    "skipped": found.skipped,
                    "gain": gain,
                    // Nothing is known of what flags reach.
                    "reached": found
                        .score
                        .map(|_| found.reached)
                        .filter(|&reached| !reached || found.guessed == 0),
                    "apply": line,
                    "why": why,
                })
            }
            // None can be judged.
            Err(why) => json!({
                "score": null,
                "estimate": false,
                "selected": lamps.len(),
                "estimated": 0,
                "guessed": 0,
                "fixed": 0,
                "skipped": lamps.len(),
                "gain": [],
                "reached": null,
                "apply": null,
                "why": why,
            }),
        };
        let score = Arc::new(score);
        // Those of an older library are of no use any more.
        scored.retain(|kept, _| kept.library == of.library);
        if scored.len() >= GELS_KEPT {
            scored.clear();
        }
        scored.insert(of, (patch.clone(), score.clone()));
        score
    }

    /// The rows of the Raw part: each colour attribute that a selected lamp
    /// has, with the `light` or ink that it is, how many of the selected lamps
    /// have it, and the `way` of its level: `light` where it is an inverted
    /// cyan, magenta or yellow, so that the lamp gives red, green or blue of
    /// all that the level does not take away, `ink` where it is a true ink,
    /// `both` where the selection has both, and `level` for all others. The
    /// values are those of `attributes`. Worked out anew only when the
    /// selection or the patch has changed, and nothing is changed by it.
    fn raw_view(&self) -> Arc<Value> {
        let selection = self.editor.selection();
        let of = (self.editor.id(), selection.to_vec());
        let patch = self.editor.patch();
        let mut built = self.raw_built.borrow_mut();
        if let Some((for_patch, view)) = built.get(&of) {
            if for_patch == patch {
                return view.clone();
            }
        }
        // A whole unit and its cells are one lamp.
        let lamps: BTreeSet<String> = selection
            .iter()
            .filter_map(|id| self.editor.target(id))
            .map(|t| t.unit)
            .collect();
        // Each type is read once.
        let mut inverted: HashMap<*const Profile, BTreeSet<String>> = HashMap::new();
        let mut rows = Vec::new();
        // Red, green and blue, or their inks, come first and in that order.
        let mut names: Vec<&String> = self.editor.attributes().iter().collect();
        names.sort_by_key(|name| match name.as_str() {
            "cyan" => 0,
            "magenta" => 1,
            "yellow" => 2,
            _ => 3,
        });
        for name in names {
            if group_of(name) != "colour" {
                continue;
            }
            let having = self.editor.having(name, false);
            if having.is_empty() {
                continue;
            }
            // Without the number of a second one of its kind.
            let kind = match name.rsplit_once('_') {
                Some((kind, n)) if n.parse::<u32>().is_ok() => kind,
                _ => name,
            };
            let primary = match kind {
                "cyan" => Some("red"),
                "magenta" => Some("green"),
                "yellow" => Some("blue"),
                _ => None,
            };
            let (mut light, mut ink) = (false, false);
            let mut with = BTreeSet::new();
            for t in &having {
                with.insert(t.unit.as_str());
                let Some(profile) = self.editor.profile(&t.unit) else {
                    continue;
                };
                if primary.is_some() {
                    let all = inverted
                        .entry(std::ptr::from_ref(profile))
                        .or_insert_with(|| match_selection::inverted(profile));
                    match all.contains(&t.name(name)) {
                        true => light = true,
                        false => ink = true,
                    }
                }
            }
            let way = match (light, ink) {
                (true, false) => "light",
                (false, true) => "ink",
                (true, true) => "both",
                (false, false) => "level",
            };
            let emitter = match primary {
                Some(primary) if way == "light" => Some(primary),
                Some(_) => Some(kind),
                None => (typical::knows(kind) || kind == "yellow_led").then_some(kind),
            };
            rows.push(json!({
                "name": name,
                "way": way,
                "light": emitter,
                "have": with.len(),
                "of": lamps.len(),
            }));
        }
        let view = Arc::new(Value::Array(rows));
        if built.len() >= GELS_KEPT {
            built.clear();
        }
        built.insert(of, (patch.clone(), view.clone()));
        view
    }

    fn delegate_view(&self) -> Vec<Value> {
        let view = |r: &crate::delegation::Request, status: &str| {
            let recipient = self
                .user
                .as_ref()
                .is_some_and(|u| users::same_name(u, &r.designer));
            let owner = self.user.as_ref().is_none_or(|u| {
                r.owner
                    .as_ref()
                    .is_some_and(|o| users::same_name(o, &users::programmer_name(u)))
            });
            let attrs: BTreeSet<_> = r.keys.iter().map(|(_, a)| cells::plain(a).0).collect();
            let may_edit = status == "pending" && recipient;
            let mut entry = json!({"id": r.id, "programmer": r.hand, "owner": r.owner, "designer": r.designer,
                "family": r.family.word(), "status":status, "fixtures":r.selection.iter().filter_map(|u| self.editor.number(u)).collect::<Vec<_>>(),
                "attributes":attrs, "edited":r.edited, "may_edit":may_edit,
                "time":self.editor.delegate_times(r), "report":r.report,
                "may_done":status=="pending" && if r.time.is_some() { owner } else { recipient },
                "may_cancel":status=="pending" && (recipient || owner)});
            // The tools are only for the one who may work on the assignment.
            if may_edit {
                let (tools, values, cues) = self.delegate_tools(r);
                entry["tools"] = json!(tools);
                entry["values"] = values;
                entry["cues"] = json!(cues);
            }
            entry
        };
        let requests = self.editor.delegations();
        requests
            .active
            .values()
            .map(|r| view(r, "pending"))
            .chain(
                requests
                    .finished
                    .iter()
                    .rev()
                    .map(|(r, status)| view(r, status)),
            )
            .collect()
    }

    /// What the page needs for the tools of a pending assignment: which there
    /// are, the value of each attribute as it is previewed, or else as it is in
    /// the programmer it came from, or null where they differ or there is none,
    /// and the numbers of the cues that times can be proposed for.
    fn delegate_tools(&self, r: &crate::delegation::Request) -> (Vec<&str>, Value, Vec<String>) {
        let family = r.family.word();
        let mut tools = vec![family, "effects", "times"];
        if r.family == crate::palettes::Family::Color {
            tools.insert(0, "gel");
        }
        let hand = self.editor.hands().0.get(&r.hand);
        let mut values: BTreeMap<String, Option<u16>> = BTreeMap::new();
        for key in &r.keys {
            let held = hand.and_then(|h| h.values.get(key));
            let value = r.draft.get(key).or(held).map(|e| e.value);
            let attribute = cells::plain(&key.1).0.to_string();
            let all = values.entry(attribute).or_insert(value);
            if *all != value {
                *all = None;
            }
        }
        let list = self.editor.show().lists.get(&r.list);
        let cues = list.map_or_else(Vec::new, |l| {
            let order = l.cues.order().into_iter();
            order
                .filter_map(|id| l.cues.number(&id).ok().map(str::to_string))
                .collect()
        });
        (tools, json!(values), cues)
    }

    /// Paged, read-only view of the programmer mix, independent of the viewer's seat.
    pub fn designer_sheet(&self, page: usize, now_us: i64) -> Result<Value, String> {
        let look = self.look(now_us)?;
        let Answer::Values { output, .. } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let hands = self.editor.hands();
        let mut contexts = self.editor.contexts();
        for (user, seat) in &self.seats {
            let owner = users::programmer_name(user);
            contexts.extend(seat.contexts().into_iter().filter(|(n, _)| {
                hands
                    .0
                    .get(n)
                    .and_then(|h| h.user.as_deref())
                    .is_some_and(|u| users::same_name(u, &owner))
            }));
        }
        let programmers: Vec<_> = hands.0.iter().map(|(n,h)| {
            let place = contexts.get(n);
            let list = place.map(Place::list_id);
            let playing = list.and_then(|id| look.lists.iter().find(|l| l.number == id));
            let list_data = list.and_then(|id| self.editor.show().lists.get(&id));
            let cue_id = playing.and_then(|l| l.current.as_deref());
            let cue = list_data.and_then(|l| cue_id.and_then(|id| l.cues.number(id).ok()));
            json!({"number":n,"owner":h.user,"name":h.name,"on":h.on,"priority":h.priority,
                "selection":place.map(|p| p.selected().iter().filter_map(|u| self.editor.number(u)).collect::<Vec<_>>()).unwrap_or_default(),
                "list":list_data.map(|l|l.number),"cue":cue,"timing":playing,"values":h.values.len()})
        }).collect();
        let active = &self.editor.delegations().active;
        let mut keys: BTreeSet<_> = hands
            .0
            .values()
            .flat_map(|h| h.values.keys().cloned())
            .collect();
        keys.extend(active.values().flat_map(|r| r.draft.keys().cloned()));
        let mut keys: Vec<_> = keys.into_iter().collect();
        keys.sort_by_key(|(unit, a)| {
            (
                self.editor
                    .number(unit)
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or(u64::MAX),
                a.clone(),
            )
        });
        let total = keys.len();
        let offset = page.saturating_mul(200);
        let mixed = self.editor.mixed();
        let rows: Vec<_> = keys.into_iter().skip(offset).take(200).map(|key| {
            let sources: Vec<_> = hands.0.iter().filter_map(|(n,h)| {
                let draft = active.values().filter(|r|r.hand==*n).find_map(|r|r.draft.get(&key));
                let e = draft.or_else(||h.values.get(&key))?;
                let name = e.preset.as_ref().and_then(|id| self.editor.show().presets.get(id).map(|p| format!("Preset {} {}",p.about.number,p.about.name))
                    .or_else(||self.editor.show().palettes.get(id).map(|p|format!("Palette {} {}",p.about.number,p.about.name))));
                Some(json!({"programmer":n,"value":e.value,"preset":e.preset,"label":name,"preview":draft.is_some(),"on":h.on}))
            }).collect();
            let passed = look.passed.contains(&key);
            let (attribute, cell) = cells::plain(&key.1);
            json!({"fixture":self.editor.number(&cells::id(&key.0,cell)),"attribute":attribute,"family":group_of(&attribute),"output":output.get(&key.0,&key.1),
                "sources":sources,"winner":mixed.get(&key).map(|(_,n)|n),"passed":passed})
        }).collect();
        Ok(
            json!({"programmers":programmers,"rows":rows,"page":page,"total":total,"more":total.saturating_sub(offset.saturating_add(200)),"delegations":self.delegate_view()}),
        )
    }

    /// Everything a control page shows. Levels are 0 to 65535.
    pub fn view(&self, now_us: i64) -> Result<Value, String> {
        let look = self.look(now_us)?;
        let next = self.editor.next();
        let Answer::Values { output, plain } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let running = self.running(now_us)?;
        let level_in = |values: &Shown, unit: &str, attribute: &str| {
            let set = values.get(unit, attribute).map(u64::from);
            let default = || self.editor.profile(unit)?.default(attribute);
            set.or_else(default)
        };
        let mut held: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut own: HashMap<(&str, &str), u16> = HashMap::new();
        let passed = self.passed(&look);
        for (key, v) in self
            .editor
            .programmer()
            .filter(|(k, _)| !passed.contains(k))
        {
            let (unit, attribute) = key;
            held.entry(unit).or_default().insert(attribute);
            own.insert((unit, attribute), v);
        }
        let selection = self.editor.selection();
        let mut wins = BTreeMap::<u64, usize>::new();
        for (_, (_, programmer)) in self.editor.mixed() {
            *wins.entry(programmer).or_default() += 1;
        }
        let selected: HashSet<&str> = selection.iter().map(String::as_str).collect();
        let numbers = |ids: &[String]| -> Vec<Value> {
            let numbers = ids.iter().filter_map(|id| self.editor.number(id));
            // A unit is a number and a cell is text such as "25.3".
            let value = |n: String| n.parse::<u64>().map_or(json!(n), |n| json!(n));
            numbers.map(value).collect()
        };

        let unit = |(number, u): (&u64, &rig::Unit)| {
            let id = &u.fixture;
            let levels = |cell: Option<u64>| {
                self.drawn_levels(id, cell, |name| output.get(id, name).map(u64::from))
            };
            let held = held.get(id.as_str());
            let cell = |&c: &u64| {
                let mine = |name: &&str| cells::plain(name).1 == Some(c);
                json!({
                    "number": c,
                    "selected": selected.contains(&*cells::id(id, Some(c))),
                    "programmer": held.is_some_and(|h| h.iter().any(mine)),
                    "levels": levels(Some(c)),
                    "centre": self.editor.show().place(id).and_then(|at| {
                        self.editor.profile(id)?.cell_position(c).map(|p|cell_world(at,p))
                    }),
                })
            };
            let mut out = json!({
                "id": id,
                "number": number,
                "type": u.kind,
                "universe": u.universe,
                "address": u.address,
                "more": u.more,
                "place": self.editor.show().place(id),
                "selected": selected.contains(id.as_str()),
                "programmer": held.is_some(),
                "levels": levels(None),
                "cells": self.editor.cells(id).iter().map(cell).collect::<Vec<_>>(),
            });
            // Only a placed unit has one, from what is sent, as `select floor`.
            let beam = self.editor.beam(id, |unit, name| output.get(unit, name));
            if let Some(beam) = beam {
                out["beam"] = json!(beam);
            }
            out
        };
        let attribute = |name: &String| {
            let having = self.editor.having(name, false);
            let first = having.first();
            // Also what is set in a programmer that is paused.
            let of = |t: &Target| {
                let name = t.name(name);
                let own = own.get(&(t.unit.as_str(), name.as_str()));
                own.map(|v| u64::from(*v))
                    .or_else(|| level_in(&plain, &t.unit, &name))
            };
            let example = match first {
                None => self.editor.example(name),
                Some(_) => None,
            };
            let shown = first.or(example.as_ref());
            let snap = shown.and_then(|t| {
                let profile = self.editor.profile(&t.unit)?;
                profile.transition(&t.name(name))
            });
            // Only if it is the same on all of them.
            let real = |t: &Target| self.editor.profile(&t.unit)?.physical(&t.name(name));
            let physical = shown.and_then(real);
            let physical = physical.filter(|p| having.iter().all(|t| real(t) == Some(*p)));
            let offset = self.editor.offset_on(&running, name);
            let effect = self.editor.effect_on(&running, name).map(|e| {
                let mut out = json!({
                    "name": e.name,
                    "to": e.to,
                    "bpm": e.bpm,
                    "beats": e.beats,
                    "master": e.master,
                    "spread": e.spread,
                    "size_by": e.size_by,
                    "speed_by": e.speed_by,
                });
                if let Some(library) = &e.library {
                    out["library"] = json!(library);
                    out["rate"] = json!(e.rate);
                }
                // As the unit that the effect is told from has them.
                if let Some(t) = (e.name == "steps").then_some(&e.of) {
                    let (values, smooth) = self.steps_of(&running, t, name);
                    // Whether editing the list changes units that are not as the first.
                    let others: Vec<_> = having
                        .iter()
                        .filter(|o| **o != e.of)
                        .map(|o| self.steps_of(&running, o, name))
                        .collect();
                    out["differs"] = json!(others.iter().any(|(v, _)| *v != values));
                    out["smooth_differs"] = json!(others.iter().any(|(_, s)| *s != smooth));
                    // How many degrees a step can move on all of them.
                    let span = |t: &Target| {
                        let p = self.editor.profile(&t.unit)?.physical(&t.name(name))?;
                        let (from, to) = p.ends();
                        (p.unit().name() == "deg").then(|| (to - from).abs())
                    };
                    let spans: Option<Vec<_>> = having.iter().map(span).collect();
                    out["most_deg"] = json!(spans.and_then(|s| s.into_iter().reduce(f64::min)));
                    out["steps"] = json!(values);
                    out["smooth"] = json!(smooth);
                }
                out
            });
            json!({
                "name": name,
                "family": group_of(name),
                "physical": physical.map(why::physical),
                "offset": offset.map(|(by, _)| by),
                "offset_mixed": offset.is_some_and(|(_, mixed)| mixed),
                "offset_held": having.iter().any(|t| {
                    let held = held.get(t.unit.as_str());
                    let name = Param::Offset.of(&t.name(name));
                    held.is_some_and(|h| h.contains(name.as_str()))
                }),
                // Nothing selected shows what there is.
                "available": selection.is_empty() || first.is_some(),
                "snap": snap == Some(Transition::Snap),
                "effect": effect,
                // An effect can have it, also on lamps that are not selected.
                "moveable": self.editor.moveable(name),
                "moves": snap != Some(Transition::Snap),
                "value": shown.and_then(of),
                "mixed": having.iter().any(|id| Some(of(id)) != first.map(of)),
                "programmer": having.iter().any(|t| {
                    let held = held.get(t.unit.as_str());
                    held.is_some_and(|h| h.contains(t.name(name).as_str()))
                }),
            })
        };
        let chosen = playing(&look, self.editor.list())?;
        self.link_presets();
        let linked = self.linked.borrow();
        let presets = |at: u64, id: &String| {
            let (_, all) = linked.as_ref()?;
            all.get(&(at, id.clone()))
        };
        let unmarked = Marks::default();
        let cue =
            |at: u64, list: &List, id: &String, current: Option<&String>, next: Option<&String>| {
                let cues = &list.cues;
                let marks = list.cue_marks.get(id).unwrap_or(&unmarked);
                let timing = cues.timing(id).ok().flatten();
                let seconds = |t: &FadeSettings| {
                    let s = |us: i64| us as f64 / 1e6;
                    json!([s(t.up_us), s(t.down_us), s(t.delay_us)])
                };
                let own = cues.own_times(id).into_iter().flatten();
                let own: BTreeMap<&String, Value> = own.map(|(k, t)| (k, seconds(t))).collect();
                let shifts = cues.shifts(id).into_iter().flatten();
                let shift = |(k, s): (_, &Shift)| {
                    let (us, from) = (s.us as f64 / 1e6, s.from.name());
                    (
                        k,
                        json!({ "time": us, "from": from, "units": numbers(&s.units) }),
                    )
                };
                let shifts: BTreeMap<&String, Value> = shifts.map(shift).collect();
                let parts = cues.parts(id).into_iter().flatten().map(|(n, p)| {
                    let (values, effects) = editor::how_many(p.keys.iter());
                    json!({ "number": n, "time": seconds(&p.time), "values": values + effects })
                });
                let parts: Vec<Value> = parts.collect();
                json!({
                    "id": id,
                    "shifts": shifts,
                    "mib": cues.mib(id).unwrap_or(false),
                    "block": cues.is_block(id).unwrap_or(false),
                    "assert": cues.asserts(id).unwrap_or(false),
                    "number": cues.number(id).unwrap_or(id),
                    "name": cues.name(id).ok().flatten(),
                    "colour": marks.colour,
                    "note": marks.note,
                    "tags": marks.tags,
                    "presets": presets(at, id).map_or(&[][..], Vec::as_slice),
                    "current": current == Some(id),
                    "next": next == Some(id),
                    "time": timing.as_ref().map(seconds),
                    "times": own,
                    "parts": parts,
                    "tempo": cues.tempo(id).ok().flatten().map(|t| f64::from(t) / SPEED_UNIT),
                    "follow": cues.follow_us(id).ok().flatten().map(|us| us as f64 / 1e6),
                    "hang": cues.hang_us(id).ok().flatten().map(|us| us as f64 / 1e6),
                })
            };
        let show = self.editor.show();
        let object = |id: &String, about: &About| {
            json!({
                "id": id,
                "number": about.number_json(),
                "name": about.name,
                "colour": about.marks.colour,
                "note": about.marks.note,
                "tags": about.marks.tags,
            })
        };
        let group = |(id, group): (&String, &Object<Vec<String>>)| {
            let mut out = object(id, &group.about);
            out["units"] = json!(numbers(&group.holds));
            out
        };
        let target = |(id, target): (&String, &Object<Point>)| {
            let mut out = object(id, &target.about);
            let Point { x, y, z } = target.holds;
            (out["x"], out["y"], out["z"]) = (json!(x), json!(y), json!(z));
            out
        };
        let scopes = |over: &BTreeSet<Scope>| show.scopes(over, |id| self.editor.number(id));
        let presets = show.presets.iter().map(|(id, p)| {
            let mut out = object(id, &p.about);
            out["type"] = json!(editor::preset_type_word(show, id));
            // `colour` is the mark that the user put on it, as on all objects.
            if let Some(shows) = preset_colour(&p.holds, show.preset_shared(id)) {
                out["sets_colour"] = json!(true);
                if let Some(levels) = shows {
                    out["shows"] = json!(levels);
                }
            }
            out
        });
        let presets: Vec<Value> = presets.collect();
        let library_on = self.editor.library_on(&running);
        let effects = show.effects.iter().map(|(id, e)| {
            let mut out = object(id, &e.about);
            out["engine_number"] = json!(e.holds.engine_number());
            let json = e.holds.json();
            // The units of each step by number, as the effect has their ids.
            if let Some(steps) = json["kind"]["Step"]["steps"].as_array() {
                let units = |s: &Value| {
                    let ids = s["units"].as_array().into_iter().flatten();
                    let ids = ids.filter_map(|id| id.as_str().map(str::to_string));
                    numbers(&ids.collect::<Vec<_>>())
                };
                out["step_units"] = steps.iter().map(units).collect::<Vec<_>>().into();
            }
            out["effect"] = json;
            if self.left_out().contains(id) {
                out["left_out"] = json!(true);
            }
            if library_on.all.contains(&e.holds.engine_number()) {
                out["on"] = json!(true);
            }
            out
        });
        let effects: Vec<Value> = effects.collect();
        let macros = show.macros.iter().map(|(id, m)| {
            let mut all = object(id, &m.about);
            let steps = m.holds.iter().map(|line| self.does(line));
            all["steps"] = steps.collect::<Vec<_>>().into();
            all
        });
        let macros: Vec<Value> = macros.collect();
        let snapshots = show
            .snapshots
            .iter()
            .map(|(id, s)| json!({ "id": id, "number": s.about.number, "name": s.about.name }));
        let snapshots: Vec<Value> = snapshots.collect();
        let recorded = self.editor.recorded();
        let recorded = recorded.map(|all| all.iter().map(|l| self.does(l)).collect::<Vec<_>>());
        let left = |l: &ListLook| l.follow_left_us.map(|left| left.max(0) as f64 / 1e6);
        let list = |(at, list): (&u64, &List)| {
            let now = playing(&look, *at)?;
            let id = now.current.as_ref();
            let order = list.cues.order();
            let next = match id {
                None => order.first(),
                Some(id) => {
                    let now = order.iter().position(|c| c == id);
                    now.and_then(|i| order.get(i + 1))
                }
            };
            let cues = order.iter().map(|c| cue(*at, list, c, id, next));
            let cues: Vec<Value> = cues.collect();
            let can_go = match id {
                None => !order.is_empty(),
                Some(_) if order.len() == 1 => true,
                Some(id) => order.contains(id) && order.last() != Some(id),
            };
            Ok(json!({
                "id": at,
                "number": list.number,
                "name": list.name,
                "colour": list.marks.colour,
                "note": list.marks.note,
                "tags": list.marks.tags,
                "priority": list.priority,
                "priorities": list.priorities,
                "mix": list.mix.word(),
                // The formula that it has. One from a plugin can be another by now.
                "mix_own": match &list.mix {
                    Mix::Own(f) => json!({ "name": f.name(), "formula": f.text() }),
                    _ => json!(null),
                },
                "cue_only": list.cue_only,
                "fade_in": list.fade_us.map(|us| us as f64 / 1e6),
                "faders": list.faders,
                "release": list.release_us.map(|us| us as f64 / 1e6),
                "chosen": *at == self.editor.list(),
                "active": id.is_some(),
                "cue": id.and_then(|id| list.cues.number(id).ok()),
                "cue_name": id.and_then(|id| list.cues.name(id).ok().flatten()),
                "empty": order.is_empty(),
                "can_go": can_go,
                "level": master(now.level),
                "follow_left": left(now),
                "cues": cues,
            }))
        };
        let mut lists: Vec<Value> = show
            .ordered()
            .into_iter()
            .map(list)
            .collect::<Result<_, String>>()?;
        // Apart, as the lists change more often than the cues that are worked on.
        let mut order = show.ordered().into_iter();
        // In percent, those that are always there first.
        let points = |shape: &Shape| -> Vec<[f64; 2]> {
            let part = |v: u16| (f64::from(v) / 6.5535).round() / 100.0;
            shape.0.iter().map(|&(x, y)| [part(x), part(y)]).collect()
        };
        let ready = CURVES
            .iter()
            .filter_map(|&n| Some((n, show.curve(n)?, false)));
        let own = show
            .curves
            .iter()
            .map(|(n, c)| (n.as_str(), c.clone(), true));
        let curves: Vec<Value> = ready
            .chain(own)
            .map(|(name, c, own)| json!({ "name": name, "points": points(&c), "own": own }))
            .collect();
        let chosen_at = order.position(|(id, _)| *id == self.editor.list());
        let cues = chosen_at.map(|i| lists[i]["cues"].take());
        Ok(json!({
            "types": self.editor.types().iter().map(|(name, p)| json!({
                "name": name,
                "label": p.label(),
                "channels": p.channels(),
                "parts": p.parts(),
            })).collect::<Vec<_>>(),
            "units": self.editor.patch().iter().map(unit).collect::<Vec<_>>(),
            "opened": self.opened,
            // Another each time something was edited.
            "edits": self.editor.revision(),
            "selection": numbers(selection),
            "reference_group": self.editor.reference_group(),
            "max_steps": effects::MAX_STEPS,
            "attributes": self.editor.attributes().iter().map(attribute).collect::<Vec<_>>(),
            "cues": cues,
            "lists": lists,
            "groups": show.groups.iter().map(group).collect::<Vec<_>>(),
            "presets": presets,
            "palettes": show.palettes.iter().map(|(family, id, p)| { let mut o = object(id, &p.about); o["family"] = json!(family.word()); o["apply_mode"] = json!(p.holds.mode); o["type"] = json!(editor::storage_type_word(p.holds.recorded_as)); o }).collect::<Vec<_>>(),
            "effects": effects,
            "library_on": library_on.first.map(|(size, rate)| json!({ "size": size, "rate": rate })),
            "targets": show.targets.iter().map(target).collect::<Vec<_>>(),
            "macros": macros,
            "midi": self.midi_view(),
            "gels": self.gels_told(&passed),
            "raw": self.raw_view(),
            "sound": self.sound_view(),
            "controls": self.controls_view(),
            "songs": show.songs.iter().map(|s| json!({
                "name": s.name,
                "command": s.command.as_ref().map(|line| self.does(line)),
            })).collect::<Vec<_>>(),
            "song": self.song.as_ref().map(|(at, _)| at + 1),
            "calendar": self.calendar_view(),
            "timecode": self.timecode_view(now_us),
            "timelines": self.timelines_view(),
            "transport": self.transport_view(),
            "snapshots": snapshots,
            "features": show.features,
            "curves": curves,
            "variables": show.variables.iter().map(|(number, name)| {
                let level = self.levels[usize::from(number - 1)].map(master);
                let mut one = json!({ "number": number, "name": name, "level": level });
                if let Some(text) = show.variables.calculation(number) {
                    one["calculated"] = json!(text);
                }
                one
            }).collect::<Vec<_>>(),
            "mixes": self.editor.mixes().iter().map(|f| json!({
                "id": f.id(),
                "name": f.name(),
                "formula": f.text(),
            })).collect::<Vec<_>>(),
            "undo": next.0,
            "redo": next.1,
            "changes": self.editor.log().0.last(),
            "recording": recorded,
            "waiting": self.waiting.iter().map(|w| json!({
                "name": w.frames[0].name,
                "at": w.frames[0].at,
                "steps": w.frames[0].lines.len(),
            })).collect::<Vec<_>>(),
            "wrong": self.wrong,
            "deleted": self.editor.deleted(),
            "keys": self.editor.keys().into_iter().map(|(key, line, does, pieces)| json!({
                "key": key,
                // With what it would take back, or bring back.
                "does": match (line.as_deref(), &next) {
                    (Some("undo"), (Some(what), _)) => format!("{does} {what}"),
                    (Some("redo"), (_, Some(what))) => format!("{does} {what}"),
                    _ => does,
                },
                "line": line,
                "for": pieces,
            })).collect::<Vec<_>>(),
            "active": chosen.current.is_some(),
            "paused": look.paused,
            "fading": look.fading,
            "follow_left": left(chosen),
            "default_time": self.fade.up_us as f64 / 1e6,
            "master": master(look.master),
            "masters": show.masters.iter().map(|(id, m)| {
                let mut out = object(id, &m.about);
                let h = &m.holds;
                let level = look.masters.get(id).copied().unwrap_or(h.does.rest());
                let (least, most) = h.range();
                let under = h.under.as_ref().and_then(|u| show.masters.get(u));
                out["level"] = json!(h.percent(level));
                out["least"] = json!(least);
                out["most"] = json!(most);
                out["does"] = json!(h.does);
                out["parts"] = json!(h.parts);
                out["over"] = json!(h.over.as_ref().map(scopes));
                out["under"] = json!(under.map(|u| u.about.number));
                out
            }).collect::<Vec<_>>(),
            "exempt": {
                "grand": scopes(&show.exempt.grand),
                "blackout": scopes(&show.exempt.blackout),
            },
            "blackout": look.blackout,
            "freeze": look.freeze,
            // Those of who asks.
            "highlight": self.lights.get(&self.user).is_some_and(|l| l.high),
            "remdim": self.lights.get(&self.user).is_some_and(|l| l.rem),
            // Values set by hand that cues have taken.
            "passed": look.passed.len(),
            "tempo": f64::from(look.tempo) / SPEED_UNIT,
            "beat": look.beat,
            "speed_masters": (1..).zip(&look.speed_masters).map(|(number, m)| json!({
                "number": number,
                "name": show.speed(number).name,
                "tempo": f64::from(m.tempo) / SPEED_UNIT,
                "beat": m.beat,
                "source": m.source.to_string(),
                "lost": m.lost,
            })).collect::<Vec<_>>(),
            "outputs": show.outputs.describe(&editor::universes(self.editor.patch())),
            "only_to": self.only_to(),
            "programmer": self.editor.programmer().len(),
            "programmers": self.editor.hands().0.iter().map(|(n, h)| json!({
                "number": n,
                "name": h.name,
                // Whose it is, if it is that of a user on the network.
                "user": h.user,
                "on": h.on,
                "chosen": *n == self.editor.hand(),
                "editing": if h.user.is_none() {
                    *n == self.editor.desk_programmer()
                } else {
                    *n == self.editor.hand() || self.seats.iter().any(|(name, seat)| seat.hand == *n && h.user.as_deref().is_some_and(|owner| users::same_name(owner, &users::programmer_name(name))))
                },
                "mine": match &self.user {
                    Some(user) => h.user.as_deref().is_some_and(|owner| users::same_name(owner, &users::programmer_name(user))),
                    None => h.user.is_none(),
                },
                "mix_wins": wins.get(n).copied().unwrap_or(0),
                "priority": h.priority,
                "values": h.values.len(),
            })).collect::<Vec<_>>(),
            "delegations": self.delegate_view(),
            "saved": self.is_saved(),
            // Those on the network who are here, which [`crate::web`] knows.
            "users": [],
            // Not for programs, see [`crate::apps`], as these name users.
            "limits": self.limits_view(),
            "locks": self.locks_view(),
            "sending": look.sending,
            "plugins": look.plugins,
            "problem": look.problem,
            "networks": self.networks_view(),
            "buttons": self.buttons(),
            "pages": { "count": self.pages_count, "pages": self.pages },
        }))
    }

    /// The limits of those who have some: of all users for the person at the
    /// computer, and for a user only their own. Null if they are not known, as
    /// the file of the users cannot be used.
    fn limits_view(&self) -> Value {
        let Some(users) = &self.users else {
            return json!([]);
        };
        let limited = match &self.user {
            Some(name) => users
                .names()
                .map(|_| users.limits(name).map(|l| (name.clone(), l)))
                .map(|own| own.into_iter().collect()),
            None => users.all_limits(),
        };
        let row = |(name, l): (String, users::Limits)| json!({ "name": name, "units": l.units, "attributes": l.attributes, "lists": l.lists });
        limited.map_or(Value::Null, |all| all.into_iter().map(row).collect())
    }

    /// What others have than the one who is shown the state: what it is called,
    /// who has it, and the command that opens it.
    fn locks_view(&self) -> Vec<Value> {
        let who = match &self.user {
            Some(name) => Person::User(name.clone()),
            None => Person::Desk,
        };
        // Without what has run out, which stays until something is asked for.
        let mut locks = self.editor.locks.clone();
        locks.expire();
        let show = self.editor.show();
        let row = |(thing, held): (&Thing, &Held)| {
            if held.by.is(&who) {
                return None;
            }
            let object = |kind: &str, about: &About| format!("{kind} {}", about.exact());
            // What was deleted has no number, and is not listed.
            let words = match thing {
                Thing::Cue(list, id) => {
                    let list = show.lists.get(list)?;
                    format!("cue {} {}", list.cues.number(id).ok()?, list.number)
                }
                Thing::List(id) => format!("list {}", show.lists.get(id)?.number),
                Thing::Group(id) => object("group", &show.groups.get(id)?.about),
                Thing::Preset(id) => object("preset", &show.presets.get(id)?.about),
                Thing::Effect(id) => object("effect", &show.effects.get(id)?.about),
                Thing::Macro(id) => object("macro", &show.macros.get(id)?.about),
                Thing::Snapshot(id) => object("snapshot", &show.snapshots.get(id)?.about),
            };
            Some(json!({
                "called": thing.call(&[show]),
                "by": held.by.name(),
                "open": format!("unlock {words}"),
            }))
        };
        locks.held.iter().filter_map(row).collect()
    }

    /// What a control page draws of a unit or a cell, by `now`, at the default
    /// of the type where `now` has nothing.
    fn drawn_levels(
        &self,
        unit: &str,
        cell: Option<u64>,
        now: impl Fn(&str) -> Option<u64>,
    ) -> serde_json::Map<String, Value> {
        let names = match cell {
            Some(_) => &ON_UNIT[..CELL_COLOURS],
            None => &ON_UNIT[..],
        };
        let level = |a: &str| {
            let name = cells::of(a, cell);
            now(&name).or_else(|| self.editor.profile(unit)?.default(&name))
        };
        let found = names.iter().filter_map(|a| Some((a, level(a)?)));
        found.map(|(a, v)| (a.to_string(), json!(v))).collect()
    }

    /// The light now with the values of this programmer on top, for a picture of
    /// the placed units. It only asks: nothing changes and nothing is sent.
    ///
    /// All that the programmer holds is on top, also if it is paused, another
    /// one wins or a cue has taken it. See [`Runner::laid_over`] for what is
    /// drawn of it. `effects` says whether it has effects, which are not run,
    /// and `still` whether a running effect is left out where it changes what the
    /// effect moves.
    pub fn picture(&self, number: u64, now_us: i64) -> Result<Value, String> {
        let hand = self.editor.hands().0.get(&number);
        let hand = hand.ok_or_else(|| format!("no programmer {number}"))?;
        let look = self.look(now_us)?;
        let Answer::Values { output, plain } = self.link.ask(Ask::Values, now_us)? else {
            return Err(ODD.into());
        };
        let (over, still) = self.laid_over(&hand.values, &look, (&output, &plain), now_us)?;
        let placed = self.editor.patch().iter();
        let placed = placed.filter(|(_, u)| self.editor.show().place(&u.fixture).is_some());
        let unit = |(number, u): (&u64, &rig::Unit)| {
            let id = u.fixture.as_str();
            let now = |name: &str| {
                let own = over.get(id).and_then(|all| all.get(name)).copied();
                own.or_else(|| output.get(id, name))
            };
            let levels = |cell| self.drawn_levels(id, cell, |name| now(name).map(u64::from));
            let cell = |&c: &u64| json!({ "number": c, "levels": levels(Some(c)) });
            let mut out = json!({
                "number": number,
                "levels": levels(None),
                "cells": self.editor.cells(id).iter().map(cell).collect::<Vec<_>>(),
            });
            if let Some(beam) = self.editor.beam(id, |_, name| now(name)) {
                out["beam"] = json!(beam);
            }
            out
        };
        let moves =
            |(_, name): &Key| effects::split(name).is_some_and(|(_, param)| param != Param::Offset);
        Ok(json!({
            "number": number,
            "name": hand.name,
            "effects": hand.values.iter().any(|(k, e)| moves(k) && e.value > 0),
            "still": still,
            "units": placed.map(unit).collect::<Vec<_>>(),
        }))
    }

    /// By unit and attribute, what is sent in place of the light now where
    /// `values` say something: the value, or else what is there without offsets
    /// and effects, then the offset, and then what the masters, the grand master
    /// and blackout leave of it.
    ///
    /// A running effect on pan or tilt moves around the value, by as much
    /// wherever that is, so it is drawn on top, as far from the value as it is
    /// now. On other attributes how far depends on the value, which cannot be
    /// asked of the engine, so it is left out and the second result is true.
    /// An effect that `values` stop or replace is left out too.
    fn laid_over<'a>(
        &self,
        values: &'a Values,
        look: &Look,
        (output, plain): (&Shown, &Shown),
        now_us: i64,
    ) -> Result<(LaidOver<'a>, bool), String> {
        let mut said: BTreeSet<(&str, &str)> = BTreeSet::new();
        for ((unit, name), entry) in values {
            match effects::split(name) {
                None => said.insert((unit, name)),
                Some((attribute, Param::Offset)) => said.insert((unit, attribute)),
                Some((attribute, Param::Amount)) if entry.value == 0 => {
                    said.insert((unit, attribute))
                }
                Some(_) => false,
            };
        }
        let mut out: HashMap<&str, HashMap<&str, u16>> = HashMap::new();
        let mut still = false;
        if said.is_empty() {
            return Ok((out, still));
        }
        let Answer::Targets(cues) = self.link.ask(Ask::Targets, now_us)? else {
            return Err(ODD.into());
        };
        let by_hand = self.editor.mixed();
        let passed: HashSet<&Key> = look.passed.iter().collect();
        // What the light has now, by hand or from the cues.
        let current = |key: &Key| {
            let held = by_hand.get(key).filter(|_| !passed.contains(key));
            held.map(|(v, _)| *v)
                .or_else(|| cues.get(&key.0)?.get(&key.1).copied())
        };

        let revision = self.editor.revision();
        let mut places = self.places.borrow_mut();
        if places.as_ref().is_none_or(|(at, _)| *at != revision) {
            let renderer = rig::renderer(self.editor.patch(), self.editor.types())?;
            *places = Some((revision, renderer));
        }
        let Some((_, renderer)) = places.as_ref() else {
            return Ok((out, still));
        };
        let (names, defaults) = (renderer.places(), renderer.defaults());
        let mut all = vec![None; names.len()];
        // Without the values, where an effect is drawn on top.
        let mut before = vec![None; names.len()];
        let mut found = Vec::new();
        for (unit, attribute) in said {
            let Some(at) = names.find(unit, attribute) else {
                continue;
            };
            let key = |name: String| (unit.to_string(), name);
            let own = values.get(&key(attribute.to_string())).map(|e| e.value);
            let under = plain.get(unit, attribute).unwrap_or(defaults[at]);
            let offset = key(Param::Offset.of(attribute));
            let shifted = |value: u16, by: Option<u16>| {
                let by = effects::offset_of(by.unwrap_or(NO_OFFSET));
                (i32::from(value) + by).clamp(0, i32::from(u16::MAX)) as u16
            };
            let by = values.get(&offset).map(|e| e.value);
            let by = by.or_else(|| current(&offset));
            all[at] = Some(shifted(own.unwrap_or(under), by));

            let amount = key(Param::Amount.of(attribute));
            let runs = current(&amount);
            let other = values.get(&amount).is_some_and(|e| Some(e.value) != runs);
            let moved = runs.is_some_and(|a| a > 0) && !other;
            let on_top = moved && effects::is_position(attribute);
            if on_top {
                before[at] = Some(shifted(under, current(&offset)));
            } else {
                still |= moved && !values.contains_key(&amount);
            }
            found.push((unit, attribute, at, on_top));
        }

        // The same sums as the engine does.
        let mut masters = Holding::default();
        masters.set(self.editor.show().engine_masters());
        for (id, &level) in &look.masters {
            masters.set_level(id, level);
        }
        masters.reach(names, |unit, name| {
            let profile = self.editor.profile(unit);
            profile.and_then(|p| p.transition(name)) == Some(Transition::Snap)
        });
        let grand = (look.master, look.blackout);
        for values in [&mut all, &mut before] {
            masters.hold(values, defaults);
            masters.darken(values, (defaults, renderer.dimmers()), grand);
        }
        for (unit, attribute, at, on_top) in found {
            let Some(mut value) = all[at] else {
                continue;
            };
            // Masters may have filled `before` at other places too.
            let under = before[at].filter(|_| on_top);
            if let Some((under, sent)) = under.zip(output.get(unit, attribute)) {
                let moved = i32::from(value) + i32::from(sent) - i32::from(under);
                value = moved.clamp(0, i32::from(u16::MAX)) as u16;
            }
            out.entry(unit).or_default().insert(attribute, value);
        }
        Ok((out, still))
    }

    /// Number of the current cue in the list that is worked with.
    pub fn cue(&self) -> Option<String> {
        let id = self.current_cue(0).ok()??;
        self.cues().number(&id).ok().map(str::to_string)
    }

    /// Id of the current cue in the list that is worked with. It can be one that
    /// was deleted.
    fn current_cue(&self, now_us: i64) -> Result<Option<String>, String> {
        Ok(match &self.link {
            Link::Here(stage) => stage.current_cue(self.editor.list()).map(str::to_string),
            // A list that the engine has not been told of has none.
            Link::There(_) => playing(&self.look(now_us)?, self.editor.list())
                .ok()
                .and_then(|list| list.current.clone()),
        })
    }

    /// How it goes, with this list first.
    fn status(&self, first: u64, now_us: i64) -> Result<String, String> {
        // The engine may not know the lists of a trial.
        if self.dry {
            return Ok(String::new());
        }
        let look = self.look(now_us)?;
        let lists = &self.editor.show().lists;
        let describe = |number: u64| {
            let (list, now) = (&lists[&number], playing(&look, number)?);
            let mut out = match lists.len() {
                1 => String::new(),
                _ => editor::list_name(list) + ": ",
            };
            match &now.current {
                Some(id) => {
                    let cue = list.cues.number(id).unwrap_or(id);
                    out += &format!("cue {cue}");
                    if let Ok(Some(name)) = list.cues.name(id) {
                        out += &format!(" {name}");
                    }
                }
                None => out += "no cue",
            }
            if now.level < u16::MAX {
                out += &format!(" at {}%", master(now.level));
            }
            Ok::<String, String>(out)
        };
        let mut out = describe(first)?;
        if look.paused {
            out.push_str(", paused");
        } else if look.fading {
            out.push_str(", fading");
        }
        if let Some(left) = playing(&look, first)?.follow_left_us {
            out.push_str(&format!(", next cue in {:.1} s", left as f64 / 1e6));
        }
        for list in &look.lists {
            if list.number != first && list.current.is_some() {
                out.push_str(&format!(" | {}", describe(list.number)?));
            }
        }
        let first = self.editor.units().values().next();
        if let Some(first) = first {
            out.push_str(&format!(" | {first}:"));
        }
        let first = first.cloned().unwrap_or_default();
        let Answer::Unit { values, moving } = self.link.ask(Ask::Unit(first), now_us)? else {
            return Err(ODD.into());
        };
        for (attribute, v) in values {
            let percent = f64::from(v) * 100.0 / 65535.0;
            out.push_str(&format!(" {attribute} {percent:.0}%"));
        }
        if moving > 0 {
            out.push_str(&format!(" | effects on {moving} units"));
        }
        if look.freeze {
            out.push_str(&format!(" | {FREEZE}"));
        }
        if let Some(dark) = dark(look.blackout, look.master) {
            out.push_str(&format!(" | {dark}"));
        }
        for (name, n) in &look.plugins {
            out.push_str(&format!(" | plugin {name}: {n} values over the cues"));
        }
        let all = self.editor.over_cues().len();
        let passed = look.passed.len().min(all);
        if all > passed {
            let values = all - passed;
            out.push_str(&format!(" | programmer: {values} values override the cues"));
        }
        if passed > 0 {
            out.push_str(&format!(" | cues have taken {passed} values set by hand"));
        }
        Ok(out)
    }
}

/// `NAME on`, `NAME off`, `NAME remove`, or `NAME` and what it may do.
fn order(words: &str) -> Result<Order, String> {
    let mut words = words.split_whitespace();
    let name = words.next().ok_or(PLUGIN)?.to_lowercase();
    if !plugins::is_name(&name) {
        return Err("a plugin name has at most 32 letters a to z, digits, - and _".into());
    }
    let words: Vec<&str> = words.collect();
    Ok(match words[..] {
        ["on"] => Order::On(name),
        ["off"] => Order::Off(name),
        ["remove"] => Order::Remove(name),
        _ => Order::Let(name, plugins::rights(words).ok_or(PLUGIN)?),
    })
}

/// A cue of a list, and what it changes, for the feature sheets.
struct CueChange<'a> {
    number: u64,
    cues: &'a CueList,
    mix: &'a Mix,
    before: lumora_engine::cues::State,
    then: lumora_engine::cues::State,
}

impl<'a> CueChange<'a> {
    /// None if the cue is gone.
    fn of(number: u64, (cues, mix): &'a (CueList, Mix), id: &str) -> Option<Result<Self, String>> {
        let order = cues.order();
        let index = order.iter().position(|c| c == id)?;
        let states = || {
            let before = match index {
                0 => lumora_engine::cues::State::new(),
                _ => cues.state_at(&order[index - 1])?,
            };
            let then = cues.step(&before, id)?;
            Ok::<_, lumora_engine::cues::Error>((before, then))
        };
        Some(states().map_err(text).map(|(before, then)| CueChange {
            number,
            cues,
            mix,
            before,
            then,
        }))
    }
}

/// What the feature sheets say of one value, but for the value itself.
///
/// The status is that of the first row that fits. It is never null.
///
/// | status      | when |
/// |-------------|------|
/// | `hand`      | the programmer changes what the lamp does: the value, its offset, or an effect that it starts, changes or stops. Live sheet only. |
/// | `up`        | the cue made the level, the value with its offset, higher. Or it left the level and made the effect bigger. |
/// | `down`      | the same, lower or smaller. |
/// | `unchanged` | all else: also another speed or shape only, which does count in `changed`, and a value that nothing holds. |
///
/// On the live sheet the cue is that of the list that was changed last, by a
/// cue that was started or one that lets go. Where that list mixes, as with
/// add, or has let go, `up` and `down` of the level are the way its last fade
/// took the lamp. If that fade took it nowhere, they are those of its cue, and
/// turned round for a list that subtracts:
///
/// | list         | cue          | status      |
/// |--------------|--------------|-------------|
/// | adds         | higher       | `up`        |
/// | adds         | lower, gone  | `down`      |
/// | highest      | takes over   | the lamp    |
/// | subtracts    | higher       | `down`      |
/// | lets go      |              | the lamp    |
///
/// An effect is bigger by its amount, and at the same amount by how far it
/// goes. A cue that lets a value go has changed it. A list that is released has
/// no cue on stage any more.
///
/// A preset is named only if what decides the value has it from that preset,
/// the lamp is at it, and no offset or effect moves it.
struct Told {
    before: u16,
    then: u16,
    changed: bool,
    status: &'static str,
    source: Option<Value>,
}

/// What a cue does to one value.
#[derive(Clone, Copy)]
struct Change {
    before: u16,
    then: u16,
    changed: bool,
    level: std::cmp::Ordering,
    size: std::cmp::Ordering,
}

fn word(way: std::cmp::Ordering) -> &'static str {
    match way {
        std::cmp::Ordering::Less => "down",
        std::cmp::Ordering::Equal => "unchanged",
        std::cmp::Ordering::Greater => "up",
    }
}

/// The values of the effect on an attribute that are in `of`.
fn effect_of<'a, V>(
    of: &'a BTreeMap<Key, V>,
    (unit, attribute): &'a Key,
) -> impl Iterator<Item = (Param, &'a V)> {
    let from = (unit.clone(), format!("{attribute}."));
    let all = of.range(from.clone()..);
    let all = all.take_while(move |(k, _)| k.0 == from.0 && k.1.starts_with(&from.1));
    all.filter_map(move |(k, v)| {
        let (of, param) = effects::split(&k.1)?;
        (of == attribute && param != Param::Offset).then_some((param, v))
    })
}

/// One value of the feature sheets.
struct Spot<'a> {
    names: &'a BTreeMap<String, Value>,
    rules: &'a BTreeMap<String, String>,
    key: Key,
    default: u16,
}

/// What a cue leaves of an attribute.
struct Left {
    base: u16,
    offset: i32,
    /// The values of its effect, if one runs.
    effect: Vec<(Param, u16)>,
    amount: u16,
}

impl Left {
    fn level(&self) -> u16 {
        (i32::from(self.base) + self.offset).clamp(0, i32::from(u16::MAX)) as u16
    }

    /// How big its effect is: the amount, then how far it goes. On pan and
    /// tilt that is from the value underneath, else from the level to where it
    /// goes.
    fn size(&self, position: bool) -> (u16, u32) {
        let goals = self.effect.iter().filter(|(p, _)| p.is_goal());
        let far = goals.map(|&(_, to)| match position {
            true => effects::offset_of(to).unsigned_abs(),
            false => u32::from(to.abs_diff(self.level())),
        });
        (self.amount, far.max().unwrap_or(0))
    }
}

impl Spot<'_> {
    fn param(&self, param: Param) -> Key {
        (self.key.0.clone(), param.of(&self.key.1))
    }

    fn left(&self, state: &lumora_engine::cues::State) -> Left {
        let base = state.get(&self.key).map_or(self.default, |v| v.0);
        let offset = state.get(&self.param(Param::Offset));
        let offset = offset.map_or(0, |v| effects::offset_of(v.0));
        let effect = effect_of(state, &self.key);
        let mut effect: Vec<(Param, u16)> = effect.map(|(p, v)| (p, v.0)).collect();
        let amount = effect.iter().find(|(p, _)| *p == Param::Amount);
        let amount = amount.map_or(0, |(_, v)| *v);
        if amount == 0 {
            effect.clear();
        }
        Left {
            base,
            offset,
            effect,
            amount,
        }
    }

    fn source(&self, link: Option<String>) -> Option<Value> {
        crate::families::feature_source(self.names, self.rules, &link?)
    }

    fn change(&self, stage: &CueChange) -> Change {
        let was = self.left(&stage.before);
        let is = self.left(&stage.then);
        let position = effects::is_position(&self.key.1);
        let (before, then) = (was.level(), is.level());
        Change {
            before,
            then,
            changed: then != before || was.effect != is.effect,
            level: then.cmp(&before),
            size: is.size(position).cmp(&was.size(position)),
        }
    }

    /// The preset that the cue of a stage has the value from, and the value.
    fn linked(&self, stage: &CueChange) -> Option<(String, u16)> {
        let (value, cue) = stage.then.get(&self.key)?;
        Some((stage.cues.link_in(cue, &self.key)?, *value))
    }

    /// What a cue leaves, for the sheet of that cue.
    fn told(&self, stage: &CueChange) -> Told {
        let change = self.change(stage);
        let is = self.left(&stage.then);
        let link = self.linked(stage);
        let link = link.filter(|_| is.offset == 0 && is.amount == 0);
        Told {
            before: change.before,
            then: change.then,
            changed: change.changed,
            status: word(change.level.then(change.size)),
            source: self.source(link.map(|(preset, _)| preset)),
        }
    }

    /// The same for the output. The engine says what decides the value, its
    /// offset and its effect.
    fn won(
        &self,
        stages: &[CueChange],
        selected: Option<&CueChange>,
        (holders, by_hand): (&Holders, &BTreeMap<Key, ByHand>),
        output: u16,
    ) -> Told {
        let base = holders.get(&self.key);
        let offset = holders.get(&self.param(Param::Offset));
        let amount = holders.get(&self.param(Param::Amount));
        let shifted = offset.is_some_and(|h| h.value != NO_OFFSET);
        let runs = amount.is_some_and(|h| h.value > 0);
        let stage_of = |number: Option<u64>| {
            let number = number?;
            stages.iter().find(|s| s.number == number)
        };

        let link = match base {
            Some(h) if h.list.is_none() => {
                let hand = by_hand.get(&self.key);
                hand.and_then(|h| Some((h.preset.clone()?, h.value)))
            }
            held => stage_of(held.and_then(|h| h.shows)).and_then(|s| self.linked(s)),
        };
        let link = link.filter(|(_, value)| !shifted && !runs && *value == output);
        let source = self.source(link.map(|(preset, _)| preset));

        let programmer = |held: Option<&Holder>| held.is_some_and(|h| h.list.is_none());
        let cued = |has: fn(&Left) -> bool| stages.iter().any(|s| has(&self.left(&s.then)));
        let hand = programmer(base)
            || programmer(offset) && (shifted || cued(|l| l.offset != 0))
            || effect_of(holders, &self.key).any(|(_, h)| programmer(Some(h)))
                && (runs || cued(|l| l.amount > 0));

        // The level is that of the list of the value, or of the one of its
        // offset, whichever was changed last, and the size that of the list of
        // the effect.
        let of = |held: Option<&Holder>| {
            let held = held?;
            let stage = stage_of(held.list)?;
            let mut change = self.change(stage);
            // Where a list mixes or has let go, the engine says which way the
            // lamp went. Without that, one that subtracts takes it the other
            // way than its cue.
            if let Some(went) = held.went {
                change.level = went.cmp(&0);
            } else if *stage.mix == Mix::Subtract && Mix::is_for(&self.key.1) {
                change.level = change.level.reverse();
            }
            Some(change)
        };
        let moved = |c: &Change| c.level.is_ne();
        // One that nothing has any more was let go by a cue, though its
        // effect or offset may go on.
        let let_go = || {
            let gone = |s: &&CueChange| {
                s.before.contains_key(&self.key) && !s.then.contains_key(&self.key)
            };
            stages.iter().find(gone).map(|s| self.change(s))
        };
        let value = match base {
            Some(_) => of(base),
            None => let_go(),
        };
        let level = [base, offset]
            .into_iter()
            .filter_map(|h| Some((h?.at, of(h)?)));
        let level = level.filter(|(_, c)| moved(c)).max_by_key(|(at, _)| *at);
        let level = level.map(|(_, c)| c).or(value.filter(moved));
        let effect = of(amount);
        let mut decides = level.or(effect.filter(|c| c.changed)).or(value);
        let mut way = level.map_or(effect.map(|c| c.size), |c| Some(c.level));
        // Nothing holds it: a cue that let it go has changed it.
        if [base, offset, amount].iter().all(Option::is_none) {
            let mut all = stages.iter().map(|s| self.change(s));
            decides = all.find(|c| c.changed);
            way = decides.map(|c| c.level.then(c.size));
        }
        let status = match hand {
            true => "hand",
            false => word(way.unwrap_or(std::cmp::Ordering::Equal)),
        };
        // Where no cue of a list holds it, what the cue on stage does.
        let told = decides.or_else(|| selected.map(|s| self.change(s)));
        Told {
            before: told.map_or(self.default, |c| c.before),
            then: told.map_or(self.default, |c| c.then),
            changed: told.is_some_and(|c| c.changed),
            status,
            source,
        }
    }
}

/// What decides each value, see [`Playback::holders`].
type Holders = BTreeMap<Key, Holder>;

/// What the programmer that wins somewhere has there.
struct ByHand {
    value: u16,
    preset: Option<String>,
}

fn playing(look: &Look, list: u64) -> Result<&ListLook, String> {
    let found = look.lists.iter().find(|l| l.number == list);
    found.ok_or_else(|| ODD.into())
}

fn percent(level: &str) -> Option<u16> {
    let level = level.strip_suffix('%').unwrap_or(level).replace(',', ".");
    let level = level.parse::<f64>().ok();
    let level = level.filter(|l| (0.0..=100.0).contains(l));
    level.map(|l| (l * 655.35).round() as u16)
}

const FREEZE: &str = "freeze is on, no cue takes what is set by hand";
const NO_FREEZE: &str = "freeze is off, a cue takes what it sets from the programmer";

fn freeze(rest: &str) -> Result<Do, String> {
    match rest {
        "" => Ok(Do::Freeze(None)),
        "on" | "off" => Ok(Do::Freeze(Some(rest == "on"))),
        _ => Err(actions::wrong_use("freeze")),
    }
}

fn darken(word: &str, rest: &str) -> Option<Result<Do, String>> {
    Some(match (word, rest) {
        ("blackout", "") => Ok(Do::Blackout(None)),
        ("blackout", "on" | "off") => Ok(Do::Blackout(Some(rest == "on"))),
        ("blackout", _) => Err("blackout, blackout on or blackout off".into()),
        ("master", level) => {
            let level = percent(level).map(Do::Master);
            level.ok_or("master goes from 0 to 100".into())
        }
        _ => return None,
    })
}

/// In percent, with one decimal.
fn master(level: u16) -> f64 {
    (f64::from(level) / 65.535).round() / 10.0
}

/// What holds the light down, if anything does.
fn dark(blackout: bool, level: u16) -> Option<String> {
    match (blackout, level) {
        (true, _) => Some("BLACKOUT, all dimmers are at 0".into()),
        (_, u16::MAX) => None,
        _ => Some(format!("master at {}%", master(level))),
    }
}

/// Rotate a cell in fixture space, then translate it, as in MVR export.
pub fn cell_world(at: show::Place, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let (s, c) = at.rx.to_radians().sin_cos();
    let (y, z) = (c * y - s * z, s * y + c * z);
    let (s, c) = at.ry.to_radians().sin_cos();
    let (x, z) = (c * x + s * z, c * z - s * x);
    let (s, c) = at.rz.to_radians().sin_cos();
    [at.x + c * x - s * y, at.y + s * x + c * y, at.z + z]
}

/// The show that was opened, its revision and a list.
type SheetAt = (u64, u64, u64);

/// Makes a sheet from copies, see [`Runner::group_sheet_job`].
pub type SheetJob = Box<dyn FnOnce() -> Result<Value, String> + Send>;

/// What the Group Sheet needs of the show and the patch.
struct SheetCopy {
    /// Only what the sheet reads.
    show: Show,
    rig: RigCopy,
}

/// Show authored group recipes instead of confusing their compiled fixture
/// values with the group reference. No mutation or re-resolution here.
fn group_rows(
    copy: &SheetCopy,
    list: u64,
    page: usize,
    number: u64,
    hand: Option<&Hand>,
) -> Result<Value, String> {
    let show = &copy.show;
    let cues = &show.lists.get(&list).ok_or("the list is gone")?.cues;
    let recipes = &show.group_recipes;
    let mut rows = Vec::new();
    let mut total = 0;
    let start = page.checked_mul(track::MOST).ok_or("page too large")?;
    let end = start.saturating_add(track::MOST);
    let mut last_compiled: Option<(String, lumora_engine::cues::State)> = None;
    let mut push = |cue: Option<&str>, id: &str, shield: bool, restore: Option<&str>| {
        let Some(rule) = recipes.rules.get(id) else {
            return;
        };
        let Some(group) = show.groups.get(&rule.group) else {
            return;
        };
        let at = total;
        total += 1;
        if at < start || at >= end {
            return;
        }
        let members: Vec<_> = group
            .holds
            .iter()
            .filter_map(|id| copy.rig.number(id))
            .collect();
        let source_id = if shield { restore } else { Some(id) };
        let intent = source_id
            .and_then(|id| recipes.rules.get(id))
            .map(|r| &r.value);
        // Inspect the authoritative compiled state at this cue. Do not
        // synthesize member output or flatten a recipe into fixtures.
        if let Some(c) = cue {
            if last_compiled.as_ref().is_none_or(|(old, _)| old != c) {
                last_compiled = cues.state_at(c).ok().map(|state| (c.into(), state));
            }
        }
        let compiled = cue.and_then(|c| {
            last_compiled
                .as_ref()
                .filter(|(old, _)| old == c)
                .map(|(_, state)| state)
        });
        let mut covered = BTreeSet::new();
        let mut fixed = BTreeSet::new();
        let mut overlap = BTreeSet::new();
        let mut missing = BTreeSet::new();
        for member in &group.holds {
            let (unit, cell) =
                cells::from_id(member).map_or((member.as_str(), None), |(u, c)| (u, Some(c)));
            let Some(profile) = copy.rig.profile(unit) else {
                continue;
            };
            let whole = rig::takes(profile, &rule.attribute);
            let places: Vec<_> = if cell.is_none() && !whole {
                copy.rig.cells(unit).iter().copied().map(Some).collect()
            } else {
                vec![cell]
            };
            let mut supported = false;
            for cell in places {
                let actual = cells::of(&rule.attribute, cell);
                if !rig::takes(profile, &actual) {
                    continue;
                }
                supported = true;
                let key = (unit.to_owned(), actual);
                let link = if let Some(compiled) = compiled {
                    compiled.get(&key).map(|(_, c)| cues.link_in(c, &key))
                } else {
                    hand.and_then(|h| h.values.get(&key))
                        .map(|e| e.preset.clone())
                };
                let number = copy
                    .rig
                    .number(&cells::id(unit, cell))
                    .unwrap_or_else(|| member.clone());
                match link {
                    Some(Some(ref active))
                        if source_id.is_some_and(|id| recipes.same_target(id, active)) =>
                    {
                        covered.insert(number);
                    }
                    Some(Some(ref active)) if recipes.rules.contains_key(active) => {
                        overlap.insert(number);
                    }
                    Some(_) => {
                        fixed.insert(number);
                    }
                    None => {
                        missing.insert(number);
                    }
                }
            }
            if !supported {
                missing.insert(copy.rig.number(member).unwrap_or_else(|| member.clone()));
            }
        }
        rows.push(json!({
                "id": id, "cue": cue.and_then(|c|cues.number(c).ok()), "group_id": rule.group,
                "group": group.about.number, "name": group.about.name,
                "members": members, "attribute": rule.attribute, "intent": intent,
                "source": source_id.map(|id| track::source(show, &(String::new(), rule.attribute.clone()), id)),
                "covered":covered,"fixed":fixed,"overlap":overlap,"missing":missing,
                "shield": shield,
            }));
    };
    for id in hand.into_iter().flat_map(|h| &h.recipes) {
        push(None, id, false, None);
    }
    for cue in cues.order() {
        let data = recipes.cue_data(list, &cue);
        for id in data.ids {
            push(Some(&cue), &id, false, None);
        }
        for (id, shield) in data.shields {
            push(Some(&cue), &id, true, shield.restore.as_deref());
        }
    }
    Ok(
        json!({"rows": rows, "more":total.saturating_sub(end),"total":total,"page":page,"page_size":track::MOST,"programmer": number}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::Users;

    /// After a command that failed, the engine is told the whole show again.
    #[test]
    fn done_and_cancel_in_a_whole_edit() {
        let home = std::env::temp_dir().join(format!("lumora-whole-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        for (done, expected) in [(true, 90), (false, 50)] {
            let _ = std::fs::remove_file(home.join("users.json"));
            let (users, _) = Users::open(&home);
            for words in ["add Kim change", "add Designer look"] {
                let order = crate::users::order(words).unwrap().unwrap();
                users.order(order).unwrap();
            }
            let mut r = Runner::load(
                include_str!("../../rigs/iforte-ltx-24/patch.json"),
                include_str!("../../rigs/iforte-ltx-24/fixtures.json"),
                include_str!("../../profiles/robe-iforte-ltx-mode-1.json"),
                "[]",
                0,
            )
            .unwrap();
            r.set_users(users);
            let run = |r: &mut Runner, user: &str, right, line: &str| {
                let lines = [line.to_string()];
                r.work_as(user, "192.168.1.20", right, None, &lines)
                    .unwrap();
            };
            for line in ["Fixture 1", "cyan 50", "Store Cue 1", "clear", "cyan 10"] {
                run(&mut r, "Kim", Right::Change, line);
            }
            let line = "Fixture 1 Color Delegate To Designer Please";
            run(&mut r, "Kim", Right::Change, line);
            let id = r.editor.delegations().active.keys().next().unwrap().clone();
            let line = format!("delegate set {id} cyan 90");
            run(&mut r, "Designer", Right::Look, &line);
            run(&mut r, "Kim", Right::Change, "g");
            r.sent = Sent::default();
            let line = format!("delegate {} {id}", if done { "done" } else { "cancel" });
            run(&mut r, "Designer", Right::Look, &line);
            let view = r.view(0).unwrap();
            let cyan = view["units"][0]["levels"]["cyan"].as_u64().unwrap();
            assert_eq!((cyan * 100 + 32767) / 65535, expected, "done: {done}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}
