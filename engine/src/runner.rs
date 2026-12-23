//! Drives a [`Playback`] from text commands and sends its frames.
//!
//! The caller supplies the time and decides when to call [`Runner::tick`], so
//! everything here can be tested without a clock. Without an [`Output`] it is a
//! dry run: frames are rendered and nothing is sent.

use std::collections::BTreeMap;
use std::fmt::Display;

use crate::cues::CueList;
use crate::fade::Curve;
use crate::output::{self, Output};
use crate::patch::Patch;
use crate::playback::{FadeSettings, Playback};
use crate::profile::{Frame, Profile, Renderer, FRAME_SIZE};

pub const HELP: &str =
    "Enter or g: go | b: back | c NUMBER: go to cue | p: pause or resume | r: release | s: status | q: quit";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    Quit,
}

pub struct Runner {
    playback: Playback,
    cues: CueList,
    frames: Vec<Frame>,
    output: Option<Output>,
    fade: FadeSettings,
    first_fixture: String,
}

fn text(e: impl Display) -> String {
    e.to_string()
}

impl Runner {
    /// Load a rig where every fixture uses the same profile. Every cue is
    /// tried first, so a cue that cannot play is found here and not in a show.
    pub fn load(patch: &str, profile: &str, cues: &str, fade_us: i64) -> Result<Runner, String> {
        let patch = Patch::loads(patch).map_err(|e| format!("patch: {e}"))?;
        let profile = Profile::loads(profile).map_err(|e| format!("profile: {e}"))?;
        let cues = CueList::loads(cues).map_err(|e| format!("cues: {e}"))?;
        let entries = patch.entries();
        let first_fixture = entries.first().ok_or("patch: no fixtures")?.fixture.clone();
        let profiles: BTreeMap<String, Profile> = entries
            .into_iter()
            .map(|e| (e.fixture, profile.clone()))
            .collect();
        let playback = || {
            Renderer::new(&patch, &profiles)
                .map(Playback::new)
                .map_err(|e| format!("patch: {e}"))
        };
        let fade = FadeSettings {
            delay_us: 0,
            up_us: fade_us,
            down_us: fade_us,
            curve: Curve::Linear,
        };
        if fade_us < 0 {
            return Err("fade time must not be negative".into());
        }
        let order = cues.order();
        if order.is_empty() {
            return Err("cues: the list is empty".into());
        }
        let mut trial = playback()?;
        for id in &order {
            trial
                .goto(&cues, id, 0, fade)
                .map_err(|e| format!("cue {}: {e}", cues.number(id).unwrap_or(id)))?;
        }
        let playback = playback()?;
        let frames = vec![[0; FRAME_SIZE]; playback.renderer().universes().len()];
        Ok(Runner {
            playback,
            cues,
            frames,
            output: None,
            fade,
            first_fixture,
        })
    }

    pub fn universes(&self) -> Vec<i64> {
        let all = self.playback.renderer().universes().iter();
        // Out of range becomes 0, which the output rejects.
        all.map(|&u| i64::try_from(u).unwrap_or(0)).collect()
    }

    /// Send frames through `output` from now on. It must be enabled.
    pub fn attach(&mut self, output: Output) {
        self.output = Some(output);
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// Run one command line. A failed command changes nothing.
    pub fn command(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let (p, cues, fade) = (&mut self.playback, &self.cues, self.fade);
        match (word, rest.trim()) {
            ("" | "g", "") => p.go(cues, now_us, fade).map_err(text)?,
            ("b", "") => p.back(cues, now_us, fade).map_err(text)?,
            ("r", "") => p.release(now_us, fade).map_err(text)?,
            ("p", "") if p.is_paused() => p.resume(now_us).map_err(text)?,
            ("p", "") => p.pause(now_us).map_err(text)?,
            ("c", number) if !number.is_empty() => {
                let id = cues
                    .order()
                    .into_iter()
                    .find(|id| cues.number(id) == Ok(number))
                    .ok_or_else(|| format!("no cue {number}"))?;
                p.goto(cues, &id, now_us, fade).map_err(text)?
            }
            ("s", "") => {}
            ("q", "") => return Ok(Reply::Quit),
            _ => return Err(format!("unknown command. {HELP}")),
        }
        self.status(now_us).map(Reply::Text)
    }

    fn status(&self, now_us: i64) -> Result<String, String> {
        let s = self.playback.status(now_us).map_err(text)?;
        let mut out = match &s.current {
            Some(id) => format!("cue {}", self.cues.number(id).unwrap_or(id)),
            None => "no cue".to_string(),
        };
        if s.paused {
            out.push_str(", paused");
        } else if s.fading {
            out.push_str(", fading");
        }
        out.push_str(&format!(" | {}:", self.first_fixture));
        for ((fixture, attribute), v) in self.playback.values_at(now_us).map_err(text)? {
            if fixture == self.first_fixture {
                let percent = f64::from(v) * 100.0 / 65535.0;
                out.push_str(&format!(" {attribute} {percent:.0}%"));
            }
        }
        Ok(out)
    }

    /// Render the frames for `now_us` and send them, if there is an output.
    /// If rendering fails, the previous frames are sent again.
    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        let rendered = self.playback.render_into(now_us, &mut self.frames);
        let universes = self.universes();
        let failed = match &mut self.output {
            None => Vec::new(),
            Some(out) => {
                let frames: Vec<(i64, &[u8])> = universes
                    .into_iter()
                    .zip(self.frames.iter().map(|f| f.as_slice()))
                    .collect();
                out.send_all(&frames)
            }
        };
        rendered.map_err(text)?;
        report(failed)
    }

    /// End the sACN streams. Does nothing in a dry run.
    pub fn stop(&mut self) -> Result<(), String> {
        report(self.output.as_mut().map(Output::stop).unwrap_or_default())
    }
}

fn report(failed: Vec<(i64, output::Error)>) -> Result<(), String> {
    if failed.is_empty() {
        return Ok(());
    }
    let parts: Vec<String> = failed
        .iter()
        .map(|(u, e)| format!("universe {u}: {e}"))
        .collect();
    Err(parts.join("; "))
}
