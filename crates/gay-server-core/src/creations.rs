//! The `blob` ask's `creation` check: a player's creation (docs/creation.md) uploaded to this
//! server, read in the host by the rules every game reads one with, and written again without
//! anything its hashes don't cover (crates/gay-formats/src/creation.rs, `repack`).
//!
//! `{"blob" {"creation" handle}}` (`creation-check(handle)` in the prelude) answers `{"ok" true}`
//! with what creation.yaml says (`"game" "kind" "version" "title" "about" "author" "license"
//! "from"`, texts without the characters that turn the writing's direction), `"type"` of the data,
//! `"data-size"`, the number of `"assets"` and of the `"pictures"` among them, the hashes `"content"` and `"file"`, and the file to
//! keep, `"bytes"` in base64 of `"size"` bytes; or `{"ok" false "code" c "error" why}`, `c` one of
//! `too-big`, `damaged`, `not-creation` and `newer`. The data itself never enters YS.

use base64::Engine;
use gay_formats::creation::{self, Credit};
use serde_json::{Value as Json, json};

/// The answer for the uploaded file in `bytes`.
pub fn check(bytes: &[u8]) -> Json {
    let (bytes, c) = match creation::repack(bytes) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "code": e.code.name(), "error": e.why}),
    };
    let from: Vec<Json> = c
        .about
        .from
        .iter()
        .map(|s| {
            let mut out = credit(&s.credit);
            out["hash"] = json!(s.hash);
            out
        })
        .collect();
    let mut out = credit(&c.about.credit);
    out["ok"] = json!(true);
    out["game"] = json!(c.about.game);
    out["kind"] = json!(c.about.kind);
    out["version"] = json!(c.about.version);
    out["about"] = json!(c.about.about.as_deref().map(creation::shown));
    out["from"] = json!(from);
    out["type"] = json!(c.data_type.name());
    out["data-size"] = json!(c.data.len());
    out["assets"] = json!(c.assets.len());
    out["pictures"] = json!(c.pictures.len());
    out["content"] = json!(c.content);
    out["file"] = json!(c.file);
    out["size"] = json!(bytes.len());
    out["bytes"] = json!(base64::engine::general_purpose::STANDARD.encode(&bytes));
    out
}

fn credit(c: &Credit) -> Json {
    let shown = |t: &Option<String>| t.as_deref().map(creation::shown);
    json!({"title": shown(&c.title), "author": shown(&c.author), "license": c.license})
}

#[cfg(test)]
mod tests {
    use super::*;
    use gay_formats::creation::{About, DataType, Source};

    const PNG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0, 123, 64, 232, 221, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 0, 4, 255, 1, 7, 0, 1, 255, 226, 35, 158, 89, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];

    #[test]
    fn a_creation_is_read_and_written_again() {
        let hash = "sha256-kP5TFLow4fzfFLJZc8yfL9epLt5VzZBqqP+wG7EVRso=";
        let about = About {
            game: "a.example/toy".into(),
            kind: "level".into(),
            version: 2,
            credit: Credit { title: Some("one\u{202E}two".into()), ..Default::default() },
            about: None,
            from: vec![Source { hash: hash.into(), credit: Credit { author: Some("Bo".into()), ..Default::default() } }],
        };
        let (mut bytes, made) = creation::pack(&about, DataType::Txt, "hello", &vec![("assets/a.png".into(), PNG.to_vec())]).unwrap();
        let clean = bytes.clone();
        let a = check(&bytes);
        assert_eq!((&a["ok"], &a["title"], &a["version"], &a["type"]), (&json!(true), &json!("onetwo"), &json!(2), &json!("txt")));
        assert_eq!((&a["assets"], &a["pictures"], &a["data-size"], &a["content"], &a["file"]), (&json!(1), &json!(1), &json!(5), &json!(made.content), &json!(made.file)));
        assert_eq!(a["from"], json!([{"hash": hash, "title": null, "author": "Bo", "license": null}]));
        assert_eq!(a["bytes"], json!(base64::engine::general_purpose::STANDARD.encode(&clean)));
        assert_eq!(a["size"], json!(clean.len()));
        bytes.truncate(40);
        assert_eq!(check(&bytes)["code"], json!("damaged"));
        assert_eq!(check(b"hello")["ok"], json!(false));
    }
}
