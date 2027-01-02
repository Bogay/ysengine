//! One fuzz case per kind of outside input ([`InputKind`], crates/gay-formats/src/load.rs).
//!
//! [`run`] takes any bytes and runs them through the engine's own loader and
//! then what the engine does with the result: the prelude for YS-side files
//! (scenes, particles, rich text...), the relay's decoder, the mesh loader.
//! Errors are fine; a panic is a bug, and so is a [`Finding`]: an answer a
//! case can check, such as a checker (`particle-check`, `anim-check`,
//! `rich-parse`...) that throws instead of listing problems, or a file its
//! checker passed that then fails to run.
//!
//! The `match` in [`run`] has no `_` arm: a new [`InputKind`] doesn't
//! compile until it has a case here, a target in fuzz/ and seeds in
//! [`seeds`] (tests/cases.rs checks the target). fuzz/README.md says how to
//! run them; `cargo test -p gay-fuzz-cases` runs every seed and every saved
//! crash (`fuzz/regressions/<target>/`) on stable.

pub use gay_formats::load;
pub use gay_formats::load_media;
use gay_render::atlas;
use gay_render::mesh;
use gay_render::fonts;
use gay_render::shaping;
use gay_formats::auth;
use gay_formats::wire;
use gay_formats::version;
pub use gay_formats::pack_exports;
use gay_formats::plugin_manifest;
pub use gay_formats::load_archive;
use gay_formats::package;

#[path = "../../gay-server-core/src/config.rs"]
#[allow(dead_code, reason = "gay-server-core's file; the fuzz cases use only its parser")]
mod server_config;
#[path = "../../gay-server-core/src/script_test.rs"]
#[allow(dead_code, reason = "gay-server-core's file; the fuzz cases use only its parser")]
mod script_test;
#[path = "../../gay-server-core/src/router.rs"]
#[allow(dead_code, reason = "gay-server-core's file; the fuzz cases use only its parser")]
mod router;

pub use load::InputKind;
use load::{load, FsInput, FsRead, HttpAnswer, Json, LspMessage, NetMessage, Recording, RemoteMessage, SourceLine, Yaml};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// A fuzz case's check that failed: not a panic, but as much a bug.
#[derive(Debug)]
pub struct Finding(pub String);

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

// Game code runs under the engine's memory limit (crates/gay-core/src/game/
// set_memory_limit), which needs the counting allocator the engine has: a
// runaway program stops with an error instead of taking all memory.
#[global_allocator]
static GLOBAL: gay_ys_host::gay_ys::mem::Counting<std::alloc::System> = gay_ys_host::gay_ys::mem::Counting(std::alloc::System);

/// Inputs bigger than this are skipped: runs stay fast and crashes small.
pub const MAX_INPUT: usize = 64 << 10;

/// Run `data` through the case for `kind`.
pub fn run(kind: InputKind, data: &[u8]) -> Result<(), Finding> {
    if data.len() > MAX_INPUT {
        return Ok(());
    }
    if gay_ys_host::gay_ys::mem::limit().is_none() {
        gay_ys_host::gay_ys::mem::set_limit(Some(gay_ys_host::MEMORY_LIMIT_MB << 20));
    }
    // A panic the loader catches (load::catching) is an error, as in the
    // engine: let it pass libFuzzer's hook, which aborts on any panic.
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let outer = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !load::is_catching() {
                outer(info)
            }
        }));
    });
    let text = || std::str::from_utf8(data).ok();
    match kind {
        InputKind::Ys => {
            let Some(src) = text() else { return Ok(()) };
            let _ = gay_ys_front::read(src);
            let _ = gay_ys_front::compile(src);
            let _ = gay_ys_front::compile_blocks_mapped(src);
        }
        InputKind::Clojure => {
            let Some(src) = text() else { return Ok(()) };
            let _ = gay_ys_host::gay_ys::reader::read_all_with_positions(src, 0);
            let _ = gay_ys_host::gay_ys::reader::read_all_with_offsets(src);
        }
        InputKind::Eval => {
            let Some(src) = text().filter(|s| s.len() <= 4096) else { return Ok(()) };
            let mut ys = gay_ys_host::Instance::new();
            let _ = big_stack(|| ys.eval_within(src, 20.0));
        }
        InputKind::Code => code(data),
        InputKind::LintConfig => lint_config(data)?,
        InputKind::Lsp => {
            let mut r = std::io::Cursor::new(data);
            for _ in 0..16 {
                match load::<LspMessage>(&mut r) {
                    Ok(LspMessage(None)) | Err(_) => break,
                    Ok(LspMessage(Some(_))) => {}
                }
            }
        }
        InputKind::Scene => {
            // A save over a scene file reads its key order and cuts its text up (crates/gay-core/src/fs_check.rs rewrite_over).
            let text = std::str::from_utf8(data).ok();
            let _ = text.and_then(load::yaml_order);
            let Some(d) = yaml(data) else { return Ok(()) };
            for changed in [json!({"entities": [{"id": "a", "pos": [1, 2]}], "size": [3, 4]}), json!({"entities": d.get("entities")}), json!([d])] {
                let _ = text.and_then(|t| gay_formats::yaml_patch::patch_yaml(t, &changed));
            }
            let _ = ys_call("fuzz-scene", &[game_env("scenes", d), json!("f")]);
        }
        InputKind::Prefab => {
            let Some(d) = yaml(data) else { return Ok(()) };
            let scene = json!({"entities": [{"prefab": "f"}, {"id": "b", "prefab": "f", "pos": [3, 4], "look": {"sprite": "s", "w": 4, "h": 4}}]});
            let mut env = game_env("prefabs", d);
            env["scenes"] = json!({"f": scene});
            let _ = ys_call("fuzz-scene", &[env, json!("f")]);
        }
        InputKind::Animation => {
            let Some(d) = yaml(data) else { return Ok(()) };
            checked("fuzz-anim-check", "fuzz-anim-run", &d)?;
            // And a scene look that plays it.
            // And played by a scene: a look's anim, or an entity's player.
            for e in [json!({"id": "a", "look": {"sprite": "s", "anim": "f"}}), json!({"id": "b", "anim": {"clip": "f"}})] {
                let mut env = game_env("animations", d.clone());
                env["scenes"] = json!({"f": {"entities": [e]}});
                let _ = ys_call("fuzz-scene", &[env, json!("f")]);
            }
        }
        InputKind::Tileset => {
            let Some(d) = yaml(data) else { return Ok(()) };
            checked("fuzz-tileset-check", "fuzz-tileset-run", &d)?;
            let layer = json!({"tilemap": "g", "tileset": "f", "rows": ["ab", "ba"], "legend": {"a": "x", "b": "y"}});
            let mut env = game_env("tilesets", d);
            env["scenes"] = json!({"f": {"layers": [layer]}});
            let _ = ys_call("fuzz-scene", &[env, json!("f")]);
        }
        InputKind::Particles => {
            let Some(d) = yaml(data) else { return Ok(()) };
            checked("fuzz-particle-check", "fuzz-particle-run", &d)?;
            // Then as the renderer draws it: the prelude's registry entry
            // (a system, or {"error" ..}) through gay-particles at a few ages.
            if let Ok(reg) = ys_call("fuzz-particle-registry", &[d]) {
                let mut lib = gay_particles::Library::new();
                lib.set(&reg);
                for (t, extra) in [(0.0, json!({})), (0.7, json!({"burst": 3})), (4.0, json!({"rot": 1, "scale": 2}))] {
                    let mut cmd = json!({"particles": "f", "t": t, "seed": 7, "x": 10, "y": 20});
                    cmd.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                    let _ = lib.expand(&cmd, 1.0);
                }
            }
        }
        InputKind::Vfx => {
            let Some(d) = yaml(data) else { return Ok(()) };
            checked("fuzz-vfx-check", "fuzz-vfx-run", &d)?;
        }
        InputKind::InputMap => {
            let Some(d) = yaml(data) else { return Ok(()) };
            let _ = ys_call("fuzz-input-map", &[d]);
        }
        InputKind::Lang => {
            let Some(d) = yaml(data) else { return Ok(()) };
            lang(d);
        }
        InputKind::Yarn => yarn(data),
        InputKind::Story => story(data),
        InputKind::Markdown => markdown(data),
        InputKind::PluginCall => plugin_call(data),
        InputKind::WasmModule => wasm_module(data),
        InputKind::WasmAnswer => wasm_answer(data)?,
        InputKind::Csv => csv(data),
        InputKind::PluginManifest => plugin(data)?,
        InputKind::PackageLock => package_lock(data)?,
        InputKind::PackageArchive => package_archive(data)?,
        InputKind::Registry => registry(data)?,
        InputKind::ServerConfig => {
            let Some(d) = yaml(data) else { return Ok(()) };
            if let Ok(c) = server_config::check_config(&d) {
                // A schedule's next run matches it, and reads back the same.
                for cron in &c.cron {
                    let again = server_config::Cron::parse(&cron.expr).map_err(|e| Finding(format!("cron {:?} doesn't read back: {e}", cron.expr)))?;
                    if again != *cron {
                        return Err(Finding(format!("cron {:?} reads back differently", cron.expr)));
                    }
                    if let Some(t) = cron.next(1_796_202_420)
                        && !cron.matches(t)
                    {
                        return Err(Finding(format!("cron {:?}: next gave {t}, which doesn't match", cron.expr)));
                    }
                }
            }
        }
        InputKind::ServerTest => {
            let Some(d) = yaml(data) else { return Ok(()) };
            let _ = server_config::check_tests("t.yaml", &d);
        }
        InputKind::ScriptTest => {
            let Some(d) = yaml(data) else { return Ok(()) };
            let _ = script_test::check_tests("t.test.yaml", &d);
        }
        InputKind::ServerRequest => server_request(data)?,
        InputKind::ServerCookies => server_cookies(data)?,
        InputKind::DevVars => dev_vars(data)?,
        InputKind::ServerMultipart => server_multipart(data)?,
        InputKind::ServerRange => server_range(data)?,
        InputKind::PasswordHash => password_hash(data)?,
        InputKind::Jwks => jwks(data)?,
        InputKind::Passkey => passkey(data)?,
        InputKind::Schema => schema(data)?,
        InputKind::TlsPem => {
            // Each block read back from its own text gives the same block.
            use base64::Engine;
            let Ok(load::Pem(blocks)) = load::<load::Pem>(data) else { return Ok(()) };
            for (label, der) in &blocks {
                let text = format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", base64::engine::general_purpose::STANDARD.encode(der));
                let again = load::<load::Pem>(text.as_bytes()).map_err(|e| Finding(format!("a PEM block doesn't read back: {e}")))?;
                if again.0 != [(label.clone(), der.clone())] {
                    return Err(Finding(format!("PEM block {label} reads back different")));
                }
            }
        }
        InputKind::ServerBundle => {
            // What read reads back the same when written again; no name leaves the app folder.
            let Ok(load::ServerBundle(files)) = load::<load::ServerBundle>(data) else { return Ok(()) };
            let mut body = load::BUNDLE_MAGIC.to_vec();
            for (name, bytes) in &files {
                if name.starts_with('/') || name.split('/').any(|p| p == ".." || p.is_empty()) {
                    return Err(Finding(format!("a bundle file name leaves the app: {name:?}")));
                }
                body.extend_from_slice(&(name.len() as u32).to_le_bytes());
                body.extend_from_slice(name.as_bytes());
                body.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                body.extend_from_slice(bytes);
            }
            let len = body.len() as u64;
            body.extend_from_slice(&len.to_le_bytes());
            body.extend_from_slice(load::BUNDLE_TRAILER);
            let again = load::<load::ServerBundle>(&body[..]).map_err(|e| Finding(format!("a bundle doesn't read back: {e}")))?;
            if again.0 != files {
                return Err(Finding("a bundle reads back different".into()));
            }
        }
        InputKind::GameData | InputKind::Save => {
            // The desktop's secrets file (crates/gay-desktop/src/secrets.rs): a sealed one always
            // has room for its tag.
            if let Ok(load::SecretsFile::Sealed { data: d, .. }) = load::<load::SecretsFile>(data)
                && d.len() < 16
            {
                return Err(Finding("a sealed secrets file read with data shorter than its tag".into()));
            }
            let Ok(Json(d)) = load::<Json>(data) else { return Ok(()) };
            let _ = ys_call("fuzz-save", &[d]);
        }
        InputKind::Atlas => {
            let Ok(Json(d)) = load::<Json>(data) else { return Ok(()) };
            let _ = atlas::parse_atlas(&d);
        }
        InputKind::Mesh => {
            // The first byte picks the file kind; every file the mesh asks
            // for (.mtl, .bin) reads the same bytes.
            let Some((&k, rest)) = data.split_first() else { return Ok(()) };
            let file = ["m.obj", "m.gltf", "m.glb"][k as usize % 3];
            let mut read = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(Some(rest.to_vec())) };
            let _ = mesh::load(file, &mut read);
        }
        InputKind::MeshVerts => {
            let Ok(Json(d)) = load::<Json>(data) else { return Ok(()) };
            if let Ok(v) = load::<load::MeshVerts>(&d) {
                // Whatever passed makes a mesh with every index in range.
                let m = mesh::MeshData::from_verts(&v);
                if m.indices.iter().any(|&i| i as usize >= m.verts.len()) {
                    return Err(Finding("a made mesh has an index out of range".into()));
                }
            }
        }
        InputKind::Image => {
            let _ = load::<load_media::Png>(data);
            let _ = load::<load_media::NetImage>(data);
            use base64::Engine;
            let _ = load::<load_media::ImageMake>(&json!({"image-make": "a", "bytes": base64::engine::general_purpose::STANDARD.encode(data)}));
            if let Ok(p) = load::<load_media::CleanPicture>((data, 32)) {
                // A clean picture is clean: cleaned again it is the same file.
                let again = load::<load_media::CleanPicture>((&p.png, 32)).map_err(|e| Finding(format!("a clean picture doesn't read: {e}")))?;
                if again.png != p.png || p.size.0.max(p.size.1) > 32 {
                    return Err(Finding(format!("a clean picture of {:?} isn't clean", p.size)));
                }
                // What the engine writes, a creation takes.
                gay_formats::creation::check_picture(&p.png).map_err(|e| Finding(format!("a creation refuses a clean picture: {e}")))?;
            }
        }
        InputKind::Qr => {
            let _ = load::<load_media::QrCodes>(data);
            // The same bytes as a square of dark and light, three pixels to each and with a light border: few
            // changed pictures are still pictures.
            let n = (data.len().min(4096) * 8).isqrt() as u32;
            let grey = image::GrayImage::from_fn((n + 8) * 3, (n + 8) * 3, |x, y| {
                let (x, y) = ((x / 3).wrapping_sub(4), (y / 3).wrapping_sub(4));
                let i = (y.wrapping_mul(n)).wrapping_add(x);
                let dark = x < n && y < n && data[i as usize / 8] >> (i % 8) & 1 == 1;
                image::Luma([if dark { 20 } else { 235 }])
            });
            if let Err(e) = load_media::QrCodes::in_grey(&grey) {
                return Err(Finding(format!("a QR code wasn't read: {e}")));
            }
        }
        InputKind::Creation => creation(data)?,
        InputKind::Font => {
            if let Ok(load_media::Font(f)) = load::<load_media::Font>(data.to_vec()) {
                let _ = fonts::metrics(&f);
                for c in ['A', 'g', '中', '\u{0}', '😀'] {
                    let _ = fonts::rasterize(&f, c, 24.0);
                    let _ = fonts::advance(&f, c);
                }
            }
            // The same bytes for shaping: whatever loads must shape.
            if let Ok(f) = shaping::Face::new(data.to_vec()) {
                for text in ["AV fi", "a\u{4E2D}b", "\u{5D0}\u{5D1} ab", "\u{627}\u{644}\u{639}", "e\u{301}\u{200D}x"] {
                    let _ = shaping::shape_line(&[&f], text, &[]);
                }
            }
            // A face of a collection, as the editor's font fallback reads one.
            for face in [load_media::Face::Index(0), load_media::Face::Index(1), load_media::Face::Family("PingFang TC")] {
                if let Ok(load_media::FontFace(f)) = load::<load_media::FontFace>((data.to_vec(), face)) {
                    let _ = fonts::rasterize_in_cell(&f, '中', 24.0, 1.0);
                }
            }
        }
        InputKind::Sound => {
            let r = std::io::Cursor::new(data.to_vec());
            if let Ok(load_media::Sound(s)) = load::<load_media::Sound<_>>(r) {
                // Decoding happens as it plays.
                for _ in s.take(1 << 16) {}
            }
            // Kept whole (a short one), and opened part-way through, as the
            // desktop mixer does for a sound's `from`.
            let bytes: std::sync::Arc<[u8]> = data.into();
            let _ = load::<load_media::SoundClip>(bytes.clone());
            for (secs, looping) in [(0.5, false), (3.0, true)] {
                if let Ok(load_media::SoundAt(s)) = load::<load_media::SoundAt>((bytes.clone(), std::time::Duration::from_secs_f64(secs), looping)) {
                    for _ in s.take(1 << 14) {}
                }
            }
            // A WebM file's Opus track (a video's own sound), from its start,
            // part-way and round a loop.
            #[cfg(feature = "video")]
            if let Ok(w) = load::<load_media::WebmSound>(data) {
                let w = std::sync::Arc::new(w);
                for (secs, looping) in [(0.0, false), (0.5, false), (3.0, true)] {
                    let s = load_media::OpusSource::new(w.clone(), looping, std::time::Duration::from_secs_f64(secs));
                    for _ in s.take(1 << 14) {}
                }
            }
        }
        InputKind::Video => {
            #[cfg(feature = "video")]
            if let Ok(v) = load::<load_media::Video>(data) {
                // Decode it as the plugin plays it: every packet, then from a keyframe again.
                let Ok(mut dec) = load_media::Av1::new(1) else { return Ok(()) };
                let mut out = Vec::new();
                for (i, p) in v.packets.iter().enumerate().take(256) {
                    if dec.decode(i, p, &mut out).is_err() {
                        break;
                    }
                    out.clear();
                }
                let _ = dec.drain(&mut out);
                dec.flush();
                if let Some(k) = v.packets.iter().rposition(|p| p.key) {
                    let _ = dec.decode(k, &v.packets[k], &mut out);
                }
            }
        }
        InputKind::Fs => {
            // The first byte picks how the game asked for the file, and
            // whether its maps keep their order.
            let Some((&k, rest)) = data.split_first() else { return Ok(()) };
            let as_ = [None, Some("text"), Some("yaml"), Some("json"), Some("image"), Some("alpha"), Some("bytes"), Some("picture")][k as usize % 8];
            let answer = match load::<FsRead>(FsInput { bytes: rest.to_vec(), as_, shown: "f", ordered: k & 0x80 != 0, side: Some(16) }) {
                Ok(FsRead(v)) => v,
                Err(e) => json!({"error": e.0}),
            };
            strict(ys_call("fuzz-fs", &[answer]), "reading an fs answer threw")?;
        }
        InputKind::Http => {
            // Two bytes of status, then the body.
            if data.len() < 2 {
                return Ok(());
            }
            let status = u16::from_le_bytes([data[0], data[1]]) % 600;
            // As a download reads it (crates/gay-http/src/download.rs): any
            // split of the same bytes into chunks gives the same answer.
            let said = |size: usize| {
                use gay_http::{Done, Download, Kind, Limits, Step};
                let limits = Limits { response: 64, image: 128, pack: 256, game_pack: 512 };
                let kind = [Kind::Text, Kind::Image("i".into()), Kind::Pack { name: "p".into(), hash: None, game: data[0] & 1 == 1 }][data[1] as usize % 3].clone();
                let mut d = Download::of(kind, std::time::Duration::from_secs(1), &limits);
                if d.head(status, None) == Step::More {
                    for c in data[2..].chunks(size) {
                        if d.chunk(c) == Step::Stop {
                            break;
                        }
                    }
                }
                match d.finish() {
                    Done::Answer(v) => v,
                    Done::Image { status, bytes, .. } | Done::Pack(gay_http::PackBytes { status, bytes, .. }) => json!([status, bytes]),
                    Done::Spooled { status, size } => json!([status, size]),
                }
            };
            let whole = said(usize::MAX);
            if said(1 + data.len() % 7) != whole {
                return Err(Finding("a download split into chunks answered differently".into()));
            }
            let Ok(body) = std::str::from_utf8(&data[2..]) else { return Ok(()) };
            let Ok(HttpAnswer(a)) = load::<HttpAnswer>((status, body)) else {
                return Err(Finding("HttpAnswer failed; it keeps any body as text".into()));
            };
            if a.get("body").is_none() {
                return Err(Finding(format!("an answer without a body: {a}")));
            }
            strict(ys_call("fuzz-http", &[a]), "reading an http answer threw")?;
            // A game may load the text itself (ysc's json/load).
            let _ = ys_call("fuzz-json-load", &[json!(body)]);
        }
        InputKind::SourceLine => {
            let Ok(t) = std::str::from_utf8(data) else { return Ok(()) };
            if let Ok(SourceLine(m)) = load::<SourceLine>(t) {
                // As crates/gay-desktop/src/process_source.rs hands it on: a stream's event or
                // a call's value, into a later input's sources.
                let a = json!({"ok": m.get("ok").and_then(Value::as_bool).unwrap_or(true), "value": m.get("value").cloned().unwrap_or(Value::Null), "events": [m.get("event").cloned().unwrap_or(Value::Null)]});
                strict(ys_call("fuzz-source", &[a]), "reading a source answer threw")?;
            }
        }
        InputKind::RichText => {
            let Some(t) = text().filter(|t| t.len() <= 1024) else { return Ok(()) };
            strict(ys_call("fuzz-rich", &[json!(t)]), "rich text threw (unknown tags should stay text)")?;
            let back = strict(ys_call("fuzz-rich-escaped", &[json!(t)]), "rich-escape'd text threw")?;
            if back != json!(t) {
                return Err(Finding(format!("rich-plain(rich-escape(s)) is {back}, not {}", json!(t))));
            }
        }
        InputKind::Recording => {
            let Some(t) = text() else { return Ok(()) };
            if let Ok(Recording { head, .. }) = load::<Recording>(t) {
                let _ = version::check_format("r", &head, version::RECORDING_FORMAT);
            }
        }
        InputKind::RecordingFile => {
            if let Ok(load_archive::RecordingFile(Recording { head, .. })) = load::<load_archive::RecordingFile>(data) {
                let _ = version::check_format("r", &head, version::RECORDING_FORMAT);
            }
        }
        InputKind::RemoteMessage => {
            let Some(t) = text() else { return Ok(()) };
            if let Ok(RemoteMessage(m)) = load::<RemoteMessage>(t) {
                // As both ends read one: its op (a request) or tick (a reply).
                let _ = (m.get("op").and_then(Value::as_str), m.get("tick").and_then(Value::as_u64), m.get("logs").and_then(Value::as_array));
            }
        }
        InputKind::NetMessage => {
            let Some(t) = text() else { return Ok(()) };
            if let Ok(NetMessage(m)) = load::<NetMessage>(t) {
                // Every machine runs its own input through encode/decode too,
                // so a decoded message must come back the same.
                let again = wire::decode(&wire::encode(&m)).map_err(|e| Finding(format!("encode/decode of {m}: {e}")))?;
                if again != m {
                    return Err(Finding(format!("encode/decode changed {m} into {again}")));
                }
                let hashes = gay_formats::netcode::hashes_in(&m);
                if !hashes.is_sorted_by(|a, b| a.0 < b.0) {
                    return Err(Finding(format!("the hashes of {m} are out of order: {hashes:?}")));
                }
            }
            let _ = wire::decode(t);
        }
        InputKind::Token => token(data),
        InputKind::RejoinSeats => {
            let _ = load::<Json>(data).map(|j| j.0.as_object().cloned());
        }
    }
    Ok(())
}

/// Where the seeds for a kind come from: files in the repo, relative to its
/// root. The seed example (`cargo xtask fuzz`) copies them into `fuzz/corpus/<target>/` (the cases
/// with a leading byte get every value of it they use).
pub fn seeds(kind: InputKind) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let glob = |dirs: &[&str], exts: &[&str]| -> Vec<PathBuf> {
        let mut out = Vec::new();
        for d in dirs {
            // "examples/games/*/scenes": one level of * at most.
            let (head, tail) = d.split_once("/*/").map_or((*d, None), |(h, t)| (h, Some(t)));
            let bases: Vec<PathBuf> = match tail {
                None => vec![root.join(head)],
                Some(t) => std::fs::read_dir(root.join(head))
                    .map(|r| r.filter_map(|e| e.ok()).map(|e| e.path().join(t)).collect())
                    .unwrap_or_default(),
            };
            for b in bases {
                let Ok(r) = std::fs::read_dir(&b) else { continue };
                for e in r.filter_map(|e| e.ok()) {
                    let p = e.path();
                    let ok = exts.is_empty() || p.extension().and_then(|x| x.to_str()).is_some_and(|x| exts.contains(&x));
                    if p.is_file() && ok {
                        out.push(p);
                    }
                }
            }
        }
        out.sort();
        out
    };
    // Hand-written seeds for every kind: fuzz/seeds/<target>/.
    let mut out = glob(&[&format!("fuzz/seeds/{}", kind.name())], &[]);
    out.extend(match kind {
        InputKind::Ys | InputKind::Eval | InputKind::Code => {
            glob(&["examples/games/*/", "examples/games/*/src", "crates/gay-core/prelude", "editor/src", "src", "crates/gay-ys-front/tests"], &["ys"])
        }
        // The seed example (examples/seed.rs) compiles the YS seeds to Clojure for the reader.
        InputKind::Clojure | InputKind::Lsp => vec![],
        InputKind::Scene => glob(&["examples/games/*/scenes"], &["yaml", "yml"]),
        InputKind::Prefab => glob(&["examples/games/*/prefabs"], &["yaml", "yml"]),
        InputKind::Animation => glob(&["examples/games/*/animations"], &["yaml", "yml"]),
        InputKind::Tileset => glob(&["examples/games/*/tilesets"], &["yaml", "yml"]),
        InputKind::Particles => glob(&["examples/games/*/particles"], &["yaml", "yml"]),
        InputKind::Vfx => glob(&["examples/games/*/vfx"], &["yaml", "yml"]),
        InputKind::InputMap => glob(&["examples/games/*/"], &["yaml", "yml"]).into_iter().filter(|p| p.file_stem().is_some_and(|s| s == "input")).collect(),
        InputKind::Lang => glob(&["examples/games/*/lang", "editor/lang"], &["yaml", "yml"]),
        InputKind::Csv => glob(&["examples/games/*/data", "crates/gay-table/tests"], &["csv", "tsv"]),
        InputKind::Yarn => glob(&["examples/games/*/dialogue", "crates/gay-yarn/tests/yarn-spinner", "crates/gay-yarn/tests/yarn-spinner/ParseFailures"], &["yarn"]),
        InputKind::Story => glob(&["examples/games/*/story", "crates/gay-avg/tests/avgc"], &["json"]),
        InputKind::PluginManifest => glob(&["examples/games/*/plugins/*", "editor/plugins/*"], &["yaml"]),
        InputKind::LintConfig => glob(&["examples/games/*/"], &["yaml"]).into_iter().filter(|p| p.file_stem().is_some_and(|s| s == "lint")).collect(),
        InputKind::PackageLock => glob(&["crates/gay/src/testdata/packages", "examples/games/*"], &["lock"]),
        InputKind::PackageArchive => glob(&["crates/gay/src/testdata/packages"], &["gay", "zip", "tgz"]),
        // fuzz/seeds/creation/: creation.yaml texts, which the case puts in a .gay.
        InputKind::Creation => vec![],
        InputKind::Registry => vec![],
        InputKind::GameData => glob(&["examples/games/*/data", "crates/gay/src/testdata/savegame/data"], &["json", "yaml", "yml"]),
        InputKind::Save => glob(&["examples/games/*/saves"], &["json"]),
        InputKind::Atlas => glob(&["examples/games/*/assets", "editor/assets"], &["json"]),
        InputKind::Mesh => glob(&["examples/games/*/assets", "crates/gay/src/testdata"], &["obj", "gltf", "glb"]),
        InputKind::MeshVerts => vec![],
        // fuzz/seeds/qr/: a small picture, and codes as bits (scripts/fuzz-seeds-qr.py writes them).
        InputKind::Qr => vec![],
        InputKind::Image => glob(&["examples/games/*/assets", "editor/assets"], &["png"]),
        InputKind::Font => glob(&["examples/games/*/assets", "tests/fonts"], &["ttf", "otf"]),
        InputKind::Sound => glob(&["examples/games/*/assets", "tests/sound"], &["wav", "ogg", "mp3", "webm"]),
        InputKind::Video => glob(&["examples/games/*/assets", "tests/video"], &["webm"]),
        InputKind::Fs => glob(&["crates/gay/src/testdata/files", "examples/games/*/scenes", "examples/games/*/assets"], &["yaml", "json", "png", "txt"]),
        InputKind::Http | InputKind::SourceLine => vec![],
        InputKind::RichText => glob(&["examples/games/*/lang", "docs/prelude"], &["yaml", "md"]),
        InputKind::Markdown => glob(&["docs", "docs/prelude", "crates/gay-markdown/tests/seeds"], &["md"]),
        // fuzz/seeds/plugin-call/ and wasm-answer/ (scripts/fuzz-seeds-plugin-call.py writes them).
        InputKind::PluginCall | InputKind::WasmAnswer => vec![],
        InputKind::WasmModule => glob(&["examples/games/*/plugins/terra"], &["wasm"]),
        InputKind::Recording => glob(&["examples/games/*/"], &["jsonl"]),
        // fuzz/seeds/recording-file/ has a small gzip'd one, in two members.
        InputKind::RecordingFile => vec![],
        InputKind::RemoteMessage => vec![],
        InputKind::NetMessage | InputKind::Token | InputKind::RejoinSeats => vec![],
        InputKind::ServerConfig => glob(&["examples/server/*/", "apps/*/", "website"], &["yaml"]).into_iter().filter(|p| p.file_stem().is_some_and(|s| s == "app")).collect(),
        InputKind::ServerTest => glob(&["examples/server/*/test", "apps/*/test", "website/test"], &["yaml"]),
        InputKind::ServerRequest | InputKind::ServerCookies | InputKind::ServerMultipart | InputKind::ServerRange | InputKind::PasswordHash => vec![],
        InputKind::Jwks | InputKind::Passkey => vec![],
        InputKind::Schema => vec![],
        InputKind::TlsPem => glob(&["crates/gay-server/tests/tls"], &["pem"]),
        InputKind::ServerBundle => vec![],
        // fuzz/seeds/dev-vars/: the repo keeps no .dev.vars.
        InputKind::DevVars => vec![],
        InputKind::ScriptTest => glob(&["crates/gay-server-core/tests/scripts"], &["yaml"]),
    });
    out
}

/// The seed inputs for a kind, named: each file of [`seeds`], with the
/// leading bytes its case reads first (the file kind of a mesh, how an fs
/// read asks, an http status, a line for the Code tool).
pub fn seed_inputs(kind: InputKind) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for p in seeds(kind) {
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let name: String = p.to_string_lossy().rsplit("/../").next().unwrap_or_default().replace('/', "_");
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        let prefixes: Vec<Vec<u8>> = match kind {
            InputKind::Mesh => vec![vec![match ext { "obj" => 0, "gltf" => 1, _ => 2 }]],
            InputKind::Fs => match ext {
                "yaml" => vec![vec![2], vec![1]],
                "json" => vec![vec![3]],
                "png" => vec![vec![4]],
                _ => vec![vec![0]],
            },
            InputKind::Http => vec![200u16.to_le_bytes().to_vec(), 404u16.to_le_bytes().to_vec()],
            InputKind::Code => vec![vec![3]],
            _ => vec![vec![]],
        };
        for (i, pre) in prefixes.into_iter().enumerate() {
            let mut b = pre;
            b.extend_from_slice(&bytes);
            out.push((if i == 0 { name.clone() } else { format!("{name}.{i}") }, b));
        }
    }
    out
}

//------------------------------------------------------------------ helpers

fn big_stack<R>(f: impl FnOnce() -> R) -> R {
    // ysc recurses on the native stack (crates/gay-core/src/ysc_backend.rs does the same).
    stacker::grow(32 << 20, f)
}

/// An env with every prefab, animation and tileset of the repo's games (a
/// scene that names one finds it), and `d` as the file "f" of `folder`.
fn game_env(folder: &str, d: Value) -> Value {
    static FILES: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let mut env = FILES
        .get_or_init(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/games");
            let mut env = json!({"scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}});
            for game in std::fs::read_dir(root).into_iter().flatten().filter_map(|e| e.ok()) {
                for kind in ["prefabs", "animations", "tilesets"] {
                    for f in std::fs::read_dir(game.path().join(kind)).into_iter().flatten().filter_map(|e| e.ok()) {
                        let (Some(stem), Ok(text)) = (f.path().file_stem().and_then(|s| s.to_str()).map(str::to_string), std::fs::read_to_string(f.path())) else { continue };
                        if let Ok(Yaml(v)) = load::<Yaml>(&text) {
                            env[kind][stem] = v;
                        }
                    }
                }
            }
            env
        })
        .clone();
    env[folder]["f"] = d;
    env
}

/// A request to gay-server: the first byte picks the content type, then the
/// target (path and query) up to a newline, then the body. Read as an app
/// sees it, and routed through a small table.
fn server_request(data: &[u8]) -> Result<(), Finding> {
    use load::{BodyKind, RequestInput, ServerRequest};
    let Some((&k, rest)) = data.split_first() else { return Ok(()) };
    let content_type = [
        Some("application/json"),
        Some("application/x-www-form-urlencoded"),
        Some("text/plain"),
        None,
        Some("image/png"),
        Some("multipart/form-data; boundary=b"),
    ][(k & 0x7f) as usize % 6];
    let upload = k & 0x80 != 0;
    let cut = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
    let Ok(target) = std::str::from_utf8(&rest[..cut]) else { return Ok(()) };
    let body = rest.get(cut + 1..).unwrap_or(&[]);
    let Ok(ServerRequest { req, kind }) = load::<ServerRequest>(RequestInput { target, content_type, body, upload }) else {
        return Ok(());
    };
    match &kind {
        BodyKind::Upload if body.is_empty() => return Err(Finding("an empty body read as an upload".into())),
        BodyKind::Files(files) if files.iter().any(|f| f.start > f.end || f.end > body.len()) => {
            return Err(Finding(format!("a file outside the body: {files:?}")));
        }
        _ => {}
    }
    for key in ["path", "query", "body"] {
        if req.get(key).is_none() {
            return Err(Finding(format!("a request without {key}: {req}")));
        }
    }
    let table: Vec<router::Route> = [("GET", "/"), ("GET", "/a/:id"), ("POST", "/a/:id/b"), ("ANY", "/f/*")]
        .iter()
        .map(|(m, p)| router::Route::new(m, p).expect("a fixed route"))
        .collect();
    let path = req["path"].as_str().unwrap_or("/");
    for m in ["GET", "POST", "HEAD"] {
        let _ = router::find(&table, m, path);
    }
    Ok(())
}

/// A `.dev.vars` file: every name read is a good one and set once, and
/// written back the file reads the same.
fn dev_vars(data: &[u8]) -> Result<(), Finding> {
    use gay_formats::dev_vars::{dev_var_name_ok, DevVars};
    let Ok(text) = std::str::from_utf8(data) else { return Ok(()) };
    let Ok(vars) = load::<DevVars>(text) else { return Ok(()) };
    for (i, (n, _)) in vars.0.iter().enumerate() {
        if !dev_var_name_ok(n) || vars.0[..i].iter().any(|(m, _)| m == n) {
            return Err(Finding(format!("a bad name or one set twice: {n:?}")));
        }
    }
    let back = load::<DevVars>(&vars.write()).map_err(|e| Finding(format!("written back, it fails to read: {}", e.0)))?;
    if back != vars {
        return Err(Finding(format!(".dev.vars read back differently: {vars:?} then {back:?}")));
    }
    Ok(())
}

/// A request's Cookie header: every cookie read has a good name and value,
/// there are at most MAX_COOKIES, and written back as a header they read
/// back the same.
fn server_cookies(data: &[u8]) -> Result<(), Finding> {
    use load::{cookie_name_ok, cookie_value_ok, ServerCookies, MAX_COOKIES};
    let Ok(text) = std::str::from_utf8(data) else { return Ok(()) };
    let Ok(ServerCookies(m)) = load::<ServerCookies>(text) else { return Err(Finding("a Cookie header failed to read".into())) };
    if m.len() > MAX_COOKIES {
        return Err(Finding(format!("{} cookies, more than {MAX_COOKIES}", m.len())));
    }
    let mut again = Vec::new();
    for (k, v) in &m {
        let v = v.as_str().ok_or_else(|| Finding(format!("cookie {k:?} is not text")))?;
        if !cookie_name_ok(k) || !cookie_value_ok(v) {
            return Err(Finding(format!("cookie {k:?}={v:?} has a bad name or value")));
        }
        again.push(format!("{k}={v}"));
    }
    let ServerCookies(back) = load::<ServerCookies>(&again.join("; ")).map_err(|e| Finding(e.0))?;
    if back != m {
        return Err(Finding(format!("cookies read back differently: {m:?} then {back:?}")));
    }
    Ok(())
}

/// A multipart/form-data body (boundary `b`, or the first line when the
/// first byte is odd): its files lie inside the body, in order, without
/// overlapping; there are at most MAX_PARTS parts; and written back with
/// the same boundary, fields and files read back the same.
fn server_multipart(data: &[u8]) -> Result<(), Finding> {
    use load::{MultipartInput, ServerMultipart, MAX_PARTS, MAX_PART_HEAD};
    let Some((&k, rest)) = data.split_first() else { return Ok(()) };
    let (boundary, body) = if k & 1 == 1 {
        let cut = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
        let Ok(b) = std::str::from_utf8(&rest[..cut]) else { return Ok(()) };
        (b.to_string(), rest.get(cut + 1..).unwrap_or(&[]))
    } else {
        ("b".to_string(), rest)
    };
    let Ok(m) = load::<ServerMultipart>(MultipartInput { boundary: &boundary, body }) else { return Ok(()) };
    if m.fields.len() + m.files.len() > MAX_PARTS {
        return Err(Finding(format!("{} parts, more than {MAX_PARTS}", m.fields.len() + m.files.len())));
    }
    let mut last = 0;
    for f in &m.files {
        if f.start < last || f.start > f.end || f.end > body.len() {
            return Err(Finding(format!("file {:?} at {}..{} is outside the body or overlaps", f.name, f.start, f.end)));
        }
        if f.name.is_empty() {
            return Err(Finding("a file without a field name".into()));
        }
        last = f.end;
    }
    // Written back: names and file names quoted with backslash escapes;
    // contents can't hold the delimiter, or they would have ended there.
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let ok_name = |s: &str| !s.contains(['\r', '\n']);
    if m.fields.iter().any(|(k, _)| !ok_name(k)) || m.files.iter().any(|f| !ok_name(&f.name) || !ok_name(&f.filename) || !ok_name(&f.content_type)) {
        return Ok(());
    }
    // Quoted, a header written back can be longer than the one read: past
    // MAX_PART_HEAD it would fail for that reason alone.
    let long = |n: &str, f: &str, t: &str| quote(n).len() + quote(f).len() + t.len() + 128 > MAX_PART_HEAD;
    if m.fields.iter().any(|(k, _)| long(k, "", "")) || m.files.iter().any(|f| long(&f.name, &f.filename, &f.content_type)) {
        return Ok(());
    }
    let mut again = Vec::new();
    for (name, v) in &m.fields {
        again.extend_from_slice(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"{}\"\r\n\r\n{v}\r\n", quote(name)).as_bytes());
    }
    for f in &m.files {
        again.extend_from_slice(
            format!("--{boundary}\r\ncontent-disposition: form-data; name=\"{}\"; filename=\"{}\"\r\ncontent-type: {}\r\n\r\n", quote(&f.name), quote(&f.filename), f.content_type).as_bytes(),
        );
        again.extend_from_slice(&body[f.start..f.end]);
        again.extend_from_slice(b"\r\n");
    }
    again.extend_from_slice(format!("--{boundary}--").as_bytes());
    let back = load::<ServerMultipart>(MultipartInput { boundary: &boundary, body: &again }).map_err(|e| Finding(format!("written back, it fails to read: {}", e.0)))?;
    let same_fields = back.fields == m.fields;
    let same_files = back.files.len() == m.files.len()
        && back.files.iter().zip(&m.files).all(|(a, b)| a.name == b.name && a.filename == b.filename && a.content_type == b.content_type && again[a.start..a.end] == body[b.start..b.end]);
    if !same_fields || !same_files {
        return Err(Finding(format!("read back differently: {m:?} then {back:?}")));
    }
    Ok(())
}

/// A Range header against a file size (the first 8 bytes, little-endian;
/// small ones mostly): a part lies inside the file and isn't empty.
fn server_range(data: &[u8]) -> Result<(), Finding> {
    use load::{RangeInput, ServerRange};
    if data.len() < 8 {
        return Ok(());
    }
    let (n, rest) = data.split_at(8);
    let raw = u64::from_le_bytes(n.try_into().expect("8 bytes"));
    let size = if raw & 1 == 0 { raw % 1000 } else { raw >> 1 };
    let Ok(header) = std::str::from_utf8(rest) else { return Ok(()) };
    match load::<ServerRange>(RangeInput { header: Some(header), size }).map_err(|e| Finding(e.0))? {
        ServerRange::Part { start, end } if start >= end || end > size => Err(Finding(format!("{header:?} on {size} bytes gave {start}..{end}"))),
        _ => Ok(()),
    }
}

/// A stored password hash: one read writes back as the same text, and its
/// parameters are within the limits (so a check never runs for long).
fn password_hash(data: &[u8]) -> Result<(), Finding> {
    use load::{PasswordAlg, PasswordHash, MAX_ARGON2_M, MAX_ARGON2_T, MAX_PBKDF2_I};
    let Ok(text) = std::str::from_utf8(data) else { return Ok(()) };
    let Ok(h) = load::<PasswordHash>(text) else { return Ok(()) };
    let ok = match h.alg {
        PasswordAlg::Argon2id { m, t, p } => (1..=16).contains(&p) && m >= 8 * p && m <= MAX_ARGON2_M && (1..=MAX_ARGON2_T).contains(&t),
        PasswordAlg::Pbkdf2Sha256 { i } => (1..=MAX_PBKDF2_I).contains(&i),
    };
    if !ok {
        return Err(Finding(format!("{text:?} read with parameters past the limits: {h:?}")));
    }
    if h.to_phc() != text {
        return Err(Finding(format!("{text:?} writes back as {:?}", h.to_phc())));
    }
    Ok(())
}

/// A provider's JWK Set: at most MAX_JWKS keys, each within its sizes (an
/// RSA modulus 2048 to 4096 bits with no leading zero), and an id token
/// check against it never panics.
fn jwks(data: &[u8]) -> Result<(), Finding> {
    use load::{JwkKey, Jwks, MAX_JWKS, RSA_MAX_BYTES, RSA_MIN_BYTES};
    let Ok(text) = std::str::from_utf8(data) else { return Ok(()) };
    let Ok(Jwks(keys)) = load::<Jwks>(text) else { return Ok(()) };
    if keys.len() > MAX_JWKS {
        return Err(Finding(format!("{} keys read", keys.len())));
    }
    for k in &keys {
        if let JwkKey::Rsa { n, e } = &k.key
            && (!(RSA_MIN_BYTES..=RSA_MAX_BYTES).contains(&n.len()) || n[0] == 0 || e.is_empty() || e.len() > 8) {
            return Err(Finding(format!("an RSA key past the limits: {} byte modulus, {} byte exponent", n.len(), e.len())));
        }
    }
    Ok(())
}

/// The three parts of a passkey answer, each read from the same bytes: ids and
/// RSA keys within their sizes.
fn passkey(data: &[u8]) -> Result<(), Finding> {
    use load::{JwkKey, PasskeyAuth, PasskeyClient, PasskeyKey, MAX_PASSKEY_ID, RSA_MAX_BYTES, RSA_MIN_BYTES};
    let _ = load::<PasskeyClient>(data);
    if let Ok(PasskeyAuth { id: Some(id), .. }) = load::<PasskeyAuth>(data)
        && (id.is_empty() || id.len() > MAX_PASSKEY_ID) {
        return Err(Finding(format!("a passkey id of {} bytes", id.len())));
    }
    if let Ok(PasskeyKey(JwkKey::Rsa { n, e })) = load::<PasskeyKey>(data)
        && (!(RSA_MIN_BYTES..=RSA_MAX_BYTES).contains(&n.len()) || n[0] == 0 || e.is_empty() || e.len() > 8) {
        return Err(Finding(format!("an RSA key past the limits: {} byte modulus, {} byte exponent", n.len(), e.len())));
    }
    Ok(())
}

/// A schema and a value: reading the schema never panics, a check gives
/// at most MAX_PROBLEMS, and a value that fits still fits once filled
/// (every default fits its own schema, or the schema doesn't read).
fn schema(data: &[u8]) -> Result<(), Finding> {
    use gay_schema::check::{MAX_PROBLEMS, Shape};
    let Some(d) = yaml(data) else { return Ok(()) };
    let (schema, value) = match d.as_object() {
        Some(m) if m.contains_key("schema") && m.contains_key("value") => (m["schema"].clone(), m["value"].clone()),
        _ => (d.clone(), d),
    };
    let Ok(s) = Shape::read(&schema) else { return Ok(()) };
    for v in [&value, &schema] {
        let p = s.check(v);
        if p.len() > MAX_PROBLEMS {
            return Err(Finding(format!("{} problems", p.len())));
        }
        if p.is_empty() {
            let filled = s.fill(v);
            if let Some(q) = s.check(&filled).first() {
                return Err(Finding(format!("a fitting value doesn't fit once filled: {}: {}", gay_schema::check::path_text(&q.path), q.message)));
            }
        }
    }
    Ok(())
}

fn yaml(data: &[u8]) -> Option<Value> {
    load::<Yaml>(std::str::from_utf8(data).ok()?).ok().map(|y| y.0)
}

thread_local! {
    // Never dropped: ysc's Runtime enters its own thread-locals when it
    // drops, and at thread exit those may be gone already.
    static YS: RefCell<Option<std::mem::ManuallyDrop<gay_ys_host::Instance>>> = const { RefCell::new(None) };
}

const PRELUDE: &str = include_str!(concat!(env!("OUT_DIR"), "/prelude.ys"));
const PROBES: &str = include_str!("probes.ys");

/// Run `f` on this thread's ysc with the prelude and the probes loaded
/// (once per thread: the probes are pure, so inputs don't see each other).
fn with_ys<R>(f: impl FnOnce(&mut gay_ys_host::Instance) -> R) -> R {
    YS.with(|cell| {
        let mut slot = cell.borrow_mut();
        let ys = slot.get_or_insert_with(|| {
            big_stack(|| {
                let mut ys = gay_ys_host::Instance::new();
                ys.eval(&format!("!ys-0\n{PRELUDE}=>: nil\n")).expect("the prelude loads");
                ys.eval_file("probes.ys", PROBES).expect("the probes load");
                std::mem::ManuallyDrop::new(ys)
            })
        });
        big_stack(|| f(ys))
    })
}

fn ys_call(name: &str, args: &[Value]) -> Result<Value, String> {
    let t0 = std::time::Instant::now();
    let r = with_ys(|ys| ys.call(name, args).map_err(|e| e.to_string()));
    // FUZZ_CASES_VERBOSE=1 shows what each call answered, to see that a
    // case reaches past the errors.
    if std::env::var_os("FUZZ_CASES_VERBOSE").is_some() {
        let shown = |s: String| s.chars().take(160).collect::<String>().replace('\n', " ");
        eprintln!("{name} ({:.1} ms): {}", t0.elapsed().as_secs_f64() * 1000.0, match &r { Ok(v) => shown(v.to_string()), Err(e) => format!("ERROR {}", shown(e.clone())) });
    }
    r
}

fn strict(r: Result<Value, String>, what: &str) -> Result<Value, Finding> {
    r.map_err(|e| Finding(format!("{what}: {e}")))
}

/// A checker that must answer for any data (a list of problems), then, when
/// it finds none, a run that must work.
fn checked(check: &str, run: &str, d: &Value) -> Result<(), Finding> {
    let problems = strict(ys_call(check, std::slice::from_ref(d)), &format!("{check} threw"))?;
    let Some(list) = problems.as_array() else {
        return Err(Finding(format!("{check} answered {problems}, not a list")));
    };
    if list.is_empty() {
        strict(ys_call(run, std::slice::from_ref(d)), &format!("{check} passed {d}, then {run} threw"))?;
    }
    Ok(())
}

fn lang(table: Value) {
    let keys: Vec<Value> = match &table {
        Value::Object(m) => m.keys().take(8).map(|k| json!(k)).collect(),
        _ => vec![],
    };
    let arg = json!({"files": {"en": table, "xx": {"a": "b"}}, "want": ["en"], "fallback": "en"});
    with_ys(|ys| {
        // As crates/gay-core/src/game/ apply_lang does.
        let set = format!("!ys-0\nengine-lang-in =:: {arg}\nengine-lang =: lang-impl-load(engine-lang-in)\n=>: nil\n");
        if ys.eval(&set).is_ok() {
            let _ = ys.call("fuzz-lang", &[json!(keys)]);
        }
        let _ = ys.eval("!ys-0\nengine-lang =: lang-impl-load({})\n=>: nil\n");
    });
}

/// A plugin manifest: checked as the engine checks it (with every plugin it
/// requires there, and without them), then the lines that hand it to the
/// game must load and give it back through `plugin-info`.
/// A Yarn script through the yarn plugin's natives, as the yarn package
/// calls them: compiled, then every line's and command's text filled in.
/// Errors are fine; a panic or a hang is the finding.
fn yarn(data: &[u8]) {
    use gay_ys_host::gay_ys::value::{Value as V, to_json};
    let Some(text) = std::str::from_utf8(data).ok() else { return };
    let native = |name: &str| gay_ys_host::plugins::function(name).unwrap_or_else(|| panic!("no {name}: build gay-ys-host with the yarn feature")).f;
    let Ok(prog) = native("yarn/compile")(&[V::str(text)]) else { return };
    let prog = to_json(&prog);
    let ops = prog["nodes"].as_object().into_iter().flat_map(|n| n.values()).flat_map(|n| n["code"].as_array().cloned().unwrap_or_default());
    for op in ops {
        let items = op["items"].as_array().cloned().unwrap_or_else(|| vec![op.clone()]);
        for it in items {
            let Some(t) = it["text"].as_str() else { continue };
            let vals = V::vec(vec![V::Float(1.0), V::str("[b]x[/b]"), V::Bool(true)]);
            let f = if op["op"] == "command" { "yarn/command" } else { "yarn/line" };
            let _ = native(f)(&[V::str(t), vals, V::str("ru")]);
        }
    }
}

/// A story IR through the avg plugin's natives, as the avg package calls
/// them: read, started, then played for a while, answering every
/// suspension (the first option, each value an input may take in turn,
/// each event or idle), the state going out to YS data and back each step.
/// Errors are fine; a panic or a hang is the finding.
fn story(data: &[u8]) {
    use gay_ys_host::gay_ys::value::{Value as V, from_json, to_json};
    let Some(text) = std::str::from_utf8(data).ok() else { return };
    let native = |name: &str| gay_ys_host::plugins::function(name).unwrap_or_else(|| panic!("no {name}: build gay-ys-host with the avg feature")).f;
    let ir = V::str(text);
    if native("avg/story")(std::slice::from_ref(&ir)).is_err() {
        return;
    }
    let Ok(mut st) = native("avg/start")(std::slice::from_ref(&ir)) else { return };
    let mut ans = V::Nil;
    for i in 0..200usize {
        let opts = from_json(&json!({"debug": i % 2 == 0}));
        let Ok(r) = native("avg/step")(&[ir.clone(), st.clone(), ans.clone(), opts]) else { return };
        let r = to_json(&r);
        let s = &r["suspend"];
        st = from_json(&r["state"]);
        let pick = |n: usize| if n == 0 { 0 } else { i % n };
        ans = from_json(&match s["kind"].as_str() {
            Some("choice") => json!({"choose": pick(s["options"].as_array().map_or(0, Vec::len))}),
            Some("input") => json!({"provide": s["values"].get(pick(s["values"].as_array().map_or(0, Vec::len))).cloned().unwrap_or(json!(0))}),
            Some("dispatch") => match s["options"].get(pick(s["options"].as_array().map_or(0, Vec::len))) {
                Some(o) if i % 3 != 0 || s["idle"] != true => json!({"go": o["name"]}),
                _ => json!("idle"),
            },
            Some("end") => return,
            _ => json!("advance"),
        });
    }
}

/// CSV text through the table plugin's natives, as a data tool calls them:
/// read, then every column queried, summarised, grouped and binned, and the
/// result written out and read back. Errors are fine; a panic, a hang or a
/// table that doesn't read back the same is the finding.
fn csv(data: &[u8]) {
    use gay_ys_host::gay_ys::value::{Value as V, pr_str};
    let Some(text) = std::str::from_utf8(data).ok() else {
        return;
    };
    let native = |name: &str| {
        gay_ys_host::plugins::function(name)
            .unwrap_or_else(|| panic!("no {name}: build gay-ys-host with the table feature"))
            .f
    };
    let opts = |pairs: Vec<(&str, V)>| {
        V::map(gay_ys_host::gay_ys::map::Map::from_distinct(
            pairs.into_iter().map(|(k, v)| (V::str(k), v)).collect(),
        ))
    };
    let Ok(t) = native("table/csv")(&[V::str(text), opts(vec![("limit", V::Int(2000))])]) else {
        return;
    };
    let V::Map(m) = &t else {
        panic!("table/csv gave {}", pr_str(&t))
    };
    let Some(V::Vec(cols)) = m.get(&V::str("columns")) else {
        panic!("no columns")
    };
    for c in cols.iter() {
        let w = V::vec(vec![
            V::vec(vec![c.clone(), V::str(">="), V::Int(0)]),
            V::vec(vec![c.clone(), V::str("!contains"), V::str("a")]),
        ]);
        let q = opts(vec![
            ("where", w),
            ("sort", V::vec(vec![c.clone(), V::str("desc")])),
            ("search", V::str("1")),
        ]);
        let Ok(idx) = native("table/query")(&[t.clone(), q]) else {
            continue;
        };
        let _ = native("table/page")(&[t.clone(), idx.clone(), V::Int(0), V::Int(50)]);
        let _ = native("table/stats")(&[t.clone(), c.clone(), idx.clone()]);
        let _ = native("table/group")(&[
            t.clone(),
            idx.clone(),
            c.clone(),
            opts(vec![("limit", V::Int(3)), ("prefix", V::Int(2))]),
        ]);
        let _ = native("table/hist")(&[
            t.clone(),
            c.clone(),
            V::Nil,
            opts(vec![("bins", V::Int(7))]),
        ]);
        let _ = native("table/xy")(&[
            t.clone(),
            V::Nil,
            c.clone(),
            c.clone(),
            opts(vec![("max", V::Int(9)), ("sort", V::Bool(true))]),
        ]);
    }
    // What table/csv-out writes, table/csv reads back as the same table,
    // whenever every column has a name and a type that text keeps.
    let Ok(V::Str(ref out)) = native("table/csv-out")(&[t.clone(), V::Nil]) else {
        panic!("table/csv-out failed")
    };
    let simple = |t: &V| {
        let V::Map(m) = t else { return false };
        let names_ok = matches!(m.get(&V::str("columns")), Some(V::Vec(c)) if !c.is_empty() && c.iter().all(|n| matches!(n, V::Str(s) if s.trim() == &**s && !s.is_empty() && !s.starts_with("column "))));
        let types_ok = matches!(m.get(&V::str("types")), Some(V::Vec(ts)) if ts.iter().all(|k| matches!(k, V::Str(s) if &**s == "number" || &**s == "bool")));
        names_ok && types_ok
    };
    if simple(&t) {
        let back = native("table/csv")(&[V::str(out)]).unwrap_or_else(|_| {
            panic!("table/csv-out wrote CSV that table/csv can't read: {out:?}")
        });
        let data = |t: &V| {
            if let V::Map(m) = t {
                pr_str(m.get(&V::str("data")).unwrap_or(&V::Nil))
            } else {
                String::new()
            }
        };
        assert_eq!(
            data(&back),
            data(&t),
            "a table written with table/csv-out reads back differently"
        );
    }
}

/// The longest a plugin call in these cases may take, as a game's update
/// may (ysc's time limit; wasm modules look at it between fuel slices).
const PLUGIN_CALL_MS: f64 = 250.0;

/// Native plugin functions called with any arguments: up to 8 calls, each
/// a function's name, a 0 byte and its arguments as one gay-guest-abi
/// vector, where the keyword `:$` stands for the previous call's answer and
/// `:$0` to `:$7` for that call's (so `nav/path` gets a real grid from
/// `nav/grid`, `table/page` a table and its query). Errors are fine; a panic
/// or a hang is not. The engine doesn't catch a plugin's panic: a game's bad
/// arguments would end the game.
fn plugin_call(data: &[u8]) {
    use gay_guest_abi::Val;
    use gay_ys_host::gay_ys::value::Value as V;
    fn with_answers(v: Val, answers: &[V]) -> V {
        match v {
            Val::Kw(k) if k == "$" => answers.last().cloned().unwrap_or(V::Nil),
            Val::Kw(k) if k.len() == 2 && k.starts_with('$') => {
                k[1..].parse::<usize>().ok().and_then(|i| answers.get(i)).cloned().unwrap_or(V::Nil)
            }
            Val::Vec(xs) => V::vec(xs.into_iter().map(|x| with_answers(x, answers)).collect()),
            other => gay_guest::from_val(other).unwrap_or(V::Nil),
        }
    }
    let mut rest = data;
    let mut answers: Vec<V> = Vec::new();
    for _ in 0..8 {
        let Some(at) = rest.iter().position(|&b| b == 0) else { return };
        let Ok(name) = std::str::from_utf8(&rest[..at]) else { return };
        let Some((args, after)) = gay_guest_abi::decode(&rest[at + 1..]) else { return };
        rest = after;
        // Only the native plugins' own functions, and only with what they
        // take at least (fewer is refused before the function runs).
        let Some(f) = gay_ys_host::plugins::all().iter().flat_map(|p| p.functions()).find(|f| f.name == name) else { return };
        let args: Vec<V> = match args {
            Val::Vec(xs) => xs.into_iter().map(|x| with_answers(x, &answers)).collect(),
            one => vec![with_answers(one, &answers)],
        };
        if args.len() < f.min_args as usize {
            return;
        }
        let answer = with_ys(|ys| {
            let keep = ys.call_limit();
            ys.set_call_limit(PLUGIN_CALL_MS);
            let r = big_stack(|| ys.call_values(f.name, &args));
            ys.set_call_limit(keep);
            r
        });
        if std::env::var_os("FUZZ_CASES_VERBOSE").is_some() {
            let shown = match &answer {
                Ok(v) => gay_ys_host::gay_ys::value::pr_str(v),
                Err(e) => format!("ERROR {e}"),
            };
            eprintln!("{name}: {}", shown.chars().take(160).collect::<String>());
        }
        let answer = answer.unwrap_or(V::Nil);
        answers.push(answer);
    }
}

/// A `kind: wasm` plugin's module, loaded as the engine loads one (gay-ys-host
/// `load_wasm`: no imports, capped memory and tables, fuel), and each
/// function it exports called with a few kinds of arguments.
fn wasm_module(data: &[u8]) {
    use gay_ys_host::gay_ys::value::Value as V;
    thread_local! {
        // One runtime for every module, as a game keeps one through hot
        // reloads: each load takes the last one's place (never dropped, as YS).
        static WASM_YS: RefCell<Option<std::mem::ManuallyDrop<gay_ys_host::Instance>>> = const { RefCell::new(None) };
    }
    // Its exports, from an engine of its own: a wasmi engine keeps the code
    // of every module it compiled (a few KB each), and this one is dropped.
    // gay-ys-host's engine (load_wasm) keeps them, as it does over a game's hot
    // reloads, so a long run here grows by that much per input.
    let engine = gay_wasm::engine();
    let Ok(module) = big_stack(|| wasmi::Module::new(&engine, data)) else { return };
    let fns: Vec<gay_ys_host::WasmFunction> = module
        .exports()
        .filter(|e| e.ty().func().is_some())
        .take(8)
        .enumerate()
        .map(|(i, e)| gay_ys_host::WasmFunction { export: e.name().to_string(), name: format!("fuzz-wasm-{i}"), ..Default::default() })
        .collect();
    drop(module);
    drop(engine);
    WASM_YS.with(|cell| {
        let mut slot = cell.borrow_mut();
        let ys = slot.get_or_insert_with(|| std::mem::ManuallyDrop::new(gay_ys_host::Instance::new()));
        ys.set_call_limit(PLUGIN_CALL_MS);
        if big_stack(|| ys.load_wasm("fuzz", data, &fns)).is_err() {
            return;
        }
        let arg_sets = [
            vec![],
            vec![V::Int(3), V::Float(-1.5), V::Int(i64::MIN)],
            vec![V::str("text"), V::vec(vec![V::Int(1), V::Float(f64::NAN)]), V::kw("k"), V::Nil, V::Bool(true)],
        ];
        for f in &fns {
            for args in &arg_sets {
                let _ = big_stack(|| ys.call_values(&f.name, args));
            }
        }
    });
}

/// Bytes a wasm plugin hands back: whatever they are, reading them gives a
/// value or None (never a panic, never deeper than MAX_DEPTH), a value
/// reads back the same once written again, and it becomes a YS value and
/// back.
fn wasm_answer(data: &[u8]) -> Result<(), Finding> {
    if let Some(v) = gay_guest_abi::decode_all(data) {
        let mut again = Vec::new();
        gay_guest_abi::encode(&v, &mut again);
        if again != data {
            return Err(Finding(format!("decode then encode changed the bytes: {} -> {}", data.len(), again.len())));
        }
        // An error when a file's bytes are in it, which YS has no value for.
        if gay_guest::from_val(v).is_ok_and(|y| gay_guest::to_val(&y).is_err()) {
            return Err(Finding("a value from a plugin can't go back to one".into()));
        }
    }
    let _ = gay_guest_abi::decode_answer(data);
    Ok(())
}

/// Markdown through the markdown plugin's natives, as a notes app calls
/// them: parsed, searched for a word of its own, counted and written as
/// HTML, and as a web site calls md/page. Errors are fine; a panic or a hang is the finding.
fn markdown(data: &[u8]) {
    use gay_ys_host::gay_ys::map::Map;
    use gay_ys_host::gay_ys::value::Value as V;
    let Some(text) = std::str::from_utf8(data).ok() else { return };
    let native = |name: &str| gay_ys_host::plugins::function(name).unwrap_or_else(|| panic!("no {name}: build gay-ys-host with the markdown feature")).f;
    let t = V::str(text);
    let _ = native("md/parse")(std::slice::from_ref(&t));
    let _ = native("md/words")(std::slice::from_ref(&t));
    let _ = native("md/html")(std::slice::from_ref(&t));
    // A web page: with raw HTML off (the default) no tag of the text's own
    // gets through, whatever the text.
    if let Ok(V::Map(p)) = &native("md/page")(std::slice::from_ref(&t))
        && let Some(V::Str(h)) = p.get(&V::str("html"))
    {
        assert!(!h.to_ascii_lowercase().contains("<script"), "md/page let a script tag through: {h:?}");
    }
    let opts = V::map(Map::from_distinct(vec![(V::str("raw-html"), V::Bool(true)), (V::str("md-links"), V::str(".html"))]));
    let _ = native("md/page")(&[t.clone(), opts]);
    let query: String = text.chars().take(8).collect();
    let notes = V::map(Map::from_distinct(vec![(V::str("a"), t.clone()), (V::str(&format!("{query}.md")), V::str("x"))]));
    let _ = native("md/search")(&[notes, V::str(&query)]);
}

fn plugin(data: &[u8]) -> Result<(), Finding> {
    let Some(text) = std::str::from_utf8(data).ok() else { return Ok(()) };
    let Ok(v) = plugin_manifest::parse("f", text) else { return Ok(()) };
    let Ok((m, _)) = plugin_manifest::check("f", &v) else { return Ok(()) };
    let mut names: Vec<String> = m["requires"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_string)).collect();
    names.push("f".into());
    names.sort();
    names.dedup();
    let ms = [("f".to_string(), v)];
    // Only a version that a required plugin (here, one without a manifest)
    // can't show may fail now.
    let (info, _) = match plugin_manifest::check_all_with(&ms, &names, &[]) {
        Ok(r) => r,
        Err(e) if e.contains("or newer") => return Ok(()),
        Err(e) => return Err(Finding(format!("check passed, then check_all with every required plugin failed: {e}"))),
    };
    if !m["requires"].as_array().is_some_and(|r| r.iter().all(|r| r == "f")) && plugin_manifest::check_all_with(&ms, &["f".into()], &[]).is_ok() {
        return Err(Finding("a manifest that requires another plugin passed without it".into()));
    }
    let line = plugin_manifest::line(&names, &info);
    with_ys(|ys| {
        let src = format!("!ys-0\n{line}=>: vector(plugins() plugin-info(\"f\"))\n");
        let got = ys.eval(&src).map_err(|e| Finding(format!("the plugin lines don't load: {e}\n{line}")))?;
        let _ = ys.eval("!ys-0\nengine-plugins =: vector()\nengine-plugin-info =: hash-map()\n=>: nil\n");
        if got[0] != serde_json::to_value(&names).unwrap() || got[1]["name"] != "f" || got[1]["requires"] != m["requires"] {
            return Err(Finding(format!("plugins() and plugin-info gave {got}, not the manifest {}", info["f"])));
        }
        Ok(())
    })
}

/// `plugins.lock`: a lock that reads must write back the same (an entry
/// without a purl gets one when written, so compare them without).
fn package_lock(data: &[u8]) -> Result<(), Finding> {
    let Some(text) = std::str::from_utf8(data).ok() else { return Ok(()) };
    let Ok(lock) = package::parse_lock(text) else { return Ok(()) };
    let mut again = package::parse_lock(&lock.text()).map_err(|e| Finding(format!("a lock that read fails once written: {e}\n{}", lock.text())))?;
    if again.text() != lock.text() {
        return Err(Finding(format!("a lock writes different text once read back:\n{}", lock.text())));
    }
    for (name, e) in again.packages.iter_mut() {
        if lock.packages.get(name).is_some_and(|l| l.purl.is_none()) {
            e.purl = None;
        }
    }
    if again != lock {
        return Err(Finding(format!("a lock reads back different once written:\n{}", lock.text())));
    }
    for e in lock.packages.values() {
        let _ = package::parse_source(&e.source);
        let _ = package::parse_source(&e.resolved);
    }
    Ok(())
}

/// A registry's index: the version picked for a range fits it, is the
/// newest that does, and is never yanked; every range reads back as written.
fn registry(data: &[u8]) -> Result<(), Finding> {
    let Ok(load::Json(v)) = load::<load::Json>(data) else { return Ok(()) };
    if let Ok(list) = package::reg_list_from(&v)
        && package::reg_list_from(&package::reg_list_json(&list)).as_ref() != Ok(&list)
    {
        return Err(Finding(format!("a registry's list doesn't read back as written: {list:?}")));
    }
    let Ok(index) = package::reg_index_from(&v) else { return Ok(()) };
    let mut ranges = vec![String::new(), "*".into()];
    for p in &index.versions {
        let v = p.version.to_string();
        ranges.extend([format!("^{v}"), format!("~{v}"), format!(">={v}"), v.clone(), format!("={v}")]);
    }
    for text in ranges {
        let range = package::Range::parse(&text).map_err(|e| Finding(format!("the range {text:?} doesn't read: {e}")))?;
        if let Ok(p) = index.pick(&range) {
            if p.yanked || !range.matches(&p.version) {
                return Err(Finding(format!("{text:?} picked {} (yanked: {})", p.version, p.yanked)));
            }
            if let Some(newer) = index.versions.iter().find(|q| !q.yanked && range.matches(&q.version) && q.version > p.version && q.engine == p.engine) {
                return Err(Finding(format!("{text:?} picked {}, but {} fits too", p.version, newer.version)));
            }
        }
    }
    Ok(())
}

/// A package archive: every path it gives stays inside the package.
fn package_archive(data: &[u8]) -> Result<(), Finding> {
    let Ok(load_archive::Files(files)) = load::<load_archive::Files>(data) else { return Ok(()) };
    if let Some((p, _)) = files.iter().find(|(p, _)| !load_archive::safe_path(p)) {
        return Err(Finding(format!("the archive gave the path {p:?}, outside the package")));
    }
    let files = package::strip_top(files);
    if let Some((p, _)) = files.iter().find(|(p, _)| !load_archive::safe_path(p)) {
        return Err(Finding(format!("dropping the top folder gave the path {p:?}")));
    }
    let _ = package::tree_hash(&files);
    // The .gay index is checked against the files, and the zip comment read.
    let (files, index) = package::split_meta(files);
    if let Some(i) = index {
        let _ = package::check_index(&i, &files);
    }
    let _ = load_archive::zip_comment(data);
    // An update fetches a package in parts: the same bytes served by range.
    let len = data.len() as u64;
    let limits = load_archive::delta::Limits { pack: 1 << 30, total: 1 << 20, fetch: 1 << 30 };
    let _ = load_archive::delta::rebuild(
        &mut |n| Ok((len, data[data.len() - (n.min(len) as usize)..].to_vec())),
        &mut |a, b| data.get(a as usize..b as usize).map(<[u8]>::to_vec).ok_or_else(|| "past the end".to_string()),
        "sha256-x",
        Default::default(),
        limits,
        &mut |_, _| {},
    );
    // A game package is read the streaming way, a file at a time.
    let mut outside = None;
    let _ = load_archive::zip_each(std::io::Cursor::new(data), 1 << 20, |p, r| {
        if !load_archive::safe_path(p) {
            outside = Some(p.to_string());
        }
        std::io::copy(r, &mut std::io::sink()).map(|_| ()).map_err(|e| e.to_string())
    });
    if let Some(p) = outside {
        return Err(Finding(format!("zip_each gave the path {p:?}, outside the package")));
    }
    Ok(())
}

/// A creation: the bytes as the file, and as the creation.yaml of a whole one, as few changed zips
/// are still zips. What is read can be written again and says the same.
fn creation(data: &[u8]) -> Result<(), Finding> {
    use gay_formats::creation::{self, Creation};
    let _ = load::<Creation>(data);
    // A picture that a creation takes loads as any other picture, with the size its header gave.
    if let Ok(size) = creation::check_picture(data) {
        let img = load::<load_media::NetImage>(data).map_err(|e| Finding(format!("a creation's picture doesn't load: {e}")))?;
        if (img.0.width(), img.0.height()) != size {
            return Err(Finding(format!("a creation's picture of {size:?} loads as {}x{}", img.0.width(), img.0.height())));
        }
    }
    let files = vec![(creation::ABOUT.to_string(), data.to_vec()), ("plugin.yaml".to_string(), creation::MANIFEST.into()), ("data.txt".to_string(), b"x".to_vec())];
    let index = gay_formats::gay_file::index_yaml(&package::index("creation", Some("1.0.0"), Some("assets"), &files));
    let bytes = gay_formats::gay_file::gay_archive("creation-1.0.0", &files, &index, None).map_err(|e| Finding(e.to_string()))?;
    let Ok(c) = load::<Creation>(bytes.as_slice()) else { return Ok(()) };
    let again = creation::pack(&c.about, c.data_type, &c.data, &c.assets).map_err(|e| Finding(format!("a creation that was read can't be written: {e}")))?.1;
    if again.about != c.about || again.content != c.content {
        return Err(Finding(format!("written again, {:?} became {:?}", c.about, again.about)));
    }
    if creation::repack(&bytes).map_err(|e| Finding(format!("a creation that was read can't be packed again: {e}")))?.1 != c {
        return Err(Finding("packed again, it is not the same creation".into()));
    }
    // Whoever reads the pack as any other asset pack gets the same words.
    let text = std::str::from_utf8(data).map_err(|e| Finding(e.to_string()))?;
    let plain = load::<load::Yaml>(text.strip_prefix('\u{FEFF}').unwrap_or(text)).map_err(|e| Finding(format!("another YAML reader refuses it: {e}")))?.0;
    if plain["game"] != json!(c.about.game) || plain["version"] != json!(c.about.version) || plain.get("title").and_then(Value::as_str).unwrap_or_default() != c.about.credit.title.as_deref().unwrap_or_default() {
        return Err(Finding(format!("another YAML reader sees {plain}, not {:?}", c.about)));
    }
    Ok(())
}

fn code(data: &[u8]) {
    // The first byte picks the line the questions are about.
    let Some((&at, rest)) = data.split_first() else { return };
    let Ok(src) = std::str::from_utf8(rest) else { return };
    let sources = vec![("main.ys".to_string(), src.to_string())];
    let line = at as u32 % (src.lines().count() as u32 + 2);
    let name = src.split(|c: char| c.is_whitespace() || "()[]{}:".contains(c)).find(|w| !w.is_empty()).unwrap_or("x");
    let name = &name[..name.char_indices().nth(3).map_or(name.len(), |(i, _)| i)];
    for req in [
        json!({"op": "lint", "only": ["main.ys"], "defs": true}),
        json!({"op": "complete", "prefix": name, "file": "main.ys", "line": line}),
        json!({"op": "def-of", "name": name, "file": "main.ys", "line": line}),
        json!({"op": "refs", "name": name, "file": "main.ys", "line": line, "col": at as u32 % 40}),
    ] {
        let _ = big_stack(|| gay_ys_host::code::request(&req, &sources, PRELUDE));
    }
}

/// lint.yaml: read, then a lint of a small game with it. Whatever the file
/// says, the lint answers (its mistakes are lint-config problems).
fn lint_config(data: &[u8]) -> Result<(), Finding> {
    let Ok(text) = std::str::from_utf8(data) else { return Ok(()) };
    let config = load::lint_config(text);
    let sources = vec![("main.ys".to_string(), "defn f(a):\n  b =: 1  \n  =>: nosuch(a)\n".to_string())];
    let req = json!({"op": "lint", "layout": true, "config": config, "overrides": config.get("rules").cloned().unwrap_or(Value::Null)});
    match big_stack(|| gay_ys_host::code::request(&req, &sources, PRELUDE)) {
        Ok(a) if a["problems"].is_array() => Ok(()),
        other => Err(Finding(format!("lint with this lint.yaml gave no problems list: {other:?}"))),
    }
}

const TOKEN_KEY: &str = "hs256:fuzz-fuzz-fuzz-fuzz-fuzz-fuzz-fuzz-fuzz";

fn token(data: &[u8]) {
    let v = auth::Verifier::new(TOKEN_KEY, Some("iss".into()), Some("aud".into())).expect("the key parses");
    if let Ok(t) = std::str::from_utf8(data) {
        let _ = v.verify(t, 1_700_000_000);
    }
    // The signature stops most bytes before the claims are read, so also
    // sign any claims that parse and check those.
    if let Ok(Json(claims)) = load::<Json>(data) {
        let key = auth::Key::parse(TOKEN_KEY).expect("the key parses");
        if let Ok(t) = auth::issue(&key, &claims) {
            let _ = v.verify(&t, 1_700_000_000);
        }
    }
}
