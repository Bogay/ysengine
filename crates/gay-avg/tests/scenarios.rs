//! Parity with avgc: every scenario in avgc's `scenarios/` (copied into
//! tests/avgc by scripts/sync-avgc.sh, with the IRs they play) plays through
//! the plugin's native functions as the avg package calls them: one
//! `avg-step` per answer, the state going out to YS data and back each
//! time. Each must give the scenario's expected ending, variables, lines
//! or error, and the same transcript, ending and variables as avgc's VM
//! running uninterrupted (as `avgc run` plays it).

use avg_vm::expr::Value as AValue;
use avg_vm::vm::{Suspend, Vm};
use gay_plugin::NativePlugin;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use gay_ys::value::{Value, from_json, to_json};

/// A native call that must work.
fn ok(r: gay_ys::eval::R<Value>) -> Value {
    r.unwrap_or_else(|e| panic!("{}", gay_ys::eval::flow_msg(&e)))
}

/// A native call that must fail: its message.
fn fails(r: gay_ys::eval::R<Value>) -> String {
    match r {
        Ok(v) => panic!("worked: {}", gay_ys::value::pr_str(&v)),
        Err(e) => gay_ys::eval::flow_msg(&e),
    }
}

fn native(name: &str) -> gay_ys::eval::NativeFn {
    gay_avg::Avg.functions().iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}")).f
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/avgc")
}

#[derive(Debug, PartialEq)]
struct Run {
    transcript: Vec<String>,
    ending: Option<Option<String>>,
    error: Option<String>,
    vars: BTreeMap<String, Json>,
}

fn pick(visible: &[String], input: Option<&Json>) -> Result<usize, String> {
    match input {
        None => Err(format!("inputs exhausted at a choice: {visible:?}")),
        Some(Json::String(t)) => visible.iter().position(|v| v == t).ok_or_else(|| format!("option {t:?} not visible; visible: {visible:?}")),
        Some(Json::Number(n)) => n.as_u64().map(|i| i as usize).filter(|&i| i < visible.len()).ok_or_else(|| format!("option {n} not visible")),
        Some(_) => Err(format!("expected a choice among {visible:?}, got an external value")),
    }
}

fn provided(var: &str, input: Option<&Json>) -> Result<Json, String> {
    match input {
        Some(Json::Object(m)) if m.len() == 1 && m.contains_key(var) => Ok(m[var].clone()),
        None => Err(format!("inputs exhausted at input `{var}`")),
        Some(_) => Err(format!("expected {{\"{var}\": value}} for input `{var}`")),
    }
}

fn go(input: Option<&Json>, hook: &str) -> Result<String, String> {
    match input {
        Some(Json::Object(m)) if m.len() == 1 => m.get("go").and_then(Json::as_str).map(String::from).ok_or_else(|| format!("expected {{\"go\": event}} at dispatch `{hook}`")),
        None => Err(format!("inputs exhausted at dispatch `{hook}`")),
        Some(_) => Err(format!("expected {{\"go\": event}} at dispatch `{hook}`")),
    }
}

/// The scenario through the plugin: answers as YS data, the state round
/// tripping through YS values on every step.
fn through_plugin(ir: &str, sc: &Json) -> Run {
    let debug = sc.get("debug").and_then(Json::as_bool).unwrap_or(true);
    let opts = from_json(&json!({"debug": debug}));
    let ir = Value::str(ir);
    let step = native("avg-step");
    let mut inputs = sc["inputs"].as_array().cloned().unwrap_or_default().into_iter();
    let mut transcript = Vec::new();
    let mut state = ok(native("avg-start")(&[ir.clone()]));
    let mut answer = Value::Nil;
    let mut vars = BTreeMap::new();
    let mut steps = 0;
    // An answer's entry, written once the story takes it (as avgc's runner does).
    let mut pending: Option<String> = None;
    let result: Result<Option<String>, String> = (|| loop {
        steps += 1;
        if steps > 100_000 {
            return Err("ran too long".into());
        }
        let r = step(&[ir.clone(), state.clone(), answer.clone(), opts.clone()]).map_err(|e| gay_ys::eval::flow_msg(&e))?;
        transcript.extend(pending.take());
        let r = to_json(&r);
        state = from_json(&r["state"]);
        vars = r["state"]["vars"].as_object().map(|m| m.clone().into_iter().collect()).unwrap_or_default();
        let s = &r["suspend"];
        let k = s["kind"].as_str().unwrap();
        answer = match k {
            "line" => {
                let plain = s["text"].as_str().unwrap();
                transcript.push(match s["speaker"].as_str() {
                    Some(who) => format!("{who}: {plain}"),
                    None => format!("({plain})"),
                });
                Value::str("advance")
            }
            "choice" => {
                let visible: Vec<String> = s["options"].as_array().unwrap().iter().map(|o| o.as_str().unwrap().to_string()).collect();
                let i = pick(&visible, inputs.next().as_ref())?;
                pending = Some(format!("> {}", visible[i]));
                from_json(&json!({"choose": i}))
            }
            "wait" => Value::str("advance"),
            "input" => {
                let var = s["var"].as_str().unwrap();
                let v = provided(var, inputs.next().as_ref())?;
                let shown: AValue = serde_json::from_value(v.clone()).map_err(|_| format!("{v} is not a valid value for external `{var}`"))?;
                pending = Some(format!("< {var} = {shown}"));
                from_json(&json!({"provide": v}))
            }
            "dispatch" => {
                let g = go(inputs.next().as_ref(), s["hook"].as_str().unwrap())?;
                pending = Some(format!("@ {g}"));
                if g == "idle" && s["idle"] == true { Value::str("idle") } else { from_json(&json!({"go": g})) }
            }
            "end" => return Ok(s["ending"].as_str().map(String::from)),
            other => panic!("unknown suspend kind {other}"),
        };
    })();
    match result {
        Ok(e) => Run { transcript, ending: Some(e), error: None, vars },
        Err(e) => Run { transcript, ending: None, error: Some(e), vars },
    }
}

/// The scenario on avgc's VM, run uninterrupted (avgc's `play`).
fn reference(ir: &avg_vm::ir::Ir, sc: &Json) -> Run {
    let debug = sc.get("debug").and_then(Json::as_bool).unwrap_or(true);
    let mut transcript = Vec::new();
    let mut vm = match Vm::new(ir, debug) {
        Ok(vm) => vm,
        Err(e) => return Run { transcript, ending: None, error: Some(e), vars: BTreeMap::new() },
    };
    let mut inputs = sc["inputs"].as_array().cloned().unwrap_or_default().into_iter();
    let result: Result<Option<String>, String> = (|| loop {
        match vm.step()? {
            Suspend::Line { speaker, plain, .. } => {
                transcript.push(match speaker {
                    Some(s) => format!("{s}: {plain}"),
                    None => format!("({plain})"),
                });
                vm.advance()?;
            }
            Suspend::Choice { visible } => {
                let i = pick(&visible, inputs.next().as_ref())?;
                let t = vm.choose(i)?;
                transcript.push(format!("> {t}"));
            }
            Suspend::Wait { .. } => vm.advance()?,
            Suspend::Input { var } => {
                let v = provided(&var, inputs.next().as_ref())?;
                let v: AValue = serde_json::from_value(v.clone()).map_err(|_| format!("{v} is not a valid value for external `{var}`"))?;
                vm.provide(v.clone())?;
                transcript.push(format!("< {var} = {v}"));
            }
            Suspend::Dispatch { hook, idle, .. } => {
                let g = go(inputs.next().as_ref(), &hook)?;
                if g == "idle" && idle { vm.go(None)? } else { vm.go(Some(&g))? }
                transcript.push(format!("@ {g}"));
            }
            Suspend::Halt { ending } => return Ok(ending),
        }
    })();
    let vars = vm.ix.names.iter().cloned().zip(vm.vars.iter().map(|v| serde_json::to_value(v).unwrap())).collect();
    match result {
        Ok(e) => Run { transcript, ending: Some(e), error: None, vars },
        Err(e) => Run { transcript, ending: None, error: Some(e), vars },
    }
}

#[test]
fn avgc_scenarios_play_the_same_through_the_plugin() {
    let mut played = 0;
    let mut failures = Vec::new();
    let stories = ["tutorial", "wuxia", "gullhaven", "battle", "zh", "heist"];
    for story in stories {
        let text = std::fs::read_to_string(dir().join(format!("{story}.ir.json"))).unwrap();
        let ir = gay_avg::parse(&text).unwrap_or_else(|e| panic!("{story}: {e}"));
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir().join("scenarios").join(story)).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        for f in files {
            let sc: Json = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            let name = format!("{story}/{}", f.file_name().unwrap().to_string_lossy());
            let got = through_plugin(&text, &sc);
            let want = reference(&ir, &sc);
            let mut problems = Vec::new();
            let expect = &sc["expect"];
            match (expect.get("error_contains").and_then(Json::as_str), &got.error) {
                (Some(w), Some(g)) if g.contains(w) => {}
                (Some(w), g) => problems.push(format!("expected an error containing {w:?}, got {g:?}")),
                (None, Some(g)) => problems.push(format!("unexpected error: {g}")),
                (None, None) => {}
            }
            if let Some(w) = expect.get("ending").and_then(Json::as_str)
                && got.ending != Some(Some(w.to_string()))
            {
                problems.push(format!("expected ending {w:?}, got {:?}", got.ending));
            }
            for (k, w) in expect.get("vars").and_then(Json::as_object).into_iter().flatten() {
                if got.vars.get(k) != Some(w) {
                    problems.push(format!("expected {k} = {w}, got {:?}", got.vars.get(k)));
                }
            }
            for l in expect.get("lines").and_then(Json::as_array).into_iter().flatten() {
                let l = l.as_str().unwrap();
                if !got.transcript.iter().any(|t| t.contains(l)) {
                    problems.push(format!("transcript lacks {l:?}"));
                }
            }
            // The same run as avgc's VM uninterrupted (errors as text may
            // differ in their prefix: the plugin names avg-step).
            if got.transcript != want.transcript || got.ending != want.ending || got.error.is_some() != want.error.is_some() {
                problems.push(format!("differs from avgc's VM:\n  plugin {got:?}\n  avgc   {want:?}"));
            }
            if got.error.is_none() && got.vars != want.vars {
                problems.push(format!("vars differ from avgc's VM: {:?} vs {:?}", got.vars, want.vars));
            }
            if !problems.is_empty() {
                failures.push(format!("{name}: {}", problems.join("; ")));
            }
            played += 1;
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(played, 25, "every scenario in tests/avgc/scenarios");
}

#[test]
fn a_state_resumes_after_the_story_is_rebuilt() {
    let text = std::fs::read_to_string(dir().join("tutorial.ir.json")).unwrap();
    let step = native("avg-step");
    let ir = Value::str(&text);
    let st = ok(native("avg-start")(&[ir.clone()]));
    let r = to_json(&ok(step(&[ir.clone(), st, Value::Nil])));
    assert_eq!(r["suspend"]["kind"], "line", "{r}");
    let first = r["suspend"]["text"].clone();
    // The same state on the same build stops at the same line, and nil
    // there doesn't move on.
    let again = to_json(&ok(step(&[ir.clone(), from_json(&r["state"]), Value::Nil])));
    assert_eq!(again["suspend"]["text"], first);
    // A rebuilt story whose line changed: the op id is gone, so the state
    // falls back to the start of its scene, with a warning.
    let at = r["state"]["at"].as_str().unwrap().to_string();
    let edited = text.replace(&format!("\"{at}\""), "\"renamed-op-id\"");
    assert_ne!(edited, text);
    let moved = to_json(&ok(step(&[Value::str(&edited), from_json(&r["state"]), Value::Nil])));
    let w = moved["warnings"].as_array().unwrap();
    assert!(w.iter().any(|w| w.as_str().unwrap().contains("is gone")), "{moved}");
}

#[test]
fn rich_text_comes_out_as_spans() {
    let text = std::fs::read_to_string(dir().join("tutorial.ir.json")).unwrap();
    let step = native("avg-step");
    let ir = Value::str(&text);
    let mut st = ok(native("avg-start")(&[ir.clone()]));
    let mut ans = Value::Nil;
    // Walk to the line with bold and shaky text (tutorial, "Writing dialogue").
    for _ in 0..200 {
        let r = to_json(&ok(step(&[ir.clone(), st.clone(), ans.clone()])));
        let s = &r["suspend"];
        let spans = s["spans"].as_array().cloned().unwrap_or_default();
        if spans.iter().any(|x| x["bold"] == true) && spans.iter().any(|x| x["fx"] == "shake") {
            let joined: String = spans.iter().map(|x| x["text"].as_str().unwrap()).collect();
            assert_eq!(joined, s["text"].as_str().unwrap());
            return;
        }
        st = from_json(&r["state"]);
        ans = match s["kind"].as_str().unwrap() {
            "choice" => from_json(&json!({"choose": 0})),
            "input" => from_json(&json!({"provide": s["values"][1]})),
            "end" => break,
            _ => Value::str("advance"),
        };
    }
    panic!("no line with bold and shaky text");
}

#[test]
fn bad_answers_and_states_are_errors() {
    let text = std::fs::read_to_string(dir().join("tutorial.ir.json")).unwrap();
    let ir = Value::str(&text);
    let step = native("avg-step");
    let st = ok(native("avg-start")(&[ir.clone()]));
        assert!(fails(step(&[ir.clone(), st.clone(), Value::str("advance")])).contains("hasn't started"));
    assert!(fails(step(&[ir.clone(), Value::Int(3)])).contains("not a story state"));
    assert!(fails(step(&[ir.clone(), st.clone(), Value::str("jump")])).contains("want an answer"));
    let r = to_json(&ok(step(&[ir.clone(), st, Value::Nil])));
    assert!(fails(step(&[ir.clone(), from_json(&r["state"]), from_json(&json!({"choose": 0}))])).contains("not at a choice"));
    assert!(fails(native("avg-story")(&[Value::str("{}")])).contains("not a story IR"));
    let meta = to_json(&ok(native("avg-story")(&[ir])));
    assert_eq!(meta["script-id"], "tutorial");
    assert_eq!(meta["vars"]["dice"]["external"], true);
    assert_eq!(meta["vars"]["dice"]["values"], json!(["none", "low", "high"]));
}

/// Outside input: an IR that `avgc build` didn't write. Edit the tutorial's
/// IR at many places (numbers to out-of-range ones, names to unknown ones,
/// values to the wrong type) and play each for a while: errors are fine, a
/// panic isn't. (The fuzzer's `story` case does this at random.)
#[test]
fn broken_irs_are_errors_not_panics() {
    fn leaves(j: &Json, path: &mut Vec<Json>, out: &mut Vec<Vec<Json>>) {
        match j {
            Json::Object(m) => m.iter().for_each(|(k, v)| {
                path.push(Json::String(k.clone()));
                leaves(v, path, out);
                path.pop();
            }),
            Json::Array(a) => a.iter().enumerate().for_each(|(i, v)| {
                path.push(json!(i));
                leaves(v, path, out);
                path.pop();
            }),
            _ => out.push(path.clone()),
        }
    }
    fn at<'a>(j: &'a mut Json, path: &[Json]) -> &'a mut Json {
        path.iter().fold(j, |j, k| match k {
            Json::String(k) => &mut j[k.as_str()],
            k => &mut j[k.as_u64().unwrap() as usize],
        })
    }
    let text = std::fs::read_to_string(dir().join("tutorial.ir.json")).unwrap();
    let ir: Json = serde_json::from_str(&text).unwrap();
    let mut all = Vec::new();
    leaves(&ir, &mut Vec::new(), &mut all);
    let step = native("avg-step");
    let cases: usize = std::env::var("AVG_MUTATIONS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut seed: u64 = 7;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let swaps = [json!(100000), json!(-1), json!(0), json!("nowhere"), json!(true), json!(null), json!([]), json!({"t": "fx", "c": [{"t": "var", "name": "x"}]})];
    for n in 0..cases {
        let mut bad = ir.clone();
        let p = &all[next() % all.len()];
        *at(&mut bad, p) = swaps[next() % swaps.len()].clone();
        let bad = Value::str(&bad.to_string());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Ok(mut st) = native("avg-start")(&[bad.clone()]) else { return };
            let mut ans = Value::Nil;
            for i in 0..80usize {
                let Ok(r) = step(&[bad.clone(), st.clone(), ans.clone()]) else { return };
                let r = to_json(&r);
                st = from_json(&r["state"]);
                let s = &r["suspend"];
                ans = from_json(&match s["kind"].as_str().unwrap() {
                    "choice" => json!({"choose": i % s["options"].as_array().unwrap().len().max(1)}),
                    "input" => json!({"provide": s["values"].get(0).cloned().unwrap_or(json!(0))}),
                    "dispatch" => s["options"].get(0).map_or(json!("idle"), |o| json!({"go": o["name"]})),
                    "end" => return,
                    _ => json!("advance"),
                });
            }
        }));
        assert!(r.is_ok(), "case {n}: {p:?} edited panicked");
    }
}
