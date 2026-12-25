//! The setlist: the songs of the show, in order. The show keeps them as
//! [`crate::show::Show::songs`].

use serde::{Deserialize, Serialize};

use crate::keys::{self, Line};

/// The most songs in a show.
pub const MAX_SONGS: usize = 200;
/// The most letters in the name of a song.
pub const MAX_NAME: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Song {
    pub name: String,
    /// What the song does, if that is set. The things in it are kept by id, as
    /// for a key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Line>,
}

/// Whether a setlist can be kept. A command for something that is not in the
/// show is no fault, as it can be deleted after the command was set.
pub fn check(songs: &[Song]) -> Result<(), String> {
    if songs.len() > MAX_SONGS {
        return Err(format!("a show has at most {MAX_SONGS} songs"));
    }
    for (i, song) in songs.iter().enumerate() {
        let wrong = |why: String| Err(format!("song {} {why}", i + 1));
        let name = &song.name;
        if name.trim().is_empty()
            || name.chars().count() > MAX_NAME
            || name.chars().any(char::is_control)
        {
            return wrong(format!("needs a name of 1 to {MAX_NAME} characters"));
        }
        if song.command.as_ref().is_some_and(|line| !keys::fits(line)) {
            return wrong("has a command that is empty or too long".into());
        }
    }
    Ok(())
}
