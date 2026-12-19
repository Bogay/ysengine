//! The profiler's numbers for the page, from the desktop's code
//! (crates/gay-ys-host): each tick's times ([`FrameHistory`],
//! gay_ys_host::frames), the memory profiler's samples and report section
//! ([`MemoryWatch`], gay_ys_host::memory), and the profile files: rows,
//! report, collapsed stacks and Chrome trace events ([`profile_files`],
//! gay_ys_host::profile). engine.js keeps them and the studio's panels
//! (web/panels.js) show them.

use gay_ys_host::gay_ys::mem;
use gay_ys_host::{frames, memory, profile};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

/// Each kept tick's times (`game.stats.frames`), as the desktop keeps them.
#[wasm_bindgen]
#[derive(Default)]
pub struct FrameHistory(frames::FrameHistory);

#[wasm_bindgen]
impl FrameHistory {
    #[wasm_bindgen(constructor)]
    pub fn new() -> FrameHistory {
        FrameHistory::default()
    }

    /// The game's tick-rate (0: turn-based, counted as 60).
    #[wasm_bindgen(js_name = setRate)]
    pub fn set_rate(&mut self, rate: u32) {
        self.0.set_rate(rate);
    }

    /// Tick `tick` took `tick_ms`, `ys_ms` of it in YS; a tick that runs
    /// again (a rollback) replaces it and the ticks after it.
    pub fn tick(&mut self, tick: f64, tick_ms: f64, ys_ms: f64) {
        self.0.tick(tick.max(0.0) as u64, tick_ms, ys_ms);
    }

    /// A frame interval of `ms`, while the newest tick was on screen.
    pub fn frame(&mut self, ms: f64) {
        self.0.frame(ms);
    }

    /// The GPU's frame time, read while the newest tick was on screen.
    pub fn gpu(&mut self, ms: f64) {
        self.0.gpu(ms);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The report's `frames` section, as JSON text.
    pub fn report(&self) -> String {
        self.0.report().to_string()
    }
}

/// The memory profiler's samples (`game.mem`): one a game second while
/// the profiler is on (crates/gay/src/tools/memprof.rs on the desktop).
/// The page keeps no time-travel history, so its history bytes are 0;
/// every runtime on a page shares one wasm memory, so the heap is the page's.
#[wasm_bindgen]
#[derive(Default)]
pub struct MemoryWatch(memory::Watch);

#[wasm_bindgen]
impl MemoryWatch {
    #[wasm_bindgen(constructor)]
    pub fn new() -> MemoryWatch {
        MemoryWatch::default()
    }

    #[wasm_bindgen(getter)]
    pub fn on(&self) -> bool {
        self.0.on()
    }

    /// Turn sampling on (from no samples) or off; true when it just turned
    /// on, and then the page's heap peak starts again too.
    pub fn set(&mut self, on: bool) -> bool {
        let started = self.0.set(on);
        if started {
            gay_ys_host::gay_ys::mem::reset_peak();
        }
        started
    }

    /// A sample: the state's bytes and the page's heap at `tick`.
    pub fn push(&mut self, tick: f64, state_bytes: f64, heap_bytes: f64) {
        self.0.push(sample(tick, state_bytes, heap_bytes));
    }

    /// The report's `memory` section as JSON text, with a sample taken now;
    /// `state` is the runtime's state_memory answer (JSON text).
    pub fn section(&mut self, tick: f64, state_bytes: f64, heap_bytes: f64, state: &str, rate: u32) -> String {
        self.0.push(sample(tick, state_bytes, heap_bytes));
        let state: Value = serde_json::from_str(state).unwrap_or(Value::Null);
        let heap = memory::Heap { runtime: "ysc (browser)", peak: mem::peak(), limit: mem::limit() };
        let counts = state.get("state-values").cloned().unwrap_or(Value::Null);
        let largest = state.get("largest").cloned().unwrap_or_else(|| json!([]));
        memory::section(&self.0, heap, counts, largest, rate).to_string()
    }
}

fn sample(tick: f64, state_bytes: f64, heap_bytes: f64) -> memory::Sample {
    memory::Sample {
        tick: tick.max(0.0) as u64,
        state_bytes: state_bytes.max(0.0) as usize,
        heap_bytes: heap_bytes.max(0.0) as usize,
        ..Default::default()
    }
}

/// Bytes for people: `812 B`, `14.2 KB`, `1.2 MB`.
#[wasm_bindgen(js_name = memorySize)]
pub fn memory_size(bytes: f64) -> String {
    memory::size(bytes.max(0.0) as usize)
}

/// Calls the profiler's timeline keeps (the last ones), as on the desktop.
#[wasm_bindgen(js_name = traceCalls)]
pub fn trace_calls() -> u32 {
    profile::TRACE_CALLS as u32
}

/// Line `line` of the prelude program this module was built with, as
/// `{file: "prelude/<module>.ys", line}`, or undefined.
#[wasm_bindgen(js_name = preludePlace)]
pub fn prelude_place(line: u32) -> JsValue {
    let modules = crate::runtime::PRELUDE_MODULES.iter().map(|(f, n)| (*f, *n as u32));
    match profile::prelude_place_in(modules, line) {
        Some((file, line)) => place_js(&file, line),
        None => JsValue::UNDEFINED,
    }
}

fn place_js(file: &str, line: u32) -> JsValue {
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"file".into(), &file.into());
    let _ = js_sys::Reflect::set(&o, &"line".into(), &line.into());
    o.into()
}

/// From a runtime's profile_take_all answer (JSON text), each place mapped
/// by `place(file, line)` to `{file, line}` (null: the engine's own code),
/// over `ticks` ticks: JSON text with `rows` (the functions, most self time
/// first) and, with `report`, `report` (the desktop's `--profile-out` keys;
/// the caller adds `frames` and `memory`; `gpu_ms`: the GPU's time a frame,
/// when timed), `folded` (collapsed stacks) and `trace` (Chrome trace
/// events, named `title`).
#[wasm_bindgen(js_name = profileFiles)]
pub fn profile_files(all: &str, place: &js_sys::Function, ticks: f64, report: bool, gpu_ms: Option<f64>, title: &str) -> String {
    let all: Value = serde_json::from_str(all).unwrap_or(Value::Null);
    let mut p = profile::Profile::from_json(&all, |file, line| {
        let got = place.call2(&JsValue::NULL, &file.into(), &line.into()).ok()?;
        let file = js_sys::Reflect::get(&got, &"file".into()).ok()?.as_string()?;
        let line = js_sys::Reflect::get(&got, &"line".into()).ok()?.as_f64().unwrap_or(0.0);
        Some((file, line.max(0.0) as u32))
    });
    p.ticks = ticks.max(0.0) as u64;
    let rows: Vec<Value> = p.rows.iter().map(profile::Row::to_json).collect();
    let mut out = json!({ "rows": rows });
    if report {
        let mut r = profile::report(profile::ReportBase { runtime: "ysc (browser)".into(), profile: &p, gpu: None });
        r.insert("gpu".into(), gpu_ms.map_or(Value::Null, |ms| json!({"timed": true, "ms-per-frame": ms})));
        out["report"] = Value::Object(r);
        out["folded"] = json!(p.folded());
        out["trace"] = p.trace_json(title);
    }
    out.to_string()
}
