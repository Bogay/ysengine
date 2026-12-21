//! An update of a kept game package that fetches only what changed
//! (#915), for web/game-packs.js. The planning is the desktop's
//! (crates/gay-formats/src/load_archive/delta.rs); the page only fetches the ranges it
//! asks for, with fetch, and hands the bytes over.

use crate::engine_http as http;
use crate::load_archive::delta::{self, Limits, Source};
use serde_json::{Value, json};
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

/// What the page holds of a package: the most a package may unpack to.
const LIMITS: Limits = Limits { pack: crate::load_archive::MAX_TOTAL, total: crate::load_archive::MAX_TOTAL, fetch: crate::load_archive::MAX_TOTAL };

/// A `Content-Range` header (`bytes first-last/size`) as JSON text: `[first,
/// last, size]`, or `null` when it is not one.
#[wasm_bindgen(js_name = httpContentRange)]
pub fn content_range(header: &str) -> String {
    json!(http::range::content_range(header)).to_string()
}

/// The most bytes the first request asks for (the package's last bytes).
#[wasm_bindgen(js_name = deltaTail)]
pub fn tail() -> f64 {
    delta::TAIL as f64
}

/// One update in progress.
#[wasm_bindgen(js_name = GameDelta)]
pub struct GameDelta {
    delta: delta::Delta,
    done: Option<delta::Rebuilt>,
}

#[wasm_bindgen(js_class = GameDelta)]
impl GameDelta {
    /// For a package of `total` bytes whose last bytes are `tail`, asked for
    /// with hash `want`. `old` is JSON text of `{sha256 path}`: the kept copy's files.
    #[wasm_bindgen(constructor)]
    pub fn new(total: f64, tail: Vec<u8>, want: &str, old: &str) -> Result<GameDelta, JsError> {
        let old: Value = crate::load::load::<crate::load::Json>(old.as_bytes()).map_err(|e| JsError::new(&format!("old files: {e}")))?.0;
        let old: HashMap<String, String> = old.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
        let delta = delta::Delta::new(total as u64, tail, want, old, LIMITS).map_err(|e| JsError::new(&e))?;
        Ok(GameDelta { delta, done: None })
    }

    /// Go on with what was added: JSON text of `{"need" [[start end] ..]}`
    /// (fetch them, `add` each, step again), `{"done" true}` (`take` it), or
    /// `{"error" why}` (download the package whole).
    pub fn step(&mut self) -> String {
        match self.delta.step() {
            Ok(delta::Step::Need(r)) => json!({"need": r}),
            Ok(delta::Step::Done(r)) => {
                self.done = Some(r);
                json!({"done": true})
            }
            Err(e) => json!({"error": e}),
        }
        .to_string()
    }

    /// Bytes `start..` of the package.
    pub fn add(&self, start: f64, bytes: Vec<u8>) {
        self.delta.add(start as u64, bytes);
    }

    /// The finished update: `{files, index, signature, game, size, fetched}`,
    /// `files` as `[[path, oldPath | null, bytes | null, size, sha256] ..]`:
    /// a file of the kept copy (to check against its sha256), or fetched bytes.
    pub fn take(&mut self) -> js_sys::Object {
        let out = js_sys::Object::new();
        let set = |k: &str, v: &JsValue| {
            let _ = js_sys::Reflect::set(&out, &k.into(), v);
        };
        let Some(r) = self.done.take() else { return out };
        let files = js_sys::Array::new();
        for f in r.files {
            let row = js_sys::Array::new();
            row.push(&f.path.into());
            match f.source {
                Source::Old(p) => {
                    row.push(&p.into());
                    row.push(&JsValue::NULL);
                }
                Source::Bytes(b) => {
                    row.push(&JsValue::NULL);
                    row.push(&js_sys::Uint8Array::from(&b[..]));
                }
            }
            row.push(&(f.size as f64).into());
            row.push(&f.sha256.into());
            files.push(&row);
        }
        set("files", &files);
        set("index", &js_sys::Uint8Array::from(&r.index[..]));
        set("signature", &r.signature.map_or(JsValue::NULL, |s| String::from_utf8_lossy(&s).into_owned().into()));
        set("game", &r.game.to_string().into());
        set("size", &(r.size as f64).into());
        set("fetched", &(r.fetched as f64).into());
        out
    }
}
