//! The game's process of `gay mcp`: JSON lines on stdin and stdout, one reply a request. The game
//! runs on the tick path of `gay shot --input` ([`Headless::step`]), which answers its picks, file
//! reads and loads, so what happens here happens again when its inputs are played back.
//!
//!   {"op" "begin" "saves" {..} "locales" [..] "platform" p "params" {..}}  as the first request: start from these; "head" as below
//!   {"op" "about"}                          its title, size, rate and keys
//!   {"op" "step" "inputs" [..] "hash" b "exact" b}  an update on each; "ran" has the inputs with their answers
//!   {"op" "state" "paths" {name path} "depth" n}
//!   {"op" "eval" "code" ys "set" b}
//!   {"op" "picture" "width" w}              "png" in base64
//!   {"op" "keep" "id" n "drop" n}, {"op" "back" "id" n}
//!   {"op" "hash"}, {"op" "head"}            the state's hash; a recording's first line
//!
//! Every reply has "tick", and "error" while the game stands on one. "problem" is what was wrong
//! with the request.

use crate::Headless;
use anyhow::Result;
use base64::Engine as _;
use gay_core::game::{self, Game, Rest};
use gay_core::save::Saves;
use gay_render::host_input::{MOST_AGAIN, again_after, has_edge};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Write};
use std::path::PathBuf;

/// Lists longer than this are given by their length in an outline.
const LONG: usize = 12;

pub(super) fn serve(dir: PathBuf, seed: u64, live: bool) -> Result<()> {
    crate::host::die_with_parent();
    let mut out = crate::host::protocol_out();
    game::set_mode("mcp");
    gay_formats::notes::keep();
    let mut play = Play { dir, seed, live, saves: Map::new(), on: None, failed: String::new(), kept: BTreeMap::new(), hashes: 0, wake: None };
    let mut first = true;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        // The other end is `gay mcp` itself.
        let reply = match gay_formats::load::trusted_json(&line) {
            Ok(req) => {
                if std::mem::take(&mut first) {
                    play.begin(&req);
                }
                play.reply(&req)
            }
            Err(e) => json!({"tick": 0, "problem": format!("bad request: {e}")}),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}

struct Play {
    dir: PathBuf,
    seed: u64,
    live: bool,
    /// The slots it starts with: none, but for playing a recording of a game elsewhere.
    saves: Map<String, Value>,
    /// None while the game can't be opened at all, for the reason in `failed`.
    on: Option<Headless>,
    failed: String,
    /// What the kept ticks need besides `Game::snap`.
    kept: BTreeMap<u64, Rest>,
    /// Counts the hashes taken: each is kept under a number, and the one before is dropped.
    hashes: u64,
    /// A turn-based game asked to be woken after this many seconds.
    wake: Option<f64>,
}

impl Play {
    /// Open the game, on the first request: a `begin` says what a game elsewhere started from.
    fn begin(&mut self, req: &Value) {
        if req["op"] == "begin" {
            self.saves = req["saves"].as_object().cloned().unwrap_or_default();
            game::set_player_locales(req["locales"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect());
            game::set_played_on(req["platform"].as_str().unwrap_or(""));
            game::set_start_params(game::params::from_head(req));
        }
        self.open();
    }

    fn open(&mut self) {
        let opened = Game::open(&self.dir, self.seed, Saves::memory(self.saves.clone())).and_then(|mut g| {
            g.history = 0;
            crate::host_answers::set_live(&mut g, self.live);
            Headless::with_game(g, VecDeque::new(), 1.0)
        });
        match opened {
            Ok(h) => self.on = Some(h),
            Err(e) => self.failed = format!("{e:#}"),
        }
    }

    fn reply(&mut self, req: &Value) -> Value {
        let mut out = Map::new();
        self.reload(&mut out);
        let op = req["op"].as_str().unwrap_or("");
        match &mut self.on {
            Some(_) => {
                if let Err(e) = self.answer(op, req, &mut out) {
                    out.insert("problem".into(), json!(e));
                }
            }
            None if op == "begin" || op == "about" || op == "step" => {}
            None => {
                out.insert("problem".into(), json!(format!("the game does not start: {}", self.failed)));
            }
        }
        match &self.on {
            Some(h) => {
                out.insert("tick".into(), json!(h.game.tick));
                if let Some(e) = &h.game.error {
                    out.insert("error".into(), json!(e));
                }
            }
            None => {
                out.insert("tick".into(), json!(0));
                out.insert("error".into(), json!(self.failed));
            }
        }
        let notes = gay_formats::notes::take();
        if !notes.is_empty() {
            out.insert("notes".into(), json!(notes));
        }
        Value::Object(out)
    }

    /// Take in files that changed since the last request, as a window does while it runs.
    fn reload(&mut self, out: &mut Map<String, Value>) {
        let Some(h) = &mut self.on else {
            self.open();
            if let Some(h) = &self.on {
                out.insert("restarted".into(), json!(true));
                out.insert("agent".into(), h.game.raw_config["plugins"]["agent"].clone());
            }
            return;
        };
        let starts = h.game.starts;
        let changed = h.game.poll_scenes() | h.game.poll_reload();
        if !changed {
            return;
        }
        h.gpu.reload_assets();
        if !h.game.config.resizable {
            h.size = (h.game.config.width, h.game.config.height);
        }
        out.insert("reloaded".into(), json!(true));
        out.insert("agent".into(), h.game.raw_config["plugins"]["agent"].clone());
        // A changed macro, or code that did not load before: init ran, and the kept ticks are gone.
        if h.game.starts != starts {
            self.kept.clear();
            self.wake = None;
            out.insert("restarted".into(), json!(true));
        }
    }

    fn answer(&mut self, op: &str, req: &Value, out: &mut Map<String, Value>) -> Result<(), String> {
        let Some(h) = &mut self.on else { return Ok(()) };
        match op {
            "about" => {
                let c = &h.game.config;
                out.insert("title".into(), json!(c.title));
                out.insert("width".into(), json!(c.width));
                out.insert("height".into(), json!(c.height));
                out.insert("tick-rate".into(), json!(c.tick_rate));
                out.insert("agent".into(), h.game.raw_config["plugins"]["agent"].clone());
                out.insert("keys".into(), json!(crate::fuzz::key_names(&h.game)));
            }
            "step" => {
                let inputs = req["inputs"].as_array().cloned().unwrap_or_default();
                self.step(inputs, req["exact"] == true, req["until"].as_u64(), out);
                if req["hash"] == true {
                    self.hash(out);
                }
            }
            "hash" => self.hash(out),
            "begin" | "head" => {
                out.insert("head".into(), crate::app::recording_head(&h.game, &json!(self.saves)));
            }
            "state" => {
                let v = if req["paths"].is_object() { h.game.state_paths(&req["paths"]) } else { h.game.state().clone() };
                for n in if req["paths"].is_object() { astray(&req["paths"], &v, &mut |p| h.game.state_paths(&json!({"at": p}))["at"].clone()) } else { Vec::new() } {
                    gay_core::note!("{n}");
                }
                out.insert("state".into(), shown(v, req));
            }
            "eval" => {
                let v = eval(req["code"].as_str().unwrap_or(""), req["set"] == true, &mut |code, set| h.game.console(code, set))?;
                out.insert("value".into(), v);
            }
            "picture" => {
                let scale = req["width"].as_f64().unwrap_or(640.0) / f64::from(h.size.0.max(1));
                let img = h.render_scaled(scale).map_err(|e| format!("drawing: {e:#}"))?;
                let mut png = std::io::Cursor::new(Vec::new());
                img.write_to(&mut png, image::ImageFormat::Png).map_err(|e| format!("the picture: {e}"))?;
                out.insert("width".into(), json!(img.width()));
                out.insert("height".into(), json!(img.height()));
                out.insert("png".into(), json!(base64::engine::general_purpose::STANDARD.encode(png.into_inner())));
            }
            "keep" => {
                if h.hosts.used {
                    return Err("this game runs other games inside it, which a checkpoint can't keep".into());
                }
                let id = req["id"].as_u64().unwrap_or(0);
                h.game.snap(id).map_err(|e| format!("keeping the state: {e}"))?;
                self.kept.insert(id, h.game.rest());
                if let Some(old) = req["drop"].as_u64() {
                    h.game.drop_frames(&[old]);
                    self.kept.remove(&old);
                }
            }
            "back" => {
                let id = req["id"].as_u64().unwrap_or(0);
                let rest = self.kept.get(&id).ok_or("the game started over since, and the checkpoint went with it")?;
                h.game.load(id).map_err(|e| format!("going back: {e}"))?;
                h.game.set_rest(rest);
                self.wake = None;
            }
            other => return Err(format!("unknown request {other:?}")),
        }
        Ok(())
    }

    /// An update on each input. `exact`: they are a recording's, which has every update; without
    /// it a turn-based game also gets the updates it asks for (`update-again`, `wake-in`), as a
    /// window gives them. `until`: stop after the update that answers this call of one of the
    /// game's own tools (plugins/agent).
    fn step(&mut self, inputs: Vec<Value>, exact: bool, until: Option<u64>, out: &mut Map<String, Value>) {
        let Some(h) = &mut self.on else { return };
        let (mut ran, mut logs, mut done, mut quit) = (Vec::new(), Vec::new(), 0, false);
        'all: for mut input in inputs {
            let mut again = 0;
            loop {
                // Read before the update, which may change the rate.
                let turns = h.game.config.tick_rate == 0;
                if !exact {
                    if let Some(edit) = h.game.take_scene_edit() {
                        input["scene-edit"] = edit;
                    }
                    if turns && again == 0 && self.wake.is_some() && !has_edge(&input) {
                        input["woke"] = json!("timer");
                    }
                }
                self.wake = None;
                h.inputs = VecDeque::from([input]);
                if !h.step() {
                    break 'all;
                }
                let (got, fx) = std::mem::take(&mut h.last);
                let next = again_after(&got);
                if !exact {
                    ran.push(got);
                }
                logs.extend(fx.iter().filter_map(|e| e.get("log")).map(crate::host::ops::log_text));
                quit = fx.iter().any(|e| e.get("quit").is_some());
                self.wake = fx.iter().filter_map(|e| e.get("wake-in")).filter_map(Value::as_f64).next_back().filter(|_| turns);
                let answer = until.and_then(|id| fx.iter().map(|e| &e["to-host"]["agent"]).find(|a| a["id"] == id));
                if let Some(a) = answer {
                    out.insert("answer".into(), a.clone());
                }
                if h.game.error.is_some() || quit || answer.is_some() {
                    done += 1;
                    break 'all;
                }
                again += 1;
                if exact || !turns || again > MOST_AGAIN || !fx.iter().any(|e| e["update-again"] == true) {
                    break;
                }
                input = next;
            }
            done += 1;
        }
        out.insert("done".into(), json!(done));
        out.insert("ran".into(), json!(ran));
        out.insert("logs".into(), json!(logs));
        if quit {
            out.insert("quit".into(), json!(true));
        }
        if let Some(w) = self.wake {
            out.insert("wake-in".into(), json!(w));
        }
    }

    fn hash(&mut self, out: &mut Map<String, Value>) {
        let Some(h) = &mut self.on else { return };
        let old = self.hashes;
        self.hashes += 1;
        if let Some(v) = h.game.state_hash(self.hashes, (old > 0).then_some(old)) {
            out.insert("hash".into(), json!(v));
        }
    }
}

/// `code` as `Game::console` runs it, by the rule of the editor's Console (`ed-con-code`): one line
/// with no `key: value` in it is an expression, whose value is the answer.
fn program(code: &str, set: bool) -> String {
    let code = code.trim();
    let code = code.strip_prefix("!ys-0").map_or(code, str::trim_start);
    let b = code.as_bytes();
    let pair = (0..b.len()).any(|i| b[i] == b':' && (i == 0 || b[i - 1] != b':') && b.get(i + 1).is_none_or(u8::is_ascii_whitespace));
    if set || pair || code.contains('\n') || code.starts_with('#') { code.to_string() } else { format!("=>: {code}") }
}

/// Run the code of an `eval`. Code with a mistake that would give a wrong value without an error
/// doesn't run, and code that doesn't compile comes with how to write it.
pub(super) fn eval(code: &str, set: bool, run: &mut dyn FnMut(&str, bool) -> Result<Value, String>) -> Result<Value, String> {
    let code = program(code, set);
    let whole = if set { format!("!ys-0\n=>: engine-set-state({code})\n") } else { format!("!ys-0\n{code}\n") };
    let wrong = gay_ys_host::traps::errors_in(&whole);
    if let Some(w) = wrong.as_ref().filter(|w| !w.is_empty()) {
        return Err(format!("not run, since it would give a wrong value: {}", w.join("\n")));
    }
    run(&code, set).map_err(|e| if wrong.is_none() { format!("{}\n{HOW}", e.trim_end()) } else { e })
}

const HOW: &str = "How to write it: `count(S.enemies)`, `filter(fn([e] (e.hp > 0)) S.enemies)`, `map(\\(_.kind) S.enemies)`. \
An operator has parentheses around it and its two sides: `(1 + 2) * 3`. A map is `hash-map(\"a\" 1)`, not `{...}`, and a list `vector(1 2)`. \
With several lines, each gives a value a name and the last starts with `=>:`, such as `n =: count(S.enemies)` and then `=>: n * 2`.";

/// For the paths that gave nothing: where each leaves the state, if it does. A nil that is there is
/// not worth a word. `at` reads the state at one path.
pub(super) fn astray(paths: &Value, found: &Value, at: &mut dyn FnMut(&[Value]) -> Value) -> Vec<String> {
    let mut notes = Vec::new();
    for (name, path) in paths.as_object().into_iter().flatten() {
        let Some(path) = path.as_array().filter(|p| !p.is_empty() && found[name].is_null()) else { continue };
        let dotted = |p: &[Value]| p.iter().map(|k| k.as_str().map_or_else(|| k.to_string(), str::to_string)).collect::<Vec<_>>().join(".");
        // The deepest part that is there.
        for n in (0..path.len()).rev() {
            let at = at(&path[..n]);
            if at.is_null() && n > 0 {
                continue;
            }
            let (place, key) = (if n == 0 { "the state".to_string() } else { dotted(&path[..n]) }, dotted(&path[n..=n]));
            let why = match &at {
                Value::Object(m) if m.contains_key(&key) => break,
                Value::Object(m) => match gay_formats::config_keys::nearest(&key, m.keys().map(String::as_str)) {
                    Some(k) => format!("{place} has no \"{key}\"; did you mean \"{k}\"?"),
                    None if m.is_empty() => format!("{place} is an empty map"),
                    None => format!("{place} has no \"{key}\", only {}{}", m.keys().take(NAMED).cloned().collect::<Vec<_>>().join(", "), if m.len() > NAMED { ", ..." } else { "" }),
                },
                Value::Array(a) if path[n].as_u64().is_some_and(|i| i < a.len() as u64) => break,
                Value::Array(a) => format!("{place} is a list of {}", a.len()),
                other => format!("{place} is {other}"),
            };
            notes.push(format!("{}: {why}", dotted(path)));
            break;
        }
    }
    notes
}

/// The keys of a map that a note about a misspelt one lists.
const NAMED: usize = 20;

/// What a `state` request shows of what it read: down to its `depth`.
pub(super) fn shown(v: Value, req: &Value) -> Value {
    match req["depth"].as_u64() {
        // The names the caller gave are not a level of the state.
        Some(d) => outline(&v, d + u64::from(req["paths"].is_object())),
        None => v,
    }
}

/// `v` down to `depth` levels: a map below that and a long list are given by their size.
fn outline(v: &Value, depth: u64) -> Value {
    match v {
        Value::Object(m) if depth == 0 && !m.is_empty() => json!(format!("(a map of {})", m.len())),
        Value::Array(a) if a.len() > LONG || (depth == 0 && !a.is_empty()) => json!(format!("(a list of {})", a.len())),
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), outline(x, depth.saturating_sub(1)))).collect::<Map<_, _>>().into(),
        Value::Array(a) => a.iter().map(|x| outline(x, depth.saturating_sub(1))).collect(),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outline_gives_sizes_below_its_depth() {
        let v = json!({"hero": {"pos": [1, 2], "bag": {"gold": 3}}, "map": vec![0; 40], "none": {}, "n": 7});
        assert_eq!(outline(&v, 2), json!({"hero": {"pos": "(a list of 2)", "bag": "(a map of 1)"}, "map": "(a list of 40)", "none": {}, "n": 7}));
        assert_eq!(outline(&v, 0), json!("(a map of 4)"));
        assert_eq!(outline(&v["hero"], 9), v["hero"]);
    }

    #[test]
    fn one_line_is_an_expression_unless_it_has_a_pair() {
        assert_eq!(program(" count(S.xs) ", false), "=>: count(S.xs)");
        assert_eq!(program("std::str(1)", false), "=>: std::str(1)");
        assert_eq!(program("defn f(x): x", false), "defn f(x): x");
        assert_eq!(program("say: 1", false), "say: 1");
        assert_eq!(program("assoc(S \"n\" 1)", true), "assoc(S \"n\" 1)");
    }
}
