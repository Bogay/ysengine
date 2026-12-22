//! `gay fuzz <game-dir>`: press keys at random until the game breaks.
//!
//! The game runs without a window, on the tick path `gay replay` and `gay shot --input` use, so
//! what the fuzzer finds plays back. A run starts at the tick after `init` (kept once with
//! `Game::snap`, plus `Game::rest` for what a snap leaves out) and feeds the game up to `--depth`
//! updates of made-up input: a set of keys held for a while, then another set. After each update
//! the game is checked: an error, an update that ran past the time limit, memory past its limit,
//! NaN in the state. What fails is played again from a freshly opened game; when it fails there
//! too, its inputs are saved as a recording in `--out`.
//!
//! This is not `cargo xtask fuzz`, which feeds the engine's own parsers broken files.

use crate::host;
use anyhow::{bail, Context, Result};
use gay_core::game::{self, Game, Rest};
use gay_core::platform;
use gay_core::save::Saves;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: gay fuzz <game-dir> [--time SECONDS] [--depth TICKS] [--seed N] [--fuzz-seed N] [--keys NAME,..] [--saves DIR] [--out DIR] [--step-limit MS]";

/// The frame the tick after init is kept as.
const START: u64 = 0;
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

#[derive(Debug)]
struct Opts {
    dir: PathBuf,
    time: f64,
    depth: u64,
    seed: u64,
    fuzz_seed: Option<u64>,
    keys: Option<Vec<String>>,
    saves: Option<PathBuf>,
    out: Option<PathBuf>,
    step_limit: f64,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Opts> {
    let mut o = Opts { dir: PathBuf::new(), time: 60.0, depth: 600, seed: 1, fuzz_seed: None, keys: None, saves: None, out: None, step_limit: 1000.0 };
    let mut dir = None;
    let mut args = args;
    while let Some(a) = args.next() {
        let mut val = || args.next().with_context(|| format!("{a} needs a value\n{USAGE}"));
        match a.as_str() {
            "--time" => o.time = val()?.parse().context("--time wants seconds")?,
            "--depth" => o.depth = val()?.parse().context("--depth wants a number of updates")?,
            "--seed" => o.seed = val()?.parse().context("--seed wants a whole number")?,
            "--fuzz-seed" => o.fuzz_seed = Some(val()?.parse().context("--fuzz-seed wants a whole number")?),
            "--keys" => o.keys = Some(val()?.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect()),
            "--saves" => o.saves = Some(val()?.into()),
            "--out" => o.out = Some(val()?.into()),
            "--step-limit" => o.step_limit = val()?.parse().context("--step-limit wants milliseconds")?,
            "--help" | "-h" => bail!("{USAGE}"),
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n{USAGE}"),
            _ if dir.is_none() => dir = Some(PathBuf::from(&a)),
            other => bail!("unexpected argument {other}\n{USAGE}"),
        }
    }
    o.dir = dir.with_context(|| format!("gay fuzz needs a game folder\n{USAGE}"))?;
    anyhow::ensure!(o.time > 0.0 && o.time.is_finite(), "--time must be above 0");
    anyhow::ensure!(o.depth > 0, "--depth must be above 0");
    anyhow::ensure!(o.step_limit > 0.0 && o.step_limit.is_finite(), "--step-limit must be above 0");
    anyhow::ensure!(o.keys.as_ref().is_none_or(|k| !k.is_empty()), "--keys wants key names, like left,right,space");
    Ok(o)
}

//--------------------------------------------------------------------- random numbers

/// SplitMix64: small, and the same numbers everywhere for a seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (0 for n = 0).
    fn below(&mut self, n: u64) -> u64 {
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
fn key_pool(game: &Game) -> Vec<String> {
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
            keys.extend(keys_named_in(&text));
        }
    }
    if keys.len() < 2 {
        keys.extend(DEFAULT_KEYS.iter().map(|k| k.to_string()));
    }
    keys.insert("mouse-left".to_string());
    keys.into_iter().collect()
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
/// (`key-down?(in "q")`).
fn keys_named_in(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '?' || c == '!';
    for line in text.lines() {
        let code = line.split(" #").next().unwrap_or(line);
        if code.trim_start().starts_with('#') {
            continue;
        }
        for name in NAMED_KEYS {
            let mut from = 0;
            while let Some(i) = code[from..].find(name) {
                let (start, end) = (from + i, from + i + name.len());
                let before = code[..start].chars().next_back();
                let after = code[end..].chars().next();
                if !before.is_some_and(word) && !after.is_some_and(word) {
                    found.insert(name.to_string());
                    break;
                }
                from = end;
            }
        }
        for field in ["keys.", "pressed.", "released.", "repeated."] {
            for (i, _) in code.match_indices(field) {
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
        if ["key?", "key-", "pressed?", "held?", "down?", "\"keys\"", "\"pressed\""].iter().any(|w| code.contains(w)) {
            let b = code.as_bytes();
            for i in 0..b.len().saturating_sub(2) {
                if (b[i] == b'"' || b[i] == b'\'') && b[i + 2] == b[i] && (b[i + 1].is_ascii_lowercase() || b[i + 1].is_ascii_digit()) {
                    found.insert((b[i + 1] as char).to_string());
                }
            }
        }
    }
    found
}

/// Makes one run's inputs: a set of keys held for up to HOLD updates, then the next set. Every
/// update pressing other keys would only make the game twitch in place.
struct Maker {
    pool: Vec<String>,
    size: (u32, u32),
    held: BTreeSet<String>,
    mouse: (i64, i64),
    /// Updates until the next set of keys.
    left: u64,
}

impl Maker {
    fn new(pool: Vec<String>, size: (u32, u32)) -> Maker {
        Maker { pool, size, held: BTreeSet::new(), mouse: (0, 0), left: 0 }
    }

    /// A run starts with nothing held and the mouse at 0, 0, as a recording's first input does.
    fn restart(&mut self) {
        self.held.clear();
        self.mouse = (0, 0);
        self.left = 0;
    }

    /// The next update's input. A turn-based game (`turns`) updates on a press, so each of its
    /// inputs lets go of everything and presses anew.
    fn next(&mut self, rng: &mut Rng, turns: bool) -> Value {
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
struct Run {
    game: Game,
    hosts: host::Hosts,
    size: (u32, u32),
}

impl Run {
    fn open(o: &Opts, slots: &Map<String, Value>) -> Result<Run> {
        let mut game = Game::open_net(&o.dir, o.seed, Saves::memory(slots.clone()), Value::Null)?;
        if let Some(e) = &game.error {
            bail!("the game does not start: {e}");
        }
        if !game.init_games.is_empty() {
            bail!("this game opens other games in init; gay fuzz does not run those yet");
        }
        game.history = 0;
        game.set_time_limit(o.step_limit);
        let mut hosts = host::Hosts::new(o.seed);
        hosts.mute = true;
        hosts.game_dir = Some(game.dir.clone());
        let size = (game.config.width, game.config.height);
        Ok(Run { game, hosts, size })
    }

    /// One update on `input`, as a headless replay makes it. Returns the input the game got, with
    /// the answers to what the update before asked for: a recording holds these, so a replay
    /// gives the same answers without asking again.
    fn step(&mut self, mut input: Value) -> (Value, Vec<Value>) {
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
    /// The engine itself panicked.
    Panic,
}

#[derive(Clone, Debug)]
struct Problem {
    kind: Kind,
    message: String,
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
        Problem { kind, message: e.lines().next().unwrap_or(e).to_string() }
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

/// The problem the game shows now, if any. `look`: also search the state for NaN.
fn problem_now(game: &mut Game, look: bool) -> Option<Problem> {
    if let Some(e) = &game.error {
        return Some(Problem::of_error(e));
    }
    if look {
        for (path, n) in game.bad_numbers(8) {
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

/// Play `inputs` on a freshly opened game: the problem it runs into and after how many inputs.
/// A panic of the engine is a problem too. `look`: search the state for NaN after every update.
fn replay(o: &Opts, slots: &Map<String, Value>, inputs: &[Value], look: bool) -> Result<Option<(Problem, usize)>> {
    let mut run = Run::open(o, slots)?;
    let played = catch_unwind(AssertUnwindSafe(|| {
        for (i, input) in inputs.iter().enumerate() {
            run.step(input.clone());
            if let Some(p) = problem_now(&mut run.game, look) {
                return Some((p, i + 1));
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
fn header(game: &Game, o: &Opts, slots: &Map<String, Value>) -> Value {
    json!({
        "format": gay_formats::version::RECORDING_FORMAT,
        "engine": gay_formats::version::VERSION,
        "runtime": game.runtime_version(),
        "seed": o.seed,
        "saves": slots,
        "scenes": game.scenes.hash(),
        "packs": gay_formats::package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0),
        "locales": [],
    })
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

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let o = parse(args)?;
    game::set_mode("fuzz");
    let slots = match &o.saves {
        Some(d) => Saves::read_dir(d)?,
        None => Map::new(),
    };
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
    let mut run = Run::open(&o, &slots)?;
    let pool = match &o.keys {
        Some(k) => k.clone(),
        None => key_pool(&run.game),
    };
    println!("fuzz {name}: seed {}, fuzz-seed {fuzz_seed}, keys {}", o.seed, pool.join(" "));
    let head = header(&run.game, &o, &slots);
    let mut maker = Maker::new(pool, run.size);
    let mut start: Option<(Rest, usize)> = None;
    let mut tally = Tally::default();
    let began = Instant::now();
    let limit = Duration::from_secs_f64(o.time);
    while began.elapsed() < limit {
        // After a panic the game is not to be trusted: open it again.
        let (rest, start_bytes) = match &start {
            Some(s) => s.clone(),
            None => {
                run.game.snap(START).map_err(|e| anyhow::anyhow!("keeping the start: {e}"))?;
                start.insert((run.game.rest(), run.game.state_bytes())).clone()
            }
        };
        run.game.load(START).map_err(|e| anyhow::anyhow!("going back to the start: {e}"))?;
        run.game.set_rest(&rest);
        maker.restart();
        tally.runs += 1;
        let mut inputs: Vec<Value> = Vec::new();
        let played = catch_unwind(AssertUnwindSafe(|| {
            for t in 1..=o.depth {
                let turns = run.game.config.tick_rate == 0;
                let (input, fx) = run.step(maker.next(&mut rng, turns));
                inputs.push(input);
                if fx.iter().any(|e| e.get("game").is_some()) && tally.warned.insert("game".into()) {
                    println!("warn  the game opened another game, which gay fuzz does not run: a replay in a window may differ");
                }
                if let Some(p) = problem_now(&mut run.game, t % LOOK_EVERY == 0 || t == o.depth) {
                    return Some(p);
                }
                // A game that quit gets no more updates, in a replay neither.
                if fx.iter().any(|e| e.get("quit").is_some()) || began.elapsed() >= limit {
                    return problem_now(&mut run.game, true);
                }
            }
            None
        }));
        tally.ticks += inputs.len() as u64;
        let found = match played {
            Ok(found) => found,
            Err(p) => {
                start = None;
                run = Run::open(&o, &slots)?;
                Some(Problem { kind: Kind::Panic, message: format!("the engine panicked: {}", panic_message(p)) })
            }
        };
        match found {
            Some(p) => {
                if tally.seen.insert(p.key()) {
                    report(&o, &slots, &head, &out, &p, &inputs, &mut tally)?;
                }
            }
            None => warn_of_state(&mut run.game, start_bytes, &mut tally),
        }
    }
    println!(
        "fuzz {name}: {:.0} s, {} updates, {} runs, {}",
        began.elapsed().as_secs_f64(),
        thousands(tally.ticks),
        thousands(tally.runs),
        match tally.failures {
            0 => "nothing found".to_string(),
            1 => "1 problem".to_string(),
            n => format!("{n} problems"),
        }
    );
    if tally.failures > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// Warnings that are not failures: a state that keeps growing, and infinite numbers (a game may
/// mean them: a best time that starts at infinity).
fn warn_of_state(game: &mut Game, start_bytes: usize, tally: &mut Tally) {
    let bytes = game.state_bytes();
    if bytes > GROWN_BYTES && bytes > start_bytes.saturating_mul(GROWN) && tally.warned.insert("grown".into()) {
        println!("warn  the state grew from {} to {} bytes in {} updates: does something pile up?", thousands(start_bytes as u64), thousands(bytes as u64), game.tick);
    }
    for (path, n) in game.bad_numbers(8) {
        let shape: String = path.chars().filter(|c| !c.is_ascii_digit()).collect();
        if n.is_infinite() && tally.warned.insert(format!("inf {shape}")) {
            println!("warn  the state's {path} is infinite");
        }
    }
}

/// A problem seen for the first time: play its inputs again from a freshly opened game. When it
/// happens there too it is a failure, saved up to the update that fails. When it does not, the
/// run and its replay differ, which is worth a look but may be the fuzzer's doing: a warning.
fn report(o: &Opts, slots: &Map<String, Value>, head: &Value, out: &Path, p: &Problem, inputs: &[Value], tally: &mut Tally) -> Result<()> {
    // The fuzzer looks for NaN now and then, so by the time it sees one, others may have come of
    // it: played again, the first one counts. Any other problem is played past a NaN before it.
    let nan = p.kind == Kind::NotANumber;
    let again = replay(o, slots, inputs, nan)?;
    let path = |p: &Problem| out.join(format!("{}.jsonl", file_stem(p)));
    let shown = |path: &Path| format!("      {}\n      replay: gay replay {} {}", path.display(), o.dir.display(), path.display());
    match again {
        Some((q, n)) if q.key() == p.key() || (nan && q.kind == p.kind) => {
            if q.key() != p.key() && !tally.seen.insert(q.key()) {
                return Ok(());
            }
            let path = path(&q);
            write_recording(&path, head, &inputs[..n])?;
            tally.failures += 1;
            println!("FAIL  {}  (update {n})\n{}", q.message, shown(&path));
        }
        other => {
            let path = path(p).with_extension("differs.jsonl");
            write_recording(&path, head, inputs)?;
            let then = match other {
                Some((q, n)) => format!("played again it gave another problem at update {n}: {}", q.message),
                None => "played again it did not happen".to_string(),
            };
            println!("warn  {}  (update {}); {then}\n{}", p.message, inputs.len(), shown(&path));
        }
    }
    Ok(())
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
        let found = keys_named_in(src);
        assert_eq!(found, ["left", "q", "z"].iter().map(|k| k.to_string()).collect());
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
    fn options() {
        let o = parse(["g", "--time", "5", "--keys", "left, right", "--fuzz-seed", "9"].iter().map(|s| s.to_string())).unwrap();
        assert_eq!((o.dir, o.time, o.keys, o.fuzz_seed), (PathBuf::from("g"), 5.0, Some(vec!["left".to_string(), "right".to_string()]), Some(9)));
        assert!(parse(["--time", "5"].iter().map(|s| s.to_string())).is_err());
        assert!(parse(["g", "--depth", "0"].iter().map(|s| s.to_string())).is_err());
        assert!(parse(["g", "--frames", "3"].iter().map(|s| s.to_string())).is_err());
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
