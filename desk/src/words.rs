//! Operator words. Translate a line into the desk's existing actions, before
//! the runner checks rights and changes anything.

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
    let original: Vec<&str> = line.split_whitespace().collect();
    let please = original
        .last()
        .is_some_and(|w| w.eq_ignore_ascii_case("please"));
    let end = original.len() - usize::from(please);
    let original = &original[..end];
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
                .position(|w| value_word(w))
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
        [word, ..] if value_word(word) => values(&words, &mut commands)?,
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
