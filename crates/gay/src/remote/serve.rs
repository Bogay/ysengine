//! What a linked game does with the editor's requests (src/remote/mod.rs),
//! apart from running updates, which is the app's (src/app/remote.rs).

use super::Remote;
use gay_core::game::Game;
use serde_json::{json, Map, Value};

/// The most updates one `step` request runs.
const MAX_STEP: u64 = 600;

/// How wide a `shot` is when the request doesn't say, and the widest it gives.
pub(crate) const SHOT_WIDTH: u32 = 640;
const MAX_SHOT_WIDTH: u64 = 3840;

/// What the app does for a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Ask {
    /// Reply with this (and the game as it is).
    Reply(Map<String, Value>),
    /// Run this many updates on the device's own input, then reply.
    Step(u64),
    /// Run an update on each of these inputs, which the request sent in
    /// place of the device's own, then reply.
    StepOn(Vec<Value>),
    /// Lay these files (all the editor sent) over the game's folder, then
    /// reply (src/remote/sync.rs).
    Files(Value),
    /// Draw the game's picture now, at most this many pixels wide, and
    /// reply with it (`shot`).
    Shot(u32),
    /// Start the game again (its `init`), then reply (`restart`).
    Restart,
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
            let n = req.get("ticks").and_then(Value::as_u64).unwrap_or(1).min(MAX_STEP);
            match sent_inputs(g, n as usize, req) {
                Ok(Some(inputs)) => return Ask::StepOn(inputs),
                Ok(None) => return Ask::Step(n),
                Err(e) => {
                    extra.insert("problem".into(), json!(e));
                }
            }
        }
        // A test starts every run from the same seed, as a recording's first line names it.
        "restart" => {
            if let Some(seed) = req.get("seed").and_then(Value::as_u64) {
                g.seed = seed;
            }
            return Ask::Restart;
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
        "shot" => {
            let width = req.get("width").and_then(Value::as_u64).unwrap_or(u64::from(SHOT_WIDTH));
            return Ask::Shot(width.clamp(16, MAX_SHOT_WIDTH) as u32);
        }
        _ if crate::host::ops::side_op(g, frames, op, req, &mut extra) => {}
        other => {
            extra.insert("problem".into(), json!(format!("a remote game does not answer {other:?}")));
        }
    }
    Ask::Reply(extra)
}

/// The inputs a `step` request sends, if it sends any: `"inputs"`, one an
/// update (a recording's lines; `dt` is the tick's when left out), or
/// `"input"` for the first of `n` updates, the rest holding its keys and
/// mouse down, as a hosted game's `step` (gay_render::host_input::step_inputs).
fn sent_inputs(g: &Game, n: usize, req: &Value) -> Result<Option<Vec<Value>>, String> {
    let dt = match g.config.tick_rate {
        0 => 0.0,
        rate => 1.0 / rate as f64,
    };
    match (req.get("inputs"), req.get("input")) {
        (Some(Value::Array(all)), _) => {
            if all.len() as u64 > MAX_STEP {
                return Err(format!("step: {} inputs, and one request runs {MAX_STEP} updates at most", all.len()));
            }
            let mut inputs = all.clone();
            for i in &mut inputs {
                if !i.is_object() {
                    return Err(format!("step: an input is a map, not {i}"));
                }
                if i.get("dt").is_none() {
                    i["dt"] = json!(dt);
                }
            }
            Ok(Some(inputs))
        }
        (Some(other), _) if !other.is_null() => Err(format!("step: \"inputs\" is a list of inputs, not {other}")),
        (_, Some(first)) if first.is_object() => Ok(Some(gay_render::host_input::step_inputs(n, dt, Some(first)))),
        (_, Some(other)) if !other.is_null() => Err(format!("step: \"input\" is a map, not {other}")),
        _ => Ok(None),
    }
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
