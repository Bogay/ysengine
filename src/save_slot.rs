//! The `save` and `_save` effects: which slot they write and what. Slots
//! that start with `_` are the engine's and the prelude's (the player's
//! rebinds are `_input`): they are written with `_save`, and a game's `save`
//! can't reach them by mistake.
//!
//! No IO, so the browser checks effects with the same code: web/engine
//! compiles this file with `#[path]` (`saveTarget` there); where the slot is
//! kept is each side's own (src/save.rs, localStorage).

use anyhow::{Result, bail, ensure};
use serde_json::Value;

/// The slot of a `save` effect without one.
pub const DEFAULT_SLOT: &str = "main";

/// One checked `save` or `_save` effect.
#[derive(Debug, PartialEq)]
pub struct SaveEffect<'a> {
    /// "save" or "_save", for messages.
    pub key: &'static str,
    pub slot: &'a str,
    /// The data to keep; null deletes the slot.
    pub data: &'a Value,
}

/// Check a `save` effect (`{"save": data, "slot": name}`) or a `_save` one.
pub fn parse(effect: &Value) -> Result<SaveEffect<'_>> {
    let (key, reserved) = if effect.get("_save").is_some() {
        ("_save", true)
    } else {
        ("save", false)
    };
    let slot = match effect.get("slot") {
        None | Some(Value::Null) if !reserved => DEFAULT_SLOT,
        Some(Value::String(s)) => s.as_str(),
        other => bail!(
            "{key}: slot must be a string, got {}",
            other.unwrap_or(&Value::Null)
        ),
    };
    ensure!(
        valid_slot(slot),
        "{key}: bad slot name {slot:?} (use letters, digits, - and _)"
    );
    if reserved {
        ensure!(
            slot.starts_with('_'),
            "_save: slot {slot:?} must start with _ (use save for the game's own slots)"
        );
    } else {
        ensure!(
            !slot.starts_with('_'),
            "save: slot {slot:?} starts with _, which is kept for the engine; pick another name"
        );
    }
    Ok(SaveEffect {
        key,
        slot,
        data: effect.get(key).unwrap_or(&Value::Null),
    })
}

/// Letters, digits, `-` and `_`: a slot is a file name on the desktop.
pub fn valid_slot(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slots() {
        let ok = |v: Value| {
            parse(&v)
                .map(|s| (s.key, s.slot.to_string(), s.data.clone()))
                .unwrap()
        };
        let err = |v: Value| parse(&v).unwrap_err().to_string();
        assert_eq!(ok(json!({"save": 1})), ("save", "main".into(), json!(1)));
        assert_eq!(
            ok(json!({"save": null, "slot": "b-2_x"})),
            ("save", "b-2_x".into(), json!(null))
        );
        assert_eq!(
            ok(json!({"_save": {"a": 1}, "slot": "_input"})),
            ("_save", "_input".into(), json!({"a": 1}))
        );
        assert!(err(json!({"save": 1, "slot": "../x"})).contains("save: bad slot name \"../x\""));
        assert!(err(json!({"save": 1, "slot": ""})).contains("bad slot name"));
        assert!(err(json!({"save": 1, "slot": 3})).contains("save: slot must be a string, got 3"));
        assert!(err(json!({"save": 1, "slot": "_input"})).contains("kept for the engine"));
        assert!(err(json!({"_save": 1, "slot": "main"})).contains("must start with _"));
        assert!(err(json!({"_save": 1})).contains("_save: slot must be a string, got null"));
    }
}
