//! What hardware controls do: MIDI and OSC inputs, each with a fader or a
//! button. The show keeps them as [`crate::show::Show::controls`]. Also what
//! waits of MIDI, see [`Waiting`].
//!
//! An input is written in one way only, so that it cannot be mapped twice:
//!
//! - `cc:CHANNEL:NUMBER` and `note:CHANNEL:NUMBER`: MIDI control change and
//!   note. Channels are 1 to 16, as they are usually counted, and numbers 0 to
//!   127. Both are decimal, without a sign or leading zeros.
//! - `osc:/path`: the address as it is received, from `/`, at most 100
//!   printable ASCII characters without spaces. Capital and small letters
//!   differ.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use lumora_engine::effects::VARIABLES;

use crate::clock::{Clock, Reading};
use crate::keys::{self, Line};
use crate::midi::{Event, Events, Message, What, MAX_INPUTS, MAX_NAME, MAX_QUEUE, MAX_TIMES_EACH};

/// The most controls in a show.
pub const MAX_CONTROLS: usize = 500;
/// The most characters in the path of an OSC input.
pub const MAX_PATH: usize = 100;
/// The most characters in the id of a named master.
const MAX_ID: usize = 100;

/// What a fader is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fader {
    /// The number of the variable, which it has for good.
    Variable(u16),
    /// The grand master.
    Master,
    /// The id of a named master.
    Named(String),
    /// The id of the cue list, its key in [`crate::show::Show::lists`]. Not its
    /// number, which can be changed.
    List(u64),
}

/// What an input does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Control {
    Fader(Fader),
    /// The things in the commands are kept by id, as for a key.
    Button {
        press: Line,
        /// When it is let go.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release: Option<Line>,
    },
}

/// By the input.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Controls(pub BTreeMap<String, Control>);

impl Controls {
    /// Whether they can be kept. A control for something that is not in the
    /// show is no fault, as it can be deleted after the control was set.
    pub fn check(&self) -> Result<(), String> {
        if self.0.len() > MAX_CONTROLS {
            return Err(format!("a show has at most {MAX_CONTROLS} controls"));
        }
        for (input, control) in &self.0 {
            check_input(input)?;
            let wrong = |why: &str| Err(format!("{input} {why}"));
            match control {
                Control::Fader(Fader::Variable(n)) if !(1..=VARIABLES).contains(n) => {
                    return wrong("is for a variable that no show can have");
                }
                Control::Fader(Fader::Named(id))
                    if id.is_empty()
                        || id.chars().count() > MAX_ID
                        || id.chars().any(char::is_control) =>
                {
                    return wrong("has a wrong id of a master");
                }
                Control::Fader(Fader::List(0)) => {
                    return wrong("is wrong: cue lists have ids from 1")
                }
                Control::Button { press, release } => {
                    let mut lines = [Some(press), release.as_ref()].into_iter().flatten();
                    if !lines.all(keys::fits) {
                        return wrong("has a command that is empty or too long");
                    }
                }
                Control::Fader(_) => {}
            }
        }
        Ok(())
    }
}

/// Whether this is an input, written in the one way that it can be.
pub fn check_input(input: &str) -> Result<(), String> {
    let right = match input.split_once(':') {
        Some(("cc" | "note", rest)) => rest
            .split_once(':')
            .is_some_and(|(channel, number)| whole(channel, 1, 16) && whole(number, 0, 127)),
        Some(("osc", path)) => {
            path.len() > 1
                && path.len() <= MAX_PATH
                && path.starts_with('/')
                && path.bytes().all(|b| b.is_ascii_graphic())
        }
        _ => false,
    };
    match right {
        true => Ok(()),
        false => Err(format!(
            "{input:?} is not an input. It is cc:CHANNEL:NUMBER or note:CHANNEL:NUMBER, with channels 1 to 16 and numbers 0 to 127, or osc:/path"
        )),
    }
}

/// A number from `least` to `most`, written without anything more.
fn whole(text: &str, least: u8, most: u8) -> bool {
    let number = text.parse::<u8>().ok();
    number.is_some_and(|n| (least..=most).contains(&n) && n.to_string() == text)
}

/// Whether these can be kept as the chosen MIDI inputs, see
/// [`crate::show::Show::midi`].
pub fn check_midi(chosen: &BTreeSet<String>) -> Result<(), String> {
    if chosen.len() > MAX_INPUTS {
        return Err(format!("a show uses at most {MAX_INPUTS} MIDI inputs"));
    }
    // With the number of one that has the same name as others.
    let most = MAX_NAME + " (64)".len();
    let wrong = |name: &&String| {
        name.is_empty() || name.chars().count() > most || name.chars().any(char::is_control)
    };
    match chosen.iter().find(wrong) {
        Some(name) => Err(format!("{name:?} is not the name of a MIDI input")),
        None => Ok(()),
    }
}

/// What a MIDI input did to one of its controls, see
/// [`crate::runner::Runner::midi`].
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// The [`crate::midi::Input::label`] of the input.
    pub from: Arc<str>,
    /// Such as `cc:1:7`.
    pub input: String,
    /// From 0 to 1. Nothing if the input was closed while it held this.
    pub value: Option<f64>,
}

impl Moved {
    /// Nothing for what is about time.
    pub fn new(event: &Event) -> Option<Moved> {
        let (message, sent) = match event.what {
            What::Sent(message) => (message, true),
            What::LetGo(message) => (message, false),
            What::Timecode(_) | What::ShowControl(_) => return None,
        };
        let value = match message {
            Message::NoteOn { velocity, .. } => velocity,
            Message::ControlChange { value, .. } => value,
            _ => 0,
        };
        Some(Moved {
            from: event.input.clone(),
            input: message.input()?,
            value: sent.then_some(f64::from(value) / 127.0),
        })
    }
}

/// What MIDI inputs did and is not done yet. Of what is not a button, only the
/// latest value waits. Of a button, each press and release does, in turn. What
/// is about time goes to a [`Clock`] at once, with the time at which it came,
/// so that nothing of it waits or is left out here.
#[derive(Default)]
pub struct Waiting {
    moves: VecDeque<Moved>,
    /// The inputs that are buttons.
    buttons: BTreeSet<String>,
    clock: Clock,
    /// Timecode that was read, at most [`MAX_TIMES_EACH`] of each input.
    times: VecDeque<Event>,
    show_control: VecDeque<Event>,
}

impl Waiting {
    /// See [`crate::runner::Runner::midi_buttons`].
    pub fn set_buttons(&mut self, buttons: BTreeSet<String>) {
        self.buttons = buttons;
    }

    /// Read the clock of this input, see [`Clock::follow`]. `lost` says that it
    /// is not there.
    pub fn follow_clock(&mut self, input: Option<&str>, lost: bool) {
        self.clock.follow(input);
        if lost {
            self.clock.forget();
        }
    }

    /// See [`Clock::take`].
    pub fn take_clock(&mut self) -> Option<Reading> {
        self.clock.take()
    }

    /// The timecode that was read, in the order in which it came.
    pub fn take_times(&mut self) -> VecDeque<Event> {
        std::mem::take(&mut self.times)
    }

    pub fn take_show_control(&mut self) -> Option<Event> {
        self.show_control.pop_front()
    }

    pub fn push(&mut self, event: &Event) {
        if let What::ShowControl(_) = event.what {
            if self.show_control.len() < 32 {
                self.show_control.push_back(event.clone());
            }
            return;
        }
        if let What::Timecode(_) = event.what {
            let of = |e: &&Event| e.input == event.input;
            if self.times.iter().filter(of).count() >= MAX_TIMES_EACH {
                let oldest = self.times.iter().position(|e| of(&e));
                oldest.and_then(|at| self.times.remove(at));
            }
            self.times.push_back(event.clone());
            return;
        }
        if let What::Sent(message) = event.what {
            if message.input().is_none() {
                if self.clock.input() == Some(&*event.input) {
                    self.clock.hear(message, event.at);
                }
                return;
            }
        }
        let Some(new) = Moved::new(event) else {
            return;
        };
        let button = self.buttons.contains(&new.input);
        let last = self.moves.iter_mut().rev().find(|m| m.input == new.input);
        if let (Some(value), Some(last)) = (new.value, last) {
            // A button goes on to the next only when it goes to the other side.
            let same = |old: f64| last.from == new.from && (old >= 0.5) == (value >= 0.5);
            if last.value.is_some_and(|old| !button || same(old)) {
                *last = new;
                return;
            }
        }
        self.moves.push_back(new);
    }

    pub fn take(&mut self) -> Option<Moved> {
        self.moves.pop_front()
    }

    pub fn len(&self) -> usize {
        self.moves.len()
    }

    /// Whether there is nothing to take.
    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
            && self.times.is_empty()
            && self.show_control.is_empty()
            && !self.clock.is_ready()
    }

    /// Forget what waits, but not that something was let go, as when another
    /// show is opened.
    pub fn clear(&mut self) {
        self.times.clear();
        self.show_control.clear();
        self.moves.retain_mut(|m| {
            let release = m.value.is_none_or(|v| v < 0.5);
            m.value = None;
            release
        });
    }
}

fn lock(waiting: &Mutex<Waiting>) -> MutexGuard<'_, Waiting> {
    waiting.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How soon the thread of [`Feed`] notices that it is to stop.
const NOTICE: Duration = Duration::from_millis(20);

/// A thread that takes what MIDI inputs send into [`Waiting`], until this is
/// dropped.
pub struct Feed {
    waiting: Arc<Mutex<Waiting>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Feed {
    /// `wake` is called from the thread when something waits and nothing did.
    pub fn start(events: Events, wake: impl Fn() + Send + 'static) -> Result<Feed, String> {
        let waiting: Arc<Mutex<Waiting>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (into, stopped) = (waiting.clone(), stop.clone());
        let feed = move || {
            while !stopped.load(Ordering::SeqCst) {
                // The rest stays in the queue of the inputs, which is bounded.
                if lock(&into).len() >= MAX_QUEUE {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                let asked = Instant::now();
                let Some(event) = events.recv_timeout(NOTICE) else {
                    // At once if nothing can send any more.
                    std::thread::sleep(NOTICE.saturating_sub(asked.elapsed()));
                    continue;
                };
                let mut waiting = lock(&into);
                let was_empty = waiting.is_empty();
                waiting.push(&event);
                if was_empty && !waiting.is_empty() {
                    wake();
                }
            }
        };
        let thread = std::thread::Builder::new().name("midi feed".into());
        let thread = thread.spawn(feed).map_err(|e| format!("midi: {e}"))?;
        Ok(Feed {
            waiting,
            stop,
            thread: Some(thread),
        })
    }

    /// What waits.
    pub fn waiting(&self) -> MutexGuard<'_, Waiting> {
        lock(&self.waiting)
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
