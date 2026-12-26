//! `gay mutate <game-dir>`: change the game's code in one place at a time and see whether its
//! tests notice.
//!
//! The changes come from gay_ys_host::probe: turned conditions and state writes that do nothing.
//! First every test file runs once on a game whose places are marked, which says what each file
//! reaches. Then each reached change gets a run of the files that reach it, until one fails. What
//! no test notices is played on recordings and random input next to the unchanged game: a change
//! that plays differently is a hole in the tests worth more than one that looks the same.

use super::fuzz::{key_pool, quits, Maker, Rng, Run};
use anyhow::{bail, Context, Result};
use gay_devtools::testrun::{run_file_counting, test_files, FILE_LIMIT_MS};
use gay_formats::notes;
use gay_ys_host::probe::{arm, take_changes, take_reached, Change, Plan};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: gay mutate <game-dir> [--only FILE] [--input FILE]... [--time SECONDS] [--jobs N] [--json]";

/// How many random runs the changes no test noticed are played on, and their length in updates.
const RANDOM_RUNS: u64 = 3;
const RANDOM_UPDATES: usize = 600;
/// A random run of a game with slow updates is cut after this long (seconds).
const RANDOM_TIME: f64 = 2.0;
/// The state and the picture are compared every this many updates, and after the last.
const COMPARE_EVERY: usize = 20;
/// An update of a changed game that runs longer than this (ms) counts as one that stopped.
const STEP_LIMIT: f64 = 1000.0;

struct Opts {
    dir: PathBuf,
    only: Option<String>,
    inputs: Vec<PathBuf>,
    time: f64,
    jobs: usize,
    json: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Opts> {
    let jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut o = Opts { dir: PathBuf::new(), only: None, inputs: Vec::new(), time: 600.0, jobs, json: false };
    let mut dir = None;
    let mut args = args;
    while let Some(a) = args.next() {
        let mut val = || args.next().with_context(|| format!("{a} needs a value\n{USAGE}"));
        match a.as_str() {
            "--only" => o.only = Some(val()?),
            "--input" => o.inputs.push(val()?.into()),
            "--time" => o.time = val()?.parse().context("--time wants seconds")?,
            "--jobs" => o.jobs = val()?.parse().context("--jobs wants a number")?,
            "--json" => o.json = true,
            "--help" | "-h" => bail!("{USAGE}"),
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n{USAGE}"),
            _ if dir.is_none() => dir = Some(PathBuf::from(&a)),
            other => bail!("unexpected argument {other}\n{USAGE}"),
        }
    }
    o.dir = dir.with_context(|| format!("gay mutate needs a game folder\n{USAGE}"))?;
    anyhow::ensure!(o.time > 0.0 && o.time.is_finite(), "--time must be above 0");
    anyhow::ensure!(o.jobs > 0, "--jobs must be above 0");
    Ok(o)
}

//--------------------------------------------------------------------- the changes and the tests

/// A change in one of the game's own files.
struct Place {
    /// Its number for [`Plan::Make`].
    id: usize,
    file: String,
    line: usize,
    change: Change,
    /// The test files that reach it (numbers into `Tests::files`), the quickest first.
    tests: Vec<usize>,
}

struct Tests {
    files: Vec<PathBuf>,
    /// How long each file took on the marked game, in ms.
    took: Vec<f64>,
}

impl Tests {
    /// The time FILE gets on a changed game, in ms: a change can make a loop endless.
    fn limit(&self, file: usize) -> f64 {
        (self.took[file] * 5.0 + 5000.0).min(FILE_LIMIT_MS)
    }
}

/// Run `work(0..n)` on `jobs` threads that print nothing, and give the results in order.
/// `work` returns None for what it had no time for.
fn spread<T: Send>(jobs: usize, n: usize, work: impl Fn(usize) -> Option<T> + Sync) -> Vec<Option<T>> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new((0..n).map(|_| None).collect::<Vec<_>>());
    std::thread::scope(|s| {
        for _ in 0..jobs.min(n) {
            s.spawn(|| {
                notes::hush();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        return;
                    }
                    let r = work(i);
                    out.lock().unwrap()[i] = r;
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// Run every test file on the marked game: the places in main.ys and src/, with the files that
/// reach each. The tests must pass as they are.
fn survey(o: &Opts) -> Result<(Vec<Place>, Tests)> {
    let files = test_files(&o.dir, None)?;
    anyhow::ensure!(!files.is_empty(), "no tests/*.ys files in {}", o.dir.display());
    let ran = spread(o.jobs, files.len(), |i| {
        let began = Instant::now();
        arm(Plan::MarkChanges);
        let r = run_file_counting(&o.dir, &files[i], FILE_LIMIT_MS * 3.0, None);
        Some((r, take_changes(), take_reached(), began.elapsed().as_secs_f64() * 1000.0))
    });
    let mut found = Vec::new();
    let mut tests = Tests { files, took: Vec::new() };
    let mut reach: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, r) in ran.into_iter().flatten().enumerate() {
        let (result, changes, reached, took) = r;
        let result = result?;
        if let Some(why) = result.failures.first() {
            bail!("{} fails without any change, so the tests can't tell what a change does:\n{why}", result.name);
        }
        tests.took.push(took);
        found = changes;
        for id in reached {
            reach.entry(id).or_default().push(i);
        }
    }
    let game = gay_core::game::Game::open(&o.dir, 1, gay_core::save::Saves::default())?;
    let mut places = Vec::new();
    for (id, change) in found.into_iter().enumerate() {
        let (file, line) = match game.source_place(i64::from(change.line)) {
            Some((f, l)) if !f.starts_with("plugins/") => (f.to_string(), l as usize),
            // The engine's own code around the game's, and plugins, which have tests of their own.
            _ => continue,
        };
        if o.only.as_ref().is_some_and(|only| !file.contains(only.as_str())) {
            continue;
        }
        let mut by = reach.remove(&id).unwrap_or_default();
        by.sort_by(|a, b| tests.took[*a].total_cmp(&tests.took[*b]));
        places.push(Place { id, file, line, change, tests: by });
    }
    Ok((places, tests))
}

/// Does a test notice the change? A game that no longer loads, a panic and a run that never
/// ends are noticed too.
fn noticed(o: &Opts, p: &Place, tests: &Tests) -> bool {
    p.tests.iter().any(|&t| {
        arm(Plan::Make(p.id));
        let ran = catch_unwind(AssertUnwindSafe(|| run_file_counting(&o.dir, &tests.files[t], tests.limit(t), None)));
        !matches!(ran, Ok(Ok(r)) if r.failures.is_empty())
    })
}

//--------------------------------------------------------------------- playing the changes

/// Inputs to play, and what the unchanged game looked like on the way.
struct Track {
    seed: u64,
    slots: Map<String, Value>,
    inputs: Vec<Value>,
    looks: Vec<Look>,
}

/// The state and the picture after an update, hashed.
#[derive(Clone, PartialEq)]
struct Look {
    update: usize,
    state: u64,
    view: u64,
}

/// How a change that no test notices shows in play, the worst first.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Shows {
    Stops { update: usize },
    State { update: usize },
    Picture { update: usize },
    Nothing,
    /// The time was up before it was played.
    Unplayed,
}

fn hash(v: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn look(run: &mut Run, update: usize) -> Look {
    let state = hash(&run.game.state().to_string());
    Look { update, state, view: hash(&Value::Array(run.game.view.to_json()).to_string()) }
}

/// Play INPUTS, giving `see` each look at the game until it says stop. Err is the update the
/// game stopped at.
fn play(o: &Opts, seed: u64, slots: &Map<String, Value>, inputs: &[Value], mut see: impl FnMut(Look) -> bool) -> std::result::Result<(), usize> {
    let mut at = 0;
    let played = catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut run) = Run::open_dir(&o.dir, seed, STEP_LIMIT, slots) else { return Err(0) };
        for (i, input) in inputs.iter().enumerate() {
            at = i + 1;
            let (_, fx) = run.step(input.clone());
            if run.game.error.is_some() {
                return Err(at);
            }
            let last = quits(&fx) || at == inputs.len();
            if (last || at % COMPARE_EVERY == 0) && !see(look(&mut run, at)) || last {
                break;
            }
        }
        Ok(())
    }));
    played.unwrap_or(Err(at))
}

/// What the changes are played on: the recordings given, and random input.
fn tracks(o: &Opts) -> Result<Vec<Track>> {
    let mut out = Vec::new();
    for path in &o.inputs {
        let r = crate::read_recording(path)?;
        if !r.net.is_null() {
            bail!("{}: this is an online game's recording, which gay mutate does not play", path.display());
        }
        out.push(Track { seed: r.seed, slots: r.saves.slots, inputs: r.inputs.into_iter().collect(), looks: Vec::new() });
    }
    let run = Run::open_dir(&o.dir, 1, STEP_LIMIT, &Map::new())?;
    let turns = run.game.config.tick_rate == 0;
    for seed in 1..=RANDOM_RUNS {
        let (mut rng, mut maker) = (Rng(seed), Maker::new(key_pool(&run.game), run.size));
        let inputs = (0..RANDOM_UPDATES).map(|_| maker.next(&mut rng, turns)).collect();
        out.push(Track { seed, slots: Map::new(), inputs, looks: Vec::new() });
    }
    let looks = spread(o.jobs, out.len(), |i| {
        let t = &out[i];
        let go = |inputs: &[Value], time: f64| {
            let mut looks = Vec::new();
            let began = Instant::now();
            // The update the game stops at has no look, so it is not part of the track.
            let _ = play(o, t.seed, &t.slots, inputs, |l| {
                looks.push(l);
                began.elapsed().as_secs_f64() < time
            });
            looks
        };
        let mut looks = go(&t.inputs, if i < o.inputs.len() { f64::INFINITY } else { RANDOM_TIME });
        let again = go(&t.inputs[..looks.last().map_or(0, |l| l.update)], f64::INFINITY);
        // What differs between two runs of the same game says nothing about a change: the
        // track ends before it, and where the game itself stops.
        let same = looks.iter().zip(&again).take_while(|(a, b)| a == b).count();
        looks.truncate(same);
        Some(looks)
    });
    for (t, l) in out.iter_mut().zip(looks.into_iter().flatten()) {
        t.looks = l;
        t.inputs.truncate(t.looks.last().map_or(0, |l| l.update));
    }
    out.retain(|t| !t.looks.is_empty());
    Ok(out)
}

/// Play the change on every track beside what the unchanged game did.
fn shows(o: &Opts, p: &Place, tracks: &[Track]) -> Shows {
    let mut worst = Shows::Nothing;
    for t in tracks {
        let mut want = t.looks.iter();
        let mut now = Shows::Nothing;
        arm(Plan::Make(p.id));
        let end = play(o, t.seed, &t.slots, &t.inputs, |l| {
            // A game that quits early has no such look to compare with.
            match want.next() {
                Some(w) if w.state == l.state && w.view == l.view && w.update == l.update => true,
                Some(w) if w.state == l.state && w.update == l.update => {
                    now = now.clone().min(Shows::Picture { update: l.update });
                    true
                }
                _ => {
                    now = Shows::State { update: l.update };
                    false
                }
            }
        });
        if let Err(update) = end {
            now = Shows::Stops { update };
        } else if now == Shows::Nothing && want.next().is_some() {
            now = Shows::State { update: t.inputs.len() };
        }
        worst = worst.min(now);
        if matches!(worst, Shows::Stops { .. } | Shows::State { .. }) {
            break;
        }
    }
    worst
}

//--------------------------------------------------------------------- the report

impl Shows {
    fn name(&self) -> &'static str {
        match self {
            Shows::Stops { .. } => "stops",
            Shows::State { .. } => "state",
            Shows::Picture { .. } => "picture",
            Shows::Nothing => "nothing",
            Shows::Unplayed => "not-played",
        }
    }

    fn heading(&self) -> &'static str {
        match self {
            Shows::Stops { .. } => "the game stops with an error, and no test notices:",
            Shows::State { .. } => "the game plays differently, and no test notices:",
            Shows::Picture { .. } => "only the picture differs, and no test notices:",
            Shows::Nothing => "no test notices, and the played input shows no difference:",
            Shows::Unplayed => "no test notices, and there was no time to play it:",
        }
    }

    fn update(&self) -> Option<usize> {
        match self {
            Shows::Stops { update } | Shows::State { update } | Shows::Picture { update } => Some(*update),
            Shows::Nothing | Shows::Unplayed => None,
        }
    }
}

/// The source line a place is on, without its indent.
fn source_line(texts: &mut HashMap<String, Vec<String>>, dir: &Path, p: &Place) -> String {
    let lines = texts
        .entry(p.file.clone())
        .or_insert_with(|| std::fs::read_to_string(dir.join(&p.file)).unwrap_or_default().lines().map(str::to_string).collect());
    lines.get(p.line.saturating_sub(1)).map(|l| l.trim().to_string()).unwrap_or_default()
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let o = parse(args)?;
    gay_core::game::set_mode("test");
    // A changed game may panic the engine where the plain one can't: that is a result.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !notes::hushed() {
            hook(info);
        }
    }));
    let began = Instant::now();
    let name = std::fs::canonicalize(&o.dir).ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "game".to_string());
    let (places, tests) = survey(&o)?;
    let (mut reached, left): (Vec<Place>, Vec<Place>) = places.into_iter().partition(|p| !p.tests.is_empty());
    let all = reached.len() + left.len();
    if !o.json {
        println!("mutate {name}: {all} changes to make, {} of them where a test reaches", reached.len());
    }
    // In a mixed order, always the same, so that a run cut short has looked everywhere.
    let mut rng = Rng(1);
    for i in (1..reached.len()).rev() {
        reached.swap(i, rng.below(i as u64 + 1) as usize);
    }
    // The tests get most of the time, and playing what they missed the rest.
    let limit = Duration::from_secs_f64(o.time * 0.7);
    let results = spread(o.jobs, reached.len(), |i| (began.elapsed() < limit).then(|| noticed(&o, &reached[i], &tests)));
    let caught = results.iter().filter(|r| **r == Some(true)).count();
    let tried = results.iter().flatten().count();
    let missed: Vec<&Place> = reached.iter().zip(&results).filter(|(_, r)| **r == Some(false)).map(|(p, _)| p).collect();
    // Playing says which of them matter; a game that can't be played without a window has none.
    let tracks = if missed.is_empty() { Vec::new() } else { tracks(&o).unwrap_or_else(|e| { eprintln!("warn  the changes are not played: {e:#}"); Vec::new() }) };
    let played = spread(o.jobs, missed.len(), |i| (!tracks.is_empty() && began.elapsed().as_secs_f64() < o.time).then(|| shows(&o, missed[i], &tracks)));
    let mut missed: Vec<(Shows, &Place)> = played.into_iter().map(|s| s.unwrap_or(Shows::Unplayed)).zip(missed).collect();
    missed.sort_by(|(a, p), (b, q)| (rank(a), &p.file, p.line, p.id).cmp(&(rank(b), &q.file, q.line, q.id)));
    let mut unreached: BTreeMap<(&str, &str), (usize, usize)> = BTreeMap::new();
    for p in &left {
        let e = unreached.entry((&p.file, &p.change.function)).or_insert((p.line, 0));
        e.1 += 1;
    }
    let mut texts = HashMap::new();
    if o.json {
        for (s, p) in &missed {
            println!("{}", json!({"event": "missed", "file": p.file, "line": p.line, "col": p.change.col, "function": p.change.function, "change": p.change.what, "shows": s.name(), "update": s.update()}));
        }
        for ((file, function), (line, n)) in &unreached {
            println!("{}", json!({"event": "unreached", "file": file, "line": line, "function": function, "changes": n}));
        }
        println!("{}", json!({"event": "end", "changes": all, "reached": reached.len(), "tried": tried, "caught": caught, "missed": missed.len(), "seconds": began.elapsed().as_secs()}));
        return Ok(());
    }
    let mut last = usize::MAX;
    for (s, p) in &missed {
        if rank(s) != last {
            last = rank(s);
            println!("\n{}", s.heading());
        }
        let from = s.update().map(|u| format!(" (by update {u})")).unwrap_or_default();
        println!("  {}:{}:{}: {} in {}{from}", p.file, p.line, p.change.col, p.change.what, p.change.function);
        println!("      {}", source_line(&mut texts, &o.dir, p));
    }
    if !unreached.is_empty() {
        println!("\nno test reaches:");
        for ((file, function), (line, n)) in &unreached {
            println!("  {file}:{line}: {function} ({n} change{})", if *n == 1 { "" } else { "s" });
        }
    }
    let percent = (caught * 100).checked_div(tried).unwrap_or(100);
    println!("\nmutate {name}: {} s, the tests notice {caught} of {tried} changes ({percent}%)", began.elapsed().as_secs());
    if tried < reached.len() {
        println!("      --time {} ran out: {} changes were not tried", o.time, reached.len() - tried);
    }
    Ok(())
}

fn rank(s: &Shows) -> usize {
    match s {
        Shows::Stops { .. } => 0,
        Shows::State { .. } => 1,
        Shows::Picture { .. } => 2,
        Shows::Nothing => 3,
        Shows::Unplayed => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_noticed_missed_and_unreached_changes_apart() {
        let dir = std::env::temp_dir().join(format!("gay-mutate-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write(
            "main.ys",
            "!ys-0\ndefn config(): hash-map()\ndefn init(env): hash-map(\"n\" 0 \"m\" 0)\ndefn update(s in):\n  s =: assoc(s \"n\" (s.n + 1))\n  =>: assoc(s \"m\" (s.m + 2))\ndefn view(s):\n  =>: vector(hash-map(\"text\" if((s.n > 5) \"late\" \"early\") \"x\" 1 \"y\" 1))\ndefn lost(n): not(n)\n",
        );
        write("tests/a.ys", "!ys-0\ns =: test-step(hash-map(\"n\" 0 \"m\" 0) {})\nv =: view(s)\n=>: check(expect(\"n\" s.n 1))\n");
        let o = parse([dir.display().to_string()].into_iter()).unwrap();
        let (places, tests) = survey(&o).unwrap();
        let got: Vec<(usize, &str, usize)> = places.iter().map(|p| (p.line, p.change.what.as_str(), p.tests.len())).collect();
        assert_eq!(
            got,
            [(5, "assoc(..) does nothing", 1), (6, "assoc(..) does nothing", 1), (8, "> becomes <=", 1), (9, "not(..) goes", 0)]
        );
        assert_eq!(places[..3].iter().map(|p| noticed(&o, p, &tests)).collect::<Vec<_>>(), [true, false, false]);
        let tracks = tracks(&o).unwrap();
        assert_eq!(tracks.len(), RANDOM_RUNS as usize);
        assert_eq!(shows(&o, &places[1], &tracks), Shows::State { update: COMPARE_EVERY });
        assert_eq!(shows(&o, &places[2], &tracks), Shows::Picture { update: COMPARE_EVERY });
        write("tests/a.ys", "!ys-0\n=>: check(expect(\"n\" 1 2))\n");
        assert!(survey(&o).err().unwrap().to_string().contains("fails without any change"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
