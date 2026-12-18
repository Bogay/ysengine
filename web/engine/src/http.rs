//! The checks and answers of `http` effects (src/http.rs, compiled
//! unchanged) for web/http.js, which only sends the checked requests with
//! fetch. The desktop and the browser so check the allow-list, the URL, the
//! headers, the body and the timeout with the very same code, the code the
//! sandbox property tests (crates/gay/src/sandbox_tests.rs) cover.
//!
//! Everything goes in and out as JSON text.

use crate::engine_http as http;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn parse(what: &str, text: &str) -> Result<Value, JsError> {
    serde_json::from_str(text).map_err(|e| JsError::new(&format!("{what}: {e}")))
}

/// A game package (`"as" "pack" "game" true`) larger than this fails in the
/// browser. The page keeps it in memory, not on disk as the desktop does
/// (`MAX_GAME_PACK`), and unpacks at most 64 MiB of it anyway
/// (gay-formats load_archive `MAX_TOTAL`).
const MAX_WEB_GAME_PACK: u64 = 64 << 20;

/// The limits the page keeps to while a request is out:
/// `{"max-in-flight" n "max-response" bytes "max-image" bytes "max-pack" bytes
/// "max-game-pack" bytes "max-upload" bytes}`.
#[wasm_bindgen(js_name = httpLimits)]
pub fn http_limits() -> String {
    json!({"max-in-flight": http::MAX_IN_FLIGHT, "max-response": http::MAX_RESPONSE, "max-image": http::MAX_IMAGE, "max-pack": http::MAX_PACK, "max-game-pack": MAX_WEB_GAME_PACK, "max-upload": http::MAX_UPLOAD}).to_string()
}

/// config `http` (JSON text; `null` when it has none): `{"hosts" [..]
/// "warnings" [..]}`, the allow-list and what was wrong with it.
#[wasm_bindgen(js_name = httpHosts)]
pub fn http_hosts(config: &str) -> Result<String, JsError> {
    let v = parse("config http", config)?;
    let mut warnings = Vec::new();
    let hosts = http::host_list(Some(&v), &mut |w| warnings.push(format!("config: {w}")));
    Ok(json!({"hosts": hosts, "warnings": warnings}).to_string())
}

/// config `servers` (JSON text; `null` when it has none) with the page's
/// overrides (JSON text of `[[name url] ..]`, from `?server.NAME=URL`):
/// `{"servers" {..} "hosts" [..] "warnings" [..]}`: what init sees as
/// env.servers, and the hosts they add to the http allow-list.
#[wasm_bindgen(js_name = httpServers)]
pub fn http_servers(config: &str, overrides: &str) -> Result<String, JsError> {
    let v = parse("config servers", config)?;
    let o: Vec<(String, String)> = serde_json::from_value(parse("server overrides", overrides)?).map_err(|e| JsError::new(&format!("server overrides: {e}")))?;
    let mut warnings = Vec::new();
    let servers = http::servers(Some(&v), &o, &mut |w| warnings.push(format!("config: {w}")));
    let hosts = http::server_hosts(&servers);
    Ok(json!({"servers": servers, "hosts": hosts, "warnings": warnings}).to_string())
}

/// Check an http effect (JSON text) against the allow-list (JSON text of a
/// list of hosts, from [`http_hosts`]): `{"request" {id post url body
/// headers timeout}}` to send, with `headers` as `[name value]` pairs and
/// `timeout` in seconds, or `{"id" .. "answer" {..}}`, the answer it gets
/// at once.
#[wasm_bindgen(js_name = httpCheck)]
pub fn http_check(effect: &str, allow: &str) -> Result<String, JsError> {
    let e = parse("http effect", effect)?;
    let allow: Vec<String> = serde_json::from_value(parse("http allow-list", allow)?)
        .map_err(|err| JsError::new(&format!("http allow-list: {err}")))?;
    Ok(match http::check(&e, &allow) {
        Ok(r) => json!({"request": {
            "id": r.id,
            "post": r.post,
            "url": r.url,
            "body": r.body,
            "form": r.form,
            "headers": r.headers,
            "secrets": r.secrets,
            "timeout": r.timeout.as_secs_f64(),
            "image": r.image,
            "pack": r.pack.as_ref().map(|p| json!({"name": p.name, "hash": p.hash, "game": p.game})),
            "upload": r.upload.as_ref().map(http::upload_json),
        }}),
        Err(answer) => json!({"id": http::request_id(&e), "answer": answer}),
    }
    .to_string())
}

/// Fill a checked request's secret headers (JSON text of the request from
/// [`http_check`], and of the game's secrets, `{name: value}`) as it goes
/// out: `{"request" ..}` to send, or `{"answer" ..}` when a secret is missing.
#[wasm_bindgen(js_name = httpFill)]
pub fn http_fill(request: &str, secrets: &str) -> Result<String, JsError> {
    let r = parse("http request", request)?;
    let secrets: std::collections::BTreeMap<String, String> = serde_json::from_value(parse("secrets", secrets)?).unwrap_or_default();
    let pairs = |k: &str| -> Vec<(String, String)> { serde_json::from_value(r[k].clone()).unwrap_or_default() };
    let mut req = http::Request {
        id: r["id"].as_str().unwrap_or("http").to_string(),
        post: r["post"].as_bool().unwrap_or(false),
        url: String::new(),
        body: None,
        form: r["form"].as_bool().unwrap_or(false),
        headers: pairs("headers"),
        secrets: pairs("secrets"),
        timeout: std::time::Duration::ZERO,
        image: None,
        pack: None,
        upload: None,
        public_only: false,
    };
    Ok(match http::fill_secrets(&mut req, &|n| secrets.get(n).cloned()) {
        Ok(()) => {
            let mut out = r.clone();
            out["headers"] = json!(req.headers);
            out["secrets"] = json!([]);
            json!({"request": out})
        }
        Err(answer) => json!({"answer": answer}),
    }
    .to_string())
}

/// A `secret` effect (JSON text) checked: `{"name" n "value" v}` (v nil to
/// forget it), or `{"error" ..}`.
#[wasm_bindgen(js_name = secretSet)]
pub fn secret_set(effect: &str) -> Result<String, JsError> {
    let e = parse("secret effect", effect)?;
    Ok(match http::secret_effect(&e) {
        Ok((name, value)) => json!({"name": name, "value": value, "most": http::MAX_SECRETS}),
        Err(err) => json!({"error": err}),
    }
    .to_string())
}

/// The answer (JSON text) for a response's status and text.
#[wasm_bindgen(js_name = httpAnswer)]
pub fn http_answer(status: u16, text: &str) -> String {
    http::answer(status, text).to_string()
}

/// The answer (JSON text) for a request that never got a response.
#[wasm_bindgen(js_name = httpFailed)]
pub fn http_failed(msg: &str) -> String {
    http::failed(msg).to_string()
}

/// An `"as" "pack"` response (its status, the name and pinned hash the
/// game gave, and its bytes), checked as the desktop checks it
/// (crates/gay/src/packages/pack_check.rs): `{answer, files}`, the game's answer as JSON text
/// and, when it passed, the pack's files as `[[path, bytes] ..]` for the
/// page to serve as `pack://<name>/...` (web/engine.js mountPack).
#[wasm_bindgen(js_name = httpPack)]
pub fn http_pack(status: u16, name: String, hash: Option<String>, bytes: Vec<u8>) -> js_sys::Object {
    let out = js_sys::Object::new();
    let files = js_sys::Array::new();
    let answer = if !(200..300).contains(&status) {
        http::answer(status, &String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]))
    } else {
        match crate::pack_check::check(name, hash, status, bytes) {
            Ok(((_, kept, _), answer)) => {
                for (path, b) in kept {
                    let pair = js_sys::Array::new();
                    pair.push(&path.into());
                    pair.push(&js_sys::Uint8Array::from(&b[..]));
                    files.push(&pair);
                }
                answer
            }
            Err(e) => json!({"ok": false, "status": status, "error": format!("http: the pack: {e}")}),
        }
    };
    let _ = js_sys::Reflect::set(&out, &"answer".into(), &answer.to_string().into());
    let _ = js_sys::Reflect::set(&out, &"files".into(), &files);
    out
}

/// A game package's response (`"as" "pack" "game" true`), checked as the
/// desktop checks it (src/packages/pack_check.rs check_game): `{answer,
/// files, signature}`, the game's answer as JSON text without the
/// signature's verdict (web/engine.js adds it, see [`game_signature_did`]),
/// and when it passed the package's files as `[[path, bytes] ..]` and its
/// `.gay/signature.json` text (or null).
#[wasm_bindgen(js_name = httpGamePack)]
pub fn http_game_pack(status: u16, name: String, hash: Option<String>, bytes: Vec<u8>) -> js_sys::Object {
    let out = js_sys::Object::new();
    let files = js_sys::Array::new();
    let mut signature = JsValue::NULL;
    let answer = if !(200..300).contains(&status) {
        http::answer(status, &String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]))
    } else {
        match crate::pack_check::check_game(name, hash, status, bytes) {
            Ok(g) => {
                for (path, b) in g.files {
                    let pair = js_sys::Array::new();
                    pair.push(&path.into());
                    pair.push(&js_sys::Uint8Array::from(&b[..]));
                    files.push(&pair);
                }
                if let Some(s) = g.signature {
                    signature = String::from_utf8_lossy(&s).into_owned().into();
                }
                g.answer
            }
            Err(e) => json!({"ok": false, "status": status, "error": format!("http: the game package: {e}")}),
        }
    };
    let _ = js_sys::Reflect::set(&out, &"answer".into(), &answer.to_string().into());
    let _ = js_sys::Reflect::set(&out, &"files".into(), &files);
    let _ = js_sys::Reflect::set(&out, &"signature".into(), &signature);
    out
}

/// Where to fetch the DID document of a game package's signer, from its
/// `.gay/signature.json` text: `{"url" ..}`, or `{"verdict" ..}` when the
/// signature can't be read (or names no did:web domain).
#[wasm_bindgen(js_name = gameSignatureDid)]
pub fn game_signature_did(signature: &str) -> String {
    match crate::pack_check::read_signature(signature.as_bytes()) {
        Err(v) => json!({"verdict": v}),
        Ok(s) => match crate::pack_check::did_url(&s.did) {
            Ok(url) => json!({"url": url}),
            Err(why) => json!({"verdict": crate::pack_check::verdict(&s, &s.hash, Err(why))}),
        },
    }
    .to_string()
}

/// The verdict (JSON text) on a game package's signature for files with
/// `hash`, given its signer's DID document text (`doc`), or why it could
/// not be fetched (`why`).
#[wasm_bindgen(js_name = gameSignatureVerdict)]
pub fn game_signature_verdict(signature: &str, hash: &str, doc: Option<String>, why: Option<String>) -> String {
    let s = match crate::pack_check::read_signature(signature.as_bytes()) {
        Ok(s) => s,
        Err(v) => return v.to_string(),
    };
    let doc = match (doc, why) {
        (Some(text), _) => crate::load::load::<crate::load::Json>(text.as_bytes()).map(|j| j.0).map_err(|e| format!("{}'s DID document: {e}", s.did)),
        (None, why) => Err(why.unwrap_or_else(|| format!("{}'s DID document could not be fetched", s.did))),
    };
    crate::pack_check::verdict(&s, hash, doc).to_string()
}
