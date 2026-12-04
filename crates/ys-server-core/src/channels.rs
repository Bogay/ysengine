//! The `channel` ask, read and checked: named pub/sub channels (#595), like
//! Socket.IO rooms or Nakama streams. A channel is only a name: it exists
//! while something subscribes to it, has no seats and no start. The native
//! server keeps them (crates/gay-server/src/channels.rs); this is the part
//! with no I/O.
//!
//! ```text
//! {"channel" {"subscribe" [names] "as" member}}    join (member: optional presence data)
//! {"channel" {"unsubscribe" [names]}}              leave
//! {"channel" {"publish" name "data" d "except" id}} send to a channel's subscribers
//! {"channel" {"receive" ms}}                       wait for messages (at most ms)
//! {"channel" {"members" name}}                     who is subscribed
//! {"channel" {"list" prefix}}                      channels with subscribers
//! ```

use serde_json::Value;

/// The longest channel name, in bytes.
pub const NAME_MAX: usize = 200;
/// The most channels one request may subscribe to.
pub const PER_SUBSCRIBER: usize = 64;
/// Messages kept for a subscriber between receives; past this the oldest
/// go (the next receive says how many as `missed`).
pub const QUEUE: usize = 256;
/// The most bytes (as JSON) of messages kept for a subscriber; past this,
/// too, the oldest go. It bounds a slow client's queue to 1 MiB rather
/// than [`QUEUE`] × [`DATA_MAX`] (16 MiB).
pub const QUEUE_BYTES: usize = 1 << 20;
/// The largest message (`data`, or a member, as JSON), in bytes.
pub const DATA_MAX: usize = 64 << 10;
/// The most channels `list` gives back.
pub const LIST_MAX: usize = 1000;

/// A channel ask, checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Subscribe { names: Vec<String>, member: Option<Value> },
    Unsubscribe { names: Vec<String> },
    Publish { name: String, data: Value, except: Option<u64> },
    /// Wait at most this many milliseconds.
    Receive { ms: f64 },
    Members { name: String },
    List { prefix: String },
}

impl Ask {
    /// The ask as checked, for a host that keeps the channels elsewhere (the
    /// Workers module hands it to worker.js): `{"subscribe" [names] "as" m}`,
    /// `{"publish" name "data" d "except" id}`, ... with names always a list.
    pub fn to_json(&self) -> Value {
        use serde_json::json;
        match self {
            Ask::Subscribe { names, member } => json!({"subscribe": names, "as": member}),
            Ask::Unsubscribe { names } => json!({"unsubscribe": names}),
            Ask::Publish { name, data, except } => json!({"publish": name, "data": data, "except": except}),
            Ask::Receive { ms } => json!({"receive": ms}),
            Ask::Members { name } => json!({"members": name}),
            Ask::List { prefix } => json!({"list": prefix}),
        }
    }
}

const WANTS: &str =
    "channel wants {\"subscribe\" [names]}, {\"unsubscribe\" [names]}, {\"publish\" name \"data\" d}, {\"receive\" ms}, {\"members\" name} or {\"list\" prefix}";

fn name(v: &Value, what: &str) -> Result<String, String> {
    match v {
        Value::String(s) if !s.is_empty() && s.len() <= NAME_MAX => Ok(s.clone()),
        Value::String(s) if s.is_empty() => Err(format!("channel {what}: a channel's name is not empty")),
        Value::String(_) => Err(format!("channel {what}: a channel's name is at most {NAME_MAX} bytes")),
        other => Err(format!("channel {what} wants a channel's name (text), not {other}")),
    }
}

fn names(v: &Value, what: &str) -> Result<Vec<String>, String> {
    let list: Vec<String> = match v {
        Value::Array(l) => l.iter().map(|n| name(n, what)).collect::<Result<_, _>>()?,
        one => vec![name(one, what)?],
    };
    if list.len() > PER_SUBSCRIBER {
        return Err(format!("channel {what}: at most {PER_SUBSCRIBER} channels at once"));
    }
    Ok(list)
}

fn small(v: &Value, what: &str) -> Result<(), String> {
    let n = v.to_string().len();
    if n > DATA_MAX { Err(format!("channel {what} is {n} bytes as JSON; at most {DATA_MAX}")) } else { Ok(()) }
}

/// Read the body of a `{"channel" ..}` ask.
pub fn parse(body: &Value) -> Result<Ask, String> {
    let Value::Object(m) = body else { return Err(WANTS.into()) };
    if let Some(v) = m.get("subscribe") {
        let member = m.get("as").filter(|v| !v.is_null()).cloned();
        if let Some(mm) = &member {
            small(mm, "subscribe's as")?;
        }
        return Ok(Ask::Subscribe { names: names(v, "subscribe")?, member });
    }
    if let Some(v) = m.get("unsubscribe") {
        return Ok(Ask::Unsubscribe { names: names(v, "unsubscribe")? });
    }
    if let Some(v) = m.get("publish") {
        let data = m.get("data").cloned().unwrap_or(Value::Null);
        small(&data, "publish's data")?;
        let except = match m.get("except") {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) if n.as_u64().is_some() => n.as_u64(),
            Some(other) => return Err(format!("channel publish's except is a subscriber's id (from subscribe), not {other}")),
        };
        return Ok(Ask::Publish { name: name(v, "publish")?, data, except });
    }
    if let Some(v) = m.get("receive") {
        return match v.as_f64() {
            Some(ms) if ms >= 0.0 && ms.is_finite() => Ok(Ask::Receive { ms }),
            _ => Err(format!("channel receive wants milliseconds, not {v}")),
        };
    }
    if let Some(v) = m.get("members") {
        return Ok(Ask::Members { name: name(v, "members")? });
    }
    if let Some(v) = m.get("list") {
        return match v {
            Value::Null => Ok(Ask::List { prefix: String::new() }),
            Value::String(p) => Ok(Ask::List { prefix: p.clone() }),
            other => Err(format!("channel list wants a prefix (text), not {other}")),
        };
    }
    Err(WANTS.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses() {
        assert_eq!(
            parse(&json!({"subscribe": ["a", "b"], "as": {"id": 1}})),
            Ok(Ask::Subscribe { names: vec!["a".into(), "b".into()], member: Some(json!({"id": 1})) })
        );
        assert_eq!(parse(&json!({"subscribe": "a"})), Ok(Ask::Subscribe { names: vec!["a".into()], member: None }));
        assert_eq!(parse(&json!({"publish": "a", "data": [1], "except": 3})), Ok(Ask::Publish { name: "a".into(), data: json!([1]), except: Some(3) }));
        assert_eq!(parse(&json!({"receive": 100})), Ok(Ask::Receive { ms: 100.0 }));
        assert_eq!(parse(&json!({"list": null})), Ok(Ask::List { prefix: "".into() }));
        assert!(parse(&json!({"subscribe": ""})).is_err());
        assert!(parse(&json!({"subscribe": "x".repeat(NAME_MAX + 1)})).is_err());
        assert!(parse(&json!({"subscribe": vec!["a"; PER_SUBSCRIBER + 1]})).is_err());
        assert!(parse(&json!({"publish": "a", "data": "x".repeat(DATA_MAX)})).is_err());
        assert!(parse(&json!({"publish": "a", "except": "me"})).is_err());
        assert!(parse(&json!({"receive": -1})).is_err());
        assert!(parse(&json!({"nope": 1})).unwrap_err().starts_with("channel wants"));
        assert!(parse(&json!("a")).is_err());
        for a in [json!({"subscribe": ["a"], "as": {"id": 1}}), json!({"publish": "a", "data": [1], "except": 3}), json!({"list": "p"}), json!({"receive": 5.0})] {
            assert_eq!(parse(&parse(&a).unwrap().to_json()).unwrap(), parse(&a).unwrap());
        }
    }
}
