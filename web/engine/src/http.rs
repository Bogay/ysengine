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

// The browser keeps a game package in memory and unpacks at most
// MAX_TOTAL of it, so a larger download is cut off at that size.
const _: () = assert!(http::Limits::BROWSER.game_pack == gay_formats::load_archive::MAX_TOTAL);

/// The limits the page keeps to while requests go out (a body's own are
/// [`HttpDownload`]'s): `{"max-in-flight" n "max-upload" bytes}`.
#[wasm_bindgen(js_name = httpLimits)]
pub fn http_limits() -> String {
    json!({"max-in-flight": http::MAX_IN_FLIGHT, "max-upload": http::MAX_UPLOAD}).to_string()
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

/// A checked request as web/http.js `send` takes it: `headers` as
/// `[name value]` pairs and `timeout` in seconds.
pub(crate) fn request_json(r: &http::Request) -> Value {
    json!({
        "id": r.id,
        "method": r.method.name(),
        "url": r.url,
        "body": r.body,
        "form": r.form,
        "headers": r.headers,
        "secrets": r.secrets,
        "timeout": r.timeout.as_secs_f64(),
        "image": r.image,
        "beside": r.beside,
        "pack": r.pack.as_ref().map(|p| json!({"name": p.name, "hash": p.hash, "game": p.game, "from": p.from})),
        "upload": r.upload.as_ref().map(http::upload_json),
    })
}

/// Check an http effect (JSON text) against the allow-list (JSON text of a
/// list of hosts, from [`http_hosts`]): `{"request" {id method url body
/// headers timeout}}` to send, with `headers` as `[name value]` pairs and
/// `timeout` in seconds, or `{"id" .. "answer" {..}}`, the answer it gets
/// at once. With `public_only` (a sandboxed game, web/sandbox.js), a
/// request to this machine or its network by name is refused too, as
/// `gay run --sandboxed` refuses it; a name that only resolves there is
/// not seen here, since a page is not told the address fetch reaches.
/// `page` is the folder the page is in: a path as `url` reads a file there
/// (`gay_http::beside_page`), but not for a sandboxed game.
#[wasm_bindgen(js_name = httpCheck)]
pub fn http_check(effect: &str, allow: &str, public_only: Option<bool>, page: Option<String>) -> Result<String, JsError> {
    let e = parse("http effect", effect)?;
    let allow: Vec<String> = serde_json::from_value(parse("http allow-list", allow)?)
        .map_err(|err| JsError::new(&format!("http allow-list: {err}")))?;
    let public = public_only.unwrap_or(false);
    Ok(match http::check_beside(&e, &allow, page.as_deref().filter(|_| !public)).and_then(|r| if public { http::refuse_local(&r.url).map(|()| r) } else { Ok(r) }) {
        Ok(r) => json!({"request": request_json(&r)}),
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
        method: http::Method::Get, // not read: `out` below keeps the request's own
        url: String::new(),
        body: None,
        form: r["form"].as_bool().unwrap_or(false),
        headers: pairs("headers"),
        secrets: pairs("secrets"),
        timeout: std::time::Duration::ZERO,
        image: None,
        pack: None,
        upload: None,
        release: None,
        public_only: false,
        beside: false,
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
/// forget it), `{"name" n "make" true}`, or `{"error" ..}`.
#[wasm_bindgen(js_name = secretSet)]
pub fn secret_set(effect: &str) -> Result<String, JsError> {
    let e = parse("secret effect", effect)?;
    Ok(match http::secret_effect(&e) {
        Ok((name, http::Change::Keep(value))) => json!({"name": name, "value": value, "most": http::MAX_SECRETS}),
        Ok((name, http::Change::Forget)) => json!({"name": name, "value": null, "most": http::MAX_SECRETS}),
        Ok((name, http::Change::Make)) => json!({"name": name, "make": true, "most": http::MAX_SECRETS}),
        Err(err) => json!({"error": err}),
    }
    .to_string())
}

/// The content type of a file called `name`, for the File of an fs `handle`
/// (web/fs.js), as a desktop upload gives it.
#[wasm_bindgen(js_name = httpFileType)]
pub fn http_file_type(name: &str) -> String {
    http::guess_type(name).to_string()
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

/// One response body as fetch reads it (crates/gay-http/src/download.rs,
/// the desktop's own machine): web/http.js hands over the status and size,
/// then each chunk, and stops when told to; the limits, progress and every
/// error's wording are the desktop's.
#[wasm_bindgen(js_name = HttpDownload)]
pub struct HttpDownload(Option<http::Download>);

#[wasm_bindgen(js_class = HttpDownload)]
impl HttpDownload {
    /// For a checked request (JSON text, from [`http_check`]). `limits`
    /// (JSON text of `{response image pack game_pack}`, for tests) replaces
    /// the browser's own.
    #[wasm_bindgen(constructor)]
    pub fn new(request: &str, limits: Option<String>) -> Result<HttpDownload, JsError> {
        let r = parse("http request", request)?;
        let kind = match (r["image"].as_str(), r["pack"].as_object()) {
            (Some(name), _) => http::Kind::Image(name.to_string()),
            (None, Some(p)) => http::Kind::Pack {
                name: p.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                hash: p.get("hash").and_then(Value::as_str).map(str::to_string),
                game: p.get("game").and_then(Value::as_bool).unwrap_or(false),
            },
            (None, None) => http::Kind::Text,
        };
        let limits = match limits {
            Some(text) => {
                let v = parse("download limits", &text)?;
                let n = |k: &str| v[k].as_u64().ok_or_else(|| JsError::new(&format!("download limits: no {k}")));
                http::Limits { response: n("response")?, image: n("image")?, pack: n("pack")?, game_pack: n("game_pack")? }
            }
            None => http::Limits::BROWSER,
        };
        let timeout = std::time::Duration::from_secs_f64(r["timeout"].as_f64().unwrap_or(0.0).clamp(0.0, 1e9));
        Ok(HttpDownload(Some(http::Download::of(kind, timeout, &limits))))
    }

    /// The status and the `content-length` (when the server gave one):
    /// true to read the body, false to cancel it and finish.
    pub fn head(&mut self, status: u16, length: Option<f64>) -> bool {
        let length = length.filter(|n| n.is_finite() && *n >= 0.0).map(|n| n as u64);
        self.0.as_mut().is_some_and(|d| d.head(status, length) == http::Step::More)
    }

    /// The next bytes: true to read on, false to cancel and finish.
    pub fn chunk(&mut self, bytes: &[u8]) -> bool {
        self.0.as_mut().is_some_and(|d| d.chunk(bytes) == http::Step::More)
    }

    /// The read failed: it timed out, or fetch said why (`text`).
    pub fn fail(&mut self, timeout: bool, text: &str) {
        if let Some(d) = self.0.as_mut() {
            d.fail(if timeout { http::Failure::Timeout } else { http::Failure::Transport(text.to_string()) });
        }
    }

    /// `{got, size}` (size null when the server gave none): what
    /// `input.http-progress` shows.
    pub fn progress(&self) -> String {
        let (got, size) = self.0.as_ref().map_or((0, None), |d| d.progress());
        json!({"got": got, "size": size}).to_string()
    }

    /// What came: `{answer}` (JSON text) to give the game as it is,
    /// `{status, image, bytes}` for the renderer to decode, or `{status,
    /// pack: {name, hash, game}, bytes}` for the page to check and mount.
    pub fn finish(&mut self) -> js_sys::Object {
        let out = js_sys::Object::new();
        let set = |k: &str, v: &JsValue| {
            let _ = js_sys::Reflect::set(&out, &k.into(), v);
        };
        match self.0.take().map(http::Download::finish) {
            None => set("answer", &http::failed("the download was finished already").to_string().into()),
            Some(http::Done::Answer(v)) => set("answer", &v.to_string().into()),
            Some(http::Done::Image { status, name, bytes }) => {
                set("status", &status.into());
                set("image", &name.into());
                set("bytes", &js_sys::Uint8Array::from(&bytes[..]));
            }
            Some(http::Done::Pack(p)) => {
                set("status", &p.status.into());
                let pack = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&pack, &"name".into(), &p.name.into());
                let _ = js_sys::Reflect::set(&pack, &"hash".into(), &p.hash.map_or(JsValue::NULL, Into::into));
                set("pack", &pack);
                set("bytes", &js_sys::Uint8Array::from(&p.bytes[..]));
            }
            Some(http::Done::Spooled { .. }) => set("answer", &http::failed("the page keeps no spooled downloads").to_string().into()),
        }
        out
    }
}

/// An `"as" "pack"` response (its status, the name and pinned hash the
/// game gave, and its bytes), checked as the desktop checks it
/// (crates/gay-core/src/pack_check.rs): `{answer, files}`, the game's answer as JSON text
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
/// desktop checks it (crates/gay-core/src/pack_check.rs check_game): `{answer,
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

/// A game package rebuilt from an update's parts (web/game-packs.js), checked as
/// [`http_game_pack`] checks a download: `files` is `[[path, bytes] ..]`
/// with the package's `.gay/index.yaml` and `.gay/signature.json`, `size` the
/// package's size. The same `{answer, files, signature}`.
#[wasm_bindgen(js_name = httpGameFiles)]
pub fn http_game_files(status: u16, name: String, hash: Option<String>, files: js_sys::Array, size: f64) -> Result<js_sys::Object, JsError> {
    let mut list = Vec::new();
    for row in files.iter() {
        let row = js_sys::Array::from(&row);
        let path = row.get(0).as_string().ok_or_else(|| JsError::new("a file's path"))?;
        list.push((path, js_sys::Uint8Array::new(&row.get(1)).to_vec()));
    }
    let out = js_sys::Object::new();
    let files = js_sys::Array::new();
    let mut signature = JsValue::NULL;
    let answer = match crate::pack_check::check_game_files(name, hash, status, size as usize, list) {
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
    };
    let _ = js_sys::Reflect::set(&out, &"answer".into(), &answer.to_string().into());
    let _ = js_sys::Reflect::set(&out, &"files".into(), &files);
    let _ = js_sys::Reflect::set(&out, &"signature".into(), &signature);
    Ok(out)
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
