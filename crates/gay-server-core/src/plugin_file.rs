//! `plugin-file`: a function of the app's own WebAssembly plugin given
//! stored files. `{"plugin-file" {"function" name "from" [keys] "to" key?
//! "type" t? "args" [..]}}` calls `name` with each file's bytes and then
//! `args`. When it gives bytes they are kept under `to`, and the answer is
//! `blob-put`'s; anything else it gives is the answer's `"value"`. The bytes
//! never enter YS.
//!
//! The host does it: it reads and keeps the files, and calls a module made
//! for this one call.

use crate::blobs::check_key;
use crate::plugins::Plugin;
use gay_guest_abi::Val;
use gay_ys::eval::flow_msg;
use gay_ys::value::{from_json, to_json};
use serde_json::{json, Value};

/// The most bytes one call may take in, all its files together, and the most it may give.
pub const MAX_BYTES: usize = 16 << 20;
/// The most files.
const MAX_FILES: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// The name YS calls it by (`thumb-shrink`).
    pub function: String,
    pub from: Vec<String>,
    pub to: Option<String>,
    pub content_type: Option<String>,
    pub args: Vec<Value>,
}

/// The body of `{"plugin-file" body}`.
pub fn parse(v: &Value) -> Result<Ask, String> {
    let m = v.as_object().ok_or("plugin-file wants a map with \"function\", \"from\", \"to\" and \"args\"")?;
    let text = |k: &str| match m.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!("plugin-file {k} wants text, not {other}")),
    };
    let key = |k: &Value| {
        let k = k.as_str().ok_or(format!("plugin-file wants a blob's key, not {k}"))?;
        check_key(k).map(|()| k.to_string()).map_err(|e| format!("plugin-file: {e}"))
    };
    let from: Vec<String> = match m.get("from") {
        Some(Value::Array(l)) => l.iter().map(key).collect::<Result<_, _>>()?,
        Some(one @ Value::String(_)) => vec![key(one)?],
        _ => return Err("plugin-file from wants a blob's key, or a list of them".into()),
    };
    if from.is_empty() || from.len() > MAX_FILES {
        return Err(format!("plugin-file takes 1 to {MAX_FILES} files"));
    }
    let args = match m.get("args") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(l)) => l.clone(),
        Some(other) => return Err(format!("plugin-file args wants a list, not {other}")),
    };
    let to = text("to")?.map(|t| key(&Value::String(t))).transpose()?;
    Ok(Ask { function: text("function")?.ok_or("plugin-file wants a function's name")?, from, to, content_type: text("type")?, args })
}

/// Which of the app's `plugins` has `function`, and which of its functions it is.
pub fn find(plugins: &[Plugin], function: &str) -> Result<(usize, usize), String> {
    let at = |p: &Plugin| p.spec.functions.iter().position(|f| f.name == function);
    let (i, f) = plugins.iter().enumerate().find_map(|(i, p)| Some((i, at(p)?))).ok_or(format!("plugin-file: no WebAssembly plugin of this app has a function {function}"))?;
    if plugins[i].runtime.is_none() {
        return Err(format!("plugin-file: {function} is a same-as-game plugin's, and those take no files"));
    }
    Ok((i, f))
}

/// `function` takes and gives numbers only, so no file fits it.
pub fn numbers_only(function: &str) -> Value {
    failed(format_args!("plugin-file: {function} takes only numbers, not a file"))
}

/// The call's arguments that aren't files.
pub fn args(ask: &Ask) -> Result<Vec<Val>, String> {
    ask.args.iter().map(|a| gay_guest::to_val(&from_json(a)).map_err(|e| format!("plugin-file: {}", flow_msg(&e)))).collect()
}

/// Why a call failed, as its answer.
pub fn failed(why: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": why.to_string()})
}

pub fn too_big() -> Value {
    failed(format_args!("plugin-file: the files are more than {} MB together", MAX_BYTES >> 20))
}

/// What the function of plugin `plugin` gave: bytes to keep under the ask's
/// `to`, or the answer.
pub fn gave(plugin: &str, to: Option<&str>, v: Result<Val, String>) -> Result<Vec<u8>, Value> {
    match v {
        Ok(Val::Bytes(_)) if to.is_none() => Err(failed(format_args!("plugin {plugin}: gave a file, and plugin-file has no key to keep it under"))),
        Ok(Val::Bytes(b)) if b.len() > MAX_BYTES => Err(failed(format_args!("plugin {plugin}: gave a file of more than {} MB", MAX_BYTES >> 20))),
        Ok(Val::Bytes(b)) => Ok(b),
        Ok(v) => Err(match gay_guest::from_val(v) {
            Ok(v) => json!({"ok": true, "value": to_json(&v)}),
            Err(e) => failed(format_args!("plugin {plugin}: {}", flow_msg(&e))),
        }),
        Err(e) => Err(failed(format_args!("plugin {plugin}: {e}"))),
    }
}

/// The type a file is kept with when the ask names none.
pub const TYPE: &str = "application/octet-stream";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_are_checked() {
        let ok = parse(&json!({"function": "a-b", "from": "x", "to": "y", "args": [1, "s"]})).unwrap();
        assert_eq!((ok.from, ok.to, args(&Ask { args: ok.args, ..parse(&json!({"function": "f", "from": ["x"]})).unwrap() })), (vec!["x".into()], Some("y".into()), Ok(vec![Val::Int(1), Val::Str("s".into())])));
        for bad in [json!({"function": "a", "from": []}), json!({"function": "a", "from": "../x"}), json!({"from": "x"}), json!({"function": "a", "from": "x", "args": 1}), json!("a")] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn bytes_are_kept_and_the_rest_answered() {
        assert_eq!(gave("p", Some("k"), Ok(Val::Bytes(vec![1]))), Ok(vec![1]));
        assert_eq!(gave("p", Some("k"), Ok(Val::Int(1))), Err(json!({"ok": true, "value": 1})));
        assert!(gave("p", None, Ok(Val::Bytes(vec![]))).unwrap_err()["error"].as_str().unwrap().contains("no key"));
        // Bytes inside other data have no key either.
        assert!(gave("p", Some("k"), Ok(Val::Vec(vec![Val::Bytes(vec![])]))).unwrap_err()["ok"] == false);
    }
}
