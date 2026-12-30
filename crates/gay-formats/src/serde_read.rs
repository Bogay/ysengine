//! Reading a JSON value (what `load::Yaml` gives) into a serde struct, with an
//! error that names the file and the key: the manifest of a plugin
//! (plugin_manifest.rs) and `app.yaml` (crates/gay-server-core/src/config.rs).

use serde::de::DeserializeOwned;
use serde_json::Value;

/// Read `v` as a `T`. An error names `file`, the key (`at`) and where in
/// it: `plugins/trail/plugin.yaml: requires[1].version: invalid type: ...`.
pub fn read<T: DeserializeOwned>(file: &str, at: &str, v: &Value) -> Result<T, String> {
    serde_path_to_error::deserialize(v).map_err(|e| explain(file, at, &e))
}

/// Read a map as a `T` that a bad value may not stop (a game's `config()`,
/// where a wrong type is a warning): the keys whose value doesn't fit are
/// left out, one message each (as [`read`] words it), and `T` is read from
/// the rest. `T` must read an empty map.
pub fn read_each<T: DeserializeOwned>(file: &str, at: &str, v: &Value) -> (T, Vec<String>) {
    let mut rest = v.clone();
    let mut bad = Vec::new();
    loop {
        match serde_path_to_error::deserialize::<_, T>(&rest) {
            Ok(t) => return (t, bad),
            Err(e) => {
                let key = e.path().iter().next().and_then(|s| match s {
                    serde_path_to_error::Segment::Map { key } => Some(key.clone()),
                    _ => None,
                });
                bad.push(explain(file, at, &e));
                match key.and_then(|k| rest.as_object_mut().and_then(|m| m.remove(&k))) {
                    Some(_) => {}
                    // Not a map, or an error that names no key: nothing is left to read.
                    #[expect(clippy::unreachable, reason = "every T here has a default for every key, and no input reaches this")]
                    None => return (read(file, at, &Value::Object(Default::default())).unwrap_or_else(|_| unreachable!("T reads an empty map")), bad),
                }
            }
        }
    }
}

fn explain(file: &str, at: &str, e: &serde_path_to_error::Error<serde_json::Error>) -> String {
    let mut path = e.path().to_string();
    // The path of an unknown key ends with the key; the message has it.
    if e.inner().to_string().starts_with("unknown field `") {
        path = path.rsplit_once('.').map_or(".", |(parent, _)| parent).to_string();
    }
    let sep = if at.is_empty() || path == "." || path.starts_with('[') { "" } else { "." };
    let path = if path == "." { "" } else { path.as_str() };
    let place = format!("{at}{sep}{path}");
    let place = if place.is_empty() { String::new() } else { format!("{place}: ") };
    format!("{file}: {place}{}", serde_words(&e.inner().to_string()))
}

/// serde's words for YAML's shapes in the words the docs use: a sequence
/// is a list (with an example), a string is text, an unknown field is an
/// unknown key with the known ones listed.
pub fn serde_words(msg: &str) -> String {
    if let Some(m) = unknown_key(msg) {
        return m;
    }
    msg.replace("expected a sequence", "expected a list, like [a, b]")
        .replace("invalid type: sequence", "invalid type: a list")
        .replace("expected a string", "expected text")
        .replace("invalid type: string ", "invalid type: text ")
        .replace("invalid type: map", "invalid type: a map")
        .replace("expected u64", "expected a whole number")
}

/// "unknown field `x`, expected one of `a`, `b`" (or "`a` or `b`", or "`a`") as `unknown key "x" (known: a, b)`.
fn unknown_key(msg: &str) -> Option<String> {
    let (key, rest) = msg.strip_prefix("unknown field `")?.split_once('`')?;
    let list = rest.strip_prefix(", expected one of ").or_else(|| rest.strip_prefix(", expected "))?;
    // Two fields read "expected `a` or `b`".
    let list = list.replace("` or `", "`, `");
    let known: Vec<&str> = list.split(", ").map(|k| k.trim_matches('`')).collect();
    Some(format!("unknown key {key:?} (known: {})", known.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Inner {
        #[allow(dead_code, reason = "only read by serde")]
        n: Option<u64>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Outer {
        #[allow(dead_code, reason = "only read by serde")]
        inner: Option<Inner>,
    }

    #[test]
    fn errors_name_file_key_and_expectation() {
        let e = read::<Outer>("f.yaml", "", &json!({"inner": {"m": 1}})).unwrap_err();
        assert_eq!(e, "f.yaml: inner: unknown key \"m\" (known: n)");
        let e = read::<Outer>("f.yaml", "top", &json!({"inner": {"n": "x"}})).unwrap_err();
        assert_eq!(e, "f.yaml: top.inner.n: invalid type: text \"x\", expected a whole number");
        let e = read::<Outer>("f.yaml", "", &json!({"x": 1})).unwrap_err();
        assert_eq!(e, "f.yaml: unknown key \"x\" (known: inner)");
        assert!(read::<Outer>("f.yaml", "", &json!({"inner": {"n": 1}})).is_ok());
    }

    #[test]
    fn read_each_drops_the_keys_that_dont_fit() {
        #[derive(Debug, Deserialize)]
        struct Two {
            n: Option<u64>,
            s: Option<String>,
        }
        let (t, bad) = read_each::<Two>("c", "", &json!({"n": "x", "s": "ok", "extra": 1}));
        assert_eq!((t.n, t.s.as_deref()), (None, Some("ok")));
        assert_eq!(bad, vec!["c: n: invalid type: text \"x\", expected a whole number"]);
        let (t, bad) = read_each::<Two>("c", "", &json!({"n": 1, "s": 2}));
        assert_eq!(t.n, Some(1));
        assert_eq!(bad.len(), 1);
        let (t, bad) = read_each::<Two>("c", "", &json!([1]));
        assert_eq!(t.n, None);
        assert_eq!(bad.len(), 1);
    }
}
