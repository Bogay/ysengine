//! Yarn Spinner's own test plans (crates/gay-yarn/tests/yarn-spinner, MIT),
//! played through the yarn package's runner: each script is compiled by the
//! yarn native plugin and run by `dlg-start`, `dlg-step` and `dlg-choose`
//! the way Yarn Spinner's test harness runs it, and what the dialogue shows
//! (lines, options, commands) must be what the plan says.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// One run of a plan: where it starts, the variables set before it, the
/// options it picks and what it should show.
#[derive(Default, Clone)]
struct Run {
    start: Option<String>,
    saliency: Option<String>,
    sets: serde_json::Map<String, Value>,
    selects: Vec<usize>,
    expect: Vec<String>,
}

fn value(v: &str) -> Value {
    let v = v.trim();
    match v {
        "true" => json!(true),
        "false" => json!(false),
        _ => match v.parse::<f64>() {
            Ok(n) => json!(n),
            Err(_) => json!(v.trim_matches('"')),
        },
    }
}

/// The plan's runs. A `select: 0` (every option unavailable) means the
/// dialogue went on by itself, so those options are not shown here.
fn plan(text: &str) -> Vec<Run> {
    let mut runs = vec![Run::default()];
    let mut saliency = None;
    for raw in text.lines() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with("//") {
            continue;
        }
        if l == "---" {
            runs.push(Run {
                saliency: saliency.clone(),
                ..Run::default()
            });
            continue;
        }
        let r = runs.last_mut().unwrap();
        let (k, v) = l.split_once(':').unwrap_or((l, ""));
        let v = v.trim();
        match k {
            "saliency" => {
                saliency = Some(v.to_string());
                r.saliency = saliency.clone();
            }
            "start" | "node" => r.start = Some(v.to_string()),
            "set" => {
                let (name, val) = v.split_once('=').unwrap();
                r.sets.insert(name.trim().to_string(), value(val));
            }
            "select" => {
                let n: usize = v.parse().unwrap();
                if n == 0 {
                    while r.expect.last().is_some_and(|e| e.starts_with("option:")) {
                        r.expect.pop();
                    }
                } else {
                    r.selects.push(n);
                    r.expect.push(format!("select: {n}"));
                }
            }
            "stop" => r.expect.push("stop".into()),
            "line" | "option" | "command" => {
                // `text`, then tags or [disabled].
                let open = v.find('`').unwrap();
                let close = v.rfind('`').unwrap();
                let mut e = format!("{k}: {}", &v[open..=close]);
                if v[close + 1..].contains("[disabled]") {
                    e.push_str(" [disabled]");
                }
                r.expect.push(e);
            }
            _ => panic!("unknown test plan step {l:?}"),
        }
    }
    // A plan ends with stop; runs without lines of their own still stop.
    for r in &mut runs {
        if r.expect.last().map(String::as_str) != Some("stop") {
            r.expect.push("stop".into());
        }
    }
    runs
}

/// The game that plays every case in init and keeps what each showed.
const MAIN: &str = r#"!ys-0
defn config()::
  title: yarn conformance
  requires: [yarn]

defn t-assert(s a):
  if first(a): true throw(ex-info("assert failed" {}))

defn t-sum(s a): apply(+ a)

FNS =: hash-map("assert" t-assert "add_three_operands" t-sum "adds_all" t-sum "adds_two" \(_2.0 + 2) "adds_one" \(_2.0 + 1) "get_quest_status" \(str("In" "Progress")))

defn t-tick(x): str("`" x "`")

defn t-say(kind x): str(kind ":" " " t-tick(x))

defn t-option(o): str(t-say("option" get(o "full")) if(get(o "enabled") "" " [disabled]"))

# Commands the dialogue queued as events, in order.
defn t-drain(s out):
  evs =: filter(\(clojure::string/starts-with?(str(get(_ "name")) "dlg.")) events(s))
  vector: events-clear(s) vec(concat(out map(\(t-say("command" get(_ "text"))) evs)))

defn t-run(s run):
  opts =: hash-map("functions" FNS "saliency" get(run "saliency" "best"))
  s1 =: reduce-kv(fn([acc k v] dlg-set(acc k v)) s get(run "sets" {}))
  s2 =: dlg-start(s1 get(run "start" "Start") opts)
  loop [st s2 out [] sel get(run "selects" []) n 0]:
    r =: t-drain(st out)
    st2 =: r.0
    out2 =: r.1
    status =: dlg-status(st2)
    cond:
      (n > 5000): vector(st2 conj(out2 "too many steps"))
      (status == "line"): recur(dlg-step(st2 opts) conj(out2 t-say("line" get(dlg-line(st2) "full"))) sel (n + 1))
      (status == "wait"): recur(dlg-step(st2 opts) out2 sel (n + 1))
      (status == "options"):
        shown =: map(t-option dlg-options(st2))
        k =: first(sel)
        if k:
          then: recur(dlg-choose(st2 (k - 1) opts) vec(concat(out2 shown vector(str("select" ":" " " k)))) rest(sel) (n + 1))
          else: vector(st2 vec(concat(out2 shown vector("no select left"))))
      else: vector(st2 conj(out2 "stop"))

defn t-case-run(c):
  s0 =: dlg-load(hash-map("seed" 1) get(c "files"))
  r =: reduce(fn([acc run] t-run-into(acc run)) vector(s0 vector()) get(c "runs"))
  =>: r.1

defn t-case(c):
  try: t-case-run(c) catch(Exception e vector(vector(str("error" ":" " " ex-message(e)))))

defn t-run-into(acc run):
  r =: t-run(acc.0 run)
  vector: r.0 conj(acc.1 r.1)

defn init(env):
  cases =: get(get(env "data") "cases")
  =>: hash-map("out" zipmap(map(\(get(_ "name")) cases) map(t-case cases)))

defn update(s in): s
defn view(s): vector()
"#;

/// Cases whose plans this runner doesn't match, and why.
const KNOWN: &[(&str, &str)] = &[];

#[test]
fn yarn_spinner_test_plans() {
    let dir = root().join("crates/gay-yarn/tests/yarn-spinner");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "testplan"))
        .collect();
    names.sort();
    let mut cases = Vec::new();
    let mut plans = Vec::new();
    for p in &names {
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let script = std::fs::read_to_string(p.with_extension("yarn")).unwrap();
        let runs = plan(&std::fs::read_to_string(p).unwrap());
        cases.push(json!({
            "name": name,
            "files": {name.clone(): script},
            "runs": runs.iter().map(|r| json!({
                "start": r.start.clone().unwrap_or_else(|| "Start".into()),
                "saliency": r.saliency.clone().unwrap_or_else(|| "best".into()),
                "sets": r.sets,
                "selects": r.selects,
            })).collect::<Vec<_>>(),
        }));
        plans.push((name, runs));
    }
    let game = std::env::temp_dir().join(format!("gay-yarn-plans-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&game);
    std::fs::create_dir_all(game.join("data")).unwrap();
    std::fs::write(game.join("main.ys"), MAIN).unwrap();
    std::fs::write(game.join("data/cases.json"), json!(cases).to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("shot")
        .arg(&game)
        .arg("--out")
        .arg(game.join("shot.png"))
        .args(["--ticks", "1", "--state"])
        .arg(game.join("state.json"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&game);
    let mut bad = Vec::new();
    let mut passed = 0;
    for (name, runs) in &plans {
        let got: Vec<Vec<String>> = match &state["out"][name] {
            Value::Array(a) => a
                .iter()
                .map(|r| {
                    r.as_array()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_str().unwrap().to_string())
                        .collect()
                })
                .collect(),
            other => panic!("{name}: no output ({other})"),
        };
        let want: Vec<Vec<String>> = runs.iter().map(|r| r.expect.clone()).collect();
        let known = KNOWN.iter().any(|(n, _)| n == name);
        match (got == want, known) {
            (true, false) => passed += 1,
            (true, true) => bad.push(format!("{name} passes now: take it out of KNOWN")),
            (false, true) => {}
            (false, false) => {
                let mut msg = format!("{name}:");
                for (k, (g, w)) in got
                    .iter()
                    .zip(want.iter().chain(std::iter::repeat(&vec![])))
                    .enumerate()
                {
                    if g != w {
                        msg += &format!("\n  run {}:", k + 1);
                        for i in 0..g.len().max(w.len()) {
                            let (a, b) = (
                                g.get(i).map(String::as_str).unwrap_or("-"),
                                w.get(i).map(String::as_str).unwrap_or("-"),
                            );
                            msg += &format!(
                                "\n    {} got {a}\n      want {b}",
                                if a == b { " " } else { "!" }
                            );
                        }
                    }
                }
                bad.push(msg);
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{passed} plans pass, {} don't:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
