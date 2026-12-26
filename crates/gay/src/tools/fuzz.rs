//! `gay fuzz <game-dir>`: press keys at random until the game breaks.
//!
//! The game runs without a window, on the tick path `gay replay` and `gay shot --input` use, so
//! what the fuzzer finds plays back. A run starts at a start point, a tick kept with `Game::snap`
//! (plus `Game::rest` for what a snap leaves out), and feeds the game up to `--depth` updates of
//! made-up input: a set of keys held for a while, then another set. After each update the game is
//! checked: an error, an update that ran past the time limit, memory past its limit, NaN in the
//! state, and the game's own `fuzz-check(state)`. What fails is played again from a freshly opened
//! game; when it fails there too, its inputs are shortened (`shrink`) and saved as a recording in
//! `--out`.
//!
//! The first start point is the tick after `init`. A game that defines `fuzz-key(state)` guides
//! the search (as Go-Explore does): each value it returns is a cell, and the first state seen in a
//! cell becomes a start point, so runs set out from ever farther into the game. `--input` plays a
//! recording first and keeps start points along it.
//!
//! This is not `cargo xtask fuzz`, which feeds the engine's own parsers broken files.

use crate::host;
use anyhow::{bail, Context, Result};
use gay_core::game::{self, Call, Game, Rest};
use gay_core::save::Saves;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: gay fuzz <game-dir> [--time SECONDS] [--depth TICKS] [--input FILE] [--seed N] [--fuzz-seed N] [--keys NAME,..] [--saves DIR] [--out DIR] [--step-limit MS] [--memory MB] [--shrink SECONDS] [--json]";

/// The most start points kept.
const MAX_STARTS: usize = 5000;
/// A recording (`--input`) leaves a start point every this many updates.
const INPUT_EVERY: usize = 60;
/// The YS the fuzzer adds to the game: its `fuzz-key` and `fuzz-check`, called on the state.
const HOOKS: &str = "!ys-0\ngay-fuzz-key-fn =: resolve(quote(fuzz-key))\ngay-fuzz-check-fn =: resolve(quote(fuzz-check))\ndefn gay-fuzz-has(): vector(boolean(gay-fuzz-key-fn) boolean(gay-fuzz-check-fn))\ndefn gay-fuzz-key():\n  pr-str: gay-fuzz-key-fn(engine-get-state())\ndefn gay-fuzz-check():\n  gay-fuzz-check-fn: engine-get-state()\n";
/// The longest a set of keys is held, in updates.
const HOLD: u64 = 40;
/// How often the state is searched for NaN, in updates (and at the end of each run).
const LOOK_EVERY: u64 = 16;
/// A state this many times its size after init, and over GROWN_BYTES, gets a warning.
const GROWN: usize = 4;
const GROWN_BYTES: usize = 1 << 20;
/// The keys tried when the game's files name none.
const DEFAULT_KEYS: &[&str] = &["left", "right", "up", "down", "w", "a", "s", "d", "space", "enter", "escape", "z", "x"];
/// Key names of more than one character, looked for as whole words in the game's source.
const NAMED_KEYS: &[&str] = &[
    "left", "right", "up", "down", "space", "enter", "escape", "tab", "backspace", "delete", "shift", "ctrl", "alt", "home", "end",
    "pageup", "pagedown", "mouse-right", "mouse-middle",
];

/// What comes in front of a key's name when it is looked up in the input.
const KEY_MAPS: &[&str] = &["keys.", "pressed.", "released.", "repeated."];

/// A line with one of these asks about keys, so a string on it can be one.
const ABOUT_KEYS: &[&str] = &[".keys", ".pressed", ".released", "key?", "key(", "key-", "pressed?", "held?", "down?", "\"keys\"", "\"pressed\""];

#[derive(Debug)]
struct Opts {
    dir: PathBuf,
    time: f64,
    depth: u64,
    input: Option<PathBuf>,
    /// The game's seed: `--seed`, else the recording's, else 1.
    seed: u64,
    seed_given: bool,
    fuzz_seed: Option<u64>,
    keys: Option<Vec<String>>,
    saves: Option<PathBuf>,
    out: Option<PathBuf>,
    step_limit: f64,
    /// The start points' memory budget, in MB.
    memory: usize,
    /// The longest a found problem's recording is worked on to shorten it, in seconds.
    shrink: f64,
    json: bool,
}

/// `--json`: the output is a line of JSON for each thing that happens, and no text.
static JSON: AtomicBool = AtomicBool::new(false);

/// A line for a person.
fn say(text: &str) {
    if !JSON.load(Ordering::Relaxed) {
        println!("{text}");
    }
}

/// A line for a program (`--json`).
fn tell(event: Value) {
    if JSON.load(Ordering::Relaxed) {
        println!("{event}");
    }
}

fn warn(text: &str) {
    say(&format!("warn  {text}"));
    tell(json!({"event": "warn", "message": text}));
}

fn parse(args: impl Iterator<Item = String>) -> Result<Opts> {
    let mut o = Opts { dir: PathBuf::new(), time: 60.0, depth: 600, input: None, seed: 1, seed_given: false, fuzz_seed: None, keys: None, saves: None, out: None, step_limit: 1000.0, memory: 256, shrink: 30.0, json: false };
    let mut dir = None;
    let mut args = args;
    while let Some(a) = args.next() {
        let mut val = || args.next().with_context(|| format!("{a} needs a value\n{USAGE}"));
        match a.as_str() {
            "--time" => o.time = val()?.parse().context("--time wants seconds")?,
            "--depth" => o.depth = val()?.parse().context("--depth wants a number of updates")?,
            "--input" => o.input = Some(val()?.into()),
            "--memory" => o.memory = val()?.parse().context("--memory wants a whole number of MB")?,
            "--seed" => {
                o.seed = val()?.parse().context("--seed wants a whole number")?;
                o.seed_given = true;
            }
            "--fuzz-seed" => o.fuzz_seed = Some(val()?.parse().context("--fuzz-seed wants a whole number")?),
            "--keys" => o.keys = Some(val()?.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect()),
            "--saves" => o.saves = Some(val()?.into()),
            "--out" => o.out = Some(val()?.into()),
            "--step-limit" => o.step_limit = val()?.parse().context("--step-limit wants milliseconds")?,
            "--shrink" => o.shrink = val()?.parse().context("--shrink wants seconds")?,
            "--json" => o.json = true,
            "--help" | "-h" => bail!("{USAGE}"),
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n{USAGE}"),
            _ if dir.is_none() => dir = Some(PathBuf::from(&a)),
            other => bail!("unexpected argument {other}\n{USAGE}"),
        }
    }
    o.dir = dir.with_context(|| format!("gay fuzz needs a game folder\n{USAGE}"))?;
    anyhow::ensure!(o.time > 0.0 && o.time.is_finite(), "--time must be above 0");
    anyhow::ensure!(o.depth > 0, "--depth must be above 0");
    anyhow::ensure!(o.memory > 0, "--memory must be above 0");
    anyhow::ensure!(o.step_limit > 0.0 && o.step_limit.is_finite(), "--step-limit must be above 0");
    anyhow::ensure!(o.shrink >= 0.0 && o.shrink.is_finite(), "--shrink must be 0 (off) or above");
    anyhow::ensure!(o.keys.as_ref().is_none_or(|k| !k.is_empty()), "--keys wants key names, like left,right,space");
    Ok(o)
}

//--------------------------------------------------------------------- random numbers

/// SplitMix64: small, and the same numbers everywhere for a seed.
pub(super) struct Rng(pub(super) u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (0 for n = 0).
    pub(super) fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    /// True `percent` times in a hundred.
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

//--------------------------------------------------------------------- made-up input

/// The keys a game may read: those its `input.yaml` binds to actions and the key names its source
/// files use; the default set when that finds fewer than two. `mouse-left` is always among them.
pub(super) fn key_pool(game: &Game) -> Vec<String> {
    let mut keys = keys_in(game, false);
    if keys.len() < 2 {
        keys.extend(DEFAULT_KEYS.iter().map(|k| k.to_string()));
    }
    keys.insert("mouse-left".to_string());
    keys.into_iter().collect()
}

/// The keys to tell a player of. A key too many costs a fuzzer little, but a player tries it, so a
/// name counts only where the code plainly means the key.
pub(crate) fn key_names(game: &Game) -> Vec<String> {
    keys_in(game, true).into_iter().collect()
}

fn keys_in(game: &Game, plainly: bool) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let bound = game.scenes.input();
    for binding in bound.get("actions").and_then(Value::as_object).into_iter().flat_map(|m| m.values()) {
        let list = binding.get("keys").unwrap_or(binding);
        for k in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !k.starts_with("pad-") {
                keys.insert(k.to_string());
            }
        }
    }
    let mut sources = Vec::new();
    source_files(&game.dir, 0, &mut sources);
    for path in sources {
        if let Ok(text) = std::fs::read_to_string(&path) {
            keys.extend(keys_named_in(&text, plainly));
        }
    }
    keys
}

/// The game's own `.ys` files (not its tests, and not what packages brought).
fn source_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if depth < 4 && !name.starts_with('.') && !matches!(name, "tests" | "assets" | "user" | "out") {
                source_files(&p, depth + 1, out);
            }
        } else if name.ends_with(".ys") {
            out.push(p);
        }
    }
}

/// The key names a source text uses. A name of several letters counts as a whole word anywhere
/// (`in.keys.left`, `"space"`); a letter or digit only where it is plainly a key: after `keys.`,
/// `pressed.`, `released.` or `repeated.`, or as a string of its own on a line that asks about a key
/// (`key-down?(in "q")`). `plainly`: that goes for every name (`end` and `left` are often something
/// else).
fn keys_named_in(text: &str, plainly: bool) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '?' || c == '!';
    // `k =: in.keys` and then `k.left`, or any name whose `.left`, `.up` and `.down` are read.
    let mut maps: Vec<String> = KEY_MAPS.iter().map(|m| m.to_string()).collect();
    let is_map = |value: &str| KEY_MAPS.iter().any(|m| value.ends_with(&format!(".{}", m.trim_end_matches('.'))));
    for (name, value) in text.lines().filter_map(|l| l.trim_start().split_once(" =: ")) {
        if name.chars().all(word) && (is_map(value.trim_end()) || value.split([' ', ')']).next().is_some_and(is_map)) {
            maps.push(format!("{name}."));
        }
    }
    for (at, _) in text.match_indices(".left") {
        let start = text[..at].char_indices().rfind(|(_, c)| !word(*c)).map_or(0, |(i, c)| i + c.len_utf8());
        let name = &text[start..=at];
        if name.len() > 1 && !maps.iter().any(|m| m == name) && [".up", ".down"].iter().all(|k| text.contains(&format!("{}{k}", &text[start..at]))) {
            maps.push(name.to_string());
        }
    }
    // Where `map` is not the end of a longer name.
    let whole = |code: &str, at: usize| !code[..at].chars().next_back().is_some_and(word);
    for line in text.lines() {
        let code = line.split(" #").next().unwrap_or(line);
        if code.trim_start().starts_with('#') {
            continue;
        }
        // Is the string that opens at `at` a key? Only in the same call or list as the words that
        // ask, not after it: `in.keys.right: assoc(s "x" 1)`.
        let asked = |at: usize| ABOUT_KEYS.iter().filter_map(|w| code[..at].rfind(w)).max().is_some_and(|i| !code[i..at].contains([')', ':']));
        for name in NAMED_KEYS {
            let mut from = 0;
            while let Some(i) = code[from..].find(name) {
                let (start, end) = (from + i, from + i + name.len());
                let before = code[..start].chars().next_back();
                let after = code[end..].chars().next();
                let field = || maps.iter().any(|m| code[..start].ends_with(m.as_str()) && whole(code, start - m.len()));
                let quoted = || matches!(before, Some('"' | '\'')) && before == after && asked(start - 1);
                if !before.is_some_and(word) && !after.is_some_and(word) && (!plainly || field() || quoted()) {
                    found.insert(name.to_string());
                    break;
                }
                from = end;
            }
        }
        for field in &maps {
            for (i, _) in code.match_indices(field.as_str()).filter(|(i, _)| whole(code, *i)) {
                let rest = &code[i + field.len()..];
                let mut chars = rest.chars();
                if let (Some(c), next) = (chars.next(), chars.next())
                    && (c.is_ascii_lowercase() || c.is_ascii_digit())
                    && !next.is_some_and(word)
                {
                    found.insert(c.to_string());
                }
            }
        }
        let b = code.as_bytes();
        for i in 0..b.len().saturating_sub(2) {
            if (b[i] == b'"' || b[i] == b'\'') && b[i + 2] == b[i] && (b[i + 1].is_ascii_lowercase() || b[i + 1].is_ascii_digit()) && asked(i) {
                found.insert((b[i + 1] as char).to_string());
            }
        }
    }
    found
}

/// Makes one run's inputs: a set of keys held for up to HOLD updates, then the next set. Every
/// update pressing other keys would only make the game twitch in place.
pub(super) struct Maker {
    pool: Vec<String>,
    size: (u32, u32),
    held: BTreeSet<String>,
    mouse: (i64, i64),
    /// Updates until the next set of keys.
    left: u64,
}

impl Maker {
    pub(super) fn new(pool: Vec<String>, size: (u32, u32)) -> Maker {
        Maker { pool, size, held: BTreeSet::new(), mouse: (0, 0), left: 0 }
    }

    /// A run goes on from what was held and where the mouse was at its start point (nothing and
    /// 0, 0 after init, as a recording's first input has it), with a new set of keys.
    fn resume(&mut self, held: &BTreeSet<String>, mouse: (i64, i64)) {
        self.held = held.clone();
        self.mouse = mouse;
        self.left = 0;
    }

    /// The next update's input. A turn-based game (`turns`) updates on a press, so each of its
    /// inputs lets go of everything and presses anew.
    pub(super) fn next(&mut self, rng: &mut Rng, turns: bool) -> Value {
        let was = self.held.clone();
        let before = self.mouse;
        let mut again = BTreeSet::new();
        if self.left == 0 || turns {
            let roll = rng.below(100);
            let mut n = if roll < 15 { 0 } else if roll < 65 { 1 } else if roll < 90 { 2 } else { 3 };
            if turns {
                n = n.max(1);
            }
            let mut now = BTreeSet::new();
            for _ in 0..n {
                now.insert(self.pool[rng.below(self.pool.len() as u64) as usize].clone());
            }
            if turns {
                // Held and pressed again: let go and press within the one update.
                again = now.intersection(&was).cloned().collect();
            }
            self.held = now;
            if rng.chance(40) {
                self.mouse = (rng.below(u64::from(self.size.0.max(1))) as i64, rng.below(u64::from(self.size.1.max(1))) as i64);
            }
            self.left = 1 + rng.below(HOLD);
        }
        self.left -= 1;
        let set = |keys: &mut dyn Iterator<Item = &String>| Value::Object(keys.map(|k| (k.clone(), Value::Bool(true))).collect());
        let pressed: BTreeSet<&String> = self.held.difference(&was).chain(&again).collect();
        let released: BTreeSet<&String> = was.difference(&self.held).chain(&again).collect();
        let left = "mouse-left".to_string();
        json!({
            "keys": set(&mut self.held.iter()),
            "pressed": set(&mut pressed.iter().copied()),
            "released": set(&mut released.iter().copied()),
            "mouse": {
                "x": self.mouse.0,
                "y": self.mouse.1,
                "down": self.held.contains(&left),
                "pressed": pressed.contains(&left),
                "released": released.contains(&left),
                "clicks": u8::from(pressed.contains(&left)),
                "dx": self.mouse.0 - before.0,
                "dy": self.mouse.1 - before.1,
            },
        })
    }
}

//--------------------------------------------------------------------- one game, stepped

/// A game open for fuzzing: nothing it does leaves the process.
pub(super) struct Run {
    pub(super) game: Game,
    hosts: host::Hosts,
    pub(super) size: (u32, u32),
    /// The game defines `fuzz-key(state)` (and it has not failed).
    has_key: bool,
    /// The game defines `fuzz-check(state)` (and it has not failed).
    has_check: bool,
}

impl Run {
    fn open(o: &Opts, slots: &Map<String, Value>) -> Result<Run> {
        Run::open_dir(&o.dir, o.seed, o.step_limit, slots)
    }

    pub(super) fn open_dir(dir: &Path, seed: u64, step_limit: f64, slots: &Map<String, Value>) -> Result<Run> {
        let mut game = Game::open_net(dir, seed, Saves::memory(slots.clone()), Value::Null)?;
        if let Some(e) = &game.error {
            bail!("the game does not start: {e}");
        }
        if !game.init_games.is_empty() {
            bail!("this game opens other games in init; gay fuzz and gay mutate do not run those yet");
        }
        game.history = 0;
        game.set_time_limit(step_limit);
        let mut hosts = host::Hosts::new(seed);
        hosts.mute = true;
        hosts.game_dir = Some(game.dir.clone());
        let size = (game.config.width, game.config.height);
        game.eval(HOOKS).map_err(|e| anyhow::anyhow!("adding the fuzz hooks: {e}"))?;
        let has = game.run(&Call::Fn("gay-fuzz-has", vec![])).map_err(|e| anyhow::anyhow!("asking for the fuzz hooks: {e}"))?;
        Ok(Run { game, hosts, size, has_key: has[0] == true, has_check: has[1] == true })
    }

    /// The cell the state is in: what the game's `fuzz-key(state)` returns, printed. None without
    /// one. A `fuzz-key` that fails is the hook's mistake, not the game's: it is said once (Err)
    /// and not called again.
    fn cell(&mut self) -> Result<Option<String>, String> {
        if !self.has_key {
            return Ok(None);
        }
        match self.game.run(&Call::Fn("gay-fuzz-key", vec![])) {
            Ok(v) => Ok(Some(v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))),
            Err(e) => {
                self.has_key = false;
                Err(format!("fuzz-key itself failed, so the rest of this session is not guided: {}", first_line(&e.to_string())))
            }
        }
    }

    /// What the game's `fuzz-check(state)` says is wrong: nil or false is nothing, anything else
    /// is the message. It fails as `fuzz-key` does (Err).
    fn check(&mut self) -> Result<Option<Problem>, String> {
        if !self.has_check {
            return Ok(None);
        }
        match self.game.run(&Call::Fn("gay-fuzz-check", vec![])) {
            Ok(Value::Null | Value::Bool(false)) => Ok(None),
            Ok(v) => {
                let said = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                Ok(Some(Problem { kind: Kind::Check, message: format!("fuzz-check: {said}") }))
            }
            Err(e) => {
                self.has_check = false;
                Err(format!("fuzz-check itself failed, so it is not asked again: {}", first_line(&e.to_string())))
            }
        }
    }

    /// One update on `input`, as a headless replay makes it. Returns the input the game got, with
    /// the answers to what the update before asked for: a recording holds these, so a replay
    /// gives the same answers without asking again.
    pub(super) fn step(&mut self, mut input: Value) -> (Value, Vec<Value>) {
        let rate = self.game.config.tick_rate;
        let dt = if rate == 0 { 0.0 } else { 1.0 / f64::from(rate) };
        gay_render::host_input::fill_input(&mut input, dt, self.game.tick);
        crate::answer_all(&mut self.game, None, self.size, &mut input, &mut self.hosts);
        let fx = self.game.update(&input);
        (input, fx)
    }
}

//--------------------------------------------------------------------- what went wrong

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// The game stopped with an error.
    Error,
    /// An update ran past the step limit.
    Hang,
    /// The game's memory went past its limit.
    Memory,
    /// A number in the state is NaN.
    NotANumber,
    /// The game's own `fuzz-check` named something wrong.
    Check,
    /// The engine itself panicked.
    Panic,
}

#[derive(Clone, Debug)]
struct Problem {
    kind: Kind,
    message: String,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Error => "error",
            Kind::Hang => "hang",
            Kind::Memory => "memory",
            Kind::NotANumber => "nan",
            Kind::Check => "fuzz-check",
            Kind::Panic => "panic",
        }
    }
}

impl Problem {
    fn of_error(e: &str) -> Problem {
        let kind = if e.contains("this kept running") {
            Kind::Hang
        } else if e.contains("runaway allocation") {
            Kind::Memory
        } else {
            Kind::Error
        };
        Problem { kind, message: first_line(e) }
    }

    /// What tells one problem from another: its kind, and its message without the numbers (the
    /// same mistake at another index or tick is the same problem). How long a hang took or how
    /// much memory was in use differs from run to run, so those count by kind alone.
    fn key(&self) -> String {
        match self.kind {
            Kind::Hang => "hang".to_string(),
            Kind::Memory => "memory".to_string(),
            _ => format!("{:?} {}", self.kind, self.message.chars().filter(|c| !c.is_ascii_digit()).collect::<String>()),
        }
    }
}

fn first_line(e: &str) -> String {
    e.lines().next().unwrap_or(e).to_string()
}

/// The problem the game shows now, if any: its error, what its `fuzz-check` says and, with
/// `look`, NaN in the state. `notes` gets what the hooks themselves got wrong.
fn problem_now(run: &mut Run, look: bool, notes: &mut Vec<String>) -> Option<Problem> {
    if let Some(e) = &run.game.error {
        return Some(Problem::of_error(e));
    }
    match run.check() {
        Ok(Some(p)) => return Some(p),
        Ok(None) => {}
        Err(note) => notes.push(note),
    }
    if look {
        for (path, n) in run.game.bad_numbers(8) {
            if n.is_nan() {
                return Some(Problem { kind: Kind::NotANumber, message: format!("the state's {path} is NaN") });
            }
        }
    }
    None
}

fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
    match p.downcast::<String>() {
        Ok(s) => *s,
        Err(p) => p.downcast::<&'static str>().map(|s| s.to_string()).unwrap_or_else(|_| "a panic".to_string()),
    }
}

/// The game asked to quit: it gets no more updates, from a player or in a replay.
pub(super) fn quits(fx: &[Value]) -> bool {
    fx.iter().any(|e| e.get("quit").is_some())
}

/// Play `inputs` on a freshly opened game: the problem it runs into and after how many inputs.
/// A panic of the engine is a problem too. `look`: search the state for NaN after every update.
/// `answered` gets the inputs with the answers the game got.
fn replay(o: &Opts, slots: &Map<String, Value>, inputs: &[Value], look: bool, answered: &mut Vec<Value>) -> Result<Option<(Problem, usize)>> {
    let mut run = Run::open(o, slots)?;
    let played = catch_unwind(AssertUnwindSafe(|| {
        for (i, input) in inputs.iter().enumerate() {
            let (input, fx) = run.step(input.clone());
            answered.push(input);
            if let Some(p) = problem_now(&mut run, look, &mut Vec::new()) {
                return Some((p, i + 1));
            }
            if quits(&fx) {
                break;
            }
        }
        None
    }));
    Ok(match played {
        Ok(found) => found,
        Err(p) => Some((Problem { kind: Kind::Panic, message: format!("the engine panicked: {}", panic_message(p)) }, inputs.len())),
    })
}

//--------------------------------------------------------------------- recordings

/// A recording's first line, as `gay run --record` writes it. `locales` is empty: the fuzzer ran
/// on the game's default locale, and without it a replay would use the system's.
fn header(game: &Game, slots: &Map<String, Value>) -> Value {
    let mut head = crate::app::recording_head(game, &Value::Object(slots.clone()));
    head["locales"] = json!([]);
    head
}

/// A file name for a problem: a few words of its message and a hash of its key.
fn file_stem(p: &Problem) -> String {
    let mut words = String::new();
    for c in p.message.chars() {
        if c.is_ascii_alphanumeric() {
            words.push(c.to_ascii_lowercase());
        } else if !words.ends_with('-') && !words.is_empty() {
            words.push('-');
        }
        if words.len() >= 40 {
            break;
        }
    }
    // FNV-1a: stable across runs and machines.
    let hash = p.key().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{}-{:04x}", words.trim_matches('-'), hash & 0xffff)
}

fn write_recording(path: &Path, head: &Value, inputs: &[Value]) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).with_context(|| format!("writing {}", path.display()))?);
    writeln!(f, "{head}")?;
    for i in inputs {
        writeln!(f, "{i}")?;
    }
    f.flush()?;
    Ok(())
}

//--------------------------------------------------------------------- start points

/// The inputs from `init` to a start point, as a chain: each start point adds the inputs since
/// the one it was found from, so a thousand start points along one path don't hold it a thousand
/// times.
struct Trail {
    before: Option<Rc<Trail>>,
    inputs: Vec<Value>,
}

/// Every input from `init` to the end of `trail`, in order.
fn inputs_of(trail: &Option<Rc<Trail>>) -> Vec<Value> {
    let mut parts = Vec::new();
    let mut at = trail.as_ref();
    while let Some(t) = at {
        parts.push(&t.inputs);
        at = t.before.as_ref();
    }
    parts.into_iter().rev().flatten().cloned().collect()
}

/// A tick a run can start from.
struct Start {
    /// The frame `Game::snap` keeps it as.
    frame: u64,
    rest: Rest,
    trail: Option<Rc<Trail>>,
    /// What the last input before it held, and its mouse.
    held: BTreeSet<String>,
    mouse: (i64, i64),
    /// How many runs started here.
    picked: u64,
    bytes: usize,
}

/// The start points, and the cells (`fuzz-key` values) seen.
struct Starts {
    list: Vec<Start>,
    cells: BTreeSet<String>,
    next_frame: u64,
    bytes: usize,
    budget: usize,
    dropped: u64,
}

impl Starts {
    fn new(budget_mb: usize) -> Starts {
        Starts { list: Vec::new(), cells: BTreeSet::new(), next_frame: 0, bytes: 0, budget: budget_mb.saturating_mul(1 << 20), dropped: 0 }
    }

    /// Keep the game's tick as a start point, reached by `inputs` after `before`. Start points
    /// count against the game's own memory limit, so past the budget (or MAX_STARTS) the ones
    /// most runs started from go, never the first.
    fn keep(&mut self, game: &mut Game, before: &Option<Rc<Trail>>, inputs: &[Value], held: &BTreeSet<String>, mouse: (i64, i64)) -> Result<Option<Rc<Trail>>> {
        let frame = self.next_frame;
        self.next_frame += 1;
        game.snap(frame).map_err(|e| anyhow::anyhow!("keeping a start point: {e}"))?;
        let rest = game.rest();
        let trail = if inputs.is_empty() { before.clone() } else { Some(Rc::new(Trail { before: before.clone(), inputs: inputs.to_vec() })) };
        // The state's size counts what it shares with other kept states again: a safe overestimate.
        let bytes = game.state_bytes() + rest.bytes() + inputs.iter().map(|i| i.to_string().len()).sum::<usize>();
        self.bytes += bytes;
        self.list.push(Start { frame, rest, trail: trail.clone(), held: held.clone(), mouse, picked: 0, bytes });
        while self.list.len() > 2 && (self.bytes > self.budget || self.list.len() > MAX_STARTS) {
            // Not the first, and not the one just kept.
            let last = self.list.len() - 1;
            let Some(most) = (1..last).max_by_key(|&i| (self.list[i].picked, std::cmp::Reverse(i))) else { break };
            let gone = self.list.remove(most);
            game.drop_frames(&[gone.frame]);
            self.bytes -= gone.bytes;
            self.dropped += 1;
        }
        Ok(trail)
    }

    /// The start point for the next run: the ones few runs started from are likelier, and the
    /// newest quarter twice as likely again (they are the frontier).
    fn pick(&mut self, rng: &mut Rng) -> usize {
        let n = self.list.len();
        let weight = |i: usize, s: &Start| {
            let w = 1000.0 / ((s.picked + 1) as f64).sqrt();
            (if n > 4 && i >= n - n / 4 { w * 2.0 } else { w }) as u64 + 1
        };
        let total: u64 = self.list.iter().enumerate().map(|(i, s)| weight(i, s)).sum();
        let mut roll = rng.below(total);
        for (i, s) in self.list.iter().enumerate() {
            let w = weight(i, s);
            if roll < w {
                return i;
            }
            roll -= w;
        }
        n - 1
    }
}

/// What an input held and where its mouse was, for the run that goes on from it.
fn held_in(input: &Value) -> (BTreeSet<String>, (i64, i64)) {
    let held = input.get("keys").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
    let at = |k: &str| input.get("mouse").and_then(|m| m.get(k)).and_then(Value::as_f64).unwrap_or(0.0) as i64;
    (held, (at("x"), at("y")))
}

//--------------------------------------------------------------------- the command

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What a fuzz session found and how much it ran.
#[derive(Default)]
struct Tally {
    ticks: u64,
    runs: u64,
    /// Keys of the problems seen (played again or not).
    seen: BTreeSet<String>,
    failures: usize,
    warned: BTreeSet<String>,
}

impl Tally {
    /// Print a warning the first time it comes up.
    fn warn(&mut self, text: &str) {
        if self.warned.insert(text.to_string()) {
            warn(text);
        }
    }
}

/// Open the game and keep its first start points: the tick after `init` and, with `--input`,
/// ticks along the recording.
fn begin(o: &Opts, slots: &Map<String, Value>, recorded: &[Value], starts: &mut Starts, tally: &mut Tally) -> Result<Run> {
    let mut run = Run::open(o, slots)?;
    let mut notes = Vec::new();
    let mut trail = starts.keep(&mut run.game, &None, &[], &BTreeSet::new(), (0, 0))?;
    if let Some(c) = run.cell().unwrap_or_else(|n| { notes.push(n); None }) {
        starts.cells.insert(c);
    }
    let mut since = Vec::new();
    for (i, input) in recorded.iter().enumerate() {
        let (input, fx) = run.step(input.clone());
        if let Some(p) = problem_now(&mut run, true, &mut notes) {
            bail!("the recording itself runs into a problem at update {}: {}", i + 1, p.message);
        }
        // It ends where the game quits (from its menu, say): no replay goes on after that.
        if fx.iter().any(|e| e.get("quit").is_some()) {
            break;
        }
        let (held, mouse) = held_in(&input);
        since.push(input);
        let cell = run.cell().unwrap_or_else(|n| { notes.push(n); None });
        let new_cell = cell.is_some_and(|c| starts.cells.insert(c));
        if new_cell || since.len() >= INPUT_EVERY || i + 1 == recorded.len() {
            trail = starts.keep(&mut run.game, &trail, &since, &held, mouse)?;
            since.clear();
        }
    }
    for n in notes {
        tally.warn(&n);
    }
    Ok(run)
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut o = parse(args)?;
    JSON.store(o.json, Ordering::Relaxed);
    game::set_mode("fuzz");
    // A recording brings its own seed and save slots; --seed and --saves still win.
    let recording = o.input.as_deref().map(crate::read_recording).transpose()?;
    let mut slots = Map::new();
    let mut recorded = Vec::new();
    if let Some(r) = recording {
        if !r.net.is_null() {
            bail!("--input: this is an online game's recording, which gay fuzz does not play");
        }
        if !o.seed_given {
            o.seed = r.seed;
        }
        slots = r.saves.slots;
        recorded = r.inputs.into_iter().collect();
    }
    if let Some(d) = &o.saves {
        slots = Saves::read_dir(d)?;
    }
    let name = std::fs::canonicalize(&o.dir).ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "game".to_string());
    let out = o.out.clone().unwrap_or_else(|| Path::new("out/fuzz").join(&name));
    let fuzz_seed = match o.fuzz_seed {
        Some(s) => s,
        None => {
            let mut b = [0u8; 8];
            getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no random seed: {e}"))?;
            // Small enough to type again.
            u64::from_le_bytes(b) % 1_000_000_000
        }
    };
    let mut rng = Rng(fuzz_seed);
    let mut tally = Tally::default();
    let mut starts = Starts::new(o.memory);
    let mut run = begin(&o, &slots, &recorded, &mut starts, &mut tally)?;
    let pool = match &o.keys {
        Some(k) => k.clone(),
        None => key_pool(&run.game),
    };
    say(&format!("fuzz {name}: seed {}, fuzz-seed {fuzz_seed}, keys {}", o.seed, pool.join(" ")));
    say(match (run.has_key, recorded.is_empty()) {
        (true, _) => "      guided by the game's fuzz-key",
        (false, true) => "      the game has no fuzz-key(state), so every run starts after init (docs/testing.md, \"Random input\")",
        (false, false) => "      the game has no fuzz-key(state), so runs start after init and along the recording",
    });
    tell(json!({"event": "start", "game": name, "seed": o.seed, "fuzz-seed": fuzz_seed, "keys": pool, "guided": run.has_key}));
    let head = header(&run.game, &slots);
    let mut maker = Maker::new(pool, run.size);
    let began = Instant::now();
    // Playing a find again and shortening it is not fuzzing time: `limit` grows by it.
    let mut limit = Duration::from_secs_f64(o.time);
    while began.elapsed() < limit {
        let from = starts.pick(&mut rng);
        let start = &mut starts.list[from];
        start.picked += 1;
        let before = start.trail.clone();
        run.game.load(start.frame).map_err(|e| anyhow::anyhow!("going back to a start point: {e}"))?;
        run.game.set_rest(&start.rest);
        let start_bytes = run.game.state_bytes();
        maker.resume(&start.held, start.mouse);
        tally.runs += 1;
        // This run's inputs, and how many of them the newest start point on its way has.
        let mut inputs: Vec<Value> = Vec::new();
        let mut kept = 0;
        let mut trail = before.clone();
        let mut notes = Vec::new();
        // The state's size half way through the run, to tell growth that goes on from a world
        // loaded once.
        let mut half_bytes = None;
        let played = catch_unwind(AssertUnwindSafe(|| -> Result<Option<Problem>> {
            for t in 1..=o.depth {
                let turns = run.game.config.tick_rate == 0;
                let (input, fx) = run.step(maker.next(&mut rng, turns));
                if t == o.depth.div_ceil(2) {
                    half_bytes = Some(run.game.state_bytes());
                }
                let (held, mouse) = held_in(&input);
                inputs.push(input);
                if fx.iter().any(|e| e.get("game").is_some()) {
                    notes.push("the game opened another game, which gay fuzz does not run: a replay in a window may differ".to_string());
                }
                if let Some(p) = problem_now(&mut run, t % LOOK_EVERY == 0 || t == o.depth, &mut notes) {
                    return Ok(Some(p));
                }
                // A game that quit gets no more updates, in a replay neither: the run ends, and
                // its last tick is no start point.
                if quits(&fx) {
                    return Ok(problem_now(&mut run, true, &mut notes));
                }
                let cell = run.cell().unwrap_or_else(|n| { notes.push(n); None });
                if cell.is_some_and(|c| starts.cells.insert(c)) {
                    trail = starts.keep(&mut run.game, &trail, &inputs[kept..], &held, mouse)?;
                    kept = inputs.len();
                }
                if began.elapsed() >= limit {
                    return Ok(problem_now(&mut run, true, &mut notes));
                }
            }
            Ok(None)
        }));
        tally.ticks += inputs.len() as u64;
        for n in notes {
            tally.warn(&n);
        }
        let found = match played {
            Ok(found) => found?,
            Err(p) => {
                // After a panic the game is not to be trusted: open it again, and start over
                // from its first start points (the frames went with the game).
                let cells = std::mem::take(&mut starts.cells);
                starts = Starts::new(o.memory);
                run = begin(&o, &slots, &recorded, &mut starts, &mut tally)?;
                starts.cells = cells;
                Some(Problem { kind: Kind::Panic, message: format!("the engine panicked: {}", panic_message(p)) })
            }
        };
        match found {
            Some(p) => {
                if tally.seen.insert(p.key()) {
                    let mut all = inputs_of(&before);
                    all.extend(inputs);
                    let at = Instant::now();
                    report(&o, &slots, &head, &out, &p, &all, &mut tally)?;
                    limit += at.elapsed();
                }
            }
            None => warn_of_state(&mut run.game, start_bytes, half_bytes, inputs.len(), &mut tally),
        }
    }
    let cells = if run.has_key || starts.cells.len() > 1 { format!(", {} cells", thousands(starts.cells.len() as u64)) } else { String::new() };
    if starts.dropped > 0 {
        say(&format!("      {} start points were dropped to stay within {} MB (--memory)", thousands(starts.dropped), o.memory));
    }
    tell(json!({
        "event": "end", "seconds": began.elapsed().as_secs_f64(), "updates": tally.ticks, "runs": tally.runs,
        "cells": starts.cells.len(), "starts-dropped": starts.dropped, "problems": tally.failures,
    }));
    say(&format!(
        "fuzz {name}: {:.0} s, {} updates, {} runs{cells}, {}",
        began.elapsed().as_secs_f64(),
        thousands(tally.ticks),
        thousands(tally.runs),
        match tally.failures {
            0 => "nothing found".to_string(),
            1 => "1 problem".to_string(),
            n => format!("{n} problems"),
        }
    ));
    if tally.failures > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// Warnings that are not failures: a state that keeps growing, and infinite numbers (a game may
/// mean them: a best time that starts at infinity). Growing means much bigger than at the run's
/// start and still half as big again as half way through it: a title screen that loads a world
/// grows once and then stays.
fn warn_of_state(game: &mut Game, start_bytes: usize, half_bytes: Option<usize>, updates: usize, tally: &mut Tally) {
    let bytes = game.state_bytes();
    let still = half_bytes.is_some_and(|half| bytes > half + half / 2);
    if bytes > GROWN_BYTES && bytes > start_bytes.saturating_mul(GROWN) && still && tally.warned.insert("grown".into()) {
        warn(&format!("the state grew from {} to {} bytes in {} updates: does something pile up?", thousands(start_bytes as u64), thousands(bytes as u64), updates));
    }
    for (path, n) in game.bad_numbers(8) {
        let shape: String = path.chars().filter(|c| !c.is_ascii_digit()).collect();
        if n.is_infinite() && tally.warned.insert(format!("inf {shape}")) {
            warn(&format!("the state's {path} is infinite"));
        }
    }
}

/// A problem seen for the first time: play its inputs again from a freshly opened game. When it
/// happens there too it is a failure, shortened and saved up to the update that fails. When it
/// does not, the run and its replay differ, which is worth a look but may be the fuzzer's doing:
/// a warning.
fn report(o: &Opts, slots: &Map<String, Value>, head: &Value, out: &Path, p: &Problem, inputs: &[Value], tally: &mut Tally) -> Result<()> {
    // The fuzzer looks for NaN now and then, so by the time it sees one, others may have come of
    // it: played again, the first one counts. Any other problem is played past a NaN before it.
    let nan = p.kind == Kind::NotANumber;
    let again = replay(o, slots, inputs, nan, &mut Vec::new())?;
    let path = |p: &Problem| out.join(format!("{}.jsonl", file_stem(p)));
    let replay_with = |path: &Path| format!("gay replay {} {}", o.dir.display(), path.display());
    match again {
        Some((q, n)) if q.key() == p.key() || (nan && q.kind == p.kind) => {
            if q.key() != p.key() && !tally.seen.insert(q.key()) {
                return Ok(());
            }
            let path = path(&q);
            let (short, q) = shrink(o, slots, q, inputs[..n].to_vec())?;
            write_recording(&path, head, &short)?;
            tally.failures += 1;
            let from = if short.len() < n { format!(", shortened from {n}") } else { String::new() };
            say(&format!("FAIL  {}  (update {}{from})\n      {}\n      replay: {}", q.message, short.len(), path.display(), replay_with(&path)));
            tell(json!({
                "event": "problem", "kind": q.kind.name(), "message": q.message, "update": short.len(), "found-at": n,
                "file": path, "replay": replay_with(&path),
            }));
        }
        other => {
            let path = path(p).with_extension("differs.jsonl");
            write_recording(&path, head, inputs)?;
            let then = match other {
                Some((q, n)) => format!("played again it gave another problem at update {n}: {}", q.message),
                None => "played again it did not happen".to_string(),
            };
            say(&format!("warn  {}  (update {}); {then}\n      {}\n      replay: {}", p.message, inputs.len(), path.display(), replay_with(&path)));
            tell(json!({"event": "warn", "message": format!("{}; {then}", p.message), "update": inputs.len(), "file": path}));
        }
    }
    Ok(())
}

//--------------------------------------------------------------------- shortening a find

/// A game kept at the tick after `init`, to try one list of inputs after another on.
struct Trial {
    run: Run,
    rest: Rest,
}

impl Trial {
    fn open(o: &Opts, slots: &Map<String, Value>) -> Result<Trial> {
        let mut run = Run::open(o, slots)?;
        run.game.snap(0).map_err(|e| anyhow::anyhow!("keeping the start to shorten from: {e}"))?;
        let rest = run.game.rest();
        Ok(Trial { run, rest })
    }

    /// Play `inputs` from the start: the update at which the problem `p` shows, if it does.
    /// Another problem on the way ends the try, as it would end the game, and so does `until`.
    fn shows(&mut self, o: &Opts, slots: &Map<String, Value>, p: &Problem, until: Instant, inputs: &[Value]) -> Result<Option<(Problem, usize)>> {
        self.run.game.load(0).map_err(|e| anyhow::anyhow!("going back to the start: {e}"))?;
        self.run.game.set_rest(&self.rest);
        let (key, look) = (p.key(), p.kind == Kind::NotANumber);
        let run = &mut self.run;
        let played = catch_unwind(AssertUnwindSafe(|| {
            for (i, input) in inputs.iter().enumerate() {
                let (_, fx) = run.step(input.clone());
                if let Some(p) = problem_now(run, look, &mut Vec::new()) {
                    return Some((p, i + 1));
                }
                if quits(&fx) || Instant::now() >= until {
                    break;
                }
            }
            None
        }));
        let found = match played {
            Ok(found) => found,
            Err(p) => {
                // The game is not to be trusted after a panic: open it again.
                *self = Trial::open(o, slots)?;
                Some((Problem { kind: Kind::Panic, message: format!("the engine panicked: {}", panic_message(p)) }, inputs.len()))
            }
        };
        Ok(found.filter(|(p, _)| p.key() == key))
    }
}

/// `inputs` without those from `from` up to `to`. The input that now follows `from - 1` gets the
/// presses and releases that fit what was held there, so the shorter recording is still input a
/// keyboard and a mouse could have made.
fn without(inputs: &[Value], from: usize, to: usize) -> Vec<Value> {
    let mut out = Vec::with_capacity(inputs.len() - (to - from));
    out.extend_from_slice(&inputs[..from]);
    out.extend_from_slice(&inputs[to..]);
    if from >= out.len() {
        return out;
    }
    let names = |v: &Value, k: &str| -> BTreeSet<String> { v[k].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default() };
    let (was, at) = if from == 0 { (BTreeSet::new(), (0, 0)) } else { held_in(&out[from - 1]) };
    let seam = &mut out[from];
    let (now, to_xy) = held_in(seam);
    // Let go and pressed again within the one update (a turn-based game's input): kept.
    let again: BTreeSet<String> = names(seam, "pressed").intersection(&names(seam, "released")).cloned().collect();
    let pressed: BTreeSet<&String> = now.difference(&was).chain(&again).collect();
    let released: BTreeSet<&String> = was.difference(&now).chain(again.intersection(&was)).collect();
    let set = |keys: &BTreeSet<&String>| Value::Object(keys.iter().map(|k| ((*k).clone(), Value::Bool(true))).collect());
    let left = "mouse-left".to_string();
    seam["pressed"] = set(&pressed);
    seam["released"] = set(&released);
    if let Some(m) = seam["mouse"].as_object_mut() {
        m.insert("pressed".into(), json!(pressed.contains(&left)));
        m.insert("released".into(), json!(released.contains(&left)));
        m.insert("clicks".into(), json!(u8::from(pressed.contains(&left))));
        m.insert("dx".into(), json!(to_xy.0 - at.0));
        m.insert("dy".into(), json!(to_xy.1 - at.1));
    }
    out
}

/// Shorten a recording that ends in the problem `p`: leave out stretches of its inputs, halves
/// first and then ever smaller ones down to single updates (delta debugging), keeping each cut
/// after which the same problem still shows, and cut what follows the update that fails. It
/// stops when `--shrink` seconds are up. What comes back is played once more on a freshly opened
/// game; if the problem does not show there, the recording stays as it was found.
fn shrink(o: &Opts, slots: &Map<String, Value>, p: Problem, found: Vec<Value>) -> Result<(Vec<Value>, Problem)> {
    if o.shrink == 0.0 || found.len() < 2 {
        return Ok((found, p));
    }
    let until = Instant::now() + Duration::from_secs_f64(o.shrink);
    let mut trial = Trial::open(o, slots)?;
    let mut inputs = found.clone();
    let mut size = inputs.len() / 2;
    'all: while size >= 1 {
        let mut at = 0;
        while at < inputs.len() {
            if Instant::now() >= until {
                break 'all;
            }
            let to = (at + size).min(inputs.len());
            let mut shorter = without(&inputs, at, to);
            match trial.shows(o, slots, &p, until, &shorter)? {
                Some((_, n)) => {
                    shorter.truncate(n);
                    inputs = shorter;
                }
                None => at = to,
            }
        }
        if size == 1 {
            break;
        }
        size = (size / 2).min(inputs.len() / 2).max(1);
    }
    drop(trial);
    if inputs.len() == found.len() {
        return Ok((found, p));
    }
    // A cut may move what the game asks for (a save slot, a file) to another update: the
    // recording holds the answers where they are asked for now.
    let mut answered = Vec::new();
    Ok(match replay(o, slots, &inputs, p.kind == Kind::NotANumber, &mut answered)? {
        Some((q, n)) if q.key() == p.key() && n == inputs.len() => {
            // (An update that panics gives no input back.)
            answered.extend_from_slice(&inputs[answered.len()..]);
            (answered, q)
        }
        _ => (found, p),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_makes_the_same_input() {
        let pool: Vec<String> = ["left", "right", "space", "mouse-left"].iter().map(|k| k.to_string()).collect();
        let make = |seed| {
            let (mut rng, mut m) = (Rng(seed), Maker::new(pool.clone(), (320, 180)));
            (0..200).map(|_| m.next(&mut rng, false)).collect::<Vec<_>>()
        };
        assert_eq!(make(7), make(7));
        assert_ne!(make(7), make(8));
    }

    #[test]
    fn input_edges_agree_with_what_is_held() {
        let pool: Vec<String> = ["left", "right", "space", "mouse-left"].iter().map(|k| k.to_string()).collect();
        for turns in [false, true] {
            let (mut rng, mut m) = (Rng(3), Maker::new(pool.clone(), (320, 180)));
            let mut held = BTreeSet::new();
            let mut presses = 0;
            for _ in 0..500 {
                let i = m.next(&mut rng, turns);
                let names = |k: &str| i[k].as_object().unwrap().keys().cloned().collect::<BTreeSet<String>>();
                let (keys, pressed, released) = (names("keys"), names("pressed"), names("released"));
                for k in &released {
                    assert!(held.remove(k), "{k} was let go but not held");
                }
                for k in &pressed {
                    assert!(held.insert(k.clone()), "{k} was pressed while held");
                }
                assert_eq!(held, keys);
                assert_eq!(i["mouse"]["down"], keys.contains("mouse-left"));
                assert_eq!(i["mouse"]["pressed"], pressed.contains("mouse-left"));
                assert!((0..320).contains(&i["mouse"]["x"].as_i64().unwrap()) && (0..180).contains(&i["mouse"]["y"].as_i64().unwrap()));
                presses += pressed.len();
                // A turn-based game updates on a press: each of its inputs has one.
                assert!(!turns || !pressed.is_empty());
            }
            assert!(presses > 10);
        }
    }

    #[test]
    fn key_names_are_found_in_source() {
        let src = "defn update(s in):\n  cond:\n    in.keys.left: move(s -1)\n    in.pressed.z: jump(s)\n    key-down?(in \"q\"): quit(s)\n    else: s\n# in.keys.right is only in a comment\n  x =: s.x\n  title =: \"spaceship\"\n";
        for plainly in [false, true] {
            assert_eq!(keys_named_in(src, plainly), ["left", "q", "z"].iter().map(|k| k.to_string()).collect());
        }
        // A game's own function that asks for a key, and a name that is not one.
        let src = "  in.keys.up: assoc(s \"z\" 1)\n  s =: if(key(\"f\") a s)\n  s =: if(key(\"space\") b s)\n  end =: count(xs)\n  x =: in.mouse.down\n  k =: in.keys\n  y =: k.up || k.w || get(in.pressed \"tab\")\n  z =: mask.down\n  q =: actions(in b(s)).pressed\n  r =: q.r\ndefn way(k2): (k2.up || k2.i) - (k2.down || k2.left)\n";
        assert_eq!(keys_named_in(src, true), ["down", "f", "i", "left", "r", "space", "tab", "up", "w"].iter().map(|k| k.to_string()).collect());
        let loose = keys_named_in(src, false);
        assert!(loose.contains("end") && !loose.contains("z"), "{loose:?}");
    }

    #[test]
    fn problems_are_told_apart_by_kind_and_words() {
        let a = Problem::of_error("update(): nth: index 5 out of range\n  at main.ys:12");
        let b = Problem::of_error("update(): nth: index 9 out of range\n  at main.ys:12");
        assert_eq!(a.kind, Kind::Error);
        assert_eq!(a.message, "update(): nth: index 5 out of range");
        assert_eq!(a.key(), b.key());
        assert_ne!(a.key(), Problem::of_error("update(): no such key").key());
        assert_eq!(Problem::of_error("update(): stopped after 1.0 s: this kept running (an endless loop?)").kind, Kind::Hang);
        assert_eq!(Problem::of_error("update(): stopped: the game's memory went over its limit of 1024 MB (a runaway allocation?)").kind, Kind::Memory);
        // A file name says the message as it was found and ends in a hash of the key.
        assert_eq!(file_stem(&a), "update-nth-index-5-out-of-range-a99b");
        assert_eq!(file_stem(&b), "update-nth-index-9-out-of-range-a99b");
    }

    #[test]
    fn a_trail_gives_back_every_input_in_order() {
        let a = Some(Rc::new(Trail { before: None, inputs: vec![json!(1), json!(2)] }));
        let b = Some(Rc::new(Trail { before: a.clone(), inputs: vec![json!(3)] }));
        let c = Some(Rc::new(Trail { before: b, inputs: vec![json!(4), json!(5)] }));
        assert_eq!(inputs_of(&c), vec![json!(1), json!(2), json!(3), json!(4), json!(5)]);
        assert_eq!(inputs_of(&a), vec![json!(1), json!(2)]);
        assert!(inputs_of(&None).is_empty());
        let (held, mouse) = held_in(&json!({"keys": {"left": true, "space": true}, "mouse": {"x": 12.0, "y": 7}}));
        assert_eq!((held.into_iter().collect::<Vec<_>>(), mouse), (vec!["left".to_string(), "space".to_string()], (12, 7)));
    }

    #[test]
    fn start_points_stay_within_their_memory_and_fresh_ones_are_picked_more() {
        let _lock = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/pong");
        let o = parse([dir.to_str().unwrap().to_string()].into_iter()).unwrap();
        let mut run = Run::open(&o, &Map::new()).unwrap();
        // Room for all: every one is kept.
        let mut starts = Starts::new(64);
        let mut trail = None;
        for i in 0..6 {
            let (input, _) = run.step(json!({}));
            trail = starts.keep(&mut run.game, &trail, &[input], &BTreeSet::new(), (0, 0)).unwrap();
            assert_eq!(starts.list.len(), i + 1);
        }
        assert_eq!((inputs_of(&trail).len(), starts.dropped), (6, 0));
        assert!(starts.bytes > 0);
        // Runs started from the first ones often: the others are picked more.
        starts.list[0].picked = 400;
        starts.list[1].picked = 400;
        let mut rng = Rng(1);
        let mut picks = [0u32; 6];
        for _ in 0..6000 {
            picks[starts.pick(&mut rng)] += 1;
        }
        assert!(picks[0] < picks[2] / 4 && picks[1] < picks[2] / 4, "{picks:?}");
        // The newest quarter (one of six) is twice as likely as the ones before it.
        assert!(picks[5] > picks[3] * 3 / 2 && picks[5] < picks[3] * 5 / 2, "{picks:?}");
        // No room: the first and the newest stay, the most picked go first.
        starts.budget = 0;
        let kept: Vec<u64> = starts.list.iter().map(|s| s.frame).collect();
        starts.keep(&mut run.game, &trail, &[], &BTreeSet::new(), (0, 0)).unwrap();
        assert_eq!(starts.list.iter().map(|s| s.frame).collect::<Vec<_>>(), vec![kept[0], 6]);
        assert_eq!(starts.dropped, 5);
        assert!(run.game.load(kept[1]).is_err(), "a dropped start point's frame is forgotten");
        run.game.load(kept[0]).unwrap();
        run.game.load(6).unwrap();
    }

    #[test]
    fn options() {
        let o = parse(["g", "--time", "5", "--keys", "left, right", "--fuzz-seed", "9"].iter().map(|s| s.to_string())).unwrap();
        assert_eq!((o.dir, o.time, o.keys, o.fuzz_seed), (PathBuf::from("g"), 5.0, Some(vec!["left".to_string(), "right".to_string()]), Some(9)));
        assert!(parse(["--time", "5"].iter().map(|s| s.to_string())).is_err());
        assert!(parse(["g", "--depth", "0"].iter().map(|s| s.to_string())).is_err());
        assert!(parse(["g", "--frames", "3"].iter().map(|s| s.to_string())).is_err());
        let o = parse(["g", "--input", "r.jsonl", "--seed", "4", "--memory", "8"].iter().map(|s| s.to_string())).unwrap();
        assert_eq!((o.input, o.seed, o.seed_given, o.memory), (Some(PathBuf::from("r.jsonl")), 4, true, 8));
        assert!(parse(["g", "--memory", "0"].iter().map(|s| s.to_string())).is_err());
        assert_eq!(thousands(1234567), "1,234,567");
        let o = parse(["g", "--shrink", "0", "--json"].iter().map(|s| s.to_string())).unwrap();
        assert_eq!((o.shrink, o.json), (0.0, true));
        assert!(parse(["g", "--shrink", "-1"].iter().map(|s| s.to_string())).is_err());
    }

    #[test]
    fn inputs_left_out_leave_presses_that_fit() {
        let pool: Vec<String> = ["left", "right", "mouse-left"].iter().map(|k| k.to_string()).collect();
        let (mut rng, mut m) = (Rng(3), Maker::new(pool, (320, 180)));
        let inputs: Vec<Value> = (0..300).map(|_| m.next(&mut rng, false)).collect();
        let names = |v: &Value| -> BTreeSet<String> { v.as_object().unwrap().keys().cloned().collect() };
        for (from, to) in [(0, 50), (40, 41), (100, 250), (299, 300), (0, 300)] {
            let out = without(&inputs, from, to);
            assert_eq!(out.len(), 300 - (to - from));
            let (mut held, mut at) = (BTreeSet::new(), (0, 0));
            for i in &out {
                let (now, xy) = held_in(i);
                assert_eq!(names(&i["pressed"]), now.difference(&held).cloned().collect(), "{from}..{to}");
                assert_eq!(names(&i["released"]), held.difference(&now).cloned().collect(), "{from}..{to}");
                assert_eq!(i["mouse"]["pressed"], now.contains("mouse-left") && !held.contains("mouse-left"));
                assert_eq!((i["mouse"]["dx"].as_i64(), i["mouse"]["dy"].as_i64()), (Some(xy.0 - at.0), Some(xy.1 - at.1)));
                (held, at) = (now, xy);
            }
        }
        // A turn-based game's press of a key that was held stays a press.
        let (mut rng, mut m) = (Rng(3), Maker::new(vec!["z".to_string()], (320, 180)));
        let turns: Vec<Value> = (0..6).map(|_| m.next(&mut rng, true)).collect();
        let out = without(&turns, 2, 4);
        assert!(out.iter().all(|i| i["pressed"]["z"] == true), "{out:?}");
        assert!(out[1..].iter().all(|i| i["released"]["z"] == true), "{out:?}");
    }
}
