//! A request as the app sees it: plain data built from what came in.

use crate::load::{load, RequestInput, ServerCookies, ServerRequest};
use serde_json::{Map, Value};

/// What came in, before it is data.
pub struct Incoming<'a> {
    pub method: &'a str,
    /// Path and query, as sent.
    pub target: &'a str,
    /// Lowercased names, in order; a name sent twice is joined with ", ".
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    pub ip: String,
    pub id: String,
    /// Milliseconds since 1970.
    pub now: u64,
    pub env: &'a Map<String, Value>,
}

/// The request map handed to the app: method, path, query, headers, cookies,
/// body (and text, body-error), ip, id, now, env. `params` comes from the route.
pub fn build(i: &Incoming) -> Result<Map<String, Value>, String> {
    let content_type = i.headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.as_str());
    let ServerRequest(v) =
        load::<ServerRequest>(RequestInput { target: i.target, content_type, body: i.body }).map_err(|e| e.0)?;
    let Value::Object(mut m) = v else { unreachable!("a ServerRequest is a map") };
    let mut headers = Map::new();
    // HTTP/2 may split Cookie into several fields; they join with "; ".
    let cookie = i.headers.iter().filter(|(k, _)| k == "cookie").map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("; ");
    let ServerCookies(cookies) = load::<ServerCookies>(&cookie).map_err(|e| e.0)?;
    for (k, v) in i.headers {
        match headers.get_mut(k) {
            Some(Value::String(old)) => {
                old.push_str(", ");
                old.push_str(v);
            }
            _ => {
                headers.insert(k.clone(), Value::String(v.clone()));
            }
        }
    }
    m.insert("method".into(), Value::String(i.method.to_ascii_uppercase()));
    m.insert("headers".into(), Value::Object(headers));
    m.insert("cookies".into(), Value::Object(cookies));
    m.insert("ip".into(), Value::String(i.ip.clone()));
    m.insert("id".into(), Value::String(i.id.clone()));
    m.insert("now".into(), serde_json::json!(i.now));
    m.insert("env".into(), Value::Object(i.env.clone()));
    Ok(m)
}

