//! `gay-engine script FILE [ARGS..]`: run a YS file as a command-line tool
//! (docs/scripts.md). ys-server-core's [`Script`] runs the code; this does
//! its asks: files, the standard input, fetch, sleep, random and crypto, one
//! at a time, or at once for `ask-all`.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ys_server_core::script::{Script, Start, Step};
use ysc_host::ysc;
use ysc::eval::R;
use ysc::value::Value as YsValue;

pub const USAGE: &str = "usage: gay-engine script FILE.ys [ARGS..]   (docs/scripts.md)";

/// Run the script named first in `args` with the rest as its arguments, and
/// exit with its status.
pub fn run(args: Vec<String>) -> ! {
    let Some(file) = args.first().filter(|a| !matches!(a.as_str(), "-h" | "--help")) else {
        eprintln!("{USAGE}");
        std::process::exit(if args.is_empty() { 2 } else { 0 });
    };
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("script: {file}: {e}");
            std::process::exit(2);
        }
    };
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let start = Start { name: file, src: &src, args: &args[1..], env: &env, cwd: &cwd };
    let code = match Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step)) {
        Ok(code) => code,
        Err(e) => {
            let _ = std::io::stdout().flush();
            eprintln!("{e}");
            1
        }
    };
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

/// Do the script's asks until it is over; its exit status.
fn drive(s: &mut Script, mut step: Step) -> Result<i32, String> {
    loop {
        match step {
            Step::Exit { code, message } => {
                if let Some(m) = message {
                    let _ = std::io::stdout().flush();
                    eprintln!("{m}");
                }
                return Ok(code);
            }
            Step::Ask { effect, all, k } => {
                let answer = if all { perform_all(effect)? } else { perform(&effect)? };
                step = s.resume(k, &answer)?;
            }
        }
    }
}

fn perform_all(effects: Value) -> Result<Value, String> {
    let Value::Array(list) = effects else { return Ok(failed("ask-all wants a list of asks")) };
    let answers: Vec<Result<Value, String>> = std::thread::scope(|sc| {
        let jobs: Vec<_> = list.iter().map(|e| sc.spawn(move || perform(e))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err("an ask panicked".into()))).collect()
    });
    answers.into_iter().collect::<Result<Vec<_>, _>>().map(Value::Array)
}

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "status": 0, "error": msg.to_string()})
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Do one ask. Err stops the script (a file or stdin ask that failed);
/// other asks answer `{"ok" false ..}` as they do in a server.
fn perform(effect: &Value) -> Result<Value, String> {
    let Some((kind, body)) = effect.as_object().and_then(|m| m.iter().next()) else {
        return Ok(failed(format!("an ask is a map like {{\"file\" {{..}}}}, not {effect}")));
    };
    Ok(match kind.as_str() {
        "file" => file(body)?,
        "stdin" => {
            let mut t = String::new();
            std::io::stdin().read_to_string(&mut t).map_err(|e| format!("read-stdin: {e}"))?;
            Value::String(t)
        }
        "fetch" => fetch(body),
        "sleep" => match body.as_f64().filter(|n| *n >= 0.0 && n.is_finite()) {
            Some(ms) => {
                std::thread::sleep(Duration::from_secs_f64(ms / 1000.0));
                Value::Null
            }
            None => failed("sleep wants milliseconds"),
        },
        "random" => ys_server_core::crypto::random(body, |b| getrandom::fill(b).map_err(|e| e.to_string())),
        "sql" | "sql-batch" | "kv" | "blob" | "channel" | "password-hash" | "password-check" => {
            failed(format!("{kind} is for gay-server apps, not scripts"))
        }
        k => match ys_server_core::crypto::perform(effect, now_ms()) {
            Some(a) => a,
            None => {
                let mut kinds: Vec<&str> = ys_server_core::script::SCRIPT_KINDS.to_vec();
                kinds.extend(["fetch", "sleep", "random", "hash", "hmac", "same", "jwt", "sign-jwt"]);
                failed(format!("unknown ask {k:?} (asks in scripts: {})", kinds.join(", ")))
            }
        },
    })
}

/// A fetch from a script may reach any host: the script is the user's own
/// tool, not a game or an app on the web.
fn fetch(body: &Value) -> Value {
    let mut e = body.clone();
    if !e.is_object() {
        return failed("fetch wants {\"url\" ..}");
    }
    e["id"] = json!("fetch");
    let host = e.get("url").and_then(Value::as_str).and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_string));
    let allow: Vec<String> = host.into_iter().collect();
    match crate::http::check(&e, &allow) {
        Ok(req) => ys_server_core::asks::reword(crate::http::send(&req).value),
        Err(a) => ys_server_core::asks::reword(a),
    }
}

fn file(body: &Value) -> Result<Value, String> {
    let op = body.get("op").and_then(Value::as_str).unwrap_or("");
    let path = body.get("path").and_then(Value::as_str);
    let to = body.get("to").and_then(Value::as_str);
    let need = |p: Option<&str>, what: &str| p.map(str::to_string).ok_or_else(|| format!("{op}: wants a {what}"));
    let fail = |p: &str, e: std::io::Error| format!("{op} {p}: {e}");
    Ok(match op {
        "read" => {
            let p = need(path, "path")?;
            Value::String(std::fs::read_to_string(&p).map_err(|e| fail(&p, e))?)
        }
        "write" | "append" => {
            let p = need(path, "path")?;
            let text = body.get("text").and_then(Value::as_str).unwrap_or("");
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(op == "append")
                .truncate(op == "write")
                .open(&p)
                .map_err(|e| fail(&p, e))?;
            f.write_all(text.as_bytes()).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "exists" => Value::Bool(Path::new(&need(path, "path")?).exists()),
        "list" => {
            let p = need(path, "path")?;
            let mut names: Vec<String> = std::fs::read_dir(&p)
                .map_err(|e| fail(&p, e))?
                .filter_map(|d| d.ok().map(|d| d.file_name().to_string_lossy().into_owned()))
                .collect();
            names.sort();
            json!(names)
        }
        "mkdir" => {
            let p = need(path, "path")?;
            std::fs::create_dir_all(&p).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "copy" => {
            let (p, t) = (need(path, "path")?, need(to, "to")?);
            std::fs::copy(&p, &t).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "move" => {
            let (p, t) = (need(path, "path")?, need(to, "to")?);
            std::fs::rename(&p, &t).map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "remove" => {
            let p = need(path, "path")?;
            let r = if Path::new(&p).is_dir() { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) };
            r.map_err(|e| fail(&p, e))?;
            Value::Null
        }
        "remove-tree" => {
            let p = need(path, "path")?;
            if Path::new(&p).exists() {
                std::fs::remove_dir_all(&p).map_err(|e| fail(&p, e))?;
            }
            Value::Null
        }
        "temp-dir" => {
            let mut b = [0u8; 6];
            getrandom::fill(&mut b).map_err(|e| e.to_string())?;
            let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
            let p = std::env::temp_dir().join(format!("gay-script-{name}"));
            std::fs::create_dir_all(&p).map_err(|e| fail(&p.display().to_string(), e))?;
            Value::String(p.display().to_string())
        }
        other => return Err(format!("file: unknown op {other:?}")),
    })
}

// ---- printing: straight to stdout and stderr, as the script runs

fn text_of(a: &[YsValue], sep: &str) -> String {
    let mut s = String::new();
    for (i, x) in a.iter().enumerate() {
        if i > 0 {
            s.push_str(sep);
        }
        ysc::value::print(x, false, &mut s);
    }
    s
}

fn say(a: &[YsValue]) -> R<YsValue> {
    println!("{}", text_of(a, ""));
    Ok(YsValue::Nil)
}

fn println_fn(a: &[YsValue]) -> R<YsValue> {
    println!("{}", text_of(a, " "));
    Ok(YsValue::Nil)
}

fn out(a: &[YsValue]) -> R<YsValue> {
    print!("{}", text_of(a, ""));
    let _ = std::io::stdout().flush();
    Ok(YsValue::Nil)
}

fn warn(a: &[YsValue]) -> R<YsValue> {
    let _ = std::io::stdout().flush();
    eprintln!("{}", text_of(a, ""));
    Ok(YsValue::Nil)
}

/// The engine's yaml/load and yaml/dump, and printing that goes out at once.
fn install(inst: &mut ysc_host::Instance) {
    crate::yaml_fns::install(inst);
    inst.define_native("clojure.core/say", say, 0);
    inst.define_native("clojure.core/println", println_fn, 0);
    inst.define_native("clojure.core/out", out, 0);
    inst.define_native("clojure.core/warn", warn, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_src(src: &str, args: &[&str]) -> Result<i32, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let env = BTreeMap::new();
        let start = Start { name: "t.ys", src, args: &args, env: &env, cwd: "." };
        Script::start(&start, install).and_then(|(mut s, step)| drive(&mut s, step))
    }

    #[test]
    fn files_lists_and_exit_status() {
        let d = std::env::temp_dir().join(format!("gay-script-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let src = r#"!ys-0
defn main(dir):
  asks:
    ask: make-dir("$dir/a/b")
    ask: write-file("$dir/a/b/x.yaml" yaml/dump(hash-map("n" 3)))
    text =: ask(read-file("$dir/a/b/x.yaml"))
    data =: yaml/load(text)
    for-asks [w ["x" "y"]]:
      ask: append-file("$dir/log.txt" "$w$(data.n)\n")
    ask: copy-file("$dir/log.txt" "$dir/a/log2.txt")
    names =: ask(list-dir("$dir/a"))
    there =: ask(file-exists?("$dir/nope"))
    xs =: ask-all([sleep(1) sleep(1) random-hex(2)])
    when there: exit(9)
    exit: (count(names) + count(xs)) "done"
"#;
        assert_eq!(run_src(src, &[d.to_str().unwrap()]), Ok(5));
        assert_eq!(std::fs::read_to_string(d.join("a/log2.txt")).unwrap(), "x3\ny3\n");
        let missing = run_src("!ys-0\ndefn main(): ask(read-file('/no/such/file'))\n", &[]);
        assert!(missing.as_ref().is_err_and(|e| e.starts_with("read /no/such/file")), "{missing:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
