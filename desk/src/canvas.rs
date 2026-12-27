//! The pages of the canvas: what is on them, and where.
//!
//! They are a part of the show, but not of its undo: taking back a change to the
//! light must not move what is on the screen, and the other way round.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::actions;
use crate::keys::{self, Line, Piece};

/// Far enough in every direction, and still exact when it is drawn.
const FAR: i32 = 100_000;
const SMALLEST: i32 = 10;
const MAX_PAGES: usize = 100;
/// On one page.
const MAX_THINGS: usize = 500;
const MAX_TEXT: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// Buttons lead to pages and areas by id, so both can get another name.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub areas: Vec<Area>,
    #[serde(default)]
    pub parts: Vec<Part>,
}

/// A place on a page with a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub id: String,
    pub name: String,
    /// Which of the marking colours, whatever those are. From 1.
    pub colour: u8,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// The page shows one that it does not know as such, and keeps it.
    #[serde(rename = "type")]
    pub kind: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// The cue list it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<u64>,
    /// The page or area that it leads to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// It belongs to its page, but is shown on all pages.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// What was chosen for this copy of a part from a plugin.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub own: Map<String, Value>,
}

/// The kind of part that does what was chosen for it, and when: in `own`, each
/// of these has a list of commands.
const BUTTON: &str = "button";
const WAYS: [&str; 5] = ["press", "let_go", "double", "hold", "shift"];

impl Part {
    pub(crate) fn migrate_family_recalls(
        &mut self,
        migrate: &impl Fn(&mut Line) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.kind != BUTTON {
            return Ok(());
        }
        for way in WAYS {
            if let Some(kept) = self.own.get_mut(way) {
                let mut lines = Vec::<Line>::deserialize(&*kept).map_err(|e| e.to_string())?;
                for line in &mut lines {
                    migrate(line)?;
                }
                *kept = serde_json::to_value(lines).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// The commands of a button.
    pub fn lines(&self) -> Result<Vec<Line>, String> {
        let mut lines = Vec::new();
        for way in WAYS.iter().filter(|_| self.kind == BUTTON) {
            let Some(kept) = self.own.get(*way) else {
                continue;
            };
            let kept = Vec::<Line>::deserialize(kept).map_err(|e| format!("a button: {e}"))?;
            if !kept.iter().all(keys::fits) {
                return Err("what a button does is empty or too long".into());
            }
            lines.extend(kept);
        }
        Ok(lines)
    }
}

/// Whether this is `programmer give` or turns a network off or on. Its words are text, as no thing of the
/// show is named by them.
fn not_kept(line: &Line) -> bool {
    let text = line.iter().map_while(|piece| match piece {
        Piece::Text(text) => Some(text.as_str()),
        _ => None,
    });
    let text = text.collect::<Vec<_>>().join(" ");
    actions::is_give(&text) || actions::is_switch(&text)
}

pub fn check(pages: &[Page]) -> Result<(), String> {
    if pages.len() > MAX_PAGES {
        return Err(format!("there can be {MAX_PAGES} pages"));
    }
    let mut ids = HashSet::new();
    for page in pages {
        let name = &page.name;
        if page.areas.len() + page.parts.len() > MAX_THINGS {
            return Err(format!("page {name} has more than {MAX_THINGS} parts"));
        }
        let areas = page.areas.iter();
        let named = areas.clone().map(|a| (&a.id, &a.name));
        for (id, name) in named.chain([(&page.id, name)]) {
            if name.trim().is_empty() || name.chars().count() > 60 {
                return Err("a page or area needs a name of at most 60 letters".into());
            }
            if id.is_empty() || id.len() > 40 || !ids.insert(id) {
                return Err(format!("{name} needs an id of its own"));
            }
        }
        let boxes = areas.map(|a| (a.x, a.y, a.w, a.h));
        let boxes = boxes.chain(page.parts.iter().map(|p| (p.x, p.y, p.w, p.h)));
        for (x, y, w, h) in boxes {
            let near = |v: i32| (-FAR..=FAR).contains(&v);
            let size = |v: i32| (SMALLEST..=FAR).contains(&v);
            if !(near(x) && near(y) && size(w) && size(h)) {
                return Err(format!("something on page {name} is too far away"));
            }
        }
        for part in &page.parts {
            let text = part.text.iter().chain(&part.to).chain([&part.kind]);
            let own = Value::Object(part.own.clone()).to_string();
            if text.clone().any(|t| t.len() > MAX_TEXT) || own.len() > MAX_TEXT {
                return Err(format!("a text on page {name} is too long"));
            }
            if part.lines()?.iter().any(not_kept) {
                return Err(format!(
                    "a button on page {name}: programmer give is done at once, it cannot be kept for later"
                ));
            }
        }
    }
    Ok(())
}
