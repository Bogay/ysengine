//! AVG stories built by [avgc](https://github.com/Bogay/avgc), a native
//! plugin: a story written in Typst, linked and verified by `avgc build`
//! into `story/<name>.ir.json`, played by avgc's own VM (crate `avg-vm`,
//! copied into crates/avg-vm), so the game runs the code avgc's verifier
//! and scenarios check.
//!
//! ```yaml
//! meta =: avg-story(env.story.tutorial)    # characters, variables, endings ...
//! st =: avg-start(env.story.tutorial)      # the state before the first line
//! r =: avg-step(env.story.tutorial st)     # run to the first line, choice, wait ...
//! #   {"state" {...} "suspend" {"kind" "line" "speaker" "ada" "text" "Hi!" ...} "stage" [...]}
//! r =: avg-step(env.story.tutorial r.state "advance")
//! ```
//!
//! A game asks for it with `requires: [avg]`, which also loads the YS half
//! (`plugins/avg/`): `avg-load`, `avg-update`, `avg-view` and the rest,
//! which keep the story's state in the game's state map. These functions
//! keep nothing between calls: each one reads the IR text again (about
//! 0.2 ms for avgc's tutorial, 1.4 ms for its 230 KB stress story), which
//! happens only on a player action, never every tick.
//!
//! The state is avgc's plain-data state (`avg_vm::state`): the position as an
//! op id and the variables by name, so a state taken before a story was
//! edited and rebuilt resumes on the new build at the same line (or the
//! start of its scene, with a warning).
//!
//! See docs/plugins/avg.md for the shapes and the package.

use avg_vm::expr::Value as AValue;
use avg_vm::ir::{IR_VERSION, Ir, Op};
use avg_vm::state::State;
use avg_vm::vm::{Suspend, Vm, domain};
use gay_plugin::{NativeFunction, NativePlugin};
use serde_json::{Value as Json, json};
use gay_ys::eval::{R, err};
use gay_ys::value::{Value, from_json, to_json};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Avg;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "avg-story",
        args: "ir",
        min_args: 1,
        doc: "A story IR's (story/<name>.ir.json text) metadata: {\"script-id\" \"characters\" \"animations\" \"vars\" \"scenes\" \"endings\" \"events\"}, or an error saying why it can't be played.",
        f: avg_story,
    },
    NativeFunction {
        name: "avg-start",
        args: "ir",
        min_args: 1,
        doc: "The state before the story's first line: {\"at\" nil \"vars\" {name value} \"stack\" [] ...}. avg-step runs it.",
        f: avg_start,
    },
    NativeFunction {
        name: "avg-step",
        args: "ir state answer? opts?",
        min_args: 2,
        doc: "Answer the story (nil: run to where the state is; \"advance\"; {\"choose\" i}; {\"provide\" v}; {\"go\" event}; \"idle\") and run to the next suspension: {\"state\" \"suspend\" \"stage\" \"warnings\"}. opts {\"debug\" false} skips contract checks.",
        f: avg_step,
    },
];

impl NativePlugin for Avg {
    fn name(&self) -> &'static str {
        "avg"
    }

    fn description(&self) -> &'static str {
        "AVG stories built and verified by avgc: story/*.ir.json played by avgc's VM (avg-story, avg-start, avg-step)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    /// avgc's VM is vendored from its own repository (crates/avg-vm/UPSTREAM).
    fn notice(&self) -> Option<&'static str> {
        Some(concat!("Includes avg-vm, the story VM of avgc (https://github.com/Bogay/avgc):\n\n", include_str!("../../avg-vm/LICENSE")))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

fn text_of<'a>(f: &str, v: &'a Value) -> R<&'a str> {
    match v {
        Value::Str(s) => Ok(s),
        Value::Nil => err(format!("{f}: no story (want the text of a story/<name>.ir.json)")),
        other => err(format!("{f}: want a story IR's text, got {}", other.type_name())),
    }
}

/// Read a story IR: the outside-input parser for `story/*.ir.json`
/// (crates/gay-formats/src/load.rs `InputKind::Story`, fuzzed by crates/fuzz-cases).
#[allow(clippy::disallowed_methods)]
pub fn parse(text: &str) -> Result<Ir, String> {
    let ir: Result<Ir, _> = serde_json::from_str(text);
    match ir {
        Ok(ir) if ir.ir_version == IR_VERSION => check(ir),
        Ok(ir) => Err(format!("this story was built for IR {}; this engine plays IR {IR_VERSION}: build it again with a matching avgc", ir.ir_version)),
        Err(e) => {
            // Name the version when that is why it doesn't read.
            let v: Result<Json, _> = serde_json::from_str(text);
            match v.ok().and_then(|v| v.get("ir_version").and_then(Json::as_str).map(String::from)) {
                Some(v) if v != IR_VERSION => Err(format!("this story was built for IR {v}; this engine plays IR {IR_VERSION}: build it again with a matching avgc")),
                _ => Err(format!("not a story IR (story/<name>.ir.json from avgc build): {e}")),
            }
        }
    }
}

/// The links the VM indexes without checking (it trusts `avgc build`).
/// Outside input can be any JSON, so check them here, where a bad one is an
/// error and not a panic.
fn check(ir: Ir) -> Result<Ir, String> {
    let n = ir.ops.len();
    if n == 0 {
        return Err("the story has no ops".into());
    }
    let bad = |what: &str, pc: usize| Err(format!("broken story IR: {what} points at op {pc}, past the last op ({})", n - 1));
    for (name, &pc) in ir.labels.iter() {
        if pc >= n {
            return bad(&format!("label `{name}`"), pc);
        }
    }
    for (id, &pc) in ir.op_ids.iter() {
        if pc >= n {
            return bad(&format!("op id `{id}`"), pc);
        }
    }
    for s in &ir.scenes {
        if s.begin >= n || s.end >= n {
            return bad(&format!("scene `{}`", s.name), s.begin.max(s.end));
        }
    }
    for e in &ir.events {
        if e.entry >= n {
            return bad(&format!("event `{}`", e.name), e.entry);
        }
    }
    for e in &ir.endings {
        if e.entry >= n {
            return bad(&format!("ending `{}`", e.name), e.entry);
        }
    }
    for &pc in ir.rule_sites.keys() {
        if pc >= n {
            return bad("a rule site", pc);
        }
    }
    // Every jump target is a label the story has.
    let has = |l: &str| ir.labels.contains_key(l);
    for (pc, op) in ir.ops.iter().enumerate() {
        let targets: Vec<&str> = match op {
            Op::Jump { target, .. } => vec![target.as_str()],
            Op::Branch { then, otherwise, .. } => vec![then.as_str(), otherwise.as_str()],
            Op::Choice { options, .. } => options.iter().map(|o| o.to.as_str()).collect(),
            _ => vec![],
        };
        if let Some(t) = targets.into_iter().find(|t| !has(t)) {
            return Err(format!("broken story IR: op {pc} jumps to `{t}`, which isn't a label"));
        }
        if let Op::Declare { name, .. } | Op::Input { var: name, .. } | Op::Set { var: name, .. } = op
            && !ir.vars.contains_key(name)
        {
            return Err(format!("broken story IR: op {pc} names variable `{name}`, which isn't declared"));
        }
    }
    Ok(ir)
}

fn story(f: &str, v: &Value) -> R<Ir> {
    parse(text_of(f, v)?).or_else(|e| err(format!("{f}: {e}")))
}

fn ser<T: serde::Serialize>(v: &T) -> Json {
    serde_json::to_value(v).unwrap_or(Json::Null)
}

/// A story's metadata, for a package or a game that draws it.
pub fn metadata(ir: &Ir) -> Json {
    let vars: serde_json::Map<String, Json> = ir.vars.iter().map(|(k, d)| (k.clone(), json!({"type": ser(&d.ty), "init": ser(&d.init), "external": d.external, "values": ser(&d.writes.clone().unwrap_or_else(|| domain(&d.ty)))}))).collect();
    let characters: serde_json::Map<String, Json> = ir.characters.iter().map(|(k, c)| (k.clone(), json!({"name": c.name, "color": c.color, "poses": ser(&c.poses)}))).collect();
    let animations: serde_json::Map<String, Json> = ir.animations.iter().map(|(k, a)| (k.clone(), json!({"sheet": a.sheet, "frames": a.frames, "fps": a.fps, "loop": a.looped}))).collect();
    json!({
        "script-id": ir.script_id,
        "content-hash": ir.content_hash,
        "ir-version": ir.ir_version,
        "vars": vars,
        "characters": characters,
        "animations": animations,
        "scenes": ir.scenes.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
        "endings": ir.endings.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
        "events": ir.events.iter().map(|e| json!({"name": e.name, "hook": e.meta.hook, "at": e.meta.at, "title": e.meta.title})).collect::<Vec<_>>(),
    })
}

fn avg_story(a: &[Value]) -> R<Value> {
    let ir = story("avg-story", &a[0])?;
    Ok(from_json(&metadata(&ir)))
}

/// The state as YS data: avgc's state JSON, as it saves it.
fn state_value(st: &State) -> Value {
    from_json(&ser(st))
}

#[allow(clippy::disallowed_methods)] // a state the game kept; checked by Vm::resume
fn state_of(f: &str, v: &Value) -> R<State> {
    let j = to_json(v);
    serde_json::from_value(j).or_else(|e| err(format!("{f}: not a story state (from avg-start or avg-step): {e}")))
}

fn avg_start(a: &[Value]) -> R<Value> {
    const F: &str = "avg-start";
    let ir = story(F, &a[0])?;
    let vm = Vm::new(&ir, false).or_else(|e| err(format!("{F}: {e}")))?;
    let st = vm.snapshot().or_else(|e| err(format!("{F}: {e}")))?;
    Ok(state_value(&st))
}

/// One answer to the story.
pub enum Answer {
    Resume,
    Advance,
    Choose(usize),
    Provide(AValue),
    Go(Option<String>),
}

fn answer(f: &str, v: Option<&Value>) -> R<Answer> {
    let bad = |v: &Value| err(format!("{f}: want an answer of nil, \"advance\", \"idle\", {{\"choose\" i}}, {{\"provide\" value}} or {{\"go\" event}}, got {}", gay_ys::value::pr_str(v)));
    let Some(v) = v else { return Ok(Answer::Resume) };
    match v {
        Value::Nil => Ok(Answer::Resume),
        Value::Str(s) | Value::Kw(s) => match &**s {
            "advance" => Ok(Answer::Advance),
            "idle" => Ok(Answer::Go(None)),
            _ => bad(v),
        },
        Value::Map(m) if m.len() == 1 => {
            let (k, x) = m.iter().next().expect("one entry");
            let k = match k {
                Value::Str(s) | Value::Kw(s) => s.to_string(),
                _ => return bad(v),
            };
            match (k.as_str(), x) {
                ("choose", Value::Int(i)) if *i >= 0 => Ok(Answer::Choose(*i as usize)),
                ("choose", Value::Float(i)) if *i >= 0.0 && i.fract() == 0.0 => Ok(Answer::Choose(*i as usize)),
                ("provide", Value::Bool(b)) => Ok(Answer::Provide(AValue::Bool(*b))),
                ("provide", Value::Int(i)) => Ok(Answer::Provide(AValue::Int(*i))),
                ("provide", Value::Float(i)) if i.fract() == 0.0 && i.abs() <= 9007199254740991.0 => Ok(Answer::Provide(AValue::Int(*i as i64))),
                ("provide", Value::Str(s) | Value::Kw(s)) => Ok(Answer::Provide(AValue::Str(s.to_string()))),
                ("go", Value::Str(s) | Value::Kw(s)) if &**s == "idle" => Ok(Answer::Go(None)),
                ("go", Value::Nil) => Ok(Answer::Go(None)),
                ("go", Value::Str(s) | Value::Kw(s)) => Ok(Answer::Go(Some(s.to_string()))),
                _ => bad(v),
            }
        }
        _ => bad(v),
    }
}

fn avalue(v: &AValue) -> Json {
    ser(v)
}

/// A rich-text node with variables filled in, as spans a package draws:
/// `{"text" s}` plus `"bold" "italic" "code"` (true when set), `"fx"`
/// (`shake`, `whisper` or a game's own) and `"pause"` (ms to wait before it).
/// Spans with the same style are not merged, so a pause stays where it is.
pub fn spans(vm: &Vm, node: &Json) -> Vec<Json> {
    #[derive(Clone, Copy, Default)]
    struct St {
        bold: bool,
        italic: bool,
        code: bool,
    }
    fn go(vm: &Vm, n: &Json, st: St, fx: Option<&str>, pause: &mut u64, depth: usize, out: &mut Vec<Json>) {
        if depth > 64 {
            return;
        }
        let mut push = |text: String, out: &mut Vec<Json>| {
            if text.is_empty() {
                return;
            }
            let mut m = serde_json::Map::new();
            m.insert("text".into(), Json::String(text));
            if st.bold {
                m.insert("bold".into(), Json::Bool(true));
            }
            if st.italic {
                m.insert("italic".into(), Json::Bool(true));
            }
            if st.code {
                m.insert("code".into(), Json::Bool(true));
            }
            if let Some(fx) = fx {
                m.insert("fx".into(), Json::String(fx.into()));
            }
            let p = std::mem::take(pause);
            if p > 0 {
                m.insert("pause".into(), Json::from(p));
            }
            out.push(Json::Object(m));
        };
        match n.get("t").and_then(Json::as_str) {
            Some("text") => push(n["s"].as_str().unwrap_or("").to_string(), out),
            Some("var") => {
                let v = vm.get(n["name"].as_str().unwrap_or("")).map(|v| match v {
                    AValue::Str(s) => s.clone(),
                    other => other.to_string(),
                });
                push(v.unwrap_or_default(), out)
            }
            Some("br") => push("\n".into(), out),
            Some("pause") => *pause = pause.saturating_add(n["ms"].as_u64().unwrap_or(0)),
            Some(t) => {
                let mut st = st;
                let mut fx = fx;
                match (t, n.get("k").and_then(Json::as_str)) {
                    ("style", Some("bold")) => st.bold = true,
                    ("style", Some("italic")) => st.italic = true,
                    ("style", Some("code")) => st.code = true,
                    ("fx", Some(k)) => fx = Some(k),
                    _ => {}
                }
                for c in n.get("c").and_then(Json::as_array).into_iter().flatten() {
                    go(vm, c, st, fx, pause, depth + 1, out);
                }
            }
            None => {}
        }
    }
    let mut out = Vec::new();
    let mut pause = 0;
    go(vm, node, St::default(), None, &mut pause, 0, &mut out);
    out
}

/// A suspension as YS data.
fn suspend(vm: &Vm, s: &Suspend) -> Json {
    match s {
        Suspend::Line { speaker, line_id, plain } => {
            let node = match &vm.ir.ops[vm.pc] {
                Op::Say { text, .. } | Op::Narrate { text, .. } => text.clone(),
                _ => Json::Null,
            };
            let mood = match &vm.ir.ops[vm.pc] {
                Op::Say { mood, .. } => mood.clone(),
                _ => None,
            };
            let ch = speaker.as_ref().and_then(|s| vm.ir.characters.get(s));
            json!({
                "kind": "line",
                "speaker": speaker,
                "name": ch.map(|c| c.name.clone()).or_else(|| speaker.clone()),
                "color": ch.and_then(|c| c.color.clone()),
                "mood": mood,
                "line-id": line_id,
                "text": plain,
                "spans": spans(vm, &node),
            })
        }
        Suspend::Choice { visible } => json!({"kind": "choice", "options": visible}),
        Suspend::Wait { kind, args, with } => json!({
            "kind": "wait",
            "mode": kind,
            "args": args,
            "with": with.iter().map(|(k, v)| (k.clone(), avalue(v))).collect::<serde_json::Map<_, _>>(),
        }),
        Suspend::Input { var } => {
            let values = vm.ir.vars.get(var).map(|d| d.writes.clone().unwrap_or_else(|| domain(&d.ty))).unwrap_or_default();
            json!({"kind": "input", "var": var, "values": values.iter().map(avalue).collect::<Vec<_>>()})
        }
        Suspend::Dispatch { hook, title, options, idle } => json!({
            "kind": "dispatch",
            "hook": hook,
            "title": title,
            "idle": idle,
            "options": options.iter().map(|o| json!({"name": o.name, "at": o.at, "title": o.title})).collect::<Vec<_>>(),
        }),
        Suspend::Halt { ending } => json!({"kind": "end", "ending": ending}),
    }
}

/// Resume `state` on `ir`, answer, and run to the next suspension: the
/// whole of `avg-step`, as JSON.
pub fn step(ir: &Ir, state: &State, ans: Answer, debug: bool) -> Result<Json, String> {
    let (mut vm, warnings) = Vm::resume(ir, state, debug)?;
    let mut chose = None;
    // At the start (no position yet) or for `nil`, run to the suspension the
    // state names; otherwise that suspension is the op at pc, so answer it.
    let started = state.at.is_some();
    match ans {
        Answer::Resume => {}
        _ if !started => return Err("the story hasn't started: step it with nil first".into()),
        Answer::Advance => vm.advance()?,
        Answer::Choose(i) => chose = Some(vm.choose(i)?),
        Answer::Provide(v) => vm.provide(v)?,
        Answer::Go(e) => vm.go(e.as_deref())?,
    }
    let s = vm.step()?;
    let stage: Vec<Json> = vm
        .stages
        .iter()
        .map(|c| json!({"kind": c.kind, "args": c.args, "with": c.with.iter().map(|(k, v)| (k.clone(), avalue(v))).collect::<serde_json::Map<_, _>>()}))
        .collect();
    let sus = suspend(&vm, &s);
    let st = vm.snapshot()?;
    let mut out = json!({"state": ser(&st), "suspend": sus, "stage": stage, "warnings": warnings});
    if let Some(c) = chose {
        out["chose"] = Json::String(c);
    }
    Ok(out)
}

fn avg_step(a: &[Value]) -> R<Value> {
    const F: &str = "avg-step";
    let ir = story(F, &a[0])?;
    let st = state_of(F, &a[1])?;
    let ans = answer(F, a.get(2))?;
    // Contracts, terms and rules are checked unless opts says "debug" false.
    let debug = !matches!(a.get(3), Some(Value::Map(m)) if matches!(m.get(&Value::str("debug")), Some(Value::Bool(false))));
    match step(&ir, &st, ans, debug) {
        Ok(j) => Ok(from_json(&j)),
        Err(e) => err(format!("{F}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_irs_are_errors() {
        assert!(parse("").unwrap_err().contains("not a story IR"));
        assert!(parse("{\"ir_version\": \"0.1\"}").unwrap_err().contains("built for IR 0.1"));
    }
}
