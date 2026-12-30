//! Recording a macro: the commands that are done, from wherever they come. And
//! how long one waits between them.

use std::time::Duration;

use crate::keys::Line;

/// The longest wait, in seconds.
const MAX_WAIT: f64 = 3600.0;

/// How long a macro waits, from what comes after `wait`. `bpm` is the tempo.
pub fn wait(words: &str, bpm: f64) -> Result<Duration, String> {
    let usage = "for example wait 2, wait 0.5 s or wait 4 beats";
    let (number, unit) = words.split_once(' ').unwrap_or((words, "s"));
    let number: f64 = number.parse().map_err(|_| usage)?;
    let seconds = match unit {
        "s" => number,
        "beat" | "beats" => number * 60.0 / bpm,
        _ => return Err(usage.into()),
    };
    // Also what is not a number.
    if !(seconds > 0.0 && seconds <= MAX_WAIT) {
        return Err(format!("a wait is more than 0 and at most {MAX_WAIT} s"));
    }
    Ok(Duration::from_secs_f64(seconds))
}

#[derive(Clone)]
struct Step {
    line: Line,
    /// What stays the same while a value is changed, such as `level 2`.
    shape: Option<String>,
    gesture: Option<u64>,
    /// The undo step that it was, if it was one.
    undo: Option<u64>,
}

#[derive(Clone, Default)]
pub struct Recording {
    steps: Vec<Step>,
    /// Those that Undo took back.
    undone: Vec<Step>,
}

/// These have the value last.
const VALUES: [&str; 11] = [
    "master", "tempo", "speed", "beats", "spread", "circle", "wave", "ramp", "step", "chase",
    "smooth",
];

fn shape(line: &str, sets: bool) -> Option<String> {
    let mut words: Vec<&str> = line.split(' ').collect();
    match words[0] {
        "level" if words.len() > 1 => {
            words.remove(1);
        }
        // Only a tempo is a value that is changed.
        "speedmaster" if words.len() == 3 && words[2].parse::<f64>().is_ok() => {
            words.pop();
        }
        // The speed master is named after the value.
        "beats" if words.contains(&"on") => {
            let at = words.iter().position(|&w| w == "on")?;
            words.remove(at.checked_sub(1)?);
        }
        // Before the axis or the point, the value is not last.
        "spread" if words.iter().any(|&w| w == "along" || w == "from") => {
            let at = words.iter().position(|&w| w == "along" || w == "from")?;
            words.remove(at.checked_sub(1)?);
        }
        // Not a filter of a book named blend, which is typed and has no drag.
        "gel" if words.len() == 3 && words[1] == "blend" && words[2].parse::<f64>().is_ok() => {
            words.pop();
        }
        // Removing is not a level.
        "variable" if words.last() != Some(&"off") => {
            words.pop();
        }
        word if VALUES.contains(&word) => {
            words.pop();
        }
        _ if sets => words.truncate(1),
        // Each takes the place of the selection before.
        // Not a step, which goes by the selection before it.
        "f" if !matches!(words.get(1), Some(&"next" | &"last")) => words.truncate(1),
        _ => return None,
    }
    Some(words.join(" "))
}

impl Recording {
    pub fn lines(&self) -> Vec<Line> {
        self.steps.iter().map(|s| s.line.clone()).collect()
    }

    /// `sets` is whether it sets a value of the units.
    pub fn put(
        &mut self,
        line: &str,
        kept: Line,
        sets: bool,
        gesture: Option<u64>,
        undo: Option<u64>,
    ) {
        if undo.is_some() {
            self.forget_undone();
        }
        let shape = shape(line, sets);
        // A fader that is moved sends many, and only the last counts.
        let same = shape.as_deref().and_then(|shape| {
            let selects = shape == "f";
            let near = |s: &&mut Step| {
                s.shape.is_some() && (selects || (gesture.is_some() && s.gesture == gesture))
            };
            let mut last = self.steps.iter_mut().rev().take_while(near);
            match selects {
                true => last.next().filter(|s| s.shape.as_deref() == Some("f")),
                false => last
                    .take_while(|s| s.shape.as_deref() != Some("f"))
                    .find(|s| s.shape.as_deref() == Some(shape)),
            }
        });
        let step = Step {
            line: kept,
            shape: shape.clone(),
            gesture,
            undo,
        };
        match same {
            Some(old) => *old = step,
            None => self.steps.push(step),
        }
    }

    /// A change was made, so Redo cannot bring back what Undo took.
    pub fn forget_undone(&mut self) {
        self.undone.clear();
    }

    /// Undo went back over this step.
    pub fn undone(&mut self, step: u64) {
        let (gone, stay) = std::mem::take(&mut self.steps)
            .into_iter()
            .partition(|s| s.undo == Some(step));
        self.steps = stay;
        let gone: Vec<Step> = gone;
        self.undone.extend(gone);
    }

    pub fn redone(&mut self, step: u64) {
        let (back, stay) = std::mem::take(&mut self.undone)
            .into_iter()
            .partition(|s| s.undo == Some(step));
        self.undone = stay;
        let back: Vec<Step> = back;
        self.steps.extend(back);
    }
}
