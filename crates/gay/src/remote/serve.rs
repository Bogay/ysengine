//! What a linked game does with the editor's requests (src/remote/mod.rs),
//! apart from running updates, which is the app's (src/app/remote.rs).

use super::Remote;
use gay_core::game::Game;
use serde_json::{json, Map, Value};

/// The most updates one `step` request runs.
const MAX_STEP: u64 = 600;

/// What the app does for a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Ask {
    /// Reply with this (and the game as it is).
    Reply(Map<String, Value>),
    /// Run this many updates, then reply.
    Step(u64),
    /// Lay these files (all the editor sent) over the game's folder, then
    /// reply (src/remote/sync.rs).
    Files(Value),
    /// Draw the game's picture now and reply with it (`shot`).
    Shot,
    /// The editor is done: no reply.
    Close,
}

/// Answer one request, apart from a step's updates.
pub(crate) fn answer(g: &mut Game, frames: &mut gay_ys_host::frames::FrameHistory, r: &mut Remote, req: &Value) -> Ask {
    let op = req.get("op").and_then(Value::as_str).unwrap_or("");
    let mut extra = Map::new();
    match op {
        "poll" => {}
        "pause" => r.set_held(true),
        "play" => r.set_held(false),
        "step" => {
            r.set_held(true);
            return Ask::Step(req.get("ticks").and_then(Value::as_u64).unwrap_or(1).min(MAX_STEP));
        }
        "close" => {
            r.set_held(false);
            return Ask::Close;
        }
        "scene-edit" => g.add_scene_edit(req.get("edit").cloned().unwrap_or(Value::Null)),
        "files" => match r.merge_files(req.get("files").unwrap_or(&Value::Null)) {
            Ok(all) => return Ask::Files(all),
            Err(e) => {
                extra.insert("problem".into(), json!(e));
            }
        },
        "shot" => return Ask::Shot,
        _ if crate::host::ops::side_op(g, frames, op, req, &mut extra) => {}
        other => {
            extra.insert("problem".into(), json!(format!("a remote game does not answer {other:?}")));
        }
    }
    Ask::Reply(extra)
}

/// A reply: `extra` and the game as it is (see src/remote/mod.rs).
/// `playing`: it updates (no pause by the editor or the dev overlay).
pub(crate) fn reply(g: &Game, r: &mut Remote, playing: bool, mut extra: Map<String, Value>) -> Value {
    let logs = r.take_logs();
    if !logs.is_empty() {
        extra.insert("logs".into(), Value::Array(logs));
    }
    extra.insert("tick".into(), json!(g.tick));
    extra.insert("rate".into(), json!(g.config.tick_rate));
    extra.insert("config".into(), g.raw_config.clone());
    extra.insert("title".into(), json!(g.config.title));
    extra.insert("playing".into(), json!(playing && !g.debug_paused()));
    if let Some(e) = &g.error {
        extra.insert("error".into(), json!(e));
    }
    crate::host::ops::debug_reply(g, &mut extra);
    Value::Object(extra)
}
