//! The take: with `take: true` in config(), a run keeps every input since
//! the game started, and the `take` effect saves them as a recording
//! (`{"take" "save" "out" "user://bug.jsonl.gz"}`) or renders the last
//! seconds as a movie (`"movie"`): on a thread of its own, a second game
//! plays the inputs from the start and draws from there on (docs/takes.md).
//! The answers are part of a later input (`input.take`), so a replay of the
//! recording gets them too, without doing it again.
//!
//! A game that stops with an error can't ask, so the engine then leaves a
//! report in [`PENDING`], which the game finds when it runs next.

use super::*;
use gay_formats::load_archive::{gunzip_own, gzip, MAX_RECORDING};

/// The most updates a take holds: an hour at 60 a second.
const MAX_UPDATES: usize = 60 * 60 * 60;
/// The most memory it takes, packed (inputs that hold files and http
/// answers can be large).
const MAX_BYTES: usize = 256 << 20;
/// The most it may unpack to: what reads it stops there.
const MAX_PLAIN: usize = MAX_RECORDING as usize;
/// Input lines are packed when this many bytes of them wait.
const PACK_AT: usize = 64 << 10;

/// The seconds a movie shows unless `"last"` says otherwise, and at most.
const LAST: f64 = 30.0;
const MAX_LAST: f64 = 120.0;
/// Where a game that stopped with an error leaves its report.
const PENDING: &str = "user://reports/pending";

/// The inputs of a run, as a recording's lines: packed in parts, each a gzip
/// member, so saving joins them and stepping back drops the last ones.
struct Take {
    /// The recording's header line, packed.
    head: Vec<u8>,
    /// Packed lines, and how many of them.
    parts: Vec<(Vec<u8>, usize)>,
    /// The bytes of the header and every line, unpacked.
    plain_bytes: usize,
    packed_bytes: usize,
    packed_lines: usize,
    /// The lines since, and where each ends.
    plain: Vec<u8>,
    ends: Vec<usize>,
}

impl Take {
    fn new(head: &Value) -> Take {
        let head = format!("{head}\n");
        Take { head: gzip(head.as_bytes()), parts: Vec::new(), plain_bytes: head.len(), packed_bytes: 0, packed_lines: 0, plain: Vec::new(), ends: Vec::new() }
    }

    fn len(&self) -> usize {
        self.packed_lines + self.ends.len()
    }

    fn push(&mut self, input: &Value) {
        let before = self.plain.len();
        let _ = writeln!(self.plain, "{input}");
        self.plain_bytes += self.plain.len() - before;
        self.ends.push(self.plain.len());
        if self.plain.len() >= PACK_AT {
            let gz = gzip(&self.plain);
            self.packed_bytes += gz.len();
            self.packed_lines += self.ends.len();
            self.parts.push((gz, self.ends.len()));
            self.plain.clear();
            self.ends.clear();
        }
    }

    /// Keep only the first `n` inputs.
    fn truncate(&mut self, n: usize) {
        while self.packed_lines > n {
            let Some((gz, lines)) = self.parts.pop() else { break };
            self.packed_bytes -= gz.len();
            self.packed_lines -= lines;
            self.plain_bytes -= self.plain.len();
            self.plain = gunzip_own(&gz);
            self.ends = self.plain.iter().enumerate().filter(|(_, b)| **b == b'\n').map(|(i, _)| i + 1).collect();
        }
        self.ends.truncate(n - self.packed_lines);
        let end = self.ends.last().copied().unwrap_or(0);
        self.plain_bytes -= self.plain.len() - end;
        self.plain.truncate(end);
    }

    /// The inputs in pieces for [`inputs_of`], so a long run is never unpacked all at once.
    fn pieces(&self) -> Vec<Vec<u8>> {
        let rest = (!self.plain.is_empty()).then(|| gzip(&self.plain));
        self.parts.iter().map(|(gz, _)| gz.clone()).chain(rest).collect()
    }

    /// The whole recording, a `.jsonl.gz`.
    fn file(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        out.extend(self.parts.iter().flat_map(|(gz, _)| gz));
        if !self.plain.is_empty() {
            out.extend(gzip(&self.plain));
        }
        out
    }
}

/// A run's take, or why there is none, and the answers the next input gets.
pub(crate) struct TakeKeeper {
    take: Result<Take, String>,
    answers: serde_json::Map<String, Value>,
    movie: Option<Movie>,
}

/// A movie being rendered: the id it answers under, its progress, and the
/// progress the game was last told.
struct Movie {
    id: String,
    status: Arc<std::sync::Mutex<Value>>,
    told: Value,
}

impl TakeKeeper {
    /// For a game that just started from the save slots `saves`. `why_not`:
    /// this kind of run can't be replayed from its inputs alone.
    pub fn new(game: &Game, saves: &Value, why_not: Option<&str>) -> TakeKeeper {
        let take = match why_not {
            _ if !game.config.take => Err("wants run: {take: true} in config(), when the game starts".to_string()),
            Some(w) => Err(w.to_string()),
            None => Ok(Take::new(&recording_head(game, saves))),
        };
        TakeKeeper { take, answers: Default::default(), movie: None }
    }

    /// Nothing to keep or to answer: the game may tick without a JSON input.
    pub fn idle(&self) -> bool {
        self.take.is_err() && self.answers.is_empty() && self.movie.is_none()
    }

    /// Is an answer waiting for the next update?
    pub fn answered(&self) -> bool {
        !self.answers.is_empty()
    }

    /// The input of the update about to run: it gets the answers, and joins the take.
    pub fn input(&mut self, input: &mut Value) {
        if let Some(m) = &mut self.movie {
            let now = m.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let done = now["status"] != "rendering";
            if now != m.told {
                self.answers.insert(m.id.clone(), now.clone());
                m.told = now;
            }
            if done {
                self.movie = None;
            }
        }
        if !self.answers.is_empty() && input.is_object() {
            input["take"] = Value::Object(std::mem::take(&mut self.answers));
        }
        let Ok(t) = &mut self.take else { return };
        t.push(input);
        if t.len() > MAX_UPDATES {
            self.end(&format!("the game ran for more than {MAX_UPDATES} updates, too long to keep"));
        } else if t.packed_bytes > MAX_BYTES {
            self.end(&format!("its inputs take more than {} MB", MAX_BYTES >> 20));
        } else if t.plain_bytes > MAX_PLAIN {
            self.end(&format!("its inputs take more than {} MB unpacked", MAX_PLAIN >> 20));
        }
    }

    /// The take can't be replayed any more: forget it, and say why when asked.
    pub fn end(&mut self, why: &str) {
        if self.take.is_ok() {
            self.take = Err(why.to_string());
        }
    }

    /// F2 stepped back to `tick` and goes on from there.
    pub fn rewind(&mut self, tick: u64) {
        if let Ok(t) = &mut self.take {
            t.truncate(tick as usize);
        }
    }

    /// A `take` effect, answered in the next update's `input.take` under its `"id"`.
    pub fn effect(&mut self, e: &Value, game: &mut Game) {
        let id = e.get("id").and_then(Value::as_str).unwrap_or("take").to_string();
        let answer = match e.get("take").and_then(Value::as_str) {
            Some("save") => self.save(e, game),
            Some("movie") => self.start_movie(&id, e, game),
            _ => Err(format!("wants \"save\" or \"movie\", not {}", e["take"])),
        };
        self.answers.insert(id, answer.unwrap_or_else(|m| json!({"status": "error", "error": format!("take: {m}")})));
    }

    fn save(&self, e: &Value, game: &Game) -> Result<Value, String> {
        let out = e.get("out").and_then(Value::as_str).filter(|o| o.ends_with(".jsonl.gz")).ok_or("save wants an \"out\" that ends in .jsonl.gz")?;
        let t = self.take.as_ref().map_err(Clone::clone)?;
        let bytes = t.file();
        write(game, out, &bytes)?;
        Ok(json!({"status": "done", "out": out, "updates": t.len(), "size": bytes.len()}))
    }

    fn start_movie(&mut self, id: &str, e: &Value, game: &mut Game) -> Result<Value, String> {
        if self.movie.is_some() {
            return Err("a movie is still rendering".into());
        }
        if gay_core::sandbox::denies("capture") {
            return Err("a sandboxed game can't make movies, without \"capture\" allowed (--allow capture)".into());
        }
        let t = self.take.as_ref().map_err(Clone::clone)?;
        if game.config.tick_rate == 0 {
            return Err("a turn-based game has no last seconds to show: save the take instead".into());
        }
        let out = e.get("out").and_then(Value::as_str).filter(|o| [".mp4", ".webm", ".gif"].iter().any(|x| o.ends_with(x))).ok_or("movie wants an \"out\" that ends in .mp4, .webm or .gif")?;
        let num = |k: &str, or: f64, min: f64, max: f64| match e.get(k) {
            None | Some(Value::Null) => Ok(or),
            Some(v) => v.as_f64().filter(|n| (min..=max).contains(n)).ok_or(format!("movie wants {k} from {min} to {max}, not {v}")),
        };
        let (last, fps, scale) = (num("last", LAST, 1.0, MAX_LAST)?, num("fps", 30.0, 1.0, 60.0)?, num("scale", 1.0, 0.1, 4.0)?);
        let fps = if out.ends_with(".gif") { fps.min(50.0) } else { fps };
        let mute = e.get("mute").and_then(Value::as_bool).unwrap_or(false);
        let (path, shown) = crate::movie::free_place(game.files.user_path(out)?, out);
        // The memory limit is the whole process's, so a second game must not
        // push the player's over it.
        let mem = (gay_ys_host::gay_ys::mem::live(), gay_ys_host::gay_ys::mem::limit());
        if mem.1.is_some_and(|l| mem.0.saturating_mul(2) > l) {
            return Err(format!("not enough memory for a second game: this one has {} MB of its memory-limit", mem.0 >> 20));
        }
        // The second game must end in the state this one has now.
        let hash = game.state_hash(0, Some(0));
        let (dir, take, updates, quality) = (game.dir.clone(), (t.head.clone(), t.pieces()), t.len(), game.config.vfx_quality.unwrap_or(1.0));
        let length = updates as f64 / f64::from(game.config.tick_rate);
        let of = (last.min(length) * fps).round() as u64 + 1;
        let first = json!({"status": "rendering", "frames": 0, "of": of, "updates": 0, "updates-of": updates, "out": shown});
        let status = Arc::new(std::sync::Mutex::new(first.clone()));
        self.movie = Some(Movie { id: id.to_string(), status: status.clone(), told: first.clone() });
        std::thread::spawn(move || {
            let set = |f: &mut dyn FnMut(&mut Value)| f(&mut status.lock().unwrap_or_else(|e| e.into_inner()));
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let opts = crate::movie::Opts { from: None, to: None, fps: Some(fps), scale: Some(scale) };
                render(&dir, take, &path, last, opts, mute, quality, &mut |frames, updates| {
                    set(&mut |v| (v["frames"], v["updates"]) = (json!(frames), json!(updates)));
                })
            }));
            let made = made.unwrap_or_else(|_| Err(anyhow::anyhow!("the engine crashed while rendering")));
            set(&mut |v| match &made {
                Ok(got) => {
                    v["status"] = json!("done");
                    v["exact"] = json!(*got == hash);
                    v["size"] = json!(std::fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len()));
                }
                Err(e) => {
                    v["status"] = json!("error");
                    v["error"] = json!(format!("take: {}", gay_core::notes::hide_home(&format!("{e:#}"))));
                }
            });
        });
        Ok(first)
    }

    /// The game stopped with `error`: leave a report for its next run, over an older one.
    pub fn report(&self, game: &Game, error: &str) {
        if !game.config.take {
            return;
        }
        let mut files = vec![("error.txt", gay_core::notes::hide_home(error).into_bytes())];
        if let Ok(t) = &self.take {
            files.push(("run.jsonl.gz", t.file()));
        }
        // A sandboxed game may not read these two itself.
        if !gay_core::sandbox::denies("capture") {
            use gay_core::system::{engine_file, LOG_FILE, SYSTEM_FILE};
            files.extend([("log.txt", LOG_FILE), ("system.yaml", SYSTEM_FILE)].map(|(n, f)| (n, engine_file(f).unwrap_or_default().into_bytes())));
        }
        // An older report's files don't mix with this one's.
        if let Ok(old) = game.files.user_path(&format!("{PENDING}/run.jsonl.gz")) {
            let _ = std::fs::remove_file(old);
        }
        for (name, bytes) in files {
            if let Err(e) = write(game, &format!("{PENDING}/{name}"), &bytes) {
                return gay_formats::note!("[take] no report of the error: {e}");
            }
        }
        gay_formats::note_out!("[take] a report of the error is in {PENDING}");
    }
}

fn write(game: &Game, path: &str, bytes: &[u8]) -> Result<(), String> {
    gay_core::files::write_atomic(&game.files.user_path(path)?, bytes).map_err(|e| format!("write {path}: {e}"))
}

/// The inputs in one of [`Take::pieces`].
fn inputs_of(piece: &[u8]) -> Result<VecDeque<Value>> {
    // A recording needs a header line, which only the whole take has.
    Ok(parse_recording(&[gzip(b"{\"format\": 1, \"seed\": 0}\n").as_slice(), piece].concat(), Path::new("the take"))?.inputs)
}

/// Play a take (its packed header and its pieces) of the game in `dir` and write its `last`
/// seconds to `out`. Returns the hash of the state it ends in.
#[allow(clippy::too_many_arguments, reason = "runs once on a thread of its own, with all it takes along")]
fn render(dir: &Path, (head, pieces): (Vec<u8>, Vec<Vec<u8>>), out: &Path, last: f64, mut opts: crate::movie::Opts, mute: bool, quality: f64, progress: &mut dyn FnMut(u64, u64)) -> Result<Option<i64>> {
    gay_core::notes::hush();
    let r = parse_recording(&head, Path::new("the take"))?;
    let mut length = 0.0;
    for p in &pieces {
        length += inputs_of(p)?.iter().filter_map(|i| i["dt"].as_f64()).sum::<f64>();
    }
    opts.from = Some((length - last).max(0.0));
    // As `shot` plays a recording: nothing goes out, and answers come from the inputs.
    let mut game = Game::open_net(dir, r.seed, r.saves.clone(), r.net.clone())?;
    game.recorded = true;
    game.sources.replaying();
    game.notify.replaying();
    if let Some(e) = &game.error {
        bail!("{e}");
    }
    let mut rest = pieces.into_iter();
    // Read once above, so each piece reads.
    let mut next = move || inputs_of(&rest.next()?).ok();
    let mut h = Headless::with_game(game, next().unwrap_or_default(), quality)?;
    h.more = Some(Box::new(next));
    crate::movie::run(&mut h, out, &opts, true, mute, progress)?;
    Ok(h.game.state_hash(0, Some(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &Take) -> Vec<u64> {
        let p = gay_test_tmp::dir().join(format!("gay-take-{}-{:?}.jsonl.gz", std::process::id(), std::thread::current().id()));
        std::fs::write(&p, t.file()).unwrap();
        let r = read_recording(&p).unwrap();
        assert_eq!(gunzip_own(&t.file()).len(), t.plain_bytes);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(r.seed, 7);
        r.inputs.iter().map(|i| i["tick"].as_u64().unwrap()).collect()
    }

    const GAME: &str = "!ys-0

defn config():: {title: T, width: 32, height: 20, run: {take: true}}

defn init(env):: {x: 0}

defn update(s in):
  if in.pressed.b: assoc(s 'x' (s.x + 'a')) assoc(s 'x' (s.x + in.dt))

defn view(s)::
- rect:: vector(s.x 0 8 8)
  color: '#ffffff'
";

    /// A game with a take of 90 updates.
    fn played(name: &str) -> (PathBuf, Game, TakeKeeper) {
        let dir = gay_test_tmp::dir().join(format!("gay-take-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), GAME).unwrap();
        let mut game = Game::open_net(&dir, 7, Saves::default(), Value::Null).unwrap();
        assert_eq!(game.error, None);
        game.files.access = gay_core::files::Access::Write;
        let mut keeper = TakeKeeper::new(&game, &json!({}), None);
        // Long inputs: the take is in more than one piece.
        (0..90).for_each(|_| run(&mut game, &mut keeper, json!({"dt": 1.0 / 60.0, "pressed": {}, "text": "x".repeat(1000)})));
        assert!(keeper.take.as_ref().is_ok_and(|t| t.pieces().len() > 1));
        (dir, game, keeper)
    }

    fn run(game: &mut Game, keeper: &mut TakeKeeper, mut input: Value) {
        keeper.input(&mut input);
        game.update(&input);
    }

    #[test]
    fn a_movie_plays_the_take_to_the_same_state() {
        let (dir, mut game, mut keeper) = played("movie");
        let ask = json!({"take": "movie", "id": "clip", "out": "user://a.gif", "last": 1, "fps": 10});
        keeper.effect(&ask, &mut game);
        keeper.effect(&json!({"take": "movie", "id": "two", "out": "user://b.gif"}), &mut game);
        let mut input = json!({"dt": 1.0 / 60.0});
        keeper.input(&mut input);
        assert_eq!((&input["take"]["clip"]["status"], &input["take"]["clip"]["of"]), (&json!("rendering"), &json!(11)));
        assert!(input["take"]["two"]["error"].as_str().unwrap().contains("still rendering"));
        let mut last = Value::Null;
        for _ in 0..600 {
            std::thread::sleep(Duration::from_millis(100));
            let mut input = json!({"dt": 1.0 / 60.0});
            keeper.input(&mut input);
            last = input["take"]["clip"].clone();
            if last["status"] == "done" || last["status"] == "error" {
                break;
            }
        }
        if last["error"].as_str().is_some_and(|e| e.contains("no GPU adapter")) {
            gay_test_skip::skip("gpu", "no GPU adapter");
            return;
        }
        assert_eq!((&last["status"], &last["exact"], &last["frames"], &last["updates"]), (&json!("done"), &json!(true), &json!(11), &json!(90)), "{last}");
        assert!(dir.join("user/a.gif").exists() && keeper.movie.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_options_are_refused() {
        let (dir, mut game, mut keeper) = played("options");
        for (e, want) in [
            (json!({"take": "movie", "out": "user://a.png"}), ".mp4"),
            (json!({"take": "movie", "out": "a.mp4"}), "under user://"),
            (json!({"take": "movie", "out": "user://../a.mp4"}), "a.mp4"),
            (json!({"take": "movie", "out": "user://a.mp4", "last": 900}), "last from 1 to 120"),
            (json!({"take": "save", "out": "user://a.mp4"}), ".jsonl.gz"),
            (json!({"take": true}), "\"save\" or \"movie\""),
        ] {
            keeper.effect(&e, &mut game);
            let a = keeper.answers.remove("take").unwrap();
            assert!(a["status"] == "error" && a["error"].as_str().unwrap().contains(want), "{e}: {a}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_error_leaves_a_report_that_replays_to_it() {
        let (dir, mut game, mut keeper) = played("report");
        run(&mut game, &mut keeper, json!({"dt": 1.0 / 60.0, "pressed": {"b": true}}));
        let error = game.error.clone().unwrap();
        keeper.report(&game, &error);
        let pending = dir.join("user/reports/pending");
        assert!(std::fs::read_to_string(pending.join("error.txt")).unwrap().contains("expected a number"));
        assert!(std::fs::read_to_string(pending.join("system.yaml")).unwrap().contains("engine:") && pending.join("log.txt").exists());
        let r = read_recording(&pending.join("run.jsonl.gz")).unwrap();
        let mut again = Game::open_net(&dir, r.seed, r.saves.clone(), Value::Null).unwrap();
        r.inputs.iter().for_each(|i| drop(again.update(i)));
        assert_eq!((r.inputs.len(), again.error), (91, Some(error)));
        // Without a take there is no run to send, and an older one doesn't stay.
        keeper.end("reloaded");
        keeper.report(&game, "later");
        assert!(!pending.join("run.jsonl.gz").exists() && std::fs::read_to_string(pending.join("error.txt")).unwrap() == "later");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_take_packs_steps_back_and_reads_as_a_recording() {
        let mut t = Take::new(&json!({"format": 1, "seed": 7}));
        assert!(read(&t).is_empty());
        let input = |i: u64| json!({"tick": i, "text": "a\nb", "pad": "x".repeat(400)});
        (0..1000).for_each(|i| t.push(&input(i)));
        assert!(t.parts.len() > 3 && !t.plain.is_empty() && t.packed_bytes < 100_000);
        assert_eq!(read(&t), (0..1000).collect::<Vec<_>>());
        for n in [990, 400, 399, t.parts[0].1, 3] {
            t.truncate(n);
            assert_eq!((t.len(), read(&t)), (n, (0..n as u64).collect::<Vec<_>>()));
        }
        t.truncate(50); // more than there are: nothing changes
        t.push(&input(3));
        assert_eq!(read(&t), [0, 1, 2, 3]);
        t.truncate(0);
        assert!(read(&t).is_empty());
    }
}
