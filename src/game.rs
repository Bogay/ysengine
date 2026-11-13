//! The Elm-style contract between the engine and a YS game.
//!
//! A game folder contains `main.ys` defining:
//!   config()            -> map  (optional: title, width, height, tick-rate, background)
//!   init(env)           -> state           (env has "seed", "width", "height", "saves", "data")
//!   update(state input) -> state | fx(state effect...)
//!   view(state)         -> list of draw commands
//!
//! All data crosses the boundary as JSON. The engine owns time, input,
//! randomness seeds, rendering and effects; the game is pure functions.

use crate::save::{self, Saves};
use crate::ys::{Ys, YsError};
use anyhow::{Context, Result};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// `src/prelude/*.ys`, joined in file-name order by build.rs.
pub const PRELUDE: &str = include_str!(concat!(env!("OUT_DIR"), "/prelude.ys"));
pub const DRIVER: &str = include_str!("driver.ys");
/// expect/near/check, for `gay-engine test` and the prelude tests.
pub const TEST_ASSERT: &str = include_str!("test-assert.ys");

#[derive(Debug, Clone)]
pub struct Config {
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// Logic ticks per second. 0 = turn-based: update runs only on input.
    pub tick_rate: u32,
    pub background: [f32; 4],
}

impl Config {
    fn from_json(v: &Value) -> Config {
        let num = |k: &str, d: u64| v.get(k).and_then(Value::as_u64).unwrap_or(d);
        Config {
            title: v.get("title").and_then(Value::as_str).unwrap_or("GAY Engine").to_string(),
            width: num("width", 800) as u32,
            height: num("height", 600) as u32,
            tick_rate: num("tick-rate", 60) as u32,
            background: v
                .get("background")
                .and_then(crate::draw::parse_color)
                .unwrap_or([0.05, 0.05, 0.08, 1.0]),
        }
    }
}

pub struct Game {
    ys: Ys,
    pub dir: PathBuf,
    main_path: PathBuf,
    mtime: Option<SystemTime>,
    pub config: Config,
    pub state: Value,
    pub view: Vec<Value>,
    /// Shaders registered by `defshader`: {name: {wgsl, params}}.
    pub shaders: Value,
    /// A YS error that has paused the game until the source is fixed.
    pub error: Option<String>,
    pub tick: u64,
    pub seed: u64,
    /// Save slots, passed to init as env.saves and changed by `save` effects.
    pub saves: Saves,
    /// `data/*.json`, passed to init as env.data.
    pub data: Map<String, Value>,
    /// How long the last init/update/view call spent inside libys.
    pub ys_time: Duration,
}

impl Game {
    pub fn open(dir: &Path, seed: u64, saves: Saves) -> Result<Game> {
        let ys = Ys::open()?;
        let main_path = dir.join("main.ys");
        let mut game = Game {
            ys,
            dir: dir.to_path_buf(),
            main_path,
            mtime: None,
            config: Config::from_json(&Value::Null),
            state: Value::Null,
            view: Vec::new(),
            shaders: Value::Null,
            error: None,
            tick: 0,
            seed,
            saves,
            data: Map::new(),
            ys_time: Duration::ZERO,
        };
        game.load_source().context("loading game")?;
        if game.error.is_none() {
            game.start();
        }
        Ok(game)
    }

    /// (Re)compile main.ys into the persistent YS runtime.
    fn load_source(&mut self) -> Result<()> {
        let text = std::fs::read_to_string(&self.main_path)
            .with_context(|| format!("reading {}", self.main_path.display()))?;
        self.mtime = mtime(&self.main_path);
        let body = strip_header(&text);
        // Data files are read with the source, so editing one and then
        // restarting (or hot reloading before init) picks up the change.
        match save::read_data(&self.dir) {
            Ok(d) => self.data = d,
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                return Ok(());
            }
        }
        // The YS header line + prelude come first; report game line numbers.
        let offset = 1 + PRELUDE.lines().count() as i64;
        let src = format!("!ys-0\n{PRELUDE}{body}\n{DRIVER}\n=>: nil\n");
        match self.ys.eval(&src) {
            Ok(_) => {
                self.error = None;
                let cfg = self.ys.eval("!ys-0\n=>: (if (resolve (quote config)) (config) {})\n");
                match cfg {
                    Ok(v) => self.config = Config::from_json(&v),
                    Err(e) => self.error = Some(format!("config(): {e}")),
                }
                match self.ys.eval("!ys-0\n=>: deref(engine-shaders)\n") {
                    Ok(v) => self.shaders = v,
                    Err(e) => self.error = Some(format!("defshader: {e}")),
                }
                self.load_font_metrics();
            }
            Err(e) => self.error = Some(fix_lines(&e.0, offset)),
        }
        Ok(())
    }

    /// Hand the metrics of the fonts in `assets/` to the prelude, for
    /// `text-width` and friends (`engine-fonts` in 75-text.ys).
    fn load_font_metrics(&mut self) {
        let (metrics, problems) = crate::fonts::all_metrics(&self.dir.join("assets"));
        for p in problems {
            eprintln!("{p}");
        }
        if metrics.as_object().is_some_and(|m| !m.is_empty()) {
            if let Err(e) = self.ys.eval(&format!("!ys-0\nengine-fonts =:: {metrics}\n=>: nil\n")) {
                self.error = Some(format!("font metrics: {e}"));
            }
        }
    }

    /// Game time in seconds for shaders. It comes from the tick count, not the
    /// clock, so headless shots and replays render the same pixels.
    pub fn time(&self) -> f32 {
        match self.config.tick_rate {
            0 => 0.0,
            r => (self.tick as f64 / r as f64) as f32,
        }
    }

    /// Call init(env) with a fresh state.
    pub fn start(&mut self) {
        self.tick = 0;
        let env = json!({
            "seed": self.seed % 2147483648,
            "width": self.config.width,
            "height": self.config.height,
            "saves": self.saves.slots,
            "data": self.data,
        });
        let src = format!("!ys-0\nengine-env =:: {env}\n=>: engine-step(init(engine-env))\n");
        match self.run_step(&src, "init") {
            // Only save effects are honoured from init (the web build applies
            // all of them; saves must match so both keep the same slots).
            Ok(fx) => {
                self.apply_saves(fx);
            }
            Err(e) => self.error = Some(e.0),
        }
    }

    /// Run one update. Returns the effects the game asked for.
    pub fn update(&mut self, input: &Value) -> Vec<Value> {
        if self.error.is_some() {
            return Vec::new();
        }
        let src = format!(
            "!ys-0\nengine-state =:: {}\nengine-input =:: {}\n=>: engine-step(update(engine-state engine-input))\n",
            self.state, input
        );
        match self.run_step(&src, "update") {
            Ok(fx) => {
                self.tick += 1;
                self.apply_saves(fx)
            }
            Err(e) => {
                self.error = Some(e.0);
                Vec::new()
            }
        }
    }

    /// Save effects are handled here, so restarts see the new slots. Returns
    /// the other effects.
    fn apply_saves(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (saves, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(|e| e.get("save").is_some());
        for e in &saves {
            if let Err(err) = self.saves.apply(e) {
                eprintln!("{err:#}");
            }
        }
        rest
    }

    fn run_step(&mut self, src: &str, what: &str) -> Result<Vec<Value>, YsError> {
        let started = Instant::now();
        let r = self.ys.eval(src);
        self.ys_time = started.elapsed();
        let mut r = r.map_err(|e| YsError(format!("{what}(): {e}")))?;
        self.state = r.get_mut("state").map(Value::take).unwrap_or(Value::Null);
        self.view = match r.get_mut("view").map(Value::take) {
            Some(Value::Array(a)) => a,
            Some(Value::Null) | None => Vec::new(),
            Some(other) => vec![other],
        };
        Ok(match r.get_mut("fx").map(Value::take) {
            Some(Value::Array(a)) => a,
            _ => Vec::new(),
        })
    }

    /// Hot reload: if main.ys changed, recompile it and keep the current
    /// state. Returns true when a reload happened.
    pub fn poll_reload(&mut self) -> bool {
        if mtime(&self.main_path) == self.mtime {
            return false;
        }
        let had_state = !self.state.is_null();
        if let Err(e) = self.load_source() {
            self.error = Some(e.to_string());
            return true;
        }
        if self.error.is_none() {
            if had_state {
                // Re-render the kept state with the new view().
                self.rerender();
            } else {
                self.start();
            }
        }
        true
    }

    /// Evaluate extra YS against the loaded game (used by `gay-engine test`).
    pub fn eval(&self, src: &str) -> Result<Value, YsError> {
        self.ys.eval(src)
    }

    /// Go back to an earlier state (time travel): set it and tick, and
    /// render it with view(). No effects run.
    pub fn restore(&mut self, state: Value, tick: u64) {
        self.state = state;
        self.tick = tick;
        self.rerender();
    }

    fn rerender(&mut self) {
        let src = format!("!ys-0\nengine-s =:: {}\n=>: engine-step(engine-s)\n", self.state);
        if let Err(e) = self.run_step(&src, "view") {
            self.error = Some(e.0);
        }
    }

    pub fn libys_path(&self) -> &Path {
        &self.ys.path
    }
}

pub fn strip_header(text: &str) -> &str {
    let t = text.trim_start_matches('\u{feff}');
    match t.split_once('\n') {
        Some((first, rest)) if first.trim_start().starts_with("!ys") => rest,
        _ if t.trim_start().starts_with("!ys") => "",
        _ => t,
    }
}

/// Shift "L<n>" positions in YAML parse errors back to main.ys line numbers.
pub fn fix_lines(msg: &str, offset: i64) -> String {
    let mut out = String::new();
    let mut rest = msg;
    while let Some(i) = rest.find('L') {
        out.push_str(&rest[..i + 1]);
        rest = &rest[i + 1..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && out.len() >= 1 {
            let n: i64 = digits.parse().unwrap_or(0);
            out.push_str(&(n - offset + 1).max(1).to_string());
            rest = &rest[digits.len()..];
        }
    }
    out.push_str(rest);
    format!("main.ys: {out}")
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_lines() {
        assert_eq!(strip_header("!ys-0\na: 1\n"), "a: 1\n");
        assert_eq!(strip_header("a: 1\n"), "a: 1\n");
        let off = 10;
        assert_eq!(fix_lines("error at L15.C3-L17.C1", off), "main.ys: error at L6.C3-L8.C1");
        assert_eq!(fix_lines("GLJ Stack", off), "main.ys: GLJ Stack");
    }


    /// The engine hands the prelude the metrics of games/typeset's font, and
    /// text-width agrees with the advances the renderer uses.
    #[test]
    fn font_metrics_reach_text_width() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/typeset");
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        let got = game.ys.eval("!ys-0\n=>: text-width(\"Typeset\" {\"font\" \"outfit\" \"size\" 40})\n").unwrap();
        let font = crate::fonts::load(&dir.join("assets/outfit.ttf")).unwrap();
        let want: f32 = "Typeset".chars().map(|c| crate::fonts::advance(&font, c) * 40.0).sum();
        assert!((got.as_f64().unwrap() as f32 - want).abs() < 0.01, "{got} vs {want}");
        // Reset what this test defined, for tests that run after it.
        game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
    }

    /// Runs every `src/prelude/tests/*.ys` against the prelude (skipped when
    /// libys is absent). libys shares definitions across runtimes, so a name
    /// a test file defines is still visible to the files after it.
    #[test]
    fn prelude_tests() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prelude/tests");
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        let mut failures = Vec::new();
        for f in files.iter().filter(|p| p.extension().is_some_and(|x| x == "ys")) {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let body = std::fs::read_to_string(f).unwrap();
            let prefix = format!("!ys-0\n{PRELUDE}{TEST_ASSERT}\n");
            // A blank line stands in for a stripped `!ys` header, so the
            // shifted line numbers in errors match the test file's lines.
            let rest = strip_header(&body);
            let blank = if rest.len() < body.len() { "\n" } else { "" };
            let offset = prefix.lines().count() as i64 + 1;
            let src = format!("{prefix}{blank}{rest}\n");
            match crate::ys::Ys::open().unwrap().eval(&src) {
                Ok(Value::Array(a)) if a.is_empty() => {}
                Ok(Value::Array(a)) => failures.extend(a.iter().map(|m| format!("{name}: {}", m.as_str().unwrap_or("?")))),
                Ok(other) => failures.push(format!("{name}: expected check(...) to return a list, got {other}")),
                Err(e) => failures.push(format!("{name}: {}", fix_lines(&e.to_string(), offset).trim_start_matches("main.ys: "))),
            }
        }
        assert!(failures.is_empty(), "prelude test failures:\n{}", failures.join("\n"));
    }

    /// Save effects update the slots, and init sees slots and data files.
    #[test]
    fn saves_and_data_reach_init() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/savegame");
        let saves = Saves::memory(json!({"main": {"n": 2}}).as_object().unwrap().clone());
        let mut game = Game::open(&dir, 1, saves).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state["n"], 2);
        assert_eq!(game.state["items"]["sword"]["dmg"], 3);
        let fx = game.update(&json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}}));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert!(fx.is_empty(), "save effects are handled by Game: {fx:?}");
        assert_eq!(game.saves.slots["main"], json!({"n": 3}));
        game.start();
        assert_eq!(game.state["n"], 3);
    }

    /// Replays the Delve demo through libys (skipped when libys is absent).
    #[test]
    fn delve_demo_replays_deterministically() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/delve");
        let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
        let mut lines = rec.lines();
        let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        let mut game = Game::open(&dir, head["seed"].as_u64().unwrap(), Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        for l in lines {
            game.update(&serde_json::from_str(l).unwrap());
        }
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state["mode"], "dead");
        assert_eq!(game.state["level"], 2);
        assert_eq!(game.state["gold"], 53);
        assert_eq!(game.state["kills"], 8);
    }

    /// Time travel: restoring an earlier state and feeding the same inputs
    /// again ends in the same state.
    #[test]
    fn restore_then_replay_matches() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/delve");
        let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
        let mut lines = rec.lines();
        let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        let inputs: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
        let mut game = Game::open(&dir, head["seed"].as_u64().unwrap(), Saves::default()).unwrap();
        let mid = inputs.len() / 2;
        let mut saved = None;
        for (i, inp) in inputs.iter().enumerate() {
            if i == mid {
                saved = Some((game.state.clone(), game.tick, game.view.clone()));
            }
            game.update(inp);
        }
        let end = game.state.clone();
        let (state, tick, view) = saved.unwrap();
        game.restore(state, tick);
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, tick);
        assert_eq!(game.view, view, "restore renders the restored state");
        for inp in &inputs[mid..] {
            game.update(inp);
        }
        assert_eq!(game.state, end);
    }
}
