//! Formulas for how the dimmers of a cue list go together with what is under it.
//!
//! A plugin gives the formula, and the engine does the sums. That way no plugin has to
//! answer in time for a frame, and the light stays when the plugin is gone. There are
//! no loops and nothing that fails: dividing by 0 gives 0, and the result is cut off at
//! 0 and 1.
//!
//! `under` is what is under the list and `own` what the list says, both from 0 to 1.
//! `there` is 1 where another list holds the dimmer and 0 where none does, and in
//! between while one fades. There are `+ - * /`, parentheses, numbers, `min(a, b)`,
//! `max(a, b)`, `abs(a)` and `sqrt(a)`.

use serde::{Deserialize, Serialize};

const MOST_LETTERS: usize = 200;
/// Values that can wait for each other.
const DEEP: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Number(f64),
    Under,
    Own,
    There,
    Add,
    Subtract,
    Multiply,
    Divide,
    Min,
    Max,
    Negate,
    Abs,
    Sqrt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Written", into = "Written")]
pub struct Formula {
    id: String,
    name: String,
    text: String,
    /// Values first, and then what is done with them.
    steps: Vec<Step>,
}

/// All its numbers are finite.
impl Eq for Formula {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    id: String,
    name: String,
    formula: String,
}

impl TryFrom<Written> for Formula {
    type Error = String;

    fn try_from(w: Written) -> Result<Formula, String> {
        Formula::new(&w.id, &w.name, &w.formula)
    }
}

impl From<Formula> for Written {
    fn from(f: Formula) -> Written {
        Written {
            id: f.id,
            name: f.name,
            formula: f.text,
        }
    }
}

impl Formula {
    /// `id` is what people choose it by, such as `blends/screen`.
    pub fn new(id: &str, name: &str, text: &str) -> Result<Formula, String> {
        let fits =
            |s: &str| (1..=80).contains(&s.chars().count()) && !s.chars().any(char::is_control);
        if !fits(id) || !fits(name) {
            return Err("a way to mix needs an id and a name of at most 80 letters".into());
        }
        if text.len() > MOST_LETTERS {
            return Err(format!("a formula has at most {MOST_LETTERS} letters"));
        }
        let mut reader = Reader {
            words: words(text)?,
            at: 0,
            deep: 0,
            steps: Vec::new(),
        };
        reader.sum()?;
        if let Some(word) = reader.peek() {
            return Err(format!("{word} is not expected there"));
        }
        let steps = reader.steps;
        let mut waiting = 0;
        for step in &steps {
            match step {
                Step::Number(_) | Step::Under | Step::Own | Step::There => waiting += 1,
                Step::Negate | Step::Abs | Step::Sqrt => {}
                _ => waiting -= 1,
            }
            if waiting > DEEP {
                return Err("the formula has too many parentheses".into());
            }
        }
        Ok(Formula {
            id: id.to_string(),
            name: name.to_string(),
            text: text.to_string(),
            steps,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 65535 is 1.
    pub fn at(&self, under: u16, own: u16, there: u16) -> u16 {
        let full = f64::from(u16::MAX);
        let mut stack = [0.0; DEEP + 1];
        let mut top = 0;
        for step in &self.steps {
            let value = match step {
                Step::Number(n) => *n,
                Step::Under => f64::from(under) / full,
                Step::Own => f64::from(own) / full,
                Step::There => f64::from(there) / full,
                Step::Negate | Step::Abs | Step::Sqrt => {
                    let a: f64 = stack[top];
                    stack[top] = match step {
                        Step::Negate => -a,
                        Step::Abs => a.abs(),
                        _ => a.max(0.0).sqrt(),
                    };
                    continue;
                }
                _ => {
                    let (a, b): (f64, f64) = (stack[top - 1], stack[top]);
                    top -= 1;
                    stack[top] = match step {
                        Step::Add => a + b,
                        Step::Subtract => a - b,
                        Step::Multiply => a * b,
                        Step::Min => a.min(b),
                        Step::Max => a.max(b),
                        _ if b == 0.0 => 0.0,
                        _ => a / b,
                    };
                    continue;
                }
            };
            top += 1;
            stack[top] = value;
        }
        // Not a number becomes 0.
        (stack[top] * full).round() as u16
    }
}

fn words(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let fits = |c: char| match first {
            'a'..='z' => c.is_ascii_lowercase(),
            _ => c.is_ascii_digit() || c == '.',
        };
        let end = match first {
            'a'..='z' | '0'..='9' | '.' => rest.find(|c| !fits(c)).unwrap_or(rest.len()),
            '+' | '-' | '*' | '/' | '(' | ')' | ',' => 1,
            other => return Err(format!("{other} cannot be in a formula")),
        };
        out.push(rest[..end].to_string());
        rest = rest[end..].trim_start();
    }
    Ok(out)
}

struct Reader {
    words: Vec<String>,
    at: usize,
    deep: usize,
    steps: Vec<Step>,
}

impl Reader {
    fn peek(&self) -> Option<&str> {
        self.words.get(self.at).map(String::as_str)
    }

    /// The next word, if it is one of these.
    fn take(&mut self, of: &[&str]) -> Option<String> {
        let word = self.peek().filter(|w| of.contains(w))?.to_string();
        self.at += 1;
        Some(word)
    }

    fn need(&mut self, word: &str) -> Result<(), String> {
        let found = self.take(&[word]);
        found.map(|_| ()).ok_or_else(|| match self.peek() {
            Some(other) => format!("{word} is expected before {other}"),
            None => format!("{word} is missing at the end"),
        })
    }

    fn sum(&mut self) -> Result<(), String> {
        self.product()?;
        while let Some(word) = self.take(&["+", "-"]) {
            self.product()?;
            self.steps.push(match word.as_str() {
                "+" => Step::Add,
                _ => Step::Subtract,
            });
        }
        Ok(())
    }

    fn product(&mut self) -> Result<(), String> {
        self.value()?;
        while let Some(word) = self.take(&["*", "/"]) {
            self.value()?;
            self.steps.push(match word.as_str() {
                "*" => Step::Multiply,
                _ => Step::Divide,
            });
        }
        Ok(())
    }

    fn value(&mut self) -> Result<(), String> {
        let word = self.peek().ok_or("something is missing at the end")?;
        let word = word.to_string();
        self.at += 1;
        // This calls itself.
        self.deep += 1;
        if self.deep > 2 * DEEP {
            return Err("the formula has too many parentheses".into());
        }
        match word.as_str() {
            "under" => self.steps.push(Step::Under),
            "own" => self.steps.push(Step::Own),
            "there" => self.steps.push(Step::There),
            "-" => {
                self.value()?;
                self.steps.push(Step::Negate);
            }
            "(" => {
                self.sum()?;
                self.need(")")?;
            }
            "abs" | "sqrt" => {
                self.need("(")?;
                self.sum()?;
                self.need(")")?;
                self.steps.push(match word.as_str() {
                    "abs" => Step::Abs,
                    _ => Step::Sqrt,
                });
            }
            "min" | "max" => {
                self.need("(")?;
                self.sum()?;
                self.need(",")?;
                self.sum()?;
                self.need(")")?;
                self.steps.push(match word.as_str() {
                    "min" => Step::Min,
                    _ => Step::Max,
                });
            }
            number => {
                let value = number.parse::<f64>().ok().filter(|n| n.is_finite());
                let value = value.ok_or_else(|| {
                    format!("{number} is not known. There are under, own, there, min, max, abs and sqrt")
                })?;
                self.steps.push(Step::Number(value));
            }
        }
        self.deep -= 1;
        Ok(())
    }
}
