//! Start parameters (`env.params`): short texts a game starts with, from
//! `--param NAME=VALUE` or a page's `?param.NAME=VALUE`, so that a link can
//! lead to a level or a town. Whoever wrote the link chose them, so a game
//! checks them like any text from outside.

use serde_json::{Map, Value};

const MOST: usize = 16;
const LONGEST_NAME: usize = 32;
/// In characters.
const LONGEST_VALUE: usize = 2000;

/// The parameters that are sound, by name (the last one of a name wins); what is left out goes to `warn`.
pub fn read(list: &[(String, String)], warn: &mut dyn FnMut(String)) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, value) in list {
        let named = !name.is_empty() && name.len() <= LONGEST_NAME && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        if !named {
            warn(format!("param {:?}: a name has up to {LONGEST_NAME} of a-z, 0-9 and -: left out", short(name)));
        } else if value.chars().count() > LONGEST_VALUE {
            warn(format!("param {name}: longer than {LONGEST_VALUE} characters: left out"));
        } else if value.chars().any(char::is_control) {
            warn(format!("param {name}: has control characters: left out"));
        } else if out.len() == MOST && !out.contains_key(name) {
            warn(format!("param {name}: a game takes {MOST} at most: left out"));
        } else {
            out.insert(name.clone(), Value::String(value.clone()));
        }
    }
    out
}

fn short(s: &str) -> String {
    s.chars().take(LONGEST_NAME).collect()
}

/// The parameters in a recording's header, held to the same rules.
pub fn from_head(head: &Value) -> Map<String, Value> {
    let list: Vec<(String, String)> =
        head["params"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
    read(&list, &mut |_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(list: &[(&str, &str)]) -> (Value, usize) {
        let list: Vec<_> = list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        let mut warned = 0;
        let out = read(&list, &mut |_| warned += 1);
        (Value::Object(out), warned)
    }

    #[test]
    fn sound_ones_are_kept_as_text() {
        assert_eq!(of(&[("town", "K7QX2M9A"), ("level-2", ""), ("n", "3"), ("town", "小鎮")]), (json!({"town": "小鎮", "level-2": "", "n": "3"}), 0));
    }

    #[test]
    fn others_are_left_out_with_a_warning() {
        let long = "x".repeat(LONGEST_VALUE + 1);
        assert_eq!(of(&[("", "a"), ("Town", "a"), ("a.b", "a"), (&"n".repeat(33), "a"), ("a", "b\nc"), ("b", &long), ("ok", "1")]), (json!({"ok": "1"}), 6));
        let many: Vec<_> = (0..20).map(|i| (format!("p{i}"), "v".to_string())).collect();
        assert_eq!(read(&many, &mut |_| ()).len(), MOST);
    }

    #[test]
    fn a_recording_keeps_them() {
        assert_eq!(Value::Object(from_head(&json!({"params": {"town": "A", "n": 3, "X": "a"}}))), json!({"town": "A"}));
        assert!(from_head(&json!({})).is_empty());
    }
}
