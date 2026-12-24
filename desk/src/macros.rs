//! Recording a macro: the commands that are done, from wherever they come.

use crate::keys::Line;

struct Step {
    line: Line,
    /// What stays the same while a value is changed, such as `level 2`.
    shape: Option<String>,
    gesture: Option<u64>,
    /// The undo step that it was, if it was one.
    undo: Option<u64>,
}

#[derive(Default)]
pub struct Recording {
    steps: Vec<Step>,
    /// Those that Undo took back.
    undone: Vec<Step>,
}

/// These have the value last.
const VALUES: [&str; 10] = [
    "master", "tempo", "speed", "beats", "spread", "circle", "wave", "ramp", "step", "chase",
];

fn shape(line: &str, sets: bool) -> Option<String> {
    let mut words: Vec<&str> = line.split(' ').collect();
    match words[0] {
        "level" if words.len() > 1 => {
            words.remove(1);
        }
        word if VALUES.contains(&word) => {
            words.pop();
        }
        _ if sets => words.truncate(1),
        // Each takes the place of the selection before.
        "f" => words.truncate(1),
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
            self.undone.clear();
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
