//! Operator words. Translate a line into the desk's existing actions, before
//! the runner checks rights and changes anything.

use lumora_engine::profile::Profile;
use lumora_engine::rig;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

/// A name that another desk has for something that a command of this one
/// does: the name, the desk, and the command. For the page and `help`.
pub const OTHER_NAMES: &[(&str, &str, &str)] = &[
    ("Chan", "ETC Eos", "Fixture UNITS"),
    ("Channel", "grandMA", "Fixture UNITS"),
    ("Record", "ETC Eos", "Store"),
    ("Enter", "ETC Eos", "Please"),
    ("Oops", "grandMA", "Undo"),
    ("Previous", "grandMA", "Last"),
    ("Label", "ETC Eos", "name"),
    ("Go", "ETC Eos", "g [LIST]"),
    ("Go+", "grandMA", "g [LIST]"),
    ("Go-", "grandMA", "b [LIST]"),
    ("Back", "ETC Eos", "b [LIST]"),
    ("Goto", "grandMA", "c CUE [LIST]"),
    ("Go To Cue", "ETC Eos", "c CUE [LIST]"),
    ("Pause", "grandMA", "p"),
    ("Off", "grandMA", "r [LIST]"),
    ("Cue Only", "ETC Eos", "only"),
    ("IP", "ETC Eos", "Intensity Palette NUMBER"),
    ("FP", "ETC Eos", "Position Palette NUMBER"),
    ("CP", "ETC Eos", "Color Palette NUMBER"),
    ("BP", "ETC Eos", "Beam Palette NUMBER"),
    ("At +", "ETC Eos", "dimmer by AMOUNT"),
    ("At -", "ETC Eos", "dimmer by -AMOUNT"),
    ("+%", "ETC Eos", "dimmer by 10"),
    ("-%", "ETC Eos", "dimmer by -10"),
];

fn wrong(word: &str) -> String {
    format!("wrong use of {word}")
}

fn number(word: &str) -> bool {
    word.parse::<u64>().is_ok()
}

fn object_number(word: &str) -> bool {
    crate::objects::Number::parse(word).is_ok()
}

fn decimal(word: &str, max: f64) -> bool {
    !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && word.parse::<f64>().is_ok_and(|n| (0.0..=max).contains(&n))
}

fn unit(word: &str) -> bool {
    let mut parts = word.split('.');
    parts.next().is_some_and(number) && parts.next().is_none_or(number) && parts.next().is_none()
}

fn value_word(word: &str) -> bool {
    matches!(
        word,
        "at" | "intensity"
            | "color"
            | "position"
            | "beam"
            | "preset"
            | "palette"
            | "effect"
            | "full"
            | "out"
    )
}

/// `+%` and `-%`, which are values without a word before them.
fn step_word(word: &str) -> bool {
    matches!(word, "+%" | "-%")
}

/// The first word of a name that only other desks have.
fn other_first_word(word: &str) -> bool {
    OTHER_NAMES.iter().any(|(name, ..)| {
        !matches!(*name, "Enter" | "Cue Only" | "At +" | "At -")
            && name
                .split(' ')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case(word))
    })
}

/// The lines that are a command of the desk under another name, and are not
/// part of the operator language. What follows keeps its letters, as it can be
/// a name.
fn other_command(original: &[&str]) -> Result<Option<String>, String> {
    let lower: Vec<String> = original.iter().map(|w| w.to_ascii_lowercase()).collect();
    let words: Vec<&str> = lower.iter().map(String::as_str).collect();
    let with = |command: &str, rest: &[&str]| {
        let mut all = vec![command];
        all.extend(rest);
        Ok(Some(all.join(" ")))
    };
    let cue = |at: usize| match words.get(at) {
        Some(n) if decimal(n, f64::MAX) => with("c", &original[at..]),
        _ => Err(wrong(words[0])),
    };
    match words.as_slice() {
        // `Copy Cue 5 To 12`. In small letters it is the command itself.
        ["copy", "cue", ..] if lower != original => Ok(Some(lower.join(" "))),
        ["go", "to", "cue", ..] => cue(3),
        ["goto", "cue", ..] => cue(2),
        ["goto", ..] => cue(1),
        ["go" | "go+", ..] => with("g", &original[1..]),
        ["go-" | "back", ..] => with("b", &original[1..]),
        ["pause"] => with("p", &[]),
        ["pause", ..] => Err(wrong("pause")),
        ["off", "all"] => with("r", &["all"]),
        ["off", ..] => with("r", &original[1..]),
        ["oops", rest @ ..] => with("undo", rest),
        ["label"] => Err(wrong("label")),
        ["label", kind @ ("cue" | "list" | "group" | "preset" | "macro" | "master" | "effect" | "target"
        | "snapshot"), ..] => {
            let mut rest = vec![*kind];
            rest.extend(&original[2..]);
            with("name", &rest)
        }
        ["label", ..] => with("name", &original[1..]),
        _ => Ok(None),
    }
}

/// A line with the operator words of other desks as those of this one. Words
/// that can be a name stay as they are.
pub(crate) fn renamed(original: &[&str]) -> Vec<String> {
    let lower: Vec<String> = original.iter().map(|w| w.to_ascii_lowercase()).collect();
    let words: Vec<&str> = lower.iter().map(String::as_str).collect();
    let mut out: Vec<String> = original.iter().map(|w| w.to_string()).collect();
    let Some(&first) = words.first() else {
        return out;
    };
    // A group followed by anything else is the save command, with a name.
    let group = first == "group"
        && words.get(1).is_some_and(|n| number(n))
        && words.get(2).is_some_and(|w| {
            value_word(w) || matches!(*w, "plus" | "+" | "minus" | "thru" | "-" | "reference")
        });
    let chosen = matches!(first, "fixture" | "chan" | "channel") || group;
    let values = chosen
        || value_word(first)
        || step_word(first)
        || matches!(first, "ip" | "fp" | "cp" | "bp");
    // A preset or effect line can end in a name.
    let values = values && !matches!(first, "preset" | "effect");
    // After `delegate` comes the name of who gets it.
    let end = words
        .iter()
        .position(|w| *w == "delegate")
        .unwrap_or(words.len());
    for at in 0..end {
        let new = match words[at] {
            "record" if at == 0 && !matches!(words[1..], [] | ["off"]) => "store",
            "previous" if at == 0 => "last",
            "chan" | "channel"
                if at == 0 || chosen && matches!(words[at - 1], "plus" | "+" | "minus") =>
            {
                "fixture"
            }
            short @ ("ip" | "fp" | "cp" | "bp")
                if words.get(at + 1).is_some_and(|n| object_number(n))
                    && (values || at == 1 && matches!(first, "store" | "record")) =>
            {
                match short {
                    "ip" => "palette intensity",
                    "fp" => "palette position",
                    "cp" => "palette color",
                    _ => "palette beam",
                }
            }
            _ => continue,
        };
        out[at] = new.into();
    }
    // `Cue Only` is `only`, where a cue is stored.
    if matches!(first, "store" | "record")
        && words
            .get(1)
            .is_some_and(|w| *w == "cue" || decimal(w, f64::MAX))
    {
        if let Some(at) = (2..words.len()).find(|&at| words[at..].starts_with(&["cue", "only"])) {
            out.remove(at);
        }
    }
    // A short palette name is two words.
    out.iter()
        .flat_map(|w| w.split(' '))
        .map(String::from)
        .collect()
}

/// Whether `Enter` at the end of this line is `Please`. Not where the line
/// with it already means something, such as a name.
fn entered(original: &[&str]) -> bool {
    let Some((last, before)) = original.split_last() else {
        return false;
    };
    if !last.eq_ignore_ascii_case("enter") {
        return false;
    }
    let lower: Vec<String> = before.iter().map(|w| w.to_ascii_lowercase()).collect();
    match lower.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => true,
        [first, ..] if other_first_word(first) => true,
        ["clear" | "undo" | "update", ..] => true,
        ["store", cue, ..] if decimal(cue, f64::MAX) => true,
        ["effect", which, ..] if lower.len() == 2 && (number(which) || which == "off") => true,
        [first, ..] => match operator(original, false) {
            // Refused with the word, so it cannot have been meant as anything.
            Err(_) => true,
            // A plain command is in small letters. Written otherwise, such as
            // `Group 5 Enter`, it was refused, and saves no name.
            Ok(None) => matches!(first, "group" | "preset" | "effect") && before[0] != first,
            Ok(Some(_)) => false,
        },
    }
}

/// The names of other desks that a lamp type of this desk has an attribute of.
/// A line that sets such an attribute stays what it was. The clones share what
/// they know, so that it is the same after undo.
#[derive(Debug, Clone, Default)]
pub struct Taken(Arc<Mutex<BTreeSet<String>>>);

impl PartialEq for Taken {
    /// It is of the lamp types, not of the show that is compared.
    fn eq(&self, _: &Taken) -> bool {
        true
    }
}

impl Taken {
    pub fn add(&self, profile: &Profile) {
        let names = OTHER_NAMES
            .iter()
            .filter_map(|(name, ..)| name.split(' ').next())
            .map(str::to_ascii_lowercase)
            .filter(|name| other_first_word(name) && rig::reaches(profile, name));
        let mut taken = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        taken.extend(names);
    }

    /// Whether these words set such an attribute. It is in small letters, and
    /// has more after it than `Please`.
    fn sets(&self, words: &[&str]) -> bool {
        let taken = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        words.first().is_some_and(|w| taken.contains(*w))
            && words.get(1).is_some_and(|w| !is_end(w))
    }
}

fn is_end(word: &str) -> bool {
    word.eq_ignore_ascii_case("please") || word.eq_ignore_ascii_case("enter")
}

fn level(word: &str) -> Result<&str, String> {
    match word {
        "full" => Ok("100"),
        "out" => Ok("0"),
        n if decimal(n, 100.0) => Ok(n),
        _ => Err(wrong(word)),
    }
}

/// Selection syntax, preserving the order of the ranges and group references.
/// Minus is evaluated against the actual patched units, not an expanded
/// numeric interval (which could be enormous or contain unpatched numbers).
fn selection(words: &[&str]) -> Result<String, String> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut need = true;
    while let Some(&word) = words.get(at) {
        match word {
            "fixture" if need => {}
            "group" if need => {
                let n = words
                    .get(at + 1)
                    .filter(|n| number(n))
                    .ok_or_else(|| wrong(word))?;
                out.push("group");
                out.push(*n);
                at += 1;
                need = false;
            }
            "plus" | "+" | "minus" if !need => {
                out.push(if word == "minus" { "minus" } else { "plus" });
                need = true;
            }
            "thru" | "-" if !need => {
                if !out.last().is_some_and(|n| unit(n))
                    || !words.get(at + 1).is_some_and(|n| unit(n))
                {
                    return Err(wrong(word));
                }
                out.push("thru");
                need = true;
            }
            n if unit(n) => {
                out.push(n);
                need = false;
            }
            n if n.split_once('-').is_some_and(|(a, b)| unit(a) && unit(b)) => {
                out.push(n);
                need = false;
            }
            "all" | "none" if out.is_empty() && words.len() == at + 1 => {
                out.push(word);
                need = false;
            }
            _ => return Err(wrong(word)),
        }
        at += 1;
    }
    if need || out.is_empty() {
        return Err(wrong(words.last().copied().unwrap_or("fixture")));
    }
    Ok(format!("f {}", out.join(" ")))
}

/// A line that belongs to the operator language returns canonical actions.
/// Existing names and free text are not lowercased. Numeric Group/Preset are
/// the intentionally changed forms: Store Group/Preset saves them instead.
pub fn translate(line: &str) -> Result<Option<Vec<String>>, String> {
    translate_beside(line, &Taken::default())
}

/// [`translate`] on a desk with these attributes.
pub fn translate_beside(line: &str, taken: &Taken) -> Result<Option<Vec<String>>, String> {
    let original: Vec<&str> = line.split_whitespace().collect();
    if taken.sets(&original) {
        let end = original.len() - usize::from(original.last().is_some_and(|w| is_end(w)));
        return Ok((end < original.len()).then(|| vec![original[..end].join(" ")]));
    }
    let please = original
        .last()
        .is_some_and(|w| w.eq_ignore_ascii_case("please"))
        || entered(&original);
    let end = original.len() - usize::from(please);
    let original = &original[..end];
    if let Some(command) = other_command(original)? {
        return Ok(Some(vec![command]));
    }
    let renamed = renamed(original);
    let words: Vec<&str> = renamed.iter().map(String::as_str).collect();
    let found = operator(&words, please)?;
    if words == original {
        return Ok(found);
    }
    // A plain command under a new name, such as `Record 5`.
    Ok(found.or_else(|| Some(vec![words.join(" ").to_ascii_lowercase()])))
}

/// [`translate`] for the words of this desk, without `Please`.
fn operator(original: &[&str], please: bool) -> Result<Option<Vec<String>>, String> {
    if original.is_empty() {
        return if please {
            Err(wrong("Please"))
        } else {
            Ok(None)
        };
    }
    let lower: Vec<String> = original.iter().map(|w| w.to_ascii_lowercase()).collect();
    let words: Vec<&str> = lower.iter().map(String::as_str).collect();
    let first = words[0];
    let mut commands = Vec::new();
    match words.as_slice() {
        ["fixture" | "group", ..] if words.contains(&"delegate") => {
            let at = words
                .iter()
                .position(|w| *w == "delegate")
                .ok_or_else(|| wrong("delegate"))?;
            if at < 3 {
                return Err(wrong("delegate"));
            }
            let family = crate::palettes::Family::parse(words[at - 1])?;
            let choose = match &words[..at - 1] {
                ["group", n, "reference"] if number(n) => format!("f-reference {n}"),
                chosen => selection(chosen)?,
            };
            let recipient = match &words[at + 1..] {
                [] => String::new(),
                ["to", rest @ ..] if !rest.is_empty() => {
                    format!(" to {}", original[at + 2..].join(" "))
                }
                _ => return Err(wrong("delegate")),
            };
            commands.push(choose);
            commands.push(format!("delegate request {}{recipient}", family.word()));
        }
        ["store", "palette", family, n, ..] => {
            crate::palettes::Family::parse(family)?;
            if !object_number(n) {
                return Err(wrong(n));
            }
            commands.push(format!("palette-save {family} {}", original[3..].join(" ")));
        }
        ["store", "preset", n, family]
            if object_number(n) && crate::palettes::Family::parse(family).is_ok() =>
        {
            commands.push(format!("preset-save-part {family} {n}"));
        }
        ["palette", family, n, "mode", mode] => {
            crate::palettes::Family::parse(family)?;
            if !object_number(n) {
                return Err(wrong(n));
            }
            crate::palettes::ApplyMode::parse(mode)?;
            commands.push(format!("palette-mode {family} {n} {mode}"));
        }
        ["store", kind @ ("group" | "preset"), ..] => {
            if words.len() < 3 {
                return Err(wrong(kind));
            }
            commands.push(format!("{kind}-save {}", original[2..].join(" ")));
        }
        ["store", "cue", cue, rest @ ..] | ["cue", cue, rest @ ..] => {
            if !decimal(cue, f64::MAX) {
                return Err(wrong(cue));
            }
            let storing = first == "store";
            let mut fade = None;
            let mut delay = None;
            let mut scope = "";
            let mut tail = rest;
            while let Some((&word, after)) = tail.split_first() {
                match word {
                    "fade" | "delay" => {
                        let (&n, after) = after.split_first().ok_or_else(|| wrong(word))?;
                        if !decimal(n, 86_400.0) {
                            return Err(wrong(n));
                        }
                        let place = if word == "fade" {
                            &mut fade
                        } else {
                            &mut delay
                        };
                        if place.replace(n).is_some() {
                            return Err(wrong(word));
                        }
                        tail = after;
                    }
                    "only" | "track" if storing && scope.is_empty() => {
                        scope = word;
                        tail = after;
                    }
                    _ => return Err(wrong(word)),
                }
            }
            if storing {
                commands.push(format!("store {cue} {scope}").trim_end().to_string());
            }
            if let Some(n) = fade {
                commands.push(format!("time {cue} {n}"));
            }
            if let Some(n) = delay {
                commands.push(format!("time {cue} delay {n}"));
            }
            if commands.is_empty() {
                return Err(wrong(first));
            }
        }
        ["store", "cue"] | ["cue"] => return Err(wrong(first)),
        ["next"] | ["last"] => commands.push(format!("f {first}")),
        ["next" | "last", ..] => return Err(wrong(first)),
        ["update" | "clear" | "undo"] if first != original[0] || please => {
            commands.push(first.to_string());
        }
        ["home" | "sneak" | "highlight" | "remdim", ..]
        | ["select", "last" | "active"]
        | ["select", "all", "of", "them"]
            if words != original || please =>
        {
            commands.push(words.join(" "));
        }
        ["group", n, "reference", after @ ..] if number(n) => {
            commands.push(format!("f-reference {n}"));
            values(after, &mut commands)?;
        }
        ["fixture", ..]
        | ["group", _]
        | ["group", _, "plus" | "+" | "minus" | "thru" | "-", ..]
        | ["group", _, "fixture" | "group", ..] => {
            // A plain group NAME is the old save command.
            if first == "group" && !words.get(1).is_some_and(|n| number(n)) {
                return if please {
                    Ok(Some(vec![original.join(" ")]))
                } else {
                    Ok(None)
                };
            }
            let end = words
                .iter()
                .position(|w| value_word(w) || step_word(w))
                .unwrap_or(words.len());
            commands.push(selection(&words[..end])?);
            values(&words[end..], &mut commands)?;
        }
        ["group", n, next, ..] if number(n) && value_word(next) => {
            commands.push(selection(&words[..2])?);
            values(&words[2..], &mut commands)?;
        }
        ["preset", n] if object_number(n) => commands.push(format!("use {n}")),
        ["preset", n, family]
            if object_number(n) && crate::palettes::Family::parse(family).is_ok() =>
        {
            let f = crate::palettes::Family::parse(family)?;
            commands.push(format!(
                "use-part {} {n}",
                match f {
                    crate::palettes::Family::Color => "colour",
                    crate::palettes::Family::Intensity => "dimmer",
                    _ => f.word(),
                }
            ));
        }
        ["preset", ..] => {
            return if please {
                Ok(Some(vec![original.join(" ")]))
            } else {
                Ok(None)
            };
        }
        ["effect", n] if number(n) && first != original[0] => {
            commands.push(format!("effect {n}"));
        }
        ["effect", ..] => {
            return if please {
                Ok(Some(vec![original.join(" ")]))
            } else {
                Ok(None)
            };
        }
        [word, ..] if value_word(word) || step_word(word) => values(&words, &mut commands)?,
        _ if please => return Ok(Some(vec![original.join(" ")])),
        _ => return Ok(None),
    }
    Ok(Some(commands))
}

fn values(mut words: &[&str], out: &mut Vec<String>) -> Result<(), String> {
    while let Some((&word, rest)) = words.split_first() {
        match word {
            "palette" => {
                let [family, n, after @ ..] = rest else {
                    return Err(wrong(word));
                };
                let f = crate::palettes::Family::parse(family)?;
                if !object_number(n) {
                    return Err(wrong(n));
                }
                out.push(format!("palette-use {} {n}", f.word()));
                words = after;
            }
            "intensity" | "color" | "position" | "beam" if rest.first() == Some(&"palette") => {
                let ["palette", n, after @ ..] = rest else {
                    return Err(wrong(word));
                };
                if !object_number(n) {
                    return Err(wrong(n));
                }
                out.push(format!("palette-use {word} {n}"));
                words = after;
            }
            "at" if matches!(rest.first(), Some(&("+" | "-"))) => {
                let [sign, n, after @ ..] = rest else {
                    return Err(wrong(word));
                };
                if !decimal(n, 100.0) {
                    return Err(wrong(n));
                }
                let sign = if *sign == "-" { "-" } else { "" };
                out.push(format!("dimmer by {sign}{n}"));
                words = after;
            }
            "+%" | "-%" => {
                let sign = if word == "-%" { "-" } else { "" };
                out.push(format!("dimmer by {sign}10"));
                words = rest;
            }
            "at" | "intensity" => {
                let (&n, after) = rest.split_first().ok_or_else(|| wrong(word))?;
                let n = level(n)?;
                if let ["thru", last, tail @ ..] = after {
                    out.push(format!("dimmer {n} thru {}", level(last)?));
                    words = tail;
                } else {
                    out.push(format!("dimmer {n}"));
                    words = after;
                }
            }
            "full" | "out" => {
                out.push(format!("dimmer {}", level(word)?));
                words = rest;
            }
            "color" | "position" | "beam" | "preset" | "effect" => {
                let (&n, after) = rest.split_first().ok_or_else(|| wrong(word))?;
                if (word == "effect" && !number(n)) || (word != "effect" && !object_number(n)) {
                    return Err(wrong(n));
                }
                if word == "preset" {
                    if let [family, tail @ ..] = after {
                        if let Ok(f) = crate::palettes::Family::parse(family) {
                            // Without a number after the family this is an explicit preset family.
                            if tail.first().is_none_or(|n| !object_number(n)) {
                                let f = match f {
                                    crate::palettes::Family::Color => "colour",
                                    crate::palettes::Family::Intensity => "dimmer",
                                    _ => f.word(),
                                };
                                out.push(format!("use-part {f} {n}"));
                                words = tail;
                                continue;
                            }
                        }
                    }
                }
                let line = match word {
                    "preset" => format!("use {n}"),
                    "effect" => format!("effect {n}"),
                    _ => format!("palette-use {word} {n}"),
                };
                out.push(line);
                words = after;
            }
            _ => return Err(wrong(word)),
        }
    }
    Ok(())
}
