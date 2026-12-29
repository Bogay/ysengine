//! A command-line script (`gay script FILE ARGS`): the server
//! prelude, the script prelude and the file, and `main(& args)` run as a
//! handler is, through asks. Like [`crate::isolate`] this does no I/O: the
//! host (crates/gay-devtools/src/script.rs in the engine) does each ask and hands its answer
//! back with [`Script::resume`].

use crate::isolate::base_instance;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use gay_ys::value::{from_json, to_json, Value};
use gay_ys_host::Instance;

pub use crate::script_test::{check_tests, ScriptTest, TestAnswer};

/// The script prelude: exit, files, the standard input, and how a step is
/// read (crates/gay-server-core/src/script-prelude.ys).
pub const SCRIPT_PRELUDE: &str = include_str!("script-prelude.ys");

/// What a script asks for beyond a server's asks.
pub const SCRIPT_KINDS: &[&str] = &["file", "upload", "stdin", "run", "spawn", "proc", "at-exit", "remote", "now", "conn"];

/// Where a script is after a step.
pub enum Step {
    /// An effect (or a list of them, when `all`) for the host to do; then
    /// `k` gets the answer (a list of answers, when `all`).
    Ask { effect: Json, all: bool, k: Value },
    /// The script is over: its exit status, and a message for stderr.
    Exit { code: i32, message: Option<String> },
}

/// What the script was started with.
pub struct Start<'a> {
    /// The script's name in errors (its path, as typed).
    pub name: &'a str,
    pub src: &'a str,
    /// The files its `requires` names ([`required_files`]), in load order.
    pub files: &'a [(String, String)],
    pub args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    pub cwd: &'a str,
}

pub struct Script {
    inst: Instance,
}

/// What a script names in a top-level `requires` written on one line
/// (`requires =:: [html, ./harness.ys]`). Only that line counts, so a script
/// that holds a game's text (`requires: [physics]`) loads nothing.
fn named(src: &str) -> Vec<String> {
    src.lines()
        .filter_map(|l| l.strip_prefix("requires")?.trim_start().strip_prefix('='))
        .flat_map(|list| crate::plugin_manifest::requires_named_in_source(&format!("requires{list}")))
        .collect()
}

/// The built-in packages among them: every name that isn't a file's.
pub fn requires(src: &str) -> Vec<String> {
    named(src).iter().filter(|n| !n.ends_with(".ys")).map(|n| crate::plugin_manifest::short_name(n).to_string()).collect()
}

/// The YS files a script's `requires` names (`./harness.ys`: a path from the
/// file that names it), and the ones those name, as (path, text): each after
/// the ones it names itself, and once. `read` reads one; no I/O happens here.
pub fn required_files(script: &str, src: &str, read: &dyn Fn(&str) -> Result<String, String>) -> Result<Vec<(String, String)>, String> {
    fn visit(at: &str, src: &str, read: &dyn Fn(&str) -> Result<String, String>, seen: &mut Vec<String>, out: &mut Vec<(String, String)>) -> Result<(), String> {
        for name in named(src).into_iter().filter(|n| n.ends_with(".ys")) {
            let path = beside(at, &name);
            if seen.contains(&path) {
                continue;
            }
            seen.push(path.clone());
            let text = read(&path).map_err(|e| format!("{at}: requires {name}: {e}"))?;
            visit(&path, &text, read, seen, out)?;
            out.push((path, text));
        }
        Ok(())
    }
    let mut out = Vec::new();
    visit(script, src, read, &mut vec![beside("", script)], &mut out)?;
    Ok(out)
}

/// `name` from the folder of `at`, without `.` and with `..` followed up.
fn beside(at: &str, name: &str) -> String {
    let dir = at.rfind('/').map_or("", |i| &at[..=i]);
    let whole = if name.starts_with('/') { name.to_string() } else { format!("{dir}{name}") };
    let mut parts: Vec<&str> = Vec::new();
    for p in whole.split('/').filter(|p| !p.is_empty() && *p != ".") {
        match (p, parts.last()) {
            ("..", Some(last)) if *last != ".." => {
                parts.pop();
            }
            _ => parts.push(p),
        }
    }
    format!("{}{}", if whole.starts_with('/') { "/" } else { "" }, parts.join("/"))
}

fn strings(v: impl IntoIterator<Item = String>) -> Value {
    Value::vec(v.into_iter().map(|s| Value::str(&s)).collect())
}

/// ARGS as upstream YS has them: a number-looking argument is a number.
fn args_value(args: &[String]) -> Value {
    Value::vec(
        args.iter()
            .map(|a| match (a.parse::<i64>(), a.parse::<f64>()) {
                (Ok(n), _) => Value::Int(n),
                (_, Ok(f)) if f.is_finite() && a.chars().any(|c| c.is_ascii_digit()) => Value::Float(f),
                _ => Value::str(a),
            })
            .collect(),
    )
}

impl Script {
    /// Load the preludes, ARGV/ARGS/ENV/CWD and the script, and run it: as
    /// in upstream YS, a file that defines `main` calls `main(ARGS..)` at
    /// its end. `natives` adds the host's own functions (the engine's
    /// yaml/dump, printing) first. Gives the script and its first step.
    pub fn start(start: &Start, natives: impl FnOnce(&mut Instance)) -> Result<(Script, Step), String> {
        let mut inst = base_instance(&BTreeMap::new())?;
        inst.eval_file("script-prelude.ys", SCRIPT_PRELUDE).map_err(|e| format!("the script prelude: {e}"))?;
        // Before the packages, whose functions may read them (webdriver reads ENV).
        inst.define("clojure.core/ARGV", strings(start.args.iter().cloned()));
        inst.define("clojure.core/ARGS", args_value(start.args));
        let env = start.env.iter().map(|(k, v)| (Value::str(k), Value::str(v))).collect();
        inst.define("clojure.core/ENV", Value::map(gay_ys::map::Map::from_distinct(env)));
        inst.define("clojure.core/CWD", Value::str(start.cwd));
        // The built-in packages the script names (`requires =:: [html]`),
        // or a file it requires does, before any of their code runs.
        let names: Vec<String> = start.files.iter().map(|f| f.1.as_str()).chain([start.src]).flat_map(requires).collect();
        let packages = crate::packages::files_for(&names).map_err(|e| format!("{}: {e}", start.name))?;
        crate::packages::load(&mut inst, &packages)?;
        inst.set_call_limit(f64::INFINITY);
        natives(&mut inst);
        for (name, src) in start.files {
            inst.eval_file(name, src).map_err(|e| e.to_string())?;
        }
        let r = inst.eval_file_value_within(start.name, start.src, f64::INFINITY).map_err(|e| e.to_string())?;
        let mut script = Script { inst };
        let step = script.split(r)?;
        Ok((script, step))
    }

    /// Hand an ask's answer to its continuation.
    pub fn resume(&mut self, k: Value, answer: &Json) -> Result<Step, String> {
        let r = self.inst.call_values("call", &[k, from_json(answer)]).map_err(|e| e.to_string())?;
        self.split(r)
    }

    fn split(&mut self, r: Value) -> Result<Step, String> {
        let parts = self.inst.call_values("script-impl-split", &[r]).map_err(|e| e.to_string())?;
        let parts = crate::isolate::items(&parts).unwrap_or_default();
        match parts.first() {
            Some(Value::Str(k)) if &**k == "ask" => {
                let k_fn = parts[2].clone();
                Ok(Step::Ask { effect: to_json(&parts[1]), all: parts[3].truthy(), k: k_fn })
            }
            Some(Value::Str(k)) if &**k == "exit" => {
                let code = match &parts[1] {
                    Value::Int(n) => i32::try_from(*n).map_err(|_| format!("exit status {n} is out of range"))?,
                    other => return Err(format!("exit wants a whole number, not {}", to_json(other))),
                };
                let message = match &parts[2] {
                    Value::Nil => None,
                    Value::Str(s) => Some(s.to_string()),
                    other => Some(to_json(other).to_string()),
                };
                Ok(Step::Exit { code, message })
            }
            _ => Ok(Step::Exit { code: 0, message: None }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(src: &str, args: &[&str]) -> Result<(Script, Step), String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let env = BTreeMap::from([("HOME".to_string(), "/home/ann".to_string())]);
        Script::start(&Start { name: "t.ys", src, files: &[], args: &args, env: &env, cwd: "/work" }, |_| {})
    }

    /// An app or script can define a name a package has privately: `auth`
    /// and `session` keep calling their own.
    #[test]
    fn a_packages_private_functions_are_its_own() {
        let src = "!ys-0\nrequires =:: [session]\ndefn session-key(x): 'mine'\ndefn main(): session-key(1)\n";
        let Ok((s, _)) = start(src, &[]) else { panic!("no start") };
        let has = |n: &str| s.inst.get(n).is_some();
        assert!(has("session-key") && has("session/secure?") && !has("session-find"));
    }

    #[test]
    fn main_gets_the_arguments_and_asks_in_order() {
        let src = "!ys-0\ndefn main(a b):\n  asks:\n    t =: ask(read-file(a))\n    ask: write-file(b str(t ENV.HOME CWD count(ARGV)))\n    exit: 3 'bye'\n";
        let (mut s, step) = start(src, &["in.txt", "out.txt"]).unwrap();
        let Step::Ask { effect, all: false, k } = step else { panic!("no ask") };
        assert_eq!(effect, serde_json::json!({"file": {"op": "read", "path": "in.txt"}}));
        let Step::Ask { effect, k, .. } = s.resume(k, &serde_json::json!("hi ")).unwrap() else { panic!("no write") };
        assert_eq!(effect["file"]["text"], "hi /home/ann/work2");
        let Step::Exit { code, message } = s.resume(k, &Json::Null).unwrap() else { panic!("no exit") };
        assert_eq!((code, message.as_deref()), (3, Some("bye")));
    }

    #[test]
    fn a_plain_main_and_no_main_exit_0() {
        assert!(matches!(start("!ys-0\ndefn main(): 42\n", &[]).unwrap().1, Step::Exit { code: 0, message: None }));
        assert!(matches!(start("!ys-0\nx =: 1\n", &[]).unwrap().1, Step::Exit { code: 0, .. }));
    }

    #[test]
    fn args_are_numbers_where_they_look_like_numbers() {
        let src = "!ys-0\ndefn main(n x s): exit((n + 1) str((x * 2) s ARGV.0))\n";
        let Step::Exit { code, message } = start(src, &["4", "1.5", "a"]).unwrap().1 else { panic!() };
        assert_eq!((code, message.as_deref()), (5, Some("3.0a4")));
    }

    #[test]
    fn programs_are_asks() {
        let src = "!ys-0\ndefn main():\n  asks:\n    ask: run('ls')\n    ask: sh('ls | wc' {'cwd' 'd' 'capture' true})\n    p =: ask(spawn([1 'b'] {'out' 'log'}))\n    ask: wait-for(p)\n";
        let (mut s, step) = start(src, &[]).unwrap();
        let Step::Ask { effect, k, .. } = step else { panic!() };
        assert_eq!(effect, serde_json::json!({"run": {"argv": ["ls"]}}));
        let Step::Ask { effect, k, .. } = s.resume(k, &Json::Null).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"run": {"argv": ["sh", "-c", "ls | wc"], "cwd": "d", "capture": true}}));
        let Step::Ask { effect, k, .. } = s.resume(k, &Json::Null).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"spawn": {"argv": ["1", "b"], "out": "log"}}));
        let Step::Ask { effect, .. } = s.resume(k, &serde_json::json!({"id": 4, "pid": 99})).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"proc": {"op": "wait", "id": 4}}));
    }

    #[test]
    fn a_linked_game_is_asked() {
        let src = "!ys-0\ndefn main():\n  asks:\n    l =: ask(remote-listen({'dir' 'pong' 'web' true}))\n    ask: remote-step(2 {'keys' {'z' true}})\n    ask: remote-ask({'op' 'state'} {'timeout' 5})\n    ask: remote-shot(320)\n    ask: remote-close()\n";
        let (mut s, step) = start(src, &[]).unwrap();
        let Step::Ask { effect, k, .. } = step else { panic!() };
        assert_eq!(effect, serde_json::json!({"remote": {"op": "listen", "dir": "pong", "web": true}}));
        let Step::Ask { effect, k, .. } = s.resume(k, &serde_json::json!({"port": 1})).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"remote": {"op": "ask", "req": {"op": "step", "ticks": 2, "input": {"keys": {"z": true}}}}}));
        let Step::Ask { effect, k, .. } = s.resume(k, &Json::Null).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"remote": {"op": "ask", "req": {"op": "state"}, "timeout": 5}}));
        let Step::Ask { effect, k, .. } = s.resume(k, &Json::Null).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"remote": {"op": "ask", "req": {"op": "shot", "width": 320}}}));
        let Step::Ask { effect, .. } = s.resume(k, &Json::Null).unwrap() else { panic!() };
        assert_eq!(effect, serde_json::json!({"remote": {"op": "close"}}));
    }

    #[test]
    fn requires_loads_built_in_packages_first() {
        // html requires template: both load, before the script's own code.
        let src = "!ys-0\nrequires =:: [html]\nTOP =: html/escape('a<b')\ndefn main(): exit(0 str(TOP ' ' html/escape('&')))\n";
        let Step::Exit { message, .. } = start(src, &[]).unwrap().1 else { panic!() };
        assert_eq!(message.as_deref(), Some("a&lt;b &amp;"));
        assert_eq!(requires(src), ["html"]);
        assert_eq!(requires("requires =:: [html, 'table']  # both\n"), ["html", "table"]);
        // A comment and a game's text in a string name nothing.
        assert!(requires("!ys-0\n# requires =:: [html]\nGAME =: |\n  requires: [physics]\nout =: 'requires: [hex]'\n").is_empty());
        // A name gay-server lacks is an error.
        let e = start("!ys-0\nrequires =:: [nope]\n", &[]).err().unwrap();
        assert!(e.starts_with("t.ys: requires names \"nope\""), "{e}");
    }

    #[test]
    fn requires_loads_files_beside_the_script() {
        let disk = |p: &str| match p {
            "tools/lib.ys" => Ok("!ys-0\nrequires =:: [html, ../more.ys]\ndefn twice(x): more(x * 2)\n".to_string()),
            "more.ys" => Ok("!ys-0\nrequires =:: [tools/lib.ys]\ndefn more(x): x + 1\n".to_string()),
            _ => Err("no such file".to_string()),
        };
        let src = "!ys-0\nrequires =:: [./lib.ys, 'lib.ys']\ndefn main(): exit(twice(4) html/escape('<'))\n";
        assert!(requires(src).is_empty());
        let files = required_files("tools/t.ys", src, &disk).unwrap();
        assert_eq!(files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["more.ys", "tools/lib.ys"]);
        let start = Start { name: "tools/t.ys", src, files: &files, args: &[], env: &BTreeMap::new(), cwd: "." };
        let step = Script::start(&start, |_| {}).unwrap().1;
        assert!(matches!(step, Step::Exit { code: 9, message: Some(m) } if m == "&lt;"));
        let e = required_files("/a/t.ys", "requires =:: [../nope.ys]\n", &|p| Err(format!("read {p}"))).unwrap_err();
        assert_eq!(e, "/a/t.ys: requires ../nope.ys: read /nope.ys");
    }

    #[test]
    fn an_error_says_where() {
        let e = start("!ys-0\ndefn main(): die('no')\n", &[]).err().unwrap();
        assert!(e.contains("no"), "{e}");
    }
}
