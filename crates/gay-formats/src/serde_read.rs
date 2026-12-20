//! Reading a JSON value (what `load::Yaml` gives) into a serde struct, with an
//! error that names the file and the key: the manifest of a plugin
//! (plugin_manifest.rs) and `app.yaml` (crates/gay-server-core/src/config.rs).

use serde::de::DeserializeOwned;
use serde_json::Value;

/// Read `v` as a `T`. An error names `file`, the key (`at`) and where in
/// it: `plugins/trail/plugin.yaml: requires[1].version: invalid type: ...`.
pub fn read<T: DeserializeOwned>(file: &str, at: &str, v: &Value) -> Result<T, String> {
    serde_path_to_error::deserialize(v).map_err(|e| {
        let mut path = e.path().to_string();
        // The path of an unknown key ends with the key; the message has it.
        if e.inner().to_string().starts_with("unknown field `") {
            path = path.rsplit_once('.').map_or(".", |(parent, _)| parent).to_string();
        }
        let sep = if at.is_empty() || path == "." || path.starts_with('[') { "" } else { "." };
        let path = if path == "." { "" } else { path.as_str() };
        let place = format!("{at}{sep}{path}");
        let place = if place.is_empty() { String::new() } else { format!("{place}: ") };
        format!("{file}: {place}{}", serde_words(&e.into_inner().to_string()))
    })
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
        #[allow(dead_code)]
        n: Option<u64>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Outer {
        #[allow(dead_code)]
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
}
