//! What hardware controls do: MIDI and OSC inputs, each with a fader or a
//! button. The show keeps them as [`crate::show::Show::controls`].
//!
//! An input is written in one way only, so that it cannot be mapped twice:
//!
//! - `cc:CHANNEL:NUMBER` and `note:CHANNEL:NUMBER`: MIDI control change and
//!   note. Channels are 1 to 16, as they are usually counted, and numbers 0 to
//!   127. Both are decimal, without a sign or leading zeros.
//! - `osc:/path`: the address as it is received, from `/`, at most 100
//!   printable ASCII characters without spaces. Capital and small letters
//!   differ.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use lumora_engine::effects::VARIABLES;

use crate::keys::{self, Line};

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
