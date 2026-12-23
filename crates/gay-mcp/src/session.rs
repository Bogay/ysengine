//! One session: a running game, the inputs it got and its checkpoints. The tools act on it one at a
//! time. The inputs are kept here, not in the game's process, so they survive its crash.

use crate::game_tools::GameTools;
use crate::tools::{self, MAX_TICKS, Tool};
use crate::{Answer, Caller, Host, Link, Nobody, Place, Player};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::time::{Duration, Instant};

/// Updates sent to the game at a time: between two lots a cancelled call stops.
const LOT: usize = 30;

/// How often a game that a person plays is asked what it did.
const LOOK_EVERY: Duration = Duration::from_millis(100);

const QUIT: &str = "the game has quit: `restart` it or load a checkpoint";

/// What is held down and where the mouse is, after the last step.
#[derive(Clone, Default)]
struct Hands {
    keys: BTreeSet<String>,
    mouse: (f64, f64),
}

/// What a person pressed in these inputs: keys by name (a gamepad's as "pad-a"), "mouse" and "touch".
fn pressed(inputs: &[Value]) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for i in inputs {
        all.extend(i["pressed"].as_object().into_iter().flatten().filter(|(_, on)| **on == json!(true)).map(|(k, _)| k.clone()));
        if i["mouse"]["pressed"] == true {
            all.insert("mouse".into());
        }
        if i["touches"].as_array().is_some_and(|t| !t.is_empty()) {
            all.insert("touch".into());
        }
    }
    all
}

struct Checkpoint {
    id: u64,
    updates: usize,
    marks: usize,
    hands: Hands,
}

pub struct Session {
    host: Box<dyn Host>,
    /// None once the game's process is gone, `gone` says why.
    link: Option<Box<dyn Link>>,
    gone: String,
    /// Whether the last request to a running game made it crash.
    crashed: bool,
    seed: u64,
    /// The input of every update since the start, with the answers it got (files, picks, http).
    inputs: Vec<Value>,
    /// The last input stopped the game with an error: it is in `inputs` so that a recording shows
    /// the error, but the state is from before it.
    failed: Option<String>,
    /// What was held before the step whose first update failed: its keys never went down.
    unfelt: Option<Hands>,
    quit: bool,
    /// Hashes of the state on the way: (updates, hash). A replay is compared with them.
    marks: Vec<(usize, i64)>,
    hands: Hands,
    checkpoints: BTreeMap<String, Checkpoint>,
    next_id: u64,
    tick: u64,
    tools: Vec<Tool>,
    /// The game's own tools, as its config says now.
    game: GameTools,
    /// The calls of them so far, which number them.
    calls: u64,
    /// The message that stops a call which an error cut short: the game hears it when it goes on.
    cut: Option<Value>,
    /// What a look at the files brought (`reloaded`, `restarted`, `notes`), for the next answer.
    news: Map<String, Value>,
    /// The game's tools are not those of the last answer.
    changed: bool,
    /// What the game says of itself at the start (its title, size, keys).
    about: Value,
}

impl Session {
    pub fn new(host: Box<dyn Host>, seed: u64, read_only: bool) -> Session {
        let tools = tools::list(read_only, host.place());
        let mut s = Session {
            host,
            link: None,
            gone: String::new(),
            crashed: false,
            seed,
            inputs: Vec::new(),
            failed: None,
            unfelt: None,
            quit: false,
            marks: Vec::new(),
            hands: Hands::default(),
            checkpoints: BTreeMap::new(),
            next_id: 0,
            tick: 0,
            tools,
            game: GameTools::default(),
            calls: 0,
            cut: None,
            news: Map::new(),
            changed: false,
            about: Value::Null,
        };
        s.start();
        s
    }

    /// Start the game anew, forgetting everything of the one before.
    fn start(&mut self) {
        self.link = None;
        self.forget();
        (self.hands, self.tick) = (Hands::default(), 0);
        match self.host.open(self.seed, false) {
            Ok(l) => {
                self.link = Some(l);
                self.gone.clear();
                self.about = self.ask(&json!({"op": "about"})).unwrap_or_else(|e| json!({"error": e}));
            }
            Err(e) => {
                self.about = json!({"error": e});
                self.gone = e;
            }
        }
    }

    fn forget(&mut self) {
        self.inputs.clear();
        self.marks.clear();
        self.checkpoints.clear();
        (self.failed, self.unfelt, self.cut, self.quit) = (None, None, None, false);
    }

    /// One request to the game. A dead process is gone for good: the session keeps its inputs.
    fn ask(&mut self, req: &Value) -> Result<Value, String> {
        self.crashed = false;
        let Some(link) = &mut self.link else {
            return Err(format!("{}\nThe session's inputs are kept: `recording` saves them, `restart` starts the game again.", self.gone));
        };
        match link.ask(req) {
            Ok(v) => Ok(self.heard(v)),
            Err(e) => {
                let crashed = link.crashed();
                (self.link, self.gone) = (None, e);
                let told = self.ask(req);
                self.crashed = crashed;
                told
            }
        }
    }

    /// Take from a reply what changes the session: files that were loaded again, an error.
    fn heard(&mut self, reply: Value) -> Value {
        if reply["restarted"] == true {
            self.forget();
        }
        if let Some(a) = reply.get("agent") {
            let game = GameTools::read(a);
            self.changed |= game != self.game;
            self.game = game;
        }
        let error = reply["error"].as_str().map(str::to_string);
        // Without a tick there is no game linked that could say so.
        if self.failed.is_some() && error.is_none() && reply["tick"].is_u64() {
            // The files were fixed: the game goes on from before the input that failed.
            self.inputs.pop();
            self.failed = None;
            self.hands = self.unfelt.take().unwrap_or_else(|| self.hands.clone());
        }
        let ran = reply["ran"].as_array().map_or(0, Vec::len);
        if let Some(r) = reply["ran"].as_array() {
            self.inputs.extend(r.iter().cloned());
        }
        if ran > 0 {
            self.failed = error;
            self.quit = reply["quit"] == true;
        }
        if let Some(h) = reply["hash"].as_i64() {
            self.mark(h);
        }
        self.tick = reply["tick"].as_u64().unwrap_or(self.tick);
        reply
    }

    /// While the game stands on an error: are its files fixed? Then the input that failed is gone,
    /// and what is held is what was before it.
    fn look_again(&mut self) -> Result<(), String> {
        if self.failed.is_some() { self.look() } else { Ok(()) }
    }

    /// Take in changed files, and keep what that brought for the next answer.
    fn look(&mut self) -> Result<(), String> {
        let reply = self.ask(&json!({"op": "about"}))?;
        for k in ["reloaded", "restarted", "notes"] {
            if let Some(v) = reply.get(k) {
                self.news.insert(k.into(), v.clone());
            }
        }
        Ok(())
    }

    fn mark(&mut self, hash: i64) {
        let n = self.inputs.len();
        self.marks.retain(|m| m.0 != n);
        self.marks.push((n, hash));
    }

    /// The part of a reply every answer has, and `more` of its keys.
    fn answer(&mut self, reply: &Value, more: &[&str]) -> Result<Answer, String> {
        if let Some(p) = reply["problem"].as_str() {
            return Err(p.to_string());
        }
        let mut data = json!({"tick": self.tick, "updates": self.inputs.len()});
        for k in ["error", "logs", "notes", "reloaded", "restarted", "wake-in"].iter().chain(more) {
            if let Some(v) = reply.get(*k) {
                data[*k] = v.clone();
            }
        }
        for (k, v) in std::mem::take(&mut self.news) {
            match (data[&k].as_array_mut(), v) {
                (Some(all), Value::Array(first)) => drop(all.splice(0..0, first)),
                (_, v) => data[&k] = v,
            }
        }
        if self.quit {
            data["quit"] = json!(true);
        }
        Ok(Answer { data, picture: reply["png"].as_str().map(str::to_string) })
    }

    fn step(&mut self, args: &Map<String, Value>, caller: &dyn Caller) -> Result<Answer, String> {
        if self.quit {
            return Err(QUIT.into());
        }
        for k in args.get("keys").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            tools::known_key(k)?;
        }
        self.look_again()?;
        let hands = self.hands.clone();
        let ticks = args.get("ticks").and_then(Value::as_u64).unwrap_or(1).min(MAX_TICKS) as usize;
        let (first, rest) = self.press(args);
        let (mut said, ran, updates) = self.run(first, &rest, ticks, None, caller)?;
        if ran == 0 {
            // Nothing saw the keys go down, so they still have to.
            self.hands = hands;
        } else if updates == 1 && self.failed.is_some() {
            self.unfelt = Some(hands);
        }
        said["ran"] = json!(ran);
        if let Some(p) = args.get("paths") {
            let r = self.ask(&json!({"op": "state", "paths": split_paths(p), "depth": args.get("depth")}))?;
            said["values"] = r["state"].clone();
            if let (Some(all), Some(new)) = (said["notes"].as_array_mut(), r["notes"].as_array()) {
                all.extend(new.iter().cloned());
            }
        }
        if args.get("picture") == Some(&json!(true)) {
            let r = self.ask(&json!({"op": "picture", "width": 640}))?;
            if let Some(p) = r["problem"].as_str() {
                return Err(p.to_string());
            }
            said["png"] = r["png"].clone();
        }
        drop_empty(&mut said);
        self.answer(&said, &["ran", "values"])
    }

    /// Run updates, the first on `first` and the others on `rest`, until the game answers the call
    /// `until`, if there is one. Gives what the game said, how many of the inputs sent ran, and how
    /// many updates that were with the ones the game asked for itself.
    fn run(&mut self, mut first: Value, rest: &Value, ticks: usize, until: Option<u64>, caller: &dyn Caller) -> Result<(Value, usize, usize), String> {
        let cut = self.cut.take();
        if let Some(stop) = &cut {
            let messages = first["from-host"].as_array().cloned().unwrap_or_default();
            first["from-host"] = [stop.clone()].into_iter().chain(messages).collect();
        }
        let mut said = json!({"logs": [], "notes": []});
        let (mut ran, mut updates) = (0, 0);
        while ran < ticks && !caller.cancelled() {
            let n = (ticks - ran).min(LOT);
            let mut inputs = vec![rest.clone(); n];
            if ran == 0 {
                inputs[0] = first.clone();
            }
            let before = self.inputs.len();
            let sent = json!({"op": "step", "inputs": inputs, "until": until, "hash": until.is_some() || ran + n == ticks});
            let r = match self.ask(&sent) {
                Ok(r) => r,
                Err(e) => {
                    // What was sent brought it down: a recording of it does so again.
                    if self.crashed && self.inputs.len() == before {
                        self.inputs.extend(inputs);
                    }
                    return Err(e);
                }
            };
            if let Some(p) = r["problem"].as_str() {
                return Err(p.to_string());
            }
            take_in(&mut said, &r, &["reloaded", "restarted", "wake-in", "error", "answer"]);
            // An `update-again` makes a turn-based game run more updates than inputs it was sent.
            ran += r["done"].as_u64().unwrap_or(0) as usize;
            updates += r["ran"].as_array().map_or(0, Vec::len);
            caller.at(ran, ticks);
            if r.get("error").is_some() || r.get("answer").is_some() || self.quit {
                break;
            }
        }
        if ran == 0 {
            self.cut = cut;
        }
        Ok((said, ran, updates))
    }

    /// Call one of the game's own tools: the call comes in the next update's `from-host`, and the
    /// game runs until it answers. One that takes too long, or that the agent gives up on, gets
    /// one more update to stop in.
    fn game_call(&mut self, name: &str, args: &Map<String, Value>, caller: &dyn Caller) -> Result<Answer, String> {
        if self.quit {
            return Err(QUIT.into());
        }
        // Files changed since? The tool may be another now, or gone.
        self.look()?;
        let Some(tool) = self.game.tools.iter().find(|t| t.tool.tool.name == name) else {
            return Err(format!("the game has no tool \"{name}\" any more"));
        };
        let (args, ticks) = (tool.tool.args(args)?, tool.ticks);
        self.calls += 1;
        let id = self.calls;
        let rest = self.holding();
        let with = |message: &Value| {
            let mut i = rest.clone();
            i["from-host"] = json!([message]);
            i
        };
        let stop = json!({"agent": {"id": id, "name": name, "stop": true}});
        let (mut said, mut ran, _) = self.run(with(&json!({"agent": {"id": id, "name": name, "args": args}})), &rest, ticks, Some(id), caller)?;
        let gave_up = said.get("answer").is_none() && said.get("error").is_none() && !self.quit;
        if gave_up {
            let (more, n, _) = self.run(with(&stop), &rest, 1, Some(id), &Nobody)?;
            for (k, v) in more.as_object().into_iter().flatten() {
                match (said[k].as_array_mut(), v.as_array()) {
                    (Some(all), Some(new)) => all.extend(new.iter().cloned()),
                    _ => said[k] = v.clone(),
                }
            }
            ran += n;
        }
        if ran > 0 && self.failed.is_some() {
            self.cut = Some(stop);
        }
        if let Some(e) = said["answer"]["error"].as_str() {
            return Err(e.to_string());
        }
        match said["answer"].get("value") {
            Some(v) => said["value"] = v.clone(),
            None if said.get("error").is_none() && !self.quit => {
                return Err(format!("{name} did not answer in {ran} updates{}. The game was told to stop it.", if caller.cancelled() { ", when the call was cancelled" } else { "" }));
            }
            None => {}
        }
        said["ran"] = json!(ran);
        drop_empty(&mut said);
        self.answer(&said, &["ran", "value"])
    }

    /// The input of an update in which nothing changes: what is held stays held.
    fn holding(&self) -> Value {
        let keys: Map<String, Value> = self.hands.keys.iter().map(|k| (k.clone(), json!(true))).collect();
        json!({"keys": keys, "mouse": {"x": number(self.hands.mouse.0), "y": number(self.hands.mouse.1), "down": self.hands.keys.contains("mouse-left")}})
    }

    /// The input of a step's first update and of the others: a key named here and not before is
    /// pressed, one held before and not named now is released.
    fn press(&mut self, args: &Map<String, Value>) -> (Value, Value) {
        let was = std::mem::take(&mut self.hands);
        let keys: BTreeSet<String> = args.get("keys").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let at = args.get("mouse").and_then(Value::as_array).and_then(|m| Some((m.first()?.as_f64()?, m.get(1)?.as_f64()?))).unwrap_or(was.mouse);
        let set = |keys: &mut dyn Iterator<Item = &String>| Value::Object(keys.map(|k| (k.clone(), json!(true))).collect());
        let left = |s: &BTreeSet<String>| s.contains("mouse-left");
        self.hands = Hands { keys: keys.clone(), mouse: at };
        let rest = self.holding();
        let mut first = rest.clone();
        first["pressed"] = set(&mut keys.difference(&was.keys));
        first["released"] = set(&mut was.keys.difference(&keys));
        let m = &mut first["mouse"];
        m["pressed"] = json!(left(&keys) && !left(&was.keys));
        m["released"] = json!(!left(&keys) && left(&was.keys));
        m["clicks"] = json!(keys.difference(&was.keys).any(|k| k.starts_with("mouse-")) as u8);
        m["dx"] = number(at.0 - was.mouse.0);
        m["dy"] = number(at.1 - was.mouse.1);
        if let Some(w) = args.get("wheel").and_then(Value::as_f64).filter(|w| *w != 0.0) {
            m["wheel"] = number(w);
            first["pressed"][if w > 0.0 { "wheel-down" } else { "wheel-up" }] = json!(true);
        }
        if let Some(t) = args.get("text") {
            first["text"] = t.clone();
        }
        for (k, v) in args.get("input").and_then(Value::as_object).into_iter().flatten() {
            first[k] = v.clone();
        }
        (first, rest)
    }

    /// Let the person at the game have it for a while. What it did comes with each look at it.
    fn play(&mut self, seconds: f64, caller: &dyn Caller) -> Result<Answer, String> {
        if self.quit {
            return Err(QUIT.into());
        }
        self.look_again()?;
        let before = self.inputs.len();
        let began = Instant::now();
        let mut said = json!({"logs": [], "notes": []});
        let mut next = "play";
        while next != "over" {
            let r = self.ask(&json!({"op": next}))?;
            if let Some(p) = r["problem"].as_str() {
                return Err(p.to_string());
            }
            take_in(&mut said, &r, &["reloaded", "restarted", "wake-in", "error"]);
            if next == "hold" {
                next = "over";
                continue;
            }
            std::thread::sleep(LOOK_EVERY);
            let t = began.elapsed().as_secs_f64();
            caller.at(t.min(seconds) as usize, seconds.ceil() as usize);
            next = if t >= seconds || caller.cancelled() || self.quit || r.get("error").is_some() { "hold" } else { "about" };
        }
        // What the person held last is what the next step finds held.
        if let Some(last) = self.inputs.last().filter(|_| self.inputs.len() != before) {
            let held = last["keys"].as_object().into_iter().flatten().filter(|(_, on)| **on == json!(true)).map(|(k, _)| k.clone());
            let at = |k: &str| last["mouse"][k].as_f64().unwrap_or(0.0);
            self.hands = Hands { keys: held.collect(), mouse: (at("x"), at("y")) };
        }
        let from = if said["restarted"] == true { 0 } else { before.min(self.inputs.len()) };
        said["ran"] = json!(self.inputs.len() - from);
        drop_empty(&mut said);
        said["pressed"] = json!(pressed(&self.inputs[from..]));
        self.answer(&said, &["ran", "pressed"])
    }

    fn checkpoint(&mut self, save: Option<&str>, load: Option<&str>) -> Result<Answer, String> {
        let r = match (save, load) {
            (Some(_), Some(_)) => return Err("checkpoint wants save or load, not both".into()),
            (Some(name), None) => {
                let old = self.checkpoints.get(name).map(|c| c.id);
                self.next_id += 1;
                let id = self.next_id;
                let r = self.ask(&json!({"op": "keep", "id": id, "drop": old}))?;
                if r.get("problem").is_none() {
                    // On an error the state is from before the last input, so that one is left out.
                    let updates = self.inputs.len() - usize::from(self.failed.is_some());
                    let hands = self.unfelt.as_ref().unwrap_or(&self.hands).clone();
                    self.checkpoints.insert(name.into(), Checkpoint { id, updates, marks: self.marks.len(), hands });
                }
                r
            }
            (None, Some(name)) => {
                let Some(c) = self.checkpoints.get(name) else {
                    let known: Vec<&str> = self.checkpoints.keys().map(String::as_str).collect();
                    return Err(format!("there is no checkpoint \"{name}\"{}", if known.is_empty() { ", nor any other".into() } else { format!(", only {}", known.join(", ")) }));
                };
                let (id, updates, marks, hands) = (c.id, c.updates, c.marks, c.hands.clone());
                let r = self.ask(&json!({"op": "back", "id": id}))?;
                // A changed file may have started the game over just now, and taken it along.
                if r.get("problem").is_none() && self.checkpoints.contains_key(name) {
                    self.inputs.truncate(updates);
                    self.marks.truncate(marks);
                    // The ones saved after it are on a path that is no longer taken.
                    self.checkpoints.retain(|_, c| c.updates <= updates);
                    (self.hands, self.failed, self.unfelt, self.cut, self.quit) = (hands, None, None, None, false);
                }
                r
            }
            (None, None) => self.ask(&json!({"op": "about"}))?,
        };
        let mut r = r;
        r["checkpoints"] = self.checkpoints.iter().map(|(k, c)| (k.clone(), json!(c.updates))).collect::<Map<_, _>>().into();
        self.answer(&r, &["checkpoints"])
    }

    fn recording(&mut self, out: &str, check: bool, caller: &dyn Caller) -> Result<Answer, String> {
        let rel = Path::new(out);
        if !out.ends_with(".jsonl") || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("out is a .jsonl file inside the game's folder, not {out:?}"));
        }
        // Also a game whose process is gone has its inputs saved.
        let _ = self.look_again();
        // The state now, which `eval` may have changed since the last step.
        if self.link.is_some() && self.failed.is_none() {
            self.ask(&json!({"op": "hash"}))?;
        }
        let mut fresh = self.host.open(self.seed, true)?;
        let head = fresh.ask(&json!({"op": "head"}))?;
        if let Some(p) = head["problem"].as_str() {
            return Err(p.to_string());
        }
        let mut text = format!("{}\n", head["head"]);
        for i in &self.inputs {
            text.push_str(&format!("{i}\n"));
        }
        let path = self.host.dir().join(rel);
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, text)).map_err(|e| format!("writing {}: {e}", path.display()))?;
        let mut data = json!({"path": path, "seed": self.seed});
        match check.then(|| self.replay(&mut *fresh, caller)) {
            None => {}
            Some(Ok(())) => data["same"] = json!(true),
            Some(Err(why)) => {
                data["same"] = json!(false);
                data["differs"] = json!(why);
            }
        }
        if let Some(e) = &self.failed {
            data["error"] = json!(e);
        }
        self.answer(&data, &["path", "seed", "same", "differs"])
    }

    /// Play the inputs on a freshly started game and compare its state at every mark. It plays to
    /// the end also after a difference, to say if the session's error comes again.
    fn replay(&self, game: &mut dyn Link, caller: &dyn Caller) -> Result<(), String> {
        const WHY: &str = "The session changed the state with eval, or the game's files changed on the way.";
        let mut differs = None;
        let mut at = 0;
        let mut ends = self.marks.iter().map(|&(n, h)| (n, Some(h))).collect::<Vec<_>>();
        ends.push((self.inputs.len(), None));
        for (to, hash) in ends {
            let since = at;
            // Also when nothing is left to run: the state after init is worth a look.
            loop {
                if caller.cancelled() {
                    return Err(format!("not known: cancelled at update {at}"));
                }
                let n = (at + LOT).min(to);
                let r = game.ask(&json!({"op": "step", "inputs": self.inputs[at..n], "exact": true, "hash": n == to})).map_err(|e| format!("between updates {at} and {n}, {e}"))?;
                at += r["done"].as_u64().unwrap_or(0) as usize;
                caller.at(at, self.inputs.len());
                if let Some(e) = r["error"].as_str() {
                    return match (&self.failed, differs) {
                        (Some(_), None) if at == self.inputs.len() => Ok(()),
                        (Some(_), Some(d)) if at == self.inputs.len() => Err(format!("{d} It still stops at the last update: {e}")),
                        (_, d) => Err(format!("{}update {at} stops with an error that the session did not have there: {e}", d.map(|d| d + " Then ").unwrap_or_default())),
                    };
                }
                if at < n {
                    return Err(format!("the game quits at update {at}. {WHY}"));
                }
                if at == to {
                    if differs.is_none() && hash.is_some() && r["hash"].as_i64() != hash {
                        differs = Some(if since == to { format!("the state is not the same at update {to}. {WHY}") } else { format!("the state is not the same from an update between {since} and {to}. {WHY}") });
                    }
                    break;
                }
            }
        }
        if let Some(e) = &self.failed {
            return Err(format!("{}the last update does not stop with the session's error: {e}", differs.map(|d| d + " And ").unwrap_or_default()));
        }
        differs.map_or(Ok(()), Err)
    }
}

impl Player for Session {
    fn tools(&self) -> Vec<&Tool> {
        self.tools.iter().chain(self.game.tools.iter().map(|t| &t.tool.tool)).collect()
    }

    /// A game's own error is in the answer.
    fn call(&mut self, name: &str, args: &Map<String, Value>, caller: &dyn Caller) -> Result<Answer, String> {
        if self.game.tools.iter().any(|t| t.tool.tool.name == name) {
            return self.game_call(name, args, caller);
        }
        let Some(tool) = self.tools.iter().find(|t| t.name == name) else {
            return Err(format!("there is no tool \"{name}\""));
        };
        tools::check(tool, args)?;
        let text = |k: &str| args.get(k).and_then(Value::as_str);
        match name {
            "step" => self.step(args, caller),
            "picture" => {
                let r = self.ask(&json!({"op": "picture", "width": args.get("width").cloned().unwrap_or(json!(640))}))?;
                self.answer(&r, &["width", "height"])
            }
            "state" => {
                let paths = args.get("paths").map(split_paths);
                let depth = args.get("depth").cloned().unwrap_or(if paths.is_some() { Value::Null } else { json!(2) });
                let r = self.ask(&json!({"op": "state", "paths": paths, "depth": depth}))?;
                self.answer(&r, &["state"])
            }
            "eval" => {
                let r = self.ask(&json!({"op": "eval", "code": args["code"], "set": args.get("set")}))?;
                self.answer(&r, &["value"])
            }
            "play" => self.play(args.get("seconds").and_then(Value::as_f64).unwrap_or(30.0), caller),
            "link" => {
                let r = self.host.address(args.get("qr") == Some(&json!(true)));
                self.answer(&r, &["linked", "page", "run", "qr", "refused"])
            }
            "checkpoint" => self.checkpoint(text("save"), text("load")),
            "recording" => self.recording(text("out").unwrap_or(""), args.get("check") != Some(&json!(false)), caller),
            "restart" => {
                self.seed = args.get("seed").and_then(Value::as_u64).unwrap_or(self.seed);
                self.start();
                let mut about = self.about.clone();
                if self.link.is_none() {
                    return Err(self.gone.clone());
                }
                about["seed"] = json!(self.seed);
                self.answer(&about, &["seed"])
            }
            _ => Err(format!("{name} is not made yet")),
        }
    }

    fn tools_changed(&mut self) -> Option<Vec<String>> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let names: Vec<&str> = self.game.tools.iter().map(|t| t.tool.tool.name.as_str()).collect();
        let mut notes = vec![if names.is_empty() { "The game has no tools of its own now.".to_string() } else { format!("The game's own tools are now {}.", names.join(", ")) }];
        notes.extend(self.game.problems.iter().cloned());
        Some(notes)
    }

    fn instructions(&self) -> String {
        let (about, game) = (&self.about, &self.game);
        let mut s = String::from(match self.host.place() {
            Place::Here => "Plays one GAY Engine game, without a window.",
            Place::Window => "Plays one GAY Engine game in a window on this machine, where a person can watch at the game's own speed and take over (`play`).",
            Place::Away => "Plays one GAY Engine game on another device or in a browser, which links to this session: `link` says how. A person there can take over (`play`).",
        });
        s += " The game stands still between calls: `step` runs it and `picture` and `state` show it. Its files can be edited meanwhile, and the next call loads the changes and keeps the state.";
        let text = |k: &str| about[k].as_str();
        if let Some(t) = text("title") {
            let rate = match about["tick-rate"].as_u64() {
                Some(0) => "it is turn-based: one update for each event".to_string(),
                Some(r) => format!("{r} updates are a second"),
                None => String::new(),
            };
            s += &format!("\nThe game: {t}, {} x {} pixels; {rate}.", about["width"], about["height"]);
        }
        let keys: Vec<&str> = about["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !keys.is_empty() {
            s += &format!("\nKeys its code names: {}.", keys.join(", "));
        }
        if let Some(e) = text("error") {
            s += &format!("\nIt does not start yet: {e}");
        }
        if !game.guide.is_empty() {
            s += &format!("\nThe game says: {}", game.guide);
        }
        for t in &game.tools {
            s += &format!("\nIts own tool {}: {}", t.tool.tool.name, t.tool.tool.about);
        }
        for p in &game.problems {
            s += &format!("\n{p}");
        }
        s
    }

    fn skills_in(&self) -> Option<&Path> {
        Some(self.host.dir())
    }
}

/// Add what one reply says to what the call has so far: more logs and notes, and the last of `keys`.
fn take_in(said: &mut Value, r: &Value, keys: &[&str]) {
    for k in ["logs", "notes"] {
        if let (Some(all), Some(new)) = (said[k].as_array_mut(), r[k].as_array()) {
            all.extend(new.iter().cloned());
        }
    }
    for k in keys {
        if let Some(v) = r.get(*k) {
            said[*k] = v.clone();
        }
    }
}

/// Leave out the logs and notes when there are none.
fn drop_empty(said: &mut Value) {
    if let Some(m) = said.as_object_mut() {
        m.retain(|k, v| !(["logs", "notes"].contains(&k.as_str()) && v.as_array().is_some_and(Vec::is_empty)));
    }
}

/// `{"hero": "player.pos.0"}` as the game wants it: `{"hero": ["player", "pos", 0]}`.
fn split_paths(paths: &Value) -> Value {
    let split = |p: &str| -> Value { p.split('.').filter(|k| !k.is_empty()).map(|k| k.parse::<u64>().map_or_else(|_| json!(k), |n| json!(n))).collect() };
    paths.as_object().into_iter().flatten().map(|(name, p)| (name.clone(), split(p.as_str().unwrap_or("")))).collect::<Map<_, _>>().into()
}

/// A whole number as an integer, as a window's input has it.
fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 { json!(x as i64) } else { json!(x) }
}
