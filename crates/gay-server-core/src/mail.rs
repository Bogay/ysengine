//! `{"mail" {"to" "from" "subject" "text" "html" "reply-to"}}`: one e-mail, checked here and
//! sent by the host. Only a Worker can: Cloudflare gives it a binding (`EMAIL`,
//! app.yaml `workers.mail`) that sends without an API key.

use crate::config::address_ok;
use serde_json::{json, Map, Value};

/// The most a message's text and html may hold together (Cloudflare takes 5 MiB in all).
const MAX_BODY: usize = 1 << 20;
/// The most a subject may hold (a line of an e-mail is 998 bytes).
const MAX_SUBJECT: usize = 900;

/// What a server that isn't a Worker answers.
pub const NOT_HERE: &str = "mail: only a Cloudflare Worker can send mail this way; on gay-server use a provider's API (the email plugin)";

/// `ann@example.com`, or `Ann <ann@example.com>`, as the binding wants a sender.
fn sender(s: &str) -> Option<Value> {
    let Some((name, rest)) = s.split_once('<') else { return address_ok(s).then(|| json!(s)) };
    let (name, email) = (name.trim(), rest.strip_suffix('>')?);
    (address_ok(email) && !name.is_empty() && !name.contains(char::is_control)).then(|| json!({"email": email, "name": name}))
}

/// The message as the binding's `send` takes it.
pub fn parse(body: &Value) -> Result<Value, String> {
    let m = body.as_object().ok_or("mail wants a map like {\"to\" .. \"from\" .. \"subject\" .. \"text\" ..}")?;
    let mut out = Map::new();
    let mut size = 0;
    for (k, v) in m.iter().filter(|(_, v)| !v.is_null()) {
        let s = v.as_str().ok_or_else(|| format!("mail: {k:?} is a text"))?;
        let one = || address_ok(s).then(|| json!(s)).ok_or_else(|| format!("mail: {k:?} is one e-mail address"));
        let (name, v) = match k.as_str() {
            "to" => ("to", one()?),
            "reply-to" => ("replyTo", one()?),
            "from" => ("from", sender(s).ok_or("mail: \"from\" is an address, or Name <address>")?),
            "subject" if s.trim().is_empty() || s.len() > MAX_SUBJECT || s.contains(char::is_control) => {
                return Err(format!("mail: \"subject\" is one line, {MAX_SUBJECT} bytes at most"));
            }
            "subject" => ("subject", json!(s)),
            "text" | "html" => {
                size += s.len();
                (k.as_str(), json!(s))
            }
            _ => return Err(format!("mail has \"to\", \"from\", \"subject\", \"text\", \"html\" and \"reply-to\", not {k:?}")),
        };
        out.insert(name.into(), v);
    }
    if let Some(k) = ["to", "from", "subject"].iter().find(|k| !out.contains_key(**k)) {
        return Err(format!("mail wants a {k:?}"));
    }
    if size == 0 {
        return Err("mail wants a \"text\" or an \"html\"".into());
    }
    if size > MAX_BODY {
        return Err(format!("mail: more than {} KB of text and html", MAX_BODY >> 10));
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_as_the_binding_takes_it() {
        let m = json!({"to": "ann@example.com", "from": "My game <game@app.workers.dev>", "subject": "登入", "text": "a\nb", "html": null, "reply-to": "bo@example.com"});
        assert_eq!(parse(&m).unwrap(), json!({"to": "ann@example.com", "from": {"email": "game@app.workers.dev", "name": "My game"}, "subject": "登入", "text": "a\nb", "replyTo": "bo@example.com"}));
        let plain = json!({"to": "ann@example.com", "from": "game@app.dev", "subject": "x", "html": "<p>x"});
        assert_eq!(parse(&plain).unwrap(), plain);
    }

    #[test]
    fn a_bad_message_is_not_sent() {
        let good = json!({"to": "ann@example.com", "from": "game@app.dev", "subject": "x", "text": "x"});
        for (k, v, why) in [
            ("to", json!("ann@example.com,bo@example.com"), "one e-mail address"),
            ("to", json!("Ann <ann@example.com>"), "one e-mail address"),
            ("to", json!("ann@example.com\r\nBcc: bo@example.com"), "one e-mail address"),
            ("to", json!("ann@localhost"), "one e-mail address"),
            ("to", json!("ann@example..com"), "one e-mail address"),
            ("to", json!(["ann@example.com"]), "is a text"),
            ("to", Value::Null, "wants a \"to\""),
            ("from", json!("Me <game@app.dev> x"), "Name <address>"),
            ("from", json!("Me\nBcc: x <game@app.dev>"), "Name <address>"),
            ("from", json!("<game@app.dev>"), "Name <address>"),
            ("subject", json!("a\nBcc: bo@example.com"), "one line"),
            ("subject", json!(" "), "one line"),
            ("text", json!(""), "\"text\" or an \"html\""),
            ("text", json!("x".repeat(MAX_BODY + 1)), "more than 1024 KB"),
            ("cc", json!("bo@example.com"), "not \"cc\""),
        ] {
            let mut m = good.clone();
            m[k] = v.clone();
            let e = parse(&m).unwrap_err();
            assert!(e.contains(why), "{k} {v}: {e}");
        }
        assert!(parse(&json!("hello")).is_err());
    }
}
