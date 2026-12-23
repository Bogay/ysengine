//! The tools: what each is for, what it takes and what it gives. The replies have schemas too, so
//! an agent that writes code to call them ("code mode") knows what comes back.

use crate::Place;
use gay_formats::config_keys::nearest;
use serde_json::{Map, Value, json};

/// The most updates one `step` runs.
pub const MAX_TICKS: u64 = 600;

#[derive(Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub about: String,
    /// Changes nothing, in the game or on disk.
    pub looks: bool,
    /// JSON Schemas of its arguments and of its reply.
    pub takes: Value,
    pub gives: Value,
}

/// What every reply has: where the game is and what it said since the last one.
pub(crate) fn reply(more: Value) -> Value {
    let mut props = json!({
        "tick": {"type": "integer", "description": "The game's tick. A restart inside the game sets it to 0."},
        "updates": {"type": "integer", "description": "Updates run in this session, which a recording of it would have."},
        "logs": {"type": "array", "items": {"type": "string"}, "description": "What the game logged since the last reply."},
        "notes": {"type": "array", "items": {"type": "string"}, "description": "The engine's own warnings since the last reply."},
        "error": {"type": "string", "description": "The game stopped on this error. It goes on once its files are fixed, or from a checkpoint."},
        "quit": {"type": "boolean", "description": "The game asked to quit: it gets no more updates until restart or a checkpoint."},
        "reloaded": {"type": "boolean", "description": "The game's files changed and were loaded again, keeping the state."},
        "restarted": {"type": "boolean", "description": "Loading the changed files started the game over: the session's updates and checkpoints are gone."}
    });
    if let (Some(p), Value::Object(m)) = (props.as_object_mut(), more) {
        p.extend(m);
    }
    json!({"type": "object", "properties": props, "required": ["tick", "updates"]})
}

pub(crate) fn takes(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

/// The names of keys of more than one character, as `in.keys` has them. A single character is the
/// key that types it.
const KEYS: &[&str] = &[
    "left", "right", "up", "down", "space", "enter", "escape", "tab", "backspace", "delete", "insert", "home", "end", "pageup", "pagedown", "shift", "ctrl", "alt", "f1", "f2", "f3", "f4", "f5", "f6",
    "f7", "f8", "f9", "f10", "f11", "f12", "mouse-left", "mouse-right", "mouse-middle", "mouse-back", "mouse-forward",
];

/// Is this the name of a key? A gamepad's (`pad-a`) and the wheel's are taken as they are.
pub fn known_key(name: &str) -> Result<(), String> {
    if name.chars().count() == 1 && name.to_lowercase() == name && name != " " || KEYS.contains(&name) || name.starts_with("pad-") || name.starts_with("wheel-") {
        return Ok(());
    }
    let like = match name {
        " " => Some("space"),
        "esc" => Some("escape"),
        "return" => Some("enter"),
        "control" => Some("ctrl"),
        _ if name.chars().count() == 1 => return Err(format!("there is no key \"{name}\"; did you mean \"{}\"?", name.to_lowercase())),
        _ => name.strip_prefix("Arrow").and_then(|k| KEYS.iter().find(|n| k.eq_ignore_ascii_case(n)).copied()).or_else(|| nearest(name, KEYS.iter().copied())),
    };
    Err(match like {
        Some(k) => format!("there is no key \"{name}\"; did you mean \"{k}\"?"),
        None => format!("there is no key \"{name}\": a key is one character, such as a or 1, a gamepad's button, such as pad-a, or one of {}", KEYS.join(", ")),
    })
}

fn paths() -> Value {
    json!({
        "type": "object",
        "additionalProperties": {"type": "string"},
        "description": "Parts of the state to read: names of your own to dotted paths, numbers index lists. {\"hero\": \"player.pos\", \"first\": \"enemies.0\"}"
    })
}

/// Every tool there is, whose names a game's own can't have.
pub fn all() -> Vec<Tool> {
    let mut all = list(false, Place::Here);
    all.extend(list(false, Place::Away).into_iter().filter(|t| ["play", "link"].contains(&t.name.as_str())));
    all
}

/// The longest a person has the game in one `play`, in seconds.
pub const MAX_PLAY: u64 = 600;

/// The tools of a session. A `read_only` one has no `eval`.
pub fn list(read_only: bool, place: Place) -> Vec<Tool> {
    let mut all = vec![
        Tool {
            name: "step".into(),
            about: "Run the game for some updates with these keys held. The game only moves here: between calls it stands still. A key that the next step names too stays held; one it leaves out is released. Ask for `picture` or `paths` to see the result in the same call. The same steps always give the same result.".into(),
            looks: false,
            takes: takes(json!({
                "ticks": {"type": "integer", "minimum": 1, "maximum": MAX_TICKS, "default": 1, "description": "How many updates. A game with tick-rate 60 runs 60 a second; a turn-based one (tick-rate 0) runs one for each event."},
                "keys": {"type": "array", "items": {"type": "string"}, "description": "The keys held during these updates, pressed on the first if they weren't held before: left, space, a, mouse-left, pad-a."},
                "mouse": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "Where the mouse is, [x, y] in the game's own pixels. It stays there."},
                "wheel": {"type": "number", "description": "Turn the mouse wheel by this many lines on the first update, positive scrolls down."},
                "text": {"type": "string", "description": "Text typed on the first update."},
                "input": {"type": "object", "description": "Anything else of the input map (touches, pads, from-host), given to the first update as it is."},
                "paths": paths(),
                "depth": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Levels shown of what `paths` names, before a map or a long list is given by its size. Everything without it."},
                "picture": {"type": "boolean", "default": false, "description": "Also return the picture after the last update."}
            }), &[]),
            gives: reply(json!({
                "ran": {"type": "integer", "description": "Updates that ran. Fewer than asked when the game stopped or the call was cancelled."},
                "values": {"type": "object", "description": "The parts of the state `paths` asked for, by your names."},
                "wake-in": {"type": "number", "description": "A turn-based game asked to be woken after this many seconds. A step with nothing pressed does it."}
            })),
        },
        Tool {
            name: "picture".into(),
            about: "The game's picture now, as a PNG.".into(),
            looks: true,
            takes: takes(json!({
                "width": {"type": "integer", "minimum": 16, "maximum": 2048, "default": 640, "description": "Its width in pixels; the height follows."}
            }), &[]),
            gives: reply(json!({"width": {"type": "integer"}, "height": {"type": "integer"}})),
        },
        Tool {
            name: "state".into(),
            about: "Read the game's state. Without `paths` it is an outline: the first two levels, with long lists and deeper maps shown by their size. Name `paths` to get those parts whole.".into(),
            looks: true,
            takes: takes(json!({
                "paths": paths(),
                "depth": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Levels shown before a map or a long list is given by its size. 2 without paths; everything with them."}
            }), &[]),
            gives: reply(json!({"state": {"description": "The state, or with `paths` a map of your names to those parts."}})),
        },
        Tool {
            name: "eval".into(),
            about: "Run YS (YAMLScript) in the game, with `S` bound to its state. One line is an expression: `count(S.enemies)`, `filter(fn([e] (e.hp > 0)) S.enemies)`, `map(\\(_.kind) S.enemies)`, `hash-map(\"a\" 1)`. An operator has parentheses around it and its two sides. With several lines, each names a value and the last starts with `=>:`, such as `n =: count(S.enemies)` and then `=>: n * 2`. With `set` the value becomes the state: `assoc(S \"lives\" 9)`. A change made here is not part of a recording.".into(),
            looks: false,
            takes: takes(json!({
                "code": {"type": "string"},
                "set": {"type": "boolean", "default": false, "description": "Make the value the game's state."}
            }), &["code"]),
            gives: reply(json!({"value": {"description": "What the code returned."}})),
        },
        Tool {
            name: "checkpoint".into(),
            about: "Save where the game is under a name, or load it again, to try different things from one point. Loading also takes the recording back to that point. With neither, lists them.".into(),
            looks: false,
            takes: takes(json!({
                "save": {"type": "string", "description": "Save under this name, replacing one that has it."},
                "load": {"type": "string", "description": "Go back to this one."}
            }), &[]),
            gives: reply(json!({"checkpoints": {"type": "object", "additionalProperties": {"type": "integer"}, "description": "Each name and the `updates` it was saved at."}})),
        },
        Tool {
            name: "recording".into(),
            about: "Save the session's inputs as a recording (.jsonl) in the game's folder, then play it from the start on the game's current files to check that it ends the same, which takes as long as the updates did. `gay replay` and `gay shot --input` play it later.".into(),
            looks: false,
            takes: takes(json!({
                "out": {"type": "string", "description": "The file, relative to the game's folder: tests/jump.jsonl. An older recording there is replaced."},
                "check": {"type": "boolean", "default": true, "description": "Play it back. Without that the reply has no `same`."}
            }), &["out"]),
            gives: reply(json!({
                "path": {"type": "string"},
                "seed": {"type": "integer"},
                "same": {"type": "boolean", "description": "Playing it back gave the same game."},
                "differs": {"type": "string", "description": "Where it did not, and what usually causes it."}
            })),
        },
        Tool {
            name: "restart".into(),
            about: "Start the game over from its current files, with a new recording and no checkpoints.".into(),
            looks: false,
            takes: takes(json!({
                "seed": {"type": "integer", "minimum": 0, "description": "The seed of the game's random numbers; the last one without it."}
            }), &[]),
            gives: reply(json!({"seed": {"type": "integer"}})),
        },
    ];
    if read_only {
        all.retain(|t| t.name != "eval");
    }
    if place != Place::Here {
        all.retain(|t| t.name != "checkpoint");
        all.push(Tool {
            name: "play".into(),
            about: "Let the person at the game play it with their own keys, mouse and gamepad for some seconds, then hold it again: to show you something, or to get past a part that is hard for you. Tell them first what to do. What they do is part of the recording.".into(),
            looks: false,
            takes: takes(json!({
                "seconds": {"type": "number", "minimum": 1, "maximum": MAX_PLAY, "default": 30, "description": "How long. Cancelling the call ends it at once."}
            }), &[]),
            gives: reply(json!({"ran": {"type": "integer", "description": "Updates that ran meanwhile."},
                "pressed": {"type": "array", "items": {"type": "string"}, "description": "What the person pressed. Empty: they did nothing, or their keys went to another window."}})),
        });
    }
    if place == Place::Away {
        all.push(Tool {
            name: "link".into(),
            about: "How to start the game on the other device, or in a browser or on a phone, so that it links to this session, and whether one is linked now. The other tools need a linked game.".into(),
            looks: true,
            takes: takes(json!({
                "qr": {"type": "boolean", "default": false, "description": "Also return the page's address as a QR code, in lines to show the person as they are, in a code block."}
            }), &[]),
            gives: reply(json!({
                "linked": {"type": "boolean"},
                "page": {"type": "string", "description": "The address that plays the game in a browser on this machine's network. It opens after a few seconds the first time."},
                "run": {"type": "string", "description": "The command to run on a device that has GAY Engine and the game's files, in the folder with them."},
                "qr": {"type": "string"},
                "refused": {"type": "string", "description": "The last device that was turned away, and why."}
            })),
        });
    }
    all
}

/// Check a call's arguments against the tool's schema: a name it doesn't know, a missing one, a
/// value of the wrong type or out of its range.
pub fn check(tool: &Tool, args: &Map<String, Value>) -> Result<(), String> {
    let props = &tool.takes["properties"];
    for (name, v) in args {
        let Some(p) = props.get(name) else {
            let known: Vec<&str> = props.as_object().into_iter().flat_map(|m| m.keys()).map(String::as_str).collect();
            return Err(format!("{} takes no \"{name}\", only {}", tool.name, known.join(", ")));
        };
        fits(p, v).map_err(|e| format!("{name} {e}"))?;
    }
    for r in tool.takes["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !args.contains_key(r) {
            return Err(format!("{} needs \"{r}\"", tool.name));
        }
    }
    Ok(())
}

fn fits(p: &Value, v: &Value) -> Result<(), String> {
    let want = p["type"].as_str().unwrap_or("");
    let ok = match want {
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => true,
    };
    if !ok {
        return Err(format!("wants {want}, not {v}"));
    }
    if let Some(n) = v.as_f64() {
        let least = p["minimum"].as_f64().unwrap_or(f64::NEG_INFINITY);
        let most = p["maximum"].as_f64().unwrap_or(f64::INFINITY);
        if n < least || n > most {
            return Err(if most.is_finite() { format!("is {least} to {most}, not {n}") } else { format!("is at least {least}, not {n}") });
        }
    }
    if let Some(list) = v.as_array() {
        let (least, most) = (p["minItems"].as_u64().unwrap_or(0), p["maxItems"].as_u64().unwrap_or(u64::MAX));
        if !(least..=most).contains(&(list.len() as u64)) {
            let want = if least == most { least.to_string() } else { format!("{least} to {most}") };
            return Err(format!("wants {want} items, not {}", list.len()));
        }
        list.iter().try_for_each(|x| fits(&p["items"], x))?;
    }
    if let (Some(m), Some(each)) = (v.as_object(), p.get("additionalProperties").filter(|e| e.is_object())) {
        m.values().try_for_each(|x| fits(each, x))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/mcp.md has a row for every tool and names what each takes.
    #[test]
    fn the_docs_name_every_tool_and_argument() {
        let docs = include_str!("../../../docs/mcp.md");
        for t in all() {
            let row = docs.lines().find(|l| l.starts_with(&format!("| `{}", t.name))).unwrap_or_else(|| panic!("docs/mcp.md has no row for {}", t.name));
            for arg in t.takes["properties"].as_object().unwrap().keys() {
                assert!(row.contains(&format!("`{arg}`")), "docs/mcp.md: {} does not name `{arg}`", t.name);
            }
        }
    }

    #[test]
    fn a_misspelt_key_is_told_the_right_name() {
        for ok in ["a", "7", "[", "space", "mouse-left", "pad-lstick-left", "f12"] {
            known_key(ok).unwrap();
        }
        for (wrong, right) in [("ArrowLeft", "left"), ("Space", "space"), (" ", "space"), ("esc", "escape"), ("spce", "space"), ("page-up", "pageup"), ("A", "a")] {
            assert!(known_key(wrong).unwrap_err().ends_with(&format!("did you mean \"{right}\"?")), "{wrong}");
        }
        assert!(known_key("banana").unwrap_err().contains("one of left, right"));
    }

    #[test]
    fn arguments_are_checked_against_the_schema() {
        let all = list(false, Place::Here);
        let no = |name: &str, args: Value| {
            let t = all.iter().find(|t| t.name == name).unwrap();
            check(t, args.as_object().unwrap()).unwrap_err()
        };
        assert_eq!(no("step", json!({"ticks": 0})), "ticks is 1 to 600, not 0");
        assert_eq!(no("step", json!({"keys": "up"})), "keys wants array, not \"up\"");
        assert_eq!(no("step", json!({"keys": [1]})), "keys wants string, not 1");
        assert_eq!(no("step", json!({"mouse": [1]})), "mouse wants 2 items, not 1");
        assert_eq!(no("state", json!({"paths": {"a": 1}})), "paths wants string, not 1");
        assert_eq!(no("recording", json!({})), "recording needs \"out\"");
        assert!(list(true, Place::Here).iter().all(|t| t.name != "eval"));
    }
}
