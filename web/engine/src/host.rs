//! Hosted games' geometry and input routing for web/host.js: where a
//! view's `viewport` commands land (crates/gay-render/src/draw/) and what a hosted game gets
//! of its host's input (crates/gay-render/src/host_input.rs), the same code as the desktop's.
//!
//! Everything crosses as JSON text the page wrote itself. A placement is
//! `{id rect outer game input camera3d view3d}`, as `draw::Placement`.

use crate::draw::{self, HostedView, Placement};
use crate::host_input;
use crate::load::trusted_json;
use crate::packed;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn parse(text: &str) -> Value {
    trusted_json(text).unwrap_or(Value::Null)
}

fn fixed<const N: usize>(v: Option<&Value>) -> Option<[f32; N]> {
    let a = v?.as_array()?;
    if a.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64()? as f32;
    }
    Some(out)
}

fn placement_json(p: &Placement) -> Value {
    json!({"id": p.id, "rect": p.rect, "outer": p.outer, "game": p.game, "input": p.input, "camera3d": p.camera3d, "view3d": {"cut-y": p.view3d.cut_y, "full-bright": p.view3d.full_bright}})
}

fn placement_of(v: &Value) -> Option<Placement> {
    Some(Placement {
        id: v.get("id")?.as_str()?.to_string(),
        rect: fixed(v.get("rect"))?,
        outer: fixed(v.get("outer"))?,
        game: fixed(v.get("game"))?,
        input: v.get("input").and_then(Value::as_bool).unwrap_or(false),
        camera3d: v.get("camera3d").filter(|c| !c.is_null()).cloned(),
        view3d: v.get("view3d").and_then(|w| draw::View3d::of(w).ok()).unwrap_or_default(),
    })
}

/// `{id: {size: [w h], scale}}` as the hosted games viewports() needs.
fn shapes(text: &str) -> draw::Hosted {
    let v = parse(text);
    let Some(m) = v.as_object() else { return Default::default() };
    m.iter()
        .map(|(id, s)| {
            let [w, h] = fixed::<2>(s.get("size")).unwrap_or([800.0, 600.0]);
            let scale = s.get("scale").and_then(Value::as_str).unwrap_or("fit").to_string();
            let game = HostedView {
                view: Vec::new(),
                size: (w.max(0.0) as u32, h.max(0.0) as u32),
                scale,
                background: Value::Null,
                error: None,
                linear: false,
            };
            (id.clone(), std::sync::Arc::new(game))
        })
        .collect()
}

fn placements(list: Vec<Placement>) -> String {
    Value::Array(list.iter().map(placement_json).collect()).to_string()
}

/// draw::viewports of a view given as JSON (a list of commands, or one).
#[wasm_bindgen(js_name = hostViewports)]
pub fn host_viewports(view: &str, shapes_json: &str) -> String {
    let hosted = shapes(shapes_json);
    match parse(view) {
        Value::Array(cmds) => placements(draw::viewports(cmds.iter(), &hosted)),
        Value::Null => "[]".into(),
        one => placements(draw::viewports(std::iter::once(&one), &hosted)),
    }
}

/// draw::viewports of a packed view (crates/gay-render/src/packed.rs), without unpacking it.
#[wasm_bindgen(js_name = hostViewportsPacked)]
pub fn host_viewports_packed(view: &[u8], shapes_json: &str) -> String {
    placements(draw::viewports(packed::commands(view), &shapes(shapes_json)))
}

/// draw::viewport_transform: the hosted game's canvas `[w h]` with config
/// `scale` fitted into `rect`, then the 2D `camera` (JSON, or null).
#[wasm_bindgen(js_name = viewportTransform)]
pub fn viewport_transform(rect: &[f32], w: u32, h: u32, scale: &str, camera: &str) -> Vec<f32> {
    let [x, y, rw, rh] = <[f32; 4]>::try_from(rect).unwrap_or_default();
    let camera = parse(camera);
    let camera = camera.is_object().then_some(&camera);
    draw::viewport_transform([x, y, rw, rh], (w, h), scale, camera).to_vec()
}

/// Is canvas point (x, y) inside the placement's rect?
#[wasm_bindgen(js_name = placementContains)]
pub fn placement_contains(place: &str, x: f32, y: f32) -> bool {
    placement_of(&parse(place)).is_some_and(|p| p.contains([x, y]))
}

/// Canvas point (x, y) in the placed hosted game's canvas.
#[wasm_bindgen(js_name = placementToGame)]
pub fn placement_to_game(place: &str, x: f32, y: f32) -> Vec<f32> {
    placement_of(&parse(place)).map_or([x, y], |p| p.to_game([x, y])).to_vec()
}

/// host_input::routed: what the game placed at `place` (JSON, or null when
/// it isn't shown with `input: true`) gets of `input`.
#[wasm_bindgen(js_name = hostRouted)]
pub fn host_routed(input: &str, place: &str) -> String {
    let place = placement_of(&parse(place));
    host_input::routed(&parse(input), place.as_ref()).to_string()
}

/// host_input::gather: input held while busy, and the input after it.
#[wasm_bindgen(js_name = hostGather)]
pub fn host_gather(old: &str, new: &str) -> String {
    host_input::gather(parse(old), parse(new)).to_string()
}

/// host_input::without_edges: the input with nothing just pressed or typed.
#[wasm_bindgen(js_name = hostWithoutEdges)]
pub fn host_without_edges(input: &str) -> String {
    host_input::without_edges(&parse(input)).to_string()
}

/// host_input::has_edge: something a turn-based game updates on.
#[wasm_bindgen(js_name = hostHasEdge)]
pub fn host_has_edge(input: &str) -> bool {
    host_input::has_edge(&parse(input))
}

/// host_input::fill_input: a partial input in the shape of a live one.
#[wasm_bindgen(js_name = hostFillInput)]
pub fn host_fill_input(input: &str, dt: f64, tick: f64) -> String {
    let mut v = parse(input);
    host_input::fill_input(&mut v, dt, tick as u64);
    v.to_string()
}
