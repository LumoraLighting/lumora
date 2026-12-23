//! Drives a [`Playback`] from text commands and sends its frames.
//!
//! The caller supplies the time and decides when to call [`Runner::tick`], so
//! everything here can be tested without a clock. Without an [`Output`] it is a
//! dry run: frames are rendered and nothing is sent.
//!
//! A cue uses its own timing, or the default fade when it has none. A cue with
//! a follow time starts the next cue by itself, exactly that long after its own
//! start however often `tick` is called. Pausing holds that time too. After
//! `b` nothing follows until the next `g` or `c`, so going back stays there.
//!
//! Editing commands go to the [`Editor`]. Programmer values show at once, and
//! so does an edit that changes the current cue.

use std::collections::BTreeMap;
use std::fmt::Display;

use crate::cues::{self, CueList};
use crate::editor::{self, Editor};
use crate::fade::Curve;
use crate::fixtures::FixtureRegistry;
use crate::link::unregistered_fixtures;
use crate::output::{self, Output};
use crate::patch::Patch;
use crate::playback::{self, FadeSettings, Playback};
use crate::profile::{Frame, Profile, Renderer, Transition, FRAME_SIZE};
use crate::show::Show;

pub const HELP: &str =
    "Enter or g: go | b: back | c NUMBER: go to cue | p: pause or resume | r: release | s: status | save [FILE] | q: quit | help: editing commands";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    /// Save [`Runner::show`], to this file if one is given, and call
    /// [`Runner::saved`] when that worked.
    Save(Option<String>),
    Quit,
}

pub struct Runner {
    playback: Playback,
    editor: Editor,
    /// The show as last loaded or saved.
    saved: Show,
    frames: Vec<Frame>,
    output: Option<Output>,
    /// For release, and for cues without their own timing.
    fade: FadeSettings,
    /// Whether the current cue may start the next one by itself.
    follow: bool,
    first_fixture: String,
}

fn text(e: impl Display) -> String {
    e.to_string()
}

impl Runner {
    /// Load a rig where every fixture uses the same profile. Every cue is
    /// tried first, so a cue that cannot play is found here and not in a show.
    pub fn load(
        patch: &str,
        fixtures: &str,
        profile: &str,
        show: &str,
        fade_us: i64,
    ) -> Result<Runner, String> {
        let patch = Patch::loads(patch).map_err(|e| format!("patch: {e}"))?;
        let profile = Profile::loads(profile).map_err(|e| format!("profile: {e}"))?;
        let show = Show::loads(show)?;
        let cues = &show.cues;
        let registry = FixtureRegistry::loads(fixtures).map_err(|e| format!("fixtures: {e}"))?;
        if let Some(id) = unregistered_fixtures(&patch, &registry).first() {
            return Err(format!("fixtures: {id} has no number"));
        }
        let settable: Vec<String> = profile
            .attributes()
            .into_iter()
            .filter(|a| a.transition != Transition::Locked)
            .map(|a| a.name)
            .collect();
        for (name, preset) in &show.presets {
            if let Some(a) = preset.keys().find(|a| !settable.contains(a)) {
                return Err(format!("preset {name}: {a} cannot be set"));
            }
        }
        let entries = patch.entries();
        let units = entries
            .iter()
            .filter_map(|e| Some((registry.number(&e.fixture)?, e.fixture.clone())))
            .collect();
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
        let mut trial = playback()?;
        for id in &cues.order() {
            trial
                .goto(cues, id, 0, fade)
                .map_err(|e| format!("cue {}: {e}", cues.number(id).unwrap_or(id)))?;
        }
        let playback = playback()?;
        let frames = vec![[0; FRAME_SIZE]; playback.renderer().universes().len()];
        Ok(Runner {
            playback,
            saved: show.clone(),
            editor: Editor::new(units, settable, show),
            frames,
            output: None,
            fade,
            follow: false,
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

    fn cues(&self) -> &CueList {
        self.editor.cues()
    }

    /// The show as text, for saving.
    pub fn show(&self) -> String {
        self.editor.show().dumps()
    }

    pub fn saved(&mut self) {
        self.saved = self.editor.show().clone();
    }

    pub fn is_saved(&self) -> bool {
        self.saved == *self.editor.show()
    }

    /// Run one command line. A failed command changes nothing.
    pub fn command(&mut self, line: &str, now_us: i64) -> Result<Reply, String> {
        self.advance(now_us)?;
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match (word, rest.trim()) {
            ("" | "g", "") => {
                let id = self.playback.next_cue(self.cues()).map_err(text)?;
                self.start(&id, now_us, true)?;
            }
            ("b", "") => {
                let id = self.playback.previous_cue(self.cues()).map_err(text)?;
                self.start(&id, now_us, false)?;
            }
            ("c", number) if !number.is_empty() => {
                let found = self.cues().find_number(number).map_err(text)?;
                let id = found.ok_or_else(|| format!("no cue {number}"))?;
                self.start(&id, now_us, true)?;
            }
            ("r", "") => self.playback.release(now_us, self.fade).map_err(text)?,
            ("p", "") if self.playback.is_paused() => self.playback.resume(now_us).map_err(text)?,
            ("p", "") => self.playback.pause(now_us).map_err(text)?,
            ("s", "") => {}
            ("save", "") => return Ok(Reply::Save(None)),
            ("save", file) => return Ok(Reply::Save(Some(file.to_string()))),
            ("help", "") => return Ok(Reply::Text(format!("{HELP}\n{}", editor::HELP))),
            ("q", "") if !self.is_saved() => {
                return Err("the show is not saved. Use save, or q! to quit without saving".into())
            }
            ("q" | "q!", "") => return Ok(Reply::Quit),
            (_, rest) => {
                return match self.editor.command(word, rest) {
                    Some(result) => {
                        let reply = result?;
                        self.show_edits(now_us)?;
                        Ok(Reply::Text(reply))
                    }
                    None => Err(format!("unknown command. {HELP}")),
                }
            }
        }
        self.status(now_us).map(Reply::Text)
    }

    /// Bring playback up to date with the editor.
    fn show_edits(&mut self, now_us: i64) -> Result<(), String> {
        self.playback.clear_programmer(None, None);
        for ((unit, attribute), v) in self.editor.programmer() {
            self.playback
                .set_programmer(unit, attribute, i64::from(v))
                .map_err(text)?;
        }
        match self.playback.refresh(self.editor.cues(), now_us) {
            // Undo removed the current cue: its look stays until the next one.
            Err(playback::Error::Cues(cues::Error::UnknownCue)) => Ok(()),
            other => other.map_err(text),
        }
    }

    fn start(&mut self, id: &str, now_us: i64, follow: bool) -> Result<(), String> {
        let fade = self.cues().timing(id).map_err(text)?.unwrap_or(self.fade);
        self.playback
            .goto(self.editor.cues(), id, now_us, fade)
            .map_err(text)?;
        self.follow = follow;
        Ok(())
    }

    /// The next cue and the time until it starts by itself (negative if that
    /// time has passed).
    fn following(&self, now_us: i64) -> Result<Option<(String, i64)>, String> {
        let elapsed = self.playback.cue_elapsed_us(now_us).map_err(text)?;
        let (Some(id), Some(elapsed), true) = (self.playback.current_cue(), elapsed, self.follow)
        else {
            return Ok(None);
        };
        // Undo can remove the current cue; then nothing follows it.
        let follow = self.cues().follow_us(id).unwrap_or(None);
        // The last cue has nothing to follow it.
        let next = self.playback.next_cue(self.cues()).ok();
        Ok(next.zip(follow.map(|f| f - elapsed)))
    }

    /// Start the cues that were due by `now_us`, each at its exact time.
    fn advance(&mut self, now_us: i64) -> Result<(), String> {
        while !self.playback.is_paused() {
            match self.following(now_us)? {
                Some((next, left)) if left <= 0 => self.start(&next, now_us + left, true)?,
                _ => break,
            }
        }
        Ok(())
    }

    /// Number of the current cue.
    pub fn cue(&self) -> Option<&str> {
        let id = self.playback.current_cue()?;
        self.cues().number(id).ok()
    }

    fn status(&self, now_us: i64) -> Result<String, String> {
        let s = self.playback.status(now_us).map_err(text)?;
        let mut out = match &s.current {
            Some(id) => format!("cue {}", self.cues().number(id).unwrap_or(id)),
            None => "no cue".to_string(),
        };
        if s.paused {
            out.push_str(", paused");
        } else if s.fading {
            out.push_str(", fading");
        }
        if let Some((_, left)) = self.following(now_us)? {
            out.push_str(&format!(", next cue in {:.1} s", left as f64 / 1e6));
        }
        out.push_str(&format!(" | {}:", self.first_fixture));
        for ((fixture, attribute), v) in self.playback.values_at(now_us).map_err(text)? {
            if fixture == self.first_fixture {
                let percent = f64::from(v) * 100.0 / 65535.0;
                out.push_str(&format!(" {attribute} {percent:.0}%"));
            }
        }
        let values = self.editor.programmer().len();
        if values > 0 {
            out.push_str(&format!(" | programmer: {values} values override the cues"));
        }
        Ok(out)
    }

    /// Render the frames for `now_us` and send them, if there is an output.
    /// If rendering fails, the previous frames are sent again.
    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        let advanced = self.advance(now_us);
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
        advanced?;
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
