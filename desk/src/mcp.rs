//! The Model Context Protocol, which AI tools use to work with other programs.
//!
//! It is JSON-RPC over HTTP POST: one question, one answer, and nothing is kept
//! between them. See <https://modelcontextprotocol.io>.

use serde_json::{json, Value};

use crate::apps::{Want, MAX_LINES, NOBODY};
use crate::web::is_line;

/// Newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// An answer with more letters is of little use to an AI.
const MAX_ANSWER: usize = 40_000;
const SHORT: usize = 300;

const ABOUT: &str = "Lumora is a lighting desk. What you do with `run` happens at once, on the lights that are on, so be sure what the user wants before you play cues or set values.
Call `actions` first: it lists every command. `look` without a path gives an overview, and with a path more of one part. /show is the whole show file.
To make a cue: `f 1 thru 12` selects units, `dimmer 80` and so on set values, `store 5` stores them in cue 5, `name 5 House`, and `clear` lets go of the values. You have a selection of your own. Values that are set and not cleared are shared with the user and lie over the cues: if `programmer` is not 0 before you begin, ask the user first, as `store` would take them along and `clear` would lose them.
Give all calls for one job the same `task`, so that the user can undo it with one press.";

fn tools() -> Value {
    let text = |about: &str| json!({ "type": "string", "description": about });
    json!([
        {
            "name": "actions",
            "description": "List the commands that you can use with run. Words in capitals are to be filled in, what is in brackets can be left out, and | is between words to choose from.",
            "inputSchema": { "type": "object", "properties": {
                "find": text("Only those with this word"),
            } },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "look",
            "description": "See the show and what happens now. A part that is large comes as an outline, and then ask for less.",
            "inputSchema": { "type": "object", "properties": {
                "path": text("Where to look, such as /lists/0/cues or /show/groups. Lists count from 0. Without it, an overview of everything"),
            } },
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "run",
            "description": "Do commands in order, at once and on the real lights. It stops at the first that fails, and those before it stay done.",
            "inputSchema": { "type": "object", "required": ["commands"], "properties": {
                "commands": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": MAX_LINES,
                              "description": "For example [\"f 1 thru 4\", \"dimmer 80\", \"store 3\"]" },
                "task": text("What the job is, in a few words. Calls after each other with the same task are one undo step"),
            } },
            "annotations": { "readOnlyHint": false, "destructiveHint": true },
        },
    ])
}

fn size(value: &Value) -> String {
    match value {
        Value::Array(all) => format!("a list of {}", all.len()),
        Value::Object(all) => {
            let names: Vec<&str> = all.keys().take(20).map(String::as_str).collect();
            let more = if all.len() > 20 { " and more" } else { "" };
            format!("{} parts: {}{more}", all.len(), names.join(", "))
        }
        other => format!("{} letters", other.to_string().len()),
    }
}

/// What is short as it is, and of the rest how much there is.
fn outline(value: &Value) -> Value {
    let short = |v: &Value| match v.to_string() {
        text if text.len() <= SHORT => v.clone(),
        _ => json!(size(v)),
    };
    match value {
        Value::Object(all) => all.iter().map(|(k, v)| (k.clone(), short(v))).collect(),
        Value::Array(all) => json!({
            "outline": size(value),
            "first": all.first().map(short),
        }),
        other => json!(size(other)),
    }
}

fn call(
    tool: &str,
    with: &Value,
    ask: &dyn Fn(Want) -> Result<Value, String>,
) -> Option<Result<String, String>> {
    let word = |name: &str| with.get(name).and_then(Value::as_str).unwrap_or_default();
    Some(match tool {
        "actions" => ask(Want::Actions).map(|all| {
            let find = word("find").to_lowercase();
            let all = all.as_array().cloned().unwrap_or_default();
            let row = |a: &Value| {
                let get = |k: &str| a[k].as_str().unwrap_or_default().to_string();
                let about = match get("about") {
                    about if about.is_empty() => about,
                    about => format!(" ({about})"),
                };
                format!("{}: {}{about}", get("form"), get("name"))
            };
            let rows = all.iter().map(row);
            let rows: Vec<String> = rows.filter(|r| r.to_lowercase().contains(&find)).collect();
            match rows.is_empty() {
                true => format!("no command has {find}"),
                false => rows.join("\n"),
            }
        }),
        "look" => ask(Want::Look(word("path").to_string())).map(|found| {
            let whole = !["", "/"].contains(&word("path"));
            match found.to_string() {
                text if whole && text.len() <= MAX_ANSWER => text,
                _ => outline(&found).to_string(),
            }
        }),
        "run" => {
            let lines = with.get("commands").and_then(Value::as_array)?.iter();
            let lines = lines.map(|l| Some(l.as_str().filter(|l| is_line(l))?.to_string()));
            let task = Some(word("task")).filter(|t| !t.is_empty());
            let want = Want::Run {
                lines: lines.collect::<Option<_>>()?,
                task: task.map(str::to_string),
            };
            ask(want).and_then(|done| match done["error"].is_null() {
                true => Ok(done.to_string()),
                false => Err(done.to_string()),
            })
        }
        _ => return None,
    })
}

/// The answer to one message, or nothing if it does not want one. `Err` is for
/// a program that is not let in.
pub fn answer(
    message: &Value,
    ask: &dyn Fn(Want) -> Result<Value, String>,
) -> Result<Option<Value>, String> {
    ask(Want::Hello)?;
    let method = message["method"].as_str().unwrap_or_default();
    let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
        return Ok(None);
    };
    let failed = |code: i64, why: &str| {
        let error = json!({ "code": code, "message": why });
        Ok(Some(json!({ "jsonrpc": "2.0", "id": id, "error": error })))
    };
    let with = &message["params"];
    let result = match method {
        "initialize" => {
            let theirs = with["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS.iter().find(|v| **v == theirs);
            json!({
                "protocolVersion": version.unwrap_or(&VERSIONS[0]),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "lumora", "version": env!("CARGO_PKG_VERSION") },
                "instructions": ABOUT,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let tool = with["name"].as_str().unwrap_or_default();
            let Some(done) = call(tool, &with["arguments"], ask) else {
                return failed(-32602, "there is no such tool, or it needs something else");
            };
            if done.as_ref().is_err_and(|e| e == NOBODY) {
                return Err(NOBODY.into());
            }
            let wrong = done.is_err();
            let text = done.unwrap_or_else(|e| e);
            json!({ "content": [{ "type": "text", "text": text }], "isError": wrong })
        }
        "" => return failed(-32600, "this is not a request"),
        _ => return failed(-32601, "Lumora does not have this method"),
    };
    Ok(Some(
        json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    ))
}
