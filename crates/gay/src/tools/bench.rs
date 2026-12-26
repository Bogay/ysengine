//! `gay bench`: a headless performance regression check.
//!
//! It times every game in `examples/games/` (load, then update ticks on the game's
//! recorded input or on idle input) plus the boundary cases of
//! `docs/performance.md`, and compares each with a baseline: another engine's
//! numbers, measured now (`--against ENGINE`), or a file `--update` wrote on
//! this machine. A case that got slower than the tolerance fails the run.
//! Without a baseline it only prints the numbers. None is committed, as the
//! numbers of one machine don't fit another.
//!
//! A machine's speed changes from minute to minute, so the check does not compare
//! raw milliseconds. Most of a tick is spent inside the YS runtime, so each run
//! also times the cheapest call there is (`=>: 1`, "the floor") and every
//! case is compared as a multiple of it. A 2x faster machine makes both
//! halves 2x faster and leaves the ratio alone. Each case is a median (of the
//! ticks in a run, then of the runs), the first ticks of a run are a warmup
//! and not counted, and a case that looks slower is measured again before it
//! counts as a regression.

use gay_core::game::{Game, DRIVER, PRELUDE};
use gay_core::save::Saves;
use crate::Recording;
use gay_core::ys::Ys;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

const USAGE: &str = "usage: gay bench [--rollback [--input FILE]] [--games DIR] [--only NAME,..] [--against ENGINE | --baseline FILE] [--update] [--tolerance PCT] [--runs N] [--ticks N] [--warmup N] [--absolute] [--gpu]";

struct Opts {
    games: PathBuf,
    /// `--input FILE` (rollback only): the recording every game is timed on.
    input: Option<PathBuf>,
    only: Vec<String>,
    baseline: PathBuf,
    /// `--against ENGINE`: another `gay`, measured first for the baseline.
    against: Option<PathBuf>,
    update: bool,
    /// Allowed slowdown, as a fraction (0.25 = 25% slower still passes).
    tolerance: f64,
    runs: usize,
    ticks: u64,
    warmup: u64,
    /// Compare milliseconds instead of multiples of the floor.
    absolute: bool,
    /// Also draw each game's frames and report their GPU time.
    gpu: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Opts> {
    let mut o = Opts {
        games: "examples/games".into(),
        input: None,
        only: vec![],
        baseline: "out/perf-baseline.json".into(),
        against: None,
        update: false,
        tolerance: 0.25,
        runs: 3,
        ticks: 120,
        warmup: 20,
        absolute: false,
        gpu: false,
    };
    let mut it = args;
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--update" => {
                o.update = true;
                continue;
            }
            "--absolute" => {
                o.absolute = true;
                continue;
            }
            "--gpu" => {
                o.gpu = true;
                continue;
            }
            "-h" | "--help" => bail!("{USAGE}"),
            _ => {}
        }
        let mut val = || it.next().with_context(|| format!("{flag} needs a value\n{USAGE}"));
        match flag.as_str() {
            "--games" => o.games = val()?.into(),
            "--input" => o.input = Some(val()?.into()),
            "--only" => o.only = val()?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            "--baseline" => o.baseline = val()?.into(),
            "--against" => o.against = Some(val()?.into()),
            "--tolerance" => o.tolerance = val()?.trim_end_matches('%').parse::<f64>()? / 100.0,
            "--runs" => o.runs = val()?.parse()?,
            "--ticks" => o.ticks = val()?.parse()?,
            "--warmup" => o.warmup = val()?.parse()?,
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    if o.runs == 0 || o.ticks == 0 {
        bail!("--runs and --ticks must be at least 1");
    }
    if o.against.is_some() && o.update {
        bail!("--against measures its own baseline, so it doesn't go with --update");
    }
    Ok(o)
}

fn median(xs: &mut [f64]) -> f64 {
    if xs.is_empty() {
        return f64::NAN;
    }
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    }
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Samples of the floor: one trivial eval each.
fn floor_samples(ys: &dyn Fn(&str) -> Result<Value, gay_core::ys::YsError>, n: usize, into: &mut Vec<f64>) -> Result<()> {
    for _ in 0..n {
        let t = Instant::now();
        ys("!ys-0\n=>: 1\n").map_err(|e| anyhow::anyhow!("floor: {e}"))?;
        into.push(ms_since(t));
    }
    Ok(())
}

//------------------------------------------------------------------ cases

/// What one case measured: median milliseconds per run.
#[derive(Default)]
struct Measured {
    runs: Vec<f64>,
}

impl Measured {
    fn ms(&self) -> f64 {
        median(&mut self.runs.clone())
    }
}

/// The input a game is benchmarked on: `bench.jsonl`, else `demo.jsonl`,
/// else nothing (idle ticks).
/// An online game's recording also gives init its `env.net`.
/// `input`: a recording to use instead of those (`--input`).
fn recording(dir: &Path, input: Option<&Path>) -> Result<(Recording, Option<String>)> {
    if let Some(p) = input {
        return Ok((crate::read_recording(p)?, Some(p.display().to_string())));
    }
    for name in ["bench.jsonl", "demo.jsonl"] {
        let p = dir.join(name);
        if p.is_file() {
            return Ok((crate::read_recording(&p)?, Some(name.to_string())));
        }
    }
    Ok((Recording { seed: 1, saves: Saves::default(), net: Value::Null, inputs: VecDeque::new(), scenes: None, runtime: None, locales: None, platform: None, params: Default::default(), packs: None, code: None, version: None }, None))
}

/// One run of a game: returns (load ms, median tick ms).
fn run_game(dir: &Path, o: &Opts, floor: &mut Vec<f64>) -> Result<(f64, f64)> {
    let (Recording { seed, saves, net, mut inputs, .. }, _) = recording(dir, None)?;
    let t = Instant::now();
    let mut game = Game::open_net(dir, seed, saves, net)?;
    let load = ms_since(t);
    if let Some(e) = &game.error {
        bail!("{e}");
    }
    floor_samples(&|s| game.eval(s), 10, floor)?;
    let dt = if game.config.tick_rate == 0 { 0.0 } else { 1.0 / game.config.tick_rate as f64 };
    let idle = gay_core::input::Input::default();
    let mut ticks = Vec::with_capacity(o.ticks as usize);
    for i in 0..o.warmup + o.ticks {
        let el = if let Some(mut input) = inputs.pop_front() {
            gay_render::host_input::fill_input(&mut input, dt, game.tick);
            let t = Instant::now();
            game.update(&input);
            ms_since(t)
        } else {
            let t = Instant::now();
            game.update_input(&idle, dt);
            ms_since(t)
        };
        if let Some(e) = &game.error {
            bail!("tick {}: {e}", game.tick + 1);
        }
        if i >= o.warmup {
            ticks.push(el);
        }
    }
    Ok((load, median(&mut ticks)))
}

/// The boundary cases from docs/performance.md: a state of `n` entities kept
/// in YS, with an empty view (`state`) or a view of `n` rects (`view`).
fn run_boundary(n: usize, with_view: bool, o: &Opts, floor: &mut Vec<f64>) -> Result<f64> {
    let ys = Ys::open()?;
    let eval = |s: &str| ys.eval(s).map_err(|e| anyhow::anyhow!("boundary: {e}"));
    let view = if with_view {
        "defn view(s): mapv(fn([e] {\"rect\" [e.x e.y 4 4] \"color\" \"red\"}) s.ents)\n"
    } else {
        "defn view(s): vector()\n"
    };
    let game = format!("defn update(s i): clojure::core/update(s \"tick\" inc)\n{view}");
    eval(&format!("!ys-0\n{PRELUDE}{game}{DRIVER}\n=>: nil\n"))?;
    let ents: Vec<Value> = (0..n)
        .map(|i| json!({"x": i as f64 * 1.5, "y": 2.0, "vx": 1.0, "vy": -1.0, "hp": 10, "kind": "slime"}))
        .collect();
    let quoted = serde_json::to_string(&json!({"tick": 0, "seed": 1, "ents": ents}).to_string())?;
    eval(&format!("!ys-0\n=>: engine-set-state(ys::v0::json/load({quoted}))\n"))?;
    floor_samples(&|s| ys.eval(s), 10, floor)?;
    let mut input = json!({});
    gay_render::host_input::fill_input(&mut input, 1.0 / 60.0, 0);
    let mut ticks = Vec::new();
    // As Game::update calls it: on ysc with the input as a ysc value, and
    // the view kept as one (the renderer reads it in place, crates/gay-core/src/view.rs).
    let ysc_input = gay_ys_host::gay_ys::value::from_json(&input);
    for i in 0..o.warmup + o.ticks.min(60) {
        let t = Instant::now();
        drop(ys.ysc().call_values("engine-tick", std::slice::from_ref(&ysc_input)).map_err(|e| anyhow::anyhow!("boundary: {e}"))?);
        if i >= o.warmup {
            ticks.push(ms_since(t));
        }
    }
    Ok(median(&mut ticks))
}

/// The parent/child case: `scene-draw` of 1000 entities in 200 chains four
/// deep (docs/prelude/scene.md, "Parent and child entities"), ten roots
/// turning every tick, so every world pose is worked out again.
const TREE_GAME: &str = r##"
defn bench-node(id parent x y):
  e =: hash-map("id" id "pos" vector(x y) "rot" 0.1 "look" {"rect" [4 4] "color" "#ffffff"})
  =>: if(parent assoc(e "parent" parent) e)

defn bench-chain(i):
  ids =: map(\(str("n" i "-" _)) range(5))
  =>: map-indexed(\(bench-node(nth(ids _1) if((_1 > 0) nth(ids (_1 - 1)) nil) if((_1 > 0) 6 (10 + (3 * i))) 10)) ids)

defn bench-tree-state():
  ents =: mapcat(bench-chain range(200))
  =>: hash-map("tick" 0 "seed" 1 "entities" into({} map(\(vector(get(_ "id") _)) ents)))

defn update(s i):
  s2 =: reduce(fn([acc k] update-in(acc ["entities" str("n" k "-0") "rot"] \(_ + 0.01))) s range(10))
  =>: assoc(s2 "tick" (get(s2 "tick") + 1))

defn view(s): scene-draw(s)
"##;

fn run_tree(o: &Opts, floor: &mut Vec<f64>) -> Result<f64> {
    let ys = Ys::open()?;
    let eval = |s: &str| ys.eval(s).map_err(|e| anyhow::anyhow!("boundary/tree: {e}"));
    eval(&format!("!ys-0
{PRELUDE}{TREE_GAME}{DRIVER}
=>: nil
"))?;
    eval("!ys-0
=>: engine-set-state(bench-tree-state())
")?;
    floor_samples(&|s| ys.eval(s), 10, floor)?;
    let mut input = json!({});
    gay_render::host_input::fill_input(&mut input, 1.0 / 60.0, 0);
    let ysc_input = gay_ys_host::gay_ys::value::from_json(&input);
    let mut ticks = Vec::new();
    for i in 0..o.warmup + o.ticks.min(60) {
        let t = Instant::now();
        drop(ys.ysc().call_values("engine-tick", std::slice::from_ref(&ysc_input)).map_err(|e| anyhow::anyhow!("boundary/tree: {e}"))?);
        if i >= o.warmup {
            ticks.push(ms_since(t));
        }
    }
    Ok(median(&mut ticks))
}

/// The particle cases: one `{particles ...}` command a frame, worked out
/// (crates/gay-particles) and drawn into batches (crates/gay-render/src/draw/), no GPU. About
/// `rate` x 1 s live particles, as circles or as rotated sprites with noise.
/// The big ones show how far the CPU path stretches (VFX on the GPU, plan
/// item P1).
const PARTICLES: [(&str, f64, bool); 4] = [
    ("particles/circles-2000", 2000.0, false),
    ("particles/sprites-5000", 5000.0, true),
    ("particles/circles-50k", 50_000.0, false),
    ("particles/sprites-100k", 100_000.0, true),
];

/// Where a particle case's time goes on the CPU path, each a case of its
/// own under the case's name: `maths` works the particles out
/// (`gay_particles::particles`), `commands` turns them into draw commands
/// (JSON values), `batch` reads those back into vertices (`Builder`). Their
/// sum is about the case's own number, which times the three together as a
/// game's frame runs them. `gpu` is what the CPU does for the same frame when
/// the GPU works the particles out (crates/gay-render/src/particles_gpu.rs): the plan and the
/// program, whatever the particle count.
const PARTICLE_STAGES: [&str; 4] = ["maths", "commands", "batch", "gpu"];

/// Cases printed but never failed: the stage splits (a stage under a
/// millisecond is mostly noise) and the 50k/100k probes, which are bound by
/// memory more than the floor is, so they drift 15-25% between cloud boxes.
/// They are there to read, for the GPU particle work.
fn informational(name: &str) -> bool {
    PARTICLES.iter().any(|&(case, rate, _)| name.strip_prefix(case).is_some_and(|r| r.starts_with('/') || (r.is_empty() && rate > 10_000.0)))
}

/// What one particle case measured: the whole, then each of PARTICLE_STAGES.
struct ParticleTimes {
    total: f64,
    stages: [f64; 4],
}

fn particle_probe(rate: f64, sprites: bool) -> gay_particles::Library {
    let output = if sprites { json!([{"sprite": {"image": "spark", "blend": "add", "facing": "velocity"}}]) } else { json!([{"shape": "circle"}]) };
    let mut lib = gay_particles::Library::new();
    lib.set(&json!({"probe": {
        "spawn": [{"rate": rate}],
        "init": [{"position": {"circle": 20}}, {"velocity": {"speed": [30, 90]}}, {"life": [0.8, 1.2]}, {"size": 6}, {"spin": [-2, 2]}],
        "update": [{"gravity": 40}, {"drag": 0.5}, {"noise": {"strength": 6, "freq": 2}}, {"size-over-life": [1, 0.2]}, {"color-over-life": ["#fff3b0", "#ff9a3d", "#40101000"]}],
        "output": output}}));
    lib
}

fn run_particles(rate: f64, sprites: bool, o: &Opts, floor: &mut Vec<f64>) -> Result<ParticleTimes> {
    struct Probe(gay_particles::Library);
    impl gay_render::draw::Textures for Probe {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            Some((2, 16.0, 16.0))
        }
        fn particles(&mut self, cmd: &Value) -> std::result::Result<Vec<Value>, String> {
            self.0.expand(cmd, 1.0)
        }
    }
    let mut probe = Probe(particle_probe(rate, sprites));
    let ys = Ys::open()?;
    floor_samples(&|s| ys.eval(s), 10, floor)?;
    // A 100k frame takes a while: fewer ticks keep a run short.
    let ticks = if rate > 10_000.0 { o.ticks.min(20) } else { o.ticks.min(60) };
    let warmup = if rate > 10_000.0 { o.warmup.min(3) } else { o.warmup };
    let (mut total, mut stages) = (Vec::new(), [Vec::new(), Vec::new(), Vec::new(), Vec::new()]);
    for i in 0..warmup + ticks {
        let cmd = json!({"particles": "probe", "t": 5.0 + i as f64 / 60.0, "seed": 1, "x": 200, "y": 200});
        let t = Instant::now();
        let mut b = gay_render::draw::Builder::new(&mut probe);
        b.command(&cmd).map_err(anyhow::Error::msg)?;
        std::hint::black_box(&b.batches);
        drop(b);
        let whole = ms_since(t);
        // The same frame again, a stage at a time.
        let t = Instant::now();
        let sys = probe.0.system_for(&cmd).map_err(anyhow::Error::msg)?;
        let inst = gay_particles::instance(&cmd).map_err(anyhow::Error::msg)?;
        let ps = std::hint::black_box(gay_particles::particles(&sys, &inst, 1.0));
        let maths = ms_since(t);
        let t = Instant::now();
        let cmds = std::hint::black_box(gay_particles::commands(&sys, &ps));
        let commands = ms_since(t);
        let t = Instant::now();
        let mut b = gay_render::draw::Builder::new(&mut probe);
        for c in &cmds {
            b.command(c).map_err(anyhow::Error::msg)?;
        }
        std::hint::black_box(&b.batches);
        drop(b);
        let batch = ms_since(t);
        // The GPU path's CPU side: a plan and one program per output.
        let t = Instant::now();
        let runs = gay_particles::gpu::plan(&sys, &inst).map_err(anyhow::Error::msg)?;
        for o in 0..sys.outputs.len() {
            let uvs = [[0.0, 0.0, 1.0, 1.0]];
            std::hint::black_box(gay_particles::gpu::program(&sys, &runs, &inst, 1.0, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], o, &uvs).map_err(anyhow::Error::msg)?);
        }
        let gpu = ms_since(t);
        if i >= warmup {
            total.push(whole);
            for (v, x) in stages.iter_mut().zip([maths, commands, batch, gpu]) {
                v.push(x);
            }
        }
    }
    Ok(ParticleTimes { total: median(&mut total), stages: stages.map(|mut v| median(&mut v)) })
}

/// The game folders (folders with a main.ys) under `root`, sorted; `root`
/// itself when it is a game folder.
fn game_dirs(root: &Path) -> Result<Vec<PathBuf>> {
    if root.join("main.ys").is_file() {
        return Ok(vec![root.to_path_buf()]);
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .with_context(|| format!("reading {}", root.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("main.ys").is_file())
        .collect();
    dirs.sort();
    Ok(dirs)
}

const BOUNDARY: [(&str, usize, bool); 2] = [("boundary/state-1000", 1000, false), ("boundary/view-1000", 1000, true)];
const TREE_CASE: &str = "boundary/tree-1000";

fn wanted(o: &Opts, name: &str) -> bool {
    o.only.is_empty() || o.only.iter().any(|f| name.contains(f.as_str()))
}

/// Measure every selected case `runs` times. Runs are interleaved (all cases
/// once, then all again) so a slow patch on the machine spreads over cases.
fn measure(o: &Opts, names: &[String], dirs: &BTreeMap<String, PathBuf>, floor: &mut Vec<f64>) -> Result<BTreeMap<String, Measured>> {
    let mut out: BTreeMap<String, Measured> = BTreeMap::new();
    for run in 0..o.runs {
        eprintln!("run {}/{}", run + 1, o.runs);
        for (name, dir) in dirs {
            let (tick, load) = (format!("{name}/tick"), format!("{name}/load"));
            if !names.contains(&tick) && !names.contains(&load) {
                continue;
            }
            let (l, t) = run_game(dir, o, floor).with_context(|| format!("benchmarking {}", dir.display()))?;
            out.entry(load).or_default().runs.push(l);
            out.entry(tick).or_default().runs.push(t);
        }
        for (name, n, view) in BOUNDARY {
            if names.iter().any(|x| x == name) {
                out.entry(name.to_string()).or_default().runs.push(run_boundary(n, view, o, floor)?);
            }
        }
        if names.iter().any(|x| x == TREE_CASE) {
            out.entry(TREE_CASE.to_string()).or_default().runs.push(run_tree(o, floor)?);
        }
        for (name, rate, sprites) in PARTICLES {
            if names.iter().any(|x| x == name || x.strip_prefix(name).is_some_and(|r| r.starts_with('/'))) {
                let m = run_particles(rate, sprites, o, floor)?;
                let all = std::iter::once((name.to_string(), m.total)).chain(PARTICLE_STAGES.iter().zip(m.stages).map(|(s, ms)| (format!("{name}/{s}"), ms)));
                for (case, ms) in all.filter(|(case, _)| names.contains(case)) {
                    out.entry(case).or_default().runs.push(ms);
                }
            }
        }
    }
    out.retain(|k, _| names.contains(k));
    Ok(out)
}

//------------------------------------------------------------- GPU time

/// Frames drawn per run for `--gpu` (drawing is slow on a software GPU).
const GPU_FRAMES: u64 = 60;

/// `--gpu`: draw each selected game's frames headlessly as it plays its
/// input and report the median GPU ms per frame (timestamp queries). The
/// numbers depend on the GPU far more than tick times depend on the CPU, and
/// no floor scales them, so they are shown and never compared or saved.
fn gpu_table(o: &Opts, names: &[String], dirs: &BTreeMap<String, PathBuf>) -> Result<()> {
    let mut rows = Vec::new();
    for (name, dir) in dirs {
        if !names.iter().any(|n| n.starts_with(&format!("{name}/"))) {
            continue;
        }
        let mut runs = Vec::new();
        for _ in 0..o.runs {
            let input = ["bench.jsonl", "demo.jsonl"].iter().map(|f| dir.join(f)).find(|p| p.is_file());
            let mut h = crate::Headless::for_bench(dir, input).with_context(|| format!("drawing {}", dir.display()))?;
            if !h.gpu.gpu_timing() {
                println!("gpu: not timed (this GPU or driver has no timestamp queries)");
                return Ok(());
            }
            let mut frames = Vec::new();
            for i in 0..o.warmup + GPU_FRAMES.min(o.ticks) {
                h.step();
                h.render()?;
                if let Some((ms, n)) = h.gpu.gpu_time_take(true)
                    && i >= o.warmup
                    && n > 0
                {
                    frames.push(ms / n as f64);
                }
            }
            if !frames.is_empty() {
                runs.push(median(&mut frames));
            }
        }
        if !runs.is_empty() {
            rows.push((name.clone(), median(&mut runs)));
        }
    }
    println!();
    println!("{:<22} {:>12}", "gpu (not compared)", "ms per frame");
    for (name, ms) in &rows {
        println!("{:<22} {:>12.3}", format!("{name}/gpu"), ms);
    }
    Ok(())
}

//------------------------------------------------------------- comparison

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Ok,
    Slower,
    Faster,
    New,
}

/// Compare a measured value against the baseline's. `change` is the
/// fractional difference (0.3 = 30% slower).
pub fn verdict(now: f64, base: Option<f64>, tolerance: f64) -> (Verdict, Option<f64>) {
    match base {
        Some(b) if b > 0.0 => {
            let change = now / b - 1.0;
            let v = if change > tolerance {
                Verdict::Slower
            } else if change < -tolerance {
                Verdict::Faster
            } else {
                Verdict::Ok
            };
            (v, Some(change))
        }
        _ => (Verdict::New, None),
    }
}

/// The value a baseline entry is compared on.
fn base_value(base: &Value, name: &str, absolute: bool) -> Option<f64> {
    base.get("cases")?.get(name)?.get(if absolute { "ms" } else { "x_floor" })?.as_f64()
}

fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}

/// Put `again`'s numbers in `base` where they are the slower ones.
fn keep_slower(base: &mut Value, again: &Value) {
    let (Some(cases), Some(new)) = (base.get_mut("cases").and_then(Value::as_object_mut), again.get("cases").and_then(Value::as_object)) else { return };
    for (name, case) in new {
        for key in ["ms", "x_floor"] {
            if let (Some(old), Some(n)) = (cases.get_mut(name).and_then(|c| c.get_mut(key)), case.get(key))
                && n.as_f64() > old.as_f64()
            {
                *old = n.clone();
            }
        }
    }
}

/// The baseline file; no cases when it isn't there.
fn read_baseline(o: &Opts) -> Result<Value> {
    match std::fs::read_to_string(&o.baseline) {
        Ok(s) => gay_formats::load::trusted_json(&s).with_context(|| format!("parsing {}", o.baseline.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !o.update {
                eprintln!("no baseline at {}: nothing is compared (--against ENGINE compares with another engine, --update writes the file)", o.baseline.display());
            }
            Ok(json!({}))
        }
        Err(e) => bail!("reading {}: {e}", o.baseline.display()),
    }
}

/// `--against`: the other engine's own `bench --update`, a game at a time, so a
/// game that needs what that engine doesn't have only leaves its cases without
/// a baseline.
fn measure_other(engine: &Path, o: &Opts, names: &[String], dirs: &BTreeMap<String, PathBuf>) -> Result<Value> {
    let file = std::env::temp_dir().join(format!("gay-bench-{}.json", std::process::id()));
    let games = dirs.keys().map(|g| format!("{g}/")).filter(|g| names.iter().any(|n| n.starts_with(g.as_str())));
    let own = names.iter().filter(|n| !dirs.keys().any(|g| n.starts_with(&format!("{g}/")))).cloned().collect::<Vec<_>>().join(",");
    for only in games.chain((!own.is_empty()).then_some(own)) {
        eprintln!("{}: {}", engine.display(), only.trim_end_matches('/'));
        let out = std::process::Command::new(engine)
            .args(["bench", "--update", "--baseline"])
            .arg(&file)
            .arg("--games")
            .arg(&o.games)
            .args(["--only", &only, "--runs", &o.runs.to_string(), "--ticks", &o.ticks.to_string(), "--warmup", &o.warmup.to_string()])
            .output()
            .with_context(|| format!("running {}", engine.display()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            eprintln!("  not measured: {}", err.lines().rfind(|l| l.starts_with("Error")).or(err.lines().last()).unwrap_or("it ended without a word"));
        }
    }
    let text = std::fs::read_to_string(&file).with_context(|| format!("{} measured nothing", engine.display()))?;
    let _ = std::fs::remove_file(&file);
    gay_formats::load::trusted_json(&text).with_context(|| format!("parsing the numbers of {}", engine.display()))
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let args: Vec<String> = args.collect();
    if args.iter().any(|a| a == "--rollback") {
        return rollback(args.into_iter().filter(|a| a != "--rollback"));
    }
    let o = parse(args.into_iter())?;
    if o.input.is_some() {
        bail!("--input needs --rollback\n{USAGE}");
    }
    let dirs: BTreeMap<String, PathBuf> = game_dirs(&o.games)?
        .into_iter()
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p)))
        .collect();
    let mut names: Vec<String> = dirs.keys().flat_map(|g| [format!("{g}/load"), format!("{g}/tick")]).collect();
    names.extend(BOUNDARY.iter().map(|b| b.0.to_string()));
    names.push(TREE_CASE.to_string());
    names.extend(PARTICLES.iter().flat_map(|b| std::iter::once(b.0.to_string()).chain(PARTICLE_STAGES.iter().map(|s| format!("{}/{s}", b.0)))));
    names.retain(|n| wanted(&o, n));
    if names.is_empty() {
        bail!("no case matches --only {}", o.only.join(","));
    }
    for (g, d) in &dirs {
        if names.iter().any(|n| n.starts_with(&format!("{g}/"))) {
            let (_, rec) = recording(d, None)?;
            eprintln!("{g}: {}", rec.map(|r| format!("input from {r}")).unwrap_or_else(|| "idle input".into()));
        }
    }

    let mut base = match &o.against {
        Some(engine) => measure_other(engine, &o, &names, &dirs)?,
        None => read_baseline(&o)?,
    };

    let mut floor = Vec::new();
    let mut measured = measure(&o, &names, &dirs, &mut floor)?;
    let mut floor_ms = median(&mut floor.clone());

    // A case that looks slower is measured again; the faster of the two
    // medians counts, so one noisy stretch does not fail the run.
    let value = |m: &Measured, floor_ms: f64| if o.absolute { m.ms() } else { m.ms() / floor_ms };
    if !o.update {
        let suspects: Vec<String> = measured
            .iter()
            .filter(|(n, _)| !informational(n))
            .filter(|(n, m)| verdict(value(m, floor_ms), base_value(&base, n, o.absolute), o.tolerance).0 == Verdict::Slower)
            .map(|(n, _)| n.clone())
            .collect();
        if !suspects.is_empty() {
            eprintln!("measuring again: {}", suspects.join(", "));
            let mut floor2 = Vec::new();
            // The other engine again too: the machine may have been quicker for its turn.
            if let Some(engine) = &o.against {
                keep_slower(&mut base, &measure_other(engine, &o, &suspects, &dirs)?);
            }
            let again = measure(&o, &suspects, &dirs, &mut floor2)?;
            floor.extend(floor2);
            floor_ms = median(&mut floor.clone());
            for (n, m2) in again {
                let m = measured.get_mut(&n).unwrap();
                if m2.ms() < m.ms() {
                    *m = m2;
                }
            }
        }
    }

    let unit = if o.absolute { "ms" } else { "x floor" };
    println!("runtime {}; floor (one trivial eval): {floor_ms:.3} ms", gay_core::ys::runtime_id());
    println!("{:<32} {:>9} {:>9} {:>9} {:>8}", "case", "ms", "x floor", "baseline", "change");
    let mut slower = Vec::new();
    for (name, m) in &measured {
        let ms = m.ms();
        let now = value(m, floor_ms);
        let b = base_value(&base, name, o.absolute);
        let (v, change) = verdict(now, b, o.tolerance);
        let note = match v {
            _ if informational(name) && b.is_some() => "info",
            Verdict::Ok => "",
            Verdict::Slower => "SLOWER",
            Verdict::Faster => "faster",
            Verdict::New => "new",
        };
        if v == Verdict::Slower && !informational(name) {
            slower.push(name.clone());
        }
        println!(
            "{:<32} {:>9.2} {:>9.2} {:>9} {:>8} {note}",
            name,
            ms,
            ms / floor_ms,
            b.map(|b| format!("{b:.2}")).unwrap_or_else(|| "-".into()),
            change.map(|c| format!("{:+.0}%", c * 100.0)).unwrap_or_default(),
        );
    }
    println!("compared on {unit}, tolerance {:.0}%", o.tolerance * 100.0);
    if o.gpu {
        gpu_table(&o, &names, &dirs)?;
    }

    if o.update {
        let mut cases = base.get("cases").and_then(Value::as_object).cloned().unwrap_or_default();
        for (name, m) in &measured {
            let ms = m.ms();
            cases.insert(name.clone(), json!({"ms": round(ms, 3), "x_floor": round(ms / floor_ms, 3)}));
        }
        let mut out = Map::new();
        out.insert(
            "about".into(),
            json!("Written by `gay bench --update` (just perf --update). x_floor is the case's median time divided by one trivial eval (=>: 1) on the same machine and runtime; that is what the check compares. See docs/performance.md."),
        );
        out.insert(
            "machine".into(),
            json!({
                "floor_ms": round(floor_ms, 3),
                "os": format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
                "runtime": gay_core::ys::runtime_id(),
                "runs": o.runs, "ticks": o.ticks, "warmup": o.warmup,
            }),
        );
        out.insert("cases".into(), Value::Object(cases));
        if let Some(parent) = o.baseline.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&o.baseline, serde_json::to_string_pretty(&Value::Object(out))? + "\n")?;
        println!("wrote {}", o.baseline.display());
        return Ok(());
    }
    if !slower.is_empty() {
        eprintln!(
            "performance regression: {} (more than {:.0}% slower than {})",
            slower.join(", "),
            o.tolerance * 100.0,
            o.against.as_ref().unwrap_or(&o.baseline).display()
        );
        std::process::exit(1);
    }
    if base.get("cases").is_some() {
        println!("no regressions");
    }
    Ok(())
}

//--------------------------------------------------------------- rollback

/// Ticks rolled back in `bench --rollback`'s cycle: the default prediction
/// window (docs/multiplayer.md, "Rollback").
const WINDOW: usize = 8;

/// What rollback costs a game, in median milliseconds.
struct RollbackCost {
    /// A tick as now: update with view.
    update: f64,
    /// A tick without view (Game::advance).
    advance: f64,
    /// Keeping a frame (Game::snap), of which copying the physics world:
    snap: f64,
    physics_copy: f64,
    /// Going back to a frame (Game::load).
    load: f64,
    /// Drawing the state once (Game::render).
    render: f64,
    /// A whole rollback of WINDOW ticks: load, then WINDOW x (advance + snap), then render.
    rollback: f64,
}

/// `gay bench --rollback`: for each game, what the pieces of a
/// rollback cost. Not compared against a baseline; it prints a table.
fn rollback(args: impl Iterator<Item = String>) -> Result<()> {
    let o = parse(args)?;
    let dirs = game_dirs(&o.games)?;
    if dirs.is_empty() {
        bail!("no game folders (with a main.ys) in {}", o.games.display());
    }
    println!("ms per tick, median of {} runs x {} ticks; rollback = load + {WINDOW} x (advance + snap) + render", o.runs, o.ticks);
    println!("| game | update (with view) | advance (no view) | snap | of it physics copy | load | render | rollback of {WINDOW} |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|");
    for dir in dirs {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !wanted(&o, &name) {
            continue;
        }
        if o.input.is_none() && recording(&dir, None).map_or(false, |(_, from)| from.is_none()) {
            eprintln!("{name}: no bench.jsonl or demo.jsonl (and no --input): timing empty input, which is only the title screen for a game with one");
        }
        let mut runs = Vec::new();
        for _ in 0..o.runs {
            match rollback_game(&dir, &o) {
                Ok(c) => runs.push(c),
                Err(e) => {
                    eprintln!("{name}: {e:#}");
                    break;
                }
            }
        }
        if runs.is_empty() {
            continue;
        }
        let m = |f: fn(&RollbackCost) -> f64| round(median(&mut runs.iter().map(f).collect::<Vec<_>>()), 3);
        println!(
            "| {name} | {} | {} | {} | {} | {} | {} | {} |",
            m(|c| c.update),
            m(|c| c.advance),
            m(|c| c.snap),
            m(|c| c.physics_copy),
            m(|c| c.load),
            m(|c| c.render),
            m(|c| c.rollback)
        );
    }
    Ok(())
}

fn rollback_game(dir: &Path, o: &Opts) -> Result<RollbackCost> {
    let (Recording { seed, saves, net, inputs, .. }, _) = recording(dir, o.input.as_deref())?;
    let mut game = Game::open_net(dir, seed, saves, net)?;
    if let Some(e) = &game.error {
        bail!("{e}");
    }
    let dt = if game.config.tick_rate == 0 { 0.0 } else { 1.0 / game.config.tick_rate as f64 };
    let inputs: Vec<Value> = inputs.into_iter().collect();
    let input_at = |i: usize, tick: u64| {
        let mut input = inputs.get(i).cloned().unwrap_or_else(|| gay_core::input::Input::default().to_json(dt, tick));
        gay_render::host_input::fill_input(&mut input, dt, tick);
        input
    };
    let fail = |game: &Game| game.error.as_ref().map(|e| anyhow::anyhow!("tick {}: {e}", game.tick));
    let mut c = RollbackCost { update: 0.0, advance: 0.0, snap: 0.0, physics_copy: 0.0, load: 0.0, render: 0.0, rollback: 0.0 };
    let (mut update, mut advance, mut snap, mut copy, mut load, mut render, mut rollback) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let total = (o.warmup + o.ticks) as usize;
    // Warm up, and time update with its view as it runs today.
    for i in 0..total {
        let input = input_at(i, game.tick);
        let t = Instant::now();
        game.update(&input);
        if i >= o.warmup as usize {
            update.push(ms_since(t));
        }
        if let Some(e) = fail(&game) {
            return Err(e);
        }
    }
    // Then the rollback cycle: each tick keeps a frame and advances; every
    // WINDOW ticks it goes back WINDOW ticks and runs them again.
    let mut window: VecDeque<(u64, Value)> = VecDeque::new();
    for i in 0..total {
        let id = game.tick;
        let t = Instant::now();
        game.snap(id).map_err(|e| anyhow::anyhow!("snap: {e}"))?;
        let s = ms_since(t);
        let t = Instant::now();
        std::hint::black_box(game.physics.clone());
        let pc = ms_since(t);
        let input = input_at(total + i, game.tick);
        let t = Instant::now();
        game.advance(&input);
        let a = ms_since(t);
        if let Some(e) = fail(&game) {
            return Err(e);
        }
        window.push_back((id, input));
        if window.len() > WINDOW {
            let (old, _) = window.pop_front().expect("not empty");
            game.drop_frames(&[old]);
        }
        let t = Instant::now();
        game.render();
        let r = ms_since(t);
        if i >= o.warmup as usize {
            snap.push(s);
            copy.push(pc);
            advance.push(a);
            render.push(r);
        }
        if window.len() == WINDOW && i % WINDOW == WINDOW - 1 {
            let began = Instant::now();
            let first = window[0].0;
            let t = Instant::now();
            game.load(first).map_err(|e| anyhow::anyhow!("load: {e}"))?;
            let l = ms_since(t);
            for (id, input) in window.iter() {
                game.snap(*id).map_err(|e| anyhow::anyhow!("snap: {e}"))?;
                game.advance(input);
            }
            game.render();
            if let Some(e) = fail(&game) {
                return Err(e);
            }
            if i >= o.warmup as usize {
                load.push(l);
                rollback.push(ms_since(began));
            }
        }
    }
    c.update = median(&mut update);
    c.advance = median(&mut advance);
    c.snap = median(&mut snap);
    c.physics_copy = median(&mut copy);
    c.load = median(&mut load);
    c.render = median(&mut render);
    c.rollback = median(&mut rollback);
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts() {
        assert_eq!(verdict(1.2, Some(1.0), 0.25).0, Verdict::Ok);
        assert_eq!(verdict(1.3, Some(1.0), 0.25).0, Verdict::Slower);
        assert_eq!(verdict(0.7, Some(1.0), 0.25).0, Verdict::Faster);
        assert_eq!(verdict(0.8, Some(1.0), 0.25).0, Verdict::Ok);
        assert_eq!(verdict(1.0, None, 0.25).0, Verdict::New);
        let (_, c) = verdict(1.5, Some(1.0), 0.25);
        assert!((c.unwrap() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn informational_cases() {
        assert!(!informational("particles/circles-2000") && !informational("particles/sprites-5000"));
        assert!(informational("particles/circles-2000/batch") && informational("particles/sprites-100k"));
        assert!(informational("particles/circles-50k/maths") && !informational("pong/tick"));
    }

    #[test]
    fn a_second_look_at_the_other_engine_keeps_the_slower_numbers() {
        let mut base = json!({"cases": {"a/tick": {"ms": 1.0, "x_floor": 10.0}, "b/tick": {"ms": 1.0, "x_floor": 10.0}}});
        keep_slower(&mut base, &json!({"cases": {"a/tick": {"ms": 2.0, "x_floor": 9.0}, "c/tick": {"ms": 1.0, "x_floor": 1.0}}}));
        assert_eq!(base, json!({"cases": {"a/tick": {"ms": 2.0, "x_floor": 10.0}, "b/tick": {"ms": 1.0, "x_floor": 10.0}}}));
    }

    #[test]
    fn medians() {
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), 2.5);
        assert!(median(&mut []).is_nan());
    }

    #[test]
    fn options() {
        let o = parse(["--tolerance", "30%", "--only", "pong, boundary", "--update"].map(String::from).into_iter()).unwrap();
        assert!((o.tolerance - 0.3).abs() < 1e-9);
        assert_eq!(o.only, ["pong", "boundary"]);
        assert!(o.update);
        assert!(wanted(&o, "pong/tick") && wanted(&o, "boundary/view-1000") && !wanted(&o, "snake/tick"));
        assert_eq!(parse(["--against", "old/gay"].map(String::from).into_iter()).unwrap().against, Some("old/gay".into()));
        assert!(parse(["--against", "old/gay", "--update"].map(String::from).into_iter()).is_err());
        assert!(parse(["--runs", "0"].map(String::from).into_iter()).is_err());
    }

    #[test]
    fn a_game_folder_or_a_folder_of_games() {
        let root = std::env::temp_dir().join(format!("bench-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for g in ["a", "b"] {
            std::fs::create_dir_all(root.join(g)).unwrap();
            std::fs::write(root.join(g).join("main.ys"), "").unwrap();
        }
        assert_eq!(game_dirs(&root).unwrap(), [root.join("a"), root.join("b")]);
        assert_eq!(game_dirs(&root.join("a")).unwrap(), [root.join("a")]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
