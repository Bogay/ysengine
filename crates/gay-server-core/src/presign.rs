//! The `upload-url` ask: a URL a client sends one file to, straight into an
//! S3-compatible bucket (Cloudflare R2, AWS S3, MinIO), so a big file never
//! goes through the app. AWS Signature Version 4 in the query string; no I/O.
//!
//! `{"upload-url" {"store" {..} "key" k "size" n ..}}` answers `{"ok" true
//! "url" u "headers" {..} "expires" ms}`, or `{"ok" false "error" why}`.
//!
//! - store: `account` (R2's account id) or `endpoint` (`https://host`),
//!   `bucket`, `key-id`, `secret`, `region` (`auto`)
//! - `size`: the file's bytes, signed as `content-length`
//! - `type`: its content type (`application/octet-stream`)
//! - `sha256`: its hash in hex, kept as the file's metadata, where the
//!   `blob` asks look for it. The bucket doesn't check it: `blob-hash` does.
//! - `once`: only when the bucket has no such key (`if-none-match: *`)
//! - `expires`: seconds, 900 unless given, a week at most

use crate::asks::failed;
use crate::blobs::{check_key, whole};
use crate::config::utc_time;
use crate::crypto::{hex, sha256_hex};
use hmac::{Hmac, Mac};
use serde_json::{json, Map, Value};
use sha2::Sha256;

/// A week: the longest a signed URL may last (AWS and R2).
const MAX_EXPIRES: u64 = 604_800;
/// 5 GiB: the most one PUT may send (AWS and R2).
const MAX_SIZE: u64 = 5 << 30;

/// A request to sign: `headers` in name order, lower case, `host` among them.
struct Request<'a> {
    method: &'a str,
    path: String,
    headers: &'a [(String, String)],
}

struct Signer<'a> {
    key_id: &'a str,
    secret: &'a str,
    region: &'a str,
    /// `20261222T130000Z`
    stamp: String,
    expires: u64,
}

/// Percent-encoded as SigV4 wants: all but letters, digits and `-._~`.
fn encode(s: &str, keep_slash: bool) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            b'/' if keep_slash => "/".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn mac(key: &[u8], text: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    m.update(text.as_bytes());
    m.finalize().into_bytes().to_vec()
}

impl Signer<'_> {
    /// The query string that lets anyone send `r` until it expires.
    fn query(&self, r: &Request) -> String {
        let day = &self.stamp[..8];
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let names: Vec<&str> = r.headers.iter().map(|(k, _)| k.as_str()).collect();
        let names = names.join(";");
        // In name order, as the canonical request wants them.
        let query = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={}&X-Amz-Date={}&X-Amz-Expires={}&X-Amz-SignedHeaders={}",
            encode(&format!("{}/{scope}", self.key_id), false),
            self.stamp,
            self.expires,
            encode(&names, false)
        );
        let headers: String = r.headers.iter().map(|(k, v)| format!("{k}:{}\n", v.split_whitespace().collect::<Vec<_>>().join(" "))).collect();
        let canonical = format!("{}\n{}\n{query}\n{headers}\n{names}\nUNSIGNED-PAYLOAD", r.method, r.path);
        let to_sign = format!("AWS4-HMAC-SHA256\n{}\n{scope}\n{}", self.stamp, sha256_hex(canonical.as_bytes()));
        let key = [day, self.region, "s3", "aws4_request"].iter().fold(format!("AWS4{}", self.secret).into_bytes(), |k, part| mac(&k, part));
        format!("{query}&X-Amz-Signature={}", hex(&mac(&key, &to_sign)))
    }
}

fn text<'a>(m: &'a Map<String, Value>, k: &str) -> Result<Option<&'a str>, String> {
    match m.get(k) {
        None | Some(Value::Null) => Ok(None),
        // The value isn't in the message: it may be a secret in the wrong place.
        Some(Value::String(s)) if s.is_empty() || s.trim() != s || s.chars().any(char::is_control) => Err(format!("{k} is empty, or has spaces around it or control characters")),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{k} wants text")),
    }
}

/// `https://host[:port]` as (scheme and host, host).
fn endpoint(e: &str) -> Result<(String, String), String> {
    // The value isn't in the message: it may have a password in it.
    let wants = || "the store's endpoint is https://host, with no path, user or password".to_string();
    let u = url::Url::parse(e).map_err(|_| wants())?;
    let host = u.host_str().ok_or_else(wants)?;
    let plain = u.path() == "/" && u.query().is_none() && u.fragment().is_none() && u.username().is_empty() && u.password().is_none();
    if !matches!(u.scheme(), "https" | "http") || !plain {
        return Err(wants());
    }
    let host = match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    Ok((format!("{}://{host}", u.scheme()), host))
}

fn answer(body: &Value, now_ms: u64) -> Result<Value, String> {
    let m = body.as_object().ok_or("wants {\"store\" {..} \"key\" k \"size\" n}")?;
    let store = m.get("store").and_then(Value::as_object).ok_or("store wants {\"account\" \"bucket\" \"key-id\" \"secret\"}")?;
    let need = |k: &str| text(store, k)?.ok_or(format!("the store has no {k}"));
    let (base, host) = match (text(store, "account")?, text(store, "endpoint")?) {
        (Some(a), None) if a.bytes().all(|b| b.is_ascii_alphanumeric()) => endpoint(&format!("https://{a}.r2.cloudflarestorage.com"))?,
        (Some(_), None) => return Err("the store's account is R2's account id (letters and digits)".into()),
        (None, Some(e)) => endpoint(e)?,
        _ => return Err("the store wants an account (R2's) or an endpoint".into()),
    };
    let (bucket, key_id, secret) = (need("bucket")?, need("key-id")?, need("secret")?);
    if bucket.contains('/') {
        return Err("the store's bucket is a name, with no /".into());
    }
    let key = text(m, "key")?.ok_or("key wants the file's key")?;
    check_key(key)?;
    let size = whole(m, "size")?.ok_or("size wants the file's size in bytes")?;
    if size > MAX_SIZE {
        return Err(format!("size is {size} bytes, more than the {MAX_SIZE} (5 GiB) one PUT may send"));
    }
    let expires = whole(m, "expires")?.unwrap_or(900);
    if !(1..=MAX_EXPIRES).contains(&expires) {
        return Err(format!("expires is 1 to {MAX_EXPIRES} seconds"));
    }
    // What the client sends, exactly: the signature covers all of it.
    let kind = text(m, "type")?.unwrap_or("application/octet-stream");
    if !kind.is_ascii() || kind.len() > 255 {
        return Err("type is a content type: at most 255 ASCII characters".into());
    }
    let mut send = vec![("content-type".to_string(), kind.to_string())];
    if m.get("once").is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false))) {
        send.push(("if-none-match".into(), "*".into()));
    }
    if let Some(sha) = text(m, "sha256")? {
        if sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("sha256 is 64 hex digits, lower case".into());
        }
        send.push(("x-amz-meta-sha256".into(), sha.to_string()));
    }
    let mut headers = send.clone();
    headers.extend([("content-length".to_string(), size.to_string()), ("host".to_string(), host)]);
    headers.sort();
    let path = format!("/{}/{}", encode(bucket, false), encode(key, true));
    // utc_time is 2026-12-22T13:00:00.000Z; SigV4 has it without the marks.
    let stamp = format!("{}Z", utc_time(now_ms)[..19].replace(['-', ':'], ""));
    let signer = Signer { key_id, secret, region: text(store, "region")?.unwrap_or("auto"), stamp, expires };
    let query = signer.query(&Request { method: "PUT", path: path.clone(), headers: &headers });
    let send: Map<String, Value> = send.into_iter().map(|(k, v)| (k, json!(v))).collect();
    Ok(json!({"ok": true, "url": format!("{base}{path}?{query}"), "headers": send, "expires": now_ms / 1000 * 1000 + expires * 1000}))
}

/// The `upload-url` ask's answer. `now_ms` is the request's time.
pub fn perform(body: &Value, now_ms: u64) -> Value {
    answer(body, now_ms).unwrap_or_else(|e| failed(format!("upload-url: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in AWS's "Authenticating Requests: Using Query Parameters".
    #[test]
    fn signs_as_aws_does() {
        let s = Signer { key_id: "AKIAIOSFODNN7EXAMPLE", secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", region: "us-east-1", stamp: "20130524T000000Z".into(), expires: 86400 };
        let headers = [("host".to_string(), "examplebucket.s3.amazonaws.com".to_string())];
        let q = s.query(&Request { method: "GET", path: "/test.txt".into(), headers: &headers });
        assert!(q.ends_with("&X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"), "{q}");
    }

    fn ask() -> Value {
        json!({
            "store": {"account": "abc123", "bucket": "files", "key-id": "AKID", "secret": "s3cret/+"},
            "key": "blob/a b+日.wasm", "size": 35_000_000, "type": "application/wasm", "sha256": "ab".repeat(32), "once": true
        })
    }

    /// The signature is what botocore 1.x makes of the same request.
    #[test]
    fn a_put_to_r2() {
        let a = perform(&ask(), 1_766_400_000_999);
        assert_eq!(a["headers"], json!({"content-type": "application/wasm", "if-none-match": "*", "x-amz-meta-sha256": "ab".repeat(32)}));
        assert_eq!(a["expires"], json!(1_766_400_900_000u64));
        let url = a["url"].as_str().unwrap();
        assert!(url.starts_with("https://abc123.r2.cloudflarestorage.com/files/blob/a%20b%2B%E6%97%A5.wasm?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKID%2F20251222%2Fauto%2Fs3%2Faws4_request&X-Amz-Date=20251222T104000Z&X-Amz-Expires=900&X-Amz-SignedHeaders=content-length%3Bcontent-type%3Bhost%3Bif-none-match%3Bx-amz-meta-sha256&"), "{url}");
        assert!(url.ends_with("&X-Amz-Signature=5221918617a88c85077101d90fb531200c808c885ca86ef1e4e57ed1d6642daa"), "{url}");
    }

    #[test]
    fn says_what_is_wrong() {
        let with = |path: &[&str], v: Value| {
            let mut a = ask();
            let (last, up) = path.split_last().unwrap();
            up.iter().fold(&mut a, |m, k| &mut m[*k])[*last] = v;
            perform(&a, 0)
        };
        for (path, v, why) in [
            (&["store", "secret"][..], Value::Null, "the store has no secret"),
            (&["store", "account"], json!("a.b"), "account id"),
            (&["store", "account"], Value::Null, "an account (R2's) or an endpoint"),
            (&["store", "endpoint"], json!("https://x.com"), "an account (R2's) or an endpoint"),
            (&["store", "bucket"], json!("a/b"), "no /"),
            (&["key"], json!("a/../b"), "can't be empty, . or .."),
            (&["size"], Value::Null, "size in bytes"),
            (&["size"], json!(-1), "whole number"),
            (&["size"], json!((5u64 << 30) + 1), "5 GiB"),
            (&["type"], json!("a\r\nb: c"), "control characters"),
            (&["type"], json!("日"), "ASCII"),
            (&["store"], json!({"endpoint": "https://AKID:s3cret/+@x.com"}), "no path, user or password"),
            (&["sha256"], json!("AB"), "64 hex digits"),
            (&["expires"], json!(604_801), "1 to 604800"),
        ] {
            let a = with(path, v);
            assert_eq!(a["ok"], json!(false));
            let e = a["error"].as_str().unwrap();
            assert!(e.starts_with("upload-url: ") && e.contains(why), "{path:?}: {e}");
            assert!(!e.contains("s3cret"), "{e}");
        }
        assert_eq!(with(&["size"], json!(5.0))["ok"], json!(true));
        assert!(endpoint("https://x.com/path").is_err() && endpoint("ftp://x.com").is_err() && endpoint("https://u:p@x.com").is_err());
        assert_eq!(endpoint("http://127.0.0.1:9000").unwrap(), ("http://127.0.0.1:9000".into(), "127.0.0.1:9000".into()));
    }
}
